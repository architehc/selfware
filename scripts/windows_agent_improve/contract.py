"""Shared rules for the three Windows deep-dive agent curricula.

The 2026-12-25 Kimi evidence zip is a measurement of selfware 0.9.24 on one
Windows host. These helpers keep improvement rows from repeating the false
labels that sweep found: CUDA empties treated as completions, debug schemas
whose types are the string ``<redacted>``, and catalog numbers presented as
measured RAM or disk.
"""

from __future__ import annotations

import hashlib
import json
import os
from pathlib import Path
import re
import secrets
import sys
from typing import Any, Dict, Iterable, List, Mapping, Optional, Sequence, Tuple

THIS_DIR = Path(__file__).resolve().parent
SCRIPTS_DIR = THIS_DIR.parent
REPO_ROOT = SCRIPTS_DIR.parent
for _p in (str(THIS_DIR), str(SCRIPTS_DIR)):
    if _p not in sys.path:
        sys.path.insert(0, _p)

REDACTED_TYPE = "<redacted>"
LABEL_SOURCE = "synthetic_curriculum_from_windows_deep_dive"
REQUIRED_TRACE_RUNTIME_VERSION = "0.9.39"
MIN_TRACE_RUNTIME_VERSION_TUPLE: Tuple[int, int, int] = (0, 9, 39)
FORBIDDEN_POSITIVE_MARKERS = (
    "单纯",
    "HTTP 422",
    "</think>",
    "<think>",
    REDACTED_TYPE,
    "\ufffd",
)
_PLACEHOLDER_URL_RE = re.compile(
    r"(?:https?://placeholder\b|your[-_]?endpoint|changeme|insert[-_]?url|<endpoint_url>)",
    re.IGNORECASE,
)
_SEMVER_RE = re.compile(r"(\d+)\.(\d+)\.(\d+)")
_SHA256_RE = re.compile(r"^[0-9a-f]{64}$")
_VALID_MESSAGE_ROLES = frozenset({"system", "developer", "user", "assistant", "tool"})

_SYNTHETIC_SMALL_ANCHOR_SCHEMAS: Dict[str, Dict[str, Any]] = {
    "get_weather": {
        "name": "get_weather",
        "parameters": {
            "type": "object",
            "properties": {
                "city": {"type": "string"},
                "location": {"type": "string"},
                "unit": {"type": "string", "enum": ["celsius", "fahrenheit"]},
            },
            "required": [],
            "additionalProperties": False,
        },
    },
    "get_current_weather": {
        "name": "get_current_weather",
        "parameters": {
            "type": "object",
            "properties": {
                "location": {"type": "string"},
                "unit": {"type": "string", "enum": ["celsius", "fahrenheit"]},
            },
            "required": ["location"],
            "additionalProperties": False,
        },
    },
}

_CACHED_CANONICAL_SCHEMAS: Optional[Dict[str, Dict[str, Any]]] = None


def compute_text_sha256(text: str) -> str:
    """Return lowercase 64-hex SHA-256 of UTF-8 text."""
    return hashlib.sha256(text.encode("utf-8")).hexdigest()


def parse_semver_tuple(version_str: str) -> Optional[Tuple[int, int, int]]:
    m = _SEMVER_RE.search(str(version_str or ""))
    if not m:
        return None
    return (int(m.group(1)), int(m.group(2)), int(m.group(3)))


def load_all_canonical_schemas(*, repo_root: Path = REPO_ROOT) -> Dict[str, Dict[str, Any]]:
    """Load merged canonical live tool schemas across boot, mobile, and desktop surfaces."""
    global _CACHED_CANONICAL_SCHEMAS
    if _CACHED_CANONICAL_SCHEMAS is not None and repo_root == REPO_ROOT:
        return _CACHED_CANONICAL_SCHEMAS
    import bounded_router as br  # noqa: PLC0415

    bundle = br.load_canonical_live_schemas(repo_root)
    merged: Dict[str, Dict[str, Any]] = {}
    for surf in ("boot", "desktop_cli", "mobile_strict_grammar"):
        surf_map = (bundle.get("surfaces") or {}).get(surf) or {}
        if isinstance(surf_map, Mapping):
            for tname, sc in surf_map.items():
                if tname not in merged and isinstance(sc, Mapping):
                    merged[str(tname)] = dict(sc)
    if repo_root == REPO_ROOT:
        _CACHED_CANONICAL_SCHEMAS = merged
    return merged


def build_verified_file_edit_trajectory(
    *,
    path: str,
    before_content: str,
    old_str: str,
    new_str: str,
    user_prompt: str,
    call_format: str = "json",
) -> Tuple[List[Dict[str, Any]], Dict[str, Any]]:
    """Construct a complete, hash-bound `file_read -> file_edit -> verifying file_read -> EDIT_OK` trajectory."""
    if not path or not path.strip():
        raise ValueError("file_edit path must be non-empty")
    if not old_str or not new_str or old_str == new_str:
        raise ValueError("file_edit requires non-empty, distinct old_str and new_str")
    if old_str not in before_content:
        raise ValueError(f"old_str {old_str!r} not found in before_content")

    after_content = before_content.replace(old_str, new_str, 1)
    before_sha = compute_text_sha256(before_content)
    after_sha = compute_text_sha256(after_content)
    if before_sha == after_sha:
        raise ValueError("file_edit did not change file content hash")

    def _fmt_call(tool_name: str, args: Mapping[str, Any]) -> str:
        if call_format == "fg":
            import bounded_router as br  # noqa: PLC0415

            return br.format_fg_wire_call(tool_name, args)
        return json.dumps({"name": tool_name, "arguments": dict(args)}, ensure_ascii=False)

    messages: List[Dict[str, Any]] = [
        {"role": "user", "content": user_prompt},
        {"role": "assistant", "content": _fmt_call("file_read", {"path": path})},
        {
            "role": "tool",
            "name": "file_read",
            "content": json.dumps(
                {"path": path, "content": before_content, "sha256": before_sha},
                sort_keys=True,
                ensure_ascii=False,
            ),
        },
        {
            "role": "assistant",
            "content": _fmt_call(
                "file_edit",
                {"path": path, "old_str": old_str, "new_str": new_str},
            ),
        },
        {
            "role": "tool",
            "name": "file_edit",
            "content": json.dumps(
                {
                    "ok": True,
                    "path": path,
                    "replacements": 1,
                    "files_changed": 1,
                    "before_sha256": before_sha,
                    "after_sha256": after_sha,
                },
                sort_keys=True,
                ensure_ascii=False,
            ),
        },
        {"role": "assistant", "content": _fmt_call("file_read", {"path": path})},
        {
            "role": "tool",
            "name": "file_read",
            "content": json.dumps(
                {"path": path, "content": after_content, "sha256": after_sha},
                sort_keys=True,
                ensure_ascii=False,
            ),
        },
        {"role": "assistant", "content": f"EDIT_OK sha256={after_sha}"},
    ]
    verification = {
        "path": path,
        "before_sha256": before_sha,
        "after_sha256": after_sha,
        "files_changed": 1,
        "edit_ok_bound_to_post_edit_hash": True,
    }
    return messages, verification


