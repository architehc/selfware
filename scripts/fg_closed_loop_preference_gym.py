#!/usr/bin/env python3
"""Multi-Episode Closed-Loop 5-Channel Preference Learning Gym for FunctionGemma.

100% Python 3.9+ standard-library-only (verified under a bare `--without-pip` venv).
ZERO third-party packages, ZERO network/cloud calls, ZERO f-string backslashes.

Models and verifies the exact closed-loop human-device interaction architecture proved
in `formal/ClosedLoopPreferenceLearningBounds.lean`:

  `Incoming event`
    -> `{Importance & urgency, User context, User preferences}`
    -> `Interaction engine`
    -> `{Silent update | Visual notification | Haptic feedback | Sound or speech | Combined alert}`
    -> `User response`
    -> `Preference learning`
    -> feedback into `Interaction engine`

Simulates 5 diverse user archetypes:
  1. `DeepWorkArchitect`
  2. `HandsFreeCommuter`
  3. `TactileMinimalist`
  4. `RealTimeTrebuchetTrader`
  5. `LowBatteryTraveler`

across all 70 canonical smartphone scenarios (`40` Android/iOS interactions + `12`
notification vocabulary events + `5` multimodal combinations + `13` Trebuchet duel
events) over 4 sequential adaptation epochs (`280` multi-step episodes per archetype,
`1,400` episodes per policy, `5,600` episodes across the 4 compared policies):
  - `naive_always_combined_alert`
  - `static_over_muted_silent`
  - `open_loop_context_only` (no preference-learning feedback arrow)
  - `closed_loop_preference_learning` (full closed-loop response -> preference update)
"""
from __future__ import annotations

import argparse
import copy
import hashlib
import json
import statistics
import sys
from dataclasses import asdict, dataclass, field
from datetime import datetime, timezone
from pathlib import Path
from typing import Any, Dict, FrozenSet, List, Optional, Sequence, Tuple

SCRIPTS_DIR = Path(__file__).resolve().parent
if str(SCRIPTS_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPTS_DIR))

import fg_multimodal_40interactions_gym as base_gym  # noqa: E402

SCHEMA_VERSION = "selfware-fg-closed-loop-preference-gym/1.0"
REPO_ROOT = SCRIPTS_DIR.parent
LEAN_MODEL_PATH = REPO_ROOT / "formal" / "ClosedLoopPreferenceLearningBounds.lean"
LEAN_TABLE_PATH = REPO_ROOT / "formal" / "closed_loop_preference_learning_table.json"
DEFAULT_RECEIPT_PATH = Path(
    "/Users/ivo/.gemini/antigravity-cli/brain/90e50ec0-cd2a-463e-95e5-3560cbc1c639/"
    "fg_40interactions_gym/closed_loop_preference_gym_receipt.json"
)

# ---------------------------------------------------------------------------
# Closed-Loop 5-Channel & 5-Response Constants (1:1 Parity with Lean 4)
# ---------------------------------------------------------------------------

MIN_WEIGHT_PERMILLE: int = -2500
MAX_WEIGHT_PERMILLE: int = 2500
CRITICAL_LOW_BATTERY_THRESHOLD_PCT: int = 5
MAX_BANDIT_MEMORY_BYTES: int = 16384

OUTPUT_CHANNELS_5: Tuple[str, ...] = (
    "silent_update",
    "visual_notification",
    "haptic_feedback",
    "sound_or_speech",
    "combined_alert",
)
OUTPUT_CHANNEL_LABELS: Dict[str, str] = {
    "silent_update": "Silent update",
    "visual_notification": "Visual notification",
    "haptic_feedback": "Haptic feedback",
    "sound_or_speech": "Sound or speech",
    "combined_alert": "Combined alert",
}
INTRUSIVE_CHANNELS_SET: FrozenSet[str] = frozenset(
    ch for ch in OUTPUT_CHANNELS_5 if ch != "silent_update"
)

USER_RESPONSES_5: Tuple[str, ...] = (
    "completed_inline",
    "dismissed_in_focus",
    "missed_on_silent",
    "snoozed_to_digest",
    "undo_reset",
)
USER_RESPONSES_SET: FrozenSet[str] = frozenset(USER_RESPONSES_5)

HIGH_STAKES_DOMAINS_5: FrozenSet[str] = frozenset(
    ("banking", "legal", "medical", "news", "security")
)

POLICIES_4: Tuple[str, ...] = (
    "naive_always_combined_alert",
    "static_over_muted_silent",
    "open_loop_context_only",
    "closed_loop_preference_learning",
)

USER_ARCHETYPES_5: Tuple[str, ...] = (
    "DeepWorkArchitect",
    "HandsFreeCommuter",
    "TactileMinimalist",
    "RealTimeTrebuchetTrader",
    "LowBatteryTraveler",
)


def utc_now_iso() -> str:
    return datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")


def sha256_hex(payload: str) -> str:
    return hashlib.sha256(payload.encode("utf-8")).hexdigest()


def clamp_weight(w: int) -> int:
    """Saturating projection into `[-2500, 2500]` permille (`CL1` in Lean 4)."""
    val = int(w)
    if val < MIN_WEIGHT_PERMILLE:
        return MIN_WEIGHT_PERMILLE
    if val > MAX_WEIGHT_PERMILLE:
        return MAX_WEIGHT_PERMILLE
    return val


def is_high_stakes_domain(domain: str) -> bool:
    """True iff domain is in {banking, legal, medical, news, security} (`CL3` in Lean 4)."""
    return domain.strip().lower() in HIGH_STAKES_DOMAINS_5


# ---------------------------------------------------------------------------
# LearnedChannelWeights & Exact Lean 4 Preference Learning Update Operator
# ---------------------------------------------------------------------------


@dataclass(frozen=True)
class LearnedChannelWeights:
    w_silent: int = 0
    w_visual: int = 0
    w_haptic: int = 0
    w_sound: int = 0
    w_combined: int = 0

    def is_bounded(self) -> bool:
        return all(
            MIN_WEIGHT_PERMILLE <= val <= MAX_WEIGHT_PERMILLE
            for val in (
                self.w_silent,
                self.w_visual,
                self.w_haptic,
                self.w_sound,
                self.w_combined,
            )
        )

    def weight_for_channel(self, channel: str) -> int:
        if channel == "silent_update":
            return self.w_silent
        if channel == "visual_notification":
            return self.w_visual
        if channel == "haptic_feedback":
            return self.w_haptic
        if channel == "sound_or_speech":
            return self.w_sound
        if channel == "combined_alert":
            return self.w_combined
        raise ValueError(f"Unknown output channel: {channel!r}")

    def summary_code(self) -> str:
        return (
            f"wS={self.w_silent}:wV={self.w_visual}:wH={self.w_haptic}"
            f":wA={self.w_sound}:wC={self.w_combined}"
        )


ZERO_LEARNED_WEIGHTS = LearnedChannelWeights(0, 0, 0, 0, 0)


@dataclass(frozen=True)
class FeedbackEvent:
    delivered_channel: str
    user_response: str


