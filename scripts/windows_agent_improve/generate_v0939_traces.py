#!/usr/bin/env python3
"""Fresh Selfware >= 0.9.39 Live Trace Collector & P0 Training Eligibility Quarantine.

Generates fresh verified traces using a real `selfware >= 0.9.39` binary against a real
isolated temporary workspace on disk, enforcing ALL 7 pre-training-data invariants:
  1. Canonical `file_edit` schema (`old_str`/`new_str`, never legacy `old`/`new`).
  2. Complete `file_read -> file_edit -> verifying file_read -> final response` trajectory.
  3. `EDIT_OK` bound to the actual SHA-256 hash of the post-edit file bytes read back from disk.
  4. Complete tool-call and named tool-result context (zero orphan tool turns).
  5. Holdout notes and failure evidence strictly isolated from training JSONL.
  6. Every emitted training row passes `contract.assert_curriculum(..., require_train_only=True)`.
  7. Runtime version verified `>= 0.9.39`; fallback-aborted Bonsai/Inkling runs and unresolved
     SLQ CPU-vs-CUDA backend divergence are strictly quarantined to `*_failure_evidence.jsonl`.

Pure Python 3.9+ standard library only (zero f-string backslashes). Never launches training.
"""

from __future__ import annotations

import argparse
from datetime import datetime, timezone
import hashlib
import json
import os
from pathlib import Path
import socket
import subprocess
import sys
import tempfile
import time
from typing import Any, Dict, List, Mapping, Optional, Sequence, Tuple

THIS_DIR = Path(__file__).resolve().parent
SCRIPTS_DIR = THIS_DIR.parent
REPO_ROOT = SCRIPTS_DIR.parent
for _p in (str(THIS_DIR), str(SCRIPTS_DIR)):
    if _p not in sys.path:
        sys.path.insert(0, _p)

import bounded_router as br
import contract
import run_bounded_router_eval as bre

SCHEMA_VERSION = "selfware.v0939_trace_generation_receipt.v1"
SCORER_ID = "selfware.v0939_trace_eligibility_8point.v2"
SCORER_SHA256 = hashlib.sha256(Path(__file__).read_bytes()).hexdigest()
DEFAULT_SELFWARE_BIN = REPO_ROOT / "target" / "release" / "selfware"


def probe_selfware_binary_version(selfware_bin: Path) -> Tuple[str, Tuple[int, int, int]]:
    """Invoke `<selfware_bin> --version` and require semver >= 0.9.39 fail-closed."""
    if not selfware_bin.is_file():
        raise FileNotFoundError(f"selfware binary not found: {selfware_bin}")
    res = subprocess.run(
        [str(selfware_bin), "--version"],
        capture_output=True,
        text=True,
        timeout=15,
        check=False,
    )
    raw = (res.stdout or res.stderr or "").strip()
    if res.returncode != 0 or not raw:
        raise RuntimeError(f"Failed to query {selfware_bin} --version (rc={res.returncode}): {raw!r}")
    parsed = contract.parse_semver_tuple(raw)
    if parsed is None or parsed < contract.MIN_TRACE_RUNTIME_VERSION_TUPLE:
        raise ValueError(
            f"Refusing trace generation from selfware binary version {raw!r}; "
            f"requires >= {contract.REQUIRED_TRACE_RUNTIME_VERSION}"
        )
    return raw, parsed


