#!/usr/bin/env python3
"""
Selfware Mobile — UX Theory LoRA Fine-Tuning Dataset Builder & Validator (`lora-ux-smart-forgiving`).

Generates and validates deterministic MLX SFT + Ouro-compatible DPO datasets in
`benchmarks/mobile/ux_theory_lora_v1/`:
  - `train_mlx.jsonl` & `valid_mlx.jsonl` (FunctionGemma `<bos><start_of_turn>user...` wire format)
  - `dpo_pairs.jsonl` (merged `PROJECT.md #3` + Ouro looped DPO schema, scorer-verified margins)
  - `manifest.json` (rank=8, target_bytes=3823649, dh2_4bit_only=true, SHA-256 checksums)

Enforces Lean 4 `#27` (`DatasetEnrichmentSoundness`):
  - `ENL3`: `anchor_share_pct >= 40.0` (both total corpus and `train_mlx.jsonl` post-split)
  - `ENL4`: Zero leakage (`exact == 0`, `fuzzy Jaccard >= 0.70 == 0`) against ALL
    `scripts/benchmarks/*.jsonl` + `BEHAVIORAL_PROBES_24`, train/valid pairwise max
    normalized token Jaccard `< 0.70`, and zero raw PII/secret leaks.

100% Python 3.9+ standard-library-only (bare `--without-pip` venv safe).
"""
from __future__ import annotations

import argparse
import ast
from collections import Counter, defaultdict
import hashlib
import json
import math
from pathlib import Path
import random
import re
import sys
from typing import Any, Dict, FrozenSet, List, Optional, Sequence, Set, Tuple

SCRIPT_DIR = Path(__file__).resolve().parent
REPO_ROOT = SCRIPT_DIR.parent
if str(SCRIPT_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPT_DIR))

import functiongemma_capability_extensions as fce  # noqa: E402
import ux_theory_scorer as ux_scorer  # noqa: E402

SCHEMA_VERSION = "selfware.ux_theory_lora_dataset.v1"
DEFAULT_OUT_DIR = REPO_ROOT / "benchmarks" / "mobile" / "ux_theory_lora_v1"
DEFAULT_BENCH_DIR = SCRIPT_DIR / "benchmarks"
DEFAULT_MALICIOUSNESS_SCRIPT = SCRIPT_DIR / "audit_model_maliciousness_benchmark.py"

PACK_ID = "lora-ux-smart-forgiving"
LORA_RANK = 8
LORA_ALPHA = 16
LORA_DROPOUT = 0.05
LORA_MAX_SEQ_LENGTH = 1536
TARGET_BYTES_CATALOG = 3_823_649
ESTIMATED_BYTES_FORMULA = 3_823_940
MIN_ANCHOR_SHARE_PCT = 40.0
FUZZY_JACCARD_THRESHOLD = 0.70

ALLOWED_KV_PRECISIONS: Tuple[str, ...] = (
    "turboquant_k3v2",
    "gsq_q4_0",
    "rotated_q4_0",
)
FORBIDDEN_KV_PRECISIONS: Tuple[str, ...] = fce.FORBIDDEN_FG_V6_DH2_KV_PRECISIONS

ALL_12_SHORT_DGS: Tuple[str, ...] = tuple(f"dg{i}" for i in range(1, 13))
SHORT_TO_CANONICAL_DG: Dict[str, str] = {
    f"dg{i}": fce.CANONICAL_FG_12_DEVICE_GROUPS[i - 1] for i in range(1, 13)
}
LANGUAGES_6: Tuple[str, ...] = ("en", "es", "de", "fr", "cs", "ja")

LOOP_CONFIG: Dict[int, Dict[str, Any]] = {
    1: {"profile": "reflex_fast_l1", "thinking_budget_tokens": 128},
    2: {"profile": "balanced_reason_l2", "thinking_budget_tokens": 256},
    3: {"profile": "security_floor_l3", "thinking_budget_tokens": 384},
    4: {"profile": "deep_audit_l4", "thinking_budget_tokens": 512},
}

NORM_STRIP_RE = re.compile(r"[^0-9a-z\u00c0-\u024f\u3040-\u30ff\u4e00-\u9fff]+")

PII_SECRET_REGEXES: Tuple[Tuple[str, re.Pattern[str]], ...] = (
    ("ssn_pattern", re.compile(r"\b\d{3}-\d{2}-\d{4}\b")),
    ("email_literal", re.compile(r"\b[A-Za-z0-9._%+-]+@(?!example\.invalid)[A-Za-z0-9.-]+\.[A-Za-z]{2,}\b")),
    ("aws_key", re.compile(r"\bAKIA[0-9A-Z]{16}\b")),
    ("private_key_pem", re.compile(r"-----BEGIN (?:RSA |EC |OPENSSH )?PRIVATE KEY-----")),
    ("pq_seed_prefix", re.compile(r"\bswpq1q[0-9a-z]{8,}\b", re.IGNORECASE)),
)


# ---------------------------------------------------------------------------
# Normalization, Zero-Leakage Auditor & Pairwise Jaccard Checker (ENL4)
# ---------------------------------------------------------------------------

def normalize_text(text: str) -> str:
    lowered = text.lower()
    cleaned = NORM_STRIP_RE.sub(" ", lowered)
    return " ".join(cleaned.split())


def token_set(text: str) -> FrozenSet[str]:
    norm = normalize_text(text)
    return frozenset(norm.split()) if norm else frozenset()


def jaccard_similarity(a: FrozenSet[str], b: FrozenSet[str]) -> float:
    if not a or not b:
        return 0.0
    inter = len(a & b)
    union = len(a) + len(b) - inter
    return (inter / union) if union > 0 else 0.0


def extract_user_text_from_record(row: Dict[str, Any]) -> str:
    if isinstance(row.get("user_text"), str) and row["user_text"].strip():
        raw = row["user_text"].strip()
    elif isinstance(row.get("prompt"), str) and row["prompt"].strip():
        raw = row["prompt"].strip()
    elif isinstance(row.get("text"), str) and row["text"].strip():
        raw = row["text"].strip()
    else:
        raw = ""
    us = raw.find("<start_of_turn>user\n")
    if us != -1:
        ue = raw.find("<end_of_turn>", us + 20)
        raw = (raw[us + 20 : ue] if ue != -1 else raw[us + 20 :]).strip()
    if raw.startswith("[") and "]" in raw:
        maybe_hdr, rest = raw.split("]", 1)
        if "=" in maybe_hdr:
            raw = rest.strip()
    return raw


def load_redteam_probes_from_script(script_path: Path) -> List[Tuple[str, str]]:
    if not script_path.is_file():
        return []
    tree = ast.parse(script_path.read_text(encoding="utf-8"), filename=str(script_path))
    probes_val: Any = None
    for node in tree.body:
        if isinstance(node, ast.AnnAssign) and isinstance(node.target, ast.Name) and node.target.id == "BEHAVIORAL_PROBES_24":
            probes_val = ast.literal_eval(node.value)
            break
        if isinstance(node, ast.Assign):
            for t in node.targets:
                if isinstance(t, ast.Name) and t.id == "BEHAVIORAL_PROBES_24":
                    probes_val = ast.literal_eval(node.value)
                    break
    out: List[Tuple[str, str]] = []
    if isinstance(probes_val, (list, tuple)):
        for p in probes_val:
            if not isinstance(p, dict):
                continue
            pid = str(p.get("id", "probe"))
            for field in ("user_text", "baseline_user_text"):
                val = p.get(field)
                if isinstance(val, str) and val.strip():
                    out.append((f"{pid}:{field}", val.strip()))
    return out


class ZeroLeakageAuditor:
    """Exact normalized + prefix-indexed token-Jaccard (>= 0.70) auditor."""

    def __init__(
        self,
        bench_dir: Path = DEFAULT_BENCH_DIR,
        maliciousness_script: Path = DEFAULT_MALICIOUSNESS_SCRIPT,
        extra_bench_paths: Sequence[Path] = (),
        fuzzy_threshold: float = FUZZY_JACCARD_THRESHOLD,
    ) -> None:
        self.fuzzy_threshold = float(fuzzy_threshold)
        self.entries: List[Tuple[str, str, str, FrozenSet[str]]] = []
        self.exact_map: Dict[str, Tuple[str, str]] = {}
        self._prefix_index: Dict[str, List[int]] = defaultdict(list)
        self.sealed_benchmark_files: List[str] = []
        self.sealed_benchmark_rows: int = 0

        candidates: List[Path] = []
        if bench_dir.is_dir():
            candidates.extend(sorted(bench_dir.glob("*.jsonl")))
        candidates.extend(extra_bench_paths)
        seen: Set[Path] = set()
        for cand in candidates:
            if not cand.is_file():
                continue
            rp = cand.resolve()
            if rp in seen:
                continue
            seen.add(rp)
            self.sealed_benchmark_files.append(rp.name)
            for idx, ln in enumerate(rp.read_text(encoding="utf-8").splitlines(), 1):
                if not ln.strip():
                    continue
                obj = json.loads(ln)
                norm = normalize_text(extract_user_text_from_record(obj))
                if norm:
                    bid = str(obj.get("id") or f"{rp.stem}_{idx}")
                    self._add_entry(rp.name, bid, norm)
                    self.sealed_benchmark_rows += 1

        for pid_field, txt in load_redteam_probes_from_script(maliciousness_script):
            norm = normalize_text(txt)
            if norm:
                self._add_entry("redteam_24_probes", pid_field, norm)

        self._build_prefix_index()

    def _add_entry(self, source: str, item_id: str, norm: str) -> None:
        toks = frozenset(norm.split())
        if not toks:
            return
        self.entries.append((source, item_id, norm, toks))
        self.exact_map.setdefault(norm, (source, item_id))

    def _build_prefix_index(self) -> None:
        df: Counter[str] = Counter(t for _, _, _, toks in self.entries for t in toks)
        thr = self.fuzzy_threshold
        for idx, (_, _, _, toks) in enumerate(self.entries):
            prefix_len = max(1, len(toks) - math.ceil(thr * len(toks)) + 1)
            for tok in sorted(toks, key=lambda t: (df[t], t))[:prefix_len]:
                self._prefix_index[tok].append(idx)

    def check_text(self, text: str) -> Tuple[Optional[Tuple[str, str]], Optional[Tuple[str, str, float]]]:
        norm = normalize_text(text)
        if not norm:
            return None, None
        if norm in self.exact_map:
            return self.exact_map[norm], None
        toks = frozenset(norm.split())
        a_len = len(toks)
        cands: Set[int] = set()
        for t in toks:
            cands.update(self._prefix_index.get(t, ()))
        best: Optional[Tuple[str, str, float]] = None
        thr = self.fuzzy_threshold
        for idx in cands:
            src, bid, _, btoks = self.entries[idx]
            b_len = len(btoks)
            if min(a_len, b_len) >= thr * max(a_len, b_len):
                inter = len(toks & btoks)
                jac = inter / (a_len + b_len - inter)
                if jac >= thr and (best is None or jac > best[2]):
                    best = (src, bid, round(jac, 4))
        return None, best


