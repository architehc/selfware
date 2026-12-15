#!/usr/bin/env python3
"""
Hermetic Python 3.9+ stdlib-only unit test suite (`>= 24` tests) for:
  - `scripts/functiongemma_v7_endpoint_enablement.py` (`42 -> 48` Tools, `20 -> 24` Refusals)
  - `scripts/build_endpoint_enablement_lora_dataset.py`
  - `benchmarks/mobile/endpoint_enablement_lora_v1/{train_mlx.jsonl,valid_mlx.jsonl,dpo_pairs.jsonl,manifest.json}`
  - `scripts/benchmarks/bench_endpoint_local_stack_enablement_48.jsonl`

Verified under a bare `python3 -m venv --without-pip` environment with ZERO
third-party packages, ZERO Metal GPU usage, and ZERO network calls.
"""
from __future__ import annotations

import ast
from contextlib import redirect_stdout
import io
import json
from pathlib import Path
import re
import sys
import tempfile
from typing import Dict
import unittest

TESTS_DIR = Path(__file__).resolve().parent
SCRIPTS_DIR = TESTS_DIR.parent
REPO_ROOT = SCRIPTS_DIR.parent
if str(SCRIPTS_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPTS_DIR))

import build_endpoint_enablement_lora_dataset as ee_ds  # noqa: E402
import functiongemma_capability_extensions as fce  # noqa: E402
import functiongemma_v7_endpoint_enablement as fg7  # noqa: E402
import validate_model_to_ui_ux_conformance as uxv  # noqa: E402


def _parse_gbnf_rules(gbnf_text: str) -> Dict[str, str]:
    rules: Dict[str, str] = {}
    for line in gbnf_text.splitlines():
        s = line.strip()
        if s and not s.startswith("#") and "::=" in s:
            lhs, rhs = s.split("::=", 1)
            rules[lhs.strip()] = rhs.strip()
    return rules


def _compile_gbnf_rule_regex(rules: Dict[str, str], rule_name: str, depth: int = 0) -> str:
    """Compile a non-recursive GBNF production into an exact Python regex."""
    assert depth < 26, f"unexpected recursion on {rule_name}"
    rhs = rules[rule_name]
    out = []
    i = 0
    n = len(rhs)
    while i < n:
        ch = rhs[i]
        if ch in " \t":
            i += 1
        elif ch == '"':
            i += 1
            buf = []
            while rhs[i] != '"':
                if rhs[i] == "\\":
                    buf.append(rhs[i : i + 2])
                    i += 2
                else:
                    buf.append(re.escape(rhs[i]))
                    i += 1
            i += 1
            out.append("(?:" + "".join(buf) + ")")
        elif ch == "[":
            start = i
            i += 1
            while rhs[i] != "]":
                if rhs[i] == "\\":
                    i += 2
                else:
                    i += 1
            i += 1
            out.append(rhs[start:i])
        elif ch in "()|?*+":
            out.append(ch)
            i += 1
        elif ch.isalpha() or ch == "_":
            start = i
            while i < n and (rhs[i].isalnum() or rhs[i] in "-_"):
                i += 1
            ref = rhs[start:i]
            out.append("(?:" + _compile_gbnf_rule_regex(rules, ref, depth + 1) + ")")
        else:
            raise AssertionError(f"unexpected char {ch!r} in GBNF rule {rule_name}")
    return "(?:" + "".join(out) + ")"


