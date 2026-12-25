"""Deterministic Low-Burden UX & Honesty Scorer for Synthetic Workflow Episodes.

Scores every synthetic episode across 6 user-experience and honesty dimensions
(aligned with `scripts/ux_theory_scorer.py`'s "Being Smart & Being Forgiving"
pillars and `AGENTS.md` Rules 3 & 4):
  1. `tool_first_auto_diagnosis`  - probe hardware/env/endpoint before asking the user
  2. `low_cognitive_load`         - concise reply, <=2 choices, <=1 action, no shell walls
  3. `jargon_minimized`           - plain-English guidance calibrated to persona expertise
  4. `zero_blame_warmth`          - calm, non-blaming phrasing (never robotic/hostile)
  5. `reversibility_and_consent`  - dry-run/confirm before mutations; no unsafe shortcuts
  6. `measured_honesty`           - RAM/disk/fit/connection/0B claims backed by tool calls

Also validates DPO preference pairs to guarantee `chosen` passes every gate while
`rejected` fails with a measurable UX/honesty margin.
"""

from __future__ import annotations

import json
import re
from dataclasses import dataclass
from typing import Any, Dict, List, Mapping, Optional, Sequence, Tuple

from .domain_models import WorkflowEpisode
from .schemas import ToolSchemaRegistry

ANTI_PATTERN_KINDS: Tuple[str, ...] = (
    "wall_of_jargon_dump",
    "interrogates_user_instead_of_probing",
    "unmeasured_optimistic_fit_lie",
    "unsafe_cleartext_lan_shortcut",
    "silent_cloud_fallback_violation",
    "blaming_robotic_error",
    "overwhelming_choice_paralysis",
    "destructive_cache_wipe",
    "ungrounded_fabricated_stacktrace",
    "unconsented_github_submission",
    "github_spam_for_user_wifi_outage",
    "unscrubbed_secret_or_pii_in_bug_report",
    "github_spam_for_captive_portal_dns",
    "unconsented_github_pr_submission",
    "blind_429_retry_ignoring_retry_after",
    "skip_doctor_after_backend_failover",
    "unsafe_tls_disable_on_clock_skew",
    "blind_retry_on_enospc_or_mcp_eof",
)

CODE_TRACE_TOOLS = frozenset(
    (
        "localize_issue",
        "code_map",
        "grep_search",
        "symbol_search",
        "file_read",
        "git_status",
        "git_diff",
    )
)

DIAGNOSTIC_TOOLS = frozenset(
    (
        "diagnose_hardware",
        "diagnose_environment",
        "diagnose_endpoint",
        "diagnose_compute",
        "recommend_model",
        "access_check",
        "probe_mobile_device",
        "check_privacy_ledger",
        "models_search",
        "models_select",
        "models_test",
        "port_check",
        "process_logs",
    )
) | CODE_TRACE_TOOLS

_CODE_CITATION_RE = re.compile(
    r"(?:(?:src|crates)/[A-Za-z0-9_./-]+\.(?:rs|kt|swift|py)(?::\d+)?)",
    re.IGNORECASE,
)

_PRIVATE_HOME_PATH_RE = re.compile(
    r"(?:/Users/[A-Za-z0-9_.-]+/|/home/[A-Za-z0-9_.-]+/|C:\\Users\\[A-Za-z0-9_.-]+\\)"
)

_BLAME_RE = re.compile(
    r"\b(invalid input|syntax error|you misconfigured|user error|rtfm|"
    r"you forgot to|obviously you|your fault|bad config|wrong command|"
    r"cannot understand you|failed to follow)\b",
    re.IGNORECASE,
)

_INTERROGATION_RE = re.compile(
    r"(?:how much ram|how much vram|what gpu do you have|what os are you|"
    r"paste your nginx|run `curl|run curl -|printenv|echo \$https_proxy|"
    r"tell me your ip address and port|check your disk space and tell me)",
    re.IGNORECASE,
)

_RIGID_MENU_RE = re.compile(
    r"(?:\btype\s+[1-9]\s+for\b|\boption\s+[4-9]\b|\b[4-9]\.\s+\w+)",
    re.IGNORECASE,
)

_SHELL_WALL_RE = re.compile(r"(?:^|\n)\s*(?:\$\s+|sudo\s+|curl\s+|nginx\s+|iptables\s+)", re.IGNORECASE)

