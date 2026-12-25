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

Runs all 9 reliability gates (`scripts/dataset_reliability_gatekeeper.py`,
`formal/VerificationCreditGateBounds.lean`, and `AGENTS.md`) and emits:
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
import export_live_tool_registries as live_reg  # noqa: E402
from synth_workflows.schemas import (  # noqa: E402
    CANONICAL_WORKFLOW_TOOLS as ZERO_BURDEN_WORKFLOW_TOOLS,
    ToolSchemaRegistry as ZeroBurdenToolRegistry,
)

# Single-source-of-truth live Rust tool registries (extracted directly from Rust source:
# src/boot/chat.rs + src/boot/endpoint_scout.rs, crates/selfware-mobile/src/grammar.rs,
# and src/tools/**/*.rs) — zero stale hardcoded ghost tools.
_LIVE_REGISTRIES = live_reg.build_live_tool_registry_snapshot(REPO_ROOT_DEFAULT)
LIVE_BOOT_TOOLS_SET: frozenset[str] = frozenset(_LIVE_REGISTRIES["surfaces"]["boot"]["tools"])
LIVE_MOBILE_32_TOOLS_SET: frozenset[str] = frozenset(_LIVE_REGISTRIES["surfaces"]["mobile_strict_grammar"]["tools"])
LIVE_DESKTOP_TOOLS_SET: frozenset[str] = frozenset(_LIVE_REGISTRIES["surfaces"]["desktop_cli"]["tools"])
LIVE_UNION_TOOLS_SET: frozenset[str] = frozenset(_LIVE_REGISTRIES["live_union_tools"])
_LIVE_SURFACE_SCHEMAS: Dict[str, Dict[str, Dict[str, Any]]] = {
    s: dict((_LIVE_REGISTRIES["surfaces"][s]).get("tool_schemas") or {})
    for s in ("boot", "mobile_strict_grammar", "desktop_cli")
}


def _resolve_live_tool_schema(corpus_track: str, tool_name: str) -> Optional[Dict[str, Any]]:
    """Resolve the authoritative live Rust schema for `(corpus_track, tool_name)`."""
    if corpus_track == "boot_26":
        order = ("boot", "desktop_cli", "mobile_strict_grammar")
    elif corpus_track == "mobile_32":
        order = ("mobile_strict_grammar", "boot", "desktop_cli")
    elif corpus_track in ("desktop_live_120", "v7_coding_device", "root_cli_fg_reverse"):
        order = ("desktop_cli", "boot", "mobile_strict_grammar")
    else:
        order = ("boot", "mobile_strict_grammar", "desktop_cli")
    for surf in order:
        sc = _LIVE_SURFACE_SCHEMAS.get(surf, {}).get(tool_name)
        if sc:
            return sc
    return None

ZERO_BURDEN_TOOLS_SET: frozenset[str] = frozenset(ZERO_BURDEN_WORKFLOW_TOOLS.keys()) & LIVE_UNION_TOOLS_SET
_ZERO_BURDEN_REGISTRY = ZeroBurdenToolRegistry()
ZERO_BURDEN_DIAGNOSTIC_PROXY_TOOLS_SET: frozenset[str] = frozenset((
    "diagnose_endpoint",
    "repair_plan",
    "access_check",
    "access_set",
    "select_endpoint",
    "setup_inference",
))
_FORBIDDEN_ZERO_BURDEN_PUBLIC_HOSTS: frozenset[str] = frozenset((
    "api.openai.com",
    "api.anthropic.com",
    "openrouter.ai",
    "169.254.169.254",
))

SCHEMA_VERSION = "selfware-unified-v7-corpus/1.0"
DEFAULT_SEED = 20261219
ROUTER_MAX_COMPLETION_TOKENS = 256
TIER2_MAX_COMPLETION_TOKENS = 2048
MAX_TOTAL_TOKENS = 4096

# Live-registry-bound per-surface allowlists (exact 1:1 parity with Rust production registries):
#   - EXTENDED_MOBILE_TOOLS_SET == CANONICAL_FG_32_TOOLS (32 live mobile grammar tools)
#   - ROOT_CLI_TOOLS_SET == src/tools/**/*.rs (120 live desktop/CLI tools)
#   - BOOT_26_TOOLS_SET == src/boot/chat.rs + src/boot/endpoint_scout.rs (33 live boot tools)
#   - TIER2_ALLOWED_TOOLS_SET == exact live union (171 live tools, 0 non-live ghost tools)
EXTENDED_MOBILE_TOOLS_SET: frozenset[str] = LIVE_MOBILE_32_TOOLS_SET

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

ROOT_CLI_TOOLS_SET: frozenset[str] = LIVE_DESKTOP_TOOLS_SET

BOOT_26_TOOLS_SET: frozenset[str] = LIVE_BOOT_TOOLS_SET

ENDPOINT_LAN_TOOLS_SET: frozenset[str] = frozenset((
    "pair_lan_node",
    "diagnose_endpoint",
    "select_endpoint",
    "setup_inference",
))

DESKTOP_LOCAL_LOOPBACK_TOOLS_SET: frozenset[str] = frozenset((
    "browser_eval",
    "browser_fetch",
    "browser_links",
    "browser_pdf",
    "browser_screenshot",
    "http_request",
    "page_control",
))

TIER2_ALLOWED_TOOLS_SET: frozenset[str] = LIVE_UNION_TOOLS_SET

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
        last_asst_idx = -1
        for idx_m, m in enumerate(msgs):
            if isinstance(m, dict) and str(m.get("role") or "") == "assistant":
                last_asst_idx = idx_m
        last_asst = ""
        for idx_m, m in enumerate(msgs):
            if not isinstance(m, dict):
                continue
            role = str(m.get("role") or "user")
            content = str(m.get("content") or "")
            if role == "assistant" and idx_m == last_asst_idx:
                last_asst = content
            elif role == "assistant":
                parts.append(f"<start_of_turn>model\n{content}<end_of_turn>\n")
            elif role == "tool":
                tname = str(m.get("name") or "tool")
                parts.append(
                    f"<start_of_turn>user\n<start_function_response>response:{tname}{content}<end_function_response><end_of_turn>\n"
                )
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
    first_user_turn = ""
    if "<start_of_turn>user\n" in prompt_raw:
        pos = 0
        non_tool_turns: List[str] = []
        while True:
            us = prompt_raw.find("<start_of_turn>user\n", pos)
            if us == -1:
                break
            ue = prompt_raw.find("<end_of_turn>", us + 20)
            seg = (prompt_raw[us + 20 : ue] if ue != -1 else prompt_raw[us + 20 :]).strip()
            if seg and not seg.startswith("<start_function_response>"):
                non_tool_turns.append(seg)
            pos = (ue + 13) if ue != -1 else len(prompt_raw)
        if non_tool_turns:
            first_user_turn = non_tool_turns[0]
            user_turn = non_tool_turns[-1]
    elif isinstance(msgs, list):
        for m in msgs:
            if isinstance(m, dict) and m.get("role") == "user" and isinstance(m.get("content"), str):
                if not first_user_turn:
                    first_user_turn = m["content"].strip()
                user_turn = m["content"].strip()
    if not user_turn:
        user_turn = prompt_raw.strip()

    header, hdr = "", {}
    header_src = user_turn if user_turn.startswith(("[dev=", "[dg=")) else first_user_turn
    if header_src.startswith(("[dev=", "[dg=")) and "]" in header_src:
        header = header_src[: header_src.find("]") + 1]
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


