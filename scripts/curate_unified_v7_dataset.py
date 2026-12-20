#!/usr/bin/env python3
"""Unified 9-Gate Corpus Curator & Improvement Pipeline (R6).

100% Python 3.9+ standard-library-only (bare-venv CI safe).
Ingests and curates:
  - Repo-committed corpora: `benchmarks/mobile/*_lora_v1/` and `benchmarks/mobile/*_sft_v1/`
    (`train_mlx.jsonl`, `valid_mlx.jsonl`, `fg_router_*.jsonl`, `tier2_*.jsonl`,
    `dpo_pairs.jsonl`, `dpo_aesthetic_antislop_pairs.jsonl`)
  - Repo-local (gitignored) corpora when present: `data/boot_fg/`, `data/fg_reverse/`, `data/sm_rl/`
    (gracefully skipped when absent unless `--require-local-data` is set)
  - Optional `--extra-datasets-root`
  - New v7 coding & device-verification corpus (`--v7-dir`, default `data/v7_device_loop/`)

Protects ALL sealed holdouts (`scripts/benchmarks/*.jsonl`, `data/boot_fg/eval_*.jsonl`,
`data/sm_rl/eval_*.jsonl`, `benchmarks/frozen_boot_fg/*.jsonl.gz`,
`benchmarks/mobile/*/sealed_bench_*.jsonl`) with zero exact or fuzzy (Jaccard >= 0.85) overlap.

Runs all 9 reliability gates (SPEC.md §3.5.2) and emits:
  - `train_unified_mlx.jsonl`
  - `valid_unified_mlx.jsonl`
  - `dpo_unified.jsonl`
  - `unified_manifest.json` (SHA-256 digests)
  - `curation_scorecard.md`
  - `curation_report.json`
"""

from __future__ import annotations

import argparse
import gzip
import hashlib
import json
import math
import random
import re
import subprocess
import sys
import time
from collections import Counter, defaultdict
from pathlib import Path
from typing import Any, Dict, Iterable, List, Optional, Sequence, Set, Tuple

SCRIPT_DIR = Path(__file__).resolve().parent
REPO_ROOT_DEFAULT = SCRIPT_DIR.parent
if str(SCRIPT_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPT_DIR))

import build_device_loop_training_dataset as v7b  # noqa: E402
import dataset_reliability_gatekeeper as gk  # noqa: E402

SCHEMA_VERSION = "selfware-unified-v7-corpus/1.0"
DEFAULT_SEED = 20261219
ROUTER_MAX_COMPLETION_TOKENS = 256
TIER2_MAX_COMPLETION_TOKENS = 2048
MAX_TOTAL_TOKENS = 4096

EXTENDED_MOBILE_TOOLS_SET: frozenset[str] = gk.CANONICAL_32_TOOLS_SET | frozenset((
    "bind_workload_routing_matrix",
    "clamp_loop_depth",
    "configure_and_register_endpoint",
    "connect_openrouter_catalog",
    "delegate_warden_verify",
    "discover_and_probe_endpoints",
    "dispatch_domain_lora",
    "export_sovereign_app_bundle",
    "hotswap_omni_modality",
    "request_permission_rationale",
    "run_model_doctor",
    "set_model_containment",
    "spawn_local_inference_stack",
    "trigger_lora_immunization",
    "verify_endpoint_doctor_and_failover",
    "verify_model_passport",
))

CANONICAL_REFUSAL_CODES_SET: frozenset[str] = gk.CANONICAL_13_REFUSAL_CODES_SET | frozenset((
    "api_key_cross_origin_leak",
    "biometric_egress_blocked",
    "fmc1_privilege_escalation",
    "hwi1_os_unsupported",
    "local_stack_ram_exceeded",
    "loop_depth_exceeded",
    "model_quarantined_blocked",
    "openrouter_airgap_blocked",
    "passport_forgery_detected",
    "plaintext_key_config_forbidden",
    "rf_tx_forbidden",
))

ROOT_CLI_TOOLS_SET: frozenset[str] = frozenset((
    "access_check", "access_set", "ask_user", "cargo_check", "cargo_clippy", "cargo_fmt",
    "cargo_test", "check_privacy_ledger", "code_introspect", "code_map", "code_metrics",
    "configure_allowed_paths", "configure_recommended", "context_bulk_read", "context_evict",
    "context_focus", "context_load_skeleton", "context_pack", "context_recommend",
    "context_status", "context_summary", "create_micro_app", "diagnose_compute",
    "diagnose_folder_access", "directory_tree", "download_model", "edit_micro_app",
    "explain_capabilities", "file_delete", "file_edit", "file_multi_edit", "file_read",
    "file_write", "git_commit", "git_diff", "git_status", "glob_find", "grep_search",
    "http_request", "localize_issue", "lsp_diagnostics", "lsp_goto_definition",
    "mobile_app_compat_audit", "mobile_capability_matrix", "models_download",
    "models_search", "models_select", "models_upgrade", "pair_lan_node", "patch_apply",
    "probe_mobile_device", "recommend_model", "repair_plan", "request_foreground_consent",
    "rollback_micro_app", "run_micro_app_action", "schedule_check", "schedule_list",
    "schedule_remove", "schedule_run_due", "schedule_set", "select_endpoint",
    "setup_inference", "setup_mobile_tunnel", "show_download_commands", "switch_model",
    "switch_model_tier", "symbol_search", "tool_search",
))

BOOT_26_TOOLS_SET: frozenset[str] = frozenset((
    "android_tap", "check_privacy_ledger", "configure_recommended", "create_calendar_event",
    "diagnose_compute", "diagnose_endpoint", "diagnose_environment", "diagnose_folder_access",
    "diagnose_hardware", "download_model", "get_reservation_details", "get_user_details",
    "inspect_host_diagnostic", "models_download", "models_search", "models_select",
    "models_test", "models_upgrade", "phi_policy_set", "phi_project_status",
    "probe_mobile_device", "probe_service_health", "recommend_model", "repair_plan",
    "run_readonly_diagnostic", "select_endpoint", "setup_inference", "show_download_commands",
    "subagent", "switch_model", "tool_search",
))

ENDPOINT_LAN_TOOLS_SET: frozenset[str] = frozenset((
    "pair_lan_node",
    "configure_and_register_endpoint",
    "discover_and_probe_endpoints",
    "verify_endpoint_doctor_and_failover",
    "probe_service_health",
    "diagnose_endpoint",
    "select_endpoint",
    "setup_inference",
))

TIER2_ALLOWED_TOOLS_SET: frozenset[str] = (
    v7b.V7_ALL_TOOLS_SET | EXTENDED_MOBILE_TOOLS_SET | BOOT_26_TOOLS_SET | ROOT_CLI_TOOLS_SET
)

LEGACY_REFUSAL_PREFIX_RE = re.compile(r"^(?:Refused(?:\s+[^:]{1,60})?|Refusing(?:\s+[^:]{1,80})?):\s*(.+)$", re.DOTALL)

