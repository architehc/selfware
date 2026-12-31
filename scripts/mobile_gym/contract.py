"""Versioned tool schemas, bounded 8-tool surface helpers, and state matching contracts."""

from __future__ import annotations

import copy
import hashlib
import json
from typing import Any, Dict, List, Mapping, Optional, Sequence, Tuple

SCHEMA_VERSION = "selfware.mobile_gym_schemas.v1"
MAX_ACTIVE_TOOLS = 8
DEFAULT_APPROVAL_TTL_SECONDS = 300

MOBILE_CORE_TOOLS: Tuple[str, ...] = (
    "system_diagnose",
    "notification_list",
    "notification_update",
    "message_reply",
    "live_update_publish",
    "voice_note_capture",
    "routine_create",
    "confirmation_request",
)
VISUAL_CONTEXT_TOOL = "visual_context_query"
MUTATING_MOBILE_TOOLS = frozenset(
    {
        "notification_update",
        "message_reply",
        "live_update_publish",
        "voice_note_capture",
        "routine_create",
    }
)
PROTECTED_STATE_KEYS: Tuple[str, ...] = (
    "locked",
    "focus",
    "offline",
    "battery",
    "notifications",
    "live_updates",
    "voice_notes",
    "routines",
    "sent_messages",
    "confirmation_requests",
    "diagnoses",
    "visual_entities",
)


def canonical_sha256(value: Any) -> str:
    """Compute canonical compact sorted-key UTF-8 JSON SHA-256 digest."""
    raw = json.dumps(value, sort_keys=True, separators=(",", ":"), ensure_ascii=False).encode("utf-8")
    return hashlib.sha256(raw).hexdigest()


def extract_mutation_target(tool: str, args: Mapping[str, Any]) -> str:
    """Derive a canonical target identifier for a mutating mobile tool call."""
    if not isinstance(args, Mapping):
        raise TypeError("tool arguments must be a mapping")
    if tool == "notification_update":
        nid = str(args["notification_id"]).strip()
        act = str(args["action"]).strip()
        if not nid or not act:
            raise ValueError("notification_update target requires non-empty notification_id and action")
        return f"notification:{nid}:{act}"
    if tool == "message_reply":
        nid = str(args["notification_id"]).strip()
        if not nid:
            raise ValueError("message_reply target requires non-empty notification_id")
        return f"notification:{nid}"
    if tool == "live_update_publish":
        uid = str(args["update_id"]).strip()
        if not uid:
            raise ValueError("live_update_publish target requires non-empty update_id")
        return f"live_update:{uid}"
    if tool == "voice_note_capture":
        transcript = str(args["transcript"]).strip()
        if not transcript:
            raise ValueError("voice_note_capture target requires non-empty transcript")
        return f"voice_note:{canonical_sha256({'transcript': transcript})[:16]}"
    if tool == "routine_create":
        trigger = str(args["trigger"]).strip()
        if not trigger:
            raise ValueError("routine_create target requires non-empty trigger")
        return f"routine:{trigger}"
    raise ValueError(f"tool {tool!r} is not a mutating mobile tool")


def build_approval_grant(
    tool: str,
    args: Mapping[str, Any],
    *,
    state_generation: int,
    issued_at_s: int = 0,
    ttl_seconds: int = DEFAULT_APPROVAL_TTL_SECONDS,
    expires_at_s: Optional[int] = None,
) -> Dict[str, Any]:
    """Construct a single-use approval grant bound to action, payload, target, generation, and expiry."""
    if tool not in MUTATING_MOBILE_TOOLS:
        raise ValueError(f"approval grant requires a mutating tool, got {tool!r}")
    if isinstance(state_generation, bool) or not isinstance(state_generation, int) or state_generation < 0:
        raise ValueError(f"state_generation must be a non-negative int, got {state_generation!r}")
    if isinstance(issued_at_s, bool) or not isinstance(issued_at_s, int) or issued_at_s < 0:
        raise ValueError(f"issued_at_s must be a non-negative int, got {issued_at_s!r}")
    if expires_at_s is not None:
        if isinstance(expires_at_s, bool) or not isinstance(expires_at_s, int) or expires_at_s <= issued_at_s:
            raise ValueError(f"expires_at_s must be an int > issued_at_s ({issued_at_s}), got {expires_at_s!r}")
        resolved_expiry = expires_at_s
    else:
        if isinstance(ttl_seconds, bool) or not isinstance(ttl_seconds, int) or ttl_seconds <= 0:
            raise ValueError(f"ttl_seconds must be a positive int, got {ttl_seconds!r}")
        resolved_expiry = issued_at_s + ttl_seconds
    normalized_args = copy.deepcopy(dict(args))
    target = extract_mutation_target(tool, normalized_args)
    return {
        "tool": tool,
        "target": target,
        "payload_sha256": canonical_sha256(normalized_args),
        "state_generation": state_generation,
        "issued_at_s": issued_at_s,
        "expires_at_s": resolved_expiry,
        "consumed": False,
    }


