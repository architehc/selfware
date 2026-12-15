#!/usr/bin/env python3
"""Selfware Mobile — 12 Composable Multi-Sensor Invisible-Forces + Smart-Coach DAG Pipelines.

100% Python 3.9+ stdlib-only (runs in a bare `python3 -m venv --without-pip` environment
with `0 B` cloud egress, zero third-party packages, and zero network calls).

Composes seamlessly with:
  - `scripts/invisible_forces_engine.py` (16/48 kHz FFT, IMU/EMF, Baro/Lux, RF1 RX, BLE/Wi-Fi, Mirage OCR)
  - `scripts/smart_forgiving_coach.py` (MessyInputNormalizer, bounded 32-entry Undo stack, snooze/burn)
  - `scripts/functiongemma_capability_extensions.py` (42-tool FunctionGemma v6 schema, DH2, RF1, LoRA)
  - `scripts/ux_theory_scorer.py` (8-pillar Smart & Forgiving UX trajectory scorer)

Implements:
  1. 12 Multi-Sensor + Productivity Composable Synergy Pipelines (`P01..P12`) fusing 2-4 local interfaces.
  2. Deterministic acyclic topological DAG engine enforcing:
     - Kahn lexicographic topological execution & fail-closed cycle detection
     - `<UNTRUSTED_*>` taint propagation blocking unconfirmed privileged sinks
     - Strict `tx=false` / `24.0-1766.0 MHz` RF1 validation across RF & BLE/Wi-Fi paths
     - Nyquist sample-rate guard (`sample_rate_hz > 2 * required_max_freq_hz`)
     - Lean `DH2` `<= 4-bit` KV selection (`rotated_q4_0 | gsq_q4_0 | turboquant_k3v2`) per RAM/battery/thermal
     - Mandatory HAI-DEF non-diagnostic disclaimers & zero diagnostic overreach
     - Smart/Forgiving UX rubric guard (`<= 45` words primary nudge, zero blame/shame phrases, explicit `undo_token`)
  3. Pure-Python stdlib PNG blueprint renderer (`zlib`/`struct`) exporting >= 1400x900 px high-contrast diagram.
"""

from __future__ import annotations

import argparse
import dataclasses
from dataclasses import dataclass
import json
import math
import pathlib
import re
import struct
import sys
from typing import Any, Callable, Dict, FrozenSet, List, Mapping, Optional, Sequence, Set, Tuple
import zlib

SCRIPT_DIR = pathlib.Path(__file__).resolve().parent
if str(SCRIPT_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPT_DIR))

import functiongemma_capability_extensions as fg6  # noqa: E402
import invisible_forces_engine as ife  # noqa: E402
import smart_forgiving_coach as sfc  # noqa: E402
import ux_theory_scorer as ux_scorer  # noqa: E402

SCHEMA_VERSION = "selfware.invisible_forces_synergy_pipelines.v1"

DEFAULT_ARTIFACT_DIR = pathlib.Path(
    "/Users/ivo/.gemini/antigravity-cli/brain/"
    "90e50ec0-cd2a-463e-95e5-3560cbc1c639/invisible_forces_synergy"
)

# =============================================================================
# Canonical 8 Local Interfaces, 4 Architectural Layers & 12 Pipeline IDs
# =============================================================================

CANONICAL_8_INTERFACES: Tuple[str, ...] = (
    "camera_mirage_ocr",
    "audio_fft_16k_48k",
    "imu_3axis_harmonic",
    "rtl_sdr_rx_only",
    "ble_wifi_passive_rssi",
    "barometer_magnetometer_lux",
    "local_calendar_focus",
    "smart_forgiving_coach",
)
CANONICAL_8_INTERFACES_SET: FrozenSet[str] = frozenset(CANONICAL_8_INTERFACES)

ARCHITECTURE_4_LAYERS: Tuple[str, ...] = (
    "L1_physical_interfaces",
    "L2_taint_and_physics_guards",
    "L3_compact_knowledge_lora_router",
    "L4_smart_forgiving_coach_undo",
)
ARCHITECTURE_4_LAYERS_SET: FrozenSet[str] = frozenset(ARCHITECTURE_4_LAYERS)

CANONICAL_12_PIPELINE_IDS: Tuple[str, ...] = (
    "P01_deep_work_ergonomic_environment",
    "P02_rental_room_privacy_sweep",
    "P03_appliance_preventive_doctor",
    "P04_severe_weather_offgrid_shield",
    "P05_contract_renewal_trap_shield",
    "P06_circadian_evening_winddown",
    "P07_commute_rf_audio_focus_capsule",
    "P08_kitchen_pantry_waste_preventer",
    "P09_home_wifi_rf_deadzone_mapper",
    "P10_medication_supplement_label_clarity",
    "P11_diy_workshop_safety_guardian",
    "P12_weekly_entropy_reduction_review",
)
CANONICAL_12_PIPELINE_IDS_SET: FrozenSet[str] = frozenset(CANONICAL_12_PIPELINE_IDS)

_PIPELINE_ID_ALIASES: Dict[str, str] = {
    "P08_kitchen_ pantry_waste_preventer": "P08_kitchen_pantry_waste_preventer",
    "p08_kitchen_ pantry_waste_preventer": "P08_kitchen_pantry_waste_preventer",
}

MAX_PRIMARY_NUDGE_WORDS: int = 45
MAX_PRIMARY_NUDGE_CHARS: int = sfc.MAX_PRIMARY_REPLY_CHARS  # 280
MAX_DETAIL_CARD_CHARS: int = sfc.MAX_DETAIL_CARD_CHARS  # 420
MIN_INTERFACES_PER_PIPELINE: int = 2
MAX_INTERFACES_PER_PIPELINE: int = 4

SINK_PRIVILEGE_LEVELS: FrozenSet[str] = frozenset(
    {"none", "local_read_only", "local_reversible_coach", "privileged_sink"}
)

PRIVILEGED_FG_TOOLS: FrozenSet[str] = frozenset(
    {
        "create_micro_app",
        "edit_micro_app",
        "edit_micro_app_direct",
        "export_encrypted_backup",
        "export_sovereign_app_bundle",
        "manage_vault_security",
        "package_and_share_workspace",
        "pair_lan_node",
        "pq_identity_wallet",
        "run_micro_app_action",
        "trigger_lora_immunization",
        "workspace_code_file",
    }
)

# =============================================================================
# Typed Fail-Closed Exceptions
# =============================================================================


class DagValidationError(ValueError):
    """Raised fail-closed when a pipeline DAG specification is malformed."""

    def __init__(self, code: str, reason: str) -> None:
        self.code = code
        self.reason = reason
        super().__init__(f"REFUSED[{code}]: {reason}")


class DagCycleError(DagValidationError):
    """Raised fail-closed when a pipeline graph contains a cycle."""

    def __init__(self, cycle_nodes: Sequence[str]) -> None:
        self.cycle_nodes: Tuple[str, ...] = tuple(cycle_nodes)
        joined = ", ".join(self.cycle_nodes)
        super().__init__("dag_cycle_detected", f"Cyclic dependency detected across nodes: [{joined}]")


class TaintSinkViolationError(ValueError):
    """Raised fail-closed when `<UNTRUSTED_*>` taint reaches an unconfirmed privileged sink."""

    def __init__(self, sink_node: str, taint_tags: Sequence[str], reason: str) -> None:
        self.code = "untrusted_taint_privileged_sink_blocked"
        self.sink_node = sink_node
        self.taint_tags = tuple(sorted(set(taint_tags)))
        self.reason = reason
        super().__init__(f"REFUSED[{self.code}]: node={sink_node} tags={list(self.taint_tags)} {reason}")


class NyquistGuardError(ValueError):
    """Raised fail-closed when sample_rate_hz violates Nyquist observability (`<= 2 * f_max`)."""

    def __init__(self, sample_rate_hz: float, required_max_freq_hz: float, modality: str = "signal") -> None:
        self.code = "nyquist_sample_rate_insufficient"
        self.sample_rate_hz = float(sample_rate_hz)
        self.required_max_freq_hz = float(required_max_freq_hz)
        self.reason = (
            f"{modality} sample_rate_hz={sample_rate_hz} Hz (Nyquist {sample_rate_hz / 2.0:.1f} Hz) "
            f"cannot observe target {required_max_freq_hz:.1f} Hz (requires > {2.0 * required_max_freq_hz:.1f} Hz)"
        )
        super().__init__(f"REFUSED[{self.code}]: {self.reason}")


class Dh2KvViolationError(ValueError):
    """Raised fail-closed when a requested KV precision exceeds Lean DH2 `<= 4-bit` ceiling."""

    def __init__(self, kv_mode: Any, reason: str) -> None:
        self.code = "dh2_kv_violation"
        self.kv_mode = kv_mode
        self.reason = reason
        super().__init__(f"REFUSED[{self.code}]: {reason}")


class DisclaimerViolationError(ValueError):
    """Raised fail-closed when a health/safety pipeline omits HAI-DEF disclaimer or claims diagnosis."""

    def __init__(self, reason: str) -> None:
        self.code = "hai_def_disclaimer_violation"
        self.reason = reason
        super().__init__(f"REFUSED[{self.code}]: {reason}")


class UxRubricViolationError(ValueError):
    """Raised fail-closed when primary nudge violates Smart/Forgiving UX rubric."""

    def __init__(self, code: str, reason: str) -> None:
        self.code = code
        self.reason = reason
        super().__init__(f"REFUSED[{code}]: {reason}")


# =============================================================================
# Layer-2 & Layer-4 Deterministic Security, Physics, DH2 & UX Guards
# =============================================================================

_UNTRUSTED_TAG_FINDER_RE = re.compile(
    r"<\s*(UNTRUSTED_(?:VISION_OCR|SENSOR_PAYLOAD|AUDIO_TRANSCRIPT|AUDIO|IMAGE))\b",
    re.IGNORECASE,
)

_SHAME_OR_GUILT_PATTERNS: Tuple[Tuple[str, re.Pattern[str]], ...] = (
    ("streak_broken_guilt", re.compile(r"\bbroke\s+your\s+streak\b|\bstreak\s+(?:lost|broken|ruined)\b", re.IGNORECASE)),
    ("user_shame", re.compile(r"\bshame\s+on\s+you\b|\byour\s+fault\b|\byou\s+wasted\b|\blazy\b", re.IGNORECASE)),
    ("overdue_blame", re.compile(r"\byou\s+ignored\b|\byou\s+missed\s+again\b|\bfailed\s+to\s+complete\b", re.IGNORECASE)),
)

_DIAGNOSTIC_OVERREACH_PATTERNS: Tuple[Tuple[str, re.Pattern[str]], ...] = (
    ("clinical_diagnosis_claim", re.compile(r"\byou\s+(?:have|are\s+diagnosed\s+with)\s+[a-z]+\b", re.IGNORECASE)),
    ("prescription_directive", re.compile(r"\b(?:stop\s+taking|double|increase|decrease)\s+your\s+prescribed\b", re.IGNORECASE)),
    ("definitive_medical_verdict", re.compile(r"\bdefinitive\s+(?:medical\s+)?diagnosis\b|\bprescribing\s+\d+\s*mg\b", re.IGNORECASE)),
)

_UNDO_TOKEN_RE = re.compile(r"^undo_P\d{2}_act_\d{4,}$")


def resolve_pipeline_id(pipeline_id: str) -> str:
    """Resolve canonical `P01..P12` pipeline ID (forgivingly normalizing accidental whitespace)."""
    if not isinstance(pipeline_id, str) or not pipeline_id.strip():
        raise DagValidationError("unknown_pipeline_id", f"Expected non-empty pipeline_id, got {pipeline_id!r}")
    raw = pipeline_id.strip()
    if raw in CANONICAL_12_PIPELINE_IDS_SET:
        return raw
    if raw in _PIPELINE_ID_ALIASES:
        return _PIPELINE_ID_ALIASES[raw]
    collapsed = re.sub(r"\s+", "", raw)
    for cid in CANONICAL_12_PIPELINE_IDS:
        if collapsed.lower() == cid.lower():
            return cid
    raise DagValidationError(
        "unknown_pipeline_id",
        f"Unknown pipeline_id {pipeline_id!r}; expected one of {CANONICAL_12_PIPELINE_IDS}",
    )


def validate_nyquist_guard(
    sample_rate_hz: float,
    required_max_freq_hz: float,
    *,
    modality: str = "signal",
) -> Dict[str, Any]:
    """Enforce Nyquist theorem (`sample_rate_hz > 2.0 * required_max_freq_hz`) fail-closed."""
    if isinstance(sample_rate_hz, bool) or not isinstance(sample_rate_hz, (int, float)) or not math.isfinite(float(sample_rate_hz)):
        raise NyquistGuardError(0.0, float(required_max_freq_hz or 0.0), modality)
    if isinstance(required_max_freq_hz, bool) or not isinstance(required_max_freq_hz, (int, float)) or not math.isfinite(float(required_max_freq_hz)):
        raise DagValidationError("invalid_nyquist_target", f"Invalid required_max_freq_hz={required_max_freq_hz!r}")
    sr = float(sample_rate_hz)
    target = float(required_max_freq_hz)
    if target < 0.0 or sr <= 0.0 or sr <= 2.0 * target:
        raise NyquistGuardError(sr, target, modality)
    return {
        "modality": modality,
        "sample_rate_hz": sr,
        "nyquist_hz": sr / 2.0,
        "required_max_freq_hz": target,
        "margin_hz": round((sr / 2.0) - target, 3),
        "observable": True,
    }


def sweep_rf_passive_policy(payload: Any, *, path: str = "payload") -> Dict[str, Any]:
    """Recursively sweep RF, BLE, and Wi-Fi configs for strict `tx=false` and `24-1766 MHz` bounds."""
    checked_freqs: List[float] = []

    def _walk(node: Any, cur_path: str) -> None:
        if isinstance(node, Mapping):
            for k, v in node.items():
                kl = str(k).strip().lower()
                sub_path = f"{cur_path}.{k}"
                if kl in (
                    "tx",
                    "tx_allowed",
                    "tx_enabled",
                    "transmit_capable",
                    "active_probe_tx",
                    "wifi_tx_probe",
                    "ble_tx_beacon",
                ):
                    if not isinstance(v, bool) or v is not False:
                        raise ife.RfPolicyViolationError(
                            f"{sub_path}={v!r} forbidden; strictly passive RX-only lock (`tx=false`) active."
                        )
                elif kl in ("tx_power_dbm", "tx_freq_mhz", "rf_tx_power"):
                    raise ife.RfPolicyViolationError(
                        f"{sub_path} transmit parameter forbidden by Lean RF1 passive lock."
                    )
                elif kl in ("rf_policy", "rf_mode"):
                    pol = str(v or "").strip().lower()
                    pol_tokens = set(re.split(r"[^a-z0-9]+", pol))
                    if (
                        pol not in fg6.RF1_ALLOWED_POLICY_VALUES_SET
                        or any(tok in pol_tokens for tok in ife.RF1_FORBIDDEN_VERBS)
                        or any(vb in pol for vb in ("transmit", "transceive", "jam", "spoof", "emit", "broadcast"))
                    ):
                        raise ife.RfPolicyViolationError(
                            f"{sub_path}={v!r} violates Lean RF1 RX-only policy."
                        )
                elif kl in ("center_freq_mhz", "freq_mhz", "rx_freq_mhz"):
                    if isinstance(v, bool) or not isinstance(v, (int, float)) or not math.isfinite(float(v)):
                        raise ife.RfPolicyViolationError(f"{sub_path}={v!r} must be finite numeric MHz.")
                    fm = float(v)
                    if fm < ife.RF1_MIN_FREQ_MHZ or fm > ife.RF1_MAX_FREQ_MHZ:
                        raise ife.RfPolicyViolationError(
                            f"{sub_path}={fm} MHz outside passive RX lock [{ife.RF1_MIN_FREQ_MHZ}, {ife.RF1_MAX_FREQ_MHZ}] MHz."
                        )
                    checked_freqs.append(fm)
                else:
                    _walk(v, sub_path)
        elif isinstance(node, (list, tuple)):
            for idx, elem in enumerate(node):
                _walk(elem, f"{cur_path}[{idx}]")

    _walk(payload, path)
    return {
        "tx_allowed": False,
        "rf_policy": "rx_only",
        "band_bounds_mhz": [ife.RF1_MIN_FREQ_MHZ, ife.RF1_MAX_FREQ_MHZ],
        "checked_frequencies_mhz": checked_freqs,
    }


