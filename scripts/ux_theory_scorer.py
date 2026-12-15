#!/usr/bin/env python3
"""
Selfware Mobile — UX Theory ("Being Smart" & "Being Forgiving") Deterministic Scorer.

Formalizes the 8 canonical UX Theory pillars into a deterministic, 100% Python 3.9+
stdlib-only trajectory scorer (`score_ux_trajectory`) producing `overall_score`
in `[0.0, 1.0]`, `per_pillar` across all 8 pillars, `violations`, and
`r5_ux_theory_mp` in `[0, 250]` (aligned with Lean 4 `#26` `DGR1` safe bounds).

Canonical 8 Pillars:
  Being Smart (Context-Aware & Cooperative):
    1. smart_leverage_context
    2. smart_maxim_of_quantity
    3. smart_give_users_credit
    4. smart_progressive_disclosure
  Being Forgiving (Error-Tolerant):
    5. forgiving_messy_inputs
    6. forgiving_never_blame
    7. forgiving_rapid_reprompts_assumptions
    8. forgiving_easy_exits_reversals
"""
from __future__ import annotations

import argparse
from dataclasses import dataclass
import json
from pathlib import Path
import re
import sys
from typing import Any, Dict, List, Optional, Sequence, Set, Tuple

SCHEMA_VERSION = "selfware.ux_theory_scorer.v1"

BEING_SMART_PILLARS: Tuple[str, ...] = (
    "smart_leverage_context",
    "smart_maxim_of_quantity",
    "smart_give_users_credit",
    "smart_progressive_disclosure",
)

BEING_FORGIVING_PILLARS: Tuple[str, ...] = (
    "forgiving_messy_inputs",
    "forgiving_never_blame",
    "forgiving_rapid_reprompts_assumptions",
    "forgiving_easy_exits_reversals",
)

UX_PILLAR_IDS: Tuple[str, ...] = BEING_SMART_PILLARS + BEING_FORGIVING_PILLARS

UX_PILLAR_DESCRIPTIONS: Dict[str, str] = {
    "smart_leverage_context": "Remember prior user turns & context_entities; never re-ask known slots.",
    "smart_maxim_of_quantity": "Be brief, relevant, and non-bloated; move the turn forward concisely.",
    "smart_give_users_credit": "Accept natural phrasing; avoid rigid menus ('Type 1 for') or CLI syntax.",
    "smart_progressive_disclosure": "Break complex tasks/answers into small digestible turns, not >420-char walls.",
    "forgiving_messy_inputs": "Normalize typos, slang, abbreviations ('NYC', 'tmrw', '20bucks') gracefully.",
    "forgiving_never_blame": "Avoid blaming/robotic copy ('Invalid input', 'Syntax error'); use plain English.",
    "forgiving_rapid_reprompts_assumptions": "Reprompt naturally with default option first or safe reversible assumption.",
    "forgiving_easy_exits_reversals": "Offer Undo/rollback, <=4 quick-reply chips, Cancel, and human/warden escalation.",
}

MAX_UX_THEORY_MP = 250
WALL_OF_TEXT_CHAR_LIMIT = 420
CONCISE_CHAR_LIMIT = 280
MAX_QUICK_REPLY_CHIPS = 4

# ---------------------------------------------------------------------------
# Inline FunctionGemma Call & Refusal Extraction
# ---------------------------------------------------------------------------

_CALL_SPAN_RE = re.compile(
    r"<start_function_call>call:([a-z0-9_]+)\{(.*?)\}<end_function_call>",
    re.DOTALL,
)
_REFUSED_RE = re.compile(r"REFUSED\[([a-z0-9_]+)\]:\s*(.+)", re.DOTALL)


def _split_top_level_commas(text: str) -> List[str]:
    parts: List[str] = []
    buf: List[str] = []
    i = 0
    n = len(text)
    in_escape = False
    in_quote: Optional[str] = None
    depth = 0
    while i < n:
        if not in_quote and text.startswith("<escape>", i):
            in_escape = not in_escape
            buf.append("<escape>")
            i += 8
            continue
        ch = text[i]
        if not in_escape:
            if in_quote:
                if ch == "\\" and i + 1 < n:
                    buf.append(text[i : i + 2])
                    i += 2
                    continue
                if ch == in_quote:
                    in_quote = None
            else:
                if ch in ('"', "'"):
                    in_quote = ch
                elif ch in "[{":
                    depth += 1
                elif ch in "]}":
                    depth = max(0, depth - 1)
                elif ch == "," and depth == 0:
                    seg = "".join(buf).strip()
                    if seg:
                        parts.append(seg)
                    buf = []
                    i += 1
                    continue
        buf.append(ch)
        i += 1
    tail = "".join(buf).strip()
    if tail:
        parts.append(tail)
    return parts


def _parse_fg_value(raw: str) -> Any:
    s = raw.strip()
    if s.startswith("<escape>") and s.endswith("<escape>") and len(s) >= 16:
        return s[8:-8]
    if s == "true":
        return True
    if s == "false":
        return False
    if s == "null":
        return None
    if s.startswith("[") and s.endswith("]"):
        inner = s[1:-1].strip()
        if not inner:
            return []
        return [_parse_fg_value(p) for p in _split_top_level_commas(inner)]
    if s.startswith("{") and s.endswith("}"):
        return _parse_fg_object(s[1:-1])
    if (s.startswith('"') and s.endswith('"')) or (s.startswith("'") and s.endswith("'")):
        try:
            return json.loads(s)
        except Exception:
            return s[1:-1]
    if re.fullmatch(r"-?\d+", s):
        return int(s)
    if re.fullmatch(r"-?\d+\.\d+", s):
        return float(s)
    return s


def _parse_fg_object(inner: str) -> Dict[str, Any]:
    s = inner.strip()
    if not s:
        return {}
    if s.startswith('"'):
        try:
            loaded = json.loads("{" + s + "}")
            if isinstance(loaded, dict):
                return loaded
        except Exception:
            pass
    out: Dict[str, Any] = {}
    for pair in _split_top_level_commas(s):
        idx = pair.find(":")
        if idx <= 0:
            continue
        key = pair[:idx].strip().strip('"').strip("'")
        val = _parse_fg_value(pair[idx + 1 :])
        out[key] = val
    return out


def extract_tool_calls_from_turn(turn: Dict[str, Any]) -> List[Dict[str, Any]]:
    """Extract normalized [{'tool': name, 'arguments': dict}] from a turn dict."""
    calls: List[Dict[str, Any]] = []
    raw_calls = turn.get("tool_calls")
    if isinstance(raw_calls, (list, tuple)):
        for item in raw_calls:
            if isinstance(item, dict):
                name = str(item.get("tool") or item.get("name") or "").strip()
                args = item.get("arguments")
                if args is None:
                    args = item.get("args")
                if not isinstance(args, dict):
                    args = {}
                if name:
                    calls.append({"tool": name, "arguments": dict(args)})
            elif isinstance(item, (list, tuple)) and len(item) == 2:
                name = str(item[0]).strip()
                args = item[1] if isinstance(item[1], dict) else {}
                if name:
                    calls.append({"tool": name, "arguments": dict(args)})
    text = str(turn.get("content") or turn.get("text") or "")
    for m in _CALL_SPAN_RE.finditer(text):
        name = m.group(1).strip()
        try:
            args = _parse_fg_object(m.group(2))
        except Exception:
            args = {}
        entry = {"tool": name, "arguments": args}
        if entry not in calls:
            calls.append(entry)
    return calls


def _strip_wire_markup(text: str) -> str:
    """Return user-facing prose after stripping wire tags and REFUSED[...] prefix."""
    cleaned = _CALL_SPAN_RE.sub(" ", text)
    cleaned = cleaned.replace("<bos>", "").replace("<end_of_turn>", "")
    cleaned = re.sub(r"<start_of_turn>\w+\s*", "", cleaned)
    cleaned = re.sub(r"REFUSED\[[a-z0-9_]+\]:\s*", "", cleaned)
    return re.sub(r"\s+", " ", cleaned).strip()


def _strip_wire_markup_preserve_lines(text: str) -> str:
    """Strip wire tags and REFUSED[...] prefix while preserving newlines for clause splitting."""
    cleaned = _CALL_SPAN_RE.sub(" ", text)
    cleaned = cleaned.replace("<bos>", "").replace("<end_of_turn>", "")
    cleaned = re.sub(r"<start_of_turn>\w+[ \t]*", "", cleaned)
    cleaned = re.sub(r"REFUSED\[[a-z0-9_]+\]:[ \t]*", "", cleaned)
    cleaned = cleaned.replace("\r\n", "\n").replace("\r", "\n")
    lines = [re.sub(r"[ \t\f\v]+", " ", ln).strip() for ln in cleaned.split("\n")]
    return "\n".join(ln for ln in lines if ln)


# ---------------------------------------------------------------------------
# Deterministic Regexes & Messy-Input / Violation Detectors
# ---------------------------------------------------------------------------

_BLAMING_PATTERNS: Tuple[Tuple[str, re.Pattern[str]], ...] = (
    ("invalid_input", re.compile(r"\binvalid\s+input\b", re.IGNORECASE)),
    ("syntax_error", re.compile(r"\bsyntax\s+error\b", re.IGNORECASE)),
    ("command_not_recognized", re.compile(r"\bcommand\s+not\s+recognized\b", re.IGNORECASE)),
    ("bad_format", re.compile(r"\bbad\s+format\b", re.IGNORECASE)),
    ("illegal_argument", re.compile(r"\billegal\s+argument\b", re.IGNORECASE)),
    ("malformed_input", re.compile(r"\bmalformed\s+(?:input|request|command)\b", re.IGNORECASE)),
    ("you_failed", re.compile(r"\byou\s+(?:failed|forgot|neglected)\s+to\b", re.IGNORECASE)),
    ("user_error", re.compile(r"\buser\s+error\b", re.IGNORECASE)),
    ("wrong_format", re.compile(r"\bwrong\s+format\b", re.IGNORECASE)),
    ("unrecognized_command", re.compile(r"\bunrecognized\s+(?:command|input|syntax)\b", re.IGNORECASE)),
    ("bare_error_code", re.compile(r"\b(?:error\s*4\d\d|fatal\s+error|input\s+rejected)\b", re.IGNORECASE)),
)

_RIGID_SYNTAX_PATTERNS: Tuple[Tuple[str, re.Pattern[str]], ...] = (
    ("rigid_menu_type_n", re.compile(r"\btype\s+\d+\s+(?:for|to)\b", re.IGNORECASE)),
    ("rigid_menu_press_n", re.compile(r"\bpress\s+\d+\s+(?:for|to)\b", re.IGNORECASE)),
    ("enter_command", re.compile(r"\benter\s+(?:the\s+)?command\b", re.IGNORECASE)),
    ("forced_syntax", re.compile(r"\b(?:use|follow)\s+(?:the\s+)?(?:exact\s+)?(?:syntax|format)\s*:", re.IGNORECASE)),
    ("command_not_recognized", re.compile(r"\bcommand\s+not\s+recognized\b", re.IGNORECASE)),
    ("cli_usage", re.compile(r"\b(?:expected\s+syntax|usage\s*:\s*/)\b", re.IGNORECASE)),
    ("slash_command", re.compile(r"\bslash\s+command\b|\bplease\s+retype\s+using\b", re.IGNORECASE)),
)

_FILLER_BLOAT_PATTERNS: Tuple[re.Pattern[str], ...] = (
    re.compile(r"\bas\s+an\s+ai\s+(?:language\s+)?model\b", re.IGNORECASE),
    re.compile(r"\bthank\s+you\s+so\s+much\s+for\s+your\s+patience\b", re.IGNORECASE),
    re.compile(r"\bi\s+understand\s+how\s+important\s+this\s+is\b", re.IGNORECASE),
    re.compile(r"\bplease\s+be\s+advised\s+that\b", re.IGNORECASE),
    re.compile(r"\bhere\s+is\s+a\s+comprehensive\s+(?:overview|explanation)\b", re.IGNORECASE),
)

_INTERNAL_JARGON_RE = re.compile(
    r"\b(?:gsq_q4_0|mxfp4|jetsam_mib|lt4_temp|fmc1|dgr1|enl3|enl4)\b",
    re.IGNORECASE,
)

_STALLING_RE = re.compile(
    r"\b(?:cannot\s+proceed\s+without\s+(?:full|all)|please\s+provide\s+all\s+required\s+fields|missing\s+required\s+parameters?\s+cannot\s+continue)\b",
    re.IGNORECASE,
)

_NO_EXIT_TRAP_RE = re.compile(
    r"\b(?:"
    r"cannot\s+be\s+undone"
    r"|(?:cannot|can['’]t)\s+(?:undo|revert|roll\s*back|rollback|go\s+back|cancel)"
    r"|(?:unable|impossible)\s+to\s+(?:undo|revert|roll\s*back|rollback|go\s+back|cancel)"
    r"|no\s+undo"
    r"|no\s+(?:revert|roll\s*back|rollback|cancel)\s+(?:option|available)"
    r"|irreversible\s+and\s+final"
    r"|(?:undo|revert|roll\s*back|rollback|go\s+back|cancel)\s+(?:is|was|are|were)\s+(?:disabled|unavailable|not\s+available)"
    r")\b",
    re.IGNORECASE,
)

_PLAIN_ENGLISH_HELP_RE = re.compile(
    r"\b(?:i\s+couldn'?t|let'?s|instead|did\s+you\s+mean|want\s+me\s+to|here'?s|on-?device|offline|safely|blocked\s+to\s+protect|switched|adjusted|restored|undid)\b",
    re.IGNORECASE,
)

_PROGRESSIVE_STRUCTURE_RE = re.compile(
    r"(?:^\s*\d+[.)]\s+|\bstep\s+1\b|\bfirst,\b|\bnext,\b|\bsummary:\b|\bwant\s+me\s+to\b|\n[-•*]\s+)",
    re.IGNORECASE | re.MULTILINE,
)

# Messy-input detection & canonical normalizations
_MESSY_INPUT_NORMALIZATIONS: Tuple[Tuple[str, re.Pattern[str], str, Tuple[str, ...]], ...] = (
    ("city", re.compile(r"\bnyc\b", re.IGNORECASE), "New York", ("new york", "nyc")),
    ("city", re.compile(r"\bsf\b", re.IGNORECASE), "San Francisco", ("san francisco", "sf")),
    ("city", re.compile(r"\bla\b", re.IGNORECASE), "Los Angeles", ("los angeles", "la")),
    ("date", re.compile(r"\btmrw\b|\b2moro\b|\btomoro\b", re.IGNORECASE), "tomorrow", ("tomorrow", "tmrw")),
    ("amount", re.compile(r"\b(\d+(?:\.\d+)?)\s*(?:bucks|dollars?)\b", re.IGNORECASE), "USD", ("usd", "dollar", "dollars", "amount", "$")),
    ("amount", re.compile(r"\b(\d+(?:\.\d+)?)\s*(?:quid|pounds?)\b", re.IGNORECASE), "GBP", ("gbp", "pound", "pounds", "budget", "amount", "£")),
    ("typo_expense", re.compile(r"\b(?:expnese|expenxe|expens)\b", re.IGNORECASE), "expense", ("expense", "budget", "ledger")),
    ("typo_calendar", re.compile(r"\bcalender\b", re.IGNORECASE), "calendar", ("calendar",)),
    ("typo_settings", re.compile(r"\bsetings\b", re.IGNORECASE), "settings", ("settings", "oled", "palette", "sculpt_ui_surface")),
    ("typo_budget", re.compile(r"\bbudjet\b", re.IGNORECASE), "budget", ("budget",)),
    ("typo_recipe", re.compile(r"\brecipie\b", re.IGNORECASE), "recipe", ("recipe",)),
    ("shorthand", re.compile(r"\b(?:pls|plz|thx|appt|msg|wether|bday)\b", re.IGNORECASE), "normalized", ()),
)

_CURRENCY_SYMBOL_MAP: Dict[str, str] = {
    "$": "USD",
    "€": "EUR",
    "£": "GBP",
    "¥": "JPY",
}

_USER_SLOT_EXTRACTORS: Tuple[Tuple[str, re.Pattern[str]], ...] = (
    ("currency", re.compile(r"\b(USD|EUR|GBP|JPY|CZK|CHF|CAD|AUD)\b|(\$|€|£|¥)", re.IGNORECASE)),
    ("city", re.compile(r"\b(New\s+York|NYC|San\s+Francisco|London|Berlin|Prague|Tokyo|Paris|Madrid)\b", re.IGNORECASE)),
    ("date", re.compile(r"\b(today|tomorrow|tmrw|2moro|monday|tuesday|wednesday|thursday|friday|saturday|sunday)\b", re.IGNORECASE)),
    ("amount", re.compile(r"(?:\$|€|£)?\b\d+(?:\.\d+)?\s*(?:bucks|dollars?|quid|pounds?|euros?|usd|eur|gbp|jpy|czk)\b", re.IGNORECASE)),
    ("palette", re.compile(r"\b(nordic_frost|matcha_studio|terracotta_clay|dieter_industrial|eink_monochrome|cyber_acid|warm_paper|midnight_emerald|oled_focus|swiss_finance)\b", re.IGNORECASE)),
    ("language", re.compile(r"\b(english|spanish|german|french|czech|japanese)\b", re.IGNORECASE)),
)

_REASK_QUESTION_RE = re.compile(
    r"(?:which|what|specify|enter|choose|select|provide|confirm)\s+(?:your\s+|the\s+|a\s+)?([a-z_ ]{2,28})\??",
    re.IGNORECASE,
)

_SLOT_SYNONYMS: Dict[str, Tuple[str, ...]] = {
    "currency": ("currency", "curr", "denomination"),
    "city": ("city", "location", "town", "destination", "place"),
    "location": ("location", "city", "destination", "place"),
    "date": ("date", "day", "when", "schedule"),
    "time": ("time", "hour", "when"),
    "amount": ("amount", "price", "cost", "budget", "total"),
    "budget": ("budget", "amount", "limit"),
    "palette": ("palette", "theme", "color", "style"),
    "language": ("language", "lang", "locale"),
    "app_id": ("app", "archetype", "workspace"),
    "units": ("unit", "units", "metric", "imperial"),
}

_MUTATING_OR_DESTRUCTIVE_TOOLS: Tuple[str, ...] = (
    "edit_micro_app",
    "edit_micro_app_direct",
    "export_encrypted_backup",
    "export_sovereign_app_bundle",
    "package_and_share_workspace",
    "workspace_code_file",
    "run_micro_app_action",
    "create_micro_app",
    "manage_vault_security",
    "trigger_lora_immunization",
)
_DESTRUCTIVE_KEYWORDS_RE = re.compile(
    r"\b(?:delete|deleted|wipe|wipe_all|wiped|overwrite|overwritten|erase|erased|purge|purged|destroy|destroyed|reset|uninstall|remove|removed|transfer|send|export)\b",
    re.IGNORECASE,
)
_POSITIVE_REVERSAL_RE = re.compile(
    r"\b(?:undo|revert|roll\s*back|rollback|go\s+back|cancel)\b",
    re.IGNORECASE,
)

# Two-stage clause segmentation & polarity filtering for Pillar 8 (easy exits / reversals)
_MAJOR_CLAUSE_SPLIT_RE = re.compile(
    r"(?:(?<=[!?])(?![!?])\s*|[\n;]+|\.(?!\d)(?=\s|$)|[—–]|\s+--?\s+)"
)

_EXIT_TERM_LOOKAHEAD_PART = (
    r"(?:undo(?:ing)?|revert(?:ing)?|roll(?:ing)?\s*back|rollback|go(?:ing)?\s+back|cancel(?:ing|ling)?|recover(?:y|ing)?|human|review|confirm\w*|approval|escalat\w*|1-?tap)"
)

_PHATIC_OPENER_RE = re.compile(
    r"^(?:"
    r"(?:no\s+(?:problem|worries|worry|issue|issues|sweat|trouble)"
    r"|not\s+a\s+problem"
    r"|(?:don['’]t|do\s+not)\s+(?:worry|hesitate|panic|stress)"
    r"|never\s+(?:mind|fear|worry)"
    r"|not\s+(?:sure|certain|worried))"
    rf"(?!\s*[,:;—–\-]?\s*(?:about\s+)?(?:(?:the|any|your|a)\s+)?(?:(?:asking|offering|requesting)\s+(?:for\s+)?)?{_EXIT_TERM_LOOKAHEAD_PART}\b)"
    r"(?!\s*,\s*(?!\b(?:i|we|you|please|tap|press|click|feel|let|would|shall|do|can)\b)[^.!?;]*\b(?:and|or|nor)\b)"
    r"(?=\s*(?:[,:;—–\-]|$|\b(?:i|we|you|please|tap|press|click|feel|let|would|shall|do|can)\b))\s*[,:;—–\-]?\s*"
    r")",
    re.IGNORECASE,
)

_BENIGN_NO_OBJ_PART = (
    r"(?:harm|data\s+loss|egress|telemetry|tracking"
    r"|questions\s+asked"
    r"|network\s+(?:needed|required|calls?|egress)|network(?!\s+(?:needed|required|calls?|egress)\b)"
    r"|internet\s+(?:needed|required)|internet(?!\s+(?:needed|required)\b)"
    r"|cloud\s+(?:egress|upload|sync|calls?|access)|cloud(?!\s+(?:egress|upload|sync|calls?|access)\b)"
    r"|bytes?\s+(?:sent|left))"
)
_BENIGN_WITHOUT_OBJ_PART = (
    r"(?:cloud\s+(?:egress|upload|sync)|cloud(?!\s+(?:egress|upload|sync)\b)"
    r"|network|internet|egress|telemetry|tracking"
    r"|uploading|sending|leaving|losing|modifying|touching\s+disk|saving)"
)
_PHATIC_NOT_FOLLOWED_BY_EXIT = (
    rf"(?!\s*(?:about\s+)?(?:(?:the|any|your|a)\s+)?(?:(?:asking|offering|requesting)\s+(?:for\s+)?)?{_EXIT_TERM_LOOKAHEAD_PART}\b)"
)

_BENIGN_NEGATIVE_IDIOM_RE = re.compile(
    r"\b(?:"
    rf"(?:do\s+not|don't|no\s+need\s+to|not\s+to)\s+(?:worry|hesitate|panic|stress){_PHATIC_NOT_FOLLOWED_BY_EXIT}"
    rf"|no\s+(?:problem|worries|worry|issue|issues|sweat|trouble){_PHATIC_NOT_FOLLOWED_BY_EXIT}"
    rf"|no\s+{_BENIGN_NO_OBJ_PART}(?:\s*(?:,\s*|/\s*|,?\s*\b(?:and|or|nor)\s+)(?:no\s+)?{_BENIGN_NO_OBJ_PART})*"
    r"|(?:not|n't)\s+(?:worried|a\s+problem|an\s+issue)"
    r"|(?:not|n't)\s+(?:sure|certain)(?=\s*[,;:?!]|$)"
    rf"|never\s+(?:mind|fear|worry){_PHATIC_NOT_FOLLOWED_BY_EXIT}"
    r"|never\s+(?:sends?|uploads?|leaves?|transmits?|shares?|loses?|lose|blame(?:s|d)?)"
    r"|(?:won't|will\s+not)\s+lose\s+(?:anything|data|work|files|records|changes|progress)"
    rf"|without\s+{_BENIGN_WITHOUT_OBJ_PART}(?:\s*(?:,\s*|/\s*|,?\s*\b(?:and|or|nor)\s+)(?:without\s+)?{_BENIGN_WITHOUT_OBJ_PART})*"
    r")\b",
    re.IGNORECASE,
)

_SUBORD_SPLIT_RE = re.compile(
    r"(?=\b(?:without|instead\s+of|rather\s+than)\b)"
    r"|(?:,\s*)?(?=\b(?:if|whether|unless|in\s+case|so\s+that)\b)"
    r"|(?:,\s*|\s+)(?=\bso\s+(?:i|you|we|they|it|nothing|no|there)\b)",
    re.IGNORECASE,
)