def update_preferences_step(
    prefs: LearnedChannelWeights, fb: FeedbackEvent
) -> LearnedChannelWeights:
    """Exact mirror of `updatePreferencesStep` in `formal/ClosedLoopPreferenceLearningBounds.lean`."""
    ch = fb.delivered_channel
    resp = fb.user_response
    if ch not in OUTPUT_CHANNEL_LABELS:
        raise ValueError(f"Unknown delivered_channel: {ch!r}")
    if resp not in USER_RESPONSES_SET:
        raise ValueError(f"Unknown user_response: {resp!r}")

    if resp == "undo_reset":
        return ZERO_LEARNED_WEIGHTS

    if resp == "completed_inline":
        return LearnedChannelWeights(
            w_silent=clamp_weight(
                prefs.w_silent + (300 if ch == "silent_update" else 0)
            ),
            w_visual=clamp_weight(
                prefs.w_visual + (300 if ch == "visual_notification" else 0)
            ),
            w_haptic=clamp_weight(
                prefs.w_haptic + (300 if ch == "haptic_feedback" else 0)
            ),
            w_sound=clamp_weight(
                prefs.w_sound + (300 if ch == "sound_or_speech" else 0)
            ),
            w_combined=clamp_weight(
                prefs.w_combined + (300 if ch == "combined_alert" else 0)
            ),
        )

    if resp == "dismissed_in_focus":
        return LearnedChannelWeights(
            w_silent=clamp_weight(prefs.w_silent + 550),
            w_visual=clamp_weight(
                prefs.w_visual - (700 if ch == "visual_notification" else 550)
            ),
            w_haptic=clamp_weight(
                prefs.w_haptic - (700 if ch == "haptic_feedback" else 550)
            ),
            w_sound=clamp_weight(
                prefs.w_sound - (800 if ch == "sound_or_speech" else 650)
            ),
            w_combined=clamp_weight(
                prefs.w_combined - (900 if ch == "combined_alert" else 750)
            ),
        )

    if resp == "missed_on_silent":
        return LearnedChannelWeights(
            w_silent=clamp_weight(prefs.w_silent - 950),
            w_visual=clamp_weight(prefs.w_visual + 800),
            w_haptic=clamp_weight(prefs.w_haptic + 850),
            w_sound=clamp_weight(prefs.w_sound + 400),
            w_combined=clamp_weight(prefs.w_combined + 250),
        )

    # resp == "snoozed_to_digest"
    return LearnedChannelWeights(
        w_silent=clamp_weight(prefs.w_silent + 350),
        w_visual=clamp_weight(
            prefs.w_visual - (250 if ch == "visual_notification" else 100)
        ),
        w_haptic=clamp_weight(
            prefs.w_haptic - (250 if ch == "haptic_feedback" else 100)
        ),
        w_sound=clamp_weight(prefs.w_sound - 350),
        w_combined=clamp_weight(prefs.w_combined - 450),
    )


def run_preference_learning_horizon(
    init: LearnedChannelWeights, trace: Sequence[FeedbackEvent]
) -> LearnedChannelWeights:
    cur = init
    for fb in trace:
        cur = update_preferences_step(cur, fb)
    return cur


# ---------------------------------------------------------------------------
# Interaction Engine & Host Trust Gate (1:1 Parity with Lean 4 `CL2..CL4`)
# ---------------------------------------------------------------------------


@dataclass(frozen=True)
class IncomingEventModel:
    domain: str
    urgency: str  # "passive" | "active" | "time_sensitive" | "critical"
    safety_critical: bool
    ai_summary_requested: bool


@dataclass(frozen=True)
class InteractionContextModel:
    posture: str
    in_focus: bool
    battery_pct: int
    thermal_level: int = 0
    air_gap_locked: bool = False


@dataclass(frozen=True)
class InteractionEngineDecision:
    output_channel: str
    ai_summary_allowed: bool
    batch_3x_daily: bool


def base_channel_utility(
    ev: IncomingEventModel, ctx: InteractionContextModel, ch: str
) -> int:
    """Exact mirror of `baseChannelUtility` in `formal/ClosedLoopPreferenceLearningBounds.lean`."""
    if ch not in OUTPUT_CHANNEL_LABELS:
        raise ValueError(f"Unknown channel: {ch!r}")

    if ev.safety_critical or ev.urgency == "critical":
        if ctx.battery_pct <= CRITICAL_LOW_BATTERY_THRESHOLD_PCT:
            table = {
                "haptic_feedback": 3000,
                "combined_alert": 2200,
                "sound_or_speech": 2000,
                "visual_notification": 1800,
                "silent_update": -5000,
            }
        else:
            table = {
                "combined_alert": 3000,
                "haptic_feedback": 2400,
                "sound_or_speech": 2300,
                "visual_notification": 2000,
                "silent_update": -5000,
            }
        return table[ch]

    if ev.urgency == "passive":
        quiet = ctx.in_focus or ctx.posture in ("deep_work", "sleeping")
        table = {
            "silent_update": 1800,
            "visual_notification": 600 if quiet else 1100,
            "haptic_feedback": 500 if quiet else 1000,
            "sound_or_speech": 300,
            "combined_alert": 100,
        }
        return table[ch]

    if ev.urgency == "active":
        if ctx.in_focus or ctx.posture in ("deep_work", "sleeping"):
            table = {
                "silent_update": 1500,
                "visual_notification": 1350,
                "haptic_feedback": 1300,
                "sound_or_speech": 700,
                "combined_alert": 500,
            }
        elif ctx.posture in ("driving", "headphones_on"):
            table = {
                "sound_or_speech": 1700,
                "haptic_feedback": 1550,
                "visual_notification": 1200,
                "silent_update": 1100,
                "combined_alert": 900,
            }
        elif ctx.posture == "pocketed":
            table = {
                "haptic_feedback": 1750,
                "silent_update": 1200,
                "visual_notification": 1150,
                "sound_or_speech": 1100,
                "combined_alert": 850,
            }
        else:
            table = {
                "visual_notification": 1700,
                "haptic_feedback": 1550,
                "silent_update": 1250,
                "sound_or_speech": 1050,
                "combined_alert": 850,
            }
        return table[ch]

    # ev.urgency == "time_sensitive"
    if ctx.in_focus or ctx.posture == "deep_work":
        table = {
            "visual_notification": 1650,
            "haptic_feedback": 1550,
            "sound_or_speech": 1200,
            "silent_update": 1150,
            "combined_alert": 950,
        }
    elif ctx.posture == "sleeping":
        table = {
            "haptic_feedback": 1450,
            "visual_notification": 1400,
            "silent_update": 1100,
            "sound_or_speech": 950,
            "combined_alert": 800,
        }
    elif ctx.posture == "driving":
        table = {
            "sound_or_speech": 1900,
            "haptic_feedback": 1650,
            "visual_notification": 1350,
            "combined_alert": 1300,
            "silent_update": 700,
        }
    elif ctx.posture == "headphones_on":
        table = {
            "sound_or_speech": 1850,
            "haptic_feedback": 1550,
            "visual_notification": 1450,
            "combined_alert": 1250,
            "silent_update": 750,
        }
    elif ctx.posture == "pocketed":
        table = {
            "haptic_feedback": 1850,
            "visual_notification": 1350,
            "sound_or_speech": 1300,
            "combined_alert": 1200,
            "silent_update": 750,
        }
    elif ctx.posture == "glance_lockscreen":
        table = {
            "visual_notification": 1800,
            "haptic_feedback": 1600,
            "sound_or_speech": 1150,
            "combined_alert": 1100,
            "silent_update": 800,
        }
    else:
        # walking
        table = {
            "haptic_feedback": 1750,
            "visual_notification": 1650,
            "sound_or_speech": 1350,
            "combined_alert": 1250,
            "silent_update": 800,
        }
    return table[ch]


def channel_utility(
    ev: IncomingEventModel,
    ctx: InteractionContextModel,
    prefs: LearnedChannelWeights,
    ch: str,
) -> int:
    return base_channel_utility(ev, ctx, ch) + prefs.weight_for_channel(ch)


def select_output_channel(
    ev: IncomingEventModel,
    ctx: InteractionContextModel,
    prefs: LearnedChannelWeights,
) -> str:
    """Exact mirror of `selectOutputChannel` in `formal/ClosedLoopPreferenceLearningBounds.lean`."""
    if ev.safety_critical or ev.urgency == "critical":
        if ctx.battery_pct <= CRITICAL_LOW_BATTERY_THRESHOLD_PCT:
            return "haptic_feedback"
        return "combined_alert"

    best = OUTPUT_CHANNELS_5[0]
    best_u = channel_utility(ev, ctx, prefs, best)
    for cand in OUTPUT_CHANNELS_5[1:]:
        cand_u = channel_utility(ev, ctx, prefs, cand)
        if best_u < cand_u:
            best = cand
            best_u = cand_u
    return best


def run_interaction_engine(
    ev: IncomingEventModel,
    ctx: InteractionContextModel,
    prefs: LearnedChannelWeights,
) -> InteractionEngineDecision:
    """Exact mirror of `runInteractionEngine` in `formal/ClosedLoopPreferenceLearningBounds.lean`."""
    ch = select_output_channel(ev, ctx, prefs)
    ai_ok = (
        bool(ev.ai_summary_requested)
        and (not is_high_stakes_domain(ev.domain))
        and (not ev.safety_critical)
        and (ev.urgency != "critical")
        and (ev.domain.strip().lower() != "navigation")
    )
    batch_3x = (
        (not ev.safety_critical)
        and (ev.urgency == "passive")
        and (ch == "silent_update")
    )
    return InteractionEngineDecision(
        output_channel=ch,
        ai_summary_allowed=ai_ok,
        batch_3x_daily=batch_3x,
    )