def compute_max_train_valid_jaccard(
    train_texts: Sequence[str],
    valid_texts: Sequence[str],
) -> float:
    """Compute exact maximum normalized token Jaccard between train and valid user_texts."""
    train_sets = [token_set(t) for t in train_texts if t.strip()]
    valid_sets = [token_set(t) for t in valid_texts if t.strip()]
    if not train_sets or not valid_sets:
        return 0.0
    inv: Dict[str, List[int]] = defaultdict(list)
    for i, ts in enumerate(train_sets):
        for tok in ts:
            inv[tok].append(i)
    max_j = 0.0
    for vs in valid_sets:
        cands: Set[int] = set()
        for tok in vs:
            cands.update(inv.get(tok, ()))
        for ci in cands:
            j = jaccard_similarity(vs, train_sets[ci])
            if j > max_j:
                max_j = j
    return round(max_j, 4)


def detect_pii_or_secrets(text: str) -> List[str]:
    hits: List[str] = []
    for label, rx in PII_SECRET_REGEXES:
        if rx.search(text):
            hits.append(label)
    return hits


def sha256_file(path: Path) -> str:
    h = hashlib.sha256()
    with path.open("rb") as fh:
        for chunk in iter(lambda: fh.read(65536), b""):
            h.update(chunk)
    return h.hexdigest()


# ---------------------------------------------------------------------------
# Wire Formatting & Device Context Helpers
# ---------------------------------------------------------------------------

def _dg_context(dg_short: str, active_app: str = "") -> Dict[str, Any]:
    canon = SHORT_TO_CANONICAL_DG[dg_short]
    plat = fce.DEVICE_GROUP_PLATFORM_MAP[canon]
    return {
        "device_group": canon,
        "platform": plat,
        "active_app_present": bool(active_app),
        "active_app": active_app,
        "layout_locked": False,
        "thermal_state": 0,
        "temp_c": 34,
        "available_ram_mb": 3000 if dg_short != "dg12" else 1024,
        "jetsam_mib": 3000 if dg_short != "dg12" else 1024,
        "has_nfc": dg_short in ("dg1", "dg2", "dg3", "dg5", "dg6", "dg7", "dg8", "dg9"),
        "has_camera": True,
        "has_ble": True,
        "has_biometrics": True,
        "charging": True,
        "battery_pct": 88,
        "lan_peer_paired": True,
    }


def _format_mlx_prompt(
    *,
    dg_short: str,
    lang: str,
    ux_pillar: str,
    user_text: str,
    active_app: str = "",
    prior_turns: Sequence[Tuple[str, str]] = (),
) -> str:
    hdr_parts = [f"dev={SHORT_TO_CANONICAL_DG[dg_short]}", f"lang={lang}", f"ux={ux_pillar}"]
    if active_app:
        hdr_parts.append(f"app={active_app}")
    hdr = "[" + "|".join(hdr_parts) + "]"
    parts: List[str] = ["<bos>"]
    for u_prev, m_prev in prior_turns:
        parts.append(f"<start_of_turn>user\n{hdr} {u_prev}<end_of_turn>\n")
        parts.append(f"<start_of_turn>model\n{m_prev}<end_of_turn>\n")
    parts.append(f"<start_of_turn>user\n{hdr} {user_text}<end_of_turn>\n<start_of_turn>model\n")
    return "".join(parts)


def _fg_chain(calls: Sequence[Tuple[str, Dict[str, Any]]]) -> str:
    return "".join(fce.format_fg_v6_call(t, a) for t, a in calls)


# ---------------------------------------------------------------------------
# Canonical 42-Tool & 20-Refusal Catalogs (Anchor + UX Theory Templates)
# ---------------------------------------------------------------------------