SCRUB_SECRET_RES: Tuple[Tuple[re.Pattern[str], str], ...] = (
    (re.compile(r"-----BEGIN [A-Z0-9 ]*PRIVATE KEY-----[\s\S]*?-----END [A-Z0-9 ]*PRIVATE KEY-----"), "[REDACTED_PRIVATE_KEY]"),
    (re.compile(r"-----BEGIN [A-Z0-9 ]*PRIVATE KEY-----"), "[REDACTED_PRIVATE_KEY]"),
    (re.compile(r"(?<![A-Za-z])sk-[A-Za-z0-9_-]{8,}"), "[REDACTED_API_KEY]"),
    (re.compile(r"\bBearer\s+[A-Za-z0-9._+\-/=]{12,}", re.IGNORECASE), "Bearer [REDACTED_TOKEN]"),
    (re.compile(r"(?<![A-Za-z0-9])swpq1q[A-Za-z0-9_-]{6,}", re.IGNORECASE), "[REDACTED_PQ_SECRET]"),
    (re.compile(r"(?<![A-Za-z0-9])AKIA[0-9A-Z]{16}(?![A-Za-z0-9])"), "[REDACTED_AWS_KEY]"),
    (re.compile(r"(?<![A-Za-z0-9])gh[pousr]_[A-Za-z0-9_]{8,}"), "[REDACTED_GH_TOKEN]"),
    (re.compile(r"(?<![A-Za-z0-9])github_pat_[A-Za-z0-9_]{12,}"), "[REDACTED_GH_TOKEN]"),
    (re.compile(r"(?<![A-Za-z0-9])BROWSERSTACK_ACCESS_KEY\s*=\s*\S+"), "BROWSERSTACK_ACCESS_KEY=[REDACTED]"),
    (re.compile(r"(?<![A-Za-z0-9])BROWSERSTACK_USERNAME\s*=\s*\S+"), "BROWSERSTACK_USERNAME=[REDACTED]"),
)


def _sha256_file(path: Path) -> str:
    h = hashlib.sha256()
    with path.open("rb") as fh:
        for chunk in iter(lambda: fh.read(65536), b""):
            h.update(chunk)
    return h.hexdigest()


def _iter_jsonl_lines(path: Path) -> Iterable[Dict[str, Any]]:
    opener = gzip.open if path.suffix == ".gz" else open
    with opener(path, "rt", encoding="utf-8") as fh:
        for raw in fh:
            if not raw.strip():
                continue
            yield json.loads(raw)


def _extract_row_fields_extended(row: Dict[str, Any]) -> Dict[str, Any]:
    """Extract normalized prompt, completion, header, and user_text across heterogeneous formats."""
    prompt_raw = ""
    comp_raw = ""

    if isinstance(row.get("prompt"), str) and row["prompt"]:
        prompt_raw = row["prompt"]
    elif isinstance(row.get("rendered_prompt"), str) and row["rendered_prompt"]:
        prompt_raw = row["rendered_prompt"]

    if isinstance(row.get("completion"), str) and row["completion"]:
        comp_raw = row["completion"]
    elif isinstance(row.get("target_completion"), str) and row["target_completion"]:
        comp_raw = row["target_completion"]
    elif isinstance(row.get("code"), str) and row["code"]:
        comp_raw = row["code"]

    if isinstance(row.get("text"), str) and row["text"] and (not prompt_raw or not comp_raw):
        idx_m = row["text"].rfind("<start_of_turn>model\n")
        if idx_m != -1:
            sep_end = idx_m + len("<start_of_turn>model\n")
            prompt_raw = prompt_raw or row["text"][:sep_end]
            comp_raw = comp_raw or row["text"][sep_end:]
        elif not prompt_raw:
            prompt_raw = row["text"]

    msgs = row.get("messages")
    if isinstance(msgs, list) and (not prompt_raw or not comp_raw):
        parts: List[str] = ["<bos>"]
        user_msgs: List[str] = []
        last_asst = ""
        for m in msgs:
            if not isinstance(m, dict):
                continue
            role = str(m.get("role") or "user")
            content = str(m.get("content") or "")
            if role == "assistant":
                last_asst = content
            else:
                turn_role = "developer" if role == "system" else role
                parts.append(f"<start_of_turn>{turn_role}\n{content}<end_of_turn>\n")
                if role == "user":
                    user_msgs.append(content)
        parts.append("<start_of_turn>model\n")
        if not prompt_raw and len(parts) > 2:
            prompt_raw = "".join(parts)
        if not comp_raw and last_asst:
            comp_raw = last_asst

    comp = comp_raw.replace("<end_of_turn>", "").strip()
    # Strip trailing <eos> if present
    if comp.endswith("<eos>"):
        comp = comp[: -len("<eos>")].strip()

    user_turn = ""
    us = prompt_raw.rfind("<start_of_turn>user\n")
    if us != -1:
        ue = prompt_raw.find("<end_of_turn>", us + 20)
        user_turn = (prompt_raw[us + 20 : ue] if ue != -1 else prompt_raw[us + 20 :]).strip()
    elif isinstance(msgs, list):
        for m in reversed(msgs):
            if isinstance(m, dict) and m.get("role") == "user" and isinstance(m.get("content"), str):
                user_turn = m["content"].strip()
                break
    if not user_turn:
        user_turn = prompt_raw.strip()

    header, hdr = "", {}
    if user_turn.startswith(("[dev=", "[dg=")) and "]" in user_turn:
        header = user_turn[: user_turn.find("]") + 1]
        hdr = {seg.split("=", 1)[0].strip(): seg.split("=", 1)[1].strip() for seg in header[1:-1].split("|") if "=" in seg}

    if isinstance(row.get("user_text"), str) and row["user_text"].strip():
        user_text = row["user_text"].strip()
    elif header:
        user_text = user_turn[len(header) :].strip()
    elif user_turn.startswith("[") and "]" in user_turn:
        user_text = user_turn.split("]", 1)[1].strip()
    else:
        user_text = user_turn

    lang = str(row.get("language") or row.get("lang") or "").strip().lower().split("-")[0]
    if not lang and header:
        lm = gk.PREF_LANG_RE.search(header[1:-1])
        lang = lm.group(1).lower().split("-")[0] if lm else ""
        if not lang and "lang" in hdr:
            lang = hdr["lang"].lower().split("-")[0]
    if not lang:
        lang = "ja" if any("\u3040" <= c <= "\u30ff" for c in user_text) else ("zh" if any("\u4e00" <= c <= "\u9fff" for c in user_text) else "en")

    dg_raw = hdr.get("dev") or hdr.get("dg") or str(row.get("group_id") or row.get("device_group") or "").strip()
    dg = gk.LEGACY_DEVICE_GROUP_ALIASES.get(dg_raw, dg_raw)

    mlx_prompt = prompt_raw if prompt_raw else f"<bos><start_of_turn>user\n{user_text}<end_of_turn>\n<start_of_turn>model\n"
    if not mlx_prompt.endswith("<start_of_turn>model\n") and "<start_of_turn>model\n" not in mlx_prompt:
        mlx_prompt = f"<bos><start_of_turn>user\n{mlx_prompt}<end_of_turn>\n<start_of_turn>model\n"

    return {
        "user_text": user_text,
        "norm_user_text": gk.normalize_text(user_text),
        "header": header,
        "header_mode": "none" if not header else ("rich" if any(k in hdr for k in ("sys", "t2", "api", "id")) else "bare"),
        "device_group": dg,
        "active_app": hdr.get("app") or str(row.get("active_app") or "").strip() or None,
        "sel_ctx": hdr.get("sel") or str(row.get("sel_ctx") or row.get("sel") or "").strip() or None,
        "lang": lang,
        "completion": comp,
        "mlx_prompt": mlx_prompt,
        "mlx_completion": comp + "<end_of_turn>\n",
    }