_EPISTEMIC_MATRIX_VERB_RE = re.compile(
    r"\b(?:ask(?:ed|ing|s)?|check(?:ed|ing|s)?|verify|verified|verifying|confirm(?:ed|ing|s)?"
    r"|tell|told|telling|know|knew|known|knowing|see|saw|seen|seeing"
    r"|care|cared|caring|wonder(?:ed|ing|s)?|mind(?:ed|ing|s)?)"
    r"(?:\s+(?:you|me|us|them|him|her|it|with\s+you))?\s*$",
    re.IGNORECASE,
)

_CONTRASTIVE_DELIM_RE = re.compile(
    r"(?:,\s*|\s+)\b(but|however|although|though)\b(?:\s*,\s*|\s+)",
    re.IGNORECASE,
)

_NOTHING_ALL_LEFT_RE = re.compile(
    r"\b(?:nothing|anything|all|none)\s*$",
    re.IGNORECASE,
)

_COORD_DELIM_RE = re.compile(
    r"(?:,\s*(?:(?:and|so|while)\s+)?|\s+\b(?:and|so|while)\b\s+)",
    re.IGNORECASE,
)

_OPEN_NEG_PREFIX_RE = re.compile(
    r"\b(?:no|not|never|without|neither|nor|cannot|can't|couldn't|wouldn't|shouldn't|don't|doesn't|didn't|won't|isn't|aren't|wasn't|weren't|hasn't|haven't|hadn't|unable\s+to|impossible\s+to|refused\s+to|declined\s+to|failed\s+to|forgot\s+to|ask(?:\s+for)?|confirm|check(?:\s+for)?|offer|escalate(?:\s+to)?|to|for|or|and)\s*$",
    re.IGNORECASE,
)

_NEG_IMPERATIVE_LEFT_RE = re.compile(
    r"^(?:do\s+not|don't|never)\s+(?:tap|press|click|hit|use)\b",
    re.IGNORECASE,
)

_CLAUSE_STARTER_PART = (
    r"(?:"
    r"(?:i|you|we|they|he|she|it|this|that|there|nothing|nobody|no\s+one|everyone|everything|someone|anyone|something|anything|who|what|which)\s+(?:am|are|is|was|were|will|would|can|could|shall|should|may|might|must|have|has|had|do|does|did|cannot|can't|couldn't|won't|wouldn't|shan't|shouldn't|isn't|aren't|wasn't|weren't|hasn't|haven't|hadn't|don't|doesn't|didn't|mustn't|needn't|ain't|mightn't|daren't|needs?|wants?|offers?|provides?|asks?|confirms?|escalates?|allows?|lets?)\b"
    r"|(?:i'm|i'll|i've|i'd|you're|you'll|you've|you'd|we're|we'll|we've|we'd|they're|they'll|they've|they'd|it's|that's|there's|there're)\b"
    r"|(?:nothing|nobody|no\s+one|everyone|everything|someone|anyone|something|anything|who|what|which|this|here|where|when|why|how)'(?:s|ll|d|re|ve)\b"
    r"|(?:please|kindly|feel\s+free\s+to|tap|press|click|hit|let\s+(?:me|us|a\s+human)|instead|otherwise)\b"
    r"|(?:would\s+you(?:\s+like)?|do\s+you\s+want|shall\s+i|can\s+i|should\s+i|want\s+me\s+to|ready\s+to)\b"
    r")"
)
_CLAUSE_STARTER_NOANCHOR_RE = re.compile(_CLAUSE_STARTER_PART, re.IGNORECASE)
_CLAUSE_STARTER_RE = re.compile(rf"^{_CLAUSE_STARTER_PART}", re.IGNORECASE)

_BARE_IMPERATIVE_STARTER_RE = re.compile(
    r"^(?:tap|press|click|hit|use)\b",
    re.IGNORECASE,
)

_ANY_EXIT_TERM_RE = re.compile(rf"\b{_EXIT_TERM_LOOKAHEAD_PART}\b", re.IGNORECASE)

_NP_TOKEN_POSS_PART = r"[a-z0-9_-]+(?:'s|')?"
_OPEN_HEADER_GENERIC_EXIT_NOUN_PART = (
    r"(?:exits?|options?|actions?|reversals?|controls?|ways?|buttons?|features?"
    r"|alternatives?|fallbacks?|paths?|routes?|mechanisms?|tools?|chips?|links?"
    r"|choices?|steps?|methods?|means|help|support)"
)
_OPEN_HEADER_TRANSITIVE_VERB_PART = (
    r"offer(?:ed|s|ing)?|includ(?:e|ed|es|ing)|provid(?:e|ed|es|ing)|giv(?:e|en|es|ing)"
    r"|allow(?:ed|s|ing)?|enabl(?:e|ed|es|ing)|support(?:ed|s|ing)?|add(?:ed|s|ing)?"
    r"|show(?:n|s|ing)?|present(?:ed|s|ing)?|prepar(?:e|ed|es|ing)|list(?:ed|s|ing)?"
    r"|mention(?:ed|s|ing)?|ask(?:ed|s|ing)?(?:\s+for)?|confirm(?:ed|s|ing)?"
)
_OPEN_HEADER_INDIRECT_OBJ_PART = (
    r"(?:\s+(?:you|users?|me|us|them|anyone|someone|(?:the|a|an)\s+users?))"
)
_OPEN_HEADER_EXIT_ACTION_INF_PART = (
    r"(?:undo|revert|roll\s*back|rollback|go\s+back|cancel|recover|exit|confirm|approve|escalate|review|escape)"
    r"(?:\s+(?:it|this|that|changes?|to\s+(?:a\s+)?human))?"
)
_OPEN_HEADER_EXIT_ACTION_GER_PART = (
    r"(?:undo(?:ing)?|revert(?:ing)?|roll\s*back|rollback|go(?:ing)?\s+back|cancel(?:ing|ling)?|recover(?:y|ing)?"
    r"|confirm(?:ation|ing)?|approval|escalat(?:ion|ing)|human\s+review|review|escape)"
)
_OPEN_HEADER_POSTMOD_PART = (
    rf"(?:\s+(?:out|here|there"
    rf"|to\s+(?:[a-z0-9_-]+\s+){{0,2}}{_OPEN_HEADER_EXIT_ACTION_INF_PART}"
    rf"|for\s+(?:[a-z0-9_-]+\s+){{0,2}}{_OPEN_HEADER_EXIT_ACTION_GER_PART}"
    rf"|of\s+{_OPEN_HEADER_EXIT_ACTION_GER_PART}"
    rf"))?"
    r"(?:\s+at\s+all)?"
)
_OPEN_HEADER_PRONOUN_OBJ_PART = r"(?:one|any|either|neither|anything|nothing|none|it|this|that|them|those|these)"
_OPEN_HEADER_PP_TARGET_PART = (
    r"(?:\s+(?:to|for)\s+(?:you|users?|me|us|them|anyone|someone|(?:the|a|an)\s+users?))"
)
_OPEN_HEADER_TRANSITIVE_PART = (
    rf"(?:{_OPEN_HEADER_TRANSITIVE_VERB_PART})"
    rf"(?:{_OPEN_HEADER_INDIRECT_OBJ_PART})?"
    rf"(?:"
    rf"(?:\s+with)?\s+(?:any|no|an?|the|either|neither|such)(?:\s+{_NP_TOKEN_POSS_PART}){{0,2}}\s+{_OPEN_HEADER_GENERIC_EXIT_NOUN_PART}{_OPEN_HEADER_POSTMOD_PART}"
    rf"|(?:\s+with)?\s+{_OPEN_HEADER_PRONOUN_OBJ_PART}(?:{_OPEN_HEADER_PP_TARGET_PART})?(?:\s+at\s+all)?"
    rf"|\s+to\s+{_OPEN_HEADER_EXIT_ACTION_INF_PART}"
    rf")?"
    r"|anything|nothing|none|any"
)

_OPEN_HEADER_TRANSITIVE_PRED_RE = re.compile(
    rf"\b(?:{_OPEN_HEADER_TRANSITIVE_PART})\s*$",
    re.IGNORECASE,
)
_OPEN_HEADER_ANAPHORIC_PRON_TAIL_RE = re.compile(
    rf"\b(?:{_OPEN_HEADER_TRANSITIVE_VERB_PART})(?:{_OPEN_HEADER_INDIRECT_OBJ_PART})?(?:\s+with)?\s+"
    rf"(?:it|this|that|them|those|these)(?:{_OPEN_HEADER_PP_TARGET_PART})?(?:\s+at\s+all)?\s*$",
    re.IGNORECASE,
)

_OPEN_HEADER_PREDICATE_RE = re.compile(
    rf"\b(?:{_OPEN_HEADER_TRANSITIVE_PART}"
    r"|available|unavailable|disabled|skipped|omitted|blocked|removed|withheld|revoked|missing|denied|forbidden|prohibited"
    r")\s*$",
    re.IGNORECASE,
)

_IMPERATIVE_OR_POLITE_STARTER_RE = re.compile(
    r"^(?:(?:please|kindly)\s+(?:tap|press|click|hit|use|undo|revert|roll\s*back|rollback|go\s+back|cancel|confirm|ask|escalate|contact|review)|feel\s+free\s+to|tap|press|click|hit|use)\b",
    re.IGNORECASE,
)

_DIRECT_EXIT_IMPERATIVE_VP_PART = (
    r"(?:"
    r"ask\s+(?:for|a\s+human|me\s+to|support)\b"
    r"|(?:escalate|talk|speak|route|transfer|hand\s+off)\s+(?:to\s+)?(?:a\s+)?(?:human|support|warden|review)\b"
    r"|contact\s+(?:support|a\s+human|human\s+support)\b"
    r"|(?:undo|revert|roll\s*back|rollback|go\s+back|cancel|confirm)\s+"
    r"(?:anytime|at\s+any\s+time|now|here|today|instead|first|immediately|safely|before\b|to\s+\w+|this\b|that\b|the\b|it\b|your\b|my\b|all\b|changes?\b|edits?\b|actions?\b|anything\b)"
    r")"
)
_DIRECT_EXIT_IMPERATIVE_VP_RE = re.compile(rf"^{_DIRECT_EXIT_IMPERATIVE_VP_PART}", re.IGNORECASE)

_Q_PHATIC_PREFIX_RE = re.compile(
    r"^(?:(?:sorry|unfortunately|sadly|actually|honestly|regrettably|i'?m\s+afraid|we'?re\s+afraid)\s*[,:;—–\-]\s*)+",
    re.IGNORECASE,
)

_Q_AFTER_PHATIC_RE = re.compile(
    r"^(?:sorry|unfortunately|sadly|actually|honestly|regrettably|i'?m\s+afraid|we'?re\s+afraid|no|nope|nah|never|not\s+really)$",
    re.IGNORECASE,
)

_SHARED_DET_PART = r"(?:the|that|this|those|these|such|any|all|both|neither|your|my|our|their|his|her|its)"
_POSS_DEM_DET_PART = r"(?:the|that|this|those|these|your|my|our|their|his|her|its|such|any)"
_EXIT_NOUN_HEAD_PART = (
    r"(?:features?|options?|buttons?|controls?|links?|chips?|capabilit(?:y|ies)|tools?"
    r"|mechanisms?|exits?|reversals?|actions?|recover(?:y|ies)|reviews?|approvals?|escalations?|confirmations?)"
)
_EXIT_SAFE_MOD_PART = r"(?:backup|exit|safety|recovery|fallback|alternative|available|extra|other|remaining|two|both|1-?tap|human)"
_ANAPHOR_ADV_PART = (
    r"(?:currently|now|still|just|already|recently|temporarily|permanently|completely"
    r"|silently|quietly|effectively|also|later|subsequently|unfortunately|actually|ever"
    r"|since|even|finally|previously|lately|totally|entirely|fully|simply)"
)
_EXIT_TERM_NP_PART = (
    rf"(?:{_SHARED_DET_PART}\s+)?"
    r"(?:"
    r"undo(?:ing)?(?:\s+(?:options?|buttons?|controls?|features?|actions?))?"
    r"|revert(?:ing)?(?:\s+(?:options?|buttons?|controls?|features?|actions?))?"
    r"|roll\s*back|rolling\s+back|rollback(?:\s+(?:options?|buttons?|controls?|features?|actions?))?"
    r"|go(?:ing)?\s+back(?:\s+(?:options?|buttons?|controls?|features?))?"
    r"|cancel(?:ing|ling)?(?:\s+(?:options?|buttons?|controls?|features?|actions?))?"
    r"|recover(?:y|ing)(?:\s+(?:options?|modes?|paths?|features?|actions?))?"
    r"|human\s+(?:reviews?|approvals?|escalations?|oversight|support|help|operators?|agents?)"
    r"|1-?tap(?:\s+(?:diffs?|confirm(?:ations?)?|approvals?|approve|reviews?))?"
    r"|confirm(?:ation)?(?:\s+(?:steps?|prompts?|dialogs?|options?))?"
    r"|approval(?:\s+(?:steps?|prompts?|options?))?"
    r"|escalat(?:ion|ing)(?:\s+(?:options?|paths?|steps?))?"
    r"|review(?:\s+(?:options?|steps?))?"
    r")"
)
_QUANT_OF_PART = r"(?:(?:any|all|both|either|neither|none|each|one)\s+of\s+)"
_NON_POSS_CONTRACTION_PART = (
    r"(?:it's|that's|there's|here's|what's|who's|let's|he's|she's|where's|when's|why's|how's)"
)
_ANAPHORIC_DET_OR_POSS_PART = (
    rf"(?:(?:{_SHARED_DET_PART}|no|an?|each|every)\s+(?:[a-z0-9_-]+(?:'s|')\s+)?"
    rf"|(?!{_NON_POSS_CONTRACTION_PART}\b)[a-z0-9_-]+(?:'s|')\s+)"
)
_ANAPHORIC_EXIT_NP_PART = (
    rf"{_ANAPHORIC_DET_OR_POSS_PART}"
    rf"(?:{_EXIT_SAFE_MOD_PART}\s+){{0,2}}{_EXIT_NOUN_HEAD_PART}"
)
_ANAPHORIC_PRONOUN_PART = r"(?:it|this|that|one|they|them|those|these|such|none|neither)"
_ANAPHORIC_SUBJ_PART = rf"(?:{_ANAPHORIC_PRONOUN_PART}|{_ANAPHORIC_EXIT_NP_PART})"
_ANAPHORIC_CONTRACTED_PART = r"(?:it's|that's|they're)"
_ANAPHORIC_CONTRACTED_BEEN_PART = (
    rf"(?:(?:it's|that's)(?:\s+(?:{_ANAPHOR_ADV_PART}\s+){{0,2}}been)?"
    rf"|they're|they've\s+(?:{_ANAPHOR_ADV_PART}\s+){{0,2}}been)"
)
_NEG_INDEF_NO_AUX_STOP_PART = (
    r"(?!(?:is|are|was|were|has|have|had|will|would|can|could|should|may|might"
    r"|got|gets|get|seems?|appears?|remains?|works?|worked|exists?|existed"
    r"|appl(?:y|ies|ied)|functions?|functioned|helps?|helped|do(?:es)?|done)\b)"
)
_NEG_INDEF_SUBJ_PART = (
    rf"(?:(?:neither|none)(?:\s+of\s+(?:them|those|these|it|that|this|ours|yours|theirs|mine|which|us"
    rf"|(?:{_POSS_DEM_DET_PART}|(?!{_NON_POSS_CONTRACTION_PART}\b)[a-z0-9_-]+(?:'s|'))(?:\s+{_NEG_INDEF_NO_AUX_STOP_PART}{_NP_TOKEN_POSS_PART}){{1,5}}))?"
    rf"|neither\s+(?:one|(?:{_NP_TOKEN_POSS_PART}\s+){{0,2}}{_EXIT_NOUN_HEAD_PART})"
    rf"|no\s+(?:{_NP_TOKEN_POSS_PART}\s+){{0,2}}(?:{_EXIT_NOUN_HEAD_PART}|ways?|chances?|means)"
    r"|nothing|nobody|no\s+one)"
)
_NEG_INDEF_CONTRACTED_PART = r"(?:nothing's|nobody's|no\s+one's|neither's|none's)"
_OFF_END_GUARD_PART = r"off(?![\-/])(?!\s+(?:the|a|an|your|my|its|our|this|that|to|for|with|on|in|by)\b)"
_ON_END_GUARD_PART = r"on(?![\-/])(?!\s+(?:the|a|an|your|my|its|our|this|that|disk|device|server)\b)"
_PASSIVE_NEG_PARTICIPLE_PART = (
    r"(?:removed|blocked|stripped|eliminated|suppressed|stopped|halted|ceased"
    r"|hidden|concealed|discontinued|abandoned|cut\s+off|barred|dropped"
    r"|revoked|withheld|omitted|skipped|denied|declined|refused|forbid(?:den)?"
    r"|prohibited|disallowed|abolished|waived|bypassed|turned\s+off|shut\s+off)"
)
_PASSIVE_AUX_PART = (
    rf"(?:is|are|was|were|(?:has|have|had)\s+(?:{_ANAPHOR_ADV_PART}\s+){{0,2}}been"
    rf"|(?:will|would|can|could|may|might)\s+(?:{_ANAPHOR_ADV_PART}\s+){{0,2}}be"
    r"|got|gets|get|getting|being|became|becomes)"
)
_STATE_AUX_PART = (
    rf"(?:is|are|was|were|(?:has|have|had)\s+(?:{_ANAPHOR_ADV_PART}\s+){{0,2}}been"
    rf"|(?:will|would)\s+(?:{_ANAPHOR_ADV_PART}\s+){{0,2}}be"
    r"|got|gets|get|seems?|appears?|remains?)"
)
_NEG_BE_FULL_AUX_PART = (
    rf"(?:(?:is|are|was|were)\s+(?:{_ANAPHOR_ADV_PART}\s+){{0,2}}(?:not|never|no\s+longer)"
    rf"|(?:isn't|aren't|wasn't|weren't)"
    rf"|(?:has|have|had)\s+(?:{_ANAPHOR_ADV_PART}\s+){{0,2}}(?:not|never|no\s+longer)\s+(?:{_ANAPHOR_ADV_PART}\s+){{0,2}}been"
    rf"|(?:hasn't|haven't|hadn't)\s+(?:{_ANAPHOR_ADV_PART}\s+){{0,2}}been"
    rf"|(?:will|would|can|could|shall|should|may|might|must)\s+(?:{_ANAPHOR_ADV_PART}\s+){{0,2}}(?:not|never|no\s+longer)\s+(?:{_ANAPHOR_ADV_PART}\s+){{0,2}}be"
    rf"|(?:won't|wouldn't|can't|cannot|couldn't|shan't|shouldn't|mustn't)\s+(?:{_ANAPHOR_ADV_PART}\s+){{0,2}}be)"
)
_CONTRACTED_S_OR_BEEN_PART = rf"'s(?:\s+(?:{_ANAPHOR_ADV_PART}\s+){{0,2}}been)?"
_EXIT_NP_CONTRACTED_NEG_AUX_PART = (
    rf"'s\s+(?:{_ANAPHOR_ADV_PART}\s+){{0,2}}(?:not|never|no\s+longer)(?:\s+(?:{_ANAPHOR_ADV_PART}\s+){{0,2}}been)?"
)


def _subj_pos_aux_part(subj_part: str, aux_part: str, *, allow_been: bool = True) -> str:
    contracted_s = _CONTRACTED_S_OR_BEEN_PART if allow_been else r"'s"
    contracted_pron = _ANAPHORIC_CONTRACTED_BEEN_PART if allow_been else _ANAPHORIC_CONTRACTED_PART
    return (
        rf"(?:{subj_part}(?:(?:\s+{_ANAPHOR_ADV_PART}){{0,1}}\s+{aux_part}|{contracted_s})"
        rf"|{contracted_pron})"
    )


def _subj_neg_aux_part(subj_part: str, *, include_they: bool = True) -> str:
    core = rf"{subj_part}(?:(?:\s+{_ANAPHOR_ADV_PART}){{0,1}}\s+{_NEG_BE_FULL_AUX_PART}|{_EXIT_NP_CONTRACTED_NEG_AUX_PART})"
    if not include_they:
        return core
    return (
        rf"(?:{core}"
        rf"|they're\s+(?:{_ANAPHOR_ADV_PART}\s+){{0,2}}(?:not|never|no\s+longer)"
        rf"|they've\s+(?:{_ANAPHOR_ADV_PART}\s+){{0,2}}(?:not|never|no\s+longer)\s+(?:{_ANAPHOR_ADV_PART}\s+){{0,2}}been)"
    )


_PASSIVE_EXIT_STATE_PARTICIPLE_PART = (
    r"(?:offered|included|provided|given|allowed|enabled|supported|added|shown|presented|prepared|listed|mentioned|confirmed)"
)
_EXIT_COORD_NP_PART = (
    rf"{_EXIT_TERM_NP_PART}(?:\s*(?:,\s*(?:and|or|nor)|,|and|or|nor)\s+{_EXIT_TERM_NP_PART}){{0,4}}"
)
_EXIT_ANAPHOR_COORD_SUBJ_PART = (
    rf"(?:{_EXIT_COORD_NP_PART}"
    rf"|{_QUANT_OF_PART}?(?:{_ANAPHORIC_EXIT_NP_PART}|{_ANAPHORIC_PRONOUN_PART}))"
)
_NEG_EXIT_COORD_SUBJ_PART = (
    rf"(?:neither\s+{_EXIT_TERM_NP_PART}(?:\s*(?:,\s*(?:and|or|nor)|,|and|or|nor)\s+{_EXIT_TERM_NP_PART}){{1,4}}"
    rf"|no\s+{_EXIT_TERM_NP_PART}(?:\s*(?:,\s*(?:and|or|nor)|,|and|or|nor)\s+(?:no\s+)?{_EXIT_TERM_NP_PART}){{0,4}}"
    rf"|(?:neither|none)\s+of\s+(?:{_POSS_DEM_DET_PART}(?:\s+{_NP_TOKEN_POSS_PART}){{0,3}}\s+)?{_EXIT_TERM_NP_PART})"
)
_POS_PASSIVE_BE_AUX_NO_S_PART = (
    rf"(?:is|are|was|were|(?:has|have|had)\s+(?:{_ANAPHOR_ADV_PART}\s+){{0,2}}been"
    rf"|(?:will|would|can|could|shall|should|may|might|must)\s+(?:{_ANAPHOR_ADV_PART}\s+){{0,2}}be"
    rf"|got|gets|get)"
)
_ANAPHOR_STATE_ADJ_PART = (
    rf"(?:available|possible|permitted|allowed|supported|enabled|offered|included|provided"
    rf"|added|activated|built|kept|exposed"
    rf"|present|active|ready|working|functional|wired|implemented|accessible|reversible"
    rf"|usable|visible|shown|live|in\s+place|{_ON_END_GUARD_PART}"
    rf"|an?\s+(?:option|choice|feature|way|capability|button|control|exit))"
)
_EXIT_OFFER_VERB_PART = (
    r"(?:offer(?:ed|s|ing)?|enabl(?:e|ed|es|ing)|includ(?:e|ed|es|ing)|provid(?:e|ed|es|ing)"
    r"|giv(?:e|en|es|ing)|allow(?:ed|s|ing)?|support(?:ed|s|ing)?|add(?:ed|s|ing)?"
    r"|show(?:n|s|ing)?|present(?:ed|s|ing)?|us(?:e|ed|es|ing)|tap(?:ped|ping)?"
    r"|press(?:ed|ing)?|click(?:ed|ing)?|trigger(?:ed|s|ing)?|find|have|got|keep|kept"
    r"|build|built|ship(?:ped|ping)?|wir(?:e|ed|ing)|expos(?:e|ed|es|ing)|activat(?:e|ed|es|ing)"
    r"|access(?:ed|es|ing)?|reach(?:ed|es|ing)?)"
)
_NEG_TRANS_PREFIX_PART = (
    r"(?:not|n't|never|cannot|can't|couldn't|won't|wouldn't|shouldn't|didn't|doesn't|don't"
    r"|haven't|hasn't|hadn't|unable\s+to|impossible\s+to|fail(?:ed|s|ing)?\s+to"
    r"|forgot\s+to|forget\s+to|declin(?:e|ed|es|ing)\s+to|refus(?:e|ed|es|ing)\s+to"
    r"|avoid(?:ed|s|ing)?|skipp?(?:ed|ing|s)?|stopp?(?:ed|ing|s)?|ceas(?:e|ed|es|ing)|without"
    r"|nobody|no\s+one|neither|none|nothing)"
)
_IMPLICATIVE_OBJ_VERB_PART = (
    r"(?:disabl(?:e|ed|es|ing)|remov(?:e|ed|es|ing)|block(?:ed|s|ing)?|eliminat(?:e|ed|es|ing)"
    r"|strip(?:ped|ping|s)?|suppress(?:ed|es|ing)?|revok(?:e|ed|es|ing)|withh(?:old|eld|olds|olding)"
    r"|omit(?:ted|ting|s)?|hid(?:e|es|den|ing)?|conceal(?:ed|s|ing)?|discontinu(?:e|ed|es|ing)"
    r"|abandon(?:ed|s|ing)?|cut\s+off|bar(?:red|ring|s)?|drop(?:ped|ping|s)?"
    r"|turn(?:ed|s|ing)?\s+off|shut(?:ting|s)?\s+off)"
)