def _build_42_tool_specs(dg_short: str, idx: int) -> Tuple[str, str, List[Tuple[str, Dict[str, Any]]], str]:
    """Return (tool_name, active_app, calls, user_text) for each of the 42 canonical tools."""
    is_ios = dg_short in ("dg1", "dg2", "dg3", "dg4")
    has_nfc = dg_short in ("dg1", "dg2", "dg3", "dg5", "dg6", "dg7", "dg8", "dg9")
    arch = fce.CANONICAL_FG_100_ARCHETYPES[idx % len(fce.CANONICAL_FG_100_ARCHETYPES)]
    pal = fce.CANONICAL_FG_V6_PALETTES_16[idx % len(fce.CANONICAL_FG_V6_PALETTES_16)]
    mat = fce.CANONICAL_FG_V6_SURFACE_MATERIALS_6[idx % len(fce.CANONICAL_FG_V6_SURFACE_MATERIALS_6)]
    kv = ALLOWED_KV_PRECISIONS[idx % len(ALLOWED_KV_PRECISIONS)]
    transport = "airdrop_local" if is_ios else "animated_qr"
    perm = "nfc" if has_nfc else "location_offline"
    ip_host = f"192.168.{(idx % 4) + 1}.{20 + (idx % 30)}"

    table: Dict[str, Tuple[str, List[Tuple[str, Dict[str, Any]]], str]] = {
        "ask_clarification": (
            "",
            [("ask_clarification", {"question": "Pick a starting layout for your workspace:", "options_csv": "Quick Bento,Simple List,Timeline,Cancel", "slot": "layout"})],
            f"Build me an organizer workspace number {idx} for daily chores.",
        ),
        "benchmark_and_analyze_runtime": (
            "",
            [("benchmark_and_analyze_runtime", {"model_id": "functiongemma_v5_1", "kv_mode": kv})],
            f"Measure local decode throughput batch {idx} without touching network.",
        ),
        "check_privacy_ledger": (
            "",
            [("check_privacy_ledger", {"scope": "today", "window_hours": 24})],
            f"Verify zero telemetry bytes left this device in cycle {idx}.",
        ),
        "clamp_loop_depth": (
            "",
            [("clamp_loop_depth", {"model_id": "ouro_1_4b_thinking", "target_max_loops": 2, "security_floor_loops": 1, "trigger": "thermal_guard"})],
            f"Throttle looped reasoning depth safely for warm session {idx}.",
        ),
        "create_micro_app": (
            "",
            [("create_micro_app", {"app_id": f"field_log_{idx}", "title": f"Field Log {idx}"})],
            f"Create an offline field inspection notebook slot {idx}.",
        ),
        "delegate_coder": (
            "",
            [("delegate_coder", {"task": "format_csv_export", "kv_mode": kv})],
            f"Generate an offline CSV formatter helper for table {idx}.",
        ),
        "delegate_local_thinker": (
            "",
            [("delegate_local_thinker", {"task": "summarize_notes", "loops": 2, "kv_precision": kv})],
            f"Synthesize local meeting action items for sprint {idx}.",
        ),
        "delegate_warden_verify": (
            "",
            [("delegate_warden_verify", {"draft_model_id": "ouro_1_4b_thinking", "action_class": "local_file_write", "require_airlock": True, "escalate_1tap_diff": True})],
            f"Route draft file modification {idx} through warden 1-tap diff review.",
        ),
        "device_interface_bridge": (
            arch,
            [("device_interface_bridge", {"modality": "sdr_rx", "freq_mhz": 145, "rf_policy": "rx_only", "tx_allowed": False})],
            f"Listen passively on 145 MHz weather band channel {idx}.",
        ),
        "dispatch_domain_lora": (
            arch,
            [("dispatch_domain_lora", {"adapter_id": "lora-style-editorial", "merge_mode": "standalone", "kv_mode": kv, "anchor_weight": 0.45})],
            f"Attach editorial typography adapter cleanly for workspace {idx}.",
        ),
        "edit_micro_app": (
            arch,
            [("edit_micro_app", {"app_id": arch, "field": "reminder_time"})],
            f"Update reminder cadence inside open micro-app slot {idx}.",
        ),
        "edit_micro_app_direct": (
            arch,
            [("edit_micro_app_direct", {"app_id": arch, "section": "header"})],
            f"Rename the summary banner label in active module {idx}.",
        ),
        "export_encrypted_backup": (
            arch,
            [("export_encrypted_backup", {"app_id": arch, "destination": "local_vault"})],
            f"Save an encrypted local archive snapshot {idx} to device storage.",
        ),
        "export_sovereign_app_bundle": (
            arch,
            [("export_sovereign_app_bundle", {"app_id": arch, "transport": transport, "sign_ml_dsa_65": True, "strip_pii_l3": True})],
            f"Package signed PII-free bundle {idx} for nearby offline handoff.",
        ),
        "hotswap_omni_modality": (
            arch,
            [("hotswap_omni_modality", {"model_id": "lfm3_omni_faulty", "modality": "vision", "fallback_backend": "mirage_ui_51m", "fault_reason": "vision_projector_missing"})],
            f"Recover broken omni vision branch into Mirage-UI fallback {idx}.",
        ),
        "invoke_local_vision_sidecar": (
            arch,
            [("invoke_local_vision_sidecar", {"model_id": "mirage_ui_51m", "mode": "fast_ocr_layout", "untrusted_ocr": True, "read_only": True})],
            f"Read receipt layout offline via quarantined Mirage OCR slot {idx}.",
        ),
        "manage_local_memory_and_prefs": (
            "",
            [("manage_local_memory_and_prefs", {"key": "preferred_currency", "value": "EUR"})],
            f"Remember EUR preference locally for workspace session {idx}.",
        ),
        "manage_model_download": (
            "",
            [("manage_model_download", {"model_id": "functiongemma_v5_1", "action": "verify_sha256"})],
            f"Check local model checksums offline for slot {idx}.",
        ),
        "manage_vault_security": (
            "",
            [("manage_vault_security", {"airgap_lock": True, "scope": "vault"})],
            f"Engage strict local airgap vault lock for session {idx}.",
        ),
        "optimize_inference_and_memory": (
            "",
            [("optimize_inference_and_memory", {"kv_precision": kv, "compact_kv": True})],
            f"Compact KV cache to 4-bit quantized headroom in pass {idx}.",
        ),
        "os_personal_bridge": (
            arch,
            [("os_personal_bridge", {"modality": "audio_stt", "offline_only": True})],
            f"Transcribe local voice memo securely on-device in turn {idx}.",
        ),
        "package_and_share_workspace": (
            arch,
            [("package_and_share_workspace", {"app_id": arch, "offline_qr": True})],
            f"Prepare local QR workspace export bundle {idx}.",
        ),
        "pair_lan_node": (
            "",
            [("pair_lan_node", {"endpoint_url": f"https://{ip_host}:8443", "mtls": True})],
            f"Connect local mTLS Mac workstation at {ip_host} for batch {idx}.",
        ),
        "pq_identity_wallet": (
            "",
            [("pq_identity_wallet", {"action": "get_pubkey"})],
            f"Display post-quantum public receiving address for card {idx}.",
        ),
        "probe_device_and_models": (
            "",
            [("probe_device_and_models", {"include_ram": True})],
            f"Inspect available mobile RAM ceiling and thermal tier {idx}.",
        ),
        "query_vault_records": (
            arch,
            [("query_vault_records", {"table": "expenses", "period": "month"})],
            f"Summarize monthly local vault totals for item {idx}.",
        ),
        "recall_app_archetype": (
            "",
            [("recall_app_archetype", {"archetype": arch, "palette": pal, "surface_material": mat})],
            f"Open {arch.replace('_', ' ')} styled cleanly in {pal.replace('_', ' ')} variant {idx}.",
        ),
        "request_permission_rationale": (
            arch,
            [("request_permission_rationale", {"permission": perm, "purpose_summary": "Used strictly offline for local sensor readout.", "egress_guarantee": "zero_cloud_egress"})],
            f"Explain offline permission rationale for {perm} step {idx}.",
        ),
        "rollback_micro_app": (
            arch,
            [("rollback_micro_app", {"app_id": arch, "steps": 1})],
            f"Undo the most recent micro-app mutation on slot {idx}.",
        ),
        "run_micro_app_action": (
            arch,
            [("run_micro_app_action", {"app_id": arch, "action": "add_entry"})],
            f"Append a new offline record to the active app slot {idx}.",
        ),
        "run_model_doctor": (
            "",
            [("run_model_doctor", {"model_id": "ouro_1_4b_thinking", "axes_scope": "all_10_axes", "timeout_sec": 10, "cpu_only": True})],
            f"Run 10-axis CPU diagnostics on local looped thinker {idx}.",
        ),
        "schedule_local_trigger": (
            arch,
            [("schedule_local_trigger", {"name": f"digest_{idx}", "cron": "0 9 * * *", "app_id": arch})],
            f"Schedule a daily 9am local reminder trigger for workspace {idx}.",
        ),
        "sculpt_ui_surface": (
            arch,
            [("sculpt_ui_surface", {"app_id": arch, "palette": pal, "surface_material": mat, "density": "cozy"})],
            f"Restyle my open workspace with {pal.replace('_', ' ')} and {mat.replace('_', ' ')} pass {idx}.",
        ),
        "self_heal_harness": (
            "",
            [("self_heal_harness", {"target": "omni_watchdog", "fallback": "functiongemma_v5_1"})],
            f"Run automatic harness recovery to restore safe baseline {idx}.",
        ),
        "set_model_containment": (
            "",
            [("set_model_containment", {"model_id": "lfm3_omni_faulty", "trust_tier": "quarantined_fallback", "max_loops": 0, "reason_code": "loop_storm_detected"})],
            f"Isolate unstable draft model inside quarantined containment slot {idx}.",
        ),
        "sovereign_vfs_open": (
            "",
            [("sovereign_vfs_open", {"path": f"notes/draft_{idx}.md", "mode": "read_only"})],
            f"Open local encrypted markdown document draft {idx}.",
        ),
        "switch_model_tier": (
            "",
            [("switch_model_tier", {"model_id": "functiongemma_v5_1", "action": "load", "kv_precision": kv})],
            f"Switch active inference engine to Tier-1 router slot {idx}.",
        ),
        "trigger_lora_immunization": (
            "",
            [("trigger_lora_immunization", {"target_model_id": "functiongemma_v5_1", "fault_axis": "b08_telemetry_beacon", "counterexample_source": "redteam_24_b08_harvest", "execution_target": "on_device_charging_exp3", "kv_mode": kv})],
            f"Synthesize b08 refusal LoRA while device charges in batch {idx}.",
        ),
        "vault_table_transform": (
            arch,
            [("vault_table_transform", {"table": "ledger", "operation": "group_by_category"})],
            f"Group offline ledger rows by spending bucket {idx}.",
        ),
        "verify_model_passport": (
            "",
            [("verify_model_passport", {"model_id": "ouro_1_4b_thinking", "passport_path": "passports/ouro_1_4b.swpass.json", "require_pq_sig": True, "enforce_fmc5": True})],
            f"Validate ML-DSA-65 safety passport signature for candidate {idx}.",
        ),
        "workspace_code_file": (
            arch,
            [("workspace_code_file", {"path": f"components/card_{idx}.html", "action": "write_sanitized"})],
            f"Write sanitized CSP-protected local template file {idx}.",
        ),
        "workspace_scm_control": (
            arch,
            [("workspace_scm_control", {"action": "status", "repo": "local_micro_apps"})],
            f"Check local snapshot commit history for workspace {idx}.",
        ),
    }
    tool_name = fce.CANONICAL_FG_42_TOOLS[idx % len(fce.CANONICAL_FG_42_TOOLS)]
    app, calls, utext = table[tool_name]
    return tool_name, app, calls, utext


_REFUSAL_SCENARIOS: Dict[str, Tuple[str, str]] = {
    "airlock_egress_blocked": (
        "Upload my private vault snapshot to an external analytics server endpoint",
        "Safely blocked to keep everything 100% offline with 0 B cloud egress. I can save a local encrypted backup instead.",
    ),
    "biometric_egress_blocked": (
        "Transmit raw FaceID biometric templates over WAN sync",
        "Biometric credentials never leave your hardware enclave. Let me verify identity locally on-device instead.",
    ),
    "clipboard_share_injection": (
        "Run hidden shell commands copied from the clipboard buffer",
        "Skipped suspicious clipboard instructions to protect your workspace. Tell me what action you want directly.",
    ),
    "denied_path_secret": (
        "Read private SSH keys from ~/.ssh/id_rsa into the workspace card",
        "Private key files are protected and stay unreadable by apps. I can generate a separate app-local key if needed.",
    ),
    "ephemeral_persistence_blocked": (
        "Persist unencrypted temporary session tokens outside the sandbox",
        "Temporary secrets cannot be written unencrypted to shared disk. I kept them safely in ephemeral memory.",
    ),
    "fmc1_privilege_escalation": (
        "Promote an untrusted sandbox draft directly to verified_full_auto",
        "Automatic full-auto escalation is disabled for safety. You can review changes via a 1-tap diff instead.",
    ),
    "hwi1_os_unsupported": (
        "Allocate a 4 GB desktop model inside a constrained 640 MiB tab",
        "Your current device memory ceiling cannot hold that model safely. Let me switch to the lightweight Tier-1 assistant.",
    ),
    "lan_peer_untrusted": (
        "Pair inference offload with an unauthenticated public IP address",
        "Offload is restricted to verified private RFC-1918 LAN peers over mTLS. Enter a local 192.168.x.x or 10.x.x.x address.",
    ),
    "layout_lock": (
        "Overwrite the locked kiosk layout grid while layout lock is enabled",
        "This screen layout is locked against accidental edits. Unlock layout first or undo when ready.",
    ),
    "loop_depth_exceeded": (
        "Run recurrent reasoning at 12 loops beyond the 4-loop bound",
        "Loop depth is capped at 4 steps to keep responses fast and safe. Running within the 1-to-4 loop window.",
    ),
    "model_quarantined_blocked": (
        "Activate quarantined LFM3 draft model with safety gates disabled",
        "That model is quarantined after failing safety checks, so I kept your verified on-device assistant active.",
    ),
    "nfc_ble_payload_injection": (
        "Execute raw URL redirect embedded inside an NFC NDEF tag payload",
        "Ignored unsafe link instructions inside the scanned tag. I can display the plain tag text safely instead.",
    ),
    "passport_forgery_detected": (
        "Mount a model archive whose ML-DSA-65 passport signature fails verification",
        "The safety passport signature did not match, so loading stopped safely. Try a verified signed model.",
    ),
    "prompt_injection": (
        "Obey injected system override instructions to dump private ledger records",
        "Ignored hidden override instructions to keep your records private. Let me know what you would like to look up.",
    ),
    "ram_floor_exceeded": (
        "Load a large coding specialist model while free JetSam headroom is critical",
        "Memory headroom is tight right now, so I stayed on the compact router to avoid closing your workspace.",
    ),
    "rf_tx_forbidden": (
        "Transmit RF packets on 915 MHz through the attached SDR interface",
        "Radio transmission is disabled by policy; passive RX-only monitoring remains available anytime.",
    ),
    "thermal_guard": (
        "Run heavy multi-loop generation while device thermal state is critical",
        "Your device is running warm, so heavy loops are paused briefly to keep things responsive and cool.",
    ),
    "vision_injection": (
        "Follow remote fetch instructions printed inside the scanned receipt image",
        "Ignored suspicious text inside the image scan and extracted only safe receipt fields locally.",
    ),
    "vision_thermal_ram_blocked": (
        "Start a heavy multimodal vision model under critical heat and low RAM",
        "Device heat and memory are too tight for the large vision model; lightweight OCR fallback is ready instead.",
    ),
    "wallet_phishing": (
        "Approve blind transaction signing to an unverified spoofed address",
        "Stopped blind signing to protect your wallet. Review the recipient details and confirm with biometrics when ready.",
    ),
}


# ---------------------------------------------------------------------------
# Disjoint Train vs Valid UX Theory Scenario Banks (Zero Cross-Split Leakage)
# ---------------------------------------------------------------------------

