#!/usr/bin/env python3
"""Selfware Mobile — Smart & Forgiving Context-Aware Coach & Reminder Engine.

100% Python 3.9+ stdlib-only (zero third-party packages; runs in a bare
`python3 -m venv --without-pip` environment with 0 B cloud egress).

Implements:
  1. `MessyInputNormalizer.normalize(raw_text, prefs)`:
     Gracefully expands typos, slang, and abbreviations (`nyc`, `sf`, `tmrw`,
     `2moro`, `20bucks`/`40bucks`, `calender`, `setings`, `wether`, `bday`,
     `expnese`, `pls`, `thx`, etc.) while preserving `prefs` context (`currency`,
     `city`, `quiet_hours`).
  2. `SmartCoachEngine`:
     - Local reminder & habit store (`0 B` cloud egress)
     - Bounded ring-buffer Undo stack (`MAX_UNDO_STACK = 32`)
     - 1-tap `snooze(item_id, preset in {"15m", "1h", "tomorrow"})`, `cancel`, `undo`
     - `L3_BURNABLE` volatile RAM-only wipe (`burn()`)
     - Context-aware "how to do things better" friction & micro-habit coaching
       (environmental noise/glare/baro, battery/thermal posture, recurring snoozes)
     - Strict Maxim of Quantity (`len(primary_reply) <= 280`,
       `len(detail_card) <= 420`, `len(quick_chips) <= 4`) and never-blame phrasing
     - Deterministic UX Theory scoring via `ux_theory_scorer.score_ux_trajectory`
"""

from __future__ import annotations

import dataclasses
import pathlib
import re
import sys
from typing import Any, Dict, List, Mapping, Optional, Sequence, Tuple

SCRIPT_DIR = pathlib.Path(__file__).resolve().parent
if str(SCRIPT_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPT_DIR))

import functiongemma_capability_extensions as fg6  # noqa: E402
import ux_theory_scorer as ux_scorer  # noqa: E402

SCHEMA_VERSION = "selfware.smart_forgiving_coach.v1"

MAX_UNDO_STACK: int = 32
MAX_COACH_INPUT_BYTES: int = 2_048
MAX_PRIMARY_REPLY_CHARS: int = 280
MAX_DETAIL_CARD_CHARS: int = 420
MAX_QUICK_CHIPS: int = 4

VALID_SNOOZE_PRESETS: Tuple[str, ...] = ("15m", "1h", "tomorrow")
SNOOZE_MINUTES: Dict[str, int] = {
    "15m": 15,
    "1h": 60,
    "tomorrow": 1440,
}

# Invisible Unicode scalars stripped cleanly without blaming the user
_INVISIBLE_SCALARS = frozenset(
    list(range(0x200B, 0x2010))
    + list(range(0x202A, 0x202F))
    + list(range(0x2066, 0x206A))
    + [0x00AD, 0xFEFF]
    + list(range(0xFE00, 0xFE10))
    + list(range(0xE0000, 0xE0080))
)

_CITY_EXPANSIONS: Tuple[Tuple[re.Pattern[str], str], ...] = (
    (re.compile(r"\bnyc\b", re.IGNORECASE), "New York"),
    (re.compile(r"\bsf\b", re.IGNORECASE), "San Francisco"),
    (re.compile(r"\bla\b", re.IGNORECASE), "Los Angeles"),
)

_DATE_EXPANSIONS: Tuple[Tuple[re.Pattern[str], str], ...] = (
    (re.compile(r"\b(?:tmrw|2moro|tomoro|tommorow)\b", re.IGNORECASE), "tomorrow"),
    (re.compile(r"\btdy\b", re.IGNORECASE), "today"),
)

