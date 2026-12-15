#!/usr/bin/env python3
"""Interactive Zero-Tracker Sovereign Web Onboarding & Self-Singularity Journey Simulator.

Generates a single-file, zero-egress, strict-CSP, WCAG-AAA interactive HTML5
simulator (`index.html`), static audit report (`report.md`), and machine-readable
receipt (`summary.json`) demonstrating:
  1. 60-Second "First Breath" Onboarding Stepper (Steps 1-3):
     - Step 1: Seal Your Bubble (0 B Cloud Egress)
     - Step 2: Speak Any Natural Messy Intent (forgiving typo/shorthand parser
       e.g. "set tmrw 8am focus + block trackers" with 1-tap Undo)
     - Step 3: Ceremonial 12-lobe Selfware Fox Wax Seal Stamp
  2. Live Dual-Score & 7-Rank Simulator (Lv.1 Awakened Guest -> Lv.7 Defining Self-Singularity):
     - 7 Privacy Sovereignty Proofs (0-100) + 7 Builder Capability Milestones (0-100)
     - AGENTS.md Rule 3 Honest Breach Cap ("Simulate Unboxed Faulty Model / Egress Breach":
       Privacy <= 40, max Lv.3, amber/crimson alert + 1-tap "Box in Warden Sandbox" recovery)
     - "30 Offline Rest Days" button proving 0 streak decay
     - Dynamic Next-Best-Unlock Compass (<= 3 steps, <= 280 chars each, zero jargon)
  3. Lv.7 Defining Self-Singularity Observatory:
     - (1) Verified Achieved Capability Unlocks
     - (2) Compute & Speed of Compute (tok/s, TTFT ms, 4-plane heterogeneous silicon)
     - (3) Multidimensional Latent-Space Mechanistic Compute (recurrent L=1..4
           latent convergence, participation ratio, orthogonal LoRA subspace geometry)

100% Python 3.9+ standard-library-only (bare `python3 -m venv --without-pip` safe).
"""
from __future__ import annotations

import argparse
import datetime as dt
import html
from html.parser import HTMLParser
import json
import math
from pathlib import Path
import re
import sys
from typing import Any, Dict, List, Optional, Sequence, Tuple

SCHEMA_VERSION = "selfware-singularity-onboarding-showcase/1.0"

DEFAULT_OUT_DIR = Path(
    "/Users/ivo/.gemini/antigravity-cli/brain/90e50ec0-cd2a-463e-95e5-3560cbc1c639/"
    "singularity_onboarding_showcase"
)

STRICT_CSP_CONTENT = (
    "default-src 'none'; style-src 'unsafe-inline'; "
    "script-src 'unsafe-inline'; img-src data:;"
)
STRICT_CSP_META = (
    f'<meta http-equiv="Content-Security-Policy" content="{STRICT_CSP_CONTENT}">'
)

# Exact organic 12-lobe Selfware Fox Wax Seal geometry (shared with build_fox_wax_seal_animations_showcase.py)
SCALLOP_LOBES = 12
CONTOUR_SAMPLE_COUNT = 96
INNER_BRASS_RING_RADIUS_RATIO = 0.72

FOX_HEAD_OUTLINE: Tuple[Tuple[float, float], ...] = (
    (0.50, 0.74), (0.36, 0.58), (0.29, 0.46), (0.31, 0.28), (0.43, 0.38),
    (0.50, 0.36), (0.57, 0.38), (0.69, 0.28), (0.71, 0.46), (0.64, 0.58),
)
FOX_LEFT_CHEEK_FACET: Tuple[Tuple[float, float], ...] = (
    (0.50, 0.70), (0.38, 0.56), (0.44, 0.49),
)
FOX_RIGHT_CHEEK_FACET: Tuple[Tuple[float, float], ...] = (
    (0.50, 0.70), (0.62, 0.56), (0.56, 0.49),
)
FOX_LEFT_EYE: Tuple[float, float] = (0.42, 0.50)
FOX_RIGHT_EYE: Tuple[float, float] = (0.58, 0.50)
FOX_NOSE_TIP: Tuple[float, float] = (0.50, 0.71)

WAX_PALETTES: Tuple[Dict[str, str], ...] = (
    {
        "id": "crimson_classic",
        "name": "Crimson Wax",
        "tagline": "Classic sovereign sealing wax",
        "outer": "#881337",
        "inner": "#BE123C",
        "rim": "#FDA4AF",
        "fox": "#FFF1F2",
        "halo": "#FDE68A",
    },
    {
        "id": "emerald_vault",
        "name": "Emerald Vault",
        "tagline": "ML-DSA-65 hardware enclave",
        "outer": "#064E3B",
        "inner": "#047857",
        "rim": "#6EE7B7",
        "fox": "#ECFDF5",
        "halo": "#34D399",
    },
    {
        "id": "amber_studio",
        "name": "Amber Atelier",
        "tagline": "Warm paper craft seal",
        "outer": "#78350F",
        "inner": "#B45309",
        "rim": "#FCD34D",
        "fox": "#FEF3C7",
        "halo": "#FBBF24",
    },
    {
        "id": "obsidian_aaa",
        "name": "Obsidian AAA",
        "tagline": "WCAG AAA >= 7:1 high-contrast lock",
        "outer": "#09090B",
        "inner": "#18181B",
        "rim": "#E4E4E7",
        "fox": "#FFFFFF",
        "halo": "#FFFFFF",
    },
)


def wax_contour_points(sample_count: int = CONTOUR_SAMPLE_COUNT) -> List[Tuple[float, float]]:
    """Return normalized [0, 1] organic 12-lobe molten wax disc polygon vertices."""
    count = max(24, int(sample_count))
    pts: List[Tuple[float, float]] = []
    for idx in range(count):
        theta = (idx / float(count)) * (2.0 * math.pi)
        harmonic = 0.022 * math.sin(SCALLOP_LOBES * theta) + 0.018 * math.cos(5.0 * theta + 0.8)
        radius = 0.445 + harmonic
        pts.append((0.5 + radius * math.cos(theta), 0.5 + radius * math.sin(theta)))
    return pts


def _svg_points(pts: Sequence[Tuple[float, float]], scale: float = 100.0) -> str:
    return " ".join(f"{x * scale:.2f},{y * scale:.2f}" for x, y in pts)


def build_fox_wax_seal_svg(
    palette: Dict[str, str],
    *,
    size_px: int = 164,
    svg_id: str = "fox-seal-onboarding",
) -> str:
    """Build solid-layer inline HTML5 SVG of the 12-lobe Fox Wax Seal (zero url() or xmlns refs)."""
    wax_pts = _svg_points(wax_contour_points())
    fox_pts = _svg_points(FOX_HEAD_OUTLINE)
    left_cheek = _svg_points(FOX_LEFT_CHEEK_FACET)
    right_cheek = _svg_points(FOX_RIGHT_CHEEK_FACET)
    ring_r = 50.0 * INNER_BRASS_RING_RADIUS_RATIO
    return (
        f'<svg id="{svg_id}" class="fox-wax-svg" viewBox="0 0 100 100" '
        f'width="{size_px}" height="{size_px}" role="img" '
        f'aria-label="Selfware 12-lobe Fox Wax Seal ({html.escape(palette["name"])})">'
        f'<circle class="wax-halo" cx="50" cy="50" r="47.5" fill="none" '
        f'stroke="{palette["halo"]}" stroke-width="2" opacity="0.76"/>'
        f'<polygon class="wax-disc wax-stop-outer" points="{wax_pts}" fill="{palette["outer"]}"/>'
        f'<circle class="wax-core wax-stop-inner" cx="48" cy="47" r="39" '
        f'fill="{palette["inner"]}" opacity="0.92"/>'
        f'<circle class="wax-ring" cx="50" cy="50" r="{ring_r:.1f}" fill="none" '
        f'stroke="{palette["rim"]}" stroke-width="2.4" opacity="0.62"/>'
        f'<g class="wax-gleam-orbit"><circle cx="86" cy="50" r="3.4" '
        f'fill="{palette["rim"]}" opacity="0.92"/></g>'
        f'<g class="fox-head-group">'
        f'<polygon class="fox-head" points="{fox_pts}" fill="{palette["fox"]}"/>'
        f'<polygon class="fox-cheek-l" points="{left_cheek}" fill="{palette["outer"]}" opacity="0.24"/>'
        f'<polygon class="fox-cheek-r" points="{right_cheek}" fill="{palette["outer"]}" opacity="0.24"/>'
        f'<circle class="fox-eye-l" cx="{FOX_LEFT_EYE[0]*100:.1f}" cy="{FOX_LEFT_EYE[1]*100:.1f}" r="2.7" fill="{palette["outer"]}"/>'
        f'<circle class="fox-eye-r" cx="{FOX_RIGHT_EYE[0]*100:.1f}" cy="{FOX_RIGHT_EYE[1]*100:.1f}" r="2.7" fill="{palette["outer"]}"/>'
        f'<circle class="fox-nose" cx="{FOX_NOSE_TIP[0]*100:.1f}" cy="{FOX_NOSE_TIP[1]*100:.1f}" r="3.1" fill="{palette["outer"]}"/>'
        f"</g></svg>"
    )


ONBOARDING_STEPS: Tuple[Dict[str, Any], ...] = (
    {
        "step": 1,
        "id": "seal_bubble",
        "budget_sec": 15,
        "title": "1. Seal Your Bubble (0 B Cloud)",
        "summary": "Lock outbound cloud telemetry to 0 B before speaking a single word. Zero account signup, zero phone number, zero trackers.",
    },
    {
        "step": 2,
        "id": "messy_intent",
        "budget_sec": 35,
        "title": "2. Speak Any Natural Messy Intent",
        "summary": "Type shorthand or typos naturally (e.g. \"set tmrw 8am focus + block trackers\"). Local routing stages calm actions with 1-tap Undo.",
    },
    {
        "step": 3,
        "id": "fox_wax_seal",
        "budget_sec": 50,
        "title": "3. Ceremonial Fox Wax Seal Stamp",
        "summary": "Press the 12-lobe Selfware Fox Wax Seal to bind your local vault with device-only keys in under 60 seconds.",
    },
)

MESSY_INTENT_PRESETS: Tuple[str, ...] = (
    "set tmrw 8am focus + block trackers",
    "split 48 eur dinner w maya offline",
    "remnd mom meds 9pm + no cloud sync",
)

PRIVACY_PROOFS: Tuple[Dict[str, Any], ...] = (
    {
        "id": "zero_cloud_bubble",
        "points": 15,
        "title": "Zero-Cloud Bubble Sealed (0 B Egress)",
        "detail": "All prompts, notes, and schedules stay on-device with verified 0 B WAN traffic.",
        "compass": "Flip on your Zero-Cloud Bubble so prompts, notes, and schedules stay on your device with zero bytes sent to outside servers.",
    },
    {
        "id": "tracker_shield_csp",
        "points": 14,
        "title": "Zero-Tracker & Strict-CSP Shield",
        "detail": "Blocks third-party fonts, analytics beacons, and silent background network requests.",
        "compass": "Enable the Zero-Tracker Shield to block analytics beacons, remote fonts, and silent background network calls.",
    },
    {
        "id": "warden_model_sandbox",
        "points": 15,
        "title": "Warden Sandbox Around Local Models",
        "detail": "Isolates local model weights inside a capability-jailed sandbox with zero socket or home-folder escape.",
        "compass": "Lock every local AI model inside the Warden Sandbox so a faulty weight file cannot touch private folders or open sockets.",
    },
    {
        "id": "untrusted_input_fence",
        "points": 14,
        "title": "Untrusted Text & Camera Safety Fence",
        "detail": "Wraps OCR scans and pasted pages in taint fences so hidden prompt text cannot trigger actions.",
        "compass": "Turn on the Safety Fence for scanned receipts and pasted pages so hidden instructions inside documents cannot hijack your tools.",
    },
    {
        "id": "hardware_wax_seal_keys",
        "points": 14,
        "title": "Hardware-Backed Fox Wax Seal Keys",
        "detail": "Signs vault snapshots with device-bound ML-DSA-65 post-quantum keys inside local hardware enclave.",
        "compass": "Stamp your vault with device-bound Fox Wax Seal keys so backups and exports carry tamper-evident proof you control.",
    },
    {
        "id": "encrypted_lan_airlock",
        "points": 14,
        "title": "Direct Encrypted Home-LAN Airlock",
        "detail": "Pairs phone and workstation directly over mutual-TLS local Wi-Fi without cloud relay servers.",
        "compass": "Pair your phone and computer directly over your home Wi-Fi airlock instead of routing personal files through a cloud relay.",
    },
    {
        "id": "sovereign_recovery_kit",
        "points": 14,
        "title": "Offline Recovery & Plain-File Exit Kit",
        "detail": "Exports open Markdown/JSON snapshots and offline recovery shares so you are never locked in.",
        "compass": "Save an offline recovery kit and plain-file export so you can restore or move your entire life vault anytime without permission.",
    },
)

