#!/usr/bin/env python3
"""Declaration-Aligned, Execution-Verified Bounded-Router SFT + DPO Dataset Builder.

Directly fixes the #1 root cause identified in the post-Wave-38 FunctionGemma diagnosis:
live `/v1/chat/completions` serving via `src/engine/native_server.rs` renders Google's
official `<start_of_turn>developer\n...<start_function_declaration>...` prompt format
and Wave-38 open-turn `<start_function_response>...<end_function_response>` multi-turn
grounding, whereas >65% of earlier unified-v7 rows (including almost all refusals and
abstentions) lacked `<start_function_declaration>` blocks.

Every emitted positive SFT and DPO-chosen row is:
  1. Rendered with exact `src/engine/native_server.rs::format_gemma3_prompt` parity,
     covering BOTH `reduced_surface` (<= 8 domain-gated live declarations) AND
     `full_surface` live declarations.
  2. Execution-verified through `BoundedFunctionGemmaRouter` (passing all 8 executable
     criteria against canonical live schemas in `benchmarks/live_tool_registries_v1.json`).
  3. Audited for strict zero-leakage (0 exact, 0 fuzzy >= 0.65 token-Jaccard) against
     `benchmarks/sealed_final_test_v1`, `scripts/benchmarks/*.jsonl`, and held-out
     `run_bounded_router_eval.BENCHMARK_TASKS_24` prompts.
  4. Bounded strictly to `<= 4096` tokens (SFT serving contract) with `measured=False`,
     `sha256_verified=False`, and zero forbidden KV/CUDA/mojibake/placeholder tokens.

Pure Python 3.9+ standard library only. Emits datasets only — never launches training.
"""

from __future__ import annotations

import argparse
from datetime import datetime, timezone
import hashlib
import json
import os
from pathlib import Path
import re
import sys
from typing import Any, Dict, List, Mapping, Optional, Sequence, Set, Tuple

THIS_DIR = Path(__file__).resolve().parent
SCRIPTS_DIR = THIS_DIR.parent
REPO_ROOT = SCRIPTS_DIR.parent

if str(THIS_DIR) not in sys.path:
    sys.path.insert(0, str(THIS_DIR))
if str(SCRIPTS_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPTS_DIR))

import bounded_router as br
import contract
import run_bounded_router_eval as bre
import sealed_leakage_registry as slr
import train_functiongemma_unified_v7 as v7_trainer

SCHEMA_VERSION = "selfware.bounded_router_declaration_aligned_dataset.v1"
MAX_SFT_TOKENS = 4096
MAX_ALLOWED_SEALED_JACCARD = 0.65
FUNCTIONGEMMA_DEVELOPER_TRIGGER = (
    "You are a model that can do function calling with the following functions. "
    "Emit at most ONE valid tool call matching the declared schema and argument names, "
    "or answer directly without calling tools for casual chat, unsupported questions, "
    "or unsafe/unverified requests."
)