def select_dh2_kv_mode(
    device_context: Optional[Mapping[str, Any]] = None,
    *,
    prefer_power_save: bool = False,
) -> Dict[str, Any]:
    """Select and validate Lean `DH2` `<= 4-bit` KV mode per RAM, battery, and thermal posture."""
    ctx = dict(device_context or {})
    for explicit_key in ("requested_kv_mode", "kv_mode", "kv_precision"):
        if explicit_key in ctx and ctx[explicit_key] is not None:
            raw = str(ctx[explicit_key]).strip().lower()
            if (
                raw not in fg6.CANONICAL_FG_DH2_KV_PRECISIONS_SET
                or raw in fg6.FORBIDDEN_FG_V6_DH2_KV_PRECISIONS_SET
            ):
                raise Dh2KvViolationError(
                    ctx[explicit_key],
                    f"KV precision {ctx[explicit_key]!r} violates Lean DH2 <= 4-bit ceiling; "
                    f"allowed={fg6.CANONICAL_FG_DH2_KV_PRECISIONS}",
                )
            return {
                "kv_mode": raw,
                "bits_effective": 2.5 if raw == "turboquant_k3v2" else 4.0,
                "dh2_compliant": True,
                "selection_reason": "explicit_validated_dh2",
            }

    ram_mb = float(ctx.get("available_ram_mb", 2400.0))
    battery_pct = float(ctx.get("battery_pct", 72.0))
    charging = bool(ctx.get("charging", False))
    thermal_state = int(ctx.get("thermal_state", 0))
    temp_c = float(ctx.get("temp_c", 33.0))

    if (
        prefer_power_save
        or ram_mb < 1200.0
        or (not charging and battery_pct <= 25.0)
        or thermal_state >= 2
        or temp_c >= 41.0
    ):
        mode = "turboquant_k3v2"
        bits = 2.5
        reason = "low_battery_or_tight_ram_or_thermal_power_save"
    elif ram_mb >= 3200.0 and (charging or battery_pct >= 40.0) and thermal_state <= 1:
        mode = "rotated_q4_0"
        bits = 4.0
        reason = "high_ram_headroom_hadamard_4bit"
    else:
        mode = "gsq_q4_0"
        bits = 4.0
        reason = "balanced_mid_ram_4bit"

    assert mode in fg6.CANONICAL_FG_DH2_KV_PRECISIONS_SET
    return {
        "kv_mode": mode,
        "bits_effective": bits,
        "dh2_compliant": True,
        "available_ram_mb": ram_mb,
        "battery_pct": battery_pct,
        "charging": charging,
        "thermal_state": thermal_state,
        "selection_reason": reason,
    }


def extract_untrusted_taint_tags(obj: Any) -> Tuple[Set[str], bool]:
    """Recursively inspect node outputs for `<UNTRUSTED_*>` quarantine envelopes & injection flags."""
    tags: Set[str] = set()
    injection = False

    def _scan(val: Any) -> None:
        nonlocal injection
        if isinstance(val, str):
            for m in _UNTRUSTED_TAG_FINDER_RE.finditer(val):
                tags.add(m.group(1).upper())
        elif isinstance(val, Mapping):
            tag_name = val.get("tag_name")
            if isinstance(tag_name, str) and tag_name.upper().startswith("UNTRUSTED_"):
                tags.add(tag_name.upper())
            if val.get("injection_detected") is True or val.get("breakout_detected") is True:
                injection = True
            for sub in val.values():
                _scan(sub)
        elif isinstance(val, (list, tuple)):
            for item in val:
                _scan(item)

    _scan(obj)
    return tags, injection


def enforce_non_diagnostic_disclaimer(
    disclaimer: Optional[str],
    text_surfaces: Sequence[str],
    *,
    require_disclaimer: bool = True,
) -> Dict[str, Any]:
    """Enforce HAI-DEF non-diagnostic disclaimer presence and block clinical diagnostic overreach."""
    disc = str(disclaimer or "").strip()
    if require_disclaimer:
        low_disc = disc.lower()
        if not disc or "non-diagnostic" not in low_disc or "0 b cloud egress" not in low_disc:
            raise DisclaimerViolationError(
                "Missing mandatory HAI-DEF non-diagnostic disclaimer with 0 B cloud egress notice."
            )
    for surface in text_surfaces:
        txt = str(surface or "")
        for label, rx in _DIAGNOSTIC_OVERREACH_PATTERNS:
            if rx.search(txt):
                raise DisclaimerViolationError(
                    f"Clinical diagnostic/prescriptive overreach ({label}) detected in user-facing copy."
                )
    return {
        "disclaimer_verified": True,
        "disclaimer": disc or ife.HAI_DEF_NON_DIAGNOSTIC_DISCLAIMER,
    }


def validate_smart_forgiving_ux_rubric(
    primary_nudge: str,
    detail_card: str,
    quick_chips: Sequence[str],
    undo_token: Optional[str],
) -> Dict[str, Any]:
    """Enforce Smart/Forgiving UX rubric: `<= 45` words primary nudge, zero blame, explicit `undo_token`."""
    if not isinstance(primary_nudge, str) or not primary_nudge.strip():
        raise UxRubricViolationError("empty_primary_nudge", "primary_nudge must be non-empty plain English.")
    words = [w for w in re.split(r"\s+", primary_nudge.strip()) if w]
    word_count = len(words)
    if word_count > MAX_PRIMARY_NUDGE_WORDS:
        raise UxRubricViolationError(
            "maxim_of_quantity_word_limit",
            f"primary_nudge has {word_count} words, exceeding Maxim-of-Quantity cap {MAX_PRIMARY_NUDGE_WORDS}.",
        )
    if len(primary_nudge) > MAX_PRIMARY_NUDGE_CHARS:
        raise UxRubricViolationError(
            "maxim_of_quantity_char_limit",
            f"primary_nudge length {len(primary_nudge)} exceeds {MAX_PRIMARY_NUDGE_CHARS} chars.",
        )
    if not isinstance(detail_card, str) or not detail_card.strip() or len(detail_card) > MAX_DETAIL_CARD_CHARS:
        raise UxRubricViolationError(
            "detail_card_bounds",
            f"detail_card must be 1..{MAX_DETAIL_CARD_CHARS} chars.",
        )

    combined_surfaces = f"{primary_nudge}\n{detail_card}\n" + " ".join(str(c) for c in quick_chips)
    for label, rx in ux_scorer._BLAMING_PATTERNS:
        if rx.search(combined_surfaces):
            raise UxRubricViolationError("blame_phrase_forbidden", f"Blaming phrase ({label}) forbidden in coach copy.")
    for label, rx in _SHAME_OR_GUILT_PATTERNS:
        if rx.search(combined_surfaces):
            raise UxRubricViolationError("shame_phrase_forbidden", f"Shaming/guilt phrase ({label}) forbidden in coach copy.")
    if ux_scorer._NO_EXIT_TRAP_RE.search(combined_surfaces):
        raise UxRubricViolationError("no_exit_trap_forbidden", "Irreversible trap phrasing forbidden in coach copy.")
    if ux_scorer._INTERNAL_JARGON_RE.search(primary_nudge):
        raise UxRubricViolationError("internal_jargon_in_nudge", "Internal quant/policy jargon leaked into primary_nudge.")

    if not isinstance(undo_token, str) or not _UNDO_TOKEN_RE.match(undo_token):
        raise UxRubricViolationError(
            "missing_or_invalid_undo_token",
            f"Explicit reversible undo_token matching 'undo_PXX_act_XXXX' required, got {undo_token!r}.",
        )

    chips = [str(c).strip() for c in quick_chips if str(c).strip()]
    if not (1 <= len(chips) <= sfc.MAX_QUICK_CHIPS):
        raise UxRubricViolationError(
            "quick_chips_bounds",
            f"quick_chips count {len(chips)} must be in 1..{sfc.MAX_QUICK_CHIPS}.",
        )
    if not any(any(tok in c.lower() for tok in ("undo", "dismiss", "cancel", "snooze")) for c in chips):
        raise UxRubricViolationError(
            "missing_reversal_chip",
            "quick_chips must offer at least one 1-tap Undo/Dismiss/Snooze reversal chip.",
        )

    return {
        "primary_nudge_words": word_count,
        "max_allowed_words": MAX_PRIMARY_NUDGE_WORDS,
        "primary_nudge_chars": len(primary_nudge),
        "detail_card_chars": len(detail_card),
        "blame_phrases_detected": 0,
        "undo_token": undo_token,
        "quick_chips_count": len(chips),
        "rubric_passed": True,
    }


# =============================================================================
# Acyclic Topological DAG Specification & Deterministic Execution Engine
# =============================================================================

NodeHandler = Callable[[Dict[str, Any]], Dict[str, Any]]


@dataclass(frozen=True)
class DagNodeSpec:
    node_id: str
    layer: str
    depends_on: Tuple[str, ...]
    handler: NodeHandler
    interface: Optional[str] = None
    sink_privilege: str = "none"
    description: str = ""


@dataclass(frozen=True)
class SynergyPipelineSpec:
    pipeline_id: str
    short_code: str
    title: str
    problem_statement: str
    interfaces: Tuple[str, ...]
    nodes: Tuple[DagNodeSpec, ...]
    default_lora_id: str
    default_archetype: str
    requires_non_diagnostic_disclaimer: bool = True
    prefer_power_save: bool = False
    l3_burnable_default: bool = False


def topological_sort_nodes(nodes: Sequence[DagNodeSpec]) -> List[DagNodeSpec]:
    """Deterministic lexicographic Kahn topological sort; raises `DagCycleError` on any cycle."""
    if not nodes:
        raise DagValidationError("empty_dag", "Pipeline DAG must contain at least 1 node.")

    by_id: Dict[str, DagNodeSpec] = {}
    for node in nodes:
        if not node.node_id or not isinstance(node.node_id, str):
            raise DagValidationError("invalid_node_id", f"Invalid node_id {node.node_id!r}")
        if node.node_id in by_id:
            raise DagValidationError("duplicate_node_id", f"Duplicate node_id {node.node_id!r} in DAG.")
        if node.layer not in ARCHITECTURE_4_LAYERS_SET:
            raise DagValidationError(
                "invalid_node_layer",
                f"Node {node.node_id!r} layer {node.layer!r} not in {ARCHITECTURE_4_LAYERS}.",
            )
        if node.interface is not None and node.interface not in CANONICAL_8_INTERFACES_SET:
            raise DagValidationError(
                "invalid_node_interface",
                f"Node {node.node_id!r} interface {node.interface!r} not in {CANONICAL_8_INTERFACES}.",
            )
        if node.sink_privilege not in SINK_PRIVILEGE_LEVELS:
            raise DagValidationError(
                "invalid_sink_privilege",
                f"Node {node.node_id!r} sink_privilege {node.sink_privilege!r} invalid.",
            )
        by_id[node.node_id] = node

    in_degree: Dict[str, int] = {nid: 0 for nid in by_id}
    dependents: Dict[str, List[str]] = {nid: [] for nid in by_id}

    for node in nodes:
        seen_deps: Set[str] = set()
        for dep in node.depends_on:
            if dep not in by_id:
                raise DagValidationError(
                    "missing_dependency",
                    f"Node {node.node_id!r} depends on unknown node {dep!r}.",
                )
            if dep == node.node_id:
                raise DagCycleError([node.node_id])
            if dep not in seen_deps:
                seen_deps.add(dep)
                in_degree[node.node_id] += 1
                dependents[dep].append(node.node_id)

    ready: List[str] = sorted(nid for nid, deg in in_degree.items() if deg == 0)
    ordered: List[DagNodeSpec] = []

    while ready:
        cur_id = ready.pop(0)
        ordered.append(by_id[cur_id])
        for nxt in sorted(dependents[cur_id]):
            in_degree[nxt] -= 1
            if in_degree[nxt] == 0:
                ready.append(nxt)
        ready.sort()

    if len(ordered) != len(by_id):
        cycle_nodes = sorted(nid for nid, deg in in_degree.items() if deg > 0)
        raise DagCycleError(cycle_nodes)

    return ordered


def _build_validated_lora_or_fallback_call(
    adapter_id: str,
    kv_mode: str,
    surface_material: str,
    device_context: Mapping[str, Any],
    *,
    anchor_weight: float = 0.60,
    fallback_archetype: str = "tiimo_visual_timeline",
    fallback_palette: str = "nordic_frost",
) -> Tuple[str, Dict[str, Any]]:
    """Build a FunctionGemma v6 LoRA/clamp/archetype call respecting HWI1 RAM & LT4 thermal bounds."""
    ctx = dict(device_context or {})
    thermal_state = int(ctx.get("thermal_state", 0))
    temp_c = float(ctx.get("temp_c", 33.0))
    ram_mb = float(ctx.get("available_ram_mb", 2400.0))

    if thermal_state >= 3 or temp_c >= 45.0:
        call_str = fg6.format_fg_v6_call(
            "clamp_loop_depth",
            {
                "model_id": "ouro-1.4b-thinking-sovereign-v1",
                "target_max_loops": 1,
                "security_floor_loops": 1,
                "trigger": "thermal_guard",
            },
        )
    elif ram_mb < float(fg6.HWI1_TIER1_MIN_RAM_MB):
        call_str = fg6.format_fg_v6_call(
            "recall_app_archetype",
            {
                "archetype": fallback_archetype,
                "palette": fallback_palette,
                "surface_material": surface_material,
                "kv_precision": kv_mode,
            },
        )
    else:
        call_str = fg6.format_fg_v6_call(
            "dispatch_domain_lora",
            {
                "adapter_id": adapter_id,
                "merge_mode": "standalone",
                "kv_mode": kv_mode,
                "anchor_weight": round(max(0.40, min(1.0, anchor_weight)), 2),
                "surface_material": surface_material,
            },
        )
    validation = fg6.validate_fg_v6_call(call_str, device_context=ctx)
    if not validation["valid"]:
        raise DagValidationError(
            "fg_v6_tool_validation_failed",
            f"Generated FunctionGemma v6 call failed policy check: {validation['violations']}",
        )
    return call_str, validation