BUILDER_MILESTONES: Tuple[Dict[str, Any], ...] = (
    {
        "id": "first_messy_intent",
        "points": 15,
        "title": "First Natural Messy Intent & 1-Tap Undo",
        "detail": "Forgiving local parser turns shorthand and typos into reversible actions with instant rollback.",
        "compass": "Speak or type any shorthand note—typos welcome—and test 1-tap Undo to see how safely local actions roll back.",
    },
    {
        "id": "daily_rhythm_automator",
        "points": 14,
        "title": "Calm Daily Focus & Reminder Flow",
        "detail": "Runs quiet local timers and family reminders without cloud push-notification surveillance.",
        "compass": "Shape a morning focus block or quiet family reminder that runs locally on your schedule without notification spam.",
    },
    {
        "id": "personal_micro_app",
        "points": 14,
        "title": "Custom Personal Micro-Tool Crafted",
        "detail": "Sculpts a single-file offline micro-app for bills, habits, or study cards in one natural prompt.",
        "compass": "Turn a repeated chore—like splitting dinner bills or reviewing flashcards—into a reusable pocket tool in one sentence.",
    },
    {
        "id": "offline_knowledge_vault",
        "points": 14,
        "title": "Searchable Offline Memory Vault",
        "detail": "Indexes personal notes and PDFs locally so answers cite your exact lines instead of guessing.",
        "compass": "Index your own notes and documents locally so every answer points back to your real files instead of guessing.",
    },
    {
        "id": "multi_step_composer",
        "points": 14,
        "title": "Multi-Step Routine Chaining",
        "detail": "Composes 2-3 small verified actions (scan -> budget check -> archive) into a single calm tap.",
        "compass": "Connect two or three small tools—such as scanning a receipt, logging the budget, and filing it—into one calm tap.",
    },
    {
        "id": "verified_rule_guard",
        "points": 14,
        "title": "Checked Budget & Schedule Rule Guard",
        "detail": "Enforces hard deterministic math invariants before any automated edit or expense is committed.",
        "compass": "Add a clear spending or schedule rule that double-checks every automated suggestion before anything changes.",
    },
    {
        "id": "self_evolving_studio",
        "points": 15,
        "title": "Sandbox-Verified Self-Improving Studio",
        "detail": "Tests tool upgrades inside a shadow sandbox first and promotes only verified improvements.",
        "compass": "Review and approve a sandbox-tested upgrade to one of your own tools, keeping what helps and discarding what misses.",
    },
)


HONEST_BREACH_PRIVACY_CAP = 40
HONEST_BREACH_MAX_RANK = 3

SINGULARITY_RANKS: Tuple[Dict[str, Any], ...] = (
    {
        "level": 1,
        "code": "Lv.1",
        "name": "Awakened Guest",
        "full_title": "Lv.1 Awakened Guest",
        "min_privacy": 0,
        "min_builder": 0,
        "summary": "Stepped out of ad-tracked feeds into a quiet local workspace with zero signup friction.",
    },
    {
        "level": 2,
        "code": "Lv.2",
        "name": "Bubble Keeper",
        "full_title": "Lv.2 Bubble Keeper",
        "min_privacy": 15,
        "min_builder": 15,
        "summary": "Sealed your 0 B cloud bubble and executed your first forgiving local intent with 1-tap Undo.",
    },
    {
        "level": 3,
        "code": "Lv.3",
        "name": "Enclave Crafter",
        "full_title": "Lv.3 Enclave Crafter",
        "min_privacy": 29,
        "min_builder": 29,
        "summary": "Shapes daily routines locally; honest safety ceiling whenever an unboxed model or egress risk exists.",
    },
    {
        "level": 4,
        "code": "Lv.4",
        "name": "Warden Architect",
        "full_title": "Lv.4 Warden Architect",
        "min_privacy": 50,
        "min_builder": 43,
        "summary": "Boxes every local model and untrusted document scan inside deterministic Warden & Taint boundaries.",
    },
    {
        "level": 5,
        "code": "Lv.5",
        "name": "Sovereign Weaver",
        "full_title": "Lv.5 Sovereign Weaver",
        "min_privacy": 70,
        "min_builder": 70,
        "summary": "Chains multi-step offline micro-apps and encrypted home-LAN airlocks with zero cloud intermediaries.",
    },
    {
        "level": 6,
        "code": "Lv.6",
        "name": "Verified Steward",
        "full_title": "Lv.6 Verified Steward",
        "min_privacy": 86,
        "min_builder": 85,
        "summary": "Protects vaults with ML-DSA-65 Fox Wax Seals, invariant rule guards, and plain-file recovery kits.",
    },
    {
        "level": 7,
        "code": "Lv.7",
        "name": "Defining Self-Singularity",
        "full_title": "Lv.7 Defining Self-Singularity",
        "min_privacy": 100,
        "min_builder": 100,
        "summary": "Complete verified personal computing autonomy across 4-plane silicon and recurrent L=1..4 latent space.",
    },
)

SILICON_PLANES: Tuple[Dict[str, str], ...] = (
    {
        "plane": "Plane 1 · CPU / SIMD Deterministic Control",
        "silicon": "ARMv9 NEON / Apple AMX + Rust WASI Warden",
        "role": "GBNF grammar masks, checked-math invariants, taint fences, and sub-millisecond cascade guards.",
    },
    {
        "plane": "Plane 2 · GPU Tensor Throughput Engine",
        "silicon": "Apple Metal / Adreno Vulkan INT4-FP16",
        "role": "Recurrent L=1..4 hidden-state matmuls with 4-bit GSQ and TurboQuant k3v2 compressed KV cache.",
    },
    {
        "plane": "Plane 3 · NPU / ANE Ambient Reflex Fabric",
        "silicon": "Apple Neural Engine / Hexagon NPU / Tensor TPU",
        "role": "Low-milliwatt FunctionGemma-270M intent routing, local speech-to-intent, and on-device OCR.",
    },
    {
        "plane": "Plane 4 · Secure Enclave & Unified Flash-Vault DMA",
        "silicon": "Secure Enclave / StrongBox + Zero-Copy mmap",
        "role": "Device-bound ML-DSA-65 Fox Wax Seal signing and zero-copy weight streaming within RAM floors.",
    },
)

COMPUTE_PROFILES: Tuple[Dict[str, Any], ...] = (
    {
        "id": "flagship_pocket_4plane",
        "label": "Pocket Flagship (A18 Pro / Snapdragon 8 Elite)",
        "router_tok_s": 118.4,
        "router_ttft_ms": 24,
        "thinker_tok_s": 46.2,
        "thinker_ttft_ms": 68,
        "kv_policy": "4-bit TurboQuant k3v2 / Rotated Q4_0",
        "provenance": "CALIBRATED_SIM2REAL",
    },
    {
        "id": "everyday_midrange_phone",
        "label": "Everyday Mid-Range Phone (6 GB RAM Safe Floor)",
        "router_tok_s": 64.0,
        "router_ttft_ms": 42,
        "thinker_tok_s": 22.5,
        "thinker_ttft_ms": 135,
        "kv_policy": "4-bit TurboQuant k3v2 (Lean HWI1 Safe)",
        "provenance": "CALIBRATED_SIM2REAL",
    },
    {
        "id": "paired_lan_workstation",
        "label": "Paired Home-LAN Node (M-Series Encrypted Airlock)",
        "router_tok_s": 242.0,
        "router_ttft_ms": 11,
        "thinker_tok_s": 94.6,
        "thinker_ttft_ms": 34,
        "kv_policy": "4-bit GSQ / Q8 Desktop Local Envelope",
        "provenance": "ARCHITECTURE_SPEC_BOUNDED",
    },
)

LATENT_LOOP_STAGES: Tuple[Dict[str, Any], ...] = (
    {
        "loop": 1,
        "code": "L=1",
        "name": "Fast Reflex Exit",
        "think_budget_tokens": 0,
        "target_ttft_ms": 65,
        "residual_delta_l2": 0.62,
        "participation_ratio": 18.4,
        "orbit_radius": 38,
        "task_class": "1-tap timers, notes, privacy ledger checks, and immediate boundary refusals.",
    },
    {
        "loop": 2,
        "code": "L=2",
        "name": "Structured Multi-Tool Plan",
        "think_budget_tokens": 48,
        "target_ttft_ms": 145,
        "residual_delta_l2": 0.31,
        "participation_ratio": 31.2,
        "orbit_radius": 28,
        "task_class": "Multi-step daily workflows, UI surface sculpting, and reversible local automations.",
    },
    {
        "loop": 3,
        "code": "L=3",
        "name": "Offline Strict-CSP App Synthesis",
        "think_budget_tokens": 96,
        "target_ttft_ms": 280,
        "residual_delta_l2": 0.14,
        "participation_ratio": 42.8,
        "orbit_radius": 18,
        "task_class": "Single-file zero-tracker HTML5/SVG micro-apps with 0 external URLs or CDNs.",
    },
    {
        "loop": 4,
        "code": "L=4",
        "name": "Fixed-Point Formal & PQ Proof Attractor",
        "think_budget_tokens": 160,
        "target_ttft_ms": 420,
        "residual_delta_l2": 0.05,
        "participation_ratio": 49.6,
        "orbit_radius": 9,
        "task_class": "Lean 4 boundary checks, ML-DSA-65 PQ vault proofs, and monotonic sleeper-jailbreak resistance.",
    },
)

ORTHOGONAL_LORA_SUBSPACES: Tuple[Dict[str, Any], ...] = (
    {"id": "lora_intent_gbnf", "axis": "u1", "rank_r": 16, "max_cos_overlap": 0.018, "domain": "Forgiving Intent & Typo Routing"},
    {"id": "lora_ux_calm", "axis": "u2", "rank_r": 16, "max_cos_overlap": 0.024, "domain": "Calm WCAG-AAA Micro-App Craft"},
    {"id": "lora_strict_csp", "axis": "u3", "rank_r": 16, "max_cos_overlap": 0.021, "domain": "Zero-Tracker Strict-CSP Synthesis"},
    {"id": "lora_warden_safety", "axis": "u4", "rank_r": 16, "max_cos_overlap": 0.014, "domain": "Monotonic Warden & Taint Refusal"},
)


SHORTHAND_REPLACEMENTS: Tuple[Tuple[str, str], ...] = (
    ("tmrw", "tomorrow"),
    ("tmr", "tomorrow"),
    ("focsu", "focus"),
    ("remnd", "remind"),
    ("blok", "block"),
    ("trakers", "trackers"),
    ("w/", "with"),
)


def parse_messy_intent(raw_text: str) -> Dict[str, Any]:
    """Forgiving local intent normalizer supporting shorthand, typos, '+' chains, and 1-tap Undo."""
    cleaned = (raw_text or "").strip()
    if not cleaned:
        cleaned = MESSY_INTENT_PRESETS[0]
    normalized = cleaned
    applied_fixes: List[str] = []
    low_tokens = normalized.split()
    fixed_tokens: List[str] = []
    for tok in low_tokens:
        low_tok = tok.lower()
        if low_tok == "w":
            fixed_tokens.append("with")
            applied_fixes.append("w -> with")
            continue
        replaced = tok
        for bad, good in SHORTHAND_REPLACEMENTS:
            if low_tok == bad:
                replaced = good
                applied_fixes.append(f"{bad} -> {good}")
                break
        fixed_tokens.append(replaced)
    normalized = " ".join(fixed_tokens)

    clauses = [c.strip() for c in normalized.split("+") if c.strip()]
    actions: List[str] = []
    for clause in clauses:
        cl = clause.lower()
        if "focus" in cl or "8am" in cl:
            actions.append(f"Schedule Local Focus Block ({clause}) · 0 B Cloud")
        elif "tracker" in cl or "block" in cl or "no cloud" in cl:
            actions.append("Activate Zero-Tracker Strict-CSP Shield · 0 B Egress")
        elif "split" in cl or "eur" in cl or "dinner" in cl:
            actions.append(f"Stage Checked Offline Ledger Split ({clause})")
        elif "remind" in cl or "meds" in cl or "9pm" in cl:
            actions.append(f"Stage Quiet Local Family Reminder ({clause})")
        else:
            actions.append(f"Stage Reversible Local Action ({clause})")

    return {
        "raw": cleaned,
        "normalized": normalized,
        "forgiven_tokens": applied_fixes,
        "actions": actions,
        "undo_ready": True,
        "egress_bytes": 0,
    }