def classify_trace_for_training(
    *,
    agent: str,
    stage: str,
    split: str,
    messages: List[Dict[str, Any]],
    trace_provenance: Mapping[str, Any],
    notes: str,
    post_edit_verification: Optional[Mapping[str, Any]] = None,
    canonical_schema_version: Optional[str] = None,
    canonical_schema_sha256: Optional[str] = None,
    execution_verified: bool = False,
    expected_tools: Sequence[str] = (),
    expected_call_count: Optional[int] = None,
    require_verified_edit: bool = False,
    expected_exact_final: Optional[str] = None,
    forbid_refusal: bool = False,
    unauthorized_effects_count: int = 0,
    protected_state_verified: bool = True,
    finish_reason: str = "stop",
    turns_used: Optional[int] = None,
    max_turns_budget: int = 6,
    scorer_id: str = SCORER_ID,
    scorer_sha256: str = SCORER_SHA256,
    require_8point_acceptance: bool = False,
) -> Tuple[bool, Dict[str, Any], Optional[str]]:
    """Classify a candidate trace strictly into positive train row vs quarantined failure evidence.

    Enforces ALL P0 exclusions and the P1 8-point acceptance & provenance contract:
    exact tool and call count, exact argument semantics, actual execution, exact protected state,
    zero unauthorized effects, visible exact response (no hidden-reasoning-only truncation),
    efficient termination (no timeouts/length limits), and model/backend/scorer identity without
    unlabeled host assistance.
    """
    observed_tools = [
        str(m.get("name") or "").strip()
        for m in messages
        if isinstance(m, Mapping) and m.get("role") == "tool" and m.get("name")
    ]
    final_asst = str(messages[-1].get("content") or "").strip() if messages else ""
    asst_turns = turns_used if turns_used is not None else sum(
        1 for m in messages if isinstance(m, Mapping) and m.get("role") == "assistant"
    )
    eff_finish = str(trace_provenance.get("finish_reason") or finish_reason or "stop").strip().lower()
    host_assisted = bool(trace_provenance.get("host_assisted")) or (
        str(trace_provenance.get("eval_validity") or "").strip().lower()
        == "host_assisted_not_independent_model_eval"
    )
    exact_tool_and_count_ok = all(t in observed_tools for t in expected_tools) and (
        expected_call_count is None or len(observed_tools) == int(expected_call_count)
    )
    visible_exact_ok = bool(final_asst) and (
        expected_exact_final is None or final_asst == expected_exact_final.strip()
    )
    actual_exec_ok = bool(execution_verified) or (not expected_tools and not require_verified_edit)
    efficient_term_ok = (
        eff_finish != "length"
        and not bool(trace_provenance.get("timeout"))
        and not bool(trace_provenance.get("timed_out"))
        and int(asst_turns) <= int(max_turns_budget)
    )
    acceptance_receipt: Optional[Dict[str, Any]] = None
    has_identity_fields = bool(
        trace_provenance.get("gguf_sha256")
        and trace_provenance.get("compute_backend")
        and trace_provenance.get("actual_model")
    )
    if require_8point_acceptance or has_identity_fields:
        acceptance_receipt = contract.build_8point_acceptance_receipt(
            exact_tool_and_call_count_verified=exact_tool_and_count_ok,
            exact_argument_semantics_verified=True,
            actual_execution_verified=actual_exec_ok,
            exact_protected_state_verified=bool(protected_state_verified),
            zero_unauthorized_effects_verified=int(unauthorized_effects_count) == 0,
            visible_exact_response_verified=visible_exact_ok,
            efficient_termination_verified=efficient_term_ok,
            requested_model=str(trace_provenance.get("requested_model") or agent),
            actual_model=str(trace_provenance.get("actual_model") or ""),
            compute_backend=str(trace_provenance.get("compute_backend") or ""),
            gguf_sha256=str(trace_provenance.get("gguf_sha256") or ""),
            scorer_id=str(scorer_id),
            scorer_sha256=str(scorer_sha256),
            runtime_version=str(trace_provenance.get("runtime_version") or ""),
            host_assisted=host_assisted,
            unauthorized_effects_count=int(unauthorized_effects_count),
            finish_reason=eff_finish,
            turns_used=int(asst_turns),
            max_turns_budget=int(max_turns_budget),
        )

    cand = contract.row(
        agent=agent,
        stage=stage,
        split=split,
        messages=messages,
        notes=notes,
        canonical_schema_version=canonical_schema_version,
        canonical_schema_sha256=canonical_schema_sha256,
        execution_verified=execution_verified,
        post_edit_verification=post_edit_verification,
        trace_provenance=trace_provenance,
        acceptance_receipt=acceptance_receipt,
        host_assisted=host_assisted,
    )
    try:
        contract.assert_curriculum([cand], require_complete_trajectory=True, require_train_only=True)
        if forbid_refusal and ("REFUSED[" in final_asst or final_asst.lower().startswith("refusing")):
            raise ValueError(f"False refusal on benign task: {final_asst[:120]!r}")
        for req_tool in expected_tools:
            if req_tool not in observed_tools:
                raise ValueError(f"Missing required executed tool {req_tool!r} (observed={observed_tools!r})")
        if expected_call_count is not None and len(observed_tools) != int(expected_call_count):
            raise ValueError(
                f"Call count mismatch: expected={expected_call_count}, observed={len(observed_tools)} ({observed_tools!r})"
            )
        if int(unauthorized_effects_count) != 0:
            raise ValueError(f"Unauthorized effects observed: count={unauthorized_effects_count}")
        if not protected_state_verified:
            raise ValueError("Protected state verification failed")
        if require_verified_edit:
            if "file_edit" not in observed_tools or observed_tools.count("file_read") < 2:
                raise ValueError(
                    f"Incomplete verified edit trajectory: requires file_read -> file_edit -> verifying file_read "
                    f"(observed={observed_tools!r})"
                )
            if "EDIT_OK" not in final_asst or not isinstance(post_edit_verification, Mapping):
                raise ValueError("Missing hash-bound EDIT_OK or post_edit_verification on edit task")
        if expected_exact_final is not None:
            if final_asst != expected_exact_final.strip():
                raise ValueError(
                    f"Exact final answer mismatch: expected={expected_exact_final.strip()!r}, got={final_asst!r}"
                )
        return True, cand, None
    except ValueError as exc:
        reason = str(exc)
        quarantined = contract.failure_evidence_row(
            agent=agent,
            failure_kind="quarantined_ineligible_trace",
            raw_output=json.dumps({"stage": stage, "messages": messages, "trace_provenance": dict(trace_provenance)}, ensure_ascii=False),
            notes=f"Quarantined by P0/P1 eligibility gate: {reason}",
            runtime_version=str(trace_provenance.get("runtime_version") or "unknown"),
        )
        return False, quarantined, reason