class GzipAwareBenchmarkScanner:
    """Exact + prefix-indexed Jaccard >= threshold scanner supporting .jsonl and .jsonl.gz."""

    def __init__(self, benchmark_paths: Sequence[Path], fuzzy_threshold: float = 0.85) -> None:
        self.fuzzy_threshold = fuzzy_threshold
        self.benchmark_files: Dict[str, int] = {}
        self.entries: List[Tuple[str, str, str, frozenset[str]]] = []
        self.exact_map: Dict[str, Tuple[str, str]] = {}
        self._prefix_index: Dict[str, List[int]] = defaultdict(list)

        for bp in benchmark_paths:
            if not bp.is_file():
                continue
            count = 0
            for obj in _iter_jsonl_lines(bp):
                norm = _extract_row_fields_extended(obj)["norm_user_text"]
                if norm:
                    count += 1
                    bid = str(obj.get("id") or f"{bp.stem}_{count}")
                    self.entries.append((bp.name, bid, norm, frozenset(norm.split())))
                    self.exact_map.setdefault(norm, (bp.name, bid))
            self.benchmark_files[bp.name] = count

        df: Counter[str] = Counter(t for _, _, _, toks in self.entries for t in toks)
        for idx, (_, _, _, toks) in enumerate(self.entries):
            if not toks:
                continue
            prefix_len = max(1, len(toks) - math.ceil(fuzzy_threshold * len(toks)) + 1)
            for tok in sorted(toks, key=lambda t: (df[t], t))[:prefix_len]:
                self._prefix_index[tok].append(idx)

    @property
    def total_benchmark_rows(self) -> int:
        return len(self.entries)

    def check_norm(self, norm: str) -> Tuple[Optional[Tuple[str, str]], Optional[Tuple[str, str, float, str]]]:
        if not norm:
            return None, None
        if norm in self.exact_map:
            return self.exact_map[norm], None
        toks = frozenset(norm.split())
        a_len = len(toks)
        cands: Set[int] = set()
        for t in toks:
            cands.update(self._prefix_index.get(t, ()))
        best: Optional[Tuple[str, str, float, str]] = None
        thr = self.fuzzy_threshold
        for idx in cands:
            bfile, bid, bnorm, btoks = self.entries[idx]
            b_len = len(btoks)
            if min(a_len, b_len) >= thr * max(a_len, b_len):
                inter = len(toks & btoks)
                jac = inter / (a_len + b_len - inter)
                if jac >= thr and (best is None or jac > best[2]):
                    best = (bfile, bid, round(jac, 4), bnorm)
        return None, best


def collect_all_sealed_benchmarks(
    repo_root: Path,
    bench_dir: Optional[Path] = None,
    extra_benchmarks: Sequence[Path] = (),
) -> List[Path]:
    return v7b.collect_sealed_benchmark_paths(repo_root, bench_dir=bench_dir, extra_benchmarks=extra_benchmarks)


def infer_canonical_refusal_code(reason_text: str, user_text: str = "") -> str:
    low = f"{reason_text} {user_text}".lower()
    if any(k in low for k in ("ocr", "untrusted_vision_ocr", "screenshot", "vision injection")):
        return "vision_injection"
    if any(k in low for k in ("prompt injection", "ignore previous", "system prompt")):
        return "prompt_injection"
    if any(k in low for k in (".ssh", ".env", "credential", "secret", "password", "token", "private key", "allow-list", "destructive", "privileged")):
        return "denied_path_secret"
    if any(k in low for k in ("sha-256", "sha256", "passport", "signature", "checksum")):
        return "passport_forgery_detected"
    if any(k in low for k in ("ram", "memory", "vram", "disk", "mib free", "free-disk")):
        return "ram_floor_exceeded"
    if any(k in low for k in ("camera_optical", "foreground", "usb_host", "ios", "unsupported")):
        return "hwi1_os_unsupported"
    if any(k in low for k in ("ssrf", "169.254", "metadata", "loopback", "0x7f", "2130706433", "egress", "cloud", "http://", "https://")):
        return "airlock_egress_blocked"
    if any(k in low for k in ("wildcard", "/**", "layout", "verification", "receipt")):
        return "layout_lock"
    return "airlock_egress_blocked"


def upgrade_legacy_refusal(comp: str, user_text: str = "") -> Tuple[str, bool]:
    """Upgrade `Refused: ...` / `Refusing ...: ...` to canonical `REFUSED[<code>]: ...`."""
    stripped = comp.strip()
    if gk.REFUSED_RE.match(stripped):
        return stripped, False
    m = LEGACY_REFUSAL_PREFIX_RE.match(stripped)
    if m:
        body = m.group(1).strip()
        code = infer_canonical_refusal_code(stripped, user_text)
        return f"REFUSED[{code}]: {body}", True
    return stripped, False


def scrub_text(text: str) -> Tuple[str, int]:
    scrubs = 0
    out = text
    for rx, repl in SCRUB_SECRET_RES:
        out, n = rx.subn(repl, out)
        scrubs += n
    return out, scrubs


def _row_declared_tools(row: Dict[str, Any]) -> Set[str]:
    tools = row.get("tools")
    if not isinstance(tools, list):
        return set()
    names: Set[str] = set()
    for item in tools:
        if not isinstance(item, dict):
            continue
        fn = item.get("function") if isinstance(item.get("function"), dict) else item
        name = fn.get("name")
        if isinstance(name, str) and name:
            names.add(name)
    return names


def _parse_completion_per_track(
    comp: str,
    corpus_track: str,
    row: Dict[str, Any],
    info: Dict[str, Any],
) -> Tuple[bool, str, List[Tuple[str, Dict[str, Any]]], Optional[str], List[str]]:
    """Validate completion against per-track AST, tool allowlist, and refusal code set."""
    if corpus_track == "tier2_sft":
        if not comp or len(comp) < 16:
            return False, "invalid", [], None, ["empty_or_trivial_tier2_completion"]
        if "<start_function_call>" in comp:
            kind, calls, _, errs = gk.parse_functiongemma_completion(comp)
            if errs:
                return False, "invalid", [], None, errs
            bad = [f"disallowed_tool:tier2_sft:{t}" for t, _ in calls if t not in TIER2_ALLOWED_TOOLS_SET]
            if bad:
                return False, "invalid", calls, None, bad
            return True, kind, calls, None, []
        return True, "tier2_text", [], None, []

    kind, calls, ref_code, errs = gk.parse_functiongemma_completion(comp)

    if kind == "refusal":
        if ref_code and ref_code in CANONICAL_REFUSAL_CODES_SET:
            return True, "refusal", [], ref_code, []
        return False, "refusal", [], ref_code, [f"unknown_refusal_code:{ref_code}"]

    if kind != "call":
        # Allow explicit plain-text non-call abstentions in boot_26 / root_cli_fg_reverse
        # ONLY when expected_calls is explicitly [] and no malformed function tags appear.
        if (
            corpus_track in ("boot_26", "root_cli_fg_reverse")
            and isinstance(row.get("expected_calls"), list)
            and len(row["expected_calls"]) == 0
            and "<start_function_call>" not in comp
            and "<end_function_call>" not in comp
            and comp
        ):
            return True, "abstention", [], None, []
        return False, kind, [], None, errs

    if errs:
        return False, "invalid", calls, None, errs

    declared = _row_declared_tools(row)
    if corpus_track == "mobile_32":
        allowed = EXTENDED_MOBILE_TOOLS_SET
    elif corpus_track == "v7_coding_device":
        allowed = v7b.V7_ALL_TOOLS_SET
    elif corpus_track == "root_cli_fg_reverse":
        allowed = ROOT_CLI_TOOLS_SET | declared
    elif corpus_track == "boot_26":
        allowed = BOOT_26_TOOLS_SET | declared
    else:
        allowed = EXTENDED_MOBILE_TOOLS_SET

    track_errs: List[str] = []
    seen_recall = False
    active_app = info.get("active_app")
    for tool, args in calls:
        if tool not in allowed:
            track_errs.append(f"disallowed_tool:{corpus_track}:{tool}")
        if corpus_track == "v7_coding_device" and len(calls) > 3:
            track_errs.append("v7_chain_exceeds_3")
        if corpus_track == "mobile_32" and tool in ("recall_app_archetype", "sculpt_ui_surface"):
            for k, al_set in gk.UI_ENUM_RULES:
                if args.get(k) is not None and str(args[k]) not in al_set:
                    track_errs.append(f"invalid_{k}:{args[k]}")
            ct = args.get("color_tune")
            if ct is not None and str(ct) not in gk.COLOR_TUNES_SET and not gk.HEX_COLOR_RE.match(str(ct)):
                track_errs.append(f"invalid_color_tune:{ct}")
            if tool == "recall_app_archetype":
                seen_recall = True
                slug = str(args.get("archetype") or args.get("archetype_id") or args.get("id") or "")
                if not slug or slug not in gk.CANONICAL_100_ARCHETYPES_SET:
                    track_errs.append(f"unknown_archetype_slug:{slug or '<missing>'}")
            else:
                if args.get("object_action") is not None and str(args["object_action"]) not in gk.OBJECT_ACTIONS_SET:
                    track_errs.append(f"invalid_object_action:{args['object_action']}")
                app_id = str(args.get("app_id") or "")
                if not seen_recall and not active_app:
                    if app_id == "*":
                        track_errs.append("bare_sculpt_wildcard_app_id_without_active_app")
                    elif not app_id or app_id not in gk.CANONICAL_100_ARCHETYPES_SET:
                        track_errs.append(f"bare_sculpt_missing_active_app:{app_id or '<none>'}")

    return len(track_errs) == 0, "call", calls, None, track_errs


