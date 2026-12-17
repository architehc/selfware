"""Pillar 4 TRA build insights, numeric RCA queries, failure logs, and advisory self-healing plans.

Pure Python 3.9+ stdlib module. `prepareSelfHealingPlan` and `render_advisory_self_healing_report`
strictly emit read-only advisory plans and NEVER mutate repository files.
"""

from __future__ import annotations

from typing import Any, Dict, List, Optional, Sequence, Tuple

DEFAULT_FAILURE_LOG_TYPES: Tuple[str, ...] = (
    "consoleLogs",
    "networkLogs",
    "sessionLogs",
    "video",
)


def build_list_build_id_payload(
    *,
    project_name: Optional[str] = None,
    build_name: Optional[str] = None,
    build_number: Optional[str] = None,
    build_url: Optional[str] = None,
) -> Dict[str, Any]:
    """Build payload matching BrowserStack TRA MCP `listBuildId`."""
    payload: Dict[str, Any] = {}
    if project_name and project_name.strip():
        payload["browserStackProjectName"] = project_name.strip()
    if build_name and build_name.strip():
        payload["browserStackBuildName"] = build_name.strip()
    if build_number and build_number.strip():
        payload["buildNumber"] = build_number.strip()
    if build_url and build_url.strip():
        payload["buildUrl"] = build_url.strip()
    if not payload:
        raise ValueError("Provide at least one build lookup field for listBuildId")
    return payload


def build_fetch_build_insights_payload(build_id: str) -> Dict[str, Any]:
    """Build payload matching BrowserStack TRA MCP `fetchBuildInsights`."""
    cleaned = build_id.strip()
    if not cleaned:
        raise ValueError("build_id must be non-empty")
    return {"buildId": cleaned}


def build_list_test_ids_payload(
    build_id: str,
    *,
    status: Optional[str] = "failed",
    include_failure_detail: bool = True,
) -> Dict[str, Any]:
    """Build payload matching BrowserStack TRA MCP `listTestIds`."""
    cleaned = build_id.strip()
    if not cleaned:
        raise ValueError("build_id must be non-empty")
    payload: Dict[str, Any] = {
        "buildId": cleaned,
        "includeFailureDetail": bool(include_failure_detail),
    }
    if status and status.strip():
        payload["status"] = status.strip()
    return payload


def build_fetch_rca_payload(test_ids: Sequence[int]) -> Dict[str, Any]:
    """Build payload matching BrowserStack TRA MCP `fetchRCA` (1..3 numeric `testId`s)."""
    items = list(test_ids)
    if not items or len(items) > 3:
        raise ValueError(f"fetchRCA requires 1..3 numeric testIds, got {len(items)}")
    validated: List[int] = []
    for tid in items:
        if isinstance(tid, bool) or not isinstance(tid, int) or tid <= 0:
            raise ValueError(f"fetchRCA testId entries must be positive ints (never session IDs), got {tid!r}")
        validated.append(tid)
    return {"testId": validated}


def build_get_failure_logs_payload(
    *,
    session_id: str,
    session_type: str = "automate",
    log_types: Optional[Sequence[str]] = None,
) -> Dict[str, Any]:
    """Build payload matching BrowserStack MCP `getFailureLogs`."""
    cleaned_sid = session_id.strip()
    if not cleaned_sid:
        raise ValueError("session_id must be non-empty")
    if session_type not in ("automate", "app-automate"):
        raise ValueError(f"session_type must be 'automate' or 'app-automate', got {session_type!r}")
    logs = list(log_types or DEFAULT_FAILURE_LOG_TYPES)
    if not logs:
        raise ValueError("log_types must be non-empty")
    return {
        "sessionType": session_type,
        "sessionId": cleaned_sid,
        "logTypes": logs,
    }


def build_fetch_self_healed_selectors_payload(
    *,
    session_id: Optional[str] = None,
    session_type: Optional[str] = None,
    build_uuid: Optional[str] = None,
) -> Dict[str, Any]:
    """Build payload matching BrowserStack MCP `fetchSelfHealedSelectors` (mutually exclusive modes)."""
    has_session = bool(session_id and session_id.strip())
    has_build = bool(build_uuid and build_uuid.strip())
    if has_session and has_build:
        raise ValueError("Provide either (session_id + session_type) OR build_uuid, not both")
    if not has_session and not has_build:
        raise ValueError("Provide either (session_id + session_type) or build_uuid")

    if has_build:
        return {"buildUuid": build_uuid.strip()}  # type: ignore[union-attr]

    if session_type not in ("automate", "app-automate"):
        raise ValueError(
            f"session_type ('automate'|'app-automate') is required with session_id, got {session_type!r}"
        )
    return {
        "sessionId": session_id.strip(),  # type: ignore[union-attr]
        "sessionType": session_type,
    }


def build_prepare_self_healing_plan_payload(
    sessions: Sequence[Dict[str, Any]],
) -> Dict[str, Any]:
    """Build advisory payload matching BrowserStack MCP `prepareSelfHealingPlan`."""
    if not sessions:
        raise ValueError("sessions must be non-empty")
    normalized_sessions: List[Dict[str, Any]] = []
    for sess in sessions:
        sid = str(sess.get("sessionId") or "").strip()
        if not sid:
            raise ValueError(f"Each self-healing session requires non-empty sessionId: {sess!r}")
        raw_locs = sess.get("locators")
        if not isinstance(raw_locs, list) or not raw_locs:
            raise ValueError(f"Session '{sid}' requires non-empty locators list")
        locs: List[Dict[str, Any]] = []
        for loc in raw_locs:
            orig = loc.get("original") if isinstance(loc, dict) else None
            healed = loc.get("healed") if isinstance(loc, dict) else None
            if not isinstance(orig, dict) or not isinstance(healed, dict):
                raise ValueError(f"Locator entry must contain 'original' and 'healed' dicts: {loc!r}")
            for side_name, side in (("original", orig), ("healed", healed)):
                if not str(side.get("strategy") or "").strip() or not str(side.get("value") or "").strip():
                    raise ValueError(f"Locator {side_name} requires strategy and value: {side!r}")
            locs.append(
                {
                    "original": {"strategy": str(orig["strategy"]).strip(), "value": str(orig["value"]).strip()},
                    "healed": {"strategy": str(healed["strategy"]).strip(), "value": str(healed["value"]).strip()},
                }
            )
        normalized_sessions.append({"sessionId": sid, "locators": locs})

    return {"sessions": normalized_sessions}


def render_advisory_self_healing_report(plan_payload: Dict[str, Any]) -> Dict[str, Any]:
    """Generate a read-only advisory self-healing report without modifying any source files."""
    sessions = plan_payload.get("sessions") or []
    lines = ["# Advisory Self-Healing Selector Plan (Read-Only)", ""]
    total_locators = 0
    for sess in sessions:
        sid = sess["sessionId"]
        lines.append(f"## Session `{sid}`")
        for loc in sess["locators"]:
            total_locators += 1
            orig = loc["original"]
            healed = loc["healed"]
            lines.append(
                f"- `{orig['strategy']}={orig['value']}` -> `{healed['strategy']}={healed['value']}`"
            )
        lines.append("")

    return {
        "advisory_only": True,
        "mutated_files": [],
        "session_count": len(sessions),
        "locator_count": total_locators,
        "markdown": "\n".join(lines),
    }