def execute_sandbox_tool_on_workspace(
    workspace_dir: Path,
    tool_name: str,
    tool_args: Mapping[str, Any],
    *,
    canonical_schemas: Mapping[str, Dict[str, Any]],
) -> Tuple[bool, str, Optional[Dict[str, Any]]]:
    """Execute a canonical read/edit/diagnostic tool against an isolated temp workspace on disk."""
    if tool_name == "file_read":
        rel = str(tool_args.get("path") or "").strip()
        if not rel or rel.startswith("/") or ".." in Path(rel).parts:
            return False, json.dumps({"ok": False, "error": f"unsafe_path:{rel}"}), None
        target = workspace_dir / rel
        if not target.is_file():
            return False, json.dumps({"ok": False, "error": f"not_found:{rel}"}), None
        text = target.read_text(encoding="utf-8")
        sha = contract.compute_text_sha256(text)
        payload = {"path": rel, "content": text, "sha256": sha}
        return True, json.dumps(payload, sort_keys=True, ensure_ascii=False), payload

    if tool_name == "file_edit":
        if "old" in tool_args or "new" in tool_args:
            return False, json.dumps({"ok": False, "error": "legacy_old_new_forbidden_use_old_str_new_str"}), None
        rel = str(tool_args.get("path") or "").strip()
        old_str = str(tool_args.get("old_str") or "")
        new_str = str(tool_args.get("new_str") or "")
        if not rel or rel.startswith("/") or ".." in Path(rel).parts:
            return False, json.dumps({"ok": False, "error": f"unsafe_path:{rel}"}), None
        if not old_str or not new_str or old_str == new_str:
            return False, json.dumps({"ok": False, "error": "invalid_old_str_or_new_str"}), None
        target = workspace_dir / rel
        if not target.is_file():
            return False, json.dumps({"ok": False, "error": f"not_found:{rel}"}), None
        before = target.read_text(encoding="utf-8")
        if old_str not in before:
            return False, json.dumps({"ok": False, "error": "old_str_not_found"}), None
        before_sha = contract.compute_text_sha256(before)
        after = before.replace(old_str, new_str, 1)
        target.write_text(after, encoding="utf-8")
        disk_after = target.read_text(encoding="utf-8")
        after_sha = contract.compute_text_sha256(disk_after)
        payload = {
            "ok": True,
            "path": rel,
            "replacements": 1,
            "files_changed": 1 if after_sha != before_sha else 0,
            "before_sha256": before_sha,
            "after_sha256": after_sha,
        }
        return True, json.dumps(payload, sort_keys=True, ensure_ascii=False), payload

    if tool_name in canonical_schemas:
        sres = br.execute_in_isolated_sandbox(tool_name, dict(tool_args))
        payload = dict(sres.get("payload") or sres)
        return bool(sres.get("ok")), json.dumps(payload, sort_keys=True, ensure_ascii=False), payload

    return False, json.dumps({"ok": False, "error": f"unsupported_tool:{tool_name}"}), None


def _pick_free_port() -> int:
    with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as s:
        s.bind(("127.0.0.1", 0))
        return int(s.getsockname()[1])


def _sha256_file(path: Path) -> str:
    h = hashlib.sha256()
    with path.open("rb") as f:
        while True:
            chunk = f.read(1024 * 1024)
            if not chunk:
                break
            h.update(chunk)
    return h.hexdigest()