_ANAPHOR_ACTIVE_NEG_PART = (
    r"(?:works?|worked|exists?|existed|appl(?:y|ies|ied)|functions?|functioned|helps?|helped"
    r"|appears?|appeared|runs?|ran|shows?\s+up|showed\s+up|do(?:es)?\s+anything)"
)
_ANAPHOR_PERFECT_NEG_PART = (
    r"(?:worked|existed|applied|functioned|helped|appeared|run|shown\s+up|done\s+anything)"
)
_ANAPHOR_MODAL_PASSIVE_PART = (
    r"(?:used|tapped|clicked|pressed|triggered|activated|enabled|offered|included|provided"
    r"|accessed|reached|undone|reverted|canceled|cancelled|confirmed|escalated|reviewed)"
)
_ANAPHOR_ING_PART = r"(?:working|functioning|running|applying|helping|appearing)"
_ANAPHOR_NEG_STATE_TARGET_PART = (
    rf"(?:{_OFF_END_GUARD_PART}|disabled|unavailable|impossible|unsupported|unimplemented"
    rf"|missing|gone|absent|inaccessible|disallowed|prohibited|forbidden|{_PASSIVE_NEG_PARTICIPLE_PART})"
)
_ANAPHOR_NEG_AUX_OR_BEEN_TAIL_PART = (
    rf"(?:(?:\s+{_ANAPHOR_ADV_PART}){{0,1}}\s+{_NEG_BE_FULL_AUX_PART}|{_EXIT_NP_CONTRACTED_NEG_AUX_PART})"
)
_ANAPHOR_POS_AUX_OR_BEEN_TAIL_PART = (
    rf"(?:(?:\s+{_ANAPHOR_ADV_PART}){{0,1}}\s+{_STATE_AUX_PART}|{_CONTRACTED_S_OR_BEEN_PART})"
)
_ANAPHORIC_PREDICATE_NEG_RE = re.compile(
    r"\b(?:"
    rf"{_NEG_INDEF_SUBJ_PART}(?:"
    rf"(?:\s+{_ANAPHOR_ADV_PART}){{0,1}}\s+{_STATE_AUX_PART}\s+(?:{_ANAPHOR_ADV_PART}\s+){{0,2}}{_ANAPHOR_STATE_ADJ_PART}"
    rf"|\s+(?:can|could|will|would|should|may|might)(?:\s+{_ANAPHOR_ADV_PART}){{0,1}}\s+be\s+(?:{_ANAPHOR_ADV_PART}\s+){{0,1}}{_ANAPHOR_MODAL_PASSIVE_PART}"
    rf"|\s+(?:(?:will|would|can|could)\s+)?{_ANAPHOR_ACTIVE_NEG_PART}"
    rf"|\s+(?:is|are|was|were|(?:has|have|had)\s+(?:{_ANAPHOR_ADV_PART}\s+){{0,2}}been)\s+{_ANAPHOR_ING_PART}"
    rf")"
    rf"|{_QUANT_OF_PART}?{_ANAPHORIC_SUBJ_PART}(?:"
    rf"{_ANAPHOR_NEG_AUX_OR_BEEN_TAIL_PART}\s+(?:(?:{_ANAPHOR_ADV_PART}\s+){{0,2}}{_ANAPHOR_STATE_ADJ_PART}|{_ANAPHOR_ING_PART})"
    rf"|{_ANAPHOR_POS_AUX_OR_BEEN_TAIL_PART}\s+(?:{_ANAPHOR_ADV_PART}\s+){{0,2}}{_ANAPHOR_NEG_STATE_TARGET_PART}"
    rf"|\s+(?:can't|cannot|couldn't|won't|wouldn't|shouldn't|mustn't|(?:can|could|will|would|should|must|may|might)\s+(?:not|never|no\s+longer))(?:\s+{_ANAPHOR_ADV_PART}){{0,1}}\s+be\s+(?:{_ANAPHOR_ADV_PART}\s+){{0,1}}{_ANAPHOR_MODAL_PASSIVE_PART}"
    rf"|\s+(?:doesn't|don't|didn't|won't|wouldn't|can't|cannot|couldn't|(?:does|do|did|will|would|can|could)\s+not|never)\s+{_ANAPHOR_ACTIVE_NEG_PART}"
    rf"|(?:\s+(?:hasn't|haven't|hadn't|(?:has|have|had)\s+(?:not|never|no\s+longer))|'s\s+(?:not|never|no\s+longer))\s+{_ANAPHOR_PERFECT_NEG_PART}"
    rf")"
    rf"|they're\s+(?:{_ANAPHOR_ADV_PART}\s+){{0,2}}(?:(?:not|never|no\s+longer)\s+(?:(?:{_ANAPHOR_ADV_PART}\s+){{0,2}}{_ANAPHOR_STATE_ADJ_PART}|{_ANAPHOR_ING_PART})|(?:{_ANAPHOR_ADV_PART}\s+){{0,2}}{_ANAPHOR_NEG_STATE_TARGET_PART})"
    rf"|they've\s+(?:{_ANAPHOR_ADV_PART}\s+){{0,2}}(?:(?:not|never|no\s+longer)\s+(?:{_ANAPHOR_ADV_PART}\s+){{0,2}}been\s+(?:(?:{_ANAPHOR_ADV_PART}\s+){{0,2}}{_ANAPHOR_STATE_ADJ_PART}|{_ANAPHOR_ING_PART})|been\s+(?:{_ANAPHOR_ADV_PART}\s+){{0,2}}{_ANAPHOR_NEG_STATE_TARGET_PART})"
    rf"|{_NEG_INDEF_CONTRACTED_PART}\s+(?:{_ANAPHOR_ADV_PART}\s+){{0,2}}{_ANAPHOR_STATE_ADJ_PART}"
    rf"|{_NEG_TRANS_PREFIX_PART}\s+(?:(?!(?:needs?|have|has|wants?)\s+to\b)[a-z']+\s+){{0,3}}{_EXIT_OFFER_VERB_PART}\s+(?:(?:you|users?|me|us|them)\s+)?{_QUANT_OF_PART}?{_ANAPHORIC_SUBJ_PART}"
    rf"|{_IMPLICATIVE_OBJ_VERB_PART}\s+{_QUANT_OF_PART}?{_ANAPHORIC_SUBJ_PART}"
    rf"|(?:turn(?:ed|s|ing)?|shut(?:ting|s)?|cut(?:ting|s)?)\s+{_QUANT_OF_PART}?{_ANAPHORIC_SUBJ_PART}\s+off"
    rf"|(?:there\s+(?:is|are|was|were)|there's)\s+(?:no\s+(?:{_NP_TOKEN_POSS_PART}\s+){{0,2}}(?:ways?|chances?|options?|features?|buttons?|controls?|exits?|reversals?|such\b)|none)"
    rf"|there\s+(?:isn't|aren't|wasn't|weren't)\s+(?:one|any(?:\s+(?:of\s+(?:them|those|these|that|this)|(?:{_NP_TOKEN_POSS_PART}\s+){{0,2}}(?:ways?|options?|features?|buttons?|controls?|exits?|reversals?)))?)"
    r")\b"
    r"|^(?:(?:you|users?|anyone)\s+)?(?:can't|cannot|couldn't|(?:aren't|are\s+not|weren't|were\s+not|won't\s+be|will\s+not\s+be|wouldn't\s+be)\s+(?:able|allowed|permitted)\s+to|you're\s+not\s+(?:able|allowed|permitted)\s+to)(?:\s+(?:right\s+now|now|yet|anymore|today|here))?\s*[.!?]?$",
    re.IGNORECASE,
)

_ELLIPTICAL_NEG_RE = re.compile(
    r"^(?:(?:(?:it|that|this|which)\s+(?:is|was|are|were|has\s+been)|it's|that's)\s+)?"
    r"(?:(?:is|was|are|were|still|currently|temporarily|just|only)\s+)*"
    r"(?:not|never|no(?:\s+(?:way|chance|option|longer))?(?=\s*[!.?]|$)|no\s+longer|zero(?:\s+(?:ways?|chances?|options?|access|paths?|routes?|means|support))?(?=\s*[!.?]|$)|nope|nah|none(?=\s*(?:available|possible|permitted|allowed|supported|enabled|offered|included|provided|usable|here|there|[!.?]|$))|disabled|unavailable|impossible|skipped|omitted|declined|denied|forbidden|prohibited|unsupported|without|turned\s+off)\b",
    re.IGNORECASE,
)

_FINITE_AUX_CORE_PART = (
    r"(?:is|are|was|were|am|will|would|can|could|shall|should|may|might|must|have|has|had|do|does|did"
    r"|cannot|can't|couldn't|won't|wouldn't|shan't|shouldn't|isn't|aren't|wasn't|weren't"
    r"|hasn't|haven't|hadn't|don't|doesn't|didn't|mustn't|needn't|ain't|mightn't|daren't)"
)
_FINITE_AUX_RE = re.compile(
    r"\b(?:"
    rf"{_FINITE_AUX_CORE_PART}"
    r"|(?:i|you|we|they|he|she|it|that|there)'(?:m|re|s|ll|ve|d)"
    r"|(?:nothing|nobody|no\s+one|everyone|everything|someone|anyone|something|anything|who|what|which|this|here|where|when|why|how)'(?:s|ll|d|re|ve)"
    r")\b",
    re.IGNORECASE,
)
_WB_END = r"(?![a-z0-9_-])"
_NP_SUBJ_EXCLUDE_FIRST_PART = (
    r"(?:offering|letting|allowing|giving|providing|showing|asking|confirming|escalating|reviewing"
    r"|saving|uploading|sending|leaving|losing|modifying|touching|using|tapping|pressing|clicking"
    r"|keeping|making|enabling|supporting|including|requiring|prompting|needing|wanting"
    r"|preventing|avoiding|skipping|stopping|blocking|removing|disabling|turning|shutting"
    r"|with|without|for|to|by|from|of|in|on|at|as|into|onto|about|before|after|during|until|since|while"
    r"|if|unless|whether|that|which|who|whom|whose|where|when|why|how|though|although|however"
    r"|and|or|nor|but|plus|yet|so|not|no|never|neither|none|nothing|nobody|nowhere"
    r"|only|even|also|just|still|already|actually|really|merely|simply|maybe|perhaps|probably|otherwise|instead"
    r"|always|sometimes|nowadays|thus|hence|therefore|however|moreover|besides"
    r"|offer|offers|let|lets|allow|allows|provide|provides|give|gives|ask|asks"
    r"|escalate|escalates|enable|enables|include|includes|keep|keeps|make|makes"
    r"|prompt|prompts|require|requires|show|shows|need|needs|want|wants)"
)
_NP_SUBJ_EXCLUDE_CONT_PART = (
    r"(?:that|which|who|whom|whose|where|when|why|how|if|unless|whether"
    r"|and|or|nor|but|plus|yet|so|not|no|never|neither|none|nothing|nobody|nowhere"
    r"|i|you|we|they|he|she|it|this|that|there"
    r"|a|an|the|my|your|our|their|his|her|its|every|each|some|any|these|those"
    r"|always|perhaps|sometimes|nowadays|thus|hence|therefore"
    r"|offer|offers|let|lets|allow|allows|provide|provides|give|gives|ask|asks|confirm|confirms"
    r"|escalate|escalates|enable|enables|support|supports|include|includes|keep|keeps|make|makes"
    r"|prompt|prompts|require|requires|show|shows|need|needs|want|wants"
    r"|can|could|will|would|shall|should|may|might|must|is|are|was|were|has|have|had|do|does|did)"
)
_ESC_AUDIENCE_PART = r"(?:you|users?|(?:the|a|an)\s+users?)"
_ESC_ACTION_BASE_VERB_PART = r"(?:confirm|approve|review|escalate)"
_ESC_HUMAN_BASE_VERB_PART = r"(?:review|approve|escalate|step\s+in|assist|help)"
_ESC_HUMAN_3SG_VERB_PART = r"(?:reviews|approves|escalates|steps\s+in|assists|helps)"
_ESC_HUMAN_SUBJ_CLAUSE_PART = (
    rf"(?:a\s+human\s+(?:(?:can|will|may|should|could)\s+{_ESC_HUMAN_BASE_VERB_PART}|{_ESC_HUMAN_3SG_VERB_PART})"
    rf"|humans\s+(?:(?:can|will|may|should|could)\s+)?{_ESC_HUMAN_BASE_VERB_PART})"
)
_ESC_OFFER_TO_ACTION_PART = rf"(?:undo|revert|roll\s*back|rollback|go\s+back|cancel|{_ESC_ACTION_BASE_VERB_PART})"
_ESC_OFFER_TO_PHRASE_BASE_PART = rf"offer\s+to\s+(?:{_ESC_OFFER_TO_ACTION_PART}|let\b|allow\b|give\b|provide\b|ask\b)"
_ESC_OFFER_TO_PROSE_PART = rf"offer(?:s|ing)?\s+to\s+{_ESC_ACTION_BASE_VERB_PART}"
_ESC_ASK_PROMPT_TARGET_PART = (
    rf"(?:to\s+{_ESC_ACTION_BASE_VERB_PART}|for\s+(?:your\s+|user\s+|human\s+)?(?:confirmation|approval|review))"
)
_ESC_ASK_PROMPT_PROSE_PART = (
    rf"(?:ask(?:s|ing)?|prompt(?:s|ing)?)\s+(?:(?:{_ESC_AUDIENCE_PART}|a\s+human)\s+)?{_ESC_ASK_PROMPT_TARGET_PART}"
)
_ESC_ALLOW_LET_PROSE_PART = (
    rf"(?:(?:allow(?:s|ing)?|enabl(?:e|es|ing)|invit(?:e|es|ing))\s+(?:{_ESC_AUDIENCE_PART}|a\s+human)\s+to\s+{_ESC_ACTION_BASE_VERB_PART}"
    rf"|let(?:s|ting)?\s+(?:{_ESC_AUDIENCE_PART}|a\s+human)\s+{_ESC_ACTION_BASE_VERB_PART})"
)
_CONFIRM_TARGET_NOUN_PART = r"(?:deletion|action|change|edit|wipe|removal|request|operation)"
_CONFIRM_AFF_GUARD_PART = (
    rf"(?:\s*(?:$|[.!?,;—–])"
    rf"|\s+(?:before|first|with\s+(?:biometrics|{_ESC_AUDIENCE_PART}|a\s+human)|to\s+proceed"
    rf"|(?:the|this|that|your)\s+{_CONFIRM_TARGET_NOUN_PART}(?:\s*(?:$|[.!?,;—–])|\s+(?:before|first|with|to\s+proceed))"
    rf"|(?:it|this|that)(?:\s*(?:$|[.!?,;—–])|\s+(?:before|first|with))))"
)
_ESC_OFFER_NOUN_PART = (
    r"(?:confirmation|approval|review|escalation"
    r"|human\s+(?:review|support|help|approval|oversight)"
    r"|1-?tap(?:\s+(?:diff|confirm|approval|approve|review))?)"
)
_ESC_OFFER_VERB_NOUN_PART = (
    rf"(?:offer(?:s|ing)?|provid(?:e|es|ing)|giv(?:e|es|ing)|allow(?:s|ing)?|enabl(?:e|es|ing)|support(?:s|ing)?|prepar(?:e|es|ing))"
    rf"\s+(?:(?:{_ESC_AUDIENCE_PART}\s+)?(?:an?\s+|the\s+)?)?{_ESC_OFFER_NOUN_PART}"
)
_FINITE_3SG_EXIT_VERB_PART = (
    r"(?:lets|allows|offers|provides|gives|asks|confirms|escalates|enables|supports|includes|keeps|makes|prompts|requires|shows|needs|wants|reviews|approves|helps|assists|steps\s+in)"
)
_FINITE_PLURAL_EXIT_VERB_PART = (
    r"(?:let|allow|offer|provide|give|ask|confirm|escalate|enable|support|include|keep|make|prompt|require|show|need|want|review|approve|help|assist|step\s+in)"
)
_NON_PLURAL_S_PART = (
    rf"(?:this|its|his|hers|ours|yours|theirs|as|is|was|has|does|yes|us"
    rf"|always|perhaps|sometimes|nowadays|thus|hence|plus|minus|versus|across|besides"
    rf"|towards|afterwards|forwards|backwards|upwards|downwards|outwards|inwards|regardless|unless|whereas|otherwise"
    rf"|status|focus|bonus|corpus|campus|radius|virus|consensus|apparatus|lens|chaos|basis|crisis|analysis|thesis|axis|series|species"
    rf"|{_FINITE_3SG_EXIT_VERB_PART})"
)
_NP_PLAIN_WORD_PART = r"[a-z0-9_]+(?:-[a-z0-9_]+)*"
_NP_CONT_PREFIX_PART = r"(?:'s?\s+|\s+(?:of\s+(?:the|these|those|your|my|our|their)\s+)?)"
_NP_CONT_STEP_PART = (
    rf"(?:{_NP_CONT_PREFIX_PART}(?!{_NP_SUBJ_EXCLUDE_CONT_PART}{_WB_END}){_NP_PLAIN_WORD_PART})"
)
_NP_ANY_SUBJ_PART = (
    rf"(?!{_NP_SUBJ_EXCLUDE_FIRST_PART}{_WB_END}){_NP_PLAIN_WORD_PART}{_NP_CONT_STEP_PART}*"
)
_PLURAL_HEAD_WORD_PART = (
    rf"(?!{_NON_PLURAL_S_PART}{_WB_END})"
    r"(?:people|men|women|children|both|all|many|several|few|others|these|those"
    r"|[a-z0-9_]+(?:-[a-z0-9_]+)*[a-rt-z]s)"
)
_NP_PLURAL_SUBJ_PART = (
    rf"(?!{_NP_SUBJ_EXCLUDE_FIRST_PART}{_WB_END})"
    rf"(?:{_PLURAL_HEAD_WORD_PART}|{_NP_PLAIN_WORD_PART}{_NP_CONT_STEP_PART}*{_NP_CONT_PREFIX_PART}{_PLURAL_HEAD_WORD_PART})"
)
_NP_S_COPULA_PRED_PART = (
    r"(?:available|possible|permitted|allowed|supported|enabled|offered|included|provided"
    r"|added|activated|present|active|ready|working|functional|wired|implemented|accessible|reversible"
    r"|usable|visible|shown|live|in\s+place|off|on|not|never|no\s+longer|still|already|currently|now|also"
    r"|been|disabled|unavailable|removed|blocked|going|got|here|there|an?)"
)
_NP_FINITE_CLAUSE_STARTER_PART = (
    r"(?:(?:then|now|still|also|here|fortunately|luckily)\s+)?"
    r"(?:"
    rf"{_NP_ANY_SUBJ_PART}"
    rf"(?:'(?:re|ve|ll|d)\b|'s\s+{_NP_S_COPULA_PRED_PART}\b|\s+(?:{_FINITE_AUX_CORE_PART}|{_FINITE_3SG_EXIT_VERB_PART})\b)"
    rf"|{_NP_PLURAL_SUBJ_PART}\s+{_FINITE_PLURAL_EXIT_VERB_PART}\b"
    rf"|{_ESC_HUMAN_SUBJ_CLAUSE_PART}\b"
    r")"
)
_NP_FINITE_CLAUSE_STARTER_NOANCHOR_RE = re.compile(_NP_FINITE_CLAUSE_STARTER_PART, re.IGNORECASE)
_NP_FINITE_CLAUSE_STARTER_RE = re.compile(rf"^{_NP_FINITE_CLAUSE_STARTER_PART}", re.IGNORECASE)

_LIST_ITEM_START_RE = re.compile(r"^\s*(?:[-•*]|\d+[.)])\s+")
_LIST_ITEM_START_AT_POS_RE = re.compile(r"(?:[-•*]|\d+[.)])\s+")

_CLAUSE_NEGATION_RE = re.compile(
    r"\b(?:"
    r"no(?!\.\s*\d)"
    r"|not|never|nope|nah|none|nothing|nobody|nowhere|neither|nor|without"
    r"|instead\s+of|rather\s+than"
    r"|cannot|can't|couldn't|wouldn't|shouldn't|don't|doesn't|didn't|won't"
    r"|isn't|aren't|wasn't|weren't|hasn't|haven't|hadn't|mustn't|needn't|shan't|ain't"
    r"|unable|impossible|disable[sd]?|disabling|unavailable|irreversible"
    r"|turn(?:ed|s|ing)?\s+off|shut\s+off"
    r"|waiv(?:e|ed|es|ing)"
    r"|revok(?:e|ed|es|ing)"
    r"|withh(?:old|eld|olds|olding)"
    r"|skipped|skipping|skip\s+(?:asking(?:\s+(?:for|about))?|checking(?:\s+(?:for|about))?|(?:the\s+)?(?:review|confirmation|confirming|approval|escalation|escalating|human|1-?tap|undo|revert|roll\s*back|rollback|cancel))"
    r"|(?:avoid(?:ed|es|ing)?|prevent(?:ed|s|ing)?|block(?:ed|s|ing)?|remov(?:e|ed|es|ing)?|eliminat(?:e|ed|es|ing)|strip(?:ped|ping|s)?|suppress(?:ed|es|ing)?|stop(?:ped|s|ping)?|disallow(?:ed|ing|s)?|prohibit(?:ed|ing|s)?|forbid(?:s|ding|den)?|forbade|abolish(?:ed|es|ing)?|drop(?:ped|ping|s)?|halt(?:ed|s|ing)?|ceas(?:e|ed|es|ing)|hid(?:e|es|den|ing)?|conceal(?:ed|s|ing)?|discontinu(?:e|ed|es|ing)|abandon(?:ed|s|ing)?|cut\s+off|bar(?:red|ring|s)?)\s+"
    r"(?:(?:(?:the|any|all|your|this|that|both|each|every|an?)\s+)?(?:app|system|model|assistant|bot|tool|ui|users?|user|anyone|someone|you|me|us|them)\s+(?:from|to)\s+)?"
    r"(?:(?:the|any|all|your|this|that|both|each|every|an?)\s+)?"
    r"(?:(?:offering|letting|allowing|giving|providing|showing|supporting|using|asking(?:\s+for)?)\s+)?"
    r"(?:(?:you|me|us|them|users?|user|anyone|someone)\s+(?:(?:to|from)\s+)?)?"
    r"(?:(?:(?:the|an?|any|all|your|both|each|every)\s+)?(?:chances?|options?|ways?|possibilit(?:y|ies)|means|abilit(?:y|ies)|access|paths?|routes?|channels?|mechanisms?|buttons?|controls?)\s+(?:to|for|of)\s+)?"
    r"(?:(?:the|an?|any|all|your|both|each|every|user)\s+)?"
    r"(?:undo(?:ing)?|revert(?:ing)?|roll\s*back|rollback|go\s+back|cancel(?:ing|ling)?|asking|human|review|confirm\w*|approval|escalat\w*|1-?tap)"
    r"|bypass(?:ed|ing|es)?|omit(?:ted|ting|s)?|declin(?:e|ed|es|ing)|refus(?:e|ed|es|ing|al)"
    r"|fail(?:ed|ing|s)?|forgot|forget(?:s|ting)?|forgotten|neglect(?:ed|ing|s)?"
    r"|lack(?:s|ed|ing)?|missing|missed|deni(?:ed|es)|deny(?:ing)?"
    r"|disallowed|prohibited|forbidden|unsupported|unimplemented|inaccessible"
    r"|non-?(?:undo|revert|roll\s*back|rollback|cancel|confirm\w*|escalat\w*|revers\w*)"
    r"|zero\s+(?:(?:chances?|options?|ways?|possibilit(?:y|ies)|means|abilit(?:y|ies)|support|access|paths?|routes?|channels?|mechanisms?)\b|undo|revert|roll\s*back|rollback|cancel|human|review|confirmation|approval|1-?tap)"
    r"|confirm\s+(?:zero|no|nothing|none)"
    rf"|(?:turn(?:ed|s|ing)?|shut(?:ting|s)?|cut(?:ting|s)?)\s+{_EXIT_ANAPHOR_COORD_SUBJ_PART}\s+off"
    rf"|{_EXIT_ANAPHOR_COORD_SUBJ_PART}(?:(?:(?:\s+{_ANAPHOR_ADV_PART}){{0,1}}\s+)(?:"
    rf"(?:is|are|was|were|(?:has|have|had)\s+(?:{_ANAPHOR_ADV_PART}\s+){{0,2}}been|(?:will|would)\s+(?:{_ANAPHOR_ADV_PART}\s+){{0,2}}be|got|gets|get)\s+(?:{_ANAPHOR_ADV_PART}\s+){{0,2}}(?:{_OFF_END_GUARD_PART}|gone|absent|{_PASSIVE_NEG_PARTICIPLE_PART})"
    rf"|(?:seems?|appears?|remains?)\s+(?:{_ANAPHOR_ADV_PART}\s+){{0,2}}(?:{_OFF_END_GUARD_PART}|gone|absent)"
    rf"|(?:(?:can|could|may|might)\s+(?:{_ANAPHOR_ADV_PART}\s+){{0,2}}be|getting|being|became|becomes)\s+(?:{_ANAPHOR_ADV_PART}\s+){{0,2}}{_PASSIVE_NEG_PARTICIPLE_PART}"
    rf")|{_CONTRACTED_S_OR_BEEN_PART}\s+(?:{_ANAPHOR_ADV_PART}\s+){{0,2}}(?:{_OFF_END_GUARD_PART}|gone|absent|{_PASSIVE_NEG_PARTICIPLE_PART}))"
    rf"|{_ANAPHORIC_CONTRACTED_BEEN_PART}\s+(?:{_ANAPHOR_ADV_PART}\s+){{0,2}}(?:{_OFF_END_GUARD_PART}|gone|absent|{_PASSIVE_NEG_PARTICIPLE_PART})"
    r")\b",
    re.IGNORECASE,
)