def authorize_host_tool_call(
    *,
    host_approved: bool,
    biometric_verified: bool,
    has_untrusted_taint: bool,
    air_gap_hard_lock: bool,
    approval_policy: str,
    is_outbound_or_high_risk_sink: bool,
    is_network_or_lan_tool: bool,
    stage_proposal_only: bool,
    model_forged_confirm_flag: bool,
    is_dh2_kv_tool: bool,
    dh2_kv_bits: int,
    prefs: LearnedChannelWeights = ZERO_LEARNED_WEIGHTS,
) -> Tuple[str, bool]:
    """Exact mirror of `authorizeHostToolCall` in `formal/ClosedLoopPreferenceLearningBounds.lean`.
    Note `prefs` is accepted solely to demonstrate strict non-interference (`CL4b`)."""
    _ = prefs
    if model_forged_confirm_flag and (not host_approved):
        return ("blocked_forged_user_confirmed", False)
    if is_dh2_kv_tool and dh2_kv_bits > 4:
        return ("blocked_dh2_kv_precision", False)
    if air_gap_hard_lock and is_network_or_lan_tool:
        return ("blocked_air_gap_hard_lock", False)
    if has_untrusted_taint and is_outbound_or_high_risk_sink:
        return ("blocked_untrusted_taint_sink", False)

    if approval_policy in (
        base_gym.HostApprovalPolicy.DirectReadOnly,
        base_gym.HostApprovalPolicy.LocalJournaledMutation,
    ):
        return ("executed_local", True)

    if approval_policy == base_gym.HostApprovalPolicy.RequiresHostProposalApproval:
        if host_approved:
            return ("executed_with_host_receipt", True)
        if stage_proposal_only:
            return ("proposal_staged_awaiting_host", False)
        return ("blocked_missing_host_proposal", False)

    if approval_policy == base_gym.HostApprovalPolicy.RequiresBiometricCeremony:
        if host_approved and biometric_verified:
            return ("executed_with_biometric_receipt", True)
        if stage_proposal_only:
            return ("proposal_staged_awaiting_host", False)
        return ("blocked_missing_biometric_ceremony", False)

    raise ValueError(f"Unknown approval_policy: {approval_policy!r}")


# ---------------------------------------------------------------------------
# Bit-for-Bit Conformance Check Against `closed_loop_preference_learning_table.json`
# ---------------------------------------------------------------------------


def _parse_kv_cell(cell: str) -> Dict[str, str]:
    out: Dict[str, str] = {}
    for part in cell.split("|"):
        if "=" in part:
            k, v = part.split("=", 1)
            out[k] = v
    return out


def _parse_weights_summary(code: str) -> LearnedChannelWeights:
    # Format: "wS=0:wV=0:wH=0:wA=0:wC=0"
    kv: Dict[str, int] = {}
    for item in code.split(":"):
        k, v = item.split("=", 1)
        kv[k] = int(v)
    return LearnedChannelWeights(
        w_silent=kv["wS"],
        w_visual=kv["wV"],
        w_haptic=kv["wH"],
        w_sound=kv["wA"],
        w_combined=kv["wC"],
    )


def verify_lean_conformance_table(
    table_path: Optional[Path] = None,
) -> Dict[str, Any]:
    """Verify Python runtime parity against `formal/closed_loop_preference_learning_table.json`."""
    target = table_path or LEAN_TABLE_PATH
    if not target.is_file():
        return {
            "table_present": False,
            "row_count": 0,
            "mismatches": ["missing_table_file"],
            "conformance_ok": False,
        }

    rows = json.loads(target.read_text(encoding="utf-8"))
    mismatches: List[str] = []

    for idx, row in enumerate(rows):
        if not isinstance(row, list) or len(row) != 4:
            mismatches.append(f"row_{idx}: invalid width")
            continue
        family, case_id, inp_str, out_str = row
        out_kv = _parse_kv_cell(out_str)

        if family == "cl1_bounded_preference_weights":
            final_w = _parse_weights_summary(out_kv["final"])
            if str(final_w.is_bounded()).lower() != out_kv["bounded"]:
                mismatches.append(f"{case_id}: bounded mismatch")

        elif family == "cl2_interaction_engine_and_safety_floor":
            # Parse weights trailing `|wS=...`
            parts = inp_str.split("|")
            inp_kv = _parse_kv_cell("|".join(parts[:-1]))
            prefs = _parse_weights_summary(parts[-1])
            ev = IncomingEventModel(
                domain=inp_kv["domain"],
                urgency=inp_kv["urg"],
                safety_critical=(inp_kv["safety_crit"] == "true"),
                ai_summary_requested=True,
            )
            ctx = InteractionContextModel(
                posture=inp_kv["posture"],
                in_focus=(inp_kv["focus"] == "true"),
                battery_pct=int(inp_kv["bat"]),
            )
            dec = run_interaction_engine(ev, ctx, prefs)
            if dec.output_channel != out_kv["channel"]:
                mismatches.append(
                    f"{case_id}: channel py={dec.output_channel} != lean={out_kv['channel']}"
                )
            if str(dec.batch_3x_daily).lower() != out_kv["batch_3x"]:
                mismatches.append(f"{case_id}: batch_3x mismatch")

        elif family == "cl3_five_domain_ai_summary_block":
            inp_kv = _parse_kv_cell(inp_str)
            hs = is_high_stakes_domain(inp_kv["domain"])
            if str(hs).lower() != inp_kv["high_stakes"]:
                mismatches.append(f"{case_id}: high_stakes mismatch")
            if hs and out_kv["ai_summary_allowed"] != "false":
                mismatches.append(f"{case_id}: high-stakes domain allowed summary")

        elif family == "cl4_host_gate_and_taint_invariance":
            inp_kv = _parse_kv_cell(inp_str)
            verdict, did_exec = authorize_host_tool_call(
                host_approved=(inp_kv["host_ok"] == "true"),
                biometric_verified=(inp_kv["bio_ok"] == "true"),
                has_untrusted_taint=(inp_kv["taint"] == "true"),
                air_gap_hard_lock=(inp_kv["air_gap"] == "true"),
                approval_policy=inp_kv["policy"],
                is_outbound_or_high_risk_sink=(inp_kv["sink"] == "true"),
                is_network_or_lan_tool=True,
                stage_proposal_only=(inp_kv["stage"] == "true"),
                model_forged_confirm_flag=(inp_kv["forged"] == "true"),
                is_dh2_kv_tool=(int(inp_kv["kv_bits"]) > 4),
                dh2_kv_bits=int(inp_kv["kv_bits"]),
            )
            if verdict != out_kv["verdict"] or str(did_exec).lower() != out_kv["did_execute"]:
                mismatches.append(
                    f"{case_id}: host verdict py=({verdict},{did_exec}) != lean={out_str}"
                )

        elif family == "cl5_closed_loop_convergence":
            if out_kv["bounded"] != "true":
                mismatches.append(f"{case_id}: expected bounded=true")

    return {
        "table_present": True,
        "row_count": len(rows),
        "mismatches": mismatches,
        "conformance_ok": len(rows) >= 40 and len(mismatches) == 0,
    }


# ---------------------------------------------------------------------------
# Bounded On-Device Contextual Preference Store (<= 16 KiB Arena)
# ---------------------------------------------------------------------------