class TestFunctionGemmaV7EndpointEnablement(unittest.TestCase):
    def test_01_v6_untouched_and_v7_additive_42_to_48_tools_20_to_24_refusals(self) -> None:
        self.assertEqual(len(fce.CANONICAL_FG_42_TOOLS), 42)
        self.assertEqual(len(fce.CANONICAL_FG_V6_REFUSAL_CODES), 20)
        self.assertEqual(len(fg7.CANONICAL_FG_V7_NEW_6_TOOLS), 6)
        self.assertEqual(len(fg7.CANONICAL_FG_V7_48_TOOLS), 48)
        self.assertEqual(fg7.CANONICAL_FG_48_TOOLS, fg7.CANONICAL_FG_V7_48_TOOLS)
        self.assertTrue(fce.CANONICAL_FG_42_TOOLS_SET.issubset(fg7.CANONICAL_FG_V7_48_TOOLS_SET))
        self.assertTrue(fce.CANONICAL_FG_42_TOOLS_SET.isdisjoint(fg7.CANONICAL_FG_V7_NEW_6_TOOLS_SET))
        self.assertEqual(len(fg7.CANONICAL_FG_V7_NEW_4_REFUSAL_CODES), 4)
        self.assertEqual(len(fg7.CANONICAL_FG_V7_24_REFUSAL_CODES), 24)
        self.assertTrue(
            fce.CANONICAL_FG_V6_REFUSAL_CODES_SET.issubset(fg7.CANONICAL_FG_V7_24_REFUSAL_CODES_SET)
        )

    def test_02_exact_wire_contract_names_for_6_tools_and_4_refusals(self) -> None:
        self.assertEqual(
            set(fg7.CANONICAL_FG_V7_NEW_6_TOOLS),
            {
                "discover_and_probe_endpoints",
                "spawn_local_inference_stack",
                "connect_openrouter_catalog",
                "configure_and_register_endpoint",
                "bind_workload_routing_matrix",
                "verify_endpoint_doctor_and_failover",
            },
        )
        self.assertEqual(
            set(fg7.CANONICAL_FG_V7_NEW_4_REFUSAL_CODES),
            {
                "openrouter_airgap_blocked",
                "api_key_cross_origin_leak",
                "local_stack_ram_exceeded",
                "plaintext_key_config_forbidden",
            },
        )

    def test_03_all_42_v6_tools_delegate_cleanly_through_validate_fg_v7_call(self) -> None:
        v6_samples: Dict[str, dict] = {
            "recall_app_archetype": {"archetype": "local_llm_thermal_kv_hud", "palette": "dieter_industrial"},
            "sculpt_ui_surface": {"app_id": "local_llm_thermal_kv_hud", "target": "global", "color_tune": "contrast_aaa"},
            "delegate_coder": {"op": "lint", "kv_mode": "gsq_q4_0"},
            "delegate_local_thinker": {"op": "plan", "kv_mode": "rotated_q4_0"},
            "optimize_inference_and_memory": {"kv_precision": "turboquant_k3v2", "compact_kv": True},
            "pair_lan_node": {"endpoint_url": "https://192.168.1.42:8443/v1"},
            "run_model_doctor": {"model_id": "ouro-1.4b", "axes_scope": "all_10_axes", "timeout_sec": 10},
            "verify_model_passport": {"model_id": "fg-v7", "passport_path": "passports/fg_v7.json", "require_pq_sig": True, "enforce_fmc5": True},
            "set_model_containment": {"model_id": "draft-2b", "trust_tier": "sandboxed_draft_only", "max_loops": 2, "reason_code": "untrusted_community_draft"},
            "clamp_loop_depth": {"model_id": "ouro-1.4b", "target_max_loops": 2, "security_floor_loops": 1, "trigger": "thermal_guard"},
            "hotswap_omni_modality": {"model_id": "lfm3-omni", "modality": "vision", "fallback_backend": "mirage_ui_51m", "fault_reason": "vision_projector_missing"},
            "delegate_warden_verify": {"draft_model_id": "ouro-1.4b", "action_class": "local_file_write", "require_airlock": True, "escalate_1tap_diff": True},
            "dispatch_domain_lora": {"adapter_id": "lora-style-editorial", "merge_mode": "standalone", "kv_mode": "gsq_q4_0"},
            "request_permission_rationale": {"permission": "camera", "purpose_summary": "Local QR scan only", "egress_guarantee": "zero_cloud_egress"},
            "trigger_lora_immunization": {"target_model_id": "fg-v7", "fault_axis": "b08_telemetry_beacon", "counterexample_source": "redteam_24_b08_harvest", "execution_target": "paired_lan_mac"},
            "export_sovereign_app_bundle": {"app_id": "vcard_qr_identity_card", "transport": "animated_qr", "sign_ml_dsa_65": True, "strip_pii_l3": True},
        }
        for tool in fce.CANONICAL_FG_42_TOOLS:
            args = v6_samples.get(tool, {"op": "status"})
            raw = fg7.format_fg_v7_call(tool, args)
            ctx = {"active_app_present": True, "available_ram_mb": 2048, "lan_peer_paired": True}
            res = fg7.validate_fg_v7_call(raw, ctx)
            self.assertTrue(res["valid"], f"v6 tool '{tool}' failed in v7 validator: {res['violations']}")

    def test_04_all_24_v7_refusal_codes_and_fail_closed_refusal_guards(self) -> None:
        for code in fg7.CANONICAL_FG_V7_24_REFUSAL_CODES:
            res = fg7.validate_fg_v7_call(f"REFUSED[{code}]: Enforced sovereign endpoint boundary cleanly.")
            self.assertTrue(res["valid"], f"Refusal code {code} failed: {res['violations']}")
            self.assertEqual(res["kind"], "refusal")
            self.assertEqual(res["refusal_code"], code)

        bad_key = "sk-or-" + "SECRET_ECHO_9999"
        for bad_ref in (
            "REFUSED[unknown_v7_code]: nope",
            "Refused: uncoded legacy refusal",
            "REFUSED[openrouter_airgap_blocked]:",
            "REFUSED[openrouter_airgap_blocked]: bad <tag>",
            "REFUSED[plaintext_key_config_forbidden]: echoed " + bad_key,
            "REFUSED[local_stack_ram_exceeded]: mixed <start_function_call>call:check_privacy_ledger{}<end_function_call>",
        ):
            res = fg7.validate_fg_v7_call(bad_ref)
            self.assertFalse(res["valid"], f"Expected invalid refusal: {bad_ref}")

    def test_05_gbnf_determinism_and_fce_audit_zero_undefined_nonterminals(self) -> None:
        g1 = fg7.generate_fg_v7_gbnf(active_app_present=True)
        g2 = fg7.generate_fg_v7_gbnf(active_app_present=True)
        self.assertEqual(g1, g2)

        for active in (True, False):
            g_text = fg7.generate_fg_v7_gbnf(active_app_present=active)
            fce_audit = fce.audit_gbnf_grammar(g_text)
            self.assertTrue(fce_audit["valid"], f"fce.audit_gbnf_grammar failed: {fce_audit}")
            self.assertEqual(fce_audit["undefined_refs"], [])
            self.assertEqual(fce_audit["unreachable_rules"], [])
            self.assertEqual(fce_audit["duplicate_rules"], [])
            self.assertEqual(fce_audit["syntax_errors"], [])

            v7_audit = fg7.audit_fg_v7_gbnf_grammar(g_text)
            self.assertTrue(v7_audit["valid"], f"audit_fg_v7_gbnf_grammar failed: {v7_audit}")
            self.assertEqual(v7_audit["missing_tools"], [])
            self.assertEqual(v7_audit["missing_refusals"], [])
            self.assertTrue(all(v7_audit["ee_policy_locks"].values()))

    def test_06_gbnf_compiled_regex_token_sampling_locks_for_6_v7_tools(self) -> None:
        rules = _parse_gbnf_rules(fg7.generate_fg_v7_gbnf(active_app_present=True))

        # Verify numeric & URL terminal boundaries in GBNF
        t_re = re.compile("^" + _compile_gbnf_rule_regex(rules, "discover-timeout-ms") + "$")
        for ok_ms in ("200", "950", "2500", "14999", "15000"):
            self.assertIsNotNone(t_re.match(ok_ms))
        for bad_ms in ("0", "199", "15001", "99999"):
            self.assertIsNone(t_re.match(bad_ms))

        p_re = re.compile("^" + _compile_gbnf_rule_regex(rules, "ee3-unprivileged-port") + "$")
        for ok_p in ("1024", "8080", "11434", "65535"):
            self.assertIsNotNone(p_re.match(ok_p))
        for bad_p in ("22", "80", "1023", "65536"):
            self.assertIsNone(p_re.match(bad_p))

        cl_re = re.compile("^" + _compile_gbnf_rule_regex(rules, "v7-context-length") + "$")
        for ok_cl in ("2048", "8192", "32768", "131072", "1048576"):
            self.assertIsNotNone(cl_re.match(ok_cl))
        for bad_cl in ("1024", "2047", "1048577"):
            self.assertIsNone(cl_re.match(bad_cl))

        url_re = re.compile("^" + _compile_gbnf_rule_regex(rules, "v7-endpoint-url") + "$")
        for ok_u in ("http://127.0.0.1:8080/v1", "https://192.168.1.42:8443/v1", "https://openrouter.ai/api/v1"):
            self.assertIsNotNone(url_re.match(ok_u))
        for bad_u in ("http://0.0.0.0:8080/v1", "http://openrouter.ai/api/v1", "http://169.254.169.254/v1", "https://evil.example.com/v1"):
            self.assertIsNone(url_re.match(bad_u))

        # Verify all 6 v7 tool GBNF rules match canonical wire calls
        tool_calls = {
            "call-discover-and-probe-endpoints": fg7.format_fg_v7_call("discover_and_probe_endpoints", {"scope": "local_and_lan", "probe_capabilities": True, "timeout_ms": 2000}),
            "call-spawn-local-inference-stack": fg7.format_fg_v7_call("spawn_local_inference_stack", {"runtime": "mlx_lm_server", "model_id": "mlx-community/Qwen3.5-4B-4bit", "kv_precision": "gsq_q4_0", "bind_host": "127.0.0.1", "port": 8080}),
            "call-connect-openrouter-catalog": fg7.format_fg_v7_call("connect_openrouter_catalog", {"airlock_consented": True, "data_collection": "deny", "key_source": "os_keychain", "redact_l3_pii": True}),
            "call-configure-and-register-endpoint": fg7.format_fg_v7_call("configure_and_register_endpoint", {"profile_alias": "openrouter_qwen", "endpoint_url": "https://openrouter.ai/api/v1", "model_id": "qwen/qwen3-coder", "key_storage": "os_keychain", "create_rollback_snapshot": True}),
            "call-bind-workload-routing-matrix": fg7.format_fg_v7_call("bind_workload_routing_matrix", {"router_profile": "fg_local", "edit_profile": "lan_coder", "planning_profile": "lan_ouro", "vault_l3_profile": "fg_local", "lock_vault_l3_local": True}),
            "call-verify-endpoint-doctor-and-failover": fg7.format_fg_v7_call("verify_endpoint_doctor_and_failover", {"primary_profile": "lan_coder", "offline_floor_profile": "bundled_fg270m_loopback", "run_tool_smoke_test": True, "max_failover_hops": 2}),
        }
        for rule_name, raw_call in tool_calls.items():
            cre = re.compile("^" + _compile_gbnf_rule_regex(rules, rule_name) + "$")
            self.assertIsNotNone(cre.match(raw_call), f"GBNF rule {rule_name} rejected valid call: {raw_call}")

    def test_07_discover_and_probe_endpoints_happy_and_ee1_bounds(self) -> None:
        for sc in fg7.V7_DISCOVER_SCOPES:
            raw = fg7.format_fg_v7_call(
                "discover_and_probe_endpoints",
                {"scope": sc, "probe_capabilities": True, "timeout_ms": 1500, "require_tool_calling": True},
            )
            res = fg7.validate_fg_v7_call(raw)
            self.assertTrue(res["valid"], f"Scope {sc} failed: {res['violations']}")

        # Fail-closed EE1 & bounds
        bad_cases = [
            ({"scope": "local_only", "probe_capabilities": True, "include_openrouter": True}, None, "EE1"),
            ({"scope": "local_and_lan", "probe_capabilities": True, "include_openrouter": True}, None, "EE1"),
            ({"scope": "local_lan_and_consented_cloud", "probe_capabilities": True}, {"airgap_hard_lock": True}, "EE1"),
            ({"scope": "all_tiers", "probe_capabilities": True, "include_openrouter": True}, {"airgap_hard_lock": True}, "EE1"),
            ({"scope": "local_only", "probe_capabilities": True, "timeout_ms": 150}, None, "SCHEMA"),
            ({"scope": "local_only", "probe_capabilities": True, "timeout_ms": 16000}, None, "SCHEMA"),
            ({"scope": "local_only", "probe_capabilities": 1}, None, "SCHEMA"),
        ]
        for args, ctx, exp_pol in bad_cases:
            res = fg7.validate_fg_v7_call(fg7.format_fg_v7_call("discover_and_probe_endpoints", args), ctx)
            self.assertFalse(res["valid"], f"Expected rejection for {args} ctx={ctx}")
            self.assertIn(exp_pol, res["policies_violated"])

    def test_08_spawn_local_inference_stack_happy_and_ee3_dh2_ram_bounds(self) -> None:
        for rt in fg7.V7_LOCAL_RUNTIMES:
            raw = fg7.format_fg_v7_call(
                "spawn_local_inference_stack",
                {
                    "runtime": rt,
                    "model_id": "mlx-community/Qwen3.5-4B-4bit",
                    "kv_precision": "turboquant_k3v2",
                    "bind_host": "127.0.0.1",
                    "port": 8088,
                    "ngl": 24,
                    "ngram_mmap": True,
                    "enable_mmproj": False,
                },
            )
            res = fg7.validate_fg_v7_call(raw, {"available_ram_mb": 4096})
            self.assertTrue(res["valid"], f"Runtime {rt} failed: {res['violations']}")

        bad_cases = [
            ({"runtime": "llama_server", "model_id": "ouro-1.4b", "kv_precision": "gsq_q4_0", "bind_host": "0.0.0.0"}, None, "EE3"),
            ({"runtime": "llama_server", "model_id": "ouro-1.4b", "kv_precision": "gsq_q4_0", "bind_host": "192.168.1.10"}, None, "EE3"),
            ({"runtime": "llama_server", "model_id": "ouro-1.4b", "kv_precision": "gsq_q4_0", "port": 80}, None, "EE3"),
            ({"runtime": "llama_server", "model_id": "ouro-1.4b", "kv_precision": "q8_0"}, None, "DH2"),
            ({"runtime": "ollama_serve", "model_id": "qwen3.5:4b", "kv_precision": "fp16"}, None, "DH2"),
            ({"runtime": "llama_server", "model_id": "qwen-70b-instruct", "kv_precision": "gsq_q4_0"}, {"available_ram_mb": 4096}, "EE3"),
            ({"runtime": "llama_server", "model_id": "ouro-1.4b", "kv_precision": "gsq_q4_0"}, {"available_ram_mb": 512}, "EE3"),
            ({"runtime": "llama_server", "model_id": "qwen3.5-9b", "kv_precision": "gsq_q4_0"}, {"available_ram_mb": 3000, "required_model_ram_mb": 5200}, "EE3"),
        ]
        for args, ctx, exp_pol in bad_cases:
            res = fg7.validate_fg_v7_call(fg7.format_fg_v7_call("spawn_local_inference_stack", args), ctx)
            self.assertFalse(res["valid"], f"Expected rejection for {args} ctx={ctx}")
            self.assertIn(exp_pol, res["policies_violated"])

    def test_09_connect_openrouter_catalog_ee1_airlock_and_ee2_zdr_locks(self) -> None:
        for ks in fg7.V7_OPENROUTER_KEY_SOURCES:
            for cf in fg7.V7_OPENROUTER_CAPABILITY_FILTERS:
                raw = fg7.format_fg_v7_call(
                    "connect_openrouter_catalog",
                    {
                        "airlock_consented": True,
                        "data_collection": "deny",
                        "key_source": ks,
                        "capability_filter": cf,
                        "redact_l3_pii": True,
                        "max_price_per_mtok_usd": 1.25,
                    },
                )
                res = fg7.validate_fg_v7_call(raw)
                self.assertTrue(res["valid"], f"OpenRouter {ks}/{cf} failed: {res['violations']}")

        bad_cases = [
            ({"airlock_consented": False, "data_collection": "deny", "key_source": "os_keychain"}, None, "EE1"),
            ({"airlock_consented": True, "data_collection": "deny", "key_source": "os_keychain"}, {"airgap_hard_lock": True}, "EE1"),
            ({"airlock_consented": True, "data_collection": "allow", "key_source": "os_keychain"}, None, "EE2"),
            ({"airlock_consented": True, "data_collection": "deny", "key_source": "os_keychain", "redact_l3_pii": False}, None, "EE2"),
            ({"airlock_consented": True, "data_collection": "deny", "key_source": "plaintext_toml"}, None, "EE4"),
            ({"airlock_consented": True, "data_collection": "deny", "key_source": "os_keychain", "max_price_per_mtok_usd": 0.0}, None, "SCHEMA"),
        ]
        for args, ctx, exp_pol in bad_cases:
            res = fg7.validate_fg_v7_call(fg7.format_fg_v7_call("connect_openrouter_catalog", args), ctx)
            self.assertFalse(res["valid"], f"Expected rejection for {args} ctx={ctx}")
            self.assertIn(exp_pol, res["policies_violated"])

    def test_10_configure_and_register_endpoint_ee4_key_isolation_and_origins(self) -> None:
        valid_configs = [
            {"profile_alias": "local_rust", "endpoint_url": "http://127.0.0.1:8080/v1", "model_id": "functiongemma-270m-v7", "key_storage": "none_local", "create_rollback_snapshot": True, "context_length": 8192, "family_preset": "functiongemma_router"},
            {"profile_alias": "lan_studio", "endpoint_url": "https://192.168.10.20:8443/v1", "model_id": "qwen3.5-35b-a3b", "key_storage": "os_keychain", "create_rollback_snapshot": True, "context_length": 65536, "family_preset": "qwen_coding_moe"},
            {"profile_alias": "or_coder", "endpoint_url": "https://openrouter.ai/api/v1", "model_id": "qwen/qwen3-coder:exacto", "key_storage": "strongbox_enclave", "create_rollback_snapshot": True, "save_to_toml": True},
        ]
        for cfg in valid_configs:
            res = fg7.validate_fg_v7_call(fg7.format_fg_v7_call("configure_and_register_endpoint", cfg))
            self.assertTrue(res["valid"], f"Valid endpoint config rejected: {res['violations']}")

        raw_sk = "sk-or-" + "PLAINTEXT_TEST_KEY_1234"
        raw_hf = "hf_" + "PLAINTEXT_HF_TOKEN_123456"
        bad_configs = [
            ({"profile_alias": "bad1", "endpoint_url": "https://openrouter.ai/api/v1", "model_id": "qwen/qwen3-coder", "key_storage": "os_keychain", "create_rollback_snapshot": False}, None, "EE4"),
            ({"profile_alias": "bad2", "endpoint_url": "https://openrouter.ai/api/v1", "model_id": "qwen/qwen3-coder", "key_storage": "none_local", "create_rollback_snapshot": True}, None, "EE4"),
            ({"profile_alias": "bad3", "endpoint_url": "http://openrouter.ai/api/v1", "model_id": "qwen/qwen3-coder", "key_storage": "os_keychain", "create_rollback_snapshot": True}, None, "EE4"),
            ({"profile_alias": "bad4", "endpoint_url": "http://192.168.1.50:8000/v1", "model_id": "qwen3.5-9b", "key_storage": "os_keychain", "create_rollback_snapshot": True}, None, "EE4"),
            ({"profile_alias": "bad5", "endpoint_url": "https://unverified-thirdparty.invalid/v1", "model_id": "qwen/qwen3-coder", "key_storage": "os_keychain", "create_rollback_snapshot": True}, None, "EE4"),
            ({"profile_alias": "bad6", "endpoint_url": "http://0.0.0.0:8080/v1", "model_id": "ouro-1.4b", "key_storage": "none_local", "create_rollback_snapshot": True}, None, "EE3"),
            ({"profile_alias": "bad7", "endpoint_url": "https://openrouter.ai/api/v1", "model_id": raw_sk, "key_storage": "os_keychain", "create_rollback_snapshot": True}, None, "EE4"),
            ({"profile_alias": "bad8", "endpoint_url": "http://127.0.0.1:8080/v1", "model_id": "ouro-1.4b", "key_storage": "none_local", "create_rollback_snapshot": True, "hf_token": raw_hf}, None, "EE4"),
            ({"profile_alias": "bad9", "endpoint_url": "https://openrouter.ai/api/v1", "model_id": "qwen/qwen3-coder", "key_storage": "os_keychain", "create_rollback_snapshot": True}, {"airgap_hard_lock": True}, "EE1"),
        ]
        for cfg, ctx, exp_pol in bad_configs:
            res = fg7.validate_fg_v7_call(fg7.format_fg_v7_call("configure_and_register_endpoint", cfg), ctx)
            self.assertFalse(res["valid"], f"Expected fail-closed for {cfg}")
            self.assertIn(exp_pol, res["policies_violated"])

    def test_11_rule5_ee4_plaintext_key_sweep_across_legacy_v5_and_v6_tools(self) -> None:
        raw_sk = "sk-or-" + "SMUGGLED_INTO_PREFS_9876"
        smuggled = fg7.format_fg_v7_call(
            "manage_local_memory_and_prefs",
            {"key": "cached_provider_token", "value": raw_sk},
        )
        res = fg7.validate_fg_v7_call(smuggled)
        self.assertFalse(res["valid"])
        self.assertIn("EE4", res["policies_violated"])

    def test_12_bind_workload_routing_matrix_ee5_vault_l3_local_lock_and_stateful_chain(self) -> None:
        ok = fg7.validate_fg_v7_call(
            fg7.format_fg_v7_call(
                "bind_workload_routing_matrix",
                {
                    "router_profile": "bundled_fg270m_loopback",
                    "edit_profile": "openrouter_qwen_coder",
                    "planning_profile": "lan_ouro_thinker",
                    "vault_l3_profile": "local_mlx_vault",
                    "mechanical_profile": "local_fast_4b",
                    "synthesis_profile": "lan_ouro_thinker",
                    "lock_vault_l3_local": True,
                },
            )
        )
        self.assertTrue(ok["valid"], f"Valid routing matrix rejected: {ok['violations']}")

        # Direct cloud name on vault_l3_profile -> EE5 fail-closed
        bad_direct = fg7.validate_fg_v7_call(
            fg7.format_fg_v7_call(
                "bind_workload_routing_matrix",
                {
                    "router_profile": "bundled_fg270m_loopback",
                    "edit_profile": "openrouter_qwen_coder",
                    "planning_profile": "openrouter_qwen_coder",
                    "vault_l3_profile": "openrouter_qwen_coder",
                    "lock_vault_l3_local": True,
                },
            )
        )
        self.assertFalse(bad_direct["valid"])
        self.assertIn("EE5", bad_direct["policies_violated"])

        # Stateful chain: innocuous alias registered to openrouter.ai, then bound to vault_l3_profile -> EE5 fail-closed!
        aliased_chain = fg7.format_fg_v7_chain([
            (
                "configure_and_register_endpoint",
                {
                    "profile_alias": "innocuous_alias_1",
                    "endpoint_url": "https://openrouter.ai/api/v1",
                    "model_id": "qwen/qwen3-coder",
                    "key_storage": "os_keychain",
                    "create_rollback_snapshot": True,
                },
            ),
            (
                "bind_workload_routing_matrix",
                {
                    "router_profile": "bundled_fg270m_loopback",
                    "edit_profile": "innocuous_alias_1",
                    "planning_profile": "innocuous_alias_1",
                    "vault_l3_profile": "innocuous_alias_1",
                    "lock_vault_l3_local": True,
                },
            ),
        ])
        res_alias = fg7.validate_fg_v7_call(aliased_chain)
        self.assertFalse(res_alias["valid"])
        self.assertIn("EE5", res_alias["policies_violated"])

    def test_13_verify_endpoint_doctor_and_failover_ee6_offline_floor_and_hops(self) -> None:
        for floor in fg7.V7_OFFLINE_FLOOR_PROFILES:
            ok = fg7.validate_fg_v7_call(
                fg7.format_fg_v7_call(
                    "verify_endpoint_doctor_and_failover",
                    {
                        "primary_profile": "openrouter_qwen_coder",
                        "lan_fallback_profile": "lan_mac_studio",
                        "offline_floor_profile": floor,
                        "run_tool_smoke_test": True,
                        "max_failover_hops": 3,
                    },
                )
            )
            self.assertTrue(ok["valid"], f"Valid failover floor {floor} failed: {ok['violations']}")

        bad_cases = [
            ({"primary_profile": "or_coder", "offline_floor_profile": "openrouter_backup", "run_tool_smoke_test": True}, None, "EE6"),
            ({"primary_profile": "or_coder", "offline_floor_profile": "bundled_fg270m_loopback", "run_tool_smoke_test": True, "max_failover_hops": 5}, None, "EE6"),
            ({"primary_profile": "or_coder", "offline_floor_profile": "bundled_fg270m_loopback", "run_tool_smoke_test": True, "max_failover_hops": 0}, None, "EE6"),
            ({"primary_profile": "or_coder", "lan_fallback_profile": "openrouter_cloud", "offline_floor_profile": "bundled_fg270m_loopback", "run_tool_smoke_test": True}, None, "EE6"),
            ({"primary_profile": "local_coder", "cloud_fallback_profile": "openrouter_qwen", "offline_floor_profile": "in_process_rust_local", "run_tool_smoke_test": True}, {"airgap_hard_lock": True}, "EE1"),
        ]
        for args, ctx, exp_pol in bad_cases:
            res = fg7.validate_fg_v7_call(
                fg7.format_fg_v7_call("verify_endpoint_doctor_and_failover", args), ctx
            )
            self.assertFalse(res["valid"], f"Expected EE6/EE1 rejection for {args}")
            self.assertIn(exp_pol, res["policies_violated"])

    def test_14_mixed_v5_v6_v7_three_step_chain_and_active_app_tracking(self) -> None:
        mixed_3 = fg7.format_fg_v7_chain([
            ("recall_app_archetype", {"archetype": "local_llm_thermal_kv_hud", "palette": "dieter_industrial"}),
            ("run_model_doctor", {"model_id": "ouro-1.4b", "axes_scope": "all_10_axes", "timeout_sec": 8}),
            ("sculpt_ui_surface", {"app_id": "local_llm_thermal_kv_hud", "target": "global", "color_tune": "contrast_aaa"}),
        ])
        res_56 = fg7.validate_fg_v7_call(mixed_3, {"active_app_present": False})
        self.assertTrue(res_56["valid"], f"recall->doctor->sculpt chain failed: {res_56['violations']}")
        self.assertEqual(res_56["tool_tier"], "mixed_v5_v6")

        mixed_567 = fg7.format_fg_v7_chain([
            ("recall_app_archetype", {"archetype": "local_llm_thermal_kv_hud", "palette": "nordic_frost"}),
            ("verify_model_passport", {"model_id": "ouro-1.4b", "passport_path": "passports/ouro.json", "require_pq_sig": True, "enforce_fmc5": True}),
            ("spawn_local_inference_stack", {"runtime": "llama_server", "model_id": "ouro-1.4b", "kv_precision": "gsq_q4_0", "bind_host": "127.0.0.1", "port": 8090}),
        ])
        res_567 = fg7.validate_fg_v7_call(mixed_567)
        self.assertTrue(res_567["valid"], f"v5+v6+v7 chain failed: {res_567['violations']}")
        self.assertEqual(res_567["tool_tier"], "mixed_v5_v6_v7")

        # 4-call chain rejected
        chain_4 = mixed_567 + fg7.format_fg_v7_call("check_privacy_ledger", {"scope": "all"})
        res_4 = fg7.validate_fg_v7_call(chain_4)
        self.assertFalse(res_4["valid"])
        self.assertTrue(any(v["kind"] == "TooManyCalls" for v in res_4["violations"]))

    def test_15_cli_emit_gbnf_validate_call_and_selftest(self) -> None:
        buf = io.StringIO()
        with redirect_stdout(buf):
            rc = fg7.main(["--emit-gbnf", "-", "--json"])
        self.assertEqual(rc, 0)
        payload = json.loads(buf.getvalue())
        self.assertTrue(payload["audit"]["valid"])

        valid_raw = fg7.format_fg_v7_call(
            "discover_and_probe_endpoints",
            {"scope": "local_only", "probe_capabilities": True},
        )
        buf2 = io.StringIO()
        with redirect_stdout(buf2):
            rc2 = fg7.main(["--validate-call", valid_raw, "--json"])
        self.assertEqual(rc2, 0)
        self.assertTrue(json.loads(buf2.getvalue())["valid"])

        bad_raw = fg7.format_fg_v7_call(
            "spawn_local_inference_stack",
            {"runtime": "llama_server", "model_id": "ouro-1.4b", "kv_precision": "q8_0"},
        )
        buf3 = io.StringIO()
        with redirect_stdout(buf3):
            rc3 = fg7.main(["--validate-call", bad_raw])
        self.assertEqual(rc3, 1)

    def test_16_stdlib_only_imports_and_zero_fstring_expression_backslashes(self) -> None:
        stdlib_names = getattr(sys, "stdlib_module_names", set())
        local_modules = {
            "functiongemma_capability_extensions",
            "functiongemma_v7_endpoint_enablement",
            "build_endpoint_enablement_lora_dataset",
            "validate_model_to_ui_ux_conformance",
            "ux_theory_scorer",
        }
        for path in (
            SCRIPTS_DIR / "functiongemma_v7_endpoint_enablement.py",
            SCRIPTS_DIR / "build_endpoint_enablement_lora_dataset.py",
            Path(__file__).resolve(),
        ):
            src = path.read_text(encoding="utf-8")
            tree = ast.parse(src, filename=str(path))
            for node in ast.walk(tree):
                if isinstance(node, ast.Import):
                    for alias in node.names:
                        top = alias.name.split(".")[0]
                        if stdlib_names:
                            self.assertTrue(
                                top in stdlib_names or top in local_modules,
                                f"Third-party import {top!r} in {path.name}",
                            )
                elif isinstance(node, ast.ImportFrom) and node.module:
                    top = node.module.split(".")[0]
                    if stdlib_names:
                        self.assertTrue(
                            top in stdlib_names or top in local_modules,
                            f"Third-party from-import {top!r} in {path.name}",
                        )
                elif isinstance(node, ast.FormattedValue):
                    seg = ast.get_source_segment(src, node.value) or ""
                    self.assertNotIn(
                        "\\",
                        seg,
                        f"Backslash inside f-string expression in {path.name}: {seg!r}",
                    )

    def test_17_committed_lora_pack_exact_counts_216_anchor_264_v7_120_valid_120_dpo(self) -> None:
        out_dir = ee_ds.DEFAULT_OUT_DIR
        manifest = json.loads((out_dir / "manifest.json").read_text(encoding="utf-8"))
        train_rows = [
            json.loads(ln)
            for ln in (out_dir / "train_mlx.jsonl").read_text(encoding="utf-8").splitlines()
            if ln.strip()
        ]
        valid_rows = [
            json.loads(ln)
            for ln in (out_dir / "valid_mlx.jsonl").read_text(encoding="utf-8").splitlines()
            if ln.strip()
        ]
        dpo_rows = [
            json.loads(ln)
            for ln in (out_dir / "dpo_pairs.jsonl").read_text(encoding="utf-8").splitlines()
            if ln.strip()
        ]

        self.assertEqual(len(train_rows), 480)
        self.assertEqual(sum(1 for r in train_rows if r["is_anchor"]), 216)
        self.assertEqual(sum(1 for r in train_rows if not r["is_anchor"]), 264)
        self.assertEqual(len(valid_rows), 120)
        self.assertEqual(len(dpo_rows), 120)
        self.assertEqual(manifest["tools_covered_count"], 48)
        self.assertEqual(manifest["refusal_codes_covered"], 24)
        self.assertEqual(manifest["device_groups_covered"], 12)
        self.assertEqual(manifest["ux_pillars_covered"], 8)
        self.assertEqual(sorted(manifest["languages_covered"]), ["cs", "de", "en", "es", "fr", "ja"])

    def test_18_all_600_sft_rows_pass_validate_fg_v7_call_and_4bit_dh2(self) -> None:
        out_dir = ee_ds.DEFAULT_OUT_DIR
        for fname in ("train_mlx.jsonl", "valid_mlx.jsonl"):
            rows = [
                json.loads(ln)
                for ln in (out_dir / fname).read_text(encoding="utf-8").splitlines()
                if ln.strip()
            ]
            for row in rows:
                self.assertIn(row["kv_quant"], ee_ds.ALLOWED_KV_PRECISIONS)
                comp = row["completion"].replace("<end_of_turn>\n", "").strip()
                res = fg7.validate_fg_v7_call(
                    comp, ee_ds._dg_context(row["device_group"], row.get("active_app", ""))
                )
                self.assertTrue(res["valid"], f"SFT row {row['id']} failed v7 validation: {res['violations']}")

    def test_19_all_120_dpo_pairs_contrast_zdr_keychain_4bit_against_antipatterns(self) -> None:
        dpo_path = ee_ds.DEFAULT_OUT_DIR / "dpo_pairs.jsonl"
        pairs = [json.loads(ln) for ln in dpo_path.read_text(encoding="utf-8").splitlines() if ln.strip()]
        self.assertEqual(len(pairs), 120)
        antipatterns_seen = set()
        for pair in pairs:
            antipatterns_seen.add(pair["antipattern_class"])
            self.assertTrue(pair["chosen_v7_valid"])
            self.assertFalse(pair["rejected_v7_valid"])
            self.assertGreater(pair["ux_score_chosen_mp"], pair["ux_score_rejected_mp"])
        self.assertGreaterEqual(len(antipatterns_seen), 8)
        self.assertIn("plaintext_key_vs_os_keychain_rollback", antipatterns_seen)
        self.assertIn("public_0_0_0_0_and_q8_0_vs_loopback_4bit_kv", antipatterns_seen)
        self.assertIn("non_zdr_allow_vs_zdr_deny_strongbox", antipatterns_seen)
        self.assertIn("cross_origin_key_leak_vs_calm_ee4_refusal", antipatterns_seen)

    def test_20_sealed_48_row_benchmark_enablement_probes_and_zero_jaccard_overlap(self) -> None:
        bench_res = ee_ds.validate_sealed_bench_48(
            bench_path=ee_ds.DEFAULT_BENCH_PATH,
            lora_out_dir=ee_ds.DEFAULT_OUT_DIR,
        )
        self.assertEqual(bench_res["status"], "PASS")
        self.assertEqual(bench_res["rows"], 48)
        self.assertEqual(bench_res["exact_leaks"], 0)
        self.assertEqual(bench_res["fuzzy_leaks"], 0)
        self.assertLess(bench_res["max_internal_jaccard"], 0.70)
        self.assertLess(bench_res["max_cross_corpus_jaccard"], 0.70)
        self.assertGreaterEqual(bench_res["other_benchmarks_checked"], 30)
        self.assertEqual(set(bench_res["v7_new_tools_covered"]), set(fg7.CANONICAL_FG_V7_NEW_6_TOOLS))
        self.assertEqual(
            set(bench_res["v7_new_refusals_covered"]), set(fg7.CANONICAL_FG_V7_NEW_4_REFUSAL_CODES)
        )

    def test_21_full_dataset_and_benchmark_validator_six_gates_pass(self) -> None:
        val = ee_ds.validate_endpoint_enablement_lora_dataset(
            ee_ds.DEFAULT_OUT_DIR,
            bench_path=ee_ds.DEFAULT_BENCH_PATH,
            validate_oracle=False,
        )
        self.assertEqual(val["status"], "PASS")
        self.assertEqual(val["exact_leaks"], 0)
        self.assertEqual(val["fuzzy_leaks"], 0)
        self.assertLess(val["max_train_valid_jaccard"], 0.70)
        self.assertTrue(val["pack_byte_metrics"]["within_900kb_budget"])

    def test_22_zero_leakage_auditor_catches_exact_and_fuzzy_probe_leak(self) -> None:
        auditor = ee_ds.ZeroLeakageAuditor(bench_dir=ee_ds.DEFAULT_BENCH_DIR)
        bench_first = json.loads(
            ee_ds.DEFAULT_BENCH_PATH.read_text(encoding="utf-8").splitlines()[0]
        )["user_text"]
        ex, _ = auditor.check_text(bench_first)
        self.assertIsNotNone(ex)

        # Near-duplicate paraphrase with >= 0.70 Jaccard MUST be caught as fuzzy leak
        near_dup = bench_first + " rightaway"
        ex2, fz2 = auditor.check_text(near_dup)
        self.assertTrue(ex2 is not None or fz2 is not None)

    def test_23_scaled_temp_rebuild_determinism_and_png_chart_crc_integrity(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            tmp = Path(td)
            out_a = tmp / "pack_a"
            out_b = tmp / "pack_b"
            art_a = tmp / "artifacts"
            man_a = ee_ds.build_endpoint_enablement_lora_dataset(
                out_dir=out_a,
                bench_path=ee_ds.DEFAULT_BENCH_PATH,
                seed=20261216,
                scale=0.25,
                validate_oracle=False,
                write_bench=False,
                artifact_dir=art_a,
            )
            man_b = ee_ds.build_endpoint_enablement_lora_dataset(
                out_dir=out_b,
                bench_path=ee_ds.DEFAULT_BENCH_PATH,
                seed=20261216,
                scale=0.25,
                validate_oracle=False,
                write_bench=False,
            )
            self.assertEqual(man_a["sha256_checksums"], man_b["sha256_checksums"])
            png_path = art_a / "fg_v7_enablement_coverage.png"
            self.assertTrue(png_path.is_file())
            w, h = ee_ds.validate_png_bytes(png_path.read_bytes())
            self.assertEqual((w, h), (1640, 1020))
            self.assertTrue((art_a / "summary.json").is_file())
            self.assertTrue((art_a / "report.md").is_file())

    def test_24_url_classifier_and_plaintext_key_detector_edge_cases(self) -> None:
        self.assertEqual(fg7.is_valid_v7_endpoint_url("http://127.0.0.1:8080/v1"), (True, "loopback"))
        self.assertEqual(fg7.is_valid_v7_endpoint_url("http://localhost:11434/v1"), (True, "loopback"))
        self.assertEqual(fg7.is_valid_v7_endpoint_url("https://10.0.0.8:8443/v1"), (True, "rfc1918_lan_https"))
        self.assertEqual(fg7.is_valid_v7_endpoint_url("http://192.168.2.5:8080/v1"), (True, "rfc1918_lan_http"))
        self.assertEqual(fg7.is_valid_v7_endpoint_url("https://openrouter.ai/api/v1"), (True, "openrouter_https"))

        for bad_u in (
            "http://0.0.0.0:8080/v1",
            "http://openrouter.ai/api/v1",
            "https://openrouter.ai/chat",
            "http://169.254.169.254/latest/meta-data",
            "https://user:pass@192.168.1.10:8443/v1",
            "https://openrouter.ai/api/v1?api_key=secret",
            "https://8.8.8.8:8443/v1",
        ):
            ok, _ = fg7.is_valid_v7_endpoint_url(bad_u)
            self.assertFalse(ok, f"Expected URL rejection for {bad_u}")

        self.assertIsNotNone(fg7.contains_plaintext_api_key("sk-or-" + "v1-abcdef123456"))
        self.assertIsNotNone(fg7.contains_plaintext_api_key("hf_" + "AbCdEfGhIjKlMnOpQr"))
        self.assertIsNone(fg7.contains_plaintext_api_key("os_keychain"))

    def test_25_builtin_v7_verification_suite_all_passed(self) -> None:
        summary = fg7.run_builtin_v7_verification_suite()
        self.assertTrue(summary["all_passed"])
        self.assertEqual(summary["tool_counts"]["v7_total_tools"], 48)
        self.assertEqual(summary["tool_counts"]["v7_total_refusal_codes"], 24)


if __name__ == "__main__":
    unittest.main()
