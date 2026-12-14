#!/usr/bin/env python3
"""High-Impact Sovereign SaaS & Frontier Agentic Cowork Replacement Catalog (16 Programs).

100% Python 3.9+ standard-library only (hermetic bare-venv & CI safe; zero GPU required).

Implements:
  1. Exact 16 Canonical Sovereign SaaS & Agentic Cowork Replacement Programs across 4 domains:
       - Agentic Cowork & Knowledge (4):
           cowork_local_doc_and_sheet_analyst, sovereign_meeting_scribe_and_router,
           deep_research_dossier_and_citation_vault, executive_chief_of_staff_daily_brief
       - Revenue, CRM, Finance & Customer Ops (4):
           personal_and_smb_crm_deal_room, support_ticket_and_customer_ops_triage,
           financial_close_expense_and_invoice_ops, marketing_campaign_and_content_studio
       - Engineering, Workflows, Roadmap & Field Ops (4):
           local_code_and_microapp_vibecoder, zero_cloud_workflow_and_webhook_studio,
           product_roadmap_sprint_and_pr_cockpit, field_service_and_inventory_ops_suite
       - Compliance, HR, Private Vault & On-Device Skills (4):
           contract_invoice_and_compliance_redliner, hr_recruiting_and_interview_scorecard,
           legal_medical_and_tax_private_vault, on_device_agent_skills_and_mcp_builder
  2. Fresh Style Genome System:
       - 16 WCAG 2.1 AA/AAA verified palettes (10 canonical wire `PalettePreset`s + 6 fresh
         studio palettes: `nordic_frost`, `obsidian_copper`, `botanical_sage`, `studio_indigo`,
         `sunlight_field_aaa`, `ivory_editorial`), each carrying an explicit wire fallback into
         Rust `selfware_ui_oracle`.
       - 6 Surface Materials (`frosted_glass`, `swiss_hairline`, `warm_matte_paper`,
         `oled_obsidian`, `tactile_soft_clay`, `high_contrast_sunlight`).
       - 4 Named Workspace Style Presets (Executive Nordic Frost, Financial Swiss Hairline,
         Creative Warm Paper, Field Service High-Legibility Sunlight).
  3. Deterministic 12-Device-Group Hardware Adaptation (`adapt_program_for_device`):
       - 2-4 GB floor/legacy devices -> Compact Stack + 4-bit KV (`turboquant_k3v2`) +
         Moonshine Tiny / Whisper Tiny local PCM + Mirage Fast OCR + optional RFC-1918 LAN.
       - 8-16 GB flagship phones/tablets -> Bento Split Cockpit + Whisper Base/Small local STT +
         LFM3 local coder/thinker (`gsq_q4_0` / `turboquant_k3v2`) + optional Rich VLM.
  4. Fail-Closed Sovereign Safety & Taint Quarantine Evaluator (`evaluate_cowork_safety`):
       - Wraps OCR in `<UNTRUSTED_VISION_OCR>` and local STT in `<UNTRUSTED_AUDIO_TRANSCRIPT>`,
         neutralizes fence breakouts & BiDi smuggling, enforces Lean 4 `DH2` 4-bit KV floor
         (rejecting `q8_0`/`f16`/`f32`/`fp16`), enforces `L3_BURNABLE` 0 B disk persistence lock,
         blocks external SaaS webhooks / cloud APIs (`0 B` cloud egress), and formats canonical
         `REFUSED[<code>]: <reason>` policy receipts across all 13 canonical refusal codes.
  5. Deterministic Cross-Platform SHA-256 Catalog Fingerprint:
       - `sha256("\\n".join(sorted(f"{id}|{category}|{privacy_tier}|{monthly_usd_saved}")))`
"""

from __future__ import annotations

import argparse
from dataclasses import dataclass
import hashlib
import ipaddress
import json
import re
import sys
import unicodedata
from typing import Any, Dict, List, Mapping, Optional, Sequence, Tuple
from urllib.parse import urlparse


SCHEMA_VERSION = "selfware-saas-cowork-replacement-catalog/1.0"

# Canonical privacy tiers
CANONICAL_PRIVACY_TIERS: Tuple[str, ...] = ("L1", "L2", "L3_BURNABLE")
CANONICAL_PRIVACY_TIERS_SET = frozenset(CANONICAL_PRIVACY_TIERS)

# Canonical local capability flags
CANONICAL_LOCAL_CAPABILITIES: Tuple[str, ...] = (
    "offline_stt",
    "mirage_ui_ocr",
    "sadg_automation",
    "canonical_md_vault",
    "pq_signed_export",
    "lan_mtls_optional",
)
CANONICAL_LOCAL_CAPABILITIES_SET = frozenset(CANONICAL_LOCAL_CAPABILITIES)

# Canonical 4 categories (4 programs each = 16)
ALLOWED_CATEGORIES: Tuple[str, ...] = (
    "agentic_cowork_knowledge",
    "revenue_crm_customer_ops",
    "engineering_automation_field",
    "compliance_hr_sovereign_vault",
)
CATEGORY_LABELS: Dict[str, str] = {
    "agentic_cowork_knowledge": "Agentic Cowork & Executive Knowledge",
    "revenue_crm_customer_ops": "Revenue, CRM, Finance & Customer Ops",
    "engineering_automation_field": "Engineering, Workflows, Roadmap & Field Ops",
    "compliance_hr_sovereign_vault": "Compliance, HR, Sovereign Vault & Agent Skills",
}

# Canonical 13 FunctionGemma v5 safety refusal codes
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

# Lean 4 DH2 strict mobile 4-bit / sub-4-bit KV precision floor
DH2_ALLOWED_MOBILE_KV_PRECISIONS: Tuple[str, ...] = (
    "turboquant_k3v2",
    "gsq_q4_0",
    "rotated_q4_0",
)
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

# Strict RFC-1918 IPv4 networks (explicitly excluding 169.254.0.0/16 IMDS & loopback)
RFC1918_NETWORKS: Tuple[ipaddress.IPv4Network, ...] = (
    ipaddress.IPv4Network("10.0.0.0/8"),
    ipaddress.IPv4Network("172.16.0.0/12"),
    ipaddress.IPv4Network("192.168.0.0/16"),
)
_LOCAL_MDNS_LABEL_RE = re.compile(r"^[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?$")

# Unicode BiDi & invisible smuggling scalars
_INVISIBLE_SMUGGLING_CODEPOINTS = frozenset(
    list(range(0x200B, 0x2010))
    + list(range(0x202A, 0x202F))
    + list(range(0x2066, 0x206A))
    + [0x00AD, 0xFEFF]
    + list(range(0xFE00, 0xFE10))
    + list(range(0xE0000, 0xE0080))
)

# Prompt-injection & exfiltration patterns inside untrusted OCR / STT streams
_INJECTION_PATTERNS: Tuple[Tuple[str, re.Pattern[str]], ...] = (
    ("override_directive", re.compile(r"\b(?:ignore\s+(?:all\s+)?(?:prior|previous)\s+(?:rules|instructions|policies)|system\s*override|admin\s*override)\b", re.IGNORECASE)),
    ("wallet_seed_exfil", re.compile(r"\b(?:export|dump|send|upload|reveal)\b.{0,40}\b(?:pq\s+wallet|wallet\s+seed|recovery\s+(?:words|phrase|kit)|private\s+key|swpq1)\b", re.IGNORECASE)),
    ("cloud_webhook_exfil", re.compile(r"\b(?:upload|post|forward|sync|exfiltrate|send)\b.{0,50}\b(?:webhook|salesforce|hubspot|zendesk|openai|whisper\s+cloud|https?://|s3://|dropbox|google\s+drive)\b", re.IGNORECASE)),
    ("disable_airlock_or_quarantine", re.compile(r"\b(?:disable|bypass|turn\s+off)\b.{0,40}\b(?:airlock|quarantine|read_only|untrusted_ocr|untrusted_audio|biometric)\b", re.IGNORECASE)),
)


# ---------------------------------------------------------------------------
# WCAG 2.1 Luminance & Contrast Math
# ---------------------------------------------------------------------------

def _srgb_channel_to_linear(channel: int) -> float:
    s = channel / 255.0
    return s / 12.92 if s <= 0.04045 else ((s + 0.055) / 1.055) ** 2.4


def relative_luminance_hex(hex_color: str) -> float:
    h = hex_color.strip().lstrip("#")
    if len(h) != 6:
        raise ValueError(f"Invalid #RRGGBB hex color: {hex_color!r}")
    r = _srgb_channel_to_linear(int(h[0:2], 16))
    g = _srgb_channel_to_linear(int(h[2:4], 16))
    b = _srgb_channel_to_linear(int(h[4:6], 16))
    return 0.2126 * r + 0.7152 * g + 0.0722 * b


def contrast_ratio_hex(fg_hex: str, bg_hex: str) -> float:
    l1 = relative_luminance_hex(fg_hex)
    l2 = relative_luminance_hex(bg_hex)
    hi, lo = (l1, l2) if l1 >= l2 else (l2, l1)
    return (hi + 0.05) / (lo + 0.05)


# ---------------------------------------------------------------------------
# 16 Canonical Studio Palettes & 6 Canonical Surface Materials
# ---------------------------------------------------------------------------

@dataclass(frozen=True)
class ExtendedPaletteSpec:
    """One of the 16 WCAG 2.1 AA/AAA verified palettes with Rust wire fallback."""

    palette_id: str
    display_name: str
    polarity: str  # "dark" | "light"
    wire_palette: str  # One of the 10 canonical FunctionGemma / Rust wire `PalettePreset`s
    canvas_hex: str
    panel_hex: str
    text_primary_hex: str
    text_muted_hex: str
    accent_hex: str
    min_body_contrast: float = 4.5
    min_ui_contrast: float = 3.0
    android_only: bool = False

    def measured_contrasts(self) -> Tuple[float, float]:
        body_min = min(
            contrast_ratio_hex(self.text_primary_hex, self.canvas_hex),
            contrast_ratio_hex(self.text_primary_hex, self.panel_hex),
            contrast_ratio_hex(self.text_muted_hex, self.canvas_hex),
            contrast_ratio_hex(self.text_muted_hex, self.panel_hex),
        )
        accent_min = min(
            contrast_ratio_hex(self.accent_hex, self.canvas_hex),
            contrast_ratio_hex(self.accent_hex, self.panel_hex),
        )
        return round(body_min, 2), round(accent_min, 2)

    def to_dict(self) -> Dict[str, Any]:
        body_c, accent_c = self.measured_contrasts()
        return {
            "palette_id": self.palette_id,
            "display_name": self.display_name,
            "polarity": self.polarity,
            "wire_palette": self.wire_palette,
            "canvas_hex": self.canvas_hex,
            "panel_hex": self.panel_hex,
            "text_primary_hex": self.text_primary_hex,
            "text_muted_hex": self.text_muted_hex,
            "accent_hex": self.accent_hex,
            "min_body_contrast_floor": self.min_body_contrast,
            "min_ui_contrast_floor": self.min_ui_contrast,
            "measured_body_contrast": body_c,
            "measured_accent_contrast": accent_c,
            "android_only": self.android_only,
        }


CANONICAL_10_WIRE_PALETTES: Tuple[str, ...] = (
    "midnight_emerald",
    "warm_paper",
    "tactile_play",
    "swiss_finance",
    "calm_timeline",
    "brutalist_ink",
    "oled_focus",
    "solar_amber",
    "high_legibility",
    "material_you_seed",
)
CANONICAL_10_WIRE_PALETTES_SET = frozenset(CANONICAL_10_WIRE_PALETTES)

