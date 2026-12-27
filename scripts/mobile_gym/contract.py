"""Versioned tool schemas, bounded 8-tool surface helpers, and state matching contracts."""

from __future__ import annotations

import copy
import hashlib
import json
from typing import Any, Dict, List, Mapping, Optional, Sequence, Tuple

SCHEMA_VERSION = "selfware.mobile_gym_schemas.v1"
MAX_ACTIVE_TOOLS = 8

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


def canonical_sha256(value: Any) -> str:
    """Compute canonical compact sorted-key UTF-8 JSON SHA-256 digest."""
    raw = json.dumps(value, sort_keys=True, separators=(",", ":"), ensure_ascii=False).encode("utf-8")
    return hashlib.sha256(raw).hexdigest()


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


def args_match(actual: Mapping[str, Any], expected_subset: Mapping[str, Any]) -> bool:
    """Verify every key/value in `expected_subset` matches `actual` with strict bool-vs-int distinction."""
    if not isinstance(actual, Mapping) or not isinstance(expected_subset, Mapping):
        return False
    return all(
        key in actual and _strict_value_equal(actual[key], value)
        for key, value in expected_subset.items()
    )