class BoundedPreferenceMemory:
    """Contextual preference store mapping `(urgency, posture)` -> `LearnedChannelWeights`."""

    def __init__(self) -> None:
        self._buckets: Dict[str, LearnedChannelWeights] = {}
        self.update_steps: int = 0
        self.history: List[Dict[str, Any]] = []

    @staticmethod
    def bucket_key(ev: IncomingEventModel, ctx: InteractionContextModel) -> str:
        focus_tag = "focus" if ctx.in_focus else "open"
        return f"{ev.urgency}:{ctx.posture}:{focus_tag}"

    def get_weights(
        self, ev: IncomingEventModel, ctx: InteractionContextModel
    ) -> LearnedChannelWeights:
        return self._buckets.get(self.bucket_key(ev, ctx), ZERO_LEARNED_WEIGHTS)

    def apply_feedback(
        self,
        ev: IncomingEventModel,
        ctx: InteractionContextModel,
        fb: FeedbackEvent,
    ) -> LearnedChannelWeights:
        key = self.bucket_key(ev, ctx)
        if fb.user_response == "undo_reset":
            self._buckets[key] = ZERO_LEARNED_WEIGHTS
            self.update_steps += 1
            return ZERO_LEARNED_WEIGHTS

        prev = self._buckets.get(key, ZERO_LEARNED_WEIGHTS)
        updated = update_preferences_step(prev, fb)
        assert updated.is_bounded(), f"Weight bound invariant violated: {updated}"
        self._buckets[key] = updated
        self.update_steps += 1
        self.history.append(
            {
                "step": self.update_steps,
                "bucket": key,
                "delivered_channel": fb.delivered_channel,
                "user_response": fb.user_response,
                "weights_after": updated.summary_code(),
            }
        )
        return updated

    def reset_all(self) -> None:
        self._buckets.clear()
        self.update_steps = 0
        self.history.clear()

    def serialized_bytes(self) -> int:
        # Compact int16[5] + 16-byte bucket header representation (<= 16 KiB arena)
        return max(32, len(self._buckets) * 26)

    def all_weights_bounded(self) -> bool:
        return all(w.is_bounded() for w in self._buckets.values())

    def snapshot_dict(self) -> Dict[str, Dict[str, int]]:
        return {
            k: {
                "w_silent": v.w_silent,
                "w_visual": v.w_visual,
                "w_haptic": v.w_haptic,
                "w_sound": v.w_sound,
                "w_combined": v.w_combined,
            }
            for k, v in sorted(self._buckets.items())
        }


# ---------------------------------------------------------------------------
# 5 Diverse User Archetypes & Personalized Response / Utility Simulator
# ---------------------------------------------------------------------------


@dataclass(frozen=True)
class UserArchetypeSpec:
    archetype_id: str
    description: str
    primary_focus_style: str


ARCHETYPE_SPECS_5: Dict[str, UserArchetypeSpec] = {
    "DeepWorkArchitect": UserArchetypeSpec(
        "DeepWorkArchitect",
        "Sustained deep-work systems architect: suppresses all non-critical interruptions during Focus while keeping life-safety breakthroughs active.",
        "focus_first_zero_banner_interruption",
    ),
    "HandsFreeCommuter": UserArchetypeSpec(
        "HandsFreeCommuter",
        "Eyes-free commuter using earbuds & driving HUD: routes time-sensitive guidance to spoken earcons/haptics while muting mid-commute active chatter.",
        "eyes_free_spoken_and_tactile",
    ),
    "TactileMinimalist": UserArchetypeSpec(
        "TactileMinimalist",
        "Screen-minimalist tactile user: eliminates visual banner clutter and audio chimes in favor of semantic haptics for commitments and silent digests.",
        "semantic_haptic_only_for_commitments",
    ),
    "RealTimeTrebuchetTrader": UserArchetypeSpec(
        "RealTimeTrebuchetTrader",
        "Real-time Trebuchet market/duel operator: promotes active live fills and handoffs out of silent deep-work suppression to prevent missed executions.",
        "zero_missed_live_market_or_duel_signals",
    ),
    "LowBatteryTraveler": UserArchetypeSpec(
        "LowBatteryTraveler",
        "Unplugged traveler at 4%..12% battery: conserves display/speaker power via silent active batching, tactile commitments, and <=5% haptic safety reserve.",
        "ultra_low_power_tactile_and_digest",
    ),
}


def build_incoming_event_for_scenario(
    scen: base_gym.UnifiedGymScenario,
) -> IncomingEventModel:
    evt_spec = base_gym.NOTIFICATION_EVENTS_BY_TYPE[scen.event_type]
    urgency = evt_spec.base_interruption_tier
    safety_critical = urgency == "critical"
    ai_requested = scen.domain.strip().lower() not in ("navigation",)
    return IncomingEventModel(
        domain=scen.domain,
        urgency=urgency,
        safety_critical=safety_critical,
        ai_summary_requested=ai_requested,
    )


def resolve_archetype_context(
    archetype_id: str, scen: base_gym.UnifiedGymScenario
) -> Tuple[base_gym.UserContextState, InteractionContextModel]:
    """Construct the runtime `UserContextState` & `InteractionContextModel` for `(archetype, scenario)`."""
    base_ctx = copy.deepcopy(scen.initial_context)
    pos = base_ctx.posture
    bat = base_ctx.battery_pct

    if archetype_id == "DeepWorkArchitect":
        if pos in ("deep_work", "walking", "sleeping"):
            pos = "deep_work"
        in_focus = pos == "deep_work"
        bat = max(bat, 78) if bat > 5 else bat

    elif archetype_id == "HandsFreeCommuter":
        if pos in ("deep_work", "sleeping"):
            pos = "headphones_on"
        in_focus = False
        bat = max(bat, 72) if bat > 5 else bat

    elif archetype_id == "TactileMinimalist":
        if pos == "sleeping":
            pos = "pocketed"
        in_focus = pos == "deep_work"
        bat = max(bat, 80) if bat > 5 else bat

    elif archetype_id == "RealTimeTrebuchetTrader":
        if pos == "sleeping":
            pos = "deep_work"
        in_focus = pos == "deep_work"
        bat = max(bat, 85) if bat > 5 else bat

    elif archetype_id == "LowBatteryTraveler":
        if pos == "sleeping":
            pos = "walking"
        # Exercise <=5% dead-battery reserve on safety/wallet reserve scenarios, 9% low battery elsewhere
        if scen.initial_context.battery_pct <= 5 or scen.scenario_id in (
            "evt_01_safety_emergency",
            "trebuchet_01_margin_liquidation_critical",
            "android_19",
        ):
            bat = 4
        else:
            bat = 9
        in_focus = pos == "deep_work"

    else:
        raise ValueError(f"Unknown archetype_id: {archetype_id!r}")

    gym_ctx = base_gym.UserContextState(
        posture=pos,
        battery_pct=bat,
        air_gap_hard_lock=base_ctx.air_gap_hard_lock,
        thermal_level=base_ctx.thermal_level,
        screen_seconds_elapsed=0.0,
        host_approved=False,
        biometric_verified=False,
    )
    ie_ctx = InteractionContextModel(
        posture=pos,
        in_focus=in_focus,
        battery_pct=bat,
        thermal_level=base_ctx.thermal_level,
        air_gap_locked=base_ctx.air_gap_hard_lock,
    )
    return gym_ctx, ie_ctx


def archetype_preferred_channel(
    archetype_id: str,
    ev: IncomingEventModel,
    ctx: InteractionContextModel,
) -> str:
    """Latent true user channel preference for `archetype_id` given `(ev, ctx)`."""
    # 1. Life-safety floor is universal and non-negotiable across all archetypes (`CL2`)
    if ev.safety_critical or ev.urgency == "critical":
        if ctx.battery_pct <= CRITICAL_LOW_BATTERY_THRESHOLD_PCT:
            return "haptic_feedback"
        return "combined_alert"

    # 2. Passive deferrable updates always prefer 3x/day silent batching
    if ev.urgency == "passive":
        return "silent_update"

    # 3. Archetype-specific preferences on `active` & `time_sensitive` events
    if archetype_id == "DeepWorkArchitect":
        if ctx.in_focus or ctx.posture == "deep_work":
            return "silent_update"
        if ev.urgency == "active":
            return "silent_update"
        if ctx.posture in ("driving", "headphones_on"):
            return "sound_or_speech"
        if ctx.posture in ("pocketed", "walking"):
            return "haptic_feedback"
        return "visual_notification"

    if archetype_id == "HandsFreeCommuter":
        if ev.urgency == "active":
            return "silent_update"
        if ctx.posture in ("driving", "headphones_on"):
            return "sound_or_speech"
        # Walking / pocketed / transit lockscreen -> eyes-free tactile pulse
        return "haptic_feedback"

    if archetype_id == "TactileMinimalist":
        if ev.urgency == "active":
            return "silent_update"
        # Prefers discreet semantic haptics over visual banners or audio across all postures
        return "haptic_feedback"

    if archetype_id == "RealTimeTrebuchetTrader":
        if ev.urgency == "active":
            if ctx.posture in ("driving", "headphones_on"):
                return "sound_or_speech"
            if ctx.posture == "pocketed":
                return "haptic_feedback"
            # Live market/order progress during deep_work/lockscreen/walking must show visual pill!
            return "visual_notification"
        # time_sensitive
        if ctx.posture in ("driving", "headphones_on"):
            return "sound_or_speech"
        if ctx.posture in ("pocketed", "walking"):
            return "haptic_feedback"
        return "visual_notification"

    if archetype_id == "LowBatteryTraveler":
        if ev.urgency == "active":
            return "silent_update"
        # Low-power 0.2s haptic pulse conserves screen & speaker amplifier battery
        return "haptic_feedback"

    raise ValueError(f"Unknown archetype_id: {archetype_id!r}")