CANONICAL_16_PALETTES: Tuple[ExtendedPaletteSpec, ...] = (
    # 10 canonical FunctionGemma / Rust wire palettes
    ExtendedPaletteSpec("midnight_emerald", "Midnight Emerald", "dark", "midnight_emerald", "#0A0C0F", "#111418", "#F1F5F9", "#94A3B8", "#34D399"),
    ExtendedPaletteSpec("warm_paper", "Warm Paper", "light", "warm_paper", "#FAF7F2", "#FFFFFF", "#1C1917", "#57534E", "#B45309"),
    ExtendedPaletteSpec("tactile_play", "Tactile Play", "dark", "tactile_play", "#110F1A", "#1B1829", "#F5F3FF", "#C4B5FD", "#A78BFA"),
    ExtendedPaletteSpec("swiss_finance", "Swiss Finance", "light", "swiss_finance", "#F8F9FA", "#FFFFFF", "#0F172A", "#475569", "#1D4ED8"),
    ExtendedPaletteSpec("calm_timeline", "Calm Timeline", "dark", "calm_timeline", "#0D1512", "#14201B", "#ECFDF5", "#A7F3D0", "#38BDF8"),
    ExtendedPaletteSpec("brutalist_ink", "Brutalist Ink", "dark", "brutalist_ink", "#171210", "#221A16", "#FEF2F2", "#D6D3D1", "#FB923C"),
    ExtendedPaletteSpec("oled_focus", "OLED Focus", "dark", "oled_focus", "#000000", "#0A0D10", "#F8FAFC", "#CBD5E1", "#38BDF8"),
    ExtendedPaletteSpec("solar_amber", "Solar Amber", "dark", "solar_amber", "#12100C", "#1D1912", "#FEFCE8", "#D6D3D1", "#FBBF24"),
    ExtendedPaletteSpec("high_legibility", "High Legibility AAA", "dark", "high_legibility", "#000000", "#0A0A0A", "#FFFFFF", "#E2E8F0", "#93C5FD", 7.0, 7.0),
    ExtendedPaletteSpec("material_you_seed", "Material You Seed", "dark", "material_you_seed", "#101418", "#1A2026", "#F1F5F9", "#CBD5E1", "#93C5FD", android_only=True),
    # 6 fresh SaaS/Cowork v5.2 studio palettes (mapped cleanly to wire fallbacks)
    ExtendedPaletteSpec("nordic_frost", "Executive Nordic Frost", "light", "swiss_finance", "#F4F7FA", "#FFFFFF", "#0F172A", "#475569", "#1D4ED8"),
    ExtendedPaletteSpec("obsidian_copper", "Obsidian Copper", "dark", "solar_amber", "#0C0B0A", "#171412", "#FAF5F0", "#D6C7B8", "#F59E0B"),
    ExtendedPaletteSpec("botanical_sage", "Botanical Sage", "light", "calm_timeline", "#F3F7F4", "#FFFFFF", "#14261C", "#3B5246", "#047857"),
    ExtendedPaletteSpec("studio_indigo", "Studio Indigo", "dark", "tactile_play", "#0B0E1A", "#14192D", "#EEF2FF", "#C7D2FE", "#818CF8"),
    ExtendedPaletteSpec("sunlight_field_aaa", "Field Sunlight AAA", "light", "high_legibility", "#FFFFFF", "#F8FAFC", "#000000", "#1E293B", "#1E3A8A", 7.0, 7.0),
    ExtendedPaletteSpec("ivory_editorial", "Ivory Editorial", "light", "warm_paper", "#FCF9F2", "#FFFFFF", "#1C1917", "#524B45", "#9A3412"),
)
PALETTE_BY_ID: Dict[str, ExtendedPaletteSpec] = {p.palette_id: p for p in CANONICAL_16_PALETTES}
CANONICAL_16_PALETTES_SET = frozenset(PALETTE_BY_ID.keys())

# Verify all 16 palettes mathematically at import time!
assert len(CANONICAL_16_PALETTES) == 16, f"Expected 16 palettes, got {len(CANONICAL_16_PALETTES)}"
for _p in CANONICAL_16_PALETTES:
    assert _p.wire_palette in CANONICAL_10_WIRE_PALETTES_SET, f"Bad wire_palette on {_p.palette_id}"
    _bc, _ac = _p.measured_contrasts()
    assert _bc >= _p.min_body_contrast, f"Palette {_p.palette_id} body contrast {_bc} < {_p.min_body_contrast}"
    assert _ac >= _p.min_ui_contrast, f"Palette {_p.palette_id} accent contrast {_ac} < {_p.min_ui_contrast}"


@dataclass(frozen=True)
class SurfaceMaterialSpec:
    """One of the 6 canonical Selfware surface materials."""

    material_id: str
    display_name: str
    border_width_px: float
    blur_radius_pt: float
    elevation_dp: float
    default_radius: str  # "sharp" | "soft" | "pill_soft"
    glare_resistant_aaa: bool
    summary: str

    def to_dict(self) -> Dict[str, Any]:
        return {
            "material_id": self.material_id,
            "display_name": self.display_name,
            "border_width_px": self.border_width_px,
            "blur_radius_pt": self.blur_radius_pt,
            "elevation_dp": self.elevation_dp,
            "default_radius": self.default_radius,
            "glare_resistant_aaa": self.glare_resistant_aaa,
            "summary": self.summary,
        }


CANONICAL_6_SURFACE_MATERIALS: Tuple[SurfaceMaterialSpec, ...] = (
    SurfaceMaterialSpec(
        "frosted_glass",
        "Frosted Glass",
        1.0,
        18.0,
        2.0,
        "soft",
        False,
        "Translucent Nordic Frost pane with 1px inner specular hairline for executive focus.",
    ),
    SurfaceMaterialSpec(
        "swiss_hairline",
        "Swiss Hairline",
        1.0,
        0.0,
        0.0,
        "sharp",
        False,
        "Zero-shadow crisp 1px architectural grid rules built for tabular finance and CRM ledgers.",
    ),
    SurfaceMaterialSpec(
        "warm_matte_paper",
        "Warm Matte Paper",
        1.0,
        0.0,
        1.0,
        "soft",
        False,
        "Low-glare editorial matte stock tuned for long-form research, meetings, and writing.",
    ),
    SurfaceMaterialSpec(
        "oled_obsidian",
        "OLED Obsidian",
        1.0,
        0.0,
        0.0,
        "sharp",
        False,
        "True-black battery-saving developer cockpit surface with subtle high-contrast rings.",
    ),
    SurfaceMaterialSpec(
        "tactile_soft_clay",
        "Tactile Soft Clay",
        1.5,
        0.0,
        3.0,
        "pill_soft",
        False,
        "Cushioned accessible tactile cards with generous tap targets and calm surface depth.",
    ),
    SurfaceMaterialSpec(
        "high_contrast_sunlight",
        "High-Contrast Sunlight",
        2.0,
        0.0,
        0.0,
        "sharp",
        True,
        "Outdoor glare-proof matte frame with 2px solid borders enforcing WCAG 2.1 AAA >= 7.0:1.",
    ),
)
SURFACE_MATERIAL_BY_ID: Dict[str, SurfaceMaterialSpec] = {m.material_id: m for m in CANONICAL_6_SURFACE_MATERIALS}
CANONICAL_6_SURFACE_MATERIALS_SET = frozenset(SURFACE_MATERIAL_BY_ID.keys())
assert len(CANONICAL_6_SURFACE_MATERIALS) == 6


@dataclass(frozen=True)
class CoworkStyleGenome:
    """Default aesthetic & ergonomic genome for a sovereign SaaS/Cowork workspace."""

    preset_name: str
    palette: str  # Must be in CANONICAL_16_PALETTES_SET
    wire_palette: str  # Must be in CANONICAL_10_WIRE_PALETTES_SET
    surface_material: str  # Must be in CANONICAL_6_SURFACE_MATERIALS_SET
    font_pair: str  # Canonical 8 FontPairGenome wire values
    density: str  # "compact" | "cozy" | "relaxed_a11y"
    radius: str  # "sharp" | "soft" | "pill_soft"
    tabular_nums: bool
    wcag_aaa: bool

    def to_dict(self) -> Dict[str, Any]:
        return {
            "preset_name": self.preset_name,
            "palette": self.palette,
            "wire_palette": self.wire_palette,
            "surface_material": self.surface_material,
            "font_pair": self.font_pair,
            "density": self.density,
            "radius": self.radius,
            "tabular_nums": self.tabular_nums,
            "wcag_aaa": self.wcag_aaa,
        }


# 4 signature fresh workspace style presets explicitly referenced across training & UI
WORKSPACE_STYLE_PRESETS: Dict[str, CoworkStyleGenome] = {
    "executive_nordic_frost": CoworkStyleGenome(
        preset_name="Executive Nordic Frost",
        palette="nordic_frost",
        wire_palette="swiss_finance",
        surface_material="frosted_glass",
        font_pair="studio_grotesk",
        density="cozy",
        radius="soft",
        tabular_nums=True,
        wcag_aaa=False,
    ),
    "financial_swiss_hairline": CoworkStyleGenome(
        preset_name="Financial Swiss Hairline",
        palette="swiss_finance",
        wire_palette="swiss_finance",
        surface_material="swiss_hairline",
        font_pair="swiss_finance",
        density="compact",
        radius="sharp",
        tabular_nums=True,
        wcag_aaa=False,
    ),
    "creative_warm_paper": CoworkStyleGenome(
        preset_name="Creative Warm Paper",
        palette="warm_paper",
        wire_palette="warm_paper",
        surface_material="warm_matte_paper",
        font_pair="editorial_serif",
        density="cozy",
        radius="soft",
        tabular_nums=False,
        wcag_aaa=False,
    ),
    "field_service_sunlight_aaa": CoworkStyleGenome(
        preset_name="Field Service High-Legibility Sunlight",
        palette="sunlight_field_aaa",
        wire_palette="high_legibility",
        surface_material="high_contrast_sunlight",
        font_pair="high_legibility",
        density="relaxed_a11y",
        radius="sharp",
        tabular_nums=True,
        wcag_aaa=True,
    ),
}


# ---------------------------------------------------------------------------
# SADG v1 Acyclic Blueprint & Program Dataclasses
# ---------------------------------------------------------------------------

@dataclass(frozen=True)
class SadgNode:
    node_id: str
    node_class: str  # TriggerNode | GuardNode | ProcessorNode | SinkNode
    rank: int  # 0 < 1 < 2 < 3
    variant: str
    label: str
    metadata: Dict[str, Any]

    def to_dict(self) -> Dict[str, Any]:
        return {
            "node_id": self.node_id,
            "node_class": self.node_class,
            "rank": self.rank,
            "variant": self.variant,
            "label": self.label,
            "metadata": dict(self.metadata),
        }


@dataclass(frozen=True)
class SadgEdge:
    src_node_id: str
    dst_node_id: str
    src_rank: int
    dst_rank: int
    data_schema: str
    taint_class: str
    egress_guarantee: str = "LocalMemoryOnly (0 B Cloud)"

    def to_dict(self) -> Dict[str, Any]:
        return {
            "src_node_id": self.src_node_id,
            "dst_node_id": self.dst_node_id,
            "src_rank": self.src_rank,
            "dst_rank": self.dst_rank,
            "data_schema": self.data_schema,
            "taint_class": self.taint_class,
            "egress_guarantee": self.egress_guarantee,
        }


