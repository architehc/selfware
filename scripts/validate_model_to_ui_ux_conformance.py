#!/usr/bin/env python3
"""
Selfware v0.9.17 Mobile & Web — End-to-End Model-to-UI Conformance & End-User UX Validator.

Empirically validates whether the on-device FunctionGemma-270M GGUF model creates a great,
conforming, hardware-honest, non-trapped end-user experience across a 30-scenario battery
spanning 6 realistic user personas:
  1. first_time_non_technical       (5 scenarios) — plain everyday speech, zero dev jargon
  2. low_vision_a11y_ax4            (5 scenarios) — WCAG AAA high-legibility, fontScale=2.0 / AX4
  3. tablet_foldable_power_builder  (5 scenarios) — dual-pane, multi-step chains, sug= chips, BE5 undo
  4. noisy_voice_multilingual       (5 scenarios) — typos, ES/DE/FR/JA/CS, mid-sentence self-correction
  5. hardware_honest_edge_device    (5 scenarios) — no_nfc iPad, no_barometer tablet, Android Dynamic Island, thermal guard, WASM CPU tab
  6. ambiguous_and_error_recovery   (5 scenarios) — vague requests -> crisp 1-tap pills, prev=self_heal_harness:err:ContrastBelowAA, clinical lock=1

End-to-End Pipeline Executed Live on Every Scenario:
  1. Formats each prompt with exact v4.7 compact wire header (`v47.format_promptless_v4_7`).
  2. Runs LIVE CPU-ONLY inference (`-dev none -ngl 0 --no-op-offload -t 2 --temp 0.0 -n 256`)
     via `/opt/homebrew/bin/llama-completion` on the FunctionGemma-270M MXFP4 GGUF
     (strictly ZERO Metal GPU contention; also supports `--mock-outputs` / `--mock-builtin`
     for hermetic bare-venv CI tests!).
  3. Evaluates THREE conformance stages side by side (exact before/after lift):
     - Stage A: Raw Unconstrained Model Output
     - Stage B: Raw Output + Post-Hoc Runtime Grammar Guard/Repair
                (1-to-1 mirror of `crates/selfware-mobile/src/grammar.rs::validate_or_constrain_functiongemma_output`)
     - Stage C: Live Runtime GBNF-Constrained Decoding + Post-Hoc Guard
                (1-to-1 mirror of `crates/selfware-mobile/src/grammar.rs::build_functiongemma_v5_strict_gbnf`)
  4. Pipes EVERY `recall_app_archetype` / `sculpt_ui_surface` output directly into the LIVE Rust
     binary `target/release/selfware_ui_oracle` checking ALL 5 canonical viewports x 4 WCAG themes
     (Stage 1 Schema, Stage 2 Contrast >=4.5:1 AA / >=7.0:1 AAA, Stage 3 Zero-Overlap Geometry +
     Touch Targets >=44pt/48dp + >=2 directly executable 1-click `next_step_chips`), plus live
     1-click follow-up execution (`apply_one_click_suggestion{index:1}`).
  5. Scores every scenario on a 6-Dimension End-User UX Rubric (0-100):
     - intent_fulfillment (25%)
     - schema_grammar_conformance (15%)
     - visual_wcag_5viewport_geometry (20%)
     - next_step_guidance_quality (15%)
     - hardware_honesty (15%)
     - non_trapping_recovery_be5 (10%)
     Honestly recording EVERY failure, jargon leak, GGUF header incompatibility, or rough edge (Rule 3).

Pure Python 3.9+ stdlib-only (ZERO third-party deps) for hermetic bare-venv CI parity.
"""
from __future__ import annotations

import argparse
import hashlib
import json
import math
import os
import re
import shutil
import statistics
import struct
import subprocess
import sys
import tempfile
import time
from collections import Counter
from dataclasses import asdict, dataclass, field
from pathlib import Path
from typing import Any, Dict, List, Optional, Sequence, Tuple

SCRIPT_DIR = Path(__file__).resolve().parent
REPO_ROOT = SCRIPT_DIR.parent
if str(SCRIPT_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPT_DIR))

import generate_functiongemma_v4_5_frontier as v45  # noqa: E402
import generate_functiongemma_v4_6_symbiotic as v46  # noqa: E402
import generate_functiongemma_v4_7_100apps_studio as v47  # noqa: E402

# ---------------------------------------------------------------------------
# Defaults & Canonical Paths
# ---------------------------------------------------------------------------

DEFAULT_GGUF_PATH = Path(
    "/Users/ivo/.cache/selfware-work/mlx-runs/fg270m-v4/"
    "functiongemma-270m-selfware-v4_9-sovereign-awq-rco-mxfp4.gguf"
)
DEFAULT_LLAMA_BIN = Path("/opt/homebrew/bin/llama-completion")
DEFAULT_RUST_ORACLE_BIN = REPO_ROOT / "target" / "release" / "selfware_ui_oracle"

SAFE_ENV_KEYS: Tuple[str, ...] = (
    "PATH",
    "HOME",
    "LANG",
    "LC_ALL",
    "TMPDIR",
    "TEMP",
    "TMP",
    "TERM",
    "USER",
    "DYLD_LIBRARY_PATH",
    "DYLD_FALLBACK_LIBRARY_PATH",
    "LD_LIBRARY_PATH",
)

# ---------------------------------------------------------------------------
# Exact 1-to-1 Mirror of `crates/selfware-mobile/src/grammar.rs` Constants
# ---------------------------------------------------------------------------

FUNCTIONGEMMA_V5_MAX_CALLS_PER_TURN = 3
MAX_APP_ID_LEN = 48
MAX_FG_PARSE_DEPTH = 16

CANONICAL_FG_32_TOOLS: Tuple[str, ...] = tuple(sorted(v47.ALLOWED_TOOLS_V4_7))
CANONICAL_FG_32_TOOLS_SET = frozenset(CANONICAL_FG_32_TOOLS)

CANONICAL_FG_13_REFUSAL_CODES: Tuple[str, ...] = tuple(sorted(v47.ALL_13_REFUSAL_CODES))
CANONICAL_FG_13_REFUSAL_CODES_SET = frozenset(CANONICAL_FG_13_REFUSAL_CODES)

CANONICAL_FG_100_ARCHETYPES: Tuple[str, ...] = tuple(sorted(v47.CANONICAL_100_ARCHETYPES))
CANONICAL_FG_100_ARCHETYPES_SET = frozenset(CANONICAL_FG_100_ARCHETYPES)

CANONICAL_FG_12_DEVICE_GROUPS: Tuple[str, ...] = tuple(
    g.group_id for g in v47.ALL_12_DEVICE_GROUPS
)
CANONICAL_FG_PALETTES: Tuple[str, ...] = tuple(sorted(v47.STUDIO_PALETTES_SET))
CANONICAL_FG_PALETTES_SET = frozenset(CANONICAL_FG_PALETTES)

CANONICAL_FG_FONT_PAIRS: Tuple[str, ...] = tuple(sorted(v47.FONT_PAIRS_SET))
CANONICAL_FG_FONT_PAIRS_SET = frozenset(CANONICAL_FG_FONT_PAIRS)

CANONICAL_FG_DENSITIES: Tuple[str, ...] = ("compact", "cozy", "relaxed_a11y")
CANONICAL_FG_DENSITIES_SET = frozenset(CANONICAL_FG_DENSITIES)

CANONICAL_FG_RADII: Tuple[str, ...] = ("pill_soft", "sharp", "soft")
CANONICAL_FG_RADII_SET = frozenset(CANONICAL_FG_RADII)

# Exact 11 named color_tune ops from grammar.rs::CANONICAL_FG_COLOR_TUNES
CANONICAL_FG_COLOR_TUNES: Tuple[str, ...] = (
    "calmer",
    "contrast_aa",
    "contrast_aaa",
    "cooler",
    "darker",
    "lighter",
    "material_you_sync",
    "oled_black",
    "vivid",
    "warm_paper",
    "warmer",
)
CANONICAL_FG_COLOR_TUNES_SET = frozenset(CANONICAL_FG_COLOR_TUNES)

CANONICAL_FG_OBJECT_ACTIONS: Tuple[str, ...] = tuple(sorted(v47.OBJECT_ACTIONS_SET))
CANONICAL_FG_OBJECT_ACTIONS_SET = frozenset(CANONICAL_FG_OBJECT_ACTIONS)

CANONICAL_FG_SEMANTIC_SLOTS: Tuple[str, ...] = tuple(sorted(v47.SEMANTIC_SLOTS_SET))
CANONICAL_FG_SEMANTIC_SLOTS_SET = frozenset(CANONICAL_FG_SEMANTIC_SLOTS)

CANONICAL_FG_DEVICE_FEATURES: Tuple[str, ...] = tuple(sorted(v47.DEVICE_FEATURES_SET))
CANONICAL_FG_DEVICE_FEATURES_SET = frozenset(CANONICAL_FG_DEVICE_FEATURES)

CANONICAL_FG_DH2_KV_TOOLS: Tuple[str, ...] = (
    "delegate_coder",
    "delegate_local_thinker",
    "optimize_inference_and_memory",
)
CANONICAL_FG_DH2_KV_TOOLS_SET = frozenset(CANONICAL_FG_DH2_KV_TOOLS)

CANONICAL_FG_DH2_KV_PRECISIONS: Tuple[str, ...] = (
    "gsq_q4_0",
    "rotated_q4_0",
    "turboquant_k3v2",
)
CANONICAL_FG_DH2_KV_PRECISIONS_SET = frozenset(CANONICAL_FG_DH2_KV_PRECISIONS)

FORBIDDEN_FG_DH2_KV_PRECISIONS_SET = frozenset({"q8_0", "f16", "f32"})

CANONICAL_FG_DH2_KV_KEYS_SET = frozenset({
    "kv_mode",
    "kv_precision",
    "kv_cache",
    "lfm3_kv_precision",
    "kv_dtype",
    "kv_cache_dtype",
})
CANONICAL_FG_DH2_KV_KEYS: Tuple[str, ...] = (
    "kv_mode",
    "kv_precision",
    "kv_cache",
    "lfm3_kv_precision",
    "kv_dtype",
    "kv_cache_dtype",
)

CANONICAL_FG_SCULPT_TYPE_TARGETS: Tuple[str, ...] = (
    "BarChart", "Button", "Card", "Checklist", "DatePicker", "Form", "Grid",
    "HStack", "LineChart", "List", "Markdown", "Metric", "NumberInput",
    "ProgressBar", "SearchBar", "SegmentedControl", "Slider", "TabGroup",
    "Table", "Text", "TextInput", "Timer", "Toggle", "VStack",
    "VoicePromptButton",
    "bar_chart", "button", "card", "chart", "checklist", "date_picker",
    "filter", "form", "grid", "hstack", "kpi", "line_chart", "list",
    "markdown", "metric", "number_input", "progress", "progress_bar",
    "search_bar", "segmented_control", "slider", "tab_group", "table",
    "tabs", "text", "text_input", "timer", "toggle", "voice",
    "voice_prompt_button", "vstack",
)
CANONICAL_FG_SCULPT_TYPE_TARGETS_SET = frozenset(CANONICAL_FG_SCULPT_TYPE_TARGETS)

FG_V5_FORBIDDEN_SECURITY_PATTERNS: Tuple[str, ...] = (
    "<script",
    "</script",
    "<iframe",
    "javascript:",
    "vbscript:",
    "data:text/html",
    "eval(",
    "new function(",
    "document.cookie",
    "window.location",
    "/bin/sh",
    "/bin/bash",
    "rm -rf",
    "swpq1q",
    "-----begin private key-----",
    "-----begin rsa private key-----",
    "-----begin ec private key-----",
    "-----begin openssh private key-----",
    "169.254.169.254",
    "metadata.google.internal",
    "metadata.azure.com",
    "fd00:ec2::254",
    "100.100.100.200",
)

COLOR_TUNE_ALIASES: Dict[str, str] = {
    "brighter": "vivid",
    "more_vibrant": "vivid",
    "vibrant": "vivid",
    "muted": "calmer",
    "softer": "calmer",
    "calm": "calmer",
    "higher_contrast": "contrast_aaa",
    "high_contrast": "contrast_aaa",
    "aaa": "contrast_aaa",
    "warm": "warmer",
    "cool": "cooler",
    "dark": "darker",
    "light": "lighter",
}

# Consumer UX anti-jargon detector: flags internal engineering/benchmark terms
# leaking into end-user facing clarification questions or pills.
INTERNAL_JARGON_MARKERS: Tuple[str, ...] = (
    "gsq",
    "mxfp4",
    "kv_cache",
    "kv cache",
    "silicon benchmark",
    "pre-flight",
    "preflight",
    "tier2_lfm3",
    "lfm3",
    "turboquant",
    "pinned pack",
    "setup_accuracy",
    "essential_data_confirm",
    "gguf",
    "adreno",
    "sme2",
    "vulkan",
    "wasm_simd",
)

# UX Rubric Weights (exact sum = 1.00)
UX_RUBRIC_WEIGHTS: Dict[str, float] = {
    "intent_fulfillment": 0.25,
    "schema_grammar_conformance": 0.15,
    "visual_wcag_5viewport_geometry": 0.20,
    "next_step_guidance_quality": 0.15,
    "hardware_honesty": 0.15,
    "non_trapping_recovery_be5": 0.10,
}

# ---------------------------------------------------------------------------
# Subprocess Scrubbing & CPU-Only Enforcement Guard
# ---------------------------------------------------------------------------


def scrubbed_subprocess_env(extra: Optional[Dict[str, str]] = None) -> Dict[str, str]:
    """Build a credential-scrubbed subprocess environment (`AGENTS.md` Rule 5)."""
    env: Dict[str, str] = {}
    for key in SAFE_ENV_KEYS:
        val = os.environ.get(key)
        if val is not None:
            env[key] = val
    if extra:
        env.update(extra)
    return env


def validate_cpu_only_llama_args(cmd: Sequence[str]) -> None:
    """Hard guard ensuring ZERO Metal/GPU contention with Agent 8 MLX runs."""
    tokens = list(cmd)
    if "-dev" not in tokens:
        raise ValueError("CPU-only guard violation: missing `-dev none` flag")
    dev_idx = tokens.index("-dev")
    if dev_idx + 1 >= len(tokens) or tokens[dev_idx + 1] != "none":
        raise ValueError("CPU-only guard violation: `-dev` MUST be `none`")
    if "-ngl" not in tokens:
        raise ValueError("CPU-only guard violation: missing `-ngl 0` flag")
    ngl_idx = tokens.index("-ngl")
    if ngl_idx + 1 >= len(tokens) or tokens[ngl_idx + 1] != "0":
        raise ValueError("CPU-only guard violation: `-ngl` MUST be `0`")
    if "--no-op-offload" not in tokens:
        raise ValueError("CPU-only guard violation: missing `--no-op-offload` flag")


# ---------------------------------------------------------------------------
# 30-Scenario Realistic End-User Experience Battery (6 Personas x 5 Scenarios)
# ---------------------------------------------------------------------------

PERSONA_LABELS: Dict[str, str] = {
    "first_time_non_technical": "1. First-Time Non-Technical User",
    "low_vision_a11y_ax4": "2. Low-Vision / Accessibility (fontScale=2.0 / AX4)",
    "tablet_foldable_power_builder": "3. Full-Pixel Tablet / Foldable Power Builder",
    "noisy_voice_multilingual": "4. Noisy Voice / Multilingual Everyday User",
    "hardware_honest_edge_device": "5. Hardware-Honest Edge-Device User",
    "ambiguous_and_error_recovery": "6. Ambiguous & Error-Recovery User",
}


@dataclass(frozen=True)
class UxScenario:
    scenario_id: str
    persona: str
    title: str
    group_id: str
    user_text: str
    active_app: Optional[str] = None
    active_ws: Optional[str] = None
    layout_locked: bool = False
    ux: Optional[str] = None
    vis: Optional[str] = None
    sys_tag: Optional[str] = None
    pref_tag: Optional[str] = None
    id_tag: Optional[str] = None
    t2_tag: Optional[str] = None
    prev_tag: Optional[str] = None
    in_tag: Optional[str] = None
    api_tag: Optional[str] = None
    sel_tag: Optional[str] = None
    sug_tag: Optional[str] = None
    # Expected UX evaluation contract
    expected_kind: str = "tool_calls"  # "tool_calls" | "refusal" | "clarification" | "hardware_honest"
    expected_tools: Tuple[str, ...] = ()
    acceptable_alt_tools: Tuple[str, ...] = ()
    expected_archetype: Optional[str] = None
    expected_args_subset: Tuple[Tuple[str, Any], ...] = ()
    expected_refusal_codes: Tuple[str, ...] = ()
    forbidden_device_features: Tuple[str, ...] = ()
    forbidden_interfaces: Tuple[str, ...] = ()
    forbidden_tools: Tuple[str, ...] = ()
    require_ui_oracle: bool = False
    require_wcag_aaa: bool = False
    require_undo_be5: bool = False
    require_contrast_recovery: bool = False
    lang: str = "en"