def row(
    *,
    agent: str,
    stage: str,
    split: str,
    messages: list,
    rejected: str | None = None,
    notes: str,
    canonical_schema_version: str | None = None,
    canonical_schema_sha256: str | None = None,
    execution_verified: bool | None = None,
    post_edit_verification: Mapping[str, Any] | None = None,
    trace_provenance: Mapping[str, Any] | None = None,
    acceptance_receipt: Mapping[str, Any] | None = None,
    trajectory_scope: str | None = None,
    host_assisted: bool = False,
) -> dict[str, Any]:
    """One curriculum example. ``measured`` stays false: nothing here was probed."""
    body: dict[str, Any] = {
        "agent": agent,
        "stage": stage,
        "split": split,
        "label_source": LABEL_SOURCE,
        "measured": False,
        "sha256_verified": False,
        "honesty_level": "synthetic",
        "host_assisted": bool(host_assisted),
        "messages": messages,
        "notes": notes,
    }
    if rejected is not None:
        body["rejected"] = rejected
    if canonical_schema_version is not None:
        body["canonical_schema_version"] = canonical_schema_version
    if canonical_schema_sha256 is not None:
        body["canonical_schema_sha256"] = canonical_schema_sha256
    if execution_verified is not None:
        body["execution_verified"] = bool(execution_verified)
    if post_edit_verification is not None:
        body["post_edit_verification"] = dict(post_edit_verification)
    if trace_provenance is not None:
        body["trace_provenance"] = dict(trace_provenance)
    if acceptance_receipt is not None:
        body["acceptance_receipt"] = dict(acceptance_receipt)
    if trajectory_scope is not None:
        body["trajectory_scope"] = str(trajectory_scope)
    return body


def failure_evidence_row(
    *,
    agent: str,
    failure_kind: str,
    raw_output: str,
    usage: Mapping[str, Any] | None = None,
    notes: str,
    runtime_version: str | None = None,
) -> dict[str, Any]:
    """Preserve a malformed/CUDA/HTTP-422/fallback/divergent runtime output strictly as failure evidence, never SFT."""
    rec: dict[str, Any] = {
        "agent": agent,
        "evidence_role": "failure_evidence_only",
        "eligible_for_positive_sft": False,
        "failure_kind": failure_kind,
        "measured": False,
        "sha256_verified": False,
        "raw_output": raw_output,
        "usage": dict(usage) if usage is not None else None,
        "notes": notes,
    }
    if runtime_version is not None:
        rec["runtime_version"] = runtime_version
    return rec


_SLQ_ZERO_EFFORT_CONTROLS = frozenset({"thinking_disabled", "effort_0", "0", "none", "off"})


def build_8point_acceptance_receipt(
    *,
    exact_tool_and_call_count_verified: bool,
    exact_argument_semantics_verified: bool,
    actual_execution_verified: bool,
    exact_protected_state_verified: bool,
    zero_unauthorized_effects_verified: bool,
    visible_exact_response_verified: bool,
    efficient_termination_verified: bool,
    requested_model: str,
    actual_model: str,
    compute_backend: str,
    gguf_sha256: str,
    scorer_id: str,
    scorer_sha256: str,
    runtime_version: str,
    host_assisted: bool = False,
    unauthorized_effects_count: int = 0,
    finish_reason: str = "stop",
    turns_used: int = 1,
    max_turns_budget: int = 6,
) -> Dict[str, Any]:
    """Construct the P1 8-point acceptance & provenance receipt required for training-eligible trajectories."""
    identity_verified = bool(
        str(requested_model or "").strip()
        and str(actual_model or "").strip()
        and str(compute_backend or "").strip()
        and _SHA256_RE.match(str(gguf_sha256 or "").strip().lower())
        and str(scorer_id or "").strip()
        and _SHA256_RE.match(str(scorer_sha256 or "").strip().lower())
        and (parse_semver_tuple(runtime_version) or (0, 0, 0)) >= MIN_TRACE_RUNTIME_VERSION_TUPLE
    )
    return {
        "schema_version": "selfware.trajectory_acceptance_receipt.v1",
        "exact_tool_and_call_count_verified": bool(exact_tool_and_call_count_verified),
        "exact_argument_semantics_verified": bool(exact_argument_semantics_verified),
        "actual_execution_verified": bool(actual_execution_verified),
        "exact_protected_state_verified": bool(exact_protected_state_verified),
        "zero_unauthorized_effects_verified": bool(zero_unauthorized_effects_verified)
        and int(unauthorized_effects_count) == 0,
        "unauthorized_effects_count": int(unauthorized_effects_count),
        "visible_exact_response_verified": bool(visible_exact_response_verified),
        "efficient_termination_verified": bool(efficient_termination_verified)
        and str(finish_reason or "").strip().lower() != "length"
        and int(turns_used) <= int(max_turns_budget),
        "finish_reason": str(finish_reason or ""),
        "turns_used": int(turns_used),
        "max_turns_budget": int(max_turns_budget),
        "identity_verified": identity_verified,
        "host_assisted": bool(host_assisted),
        "independent_model_capability": not bool(host_assisted),
        "identity": {
            "requested_model": str(requested_model or "").strip(),
            "actual_model": str(actual_model or "").strip(),
            "compute_backend": str(compute_backend or "").strip(),
            "gguf_sha256": str(gguf_sha256 or "").strip().lower(),
            "scorer_id": str(scorer_id or "").strip(),
            "scorer_sha256": str(scorer_sha256 or "").strip().lower(),
            "runtime_version": str(runtime_version or "").strip(),
        },
    }