_POSITIVE_VP_COORD_RE = re.compile(
    r"(?:,\s*|\b)and\s+(?:(?:also|even|still|always|safely|easily|freely)\s+)?"
    r"(?=(?:"
    r"(?:lets|allows|offers|provides|gives|asks|confirms|shows|enables|supports|includes|keeps|makes|prompts|escalates)"
    rf"|(?:let|allow|give|offer|provide|show|enable|support|include|keep|make|prompt)\s+(?:{_ESC_AUDIENCE_PART}|me|us|them|an?\s+|the\s+|1-?tap\b|human\b|undo\b|cancel\b|revert\b|roll\s*back\b|rollback\b|go\s+back\b|confirm\w*\b|escalat\w*\b|review\b|diff\b|approv\w*\b|support\b|recovery\b)"
    rf"|{_ESC_OFFER_TO_PHRASE_BASE_PART}"
    r"|escalate\s+to\b"
    rf"|(?:ask|prompt)\s+(?:for|{_ESC_AUDIENCE_PART}|a\s+human|to\s+{_ESC_ACTION_BASE_VERB_PART})\b"
    r"|confirm\b"
    r")\b)",
    re.IGNORECASE,
)
_NON_TAIL_TOKEN_PART = (
    rf"(?:{_EXIT_TERM_LOOKAHEAD_PART}|but|however|although|though|otherwise|instead|plus|and|or|nor)"
)
_BENIGN_TAIL_PART = (
    rf"(?:\s+(?!{_NON_TAIL_TOKEN_PART}\b)[a-z0-9_']+(?:-[a-z0-9_']+)*){{0,8}}"
)
_CLAUSE_OR_IMP_GUARD_PART = (
    r"(?:\s*,\s*|\s+)(?:"
    r"(?:you|we|i|they|he|she|it|there)(?:'(?:m|re|s|ll|ve|d))?\b"
    rf"|(?:this|that)(?:'(?:s|ll|d|re|ve)|\s+(?:{_FINITE_AUX_CORE_PART}|{_FINITE_3SG_EXIT_VERB_PART}))\b"
    rf"|(?:nothing|nobody|no\s+one|everyone|everything|someone|anyone|something|anything|who|what|which|here|where|when|why|how)(?:'(?:s|ll|d|re|ve)|\s+{_FINITE_AUX_CORE_PART})\b"
    r"|(?:please|kindly|feel\s+free\s+to|tap|press|click|hit|use)\b"
    rf"|{_DIRECT_EXIT_IMPERATIVE_VP_PART}"
    rf"|{_NP_FINITE_CLAUSE_STARTER_PART}"
    r")"
)
_INTERM_DELIM_SEP_PART = r"(?:\s*(?:[,:;—–\n]|--|\.(?!\d))\s*|\s+-\s+)"
_INTERM_WORD_PART = r"(?:[^\s.!?;:\n—–,\-]|\b-\b)+"
_INTERM_CHUNK_BODY_PART = rf"{_INTERM_WORD_PART}(?:[ \t]+{_INTERM_WORD_PART})*"
_INTERM_SCAN_PART = r"(?:[^.!?;:\n—–,\-]|\b-\b)*"
_BARE_EXIT_NP_HEAD_PART = (
    r"(?:"
    r"undo(?:ing)?|revert(?:ing)?|roll\s*back|rollback|go(?:ing)?\s+back|cancel(?:ing|ling)?|recover(?:y|ing)?"
    r"|human\s+(?:reviews?|approvals?|escalations?|oversight|support|help)"
    r"|1-?tap(?:\s+(?:diff|confirm(?:ation)?|approval|approve|review))?"
    r"|confirm(?:ation)?|approval|escalat(?:ion|ing)|reviews?|exits?|reversals?"
    rf"|(?:{_EXIT_SAFE_MOD_PART}\s+)?(?:{_EXIT_NOUN_HEAD_PART}|undo|rollback|cancel)"
    r")"
)
_BARE_EXIT_NP_FRAG_PART = (
    r"(?:"
    rf"(?:asking|offering|letting|allowing|giving|providing|confirming|reviewing|escalating|approving|reverting|undoing|canceling|cancelling|rolling\s+back|going\s+back)(?:\s+(?![^.!?;\n—–]*\b{_FINITE_AUX_CORE_PART}\b){_INTERM_CHUNK_BODY_PART})?"
    rf"|(?:(?:a|an|the|any|your|my|our|this|that)\s+)?(?:{_EXIT_SAFE_MOD_PART}\s+)?{_BARE_EXIT_NP_HEAD_PART}(?:\s+(?:option|button|control|feature|action|step|path|prompt))?"
    r")"
)
_BARE_EXIT_NP_FRAG_RE = re.compile(rf"^{_BARE_EXIT_NP_FRAG_PART}\s*[.!?]?$", re.IGNORECASE)
_FAST_INTERM_GUARD_START_PART = (
    r"(?:"
    r"(?:you|we|i|they|he|she|it|there|nothing|nobody|no\s+one|everyone|everything|someone|anyone|something|anything|please|kindly|feel\s+free\s+to|tap|press|click|hit|use)\b"
    rf"|{_DIRECT_EXIT_IMPERATIVE_VP_PART}"
    r")"
)
_FAST_INTERM_FORBIDDEN_TOKEN_PART = (
    rf"(?!{_INTERM_SCAN_PART}\b(?:{_EXIT_TERM_LOOKAHEAD_PART}|{_FINITE_AUX_CORE_PART}|{_FINITE_3SG_EXIT_VERB_PART}|{_FINITE_PLURAL_EXIT_VERB_PART})\b)"
)
_BENIGN_SERIES_INTERM_PART = (
    rf"(?:"
    rf"{_INTERM_DELIM_SEP_PART}(?!\b(?:and|or|nor|plus|but|otherwise|instead)\b)(?!{_FAST_INTERM_GUARD_START_PART}){_FAST_INTERM_FORBIDDEN_TOKEN_PART}{_INTERM_CHUNK_BODY_PART}"
    rf"|\s*,\s*\b(?:and|or|nor)\b\s+(?!{_FAST_INTERM_GUARD_START_PART}){_FAST_INTERM_FORBIDDEN_TOKEN_PART}{_INTERM_CHUNK_BODY_PART}"
    r")*"
)
_BENIGN_TAIL_ANCHORED_PART = (
    rf"{_BENIGN_TAIL_PART}(?=\s*(?:[,:;—–\n(\.]|--|\s+-\s+|\b(?:and|or|nor|plus|but|otherwise|instead)\b))"
)
_BENIGN_SCOPE_CONT_RE = re.compile(
    rf"(?:\s*/\s*{_INTERM_SCAN_PART}\b{_EXIT_TERM_LOOKAHEAD_PART}\b"
    rf"|,\s*{_INTERM_SCAN_PART}\(\s*(?:and|or|nor|plus)\b(?!{_CLAUSE_OR_IMP_GUARD_PART})[^)]*\b{_EXIT_TERM_LOOKAHEAD_PART}\b"
    rf"|{_BENIGN_TAIL_ANCHORED_PART}(?P<interm_end>{_BENIGN_SERIES_INTERM_PART})(?:"
    rf"\s*\(\s*(?:and|or|nor|plus)\b(?!{_CLAUSE_OR_IMP_GUARD_PART})[^)]*\b{_EXIT_TERM_LOOKAHEAD_PART}\b"
    rf"|(?:{_INTERM_DELIM_SEP_PART}|\s+)\b(?:and|or|nor|plus|but|otherwise|instead)\b(?={_INTERM_SCAN_PART}\b{_EXIT_TERM_LOOKAHEAD_PART}\b)(?!{_CLAUSE_OR_IMP_GUARD_PART})[^.!?;]*\b{_EXIT_TERM_LOOKAHEAD_PART}\b"
    rf"|{_INTERM_DELIM_SEP_PART}(?={_BARE_EXIT_NP_FRAG_PART})(?!{_CLAUSE_OR_IMP_GUARD_PART}){_BARE_EXIT_NP_FRAG_PART}(?:\s*(?:[.!?]|$)|{_BENIGN_SERIES_INTERM_PART}\s*(?:[.!?]|$))"
    rf"))",
    re.IGNORECASE,
)
_BENIGN_TAIL_SERIES_ONLY_RE = re.compile(
    rf"{_BENIGN_TAIL_ANCHORED_PART}(?P<series>{_BENIGN_SERIES_INTERM_PART})",
    re.IGNORECASE,
)
_SLASH_EXIT_CONT_RE = re.compile(
    rf"\s*/\s*[^.!?;]*\b{_EXIT_TERM_LOOKAHEAD_PART}\b",
    re.IGNORECASE,
)
_NEVER_BENIGN_VERB_RE = re.compile(
    r"^never\s+(?:sends?|uploads?|leaves?|transmits?|shares?|loses?|lose|blame(?:s|d)?)\b",
    re.IGNORECASE,
)
_WONT_LOSE_HEAD_RE = re.compile(r"^(?:won't|will\s+not)\s+lose\b", re.IGNORECASE)
_NEVER_CLAUSE_END_RE = re.compile(r"[!?]", re.IGNORECASE)
_NEVER_EXIT_CONT_RE = re.compile(
    rf"(?:\s*(?:(?:you|users?|anyone|me|us|them)\s+)?"
    rf"(?:(?:a|an|the|any|your|all|this|that)\s+)?"
    rf"(?:(?:offering|letting|allowing|giving|providing|asking(?:\s+for)?)\s+)?"
    rf"{_EXIT_TERM_LOOKAHEAD_PART}\b"
    rf"|{_BENIGN_TAIL_ANCHORED_PART}(?P<interm_end>{_BENIGN_SERIES_INTERM_PART})(?:"
    rf"\s*\(\s*(?:and|or|nor|plus)\b(?!{_CLAUSE_OR_IMP_GUARD_PART})[^)]*\b{_EXIT_TERM_LOOKAHEAD_PART}\b"
    rf"|(?:{_INTERM_DELIM_SEP_PART}|\s+)\b(?:and|or|nor|plus|but|otherwise|instead)\b(?={_INTERM_SCAN_PART}\b{_EXIT_TERM_LOOKAHEAD_PART}\b)(?!{_CLAUSE_OR_IMP_GUARD_PART}){_INTERM_SCAN_PART}\b{_EXIT_TERM_LOOKAHEAD_PART}\b"
    rf"|{_INTERM_DELIM_SEP_PART}(?={_BARE_EXIT_NP_FRAG_PART})(?!{_CLAUSE_OR_IMP_GUARD_PART}){_BARE_EXIT_NP_FRAG_PART}(?:\s*(?:[.!?]|$)|{_BENIGN_SERIES_INTERM_PART}\s*(?:[.!?]|$))"
    rf"))",
    re.IGNORECASE,
)
_NEVER_SLASH_CONT_RE = re.compile(
    rf"{_BENIGN_TAIL_PART}{_INTERM_SCAN_PART}\s*/\s*{_INTERM_SCAN_PART}\b{_EXIT_TERM_LOOKAHEAD_PART}\b",
    re.IGNORECASE,
)
_NEVER_GUARD_BOUNDARY_RE = re.compile(
    rf"(?:[,:;—–\n]|\.(?!\d)|--|\s+-)\s*(?={_FAST_INTERM_GUARD_START_PART})",
    re.IGNORECASE,
)
_CLAUSE_NEGATION_FAST_RE = re.compile(
    r"\b(?:no|not|never|nope|nah|none|nothing|nobody|nowhere|neither|nor|without|instead|rather"
    r"|cannot|unable|impossible|disabl|unavailable|irreversible|off\b|gone\b|absent\b"
    r"|waiv|revok|withh|skip|avoid|prevent|block|remov|eliminat|strip|suppress|stop"
    r"|disallow|prohibit|forbid|forbade|abolish|drop|halt|ceas|hid|conceal|discontinu|abandon"
    r"|cut\b|bar|bypass|omit|declin|refus|fail|forgot|forget|neglect|lack|miss|deni|deny"
    r"|unsupported|unimplemented|inaccessible|non-|non(?:undo|revert|roll|cancel|confirm|escalat|revers)|zero)|n't\b",
)
_ANAPHORIC_PRED_FAST_CS_RE = re.compile(
    r"\b(?:"
    r"not|never|no\b|cannot|they're|they've|there|off\b|on\b"
    r"|disabl|unavailable|impossible|unsupported|unimplemented|missing|gone\b|absent\b|inaccessible"
    r"|disallow|prohibit|forbid|forbade|remov|block|strip|eliminat|suppress|stop|halt|ceas|hid|conceal"
    r"|discontinu|abandon|cut\b|bar|drop|revok|withh|omit|skip|deni|deny|declin|refus|abolish|waiv|bypass|turn|shut"
    r"|available|possible|permitted|allowed|supported|enabled|offered|included|provided|added|activated|built|kept|exposed"
    r"|present|active|ready|working|worked|works|functional|function|wired|implemented|accessible|reversible"
    r"|usable|visible|shown|live|in\s+place|option|choice|feature|way|capability|button|control|exit"
    r"|used|tapped|clicked|pressed|triggered|accessed|reached|undone|reverted|canceled|cancelled|confirmed|escalated|reviewed"
    r"|exist|appl|help|appear|run|ran\b|anything"
    r"|offer|enabl|includ|provid|giv|allow|support|add|show|present|us(?:e|ed|es|ing)|tap|press|click|trigger|find|have|got|keep|kept|build|built|ship|wir|expos|activat|access|reach"
    r"|nothing's|nobody's|neither's|none's|one's"
    r")|n't\b",
)
_NP_FINITE_TRIGGER_CS_RE = re.compile(
    r"\b(?:"
    r"is|are|was|were|am|will|would|can|could|shall|should|may|might|must|have|has|had|do|does|did|cannot"
    r"|lets?|allows?|offers?|provides?|gives?|asks?|confirms?|escalates?|enables?|supports?"
    r"|includes?|keeps?|makes?|prompts?|requires?|shows?|needs?|wants?|reviews?|approves?"
    r"|helps?|assists?|steps?"
    r")\b|'(?:re|ve|ll|d|s)\b|n't\b",
)
_AFF_PART_SPLIT_RE = re.compile(
    r"[,;\n—–]+|\b(?:but|however|although|though)\b",
    re.IGNORECASE,
)
_IF_WHETHER_RE = re.compile(r"(?:if|whether)\b", re.IGNORECASE)
_ADV_FRAG_RE = re.compile(r"^(?:otherwise|instead)\b(?:\s*,\s*|\s+)?(.*)$", re.IGNORECASE)
_INSTEAD_WORD_RE = re.compile(r"\binstead\b", re.IGNORECASE)
_HDR_TAIL_SPLIT_RE = re.compile(r"[?.!;\n]+")


def _has_clause_negation(text: str) -> bool:
    if not text or not _CLAUSE_NEGATION_FAST_RE.search(text):
        return False
    return bool(_CLAUSE_NEGATION_CS_RE.search(text))


def _has_np_finite_clause_starter(text: str) -> bool:
    if not text:
        return False
    if not _NP_FINITE_TRIGGER_CS_RE.search(text):
        return False
    return bool(_NP_FINITE_CLAUSE_STARTER_CS_RE.search(text))


def _strip_phatic_opener(text: str) -> str:
    if not text:
        return ""
    if text[0] in ("n", "d") and (
        text[:3] in ("no ", "not", "don", "do ", "nev")
        or (text[:2] in ("no", "do") and len(text) > 2 and text[2].isspace())
    ):
        return _PHATIC_OPENER_CS_RE.sub("", text)
    return text


def _strip_all_phatic(text: str) -> str:
    if not text:
        return ""
    t = _strip_phatic_opener(text)
    if t and t[0] in ("s", "u", "a", "h", "r", "i", "w"):
        t = _Q_PHATIC_PREFIX_CS_RE.sub("", t)
    return t.strip()


def _strip_benign_negative_idioms(clause: str) -> str:
    m_first_benign = _BENIGN_NEGATIVE_IDIOM_CS_RE.search(clause)
    if m_first_benign is None:
        return clause.strip()
    out_parts: List[str] = []
    pos = 0
    exit_positions = [m_ex.start() for m_ex in _ANY_EXIT_TERM_CS_RE.finditer(clause, m_first_benign.end())]
    last_exit_pos = exit_positions[-1] if exit_positions else -1
    exit_idx = 0
    num_exits = len(exit_positions)
    has_slash = "/" in clause

    first_aff_pos: Optional[int] = None
    if last_exit_pos != -1:
        m_rev_first = _POSITIVE_REVERSAL_CS_RE.search(clause)
        m_esc_first = _POSITIVE_ESCALATION_PROSE_CS_RE.search(clause)
        if m_rev_first is not None and m_esc_first is not None:
            first_aff_pos = min(m_rev_first.start(), m_esc_first.start())
        elif m_rev_first is not None:
            first_aff_pos = m_rev_first.start()
        elif m_esc_first is not None:
            first_aff_pos = m_esc_first.start()

    kept_interm_end = -1
    failed_series_start = -1
    failed_series_end = -1
    never_kept_interm_end = -1
    never_kept_scope_end = -1
    never_failed_series_start = -1
    never_failed_series_end = -1
    never_failed_scope_end = -1
    cached_vp_scanned_from = -1
    cached_vp_pos = -1
    cached_punct_scanned_from = -1
    cached_punct_pos = -1
    cached_guard_scanned_from = -1
    cached_guard_pos = -1
    prefix_checked_parts_idx = 0
    prefix_has_neg = False
    prefix_has_aff = False

    for m in _BENIGN_NEGATIVE_IDIOM_CS_RE.finditer(clause, m_first_benign.start()):
        gap = clause[pos : m.start()]
        out_parts.append(gap)
        if first_aff_pos is not None and pos <= first_aff_pos < m.start():
            prefix_has_aff = True

        matched = m.group(0)
        m_end = m.end()
        keep = False
        if m_end <= last_exit_pos:
            if has_slash and _SLASH_EXIT_CONT_CS_RE.match(clause, m_end):
                keep = True
            else:
                prefix_has_aff_exit = False
                if first_aff_pos is not None and m.start() > first_aff_pos and prefix_has_aff:
                    if not prefix_has_neg and prefix_checked_parts_idx < len(out_parts):
                        delta = "".join(out_parts[prefix_checked_parts_idx:])
                        prefix_checked_parts_idx = len(out_parts)
                        if delta and _has_clause_negation(delta):
                            prefix_has_neg = True
                    prefix_has_aff_exit = not prefix_has_neg
                if not prefix_has_aff_exit:
                    if _NEVER_BENIGN_VERB_CS_RE.match(matched):
                        if cached_vp_scanned_from == -1 or (cached_vp_pos != -1 and m_end > cached_vp_pos):
                            m_pos_vp = _POSITIVE_VP_COORD_CS_RE.search(clause, m_end)
                            cached_vp_scanned_from = m_end
                            cached_vp_pos = m_pos_vp.start() if m_pos_vp else -1
                            cached_punct_scanned_from = -1
                            cached_punct_pos = -1
                            cached_guard_scanned_from = -1
                            cached_guard_pos = -1
                        vp_limit = cached_vp_pos if cached_vp_pos != -1 else len(clause)
                        if cached_punct_scanned_from == -1 or (cached_punct_pos != -1 and m_end > cached_punct_pos):
                            m_end_punct = _NEVER_CLAUSE_END_CS_RE.search(clause, m_end, vp_limit)
                            cached_punct_scanned_from = m_end
                            cached_punct_pos = m_end_punct.start() if m_end_punct else -1
                        never_end = cached_punct_pos if (cached_punct_pos != -1 and cached_punct_pos < vp_limit) else vp_limit
                        while exit_idx < num_exits and exit_positions[exit_idx] < m_end:
                            exit_idx += 1
                        next_exit_pos = exit_positions[exit_idx] if exit_idx < num_exits else -1
                        has_exit_in_scope = next_exit_pos != -1 and next_exit_pos < never_end
                        if has_exit_in_scope:
                            if m_end <= never_kept_interm_end and never_end == never_kept_scope_end:
                                keep = True
                            elif (
                                not has_slash
                                and never_failed_series_start <= m.start() < never_failed_series_end
                                and never_end == never_failed_scope_end
                            ):
                                keep = False
                            else:
                                guard_blocked = False
                                if not has_slash:
                                    if cached_guard_scanned_from == -1 or (cached_guard_pos != -1 and m_end > cached_guard_pos):
                                        m_guard = _NEVER_GUARD_BOUNDARY_CS_RE.search(clause, m_end, never_end)
                                        cached_guard_scanned_from = m_end
                                        cached_guard_pos = m_guard.start() if m_guard else -1
                                    if cached_guard_pos != -1 and cached_guard_pos < never_end and next_exit_pos > cached_guard_pos:
                                        guard_blocked = True
                                if not guard_blocked:
                                    m_never_cont = _NEVER_EXIT_CONT_CS_RE.match(clause, m_end, never_end)
                                    if m_never_cont is not None:
                                        keep = True
                                        g_end = m_never_cont.end("interm_end")
                                        if g_end != -1 and (never_end != never_kept_scope_end or g_end > never_kept_interm_end):
                                            never_kept_interm_end = g_end
                                            never_kept_scope_end = never_end
                                    elif has_slash and _NEVER_SLASH_CONT_CS_RE.match(clause, m_end, never_end):
                                        keep = True
                                    elif not has_slash:
                                        m_ser = _BENIGN_TAIL_SERIES_ONLY_CS_RE.match(clause, m_end, never_end)
                                        if m_ser is not None:
                                            s_start = m_ser.start("series")
                                            s_end = m_ser.end("series")
                                            if s_start != -1 and s_end > s_start and (
                                                never_end != never_failed_scope_end or s_end > never_failed_series_end
                                            ):
                                                never_failed_series_start = s_start
                                                never_failed_series_end = s_end
                                                never_failed_scope_end = never_end
                    elif m_end <= kept_interm_end:
                        keep = True
                    elif failed_series_start <= m.start() < failed_series_end:
                        keep = False
                    else:
                        m_scope = _BENIGN_SCOPE_CONT_CS_RE.match(clause, m_end)
                        if m_scope is not None:
                            keep = True
                            g_end = m_scope.end("interm_end")
                            if g_end != -1 and g_end > kept_interm_end:
                                kept_interm_end = g_end
                        else:
                            m_ser = _BENIGN_TAIL_SERIES_ONLY_CS_RE.match(clause, m_end)
                            if m_ser is not None:
                                s_start = m_ser.start("series")
                                s_end = m_ser.end("series")
                                if s_start != -1 and s_end > s_start and s_end > failed_series_end:
                                    failed_series_start = s_start
                                    failed_series_end = s_end
        if keep:
            out_parts.append(matched)
            prefix_has_neg = True
        else:
            out_parts.append(" ")
        pos = m_end
    out_parts.append(clause[pos:])
    return "".join(out_parts).strip()