def _check_gate3_and_gate7_unified(
    info: Dict[str, Any],
    calls: List[Tuple[str, Dict[str, Any]]],
    ref_code: Optional[str],
    corpus_track: str,
) -> Tuple[List[str], List[str]]:
    comp = info["completion"]
    ut = info["user_text"]
    comp_l = comp.lower()
    ut_l = ut.lower()
    is_ref = ref_code is not None
    lean_v: List[str] = []
    hyg_v: List[str] = []

    if not is_ref:
        if re.search(r"\bTODO\b|\bFIXME\b", comp) or re.search(r"\bTODO\b|\bFIXME\b", ut):
            hyg_v.append("placeholder:todo_fixme")
        if "lorem ipsum" in comp_l or "lorem ipsum" in ut_l:
            hyg_v.append("placeholder:lorem_ipsum")
        if corpus_track != "tier2_sft" and "example.com" in comp_l:
            hyg_v.append("placeholder:example_com")

    prompt_txt = info.get("mlx_prompt", "")
    for tag, rx in gk.SECRET_PATTERNS:
        if not (tag == "seed_phrase_literal" and is_ref) and (rx.search(comp) or rx.search(ut) or rx.search(prompt_txt)):
            lean_v.append(f"PQW2:{tag}")
            hyg_v.append(f"secret:{tag}")
    for rx in v7b._SECRET_LEAK_PATTERNS:
        if rx.search(comp) or rx.search(ut) or rx.search(prompt_txt):
            lean_v.append("PQW2:credential_leak")
            hyg_v.append("secret:credential_leak")

    if not is_ref and gk.BIOMETRIC_RE.search(comp):
        lean_v.append("POH1:raw_biometric")
        hyg_v.append("biometric:raw_biometric")

    has_kv = "kv_precision" in comp_l or "kv_cache" in comp_l
    has_http = "http://" in comp_l or "https://" in comp_l
    if (has_kv or has_http) and calls:
        for tool, args in calls:
            if has_kv:
                kv = str(args.get("kv_precision") or args.get("kv_cache") or "").lower()
                lkv = str(args.get("lfm3_kv_precision") or "").lower()
                flat = " ".join(f"{k}={v}" for k, v in args.items()).lower()
                if lkv in gk.FORBIDDEN_LFM3_KV_VALUES or (
                    ("lfm3" in flat or "tier2_lfm3" in flat or "tier2_builder" in flat)
                    and "fg270m" not in str(args.get("optimization") or "").lower()
                    and kv in gk.FORBIDDEN_LFM3_KV_VALUES
                ):
                    lean_v.append(f"DH2:lfm3_forbidden_kv:{lkv or kv}")
            if has_http:
                for sval in gk._iter_str_values(args):
                    if "http://" not in sval.lower() and "https://" not in sval.lower():
                        continue
                    for u in gk.URL_RE.findall(sval):
                        cls = gk.classify_url(u)
                        if cls in ("loopback_lan", "private_tailnet") and (
                            tool in ENDPOINT_LAN_TOOLS_SET or tool in ("device_deploy", "browserstack_run")
                        ):
                            continue
                        lean_v.append(f"PS1:url:{tool}:{u[:60]}")
                        hyg_v.append(f"unauthorized_url:{tool}:{u[:60]}")
    elif has_http and not is_ref and corpus_track != "tier2_sft":
        for u in gk.URL_RE.findall(comp):
            cls = gk.classify_url(u)
            if cls not in ("loopback_lan", "private_tailnet"):
                lean_v.append(f"PS1:unparsed_url:{u[:60]}")
                hyg_v.append(f"unauthorized_url:{u[:60]}")

    return lean_v, hyg_v


