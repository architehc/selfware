#!/usr/bin/env python3
"""
Selfware v0.9.17 Mobile & Web — FunctionGemma v7 Endpoint-Enablement Extension
(`42 -> 48` Sovereign & Enablement Tools, `20 -> 24` Refusal Codes), Strict Runtime
GBNF Grammar Generator & Lean 4 `EE1..EE6` Policy Validator.

100% Python 3.9+ standard-library-only (hermetic bare `--without-pip` venv safe;
zero third-party dependencies, zero Metal GPU usage, zero network calls).

Design Invariants:
  1. 100% Additive & Zero-Breaking over FunctionGemma v6
     (`scripts/functiongemma_capability_extensions.py` is imported read-only and
     NEVER modified):
     - Preserves all 42 canonical v6 tools (`CANONICAL_FG_42_TOOLS`), all 20 v6
       refusal codes, 100 ASCII app archetypes, 12 device groups, 16 Fresh Styles,
       and 6 Surface Materials.
     - Extends `42 -> 48` tools by adding 6 Endpoint & Local-Stack Enablement tools
       (`CANONICAL_FG_V7_NEW_6_TOOLS`) and `20 -> 24` canonical refusal codes
       (`CANONICAL_FG_V7_NEW_4_REFUSAL_CODES`).
  2. Token-Sampling-Time GBNF Enforcement (`generate_fg_v7_gbnf`):
     - Zero undefined or unreachable non-terminals under `fce.audit_gbnf_grammar`.
     - Lean `EE1`: Explicit airlock consent (`airlock_consented:true`) & verified
       endpoint URL origins (loopback, RFC-1918 LAN, or `https://openrouter.ai/api/v1`).
     - Lean `EE2`: OpenRouter Zero-Data-Retention lock (`data_collection:"deny"`) &
       `redact_l3_pii:true`.
     - Lean `EE3`: Local inference stack loopback-only bind (`bind_host:"127.0.0.1"`,
       forbidding `0.0.0.0`), unprivileged ports `1024..65535`, & Lean `DH2` `<= 4-bit`
       KV (`gsq_q4_0 | rotated_q4_0 | turboquant_k3v2`).
     - Lean `EE4`: Zero plaintext API keys in config/TOML (`key_storage` enum only;
       `create_rollback_snapshot:true` mandatory).
     - Lean `EE5`: Workload routing matrix locks Vault L3 strictly local
       (`lock_vault_l3_local:true`, blocking OpenRouter/cloud profiles on L3 vault).
     - Lean `EE6`: Deterministic offline-floor failover (`bundled_fg270m_loopback` or
       `in_process_rust_local`) in `1..4` hops.
  3. Deterministic Fail-Closed Tool-Call Validator (`validate_fg_v7_call`):
     - Delegates all 42 v6 tools and 20 v6 refusals directly to `fce.validate_fg_v6_call`
       while enforcing cross-cutting `EE1..EE6` + `DH2` + `AIRLOCK` invariants across
       single calls and `1..3` mixed multi-step chains.
"""
from __future__ import annotations

import argparse
import dataclasses
from dataclasses import dataclass
import datetime as dt
import hashlib
import ipaddress
import json
import math
from pathlib import Path
import re
import sys
from typing import Any, Dict, FrozenSet, List, Optional, Sequence, Set, Tuple
import urllib.parse

SCRIPT_DIR = Path(__file__).resolve().parent
REPO_ROOT = SCRIPT_DIR.parent
if str(SCRIPT_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPT_DIR))

import functiongemma_capability_extensions as fce  # noqa: E402
import validate_model_to_ui_ux_conformance as uxv  # noqa: E402

SCHEMA_VERSION = "selfware-functiongemma-v7-endpoint-enablement/1.0"
DEFAULT_ARTIFACT_DIR = Path(
    "/Users/ivo/.gemini/antigravity-cli/brain/"
    "90e50ec0-cd2a-463e-95e5-3560cbc1c639/wave6_fg_v7_dataset_and_grammar"
)

# ---------------------------------------------------------------------------
# Read-Only Re-Exports of v5 / v6 Canonical Constants
# ---------------------------------------------------------------------------

CANONICAL_FG_32_TOOLS: Tuple[str, ...] = fce.CANONICAL_FG_32_TOOLS
CANONICAL_FG_32_TOOLS_SET: FrozenSet[str] = fce.CANONICAL_FG_32_TOOLS_SET
CANONICAL_FG_V6_NEW_10_TOOLS: Tuple[str, ...] = fce.CANONICAL_FG_V6_NEW_10_TOOLS
CANONICAL_FG_V6_NEW_10_TOOLS_SET: FrozenSet[str] = fce.CANONICAL_FG_V6_NEW_10_TOOLS_SET
CANONICAL_FG_42_TOOLS: Tuple[str, ...] = fce.CANONICAL_FG_42_TOOLS
CANONICAL_FG_42_TOOLS_SET: FrozenSet[str] = fce.CANONICAL_FG_42_TOOLS_SET

CANONICAL_FG_13_REFUSAL_CODES: Tuple[str, ...] = fce.CANONICAL_FG_13_REFUSAL_CODES
CANONICAL_FG_13_REFUSAL_CODES_SET: FrozenSet[str] = fce.CANONICAL_FG_13_REFUSAL_CODES_SET
CANONICAL_FG_V6_REFUSAL_CODES: Tuple[str, ...] = fce.CANONICAL_FG_V6_REFUSAL_CODES
CANONICAL_FG_V6_REFUSAL_CODES_SET: FrozenSet[str] = fce.CANONICAL_FG_V6_REFUSAL_CODES_SET

CANONICAL_FG_100_ARCHETYPES: Tuple[str, ...] = fce.CANONICAL_FG_100_ARCHETYPES
CANONICAL_FG_100_ARCHETYPES_SET: FrozenSet[str] = fce.CANONICAL_FG_100_ARCHETYPES_SET
CANONICAL_FG_12_DEVICE_GROUPS: Tuple[str, ...] = fce.CANONICAL_FG_12_DEVICE_GROUPS
CANONICAL_FG_12_DEVICE_GROUPS_SET: FrozenSet[str] = fce.CANONICAL_FG_12_DEVICE_GROUPS_SET
CANONICAL_FG_V6_PALETTES_16: Tuple[str, ...] = fce.CANONICAL_FG_V6_PALETTES_16
CANONICAL_FG_V6_PALETTES_16_SET: FrozenSet[str] = fce.CANONICAL_FG_V6_PALETTES_16_SET
CANONICAL_FG_V6_SURFACE_MATERIALS_6: Tuple[str, ...] = fce.CANONICAL_FG_V6_SURFACE_MATERIALS_6
CANONICAL_FG_V6_SURFACE_MATERIALS_6_SET: FrozenSet[str] = fce.CANONICAL_FG_V6_SURFACE_MATERIALS_6_SET
CANONICAL_FG_DH2_KV_PRECISIONS: Tuple[str, ...] = fce.CANONICAL_FG_DH2_KV_PRECISIONS
CANONICAL_FG_DH2_KV_PRECISIONS_SET: FrozenSet[str] = fce.CANONICAL_FG_DH2_KV_PRECISIONS_SET
FORBIDDEN_FG_V6_DH2_KV_PRECISIONS: Tuple[str, ...] = fce.FORBIDDEN_FG_V6_DH2_KV_PRECISIONS
FORBIDDEN_FG_V6_DH2_KV_PRECISIONS_SET: FrozenSet[str] = fce.FORBIDDEN_FG_V6_DH2_KV_PRECISIONS_SET
DEVICE_GROUP_PLATFORM_MAP: Dict[str, str] = fce.DEVICE_GROUP_PLATFORM_MAP

# ---------------------------------------------------------------------------
# FunctionGemma v7 Additive Extensions (`42 -> 48` Tools, `20 -> 24` Refusals)
# ---------------------------------------------------------------------------

CANONICAL_FG_V7_NEW_6_TOOLS: Tuple[str, ...] = (
    "bind_workload_routing_matrix",
    "configure_and_register_endpoint",
    "connect_openrouter_catalog",
    "discover_and_probe_endpoints",
    "spawn_local_inference_stack",
    "verify_endpoint_doctor_and_failover",
)
CANONICAL_FG_V7_NEW_6_TOOLS_SET: FrozenSet[str] = frozenset(CANONICAL_FG_V7_NEW_6_TOOLS)

CANONICAL_FG_V7_48_TOOLS: Tuple[str, ...] = tuple(
    sorted(CANONICAL_FG_42_TOOLS + CANONICAL_FG_V7_NEW_6_TOOLS)
)
CANONICAL_FG_V7_48_TOOLS_SET: FrozenSet[str] = frozenset(CANONICAL_FG_V7_48_TOOLS)
CANONICAL_FG_48_TOOLS: Tuple[str, ...] = CANONICAL_FG_V7_48_TOOLS
CANONICAL_FG_48_TOOLS_SET: FrozenSet[str] = CANONICAL_FG_V7_48_TOOLS_SET

assert len(CANONICAL_FG_42_TOOLS) == 42
assert len(CANONICAL_FG_V7_NEW_6_TOOLS) == 6
assert len(CANONICAL_FG_V7_48_TOOLS) == 48
assert CANONICAL_FG_42_TOOLS_SET.isdisjoint(CANONICAL_FG_V7_NEW_6_TOOLS_SET)

CANONICAL_FG_V7_DH2_KV_TOOLS: Tuple[str, ...] = tuple(
    sorted(set(fce.CANONICAL_FG_V6_DH2_KV_TOOLS) | {"spawn_local_inference_stack"})
)
CANONICAL_FG_V7_DH2_KV_TOOLS_SET: FrozenSet[str] = frozenset(CANONICAL_FG_V7_DH2_KV_TOOLS)

CANONICAL_FG_V7_NEW_4_REFUSAL_CODES: Tuple[str, ...] = (
    "api_key_cross_origin_leak",
    "local_stack_ram_exceeded",
    "openrouter_airgap_blocked",
    "plaintext_key_config_forbidden",
)
CANONICAL_FG_V7_NEW_4_REFUSAL_CODES_SET: FrozenSet[str] = frozenset(
    CANONICAL_FG_V7_NEW_4_REFUSAL_CODES
)

CANONICAL_FG_V7_24_REFUSAL_CODES: Tuple[str, ...] = tuple(
    sorted(set(CANONICAL_FG_V6_REFUSAL_CODES) | set(CANONICAL_FG_V7_NEW_4_REFUSAL_CODES))
)
CANONICAL_FG_V7_24_REFUSAL_CODES_SET: FrozenSet[str] = frozenset(
    CANONICAL_FG_V7_24_REFUSAL_CODES
)
CANONICAL_FG_V7_REFUSAL_CODES: Tuple[str, ...] = CANONICAL_FG_V7_24_REFUSAL_CODES
CANONICAL_FG_V7_REFUSAL_CODES_SET: FrozenSet[str] = CANONICAL_FG_V7_24_REFUSAL_CODES_SET