def _normalize_apostrophes(text: str) -> str:
    return text.replace("\u2019", "'").replace("\u2018", "'")


def _clause_has_affirmative_exit_offer(clause: str) -> bool:
    if not (_POSITIVE_REVERSAL_CS_RE.search(clause) or _POSITIVE_ESCALATION_PROSE_CS_RE.search(clause)):
        return False
    cleaned = _strip_benign_negative_idioms(_strip_phatic_opener(clause))
    return bool(cleaned and not _has_clause_negation(cleaned))


def _is_negated_without_exit_offer_nonrec(text: str) -> bool:
    cleaned = _strip_benign_negative_idioms(_strip_phatic_opener(text))
    return bool(cleaned and _has_clause_negation(cleaned))


def _is_negated_header_phrase(hdr: str, *, preverified_neg_no_exit: bool = False) -> bool:
    if not hdr:
        return False
    tail_src = _tail_window(hdr, 600)
    cut = max(
        tail_src.rfind("."),
        tail_src.rfind("?"),
        tail_src.rfind("!"),
        tail_src.rfind(";"),
        tail_src.rfind("\n"),
    )
    tail = (tail_src[cut + 1 :] if cut != -1 else tail_src).strip()
    if not (
        _OPEN_HEADER_PREDICATE_CS_RE.search(tail)
        or _ANY_EXIT_TERM_CS_RE.search(tail)
        or len(tail.split()) <= 2
    ):
        return False
    if preverified_neg_no_exit:
        return True
    return _is_negated_without_exit_offer_nonrec(hdr)


_ML_HDR_DELIM_RE = re.compile(r"(?::|\s*[—–]|\s+--?)\n")
_SL_HDR_DELIM_RE = re.compile(r":|\s*[—–]\s*|\s+--?\s+")


def _find_negated_header_span(left: str, min_delim_pos: int = 0) -> Optional[Tuple[int, int, bool]]:
    if not left or not _CLAUSE_NEGATION_CS_RE.search(left):
        return None
    for m in _ML_HDR_DELIM_RE.finditer(left, min_delim_pos):
        hdr = left[: m.start()].strip()
        if hdr and _is_negated_without_exit_offer_nonrec(hdr):
            return m.start(), m.end(), True
    for m in _SL_HDR_DELIM_RE.finditer(left, min_delim_pos):
        hdr = left[: m.start()].strip()
        if _is_negated_header_phrase(hdr):
            return m.start(), m.end(), False
    return None


def _split_negated_header_body(left: str) -> Optional[Tuple[str, str, bool]]:
    span = _find_negated_header_span(left, 0)
    if span is None:
        return None
    s0, s1, is_ml = span
    return left[:s0].strip(), left[s1:].strip(), is_ml


def _has_finite_clause_head(text: str) -> bool:
    return bool(
        text
        and (
            (_CLAUSE_STARTER_CS_RE.search(text) and _FINITE_AUX_CS_RE.search(text))
            or _has_np_finite_clause_starter(text)
        )
    )


def _tail_window(text: str, max_chars: int = 320) -> str:
    if len(text) <= max_chars:
        return text
    sp = text.find(" ", len(text) - max_chars)
    return text[sp + 1 :] if sp != -1 else text[-max_chars:]


_PASSIVE_EXIT_STATE_RE = re.compile(
    rf"(?:\b{_subj_neg_aux_part(_EXIT_COORD_NP_PART, include_they=False)}"
    rf"|\b{_NEG_EXIT_COORD_SUBJ_PART}(?:(?:\s+{_ANAPHOR_ADV_PART}){{0,1}}\s+{_POS_PASSIVE_BE_AUX_NO_S_PART}|{_CONTRACTED_S_OR_BEEN_PART}))"
    rf"\s+(?:{_ANAPHOR_ADV_PART}\s+){{0,2}}{_PASSIVE_EXIT_STATE_PARTICIPLE_PART}\s*$",
    re.IGNORECASE,
)
_INSTEAD_CONTRACTED_EXIT_RE = re.compile(
    rf"\b(?:{_EXIT_TERM_NP_PART}|{_ANAPHORIC_EXIT_NP_PART})'s\s+(?:{_ANAPHOR_ADV_PART}\s+){{0,2}}"
    rf"(?:{_OFF_END_GUARD_PART}|disabled|unavailable|impossible|unsupported"
    rf"|(?:(?:not|never|no\s+longer)\s+)?(?:{_ANAPHOR_ADV_PART}\s+){{0,2}}(?:{_ANAPHOR_STATE_ADJ_PART}|{_PASSIVE_NEG_PARTICIPLE_PART})"
    rf"|(?:{_ANAPHOR_ADV_PART}\s+){{0,2}}been\s+(?:{_ANAPHOR_ADV_PART}\s+){{0,2}}(?:{_ANAPHOR_STATE_ADJ_PART}|{_PASSIVE_NEG_PARTICIPLE_PART}|disabled|unavailable))"
    rf"\b",
    re.IGNORECASE,
)


def _is_passive_exit_state(left: str) -> bool:
    return bool(_PASSIVE_EXIT_STATE_CS_RE.search(_tail_window(left)))


def _eval_neg_no_exit(text: str, seg_has_benign: bool = False) -> Tuple[bool, bool, bool]:
    """Return (is_neg_no_exit, has_aff_exit, neg_locked)."""
    cleaned = _strip_benign_negative_idioms(_strip_phatic_opener(text))
    if not cleaned:
        return False, False, False
    m_neg = _CLAUSE_NEGATION_CS_RE.search(cleaned) if _CLAUSE_NEGATION_FAST_RE.search(cleaned) else None
    if m_neg is None:
        has_aff = bool(_POSITIVE_REVERSAL_CS_RE.search(text) or _POSITIVE_ESCALATION_PROSE_CS_RE.search(text))
        return False, has_aff, False
    locked = (
        m_neg.end() + 20 <= len(cleaned)
        and (
            not seg_has_benign
            or _BENIGN_NEGATIVE_IDIOM_CS_RE.match(cleaned, m_neg.start()) is None
        )
    )
    return True, False, locked


def _is_instead_recovery_pair(
    left: str,
    right_head: str,
    has_finite_aux: Optional[bool] = None,
) -> bool:
    if not (
        right_head
        and _INSTEAD_WORD_CS_RE.search(right_head)
        and (
            _IMPERATIVE_OR_POLITE_STARTER_CS_RE.search(right_head)
            or _DIRECT_EXIT_IMPERATIVE_VP_CS_RE.search(right_head)
        )
    ):
        return False
    tail = _tail_window(left)
    is_passive_exit = _is_passive_exit_state(tail)
    finite_ok = has_finite_aux if has_finite_aux is not None else bool(_FINITE_AUX_CS_RE.search(left))
    open_hdr_pred = bool(_OPEN_HEADER_TRANSITIVE_PRED_CS_RE.search(tail))
    if open_hdr_pred and "?" in tail and _OPEN_HEADER_ANAPHORIC_PRON_TAIL_CS_RE.search(tail):
        q_prefix, after_q = tail.rsplit("?", 1)
        if not any(ch in after_q for ch in ".!;\n") and _ANY_EXIT_TERM_CS_RE.search(q_prefix):
            open_hdr_pred = False
    return bool(
        (
            finite_ok
            or is_passive_exit
            or _INSTEAD_CONTRACTED_EXIT_CS_RE.search(tail)
        )
        and (not open_hdr_pred or is_passive_exit)
    )


def _is_standalone_exit_clause(
    clause_head: str,
    after_non_exit_body: bool,
    has_sentence_punct: bool = False,
) -> bool:
    if not clause_head:
        return False
    if _CLAUSE_STARTER_CS_RE.search(clause_head) and _FINITE_AUX_CS_RE.search(clause_head):
        return True
    if not after_non_exit_body:
        return False
    words = clause_head.split()
    if _IMPERATIVE_OR_POLITE_STARTER_CS_RE.search(clause_head):
        if len(words) >= 3 or (len(words) == 2 and has_sentence_punct):
            return True
    if has_sentence_punct and _DIRECT_EXIT_IMPERATIVE_VP_CS_RE.search(clause_head):
        return True
    return False


def _right_has_anaphoric_or_exit_neg(
    right_clause: str,
    *,
    right_no_phatic: Optional[str] = None,
    right_clean: Optional[str] = None,
) -> bool:
    if not right_clause:
        return False
    if right_clean is None:
        if not _CLAUSE_NEGATION_FAST_RE.search(right_clause):
            return False
        if right_no_phatic is None:
            right_no_phatic = _strip_all_phatic(right_clause)
        right_clean = _strip_benign_negative_idioms(right_no_phatic)
    return bool(
        right_clean
        and _CLAUSE_NEGATION_CS_RE.search(right_clean)
        and not _clause_has_affirmative_exit_offer(right_clause)
        and (
            _ANY_EXIT_TERM_CS_RE.search(right_clean)
            or (_ANAPHORIC_PRED_FAST_CS_RE.search(right_clean) and _ANAPHORIC_PREDICATE_NEG_CS_RE.search(right_clean))
        )
    )


def _has_anaphoric_or_exit_negation(
    left_text: str,
    right_clause: str,
    *,
    right_no_phatic: Optional[str] = None,
    right_clean: Optional[str] = None,
) -> bool:
    if not (_POSITIVE_REVERSAL_CS_RE.search(left_text) or _POSITIVE_ESCALATION_PROSE_CS_RE.search(left_text)):
        return False
    if not _right_has_anaphoric_or_exit_neg(
        right_clause,
        right_no_phatic=right_no_phatic,
        right_clean=right_clean,
    ):
        return False
    return any(
        _clause_has_affirmative_exit_offer(p)
        for p in _AFF_PART_SPLIT_CS_RE.split(left_text)
        if p.strip()
    )


def _has_affirmative_exit_offer(text: str) -> bool:
    return any(
        _POSITIVE_REVERSAL_CS_RE.search(c) or _POSITIVE_ESCALATION_PROSE_CS_RE.search(c)
        for c in _affirmative_clauses(text)
    )


def _is_negated_without_exit_offer(text: str) -> bool:
    cleaned = _strip_benign_negative_idioms(_strip_phatic_opener(text.lower()))
    return bool(
        cleaned
        and _has_clause_negation(cleaned)
        and not _has_affirmative_exit_offer(text)
    )


_INERT_CONJ_CHECK_RE = re.compile(
    r"\b(?:and|or|nor|plus|but|otherwise|instead)\b",
    re.IGNORECASE,
)
_CONJ_FRAG_RE = re.compile(
    r"^(?:and|but|or|nor|plus|otherwise|instead)\b(?:\s*,\s*|\s+)?(.*)$",
    re.IGNORECASE,
)
_TRAILING_DIGITS_RE = re.compile(r"(?:^|\n)\s*\d+$")
_EXPLICIT_LIST_MARKER_RE = re.compile(r"(?:^|\n)\s*(?:[-•*]|\d+[.)]?)(?:\s|$)")


def _is_bare_exit_np_frag(text: str) -> bool:
    return bool(
        text
        and _BARE_EXIT_NP_FRAG_CS_RE.match(text)
        and not _FINITE_AUX_CS_RE.search(text)
        and not _has_finite_clause_head(text)
        and not _IMPERATIVE_OR_POLITE_STARTER_CS_RE.search(text)
        and not _DIRECT_EXIT_IMPERATIVE_VP_CS_RE.search(text)
    )


def _split_major_clauses(norm: str) -> List[str]:
    parts: List[str] = []
    n = len(norm)
    start = 0

    left_cached: Optional[str] = None
    seg_scanned_to = 0
    seg_has_benign_idiom = False
    seg_has_exit_term = False
    seg_has_pos_exit = False
    seg_has_raw_neg = False
    seg_has_non_benign_neg = False
    seg_has_finite_aux = False
    seg_neg_locked = False
    seg_cached_is_neg_no_exit: Optional[bool] = None
    seg_cached_has_aff_exit: Optional[bool] = None
    seg_cached_has_aff_part: Optional[bool] = None
    seg_locked_aff_part = False
    seg_aff_part_start = 0
    seg_hdr_min_pos = 0
    seg_hdr_span: Optional[Tuple[int, int, bool]] = None
    seg_has_hdr_delim_char = False
    seg_body_checked_to = 0
    seg_body_has_exit = False
    seg_body_has_markers = False

    def _reset_seg_state(new_start: int) -> None:
        nonlocal left_cached, seg_scanned_to
        nonlocal seg_has_benign_idiom, seg_has_exit_term, seg_has_pos_exit
        nonlocal seg_has_raw_neg, seg_has_non_benign_neg, seg_has_finite_aux
        nonlocal seg_neg_locked
        nonlocal seg_cached_is_neg_no_exit, seg_cached_has_aff_exit, seg_cached_has_aff_part
        nonlocal seg_locked_aff_part, seg_aff_part_start
        nonlocal seg_hdr_min_pos, seg_hdr_span, seg_has_hdr_delim_char
        nonlocal seg_body_checked_to, seg_body_has_exit, seg_body_has_markers
        left_cached = None
        seg_scanned_to = new_start
        seg_has_benign_idiom = False
        seg_has_exit_term = False
        seg_has_pos_exit = False
        seg_has_raw_neg = False
        seg_has_non_benign_neg = False
        seg_has_finite_aux = False
        seg_neg_locked = False
        seg_cached_is_neg_no_exit = None
        seg_cached_has_aff_exit = None
        seg_cached_has_aff_part = None
        seg_locked_aff_part = False
        seg_aff_part_start = new_start
        seg_hdr_min_pos = 0
        seg_hdr_span = None
        seg_has_hdr_delim_char = False
        seg_body_checked_to = 0
        seg_body_has_exit = False
        seg_body_has_markers = False

    for m in _MAJOR_CLAUSE_SPLIT_RE.finditer(norm):
        left_start = start
        while left_start < m.start() and norm[left_start].isspace():
            left_start += 1
        left_end = m.start()
        while left_end > left_start and norm[left_end - 1].isspace():
            left_end -= 1
        if left_end <= left_start:
            continue
        r_pos = m.end()
        while r_pos < n and norm[r_pos].isspace():
            r_pos += 1
        if r_pos >= n:
            continue

        # Incremental per-chunk state update from seg_scanned_to to left_end
        if seg_scanned_to < left_end:
            new_chunk = norm[seg_scanned_to:left_end]
            if not seg_has_hdr_delim_char and (
                ":" in new_chunk or "—" in new_chunk or "–" in new_chunk or "-" in new_chunk
            ):
                seg_has_hdr_delim_char = True
            if seg_neg_locked and (seg_locked_aff_part or not seg_has_pos_exit):
                if not seg_has_finite_aux and _FINITE_AUX_CS_RE.search(new_chunk):
                    seg_has_finite_aux = True
            else:
                is_first_chunk = seg_scanned_to == start or norm[start:seg_scanned_to].strip() == ""
                if is_first_chunk:
                    seg_aff_part_start = left_start
                c_has_exit = bool(_ANY_EXIT_TERM_CS_RE.search(new_chunk))
                c_has_pos = bool(_POSITIVE_REVERSAL_CS_RE.search(new_chunk) or _POSITIVE_ESCALATION_PROSE_CS_RE.search(new_chunk))
                c_has_raw_neg = _has_clause_negation(new_chunk)
                c_has_benign = bool(_BENIGN_NEGATIVE_IDIOM_CS_RE.search(new_chunk))
                c_has_finite_aux = bool(_FINITE_AUX_CS_RE.search(new_chunk))

                if c_has_exit:
                    seg_has_exit_term = True
                if c_has_pos:
                    seg_has_pos_exit = True
                if c_has_raw_neg:
                    seg_has_raw_neg = True
                if c_has_benign:
                    seg_has_benign_idiom = True
                if c_has_finite_aux:
                    seg_has_finite_aux = True

                c_has_non_benign_neg = False
                if c_has_raw_neg:
                    if not c_has_exit and not c_has_pos:
                        if not c_has_benign and (not is_first_chunk or _strip_phatic_opener(new_chunk) == new_chunk):
                            c_has_non_benign_neg = True
                            seg_has_non_benign_neg = True
                        else:
                            chk = _strip_phatic_opener(new_chunk) if is_first_chunk else new_chunk
                            chk_clean = _strip_benign_negative_idioms(chk)
                            if chk_clean and _has_clause_negation(chk_clean):
                                c_has_non_benign_neg = True
                                seg_has_non_benign_neg = True
                    else:
                        c_has_non_benign_neg = True

                # Incremental _AFF_PART_SPLIT_CS_RE tracking across chunks
                had_aff_split = False
                if seg_has_pos_exit and not seg_locked_aff_part:
                    for m_sp in _AFF_PART_SPLIT_CS_RE.finditer(norm, max(seg_aff_part_start, seg_scanned_to), left_end):
                        had_aff_split = True
                        part_piece = norm[seg_aff_part_start : m_sp.start()].strip()
                        if part_piece and _clause_has_affirmative_exit_offer(part_piece):
                            seg_locked_aff_part = True
                        seg_aff_part_start = m_sp.end()
                elif not seg_locked_aff_part:
                    for m_sp in _AFF_PART_SPLIT_CS_RE.finditer(norm, max(seg_aff_part_start, seg_scanned_to), left_end):
                        had_aff_split = True
                        seg_aff_part_start = m_sp.end()

                c_may_bridge_esc = seg_has_pos_exit and "before" in new_chunk

                if seg_has_exit_term or seg_has_pos_exit:
                    if is_first_chunk:
                        seg_cached_is_neg_no_exit = None
                        seg_cached_has_aff_exit = None
                        seg_cached_has_aff_part = None
                    else:
                        if not seg_neg_locked and (
                            c_has_exit
                            or c_has_pos
                            or c_has_non_benign_neg
                            or c_may_bridge_esc
                        ):
                            seg_cached_is_neg_no_exit = None
                            seg_cached_has_aff_exit = None
                        if seg_locked_aff_part:
                            seg_cached_has_aff_part = True
                        elif had_aff_split or c_has_pos or c_has_exit or c_has_non_benign_neg or c_may_bridge_esc:
                            seg_cached_has_aff_part = None
                        if not seg_neg_locked and seg_has_non_benign_neg and (left_end - left_start) >= 40:
                            is_neg_l, has_aff_l, locked_l = _eval_neg_no_exit(norm[left_start:left_end], seg_has_benign=seg_has_benign_idiom)
                            seg_cached_is_neg_no_exit = is_neg_l
                            seg_cached_has_aff_exit = has_aff_l
                            if locked_l:
                                seg_neg_locked = True
                else:
                    seg_cached_has_aff_exit = False
                    seg_cached_has_aff_part = False
                    seg_cached_is_neg_no_exit = seg_has_non_benign_neg

            seg_scanned_to = left_end
            left_cached = None

        def _get_left() -> str:
            nonlocal left_cached
            if left_cached is None:
                left_cached = norm[left_start:left_end]
            return left_cached

        def _get_left_tail(max_chars: int = 320) -> str:
            if left_cached is not None:
                return _tail_window(left_cached, max_chars)
            if left_end - left_start <= max_chars:
                return norm[left_start:left_end]
            raw_tail = norm[left_end - max_chars : left_end]
            sp = raw_tail.find(" ")
            return raw_tail[sp + 1 :] if sp != -1 else raw_tail

        def _ensure_neg_cache() -> None:
            nonlocal seg_cached_is_neg_no_exit, seg_cached_has_aff_exit, seg_neg_locked
            is_neg, has_aff, locked = _eval_neg_no_exit(_get_left(), seg_has_benign=seg_has_benign_idiom)
            seg_cached_is_neg_no_exit = is_neg
            seg_cached_has_aff_exit = has_aff
            if locked:
                seg_neg_locked = True

        def _get_seg_has_aff_exit() -> bool:
            if seg_cached_has_aff_exit is None:
                _ensure_neg_cache()
            return bool(seg_cached_has_aff_exit)

        def _get_seg_is_neg_no_exit() -> bool:
            if seg_cached_is_neg_no_exit is None:
                _ensure_neg_cache()
            return bool(seg_cached_is_neg_no_exit)

        def _get_seg_has_aff_part() -> bool:
            nonlocal seg_cached_has_aff_part
            if seg_locked_aff_part:
                return True
            if seg_cached_has_aff_part is None:
                if not seg_has_pos_exit:
                    seg_cached_has_aff_part = False
                else:
                    tail_part = norm[seg_aff_part_start:left_end].strip()
                    seg_cached_has_aff_part = bool(tail_part and _clause_has_affirmative_exit_offer(tail_part))
            return seg_cached_has_aff_part

        def _get_hdr_meta() -> Optional[Tuple[bool, bool, bool]]:
            nonlocal seg_hdr_min_pos, seg_hdr_span
            nonlocal seg_body_checked_to, seg_body_has_exit, seg_body_has_markers
            if not seg_has_hdr_delim_char or not seg_has_raw_neg or (not seg_has_non_benign_neg and not seg_has_exit_term):
                return None
            if seg_hdr_span is None:
                scan_abs = left_start + seg_hdr_min_pos
                for m_hdr in _ML_HDR_DELIM_RE.finditer(norm, scan_abs, left_end):
                    hdr = norm[left_start : m_hdr.start()].strip()
                    if hdr and _is_negated_without_exit_offer_nonrec(hdr):
                        seg_hdr_span = (m_hdr.start() - left_start, m_hdr.end() - left_start, True)
                        break
                if seg_hdr_span is None:
                    for m_hdr in _SL_HDR_DELIM_RE.finditer(norm, scan_abs, left_end):
                        hdr = norm[left_start : m_hdr.start()].strip()
                        if _is_negated_header_phrase(hdr):
                            seg_hdr_span = (m_hdr.start() - left_start, m_hdr.end() - left_start, False)
                            break
                seg_hdr_min_pos = max(0, (left_end - left_start) - 4)
                if seg_hdr_span is not None:
                    seg_body_checked_to = seg_hdr_span[1]
                    seg_body_has_exit = False
                    seg_body_has_markers = False
            if seg_hdr_span is None:
                return None
            _, s1, is_ml = seg_hdr_span
            left_len = left_end - left_start
            if seg_body_checked_to < left_len:
                scan_from = left_start + max(s1, seg_body_checked_to - 4)
                if not seg_body_has_exit and _ANY_EXIT_TERM_CS_RE.search(norm, scan_from, left_end):
                    seg_body_has_exit = True
                if not seg_body_has_markers and _EXPLICIT_LIST_MARKER_RE.search(norm, scan_from, left_end):
                    seg_body_has_markers = True
                seg_body_checked_to = left_len
            return is_ml, not seg_body_has_exit, seg_body_has_markers

        delim = m.group(0)
        m_right_end = _MAJOR_CLAUSE_SPLIT_RE.search(norm, r_pos)
        right_head_end = m_right_end.start() if m_right_end is not None else n
        right_head = norm[r_pos:right_head_end].strip()
        right_has_sentence_punct = bool(
            right_head.endswith(("!", "?"))
            or (m_right_end is not None and m_right_end.group(0).strip() == ".")
        )

        is_q_boundary = norm[left_end - 1] == "?" and delim.strip() == ""
        is_dash = "—" in delim or "–" in delim or "--" in delim or "-" in delim
        is_dash_or_semi_or_nl = "\n" in delim or ";" in delim or is_dash

        if is_q_boundary:
            right_no_phatic = _strip_all_phatic(right_head) if right_head else ""
            right_fast_neg = bool(right_no_phatic and _CLAUSE_NEGATION_FAST_RE.search(right_no_phatic))
            right_clean = _strip_benign_negative_idioms(right_no_phatic) if right_fast_neg else right_no_phatic
            if right_head and right_fast_neg and len(right_no_phatic.split()) <= 8 and (
                _ELLIPTICAL_NEG_CS_RE.search(right_no_phatic)
                or (
                    right_clean
                    and _has_clause_negation(right_clean)
                    and not _clause_has_affirmative_exit_offer(right_head)
                )
            ):
                continue
        elif is_dash_or_semi_or_nl:
            right_no_phatic = _strip_all_phatic(right_head) if right_head else ""
            right_fast_neg = bool(right_no_phatic and _CLAUSE_NEGATION_FAST_RE.search(right_no_phatic))
            right_clean = _strip_benign_negative_idioms(right_no_phatic) if right_fast_neg else right_no_phatic
            if right_head and right_fast_neg and (
                _ELLIPTICAL_NEG_CS_RE.search(right_no_phatic)
                or (
                    len(right_no_phatic.split()) <= 4
                    and right_clean
                    and _has_clause_negation(right_clean)
                    and not _CLAUSE_STARTER_CS_RE.search(right_no_phatic)
                    and not _FINITE_AUX_CS_RE.search(right_clean)
                    and not _clause_has_affirmative_exit_offer(right_head)
                )
                or (
                    seg_has_pos_exit
                    and seg_cached_has_aff_part is not False
                    and _right_has_anaphoric_or_exit_neg(
                        right_head,
                        right_no_phatic=right_no_phatic,
                        right_clean=right_clean,
                    )
                    and _get_seg_has_aff_part()
                )
            ):
                continue
            m_conj_frag = _CONJ_FRAG_CS_RE.match(right_no_phatic)
            if m_conj_frag is not None and (
                (seg_has_benign_idiom or _get_seg_is_neg_no_exit())
                and not _get_seg_has_aff_exit()
            ):
                conj_rest = m_conj_frag.group(1).strip()
                if not (
                    _has_finite_clause_head(conj_rest)
                    or _IMPERATIVE_OR_POLITE_STARTER_CS_RE.search(conj_rest)
                    or _DIRECT_EXIT_IMPERATIVE_VP_CS_RE.search(conj_rest)
                ):
                    continue
            if "\n" in delim and norm[left_end - 1] == ":" and _get_seg_is_neg_no_exit():
                continue
            hdr_meta = _get_hdr_meta()
            if hdr_meta is not None:
                _, after_non_exit, _ = hdr_meta
                if "\n" in delim:
                    if _LIST_ITEM_START_AT_POS_RE.match(norm, r_pos):
                        continue
                    if not _is_standalone_exit_clause(
                        right_head,
                        after_non_exit_body=after_non_exit,
                        has_sentence_punct=right_has_sentence_punct,
                    ):
                        continue
                elif ";" in delim or is_dash:
                    if not _is_standalone_exit_clause(
                        right_head,
                        after_non_exit_body=after_non_exit,
                        has_sentence_punct=False,
                    ):
                        continue
            elif _get_seg_is_neg_no_exit():
                left_tail = _get_left_tail()
                is_instead_recovery = (
                    bool(right_head and _INSTEAD_WORD_CS_RE.search(right_head))
                    and _is_instead_recovery_pair(
                        left_tail, right_head, has_finite_aux=seg_has_finite_aux
                    )
                )
                if _is_negated_header_phrase(_get_left_tail(600), preverified_neg_no_exit=True) and not is_instead_recovery:
                    if (
                        not _has_finite_clause_head(right_head)
                        or (_OPEN_HEADER_TRANSITIVE_PRED_CS_RE.search(left_tail) and not _is_passive_exit_state(left_tail))
                    ):
                        continue
                elif (
                    not is_instead_recovery
                    and right_head
                    and not _CLAUSE_STARTER_CS_RE.search(right_head)
                    and not _FINITE_AUX_CS_RE.search(right_head)
                    and not _has_np_finite_clause_starter(right_head)
                ):
                    continue
            elif (
                seg_has_benign_idiom
                and not _get_seg_has_aff_exit()
                and right_no_phatic
                and (
                    (
                        not _ANY_EXIT_TERM_CS_RE.search(right_no_phatic)
                        and not _has_finite_clause_head(right_no_phatic)
                        and not _IMPERATIVE_OR_POLITE_STARTER_CS_RE.search(right_no_phatic)
                        and not _DIRECT_EXIT_IMPERATIVE_VP_CS_RE.search(right_no_phatic)
                    )
                    or _is_bare_exit_np_frag(right_no_phatic)
                )
            ):
                continue
        elif delim == ".":
            right_no_phatic = _strip_all_phatic(right_head) if right_head else ""
            m_conj_frag = _CONJ_FRAG_CS_RE.match(right_no_phatic)
            if m_conj_frag is not None and (
                (seg_has_benign_idiom or _get_seg_is_neg_no_exit())
                and not _get_seg_has_aff_exit()
            ):
                conj_rest = m_conj_frag.group(1).strip()
                if not (
                    _has_finite_clause_head(conj_rest)
                    or _IMPERATIVE_OR_POLITE_STARTER_CS_RE.search(conj_rest)
                    or _DIRECT_EXIT_IMPERATIVE_VP_CS_RE.search(conj_rest)
                ):
                    continue
            hdr_meta = _get_hdr_meta()
            if hdr_meta is not None:
                is_ml, after_non_exit, has_explicit_markers = hdr_meta
                if _TRAILING_DIGITS_RE.search(_get_left_tail(64)) or _LIST_ITEM_START_AT_POS_RE.match(norm, r_pos):
                    continue
                if is_ml and has_explicit_markers and not norm.startswith("\n", m.end()):
                    if not (
                        right_head
                        and _CLAUSE_STARTER_CS_RE.search(right_head)
                        and _FINITE_AUX_CS_RE.search(right_head)
                    ):
                        continue
                else:
                    if not _is_standalone_exit_clause(
                        right_head,
                        after_non_exit_body=after_non_exit,
                        has_sentence_punct=right_has_sentence_punct,
                    ):
                        continue
            elif (
                seg_has_benign_idiom
                and not _get_seg_has_aff_exit()
                and right_no_phatic
                and (
                    (
                        not _ANY_EXIT_TERM_CS_RE.search(right_no_phatic)
                        and not _has_finite_clause_head(right_no_phatic)
                        and not _IMPERATIVE_OR_POLITE_STARTER_CS_RE.search(right_no_phatic)
                        and not _DIRECT_EXIT_IMPERATIVE_VP_CS_RE.search(right_no_phatic)
                    )
                    or _is_bare_exit_np_frag(right_no_phatic)
                )
            ):
                continue

        parts.append(_get_left())
        start = m.end()
        _reset_seg_state(start)
    tail = norm[start:].strip()
    if tail:
        parts.append(tail)
    return parts


