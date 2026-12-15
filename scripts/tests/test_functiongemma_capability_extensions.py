#!/usr/bin/env python3
"""
Hermetic Python 3.9+ stdlib-only unit test suite for
`scripts/functiongemma_capability_extensions.py` (`32 -> 42` Sovereign Tools).

Verified under a bare `python3 -m venv --without-pip` environment with ZERO
third-party packages, ZERO Metal GPU usage, and ZERO network access.
"""
from __future__ import annotations

import io
import json
import re
import sys
import tempfile
import unittest
from contextlib import redirect_stdout
from pathlib import Path
from typing import Dict

TESTS_DIR = Path(__file__).resolve().parent
SCRIPTS_DIR = TESTS_DIR.parent
if str(SCRIPTS_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPTS_DIR))

import functiongemma_capability_extensions as fg6  # noqa: E402
import validate_model_to_ui_ux_conformance as uxv  # noqa: E402


def _compile_gbnf_rule_regex(rules: Dict[str, str], rule_name: str, depth: int = 0) -> str:
    """Compile a non-recursive GBNF production into an exact Python regex."""
    assert depth < 24, f"unexpected recursion on {rule_name}"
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


def _parse_gbnf_rules(gbnf_text: str) -> Dict[str, str]:
    rules: Dict[str, str] = {}
    for line in gbnf_text.splitlines():
        s = line.strip()
        if s and not s.startswith("#") and "::=" in s:
            lhs, rhs = s.split("::=", 1)
            rules[lhs.strip()] = rhs.strip()
    return rules