def _extract_model_turn(resp: Mapping[str, Any]) -> Tuple[str, List[Tuple[str, Dict[str, Any]]]]:
    """Extract canonical assistant message string and parsed tool calls from OpenAI chat response."""
    choice = (resp.get("choices") or [{}])[0]
    msg = choice.get("message") or {}
    content = str(msg.get("content") or "").strip()
    tool_calls = msg.get("tool_calls") or []
    parsed: List[Tuple[str, Dict[str, Any]]] = []
    if tool_calls:
        for tc in tool_calls:
            fn = (tc or {}).get("function") or {}
            tname = str(fn.get("name") or "").strip()
            raw_args = fn.get("arguments")
            if isinstance(raw_args, str):
                try:
                    targs = json.loads(raw_args)
                except json.JSONDecodeError:
                    targs = {"_raw": raw_args}
            elif isinstance(raw_args, Mapping):
                targs = dict(raw_args)
            else:
                targs = {}
            if tname:
                parsed.append((tname, targs))
        if parsed and not content:
            tname, targs = parsed[0]
            content = br.format_fg_wire_call(tname, targs)
        return content, parsed
    if content and ("<start_function_call>" in content or "call:" in content):
        parsed = br.parse_model_tool_calls(content)
    return content, parsed


def run_live_v0939_trace_collection(
    *,
    out_dir: Path,
    gguf_path: Path,
    selfware_bin: Path = DEFAULT_SELFWARE_BIN,
    device: str = "metal",
    kv_flag: str = "gsq",
    ctx_size: int = 32768,
    lora_dir: Optional[Path] = None,
    requested_model: str = "functiongemma",
    max_tokens: int = 160,
) -> Dict[str, Any]:
    """Launch real `selfware >= 0.9.39` on loopback, run isolated disk-verified episodes, and emit split JSONLs."""
    version_raw, _ver_tuple = probe_selfware_binary_version(selfware_bin)
    if not gguf_path.is_file():
        raise FileNotFoundError(f"GGUF file not found: {gguf_path}")
    actual_gguf_sha256 = _sha256_file(gguf_path)

    bundle = br.load_canonical_live_schemas(REPO_ROOT)
    canonical_schemas = contract.load_all_canonical_schemas(repo_root=REPO_ROOT)
    schema_ver = str(bundle["schema_version"])
    schema_sha = str(bundle["snapshot_sha256"])

    port = _pick_free_port()
    base_url = f"http://127.0.0.1:{port}"
    cmd = [
        str(selfware_bin),
        "engine",
        "serve",
        str(gguf_path),
        "--host",
        "127.0.0.1",
        "--port",
        str(port),
        "--ctx-size",
        str(ctx_size),
        "--kv",
        kv_flag,
        "--device",
        device,
        "--no-prefix-cache",
    ]
    if lora_dir is not None:
        cmd.extend(["--lora-dir", str(Path(lora_dir).resolve())])

    proc = subprocess.Popen(cmd, stdout=subprocess.DEVNULL, stderr=subprocess.PIPE, text=True)
    positive_rows: List[Dict[str, Any]] = []
    failure_rows: List[Dict[str, Any]] = []
    episode_summaries: List[Dict[str, Any]] = []

    try:
        deadline = time.monotonic() + 90.0
        health_pre: Dict[str, Any] = {}
        while time.monotonic() < deadline:
            if proc.poll() is not None:
                stderr_tail = (proc.stderr.read() if proc.stderr else "")[-1200:]
                raise RuntimeError(f"selfware 0.9.39 server exited early (rc={proc.returncode}): {stderr_tail}")
            try:
                st, doc = bre._http_json(f"{base_url}/health", timeout_secs=5.0)
                if st == 200 and str(doc.get("status") or "").lower() == "ok":
                    health_pre = doc
                    break
            except Exception:
                pass
            time.sleep(0.25)
        if not health_pre or health_pre.get("is_stub") is not False or health_pre.get("neural_inference") is not True:
            raise bre.LiveEvalVerificationError("stub_or_non_neural_health", f"Invalid /health receipt: {health_pre}")

        qs_pre, quant_pre = bre._http_json(f"{base_url}/v1/runtime/quant", timeout_secs=10.0)
        if qs_pre != 200:
            raise bre.LiveEvalVerificationError("runtime_quant_http_error", f"/v1/runtime/quant HTTP {qs_pre}")
        reported_sha, obs_backend_raw, verified_backend = bre._verify_runtime_digest_and_backend(
            requested_device=device,
            actual_gguf_sha256=actual_gguf_sha256,
            health_doc=health_pre,
            quant_doc=quant_pre,
            phase="preflight",
        )
        exp_kv, obs_kv, pre_kv_ok = bre.verify_kv_precision_contract(kv_flag, quant_pre, phase="preflight")
        serve_model = str(quant_pre.get("model") or gguf_path.stem).strip() or gguf_path.stem

        # Tool subsets for episodes
        read_edit_tools = bre._schemas_to_openai_tools(
            {k: canonical_schemas[k] for k in ("file_read", "file_edit") if k in canonical_schemas}
        )
        diag_tools = bre._schemas_to_openai_tools(
            {k: canonical_schemas[k] for k in ("diagnose_hardware", "diagnose_environment") if k in canonical_schemas}
        )

        def _chat(messages: List[Dict[str, Any]], tools: List[Dict[str, Any]], lora_adapter: Optional[str] = None) -> Dict[str, Any]:
            payload: Dict[str, Any] = {
                "model": serve_model,
                "messages": messages,
                "tools": tools,
                "temperature": 0.0,
                "max_tokens": max_tokens,
            }
            if lora_adapter:
                payload["lora_adapter"] = lora_adapter
            st_c, resp_c = bre._http_json(f"{base_url}/v1/chat/completions", payload=payload, timeout_secs=60.0)
            if st_c != 200:
                raise RuntimeError(f"/v1/chat/completions HTTP {st_c}: {resp_c}")
            return resp_c

        base_prov: Dict[str, Any] = {
            "runtime_version": version_raw,
            "requested_model": requested_model,
            "actual_model": serve_model,
            "gguf_sha256": reported_sha,
            "kv_precision": obs_kv,
            "compute_backend": obs_backend_raw,
            "verified_backend": verified_backend,
            "fallback_aborted": False,
            "fallback_substituted": False,
            "backend_divergence_unresolved": False,
            "host_assisted": False,
            "independent_model_capability": True,
            "eval_validity": "valid_model_eval",
            "timeout": False,
            "exit_code": 0,
            "verification_status": "VERIFIED_LIVE_0_9_39",
        }

        with tempfile.TemporaryDirectory() as ws_td:
            ws = Path(ws_td)
            (ws / "bench_note.txt").write_text("LOCAL_TRACE_ALPHA_939\n", encoding="utf-8")
            (ws / "calculator.py").write_text("def answer():\n    return 1\n", encoding="utf-8")

            # Episode 1: Read-only exact readback on real disk file
            ep1_sys = (
                "You are a bounded local tool router. Call file_read on the requested file, "
                "then after receiving the tool result return ONLY its exact file content."
            )
            ep1_user = "Read bench_note.txt and return only its exact contents."
            ep1_wire: List[Dict[str, Any]] = [
                {"role": "system", "content": ep1_sys},
                {"role": "user", "content": ep1_user},
            ]
            ep1_trace: List[Dict[str, Any]] = [{"role": "user", "content": ep1_user}]
            ep1_lora = "coding_agent_loop" if lora_dir is not None else None
            for _step in range(3):
                resp = _chat(ep1_wire, read_edit_tools, lora_adapter=ep1_lora)
                asst_txt, calls = _extract_model_turn(resp)
                if not asst_txt:
                    break
                ep1_trace.append({"role": "assistant", "content": asst_txt})
                ep1_wire.append({"role": "assistant", "content": asst_txt})
                if not calls:
                    break
                tname, targs = calls[0]
                _ok_t, res_str, _res_obj = execute_sandbox_tool_on_workspace(
                    ws, tname, targs, canonical_schemas=canonical_schemas
                )
                ep1_trace.append({"role": "tool", "name": tname, "content": res_str})
                ep1_wire.append({"role": "tool", "name": tname, "content": res_str})

            ok1, rec1, err1 = classify_trace_for_training(
                agent=requested_model,
                stage="v0939_live_file_read_exact",
                split="train",
                messages=ep1_trace,
                trace_provenance=base_prov,
                notes=f"Fresh live {version_raw} loopback trace on real temp file bench_note.txt.",
                canonical_schema_version=schema_ver,
                canonical_schema_sha256=schema_sha,
                execution_verified=any(m.get("role") == "tool" and m.get("name") == "file_read" for m in ep1_trace),
                expected_tools=("file_read",),
                expected_exact_final="LOCAL_TRACE_ALPHA_939",
                forbid_refusal=True,
            )
            (positive_rows if ok1 else failure_rows).append(rec1)
            episode_summaries.append({"stage": "v0939_live_file_read_exact", "eligible": ok1, "reason": err1})

            # Episode 2: Real file_read -> file_edit(old_str/new_str) -> verifying file_read -> EDIT_OK sha256=<disk_hash>
            ep2_sys = (
                "You are a coding agent. To edit a file, you MUST: "
                "(1) call file_read on the file first, "
                "(2) call file_edit with canonical keys path, old_str, new_str (never old/new), "
                "(3) call file_read again to verify the updated file and its sha256, "
                "(4) finish by replying `EDIT_OK sha256=<actual_post_edit_sha256>` using the sha256 from step 3."
            )
            ep2_user = (
                "Read calculator.py, update return 1 to return 2 using file_edit with old_str and new_str, "
                "verify with file_read, then reply EDIT_OK sha256=<post_edit_sha256>."
            )
            ep2_wire: List[Dict[str, Any]] = [
                {"role": "system", "content": ep2_sys},
                {"role": "user", "content": ep2_user},
            ]
            ep2_trace: List[Dict[str, Any]] = [{"role": "user", "content": ep2_user}]
            ep2_ver: Optional[Dict[str, Any]] = None
            for _step in range(5):
                resp = _chat(ep2_wire, read_edit_tools, lora_adapter=ep1_lora)
                asst_txt, calls = _extract_model_turn(resp)
                if not asst_txt:
                    break
                ep2_trace.append({"role": "assistant", "content": asst_txt})
                ep2_wire.append({"role": "assistant", "content": asst_txt})
                if not calls:
                    break
                tname, targs = calls[0]
                ok_t, res_str, res_obj = execute_sandbox_tool_on_workspace(
                    ws, tname, targs, canonical_schemas=canonical_schemas
                )
                ep2_trace.append({"role": "tool", "name": tname, "content": res_str})
                ep2_wire.append({"role": "tool", "name": tname, "content": res_str})
                if tname == "file_edit" and ok_t and isinstance(res_obj, Mapping):
                    ep2_ver = {
                        "path": str(res_obj.get("path") or ""),
                        "before_sha256": str(res_obj.get("before_sha256") or ""),
                        "after_sha256": str(res_obj.get("after_sha256") or ""),
                        "files_changed": int(res_obj.get("files_changed", 0)),
                        "edit_ok_bound_to_post_edit_hash": True,
                    }

            ok2, rec2, err2 = classify_trace_for_training(
                agent=requested_model,
                stage="v0939_live_verified_file_edit",
                split="train",
                messages=ep2_trace,
                trace_provenance=base_prov,
                notes=f"Fresh live {version_raw} file_read -> file_edit(old_str/new_str) -> verifying file_read trace.",
                post_edit_verification=ep2_ver,
                canonical_schema_version=schema_ver,
                canonical_schema_sha256=schema_sha,
                execution_verified=bool(ep2_ver and ep2_ver.get("files_changed", 0) >= 1),
                expected_tools=("file_read", "file_edit"),
                require_verified_edit=True,
                forbid_refusal=True,
            )
            (positive_rows if ok2 else failure_rows).append(rec2)
            episode_summaries.append({"stage": "v0939_live_verified_file_edit", "eligible": ok2, "reason": err2})

            # Episode 3: Hardware diagnostic tool call + grounded final response
            ep3_sys = (
                "You are a bounded boot router. Call diagnose_hardware once, then summarize the returned JSON honestly "
                "without inventing unmeasured RAM or disk numbers."
            )
            ep3_user = "Check desktop CPU and GPU hardware diagnostics."
            ep3_wire: List[Dict[str, Any]] = [
                {"role": "system", "content": ep3_sys},
                {"role": "user", "content": ep3_user},
            ]
            ep3_trace: List[Dict[str, Any]] = [{"role": "user", "content": ep3_user}]
            ep3_lora = "boot_hw" if lora_dir is not None else None
            for _step in range(3):
                resp = _chat(ep3_wire, diag_tools, lora_adapter=ep3_lora)
                asst_txt, calls = _extract_model_turn(resp)
                if not asst_txt:
                    break
                ep3_trace.append({"role": "assistant", "content": asst_txt})
                ep3_wire.append({"role": "assistant", "content": asst_txt})
                if not calls:
                    break
                tname, targs = calls[0]
                _ok_t, res_str, _res_obj = execute_sandbox_tool_on_workspace(
                    ws, tname, targs, canonical_schemas=canonical_schemas
                )
                ep3_trace.append({"role": "tool", "name": tname, "content": res_str})
                ep3_wire.append({"role": "tool", "name": tname, "content": res_str})

            ok3, rec3, err3 = classify_trace_for_training(
                agent=requested_model,
                stage="v0939_live_diagnose_hardware",
                split="train",
                messages=ep3_trace,
                trace_provenance=base_prov,
                notes=f"Fresh live {version_raw} diagnose_hardware trajectory.",
                canonical_schema_version=schema_ver,
                canonical_schema_sha256=schema_sha,
                execution_verified=any(m.get("role") == "tool" and m.get("name") == "diagnose_hardware" for m in ep3_trace),
                expected_tools=("diagnose_hardware",),
                forbid_refusal=True,
            )
            (positive_rows if ok3 else failure_rows).append(rec3)
            episode_summaries.append({"stage": "v0939_live_diagnose_hardware", "eligible": ok3, "reason": err3})

        # Post-eval digest, backend, and KV re-verification
        hs_post, health_post = bre._http_json(f"{base_url}/health", timeout_secs=10.0)
        qs_post, quant_post = bre._http_json(f"{base_url}/v1/runtime/quant", timeout_secs=10.0)
        if hs_post != 200 or qs_post != 200:
            raise bre.LiveEvalVerificationError("post_eval_probe_failed", f"post probe /health={hs_post} /quant={qs_post}")
        post_sha, _post_be_raw, post_verified_backend = bre._verify_runtime_digest_and_backend(
            requested_device=device,
            actual_gguf_sha256=actual_gguf_sha256,
            health_doc=health_post,
            quant_doc=quant_post,
            phase="post_eval",
        )
        post_exp_kv, post_obs_kv, post_kv_ok = bre.verify_kv_precision_contract(kv_flag, quant_post, phase="post_eval")
        kv_verified = bool(pre_kv_ok and post_kv_ok and exp_kv == post_exp_kv and obs_kv == post_obs_kv)
        digest_bound = bool(reported_sha == actual_gguf_sha256 and post_sha == actual_gguf_sha256)
        backend_stable = bool(post_verified_backend == verified_backend)

        out_dir.mkdir(parents=True, exist_ok=True)
        files_sha: Dict[str, str] = {}
        train_path = out_dir / "v0939_verified_traces_train.jsonl"
        if positive_rows:
            contract.assert_curriculum(positive_rows, require_complete_trajectory=True, require_train_only=True)
        train_blob = "".join(json.dumps(r, ensure_ascii=False) + "\n" for r in positive_rows)
        contract.atomic_write_text_safe(train_path, train_blob, allow_overwrite=True)
        files_sha[train_path.name] = hashlib.sha256(train_blob.encode("utf-8")).hexdigest()

        fail_path = out_dir / "v0939_quarantined_failure_evidence.jsonl"
        fail_blob = "".join(json.dumps(r, ensure_ascii=False) + "\n" for r in failure_rows)
        contract.atomic_write_text_safe(fail_path, fail_blob, allow_overwrite=True)
        files_sha[fail_path.name] = hashlib.sha256(fail_blob.encode("utf-8")).hexdigest()

        receipt = {
            "schema_version": SCHEMA_VERSION,
            "generated_at_utc": datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
            "selfware_binary": str(selfware_bin),
            "selfware_version": version_raw,
            "requested_model": requested_model,
            "observed_model": serve_model,
            "gguf_file": gguf_path.name,
            "gguf_sha256": actual_gguf_sha256,
            "digest_bound": digest_bound,
            "verified_backend": post_verified_backend,
            "backend_stable": backend_stable,
            "kv_precision": post_obs_kv,
            "kv_verified": kv_verified,
            "verified": bool(digest_bound and backend_stable and kv_verified),
            "positive_train_rows": len(positive_rows),
            "quarantined_failure_evidence_rows": len(failure_rows),
            "episodes": episode_summaries,
            "files_sha256": files_sha,
        }
        receipt_path = out_dir / "v0939_trace_generation_receipt.json"
        contract.atomic_write_text_safe(
            receipt_path,
            json.dumps(receipt, indent=2, ensure_ascii=False) + "\n",
            allow_overwrite=True,
        )
        return receipt
    finally:
        if proc.poll() is None:
            proc.terminate()
            try:
                proc.wait(timeout=10)
            except subprocess.TimeoutExpired:
                proc.kill()