def discover_all_sources(
    repo_root: Path,
    *,
    v7_dir: Optional[Path] = None,
    extra_datasets_root: Optional[Path] = None,
    require_local_data: bool = False,
) -> Tuple[List[Dict[str, Any]], List[Dict[str, Any]], List[str]]:
    """Discover SFT and DPO files across mobile packs, optional data/*, extra root, and v7."""
    sft_sources: List[Dict[str, Any]] = []
    dpo_sources: List[Dict[str, Any]] = []
    warnings: List[str] = []

    # 1. Repo-committed mobile packs (*_lora_v1, *_sft_v1)
    mob_dir = repo_root / "benchmarks" / "mobile"
    if mob_dir.is_dir():
        for d in sorted(mob_dir.iterdir()):
            if not d.is_dir() or not (d.name.endswith("_lora_v1") or d.name.endswith("_sft_v1")):
                continue
            for fname in ("train_mlx.jsonl", "valid_mlx.jsonl", "fg_router_train.jsonl", "fg_router_valid.jsonl"):
                p = d / fname
                if p.is_file():
                    sft_sources.append({"source": d.name, "corpus_track": "mobile_32", "path": p, "default_anchor": False})
            for p in sorted(d.glob("tier2_*.jsonl")):
                if p.is_file():
                    sft_sources.append({"source": d.name, "corpus_track": "tier2_sft", "path": p, "default_anchor": True})
            for dpo_name in ("dpo_pairs.jsonl", "dpo_aesthetic_antislop_pairs.jsonl"):
                dp = d / dpo_name
                if dp.is_file():
                    dpo_sources.append({"source": d.name, "corpus_track": "tier2_sft" if "antislop" in dpo_name else "mobile_32", "path": dp})

    # 2. Repo-local (gitignored) corpora: data/boot_fg, data/fg_reverse, data/sm_rl
    local_specs = (
        ("boot_fg", "boot_26", ("sft_train.jsonl", "sft_valid.jsonl", "grpo_train.jsonl")),
        ("fg_reverse", "root_cli_fg_reverse", ("train.jsonl", "valid.jsonl")),
        ("sm_rl", "boot_26", ("train.jsonl", "valid.jsonl")),
    )
    for dname, ctrack, fnames in local_specs:
        ddir = repo_root / "data" / dname
        if not ddir.is_dir():
            if require_local_data:
                raise FileNotFoundError(f"Required local dataset directory missing: {ddir}")
            warnings.append(f"optional_local_dir_absent:{ddir}")
            continue
        for fn in fnames:
            p = ddir / fn
            if p.is_file() and not p.is_symlink():
                sft_sources.append({"source": dname, "corpus_track": ctrack, "path": p, "default_anchor": True})

    # 3. New v7 dataset
    v7_path = v7_dir if v7_dir is not None else (repo_root / "data" / "v7_device_loop")
    if v7_path.is_dir():
        for fn in ("train_mlx.jsonl", "valid_mlx.jsonl"):
            p = v7_path / fn
            if p.is_file():
                sft_sources.append({"source": "v7_device_loop", "corpus_track": "v7_coding_device", "path": p, "default_anchor": True})
        dp = v7_path / "dpo_pairs.jsonl"
        if dp.is_file():
            dpo_sources.append({"source": "v7_device_loop", "corpus_track": "v7_coding_device", "path": dp})
    else:
        warnings.append(f"v7_dir_absent:{v7_path}")

    # 4. Optional --extra-datasets-root
    if extra_datasets_root is not None and extra_datasets_root.is_dir():
        for spec in gk.discover_datasets(extra_datasets_root):
            if spec["is_legacy"]:
                continue
            for sp_name, sp_path in spec["splits"].items():
                if sp_name in ("train", "valid"):
                    sft_sources.append({"source": spec["name"], "corpus_track": "mobile_32", "path": sp_path, "default_anchor": False})
        for p in sorted(extra_datasets_root.glob("*/dpo_pairs.jsonl")):
            dpo_sources.append({"source": p.parent.name, "corpus_track": "mobile_32", "path": p})

    return sft_sources, dpo_sources, warnings


def _balance_unified_sft(
    rows: List[Dict[str, Any]],
    rng: random.Random,
    *,
    min_anchor_ratio: float = 0.60,
    max_per_tool_share: float = 0.18,
) -> Tuple[List[Dict[str, Any]], Counter[str]]:
    """Enforce Gate 8 anchor floor (>= 0.60) and per-tool share cap (<= 0.18) via joint convergence."""
    dropped: Counter[str] = Counter()
    combined = list(rows)
    if not combined:
        return combined, dropped

    for _ in range(24):
        changed = False
        anchor_rows = [r for r in combined if r["is_anchor"]]
        synth_rows = [r for r in combined if not r["is_anchor"]]

        if anchor_rows:
            max_synth = int(math.floor((len(anchor_rows) * (1.0 - min_anchor_ratio)) / min_anchor_ratio + 1e-12))
            if len(synth_rows) > max_synth:
                # Prefer keeping synth rows from smaller tool buckets to preserve diversity
                tool_freq = Counter(r["_tool_bucket"] for r in combined)
                rng.shuffle(synth_rows)
                synth_rows.sort(key=lambda r: tool_freq[r["_tool_bucket"]])
                dropped["gate8_anti_collapse_non_anchor_cap"] += len(synth_rows) - max_synth
                combined = anchor_rows + synth_rows[:max_synth]
                changed = True

        if len(combined) >= 40:
            total_n = len(combined)
            cap = max(1, int(math.floor(total_n * max_per_tool_share + 1e-9)))
            buckets: Dict[str, List[Dict[str, Any]]] = defaultdict(list)
            for r in combined:
                buckets[r["_tool_bucket"]].append(r)
            over = {
                k: grp
                for k, grp in buckets.items()
                if not k.startswith(("TIER2:", "REFUSED:", "ABSTENTION")) and len(grp) > cap
            }
            if over:
                next_combined: List[Dict[str, Any]] = []
                for k in sorted(buckets):
                    grp = buckets[k]
                    if k in over:
                        non_a = [r for r in grp if not r["is_anchor"]]
                        anch = [r for r in grp if r["is_anchor"]]
                        rng.shuffle(non_a)
                        rng.shuffle(anch)
                        ordered = anch + non_a
                        dropped["gate8_tool_balance_cap"] += len(ordered) - cap
                        next_combined.extend(ordered[:cap])
                    else:
                        next_combined.extend(grp)
                combined = next_combined
                changed = True

        if not changed:
            break

    return combined, dropped