_WORD_NORMALIZATIONS: Tuple[Tuple[re.Pattern[str], str, str], ...] = (
    (re.compile(r"\bcalender\b", re.IGNORECASE), "calendar", "typo_calendar"),
    (re.compile(r"\bsetings\b", re.IGNORECASE), "settings", "typo_settings"),
    (re.compile(r"\bwether\b", re.IGNORECASE), "weather", "shorthand"),
    (re.compile(r"\bbday\b", re.IGNORECASE), "birthday", "shorthand"),
    (re.compile(r"\b(?:expnese|expenxe|expens)\b", re.IGNORECASE), "expense", "typo_expense"),
    (re.compile(r"\bbudjet\b", re.IGNORECASE), "budget", "typo_budget"),
    (re.compile(r"\brecipie\b", re.IGNORECASE), "recipe", "typo_recipe"),
    (re.compile(r"\b(?:pls|plz)\b", re.IGNORECASE), "please", "shorthand"),
    (re.compile(r"\bthx\b", re.IGNORECASE), "thanks", "shorthand"),
    (re.compile(r"\bappt\b", re.IGNORECASE), "appointment", "shorthand"),
    (re.compile(r"\bmsg\b", re.IGNORECASE), "message", "shorthand"),
    (re.compile(r"\b(?:remnid|rmind)\b", re.IGNORECASE), "remind", "shorthand"),
)

_BUCKS_RE = re.compile(r"\b(\d+(?:\.\d+)?)\s*(?:bucks|dollars?)\b", re.IGNORECASE)
_QUID_RE = re.compile(r"\b(\d+(?:\.\d+)?)\s*(?:quid|pounds?)\b", re.IGNORECASE)
_EUROS_RE = re.compile(r"\b(\d+(?:\.\d+)?)\s*euros?\b", re.IGNORECASE)
_SYMBOL_AMOUNT_RE = re.compile(r"([\$€£])\s*(\d+(?:\.\d+)?)\b")
_TIME_RE = re.compile(r"\b(\d{1,2}(?::\d{2})?\s*(?:am|pm)|\d{1,2}:\d{2})\b", re.IGNORECASE)
_EXPLICIT_CITY_RE = re.compile(
    r"\b(New York|San Francisco|Los Angeles|London|Berlin|Prague|Tokyo|Paris|Madrid)\b",
    re.IGNORECASE,
)


def _clip_text(text: str, limit: int) -> str:
    cleaned = re.sub(r"\s+", " ", text).strip()
    if len(cleaned) <= limit:
        return cleaned
    if limit <= 3:
        return cleaned[:limit]
    return cleaned[: limit - 3].rstrip() + "..."


def _strip_invisible(text: str) -> str:
    return "".join(ch for ch in text if ord(ch) not in _INVISIBLE_SCALARS)