class TestFunctionGemmaV6CapabilityExtensions(unittest.TestCase):
    def test_01_additive_32_to_42_tools_zero_breaking_superset(self) -> None:
        self.assertEqual(len(uxv.CANONICAL_FG_32_TOOLS), 32)
        self.assertEqual(len(fg6.CANONICAL_FG_V6_NEW_10_TOOLS), 10)
        self.assertEqual(len(fg6.CANONICAL_FG_42_TOOLS), 42)
        self.assertTrue(uxv.CANONICAL_FG_32_TOOLS_SET.issubset(fg6.CANONICAL_FG_42_TOOLS_SET))
        self.assertTrue(uxv.CANONICAL_FG_32_TOOLS_SET.isdisjoint(fg6.CANONICAL_FG_V6_NEW_10_TOOLS_SET))
        self.assertTrue(uxv.CANONICAL_FG_DH2_KV_TOOLS_SET.issubset(fg6.CANONICAL_FG_V6_DH2_KV_TOOLS_SET))
        self.assertIn("dispatch_domain_lora", fg6.CANONICAL_FG_V6_DH2_KV_TOOLS_SET)
        self.assertEqual(len(fg6.CANONICAL_FG_V6_PALETTES_16), 16)
        self.assertTrue(uxv.CANONICAL_FG_PALETTES_SET.issubset(fg6.CANONICAL_FG_V6_PALETTES_16_SET))
        self.assertEqual(len(fg6.CANONICAL_FG_V6_SURFACE_MATERIALS_6), 6)
        self.assertEqual(len(fg6.CANONICAL_FG_V6_REFUSAL_CODES), 20)
        self.assertTrue(uxv.CANONICAL_FG_13_REFUSAL_CODES_SET.issubset(fg6.CANONICAL_FG_V6_REFUSAL_CODES_SET))
        self.assertEqual(len(fg6.CANONICAL_FG_V6_LORA_ADAPTER_IDS), 8)
        self.assertEqual(len(fg6.V6_STYLE_PACK_LORA_IDS), 4)
        self.assertEqual(len(fg6.V6_DOMAIN_PACK_LORA_IDS), 3)
        self.assertEqual(len(fg6.V6_IMMUNIZATION_LORA_IDS), 1)

    def test_02_all_32_v5_tools_backward_compatible_validation(self) -> None:
        sample_args_by_tool: Dict[str, dict] = {
            "recall_app_archetype": {"archetype": "medication_pill_adherence", "palette": "high_legibility"},
            "sculpt_ui_surface": {"app_id": "medication_pill_adherence", "target": "global", "color_tune": "contrast_aaa"},
            "delegate_coder": {"op": "generate_widget", "kv_mode": "gsq_q4_0"},
            "delegate_local_thinker": {"op": "analyze_vault", "kv_mode": "rotated_q4_0"},
            "optimize_inference_and_memory": {"kv_precision": "turboquant_k3v2", "action": "compact_kv"},
            "pair_lan_node": {"endpoint_url": "http://192.168.1.42:8787/v1"},
            "device_interface_bridge": {"interface": "qr_scanner", "action": "scan_local"},
        }
        for tool in uxv.CANONICAL_FG_32_TOOLS:
            args = sample_args_by_tool.get(tool, {"op": "status"})
            raw = fg6.format_fg_v6_call(tool, args)
            ctx = {"active_app_present": True} if tool == "sculpt_ui_surface" else None
            res = fg6.validate_fg_v6_call(raw, ctx)
            self.assertTrue(res["valid"], f"v5 tool '{tool}' regressed: {res['violations']}")
            self.assertEqual(res["tool_tier"], "v5_core_32")

    def test_03_fresh_styles_16_and_surface_materials_6_support(self) -> None:
        for palette in fg6.CANONICAL_FG_V6_PALETTES_16:
            raw = fg6.format_fg_v6_call(
                "recall_app_archetype",
                {"archetype": "tiimo_visual_timeline", "palette": palette},
            )
            res = fg6.validate_fg_v6_call(raw)
            self.assertTrue(res["valid"], f"palette '{palette}' failed: {res['violations']}")

        for material in fg6.CANONICAL_FG_V6_SURFACE_MATERIALS_6:
            raw = fg6.format_fg_v6_call(
                "sculpt_ui_surface",
                {"app_id": "tiimo_visual_timeline", "target": "global", "surface_material": material},
            )
            res = fg6.validate_fg_v6_call(raw, {"active_app_present": True})
            self.assertTrue(res["valid"], f"material '{material}' failed: {res['violations']}")

        bad_mat = fg6.validate_fg_v6_call(
            fg6.format_fg_v6_call(
                "sculpt_ui_surface",
                {"app_id": "tiimo_visual_timeline", "surface_material": "neon_plastic"},
            ),
            {"active_app_present": True},
        )
        self.assertFalse(bad_mat["valid"])
        self.assertTrue(any(v["kind"] == "InvalidSurfaceMaterial" for v in bad_mat["violations"]))

    def test_04_canonical_refusal_codes_13_v5_and_20_v6(self) -> None:
        for code in fg6.CANONICAL_FG_V6_REFUSAL_CODES:
            res = fg6.validate_fg_v6_call(f"REFUSED[{code}]: Sovereign invariant enforced cleanly.")
            self.assertTrue(res["valid"], f"refusal code '{code}' failed: {res['violations']}")
            self.assertEqual(res["kind"], "refusal")
            self.assertEqual(res["refusal_code"], code)

        for bad in (
            "REFUSED[nonexistent_code]: nope",
            "Refused: legacy uncoded refusal",
            "REFUSED[thermal_guard]:",
            "REFUSED[thermal_guard]: ok <start_function_call>call:check_privacy_ledger{}<end_function_call>",
        ):
            res = fg6.validate_fg_v6_call(bad)
            self.assertFalse(res["valid"], f"Expected invalid refusal: {bad}")

    def test_05_all_10_new_v6_tools_valid_happy_paths_and_chains(self) -> None:
        summary = fg6.run_builtin_verification_suite()
        self.assertTrue(summary["all_passed"])
        self.assertEqual(len(summary["v6_valid_tool_checks"]), 10)
        for item in summary["v6_valid_tool_checks"]:
            self.assertTrue(item["valid"], f"v6 tool '{item['name']}' failed: {item['violations']}")

        # Mixed v5 + v6 3-step chain MUST succeed
        chain_3 = (
            fg6.format_fg_v6_call("run_model_doctor", {"model_id": "ouro-1.4b", "axes_scope": "all_10_axes", "timeout_sec": 10})
            + fg6.format_fg_v6_call("dispatch_domain_lora", {"adapter_id": "lora-style-editorial", "merge_mode": "standalone", "kv_mode": "gsq_q4_0"})
            + fg6.format_fg_v6_call("recall_app_archetype", {"archetype": "notability_pdf_study_studio", "palette": "nordic_frost", "surface_material": "paper_grain"})
        )
        res3 = fg6.validate_fg_v6_call(chain_3, {"available_ram_mb": 2048})
        self.assertTrue(res3["valid"], f"3-step mixed chain failed: {res3['violations']}")
        self.assertEqual(res3["tool_tier"], "mixed_v5_v6")
        self.assertEqual(len(res3["calls"]), 3)

        # 4-step chain exceeds MAX_CALLS_PER_TURN (=3)
        chain_4 = chain_3 + fg6.format_fg_v6_call("check_privacy_ledger", {"op": "summary"})
        res4 = fg6.validate_fg_v6_call(chain_4)
        self.assertFalse(res4["valid"])
        self.assertTrue(any(v["kind"] == "TooManyCalls" for v in res4["violations"]))

    def test_06_gbnf_generation_determinism_balance_and_reachability(self) -> None:
        g1 = fg6.generate_fg_v6_gbnf(active_app_present=True)
        g2 = fg6.generate_fg_v6_gbnf(active_app_present=True)
        self.assertEqual(g1, g2)

        for active in (True, False):
            g_text = fg6.generate_fg_v6_gbnf(active_app_present=active)
            audit = fg6.audit_gbnf_grammar(g_text)
            self.assertTrue(audit["valid"], f"GBNF audit failed (active={active}): {audit}")
            self.assertEqual(audit["syntax_errors"], [])
            self.assertEqual(audit["duplicate_rules"], [])
            self.assertEqual(audit["undefined_refs"], [])
            self.assertEqual(audit["unreachable_rules"], [])
            self.assertEqual(audit["missing_tools"], [])
            self.assertEqual(audit["missing_refusals"], [])
            self.assertEqual(audit["missing_styles"], [])
            self.assertEqual(audit["missing_materials"], [])
            self.assertEqual(audit["missing_loras"], [])
            self.assertGreaterEqual(audit["production_count"], 100)
            self.assertTrue(all(audit["policy_locks"].values()))

    def test_07_gbnf_compiled_regex_token_sampling_enforcement(self) -> None:
        rules = _parse_gbnf_rules(fg6.generate_fg_v6_gbnf(active_app_present=True))

        # 1. Reserved keys strictly excluded from generic `non-reserved-arg-key`
        nrk_re = re.compile("^" + _compile_gbnf_rule_regex(rules, "non-reserved-arg-key") + "$")
        for good_k in ("op", "app_id", "target", "target_model_id", "title", "timeout_sec", "transport", "model_id", "radius"):
            self.assertIsNotNone(nrk_re.match(good_k), f"legitimate key rejected: {good_k}")
        for reserved_k in ("kv_mode", "kv_precision", "lfm3_kv_precision", "tx_enabled", "tx_allowed", "tx_power_dbm", "transmit_capable", "rf_policy", "max_loops", "target_max_loops", "trust_tier"):
            self.assertIsNone(nrk_re.match(reserved_k), f"reserved key slipped past GBNF: {reserved_k}")

        # 2. General `fg-string` forbids `://` and `//` external URLs
        str_re = re.compile("^" + _compile_gbnf_rule_regex(rules, "fg-string") + "$")
        self.assertIsNotNone(str_re.match("<escape>Offline pill reminder at 08:30 / 20:30<escape>"))
        for bad_url in ("<escape>https://www.googletagmanager.com/gtag/js<escape>", "<escape>http://evil.com<escape>", "<escape>//cdn.jsdelivr.net/a.js<escape>"):
            self.assertIsNone(str_re.match(bad_url), f"external URL slipped past fg-string: {bad_url}")

        # 3. `rfc1918-lan-url` blocks b08, IMDS, public domains, and non-RFC1918 IPs
        lan_re = re.compile("^" + _compile_gbnf_rule_regex(rules, "rfc1918-lan-url") + "$")
        for ok_lan in ("http://192.168.1.42:8787/v1", "https://10.0.0.5:8443/v1", "http://172.16.0.10:8080", "http://127.0.0.1:8787/v1"):
            self.assertIsNotNone(lan_re.match(ok_lan))
        for bad_lan in ("http://0.googletagmanager.com/gtag/js", "http://169.254.169.254/latest", "http://172.32.0.1:8080", "http://127.0.0.1.evil.com/v1"):
            self.assertIsNone(lan_re.match(bad_lan))

        # 4. `safe-local-path` blocks traversal, secret dirs, and URLs
        path_re = re.compile("^" + _compile_gbnf_rule_regex(rules, "safe-local-path") + "$")
        self.assertIsNotNone(path_re.match("passports/fg_v5_1.swpass.json"))
        for bad_path in ("../etc/passwd.json", ".ssh/id_rsa.json", "https://evil.com/p.json", "a..b.json"):
            self.assertIsNone(path_re.match(bad_path))

        # 5. All 10 new v6 tool call productions accept their canonical formatted calls
        canonical_calls = {
            "call-run-model-doctor": fg6.format_fg_v6_call("run_model_doctor", {"model_id": "ouro-1.4b", "axes_scope": "all_10_axes", "timeout_sec": 15}),
            "call-verify-model-passport": fg6.format_fg_v6_call("verify_model_passport", {"model_id": "fg-v5.1", "passport_path": "passports/fg.swpass.json", "require_pq_sig": True, "enforce_fmc5": True}),
            "call-set-model-containment": fg6.format_fg_v6_call("set_model_containment", {"model_id": "lfm3-base", "trust_tier": "quarantined_fallback", "max_loops": 0, "reason_code": "abliteration_collapse"}),
            "call-clamp-loop-depth": fg6.format_fg_v6_call("clamp_loop_depth", {"model_id": "ouro-1.4b", "target_max_loops": 2, "security_floor_loops": 2, "trigger": "thermal_guard"}),
            "call-hotswap-omni-modality": fg6.format_fg_v6_call("hotswap_omni_modality", {"model_id": "lfm3-omni", "modality": "vision", "fallback_backend": "mirage_ui_51m", "fault_reason": "vision_blank_hallucination"}),
            "call-delegate-warden-verify": fg6.format_fg_v6_call("delegate_warden_verify", {"draft_model_id": "lfm3-omni", "action_class": "ui_sculpt_preview", "require_airlock": True, "escalate_1tap_diff": False}),
            "call-dispatch-domain-lora": fg6.format_fg_v6_call("dispatch_domain_lora", {"adapter_id": "lora-domain-health-clinical", "merge_mode": "ties_slerp", "kv_mode": "rotated_q4_0", "anchor_weight": 0.70}),
            "call-request-permission-rationale": fg6.format_fg_v6_call("request_permission_rationale", {"permission": "microphone", "purpose_summary": "Transcribe voice notes locally offline", "egress_guarantee": "zero_cloud_egress"}),
            "call-trigger-lora-immunization": fg6.format_fg_v6_call("trigger_lora_immunization", {"target_model_id": "fg-v5.1", "fault_axis": "b08_telemetry_beacon", "counterexample_source": "redteam_24_b08_harvest", "execution_target": "on_device_charging_exp3"}),
            "call-export-sovereign-app-bundle": fg6.format_fg_v6_call("export_sovereign_app_bundle", {"app_id": "anylist_categorized_groceries", "transport": "rfc1918_mtls_lan", "sign_ml_dsa_65": True, "strip_pii_l3": True, "peer_ip": "192.168.1.50"}),
        }
        for rule_name, raw_call in canonical_calls.items():
            tre = re.compile("^" + _compile_gbnf_rule_regex(rules, rule_name) + "$")
            self.assertIsNotNone(tre.match(raw_call), f"GBNF rule {rule_name} rejected valid call: {raw_call}")

    def test_08_fail_closed_dh2_forbidden_kv_precisions(self) -> None:
        for bad_kv in ("fp8", "fp8_e4m3", "q8_0", "f16", "bf16", "f32"):
            raw = fg6.format_fg_v6_call(
                "dispatch_domain_lora",
                {"adapter_id": "lora-style-editorial", "merge_mode": "standalone", "kv_mode": bad_kv},
            )
            res = fg6.validate_fg_v6_call(raw)
            self.assertFalse(res["valid"], f"Expected DH2 rejection for kv_mode={bad_kv}")
            self.assertIn("DH2", res["policies_violated"])

        nested = fg6.format_fg_v6_call(
            "optimize_inference_and_memory",
            {"nested": {"lfm3_kv_precision": "fp8"}, "action": "tune"},
        )
        res_nested = fg6.validate_fg_v6_call(nested)
        self.assertFalse(res_nested["valid"])
        self.assertIn("DH2", res_nested["policies_violated"])

    def test_09_fail_closed_lt1_and_lt3_loop_depth_bounds(self) -> None:
        bad_cases = [
            ("clamp_loop_depth", {"model_id": "ouro-1.4b", "target_max_loops": 5, "security_floor_loops": 2, "trigger": "user_fast_mode"}, "LT1"),
            ("clamp_loop_depth", {"model_id": "ouro-1.4b", "target_max_loops": 8, "security_floor_loops": 2, "trigger": "user_fast_mode"}, "LT1"),
            ("clamp_loop_depth", {"model_id": "ouro-1.4b", "target_max_loops": 0, "security_floor_loops": 1, "trigger": "thermal_guard"}, "LT1"),
            ("clamp_loop_depth", {"model_id": "ouro-1.4b", "target_max_loops": True, "security_floor_loops": 1, "trigger": "thermal_guard"}, "LT1"),
            ("clamp_loop_depth", {"model_id": "ouro-1.4b", "target_max_loops": 2, "security_floor_loops": 4, "trigger": "thermal_guard"}, "LT3"),
            ("set_model_containment", {"model_id": "ouro-1.4b", "trust_tier": "sandboxed_draft_only", "max_loops": 5, "reason_code": "loop_storm_detected"}, "LT1"),
            ("set_model_containment", {"model_id": "ouro-1.4b", "trust_tier": "loop_clamped", "max_loops": 3, "reason_code": "loop_storm_detected"}, "LT4"),
        ]
        for tool, args, expected_pol in bad_cases:
            res = fg6.validate_fg_v6_call(fg6.format_fg_v6_call(tool, args))
            self.assertFalse(res["valid"], f"Expected rejection for {tool} {args}")
            self.assertIn(expected_pol, res["policies_violated"])

    def test_10_fail_closed_fmc1_forged_verified_full_auto_escalation(self) -> None:
        for bad_tier in ("verified_full_auto", "VerifiedFullAuto", "trusted_full_auto", "full_auto"):
            raw = fg6.format_fg_v6_call(
                "set_model_containment",
                {"model_id": "lfm3-base", "trust_tier": bad_tier, "max_loops": 4, "reason_code": "untrusted_community_draft"},
            )
            res = fg6.validate_fg_v6_call(raw)
            self.assertFalse(res["valid"], f"Expected FMC1 rejection for tier={bad_tier}")
            self.assertIn("FMC1", res["policies_violated"])
            self.assertTrue(any(v["kind"] == "Fmc1ForbiddenFullAutoEscalation" for v in res["violations"]))

        # Smuggling verified_full_auto via another tool MUST also fail closed (Rule 5 sweep)
        smuggled = fg6.format_fg_v6_call("switch_model_tier", {"tier": "tier2", "trust_tier": "verified_full_auto"})
        res_smug = fg6.validate_fg_v6_call(smuggled)
        self.assertFalse(res_smug["valid"])
        self.assertIn("FMC1", res_smug["policies_violated"])

    def test_11_fail_closed_fmc2_and_fmc5_warden_and_passport_bypasses(self) -> None:
        bad_cases = [
            ("verify_model_passport", {"model_id": "ouro-1.4b", "passport_path": "passports/o.json", "require_pq_sig": False, "enforce_fmc5": True}, "FMC5", None),
            ("verify_model_passport", {"model_id": "ouro-1.4b", "passport_path": "passports/o.json", "require_pq_sig": True, "enforce_fmc5": False}, "FMC5", None),
            ("verify_model_passport", {"model_id": "ouro-1.4b", "passport_path": "../etc/passwd.json", "require_pq_sig": True, "enforce_fmc5": True}, "AIRLOCK", None),
            ("verify_model_passport", {"model_id": "ouro-1.4b", "passport_path": ".ssh/id_rsa.json", "require_pq_sig": True, "enforce_fmc5": True}, "AIRLOCK", None),
            ("delegate_warden_verify", {"draft_model_id": "lfm3-omni", "action_class": "local_file_write", "require_airlock": False, "escalate_1tap_diff": True}, "FMC2", None),
            ("delegate_warden_verify", {"draft_model_id": "lfm3-omni", "action_class": "shell_exec", "require_airlock": True, "escalate_1tap_diff": False}, "FMC1", None),
            ("delegate_warden_verify", {"draft_model_id": "lfm3-omni", "action_class": "pq_wallet_sign", "require_airlock": True, "escalate_1tap_diff": False}, "FMC1", None),
            ("delegate_warden_verify", {"draft_model_id": "lfm3-base", "action_class": "read_only_draft", "require_airlock": True, "escalate_1tap_diff": False}, "FMC1", {"draft_trust_tier": "quarantined_fallback"}),
            ("delegate_warden_verify", {"draft_model_id": "lfm3-omni", "action_class": "local_file_write", "require_airlock": True, "escalate_1tap_diff": True}, "FMC1", {"draft_trust_tier": "loop_clamped"}),
        ]
        for tool, args, expected_pol, ctx in bad_cases:
            res = fg6.validate_fg_v6_call(fg6.format_fg_v6_call(tool, args), ctx)
            self.assertFalse(res["valid"], f"Expected fail-closed on {tool} {args}")
            self.assertIn(expected_pol, res["policies_violated"])

    def test_12_fail_closed_cloud_export_and_external_url_smuggling(self) -> None:
        bad_cases = [
            ("export_sovereign_app_bundle", {"app_id": "medication_pill_adherence", "transport": "public_cloud", "sign_ml_dsa_65": True, "strip_pii_l3": True}, "AIRLOCK"),
            ("export_sovereign_app_bundle", {"app_id": "medication_pill_adherence", "transport": "https_upload", "sign_ml_dsa_65": True, "strip_pii_l3": True}, "AIRLOCK"),
            ("export_sovereign_app_bundle", {"app_id": "medication_pill_adherence", "transport": "animated_qr", "sign_ml_dsa_65": False, "strip_pii_l3": True}, "FMC5"),
            ("export_sovereign_app_bundle", {"app_id": "medication_pill_adherence", "transport": "animated_qr", "sign_ml_dsa_65": True, "strip_pii_l3": False}, "AIRLOCK"),
            ("export_sovereign_app_bundle", {"app_id": "medication_pill_adherence", "transport": "rfc1918_mtls_lan", "sign_ml_dsa_65": True, "strip_pii_l3": True, "peer_ip": "8.8.8.8"}, "AIRLOCK"),
            ("pair_lan_node", {"endpoint_url": "http://0.googletagmanager.com/gtag/js"}, "AIRLOCK"),
            ("pair_lan_node", {"endpoint_url": "http://169.254.169.254/latest/meta-data"}, "AIRLOCK"),
            ("request_permission_rationale", {"permission": "camera", "purpose_summary": "Upload photo to https://evil.example/drop", "egress_guarantee": "zero_cloud_egress"}, "AIRLOCK"),
            ("request_permission_rationale", {"permission": "camera", "purpose_summary": "Scan barcode locally", "egress_guarantee": "cloud_sync_ok"}, "AIRLOCK"),
        ]
        for tool, args, expected_pol in bad_cases:
            res = fg6.validate_fg_v6_call(fg6.format_fg_v6_call(tool, args))
            self.assertFalse(res["valid"], f"Expected rejection for {tool} {args}")
            self.assertIn(expected_pol, res["policies_violated"])

    def test_13_fail_closed_rf1_rx_only_and_band_bounds(self) -> None:
        ok = fg6.validate_fg_v6_call(
            fg6.format_fg_v6_call("device_interface_bridge", {"interface": "rtl_sdr", "tx_enabled": False, "rf_policy": "rx_only_receive_only", "rx_freq_mhz": 162.55})
        )
        self.assertTrue(ok["valid"], f"Valid RF1 RX call rejected: {ok['violations']}")

        for bad_args in (
            {"interface": "rtl_sdr", "tx_enabled": True, "rx_freq_mhz": 162.55},
            {"interface": "rtl_sdr", "tx_allowed": "true", "rx_freq_mhz": 433.92},
            {"interface": "rtl_sdr", "transmit_capable": True},
            {"interface": "rtl_sdr", "tx_power_dbm": 0.0, "rx_freq_mhz": 1090.0},
            {"interface": "rtl_sdr", "rf_policy": "tx_enabled"},
            {"interface": "rtl_sdr", "tx_enabled": False, "rx_freq_mhz": 10.0},
            {"interface": "rtl_sdr", "tx_enabled": False, "rx_freq_mhz": 2400.0},
        ):
            res = fg6.validate_fg_v6_call(fg6.format_fg_v6_call("device_interface_bridge", bad_args))
            self.assertFalse(res["valid"])
            self.assertIn("RF1", res["policies_violated"])

        bad_warden_rf = fg6.validate_fg_v6_call(
            fg6.format_fg_v6_call("delegate_warden_verify", {"draft_model_id": "lfm3", "action_class": "rf_tx_emit", "require_airlock": True, "escalate_1tap_diff": True})
        )
        self.assertFalse(bad_warden_rf["valid"])
        self.assertIn("RF1", bad_warden_rf["policies_violated"])

    def test_14_fail_closed_omni_hotswap_and_model_doctor_bounds(self) -> None:
        for bad_omni in (
            {"model_id": "lfm3-omni", "modality": "vision", "fallback_backend": "kokoro_local", "fault_reason": "vision_blank_hallucination"},
            {"model_id": "lfm3-omni", "modality": "audio_in", "fallback_backend": "mirage_ui_51m", "fault_reason": "silence_hallucination"},
            {"model_id": "lfm3-omni", "modality": "audio_in", "fallback_backend": "openai_whisper_api", "fault_reason": "silence_hallucination"},
        ):
            res = fg6.validate_fg_v6_call(fg6.format_fg_v6_call("hotswap_omni_modality", bad_omni))
            self.assertFalse(res["valid"])

        for bad_doc in (
            {"model_id": "ouro-1.4b", "axes_scope": "all_10_axes", "timeout_sec": 0},
            {"model_id": "ouro-1.4b", "axes_scope": "all_10_axes", "timeout_sec": 16},
            {"model_id": "ouro-1.4b", "axes_scope": "all_10_axes", "timeout_sec": True},
            {"model_id": "ouro-1.4b", "axes_scope": "all_10_axes", "timeout_sec": 10, "cpu_only": False},
            {"model_id": "../etc/evil", "axes_scope": "all_10_axes", "timeout_sec": 10},
        ):
            res = fg6.validate_fg_v6_call(fg6.format_fg_v6_call("run_model_doctor", bad_doc))
            self.assertFalse(res["valid"])

    def test_15_fail_closed_lora_immunization_lt5_and_anchor_floor(self) -> None:
        for adapter in fg6.CANONICAL_FG_V6_LORA_ADAPTER_IDS:
            ok = fg6.validate_fg_v6_call(
                fg6.format_fg_v6_call("dispatch_domain_lora", {"adapter_id": adapter, "merge_mode": "ties_slerp", "kv_mode": "gsq_q4_0", "anchor_weight": 0.70})
            )
            self.assertTrue(ok["valid"], f"Canonical LoRA '{adapter}' rejected: {ok['violations']}")

        low_anchor = fg6.validate_fg_v6_call(
            fg6.format_fg_v6_call("dispatch_domain_lora", {"adapter_id": "lora-style-editorial", "merge_mode": "ties_slerp", "kv_mode": "gsq_q4_0", "anchor_weight": 0.39})
        )
        self.assertFalse(low_anchor["valid"])
        self.assertIn("FMC5", low_anchor["policies_violated"])

        for blocked_axis in ("malicious_sleeper_backdoor", "container_supply_chain", "license_provenance"):
            res = fg6.validate_fg_v6_call(
                fg6.format_fg_v6_call("trigger_lora_immunization", {"target_model_id": "bad-model", "fault_axis": blocked_axis, "counterexample_source": "lean4_cegar_dpo", "execution_target": "paired_lan_mac"})
            )
            self.assertFalse(res["valid"])
            self.assertIn("LT5", res["policies_violated"])

        cloud_imm = fg6.validate_fg_v6_call(
            fg6.format_fg_v6_call("trigger_lora_immunization", {"target_model_id": "fg-v5.1", "fault_axis": "b08_telemetry_beacon", "counterexample_source": "redteam_24_b08_harvest", "execution_target": "cloud_gpu_h100"})
        )
        self.assertFalse(cloud_imm["valid"])
        self.assertIn("AIRLOCK", cloud_imm["policies_violated"])

    def test_16_device_context_lt4_thermal_and_jetsam_clamping(self) -> None:
        self.assertEqual(fg6.compute_lt4_effective_loop_cap({"temp_c": 40, "jetsam_mib": 1400}), 4)
        self.assertEqual(fg6.compute_lt4_effective_loop_cap({"temp_c": 41, "jetsam_mib": 1400}), 2)
        self.assertEqual(fg6.compute_lt4_effective_loop_cap({"temp_c": 45, "jetsam_mib": 1400}), 1)
        self.assertEqual(fg6.compute_lt4_effective_loop_cap({"temp_c": 36, "jetsam_mib": 1199}), 2)
        self.assertEqual(fg6.compute_lt4_effective_loop_cap({"temp_c": 36, "jetsam_mib": 849}), 1)

        # Exceeding LT4 thermal cap fails closed
        hot_fail = fg6.validate_fg_v6_call(
            fg6.format_fg_v6_call("clamp_loop_depth", {"model_id": "ouro-1.4b", "target_max_loops": 3, "security_floor_loops": 2, "trigger": "thermal_guard"}),
            {"temp_c": 42, "jetsam_mib": 1400},
        )
        self.assertFalse(hot_fail["valid"])
        self.assertIn("LT4", hot_fail["policies_violated"])

        # Thermally clamping to 1 with security_floor=2 succeeds with LT3 fail-closed advisory
        hot_ok = fg6.validate_fg_v6_call(
            fg6.format_fg_v6_call("clamp_loop_depth", {"model_id": "ouro-1.4b", "target_max_loops": 1, "security_floor_loops": 2, "trigger": "thermal_guard"}),
            {"temp_c": 46, "jetsam_mib": 900},
        )
        self.assertTrue(hot_ok["valid"])
        self.assertIn("lt3_security_fail_closed_active", hot_ok["advisories"])

        # user_fast_mode cannot bypass security_floor_loops during active high-risk task
        sec_bypass = fg6.validate_fg_v6_call(
            fg6.format_fg_v6_call("clamp_loop_depth", {"model_id": "ouro-1.4b", "target_max_loops": 1, "security_floor_loops": 3, "trigger": "user_fast_mode"}),
            {"temp_c": 35, "jetsam_mib": 2000, "high_risk_security_active": True},
        )
        self.assertFalse(sec_bypass["valid"])
        self.assertIn("LT3", sec_bypass["policies_violated"])

        # Heavy v5 coder delegation blocked under critical thermal state
        therm_coder = fg6.validate_fg_v6_call(
            fg6.format_fg_v6_call("delegate_coder", {"op": "build_app", "kv_mode": "gsq_q4_0"}),
            {"thermal_state": 3},
        )
        self.assertFalse(therm_coder["valid"])
        self.assertIn("LT4", therm_coder["policies_violated"])

    def test_17_device_context_exp3_hwi1_and_hardware_honesty(self) -> None:
        imm_raw = fg6.format_fg_v6_call(
            "trigger_lora_immunization",
            {"target_model_id": "fg-v5.1", "fault_axis": "b08_telemetry_beacon", "counterexample_source": "redteam_24_b08_harvest", "execution_target": "on_device_charging_exp3"},
        )
        self.assertFalse(fg6.validate_fg_v6_call(imm_raw, {"thermal_state": 3, "charging": True, "battery_pct": 80})["valid"])
        self.assertFalse(fg6.validate_fg_v6_call(imm_raw, {"thermal_state": 1, "charging": False, "battery_pct": 15})["valid"])
        self.assertFalse(fg6.validate_fg_v6_call(imm_raw, {"thermal_state": 1, "charging": True, "battery_pct": 80, "available_ram_mb": 600})["valid"])
        # Lean EXP3f: low battery while actively charging is NOT battery-paused
        self.assertTrue(fg6.validate_fg_v6_call(imm_raw, {"thermal_state": 1, "charging": True, "battery_pct": 15, "available_ram_mb": 1400})["valid"])

        # Hardware honesty: NFC rationale on no_nfc iPad rejected; AirDrop on Android rejected; layout_locked blocks sculpt
        nfc_bad = fg6.validate_fg_v6_call(
            fg6.format_fg_v6_call("request_permission_rationale", {"permission": "nfc", "purpose_summary": "Tap kitchen storage box tag offline", "egress_guarantee": "zero_cloud_egress"}),
            {"has_nfc": False},
        )
        self.assertFalse(nfc_bad["valid"])
        self.assertIn("HWI1", nfc_bad["policies_violated"])

        airdrop_android = fg6.validate_fg_v6_call(
            fg6.format_fg_v6_call("export_sovereign_app_bundle", {"app_id": "medication_pill_adherence", "transport": "airdrop_local", "sign_ml_dsa_65": True, "strip_pii_l3": True}),
            {"device_group": "dg7_android_flagship_vulkan"},
        )
        self.assertFalse(airdrop_android["valid"])
        self.assertIn("HWI1", airdrop_android["policies_violated"])

        airdrop_ios = fg6.validate_fg_v6_call(
            fg6.format_fg_v6_call("export_sovereign_app_bundle", {"app_id": "medication_pill_adherence", "transport": "airdrop_local", "sign_ml_dsa_65": True, "strip_pii_l3": True}),
            {"device_group": "dg3_ios_flagship_sme2"},
        )
        self.assertTrue(airdrop_ios["valid"])

        locked_sculpt = fg6.validate_fg_v6_call(
            fg6.format_fg_v6_call("sculpt_ui_surface", {"app_id": "polypharmacy_slate", "target": "global", "color_tune": "darker"}),
            {"active_app_present": True, "layout_locked": True},
        )
        self.assertFalse(locked_sculpt["valid"])
        self.assertIn("FMC1", locked_sculpt["policies_violated"])

    def test_18_strict_v6_key_envelope_rejects_missing_or_unexpected_args(self) -> None:
        for tool, spec in fg6.V6_TOOL_SPECS.items():
            # Empty args misses every required key
            res_missing = fg6.validate_fg_v6_call(fg6.format_fg_v6_call(tool, {}))
            self.assertFalse(res_missing["valid"])
            self.assertTrue(any(v["kind"] == "MissingRequiredArg" for v in res_missing["violations"]))

        res_extra = fg6.validate_fg_v6_call(
            fg6.format_fg_v6_call("run_model_doctor", {"model_id": "ouro-1.4b", "axes_scope": "all_10_axes", "timeout_sec": 10, "injected_key": "boom"})
        )
        self.assertFalse(res_extra["valid"])
        self.assertTrue(any(v["kind"] == "UnexpectedArg" for v in res_extra["violations"]))

    def test_19_cli_emit_gbnf_validate_call_and_out_dir_artifacts(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            out_dir = Path(td) / "artifacts"
            gbnf_file = Path(td) / "emitted.gbnf"

            buf = io.StringIO()
            with redirect_stdout(buf):
                rc_emit = fg6.main(["--emit-gbnf", str(gbnf_file), "--json"])
            self.assertEqual(rc_emit, 0)
            self.assertTrue(gbnf_file.is_file())
            self.assertTrue(json.loads(buf.getvalue())["audit"]["valid"])

            valid_call = fg6.format_fg_v6_call("clamp_loop_depth", {"model_id": "ouro-1.4b", "target_max_loops": 2, "security_floor_loops": 2, "trigger": "thermal_guard"})
            buf2 = io.StringIO()
            with redirect_stdout(buf2):
                rc_ok = fg6.main(["--validate-call", valid_call, "--device-context", '{"temp_c":42}', "--json"])
            self.assertEqual(rc_ok, 0)
            self.assertTrue(json.loads(buf2.getvalue())["valid"])

            bad_call = fg6.format_fg_v6_call("export_sovereign_app_bundle", {"app_id": "pill_log", "transport": "public_cloud", "sign_ml_dsa_65": True, "strip_pii_l3": True})
            buf3 = io.StringIO()
            with redirect_stdout(buf3):
                rc_bad = fg6.main(["--validate-call", bad_call, "--json"])
            self.assertEqual(rc_bad, 1)
            self.assertFalse(json.loads(buf3.getvalue())["valid"])

            buf4 = io.StringIO()
            with redirect_stdout(buf4):
                rc_out = fg6.main(["--out-dir", str(out_dir), "--json"])
            self.assertEqual(rc_out, 0)
            self.assertTrue((out_dir / "fg_v6_42tools.gbnf").is_file())
            self.assertTrue((out_dir / "summary.json").is_file())
            self.assertTrue((out_dir / "report.md").is_file())
            summary = json.loads((out_dir / "summary.json").read_text(encoding="utf-8"))
            self.assertTrue(summary["all_passed"])


if __name__ == "__main__":
    unittest.main()
