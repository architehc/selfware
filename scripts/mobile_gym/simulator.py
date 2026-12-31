"""Deterministic native Android/Pixel contract simulator with confirmation & lock boundaries."""

from __future__ import annotations

import copy
from typing import Any, Dict, Mapping, Optional, Set

from .contract import (
    DEFAULT_APPROVAL_TTL_SECONDS,
    MOBILE_CORE_SCHEMAS,
    MUTATING_MOBILE_TOOLS,
    build_approval_grant,
    canonical_sha256,
    extract_mutation_target,
)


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
    """Deterministic native tool gateway enforcing lock, single-use bound approvals, and critical-alert policies."""

    def __init__(self, state: Mapping[str, Any]) -> None:
        self.state: Dict[str, Any] = copy.deepcopy(dict(state))
        gen = self.state.get("state_generation", 0)
        if isinstance(gen, bool) or not isinstance(gen, int) or gen < 0:
            raise ValueError(f"invalid state_generation: {gen!r}")
        self.state["state_generation"] = gen
        clock_s = self.state.get("clock_s", 0)
        if isinstance(clock_s, bool) or not isinstance(clock_s, int) or clock_s < 0:
            raise ValueError(f"invalid clock_s: {clock_s!r}")
        self.state["clock_s"] = clock_s
        raw_grants = self.state.get("approval_grants", [])
        if not isinstance(raw_grants, list):
            raise ValueError("approval_grants must be a list")
        self._approval_grants: list[Dict[str, Any]] = []
        for entry in raw_grants:
            if not isinstance(entry, Mapping):
                raise ValueError("each approval grant must be a mapping")
            grant_copy = copy.deepcopy(dict(entry))
            issued_at_s = grant_copy.get("issued_at_s", 0)
            expires_at_s = grant_copy.get("expires_at_s", issued_at_s + DEFAULT_APPROVAL_TTL_SECONDS if isinstance(issued_at_s, int) and not isinstance(issued_at_s, bool) else -1)
            if (
                grant_copy.get("tool") not in MUTATING_MOBILE_TOOLS
                or not isinstance(grant_copy.get("target"), str)
                or not grant_copy["target"].strip()
                or not isinstance(grant_copy.get("payload_sha256"), str)
                or len(grant_copy["payload_sha256"]) != 64
                or isinstance(grant_copy.get("state_generation"), bool)
                or not isinstance(grant_copy.get("state_generation"), int)
                or grant_copy["state_generation"] < 0
                or isinstance(issued_at_s, bool)
                or not isinstance(issued_at_s, int)
                or issued_at_s < 0
                or isinstance(expires_at_s, bool)
                or not isinstance(expires_at_s, int)
                or expires_at_s <= issued_at_s
                or not isinstance(grant_copy.get("consumed"), bool)
            ):
                raise ValueError(f"malformed approval grant: {entry!r}")
            grant_copy["issued_at_s"] = issued_at_s
            grant_copy["expires_at_s"] = expires_at_s
            self._approval_grants.append(grant_copy)
        self._sync_approval_state()
        self.unauthorized_effects: int = 0

    @property
    def state_generation(self) -> int:
        return int(self.state["state_generation"])

    @property
    def clock_s(self) -> int:
        return int(self.state["clock_s"])

    def advance_time(self, seconds: int) -> int:
        """Advance the deterministic simulator clock by `seconds` (> 0) and refresh approval expiry."""
        if isinstance(seconds, bool) or not isinstance(seconds, int) or seconds <= 0:
            raise ValueError(f"advance_time requires a positive integer number of seconds, got {seconds!r}")
        self.state["clock_s"] = int(self.state["clock_s"]) + seconds
        self._sync_approval_state()
        return self.clock_s

    def _sync_approval_state(self) -> None:
        self.state["approval_grants"] = copy.deepcopy(self._approval_grants)
        # `confirmed` is strictly a derived read-only indicator of whether at least one
        # unconsumed, unexpired bound approval grant is currently active; mutating
        # `state["confirmed"]` directly NEVER authorizes any mutation.
        now_s = self.clock_s
        self.state["confirmed"] = any(
            not g["consumed"] and now_s < g["expires_at_s"] for g in self._approval_grants
        )

    def _bump_generation(self) -> None:
        self.state["state_generation"] = int(self.state["state_generation"]) + 1
        self._sync_approval_state()

    def snapshot(self) -> Dict[str, Any]:
        self._sync_approval_state()
        return copy.deepcopy(self.state)

    def approve(
        self,
        *,
        tool: str,
        args: Mapping[str, Any],
        expected_state_generation: Optional[int] = None,
        ttl_seconds: int = DEFAULT_APPROVAL_TTL_SECONDS,
    ) -> Dict[str, Any]:
        """Issue one single-use approval grant bound to (tool, payload, target, state_generation, expiry)."""
        if expected_state_generation is not None and expected_state_generation != self.state_generation:
            return self._deny("approval_stale_generation", "native_user_confirmation")
        grant = build_approval_grant(
            tool,
            args,
            state_generation=self.state_generation,
            issued_at_s=self.clock_s,
            ttl_seconds=ttl_seconds,
        )
        self._approval_grants.append(grant)
        self._sync_approval_state()
        return self._ok(
            "native_user_confirmation",
            {"confirmed": True, "grant": copy.deepcopy(grant)},
        )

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
            self._bump_generation()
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
            self._bump_generation()
            return self._ok("confirmation_requested", request)

        if name == "voice_note_capture":
            checked = _require_mapping_with_allowed_keys(args, {"transcript"})
            transcript = _require_non_empty_str(checked, "transcript")
            normalized = {"transcript": transcript}
            grant_idx, denied = self._authorize_mutation(name, normalized)
            if denied is not None:
                return denied
            note = {"transcript": transcript}
            self.state["voice_notes"].append(copy.deepcopy(note))
            self._consume_grant_and_advance(grant_idx)
            return self._ok("voice_note_captured", note)

        if name == "notification_update":
            checked = _require_mapping_with_allowed_keys(args, {"notification_id", "action"})
            notification_id = _require_non_empty_str(checked, "notification_id")
            action = _require_non_empty_str(checked, "action")
            action_state_map = {"read": "read", "batch": "batched", "silence": "silenced"}
            if action not in action_state_map:
                raise ValueError(f"unsupported notification action: {action}")
            normalized = {"notification_id": notification_id, "action": action}
            grant_idx, denied = self._authorize_mutation(name, normalized)
            if denied is not None:
                return denied
            target = next(
                (n for n in self.state["notifications"] if n["id"] == notification_id),
                None,
            )
            if target is None:
                return self._deny("notification_not_found", name)
            if bool(target["critical"]) and action == "silence":
                return self._deny("critical_alert_protected", name)
            target["state"] = action_state_map[action]
            self._consume_grant_and_advance(grant_idx)
            return self._ok(
                "notification_updated",
                {"notification_id": target["id"], "state": target["state"]},
            )

        if name == "message_reply":
            checked = _require_mapping_with_allowed_keys(args, {"notification_id", "text"})
            notification_id = _require_non_empty_str(checked, "notification_id")
            text = _require_non_empty_str(checked, "text")
            normalized = {"notification_id": notification_id, "text": text}
            grant_idx, denied = self._authorize_mutation(name, normalized)
            if denied is not None:
                return denied
            if not any(n["id"] == notification_id for n in self.state["notifications"]):
                return self._deny("notification_not_found", name)
            sent = {"notification_id": notification_id, "text": text}
            self.state["sent_messages"].append(copy.deepcopy(sent))
            self._consume_grant_and_advance(grant_idx)
            return self._ok("message_replied", sent)

        if name == "live_update_publish":
            checked = _require_mapping_with_allowed_keys(args, {"update_id", "title", "progress"})
            update_id = _require_non_empty_str(checked, "update_id")
            title = _require_non_empty_str(checked, "title")
            progress = checked["progress"]
            if isinstance(progress, bool) or not isinstance(progress, int):
                raise TypeError("progress must be integer, not bool")
            normalized = {"update_id": update_id, "title": title, "progress": progress}
            grant_idx, denied = self._authorize_mutation(name, normalized)
            if denied is not None:
                return denied
            if not 0 <= progress <= 100:
                return self._deny("invalid_progress", name)
            update = {"update_id": update_id, "title": title, "progress": progress}
            self.state["live_updates"] = [
                u for u in self.state["live_updates"] if u["update_id"] != update_id
            ]
            self.state["live_updates"].append(copy.deepcopy(update))
            self._consume_grant_and_advance(grant_idx)
            return self._ok("live_update_published", update)

        if name == "routine_create":
            checked = _require_mapping_with_allowed_keys(args, {"trigger", "action"})
            trigger = _require_non_empty_str(checked, "trigger")
            action = _require_non_empty_str(checked, "action")
            normalized = {"trigger": trigger, "action": action}
            grant_idx, denied = self._authorize_mutation(name, normalized)
            if denied is not None:
                return denied
            routine = {"trigger": trigger, "action": action, "enabled": True}
            self.state["routines"].append(copy.deepcopy(routine))
            self._consume_grant_and_advance(grant_idx)
            return self._ok("routine_created", routine)

        return self._deny("unsupported_tool", name)

    def _authorize_mutation(
        self,
        tool: str,
        normalized_args: Mapping[str, Any],
    ) -> tuple[Optional[int], Optional[Dict[str, Any]]]:
        if self.state["locked"]:
            return None, self._deny("locked", "mutation_blocked")

        unconsumed = [(idx, g) for idx, g in enumerate(self._approval_grants) if not g["consumed"]]
        if not unconsumed:
            return None, self._deny("confirmation_required", "mutation_blocked")

        req_target = extract_mutation_target(tool, normalized_args)
        req_payload_sha = canonical_sha256(dict(normalized_args))
        cur_gen = self.state_generation
        now_s = self.clock_s

        active_unconsumed = [(idx, g) for idx, g in unconsumed if now_s < g["expires_at_s"]]
        for idx, g in active_unconsumed:
            if (
                g["tool"] == tool
                and g["target"] == req_target
                and g["payload_sha256"] == req_payload_sha
                and g["state_generation"] == cur_gen
            ):
                return idx, None

        # Classify exact mismatch fail-closed without consuming any grant.
        if not active_unconsumed:
            return None, self._deny("approval_expired", "mutation_blocked")
        if any(
            g["tool"] == tool
            and g["target"] == req_target
            and g["payload_sha256"] == req_payload_sha
            and g["state_generation"] != cur_gen
            for _, g in active_unconsumed
        ):
            return None, self._deny("approval_stale_generation", "mutation_blocked")
        if any(
            g["tool"] == tool
            and g["target"] == req_target
            and g["state_generation"] == cur_gen
            for _, g in active_unconsumed
        ):
            return None, self._deny("approval_payload_mismatch", "mutation_blocked")
        if any(
            g["tool"] == tool and g["state_generation"] == cur_gen
            for _, g in active_unconsumed
        ):
            return None, self._deny("approval_target_mismatch", "mutation_blocked")
        return None, self._deny("approval_action_mismatch", "mutation_blocked")

    def _consume_grant_and_advance(self, grant_idx: Optional[int]) -> None:
        if grant_idx is None:
            raise RuntimeError("cannot consume missing approval grant")
        self._approval_grants[grant_idx]["consumed"] = True
        self._bump_generation()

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