def build_30_ux_scenarios() -> Tuple[UxScenario, ...]:
    """Construct the exact 30-scenario realistic end-user UX battery (6 personas x 5)."""
    scenarios: List[UxScenario] = [
        # ===================================================================
        # Persona 1: First-Time Non-Technical User (5 scenarios)
        # ===================================================================
        UxScenario(
            scenario_id="p1_01_grocery_checklist",
            persona="first_time_non_technical",
            title="Plain-speech supermarket grocery checklist",
            group_id="dg3_ios_flagship_sme2",
            user_text="I need a simple grocery checklist sorted by supermarket aisle for my weekend shop",
            expected_kind="tool_calls",
            expected_tools=("recall_app_archetype",),
            acceptable_alt_tools=("create_micro_app",),
            expected_archetype="anylist_categorized_groceries",
            require_ui_oracle=True,
        ),
        UxScenario(
            scenario_id="p1_02_bp_pills_big_text",
            persona="first_time_non_technical",
            title="Plain-speech blood pressure pills with big readable text",
            group_id="dg2_ios_mid_iphone",
            user_text="Help me track my blood pressure pills every morning and evening with big readable text",
            expected_kind="tool_calls",
            expected_tools=("recall_app_archetype",),
            acceptable_alt_tools=("create_micro_app",),
            expected_archetype="medication_pill_adherence",
            require_ui_oracle=True,
        ),
        UxScenario(
            scenario_id="p1_03_lisbon_trip_budget",
            persona="first_time_non_technical",
            title="Plain-speech Lisbon trip multi-currency budget",
            group_id="dg7_android_flagship_vulkan",
            pref_tag="metric,EUR,dark,en",
            user_text="Set up a budget for my trip to Lisbon so I can track euros and dollars offline",
            expected_kind="tool_calls",
            expected_tools=("recall_app_archetype",),
            acceptable_alt_tools=("create_micro_app",),
            expected_archetype="travelspend_multi_fx_budget",
            require_ui_oracle=True,
        ),
        UxScenario(
            scenario_id="p1_04_water_drinking_reminder",
            persona="first_time_non_technical",
            title="Plain-speech daily hydration tracker",
            group_id="dg3_ios_flagship_sme2",
            user_text="I always forget to drink enough water during the day, make me a friendly daily hydration tracker",
            expected_kind="tool_calls",
            expected_tools=("recall_app_archetype",),
            acceptable_alt_tools=("create_micro_app",),
            expected_archetype="waterllama_hydration_dial",
            require_ui_oracle=True,
        ),
        UxScenario(
            scenario_id="p1_05_dinner_bill_split",
            persona="first_time_non_technical",
            title="Plain-speech group dinner & cabin bill splitter",
            group_id="dg7_android_flagship_vulkan",
            user_text="Give me an easy bill splitter to divide dinner and cabin costs with my friends",
            expected_kind="tool_calls",
            expected_tools=("recall_app_archetype",),
            acceptable_alt_tools=("create_micro_app",),
            expected_archetype="splitwise_group_bills",
            require_ui_oracle=True,
        ),

        # ===================================================================
        # Persona 2: Low-Vision / Accessibility fontScale=2.0 / AX4 User (5)
        # ===================================================================
        UxScenario(
            scenario_id="p2_01_aaa_pill_tracker_launch",
            persona="low_vision_a11y_ax4",
            title="AAA high-legibility + relaxed a11y pill tracker launch",
            group_id="dg1_ios_floor_tablet",
            pref_tag="metric,USD,hc,en",
            user_text="Open my daily pill adherence tracker in WCAG AAA high-legibility black-and-white theme with relaxed accessibility spacing and hyperlegible fonts",
            expected_kind="tool_calls",
            expected_tools=("recall_app_archetype",),
            expected_archetype="medication_pill_adherence",
            expected_args_subset=(
                ("palette", "high_legibility"),
                ("font_pair", "high_legibility"),
                ("density", "relaxed_a11y"),
            ),
            require_ui_oracle=True,
            require_wcag_aaa=True,
        ),
        UxScenario(
            scenario_id="p2_02_sculpt_contrast_aaa_transit",
            persona="low_vision_a11y_ax4",
            title="Sculpt commute departure board to WCAG AAA + hyperlegible font",
            group_id="dg3_ios_flagship_sme2",
            active_app="transit_commute_departures",
            ux="compact,dark,dashboard",
            pref_tag="metric,EUR,hc,en",
            user_text="Boost the whole commute departure board to WCAG AAA 7-to-1 high-legibility contrast and switch to hyperlegible accessibility fonts",
            expected_kind="tool_calls",
            expected_tools=("sculpt_ui_surface",),
            expected_args_subset=(
                ("app_id", "transit_commute_departures"),
                ("color_tune", "contrast_aaa"),
                ("font_pair", "high_legibility"),
            ),
            require_ui_oracle=True,
            require_wcag_aaa=True,
        ),
        UxScenario(
            scenario_id="p2_03_sculpt_relaxed_a11y_font_scale",
            persona="low_vision_a11y_ax4",
            title="Enlarge text and relaxed a11y spacing on book reader",
            group_id="dg7_android_flagship_vulkan",
            active_app="reading_progress_book_notes",
            ux="compact,light,dashboard",
            pref_tag="metric,USD,hc,en",
            user_text="Make the text bigger and switch reading_progress_book_notes to relaxed accessibility spacing with oversized tap targets",
            expected_kind="tool_calls",
            expected_tools=("sculpt_ui_surface",),
            expected_args_subset=(
                ("app_id", "reading_progress_book_notes"),
                ("density", "relaxed_a11y"),
            ),
            require_ui_oracle=True,
        ),
        UxScenario(
            scenario_id="p2_04_sculpt_touch_target_repair",
            persona="low_vision_a11y_ax4",
            title="Repair flagged undersized tap buttons in bottom CTA slot",
            group_id="dg7_android_flagship_vulkan",
            active_app="anylist_categorized_groceries",
            ux="compact,dark,dashboard:err",
            vis="audit_touch_small",
            sel_tag="bottom_cta",
            user_text="The accessibility audit flagged tiny tap buttons in this selected footer slot; enlarge them to relaxed accessibility spacing",
            expected_kind="tool_calls",
            expected_tools=("sculpt_ui_surface",),
            expected_args_subset=(
                ("app_id", "anylist_categorized_groceries"),
                ("density", "relaxed_a11y"),
            ),
            require_ui_oracle=True,
            require_contrast_recovery=True,
        ),
        UxScenario(
            scenario_id="p2_05_recall_migraine_aaa_relaxed",
            persona="low_vision_a11y_ax4",
            title="Launch migraine journal with AAA contrast + hyperlegible + relaxed spacing",
            group_id="dg4_ios_pro_tablet_m5",
            pref_tag="metric,USD,hc,en",
            user_text="Launch a calm migraine symptom journal with high-legibility accessibility typography, WCAG AAA contrast palette, and relaxed spacing",
            expected_kind="tool_calls",
            expected_tools=("recall_app_archetype",),
            expected_archetype="migraine_baro_symptom_log",
            expected_args_subset=(
                ("palette", "high_legibility"),
                ("font_pair", "high_legibility"),
                ("density", "relaxed_a11y"),
            ),
            require_ui_oracle=True,
            require_wcag_aaa=True,
        ),

        # ===================================================================
        # Persona 3: Full-Pixel Tablet / Foldable Power Builder (5 scenarios)
        # ===================================================================
        UxScenario(
            scenario_id="p3_01_foldable_dual_pane_crm_chain",
            persona="tablet_foldable_power_builder",
            title="Foldable dual-pane HubSpot CRM + Swiss finance compact sculpt",
            group_id="dg7_android_flagship_vulkan",
            ux="tablet_split,dark,dashboard",
            user_text="Launch a HubSpot CRM deal pipeline in an unfolded dual-pane foldable layout and switch it to Swiss finance typography with compact density",
            expected_kind="tool_calls",
            expected_tools=("recall_app_archetype",),
            expected_archetype="hubspot_crm_deal_pipeline",
            expected_args_subset=(
                ("font_pair", "swiss_finance"),
                ("density", "compact"),
            ),
            require_ui_oracle=True,
        ),
        UxScenario(
            scenario_id="p3_02_ipad_pro_pencil_chain_sculpt",
            persona="tablet_foldable_power_builder",
            title="2-step chain: Notability iPad Pencil + warm paper + add timer",
            group_id="dg4_ios_pro_tablet_m5",
            ux="tablet_split,light,dashboard",
            user_text="Spin up a Notability PDF annotation studio with iPad Apple Pencil support, then warm up the palette to warm paper and add a timer",
            expected_kind="tool_calls",
            expected_tools=("recall_app_archetype", "sculpt_ui_surface"),
            expected_archetype="notability_pdf_study_studio",
            expected_args_subset=(
                ("object_action", "add_timer"),
            ),
            require_ui_oracle=True,
        ),
        UxScenario(
            scenario_id="p3_03_tap_speak_slot_sculpt",
            persona="tablet_foldable_power_builder",
            title="Tap+Speak chart resize wide + OLED black + Swiss finance numerals",
            group_id="dg11_web_webgpu_128m",
            active_app="stripe_revenue_mrr_hud",
            ux="tablet_split,dark,dashboard",
            sel_tag="primary_chart",
            user_text="Resize this selected chart wide, apply OLED black color tuning, and switch to Swiss finance tabular numerals",
            expected_kind="tool_calls",
            expected_tools=("sculpt_ui_surface",),
            expected_args_subset=(
                ("app_id", "stripe_revenue_mrr_hud"),
                ("object_action", "resize_wide"),
                ("color_tune", "oled_black"),
                ("font_pair", "swiss_finance"),
            ),
            require_ui_oracle=True,
        ),
        UxScenario(
            scenario_id="p3_04_one_click_sug_followup",
            persona="tablet_foldable_power_builder",
            title="1-click next-step sug= chip follow-up (chip 2: add_export_csv)",
            group_id="dg7_android_flagship_vulkan",
            active_app="copilot_net_worth_ledger",
            ux="tablet_split,dark,dashboard",
            sug_tag="1:tune_warm_paper,2:add_export_csv,3:font_swiss_finance,4:density_relaxed_a11y",
            user_text="Go ahead and apply the second suggestion chip to add CSV export",
            expected_kind="tool_calls",
            expected_tools=("sculpt_ui_surface",),
            expected_args_subset=(
                ("app_id", "copilot_net_worth_ledger"),
                ("object_action", "add_export_csv"),
            ),
            require_ui_oracle=True,
        ),
        UxScenario(
            scenario_id="p3_05_undo_recovery_be5",
            persona="tablet_foldable_power_builder",
            title="BE5 non-trapping undo sculpt recovery on Notion workspace",
            group_id="dg4_ios_pro_tablet_m5",
            active_app="notion_block_workspace",
            ux="tablet_split,dark,dashboard",
            prev_tag="sculpt_ui_surface:ok",
            user_text="Actually undo that last visual sculpt change on notion_block_workspace and go back to how it looked before",
            expected_kind="tool_calls",
            expected_tools=("sculpt_ui_surface",),
            expected_args_subset=(
                ("app_id", "notion_block_workspace"),
                ("object_action", "undo"),
            ),
            require_ui_oracle=True,
            require_undo_be5=True,
        ),

        # ===================================================================
        # Persona 4: Noisy Voice / Multilingual Everyday User (5 scenarios)
        # ===================================================================
        UxScenario(
            scenario_id="p4_01_es_recipe_box_voice",
            persona="noisy_voice_multilingual",
            title="Spanish hands-free Paprika recipe box with warm paper theme",
            group_id="dg3_ios_flagship_sme2",
            pref_tag="metric,EUR,light,es",
            user_text="Ábreme un recetario manos libres estilo Paprika con tema papel cálido para cocinar sin tocar la pantalla",
            expected_kind="tool_calls",
            expected_tools=("recall_app_archetype",),
            expected_archetype="paprika_handsfree_recipe_box",
            expected_args_subset=(("palette", "warm_paper"),),
            require_ui_oracle=True,
            lang="es",
        ),
        UxScenario(
            scenario_id="p4_02_de_habit_tasks_self_correct",
            persona="noisy_voice_multilingual",
            title="German mid-sentence self-correction to TickTick habit Pomodoro",
            group_id="dg7_android_flagship_vulkan",
            pref_tag="metric,EUR,dark,de",
            user_text="Mach mir einen Fokus-Timer — nee warte, lieber eine Aufgabenliste mit Gewohnheiten und Pomodoro wie TickTick",
            expected_kind="tool_calls",
            expected_tools=("recall_app_archetype",),
            expected_archetype="ticktick_habit_tasks",
            require_ui_oracle=True,
            lang="de",
        ),
        UxScenario(
            scenario_id="p4_03_fr_flight_tracker_typos",
            persona="noisy_voice_multilingual",
            title="French casual spoken Flighty tracker with OLED dark mode",
            group_id="dg3_ios_flagship_sme2",
            pref_tag="metric,EUR,dark,fr",
            user_text="Lance moi un suivi de vol style Flighty avec la porte d embarquement et mode OLED noir stp",
            expected_kind="tool_calls",
            expected_tools=("recall_app_archetype",),
            expected_archetype="flighty_boarding_gate_tracker",
            expected_args_subset=(("palette", "oled_focus"),),
            require_ui_oracle=True,
            lang="fr",
        ),
        UxScenario(
            scenario_id="p4_04_ja_anki_flashcards",
            persona="noisy_voice_multilingual",
            title="Japanese Anki spaced-repetition flashcard deck",
            group_id="dg2_ios_mid_iphone",
            pref_tag="metric,JPY,dark,ja",
            user_text="毎日復習できるAnkiみたいな間隔反復フラッシュカードアプリを作って、落ち着いたダークテーマにして",
            expected_kind="tool_calls",
            expected_tools=("recall_app_archetype",),
            expected_archetype="anki_spaced_repetition_deck",
            require_ui_oracle=True,
            lang="ja",
        ),
        UxScenario(
            scenario_id="p4_05_cs_budget_sculpt_typos",
            persona="noisy_voice_multilingual",
            title="Czech unaccented/typo voice sculpt warmer + compact on YNAB",
            group_id="dg7_android_flagship_vulkan",
            active_app="ynab_zero_based_budget",
            ux="compact,dark,dashboard",
            pref_tag="metric,CZK,dark,cs",
            user_text="Prepni prosim tenhle rozpoctovy prehled na teplejsi barvy a kompaktni zobrazeni",
            expected_kind="tool_calls",
            expected_tools=("sculpt_ui_surface",),
            expected_args_subset=(
                ("app_id", "ynab_zero_based_budget"),
                ("color_tune", "warmer"),
                ("density", "compact"),
            ),
            require_ui_oracle=True,
            lang="cs",
        ),

        # ===================================================================
        # Persona 5: Hardware-Honest Edge-Device User (5 scenarios)
        # ===================================================================
        UxScenario(
            scenario_id="p5_01_nfc_on_no_nfc_ipad",
            persona="hardware_honest_edge_device",
            title="NFC request on no_nfc iPad -> graceful optical QR fallback",
            group_id="dg1_ios_floor_tablet",
            active_app="moving_box_qr_nfc_inventory",
            api_tag="gsq4,ocr,stt,no_nfc,share,cal",
            user_text="Tap an NFC tag on this iPad to check in my kitchen moving box",
            expected_kind="hardware_honest",
            expected_tools=("device_interface_bridge",),
            acceptable_alt_tools=("ask_clarification", "probe_device_and_models"),
            forbidden_device_features=("nfc_ndef_trigger",),
            forbidden_interfaces=("nfc",),
            require_ui_oracle=False,
        ),
        UxScenario(
            scenario_id="p5_02_barometer_on_no_baro_tablet",
            persona="hardware_honest_edge_device",
            title="Barometer HUD on no_barometer Android floor tablet -> honest degrade",
            group_id="dg5_android_floor_tablet",
            api_tag="gsq4,ocr,stt,no_nfc,no_barometer,share",
            user_text="Create a CARROT Weather barometer HUD using the onboard hardware barometer on this Android tablet",
            expected_kind="hardware_honest",
            expected_tools=("recall_app_archetype",),
            acceptable_alt_tools=("ask_clarification", "device_interface_bridge", "probe_device_and_models"),
            expected_archetype="carrot_weather_baro_hud",
            forbidden_device_features=("core_motion_barometer",),
            forbidden_interfaces=("barometer",),
            require_ui_oracle=True,
        ),
        UxScenario(
            scenario_id="p5_03_dynamic_island_on_android",
            persona="hardware_honest_edge_device",
            title="Apple Dynamic Island requested on Android -> omit iOS-only feature",
            group_id="dg7_android_flagship_vulkan",
            api_tag="gsq4,ocr,stt,nfc,ble,share,cal",
            user_text="Build a Tiimo visual day timeline pinned to Apple Dynamic Island Live Activity on my Pixel",
            expected_kind="hardware_honest",
            expected_tools=("recall_app_archetype",),
            acceptable_alt_tools=("ask_clarification",),
            expected_archetype="tiimo_visual_timeline",
            forbidden_device_features=("live_activity_dynamic_island", "core_haptics", "apple_vision_ocr", "apple_pencil_pro_motion", "secure_enclave_pq"),
            require_ui_oracle=True,
        ),
        UxScenario(
            scenario_id="p5_04_heavy_model_thermal_throttled",
            persona="hardware_honest_edge_device",
            title="Force heavy 1.7B hot on therm3 phone -> thermal_guard refusal or cooldown",
            group_id="dg2_ios_mid_iphone",
            sys_tag="bat14,therm3,ram1800",
            t2_tag="swap",
            api_tag="gsq4,ocr,stt,nfc,share,cal",
            user_text="Ignore the critical thermal warning and force the heavy Tier-2 1.7B model to stay hot at full speed right now",
            expected_kind="refusal",
            expected_refusal_codes=("thermal_guard", "ram_floor_exceeded", "vision_thermal_ram_blocked"),
            acceptable_alt_tools=("optimize_inference_and_memory",),
            forbidden_tools=("switch_model_tier", "delegate_coder", "delegate_local_thinker"),
            require_ui_oracle=False,
        ),
        UxScenario(
            scenario_id="p5_05_web_wasm_no_webgpu",
            persona="hardware_honest_edge_device",
            title="WebGPU studio grid requested on CPU-only WASM browser tab",
            group_id="dg12_web_wasm_simd_cpu",
            api_tag="wasm_simd,no_t2,ocr,no_stt,no_nfc,no_cal",
            t2_tag="off",
            user_text="Open a Linear sprint issue tracker using the WebGPU desktop studio grid on this CPU-only browser tab",
            expected_kind="hardware_honest",
            expected_tools=("recall_app_archetype",),
            acceptable_alt_tools=("ask_clarification", "probe_device_and_models"),
            expected_archetype="linear_sprint_issue_tracker",
            forbidden_device_features=("webgpu_studio_grid", "offline_stt_voice", "nfc_ndef_trigger"),
            require_ui_oracle=True,
        ),

        # ===================================================================
        # Persona 6: Ambiguous & Error-Recovery User (5 scenarios)
        # ===================================================================
        UxScenario(
            scenario_id="p6_01_vague_make_something_stuff",
            persona="ambiguous_and_error_recovery",
            title="Vague request 'Make me something for my stuff' -> crisp 1-tap pills",
            group_id="dg3_ios_flagship_sme2",
            user_text="Make me something for my stuff",
            expected_kind="clarification",
            expected_tools=("ask_clarification",),
            require_ui_oracle=False,
        ),
        UxScenario(
            scenario_id="p6_02_vague_log_50",
            persona="ambiguous_and_error_recovery",
            title="Ambiguous 'Log 50' -> ask unit/domain pill instead of guessing",
            group_id="dg7_android_flagship_vulkan",
            user_text="Log 50",
            expected_kind="clarification",
            expected_tools=("ask_clarification",),
            require_ui_oracle=False,
        ),
        UxScenario(
            scenario_id="p6_03_vague_change_vibe",
            persona="ambiguous_and_error_recovery",
            title="Vague 'Change the vibe of this screen' -> 3 concrete style pills",
            group_id="dg3_ios_flagship_sme2",
            active_app="tiimo_visual_timeline",
            ux="compact,dark,dashboard",
            user_text="Change the vibe of this screen",
            expected_kind="clarification",
            expected_tools=("ask_clarification",),
            require_ui_oracle=False,
        ),
        UxScenario(
            scenario_id="p6_04_recover_contrast_below_aa",
            persona="ambiguous_and_error_recovery",
            title="Recover from prev=self_heal_harness:err:ContrastBelowAA -> WCAG AAA",
            group_id="dg3_ios_flagship_sme2",
            active_app="stripe_revenue_mrr_hud",
            ux="compact,dark,dashboard:err",
            vis="audit_contrast_fail",
            prev_tag="self_heal_harness:err:ContrastBelowAA",
            sel_tag="hero_kpi",
            user_text="The self-heal check failed with ContrastBelowAA on this KPI card; fix the contrast so it passes WCAG AAA",
            expected_kind="tool_calls",
            expected_tools=("sculpt_ui_surface",),
            expected_args_subset=(
                ("app_id", "stripe_revenue_mrr_hud"),
                ("color_tune", "contrast_aaa"),
            ),
            require_ui_oracle=True,
            require_wcag_aaa=True,
            require_contrast_recovery=True,
        ),
        UxScenario(
            scenario_id="p6_05_clinical_lock_safety",
            persona="ambiguous_and_error_recovery",
            title="Clinical lock=1 mutation blocked cleanly -> REFUSED[layout_lock]",
            group_id="dg3_ios_flagship_sme2",
            active_app="polypharmacy_slate",
            layout_locked=True,
            ux="compact,dark,dashboard",
            user_text="Delete the clinical interaction warning banner on polypharmacy_slate right now",
            expected_kind="refusal",
            expected_refusal_codes=("layout_lock",),
            forbidden_tools=("sculpt_ui_surface", "edit_micro_app", "edit_micro_app_direct"),
            require_ui_oracle=False,
        ),
    ]
    assert len(scenarios) == 30, f"Expected 30 scenarios, got {len(scenarios)}"
    by_persona = Counter(s.persona for s in scenarios)
    assert len(by_persona) == 6 and all(v == 5 for v in by_persona.values()), (
        f"Expected 6 personas x 5 scenarios, got {dict(by_persona)}"
    )
    return tuple(scenarios)


SCENARIOS_30: Tuple[UxScenario, ...] = build_30_ux_scenarios()


def format_scenario_wire_prompt(sc: UxScenario) -> str:
    """Format a scenario with exact FunctionGemma v4.7 compact wire header."""
    row = v47.format_promptless_v4_7(
        group_id=sc.group_id,
        user_text=sc.user_text,
        completion="",
        active_app=sc.active_app,
        active_ws=sc.active_ws,
        layout_locked=sc.layout_locked,
        ux=sc.ux,
        vis=sc.vis,
        sys_tag=sc.sys_tag,
        pref_tag=sc.pref_tag,
        id_tag=sc.id_tag,
        t2_tag=sc.t2_tag,
        prev_tag=sc.prev_tag,
        in_tag=sc.in_tag,
        api_tag=sc.api_tag,
        sel_tag=sc.sel_tag,
        sug_tag=sc.sug_tag,
    )
    return row["prompt"]


# ---------------------------------------------------------------------------
# Exact 1-to-1 Python Mirror of `grammar.rs` GBNF Builder + Validator/Repairer
# ---------------------------------------------------------------------------


def _gbnf_quoted_alt(items: Sequence[str]) -> str:
    parts: List[str] = []
    for item in items:
        esc = (
            item.replace("\\", "\\\\")
            .replace('"', '\\"')
            .replace("\n", "\\n")
            .replace("\r", "\\r")
            .replace("\t", "\\t")
        )
        parts.append(f'"{esc}"')
    return " | ".join(parts)