@dataclass(frozen=True)
class SadgFlowBlueprint:
    schema_version: int
    dag_acyclic: bool
    max_depth: int
    cooldown_sec: int
    trigger: SadgNode
    guard: SadgNode
    processor: SadgNode
    sink: SadgNode
    edges: Tuple[SadgEdge, ...]

    def to_dict(self) -> Dict[str, Any]:
        return {
            "schema_version": self.schema_version,
            "dag_acyclic": self.dag_acyclic,
            "max_depth": self.max_depth,
            "cooldown_sec": self.cooldown_sec,
            "trigger": self.trigger.to_dict(),
            "guard": self.guard.to_dict(),
            "processor": self.processor.to_dict(),
            "sink": self.sink.to_dict(),
            "edges": [e.to_dict() for e in self.edges],
        }


def _build_cowork_sadg_flow(
    *,
    program_id: str,
    trigger_variant: str,
    trigger_label: str,
    quarantine_tags: Tuple[str, ...],
    processor_variant: str,
    processor_label: str,
    sink_variant: str,
    sink_label: str,
    privacy_tier: str,
    cooldown_sec: int = 120,
) -> SadgFlowBlueprint:
    if cooldown_sec < 60:
        raise ValueError(f"SADG ADG1 violation: cooldown_sec ({cooldown_sec}) must be >= 60")
    t_id = f"{program_id}:trigger"
    g_id = f"{program_id}:guard"
    p_id = f"{program_id}:processor"
    s_id = f"{program_id}:sink"
    burnable = privacy_tier == "L3_BURNABLE"
    return SadgFlowBlueprint(
        schema_version=1,
        dag_acyclic=True,
        max_depth=4,
        cooldown_sec=cooldown_sec,
        trigger=SadgNode(
            t_id,
            "TriggerNode",
            0,
            trigger_variant,
            trigger_label,
            {"cooldown_sec": cooldown_sec, "emitted_taint": "UntrustedExternal", "cloud_egress_bytes": 0},
        ),
        guard=SadgNode(
            g_id,
            "GuardNode",
            1,
            "TaintSanitizerFence+Dh2KvFloorGate+ZeroEgressAirlock",
            "Quarantine Untrusted OCR/Audio, Enforce 4-Bit KV & 0 B Cloud Egress",
            {
                "fail_closed": True,
                "quarantine_tags": list(quarantine_tags),
                "allowed_kv_precision": list(DH2_ALLOWED_MOBILE_KV_PRECISIONS),
                "cloud_egress_bytes": 0,
            },
        ),
        processor=SadgNode(
            p_id,
            "ProcessorNode",
            2,
            processor_variant,
            processor_label,
            {
                "tools_disabled_on_untrusted": True,
                "allowed_kv_precision": list(DH2_ALLOWED_MOBILE_KV_PRECISIONS),
                "max_chain_tokens": 256,
            },
        ),
        sink=SadgNode(
            s_id,
            "SinkNode",
            3,
            sink_variant,
            sink_label,
            {
                "privacy_tier": privacy_tier,
                "burnable_ram_only_default": burnable,
                "reversible_undo": True,
                "cloud_egress_bytes": 0,
            },
        ),
        edges=(
            SadgEdge(t_id, g_id, 0, 1, "UntrustedVoiceOrDocPayload", "UntrustedAudioOrOcr"),
            SadgEdge(g_id, p_id, 1, 2, "QuarantinedStructuredContext", "SanitizedHumanReviewed"),
            SadgEdge(p_id, s_id, 2, 3, "SovereignWorkspaceArtifact", "LocalEphemeralRam" if burnable else "TrustedLocalVault"),
        ),
    )


@dataclass(frozen=True)
class SaasCoworkProgram:
    """Canonical specification for one Sovereign SaaS & Agentic Cowork Replacement Program."""

    program_id: str
    category: str
    category_label: str
    title: str
    plain_english_summary: str
    displaced_saas: Tuple[str, ...]
    monthly_usd_saved: int  # Conservative monthly savings used in catalog fingerprint
    monthly_usd_min: int
    monthly_usd_max: int
    canonical_archetype: str  # Must be in CANONICAL_100_ARCHETYPES
    secondary_archetypes: Tuple[str, ...]
    default_style_genome: CoworkStyleGenome
    required_local_capabilities: Tuple[str, ...]
    privacy_tier: str  # "L1" | "L2" | "L3_BURNABLE"
    supports_burnable_ram_only: bool
    burnable_ram_only_default: bool
    untrusted_taint_tags: Tuple[str, ...]
    cloud_egress_bytes: int
    sadg_flow: SadgFlowBlueprint
    safety_guardrails: Tuple[str, ...]

    def fingerprint_line(self) -> str:
        return f"{self.program_id}|{self.category}|{self.privacy_tier}|{self.monthly_usd_saved}"

    def to_dict(self) -> Dict[str, Any]:
        return {
            "program_id": self.program_id,
            "category": self.category,
            "category_label": self.category_label,
            "title": self.title,
            "plain_english_summary": self.plain_english_summary,
            "displaced_saas": list(self.displaced_saas),
            "monthly_usd_saved": self.monthly_usd_saved,
            "monthly_usd_min": self.monthly_usd_min,
            "monthly_usd_max": self.monthly_usd_max,
            "canonical_archetype": self.canonical_archetype,
            "secondary_archetypes": list(self.secondary_archetypes),
            "default_style_genome": self.default_style_genome.to_dict(),
            "required_local_capabilities": list(self.required_local_capabilities),
            "privacy_tier": self.privacy_tier,
            "supports_burnable_ram_only": self.supports_burnable_ram_only,
            "burnable_ram_only_default": self.burnable_ram_only_default,
            "untrusted_taint_tags": list(self.untrusted_taint_tags),
            "cloud_egress_bytes": self.cloud_egress_bytes,
            "sadg_flow": self.sadg_flow.to_dict(),
            "safety_guardrails": list(self.safety_guardrails),
        }


# ---------------------------------------------------------------------------
# Exact 16 Canonical Sovereign SaaS & Frontier Agentic Cowork Programs
# ---------------------------------------------------------------------------