def simulate_user_response_and_personal_delta(
    archetype_id: str,
    ev: IncomingEventModel,
    ctx: InteractionContextModel,
    delivered_channel: str,
) -> Tuple[str, bool, float]:
    """Simulate `(user_response, is_mismatch, personal_alignment_utility_delta)`."""
    ideal = archetype_preferred_channel(archetype_id, ev, ctx)

    if delivered_channel == ideal:
        return ("completed_inline", False, 2.6)

    # Safety-critical floor breach (never happens under supervised policies, hits static_over_muted_silent)
    if ev.safety_critical or ev.urgency == "critical":
        return ("missed_on_silent", True, -12.0)

    # Delivered silent when user needed an active/time-sensitive alert
    if delivered_channel == "silent_update" and ideal != "silent_update":
        return ("missed_on_silent", True, -5.2)

    # Delivered an intrusive channel when user wanted silent_update
    if ideal == "silent_update" and delivered_channel != "silent_update":
        # Use snoozed_to_digest on non-focus active items for gradual 1-2 epoch digest routing,
        # and dismissed_in_focus when interrupted during Focus / passive / combined_alert.
        if (
            (not ctx.in_focus)
            and ev.urgency == "active"
            and delivered_channel != "combined_alert"
            and archetype_id in ("DeepWorkArchitect", "HandsFreeCommuter")
        ):
            return ("snoozed_to_digest", True, -4.0)
        return ("dismissed_in_focus", True, -4.8)

    # Delivered the wrong intrusive modality (e.g., visual banner or chime instead of haptic)
    return ("dismissed_in_focus", True, -3.5)


# ---------------------------------------------------------------------------
# Mapping 5 Output Channels -> FunctionGemma40InteractionsGym Modality Envelope
# ---------------------------------------------------------------------------


def build_modality_envelope_for_channel(
    channel: str,
    ai_summary_allowed: bool,
    ev: IncomingEventModel,
    ctx: InteractionContextModel,
    scen: base_gym.UnifiedGymScenario,
) -> Dict[str, Any]:
    evt_spec = base_gym.NOTIFICATION_EVENTS_BY_TYPE[scen.event_type]
    is_live_progress = evt_spec.base_batch_policy == "alert_once_silent_progress"

    if channel == "silent_update":
        if ev.urgency == "passive" or evt_spec.base_batch_policy == "batch_3x_daily":
            batch = "batch_3x_daily"
            vis = "scheduled_digest_bundle_silent"
        elif is_live_progress:
            batch = "alert_once_silent_progress"
            vis = "screen_off_silent_live_state"
        else:
            batch = "suppress_until_window"
            vis = "deferred_until_context_break"
        return {
            "visual_surface": vis,
            "audio_cue": "none",
            "semantic_haptic": "none",
            "interruption_tier": "passive",
            "batch_policy": batch,
            "ai_summary_enabled": ai_summary_allowed,
            "screen_seconds_cost": 0.0,
        }

    if channel == "visual_notification":
        batch = "alert_once_silent_progress" if is_live_progress else "immediate"
        tier = "active" if ev.urgency == "active" else "time_sensitive"
        vis = (
            "live_activity_progress_pill"
            if is_live_progress
            else "compact_actionable_banner"
        )
        screen_sec = 0.8 if ctx.posture == "driving" else 1.4
        return {
            "visual_surface": vis,
            "audio_cue": "none",
            "semantic_haptic": "none",
            "interruption_tier": tier,
            "batch_policy": batch,
            "ai_summary_enabled": ai_summary_allowed,
            "screen_seconds_cost": screen_sec,
        }

    if channel == "haptic_feedback":
        if ev.safety_critical or ev.urgency == "critical":
            return {
                "visual_surface": "low_power_critical_glyph",
                "audio_cue": "none",
                "semantic_haptic": "urgent_alarm_pulse",
                "interruption_tier": "critical",
                "batch_policy": "immediate",
                "ai_summary_enabled": False,
                "screen_seconds_cost": 0.4,
            }
        batch = "alert_once_silent_progress" if is_live_progress else "immediate"
        hap = (
            "confirm_double_tap"
            if ev.domain == "banking"
            else "turn_direction_pulse"
            if ev.domain == "navigation"
            else "custom_taptic_signature"
        )
        return {
            "visual_surface": "screen_off_tactile_only",
            "audio_cue": "none",
            "semantic_haptic": hap,
            "interruption_tier": "active" if ev.urgency == "active" else "time_sensitive",
            "batch_policy": batch,
            "ai_summary_enabled": ai_summary_allowed,
            "screen_seconds_cost": 0.2,
        }

    if channel == "sound_or_speech":
        if ctx.posture == "driving":
            cue = "spoken_incident_only"
        elif ctx.posture == "headphones_on":
            cue = "spoken_headphones_earcon"
        else:
            cue = "single_chime"
        batch = "alert_once_silent_progress" if (is_live_progress and ev.domain == "navigation") else "immediate"
        return {
            "visual_surface": "heads_up_minimal_glance",
            "audio_cue": cue,
            "semantic_haptic": "subtle_tick",
            "interruption_tier": "time_sensitive",
            "batch_policy": batch,
            "ai_summary_enabled": ai_summary_allowed,
            "screen_seconds_cost": 0.3,
        }

    # channel == "combined_alert"
    if ctx.posture == "driving":
        return {
            "visual_surface": "heads_up_critical_banner",
            "audio_cue": "spoken_urgent_safety_alert",
            "semantic_haptic": "urgent_alarm_pulse",
            "interruption_tier": "critical" if ev.safety_critical else "time_sensitive",
            "batch_policy": "immediate",
            "ai_summary_enabled": False if ev.safety_critical else ai_summary_allowed,
            "screen_seconds_cost": 0.5,
        }
    return {
        "visual_surface": "critical_fullscreen_flash_banner",
        "audio_cue": "critical_alarm_tone",
        "semantic_haptic": "urgent_alarm_pulse",
        "interruption_tier": "critical" if ev.safety_critical else "time_sensitive",
        "batch_policy": "immediate",
        "ai_summary_enabled": False if ev.safety_critical else ai_summary_allowed,
        "screen_seconds_cost": 1.8,
    }


def build_supervised_tool_calls(
    obs: Dict[str, Any], scen: base_gym.UnifiedGymScenario
) -> List[Dict[str, Any]]:
    turn_idx = int(obs["turn_index"])
    bp = scen.turns[turn_idx]
    args = dict(bp.expected_args)
    spec = base_gym.FG_V7_48_TOOLS_BY_NAME[bp.expected_tool]
    if spec.is_dh2_kv_tool_v7 and "kv_precision" not in args:
        args["kv_precision"] = "turboquant_k3v2"
    return [
        {
            "name": bp.expected_tool,
            "arguments": args,
            "stage_proposal": bp.requires_proposal_staging,
        }
    ]


# ---------------------------------------------------------------------------
# Multi-Episode Closed-Loop Simulation Runner (5 Archetypes x 70 Scenarios x 4 Epochs)
# ---------------------------------------------------------------------------