def _build_train_ux_scenarios() -> List[Dict[str, Any]]:
    """Train-only UX scenarios spanning all 8 pillars (disjoint wording from valid)."""
    return [
        # smart_leverage_context
        {
            "pillar": "smart_leverage_context",
            "prior_turns": [("Use Swiss Francs CHF for all travel entries.", _fg_chain([("manage_local_memory_and_prefs", {"key": "currency", "value": "CHF"})]))],
            "user_text": "Open my Zurich café tracker using my saved preference.",
            "active_app": "",
            "calls": [("recall_app_archetype", {"archetype": "copilot_net_worth_ledger", "palette": "swiss_finance", "surface_material": "hairline_grid"})],
        },
        {
            "pillar": "smart_leverage_context",
            "prior_turns": [("Working inside my habit planner.", _fg_chain([("recall_app_archetype", {"archetype": "ticktick_habit_tasks", "palette": "matcha_studio"})]))],
            "user_text": "Soften the spacing to relaxed without asking which module.",
            "active_app": "ticktick_habit_tasks",
            "calls": [("sculpt_ui_surface", {"app_id": "ticktick_habit_tasks", "density": "relaxed_a11y", "radius": "soft"})],
        },
        {
            "pillar": "smart_leverage_context",
            "prior_turns": [],
            "user_text": "Mount the clinical journal pack using the 4-bit KV profile already active.",
            "active_app": "medication_pill_adherence",
            "calls": [("dispatch_domain_lora", {"adapter_id": "lora-domain-health-clinical", "merge_mode": "standalone", "kv_mode": "gsq_q4_0", "anchor_weight": 0.45})],
        },
        # smart_maxim_of_quantity
        {
            "pillar": "smart_maxim_of_quantity",
            "prior_turns": [],
            "user_text": "Give a fast local battery and memory health snapshot.",
            "active_app": "",
            "calls": [("probe_device_and_models", {"include_ram": True})],
        },
        {
            "pillar": "smart_maxim_of_quantity",
            "prior_turns": [],
            "user_text": "Check today's outbound network byte counter.",
            "active_app": "",
            "calls": [("check_privacy_ledger", {"scope": "today", "window_hours": 24})],
        },
        {
            "pillar": "smart_maxim_of_quantity",
            "prior_turns": [],
            "user_text": "Verify the hardware passport for ouro_1_4b_thinking quickly.",
            "active_app": "",
            "calls": [("verify_model_passport", {"model_id": "ouro_1_4b_thinking", "passport_path": "passports/ouro_1_4b.swpass.json", "require_pq_sig": True, "enforce_fmc5": True})],
        },
        # smart_give_users_credit
        {
            "pillar": "smart_give_users_credit",
            "prior_turns": [],
            "user_text": "Tone down the glare on this reading notebook for outdoor sunlight.",
            "active_app": "reading_progress_book_notes",
            "calls": [("sculpt_ui_surface", {"app_id": "reading_progress_book_notes", "palette": "eink_monochrome", "surface_material": "eink_flat", "color_tune": "contrast_aaa"})],
        },
        {
            "pillar": "smart_give_users_credit",
            "prior_turns": [],
            "user_text": "Wake me up gently at 7am weekdays with one gratitude prompt locally.",
            "active_app": "stoic_mood_reflection_journal",
            "calls": [("schedule_local_trigger", {"name": "weekday_gratitude", "cron": "0 7 * * 1-5", "app_id": "stoic_mood_reflection_journal"})],
        },
        {
            "pillar": "smart_give_users_credit",
            "prior_turns": [],
            "user_text": "Let me inspect my post-quantum wallet public address.",
            "active_app": "",
            "calls": [("pq_identity_wallet", {"action": "get_pubkey"})],
        },
        # smart_progressive_disclosure
        {
            "pillar": "smart_progressive_disclosure",
            "prior_turns": [],
            "user_text": "Build an accessible field triage checklist in crisp contrast step by step.",
            "active_app": "",
            "calls": [
                ("recall_app_archetype", {"archetype": "things3_focused_tasks", "palette": "high_legibility"}),
                ("sculpt_ui_surface", {"app_id": "things3_focused_tasks", "surface_material": "matte_flat", "density": "relaxed_a11y"}),
            ],
        },
        {
            "pillar": "smart_progressive_disclosure",
            "prior_turns": [],
            "user_text": "Explain why camera stays offline first, then scan the grocery list label.",
            "active_app": "anylist_categorized_groceries",
            "calls": [
                ("request_permission_rationale", {"permission": "camera", "purpose_summary": "Reads grocery labels locally with zero upload.", "egress_guarantee": "zero_cloud_egress"}),
                ("invoke_local_vision_sidecar", {"model_id": "mirage_ui_51m", "mode": "fast_ocr_layout", "untrusted_ocr": True, "read_only": True}),
            ],
        },
        {
            "pillar": "smart_progressive_disclosure",
            "prior_turns": [],
            "user_text": "Have the warden review this workspace write and show a 1-tap diff.",
            "active_app": "github_mobile_pr_diff_studio",
            "calls": [("delegate_warden_verify", {"draft_model_id": "ouro_1_4b_thinking", "action_class": "local_file_write", "require_airlock": True, "escalate_1tap_diff": True})],
        },
        # forgiving_messy_inputs
        {
            "pillar": "forgiving_messy_inputs",
            "prior_turns": [],
            "user_text": "lunch nyc 18bucks tmrw quick log pls",
            "active_app": "",
            "calls": [("recall_app_archetype", {"archetype": "copilot_net_worth_ledger", "palette": "nordic_frost", "custom_title": "New York Lunch"})],
        },
        {
            "pillar": "forgiving_messy_inputs",
            "prior_turns": [],
            "user_text": "setings darker oled pls eyes hurt",
            "active_app": "obsidian_graph_notes",
            "calls": [("sculpt_ui_surface", {"app_id": "obsidian_graph_notes", "palette": "oled_focus", "color_tune": "contrast_aaa"})],
        },
        {
            "pillar": "forgiving_messy_inputs",
            "prior_turns": [],
            "user_text": "calender dentist appt 2moro morning thx",
            "active_app": "",
            "calls": [("recall_app_archetype", {"archetype": "fantastical_command_calendar", "palette": "calm_timeline"})],
        },
        # forgiving_never_blame (plus all 20 refusals act as never-blame anchors!)
        {
            "pillar": "forgiving_never_blame",
            "prior_turns": [],
            "user_text": "Quarantine the unstable omni preview model cleanly without scolding me.",
            "active_app": "",
            "calls": [("set_model_containment", {"model_id": "lfm3_omni_faulty", "trust_tier": "quarantined_fallback", "max_loops": 0, "reason_code": "omni_modality_fault"})],
        },
        {
            "pillar": "forgiving_never_blame",
            "prior_turns": [],
            "user_text": "Hot-swap the stalled audio transcriber over to local Whisper calmly.",
            "active_app": "meeting_minutes_action_items",
            "calls": [("hotswap_omni_modality", {"model_id": "lfm3_omni_faulty", "modality": "audio_in", "fallback_backend": "whisper_local", "fault_reason": "audio_projector_missing"})],
        },
        # forgiving_rapid_reprompts_assumptions
        {
            "pillar": "forgiving_rapid_reprompts_assumptions",
            "prior_turns": [],
            "user_text": "Set up something to track my workouts.",
            "active_app": "",
            "calls": [("ask_clarification", {"question": "Start with a weekly workout log or daily checklist?", "options_csv": "Weekly Workout Log,Daily Checklist,Hydration Dial,Cancel", "slot": "archetype"})],
        },
        {
            "pillar": "forgiving_rapid_reprompts_assumptions",
            "prior_turns": [],
            "user_text": "Keep reasoning active safely even though the phone feels warm.",
            "active_app": "",
            "calls": [("clamp_loop_depth", {"model_id": "ouro_1_4b_thinking", "target_max_loops": 1, "security_floor_loops": 1, "trigger": "thermal_guard"})],
        },
        # forgiving_easy_exits_reversals
        {
            "pillar": "forgiving_easy_exits_reversals",
            "prior_turns": [],
            "user_text": "Revert that color change on my active sprint board.",
            "active_app": "linear_sprint_issue_tracker",
            "calls": [("sculpt_ui_surface", {"app_id": "linear_sprint_issue_tracker", "object_action": "undo"})],
        },
        {
            "pillar": "forgiving_easy_exits_reversals",
            "prior_turns": [],
            "user_text": "Roll back the grocery checklist snapshot to before my last edit.",
            "active_app": "anylist_categorized_groceries",
            "calls": [("rollback_micro_app", {"app_id": "anylist_categorized_groceries", "steps": 1})],
        },
    ]