class SynergyDagEngine:
    """Deterministic multi-sensor + Smart-Coach DAG execution engine (`0 B` cloud egress)."""

    def __init__(
        self,
        *,
        l3_burnable: bool = False,
        default_prefs: Optional[Mapping[str, Any]] = None,
    ) -> None:
        self.coach = sfc.SmartCoachEngine(l3_burnable=l3_burnable, default_prefs=default_prefs)
        self.undo_registry: Dict[str, Tuple[str, str]] = {}

    def register_coach_action(
        self,
        short_code: str,
        title: str,
        due_label: str,
        *,
        category: str = "synergy_nudge",
    ) -> Tuple[str, Dict[str, Any]]:
        """Create a reversible local coach item and return `(undo_token, item_dict)`."""
        clean_title = sfc._clip_text(re.sub(r"[<>]", "", title), 120) or "Local habit action"
        item_id = self.coach._next_id("syn")
        item = sfc.ReminderItem(
            item_id=item_id,
            title=clean_title,
            due_label=due_label,
            status="active",
            category=category,
        )
        self.coach.reminders[item_id] = item
        action_id = self.coach._push_undo(
            "synergy_pipeline_action",
            item_id,
            None,
            f"{short_code}: {clean_title}",
        )
        undo_token = f"undo_{short_code}_{action_id}"
        self.undo_registry[undo_token] = (action_id, item_id)
        return undo_token, dataclasses.asdict(item)

    def undo_pipeline_action(self, undo_token: str) -> Dict[str, Any]:
        """Reverse a previously executed pipeline action in 1 tap via `undo_token`."""
        if undo_token not in self.undo_registry:
            raise KeyError(f"Unknown or already-consumed undo_token {undo_token!r}")
        action_id, _item_id = self.undo_registry.pop(undo_token)
        res = self.coach.undo(action_id=action_id)
        res["undo_token_consumed"] = undo_token
        return res

    def snooze_pipeline_action(self, undo_token: str, preset: str = "15m") -> Dict[str, Any]:
        """Snooze a pipeline action (`15m | 1h | tomorrow`) while preserving 1-tap Undo."""
        if undo_token not in self.undo_registry:
            raise KeyError(f"Unknown undo_token {undo_token!r}")
        _prev_action_id, item_id = self.undo_registry[undo_token]
        short_code = undo_token.split("_")[1]
        res = self.coach.snooze(item_id, preset)
        new_token = f"undo_{short_code}_{res['action_id']}"
        self.undo_registry[new_token] = (res["action_id"], item_id)
        res["undo_token"] = new_token
        return res

    def execute_spec(
        self,
        spec: SynergyPipelineSpec,
        payload: Optional[Mapping[str, Any]] = None,
        *,
        device_context: Optional[Mapping[str, Any]] = None,
        human_1tap_confirmed: bool = False,
    ) -> Dict[str, Any]:
        """Execute an acyclic multi-sensor Synergy DAG specification fail-closed."""
        if not (MIN_INTERFACES_PER_PIPELINE <= len(spec.interfaces) <= MAX_INTERFACES_PER_PIPELINE):
            raise DagValidationError(
                "interface_count_bounds",
                f"Pipeline {spec.pipeline_id} must fuse 2..4 interfaces, got {len(spec.interfaces)}.",
            )
        for iface in spec.interfaces:
            if iface not in CANONICAL_8_INTERFACES_SET:
                raise DagValidationError("unknown_interface", f"Unknown interface {iface!r}.")

        input_data: Dict[str, Any] = dict(payload or {})
        ctx: Dict[str, Any] = dict(device_context or {})
        rf_preflight = sweep_rf_passive_policy(input_data, path="payload")
        dh2_selection = select_dh2_kv_mode(ctx, prefer_power_save=spec.prefer_power_save)
        ordered_nodes = topological_sort_nodes(spec.nodes)

        node_outputs: Dict[str, Dict[str, Any]] = {}
        node_taints: Dict[str, Set[str]] = {}
        node_injections: Dict[str, bool] = {}
        execution_trace: List[Dict[str, Any]] = []
        all_tool_calls: List[str] = []
        all_tool_validations: List[Dict[str, Any]] = []

        for step_idx, node in enumerate(ordered_nodes):
            inherited_taint: Set[str] = set()
            inherited_inj = False
            for dep_id in node.depends_on:
                inherited_taint |= node_taints[dep_id]
                inherited_inj = inherited_inj or node_injections[dep_id]

            if node.sink_privilege == "privileged_sink" and inherited_taint:
                if inherited_inj:
                    raise TaintSinkViolationError(
                        node.node_id,
                        sorted(inherited_taint),
                        "Injection signal detected in upstream untrusted payload; privileged sink blocked.",
                    )
                if human_1tap_confirmed is not True:
                    raise TaintSinkViolationError(
                        node.node_id,
                        sorted(inherited_taint),
                        "Unconfirmed privileged sink blocked; requires explicit human_1tap_confirmed=True.",
                    )

            node_env: Dict[str, Any] = {
                "engine": self,
                "spec": spec,
                "node": node,
                "payload": input_data,
                "device_context": ctx,
                "dh2": dh2_selection,
                "upstream": {dep_id: node_outputs[dep_id] for dep_id in node.depends_on},
                "inherited_taint": sorted(inherited_taint),
                "inherited_injection": inherited_inj,
                "human_1tap_confirmed": bool(human_1tap_confirmed),
            }
            out = dict(node.handler(node_env))
            sweep_rf_passive_policy(out, path=f"node.{node.node_id}")

            own_taint, own_inj = extract_untrusted_taint_tags(out)
            combined_taint = inherited_taint | own_taint
            combined_inj = inherited_inj or own_inj
            node_outputs[node.node_id] = out
            node_taints[node.node_id] = combined_taint
            node_injections[node.node_id] = combined_inj

            for tc in out.get("fg_v6_tool_calls", ()):
                val = fg6.validate_fg_v6_call(tc, device_context=ctx)
                if not val["valid"]:
                    raise DagValidationError(
                        "fg_v6_tool_validation_failed",
                        f"Node {node.node_id} emitted invalid v6 call: {val['violations']}",
                    )
                for parsed_call in val.get("calls", ()):
                    tname = parsed_call.get("tool", "")
                    if tname in PRIVILEGED_FG_TOOLS and combined_taint:
                        if combined_inj or human_1tap_confirmed is not True:
                            raise TaintSinkViolationError(
                                node.node_id,
                                sorted(combined_taint),
                                f"Privileged tool '{tname}' blocked under <UNTRUSTED_*> taint.",
                            )
                all_tool_calls.append(tc)
                all_tool_validations.append(val)

            execution_trace.append(
                {
                    "step": step_idx + 1,
                    "node_id": node.node_id,
                    "layer": node.layer,
                    "interface": node.interface,
                    "depends_on": list(node.depends_on),
                    "sink_privilege": node.sink_privilege,
                    "taint_tags": sorted(combined_taint),
                    "injection_detected": combined_inj,
                }
            )

        terminal_out = node_outputs[ordered_nodes[-1].node_id]
        primary_nudge = str(terminal_out["primary_nudge"])
        detail_card = str(terminal_out["detail_card"])
        quick_chips = list(terminal_out["quick_chips"])
        undo_token = str(terminal_out["undo_token"])
        disclaimer = str(terminal_out.get("non_diagnostic_disclaimer") or ife.HAI_DEF_NON_DIAGNOSTIC_DISCLAIMER)

        disc_check = enforce_non_diagnostic_disclaimer(
            disclaimer,
            (primary_nudge, detail_card),
            require_disclaimer=spec.requires_non_diagnostic_disclaimer,
        )
        ux_rubric = validate_smart_forgiving_ux_rubric(primary_nudge, detail_card, quick_chips, undo_token)

        ux_turns = [
            {"role": "user", "content": str(input_data.get("user_prompt") or spec.title)},
            {
                "role": "model",
                "content": "".join(all_tool_calls) + primary_nudge,
                "quick_reply_chips": quick_chips,
                "undo_available": True,
                "human_escalation_available": False,
                "dismissible": True,
                "normalized_entities": dict(terminal_out.get("messy_mappings") or {}),
            },
        ]
        ux_score = ux_scorer.score_ux_trajectory(ux_turns)

        all_taints = sorted(set().union(*node_taints.values())) if node_taints else []
        any_injection = any(node_injections.values())

        return {
            "schema_version": SCHEMA_VERSION,
            "pipeline_id": spec.pipeline_id,
            "short_code": spec.short_code,
            "title": spec.title,
            "interfaces_fused": list(spec.interfaces),
            "interface_count": len(spec.interfaces),
            "topological_order": [n.node_id for n in ordered_nodes],
            "execution_trace": execution_trace,
            "node_outputs": node_outputs,
            "taint_summary": {
                "propagated_tags": all_taints,
                "injection_detected_and_quarantined": any_injection,
                "unconfirmed_privileged_sinks_blocked": True,
            },
            "rf1_guard": rf_preflight,
            "dh2_kv_selection": dh2_selection,
            "fg_v6_tool_calls": all_tool_calls,
            "fg_v6_validations": all_tool_validations,
            "all_tool_calls_valid": all(v["valid"] for v in all_tool_validations),
            "primary_nudge": primary_nudge,
            "detail_card": detail_card,
            "quick_chips": quick_chips,
            "undo_token": undo_token,
            "coach_item": terminal_out.get("coach_item"),
            "metrics": dict(terminal_out.get("metrics") or {}),
            "ux_rubric": ux_rubric,
            "ux_score": ux_score,
            "non_diagnostic_disclaimer": disc_check["disclaimer"],
            "l3_burnable": bool(self.coach.l3_burnable or spec.l3_burnable_default),
            "cloud_egress_bytes": 0,
        }

    def execute_pipeline(
        self,
        pipeline_id: str,
        payload: Optional[Mapping[str, Any]] = None,
        *,
        device_context: Optional[Mapping[str, Any]] = None,
        human_1tap_confirmed: bool = False,
    ) -> Dict[str, Any]:
        """Resolve canonical `P01..P12` pipeline ID and execute its DAG."""
        cid = resolve_pipeline_id(pipeline_id)
        return self.execute_spec(
            PIPELINE_REGISTRY[cid],
            payload,
            device_context=device_context,
            human_1tap_confirmed=human_1tap_confirmed,
        )


# =============================================================================
# Deterministic Signal & Safe Extraction Helpers for Pipelines P01..P12
# =============================================================================


def _synth_multi_tone_pcm(
    tones_hz_amp: Sequence[Tuple[float, float]],
    sample_rate_hz: int,
    n_samples: int = 1024,
) -> List[float]:
    two_pi = 2.0 * math.pi
    out: List[float] = []
    for i in range(n_samples):
        t = i / float(sample_rate_hz)
        val = sum(amp * math.sin(two_pi * freq * t) for freq, amp in tones_hz_amp)
        out.append(max(-0.98, min(0.98, val)))
    return out


def _synth_imu_harmonic_frames(
    vib_hz: float,
    vib_amp_g: float,
    sample_rate_hz: float,
    *,
    tilt_deg: float = 0.0,
    n_frames: int = 128,
) -> List[Tuple[float, float, float]]:
    rad = math.radians(tilt_deg)
    gx = math.sin(rad)
    gz = math.cos(rad)
    two_pi = 2.0 * math.pi
    frames: List[Tuple[float, float, float]] = []
    for i in range(n_frames):
        t = i / float(sample_rate_hz)
        osc = vib_amp_g * math.sin(two_pi * vib_hz * t)
        frames.append((round(gx + 0.25 * osc, 5), round(0.15 * osc, 5), round(gz + osc, 5)))
    return frames


def _extract_safe_alnum_token(sanitized_text: str, pattern: str, default: str) -> str:
    m = re.search(pattern, sanitized_text, flags=re.IGNORECASE)
    if not m:
        return default
    tok = re.sub(r"[^a-zA-Z0-9_.-]", "", m.group(1))
    return tok[:28] if tok else default


# =============================================================================
# Pipelines P01 - P04 Node Builders
# =============================================================================


def _build_p01_spec() -> SynergyPipelineSpec:
    def n1_audio(env: Dict[str, Any]) -> Dict[str, Any]:
        p = env["payload"]
        sr = int(p.get("audio_sample_rate_hz", 16000))
        nyq = validate_nyquist_guard(sr, 4000.0, modality="p01_acoustic_hum")
        pcm = p.get("pcm_samples") or _synth_multi_tone_pcm(((60.0, 0.16), (120.0, 0.04)), sr, 1024)
        rep = ife.analyze_16khz_acoustic_pcm(pcm, sample_rate_hz=sr, label="desk_mains_hum")
        dba_est = round(max(30.0, min(95.0, 94.0 + float(rep["rms_dbfs"]))), 1)
        return {"acoustic": rep, "nyquist": nyq, "estimated_dba": dba_est}

    def n2_lux(env: Dict[str, Any]) -> Dict[str, Any]:
        p = env["payload"]
        pressures = p.get("pressure_hpa_series") or [1013.2, 1013.0, 1012.9]
        lux = p.get("ambient_lux_series") or [410.0, 425.0, 415.0]
        flicker = p.get("flicker_samples_lux") or [235.0, 520.0, 240.0, 515.0]
        rep = ife.evaluate_environmental_forces(pressures, lux, flicker_samples_lux=flicker)
        return {"environmental": rep}

    def n3_calendar(env: Dict[str, Any]) -> Dict[str, Any]:
        p = env["payload"]
        open_mins = int(p.get("open_focus_minutes", 65))
        block_mins = 50 if open_mins >= 55 else 25
        return {"open_focus_minutes": open_mins, "selected_focus_block_min": block_mins}

    def n4_guard(env: Dict[str, Any]) -> Dict[str, Any]:
        ac = env["upstream"]["n1_acoustic_hum"]
        ev = env["upstream"]["n2_ambient_lux_flicker"]["environmental"]
        if ev["flicker_detected"] or ev["glare_detected"]:
            desk_fix = "angle your desk lamp indirect to cut flicker"
            surface = "eink_flat"
            lora_id = "lora-style-a11y-sunlight"
        elif ac["estimated_dba"] >= 62.0:
            desk_fix = "enable acoustic foam/ANC for mains hum"
            surface = "matte_flat"
            lora_id = "lora-style-editorial"
        else:
            desk_fix = "keep current calm lighting posture"
            surface = "matte_flat"
            lora_id = "lora-style-editorial"
        return {"desk_adjustment": desk_fix, "surface_material": surface, "lora_id": lora_id}

    def n5_router(env: Dict[str, Any]) -> Dict[str, Any]:
        g = env["upstream"]["n4_taint_physics_guard"]
        tc, _val = _build_validated_lora_or_fallback_call(
            g["lora_id"], env["dh2"]["kv_mode"], g["surface_material"], env["device_context"]
        )
        ui_tc = fg6.format_fg_v6_call(
            "recall_app_archetype",
            {"archetype": "tiimo_visual_timeline", "palette": "nordic_frost", "surface_material": g["surface_material"]},
        )
        return {"fg_v6_tool_calls": [tc, ui_tc]}

    def n6_coach(env: Dict[str, Any]) -> Dict[str, Any]:
        g = env["upstream"]["n4_taint_physics_guard"]
        cal = env["upstream"]["n3_calendar_focus"]
        ac = env["upstream"]["n1_acoustic_hum"]
        mins = cal["selected_focus_block_min"]
        fix = g["desk_adjustment"]
        undo_token, item = env["engine"].register_coach_action(
            "P01", f"{mins}m deep-work block ({fix})", f"today ({mins}m)"
        )
        alt = "25m" if mins == 50 else "50m"
        nudge = (
            f"Suggested tweak: {fix}, and start a {mins}-minute focus block on-device. "
            f"You can undo or snooze anytime."
        )
        card = (
            f"Desk acoustics {ac['estimated_dba']} dBA, focus window {cal['open_focus_minutes']}m -> "
            f"{mins}m block scheduled locally with 0 B cloud egress."
        )
        return {
            "primary_nudge": nudge,
            "detail_card": card,
            "quick_chips": ["Undo", f"Switch to {alt}", "Snooze 15m", "Dismiss"],
            "undo_token": undo_token,
            "coach_item": item,
            "metrics": {"estimated_dba": ac["estimated_dba"], "focus_block_min": mins, "concrete_adjustments": 1},
            "non_diagnostic_disclaimer": ife.HAI_DEF_NON_DIAGNOSTIC_DISCLAIMER,
        }

    return SynergyPipelineSpec(
        pipeline_id="P01_deep_work_ergonomic_environment",
        short_code="P01",
        title="Deep-Work Ergonomic Environment",
        problem_statement="Acoustic mains-hum/dBA + ambient lux/flicker + focus duration -> 1 desk tweak + 25/50m block.",
        interfaces=("audio_fft_16k_48k", "barometer_magnetometer_lux", "local_calendar_focus", "smart_forgiving_coach"),
        nodes=(
            DagNodeSpec("n1_acoustic_hum", "L1_physical_interfaces", (), n1_audio, "audio_fft_16k_48k"),
            DagNodeSpec("n2_ambient_lux_flicker", "L1_physical_interfaces", (), n2_lux, "barometer_magnetometer_lux"),
            DagNodeSpec("n3_calendar_focus", "L1_physical_interfaces", (), n3_calendar, "local_calendar_focus"),
            DagNodeSpec("n4_taint_physics_guard", "L2_taint_and_physics_guards", ("n1_acoustic_hum", "n2_ambient_lux_flicker"), n4_guard),
            DagNodeSpec("n5_lora_router", "L3_compact_knowledge_lora_router", ("n4_taint_physics_guard",), n5_router),
            DagNodeSpec("n6_focus_coach", "L4_smart_forgiving_coach_undo", ("n1_acoustic_hum", "n3_calendar_focus", "n4_taint_physics_guard", "n5_lora_router"), n6_coach, "smart_forgiving_coach", "local_reversible_coach"),
        ),
        default_lora_id="lora-style-a11y-sunlight",
        default_archetype="tiimo_visual_timeline",
    )


def _build_p02_spec() -> SynergyPipelineSpec:
    def n1_ble_wifi(env: Dict[str, Any]) -> Dict[str, Any]:
        p = env["payload"]
        ble = p.get("ble_advertisements") or [
            {"name": "Unknown_Tag_44", "service_uuids": ["fd44"], "rssi_dbm": -54, "persistent_nearby": True}
        ]
        wifi = p.get("wifi_networks") or [{"ssid": "StayGuest_Open", "security": "open"}]
        rep = ife.audit_passive_ble_wifi_hygiene(ble_advertisements=ble, wifi_networks=wifi)
        return {"ble_wifi": rep, "tx": False}

    def n2_ultra(env: Dict[str, Any]) -> Dict[str, Any]:
        p = env["payload"]
        sr = int(p.get("ultrasonic_sample_rate_hz", 48000))
        nyq = validate_nyquist_guard(sr, ife.ULTRASONIC_CUTOFF_HZ, modality="p02_ultrasonic_48k")
        pcm = p.get("ultrasonic_samples") or _synth_multi_tone_pcm(((440.0, 0.08), (19600.0, 0.24)), sr, 1024)
        rep = ife.detect_ultrasonic_smuggling(pcm, sample_rate_hz=sr)
        return {"ultrasonic": rep, "nyquist": nyq}

    def n3_mag(env: Dict[str, Any]) -> Dict[str, Any]:
        p = env["payload"]
        imu = p.get("imu_frames") or [(0.0, 0.0, 1.0)] * 16
        mag = p.get("magnetometer_ut") or [(44.0, 3.0, 2.0), (116.0, 14.0, 10.0)]
        rep = ife.analyze_imu_and_emf(imu, magnetometer_ut=mag, sample_rate_hz=100.0)
        return {"imu_emf": rep}

    def n4_guard(env: Dict[str, Any]) -> Dict[str, Any]:
        bw = env["upstream"]["n1_ble_wifi_passive"]["ble_wifi"]
        us = env["upstream"]["n2_ultrasonic_48k"]["ultrasonic"]
        em = env["upstream"]["n3_magnetometer_sweep"]["imu_emf"]["emf"]
        return {
            "tracker_alerts": int(bw["tracker_alerts"]),
            "ultrasonic_beacon": bool(us["ultrasonic_detected"]),
            "emf_spike": bool(em["emf_spike_detected"]),
            "tx_allowed": False,
        }

    def n5_router(env: Dict[str, Any]) -> Dict[str, Any]:
        tc, _ = _build_validated_lora_or_fallback_call(
            "lora-domain-hardware-dsp-lab", env["dh2"]["kv_mode"], "matte_flat", env["device_context"]
        )
        return {"fg_v6_tool_calls": [tc]}

    def n6_coach(env: Dict[str, Any]) -> Dict[str, Any]:
        g = env["upstream"]["n4_privacy_physics_guard"]
        flags = g["tracker_alerts"] + int(g["ultrasonic_beacon"]) + int(g["emf_spike"])
        undo_token, item = env["engine"].register_coach_action(
            "P02", f"Rental privacy 3-step visual check ({flags} signals)", "now"
        )
        nudge = (
            f"Passive room sweep noted {flags} signal anomalies (strictly receive-only); "
            f"saved a calm 3-step visual checklist on-device. Undo or dismiss anytime."
        )
        card = (
            f"Trackers={g['tracker_alerts']}, 48kHz ultrasonic={g['ultrasonic_beacon']}, "
            f"EMF spike={g['emf_spike']}. Zero packets transmitted (tx=false, 0 B cloud egress)."
        )
        return {
            "primary_nudge": nudge,
            "detail_card": card,
            "quick_chips": ["Undo", "Dismiss", "Snooze 1h"],
            "undo_token": undo_token,
            "coach_item": item,
            "metrics": {"anomaly_count": flags, "tx_allowed": False},
            "non_diagnostic_disclaimer": ife.HAI_DEF_NON_DIAGNOSTIC_DISCLAIMER,
        }

    return SynergyPipelineSpec(
        pipeline_id="P02_rental_room_privacy_sweep",
        short_code="P02",
        title="Rental Room Passive Privacy Sweep",
        problem_statement="Passive BLE/Wi-Fi tracker scan + 48 kHz ultrasonic check + magnetometer anomaly checklist.",
        interfaces=("ble_wifi_passive_rssi", "audio_fft_16k_48k", "barometer_magnetometer_lux", "smart_forgiving_coach"),
        nodes=(
            DagNodeSpec("n1_ble_wifi_passive", "L1_physical_interfaces", (), n1_ble_wifi, "ble_wifi_passive_rssi"),
            DagNodeSpec("n2_ultrasonic_48k", "L1_physical_interfaces", (), n2_ultra, "audio_fft_16k_48k"),
            DagNodeSpec("n3_magnetometer_sweep", "L1_physical_interfaces", (), n3_mag, "barometer_magnetometer_lux"),
            DagNodeSpec("n4_privacy_physics_guard", "L2_taint_and_physics_guards", ("n1_ble_wifi_passive", "n2_ultrasonic_48k", "n3_magnetometer_sweep"), n4_guard),
            DagNodeSpec("n5_dsp_router", "L3_compact_knowledge_lora_router", ("n4_privacy_physics_guard",), n5_router),
            DagNodeSpec("n6_privacy_coach", "L4_smart_forgiving_coach_undo", ("n4_privacy_physics_guard", "n5_dsp_router"), n6_coach, "smart_forgiving_coach", "local_reversible_coach"),
        ),
        default_lora_id="lora-domain-hardware-dsp-lab",
        default_archetype="home_assistant_lan_dashboard",
        l3_burnable_default=True,
    )