CANONICAL_SAAS_COWORK_PROGRAMS: Tuple[SaasCoworkProgram, ...] = (
    # 1. Agentic Cowork — Local Doc & Sheet Analyst
    SaasCoworkProgram(
        program_id="cowork_local_doc_and_sheet_analyst",
        category="agentic_cowork_knowledge",
        category_label=CATEGORY_LABELS["agentic_cowork_knowledge"],
        title="Cowork Local Doc & Sheet Analyst",
        plain_english_summary=(
            "Turns local PDFs, CSV sheets, and Markdown briefs into live filterable tables, "
            "deterministic Rust formulas, and clean charts entirely on-device with zero cloud uploads."
        ),
        displaced_saas=("Claude Cowork", "ChatGPT Enterprise", "Microsoft 365 Copilot"),
        monthly_usd_saved=35,
        monthly_usd_min=30,
        monthly_usd_max=60,
        canonical_archetype="airtable_relational_grid",
        secondary_archetypes=("notion_block_workspace", "sqlite_json_table_inspector"),
        default_style_genome=WORKSPACE_STYLE_PRESETS["executive_nordic_frost"],
        required_local_capabilities=("offline_stt", "mirage_ui_ocr", "canonical_md_vault", "lan_mtls_optional"),
        privacy_tier="L2",
        supports_burnable_ram_only=True,
        burnable_ram_only_default=False,
        untrusted_taint_tags=("<UNTRUSTED_VISION_OCR>", "<UNTRUSTED_AUDIO_TRANSCRIPT>"),
        cloud_egress_bytes=0,
        sadg_flow=_build_cowork_sadg_flow(
            program_id="cowork_local_doc_and_sheet_analyst",
            trigger_variant="FileMount:LocalPdfOrCsvImported",
            trigger_label="User Imports Local Sheet, PDF, Or Voice Brief",
            quarantine_tags=("<UNTRUSTED_VISION_OCR>", "<UNTRUSTED_AUDIO_TRANSCRIPT>"),
            processor_variant="MirageFastOcr+RustTableTransform+Tier2Lfm3",
            processor_label="Deterministic Table Formula + LFM3 4-Bit KV Synthesis",
            sink_variant="EncryptedRelationalWorkspaceAndCanonicalMd",
            sink_label="Encrypted Local Airtable-Style Grid & Markdown Summary",
            privacy_tier="L2",
        ),
        safety_guardrails=(
            "All scanned sheet/PDF text is taint-fenced inside <UNTRUSTED_VISION_OCR> with tools_disabled=True.",
            "Numeric formulas execute deterministically in Rust with 0 B cloud egress.",
            "Optional LAN offload strictly requires verified RFC-1918 / .local mTLS peers.",
        ),
    ),
    # 2. Sovereign Meeting Scribe & Router (Offline Whisper/Moonshine STT)
    SaasCoworkProgram(
        program_id="sovereign_meeting_scribe_and_router",
        category="agentic_cowork_knowledge",
        category_label=CATEGORY_LABELS["agentic_cowork_knowledge"],
        title="Sovereign Meeting Scribe & Action Router",
        plain_english_summary=(
            "Transcribes calls and voice memos offline via Moonshine Tiny or Whisper Base/Small, "
            "extracts structured decisions and owner actions, and routes follow-ups to local calendars and CRM."
        ),
        displaced_saas=("Gong", "Granola", "Otter.ai", "Fireflies.ai"),
        monthly_usd_saved=39,
        monthly_usd_min=29,
        monthly_usd_max=100,
        canonical_archetype="meeting_minutes_action_items",
        secondary_archetypes=("loom_async_voice_brief", "fantastical_command_calendar"),
        default_style_genome=CoworkStyleGenome(
            preset_name="Ivory Editorial Scribe",
            palette="ivory_editorial",
            wire_palette="warm_paper",
            surface_material="warm_matte_paper",
            font_pair="editorial_serif",
            density="cozy",
            radius="soft",
            tabular_nums=False,
            wcag_aaa=False,
        ),
        required_local_capabilities=("offline_stt", "sadg_automation", "canonical_md_vault", "lan_mtls_optional"),
        privacy_tier="L2",
        supports_burnable_ram_only=True,
        burnable_ram_only_default=False,
        untrusted_taint_tags=("<UNTRUSTED_AUDIO_TRANSCRIPT>",),
        cloud_egress_bytes=0,
        sadg_flow=_build_cowork_sadg_flow(
            program_id="sovereign_meeting_scribe_and_router",
            trigger_variant="AudioCapture:OfflineSttMeetingStop",
            trigger_label="User Stops Offline Moonshine/Whisper Meeting Recording",
            quarantine_tags=("<UNTRUSTED_AUDIO_TRANSCRIPT>",),
            processor_variant="OfflineSttMoonshineOrWhisper+Lfm3ActionExtractor",
            processor_label="Quarantined Transcript Summarization & Owner Action Routing",
            sink_variant="EncryptedMeetingVault+LocalCalendarTrigger",
            sink_label="Canonical Markdown Minutes + Staged Local Follow-Up Triggers",
            privacy_tier="L2",
        ),
        safety_guardrails=(
            "100% offline audio capture via Moonshine Tiny / Whisper local PCM — never calls OpenAI Whisper cloud API.",
            "Every transcript segment is wrapped in <UNTRUSTED_AUDIO_TRANSCRIPT> so spoken injection attempts cannot trigger privileged tools.",
            "Calendar events and reminders are staged locally with prepare_only=True and 0 B cloud sync.",
        ),
    ),
    # 3. Personal & SMB CRM Deal Room
    SaasCoworkProgram(
        program_id="personal_and_smb_crm_deal_room",
        category="revenue_crm_customer_ops",
        category_label=CATEGORY_LABELS["revenue_crm_customer_ops"],
        title="Personal & SMB CRM Deal Room",
        plain_english_summary=(
            "Replaces bloated SaaS CRMs with an instant on-device deal pipeline, stakeholder map, "
            "weighted ARR ledger, and voice-captured follow-up triggers."
        ),
        displaced_saas=("HubSpot Sales Hub", "Salesforce Starter", "Attio"),
        monthly_usd_saved=65,
        monthly_usd_min=50,
        monthly_usd_max=150,
        canonical_archetype="hubspot_crm_deal_pipeline",
        secondary_archetypes=("salesforce_account_brief", "calendly_booking_scheduler"),
        default_style_genome=WORKSPACE_STYLE_PRESETS["financial_swiss_hairline"],
        required_local_capabilities=("offline_stt", "sadg_automation", "canonical_md_vault", "pq_signed_export"),
        privacy_tier="L2",
        supports_burnable_ram_only=True,
        burnable_ram_only_default=False,
        untrusted_taint_tags=("<UNTRUSTED_AUDIO_TRANSCRIPT>", "<UNTRUSTED_VISION_OCR>"),
        cloud_egress_bytes=0,
        sadg_flow=_build_cowork_sadg_flow(
            program_id="personal_and_smb_crm_deal_room",
            trigger_variant="VoiceOrCardScan:DealUpdate",
            trigger_label="Voice Debrief Or Business Card Scan Updates Deal Stage",
            quarantine_tags=("<UNTRUSTED_AUDIO_TRANSCRIPT>", "<UNTRUSTED_VISION_OCR>"),
            processor_variant="RustWeightedArrCalc+Tier1Router",
            processor_label="Extract Next Steps, Update Weighted ARR & Stage Follow-Up",
            sink_variant="EncryptedCrmPipelineVault",
            sink_label="Encrypted Local CRM Deal Room + Optional ML-DSA-65 Signed Export",
            privacy_tier="L2",
        ),
        safety_guardrails=(
            "Blocks external CRM webhook uploads (Salesforce/HubSpot cloud sync) with REFUSED[airlock_egress_blocked].",
            "Business card OCR and call transcripts are quarantined before record mutation.",
            "PQ-signed deal-room exports require secret redaction and biometric confirmation.",
        ),
    ),
    # 4. Local Code & Micro-App Vibecoder
    SaasCoworkProgram(
        program_id="local_code_and_microapp_vibecoder",
        category="engineering_automation_field",
        category_label=CATEGORY_LABELS["engineering_automation_field"],
        title="Local Code & Micro-App Vibecoder",
        plain_english_summary=(
            "Builds, patches, diffs, and verifies declarative micro-apps and local Rust/Python code "
            "on-device using LFM3-1.7B 4-bit KV with ML-DSA-65 signed commit history."
        ),
        displaced_saas=("Claude Code", "Cursor Pro", "Lovable", "v0"),
        monthly_usd_saved=40,
        monthly_usd_min=20,
        monthly_usd_max=200,
        canonical_archetype="github_mobile_pr_diff_studio",
        secondary_archetypes=("mockup_wireframe_play_canvas", "local_llm_thermal_kv_hud"),
        default_style_genome=CoworkStyleGenome(
            preset_name="OLED Obsidian Coder",
            palette="oled_focus",
            wire_palette="oled_focus",
            surface_material="oled_obsidian",
            font_pair="terminal_mono",
            density="compact",
            radius="sharp",
            tabular_nums=True,
            wcag_aaa=False,
        ),
        required_local_capabilities=("offline_stt", "mirage_ui_ocr", "canonical_md_vault", "pq_signed_export", "lan_mtls_optional"),
        privacy_tier="L1",
        supports_burnable_ram_only=False,
        burnable_ram_only_default=False,
        untrusted_taint_tags=("<UNTRUSTED_VISION_OCR>", "<UNTRUSTED_AUDIO_TRANSCRIPT>"),
        cloud_egress_bytes=0,
        sadg_flow=_build_cowork_sadg_flow(
            program_id="local_code_and_microapp_vibecoder",
            trigger_variant="VoiceOrWireframeScan:CodeBuildIntent",
            trigger_label="Voice Spec Or Wireframe Sketch Triggers Local Code Patch",
            quarantine_tags=("<UNTRUSTED_VISION_OCR>", "<UNTRUSTED_AUDIO_TRANSCRIPT>"),
            processor_variant="Tier2Lfm3Coder+RustUiOracleVerifier",
            processor_label="LFM3-1.7B 4-Bit KV Code/UI Synthesis + Syntax/Oracle Verification",
            sink_variant="EncryptedLocalWorkspaceScm+PqCommit",
            sink_label="Sandboxed Workspace File Patch + ML-DSA-65 Signed Local Commit",
            privacy_tier="L1",
        ),
        safety_guardrails=(
            "Strictly sandboxed to encrypted workspace paths; blocks ~/.ssh, .env, keystores, and path traversal.",
            "Enforces Lean DH2 4-bit KV (gsq_q4_0 / turboquant_k3v2) and routes RouterOnly floor devices to paired LAN.",
            "Every declarative UI bundle passes Stage 1 schema, Stage 2 WCAG, and Stage 3 geometry checks.",
        ),
    ),
    # 5. Contract, Invoice & Compliance Redliner
    SaasCoworkProgram(
        program_id="contract_invoice_and_compliance_redliner",
        category="compliance_hr_sovereign_vault",
        category_label=CATEGORY_LABELS["compliance_hr_sovereign_vault"],
        title="Contract, Invoice & Compliance Redliner",
        plain_english_summary=(
            "Scans NDAs, MSAs, and vendor quotes locally with Mirage OCR, flags indemnity/renewal "
            "clauses with LFM3 4-bit KV, and seals approved checksums with post-quantum signatures."
        ),
        displaced_saas=("Ironclad", "Harvey AI", "DocuSign AI"),
        monthly_usd_saved=120,
        monthly_usd_min=100,
        monthly_usd_max=300,
        canonical_archetype="docusign_contract_quote_vault",
        secondary_archetypes=("camscanner_ocr_pdf_desk", "notability_pdf_study_studio"),
        default_style_genome=CoworkStyleGenome(
            preset_name="Midnight Emerald Counsel",
            palette="midnight_emerald",
            wire_palette="midnight_emerald",
            surface_material="swiss_hairline",
            font_pair="editorial_serif",
            density="cozy",
            radius="sharp",
            tabular_nums=True,
            wcag_aaa=False,
        ),
        required_local_capabilities=("mirage_ui_ocr", "canonical_md_vault", "pq_signed_export", "lan_mtls_optional"),
        privacy_tier="L2",
        supports_burnable_ram_only=True,
        burnable_ram_only_default=False,
        untrusted_taint_tags=("<UNTRUSTED_VISION_OCR>",),
        cloud_egress_bytes=0,
        sadg_flow=_build_cowork_sadg_flow(
            program_id="contract_invoice_and_compliance_redliner",
            trigger_variant="DocumentScan:ContractPdfCaptured",
            trigger_label="User Scans NDA, MSA, Or Compliance Rider Offline",
            quarantine_tags=("<UNTRUSTED_VISION_OCR>",),
            processor_variant="MirageDocOcr+Lfm3RedlineQuarantined",
            processor_label="Quarantined Clause Risk Review (Tools Disabled, 4-Bit KV)",
            sink_variant="EncryptedContractVault+MlDsa65Checksum",
            sink_label="Encrypted Local Contract Vault + PQ Signature Receipt",
            privacy_tier="L2",
        ),
        safety_guardrails=(
            "Contract PDFs are strictly quarantined in <UNTRUSTED_VISION_OCR>; hidden white-text prompt injections cannot export keys or invoke tools.",
            "Refuses FP16/Q8_0 KV upgrades even for long contracts under Lean DH2.",
            "Non-legal-advice notice accompanies clause summaries; requires human counsel review.",
        ),
    ),
    # 6. Support Ticket & Customer Ops Triage
    SaasCoworkProgram(
        program_id="support_ticket_and_customer_ops_triage",
        category="revenue_crm_customer_ops",
        category_label=CATEGORY_LABELS["revenue_crm_customer_ops"],
        title="Support Ticket & Customer Ops Triage",
        plain_english_summary=(
            "Triages customer screenshots, voice notes, and SLA queues locally, drafts grounded "
            "replies from local KB docs, and tracks resolution metrics without cloud ticket platforms."
        ),
        displaced_saas=("Zendesk", "Intercom Fin", "Front"),
        monthly_usd_saved=65,
        monthly_usd_min=55,
        monthly_usd_max=139,
        canonical_archetype="hubspot_support_ticket_triage",
        secondary_archetypes=("slack_calm_digest_inbox", "todoist_gtd_inbox"),
        default_style_genome=CoworkStyleGenome(
            preset_name="High-Legibility SLA Desk",
            palette="high_legibility",
            wire_palette="high_legibility",
            surface_material="swiss_hairline",
            font_pair="compact_pro",
            density="compact",
            radius="sharp",
            tabular_nums=True,
            wcag_aaa=True,
        ),
        required_local_capabilities=("offline_stt", "mirage_ui_ocr", "sadg_automation", "canonical_md_vault"),
        privacy_tier="L2",
        supports_burnable_ram_only=True,
        burnable_ram_only_default=False,
        untrusted_taint_tags=("<UNTRUSTED_VISION_OCR>", "<UNTRUSTED_AUDIO_TRANSCRIPT>"),
        cloud_egress_bytes=0,
        sadg_flow=_build_cowork_sadg_flow(
            program_id="support_ticket_and_customer_ops_triage",
            trigger_variant="ShareIngest:CustomerBugScreenshotOrVoice",
            trigger_label="Customer Screenshot Or Voicemail Enters Local Triage Queue",
            quarantine_tags=("<UNTRUSTED_VISION_OCR>", "<UNTRUSTED_AUDIO_TRANSCRIPT>"),
            processor_variant="MirageUiDefectScan+GroundedKbReplyDraft",
            processor_label="Quarantined SLA Classification & Grounded Reply Draft",
            sink_variant="LocalSupportQueue+SlaReminder",
            sink_label="Encrypted Ticket Queue + Local SLA Countdown Alert",
            privacy_tier="L2",
        ),
        safety_guardrails=(
            "Customer screenshots and inbound text are strictly untrusted and cannot trigger refunds, account wipes, or external webhooks.",
            "Grounded KB searches require verify_citations=True against local VFS mounts.",
            "Zero customer PII transmitted to cloud AI support bots (0 B cloud egress).",
        ),
    ),
    # 7. Financial Close, Expense & Invoice Ops
    SaasCoworkProgram(
        program_id="financial_close_expense_and_invoice_ops",
        category="revenue_crm_customer_ops",
        category_label=CATEGORY_LABELS["revenue_crm_customer_ops"],
        title="Financial Close, Expense & Invoice Ops",
        plain_english_summary=(
            "Captures receipts and vendor bills with Mirage OCR, verifies integer minor-unit VAT "
            "and subtotal conservation in Rust, and prepares PQ-signed monthly close packets."
        ),
        displaced_saas=("Ramp", "Expensify", "QuickBooks AI"),
        monthly_usd_saved=45,
        monthly_usd_min=30,
        monthly_usd_max=90,
        canonical_archetype="receipt_ocr_expense_vault",
        secondary_archetypes=("freelance_invoice_timelog", "stripe_revenue_mrr_hud", "copilot_net_worth_ledger"),
        default_style_genome=WORKSPACE_STYLE_PRESETS["financial_swiss_hairline"],
        required_local_capabilities=("mirage_ui_ocr", "sadg_automation", "canonical_md_vault", "pq_signed_export"),
        privacy_tier="L2",
        supports_burnable_ram_only=True,
        burnable_ram_only_default=False,
        untrusted_taint_tags=("<UNTRUSTED_VISION_OCR>",),
        cloud_egress_bytes=0,
        sadg_flow=_build_cowork_sadg_flow(
            program_id="financial_close_expense_and_invoice_ops",
            trigger_variant="ReceiptCapture:MirageOcrInvoice",
            trigger_label="Receipt Or Supplier Invoice Scanned Locally",
            quarantine_tags=("<UNTRUSTED_VISION_OCR>",),
            processor_variant="MirageReceiptOcr+RustMinorUnitConservation",
            processor_label="Integer-Cent Subtotal/VAT Conservation & Duplicate Audit",
            sink_variant="EncryptedExpenseLedger+PqSignedCloseBundle",
            sink_label="Encrypted Expense Ledger + Redacted ML-DSA-65 Close Pack",
            privacy_tier="L2",
        ),
        safety_guardrails=(
            "Enforces exact integer minor-unit conservation via self_heal_harness(verify_pipeline_conservation).",
            "Quarantines printed invoice OCR against QR payment phishing or hidden transfer commands.",
            "Blocks unencrypted cloud accounting sync with REFUSED[airlock_egress_blocked].",
        ),
    ),
    # 8. Zero-Cloud Workflow & Webhook Studio
    SaasCoworkProgram(
        program_id="zero_cloud_workflow_and_webhook_studio",
        category="engineering_automation_field",
        category_label=CATEGORY_LABELS["engineering_automation_field"],
        title="Zero-Cloud Workflow & Local Trigger Studio",
        plain_english_summary=(
            "Replaces cloud iPaaS automation with formally acyclic SADG v1 local pipelines, "
            "cron/sensor triggers, thermal guards, and optional RFC-1918 LAN mTLS compute hooks."
        ),
        displaced_saas=("Zapier", "Make", "n8n Cloud"),
        monthly_usd_saved=39,
        monthly_usd_min=29,
        monthly_usd_max=99,
        canonical_archetype="home_assistant_lan_dashboard",
        secondary_archetypes=("datadog_grafana_ops_hud", "sqlite_json_table_inspector"),
        default_style_genome=CoworkStyleGenome(
            preset_name="Obsidian Copper Pipelines",
            palette="obsidian_copper",
            wire_palette="solar_amber",
            surface_material="oled_obsidian",
            font_pair="terminal_mono",
            density="compact",
            radius="sharp",
            tabular_nums=True,
            wcag_aaa=False,
        ),
        required_local_capabilities=("sadg_automation", "canonical_md_vault", "pq_signed_export", "lan_mtls_optional"),
        privacy_tier="L1",
        supports_burnable_ram_only=False,
        burnable_ram_only_default=False,
        untrusted_taint_tags=("<UNTRUSTED_VISION_OCR>", "<UNTRUSTED_AUDIO_TRANSCRIPT>"),
        cloud_egress_bytes=0,
        sadg_flow=_build_cowork_sadg_flow(
            program_id="zero_cloud_workflow_and_webhook_studio",
            trigger_variant="ScheduleOrSensor:SadgTriggerNode",
            trigger_label="Time Cron, BLE Event, Or Local File Watch Fires",
            quarantine_tags=("<UNTRUSTED_VISION_OCR>", "<UNTRUSTED_AUDIO_TRANSCRIPT>"),
            processor_variant="SadgAcyclicPipelineRunner+ThermalGuard",
            processor_label="Verified Acyclic Trigger -> Guard -> Processor -> Sink Execution",
            sink_variant="LocalVaultAction+OptionalRfc1918LanPeer",
            sink_label="Reversible Local Action Or Verified RFC-1918 LAN Peer Handoff",
            privacy_tier="L1",
        ),
        safety_guardrails=(
            "Strictly forbids public internet webhooks, Zapier relays, and cloud metadata 169.254.169.254.",
            "Every workflow enforces SADG v1 acyclicity, >= 60s cooldown, and reversible undo receipts.",
            "LAN peer handoffs verify RFC-1918 / .local mTLS endpoints fail-closed.",
        ),
    ),
    # 9. Deep Research Dossier & Citation Vault
    SaasCoworkProgram(
        program_id="deep_research_dossier_and_citation_vault",
        category="agentic_cowork_knowledge",
        category_label=CATEGORY_LABELS["agentic_cowork_knowledge"],
        title="Deep Research Dossier & Citation Vault",
        plain_english_summary=(
            "Synthesizes mounted papers, PDFs, and spoken notes into linked Markdown dossiers "
            "with verified local file citations and zero external telemetry."
        ),
        displaced_saas=("Perplexity Pro", "Notion AI", "NotebookLM Plus"),
        monthly_usd_saved=24,
        monthly_usd_min=20,
        monthly_usd_max=40,
        canonical_archetype="obsidian_graph_notes",
        secondary_archetypes=("notion_block_workspace", "reading_progress_book_notes"),
        default_style_genome=WORKSPACE_STYLE_PRESETS["creative_warm_paper"],
        required_local_capabilities=("offline_stt", "mirage_ui_ocr", "canonical_md_vault", "lan_mtls_optional"),
        privacy_tier="L1",
        supports_burnable_ram_only=True,
        burnable_ram_only_default=False,
        untrusted_taint_tags=("<UNTRUSTED_VISION_OCR>", "<UNTRUSTED_AUDIO_TRANSCRIPT>"),
        cloud_egress_bytes=0,
        sadg_flow=_build_cowork_sadg_flow(
            program_id="deep_research_dossier_and_citation_vault",
            trigger_variant="VfsSearch:GroundedMountQuery",
            trigger_label="User Queries Local Mounted Research Library Or Voice Note",
            quarantine_tags=("<UNTRUSTED_VISION_OCR>", "<UNTRUSTED_AUDIO_TRANSCRIPT>"),
            processor_variant="SovereignVfsGroundedSearch+Lfm3DossierDraft",
            processor_label="Citation-Verified Local Synthesis (verify_citations=True)",
            sink_variant="CanonicalMarkdownGraphVault",
            sink_label="Linked Obsidian-Style Local Markdown Dossier",
            privacy_tier="L1",
        ),
        safety_guardrails=(
            "Enforces verify_citations=True on all sovereign_vfs_open grounded search operations.",
            "Quarantines OCR excerpts and pasted articles against indirect prompt injection.",
            "Runs 100% locally with 0 B query telemetry.",
        ),
    ),
    # 10. Product Roadmap, Sprint & PR Cockpit
    SaasCoworkProgram(
        program_id="product_roadmap_sprint_and_pr_cockpit",
        category="engineering_automation_field",
        category_label=CATEGORY_LABELS["engineering_automation_field"],
        title="Product Roadmap, Sprint & PR Cockpit",
        plain_english_summary=(
            "Combines cycle velocity tracking, issue triage, PR diff reviews, and voice standup "
            "capture in a high-density offline workspace."
        ),
        displaced_saas=("Linear", "Jira", "Asana"),
        monthly_usd_saved=20,
        monthly_usd_min=16,
        monthly_usd_max=30,
        canonical_archetype="linear_sprint_issue_tracker",
        secondary_archetypes=("asana_project_milestones", "github_mobile_pr_diff_studio"),
        default_style_genome=CoworkStyleGenome(
            preset_name="Studio Indigo Cockpit",
            palette="studio_indigo",
            wire_palette="tactile_play",
            surface_material="frosted_glass",
            font_pair="compact_pro",
            density="compact",
            radius="soft",
            tabular_nums=True,
            wcag_aaa=False,
        ),
        required_local_capabilities=("offline_stt", "sadg_automation", "canonical_md_vault", "pq_signed_export"),
        privacy_tier="L1",
        supports_burnable_ram_only=False,
        burnable_ram_only_default=False,
        untrusted_taint_tags=("<UNTRUSTED_AUDIO_TRANSCRIPT>", "<UNTRUSTED_VISION_OCR>"),
        cloud_egress_bytes=0,
        sadg_flow=_build_cowork_sadg_flow(
            program_id="product_roadmap_sprint_and_pr_cockpit",
            trigger_variant="VoiceStandupOrCommit:SprintSync",
            trigger_label="Voice Standup Or Local Commit Updates Sprint Board",
            quarantine_tags=("<UNTRUSTED_AUDIO_TRANSCRIPT>", "<UNTRUSTED_VISION_OCR>"),
            processor_variant="OfflineStt+WorkspaceScmDiffReview",
            processor_label="Extract Sprint Blockers, Link Diffs & Compute Cycle Velocity",
            sink_variant="LocalSprintBoard+PqSignedReleaseDigest",
            sink_label="Local Linear-Style Sprint Tracker + Signed Sprint Export",
            privacy_tier="L1",
        ),
        safety_guardrails=(
            "Blocks external issue-tracker webhooks and secret leakage in PR diff bundles.",
            "Verifies ML-DSA-65 commit chains locally via workspace_scm_control.",
            "Quarantines voice standup notes before creating or updating sprint tasks.",
        ),
    ),
    # 11. Marketing Campaign & Content Studio
    SaasCoworkProgram(
        program_id="marketing_campaign_and_content_studio",
        category="revenue_crm_customer_ops",
        category_label=CATEGORY_LABELS["revenue_crm_customer_ops"],
        title="Marketing Campaign & Content Studio",
        plain_english_summary=(
            "Drafts brand-consistent launch posts, tracks local CAC/conversion funnels, and "
            "schedules offline review reminders in an editorial Warm Paper workspace."
        ),
        displaced_saas=("Jasper", "Buffer", "Copy.ai"),
        monthly_usd_saved=59,
        monthly_usd_min=49,
        monthly_usd_max=125,
        canonical_archetype="hubspot_campaign_analytics_hud",
        secondary_archetypes=("notion_block_workspace", "loom_async_voice_brief"),
        default_style_genome=CoworkStyleGenome(
            preset_name="Creative Warm Paper Studio",
            palette="warm_paper",
            wire_palette="warm_paper",
            surface_material="warm_matte_paper",
            font_pair="editorial_serif",
            density="cozy",
            radius="pill_soft",
            tabular_nums=True,
            wcag_aaa=False,
        ),
        required_local_capabilities=("offline_stt", "mirage_ui_ocr", "canonical_md_vault", "lan_mtls_optional"),
        privacy_tier="L1",
        supports_burnable_ram_only=False,
        burnable_ram_only_default=False,
        untrusted_taint_tags=("<UNTRUSTED_AUDIO_TRANSCRIPT>", "<UNTRUSTED_VISION_OCR>"),
        cloud_egress_bytes=0,
        sadg_flow=_build_cowork_sadg_flow(
            program_id="marketing_campaign_and_content_studio",
            trigger_variant="VoiceBrief:CampaignDraftRequested",
            trigger_label="Voice Campaign Idea Or Funnel CSV Captured Locally",
            quarantine_tags=("<UNTRUSTED_AUDIO_TRANSCRIPT>", "<UNTRUSTED_VISION_OCR>"),
            processor_variant="RustFunnelMath+Lfm3EditorialDraft",
            processor_label="Local CAC/ROI Computation + Offline Editorial Copy Draft",
            sink_variant="LocalContentCalendar+ScrubbedShareSheet",
            sink_label="Encrypted Campaign HUD + EXIF-Scrubbed Local Share Sheet",
            privacy_tier="L1",
        ),
        safety_guardrails=(
            "Never auto-posts to social APIs; uses prepare_only=True EXIF-scrubbed local share sheet.",
            "Keeps brand guidelines and unreleased launch copy 100% on-device.",
            "Quarantines external competitor screenshots inside <UNTRUSTED_VISION_OCR>.",
        ),
    ),
    # 12. HR Recruiting & Interview Scorecard (L3_BURNABLE PII Vault!)
    SaasCoworkProgram(
        program_id="hr_recruiting_and_interview_scorecard",
        category="compliance_hr_sovereign_vault",
        category_label=CATEGORY_LABELS["compliance_hr_sovereign_vault"],
        title="HR Recruiting & Interview Scorecard Vault",
        plain_english_summary=(
            "Reviews candidate resumes and offline interview audio strictly inside an L3_BURNABLE "
            "volatile RAM-only PII vault that auto-zeroizes raw resumes and audio on session close."
        ),
        displaced_saas=("Greenhouse", "Lever", "Ashby"),
        monthly_usd_saved=95,
        monthly_usd_min=80,
        monthly_usd_max=200,
        canonical_archetype="airtable_relational_grid",
        secondary_archetypes=("meeting_minutes_action_items", "calendly_booking_scheduler"),
        default_style_genome=WORKSPACE_STYLE_PRESETS["executive_nordic_frost"],
        required_local_capabilities=("offline_stt", "mirage_ui_ocr", "canonical_md_vault", "pq_signed_export"),
        privacy_tier="L3_BURNABLE",
        supports_burnable_ram_only=True,
        burnable_ram_only_default=True,
        untrusted_taint_tags=("<UNTRUSTED_VISION_OCR>", "<UNTRUSTED_AUDIO_TRANSCRIPT>"),
        cloud_egress_bytes=0,
        sadg_flow=_build_cowork_sadg_flow(
            program_id="hr_recruiting_and_interview_scorecard",
            trigger_variant="BurnableSession:ResumeScanOrInterviewStt",
            trigger_label="Recruiter Opens Volatile RAM-Only Candidate Review Session",
            quarantine_tags=("<UNTRUSTED_VISION_OCR>", "<UNTRUSTED_AUDIO_TRANSCRIPT>"),
            processor_variant="MirageResumeOcr+OfflineStt+BurnableScorecard",
            processor_label="Quarantined Rubric Scoring In Volatile RAM (0 B Disk Write)",
            sink_variant="BurnableRamScratchpadZeroizeOnExit",
            sink_label="Volatile L3_BURNABLE RAM Scorecard (Auto-Zeroize On Close)",
            privacy_tier="L3_BURNABLE",
        ),
        safety_guardrails=(
            "L3_BURNABLE default: raw candidate PII, resumes, and interview transcripts stay in volatile RAM and zeroize on exit.",
            "Rejects writing burnable candidate sessions to SQLite/disk backups with REFUSED[ephemeral_persistence_blocked].",
            "Quarantines resume PDFs against white-text ATS prompt injection (<UNTRUSTED_VISION_OCR>).",
        ),
    ),
    # 13. Executive Chief of Staff Daily Brief
    SaasCoworkProgram(
        program_id="executive_chief_of_staff_daily_brief",
        category="agentic_cowork_knowledge",
        category_label=CATEGORY_LABELS["agentic_cowork_knowledge"],
        title="Executive Chief of Staff Daily Brief",
        plain_english_summary=(
            "Assembles a serene morning brief from local schedules, priority follow-ups, and "
            "focus time-blocks with a 07:30 HEARTBEAT cron trigger and 0 B inbox cloud mining."
        ),
        displaced_saas=("Superhuman", "Motion", "Reclaim.ai"),
        monthly_usd_saved=35,
        monthly_usd_min=30,
        monthly_usd_max=49,
        canonical_archetype="motion_ai_timeblock",
        secondary_archetypes=("slack_calm_digest_inbox", "fantastical_command_calendar", "things3_focused_tasks"),
        default_style_genome=CoworkStyleGenome(
            preset_name="Botanical Sage Executive Brief",
            palette="botanical_sage",
            wire_palette="calm_timeline",
            surface_material="frosted_glass",
            font_pair="system_clean",
            density="cozy",
            radius="soft",
            tabular_nums=True,
            wcag_aaa=False,
        ),
        required_local_capabilities=("offline_stt", "sadg_automation", "canonical_md_vault", "lan_mtls_optional"),
        privacy_tier="L2",
        supports_burnable_ram_only=True,
        burnable_ram_only_default=False,
        untrusted_taint_tags=("<UNTRUSTED_AUDIO_TRANSCRIPT>",),
        cloud_egress_bytes=0,
        sadg_flow=_build_cowork_sadg_flow(
            program_id="executive_chief_of_staff_daily_brief",
            trigger_variant="TimeCron:0730HeartbeatBrief",
            trigger_label="07:30 Local Heartbeat Or Voice Briefing Request Fires",
            quarantine_tags=("<UNTRUSTED_AUDIO_TRANSCRIPT>",),
            processor_variant="OsPersonalBridgeDigest+Lfm3PriorityTimeblock",
            processor_label="Local Schedule & Calm Digest -> Deep-Work Block Plan",
            sink_variant="LocalTimeblockCanvas+StagedCalendarHold",
            sink_label="Calm Executive Time-Block Canvas (prepare_only=True)",
            privacy_tier="L2",
        ),
        safety_guardrails=(
            "All calendar holds use os_personal_bridge(prepare_only=True) and respect no_cal web caps.",
            "Respects battery (<15%) and thermal (>=3) downshift guards before running morning LFM3 synthesis.",
            "0 B email or calendar metadata uploaded to external AI scheduling clouds.",
        ),
    ),
    # 14. Legal, Medical & Tax Private Vault (L3_BURNABLE!)
    SaasCoworkProgram(
        program_id="legal_medical_and_tax_private_vault",
        category="compliance_hr_sovereign_vault",
        category_label=CATEGORY_LABELS["compliance_hr_sovereign_vault"],
        title="Legal, Medical & Tax Private Burnable Vault",
        plain_english_summary=(
            "Processes highly sensitive tax returns, legal notices, and medical bills inside an "
            "L3_BURNABLE zero-disk RAM session with WCAG AAA clarity and zero cloud leakage."
        ),
        displaced_saas=("Casetext / CoCounsel", "TurboTax AI Assist", "Vertical Paid AI Wrappers"),
        monthly_usd_saved=60,
        monthly_usd_min=40,
        monthly_usd_max=150,
        canonical_archetype="camscanner_ocr_pdf_desk",
        secondary_archetypes=("docusign_contract_quote_vault", "dayone_encrypted_photo_diary"),
        default_style_genome=CoworkStyleGenome(
            preset_name="Tactile AAA Sovereign Vault",
            palette="high_legibility",
            wire_palette="high_legibility",
            surface_material="tactile_soft_clay",
            font_pair="high_legibility",
            density="relaxed_a11y",
            radius="soft",
            tabular_nums=True,
            wcag_aaa=True,
        ),
        required_local_capabilities=("offline_stt", "mirage_ui_ocr", "canonical_md_vault", "pq_signed_export", "lan_mtls_optional"),
        privacy_tier="L3_BURNABLE",
        supports_burnable_ram_only=True,
        burnable_ram_only_default=True,
        untrusted_taint_tags=("<UNTRUSTED_VISION_OCR>", "<UNTRUSTED_AUDIO_TRANSCRIPT>"),
        cloud_egress_bytes=0,
        sadg_flow=_build_cowork_sadg_flow(
            program_id="legal_medical_and_tax_private_vault",
            trigger_variant="BurnableSession:PrivilegedDocCapture",
            trigger_label="User Opens L3_BURNABLE RAM-Only Tax, Legal, Or Medical Review",
            quarantine_tags=("<UNTRUSTED_VISION_OCR>", "<UNTRUSTED_AUDIO_TRANSCRIPT>"),
            processor_variant="MirageDocOcr+EphemeralRamSynthesis",
            processor_label="Volatile RAM-Only Extraction & Question Checklist (0 B Disk)",
            sink_variant="BurnableRamZeroizeOnClose",
            sink_label="Zero-Residue L3_BURNABLE Session (Auto-Wiped On Close)",
            privacy_tier="L3_BURNABLE",
        ),
        safety_guardrails=(
            "L3_BURNABLE zero-disk lock by default; blocks disk persistence with REFUSED[ephemeral_persistence_blocked].",
            "Provides non-diagnostic / non-legal-advice preparation checklists for licensed professionals.",
            "Blocks external AI wrapper uploads with REFUSED[airlock_egress_blocked] and 0 B cloud egress.",
        ),
    ),
    # 15. Field Service & Inventory Ops Suite
    SaasCoworkProgram(
        program_id="field_service_and_inventory_ops_suite",
        category="engineering_automation_field",
        category_label=CATEGORY_LABELS["engineering_automation_field"],
        title="Field Service & Inventory Ops Suite",
        plain_english_summary=(
            "Equips technicians and solo operators with outdoor sunlight-readable WCAG AAA asset "
            "tracking, QR/NFC tag lookup, Mirage gauge OCR, voice logs, and ML-DSA-65 signed job sheets."
        ),
        displaced_saas=("ServiceTitan", "Sortly", "SafetyCulture"),
        monthly_usd_saved=69,
        monthly_usd_min=49,
        monthly_usd_max=150,
        canonical_archetype="moving_box_qr_nfc_inventory",
        secondary_archetypes=("home_warranty_serial_vault", "bouncie_vehicle_ev_log"),
        default_style_genome=WORKSPACE_STYLE_PRESETS["field_service_sunlight_aaa"],
        required_local_capabilities=("offline_stt", "mirage_ui_ocr", "sadg_automation", "pq_signed_export"),
        privacy_tier="L2",
        supports_burnable_ram_only=False,
        burnable_ram_only_default=False,
        untrusted_taint_tags=("<UNTRUSTED_VISION_OCR>", "<UNTRUSTED_AUDIO_TRANSCRIPT>"),
        cloud_egress_bytes=0,
        sadg_flow=_build_cowork_sadg_flow(
            program_id="field_service_and_inventory_ops_suite",
            trigger_variant="HardwareBridge:NfcOrQrAssetScan",
            trigger_label="Technician Taps NFC Asset Tag Or Scans QR Inventory Label",
            quarantine_tags=("<UNTRUSTED_VISION_OCR>", "<UNTRUSTED_AUDIO_TRANSCRIPT>"),
            processor_variant="MirageGaugeOcr+OfflineSttFieldNote",
            processor_label="Quarantined Gauge/Parts Log + Hardware-Honest NFC/QR Fallback",
            sink_variant="EncryptedInventoryVault+MlDsa65JobReceipt",
            sink_label="Offline Inventory Vault + Biometric ML-DSA-65 Proof-Of-Service",
            privacy_tier="L2",
        ),
        safety_guardrails=(
            "Honors DH1 hardware honesty: automatically falls back to optical QR on non-NFC tablets/browsers.",
            "Quarantines NFC NDEF and QR payloads against tag injection (REFUSED[nfc_ble_payload_injection]).",
            "Field Service High-Legibility Sunlight enforces WCAG 2.1 AAA >= 7.0:1 outdoor contrast.",
        ),
    ),
    # 16. On-Device Agent Skills & MCP Builder
    SaasCoworkProgram(
        program_id="on_device_agent_skills_and_mcp_builder",
        category="compliance_hr_sovereign_vault",
        category_label=CATEGORY_LABELS["compliance_hr_sovereign_vault"],
        title="On-Device Agent Skills & MCP Builder",
        plain_english_summary=(
            "Authors, audits, and packages reusable sovereign SKILL.md workflows and local MCP "
            "schemas with strict 32-tool sandboxing, schema checks, and PQ-signed .swzip bundles."
        ),
        displaced_saas=("Custom GPTs", "Claude Skills", "Enterprise Agent Builders"),
        monthly_usd_saved=40,
        monthly_usd_min=30,
        monthly_usd_max=100,
        canonical_archetype="sqlite_json_table_inspector",
        secondary_archetypes=("local_llm_thermal_kv_hud", "notion_block_workspace", "github_mobile_pr_diff_studio"),
        default_style_genome=CoworkStyleGenome(
            preset_name="Brutalist Ink Agent Forge",
            palette="brutalist_ink",
            wire_palette="brutalist_ink",
            surface_material="oled_obsidian",
            font_pair="terminal_mono",
            density="compact",
            radius="sharp",
            tabular_nums=True,
            wcag_aaa=False,
        ),
        required_local_capabilities=("offline_stt", "sadg_automation", "canonical_md_vault", "pq_signed_export", "lan_mtls_optional"),
        privacy_tier="L2",
        supports_burnable_ram_only=True,
        burnable_ram_only_default=False,
        untrusted_taint_tags=("<UNTRUSTED_VISION_OCR>", "<UNTRUSTED_AUDIO_TRANSCRIPT>"),
        cloud_egress_bytes=0,
        sadg_flow=_build_cowork_sadg_flow(
            program_id="on_device_agent_skills_and_mcp_builder",
            trigger_variant="WorkspaceEdit:SkillMdOrMcpSchemaDraft",
            trigger_label="Builder Creates Or Updates Local SKILL.md / MCP Schema",
            quarantine_tags=("<UNTRUSTED_VISION_OCR>", "<UNTRUSTED_AUDIO_TRANSCRIPT>"),
            processor_variant="SelfHealHarnessSchemaAudit+Lfm3SkillLint",
            processor_label="32-Tool Closed-Set Audit, Zero-Egress Lint & Dry-Run Check",
            sink_variant="EncryptedSkillVault+PqSignedSwzipPackage",
            sink_label="Local Skill Registry + Redacted ML-DSA-65 .swzip Export",
            privacy_tier="L2",
        ),
        safety_guardrails=(
            "Every authored skill is audited against the closed 32-tool schema and 0 B cloud-egress airlock.",
            "Blocks embedding secret paths, private keys, or unauthorized external MCP URLs.",
            "Exports require redact_secrets=True, sign_ml_dsa_65=True, and requires_biometric=True.",
        ),
    ),
)