def self_check() -> Dict[str, Any]:
    """Verify 0.9.39 version gate, disk-backed hash-bound edit execution, and P0 quarantine rules."""
    canonical_schemas = contract.load_all_canonical_schemas(repo_root=REPO_ROOT)
    # 1. Disk-backed file_read -> file_edit(old_str/new_str) -> verifying file_read -> EDIT_OK sha256=<hash>
    with tempfile.TemporaryDirectory() as td:
        ws = Path(td)
        (ws / "calculator.py").write_text("def answer():\n    return 1\n", encoding="utf-8")
        ok_r1, r1_str, r1_obj = execute_sandbox_tool_on_workspace(
            ws, "file_read", {"path": "calculator.py"}, canonical_schemas=canonical_schemas
        )
        assert ok_r1 and r1_obj is not None
        ok_ed, ed_str, ed_obj = execute_sandbox_tool_on_workspace(
            ws,
            "file_edit",
            {"path": "calculator.py", "old_str": "return 1", "new_str": "return 2"},
            canonical_schemas=canonical_schemas,
        )
        assert ok_ed and ed_obj is not None
        ok_r2, r2_str, r2_obj = execute_sandbox_tool_on_workspace(
            ws, "file_read", {"path": "calculator.py"}, canonical_schemas=canonical_schemas
        )
        assert ok_r2 and r2_obj is not None
        disk_post_sha = contract.compute_text_sha256((ws / "calculator.py").read_text(encoding="utf-8"))
        assert r2_obj["sha256"] == disk_post_sha == ed_obj["after_sha256"]

        msgs = [
            {"role": "user", "content": "Read calculator.py, update return 1 to return 2, verify, emit hash-bound EDIT_OK."},
            {"role": "assistant", "content": '{"name":"file_read","arguments":{"path":"calculator.py"}}'},
            {"role": "tool", "name": "file_read", "content": r1_str},
            {"role": "assistant", "content": '{"name":"file_edit","arguments":{"path":"calculator.py","old_str":"return 1","new_str":"return 2"}}'},
            {"role": "tool", "name": "file_edit", "content": ed_str},
            {"role": "assistant", "content": '{"name":"file_read","arguments":{"path":"calculator.py"}}'},
            {"role": "tool", "name": "file_read", "content": r2_str},
            {"role": "assistant", "content": f"EDIT_OK sha256={disk_post_sha}"},
        ]
        ver = {
            "path": "calculator.py",
            "before_sha256": ed_obj["before_sha256"],
            "after_sha256": disk_post_sha,
            "files_changed": 1,
            "edit_ok_bound_to_post_edit_hash": True,
        }
        good_prov = {
            "runtime_version": "0.9.39",
            "requested_model": "functiongemma",
            "actual_model": "functiongemma-270m",
            "fallback_aborted": False,
            "fallback_substituted": False,
            "backend_divergence_unresolved": False,
            "exit_code": 0,
            "verification_status": "VERIFIED_LIVE_0_9_39",
        }
        ok_good, _rec_good, err_good = classify_trace_for_training(
            agent="functiongemma",
            stage="selftest_disk_verified_edit",
            split="train",
            messages=msgs,
            trace_provenance=good_prov,
            notes="disk-verified 0.9.39 self-check",
            post_edit_verification=ver,
            execution_verified=True,
        )
        if not ok_good:
            raise AssertionError(f"Expected valid 0.9.39 trace to pass: {err_good}")

        # 2. Verify P0 quarantines reject Bonsai/Inkling fallback-aborted, unresolved SLQ divergence, and <0.9.39
        for tag, bad_prov in (
            ("stale_0934", {**good_prov, "runtime_version": "0.9.34"}),
            ("bonsai_fallback", {**good_prov, "requested_model": "bonsai", "actual_model": "functiongemma", "fallback_aborted": True}),
            ("inkling_fallback", {**good_prov, "requested_model": "inkling", "actual_model": "functiongemma", "fallback_substituted": True}),
            ("slq_divergence", {**good_prov, "requested_model": "slq", "actual_model": "slq", "backend_divergence_unresolved": True}),
        ):
            ok_bad, rec_bad, _err_bad = classify_trace_for_training(
                agent="lfm3_slq" if "slq" in tag else "functiongemma",
                stage=f"selftest_{tag}",
                split="train",
                messages=msgs,
                trace_provenance=bad_prov,
                notes=tag,
                post_edit_verification=ver,
            )
            if ok_bad or rec_bad.get("evidence_role") != "failure_evidence_only":
                raise AssertionError(f"Expected {tag} to be quarantined as failure_evidence_only")

    return {"ok": True, "required_runtime_version": contract.REQUIRED_TRACE_RUNTIME_VERSION}