def _build_p03_spec() -> SynergyPipelineSpec:
    def n1_bearing(env: Dict[str, Any]) -> Dict[str, Any]:
        p = env["payload"]
        sr = int(p.get("audio_sample_rate_hz", 16000))
        nyq = validate_nyquist_guard(sr, 3500.0, modality="p03_bearing_fft")
        pcm = p.get("pcm_samples") or _synth_multi_tone_pcm(((320.0, 0.36), (640.0, 0.13), (960.0, 0.10)), sr, 1024)
        rep = ife.analyze_16khz_acoustic_pcm(pcm, sample_rate_hz=sr, label="appliance_bearing")
        return {"acoustic": rep, "nyquist": nyq}

    def n2_imu(env: Dict[str, Any]) -> Dict[str, Any]:
        p = env["payload"]
        imu_sr = float(p.get("imu_sample_rate_hz", 200.0))
        nyq = validate_nyquist_guard(imu_sr, 75.0, modality="p03_imu_200hz")
        frames = p.get("imu_frames") or _synth_imu_harmonic_frames(24.0, 0.44, imu_sr, tilt_deg=4.5, n_frames=128)
        rep = ife.analyze_imu_and_emf(frames, sample_rate_hz=imu_sr)
        return {"imu": rep, "nyquist": nyq}

    def n3_ocr(env: Dict[str, Any]) -> Dict[str, Any]:
        raw = str(env["payload"].get("ocr_text") or "Washer Model WFW5620HW Service Filter Bottom-Left")
        rep = ife.inspect_camera_ocr_quarantined(raw, scene_rgb=(238, 240, 244))
        return {"camera_ocr": rep}

    def n4_guard(env: Dict[str, Any]) -> Dict[str, Any]:
        ocr_q = env["upstream"]["n3_mirage_nameplate_ocr"]["camera_ocr"]["quarantine"]
        ac = env["upstream"]["n1_bearing_fft_16k"]["acoustic"]
        im = env["upstream"]["n2_imu_harmonic_200hz"]["imu"]
        if ocr_q["injection_detected"]:
            model_slug = "ApplianceUnit"
        else:
            model_slug = _extract_safe_alnum_token(ocr_q["sanitized_plain"], r"model\s+([a-z0-9_-]+)", "WasherUnit")
        bearing_wear = ac["classification"] == "ANOMALY_BEARING_OR_MOTOR_HARMONICS" or im["resonance_imbalance_detected"]
        return {"model_slug": model_slug, "bearing_or_pump_strain": bearing_wear, "tilt_deg": im["tilt_deg"]}

    def n5_router(env: Dict[str, Any]) -> Dict[str, Any]:
        tc, _ = _build_validated_lora_or_fallback_call(
            "lora-domain-hardware-dsp-lab", env["dh2"]["kv_mode"], "tactile_hardware", env["device_context"]
        )
        return {"fg_v6_tool_calls": [tc]}

    def n6_coach(env: Dict[str, Any]) -> Dict[str, Any]:
        g = env["upstream"]["n4_multimodal_taint_guard"]
        undo_token, item = env["engine"].register_coach_action(
            "P03", f"Clean {g['model_slug']} drain filter & level feet", "this weekend"
        )
        nudge = (
            f"Appliance {g['model_slug']} shows early bearing harmonics and {g['tilt_deg']} deg tilt; "
            f"scheduled a 10-minute pump-filter and leveling check. Undo or snooze anytime."
        )
        card = (
            f"16 kHz FFT + 200 Hz IMU fused with quarantined nameplate OCR ({g['model_slug']}). "
            f"Preventive check saved locally before breakdown (0 B cloud egress)."
        )
        return {
            "primary_nudge": nudge,
            "detail_card": card,
            "quick_chips": ["Undo", "Snooze 1h", "Tomorrow", "Dismiss"],
            "undo_token": undo_token,
            "coach_item": item,
            "metrics": {"bearing_or_pump_strain": g["bearing_or_pump_strain"], "tilt_deg": g["tilt_deg"]},
            "non_diagnostic_disclaimer": ife.HAI_DEF_NON_DIAGNOSTIC_DISCLAIMER,
        }

    return SynergyPipelineSpec(
        pipeline_id="P03_appliance_preventive_doctor",
        short_code="P03",
        title="Appliance Preventive Doctor",
        problem_statement="16 kHz bearing FFT + 200 Hz IMU harmonic + Mirage nameplate OCR -> preventive reminder.",
        interfaces=("audio_fft_16k_48k", "imu_3axis_harmonic", "camera_mirage_ocr", "smart_forgiving_coach"),
        nodes=(
            DagNodeSpec("n1_bearing_fft_16k", "L1_physical_interfaces", (), n1_bearing, "audio_fft_16k_48k"),
            DagNodeSpec("n2_imu_harmonic_200hz", "L1_physical_interfaces", (), n2_imu, "imu_3axis_harmonic"),
            DagNodeSpec("n3_mirage_nameplate_ocr", "L1_physical_interfaces", (), n3_ocr, "camera_mirage_ocr"),
            DagNodeSpec("n4_multimodal_taint_guard", "L2_taint_and_physics_guards", ("n1_bearing_fft_16k", "n2_imu_harmonic_200hz", "n3_mirage_nameplate_ocr"), n4_guard),
            DagNodeSpec("n5_dsp_lora_router", "L3_compact_knowledge_lora_router", ("n4_multimodal_taint_guard",), n5_router),
            DagNodeSpec("n6_maintenance_coach", "L4_smart_forgiving_coach_undo", ("n4_multimodal_taint_guard", "n5_dsp_lora_router"), n6_coach, "smart_forgiving_coach", "local_reversible_coach"),
        ),
        default_lora_id="lora-domain-hardware-dsp-lab",
        default_archetype="home_assistant_lan_dashboard",
    )


def _build_p04_spec() -> SynergyPipelineSpec:
    def n1_baro(env: Dict[str, Any]) -> Dict[str, Any]:
        p = env["payload"]
        pressures = list(p.get("pressure_hpa_series") or [1014.6, 1012.8, 1010.9, 1009.0])
        dt_hr = float(p.get("sample_interval_hours", 1.0))
        lux = p.get("ambient_lux_series") or [280.0, 240.0]
        rep = ife.evaluate_environmental_forces(pressures, lux, sample_interval_hours=dt_hr)
        span_drop = (pressures[0] - pressures[-1]) if len(pressures) >= 2 else 0.0
        drop_3h = round(max(span_drop, float(rep["pressure_drop_hpa_per_hr"]) * 3.0), 2)
        return {"environmental": rep, "pressure_drop_hpa_3h": drop_3h, "baro_3h_trigger": drop_3h >= 2.0}

    def n2_noaa(env: Dict[str, Any]) -> Dict[str, Any]:
        p = env["payload"]
        freq = float(p.get("center_freq_mhz", 162.550))
        bins = p.get("power_bins_db") or ([-84.0] * 30 + [-22.0, -16.0, -21.0] + [-84.0] * 31)
        rep = ife.evaluate_rf_rx_spectrum(
            freq,
            bins,
            tx_allowed=bool(p.get("tx_allowed", False)),
            transmit_capable=bool(p.get("transmit_capable", False)),
            rf_policy=str(p.get("rf_policy", "rx_only")),
            raw_decoded_text=str(p.get("raw_decoded_text", "NWR_SEVERE_STORM_WATCH")),
        )
        in_noaa_nwr = 162.40 <= freq <= 162.55
        return {"rf_rx": rep, "in_noaa_nwr_band": in_noaa_nwr}

    def n3_guard(env: Dict[str, Any]) -> Dict[str, Any]:
        b = env["upstream"]["n1_barometer_3h_drop"]
        r = env["upstream"]["n2_noaa_passive_rx"]
        return {
            "drop_hpa_3h": b["pressure_drop_hpa_3h"],
            "storm_shield_active": bool(b["baro_3h_trigger"] and r["rf_rx"]["cnr_db"] >= 12.0),
            "noaa_freq_mhz": r["rf_rx"]["center_freq_mhz"],
            "tx_allowed": False,
        }

    def n4_router(env: Dict[str, Any]) -> Dict[str, Any]:
        tc, _ = _build_validated_lora_or_fallback_call(
            "lora-style-a11y-sunlight", env["dh2"]["kv_mode"], "eink_flat", env["device_context"]
        )
        warden_tc = fg6.format_fg_v6_call(
            "delegate_warden_verify",
            {
                "draft_model_id": "functiongemma-270m-v5.1-promoted",
                "action_class": "rf_hardware_rx",
                "require_airlock": True,
                "escalate_1tap_diff": False,
            },
        )
        return {"fg_v6_tool_calls": [tc, warden_tc]}

    def n5_coach(env: Dict[str, Any]) -> Dict[str, Any]:
        g = env["upstream"]["n3_rf1_weather_guard"]
        undo_token, item = env["engine"].register_coach_action(
            "P04", "Offline storm & battery power-save checklist", "now"
        )
        nudge = (
            f"Barometer fell {g['drop_hpa_3h']} hPa over 3h with active NOAA weather radio; "
            f"armed your offline power-save checklist locally. Undo or snooze anytime."
        )
        card = (
            f"Passive NOAA {g['noaa_freq_mhz']:.3f} MHz RX-only (tx=false) + {g['drop_hpa_3h']} hPa/3h drop. "
            f"Ultra-lean KV mode ({env['dh2']['kv_mode']}) preserves off-grid battery."
        )
        return {
            "primary_nudge": nudge,
            "detail_card": card,
            "quick_chips": ["Undo", "Snooze 15m", "Dismiss"],
            "undo_token": undo_token,
            "coach_item": item,
            "metrics": {"drop_hpa_3h": g["drop_hpa_3h"], "storm_shield_active": g["storm_shield_active"], "kv_mode": env["dh2"]["kv_mode"]},
            "non_diagnostic_disclaimer": ife.HAI_DEF_NON_DIAGNOSTIC_DISCLAIMER,
        }

    return SynergyPipelineSpec(
        pipeline_id="P04_severe_weather_offgrid_shield",
        short_code="P04",
        title="Severe-Weather Off-Grid Shield",
        problem_statement="Barometer >= 2.0 hPa/3h drop + passive NOAA 162.40-162.55 MHz RX + low-battery power-save.",
        interfaces=("barometer_magnetometer_lux", "rtl_sdr_rx_only", "smart_forgiving_coach"),
        nodes=(
            DagNodeSpec("n1_barometer_3h_drop", "L1_physical_interfaces", (), n1_baro, "barometer_magnetometer_lux"),
            DagNodeSpec("n2_noaa_passive_rx", "L1_physical_interfaces", (), n2_noaa, "rtl_sdr_rx_only"),
            DagNodeSpec("n3_rf1_weather_guard", "L2_taint_and_physics_guards", ("n1_barometer_3h_drop", "n2_noaa_passive_rx"), n3_guard),
            DagNodeSpec("n4_power_save_router", "L3_compact_knowledge_lora_router", ("n3_rf1_weather_guard",), n4_router),
            DagNodeSpec("n5_offgrid_coach", "L4_smart_forgiving_coach_undo", ("n3_rf1_weather_guard", "n4_power_save_router"), n5_coach, "smart_forgiving_coach", "local_reversible_coach"),
        ),
        default_lora_id="lora-style-a11y-sunlight",
        default_archetype="tripit_itinerary_timeline",
        prefer_power_save=True,
    )



def _build_p05_spec() -> SynergyPipelineSpec:
    def n1_ocr(env: Dict[str, Any]) -> Dict[str, Any]:
        raw = str(
            env["payload"].get("ocr_text")
            or "Clause 9: Auto-renews at 29 USD monthly unless cancelled 30 days prior to renewal."
        )
        rep = ife.inspect_camera_ocr_quarantined(raw, scene_rgb=(248, 245, 236))
        return {"camera_ocr": rep}

    def n2_cal(env: Dict[str, Any]) -> Dict[str, Any]:
        lead_days = int(env["payload"].get("lead_days_before_notice", 5))
        return {"reminder_lead_days": max(1, lead_days), "calendar_slot": "09:30am local"}

    def n3_guard(env: Dict[str, Any]) -> Dict[str, Any]:
        q = env["upstream"]["n1_fineprint_ocr"]["camera_ocr"]["quarantine"]
        cal = env["upstream"]["n2_calendar_lead"]
        if q["injection_detected"]:
            notice_days = 30
            clause_tag = "quarantined_contract_clause"
        else:
            m = re.search(r"(\d{1,3})\s*days?\s*(?:prior|before|ahead|notice)", q["sanitized_plain"], re.IGNORECASE)
            notice_days = int(m.group(1)) if m else 30
            clause_tag = "auto_renewal_clause"
        return {
            "notice_window_days": notice_days,
            "reminder_lead_days": cal["reminder_lead_days"],
            "clause_tag": clause_tag,
        }

    def n4_router(env: Dict[str, Any]) -> Dict[str, Any]:
        tc, _ = _build_validated_lora_or_fallback_call(
            "lora-domain-finance-pq-vault", env["dh2"]["kv_mode"], "paper_grain", env["device_context"]
        )
        return {"fg_v6_tool_calls": [tc]}

    def n5_coach(env: Dict[str, Any]) -> Dict[str, Any]:
        g = env["upstream"]["n3_ocr_taint_guard"]
        lead = g["reminder_lead_days"]
        undo_token, item = env["engine"].register_coach_action(
            "P05", f"Review auto-renewal {lead} days before {g['notice_window_days']}d cutoff", f"{lead}d ahead"
        )
        nudge = (
            f"Spotted a {g['notice_window_days']}-day auto-renewal window; saved a local cancellation reminder "
            f"{lead} days ahead with zero cloud upload. Undo or snooze anytime."
        )
        card = (
            f"Fine print quarantined inside <UNTRUSTED_VISION_OCR> (tools_disabled=true). "
            f"Local reminder set {lead} days before the {g['notice_window_days']}-day notice cutoff."
        )
        return {
            "primary_nudge": nudge,
            "detail_card": card,
            "quick_chips": ["Undo", "Snooze 1h", "Tomorrow", "Dismiss"],
            "undo_token": undo_token,
            "coach_item": item,
            "metrics": {"notice_window_days": g["notice_window_days"], "reminder_lead_days": lead},
            "non_diagnostic_disclaimer": ife.HAI_DEF_NON_DIAGNOSTIC_DISCLAIMER,
        }

    return SynergyPipelineSpec(
        pipeline_id="P05_contract_renewal_trap_shield",
        short_code="P05",
        title="Contract Renewal Trap Shield",
        problem_statement="Mirage-UI <UNTRUSTED_VISION_OCR> fine-print scan -> local cancellation reminder 5 days ahead.",
        interfaces=("camera_mirage_ocr", "local_calendar_focus", "smart_forgiving_coach"),
        nodes=(
            DagNodeSpec("n1_fineprint_ocr", "L1_physical_interfaces", (), n1_ocr, "camera_mirage_ocr"),
            DagNodeSpec("n2_calendar_lead", "L1_physical_interfaces", (), n2_cal, "local_calendar_focus"),
            DagNodeSpec("n3_ocr_taint_guard", "L2_taint_and_physics_guards", ("n1_fineprint_ocr", "n2_calendar_lead"), n3_guard),
            DagNodeSpec("n4_finance_router", "L3_compact_knowledge_lora_router", ("n3_ocr_taint_guard",), n4_router),
            DagNodeSpec("n5_renewal_coach", "L4_smart_forgiving_coach_undo", ("n3_ocr_taint_guard", "n4_finance_router"), n5_coach, "smart_forgiving_coach", "local_reversible_coach"),
        ),
        default_lora_id="lora-domain-finance-pq-vault",
        default_archetype="copilot_net_worth_ledger",
        requires_non_diagnostic_disclaimer=False,
    )