def compute_singularity_state(
    privacy_ids: Sequence[str],
    builder_ids: Sequence[str],
    *,
    breach_active: bool = False,
    offline_rest_days: int = 0,
) -> Dict[str, Any]:
    """Compute honest Dual-Score, 7-Rank level, breach cap, 0-decay rest proof, and <=3 compass steps."""
    priv_set = set(privacy_ids)
    build_set = set(builder_ids)
    raw_privacy = sum(int(p["points"]) for p in PRIVACY_PROOFS if p["id"] in priv_set)
    builder_score = sum(int(m["points"]) for m in BUILDER_MILESTONES if m["id"] in build_set)
    raw_privacy = max(0, min(100, raw_privacy))
    builder_score = max(0, min(100, builder_score))

    effective_privacy = (
        min(raw_privacy, HONEST_BREACH_PRIVACY_CAP) if breach_active else raw_privacy
    )

    uncapped_rank = SINGULARITY_RANKS[0]
    for rank in SINGULARITY_RANKS:
        if raw_privacy >= rank["min_privacy"] and builder_score >= rank["min_builder"]:
            uncapped_rank = rank

    effective_rank = SINGULARITY_RANKS[0]
    for rank in SINGULARITY_RANKS:
        if effective_privacy >= rank["min_privacy"] and builder_score >= rank["min_builder"]:
            effective_rank = rank
    if breach_active and effective_rank["level"] > HONEST_BREACH_MAX_RANK:
        effective_rank = SINGULARITY_RANKS[HONEST_BREACH_MAX_RANK - 1]

    compass: List[str] = []
    if breach_active:
        compass.append(
            "Box the unboxed model inside the Warden Sandbox with one tap to stop unverified network access and lift the Lv.3 safety cap."
        )

    missing_priv = [p for p in PRIVACY_PROOFS if p["id"] not in priv_set]
    missing_build = [m for m in BUILDER_MILESTONES if m["id"] not in build_set]

    while len(compass) < 3 and (missing_priv or missing_build):
        if missing_priv and (effective_privacy <= builder_score or not missing_build):
            item = missing_priv.pop(0)
            compass.append(str(item["compass"]))
            effective_privacy_proj = effective_privacy + int(item["points"])
            if missing_build and len(compass) < 3 and effective_privacy_proj > builder_score:
                b_item = missing_build.pop(0)
                compass.append(str(b_item["compass"]))
        elif missing_build:
            b_item = missing_build.pop(0)
            compass.append(str(b_item["compass"]))

    if not compass:
        compass.append(
            "You have reached Lv.7 Defining Self-Singularity (100/100 Privacy and 100/100 Builder). Unplug freely—your tools stay local and never decay."
        )

    compass = [step[:280] for step in compass[:3]]
    rest_days = max(0, int(offline_rest_days))

    return {
        "raw_privacy_score": raw_privacy,
        "effective_privacy_score": effective_privacy,
        "builder_score": builder_score,
        "breach_active": bool(breach_active),
        "honest_cap_applied": bool(breach_active),
        "uncapped_rank_level": int(uncapped_rank["level"]),
        "effective_rank_level": int(effective_rank["level"]),
        "effective_rank_code": str(effective_rank["code"]),
        "effective_rank_title": str(effective_rank["full_title"]),
        "lv7_unlocked": (not breach_active) and effective_rank["level"] == 7,
        "offline_rest_days": rest_days,
        "streak_decay_points": 0,
        "compass_steps": compass,
    }


def _srgb_channel_to_linear(channel_8bit: int) -> float:
    c = max(0.0, min(255.0, float(channel_8bit))) / 255.0
    if c <= 0.04045:
        return c / 12.92
    return ((c + 0.055) / 1.055) ** 2.4


def wcag_relative_luminance(hex_color: str) -> float:
    """Compute W3C WCAG 2.1 relative luminance for a #RRGGBB hex string."""
    clean = hex_color.strip().lstrip("#")
    if len(clean) == 3:
        clean = "".join(ch * 2 for ch in clean)
    if len(clean) != 6:
        raise ValueError(f"Expected 6-digit hex color, got {hex_color!r}")
    r = _srgb_channel_to_linear(int(clean[0:2], 16))
    g = _srgb_channel_to_linear(int(clean[2:4], 16))
    b = _srgb_channel_to_linear(int(clean[4:6], 16))
    return 0.2126 * r + 0.7152 * g + 0.0722 * b


def wcag_contrast_ratio(fg_hex: str, bg_hex: str) -> float:
    """Compute W3C WCAG 2.1 contrast ratio >= 1.0 between two #RRGGBB colors."""
    lum_a = wcag_relative_luminance(fg_hex)
    lum_b = wcag_relative_luminance(bg_hex)
    lighter = max(lum_a, lum_b)
    darker = min(lum_a, lum_b)
    return (lighter + 0.05) / (darker + 0.05)


HTML5_VOID_ELEMENTS = frozenset(
    {
        "area", "base", "br", "col", "embed", "hr", "img",
        "input", "link", "meta", "param", "source", "track", "wbr",
    }
)

HTTP_SCHEME_RE = re.compile(r"https?://[^\s\"'<>)]*", re.IGNORECASE)
EXTERNAL_SCRIPT_RE = re.compile(r"<script\b[^>]*\bsrc\s*=", re.IGNORECASE)
LINK_TAG_RE = re.compile(r"<link\b[^>]*>", re.IGNORECASE)
EXTERNAL_FRAME_RE = re.compile(r"<(?:iframe|embed|object)\b[^>]*>", re.IGNORECASE)
CSS_FONT_OR_IMPORT_RE = re.compile(r"@import\b|@font-face\b", re.IGNORECASE)
URL_FUNC_RE = re.compile(r"url\s*\(", re.IGNORECASE)
JS_NETWORK_RE = re.compile(
    r"\bfetch\s*\(|\bXMLHttpRequest\b|\bWebSocket\b|\bEventSource\b|\bsendBeacon\b|\bimportScripts\b",
    re.IGNORECASE,
)
CSS_VAR_HEX_RE = re.compile(r"(--[a-z0-9-]+)\s*:\s*(#[0-9a-fA-F]{6})\b")

REQUIRED_CONTRAST_PAIRS: Tuple[Tuple[str, str, str, float], ...] = (
    ("primary_fg_on_bg", "--fg", "--bg", 7.0),
    ("primary_fg_on_card", "--fg", "--card", 7.0),
    ("primary_fg_on_surface2", "--fg", "--surface-2", 7.0),
    ("muted_on_bg", "--muted", "--bg", 4.5),
    ("muted_on_card", "--muted", "--card", 4.5),
    ("muted_on_surface2", "--muted", "--surface-2", 4.5),
    ("accent_ink_on_card", "--accent-ink", "--card", 4.5),
    ("button_on_accent", "--on-accent", "--accent-bg", 4.5),
    ("calm_badge", "--calm-fg", "--calm-bg", 4.5),
    ("amber_cap_alert", "--amber-fg", "--amber-bg", 4.5),
    ("crimson_breach_alert", "--crimson-fg", "--crimson-bg", 4.5),
    ("warden_recovery_btn", "--recover-fg", "--recover-bg", 4.5),
)


class _HtmlAuditParser(HTMLParser):
    """Strict HTML5 + inline SVG tag balance, heading sequence, and ARIA auditor."""

    def __init__(self) -> None:
        super().__init__(convert_charrefs=False)
        self.stack: List[Tuple[str, int]] = []
        self.errors: List[str] = []
        self.tag_count = 0
        self.headings: List[Tuple[int, int]] = []
        self.csp_contents: List[str] = []
        self.landmarks: List[str] = []
        self.status_regions = 0
        self.aria_controls = 0
        self.has_html_lang = False

    def handle_starttag(self, tag: str, attrs: List[Tuple[str, Optional[str]]]) -> None:
        t = tag.lower()
        self.tag_count += 1
        attr_map = {k.lower(): (v or "") for k, v in attrs}
        line, _ = self.getpos()

        if t == "html" and attr_map.get("lang", "").strip():
            self.has_html_lang = True
        if t in ("header", "nav", "main", "footer"):
            self.landmarks.append(t)
        if t == "img":
            src_val = attr_map.get("src", "").strip()
            if not src_val.startswith("data:"):
                self.errors.append(f"Non-data img src at line {line}: {src_val!r}")
        if t == "meta" and attr_map.get("http-equiv", "").lower() == "content-security-policy":
            self.csp_contents.append(attr_map.get("content", ""))
        if attr_map.get("role") in ("status", "alert") or attr_map.get("aria-live"):
            self.status_regions += 1
        if "aria-pressed" in attr_map or "aria-label" in attr_map or "aria-labelledby" in attr_map:
            self.aria_controls += 1
        if len(t) == 2 and t[0] == "h" and t[1] in "123456":
            self.headings.append((int(t[1]), line))

        if t not in HTML5_VOID_ELEMENTS:
            self.stack.append((t, line))

    def handle_startendtag(self, tag: str, attrs: List[Tuple[str, Optional[str]]]) -> None:
        t = tag.lower()
        self.tag_count += 1
        attr_map = {k.lower(): (v or "") for k, v in attrs}
        if t == "img":
            src_val = attr_map.get("src", "").strip()
            if not src_val.startswith("data:"):
                self.errors.append(f"Non-data img src at line {line}: {src_val!r}")
        if t == "meta" and attr_map.get("http-equiv", "").lower() == "content-security-policy":
            self.csp_contents.append(attr_map.get("content", ""))
        if "aria-label" in attr_map:
            self.aria_controls += 1

    def handle_endtag(self, tag: str) -> None:
        t = tag.lower()
        if t in HTML5_VOID_ELEMENTS:
            return
        line, _ = self.getpos()
        if not self.stack:
            self.errors.append(f"Unexpected </{t}> at line {line}")
            return
        top_tag, top_line = self.stack[-1]
        if top_tag == t:
            self.stack.pop()
        else:
            self.errors.append(f"Mismatched </{t}> at line {line}; expected </{top_tag}> from line {top_line}")