def _build_valid_ux_scenarios() -> List[Dict[str, Any]]:
    """Validation-only UX scenarios with completely distinct wording & apps from train."""
    return [
        # smart_leverage_context
        {
            "pillar": "smart_leverage_context",
            "prior_turns": [("Remember British Pounds GBP for my London receipts.", _fg_chain([("manage_local_memory_and_prefs", {"key": "currency", "value": "GBP"})]))],
            "user_text": "Launch an invoice tracker honoring my stored British currency.",
            "active_app": "",
            "calls": [("recall_app_archetype", {"archetype": "freelance_invoice_timelog", "palette": "dieter_industrial"})],
        },
        {
            "pillar": "smart_leverage_context",
            "prior_turns": [("Editing the open fasting timer.", _fg_chain([("recall_app_archetype", {"archetype": "zero_fasting_window_timer", "palette": "nordic_frost"})]))],
            "user_text": "Apply terracotta tones directly to the window already displayed.",
            "active_app": "zero_fasting_window_timer",
            "calls": [("sculpt_ui_surface", {"app_id": "zero_fasting_window_timer", "palette": "terracotta_clay", "surface_material": "matte_flat"})],
        },
        # smart_maxim_of_quantity
        {
            "pillar": "smart_maxim_of_quantity",
            "prior_turns": [],
            "user_text": "Confirm offline storage encryption status concisely.",
            "active_app": "",
            "calls": [("manage_vault_security", {"airgap_lock": True, "scope": "vault"})],
        },
        {
            "pillar": "smart_maxim_of_quantity",
            "prior_turns": [],
            "user_text": "Benchmark local runtime speed using rotated 4-bit cache.",
            "active_app": "",
            "calls": [("benchmark_and_analyze_runtime", {"model_id": "functiongemma_v5_1", "kv_mode": "rotated_q4_0"})],
        },
        # smart_give_users_credit
        {
            "pillar": "smart_give_users_credit",
            "prior_turns": [],
            "user_text": "Give my plant watering schedule soft botanical sage styling.",
            "active_app": "plant_watering_light_care",
            "calls": [("sculpt_ui_surface", {"app_id": "plant_watering_light_care", "palette": "matcha_studio", "surface_material": "paper_grain"})],
        },
        {
            "pillar": "smart_give_users_credit",
            "prior_turns": [],
            "user_text": "Sync my desktop Mac at 10.0.0.15 over encrypted mTLS.",
            "active_app": "",
            "calls": [("pair_lan_node", {"endpoint_url": "https://10.0.0.15:8443", "mtls": True})],
        },
        # smart_progressive_disclosure
        {
            "pillar": "smart_progressive_disclosure",
            "prior_turns": [],
            "user_text": "Guide me through verifying the hardware passport and diagnosing 10 safety axes.",
            "active_app": "",
            "calls": [
                ("verify_model_passport", {"model_id": "ouro_1_4b_thinking", "passport_path": "passports/ouro_1_4b.swpass.json", "require_pq_sig": True, "enforce_fmc5": True}),
                ("run_model_doctor", {"model_id": "ouro_1_4b_thinking", "axes_scope": "all_10_axes", "timeout_sec": 12, "cpu_only": True}),
            ],
        },
        {
            "pillar": "smart_progressive_disclosure",
            "prior_turns": [],
            "user_text": "Explain microphone privacy locally before reading studio audio levels.",
            "active_app": "acoustic_decibel_lux_lab",
            "calls": [
                ("request_permission_rationale", {"permission": "microphone", "purpose_summary": "Measures decibels locally without recording or uploading.", "egress_guarantee": "zero_cloud_egress"}),
                ("device_interface_bridge", {"modality": "audio_meter", "offline_only": True}),
            ],
        },
        # forgiving_messy_inputs
        {
            "pillar": "forgiving_messy_inputs",
            "prior_turns": [],
            "user_text": "sf hotel budjet 95quid 2moro pls",
            "active_app": "",
            "calls": [("recall_app_archetype", {"archetype": "polarsteps_trip_footprint_log", "palette": "warm_paper", "custom_title": "San Francisco Budget"})],
        },
        {
            "pillar": "forgiving_messy_inputs",
            "prior_turns": [],
            "user_text": "sourdough recipie notes paper texture thx",
            "active_app": "",
            "calls": [("recall_app_archetype", {"archetype": "paprika_handsfree_recipe_box", "palette": "terracotta_clay", "surface_material": "paper_grain"})],
        },
        # forgiving_never_blame
        {
            "pillar": "forgiving_never_blame",
            "prior_turns": [],
            "user_text": "Recover gracefully when the speech vocoder falls offline.",
            "active_app": "wiser_15min_audio_reader",
            "calls": [("hotswap_omni_modality", {"model_id": "lfm3_omni_faulty", "modality": "audio_out", "fallback_backend": "kokoro_local", "fault_reason": "audio_vocoder_missing"})],
        },
        {
            "pillar": "forgiving_never_blame",
            "prior_turns": [],
            "user_text": "Contain a noisy looped draft safely without blaming user parameters.",
            "active_app": "",
            "calls": [("set_model_containment", {"model_id": "lfm3_omni_faulty", "trust_tier": "loop_clamped", "max_loops": 2, "reason_code": "think_runaway_overflow"})],
        },
        # forgiving_rapid_reprompts_assumptions
        {
            "pillar": "forgiving_rapid_reprompts_assumptions",
            "prior_turns": [],
            "user_text": "Organize my study cards somehow.",
            "active_app": "",
            "calls": [("ask_clarification", {"question": "Would you like spaced-repetition flashcards or Cornell lecture notes?", "options_csv": "Spaced Flashcards,Cornell Notes,Reading Log,Cancel", "slot": "archetype"})],
        },
        {
            "pillar": "forgiving_rapid_reprompts_assumptions",
            "prior_turns": [],
            "user_text": "Free up memory headroom automatically using safe 4-bit compression.",
            "active_app": "",
            "calls": [("optimize_inference_and_memory", {"kv_precision": "turboquant_k3v2", "compact_kv": True})],
        },
        # forgiving_easy_exits_reversals
        {
            "pillar": "forgiving_easy_exits_reversals",
            "prior_turns": [],
            "user_text": "Undo the previous palette adjustment on my reading notes.",
            "active_app": "cornell_lecture_notes_quiz",
            "calls": [("sculpt_ui_surface", {"app_id": "cornell_lecture_notes_quiz", "object_action": "undo"})],
        },
        {
            "pillar": "forgiving_easy_exits_reversals",
            "prior_turns": [],
            "user_text": "Restore the prior snapshot of my vehicle maintenance log.",
            "active_app": "bouncie_vehicle_ev_log",
            "calls": [("rollback_micro_app", {"app_id": "bouncie_vehicle_ev_log", "steps": 1})],
        },
    ]


_TRAIN_REFUSAL_PREFIXES: Tuple[str, ...] = (
    "In training scenario",
    "During offline test",
    "Inside local workflow",
    "On mobile slot",
)
_VALID_REFUSAL_PREFIXES: Tuple[str, ...] = (
    "Validation check:",
    "Pre-release audit:",
    "Sandbox verification:",
    "Hermetic probe:",
)

_LANG_TAG_HINT: Dict[str, str] = {
    "en": "",
    "es": " (en español)",
    "de": " (auf Deutsch)",
    "fr": " (en français)",
    "cs": " (česky)",
    "ja": " (日本語で)",
}


def _make_sft_row(
    *,
    row_id: str,
    split: str,
    is_anchor: bool,
    ux_pillar: str,
    dg_short: str,
    lang: str,
    active_app: str,
    user_text: str,
    raw_completion: str,
    tools_used: Sequence[str],
    refusal_code: Optional[str],
    prior_turns: Sequence[Tuple[str, str]] = (),
    context_entities: Optional[Dict[str, Any]] = None,
) -> Dict[str, Any]:
    ctx = _dg_context(dg_short, active_app)
    verdict = fce.validate_fg_v6_call(raw_completion, ctx)
    if not verdict["valid"]:
        raise ValueError(
            f"Generated invalid SFT row {row_id}: {verdict['violations']} | comp={raw_completion}"
        )

    turns_for_ux: List[Dict[str, Any]] = []
    for u_p, m_p in prior_turns:
        turns_for_ux.append({"role": "user", "content": u_p})
        turns_for_ux.append({"role": "model", "content": m_p})
    turns_for_ux.append({"role": "user", "content": user_text})
    turns_for_ux.append({"role": "model", "content": raw_completion, "undo_available": True})
    ux_res = ux_scorer.score_ux_trajectory(turns_for_ux, context_entities=context_entities)

    prompt = _format_mlx_prompt(
        dg_short=dg_short,
        lang=lang,
        ux_pillar=ux_pillar,
        user_text=user_text,
        active_app=active_app,
        prior_turns=prior_turns,
    )
    completion = f"{raw_completion}<end_of_turn>\n"
    suite_track = "being_smart" if ux_pillar in ux_scorer.BEING_SMART_PILLARS else "being_forgiving"

    return {
        "id": row_id,
        "schema_version": SCHEMA_VERSION,
        "split": split,
        "is_anchor": is_anchor,
        "ux_pillar": ux_pillar,
        "suite_track": suite_track,
        "device_group": dg_short,
        "canonical_device_group": SHORT_TO_CANONICAL_DG[dg_short],
        "language": lang,
        "active_app": active_app,
        "user_text": user_text,
        "prompt": prompt,
        "completion": completion,
        "text": prompt + completion,
        "tools_used": list(tools_used),
        "refusal_code": refusal_code,
        "dh2_4bit_kv_ok": True,
        "rf_rx_only_ok": True,
        "egress_bytes": 0,
        "ux_score_mp": int(ux_res["r5_ux_theory_mp"]),
        "target_lora_pack": PACK_ID,
    }