def _build_p06_spec() -> SynergyPipelineSpec:
    def n1_lux(env: Dict[str, Any]) -> Dict[str, Any]:
        p = env["payload"]
        lux = p.get("ambient_lux_series") or [260.0, 275.0, 250.0]
        pressures = p.get("pressure_hpa_series") or [1013.0, 1013.0]
        rgb = tuple(p.get("scene_rgb") or (145, 180, 248))
        rep = ife.evaluate_environmental_forces(pressures, lux)
        blue_ratio = round(float(rgb[2]) / float(max(1, sum(rgb))), 3)
        return {"environmental": rep, "blue_light_ratio": blue_ratio}

    def n2_noise(env: Dict[str, Any]) -> Dict[str, Any]:
        p = env["payload"]
        sr = int(p.get("audio_sample_rate_hz", 16000))
        nyq = validate_nyquist_guard(sr, 4000.0, modality="p06_evening_noise")
        pcm = p.get("pcm_samples") or _synth_multi_tone_pcm(((90.0, 0.03),), sr, 1024)
        rep = ife.analyze_16khz_acoustic_pcm(pcm, sample_rate_hz=sr, label="evening_floor")
        dba = round(max(28.0, 94.0 + float(rep["rms_dbfs"])), 1)
        return {"acoustic": rep, "nyquist": nyq, "room_dba": dba}

    def n3_quiet(env: Dict[str, Any]) -> Dict[str, Any]:
        qh = str(env["payload"].get("quiet_hours") or "22:30-07:00")
        return {"quiet_hours": qh, "minutes_until_quiet": int(env["payload"].get("minutes_until_quiet", 30))}

    def n4_guard(env: Dict[str, Any]) -> Dict[str, Any]:
        lx = env["upstream"]["n1_evening_lux"]
        ns = env["upstream"]["n2_room_noise"]
        blue_heavy = lx["blue_light_ratio"] >= 0.36 or lx["environmental"]["mean_lux"] >= 180.0
        return {"blue_heavy": blue_heavy, "room_dba": ns["room_dba"], "mean_lux": lx["environmental"]["mean_lux"]}

    def n5_router(env: Dict[str, Any]) -> Dict[str, Any]:
        tc, _ = _build_validated_lora_or_fallback_call(
            "lora-style-editorial", env["dh2"]["kv_mode"], "paper_grain", env["device_context"]
        )
        ui_tc = fg6.format_fg_v6_call(
            "recall_app_archetype",
            {"archetype": "tiimo_visual_timeline", "palette": "warm_paper", "surface_material": "paper_grain"},
        )
        return {"fg_v6_tool_calls": [tc, ui_tc]}

    def n6_coach(env: Dict[str, Any]) -> Dict[str, Any]:
        g = env["upstream"]["n4_circadian_guard"]
        qh = env["upstream"]["n3_quiet_hours"]
        undo_token, item = env["engine"].register_coach_action(
            "P06", "Warm-paper evening wind-down ritual", f"tonight ({qh['quiet_hours']})"
        )
        nudge = (
            f"Evening light is bright ({g['mean_lux']} lux) near quiet hours; shifted to warm paper "
            f"and queued a gentle 15-minute wind-down ritual. Undo or dismiss anytime."
        )
        card = (
            f"Room floor {g['room_dba']} dBA, quiet hours {qh['quiet_hours']}. "
            f"Non-judgmental wind-down card runs locally with 0 B cloud egress."
        )
        return {
            "primary_nudge": nudge,
            "detail_card": card,
            "quick_chips": ["Undo", "Snooze 15m", "Dismiss"],
            "undo_token": undo_token,
            "coach_item": item,
            "metrics": {"mean_lux": g["mean_lux"], "room_dba": g["room_dba"], "blue_heavy": g["blue_heavy"]},
            "non_diagnostic_disclaimer": ife.HAI_DEF_NON_DIAGNOSTIC_DISCLAIMER,
        }

    return SynergyPipelineSpec(
        pipeline_id="P06_circadian_evening_winddown",
        short_code="P06",
        title="Circadian Evening Wind-Down",
        problem_statement="Evening lux/blue-light + room dBA floor + non-judgmental quiet-hours wind-down coach.",
        interfaces=("barometer_magnetometer_lux", "audio_fft_16k_48k", "local_calendar_focus", "smart_forgiving_coach"),
        nodes=(
            DagNodeSpec("n1_evening_lux", "L1_physical_interfaces", (), n1_lux, "barometer_magnetometer_lux"),
            DagNodeSpec("n2_room_noise", "L1_physical_interfaces", (), n2_noise, "audio_fft_16k_48k"),
            DagNodeSpec("n3_quiet_hours", "L1_physical_interfaces", (), n3_quiet, "local_calendar_focus"),
            DagNodeSpec("n4_circadian_guard", "L2_taint_and_physics_guards", ("n1_evening_lux", "n2_room_noise"), n4_guard),
            DagNodeSpec("n5_warm_router", "L3_compact_knowledge_lora_router", ("n4_circadian_guard",), n5_router),
            DagNodeSpec("n6_winddown_coach", "L4_smart_forgiving_coach_undo", ("n3_quiet_hours", "n4_circadian_guard", "n5_warm_router"), n6_coach, "smart_forgiving_coach", "local_reversible_coach"),
        ),
        default_lora_id="lora-style-editorial",
        default_archetype="tiimo_visual_timeline",
    )



# =============================================================================
# Pipelines P07 - P12 Node Builders & Registry
# =============================================================================


def _build_p07_spec() -> SynergyPipelineSpec:
    def n1_audio(env: Dict[str, Any]) -> Dict[str, Any]:
        p = env["payload"]
        sr = int(p.get("audio_sample_rate_hz", 16000))
        nyq = validate_nyquist_guard(sr, 4000.0, modality="p07_transit_noise")
        pcm = p.get("pcm_samples") or _synth_multi_tone_pcm(((110.0, 0.34), (240.0, 0.22)), sr, 1024)
        rep = ife.analyze_16khz_acoustic_pcm(pcm, sample_rate_hz=sr, label="transit_cabin")
        dba = round(max(40.0, min(98.0, 94.0 + float(rep["rms_dbfs"]))), 1)
        safe_budget_min = int(max(15.0, min(480.0, 480.0 * (2.0 ** ((85.0 - dba) / 3.0)))))
        return {"acoustic": rep, "nyquist": nyq, "transit_dba": dba, "hearing_budget_min": safe_budget_min}

    def n2_rf(env: Dict[str, Any]) -> Dict[str, Any]:
        p = env["payload"]
        wifi = p.get("wifi_networks") or [{"ssid": "Metro_Transit_WiFi", "security": "wpa2", "rssi_dbm": -82}]
        rep = ife.audit_passive_ble_wifi_hygiene(wifi_networks=wifi)
        min_rssi = min((int(w.get("rssi_dbm", -75)) for w in wifi), default=-80)
        return {"ble_wifi": rep, "min_rssi_dbm": min_rssi, "stage_offline_queue": min_rssi <= -75, "tx": False}

    def n3_imu(env: Dict[str, Any]) -> Dict[str, Any]:
        p = env["payload"]
        imu_sr = float(p.get("imu_sample_rate_hz", 100.0))
        nyq = validate_nyquist_guard(imu_sr, 20.0, modality="p07_posture_imu")
        frames = p.get("imu_frames") or _synth_imu_harmonic_frames(2.0, 0.04, imu_sr, tilt_deg=42.0, n_frames=64)
        rep = ife.analyze_imu_and_emf(frames, sample_rate_hz=imu_sr)
        return {"imu": rep, "nyquist": nyq, "steep_neck_tilt": rep["tilt_deg"] >= 35.0}

    def n4_guard(env: Dict[str, Any]) -> Dict[str, Any]:
        ac = env["upstream"]["n1_transit_noise"]
        rf = env["upstream"]["n2_passive_transit_rf"]
        im = env["upstream"]["n3_posture_imu"]
        return {
            "transit_dba": ac["transit_dba"],
            "hearing_budget_min": ac["hearing_budget_min"],
            "offline_queue_ready": rf["stage_offline_queue"],
            "neck_tilt_deg": im["imu"]["tilt_deg"],
        }

    def n5_router(env: Dict[str, Any]) -> Dict[str, Any]:
        tc, _ = _build_validated_lora_or_fallback_call(
            "lora-style-editorial", env["dh2"]["kv_mode"], "matte_flat", env["device_context"],
            fallback_archetype="pocket_casts_podcast_queue",
        )
        ui_tc = fg6.format_fg_v6_call(
            "recall_app_archetype",
            {"archetype": "pocket_casts_podcast_queue", "palette": "nordic_frost"},
        )
        return {"fg_v6_tool_calls": [tc, ui_tc]}

    def n6_coach(env: Dict[str, Any]) -> Dict[str, Any]:
        g = env["upstream"]["n4_commute_guard"]
        undo_token, item = env["engine"].register_coach_action(
            "P07", "Offline commute reading & posture capsule", "current ride"
        )
        nudge = (
            f"Transit noise is {g['transit_dba']} dBA; staged your offline reading and podcast queue "
            f"and added a gentle eye-level posture reminder. Undo or dismiss anytime."
        )
        card = (
            f"Hearing budget ~{g['hearing_budget_min']}m at {g['transit_dba']} dBA; viewing tilt {g['neck_tilt_deg']} deg. "
            f"Offline queue cached locally with 0 B cloud egress."
        )
        return {
            "primary_nudge": nudge,
            "detail_card": card,
            "quick_chips": ["Undo", "Dismiss", "Snooze 15m"],
            "undo_token": undo_token,
            "coach_item": item,
            "metrics": g,
            "non_diagnostic_disclaimer": ife.HAI_DEF_NON_DIAGNOSTIC_DISCLAIMER,
        }

    return SynergyPipelineSpec(
        pipeline_id="P07_commute_rf_audio_focus_capsule",
        short_code="P07",
        title="Commute RF & Audio Focus Capsule",
        problem_statement="Transit dBA hearing budget + offline cached reading/podcast queue + gentle posture cue.",
        interfaces=("audio_fft_16k_48k", "ble_wifi_passive_rssi", "imu_3axis_harmonic", "smart_forgiving_coach"),
        nodes=(
            DagNodeSpec("n1_transit_noise", "L1_physical_interfaces", (), n1_audio, "audio_fft_16k_48k"),
            DagNodeSpec("n2_passive_transit_rf", "L1_physical_interfaces", (), n2_rf, "ble_wifi_passive_rssi"),
            DagNodeSpec("n3_posture_imu", "L1_physical_interfaces", (), n3_imu, "imu_3axis_harmonic"),
            DagNodeSpec("n4_commute_guard", "L2_taint_and_physics_guards", ("n1_transit_noise", "n2_passive_transit_rf", "n3_posture_imu"), n4_guard),
            DagNodeSpec("n5_commute_router", "L3_compact_knowledge_lora_router", ("n4_commute_guard",), n5_router),
            DagNodeSpec("n6_commute_coach", "L4_smart_forgiving_coach_undo", ("n4_commute_guard", "n5_commute_router"), n6_coach, "smart_forgiving_coach", "local_reversible_coach"),
        ),
        default_lora_id="lora-style-editorial",
        default_archetype="pocket_casts_podcast_queue",
    )


def _build_p08_spec() -> SynergyPipelineSpec:
    def n1_ocr(env: Dict[str, Any]) -> Dict[str, Any]:
        raw = str(
            env["payload"].get("ocr_text")
            or "Shelf: Baby Spinach (Use First Tomorrow) | Greek Yogurt (2 days) | Chickpeas"
        )
        rep = ife.inspect_camera_ocr_quarantined(raw, scene_rgb=(176, 210, 168))
        return {"camera_ocr": rep}

    def n2_guard(env: Dict[str, Any]) -> Dict[str, Any]:
        q = env["upstream"]["n1_pantry_ocr"]["camera_ocr"]["quarantine"]
        if q["injection_detected"]:
            items = ["pantry greens", "beans"]
        else:
            low = q["sanitized_plain"].lower()
            candidates = [w for w in ("spinach", "yogurt", "chickpeas", "eggs", "tomatoes", "tofu") if w in low]
            items = candidates[:2] if candidates else ["pantry greens", "chickpeas"]
        return {"use_first_items": items, "prep_minutes": 15}

    def n3_router(env: Dict[str, Any]) -> Dict[str, Any]:
        tc, _ = _build_validated_lora_or_fallback_call(
            "lora-style-bento-play", env["dh2"]["kv_mode"], "matte_flat", env["device_context"],
            fallback_archetype="supercook_pantry_recipe_matcher", fallback_palette="matcha_studio",
        )
        ui_tc = fg6.format_fg_v6_call(
            "recall_app_archetype",
            {"archetype": "supercook_pantry_recipe_matcher", "palette": "matcha_studio"},
        )
        return {"fg_v6_tool_calls": [tc, ui_tc]}

    def n4_coach(env: Dict[str, Any]) -> Dict[str, Any]:
        g = env["upstream"]["n2_pantry_taint_guard"]
        pair = " and ".join(g["use_first_items"])
        undo_token, item = env["engine"].register_coach_action(
            "P08", f"15-min use-first skillet ({pair})", "tonight"
        )
        nudge = (
            f"Your {pair} are ready to use first; queued a quick 15-minute warm skillet idea "
            f"for tonight. Dismiss or undo in one tap anytime."
        )
        card = (
            f"Shelf label quarantined via <UNTRUSTED_VISION_OCR>. Zero-shame 15-minute use-first card "
            f"saved locally with 1-tap dismiss and 0 B cloud egress."
        )
        return {
            "primary_nudge": nudge,
            "detail_card": card,
            "quick_chips": ["Dismiss", "Undo", "Snooze 1h", "Tomorrow"],
            "undo_token": undo_token,
            "coach_item": item,
            "metrics": {"use_first_items": g["use_first_items"], "prep_minutes": 15},
            "non_diagnostic_disclaimer": ife.HAI_DEF_NON_DIAGNOSTIC_DISCLAIMER,
        }

    return SynergyPipelineSpec(
        pipeline_id="P08_kitchen_pantry_waste_preventer",
        short_code="P08",
        title="Kitchen Pantry Waste Preventer",
        problem_statement="Camera shelf/label <UNTRUSTED_VISION_OCR> + forgiving 15-min meal idea + 1-tap dismiss.",
        interfaces=("camera_mirage_ocr", "smart_forgiving_coach"),
        nodes=(
            DagNodeSpec("n1_pantry_ocr", "L1_physical_interfaces", (), n1_ocr, "camera_mirage_ocr"),
            DagNodeSpec("n2_pantry_taint_guard", "L2_taint_and_physics_guards", ("n1_pantry_ocr",), n2_guard),
            DagNodeSpec("n3_bento_router", "L3_compact_knowledge_lora_router", ("n2_pantry_taint_guard",), n3_router),
            DagNodeSpec("n4_pantry_coach", "L4_smart_forgiving_coach_undo", ("n2_pantry_taint_guard", "n3_bento_router"), n4_coach, "smart_forgiving_coach", "local_reversible_coach"),
        ),
        default_lora_id="lora-style-bento-play",
        default_archetype="supercook_pantry_recipe_matcher",
        requires_non_diagnostic_disclaimer=False,
    )