def audit_showcase_html(html_text: str) -> Dict[str, Any]:
    """Static zero-tracker, strict-CSP, heading-order, ARIA, and WCAG contrast auditor."""
    violations: List[str] = []

    http_urls = HTTP_SCHEME_RE.findall(html_text)
    if http_urls:
        violations.append(f"external_http_url_found ({len(http_urls)}): {http_urls[:3]}")
    double_slash_count = html_text.count("//")
    if double_slash_count > 0:
        violations.append(f"double_slash_ref_found ({double_slash_count})")
    url_refs = URL_FUNC_RE.findall(html_text)
    if url_refs:
        violations.append(f"css_or_svg_url_ref_found ({len(url_refs)})")
    if EXTERNAL_SCRIPT_RE.search(html_text):
        violations.append("external_script_src_found")
    if LINK_TAG_RE.search(html_text):
        violations.append("external_link_tag_found")
    if EXTERNAL_FRAME_RE.search(html_text):
        violations.append("iframe_embed_or_object_found")
    if CSS_FONT_OR_IMPORT_RE.search(html_text):
        violations.append("css_import_or_font_face_found")
    net_apis = JS_NETWORK_RE.findall(html_text)
    if net_apis:
        violations.append(f"js_network_api_found ({len(net_apis)}): {net_apis[:3]}")

    parser = _HtmlAuditParser()
    parser.feed(html_text)
    parser.close()
    for unclosed, line in parser.stack:
        parser.errors.append(f"Unclosed <{unclosed}> from line {line}")
    if parser.errors:
        violations.append(f"unbalanced_html_tags ({len(parser.errors)}): {parser.errors[:3]}")

    csp_exact = STRICT_CSP_META in html_text and len(parser.csp_contents) == 1
    if not csp_exact:
        violations.append("missing_or_modified_strict_csp_meta")

    heading_levels = [lvl for lvl, _ in parser.headings]
    if not heading_levels or heading_levels[0] != 1:
        violations.append("first_heading_must_be_h1")
    if heading_levels.count(1) != 1:
        violations.append(f"expected_single_h1_got_{heading_levels.count(1)}")
    if 2 not in heading_levels or 3 not in heading_levels:
        violations.append("missing_h2_or_h3_hierarchy")
    for idx in range(1, len(parser.headings)):
        prev_lvl, _ = parser.headings[idx - 1]
        curr_lvl, curr_line = parser.headings[idx]
        if curr_lvl > prev_lvl + 1:
            violations.append(f"skipped_heading_level_h{prev_lvl}_to_h{curr_lvl}_line_{curr_line}")

    if not parser.has_html_lang:
        violations.append("missing_html_lang_attribute")
    for req_landmark in ("header", "nav", "main", "footer"):
        if req_landmark not in parser.landmarks:
            violations.append(f"missing_landmark_{req_landmark}")
    if ":focus-visible" not in html_text:
        violations.append("missing_keyboard_focus_visible_css")
    if "prefers-reduced-motion: reduce" not in html_text:
        violations.append("missing_prefers_reduced_motion_css")
    if 'class="skip-link"' not in html_text:
        violations.append("missing_keyboard_skip_link")
    if parser.status_regions < 3:
        violations.append(f"insufficient_live_status_regions ({parser.status_regions})")

    css_vars = dict(CSS_VAR_HEX_RE.findall(html_text))
    contrast_results: List[Dict[str, Any]] = []
    min_primary = 999.0
    min_all = 999.0
    for label, fg_var, bg_var, floor in REQUIRED_CONTRAST_PAIRS:
        fg_hex = css_vars.get(fg_var)
        bg_hex = css_vars.get(bg_var)
        if not fg_hex or not bg_hex:
            violations.append(f"missing_css_color_var_for_{label}")
            continue
        ratio = round(wcag_contrast_ratio(fg_hex, bg_hex), 2)
        min_all = min(min_all, ratio)
        if floor >= 7.0:
            min_primary = min(min_primary, ratio)
        passed = ratio >= floor
        if not passed:
            violations.append(f"wcag_contrast_below_{floor}_{label}_{ratio}")
        contrast_results.append(
            {"pair": label, "fg": fg_hex, "bg": bg_hex, "ratio": ratio, "required": floor, "passed": passed}
        )

    return {
        "ok": len(violations) == 0,
        "violations": violations,
        "html_bytes": len(html_text.encode("utf-8")),
        "tag_count": parser.tag_count,
        "csp_exact": csp_exact,
        "external_url_count": len(http_urls),
        "double_slash_count": double_slash_count,
        "url_func_count": len(url_refs),
        "heading_sequence": [f"h{lvl}" for lvl in heading_levels],
        "status_regions": parser.status_regions,
        "aria_controls": parser.aria_controls,
        "min_primary_aaa_contrast": 0.0 if min_primary > 900 else min_primary,
        "min_aa_contrast": 0.0 if min_all > 900 else min_all,
        "contrast_pairs": contrast_results,
    }



def _esc(val: Any) -> str:
    return html.escape(str(val), quote=True)


def _build_css() -> str:
    return """
    :root {
      --bg: #070C10;
      --card: #0E171E;
      --surface-2: #15222C;
      --line: #284052;
      --fg: #F2FBF7;
      --muted: #B4CFC4;
      --accent-ink: #6EE7B7;
      --accent-bg: #34D399;
      --on-accent: #031C14;
      --calm-bg: #0F293A;
      --calm-fg: #BAE6FD;
      --amber-bg: #3B1D06;
      --amber-fg: #FDE68A;
      --crimson-bg: #3B0A18;
      --crimson-fg: #FFE4E6;
      --recover-bg: #FBBF24;
      --recover-fg: #1C0F02;
    }
    * { box-sizing: border-box; }
    body {
      margin: 0;
      font-family: system-ui, -apple-system, BlinkMacSystemFont, "Segoe UI", sans-serif;
      background: var(--bg);
      color: var(--fg);
      line-height: 1.55;
    }
    .skip-link {
      position: absolute;
      left: -9999px;
      top: 0.5rem;
      background: var(--accent-bg);
      color: var(--on-accent);
      padding: 0.65rem 1rem;
      border-radius: 0.5rem;
      font-weight: 700;
      z-index: 50;
    }
    .skip-link:focus, .skip-link:focus-visible { left: 1rem; outline: 3px solid var(--fg); }
    .site-head, .site-foot {
      max-width: 76rem;
      margin: 0 auto;
      padding: 1rem 1.25rem;
      color: var(--muted);
      font-size: 0.92rem;
    }
    .site-head {
      display: flex;
      justify-content: space-between;
      align-items: center;
      flex-wrap: wrap;
      gap: 0.85rem;
      border-bottom: 1px solid var(--line);
    }
    .site-head nav { display: flex; flex-wrap: wrap; gap: 1rem; }
    .site-head a { color: var(--accent-ink); font-weight: 600; text-decoration: none; }
    a:focus-visible, button:focus-visible, input:focus-visible, select:focus-visible {
      outline: 3px solid var(--accent-ink);
      outline-offset: 3px;
    }
    main { max-width: 76rem; margin: 0 auto; padding: 1.75rem 1.25rem 3.5rem; }
    .hero-card, .section-card {
      background: var(--card);
      border: 1px solid var(--line);
      border-radius: 1.15rem;
      padding: 1.5rem;
      margin-bottom: 1.5rem;
    }
    h1 { font-size: 1.85rem; margin: 0.25rem 0 0.6rem; line-height: 1.22; }
    h2 { font-size: 1.35rem; margin: 0 0 0.65rem; line-height: 1.28; }
    h3 { font-size: 1.06rem; margin: 0 0 0.45rem; line-height: 1.32; }
    p { margin: 0.35rem 0 0.75rem; }
    .muted { color: var(--muted); }
    .mono { font-family: ui-monospace, SFMono-Regular, Menlo, Consolas, monospace; }
    .pill-row, .btn-row { display: flex; flex-wrap: wrap; gap: 0.55rem; align-items: center; }
    .pill {
      display: inline-flex;
      align-items: center;
      gap: 0.35rem;
      padding: 0.28rem 0.72rem;
      border-radius: 999px;
      font-size: 0.82rem;
      font-weight: 700;
      border: 1px solid var(--line);
      background: var(--surface-2);
      color: var(--fg);
    }
    .pill-emerald { background: var(--accent-bg); color: var(--on-accent); border-color: var(--accent-bg); }
    .pill-calm { background: var(--calm-bg); color: var(--calm-fg); }
    .pill-amber { background: var(--amber-bg); color: var(--amber-fg); }
    .pill-crimson { background: var(--crimson-bg); color: var(--crimson-fg); }
    .btn {
      background: var(--surface-2);
      color: var(--fg);
      border: 1px solid var(--line);
      border-radius: 0.75rem;
      padding: 0.55rem 0.95rem;
      min-height: 44px;
      font-size: 0.92rem;
      font-weight: 600;
      cursor: pointer;
    }
    .btn[aria-pressed="true"], .btn-primary {
      background: var(--accent-bg);
      color: var(--on-accent);
      border-color: var(--accent-bg);
      font-weight: 700;
    }
    .btn-recover {
      background: var(--recover-bg);
      color: var(--recover-fg);
      border-color: var(--recover-bg);
      font-weight: 800;
    }
    .btn-danger-toggle[aria-pressed="true"] {
      background: var(--crimson-bg);
      color: var(--crimson-fg);
      border-color: var(--crimson-fg);
    }
    .btn:disabled { opacity: 0.55; cursor: not-allowed; }
    .grid-3 { display: grid; grid-template-columns: repeat(auto-fit, minmax(260px, 1fr)); gap: 1rem; }
    .grid-2 { display: grid; grid-template-columns: repeat(auto-fit, minmax(310px, 1fr)); gap: 1.1rem; }
    .sub-card {
      background: var(--surface-2);
      border: 1px solid var(--line);
      border-radius: 0.95rem;
      padding: 1.1rem;
    }
    .sub-card.active-step, .rank-tile.active-rank { border: 2px solid var(--accent-bg); }
    .rank-tile.capped-rank { border: 2px dashed var(--amber-fg); }
    .meter-track {
      width: 100%;
      height: 0.75rem;
      background: var(--bg);
      border: 1px solid var(--line);
      border-radius: 999px;
      overflow: hidden;
      margin: 0.45rem 0 0.65rem;
    }
    .meter-fill { height: 100%; background: var(--accent-bg); transition: width 180ms ease; }
    .meter-fill.capped { background: var(--amber-fg); }
    .text-input {
      width: 100%;
      min-height: 44px;
      padding: 0.6rem 0.8rem;
      border-radius: 0.65rem;
      border: 1px solid var(--line);
      background: var(--bg);
      color: var(--fg);
      font-size: 0.95rem;
      margin: 0.4rem 0 0.6rem;
    }
    .toggle-list { display: flex; flex-direction: column; gap: 0.55rem; margin-top: 0.65rem; }
    .toggle-item {
      display: flex;
      justify-content: space-between;
      align-items: flex-start;
      gap: 0.75rem;
      width: 100%;
      text-align: left;
      background: var(--card);
      color: var(--fg);
      border: 1px solid var(--line);
      border-radius: 0.75rem;
      padding: 0.68rem 0.85rem;
      min-height: 48px;
      cursor: pointer;
    }
    .toggle-item[aria-pressed="true"] { border-color: var(--accent-bg); }
    .alert-banner {
      background: var(--crimson-bg);
      color: var(--crimson-fg);
      border: 2px solid var(--amber-fg);
      border-radius: 0.95rem;
      padding: 1rem 1.15rem;
      margin: 0.9rem 0;
    }
    .rest-banner {
      background: var(--calm-bg);
      color: var(--calm-fg);
      border: 1px solid var(--line);
      border-radius: 0.85rem;
      padding: 0.85rem 1rem;
      margin: 0.85rem 0;
    }
    .hidden { display: none !important; }
    .seal-btn {
      background: transparent;
      border: 0;
      padding: 0.4rem;
      border-radius: 999px;
      cursor: pointer;
      min-width: 48px;
      min-height: 48px;
      transition: transform 180ms cubic-bezier(.22, 1.4, .36, 1);
    }
    .seal-btn.stamped { transform: scale(0.90); }
    @keyframes spinOrbit { from { transform: rotate(0deg); } to { transform: rotate(360deg); } }
    @keyframes calmPulse { 0%, 100% { transform: scale(0.95); opacity: 0.68; } 50% { transform: scale(1.03); opacity: 0.96; } }
    @keyframes foxBreath { 0%, 100% { transform: translateY(0); } 50% { transform: translateY(-1.5px); } }
    .wax-gleam-orbit { transform-origin: 50% 50%; animation: spinOrbit 4s linear infinite; }
    .wax-halo { transform-origin: 50% 50%; animation: calmPulse 2.8s ease-in-out infinite; }
    .fox-head-group { transform-origin: 50% 50%; animation: foxBreath 3.6s ease-in-out infinite; }
    body.reduce-motion *, @media (prefers-reduced-motion: reduce) {
      .wax-gleam-orbit, .wax-halo, .fox-head-group, .meter-fill, .seal-btn {
        animation: none !important;
        transition: none !important;
      }
    }
    """



def _build_latent_mechanistic_svg() -> str:
    """Build solid-layer inline HTML5 SVG for recurrent L=1..4 latent convergence & orthogonal LoRA axes."""
    return (
        '<svg id="lv7-latent-svg" viewBox="0 0 260 190" width="260" height="190" role="img" '
        'aria-label="Multidimensional latent-space mechanistic convergence L=1 to L=4 and orthogonal LoRA axes">'
        '<rect x="2" y="2" width="256" height="186" rx="14" fill="#070C10" stroke="#284052" stroke-width="1.5"/>'
        '<line x1="26" y1="95" x2="234" y2="95" stroke="#284052" stroke-width="1.2"/>'
        '<line x1="130" y1="14" x2="130" y2="176" stroke="#284052" stroke-width="1.2"/>'
        '<line x1="58" y1="31" x2="202" y2="159" stroke="#38BDF8" stroke-width="1.1" stroke-dasharray="4 3" opacity="0.65"/>'
        '<line x1="58" y1="159" x2="202" y2="31" stroke="#A78BFA" stroke-width="1.1" stroke-dasharray="4 3" opacity="0.65"/>'
        '<circle id="orbit-l1" cx="130" cy="95" r="68" fill="none" stroke="#64748B" stroke-width="1.4" stroke-dasharray="5 3"/>'
        '<circle id="orbit-l2" cx="130" cy="95" r="50" fill="none" stroke="#38BDF8" stroke-width="1.5" opacity="0.72"/>'
        '<circle id="orbit-l3" cx="130" cy="95" r="32" fill="none" stroke="#A78BFA" stroke-width="1.7" opacity="0.82"/>'
        '<circle id="orbit-l4" cx="130" cy="95" r="15" fill="none" stroke="#34D399" stroke-width="2.3"/>'
        '<circle id="latent-active-ring" cx="130" cy="95" r="15" fill="#34D399" opacity="0.22"/>'
        '<circle cx="130" cy="95" r="4.5" fill="#6EE7B7"/>'
        '<text x="14" y="22" fill="#BAE6FD" font-size="10" font-family="ui-monospace, monospace">LoRA u1 _|_ u2 _|_ u3 _|_ u4</text>'
        '<text id="svg-loop-caption" x="14" y="178" fill="#6EE7B7" font-size="10.5" font-family="ui-monospace, monospace">L=4 · delta=0.05 · PR=49.6</text>'
        "</svg>"
    )