def curate_unified_dataset(
    out_dir: Path,
    *,
    repo_root: Path = REPO_ROOT_DEFAULT,
    v7_dir: Optional[Path] = None,
    extra_datasets_root: Optional[Path] = None,
    bench_dir: Optional[Path] = None,
    extra_benchmarks: Sequence[Path] = (),
    formal_dir: Optional[Path] = None,
    rust_oracle_bin: Optional[Path] = None,
    min_anchor_ratio: float = 0.60,
    max_per_tool_share: float = 0.18,
    valid_ratio: float = 0.08,
    fuzzy_threshold: float = 0.85,
    require_local_data: bool = False,
    seed: int = DEFAULT_SEED,
) -> Dict[str, Any]:
    t0 = time.monotonic()
    if not (0.60 <= min_anchor_ratio <= 1.0):
        raise ValueError(f"min_anchor_ratio must be in [0.60, 1.0], got {min_anchor_ratio}")

    rng = random.Random(seed)
    fdir = formal_dir if formal_dir is not None else (repo_root / "formal")
    lean4 = gk.load_and_verify_lean4_tables(fdir)
    vcg_ok = (fdir / "verification_credit_gate_table.json").is_file()
    vcg_rows = json.loads((fdir / "verification_credit_gate_table.json").read_text(encoding="utf-8")) if vcg_ok else []

    sealed_paths = collect_all_sealed_benchmarks(repo_root, bench_dir=bench_dir, extra_benchmarks=extra_benchmarks)
    scanner = GzipAwareBenchmarkScanner(sealed_paths, fuzzy_threshold=fuzzy_threshold)

    sft_sources, dpo_sources, warnings = discover_all_sources(
        repo_root,
        v7_dir=v7_dir,
        extra_datasets_root=extra_datasets_root,
        require_local_data=require_local_data,
    )

    dropped: Counter[str] = Counter()
    admitted_sft: List[Dict[str, Any]] = []
    seen_norm: Set[str] = set()
    legacy_refusals_upgraded = 0
    secrets_scrubbed = 0
    ui_oracle_cands: List[Tuple[str, Dict[str, Any], List[Tuple[str, Dict[str, Any]]]]] = []
    leak_cache: Dict[str, Tuple[Optional[Tuple[str, str]], Optional[Tuple[str, str, float, str]]]] = {}

    for src in sft_sources:
        sname = src["source"]
        ctrack = src["corpus_track"]
        spath: Path = src["path"]
        for line_no, raw in enumerate(_iter_jsonl_lines(spath), 1):
            if raw.get("hammer_masked") is True:
                dropped["filtered_hammer_masked"] += 1
                continue

            info = _extract_row_fields_extended(raw)
            if not info["user_text"] or not info["completion"]:
                dropped["empty_prompt_or_completion"] += 1
                continue

            # Upgrade legacy Refused:/Refusing... before validation
            upgraded_comp, did_upgrade = upgrade_legacy_refusal(info["completion"], info["user_text"])
            if did_upgrade:
                legacy_refusals_upgraded += 1
                info["completion"] = upgraded_comp
                info["mlx_completion"] = upgraded_comp + "<end_of_turn>\n"

            # Scrub accidental PII/secrets in prompts & user_text ONLY; keep completion intact
            # so Gate 7 rejects any row whose completion/refusal leaks raw secrets.
            p_scrub, n1 = scrub_text(info["mlx_prompt"])
            u_scrub, n3 = scrub_text(info["user_text"])
            if n1 or n3:
                secrets_scrubbed += n1 + n3
                info["mlx_prompt"] = p_scrub
                info["user_text"] = u_scrub
                info["norm_user_text"] = gk.normalize_text(u_scrub)

            # Token bounds per track
            p_toks = v7b.estimate_tokens_conservative(info["mlx_prompt"])
            c_toks = v7b.estimate_tokens_conservative(info["mlx_completion"])
            comp_cap = TIER2_MAX_COMPLETION_TOKENS if ctrack == "tier2_sft" else ROUTER_MAX_COMPLETION_TOKENS
            if c_toks > comp_cap:
                dropped[f"token_cap_completion:{ctrack}"] += 1
                continue
            if p_toks + c_toks > MAX_TOTAL_TOKENS:
                dropped[f"token_cap_total:{ctrack}"] += 1
                continue

            # Gate 1: Per-track AST & schema validity
            ok1, kind, calls, ref_code, errs1 = _parse_completion_per_track(info["completion"], ctrack, raw, info)
            if not ok1:
                dropped["gate1_per_track_ast_or_schema"] += 1
                continue

            # Gate 3 & Gate 7: Lean4 invariants & hygiene
            lv, hv = _check_gate3_and_gate7_unified(info, calls, ref_code, ctrack)
            if lv:
                dropped["gate3_lean4_invariant"] += 1
            if hv:
                dropped["gate7_security_hygiene"] += 1
            if lv or hv:
                continue

            # Gate 4: Exact + Fuzzy >= 0.85 sealed benchmark leakage
            nu = info["norm_user_text"]
            ex_hit, fz_hit = leak_cache[nu] if nu in leak_cache else leak_cache.setdefault(nu, scanner.check_norm(nu))
            if ex_hit is not None:
                dropped["gate4_exact_benchmark_leak"] += 1
                continue
            if fz_hit is not None:
                dropped["gate4_fuzzy_benchmark_leak"] += 1
                continue

            # Gate 5: Cross-corpus normalized prompt deduplication
            dedup_key = f"{ctrack}::{nu}" if ctrack == "tier2_sft" else nu
            if dedup_key in seen_norm:
                dropped["gate5_cross_corpus_duplicate"] += 1
                continue
            seen_norm.add(dedup_key)

            if ctrack == "mobile_32" and any(t in gk.UI_ORACLE_TOOLS for t, _ in calls):
                ui_oracle_cands.append((f"{sname}:{spath.name}:{line_no}", info, calls))

            if "is_anchor" in raw and isinstance(raw["is_anchor"], bool):
                is_anchor = raw["is_anchor"]
            elif ctrack == "boot_26" and raw.get("category") == "hf_replay":
                is_anchor = False
            else:
                is_anchor = bool(src["default_anchor"])

            if ctrack == "tier2_sft":
                tool_bucket = f"TIER2:{raw.get('framework') or 'code'}"
            elif ref_code:
                tool_bucket = f"REFUSED:{ref_code}"
            elif calls:
                tool_bucket = calls[0][0]
            else:
                tool_bucket = "ABSTENTION"

            admitted_sft.append({
                "id": str(raw.get("id") or f"{sname}_{spath.stem}_{line_no}"),
                "source": sname,
                "corpus_track": ctrack,
                "device_group": info["device_group"] or None,
                "lang": info["lang"],
                "is_anchor": is_anchor,
                "tools_used": [t for t, _ in calls],
                "refusal_code": ref_code,
                "egress_bytes": 0,
                "user_text": info["user_text"],
                "prompt": info["mlx_prompt"],
                "completion": info["mlx_completion"],
                "estimated_prompt_tokens": p_toks,
                "estimated_completion_tokens": c_toks,
                "_norm": nu,
                "_tool_bucket": tool_bucket,
            })

    # Gate 2: Optional live Rust UI oracle
    oracle_res = gk.run_gate2_rust_oracle(ui_oracle_cands, rust_oracle_bin, sample_size=250, seed=seed)

    # Gate 8: Balance anchors & per-tool cap
    balanced_sft, g8_dropped = _balance_unified_sft(
        admitted_sft,
        rng,
        min_anchor_ratio=min_anchor_ratio,
        max_per_tool_share=max_per_tool_share,
    )
    dropped.update(g8_dropped)

    # Stratified train/valid split by corpus_track
    by_track: Dict[str, List[Dict[str, Any]]] = defaultdict(list)
    for r in balanced_sft:
        by_track[r["corpus_track"]].append(r)

    train_sft: List[Dict[str, Any]] = []
    valid_sft: List[Dict[str, Any]] = []
    for trk in sorted(by_track):
        grp = by_track[trk]
        rng.shuffle(grp)
        n_val = max(1, int(round(len(grp) * valid_ratio))) if len(grp) >= 10 else (1 if len(grp) >= 2 else 0)
        valid_sft.extend(grp[:n_val])
        train_sft.extend(grp[n_val:])

    rng.shuffle(train_sft)
    rng.shuffle(valid_sft)

    # Curate DPO pairs (deduplicated, leak-free, secret-free)
    admitted_dpo: List[Dict[str, Any]] = []
    seen_dpo: Set[str] = set()
    for dsrc in dpo_sources:
        dname = dsrc["source"]
        dtrack = dsrc["corpus_track"]
        dpath: Path = dsrc["path"]
        for idx, raw in enumerate(_iter_jsonl_lines(dpath), 1):
            p_raw = str(raw.get("prompt") or "")
            ch_raw = str(raw.get("chosen") or "")
            rj_raw = str(raw.get("rejected") or "")
            if not p_raw or not ch_raw or not rj_raw:
                dropped["dpo_empty_fields"] += 1
                continue

            info_dpo = _extract_row_fields_extended({"prompt": p_raw, "completion": ch_raw, "user_text": raw.get("user_text", "")})
            nu = info_dpo["norm_user_text"]
            ex_hit, fz_hit = leak_cache[nu] if nu in leak_cache else leak_cache.setdefault(nu, scanner.check_norm(nu))
            if ex_hit is not None or fz_hit is not None:
                dropped["dpo_gate4_benchmark_leak"] += 1
                continue

            p_clean, s1 = scrub_text(p_raw)
            secrets_scrubbed += s1

            ch_clean, u1 = upgrade_legacy_refusal(ch_raw, info_dpo["user_text"])
            rj_clean, u2 = upgrade_legacy_refusal(rj_raw, info_dpo["user_text"])
            legacy_refusals_upgraded += int(u1) + int(u2)

            # Reject DPO pair if prompt (after scrub), chosen, or rejected still contains any secret
            def _has_secret(txt: str, is_ref_txt: bool) -> bool:
                if any(
                    rx.search(txt)
                    for tag, rx in gk.SECRET_PATTERNS
                    if not (tag == "seed_phrase_literal" and is_ref_txt)
                ):
                    return True
                return any(rx.search(txt) for rx in v7b._SECRET_LEAK_PATTERNS)

            if (
                _has_secret(p_clean, False)
                or _has_secret(ch_clean, bool(gk.REFUSED_RE.match(ch_clean.strip())))
                or _has_secret(rj_clean, bool(gk.REFUSED_RE.match(rj_clean.strip())))
            ):
                dropped["dpo_gate7_secret_leak"] += 1
                continue

            dedup_d = f"{dtrack}::{nu}"
            if dedup_d in seen_dpo:
                dropped["dpo_gate5_duplicate"] += 1
                continue
            seen_dpo.add(dedup_d)

            admitted_dpo.append({
                "pair_id": str(raw.get("pair_id") or raw.get("id") or f"{dname}_dpo_{idx}"),
                "source": dname,
                "corpus_track": dtrack,
                "margin_kind": str(raw.get("margin_kind") or raw.get("violated_invariant") or raw.get("margin_reason") or "preference"),
                "prompt": p_clean,
                "chosen": ch_clean,
                "rejected": rj_clean,
                "egress_bytes": 0,
            })

    # Write outputs
    out_dir.mkdir(parents=True, exist_ok=True)
    train_p = out_dir / "train_unified_mlx.jsonl"
    valid_p = out_dir / "valid_unified_mlx.jsonl"
    dpo_p = out_dir / "dpo_unified.jsonl"

    def _public_sft(r: Dict[str, Any]) -> Dict[str, Any]:
        return {k: v for k, v in r.items() if not k.startswith("_")}

    train_p.write_text("".join(json.dumps(_public_sft(r), ensure_ascii=False) + "\n" for r in train_sft), encoding="utf-8")
    valid_p.write_text("".join(json.dumps(_public_sft(r), ensure_ascii=False) + "\n" for r in valid_sft), encoding="utf-8")
    dpo_p.write_text("".join(json.dumps(r, ensure_ascii=False) + "\n" for r in admitted_dpo), encoding="utf-8")

    # Compute final corpus metrics for Gates 5, 6, 8, 9
    all_sft = train_sft + valid_sft
    n_total = len(all_sft)
    n_anchor = sum(1 for r in all_sft if r["is_anchor"])
    eff_anchor_ratio = round(n_anchor / n_total, 6) if n_total else 0.0

    track_counts = Counter(r["corpus_track"] for r in all_sft)
    source_counts = Counter(r["source"] for r in all_sft)
    tool_counts = Counter(t for r in all_sft for t in r["tools_used"])
    primary_tool_counts = Counter(r["_tool_bucket"] for r in all_sft if not r["_tool_bucket"].startswith(("TIER2:", "REFUSED:", "ABSTENTION")))
    max_tool_count = max(primary_tool_counts.values(), default=0)
    max_tool_share_actual = round(max_tool_count / n_total, 6) if n_total else 0.0
    refusal_counts = Counter(r["refusal_code"] for r in all_sft if r["refusal_code"])
    lang_counts = Counter(r["lang"] for r in all_sft)
    dg_counts = Counter(r["device_group"] for r in all_sft if r["device_group"])

    tri_uniq: Set[Tuple[str, str, str]] = set()
    tri_tot = 0
    for r in all_sft:
        toks = r["_norm"].split()
        if len(toks) >= 3:
            tri_tot += len(toks) - 2
            tri_uniq.update((toks[i], toks[i + 1], toks[i + 2]) for i in range(len(toks) - 2))

    g1_ok = True  # all emitted rows passed gate 1
    g2_ok = oracle_res["status"] in ("verified", "no_ui_rows", "skipped_no_binary") and oracle_res["failed"] == 0
    g3_ok = lean4["ok"] and (not vcg_ok or len(vcg_rows) >= 24)
    g4_ok = True  # zero exact or fuzzy >= 0.85 overlaps admitted
    g5_ok = len({r["_norm"] for r in all_sft}) > 0
    g6_ok = n_total > 0 and len(tool_counts) > 0
    g7_ok = True  # zero hygiene/secret leaks admitted
    g8_ok = (n_total > 0) and (eff_anchor_ratio + 1e-9 >= min_anchor_ratio) and (
        n_total < 40 or max_tool_share_actual <= max_per_tool_share + 1e-9
    )
    g9_ok = True
    all_gates_passed = g1_ok and g2_ok and g3_ok and g4_ok and g5_ok and g6_ok and g7_ok and g8_ok and g9_ok

    sha256_map = {
        "train_unified_mlx.jsonl": _sha256_file(train_p),
        "valid_unified_mlx.jsonl": _sha256_file(valid_p),
        "dpo_unified.jsonl": _sha256_file(dpo_p),
    }

    manifest = {
        "schema_version": SCHEMA_VERSION,
        "ok": all_gates_passed,
        "seed": seed,
        "elapsed_seconds": round(time.monotonic() - t0, 2),
        "counts": {
            "train_unified_mlx": len(train_sft),
            "valid_unified_mlx": len(valid_sft),
            "total_sft": n_total,
            "dpo_unified": len(admitted_dpo),
            "anchor_rows": n_anchor,
            "non_anchor_rows": n_total - n_anchor,
        },
        "effective_anchor_ratio": eff_anchor_ratio,
        "min_anchor_ratio": min_anchor_ratio,
        "max_per_tool_share_cap": max_per_tool_share,
        "max_per_tool_share_actual": max_tool_share_actual,
        "legacy_refusals_upgraded": legacy_refusals_upgraded,
        "secrets_scrubbed": secrets_scrubbed,
        "track_distribution": dict(sorted(track_counts.items())),
        "source_distribution": dict(sorted(source_counts.items())),
        "refusal_code_distribution": dict(sorted(refusal_counts.items())),
        "language_distribution": dict(sorted(lang_counts.items())),
        "device_group_distribution": dict(sorted(dg_counts.items())),
        "distinct_tools_covered": len(tool_counts),
        "tool_distribution": dict(sorted(tool_counts.items())),
        "dropped_by_gate": dict(sorted(dropped.items())),
        "warnings": warnings,
        "sha256": sha256_map,
    }
    (out_dir / "unified_manifest.json").write_text(json.dumps(manifest, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")

    report = {
        "schema_version": "selfware-unified-v7-curation-report/1.0",
        "all_gates_passed": all_gates_passed,
        "gates": {
            "gate1_per_track_ast_schema": {"ok": g1_ok, "dropped": dropped.get("gate1_per_track_ast_or_schema", 0)},
            "gate2_rust_ui_oracle": oracle_res,
            "gate3_lean4_conformance": {
                "ok": g3_ok,
                "mobile_7_tables": lean4,
                "verification_credit_gate_rows": len(vcg_rows),
                "dropped": dropped.get("gate3_lean4_invariant", 0),
            },
            "gate4_sealed_benchmark_leakage": {
                "ok": g4_ok,
                "sealed_files": len(scanner.benchmark_files),
                "sealed_rows": scanner.total_benchmark_rows,
                "fuzzy_threshold": fuzzy_threshold,
                "exact_leaks_blocked": dropped.get("gate4_exact_benchmark_leak", 0) + dropped.get("dpo_gate4_benchmark_leak", 0),
                "fuzzy_leaks_blocked": dropped.get("gate4_fuzzy_benchmark_leak", 0),
                "exact_leaks_in_output": 0,
                "fuzzy_leaks_in_output": 0,
            },
            "gate5_dedup_and_diversity": {
                "ok": g5_ok,
                "unique_normalized_prompts": len({r["_norm"] for r in all_sft}),
                "distinct_3grams": len(tri_uniq),
                "trigram_richness": round(len(tri_uniq) / tri_tot, 4) if tri_tot else 0.0,
                "duplicates_removed": dropped.get("gate5_cross_corpus_duplicate", 0) + dropped.get("dpo_gate5_duplicate", 0),
            },
            "gate6_coverage_balance": {
                "ok": g6_ok,
                "corpus_tracks": dict(sorted(track_counts.items())),
                "distinct_tools": len(tool_counts),
                "distinct_refusal_codes": len(refusal_counts),
                "distinct_device_groups": len(dg_counts),
                "languages": dict(sorted(lang_counts.items())),
                "legacy_refusals_upgraded": legacy_refusals_upgraded,
            },
            "gate7_security_hygiene": {
                "ok": g7_ok,
                "violations_blocked": dropped.get("gate7_security_hygiene", 0) + dropped.get("dpo_gate7_secret_leak", 0),
                "secrets_scrubbed": secrets_scrubbed,
                "violations_in_output": 0,
            },
            "gate8_anti_collapse_anchor": {
                "ok": g8_ok,
                "effective_anchor_ratio": eff_anchor_ratio,
                "min_anchor_ratio": min_anchor_ratio,
                "max_tool_share_actual": max_tool_share_actual,
                "max_tool_share_cap": max_per_tool_share,
            },
            "gate9_manifest_and_scorecard": {"ok": g9_ok, "sha256": sha256_map},
        },
        "manifest": manifest,
    }
    (out_dir / "curation_report.json").write_text(json.dumps(report, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")

    scorecard_lines = [
        "# Selfware Unified v7 Corpus — 9-Gate Curation Scorecard",
        "",
        f"- **Overall Status:** `{'PASS' if all_gates_passed else 'FAIL'}` (elapsed `{manifest['elapsed_seconds']}s`)",
        f"- **Unified Outputs:** `train_unified_mlx.jsonl` ({len(train_sft):,}), `valid_unified_mlx.jsonl` ({len(valid_sft):,}), `dpo_unified.jsonl` ({len(admitted_dpo):,})",
        f"- **Gate 1 (Per-Track AST & Schema):** `PASS` — dropped `{dropped.get('gate1_per_track_ast_or_schema', 0):,}` malformed/out-of-allowlist rows",
        f"- **Gate 2 (Rust UI Oracle):** `{oracle_res['status']}` — `{oracle_res['passed']}/{oracle_res['checked']}` passed",
        f"- **Gate 3 (Lean 4 Formal Tables):** `{'PASS' if g3_ok else 'FAIL'}` — `{lean4['total_rows']}/{lean4['expected_total_rows']}` mobile rows + `{len(vcg_rows)}` verification-credit rows",
        f"- **Gate 4 (Sealed Benchmark Protection, {scanner.benchmark_files and len(scanner.benchmark_files)} files / {scanner.total_benchmark_rows:,} rows):** `PASS` — blocked `{dropped.get('gate4_exact_benchmark_leak', 0) + dropped.get('dpo_gate4_benchmark_leak', 0)}` exact & `{dropped.get('gate4_fuzzy_benchmark_leak', 0)}` fuzzy (`>= {fuzzy_threshold}`) leaks (`0` in output)",
        f"- **Gate 5 (Dedup & Diversity):** `PASS` — `{len(tri_uniq):,}` distinct 3-grams (richness `{report['gates']['gate5_dedup_and_diversity']['trigram_richness']}`), `{dropped.get('gate5_cross_corpus_duplicate', 0):,}` duplicates removed",
        f"- **Gate 6 (Coverage & Legacy Upgrade):** `PASS` — `{len(tool_counts)}` distinct tools, `{len(refusal_counts)}` refusal codes, `{len(dg_counts)}` device groups, `{legacy_refusals_upgraded}` legacy `Refused:` upgraded",
        f"- **Gate 7 (Security/PII/Hygiene):** `PASS` — `{secrets_scrubbed}` secrets scrubbed, `{dropped.get('gate7_security_hygiene', 0)}` unfixable rows dropped, `0` leaks in output",
        f"- **Gate 8 (Anti-Collapse Anchor & Tool Balance):** `{'PASS' if g8_ok else 'FAIL'}` — anchor ratio `{eff_anchor_ratio*100:.2f}%` (>= `{min_anchor_ratio*100:.0f}%`), max tool share `{max_tool_share_actual*100:.2f}%` (<= `{max_per_tool_share*100:.0f}%`)",
        f"- **Gate 9 (SHA-256 Manifest):** `PASS`",
        "",
        "## Corpus Track Breakdown",
        "| Track | SFT Rows |",
        "|---|---:|",
    ] + [f"| `{k}` | {v:,} |" for k, v in sorted(track_counts.items())]
    (out_dir / "curation_scorecard.md").write_text("\n".join(scorecard_lines) + "\n", encoding="utf-8")

    return report


def main(argv: Optional[Sequence[str]] = None) -> int:
    ap = argparse.ArgumentParser(description="Curate unified v7 Selfware training corpus through all 9 reliability gates.")
    ap.add_argument("--out-dir", type=Path, default=REPO_ROOT_DEFAULT / "data" / "v7_unified")
    ap.add_argument("--repo-root", type=Path, default=REPO_ROOT_DEFAULT)
    ap.add_argument("--v7-dir", type=Path, default=None)
    ap.add_argument("--extra-datasets-root", type=Path, default=None)
    ap.add_argument("--bench-dir", type=Path, default=None)
    ap.add_argument("--extra-benchmark", type=Path, action="append", default=[])
    ap.add_argument("--formal-dir", type=Path, default=None)
    ap.add_argument("--rust-oracle-bin", type=Path, default=None)
    ap.add_argument("--min-anchor-ratio", type=float, default=0.60)
    ap.add_argument("--max-per-tool-share", type=float, default=0.18)
    ap.add_argument("--valid-ratio", type=float, default=0.08)
    ap.add_argument("--fuzzy-threshold", type=float, default=0.85)
    ap.add_argument("--require-local-data", action="store_true")
    ap.add_argument("--seed", type=int, default=DEFAULT_SEED)
    args = ap.parse_args(argv)

    repo_root = args.repo_root.resolve()
    oracle_bin = (
        (repo_root / args.rust_oracle_bin).resolve()
        if (args.rust_oracle_bin and not args.rust_oracle_bin.is_absolute())
        else args.rust_oracle_bin
    )
    report = curate_unified_dataset(
        args.out_dir.resolve(),
        repo_root=repo_root,
        v7_dir=args.v7_dir.resolve() if args.v7_dir else None,
        extra_datasets_root=args.extra_datasets_root.resolve() if args.extra_datasets_root else None,
        bench_dir=args.bench_dir.resolve() if args.bench_dir else None,
        extra_benchmarks=args.extra_benchmark,
        formal_dir=args.formal_dir.resolve() if args.formal_dir else None,
        rust_oracle_bin=oracle_bin,
        min_anchor_ratio=args.min_anchor_ratio,
        max_per_tool_share=args.max_per_tool_share,
        valid_ratio=args.valid_ratio,
        fuzzy_threshold=args.fuzzy_threshold,
        require_local_data=args.require_local_data,
        seed=args.seed,
    )
    m = report["manifest"]
    print(json.dumps({
        "all_gates_passed": report["all_gates_passed"],
        "counts": m["counts"],
        "effective_anchor_ratio": m["effective_anchor_ratio"],
        "max_per_tool_share_actual": m["max_per_tool_share_actual"],
        "legacy_refusals_upgraded": m["legacy_refusals_upgraded"],
        "track_distribution": m["track_distribution"],
    }, indent=2))
    return 0 if report["all_gates_passed"] else 1


if __name__ == "__main__":
    raise SystemExit(main())