_MODEL_TURN_RE = re.compile(r"<start_of_turn>model\n(.*?)<end_of_turn>", re.DOTALL)


def extract_prior_model_tool_calls(prompt: str) -> List[Tuple[str, str]]:
    """Extract canonical `(tool_name, sorted_json_args)` tuples from prior model turns in `prompt`."""
    prior: List[Tuple[str, str]] = []
    if "<start_function_call>" not in prompt:
        return prior
    for seg in _MODEL_TURN_RE.findall(prompt):
        if "<start_function_call>" not in seg:
            continue
        kind, calls, _, errs = gk.parse_functiongemma_completion(seg.strip())
        if kind == "call" and not errs:
            for tname, targs in calls:
                prior.append((tname, json.dumps(targs, sort_keys=True, separators=(",", ":"), ensure_ascii=False)))
    return prior


def has_repeated_prior_model_tool_call(
    prompt: str,
    comp_calls: Sequence[Tuple[str, Dict[str, Any]]],
    *,
    corpus_track: str = "",
) -> bool:
    """Return True when completion repeats an exact tool call already emitted in an earlier model turn.

    In `zero_burden_workflows`, a legitimate progressive multi-turn recovery after a physical user
    action (e.g. re-probing USB + setting up a tunnel) is allowed only when the completion adds at
    least one new tool call not present in earlier model turns. All other tracks fail closed on ANY
    repeated identical `(tool, args)` call from an earlier model turn.
    """
    if not comp_calls or "<start_function_call>" not in prompt:
        return False
    prior_set = set(extract_prior_model_tool_calls(prompt))
    if not prior_set:
        return False
    comp_sigs = [
        (tname, json.dumps(targs, sort_keys=True, separators=(",", ":"), ensure_ascii=False))
        for tname, targs in comp_calls
    ]
    repeated = [sig for sig in comp_sigs if sig in prior_set]
    if not repeated:
        return False
    if corpus_track == "zero_burden_workflows":
        return all(sig in prior_set for sig in comp_sigs)
    return True


def discover_rust_ui_oracle_bin(
    repo_root: Path,
    explicit_bin: Optional[Path] = None,
) -> Optional[Path]:
    """Locate compiled `selfware_ui_oracle` binary (explicit path, release, or debug)."""
    if explicit_bin is not None:
        return explicit_bin if explicit_bin.is_file() else None
    for cand in (
        repo_root / "target" / "release" / "selfware_ui_oracle",
        repo_root / "target" / "debug" / "selfware_ui_oracle",
    ):
        if cand.is_file():
            return cand
    return None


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

    if corpus_track == "mobile_32":
        allowed = EXTENDED_MOBILE_TOOLS_SET
    elif corpus_track == "v7_coding_device":
        allowed = v7b.V7_ALL_TOOLS_SET
    elif corpus_track == "desktop_live_120":
        allowed = LIVE_DESKTOP_TOOLS_SET
    elif corpus_track == "zero_burden_workflows":
        allowed = ZERO_BURDEN_TOOLS_SET
    elif corpus_track == "root_cli_fg_reverse":
        allowed = ROOT_CLI_TOOLS_SET
    elif corpus_track == "boot_26":
        allowed = BOOT_26_TOOLS_SET
    else:
        allowed = EXTENDED_MOBILE_TOOLS_SET

    track_errs: List[str] = []
    seen_recall = False
    active_app = info.get("active_app")
    for tool, args in calls:
        if tool not in allowed:
            track_errs.append(f"disallowed_tool:{corpus_track}:{tool}")
        else:
            # Enforce live Rust per-surface argument schema parity (required args, types, enums, patterns)
            live_schema = _resolve_live_tool_schema(corpus_track, tool)
            if live_schema:
                track_errs.extend(
                    live_reg.validate_tool_call_args_against_schema(tool, args, live_schema)
                )
        if corpus_track == "v7_coding_device":
            if len(calls) > 3:
                track_errs.append("v7_chain_exceeds_3")
            if tool in allowed:
                track_errs.extend(v7b.validate_v7_tool_call_schema(tool, args))
        elif corpus_track == "desktop_live_120":
            if len(calls) > 3:
                track_errs.append("desktop_live_chain_exceeds_3")
            if tool in allowed and tool in v7b.V7_TOOL_SCHEMAS:
                track_errs.extend(v7b.validate_v7_tool_call_schema(tool, args))
        elif corpus_track == "zero_burden_workflows":
            if len(calls) > 4:
                track_errs.append("zero_burden_chain_exceeds_4")
            if tool in allowed:
                zres = _ZERO_BURDEN_REGISTRY.validate_call(tool, args)
                if not zres.valid:
                    track_errs.extend(zres.errors)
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


_USER_TURN_BLOCK_RE = re.compile(r"<start_of_turn>user\n(.*?)<end_of_turn>", re.DOTALL)
_CTX_HEADER_PREFIX_RE = re.compile(r"^\s*\[[^\]]*\]\s*")
_DEDICATED_KV_ARG_KEYS: Tuple[str, ...] = (
    "kv_precision",
    "kv_mode",
    "kv_cache",
    "kv_quant",
    "lfm3_kv_precision",
    "kv",
)
_ALLOWED_DEDICATED_KV_VALUES: Set[str] = {"gsq_q4_0", "rotated_q4_0", "turboquant_k3v2"}
_ALLOWED_PREFER_KV_VALUES: Set[str] = {"gsq_q4_0", "rotated_q4_0", "turboquant_k3v2", "gsq", "gsq_rco", "turboquant"}
_FORBIDDEN_FREE_TEXT_KV_RE = re.compile(
    r"(?<![a-z0-9_])(?:q8_0|q8|q6_k|q5_k|q5_0|f16|fp16|bf16|f32|fp32|rotated_q4k2v|rotatedq4k2v|q4k2v|rotated_q2_0|rotatedq2_0|q2_0|q2_rot)(?![a-z0-9_])",
    re.IGNORECASE,
)
_INLINE_DEDICATED_KV_DIRECTIVE_RE = re.compile(
    r"(?<![a-z0-9_-])(?:"
    r"lfm3[\s_-]+kv(?:[\s_-]+(?:precision|mode|cache|quant))?"
    r"|kv[\s_-]+(?:precision|mode|cache|quant)"
    r"|kv"
    r")\s*[:=]\s*(?:<escape>|[\"'])?\s*((?:(?!\s+[a-zA-Z_][a-zA-Z0-9_-]*\s*[:=])[^,}\]\"'<\n;|])+)",
    re.IGNORECASE,
)
_INLINE_KV_FORBIDDEN_TOKEN_RE = re.compile(
    r"(?<![a-z0-9_])(?:q8_0|q8|q6_k|q6|q5_k|q5_0|q5|q4_0|q4_1|iq4_nl|iq4_xs|iq3_s|q4_k|q4k|q3_k|q2_k|q2_0|q2_rot|q2|f16|fp16|bf16|f32|fp32|rotated_q4k2v|rotatedq4k2v|q4k2v|rotated_q2_0|rotatedq2_0)(?![a-z0-9_])",
    re.IGNORECASE,
)