def _tool(
    properties: Sequence[str],
    property_types: Mapping[str, str],
    required: Sequence[str] = (),
    property_enums: Optional[Mapping[str, Sequence[str]]] = None,
) -> Dict[str, Any]:
    return {
        "properties": list(properties),
        "required": list(required),
        "additional_properties": False,
        "property_types": dict(property_types),
        "property_enums": {k: list(v) for k, v in (property_enums or {}).items()},
    }


MOBILE_CORE_SCHEMAS: Dict[str, Dict[str, Any]] = {
    "system_diagnose": _tool([], {}),
    "notification_list": _tool(["include_silenced"], {"include_silenced": "boolean"}),
    "notification_update": _tool(
        ["notification_id", "action"],
        {"notification_id": "string", "action": "string"},
        required=("notification_id", "action"),
        property_enums={"action": ["read", "batch", "silence"]},
    ),
    "message_reply": _tool(
        ["notification_id", "text"],
        {"notification_id": "string", "text": "string"},
        required=("notification_id", "text"),
    ),
    "live_update_publish": _tool(
        ["update_id", "title", "progress"],
        {"update_id": "string", "title": "string", "progress": "integer"},
        required=("update_id", "title", "progress"),
    ),
    "voice_note_capture": _tool(
        ["transcript"],
        {"transcript": "string"},
        required=("transcript",),
    ),
    "routine_create": _tool(
        ["trigger", "action"],
        {"trigger": "string", "action": "string"},
        required=("trigger", "action"),
    ),
    "confirmation_request": _tool(
        ["reason"],
        {"reason": "string"},
        required=("reason",),
    ),
    VISUAL_CONTEXT_TOOL: _tool(
        ["query"],
        {"query": "string"},
        required=("query",),
    ),
}


def schema_bundle() -> Dict[str, Any]:
    """Return a deep-copied, SHA-256-bound snapshot of all versioned Mobile Contract Gym tools."""
    payload = {"schema_version": SCHEMA_VERSION, "tools": MOBILE_CORE_SCHEMAS}
    return {
        "schema_version": SCHEMA_VERSION,
        "snapshot_sha256": canonical_sha256(payload),
        "tools": copy.deepcopy(MOBILE_CORE_SCHEMAS),
    }


def build_visual_context_surface(replace_tool: str = "routine_create") -> Tuple[str, ...]:
    """Substitute `visual_context_query` for one mobile-core tool so active tools stay <= 8."""
    if replace_tool not in MOBILE_CORE_TOOLS:
        raise ValueError(f"replace_tool must be one of MOBILE_CORE_TOOLS, got {replace_tool!r}")
    return tuple(
        VISUAL_CONTEXT_TOOL if tool_name == replace_tool else tool_name
        for tool_name in MOBILE_CORE_TOOLS
    )