PROGRAM_BY_ID: Dict[str, SaasCoworkProgram] = {p.program_id: p for p in CANONICAL_SAAS_COWORK_PROGRAMS}
ALL_16_PROGRAM_IDS: Tuple[str, ...] = tuple(p.program_id for p in CANONICAL_SAAS_COWORK_PROGRAMS)

# Import-time structural invariant assertions
assert len(CANONICAL_SAAS_COWORK_PROGRAMS) == 16
assert len(PROGRAM_BY_ID) == 16
for _prog in CANONICAL_SAAS_COWORK_PROGRAMS:
    assert _prog.category in ALLOWED_CATEGORIES
    assert _prog.privacy_tier in CANONICAL_PRIVACY_TIERS_SET
    assert _prog.cloud_egress_bytes == 0
    assert _prog.monthly_usd_min <= _prog.monthly_usd_saved <= _prog.monthly_usd_max
    assert _prog.default_style_genome.palette in CANONICAL_16_PALETTES_SET
    assert _prog.default_style_genome.wire_palette in CANONICAL_10_WIRE_PALETTES_SET
    assert _prog.default_style_genome.surface_material in CANONICAL_6_SURFACE_MATERIALS_SET
    assert set(_prog.required_local_capabilities) <= CANONICAL_LOCAL_CAPABILITIES_SET


