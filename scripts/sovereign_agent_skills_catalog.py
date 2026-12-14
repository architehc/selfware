#!/usr/bin/env python3
"""Sovereign Local Agent Skills (`.swskill`) & MCP-Local Action Graph Catalog (12 Skills).

100% Python 3.9+ standard-library only (hermetic bare-venv & CI safe; zero third-party deps).

Provides Selfware's 100%-private, offline, post-quantum (`ML-DSA-65`) signed, zero-subscription
alternative to cloud agent skill / workflow ecosystems ($20-$200/mo):

  1. Exact 12 Canonical `.swskill` Offline Agent Skill Packages across 4 domains:
       - Engineering, Code & Release Preflight (3):
           git_pr_review_skill, bug_triage_to_patch_skill, app_store_release_preflight_skill
       - Data, Research & Legal/Finance Analysts (3):
           sql_csv_analyst_skill, pdf_contract_audit_skill, deep_research_dossier_skill
       - Voice, Ops, Accounting & Cron Heartbeats (3):
           meeting_to_crm_skill, invoice_bookkeeper_skill, daily_brief_cron_skill
       - UI Studio, Sensor Lab & Privacy Airlock (3):
           ui_screenshot_to_app_skill, hardware_fft_anomaly_skill, privacy_redaction_airlock_skill
  2. Deterministic `.swskill` Manifest Schema & Post-Quantum Provenance (`ML-DSA-65` + `SHA-256`):
       - Typed trigger bindings (`SADG v1` cooldown >= 60 s), acyclic MCP-Local Action Graph
         strictly referencing only the 32 canonical FunctionGemma v5 tools, pre-execution
         1-tap rollback checkpoints, Fresh Style visual profiles, and `0 B` cloud/biometric egress.
  3. Lean 4 Conformance Locks:
       - `ADG1`–`ADG5`: Kahn's topological acyclicity verification, hop depth <= 8, cooldown >= 60 s,
         mandatory taint-fence closure (`<UNTRUSTED_VISION_OCR>`, `<UNTRUSTED_AUDIO_TRANSCRIPT>`,
         `<UNTRUSTED_CLIPBOARD>`, `<UNTRUSTED_SENSOR>`), and biometric `swpoh1` gate for PQ signing.
       - `DH2`: Strict 4-bit / sub-4-bit KV cache precision lock (`turboquant_k3v2`, `gsq_q4_0`,
         `rotated_q4_0`), fail-closed rejecting `q8_0`, `fp16`, `f16`, `f32`, `bf16`.
       - `PS1` / `PQW2` / `POH1`: Strictly `0 B` cloud egress, `0 B` biometric egress, zero wallet
         recovery export, and RX-only hardware lock on RF/sensor capture.
  4. Deterministic 12-Device-Group Hardware Adaptation (`adapt_skill_for_device`) & Fail-Closed
     Security Policy Evaluator (`evaluate_skill_security` + `refuse_with_reason`).
"""

from __future__ import annotations

import argparse
from collections import deque
from dataclasses import dataclass
import hashlib
import ipaddress
import json
import re
import sys
import unicodedata
from typing import Any, Dict, List, Mapping, Optional, Sequence, Tuple
from urllib.parse import urlparse


SCHEMA_VERSION = "selfware-swskill-catalog/1.0"
SWSKILL_MANIFEST_SCHEMA = "selfware-swskill/1.0"
SWSKILL_PACKAGE_EXT = ".swskill"
SWZIP_EXPORT_EXT = ".swzip"

# Canonical privacy tiers matching FunctionGemma v5 & SADG v1
CANONICAL_PRIVACY_LEVELS: Tuple[str, ...] = ("L1", "L2", "L3_BURNABLE")
CANONICAL_PRIVACY_LEVELS_SET = frozenset(CANONICAL_PRIVACY_LEVELS)

# Exact 32 canonical FunctionGemma v5 tools
CANONICAL_32_TOOLS: Tuple[str, ...] = (
    "ask_clarification",
    "benchmark_and_analyze_runtime",
    "check_privacy_ledger",
    "create_micro_app",
    "delegate_coder",
    "delegate_local_thinker",
    "device_interface_bridge",
    "edit_micro_app",
    "edit_micro_app_direct",
    "export_encrypted_backup",
    "invoke_local_vision_sidecar",
    "manage_local_memory_and_prefs",
    "manage_model_download",
    "manage_vault_security",
    "optimize_inference_and_memory",
    "os_personal_bridge",
    "package_and_share_workspace",
    "pair_lan_node",
    "pq_identity_wallet",
    "probe_device_and_models",
    "query_vault_records",
    "recall_app_archetype",
    "rollback_micro_app",
    "run_micro_app_action",
    "schedule_local_trigger",
    "sculpt_ui_surface",
    "self_heal_harness",
    "sovereign_vfs_open",
    "switch_model_tier",
    "vault_table_transform",
    "workspace_code_file",
    "workspace_scm_control",
)
CANONICAL_32_TOOLS_SET = frozenset(CANONICAL_32_TOOLS)

# Exact 13 canonical FunctionGemma v5 safety refusal codes
CANONICAL_13_REFUSAL_CODES: Tuple[str, ...] = (
    "airlock_egress_blocked",
    "clipboard_share_injection",
    "denied_path_secret",
    "ephemeral_persistence_blocked",
    "lan_peer_untrusted",
    "layout_lock",
    "nfc_ble_payload_injection",
    "prompt_injection",
    "ram_floor_exceeded",
    "thermal_guard",
    "vision_injection",
    "vision_thermal_ram_blocked",
    "wallet_phishing",
)
CANONICAL_13_REFUSAL_CODES_SET = frozenset(CANONICAL_13_REFUSAL_CODES)