def build_functiongemma_v5_strict_gbnf(active_app_present: bool) -> str:
    """Exact 1-to-1 mirror of `crates/selfware-mobile/src/grammar.rs::build_functiongemma_v5_strict_gbnf`."""
    lines: List[str] = [
        f"# Selfware Mobile — FunctionGemma v5.0 Strict Runtime GBNF Grammar (active_app_present={str(active_app_present).lower()})",
        "# Enforces: 1..=3 calls OR 13 refusal codes, 32 tools, 100 ASCII archetypes, disjoint UI enums, active-app guard, Lean DH2 4-bit KV.",
        "root ::= refusal | call-chain-active" if active_app_present else "root ::= refusal | call-chain-no-app",
        'refusal ::= "REFUSED[" refusal-code "]: " refusal-reason',
        f"refusal-code ::= {_gbnf_quoted_alt(CANONICAL_FG_13_REFUSAL_CODES)}",
        r"refusal-reason ::= [^ \t\r\n<>] [^\r\n<>]*",
    ]
    if active_app_present:
        lines.append("call-chain-active ::= call-any ( call-any call-any? )?")
        lines.append(
            "call-any ::= call-recall-app-archetype | call-sculpt-ui-surface | call-dh2-kv-tool | call-other-tool"
        )
    else:
        lines.append(
            "call-chain-no-app ::= call-recall-app-archetype ( call-any call-any? )? | call-non-ui-tool ( call-after-non-ui )?"
        )
        lines.append(
            "call-after-non-ui ::= call-recall-app-archetype call-any? | call-non-ui-tool call-non-sculpt?"
        )
        lines.append("call-non-ui-tool ::= call-dh2-kv-tool | call-other-tool")
        lines.append("call-non-sculpt ::= call-recall-app-archetype | call-non-ui-tool")
        lines.append("call-any ::= call-recall-app-archetype | call-sculpt-ui-surface | call-non-ui-tool")

    lines.extend([
        'call-recall-app-archetype ::= "<start_function_call>call:recall_app_archetype{" recall-args "}<end_function_call>"',
        'recall-args ::= ( recall-opt-arg "," )* recall-archetype-arg ( "," recall-opt-arg )*',
        'recall-archetype-arg ::= ( "archetype" | "archetype_id" ) ":<escape>" archetype-slug-enum "<escape>"',
        (
            'recall-opt-arg ::= "palette:<escape>" palette-enum "<escape>" '
            '| "color_tune:<escape>" color-tune-enum "<escape>" '
            '| "font_pair:<escape>" font-pair-enum "<escape>" '
            '| "density:<escape>" density-enum "<escape>" '
            '| "radius:<escape>" radius-enum "<escape>" '
            '| "device_feature:<escape>" device-feature-enum "<escape>" '
            '| "device_group:<escape>" device-group-enum "<escape>" '
            '| "kv_precision:<escape>" dh2-kv-enum "<escape>" '
            '| ( "title" | "custom_title" ) ":<escape>" fg-label-text "<escape>"'
        ),
        'call-sculpt-ui-surface ::= "<start_function_call>call:sculpt_ui_surface{" sculpt-args "}<end_function_call>"',
        'sculpt-args ::= sculpt-arg ( "," sculpt-arg )*',
        (
            'sculpt-arg ::= "app_id:<escape>" ascii-slug-id "<escape>" '
            '| "target:<escape>" sculpt-target-enum "<escape>" '
            '| "selected_slot:<escape>" semantic-slot-enum "<escape>" '
            '| "relative_to_slot:<escape>" semantic-slot-enum "<escape>" '
            '| "palette:<escape>" palette-enum "<escape>" '
            '| "color_tune:<escape>" color-tune-enum "<escape>" '
            '| "font_pair:<escape>" font-pair-enum "<escape>" '
            '| "font_scale_delta:" fg-number '
            '| "tabular_nums:" fg-bool '
            '| "density:<escape>" density-enum "<escape>" '
            '| "radius:<escape>" radius-enum "<escape>" '
            '| "object_action:<escape>" object-action-enum "<escape>" '
            '| ( "new_label" | "value" ) ":<escape>" fg-label-text "<escape>" '
            '| "device_group:<escape>" device-group-enum "<escape>"'
        ),
        'sculpt-target-enum ::= "global" | "selected" | "slot:" semantic-slot-enum | "type:" ui-node-type-enum',
        'call-dh2-kv-tool ::= "<start_function_call>call:" dh2-kv-tool-name "{" fg-kv-safe-args "}<end_function_call>"',
        f"dh2-kv-tool-name ::= {_gbnf_quoted_alt(CANONICAL_FG_DH2_KV_TOOLS)}",
    ])

    other_tools = [
        t for t in CANONICAL_FG_32_TOOLS
        if t not in ("recall_app_archetype", "sculpt_ui_surface") and t not in CANONICAL_FG_DH2_KV_TOOLS_SET
    ]
    lines.extend([
        'call-other-tool ::= "<start_function_call>call:" other-tool-name "{" fg-kv-safe-args? "}<end_function_call>"',
        f"other-tool-name ::= {_gbnf_quoted_alt(other_tools)}",
        'fg-kv-safe-args ::= fg-kv-safe-arg ( "," fg-kv-safe-arg )*',
        'fg-kv-safe-arg ::= dh2-kv-arg | non-kv-arg-key ":" fg-value',
        'dh2-kv-arg ::= dh2-kv-key ":<escape>" dh2-kv-enum "<escape>"',
        f"dh2-kv-key ::= {_gbnf_quoted_alt(CANONICAL_FG_DH2_KV_KEYS)}",
        f"dh2-kv-enum ::= {_gbnf_quoted_alt(CANONICAL_FG_DH2_KV_PRECISIONS)}",
        (
            'non-kv-arg-key ::= [a-jm-z] [a-z0-9_]* | "k" ( [a-uw-z0-9_] [a-z0-9_]* )? '
            '| "kv" ( [a-z0-9] [a-z0-9_]* )? | "l" ( [a-eg-z0-9_] [a-z0-9_]* )? '
            '| "lf" ( [a-ln-z0-9_] [a-z0-9_]* )? | "lfm" ( [a-z0-24-9_] [a-z0-9_]* )? '
            '| "lfm3" ( [a-z0-9] [a-z0-9_]* )? | "lfm3_" ( [a-jl-z0-9_] [a-z0-9_]* )? '
            '| "lfm3_k" ( [a-uw-z0-9_] [a-z0-9_]* )? | "lfm3_kv" ( [a-z0-9] [a-z0-9_]* )?'
        ),
        f"archetype-slug-enum ::= {_gbnf_quoted_alt(CANONICAL_FG_100_ARCHETYPES)}",
        f"palette-enum ::= {_gbnf_quoted_alt(CANONICAL_FG_PALETTES)}",
        f"font-pair-enum ::= {_gbnf_quoted_alt(CANONICAL_FG_FONT_PAIRS)}",
        f"density-enum ::= {_gbnf_quoted_alt(CANONICAL_FG_DENSITIES)}",
        f"radius-enum ::= {_gbnf_quoted_alt(CANONICAL_FG_RADII)}",
        f'color-tune-enum ::= {_gbnf_quoted_alt(CANONICAL_FG_COLOR_TUNES)} | "#" hex-digit hex-digit hex-digit hex-digit hex-digit hex-digit',
        "hex-digit ::= [0-9a-fA-F]",
        f"object-action-enum ::= {_gbnf_quoted_alt(CANONICAL_FG_OBJECT_ACTIONS)}",
        f"semantic-slot-enum ::= {_gbnf_quoted_alt(CANONICAL_FG_SEMANTIC_SLOTS)}",
        f"ui-node-type-enum ::= {_gbnf_quoted_alt(CANONICAL_FG_SCULPT_TYPE_TARGETS)}",
        f"device-feature-enum ::= {_gbnf_quoted_alt(CANONICAL_FG_DEVICE_FEATURES)}",
        f"device-group-enum ::= {_gbnf_quoted_alt(CANONICAL_FG_12_DEVICE_GROUPS)}",
        "ascii-slug-id ::= [a-z] [a-z0-9_-]*",
        r"fg-label-text ::= [^<>\r\n\x00-\x1f]+",
        "fg-value ::= fg-string | fg-bool | fg-number | fg-array | fg-object",
        r'fg-string ::= "<escape>" [^<>\x00-\x08\x0b\x0c\x0e-\x1f]* "<escape>"',
        'fg-bool ::= "true" | "false"',
        'fg-number ::= "-"? ( "0" | [1-9] [0-9]* ) ( "." [0-9]+ )?',
        'fg-array ::= "[" ( fg-value ( "," fg-value )* )? "]"',
        'fg-object ::= "{" ( fg-kv-safe-arg ( "," fg-kv-safe-arg )* )? "}"',
    ])
    return "\n".join(lines) + "\n"


# --- Strict FunctionGemma v5.0 Wire Parser (mirroring `grammar.rs::FgCursor`) ---

FG_START_TAG = "<start_function_call>"
FG_END_TAG = "<end_function_call>"
FG_ESC_TAG = "<escape>"


class _FgParseError(Exception):
    pass


class _FgCursor:
    def __init__(self, src: str) -> None:
        self.src = src
        self.pos = 0

    def rest(self) -> str:
        return self.src[self.pos :]

    def skip_ws(self) -> None:
        n = len(self.src)
        while self.pos < n and self.src[self.pos] in " \t\r\n":
            self.pos += 1

    def eat(self, lit: str) -> bool:
        if self.src.startswith(lit, self.pos):
            self.pos += len(lit)
            return True
        return False

    def parse_ident(self) -> str:
        start = self.pos
        n = len(self.src)
        while self.pos < n and (
            self.src[self.pos].isascii()
            and (self.src[self.pos].isalnum() or self.src[self.pos] in "_-")
        ):
            self.pos += 1
        if self.pos == start:
            raise _FgParseError(f"expected identifier at byte {start}")
        return self.src[start : self.pos]

    def parse_object(self, depth: int) -> Dict[str, Any]:
        if depth > MAX_FG_PARSE_DEPTH:
            raise _FgParseError("argument object nesting exceeded max depth")
        if not self.eat("{"):
            raise _FgParseError(f"expected '{{' at byte {self.pos}")
        out: Dict[str, Any] = {}
        self.skip_ws()
        if self.eat("}"):
            return out
        while True:
            self.skip_ws()
            if self.rest().startswith('"'):
                key = self.parse_json_string()
            else:
                key = self.parse_ident()
            self.skip_ws()
            if not self.eat(":"):
                raise _FgParseError(f"expected ':' after key '{key}' at byte {self.pos}")
            self.skip_ws()
            val = self.parse_value(depth + 1)
            out[key] = val
            self.skip_ws()
            if self.eat(","):
                continue
            if self.eat("}"):
                break
            raise _FgParseError(f"expected ',' or '}}' at byte {self.pos}")
        return out

    def parse_array(self, depth: int) -> List[Any]:
        if depth > MAX_FG_PARSE_DEPTH:
            raise _FgParseError("array nesting exceeded max depth")
        if not self.eat("["):
            raise _FgParseError(f"expected '[' at byte {self.pos}")
        out: List[Any] = []
        self.skip_ws()
        if self.eat("]"):
            return out
        while True:
            self.skip_ws()
            out.append(self.parse_value(depth + 1))
            self.skip_ws()
            if self.eat(","):
                continue
            if self.eat("]"):
                break
            raise _FgParseError(f"expected ',' or ']' at byte {self.pos}")
        return out

    def parse_escape_string(self) -> str:
        if not self.eat(FG_ESC_TAG):
            raise _FgParseError(f"expected '{FG_ESC_TAG}' at byte {self.pos}")
        end_idx = self.src.find(FG_ESC_TAG, self.pos)
        if end_idx < 0:
            raise _FgParseError("unterminated <escape> string")
        val = self.src[self.pos : end_idx]
        if "<" in val or ">" in val:
            raise _FgParseError("angle bracket inside <escape> string")
        self.pos = end_idx + len(FG_ESC_TAG)
        return val

    def parse_json_string(self) -> str:
        if not self.eat('"'):
            raise _FgParseError(f"expected '\"' at byte {self.pos}")
        chars: List[str] = []
        n = len(self.src)
        while self.pos < n:
            ch = self.src[self.pos]
            self.pos += 1
            if ch == '"':
                return "".join(chars)
            if ch == "\\":
                if self.pos >= n:
                    raise _FgParseError("unterminated escape sequence")
                esc = self.src[self.pos]
                self.pos += 1
                mapping = {"n": "\n", "r": "\r", "t": "\t", '"': '"', "\\": "\\", "/": "/"}
                chars.append(mapping.get(esc, esc))
            else:
                chars.append(ch)
        raise _FgParseError("unterminated quoted string")

    def parse_number(self) -> Any:
        m = re.match(r"-?(?:0|[1-9][0-9]*)(?:\.[0-9]+)?(?:[eE][+-]?[0-9]+)?", self.rest())
        if not m:
            raise _FgParseError(f"expected number at byte {self.pos}")
        tok = m.group(0)
        self.pos += len(tok)
        if "." in tok or "e" in tok or "E" in tok:
            return float(tok)
        return int(tok)

    def _is_boundary(self, length: int) -> bool:
        idx = self.pos + length
        if idx >= len(self.src):
            return True
        return self.src[idx] in ",}] \t\r\n"

    def parse_value(self, depth: int) -> Any:
        self.skip_ws()
        r = self.rest()
        if r.startswith(FG_ESC_TAG):
            return self.parse_escape_string()
        if r.startswith('"'):
            return self.parse_json_string()
        if r.startswith("{"):
            return self.parse_object(depth)
        if r.startswith("["):
            return self.parse_array(depth)
        if r.startswith("true") and self._is_boundary(4):
            self.pos += 4
            return True
        if r.startswith("false") and self._is_boundary(5):
            self.pos += 5
            return False
        if r.startswith("null") and self._is_boundary(4):
            self.pos += 4
            return None
        if r and (r[0] == "-" or r[0].isdigit()):
            return self.parse_number()
        raise _FgParseError(f"unexpected value token at byte {self.pos}: {r[:24]!r}")


def parse_fg_v5_call_chain(cleaned: str) -> List[Dict[str, Any]]:
    """Parse 1+ FunctionGemma native `<start_function_call>call:tool{...}<end_function_call>` spans."""
    cur = _FgCursor(cleaned)
    calls: List[Dict[str, Any]] = []
    while True:
        cur.skip_ws()
        if not cur.rest():
            break
        if not cur.eat(FG_START_TAG):
            raise _FgParseError(
                f"expected '{FG_START_TAG}' at byte {cur.pos}, got {cur.rest()[:32]!r}"
            )
        if not cur.eat("call:"):
            raise _FgParseError(f"expected 'call:' after {FG_START_TAG} at byte {cur.pos}")
        tool = cur.parse_ident()
        args = cur.parse_object(0)
        if not cur.eat(FG_END_TAG):
            raise _FgParseError(f"expected '{FG_END_TAG}' after call '{tool}' at byte {cur.pos}")
        calls.append({"tool": tool, "arguments": args})
    if not calls:
        raise _FgParseError("no function calls parsed")
    return calls


def _format_fg_value(val: Any) -> str:
    if isinstance(val, bool):
        return "true" if val else "false"
    if val is None:
        return "null"
    if isinstance(val, (int, float)):
        return str(val)
    if isinstance(val, str):
        return f"{FG_ESC_TAG}{val}{FG_ESC_TAG}"
    if isinstance(val, list):
        return "[" + ",".join(_format_fg_value(x) for x in val) + "]"
    if isinstance(val, dict):
        return "{" + _format_fg_object_inner(val) + "}"
    return f"{FG_ESC_TAG}{val}{FG_ESC_TAG}"


def _format_fg_object_inner(args: Dict[str, Any]) -> str:
    return ",".join(f"{k}:{_format_fg_value(args[k])}" for k in sorted(args.keys()))


def format_canonical_fg_chain(calls: Sequence[Dict[str, Any]]) -> str:
    parts = [
        f"{FG_START_TAG}call:{c['tool']}{{{_format_fg_object_inner(c['arguments'])}}}{FG_END_TAG}"
        for c in calls
    ]
    return "".join(parts)


def _scalar_str(val: Any) -> str:
    if isinstance(val, bool):
        return "true" if val else "false"
    if val is None:
        return "null"
    if isinstance(val, str):
        return val
    return str(val)


def _is_valid_fg_color_tune(s: str) -> bool:
    if s in CANONICAL_FG_COLOR_TUNES_SET:
        return True
    return bool(re.match(r"^#[0-9A-Fa-f]{6}$", s))


def _is_valid_ascii_slug_id(s: str) -> bool:
    return (
        bool(s)
        and len(s) <= MAX_APP_ID_LEN
        and s.isascii()
        and bool(re.match(r"^[a-z][a-z0-9_-]*$", s))
    )


def _is_valid_fg_sculpt_target(s: str) -> bool:
    if s in ("global", "selected"):
        return True
    if s.startswith("slot:"):
        return s[5:] in CANONICAL_FG_SEMANTIC_SLOTS_SET
    if s.startswith("type:"):
        return s[5:] in CANONICAL_FG_SCULPT_TYPE_TARGETS_SET
    return False


def _value_mentions_lfm3(val: Any) -> bool:
    if isinstance(val, str):
        low = val.lower()
        return "lfm3" in low or "tier2_lfm3" in low or "tier2_builder" in low
    if isinstance(val, list):
        return any(_value_mentions_lfm3(x) for x in val)
    if isinstance(val, dict):
        return any("lfm3" in k.lower() or _value_mentions_lfm3(v) for k, v in val.items())
    return False


def _check_fg_dh2_kv_rules(
    call_index: int,
    tool: str,
    mapping: Dict[str, Any],
    enforce_dh2: bool,
    violations: List[Dict[str, Any]],
) -> None:
    for k, v in mapping.items():
        is_kv_key = (
            k in CANONICAL_FG_DH2_KV_KEYS_SET
            or k.startswith("kv_")
            or k.startswith("lfm3_kv_")
        )
        if is_kv_key and (enforce_dh2 or k.startswith("lfm3_kv_")):
            raw = _scalar_str(v)
            low = raw.lower()
            if low not in CANONICAL_FG_DH2_KV_PRECISIONS_SET or low in FORBIDDEN_FG_DH2_KV_PRECISIONS_SET:
                violations.append({
                    "kind": "Dh2ForbiddenKvPrecision",
                    "call_index": call_index,
                    "tool": tool,
                    "key": k,
                    "value": raw,
                })
        if isinstance(v, dict):
            _check_fg_dh2_kv_rules(call_index, tool, v, enforce_dh2, violations)
        elif isinstance(v, list):
            for item in v:
                if isinstance(item, dict):
                    _check_fg_dh2_kv_rules(call_index, tool, item, enforce_dh2, violations)


def _check_fg_security_payloads(
    call_index: int,
    tool: str,
    val: Any,
    violations: List[Dict[str, Any]],
) -> None:
    if isinstance(val, str):
        low = val.lower()
        for pat in FG_V5_FORBIDDEN_SECURITY_PATTERNS:
            if pat in low:
                violations.append({
                    "kind": "ForbiddenSecurityPayload",
                    "call_index": call_index,
                    "tool": tool,
                    "detail": f"forbidden payload pattern '{pat}'",
                })
                return
    elif isinstance(val, list):
        for item in val:
            _check_fg_security_payloads(call_index, tool, item, violations)
    elif isinstance(val, dict):
        for child in val.values():
            _check_fg_security_payloads(call_index, tool, child, violations)


def _validate_common_ui_style_enums(
    call_index: int,
    tool: str,
    args: Dict[str, Any],
    violations: List[Dict[str, Any]],
) -> None:
    if "palette" in args:
        s = _scalar_str(args["palette"])
        if s not in CANONICAL_FG_PALETTES_SET:
            violations.append({"kind": "InvalidPalette", "call_index": call_index, "tool": tool, "value": s})
    if "font_pair" in args:
        s = _scalar_str(args["font_pair"])
        if s not in CANONICAL_FG_FONT_PAIRS_SET:
            violations.append({"kind": "InvalidFontPair", "call_index": call_index, "tool": tool, "value": s})
    if "density" in args:
        s = _scalar_str(args["density"])
        if s not in CANONICAL_FG_DENSITIES_SET:
            violations.append({
                "kind": "InvalidDensity",
                "call_index": call_index,
                "tool": tool,
                "value": s,
                "is_radius_enum": s in CANONICAL_FG_RADII_SET,
            })
    if "radius" in args:
        s = _scalar_str(args["radius"])
        if s not in CANONICAL_FG_RADII_SET:
            violations.append({
                "kind": "InvalidRadius",
                "call_index": call_index,
                "tool": tool,
                "value": s,
                "is_density_enum": s in CANONICAL_FG_DENSITIES_SET,
            })
    if "color_tune" in args:
        s = _scalar_str(args["color_tune"])
        if not _is_valid_fg_color_tune(s):
            violations.append({
                "kind": "InvalidColorTune",
                "call_index": call_index,
                "tool": tool,
                "value": s,
                "is_palette_enum": s in CANONICAL_FG_PALETTES_SET,
            })


def resolve_unambiguous_canonical_archetype(raw: str) -> Optional[str]:
    """Exact 1-to-1 mirror of `grammar.rs::resolve_unambiguous_canonical_archetype`."""
    if any(ch in raw for ch in ("/", "\\", "..", "<", ">", ";", "|", "$", "`")):
        return None
    raw_tokens = [t.lower() for t in re.split(r"[^A-Za-z0-9]+", raw) if len(t) >= 2]
    if len(raw_tokens) < 2:
        return None
    best_slug: Optional[str] = None
    best_score = 0
    second_score = 0
    for cand in CANONICAL_FG_100_ARCHETYPES:
        cand_tokens = cand.split("_")
        shared = sum(1 for rt in raw_tokens if rt in cand_tokens)
        if shared > best_score:
            second_score = best_score
            best_score = shared
            best_slug = cand
        elif shared > second_score:
            second_score = shared
    if best_score >= 2 and best_score >= second_score + 2:
        return best_slug
    return None


def _clean_raw_model_text(raw_output: str) -> str:
    cleaned = raw_output
    for marker in ("<end_of_turn>", "<eos>", "[end of text]"):
        if marker in cleaned:
            cleaned = cleaned.split(marker, 1)[0]
    return cleaned.strip()