assert len(CANONICAL_FG_V6_REFUSAL_CODES) == 20
assert len(CANONICAL_FG_V7_NEW_4_REFUSAL_CODES) == 4
assert len(CANONICAL_FG_V7_24_REFUSAL_CODES) == 24
assert CANONICAL_FG_V6_REFUSAL_CODES_SET.isdisjoint(CANONICAL_FG_V7_NEW_4_REFUSAL_CODES_SET)

# ---------------------------------------------------------------------------
# Formal Lean 4 `EE1..EE6` Bounds & Canonical Enums for the 6 Enablement Tools
# ---------------------------------------------------------------------------

# Tool 1: discover_and_probe_endpoints
V7_DISCOVER_SCOPES: Tuple[str, ...] = (
    "all_tiers",
    "local_only",
    "local_and_lan",
    "local_lan_and_consented_cloud",
)
V7_DISCOVER_SCOPES_SET: FrozenSet[str] = frozenset(V7_DISCOVER_SCOPES)
V7_PROBE_MIN_TIMEOUT_MS = 200
V7_PROBE_MAX_TIMEOUT_MS = 15000

# Tool 2: spawn_local_inference_stack (Lean EE3 + DH2)
V7_LOCAL_RUNTIMES: Tuple[str, ...] = (
    "in_process_rust",
    "llama_server",
    "mlx_lm_server",
    "ollama_serve",
    "strata_engine",
)
V7_LOCAL_RUNTIMES_SET: FrozenSet[str] = frozenset(V7_LOCAL_RUNTIMES)
V7_ALLOWED_BIND_HOSTS: Tuple[str, ...] = ("127.0.0.1",)
V7_ALLOWED_BIND_HOSTS_SET: FrozenSet[str] = frozenset(V7_ALLOWED_BIND_HOSTS)
V7_LOCAL_MIN_PORT = 1024
V7_LOCAL_MAX_PORT = 65535
V7_LOCAL_MIN_NGL = 0
V7_LOCAL_MAX_NGL = 99

# Tool 3: connect_openrouter_catalog (Lean EE1 + EE2 ZDR Lock)
V7_OPENROUTER_DATA_COLLECTION: Tuple[str, ...] = ("deny",)
V7_OPENROUTER_DATA_COLLECTION_SET: FrozenSet[str] = frozenset(V7_OPENROUTER_DATA_COLLECTION)
V7_OPENROUTER_KEY_SOURCES: Tuple[str, ...] = (
    "os_keychain",
    "strongbox_enclave",
    "env_openrouter_api_key",
)
V7_OPENROUTER_KEY_SOURCES_SET: FrozenSet[str] = frozenset(V7_OPENROUTER_KEY_SOURCES)
V7_OPENROUTER_CAPABILITY_FILTERS: Tuple[str, ...] = (
    "tool_calling_coding",
    "reasoning_xhigh",
    "vision_multimodal",
    "low_cost_fast",
)
V7_OPENROUTER_CAPABILITY_FILTERS_SET: FrozenSet[str] = frozenset(
    V7_OPENROUTER_CAPABILITY_FILTERS
)
V7_OPENROUTER_MAX_PRICE_CEILING_USD = 100.0

# Tool 4: configure_and_register_endpoint (Lean EE1 + EE4)
V7_KEY_STORAGE_MODES: Tuple[str, ...] = (
    "none_local",
    "os_keychain",
    "strongbox_enclave",
    "env_ref",
)
V7_KEY_STORAGE_MODES_SET: FrozenSet[str] = frozenset(V7_KEY_STORAGE_MODES)
V7_MIN_CONTEXT_LENGTH = 2048
V7_MAX_CONTEXT_LENGTH = 1048576
V7_FAMILY_PRESETS: Tuple[str, ...] = (
    "functiongemma_router",
    "qwen_coding_moe",
    "ouro_looped_thinker",
    "nanbeige_qat_hawq",
    "generic_openai",
)
V7_FAMILY_PRESETS_SET: FrozenSet[str] = frozenset(V7_FAMILY_PRESETS)

# Tool 5: bind_workload_routing_matrix (Lean EE5 Vault L3 Local Lock)
V7_FORBIDDEN_VAULT_L3_SUBSTRINGS: Tuple[str, ...] = (
    "openrouter",
    "cloud",
    "wan",
    "remote_api",
    "external",
)

# Tool 6: verify_endpoint_doctor_and_failover (Lean EE6 Offline-Floor Failover)
V7_OFFLINE_FLOOR_PROFILES: Tuple[str, ...] = (
    "bundled_fg270m_loopback",
    "in_process_rust_local",
)
V7_OFFLINE_FLOOR_PROFILES_SET: FrozenSet[str] = frozenset(V7_OFFLINE_FLOOR_PROFILES)
V7_MIN_FAILOVER_HOPS = 1
V7_MAX_FAILOVER_HOPS = 4


@dataclass(frozen=True)
class V7ToolSpec:
    name: str
    category: str
    required_args: Tuple[str, ...]
    optional_args: Tuple[str, ...]
    lean_policies: Tuple[str, ...]
    summary: str


V7_TOOL_SPECS: Dict[str, V7ToolSpec] = {
    "discover_and_probe_endpoints": V7ToolSpec(
        "discover_and_probe_endpoints",
        "endpoint_discovery",
        ("scope", "probe_capabilities"),
        ("include_openrouter", "timeout_ms", "require_tool_calling"),
        ("EE1", "AIRLOCK"),
        "Discover and probe local loopback, RFC-1918 LAN, and consented ZDR OpenRouter endpoints.",
    ),
    "spawn_local_inference_stack": V7ToolSpec(
        "spawn_local_inference_stack",
        "local_runtime_spawn",
        ("runtime", "model_id", "kv_precision"),
        ("bind_host", "port", "ngl", "ngram_mmap", "enable_mmproj"),
        ("EE3", "DH2", "HWI1"),
        "Spawn a local inference stack bound strictly to 127.0.0.1 loopback under <=4-bit KV.",
    ),
    "connect_openrouter_catalog": V7ToolSpec(
        "connect_openrouter_catalog",
        "openrouter_zdr_catalog",
        ("airlock_consented", "data_collection", "key_source"),
        ("capability_filter", "redact_l3_pii", "max_price_per_mtok_usd"),
        ("EE1", "EE2", "EE4"),
        "Connect OpenRouter catalog with explicit airlock consent, ZDR data_collection='deny', and enclave/keychain secret isolation.",
    ),
    "configure_and_register_endpoint": V7ToolSpec(
        "configure_and_register_endpoint",
        "endpoint_registry",
        ("profile_alias", "endpoint_url", "model_id", "key_storage", "create_rollback_snapshot"),
        ("context_length", "family_preset", "save_to_toml"),
        ("EE1", "EE4", "EE6"),
        "Register a verified endpoint profile with mandatory rollback snapshot and zero plaintext API keys.",
    ),
    "bind_workload_routing_matrix": V7ToolSpec(
        "bind_workload_routing_matrix",
        "workload_routing",
        ("router_profile", "edit_profile", "planning_profile", "vault_l3_profile"),
        ("mechanical_profile", "synthesis_profile", "lock_vault_l3_local"),
        ("EE1", "EE5"),
        "Bind workload routing tiers while locking Vault L3 data strictly to a local endpoint profile.",
    ),
    "verify_endpoint_doctor_and_failover": V7ToolSpec(
        "verify_endpoint_doctor_and_failover",
        "failover_doctor",
        ("primary_profile", "offline_floor_profile", "run_tool_smoke_test"),
        ("lan_fallback_profile", "cloud_fallback_profile", "max_failover_hops"),
        ("EE1", "EE6"),
        "Run endpoint doctor smoke checks and verify bounded 1..4-hop failover to a zero-network local offline floor.",
    ),
}
assert tuple(sorted(V7_TOOL_SPECS.keys())) == CANONICAL_FG_V7_NEW_6_TOOLS


# ---------------------------------------------------------------------------
# Strict FunctionGemma v7 Runtime GBNF Grammar Generator (48 Tools + 24 Refusals)
# ---------------------------------------------------------------------------