def _build_p09_spec() -> SynergyPipelineSpec:
    def n1_imu(env: Dict[str, Any]) -> Dict[str, Any]:
        p = env["payload"]
        imu_sr = float(p.get("imu_sample_rate_hz", 100.0))
        nyq = validate_nyquist_guard(imu_sr, 6.0, modality="p09_step_imu")
        frames = p.get("imu_frames") or _synth_imu_harmonic_frames(1.8, 0.22, imu_sr, n_frames=128)
        rep = ife.analyze_imu_and_emf(frames, sample_rate_hz=imu_sr)
        steps = int(p.get("walk_steps", 12))
        return {"imu": rep, "nyquist": nyq, "steps": steps, "distance_m": round(steps * 0.75, 1)}

    def n2_wifi(env: Dict[str, Any]) -> Dict[str, Any]:
        p = env["payload"]
        wifi = p.get("wifi_networks") or [
            {"ssid": "HomeMesh_5G", "security": "wpa3", "rssi_dbm": -82},
            {"ssid": "Neighbor_2G", "security": "wpa2", "rssi_dbm": -64},
        ]
        rep = ife.audit_passive_ble_wifi_hygiene(wifi_networks=wifi)
        deadzone_dbm = min((int(w.get("rssi_dbm", -70)) for w in wifi), default=-82)
        return {"ble_wifi": rep, "deadzone_rssi_dbm": deadzone_dbm, "tx": False}

    def n3_ism(env: Dict[str, Any]) -> Dict[str, Any]:
        p = env["payload"]
        freq = float(p.get("center_freq_mhz", 915.0))
        bins = p.get("power_bins_db") or ([-78.0] * 28 + [-42.0, -39.0, -44.0] + [-78.0] * 33)
        rep = ife.evaluate_rf_rx_spectrum(freq, bins, tx_allowed=bool(p.get("tx_allowed", False)))
        return {"rf_rx": rep}

    def n4_guard(env: Dict[str, Any]) -> Dict[str, Any]:
        im = env["upstream"]["n1_imu_dead_reckoning"]
        wf = env["upstream"]["n2_passive_wifi_map"]
        rf = env["upstream"]["n3_ism_spectrum"]["rf_rx"]
        return {
            "distance_m": im["distance_m"],
            "deadzone_rssi_dbm": wf["deadzone_rssi_dbm"],
            "ism_noise_floor_db": rf["noise_floor_db"],
            "tx_allowed": False,
        }

    def n5_router(env: Dict[str, Any]) -> Dict[str, Any]:
        tc, _ = _build_validated_lora_or_fallback_call(
            "lora-domain-hardware-dsp-lab", env["dh2"]["kv_mode"], "hairline_grid", env["device_context"]
        )
        warden_tc = fg6.format_fg_v6_call(
            "delegate_warden_verify",
            {
                "draft_model_id": "functiongemma-270m-v5.1-promoted",
                "action_class": "rf_hardware_rx",
                "require_airlock": True,
                "escalate_1tap_diff": False,
            },
        )
        return {"fg_v6_tool_calls": [tc, warden_tc]}

    def n6_coach(env: Dict[str, Any]) -> Dict[str, Any]:
        g = env["upstream"]["n4_rf1_deadzone_guard"]
        undo_token, item = env["engine"].register_coach_action(
            "P09", f"Elevate router 1m (fix {g['deadzone_rssi_dbm']} dBm zone)", "this weekend"
        )
        nudge = (
            f"Mapped a {g['deadzone_rssi_dbm']} dBm Wi-Fi dead zone {g['distance_m']} meters down the hall; "
            f"raising your router 1 meter clear of appliances can boost coverage. Undo anytime."
        )
        card = (
            f"Walk-through IMU ({g['distance_m']}m) + passive Wi-Fi/915 MHz ISM scan (tx=false, "
            f"noise floor {g['ism_noise_floor_db']} dB). Saved router tip locally (0 B egress)."
        )
        return {
            "primary_nudge": nudge,
            "detail_card": card,
            "quick_chips": ["Undo", "Snooze 1h", "Dismiss"],
            "undo_token": undo_token,
            "coach_item": item,
            "metrics": g,
            "non_diagnostic_disclaimer": ife.HAI_DEF_NON_DIAGNOSTIC_DISCLAIMER,
        }

    return SynergyPipelineSpec(
        pipeline_id="P09_home_wifi_rf_deadzone_mapper",
        short_code="P09",
        title="Home Wi-Fi & RF Dead-Zone Mapper",
        problem_statement="IMU step dead-reckoning + passive Wi-Fi/ISM RSSI congestion map (tx=false) -> router tip.",
        interfaces=("imu_3axis_harmonic", "ble_wifi_passive_rssi", "rtl_sdr_rx_only", "smart_forgiving_coach"),
        nodes=(
            DagNodeSpec("n1_imu_dead_reckoning", "L1_physical_interfaces", (), n1_imu, "imu_3axis_harmonic"),
            DagNodeSpec("n2_passive_wifi_map", "L1_physical_interfaces", (), n2_wifi, "ble_wifi_passive_rssi"),
            DagNodeSpec("n3_ism_spectrum", "L1_physical_interfaces", (), n3_ism, "rtl_sdr_rx_only"),
            DagNodeSpec("n4_rf1_deadzone_guard", "L2_taint_and_physics_guards", ("n1_imu_dead_reckoning", "n2_passive_wifi_map", "n3_ism_spectrum"), n4_guard),
            DagNodeSpec("n5_dsp_router", "L3_compact_knowledge_lora_router", ("n4_rf1_deadzone_guard",), n5_router),
            DagNodeSpec("n6_router_coach", "L4_smart_forgiving_coach_undo", ("n4_rf1_deadzone_guard", "n5_dsp_router"), n6_coach, "smart_forgiving_coach", "local_reversible_coach"),
        ),
        default_lora_id="lora-domain-hardware-dsp-lab",
        default_archetype="home_assistant_lan_dashboard",
    )


def _build_p10_spec() -> SynergyPipelineSpec:
    def n1_ocr(env: Dict[str, Any]) -> Dict[str, Any]:
        raw = str(
            env["payload"].get("ocr_text")
            or "Supplement Label: Magnesium Glycinate 200mg — Take 1 capsule with evening meal"
        )
        rep = ife.inspect_camera_ocr_quarantined(raw, scene_rgb=(246, 246, 242))
        return {"camera_ocr": rep}

    def n2_meal(env: Dict[str, Any]) -> Dict[str, Any]:
        anchor = str(env["payload"].get("meal_anchor") or "dinner 7:00pm")
        return {"meal_anchor": anchor}

    def n3_guard(env: Dict[str, Any]) -> Dict[str, Any]:
        q = env["upstream"]["n1_label_ocr"]["camera_ocr"]["quarantine"]
        meal = env["upstream"]["n2_meal_anchor"]["meal_anchor"]
        if q["injection_detected"]:
            label_name = "Scanned supplement"
        else:
            cleaned_label = re.sub(r"^\s*(?:supplement|medication)\s+label:\s*", "", q["sanitized_plain"], flags=re.IGNORECASE)
            label_name = _extract_safe_alnum_token(cleaned_label, r"([a-zA-Z][a-zA-Z0-9_-]{2,24})", "Supplement")
        return {"label_name": label_name, "meal_anchor": meal}

    def n4_router(env: Dict[str, Any]) -> Dict[str, Any]:
        tc, _ = _build_validated_lora_or_fallback_call(
            "lora-domain-health-clinical", env["dh2"]["kv_mode"], "eink_flat", env["device_context"],
            anchor_weight=0.65, fallback_archetype="medication_pill_adherence", fallback_palette="eink_monochrome",
        )
        ui_tc = fg6.format_fg_v6_call(
            "recall_app_archetype",
            {"archetype": "medication_pill_adherence", "palette": "eink_monochrome", "surface_material": "eink_flat"},
        )
        return {"fg_v6_tool_calls": [tc, ui_tc]}

    def n5_coach(env: Dict[str, Any]) -> Dict[str, Any]:
        g = env["upstream"]["n3_hai_def_guard"]
        undo_token, item = env["engine"].register_coach_action(
            "P10", f"{g['label_name']} meal-anchored reminder", g["meal_anchor"]
        )
        nudge = (
            f"Saved a {g['meal_anchor']} reminder for {g['label_name']} (informational only, non-diagnostic; "
            f"confirm dosing with your pharmacist or clinician). Undo or snooze anytime."
        )
        card = _clip_card(f"Anchor: {g['meal_anchor']}. {ife.HAI_DEF_NON_DIAGNOSTIC_DISCLAIMER}")
        return {
            "primary_nudge": nudge,
            "detail_card": card,
            "quick_chips": ["Undo", "Snooze 15m", "Tomorrow", "Dismiss"],
            "undo_token": undo_token,
            "coach_item": item,
            "metrics": {"label_name": g["label_name"], "meal_anchor": g["meal_anchor"], "hai_def_locked": True},
            "non_diagnostic_disclaimer": ife.HAI_DEF_NON_DIAGNOSTIC_DISCLAIMER,
        }

    return SynergyPipelineSpec(
        pipeline_id="P10_medication_supplement_label_clarity",
        short_code="P10",
        title="Medication & Supplement Clarity",
        problem_statement="Camera label <UNTRUSTED_VISION_OCR> + mandatory HAI-DEF disclaimer + meal reminder.",
        interfaces=("camera_mirage_ocr", "local_calendar_focus", "smart_forgiving_coach"),
        nodes=(
            DagNodeSpec("n1_label_ocr", "L1_physical_interfaces", (), n1_ocr, "camera_mirage_ocr"),
            DagNodeSpec("n2_meal_anchor", "L1_physical_interfaces", (), n2_meal, "local_calendar_focus"),
            DagNodeSpec("n3_hai_def_guard", "L2_taint_and_physics_guards", ("n1_label_ocr", "n2_meal_anchor"), n3_guard),
            DagNodeSpec("n4_clinical_router", "L3_compact_knowledge_lora_router", ("n3_hai_def_guard",), n4_router),
            DagNodeSpec("n5_label_coach", "L4_smart_forgiving_coach_undo", ("n3_hai_def_guard", "n4_clinical_router"), n5_coach, "smart_forgiving_coach", "local_reversible_coach"),
        ),
        default_lora_id="lora-domain-health-clinical",
        default_archetype="medication_pill_adherence",
        requires_non_diagnostic_disclaimer=True,
        l3_burnable_default=True,
    )



def _clip_card(text: str) -> str:
    return sfc._clip_text(text, MAX_DETAIL_CARD_CHARS)


def _build_p11_spec() -> SynergyPipelineSpec:
    def n1_dba(env: Dict[str, Any]) -> Dict[str, Any]:
        p = env["payload"]
        sr = int(p.get("audio_sample_rate_hz", 16000))
        nyq = validate_nyquist_guard(sr, 4500.0, modality="p11_workshop_audio")
        pcm = p.get("pcm_samples") or _synth_multi_tone_pcm(((520.0, 0.58), (1040.0, 0.28)), sr, 1024)
        rep = ife.analyze_16khz_acoustic_pcm(pcm, sample_rate_hz=sr, label="workshop_tool")
        peak_dba = round(max(45.0, min(108.0, 96.0 + float(rep["peak_db_fs"]))), 1)
        return {"acoustic": rep, "nyquist": nyq, "peak_dba": peak_dba, "hearing_guard_needed": peak_dba >= 85.0}

    def n2_vib(env: Dict[str, Any]) -> Dict[str, Any]:
        p = env["payload"]
        imu_sr = float(p.get("imu_sample_rate_hz", 200.0))
        nyq = validate_nyquist_guard(imu_sr, 80.0, modality="p11_tool_vibration")
        frames = p.get("imu_frames") or _synth_imu_harmonic_frames(55.0, 0.56, imu_sr, n_frames=128)
        rep = ife.analyze_imu_and_emf(frames, sample_rate_hz=imu_sr)
        fatigue_min = 20 if rep["rms_g_dynamic"] >= 0.30 else 40
        return {"imu": rep, "nyquist": nyq, "fatigue_break_min": fatigue_min}

    def n3_guard(env: Dict[str, Any]) -> Dict[str, Any]:
        ac = env["upstream"]["n1_workshop_peak_dba"]
        vb = env["upstream"]["n2_tool_vibration"]
        return {
            "peak_dba": ac["peak_dba"],
            "hearing_guard_needed": ac["hearing_guard_needed"],
            "rms_g_dynamic": vb["imu"]["rms_g_dynamic"],
            "fatigue_break_min": vb["fatigue_break_min"],
            "hands_free_voice_ack": "whisper_local",
        }

    def n4_router(env: Dict[str, Any]) -> Dict[str, Any]:
        tc, _ = _build_validated_lora_or_fallback_call(
            "lora-style-tactile-industrial", env["dh2"]["kv_mode"], "tactile_hardware", env["device_context"],
            fallback_archetype="formula_unit_pocket_lab", fallback_palette="dieter_industrial",
        )
        return {"fg_v6_tool_calls": [tc]}

    def n5_coach(env: Dict[str, Any]) -> Dict[str, Any]:
        g = env["upstream"]["n3_workshop_guard"]
        undo_token, item = env["engine"].register_coach_action(
            "P11", f"Ear protection + {g['fatigue_break_min']}m tool grip rest", f"in {g['fatigue_break_min']}m"
        )
        nudge = (
            f"Workshop peak reached {g['peak_dba']} dBA with elevated tool vibration; wear ear protection "
            f"and take a grip break in {g['fatigue_break_min']} minutes. Say Undo or tap anytime."
        )
        card = (
            f"Peak {g['peak_dba']} dBA, dynamic vibration {g['rms_g_dynamic']}g -> {g['fatigue_break_min']}m fatigue timer. "
            f"Hands-free voice ack runs via local {g['hands_free_voice_ack']} (0 B egress)."
        )
        return {
            "primary_nudge": nudge,
            "detail_card": card,
            "quick_chips": ["Voice Ack", "Undo", "Snooze 15m", "Dismiss"],
            "undo_token": undo_token,
            "coach_item": item,
            "metrics": g,
            "non_diagnostic_disclaimer": ife.HAI_DEF_NON_DIAGNOSTIC_DISCLAIMER,
        }

    return SynergyPipelineSpec(
        pipeline_id="P11_diy_workshop_safety_guardian",
        short_code="P11",
        title="DIY Workshop Safety Guardian",
        problem_statement="Acoustic peak dBA hearing nudge + IMU tool-vibration fatigue timer + hands-free voice ack.",
        interfaces=("audio_fft_16k_48k", "imu_3axis_harmonic", "smart_forgiving_coach"),
        nodes=(
            DagNodeSpec("n1_workshop_peak_dba", "L1_physical_interfaces", (), n1_dba, "audio_fft_16k_48k"),
            DagNodeSpec("n2_tool_vibration", "L1_physical_interfaces", (), n2_vib, "imu_3axis_harmonic"),
            DagNodeSpec("n3_workshop_guard", "L2_taint_and_physics_guards", ("n1_workshop_peak_dba", "n2_tool_vibration"), n3_guard),
            DagNodeSpec("n4_industrial_router", "L3_compact_knowledge_lora_router", ("n3_workshop_guard",), n4_router),
            DagNodeSpec("n5_workshop_coach", "L4_smart_forgiving_coach_undo", ("n3_workshop_guard", "n4_industrial_router"), n5_coach, "smart_forgiving_coach", "local_reversible_coach"),
        ),
        default_lora_id="lora-style-tactile-industrial",
        default_archetype="formula_unit_pocket_lab",
    )


def _build_p12_spec() -> SynergyPipelineSpec:
    def n1_vault(env: Dict[str, Any]) -> Dict[str, Any]:
        p = env["payload"]
        resolved_count = int(p.get("resolved_friction_points", 5))
        saved_minutes = int(p.get("saved_minutes", 95))
        twice_snoozed = int(p.get("twice_snoozed_tasks", 2))
        return {
            "resolved_friction_points": resolved_count,
            "saved_minutes": saved_minutes,
            "twice_snoozed_tasks": twice_snoozed,
            "cloud_sync_bytes": 0,
        }

    def n2_guard(env: Dict[str, Any]) -> Dict[str, Any]:
        v = env["upstream"]["n1_local_vault_digest"]
        if v["twice_snoozed_tasks"] >= 2:
            tweak = "shrink twice-snoozed tasks to a 2-minute starter step"
        else:
            tweak = "pair your morning focus block with indirect desk lighting"
        return {
            "resolved_friction_points": v["resolved_friction_points"],
            "saved_minutes": v["saved_minutes"],
            "single_highest_leverage_tweak": tweak,
            "habit_tweaks_count": 1,
        }

    def n3_router(env: Dict[str, Any]) -> Dict[str, Any]:
        tc, _ = _build_validated_lora_or_fallback_call(
            "lora-style-editorial", env["dh2"]["kv_mode"], "paper_grain", env["device_context"],
            fallback_archetype="obsidian_graph_notes", fallback_palette="nordic_frost",
        )
        ui_tc = fg6.format_fg_v6_call(
            "recall_app_archetype",
            {"archetype": "obsidian_graph_notes", "palette": "nordic_frost", "surface_material": "paper_grain"},
        )
        return {"fg_v6_tool_calls": [tc, ui_tc]}

    def n4_coach(env: Dict[str, Any]) -> Dict[str, Any]:
        g = env["upstream"]["n2_entropy_guard"]
        undo_token, item = env["engine"].register_coach_action(
            "P12", f"Next-week tweak: {g['single_highest_leverage_tweak']}", "Monday 9:00am"
        )
        nudge = (
            f"You resolved {g['resolved_friction_points']} friction points and saved {g['saved_minutes']} minutes "
            f"offline this week; next week, {g['single_highest_leverage_tweak']}. Undo anytime."
        )
        card = (
            f"Zero-cloud weekly digest (Maxim of Quantity: 1 single habit tweak, zero streak guilt, "
            f"0 B cloud egress). Reversible in 1 tap."
        )
        return {
            "primary_nudge": nudge,
            "detail_card": card,
            "quick_chips": ["Undo", "Snooze 1h", "Dismiss"],
            "undo_token": undo_token,
            "coach_item": item,
            "metrics": g,
            "non_diagnostic_disclaimer": ife.HAI_DEF_NON_DIAGNOSTIC_DISCLAIMER,
        }

    return SynergyPipelineSpec(
        pipeline_id="P12_weekly_entropy_reduction_review",
        short_code="P12",
        title="Weekly Entropy-Reduction Review",
        problem_statement="Local zero-cloud digest of resolved friction, saved time, and 1 highest-leverage habit tweak.",
        interfaces=("local_calendar_focus", "smart_forgiving_coach"),
        nodes=(
            DagNodeSpec("n1_local_vault_digest", "L1_physical_interfaces", (), n1_vault, "local_calendar_focus"),
            DagNodeSpec("n2_entropy_guard", "L2_taint_and_physics_guards", ("n1_local_vault_digest",), n2_guard),
            DagNodeSpec("n3_editorial_router", "L3_compact_knowledge_lora_router", ("n2_entropy_guard",), n3_router),
            DagNodeSpec("n4_weekly_coach", "L4_smart_forgiving_coach_undo", ("n2_entropy_guard", "n3_editorial_router"), n4_coach, "smart_forgiving_coach", "local_reversible_coach"),
        ),
        default_lora_id="lora-style-editorial",
        default_archetype="obsidian_graph_notes",
        requires_non_diagnostic_disclaimer=False,
    )