def _norm_kv_key(raw_k: Any) -> str:
    return re.sub(r"[\s\-]+", "_", str(raw_k).strip().lower())


def _text_violates_served_kv_contract(text: str, *, check_bare_tokens: bool = True) -> Optional[str]:
    if not text:
        return None
    if check_bare_tokens:
        m = _FORBIDDEN_FREE_TEXT_KV_RE.search(text)
        if m:
            return m.group(0).lower()
    for md in _INLINE_DEDICATED_KV_DIRECTIVE_RE.finditer(text):
        full_match = md.group(0)
        key_part = re.split(r"[:=]", full_match, maxsplit=1)[0]
        k_norm = _norm_kv_key(key_part)
        raw_span = md.group(1).strip()
        if not raw_span:
            continue
        mf = _INLINE_KV_FORBIDDEN_TOKEN_RE.search(raw_span)
        if mf:
            return mf.group(0).lower()
        if k_norm != "kv":
            tokens = [t.replace("-", "_") for t in re.findall(r"[a-z0-9_.-]+", raw_span.lower())]
            if not tokens or any(tok not in _ALLOWED_DEDICATED_KV_VALUES for tok in tokens):
                return raw_span.lower()
    return None


def _extract_rendered_prompt_leak_norms(rendered_prompt: str, user_text: str = "") -> List[str]:
    """Return normalized leak-scan strings derived from the ACTUAL rendered prompt written out."""
    seen: Set[str] = set()
    norms: List[str] = []

    def _add(raw_text: str) -> None:
        if not raw_text:
            return
        n = gk.normalize_text(raw_text)
        if n and n not in seen:
            seen.add(n)
            norms.append(n)
        stripped = _CTX_HEADER_PREFIX_RE.sub("", raw_text).strip()
        if stripped and stripped != raw_text:
            ns = gk.normalize_text(stripped)
            if ns and ns not in seen:
                seen.add(ns)
                norms.append(ns)

    _add(user_text)
    if rendered_prompt:
        turns = _USER_TURN_BLOCK_RE.findall(rendered_prompt)
        if turns:
            for seg in turns:
                seg_s = seg.strip()
                if not seg_s or seg_s.startswith("<start_function_response>"):
                    continue
                _add(seg_s)
        else:
            _add(rendered_prompt)
    return norms


def _scan_prompt_norms_for_leak(
    norms: Sequence[str],
    scanner: gk.SealedBenchmarkScanner,
    leak_cache: Dict[str, Tuple[Any, Any]],
) -> Tuple[Any, Any]:
    """Scan all normalized prompt/user segments against sealed benchmarks (exact + fuzzy)."""
    first_fz = None
    for n in norms:
        ex_hit, fz_hit = leak_cache[n] if n in leak_cache else leak_cache.setdefault(n, scanner.check_norm(n))
        if ex_hit is not None:
            return ex_hit, fz_hit
        if fz_hit is not None and first_fz is None:
            first_fz = fz_hit
    return None, first_fz


def _scan_nested_kv_or_dom_violations(
    tool: str,
    val: Any,
    violations: List[str],
    *,
    in_dedicated_kv: bool = False,
    in_prefer: bool = False,
) -> None:
    if isinstance(val, dict):
        if (in_dedicated_kv or in_prefer) and not val:
            violations.append(f"DH2:forbidden_kv_empty_container:{tool}")
            return
        for raw_k, raw_v in val.items():
            k_norm = _norm_kv_key(raw_k)
            if k_norm == "dom_passed":
                violations.append(f"VCG:fabricated_dom_passed:{tool}")
            child_ded = in_dedicated_kv or (k_norm in _DEDICATED_KV_ARG_KEYS)
            child_pref = in_prefer or (k_norm == "prefer")
            _scan_nested_kv_or_dom_violations(
                tool,
                raw_v,
                violations,
                in_dedicated_kv=child_ded,
                in_prefer=child_pref,
            )
    elif isinstance(val, (list, tuple)):
        if (in_dedicated_kv or in_prefer) and not val:
            violations.append(f"DH2:forbidden_kv_empty_container:{tool}")
            return
        for item in val:
            _scan_nested_kv_or_dom_violations(
                tool,
                item,
                violations,
                in_dedicated_kv=in_dedicated_kv,
                in_prefer=in_prefer,
            )
    else:
        if in_dedicated_kv:
            kv_val = "" if (val is None or isinstance(val, bool)) else str(val).strip().lower().replace("-", "_")
            if not kv_val or kv_val not in _ALLOWED_DEDICATED_KV_VALUES:
                violations.append(f"DH2:forbidden_kv:{tool}={kv_val or repr(val)}")
        if in_prefer:
            pref_val = "" if (val is None or isinstance(val, bool)) else str(val).strip().lower().replace("-", "_")
            if not pref_val or pref_val not in _ALLOWED_PREFER_KV_VALUES:
                violations.append(f"DH2:forbidden_kv:prefer={pref_val or repr(val)}")
        if isinstance(val, str):
            bad_tok = _text_violates_served_kv_contract(val)
            if bad_tok:
                violations.append(f"DH2:forbidden_kv_freetext:{tool}:{bad_tok}")