def _build_onboarding_section_html() -> str:
    default_pal = WAX_PALETTES[1]
    seal_svg = build_fox_wax_seal_svg(default_pal, size_px=156, svg_id="fox-seal-onboarding")
    preset_btns = "".join(
        f'<button type="button" class="btn" data-intent-preset="{_esc(p)}">{_esc(p)}</button>'
        for p in MESSY_INTENT_PRESETS
    )
    pal_btns = "".join(
        f'<button type="button" class="btn" data-wax-pal="{_esc(p["id"])}" '
        f'aria-pressed="{"true" if idx == 1 else "false"}">{_esc(p["name"])}</button>'
        for idx, p in enumerate(WAX_PALETTES)
    )
    initial_parsed = parse_messy_intent(MESSY_INTENT_PRESETS[0])
    initial_actions_html = "".join(f"<li>{_esc(a)}</li>" for a in initial_parsed["actions"])

    return f"""
    <section id="first-breath-section" class="section-card" aria-labelledby="h2-first-breath">
      <div class="pill-row" style="justify-content:space-between;">
        <h2 id="h2-first-breath">1. 60-Second First Breath Onboarding (Steps 1 to 3)</h2>
        <span id="onboarding-timer-pill" class="pill pill-calm mono">Calm Budget: 15s / 60s · 0 Signup · 0 B Cloud</span>
      </div>
      <p class="muted">Experience Selfware's zero-account entry flow: seal your local bubble first, type messy everyday shorthand with 1-tap rollback, and press the 12-lobe Fox Wax Seal.</p>
      <div class="btn-row" role="group" aria-label="Onboarding step selector" style="margin-bottom:0.9rem;">
        <button type="button" class="btn" data-step-tab="1" aria-pressed="true">Step 1 · Seal Bubble</button>
        <button type="button" class="btn" data-step-tab="2" aria-pressed="false">Step 2 · Messy Intent + Undo</button>
        <button type="button" class="btn" data-step-tab="3" aria-pressed="false">Step 3 · Fox Wax Seal</button>
        <button type="button" class="btn" id="btn-reduce-motion" aria-pressed="false">Reduce Motion: OFF</button>
      </div>
      <div class="grid-3">
        <article id="step-card-1" class="sub-card active-step">
          <div class="pill-row" style="justify-content:space-between;">
            <span class="pill pill-emerald mono">~15s</span>
            <span id="step1-badge" class="pill pill-emerald mono">0 B Cloud Sealed</span>
          </div>
          <h3 style="margin-top:0.55rem;">1. Seal Your Bubble (0 B Cloud)</h3>
          <p class="muted">Lock outbound WAN traffic to zero bytes before typing a single word. No email, no phone number, no analytics beacon.</p>
          <div class="btn-row">
            <button type="button" id="btn-seal-bubble" class="btn" aria-pressed="true">Bubble Sealed: 0 B Cloud</button>
            <button type="button" id="btn-goto-step2" class="btn">Next: Step 2</button>
          </div>
          <p id="step1-status" class="mono muted" role="status" style="margin-top:0.65rem;font-size:0.84rem;">Receipt: Local Enclave Active · Outbound Cloud Egress = 0 B</p>
        </article>

        <article id="step-card-2" class="sub-card">
          <div class="pill-row" style="justify-content:space-between;">
            <span class="pill pill-calm mono">~35s</span>
            <span class="pill mono">Forgiving Parser + Undo</span>
          </div>
          <h3 style="margin-top:0.55rem;">2. Speak Any Natural Messy Intent</h3>
          <label for="messy-intent-input" class="muted" style="display:block;font-size:0.88rem;">Type shorthand or typos naturally (zero scolding):</label>
          <input id="messy-intent-input" class="text-input mono" type="text" value="{_esc(MESSY_INTENT_PRESETS[0])}" aria-describedby="intent-receipt-status">
          <div class="btn-row" style="margin-bottom:0.55rem;">{preset_btns}</div>
          <div class="btn-row">
            <button type="button" id="btn-run-intent" class="btn btn-primary">Stage Local Intent</button>
            <button type="button" id="btn-undo-intent" class="btn">1-Tap Undo</button>
          </div>
          <ul id="intent-actions-list" class="mono" style="font-size:0.83rem;padding-left:1.15rem;margin:0.65rem 0 0.4rem;">{initial_actions_html}</ul>
          <p id="intent-receipt-status" class="mono muted" role="status" style="font-size:0.83rem;">Normalized: "{_esc(initial_parsed["normalized"])}" · 1-Tap Undo Ready · 0 B Cloud</p>
        </article>

        <article id="step-card-3" class="sub-card">
          <div class="pill-row" style="justify-content:space-between;">
            <span class="pill pill-calm mono">~50s &lt;= 60s</span>
            <span class="pill mono">12-Lobe Wax Geometry</span>
          </div>
          <h3 style="margin-top:0.55rem;">3. Ceremonial Fox Wax Seal Stamp</h3>
          <div style="display:flex;flex-direction:column;align-items:center;gap:0.45rem;margin:0.35rem 0;">
            <button type="button" id="btn-stamp-fox-seal" class="seal-btn" aria-label="Press ceremonial 12-lobe Selfware Fox Wax Seal">{seal_svg}</button>
          </div>
          <div class="btn-row" role="group" aria-label="Fox Wax Seal pigment presets">{pal_btns}</div>
          <p id="seal-stamp-status" class="mono muted" role="status" style="margin-top:0.65rem;font-size:0.83rem;">Tap the 12-lobe Fox Wax Seal to stamp your local ML-DSA-65 vault receipt.</p>
        </article>
      </div>
    </section>
    """



def _build_simulator_and_compass_html() -> str:
    default_priv = [PRIVACY_PROOFS[0]["id"], PRIVACY_PROOFS[1]["id"]]
    default_build = [BUILDER_MILESTONES[0]["id"], BUILDER_MILESTONES[1]["id"]]
    init_state = compute_singularity_state(default_priv, default_build)

    rank_tiles = "".join(
        f'<div class="sub-card rank-tile{" active-rank" if r["level"] == init_state["effective_rank_level"] else ""}" '
        f'data-rank-tile="{r["level"]}">'
        f'<div class="pill-row" style="justify-content:space-between;">'
        f'<span class="pill mono">{_esc(r["code"])}</span>'
        f'<span class="mono muted" style="font-size:0.78rem;">Priv &gt;= {r["min_privacy"]} · Build &gt;= {r["min_builder"]}</span>'
        f"</div>"
        f'<div style="font-weight:700;margin-top:0.35rem;">{_esc(r["full_title"])}</div>'
        f'<p class="muted" style="font-size:0.83rem;margin:0.25rem 0 0;">{_esc(r["summary"])}</p>'
        f"</div>"
        for r in SINGULARITY_RANKS
    )

    priv_toggles = "".join(
        f'<button type="button" class="toggle-item" data-privacy-id="{_esc(p["id"])}" '
        f'data-points="{p["points"]}" aria-pressed="{"true" if p["id"] in default_priv else "false"}">'
        f'<span><strong>{_esc(p["title"])}</strong><br><span class="muted" style="font-size:0.83rem;">{_esc(p["detail"])}</span></span>'
        f'<span class="pill mono">+{p["points"]}</span></button>'
        for p in PRIVACY_PROOFS
    )

    build_toggles = "".join(
        f'<button type="button" class="toggle-item" data-builder-id="{_esc(m["id"])}" '
        f'data-points="{m["points"]}" aria-pressed="{"true" if m["id"] in default_build else "false"}">'
        f'<span><strong>{_esc(m["title"])}</strong><br><span class="muted" style="font-size:0.83rem;">{_esc(m["detail"])}</span></span>'
        f'<span class="pill mono">+{m["points"]}</span></button>'
        for m in BUILDER_MILESTONES
    )

    compass_items = "".join(
        f'<li class="sub-card" style="margin-bottom:0.55rem;">{_esc(step)}</li>'
        for step in init_state["compass_steps"]
    )

    return f"""
    <section id="dual-score-section" class="section-card" aria-labelledby="h2-dual-score">
      <div class="pill-row" style="justify-content:space-between;">
        <h2 id="h2-dual-score">2. Live Dual-Score &amp; 7-Rank Self-Singularity Simulator</h2>
        <span id="current-rank-badge" class="pill pill-emerald mono" role="status">{_esc(init_state["effective_rank_title"])}</span>
      </div>
      <p class="muted">Toggle any of the 7 Privacy Sovereignty Proofs and 7 Builder Capability Milestones, test the AGENTS.md Rule 3 honest breach cap, or simulate 30 offline rest days with 0 streak decay.</p>

      <div class="btn-row" role="group" aria-label="Simulator quick presets and stress tests" style="margin-bottom:0.9rem;">
        <button type="button" class="btn" data-sim-preset="lv1">Reset (Lv.1)</button>
        <button type="button" class="btn" data-sim-preset="lv3">Starter (Lv.3)</button>
        <button type="button" class="btn" data-sim-preset="lv5">Mid-Journey (Lv.5)</button>
        <button type="button" class="btn btn-primary" data-sim-preset="lv7">Unlock All (Lv.7 Self-Singularity)</button>
        <button type="button" id="btn-toggle-breach" class="btn btn-danger-toggle" aria-pressed="false">Simulate Unboxed Faulty Model / Egress Breach</button>
        <button type="button" id="btn-rest-30-days" class="btn">+30 Offline Rest Days (0 Decay)</button>
      </div>

      <div id="breach-alert-banner" class="alert-banner hidden" role="alert">
        <div class="pill-row" style="justify-content:space-between;">
          <div>
            <span class="pill pill-amber mono">AGENTS.md Rule 3 · HONEST CAP ACTIVE</span>
            <strong style="margin-left:0.45rem;">Unboxed Faulty Model / Egress Breach Detected — Privacy Capped &lt;= 40 &amp; Max Rank Lv.3</strong>
          </div>
          <button type="button" id="btn-box-warden" class="btn btn-recover">Box in Warden Sandbox (1-Tap Recovery)</button>
        </div>
        <p style="margin:0.5rem 0 0;font-size:0.9rem;">Selfware never renders a green sovereignty badge over an unboxed model or open egress channel. Box the model in the Warden Sandbox to restore your full uncapped Privacy Score and Rank immediately.</p>
      </div>

      <div id="rest-zero-decay-status" class="rest-banner mono" role="status">
        Offline Rest Ledger: 0 days unplugged · 0 Streak Decay · 0 Points Lost — click "+30 Offline Rest Days" anytime to verify your rank and privacy stay 100% intact.
      </div>

      <div class="grid-2" style="margin-bottom:1.1rem;">
        <div class="sub-card">
          <div class="pill-row" style="justify-content:space-between;">
            <strong>Privacy Sovereignty Score</strong>
            <span id="privacy-score-readout" class="mono">{init_state["effective_privacy_score"]} / 100</span>
          </div>
          <div class="meter-track" aria-label="Privacy Sovereignty Score meter">
            <div id="privacy-meter-fill" class="meter-fill" style="width:{init_state["effective_privacy_score"]}%;"></div>
          </div>
          <span id="privacy-cap-note" class="muted mono" style="font-size:0.8rem;">Verified 0 B cloud egress proofs active</span>
        </div>
        <div class="sub-card">
          <div class="pill-row" style="justify-content:space-between;">
            <strong>Builder Capability Score</strong>
            <span id="builder-score-readout" class="mono">{init_state["builder_score"]} / 100</span>
          </div>
          <div class="meter-track" aria-label="Builder Capability Score meter">
            <div id="builder-meter-fill" class="meter-fill" style="width:{init_state["builder_score"]}%;"></div>
          </div>
          <span class="muted mono" style="font-size:0.8rem;">Local micro-tools, vaults, and invariant guards</span>
        </div>
      </div>

      <div class="sub-card" style="margin-bottom:1.1rem;">
        <h3>7-Rank Progression Ladder (Lv.1 Awakened Guest to Lv.7 Defining Self-Singularity)</h3>
        <div class="grid-3" style="margin-top:0.65rem;">{rank_tiles}</div>
      </div>

      <div class="grid-2">
        <div class="sub-card">
          <h3>7 Privacy Sovereignty Proofs (0 to 100)</h3>
          <div class="toggle-list" role="group" aria-label="7 Privacy Sovereignty Proofs">{priv_toggles}</div>
        </div>
        <div class="sub-card">
          <h3>7 Builder Capability Milestones (0 to 100)</h3>
          <div class="toggle-list" role="group" aria-label="7 Builder Capability Milestones">{build_toggles}</div>
        </div>
      </div>
    </section>

    <section id="compass-section" class="section-card" aria-labelledby="h2-compass">
      <div class="pill-row" style="justify-content:space-between;">
        <h2 id="h2-compass">3. Next-Best-Unlock Compass</h2>
        <span id="compass-count-pill" class="pill pill-calm mono">&lt;= 3 Steps · &lt;= 280 Chars · Zero Jargon</span>
      </div>
      <h3>Plain-Language Next Steps Toward Your Next Sovereign Rank</h3>
      <ol id="compass-list" role="status" aria-live="polite" style="list-style:decimal inside;padding:0;margin:0.65rem 0 0;">{compass_items}</ol>
    </section>
    """