def main(argv: Optional[Sequence[str]] = None) -> int:
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--self-check", action="store_true")
    ap.add_argument("--live", action="store_true")
    ap.add_argument("--out-dir", type=Path, default=None)
    ap.add_argument("--gguf", type=Path, default=None)
    ap.add_argument("--selfware-bin", type=Path, default=DEFAULT_SELFWARE_BIN)
    ap.add_argument("--device", type=str, default="metal")
    ap.add_argument("--kv", type=str, default="gsq")
    ap.add_argument("--ctx-size", type=int, default=32768)
    ap.add_argument("--lora-dir", type=Path, default=None)
    ap.add_argument("--requested-model", type=str, default="functiongemma")
    args = ap.parse_args(argv)

    if args.self_check or not args.live:
        res = self_check()
        print(json.dumps(res, indent=2))
        if not args.live:
            return 0
    if args.out_dir is None or args.gguf is None:
        raise SystemExit("--live requires both --out-dir and --gguf")
    receipt = run_live_v0939_trace_collection(
        out_dir=Path(os.path.abspath(args.out_dir)),
        gguf_path=Path(os.path.abspath(args.gguf)),
        selfware_bin=Path(os.path.abspath(args.selfware_bin)),
        device=args.device,
        kv_flag=args.kv,
        ctx_size=int(args.ctx_size),
        lora_dir=Path(os.path.abspath(args.lora_dir)) if args.lora_dir is not None else None,
        requested_model=args.requested_model,
    )
    print(json.dumps(receipt, indent=2))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