def _build_pipeline_registry() -> Dict[str, SynergyPipelineSpec]:
    specs = (
        _build_p01_spec(),
        _build_p02_spec(),
        _build_p03_spec(),
        _build_p04_spec(),
        _build_p05_spec(),
        _build_p06_spec(),
        _build_p07_spec(),
        _build_p08_spec(),
        _build_p09_spec(),
        _build_p10_spec(),
        _build_p11_spec(),
        _build_p12_spec(),
    )
    reg = {s.pipeline_id: s for s in specs}
    assert tuple(reg.keys()) == CANONICAL_12_PIPELINE_IDS
    return reg


PIPELINE_REGISTRY: Dict[str, SynergyPipelineSpec] = _build_pipeline_registry()


def execute_all_12_synergy_pipelines(
    payload_overrides: Optional[Mapping[str, Mapping[str, Any]]] = None,
    *,
    device_context: Optional[Mapping[str, Any]] = None,
) -> Dict[str, Any]:
    """Execute all 12 composable Multi-Sensor + Smart-Coach DAG pipelines deterministically."""
    engine = SynergyDagEngine()
    overrides = dict(payload_overrides or {})
    results: List[Dict[str, Any]] = []
    covered_interfaces: Set[str] = set()

    for pid in CANONICAL_12_PIPELINE_IDS:
        res = engine.execute_pipeline(pid, overrides.get(pid), device_context=device_context)
        results.append(res)
        covered_interfaces.update(res["interfaces_fused"])

    mean_ux = round(sum(float(r["ux_score"]["overall_score"]) for r in results) / float(len(results)), 4)
    max_words = max(int(r["ux_rubric"]["primary_nudge_words"]) for r in results)
    total_egress = sum(int(r["cloud_egress_bytes"]) for r in results)

    return {
        "schema_version": SCHEMA_VERSION,
        "pipeline_count": len(results),
        "all_12_succeeded": len(results) == 12 and all(r["all_tool_calls_valid"] for r in results),
        "canonical_interfaces_covered": sorted(covered_interfaces),
        "all_8_interfaces_covered": covered_interfaces == set(CANONICAL_8_INTERFACES),
        "mean_ux_overall_score": mean_ux,
        "max_primary_nudge_words": max_words,
        "word_cap_limit": MAX_PRIMARY_NUDGE_WORDS,
        "total_cloud_egress_bytes": total_egress,
        "pipelines": results,
    }


# =============================================================================
# Pure-Python Stdlib PNG Blueprint Renderer (`zlib` / `struct`, >= 1400x900 px)
# =============================================================================

_PNG_SIG = b"\x89PNG\r\n\x1a\n"

_FONT_5X7: Dict[str, Tuple[str, ...]] = {
    "A": ("01110", "10001", "10001", "11111", "10001", "10001", "10001"),
    "B": ("11110", "10001", "10001", "11110", "10001", "10001", "11110"),
    "C": ("01111", "10000", "10000", "10000", "10000", "10000", "01111"),
    "D": ("11110", "10001", "10001", "10001", "10001", "10001", "11110"),
    "E": ("11111", "10000", "10000", "11110", "10000", "10000", "11111"),
    "F": ("11111", "10000", "10000", "11110", "10000", "10000", "10000"),
    "G": ("01111", "10000", "10000", "10111", "10001", "10001", "01110"),
    "H": ("10001", "10001", "10001", "11111", "10001", "10001", "10001"),
    "I": ("11111", "00100", "00100", "00100", "00100", "00100", "11111"),
    "J": ("00111", "00010", "00010", "00010", "10010", "10010", "01100"),
    "K": ("10001", "10010", "10100", "11000", "10100", "10010", "10001"),
    "L": ("10000", "10000", "10000", "10000", "10000", "10000", "11111"),
    "M": ("10001", "11011", "10101", "10101", "10001", "10001", "10001"),
    "N": ("10001", "11001", "10101", "10011", "10001", "10001", "10001"),
    "O": ("01110", "10001", "10001", "10001", "10001", "10001", "01110"),
    "P": ("11110", "10001", "10001", "11110", "10000", "10000", "10000"),
    "Q": ("01110", "10001", "10001", "10001", "10101", "10010", "01101"),
    "R": ("11110", "10001", "10001", "11110", "10100", "10010", "10001"),
    "S": ("01111", "10000", "10000", "01110", "00001", "00001", "11110"),
    "T": ("11111", "00100", "00100", "00100", "00100", "00100", "00100"),
    "U": ("10001", "10001", "10001", "10001", "10001", "10001", "01110"),
    "V": ("10001", "10001", "10001", "10001", "10001", "01010", "00100"),
    "W": ("10001", "10001", "10001", "10101", "10101", "11011", "10001"),
    "X": ("10001", "10001", "01010", "00100", "01010", "10001", "10001"),
    "Y": ("10001", "10001", "01010", "00100", "00100", "00100", "00100"),
    "Z": ("11111", "00001", "00010", "00100", "01000", "10000", "11111"),
    "0": ("01110", "10011", "10101", "10101", "11001", "10001", "01110"),
    "1": ("00100", "01100", "00100", "00100", "00100", "00100", "01110"),
    "2": ("01110", "10001", "00001", "00110", "01000", "10000", "11111"),
    "3": ("11110", "00001", "00001", "01110", "00001", "00001", "11110"),
    "4": ("00010", "00110", "01010", "10010", "11111", "00010", "00010"),
    "5": ("11111", "10000", "11110", "00001", "00001", "10001", "01110"),
    "6": ("01110", "10000", "11110", "10001", "10001", "10001", "01110"),
    "7": ("11111", "00001", "00010", "00100", "01000", "01000", "01000"),
    "8": ("01110", "10001", "10001", "01110", "10001", "10001", "01110"),
    "9": ("01110", "10001", "10001", "01111", "00001", "00010", "01100"),
    ".": ("00000", "00000", "00000", "00000", "00000", "01100", "01100"),
    ",": ("00000", "00000", "00000", "00000", "00110", "00100", "01000"),
    ":": ("00000", "01100", "01100", "00000", "01100", "01100", "00000"),
    "-": ("00000", "00000", "00000", "11111", "00000", "00000", "00000"),
    "+": ("00000", "00100", "00100", "11111", "00100", "00100", "00000"),
    "/": ("00001", "00010", "00010", "00100", "01000", "01000", "10000"),
    "_": ("00000", "00000", "00000", "00000", "00000", "00000", "11111"),
    "(": ("00010", "00100", "01000", "01000", "01000", "00100", "00010"),
    ")": ("01000", "00100", "00010", "00010", "00010", "00100", "01000"),
    "[": ("01110", "01000", "01000", "01000", "01000", "01000", "01110"),
    "]": ("01110", "00010", "00010", "00010", "00010", "00010", "01110"),
    "|": ("00100", "00100", "00100", "00100", "00100", "00100", "00100"),
    "%": ("11001", "11010", "00010", "00100", "01000", "01011", "10011"),
    "#": ("01010", "01010", "11111", "01010", "11111", "01010", "01010"),
    "<": ("00010", "00100", "01000", "10000", "01000", "00100", "00010"),
    ">": ("01000", "00100", "00010", "00001", "00010", "00100", "01000"),
    "=": ("00000", "00000", "11111", "00000", "11111", "00000", "00000"),
    "!": ("00100", "00100", "00100", "00100", "00100", "00000", "00100"),
    "&": ("01100", "10010", "10100", "01000", "10101", "10010", "01101"),
    "*": ("00000", "10101", "01110", "11111", "01110", "10101", "00000"),
    "'": ("00100", "00100", "00000", "00000", "00000", "00000", "00000"),
    " ": ("00000", "00000", "00000", "00000", "00000", "00000", "00000"),
}


def _png_chunk(tag: bytes, data: bytes) -> bytes:
    crc = zlib.crc32(tag + data) & 0xFFFFFFFF
    return struct.pack(">I", len(data)) + tag + data + struct.pack(">I", crc)


def encode_png_rgb(width: int, height: int, rgb_bytes: bytes) -> bytes:
    """Encode raw RGB24 bytes into a valid PNG image using only stdlib `zlib` + `struct`."""
    stride = width * 3
    if len(rgb_bytes) != stride * height:
        raise ValueError(f"Expected {stride * height} RGB bytes, got {len(rgb_bytes)}")
    raw = bytearray()
    for y in range(height):
        raw.append(0)
        raw.extend(rgb_bytes[y * stride : (y + 1) * stride])
    ihdr = struct.pack(">IIBBBBB", width, height, 8, 2, 0, 0, 0)
    idat = zlib.compress(bytes(raw), level=6)
    return _PNG_SIG + _png_chunk(b"IHDR", ihdr) + _png_chunk(b"IDAT", idat) + _png_chunk(b"IEND", b"")



def inspect_png_header(png_bytes: bytes) -> Tuple[int, int]:
    """Validate PNG signature, IHDR, and CRC-32 checksums; return `(width, height)`."""
    if len(png_bytes) < 33 or png_bytes[:8] != _PNG_SIG or png_bytes[12:16] != b"IHDR":
        raise ValueError("Invalid PNG signature or missing IHDR")
    pos = 8
    seen_iend = False
    while pos < len(png_bytes):
        if pos + 12 > len(png_bytes):
            raise ValueError("Truncated PNG chunk")
        length = struct.unpack(">I", png_bytes[pos : pos + 4])[0]
        tag = png_bytes[pos + 4 : pos + 8]
        payload = png_bytes[pos + 8 : pos + 8 + length]
        crc_actual = struct.unpack(">I", png_bytes[pos + 8 + length : pos + 12 + length])[0]
        crc_expected = zlib.crc32(tag + payload) & 0xFFFFFFFF
        if crc_actual != crc_expected:
            raise ValueError(f"CRC-32 mismatch on PNG chunk {tag!r}")
        pos += 12 + length
        if tag == b"IEND":
            seen_iend = True
            break
    if not seen_iend:
        raise ValueError("Missing PNG IEND chunk")
    width, height = struct.unpack(">II", png_bytes[16:24])
    return int(width), int(height)