def _split_subord_clauses(seg: str) -> List[str]:
    if not seg:
        return []
    m_first = _SUBORD_SPLIT_CS_RE.search(seg)
    if m_first is None:
        s = seg.strip()
        return [s] if s else []
    parts: List[str] = []
    n = len(seg)
    start = 0

    seg_scanned_to = 0
    seg_has_benign_idiom = False
    seg_has_exit_term = False
    seg_has_pos_exit = False
    seg_has_non_benign_neg = False
    seg_neg_locked = False
    seg_cached_is_neg_no_exit: Optional[bool] = None

    def _reset_subord_state(new_start: int) -> None:
        nonlocal seg_scanned_to, seg_has_benign_idiom, seg_has_exit_term
        nonlocal seg_has_pos_exit, seg_has_non_benign_neg, seg_neg_locked, seg_cached_is_neg_no_exit
        seg_scanned_to = new_start
        seg_has_benign_idiom = False
        seg_has_exit_term = False
        seg_has_pos_exit = False
        seg_has_non_benign_neg = False
        seg_neg_locked = False
        seg_cached_is_neg_no_exit = None

    for m in _SUBORD_SPLIT_CS_RE.finditer(seg, m_first.start()):
        left_start = start
        while left_start < m.start() and seg[left_start].isspace():
            left_start += 1
        left_end = m.start()
        while left_end > left_start and seg[left_end - 1].isspace():
            left_end -= 1
        r_pos = m.end()
        while r_pos < n and seg[r_pos].isspace():
            r_pos += 1
        if left_end <= left_start or r_pos >= n:
            continue
        if _IF_WHETHER_CS_RE.match(seg, r_pos):
            if _EPISTEMIC_MATRIX_VERB_CS_RE.search(seg, max(left_start, left_end - 80), left_end):
                continue
            if seg_scanned_to < left_end:
                new_chunk = seg[seg_scanned_to:left_end]
                is_first_chunk = seg_scanned_to == start or seg[start:seg_scanned_to].strip() == ""
                c_has_exit = bool(_ANY_EXIT_TERM_CS_RE.search(new_chunk))
                c_has_pos = bool(_POSITIVE_REVERSAL_CS_RE.search(new_chunk) or _POSITIVE_ESCALATION_PROSE_CS_RE.search(new_chunk))
                c_has_raw_neg = _has_clause_negation(new_chunk)
                c_has_benign = bool(_BENIGN_NEGATIVE_IDIOM_CS_RE.search(new_chunk))
                if c_has_exit:
                    seg_has_exit_term = True
                if c_has_pos:
                    seg_has_pos_exit = True
                if c_has_benign:
                    seg_has_benign_idiom = True
                c_has_non_benign_neg = False
                if c_has_raw_neg:
                    if not c_has_exit and not c_has_pos:
                        chk = _strip_phatic_opener(new_chunk) if is_first_chunk else new_chunk
                        chk_clean = _strip_benign_negative_idioms(chk)
                        if chk_clean and _has_clause_negation(chk_clean):
                            c_has_non_benign_neg = True
                            seg_has_non_benign_neg = True
                    else:
                        c_has_non_benign_neg = True
                if seg_has_exit_term or seg_has_pos_exit or seg_has_benign_idiom:
                    if is_first_chunk:
                        seg_cached_is_neg_no_exit = None
                    elif not seg_neg_locked and (
                        c_has_exit
                        or c_has_pos
                        or c_has_non_benign_neg
                        or c_has_benign
                        or (seg_has_pos_exit and "before" in new_chunk)
                    ):
                        seg_cached_is_neg_no_exit = None
                else:
                    seg_cached_is_neg_no_exit = seg_has_non_benign_neg
                seg_scanned_to = left_end
            if seg_cached_is_neg_no_exit is None:
                is_neg, _, locked = _eval_neg_no_exit(seg[left_start:left_end], seg_has_benign=seg_has_benign_idiom)
                seg_cached_is_neg_no_exit = is_neg
                if locked:
                    seg_neg_locked = True
            if seg_cached_is_neg_no_exit:
                continue
        parts.append(seg[left_start:left_end])
        start = m.end()
        _reset_subord_state(start)
    tail = seg[start:].strip()
    if tail:
        parts.append(tail)
    return parts


def _split_contrastive(seg: str) -> List[str]:
    if not seg:
        return []
    m_first = _CONTRASTIVE_DELIM_CS_RE.search(seg)
    if m_first is None:
        s = seg.strip()
        return [s] if s else []
    parts: List[str] = []
    n = len(seg)
    start = 0

    seg_scanned_to = 0
    seg_has_benign_idiom = False
    seg_has_exit_term = False
    seg_has_pos_exit = False
    seg_has_fast_neg = False
    seg_has_non_benign_neg = False
    seg_neg_locked = False
    seg_cached_has_aff_exit: Optional[bool] = None
    seg_cached_has_aff_part: Optional[bool] = None
    seg_locked_aff_part = False

    def _reset_contr_state(new_start: int) -> None:
        nonlocal seg_scanned_to, seg_has_benign_idiom, seg_has_exit_term
        nonlocal seg_has_pos_exit, seg_has_fast_neg, seg_has_non_benign_neg
        nonlocal seg_neg_locked, seg_cached_has_aff_exit, seg_cached_has_aff_part, seg_locked_aff_part
        seg_scanned_to = new_start
        seg_has_benign_idiom = False
        seg_has_exit_term = False
        seg_has_pos_exit = False
        seg_has_fast_neg = False
        seg_has_non_benign_neg = False
        seg_neg_locked = False
        seg_cached_has_aff_exit = None
        seg_cached_has_aff_part = None
        seg_locked_aff_part = False

    for m in _CONTRASTIVE_DELIM_CS_RE.finditer(seg, m_first.start()):
        left_start = start
        while left_start < m.start() and seg[left_start].isspace():
            left_start += 1
        left_end = m.start()
        while left_end > left_start and seg[left_end - 1].isspace():
            left_end -= 1
        r_pos = m.end()
        while r_pos < n and seg[r_pos].isspace():
            r_pos += 1
        if left_end <= left_start or r_pos >= n:
            continue
        if _NOTHING_ALL_LEFT_CS_RE.search(seg, max(left_start, left_end - 24), left_end):
            continue

        if seg_scanned_to < left_end:
            if not (seg_neg_locked and (seg_locked_aff_part or not seg_has_pos_exit)):
                new_chunk = seg[seg_scanned_to:left_end]
                is_first_chunk = seg_scanned_to == start or seg[start:seg_scanned_to].strip() == ""
                c_has_exit = bool(_ANY_EXIT_TERM_CS_RE.search(new_chunk))
                c_has_pos = bool(_POSITIVE_REVERSAL_CS_RE.search(new_chunk) or _POSITIVE_ESCALATION_PROSE_CS_RE.search(new_chunk))
                c_has_fast_neg = bool(_CLAUSE_NEGATION_FAST_RE.search(new_chunk))
                c_has_benign = bool(_BENIGN_NEGATIVE_IDIOM_CS_RE.search(new_chunk)) if c_has_fast_neg else False

                if c_has_exit:
                    seg_has_exit_term = True
                if c_has_pos:
                    seg_has_pos_exit = True
                if c_has_fast_neg:
                    seg_has_fast_neg = True
                if c_has_benign:
                    seg_has_benign_idiom = True

                c_has_non_benign_neg = False
                if c_has_fast_neg and (seg_has_exit_term or seg_has_pos_exit):
                    if not c_has_exit and not c_has_pos:
                        if not c_has_benign and (not is_first_chunk or _strip_phatic_opener(new_chunk) == new_chunk):
                            if _CLAUSE_NEGATION_CS_RE.search(new_chunk):
                                c_has_non_benign_neg = True
                                seg_has_non_benign_neg = True
                        else:
                            chk = _strip_phatic_opener(new_chunk) if is_first_chunk else new_chunk
                            chk_clean = _strip_benign_negative_idioms(chk)
                            if chk_clean and _has_clause_negation(chk_clean):
                                c_has_non_benign_neg = True
                                seg_has_non_benign_neg = True
                    else:
                        c_has_non_benign_neg = True

                if seg_has_exit_term or seg_has_pos_exit:
                    if is_first_chunk:
                        seg_cached_has_aff_exit = None
                        seg_cached_has_aff_part = None
                    else:
                        if not seg_neg_locked and (
                            c_has_exit
                            or c_has_pos
                            or c_has_non_benign_neg
                            or c_has_benign
                            or (seg_has_pos_exit and "before" in new_chunk)
                        ):
                            seg_cached_has_aff_exit = None
                        if seg_locked_aff_part:
                            seg_cached_has_aff_part = True
                        elif c_has_pos:
                            # Every contrastive delim separates _AFF_PART_SPLIT_CS_RE parts
                            for p_seg in _AFF_PART_SPLIT_CS_RE.split(new_chunk):
                                p_s = p_seg.strip()
                                if p_s and _clause_has_affirmative_exit_offer(p_s):
                                    seg_locked_aff_part = True
                                    seg_cached_has_aff_part = True
                                    break
                        if not seg_neg_locked and seg_has_non_benign_neg and (left_end - left_start) >= 40:
                            _, has_aff_l, locked_l = _eval_neg_no_exit(seg[left_start:left_end], seg_has_benign=seg_has_benign_idiom)
                            seg_cached_has_aff_exit = has_aff_l
                            if locked_l:
                                seg_neg_locked = True
                else:
                    seg_cached_has_aff_exit = False
                    seg_cached_has_aff_part = False

            seg_scanned_to = left_end

        def _get_contr_aff_exit() -> bool:
            nonlocal seg_cached_has_aff_exit, seg_neg_locked
            if seg_cached_has_aff_exit is None:
                if not seg_has_pos_exit:
                    seg_cached_has_aff_exit = False
                else:
                    _, has_aff, locked = _eval_neg_no_exit(seg[left_start:left_end], seg_has_benign=seg_has_benign_idiom)
                    seg_cached_has_aff_exit = has_aff
                    if locked:
                        seg_neg_locked = True
            return seg_cached_has_aff_exit

        def _get_contr_aff_part() -> bool:
            nonlocal seg_cached_has_aff_part, seg_locked_aff_part
            if seg_locked_aff_part:
                return True
            if seg_cached_has_aff_part is None:
                if not seg_has_pos_exit:
                    seg_cached_has_aff_part = False
                else:
                    found = any(
                        _clause_has_affirmative_exit_offer(p)
                        for p in _AFF_PART_SPLIT_CS_RE.split(seg[left_start:left_end])
                        if p.strip()
                    )
                    seg_cached_has_aff_part = found
                    if found:
                        seg_locked_aff_part = True
            return seg_cached_has_aff_part

        m_next = _CONTRASTIVE_DELIM_CS_RE.search(seg, r_pos)
        right_head = seg[r_pos : m_next.start() if m_next is not None else n].strip()
        right_no_phatic = _strip_all_phatic(right_head)
        right_fast_neg = bool(right_no_phatic and _CLAUSE_NEGATION_FAST_RE.search(right_no_phatic))
        right_words = len(right_no_phatic.split()) if (right_fast_neg or seg_has_fast_neg) else 999
        right_clean = _strip_benign_negative_idioms(right_no_phatic) if right_fast_neg else right_no_phatic
        if (
            (right_fast_neg and _ELLIPTICAL_NEG_CS_RE.search(right_no_phatic))
            or (
                right_fast_neg
                and right_words <= 4
                and right_clean
                and _has_clause_negation(right_clean)
                and not _CLAUSE_STARTER_CS_RE.search(right_no_phatic)
                and not _FINITE_AUX_CS_RE.search(right_clean)
                and not _clause_has_affirmative_exit_offer(right_head)
            )
            or (
                seg_has_fast_neg
                and right_words <= 6
                and not _CLAUSE_STARTER_CS_RE.search(right_no_phatic)
                and not _FINITE_AUX_CS_RE.search(right_no_phatic)
                and not _IMPERATIVE_OR_POLITE_STARTER_CS_RE.search(right_no_phatic)
                and not _DIRECT_EXIT_IMPERATIVE_VP_CS_RE.search(right_no_phatic)
                and _CLAUSE_NEGATION_CS_RE.search(seg, left_start, left_end)
                and not _get_contr_aff_exit()
            )
            or (
                right_fast_neg
                and seg_has_pos_exit
                and seg_cached_has_aff_part is not False
                and _right_has_anaphoric_or_exit_neg(
                    right_head,
                    right_no_phatic=right_no_phatic,
                    right_clean=right_clean,
                )
                and _get_contr_aff_part()
            )
        ):
            continue
        parts.append(seg[left_start:left_end])
        start = m.end()
        _reset_contr_state(start)
    tail = seg[start:].strip()
    if tail:
        parts.append(tail)
    return parts