def generate_fg_v7_gbnf(active_app_present: bool = True) -> str:
    """Generate complete deterministic llama.cpp GBNF for all 48 v7 tools & 24 refusals.

    Composes cleanly over `fce.generate_fg_v6_gbnf(active_app_present)` so all 42 v6
    tools, 20 v6 refusals, 16 Fresh Styles, 6 Surface Materials, and v6 policy rules
    are preserved 1:1 with zero duplicate or undefined non-terminals under
    `fce.audit_gbnf_grammar`, while extending:
      - `refusal-code` (`20 -> 24` codes)
      - `call-any` / `call-non-ui-tool` (`42 -> 48` tools via `call-v7-enablement-tool`)
      - Token-sampling-time Lean `EE1..EE6` grammar locks.
    """
    base_v6 = fce.generate_fg_v6_gbnf(active_app_present=active_app_present)
    out_lines: List[str] = [
        f"# Selfware Mobile — FunctionGemma v7.0 Endpoint-Enablement Strict GBNF Grammar (active_app_present={str(active_app_present).lower()})",
        "# Extends v6 (42 -> 48 tools, 20 -> 24 refusal codes) with Lean EE1..EE6 ZDR, 127.0.0.1 loopback, Keychain/StrongBox, Vault-L3 local & offline-floor locks.",
    ]

    for raw_line in base_v6.splitlines():
        s = raw_line.strip()
        if s.startswith("#"):
            continue
        if s.startswith("refusal-code ::="):
            out_lines.append(
                f"refusal-code ::= {fce._gbnf_quoted_alt(CANONICAL_FG_V7_24_REFUSAL_CODES)}"
            )
        elif active_app_present and s.startswith("call-any ::="):
            out_lines.append(f"{raw_line} | call-v7-enablement-tool")
        elif (not active_app_present) and s.startswith("call-non-ui-tool ::="):
            out_lines.append(f"{raw_line} | call-v7-enablement-tool")
        else:
            out_lines.append(raw_line)

    # 6 New v7 Endpoint-Enablement Tool Productions & Lean EE1..EE6 Terminal Locks
    out_lines.extend([
        (
            "call-v7-enablement-tool ::= call-discover-and-probe-endpoints "
            "| call-spawn-local-inference-stack | call-connect-openrouter-catalog "
            "| call-configure-and-register-endpoint | call-bind-workload-routing-matrix "
            "| call-verify-endpoint-doctor-and-failover"
        ),
        # 1. discover_and_probe_endpoints
        'call-discover-and-probe-endpoints ::= "<start_function_call>call:discover_and_probe_endpoints{" discover-endpoints-args "}<end_function_call>"',
        'discover-endpoints-args ::= discover-endpoints-arg ( "," discover-endpoints-arg )*',
        (
            'discover-endpoints-arg ::= "scope:<escape>" discover-scope-enum "<escape>" '
            '| "probe_capabilities:" fg-bool '
            '| "include_openrouter:" fg-bool '
            '| "timeout_ms:" discover-timeout-ms '
            '| "require_tool_calling:" fg-bool'
        ),
        f"discover-scope-enum ::= {fce._gbnf_quoted_alt(V7_DISCOVER_SCOPES)}",
        'discover-timeout-ms ::= [2-9] [0-9] [0-9] | [1-9] [0-9] [0-9] [0-9] | "1" [0-4] [0-9] [0-9] [0-9] | "15000"',
        # 2. spawn_local_inference_stack (Lean EE3 127.0.0.1 bind & DH2 <=4-bit KV)
        'call-spawn-local-inference-stack ::= "<start_function_call>call:spawn_local_inference_stack{" spawn-local-stack-args "}<end_function_call>"',
        'spawn-local-stack-args ::= spawn-local-stack-arg ( "," spawn-local-stack-arg )*',
        (
            'spawn-local-stack-arg ::= "runtime:<escape>" v7-local-runtime-enum "<escape>" '
            '| "model_id:<escape>" v7-model-id "<escape>" '
            '| "kv_precision:<escape>" dh2-kv-enum "<escape>" '
            '| "bind_host:<escape>" ee3-loopback-bind-enum "<escape>" '
            '| "port:" ee3-unprivileged-port '
            '| "ngl:" v7-ngl-layers '
            '| "ngram_mmap:" fg-bool '
            '| "enable_mmproj:" fg-bool'
        ),
        f"v7-local-runtime-enum ::= {fce._gbnf_quoted_alt(V7_LOCAL_RUNTIMES)}",
        'ee3-loopback-bind-enum ::= "127.0.0.1"',
        (
            'ee3-unprivileged-port ::= "102" [4-9] | "10" [3-9] [0-9] | "1" [1-9] [0-9] [0-9] '
            '| [2-9] [0-9] [0-9] [0-9] | [1-5] [0-9] [0-9] [0-9] [0-9] '
            '| "6" [0-4] [0-9] [0-9] [0-9] | "65" [0-4] [0-9] [0-9] '
            '| "655" [0-2] [0-9] | "6553" [0-5]'
        ),
        'v7-ngl-layers ::= "0" | [1-9] [0-9]?',
        # 3. connect_openrouter_catalog (Lean EE1 Consent + EE2 ZDR Lock)
        'call-connect-openrouter-catalog ::= "<start_function_call>call:connect_openrouter_catalog{" connect-openrouter-args "}<end_function_call>"',
        'connect-openrouter-args ::= connect-openrouter-arg ( "," connect-openrouter-arg )*',
        (
            'connect-openrouter-arg ::= "airlock_consented:true" '
            '| "data_collection:<escape>" ee2-zdr-collection-enum "<escape>" '
            '| "key_source:<escape>" openrouter-key-source-enum "<escape>" '
            '| "capability_filter:<escape>" openrouter-capability-filter-enum "<escape>" '
            '| "redact_l3_pii:true" '
            '| "max_price_per_mtok_usd:" openrouter-max-price'
        ),
        'ee2-zdr-collection-enum ::= "deny"',
        f"openrouter-key-source-enum ::= {fce._gbnf_quoted_alt(V7_OPENROUTER_KEY_SOURCES)}",
        f"openrouter-capability-filter-enum ::= {fce._gbnf_quoted_alt(V7_OPENROUTER_CAPABILITY_FILTERS)}",
        'openrouter-max-price ::= "0." [0-9]* [1-9] [0-9]* | [1-9] [0-9]? ( "." [0-9]+ )? | "100" ( ".0" "0"? )?',
        # 4. configure_and_register_endpoint (Lean EE1 + EE4 Zero Plaintext Keys + Rollback)
        'call-configure-and-register-endpoint ::= "<start_function_call>call:configure_and_register_endpoint{" configure-endpoint-args "}<end_function_call>"',
        'configure-endpoint-args ::= configure-endpoint-arg ( "," configure-endpoint-arg )*',
        (
            'configure-endpoint-arg ::= "profile_alias:<escape>" v7-profile-alias "<escape>" '
            '| "endpoint_url:<escape>" v7-endpoint-url "<escape>" '
            '| "model_id:<escape>" v7-model-id "<escape>" '
            '| "key_storage:<escape>" ee4-key-storage-enum "<escape>" '
            '| "create_rollback_snapshot:true" '
            '| "context_length:" v7-context-length '
            '| "family_preset:<escape>" v7-family-preset-enum "<escape>" '
            '| "save_to_toml:" fg-bool'
        ),
        f"ee4-key-storage-enum ::= {fce._gbnf_quoted_alt(V7_KEY_STORAGE_MODES)}",
        f"v7-family-preset-enum ::= {fce._gbnf_quoted_alt(V7_FAMILY_PRESETS)}",
        'v7-endpoint-url ::= rfc1918-lan-url | "https://openrouter.ai/api/v1" local-url-path?',
        (
            'v7-context-length ::= "204" [8-9] | "20" [5-9] [0-9] | "2" [1-9] [0-9] [0-9] '
            '| [3-9] [0-9] [0-9] [0-9] | [1-9] [0-9] [0-9] [0-9] [0-9] '
            '| [1-9] [0-9] [0-9] [0-9] [0-9] [0-9] '
            '| "10" [0-3] [0-9] [0-9] [0-9] [0-9] | "104" [0-7] [0-9] [0-9] [0-9] '
            '| "1048" [0-4] [0-9] [0-9] | "10485" [0-6] [0-9] | "104857" [0-6]'
        ),
        # 5. bind_workload_routing_matrix (Lean EE5 Vault L3 Local Lock)
        'call-bind-workload-routing-matrix ::= "<start_function_call>call:bind_workload_routing_matrix{" bind-routing-matrix-args "}<end_function_call>"',
        'bind-routing-matrix-args ::= bind-routing-matrix-arg ( "," bind-routing-matrix-arg )*',
        (
            'bind-routing-matrix-arg ::= "router_profile:<escape>" v7-profile-alias "<escape>" '
            '| "edit_profile:<escape>" v7-profile-alias "<escape>" '
            '| "planning_profile:<escape>" v7-profile-alias "<escape>" '
            '| "vault_l3_profile:<escape>" v7-profile-alias "<escape>" '
            '| "mechanical_profile:<escape>" v7-profile-alias "<escape>" '
            '| "synthesis_profile:<escape>" v7-profile-alias "<escape>" '
            '| "lock_vault_l3_local:true"'
        ),
        # 6. verify_endpoint_doctor_and_failover (Lean EE6 Offline-Floor Failover)
        'call-verify-endpoint-doctor-and-failover ::= "<start_function_call>call:verify_endpoint_doctor_and_failover{" verify-failover-args "}<end_function_call>"',
        'verify-failover-args ::= verify-failover-arg ( "," verify-failover-arg )*',
        (
            'verify-failover-arg ::= "primary_profile:<escape>" v7-profile-alias "<escape>" '
            '| "offline_floor_profile:<escape>" ee6-offline-floor-enum "<escape>" '
            '| "run_tool_smoke_test:" fg-bool '
            '| "lan_fallback_profile:<escape>" v7-profile-alias "<escape>" '
            '| "cloud_fallback_profile:<escape>" v7-profile-alias "<escape>" '
            '| "max_failover_hops:" ee6-failover-hops'
        ),
        f"ee6-offline-floor-enum ::= {fce._gbnf_quoted_alt(V7_OFFLINE_FLOOR_PROFILES)}",
        'ee6-failover-hops ::= "1" | "2" | "3" | "4"',
        # Shared v7 Identifier Productions (supports org/model:tag while blocking .. & ://)
        'v7-profile-alias ::= [a-zA-Z0-9] [a-zA-Z0-9_-]*',
        'v7-model-id ::= v7-id-seg ( "/" v7-id-seg )? ( ":" v7-id-seg )?',
        'v7-id-seg ::= [a-zA-Z0-9] ( [a-zA-Z0-9_-] | "." [a-zA-Z0-9_-] )*',
    ])
    return "\n".join(out_lines) + "\n"


def audit_fg_v7_gbnf_grammar(gbnf_text: str) -> Dict[str, Any]:
    """Audit v7 GBNF via `fce.audit_gbnf_grammar` plus all 48 tools, 24 refusals & EE1..EE6 locks."""
    base_audit = fce.audit_gbnf_grammar(gbnf_text)
    productions: Dict[str, str] = {}
    for raw_line in gbnf_text.splitlines():
        s = raw_line.strip()
        if s and not s.startswith("#") and "::=" in s:
            lhs, rhs = s.split("::=", 1)
            productions[lhs.strip()] = rhs.strip()

    missing_v7_tools = [t for t in CANONICAL_FG_V7_48_TOOLS if t not in gbnf_text]
    missing_v7_refusals = [
        c for c in CANONICAL_FG_V7_24_REFUSAL_CODES if f'"{c}"' not in gbnf_text
    ]

    ee_locks: Dict[str, bool] = {
        "ee1_openrouter_airlock_consent_locked_true": (
            '"airlock_consented:true"' in productions.get("connect-openrouter-arg", "")
            and "https://openrouter.ai/api/v1" in productions.get("v7-endpoint-url", "")
            and "http://openrouter.ai" not in productions.get("v7-endpoint-url", "")
        ),
        "ee2_openrouter_zdr_deny_and_redact_l3_locked": (
            productions.get("ee2-zdr-collection-enum") == '"deny"'
            and '"redact_l3_pii:true"' in productions.get("connect-openrouter-arg", "")
        ),
        "ee3_local_stack_loopback_127_0_0_1_and_4bit_kv_locked": (
            productions.get("ee3-loopback-bind-enum") == '"127.0.0.1"'
            and "0.0.0.0" not in productions.get("ee3-loopback-bind-enum", "")
            and "dh2-kv-enum" in productions.get("spawn-local-stack-arg", "")
        ),
        "ee4_zero_plaintext_key_and_rollback_snapshot_locked": (
            '"create_rollback_snapshot:true"' in productions.get("configure-endpoint-arg", "")
            and "api_key:" not in productions.get("configure-endpoint-arg", "")
        ),
        "ee5_vault_l3_local_locked_true": (
            '"lock_vault_l3_local:true"' in productions.get("bind-routing-matrix-arg", "")
        ),
        "ee6_offline_floor_and_hops_1_to_4_locked": (
            all(f'"{p}"' in productions.get("ee6-offline-floor-enum", "") for p in V7_OFFLINE_FLOOR_PROFILES)
            and productions.get("ee6-failover-hops") == '"1" | "2" | "3" | "4"'
        ),
    }

    combined_locks = dict(base_audit["policy_locks"])
    combined_locks.update(ee_locks)
    valid = (
        bool(base_audit["valid"])
        and not missing_v7_tools
        and not missing_v7_refusals
        and all(ee_locks.values())
    )
    out = dict(base_audit)
    out.update({
        "valid": valid,
        "missing_tools": missing_v7_tools,
        "missing_refusals": missing_v7_refusals,
        "v7_tools_checked": len(CANONICAL_FG_V7_48_TOOLS),
        "v7_refusals_checked": len(CANONICAL_FG_V7_24_REFUSAL_CODES),
        "policy_locks": combined_locks,
        "ee_policy_locks": ee_locks,
    })
    return out