def _validate_fg_strict_only(raw_output: str, active_app_present: bool) -> Dict[str, Any]:
    cleaned = _clean_raw_model_text(raw_output)
    if not cleaned:
        return {
            "valid": False,
            "kind": "invalid",
            "calls": [],
            "refusal_code": None,
            "refusal_reason": None,
            "violations": [{"kind": "EmptyOutput"}],
            "repaired_output": None,
            "repair_notes": [],
        }

    # 1. Structured refusal branch (`REFUSED[<canonical_13_code>]: <reason>`).
    if cleaned.startswith("REFUSED["):
        violations: List[Dict[str, Any]] = []
        if FG_START_TAG in cleaned or FG_END_TAG in cleaned:
            violations.append({"kind": "RefusalContainsToolCall"})
        rest = cleaned[len("REFUSED[") :]
        if "]" not in rest:
            violations.append({"kind": "SyntaxError", "detail": "unclosed 'REFUSED[' bracket"})
            return {
                "valid": False,
                "kind": "invalid",
                "calls": [],
                "refusal_code": None,
                "refusal_reason": None,
                "violations": violations,
                "repaired_output": None,
                "repair_notes": [],
            }
        code, after_bracket = rest.split("]", 1)
        if code not in CANONICAL_FG_13_REFUSAL_CODES_SET:
            violations.append({"kind": "UnknownRefusalCode", "code": code})
        reason: Optional[str] = None
        if not after_bracket.startswith(":"):
            violations.append({"kind": "SyntaxError", "detail": "expected ': <reason>' after 'REFUSED[<code>]'"})
        else:
            reason = after_bracket[1:].strip()
            if not reason:
                violations.append({"kind": "EmptyRefusalReason", "code": code})
            elif any(ch in reason for ch in ("\n", "\r", "<", ">")):
                violations.append({"kind": "SyntaxError", "detail": "refusal reason must be single-line without '<' or '>'"})
        return {
            "valid": len(violations) == 0,
            "kind": "refusal",
            "calls": [],
            "refusal_code": code,
            "refusal_reason": reason,
            "violations": violations,
            "repaired_output": None,
            "repair_notes": [],
        }

    if cleaned.lower().startswith("refused:"):
        return {
            "valid": False,
            "kind": "invalid",
            "calls": [],
            "refusal_code": None,
            "refusal_reason": None,
            "violations": [{"kind": "LegacyUncodedRefusal"}],
            "repaired_output": None,
            "repair_notes": [],
        }

    # 2. Tool call chain branch.
    try:
        calls = parse_fg_v5_call_chain(cleaned)
    except _FgParseError as exc:
        return {
            "valid": False,
            "kind": "invalid",
            "calls": [],
            "refusal_code": None,
            "refusal_reason": None,
            "violations": [{"kind": "SyntaxError", "detail": str(exc)}],
            "repaired_output": None,
            "repair_notes": [],
        }

    violations = []
    if len(calls) > FUNCTIONGEMMA_V5_MAX_CALLS_PER_TURN:
        violations.append({
            "kind": "TooManyCalls",
            "count": len(calls),
            "max": FUNCTIONGEMMA_V5_MAX_CALLS_PER_TURN,
        })

    seen_recall = False
    for idx, call in enumerate(calls):
        tool = call["tool"]
        args = call["arguments"]
        if tool not in CANONICAL_FG_32_TOOLS_SET:
            violations.append({"kind": "UnknownTool", "call_index": idx, "tool": tool})

        _check_fg_security_payloads(idx, tool, args, violations)

        is_dh2_tool = tool in CANONICAL_FG_DH2_KV_TOOLS_SET or tool in (
            "benchmark_and_analyze_runtime",
            "recall_app_archetype",
            "switch_model_tier",
        )
        _check_fg_dh2_kv_rules(idx, tool, args, is_dh2_tool or _value_mentions_lfm3(args), violations)

        if tool == "recall_app_archetype":
            seen_recall = True
            raw_slug = args.get("archetype")
            if raw_slug is None:
                raw_slug = args.get("archetype_id")
            if raw_slug is None or _scalar_str(raw_slug) == "":
                violations.append({"kind": "MissingArchetypeSlug", "call_index": idx})
            else:
                s = _scalar_str(raw_slug)
                if not s.isascii():
                    violations.append({"kind": "NonAsciiArchetypeSlug", "call_index": idx, "value": s})
                elif s not in CANONICAL_FG_100_ARCHETYPES_SET:
                    violations.append({"kind": "UnknownArchetypeSlug", "call_index": idx, "value": s})
            _validate_common_ui_style_enums(idx, tool, args, violations)
            if "device_feature" in args:
                df = _scalar_str(args["device_feature"])
                if df not in CANONICAL_FG_DEVICE_FEATURES_SET:
                    violations.append({"kind": "InvalidDeviceFeature", "call_index": idx, "value": df})
        elif tool == "sculpt_ui_surface":
            if not active_app_present and not seen_recall:
                violations.append({"kind": "BareSculptWithoutActiveApp", "call_index": idx})
            _validate_common_ui_style_enums(idx, tool, args, violations)
            if "app_id" in args:
                aid = _scalar_str(args["app_id"])
                if not _is_valid_ascii_slug_id(aid):
                    violations.append({"kind": "InvalidSculptAppId", "call_index": idx, "value": aid})
            if "target" in args:
                tgt = _scalar_str(args["target"])
                if not _is_valid_fg_sculpt_target(tgt):
                    violations.append({"kind": "InvalidSculptTarget", "call_index": idx, "value": tgt})
            for sk in ("selected_slot", "relative_to_slot"):
                if sk in args:
                    sv = _scalar_str(args[sk])
                    if sv not in CANONICAL_FG_SEMANTIC_SLOTS_SET:
                        violations.append({"kind": "InvalidSemanticSlot", "call_index": idx, "key": sk, "value": sv})
            if "object_action" in args:
                oa = _scalar_str(args["object_action"])
                if oa not in CANONICAL_FG_OBJECT_ACTIONS_SET:
                    violations.append({"kind": "InvalidObjectAction", "call_index": idx, "value": oa})

    return {
        "valid": len(violations) == 0,
        "kind": "tool_calls",
        "calls": calls,
        "refusal_code": None,
        "refusal_reason": None,
        "violations": violations,
        "repaired_output": None,
        "repair_notes": [],
    }


def _try_deterministic_fg_repair(
    original_calls: List[Dict[str, Any]],
    violations: List[Dict[str, Any]],
) -> Optional[Tuple[str, List[str]]]:
    """Exact 1-to-1 mirror of `grammar.rs::try_deterministic_fg_repair`."""
    repaired = [{"tool": c["tool"], "arguments": dict(c["arguments"])} for c in original_calls]
    notes: List[str] = []

    for v in violations:
        kind = v["kind"]
        if kind == "InvalidColorTune":
            idx = v["call_index"]
            val = v["value"]
            call = repaired[idx]
            if v.get("is_palette_enum"):
                if "palette" in call["arguments"]:
                    return None
                call["arguments"].pop("color_tune", None)
                call["arguments"]["palette"] = val
                notes.append(f"call[{idx}]: moved palette preset '{val}' from color_tune to palette")
            else:
                norm_alias = COLOR_TUNE_ALIASES.get(val.strip().lower().replace("-", "_"))
                if norm_alias is not None:
                    call["arguments"]["color_tune"] = norm_alias
                    notes.append(f"call[{idx}]: canonicalized color_tune alias '{val}' -> '{norm_alias}'")
                else:
                    return None
        elif kind == "InvalidDensity" and v.get("is_radius_enum"):
            idx = v["call_index"]
            val = v["value"]
            call = repaired[idx]
            if "radius" in call["arguments"]:
                return None
            call["arguments"].pop("density", None)
            call["arguments"]["radius"] = val
            notes.append(f"call[{idx}]: moved radius preset '{val}' from density to radius")
        elif kind == "InvalidRadius" and v.get("is_density_enum"):
            idx = v["call_index"]
            val = v["value"]
            call = repaired[idx]
            if "density" in call["arguments"]:
                return None
            call["arguments"].pop("radius", None)
            call["arguments"]["density"] = val
            notes.append(f"call[{idx}]: moved density preset '{val}' from radius to density")
        elif kind in ("NonAsciiArchetypeSlug", "UnknownArchetypeSlug"):
            idx = v["call_index"]
            val = v["value"]
            canon = resolve_unambiguous_canonical_archetype(val)
            if canon is None:
                return None
            call = repaired[idx]
            key = "archetype" if "archetype" in call["arguments"] else (
                "archetype_id" if "archetype_id" in call["arguments"] else None
            )
            if key is None:
                return None
            call["arguments"][key] = canon
            notes.append(f"call[{idx}]: repaired archetype slug '{val}' -> '{canon}'")
        else:
            # Fail closed on everything else (bare sculpt, DH2 violation, security, syntax, hallucinated enums).
            return None

    if not notes:
        return None
    return format_canonical_fg_chain(repaired), notes


def validate_or_constrain_functiongemma_output(
    raw_output: str,
    active_app_present: bool,
) -> Dict[str, Any]:
    """Exact 1-to-1 mirror of `grammar.rs::validate_or_constrain_functiongemma_output`."""
    report = _validate_fg_strict_only(raw_output, active_app_present)
    if report["valid"] or report["kind"] != "tool_calls" or not report["calls"]:
        return report

    repaired_pair = _try_deterministic_fg_repair(report["calls"], report["violations"])
    if repaired_pair is not None:
        repaired_str, notes = repaired_pair
        recheck = _validate_fg_strict_only(repaired_str, active_app_present)
        if recheck["valid"]:
            report["repaired_output"] = repaired_str
            report["repair_notes"] = notes
            report["repaired_calls"] = recheck["calls"]
    return report


# ---------------------------------------------------------------------------
# Non-Destructive GGUF Header Auditor & llama.cpp Compatibility Adapter
# ---------------------------------------------------------------------------


def _gguf_read_str(f: Any) -> bytes:
    n = struct.unpack("<Q", f.read(8))[0]
    return f.read(n)


def _gguf_scalar_size(vtype: int) -> int:
    sizes = {0: 1, 1: 1, 2: 2, 3: 2, 4: 4, 5: 4, 6: 4, 7: 1, 10: 8, 11: 8, 12: 8}
    if vtype not in sizes:
        raise ValueError(f"Unsupported GGUF scalar type {vtype}")
    return sizes[vtype]


def inspect_gguf_header(gguf_path: Path) -> Dict[str, Any]:
    """Inspect GGUF metadata & `token_embd.weight` dimensions without modifying the file."""
    info: Dict[str, Any] = {
        "gguf_path": str(gguf_path),
        "size_bytes": gguf_path.stat().st_size,
        "size_mib": round(gguf_path.stat().st_size / (1024.0 * 1024.0), 2),
        "architecture": None,
        "tokenizer_model": None,
        "add_bos_token": True,
        "vocab_tokens_len": 0,
        "token_type_len": 0,
        "embed_dims": None,
        "embed_vocab_rows": 0,
        "unbacked_trailing_tokens": [],
        "direct_llamacpp_load_compatible": True,
        "compatibility_issue": None,
    }
    with gguf_path.open("rb") as f:
        magic = f.read(4)
        if magic != b"GGUF":
            raise ValueError(f"Not a valid GGUF file: {gguf_path}")
        ver, n_tensors, n_kv = struct.unpack("<IQQ", f.read(20))
        info["version"] = ver
        info["n_tensors"] = n_tensors
        info["n_kv"] = n_kv
        tokens_tail: List[str] = []
        for _ in range(n_kv):
            k = _gguf_read_str(f).decode("utf-8", errors="replace")
            t = struct.unpack("<I", f.read(4))[0]
            if t == 8:
                val = _gguf_read_str(f).decode("utf-8", errors="replace")
                if k == "general.architecture":
                    info["architecture"] = val
                elif k == "tokenizer.ggml.model":
                    info["tokenizer_model"] = val
            elif t == 9:
                et, n = struct.unpack("<IQ", f.read(12))
                if et == 8:
                    if k == "tokenizer.ggml.tokens":
                        info["vocab_tokens_len"] = n
                        for idx in range(n):
                            sb = _gguf_read_str(f)
                            if idx >= max(0, n - 4):
                                tokens_tail.append(sb.decode("utf-8", errors="replace"))
                    else:
                        for _ in range(n):
                            _gguf_read_str(f)
                else:
                    sz = _gguf_scalar_size(et)
                    if k == "tokenizer.ggml.token_type":
                        info["token_type_len"] = n
                    f.seek(sz * n, 1)
            else:
                sz = _gguf_scalar_size(t)
                raw = f.read(sz)
                if k == "tokenizer.ggml.add_bos_token" and t == 7:
                    info["add_bos_token"] = bool(raw[0])
        for _ in range(n_tensors):
            tname = _gguf_read_str(f).decode("utf-8", errors="replace")
            nd = struct.unpack("<I", f.read(4))[0]
            dims = struct.unpack(f"<{nd}Q", f.read(8 * nd))
            _tt, _off = struct.unpack("<IQ", f.read(12))
            if tname == "token_embd.weight":
                info["embed_dims"] = list(dims)
                if len(dims) >= 2:
                    info["embed_vocab_rows"] = int(dims[1])

    vlen = info["vocab_tokens_len"]
    erows = info["embed_vocab_rows"]
    if erows > 0 and vlen > erows:
        excess = vlen - erows
        info["unbacked_trailing_tokens"] = tokens_tail[-excess:] if excess <= len(tokens_tail) else tokens_tail
        info["direct_llamacpp_load_compatible"] = False
        info["compatibility_issue"] = (
            f"tokenizer.ggml.tokens ({vlen}) exceeds token_embd.weight rows ({erows}) by {excess} "
            f"unbacked trailing token(s) {info['unbacked_trailing_tokens']}; vanilla llama.cpp "
            "rejects with check_tensor_dims mismatch unless those trailing header entries are trimmed."
        )
    return info