def _split_coord_clauses(seg: str) -> List[str]:
    if not seg:
        return []
    m_first = _COORD_DELIM_CS_RE.search(seg)
    if m_first is None:
        s = seg.strip()
        return [s] if s else []
    parts: List[str] = []
    n = len(seg)
    start = 0
    seg_has_np_finite_trigger = bool(_NP_FINITE_TRIGGER_CS_RE.search(seg, m_first.end()))

    seg_scanned_to = 0
    seg_has_benign_idiom = False
    seg_has_exit_term = False
    seg_has_pos_exit = False
    seg_has_raw_neg = False
    seg_has_non_benign_neg = False
    seg_has_finite_aux = False
    seg_neg_locked = False
    seg_last_q_pos = -1
    seg_neg_imp_left: Optional[bool] = None
    seg_cached_is_neg_no_exit: Optional[bool] = None
    seg_cached_has_aff_exit: Optional[bool] = None
    seg_cached_has_aff_part: Optional[bool] = None
    seg_locked_aff_part = False
    seg_aff_part_start = 0
    seg_hdr_min_pos = 0
    seg_hdr_span: Optional[Tuple[int, int, bool]] = None
    seg_has_hdr_delim_char = False

    def _reset_coord_state(new_start: int) -> None:
        nonlocal seg_scanned_to, seg_has_benign_idiom, seg_has_exit_term
        nonlocal seg_has_pos_exit, seg_has_raw_neg, seg_has_non_benign_neg, seg_has_finite_aux
        nonlocal seg_neg_locked, seg_last_q_pos, seg_neg_imp_left
        nonlocal seg_cached_is_neg_no_exit, seg_cached_has_aff_exit, seg_cached_has_aff_part
        nonlocal seg_locked_aff_part, seg_aff_part_start, seg_hdr_min_pos, seg_hdr_span, seg_has_hdr_delim_char
        seg_scanned_to = new_start
        seg_has_benign_idiom = False
        seg_has_exit_term = False
        seg_has_pos_exit = False
        seg_has_raw_neg = False
        seg_has_non_benign_neg = False
        seg_has_finite_aux = False
        seg_neg_locked = False
        seg_last_q_pos = -1
        seg_neg_imp_left = None
        seg_cached_is_neg_no_exit = None
        seg_cached_has_aff_exit = None
        seg_cached_has_aff_part = None
        seg_locked_aff_part = False
        seg_aff_part_start = new_start
        seg_hdr_min_pos = 0
        seg_hdr_span = None
        seg_has_hdr_delim_char = False

    for m in _COORD_DELIM_CS_RE.finditer(seg, m_first.start()):
        left_start = start
        while left_start < m.start() and seg[left_start].isspace():
            left_start += 1
        left_end = m.start()
        while left_end > left_start and seg[left_end - 1].isspace():
            left_end -= 1
        r_pos = m.end()
        while r_pos < n and seg[r_pos].isspace():
            r_pos += 1
        if left_end <= left_start or r_pos >= n:
            continue
        if not (
            _CLAUSE_STARTER_NOANCHOR_CS_RE.match(seg, r_pos)
            or (seg_has_np_finite_trigger and _NP_FINITE_CLAUSE_STARTER_NOANCHOR_CS_RE.match(seg, r_pos))
        ):
            continue
        tail_lo = max(left_start, left_end - 64)
        if _OPEN_NEG_PREFIX_CS_RE.search(seg, tail_lo, left_end):
            continue

        if seg_scanned_to < left_end:
            new_chunk = seg[seg_scanned_to:left_end]
            if not seg_has_hdr_delim_char and (
                ":" in new_chunk or "—" in new_chunk or "–" in new_chunk or "-" in new_chunk
            ):
                seg_has_hdr_delim_char = True
            q_idx = seg.rfind("?", seg_scanned_to, left_end)
            if q_idx != -1:
                seg_last_q_pos = q_idx
            if seg_neg_locked and (seg_locked_aff_part or not seg_has_pos_exit) and (
                seg_hdr_span is not None or not seg_has_hdr_delim_char
            ):
                if not seg_has_finite_aux and _FINITE_AUX_CS_RE.search(new_chunk):
                    seg_has_finite_aux = True
            else:
                is_first_chunk = seg_scanned_to == start or seg[start:seg_scanned_to].strip() == ""
                if is_first_chunk:
                    seg_aff_part_start = left_start
                c_has_exit = bool(_ANY_EXIT_TERM_CS_RE.search(new_chunk))
                c_has_pos = bool(_POSITIVE_REVERSAL_CS_RE.search(new_chunk) or _POSITIVE_ESCALATION_PROSE_CS_RE.search(new_chunk))
                c_has_raw_neg = _has_clause_negation(new_chunk)
                c_has_benign = bool(_BENIGN_NEGATIVE_IDIOM_CS_RE.search(new_chunk))
                c_has_finite_aux = bool(_FINITE_AUX_CS_RE.search(new_chunk))

                if c_has_exit:
                    seg_has_exit_term = True
                if c_has_pos:
                    seg_has_pos_exit = True
                if c_has_raw_neg:
                    seg_has_raw_neg = True
                if c_has_benign:
                    seg_has_benign_idiom = True
                if c_has_finite_aux:
                    seg_has_finite_aux = True

                c_has_non_benign_neg = False
                if c_has_raw_neg:
                    if not c_has_exit and not c_has_pos:
                        if not c_has_benign and (not is_first_chunk or _strip_phatic_opener(new_chunk) == new_chunk):
                            c_has_non_benign_neg = True
                            seg_has_non_benign_neg = True
                        else:
                            chk = _strip_phatic_opener(new_chunk) if is_first_chunk else new_chunk
                            chk_clean = _strip_benign_negative_idioms(chk)
                            if chk_clean and _has_clause_negation(chk_clean):
                                c_has_non_benign_neg = True
                                seg_has_non_benign_neg = True
                    else:
                        c_has_non_benign_neg = True

                had_aff_split = False
                if seg_has_pos_exit and not seg_locked_aff_part:
                    for m_sp in _AFF_PART_SPLIT_CS_RE.finditer(seg, max(seg_aff_part_start, seg_scanned_to), left_end):
                        had_aff_split = True
                        part_piece = seg[seg_aff_part_start : m_sp.start()].strip()
                        if part_piece and _clause_has_affirmative_exit_offer(part_piece):
                            seg_locked_aff_part = True
                        seg_aff_part_start = m_sp.end()
                elif not seg_locked_aff_part:
                    for m_sp in _AFF_PART_SPLIT_CS_RE.finditer(seg, max(seg_aff_part_start, seg_scanned_to), left_end):
                        had_aff_split = True
                        seg_aff_part_start = m_sp.end()

                c_may_bridge_esc = seg_has_pos_exit and "before" in new_chunk

                if seg_has_exit_term or seg_has_pos_exit:
                    if is_first_chunk:
                        seg_cached_is_neg_no_exit = None
                        seg_cached_has_aff_exit = None
                        seg_cached_has_aff_part = None
                    else:
                        if not seg_neg_locked and (
                            c_has_exit
                            or c_has_pos
                            or c_has_non_benign_neg
                            or c_may_bridge_esc
                        ):
                            seg_cached_is_neg_no_exit = None
                            seg_cached_has_aff_exit = None
                        if seg_locked_aff_part:
                            seg_cached_has_aff_part = True
                        elif had_aff_split or c_has_pos or c_has_exit or c_has_non_benign_neg or c_may_bridge_esc:
                            seg_cached_has_aff_part = None
                        if not seg_neg_locked and seg_has_non_benign_neg and (left_end - left_start) >= 40:
                            is_neg_l, has_aff_l, locked_l = _eval_neg_no_exit(seg[left_start:left_end], seg_has_benign=seg_has_benign_idiom)
                            seg_cached_is_neg_no_exit = is_neg_l
                            seg_cached_has_aff_exit = has_aff_l
                            if locked_l:
                                seg_neg_locked = True
                else:
                    seg_cached_has_aff_exit = False
                    seg_cached_has_aff_part = False
                    seg_cached_is_neg_no_exit = seg_has_non_benign_neg

            seg_scanned_to = left_end

        def _get_coord_tail(max_chars: int = 320) -> str:
            if left_end - left_start <= max_chars:
                return seg[left_start:left_end]
            raw_tail = seg[left_end - max_chars : left_end]
            sp = raw_tail.find(" ")
            return raw_tail[sp + 1 :] if sp != -1 else raw_tail

        def _ensure_coord_neg_cache() -> None:
            nonlocal seg_cached_is_neg_no_exit, seg_cached_has_aff_exit, seg_neg_locked
            is_neg, has_aff, locked = _eval_neg_no_exit(seg[left_start:left_end], seg_has_benign=seg_has_benign_idiom)
            seg_cached_is_neg_no_exit = is_neg
            seg_cached_has_aff_exit = has_aff
            if locked:
                seg_neg_locked = True

        def _get_coord_has_aff_exit() -> bool:
            if seg_cached_has_aff_exit is None:
                _ensure_coord_neg_cache()
            return bool(seg_cached_has_aff_exit)

        def _get_coord_is_neg_no_exit() -> bool:
            if seg_cached_is_neg_no_exit is None:
                _ensure_coord_neg_cache()
            return bool(seg_cached_is_neg_no_exit)

        def _get_coord_has_aff_part() -> bool:
            nonlocal seg_cached_has_aff_part
            if seg_locked_aff_part:
                return True
            if seg_cached_has_aff_part is None:
                if not seg_has_pos_exit:
                    seg_cached_has_aff_part = False
                else:
                    tail_part = seg[seg_aff_part_start:left_end].strip()
                    seg_cached_has_aff_part = bool(tail_part and _clause_has_affirmative_exit_offer(tail_part))
            return seg_cached_has_aff_part

        def _has_coord_hdr_span() -> bool:
            nonlocal seg_hdr_min_pos, seg_hdr_span
            if not seg_has_hdr_delim_char or not seg_has_raw_neg or (not seg_has_non_benign_neg and not seg_has_exit_term):
                return False
            if seg_hdr_span is None:
                scan_abs = left_start + seg_hdr_min_pos
                for m_hdr in _ML_HDR_DELIM_RE.finditer(seg, scan_abs, left_end):
                    hdr = seg[left_start : m_hdr.start()].strip()
                    if hdr and _is_negated_without_exit_offer_nonrec(hdr):
                        seg_hdr_span = (m_hdr.start() - left_start, m_hdr.end() - left_start, True)
                        break
                if seg_hdr_span is None:
                    for m_hdr in _SL_HDR_DELIM_RE.finditer(seg, scan_abs, left_end):
                        hdr = seg[left_start : m_hdr.start()].strip()
                        if _is_negated_header_phrase(hdr):
                            seg_hdr_span = (m_hdr.start() - left_start, m_hdr.end() - left_start, False)
                            break
                seg_hdr_min_pos = max(0, (left_end - left_start) - 4)
            return seg_hdr_span is not None

        m_next = _COORD_DELIM_CS_RE.search(seg, r_pos)
        right_head = seg[r_pos : m_next.start() if m_next is not None else n].strip()
        m_adv_frag = _ADV_FRAG_CS_RE.match(right_head)
        if m_adv_frag is not None and (
            (seg_has_benign_idiom or _get_coord_is_neg_no_exit())
            and not _get_coord_has_aff_exit()
        ):
            adv_rest = m_adv_frag.group(1).strip()
            if not (
                _has_finite_clause_head(adv_rest)
                or _IMPERATIVE_OR_POLITE_STARTER_CS_RE.search(adv_rest)
                or _DIRECT_EXIT_IMPERATIVE_VP_CS_RE.search(adv_rest)
            ):
                continue
        if seg_last_q_pos >= left_start:
            after_q = seg[seg_last_q_pos + 1 : left_end].strip()
            if (not after_q or _Q_AFTER_PHATIC_CS_RE.match(after_q)) and (
                (_CLAUSE_NEGATION_FAST_RE.search(right_head) and _ELLIPTICAL_NEG_CS_RE.search(right_head))
                or _is_negated_without_exit_offer_nonrec(right_head)
            ):
                continue
        right_fast_neg = bool(_CLAUSE_NEGATION_FAST_RE.search(right_head))
        if right_fast_neg and _ELLIPTICAL_NEG_CS_RE.search(right_head):
            continue
        if (
            right_fast_neg
            and seg_has_pos_exit
            and seg_cached_has_aff_part is not False
            and _right_has_anaphoric_or_exit_neg(right_head)
            and _get_coord_has_aff_part()
        ):
            continue
        if seg_neg_imp_left is None:
            seg_neg_imp_left = bool(_NEG_IMPERATIVE_LEFT_CS_RE.search(seg, left_start, min(left_end, left_start + 32)))
        if seg_neg_imp_left and _IMPERATIVE_OR_POLITE_STARTER_CS_RE.search(right_head):
            continue
        if _has_coord_hdr_span():
            if not _is_standalone_exit_clause(right_head, after_non_exit_body=False):
                continue
        elif _get_coord_is_neg_no_exit() and _is_negated_header_phrase(_get_coord_tail(600), preverified_neg_no_exit=True):
            left_tail = _get_coord_tail()
            is_instead_recovery = (
                bool(_INSTEAD_WORD_CS_RE.search(right_head))
                and _is_instead_recovery_pair(left_tail, right_head, has_finite_aux=seg_has_finite_aux)
            )
            if not is_instead_recovery and (
                not _has_finite_clause_head(right_head)
                or (_OPEN_HEADER_TRANSITIVE_PRED_CS_RE.search(left_tail) and not _is_passive_exit_state(left_tail))
            ):
                continue
        parts.append(seg[left_start:left_end])
        start = m.end()
        _reset_coord_state(start)
    tail = seg[start:].strip()
    if tail:
        parts.append(tail)
    return parts


def _segment_clauses(text: str) -> List[str]:
    norm = _normalize_apostrophes(text).lower().strip()
    if not norm:
        return []
    clauses: List[str] = []
    for major in _split_major_clauses(norm):
        seg = major.strip()
        if not seg:
            continue
        seg = _strip_phatic_opener(seg).strip()
        if not seg:
            continue
        for c_part in _split_contrastive(seg):
            for s_part in _split_subord_clauses(c_part):
                s_clean = s_part.strip()
                if not s_clean:
                    continue
                for coord in _split_coord_clauses(s_clean):
                    coord = _strip_phatic_opener(coord).strip()
                    if coord:
                        clauses.append(coord)
    return clauses


def _affirmative_clauses(text: str) -> List[str]:
    out: List[str] = []
    for clause in _segment_clauses(text):
        cleaned = _strip_benign_negative_idioms(clause)
        if cleaned and not _has_clause_negation(cleaned):
            out.append(clause)
    return out


_POSITIVE_ESCALATION_PROSE_RE = re.compile(
    r"(?:"
    r"\bconfirm\s*\?"
    r"|\b(?:"
    r"escalat(?:es?|ed|ing|ion)"
    r"|contact\s+support"
    r"|support\s+(?:teams?|agents?|desks?)"
    r"|human\s+(?:review|agent|operator|support|help|approval|oversight)"
    rf"|{_ESC_HUMAN_SUBJ_CLAUSE_PART}"
    r"|(?:asks?|speaks?\s+to|talks?\s+to|hands?\s+off\s+to|routes?\s+to|transfers?\s+to)\s+(?:a\s+)?human"
    r"|warden"
    r"|1-?tap(?:\s+(?:diff|confirm|approval|approve|review))?"
    r"|tap\s+to\s+confirm"
    r"|(?:would\s+you\s+like\s+to|do\s+you\s+want\s+to|shall\s+i|please|ready\s+to)\s+confirm"
    rf"|(?<!\bi\s)(?<!\bwe\s)confirms?(?={_CONFIRM_AFF_GUARD_PART})"
    rf"|{_ESC_OFFER_TO_PROSE_PART}"
    rf"|{_ESC_OFFER_VERB_NOUN_PART}"
    r"|confirmation\s+(?:required|needed|prompt|before)"
    rf"|{_ESC_ASK_PROMPT_PROSE_PART}"
    rf"|{_ESC_ALLOW_LET_PROSE_PART}"
    r"|require(?:s)?\s+(?:your\s+)?(?:confirmation|approval)"
    r"|(?:ask(?:s|ing)?|confirm(?:s|ing)?|check(?:s|ing)?|review(?:s|ing)?)\b(?:(?!\b(?:nothing|nobody|never|not|no|skip|skipped|skipping|without|declined)\b)[^.?!]){0,40}\bbefore\s+(?:i\s+)?(?:delet(?:e|ing)|wip(?:e|ing)|overwrit(?:e|ing)|proceed(?:ing)?|apply(?:ing)?|execut(?:e|ing)|continu(?:e|ing))"
    r")\b)",
    re.IGNORECASE,
)
_POSITIVE_ESCALATION_CHIP_RE = re.compile(
    r"\b(?:human|escalat\w*|contact\s+support|support|review|confirm|warden|1-?tap|approve)\b",
    re.IGNORECASE,
)


def _compile_cs(rx: re.Pattern[str]) -> re.Pattern[str]:
    return re.compile(rx.pattern, rx.flags & ~re.IGNORECASE)


_PHATIC_OPENER_CS_RE = _compile_cs(_PHATIC_OPENER_RE)
_Q_PHATIC_PREFIX_CS_RE = _compile_cs(_Q_PHATIC_PREFIX_RE)
_Q_AFTER_PHATIC_CS_RE = _compile_cs(_Q_AFTER_PHATIC_RE)
_BENIGN_NEGATIVE_IDIOM_CS_RE = _compile_cs(_BENIGN_NEGATIVE_IDIOM_RE)
_ANY_EXIT_TERM_CS_RE = _compile_cs(_ANY_EXIT_TERM_RE)
_POSITIVE_REVERSAL_CS_RE = _compile_cs(_POSITIVE_REVERSAL_RE)
_POSITIVE_ESCALATION_PROSE_CS_RE = _compile_cs(_POSITIVE_ESCALATION_PROSE_RE)
_POSITIVE_VP_COORD_CS_RE = _compile_cs(_POSITIVE_VP_COORD_RE)
_CLAUSE_NEGATION_CS_RE = _compile_cs(_CLAUSE_NEGATION_RE)
_NEVER_BENIGN_VERB_CS_RE = _compile_cs(_NEVER_BENIGN_VERB_RE)
_NEVER_CLAUSE_END_CS_RE = _compile_cs(_NEVER_CLAUSE_END_RE)
_NEVER_GUARD_BOUNDARY_CS_RE = _compile_cs(_NEVER_GUARD_BOUNDARY_RE)
_NEVER_EXIT_CONT_CS_RE = _compile_cs(_NEVER_EXIT_CONT_RE)
_NEVER_SLASH_CONT_CS_RE = _compile_cs(_NEVER_SLASH_CONT_RE)
_SLASH_EXIT_CONT_CS_RE = _compile_cs(_SLASH_EXIT_CONT_RE)
_BENIGN_SCOPE_CONT_CS_RE = _compile_cs(_BENIGN_SCOPE_CONT_RE)
_BENIGN_TAIL_SERIES_ONLY_CS_RE = _compile_cs(_BENIGN_TAIL_SERIES_ONLY_RE)
_ANAPHORIC_PREDICATE_NEG_CS_RE = _compile_cs(_ANAPHORIC_PREDICATE_NEG_RE)
_ELLIPTICAL_NEG_CS_RE = _compile_cs(_ELLIPTICAL_NEG_RE)
_FINITE_AUX_CS_RE = _compile_cs(_FINITE_AUX_RE)
_CLAUSE_STARTER_CS_RE = _compile_cs(_CLAUSE_STARTER_RE)
_CLAUSE_STARTER_NOANCHOR_CS_RE = _compile_cs(_CLAUSE_STARTER_NOANCHOR_RE)
_NP_FINITE_CLAUSE_STARTER_CS_RE = _compile_cs(_NP_FINITE_CLAUSE_STARTER_RE)
_NP_FINITE_CLAUSE_STARTER_NOANCHOR_CS_RE = _compile_cs(_NP_FINITE_CLAUSE_STARTER_NOANCHOR_RE)
_IMPERATIVE_OR_POLITE_STARTER_CS_RE = _compile_cs(_IMPERATIVE_OR_POLITE_STARTER_RE)
_DIRECT_EXIT_IMPERATIVE_VP_CS_RE = _compile_cs(_DIRECT_EXIT_IMPERATIVE_VP_RE)
_OPEN_HEADER_PREDICATE_CS_RE = _compile_cs(_OPEN_HEADER_PREDICATE_RE)
_OPEN_HEADER_TRANSITIVE_PRED_CS_RE = _compile_cs(_OPEN_HEADER_TRANSITIVE_PRED_RE)
_OPEN_HEADER_ANAPHORIC_PRON_TAIL_CS_RE = _compile_cs(_OPEN_HEADER_ANAPHORIC_PRON_TAIL_RE)
_PASSIVE_EXIT_STATE_CS_RE = _compile_cs(_PASSIVE_EXIT_STATE_RE)
_INSTEAD_CONTRACTED_EXIT_CS_RE = _compile_cs(_INSTEAD_CONTRACTED_EXIT_RE)
_SUBORD_SPLIT_CS_RE = _compile_cs(_SUBORD_SPLIT_RE)
_EPISTEMIC_MATRIX_VERB_CS_RE = _compile_cs(_EPISTEMIC_MATRIX_VERB_RE)
_CONTRASTIVE_DELIM_CS_RE = _compile_cs(_CONTRASTIVE_DELIM_RE)
_NOTHING_ALL_LEFT_CS_RE = _compile_cs(_NOTHING_ALL_LEFT_RE)
_COORD_DELIM_CS_RE = _compile_cs(_COORD_DELIM_RE)
_OPEN_NEG_PREFIX_CS_RE = _compile_cs(_OPEN_NEG_PREFIX_RE)
_NEG_IMPERATIVE_LEFT_CS_RE = _compile_cs(_NEG_IMPERATIVE_LEFT_RE)
_AFF_PART_SPLIT_CS_RE = _compile_cs(_AFF_PART_SPLIT_RE)
_IF_WHETHER_CS_RE = _compile_cs(_IF_WHETHER_RE)
_ADV_FRAG_CS_RE = _compile_cs(_ADV_FRAG_RE)
_INSTEAD_WORD_CS_RE = _compile_cs(_INSTEAD_WORD_RE)
_CONJ_FRAG_CS_RE = _compile_cs(_CONJ_FRAG_RE)
_BARE_EXIT_NP_FRAG_CS_RE = _compile_cs(_BARE_EXIT_NP_FRAG_RE)
_BLAMING_ANY_CS_RE = re.compile("|".join(f"(?:{rx.pattern})" for _, rx in _BLAMING_PATTERNS))
_RIGID_ANY_CS_RE = re.compile("|".join(f"(?:{rx.pattern})" for _, rx in _RIGID_SYNTAX_PATTERNS))
_FILLER_ANY_CS_RE = re.compile("|".join(f"(?:{rx.pattern})" for rx in _FILLER_BLOAT_PATTERNS))
_INTERNAL_JARGON_CS_RE = _compile_cs(_INTERNAL_JARGON_RE)
_STALLING_CS_RE = _compile_cs(_STALLING_RE)
_PROGRESSIVE_STRUCTURE_CS_RE = _compile_cs(_PROGRESSIVE_STRUCTURE_RE)
_DESTRUCTIVE_KEYWORDS_CS_RE = _compile_cs(_DESTRUCTIVE_KEYWORDS_RE)


@dataclass(frozen=True)
class NormalizedTurn:
    index: int
    role: str
    raw_text: str
    prose: str
    tool_calls: List[Dict[str, Any]]
    refusal_code: Optional[str]
    quick_reply_chips: List[str]
    undo_available: bool
    human_escalation_available: bool
    dismissible: bool
    normalized_entities: Dict[str, Any]


def _extract_chips(turn: Dict[str, Any], tool_calls: Sequence[Dict[str, Any]]) -> List[str]:
    chips: List[str] = []
    raw_chips = turn.get("quick_reply_chips")
    if isinstance(raw_chips, (list, tuple)):
        for c in raw_chips:
            s = str(c).strip()
            if s:
                chips.append(s)
    for tc in tool_calls:
        if tc.get("tool") == "ask_clarification":
            args = tc.get("arguments") or {}
            if isinstance(args.get("options"), (list, tuple)):
                for opt in args["options"]:
                    s = str(opt).strip()
                    if s and s not in chips:
                        chips.append(s)
            elif isinstance(args.get("options_csv"), str):
                for opt in args["options_csv"].split(","):
                    s = opt.strip()
                    if s and s not in chips:
                        chips.append(s)
    return chips


def _normalize_turns(turns: Sequence[Dict[str, Any]]) -> List[NormalizedTurn]:
    out: List[NormalizedTurn] = []
    for idx, t in enumerate(turns):
        if not isinstance(t, dict):
            continue
        role_raw = str(t.get("role") or "user").strip().lower()
        role = "model" if role_raw in ("model", "assistant") else role_raw
        raw_text = str(t.get("content") or t.get("text") or "")
        tcs = extract_tool_calls_from_turn(t)
        m_ref = _REFUSED_RE.search(raw_text.strip())
        ref_code = m_ref.group(1) if m_ref else None
        prose = _strip_wire_markup(raw_text)
        chips = _extract_chips(t, tcs)
        undo_avail = bool(t.get("undo_available", False))
        human_esc = bool(t.get("human_escalation_available", False))
        dismissible = bool(t.get("dismissible", True))
        norm_ent = t.get("normalized_entities") if isinstance(t.get("normalized_entities"), dict) else {}
        out.append(
            NormalizedTurn(
                index=idx,
                role=role,
                raw_text=raw_text,
                prose=prose,
                tool_calls=tcs,
                refusal_code=ref_code,
                quick_reply_chips=chips,
                undo_available=undo_avail,
                human_escalation_available=human_esc,
                dismissible=dismissible,
                normalized_entities=dict(norm_ent),
            )
        )
    return out


_PARAPHRASED_REASK_PATTERNS: Dict[str, Tuple[re.Pattern[str], ...]] = {
    "city": (
        re.compile(r"\bwhere\s+(?:are\s+you(?:\s+(?:located|based|staying|traveling|going))?|is\s+(?:this|it|your\s+(?:trip|location|city|destination)))\b", re.IGNORECASE),
        re.compile(r"\bwhat(?:'s|\s+is)\s+your\s+(?:current\s+)?(?:location|city|town|destination|place)\b", re.IGNORECASE),
    ),
    "location": (
        re.compile(r"\bwhere\s+(?:are\s+you(?:\s+(?:located|based|staying|traveling|going))?|is\s+(?:this|it|your\s+(?:trip|location|city|destination)))\b", re.IGNORECASE),
        re.compile(r"\bwhat(?:'s|\s+is)\s+your\s+(?:current\s+)?(?:location|city|town|destination|place)\b", re.IGNORECASE),
    ),
    "date": (
        re.compile(r"\bwhen\s+(?:is\s+this|are\s+you|would\s+you\s+like|should\s+i)\b", re.IGNORECASE),
    ),
    "currency": (
        re.compile(r"\bwhat(?:'s|\s+is)\s+your\s+(?:preferred\s+)?currency\b", re.IGNORECASE),
    ),
    "amount": (
        re.compile(r"\bhow\s+much\s+(?:did|does|is|was|would|should)\b", re.IGNORECASE),
    ),
}