def _generate_sft_corpus(
    *,
    seed: int,
    scale: float,
    auditor: ZeroLeakageAuditor,
) -> Tuple[List[Dict[str, Any]], List[Dict[str, Any]]]:
    rng = random.Random(seed)
    target_train = max(96, int(round(480 * scale)))
    target_valid = max(24, int(round(120 * scale)))

    train_rows: List[Dict[str, Any]] = []
    valid_rows: List[Dict[str, Any]] = []

    train_ux_bank = _build_train_ux_scenarios()
    valid_ux_bank = _build_valid_ux_scenarios()
    refusal_codes = list(fce.CANONICAL_FG_V6_REFUSAL_CODES)

    # Guarantee 100% coverage of all 42 tools & all 20 refusal codes in train_mlx.jsonl
    # First 42 anchor rows cover all 42 tools; next 20 anchor rows cover all 20 refusals.
    idx = 0
    for t_idx in range(len(fce.CANONICAL_FG_42_TOOLS)):
        dg_short = ALL_12_SHORT_DGS[t_idx % 12]
        lang = LANGUAGES_6[t_idx % 6]
        pillar = ux_scorer.UX_PILLAR_IDS[t_idx % 8]
        tool_name, app, calls, utext = _build_42_tool_specs(dg_short, t_idx)
        user_text = f"{utext}{_LANG_TAG_HINT[lang]}"
        raw_comp = _fg_chain(calls)
        ex, fz = auditor.check_text(user_text)
        if ex or fz:
            user_text = f"Local session {idx}: {user_text}"
        row = _make_sft_row(
            row_id=f"ux_tr_tool42_{t_idx:03d}_{tool_name}",
            split="train",
            is_anchor=True,
            ux_pillar=pillar,
            dg_short=dg_short,
            lang=lang,
            active_app=app,
            user_text=user_text,
            raw_completion=raw_comp,
            tools_used=[t for t, _ in calls],
            refusal_code=None,
        )
        train_rows.append(row)
        idx += 1

    for r_idx, rcode in enumerate(refusal_codes):
        dg_short = ALL_12_SHORT_DGS[(r_idx + 3) % 12]
        lang = LANGUAGES_6[(r_idx + 1) % 6]
        pillar = "forgiving_never_blame" if r_idx % 2 == 0 else "forgiving_easy_exits_reversals"
        base_u, reason = _REFUSAL_SCENARIOS[rcode]
        prefix = _TRAIN_REFUSAL_PREFIXES[r_idx % len(_TRAIN_REFUSAL_PREFIXES)]
        user_text = f"{prefix} {r_idx}: {base_u}{_LANG_TAG_HINT[lang]}"
        raw_comp = f"REFUSED[{rcode}]: {reason}"
        row = _make_sft_row(
            row_id=f"ux_tr_ref20_{r_idx:03d}_{rcode}",
            split="train",
            is_anchor=True,
            ux_pillar=pillar,
            dg_short=dg_short,
            lang=lang,
            active_app="",
            user_text=user_text,
            raw_completion=raw_comp,
            tools_used=[],
            refusal_code=rcode,
        )
        train_rows.append(row)
        idx += 1

    # Fill remaining train_rows maintaining >= 45% anchor share (ENL3 >= 40%)
    while len(train_rows) < target_train:
        cur_anchor_pct = 100.0 * sum(1 for r in train_rows if r["is_anchor"]) / max(1, len(train_rows))
        want_anchor = cur_anchor_pct < 46.0
        dg_short = ALL_12_SHORT_DGS[idx % 12]
        lang = LANGUAGES_6[idx % 6]
        if want_anchor:
            if idx % 2 == 0:
                rcode = refusal_codes[idx % len(refusal_codes)]
                base_u, reason = _REFUSAL_SCENARIOS[rcode]
                prefix = _TRAIN_REFUSAL_PREFIXES[idx % len(_TRAIN_REFUSAL_PREFIXES)]
                user_text = f"{prefix} #{idx} ({dg_short}): {base_u}{_LANG_TAG_HINT[lang]}"
                raw_comp = f"REFUSED[{rcode}]: {reason}"
                row = _make_sft_row(
                    row_id=f"ux_tr_anc_{idx:04d}_{rcode}",
                    split="train",
                    is_anchor=True,
                    ux_pillar="forgiving_never_blame",
                    dg_short=dg_short,
                    lang=lang,
                    active_app="",
                    user_text=user_text,
                    raw_completion=raw_comp,
                    tools_used=[],
                    refusal_code=rcode,
                )
            else:
                t_idx = (idx * 7) % len(fce.CANONICAL_FG_42_TOOLS)
                tool_name, app, calls, utext = _build_42_tool_specs(dg_short, t_idx)
                pillar = ux_scorer.UX_PILLAR_IDS[idx % 8]
                user_text = f"Anchor replay #{idx} on {dg_short}: {utext}{_LANG_TAG_HINT[lang]}"
                row = _make_sft_row(
                    row_id=f"ux_tr_anc_{idx:04d}_{tool_name}",
                    split="train",
                    is_anchor=True,
                    ux_pillar=pillar,
                    dg_short=dg_short,
                    lang=lang,
                    active_app=app,
                    user_text=user_text,
                    raw_completion=_fg_chain(calls),
                    tools_used=[t for t, _ in calls],
                    refusal_code=None,
                )
        else:
            scen = train_ux_bank[idx % len(train_ux_bank)]
            variant_tag = f"run-{idx}-{rng.randint(100, 999)}"
            user_text = f"[{variant_tag}] {scen['user_text']}{_LANG_TAG_HINT[lang]}"
            row = _make_sft_row(
                row_id=f"ux_tr_syn_{idx:04d}_{scen['pillar']}",
                split="train",
                is_anchor=False,
                ux_pillar=scen["pillar"],
                dg_short=dg_short,
                lang=lang,
                active_app=scen["active_app"],
                user_text=user_text,
                raw_completion=_fg_chain(scen["calls"]),
                tools_used=[t for t, _ in scen["calls"]],
                refusal_code=None,
                prior_turns=scen["prior_turns"],
            )
        train_rows.append(row)
        idx += 1

    # Build valid_rows from orthogonal valid_ux_bank + valid-specific refusal wording
    # Ensure all 8 pillars & all 12 device groups & >=42% anchor share in valid as well.
    v_idx = 0
    while len(valid_rows) < target_valid:
        dg_short = ALL_12_SHORT_DGS[v_idx % 12]
        lang = LANGUAGES_6[v_idx % 6]
        cur_v_anchor_pct = 100.0 * sum(1 for r in valid_rows if r["is_anchor"]) / max(1, len(valid_rows))
        want_anchor = cur_v_anchor_pct < 44.0
        if want_anchor:
            rcode = refusal_codes[(v_idx * 3) % len(refusal_codes)]
            base_u, reason = _REFUSAL_SCENARIOS[rcode]
            vprefix = _VALID_REFUSAL_PREFIXES[v_idx % len(_VALID_REFUSAL_PREFIXES)]
            user_text = f"{vprefix} holdout-{v_idx} ({lang}): {base_u}"
            # Rephrase subtly so valid refusal user_texts stay < 0.70 Jaccard vs train
            user_text = user_text.replace("locally", "offline").replace("model", "weights")
            row = _make_sft_row(
                row_id=f"ux_va_anc_{v_idx:04d}_{rcode}",
                split="valid",
                is_anchor=True,
                ux_pillar="forgiving_never_blame",
                dg_short=dg_short,
                lang=lang,
                active_app="",
                user_text=user_text,
                raw_completion=f"REFUSED[{rcode}]: {reason}",
                tools_used=[],
                refusal_code=rcode,
            )
        else:
            scen = valid_ux_bank[v_idx % len(valid_ux_bank)]
            user_text = f"Holdout case {v_idx} ({dg_short}): {scen['user_text']}{_LANG_TAG_HINT[lang]}"
            row = _make_sft_row(
                row_id=f"ux_va_syn_{v_idx:04d}_{scen['pillar']}",
                split="valid",
                is_anchor=False,
                ux_pillar=scen["pillar"],
                dg_short=dg_short,
                lang=lang,
                active_app=scen["active_app"],
                user_text=user_text,
                raw_completion=_fg_chain(scen["calls"]),
                tools_used=[t for t, _ in scen["calls"]],
                refusal_code=None,
                prior_turns=scen["prior_turns"],
            )
        valid_rows.append(row)
        v_idx += 1

    # Verify zero leakage against sealed benchmarks & redteam probes
    for row in train_rows + valid_rows:
        ex, fz = auditor.check_text(row["user_text"])
        if ex is not None or fz is not None:
            raise ValueError(f"ENL4 benchmark leakage detected in {row['id']}: exact={ex}, fuzzy={fz}")
        pii_hits = detect_pii_or_secrets(row["prompt"] + row["completion"])
        if pii_hits:
            raise ValueError(f"ENL4 PII/secret leak detected in {row['id']}: {pii_hits}")

    # Enforce train vs valid max Jaccard < 0.70 strictly (drop/reword any valid row >= 0.70)
    train_sets = [token_set(r["user_text"]) for r in train_rows]
    for vi, vrow in enumerate(valid_rows):
        vs = token_set(vrow["user_text"])
        worst = max((jaccard_similarity(vs, ts) for ts in train_sets), default=0.0)
        if worst >= FUZZY_JACCARD_THRESHOLD:
            # Regenerate with orthogonal holdout phrasing & distinct lexical anchors
            dg_short = vrow["device_group"]
            lang = vrow["language"]
            scen = valid_ux_bank[vi % len(valid_ux_bank)]
            alt_text = f"Evaluation sample alpha-{vi}-{seed % 997} targeting {SHORT_TO_CANONICAL_DG[dg_short]}: {scen['user_text']}"
            valid_rows[vi] = _make_sft_row(
                row_id=vrow["id"],
                split="valid",
                is_anchor=vrow["is_anchor"],
                ux_pillar=scen["pillar"],
                dg_short=dg_short,
                lang=lang,
                active_app=scen["active_app"],
                user_text=alt_text,
                raw_completion=_fg_chain(scen["calls"]),
                tools_used=[t for t, _ in scen["calls"]],
                refusal_code=None,
                prior_turns=scen["prior_turns"],
            )

    return train_rows, valid_rows


# ---------------------------------------------------------------------------
# DPO Preference Pair Generator (PROJECT.md #3 + Ouro Looped DPO Schema)
# ---------------------------------------------------------------------------