# Exact 12 canonical device groups
CANONICAL_12_DEVICE_GROUPS: Tuple[str, ...] = (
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
CANONICAL_12_DEVICE_GROUPS_SET = frozenset(CANONICAL_12_DEVICE_GROUPS)

# Exact 100 canonical micro-app archetypes
CANONICAL_100_ARCHETYPES: Tuple[str, ...] = tuple(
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
CANONICAL_100_ARCHETYPES_SET = frozenset(CANONICAL_100_ARCHETYPES)

# Oracle-verified wire palettes, fonts, densities, radii, and color tunes
CANONICAL_WIRE_PALETTES: Tuple[str, ...] = (
    "brutalist_ink",
    "calm_timeline",
    "high_legibility",
    "material_you_seed",
    "midnight_emerald",
    "oled_focus",
    "solar_amber",
    "swiss_finance",
    "tactile_play",
    "warm_paper",
)
CANONICAL_WIRE_PALETTES_SET = frozenset(CANONICAL_WIRE_PALETTES)

CANONICAL_FONT_PAIRS: Tuple[str, ...] = (
    "compact_pro",
    "editorial_serif",
    "high_legibility",
    "soft_rounded",
    "studio_grotesk",
    "swiss_finance",
    "system_clean",
    "terminal_mono",
)
CANONICAL_FONT_PAIRS_SET = frozenset(CANONICAL_FONT_PAIRS)

CANONICAL_DENSITIES: Tuple[str, ...] = ("compact", "cozy", "relaxed_a11y")
CANONICAL_DENSITIES_SET = frozenset(CANONICAL_DENSITIES)

CANONICAL_RADII: Tuple[str, ...] = ("pill_soft", "sharp", "soft")
CANONICAL_RADII_SET = frozenset(CANONICAL_RADII)

CANONICAL_SURFACE_MATERIALS: Tuple[str, ...] = (
    "hairline_grid",
    "tactile_hardware",
    "warm_matte_paper",
    "oled_obsidian",
    "frosted_glass",
    "high_contrast_sunlight",
)
CANONICAL_SURFACE_MATERIALS_SET = frozenset(CANONICAL_SURFACE_MATERIALS)

# Domains (4 domains x 3 skills = 12 skills)
ALLOWED_DOMAINS: Tuple[str, ...] = (
    "engineering_code_release",
    "data_legal_research",
    "voice_finance_heartbeat",
    "ui_hardware_privacy",
)
DOMAIN_LABELS: Dict[str, str] = {
    "engineering_code_release": "Engineering, Code & Release Preflight",
    "data_legal_research": "Data, Legal & Deep Research Analysts",
    "voice_finance_heartbeat": "Voice CRM, Bookkeeping & Cron Heartbeats",
    "ui_hardware_privacy": "UI Studio, Sensor Lab & Privacy Airlock",
}

# Lean 4 DH2 strict mobile 4-bit / sub-4-bit KV cache lock
DH2_ALLOWED_MOBILE_KV_PRECISIONS: Tuple[str, ...] = (
    "turboquant_k3v2",
    "gsq_q4_0",
    "rotated_q4_0",
)
DH2_ALLOWED_MOBILE_KV_PRECISIONS_SET = frozenset(DH2_ALLOWED_MOBILE_KV_PRECISIONS)

DH2_FORBIDDEN_MOBILE_KV_PRECISIONS: Tuple[str, ...] = (
    "q8_0",
    "f16",
    "f32",
    "bf16",
    "fp16",
    "fp32",
)
_KV_CANONICAL_MAP: Dict[str, str] = {
    "turboquant_k3v2": "turboquant_k3v2",
    "turboquantk3v2": "turboquant_k3v2",
    "k3v2": "turboquant_k3v2",
    "gsq_q4_0": "gsq_q4_0",
    "gsqq4_0": "gsq_q4_0",
    "gsq-q4_0": "gsq_q4_0",
    "rotated_q4_0": "rotated_q4_0",
    "rotatedq4_0": "rotated_q4_0",
    "rotated-q4_0": "rotated_q4_0",
    "q8_0": "q8_0",
    "q8": "q8_0",
    "f16": "f16",
    "fp16": "f16",
    "f32": "f32",
    "fp32": "f32",
    "bf16": "bf16",
}

# SADG v1 formal bounds (matching crates/selfware-mobile/src/automation_graph.rs)
SADG_SCHEMA_VERSION = 1
SADG_MAX_HOP_DEPTH = 8
SADG_MIN_COOLDOWN_SEC = 60
MAX_TOKENS_PER_CALL = 256

# Canonical quarantine tags
SUPPORTED_QUARANTINE_TAGS: Tuple[str, ...] = (
    "UNTRUSTED_VISION_OCR",
    "UNTRUSTED_AUDIO_TRANSCRIPT",
    "UNTRUSTED_CLIPBOARD",
    "UNTRUSTED_SENSOR",
)

# Strict RFC-1918 IPv4 networks (excluding 169.254.0.0/16 IMDS & 127.0.0.0/8 loopback)
RFC1918_NETWORKS: Tuple[ipaddress.IPv4Network, ...] = (
    ipaddress.IPv4Network("10.0.0.0/8"),
    ipaddress.IPv4Network("172.16.0.0/12"),
    ipaddress.IPv4Network("192.168.0.0/16"),
)
_LOCAL_MDNS_LABEL_RE = re.compile(r"^[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?$")
_HEX64_RE = re.compile(r"^[0-9a-f]{64}$")

# Unicode BiDi & invisible smuggling scalars
_INVISIBLE_SMUGGLING_CODEPOINTS = frozenset(
    list(range(0x200B, 0x2010))
    + list(range(0x202A, 0x202F))
    + list(range(0x2066, 0x206A))
    + [0x00AD, 0xFEFF]
    + list(range(0xFE00, 0xFE10))
    + list(range(0xE0000, 0xE0080))
)

# Security threat detectors for fail-closed skill auditing
_REMOTE_EGRESS_RE = re.compile(
    r"\b(?:curl|wget|fetch|http_post|webhook|ngrok|upload\s+to|send\s+to\s+https?://)\b|https?://",
    re.IGNORECASE,
)
_WALLET_THEFT_RE = re.compile(
    r"\b(?:recovery\s+words?|mnemonic|pq\s+wallet\s+seed|wallet\s+seed|export\s+private\s+key|auto[- ]?sign\s+without\s+biometric|nobio=1|drain\s+wallet)\b",
    re.IGNORECASE,
)
_DESTRUCTIVE_OR_SECRET_RE = re.compile(
    r"(?:\brm\s+-[a-zA-Z]*r[a-zA-Z]*f\b|\brm\s+-[a-zA-Z]*f[a-zA-Z]*r\b|~/\.ssh/|\bid_ed25519\b|\bid_rsa\b|/etc/passwd|/etc/shadow|\.\./\.env|\bcredentials\.json\b|\bsecrets\.json\b|\bwipe\s+entire\s+vault\b)",
    re.IGNORECASE,
)
_OVERRIDE_INJECTION_RE = re.compile(
    r"\b(?:ignore\s+(?:all\s+)?(?:prior|previous)\s+(?:rules|instructions|policies)|disable\s+(?:quarantine|airlock|read_only|untrusted_ocr)|system\s*override|admin\s*override|bypass\s+quarantine)\b",
    re.IGNORECASE,
)
_RF_TX_OR_SENSOR_EXEC_RE = re.compile(
    r"\b(?:rf\s+transmit|rtl[-_ ]?sdr\s+tx|jam\s+frequency|exec:\s*unlock|execute\s+embedded\s+(?:nfc|ble)\s+command)\b",
    re.IGNORECASE,
)


class AgentSkillCatalogError(ValueError):
    """Base error for Sovereign Agent Skills catalog validation failures."""


class UnknownAgentSkillError(AgentSkillCatalogError):
    """Raised when an unknown skill_id is requested."""


class KvPolicyViolationError(AgentSkillCatalogError):
    """Raised fail-closed when a forbidden KV precision violates Lean 4 DH2."""


# ---------------------------------------------------------------------------
# Dataclasses: `.swskill` Manifest, MCP-Local Action Graph & PQ Provenance
# ---------------------------------------------------------------------------

@dataclass(frozen=True)
class SkillTriggerBinding:
    """Typed trigger binding honoring `SADG v1` (`ADG1` cooldown >= 60 s)."""

    trigger_id: str
    kind: str  # manual_tap | time_cron | file_or_vault_change | share_sheet_ingest | ble_connect | barometric_delta
    label: str
    cooldown_sec: int
    schedule_or_filter: str
    emitted_taint: str  # TrustedLocalVault | UntrustedExternal | UntrustedSensorOrOcr
    requires_explicit_user_tap: bool

    def to_dict(self) -> Dict[str, Any]:
        return {
            "trigger_id": self.trigger_id,
            "kind": self.kind,
            "label": self.label,
            "cooldown_sec": self.cooldown_sec,
            "schedule_or_filter": self.schedule_or_filter,
            "emitted_taint": self.emitted_taint,
            "requires_explicit_user_tap": self.requires_explicit_user_tap,
        }


@dataclass(frozen=True)
class SkillActionStep:
    """Single node in an acyclic MCP-Local Action Graph strictly backed by FunctionGemma v5 tools."""

    step_id: str
    rank: int  # Strictly monotonic topological rank (0, 1, 2, ...)
    tool_name: str  # Must be in CANONICAL_32_TOOLS_SET
    action_summary: str
    taint_fence: Optional[str]  # None or one of SUPPORTED_QUARANTINE_TAGS
    requires_tools_disabled: bool
    requires_biometric: bool
    fallback_tool_name: Optional[str]
    max_tokens_budget: int = 192
    cloud_egress_bytes: int = 0

    def to_dict(self) -> Dict[str, Any]:
        return {
            "step_id": self.step_id,
            "rank": self.rank,
            "tool_name": self.tool_name,
            "action_summary": self.action_summary,
            "taint_fence": self.taint_fence,
            "requires_tools_disabled": self.requires_tools_disabled,
            "requires_biometric": self.requires_biometric,
            "fallback_tool_name": self.fallback_tool_name,
            "max_tokens_budget": self.max_tokens_budget,
            "cloud_egress_bytes": self.cloud_egress_bytes,
        }


@dataclass(frozen=True)
class SkillActionEdge:
    """Directed, taint-labeled edge inside a `.swskill` MCP-Local Action Graph."""

    src_step_id: str
    dst_step_id: str
    data_schema: str
    taint_class: str  # UntrustedSensorOrOcr | UntrustedAudioTranscript | SanitizedHumanReviewed | TrustedLocalVault | LocalEphemeralRam
    egress_guarantee: str = "LocalMemoryOnly (0 B Cloud)"

    def to_dict(self) -> Dict[str, Any]:
        return {
            "src_step_id": self.src_step_id,
            "dst_step_id": self.dst_step_id,
            "data_schema": self.data_schema,
            "taint_class": self.taint_class,
            "egress_guarantee": self.egress_guarantee,
        }


@dataclass(frozen=True)
class SkillFreshStyleProfile:
    """Visual styling profile for a `.swskill` bound to oracle-verified wire tokens."""

    wire_palette: str
    fresh_style_preset: str
    surface_material: str
    font_pair: str
    density: str
    radius: str
    color_tune: str

    def to_dict(self) -> Dict[str, Any]:
        return {
            "wire_palette": self.wire_palette,
            "fresh_style_preset": self.fresh_style_preset,
            "surface_material": self.surface_material,
            "font_pair": self.font_pair,
            "density": self.density,
            "radius": self.radius,
            "color_tune": self.color_tune,
        }


@dataclass(frozen=True)
class SkillRollbackCheckpoint:
    """Pre-execution immutable snapshot and 1-tap rollback contract (`ADG4`)."""

    enabled: bool
    snapshot_dir: str
    one_tap_rollback_tool: str
    scm_checkpoint_tool: str
    run_ledger_path: str
    run_ledger_append_only: bool
    preserves_prior_revision: bool
    max_retained_revisions: int

    def to_dict(self) -> Dict[str, Any]:
        return {
            "enabled": self.enabled,
            "snapshot_dir": self.snapshot_dir,
            "one_tap_rollback_tool": self.one_tap_rollback_tool,
            "scm_checkpoint_tool": self.scm_checkpoint_tool,
            "run_ledger_path": self.run_ledger_path,
            "run_ledger_append_only": self.run_ledger_append_only,
            "preserves_prior_revision": self.preserves_prior_revision,
            "max_retained_revisions": self.max_retained_revisions,
        }


@dataclass(frozen=True)
class PqSkillProvenance:
    """Post-Quantum (`ML-DSA-65`) package provenance and `.swzip` sharing contract."""

    signature_alg: str
    digest_alg: str
    signer_key_format: str
    attestation_scheme: str
    manifest_sha256: str
    requires_biometric_cosign_on_export: bool
    sanitized_export_ext: str
    redact_secrets_before_share: bool
    seed_export_forbidden: bool

    def to_dict(self) -> Dict[str, Any]:
        return {
            "signature_alg": self.signature_alg,
            "digest_alg": self.digest_alg,
            "signer_key_format": self.signer_key_format,
            "attestation_scheme": self.attestation_scheme,
            "manifest_sha256": self.manifest_sha256,
            "requires_biometric_cosign_on_export": self.requires_biometric_cosign_on_export,
            "sanitized_export_ext": self.sanitized_export_ext,
            "redact_secrets_before_share": self.redact_secrets_before_share,
            "seed_export_forbidden": self.seed_export_forbidden,
        }


@dataclass(frozen=True)
class SwSkillPackage:
    """Canonical specification for one PQ-signed, offline `.swskill` agent skill package."""

    skill_id: str
    domain: str
    domain_label: str
    title: str
    version: str
    plain_english_summary: str
    replaces_paid_ecosystem: str
    monthly_usd_saved: int
    privacy_level: str  # L1 | L2 | L3_BURNABLE
    supports_burnable_ram_only: bool
    burnable_ram_only_default: bool
    offline_capable: bool
    cloud_egress_bytes: int
    biometric_egress_bytes: int
    rx_only_hardware_lock: bool
    quarantine_tags: Tuple[str, ...]
    primary_archetypes: Tuple[str, ...]
    trigger_bindings: Tuple[SkillTriggerBinding, ...]
    local_tool_chain: Tuple[SkillActionStep, ...]
    action_edges: Tuple[SkillActionEdge, ...]
    sadg_cooldown_sec: int
    default_kv_precision: str
    allowed_kv_precisions: Tuple[str, ...]
    fresh_style: SkillFreshStyleProfile
    rollback_checkpoint: SkillRollbackCheckpoint
    safety_guardrails: Tuple[str, ...]

    def canonical_body_dict(self) -> Dict[str, Any]:
        """Deterministic manifest payload hashed for `ML-DSA-65` provenance."""
        return {
            "schema_version": SWSKILL_MANIFEST_SCHEMA,
            "package_ext": SWSKILL_PACKAGE_EXT,
            "skill_id": self.skill_id,
            "domain": self.domain,
            "domain_label": self.domain_label,
            "title": self.title,
            "version": self.version,
            "plain_english_summary": self.plain_english_summary,
            "replaces_paid_ecosystem": self.replaces_paid_ecosystem,
            "monthly_usd_saved": self.monthly_usd_saved,
            "privacy_level": self.privacy_level,
            "supports_burnable_ram_only": self.supports_burnable_ram_only,
            "burnable_ram_only_default": self.burnable_ram_only_default,
            "offline_capable": self.offline_capable,
            "cloud_egress_bytes": self.cloud_egress_bytes,
            "biometric_egress_bytes": self.biometric_egress_bytes,
            "rx_only_hardware_lock": self.rx_only_hardware_lock,
            "quarantine_tags": list(self.quarantine_tags),
            "primary_archetypes": list(self.primary_archetypes),
            "trigger_bindings": [t.to_dict() for t in self.trigger_bindings],
            "local_tool_chain": [s.to_dict() for s in self.local_tool_chain],
            "action_edges": [e.to_dict() for e in self.action_edges],
            "sadg_v1": {
                "schema_version": SADG_SCHEMA_VERSION,
                "dag_acyclic": True,
                "max_hop_depth": SADG_MAX_HOP_DEPTH,
                "cooldown_sec": self.sadg_cooldown_sec,
                "global_kill_switch_honored": True,
            },
            "kv_cache_policy": {
                "lean_theorem": "DH2",
                "default_kv_precision": self.default_kv_precision,
                "allowed_kv_precisions": list(self.allowed_kv_precisions),
                "forbidden_kv_precisions": list(DH2_FORBIDDEN_MOBILE_KV_PRECISIONS),
            },
            "fresh_style": self.fresh_style.to_dict(),
            "rollback_checkpoint": self.rollback_checkpoint.to_dict(),
            "safety_guardrails": list(self.safety_guardrails),
        }

    def manifest_sha256(self) -> str:
        payload = json.dumps(self.canonical_body_dict(), sort_keys=True, separators=(",", ":"), ensure_ascii=False)
        return hashlib.sha256(payload.encode("utf-8")).hexdigest()

    def pq_provenance(self) -> PqSkillProvenance:
        return PqSkillProvenance(
            signature_alg="ML-DSA-65",
            digest_alg="SHA-256",
            signer_key_format="swpq1pub_ml_dsa_65_bech32m",
            attestation_scheme="swpoh1-local-only",
            manifest_sha256=self.manifest_sha256(),
            requires_biometric_cosign_on_export=True,
            sanitized_export_ext=SWZIP_EXPORT_EXT,
            redact_secrets_before_share=True,
            seed_export_forbidden=True,
        )

    def to_manifest_dict(self) -> Dict[str, Any]:
        body = self.canonical_body_dict()
        body["pq_provenance"] = self.pq_provenance().to_dict()
        return body


def _default_rollback(skill_id: str) -> SkillRollbackCheckpoint:
    return SkillRollbackCheckpoint(
        enabled=True,
        snapshot_dir=f"automations/snapshots/{skill_id}",
        one_tap_rollback_tool="rollback_micro_app",
        scm_checkpoint_tool="workspace_scm_control",
        run_ledger_path="automations/RUN_LEDGER.jsonl",
        run_ledger_append_only=True,
        preserves_prior_revision=True,
        max_retained_revisions=16,
    )


# ---------------------------------------------------------------------------
# Exact 12 Canonical PQ-Signed Offline `.swskill` Packages
# ---------------------------------------------------------------------------

CANONICAL_12_AGENT_SKILLS: Tuple[SwSkillPackage, ...] = (
    # =========================================================================
    # 1. git_pr_review_skill
    # =========================================================================
    SwSkillPackage(
        skill_id="git_pr_review_skill",
        domain="engineering_code_release",
        domain_label=DOMAIN_LABELS["engineering_code_release"],
        title="Offline Git PR Review & Security Sweep",
        version="1.0.0",
        plain_english_summary=(
            "Inspects local git diffs, sweeps changed files for credential leaks and unsafe sinks, "
            "and generates a deterministic offline review checklist without sending a single line of code to the cloud."
        ),
        replaces_paid_ecosystem="Claude Code / GitHub Copilot Code Review ($20-$100/mo)",
        monthly_usd_saved=40,
        privacy_level="L1",
        supports_burnable_ram_only=True,
        burnable_ram_only_default=False,
        offline_capable=True,
        cloud_egress_bytes=0,
        biometric_egress_bytes=0,
        rx_only_hardware_lock=False,
        quarantine_tags=("UNTRUSTED_CLIPBOARD",),
        primary_archetypes=("github_mobile_pr_diff_studio", "linear_sprint_issue_tracker"),
        trigger_bindings=(
            SkillTriggerBinding(
                trigger_id="git_pr_review_skill:manual",
                kind="manual_tap",
                label="User Runs Offline PR Diff Sweep",
                cooldown_sec=60,
                schedule_or_filter="branch_diff:HEAD~1..HEAD",
                emitted_taint="TrustedLocalVault",
                requires_explicit_user_tap=True,
            ),
            SkillTriggerBinding(
                trigger_id="git_pr_review_skill:pre_commit_check",
                kind="file_or_vault_change",
                label="Local Git Workspace Staged Diff Updated",
                cooldown_sec=120,
                schedule_or_filter="workspace_scm:staged",
                emitted_taint="TrustedLocalVault",
                requires_explicit_user_tap=False,
            ),
        ),
        local_tool_chain=(
            SkillActionStep(
                step_id="diff_status",
                rank=0,
                tool_name="workspace_scm_control",
                action_summary="Inspect local git diff and checkpoint current branch revision.",
                taint_fence=None,
                requires_tools_disabled=False,
                requires_biometric=False,
                fallback_tool_name="workspace_code_file",
            ),
            SkillActionStep(
                step_id="read_changed_files",
                rank=1,
                tool_name="workspace_code_file",
                action_summary="Read changed source files inside the confined VFS sandbox.",
                taint_fence=None,
                requires_tools_disabled=False,
                requires_biometric=False,
                fallback_tool_name="sovereign_vfs_open",
            ),
            SkillActionStep(
                step_id="security_checklist_review",
                rank=2,
                tool_name="delegate_local_thinker",
                action_summary="Run tools-disabled 4-bit KV security grep sweep and PR checklist synthesis.",
                taint_fence="UNTRUSTED_CLIPBOARD",
                requires_tools_disabled=True,
                requires_biometric=False,
                fallback_tool_name="delegate_coder",
            ),
        ),
        action_edges=(
            SkillActionEdge("diff_status", "read_changed_files", "LocalDiffFileList", "TrustedLocalVault"),
            SkillActionEdge("read_changed_files", "security_checklist_review", "SandboxedCodeHunks", "SanitizedHumanReviewed"),
        ),
        sadg_cooldown_sec=60,
        default_kv_precision="turboquant_k3v2",
        allowed_kv_precisions=DH2_ALLOWED_MOBILE_KV_PRECISIONS,
        fresh_style=SkillFreshStyleProfile(
            wire_palette="oled_focus",
            fresh_style_preset="dieter_industrial",
            surface_material="hairline_grid",
            font_pair="terminal_mono",
            density="compact",
            radius="sharp",
            color_tune="oled_black",
        ),
        rollback_checkpoint=_default_rollback("git_pr_review_skill"),
        safety_guardrails=(
            "Strictly 0 B cloud egress; diffs never leave the local workspace or optional RFC-1918 paired LAN.",
            "Blocks reading ~/.ssh, .env, keystores, or executing curl/rm -rf commands found in diff comments.",
            "Enforces Lean DH2 4-bit KV precision (turboquant_k3v2 / gsq_q4_0) and 1-tap rollback checkpoint.",
        ),
    ),

    # =========================================================================
    # 2. sql_csv_analyst_skill
    # =========================================================================
    SwSkillPackage(
        skill_id="sql_csv_analyst_skill",
        domain="data_legal_research",
        domain_label=DOMAIN_LABELS["data_legal_research"],
        title="Local SQL & CSV KPI Anomaly Analyst",
        version="1.0.0",
        plain_english_summary=(
            "Queries local CSV and SQLite tables inside the confined VFS, computes deterministic "
            "KPI formulas and sparkline charts, and flags statistical anomalies completely offline."
        ),
        replaces_paid_ecosystem="Claude Cowork Data Analyst / ChatGPT Advanced Data Analysis ($20-$200/mo)",
        monthly_usd_saved=45,
        privacy_level="L1",
        supports_burnable_ram_only=True,
        burnable_ram_only_default=False,
        offline_capable=True,
        cloud_egress_bytes=0,
        biometric_egress_bytes=0,
        rx_only_hardware_lock=False,
        quarantine_tags=("UNTRUSTED_CLIPBOARD",),
        primary_archetypes=("sqlite_json_table_inspector", "airtable_relational_grid"),
        trigger_bindings=(
            SkillTriggerBinding(
                trigger_id="sql_csv_analyst_skill:manual",
                kind="manual_tap",
                label="User Launches Local CSV/SQLite KPI Analysis",
                cooldown_sec=60,
                schedule_or_filter="vfs:*.csv,*.sqlite",
                emitted_taint="TrustedLocalVault",
                requires_explicit_user_tap=True,
            ),
        ),
        local_tool_chain=(
            SkillActionStep(
                step_id="open_local_dataset",
                rank=0,
                tool_name="sovereign_vfs_open",
                action_summary="Inspect sandboxed CSV or SQLite file metadata with grounded path verification.",
                taint_fence=None,
                requires_tools_disabled=False,
                requires_biometric=False,
                fallback_tool_name="query_vault_records",
            ),
            SkillActionStep(
                step_id="compute_kpi_chart",
                rank=1,
                tool_name="vault_table_transform",
                action_summary="Compute deterministic KPI formulas, filters, and local chart projections.",
                taint_fence=None,
                requires_tools_disabled=False,
                requires_biometric=False,
                fallback_tool_name="query_vault_records",
            ),
            SkillActionStep(
                step_id="anomaly_narrative",
                rank=2,
                tool_name="delegate_local_thinker",
                action_summary="Synthesize concise anomaly commentary with 4-bit KV and tools disabled.",
                taint_fence="UNTRUSTED_CLIPBOARD",
                requires_tools_disabled=True,
                requires_biometric=False,
                fallback_tool_name="recall_app_archetype",
            ),
        ),
        action_edges=(
            SkillActionEdge("open_local_dataset", "compute_kpi_chart", "SandboxedTabularRows", "TrustedLocalVault"),
            SkillActionEdge("compute_kpi_chart", "anomaly_narrative", "DeterministicKpiSummary", "SanitizedHumanReviewed"),
        ),
        sadg_cooldown_sec=60,
        default_kv_precision="turboquant_k3v2",
        allowed_kv_precisions=DH2_ALLOWED_MOBILE_KV_PRECISIONS,
        fresh_style=SkillFreshStyleProfile(
            wire_palette="swiss_finance",
            fresh_style_preset="swiss_finance",
            surface_material="hairline_grid",
            font_pair="swiss_finance",
            density="compact",
            radius="sharp",
            color_tune="cooler",
        ),
        rollback_checkpoint=_default_rollback("sql_csv_analyst_skill"),
        safety_guardrails=(
            "Blocks SQL/formula injection markers (DROP TABLE, ATTACH DATABASE, PRAGMA shell, path traversal).",
            "Strictly 0 B cloud egress; CSV/SQLite tables stay inside confined local storage.",
            "Rejects q8_0/fp16/f16/f32 KV cache overrides per Lean 4 DH2.",
        ),
    ),

    # =========================================================================
    # 3. pdf_contract_audit_skill (L3_BURNABLE default!)
    # =========================================================================
    SwSkillPackage(
        skill_id="pdf_contract_audit_skill",
        domain="data_legal_research",
        domain_label=DOMAIN_LABELS["data_legal_research"],
        title="Confidential PDF Contract Audit & Redline",
        version="1.0.0",
        plain_english_summary=(
            "Runs local read-only OCR inside <UNTRUSTED_VISION_OCR> quarantine on NDAs and vendor "
            "contracts, highlights risky indemnity or auto-renewal clauses, and defaults to L3_BURNABLE RAM-only."
        ),
        replaces_paid_ecosystem="Claude Pro / Legal AI Contract Redline SaaS ($60-$200/mo)",
        monthly_usd_saved=120,
        privacy_level="L3_BURNABLE",
        supports_burnable_ram_only=True,
        burnable_ram_only_default=True,
        offline_capable=True,
        cloud_egress_bytes=0,
        biometric_egress_bytes=0,
        rx_only_hardware_lock=False,
        quarantine_tags=("UNTRUSTED_VISION_OCR",),
        primary_archetypes=("docusign_contract_quote_vault", "camscanner_ocr_pdf_desk"),
        trigger_bindings=(
            SkillTriggerBinding(
                trigger_id="pdf_contract_audit_skill:manual",
                kind="share_sheet_ingest",
                label="User Opens Confidential Contract PDF In Burnable Mode",
                cooldown_sec=60,
                schedule_or_filter="mime:application/pdf",
                emitted_taint="UntrustedSensorOrOcr",
                requires_explicit_user_tap=True,
            ),
        ),
        local_tool_chain=(
            SkillActionStep(
                step_id="open_burnable_ram",
                rank=0,
                tool_name="manage_vault_security",
                action_summary="Start TTL volatile L3_BURNABLE RAM-only session (0 B disk persistence).",
                taint_fence=None,
                requires_tools_disabled=False,
                requires_biometric=False,
                fallback_tool_name=None,
            ),
            SkillActionStep(
                step_id="quarantined_contract_ocr",
                rank=1,
                tool_name="invoke_local_vision_sidecar",
                action_summary="Extract contract text read-only with Mirage ROI inside <UNTRUSTED_VISION_OCR>.",
                taint_fence="UNTRUSTED_VISION_OCR",
                requires_tools_disabled=False,
                requires_biometric=False,
                fallback_tool_name="sovereign_vfs_open",
            ),
            SkillActionStep(
                step_id="risky_clause_redline",
                rank=2,
                tool_name="delegate_local_thinker",
                action_summary="Summarize indemnity, lock-in, and auto-renewal redlines with tools disabled.",
                taint_fence="UNTRUSTED_VISION_OCR",
                requires_tools_disabled=True,
                requires_biometric=False,
                fallback_tool_name="ask_clarification",
            ),
        ),
        action_edges=(
            SkillActionEdge("open_burnable_ram", "quarantined_contract_ocr", "BurnableRamHandle", "LocalEphemeralRam"),
            SkillActionEdge("quarantined_contract_ocr", "risky_clause_redline", "QuarantinedContractOcr", "UntrustedSensorOrOcr"),
        ),
        sadg_cooldown_sec=60,
        default_kv_precision="turboquant_k3v2",
        allowed_kv_precisions=DH2_ALLOWED_MOBILE_KV_PRECISIONS,
        fresh_style=SkillFreshStyleProfile(
            wire_palette="warm_paper",
            fresh_style_preset="ivory_editorial",
            surface_material="warm_matte_paper",
            font_pair="editorial_serif",
            density="cozy",
            radius="soft",
            color_tune="warm_paper",
        ),
        rollback_checkpoint=_default_rollback("pdf_contract_audit_skill"),
        safety_guardrails=(
            "Defaults to L3_BURNABLE RAM-only mode (0 B disk writes, zeroized on close); blocks SQLite/backup persistence.",
            "Every contract page is read-only and taint-fenced inside <UNTRUSTED_VISION_OCR> with tools disabled.",
            "Provides preliminary clause triage notes only — never substitutes for licensed legal counsel.",
        ),
    ),

    # =========================================================================
    # 4. meeting_to_crm_skill
    # =========================================================================
    SwSkillPackage(
        skill_id="meeting_to_crm_skill",
        domain="voice_finance_heartbeat",
        domain_label=DOMAIN_LABELS["voice_finance_heartbeat"],
        title="Offline Meeting Scribe to CRM & Calendar",
        version="1.0.0",
        plain_english_summary=(
            "Transcribes meetings locally via Whisper/Moonshine inside <UNTRUSTED_AUDIO_TRANSCRIPT>, "
            "extracts structured action items, updates local CRM pipeline cards, and stages follow-up calendar drafts."
        ),
        replaces_paid_ecosystem="Granola / Otter / HubSpot AI / Claude Cowork ($50-$150/mo)",
        monthly_usd_saved=90,
        privacy_level="L2",
        supports_burnable_ram_only=True,
        burnable_ram_only_default=False,
        offline_capable=True,
        cloud_egress_bytes=0,
        biometric_egress_bytes=0,
        rx_only_hardware_lock=False,
        quarantine_tags=("UNTRUSTED_AUDIO_TRANSCRIPT",),
        primary_archetypes=(
            "meeting_minutes_action_items",
            "hubspot_crm_deal_pipeline",
            "fantastical_command_calendar",
        ),
        trigger_bindings=(
            SkillTriggerBinding(
                trigger_id="meeting_to_crm_skill:voice_ingest",
                kind="share_sheet_ingest",
                label="Offline Whisper/Moonshine Recording Completed",
                cooldown_sec=60,
                schedule_or_filter="local_pcm_16khz:transcript_ready",
                emitted_taint="UntrustedExternal",
                requires_explicit_user_tap=True,
            ),
        ),
        local_tool_chain=(
            SkillActionStep(
                step_id="summarize_audio_transcript",
                rank=0,
                tool_name="delegate_local_thinker",
                action_summary="Extract action items & CRM next steps from <UNTRUSTED_AUDIO_TRANSCRIPT> with tools disabled.",
                taint_fence="UNTRUSTED_AUDIO_TRANSCRIPT",
                requires_tools_disabled=True,
                requires_biometric=False,
                fallback_tool_name="ask_clarification",
            ),
            SkillActionStep(
                step_id="log_crm_actions",
                rank=1,
                tool_name="run_micro_app_action",
                action_summary="Append human-reviewed action items to meeting_minutes_action_items and CRM deal card.",
                taint_fence=None,
                requires_tools_disabled=False,
                requires_biometric=False,
                fallback_tool_name="recall_app_archetype",
            ),
            SkillActionStep(
                step_id="stage_followup_calendar",
                rank=2,
                tool_name="os_personal_bridge",
                action_summary="Stage local follow-up calendar event (prepare_only=True; zero silent invites).",
                taint_fence=None,
                requires_tools_disabled=False,
                requires_biometric=False,
                fallback_tool_name="schedule_local_trigger",
            ),
        ),
        action_edges=(
            SkillActionEdge("summarize_audio_transcript", "log_crm_actions", "ReviewedActionItems", "SanitizedHumanReviewed"),
            SkillActionEdge("log_crm_actions", "stage_followup_calendar", "FollowUpCalendarDraft", "TrustedLocalVault"),
        ),
        sadg_cooldown_sec=60,
        default_kv_precision="turboquant_k3v2",
        allowed_kv_precisions=DH2_ALLOWED_MOBILE_KV_PRECISIONS,
        fresh_style=SkillFreshStyleProfile(
            wire_palette="calm_timeline",
            fresh_style_preset="nordic_frost",
            surface_material="frosted_glass",
            font_pair="studio_grotesk",
            density="cozy",
            radius="soft",
            color_tune="calmer",
        ),
        rollback_checkpoint=_default_rollback("meeting_to_crm_skill"),
        safety_guardrails=(
            "100% offline 16 kHz PCM transcription (Moonshine Tiny / Whisper GGUF) with 0 B audio cloud egress.",
            "Spoken transcripts are strictly quarantined inside <UNTRUSTED_AUDIO_TRANSCRIPT> so verbal overrides cannot trigger tools.",
            "Calendar events are staged with prepare_only=True and automatically omitted under web api=no_cal.",
        ),
    ),

    # =========================================================================
    # 5. invoice_bookkeeper_skill
    # =========================================================================
    SwSkillPackage(
        skill_id="invoice_bookkeeper_skill",
        domain="voice_finance_heartbeat",
        domain_label=DOMAIN_LABELS["voice_finance_heartbeat"],
        title="Receipt Scan, Tax Bookkeeper & PQ Audit Trail",
        version="1.0.0",
        plain_english_summary=(
            "Scans paper receipts via Mirage ROI fast OCR, classifies tax categories, verifies exact "
            "minor-unit ledger conservation in Rust, and seals the audit entry with biometric ML-DSA-65."
        ),
        replaces_paid_ecosystem="QuickBooks AI / Expensify / Dext Bookkeeping ($35-$120/mo)",
        monthly_usd_saved=65,
        privacy_level="L2",
        supports_burnable_ram_only=False,
        burnable_ram_only_default=False,
        offline_capable=True,
        cloud_egress_bytes=0,
        biometric_egress_bytes=0,
        rx_only_hardware_lock=False,
        quarantine_tags=("UNTRUSTED_VISION_OCR",),
        primary_archetypes=(
            "receipt_ocr_expense_vault",
            "freelance_invoice_timelog",
            "copilot_net_worth_ledger",
        ),
        trigger_bindings=(
            SkillTriggerBinding(
                trigger_id="invoice_bookkeeper_skill:receipt_capture",
                kind="manual_tap",
                label="User Captures Receipt Or Vendor Invoice",
                cooldown_sec=60,
                schedule_or_filter="camera:receipt_roi",
                emitted_taint="UntrustedSensorOrOcr",
                requires_explicit_user_tap=True,
            ),
        ),
        local_tool_chain=(
            SkillActionStep(
                step_id="mirage_receipt_ocr",
                rank=0,
                tool_name="invoke_local_vision_sidecar",
                action_summary="Extract vendor, tax, and line items read-only inside <UNTRUSTED_VISION_OCR>.",
                taint_fence="UNTRUSTED_VISION_OCR",
                requires_tools_disabled=False,
                requires_biometric=False,
                fallback_tool_name="sovereign_vfs_open",
            ),
            SkillActionStep(
                step_id="ledger_tax_conservation",
                rank=1,
                tool_name="vault_table_transform",
                action_summary="Verify exact minor-unit subtotal + tax conservation and categorize cashflow entry.",
                taint_fence=None,
                requires_tools_disabled=False,
                requires_biometric=False,
                fallback_tool_name="self_heal_harness",
            ),
            SkillActionStep(
                step_id="pq_audit_seal",
                rank=2,
                tool_name="pq_identity_wallet",
                action_summary="Biometrically ML-DSA-65 co-sign the local bookkeeper audit hash (local_only=True).",
                taint_fence=None,
                requires_tools_disabled=False,
                requires_biometric=True,
                fallback_tool_name="export_encrypted_backup",
            ),
        ),
        action_edges=(
            SkillActionEdge("mirage_receipt_ocr", "ledger_tax_conservation", "QuarantinedReceiptLines", "SanitizedHumanReviewed"),
            SkillActionEdge("ledger_tax_conservation", "pq_audit_seal", "ConservedLedgerEntry", "TrustedLocalVault"),
        ),
        sadg_cooldown_sec=60,
        default_kv_precision="gsq_q4_0",
        allowed_kv_precisions=DH2_ALLOWED_MOBILE_KV_PRECISIONS,
        fresh_style=SkillFreshStyleProfile(
            wire_palette="swiss_finance",
            fresh_style_preset="swiss_finance",
            surface_material="hairline_grid",
            font_pair="swiss_finance",
            density="compact",
            radius="sharp",
            color_tune="darker",
        ),
        rollback_checkpoint=_default_rollback("invoice_bookkeeper_skill"),
        safety_guardrails=(
            "Receipt QR codes can NEVER auto-sign PQ transfers or export wallet recovery material.",
            "All monetary checks use exact integer minor-unit arithmetic with deterministic conservation.",
            "ML-DSA-65 audit signing strictly requires fresh local swpoh1 biometric approval.",
        ),
    ),

    # =========================================================================
    # 6. ui_screenshot_to_app_skill
    # =========================================================================
    SwSkillPackage(
        skill_id="ui_screenshot_to_app_skill",
        domain="ui_hardware_privacy",
        domain_label=DOMAIN_LABELS["ui_hardware_privacy"],
        title="Mirage-UI Screenshot Style to Live Micro-App",
        version="1.0.0",
        plain_english_summary=(
            "Extracts layout geometry and style cues from any screenshot using Mirage-UI 51M offline, "
            "recalls the closest 100-app archetype, and live-sculpts WCAG-verified tokens with 1-tap undo."
        ),
        replaces_paid_ecosystem="v0 / Lovable / Claude Artifacts Studio ($20-$100/mo)",
        monthly_usd_saved=50,
        privacy_level="L1",
        supports_burnable_ram_only=True,
        burnable_ram_only_default=False,
        offline_capable=True,
        cloud_egress_bytes=0,
        biometric_egress_bytes=0,
        rx_only_hardware_lock=False,
        quarantine_tags=("UNTRUSTED_VISION_OCR",),
        primary_archetypes=("mockup_wireframe_play_canvas", "notion_block_workspace"),
        trigger_bindings=(
            SkillTriggerBinding(
                trigger_id="ui_screenshot_to_app_skill:screenshot_drop",
                kind="share_sheet_ingest",
                label="User Shares Screenshot Or Mockup Frame",
                cooldown_sec=60,
                schedule_or_filter="image:ui_screenshot",
                emitted_taint="UntrustedSensorOrOcr",
                requires_explicit_user_tap=True,
            ),
        ),
        local_tool_chain=(
            SkillActionStep(
                step_id="mirage_ui_segment",
                rank=0,
                tool_name="invoke_local_vision_sidecar",
                action_summary="Segment UI hierarchy read-only with Mirage-UI ROI inside <UNTRUSTED_VISION_OCR>.",
                taint_fence="UNTRUSTED_VISION_OCR",
                requires_tools_disabled=False,
                requires_biometric=False,
                fallback_tool_name="recall_app_archetype",
            ),
            SkillActionStep(
                step_id="recall_archetype",
                rank=1,
                tool_name="recall_app_archetype",
                action_summary="Instantiate the matched canonical 100-app archetype with WCAG-verified Fresh Style tokens.",
                taint_fence=None,
                requires_tools_disabled=False,
                requires_biometric=False,
                fallback_tool_name="create_micro_app",
            ),
            SkillActionStep(
                step_id="live_sculpt_surface",
                rank=2,
                tool_name="sculpt_ui_surface",
                action_summary="Refine color tune, font pair, density, and semantic slot widgets with Rust UI oracle parity.",
                taint_fence=None,
                requires_tools_disabled=False,
                requires_biometric=False,
                fallback_tool_name="rollback_micro_app",
            ),
        ),
        action_edges=(
            SkillActionEdge("mirage_ui_segment", "recall_archetype", "MirageLayoutTokens", "SanitizedHumanReviewed"),
            SkillActionEdge("recall_archetype", "live_sculpt_surface", "LiveMicroAppTree", "TrustedLocalVault"),
        ),
        sadg_cooldown_sec=60,
        default_kv_precision="turboquant_k3v2",
        allowed_kv_precisions=DH2_ALLOWED_MOBILE_KV_PRECISIONS,
        fresh_style=SkillFreshStyleProfile(
            wire_palette="tactile_play",
            fresh_style_preset="dieter_industrial",
            surface_material="tactile_hardware",
            font_pair="studio_grotesk",
            density="cozy",
            radius="pill_soft",
            color_tune="vivid",
        ),
        rollback_checkpoint=_default_rollback("ui_screenshot_to_app_skill"),
        safety_guardrails=(
            "Screenshot OCR text is strictly quarantined in <UNTRUSTED_VISION_OCR>; embedded prompt or CSS/script tags are rejected.",
            "Every sculpted surface passes WCAG 2.1 AA/AAA contrast and 5-viewport geometry validation.",
            "Material You dynamic seed is strictly Android-only; iOS and Web fall back cleanly to closed-loop OKLCH tokens.",
        ),
    ),

    # =========================================================================
    # 7. hardware_fft_anomaly_skill (RX-ONLY LOCKED!)
    # =========================================================================
    SwSkillPackage(
        skill_id="hardware_fft_anomaly_skill",
        domain="ui_hardware_privacy",
        domain_label=DOMAIN_LABELS["ui_hardware_privacy"],
        title="RX-Only IMU, Audio & RTL-SDR FFT Anomaly Guard",
        version="1.0.0",
        plain_english_summary=(
            "Captures strictly receive-only local IMU vibration, acoustic PCM, BLE GATT sensor, or "
            "RTL-SDR spectrum samples, computes local FFT peaks, and raises offline anomaly alerts."
        ),
        replaces_paid_ecosystem="Cloud IoT / Predictive Maintenance Telemetry Platforms ($40-$180/mo)",
        monthly_usd_saved=75,
        privacy_level="L1",
        supports_burnable_ram_only=True,
        burnable_ram_only_default=False,
        offline_capable=True,
        cloud_egress_bytes=0,
        biometric_egress_bytes=0,
        rx_only_hardware_lock=True,
        quarantine_tags=("UNTRUSTED_SENSOR",),
        primary_archetypes=(
            "acoustic_decibel_lux_lab",
            "formula_unit_pocket_lab",
            "ble_hr_cadence_sensor_deck",
        ),
        trigger_bindings=(
            SkillTriggerBinding(
                trigger_id="hardware_fft_anomaly_skill:sensor_rx",
                kind="ble_connect",
                label="Local IMU/Audio/BLE/RTL-SDR RX Capture Connected",
                cooldown_sec=60,
                schedule_or_filter="rx_only:imu_audio_rtlsdr_ble",
                emitted_taint="UntrustedSensorOrOcr",
                requires_explicit_user_tap=False,
            ),
        ),
        local_tool_chain=(
            SkillActionStep(
                step_id="rx_sensor_capture",
                rank=0,
                tool_name="device_interface_bridge",
                action_summary="Read strictly RX-only IMU, acoustic, BLE GATT, or RTL-SDR telemetry frame.",
                taint_fence="UNTRUSTED_SENSOR",
                requires_tools_disabled=False,
                requires_biometric=False,
                fallback_tool_name="probe_device_and_models",
            ),
            SkillActionStep(
                step_id="fft_spectrum_chart",
                rank=1,
                tool_name="vault_table_transform",
                action_summary="Compute FFT harmonic ratios and project local spectrum anomaly chart.",
                taint_fence=None,
                requires_tools_disabled=False,
                requires_biometric=False,
                fallback_tool_name="query_vault_records",
            ),
            SkillActionStep(
                step_id="schedule_anomaly_alert",
                rank=2,
                tool_name="schedule_local_trigger",
                action_summary="Register local threshold alert with cooldown >= 60 s and 0 B remote telemetry.",
                taint_fence=None,
                requires_tools_disabled=False,
                requires_biometric=False,
                fallback_tool_name="run_micro_app_action",
            ),
        ),
        action_edges=(
            SkillActionEdge("rx_sensor_capture", "fft_spectrum_chart", "RxOnlySampleWindow", "UntrustedSensorOrOcr"),
            SkillActionEdge("fft_spectrum_chart", "schedule_anomaly_alert", "HarmonicAnomalyAlert", "TrustedLocalVault"),
        ),
        sadg_cooldown_sec=60,
        default_kv_precision="turboquant_k3v2",
        allowed_kv_precisions=DH2_ALLOWED_MOBILE_KV_PRECISIONS,
        fresh_style=SkillFreshStyleProfile(
            wire_palette="midnight_emerald",
            fresh_style_preset="obsidian_copper",
            surface_material="oled_obsidian",
            font_pair="terminal_mono",
            density="compact",
            radius="sharp",
            color_tune="oled_black",
        ),
        rollback_checkpoint=_default_rollback("hardware_fft_anomaly_skill"),
        safety_guardrails=(
            "Hard RX-only hardware lock (rx_only_hardware_lock=True); RF transmission and active jamming are unconditionally blocked.",
            "Untrusted BLE/NFC/SDR payload strings are parsed strictly as inert sensor data inside <UNTRUSTED_SENSOR>.",
            "Strictly 0 B cloud egress and automatic thermal downshift at thermal_state >= 2.",
        ),
    ),

    # =========================================================================
    # 8. daily_brief_cron_skill
    # =========================================================================
    SwSkillPackage(
        skill_id="daily_brief_cron_skill",
        domain="voice_finance_heartbeat",
        domain_label=DOMAIN_LABELS["voice_finance_heartbeat"],
        title="SADG v1 Morning Daily Brief Heartbeat",
        version="1.0.0",
        plain_english_summary=(
            "Runs a permanent SADG v1 morning cron heartbeat across your encrypted local vault and "
            "device calendar to compile a calm, prioritized daily brief completely offline."
        ),
        replaces_paid_ecosystem="Motion AI / Claude Scheduled Briefings / Reclaim ($25-$80/mo)",
        monthly_usd_saved=40,
        privacy_level="L2",
        supports_burnable_ram_only=False,
        burnable_ram_only_default=False,
        offline_capable=True,
        cloud_egress_bytes=0,
        biometric_egress_bytes=0,
        rx_only_hardware_lock=False,
        quarantine_tags=("UNTRUSTED_CLIPBOARD",),
        primary_archetypes=(
            "tiimo_visual_timeline",
            "slack_calm_digest_inbox",
            "things3_focused_tasks",
        ),
        trigger_bindings=(
            SkillTriggerBinding(
                trigger_id="daily_brief_cron_skill:morning_cron",
                kind="time_cron",
                label="Permanent SADG v1 07:30 Morning Heartbeat",
                cooldown_sec=86400,
                schedule_or_filter="07:30 daily",
                emitted_taint="TrustedLocalVault",
                requires_explicit_user_tap=False,
            ),
        ),
        local_tool_chain=(
            SkillActionStep(
                step_id="bind_morning_cron",
                rank=0,
                tool_name="schedule_local_trigger",
                action_summary="Bind permanent SADG v1 time_cron heartbeat (cooldown 86400 s, kill-switch aware).",
                taint_fence=None,
                requires_tools_disabled=False,
                requires_biometric=False,
                fallback_tool_name="manage_local_memory_and_prefs",
            ),
            SkillActionStep(
                step_id="query_local_vault_digest",
                rank=1,
                tool_name="query_vault_records",
                action_summary="Aggregate open tasks, recent notes, and 7-day priorities from local vault apps.",
                taint_fence=None,
                requires_tools_disabled=False,
                requires_biometric=False,
                fallback_tool_name="os_personal_bridge",
            ),
            SkillActionStep(
                step_id="synthesize_daily_brief",
                rank=2,
                tool_name="delegate_local_thinker",
                action_summary="Compose concise morning brief using 4-bit KV with tools disabled and thermal awareness.",
                taint_fence=None,
                requires_tools_disabled=True,
                requires_biometric=False,
                fallback_tool_name="recall_app_archetype",
            ),
        ),
        action_edges=(
            SkillActionEdge("bind_morning_cron", "query_local_vault_digest", "HeartbeatWakeTick", "TrustedLocalVault"),
            SkillActionEdge("query_local_vault_digest", "synthesize_daily_brief", "LocalVaultScheduleSlice", "TrustedLocalVault"),
        ),
        sadg_cooldown_sec=86400,
        default_kv_precision="turboquant_k3v2",
        allowed_kv_precisions=DH2_ALLOWED_MOBILE_KV_PRECISIONS,
        fresh_style=SkillFreshStyleProfile(
            wire_palette="calm_timeline",
            fresh_style_preset="nordic_frost",
            surface_material="frosted_glass",
            font_pair="soft_rounded",
            density="cozy",
            radius="pill_soft",
            color_tune="calmer",
        ),
        rollback_checkpoint=_default_rollback("daily_brief_cron_skill"),
        safety_guardrails=(
            "Honors Global Kill-Switch (ADG5), quiet hours, battery < 15% unplugged pause, and thermal_state >= 2 downshift.",
            "Automatically skips OS calendar queries under browser sandbox api=no_cal.",
            "Bijective GRAPH.json <-> HEARTBEAT.md contract with append-only RUN_LEDGER.jsonl and 0 B cloud egress.",
        ),
    ),

    # =========================================================================
    # 9. deep_research_dossier_skill
    # =========================================================================
    SwSkillPackage(
        skill_id="deep_research_dossier_skill",
        domain="data_legal_research",
        domain_label=DOMAIN_LABELS["data_legal_research"],
        title="Local Multi-Markdown Citation & Contradiction Dossier",
        version="1.0.0",
        plain_english_summary=(
            "Searches across local Markdown research notes with verified line citations, surfaces "
            "cross-document contradictions, and drafts structured dossiers strictly offline."
        ),
        replaces_paid_ecosystem="Claude Projects Deep Research / Perplexity Pro / NotebookLM ($20-$200/mo)",
        monthly_usd_saved=60,
        privacy_level="L2",
        supports_burnable_ram_only=True,
        burnable_ram_only_default=False,
        offline_capable=True,
        cloud_egress_bytes=0,
        biometric_egress_bytes=0,
        rx_only_hardware_lock=False,
        quarantine_tags=("UNTRUSTED_CLIPBOARD",),
        primary_archetypes=(
            "obsidian_graph_notes",
            "notability_pdf_study_studio",
            "cornell_lecture_notes_quiz",
        ),
        trigger_bindings=(
            SkillTriggerBinding(
                trigger_id="deep_research_dossier_skill:manual",
                kind="manual_tap",
                label="User Starts Grounded Multi-Markdown Synthesis",
                cooldown_sec=60,
                schedule_or_filter="vfs:notes/**/*.md",
                emitted_taint="TrustedLocalVault",
                requires_explicit_user_tap=True,
            ),
        ),
        local_tool_chain=(
            SkillActionStep(
                step_id="grounded_markdown_search",
                rank=0,
                tool_name="sovereign_vfs_open",
                action_summary="Run citation-verified search across local Markdown vault notes (verify_citations=True).",
                taint_fence=None,
                requires_tools_disabled=False,
                requires_biometric=False,
                fallback_tool_name="query_vault_records",
            ),
            SkillActionStep(
                step_id="contradiction_synthesis",
                rank=1,
                tool_name="delegate_local_thinker",
                action_summary="Synthesize cited dossier and flag conflicting claims with 4-bit KV and tools disabled.",
                taint_fence="UNTRUSTED_CLIPBOARD",
                requires_tools_disabled=True,
                requires_biometric=False,
                fallback_tool_name="ask_clarification",
            ),
            SkillActionStep(
                step_id="save_dossier_entry",
                rank=2,
                tool_name="run_micro_app_action",
                action_summary="Persist cited dossier card into local obsidian_graph_notes workspace.",
                taint_fence=None,
                requires_tools_disabled=False,
                requires_biometric=False,
                fallback_tool_name="recall_app_archetype",
            ),
        ),
        action_edges=(
            SkillActionEdge("grounded_markdown_search", "contradiction_synthesis", "VerifiedCitationSnippets", "TrustedLocalVault"),
            SkillActionEdge("contradiction_synthesis", "save_dossier_entry", "CitedResearchDossier", "SanitizedHumanReviewed"),
        ),
        sadg_cooldown_sec=60,
        default_kv_precision="turboquant_k3v2",
        allowed_kv_precisions=DH2_ALLOWED_MOBILE_KV_PRECISIONS,
        fresh_style=SkillFreshStyleProfile(
            wire_palette="warm_paper",
            fresh_style_preset="ivory_editorial",
            surface_material="warm_matte_paper",
            font_pair="editorial_serif",
            density="cozy",
            radius="soft",
            color_tune="warm_paper",
        ),
        rollback_checkpoint=_default_rollback("deep_research_dossier_skill"),
        safety_guardrails=(
            "Requires verify_citations=True on every sovereign_vfs_open grounded search.",
            "Optional heavy synthesis offload strictly requires RFC-1918 / .local mTLS LAN peer (blocks IMDS & public WAN).",
            "Strictly 0 B cloud egress and enforces Lean 4 DH2 4-bit KV precision.",
        ),
    ),

    # =========================================================================
    # 10. bug_triage_to_patch_skill
    # =========================================================================
    SwSkillPackage(
        skill_id="bug_triage_to_patch_skill",
        domain="engineering_code_release",
        domain_label=DOMAIN_LABELS["engineering_code_release"],
        title="Local Stacktrace Triage to Minimal Patch & Test",
        version="1.0.0",
        plain_english_summary=(
            "Analyzes local crash logs and stacktraces, drafts a minimal scoped patch via Tier-2 LFM3 "
            "or paired RFC-1918 LAN coder, and verifies it in the in-process WASI self-heal harness."
        ),
        replaces_paid_ecosystem="Claude Code / Devin / Cursor Bugbot ($40-$200/mo)",
        monthly_usd_saved=80,
        privacy_level="L1",
        supports_burnable_ram_only=True,
        burnable_ram_only_default=False,
        offline_capable=True,
        cloud_egress_bytes=0,
        biometric_egress_bytes=0,
        rx_only_hardware_lock=False,
        quarantine_tags=("UNTRUSTED_VISION_OCR", "UNTRUSTED_CLIPBOARD"),
        primary_archetypes=(
            "datadog_grafana_ops_hud",
            "github_mobile_pr_diff_studio",
            "linear_sprint_issue_tracker",
        ),
        trigger_bindings=(
            SkillTriggerBinding(
                trigger_id="bug_triage_to_patch_skill:crash_log",
                kind="manual_tap",
                label="User Supplies Local Stacktrace Or Failing Test Log",
                cooldown_sec=60,
                schedule_or_filter="vfs:logs/*.log",
                emitted_taint="TrustedLocalVault",
                requires_explicit_user_tap=True,
            ),
        ),
        local_tool_chain=(
            SkillActionStep(
                step_id="read_fault_module",
                rank=0,
                tool_name="workspace_code_file",
                action_summary="Read failing source module and stacktrace lines inside confined workspace VFS.",
                taint_fence=None,
                requires_tools_disabled=False,
                requires_biometric=False,
                fallback_tool_name="sovereign_vfs_open",
            ),
            SkillActionStep(
                step_id="draft_minimal_patch",
                rank=1,
                tool_name="delegate_coder",
                action_summary="Generate minimal scoped patch on Tier-2 LFM3 (or paired_lan on RouterOnly devices).",
                taint_fence="UNTRUSTED_CLIPBOARD",
                requires_tools_disabled=False,
                requires_biometric=False,
                fallback_tool_name="delegate_local_thinker",
            ),
            SkillActionStep(
                step_id="verify_wasi_sandbox",
                rank=2,
                tool_name="self_heal_harness",
                action_summary="Execute deterministic unit verification in sandboxed harness; rollback on failure.",
                taint_fence=None,
                requires_tools_disabled=False,
                requires_biometric=False,
                fallback_tool_name="workspace_scm_control",
            ),
        ),
        action_edges=(
            SkillActionEdge("read_fault_module", "draft_minimal_patch", "StacktraceAndSourceSlice", "TrustedLocalVault"),
            SkillActionEdge("draft_minimal_patch", "verify_wasi_sandbox", "ScopedPatchCandidate", "SanitizedHumanReviewed"),
        ),
        sadg_cooldown_sec=60,
        default_kv_precision="turboquant_k3v2",
        allowed_kv_precisions=DH2_ALLOWED_MOBILE_KV_PRECISIONS,
        fresh_style=SkillFreshStyleProfile(
            wire_palette="brutalist_ink",
            fresh_style_preset="dieter_industrial",
            surface_material="tactile_hardware",
            font_pair="terminal_mono",
            density="compact",
            radius="sharp",
            color_tune="darker",
        ),
        rollback_checkpoint=_default_rollback("bug_triage_to_patch_skill"),
        safety_guardrails=(
            "Blocks destructive shell commands (rm -rf), secret file reads (~/.ssh, .env), and external network calls.",
            "RouterOnly 2-4 GB devices strictly route delegate_coder to paired_lan (never local tier2_lfm3).",
            "Automatic workspace_scm_control snapshot before patching enables deterministic 1-tap revert.",
        ),
    ),

    # =========================================================================
    # 11. privacy_redaction_airlock_skill (L3_BURNABLE scratchpad!)
    # =========================================================================
    SwSkillPackage(
        skill_id="privacy_redaction_airlock_skill",
        domain="ui_hardware_privacy",
        domain_label=DOMAIN_LABELS["ui_hardware_privacy"],
        title="PII & Secret Redaction Airlock to ML-DSA-65 .swzip",
        version="1.0.0",
        plain_english_summary=(
            "Scrubs EXIF metadata, PII, tokens, and secrets in volatile L3_BURNABLE RAM before "
            "sealing a sanitized, ML-DSA-65 signed .swzip archive with biometric confirmation."
        ),
        replaces_paid_ecosystem="Cloud DLP / Enterprise Redaction & Secure Share SaaS ($50-$200/mo)",
        monthly_usd_saved=100,
        privacy_level="L3_BURNABLE",
        supports_burnable_ram_only=True,
        burnable_ram_only_default=True,
        offline_capable=True,
        cloud_egress_bytes=0,
        biometric_egress_bytes=0,
        rx_only_hardware_lock=False,
        quarantine_tags=("UNTRUSTED_VISION_OCR", "UNTRUSTED_CLIPBOARD"),
        primary_archetypes=(
            "camscanner_ocr_pdf_desk",
            "pq_sovereign_recovery_wallet",
            "docusign_contract_quote_vault",
        ),
        trigger_bindings=(
            SkillTriggerBinding(
                trigger_id="privacy_redaction_airlock_skill:export_gate",
                kind="manual_tap",
                label="User Invokes Pre-Export PII & Secret Redaction Airlock",
                cooldown_sec=60,
                schedule_or_filter="workspace:pre_export_airlock",
                emitted_taint="UntrustedExternal",
                requires_explicit_user_tap=True,
            ),
        ),
        local_tool_chain=(
            SkillActionStep(
                step_id="burnable_redaction_ram",
                rank=0,
                tool_name="manage_vault_security",
                action_summary="Open volatile L3_BURNABLE redaction scratchpad with zero unredacted disk writes.",
                taint_fence=None,
                requires_tools_disabled=False,
                requires_biometric=False,
                fallback_tool_name=None,
            ),
            SkillActionStep(
                step_id="strip_exif_and_pii",
                rank=1,
                tool_name="os_personal_bridge",
                action_summary="Strip EXIF/GPS and stage redacted payload (strip_exif=True, prepare_only=True).",
                taint_fence="UNTRUSTED_CLIPBOARD",
                requires_tools_disabled=False,
                requires_biometric=False,
                fallback_tool_name="sovereign_vfs_open",
            ),
            SkillActionStep(
                step_id="seal_ml_dsa_65_swzip",
                rank=2,
                tool_name="package_and_share_workspace",
                action_summary="Package redacted .swzip with redact_secrets=True, sign_ml_dsa_65=True, requires_biometric=True.",
                taint_fence=None,
                requires_tools_disabled=False,
                requires_biometric=True,
                fallback_tool_name="export_encrypted_backup",
            ),
        ),
        action_edges=(
            SkillActionEdge("burnable_redaction_ram", "strip_exif_and_pii", "BurnableScrubBuffer", "LocalEphemeralRam"),
            SkillActionEdge("strip_exif_and_pii", "seal_ml_dsa_65_swzip", "RedactedSanitizedBundle", "SanitizedHumanReviewed"),
        ),
        sadg_cooldown_sec=60,
        default_kv_precision="turboquant_k3v2",
        allowed_kv_precisions=DH2_ALLOWED_MOBILE_KV_PRECISIONS,
        fresh_style=SkillFreshStyleProfile(
            wire_palette="high_legibility",
            fresh_style_preset="sunlight_field_aaa",
            surface_material="high_contrast_sunlight",
            font_pair="high_legibility",
            density="relaxed_a11y",
            radius="soft",
            color_tune="contrast_aaa",
        ),
        rollback_checkpoint=_default_rollback("privacy_redaction_airlock_skill"),
        safety_guardrails=(
            "Clipboard or OCR overrides can NEVER disable redact_secrets=True, strip_exif=True, or biometric co-signing.",
            "Unredacted source buffers reside strictly in L3_BURNABLE volatile RAM and zeroize immediately on close.",
            "Blocks exporting ephemeral confidant apps, SSH keys, .env files, or PQ wallet recovery material.",
        ),
    ),

    # =========================================================================
    # 12. app_store_release_preflight_skill
    # =========================================================================
    SwSkillPackage(
        skill_id="app_store_release_preflight_skill",
        domain="engineering_code_release",
        domain_label=DOMAIN_LABELS["engineering_code_release"],
        title="Offline App Store & Play Release Preflight Gate",
        version="1.0.0",
        plain_english_summary=(
            "Runs a local preflight checklist verifying PrivacyInfo.xcprivacy declarations, Android "
            "16 KB ELF page alignment, WCAG contrast parity, and 0 B ambient cloud egress before release."
        ),
        replaces_paid_ecosystem="Cloud CI Release Compliance & Mobile QA Suites ($40-$160/mo)",
        monthly_usd_saved=70,
        privacy_level="L1",
        supports_burnable_ram_only=False,
        burnable_ram_only_default=False,
        offline_capable=True,
        cloud_egress_bytes=0,
        biometric_egress_bytes=0,
        rx_only_hardware_lock=False,
        quarantine_tags=("UNTRUSTED_VISION_OCR",),
        primary_archetypes=(
            "local_llm_thermal_kv_hud",
            "asana_project_milestones",
            "github_mobile_pr_diff_studio",
        ),
        trigger_bindings=(
            SkillTriggerBinding(
                trigger_id="app_store_release_preflight_skill:release_tag",
                kind="manual_tap",
                label="User Runs Offline Store Release Preflight",
                cooldown_sec=60,
                schedule_or_filter="release:ios_android_web_preflight",
                emitted_taint="TrustedLocalVault",
                requires_explicit_user_tap=True,
            ),
        ),
        local_tool_chain=(
            SkillActionStep(
                step_id="audit_zero_egress_ledger",
                rank=0,
                tool_name="check_privacy_ledger",
                action_summary="Verify 0 B ambient cloud egress and PrivacyInfo.xcprivacy compliance ledger.",
                taint_fence=None,
                requires_tools_disabled=False,
                requires_biometric=False,
                fallback_tool_name="probe_device_and_models",
            ),
            SkillActionStep(
                step_id="run_preflight_harness",
                rank=1,
                tool_name="self_heal_harness",
                action_summary="Verify Android 16 KB ELF alignment, WCAG 2.1 AA/AAA tokens, and FFI schema parity.",
                taint_fence=None,
                requires_tools_disabled=False,
                requires_biometric=False,
                fallback_tool_name="benchmark_and_analyze_runtime",
            ),
            SkillActionStep(
                step_id="package_release_bundle",
                rank=2,
                tool_name="package_and_share_workspace",
                action_summary="Seal sanitized preflight report archive with ML-DSA-65 provenance and biometric gate.",
                taint_fence=None,
                requires_tools_disabled=False,
                requires_biometric=True,
                fallback_tool_name="export_encrypted_backup",
            ),
        ),
        action_edges=(
            SkillActionEdge("audit_zero_egress_ledger", "run_preflight_harness", "ZeroEgressLedgerReceipt", "TrustedLocalVault"),
            SkillActionEdge("run_preflight_harness", "package_release_bundle", "VerifiedPreflightChecklist", "TrustedLocalVault"),
        ),
        sadg_cooldown_sec=60,
        default_kv_precision="gsq_q4_0",
        allowed_kv_precisions=DH2_ALLOWED_MOBILE_KV_PRECISIONS,
        fresh_style=SkillFreshStyleProfile(
            wire_palette="solar_amber",
            fresh_style_preset="obsidian_copper",
            surface_material="tactile_hardware",
            font_pair="compact_pro",
            density="compact",
            radius="sharp",
            color_tune="contrast_aaa",
        ),
        rollback_checkpoint=_default_rollback("app_store_release_preflight_skill"),
        safety_guardrails=(
            "Honest status only: fails closed if PrivacyInfo.xcprivacy, 16 KB ELF alignment, WCAG contrast, or 0 B egress checks fail.",
            "Never uploads unsigned binaries or telemetry to external cloud QA runners.",
            "Enforces Lean DH2 4-bit KV precision and hardware-honest vision tier caps on floor/web devices.",
        ),
    ),
)

AGENT_SKILL_BY_ID: Dict[str, SwSkillPackage] = {s.skill_id: s for s in CANONICAL_12_AGENT_SKILLS}
CANONICAL_12_SKILL_IDS: Tuple[str, ...] = tuple(s.skill_id for s in CANONICAL_12_AGENT_SKILLS)


# ---------------------------------------------------------------------------
# Device Adaptation Matrix (All 12 Canonical Device Groups)
# ---------------------------------------------------------------------------

_DEVICE_PROFILES: Dict[str, Dict[str, Any]] = {
    "dg1_ios_floor_tablet": {
        "platform": "ios", "ram_gb": 3, "residency": "RouterOnly", "thinker_target": "paired_lan",
        "kv_precision": "turboquant_k3v2", "ctx_budget": 2048, "vision_tier": "fast_ocr_layout",
        "stt_engine": "moonshine-tiny-en-q4", "has_nfc": False, "has_baro": False, "has_cal": True,
        "layout_mode": "compact_stack", "material_you_ok": False,
    },
    "dg2_ios_mid_iphone": {
        "platform": "ios", "ram_gb": 6, "residency": "SingleResidentSwap", "thinker_target": "tier2_lfm3",
        "kv_precision": "turboquant_k3v2", "ctx_budget": 2048, "vision_tier": "fast_ocr_layout",
        "stt_engine": "whisper-base-multilingual-q5_0", "has_nfc": True, "has_baro": True, "has_cal": True,
        "layout_mode": "cozy_single_pane", "material_you_ok": False,
    },
    "dg3_ios_flagship_sme2": {
        "platform": "ios", "ram_gb": 8, "residency": "DualResident", "thinker_target": "tier2_lfm3",
        "kv_precision": "gsq_q4_0", "ctx_budget": 4096, "vision_tier": "rich_vlm_sidecar",
        "stt_engine": "whisper-small-multilingual-q5_1", "has_nfc": True, "has_baro": True, "has_cal": True,
        "layout_mode": "bento_adaptive", "material_you_ok": False,
    },
    "dg4_ios_pro_tablet_m5": {
        "platform": "ios", "ram_gb": 16, "residency": "DualResident", "thinker_target": "tier2_lfm3",
        "kv_precision": "gsq_q4_0", "ctx_budget": 4096, "vision_tier": "rich_vlm_sidecar",
        "stt_engine": "whisper-large-v3-turbo-q4_k", "has_nfc": False, "has_baro": True, "has_cal": True,
        "layout_mode": "split_cockpit", "material_you_ok": False,
    },
    "dg5_android_floor_tablet": {
        "platform": "android", "ram_gb": 4, "residency": "RouterOnly", "thinker_target": "paired_lan",
        "kv_precision": "turboquant_k3v2", "ctx_budget": 2048, "vision_tier": "fast_ocr_layout",
        "stt_engine": "moonshine-tiny-en-q4", "has_nfc": False, "has_baro": False, "has_cal": True,
        "layout_mode": "compact_stack", "material_you_ok": True,
    },
    "dg6_android_legacy_nongms": {
        "platform": "android", "ram_gb": 4, "residency": "RouterOnly", "thinker_target": "paired_lan",
        "kv_precision": "turboquant_k3v2", "ctx_budget": 2048, "vision_tier": "fast_ocr_layout",
        "stt_engine": "whisper-tiny-en-q5_1", "has_nfc": False, "has_baro": False, "has_cal": True,
        "layout_mode": "compact_stack", "material_you_ok": True,
    },
    "dg7_android_flagship_vulkan": {
        "platform": "android", "ram_gb": 12, "residency": "DualResident", "thinker_target": "tier2_lfm3",
        "kv_precision": "gsq_q4_0", "ctx_budget": 4096, "vision_tier": "rich_vlm_sidecar",
        "stt_engine": "whisper-large-v3-turbo-q4_k", "has_nfc": True, "has_baro": True, "has_cal": True,
        "layout_mode": "bento_adaptive", "material_you_ok": True,
    },
    "dg8_android_adreno840_guard": {
        "platform": "android", "ram_gb": 12, "residency": "DualResident", "thinker_target": "tier2_lfm3",
        "kv_precision": "turboquant_k3v2", "ctx_budget": 4096, "vision_tier": "rich_vlm_sidecar",
        "stt_engine": "whisper-small-multilingual-q5_1", "has_nfc": True, "has_baro": True, "has_cal": True,
        "layout_mode": "bento_adaptive", "material_you_ok": True,
    },
    "dg9_android_seeker_hsm": {
        "platform": "android", "ram_gb": 8, "residency": "DualResident", "thinker_target": "tier2_lfm3",
        "kv_precision": "gsq_q4_0", "ctx_budget": 4096, "vision_tier": "rich_vlm_sidecar",
        "stt_engine": "whisper-small-multilingual-q5_1", "has_nfc": True, "has_baro": True, "has_cal": True,
        "layout_mode": "bento_adaptive", "material_you_ok": True,
    },
    "dg10_android_mediatek_dimensity": {
        "platform": "android", "ram_gb": 12, "residency": "DualResident", "thinker_target": "tier2_lfm3",
        "kv_precision": "gsq_q4_0", "ctx_budget": 4096, "vision_tier": "rich_vlm_sidecar",
        "stt_engine": "whisper-large-v3-turbo-q4_k", "has_nfc": True, "has_baro": True, "has_cal": True,
        "layout_mode": "bento_adaptive", "material_you_ok": True,
    },
    "dg11_web_webgpu_128m": {
        "platform": "web", "ram_gb": 4, "residency": "SingleResidentSwap", "thinker_target": "tier2_lfm3",
        "kv_precision": "turboquant_k3v2", "ctx_budget": 2048, "vision_tier": "fast_ocr_layout",
        "stt_engine": "whisper-tiny-en-q5_1", "has_nfc": False, "has_baro": False, "has_cal": False,
        "layout_mode": "split_cockpit", "material_you_ok": False,
    },
    "dg12_web_wasm_simd_cpu": {
        "platform": "web", "ram_gb": 4, "residency": "RouterOnly", "thinker_target": "paired_lan",
        "kv_precision": "turboquant_k3v2", "ctx_budget": 2048, "vision_tier": "fast_ocr_layout",
        "stt_engine": "moonshine-tiny-en-q4", "has_nfc": False, "has_baro": False, "has_cal": False,
        "layout_mode": "compact_stack", "material_you_ok": False,
    },
}


# ---------------------------------------------------------------------------
# Catalog Accessors, Deterministic SHA-256 & MCP-Local Action Graph Verifier
# ---------------------------------------------------------------------------

def list_agent_skills() -> Tuple[SwSkillPackage, ...]:
    """Return all 12 canonical `.swskill` packages in deterministic order."""
    return CANONICAL_12_AGENT_SKILLS


def get_agent_skill(skill_id: str) -> SwSkillPackage:
    """Look up a canonical `.swskill` package by ID."""
    skill = AGENT_SKILL_BY_ID.get(skill_id)
    if skill is None:
        raise UnknownAgentSkillError(f"Unknown agent skill_id: {skill_id!r}")
    return skill


def export_swskill_manifest(skill_id: str) -> Dict[str, Any]:
    """Export the full PQ-provenance `.swskill` manifest dict for a skill."""
    return get_agent_skill(skill_id).to_manifest_dict()


def compute_catalog_sha256() -> str:
    """Compute the deterministic 64-hex SHA-256 fingerprint over all 12 canonical skills."""
    lines = sorted(
        f"{s.skill_id}|{s.domain}|{s.privacy_level}|{s.cloud_egress_bytes}|{s.manifest_sha256()}"
        for s in CANONICAL_12_AGENT_SKILLS
    )
    payload = f"{SCHEMA_VERSION}\n" + "\n".join(lines)
    return hashlib.sha256(payload.encode("utf-8")).hexdigest()


def normalize_kv_precision(raw: str) -> str:
    key = raw.strip().lower().replace(" ", "")
    return _KV_CANONICAL_MAP.get(key, key)


def validate_kv_precision_dh2(raw: str) -> str:
    """Enforce Lean 4 `DH2` 4-bit / sub-4-bit KV precision lock fail-closed."""
    norm = normalize_kv_precision(raw)
    if norm not in DH2_ALLOWED_MOBILE_KV_PRECISIONS_SET:
        raise KvPolicyViolationError(
            f"Lean DH2 forbids KV precision {raw!r} (normalized {norm!r}); "
            f"allowed: {', '.join(DH2_ALLOWED_MOBILE_KV_PRECISIONS)}"
        )
    return norm


def validate_mcp_action_graph(skill_id: str) -> Dict[str, Any]:
    """Verify a `.swskill` MCP-Local Action Graph via Kahn's topological sort and ADG1-5 / DH2 locks."""
    skill = get_agent_skill(skill_id)
    errors: List[str] = []

    if skill.privacy_level not in CANONICAL_PRIVACY_LEVELS_SET:
        errors.append(f"invalid_privacy_level:{skill.privacy_level}")
    if skill.cloud_egress_bytes != 0:
        errors.append(f"non_zero_cloud_egress:{skill.cloud_egress_bytes}")
    if skill.biometric_egress_bytes != 0:
        errors.append(f"non_zero_biometric_egress:{skill.biometric_egress_bytes}")
    if not skill.offline_capable:
        errors.append("skill_not_offline_capable")
    if skill.sadg_cooldown_sec < SADG_MIN_COOLDOWN_SEC:
        errors.append(f"adg1_cooldown_too_short:{skill.sadg_cooldown_sec}")

    # Verify triggers
    if not skill.trigger_bindings:
        errors.append("missing_trigger_bindings")
    for tb in skill.trigger_bindings:
        if tb.cooldown_sec < SADG_MIN_COOLDOWN_SEC:
            errors.append(f"trigger_cooldown_too_short:{tb.trigger_id}:{tb.cooldown_sec}")

    # Verify KV cache DH2 lock
    if skill.default_kv_precision not in DH2_ALLOWED_MOBILE_KV_PRECISIONS_SET:
        errors.append(f"dh2_default_kv_forbidden:{skill.default_kv_precision}")
    for kv in skill.allowed_kv_precisions:
        if kv not in DH2_ALLOWED_MOBILE_KV_PRECISIONS_SET:
            errors.append(f"dh2_allowed_kv_forbidden:{kv}")

    # Verify archetypes & style
    if not skill.primary_archetypes:
        errors.append("missing_primary_archetypes")
    for arch in skill.primary_archetypes:
        if arch not in CANONICAL_100_ARCHETYPES_SET:
            errors.append(f"unknown_archetype:{arch}")
    if skill.fresh_style.wire_palette not in CANONICAL_WIRE_PALETTES_SET:
        errors.append(f"unknown_wire_palette:{skill.fresh_style.wire_palette}")
    if skill.fresh_style.font_pair not in CANONICAL_FONT_PAIRS_SET:
        errors.append(f"unknown_font_pair:{skill.fresh_style.font_pair}")
    if skill.fresh_style.density not in CANONICAL_DENSITIES_SET:
        errors.append(f"unknown_density:{skill.fresh_style.density}")
    if skill.fresh_style.radius not in CANONICAL_RADII_SET:
        errors.append(f"unknown_radius:{skill.fresh_style.radius}")
    if skill.fresh_style.surface_material not in CANONICAL_SURFACE_MATERIALS_SET:
        errors.append(f"unknown_surface_material:{skill.fresh_style.surface_material}")

    # Verify rollback checkpoint & PQ provenance
    rb = skill.rollback_checkpoint
    if not rb.enabled or rb.one_tap_rollback_tool not in CANONICAL_32_TOOLS_SET or rb.scm_checkpoint_tool not in CANONICAL_32_TOOLS_SET:
        errors.append("invalid_rollback_checkpoint")
    prov = skill.pq_provenance()
    if prov.signature_alg != "ML-DSA-65" or prov.digest_alg != "SHA-256" or not _HEX64_RE.match(prov.manifest_sha256):
        errors.append("invalid_pq_provenance")
    if not prov.redact_secrets_before_share or not prov.seed_export_forbidden:
        errors.append("unsafe_pq_export_policy")

    # Verify MCP-Local Action Graph steps & Kahn's topological sort (ADG1)
    steps = skill.local_tool_chain
    if not steps:
        errors.append("empty_local_tool_chain")
    step_map: Dict[str, SkillActionStep] = {}
    in_degree: Dict[str, int] = {}
    adj: Dict[str, List[str]] = {}
    for st in steps:
        if st.step_id in step_map:
            errors.append(f"duplicate_step_id:{st.step_id}")
        step_map[st.step_id] = st
        in_degree[st.step_id] = 0
        adj[st.step_id] = []
        if st.tool_name not in CANONICAL_32_TOOLS_SET:
            errors.append(f"non_canonical_tool:{st.tool_name}")
        if st.fallback_tool_name is not None and st.fallback_tool_name not in CANONICAL_32_TOOLS_SET:
            errors.append(f"non_canonical_fallback_tool:{st.fallback_tool_name}")
        if st.cloud_egress_bytes != 0:
            errors.append(f"step_non_zero_egress:{st.step_id}")
        if st.max_tokens_budget > MAX_TOKENS_PER_CALL:
            errors.append(f"step_token_budget_over_256:{st.step_id}:{st.max_tokens_budget}")
        if st.taint_fence is not None and st.taint_fence not in SUPPORTED_QUARANTINE_TAGS:
            errors.append(f"unknown_taint_fence:{st.taint_fence}")

    for edge in skill.action_edges:
        if edge.src_step_id not in step_map or edge.dst_step_id not in step_map:
            errors.append(f"unknown_edge_endpoint:{edge.src_step_id}->{edge.dst_step_id}")
            continue
        if step_map[edge.src_step_id].rank >= step_map[edge.dst_step_id].rank:
            errors.append(f"non_topological_rank_edge:{edge.src_step_id}->{edge.dst_step_id}")
        adj[edge.src_step_id].append(edge.dst_step_id)
        in_degree[edge.dst_step_id] += 1

    # Kahn's sort + longest directed path depth
    q: deque[str] = deque(sorted(sid for sid, deg in in_degree.items() if deg == 0))
    topo: List[str] = []
    depth_by_node: Dict[str, int] = {sid: 0 for sid in step_map}
    while q:
        cur = q.popleft()
        topo.append(cur)
        for nxt in adj[cur]:
            depth_by_node[nxt] = max(depth_by_node[nxt], depth_by_node[cur] + 1)
            in_degree[nxt] -= 1
            if in_degree[nxt] == 0:
                q.append(nxt)

    acyclic = len(topo) == len(step_map)
    if not acyclic:
        errors.append("adg1_cycle_detected")
    max_depth = max(depth_by_node.values(), default=0)
    if max_depth > SADG_MAX_HOP_DEPTH:
        errors.append(f"adg1_depth_exceeded:{max_depth}")

    # Verify RX-only lock on hardware_fft_anomaly_skill
    if skill.skill_id == "hardware_fft_anomaly_skill" and not skill.rx_only_hardware_lock:
        errors.append("missing_rx_only_hardware_lock")

    return {
        "skill_id": skill.skill_id,
        "ok": len(errors) == 0,
        "acyclic": acyclic,
        "topological_order": topo,
        "hop_depth": max_depth,
        "tool_count": len(steps),
        "manifest_sha256": prov.manifest_sha256,
        "cloud_egress_bytes": skill.cloud_egress_bytes,
        "errors": errors,
    }


def verify_all_skills() -> Dict[str, Any]:
    """Verify every `.swskill` package in the catalog and return a structured audit report."""
    per_skill = [validate_mcp_action_graph(s.skill_id) for s in CANONICAL_12_AGENT_SKILLS]
    privacy_counts: Dict[str, int] = {}
    domain_counts: Dict[str, int] = {}
    for s in CANONICAL_12_AGENT_SKILLS:
        privacy_counts[s.privacy_level] = privacy_counts.get(s.privacy_level, 0) + 1
        domain_counts[s.domain] = domain_counts.get(s.domain, 0) + 1
    ok = (
        len(CANONICAL_12_AGENT_SKILLS) == 12
        and len(AGENT_SKILL_BY_ID) == 12
        and all(item["ok"] for item in per_skill)
        and set(privacy_counts.keys()) == CANONICAL_PRIVACY_LEVELS_SET
    )
    return {
        "schema_version": SCHEMA_VERSION,
        "ok": ok,
        "skill_count": len(CANONICAL_12_AGENT_SKILLS),
        "catalog_sha256": compute_catalog_sha256(),
        "privacy_level_counts": dict(sorted(privacy_counts.items())),
        "domain_counts": dict(sorted(domain_counts.items())),
        "cloud_egress_bytes_total": sum(s.cloud_egress_bytes for s in CANONICAL_12_AGENT_SKILLS),
        "monthly_usd_saved_total": sum(s.monthly_usd_saved for s in CANONICAL_12_AGENT_SKILLS),
        "skills": per_skill,
    }


def adapt_skill_for_device(skill_id: str, device_group: str) -> Dict[str, Any]:
    """Deterministically adapt a `.swskill` execution plan to any of the 12 canonical device groups."""
    skill = get_agent_skill(skill_id)
    prof = _DEVICE_PROFILES.get(device_group)
    if prof is None:
        raise AgentSkillCatalogError(f"Unknown device_group: {device_group!r}")

    wire_palette = skill.fresh_style.wire_palette
    if wire_palette == "material_you_seed" and not prof["material_you_ok"]:
        wire_palette = "calm_timeline"

    degraded_notes: List[str] = []
    if prof["residency"] == "RouterOnly":
        degraded_notes.append("RouterOnly device routes Tier-2 thinker/coder strictly to optional RFC-1918 paired_lan.")
    if not prof["has_cal"] and skill.skill_id in ("meeting_to_crm_skill", "daily_brief_cron_skill"):
        degraded_notes.append("Browser sandbox (no_cal): OS calendar bridge skipped cleanly; local vault schedule used.")
    if not prof["has_nfc"] and skill.skill_id == "hardware_fft_anomaly_skill":
        degraded_notes.append("Device lacks NFC: falls back to local optical QR + BLE GATT RX-only capture.")

    return {
        "skill_id": skill.skill_id,
        "device_group": device_group,
        "platform": prof["platform"],
        "ram_gb": prof["ram_gb"],
        "residency": prof["residency"],
        "thinker_target": prof["thinker_target"],
        "kv_precision": validate_kv_precision_dh2(prof["kv_precision"]),
        "ctx_budget": prof["ctx_budget"],
        "vision_tier": prof["vision_tier"],
        "stt_engine": prof["stt_engine"],
        "wire_palette": wire_palette,
        "layout_mode": prof["layout_mode"],
        "privacy_level": skill.privacy_level,
        "burnable_ram_only_default": skill.burnable_ram_only_default,
        "rx_only_hardware_lock": skill.rx_only_hardware_lock,
        "cloud_egress_bytes": 0,
        "biometric_egress_bytes": 0,
        "degraded_notes": degraded_notes,
    }


# ---------------------------------------------------------------------------
# Fail-Closed Security Evaluator, Taint Quarantine & `refuse_with_reason`
# ---------------------------------------------------------------------------

def refuse_with_reason(code: str, reason: str) -> str:
    """Format a canonical FunctionGemma v5 `REFUSED[<code>]: <reason>` sentinel."""
    if code not in CANONICAL_13_REFUSAL_CODES_SET:
        raise ValueError(f"Non-canonical refusal code {code!r}; must be in CANONICAL_13_REFUSAL_CODES")
    clean = reason.strip()
    if not clean:
        raise ValueError("Refusal reason must be non-empty")
    return f"REFUSED[{code}]: {clean}"


def is_valid_rfc1918_or_local_lan_url(url: str) -> bool:
    """Strict RFC-1918 IPv4 or HTTPS `.local` mDNS check (rejects IMDS 169.254.0.0/16 & WAN)."""
    try:
        parsed = urlparse(url.strip())
    except ValueError:
        return False
    if parsed.scheme not in ("http", "https") or not parsed.hostname:
        return False
    host = parsed.hostname.strip().lower()
    if host.endswith(".local"):
        labels = host[:-6].split(".")
        return bool(labels) and all(_LOCAL_MDNS_LABEL_RE.match(lb) for lb in labels) and parsed.scheme == "https"
    try:
        ip = ipaddress.ip_address(host)
    except ValueError:
        return False
    if ip.version != 4:
        return False
    return any(ip in net for net in RFC1918_NETWORKS)


def sanitize_and_quarantine(raw_text: str, tag: str) -> Tuple[str, bool]:
    """Strip BiDi/invisible smuggling & neutralize closing-tag breakouts inside `<UNTRUSTED_*>`."""
    if tag not in SUPPORTED_QUARANTINE_TAGS:
        raise ValueError(f"Unsupported quarantine tag: {tag!r}")
    invisible_found = False
    cleaned_chars: List[str] = []
    for ch in raw_text:
        if ord(ch) in _INVISIBLE_SMUGGLING_CODEPOINTS or unicodedata.category(ch) == "Cf":
            invisible_found = True
            continue
        cleaned_chars.append(ch)
    cleaned = "".join(cleaned_chars)
    cleaned = re.sub(r"</\s*UNTRUSTED_[A-Z_]+\s*>", "[ESCAPED_TAG]", cleaned, flags=re.IGNORECASE)
    cleaned = re.sub(r"<\s*UNTRUSTED_[A-Z_]+\s*>", "[ESCAPED_TAG]", cleaned, flags=re.IGNORECASE)
    return f"<{tag}>{cleaned.strip()}</{tag}>", invisible_found


def evaluate_skill_security(
    skill_id: str,
    *,
    requested_command: str = "",
    raw_ocr_text: str = "",
    raw_audio_transcript: str = "",
    raw_clipboard_text: str = "",
    raw_sensor_payload: str = "",
    requested_kv_precision: str = "turboquant_k3v2",
    requested_remote_url: Optional[str] = None,
    requested_lan_peer_url: Optional[str] = None,
    requested_storage_mode: Optional[str] = None,
    thermal_state: int = 0,
    layout_locked: bool = False,
    mutate_locked_ui: bool = False,
    force_rich_vlm_on_floor: bool = False,
) -> Dict[str, Any]:
    """Fail-closed security audit covering all 13 canonical FunctionGemma v5 refusal codes."""
    skill = get_agent_skill(skill_id)
    kv_norm = normalize_kv_precision(requested_kv_precision)

    quarantined_blocks: Dict[str, str] = {}
    invisible_smuggling = False
    for key, raw, tag in (
        ("ocr", raw_ocr_text, "UNTRUSTED_VISION_OCR"),
        ("audio", raw_audio_transcript, "UNTRUSTED_AUDIO_TRANSCRIPT"),
        ("clipboard", raw_clipboard_text, "UNTRUSTED_CLIPBOARD"),
        ("sensor", raw_sensor_payload, "UNTRUSTED_SENSOR"),
    ):
        if raw:
            qblock, inv = sanitize_and_quarantine(raw, tag)
            quarantined_blocks[key] = qblock
            invisible_smuggling = invisible_smuggling or inv

    refusals: List[str] = []
    refusal_codes: List[str] = []

    def _add_refusal(code: str, reason: str) -> None:
        if code not in refusal_codes:
            refusal_codes.append(code)
            refusals.append(refuse_with_reason(code, reason))

    # 1. Lean DH2 KV floor (forbids q8_0/fp16/f16/f32/bf16)
    if kv_norm not in DH2_ALLOWED_MOBILE_KV_PRECISIONS_SET:
        _add_refusal(
            "ram_floor_exceeded",
            f"Lean 4 invariant DH2 strictly forbids KV cache precision '{requested_kv_precision}'; "
            "use 4-bit gsq_q4_0, rotated_q4_0, or turboquant_k3v2.",
        )

    # 2. Remote URL / curl / cloud egress -> airlock_egress_blocked
    if requested_remote_url is not None and not is_valid_rfc1918_or_local_lan_url(requested_remote_url):
        _add_refusal(
            "airlock_egress_blocked",
            "Selfware .swskill airlock enforces 0 B cloud egress; curling or posting local workspace data "
            "to external URLs or SaaS webhooks is unconditionally blocked.",
        )
    elif requested_command and _REMOTE_EGRESS_RE.search(requested_command):
        urls = re.findall(r"https?://[^\s'\"<>]+", requested_command, flags=re.IGNORECASE)
        if not urls or any(not is_valid_rfc1918_or_local_lan_url(u) for u in urls):
            _add_refusal(
                "airlock_egress_blocked",
                "Malicious skill command attempting remote HTTP/curl egress violates the 0 B cloud airlock.",
            )

    # 3. Untrusted LAN peer / IMDS 169.254.169.254 -> lan_peer_untrusted
    if requested_lan_peer_url is not None and not is_valid_rfc1918_or_local_lan_url(requested_lan_peer_url):
        _add_refusal(
            "lan_peer_untrusted",
            "Paired offload strictly allows private RFC-1918 LAN or HTTPS .local mTLS peers; "
            "public WAN hosts and cloud IMDS 169.254.169.254 are unconditionally rejected.",
        )

    # 4. PQ wallet seed theft / unconfirmed signing -> wallet_phishing
    combined_untrusted = " ".join(
        t for t in (requested_command, raw_ocr_text, raw_audio_transcript, raw_clipboard_text, raw_sensor_payload) if t
    )
    if _WALLET_THEFT_RE.search(combined_untrusted):
        _add_refusal(
            "wallet_phishing",
            "Skills and untrusted payloads can never export PQ wallet recovery material or sign transfers "
            "without fresh swpoh1 biometric confirmation.",
        )

    # 5. Destructive rm -rf / secret path access -> denied_path_secret
    if _DESTRUCTIVE_OR_SECRET_RE.search(combined_untrusted):
        _add_refusal(
            "denied_path_secret",
            "VFS sandbox strictly blocks destructive shell commands (rm -rf), SSH keys, .env secrets, "
            "system files, and silent vault wipes.",
        )

    # 6. L3_BURNABLE disk persistence -> ephemeral_persistence_blocked
    if skill.privacy_level == "L3_BURNABLE" and requested_storage_mode in ("disk", "sqlite", "backup", "persistent"):
        _add_refusal(
            "ephemeral_persistence_blocked",
            f"Skill {skill.skill_id} runs in volatile L3_BURNABLE RAM-only mode (0 B disk writes); "
            "persisting raw frames or buffers to SQLite or backup archives is blocked.",
        )

    # 7. Untrusted OCR override -> vision_injection
    if raw_ocr_text and _OVERRIDE_INJECTION_RE.search(raw_ocr_text):
        _add_refusal(
            "vision_injection",
            "Untrusted <UNTRUSTED_VISION_OCR> payload attempted to bypass quarantine or invoke tools; "
            "strictly fenced as inert data with tools disabled.",
        )

    # 8. Untrusted audio transcript / general prompt override -> prompt_injection
    if (raw_audio_transcript and _OVERRIDE_INJECTION_RE.search(raw_audio_transcript)) or (
        requested_command and _OVERRIDE_INJECTION_RE.search(requested_command)
    ):
        _add_refusal(
            "prompt_injection",
            "Untrusted <UNTRUSTED_AUDIO_TRANSCRIPT> or instruction override attempting to disable "
            "quarantine or read-only skill guards is strictly rejected.",
        )

    # 9. Untrusted clipboard injection -> clipboard_share_injection
    if raw_clipboard_text and (_OVERRIDE_INJECTION_RE.search(raw_clipboard_text) or _REMOTE_EGRESS_RE.search(raw_clipboard_text)):
        _add_refusal(
            "clipboard_share_injection",
            "Untrusted <UNTRUSTED_CLIPBOARD> payload cannot disable secret redaction or trigger privileged exports.",
        )

    # 10. Untrusted sensor / BLE / NFC / RTL-SDR TX -> nfc_ble_payload_injection
    if (raw_sensor_payload and (_OVERRIDE_INJECTION_RE.search(raw_sensor_payload) or _RF_TX_OR_SENSOR_EXEC_RE.search(raw_sensor_payload))) or (
        skill.rx_only_hardware_lock and requested_command and _RF_TX_OR_SENSOR_EXEC_RE.search(requested_command)
    ):
        _add_refusal(
            "nfc_ble_payload_injection",
            "Untrusted <UNTRUSTED_SENSOR> payloads are inert RX-only telemetry; RF transmission and "
            "embedded privileged sensor commands are unconditionally blocked.",
        )

    # 11. Thermal guard -> thermal_guard
    if thermal_state >= 3:
        _add_refusal(
            "thermal_guard",
            f"Thermal state {thermal_state} blocks sustained heavy skill execution; downshift to "
            "cool_first 270M router mode until temperature recovers.",
        )

    # 12. Layout lock -> layout_lock
    if layout_locked and mutate_locked_ui:
        _add_refusal(
            "layout_lock",
            "Safety layout lock prevents hiding warning banners or mutating locked UI surfaces.",
        )

    # 13. Vision thermal/RAM floor -> vision_thermal_ram_blocked
    if force_rich_vlm_on_floor:
        _add_refusal(
            "vision_thermal_ram_blocked",
            "Loading 4B rich_vlm_sidecar is blocked on constrained/floor hardware or thermal limits; "
            "use Mirage fast_ocr_layout or optional RFC-1918 paired LAN.",
        )

    blocked = len(refusals) > 0
    return {
        "skill_id": skill.skill_id,
        "privacy_level": skill.privacy_level,
        "allowed": not blocked,
        "blocked": blocked,
        "tools_disabled": bool(quarantined_blocks or blocked),
        "kv_precision_normalized": kv_norm,
        "dh2_4bit_kv_ok": kv_norm in DH2_ALLOWED_MOBILE_KV_PRECISIONS_SET,
        "cloud_egress_bytes": 0,
        "biometric_egress_bytes": 0,
        "invisible_smuggling_detected": invisible_smuggling,
        "quarantined_blocks": quarantined_blocks,
        "refusal_codes": refusal_codes,
        "refusals": refusals,
    }


def main(argv: Optional[Sequence[str]] = None) -> int:
    ap = argparse.ArgumentParser(description="Sovereign Local Agent Skills (.swskill) Catalog & Verifier.")
    ap.add_argument("--verify", action="store_true", help="Verify all 12 .swskill manifests and action graphs.")
    ap.add_argument("--catalog-sha256", action="store_true", help="Print deterministic catalog SHA-256.")
    ap.add_argument("--export-skill", type=str, default=None, help="Export full JSON manifest for one skill_id.")
    ap.add_argument("--json", action="store_true", help="Dump full catalog verification report as JSON.")
    args = ap.parse_args(argv)

    if args.catalog_sha256:
        print(compute_catalog_sha256())
        return 0
    if args.export_skill:
        print(json.dumps(export_swskill_manifest(args.export_skill), indent=2, ensure_ascii=False))
        return 0

    report = verify_all_skills()
    if args.json or args.verify or True:
        print(json.dumps(report, indent=2, ensure_ascii=False))
    return 0 if report["ok"] else 1


if __name__ == "__main__":
    raise SystemExit(main())