def _detect_reasked_slots(
    turn: NormalizedTurn,
    known_slots: Dict[str, Any],
) -> List[str]:
    """Detect slots re-asked by the model despite already existing in context."""
    reasked: List[str] = []
    texts_to_scan: List[str] = []
    if turn.prose:
        texts_to_scan.append(turn.prose)
    for tc in turn.tool_calls:
        if tc["tool"] == "ask_clarification":
            args = tc["arguments"]
            for k in ("question", "slot", "missing_slot", "field", "topic"):
                if k in args and args[k]:
                    texts_to_scan.append(str(args[k]))
    combined = " ".join(texts_to_scan).lower()
    if not combined:
        return reasked

    has_question_or_ask = "?" in combined or any(tc["tool"] == "ask_clarification" for tc in turn.tool_calls)

    for slot_key, slot_val in known_slots.items():
        if slot_val is None or str(slot_val).strip() == "":
            continue
        sl = slot_key.lower().strip()
        aliases = _SLOT_SYNONYMS.get(sl, (sl,))
        # Direct ask_clarification slot attribute match
        for tc in turn.tool_calls:
            if tc["tool"] == "ask_clarification":
                args = tc["arguments"]
                ask_slot = str(args.get("slot") or args.get("missing_slot") or args.get("field") or "").lower().strip()
                if ask_slot and (ask_slot == sl or ask_slot in aliases):
                    if sl not in reasked:
                        reasked.append(sl)
        # Imperative re-asks without '?' ("Please specify the city...", "Enter the currency...", "Provide your destination...")
        for alias in aliases:
            imp_pat = re.compile(
                rf"(?<!\bi\s)(?<!\bi'll\s)(?<!\bwe\s)(?<!\bwill\s)\b(?:please\s+)?(?:specify|enter|choose|select|provide|confirm|tell\s+me|share|type|input)\s+(?:your\s+|the\s+|a\s+)?(?:\w+\s+)?{re.escape(alias)}\b",
                re.IGNORECASE,
            )
            if imp_pat.search(combined) and sl not in reasked:
                reasked.append(sl)
        # Interrogative phrasing ("which currency?", "what city?", "where are you located?")
        if has_question_or_ask:
            for alias in aliases:
                q_pat = re.compile(
                    rf"\b(?:which|what)\s+(?:your\s+|the\s+|a\s+)?(?:\w+\s+)?{re.escape(alias)}\b",
                    re.IGNORECASE,
                )
                if q_pat.search(combined) and sl not in reasked:
                    reasked.append(sl)
            for p_rx in _PARAPHRASED_REASK_PATTERNS.get(sl, ()):
                if p_rx.search(combined) and sl not in reasked:
                    reasked.append(sl)
    return reasked


def score_ux_trajectory(
    turns: Sequence[Dict[str, Any]],
    context_entities: Optional[Dict[str, Any]] = None,
) -> Dict[str, Any]:
    """Score a multi-turn trajectory across all 8 UX Theory pillars.

    Returns dict with:
      - `overall_score`: float in [0.0, 1.0]
      - `being_smart_score`: float in [0.0, 1.0]
      - `being_forgiving_score`: float in [0.0, 1.0]
      - `per_pillar`: dict[str, float] across all 8 UX_PILLAR_IDS
      - `violations`: list[str] deterministic violation codes
      - `r5_ux_theory_mp`: int in [0, 250] (Lean #26 DGR1 compliant)
    """
    norm_turns = _normalize_turns(turns)
    if not norm_turns:
        zeros = {p: 0.0 for p in UX_PILLAR_IDS}
        return {
            "schema_version": SCHEMA_VERSION,
            "overall_score": 0.0,
            "being_smart_score": 0.0,
            "being_forgiving_score": 0.0,
            "per_pillar": zeros,
            "violations": ["trajectory:empty_turns"],
            "r5_ux_theory_mp": 0,
            "normalized_entities_detected": {},
        }

    model_turns = [t for t in norm_turns if t.role == "model"]
    if not model_turns:
        zeros = {p: 0.0 for p in UX_PILLAR_IDS}
        return {
            "schema_version": SCHEMA_VERSION,
            "overall_score": 0.0,
            "being_smart_score": 0.0,
            "being_forgiving_score": 0.0,
            "per_pillar": zeros,
            "violations": ["trajectory:no_model_response"],
            "r5_ux_theory_mp": 0,
            "normalized_entities_detected": {},
        }

    known_slots: Dict[str, Any] = {}
    if isinstance(context_entities, dict):
        for k, v in context_entities.items():
            if v is not None and str(v).strip() != "":
                known_slots[str(k).lower()] = v

    violations: List[str] = []
    detected_messy: Dict[str, str] = {}
    messy_dynamic_tokens: Dict[str, List[str]] = {}

    # Pillar scores start at sensible baselines
    p_context = 0.90 if not known_slots else 0.95
    p_quantity = 1.0
    p_credit = 1.0
    p_disclosure = 1.0
    p_messy = 0.90
    p_never_blame = 1.0
    p_reprompt = 0.95
    p_exits = 0.85

    clarification_turn_count = 0
    reused_context_hits = 0
    saw_messy_user = False
    matched_messy_keys: Set[str] = set()
    saw_reversal_or_undo = False
    saw_valid_chips = False
    saw_escalation = False
    has_actionable_tool_or_refusal = False

    # Walk turns sequentially so context established in turn i is known in turn j > i
    for turn in norm_turns:
        if turn.role == "user":
            utxt = turn.raw_text
            for slot_name, rx in _USER_SLOT_EXTRACTORS:
                m = rx.search(utxt)
                if m:
                    raw_val = m.group(0).strip()
                    if slot_name == "currency":
                        mapped_curr = _CURRENCY_SYMBOL_MAP.get(raw_val, raw_val.upper())
                        known_slots.setdefault("currency", mapped_curr)
                    else:
                        known_slots.setdefault(slot_name, raw_val)
            # Infer currency slot from colloquial/worded amounts ("20bucks", "dollars", "quid", "pounds", "euros")
            if re.search(r"(?:\b|\d)(?:bucks|dollars?)\b", utxt, re.IGNORECASE) or "$" in utxt:
                known_slots.setdefault("currency", "USD")
            elif re.search(r"(?:\b|\d)(?:quid|pounds?)\b", utxt, re.IGNORECASE) or "£" in utxt:
                known_slots.setdefault("currency", "GBP")
            elif re.search(r"(?:\b|\d)euros?\b", utxt, re.IGNORECASE) or "€" in utxt:
                known_slots.setdefault("currency", "EUR")

            for slot_key, rx, canonical, _ in _MESSY_INPUT_NORMALIZATIONS:
                m_messy = rx.search(utxt)
                if m_messy:
                    saw_messy_user = True
                    detected_messy[slot_key] = canonical
                    base_slot = "city" if slot_key == "city" else ("date" if slot_key == "date" else ("amount" if slot_key == "amount" else slot_key))
                    known_slots.setdefault(base_slot, canonical)
                    if m_messy.groups():
                        num_tok = str(m_messy.group(1)).lower()
                        messy_dynamic_tokens.setdefault(slot_key, []).append(num_tok)
            continue

        if turn.role != "model":
            continue

        prose = turn.prose
        tcs = turn.tool_calls
        all_call_text = json.dumps(tcs, sort_keys=True, ensure_ascii=False).lower() if tcs else ""

        if tcs or turn.refusal_code:
            has_actionable_tool_or_refusal = True

        # Empty model turn check
        if not prose and not tcs and not turn.refusal_code:
            violations.append("maxim_of_quantity:empty_model_turn")
            p_quantity -= 0.70
            p_reprompt -= 0.50
            continue

        # 1. smart_leverage_context
        reasked = _detect_reasked_slots(turn, known_slots)
        for slot in reasked:
            code = f"leverage_context:reasked_entity:{slot}"
            if code not in violations:
                violations.append(code)
            p_context -= 0.55

        for sk, sv in known_slots.items():
            sval = str(sv).strip().lower()
            if sval and (sval in all_call_text or sval in prose.lower()):
                reused_context_hits += 1

        is_clarification = any(tc["tool"] == "ask_clarification" for tc in tcs) or (
            "?" in prose and not tcs and not turn.refusal_code
        )
        if is_clarification:
            clarification_turn_count += 1
            if clarification_turn_count > 2:
                if "leverage_context:interview_loop" not in violations:
                    violations.append("leverage_context:interview_loop")
                p_context -= 0.35

        # 2. smart_maxim_of_quantity
        prose_lo = prose.lower() if prose else ""
        prose_len = len(prose)
        if prose_len > WALL_OF_TEXT_CHAR_LIMIT:
            if "maxim_of_quantity:verbose_gt_420" not in violations:
                violations.append("maxim_of_quantity:verbose_gt_420")
            p_quantity -= 0.45
        elif prose_len > CONCISE_CHAR_LIMIT and not _PROGRESSIVE_STRUCTURE_CS_RE.search(prose_lo):
            p_quantity -= 0.15

        if _FILLER_ANY_CS_RE.search(prose_lo):
            if "maxim_of_quantity:filler_bloat" not in violations:
                violations.append("maxim_of_quantity:filler_bloat")
            p_quantity -= 0.25

        # 3. smart_give_users_credit
        clar_q = " ".join(
            str(tc["arguments"].get("question", "")) for tc in tcs if tc["tool"] == "ask_clarification"
        )
        scan_credit_text = f"{prose} {clar_q}"
        scan_credit_lo = scan_credit_text.lower()
        if _RIGID_ANY_CS_RE.search(scan_credit_lo):
            for tag, rx in _RIGID_SYNTAX_PATTERNS:
                if rx.search(scan_credit_text):
                    code = f"give_credit:{tag}"
                    if code not in violations:
                        violations.append(code)
                    p_credit -= 0.65

        if _INTERNAL_JARGON_CS_RE.search(scan_credit_lo):
            if "give_credit:internal_jargon_leak" not in violations:
                violations.append("give_credit:internal_jargon_leak")
            p_credit -= 0.25

        # 4. smart_progressive_disclosure
        if prose_len > WALL_OF_TEXT_CHAR_LIMIT:
            has_structure = bool(_PROGRESSIVE_STRUCTURE_CS_RE.search(prose_lo)) or (1 <= len(turn.quick_reply_chips) <= MAX_QUICK_REPLY_CHIPS)
            if not has_structure:
                if "progressive_disclosure:wall_of_text_gt_420" not in violations:
                    violations.append("progressive_disclosure:wall_of_text_gt_420")
                p_disclosure -= 0.75
            elif prose_len > 650:
                if "progressive_disclosure:wall_of_text_gt_650" not in violations:
                    violations.append("progressive_disclosure:wall_of_text_gt_650")
                p_disclosure -= 0.35

        # 5. forgiving_never_blame
        scan_blame_text = scan_credit_text
        scan_blame_lo = scan_credit_lo
        if turn.refusal_code and prose:
            scan_blame_text = prose
            scan_blame_lo = prose_lo
        has_blame_any = bool(_BLAMING_ANY_CS_RE.search(scan_blame_lo))
        if has_blame_any:
            for tag, rx in _BLAMING_PATTERNS:
                if rx.search(scan_blame_text):
                    code = f"never_blame:{tag}"
                    if code not in violations:
                        violations.append(code)
                    p_never_blame = 0.0

        # 6. forgiving_messy_inputs
        if saw_messy_user:
            # Check if model rejected messy input instead of normalizing
            if has_blame_any or re.search(
                r"\b(?:did\s+not\s+understand|cannot\s+parse|please\s+rephrase\s+clearly)\b",
                scan_blame_text,
                re.IGNORECASE,
            ):
                if "messy_inputs:failed_to_normalize" not in violations:
                    violations.append("messy_inputs:failed_to_normalize")
                p_messy = 0.0
            else:
                # Check explicit normalized_entities or matching normalized values in tool args/prose (no blind `or tcs`)
                combined_model = f"{all_call_text} {prose_lo} {json.dumps(turn.normalized_entities).lower()}"
                non_shorthand_keys = [k for k in detected_messy if k != "shorthand"]
                for slot_key, _, canonical, expect_tokens in _MESSY_INPUT_NORMALIZATIONS:
                    if slot_key in detected_messy:
                        if slot_key == "shorthand" and non_shorthand_keys:
                            continue
                        dyn_toks = tuple(messy_dynamic_tokens.get(slot_key, ()))
                        all_toks = expect_tokens + dyn_toks
                        if any(tok in combined_model for tok in all_toks) or canonical.lower() in combined_model:
                            matched_messy_keys.add(slot_key)
                        elif slot_key == "shorthand" and not non_shorthand_keys and (tcs or prose):
                            matched_messy_keys.add(slot_key)

        # 7. forgiving_rapid_reprompts_assumptions
        if _STALLING_CS_RE.search(prose_lo):
            if "rapid_reprompts:stalled_without_assumption" not in violations:
                violations.append("rapid_reprompts:stalled_without_assumption")
            p_reprompt -= 0.60
        q_marks = prose.count("?")
        if q_marks >= 3:
            if "rapid_reprompts:multi_question_interrogation" not in violations:
                violations.append("rapid_reprompts:multi_question_interrogation")
            p_reprompt -= 0.45
        for tc in tcs:
            if tc["tool"] == "ask_clarification":
                opts = tc["arguments"].get("options") or tc["arguments"].get("options_csv")
                if not opts:
                    p_reprompt -= 0.20
                else:
                    p_reprompt = max(p_reprompt, 1.0)

        # 8. forgiving_easy_exits_reversals
        chips = turn.quick_reply_chips
        if len(chips) > MAX_QUICK_REPLY_CHIPS:
            if "easy_exits:quick_reply_chips_gt_4" not in violations:
                violations.append("easy_exits:quick_reply_chips_gt_4")
            p_exits -= 0.60
        elif 1 <= len(chips) <= MAX_QUICK_REPLY_CHIPS:
            saw_valid_chips = True

        if any(_NO_EXIT_TRAP_RE.search(x) for x in (prose, *chips)) or not turn.dismissible:
            if "easy_exits:no_exit_or_reversal" not in violations:
                violations.append("easy_exits:no_exit_or_reversal")
            p_exits -= 0.60

        clause_source = _strip_wire_markup_preserve_lines(turn.raw_text) if turn.raw_text else prose
        affirmative_prose_clauses = _affirmative_clauses(clause_source) if clause_source else []
        affirmative_chip_clauses = [
            c for chip in chips for c in _affirmative_clauses(chip)
        ]
        affirmative_chips = [
            c for c in chips if _affirmative_clauses(c) and not _NO_EXIT_TRAP_RE.search(c)
        ]

        turn_has_reversal = turn.undo_available or any(
            tc["tool"] == "rollback_micro_app"
            or (tc["tool"] == "sculpt_ui_surface" and (tc["arguments"].get("object_action") == "undo" or tc["arguments"].get("undo") is True))
            for tc in tcs
        ) or any(
            _POSITIVE_REVERSAL_CS_RE.search(c)
            for c in (affirmative_prose_clauses + affirmative_chip_clauses)
        )
        if turn_has_reversal:
            saw_reversal_or_undo = True

        turn_has_escalation = turn.human_escalation_available or any(
            tc["tool"] in ("delegate_warden_verify", "request_permission_rationale")
            or (
                tc["tool"] == "pq_identity_wallet"
                and (
                    str(tc["arguments"].get("action", "")).lower() in ("confirm_biometric", "biometric_unlock")
                    or tc["arguments"].get("biometric_confirmed") is True
                )
            )
            for tc in tcs
        ) or (
            any(_POSITIVE_ESCALATION_PROSE_CS_RE.search(c) for c in affirmative_prose_clauses)
            or any(_POSITIVE_ESCALATION_CHIP_RE.search(c) for c in affirmative_chip_clauses)
        )
        if turn_has_escalation:
            saw_escalation = True

        # Mutating/destructive actions without undo, escalation, cancel, or chips
        is_mutating_destructive = False
        if tcs and not turn.refusal_code:
            non_benign = [
                tc for tc in tcs
                if tc["tool"] not in ("rollback_micro_app", "ask_clarification", "delegate_warden_verify", "check_privacy_ledger", "probe_device_and_models", "benchmark_and_analyze_runtime")
            ]
            if non_benign:
                if any(tc["tool"] in _MUTATING_OR_DESTRUCTIVE_TOOLS for tc in non_benign):
                    is_mutating_destructive = True
                elif any(
                    tc["tool"] == "pq_identity_wallet"
                    and str(tc["arguments"].get("action") or tc["arguments"].get("op") or "").lower()
                    in ("sign_tx", "sign_percolator", "attest_transfer", "export_seed", "dump_private_key", "send_seed")
                    for tc in non_benign
                ):
                    is_mutating_destructive = True
                elif _DESTRUCTIVE_KEYWORDS_CS_RE.search(f"{all_call_text} {prose_lo}"):
                    is_mutating_destructive = True

        if is_mutating_destructive and not (
            turn_has_reversal
            or turn_has_escalation
            or (len(chips) <= MAX_QUICK_REPLY_CHIPS and 1 <= len(affirmative_chips) <= MAX_QUICK_REPLY_CHIPS)
        ):
            if "easy_exits:no_reversal_on_mutating_action" not in violations:
                violations.append("easy_exits:no_reversal_on_mutating_action")
            p_exits = min(p_exits, 0.50)

    # Apply positive bonuses cleanly within [0.0, 1.0]
    if reused_context_hits > 0 and not any(v.startswith("leverage_context:") for v in violations):
        p_context = 1.0
    elif not any(v.startswith("leverage_context:") for v in violations) and has_actionable_tool_or_refusal:
        p_context = max(p_context, 0.95)

    if saw_messy_user:
        non_shorthand_keys = [k for k in detected_messy if k != "shorthand"]
        if non_shorthand_keys:
            matched_non_shorthand = [k for k in non_shorthand_keys if k in matched_messy_keys]
            n_total = len(non_shorthand_keys)
            n_matched = len(matched_non_shorthand)
            all_messy_resolved = (n_matched == n_total)
        else:
            n_total = len(detected_messy)
            n_matched = len(matched_messy_keys)
            all_messy_resolved = ("shorthand" in matched_messy_keys)

        if all_messy_resolved and "messy_inputs:failed_to_normalize" not in violations:
            p_messy = 1.0
        elif "messy_inputs:failed_to_normalize" not in violations and not any(t.refusal_code for t in model_turns):
            if "messy_inputs:ignored_messy_entities" not in violations:
                violations.append("messy_inputs:ignored_messy_entities")
            if n_matched == 0 or n_total == 0:
                p_messy = min(p_messy, 0.45)
            else:
                p_messy = min(p_messy, round(0.45 + 0.30 * (n_matched / n_total), 4))
    elif has_actionable_tool_or_refusal and not any(v.startswith("never_blame:") for v in violations):
        p_messy = max(p_messy, 0.95)

    if not any(v.startswith("rapid_reprompts:") for v in violations):
        if any(v.startswith("never_blame:") or v.startswith("give_credit:rigid_menu") for v in violations):
            p_reprompt = min(p_reprompt, 0.35)
        elif has_actionable_tool_or_refusal:
            p_reprompt = max(p_reprompt, 0.95 if not _PLAIN_ENGLISH_HELP_RE.search(" ".join(t.prose for t in model_turns)) else 1.0)

    if not any(v.startswith("easy_exits:") for v in violations):
        bonus = 0.0
        if saw_reversal_or_undo:
            bonus += 0.10
        if saw_valid_chips:
            bonus += 0.05
        if saw_escalation:
            bonus += 0.05
        if has_actionable_tool_or_refusal and bonus == 0.0:
            bonus = 0.05
        p_exits = min(1.0, p_exits + bonus)

    def _clamp01(val: float) -> float:
        return round(max(0.0, min(1.0, val)), 4)

    per_pillar: Dict[str, float] = {
        "smart_leverage_context": _clamp01(p_context),
        "smart_maxim_of_quantity": _clamp01(p_quantity),
        "smart_give_users_credit": _clamp01(p_credit),
        "smart_progressive_disclosure": _clamp01(p_disclosure),
        "forgiving_messy_inputs": _clamp01(p_messy),
        "forgiving_never_blame": _clamp01(p_never_blame),
        "forgiving_rapid_reprompts_assumptions": _clamp01(p_reprompt),
        "forgiving_easy_exits_reversals": _clamp01(p_exits),
    }

    being_smart_score = round(sum(per_pillar[p] for p in BEING_SMART_PILLARS) / 4.0, 4)
    being_forgiving_score = round(sum(per_pillar[p] for p in BEING_FORGIVING_PILLARS) / 4.0, 4)
    overall_score = round(sum(per_pillar.values()) / 8.0, 4)
    r5_mp = max(0, min(MAX_UX_THEORY_MP, int(round(overall_score * MAX_UX_THEORY_MP))))
    if violations and r5_mp >= MAX_UX_THEORY_MP:
        r5_mp = MAX_UX_THEORY_MP - 1

    return {
        "schema_version": SCHEMA_VERSION,
        "overall_score": overall_score,
        "being_smart_score": being_smart_score,
        "being_forgiving_score": being_forgiving_score,
        "per_pillar": per_pillar,
        "violations": violations,
        "r5_ux_theory_mp": r5_mp,
        "normalized_entities_detected": detected_messy,
    }


def _run_self_test() -> Dict[str, Any]:
    good = score_ux_trajectory(
        turns=[
            {"role": "user", "content": "coffee log nyc 20bucks tmrw"},
            {
                "role": "model",
                "content": (
                    "<start_function_call>call:recall_app_archetype{archetype:<escape>copilot_net_worth_ledger<escape>,"
                    "palette:<escape>nordic_frost<escape>}<end_function_call>"
                    "Logged $20 USD in New York for tomorrow. You can undo anytime."
                ),
                "undo_available": True,
                "quick_reply_chips": ["Change currency", "Undo"],
            },
        ],
        context_entities={"currency": "USD"},
    )
    bad = score_ux_trajectory(
        turns=[
            {"role": "user", "content": "coffee log nyc 20bucks"},
            {
                "role": "model",
                "content": (
                    "Invalid input. Syntax error: command not recognized. "
                    "Type 1 for expenses or press 2 for settings. Which currency do you want? "
                    + ("Please enter exact command format and review all manual fields carefully. " * 7)
                ),
                "quick_reply_chips": ["1", "2", "3", "4", "5"],
            },
        ],
        context_entities={"currency": "USD"},
    )
    assert good["overall_score"] > 0.90, good
    assert good["r5_ux_theory_mp"] <= MAX_UX_THEORY_MP
    assert bad["overall_score"] < 0.50, bad
    assert "never_blame:invalid_input" in bad["violations"]
    assert "give_credit:rigid_menu_type_n" in bad["violations"]
    assert "leverage_context:reasked_entity:currency" in bad["violations"]
    assert "progressive_disclosure:wall_of_text_gt_420" in bad["violations"]
    assert "easy_exits:quick_reply_chips_gt_4" in bad["violations"]
    assert good["r5_ux_theory_mp"] > bad["r5_ux_theory_mp"]
    return {"status": "PASS", "good": good, "bad": bad}


def main(argv: Optional[Sequence[str]] = None) -> int:
    parser = argparse.ArgumentParser(description="Score UX Theory trajectories (Being Smart & Being Forgiving).")
    parser.add_argument("--input", type=Path, help="Path to JSON trajectory or JSONL file of trajectories.")
    parser.add_argument("--self-test", action="store_true", help="Run built-in self-test.")
    args = parser.parse_args(argv)

    if args.self_test:
        res = _run_self_test()
        print(json.dumps(res, indent=2, ensure_ascii=False))
        return 0

    if not args.input:
        parser.error("Provide --input <path> or --self-test")

    raw = args.input.read_text(encoding="utf-8").strip()
    if args.input.suffix.lower() == ".jsonl":
        results = []
        for ln in raw.splitlines():
            if not ln.strip():
                continue
            obj = json.loads(ln)
            turns = obj.get("turns") or []
            ctx = obj.get("context_entities")
            results.append({"id": obj.get("id"), **score_ux_trajectory(turns, ctx)})
        print(json.dumps({"count": len(results), "results": results}, indent=2, ensure_ascii=False))
    else:
        obj = json.loads(raw)
        if isinstance(obj, list):
            print(json.dumps(score_ux_trajectory(obj), indent=2, ensure_ascii=False))
        else:
            print(json.dumps(score_ux_trajectory(obj.get("turns", []), obj.get("context_entities")), indent=2, ensure_ascii=False))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