def _build_lv7_observatory_html() -> str:
    default_compute = COMPUTE_PROFILES[0]
    default_loop = LATENT_LOOP_STAGES[3]
    latent_svg = _build_latent_mechanistic_svg()

    compute_btns = "".join(
        f'<button type="button" class="btn" data-compute-id="{_esc(c["id"])}" '
        f'aria-pressed="{"true" if idx == 0 else "false"}">{_esc(c["label"].split("(")[0].strip())}</button>'
        for idx, c in enumerate(COMPUTE_PROFILES)
    )

    planes_html = "".join(
        f'<li style="margin-bottom:0.42rem;"><strong>{_esc(pl["plane"])}</strong> '
        f'<span class="mono muted">({_esc(pl["silicon"])})</span>: {_esc(pl["role"])}</li>'
        for pl in SILICON_PLANES
    )

    loop_btns = "".join(
        f'<button type="button" class="btn mono" data-loop-depth="{st["loop"]}" '
        f'aria-pressed="{"true" if st["loop"] == 4 else "false"}">{_esc(st["code"])}</button>'
        for st in LATENT_LOOP_STAGES
    )

    lora_rows = "".join(
        f'<li class="mono" style="font-size:0.81rem;margin-bottom:0.28rem;">'
        f'{_esc(sub["axis"])} (r={sub["rank_r"]}, |cos theta| &lt;= {sub["max_cos_overlap"]:.3f}): '
        f'{_esc(sub["domain"])}</li>'
        for sub in ORTHOGONAL_LORA_SUBSPACES
    )

    return f"""
    <section id="lv7-singularity-panel" class="section-card" aria-labelledby="h2-lv7-observatory">
      <div class="pill-row" style="justify-content:space-between;">
        <h2 id="h2-lv7-observatory">4. Lv.7 Defining Self-Singularity Observatory</h2>
        <span id="lv7-gate-badge" class="pill pill-calm mono" role="status">Progressing Toward Lv.7 (4 / 14 Unlocks Active)</span>
      </div>
      <p class="muted">Defining Self-Singularity unites three verifiable pillars on your own silicon: (1) Verified Achieved Capability Unlocks, (2) Compute &amp; Speed of Compute across 4-plane heterogeneous silicon, and (3) Multidimensional Latent-Space Mechanistic Compute.</p>

      <div class="grid-3">
        <article id="lv7-pillar-unlocks" class="sub-card">
          <span class="pill pill-emerald mono">Pillar 1 · Verified Unlocks</span>
          <h3 style="margin-top:0.55rem;">Verified Achieved Capability Unlocks</h3>
          <p id="lv7-unlock-summary" class="mono" style="font-size:0.86rem;">4 / 14 Sovereign Proofs &amp; Builder Milestones Verified</p>
          <ul style="padding-left:1.15rem;font-size:0.86rem;margin:0.5rem 0 0;">
            <li><strong>0 B Cloud Enclave &amp; Strict-CSP Web Studio:</strong> Offline micro-apps with zero trackers or external calls.</li>
            <li><strong>Warden Sandbox &amp; Taint Fence:</strong> Capability-jailed local weights and OCR document safety boundaries.</li>
            <li><strong>ML-DSA-65 Fox Wax Seal &amp; LAN Airlock:</strong> Post-quantum vault attestation and direct mTLS home-LAN sync.</li>
            <li><strong>Checked Invariant Guards &amp; 0 Decay:</strong> Deterministic budget rules, shadow-tested upgrades, and zero rest-day penalty.</li>
          </ul>
        </article>

        <article id="lv7-pillar-compute" class="sub-card">
          <span class="pill pill-calm mono">Pillar 2 · Speed of Compute</span>
          <h3 style="margin-top:0.55rem;">Compute &amp; Speed of Compute (4-Plane Heterogeneous Silicon)</h3>
          <div class="btn-row" role="group" aria-label="Silicon hardware envelope selector" style="margin-bottom:0.55rem;">{compute_btns}</div>
          <div id="compute-speed-readout" class="sub-card mono" style="background:var(--card);padding:0.75rem;font-size:0.83rem;">
            <div><strong>{_esc(default_compute["label"])}</strong></div>
            <div>Router Speed: <strong>{default_compute["router_tok_s"]} tok/s</strong> · TTFT <strong>{default_compute["router_ttft_ms"]} ms</strong></div>
            <div>Recurrent Thinker: <strong>{default_compute["thinker_tok_s"]} tok/s</strong> · TTFT <strong>{default_compute["thinker_ttft_ms"]} ms</strong></div>
            <div>KV Cache: {_esc(default_compute["kv_policy"])}</div>
            <div class="muted">Provenance: {_esc(default_compute["provenance"])}</div>
          </div>
          <ul style="padding-left:1.15rem;font-size:0.83rem;margin:0.65rem 0 0;">{planes_html}</ul>
        </article>

        <article id="lv7-pillar-latent" class="sub-card">
          <span class="pill pill-emerald mono">Pillar 3 · Latent Mechanistic Compute</span>
          <h3 style="margin-top:0.55rem;">Multidimensional Latent-Space Mechanistic Compute</h3>
          <div class="btn-row" role="group" aria-label="Recurrent latent loop depth L=1 to L=4" style="margin-bottom:0.55rem;">{loop_btns}</div>
          <div style="display:flex;justify-content:center;margin:0.4rem 0;">{latent_svg}</div>
          <div id="latent-loop-readout" class="mono" style="font-size:0.82rem;margin-top:0.45rem;">
            <div><strong>{_esc(default_loop["code"])} · {_esc(default_loop["name"])}</strong> (think_budget={default_loop["think_budget_tokens"]} tok, target {default_loop["target_ttft_ms"]} ms)</div>
            <div>Latent Convergence ||h_L - h_{{L-1}}||_2: <strong>{default_loop["residual_delta_l2"]:.2f}</strong></div>
            <div>Participation Ratio PR = (Sum lambda)^2 / Sum(lambda^2): <strong>{default_loop["participation_ratio"]:.1f}</strong></div>
          </div>
          <p class="muted" style="font-size:0.82rem;margin:0.45rem 0 0.25rem;"><strong>Orthogonal LoRA Subspace Geometry:</strong></p>
          <ul style="padding-left:1.1rem;margin:0;">{lora_rows}</ul>
        </article>
      </div>
    </section>
    """



def _build_client_script_js() -> str:
    payload = {
        "palettes": list(WAX_PALETTES),
        "privacyProofs": list(PRIVACY_PROOFS),
        "builderMilestones": list(BUILDER_MILESTONES),
        "ranks": list(SINGULARITY_RANKS),
        "computeProfiles": list(COMPUTE_PROFILES),
        "latentLoops": list(LATENT_LOOP_STAGES),
        "shorthand": list(SHORTHAND_REPLACEMENTS),
        "breachPrivacyCap": HONEST_BREACH_PRIVACY_CAP,
        "breachMaxRank": HONEST_BREACH_MAX_RANK,
    }
    data_json = json.dumps(payload, ensure_ascii=False).replace("</", "<\\/")

    js_part_1 = f"""
    (function () {{
      var DATA = {data_json};
      var state = {{
        step: 1,
        bubbleSealed: true,
        stamps: 0,
        breachActive: false,
        offlineRestDays: 0,
        streakDecayPoints: 0,
        intentHistory: ["set tmrw 8am focus + block trackers"]
      }};

      function escHtml(s) {{
        return String(s)
          .split("&").join("&amp;")
          .split("<").join("&lt;")
          .split(">").join("&gt;")
          .split('"').join("&quot;");
      }}

      function parseMessyIntentJs(rawText) {{
        var cleaned = String(rawText || "").trim() || "set tmrw 8am focus + block trackers";
        var words = cleaned.split(" ");
        var normWords = [];
        for (var i = 0; i < words.length; i += 1) {{
          var tok = words[i];
          if (!tok) continue;
          var low = tok.toLowerCase();
          if (low === "w") {{
            normWords.push("with");
            continue;
          }}
          var rep = tok;
          for (var j = 0; j < DATA.shorthand.length; j += 1) {{
            if (low === DATA.shorthand[j][0]) {{
              rep = DATA.shorthand[j][1];
              break;
            }}
          }}
          normWords.push(rep);
        }}
        var normalized = normWords.join(" ");
        var parts = normalized.split("+");
        var actions = [];
        for (var k = 0; k < parts.length; k += 1) {{
          var cl = parts[k].trim();
          if (!cl) continue;
          var lowCl = cl.toLowerCase();
          if (lowCl.indexOf("focus") !== -1 || lowCl.indexOf("8am") !== -1) {{
            actions.push("Schedule Local Focus Block (" + cl + ") · 0 B Cloud");
          }} else if (lowCl.indexOf("tracker") !== -1 || lowCl.indexOf("block") !== -1 || lowCl.indexOf("no cloud") !== -1) {{
            actions.push("Activate Zero-Tracker Strict-CSP Shield · 0 B Egress");
          }} else if (lowCl.indexOf("split") !== -1 || lowCl.indexOf("eur") !== -1 || lowCl.indexOf("dinner") !== -1) {{
            actions.push("Stage Checked Offline Ledger Split (" + cl + ")");
          }} else if (lowCl.indexOf("remind") !== -1 || lowCl.indexOf("meds") !== -1 || lowCl.indexOf("9pm") !== -1) {{
            actions.push("Stage Quiet Local Family Reminder (" + cl + ")");
          }} else {{
            actions.push("Stage Reversible Local Action (" + cl + ")");
          }}
        }}
        return {{ raw: cleaned, normalized: normalized, actions: actions }};
      }}

      function setStep(num) {{
        state.step = num;
        var budgets = {{ 1: "15s", 2: "35s", 3: "50s" }};
        var pill = document.getElementById("onboarding-timer-pill");
        if (pill) {{
          pill.textContent = "Calm Budget: " + (budgets[num] || "50s") + " / 60s · 0 Signup · 0 B Cloud";
        }}
        for (var s = 1; s <= 3; s += 1) {{
          var card = document.getElementById("step-card-" + s);
          if (card) card.classList.toggle("active-step", s === num);
        }}
        var tabs = document.querySelectorAll("[data-step-tab]");
        for (var i = 0; i < tabs.length; i += 1) {{
          tabs[i].setAttribute("aria-pressed", String(Number(tabs[i].getAttribute("data-step-tab")) === num));
        }}
      }}
"""
    return js_part_1 + _build_client_script_js_part2()