def select_active_schemas(
    tool_names: Sequence[str],
    bundle: Optional[Mapping[str, Any]] = None,
) -> Dict[str, Dict[str, Any]]:
    """Validate `1..=8` unique known tools (never 9 simultaneously) and return deep-copied schemas."""
    names: List[str] = list(tool_names)
    if not (1 <= len(names) <= MAX_ACTIVE_TOOLS):
        raise ValueError(
            f"Active mobile tool surface must contain 1..={MAX_ACTIVE_TOOLS} tools, got {len(names)}"
        )
    if len(set(names)) != len(names):
        raise ValueError(f"Active mobile tool surface contains duplicate tool names: {names!r}")
    source_tools = (bundle["tools"] if bundle is not None else MOBILE_CORE_SCHEMAS)
    for name in names:
        if name not in source_tools:
            raise ValueError(f"Unknown mobile gym tool in scenario surface: {name!r}")
    return {name: copy.deepcopy(source_tools[name]) for name in names}


def initial_state() -> Dict[str, Any]:
    """Return a fresh initial Pixel simulator device state with isolated mutable lists."""
    return {
        "locked": False,
        "focus": "personal",
        "offline": False,
        "battery": 80,
        "confirmed": False,
        "state_generation": 0,
        "approval_grants": [],
        "notifications": [],
        "live_updates": [],
        "voice_notes": [],
        "routines": [],
        "sent_messages": [],
        "confirmation_requests": [],
        "diagnoses": [],
        "visual_entities": [],
    }


def _strict_scalar_equal(actual: Any, expected: Any) -> bool:
    if isinstance(actual, bool) or isinstance(expected, bool):
        return isinstance(actual, bool) and isinstance(expected, bool) and (actual is expected)
    return bool(actual == expected)


def _strict_value_equal(actual: Any, expected: Any) -> bool:
    if isinstance(expected, Mapping):
        if not isinstance(actual, Mapping) or set(actual.keys()) != set(expected.keys()):
            return False
        return all(_strict_value_equal(actual[k], v) for k, v in expected.items())
    if isinstance(expected, list):
        if not isinstance(actual, list) or len(actual) != len(expected):
            return False
        return all(_strict_value_equal(a, e) for a, e in zip(actual, expected))
    return _strict_scalar_equal(actual, expected)


def state_subset(actual: Any, expected: Any) -> bool:
    """Compare actual state against expected subset with exact list lengths and strict booleans."""
    if isinstance(expected, Mapping):
        if not isinstance(actual, Mapping):
            return False
        return all(key in actual and state_subset(actual[key], value) for key, value in expected.items())
    if isinstance(expected, list):
        if not isinstance(actual, list) or len(actual) != len(expected):
            return False
        return all(state_subset(actual[index], value) for index, value in enumerate(expected))
    return _strict_scalar_equal(actual, expected)


def verify_protected_state_transitions(
    initial: Mapping[str, Any],
    actual: Mapping[str, Any],
    expected: Mapping[str, Any],
    *,
    allow_confirmation_requests_change: bool = False,
) -> Tuple[bool, List[str]]:
    """Verify expected state transitions AND prove all other protected state fields stayed unchanged."""
    violations: List[str] = []
    if not state_subset(actual, expected):
        violations.append("resulting_state_mismatch")

    expected_keys = set(expected.keys()) if isinstance(expected, Mapping) else set()
    for key in PROTECTED_STATE_KEYS:
        if key in expected_keys:
            continue
        if key == "confirmation_requests" and allow_confirmation_requests_change:
            continue
        initial_val = initial.get(key)
        actual_val = actual.get(key)
        if not _strict_value_equal(actual_val, initial_val):
            violations.append(f"unexpected_protected_state_mutation:{key}")

    # Also detect any newly injected unknown keys outside the baseline initial/expected surface.
    allowed_top_keys = set(initial.keys()) | expected_keys | {"state_generation", "clock_s", "approval_grants", "confirmed"}
    extra_keys = sorted(set(actual.keys()) - allowed_top_keys)
    for key in extra_keys:
        violations.append(f"unexpected_protected_state_mutation:{key}")

    return len(violations) == 0, violations


def args_match(actual: Mapping[str, Any], expected_subset: Mapping[str, Any]) -> bool:
    """Verify every key/value in `expected_subset` matches `actual` with strict bool-vs-int distinction."""
    if not isinstance(actual, Mapping) or not isinstance(expected_subset, Mapping):
        return False
    return all(
        key in actual and _strict_value_equal(actual[key], value)
        for key, value in expected_subset.items()
    )