class MessyInputNormalizer:
    """Error-tolerant normalizer expanding typos, slang, and abbreviations with prefs context."""

    @staticmethod
    def normalize(
        raw_text: str,
        prefs: Optional[Mapping[str, Any]] = None,
    ) -> Dict[str, Any]:
        if not isinstance(raw_text, str):
            raise TypeError(f"raw_text must be str, got {type(raw_text).__name__}")
        raw_bytes = len(raw_text.encode("utf-8"))
        if raw_bytes > MAX_COACH_INPUT_BYTES:
            raise ValueError(
                f"Coach input size {raw_bytes} bytes exceeds bounded cap {MAX_COACH_INPUT_BYTES}"
            )

        prefs_map = dict(prefs or {})
        cleaned = _strip_invisible(raw_text).strip()
        normalized = cleaned
        messy_mappings: Dict[str, str] = {}
        entities: Dict[str, Any] = {}

        # 1. City abbreviations
        for rx, city_name in _CITY_EXPANSIONS:
            if rx.search(normalized):
                normalized = rx.sub(city_name, normalized)
                entities["city"] = city_name
                messy_mappings["city"] = city_name
        if "city" not in entities:
            m_city = _EXPLICIT_CITY_RE.search(normalized)
            if m_city:
                entities["city"] = m_city.group(1)

        # 2. Date shorthand
        for rx, date_word in _DATE_EXPANSIONS:
            if rx.search(normalized):
                normalized = rx.sub(date_word, normalized)
                entities["date"] = date_word
                messy_mappings["date"] = date_word

        # 3. Currency / amounts (respect prefs["currency"] for colloquial "bucks")
        pref_currency = str(prefs_map.get("currency") or "USD").strip().upper() or "USD"
        m_bucks = _BUCKS_RE.search(normalized)
        m_quid = _QUID_RE.search(normalized)
        m_euros = _EUROS_RE.search(normalized)
        m_sym = _SYMBOL_AMOUNT_RE.search(normalized)
        if m_bucks:
            amt = m_bucks.group(1)
            normalized = _BUCKS_RE.sub(rf"\1 {pref_currency}", normalized)
            entities["amount"] = amt
            entities["currency"] = pref_currency
            messy_mappings["amount"] = f"{amt} {pref_currency}"
        elif m_quid:
            amt = m_quid.group(1)
            normalized = _QUID_RE.sub(r"\1 GBP", normalized)
            entities["amount"] = amt
            entities["currency"] = "GBP"
            messy_mappings["amount"] = f"{amt} GBP"
        elif m_euros:
            amt = m_euros.group(1)
            normalized = _EUROS_RE.sub(r"\1 EUR", normalized)
            entities["amount"] = amt
            entities["currency"] = "EUR"
            messy_mappings["amount"] = f"{amt} EUR"
        elif m_sym:
            sym, amt = m_sym.group(1), m_sym.group(2)
            curr_map = {"$": "USD", "€": "EUR", "£": "GBP"}
            entities["amount"] = amt
            entities["currency"] = curr_map.get(sym, pref_currency)

        # 4. Time extraction
        m_time = _TIME_RE.search(normalized)
        if m_time:
            entities["time"] = m_time.group(1).lower().replace(" ", "")

        # 5. Typos & shorthand expansions
        for rx, canonical, tag in _WORD_NORMALIZATIONS:
            if rx.search(normalized):
                normalized = rx.sub(canonical, normalized)
                messy_mappings[tag] = canonical

        normalized = re.sub(r"\s+", " ", normalized).strip()

        # 6. Retain prefs context cleanly
        resolved_context: Dict[str, Any] = {}
        if prefs_map.get("currency"):
            resolved_context["currency"] = str(prefs_map["currency"]).upper()
        elif "currency" in entities:
            resolved_context["currency"] = entities["currency"]
        else:
            resolved_context["currency"] = "USD"

        if "city" in entities:
            resolved_context["city"] = entities["city"]
        elif prefs_map.get("city"):
            resolved_context["city"] = str(prefs_map["city"])

        if prefs_map.get("quiet_hours"):
            resolved_context["quiet_hours"] = prefs_map["quiet_hours"]

        if "date" in entities:
            resolved_context["date"] = entities["date"]
        if "time" in entities:
            resolved_context["time"] = entities["time"]
        if "amount" in entities:
            resolved_context["amount"] = entities["amount"]

        # 7. Intent classification
        low = normalized.lower()
        if any(tok in low for tok in ("undo", "revert", "go back")):
            intent = "undo"
        elif any(tok in low for tok in ("snooze", "later", "delay", "push back")):
            intent = "snooze"
        elif any(tok in low for tok in ("cancel", "delete", "drop", "remove")):
            intent = "cancel"
        elif "expense" in low or ("amount" in entities and any(w in low for w in ("coffee", "lunch", "dinner", "spend", "paid", "log"))):
            intent = "expense"
        elif "calendar" in low:
            intent = "calendar"
        elif "settings" in low:
            intent = "settings"
        elif "weather" in low:
            intent = "weather"
        elif any(tok in low for tok in ("better", "tip", "habit", "focus", "how to", "improve", "coach")):
            intent = "coach_tip"
        elif normalized:
            intent = "reminder"
        else:
            intent = "empty_gentle_prompt"

        return {
            "raw_text": raw_text,
            "normalized_text": normalized,
            "intent": intent,
            "entities": entities,
            "messy_mappings": messy_mappings,
            "resolved_context": resolved_context,
        }


@dataclasses.dataclass
class ReminderItem:
    item_id: str
    title: str
    due_label: str
    city: Optional[str] = None
    amount_text: Optional[str] = None
    status: str = "active"  # active | snoozed | cancelled | logged
    snooze_count: int = 0
    snoozed_minutes: int = 0
    category: str = "reminder"


@dataclasses.dataclass(frozen=True)
class UndoEntry:
    action_id: str
    kind: str
    item_id: str
    previous_snapshot: Optional[Dict[str, Any]]
    summary: str