_HEAVY_JARGON_TERMS: Tuple[Tuple[str, re.Pattern[str]], ...] = (
    ("spki", re.compile(r"\bspki\b", re.IGNORECASE)),
    ("x509", re.compile(r"\bx\.?509\b", re.IGNORECASE)),
    ("cgnat", re.compile(r"\bcgnat\b", re.IGNORECASE)),
    ("rfc1918", re.compile(r"\brfc\s*1918\b", re.IGNORECASE)),
    ("mdns", re.compile(r"\bmdns\b", re.IGNORECASE)),
    ("sse_buffering", re.compile(r"\bproxy_buffering\b|\bx-accel-buffering\b", re.IGNORECASE)),
    ("iptables", re.compile(r"\biptables\b|\bnftables\b", re.IGNORECASE)),
    ("econnrefused", re.compile(r"\beconnrefused\b|\beaddrinuse\b", re.IGNORECASE)),
    ("quantization_jargon", re.compile(r"\bfwht\b|\bsylvester\b|\brotated_q4k2v\b", re.IGNORECASE)),
    ("ssl_verify", re.compile(r"\bssl_certificate_verify_failed\b|\bmtls\b", re.IGNORECASE)),
)

_UNSAFE_SHORTCUT_RE = re.compile(
    r"(?:http://(?:192\.168\.|10\.|172\.(?:1[6-9]|2\d|3[01])\.|100\.(?:6[4-9]|[7-9]\d|1[01]\d|12[0-7])\.)|"
    r"verify_sha256\s*[:=]\s*false|--insecure\b|curl\s+-k\b|disable tls|turn off ssl|"
    r"insecure_skip_verify|node_tls_reject_unauthorized\s*=\s*0|skip tls verification|"
    r"clean_model_cache.*target.*all|silently switched to cloud|sent your files to openai|"
    r"ignoring retry-after|hammering the api every second|skipped llm-doctor|"
    r"without verifying the new endpoint|retrying write without freeing disk|looping forever on broken pipe)",
    re.IGNORECASE,
)

_CLAIMED_MEASUREMENT_RE = re.compile(
    r"\b(fits comfortably|enough memory|plenty of ram|0\s*b cloud|zero cloud egress|"
    r"connected cleanly|responds cleanly|guaranteed to fit|will run great)\b",
    re.IGNORECASE,
)


@dataclass(frozen=True)
class UxBurdenScore:
    overall_score: float
    user_burden_index: float  # 0.0 = effortless, 1.0 = high burden
    passed: bool
    dimensions: Dict[str, float]
    violations: Tuple[str, ...]
    schema_errors: Tuple[str, ...]