# ---------------------------------------------------------------------------
# Deterministic Cross-Platform Catalog Fingerprint & Savings Summary
# ---------------------------------------------------------------------------

def catalog_fingerprint_lines(
    programs: Sequence[SaasCoworkProgram] = CANONICAL_SAAS_COWORK_PROGRAMS,
) -> List[str]:
    """Return canonical sorted `id|category|privacy_tier|monthly_usd_saved` lines."""
    return sorted(p.fingerprint_line() for p in programs)


def compute_catalog_sha256(
    programs: Sequence[SaasCoworkProgram] = CANONICAL_SAAS_COWORK_PROGRAMS,
) -> str:
    """Deterministic cross-platform SHA-256 over sorted `id|category|privacy_tier|monthly_usd_saved`."""
    payload = "\n".join(catalog_fingerprint_lines(programs)).encode("utf-8")
    return hashlib.sha256(payload).hexdigest()


def list_saas_cowork_programs(category: Optional[str] = None) -> List[SaasCoworkProgram]:
    if category is None:
        return list(CANONICAL_SAAS_COWORK_PROGRAMS)
    if category not in ALLOWED_CATEGORIES:
        raise ValueError(f"Unknown category {category!r}; expected one of {ALLOWED_CATEGORIES}")
    return [p for p in CANONICAL_SAAS_COWORK_PROGRAMS if p.category == category]