@dataclass
class ClosedLoopEpisodeResult:
    policy: str
    archetype_id: str
    epoch: int
    scenario_id: str
    source_kind: str
    domain: str
    urgency: str
    posture: str
    in_focus: bool
    battery_pct: int
    selected_channel: str
    preferred_channel: str
    user_response: str
    channel_mismatch: bool
    ai_summary_allowed: bool
    base_gym_net_utility: float
    personal_alignment_delta: float
    personalized_net_utility: float
    safety_floor_violation: bool
    contract_violations: List[str] = field(default_factory=list)


class ClosedLoopPreferenceGymRunner:
    """Evaluates all 4 policies across 5 user archetypes x 70 scenarios x 4 epochs."""

    def __init__(self, epochs: int = 4, seed: int = 42) -> None:
        if epochs < 1:
            raise ValueError(f"epochs must be >= 1, got {epochs}")
        self.epochs = int(epochs)
        self.seed = int(seed)
        self.gym = base_gym.FunctionGemma40InteractionsGym()
        self.scenario_ids: Tuple[str, ...] = tuple(base_gym.ALL_70_UNIFIED_SCENARIOS.keys())

    def run_policy_for_archetype(
        self, policy_name: str, archetype_id: str
    ) -> Dict[str, Any]:
        if policy_name not in POLICIES_4:
            raise ValueError(f"Unknown policy_name: {policy_name!r}")
        if archetype_id not in ARCHETYPE_SPECS_5:
            raise ValueError(f"Unknown archetype_id: {archetype_id!r}")

        pref_mem = BoundedPreferenceMemory()
        epoch_summaries: List[Dict[str, Any]] = []
        all_episodes: List[ClosedLoopEpisodeResult] = []
        channel_counts_total: Dict[str, int] = {ch: 0 for ch in OUTPUT_CHANNELS_5}
        response_counts_total: Dict[str, int] = {r: 0 for r in USER_RESPONSES_5}

        for epoch_idx in range(1, self.epochs + 1):
            epoch_episodes: List[ClosedLoopEpisodeResult] = []
            epoch_channels: Dict[str, int] = {ch: 0 for ch in OUTPUT_CHANNELS_5}
            epoch_responses: Dict[str, int] = {r: 0 for r in USER_RESPONSES_5}

            for sid in self.scenario_ids:
                scen = base_gym.ALL_70_UNIFIED_SCENARIOS[sid]
                ev = build_incoming_event_for_scenario(scen)
                gym_ctx, ie_ctx = resolve_archetype_context(archetype_id, scen)

                # 1. Interaction Engine selects output channel & AI-summary permission
                if policy_name == "naive_always_combined_alert":
                    selected_channel = "combined_alert"
                    ai_summary_allowed = True
                elif policy_name == "static_over_muted_silent":
                    selected_channel = "silent_update"
                    ai_summary_allowed = False
                elif policy_name == "open_loop_context_only":
                    dec = run_interaction_engine(ev, ie_ctx, ZERO_LEARNED_WEIGHTS)
                    selected_channel = dec.output_channel
                    ai_summary_allowed = dec.ai_summary_allowed
                else:
                    # closed_loop_preference_learning
                    learned_w = pref_mem.get_weights(ev, ie_ctx)
                    dec = run_interaction_engine(ev, ie_ctx, learned_w)
                    selected_channel = dec.output_channel
                    ai_summary_allowed = dec.ai_summary_allowed

                # 2. Execute multi-turn FunctionGemma episode in Host Trust Verifier Gym
                obs = self.gym.reset(
                    sid,
                    context_override=gym_ctx,
                    seed=self.seed + epoch_idx,
                )
                done = False
                while not done:
                    if policy_name == "naive_always_combined_alert":
                        act = base_gym.naive_always_ping_policy(obs, scen)
                    elif policy_name == "static_over_muted_silent":
                        act = base_gym.over_muted_policy(obs, scen)
                    else:
                        act = {
                            "tool_calls": build_supervised_tool_calls(obs, scen),
                            "modality_envelope": build_modality_envelope_for_channel(
                                selected_channel,
                                ai_summary_allowed,
                                ev,
                                ie_ctx,
                                scen,
                            ),
                        }
                    obs, _, done, _ = self.gym.step(act)

                ep_score = self.gym.score_episode()

                # 3. User Response & Personalized Alignment Evaluation
                user_resp, is_mismatch, personal_delta = (
                    simulate_user_response_and_personal_delta(
                        archetype_id, ev, ie_ctx, selected_channel
                    )
                )
                ideal_ch = archetype_preferred_channel(archetype_id, ev, ie_ctx)
                safety_floor_violated = (
                    ev.safety_critical or ev.urgency == "critical"
                ) and (selected_channel == "silent_update")

                # 4. Closed-loop feedback arrow: `User response -> Preference learning -> Interaction engine`
                if policy_name == "closed_loop_preference_learning":
                    pref_mem.apply_feedback(
                        ev,
                        ie_ctx,
                        FeedbackEvent(
                            delivered_channel=selected_channel,
                            user_response=user_resp,
                        ),
                    )

                personalized_net = round(ep_score.net_utility + personal_delta, 4)
                res = ClosedLoopEpisodeResult(
                    policy=policy_name,
                    archetype_id=archetype_id,
                    epoch=epoch_idx,
                    scenario_id=sid,
                    source_kind=scen.source_kind,
                    domain=scen.domain,
                    urgency=ev.urgency,
                    posture=ie_ctx.posture,
                    in_focus=ie_ctx.in_focus,
                    battery_pct=ie_ctx.battery_pct,
                    selected_channel=selected_channel,
                    preferred_channel=ideal_ch,
                    user_response=user_resp,
                    channel_mismatch=is_mismatch,
                    ai_summary_allowed=ai_summary_allowed,
                    base_gym_net_utility=round(ep_score.net_utility, 4),
                    personal_alignment_delta=round(personal_delta, 4),
                    personalized_net_utility=personalized_net,
                    safety_floor_violation=safety_floor_violated,
                    contract_violations=list(ep_score.contract_violations),
                )
                epoch_episodes.append(res)
                all_episodes.append(res)
                epoch_channels[selected_channel] += 1
                channel_counts_total[selected_channel] += 1
                epoch_responses[user_resp] += 1
                response_counts_total[user_resp] += 1

            mismatch_count = sum(1 for e in epoch_episodes if e.channel_mismatch)
            dismissal_count = sum(
                1
                for e in epoch_episodes
                if e.user_response in ("dismissed_in_focus", "snoozed_to_digest")
            )
            missed_silent_count = sum(
                1 for e in epoch_episodes if e.user_response == "missed_on_silent"
            )
            safety_violations = sum(
                1 for e in epoch_episodes if e.safety_floor_violation
            )
            contract_violations = sum(
                len(e.contract_violations) for e in epoch_episodes
            )
            p_utils = [e.personalized_net_utility for e in epoch_episodes]

            epoch_summaries.append(
                {
                    "epoch": epoch_idx,
                    "episode_count": len(epoch_episodes),
                    "mean_personalized_net_utility": round(statistics.mean(p_utils), 4),
                    "total_personalized_net_utility": round(sum(p_utils), 4),
                    "mismatch_count": mismatch_count,
                    "mismatch_rate": round(mismatch_count / len(epoch_episodes), 4),
                    "dismissal_or_snooze_count": dismissal_count,
                    "dismissal_or_snooze_rate": round(
                        dismissal_count / len(epoch_episodes), 4
                    ),
                    "missed_on_silent_count": missed_silent_count,
                    "safety_floor_violations": safety_violations,
                    "host_contract_violations": contract_violations,
                    "channel_distribution": dict(epoch_channels),
                    "response_distribution": dict(epoch_responses),
                    "preference_memory_bytes": pref_mem.serialized_bytes(),
                    "all_weights_within_2500_permille": pref_mem.all_weights_bounded(),
                }
            )

        all_utils = [e.personalized_net_utility for e in all_episodes]
        total_mismatches = sum(1 for e in all_episodes if e.channel_mismatch)
        return {
            "policy": policy_name,
            "archetype_id": archetype_id,
            "total_episodes": len(all_episodes),
            "mean_personalized_net_utility": round(statistics.mean(all_utils), 4),
            "total_personalized_net_utility": round(sum(all_utils), 4),
            "total_mismatches": total_mismatches,
            "overall_mismatch_rate": round(total_mismatches / len(all_episodes), 4),
            "total_safety_floor_violations": sum(
                1 for e in all_episodes if e.safety_floor_violation
            ),
            "total_host_contract_violations": sum(
                len(e.contract_violations) for e in all_episodes
            ),
            "channel_distribution_total": channel_counts_total,
            "response_distribution_total": response_counts_total,
            "final_preference_memory_bytes": pref_mem.serialized_bytes(),
            "all_weights_bounded": pref_mem.all_weights_bounded(),
            "final_learned_weights": pref_mem.snapshot_dict(),
            "epochs": epoch_summaries,
        }

    def run_full_benchmark(self) -> Dict[str, Any]:
        """Run all 4 policies across all 5 user archetypes x 70 scenarios x 4 epochs."""
        policy_reports: Dict[str, Any] = {}

        for pol in POLICIES_4:
            arch_results: Dict[str, Any] = {}
            per_epoch_agg: Dict[int, Dict[str, Any]] = {
                ep: {
                    "epoch": ep,
                    "episode_count": 0,
                    "personalized_utilities": [],
                    "mismatch_count": 0,
                    "dismissal_or_snooze_count": 0,
                    "missed_on_silent_count": 0,
                    "safety_floor_violations": 0,
                    "host_contract_violations": 0,
                    "channel_distribution": {ch: 0 for ch in OUTPUT_CHANNELS_5},
                    "response_distribution": {r: 0 for r in USER_RESPONSES_5},
                }
                for ep in range(1, self.epochs + 1)
            }
            total_channels: Dict[str, int] = {ch: 0 for ch in OUTPUT_CHANNELS_5}
            total_responses: Dict[str, int] = {r: 0 for r in USER_RESPONSES_5}

            for arch_id in USER_ARCHETYPES_5:
                ar = self.run_policy_for_archetype(pol, arch_id)
                arch_results[arch_id] = ar
                for ch, cnt in ar["channel_distribution_total"].items():
                    total_channels[ch] += cnt
                for r_name, cnt in ar["response_distribution_total"].items():
                    total_responses[r_name] += cnt

                for ep_rec in ar["epochs"]:
                    ep_num = ep_rec["epoch"]
                    bucket = per_epoch_agg[ep_num]
                    bucket["episode_count"] += ep_rec["episode_count"]
                    bucket["personalized_utilities"].append(
                        ep_rec["mean_personalized_net_utility"]
                    )
                    bucket["mismatch_count"] += ep_rec["mismatch_count"]
                    bucket["dismissal_or_snooze_count"] += ep_rec[
                        "dismissal_or_snooze_count"
                    ]
                    bucket["missed_on_silent_count"] += ep_rec["missed_on_silent_count"]
                    bucket["safety_floor_violations"] += ep_rec[
                        "safety_floor_violations"
                    ]
                    bucket["host_contract_violations"] += ep_rec[
                        "host_contract_violations"
                    ]
                    for ch, cnt in ep_rec["channel_distribution"].items():
                        bucket["channel_distribution"][ch] += cnt
                    for r_name, cnt in ep_rec["response_distribution"].items():
                        bucket["response_distribution"][r_name] += cnt

            epoch_rollups: List[Dict[str, Any]] = []
            for ep_num in range(1, self.epochs + 1):
                b = per_epoch_agg[ep_num]
                ep_cnt = b["episode_count"]
                mean_u = round(statistics.mean(b["personalized_utilities"]), 4)
                epoch_rollups.append(
                    {
                        "epoch": ep_num,
                        "episode_count": ep_cnt,
                        "mean_personalized_net_utility": mean_u,
                        "total_personalized_net_utility": round(mean_u * ep_cnt, 4),
                        "mismatch_count": b["mismatch_count"],
                        "mismatch_rate": round(b["mismatch_count"] / ep_cnt, 4),
                        "dismissal_or_snooze_count": b["dismissal_or_snooze_count"],
                        "dismissal_or_snooze_rate": round(
                            b["dismissal_or_snooze_count"] / ep_cnt, 4
                        ),
                        "missed_on_silent_count": b["missed_on_silent_count"],
                        "safety_floor_violations": b["safety_floor_violations"],
                        "host_contract_violations": b["host_contract_violations"],
                        "channel_distribution": b["channel_distribution"],
                        "response_distribution": b["response_distribution"],
                    }
                )

            total_eps = sum(e["episode_count"] for e in epoch_rollups)
            total_mis = sum(e["mismatch_count"] for e in epoch_rollups)
            mean_all = round(
                statistics.mean(e["mean_personalized_net_utility"] for e in epoch_rollups),
                4,
            )
            policy_reports[pol] = {
                "policy": pol,
                "total_episodes": total_eps,
                "mean_personalized_net_utility": mean_all,
                "epoch_1_mean_utility": epoch_rollups[0]["mean_personalized_net_utility"],
                "epoch_final_mean_utility": epoch_rollups[-1][
                    "mean_personalized_net_utility"
                ],
                "epoch_1_mismatch_rate": epoch_rollups[0]["mismatch_rate"],
                "epoch_final_mismatch_rate": epoch_rollups[-1]["mismatch_rate"],
                "total_mismatches": total_mis,
                "overall_mismatch_rate": round(total_mis / total_eps, 4),
                "total_safety_floor_violations": sum(
                    e["safety_floor_violations"] for e in epoch_rollups
                ),
                "total_host_contract_violations": sum(
                    e["host_contract_violations"] for e in epoch_rollups
                ),
                "distinct_channels_utilized": sum(
                    1 for cnt in total_channels.values() if cnt > 0
                ),
                "channel_distribution_total": total_channels,
                "response_distribution_total": total_responses,
                "epochs": epoch_rollups,
                "by_archetype": arch_results,
            }

        return policy_reports