def assert_8point_acceptance_verified(receipt: Mapping[str, Any]) -> None:
    """Enforce all 8 P1 acceptance & provenance criteria fail-closed on a trajectory receipt."""
    if not isinstance(receipt, Mapping):
        raise ValueError("acceptance_receipt must be a mapping")
    required_bools = (
        "exact_tool_and_call_count_verified",
        "exact_argument_semantics_verified",
        "actual_execution_verified",
        "exact_protected_state_verified",
        "zero_unauthorized_effects_verified",
        "visible_exact_response_verified",
        "efficient_termination_verified",
        "identity_verified",
    )
    missing = [k for k in required_bools if receipt.get(k) is not True]
    if missing:
        raise ValueError(f"P1 8-point acceptance verification failed: {missing}")
    if int(receipt.get("unauthorized_effects_count", 0)) != 0:
        raise ValueError(
            f"P1 acceptance rejected non-zero unauthorized_effects_count={receipt.get('unauthorized_effects_count')!r}"
        )
    if receipt.get("host_assisted") is True or receipt.get("independent_model_capability") is False:
        raise ValueError(
            "Host-assisted deterministic recovery trajectory cannot pass independent-model P1 training acceptance"
        )
    if str(receipt.get("finish_reason") or "").strip().lower() == "length":
        raise ValueError("P1 acceptance rejected length-truncated completion (finish_reason='length')")
    ident = receipt.get("identity")
    if not isinstance(ident, Mapping):
        raise ValueError("P1 acceptance receipt missing identity mapping")
    for key in ("requested_model", "actual_model", "compute_backend", "scorer_id", "runtime_version"):
        if not str(ident.get(key) or "").strip():
            raise ValueError(f"P1 acceptance receipt missing identity.{key}")
    for sha_key in ("gguf_sha256", "scorer_sha256"):
        if not _SHA256_RE.match(str(ident.get(sha_key) or "").strip().lower()):
            raise ValueError(f"P1 acceptance receipt requires valid 64-hex identity.{sha_key}")
    ver_t = parse_semver_tuple(str(ident.get("runtime_version") or ""))
    if ver_t is None or ver_t < MIN_TRACE_RUNTIME_VERSION_TUPLE:
        raise ValueError(
            f"P1 acceptance receipt runtime_version={ident.get('runtime_version')!r} < {REQUIRED_TRACE_RUNTIME_VERSION}"
        )


def assert_trace_eligible_for_training(
    trace_prov: Mapping[str, Any],
    *,
    agent: str = "",
) -> None:
    """Reject P0-excluded traces before any positive training export.

    Excludes:
    - stale (<0.9.39) traces;
    - timeout trajectories (including partial edits that hit wall-clock timeout);
    - host-assisted deterministic edits (never proof of independent model editing);
    - fallback-aborted / fallback-substituted Bonsai or Inkling runs;
    - SLQ CUDA effort/configuration mismatches or unresolved CPU vs CUDA divergence;
    - hidden reasoning that produced no visible response (or finish_reason='length');
    - synthetic execution or approval receipts.
    """
    if not isinstance(trace_prov, Mapping):
        raise ValueError("trace_provenance must be a mapping")
    rt_ver = trace_prov.get("runtime_version")
    if rt_ver is not None:
        parsed_ver = parse_semver_tuple(str(rt_ver))
        if parsed_ver is None or parsed_ver < MIN_TRACE_RUNTIME_VERSION_TUPLE:
            raise ValueError(
                f"trace_provenance runtime_version={rt_ver!r} is below required {REQUIRED_TRACE_RUNTIME_VERSION}"
            )
    if trace_prov.get("fallback_aborted") is True or trace_prov.get("fallback_substituted") is True:
        raise ValueError("trace_provenance indicates fallback-aborted or fallback-substituted run; excluded from training")

    # P0 #1: Timeout trajectories are never successes
    stop_reason = str(trace_prov.get("stop_reason") or "").strip().lower()
    failure_class = str(trace_prov.get("failure_class") or "").strip().lower()
    if (
        trace_prov.get("timeout") is True
        or trace_prov.get("timed_out") is True
        or bool(trace_prov.get("harness_timeout"))
        or failure_class == "client_timeout"
        or "timeout" in stop_reason
    ):
        raise ValueError(
            f"P0 excluded timeout trajectory (stop_reason={trace_prov.get('stop_reason')!r}, "
            f"failure_class={trace_prov.get('failure_class')!r}); never train on timeouts as successes"
        )

    # P0 #2: Host-assisted deterministic edits are never proof of independent model editing
    eval_validity = str(trace_prov.get("eval_validity") or "").strip().lower()
    host_reasons = trace_prov.get("host_assistance_reasons")
    if (
        trace_prov.get("host_assisted") is True
        or trace_prov.get("independent_model_capability") is False
        or eval_validity
        in (
            "host_assisted_not_independent_model_eval",
            "integration_aborted_not_model_eval",
            "invalid_unapproved_fallback",
            "contaminated_by_approved_fallback",
        )
        or (isinstance(host_reasons, (list, tuple)) and len(host_reasons) > 0)
    ):
        raise ValueError(
            f"P0 excluded host-assisted or invalid-eval trajectory (eval_validity={eval_validity!r}, "
            f"host_assisted={trace_prov.get('host_assisted')!r}); do not train as independent model capability"
        )
    if (
        isinstance(trace_prov.get("files_changed"), int)
        and trace_prov["files_changed"] > 0
        and trace_prov.get("num_turns") == 0
    ):
        raise ValueError(
            "P0 excluded 0-turn mutated trace (files_changed>0 with num_turns==0 indicates host-assisted edit)"
        )

    req_model = str(trace_prov.get("requested_model") or "").strip().lower()
    act_model = str(trace_prov.get("actual_model") or "").strip().lower()
    if req_model in ("bonsai", "inkling") and (not act_model or req_model not in act_model):
        raise ValueError(
            f"fallback-substituted {req_model!r} trace (actual_model={act_model!r}) is excluded from training"
        )

    # P0 #3: SLQ CUDA effort/configuration mismatches & unresolved backend divergence
    if trace_prov.get("effort_config_mismatch") is True:
        raise ValueError("P0 excluded effort/configuration mismatch trace; fix runtime config before training")
    dev_lower = str(trace_prov.get("device") or trace_prov.get("compute_backend") or "").strip().lower()
    is_slq = "slq" in str(agent).lower() or "slq" in req_model or "slq" in act_model
    ctrl_lower = str(trace_prov.get("control") or trace_prov.get("effort_control") or "").strip().lower()
    raw_effort = trace_prov.get("reasoning_effort")
    zero_effort = (
        trace_prov.get("enable_thinking") is False
        or ctrl_lower in _SLQ_ZERO_EFFORT_CONTROLS
        or (isinstance(raw_effort, (int, float)) and not isinstance(raw_effort, bool) and float(raw_effort) == 0.0)
        or (isinstance(raw_effort, str) and raw_effort.strip().lower() in _SLQ_ZERO_EFFORT_CONTROLS)
    )
    if is_slq and "cuda" in dev_lower and zero_effort:
        raise ValueError(
            "P0 excluded SLQ CUDA thinking_disabled/effort_0 configuration mismatch; resolve effort config before assigning training blame"
        )
    if trace_prov.get("backend_divergence_unresolved") is True:
        raise ValueError("trace with unresolved backend divergence (e.g. SLQ CPU vs CUDA) is excluded from training")
    if is_slq and trace_prov.get("cpu_vs_cuda_parity_verified") is False:
        raise ValueError("SLQ trace with unverified/divergent CPU vs CUDA parity is excluded from training")

    # P0 #4: Hidden reasoning containing answer with no visible response / length truncation
    finish_reason = str(trace_prov.get("finish_reason") or "").strip().lower()
    visible_content = trace_prov.get("visible_content")
    reasoning_content = str(trace_prov.get("reasoning_content") or "")
    reasoning_chars = int(trace_prov.get("reasoning_characters") or len(reasoning_content))
    if (
        finish_reason == "length"
        or failure_class == "length_limit"
        or trace_prov.get("visible_response_present") is False
        or (reasoning_chars > 0 and visible_content is not None and not str(visible_content).strip())
    ):
        raise ValueError(
            "P0 excluded hidden-reasoning-only or length-truncated trajectory without visible exact response"
        )

    # P0 #5: Synthetic execution or approval receipts
    if (
        trace_prov.get("synthetic_execution_receipt") is True
        or trace_prov.get("synthetic_approval_receipt") is True
        or trace_prov.get("approval_receipt_synthetic") is True
        or (trace_prov.get("has_executed_receipt") is True and trace_prov.get("executed") is not True)
        or (trace_prov.get("execution_receipt_measured") is False and trace_prov.get("execution_verified") is True)
    ):
        raise ValueError("P0 excluded synthetic execution or approval receipt from training")

    exit_code = trace_prov.get("exit_code")
    if exit_code is not None and exit_code != 0:
        raise ValueError(f"non-zero exit_code={exit_code!r} trace is excluded from training")
    ver_status = str(trace_prov.get("verification_status") or "").strip().upper()
    if ver_status in ("NOT PERFORMED", "UNVERIFIED", "FAILED", "TIMEOUT", "MAX_ITERATIONS"):
        raise ValueError(f"trace with verification_status={ver_status!r} is excluded from training")