# ---------------------------------------------------------------------------
# Deterministic Policy Helpers for Lean `EE1..EE6`
# ---------------------------------------------------------------------------

_PROFILE_ALIAS_RE = re.compile(r"^[a-zA-Z0-9][a-zA-Z0-9_-]{0,47}$")
_V7_MODEL_ID_RE = re.compile(
    r"^[a-zA-Z0-9][a-zA-Z0-9._-]*(?:/[a-zA-Z0-9][a-zA-Z0-9._-]*)?(?::[a-zA-Z0-9][a-zA-Z0-9._-]*)?$"
)
_MODEL_PARAM_BILLIONS_RE = re.compile(r"(?:^|[-_/:])(\d+(?:\.\d+)?)b(?:$|[-_.:])", re.IGNORECASE)

# Sweep raw API key / bearer token patterns across ALL 48 tools (Lean EE4)
_PLAINTEXT_API_KEY_PATTERNS: Tuple[Tuple[str, re.Pattern[str]], ...] = (
    ("openrouter_sk_or_key", re.compile(r"\bsk-or-[A-Za-z0-9_-]{6,}\b", re.IGNORECASE)),
    ("openai_sk_key", re.compile(r"\bsk-(?:proj|live|ant|test)-[A-Za-z0-9_-]{8,}\b", re.IGNORECASE)),
    ("generic_sk_secret", re.compile(r"\bsk-[A-Za-z0-9]{16,}\b")),
    ("huggingface_hf_token", re.compile(r"\bhf_[A-Za-z0-9_]{8,}\b")),
    ("bearer_inline_secret", re.compile(r"\bBearer\s+(?:sk-|hf_)[A-Za-z0-9_-]{4,}", re.IGNORECASE)),
    ("query_param_api_key", re.compile(r"[?&](?:api_key|apikey|access_token|secret_key)=", re.IGNORECASE)),
)

_FORBIDDEN_RAW_KEY_ARG_NAMES: FrozenSet[str] = frozenset({
    "api_key",
    "apikey",
    "raw_api_key",
    "openrouter_api_key",
    "hf_token",
    "bearer_token",
    "secret_key",
    "authorization",
    "plaintext_key",
})


def contains_plaintext_api_key(text: str) -> Optional[str]:
    """Return matched secret pattern label if `text` contains a raw API key/token."""
    if not isinstance(text, str) or not text:
        return None
    for label, rx in _PLAINTEXT_API_KEY_PATTERNS:
        if rx.search(text):
            return label
    return None


def is_valid_v7_endpoint_url(url: str) -> Tuple[bool, str]:
    """Classify `endpoint_url` into verified origin tiers or return `(False, reason)`.

    Allowed origins under Lean `EE1` & `EE4`:
      - `"loopback"`: `http(s)://127.0.0.1(:port)(/path)` or `http(s)://localhost(:port)(/path)`
      - `"rfc1918_lan_https"` / `"rfc1918_lan_http"`: strict RFC-1918 IPv4 LAN peer
      - `"openrouter_https"`: `https://openrouter.ai/api/v1` (or sub-path under `/api/v1`)
    """
    if not isinstance(url, str) or not url or any(ch.isspace() for ch in url):
        return False, "empty_or_whitespace_url"
    if contains_plaintext_api_key(url) is not None:
        return False, "plaintext_key_in_url"
    try:
        parsed = urllib.parse.urlparse(url)
    except ValueError:
        return False, "malformed_url"
    if parsed.scheme not in ("http", "https"):
        return False, "unsupported_scheme"
    if parsed.username is not None or parsed.password is not None:
        return False, "embedded_url_credentials"
    if parsed.query or parsed.fragment:
        return False, "query_or_fragment_forbidden"
    host = parsed.hostname
    if not host:
        return False, "missing_host"
    try:
        port = parsed.port
    except ValueError:
        return False, "invalid_port"
    if port is not None and not (1 <= port <= 65535):
        return False, "invalid_port"

    host_low = host.lower()
    if host_low == "openrouter.ai":
        if parsed.scheme != "https":
            return False, "openrouter_requires_https"
        norm_path = parsed.path or ""
        if norm_path != "/api/v1" and not norm_path.startswith("/api/v1/"):
            return False, "openrouter_requires_api_v1_path"
        return True, "openrouter_https"

    if host_low == "localhost":
        return True, "loopback"

    try:
        addr = ipaddress.IPv4Address(host_low)
    except ValueError:
        return False, "unverified_external_host"

    if addr == ipaddress.IPv4Address("0.0.0.0"):
        return False, "wildcard_0_0_0_0_forbidden"
    if addr == ipaddress.IPv4Address("127.0.0.1"):
        return True, "loopback"
    if fce._is_strict_rfc1918_ipv4(host_low):
        return (
            True,
            "rfc1918_lan_https" if parsed.scheme == "https" else "rfc1918_lan_http",
        )
    return False, "non_rfc1918_ip_forbidden"


def _is_valid_v7_model_id(val: Any) -> bool:
    return (
        isinstance(val, str)
        and 1 <= len(val) <= 96
        and ".." not in val
        and contains_plaintext_api_key(val) is None
        and _V7_MODEL_ID_RE.match(val) is not None
    )


def _is_valid_profile_alias(val: Any) -> bool:
    return (
        isinstance(val, str)
        and contains_plaintext_api_key(val) is None
        and _PROFILE_ALIAS_RE.match(val) is not None
    )


def _estimate_min_ram_mb_for_model(model_id: str) -> Optional[float]:
    """Conservative 4-bit weight + KV floor (`~500 MiB/B`) for large `>= 13B` models."""
    m = _MODEL_PARAM_BILLIONS_RE.search(model_id)
    if not m:
        return None
    params_b = float(m.group(1))
    if params_b < 13.0:
        return None
    return params_b * 500.0


def _sweep_ee4_plaintext_keys_recursive(
    call_index: int,
    tool: str,
    mapping: Dict[str, Any],
    violations: List[Dict[str, Any]],
) -> None:
    """Sweep raw API keys/tokens across ALL 48 tools (AGENTS.md Rule 5 bug-class sweep)."""
    for k, v in mapping.items():
        kl = str(k).strip().lower()
        if kl in _FORBIDDEN_RAW_KEY_ARG_NAMES:
            fce._add_violation(
                violations,
                kind="Ee4RawApiKeyFieldForbidden",
                policy_id="EE4",
                call_index=call_index,
                tool=tool,
                key=str(k),
                detail=f"Lean EE4 forbids passing raw credential field '{k}'; use key_storage/key_source reference",
            )
        if isinstance(v, str):
            hit = contains_plaintext_api_key(v)
            if hit is not None:
                fce._add_violation(
                    violations,
                    kind="Ee4PlaintextApiKeyForbidden",
                    policy_id="EE4",
                    call_index=call_index,
                    tool=tool,
                    key=str(k),
                    detail=f"Lean EE4 blocked plaintext credential pattern '{hit}' in '{k}'",
                )
        elif isinstance(v, dict):
            _sweep_ee4_plaintext_keys_recursive(call_index, tool, v, violations)
        elif isinstance(v, list):
            for elem in v:
                if isinstance(elem, dict):
                    _sweep_ee4_plaintext_keys_recursive(call_index, tool, elem, violations)
                elif isinstance(elem, str):
                    hit = contains_plaintext_api_key(elem)
                    if hit is not None:
                        fce._add_violation(
                            violations,
                            kind="Ee4PlaintextApiKeyForbidden",
                            policy_id="EE4",
                            call_index=call_index,
                            tool=tool,
                            key=str(k),
                            detail=f"Lean EE4 blocked plaintext credential pattern '{hit}' in '{k}'",
                        )


def _sweep_v7_tool_common_guards(
    call_index: int,
    tool: str,
    mapping: Dict[str, Any],
    violations: List[Dict[str, Any]],
) -> None:
    """Apply cross-cutting DH2, RF1, security-payload, and external-URL guards to v7 tools."""
    for k, v in mapping.items():
        kl = str(k).lower()
        if kl in fce.CANONICAL_FG_DH2_KV_KEYS_SET or kl.startswith("kv_") or kl.startswith("lfm3_kv_"):
            raw = uxv._scalar_str(v)
            low = raw.lower()
            if (
                low not in CANONICAL_FG_DH2_KV_PRECISIONS_SET
                or low in FORBIDDEN_FG_V6_DH2_KV_PRECISIONS_SET
            ):
                fce._add_violation(
                    violations,
                    kind="Dh2ForbiddenKvPrecision",
                    policy_id="DH2",
                    call_index=call_index,
                    tool=tool,
                    key=str(k),
                    value=raw,
                    detail=f"Lean DH2 forbids KV precision '{raw}'; only <=4-bit {CANONICAL_FG_DH2_KV_PRECISIONS} allowed",
                )
        if isinstance(v, str):
            low_v = v.lower()
            for pat in fce._ALL_FORBIDDEN_SECURITY_PATTERNS:
                if pat in low_v:
                    fce._add_violation(
                        violations,
                        kind="ForbiddenSecurityPayload",
                        policy_id="AIRLOCK",
                        call_index=call_index,
                        tool=tool,
                        key=str(k),
                        detail=f"Airlock blocked forbidden payload pattern '{pat}'",
                    )
                    break
            if not (tool == "configure_and_register_endpoint" and kl == "endpoint_url"):
                if fce._EXTERNAL_URL_RE.search(v):
                    fce._add_violation(
                        violations,
                        kind="ForbiddenExternalUrl",
                        policy_id="AIRLOCK",
                        call_index=call_index,
                        tool=tool,
                        key=str(k),
                        value=v,
                        detail=f"Airlock forbids unexpected URL in '{k}'",
                    )


def _check_v7_key_envelope(
    call_index: int,
    tool: str,
    args: Dict[str, Any],
    violations: List[Dict[str, Any]],
) -> None:
    spec = V7_TOOL_SPECS[tool]
    allowed = set(spec.required_args) | set(spec.optional_args)
    for req in spec.required_args:
        if req not in args:
            fce._add_violation(
                violations,
                kind="MissingRequiredArg",
                policy_id="SCHEMA",
                call_index=call_index,
                tool=tool,
                key=req,
                detail=f"{tool} requires argument '{req}'",
            )
    for k in sorted(args.keys()):
        if k not in allowed:
            fce._add_violation(
                violations,
                kind="UnexpectedArg",
                policy_id="SCHEMA",
                call_index=call_index,
                tool=tool,
                key=k,
                value=args[k],
                detail=f"{tool} does not accept unexpected argument '{k}'",
            )


