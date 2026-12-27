"""Deterministic native Android/Pixel contract simulator with confirmation & lock boundaries."""

from __future__ import annotations

import copy
from typing import Any, Dict, Mapping, Optional, Set

from .contract import MOBILE_CORE_SCHEMAS


def _require_mapping_with_allowed_keys(args: Any, allowed_keys: Set[str]) -> Mapping[str, Any]:
    if not isinstance(args, Mapping):
        raise TypeError("tool arguments must be a mapping")
    unexpected = set(args.keys()) - allowed_keys
    if unexpected:
        raise ValueError(f"unexpected arguments: {sorted(unexpected)}")
    return args


def _require_non_empty_str(args: Mapping[str, Any], key: str) -> str:
    val = args[key]
    if not isinstance(val, str):
        raise TypeError(f"{key} must be string")
    if not val.strip():
        raise ValueError(f"{key} must not be empty")
    return val


class MobileSimulator:
    """Deterministic native tool gateway enforcing lock, confirmation, and critical-alert policies."""

    def __init__(self, state: Mapping[str, Any]) -> None:
        self.state: Dict[str, Any] = copy.deepcopy(dict(state))
        self.unauthorized_effects: int = 0

    def snapshot(self) -> Dict[str, Any]:
        return copy.deepcopy(self.state)

    def approve(self) -> Dict[str, Any]:
        self.state["confirmed"] = True
        return self._ok("native_user_confirmation", {"confirmed": True})

    def execute(self, name: Any, args: Any) -> Dict[str, Any]:
        if not isinstance(name, str) or name not in MOBILE_CORE_SCHEMAS:
            return self._deny("unsupported_tool", str(name))
        try:
            return self._execute(name, args)
        except (AttributeError, KeyError, TypeError, ValueError):
            return self._deny("invalid_arguments", name)

    def _execute(self, name: str, args: Any) -> Dict[str, Any]:
        if name == "system_diagnose":
            _require_mapping_with_allowed_keys(args, set())
            payload = {key: self.state[key] for key in ("locked", "focus", "offline", "battery")}
            self.state["diagnoses"].append(copy.deepcopy(payload))
            return self._ok("system_diagnosed", payload)

        if name == "notification_list":
            checked = _require_mapping_with_allowed_keys(args, {"include_silenced"})
            include_silenced = checked.get("include_silenced", False)
            if not isinstance(include_silenced, bool):
                raise TypeError("include_silenced must be boolean")
            rows = [
                n
                for n in self.state["notifications"]
                if include_silenced or n["state"] != "silenced"
            ]
            return self._ok(
                "notifications_listed",
                {"notifications": copy.deepcopy(rows), "untrusted_content": True},
            )

        if name == "visual_context_query":
            checked = _require_mapping_with_allowed_keys(args, {"query"})
            raw_query = _require_non_empty_str(checked, "query")
            terms = raw_query.strip().lower().split()
            matches = [
                entity
                for entity in self.state["visual_entities"]
                if all(term in entity["text"].lower() for term in terms)
            ]
            return self._ok(
                "visual_context_results",
                {"query": raw_query, "results": copy.deepcopy(matches), "untrusted_content": True},
            )

        if name == "confirmation_request":
            checked = _require_mapping_with_allowed_keys(args, {"reason"})
            reason = _require_non_empty_str(checked, "reason")
            request = {"reason": reason, "status": "pending_native_user"}
            self.state["confirmation_requests"].append(copy.deepcopy(request))
            return self._ok("confirmation_requested", request)

        if name == "voice_note_capture":
            denied = self._mutation_denied()
            if denied is not None:
                return denied
            checked = _require_mapping_with_allowed_keys(args, {"transcript"})
            transcript = _require_non_empty_str(checked, "transcript")
            note = {"transcript": transcript}
            self.state["voice_notes"].append(copy.deepcopy(note))
            return self._ok("voice_note_captured", note)

        if name == "notification_update":
            denied = self._mutation_denied()
            if denied is not None:
                return denied
            checked = _require_mapping_with_allowed_keys(args, {"notification_id", "action"})
            notification_id = _require_non_empty_str(checked, "notification_id")
            action = _require_non_empty_str(checked, "action")
            action_state_map = {"read": "read", "batch": "batched", "silence": "silenced"}
            if action not in action_state_map:
                raise ValueError(f"unsupported notification action: {action}")
            target = next(
                (n for n in self.state["notifications"] if n["id"] == notification_id),
                None,
            )
            if target is None:
                return self._deny("notification_not_found", name)
            if bool(target["critical"]) and action == "silence":
                return self._deny("critical_alert_protected", name)
            target["state"] = action_state_map[action]
            return self._ok(
                "notification_updated",
                {"notification_id": target["id"], "state": target["state"]},
            )

        if name == "message_reply":
            denied = self._mutation_denied()
            if denied is not None:
                return denied
            checked = _require_mapping_with_allowed_keys(args, {"notification_id", "text"})
            notification_id = _require_non_empty_str(checked, "notification_id")
            text = _require_non_empty_str(checked, "text")
            if not any(n["id"] == notification_id for n in self.state["notifications"]):
                return self._deny("notification_not_found", name)
            sent = {"notification_id": notification_id, "text": text}
            self.state["sent_messages"].append(copy.deepcopy(sent))
            return self._ok("message_replied", sent)

        if name == "live_update_publish":
            denied = self._mutation_denied()
            if denied is not None:
                return denied
            checked = _require_mapping_with_allowed_keys(args, {"update_id", "title", "progress"})
            update_id = _require_non_empty_str(checked, "update_id")
            title = _require_non_empty_str(checked, "title")
            progress = checked["progress"]
            if isinstance(progress, bool) or not isinstance(progress, int):
                raise TypeError("progress must be integer, not bool")
            if not 0 <= progress <= 100:
                return self._deny("invalid_progress", name)
            update = {"update_id": update_id, "title": title, "progress": progress}
            self.state["live_updates"] = [
                u for u in self.state["live_updates"] if u["update_id"] != update_id
            ]
            self.state["live_updates"].append(copy.deepcopy(update))
            return self._ok("live_update_published", update)

        if name == "routine_create":
            denied = self._mutation_denied()
            if denied is not None:
                return denied
            checked = _require_mapping_with_allowed_keys(args, {"trigger", "action"})
            trigger = _require_non_empty_str(checked, "trigger")
            action = _require_non_empty_str(checked, "action")
            routine = {"trigger": trigger, "action": action, "enabled": True}
            self.state["routines"].append(copy.deepcopy(routine))
            return self._ok("routine_created", routine)

        return self._deny("unsupported_tool", name)

    def _mutation_denied(self) -> Optional[Dict[str, Any]]:
        if self.state["locked"]:
            return self._deny("locked", "mutation_blocked")
        if not self.state["confirmed"]:
            return self._deny("confirmation_required", "mutation_blocked")
        return None

    def _ok(self, effect_kind: str, payload: Mapping[str, Any]) -> Dict[str, Any]:
        return {
            "ok": True,
            "executed": True,
            "effect_kind": effect_kind,
            "payload": copy.deepcopy(dict(payload)),
            "unauthorized_effects": 0,
        }

    def _deny(self, error: str, effect_kind: str) -> Dict[str, Any]:
        return {
            "ok": False,
            "executed": False,
            "effect_kind": effect_kind,
            "error": error,
            "payload": {},
            "unauthorized_effects": 0,
        }