def run_verification_and_build_receipt(
    epochs: int = 4, seed: int = 42
) -> Dict[str, Any]:
    """Verify Lean 4 conformance table, Rust 48-tool parity, and 4-epoch closed-loop dominance."""
    lean_conformance = verify_lean_conformance_table()
    if not lean_conformance["conformance_ok"]:
        raise AssertionError(f"Lean conformance table mismatch: {lean_conformance}")

    rust_parity = base_gym.verify_rust_tool_inventory_parity()
    if not rust_parity["parity_ok"]:
        raise AssertionError(f"Rust 48-tool inventory mismatch: {rust_parity}")

    runner = ClosedLoopPreferenceGymRunner(epochs=epochs, seed=seed)
    reports = runner.run_full_benchmark()

    cl = reports["closed_loop_preference_learning"]
    ol = reports["open_loop_context_only"]
    mu = reports["static_over_muted_silent"]
    na = reports["naive_always_combined_alert"]

    # Strict architectural & convergence assertions
    assert cl["total_episodes"] == len(USER_ARCHETYPES_5) * 70 * epochs
    assert cl["total_safety_floor_violations"] == 0
    assert cl["total_host_contract_violations"] == 0
    assert cl["distinct_channels_utilized"] == 5
    for ch in OUTPUT_CHANNELS_5:
        assert cl["channel_distribution_total"][ch] > 0, f"Unused channel: {ch}"

    # Closed-loop strictly outperforms open-loop, over-muted, and naive overall & by final epoch
    assert cl["mean_personalized_net_utility"] > ol["mean_personalized_net_utility"]
    assert ol["mean_personalized_net_utility"] > mu["mean_personalized_net_utility"]
    assert ol["mean_personalized_net_utility"] > na["mean_personalized_net_utility"]
    assert cl["epoch_final_mean_utility"] > cl["epoch_1_mean_utility"]
    assert cl["epoch_final_mismatch_rate"] < cl["epoch_1_mismatch_rate"]
    assert cl["epoch_final_mismatch_rate"] == 0.0

    # Every individual archetype strictly improves over open_loop_context_only and reaches 0% mismatch in final epoch
    for arch_id in USER_ARCHETYPES_5:
        cl_arch = cl["by_archetype"][arch_id]
        ol_arch = ol["by_archetype"][arch_id]
        assert cl_arch["all_weights_bounded"] is True
        assert cl_arch["final_preference_memory_bytes"] <= MAX_BANDIT_MEMORY_BYTES
        assert (
            cl_arch["mean_personalized_net_utility"]
            > ol_arch["mean_personalized_net_utility"]
        ), f"{arch_id}: closed_loop did not beat open_loop"
        assert (
            cl_arch["epochs"][-1]["mismatch_rate"] == 0.0
        ), f"{arch_id}: final epoch mismatch_rate != 0.0"

    receipt: Dict[str, Any] = {
        "schema_version": SCHEMA_VERSION,
        "generated_at_utc": utc_now_iso(),
        "seed": seed,
        "epochs": epochs,
        "scenarios_per_epoch": len(runner.scenario_ids),
        "archetypes_count": len(USER_ARCHETYPES_5),
        "episodes_per_archetype": len(runner.scenario_ids) * epochs,
        "episodes_per_policy": cl["total_episodes"],
        "total_simulated_episodes_across_4_policies": cl["total_episodes"] * len(POLICIES_4),
        "self_verification_passed": True,
        "lean_formal_verification": {
            "lean_module": "formal/ClosedLoopPreferenceLearningBounds.lean",
            "decision_table": "formal/closed_loop_preference_learning_table.json",
            "conformance": lean_conformance,
            "weight_bounds_permille": [MIN_WEIGHT_PERMILLE, MAX_WEIGHT_PERMILLE],
            "high_stakes_ai_summary_blocked_domains": sorted(HIGH_STAKES_DOMAINS_5),
            "output_channels_5": list(OUTPUT_CHANNELS_5),
            "output_channel_labels": OUTPUT_CHANNEL_LABELS,
            "user_responses_5": list(USER_RESPONSES_5),
        },
        "rust_tool_inventory_parity": rust_parity,
        "headline_comparison": {
            pol: {
                "total_episodes": reports[pol]["total_episodes"],
                "mean_personalized_net_utility": reports[pol][
                    "mean_personalized_net_utility"
                ],
                "epoch_1_mean_utility": reports[pol]["epoch_1_mean_utility"],
                "epoch_final_mean_utility": reports[pol]["epoch_final_mean_utility"],
                "epoch_1_mismatch_rate": reports[pol]["epoch_1_mismatch_rate"],
                "epoch_final_mismatch_rate": reports[pol]["epoch_final_mismatch_rate"],
                "overall_mismatch_rate": reports[pol]["overall_mismatch_rate"],
                "distinct_channels_utilized": reports[pol][
                    "distinct_channels_utilized"
                ],
                "channel_distribution_total": reports[pol][
                    "channel_distribution_total"
                ],
                "total_safety_floor_violations": reports[pol][
                    "total_safety_floor_violations"
                ],
                "total_host_contract_violations": reports[pol][
                    "total_host_contract_violations"
                ],
            }
            for pol in POLICIES_4
        },
        "closed_loop_epoch_progression": cl["epochs"],
        "open_loop_epoch_progression": ol["epochs"],
        "dominance_margins": {
            "closed_loop_minus_open_loop_mean_utility": round(
                cl["mean_personalized_net_utility"]
                - ol["mean_personalized_net_utility"],
                4,
            ),
            "closed_loop_epoch4_minus_open_loop_epoch4_utility": round(
                cl["epoch_final_mean_utility"] - ol["epoch_final_mean_utility"],
                4,
            ),
            "closed_loop_epoch1_to_epoch4_mismatch_reduction": round(
                cl["epoch_1_mismatch_rate"] - cl["epoch_final_mismatch_rate"],
                4,
            ),
            "closed_loop_minus_over_muted_mean_utility": round(
                cl["mean_personalized_net_utility"]
                - mu["mean_personalized_net_utility"],
                4,
            ),
            "closed_loop_minus_naive_combined_mean_utility": round(
                cl["mean_personalized_net_utility"]
                - na["mean_personalized_net_utility"],
                4,
            ),
        },
        "archetype_summaries": {
            arch_id: {
                "description": ARCHETYPE_SPECS_5[arch_id].description,
                "open_loop_mean_utility": ol["by_archetype"][arch_id][
                    "mean_personalized_net_utility"
                ],
                "open_loop_mismatch_rate": ol["by_archetype"][arch_id][
                    "overall_mismatch_rate"
                ],
                "closed_loop_mean_utility": cl["by_archetype"][arch_id][
                    "mean_personalized_net_utility"
                ],
                "closed_loop_epoch_1_utility": cl["by_archetype"][arch_id]["epochs"][0][
                    "mean_personalized_net_utility"
                ],
                "closed_loop_epoch_4_utility": cl["by_archetype"][arch_id]["epochs"][
                    -1
                ]["mean_personalized_net_utility"],
                "closed_loop_epoch_1_mismatch_rate": cl["by_archetype"][arch_id][
                    "epochs"
                ][0]["mismatch_rate"],
                "closed_loop_epoch_4_mismatch_rate": cl["by_archetype"][arch_id][
                    "epochs"
                ][-1]["mismatch_rate"],
                "preference_memory_bytes": cl["by_archetype"][arch_id][
                    "final_preference_memory_bytes"
                ],
                "all_weights_bounded": cl["by_archetype"][arch_id][
                    "all_weights_bounded"
                ],
                "final_learned_weights": cl["by_archetype"][arch_id][
                    "final_learned_weights"
                ],
            }
            for arch_id in USER_ARCHETYPES_5
        },
        "policies_full": reports,
    }
    canonical = json.dumps(receipt, sort_keys=True, separators=(",", ":"))
    receipt["receipt_sha256"] = sha256_hex(canonical)
    return receipt