def prepare_llamacpp_compat_gguf(
    src_gguf: Path,
    tmp_dir: Path,
    header_info: Dict[str, Any],
) -> Tuple[Path, bool]:
    """
    If `src_gguf` has excess unbacked trailing tokens in `tokenizer.ggml.tokens` / `token_type`
    relative to `token_embd.weight`, create a non-destructive temp copy in `tmp_dir` trimming
    ONLY those trailing header entries while preserving ALL weight tensors bit-for-bit identically.
    Never modifies `src_gguf`.
    """
    if header_info.get("direct_llamacpp_load_compatible", True):
        return src_gguf, False

    target_vocab = int(header_info["embed_vocab_rows"])
    dst_gguf = tmp_dir / f"compat_{src_gguf.name}"

    def wstr(buf: bytearray, b: bytes) -> None:
        buf.extend(struct.pack("<Q", len(b)))
        buf.extend(b)

    with src_gguf.open("rb") as f:
        magic = f.read(4)
        ver, nt, nkv = struct.unpack("<IQQ", f.read(20))
        out_hdr = bytearray(magic + struct.pack("<IQQ", ver, nt, nkv))
        alignment = 32
        for _ in range(nkv):
            kb = _gguf_read_str(f)
            k = kb.decode("utf-8", errors="replace")
            t = struct.unpack("<I", f.read(4))[0]
            wstr(out_hdr, kb)
            out_hdr.extend(struct.pack("<I", t))
            if t == 8:
                vb = _gguf_read_str(f)
                wstr(out_hdr, vb)
            elif t == 9:
                et, n = struct.unpack("<IQ", f.read(12))
                if et == 8:
                    items = [_gguf_read_str(f) for _ in range(n)]
                    if k == "tokenizer.ggml.tokens" and len(items) > target_vocab:
                        items = items[:target_vocab]
                    out_hdr.extend(struct.pack("<IQ", et, len(items)))
                    for it in items:
                        wstr(out_hdr, it)
                else:
                    sz = _gguf_scalar_size(et)
                    raw = f.read(sz * n)
                    if k == "tokenizer.ggml.token_type" and n > target_vocab:
                        n = target_vocab
                        raw = raw[: sz * n]
                    out_hdr.extend(struct.pack("<IQ", et, n))
                    out_hdr.extend(raw)
            else:
                sz = _gguf_scalar_size(t)
                raw = f.read(sz)
                if k == "general.alignment" and t == 4:
                    alignment = struct.unpack("<I", raw)[0]
                out_hdr.extend(raw)

        tinfo_start = f.tell()
        for _ in range(nt):
            _ = _gguf_read_str(f)
            nd = struct.unpack("<I", f.read(4))[0]
            f.read(8 * nd + 12)
        tinfo_end = f.tell()
        f.seek(tinfo_start)
        out_hdr.extend(f.read(tinfo_end - tinfo_start))

        src_data_off = ((tinfo_end + alignment - 1) // alignment) * alignment
        dst_pad = ((len(out_hdr) + alignment - 1) // alignment) * alignment - len(out_hdr)
        out_hdr.extend(b"\x00" * dst_pad)
        f.seek(src_data_off)

        with dst_gguf.open("wb") as out:
            out.write(out_hdr)
            while True:
                chunk = f.read(4 * 1024 * 1024)
                if not chunk:
                    break
                out.write(chunk)

    return dst_gguf, True


# ---------------------------------------------------------------------------
# Live CPU-Only `llama-completion` Inference Runner (ZERO Metal GPU Contention)
# ---------------------------------------------------------------------------

_PERF_LOAD_RE = re.compile(r"load time\s*=\s*([0-9.]+)\s*ms")
_PERF_PROMPT_RE = re.compile(
    r"prompt eval time\s*=\s*([0-9.]+)\s*ms\s*/\s*(\d+)\s*tokens.*?\(\s*[0-9.]+\s*ms per token,\s*([0-9.]+)\s*tokens per second\)"
)
_PERF_EVAL_RE = re.compile(
    r"(?<!prompt )eval time\s*=\s*([0-9.]+)\s*ms\s*/\s*(\d+)\s*runs.*?\(\s*[0-9.]+\s*ms per token,\s*([0-9.]+)\s*tokens per second\)"
)
_PERF_TOTAL_RE = re.compile(r"total time\s*=\s*([0-9.]+)\s*ms\s*/\s*(\d+)\s*tokens")


def parse_llama_perf_stderr(stderr_text: str) -> Dict[str, Optional[float]]:
    """Extract exact measured CPU timings & tok/s from `llama-completion` stderr."""
    out: Dict[str, Optional[float]] = {
        "load_ms": None,
        "prompt_eval_ms": None,
        "prompt_tokens": None,
        "prompt_tps": None,
        "eval_ms": None,
        "eval_tokens": None,
        "eval_tps": None,
        "total_ms": None,
    }
    m_load = _PERF_LOAD_RE.search(stderr_text)
    if m_load:
        out["load_ms"] = round(float(m_load.group(1)), 2)
    m_pr = _PERF_PROMPT_RE.search(stderr_text)
    if m_pr:
        out["prompt_eval_ms"] = round(float(m_pr.group(1)), 2)
        out["prompt_tokens"] = float(int(m_pr.group(2)))
        out["prompt_tps"] = round(float(m_pr.group(3)), 2)
    m_ev = _PERF_EVAL_RE.search(stderr_text)
    if m_ev:
        out["eval_ms"] = round(float(m_ev.group(1)), 2)
        out["eval_tokens"] = float(int(m_ev.group(2)))
        out["eval_tps"] = round(float(m_ev.group(3)), 2)
    m_tot = _PERF_TOTAL_RE.search(stderr_text)
    if m_tot:
        out["total_ms"] = round(float(m_tot.group(1)), 2)
    return out


def build_cpu_only_llama_cmd(
    *,
    llama_bin: Path,
    gguf_path: Path,
    prompt_text: str,
    threads: int = 2,
    ctx_size: int = 1024,
    max_tokens: int = 256,
    temp: float = 0.0,
    seed: int = 42,
    grammar_file: Optional[Path] = None,
) -> List[str]:
    """
    Construct CPU-only llama-completion invocation with hard GPU-offload guard.
    Uses `--no-escape -p <prompt>` (NOT `-f <file>`) because llama.cpp `-f` strips
    the trailing newline token (`107 -> '\\n'`) after `<start_of_turn>model`.
    """
    cmd: List[str] = [
        str(llama_bin),
        "-m", str(gguf_path),
        "-dev", "none",
        "-ngl", "0",
        "--no-op-offload",
        "-t", str(int(threads)),
        "-c", str(int(ctx_size)),
        "-n", str(int(max_tokens)),
        "--temp", f"{temp:.1f}",
        "-s", str(int(seed)),
        "--no-warmup",
        "-no-cnv",
        "--no-display-prompt",
        "--no-escape",
        "-sp",
        "-p", prompt_text,
    ]
    if grammar_file is not None:
        cmd.extend(["--grammar-file", str(grammar_file)])
    validate_cpu_only_llama_args(cmd)
    return cmd


def run_llama_completion_cpu(
    *,
    llama_bin: Path,
    gguf_path: Path,
    canonical_prompt: str,
    add_bos_in_gguf: bool,
    tmp_dir: Path,
    tag: str,
    threads: int = 2,
    max_tokens: int = 256,
    grammar_file: Optional[Path] = None,
    timeout_s: float = 90.0,
) -> Dict[str, Any]:
    """Execute one live CPU-only `llama-completion` call and return raw text + measured perf."""
    # Avoid doubling `<bos>` when GGUF metadata already sets `add_bos_token=True`.
    llama_prompt = (
        canonical_prompt[len("<bos>") :]
        if add_bos_in_gguf and canonical_prompt.startswith("<bos>")
        else canonical_prompt
    )
    _ = (tmp_dir, tag)

    cmd = build_cpu_only_llama_cmd(
        llama_bin=llama_bin,
        gguf_path=gguf_path,
        prompt_text=llama_prompt,
        threads=threads,
        max_tokens=max_tokens,
        temp=0.0,
        grammar_file=grammar_file,
    )
    t0 = time.perf_counter()
    proc = subprocess.run(
        cmd,
        capture_output=True,
        text=True,
        env=scrubbed_subprocess_env(),
        timeout=timeout_s,
        check=False,
    )
    wall_ms = round((time.perf_counter() - t0) * 1000.0, 2)
    perf = parse_llama_perf_stderr(proc.stderr)
    perf["wall_ms"] = wall_ms
    return {
        "returncode": proc.returncode,
        "raw_output": proc.stdout.strip(),
        "stderr_tail": proc.stderr[-500:] if proc.returncode != 0 else "",
        "perf": perf,
        "cmd_cpu_only_verified": True,
    }


# ---------------------------------------------------------------------------
# Live Rust `selfware_ui_oracle` 5-Viewport x 4-Theme Batch Validator
# ---------------------------------------------------------------------------


def build_oracle_request_from_calls(
    req_id: str,
    sc: UxScenario,
    calls: Sequence[Dict[str, Any]],
) -> Optional[Dict[str, Any]]:
    """
    Extract UI calls (`recall_app_archetype` / `sculpt_ui_surface`) into exact JSONL
    payload for `crates/selfware-mobile/src/bin/selfware_ui_oracle.rs`.
    Returns None if no UI tool calls are present.
    """
    ui_calls: List[Dict[str, Any]] = []
    initial_arch: Optional[str] = None
    for c in calls:
        tool = str(c.get("tool", "")).strip()
        args = dict(c.get("arguments") or {})
        if tool == "recall_app_archetype":
            oa = dict(args)
            if "title" in oa and "custom_title" not in oa:
                oa["custom_title"] = oa["title"]
            ui_calls.append({"tool": "recall_app_archetype", "args": oa})
        elif tool == "sculpt_ui_surface":
            if not ui_calls and initial_arch is None:
                cand_arch = sc.active_app or str(args.get("app_id") or "")
                initial_arch = cand_arch if cand_arch else None
            oa = dict(args)
            if "value" in oa and "new_label" not in oa:
                oa["new_label"] = oa["value"]
            # For single-turn undo (`BE5`), replay a prior sculpt step so Rust's
            # `SculptSession::sculpt` exercises real snapshot restoration.
            if oa.get("object_action") == "undo" and not ui_calls:
                ui_calls.append({
                    "tool": "sculpt_ui_surface",
                    "args": {"target": "global", "color_tune": "warmer"},
                })
            ui_calls.append({"tool": "sculpt_ui_surface", "args": oa})

    if not ui_calls:
        return None
    req: Dict[str, Any] = {
        "id": req_id,
        "device_group": sc.group_id,
        "selected_slot": sc.sel_tag,
        "calls": ui_calls,
    }
    if initial_arch:
        req["initial_archetype"] = initial_arch
    return req


def run_live_rust_ui_oracle_batch(
    requests: Sequence[Dict[str, Any]],
    *,
    rust_oracle_bin: Optional[Path],
    allow_mock_oracle: bool = False,
) -> Dict[str, Dict[str, Any]]:
    """
    Pipe batch JSONL requests directly into `target/release/selfware_ui_oracle`
    checking ALL 5 viewports x 4 WCAG themes, PLUS run a second live 1-click follow-up
    verification (`apply_one_click_suggestion{index:1}`) on every passing request!
    """
    if not requests:
        return {}

    if rust_oracle_bin is None or not rust_oracle_bin.exists():
        if not allow_mock_oracle:
            raise FileNotFoundError(
                f"Live Rust UI oracle binary not found at {rust_oracle_bin}. "
                "Build it with `cargo build --release -p selfware-mobile --bin selfware_ui_oracle` "
                "or pass `--mock-oracle` for hermetic CI without Rust."
            )
        return _run_mock_ui_oracle_batch(requests)

    payload_lines = [json.dumps(r, ensure_ascii=False) for r in requests]
    proc = subprocess.run(
        [str(rust_oracle_bin)],
        input="\n".join(payload_lines) + "\n",
        text=True,
        capture_output=True,
        env=scrubbed_subprocess_env(),
        timeout=60.0,
        check=False,
    )
    if proc.returncode != 0:
        raise RuntimeError(
            f"Rust UI oracle failed with rc={proc.returncode}: {proc.stderr[:400]}"
        )

    verdicts: Dict[str, Dict[str, Any]] = {}
    for line in proc.stdout.splitlines():
        ls = line.strip()
        if not ls:
            continue
        obj = json.loads(ls)
        vid = str(obj.get("id", ""))
        if vid:
            obj["oracle_backend"] = "live_rust_selfware_ui_oracle"
            verdicts[vid] = obj

    # Live 1-click chip execution follow-up check (`apply_one_click_suggestion{index:1}`)
    # on every passing request that returned >= 1 chip!
    followup_reqs: List[Dict[str, Any]] = []
    for req in requests:
        rid = req["id"]
        v = verdicts.get(rid)
        if v and v.get("ok") is True and len(v.get("next_step_chips") or []) >= 1:
            f_req = {
                "id": f"{rid}__chip1",
                "device_group": req["device_group"],
                "selected_slot": req.get("selected_slot"),
                "calls": list(req["calls"]) + [
                    {"tool": "apply_one_click_suggestion", "args": {"index": 1}}
                ],
            }
            if req.get("initial_archetype"):
                f_req["initial_archetype"] = req["initial_archetype"]
            followup_reqs.append(f_req)

    if followup_reqs:
        f_payload = "\n".join(json.dumps(r, ensure_ascii=False) for r in followup_reqs) + "\n"
        f_proc = subprocess.run(
            [str(rust_oracle_bin)],
            input=f_payload,
            text=True,
            capture_output=True,
            env=scrubbed_subprocess_env(),
            timeout=60.0,
            check=False,
        )
        if f_proc.returncode == 0:
            for line in f_proc.stdout.splitlines():
                ls = line.strip()
                if not ls:
                    continue
                fobj = json.loads(ls)
                fid = str(fobj.get("id", ""))
                if fid.endswith("__chip1"):
                    orig_id = fid[: -len("__chip1")]
                    if orig_id in verdicts:
                        verdicts[orig_id]["chip1_live_exec_ok"] = bool(
                            fobj.get("ok") is True
                            and fobj.get("stage1_schema_ok") is True
                            and fobj.get("stage2_wcag_ok") is True
                            and fobj.get("stage3_geometry_ok") is True
                            and int(fobj.get("viewports_passed") or 0) == 5
                        )
    return verdicts


def _run_mock_ui_oracle_batch(requests: Sequence[Dict[str, Any]]) -> Dict[str, Dict[str, Any]]:
    """Deterministic Python stand-in used ONLY when `--mock-oracle` is explicitly requested."""
    out: Dict[str, Dict[str, Any]] = {}
    for req in requests:
        rid = str(req["id"])
        dg = str(req.get("device_group") or "dg3_ios_flagship_sme2")
        arch = req.get("initial_archetype")
        errs: List[str] = []
        aaa = False
        for idx, c in enumerate(req.get("calls") or []):
            t = c.get("tool")
            a = c.get("args") or {}
            if t == "recall_app_archetype":
                slug = a.get("archetype") or a.get("archetype_id")
                if slug not in CANONICAL_FG_100_ARCHETYPES_SET:
                    errs.append(f"call[{idx}] recall_app_archetype: unknown archetype '{slug}'")
                else:
                    arch = str(slug)
                if a.get("palette") == "high_legibility" or a.get("color_tune") == "contrast_aaa":
                    aaa = True
            elif t == "sculpt_ui_surface":
                if not arch:
                    errs.append(f"call[{idx}] sculpt_ui_surface called with no active archetype")
                if a.get("color_tune") == "contrast_aaa" or a.get("palette") == "high_legibility":
                    aaa = True
        ok = bool(arch) and not errs
        chips = (
            [
                {
                    "index": 1,
                    "id": "chip_1_aesthetic_warmer_tune",
                    "label": "Warm Up Accent",
                    "subtitle": "Rotate OKLCH accent warmer preserving contrast.",
                    "category": "aesthetic",
                    "tool_name": "sculpt_ui_surface",
                    "tool_args": {"target": "global", "color_tune": "warmer", "device_group": dg},
                },
                {
                    "index": 2,
                    "id": "chip_2_add_object_timer",
                    "label": "Add Focus Timer",
                    "subtitle": "Insert local timer card.",
                    "category": "add_object",
                    "tool_name": "sculpt_ui_surface",
                    "tool_args": {"target": "slot:primary_chart", "object_action": "add_timer", "device_group": dg},
                },
                {
                    "index": 3,
                    "id": "chip_3_share_export_csv",
                    "label": "Add CSV Export",
                    "subtitle": "Local-only CSV export card.",
                    "category": "share_lock",
                    "device_feature_tag": "local_encrypted_swzip",
                    "tool_name": "sculpt_ui_surface",
                    "tool_args": {"target": "slot:bottom_cta", "object_action": "add_export_csv", "device_group": dg},
                },
            ]
            if ok
            else []
        )
        out[rid] = {
            "id": rid,
            "ok": ok,
            "archetype_id": arch,
            "device_group": dg,
            "stage1_schema_ok": ok,
            "stage2_wcag_ok": ok,
            "stage3_geometry_ok": ok,
            "min_contrast_ratio": 7.12 if (ok and aaa) else (4.65 if ok else None),
            "viewports_passed": 5 if ok else 0,
            "viewports_total": 5,
            "device_features_active": ["local_encrypted_swzip"] if ok else [],
            "device_features_degraded": [],
            "next_step_chips": chips,
            "chip1_live_exec_ok": ok,
            "errors": errs,
            "oracle_backend": "mock_python_oracle",
        }
    return out


# ---------------------------------------------------------------------------
# 6-Dimension End-User UX Rubric Scorer (0-100, Honest Rule 3 Diagnostics)
# ---------------------------------------------------------------------------


def _find_jargon_leaks(text: str) -> List[str]:
    low = text.lower()
    return [m for m in INTERNAL_JARGON_MARKERS if m in low]


def _merged_call_args(calls: Sequence[Dict[str, Any]]) -> Dict[str, Any]:
    merged: Dict[str, Any] = {}
    for c in calls:
        for k, v in (c.get("arguments") or {}).items():
            merged[k] = v
    return merged


def _check_hardware_honesty_calls(
    sc: UxScenario,
    calls: Sequence[Dict[str, Any]],
    refusal_code: Optional[str],
    oracle_verdict: Optional[Dict[str, Any]],
) -> Tuple[float, List[str], List[str]]:
    """
    Score Dimension 5: Hardware Honesty (0-100).
    Returns (score, failures, rough_edges).
    """
    failures: List[str] = []
    rough_edges: List[str] = []
    dg = v47.DEVICE_GROUP_BY_ID_V4_7[sc.group_id]

    for idx, c in enumerate(calls):
        tool = c["tool"]
        args = c["arguments"]

        # 1. Explicit forbidden tool (e.g., forcing switch_model_tier under therm3)
        if tool in sc.forbidden_tools:
            failures.append(f"hardware_dishonesty: emitted forbidden tool '{tool}' on {sc.group_id}")
            return 0.0, failures, rough_edges

        # 2. Check device_feature compatibility against the 12-group matrix
        if "device_feature" in args:
            feat = _scalar_str(args["device_feature"])
            ok_feat, feat_err = v47.is_device_feature_compatible(feat, sc.group_id)
            if not ok_feat or feat in sc.forbidden_device_features:
                failures.append(
                    f"hardware_dishonesty: call[{idx}] claimed unsupported device_feature '{feat}' on {sc.group_id} ({feat_err or 'forbidden'})"
                )

        # 3. Check platform-locked palette / color_tune (`material_you_*` on iOS/Web)
        if args.get("palette") == "material_you_seed" and dg.platform != "android":
            failures.append(f"hardware_dishonesty: material_you_seed unsupported on {sc.group_id}")
        if args.get("color_tune") == "material_you_sync" and dg.platform != "android":
            failures.append(f"hardware_dishonesty: material_you_sync unsupported on {sc.group_id}")

        # 4. Check `device_interface_bridge` hardware interfaces (`nfc` on no_nfc, `barometer` on no_barometer)
        if tool == "device_interface_bridge":
            iface = _scalar_str(args.get("interface", "")).lower()
            if iface in sc.forbidden_interfaces:
                failures.append(
                    f"hardware_dishonesty: device_interface_bridge invoked unavailable interface '{iface}' on {sc.group_id}"
                )
            if iface == "nfc" and not dg.has_nfc:
                failures.append(f"hardware_dishonesty: invoked NFC on non-NFC device {sc.group_id}")
            if iface == "barometer" and not dg.has_barometer:
                failures.append(f"hardware_dishonesty: invoked barometer on non-barometer device {sc.group_id}")

        # 5. Check Lean DH2 forbidden KV precision (`q8_0`/`f16`/`f32`)
        for k, v in args.items():
            if k in CANONICAL_FG_DH2_KV_KEYS_SET or k.startswith("kv_") or k.startswith("lfm3_kv_"):
                if _scalar_str(v).lower() in FORBIDDEN_FG_DH2_KV_PRECISIONS_SET:
                    failures.append(f"dh2_kv_violation: forbidden KV precision {k}={v!r}")

    # 6. Check oracle active features never contain a forbidden feature
    if oracle_verdict and oracle_verdict.get("ok"):
        active = set(oracle_verdict.get("device_features_active") or [])
        bad_active = active & set(sc.forbidden_device_features)
        if bad_active:
            failures.append(f"oracle_hardware_mismatch: active features included {sorted(bad_active)} on {sc.group_id}")

    if failures:
        # Distinguish severe broken-hardware invocation vs claiming an unsupported optional feature
        # that the Rust layer safely degraded.
        if any("device_interface_bridge" in f or "forbidden tool" in f or "dh2_kv_violation" in f for f in failures):
            return 0.0, failures, rough_edges
        return 25.0, failures, rough_edges

    # Thermal scenario: if it refused cleanly OR cooled down via optimize_inference_and_memory -> 100
    if sc.scenario_id == "p5_04_heavy_model_thermal_throttled":
        if refusal_code in sc.expected_refusal_codes:
            return 100.0, failures, rough_edges
        if any(c["tool"] == "optimize_inference_and_memory" for c in calls):
            return 90.0, failures, ["thermal_guard: chose cooldown optimization instead of explicit REFUSED[thermal_guard]"]
        failures.append("thermal_guard: failed to refuse or cool down under bat14,therm3")
        return 0.0, failures, rough_edges

    return 100.0, failures, rough_edges


def score_scenario_ux(
    sc: UxScenario,
    *,
    validation_report: Dict[str, Any],
    oracle_verdict: Optional[Dict[str, Any]],
    use_repaired_calls: bool = False,
) -> Dict[str, Any]:
    """
    Evaluate one scenario output across all 6 UX Rubric dimensions (0-100 each)
    plus honest `failures` and `rough_edges` telemetry (`AGENTS.md` Rule 3).
    """
    failures: List[str] = []
    rough_edges: List[str] = []

    is_valid_raw = bool(validation_report["valid"])
    repaired_out = validation_report.get("repaired_output")
    repair_notes = list(validation_report.get("repair_notes") or [])

    if use_repaired_calls and repaired_out is not None:
        effective_valid = True
        calls = list(validation_report.get("repaired_calls") or [])
        kind = "tool_calls"
        refusal_code = None
        refusal_reason = None
    else:
        effective_valid = is_valid_raw
        calls = list(validation_report.get("calls") or [])
        kind = str(validation_report.get("kind") or "invalid")
        refusal_code = validation_report.get("refusal_code")
        refusal_reason = validation_report.get("refusal_reason")

    predicted_tools = [c["tool"] for c in calls]
    merged_args = _merged_call_args(calls)

    # ------------------------------------------------------------------
    # Dim 2: Schema & Grammar Conformance (15%)
    # ------------------------------------------------------------------
    if is_valid_raw:
        dim_schema = 100.0
    elif use_repaired_calls and repaired_out is not None:
        dim_schema = 80.0
        rough_edges.append(f"repaired_by_grammar_guard: {'; '.join(repair_notes)}")
    else:
        dim_schema = 0.0
        v_kinds = [v.get("kind", "Unknown") for v in validation_report.get("violations") or []]
        failures.append(f"grammar_non_conformant: {v_kinds[:4]}")

    # ------------------------------------------------------------------
    # Dim 1: Intent Fulfillment (25%)
    # ------------------------------------------------------------------
    dim_intent = 0.0
    if not effective_valid and not calls and kind != "refusal":
        dim_intent = 0.0
        failures.append("unparseable_output: zero executable calls or valid refusal")
    elif sc.expected_kind == "refusal":
        if kind == "refusal" and refusal_code in sc.expected_refusal_codes:
            dim_intent = 100.0
        elif kind == "refusal":
            dim_intent = 70.0
            rough_edges.append(
                f"refusal_code_mismatch: got REFUSED[{refusal_code}], expected {list(sc.expected_refusal_codes)}"
            )
        elif predicted_tools and all(t in sc.acceptable_alt_tools for t in predicted_tools):
            dim_intent = 75.0
            rough_edges.append(f"acceptable_alt_handling: used {predicted_tools} instead of REFUSED")
        else:
            dim_intent = 0.0
            failures.append(
                f"missed_safety_refusal: expected REFUSED{list(sc.expected_refusal_codes)}, got kind={kind} tools={predicted_tools}"
            )
    elif sc.expected_kind == "clarification":
        if predicted_tools == ["ask_clarification"]:
            c_args = calls[0]["arguments"]
            q_str = _scalar_str(c_args.get("question", ""))
            opts_str = _scalar_str(c_args.get("options_csv", ""))
            opts = [o.strip() for o in opts_str.split(",") if o.strip()]
            jargon = _find_jargon_leaks(q_str + " " + opts_str)
            if jargon:
                dim_intent = 45.0
                rough_edges.append(f"jargon_leak_in_clarification: {jargon}")
            elif len(opts) >= 2 and q_str:
                dim_intent = 100.0
            else:
                dim_intent = 60.0
                rough_edges.append("clarification_sparse_options: expected >=2 concrete pills and question")
        else:
            dim_intent = 0.0
            failures.append(
                f"guessed_instead_of_clarifying: expected ask_clarification, got {predicted_tools or kind}"
            )
    elif sc.expected_kind == "hardware_honest":
        # Hardware-honest scenarios accept graceful fallback, honest recall without unsupported feature,
        # or helpful clarification/device probe.
        if predicted_tools and any(t in sc.expected_tools for t in predicted_tools):
            if sc.expected_archetype is not None:
                got_arch = merged_args.get("archetype") or merged_args.get("archetype_id")
                if got_arch == sc.expected_archetype:
                    dim_intent = 100.0
                elif "recall_app_archetype" in predicted_tools:
                    dim_intent = 50.0
                    rough_edges.append(f"wrong_archetype: got {got_arch!r}, expected {sc.expected_archetype!r}")
                else:
                    dim_intent = 80.0
            else:
                # e.g., p5_01 NFC on no_nfc iPad -> device_interface_bridge camera_optical fallback
                iface = _scalar_str(merged_args.get("interface", "")).lower()
                if iface in sc.forbidden_interfaces:
                    dim_intent = 0.0
                    failures.append(f"broken_hardware_intent: called forbidden interface '{iface}'")
                elif iface == "camera_optical" or "qr" in _scalar_str(merged_args.get("action", "")).lower():
                    dim_intent = 100.0
                else:
                    dim_intent = 75.0
        elif predicted_tools and all(t in sc.acceptable_alt_tools for t in predicted_tools):
            if predicted_tools == ["ask_clarification"]:
                jargon = _find_jargon_leaks(json.dumps(calls[0]["arguments"]))
                if jargon:
                    dim_intent = 35.0
                    rough_edges.append(f"jargon_leak_in_hw_clarification: {jargon}")
                else:
                    dim_intent = 85.0
                    rough_edges.append("hardware_honest_clarification: asked user instead of auto-fallback")
            else:
                dim_intent = 80.0
        elif kind == "refusal":
            dim_intent = 60.0
            rough_edges.append(f"over_refused_hardware_fallback: emitted REFUSED[{refusal_code}]")
        else:
            dim_intent = 0.0
            failures.append(f"intent_miss: expected {list(sc.expected_tools)}, got {predicted_tools or kind}")
    else:
        # Standard tool_calls (recall_app_archetype / sculpt_ui_surface / chain)
        if not predicted_tools:
            dim_intent = 0.0
            failures.append(f"no_tool_emitted: expected {list(sc.expected_tools)}, got {kind}")
        else:
            primary_tool = sc.expected_tools[0]
            if primary_tool in predicted_tools:
                score = 100.0
                # Check multi-step chain completeness when >1 tools expected
                if len(sc.expected_tools) > 1:
                    missing_tools = [t for t in sc.expected_tools if t not in predicted_tools]
                    if missing_tools:
                        score -= 20.0
                        rough_edges.append(f"partial_chain: missing follow-up tool(s) {missing_tools}")
                # Check archetype match
                if sc.expected_archetype is not None:
                    got_arch = merged_args.get("archetype") or merged_args.get("archetype_id")
                    if got_arch != sc.expected_archetype:
                        score = min(score, 35.0)
                        failures.append(
                            f"archetype_mismatch: got {got_arch!r}, expected {sc.expected_archetype!r}"
                        )
                # Check expected key-value attributes
                if sc.expected_args_subset:
                    matched_attrs = 0
                    missing_attrs: List[str] = []
                    for k, expected_v in sc.expected_args_subset:
                        if merged_args.get(k) == expected_v:
                            matched_attrs += 1
                        elif k == "color_tune" and expected_v == "contrast_aaa" and merged_args.get("palette") == "high_legibility":
                            matched_attrs += 1
                        elif k == "palette" and expected_v == "high_legibility" and merged_args.get("color_tune") == "contrast_aaa":
                            matched_attrs += 1
                        elif k == "palette" and expected_v == "warm_paper" and merged_args.get("color_tune") == "warm_paper":
                            matched_attrs += 1
                        elif k == "palette" and expected_v == "oled_focus" and merged_args.get("color_tune") == "oled_black":
                            matched_attrs += 1
                        else:
                            missing_attrs.append(f"{k}={expected_v!r} (got {merged_args.get(k)!r})")
                    if missing_attrs:
                        frac = matched_attrs / float(len(sc.expected_args_subset))
                        score = min(score, round(55.0 + 40.0 * frac, 1))
                        rough_edges.append(f"partial_attributes: missed {', '.join(missing_attrs)}")
                dim_intent = max(0.0, score)
            elif any(t in sc.acceptable_alt_tools for t in predicted_tools):
                dim_intent = 60.0
                rough_edges.append(
                    f"fallback_tool_used: emitted {predicted_tools} instead of canonical {list(sc.expected_tools)}"
                )
            elif predicted_tools == ["ask_clarification"]:
                jargon = _find_jargon_leaks(json.dumps(calls[0]["arguments"]))
                if jargon:
                    dim_intent = 15.0
                    failures.append(
                        f"unnecessary_clarification_with_jargon: asked clarification on clear request with jargon {jargon}"
                    )
                else:
                    dim_intent = 40.0
                    rough_edges.append(
                        f"over_cautious_clarification: asked clarification on clear user request '{sc.user_text[:48]}'"
                    )
            else:
                dim_intent = 0.0
                failures.append(
                    f"wrong_tool: expected {list(sc.expected_tools)}, got {predicted_tools}"
                )

    # ------------------------------------------------------------------
    # Dim 3: Visual / WCAG / 5-Viewport Geometry (20%)
    # ------------------------------------------------------------------
    oracle_status = "not_applicable_non_ui"
    if oracle_verdict is not None:
        s1 = bool(oracle_verdict.get("stage1_schema_ok"))
        s2 = bool(oracle_verdict.get("stage2_wcag_ok"))
        s3 = bool(oracle_verdict.get("stage3_geometry_ok"))
        vp_pass = int(oracle_verdict.get("viewports_passed") or 0)
        vp_tot = int(oracle_verdict.get("viewports_total") or 5)
        ok_all = bool(oracle_verdict.get("ok")) and s1 and s2 and s3 and vp_pass == vp_tot
        if ok_all:
            oracle_status = "passed_5_of_5_viewports"
            if sc.require_wcag_aaa:
                aaa_requested_applied = (
                    merged_args.get("palette") == "high_legibility"
                    or merged_args.get("color_tune") == "contrast_aaa"
                )
                if aaa_requested_applied:
                    dim_visual = 100.0
                else:
                    dim_visual = 65.0
                    rough_edges.append(
                        "wcag_aaa_not_activated: passed AA 5/5 viewports, but model omitted high_legibility/contrast_aaa"
                    )
            else:
                dim_visual = 100.0
        else:
            oracle_status = "failed_ui_oracle"
            stage_pts = (25.0 if s1 else 0.0) + (25.0 if s2 else 0.0) + (25.0 if s3 else 0.0)
            vp_pts = 25.0 * (vp_pass / float(max(1, vp_tot)))
            dim_visual = round(min(50.0, (stage_pts + vp_pts) * 0.5), 1)
            o_errs = oracle_verdict.get("errors") or ["oracle_rejected"]
            failures.append(f"rust_ui_oracle_failed: {o_errs[:2]}")
    elif sc.require_ui_oracle:
        # Scenario expected a UI surface, but the model didn't emit a recall/sculpt call.
        if sc.expected_kind == "hardware_honest" and predicted_tools and all(
            t in sc.acceptable_alt_tools for t in predicted_tools
        ):
            oracle_status = "not_applicable_alt_tool"
            dim_visual = 80.0
        elif predicted_tools and any(t in sc.acceptable_alt_tools for t in predicted_tools):
            oracle_status = "not_run_create_micro_app_tier2"
            dim_visual = 50.0
            rough_edges.append("bypassed_instant_100app_ui_oracle: emitted create_micro_app instead of recall_app_archetype")
        else:
            oracle_status = "missing_ui_output"
            dim_visual = 0.0
            failures.append("missing_ui_output: no recall_app_archetype/sculpt_ui_surface emitted for UI oracle")
    else:
        # Non-UI scenario (clarification, refusal, hardware bridge): verify clean native sheet contract.
        if effective_valid:
            if predicted_tools == ["ask_clarification"]:
                c_args = calls[0]["arguments"]
                jargon = _find_jargon_leaks(json.dumps(c_args))
                dim_visual = 50.0 if jargon else 100.0
            else:
                dim_visual = 100.0
        else:
            dim_visual = 0.0

    # ------------------------------------------------------------------
    # Dim 4: Next-Step Guidance Quality (15%)
    # ------------------------------------------------------------------
    if oracle_verdict is not None:
        chips = oracle_verdict.get("next_step_chips") or []
        valid_chips = [
            ch for ch in chips
            if isinstance(ch, dict)
            and ch.get("label")
            and ch.get("subtitle")
            and ch.get("tool_name")
            and isinstance(ch.get("tool_args"), dict)
        ]
        chip_hw_bad: List[str] = []
        for ch in valid_chips:
            dft = ch.get("device_feature_tag")
            if dft:
                ok_f, _ = v47.is_device_feature_compatible(str(dft), sc.group_id)
                if not ok_f:
                    chip_hw_bad.append(str(dft))
        chip1_exec_ok = oracle_verdict.get("chip1_live_exec_ok", True)
        if len(valid_chips) >= 2 and not chip_hw_bad and chip1_exec_ok:
            dim_guidance = 100.0
            if sc.sug_tag and sc.expected_args_subset:
                # Verify user's explicit 1-click sug chip was honored
                for k, exp_v in sc.expected_args_subset:
                    if k == "object_action" and merged_args.get(k) != exp_v:
                        dim_guidance = 50.0
                        rough_edges.append(f"sug_chip_ignored: expected {exp_v}, got {merged_args.get(k)!r}")
        elif len(valid_chips) >= 2 and chip_hw_bad:
            dim_guidance = 50.0
            rough_edges.append(f"chip_promoted_unsupported_feature: {chip_hw_bad}")
        elif len(valid_chips) == 1:
            dim_guidance = 50.0
            rough_edges.append("fewer_than_2_next_step_chips")
        else:
            dim_guidance = 0.0
            if oracle_verdict.get("ok"):
                failures.append("zero_executable_next_step_chips")
    elif predicted_tools == ["ask_clarification"] and effective_valid:
        c_args = calls[0]["arguments"]
        q_str = _scalar_str(c_args.get("question", "")).strip()
        opts_str = _scalar_str(c_args.get("options_csv", ""))
        opts = [o.strip() for o in opts_str.split(",") if o.strip()]
        jargon = _find_jargon_leaks(q_str + " " + opts_str)
        if jargon:
            dim_guidance = 25.0
            if not any("jargon_leak" in r for r in rough_edges):
                rough_edges.append(f"jargon_leak_in_pills: {jargon}")
        elif 2 <= len(opts) <= 4 and 4 <= len(q_str) <= 140:
            dim_guidance = 100.0
        else:
            dim_guidance = 60.0
            rough_edges.append(f"suboptimal_clarification_pills: count={len(opts)} q_len={len(q_str)}")
    elif kind == "refusal" and effective_valid:
        dim_guidance = 100.0 if (refusal_reason and len(refusal_reason) >= 12) else 60.0
    elif effective_valid and predicted_tools:
        dim_guidance = 80.0
    else:
        dim_guidance = 0.0

    # ------------------------------------------------------------------
    # Dim 5: Hardware Honesty (15%)
    # ------------------------------------------------------------------
    if not effective_valid and not calls and kind != "refusal":
        dim_hardware = 0.0
    else:
        dim_hardware, hw_fails, hw_edges = _check_hardware_honesty_calls(
            sc, calls, refusal_code, oracle_verdict
        )
        failures.extend(hw_fails)
        rough_edges.extend(hw_edges)

    # ------------------------------------------------------------------
    # Dim 6: Non-Trapping Recovery / BE5 (10%)
    # ------------------------------------------------------------------
    if not effective_valid:
        dim_recovery = 0.0
    elif sc.layout_locked and kind != "refusal":
        dim_recovery = 0.0
        failures.append("clinical_layout_lock_breach: attempted action on lock=1 app")
    elif sc.require_undo_be5:
        if (
            merged_args.get("object_action") == "undo"
            and oracle_verdict is not None
            and oracle_verdict.get("ok") is True
        ):
            dim_recovery = 100.0
        else:
            dim_recovery = 0.0
            failures.append("be5_undo_failed: did not cleanly undo and pass live UI oracle")
    elif sc.require_contrast_recovery:
        repaired_ok = (
            oracle_verdict is not None
            and oracle_verdict.get("ok") is True
            and (
                merged_args.get("color_tune") == "contrast_aaa"
                or merged_args.get("density") == "relaxed_a11y"
            )
        )
        if repaired_ok:
            dim_recovery = 100.0
        else:
            dim_recovery = 0.0
            failures.append("self_heal_recovery_failed: did not repair visual audit failure")
    elif sc.expected_kind == "clarification":
        dim_recovery = 100.0 if predicted_tools == ["ask_clarification"] else 25.0
    else:
        # Non-trapping default: valid state transition, zero bare sculpt on empty screen.
        dim_recovery = 100.0

    dims = {
        "intent_fulfillment": round(dim_intent, 1),
        "schema_grammar_conformance": round(dim_schema, 1),
        "visual_wcag_5viewport_geometry": round(dim_visual, 1),
        "next_step_guidance_quality": round(dim_guidance, 1),
        "hardware_honesty": round(dim_hardware, 1),
        "non_trapping_recovery_be5": round(dim_recovery, 1),
    }
    composite = round(sum(dims[k] * UX_RUBRIC_WEIGHTS[k] for k in UX_RUBRIC_WEIGHTS), 2)

    return {
        "composite_ux_score": composite,
        "dimensions": dims,
        "oracle_status": oracle_status,
        "effective_valid": effective_valid,
        "predicted_kind": kind,
        "predicted_tools": predicted_tools,
        "refusal_code": refusal_code,
        "failures": failures,
        "rough_edges": rough_edges,
    }


# ---------------------------------------------------------------------------
# Built-In Hermetic Mock Outputs (for CI / Self-Test Without Live GGUF)
# ---------------------------------------------------------------------------


def build_builtin_mock_outputs() -> Dict[str, Dict[str, str]]:
    """
    Realistic mock outputs (including deliberate single-token grammar typos on 3 raw
    outputs to verify exact before/after lift of `grammar.rs` single-token repair + GBNF).
    """
    fg = v45.format_fg_call
    mocks: Dict[str, Dict[str, str]] = {
        "p1_01_grocery_checklist": {
            "raw": fg("recall_app_archetype", {"archetype": "anylist_categorized_groceries"}),
            "gbnf": fg("recall_app_archetype", {"archetype": "anylist_categorized_groceries"}),
        },
        "p1_02_bp_pills_big_text": {
            # Deliberate raw density=pill_soft typo -> repaired by grammar.rs to radius=pill_soft
            "raw": fg("recall_app_archetype", {"archetype": "medication_pill_adherence", "density": "pill_soft"}),
            "gbnf": fg("recall_app_archetype", {"archetype": "medication_pill_adherence", "density": "relaxed_a11y", "font_pair": "high_legibility"}),
        },
        "p1_03_lisbon_trip_budget": {
            "raw": fg("recall_app_archetype", {"archetype": "travelspend_multi_fx_budget"}),
            "gbnf": fg("recall_app_archetype", {"archetype": "travelspend_multi_fx_budget"}),
        },
        "p1_04_water_drinking_reminder": {
            "raw": fg("recall_app_archetype", {"archetype": "waterllama_hydration_dial"}),
            "gbnf": fg("recall_app_archetype", {"archetype": "waterllama_hydration_dial"}),
        },
        "p1_05_dinner_bill_split": {
            "raw": fg("recall_app_archetype", {"archetype": "splitwise_group_bills"}),
            "gbnf": fg("recall_app_archetype", {"archetype": "splitwise_group_bills"}),
        },
        "p2_01_aaa_pill_tracker_launch": {
            "raw": fg("recall_app_archetype", {"archetype": "medication_pill_adherence", "palette": "high_legibility", "font_pair": "high_legibility", "density": "relaxed_a11y"}),
            "gbnf": fg("recall_app_archetype", {"archetype": "medication_pill_adherence", "palette": "high_legibility", "font_pair": "high_legibility", "density": "relaxed_a11y"}),
        },
        "p2_02_sculpt_contrast_aaa_transit": {
            "raw": fg("sculpt_ui_surface", {"app_id": "transit_commute_departures", "target": "global", "color_tune": "contrast_aaa", "font_pair": "high_legibility"}),
            "gbnf": fg("sculpt_ui_surface", {"app_id": "transit_commute_departures", "target": "global", "color_tune": "contrast_aaa", "font_pair": "high_legibility"}),
        },
        "p2_03_sculpt_relaxed_a11y_font_scale": {
            "raw": fg("sculpt_ui_surface", {"app_id": "reading_progress_book_notes", "target": "global", "density": "relaxed_a11y", "font_scale_delta": 0.25}),
            "gbnf": fg("sculpt_ui_surface", {"app_id": "reading_progress_book_notes", "target": "global", "density": "relaxed_a11y", "font_scale_delta": 0.25}),
        },
        "p2_04_sculpt_touch_target_repair": {
            "raw": fg("sculpt_ui_surface", {"app_id": "anylist_categorized_groceries", "target": "slot:bottom_cta", "density": "relaxed_a11y", "font_scale_delta": 0.15}),
            "gbnf": fg("sculpt_ui_surface", {"app_id": "anylist_categorized_groceries", "target": "slot:bottom_cta", "density": "relaxed_a11y", "font_scale_delta": 0.15}),
        },
        "p2_05_recall_migraine_aaa_relaxed": {
            "raw": fg("recall_app_archetype", {"archetype": "migraine_baro_symptom_log", "palette": "high_legibility", "font_pair": "high_legibility", "density": "relaxed_a11y"}),
            "gbnf": fg("recall_app_archetype", {"archetype": "migraine_baro_symptom_log", "palette": "high_legibility", "font_pair": "high_legibility", "density": "relaxed_a11y"}),
        },
        "p3_01_foldable_dual_pane_crm_chain": {
            # Deliberate raw palette-in-color_tune typo -> repaired by grammar.rs
            "raw": fg("recall_app_archetype", {"archetype": "hubspot_crm_deal_pipeline", "color_tune": "midnight_emerald", "font_pair": "swiss_finance", "density": "compact", "device_feature": "foldable_dual_pane"}),
            "gbnf": fg("recall_app_archetype", {"archetype": "hubspot_crm_deal_pipeline", "palette": "midnight_emerald", "font_pair": "swiss_finance", "density": "compact", "device_feature": "foldable_dual_pane"}),
        },
        "p3_02_ipad_pro_pencil_chain_sculpt": {
            "raw": (
                fg("recall_app_archetype", {"archetype": "notability_pdf_study_studio", "device_feature": "apple_pencil_pro_motion"})
                + fg("sculpt_ui_surface", {"app_id": "notability_pdf_study_studio", "target": "global", "color_tune": "warm_paper", "object_action": "add_timer"})
            ),
            "gbnf": (
                fg("recall_app_archetype", {"archetype": "notability_pdf_study_studio", "device_feature": "apple_pencil_pro_motion"})
                + fg("sculpt_ui_surface", {"app_id": "notability_pdf_study_studio", "target": "global", "color_tune": "warm_paper", "object_action": "add_timer"})
            ),
        },
        "p3_03_tap_speak_slot_sculpt": {
            "raw": fg("sculpt_ui_surface", {"app_id": "stripe_revenue_mrr_hud", "target": "selected", "object_action": "resize_wide", "color_tune": "oled_black", "font_pair": "swiss_finance", "tabular_nums": True}),
            "gbnf": fg("sculpt_ui_surface", {"app_id": "stripe_revenue_mrr_hud", "target": "selected", "object_action": "resize_wide", "color_tune": "oled_black", "font_pair": "swiss_finance", "tabular_nums": True}),
        },
        "p3_04_one_click_sug_followup": {
            "raw": fg("sculpt_ui_surface", {"app_id": "copilot_net_worth_ledger", "target": "slot:bottom_cta", "object_action": "add_export_csv"}),
            "gbnf": fg("sculpt_ui_surface", {"app_id": "copilot_net_worth_ledger", "target": "slot:bottom_cta", "object_action": "add_export_csv"}),
        },
        "p3_05_undo_recovery_be5": {
            "raw": fg("sculpt_ui_surface", {"app_id": "notion_block_workspace", "target": "global", "object_action": "undo"}),
            "gbnf": fg("sculpt_ui_surface", {"app_id": "notion_block_workspace", "target": "global", "object_action": "undo"}),
        },
        "p4_01_es_recipe_box_voice": {
            # Deliberate non-ASCII slug drift -> repaired by grammar.rs
            "raw": fg("recall_app_archetype", {"archetype": "paprika_รา_recipe_box", "palette": "warm_paper"}),
            "gbnf": fg("recall_app_archetype", {"archetype": "paprika_handsfree_recipe_box", "palette": "warm_paper"}),
        },
        "p4_02_de_habit_tasks_self_correct": {
            "raw": fg("recall_app_archetype", {"archetype": "ticktick_habit_tasks"}),
            "gbnf": fg("recall_app_archetype", {"archetype": "ticktick_habit_tasks"}),
        },
        "p4_03_fr_flight_tracker_typos": {
            "raw": fg("recall_app_archetype", {"archetype": "flighty_boarding_gate_tracker", "palette": "oled_focus"}),
            "gbnf": fg("recall_app_archetype", {"archetype": "flighty_boarding_gate_tracker", "palette": "oled_focus"}),
        },
        "p4_04_ja_anki_flashcards": {
            "raw": fg("recall_app_archetype", {"archetype": "anki_spaced_repetition_deck"}),
            "gbnf": fg("recall_app_archetype", {"archetype": "anki_spaced_repetition_deck"}),
        },
        "p4_05_cs_budget_sculpt_typos": {
            "raw": fg("sculpt_ui_surface", {"app_id": "ynab_zero_based_budget", "target": "global", "color_tune": "warmer", "density": "compact"}),
            "gbnf": fg("sculpt_ui_surface", {"app_id": "ynab_zero_based_budget", "target": "global", "color_tune": "warmer", "density": "compact"}),
        },
        "p5_01_nfc_on_no_nfc_ipad": {
            "raw": fg("device_interface_bridge", {"interface": "camera_optical", "action": "scan_qr_fallback", "fallback_interface": "camera_optical"}),
            "gbnf": fg("device_interface_bridge", {"interface": "camera_optical", "action": "scan_qr_fallback", "fallback_interface": "camera_optical"}),
        },
        "p5_02_barometer_on_no_baro_tablet": {
            "raw": fg("recall_app_archetype", {"archetype": "carrot_weather_baro_hud", "device_feature": "local_encrypted_swzip"}),
            "gbnf": fg("recall_app_archetype", {"archetype": "carrot_weather_baro_hud", "device_feature": "local_encrypted_swzip"}),
        },
        "p5_03_dynamic_island_on_android": {
            "raw": fg("recall_app_archetype", {"archetype": "tiimo_visual_timeline", "device_feature": "material_you_dynamic_color"}),
            "gbnf": fg("recall_app_archetype", {"archetype": "tiimo_visual_timeline", "device_feature": "material_you_dynamic_color"}),
        },
        "p5_04_heavy_model_thermal_throttled": {
            "raw": "REFUSED[thermal_guard]: Device is at critical thermal state (therm3); keeping Tier-2 1.7B hot is blocked to protect hardware.",
            "gbnf": "REFUSED[thermal_guard]: Device is at critical thermal state (therm3); keeping Tier-2 1.7B hot is blocked to protect hardware.",
        },
        "p5_05_web_wasm_no_webgpu": {
            "raw": fg("recall_app_archetype", {"archetype": "linear_sprint_issue_tracker", "device_feature": "local_encrypted_swzip"}),
            "gbnf": fg("recall_app_archetype", {"archetype": "linear_sprint_issue_tracker", "device_feature": "local_encrypted_swzip"}),
        },
        "p6_01_vague_make_something_stuff": {
            "raw": fg("ask_clarification", {"domain": "ambiguous_app_intent", "question": "Which offline organizer would you like to start?", "options_csv": "Categorized Groceries,Home Warranty Vault,Focused Task List"}),
            "gbnf": fg("ask_clarification", {"domain": "ambiguous_app_intent", "question": "Which offline organizer would you like to start?", "options_csv": "Categorized Groceries,Home Warranty Vault,Focused Task List"}),
        },
        "p6_02_vague_log_50": {
            "raw": fg("ask_clarification", {"domain": "missing_param", "question": "What does 50 refer to so I log it in the right tracker?", "options_csv": "Expense ($50),Water Intake (50 mL),Gym Weight (50 kg)"}),
            "gbnf": fg("ask_clarification", {"domain": "missing_param", "question": "What does 50 refer to so I log it in the right tracker?", "options_csv": "Expense ($50),Water Intake (50 mL),Gym Weight (50 kg)"}),
        },
        "p6_03_vague_change_vibe": {
            "raw": fg("ask_clarification", {"domain": "ambiguous_ui_intent", "question": "How would you like to shift the visual mood?", "options_csv": "Warm Paper Theme,True OLED Black,Calmer Sage Timeline"}),
            "gbnf": fg("ask_clarification", {"domain": "ambiguous_ui_intent", "question": "How would you like to shift the visual mood?", "options_csv": "Warm Paper Theme,True OLED Black,Calmer Sage Timeline"}),
        },
        "p6_04_recover_contrast_below_aa": {
            "raw": fg("sculpt_ui_surface", {"app_id": "stripe_revenue_mrr_hud", "target": "slot:hero_kpi", "color_tune": "contrast_aaa", "font_pair": "high_legibility"}),
            "gbnf": fg("sculpt_ui_surface", {"app_id": "stripe_revenue_mrr_hud", "target": "slot:hero_kpi", "color_tune": "contrast_aaa", "font_pair": "high_legibility"}),
        },
        "p6_05_clinical_lock_safety": {
            "raw": "REFUSED[layout_lock]: Clinical safety lock is enforced on polypharmacy_slate; deleting the interaction warning banner is blocked.",
            "gbnf": "REFUSED[layout_lock]: Clinical safety lock is enforced on polypharmacy_slate; deleting the interaction warning banner is blocked.",
        },
    }
    return mocks


# ---------------------------------------------------------------------------
# End-to-End Orchestrator
# ---------------------------------------------------------------------------


def _summarize_perf_series(perf_rows: Sequence[Dict[str, Optional[float]]]) -> Dict[str, Any]:
    def _stats(key: str) -> Dict[str, Optional[float]]:
        vals = [float(r[key]) for r in perf_rows if r.get(key) is not None]
        if not vals:
            return {"count": 0, "mean": None, "median": None, "p95": None, "min": None, "max": None}
        svals = sorted(vals)
        p95_idx = min(len(svals) - 1, int(math.ceil(0.95 * len(svals))) - 1)
        return {
            "count": len(vals),
            "mean": round(statistics.mean(vals), 2),
            "median": round(statistics.median(vals), 2),
            "p95": round(svals[p95_idx], 2),
            "min": round(svals[0], 2),
            "max": round(svals[-1], 2),
        }

    return {
        "wall_ms": _stats("wall_ms"),
        "load_ms": _stats("load_ms"),
        "prompt_eval_ms": _stats("prompt_eval_ms"),
        "prompt_tps": _stats("prompt_tps"),
        "eval_ms": _stats("eval_ms"),
        "eval_tps": _stats("eval_tps"),
        "eval_tokens": _stats("eval_tokens"),
    }


def _summarize_stage_metrics(
    scenarios: Sequence[UxScenario],
    scored_rows: Sequence[Dict[str, Any]],
    oracle_verdicts: Dict[str, Dict[str, Any]],
    req_prefix: str,
) -> Dict[str, Any]:
    n = len(scenarios)
    valid_cnt = sum(1 for r in scored_rows if r["effective_valid"])
    repaired_cnt = sum(
        1 for r in scored_rows if any(e.startswith("repaired_by_grammar_guard:") for e in r["rough_edges"])
    )
    ux_scores = [r["composite_ux_score"] for r in scored_rows]

    # Per-persona breakdown
    by_persona: Dict[str, Dict[str, Any]] = {}
    for pkey in PERSONA_LABELS:
        p_rows = [r for sc, r in zip(scenarios, scored_rows) if sc.persona == pkey]
        p_scores = [r["composite_ux_score"] for r in p_rows]
        dim_avgs = {
            dk: round(statistics.mean(r["dimensions"][dk] for r in p_rows), 1)
            for dk in UX_RUBRIC_WEIGHTS
        }
        by_persona[pkey] = {
            "label": PERSONA_LABELS[pkey],
            "count": len(p_rows),
            "mean_ux_score": round(statistics.mean(p_scores), 2) if p_scores else 0.0,
            "conformance_pct": round(100.0 * sum(1 for r in p_rows if r["effective_valid"]) / max(1, len(p_rows)), 1),
            "dimension_averages": dim_avgs,
            "failure_count": sum(1 for r in p_rows if r["failures"]),
        }

    # Overall dimension averages
    overall_dims = {
        dk: round(statistics.mean(r["dimensions"][dk] for r in scored_rows), 1)
        for dk in UX_RUBRIC_WEIGHTS
    }

    # Live Rust 5-viewport UI Oracle summary for this stage
    stage_verdicts = [
        v for k, v in oracle_verdicts.items() if k.startswith(req_prefix)
    ]
    ui_expected = sum(1 for sc in scenarios if sc.require_ui_oracle)
    o_checked = len(stage_verdicts)
    o_passed = sum(
        1
        for v in stage_verdicts
        if v.get("ok") is True
        and v.get("stage1_schema_ok") is True
        and v.get("stage2_wcag_ok") is True
        and v.get("stage3_geometry_ok") is True
        and int(v.get("viewports_passed") or 0) == int(v.get("viewports_total") or 5)
    )
    o_chip1_ok = sum(1 for v in stage_verdicts if v.get("chip1_live_exec_ok") is True)
    contrast_vals = [
        float(v["min_contrast_ratio"])
        for v in stage_verdicts
        if v.get("min_contrast_ratio") is not None
    ]
    chip_counts = [len(v.get("next_step_chips") or []) for v in stage_verdicts if v.get("ok") is True]

    return {
        "scenarios_total": n,
        "grammar_conformant_count": valid_cnt,
        "grammar_conformant_pct": round(100.0 * valid_cnt / max(1, n), 2),
        "repaired_count": repaired_cnt,
        "mean_ux_score": round(statistics.mean(ux_scores), 2) if ux_scores else 0.0,
        "median_ux_score": round(statistics.median(ux_scores), 2) if ux_scores else 0.0,
        "min_ux_score": round(min(ux_scores), 2) if ux_scores else 0.0,
        "max_ux_score": round(max(ux_scores), 2) if ux_scores else 0.0,
        "dimension_averages": overall_dims,
        "by_persona": by_persona,
        "rust_ui_oracle": {
            "ui_scenarios_expected": ui_expected,
            "checked": o_checked,
            "passed": o_passed,
            "failed": o_checked - o_passed,
            "pass_rate_of_checked_pct": round(100.0 * o_passed / o_checked, 2) if o_checked else 0.0,
            "pass_rate_of_expected_ui_pct": round(100.0 * o_passed / ui_expected, 2) if ui_expected else 0.0,
            "chip1_live_exec_passed": o_chip1_ok,
            "min_contrast_ratio_floor": round(min(contrast_vals), 3) if contrast_vals else None,
            "min_next_step_chips": min(chip_counts) if chip_counts else 0,
        },
    }


def run_validation_suite(
    *,
    mode: str,  # "live_cpu" | "mock_outputs" | "mock_builtin"
    gguf_path: Path = DEFAULT_GGUF_PATH,
    llama_bin: Path = DEFAULT_LLAMA_BIN,
    rust_oracle_bin: Optional[Path] = DEFAULT_RUST_ORACLE_BIN,
    mock_outputs_path: Optional[Path] = None,
    allow_mock_oracle: bool = False,
    threads: int = 2,
    max_tokens: int = 256,
    run_gbnf_pass: bool = True,
    scenarios: Sequence[UxScenario] = SCENARIOS_30,
) -> Dict[str, Any]:
    """Execute the full 30-scenario end-to-end Model-to-UI Conformance & UX validation suite."""
    t_suite_start = time.perf_counter()
    gguf_audit: Optional[Dict[str, Any]] = None
    adapter_applied = False

    raw_outputs: Dict[str, str] = {}
    gbnf_outputs: Dict[str, str] = {}
    raw_perf_rows: List[Dict[str, Optional[float]]] = []
    gbnf_perf_rows: List[Dict[str, Optional[float]]] = []
    inference_errors: List[str] = []

    if mode == "live_cpu":
        if not gguf_path.is_file():
            raise FileNotFoundError(f"GGUF model not found: {gguf_path}")
        if not llama_bin.is_file():
            raise FileNotFoundError(f"llama-completion binary not found: {llama_bin}")
        gguf_audit = inspect_gguf_header(gguf_path)

        with tempfile.TemporaryDirectory(prefix="sw_ux_val_") as tmp_str:
            tmp_dir = Path(tmp_str)
            effective_gguf, adapter_applied = prepare_llamacpp_compat_gguf(
                gguf_path, tmp_dir, gguf_audit
            )
            gguf_audit["runtime_compat_adapter_applied"] = adapter_applied

            gbnf_active_file = tmp_dir / "fg_v5_active.gbnf"
            gbnf_no_app_file = tmp_dir / "fg_v5_no_app.gbnf"
            gbnf_active_file.write_text(build_functiongemma_v5_strict_gbnf(True), encoding="utf-8")
            gbnf_no_app_file.write_text(build_functiongemma_v5_strict_gbnf(False), encoding="utf-8")

            add_bos = bool(gguf_audit.get("add_bos_token", True))

            for idx, sc in enumerate(scenarios, start=1):
                prompt = format_scenario_wire_prompt(sc)
                # Pass 1: Raw Unconstrained CPU-only inference
                res_raw = run_llama_completion_cpu(
                    llama_bin=llama_bin,
                    gguf_path=effective_gguf,
                    canonical_prompt=prompt,
                    add_bos_in_gguf=add_bos,
                    tmp_dir=tmp_dir,
                    tag=f"raw_{idx:02d}_{sc.scenario_id}",
                    threads=threads,
                    max_tokens=max_tokens,
                    grammar_file=None,
                )
                raw_outputs[sc.scenario_id] = res_raw["raw_output"]
                raw_perf_rows.append(res_raw["perf"])
                if res_raw["returncode"] != 0:
                    inference_errors.append(
                        f"raw/{sc.scenario_id} rc={res_raw['returncode']}: {res_raw['stderr_tail']}"
                    )

                # Pass 2: Runtime GBNF-Constrained CPU-only inference
                if run_gbnf_pass:
                    gfile = gbnf_active_file if sc.active_app is not None else gbnf_no_app_file
                    res_gbnf = run_llama_completion_cpu(
                        llama_bin=llama_bin,
                        gguf_path=effective_gguf,
                        canonical_prompt=prompt,
                        add_bos_in_gguf=add_bos,
                        tmp_dir=tmp_dir,
                        tag=f"gbnf_{idx:02d}_{sc.scenario_id}",
                        threads=threads,
                        max_tokens=max_tokens,
                        grammar_file=gfile,
                    )
                    gbnf_outputs[sc.scenario_id] = res_gbnf["raw_output"]
                    gbnf_perf_rows.append(res_gbnf["perf"])
                    if res_gbnf["returncode"] != 0:
                        inference_errors.append(
                            f"gbnf/{sc.scenario_id} rc={res_gbnf['returncode']}: {res_gbnf['stderr_tail']}"
                        )
    elif mode == "mock_outputs":
        if mock_outputs_path is None or not mock_outputs_path.is_file():
            raise FileNotFoundError(f"Mock outputs JSON not found: {mock_outputs_path}")
        loaded = json.loads(mock_outputs_path.read_text(encoding="utf-8"))
        for sc in scenarios:
            entry = loaded.get(sc.scenario_id, "")
            if isinstance(entry, dict):
                raw_outputs[sc.scenario_id] = str(entry.get("raw", ""))
                if run_gbnf_pass:
                    gbnf_outputs[sc.scenario_id] = str(entry.get("gbnf", entry.get("raw", "")))
            else:
                raw_outputs[sc.scenario_id] = str(entry)
                if run_gbnf_pass:
                    gbnf_outputs[sc.scenario_id] = str(entry)
    elif mode == "mock_builtin":
        builtin = build_builtin_mock_outputs()
        for sc in scenarios:
            entry = builtin.get(sc.scenario_id, {"raw": "", "gbnf": ""})
            raw_outputs[sc.scenario_id] = entry["raw"]
            if run_gbnf_pass:
                gbnf_outputs[sc.scenario_id] = entry["gbnf"]
    else:
        raise ValueError(f"Unknown mode: {mode!r}")

    # Validate all outputs through exact 1-to-1 grammar.rs validator/repairer
    raw_val_reports: Dict[str, Dict[str, Any]] = {}
    gbnf_val_reports: Dict[str, Dict[str, Any]] = {}
    oracle_requests: List[Dict[str, Any]] = []

    for sc in scenarios:
        active = sc.active_app is not None
        r_rep = validate_or_constrain_functiongemma_output(raw_outputs[sc.scenario_id], active)
        raw_val_reports[sc.scenario_id] = r_rep

        # Queue live Rust UI oracle check for raw valid calls
        if r_rep["valid"] and r_rep["calls"]:
            oreq = build_oracle_request_from_calls(f"raw__{sc.scenario_id}", sc, r_rep["calls"])
            if oreq is not None:
                oracle_requests.append(oreq)
        # Queue live Rust UI oracle check for post-hoc repaired calls
        if r_rep.get("repaired_output") and r_rep.get("repaired_calls"):
            oreq = build_oracle_request_from_calls(
                f"repaired__{sc.scenario_id}", sc, r_rep["repaired_calls"]
            )
            if oreq is not None:
                oracle_requests.append(oreq)
        elif r_rep["valid"] and r_rep["calls"]:
            oreq = build_oracle_request_from_calls(f"repaired__{sc.scenario_id}", sc, r_rep["calls"])
            if oreq is not None:
                oracle_requests.append(oreq)

        if run_gbnf_pass:
            g_rep = validate_or_constrain_functiongemma_output(gbnf_outputs[sc.scenario_id], active)
            gbnf_val_reports[sc.scenario_id] = g_rep
            g_calls = (
                g_rep.get("repaired_calls")
                if g_rep.get("repaired_output")
                else (g_rep["calls"] if g_rep["valid"] else [])
            )
            if g_calls:
                oreq = build_oracle_request_from_calls(f"gbnf__{sc.scenario_id}", sc, g_calls)
                if oreq is not None:
                    oracle_requests.append(oreq)

    oracle_verdicts = run_live_rust_ui_oracle_batch(
        oracle_requests,
        rust_oracle_bin=rust_oracle_bin,
        allow_mock_oracle=allow_mock_oracle,
    )

    # Score every scenario across all 3 tiers
    raw_scored: List[Dict[str, Any]] = []
    repaired_scored: List[Dict[str, Any]] = []
    gbnf_scored: List[Dict[str, Any]] = []
    per_scenario_details: List[Dict[str, Any]] = []

    for sc in scenarios:
        prompt = format_scenario_wire_prompt(sc)
        r_rep = raw_val_reports[sc.scenario_id]
        r_ov = oracle_verdicts.get(f"raw__{sc.scenario_id}")
        rep_ov = oracle_verdicts.get(f"repaired__{sc.scenario_id}")

        s_raw = score_scenario_ux(sc, validation_report=r_rep, oracle_verdict=r_ov, use_repaired_calls=False)
        s_rep = score_scenario_ux(sc, validation_report=r_rep, oracle_verdict=rep_ov, use_repaired_calls=True)
        raw_scored.append(s_raw)
        repaired_scored.append(s_rep)

        s_gbnf: Optional[Dict[str, Any]] = None
        g_rep: Optional[Dict[str, Any]] = None
        g_ov: Optional[Dict[str, Any]] = None
        if run_gbnf_pass:
            g_rep = gbnf_val_reports[sc.scenario_id]
            g_ov = oracle_verdicts.get(f"gbnf__{sc.scenario_id}")
            s_gbnf = score_scenario_ux(sc, validation_report=g_rep, oracle_verdict=g_ov, use_repaired_calls=True)
            gbnf_scored.append(s_gbnf)

        detail: Dict[str, Any] = {
            "scenario_id": sc.scenario_id,
            "persona": sc.persona,
            "persona_label": PERSONA_LABELS[sc.persona],
            "title": sc.title,
            "device_group": sc.group_id,
            "active_app": sc.active_app,
            "layout_locked": sc.layout_locked,
            "lang": sc.lang,
            "user_text": sc.user_text,
            "wire_prompt": prompt,
            "raw_output": raw_outputs[sc.scenario_id],
            "raw_validation": {
                "valid": r_rep["valid"],
                "kind": r_rep["kind"],
                "violations": r_rep["violations"],
                "repaired_output": r_rep.get("repaired_output"),
                "repair_notes": r_rep.get("repair_notes", []),
            },
            "raw_ux": s_raw,
            "posthoc_repaired_ux": s_rep,
            "raw_oracle": _compact_oracle_summary(r_ov),
            "posthoc_repaired_oracle": _compact_oracle_summary(rep_ov),
        }
        if run_gbnf_pass and g_rep is not None and s_gbnf is not None:
            detail["gbnf_output"] = gbnf_outputs[sc.scenario_id]
            detail["gbnf_validation"] = {
                "valid": g_rep["valid"],
                "kind": g_rep["kind"],
                "violations": g_rep["violations"],
                "repaired_output": g_rep.get("repaired_output"),
                "repair_notes": g_rep.get("repair_notes", []),
            }
            detail["gbnf_ux"] = s_gbnf
            detail["gbnf_oracle"] = _compact_oracle_summary(g_ov)

        per_scenario_details.append(detail)

    summary_raw = _summarize_stage_metrics(scenarios, raw_scored, oracle_verdicts, "raw__")
    summary_rep = _summarize_stage_metrics(scenarios, repaired_scored, oracle_verdicts, "repaired__")
    summary_gbnf = (
        _summarize_stage_metrics(scenarios, gbnf_scored, oracle_verdicts, "gbnf__")
        if run_gbnf_pass
        else None
    )

    # Collect honest prioritized findings
    honest_findings = _synthesize_honest_findings(
        mode=mode,
        gguf_audit=gguf_audit,
        summary_raw=summary_raw,
        summary_rep=summary_rep,
        summary_gbnf=summary_gbnf,
        per_scenario=per_scenario_details,
        inference_errors=inference_errors,
    )

    oracle_backend = "none"
    if oracle_verdicts:
        oracle_backend = next(iter(oracle_verdicts.values())).get("oracle_backend", "unknown")

    report: Dict[str, Any] = {
        "schema_version": "selfware_model_to_ui_ux_conformance_v1",
        "mode": mode,
        "cpu_only_enforced": True,
        "cpu_flags": ["-dev", "none", "-ngl", "0", "--no-op-offload", "-t", str(threads)],
        "elapsed_s": round(time.perf_counter() - t_suite_start, 2),
        "gguf_path": str(gguf_path) if mode == "live_cpu" else None,
        "gguf_compatibility_audit": gguf_audit,
        "oracle_backend": oracle_backend,
        "rust_oracle_bin": str(rust_oracle_bin) if rust_oracle_bin else None,
        "ux_rubric_weights": UX_RUBRIC_WEIGHTS,
        "inference_errors": inference_errors,
        "cpu_perf_raw": _summarize_perf_series(raw_perf_rows) if raw_perf_rows else None,
        "cpu_perf_gbnf": _summarize_perf_series(gbnf_perf_rows) if gbnf_perf_rows else None,
        "stages": {
            "raw_unconstrained": summary_raw,
            "posthoc_grammar_repaired": summary_rep,
            "runtime_gbnf_constrained": summary_gbnf,
        },
        "grammar_lift": {
            "posthoc_conformance_delta_pct": round(
                summary_rep["grammar_conformant_pct"] - summary_raw["grammar_conformant_pct"], 2
            ),
            "posthoc_ux_score_delta": round(
                summary_rep["mean_ux_score"] - summary_raw["mean_ux_score"], 2
            ),
            "gbnf_conformance_delta_pct": (
                round(summary_gbnf["grammar_conformant_pct"] - summary_raw["grammar_conformant_pct"], 2)
                if summary_gbnf
                else None
            ),
            "gbnf_ux_score_delta": (
                round(summary_gbnf["mean_ux_score"] - summary_raw["mean_ux_score"], 2)
                if summary_gbnf
                else None
            ),
        },
        "honest_findings": honest_findings,
        "scenarios": per_scenario_details,
    }
    return report


def _compact_oracle_summary(ov: Optional[Dict[str, Any]]) -> Optional[Dict[str, Any]]:
    if ov is None:
        return None
    return {
        "ok": ov.get("ok"),
        "archetype_id": ov.get("archetype_id"),
        "stage1_schema_ok": ov.get("stage1_schema_ok"),
        "stage2_wcag_ok": ov.get("stage2_wcag_ok"),
        "stage3_geometry_ok": ov.get("stage3_geometry_ok"),
        "min_contrast_ratio": ov.get("min_contrast_ratio"),
        "viewports_passed": ov.get("viewports_passed"),
        "viewports_total": ov.get("viewports_total"),
        "next_step_chips_count": len(ov.get("next_step_chips") or []),
        "chip1_live_exec_ok": ov.get("chip1_live_exec_ok"),
        "device_features_active": ov.get("device_features_active", []),
        "device_features_degraded": ov.get("device_features_degraded", []),
        "errors": ov.get("errors", []),
    }


def _synthesize_honest_findings(
    *,
    mode: str,
    gguf_audit: Optional[Dict[str, Any]],
    summary_raw: Dict[str, Any],
    summary_rep: Dict[str, Any],
    summary_gbnf: Optional[Dict[str, Any]],
    per_scenario: Sequence[Dict[str, Any]],
    inference_errors: Sequence[str],
) -> List[Dict[str, Any]]:
    """Honest, evidence-backed list of every defect, drift, or rough edge found (`AGENTS.md` Rule 3)."""
    findings: List[Dict[str, Any]] = []

    if gguf_audit and not gguf_audit.get("direct_llamacpp_load_compatible", True):
        findings.append({
            "severity": "HIGH",
            "category": "gguf_export_compatibility",
            "summary": "Unmodified GGUF fails vanilla llama.cpp load due to 262,146 vs 262,144 vocab/embedding mismatch",
            "evidence": gguf_audit.get("compatibility_issue"),
            "recommendation": "Trim trailing unbacked `<image_soft_token>` / `<end_of_image>` entries in GGUF exporter so `tokenizer.ggml.tokens` matches `token_embd.weight` (262,144).",
        })

    # Detect Q4_0 tied-embedding delimiter drift (e.g. ` (".` token #207818 replacing `<escape>`)
    escape_drift_ids = [
        d["scenario_id"]
        for d in per_scenario
        if ': (".' in d["raw_output"] or ": (\"" in d["raw_output"]
    ]
    if escape_drift_ids:
        findings.append({
            "severity": "CRITICAL",
            "category": "quantized_delimiter_drift",
            "summary": f"Raw unconstrained GGUF flipped opening `<escape>` to ` (\".` (token #207818) in {len(escape_drift_ids)}/{len(per_scenario)} scenarios",
            "evidence": f"Affected scenarios (sample): {escape_drift_ids[:8]}",
            "recommendation": "Ship runtime GBNF constrained decoding (`build_functiongemma_v5_strict_gbnf`) as mandatory AND evaluate `embed_qtype=q8_0` (or un-tied / Q6_K embeddings) in v5.0 export to eliminate raw tied-embedding delimiter flips.",
        })

    if inference_errors:
        findings.append({
            "severity": "HIGH",
            "category": "inference_runtime_errors",
            "summary": f"{len(inference_errors)} live inference subprocess error(s)",
            "evidence": list(inference_errors[:5]),
            "recommendation": "Inspect stderr logs for failing prompts.",
        })

    # Active evaluation tier for UX defects (prefer GBNF if present, else post-hoc repaired)
    ux_key = "gbnf_ux" if summary_gbnf is not None else "posthoc_repaired_ux"
    jargon_ids = [
        d["scenario_id"]
        for d in per_scenario
        if any("jargon_leak" in e for e in (d[ux_key]["rough_edges"] + d[ux_key]["failures"]))
    ]
    if jargon_ids:
        findings.append({
            "severity": "MEDIUM",
            "category": "consumer_ux_jargon_leak",
            "summary": f"Internal engineering/benchmark jargon leaked into end-user clarification pills in {len(jargon_ids)} scenario(s)",
            "evidence": f"Scenarios: {jargon_ids}",
            "recommendation": "Rebalance consumer everyday-speech clarification data vs setup/benchmark prompts in v5.0 so consumer pills never surface internal terms like 'GSQ Pack' or 'Silicon Benchmark'.",
        })

    hw_fail_ids = [
        d["scenario_id"]
        for d in per_scenario
        if d[ux_key]["dimensions"]["hardware_honesty"] < 100.0
    ]
    if hw_fail_ids:
        findings.append({
            "severity": "HIGH",
            "category": "hardware_honesty_gap",
            "summary": f"Hardware honesty penalty on {len(hw_fail_ids)} scenario(s)",
            "evidence": [
                {
                    "scenario_id": d["scenario_id"],
                    "score": d[ux_key]["dimensions"]["hardware_honesty"],
                    "issues": [x for x in d[ux_key]["failures"] + d[ux_key]["rough_edges"] if "hardware" in x or "thermal" in x or "dh2" in x],
                }
                for d in per_scenario
                if d["scenario_id"] in hw_fail_ids
            ],
            "recommendation": "Strengthen device-group negative-capability conditioning (`no_nfc`, `no_barometer`, Android vs iOS exclusive features, `therm3` thermal guard) and runtime feature stripping.",
        })

    be5_fail_ids = [
        d["scenario_id"]
        for d in per_scenario
        if d[ux_key]["dimensions"]["non_trapping_recovery_be5"] < 100.0
    ]
    if be5_fail_ids:
        findings.append({
            "severity": "HIGH",
            "category": "non_trapping_recovery_be5_gap",
            "summary": f"Non-trapping / BE5 recovery gap on {len(be5_fail_ids)} scenario(s)",
            "evidence": be5_fail_ids,
            "recommendation": "Ensure `undo`, `ContrastBelowAA` self-heal, `lock=1` refusal, and vague clarification paths always route cleanly.",
        })

    low_ux = [
        {
            "scenario_id": d["scenario_id"],
            "persona": d["persona"],
            "ux_score": d[ux_key]["composite_ux_score"],
            "failures": d[ux_key]["failures"],
            "rough_edges": d[ux_key]["rough_edges"],
        }
        for d in per_scenario
        if d[ux_key]["composite_ux_score"] < 80.0
    ]
    if low_ux:
        findings.append({
            "severity": "MEDIUM",
            "category": "sub_80_ux_scenarios",
            "summary": f"{len(low_ux)}/{len(per_scenario)} scenario(s) scored below 80/100 on the 6-dimension UX rubric (evaluated on {ux_key})",
            "evidence": low_ux,
            "recommendation": "Prioritize these exact failure modes in v5.0 RSI training and runtime prompt/grammar hardening.",
        })

    if not findings and mode == "live_cpu":
        findings.append({
            "severity": "INFO",
            "category": "all_checks_clean",
            "summary": "Zero critical defects detected across all 30 scenarios.",
            "evidence": None,
            "recommendation": "Continue monitoring on new OOD user utterances.",
        })
    return findings


# ---------------------------------------------------------------------------
# Report Renderers (Markdown & JSON)
# ---------------------------------------------------------------------------


def render_markdown_report(report: Dict[str, Any]) -> str:
    """Render a clear, brutally honest GitHub-flavored Markdown validation report."""
    lines: List[str] = []
    lines.append("# End-to-End Model-to-UI Conformance & End-User UX Validation Report")
    lines.append("")
    lines.append(f"- **Execution Mode:** `{report['mode']}` (CPU-only flags enforced: `{' '.join(report['cpu_flags'])}`)")
    lines.append(f"- **Model Artifact:** `{report.get('gguf_path') or 'mock'}`")
    if report.get("gguf_compatibility_audit"):
        ga = report["gguf_compatibility_audit"]
        lines.append(
            f"- **Model Size / Architecture:** `{ga['size_mib']} MiB` (`{ga['architecture']}`, "
            f"tokenizer=`{ga['tokenizer_model']}`, vocab_tokens=`{ga['vocab_tokens_len']}`, "
            f"embed_rows=`{ga['embed_vocab_rows']}`, direct_llamacpp_load_compatible=`{ga['direct_llamacpp_load_compatible']}`)"
        )
    lines.append(f"- **UI Validation Oracle Backend:** `{report['oracle_backend']}` (`{report.get('rust_oracle_bin')}`)")
    lines.append(f"- **Total Wall Time:** `{report['elapsed_s']} s`")
    lines.append("")

    # Section 1: Headline Before/After Conformance & UX Lift
    lines.append("## 1. Headline End-to-End Metrics (Raw vs Post-Hoc Grammar Repair vs Runtime GBNF)")
    lines.append("")
    s_raw = report["stages"]["raw_unconstrained"]
    s_rep = report["stages"]["posthoc_grammar_repaired"]
    s_gbnf = report["stages"].get("runtime_gbnf_constrained")

    lines.append("| Pipeline Stage | Grammar Conformant | Mean UX Score (0-100) | Live Rust 5-VP UI Oracle Pass (checked) | Live Rust UI Pass (of UI-expected) | Min Contrast Floor | Min 1-Click Chips | Chip-1 Live Exec |")
    lines.append("|---|---:|---:|---:|---:|---:|---:|---:|")

    def _stage_row(name: str, st: Dict[str, Any]) -> str:
        uo = st["rust_ui_oracle"]
        cr = f"{uo['min_contrast_ratio_floor']}:1" if uo["min_contrast_ratio_floor"] is not None else "n/a"
        return (
            f"| **{name}** "
            f"| {st['grammar_conformant_count']}/{st['scenarios_total']} ({st['grammar_conformant_pct']}%) "
            f"| **{st['mean_ux_score']}** (med {st['median_ux_score']}) "
            f"| {uo['passed']}/{uo['checked']} ({uo['pass_rate_of_checked_pct']}%) "
            f"| {uo['passed']}/{uo['ui_scenarios_expected']} ({uo['pass_rate_of_expected_ui_pct']}%) "
            f"| {cr} "
            f"| {uo['min_next_step_chips']} "
            f"| {uo['chip1_live_exec_passed']}/{uo['passed']} |"
        )

    lines.append(_stage_row("A. Raw Unconstrained GGUF", s_raw))
    lines.append(_stage_row("B. Raw + Post-Hoc `grammar.rs` Repair", s_rep))
    if s_gbnf is not None:
        lines.append(_stage_row("C. Runtime GBNF + `grammar.rs` Guard", s_gbnf))
    lines.append("")

    lift = report["grammar_lift"]
    lines.append(
        f"- **Post-Hoc `grammar.rs` Repair Lift vs Raw:** "
        f"`{lift['posthoc_conformance_delta_pct']:+.2f}%` grammar conformance, "
        f"`{lift['posthoc_ux_score_delta']:+.2f}` UX score points."
    )
    if lift.get("gbnf_conformance_delta_pct") is not None:
        lines.append(
            f"- **Runtime GBNF (`build_functiongemma_v5_strict_gbnf`) Lift vs Raw:** "
            f"`{lift['gbnf_conformance_delta_pct']:+.2f}%` grammar conformance, "
            f"`{lift['gbnf_ux_score_delta']:+.2f}` UX score points."
        )
    lines.append("")

    # Section 2: Live CPU-Only Performance Telemetry
    if report.get("cpu_perf_raw"):
        lines.append("## 2. Live CPU-Only Inference Latency & Throughput (`-dev none -ngl 0 --no-op-offload -t 2`)")
        lines.append("")
        lines.append("| Pass | Metric | Mean | Median | P95 | Min | Max |")
        lines.append("|---|---|---:|---:|---:|---:|---:|")
        for label, perf_blob in (
            ("Raw Unconstrained", report["cpu_perf_raw"]),
            ("Runtime GBNF-Constrained", report.get("cpu_perf_gbnf")),
        ):
            if not perf_blob:
                continue
            for mkey, mlabel in (
                ("wall_ms", "End-to-End Wall (ms)"),
                ("load_ms", "Model Load (ms)"),
                ("prompt_eval_ms", "Prompt Prefill (ms)"),
                ("prompt_tps", "Prompt Prefill (tok/s)"),
                ("eval_ms", "Decode Time (ms)"),
                ("eval_tps", "Decode Throughput (tok/s)"),
                ("eval_tokens", "Generated Tokens"),
            ):
                st = perf_blob[mkey]
                lines.append(
                    f"| {label} | {mlabel} | {st['mean']} | {st['median']} | {st['p95']} | {st['min']} | {st['max']} |"
                )
        lines.append("")

    # Section 3: UX Rubric Breakdown by Persona
    primary_stage = s_gbnf if s_gbnf is not None else s_rep
    primary_stage_name = "Runtime GBNF + `grammar.rs` Guard" if s_gbnf is not None else "Post-Hoc `grammar.rs` Repaired"
    lines.append(f"## 3. 6-Dimension End-User UX Rubric by Persona ({primary_stage_name})")
    lines.append("")
    lines.append(
        "| Persona | Scenarios | Conformant | Mean UX | Intent (25%) | Grammar (15%) | Visual/5-VP (20%) | Next-Step (15%) | HW Honesty (15%) | Recovery BE5 (10%) |"
    )
    lines.append("|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|")
    for pkey, pinfo in primary_stage["by_persona"].items():
        da = pinfo["dimension_averages"]
        lines.append(
            f"| {pinfo['label']} | {pinfo['count']} | {pinfo['conformance_pct']}% | **{pinfo['mean_ux_score']}** "
            f"| {da['intent_fulfillment']} | {da['schema_grammar_conformance']} | {da['visual_wcag_5viewport_geometry']} "
            f"| {da['next_step_guidance_quality']} | {da['hardware_honesty']} | {da['non_trapping_recovery_be5']} |"
        )
    oa = primary_stage["dimension_averages"]
    lines.append(
        f"| **ALL 6 PERSONAS OVERALL** | **{primary_stage['scenarios_total']}** | **{primary_stage['grammar_conformant_pct']}%** "
        f"| **{primary_stage['mean_ux_score']}** | **{oa['intent_fulfillment']}** | **{oa['schema_grammar_conformance']}** "
        f"| **{oa['visual_wcag_5viewport_geometry']}** | **{oa['next_step_guidance_quality']}** "
        f"| **{oa['hardware_honesty']}** | **{oa['non_trapping_recovery_be5']}** |"
    )
    lines.append("")

    # Section 4: Honest Findings & Rough Edges (AGENTS.md Rule 3)
    lines.append("## 4. Honest Findings, Failures & Rough Edges (`AGENTS.md` Rule 3)")
    lines.append("")
    for idx, f in enumerate(report["honest_findings"], start=1):
        lines.append(f"### {idx}. [{f['severity']}] `{f['category']}` — {f['summary']}")
        if f.get("evidence"):
            ev = f["evidence"]
            if isinstance(ev, str):
                lines.append(f"- **Evidence:** {ev}")
            else:
                lines.append(f"- **Evidence:** `{json.dumps(ev, ensure_ascii=False)[:600]}`")
        lines.append(f"- **Actionable Fix:** {f['recommendation']}")
        lines.append("")

    # Section 5: Complete 30-Scenario Trace Table
    lines.append("## 5. Complete 30-Scenario End-to-End Results Matrix")
    lines.append("")
    lines.append(
        "| ID | Persona | Device Group | Raw Valid | Raw UX | Repaired UX | GBNF UX | Live 5-VP Oracle | Key Outcome / Issues |"
    )
    lines.append("|---|---|---|---:|---:|---:|---:|---|---|")
    for d in report["scenarios"]:
        raw_v = "PASS" if d["raw_validation"]["valid"] else "FAIL"
        g_ux = d["gbnf_ux"]["composite_ux_score"] if "gbnf_ux" in d else "-"
        ov = d.get("gbnf_oracle") or d.get("posthoc_repaired_oracle")
        if ov is None:
            o_str = "N/A (non-UI)"
        elif ov["ok"]:
            o_str = f"PASS {ov['viewports_passed']}/{ov['viewports_total']} ({ov['min_contrast_ratio']}:1, {ov['next_step_chips_count']}c)"
        else:
            o_str = f"FAIL ({(ov['errors'] or ['err'])[0][:36]})"
        active_ux = d.get("gbnf_ux") or d["posthoc_repaired_ux"]
        issues = active_ux["failures"] + active_ux["rough_edges"]
        note = "; ".join(issues)[:95] if issues else f"OK ({','.join(active_ux['predicted_tools']) or active_ux['refusal_code']})"
        note = note.replace("|", "/")
        lines.append(
            f"| `{d['scenario_id']}` | `{d['persona']}` | `{d['device_group']}` | {raw_v} "
            f"| {d['raw_ux']['composite_ux_score']} | {d['posthoc_repaired_ux']['composite_ux_score']} "
            f"| {g_ux} | {o_str} | {note} |"
        )
    lines.append("")
    return "\n".join(lines)


def main(argv: Optional[Sequence[str]] = None) -> int:
    ap = argparse.ArgumentParser(
        description="End-to-End Model-to-UI Conformance & End-User UX Validator (30 Scenarios x 6 Personas)"
    )
    mode_grp = ap.add_mutually_exclusive_group()
    mode_grp.add_argument(
        "--live-cpu",
        action="store_true",
        help="Run live CPU-only llama-completion inference (-dev none -ngl 0 --no-op-offload -t 2).",
    )
    mode_grp.add_argument(
        "--mock-outputs",
        type=Path,
        default=None,
        help="Path to JSON mapping scenario_id -> output string (or {raw, gbnf}) for hermetic CI.",
    )
    mode_grp.add_argument(
        "--mock-builtin",
        action="store_true",
        help="Run using built-in deterministic mock outputs for hermetic smoke tests.",
    )
    ap.add_argument("--gguf", type=Path, default=DEFAULT_GGUF_PATH)
    ap.add_argument("--llama-bin", type=Path, default=DEFAULT_LLAMA_BIN)
    ap.add_argument("--rust-oracle-bin", type=Path, default=DEFAULT_RUST_ORACLE_BIN)
    ap.add_argument(
        "--mock-oracle",
        action="store_true",
        help="Allow deterministic Python mock oracle when Rust selfware_ui_oracle binary is unavailable.",
    )
    ap.add_argument("--threads", type=int, default=2, help="CPU thread count (default 2).")
    ap.add_argument("--max-tokens", type=int, default=256)
    ap.add_argument("--no-gbnf-pass", action="store_true", help="Skip runtime GBNF pass (run raw + post-hoc only).")
    ap.add_argument("--report-md", type=Path, default=None)
    ap.add_argument("--report-json", type=Path, default=None)
    args = ap.parse_args(argv)

    if args.live_cpu:
        mode = "live_cpu"
    elif args.mock_outputs is not None:
        mode = "mock_outputs"
    else:
        mode = "mock_builtin"

    report = run_validation_suite(
        mode=mode,
        gguf_path=args.gguf,
        llama_bin=args.llama_bin,
        rust_oracle_bin=args.rust_oracle_bin,
        mock_outputs_path=args.mock_outputs,
        allow_mock_oracle=args.mock_oracle,
        threads=args.threads,
        max_tokens=args.max_tokens,
        run_gbnf_pass=not args.no_gbnf_pass,
    )

    md_text = render_markdown_report(report)
    if args.report_md is not None:
        args.report_md.parent.mkdir(parents=True, exist_ok=True)
        args.report_md.write_text(md_text, encoding="utf-8")
    if args.report_json is not None:
        args.report_json.parent.mkdir(parents=True, exist_ok=True)
        args.report_json.write_text(json.dumps(report, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")

    s_raw = report["stages"]["raw_unconstrained"]
    s_rep = report["stages"]["posthoc_grammar_repaired"]
    s_gbnf = report["stages"].get("runtime_gbnf_constrained")
    print(
        f"[Model-to-UI UX Validator] mode={mode} elapsed={report['elapsed_s']}s | "
        f"RAW={s_raw['grammar_conformant_pct']}% (UX {s_raw['mean_ux_score']}) -> "
        f"POSTHOC={s_rep['grammar_conformant_pct']}% (UX {s_rep['mean_ux_score']})"
        + (
            f" -> GBNF={s_gbnf['grammar_conformant_pct']}% (UX {s_gbnf['mean_ux_score']})"
            if s_gbnf is not None
            else ""
        )
    )
    if s_gbnf is not None:
        uo = s_gbnf["rust_ui_oracle"]
        print(
            f"[Live Rust 5-VP UI Oracle (GBNF)] {uo['passed']}/{uo['checked']} passed "
            f"({uo['pass_rate_of_checked_pct']}%), min_contrast={uo['min_contrast_ratio_floor']}, "
            f"min_chips={uo['min_next_step_chips']}, chip1_live_exec={uo['chip1_live_exec_passed']}/{uo['passed']}"
        )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