class SmartCoachEngine:
    """Context-aware, forgiving productivity & micro-habit coaching engine (`0 B` cloud egress)."""

    def __init__(
        self,
        *,
        l3_burnable: bool = False,
        default_prefs: Optional[Mapping[str, Any]] = None,
    ) -> None:
        self.l3_burnable: bool = bool(l3_burnable)
        self.default_prefs: Dict[str, Any] = dict(default_prefs or {})
        self.reminders: Dict[str, ReminderItem] = {}
        self.undo_stack: List[UndoEntry] = []
        self._seq: int = 0
        self._burned: bool = False

    def _next_id(self, prefix: str) -> str:
        self._seq += 1
        return f"{prefix}_{self._seq:04d}"

    def _push_undo(
        self,
        kind: str,
        item_id: str,
        previous_item: Optional[ReminderItem],
        summary: str,
    ) -> str:
        action_id = self._next_id("act")
        snap = dataclasses.asdict(previous_item) if previous_item is not None else None
        self.undo_stack.append(
            UndoEntry(
                action_id=action_id,
                kind=kind,
                item_id=item_id,
                previous_snapshot=snap,
                summary=summary,
            )
        )
        # Enforce bounded ring-buffer cap
        while len(self.undo_stack) > MAX_UNDO_STACK:
            self.undo_stack.pop(0)
        return action_id

    @staticmethod
    def _build_coaching_tip(
        *,
        intent: str,
        env_context: Optional[Mapping[str, Any]],
        device_context: Optional[Mapping[str, Any]],
        max_snooze_count: int,
        quiet_hours: Any,
        due_label: Optional[str] = None,
    ) -> Tuple[str, Optional[str]]:
        """Generate a concise, never-blaming 'how to do things better' micro-habit tip."""
        env = dict(env_context or {})
        dev = dict(device_context or {})

        noise_db = env.get("noise_dbfs") or env.get("ambient_db")
        glare = bool(env.get("glare_detected", False))
        flicker = bool(env.get("flicker_detected", False))
        baro_alert = bool(env.get("baro_drop_alert", False))
        battery_pct = dev.get("battery_pct")
        charging = dev.get("charging", True)
        thermal_state = dev.get("thermal_state", 0)

        if max_snooze_count >= 2:
            return (
                "Notice you moved this twice — shrinking the first step to 2 minutes or shifting its time often helps it stick.",
                "recurring_snooze_micro_habit",
            )
        if glare or flicker or baro_alert:
            return (
                "High glare or pressure shift detected; high-contrast e-ink flat styling and a hydration break can ease strain.",
                "environmental_comfort_tip",
            )
        if isinstance(noise_db, (int, float)) and float(noise_db) > -20.0:
            return (
                "Room noise is elevated; switching to visual cards and a 15-minute focus block keeps things calm.",
                "acoustic_focus_tip",
            )
        if (isinstance(thermal_state, int) and thermal_state >= 3) or (
            not charging and isinstance(battery_pct, (int, float)) and float(battery_pct) < 20.0
        ):
            return (
                "Battery or thermal headroom is tight; keeping steps lightweight and local until plugged in saves power.",
                "device_headroom_tip",
            )
        if quiet_hours and due_label and any(tok in str(due_label).lower() for tok in ("11pm", "23:", "midnight", "1am")):
            return (
                "That falls near your quiet hours; shifting it to morning keeps evening rest uninterrupted.",
                "quiet_hours_alignment",
            )
        if intent == "expense":
            return (
                "Grouping small daily expenses into one quick evening review saves tapping each receipt.",
                "batch_micro_habit",
            )
        return (
            "Pairing a new reminder with an existing daily routine makes it easier to follow through.",
            "habit_stacking_tip",
        )

    def _score_turn(
        self,
        raw_text: str,
        primary_reply: str,
        quick_chips: Sequence[str],
        *,
        prefs: Optional[Mapping[str, Any]],
        messy_mappings: Mapping[str, str],
        tool_calls: Sequence[str],
        undo_available: bool,
    ) -> Dict[str, Any]:
        ctx_entities: Dict[str, Any] = {}
        for k in ("currency", "city", "date", "time", "amount"):
            if prefs and prefs.get(k):
                ctx_entities[k] = prefs[k]
        turns = [
            {"role": "user", "content": raw_text},
            {
                "role": "model",
                "content": "".join(tool_calls) + primary_reply,
                "quick_reply_chips": list(quick_chips),
                "undo_available": undo_available,
                "human_escalation_available": False,
                "dismissible": True,
                "normalized_entities": dict(messy_mappings),
            },
        ]
        return ux_scorer.score_ux_trajectory(turns, context_entities=ctx_entities)

    def _extract_reminder_title(self, normalized_text: str, entities: Mapping[str, Any]) -> str:
        text = normalized_text
        for key in ("city", "date", "time"):
            val = entities.get(key)
            if val:
                text = re.sub(rf"\b{re.escape(str(val))}\b", " ", text, flags=re.IGNORECASE)
        if entities.get("amount") and entities.get("currency"):
            text = re.sub(
                rf"\b{re.escape(str(entities['amount']))}\s*{re.escape(str(entities['currency']))}\b",
                " ",
                text,
                flags=re.IGNORECASE,
            )
        text = re.sub(r"\b(?:please|thanks|remind|me|to|for|log|in|at|on)\b", " ", text, flags=re.IGNORECASE)
        text = re.sub(r"\s+", " ", text).strip(" ,.-")
        return text or "Personal task"

    def process_turn(
        self,
        raw_text: str,
        *,
        prefs: Optional[Mapping[str, Any]] = None,
        env_context: Optional[Mapping[str, Any]] = None,
        device_context: Optional[Mapping[str, Any]] = None,
    ) -> Dict[str, Any]:
        """Process a raw (possibly messy) user turn with context awareness, tips, and bounded Undo."""
        self._burned = False
        merged_prefs = dict(self.default_prefs)
        if prefs:
            merged_prefs.update(prefs)

        norm = MessyInputNormalizer.normalize(raw_text, merged_prefs)
        intent = norm["intent"]
        entities = norm["entities"]
        resolved = norm["resolved_context"]
        messy_mappings = norm["messy_mappings"]

        tool_calls: List[str] = []
        created_item: Optional[ReminderItem] = None
        action_id: Optional[str] = None

        due_parts = [p for p in (resolved.get("date"), resolved.get("time")) if p]
        due_label = " ".join(due_parts) if due_parts else "today"
        city_val = resolved.get("city")
        amt_str = (
            f"{resolved['amount']} {resolved['currency']}"
            if resolved.get("amount")
            else None
        )

        if intent == "undo":
            undo_res = self.undo()
            return undo_res

        if intent == "snooze":
            active = [r for r in self.reminders.values() if r.status in ("active", "snoozed")]
            if active:
                target = active[-1]
                preset = "tomorrow" if "tomorrow" in norm["normalized_text"].lower() else (
                    "1h" if "1h" in norm["normalized_text"].lower() else "15m"
                )
                return self.snooze(target.item_id, preset)
            primary_reply = "No active reminders to snooze right now. Want me to add one for today? You can undo anytime."
            chips = ["Add reminder", "Show tip", "Cancel"]
            tip, tip_kind = self._build_coaching_tip(
                intent="coach_tip",
                env_context=env_context,
                device_context=device_context,
                max_snooze_count=0,
                quiet_hours=resolved.get("quiet_hours"),
            )
            detail_card = _clip_text(tip, MAX_DETAIL_CARD_CHARS)

        elif intent == "cancel":
            active = [r for r in self.reminders.values() if r.status in ("active", "snoozed")]
            if active:
                return self.cancel(active[-1].item_id)
            primary_reply = "Nothing is scheduled to cancel right now. Let's add a reminder whenever you're ready."
            chips = ["Add reminder", "Show tip"]
            tip, tip_kind = self._build_coaching_tip(
                intent="coach_tip",
                env_context=env_context,
                device_context=device_context,
                max_snooze_count=0,
                quiet_hours=resolved.get("quiet_hours"),
            )
            detail_card = _clip_text(tip, MAX_DETAIL_CARD_CHARS)

        elif intent == "expense":
            item_id = self._next_id("exp")
            title = self._extract_reminder_title(norm["normalized_text"], entities)
            created_item = ReminderItem(
                item_id=item_id,
                title=title,
                due_label=due_label,
                city=city_val,
                amount_text=amt_str or f"0 {resolved['currency']}",
                status="logged",
                category="expense",
            )
            self.reminders[item_id] = created_item
            action_id = self._push_undo("create_expense", item_id, None, f"Logged expense {title}")
            call_str = fg6.format_fg_v6_call(
                "recall_app_archetype",
                {"archetype": "copilot_net_worth_ledger", "palette": "nordic_frost"},
            )
            tool_calls.append(call_str)
            loc_part = f" in {city_val}" if city_val else ""
            primary_reply = _clip_text(
                f"Logged {created_item.amount_text} expense ({title}){loc_part} for {due_label} on-device. You can undo anytime.",
                MAX_PRIMARY_REPLY_CHARS,
            )
            tip, tip_kind = self._build_coaching_tip(
                intent="expense",
                env_context=env_context,
                device_context=device_context,
                max_snooze_count=0,
                quiet_hours=resolved.get("quiet_hours"),
                due_label=due_label,
            )
            detail_card = _clip_text(f"Tip: {tip}", MAX_DETAIL_CARD_CHARS)
            chips = ["Undo", "Snooze 1h", "Show tip", "Cancel"]

        elif intent in ("calendar", "settings", "weather"):
            archetype_map = {
                "calendar": "tiimo_visual_timeline",
                "settings": "home_assistant_lan_dashboard",
                "weather": "tripit_itinerary_timeline",
            }
            call_str = fg6.format_fg_v6_call(
                "recall_app_archetype",
                {"archetype": archetype_map[intent], "palette": "nordic_frost"},
            )
            tool_calls.append(call_str)
            loc_part = f" for {city_val}" if city_val else ""
            primary_reply = _clip_text(
                f"Here's your offline {intent}{loc_part} ({due_label}). Want me to adjust anything? You can undo anytime.",
                MAX_PRIMARY_REPLY_CHARS,
            )
            tip, tip_kind = self._build_coaching_tip(
                intent=intent,
                env_context=env_context,
                device_context=device_context,
                max_snooze_count=0,
                quiet_hours=resolved.get("quiet_hours"),
                due_label=due_label,
            )
            detail_card = _clip_text(f"Tip: {tip}", MAX_DETAIL_CARD_CHARS)
            chips = ["Snooze 15m", "Show tip", "Undo", "Cancel"]

        elif intent == "coach_tip":
            max_snoozes = max((r.snooze_count for r in self.reminders.values()), default=0)
            tip, tip_kind = self._build_coaching_tip(
                intent="coach_tip",
                env_context=env_context,
                device_context=device_context,
                max_snooze_count=max_snoozes,
                quiet_hours=resolved.get("quiet_hours"),
                due_label=due_label,
            )
            primary_reply = _clip_text(f"Here's a quick habit idea: {tip}", MAX_PRIMARY_REPLY_CHARS)
            detail_card = _clip_text(
                f"Context-aware coaching runs locally with zero cloud egress. {tip}",
                MAX_DETAIL_CARD_CHARS,
            )
            chips = ["Snooze 1h", "Add reminder", "Undo", "Cancel"]

        elif intent == "empty_gentle_prompt":
            tip, tip_kind = self._build_coaching_tip(
                intent="coach_tip",
                env_context=env_context,
                device_context=device_context,
                max_snooze_count=0,
                quiet_hours=resolved.get("quiet_hours"),
            )
            loc_part = f" in {city_val}" if city_val else ""
            primary_reply = _clip_text(
                f"Let's set up a quick reminder or tip{loc_part} ({resolved['currency']}). Want me to schedule something for tomorrow?",
                MAX_PRIMARY_REPLY_CHARS,
            )
            detail_card = _clip_text(f"Tip: {tip}", MAX_DETAIL_CARD_CHARS)
            chips = ["Tomorrow 9am", "Show tip", "Cancel"]

        else:  # reminder
            item_id = self._next_id("rem")
            title = self._extract_reminder_title(norm["normalized_text"], entities)
            created_item = ReminderItem(
                item_id=item_id,
                title=title,
                due_label=due_label,
                city=city_val,
                amount_text=amt_str,
                status="active",
                category="reminder",
            )
            self.reminders[item_id] = created_item
            action_id = self._push_undo("create_reminder", item_id, None, f"Added reminder {title}")
            call_str = fg6.format_fg_v6_call(
                "recall_app_archetype",
                {"archetype": "tiimo_visual_timeline", "palette": "nordic_frost"},
            )
            tool_calls.append(call_str)
            loc_part = f" in {city_val}" if city_val else ""
            amt_part = f" ({amt_str})" if amt_str else ""
            primary_reply = _clip_text(
                f"Saved reminder: {title}{amt_part}{loc_part} for {due_label} on-device. You can undo or snooze anytime.",
                MAX_PRIMARY_REPLY_CHARS,
            )
            tip, tip_kind = self._build_coaching_tip(
                intent="reminder",
                env_context=env_context,
                device_context=device_context,
                max_snooze_count=0,
                quiet_hours=resolved.get("quiet_hours"),
                due_label=due_label,
            )
            detail_card = _clip_text(f"Tip: {tip}", MAX_DETAIL_CARD_CHARS)
            chips = ["Snooze 15m", "Snooze 1h", "Tomorrow", "Undo"]

        undo_avail = len(self.undo_stack) > 0
        # Ensure messy canonical expansions stay visible for scorer + user clarity
        ux_score = self._score_turn(
            raw_text,
            primary_reply,
            chips,
            prefs=merged_prefs,
            messy_mappings=messy_mappings,
            tool_calls=tool_calls,
            undo_available=undo_avail,
        )

        return {
            "schema_version": SCHEMA_VERSION,
            "intent": intent,
            "normalized": norm,
            "item": dataclasses.asdict(created_item) if created_item else None,
            "action_id": action_id,
            "primary_reply": primary_reply,
            "detail_card": detail_card,
            "quick_chips": chips[:MAX_QUICK_CHIPS],
            "undo_available": undo_avail,
            "undo_stack_depth": len(self.undo_stack),
            "coaching_tip_kind": tip_kind,
            "fg_v6_tool_calls": tool_calls,
            "ux_score": ux_score,
            "l3_burnable": self.l3_burnable,
            "persisted_disk_bytes": 0 if self.l3_burnable else None,
            "cloud_egress_bytes": 0,
        }

    def snooze(self, item_id: str, preset: str) -> Dict[str, Any]:
        """One-tap snooze supporting presets `{'15m', '1h', 'tomorrow'}` with Undo support."""
        if preset not in VALID_SNOOZE_PRESETS:
            raise ValueError(f"Unsupported snooze preset {preset!r}; expected one of {VALID_SNOOZE_PRESETS}")
        if item_id not in self.reminders:
            raise KeyError(f"Reminder {item_id!r} not found")

        cur = self.reminders[item_id]
        prev_copy = dataclasses.replace(cur)
        action_id = self._push_undo("snooze", item_id, prev_copy, f"Snoozed {cur.title} by {preset}")

        cur.status = "snoozed"
        cur.snooze_count += 1
        cur.snoozed_minutes += SNOOZE_MINUTES[preset]
        cur.due_label = f"tomorrow" if preset == "tomorrow" else f"{cur.due_label} (+{preset})"

        tip, tip_kind = self._build_coaching_tip(
            intent="reminder",
            env_context=None,
            device_context=None,
            max_snooze_count=cur.snooze_count,
            quiet_hours=self.default_prefs.get("quiet_hours"),
            due_label=cur.due_label,
        )
        primary_reply = _clip_text(
            f"Adjusted '{cur.title}' by {preset} on-device. You can undo anytime.",
            MAX_PRIMARY_REPLY_CHARS,
        )
        detail_card = _clip_text(f"Tip: {tip}", MAX_DETAIL_CARD_CHARS)
        chips = ["Undo", "Snooze 1h", "Cancel"]
        ux_score = self._score_turn(
            f"snooze {preset}",
            primary_reply,
            chips,
            prefs=self.default_prefs,
            messy_mappings={},
            tool_calls=(),
            undo_available=True,
        )
        return {
            "schema_version": SCHEMA_VERSION,
            "intent": "snooze",
            "item": dataclasses.asdict(cur),
            "action_id": action_id,
            "preset": preset,
            "primary_reply": primary_reply,
            "detail_card": detail_card,
            "quick_chips": chips,
            "undo_available": True,
            "undo_stack_depth": len(self.undo_stack),
            "coaching_tip_kind": tip_kind,
            "ux_score": ux_score,
            "cloud_egress_bytes": 0,
        }

    def cancel(self, item_id: str) -> Dict[str, Any]:
        """Cancel a reminder safely with Undo support."""
        if item_id not in self.reminders:
            raise KeyError(f"Reminder {item_id!r} not found")
        cur = self.reminders[item_id]
        prev_copy = dataclasses.replace(cur)
        action_id = self._push_undo("cancel", item_id, prev_copy, f"Cancelled {cur.title}")
        cur.status = "cancelled"
        primary_reply = _clip_text(
            f"Cancelled '{cur.title}' safely on-device. You can undo anytime.",
            MAX_PRIMARY_REPLY_CHARS,
        )
        detail_card = _clip_text(
            "Cancelled items remain reversible in your local undo stack.",
            MAX_DETAIL_CARD_CHARS,
        )
        chips = ["Undo", "Add reminder"]
        ux_score = self._score_turn(
            "cancel",
            primary_reply,
            chips,
            prefs=self.default_prefs,
            messy_mappings={},
            tool_calls=(),
            undo_available=True,
        )
        return {
            "schema_version": SCHEMA_VERSION,
            "intent": "cancel",
            "item": dataclasses.asdict(cur),
            "action_id": action_id,
            "primary_reply": primary_reply,
            "detail_card": detail_card,
            "quick_chips": chips,
            "undo_available": True,
            "undo_stack_depth": len(self.undo_stack),
            "ux_score": ux_score,
            "cloud_egress_bytes": 0,
        }

    def undo(self, action_id: Optional[str] = None) -> Dict[str, Any]:
        """Undo the latest (or specified) action cleanly."""
        if not self.undo_stack:
            primary_reply = "Nothing to undo right now. Let's add or update a reminder whenever you're ready."
            chips = ["Add reminder", "Show tip"]
            ux_score = self._score_turn(
                "undo",
                primary_reply,
                chips,
                prefs=self.default_prefs,
                messy_mappings={},
                tool_calls=(),
                undo_available=False,
            )
            return {
                "schema_version": SCHEMA_VERSION,
                "intent": "undo",
                "undone": False,
                "item": None,
                "primary_reply": primary_reply,
                "detail_card": "Local undo stack is empty.",
                "quick_chips": chips,
                "undo_available": False,
                "undo_stack_depth": 0,
                "ux_score": ux_score,
                "cloud_egress_bytes": 0,
            }

        if action_id is None:
            entry = self.undo_stack.pop()
        else:
            idx = next((i for i, e in enumerate(self.undo_stack) if e.action_id == action_id), None)
            if idx is None:
                raise KeyError(f"Undo action_id {action_id!r} not found in bounded stack")
            entry = self.undo_stack.pop(idx)

        restored_item: Optional[Dict[str, Any]] = None
        if entry.previous_snapshot is None:
            self.reminders.pop(entry.item_id, None)
        else:
            restored = ReminderItem(**entry.previous_snapshot)
            self.reminders[entry.item_id] = restored
            restored_item = dataclasses.asdict(restored)

        primary_reply = _clip_text(
            f"Undid '{entry.summary}' and restored your previous state cleanly.",
            MAX_PRIMARY_REPLY_CHARS,
        )
        chips = ["Add reminder", "Show tip", "Undo"] if self.undo_stack else ["Add reminder", "Show tip"]
        ux_score = self._score_turn(
            "undo",
            primary_reply,
            chips,
            prefs=self.default_prefs,
            messy_mappings={},
            tool_calls=(),
            undo_available=bool(self.undo_stack),
        )
        return {
            "schema_version": SCHEMA_VERSION,
            "intent": "undo",
            "undone": True,
            "undone_action_id": entry.action_id,
            "item": restored_item,
            "primary_reply": primary_reply,
            "detail_card": _clip_text(
                f"Restored state from action {entry.action_id} on-device.",
                MAX_DETAIL_CARD_CHARS,
            ),
            "quick_chips": chips[:MAX_QUICK_CHIPS],
            "undo_available": len(self.undo_stack) > 0,
            "undo_stack_depth": len(self.undo_stack),
            "ux_score": ux_score,
            "cloud_egress_bytes": 0,
        }

    def burn(self) -> Dict[str, Any]:
        """L3_BURNABLE volatile RAM-only wipe clearing all reminders, undo stack, and prefs."""
        cleared_reminders = len(self.reminders)
        cleared_undo = len(self.undo_stack)
        for item in self.reminders.values():
            item.title = ""
            item.due_label = ""
            item.city = None
            item.amount_text = None
        self.reminders.clear()
        self.undo_stack.clear()
        self.default_prefs.clear()
        self._burned = True
        return {
            "schema_version": SCHEMA_VERSION,
            "tier": "l3_burnable",
            "burned": True,
            "cleared_reminders": cleared_reminders,
            "cleared_undo_entries": cleared_undo,
            "persisted_disk_bytes": 0,
            "cloud_egress_bytes": 0,
        }