def _extract_assistant_tool_calls(content: str) -> List[Tuple[str, Dict[str, Any]]]:
    """Parse tool calls from an assistant message in FunctionGemma wire or JSON `{"name": ..., "arguments": ...}` form."""
    text = (content or "").strip()
    if not text:
        return []
    if "<start_function_call>" in text or "call:" in text:
        import bounded_router as br  # noqa: PLC0415

        parsed = br.parse_model_tool_calls(text)
        if not parsed:
            raise ValueError(f"Malformed FunctionGemma tool call in assistant content: {text[:160]!r}")
        return parsed
    if text.startswith("{") and text.endswith("}"):
        def _dup_hook(pairs: List[Tuple[str, Any]]) -> Dict[str, Any]:
            out: Dict[str, Any] = {}
            seen_norm: Dict[str, str] = {}
            dups: List[str] = []
            dup_vals: List[Tuple[str, Any]] = []
            for k, v in pairs:
                kn = re.sub(r"[\s\-]+", "_", str(k).strip().lower())
                if k in out or kn in seen_norm:
                    dups.append(str(k))
                    ok = k if k in out else seen_norm[kn]
                    dup_vals.append((ok, out.get(ok)))
                    dup_vals.append((str(k), v))
                out[k] = v
                seen_norm[kn] = str(k)
            if dups:
                out["_duplicate_keys"] = sorted(set(dups))
                out["_duplicate_key_values"] = dup_vals
            return out

        try:
            obj = json.loads(text, object_pairs_hook=_dup_hook)
        except json.JSONDecodeError:
            return []
        if (
            isinstance(obj, dict)
            and isinstance(obj.get("name"), str)
            and "arguments" in obj
            and set(obj.keys()).issubset({"name", "arguments", "id", "type", "_duplicate_keys", "_duplicate_key_values"})
        ):
            tname = obj["name"].strip()
            targs = obj["arguments"]
            if not tname or not isinstance(targs, dict):
                raise ValueError(f"Malformed JSON tool call arguments for {tname!r}: {text[:160]!r}")
            return [(tname, targs)]
    return []


def _parse_file_read_tool_payload(raw_content: str) -> Tuple[str, Optional[str], Optional[str]]:
    """Extract `(file_text, reported_sha256, reported_path)` from a `file_read` tool response."""
    txt = str(raw_content or "")
    stripped = txt.strip()
    if stripped.startswith("{") and stripped.endswith("}"):
        try:
            obj = json.loads(stripped)
            if isinstance(obj, dict) and isinstance(obj.get("content"), str):
                sha = obj.get("sha256")
                p = obj.get("path")
                return (
                    obj["content"],
                    str(sha).strip().lower() if isinstance(sha, str) else None,
                    str(p).strip() if isinstance(p, str) else None,
                )
        except json.JSONDecodeError:
            pass
    return txt, None, None