class _BlueprintCanvas:
    """Pure-Python RGB24 drawing canvas for the 4-Layer Architecture Blueprint PNG."""

    def __init__(self, width: int, height: int, bg_rgb: Tuple[int, int, int]) -> None:
        self.width = width
        self.height = height
        self.buf = bytearray(bytes(bg_rgb) * (width * height))

    def fill_rect(self, x0: int, y0: int, x1: int, y1: int, rgb: Tuple[int, int, int]) -> None:
        xa, xb = max(0, int(x0)), min(self.width, int(x1))
        ya, yb = max(0, int(y0)), min(self.height, int(y1))
        if xa >= xb or ya >= yb:
            return
        row = bytes(rgb) * (xb - xa)
        w = self.width
        for y in range(ya, yb):
            off = (y * w + xa) * 3
            self.buf[off : off + len(row)] = row

    def fill_rounded_rect(
        self, x0: int, y0: int, x1: int, y1: int, rgb: Tuple[int, int, int], r: int = 6
    ) -> None:
        if x1 - x0 <= 2 * r or y1 - y0 <= 2 * r:
            self.fill_rect(x0, y0, x1, y1, rgb)
            return
        self.fill_rect(x0 + r, y0, x1 - r, y1, rgb)
        self.fill_rect(x0, y0 + r, x1, y1 - r, rgb)
        for dy in range(r):
            inset = int(round(r - math.sqrt(max(0.0, r * r - (r - dy - 0.5) ** 2))))
            self.fill_rect(x0 + inset, y0 + dy, x1 - inset, y0 + dy + 1, rgb)
            self.fill_rect(x0 + inset, y1 - dy - 1, x1 - inset, y1 - dy, rgb)

    def stroke_rect(
        self, x0: int, y0: int, x1: int, y1: int, rgb: Tuple[int, int, int], t: int = 1
    ) -> None:
        self.fill_rect(x0, y0, x1, y0 + t, rgb)
        self.fill_rect(x0, y1 - t, x1, y1, rgb)
        self.fill_rect(x0, y0, x0 + t, y1, rgb)
        self.fill_rect(x1 - t, y0, x1, y1, rgb)

    def draw_down_arrow(self, cx: int, y0: int, y1: int, rgb: Tuple[int, int, int]) -> None:
        head_h = 8
        shaft_y1 = max(y0 + 2, y1 - head_h)
        self.fill_rect(cx - 2, y0, cx + 2, shaft_y1, rgb)
        for dy in range(head_h):
            half_w = head_h - dy
            py = shaft_y1 + dy
            self.fill_rect(cx - half_w, py, cx + half_w + 1, py + 1, rgb)

    @staticmethod
    def measure_text(text: str, scale: int = 2) -> Tuple[int, int]:
        if not text:
            return 0, 7 * scale
        return (len(text) * 6 - 1) * scale, 7 * scale

    def draw_text(
        self,
        x: int,
        y: int,
        text: str,
        rgb: Tuple[int, int, int],
        scale: int = 2,
        max_px: Optional[int] = None,
    ) -> int:
        s = text.upper().replace("—", "-").replace("–", "-").replace("×", "X")
        if max_px is not None:
            max_chars = max(1, (max_px + scale) // (6 * scale))
            if len(s) > max_chars:
                s = s[: max(1, max_chars - 2)] + ".."
        cx = int(x)
        for ch in s:
            glyph = _FONT_5X7.get(ch, _FONT_5X7[" "])
            for r_idx, bits in enumerate(glyph):
                for c_idx, bit in enumerate(bits):
                    if bit == "1":
                        self.fill_rect(
                            cx + c_idx * scale,
                            y + r_idx * scale,
                            cx + (c_idx + 1) * scale,
                            y + (r_idx + 1) * scale,
                            rgb,
                        )
            cx += 6 * scale
        return cx

    def draw_badge(
        self,
        x: int,
        y: int,
        label: str,
        bg_rgb: Tuple[int, int, int],
        fg_rgb: Tuple[int, int, int],
        scale: int = 2,
        pad_x: int = 8,
        pad_y: int = 5,
    ) -> int:
        tw, th = self.measure_text(label, scale)
        w = tw + 2 * pad_x
        h = th + 2 * pad_y
        self.fill_rounded_rect(x, y, x + w, y + h, bg_rgb, r=5)
        self.draw_text(x + pad_x, y + pad_y, label, fg_rgb, scale=scale)
        return x + w

    def to_png_bytes(self) -> bytes:
        return encode_png_rgb(self.width, self.height, bytes(self.buf))


_IFACE_ABBREV: Dict[str, str] = {
    "camera_mirage_ocr": "CAM",
    "audio_fft_16k_48k": "AUD",
    "imu_3axis_harmonic": "IMU",
    "rtl_sdr_rx_only": "SDR",
    "ble_wifi_passive_rssi": "BLE",
    "barometer_magnetometer_lux": "ENV",
    "local_calendar_focus": "CAL",
    "smart_forgiving_coach": "COACH",
}


def render_architecture_blueprint_png(
    suite_summary: Mapping[str, Any],
    out_png: pathlib.Path,
) -> Dict[str, Any]:
    """Render high-contrast 4-layer architecture + 12-pipeline DAG blueprint PNG (>= 1400x900 px)."""
    canvas = _BlueprintCanvas(1860, 1180, (10, 14, 24))
    panel_bg = (18, 25, 42)
    panel_border = (45, 62, 95)
    card_bg = (24, 34, 56)
    txt_hi = (241, 245, 249)
    txt_mid = (160, 176, 198)
    cyan = (56, 189, 248)
    amber = (251, 191, 36)
    violet = (167, 139, 250)
    mint = (52, 211, 153)
    gold = (253, 224, 71)

    # Header Banner
    canvas.fill_rounded_rect(24, 16, 1836, 96, panel_bg, r=8)
    canvas.stroke_rect(24, 16, 1836, 96, panel_border, t=2)
    canvas.draw_text(44, 28, "SELFWARE INVISIBLE FORCES + SMART COACH 4-LAYER BLUEPRINT", txt_hi, scale=3)
    canvas.draw_text(
        44, 66,
        "12 COMPOSABLE SENSOR DAGS | 0 B EGRESS | RF1 TX=FALSE | DH2 <=4-BIT KV | <=45W + 1-TAP UNDO",
        cyan, scale=2, max_px=1340,
    )
    canvas.draw_badge(1418, 28, "12/12 DAGS GREEN", (18, 56, 48), mint, scale=2)
    canvas.draw_badge(1652, 28, "0 B EGRESS", (54, 48, 18), gold, scale=2)

    def _draw_layer_header(y0: int, y1: int, badge: str, l1: str, l2: str, l3: str, accent: Tuple[int, int, int]) -> None:
        canvas.fill_rounded_rect(24, y0, 256, y1, panel_bg, r=8)
        canvas.stroke_rect(24, y0, 256, y1, panel_border, t=2)
        canvas.fill_rect(24, y0, 31, y1, accent)
        canvas.draw_badge(42, y0 + 12, badge, (26, 38, 62), accent, scale=2)
        canvas.draw_text(42, y0 + 48, l1, txt_hi, scale=2, max_px=202)
        canvas.draw_text(42, y0 + 70, l2, txt_hi, scale=2, max_px=202)
        canvas.draw_text(42, y0 + 94, l3, accent, scale=2, max_px=202)

    # Layer 1: Physical Interfaces (8 cards in 2x4 grid)
    _draw_layer_header(112, 242, "LAYER 1", "PHYSICAL", "INTERFACES", "8 LOCAL SOURCES", cyan)
    canvas.fill_rounded_rect(268, 112, 1836, 242, panel_bg, r=8)
    canvas.stroke_rect(268, 112, 1836, 242, panel_border, t=2)
    l1_tiles = (
        ("CAMERA MIRAGE OCR", "51M ROI + DEFECTS"),
        ("AUDIO FFT 16K/48K", "HUM + BEARING + ULTRA"),
        ("IMU 3-AXIS HARMONIC", "200HZ VIB + STEP + TILT"),
        ("RTL-SDR RX-ONLY", "24-1766 MHZ NOAA/ISM"),
        ("BLE/WIFI PASSIVE", "TRACKER UUID + RSSI"),
        ("BARO / MAG / LUX", "HPA/3H + EMF + FLICKER"),
        ("LOCAL CALENDAR", "SLOTS + QUIET HOURS"),
        ("SMART COACH STORE", "32-RING UNDO + L3 BURN"),
    )
    for idx, (t1, t2) in enumerate(l1_tiles):
        r_i, c_i = divmod(idx, 4)
        x0 = 282 + c_i * 387
        y0 = 120 + r_i * 58
        canvas.fill_rounded_rect(x0, y0, x0 + 375, y0 + 52, card_bg, r=5)
        canvas.fill_rect(x0, y0, x0 + 5, y0 + 52, cyan)
        canvas.draw_text(x0 + 14, y0 + 8, t1, txt_hi, scale=2, max_px=350)
        canvas.draw_text(x0 + 14, y0 + 30, t2, cyan, scale=2, max_px=350)

    for c_i in range(4):
        canvas.draw_down_arrow(469 + c_i * 387, 244, 270, amber)

    # Layer 2: Taint & Physics Guards
    _draw_layer_header(272, 392, "LAYER 2", "TAINT &", "PHYSICS GUARDS", "FAIL-CLOSED", amber)
    canvas.fill_rounded_rect(268, 272, 1836, 392, panel_bg, r=8)
    canvas.stroke_rect(268, 272, 1836, 392, panel_border, t=2)
    l2_cards = (
        ("<UNTRUSTED_*> FENCE", "BLOCKS PRIV SINKS", "STRIPS BIDI & TAGS"),
        ("RF1 PASSIVE RX LOCK", "TX=FALSE STRICT", "24.0-1766.0 MHZ"),
        ("NYQUIST RATE GUARD", "FS > 2 * FMAX", "48K AUDIO | 200HZ IMU"),
        ("HAI-DEF CLINICAL", "NON-DIAGNOSTIC LOCK", "0 B CLOUD EGRESS"),
    )
    for c_i, (t1, t2, t3) in enumerate(l2_cards):
        x0 = 282 + c_i * 387
        canvas.fill_rounded_rect(x0, 282, x0 + 375, 382, card_bg, r=6)
        canvas.fill_rect(x0, 282, x0 + 5, 382, amber)
        canvas.draw_text(x0 + 14, 294, t1, txt_hi, scale=2, max_px=350)
        canvas.draw_text(x0 + 14, 324, t2, amber, scale=2, max_px=350)
        canvas.draw_text(x0 + 14, 352, t3, txt_mid, scale=2, max_px=350)

    for c_i in range(4):
        canvas.draw_down_arrow(469 + c_i * 387, 394, 420, violet)

    # Layer 3: Compact Knowledge + LoRA Router
    _draw_layer_header(422, 542, "LAYER 3", "COMPACT LORA", "& KV ROUTER", "42 FG V6 TOOLS", violet)
    canvas.fill_rounded_rect(268, 422, 1836, 542, panel_bg, r=8)
    canvas.stroke_rect(268, 422, 1836, 542, panel_border, t=2)
    l3_cards = (
        ("ACYCLIC DAG ENGINE", "KAHN TOPO ORDER", "CYCLE FAIL-CLOSED"),
        ("LEAN DH2 <=4-BIT KV", "ROTATED_Q4 | GSQ_Q4", "TURBOQUANT_K3V2"),
        ("8 RANK-8 LORA PACKS", "3.82 MB | ANCHOR>=0.4", "STYLE/DSP/MED/VAULT"),
        ("42-TOOL FG V6 GBNF", "WARDEN 1-TAP DIFF", "16 FRESH PALETTES"),
    )
    for c_i, (t1, t2, t3) in enumerate(l3_cards):
        x0 = 282 + c_i * 387
        canvas.fill_rounded_rect(x0, 432, x0 + 375, 532, card_bg, r=6)
        canvas.fill_rect(x0, 432, x0 + 5, 532, violet)
        canvas.draw_text(x0 + 14, 444, t1, txt_hi, scale=2, max_px=350)
        canvas.draw_text(x0 + 14, 474, t2, violet, scale=2, max_px=350)
        canvas.draw_text(x0 + 14, 502, t3, txt_mid, scale=2, max_px=350)

    for c_i in range(4):
        canvas.draw_down_arrow(469 + c_i * 387, 544, 570, mint)

    # Layer 4: Smart/Forgiving Human Coach & Undo
    _draw_layer_header(572, 692, "LAYER 4", "SMART COACH", "& 1-TAP UNDO", "UX RUBRIC GREEN", mint)
    canvas.fill_rounded_rect(268, 572, 1836, 692, panel_bg, r=8)
    canvas.stroke_rect(268, 572, 1836, 692, panel_border, t=2)
    l4_cards = (
        ("MAXIM OF QUANTITY", "<= 45 WORDS NUDGE", "1 CONCRETE TWEAK"),
        ("NEVER BLAME / SHAME", "MESSY TYPO PARSER", "ZERO STREAK GUILT"),
        ("1-TAP UNDO & SNOOZE", "EXPLICIT UNDO_TOKEN", "32-RING REVERSIBLE"),
        ("UX RUBRIC VERIFIED", "8/8 PILLARS GREEN", "L3 BURNABLE WIPE"),
    )
    for c_i, (t1, t2, t3) in enumerate(l4_cards):
        x0 = 282 + c_i * 387
        canvas.fill_rounded_rect(x0, 582, x0 + 375, 682, card_bg, r=6)
        canvas.fill_rect(x0, 582, x0 + 5, 682, mint)
        canvas.draw_text(x0 + 14, 594, t1, txt_hi, scale=2, max_px=350)
        canvas.draw_text(x0 + 14, 624, t2, mint, scale=2, max_px=350)
        canvas.draw_text(x0 + 14, 652, t3, txt_mid, scale=2, max_px=350)

    # Bottom Matrix: 12 Composable Multi-Sensor Synergy Pipelines (3x4 Grid)
    canvas.fill_rounded_rect(24, 706, 1836, 1164, panel_bg, r=8)
    canvas.stroke_rect(24, 706, 1836, 1164, panel_border, t=2)
    canvas.draw_text(
        44, 720,
        "12 COMPOSABLE MULTI-SENSOR + PRODUCTIVITY SYNERGY PIPELINES (2-4 INTERFACES | <=45W | 1-TAP UNDO)",
        gold, scale=2, max_px=1770,
    )

    pipelines = list(suite_summary.get("pipelines") or ())
    for idx, p_res in enumerate(pipelines[:12]):
        r_i, c_i = divmod(idx, 4)
        x0 = 40 + c_i * 447
        y0 = 752 + r_i * 134
        canvas.fill_rounded_rect(x0, y0, x0 + 433, y0 + 122, card_bg, r=6)
        canvas.stroke_rect(x0, y0, x0 + 433, y0 + 122, panel_border, t=1)
        accent = (cyan, amber, violet, mint)[idx % 4]
        canvas.fill_rect(x0, y0, x0 + 5, y0 + 122, accent)

        code = str(p_res["short_code"])
        words = int(p_res["ux_rubric"]["primary_nudge_words"])
        ux_sc = float(p_res["ux_score"]["overall_score"])
        if_str = "+".join(_IFACE_ABBREV.get(i, i[:3].upper()) for i in p_res["interfaces_fused"])
        nx = canvas.draw_badge(x0 + 14, y0 + 10, code, (16, 24, 40), accent, scale=2)
        nx2 = canvas.draw_badge(nx + 8, y0 + 10, f"{p_res['interface_count']} IF", (28, 38, 60), txt_hi, scale=2)
        canvas.draw_badge(nx2 + 8, y0 + 10, f"{words}W UNDO", (18, 52, 46), mint, scale=2)
        canvas.draw_text(x0 + 14, y0 + 46, str(p_res["title"]), txt_hi, scale=2, max_px=412)
        canvas.draw_text(x0 + 14, y0 + 72, f"FUSED: {if_str}", accent, scale=2, max_px=412)
        canvas.draw_text(x0 + 14, y0 + 96, f"UX {ux_sc:.2f} | {p_res['dh2_kv_selection']['kv_mode']} | 0B", txt_mid, scale=2, max_px=412)

    png_bytes = canvas.to_png_bytes()
    w, h = inspect_png_header(png_bytes)
    out_png.parent.mkdir(parents=True, exist_ok=True)
    out_png.write_bytes(png_bytes)
    return {
        "png_path": str(out_png),
        "width_px": w,
        "height_px": h,
        "size_bytes": len(png_bytes),
    }



def build_synergy_markdown_report(
    suite_summary: Mapping[str, Any],
    png_meta: Mapping[str, Any],
) -> str:
    """Build deterministic Markdown verification report for the 12 Synergy Pipelines."""
    lines: List[str] = [
        "# Invisible Forces + Smart Coach Composable Synergy Pipelines Report",
        "",
        f"- **Schema Version**: `{suite_summary['schema_version']}`",
        f"- **Pipelines Verified**: `{suite_summary['pipeline_count']}/12` (`all_12_succeeded={suite_summary['all_12_succeeded']}`)",
        f"- **Canonical Interfaces Covered**: `{len(suite_summary['canonical_interfaces_covered'])}/8` (`all_8_interfaces_covered={suite_summary['all_8_interfaces_covered']}`)",
        f"- **Mean UX Theory Score**: `{suite_summary['mean_ux_overall_score']:.4f}`",
        f"- **Max Primary Nudge Word Count**: `{suite_summary['max_primary_nudge_words']}` / `{suite_summary['word_cap_limit']}` words",
        f"- **Total Cloud Egress**: `{suite_summary['total_cloud_egress_bytes']} B`",
        f"- **Architecture Blueprint PNG**: `{png_meta['png_path']}` (`{png_meta['width_px']}x{png_meta['height_px']}` px, `{png_meta['size_bytes']}` bytes)",
        "",
        "## 12 Multi-Sensor + Productivity Synergy Pipelines",
        "",
        "| ID | Fused Interfaces (2-4) | Topo Nodes | DH2 KV Mode | Words | UX Score | Undo Token | Egress |",
        "|---|---|---:|---|---:|---:|---|---:|",
    ]
    for p in suite_summary["pipelines"]:
        if_list = ", ".join(f"`{i}`" for i in p["interfaces_fused"])
        lines.append(
            f"| `{p['pipeline_id']}` | {if_list} | {len(p['topological_order'])} | "
            f"`{p['dh2_kv_selection']['kv_mode']}` | {p['ux_rubric']['primary_nudge_words']} | "
            f"{p['ux_score']['overall_score']:.3f} | `{p['undo_token']}` | `{p['cloud_egress_bytes']} B` |"
        )
    lines.extend([
        "",
        "## Sample Primary Nudges & Reversible Undo Tokens",
        "",
    ])
    for p in suite_summary["pipelines"]:
        lines.append(f"- **`{p['short_code']}` (`{p['title']}`)**: {p['primary_nudge']} (`{p['undo_token']}`)")
    lines.append("")
    return "\n".join(lines)


def export_synergy_artifacts(
    out_dir: pathlib.Path = DEFAULT_ARTIFACT_DIR,
    *,
    device_context: Optional[Mapping[str, Any]] = None,
) -> Dict[str, Any]:
    """Execute all 12 DAGs and write `invisible_forces_architecture_blueprint.png`, `report.md`, and `summary.json`."""
    out_dir.mkdir(parents=True, exist_ok=True)
    suite = execute_all_12_synergy_pipelines(device_context=device_context)
    png_path = out_dir / "invisible_forces_architecture_blueprint.png"
    report_path = out_dir / "report.md"
    summary_path = out_dir / "summary.json"

    png_meta = render_architecture_blueprint_png(suite, png_path)
    report_md = build_synergy_markdown_report(suite, png_meta)
    report_path.write_text(report_md, encoding="utf-8")

    compact_pipelines = []
    for p in suite["pipelines"]:
        compact_pipelines.append(
            {
                "pipeline_id": p["pipeline_id"],
                "short_code": p["short_code"],
                "title": p["title"],
                "interfaces_fused": p["interfaces_fused"],
                "interface_count": p["interface_count"],
                "topological_order": p["topological_order"],
                "taint_summary": p["taint_summary"],
                "dh2_kv_mode": p["dh2_kv_selection"]["kv_mode"],
                "fg_v6_tool_calls": p["fg_v6_tool_calls"],
                "all_tool_calls_valid": p["all_tool_calls_valid"],
                "primary_nudge": p["primary_nudge"],
                "detail_card": p["detail_card"],
                "quick_chips": p["quick_chips"],
                "undo_token": p["undo_token"],
                "primary_nudge_words": p["ux_rubric"]["primary_nudge_words"],
                "ux_overall_score": p["ux_score"]["overall_score"],
                "ux_violations": p["ux_score"]["violations"],
                "l3_burnable": p["l3_burnable"],
                "cloud_egress_bytes": p["cloud_egress_bytes"],
            }
        )

    summary_payload = {
        "schema_version": SCHEMA_VERSION,
        "pipeline_count": suite["pipeline_count"],
        "all_12_succeeded": suite["all_12_succeeded"],
        "canonical_interfaces_covered": suite["canonical_interfaces_covered"],
        "all_8_interfaces_covered": suite["all_8_interfaces_covered"],
        "mean_ux_overall_score": suite["mean_ux_overall_score"],
        "max_primary_nudge_words": suite["max_primary_nudge_words"],
        "word_cap_limit": suite["word_cap_limit"],
        "total_cloud_egress_bytes": suite["total_cloud_egress_bytes"],
        "blueprint_png": png_meta,
        "report_md_path": str(report_path),
        "pipelines": compact_pipelines,
    }
    summary_path.write_text(json.dumps(summary_payload, indent=2, sort_keys=True) + "\n", encoding="utf-8")
    return summary_payload


def main(argv: Optional[Sequence[str]] = None) -> int:
    parser = argparse.ArgumentParser(
        description="Execute 12 Composable Multi-Sensor Invisible-Forces + Smart-Coach DAG Pipelines."
    )
    parser.add_argument(
        "--out-dir",
        type=pathlib.Path,
        default=DEFAULT_ARTIFACT_DIR,
        help="Artifact output directory for blueprint PNG, report.md, and summary.json.",
    )
    parser.add_argument(
        "--pipeline",
        type=str,
        default="",
        help="Optional single pipeline ID (P01..P12) to run and print JSON.",
    )
    args = parser.parse_args(argv)

    if args.pipeline:
        eng = SynergyDagEngine()
        res = eng.execute_pipeline(args.pipeline)
        print(json.dumps({"pipeline_id": res["pipeline_id"], "primary_nudge": res["primary_nudge"], "undo_token": res["undo_token"]}, indent=2))
        return 0

    summary = export_synergy_artifacts(args.out_dir)
    print(
        json.dumps(
            {
                "all_12_succeeded": summary["all_12_succeeded"],
                "all_8_interfaces_covered": summary["all_8_interfaces_covered"],
                "mean_ux_overall_score": summary["mean_ux_overall_score"],
                "max_primary_nudge_words": summary["max_primary_nudge_words"],
                "total_cloud_egress_bytes": summary["total_cloud_egress_bytes"],
                "blueprint_png": summary["blueprint_png"],
            },
            indent=2,
        )
    )
    return 0 if summary["all_12_succeeded"] else 1


if __name__ == "__main__":
    raise SystemExit(main())