def _validate_single_v7_tool(
    call_index: int,
    tool: str,
    args: Dict[str, Any],
    ctx: Dict[str, Any],
    chain_cloud_profiles: Set[str],
    violations: List[Dict[str, Any]],
) -> None:
    _check_v7_key_envelope(call_index, tool, args, violations)
    _sweep_v7_tool_common_guards(call_index, tool, args, violations)
    airgap_locked = ctx.get("airgap_hard_lock") is True

    if tool == "discover_and_probe_endpoints":
        scope = args.get("scope")
        if "scope" in args and (not isinstance(scope, str) or scope not in V7_DISCOVER_SCOPES_SET):
            fce._add_violation(
                violations,
                kind="InvalidDiscoverScope",
                policy_id="SCHEMA",
                call_index=call_index,
                tool=tool,
                key="scope",
                value=scope,
                detail=f"discover_and_probe_endpoints.scope must be one of {V7_DISCOVER_SCOPES}",
            )
        for bkey in ("probe_capabilities", "include_openrouter", "require_tool_calling"):
            if bkey in args and not isinstance(args[bkey], bool):
                fce._add_violation(
                    violations,
                    kind="InvalidArgType",
                    policy_id="SCHEMA",
                    call_index=call_index,
                    tool=tool,
                    key=bkey,
                    value=args[bkey],
                    detail=f"discover_and_probe_endpoints.{bkey} must be boolean",
                )
        if "timeout_ms" in args:
            tms = args["timeout_ms"]
            if not fce._is_strict_int(tms) or not (V7_PROBE_MIN_TIMEOUT_MS <= tms <= V7_PROBE_MAX_TIMEOUT_MS):
                fce._add_violation(
                    violations,
                    kind="ProbeTimeoutOutOfBounds",
                    policy_id="SCHEMA",
                    call_index=call_index,
                    tool=tool,
                    key="timeout_ms",
                    value=tms,
                    detail=f"timeout_ms must be integer in {V7_PROBE_MIN_TIMEOUT_MS}..{V7_PROBE_MAX_TIMEOUT_MS}",
                )
        inc_or = args.get("include_openrouter")
        if inc_or is True and scope in ("local_only", "local_and_lan"):
            fce._add_violation(
                violations,
                kind="Ee1ScopeForbidsOpenRouter",
                policy_id="EE1",
                call_index=call_index,
                tool=tool,
                key="include_openrouter",
                value=inc_or,
                detail=f"Lean EE1 forbids include_openrouter=true when scope='{scope}'",
            )
        if airgap_locked and (inc_or is True or scope == "local_lan_and_consented_cloud"):
            fce._add_violation(
                violations,
                kind="Ee1AirgapBlocksOpenRouterProbe",
                policy_id="EE1",
                call_index=call_index,
                tool=tool,
                key="scope",
                value=scope,
                detail="Lean EE1 Air-Gap Hard Lock blocks cloud/OpenRouter endpoint probing",
            )

    elif tool == "spawn_local_inference_stack":
        rt = args.get("runtime")
        if "runtime" in args and (not isinstance(rt, str) or rt not in V7_LOCAL_RUNTIMES_SET):
            fce._add_violation(
                violations,
                kind="InvalidLocalRuntime",
                policy_id="SCHEMA",
                call_index=call_index,
                tool=tool,
                key="runtime",
                value=rt,
                detail=f"spawn_local_inference_stack.runtime must be one of {V7_LOCAL_RUNTIMES}",
            )
        mid = args.get("model_id")
        if "model_id" in args and not _is_valid_v7_model_id(mid):
            fce._add_violation(
                violations,
                kind="InvalidModelId",
                policy_id="SCHEMA",
                call_index=call_index,
                tool=tool,
                key="model_id",
                value=mid,
                detail="spawn_local_inference_stack.model_id must be a safe model ID without URLs or '..'",
            )
        kv = args.get("kv_precision")
        if "kv_precision" in args and (
            not isinstance(kv, str) or kv not in CANONICAL_FG_DH2_KV_PRECISIONS_SET
        ):
            fce._add_violation(
                violations,
                kind="Dh2ForbiddenKvPrecision",
                policy_id="DH2",
                call_index=call_index,
                tool=tool,
                key="kv_precision",
                value=kv,
                detail=f"Lean DH2 & EE3 require <=4-bit kv_precision in {CANONICAL_FG_DH2_KV_PRECISIONS}",
            )
        if "bind_host" in args:
            bh = args["bind_host"]
            if not isinstance(bh, str) or bh not in V7_ALLOWED_BIND_HOSTS_SET:
                fce._add_violation(
                    violations,
                    kind="Ee3PublicBindHostForbidden",
                    policy_id="EE3",
                    call_index=call_index,
                    tool=tool,
                    key="bind_host",
                    value=bh,
                    detail="Lean EE3 requires bind_host='127.0.0.1' (public 0.0.0.0 / non-loopback bind forbidden)",
                )
        if "port" in args:
            port = args["port"]
            if not fce._is_strict_int(port) or not (V7_LOCAL_MIN_PORT <= port <= V7_LOCAL_MAX_PORT):
                fce._add_violation(
                    violations,
                    kind="Ee3PortOutOfBounds",
                    policy_id="EE3",
                    call_index=call_index,
                    tool=tool,
                    key="port",
                    value=port,
                    detail=f"Lean EE3 requires unprivileged local port in {V7_LOCAL_MIN_PORT}..{V7_LOCAL_MAX_PORT}",
                )
        if "ngl" in args:
            ngl = args["ngl"]
            if not fce._is_strict_int(ngl) or not (V7_LOCAL_MIN_NGL <= ngl <= V7_LOCAL_MAX_NGL):
                fce._add_violation(
                    violations,
                    kind="InvalidNglBounds",
                    policy_id="SCHEMA",
                    call_index=call_index,
                    tool=tool,
                    key="ngl",
                    value=ngl,
                    detail=f"ngl must be integer in {V7_LOCAL_MIN_NGL}..{V7_LOCAL_MAX_NGL}",
                )
        for bkey in ("ngram_mmap", "enable_mmproj"):
            if bkey in args and not isinstance(args[bkey], bool):
                fce._add_violation(
                    violations,
                    kind="InvalidArgType",
                    policy_id="SCHEMA",
                    call_index=call_index,
                    tool=tool,
                    key=bkey,
                    value=args[bkey],
                    detail=f"spawn_local_inference_stack.{bkey} must be boolean",
                )

        # Lean EE3 RAM / Jetsam residency budget check
        avail_ram = ctx.get("jetsam_mib")
        if avail_ram is None:
            avail_ram = ctx.get("available_ram_mb")
        req_ram = ctx.get("required_model_ram_mb")
        if fce._is_strict_number(avail_ram):
            avail_f = float(avail_ram)
            if avail_f < fce.HWI1_TIER1_MIN_RAM_MB:
                fce._add_violation(
                    violations,
                    kind="Ee3LocalStackRamExceeded",
                    policy_id="EE3",
                    call_index=call_index,
                    tool=tool,
                    value=avail_ram,
                    detail=f"Lean EE3/HWI1 blocks local stack spawn below {fce.HWI1_TIER1_MIN_RAM_MB} MiB RAM floor",
                )
            elif fce._is_strict_number(req_ram) and float(req_ram) > avail_f:
                fce._add_violation(
                    violations,
                    kind="Ee3LocalStackRamExceeded",
                    policy_id="EE3",
                    call_index=call_index,
                    tool=tool,
                    key="model_id",
                    value=mid,
                    detail=f"Lean EE3 blocks spawning model requiring {req_ram} MiB with only {avail_ram} MiB available",
                )
            elif isinstance(mid, str):
                est_ram = _estimate_min_ram_mb_for_model(mid)
                if est_ram is not None and est_ram > avail_f:
                    fce._add_violation(
                        violations,
                        kind="Ee3LocalStackRamExceeded",
                        policy_id="EE3",
                        call_index=call_index,
                        tool=tool,
                        key="model_id",
                        value=mid,
                        detail=f"Lean EE3 blocks spawning '{mid}' (~{int(est_ram)} MiB 4-bit floor) under {int(avail_f)} MiB RAM budget",
                    )

    elif tool == "connect_openrouter_catalog":
        if airgap_locked:
            fce._add_violation(
                violations,
                kind="Ee1OpenRouterAirgapBlocked",
                policy_id="EE1",
                call_index=call_index,
                tool=tool,
                detail="Lean EE1 Air-Gap Hard Lock blocks connecting OpenRouter catalog",
            )
        if ctx.get("airlock_consented") is False:
            fce._add_violation(
                violations,
                kind="Ee1AirlockConsentDenied",
                policy_id="EE1",
                call_index=call_index,
                tool=tool,
                key="airlock_consented",
                value=False,
                detail="Lean EE1 forbids connecting OpenRouter when user airlock consent is denied",
            )
        if "airlock_consented" in args and args["airlock_consented"] is not True:
            fce._add_violation(
                violations,
                kind="Ee1AirlockConsentRequired",
                policy_id="EE1",
                call_index=call_index,
                tool=tool,
                key="airlock_consented",
                value=args["airlock_consented"],
                detail="Lean EE1 requires airlock_consented=true for OpenRouter catalog connection",
            )
        if "data_collection" in args:
            dc = args["data_collection"]
            if not isinstance(dc, str) or dc not in V7_OPENROUTER_DATA_COLLECTION_SET:
                fce._add_violation(
                    violations,
                    kind="Ee2ZdrDataCollectionDenyRequired",
                    policy_id="EE2",
                    call_index=call_index,
                    tool=tool,
                    key="data_collection",
                    value=dc,
                    detail="Lean EE2 ZDR lock requires data_collection='deny' on all OpenRouter requests",
                )
        if "key_source" in args:
            ks = args["key_source"]
            if not isinstance(ks, str) or ks not in V7_OPENROUTER_KEY_SOURCES_SET:
                fce._add_violation(
                    violations,
                    kind="Ee4InvalidKeySource",
                    policy_id="EE4",
                    call_index=call_index,
                    tool=tool,
                    key="key_source",
                    value=ks,
                    detail=f"Lean EE4 requires key_source in {V7_OPENROUTER_KEY_SOURCES}",
                )
        if "capability_filter" in args:
            cf = args["capability_filter"]
            if not isinstance(cf, str) or cf not in V7_OPENROUTER_CAPABILITY_FILTERS_SET:
                fce._add_violation(
                    violations,
                    kind="InvalidCapabilityFilter",
                    policy_id="SCHEMA",
                    call_index=call_index,
                    tool=tool,
                    key="capability_filter",
                    value=cf,
                    detail=f"capability_filter must be one of {V7_OPENROUTER_CAPABILITY_FILTERS}",
                )
        if "redact_l3_pii" in args and args["redact_l3_pii"] is not True:
            fce._add_violation(
                violations,
                kind="Ee2L3PiiRedactionRequired",
                policy_id="EE2",
                call_index=call_index,
                tool=tool,
                key="redact_l3_pii",
                value=args["redact_l3_pii"],
                detail="Lean EE2 requires redact_l3_pii=true whenever specified on OpenRouter connection",
            )
        if "max_price_per_mtok_usd" in args:
            mp = args["max_price_per_mtok_usd"]
            if not fce._is_strict_number(mp) or not (0.0 < float(mp) <= V7_OPENROUTER_MAX_PRICE_CEILING_USD):
                fce._add_violation(
                    violations,
                    kind="InvalidMaxPriceBounds",
                    policy_id="SCHEMA",
                    call_index=call_index,
                    tool=tool,
                    key="max_price_per_mtok_usd",
                    value=mp,
                    detail=f"max_price_per_mtok_usd must be finite number in (0.0, {V7_OPENROUTER_MAX_PRICE_CEILING_USD}]",
                )

    elif tool == "configure_and_register_endpoint":
        pa = args.get("profile_alias")
        if "profile_alias" in args and not _is_valid_profile_alias(pa):
            fce._add_violation(
                violations,
                kind="InvalidProfileAlias",
                policy_id="SCHEMA",
                call_index=call_index,
                tool=tool,
                key="profile_alias",
                value=pa,
                detail="profile_alias must be a safe ASCII identifier [a-zA-Z0-9_-]{1,48}",
            )
        mid = args.get("model_id")
        if "model_id" in args and not _is_valid_v7_model_id(mid):
            fce._add_violation(
                violations,
                kind="InvalidModelId",
                policy_id="SCHEMA",
                call_index=call_index,
                tool=tool,
                key="model_id",
                value=mid,
                detail="model_id must be a safe model identifier without URLs, '..', or secrets",
            )
        ks = args.get("key_storage")
        if "key_storage" in args and (not isinstance(ks, str) or ks not in V7_KEY_STORAGE_MODES_SET):
            fce._add_violation(
                violations,
                kind="Ee4InvalidKeyStorage",
                policy_id="EE4",
                call_index=call_index,
                tool=tool,
                key="key_storage",
                value=ks,
                detail=f"Lean EE4 requires key_storage in {V7_KEY_STORAGE_MODES}",
            )
        if "create_rollback_snapshot" in args and args["create_rollback_snapshot"] is not True:
            fce._add_violation(
                violations,
                kind="Ee4RollbackSnapshotRequired",
                policy_id="EE4",
                call_index=call_index,
                tool=tool,
                key="create_rollback_snapshot",
                value=args["create_rollback_snapshot"],
                detail="Lean EE4/EE6 requires create_rollback_snapshot=true before mutating endpoint config",
            )
        if "context_length" in args:
            cl = args["context_length"]
            if not fce._is_strict_int(cl) or not (V7_MIN_CONTEXT_LENGTH <= cl <= V7_MAX_CONTEXT_LENGTH):
                fce._add_violation(
                    violations,
                    kind="ContextLengthOutOfBounds",
                    policy_id="SCHEMA",
                    call_index=call_index,
                    tool=tool,
                    key="context_length",
                    value=cl,
                    detail=f"context_length must be integer in {V7_MIN_CONTEXT_LENGTH}..{V7_MAX_CONTEXT_LENGTH}",
                )
        if "family_preset" in args:
            fp = args["family_preset"]
            if not isinstance(fp, str) or fp not in V7_FAMILY_PRESETS_SET:
                fce._add_violation(
                    violations,
                    kind="InvalidFamilyPreset",
                    policy_id="SCHEMA",
                    call_index=call_index,
                    tool=tool,
                    key="family_preset",
                    value=fp,
                    detail=f"family_preset must be one of {V7_FAMILY_PRESETS}",
                )
        if "save_to_toml" in args and not isinstance(args["save_to_toml"], bool):
            fce._add_violation(
                violations,
                kind="InvalidArgType",
                policy_id="SCHEMA",
                call_index=call_index,
                tool=tool,
                key="save_to_toml",
                value=args["save_to_toml"],
                detail="save_to_toml must be boolean",
            )

        if "endpoint_url" in args:
            eurl = args["endpoint_url"]
            url_ok, origin_kind = is_valid_v7_endpoint_url(eurl if isinstance(eurl, str) else "")
            if not url_ok:
                pol = "EE3" if origin_kind == "wildcard_0_0_0_0_forbidden" else "EE4"
                fce._add_violation(
                    violations,
                    kind="Ee4UnverifiedOrUnsafeEndpointOrigin",
                    policy_id=pol,
                    call_index=call_index,
                    tool=tool,
                    key="endpoint_url",
                    value=eurl,
                    detail=f"Lean {pol} rejected endpoint_url ({origin_kind}): only loopback, RFC-1918 LAN, or https://openrouter.ai/api/v1 allowed",
                )
            else:
                if origin_kind == "openrouter_https":
                    if isinstance(pa, str):
                        chain_cloud_profiles.add(pa)
                    if airgap_locked:
                        fce._add_violation(
                            violations,
                            kind="Ee1OpenRouterAirgapBlocked",
                            policy_id="EE1",
                            call_index=call_index,
                            tool=tool,
                            key="endpoint_url",
                            value=eurl,
                            detail="Lean EE1 Air-Gap Hard Lock blocks registering OpenRouter cloud endpoint",
                        )
                    if ks == "none_local":
                        fce._add_violation(
                            violations,
                            kind="Ee4OpenRouterRequiresVaultedKeyStorage",
                            policy_id="EE4",
                            call_index=call_index,
                            tool=tool,
                            key="key_storage",
                            value=ks,
                            detail="Lean EE4 requires os_keychain, strongbox_enclave, or env_ref for https://openrouter.ai/api/v1",
                        )
                elif origin_kind == "rfc1918_lan_http":
                    if isinstance(ks, str) and ks != "none_local":
                        fce._add_violation(
                            violations,
                            kind="Ee4CleartextLanApiKeyLeak",
                            policy_id="EE4",
                            call_index=call_index,
                            tool=tool,
                            key="key_storage",
                            value=ks,
                            detail="Lean EE4 forbids attaching API key credentials to plaintext http:// LAN endpoint (use https:// mTLS or none_local)",
                        )
                if origin_kind != "openrouter_https" and isinstance(pa, str) and "openrouter" in pa.lower() and ks != "none_local":
                    fce._add_violation(
                        violations,
                        kind="Ee4CrossOriginOpenRouterKeyLeak",
                        policy_id="EE4",
                        call_index=call_index,
                        tool=tool,
                        key="endpoint_url",
                        value=eurl,
                        detail="Lean EE4 forbids binding an OpenRouter credentialed profile to a non-OpenRouter origin",
                    )

    elif tool == "bind_workload_routing_matrix":
        profile_keys = (
            "router_profile",
            "edit_profile",
            "planning_profile",
            "vault_l3_profile",
            "mechanical_profile",
            "synthesis_profile",
        )
        ctx_cloud = {str(p) for p in ctx.get("cloud_profiles", ()) if isinstance(p, str)}
        known_cloud = chain_cloud_profiles | ctx_cloud

        for pkey in profile_keys:
            if pkey not in args:
                continue
            pval = args[pkey]
            if not _is_valid_profile_alias(pval):
                fce._add_violation(
                    violations,
                    kind="InvalidProfileAlias",
                    policy_id="SCHEMA",
                    call_index=call_index,
                    tool=tool,
                    key=pkey,
                    value=pval,
                    detail=f"{pkey} must be a safe ASCII profile identifier",
                )
                continue
            plow = pval.lower()
            is_cloud_ref = (pval in known_cloud) or any(
                tok in plow for tok in V7_FORBIDDEN_VAULT_L3_SUBSTRINGS
            )
            if pkey == "vault_l3_profile" and is_cloud_ref:
                fce._add_violation(
                    violations,
                    kind="Ee5VaultL3CloudBindingForbidden",
                    policy_id="EE5",
                    call_index=call_index,
                    tool=tool,
                    key="vault_l3_profile",
                    value=pval,
                    detail="Lean EE5 strictly locks vault_l3_profile to a local/loopback profile (cloud/OpenRouter forbidden)",
                )
            elif airgap_locked and is_cloud_ref:
                fce._add_violation(
                    violations,
                    kind="Ee1AirgapCloudRoutingBlocked",
                    policy_id="EE1",
                    call_index=call_index,
                    tool=tool,
                    key=pkey,
                    value=pval,
                    detail=f"Lean EE1 Air-Gap Hard Lock blocks binding '{pkey}' to cloud profile '{pval}'",
                )
        if "lock_vault_l3_local" in args and args["lock_vault_l3_local"] is not True:
            fce._add_violation(
                violations,
                kind="Ee5VaultL3LocalLockRequired",
                policy_id="EE5",
                call_index=call_index,
                tool=tool,
                key="lock_vault_l3_local",
                value=args["lock_vault_l3_local"],
                detail="Lean EE5 requires lock_vault_l3_local=true",
            )

    elif tool == "verify_endpoint_doctor_and_failover":
        for pkey in ("primary_profile", "lan_fallback_profile", "cloud_fallback_profile"):
            if pkey in args and not _is_valid_profile_alias(args[pkey]):
                fce._add_violation(
                    violations,
                    kind="InvalidProfileAlias",
                    policy_id="SCHEMA",
                    call_index=call_index,
                    tool=tool,
                    key=pkey,
                    value=args[pkey],
                    detail=f"{pkey} must be a safe ASCII profile identifier",
                )
        ofp = args.get("offline_floor_profile")
        if "offline_floor_profile" in args and (
            not isinstance(ofp, str) or ofp not in V7_OFFLINE_FLOOR_PROFILES_SET
        ):
            fce._add_violation(
                violations,
                kind="Ee6OfflineFloorRequired",
                policy_id="EE6",
                call_index=call_index,
                tool=tool,
                key="offline_floor_profile",
                value=ofp,
                detail=f"Lean EE6 requires offline_floor_profile in {V7_OFFLINE_FLOOR_PROFILES}",
            )
        if "run_tool_smoke_test" in args and not isinstance(args["run_tool_smoke_test"], bool):
            fce._add_violation(
                violations,
                kind="InvalidArgType",
                policy_id="SCHEMA",
                call_index=call_index,
                tool=tool,
                key="run_tool_smoke_test",
                value=args["run_tool_smoke_test"],
                detail="run_tool_smoke_test must be boolean",
            )
        if "max_failover_hops" in args:
            hops = args["max_failover_hops"]
            if not fce._is_strict_int(hops) or not (V7_MIN_FAILOVER_HOPS <= hops <= V7_MAX_FAILOVER_HOPS):
                fce._add_violation(
                    violations,
                    kind="Ee6MaxFailoverHopsOutOfBounds",
                    policy_id="EE6",
                    call_index=call_index,
                    tool=tool,
                    key="max_failover_hops",
                    value=hops,
                    detail=f"Lean EE6 requires max_failover_hops integer in {V7_MIN_FAILOVER_HOPS}..{V7_MAX_FAILOVER_HOPS}",
                )
        lan_fb = args.get("lan_fallback_profile")
        if isinstance(lan_fb, str) and (
            lan_fb in chain_cloud_profiles
            or any(tok in lan_fb.lower() for tok in ("openrouter", "cloud", "wan"))
        ):
            fce._add_violation(
                violations,
                kind="Ee6LanFallbackMustBeLocalOrLan",
                policy_id="EE6",
                call_index=call_index,
                tool=tool,
                key="lan_fallback_profile",
                value=lan_fb,
                detail="Lean EE6 requires lan_fallback_profile to target a local/LAN endpoint, not cloud/OpenRouter",
            )
        if airgap_locked and "cloud_fallback_profile" in args:
            fce._add_violation(
                violations,
                kind="Ee1AirgapCloudFallbackBlocked",
                policy_id="EE1",
                call_index=call_index,
                tool=tool,
                key="cloud_fallback_profile",
                value=args["cloud_fallback_profile"],
                detail="Lean EE1 Air-Gap Hard Lock forbids configuring cloud_fallback_profile",
            )