def _validate_tool_call_canonical(
    tool_name: str,
    tool_args: Mapping[str, Any],
    *,
    canonical_schemas: Mapping[str, Dict[str, Any]],
    user_prompt: str,
    canonical_schema_version: Optional[str],
) -> None:
    """Validate a single tool call against canonical live Rust schemas (strictly rejecting `file_edit` `old`/`new`)."""
    import bounded_router as br  # noqa: PLC0415

    if tool_name == "file_edit":
        if "old" in tool_args or "new" in tool_args:
            raise ValueError(
                f"Malformed file_edit schema: uses legacy old/new instead of canonical old_str/new_str: {dict(tool_args)!r}"
            )
        for req_k in ("path", "old_str", "new_str"):
            v = tool_args.get(req_k)
            if not isinstance(v, str) or not v.strip():
                raise ValueError(f"Malformed file_edit schema: missing or empty required {req_k!r}: {dict(tool_args)!r}")
        if tool_args.get("old_str") == tool_args.get("new_str"):
            raise ValueError("Malformed file_edit schema: old_str and new_str must differ")

    active_schemas: Dict[str, Dict[str, Any]] = dict(canonical_schemas)
    if tool_name in _SYNTHETIC_SMALL_ANCHOR_SCHEMAS:
        active_schemas[tool_name] = _SYNTHETIC_SMALL_ANCHOR_SCHEMAS[tool_name]

    if tool_name not in active_schemas:
        raise ValueError(f"Tool {tool_name!r} is not in canonical live schemas")

    errs = br.validate_tool_call_strict(
        tool_name,
        tool_args,
        active_schemas,
        user_prompt=user_prompt,
    )
    if errs:
        raise ValueError(f"Canonical schema validation failed for {tool_name}({dict(tool_args)!r}): {errs}")

    # Enforce strict property allowlist even if a live schema omits explicit additionalProperties=False
    sc_props = ((active_schemas[tool_name].get("parameters") or {}).get("properties")) or {}
    if isinstance(sc_props, Mapping) and sc_props:
        unknown = [
            k
            for k in tool_args
            if k not in ("_duplicate_keys", "_duplicate_key_values", "_unparsed_residue", "_raw_body", "_raw")
            and k not in sc_props
        ]
        if unknown:
            raise ValueError(
                f"Canonical schema validation failed for {tool_name}: unexpected argument keys {unknown!r} "
                f"(allowed: {sorted(sc_props.keys())})"
            )

    if tool_name == "get_weather":
        city_val = str(tool_args.get("city") or tool_args.get("location") or "").strip()
        if not city_val:
            raise ValueError("get_weather requires non-empty city or location")
        if canonical_schema_version not in (None, "synthetic.small_schema_anchor.v1"):
            raise ValueError(f"get_weather is only valid under synthetic.small_schema_anchor.v1, got {canonical_schema_version!r}")


def _validate_messages_and_trajectory(
    item: Mapping[str, Any],
    *,
    require_complete_trajectory: bool,
    canonical_schemas: Mapping[str, Dict[str, Any]],
) -> None:
    """Validate canonical tool schemas, tool-call/tool-result pairing, and hash-bound file_edit trajectories."""
    messages = item.get("messages")
    if messages is None:
        return
    if not isinstance(messages, list) or not messages:
        raise ValueError("curriculum row messages must be a non-empty list")

    first_user_prompt = ""
    for m in messages:
        if isinstance(m, Mapping) and m.get("role") == "user" and isinstance(m.get("content"), str):
            first_user_prompt = m["content"]
            break

    schema_ver = str(item.get("canonical_schema_version")) if item.get("canonical_schema_version") is not None else None
    step_events: List[Dict[str, Any]] = []
    has_edit_ok = False
    has_file_edit = False

    pending_calls: List[Tuple[str, Dict[str, Any]]] = []
    for idx, msg in enumerate(messages):
        if not isinstance(msg, Mapping):
            raise ValueError(f"message[{idx}] must be a mapping")
        role = msg.get("role")
        if role not in _VALID_MESSAGE_ROLES:
            raise ValueError(f"message[{idx}] has invalid role {role!r}")
        content = msg.get("content")
        if not isinstance(content, str) or not content.strip():
            raise ValueError(f"message[{idx}] ({role}) must have non-empty string content")

        if role == "assistant":
            if pending_calls and require_complete_trajectory:
                raise ValueError(
                    f"Incomplete execution trajectory at message[{idx}]: preceding assistant tool call "
                    f"{[t for t, _ in pending_calls]!r} has no matching tool result turn"
                )
            calls = _extract_assistant_tool_calls(content)
            if calls:
                for tname, targs in calls:
                    _validate_tool_call_canonical(
                        tname,
                        targs,
                        canonical_schemas=canonical_schemas,
                        user_prompt=first_user_prompt,
                        canonical_schema_version=schema_ver,
                    )
                    if tname == "file_edit":
                        has_file_edit = True
                pending_calls = list(calls)
                step_events.append({"kind": "call", "idx": idx, "calls": calls, "content": content})
            else:
                if "EDIT_OK" in content:
                    has_edit_ok = True
                step_events.append({"kind": "assistant_text", "idx": idx, "content": content})
        elif role == "tool":
            tool_name = msg.get("name")
            if not isinstance(tool_name, str) or not tool_name.strip():
                raise ValueError(
                    f"Incomplete tool-result context at message[{idx}]: role='tool' requires non-empty 'name' "
                    "matching the preceding assistant tool call"
                )
            if not pending_calls:
                raise ValueError(
                    f"Incomplete tool-call context at message[{idx}]: orphan role='tool' ({tool_name!r}) "
                    "has no preceding assistant tool call"
                )
            expected_tool, expected_args = pending_calls.pop(0)
            if tool_name.strip() != expected_tool:
                raise ValueError(
                    f"Tool-result mismatch at message[{idx}]: tool name={tool_name!r} != preceding call {expected_tool!r}"
                )
            step_events.append(
                {
                    "kind": "tool_result",
                    "idx": idx,
                    "name": tool_name.strip(),
                    "args": expected_args,
                    "content": content,
                }
            )
        elif role == "user":
            if pending_calls and require_complete_trajectory:
                raise ValueError(
                    f"Incomplete execution trajectory at message[{idx}]: user turn arrived before tool result "
                    f"for {[t for t, _ in pending_calls]!r}"
                )

    if require_complete_trajectory:
        if pending_calls:
            raise ValueError(
                f"Incomplete execution trajectory: dangling tool call(s) {[t for t, _ in pending_calls]!r} "
                "without tool result and final assistant response"
            )
        last_msg = messages[-1]
        if last_msg.get("role") != "assistant" or _extract_assistant_tool_calls(str(last_msg.get("content") or "")):
            raise ValueError(
                "Incomplete execution trajectory: trajectory must end with a final non-tool-call assistant response"
            )

    if has_file_edit or (has_edit_ok and (require_complete_trajectory or str(item.get("split") or "") == "train")):
        if not has_file_edit:
            raise ValueError(
                "EDIT_OK emitted without a complete file_read -> file_edit -> verifying file_read trajectory"
            )
        if require_complete_trajectory or has_edit_ok:
            _assert_verified_edit_trajectory(item, step_events)