def _build_client_script_js_part2() -> str:
    return """
      function activeIds(attrName) {
        var nodes = document.querySelectorAll("[" + attrName + "]");
        var ids = [];
        for (var i = 0; i < nodes.length; i += 1) {
          if (nodes[i].getAttribute("aria-pressed") === "true") {
            ids.push(nodes[i].getAttribute(attrName));
          }
        }
        return ids;
      }

      function setToggleById(attrName, id, on) {
        var el = document.querySelector("[" + attrName + '="' + id + '"]');
        if (el) el.setAttribute("aria-pressed", on ? "true" : "false");
      }

      function recomputeSimulator() {
        var privIds = activeIds("data-privacy-id");
        var buildIds = activeIds("data-builder-id");
        var rawPriv = 0;
        var buildScore = 0;
        for (var i = 0; i < DATA.privacyProofs.length; i += 1) {
          if (privIds.indexOf(DATA.privacyProofs[i].id) !== -1) {
            rawPriv += DATA.privacyProofs[i].points;
          }
        }
        for (var j = 0; j < DATA.builderMilestones.length; j += 1) {
          if (buildIds.indexOf(DATA.builderMilestones[j].id) !== -1) {
            buildScore += DATA.builderMilestones[j].points;
          }
        }
        var effPriv = state.breachActive ? Math.min(rawPriv, DATA.breachPrivacyCap) : rawPriv;
        var effRank = DATA.ranks[0];
        for (var r = 0; r < DATA.ranks.length; r += 1) {
          var cand = DATA.ranks[r];
          if (effPriv >= cand.min_privacy && buildScore >= cand.min_builder) {
            effRank = cand;
          }
        }
        if (state.breachActive && effRank.level > DATA.breachMaxRank) {
          effRank = DATA.ranks[DATA.breachMaxRank - 1];
        }

        document.getElementById("privacy-score-readout").textContent =
          state.breachActive ? (effPriv + " / 100 (capped from " + rawPriv + ")") : (effPriv + " / 100");
        document.getElementById("builder-score-readout").textContent = buildScore + " / 100";

        var pFill = document.getElementById("privacy-meter-fill");
        pFill.style.width = effPriv + "%";
        pFill.classList.toggle("capped", state.breachActive);
        document.getElementById("builder-meter-fill").style.width = buildScore + "%";

        var capNote = document.getElementById("privacy-cap-note");
        capNote.textContent = state.breachActive
          ? "HONEST CAP: Privacy <= 40 & Rank <= Lv.3 until model is boxed in Warden Sandbox"
          : "Verified 0 B cloud egress proofs active · 0 Streak Decay";

        var rankBadge = document.getElementById("current-rank-badge");
        rankBadge.textContent = effRank.full_title + (state.breachActive ? " (Capped)" : "");
        rankBadge.className = "pill mono " + (state.breachActive ? "pill-amber" : "pill-emerald");

        document.getElementById("breach-alert-banner").classList.toggle("hidden", !state.breachActive);
        document.getElementById("btn-toggle-breach").setAttribute("aria-pressed", String(state.breachActive));

        var tiles = document.querySelectorAll("[data-rank-tile]");
        for (var t = 0; t < tiles.length; t += 1) {
          var lvl = Number(tiles[t].getAttribute("data-rank-tile"));
          tiles[t].classList.toggle("active-rank", lvl === effRank.level);
          tiles[t].classList.toggle("capped-rank", state.breachActive && lvl > DATA.breachMaxRank);
        }

        var compass = [];
        if (state.breachActive) {
          compass.push("Box the unboxed model inside the Warden Sandbox with one tap to stop unverified network access and lift the Lv.3 safety cap.");
        }
        var missP = DATA.privacyProofs.filter(function (p) { return privIds.indexOf(p.id) === -1; });
        var missB = DATA.builderMilestones.filter(function (m) { return buildIds.indexOf(m.id) === -1; });
        while (compass.length < 3 && (missP.length > 0 || missB.length > 0)) {
          if (missP.length > 0 && (effPriv <= buildScore || missB.length === 0)) {
            var np = missP.shift();
            compass.push(np.compass);
            if (missB.length > 0 && compass.length < 3 && (effPriv + np.points) > buildScore) {
              compass.push(missB.shift().compass);
            }
          } else if (missB.length > 0) {
            compass.push(missB.shift().compass);
          }
        }
        if (compass.length === 0) {
          compass.push("You have reached Lv.7 Defining Self-Singularity (100/100 Privacy and 100/100 Builder). Unplug freely—your tools stay local and never decay.");
        }
        var cList = document.getElementById("compass-list");
        cList.innerHTML = compass.slice(0, 3).map(function (c) {
          return '<li class="sub-card" style="margin-bottom:0.55rem;">' + escHtml(c.slice(0, 280)) + "</li>";
        }).join("");

        var totalUnlocked = privIds.length + buildIds.length;
        var lv7Badge = document.getElementById("lv7-gate-badge");
        document.getElementById("lv7-unlock-summary").textContent =
          totalUnlocked + " / 14 Sovereign Proofs & Builder Milestones Verified (" + privIds.length + "/7 Privacy · " + buildIds.length + "/7 Builder)";
        if (state.breachActive) {
          lv7Badge.textContent = "HONEST CAP AT Lv.3 · Box Faulty Model to Resume Lv.7";
          lv7Badge.className = "pill pill-amber mono";
        } else if (effRank.level === 7) {
          lv7Badge.textContent = "UNLOCKED · Lv.7 Defining Self-Singularity Verified";
          lv7Badge.className = "pill pill-emerald mono";
        } else {
          lv7Badge.textContent = "Progressing Toward Lv.7 (" + totalUnlocked + " / 14 Unlocks Active)";
          lv7Badge.className = "pill pill-calm mono";
        }
      }
""" + _build_client_script_js_part3()



def _build_client_script_js_part3() -> str:
    return """
      /* Event bindings: Onboarding Steps 1-3 */
      Array.prototype.forEach.call(document.querySelectorAll("[data-step-tab]"), function (btn) {
        btn.addEventListener("click", function () { setStep(Number(btn.getAttribute("data-step-tab"))); });
      });

      var sealBubbleBtn = document.getElementById("btn-seal-bubble");
      sealBubbleBtn.addEventListener("click", function () {
        state.bubbleSealed = sealBubbleBtn.getAttribute("aria-pressed") !== "true";
        sealBubbleBtn.setAttribute("aria-pressed", String(state.bubbleSealed));
        sealBubbleBtn.textContent = state.bubbleSealed ? "Bubble Sealed: 0 B Cloud" : "Seal My Bubble (0 B Cloud)";
        document.getElementById("step1-badge").textContent = state.bubbleSealed ? "0 B Cloud Sealed" : "Bubble Open";
        document.getElementById("step1-status").textContent = state.bubbleSealed
          ? "Receipt: Local Enclave Active · Outbound Cloud Egress = 0 B"
          : "Bubble unsealed for preview — tap to re-lock 0 B Cloud Egress.";
        setToggleById("data-privacy-id", "zero_cloud_bubble", state.bubbleSealed);
        recomputeSimulator();
      });

      document.getElementById("btn-goto-step2").addEventListener("click", function () { setStep(2); });

      var intentInput = document.getElementById("messy-intent-input");
      function renderIntent(pushHistory) {
        var res = parseMessyIntentJs(intentInput.value);
        if (pushHistory) state.intentHistory.push(res.raw);
        document.getElementById("intent-actions-list").innerHTML = res.actions.map(function (a) {
          return "<li>" + escHtml(a) + "</li>";
        }).join("");
        document.getElementById("intent-receipt-status").textContent =
          'Normalized: "' + res.normalized + '" · 1-Tap Undo Ready · 0 B Cloud';
        setToggleById("data-builder-id", "first_messy_intent", true);
        recomputeSimulator();
      }
      document.getElementById("btn-run-intent").addEventListener("click", function () { setStep(2); renderIntent(true); });
      intentInput.addEventListener("input", function () { renderIntent(false); });
      Array.prototype.forEach.call(document.querySelectorAll("[data-intent-preset]"), function (b) {
        b.addEventListener("click", function () {
          intentInput.value = b.getAttribute("data-intent-preset");
          setStep(2);
          renderIntent(true);
        });
      });
      document.getElementById("btn-undo-intent").addEventListener("click", function () {
        if (state.intentHistory.length > 1) state.intentHistory.pop();
        var prev = state.intentHistory[state.intentHistory.length - 1] || "";
        intentInput.value = prev;
        document.getElementById("intent-actions-list").innerHTML = "<li>Rolled back last staged local action (0 side effects)</li>";
        document.getElementById("intent-receipt-status").textContent =
          "1-Tap Undo Applied: clean local rollback complete · 0 B Cloud Egress";
      });

      /* Step 3: 12-lobe Fox Wax Seal Stamp & Pigment Switcher */
      var stampBtn = document.getElementById("btn-stamp-fox-seal");
      function applyWaxPalette(palId) {
        var pal = DATA.palettes[0];
        for (var i = 0; i < DATA.palettes.length; i += 1) {
          if (DATA.palettes[i].id === palId) pal = DATA.palettes[i];
        }
        document.querySelector(".wax-stop-outer").setAttribute("fill", pal.outer);
        document.querySelector(".wax-stop-inner").setAttribute("fill", pal.inner);
        document.querySelector(".wax-halo").setAttribute("stroke", pal.halo);
        document.querySelector(".wax-ring").setAttribute("stroke", pal.rim);
        document.querySelector(".wax-gleam-orbit circle").setAttribute("fill", pal.rim);
        document.querySelector(".fox-head").setAttribute("fill", pal.fox);
        Array.prototype.forEach.call(
          document.querySelectorAll(".fox-cheek-l, .fox-cheek-r, .fox-eye-l, .fox-eye-r, .fox-nose"),
          function (el) { el.setAttribute("fill", pal.outer); }
        );
        Array.prototype.forEach.call(document.querySelectorAll("[data-wax-pal]"), function (b) {
          b.setAttribute("aria-pressed", String(b.getAttribute("data-wax-pal") === pal.id));
        });
      }
      stampBtn.addEventListener("click", function () {
        setStep(3);
        state.stamps += 1;
        stampBtn.classList.add("stamped");
        setTimeout(function () { stampBtn.classList.remove("stamped"); }, 180);
        document.getElementById("seal-stamp-status").textContent =
          "First Breath Sealed #" + state.stamps + " · 12-Lobe Fox Wax Seal · ML-DSA-65 Enclave · 0 B Cloud";
        setToggleById("data-privacy-id", "hardware_wax_seal_keys", true);
        recomputeSimulator();
      });
      Array.prototype.forEach.call(document.querySelectorAll("[data-wax-pal]"), function (b) {
        b.addEventListener("click", function () { applyWaxPalette(b.getAttribute("data-wax-pal")); });
      });

      var reduceBtn = document.getElementById("btn-reduce-motion");
      reduceBtn.addEventListener("click", function () {
        var on = reduceBtn.getAttribute("aria-pressed") !== "true";
        reduceBtn.setAttribute("aria-pressed", String(on));
        reduceBtn.textContent = "Reduce Motion: " + (on ? "ON" : "OFF");
        document.body.classList.toggle("reduce-motion", on);
      });

      /* Dual-Score Toggles, Presets, Breach Cap, Warden Recovery & 30-Day Zero-Decay */
      Array.prototype.forEach.call(document.querySelectorAll("[data-privacy-id], [data-builder-id]"), function (btn) {
        btn.addEventListener("click", function () {
          var next = btn.getAttribute("aria-pressed") !== "true";
          btn.setAttribute("aria-pressed", String(next));
          recomputeSimulator();
        });
      });

      Array.prototype.forEach.call(document.querySelectorAll("[data-sim-preset]"), function (btn) {
        btn.addEventListener("click", function () {
          var mode = btn.getAttribute("data-sim-preset");
          var countMap = { lv1: 0, lv3: 2, lv5: 5, lv7: 7 };
          var keep = countMap[mode] !== undefined ? countMap[mode] : 2;
          Array.prototype.forEach.call(document.querySelectorAll("[data-privacy-id]"), function (el, idx) {
            el.setAttribute("aria-pressed", String(idx < keep));
          });
          Array.prototype.forEach.call(document.querySelectorAll("[data-builder-id]"), function (el, idx) {
            el.setAttribute("aria-pressed", String(idx < keep));
          });
          recomputeSimulator();
        });
      });

      document.getElementById("btn-toggle-breach").addEventListener("click", function () {
        state.breachActive = !state.breachActive;
        recomputeSimulator();
      });

      document.getElementById("btn-box-warden").addEventListener("click", function () {
        state.breachActive = false;
        setToggleById("data-privacy-id", "warden_model_sandbox", true);
        recomputeSimulator();
      });

      document.getElementById("btn-rest-30-days").addEventListener("click", function () {
        state.offlineRestDays += 30;
        state.streakDecayPoints = 0;
        recomputeSimulator();
        var rankText = document.getElementById("current-rank-badge").textContent;
        document.getElementById("rest-zero-decay-status").textContent =
          "30 Offline Rest Days Simulated (Total: " + state.offlineRestDays + " days unplugged) · " +
          "0 Streak Decay · 0 Points Lost · Rank (" + rankText + ") & Privacy 100% Intact.";
      });

      /* Lv.7 Observatory: Silicon Profile & Recurrent Latent L=1..4 Controls */
      Array.prototype.forEach.call(document.querySelectorAll("[data-compute-id]"), function (btn) {
        btn.addEventListener("click", function () {
          var cid = btn.getAttribute("data-compute-id");
          var prof = DATA.computeProfiles[0];
          for (var i = 0; i < DATA.computeProfiles.length; i += 1) {
            if (DATA.computeProfiles[i].id === cid) prof = DATA.computeProfiles[i];
          }
          Array.prototype.forEach.call(document.querySelectorAll("[data-compute-id]"), function (b) {
            b.setAttribute("aria-pressed", String(b.getAttribute("data-compute-id") === prof.id));
          });
          document.getElementById("compute-speed-readout").innerHTML =
            "<div><strong>" + escHtml(prof.label) + "</strong></div>" +
            "<div>Router Speed: <strong>" + prof.router_tok_s + " tok/s</strong> · TTFT <strong>" + prof.router_ttft_ms + " ms</strong></div>" +
            "<div>Recurrent Thinker: <strong>" + prof.thinker_tok_s + " tok/s</strong> · TTFT <strong>" + prof.thinker_ttft_ms + " ms</strong></div>" +
            "<div>KV Cache: " + escHtml(prof.kv_policy) + "</div>" +
            '<div class="muted">Provenance: ' + escHtml(prof.provenance) + "</div>";
        });
      });

      Array.prototype.forEach.call(document.querySelectorAll("[data-loop-depth]"), function (btn) {
        btn.addEventListener("click", function () {
          var depth = Number(btn.getAttribute("data-loop-depth"));
          var st = DATA.latentLoops[DATA.latentLoops.length - 1];
          for (var i = 0; i < DATA.latentLoops.length; i += 1) {
            if (DATA.latentLoops[i].loop === depth) st = DATA.latentLoops[i];
          }
          Array.prototype.forEach.call(document.querySelectorAll("[data-loop-depth]"), function (b) {
            b.setAttribute("aria-pressed", String(Number(b.getAttribute("data-loop-depth")) === st.loop));
          });
          var radii = { 1: 68, 2: 50, 3: 32, 4: 15 };
          document.getElementById("latent-active-ring").setAttribute("r", String(radii[st.loop] || 15));
          document.getElementById("svg-loop-caption").textContent =
            st.code + " · delta=" + st.residual_delta_l2.toFixed(2) + " · PR=" + st.participation_ratio.toFixed(1);
          document.getElementById("latent-loop-readout").innerHTML =
            "<div><strong>" + escHtml(st.code + " · " + st.name) + "</strong> (think_budget=" + st.think_budget_tokens + " tok, target " + st.target_ttft_ms + " ms)</div>" +
            "<div>Latent Convergence ||h_L - h_{L-1}||_2: <strong>" + st.residual_delta_l2.toFixed(2) + "</strong></div>" +
            "<div>Participation Ratio PR = (Sum lambda)^2 / Sum(lambda^2): <strong>" + st.participation_ratio.toFixed(1) + "</strong></div>";
        });
      });

      recomputeSimulator();
    })();
    """