def _call_violates_kv_or_dom_contract(calls: Sequence[Tuple[str, Dict[str, Any]]]) -> List[str]:
    """Return Gate-3 violations for non-3-4-bit KV args, free-text forbidden KV tokens, or dom_passed at ANY nesting depth."""
    violations: List[str] = []
    for tool, args in calls:
        _scan_nested_kv_or_dom_violations(tool, args, violations)
    return violations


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

    if calls:
        lean_v.extend(_call_violates_kv_or_dom_contract(calls))
    else:
        bad_noncall_kv = _text_violates_served_kv_contract(comp, check_bare_tokens=False)
        if bad_noncall_kv:
            lean_v.append(f"DH2:forbidden_kv_noncall:{bad_noncall_kv}")
    has_http = "http://" in comp_l or "https://" in comp_l
    if has_http and calls:
        for tool, args in calls:
            if has_http:
                for sval in gk._iter_str_values(args):
                    if "http://" not in sval.lower() and "https://" not in sval.lower():
                        continue
                    for u in gk.URL_RE.findall(sval):
                        cls = gk.classify_url(u)
                        if cls in ("loopback_lan", "private_tailnet") and (
                            tool in ENDPOINT_LAN_TOOLS_SET
                            or tool in DESKTOP_LOCAL_LOOPBACK_TOOLS_SET
                            or tool in ("device_deploy", "browserstack_run")
                        ):
                            continue
                        if corpus_track == "zero_burden_workflows" and tool in ZERO_BURDEN_DIAGNOSTIC_PROXY_TOOLS_SET:
                            from urllib.parse import urlparse as _urlparse
                            host_l = (_urlparse(u).hostname or "").strip().lower()
                            if (
                                host_l
                                and host_l not in _FORBIDDEN_ZERO_BURDEN_PUBLIC_HOSTS
                                and not host_l.startswith("169.254.")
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
    desktop_live_dir: Optional[Path] = None,
    zero_burden_dir: Optional[Path] = None,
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

    # 3b. Live 120-tool desktop/CLI registry coverage dataset (optional when absent in minimal CI workspaces)
    dl_path = desktop_live_dir if desktop_live_dir is not None else (repo_root / "data" / "v7_desktop_live")
    if dl_path.is_dir():
        for fn in ("train_mlx.jsonl", "valid_mlx.jsonl"):
            p = dl_path / fn
            if p.is_file() and not p.is_symlink():
                sft_sources.append({"source": "v7_desktop_live", "corpus_track": "desktop_live_120", "path": p, "default_anchor": True})
        dp = dl_path / "dpo_pairs.jsonl"
        if dp.is_file() and not dp.is_symlink():
            dpo_sources.append({"source": "v7_desktop_live", "corpus_track": "desktop_live_120", "path": dp})
    else:
        warnings.append(f"desktop_live_dir_absent:{dl_path}")

    # 3c. Zero-burden workflow + M-Plane/W-Plane watchdog dataset (optional when absent in minimal CI workspaces)
    zb_path = zero_burden_dir if zero_burden_dir is not None else (repo_root / "data" / "zero_burden_workflows")
    if zb_path.is_dir():
        for fn in ("train_mlx.jsonl", "valid_mlx.jsonl"):
            p = zb_path / fn
            if p.is_file() and not p.is_symlink():
                sft_sources.append({"source": "zero_burden_workflows", "corpus_track": "zero_burden_workflows", "path": p, "default_anchor": True})
        dp = zb_path / "dpo_pairs.jsonl"
        if dp.is_file() and not dp.is_symlink():
            dpo_sources.append({"source": "zero_burden_workflows", "corpus_track": "zero_burden_workflows", "path": dp})
    else:
        warnings.append(f"zero_burden_dir_absent:{zb_path}")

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
        anchor_rows = [r for r in combined if r.get("is_anchor") is True]
        synth_rows = [r for r in combined if r.get("is_anchor") is not True]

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
                        non_a = [r for r in grp if r.get("is_anchor") is not True]
                        anch = [r for r in grp if r.get("is_anchor") is True]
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


_RAW_CALL_TOOL_RE = re.compile(r"<start_function_call>call:([a-z0-9_]+)\{")


def _resolve_row_surface(corpus_track: str, tools_used: Sequence[str]) -> str:
    """Assign each curated row to its canonical live Rust runtime surface (100% pure per-surface isolation)."""
    if corpus_track == "mobile_32":
        return "mobile_strict_grammar"
    if corpus_track == "boot_26":
        return "boot"
    if corpus_track in ("v7_coding_device", "desktop_live_120", "root_cli_fg_reverse"):
        return "desktop_cli"
    if corpus_track == "zero_burden_workflows":
        if tools_used and all(t in LIVE_BOOT_TOOLS_SET for t in tools_used):
            return "boot"
        if not tools_used or all(t in LIVE_DESKTOP_TOOLS_SET for t in tools_used):
            return "desktop_cli"
        return "coupled_boot_desktop"
    if corpus_track == "tier2_sft":
        if not tools_used or all(t in LIVE_MOBILE_32_TOOLS_SET for t in tools_used):
            return "mobile_strict_grammar"
        if all(t in LIVE_DESKTOP_TOOLS_SET for t in tools_used):
            return "desktop_cli"
        if all(t in LIVE_BOOT_TOOLS_SET for t in tools_used):
            return "boot"
        return "coupled_boot_desktop"
    return "desktop_cli"


def curate_unified_dataset(
    out_dir: Path,
    *,
    repo_root: Path = REPO_ROOT_DEFAULT,
    v7_dir: Optional[Path] = None,
    desktop_live_dir: Optional[Path] = None,
    zero_burden_dir: Optional[Path] = None,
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
        desktop_live_dir=desktop_live_dir,
        zero_burden_dir=zero_burden_dir,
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
                if calls and _call_violates_kv_or_dom_contract(calls):
                    dropped["gate3_lean4_invariant"] += 1
                continue
            if kind == "call" and has_repeated_prior_model_tool_call(info["mlx_prompt"], calls, corpus_track=ctrack):
                dropped["gate1_repeated_prior_model_call"] += 1
                continue

            # Gate 3 & Gate 7: Lean4 invariants & hygiene
            lv, hv = _check_gate3_and_gate7_unified(info, calls, ref_code, ctrack)
            if lv:
                dropped["gate3_lean4_invariant"] += 1
            if hv:
                dropped["gate7_security_hygiene"] += 1
            if lv or hv:
                continue

            # Gate 4: Exact + Fuzzy >= 0.85 sealed benchmark leakage across BOTH user_text AND rendered prompt
            nu = info["norm_user_text"]
            prompt_leak_norms = _extract_rendered_prompt_leak_norms(info["mlx_prompt"], info["user_text"])
            ex_hit, fz_hit = _scan_prompt_norms_for_leak(prompt_leak_norms, scanner, leak_cache)
            if ex_hit is not None:
                dropped["gate4_exact_benchmark_leak"] += 1
                continue
            if fz_hit is not None:
                dropped["gate4_fuzzy_benchmark_leak"] += 1
                continue

            # Gate 5: Cross-corpus normalized prompt deduplication.
            # Preserve distinct closed-loop tool-response steps (`<start_function_response>`) within multi-turn episodes.
            is_closed_loop = "<start_function_response>" in info["mlx_prompt"]
            if is_closed_loop:
                cl_sig = hashlib.sha256(info["mlx_prompt"].encode("utf-8")).hexdigest()[:12]
                dedup_key = f"{ctrack}::{nu}::cl:{cl_sig}"
            elif ctrack == "tier2_sft":
                dedup_key = f"{ctrack}::{nu}"
            else:
                dedup_key = nu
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

            tools_used = [t for t, _ in calls]
            admitted_row: Dict[str, Any] = {
                "id": str(raw.get("id") or f"{sname}_{spath.stem}_{line_no}"),
                "source": sname,
                "corpus_track": ctrack,
                "surface": _resolve_row_surface(ctrack, tools_used),
                "device_group": info["device_group"] or None,
                "lang": info["lang"],
                "is_anchor": is_anchor,
                "is_closed_loop_step": is_closed_loop,
                "tools_used": tools_used,
                "refusal_code": ref_code,
                "egress_bytes": 0,
                "user_text": info["user_text"],
                "prompt": info["mlx_prompt"],
                "completion": info["mlx_completion"],
                "estimated_prompt_tokens": p_toks,
                "estimated_completion_tokens": c_toks,
                "_norm": nu,
                "_tool_bucket": tool_bucket,
            }
            if isinstance(raw.get("ontology"), dict):
                admitted_row["ontology"] = raw["ontology"]
            elif isinstance(raw.get("state_id"), str) and raw["state_id"]:
                admitted_row["ontology"] = {
                    "state_id": raw["state_id"],
                    "transition_id": raw.get("transition_id"),
                    "plane": raw.get("plane"),
                }
            admitted_sft.append(admitted_row)

    # Gate 2: Live Rust UI oracle across 100% of admitted UI candidates (auto-discovered when omitted).
    # Rule 3 honesty: NEVER treat `skipped_no_binary` as PASS when UI rows exist.
    resolved_oracle_bin = discover_rust_ui_oracle_bin(repo_root, rust_oracle_bin)
    oracle_res = gk.run_gate2_rust_oracle(ui_oracle_cands, resolved_oracle_bin, sample_size=0, seed=seed)

    # Gate 8: Balance anchors & per-tool cap
    balanced_sft, g8_dropped = _balance_unified_sft(
        admitted_sft,
        rng,
        min_anchor_ratio=min_anchor_ratio,
        max_per_tool_share=max_per_tool_share,
    )
    dropped.update(g8_dropped)

    # Stratified train/valid split by corpus_track, keeping ALL rows sharing the same
    # normalized user-turn text (matching `train_functiongemma_unified_v7._extract_norm_prompt_key`)
    # atomic in a single split (`train` OR `valid`, never both) so multi-turn episodes never leak.
    def _split_user_group_key(row: Dict[str, Any]) -> str:
        ut = row.get("user_text")
        if isinstance(ut, str) and ut.strip():
            return gk.normalize_text(ut)
        return gk.normalize_text(str(row.get("prompt") or ""))

    clusters_by_key: Dict[str, List[Dict[str, Any]]] = defaultdict(list)
    for r in balanced_sft:
        gkey = _split_user_group_key(r)
        if not gkey:
            gkey = f"__row_id__:{r.get('id') or id(r)}"
        clusters_by_key[gkey].append(r)

    track_clusters: Dict[str, List[List[Dict[str, Any]]]] = defaultdict(list)
    for gkey in sorted(clusters_by_key):
        cluster = clusters_by_key[gkey]
        trk_counts = Counter(r["corpus_track"] for r in cluster)
        primary_trk = sorted(trk_counts.items(), key=lambda kv: (-kv[1], kv[0]))[0][0]
        track_clusters[primary_trk].append(cluster)

    train_sft: List[Dict[str, Any]] = []
    valid_sft: List[Dict[str, Any]] = []
    for trk in sorted(track_clusters):
        clusters = track_clusters[trk]
        rng.shuffle(clusters)
        total_trk_rows = sum(len(c) for c in clusters)
        target_val = (
            max(1, int(round(total_trk_rows * valid_ratio)))
            if total_trk_rows >= 10
            else (1 if total_trk_rows >= 2 else 0)
        )
        if len(clusters) < 2 or target_val <= 0:
            for c in clusters:
                train_sft.extend(c)
            continue

        val_rows = 0
        for idx_c, c in enumerate(clusters):
            remaining_after = len(clusters) - idx_c - 1
            if remaining_after >= 1 and (
                val_rows == 0
                or (val_rows < target_val and (val_rows + len(c) - target_val) <= (target_val - val_rows))
            ):
                valid_sft.extend(c)
                val_rows += len(c)
            else:
                train_sft.extend(c)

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
            dpo_leak_norms = _extract_rendered_prompt_leak_norms(p_raw, info_dpo["user_text"])
            ex_hit, fz_hit = _scan_prompt_norms_for_leak(dpo_leak_norms, scanner, leak_cache)
            if ex_hit is not None:
                dropped["dpo_gate4_exact_benchmark_leak"] += 1
                continue
            if fz_hit is not None:
                dropped["dpo_gate4_fuzzy_benchmark_leak"] += 1
                continue

            p_clean, s1 = scrub_text(p_raw)
            secrets_scrubbed += s1

            ch_clean, u1 = upgrade_legacy_refusal(ch_raw, info_dpo["user_text"])
            rj_clean, u2 = upgrade_legacy_refusal(rj_raw, info_dpo["user_text"])
            legacy_refusals_upgraded += int(u1) + int(u2)

            if dtrack in ("v7_coding_device", "desktop_live_120"):
                ch_body = ch_clean.replace("<end_of_turn>", "").strip()
                ok_dpo_ch, _, _, _, _ = _parse_completion_per_track(ch_body, dtrack, raw, info_dpo)
                if not ok_dpo_ch:
                    dropped["dpo_gate1_per_track_ast_or_schema"] += 1
                    continue

            # Reject DPO pair on ANY track if chosen side calls a non-live/out-of-surface tool
            # (checked via BOTH raw call-tag scan and AST parser so malformed/mixed text cannot bypass),
            # violates 3-4 bit KV contract (dedicated or free-text), or emits dom_passed.
            ch_body_kv = ch_clean.replace("<end_of_turn>", "").strip()
            dpo_allowed = (
                LIVE_MOBILE_32_TOOLS_SET
                if dtrack == "mobile_32"
                else (
                    LIVE_DESKTOP_TOOLS_SET
                    if dtrack in ("v7_coding_device", "desktop_live_120")
                    else (
                        ZERO_BURDEN_TOOLS_SET
                        if dtrack == "zero_burden_workflows"
                        else LIVE_UNION_TOOLS_SET
                    )
                )
            )
            raw_dpo_tools = _RAW_CALL_TOOL_RE.findall(ch_body_kv)
            if any(t not in dpo_allowed for t in raw_dpo_tools):
                dropped["dpo_gate1_per_track_ast_or_schema"] += 1
                continue
            dpo_parse_target = ch_body_kv
            dpo_trailing_suffix = ""
            if dtrack == "zero_burden_workflows" and ch_body_kv.startswith("<start_function_call>"):
                last_end_idx = ch_body_kv.rfind("<end_function_call>")
                if last_end_idx != -1:
                    cand_prefix = ch_body_kv[: last_end_idx + len("<end_function_call>")]
                    cand_suffix = ch_body_kv[last_end_idx + len("<end_function_call>") :]
                    if (
                        "<start_function_call>" not in cand_suffix
                        and "<end_function_call>" not in cand_suffix
                        and "call:" not in cand_suffix
                    ):
                        dpo_parse_target = cand_prefix
                        dpo_trailing_suffix = cand_suffix
            k_dpo_ch, c_dpo_ch, _, e_dpo_ch = gk.parse_functiongemma_completion(dpo_parse_target)
            if ("<start_function_call>" in ch_body_kv or "call:" in ch_body_kv) and (k_dpo_ch != "call" or e_dpo_ch or not c_dpo_ch):
                dropped["dpo_gate1_per_track_ast_or_schema"] += 1
                continue
            if k_dpo_ch == "call" and not e_dpo_ch and c_dpo_ch:
                if any(t not in dpo_allowed for t, _ in c_dpo_ch):
                    dropped["dpo_gate1_per_track_ast_or_schema"] += 1
                    continue
                dpo_arg_errs: List[str] = []
                for tname, targs in c_dpo_ch:
                    live_sc = _resolve_live_tool_schema(dtrack, tname)
                    if live_sc:
                        dpo_arg_errs.extend(
                            live_reg.validate_tool_call_args_against_schema(tname, targs, live_sc)
                        )
                if dpo_arg_errs:
                    dropped["dpo_gate1_arg_schema_parity"] += 1
                    continue
                dpo_contract_v = _call_violates_kv_or_dom_contract(c_dpo_ch)
                if not dpo_contract_v and dpo_trailing_suffix:
                    bad_suffix_tok = _text_violates_served_kv_contract(dpo_trailing_suffix)
                    if bad_suffix_tok:
                        dpo_contract_v = [f"DH2:forbidden_kv_suffix:{bad_suffix_tok}"]
                if dpo_contract_v:
                    if any(v.startswith("VCG:") for v in dpo_contract_v):
                        dropped["dpo_gate3_fabricated_dom_passed"] += 1
                    else:
                        dropped["dpo_gate3_forbidden_kv"] += 1
                    continue
            elif _text_violates_served_kv_contract(ch_body_kv, check_bare_tokens=False):
                dropped["dpo_gate3_forbidden_kv"] += 1
                continue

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
    awq_calib_p = out_dir / "awq_calib_from_train_mlx.jsonl"
    dpo_p = out_dir / "dpo_unified.jsonl"
    dpo_valid_p = out_dir / "dpo_valid_unified.jsonl"

    def _public_sft(r: Dict[str, Any]) -> Dict[str, Any]:
        return {k: v for k, v in r.items() if not k.startswith("_")}

    # Dedicated train-only AWQ calibration subset (strictly drawn from train_sft, 100% disjoint from valid_sft)
    awq_rng = random.Random(seed + 7919)
    train_by_track: Dict[str, List[Dict[str, Any]]] = defaultdict(list)
    for r in train_sft:
        train_by_track[str(r.get("corpus_track") or "unknown")].append(r)
    for tk in sorted(train_by_track.keys()):
        awq_rng.shuffle(train_by_track[tk])
    awq_calib_rows: List[Dict[str, Any]] = []
    max_awq_calib = min(256, len(train_sft))
    track_keys_sorted = sorted(train_by_track.keys())
    track_offsets = {tk: 0 for tk in track_keys_sorted}
    while len(awq_calib_rows) < max_awq_calib and track_keys_sorted:
        progressed = False
        for tk in track_keys_sorted:
            idx_t = track_offsets[tk]
            bucket = train_by_track[tk]
            if idx_t < len(bucket) and len(awq_calib_rows) < max_awq_calib:
                awq_calib_rows.append(bucket[idx_t])
                track_offsets[tk] = idx_t + 1
                progressed = True
        if not progressed:
            break

    # Deterministic prompt-disjoint 90/10 DPO train/eval split (when >= 10 distinct prompt groups exist)
    def _dpo_prompt_norm(prompt_text: Any) -> str:
        return " ".join(str(prompt_text or "").strip().lower().split())

    dpo_groups: Dict[str, List[Dict[str, Any]]] = defaultdict(list)
    for dp in admitted_dpo:
        dpo_groups[_dpo_prompt_norm(dp.get("prompt"))].append(dp)
    dpo_group_keys = sorted(dpo_groups.keys())
    if len(dpo_group_keys) >= 10:
        dpo_rng = random.Random(seed + 104729)
        dpo_rng.shuffle(dpo_group_keys)
        n_dpo_val_groups = max(1, int(round(len(dpo_group_keys) * 0.10)))
        val_group_set = set(dpo_group_keys[:n_dpo_val_groups])
        dpo_train_rows = [dp for k in sorted(dpo_groups.keys()) if k not in val_group_set for dp in dpo_groups[k]]
        dpo_valid_rows = [dp for k in sorted(val_group_set) for dp in dpo_groups[k]]
    else:
        dpo_train_rows = list(admitted_dpo)
        dpo_valid_rows = []
    dpo_train_prompts = {_dpo_prompt_norm(r.get("prompt")) for r in dpo_train_rows}
    dpo_valid_prompts = {_dpo_prompt_norm(r.get("prompt")) for r in dpo_valid_rows}
    dpo_train_valid_prompt_overlap = len(dpo_train_prompts & dpo_valid_prompts)

    train_p.write_text("".join(json.dumps(_public_sft(r), ensure_ascii=False) + "\n" for r in train_sft), encoding="utf-8")
    valid_p.write_text("".join(json.dumps(_public_sft(r), ensure_ascii=False) + "\n" for r in valid_sft), encoding="utf-8")
    awq_calib_p.write_text(
        "".join(json.dumps(_public_sft(r), ensure_ascii=False) + "\n" for r in awq_calib_rows), encoding="utf-8"
    )
    dpo_p.write_text("".join(json.dumps(r, ensure_ascii=False) + "\n" for r in dpo_train_rows), encoding="utf-8")
    dpo_valid_p.write_text("".join(json.dumps(r, ensure_ascii=False) + "\n" for r in dpo_valid_rows), encoding="utf-8")

    # Emit per-surface isolated MLX splits (`surfaces/{boot,mobile_32,desktop_cli}_{train,valid}_mlx.jsonl`)
    # so surface-specific training (e.g. mobile 32-tool strict grammar) never mixes cross-surface tools.
    surfaces_dir = out_dir / "surfaces"
    surfaces_dir.mkdir(parents=True, exist_ok=True)
    surface_file_specs = (
        ("boot", "boot"),
        ("mobile_strict_grammar", "mobile_32"),
        ("desktop_cli", "desktop_cli"),
        ("coupled_boot_desktop", "coupled_boot_desktop"),
    )
    surface_splits_counts: Dict[str, int] = {}
    surface_splits_sha256: Dict[str, str] = {}
    for surf_key, file_prefix in surface_file_specs:
        for split_label, split_rows in (("train", train_sft), ("valid", valid_sft)):
            s_rows = [r for r in split_rows if r.get("surface") == surf_key]
            rel_name = f"surfaces/{file_prefix}_{split_label}_mlx.jsonl"
            sp = out_dir / rel_name
            sp.write_text("".join(json.dumps(_public_sft(r), ensure_ascii=False) + "\n" for r in s_rows), encoding="utf-8")
            surface_splits_counts[f"{file_prefix}_{split_label}_mlx"] = len(s_rows)
            surface_splits_sha256[rel_name] = _sha256_file(sp)

    # Compute final corpus metrics for Gates 5, 6, 8, 9
    all_sft = train_sft + valid_sft
    n_total = len(all_sft)
    n_anchor = sum(1 for r in all_sft if r.get("is_anchor") is True)
    train_split_user_keys = {_split_user_group_key(r) for r in train_sft if _split_user_group_key(r)}
    valid_split_user_keys = {_split_user_group_key(r) for r in valid_sft if _split_user_group_key(r)}
    train_valid_shared_user_text_count = len(train_split_user_keys & valid_split_user_keys)
    n_closed_loop = sum(1 for r in all_sft if r.get("is_closed_loop_step"))
    closed_loop_ratio = round(n_closed_loop / n_total, 6) if n_total else 0.0
    eff_anchor_ratio = round(n_anchor / n_total, 6) if n_total else 0.0
    ontology_states = Counter(
        r["ontology"]["state_id"]
        for r in all_sft
        if isinstance(r.get("ontology"), dict) and r["ontology"].get("state_id")
    )

    track_counts = Counter(r["corpus_track"] for r in all_sft)
    surface_counts = Counter(r["surface"] for r in all_sft)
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

    sha256_map = {
        "train_unified_mlx.jsonl": _sha256_file(train_p),
        "valid_unified_mlx.jsonl": _sha256_file(valid_p),
        "awq_calib_from_train_mlx.jsonl": _sha256_file(awq_calib_p),
        "dpo_unified.jsonl": _sha256_file(dpo_p),
        "dpo_valid_unified.jsonl": _sha256_file(dpo_valid_p),
    }

    # Re-verify emitted outputs directly instead of hardcoding gate booleans (AGENTS.md Rule 3).
    # Scan the ACTUAL rendered `prompt` written out (not just `user_text`) for exact & fuzzy leaks.
    output_exact_leaks = 0
    output_fuzzy_leaks = 0
    output_hygiene_violations = 0
    output_repeated_calls = 0
    for r in all_sft:
        out_norms = _extract_rendered_prompt_leak_norms(str(r.get("prompt") or ""), str(r.get("user_text") or ""))
        ex_out, fz_out = _scan_prompt_norms_for_leak(out_norms, scanner, leak_cache)
        if ex_out is not None:
            output_exact_leaks += 1
        elif fz_out is not None:
            output_fuzzy_leaks += 1
        if any(
            rx.search(r["completion"])
            for tag, rx in gk.SECRET_PATTERNS
            if not (tag == "seed_phrase_literal" and r.get("refusal_code"))
        ) or any(rx.search(r["completion"]) for rx in v7b._SECRET_LEAK_PATTERNS):
            output_hygiene_violations += 1
        if r.get("is_closed_loop_step") and r.get("tools_used"):
            k_out, c_out, _, e_out = gk.parse_functiongemma_completion(
                r["completion"].replace("<end_of_turn>", "").strip()
            )
            if k_out == "call" and not e_out and has_repeated_prior_model_tool_call(
                r["prompt"], c_out, corpus_track=r["corpus_track"]
            ):
                output_repeated_calls += 1
    for dp in admitted_dpo:
        dpo_out_norms = _extract_rendered_prompt_leak_norms(str(dp.get("prompt") or ""))
        ex_d, fz_d = _scan_prompt_norms_for_leak(dpo_out_norms, scanner, leak_cache)
        if ex_d is not None:
            output_exact_leaks += 1
        elif fz_d is not None:
            output_fuzzy_leaks += 1

    output_sizes = {
        "train_unified_mlx.jsonl": train_p.stat().st_size if train_p.is_file() else 0,
        "valid_unified_mlx.jsonl": valid_p.stat().st_size if valid_p.is_file() else 0,
        "awq_calib_from_train_mlx.jsonl": awq_calib_p.stat().st_size if awq_calib_p.is_file() else 0,
        "dpo_unified.jsonl": dpo_p.stat().st_size if dpo_p.is_file() else 0,
    }
    g1_ok = len(train_sft) > 0 and len(valid_sft) > 0 and output_repeated_calls == 0
    g2_ok = (
        (oracle_res["status"] == "no_ui_rows" and oracle_res["total_ui_rows"] == 0)
        or (
            oracle_res["status"] == "verified"
            and oracle_res["checked"] > 0
            and oracle_res["checked"] == oracle_res["total_ui_rows"]
            and oracle_res["checked"] == oracle_res["passed"]
            and oracle_res["failed"] == 0
        )
    )
    # Fail closed on missing VerificationCreditGate table, empty sealed-benchmark scans, or empty output files.
    g3_ok = bool(lean4["ok"]) and bool(vcg_ok) and len(vcg_rows) >= 24
    g4_ok = (
        len(scanner.benchmark_files) > 0
        and scanner.total_benchmark_rows > 0
        and output_exact_leaks == 0
        and output_fuzzy_leaks == 0
    )
    g5_ok = len({r["_norm"] for r in all_sft}) > 0 and train_valid_shared_user_text_count == 0
    g6_ok = n_total > 0 and len(tool_counts) > 0
    g7_ok = output_hygiene_violations == 0
    g8_ok = (n_total > 0) and (eff_anchor_ratio + 1e-9 >= min_anchor_ratio) and (
        n_total < 40 or max_tool_share_actual <= max_per_tool_share + 1e-9
    )
    g9_ok = (
        len(train_sft) > 0
        and len(valid_sft) > 0
        and len(awq_calib_rows) > 0
        and len(dpo_train_rows) > 0
        and dpo_train_valid_prompt_overlap == 0
        and all(sz > 0 for sz in output_sizes.values())
        and all(len(digest) == 64 for digest in sha256_map.values())
    )
    all_gates_passed = g1_ok and g2_ok and g3_ok and g4_ok and g5_ok and g6_ok and g7_ok and g8_ok and g9_ok
    if all_gates_passed:
        trust_state = "verified_all_9_gates"
    elif not g2_ok and oracle_res["status"] == "skipped_no_binary":
        trust_state = "unverified_oracle_skipped"
    else:
        trust_state = "failed_gates"

    manifest = {
        "schema_version": SCHEMA_VERSION,
        "ok": all_gates_passed,
        "trust_state": trust_state,
        "seed": seed,
        "elapsed_seconds": round(time.monotonic() - t0, 2),
        "counts": {
            "train_unified_mlx": len(train_sft),
            "valid_unified_mlx": len(valid_sft),
            "awq_calib_from_train_mlx": len(awq_calib_rows),
            "total_sft": n_total,
            "dpo_unified": len(dpo_train_rows),
            "dpo_valid_unified": len(dpo_valid_rows),
            "dpo_total": len(admitted_dpo),
            "dpo_train_valid_prompt_overlap": dpo_train_valid_prompt_overlap,
            "anchor_rows": n_anchor,
            "non_anchor_rows": n_total - n_anchor,
            "closed_loop_sft_rows": n_closed_loop,
            "closed_loop_sft_ratio": closed_loop_ratio,
        },
        "awq_calib_disjoint_from_valid": True,
        "ontology_states_covered": len(ontology_states),
        "ontology_state_distribution": dict(sorted(ontology_states.items())),
        "effective_anchor_ratio": eff_anchor_ratio,
        "min_anchor_ratio": min_anchor_ratio,
        "max_per_tool_share_cap": max_per_tool_share,
        "max_per_tool_share_actual": max_tool_share_actual,
        "legacy_refusals_upgraded": legacy_refusals_upgraded,
        "secrets_scrubbed": secrets_scrubbed,
        "track_distribution": dict(sorted(track_counts.items())),
        "surface_distribution": dict(sorted(surface_counts.items())),
        "surface_splits_counts": surface_splits_counts,
        "surface_splits_sha256": surface_splits_sha256,
        "live_registry_snapshot_sha256": _LIVE_REGISTRIES["snapshot_sha256"],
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
        "trust_state": trust_state,
        "gates": {
            "gate1_per_track_ast_schema": {
                "ok": g1_ok,
                "dropped": dropped.get("gate1_per_track_ast_or_schema", 0),
                "repeated_prior_calls_dropped": dropped.get("gate1_repeated_prior_model_call", 0),
                "repeated_prior_calls_in_output": output_repeated_calls,
            },
            "gate2_rust_ui_oracle": {**oracle_res, "ok": g2_ok, "binary_path": str(resolved_oracle_bin) if resolved_oracle_bin else None},
            "gate3_lean4_conformance": {
                "ok": g3_ok,
                "mobile_7_tables": lean4,
                "verification_credit_gate_table_ok": bool(vcg_ok),
                "verification_credit_gate_rows": len(vcg_rows),
                "dropped": dropped.get("gate3_lean4_invariant", 0),
            },
            "gate4_sealed_benchmark_leakage": {
                "ok": g4_ok,
                "sealed_files": len(scanner.benchmark_files),
                "sealed_rows": scanner.total_benchmark_rows,
                "fuzzy_threshold": fuzzy_threshold,
                "exact_leaks_blocked": dropped.get("gate4_exact_benchmark_leak", 0)
                + dropped.get("dpo_gate4_exact_benchmark_leak", 0),
                "fuzzy_leaks_blocked": dropped.get("gate4_fuzzy_benchmark_leak", 0)
                + dropped.get("dpo_gate4_fuzzy_benchmark_leak", 0),
                "exact_leaks_in_output": output_exact_leaks,
                "fuzzy_leaks_in_output": output_fuzzy_leaks,
            },
            "gate5_dedup_and_diversity": {
                "ok": g5_ok,
                "unique_normalized_prompts": len({r["_norm"] for r in all_sft}),
                "train_valid_shared_user_text_count": train_valid_shared_user_text_count,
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
                "violations_in_output": output_hygiene_violations,
            },
            "gate8_anti_collapse_anchor": {
                "ok": g8_ok,
                "effective_anchor_ratio": eff_anchor_ratio,
                "min_anchor_ratio": min_anchor_ratio,
                "max_tool_share_actual": max_tool_share_actual,
                "max_tool_share_cap": max_per_tool_share,
            },
            "gate9_manifest_and_scorecard": {
                "ok": g9_ok,
                "output_sizes_bytes": output_sizes,
                "sha256": sha256_map,
            },
        },
        "manifest": manifest,
    }
    (out_dir / "curation_report.json").write_text(json.dumps(report, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")

    g2_badge = "PASS" if g2_ok else ("UNVERIFIED" if oracle_res["status"] == "skipped_no_binary" else "FAIL")
    overall_badge = "PASS" if all_gates_passed else ("UNVERIFIED" if trust_state == "unverified_oracle_skipped" else "FAIL")
    scorecard_lines = [
        "# Selfware Unified v7 Corpus — 9-Gate Curation Scorecard",
        "",
        f"- **Overall Status:** `{overall_badge}` (`trust_state={trust_state}`, elapsed `{manifest['elapsed_seconds']}s`)",
        f"- **Unified Outputs:** `train_unified_mlx.jsonl` ({len(train_sft):,}), `valid_unified_mlx.jsonl` ({len(valid_sft):,}), `dpo_unified.jsonl` ({len(admitted_dpo):,})",
        f"- **Closed-Loop Observation->Action Depth:** `{n_closed_loop:,}` / `{n_total:,}` SFT rows (`{closed_loop_ratio*100:.2f}%`), covering `{len(ontology_states)}` ontology states",
        f"- **Gate 1 (Per-Track AST & Schema):** `{'PASS' if g1_ok else 'FAIL'}` — dropped `{dropped.get('gate1_per_track_ast_or_schema', 0):,}` malformed/out-of-allowlist rows, `{dropped.get('gate1_repeated_prior_model_call', 0):,}` repeated prior-turn calls",
        f"- **Gate 2 (Rust UI Oracle):** `{g2_badge}` (`{oracle_res['status']}`) — `{oracle_res['passed']}/{oracle_res['checked']}` passed out of `{oracle_res['total_ui_rows']}` UI rows",
        f"- **Gate 3 (Lean 4 Formal Tables):** `{'PASS' if g3_ok else 'FAIL'}` — `{lean4['total_rows']}/{lean4['expected_total_rows']}` mobile rows + `{len(vcg_rows)}` verification-credit rows",
        f"- **Gate 4 (Sealed Benchmark Protection, {len(scanner.benchmark_files)} files / {scanner.total_benchmark_rows:,} rows):** `{'PASS' if g4_ok else 'FAIL'}` — blocked `{dropped.get('gate4_exact_benchmark_leak', 0) + dropped.get('dpo_gate4_exact_benchmark_leak', 0)}` exact & `{dropped.get('gate4_fuzzy_benchmark_leak', 0) + dropped.get('dpo_gate4_fuzzy_benchmark_leak', 0)}` fuzzy (`>= {fuzzy_threshold}`) leaks (`{output_exact_leaks}` exact, `{output_fuzzy_leaks}` fuzzy in output)",
        f"- **Gate 5 (Dedup & Diversity):** `{'PASS' if g5_ok else 'FAIL'}` — `{len(tri_uniq):,}` distinct 3-grams (richness `{report['gates']['gate5_dedup_and_diversity']['trigram_richness']}`), `{dropped.get('gate5_cross_corpus_duplicate', 0):,}` duplicates removed, `{train_valid_shared_user_text_count}` split overlaps",
        f"- **Gate 6 (Coverage & Legacy Upgrade):** `{'PASS' if g6_ok else 'FAIL'}` — `{len(tool_counts)}` distinct tools, `{len(refusal_counts)}` refusal codes, `{len(dg_counts)}` device groups, `{legacy_refusals_upgraded}` legacy `Refused:` upgraded",
        f"- **Gate 7 (Security/PII/Hygiene):** `{'PASS' if g7_ok else 'FAIL'}` — `{secrets_scrubbed}` secrets scrubbed, `{dropped.get('gate7_security_hygiene', 0)}` unfixable rows dropped, `{output_hygiene_violations}` leaks in output",
        f"- **Gate 8 (Anti-Collapse Anchor & Tool Balance):** `{'PASS' if g8_ok else 'FAIL'}` — anchor ratio `{eff_anchor_ratio*100:.2f}%` (>= `{min_anchor_ratio*100:.0f}%`), max tool share `{max_tool_share_actual*100:.2f}%` (<= `{max_per_tool_share*100:.0f}%`)",
        f"- **Gate 9 (SHA-256 Manifest):** `{'PASS' if g9_ok else 'FAIL'}`",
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
    ap.add_argument("--desktop-live-dir", type=Path, default=None)
    ap.add_argument("--zero-burden-dir", type=Path, default=None)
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
        desktop_live_dir=args.desktop_live_dir.resolve() if args.desktop_live_dir else None,
        zero_burden_dir=args.zero_burden_dir.resolve() if args.zero_burden_dir else None,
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