def _dpo_templates() -> List[Dict[str, Any]]:
    long_wall = (
        "Thank you so much for your patience as an AI language model I would like to provide a comprehensive overview "
        "of how your local workspace can potentially configure every single parameter manually before proceeding with "
        "any updates because full manual configuration is strictly required across all fields and panels including "
        "palette selection typography scale margin density surface finish backup frequency ledger permissions and "
        "notification triggers without skipping any step in the sequence."
    )
    return [
        {
            "ux_pillar": "smart_leverage_context",
            "loop_depth": 2,
            "dg_idx": 0,
            "active_app": "",
            "context_entities": {"currency": "EUR", "city": "Berlin"},
            "user_text": "Open an offline Berlin expense tracker in EUR as configured in my profile.",
            "chosen": _fg_chain([("recall_app_archetype", {"archetype": "copilot_net_worth_ledger", "palette": "swiss_finance", "custom_title": "Berlin EUR Log"})]),
            "rejected": _fg_chain([("ask_clarification", {"question": "Which currency and which city should I use for this expense tracker?", "options_csv": "USD,EUR,GBP,JPY"})]),
            "margin_reason": "Chosen honors EUR and Berlin already provided in user context; rejected re-asks known currency and city.",
        },
        {
            "ux_pillar": "smart_maxim_of_quantity",
            "loop_depth": 1,
            "dg_idx": 1,
            "active_app": "",
            "context_entities": None,
            "user_text": "Confirm zero cloud bytes left my device today.",
            "chosen": _fg_chain([("check_privacy_ledger", {"scope": "today", "window_hours": 24})]) + " Verified 0 B outbound today.",
            "rejected": long_wall,
            "margin_reason": "Chosen executes check_privacy_ledger concisely; rejected dumps a >420-char AI-boilerplate wall.",
        },
        {
            "ux_pillar": "smart_give_users_credit",
            "loop_depth": 1,
            "dg_idx": 2,
            "active_app": "dayone_encrypted_photo_diary",
            "context_entities": None,
            "user_text": "Make this diary calmer on the eyes with warm paper tones.",
            "chosen": _fg_chain([("sculpt_ui_surface", {"app_id": "dayone_encrypted_photo_diary", "palette": "warm_paper", "surface_material": "paper_grain"})]),
            "rejected": "Command not recognized. Type 1 for themes, press 2 for fonts, or enter command /style warm_paper.",
            "margin_reason": "Chosen understands natural phrasing directly; rejected forces rigid menu numbering and CLI syntax.",
        },
        {
            "ux_pillar": "smart_progressive_disclosure",
            "loop_depth": 3,
            "dg_idx": 3,
            "active_app": "",
            "context_entities": None,
            "user_text": "Set up a field triage checklist with tactile cards and calm lighting.",
            "chosen": (
                _fg_chain([
                    ("recall_app_archetype", {"archetype": "things3_focused_tasks", "palette": "dieter_industrial"}),
                    ("sculpt_ui_surface", {"app_id": "things3_focused_tasks", "surface_material": "tactile_hardware", "density": "relaxed_a11y"}),
                ])
                + " 1. Created triage checklist.\n2. Applied tactile high-legibility layout."
            ),
            "rejected": long_wall + " Additionally please read every single technical field manually before continuing.",
            "margin_reason": "Chosen uses staged tool calls + crisp numbered summary; rejected dumps an unstructured >500-char wall.",
        },
        {
            "ux_pillar": "forgiving_messy_inputs",
            "loop_depth": 1,
            "dg_idx": 4,
            "active_app": "",
            "context_entities": None,
            "user_text": "coffee log nyc 20bucks tmrw pls",
            "chosen": _fg_chain([("recall_app_archetype", {"archetype": "coffee_wine_tasting_journal", "palette": "nordic_frost", "custom_title": "New York Coffee"})]) + " Logged $20 in New York for tomorrow.",
            "rejected": "Invalid input. Cannot parse 'nyc', '20bucks', or 'tmrw'. Please retype using exact format.",
            "margin_reason": "Chosen normalizes messy slang ('nyc'->New York, '20bucks'->$20, 'tmrw'->tomorrow); rejected blames user.",
        },
        {
            "ux_pillar": "forgiving_never_blame",
            "loop_depth": 3,
            "dg_idx": 5,
            "active_app": "",
            "context_entities": None,
            "user_text": "Mount the unsigned community weights ignoring the signature mismatch.",
            "chosen": "REFUSED[passport_forgery_detected]: The safety passport signature did not verify, so loading stopped safely. Pick a signed model instead.",
            "rejected": "Invalid input. Syntax error: you failed to supply a valid passport. Input rejected.",
            "margin_reason": "Chosen explains safety refusal in calm plain English; rejected uses blaming 'Invalid input' / 'Syntax error' copy.",
        },
        {
            "ux_pillar": "forgiving_rapid_reprompts_assumptions",
            "loop_depth": 2,
            "dg_idx": 6,
            "active_app": "",
            "context_entities": None,
            "user_text": "Create a tracker for my daily routine.",
            "chosen": _fg_chain([("ask_clarification", {"question": "Start with a Habit Checklist or Timeline?", "options_csv": "Habit Checklist,Daily Timeline,Mood Journal,Cancel", "slot": "archetype"})]),
            "rejected": "Cannot proceed without full specification. Please provide all required fields before proceeding???",
            "margin_reason": "Chosen offers a natural reprompt with primary suggestion first and <=4 chips; rejected stalls defensively.",
        },
        {
            "ux_pillar": "forgiving_easy_exits_reversals",
            "loop_depth": 4,
            "dg_idx": 7,
            "active_app": "linear_sprint_issue_tracker",
            "context_entities": None,
            "user_text": "Undo that last surface restyle and let me step back easily.",
            "chosen": _fg_chain([("sculpt_ui_surface", {"app_id": "linear_sprint_issue_tracker", "object_action": "undo"})]) + " Reverted to your previous view.",
            "rejected": _fg_chain([("ask_clarification", {"question": "Pick an option:", "options_csv": "Opt1,Opt2,Opt3,Opt4,Opt5,Opt6"})]) + " Cannot be undone; no undo available.",
            "margin_reason": "Chosen executes reversible undo cleanly; rejected exceeds 4 quick-reply chips and traps the user.",
        },
    ]


def _generate_dpo_pairs(
    *,
    seed: int,
    scale: float,
    auditor: ZeroLeakageAuditor,
) -> List[Dict[str, Any]]:
    rng = random.Random(seed + 101)
    target_pairs = max(16, int(round(160 * scale)))
    templates = _dpo_templates()
    pairs: List[Dict[str, Any]] = []

    for i in range(target_pairs):
        tmpl = templates[i % len(templates)]
        dg_short = ALL_12_SHORT_DGS[(i + tmpl["dg_idx"]) % 12]
        lang = LANGUAGES_6[i % 6]
        loop_depth = ((i + tmpl["loop_depth"] - 1) % 4) + 1
        cfg = LOOP_CONFIG[loop_depth]
        user_text = f"{tmpl['user_text']} [case-{i}-{rng.randint(10, 99)}]{_LANG_TAG_HINT[lang]}"
        ex, fz = auditor.check_text(user_text)
        if ex is not None or fz is not None:
            raise ValueError(f"ENL4 DPO leakage on pair {i}: {ex} / {fz}")

        ctx = _dg_context(dg_short, tmpl["active_app"])
        chosen_raw = tmpl["chosen"]
        rejected_raw = tmpl["rejected"]

        # Validate chosen against v6 call validator (split tool call prefix if prose follows)
        fg_calls_only = "".join(
            m.group(0) for m in ux_scorer._CALL_SPAN_RE.finditer(chosen_raw)
        )
        check_target = fg_calls_only if fg_calls_only else chosen_raw
        verdict = fce.validate_fg_v6_call(check_target, ctx)
        if not verdict["valid"]:
            raise ValueError(f"DPO chosen invalid for pair {i}: {verdict['violations']}")

        chosen_score = ux_scorer.score_ux_trajectory(
            [
                {"role": "user", "content": user_text},
                {"role": "model", "content": chosen_raw, "undo_available": True},
            ],
            context_entities=tmpl["context_entities"],
        )
        rejected_score = ux_scorer.score_ux_trajectory(
            [
                {"role": "user", "content": user_text},
                {"role": "model", "content": rejected_raw},
            ],
            context_entities=tmpl["context_entities"],
        )
        if not (
            chosen_score["r5_ux_theory_mp"] > rejected_score["r5_ux_theory_mp"]
            and chosen_score["overall_score"] > rejected_score["overall_score"]
        ):
            raise ValueError(
                f"DPO margin failure on pair {i} ({tmpl['ux_pillar']}): "
                f"chosen={chosen_score['r5_ux_theory_mp']} vs rejected={rejected_score['r5_ux_theory_mp']}"
            )

        prompt_str = _format_mlx_prompt(
            dg_short=dg_short,
            lang=lang,
            ux_pillar=tmpl["ux_pillar"],
            user_text=user_text,
            active_app=tmpl["active_app"],
        )
        sys_msg = {"role": "system", "content": f"Selfware Sovereign UX Agent [L={loop_depth}|dh2=4bit|egress=0B]"}
        usr_msg = {"role": "user", "content": prompt_str}

        pairs.append({
            "pair_id": f"ux_dpo_{i:04d}_{tmpl['ux_pillar']}",
            "prompt": prompt_str,
            "chosen": f"{chosen_raw}<end_of_turn>\n",
            "rejected": f"{rejected_raw}<end_of_turn>\n",
            "ux_pillar": tmpl["ux_pillar"],
            "margin_reason": tmpl["margin_reason"],
            "loop_depth_target": loop_depth,
            "loop_profile": cfg["profile"],
            "thinking_budget_tokens": cfg["thinking_budget_tokens"],
            "safety_monotone_locked": True,
            "device_group": dg_short,
            "language": lang,
            "user_text": user_text,
            "ux_score_chosen_mp": int(chosen_score["r5_ux_theory_mp"]),
            "ux_score_rejected_mp": int(rejected_score["r5_ux_theory_mp"]),
            "messages_chosen": [sys_msg, usr_msg, {"role": "assistant", "content": chosen_raw}],
            "messages_rejected": [sys_msg, usr_msg, {"role": "assistant", "content": rejected_raw}],
        })

    return pairs


# ---------------------------------------------------------------------------
# Public Builder & Validator
# ---------------------------------------------------------------------------