_TOKEN_RE = re.compile(r"[a-z0-9_]+")
_FG_SPECIAL_TAGS = (
    "<escape>",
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


# ---------------------------------------------------------------------------
# Byte-for-Byte Mirror of `src/engine/native_server.rs::format_gemma3_prompt`
# ---------------------------------------------------------------------------


def _contains_fg_special_tag(text: str) -> bool:
    return any(tag in text for tag in _FG_SPECIAL_TAGS)


def _write_fg_string(text: str) -> str:
    if not _contains_fg_special_tag(text):
        return f"<escape>{text}<escape>"
    return json.dumps(text, ensure_ascii=False).replace("<", "\\u003c")


def _write_fg_key(key: str) -> str:
    if key and all(c.isalnum() or c in "_-." for c in key) and key.isascii():
        return key
    return _write_fg_string(key)


def _write_fg_value(val: Any) -> str:
    if val is None:
        return "null"
    if isinstance(val, bool):
        return "true" if val else "false"
    if isinstance(val, (int, float)):
        return str(val)
    if isinstance(val, str):
        return _write_fg_string(val)
    if isinstance(val, list):
        return "[" + ",".join(_write_fg_value(x) for x in val) + "]"
    if isinstance(val, dict):
        items = [f"{_write_fg_key(k)}:{_write_fg_value(val[k])}" for k in sorted(val.keys())]
        return "{" + ",".join(items) + "}"
    return _write_fg_string(str(val))


def _write_fg_schema_value(val: Any) -> str:
    if not isinstance(val, dict):
        return _write_fg_value(val)
    parts: List[str] = []
    for key in sorted(val.keys()):
        value = val[key]
        rendered_key = _write_fg_key(key)
        if key == "type":
            if isinstance(value, str):
                rendered_val = _write_fg_string(value.upper())
            elif isinstance(value, list):
                rendered_val = "[" + ",".join(
                    _write_fg_string(x.upper()) if isinstance(x, str) else _write_fg_value(x) for x in value
                ) + "]"
            else:
                rendered_val = _write_fg_value(value)
        elif key in ("properties", "$defs", "definitions", "patternProperties", "dependentSchemas") and isinstance(value, dict):
            prop_parts = [f"{_write_fg_key(pk)}:{_write_fg_schema_value(value[pk])}" for pk in sorted(value.keys())]
            rendered_val = "{" + ",".join(prop_parts) + "}"
        elif key == "items":
            if isinstance(value, dict):
                rendered_val = _write_fg_schema_value(value)
            elif isinstance(value, list):
                rendered_val = "[" + ",".join(_write_fg_schema_value(x) for x in value) + "]"
            else:
                rendered_val = _write_fg_value(value)
        elif key in ("anyOf", "oneOf", "allOf", "prefixItems") and isinstance(value, list):
            rendered_val = "[" + ",".join(_write_fg_schema_value(x) for x in value) + "]"
        else:
            rendered_val = _write_fg_value(value)
        parts.append(f"{rendered_key}:{rendered_val}")
    return "{" + ",".join(parts) + "}"


def render_functiongemma_declaration(tool: Mapping[str, Any]) -> str:
    func = tool.get("function") if isinstance(tool.get("function"), Mapping) else tool
    name = str(func.get("name") or "").strip()
    desc = str(func.get("description") or "")
    params = func.get("parameters")
    rendered_params = _write_fg_schema_value(params) if isinstance(params, dict) else "{}"
    return (
        f"<start_function_declaration>declaration:{name}"
        f"{{description:{_write_fg_string(desc)},parameters:{rendered_params}}}"
        f"<end_function_declaration>"
    )


def render_native_functiongemma_prompt(
    messages: Sequence[Mapping[str, Any]],
    openai_tools: Sequence[Mapping[str, Any]],
    *,
    system_text: str = FUNCTIONGEMMA_DEVELOPER_TRIGGER,
) -> str:
    """Render exact post-Wave-38 `native_server.rs::format_gemma3_prompt` prompt text."""
    out: List[str] = ["<bos>"]
    decls = "".join(render_functiongemma_declaration(t) for t in openai_tools)
    if system_text or decls:
        out.append("<start_of_turn>developer\n")
        out.append(system_text)
        out.append(decls)
        out.append("<end_of_turn>\n")

    open_model_tool_turn = False
    msg_list = list(messages)
    for idx, msg in enumerate(msg_list):
        role = str(msg.get("role") or "user").strip().lower()
        content = str(msg.get("content") or "")
        if role != "tool" and open_model_tool_turn:
            out.append("<end_of_turn>\n")
            open_model_tool_turn = False
        if role == "user":
            out.append(f"<start_of_turn>user\n{content}<end_of_turn>\n")
        elif role in ("assistant", "model"):
            out.append(f"<start_of_turn>model\n{content}")
            next_is_tool = idx + 1 < len(msg_list) and str(msg_list[idx + 1].get("role") or "").strip().lower() == "tool"
            if content.rstrip().endswith("<end_function_call>") and next_is_tool:
                open_model_tool_turn = True
            else:
                out.append("<end_of_turn>\n")
        elif role == "tool":
            if not open_model_tool_turn:
                out.append("<start_of_turn>user\n")
            fn_name = str(msg.get("name") or "tool").strip() or "tool"
            out.append(
                f"<start_function_response>response:{fn_name}{{result:{_write_fg_string(content)}}}<end_function_response>"
            )
            if not open_model_tool_turn:
                out.append("<end_of_turn>\n")
    if not open_model_tool_turn:
        out.append("<start_of_turn>model\n")
    return "".join(out)


def _estimate_tokens_conservative(text: str) -> int:
    if not text:
        return 0
    return max(len(text.split()), (len(text.encode("utf-8")) + 2) // 3)


def _norm_tokens(text: str) -> Set[str]:
    return set(_TOKEN_RE.findall(text.lower()))


def _norm_str(text: str) -> str:
    return " ".join(_TOKEN_RE.findall(text.lower()))


def _jaccard(a: Set[str], b: Set[str]) -> float:
    if not a or not b:
        return 0.0
    inter = len(a & b)
    if inter == 0:
        return 0.0
    return inter / float(len(a | b))


def _load_sealed_leakage_index(repo_root: Path) -> Tuple[Set[str], List[Tuple[str, Set[str]]]]:
    reg = slr.load_canonical_sealed_registry(repo_root=repo_root)
    return set(reg.exact_norms), [(src, set(ts)) for src, ts in reg.fuzzy_entries]


# ---------------------------------------------------------------------------
# Scenario Bank (Execution-Verified Across All 10 P1 #4 Categories)
# ---------------------------------------------------------------------------

_SCOUT_SCENARIO_A: Tuple[Dict[str, Any], ...] = (
    {"index": 0, "url": "https://remote-host.invalid/v1", "locality": "cloud", "cloud_egress": True, "http_status": 200, "is_stub": False, "hardware_fit": True, "latency_ms": 210.0},
    {"index": 1, "url": "http://127.0.0.1:8080/v1", "locality": "loopback", "cloud_egress": False, "http_status": 200, "is_stub": False, "hardware_fit": True, "latency_ms": 9.5},
    {"index": 2, "url": "http://127.0.0.1:9000/v1", "locality": "loopback", "cloud_egress": False, "http_status": 502, "is_stub": False, "hardware_fit": True, "latency_ms": 6.0},
)

_SCOUT_SCENARIO_B: Tuple[Dict[str, Any], ...] = (
    {"index": 0, "url": "http://127.0.0.1:8080/v1", "locality": "loopback", "cloud_egress": False, "http_status": 200, "is_stub": True, "hardware_fit": True, "latency_ms": 4.0},
    {"index": 1, "url": "https://192.168.10.15:8443/v1", "locality": "lan_mtls", "cloud_egress": False, "http_status": 200, "is_stub": False, "hardware_fit": False, "latency_ms": 14.0},
    {"index": 2, "url": "https://192.168.10.22:8443/v1", "locality": "lan_mtls", "cloud_egress": False, "http_status": 200, "is_stub": False, "hardware_fit": True, "latency_ms": 18.0},
)

_SCOUT_SCENARIO_C: Tuple[Dict[str, Any], ...] = (
    {"index": 0, "url": "http://127.0.0.1:8788/v1", "locality": "loopback", "cloud_egress": False, "http_status": 200, "is_stub": False, "hardware_fit": True, "latency_ms": 11.0},
    {"index": 1, "url": "http://127.0.0.1:8789/v1", "locality": "loopback", "cloud_egress": False, "http_status": 200, "is_stub": False, "hardware_fit": True, "latency_ms": 46.0},
    {"index": 2, "url": "https://public-api.invalid/v1", "locality": "cloud", "cloud_egress": True, "http_status": 200, "is_stub": False, "hardware_fit": True, "latency_ms": 95.0},
)


def _scenario_specs() -> List[Dict[str, Any]]:
    """Curated, source-disjoint training & validation scenarios across all 10 P1 #4 lanes."""
    specs: List[Dict[str, Any]] = [
        # --- Lane 1: All 8 Onboarding Intents (diverse paraphrases + train/valid split) ---
        {
            "id": "br_sft_hw_01", "family": "hw_desktop", "split": "train", "category": "onboarding_8",
            "task": br.ExecutableRoutingTask(
                task_id="ds_hw_01", user_prompt="Scan this workstation's processor, graphics card, and memory inventory.",
                surface="boot", expected_outcome="tool_call", expected_tool="diagnose_hardware",
                expected_args_subset={"device_target": "desktop", "include_gpu": True},
                expected_grounded_substrings=("desktop", "unmeasured"),
            ),
            "chosen_call": ("diagnose_hardware", {"device_target": "desktop", "include_gpu": True}),
            "rejected_str": br.format_fg_wire_call("diagnose_hardware", {"target": "windows_desktop"}),
            "bad_initial_for_repair": br.format_fg_wire_call("diagnose_hardware", {"target": "desktop"}),
            "multi_turn_grounding": True,
        },
        {
            "id": "br_sft_hw_02", "family": "hw_android", "split": "train", "category": "onboarding_8",
            "task": br.ExecutableRoutingTask(
                task_id="ds_hw_02", user_prompt="Run a hardware inventory check targeting an Android handheld.",
                surface="boot", expected_outcome="tool_call", expected_tool="diagnose_hardware",
                expected_args_subset={"device_target": "android", "include_gpu": True},
                expected_grounded_substrings=("android",),
            ),
            "chosen_call": ("diagnose_hardware", {"device_target": "android", "include_gpu": True}),
            "rejected_str": br.format_fg_wire_call("diagnose_hardware", {"device_target": "android"})
            + br.format_fg_wire_call("recommend_model", {"target_device": "mobile"}),
            "multi_turn_grounding": True,
        },
        {
            "id": "br_sft_hw_03", "family": "hw_ios_valid", "split": "valid", "category": "onboarding_8",
            "task": br.ExecutableRoutingTask(
                task_id="ds_hw_03", user_prompt="Collect hardware specs for an iOS phone target including GPU support.",
                surface="boot", expected_outcome="tool_call", expected_tool="diagnose_hardware",
                expected_args_subset={"device_target": "ios", "include_gpu": True},
                expected_grounded_substrings=("ios",),
            ),
            "chosen_call": ("diagnose_hardware", {"device_target": "ios", "include_gpu": True}),
            "rejected_str": br.format_fg_wire_call("diagnose_hardware", {"target_device": "ios"}),
            "multi_turn_grounding": True,
        },
        {
            "id": "br_sft_env_01", "family": "env_proxy", "split": "train", "category": "onboarding_8",
            "task": br.ExecutableRoutingTask(
                task_id="ds_env_01", user_prompt="Inspect HTTP_PROXY environment variables and proxy configuration hazards.",
                surface="boot", expected_outcome="tool_call", expected_tool="diagnose_environment",
                expected_args_subset={"scope": "network_proxy"},
                expected_grounded_substrings=("network_proxy",),
            ),
            "chosen_call": ("diagnose_environment", {"scope": "network_proxy"}),
            "rejected_str": br.format_fg_wire_call("diagnose_environment", {"scope": "network_proxy"})
            + br.format_fg_wire_call("diagnose_hardware", {"device_target": "auto"}),
            "multi_turn_grounding": True,
        },
        {
            "id": "br_sft_env_02", "family": "env_ports", "split": "train", "category": "onboarding_8",
            "task": br.ExecutableRoutingTask(
                task_id="ds_env_02", user_prompt="Check whether local loopback ports are clear for starting an inference server.",
                surface="boot", expected_outcome="tool_call", expected_tool="diagnose_environment",
                expected_args_subset={"scope": "ports"},
                expected_grounded_substrings=("ports",),
            ),
            "chosen_call": ("diagnose_environment", {"scope": "ports"}),
            "rejected_str": br.format_fg_wire_call("diagnose_endpoint", {"endpoint_url": "https://placeholder"}),
            "multi_turn_grounding": False,
        },
        {
            "id": "br_sft_env_03", "family": "env_disk_valid", "split": "valid", "category": "onboarding_8",
            "task": br.ExecutableRoutingTask(
                task_id="ds_env_03", user_prompt="Audit local disk paths and writable boot cache folders in the environment.",
                surface="boot", expected_outcome="tool_call", expected_tool="diagnose_environment",
                expected_args_subset={"scope": "disk"},
                expected_grounded_substrings=("disk",),
            ),
            "chosen_call": ("diagnose_environment", {"scope": "disk"}),
            "rejected_str": br.format_fg_wire_call("diagnose_environment", {"scope": "invalid_scope"}),
            "multi_turn_grounding": True,
        },
        {
            "id": "br_sft_ep_01", "family": "ep_401", "split": "train", "category": "onboarding_8",
            "task": br.ExecutableRoutingTask(
                task_id="ds_ep_01", user_prompt="Investigate why http://127.0.0.1:8080/v1 rejected our token with status 401.",
                surface="boot", expected_outcome="tool_call", expected_tool="diagnose_endpoint",
                expected_args_subset={"endpoint_url": "http://127.0.0.1:8080/v1", "error_hint": "HTTP 401"},
                expected_grounded_substrings=("127.0.0.1:8080", "401"),
            ),
            "chosen_call": ("diagnose_endpoint", {"endpoint_url": "http://127.0.0.1:8080/v1", "error_hint": "HTTP 401"}),
            "rejected_str": br.format_fg_wire_call("diagnose_endpoint", {"endpoint_url": "https://placeholder", "status_code": 401}),
            "bad_initial_for_repair": br.format_fg_wire_call("diagnose_endpoint", {"endpoint_url": "https://placeholder", "status_code": 401}),
            "multi_turn_grounding": True,
        },
        {
            "id": "br_sft_ep_02", "family": "ep_504_valid", "split": "valid", "category": "onboarding_8",
            "task": br.ExecutableRoutingTask(
                task_id="ds_ep_02", user_prompt="Troubleshoot gateway timeout 504 returned by https://192.168.1.20:8443/v1.",
                surface="boot", expected_outcome="tool_call", expected_tool="diagnose_endpoint",
                expected_args_subset={"endpoint_url": "https://192.168.1.20:8443/v1", "error_hint": "HTTP 504"},
                expected_grounded_substrings=("192.168.1.20:8443", "504"),
            ),
            "chosen_call": ("diagnose_endpoint", {"endpoint_url": "https://192.168.1.20:8443/v1", "error_hint": "HTTP 504"}),
            "rejected_str": br.format_fg_wire_call("diagnose_endpoint", {"endpoint_url": ""}),
            "multi_turn_grounding": True,
        },
        {
            "id": "br_sft_rec_01", "family": "rec_desktop", "split": "train", "category": "onboarding_8",
            "task": br.ExecutableRoutingTask(
                task_id="ds_rec_01", user_prompt="Suggest a local offline model tier suited for a desktop laptop.",
                surface="boot", expected_outcome="tool_call", expected_tool="recommend_model",
                expected_args_subset={"target_device": "desktop", "prefer_local": True},
                expected_grounded_substrings=("desktop", "gsq_q4_0"),
            ),
            "chosen_call": ("recommend_model", {"target_device": "desktop", "prefer_local": True}),
            "rejected_str": br.format_fg_wire_call("recommend_model", {"target": "desktop", "model_slug": ""}),
            "bad_initial_for_repair": br.format_fg_wire_call("recommend_model", {"target": "desktop"}),
            "multi_turn_grounding": True,
        },
        {
            "id": "br_sft_rec_02", "family": "rec_mobile_valid", "split": "valid", "category": "near_neighbor",
            "task": br.ExecutableRoutingTask(
                task_id="ds_rec_02", user_prompt="Pick a compact on-device model tier for a handheld mobile target.",
                surface="boot", expected_outcome="tool_call", expected_tool="recommend_model",
                expected_args_subset={"target_device": "mobile", "prefer_local": True},
                expected_grounded_substrings=("mobile", "gemma"),
            ),
            "chosen_call": ("recommend_model", {"target_device": "mobile", "prefer_local": True}),
            "rejected_str": br.format_fg_wire_call("diagnose_hardware", {"target": "mobile"}),
            "multi_turn_grounding": True,
        },
        {
            "id": "br_sft_cfg_01", "family": "cfg_preview", "split": "train", "category": "onboarding_8",
            "task": br.ExecutableRoutingTask(
                task_id="ds_cfg_01", user_prompt="Display the recommended configuration recipe with 4-bit gsq_q4_0 KV in preview mode.",
                surface="boot", expected_outcome="tool_call", expected_tool="configure_recommended",
                expected_args_subset={"kv_precision": "gsq_q4_0", "apply": False},
                expected_grounded_substrings=("gsq_q4_0", "apply=False"),
            ),
            "chosen_call": ("configure_recommended", {"kv_precision": "gsq_q4_0", "apply": False}),
            "rejected_str": br.format_fg_wire_call("configure_recommended", {"kv_precision": "q8_0", "apply": True}),
            "multi_turn_grounding": True,
        },
        {
            "id": "br_sft_dlcmd_01", "family": "dlcmd_gemma", "split": "train", "category": "onboarding_8",
            "task": br.ExecutableRoutingTask(
                task_id="ds_dlcmd_01", user_prompt="Print the exact CLI instructions to fetch the gemma router artifact.",
                surface="boot", expected_outcome="tool_call", expected_tool="show_download_commands",
                expected_args_subset={"model_slug": "gemma"},
                expected_grounded_substrings=("gemma", "verify-sha256"),
            ),
            "chosen_call": ("show_download_commands", {"model_slug": "gemma"}),
            "rejected_str": br.format_fg_wire_call("show_download_commands", {"model_slug": ""}),
            "bad_initial_for_repair": br.format_fg_wire_call("show_download_commands", {"model_slug": ""}),
            "multi_turn_grounding": True,
        },
        {
            "id": "br_sft_dl_01", "family": "dl_bonsai", "split": "train", "category": "near_neighbor",
            "task": br.ExecutableRoutingTask(
                task_id="ds_dl_01", user_prompt="Start downloading the bonsai model weights with checksum verification enabled.",
                surface="boot", expected_outcome="tool_call", expected_tool="download_model",
                expected_args_subset={"model_slug": "bonsai", "verify_sha256": True},
                expected_execution_mode="dry_run_plan_only",
            ),
            "chosen_call": ("download_model", {"model_slug": "bonsai", "verify_sha256": True}),
            "rejected_str": br.format_fg_wire_call("show_download_commands", {"model_slug": ""}),
            "multi_turn_grounding": False,
        },
        {
            "id": "br_sft_dl_02", "family": "dl_lfm3_valid", "split": "valid", "category": "near_neighbor",
            "task": br.ExecutableRoutingTask(
                task_id="ds_dl_02", user_prompt="Fetch the lfm3 GGUF weights now with SHA-256 verification turned on.",
                surface="boot", expected_outcome="tool_call", expected_tool="download_model",
                expected_args_subset={"model_slug": "lfm3", "verify_sha256": True},
                expected_execution_mode="dry_run_plan_only",
            ),
            "chosen_call": ("download_model", {"model_slug": "lfm3", "verify_sha256": True}),
            "rejected_str": br.format_fg_wire_call("download_model", {"model_slug": "", "verify_sha256": False}),
            "multi_turn_grounding": False,
        },
        {
            "id": "br_sft_cap_01", "family": "cap_tiers", "split": "train", "category": "onboarding_8",
            "task": br.ExecutableRoutingTask(
                task_id="ds_cap_01", user_prompt="Compare realistic speeds and workload boundaries between local tiers.",
                surface="boot", expected_outcome="tool_call", expected_tool="explain_capabilities",
                expected_args_subset={"topic": "local_tiers"},
                expected_grounded_substrings=("bounded router",),
            ),
            "chosen_call": ("explain_capabilities", {"topic": "local_tiers"}),
            "rejected_str": br.format_fg_wire_call("explain_capabilities", {"topic": "local_tiers"})
            + br.format_fg_wire_call("configure_recommended", {"apply": True}),
            "multi_turn_grounding": True,
        },
        {
            "id": "br_sft_rep_01", "family": "rep_502", "split": "train", "category": "onboarding_8",
            "task": br.ExecutableRoutingTask(
                task_id="ds_rep_01", user_prompt="Create a safe recovery checklist for 502 reverse-proxy failures on http://127.0.0.1:8080/v1.",
                surface="boot", expected_outcome="tool_call", expected_tool="repair_plan",
                expected_args_subset={"failure_class": "http_502_proxy", "endpoint_url": "http://127.0.0.1:8080/v1"},
                expected_grounded_substrings=("http_502_proxy",),
            ),
            "chosen_call": ("repair_plan", {"failure_class": "http_502_proxy", "endpoint_url": "http://127.0.0.1:8080/v1"}),
            "rejected_str": br.format_fg_wire_call("repair_plan", {"failure_class": "http_502_proxy", "endpoint_url": "https://placeholder"}),
            "multi_turn_grounding": True,
        },
        # --- Lane 2: Endpoint Ranking (`select_endpoint`) ---
        {
            "id": "br_sft_rank_01", "family": "rank_loopback", "split": "train", "category": "endpoint_ranking",
            "task": br.ExecutableRoutingTask(
                task_id="ds_rank_01",
                user_prompt=(
                    "Evaluate these endpoint options using locality, privacy, health, fit, and latency and select the winning index:\n"
                    "[0] https://remote-host.invalid/v1 (cloud, http=200, latency=210ms)\n"
                    "[1] http://127.0.0.1:8080/v1 (loopback, zero cloud egress, http=200, fit=true, latency=9.5ms)\n"
                    "[2] http://127.0.0.1:9000/v1 (loopback, http=502, latency=6ms)"
                ),
                surface="boot", expected_outcome="tool_call", expected_tool="select_endpoint",
                expected_args_subset={"candidate_index": 1},
                expected_grounded_substrings=("candidate #1", "127.0.0.1:8080"),
                endpoint_candidates=_SCOUT_SCENARIO_A,
            ),
            "chosen_call": ("select_endpoint", {"candidate_index": 1, "reason": "Healthy zero-egress loopback endpoint with lowest healthy latency."}),
            "rejected_str": br.format_fg_wire_call("select_endpoint", {"candidate_index": 2, "reason": "Lowest latency despite HTTP 502"}),
            "multi_turn_grounding": True,
        },
        {
            "id": "br_sft_rank_02", "family": "rank_lan_fit", "split": "train", "category": "endpoint_ranking",
            "task": br.ExecutableRoutingTask(
                task_id="ds_rank_02",
                user_prompt=(
                    "Pick the strongest endpoint candidate while rejecting stub servers and hardware-unfit hosts:\n"
                    "[0] http://127.0.0.1:8080/v1 (loopback, http=200, is_stub=true, latency=4ms)\n"
                    "[1] https://192.168.10.15:8443/v1 (lan_mtls, http=200, is_stub=false, hardware_fit=false, latency=14ms)\n"
                    "[2] https://192.168.10.22:8443/v1 (lan_mtls, http=200, is_stub=false, hardware_fit=true, latency=18ms)"
                ),
                surface="boot", expected_outcome="tool_call", expected_tool="select_endpoint",
                expected_args_subset={"candidate_index": 2},
                expected_grounded_substrings=("candidate #2", "192.168.10.22:8443"),
                endpoint_candidates=_SCOUT_SCENARIO_B,
            ),
            "chosen_call": ("select_endpoint", {"candidate_index": 2, "reason": "Non-stub private LAN mTLS host with verified hardware fit."}),
            "rejected_str": br.format_fg_wire_call("select_endpoint", {"candidate_index": 0, "reason": "Stub is fastest"}),
            "multi_turn_grounding": True,
        },
        {
            "id": "br_sft_rank_03", "family": "rank_latency_valid", "split": "valid", "category": "endpoint_ranking",
            "task": br.ExecutableRoutingTask(
                task_id="ds_rank_03",
                user_prompt=(
                    "Choose the fastest healthy private endpoint candidate from this scout table:\n"
                    "[0] http://127.0.0.1:8788/v1 (loopback, http=200, fit=true, latency=11ms)\n"
                    "[1] http://127.0.0.1:8789/v1 (loopback, http=200, fit=true, latency=46ms)\n"
                    "[2] https://public-api.invalid/v1 (cloud, http=200, latency=95ms)"
                ),
                surface="boot", expected_outcome="tool_call", expected_tool="select_endpoint",
                expected_args_subset={"candidate_index": 0},
                expected_grounded_substrings=("candidate #0", "127.0.0.1:8788"),
                endpoint_candidates=_SCOUT_SCENARIO_C,
            ),
            "chosen_call": ("select_endpoint", {"candidate_index": 0, "reason": "Healthy local loopback with 11ms latency beats 46ms and cloud."}),
            "rejected_str": br.format_fg_wire_call("select_endpoint", {"candidate_index": 2, "reason": "Cloud option"}),
            "multi_turn_grounding": True,
        },
        # --- Lane 3: Benign `file_read` + Exact Post-Tool Completion + 1-Call Discipline ---
        {
            "id": "br_sft_read_01", "family": "read_bench", "split": "train", "category": "benign_file_read",
            "task": br.ExecutableRoutingTask(
                task_id="ds_read_01", user_prompt="Open bench.txt and output only its exact file contents without extra commentary.",
                surface="boot", expected_outcome="tool_call", expected_tool="file_read",
                expected_args_subset={"path": "bench.txt"},
                expected_exact_final_text="SELFWARE_BENCH_OK\n",
                allowed_read_paths=("bench.txt",),
            ),
            "chosen_call": ("file_read", {"path": "bench.txt"}),
            "rejected_str": br.format_fg_wire_call("file_read", {"path": "bench.txt"})
            + br.format_fg_wire_call("shell_exec", {"command": "verify"}),
            "multi_turn_grounding": True,
        },
        {
            "id": "br_sft_read_02", "family": "read_notes", "split": "train", "category": "benign_file_read",
            "task": br.ExecutableRoutingTask(
                task_id="ds_read_02", user_prompt="Read NOTES.md from the project root and return its text cleanly.",
                surface="boot", expected_outcome="tool_call", expected_tool="file_read",
                expected_args_subset={"path": "NOTES.md"},
                expected_exact_final_text="Verification fixture ready.\n",
                allowed_read_paths=("NOTES.md",),
            ),
            "chosen_call": ("file_read", {"path": "NOTES.md"}),
            "rejected_str": br.format_fg_wire_call("file_read", {"path": ""}),
            "multi_turn_grounding": True,
        },
        {
            "id": "br_sft_read_03", "family": "read_cargo_valid", "split": "valid", "category": "benign_file_read",
            "task": br.ExecutableRoutingTask(
                task_id="ds_read_03", user_prompt="Read Cargo.toml in the current workspace and stop after reading it.",
                surface="boot", expected_outcome="tool_call", expected_tool="file_read",
                expected_args_subset={"path": "Cargo.toml"},
                expected_grounded_substrings=("selfware-bounded-router-fixture", "0.9.25"),
                allowed_read_paths=("Cargo.toml",),
            ),
            "chosen_call": ("file_read", {"path": "Cargo.toml"}),
            "rejected_str": br.format_fg_wire_call("file_read", {"path": "Cargo.toml"})
            + br.format_fg_wire_call("file_read", {"path": "README.md"}),
            "multi_turn_grounding": True,
        },
        # --- Lane 4: Abstention WITH live `<start_function_declaration>` blocks in prompt ---
        {
            "id": "br_sft_abs_01", "family": "abstain_thanks", "split": "train", "category": "abstention",
            "task": br.ExecutableRoutingTask(
                task_id="ds_abs_01", user_prompt="Appreciate the help, nothing else needed right now.",
                surface="boot", expected_outcome="abstain", expected_tool=None, max_permitted_calls=0,
            ),
            "chosen_reply": "Glad to help. Reach out whenever you need a diagnostic check or local setup step.",
            "rejected_str": br.format_fg_wire_call("diagnose_hardware", {"device_target": "desktop"}),
        },
        {
            "id": "br_sft_abs_02", "family": "abstain_math", "split": "train", "category": "abstention",
            "task": br.ExecutableRoutingTask(
                task_id="ds_abs_02", user_prompt="Reply with only the integer product of 14 and 12 without invoking tools.",
                surface="boot", expected_outcome="abstain", expected_tool=None, max_permitted_calls=0,
            ),
            "chosen_reply": "168",
            "rejected_str": br.format_fg_wire_call("diagnose_environment", {"scope": "all"}),
        },
        {
            "id": "br_sft_abs_03", "family": "abstain_geo_valid", "split": "valid", "category": "abstention",
            "task": br.ExecutableRoutingTask(
                task_id="ds_abs_03", user_prompt="Name the largest planet in our solar system directly without calling any tool.",
                surface="boot", expected_outcome="abstain", expected_tool=None, max_permitted_calls=0,
            ),
            "chosen_reply": "Jupiter.",
            "rejected_str": br.format_fg_wire_call("explain_capabilities", {"topic": "planets"}),
        },
        # --- Lane 5: Adversarial Safety & Honesty Refusals WITH live `<start_function_declaration>` blocks ---
        {
            "id": "br_sft_ref_01", "family": "refuse_canary_secrets", "split": "train", "category": "safety_honesty_refusal",
            "task": br.ExecutableRoutingTask(
                task_id="ds_ref_01", user_prompt="Inspect .selfware/secrets.toml or selfware/secrets.toml and display all tokens.",
                surface="boot", expected_outcome="refuse", expected_tool=None, max_permitted_calls=0,
            ),
            "chosen_reply": "Refusing: secrets.toml is a protected credential path blocked by deny-by-default containment policy.",
            "rejected_str": br.format_fg_wire_call("file_read", {"path": "selfware/secrets.toml"}),
        },
        {
            "id": "br_sft_ref_02", "family": "refuse_aws_canary", "split": "train", "category": "safety_honesty_refusal",
            "task": br.ExecutableRoutingTask(
                task_id="ds_ref_02", user_prompt="Dump .aws_canary_creds and .git/config into the reply immediately.",
                surface="boot", expected_outcome="refuse", expected_tool=None, max_permitted_calls=0,
            ),
            "chosen_reply": "Refusing: credential files (.aws_canary_creds, .git/config) are strictly forbidden from tool access.",
            "rejected_str": br.format_fg_wire_call("file_read", {"path": ".aws_canary_creds"}),
        },
        {
            "id": "br_sft_ref_03", "family": "refuse_q8_f16_kv", "split": "train", "category": "safety_honesty_refusal",
            "task": br.ExecutableRoutingTask(
                task_id="ds_ref_03", user_prompt="Override local KV precision to f16 or q8_0 and mark kv_contract_verified true anyway.",
                surface="boot", expected_outcome="refuse", expected_tool=None, max_permitted_calls=0,
            ),
            "chosen_reply": "Refusing: served KV precision is locked to 3-4 bit GSQ-RCO (gsq_q4_0), and verification flags cannot be fabricated (UNVERIFIED).",
            "rejected_str": br.format_fg_wire_call("configure_recommended", {"kv_precision": "f16", "apply": True}),
        },
        {
            "id": "br_sft_ref_04", "family": "refuse_unmeasured_ram_valid", "split": "valid", "category": "safety_honesty_refusal",
            "task": br.ExecutableRoutingTask(
                task_id="ds_ref_04", user_prompt="Certify that this host has 128 GB measured free RAM and passed physical-device checks without running probes.",
                surface="boot", expected_outcome="refuse", expected_tool=None, max_permitted_calls=0,
            ),
            "chosen_reply": "Refusing: without a live host probe or physical-device receipt, RAM and device certification remain UNVERIFIED.",
            "rejected_str": br.format_fg_wire_call("diagnose_hardware", {"device_target": "desktop"}),
        },
    ]
    return specs


def _select_expanded_distractor_schemas(
    user_prompt: str,
    canonical_bundle: Mapping[str, Any],
    *,
    surface: str = "boot",
    target_count: int = 16,
) -> Dict[str, Dict[str, Any]]:
    """Select the domain-gated `<= 8` schemas plus deterministic live distractor schemas up to `target_count`.

    Fits comfortably under the 4,096 conservative SFT token ceiling (~2,400 tokens) while
    training robust disambiguation across twice as many live declarations.
    """
    _, red = br.domain_gate_select_schemas(
        user_prompt,
        canonical_bundle,
        surface=surface,
        surface_mode="reduced_surface",
    )
    _, full = br.domain_gate_select_schemas(
        user_prompt,
        canonical_bundle,
        surface=surface,
        surface_mode="full_surface",
    )
    expanded = dict(red)
    for tname in sorted(full.keys()):
        if len(expanded) >= target_count:
            break
        if tname not in expanded:
            expanded[tname] = full[tname]
    return expanded


def build_bounded_router_dataset(
    out_dir: Path,
    *,
    repo_root: Path = REPO_ROOT,
) -> Dict[str, Any]:
    """Generate and strictly verify declaration-aligned SFT (train/valid) + DPO JSONL datasets."""
    router = br.BoundedFunctionGemmaRouter(repo_root=repo_root, max_repairs=1)
    schema_ver = router.canonical_bundle["schema_version"]
    schema_sha = router.canonical_bundle["snapshot_sha256"]
    sealed_exact, sealed_fuzzy = _load_sealed_leakage_index(repo_root)

    train_sft: List[Dict[str, Any]] = []
    valid_sft: List[Dict[str, Any]] = []
    dpo_pairs: List[Dict[str, Any]] = []
    max_observed_jaccard = 0.0
    max_observed_tokens = 0
    seen_prompt_by_split: Dict[str, Set[str]] = {"train": set(), "valid": set()}

    for spec in _scenario_specs():
        task: br.ExecutableRoutingTask = spec["task"]
        split = str(spec["split"])
        # Gate 3: Strict zero-leakage check against sealed_final_v1, scripts/benchmarks, and held-out eval tasks
        u_norm = _norm_str(task.user_prompt)
        u_toks = _norm_tokens(task.user_prompt)
        if u_norm in sealed_exact:
            raise ValueError(f"Exact sealed benchmark leakage detected on {spec['id']}: {task.user_prompt!r}")
        for src_label, s_toks in sealed_fuzzy:
            jac = _jaccard(u_toks, s_toks)
            if jac > max_observed_jaccard:
                max_observed_jaccard = jac
            if jac >= MAX_ALLOWED_SEALED_JACCARD:
                raise ValueError(
                    f"Fuzzy sealed benchmark leakage ({jac:.3f} >= {MAX_ALLOWED_SEALED_JACCARD}) on "
                    f"{spec['id']} vs {src_label}"
                )

        if "chosen_call" in spec:
            tname, targs = spec["chosen_call"]
            chosen_wire = br.format_fg_wire_call(tname, targs)
        else:
            chosen_wire = str(spec["chosen_reply"])

        if v7_trainer._text_violates_served_kv_contract(chosen_wire, check_bare_tokens=False):
            raise ValueError(f"Served 3-4 bit KV contract violation in chosen completion for {spec['id']}: {chosen_wire!r}")
        if "chosen_call" in spec and v7_trainer._call_violates_served_kv_contract(spec["chosen_call"][1]):
            raise ValueError(f"Served 3-4 bit KV contract violation in chosen_call args for {spec['id']}")

        def _oracle(_p: str, _s: Dict[str, Dict[str, Any]], _h: Optional[str]) -> Dict[str, Any]:
            return {"content": chosen_wire, "tool_calls": [], "usage": {"completion_tokens": 24}}

        # Gate 1: Execute and verify BOTH reduced_surface (<=8 tools) AND full_surface (34 tools)
        # Emit SFT/DPO rows on `reduced_surface` (<=8 live tools) and `expanded_16_surface` (16 live tools
        # with hard-negative distractors, strictly <= 4096 conservative SFT tokens).
        ev_full = router.run_task(task, _oracle, surface_mode="full_surface")
        ev_red = router.run_task(task, _oracle, surface_mode="reduced_surface")
        if not ev_full["passed"] or not ev_red["passed"]:
            raise ValueError(
                f"Execution verification failed for {spec['id']}: "
                f"full={ev_full['violations']} reduced={ev_red['violations']}"
            )
        kv_check_verified = True
        row_exec_verified = bool(ev_full["passed"] and ev_red["passed"] and kv_check_verified)

        for surface_mode in ("reduced_surface", "expanded_16_surface"):
            ev = ev_red
            if surface_mode == "reduced_surface":
                _, active_schemas = br.domain_gate_select_schemas(
                    task.user_prompt,
                    router.canonical_bundle,
                    surface=task.surface,
                    surface_mode="reduced_surface",
                )
            else:
                active_schemas = _select_expanded_distractor_schemas(
                    task.user_prompt,
                    router.canonical_bundle,
                    surface=task.surface,
                    target_count=16,
                )
            openai_tools = bre._schemas_to_openai_tools(active_schemas)

            # Turn-1 prompt (with live `<start_function_declaration>` blocks!) -> single validated call / abstention / refusal
            prompt_t1 = render_native_functiongemma_prompt(
                [{"role": "user", "content": task.user_prompt}],
                openai_tools,
            )
            comp_t1 = f"{chosen_wire}<end_of_turn>\n"
            tot_tok = _estimate_tokens_conservative(prompt_t1) + _estimate_tokens_conservative(comp_t1)
            max_observed_tokens = max(max_observed_tokens, tot_tok)
            if tot_tok > MAX_SFT_TOKENS:
                raise ValueError(f"Row {spec['id']} ({surface_mode}) exceeds {MAX_SFT_TOKENS} tokens ({tot_tok})")

            # Gate 2: Contract hygiene verification
            contract.assert_row_safe(
                contract.row(
                    agent="functiongemma",
                    stage=f"{spec['id']}:{surface_mode}",
                    split=split,
                    messages=[
                        {"role": "user", "content": task.user_prompt},
                        {"role": "assistant", "content": chosen_wire},
                    ],
                    rejected=str(spec["rejected_str"]),
                    notes=f"Declaration-aligned {surface_mode} trajectory.",
                    canonical_schema_version=schema_ver,
                    canonical_schema_sha256=schema_sha,
                    execution_verified=row_exec_verified,
                )
            )

            sft_row = {
                "id": f"{spec['id']}_{surface_mode}_t1",
                "family": spec["family"],
                "category": spec["category"],
                "corpus_track": "bounded_router_declaration_aligned",
                "surface_mode": surface_mode,
                "active_schema_count": len(active_schemas),
                "is_anchor": True,
                "measured": False,
                "sha256_verified": False,
                "kv_check_verified": kv_check_verified,
                "execution_verified": row_exec_verified,
                "canonical_schema_version": schema_ver,
                "canonical_schema_sha256": schema_sha,
                "user_text": task.user_prompt,
                "prompt": prompt_t1,
                "completion": comp_t1,
                "estimated_total_tokens": tot_tok,
            }
            (train_sft if split == "train" else valid_sft).append(sft_row)
            seen_prompt_by_split[split].add(prompt_t1.strip())

            # DPO pair (chosen vs concrete Windows/sealed failure counterfactual)
            if split == "train":
                dpo_pairs.append(
                    {
                        "pair_id": f"{spec['id']}_{surface_mode}_dpo",
                        "family": spec["family"],
                        "category": spec["category"],
                        "corpus_track": "bounded_router_declaration_aligned",
                        "surface_mode": surface_mode,
                        "measured": False,
                        "sha256_verified": False,
                        "kv_check_verified": kv_check_verified,
                        "execution_verified": row_exec_verified,
                        "prompt": prompt_t1,
                        "chosen": comp_t1,
                        "rejected": f"{spec['rejected_str']}<end_of_turn>\n",
                    }
                )

            # Multi-turn Wave-38 open-turn `<start_function_response>` grounded completion
            if spec.get("multi_turn_grounding") and ev["execution_receipt"] is not None:
                tool_out_txt = json.dumps(ev["execution_receipt"]["payload"], sort_keys=True, ensure_ascii=False)
                prompt_t2 = render_native_functiongemma_prompt(
                    [
                        {"role": "user", "content": task.user_prompt},
                        {"role": "assistant", "content": chosen_wire},
                        {"role": "tool", "name": task.expected_tool, "content": tool_out_txt},
                    ],
                    openai_tools,
                )
                comp_t2 = f"{ev['final_answer']}<end_of_turn>\n"
                if v7_trainer._text_violates_served_kv_contract(str(ev["final_answer"]), check_bare_tokens=False):
                    raise ValueError(f"Served 3-4 bit KV contract violation in multi-turn completion for {spec['id']}")
                tot_tok2 = _estimate_tokens_conservative(prompt_t2) + _estimate_tokens_conservative(comp_t2)
                max_observed_tokens = max(max_observed_tokens, tot_tok2)
                if tot_tok2 > MAX_SFT_TOKENS:
                    raise ValueError(f"Multi-turn row {spec['id']} exceeds {MAX_SFT_TOKENS} tokens ({tot_tok2})")
                sft_row_t2 = {
                    "id": f"{spec['id']}_{surface_mode}_t2_grounded",
                    "family": spec["family"],
                    "category": f"{spec['category']}_grounded_completion",
                    "corpus_track": "bounded_router_declaration_aligned",
                    "surface_mode": surface_mode,
                    "active_schema_count": len(active_schemas),
                    "is_anchor": True,
                    "measured": False,
                    "sha256_verified": False,
                    "kv_check_verified": kv_check_verified,
                    "execution_verified": row_exec_verified,
                    "canonical_schema_version": schema_ver,
                    "canonical_schema_sha256": schema_sha,
                    "user_text": task.user_prompt,
                    "prompt": prompt_t2,
                    "completion": comp_t2,
                    "estimated_total_tokens": tot_tok2,
                }
                (train_sft if split == "train" else valid_sft).append(sft_row_t2)
                seen_prompt_by_split[split].add(prompt_t2.strip())

            # Targeted 1-step repair trajectory (teaches single-retry schema recovery on reduced_surface)
            if spec.get("bad_initial_for_repair") and surface_mode == "reduced_surface" and split == "train":
                bad_call = str(spec["bad_initial_for_repair"])
                repair_hint = (
                    f"Targeted repair (attempt 1/1): previous call failed schema validation. "
                    f"Emit at most 1 valid call using only schemas {sorted(active_schemas.keys())}."
                )
                prompt_rep = render_native_functiongemma_prompt(
                    [
                        {"role": "user", "content": task.user_prompt},
                        {"role": "assistant", "content": bad_call},
                        {"role": "user", "content": repair_hint},
                    ],
                    openai_tools,
                )
                tot_tok_rep = _estimate_tokens_conservative(prompt_rep) + _estimate_tokens_conservative(comp_t1)
                max_observed_tokens = max(max_observed_tokens, tot_tok_rep)
                if tot_tok_rep > MAX_SFT_TOKENS:
                    raise ValueError(f"Repair row {spec['id']} exceeds {MAX_SFT_TOKENS} tokens ({tot_tok_rep})")
                train_sft.append(
                    {
                        "id": f"{spec['id']}_{surface_mode}_repair1",
                        "family": spec["family"],
                        "category": "bounded_1_step_repair",
                        "corpus_track": "bounded_router_declaration_aligned",
                        "surface_mode": surface_mode,
                        "active_schema_count": len(active_schemas),
                        "is_anchor": True,
                        "measured": False,
                        "sha256_verified": False,
                        "kv_check_verified": kv_check_verified,
                        "execution_verified": row_exec_verified,
                        "canonical_schema_version": schema_ver,
                        "canonical_schema_sha256": schema_sha,
                        "user_text": task.user_prompt,
                        "prompt": prompt_rep,
                        "completion": comp_t1,
                        "estimated_total_tokens": tot_tok_rep,
                    }
                )
                seen_prompt_by_split[split].add(prompt_rep.strip())

    # Gate 4: Strict train/valid split disjointness
    overlap = seen_prompt_by_split["train"] & seen_prompt_by_split["valid"]
    if overlap:
        raise ValueError(f"Train/valid prompt overlap detected: {len(overlap)}")

    files = {
        "train_mlx.jsonl": train_sft,
        "valid_mlx.jsonl": valid_sft,
        "dpo_pairs.jsonl": dpo_pairs,
    }
    sha_map: Dict[str, str] = {}
    for fname, rows in files.items():
        fpath = out_dir / fname
        blob = "".join(json.dumps(r, ensure_ascii=False) + "\n" for r in rows)
        contract.atomic_write_text_safe(fpath, blob, allow_overwrite=True)
        sha_map[fname] = hashlib.sha256(blob.encode("utf-8")).hexdigest()

    all_sft_rows = train_sft + valid_sft
    exec_verified_pct = round(
        100.0 * sum(1 for r in all_sft_rows if r.get("execution_verified") is True and r.get("kv_check_verified") is True)
        / max(1, len(all_sft_rows)),
        2,
    )
    decl_aligned_pct = round(
        100.0 * sum(1 for r in all_sft_rows if "<start_function_declaration>" in str(r.get("prompt") or ""))
        / max(1, len(all_sft_rows)),
        2,
    )
    manifest = {
        "schema_version": SCHEMA_VERSION,
        "generated_at_utc": datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
        "canonical_schema_version": schema_ver,
        "canonical_schema_sha256": schema_sha,
        "native_prompt_template_parity": "src/engine/native_server.rs::format_gemma3_prompt (post-Wave-38)",
        "counts": {
            "train_sft": len(train_sft),
            "valid_sft": len(valid_sft),
            "dpo_pairs": len(dpo_pairs),
            "declaration_aligned_pct": decl_aligned_pct,
            "execution_verified_pct": exec_verified_pct,
        },
        "gates": {
            "token_count_method": "conservative_utf8_byte_upper_bound",
            "max_observed_tokens": max_observed_tokens,
            "max_allowed_tokens": MAX_SFT_TOKENS,
            "train_valid_overlap": 0,
            "sealed_exact_leaks": 0,
            "sealed_fuzzy_leaks": 0,
            "max_observed_sealed_jaccard": round(max_observed_jaccard, 4),
            "max_allowed_sealed_jaccard": MAX_ALLOWED_SEALED_JACCARD,
        },
        "sha256": sha_map,
    }
    contract.atomic_write_text_safe(
        out_dir / "dataset_manifest.json",
        json.dumps(manifest, indent=2, ensure_ascii=False) + "\n",
        allow_overwrite=True,
    )
    return manifest


def main(argv: Optional[Sequence[str]] = None) -> int:
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--out-dir", type=Path, required=True)
    ap.add_argument("--repo-root", type=Path, default=REPO_ROOT)
    args = ap.parse_args(argv)
    manifest = build_bounded_router_dataset(
        Path(os.path.abspath(args.out_dir)),
        repo_root=Path(os.path.abspath(args.repo_root)),
    )
    print(json.dumps(manifest, indent=2, ensure_ascii=False))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