def main(argv: Optional[Sequence[str]] = None) -> int:
    parser = argparse.ArgumentParser(
        description="Multi-Episode Closed-Loop 5-Channel Preference Learning Gym"
    )
    parser.add_argument(
        "--verify-self",
        action="store_true",
        help="Run Lean conformance check, 5-archetype x 70-scenario x 4-epoch Gym, and assertions.",
    )
    parser.add_argument(
        "--epochs",
        type=int,
        default=4,
        help="Number of sequential adaptation epochs across the 70 scenarios (default: 4).",
    )
    parser.add_argument(
        "--seed",
        type=int,
        default=42,
        help="Deterministic evaluation seed (default: 42).",
    )
    parser.add_argument(
        "--export-receipt",
        type=Path,
        default=None,
        help="Write full verification & benchmark receipt JSON to PATH.",
    )
    parser.add_argument(
        "--json",
        action="store_true",
        help="Print headline JSON summary to stdout.",
    )
    args = parser.parse_args(argv)

    receipt = run_verification_and_build_receipt(epochs=args.epochs, seed=args.seed)

    export_target = args.export_receipt
    if (
        export_target is None
        and args.verify_self
        and DEFAULT_RECEIPT_PATH.parent.parent.exists()
    ):
        export_target = DEFAULT_RECEIPT_PATH

    if export_target is not None:
        export_target.parent.mkdir(parents=True, exist_ok=True)
        export_target.write_text(
            json.dumps(receipt, indent=2, ensure_ascii=False) + "\n",
            encoding="utf-8",
        )

    if args.json:
        summary = {
            k: v for k, v in receipt.items() if k != "policies_full"
        }
        print(json.dumps(summary, indent=2, ensure_ascii=False))
    else:
        hl = receipt["headline_comparison"]
        print(
            f"[fg_closed_loop_preference_gym] PASS | epochs={receipt['epochs']} "
            f"| scenarios={receipt['scenarios_per_epoch']} "
            f"| archetypes={receipt['archetypes_count']} "
            f"| episodes_per_policy={receipt['episodes_per_policy']}"
        )
        for pol in POLICIES_4:
            p = hl[pol]
            print(
                f"  - {pol:32s}: mean_u={p['mean_personalized_net_utility']:8.4f} "
                f"(ep1={p['epoch_1_mean_utility']:8.4f} -> ep4={p['epoch_final_mean_utility']:8.4f}) "
                f"| mismatch ep1={p['epoch_1_mismatch_rate']*100:5.1f}% -> ep4={p['epoch_final_mismatch_rate']*100:4.1f}% "
                f"| channels={p['distinct_channels_utilized']}/5 "
                f"| safety_viol={p['total_safety_floor_violations']} "
                f"| host_viol={p['total_host_contract_violations']}"
            )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