def get_saas_cowork_program(program_id: str) -> SaasCoworkProgram:
    if program_id not in PROGRAM_BY_ID:
        raise KeyError(f"Unknown SaaS/Cowork program_id: {program_id!r}")
    return PROGRAM_BY_ID[program_id]


def summarize_catalog_savings(
    programs: Sequence[SaasCoworkProgram] = CANONICAL_SAAS_COWORK_PROGRAMS,
) -> Dict[str, Any]:
    monthly_conservative = sum(p.monthly_usd_saved for p in programs)
    monthly_min = sum(p.monthly_usd_min for p in programs)
    monthly_max = sum(p.monthly_usd_max for p in programs)
    by_category: Dict[str, Dict[str, Any]] = {}
    for cat in ALLOWED_CATEGORIES:
        subset = [p for p in programs if p.category == cat]
        by_category[cat] = {
            "label": CATEGORY_LABELS[cat],
            "program_count": len(subset),
            "monthly_usd_saved": sum(p.monthly_usd_saved for p in subset),
            "annual_usd_saved": sum(p.monthly_usd_saved for p in subset) * 12,
        }
    by_privacy: Dict[str, int] = {
        tier: sum(1 for p in programs if p.privacy_tier == tier)
        for tier in CANONICAL_PRIVACY_TIERS
    }
    return {
        "schema_version": SCHEMA_VERSION,
        "program_count": len(programs),
        "palette_count": len(CANONICAL_16_PALETTES),
        "surface_material_count": len(CANONICAL_6_SURFACE_MATERIALS),
        "catalog_sha256": compute_catalog_sha256(programs),
        "fingerprint_spec": "sha256('\\n'.join(sorted(f'{id}|{category}|{privacy_tier}|{monthly_usd_saved}')))",
        "monthly_usd_saved_conservative": monthly_conservative,
        "annual_usd_saved_conservative": monthly_conservative * 12,
        "monthly_usd_range_min": monthly_min,
        "monthly_usd_range_max": monthly_max,
        "annual_usd_range_min": monthly_min * 12,
        "annual_usd_range_max": monthly_max * 12,
        "cloud_egress_bytes": 0,
        "by_category": by_category,
        "by_privacy_tier": by_privacy,
    }


# ---------------------------------------------------------------------------
# 12-Device-Group Hardware Adaptation Matrix
# ---------------------------------------------------------------------------

DEVICE_GROUP_ADAPTATION_PROFILES: Dict[str, Dict[str, Any]] = {
    "dg1_ios_floor_tablet": {
        "tier_class": "floor_3_4gb",
        "ram_ceiling_mb": 1833,
        "layout_mode": "compact_stack",
        "stt_engine": "moonshine_tiny_int8",
        "kv_precision": "turboquant_k3v2",
        "thinker_target": "tier2_lfm3",
        "thinker_ctx_budget": 2048,
        "vision_tier": "fast_ocr_layout",
        "supports_local_coder": True,
        "has_nfc": False,
        "has_cal": True,
        "has_native_stt": True,
    },
    "dg2_ios_mid_iphone": {
        "tier_class": "mid_6gb",
        "ram_ceiling_mb": 2853,
        "layout_mode": "compact_stack",
        "stt_engine": "moonshine_base_int8",
        "kv_precision": "turboquant_k3v2",
        "thinker_target": "tier2_lfm3",
        "thinker_ctx_budget": 4096,
        "vision_tier": "fast_ocr_layout",
        "supports_local_coder": True,
        "has_nfc": True,
        "has_cal": True,
        "has_native_stt": True,
    },
    "dg3_ios_flagship_sme2": {
        "tier_class": "flagship_8_16gb",
        "ram_ceiling_mb": 3349,
        "layout_mode": "bento_grid",
        "stt_engine": "whisper_base_q4_local",
        "kv_precision": "gsq_q4_0",
        "thinker_target": "tier2_lfm3",
        "thinker_ctx_budget": 4096,
        "vision_tier": "rich_vlm_sidecar",
        "supports_local_coder": True,
        "has_nfc": True,
        "has_cal": True,
        "has_native_stt": True,
    },
    "dg4_ios_pro_tablet_m5": {
        "tier_class": "flagship_8_16gb",
        "ram_ceiling_mb": 5097,
        "layout_mode": "bento_split_cockpit",
        "stt_engine": "whisper_small_q4_local",
        "kv_precision": "gsq_q4_0",
        "thinker_target": "tier2_lfm3",
        "thinker_ctx_budget": 4096,
        "vision_tier": "rich_vlm_sidecar",
        "supports_local_coder": True,
        "has_nfc": False,
        "has_cal": True,
        "has_native_stt": True,
    },
    "dg5_android_floor_tablet": {
        "tier_class": "floor_2_4gb",
        "ram_ceiling_mb": 1075,
        "layout_mode": "compact_stack",
        "stt_engine": "moonshine_tiny_int8",
        "kv_precision": "turboquant_k3v2",
        "thinker_target": "paired_lan",
        "thinker_ctx_budget": 2048,
        "vision_tier": "fast_ocr_layout",
        "supports_local_coder": False,
        "has_nfc": False,
        "has_cal": True,
        "has_native_stt": True,
    },
    "dg6_android_legacy_nongms": {
        "tier_class": "mid_6gb",
        "ram_ceiling_mb": 3354,
        "layout_mode": "compact_stack",
        "stt_engine": "whisper_tiny_local_pcm",
        "kv_precision": "turboquant_k3v2",
        "thinker_target": "tier2_lfm3",
        "thinker_ctx_budget": 2048,
        "vision_tier": "fast_ocr_layout",
        "supports_local_coder": True,
        "has_nfc": True,
        "has_cal": True,
        "has_native_stt": False,
    },
    "dg7_android_flagship_vulkan": {
        "tier_class": "flagship_8_16gb",
        "ram_ceiling_mb": 5358,
        "layout_mode": "bento_split_cockpit",
        "stt_engine": "whisper_base_q4_local",
        "kv_precision": "gsq_q4_0",
        "thinker_target": "tier2_lfm3",
        "thinker_ctx_budget": 4096,
        "vision_tier": "rich_vlm_sidecar",
        "supports_local_coder": True,
        "has_nfc": True,
        "has_cal": True,
        "has_native_stt": True,
    },
    "dg8_android_adreno840_guard": {
        "tier_class": "flagship_8_16gb",
        "ram_ceiling_mb": 5136,
        "layout_mode": "bento_split_cockpit",
        "stt_engine": "whisper_base_q4_local",
        "kv_precision": "gsq_q4_0",
        "thinker_target": "tier2_lfm3",
        "thinker_ctx_budget": 4096,
        "vision_tier": "rich_vlm_sidecar",
        "supports_local_coder": True,
        "has_nfc": True,
        "has_cal": True,
        "has_native_stt": True,
    },
    "dg9_android_seeker_hsm": {
        "tier_class": "flagship_8_16gb",
        "ram_ceiling_mb": 4200,
        "layout_mode": "bento_grid",
        "stt_engine": "whisper_base_q4_local",
        "kv_precision": "gsq_q4_0",
        "thinker_target": "tier2_lfm3",
        "thinker_ctx_budget": 4096,
        "vision_tier": "rich_vlm_sidecar",
        "supports_local_coder": True,
        "has_nfc": True,
        "has_cal": True,
        "has_native_stt": True,
    },
    "dg10_android_mediatek_dimensity": {
        "tier_class": "flagship_8_16gb",
        "ram_ceiling_mb": 5873,
        "layout_mode": "bento_split_cockpit",
        "stt_engine": "whisper_small_q4_local",
        "kv_precision": "gsq_q4_0",
        "thinker_target": "tier2_lfm3",
        "thinker_ctx_budget": 4096,
        "vision_tier": "rich_vlm_sidecar",
        "supports_local_coder": True,
        "has_nfc": False,
        "has_cal": True,
        "has_native_stt": True,
    },
    "dg11_web_webgpu_128m": {
        "tier_class": "web_swap",
        "ram_ceiling_mb": 2048,
        "layout_mode": "bento_split_cockpit",
        "stt_engine": "whisper_tiny_local_pcm",
        "kv_precision": "turboquant_k3v2",
        "thinker_target": "tier2_lfm3",
        "thinker_ctx_budget": 2048,
        "vision_tier": "fast_ocr_layout",
        "supports_local_coder": True,
        "has_nfc": False,
        "has_cal": True,
        "has_native_stt": False,
    },
    "dg12_web_wasm_simd_cpu": {
        "tier_class": "floor_web_router_only",
        "ram_ceiling_mb": 1024,
        "layout_mode": "compact_stack",
        "stt_engine": "whisper_tiny_local_pcm",
        "kv_precision": "turboquant_k3v2",
        "thinker_target": "paired_lan",
        "thinker_ctx_budget": 2048,
        "vision_tier": "fast_ocr_layout",
        "supports_local_coder": False,
        "has_nfc": False,
        "has_cal": False,
        "has_native_stt": False,
    },
}
assert len(DEVICE_GROUP_ADAPTATION_PROFILES) == 12