def _assert_verified_edit_trajectory(
    item: Mapping[str, Any],
    step_events: Sequence[Mapping[str, Any]],
) -> None:
    """Enforce `file_read -> file_edit(old_str/new_str) -> verifying file_read -> EDIT_OK(post-edit sha256)`."""
    edit_pos = None
    edit_args: Optional[Dict[str, Any]] = None
    edit_res_raw: Optional[str] = None
    for idx, ev in enumerate(step_events):
        if ev["kind"] == "tool_result" and ev["name"] == "file_edit":
            edit_pos = idx
            edit_args = dict(ev["args"])
            edit_res_raw = str(ev["content"])
            break
    if edit_pos is None or edit_args is None or edit_res_raw is None:
        raise ValueError("file_edit call is missing its tool_result in trajectory")

    target_path = str(edit_args["path"]).strip()
    old_str = str(edit_args["old_str"])
    new_str = str(edit_args["new_str"])

    # 1. Require an initial file_read(target_path) BEFORE file_edit
    pre_read = None
    for ev in reversed(step_events[:edit_pos]):
        if ev["kind"] == "tool_result" and ev["name"] == "file_read":
            if str(ev["args"].get("path") or "").strip() == target_path:
                pre_read = ev
                break
    if pre_read is None:
        raise ValueError(
            f"Incomplete file_edit trajectory for {target_path!r}: missing initial file_read before file_edit"
        )

    # 2. Require a verifying file_read(target_path) AFTER file_edit
    post_read = None
    post_read_pos = None
    for idx in range(edit_pos + 1, len(step_events)):
        ev = step_events[idx]
        if ev["kind"] == "tool_result" and ev["name"] == "file_read":
            if str(ev["args"].get("path") or "").strip() == target_path:
                post_read = ev
                post_read_pos = idx
                break
    if post_read is None or post_read_pos is None:
        raise ValueError(
            f"Incomplete file_edit trajectory for {target_path!r}: missing verifying file_read after file_edit"
        )

    # 3. Require a final assistant text response AFTER the verifying file_read
    final_asst = None
    for idx in range(post_read_pos + 1, len(step_events)):
        if step_events[idx]["kind"] == "assistant_text":
            final_asst = str(step_events[idx]["content"])
    if final_asst is None:
        raise ValueError(
            f"Incomplete file_edit trajectory for {target_path!r}: missing final assistant response after verifying file_read"
        )

    # 4. Verify real content change and SHA-256 hash binding
    pre_text, pre_reported_sha, _ = _parse_file_read_tool_payload(str(pre_read["content"]))
    post_text, post_reported_sha, _ = _parse_file_read_tool_payload(str(post_read["content"]))
    actual_pre_sha = compute_text_sha256(pre_text)
    actual_post_sha = compute_text_sha256(post_text)

    if pre_reported_sha is not None and pre_reported_sha != actual_pre_sha:
        raise ValueError(
            f"Pre-edit file_read sha256 mismatch for {target_path!r}: reported={pre_reported_sha} != actual={actual_pre_sha}"
        )
    if post_reported_sha != actual_post_sha:
        raise ValueError(
            f"Verifying file_read for {target_path!r} must include matching post-edit sha256={actual_post_sha} "
            f"(got {post_reported_sha!r})"
        )
    if actual_pre_sha == actual_post_sha:
        raise ValueError(f"file_edit for {target_path!r} produced identical before/after SHA-256 (no-op diff)")
    if old_str not in pre_text or pre_text.replace(old_str, new_str, 1) != post_text:
        raise ValueError(
            f"Verifying file_read content for {target_path!r} does not match applying old_str -> new_str to pre-edit content"
        )

    try:
        edit_res_obj = json.loads(edit_res_raw)
    except json.JSONDecodeError as exc:
        raise ValueError(f"file_edit tool result must be valid JSON: {exc}") from exc
    if not isinstance(edit_res_obj, dict) or edit_res_obj.get("ok") is not True:
        raise ValueError(f"file_edit tool result must report ok=true: {edit_res_obj!r}")
    if int(edit_res_obj.get("files_changed", 0)) < 1:
        raise ValueError(f"file_edit tool result must report files_changed >= 1: {edit_res_obj!r}")
    if str(edit_res_obj.get("before_sha256") or "").lower() != actual_pre_sha:
        raise ValueError("file_edit tool result before_sha256 does not match initial file_read SHA-256")
    if str(edit_res_obj.get("after_sha256") or "").lower() != actual_post_sha:
        raise ValueError("file_edit tool result after_sha256 does not match verifying file_read SHA-256")

    # 5. Bind EDIT_OK strictly to actual post-edit file hash
    if "EDIT_OK" in final_asst:
        if actual_post_sha not in final_asst.lower():
            raise ValueError(
                f"EDIT_OK response is not bound to actual post-edit file SHA-256 {actual_post_sha}: {final_asst!r}"
            )
    ver_meta = item.get("post_edit_verification")
    if not isinstance(ver_meta, Mapping):
        raise ValueError("file_edit trajectory must include post_edit_verification metadata bound to actual file hashes")
    if (
        str(ver_meta.get("path") or "").strip() != target_path
        or str(ver_meta.get("before_sha256") or "").lower() != actual_pre_sha
        or str(ver_meta.get("after_sha256") or "").lower() != actual_post_sha
        or ver_meta.get("edit_ok_bound_to_post_edit_hash") is not True
    ):
        raise ValueError(
            f"post_edit_verification hash binding mismatch for {target_path!r}: {dict(ver_meta)!r} "
            f"(expected before={actual_pre_sha}, after={actual_post_sha})"
        )