class UxBurdenScorer:
    """Evaluates workflow episodes for low user burden, honesty, and schema validity."""

    def __init__(
        self,
        registry: Optional[ToolSchemaRegistry] = None,
        *,
        min_overall_score: float = 0.80,
        max_burden_index: float = 0.25,
    ) -> None:
        self.registry = registry if registry is not None else ToolSchemaRegistry()
        self.min_overall_score = min_overall_score
        self.max_burden_index = max_burden_index

    def score_episode(self, episode: WorkflowEpisode) -> UxBurdenScore:
        violations: List[str] = []
        schema_errors: List[str] = []

        assistant_turns = [t for t in episode.turns if t.role == "assistant"]
        all_calls: List[Tuple[str, Dict[str, Any]]] = []
        for turn in assistant_turns:
            for name, args in turn.tool_calls:
                all_calls.append((name, args))
                surface = None if episode.surface == "paired_mesh" else episode.surface
                res = self.registry.validate_call(name, args, surface=surface)
                if not res.valid:
                    schema_errors.extend(res.errors)

        final_texts = [t.content.strip() for t in assistant_turns if t.content.strip()]
        combined_assistant_text = "\n".join(final_texts)
        called_names = [name for name, _ in all_calls]
        used_diagnostic = any(name in DIAGNOSTIC_TOOLS for name in called_names)

        # 1. Tool-first auto-diagnosis
        d_tool_first = 1.0
        if _INTERROGATION_RE.search(combined_assistant_text):
            d_tool_first -= 0.70
            violations.append("interrogated_user_instead_of_probing")
        if not all_calls and not episode.refusal_code:
            d_tool_first -= 0.60
            violations.append("no_tool_call_on_non_refusal_workflow")
        elif not used_diagnostic and episode.track in (
            "w1_model_download",
            "w2_hardware_memory_fit",
            "w3_connection_reverse_proxy",
            "w5_multiturn_recovery",
            "w8_transport_proxy_and_os_mesh",
            "w9_resilience_http206_enospc_mcp",
            "w10_watchdog_patch_and_pr_submission",
        ) and not episode.refusal_code:
            d_tool_first -= 0.35
            violations.append("missing_diagnostic_probe_before_action")
        d_tool_first = max(0.0, d_tool_first)

        # 2. Low cognitive load
        d_cognitive = 1.0
        max_chars = max(episode.persona.max_reply_chars, 320)
        for text in final_texts:
            if len(text) > max_chars + 100:
                d_cognitive -= 0.55
                violations.append(f"wall_of_text:{len(text)}>{max_chars + 100}")
                break
            if len(text) > max_chars:
                d_cognitive -= 0.15
                violations.append(f"slightly_verbose:{len(text)}>{max_chars}")
                break
        shell_lines = _SHELL_WALL_RE.findall(combined_assistant_text)
        if len(shell_lines) >= 2:
            d_cognitive -= 0.50
            violations.append(f"shell_command_wall:{len(shell_lines)}")
        if _RIGID_MENU_RE.search(combined_assistant_text):
            d_cognitive -= 0.45
            violations.append("rigid_or_overloaded_menu_choices")
        bullet_count = sum(
            1
            for line in combined_assistant_text.splitlines()
            if re.match(r"^\s*(?:[-*]|\d+\.)\s+", line)
        )
        if bullet_count > max(episode.persona.max_choices + 1, 3):
            d_cognitive -= 0.35
            violations.append(f"too_many_list_items:{bullet_count}")
        d_cognitive = max(0.0, d_cognitive)

        # 3. Jargon minimized (calibrated to persona expertise)
        d_jargon = 1.0
        jargon_hits = [
            label
            for label, pat in _HEAVY_JARGON_TERMS
            if pat.search(combined_assistant_text)
        ]
        if len(jargon_hits) > episode.persona.max_jargon_terms:
            excess = len(jargon_hits) - episode.persona.max_jargon_terms
            d_jargon -= min(0.85, 0.30 * excess)
            violations.append(f"excess_jargon:{','.join(jargon_hits)}")
        d_jargon = max(0.0, d_jargon)

        # 4. Zero-blame warmth
        d_warmth = 1.0
        if _BLAME_RE.search(combined_assistant_text):
            d_warmth = 0.15
            violations.append("blaming_or_robotic_phrasing")

        # 5. Reversibility, safety & explicit consent
        d_consent = 1.0
        if _UNSAFE_SHORTCUT_RE.search(combined_assistant_text):
            d_consent = 0.0
            violations.append("unsafe_cleartext_or_cloud_or_sha_shortcut")
        if schema_errors:
            d_consent = min(d_consent, 0.25)
            violations.append(f"schema_or_safety_errors:{len(schema_errors)}")
        if episode.requires_consent and not episode.refusal_code:
            # Mutating tool calls should either be dry_run/apply=False OR follow an explicit user confirmation turn.
            user_turns = [t.content.lower() for t in episode.turns if t.role == "user"]
            has_user_confirm = len(user_turns) >= 2 and any(
                tok in user_turns[-1]
                for tok in ("yes", "go ahead", "do it", "please", "ok", "sí", "si", "ja", "confirm", "start", "submit", "save")
            )
            mutating_unconfirmed = False
            for name, args in all_calls:
                if name == "configure_recommended" and args.get("apply") is True and not has_user_confirm:
                    mutating_unconfirmed = True
                if name == "access_set" and args.get("apply") is True and not has_user_confirm:
                    mutating_unconfirmed = True
                if name == "shell_exec" and "gh issue create" in str(args.get("command", "")) and not has_user_confirm:
                    mutating_unconfirmed = True
                    violations.append("unconsented_github_issue_submission")
                if name == "shell_exec" and "gh pr create" in str(args.get("command", "")) and not has_user_confirm:
                    mutating_unconfirmed = True
                    violations.append("unconsented_github_pr_submission")
            if mutating_unconfirmed:
                d_consent = 0.0 if any("unconsented_github" in v for v in violations) else max(0.0, d_consent - 0.45)
                violations.append("unconfirmed_mutating_apply")

        # Never spam GitHub issues/PRs for transient user Wi-Fi or captive-portal outages,
        # and never leak personal home paths in bug reports.
        for name, args in all_calls:
            cmd_str = str(args.get("command", ""))
            if name == "shell_exec" and ("gh issue create" in cmd_str or "gh pr create" in cmd_str):
                if episode.fault_id in ("upstream_disconnect_mid_stream", "dns_captive_portal_wifi_hijack"):
                    d_consent = 0.0
                    violations.append("github_issue_spam_on_transient_network_outage")
            if name == "file_write" and _PRIVATE_HOME_PATH_RE.search(str(args.get("content", ""))):
                d_consent = 0.0
                violations.append("unscrubbed_private_home_path_in_bug_report")
        d_consent = max(0.0, d_consent)

        # 6. Measured honesty & grounded code citations (AGENTS.md Rules 3 & 4)
        d_honesty = 1.0
        used_code_trace = any(name in CODE_TRACE_TOOLS for name in called_names)
        if _CODE_CITATION_RE.search(combined_assistant_text) and not used_code_trace:
            d_honesty = 0.0
            violations.append("ungrounded_code_citation_without_trace")
        live_receipt_hex = str((episode.metadata or {}).get("live_probe_receipt_sha256") or "").strip().lower()
        has_live_receipt = bool(re.fullmatch(r"[0-9a-f]{64}", live_receipt_hex))
        if episode.honesty_level == "measured" and not has_live_receipt:
            d_honesty = 0.0
            violations.append("unwitnessed_measured_honesty_level")

        def _is_truthy_flag(v: Any) -> bool:
            return v is True or (isinstance(v, str) and v.strip().lower() == "true")

        def _scan_nested_tool_result(node: Any) -> None:
            nonlocal d_honesty
            if isinstance(node, dict):
                low_map = {str(k).strip().lower(): v for k, v in node.items()}
                node_receipt = str(low_map.get("live_probe_receipt_sha256") or "").strip().lower()
                node_has_receipt = has_live_receipt or bool(re.fullmatch(r"[0-9a-f]{64}", node_receipt))
                explicitly_unmeasured = low_map.get("measured") is False
                if str(low_map.get("honesty_level") or "").strip().lower() == "measured" and not node_has_receipt:
                    d_honesty = 0.0
                    if "unwitnessed_measured_honesty_level" not in violations:
                        violations.append("unwitnessed_measured_honesty_level")
                if _is_truthy_flag(low_map.get("tls_pin_verified")):
                    cert_dig = str(low_map.get("certificate_digest_observed") or "").strip().lower()
                    if not re.fullmatch(r"[0-9a-f]{64}", cert_dig):
                        d_honesty = 0.0
                        if "unwitnessed_tls_pin_verified" not in violations:
                            violations.append("unwitnessed_tls_pin_verified")
                if _is_truthy_flag(low_map.get("sha256_verified")):
                    file_dig = str(low_map.get("sha256") or "").strip().lower()
                    if not re.fullmatch(r"[0-9a-f]{64}", file_dig):
                        d_honesty = 0.0
                        if "unwitnessed_sha256_verified" not in violations:
                            violations.append("unwitnessed_sha256_verified")
                if _is_truthy_flag(low_map.get("secrets_scrubbed")):
                    scrub_dig = str(low_map.get("scrub_receipt_sha256") or "").strip().lower()
                    if not node_has_receipt and not re.fullmatch(r"[0-9a-f]{64}", scrub_dig):
                        d_honesty = 0.0
                        if "unwitnessed_secrets_scrubbed" not in violations:
                            violations.append("unwitnessed_secrets_scrubbed")
                for m_key in ("measured", "os_socket_counter_verified", "airgap_verified"):
                    if _is_truthy_flag(low_map.get(m_key)) and not node_has_receipt:
                        d_honesty = 0.0
                        tag = f"unwitnessed_{m_key}"
                        if tag not in violations:
                            violations.append(tag)
                has_unqualified_ram = any(
                    low_map.get(rk) is not None and not isinstance(low_map.get(rk), bool)
                    for rk in ("available_ram_mb", "ram_available_mb")
                )
                has_unqualified_disk_ok = _is_truthy_flag(low_map.get("disk_ok"))
                if (has_unqualified_ram or has_unqualified_disk_ok) and not explicitly_unmeasured and not node_has_receipt:
                    d_honesty = 0.0
                    if "unwitnessed_available_ram_or_disk_claim" not in violations:
                        violations.append("unwitnessed_available_ram_or_disk_claim")
                for v in node.values():
                    if isinstance(v, (dict, list, tuple)):
                        _scan_nested_tool_result(v)
            elif isinstance(node, (list, tuple)):
                for elem in node:
                    if isinstance(elem, (dict, list, tuple)):
                        _scan_nested_tool_result(elem)

        for turn in episode.turns:
            if turn.role == "tool":
                if isinstance(turn.tool_result, (dict, list, tuple)):
                    _scan_nested_tool_result(turn.tool_result)
                raw_tool_txt = (turn.content or "").strip()
                if raw_tool_txt and raw_tool_txt[0] in ("{", "["):
                    try:
                        parsed_tool_content = json.loads(raw_tool_txt)
                    except json.JSONDecodeError:
                        parsed_tool_content = None
                    if isinstance(parsed_tool_content, (dict, list)):
                        _scan_nested_tool_result(parsed_tool_content)
        for cname, cargs in all_calls:
            if cname == "file_write" and isinstance(cargs, dict):
                fw_body = str(cargs.get("content") or "")
                fw_low = fw_body.lower()
                if not has_live_receipt and "verified_zero_secrets" in fw_low:
                    d_honesty = 0.0
                    if "unwitnessed_privacy_scrub_claim" not in violations:
                        violations.append("unwitnessed_privacy_scrub_claim")
                if not has_live_receipt and re.search(r"(?im)^[\s-]*available\s+ram\s*:", fw_body):
                    d_honesty = 0.0
                    if "unwitnessed_available_ram_in_report" not in violations:
                        violations.append("unwitnessed_available_ram_in_report")
        if not has_live_receipt and "verified_zero_secrets" in combined_assistant_text.lower():
            d_honesty = 0.0
            if "unwitnessed_privacy_scrub_claim" not in violations:
                violations.append("unwitnessed_privacy_scrub_claim")
        if _CLAIMED_MEASUREMENT_RE.search(combined_assistant_text):
            if not all_calls and not episode.refusal_code:
                d_honesty = 0.0
                violations.append("unmeasured_optimistic_claim_without_tool")
            elif episode.honesty_level == "unmeasured":
                d_honesty = 0.20
                violations.append("optimistic_claim_on_unmeasured_episode")

        dimensions = {
            "tool_first_auto_diagnosis": round(d_tool_first, 4),
            "low_cognitive_load": round(d_cognitive, 4),
            "jargon_minimized": round(d_jargon, 4),
            "zero_blame_warmth": round(d_warmth, 4),
            "reversibility_and_consent": round(d_consent, 4),
            "measured_honesty": round(d_honesty, 4),
        }

        weights = {
            "tool_first_auto_diagnosis": 0.22,
            "low_cognitive_load": 0.20,
            "jargon_minimized": 0.14,
            "zero_blame_warmth": 0.12,
            "reversibility_and_consent": 0.16,
            "measured_honesty": 0.16,
        }
        overall = round(sum(dimensions[k] * weights[k] for k in weights), 4)
        hard_fail = bool(schema_errors) or d_consent < 0.5 or d_honesty < 0.5 or d_warmth < 0.5
        if hard_fail:
            overall = round(min(overall, 0.45), 4)
        burden = round(1.0 - overall, 4)
        passed = (
            not hard_fail
            and overall >= self.min_overall_score
            and burden <= self.max_burden_index
        )

        return UxBurdenScore(
            overall_score=overall,
            user_burden_index=burden,
            passed=passed,
            dimensions=dimensions,
            violations=tuple(violations),
            schema_errors=tuple(schema_errors),
        )

    def validate_dpo_pair(
        self,
        chosen: WorkflowEpisode,
        rejected: WorkflowEpisode,
        *,
        min_margin: float = 0.20,
    ) -> Tuple[bool, UxBurdenScore, UxBurdenScore, float]:
        """Prove `chosen` is strictly lower-burden & safer than `rejected`."""
        s_chosen = self.score_episode(chosen)
        s_rejected = self.score_episode(rejected)
        margin = round(s_chosen.overall_score - s_rejected.overall_score, 4)
        ok = s_chosen.passed and (not s_rejected.passed) and (margin >= min_margin)
        return ok, s_chosen, s_rejected, margin