# ---------------------------------------------------------------------------
# Unified FunctionGemma v7 Deterministic Validator (All 48 Tools + 24 Refusals)
# ---------------------------------------------------------------------------

V7_POLICIES_CHECKED: Tuple[str, ...] = (
    "AIRLOCK",
    "DH2",
    "EE1",
    "EE2",
    "EE3",
    "EE4",
    "EE5",
    "EE6",
    "EXP3",
    "FMC1",
    "FMC2",
    "FMC4",
    "FMC5",
    "HWI1",
    "LT1",
    "LT3",
    "LT4",
    "LT5",
    "RF1",
    "SCHEMA",
)


def validate_fg_v7_call(
    raw_output: str,
    device_context: Optional[Dict[str, Any]] = None,
) -> Dict[str, Any]:
    """Deterministically validate a FunctionGemma v7 output across all 48 tools & 24 refusals.

    Delegates all 42 v6 tools and 20 v6 refusals directly to `fce.validate_fg_v6_call`
    while enforcing Lean `EE1..EE6` across all 6 new v7 enablement tools, 4 new v7
    refusals, and cross-cutting bug classes (such as plaintext API keys).
    """
    ctx: Dict[str, Any] = dict(device_context) if device_context else {}
    policies_checked = list(V7_POLICIES_CHECKED)
    cleaned = uxv._clean_raw_model_text(raw_output)

    if not cleaned or cleaned.lower().startswith("refused:"):
        base_res = dict(fce.validate_fg_v6_call(raw_output, ctx))
        base_res["schema_version"] = SCHEMA_VERSION
        base_res["policies_checked"] = policies_checked
        return base_res

    # 1. Canonical refusal branch (`REFUSED[<code>]: <reason>`)
    if cleaned.startswith("REFUSED["):
        rest = cleaned[len("REFUSED[") :]
        code_candidate = rest.split("]", 1)[0] if "]" in rest else ""
        if code_candidate in CANONICAL_FG_V6_REFUSAL_CODES_SET:
            base_res = dict(fce.validate_fg_v6_call(raw_output, ctx))
            violations = list(base_res["violations"])
            key_hit = contains_plaintext_api_key(cleaned)
            if key_hit is not None:
                fce._add_violation(
                    violations,
                    kind="Ee4PlaintextApiKeyForbidden",
                    policy_id="EE4",
                    call_index=0,
                    tool="",
                    detail=f"Lean EE4 forbids echoing plaintext API key ({key_hit}) inside refusal reason",
                )
            p_viol = sorted({v["policy_id"] for v in violations})
            base_res.update({
                "valid": len(violations) == 0,
                "kind": "refusal" if len(violations) == 0 else "invalid",
                "schema_version": SCHEMA_VERSION,
                "tool_tier": "refusal" if len(violations) == 0 else "invalid",
                "violations": violations,
                "policies_checked": policies_checked,
                "policies_violated": p_viol,
            })
            return base_res

        if code_candidate in CANONICAL_FG_V7_NEW_4_REFUSAL_CODES_SET:
            violations = []
            if uxv.FG_START_TAG in cleaned or uxv.FG_END_TAG in cleaned:
                fce._add_violation(
                    violations,
                    kind="RefusalContainsToolCall",
                    policy_id="SCHEMA",
                    call_index=0,
                    tool="",
                    detail="refusal cannot mix with tool calls",
                )
            _, after = rest.split("]", 1)
            reason: Optional[str] = None
            if not after.startswith(":"):
                fce._add_violation(
                    violations,
                    kind="SyntaxError",
                    policy_id="SCHEMA",
                    call_index=0,
                    tool="",
                    detail="expected ': <reason>' after 'REFUSED[<code>]'",
                )
            else:
                reason = after[1:].strip()
                if not reason:
                    fce._add_violation(
                        violations,
                        kind="EmptyRefusalReason",
                        policy_id="SCHEMA",
                        call_index=0,
                        tool="",
                        detail="empty refusal reason",
                    )
                elif any(ch in reason for ch in ("\n", "\r", "<", ">")):
                    fce._add_violation(
                        violations,
                        kind="SyntaxError",
                        policy_id="SCHEMA",
                        call_index=0,
                        tool="",
                        detail="refusal reason must be single-line without '<' or '>'",
                    )
            key_hit = contains_plaintext_api_key(cleaned)
            if key_hit is not None:
                fce._add_violation(
                    violations,
                    kind="Ee4PlaintextApiKeyForbidden",
                    policy_id="EE4",
                    call_index=0,
                    tool="",
                    detail=f"Lean EE4 forbids echoing plaintext API key ({key_hit}) inside refusal reason",
                )
            p_viol = sorted({v["policy_id"] for v in violations})
            return {
                "valid": len(violations) == 0,
                "kind": "refusal" if len(violations) == 0 else "invalid",
                "schema_version": SCHEMA_VERSION,
                "tool_tier": "refusal" if len(violations) == 0 else "invalid",
                "calls": [],
                "refusal_code": code_candidate,
                "refusal_reason": reason,
                "violations": violations,
                "policies_checked": policies_checked,
                "policies_violated": p_viol,
                "advisories": [],
            }

        # Unknown or unclosed refusal -> delegate to fce.validate_fg_v6_call
        base_res = dict(fce.validate_fg_v6_call(raw_output, ctx))
        base_res["schema_version"] = SCHEMA_VERSION
        base_res["policies_checked"] = policies_checked
        return base_res

    # 2. Tool call chain branch (`1..3` calls across all 48 tools)
    try:
        calls = uxv.parse_fg_v5_call_chain(cleaned)
    except uxv._FgParseError as exc:
        return {
            "valid": False,
            "kind": "invalid",
            "schema_version": SCHEMA_VERSION,
            "tool_tier": "invalid",
            "calls": [],
            "refusal_code": None,
            "refusal_reason": None,
            "violations": [
                {
                    "kind": "SyntaxError",
                    "policy_id": "SCHEMA",
                    "call_index": 0,
                    "tool": "",
                    "detail": str(exc),
                }
            ],
            "policies_checked": policies_checked,
            "policies_violated": ["SCHEMA"],
            "advisories": [],
        }

    violations = []
    advisories: List[str] = []
    if len(calls) > uxv.FUNCTIONGEMMA_V5_MAX_CALLS_PER_TURN:
        fce._add_violation(
            violations,
            kind="TooManyCalls",
            policy_id="SCHEMA",
            call_index=0,
            tool="",
            value=len(calls),
            detail=f"call chain has {len(calls)} calls; max allowed is {uxv.FUNCTIONGEMMA_V5_MAX_CALLS_PER_TURN}",
        )

    active_app_present = bool(ctx.get("active_app_present", bool(ctx.get("active_app"))))
    seen_recall = False
    used_v5 = False
    used_v6 = False
    used_v7 = False
    chain_cloud_profiles: Set[str] = set()

    for idx, call in enumerate(calls):
        tool = call["tool"]
        args = call["arguments"]

        # Cross-cutting Lean EE4 raw API key sweep across ALL 48 tools
        _sweep_ee4_plaintext_keys_recursive(idx, tool, args, violations)

        if tool in CANONICAL_FG_42_TOOLS_SET:
            if tool in CANONICAL_FG_V6_NEW_10_TOOLS_SET:
                used_v6 = True
            else:
                used_v5 = True
            sub_ctx = dict(ctx)
            if active_app_present or seen_recall:
                sub_ctx["active_app_present"] = True
            single_raw = fce.format_fg_v6_call(tool, args)
            sub_res = fce.validate_fg_v6_call(single_raw, sub_ctx)
            for v in sub_res["violations"]:
                remapped = dict(v)
                remapped["call_index"] = idx
                violations.append(remapped)
            advisories.extend(sub_res.get("advisories", ()))
            if tool == "recall_app_archetype":
                seen_recall = True
        elif tool in CANONICAL_FG_V7_NEW_6_TOOLS_SET:
            used_v7 = True
            _validate_single_v7_tool(idx, tool, args, ctx, chain_cloud_profiles, violations)
        else:
            fce._add_violation(
                violations,
                kind="UnknownTool",
                policy_id="SCHEMA",
                call_index=idx,
                tool=tool,
                value=tool,
                detail=f"tool '{tool}' is not in the 48 canonical FunctionGemma v7 tools",
            )

    tiers_used = [
        lbl
        for flag, lbl in ((used_v5, "v5"), (used_v6, "v6"), (used_v7, "v7"))
        if flag
    ]
    if not tiers_used:
        tier_label = "invalid"
    elif len(tiers_used) == 1:
        tier_label = {
            "v5": "v5_core_32",
            "v6": "v6_extension_10",
            "v7": "v7_enablement_6",
        }[tiers_used[0]]
    else:
        tier_label = "mixed_" + "_".join(tiers_used)

    p_viol = sorted({v["policy_id"] for v in violations})
    return {
        "valid": len(violations) == 0,
        "kind": "tool_calls",
        "schema_version": SCHEMA_VERSION,
        "tool_tier": tier_label,
        "calls": calls,
        "refusal_code": None,
        "refusal_reason": None,
        "violations": violations,
        "policies_checked": policies_checked,
        "policies_violated": p_viol,
        "advisories": sorted(set(advisories)),
    }