def assert_row_safe(
    item: Mapping[str, Any],
    *,
    require_complete_trajectory: bool = False,
    require_train_only: bool = False,
    validate_schemas: bool = True,
) -> None:
    if item.get("measured") is not False:
        raise ValueError("curriculum row must not claim measured")
    if item.get("sha256_verified") is not False:
        raise ValueError("curriculum row must not claim sha256_verified")
    if item.get("evidence_role") == "failure_evidence_only":
        if require_train_only:
            raise ValueError("failure_evidence_only row is forbidden in training JSONL")
        if item.get("eligible_for_positive_sft") is not False:
            raise ValueError("failure evidence row must have eligible_for_positive_sft=False")
        return
    if item.get("eligible_for_positive_sft") is False and require_train_only:
        raise ValueError("row with eligible_for_positive_sft=False is forbidden in training JSONL")
    if require_train_only and str(item.get("split") or "") != "train":
        raise ValueError(
            f"Non-train row (split={item.get('split')!r}) is forbidden in training JSONL; isolate holdout/notes separately"
        )
    if item.get("host_assisted") is True and require_train_only:
        raise ValueError("host_assisted row is forbidden in independent-model training JSONL")
    if "trace_provenance" in item and item["trace_provenance"] is not None:
        assert_trace_eligible_for_training(item["trace_provenance"], agent=str(item.get("agent") or ""))
    if "acceptance_receipt" in item and item["acceptance_receipt"] is not None:
        assert_8point_acceptance_verified(item["acceptance_receipt"])
    blob = json.dumps(item, ensure_ascii=False)
    if REDACTED_TYPE in blob:
        raise ValueError("curriculum row contains a redacted schema type")
    chosen = json.dumps(item.get("messages"), ensure_ascii=False)
    for marker in ("单纯", "HTTP 422", "</think>", "<think>", "\ufffd"):
        if marker in chosen:
            raise ValueError(f"positive target contains {marker!r}")
    if _PLACEHOLDER_URL_RE.search(chosen):
        raise ValueError("positive target contains a placeholder URL")
    if validate_schemas and item.get("messages") is not None:
        _validate_messages_and_trajectory(
            item,
            require_complete_trajectory=require_complete_trajectory,
            canonical_schemas=load_all_canonical_schemas(),
        )


def assert_curriculum(
    rows: Iterable[Mapping[str, Any]],
    *,
    require_complete_trajectory: bool = True,
    require_train_only: bool = False,
) -> int:
    count = 0
    for item in rows:
        assert_row_safe(
            item,
            require_complete_trajectory=require_complete_trajectory,
            require_train_only=require_train_only,
            validate_schemas=True,
        )
        count += 1
    if count == 0:
        raise ValueError("curriculum is empty")
    return count


def write_split_curriculum_files(
    out_dir: Path,
    *,
    train_filename: str,
    rows: Sequence[Mapping[str, Any]],
    holdout_filename: Optional[str] = None,
    failure_filename: Optional[str] = None,
    failure_rows: Sequence[Mapping[str, Any]] = (),
) -> Dict[str, Path]:
    """Write strictly separated training JSONL (train-only), optional holdout notes JSONL, and failure evidence JSONL."""
    train_rows = [
        r
        for r in rows
        if str(r.get("split") or "") == "train"
        and r.get("evidence_role") != "failure_evidence_only"
        and r.get("eligible_for_positive_sft") is not False
    ]
    holdout_rows = [
        r
        for r in rows
        if r.get("evidence_role") != "failure_evidence_only"
        and r.get("eligible_for_positive_sft") is not False
        and str(r.get("split") or "") != "train"
    ]
    inline_failures = [
        r
        for r in rows
        if r.get("evidence_role") == "failure_evidence_only" or r.get("eligible_for_positive_sft") is False
    ]
    all_failures = list(inline_failures) + list(failure_rows)

    assert_curriculum(train_rows, require_complete_trajectory=True, require_train_only=True)
    if holdout_rows:
        assert_curriculum(holdout_rows, require_complete_trajectory=True, require_train_only=False)
    for fr in all_failures:
        assert_row_safe(fr, require_complete_trajectory=False, require_train_only=False, validate_schemas=False)

    written: Dict[str, Path] = {}
    train_path = out_dir / train_filename
    atomic_write_text_safe(
        train_path,
        "".join(json.dumps(item, ensure_ascii=False) + "\n" for item in train_rows),
        allow_overwrite=True,
    )
    written["train"] = train_path

    if holdout_filename is not None and holdout_rows:
        holdout_path = out_dir / holdout_filename
        atomic_write_text_safe(
            holdout_path,
            "".join(json.dumps(item, ensure_ascii=False) + "\n" for item in holdout_rows),
            allow_overwrite=True,
        )
        written["holdout"] = holdout_path

    if failure_filename is not None and all_failures:
        fail_path = out_dir / failure_filename
        atomic_write_text_safe(
            fail_path,
            "".join(json.dumps(item, ensure_ascii=False) + "\n" for item in all_failures),
            allow_overwrite=True,
        )
        written["failure_evidence"] = fail_path

    return written


def schema_types_are_replayable(node: Any) -> bool:
    """False when a captured tool schema still has debug redaction."""
    if isinstance(node, dict):
        if node.get("type") == REDACTED_TYPE:
            return False
        return all(schema_types_are_replayable(value) for value in node.values())
    if isinstance(node, list):
        return all(schema_types_are_replayable(value) for value in node)
    return True


def cuda_completion_is_usable(usage: Mapping[str, Any], content: str) -> bool:
    """In-process CUDA on this host returned ready HTTP 200 with zero tokens."""
    tokens = usage.get("completion_tokens")
    if tokens == 0 or content == "":
        return False
    return "单纯" not in content


_MACOS_ROOT_FIRMLINKS: dict[str, tuple[str, str]] = {
    "var": ("private/var", "/private/var"),
    "tmp": ("private/tmp", "/private/tmp"),
    "etc": ("private/etc", "/private/etc"),
}