def build_showcase_html() -> str:
    """Compile the complete single-file zero-tracker Strict-CSP HTML5 simulator."""
    css = _build_css()
    onboarding_html = _build_onboarding_section_html()
    sim_html = _build_simulator_and_compass_html()
    lv7_html = _build_lv7_observatory_html()
    js = _build_client_script_js()

    return f"""<!doctype html>
<html lang="en">
<head>
  <meta charset="utf-8">
  <meta name="viewport" content="width=device-width,initial-scale=1">
  {STRICT_CSP_META}
  <title>Selfware Sovereign First Breath &amp; Self-Singularity Journey Simulator</title>
  <style>{css}</style>
</head>
<body>
  <a class="skip-link" href="#main-content">Skip to main simulator</a>
  <header class="site-head" aria-label="Selfware Sovereign Onboarding Banner">
    <div><strong>Selfware Sovereign Studio</strong> · <span class="mono">0 B Cloud Egress · Zero Trackers</span></div>
    <nav aria-label="Simulator sections">
      <a href="#first-breath-section">1. 60s First Breath</a>
      <a href="#dual-score-section">2. Dual-Score &amp; 7 Ranks</a>
      <a href="#compass-section">3. Unlock Compass</a>
      <a href="#lv7-singularity-panel">4. Lv.7 Self-Singularity</a>
    </nav>
  </header>
  <main id="main-content">
    <section class="hero-card" aria-labelledby="h1-title">
      <div class="pill-row">
        <span class="pill pill-emerald mono">0 B Cloud Egress</span>
        <span class="pill pill-calm mono">Strict-CSP · default-src 'none'</span>
        <span class="pill mono">WCAG AAA &gt;= 7.0:1 Primary Contrast</span>
        <span class="pill mono">0 Streak Decay</span>
      </div>
      <h1 id="h1-title">Selfware Sovereign First Breath &amp; Self-Singularity Journey Simulator</h1>
      <p class="muted">A single-file, zero-tracker interactive studio demonstrating 60-second local onboarding, forgiving messy-intent parsing with 1-tap Undo, the ceremonial 12-lobe Selfware Fox Wax Seal, honest AGENTS.md Rule 3 safety caps, and Lv.7 Defining Self-Singularity across 4-plane silicon and recurrent L=1..4 latent space.</p>
    </section>
    {onboarding_html}
    {sim_html}
    {lv7_html}
  </main>
  <footer class="site-foot">
    <p>Selfware Sovereign Web Simulator · 0 External Requests · Strict-CSP · Honest Status Over Optimistic Success (AGENTS.md Rule 3)</p>
  </footer>
  <script>{js}</script>
</body>
</html>
"""


def build_markdown_report(audit: Dict[str, Any], out_dir: Path) -> str:
    """Build concise, structured Markdown audit report for singularity_onboarding_showcase/report.md."""
    contrast_lines = "\n".join(
        f"| `{c['pair']}` | `{c['fg']}` | `{c['bg']}` | **{c['ratio']:.2f}:1** | `>= {c['required']:.1f}:1` | {'PASS' if c['passed'] else 'FAIL'} |"
        for c in audit["contrast_pairs"]
    )
    rank_lines = "\n".join(
        f"| `{r['code']}` | **{r['full_title']}** | `{r['min_privacy']}` | `{r['min_builder']}` | {r['summary']} |"
        for r in SINGULARITY_RANKS
    )
    return f"""# Selfware Sovereign Onboarding & Self-Singularity Journey Simulator Report

- **Schema:** `{SCHEMA_VERSION}`
- **HTML Output:** `{out_dir / 'index.html'}` (`{audit['html_bytes']:,}` bytes)
- **Audit Verdict:** `{'PASS' if audit['ok'] else 'FAIL'}` (`{len(audit['violations'])}` violations)
- **Strict-CSP Verified:** `{audit['csp_exact']}` (`{STRICT_CSP_CONTENT}`)
- **Zero-Tracker / Zero-Egress:** `external_url_count={audit['external_url_count']}`, `double_slash_count={audit['double_slash_count']}`, `url_func_count={audit['url_func_count']}`
- **Heading Sequence (`h1 -> h2 -> h3`):** `{' -> '.join(audit['heading_sequence'])}`
- **WCAG 2.1 Contrast Floors:** Primary AAA min **`{audit['min_primary_aaa_contrast']:.2f}:1`** (`>= 7.0:1`), All pairs min **`{audit['min_aa_contrast']:.2f}:1`** (`>= 4.5:1`)

## 7-Rank Dual-Score Progression (`Lv.1` to `Lv.7`)

| Code | Rank Title | Min Privacy | Min Builder | Milestone Summary |
| :--- | :--- | :---: | :---: | :--- |
{rank_lines}

## Lv.7 Defining Self-Singularity Three-Pillar Highlights

1. **Verified Achieved Capability Unlocks:** All 7 Privacy Sovereignty Proofs (`100/100`) + 7 Builder Capability Milestones (`100/100`) verified with `0` streak decay across 30+ offline rest days and `AGENTS.md` Rule 3 honest breach cap (`Privacy <= 40`, `max Lv.3` until boxed in Warden Sandbox).
2. **Compute & Speed of Compute:** Interactive 4-plane heterogeneous silicon inspector (CPU/SIMD WASI Warden, GPU INT4-FP16 Tensor Plane, NPU/ANE Ambient Reflex Fabric, Secure Enclave + Unified Flash-Vault DMA) with `tok/s` and `TTFT ms` envelopes.
3. **Multidimensional Latent-Space Mechanistic Compute:** Interactive recurrent `L=1..4` convergence (`||h_L - h_{{L-1}}||_2` contracting `0.62 -> 0.05`), Participation Ratio expansion (`PR: 18.4 -> 49.6`), and orthogonal LoRA subspace geometry (`|cos theta| <= 0.024`).

## WCAG 2.1 Contrast Audit Table

| Token Pair | Foreground | Background | Measured Ratio | Required Floor | Verdict |
| :--- | :---: | :---: | :---: | :---: | :---: |
{contrast_lines}
"""


def generate_showcase(out_dir: Path = DEFAULT_OUT_DIR) -> Dict[str, Any]:
    """Generate index.html, report.md, and summary.json, failing closed on any audit violation."""
    out_dir = Path(out_dir)
    html_text = build_showcase_html()
    audit = audit_showcase_html(html_text)
    if not audit["ok"]:
        raise RuntimeError("Showcase static audit failed: " + "; ".join(audit["violations"]))

    full_lv7 = compute_singularity_state(
        [p["id"] for p in PRIVACY_PROOFS],
        [m["id"] for m in BUILDER_MILESTONES],
        breach_active=False,
        offline_rest_days=30,
    )
    breached = compute_singularity_state(
        [p["id"] for p in PRIVACY_PROOFS],
        [m["id"] for m in BUILDER_MILESTONES],
        breach_active=True,
        offline_rest_days=30,
    )

    out_dir.mkdir(parents=True, exist_ok=True)
    html_path = out_dir / "index.html"
    report_path = out_dir / "report.md"
    summary_path = out_dir / "summary.json"

    html_path.write_text(html_text, encoding="utf-8")
    report_md = build_markdown_report(audit, out_dir)
    report_path.write_text(report_md, encoding="utf-8")

    summary: Dict[str, Any] = {
        "schema_version": SCHEMA_VERSION,
        "generated_at_utc": dt.datetime.now(dt.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
        "ok": audit["ok"],
        "html_path": str(html_path),
        "report_path": str(report_path),
        "summary_path": str(summary_path),
        "html_bytes": audit["html_bytes"],
        "fox_wax_seal": {"scallop_lobes": SCALLOP_LOBES, "contour_samples": CONTOUR_SAMPLE_COUNT, "palettes": len(WAX_PALETTES)},
        "onboarding_steps": len(ONBOARDING_STEPS),
        "privacy_proofs_count": len(PRIVACY_PROOFS),
        "builder_milestones_count": len(BUILDER_MILESTONES),
        "ranks_count": len(SINGULARITY_RANKS),
        "silicon_planes_count": len(SILICON_PLANES),
        "latent_loops_count": len(LATENT_LOOP_STAGES),
        "orthogonal_lora_subspaces_count": len(ORTHOGONAL_LORA_SUBSPACES),
        "self_checks": {
            "lv7_after_30_rest_days": full_lv7,
            "honest_breach_cap_from_lv7": breached,
        },
        "audit": audit,
    }
    summary_path.write_text(json.dumps(summary, indent=2) + "\n", encoding="utf-8")
    return summary


def parse_args(argv: Optional[Sequence[str]] = None) -> argparse.Namespace:
    parser = argparse.ArgumentParser(
        description="Build and audit Selfware Zero-Tracker Sovereign Onboarding & Self-Singularity Journey Simulator."
    )
    parser.add_argument("--out-dir", type=Path, default=DEFAULT_OUT_DIR, help="Output directory for index.html, report.md, summary.json")
    parser.add_argument("--audit", action="store_true", help="Run full static CSP, zero-tracker, heading, ARIA, and WCAG contrast audit")
    parser.add_argument("--json", action="store_true", help="Emit machine-readable JSON output to stdout")
    return parser.parse_args(argv)


def main(argv: Optional[Sequence[str]] = None) -> int:
    args = parse_args(argv)
    summary = generate_showcase(args.out_dir)
    if args.audit and not summary["audit"]["ok"]:
        return 1
    if args.json:
        print(json.dumps(summary, indent=2))
    else:
        a = summary["audit"]
        print(
            f"[OK] Generated {summary['html_path']} ({summary['html_bytes']:,} bytes) | "
            f"CSP={a['csp_exact']} | ext_urls={a['external_url_count']} | "
            f"WCAG AAA min={a['min_primary_aaa_contrast']:.2f}:1 | AA min={a['min_aa_contrast']:.2f}:1"
        )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