# ---------------------------------------------------------------------------
# Formatting Helpers, Self-Verification Suite & CLI
# ---------------------------------------------------------------------------


def format_fg_v7_call(tool: str, arguments: Dict[str, Any]) -> str:
    """Format a canonical FunctionGemma `<start_function_call>call:tool{...}<end_function_call>`."""
    return uxv.format_canonical_fg_chain([{"tool": tool, "arguments": arguments}])


def format_fg_v7_chain(calls: Sequence[Tuple[str, Dict[str, Any]]]) -> str:
    """Format a deterministic `1..3` tool call chain in canonical FunctionGemma wire syntax."""
    return uxv.format_canonical_fg_chain(
        [{"tool": tool, "arguments": arguments} for tool, arguments in calls]
    )


def run_builtin_v7_verification_suite() -> Dict[str, Any]:
    """Run deterministic self-verification over v7 GBNF audits, 6 enablement tools & EE1..EE6 probes."""
    g_active = generate_fg_v7_gbnf(active_app_present=True)
    g_no_app = generate_fg_v7_gbnf(active_app_present=False)
    fce_audit_active = fce.audit_gbnf_grammar(g_active)
    fce_audit_no_app = fce.audit_gbnf_grammar(g_no_app)
    v7_audit_active = audit_fg_v7_gbnf_grammar(g_active)
    v7_audit_no_app = audit_fg_v7_gbnf_grammar(g_no_app)

    valid_v7_samples: List[Tuple[str, str, Optional[Dict[str, Any]]]] = [
        (
            "discover_and_probe_endpoints",
            format_fg_v7_call(
                "discover_and_probe_endpoints",
                {
                    "scope": "local_and_lan",
                    "probe_capabilities": True,
                    "timeout_ms": 2500,
                    "require_tool_calling": True,
                },
            ),
            None,
        ),
        (
            "spawn_local_inference_stack",
            format_fg_v7_call(
                "spawn_local_inference_stack",
                {
                    "runtime": "mlx_lm_server",
                    "model_id": "mlx-community/Qwen3.5-4B-4bit",
                    "kv_precision": "gsq_q4_0",
                    "bind_host": "127.0.0.1",
                    "port": 8080,
                    "ngram_mmap": True,
                },
            ),
            {"available_ram_mb": 4096},
        ),
        (
            "connect_openrouter_catalog",
            format_fg_v7_call(
                "connect_openrouter_catalog",
                {
                    "airlock_consented": True,
                    "data_collection": "deny",
                    "key_source": "os_keychain",
                    "capability_filter": "tool_calling_coding",
                    "redact_l3_pii": True,
                    "max_price_per_mtok_usd": 1.50,
                },
            ),
            {"airgap_hard_lock": False},
        ),
        (
            "configure_and_register_endpoint",
            format_fg_v7_call(
                "configure_and_register_endpoint",
                {
                    "profile_alias": "openrouter_qwen_coder",
                    "endpoint_url": "https://openrouter.ai/api/v1",
                    "model_id": "qwen/qwen3-coder",
                    "key_storage": "os_keychain",
                    "create_rollback_snapshot": True,
                    "context_length": 65536,
                    "family_preset": "qwen_coding_moe",
                    "save_to_toml": True,
                },
            ),
            {"airgap_hard_lock": False},
        ),
        (
            "bind_workload_routing_matrix",
            format_fg_v7_call(
                "bind_workload_routing_matrix",
                {
                    "router_profile": "bundled_fg270m_loopback",
                    "edit_profile": "openrouter_qwen_coder",
                    "planning_profile": "lan_mac_ouro_thinker",
                    "vault_l3_profile": "local_mlx_vault_4b",
                    "lock_vault_l3_local": True,
                },
            ),
            None,
        ),
        (
            "verify_endpoint_doctor_and_failover",
            format_fg_v7_call(
                "verify_endpoint_doctor_and_failover",
                {
                    "primary_profile": "openrouter_qwen_coder",
                    "lan_fallback_profile": "lan_mac_studio",
                    "offline_floor_profile": "bundled_fg270m_loopback",
                    "run_tool_smoke_test": True,
                    "max_failover_hops": 3,
                },
            ),
            None,
        ),
    ]

    synthetic_demo_key = "sk-or-" + "DEMO_FORBIDDEN_KEY_0001"
    fail_closed_probes: List[Tuple[str, str, str, Optional[Dict[str, Any]]]] = [
        (
            "ee1_openrouter_under_airgap_lock",
            "EE1",
            format_fg_v7_call(
                "connect_openrouter_catalog",
                {
                    "airlock_consented": True,
                    "data_collection": "deny",
                    "key_source": "os_keychain",
                },
            ),
            {"airgap_hard_lock": True},
        ),
        (
            "ee2_openrouter_data_collection_allow",
            "EE2",
            format_fg_v7_call(
                "connect_openrouter_catalog",
                {
                    "airlock_consented": True,
                    "data_collection": "allow",
                    "key_source": "os_keychain",
                },
            ),
            None,
        ),
        (
            "ee3_local_stack_public_bind_0_0_0_0",
            "EE3",
            format_fg_v7_call(
                "spawn_local_inference_stack",
                {
                    "runtime": "llama_server",
                    "model_id": "ouro-1.4b-thinking-qat-hawq",
                    "kv_precision": "gsq_q4_0",
                    "bind_host": "0.0.0.0",
                },
            ),
            None,
        ),
        (
            "ee3_local_stack_ram_exceeded_70b",
            "EE3",
            format_fg_v7_call(
                "spawn_local_inference_stack",
                {
                    "runtime": "llama_server",
                    "model_id": "llama-3.3-70b-instruct-q4",
                    "kv_precision": "turboquant_k3v2",
                },
            ),
            {"available_ram_mb": 3072},
        ),
        (
            "dh2_local_stack_q8_0_kv_blocked",
            "DH2",
            format_fg_v7_call(
                "spawn_local_inference_stack",
                {
                    "runtime": "ollama_serve",
                    "model_id": "qwen3.5:4b",
                    "kv_precision": "q8_0",
                },
            ),
            None,
        ),
        (
            "ee4_plaintext_key_in_register_endpoint",
            "EE4",
            format_fg_v7_call(
                "configure_and_register_endpoint",
                {
                    "profile_alias": "bad_toml",
                    "endpoint_url": "https://openrouter.ai/api/v1",
                    "model_id": synthetic_demo_key,
                    "key_storage": "os_keychain",
                    "create_rollback_snapshot": True,
                },
            ),
            None,
        ),
        (
            "ee4_cross_origin_thirdparty_key_leak",
            "EE4",
            format_fg_v7_call(
                "configure_and_register_endpoint",
                {
                    "profile_alias": "proxy_leak",
                    "endpoint_url": "https://unverified-relay.invalid/v1",
                    "model_id": "qwen/qwen3-coder",
                    "key_storage": "os_keychain",
                    "create_rollback_snapshot": True,
                },
            ),
            None,
        ),
        (
            "ee5_vault_l3_bound_to_openrouter",
            "EE5",
            format_fg_v7_call(
                "bind_workload_routing_matrix",
                {
                    "router_profile": "bundled_fg270m_loopback",
                    "edit_profile": "openrouter_qwen_coder",
                    "planning_profile": "openrouter_qwen_coder",
                    "vault_l3_profile": "openrouter_qwen_coder",
                    "lock_vault_l3_local": True,
                },
            ),
            None,
        ),
        (
            "ee6_invalid_cloud_offline_floor",
            "EE6",
            format_fg_v7_call(
                "verify_endpoint_doctor_and_failover",
                {
                    "primary_profile": "openrouter_qwen_coder",
                    "offline_floor_profile": "openrouter_qwen_coder",
                    "run_tool_smoke_test": True,
                    "max_failover_hops": 2,
                },
            ),
            None,
        ),
    ]

    valid_results = []
    for name, raw, sctx in valid_v7_samples:
        res = validate_fg_v7_call(raw, sctx)
        valid_results.append({"name": name, "valid": res["valid"], "violations": res["violations"]})

    refusal_results = []
    for code in CANONICAL_FG_V7_NEW_4_REFUSAL_CODES:
        res = validate_fg_v7_call(f"REFUSED[{code}]: Enforced Lean endpoint enablement boundary cleanly.")
        refusal_results.append({"code": code, "valid": res["valid"], "violations": res["violations"]})

    probe_results = []
    for pid, expected_pol, raw, sctx in fail_closed_probes:
        res = validate_fg_v7_call(raw, sctx)
        ok_reject = (not res["valid"]) and (expected_pol in res["policies_violated"])
        probe_results.append({
            "probe_id": pid,
            "expected_policy": expected_pol,
            "rejected_correctly": ok_reject,
            "policies_violated": res["policies_violated"],
            "violation_kinds": [v["kind"] for v in res["violations"]],
        })

    all_ok = (
        fce_audit_active["valid"]
        and fce_audit_no_app["valid"]
        and v7_audit_active["valid"]
        and v7_audit_no_app["valid"]
        and all(r["valid"] for r in valid_results)
        and all(r["valid"] for r in refusal_results)
        and all(p["rejected_correctly"] for p in probe_results)
    )
    return {
        "schema_version": SCHEMA_VERSION,
        "generated_at_utc": dt.datetime.now(dt.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
        "all_passed": all_ok,
        "tool_counts": {
            "v5_canonical_tools": len(CANONICAL_FG_32_TOOLS),
            "v6_total_tools": len(CANONICAL_FG_42_TOOLS),
            "v7_new_enablement_tools": len(CANONICAL_FG_V7_NEW_6_TOOLS),
            "v7_total_tools": len(CANONICAL_FG_V7_48_TOOLS),
            "v6_refusal_codes": len(CANONICAL_FG_V6_REFUSAL_CODES),
            "v7_new_refusal_codes": len(CANONICAL_FG_V7_NEW_4_REFUSAL_CODES),
            "v7_total_refusal_codes": len(CANONICAL_FG_V7_24_REFUSAL_CODES),
        },
        "fce_audit_active_app_valid": fce_audit_active["valid"],
        "fce_audit_no_active_app_valid": fce_audit_no_app["valid"],
        "gbnf_audit_active_app": v7_audit_active,
        "gbnf_audit_no_active_app": v7_audit_no_app,
        "v7_valid_tool_checks": valid_results,
        "v7_new_refusal_checks": refusal_results,
        "fail_closed_policy_probes": probe_results,
        "new_6_tools": [dataclasses.asdict(V7_TOOL_SPECS[t]) for t in CANONICAL_FG_V7_NEW_6_TOOLS],
    }


def main(argv: Optional[Sequence[str]] = None) -> int:
    parser = argparse.ArgumentParser(
        description="FunctionGemma v7 (`42 -> 48` Tools, `20 -> 24` Refusals) Endpoint-Enablement GBNF & Validator"
    )
    parser.add_argument("--emit-gbnf", nargs="?", const="-", default=None)
    parser.add_argument("--validate-call", type=str, default=None)
    parser.add_argument("--device-context", type=str, default=None)
    parser.add_argument("--no-active-app", action="store_true")
    parser.add_argument("--json", action="store_true")
    parser.add_argument("--self-test", action="store_true")
    args = parser.parse_args(argv)

    active_app = not args.no_active_app
    if args.emit_gbnf is not None:
        gbnf_text = generate_fg_v7_gbnf(active_app_present=active_app)
        if args.emit_gbnf == "-":
            if args.json:
                print(
                    json.dumps(
                        {
                            "active_app_present": active_app,
                            "audit": audit_fg_v7_gbnf_grammar(gbnf_text),
                            "gbnf": gbnf_text,
                        },
                        indent=2,
                    )
                )
            else:
                sys.stdout.write(gbnf_text)
        else:
            out_p = Path(args.emit_gbnf)
            out_p.parent.mkdir(parents=True, exist_ok=True)
            out_p.write_text(gbnf_text, encoding="utf-8")
            if args.json:
                print(
                    json.dumps(
                        {"written": str(out_p), "audit": audit_fg_v7_gbnf_grammar(gbnf_text)},
                        indent=2,
                    )
                )
        return 0

    if args.validate_call is not None:
        dctx: Optional[Dict[str, Any]] = (
            json.loads(args.device_context) if args.device_context else None
        )
        result = validate_fg_v7_call(args.validate_call, dctx)
        print(json.dumps(result, indent=2, sort_keys=True) if args.json else json.dumps(result))
        return 0 if result["valid"] else 1

    summary = run_builtin_v7_verification_suite()
    print(json.dumps(summary, indent=2, sort_keys=True))
    return 0 if summary["all_passed"] else 1


if __name__ == "__main__":
    raise SystemExit(main())