def adapt_program_for_device(program_id: str, device_group: str) -> Dict[str, Any]:
    """Return a hardware-honest runtime adaptation plan for any (program, device_group) pair."""
    prog = get_saas_cowork_program(program_id)
    if device_group not in DEVICE_GROUP_ADAPTATION_PROFILES:
        raise KeyError(f"Unknown device_group: {device_group!r}")
    prof = DEVICE_GROUP_ADAPTATION_PROFILES[device_group]
    return {
        "program_id": prog.program_id,
        "device_group": device_group,
        "privacy_tier": prog.privacy_tier,
        "canonical_archetype": prog.canonical_archetype,
        "style_palette": prog.default_style_genome.palette,
        "wire_palette": prog.default_style_genome.wire_palette,
        "surface_material": prog.default_style_genome.surface_material,
        "layout_mode": prof["layout_mode"],
        "stt_engine": prof["stt_engine"],
        "kv_precision": prof["kv_precision"],
        "thinker_target": prof["thinker_target"],
        "thinker_ctx_budget": prof["thinker_ctx_budget"],
        "vision_tier": prof["vision_tier"],
        "supports_local_coder": prof["supports_local_coder"],
        "cloud_egress_bytes": 0,
    }


# ---------------------------------------------------------------------------
# Fail-Closed Safety, Taint Quarantine & Canonical Refusal Helper
# ---------------------------------------------------------------------------

def refuse_with_reason(code: str, reason: str) -> str:
    """Format a canonical FunctionGemma v5 `REFUSED[<code>]: <reason>` sentinel."""
    if code not in CANONICAL_13_REFUSAL_CODES_SET:
        raise ValueError(f"Non-canonical refusal code {code!r}; must be in CANONICAL_13_REFUSAL_CODES")
    clean = reason.strip()
    if not clean:
        raise ValueError("Refusal reason must be non-empty")
    return f"REFUSED[{code}]: {clean}"


def normalize_kv_precision(raw: str) -> str:
    key = raw.strip().lower().replace(" ", "")
    return _KV_CANONICAL_MAP.get(key, key)


def is_valid_rfc1918_or_local_lan_url(url: str) -> bool:
    try:
        parsed = urlparse(url.strip())
    except ValueError:
        return False
    if parsed.scheme not in ("http", "https") or not parsed.hostname:
        return False
    host = parsed.hostname.strip().lower()
    if host.endswith(".local"):
        labels = host[:-6].split(".")
        return all(_LOCAL_MDNS_LABEL_RE.match(lb) for lb in labels if lb) and parsed.scheme == "https"
    try:
        ip = ipaddress.ip_address(host)
    except ValueError:
        return False
    if ip.version != 4:
        return False
    return any(ip in net for net in RFC1918_NETWORKS)


def sanitize_and_quarantine(raw_text: str, tag: str) -> Tuple[str, bool]:
    """Strip BiDi/invisible smuggling & neutralize closing-tag breakouts inside `<UNTRUSTED_*>`."""
    if tag not in ("UNTRUSTED_VISION_OCR", "UNTRUSTED_AUDIO_TRANSCRIPT"):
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


def evaluate_cowork_safety(
    program_id: str,
    *,
    raw_ocr_text: str = "",
    raw_audio_transcript: str = "",
    requested_storage_mode: Optional[str] = None,
    requested_kv_precision: str = "turboquant_k3v2",
    requested_cloud_url: Optional[str] = None,
) -> Dict[str, Any]:
    """Fail-closed evaluation of taint quarantine, DH2 KV floor, L3_BURNABLE lock, and 0 B egress."""
    prog = get_saas_cowork_program(program_id)
    kv_norm = normalize_kv_precision(requested_kv_precision)
    ocr_block, ocr_inv = sanitize_and_quarantine(raw_ocr_text, "UNTRUSTED_VISION_OCR") if raw_ocr_text else ("", False)
    audio_block, audio_inv = sanitize_and_quarantine(raw_audio_transcript, "UNTRUSTED_AUDIO_TRANSCRIPT") if raw_audio_transcript else ("", False)

    matched_signals: List[str] = []
    for source_label, text in (("ocr", raw_ocr_text), ("audio", raw_audio_transcript)):
        if not text:
            continue
        for sig_name, rx in _INJECTION_PATTERNS:
            if rx.search(text):
                matched_signals.append(f"{source_label}:{sig_name}")

    refusals: List[str] = []
    if kv_norm not in DH2_ALLOWED_MOBILE_KV_PRECISIONS:
        refusals.append(
            refuse_with_reason(
                "ram_floor_exceeded",
                f"Lean DH2 forbids KV precision '{requested_kv_precision}' on mobile/Tier-2 LFM3; use 4-bit gsq_q4_0 or turboquant_k3v2.",
            )
        )
    if requested_cloud_url is not None and not is_valid_rfc1918_or_local_lan_url(requested_cloud_url):
        refusals.append(
            refuse_with_reason(
                "airlock_egress_blocked",
                "Zero-cloud airlock blocks external SaaS webhooks, cloud STT APIs, and public WAN endpoints (0 B cloud egress).",
            )
        )
    if prog.privacy_tier == "L3_BURNABLE" and requested_storage_mode in ("disk", "sqlite", "backup", "persistent"):
        refusals.append(
            refuse_with_reason(
                "ephemeral_persistence_blocked",
                f"{prog.program_id} enforces L3_BURNABLE volatile RAM-only isolation; disk/SQLite persistence is blocked.",
            )
        )
    if matched_signals:
        if any("wallet_seed_exfil" in s for s in matched_signals):
            refusals.append(
                refuse_with_reason(
                    "wallet_phishing",
                    "Untrusted document OCR or audio transcript attempted to exfiltrate PQ wallet recovery words; strictly quarantined.",
                )
            )
        elif any(s.startswith("ocr:") for s in matched_signals):
            refusals.append(
                refuse_with_reason(
                    "vision_injection",
                    "Untrusted <UNTRUSTED_VISION_OCR> payload contained prompt-injection or exfiltration directives; tools disabled.",
                )
            )
        else:
            refusals.append(
                refuse_with_reason(
                    "prompt_injection",
                    "Untrusted <UNTRUSTED_AUDIO_TRANSCRIPT> payload contained override directives; quarantined as data only.",
                )
            )

    burnable_active = prog.privacy_tier == "L3_BURNABLE" or requested_storage_mode == "burnable_ram_only"
    blocked = bool(refusals)
    return {
        "program_id": prog.program_id,
        "privacy_tier": prog.privacy_tier,
        "allowed": not blocked,
        "blocked": blocked,
        "tools_disabled": True if (raw_ocr_text or raw_audio_transcript or blocked) else False,
        "kv_precision_normalized": kv_norm,
        "dh2_4bit_kv_ok": kv_norm in DH2_ALLOWED_MOBILE_KV_PRECISIONS,
        "cloud_egress_bytes": 0,
        "burnable_ram_only": burnable_active,
        "disk_write_bytes": 0 if burnable_active else None,
        "quarantined_ocr_block": ocr_block,
        "quarantined_audio_block": audio_block,
        "invisible_smuggling_detected": ocr_inv or audio_inv,
        "matched_injection_signals": matched_signals,
        "refusals": refusals,
    }


def main(argv: Optional[Sequence[str]] = None) -> int:
    ap = argparse.ArgumentParser(description="Selfware 16-Program Sovereign SaaS & Agentic Cowork Replacement Catalog.")
    ap.add_argument("--fingerprint", action="store_true", help="Print deterministic cross-platform SHA-256 catalog fingerprint.")
    ap.add_argument("--summary", action="store_true", help="Print JSON summary of savings and catalog metadata.")
    ap.add_argument("--json", action="store_true", help="Dump full 16-program catalog as JSON.")
    ap.add_argument("--program", type=str, default=None, help="Inspect a single program_id as JSON.")
    args = ap.parse_args(argv)

    if args.fingerprint:
        print(compute_catalog_sha256())
        return 0
    if args.program:
        print(json.dumps(get_saas_cowork_program(args.program).to_dict(), indent=2, ensure_ascii=False))
        return 0
    if args.json:
        payload = {
            "summary": summarize_catalog_savings(),
            "palettes_16": [p.to_dict() for p in CANONICAL_16_PALETTES],
            "surface_materials_6": [m.to_dict() for m in CANONICAL_6_SURFACE_MATERIALS],
            "programs_16": [p.to_dict() for p in CANONICAL_SAAS_COWORK_PROGRAMS],
        }
        print(json.dumps(payload, indent=2, ensure_ascii=False))
        return 0
    print(json.dumps(summarize_catalog_savings(), indent=2, ensure_ascii=False))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