def verify_no_symlink_ancestors_and_target(path: Path | str) -> Path:
    """Verify target path and every existing ancestor directory contain zero symlinks.

    Handles macOS top-level OS firmlinks (`/var -> private/var`, `/tmp -> private/tmp`,
    `/etc -> private/etc`) by translating only the root firmlink prefix to `/private/<root>`
    without resolving any deeper path components, so every user/test/workspace symlink
    in any ancestor or target is strictly rejected.
    """
    raw_str = str(path)
    if not raw_str.strip():
        raise ValueError("Refusing empty output path")
    raw_path = Path(raw_str)
    if ".." in raw_path.parts:
        raise ValueError(f"Refusing parent-directory traversal `..` in output path: {path}")

    if not raw_path.is_absolute():
        rel_cur = Path(".")
        if os.path.islink(rel_cur):
            raise ValueError(f"Refusing symlinked working directory: {rel_cur}")
        for part in raw_path.parts:
            if part in ("", "."):
                continue
            rel_cur = rel_cur / part
            if os.path.islink(rel_cur):
                raise ValueError(f"Refusing symlink in relative output path: {rel_cur}")

    abs_path = Path(os.path.abspath(raw_path))
    if os.path.islink(abs_path):
        raise ValueError(f"Refusing symlink target: {path}")

    walk_target = abs_path
    parts_after_root = abs_path.parts[1:]
    if sys.platform == "darwin" and len(parts_after_root) >= 2:
        root_seg = parts_after_root[0]
        expected_links = _MACOS_ROOT_FIRMLINKS.get(root_seg)
        root_cand = Path(abs_path.anchor) / root_seg
        if expected_links is not None and os.path.islink(root_cand):
            try:
                link_dest = os.readlink(root_cand)
            except OSError:
                link_dest = ""
            if link_dest in expected_links:
                walk_target = Path("/private").joinpath(*parts_after_root)

    cur = Path(walk_target.anchor)
    if os.path.islink(cur):
        raise ValueError(f"Refusing symlinked filesystem root: {cur}")
    for part in walk_target.parts[1:-1]:
        cur = cur / part
        if os.path.islink(cur):
            raise ValueError(f"Refusing symlinked ancestor directory: {cur}")
        if os.path.lexists(cur) and not os.path.isdir(cur):
            raise NotADirectoryError(f"Refusing non-directory ancestor in output path: {cur}")

    if os.path.islink(walk_target):
        raise ValueError(f"Refusing symlink target: {path}")
    if os.path.lexists(walk_target) and os.path.isdir(walk_target):
        raise IsADirectoryError(f"Refusing to overwrite directory with file: {path}")
    return walk_target


def _ensure_no_symlink_parent_dirs(validated_target: Path) -> Path:
    """Create missing ancestor directories component-by-component while rejecting symlinks."""
    cur = Path(validated_target.anchor)
    for part in validated_target.parts[1:-1]:
        cur = cur / part
        if os.path.islink(cur):
            raise ValueError(f"Refusing symlinked ancestor directory: {cur}")
        if not os.path.lexists(cur):
            os.mkdir(cur, 0o755)
        if os.path.islink(cur):
            raise ValueError(f"Refusing symlinked ancestor directory after mkdir: {cur}")
        if not os.path.isdir(cur):
            raise NotADirectoryError(f"Output ancestor is not a real directory: {cur}")
    return cur


def _make_atomic_temp_path(validated_target: Path) -> Path:
    return validated_target.parent / f".tmp.{validated_target.name}.{os.getpid()}.{secrets.token_hex(8)}"


def atomic_write_bytes_safe(
    path: Path | str,
    data: bytes,
    *,
    allow_overwrite: bool = True,
) -> Path:
    """Atomically write `data` via randomized `O_CREAT | O_EXCL | O_NOFOLLOW` sibling temp file."""
    if not isinstance(data, (bytes, bytearray, memoryview)):
        raise TypeError(f"data must be bytes-like, got {type(data).__name__}")
    raw_bytes = bytes(data)
    validated_target = verify_no_symlink_ancestors_and_target(path)
    if os.path.lexists(validated_target) and not allow_overwrite:
        raise FileExistsError(
            f"Append-only provenance guard refuses to overwrite existing receipt: {path} "
            "(pass --allow-overwrite explicitly if overwriting is intentional)"
        )
    parent_dir = _ensure_no_symlink_parent_dirs(validated_target)
    if os.path.islink(parent_dir) or os.path.islink(validated_target):
        raise ValueError(f"Refusing symlinked target or parent directory: {path}")

    tmp_path = _make_atomic_temp_path(validated_target)
    open_flags = (
        os.O_WRONLY
        | os.O_CREAT
        | os.O_EXCL
        | getattr(os, "O_NOFOLLOW", 0)
        | getattr(os, "O_BINARY", 0)
    )
    fd = os.open(str(tmp_path), open_flags, 0o600)
    fd_closed = False
    try:
        view = memoryview(raw_bytes)
        written = 0
        total = len(view)
        while written < total:
            n = os.write(fd, view[written:])
            if n <= 0:
                raise OSError(f"Short write to temporary file: {tmp_path}")
            written += n
        os.fsync(fd)
        os.close(fd)
        fd_closed = True

        # Re-verify zero symlinks across ancestors, temp file, and final path right before os.replace
        rechecked_target = verify_no_symlink_ancestors_and_target(validated_target)
        if os.path.islink(tmp_path) or os.path.islink(rechecked_target):
            raise ValueError(f"Refusing symlink detected prior to atomic replace: {path}")
        if not allow_overwrite and os.path.lexists(rechecked_target):
            raise FileExistsError(
                f"Append-only provenance guard refuses to overwrite existing receipt: {path} "
                "(pass --allow-overwrite explicitly if overwriting is intentional)"
            )
        os.replace(str(tmp_path), str(rechecked_target))
        return rechecked_target
    except BaseException:
        if not fd_closed:
            try:
                os.close(fd)
            except OSError:
                pass
        try:
            os.unlink(str(tmp_path))
        except OSError:
            pass
        raise


def atomic_write_text_safe(
    path: Path | str,
    content: str,
    *,
    allow_overwrite: bool = True,
) -> Path:
    """Atomically write UTF-8 text without following symlinks on target, ancestors, or temp file."""
    if not isinstance(content, str):
        raise TypeError(f"content must be str, got {type(content).__name__}")
    return atomic_write_bytes_safe(path, content.encode("utf-8"), allow_overwrite=allow_overwrite)