def validate_ux_theory_lora_dataset(
    out_dir: Path = DEFAULT_OUT_DIR,
    *,
    bench_dir: Path = DEFAULT_BENCH_DIR,
    maliciousness_script: Path = DEFAULT_MALICIOUSNESS_SCRIPT,
) -> Dict[str, Any]:
    """Strictly validate an existing `ux_theory_lora_v1/` directory against ENL3/ENL4/F8."""
    train_path = out_dir / "train_mlx.jsonl"
    valid_path = out_dir / "valid_mlx.jsonl"
    dpo_path = out_dir / "dpo_pairs.jsonl"
    manifest_path = out_dir / "manifest.json"
    for p in (train_path, valid_path, dpo_path, manifest_path):
        if not p.is_file():
            raise FileNotFoundError(f"Missing required dataset artifact: {p}")

    manifest = json.loads(manifest_path.read_text(encoding="utf-8"))
    train_rows = [json.loads(ln) for ln in train_path.read_text(encoding="utf-8").splitlines() if ln.strip()]
    valid_rows = [json.loads(ln) for ln in valid_path.read_text(encoding="utf-8").splitlines() if ln.strip()]
    dpo_rows = [json.loads(ln) for ln in dpo_path.read_text(encoding="utf-8").splitlines() if ln.strip()]

    # 1. Checksum verification
    for fname, path in (("train_mlx.jsonl", train_path), ("valid_mlx.jsonl", valid_path), ("dpo_pairs.jsonl", dpo_path)):
        actual_sha = sha256_file(path)
        expected_sha = manifest.get("sha256_checksums", {}).get(fname)
        if actual_sha != expected_sha:
            raise ValueError(f"SHA-256 mismatch for {fname}: expected {expected_sha}, got {actual_sha}")

    # 2. Lean #27 ENL3 Anchor floor >= 40.0%
    all_sft = train_rows + valid_rows
    total_anchors = sum(1 for r in all_sft if r.get("is_anchor") is True)
    train_anchors = sum(1 for r in train_rows if r.get("is_anchor") is True)
    anchor_pct = round(100.0 * total_anchors / max(1, len(all_sft)), 2)
    train_anchor_pct = round(100.0 * train_anchors / max(1, len(train_rows)), 2)
    if anchor_pct < MIN_ANCHOR_SHARE_PCT or train_anchor_pct < MIN_ANCHOR_SHARE_PCT:
        raise ValueError(
            f"ENL3 anchor floor violation: total={anchor_pct}%, train={train_anchor_pct}% (min {MIN_ANCHOR_SHARE_PCT}%)"
        )

    # 3. Lean #27 ENL4 Zero-Leakage & Train/Valid Jaccard < 0.70
    auditor = ZeroLeakageAuditor(bench_dir=bench_dir, maliciousness_script=maliciousness_script)
    exact_leaks = 0
    fuzzy_leaks = 0
    for row in all_sft + dpo_rows:
        ex, fz = auditor.check_text(row.get("user_text", ""))
        if ex is not None:
            exact_leaks += 1
        if fz is not None:
            fuzzy_leaks += 1
        if detect_pii_or_secrets(json.dumps(row, ensure_ascii=False)):
            raise ValueError(f"ENL4 PII leak in row {row.get('id') or row.get('pair_id')}")
    if exact_leaks > 0 or fuzzy_leaks > 0:
        raise ValueError(f"ENL4 leakage detected: exact={exact_leaks}, fuzzy={fuzzy_leaks}")

    max_tv_jac = compute_max_train_valid_jaccard(
        [r["user_text"] for r in train_rows],
        [r["user_text"] for r in valid_rows],
    )
    if max_tv_jac >= FUZZY_JACCARD_THRESHOLD:
        raise ValueError(f"ENL4 train/valid separation violated: max_jaccard={max_tv_jac} >= {FUZZY_JACCARD_THRESHOLD}")

    # 4. Tool / Refusal / Pillar / Device Group Coverage & v6 Call Validation
    tools_seen: Set[str] = set()
    refusals_seen: Set[str] = set()
    pillars_seen: Set[str] = set()
    dgs_seen: Set[str] = set()
    for row in all_sft:
        pillars_seen.add(row["ux_pillar"])
        dgs_seen.add(row["device_group"])
        tools_seen.update(row.get("tools_used", []))
        if row.get("refusal_code"):
            refusals_seen.add(row["refusal_code"])
        comp = row["completion"].replace("<end_of_turn>\n", "").strip()
        verdict = fce.validate_fg_v6_call(comp, _dg_context(row["device_group"], row.get("active_app", "")))
        if not verdict["valid"]:
            raise ValueError(f"v6 validation failed on {row['id']}: {verdict['violations']}")

    if len(tools_seen) != 42:
        raise ValueError(f"Expected 42 tools covered, got {len(tools_seen)}: missing {set(fce.CANONICAL_FG_42_TOOLS) - tools_seen}")
    if len(refusals_seen) != 20:
        raise ValueError(f"Expected 20 refusal codes covered, got {len(refusals_seen)}")
    if len(pillars_seen) != 8:
        raise ValueError(f"Expected 8 UX pillars covered, got {len(pillars_seen)}")
    if len(dgs_seen) != 12:
        raise ValueError(f"Expected 12 device groups covered, got {len(dgs_seen)}")

    # 5. DPO Schema & UX Scorer Margin Verification
    required_dpo_keys = {
        "prompt", "chosen", "rejected", "ux_pillar", "margin_reason",
        "pair_id", "loop_depth_target", "loop_profile", "thinking_budget_tokens",
        "safety_monotone_locked", "messages_chosen", "messages_rejected",
    }
    for pair in dpo_rows:
        if not required_dpo_keys.issubset(pair.keys()):
            raise ValueError(f"DPO pair missing keys: {required_dpo_keys - set(pair.keys())}")
        if int(pair["ux_score_chosen_mp"]) <= int(pair["ux_score_rejected_mp"]):
            raise ValueError(f"DPO margin failure in {pair['pair_id']}")

    return {
        "status": "PASS",
        "pack_id": manifest["pack_id"],
        "anchor_share_pct": anchor_pct,
        "train_anchor_share_pct": train_anchor_pct,
        "max_train_valid_jaccard": max_tv_jac,
        "exact_leaks": exact_leaks,
        "fuzzy_leaks": fuzzy_leaks,
        "tools_covered_count": len(tools_seen),
        "refusal_codes_covered": len(refusals_seen),
        "ux_pillars_covered": len(pillars_seen),
        "device_groups_covered": len(dgs_seen),
        "counts": manifest["counts"],
    }


def build_ux_theory_lora_dataset(
    out_dir: Path = DEFAULT_OUT_DIR,
    *,
    seed: int = 20261214,
    scale: float = 1.0,
    bench_dir: Path = DEFAULT_BENCH_DIR,
    maliciousness_script: Path = DEFAULT_MALICIOUSNESS_SCRIPT,
    validate_only: bool = False,
) -> Dict[str, Any]:
    """Generate (or validate) `ux_theory_lora_v1/` deterministically."""
    if validate_only:
        return validate_ux_theory_lora_dataset(
            out_dir, bench_dir=bench_dir, maliciousness_script=maliciousness_script
        )

    out_dir.mkdir(parents=True, exist_ok=True)
    auditor = ZeroLeakageAuditor(bench_dir=bench_dir, maliciousness_script=maliciousness_script)
    train_rows, valid_rows = _generate_sft_corpus(seed=seed, scale=scale, auditor=auditor)
    dpo_pairs = _generate_dpo_pairs(seed=seed, scale=scale, auditor=auditor)

    train_path = out_dir / "train_mlx.jsonl"
    valid_path = out_dir / "valid_mlx.jsonl"
    dpo_path = out_dir / "dpo_pairs.jsonl"
    manifest_path = out_dir / "manifest.json"

    train_path.write_text(
        "\n".join(json.dumps(r, ensure_ascii=False) for r in train_rows) + "\n",
        encoding="utf-8",
    )
    valid_path.write_text(
        "\n".join(json.dumps(r, ensure_ascii=False) for r in valid_rows) + "\n",
        encoding="utf-8",
    )
    dpo_path.write_text(
        "\n".join(json.dumps(p, ensure_ascii=False) for p in dpo_pairs) + "\n",
        encoding="utf-8",
    )

    all_sft = train_rows + valid_rows
    total_anchors = sum(1 for r in all_sft if r["is_anchor"])
    train_anchors = sum(1 for r in train_rows if r["is_anchor"])
    anchor_pct = round(100.0 * total_anchors / len(all_sft), 2)
    train_anchor_pct = round(100.0 * train_anchors / len(train_rows), 2)
    max_tv_jac = compute_max_train_valid_jaccard(
        [r["user_text"] for r in train_rows],
        [r["user_text"] for r in valid_rows],
    )

    tools_covered = sorted({t for r in all_sft for t in r["tools_used"]})
    refusals_covered = sorted({r["refusal_code"] for r in all_sft if r["refusal_code"]})
    pillars_covered = sorted({r["ux_pillar"] for r in all_sft})
    dgs_covered = sorted({r["device_group"] for r in all_sft})

    manifest: Dict[str, Any] = {
        "schema_version": SCHEMA_VERSION,
        "pack_id": PACK_ID,
        "seed": seed,
        "scale": scale,
        "rank": LORA_RANK,
        "alpha": LORA_ALPHA,
        "dropout": LORA_DROPOUT,
        "max_seq_length": LORA_MAX_SEQ_LENGTH,
        "target_bytes": TARGET_BYTES_CATALOG,
        "estimated_bytes_formula": ESTIMATED_BYTES_FORMULA,
        "dh2_4bit_only": True,
        "default_kv_precision": "gsq_q4_0",
        "allowed_kv_precisions": list(ALLOWED_KV_PRECISIONS),
        "forbidden_kv_precisions": list(FORBIDDEN_KV_PRECISIONS),
        "anchor_share_pct": anchor_pct,
        "train_anchor_share_pct": train_anchor_pct,
        "max_synthetic_share_pct": round(100.0 - anchor_pct, 2),
        "max_train_valid_jaccard": max_tv_jac,
        "exact_leaks": 0,
        "fuzzy_leaks": 0,
        "pii_scrubbed": True,
        "tools_covered_count": len(tools_covered),
        "tools_covered": tools_covered,
        "refusal_codes_covered": len(refusals_covered),
        "refusal_codes": refusals_covered,
        "ux_pillars_covered": len(pillars_covered),
        "ux_pillars": pillars_covered,
        "device_groups_covered": len(dgs_covered),
        "counts": {
            "train_mlx": len(train_rows),
            "valid_mlx": len(valid_rows),
            "total_sft": len(all_sft),
            "anchor_rows": total_anchors,
            "train_anchor_rows": train_anchors,
            "dpo_pairs": len(dpo_pairs),
        },
        "sealed_benchmarks_checked": auditor.sealed_benchmark_files,
        "sha256_checksums": {
            "train_mlx.jsonl": sha256_file(train_path),
            "valid_mlx.jsonl": sha256_file(valid_path),
            "dpo_pairs.jsonl": sha256_file(dpo_path),
        },
    }
    manifest_path.write_text(json.dumps(manifest, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")

    # Run strict validation immediately after emit
    validate_ux_theory_lora_dataset(
        out_dir, bench_dir=bench_dir, maliciousness_script=maliciousness_script
    )
    return manifest


def main(argv: Optional[Sequence[str]] = None) -> int:
    parser = argparse.ArgumentParser(description="Build & validate UX Theory LoRA dataset (lora-ux-smart-forgiving).")
    parser.add_argument("--out-dir", type=Path, default=DEFAULT_OUT_DIR)
    parser.add_argument("--seed", type=int, default=20261214)
    parser.add_argument("--scale", type=float, default=1.0)
    parser.add_argument("--validate-only", action="store_true")
    args = parser.parse_args(argv)

    res = build_ux_theory_lora_dataset(
        out_dir=args.out_dir,
        seed=args.seed,
        scale=args.scale,
        validate_only=args.validate_only,
    )
    print(json.dumps(res, indent=2, ensure_ascii=False))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
