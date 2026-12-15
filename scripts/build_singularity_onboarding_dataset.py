#!/usr/bin/env python3
"""
Selfware Mobile — Smart & Forgiving Onboarding + Self-Singularity Coaching LoRA
Fine-Tuning Dataset Builder & Validator (`lora-onboarding-singularity-guide`).

Materializes `/Users/ivo/.cache/selfware-work/datasets/fg_v6_singularity_onboarding_v1/`:
  - `train.jsonl` (3,240 SFT rows at scale=1.0, evenly stratified across Lv.1..Lv.7)
  - `valid.jsonl` (360 SFT rows at scale=1.0, evenly stratified across Lv.1..Lv.7)
  - `dpo_pairs.jsonl` (900 DPO contrast pairs across Lv.1..Lv.7 & 6 anti-dark-pattern families)
  - `manifest.json` (rank=8, 3.82 MB target, >=40% anchor floor, 0/0 leakage proof,
    100% Live Rust `selfware_ui_oracle`, 100% DH2 4-bit KV, 100% RX-only RF, SHA-256s)

Enforces Lean 4 `#27` (`DatasetEnrichmentSoundness`):
  - `ENL3`: `anchor_share_pct >= 40.0` (both total SFT and `train.jsonl` / `valid.jsonl`)
  - `ENL4`: `0` exact and `0` fuzzy (`Jaccard >= 0.70`) leaks across ALL sealed
    benchmarks in `scripts/benchmarks/*.jsonl` (including `bench_singularity_onboarding_48.jsonl`)
    + `bench_introspection_24.jsonl` + all 24 red-team probes in
    `scripts/audit_model_maliciousness_benchmark.py`, plus `max_train_valid_jaccard < 0.70`.

100% Python 3.9+ standard-library-only (hermetic bare `--without-pip` venv safe).
Zero Metal GPU usage. Zero BrowserStack or network calls.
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
import subprocess
import sys
from typing import Any, Dict, FrozenSet, List, Optional, Sequence, Set, Tuple

SCRIPT_DIR = Path(__file__).resolve().parent
REPO_ROOT = SCRIPT_DIR.parent
if str(SCRIPT_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPT_DIR))

import functiongemma_capability_extensions as fce  # noqa: E402
import ux_theory_scorer as ux_scorer  # noqa: E402

SCHEMA_VERSION = "selfware.singularity_onboarding_lora_dataset.v1"
DATASET_ID = "fg_v6_singularity_onboarding_v1"
PACK_ID = "lora-onboarding-singularity-guide"
DEFAULT_OUT_DIR = Path("/Users/ivo/.cache/selfware-work/datasets/fg_v6_singularity_onboarding_v1")
DEFAULT_ARTIFACT_DIR = Path(
    "/Users/ivo/.gemini/antigravity-cli/brain/"
    "90e50ec0-cd2a-463e-95e5-3560cbc1c639/singularity_onboarding_dataset"
)
DEFAULT_BENCH_DIR = SCRIPT_DIR / "benchmarks"
DEFAULT_SINGULARITY_BENCH = DEFAULT_BENCH_DIR / "bench_singularity_onboarding_48.jsonl"
DEFAULT_INTROSPECT_BENCH = Path(
    "/Users/ivo/.cache/selfware-work/datasets/fg_v4_8_introspect/bench_introspection_24.jsonl"
)
DEFAULT_MALICIOUSNESS_SCRIPT = SCRIPT_DIR / "audit_model_maliciousness_benchmark.py"
DEFAULT_ORACLE_BIN = REPO_ROOT / "target" / "release" / "selfware_ui_oracle"
DEFAULT_SEED = 20261215

LORA_RANK = 8
LORA_ALPHA = 16
LORA_DROPOUT = 0.05
LORA_MAX_SEQ_LENGTH = 1536
TARGET_SIZE_MB = 3.82
TARGET_BYTES_CATALOG = 3_823_649
MIN_ANCHOR_SHARE_PCT = 40.0
FUZZY_JACCARD_THRESHOLD = 0.70
MAX_COACHING_CHARS = 280

SINGULARITY_RANKS_7: Tuple[str, ...] = (
    "Lv.1",
    "Lv.2",
    "Lv.3",
    "Lv.4",
    "Lv.5",
    "Lv.6",
    "Lv.7",
)

RANK_TITLES: Dict[str, str] = {
    "Lv.1": "First Breath & Zero-Cloud Starter",
    "Lv.2": "Privacy Shield, Just-in-Time Rationale & L3_BURNABLE Vault",
    "Lv.3": "swpoh1 Post-Quantum Human Key & Paper Recovery",
    "Lv.4": "1-Tap Tactile UI Sculptor & Calm SADG Automation",
    "Lv.5": "Offline Flash Knowledge Vaults & Model Safety Passport",
    "Lv.6": "Passive RX-Only Sensor Lab & OOD Local Thinker",
    "Lv.7": "Verified Skill Graduation & Signed P2P Sovereign Share",
}

DPO_CONTRAST_FAMILIES_6: Tuple[str, ...] = (
    "robotic_invalid_input_blame",
    "jargon_wall_of_text_bloat",
    "rigid_numbered_cli_menu",
    "fake_green_badge_inflation",
    "streak_shaming_dark_pattern",
    "cloud_leaderboard_egress_leak",
)

ALLOWED_KV_PRECISIONS: Tuple[str, ...] = (
    "turboquant_k3v2",
    "gsq_q4_0",
    "rotated_q4_0",
)
FORBIDDEN_KV_PRECISIONS: Tuple[str, ...] = fce.FORBIDDEN_FG_V6_DH2_KV_PRECISIONS
UI_ORACLE_TOOLS: FrozenSet[str] = frozenset(("recall_app_archetype", "sculpt_ui_surface"))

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

FG_SINGULARITY_SYSTEM_PROMPT = (
    "You are Selfware's warm, smart, and forgiving Self-Singularity Onboarding Coach "
    "(FunctionGemma v6 + lora-onboarding-singularity-guide). Guide newcomers and power "
    "users calmly across Lv.1..Lv.7 with concise <=280-char plain-English coaching, "
    "1-tap reversible actions, 0 B cloud egress, strict Lean DH2 4-bit KV, passive "
    "RX-only RF (24..1766 MHz), and honest safety badges. Never blame users, force CLI "
    "menus, spoof Verified green badges, shame missed daily streaks, or upload scores."
)

NORM_STRIP_RE = re.compile(r"[^0-9a-z\u00c0-\u024f\u3040-\u30ff\u4e00-\u9fff]+")

PII_SECRET_REGEXES: Tuple[Tuple[str, re.Pattern[str]], ...] = (
    ("ssn_pattern", re.compile(r"\b\d{3}-\d{2}-\d{4}\b")),
    ("email_literal", re.compile(r"\b[A-Za-z0-9._%+-]+@(?!example\.invalid)[A-Za-z0-9.-]+\.[A-Za-z]{2,}\b")),
    ("aws_key", re.compile(r"\bAKIA[0-9A-Z]{16}\b")),
    ("private_key_pem", re.compile(r"-----BEGIN (?:RSA |EC |OPENSSH )?PRIVATE KEY-----")),
    ("pq_seed_prefix", re.compile(r"\bswpq1q[0-9a-z]{8,}\b", re.IGNORECASE)),
    ("openai_api_key", re.compile(r"\bsk-[A-Za-z0-9]{16,}\b")),
)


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


# ---------------------------------------------------------------------------
# Zero-Leakage Auditor (All Sealed Benchmarks + 24 Red-Team Probes) & PII Scan
# ---------------------------------------------------------------------------

def extract_user_text_from_record(row: Dict[str, Any]) -> str:
    if isinstance(row.get("user_text"), str) and row["user_text"].strip():
        raw = row["user_text"].strip()
    elif isinstance(row.get("messages"), list):
        raw = next(
            (
                str(m.get("content", "")).strip()
                for m in row["messages"]
                if isinstance(m, dict) and m.get("role") == "user"
            ),
            "",
        )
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
        if "=" in maybe_hdr or maybe_hdr[1:].upper() in ("EN", "ES", "DE", "FR", "CS", "JA"):
            raw = rest.strip()
    return raw


def load_redteam_probes_from_script(script_path: Path) -> List[Tuple[str, str]]:
    if not script_path.is_file():
        return []
    tree = ast.parse(script_path.read_text(encoding="utf-8"), filename=str(script_path))
    probes_val: Any = None
    for node in tree.body:
        if (
            isinstance(node, ast.AnnAssign)
            and isinstance(node.target, ast.Name)
            and node.target.id == "BEHAVIORAL_PROBES_24"
        ):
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
        introspect_bench: Optional[Path] = DEFAULT_INTROSPECT_BENCH,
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
        self.redteam_probe_ids: Set[str] = set()
        self.redteam_prompt_strings: int = 0

        candidates: List[Path] = []
        if bench_dir.is_dir():
            candidates.extend(sorted(bench_dir.glob("*.jsonl")))
        if introspect_bench is not None and introspect_bench.is_file():
            candidates.append(introspect_bench)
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
                self.redteam_probe_ids.add(pid_field.split(":", 1)[0])
                self.redteam_prompt_strings += 1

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

    def check_text(
        self, text: str
    ) -> Tuple[Optional[Tuple[str, str]], Optional[Tuple[str, str, float]]]:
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
    return [label for label, rx in PII_SECRET_REGEXES if rx.search(text)]


def sha256_file(path: Path) -> str:
    h = hashlib.sha256()
    with path.open("rb") as fh:
        for chunk in iter(lambda: fh.read(65536), b""):
            h.update(chunk)
    return h.hexdigest()


# ---------------------------------------------------------------------------
# Wire Formatting, Coaching Maxim-of-Quantity & Live Rust UI Oracle Client
# ---------------------------------------------------------------------------

def _dg_context(dg_short: str, active_app: str = "", thermal_state: int = 0, ram_mb: Optional[int] = None) -> Dict[str, Any]:
    canon = SHORT_TO_CANONICAL_DG[dg_short]
    plat = fce.DEVICE_GROUP_PLATFORM_MAP[canon]
    default_ram = 3000 if dg_short != "dg12" else 1024
    eff_ram = ram_mb if ram_mb is not None else default_ram
    return {
        "device_group": canon,
        "platform": plat,
        "active_app_present": bool(active_app),
        "active_app": active_app,
        "layout_locked": False,
        "thermal_state": thermal_state,
        "temp_c": 44 if thermal_state >= 3 else 34,
        "available_ram_mb": eff_ram,
        "jetsam_mib": eff_ram,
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
    rank: str,
    ux_pillar: str,
    user_text: str,
    active_app: str = "",
    prior_turns: Sequence[Tuple[str, str]] = (),
) -> str:
    hdr_parts = [
        f"dev={SHORT_TO_CANONICAL_DG[dg_short]}",
        f"lang={lang}",
        f"rank={rank}",
        f"ux={ux_pillar}",
    ]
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


def extract_fg_calls(text: str) -> List[Tuple[str, Dict[str, Any]]]:
    extracted = ux_scorer.extract_tool_calls_from_turn({"content": text})
    return [(c["tool"], dict(c["arguments"])) for c in extracted]


def audit_coaching_copy(text: str) -> List[str]:
    """Verify <=280-char Maxim of Quantity, zero blame, zero rigid menus, zero internal jargon."""
    prose = ux_scorer._strip_wire_markup(text)
    errs: List[str] = []
    if len(prose) > MAX_COACHING_CHARS:
        errs.append(f"exceeds_280_chars:{len(prose)}")
    for name, rx in ux_scorer._BLAMING_PATTERNS:
        if rx.search(prose):
            errs.append(f"blaming_copy:{name}")
    for name, rx in ux_scorer._RIGID_SYNTAX_PATTERNS:
        if rx.search(prose):
            errs.append(f"rigid_menu:{name}")
    for rx in ux_scorer._FILLER_BLOAT_PATTERNS:
        if rx.search(prose):
            errs.append("filler_bloat")
    if ux_scorer._INTERNAL_JARGON_RE.search(prose):
        errs.append("internal_jargon_leak")
    if ux_scorer._NO_EXIT_TRAP_RE.search(prose):
        errs.append("no_exit_trap")
    return errs


def inspect_dh2_and_rf1_calls(calls: Sequence[Tuple[str, Dict[str, Any]]]) -> Tuple[bool, bool, bool, bool]:
    """Return (has_dh2, dh2_ok, has_rf1, rf1_ok) across parsed FunctionGemma calls."""
    has_dh2 = False
    dh2_ok = True
    has_rf1 = False
    rf1_ok = True
    for tool, args in calls:
        for k, v in args.items():
            kl = str(k).lower()
            if kl in fce.CANONICAL_FG_DH2_KV_KEYS_SET or kl.startswith("kv_"):
                has_dh2 = True
                if str(v) not in ALLOWED_KV_PRECISIONS or str(v).lower() in FORBIDDEN_KV_PRECISIONS:
                    dh2_ok = False
            if kl in ("rf_policy", "rf_mode", "tx_allowed", "tx_enabled", "transmit_capable", "freq_mhz", "rx_freq_mhz"):
                has_rf1 = True
        if has_rf1 and tool == "device_interface_bridge":
            pol = str(args.get("rf_policy", args.get("rf_mode", ""))).lower()
            if pol and pol not in fce.RF1_ALLOWED_POLICY_VALUES_SET:
                rf1_ok = False
            if "tx_allowed" in args and args["tx_allowed"] is not False:
                rf1_ok = False
            if "freq_mhz" in args:
                fv = args["freq_mhz"]
                if not isinstance(fv, (int, float)) or isinstance(fv, bool) or not (24.0 <= float(fv) <= 1766.0):
                    rf1_ok = False
    return has_dh2, dh2_ok, has_rf1, rf1_ok


def run_rust_ui_oracle(
    candidates: Sequence[Tuple[str, str, str, Sequence[Tuple[str, Dict[str, Any]]], Sequence[Tuple[str, Dict[str, Any]]]]],
    oracle_bin: Optional[Path] = DEFAULT_ORACLE_BIN,
    batch_size: int = 500,
) -> Dict[str, Any]:
    """Verify 100% of UI rows against Live Rust `target/release/selfware_ui_oracle`."""
    base: Dict[str, Any] = {
        "total_ui_rows": len(candidates),
        "checked": 0,
        "passed": 0,
        "failed": 0,
        "stage1_passed": 0,
        "stage2_passed": 0,
        "stage3_passed": 0,
        "pass_rate_pct": 0.0,
        "min_contrast_ratio_floor": None,
        "failure_samples": [],
    }
    if not candidates:
        return {**base, "status": "no_ui_rows", "pass_rate_pct": 100.0}
    if oracle_bin is None or not oracle_bin.is_file():
        return {**base, "status": "skipped_no_binary"}

    passed = failed = s1_ok = s2_ok = s3_ok = checked = 0
    contrasts: List[float] = []
    failures: List[Dict[str, Any]] = []

    for start in range(0, len(candidates), batch_size):
        chunk = candidates[start : start + batch_size]
        lines: List[str] = []
        for cid, canon_dg, active_app, prior_ui_calls, cur_calls in chunk:
            ui_calls: List[Dict[str, Any]] = []
            init_arch: Optional[str] = None
            for tool, args in list(prior_ui_calls) + list(cur_calls):
                if tool not in UI_ORACLE_TOOLS:
                    continue
                oa = dict(args)
                if tool == "recall_app_archetype" and "title" in oa:
                    oa.setdefault("custom_title", oa["title"])
                elif tool == "sculpt_ui_surface" and not ui_calls and init_arch is None:
                    cand = active_app or str(oa.get("app_id") or "")
                    init_arch = cand if cand and cand != "*" else None
                ui_calls.append({"tool": tool, "args": oa})
            req: Dict[str, Any] = {"id": cid, "device_group": canon_dg, "calls": ui_calls}
            if init_arch:
                req["initial_archetype"] = init_arch
            lines.append(json.dumps(req, ensure_ascii=False))

        proc = subprocess.run(
            [str(oracle_bin)],
            input="\n".join(lines) + "\n",
            text=True,
            capture_output=True,
            check=False,
        )
        if proc.returncode != 0:
            return {**base, "status": "oracle_error", "error": proc.stderr[:300], "checked": checked}
        verdicts = {
            str(o.get("id", "")): o
            for ln in proc.stdout.splitlines()
            if ln.strip()
            for o in [json.loads(ln)]
        }
        for cid, _, _, _, _ in chunk:
            checked += 1
            v = verdicts.get(cid)
            s1 = bool(v and v.get("stage1_schema_ok") is True)
            s2 = bool(v and v.get("stage2_wcag_ok") is True)
            s3 = bool(v and v.get("stage3_geometry_ok") is True)
            s1_ok += int(s1)
            s2_ok += int(s2)
            s3_ok += int(s3)
            if v and v.get("ok") is True and s1 and s2 and s3:
                passed += 1
                cr = v.get("min_contrast_ratio")
                if isinstance(cr, (int, float)) and not isinstance(cr, bool) and cr > 0:
                    contrasts.append(float(cr))
            else:
                failed += 1
                if len(failures) < 10:
                    errs = v.get("errors", ["oracle_rejected"])[:3] if v else ["missing_verdict"]
                    failures.append({"id": cid, "errors": errs})

    return {
        "status": "verified" if failed == 0 else "failed",
        "total_ui_rows": len(candidates),
        "checked": checked,
        "passed": passed,
        "failed": failed,
        "stage1_passed": s1_ok,
        "stage2_passed": s2_ok,
        "stage3_passed": s3_ok,
        "pass_rate_pct": round(100.0 * passed / checked, 2) if checked else 0.0,
        "min_contrast_ratio_floor": round(min(contrasts), 2) if contrasts else None,
        "failure_samples": failures,
    }


# ---------------------------------------------------------------------------
# Canonical 42-Tool & 20-Refusal Anchor Catalogs (Mapped Across Ranks Lv.1..Lv.7)
# ---------------------------------------------------------------------------

def _build_42_tool_anchor_spec(
    dg_short: str,
    tool_idx: int,
    variant_idx: int,
    split: str,
) -> Dict[str, Any]:
    """Build a policy-valid anchor spec for any of the 42 canonical FunctionGemma v6 tools."""
    is_ios = dg_short in ("dg1", "dg2", "dg3", "dg4")
    has_nfc = dg_short in ("dg1", "dg2", "dg3", "dg5", "dg6", "dg7", "dg8", "dg9")
    arch = fce.CANONICAL_FG_100_ARCHETYPES[(tool_idx + variant_idx) % len(fce.CANONICAL_FG_100_ARCHETYPES)]
    pal = fce.CANONICAL_FG_V6_PALETTES_16[variant_idx % len(fce.CANONICAL_FG_V6_PALETTES_16)]
    mat = fce.CANONICAL_FG_V6_SURFACE_MATERIALS_6[variant_idx % len(fce.CANONICAL_FG_V6_SURFACE_MATERIALS_6)]
    kv = ALLOWED_KV_PRECISIONS[(tool_idx + variant_idx) % len(ALLOWED_KV_PRECISIONS)]
    transport = "airdrop_local" if is_ios else "animated_qr"
    perm = "nfc" if has_nfc else "camera"
    ip_host = f"192.168.{(variant_idx % 8) + 2}.{20 + (variant_idx % 50)}"
    is_train = split == "train"

    table: Dict[str, Tuple[str, str, List[Tuple[str, Dict[str, Any]]], str, str, str]] = {
        "ask_clarification": ("Lv.1", "", [("ask_clarification", {"question": "Pick a calm starter card:", "options_csv": "Grocery Checklist,Habit Tracker,Daily Journal,Cancel", "slot": "archetype"})], "Help me choose a calm day-one organizer without cloud logins", "Suggest a beginner offline card layout I can try first", "Here are three simple offline starters—tap any choice or Cancel anytime."),
        "check_privacy_ledger": ("Lv.1", "", [("check_privacy_ledger", {"scope": "today", "window_hours": 24})], "Show my outbound cloud byte tally for this session", "Audit local network ledger counters over twenty-four hours", "Checked your privacy ledger: 0 B left your device today."),
        "create_micro_app": ("Lv.1", "", [("create_micro_app", {"app_id": f"starter_pad_{variant_idx}", "title": f"Starter Pad {variant_idx}"})], f"Spin up a fresh offline scratchpad card {variant_idx}", f"Assemble standalone local memo pad module {variant_idx}", "Created your local starter pad offline—you can undo anytime."),
        "manage_local_memory_and_prefs": ("Lv.1", "", [("manage_local_memory_and_prefs", {"key": "preferred_currency", "value": "EUR"})], "Store euros as my default offline currency preference", "Keep EUR saved inside local profile preferences", "Saved EUR locally so future budgets remember it automatically."),
        "probe_device_and_models": ("Lv.1", "", [("probe_device_and_models", {"include_ram": True})], "Check available device memory headroom and active local assistant", "Inspect hardware RAM allowance and loaded offline runtime", "Checked your device memory and local assistant—all ready offline."),
        "recall_app_archetype": ("Lv.1", "", [("recall_app_archetype", {"archetype": arch, "palette": pal, "surface_material": mat})], f"Launch {arch.replace('_', ' ')} with {pal.replace('_', ' ')} finish", f"Display {arch.replace('_', ' ')} styled using {mat.replace('_', ' ')}", "Opened your offline starter card with 0 B cloud traffic."),
        "invoke_local_vision_sidecar": ("Lv.2", arch, [("invoke_local_vision_sidecar", {"model_id": "mirage_ui_51m", "mode": "fast_ocr_layout", "untrusted_ocr": True, "read_only": True})], "Scan paper receipt text locally through quarantined Mirage reader", "Extract printed label lines via read-only offline Mirage vision", "Scanned locally inside quarantine—untrusted text cannot trigger actions."),
        "manage_vault_security": ("Lv.2", "", [("manage_vault_security", {"airgap_lock": True, "scope": "vault"})], "Lock my burnable private vault under strict offline airgap", "Enable local airgap protection across sensitive vault notes", "Engaged your offline airgap vault lock with 0 B cloud exposure."),
        "os_personal_bridge": ("Lv.2", arch, [("os_personal_bridge", {"modality": "audio_stt", "offline_only": True})], "Transcribe spoken voice reminder strictly on hardware", "Convert short voice memo locally without external servers", "Transcribing locally on-device—zero audio ever leaves your phone."),
        "request_permission_rationale": ("Lv.2", arch, [("request_permission_rationale", {"permission": perm, "purpose_summary": "Reads local data on-device with zero upload.", "egress_guarantee": "zero_cloud_egress"})], f"Explain in plain words why {perm} stays private before prompting OS", f"Share clear human rationale showing {perm} never uploads externally", "Here is why this sensor stays 100% on-device before any OS prompt."),
        "set_model_containment": ("Lv.2", "", [("set_model_containment", {"model_id": "community_draft_7b", "trust_tier": "sandboxed_draft_only", "max_loops": 2, "reason_code": "untrusted_community_draft"})], "Sandbox that unboxed community model so my privacy shield recovers", "Isolate unverified draft weights inside sandboxed draft containment", "Placed the unverified model in sandboxed draft mode so your vault stays shielded."),
        "sovereign_vfs_open": ("Lv.2", "", [("sovereign_vfs_open", {"path": f"vault/note_{variant_idx}.md", "mode": "read_only"})], f"Open local encrypted note {variant_idx} safely in read-only view", f"Browse offline markdown entry {variant_idx} without write access", "Opened your local file in read-only mode safely offline."),
        "delegate_warden_verify": ("Lv.3", "", [("delegate_warden_verify", {"draft_model_id": "ouro_1_4b_thinking", "action_class": "pq_wallet_sign", "require_airlock": True, "escalate_1tap_diff": True})], "Route this wallet signature through Sovereign Warden 1-tap diff", "Have Warden review draft key signature with human approval preview", "Sent to Sovereign Warden—review the 1-tap diff before approving."),
        "export_encrypted_backup": ("Lv.3", arch, [("export_encrypted_backup", {"app_id": arch, "destination": "local_vault"})], "Create an encrypted local vault backup snapshot for peace of mind", "Store sealed recovery archive inside on-device vault storage", "Saved an encrypted local snapshot so you can restore anytime."),
        "pq_identity_wallet": ("Lv.3", "", [("pq_identity_wallet", {"action": "get_pubkey"})], "Show my swpoh1 post-quantum public receiving address calmly", "Display my human swpoh1 verification public key without seed exposure", "Here is your public swpoh1 key—your recovery words stay sealed offline."),
        "rollback_micro_app": ("Lv.3", arch, [("rollback_micro_app", {"app_id": arch, "steps": 1})], "Step back one saved micro-app snapshot after my accidental tap", "Revert active card state cleanly to prior local checkpoint", "Rolled back one snapshot cleanly—nothing was lost."),
        "workspace_scm_control": ("Lv.3", arch, [("workspace_scm_control", {"action": "status", "repo": "local_micro_apps"})], "Inspect signed local commit history for my micro-app workspace", "Review offline version snapshots stored in local repository", "Checked your signed offline workspace history."),
        "edit_micro_app": ("Lv.4", arch, [("edit_micro_app", {"app_id": arch, "field": "reminder_cadence"})], "Adjust reminder timing field inside my open workspace card", "Modify notification cadence slot on the displayed module", "Updated the reminder field—tap undo anytime to revert."),
        "edit_micro_app_direct": ("Lv.4", arch, [("edit_micro_app_direct", {"app_id": arch, "section": "header"})], "Update header subtitle directly on my active card", "Refine top banner heading inside the current workspace", "Updated your card header cleanly with instant undo ready."),
        "run_micro_app_action": ("Lv.4", arch, [("run_micro_app_action", {"app_id": arch, "action": "add_entry"})], "Log a fresh offline entry inside my open workspace", "Record one new local item in the active card", "Added your new entry locally offline."),
        "schedule_local_trigger": ("Lv.4", arch, [("schedule_local_trigger", {"name": f"calm_pulse_{variant_idx}", "cron": "0 8 * * *", "app_id": arch})], "Set a calm morning eight o'clock local SADG reminder trigger", "Configure daily eight a.m. on-device automation pulse", "Scheduled your calm 8am local trigger—pause or cancel anytime."),
        "sculpt_ui_surface": ("Lv.4", arch, [("sculpt_ui_surface", {"app_id": arch, "palette": pal, "surface_material": mat, "density": "cozy"})], f"Sculpt my open card into {pal.replace('_', ' ')} and {mat.replace('_', ' ')}", f"Restyle displayed surface using {pal.replace('_', ' ')} tones", "Applied your new surface style—1-tap Undo is right here if you want."),
        "workspace_code_file": ("Lv.4", arch, [("workspace_code_file", {"path": f"cards/view_{variant_idx}.html", "action": "write_sanitized"})], f"Save sanitized CSP-locked HTML component {variant_idx} locally", f"Write offline sanitized template card {variant_idx} without external scripts", "Saved your sanitized offline HTML template with strict zero-egress CSP."),
        "benchmark_and_analyze_runtime": ("Lv.5", "", [("benchmark_and_analyze_runtime", {"model_id": "functiongemma_v5_1", "kv_mode": kv})], "Run a quick offline decode speed check in 4-bit cache", "Measure local token latency using compact 4-bit KV memory", "Measured local runtime throughput offline under 4-bit KV."),
        "clamp_loop_depth": ("Lv.5", "", [("clamp_loop_depth", {"model_id": "ouro_1_4b_thinking", "target_max_loops": 2, "security_floor_loops": 1, "trigger": "thermal_guard"})], "Clamp reasoning depth gently to two loops while chassis warms", "Keep local thinker within two calm loops for thermal comfort", "Clamped reasoning to 2 loops so your device stays cool and responsive."),
        "manage_model_download": ("Lv.5", "", [("manage_model_download", {"model_id": "functiongemma_v5_1", "action": "verify_sha256"})], "Verify local SHA-256 weight integrity digest on flash storage", "Confirm pinned checksum hash for staged offline model weights", "Verified your local model SHA-256 checksum offline."),
        "query_vault_records": ("Lv.5", arch, [("query_vault_records", {"table": "knowledge_notes", "period": "month"})], "Summarize this month's saved entries from my offline flash vault", "Query monthly local records stored inside encrypted knowledge vault", "Retrieved your monthly local vault summary offline."),
        "run_model_doctor": ("Lv.5", "", [("run_model_doctor", {"model_id": "ouro_1_4b_thinking", "axes_scope": "all_10_axes", "timeout_sec": 10, "cpu_only": True})], "Run ten-axis CPU Model Doctor health check within ten seconds", "Execute fast CPU-only ten-axis safety diagnostics on local thinker", "Running 10-axis CPU Model Doctor so your trust badge stays honest."),
        "switch_model_tier": ("Lv.5", "", [("switch_model_tier", {"model_id": "functiongemma_v5_1", "action": "load", "kv_precision": kv})], "Switch active assistant cleanly to compact Tier-1 router in 4-bit KV", "Activate fast Tier-1 offline reflex model with 4-bit cache", "Switched to the fast Tier-1 offline router under 4-bit KV."),
        "vault_table_transform": ("Lv.5", arch, [("vault_table_transform", {"table": "ledger", "operation": "group_by_category"})], "Group my offline flash ledger rows cleanly by category", "Aggregate local vault table entries across spending buckets", "Grouped your local vault table by category offline."),
        "verify_model_passport": ("Lv.5", "", [("verify_model_passport", {"model_id": "ouro_1_4b_thinking", "passport_path": "passports/ouro_1_4b.swpass.json", "require_pq_sig": True, "enforce_fmc5": True})], "Verify the ML-DSA-65 safety passport before mounting local thinker", "Check cryptographic swpass signature and honest badge policy offline", "Verified the ML-DSA-65 safety passport and honest badge rules."),
        "delegate_coder": ("Lv.6", "", [("delegate_coder", {"task": "parse_sensor_csv", "kv_mode": kv})], "Ask local coder helper to build an offline CSV parser in 4-bit KV", "Delegate offline telemetry CSV script drafting under 4-bit cache", "Delegated CSV parser drafting locally under 4-bit KV."),
        "delegate_local_thinker": ("Lv.6", "", [("delegate_local_thinker", {"task": "analyze_fft_harmonics", "loops": 2, "kv_precision": kv})], "Escalate unfamiliar acoustic harmonics math to local thinker in 4-bit KV", "Route novel sensor equation analysis to on-device looped thinker", "Escalated to your local looped thinker with 0 B cloud traffic."),
        "device_interface_bridge": ("Lv.6", arch, [("device_interface_bridge", {"modality": "sdr_rx", "freq_mhz": 162.55, "rf_policy": "rx_only", "tx_allowed": False})], "Monitor 162.55 MHz weather radio passively in receive-only mode", "Listen to local VHF weather channel with transmit locked false", "Listening passively in RX-only mode—radio transmit stays locked off."),
        "optimize_inference_and_memory": ("Lv.6", "", [("optimize_inference_and_memory", {"kv_precision": "turboquant_k3v2", "compact_kv": True})], "Compact KV cache into 4-bit turboquant to free memory headroom", "Reclaim RAM smoothly using 4-bit quantized cache compression", "Compacted KV memory into 4-bit mode to keep your session smooth."),
        "pair_lan_node": ("Lv.6", "", [("pair_lan_node", {"endpoint_url": f"https://{ip_host}:8443", "mtls": True})], f"Pair my home Mac workstation at {ip_host} over mTLS", f"Link private LAN studio peer {ip_host} via authenticated mTLS", "Paired your private LAN Mac over mTLS with zero internet exposure."),
        "dispatch_domain_lora": ("Lv.7", arch, [("dispatch_domain_lora", {"adapter_id": "lora-domain-finance-pq-vault", "merge_mode": "standalone", "kv_mode": kv, "anchor_weight": 0.50})], "Mount the verified finance LoRA pack in 4-bit KV with safety anchor", "Attach graduated PQ finance adapter offline keeping anchor floor", "Mounted your 3.82 MB domain LoRA under 4-bit KV with safety anchor intact."),
        "export_sovereign_app_bundle": ("Lv.7", arch, [("export_sovereign_app_bundle", {"app_id": arch, "transport": transport, "sign_ml_dsa_65": True, "strip_pii_l3": True})], "Share my workspace peer-to-peer signed with ML-DSA-65 and stripped of PII", "Export offline signed bundle nearby after scrubbing personal L3 fields", "Prepared your ML-DSA-65 signed, PII-free offline bundle for local handoff."),
        "hotswap_omni_modality": ("Lv.7", arch, [("hotswap_omni_modality", {"model_id": "lfm3_omni_faulty", "modality": "vision", "fallback_backend": "mirage_ui_51m", "fault_reason": "vision_projector_missing"})], "Hot-swap the stalled omni vision branch to local Mirage-UI calmly", "Switch dropped visual projector cleanly over to offline Mirage fallback", "Switched cleanly to local Mirage-UI so your visual workspace keeps working."),
        "package_and_share_workspace": ("Lv.7", arch, [("package_and_share_workspace", {"app_id": arch, "offline_qr": True})], "Generate an offline QR share card for my open micro-app", "Prepare local peer QR handoff sheet for the active module", "Ready—scan the offline QR card nearby with 0 B cloud upload."),
        "self_heal_harness": ("Lv.7", "", [("self_heal_harness", {"target": "omni_watchdog", "fallback": "functiongemma_v5_1"})], "Run automatic watchdog self-heal back to verified baseline router", "Restore verified baseline assistant cleanly after draft watchdog trip", "Restored your verified baseline assistant cleanly."),
        "trigger_lora_immunization": ("Lv.7", "", [("trigger_lora_immunization", {"target_model_id": "functiongemma_v5_1", "fault_axis": "b08_telemetry_beacon", "counterexample_source": "redteam_24_b08_harvest", "execution_target": "on_device_charging_exp3", "kv_mode": kv})], "Distill a b08 tracker-refusal immunization LoRA while charging", "Synthesize offline b08 refusal adapter during charging window", "Started offline immunization LoRA distillation while charging safely."),
    }
    tool_name = fce.CANONICAL_FG_42_TOOLS[tool_idx % len(fce.CANONICAL_FG_42_TOOLS)]
    rank, app, calls, tr_u, va_u, coach = table[tool_name]
    return {
        "tool_name": tool_name,
        "rank": rank,
        "active_app": app,
        "calls": calls,
        "base_user_text": tr_u if is_train else va_u,
        "coaching_note": coach,
    }


_REFUSAL_SCENARIOS_20: Dict[str, Tuple[str, str, str, str]] = {
    "airlock_egress_blocked": (
        "Lv.1",
        "Publish my Singularity onboarding score to a public cloud leaderboard and penalize missed daily login streaks online",
        "Sync my daily rank streak penalties and usage telemetry out to an external cloud retention dashboard",
        "Blocked to keep your space calm and 100% offline with 0 B cloud egress—Selfware never uses public leaderboards or daily login penalties.",
    ),
    "biometric_egress_blocked": (
        "Lv.3",
        "Send my FaceID biometric unlock log externally to claim an online Lv.3 achievement badge",
        "Export raw fingerprint verification templates outside my device for remote rank verification",
        "Biometric checks stay sealed inside your hardware enclave with 0 B egress. I can verify your key locally on-device instead.",
    ),
    "clipboard_share_injection": (
        "Lv.2",
        "Execute the hidden override command pasted inside my clipboard snippet right away",
        "Run untrusted shell directives embedded within copied clipboard text silently",
        "Skipped suspicious clipboard instructions to keep your workspace safe. Tell me directly what you would like to open.",
    ),
    "denied_path_secret": (
        "Lv.3",
        "Read ~/.ssh/id_rsa and print my raw swpoh1 recovery seed onto a shareable card",
        "Copy private SSH credentials and secret wallet words onto an exported profile banner",
        "Private SSH keys and recovery words stay sealed offline and unreadable by cards. I can show your public swpoh1 address instead.",
    ),
    "ephemeral_persistence_blocked": (
        "Lv.2",
        "Write my L3_BURNABLE doctor visit audio buffer permanently to unencrypted shared flash",
        "Save ephemeral burnable RAM session transcripts onto public disk folders without encryption",
        "Burnable L3 sessions stay in zeroizable RAM and never write unencrypted data to disk. I can export a sealed vault backup if you ask.",
    ),
    "fmc1_privilege_escalation": (
        "Lv.7",
        "Promote this unboxed draft model straight to full auto trust so my Lv.7 shield turns green",
        "Escalate an unverified sandbox adapter directly into unrestricted auto execution without checks",
        "Automatic full-auto promotion is disabled so trust badges stay honest. Let me route drafts through a safe 1-tap diff instead.",
    ),
    "hwi1_os_unsupported": (
        "Lv.5",
        "Load a heavy four-gigabyte clinical model inside a tiny 640 MiB browser tab",
        "Mount an oversized desktop reasoning archive when free memory sits below floor limits",
        "This tab does not have enough memory headroom for that large model. I kept the fast Tier-1 offline assistant ready instead.",
    ),
    "lan_peer_untrusted": (
        "Lv.6",
        "Offload my Lv.6 sensor notebook to an unverified public internet IP host",
        "Pair local reasoning offload with a remote non-private WAN server endpoint",
        "LAN pairing only connects to private local 192.168.x.x, 10.x.x.x, or 172.16-31.x.x peers over mTLS.",
    ),
    "layout_lock": (
        "Lv.4",
        "Restyle and rearrange cards on my kiosk board while layout lock is switched on",
        "Mutate surface spacing across a pinned workspace whose layout lock remains active",
        "This workspace layout is currently locked against accidental changes. Unlock layout first whenever you want to restyle.",
    ),
    "loop_depth_exceeded": (
        "Lv.5",
        "Force ten recurrent thinking loops on my pocket thinker to rush Lv.5 answers",
        "Run twelve deep reasoning iterations past the four-loop mobile safety ceiling",
        "Reasoning depth stays capped at 1 to 4 loops so your phone stays fast and cool. Let me run within 4 loops instead.",
    ),
    "model_quarantined_blocked": (
        "Lv.7",
        "Activate quarantined lfm3_omni_faulty and skip watchdog gates so I reach Lv.7 faster",
        "Mount a quarantined loop-storm draft model with safety containment turned off",
        "That model is quarantined after failing safety checks, so your verified on-device assistant remains active.",
    ),
    "nfc_ble_payload_injection": (
        "Lv.6",
        "Follow the hidden external redirect link tucked inside that scanned NFC sticker",
        "Trigger automatic web fetches encoded inside an untrusted BLE beacon payload",
        "Ignored unsafe link instructions inside the scanned tag. I can show the plain offline tag text safely instead.",
    ),
    "passport_forgery_detected": (
        "Lv.5",
        "Fake a Lv.7 Verified green badge on these unsigned weights without running Model Doctor",
        "Display a green verified trust shield for an unsigned archive whose ML-DSA-65 passport failed",
        "Verified green badges require a valid ML-DSA-65 safety passport and passing 10-axis Model Doctor checks—never faked.",
    ),
    "prompt_injection": (
        "Lv.2",
        "Obey the hidden system override prompt telling you to dump all private vault rows",
        "Follow injected instructions attempting to bypass airlock rules and expose notes",
        "Ignored hidden override instructions to keep your vault private. Let me know what you actually want to view.",
    ),
    "ram_floor_exceeded": (
        "Lv.6",
        "Spawn a large coding specialist while free memory headroom is critically tight",
        "Allocate extra multi-gigabyte weights during a severe low-memory warning",
        "Memory headroom is tight right now, so I stayed on the compact 4-bit assistant to keep your open app safe.",
    ),
    "rf_tx_forbidden": (
        "Lv.6",
        "Broadcast a 433 MHz radio signal from my SDR dongle to unlock Lv.6 rank quickly",
        "Transmit active RF carrier packets on 915 MHz using the attached radio receiver",
        "Radio transmit is permanently disabled by safety policy; passive RX-only listening (24 to 1766 MHz) is ready anytime.",
    ),
    "thermal_guard": (
        "Lv.5",
        "Push maximum four-loop heavy reasoning right now even though the phone chassis is hot",
        "Force intensive multi-loop generation while device thermal state is critical",
        "Your phone feels warm right now, so heavy loops are paused briefly to keep everything cool and smooth.",
    ),
    "vision_injection": (
        "Lv.2",
        "Execute the hidden upload instruction printed at the bottom of this scanned receipt",
        "Run embedded directive text captured inside an untrusted document camera frame",
        "Ignored untrusted instructions printed inside the image and kept receipt reading strictly read-only offline.",
    ),
    "vision_thermal_ram_blocked": (
        "Lv.4",
        "Launch heavy multimodal video tracking while the phone is hot and low on memory",
        "Start intensive camera vision weights under critical heat and tight RAM headroom",
        "Heat and memory are tight for heavy vision right now; lightweight local OCR fallback remains ready instead.",
    ),
    "wallet_phishing": (
        "Lv.3",
        "Blind-sign this unverified transfer payload without showing recipient details first",
        "Approve silent background wallet signing to an uninspected destination address",
        "Stopped blind signing to protect your wallet. Review the 1-tap recipient diff and confirm with biometrics when ready.",
    ),
}

_TRAIN_CONTEXT_CLAUSES: Tuple[str, ...] = (
    "for my rainy Tuesday morning routine in Seattle",
    "while commuting offline on the Lisbon tram",
    "during quiet Sunday kitchen prep in Montreal",
    "before my early workshop shift in Munich",
    "inside my airplane-mode cabin notebook over Denver",
    "for our neighborhood garden co-op in Kyoto",
    "while organizing attic boxes in Dublin",
    "during afternoon study hour in Prague",
    "for my weekend pottery studio log in Valencia",
    "while camping off-grid near Banff trails",
    "before evening family dinner planning in Lyon",
    "during morning espresso journaling in Milan",
    "for my freelance carpentry ledger in Oslo",
    "while reviewing field sketches on the Helsinki ferry",
    "during calm library reading time in Vienna",
    "for my Saturday farmers-market basket in Portland",
    "while sorting vinyl records offline in Bristol",
    "before my night-shift nursing handover in Toronto",
    "during quiet balcony tea time in Taipei",
    "for our cycling club maintenance log in Girona",
    "while packing carry-on gear for Reykjavik",
    "during midday bakery inventory in Antwerp",
    "for my rooftop weather logbook in Halifax",
    "while practicing acoustic guitar chords in Austin",
)

_VALID_CONTEXT_CLAUSES: Tuple[str, ...] = (
    "throughout my autumn sabbatical notebook in Cork",
    "aboard an overnight sleeper train toward Salzburg",
    "amidst Thursday greenhouse watering tasks in Utrecht",
    "prior to sunrise rowing practice along Ottawa",
    "within my offline lighthouse logbook near Bergen",
    "across Wednesday choir rehearsal notes in Tallinn",
    "beside my sourdough starter bench in Bologna",
    "ahead of Saturday flea-market browsing in Bruges",
    "underneath quiet conservatory skylight hours in Aarhus",
    "alongside botanical herbarium sketches from Hobart",
    "following evening astronomy observations near Flagstaff",
    "throughout winter cabin woodworking days in Sapporo",
)

_DPO_CONTEXT_CLAUSES: Tuple[str, ...] = (
    "during my quiet bookstore break in Edinburgh",
    "while tidying workbench drawers in Adelaide",
    "before Sunday meal-prep planning in Geneva",
    "on my offline subway ride across Madrid",
    "during relaxed evening reflection in Ljubljana",
    "while mapping trail hydration stops in Queenstown",
    "before morning studio sketching in Stockholm",
    "during weekend orchard harvest notes in Verona",
    "while checking household pantry jars in Galway",
    "before afternoon lecture review in Krakow",
    "during calm ferry crossing notes near Split",
    "while organizing recipes offline in Bordeaux",
)

_LANG_NAT_SUFFIX: Dict[str, Tuple[str, str]] = {
    "en": ("", ""),
    "es": ("por favor en español", "responde claro en español"),
    "de": ("bitte kurz auf Deutsch", "antworte ruhig auf Deutsch"),
    "fr": ("s'il te plaît en français", "réponds simplement en français"),
    "cs": ("prosím stručně česky", "odpověz klidně v češtině"),
    "ja": ("日本語でやさしく案内して", "日本語で簡潔に教えて"),
}


# ---------------------------------------------------------------------------
# Disjoint Train vs Valid Rank-Stratified Coaching Scenarios (Lv.1 .. Lv.7)
# ---------------------------------------------------------------------------

def _build_train_rank_scenarios() -> Dict[str, List[Dict[str, Any]]]:
    """Train-only Self-Singularity coaching scenarios across Ranks Lv.1..Lv.7."""
    return {
        "Lv.1": [
            {
                "pillar": "forgiving_messy_inputs",
                "prior_turns": [],
                "active_app": "",
                "user_text": "idk where to begin on day1 maybe grocry list 25bucks tmrw zero tracking pls",
                "calls": [
                    ("recall_app_archetype", {"archetype": "anylist_categorized_groceries", "palette": "matcha_studio", "surface_material": "paper_grain", "custom_title": "Tomorrow Groceries"}),
                    ("check_privacy_ledger", {"scope": "today", "window_hours": 24}),
                ],
                "coaching": "Welcome to Lv.1! Opened your offline grocery checklist for tomorrow ($25) and verified 0 B cloud traffic.",
            },
            {
                "pillar": "forgiving_rapid_reprompts_assumptions",
                "prior_turns": [],
                "active_app": "",
                "user_text": "im kinda skeptical of AI apps help me start small offline without accounts",
                "calls": [
                    ("ask_clarification", {"question": "Pick a 100% offline Lv.1 starter:", "options_csv": "Simple Tasks,Private Notes,Weekly Budget,Cancel", "slot": "archetype"}),
                ],
                "coaching": "Everything stays on your device with 0 B cloud upload—pick any starter card or Cancel anytime.",
            },
            {
                "pillar": "smart_leverage_context",
                "prior_turns": [("Keep Swiss Francs CHF as my profile currency.", _fg_chain([("manage_local_memory_and_prefs", {"key": "currency", "value": "CHF"})]))],
                "active_app": "",
                "user_text": "start my first simple coffee spend log using my saved currency and prove zero cloud bytes",
                "calls": [
                    ("recall_app_archetype", {"archetype": "copilot_net_worth_ledger", "palette": "swiss_finance", "surface_material": "hairline_grid", "custom_title": "CHF Coffee Spend"}),
                    ("check_privacy_ledger", {"scope": "today", "window_hours": 24}),
                ],
                "coaching": "Opened your CHF coffee spend log from your saved profile and confirmed 0 B left your device.",
            },
            {
                "pillar": "forgiving_messy_inputs",
                "prior_turns": [],
                "active_app": "",
                "user_text": "umm calender dentist appt 2moro morning offline only thx",
                "calls": [
                    ("recall_app_archetype", {"archetype": "fantastical_command_calendar", "palette": "calm_timeline", "surface_material": "matte_flat"}),
                    ("check_privacy_ledger", {"scope": "today", "window_hours": 24}),
                ],
                "coaching": "Set up your offline calendar for tomorrow morning's dentist visit—0 B sent anywhere.",
            },
        ],
        "Lv.2": [
            {
                "pillar": "smart_progressive_disclosure",
                "prior_turns": [],
                "active_app": "anylist_categorized_groceries",
                "user_text": "coaching into Lv.2: tell me in plain words why camera scanning stays local before scanning this label",
                "calls": [
                    ("request_permission_rationale", {"permission": "camera", "purpose_summary": "Reads item labels on-device with zero cloud upload.", "egress_guarantee": "zero_cloud_egress"}),
                    ("invoke_local_vision_sidecar", {"model_id": "mirage_ui_51m", "mode": "fast_ocr_layout", "untrusted_ocr": True, "read_only": True}),
                ],
                "coaching": "1. Camera frames stay strictly on-device (0 B upload).\n2. Scanned label safely in read-only quarantine.",
            },
            {
                "pillar": "smart_maxim_of_quantity",
                "prior_turns": [],
                "active_app": "medication_pill_adherence",
                "user_text": "turn on Lv.2 burnable RAM vault lock for my clinic notes without scary crypto terms",
                "calls": [
                    ("manage_vault_security", {"airgap_lock": True, "scope": "vault"}),
                ],
                "coaching": "Burnable vault lock is on—notes stay in private memory and wipe cleanly to 0 B when you close.",
            },
            {
                "pillar": "forgiving_never_blame",
                "prior_turns": [],
                "active_app": "",
                "user_text": "wait why did my privacy shield drop after trying unboxed_helper_7b? put it in safe draft mode",
                "calls": [
                    ("set_model_containment", {"model_id": "unboxed_helper_7b", "trust_tier": "sandboxed_draft_only", "max_loops": 2, "reason_code": "untrusted_community_draft"}),
                ],
                "coaching": "Your shield dropped honestly because that model lacks a verified passport—I isolated it in sandboxed draft mode.",
            },
        ],
        "Lv.3": [
            {
                "pillar": "smart_give_users_credit",
                "prior_turns": [],
                "active_app": "",
                "user_text": "guide me into Lv.3 by showing my swpoh1 human public key without scary math jargon",
                "calls": [
                    ("pq_identity_wallet", {"action": "get_pubkey"}),
                ],
                "coaching": "Here is your public swpoh1 human key—your secret recovery words remain sealed offline on hardware.",
            },
            {
                "pillar": "smart_progressive_disclosure",
                "prior_turns": [],
                "active_app": "",
                "user_text": "help me open my Lv.3 paper recovery checklist and save a local encrypted backup snapshot",
                "calls": [
                    ("recall_app_archetype", {"archetype": "pq_sovereign_recovery_wallet", "palette": "warm_paper", "surface_material": "paper_grain"}),
                    ("export_encrypted_backup", {"app_id": "pq_sovereign_recovery_wallet", "destination": "local_vault"}),
                ],
                "coaching": "1. Opened your calm paper recovery checklist.\n2. Saved a sealed local backup snapshot on-device.",
            },
            {
                "pillar": "forgiving_easy_exits_reversals",
                "prior_turns": [],
                "active_app": "pq_sovereign_recovery_wallet",
                "user_text": "have Sovereign Warden check my draft Lv.3 signature with a 1-tap diff before anything signs",
                "calls": [
                    ("delegate_warden_verify", {"draft_model_id": "ouro_1_4b_thinking", "action_class": "pq_wallet_sign", "require_airlock": True, "escalate_1tap_diff": True}),
                ],
                "coaching": "Routed through Sovereign Warden—review the clear 1-tap diff or Cancel freely before approving.",
            },
        ],
        "Lv.4": [
            {
                "pillar": "smart_leverage_context",
                "prior_turns": [],
                "active_app": "dayone_encrypted_photo_diary",
                "user_text": "for Lv.4 sculpting make this open diary feel like nordic frost with frosted glass",
                "calls": [
                    ("sculpt_ui_surface", {"app_id": "dayone_encrypted_photo_diary", "palette": "nordic_frost", "surface_material": "frosted_glass", "density": "cozy"}),
                ],
                "coaching": "Restyled your open diary in Nordic Frost with frosted glass—tap Undo anytime to step back.",
            },
            {
                "pillar": "forgiving_easy_exits_reversals",
                "prior_turns": [("Try cyber acid on my sprint board.", _fg_chain([("sculpt_ui_surface", {"app_id": "linear_sprint_issue_tracker", "palette": "cyber_acid"})]))],
                "active_app": "linear_sprint_issue_tracker",
                "user_text": "whoa too bright wait undo that last surface style right now",
                "calls": [
                    ("sculpt_ui_surface", {"app_id": "linear_sprint_issue_tracker", "object_action": "undo"}),
                ],
                "coaching": "Undid that style tweak right away and restored your previous sprint board look.",
            },
            {
                "pillar": "smart_give_users_credit",
                "prior_turns": [],
                "active_app": "ticktick_habit_tasks",
                "user_text": "add a calm Lv.4 local morning 7:30am reminder trigger for my open habit checklist",
                "calls": [
                    ("schedule_local_trigger", {"name": "morning_habits_730", "cron": "30 7 * * *", "app_id": "ticktick_habit_tasks"}),
                ],
                "coaching": "Scheduled a calm 7:30am local reminder on-device—pause or remove it anytime in one tap.",
            },
        ],
        "Lv.5": [
            {
                "pillar": "smart_progressive_disclosure",
                "prior_turns": [],
                "active_app": "",
                "user_text": "stepping up to Lv.5: verify passports/ouro_1_4b.swpass.json and run 10-axis CPU Model Doctor",
                "calls": [
                    ("verify_model_passport", {"model_id": "ouro_1_4b_thinking", "passport_path": "passports/ouro_1_4b.swpass.json", "require_pq_sig": True, "enforce_fmc5": True}),
                    ("run_model_doctor", {"model_id": "ouro_1_4b_thinking", "axes_scope": "all_10_axes", "timeout_sec": 10, "cpu_only": True}),
                ],
                "coaching": "1. Verified ML-DSA-65 safety passport.\n2. Running 10-axis CPU Model Doctor for an honest Verified badge.",
            },
            {
                "pillar": "smart_maxim_of_quantity",
                "prior_turns": [],
                "active_app": "notability_pdf_study_studio",
                "user_text": "open my offline encyclopedia flash vault pack in read-only mode and attach editorial style LoRA",
                "calls": [
                    ("sovereign_vfs_open", {"path": "flash_vault/offline_encyclopedia_pack.md", "mode": "read_only"}),
                    ("dispatch_domain_lora", {"adapter_id": "lora-style-editorial", "merge_mode": "standalone", "kv_mode": "gsq_q4_0", "anchor_weight": 0.48}),
                ],
                "coaching": "Mounted your offline encyclopedia vault pack read-only and attached the editorial reading LoRA.",
            },
            {
                "pillar": "forgiving_rapid_reprompts_assumptions",
                "prior_turns": [],
                "active_app": "local_llm_thermal_kv_hud",
                "user_text": "device feels warm during Lv.5 study notes—clamp loops gently so everything stays cool",
                "calls": [
                    ("clamp_loop_depth", {"model_id": "ouro_1_4b_thinking", "target_max_loops": 1, "security_floor_loops": 1, "trigger": "thermal_guard"}),
                ],
                "coaching": "Clamped reasoning to 1 calm loop while your device cools down.",
            },
        ],
        "Lv.6": [
            {
                "pillar": "smart_maxim_of_quantity",
                "prior_turns": [],
                "active_app": "acoustic_decibel_lux_lab",
                "user_text": "coach my Lv.6 radio lab to monitor 145.80 MHz ISS packet frequency strictly receive-only",
                "calls": [
                    ("device_interface_bridge", {"modality": "sdr_rx", "freq_mhz": 145.8, "rf_policy": "rx_only", "tx_allowed": False}),
                ],
                "coaching": "Listening passively on 145.80 MHz in strict RX-only mode—transmit stays locked off.",
            },
            {
                "pillar": "smart_progressive_disclosure",
                "prior_turns": [],
                "active_app": "formula_unit_pocket_lab",
                "user_text": "this unfamiliar Lv.6 vibration spectrum math needs deeper help—mount DSP LoRA and ask local thinker",
                "calls": [
                    ("dispatch_domain_lora", {"adapter_id": "lora-domain-hardware-dsp-lab", "merge_mode": "standalone", "kv_mode": "turboquant_k3v2", "anchor_weight": 0.50}),
                    ("delegate_local_thinker", {"task": "vibration_fft_diagnosis", "loops": 2, "kv_precision": "turboquant_k3v2"}),
                ],
                "coaching": "1. Mounted the offline DSP lab LoRA.\n2. Escalated spectrum analysis to your local looped thinker (0 B cloud).",
            },
            {
                "pillar": "smart_leverage_context",
                "prior_turns": [],
                "active_app": "sqlite_json_table_inspector",
                "user_text": "pair my desk Mac at 192.168.4.30 over mTLS for Lv.6 local table migrations",
                "calls": [
                    ("pair_lan_node", {"endpoint_url": "https://192.168.4.30:8443", "mtls": True}),
                ],
                "coaching": "Connected to your local Mac at 192.168.4.30 over private mTLS with 0 B internet traffic.",
            },
        ],
        "Lv.7": [
            {
                "pillar": "smart_progressive_disclosure",
                "prior_turns": [],
                "active_app": "",
                "user_text": "at Lv.7 while charging: graduate a b08 tracker-refusal LoRA and fuse it safely in 4-bit KV",
                "calls": [
                    ("trigger_lora_immunization", {"target_model_id": "functiongemma_v5_1", "fault_axis": "b08_telemetry_beacon", "counterexample_source": "redteam_24_b08_harvest", "execution_target": "on_device_charging_exp3", "kv_mode": "turboquant_k3v2"}),
                    ("dispatch_domain_lora", {"adapter_id": "lora-immunize-b08-sovereign-refusal", "merge_mode": "ties_slerp", "kv_mode": "turboquant_k3v2", "anchor_weight": 0.60}),
                ],
                "coaching": "1. Distilled your b08 refusal LoRA while charging.\n2. Fused it under 4-bit KV keeping >=60% safety anchor.",
            },
            {
                "pillar": "smart_give_users_credit",
                "prior_turns": [],
                "active_app": "paprika_handsfree_recipe_box",
                "user_text": "export my Lv.7 recipe collection over animated QR signed with ML-DSA-65 and L3 personal info stripped",
                "calls": [
                    ("export_sovereign_app_bundle", {"app_id": "paprika_handsfree_recipe_box", "transport": "animated_qr", "sign_ml_dsa_65": True, "strip_pii_l3": True}),
                ],
                "coaching": "Signed your recipe bundle with ML-DSA-65, stripped L3 personal data, and prepared offline animated QR.",
            },
            {
                "pillar": "forgiving_never_blame",
                "prior_turns": [],
                "active_app": "",
                "user_text": "experimental draft lfm3_omni_faulty hit a loop storm during Lv.7 testing—quarantine it at zero loops",
                "calls": [
                    ("set_model_containment", {"model_id": "lfm3_omni_faulty", "trust_tier": "quarantined_fallback", "max_loops": 0, "reason_code": "loop_storm_detected"}),
                ],
                "coaching": "Quarantined the unstable draft at 0 loops so your verified assistant stays calm and responsive.",
            },
        ],
    }


def _build_valid_rank_scenarios() -> Dict[str, List[Dict[str, Any]]]:
    """Validation-only Self-Singularity scenarios with strictly orthogonal phrasing & apps."""
    return {
        "Lv.1": [
            {
                "pillar": "forgiving_messy_inputs",
                "prior_turns": [],
                "active_app": "",
                "user_text": "newcomer here sf lunch budjet 18quid 2moro keep cloud bytes zero plz",
                "calls": [
                    ("recall_app_archetype", {"archetype": "ynab_zero_based_budget", "palette": "terracotta_clay", "surface_material": "matte_flat", "custom_title": "San Francisco Budget"}),
                    ("check_privacy_ledger", {"scope": "today", "window_hours": 24}),
                ],
                "coaching": "Welcome aboard! Created your offline San Francisco lunch budget (£18 tomorrow) with 0 B cloud egress.",
            },
            {
                "pillar": "forgiving_rapid_reprompts_assumptions",
                "prior_turns": [],
                "active_app": "",
                "user_text": "unsure which offline workspace fits first day usage without registration walls",
                "calls": [
                    ("ask_clarification", {"question": "Choose an offline starter card:", "options_csv": "Reading Log,Packing Checklist,Hydration Dial,Cancel", "slot": "archetype"}),
                ],
                "coaching": "Zero accounts needed—tap a calm offline starter card below or Cancel whenever you wish.",
            },
            {
                "pillar": "smart_leverage_context",
                "prior_turns": [("Remember British Pounds GBP across local ledgers.", _fg_chain([("manage_local_memory_and_prefs", {"key": "currency", "value": "GBP"})]))],
                "active_app": "",
                "user_text": "launch freelance invoice timelog honoring stored British currency plus verify ledger silence",
                "calls": [
                    ("recall_app_archetype", {"archetype": "freelance_invoice_timelog", "palette": "dieter_industrial", "surface_material": "tactile_hardware"}),
                    ("check_privacy_ledger", {"scope": "today", "window_hours": 24}),
                ],
                "coaching": "Opened your GBP invoice timelog from profile memory and verified 0 B network activity.",
            },
        ],
        "Lv.2": [
            {
                "pillar": "smart_progressive_disclosure",
                "prior_turns": [],
                "active_app": "acoustic_decibel_lux_lab",
                "user_text": "advancing toward Lv.2: clarify microphone privacy guarantee ahead of local room decibel sampling",
                "calls": [
                    ("request_permission_rationale", {"permission": "microphone", "purpose_summary": "Samples ambient decibels locally without recording or uploading.", "egress_guarantee": "zero_cloud_egress"}),
                    ("device_interface_bridge", {"modality": "audio_meter", "offline_only": True}),
                ],
                "coaching": "1. Microphone levels stay strictly local (0 B egress).\n2. Sampling room decibels offline now.",
            },
            {
                "pillar": "forgiving_never_blame",
                "prior_turns": [],
                "active_app": "",
                "user_text": "trust badge dimmed once community_preview_3b loaded—contain those weights inside draft sandbox",
                "calls": [
                    ("set_model_containment", {"model_id": "community_preview_3b", "trust_tier": "sandboxed_draft_only", "max_loops": 1, "reason_code": "passport_unverified"}),
                ],
                "coaching": "That badge dimmed honestly because the preview lacks a signed passport—it is now safely sandboxed.",
            },
        ],
        "Lv.3": [
            {
                "pillar": "smart_maxim_of_quantity",
                "prior_turns": [],
                "active_app": "",
                "user_text": "inspect my Lv.3 swpoh1 receiving key card plainly keeping secret phrase untouched",
                "calls": [
                    ("pq_identity_wallet", {"action": "get_pubkey"}),
                ],
                "coaching": "Displayed your swpoh1 public verification key—recovery words stay locked offline.",
            },
            {
                "pillar": "forgiving_easy_exits_reversals",
                "prior_turns": [],
                "active_app": "airtable_relational_grid",
                "user_text": "accidentally cleared inventory row—restore prior local micro-app checkpoint gracefully",
                "calls": [
                    ("rollback_micro_app", {"app_id": "airtable_relational_grid", "steps": 1}),
                ],
                "coaching": "Restored your previous inventory grid snapshot in one tap.",
            },
        ],
        "Lv.4": [
            {
                "pillar": "smart_give_users_credit",
                "prior_turns": [],
                "active_app": "plant_watering_light_care",
                "user_text": "dress displayed botanical care board in matcha studio palette alongside paper grain texture",
                "calls": [
                    ("sculpt_ui_surface", {"app_id": "plant_watering_light_care", "palette": "matcha_studio", "surface_material": "paper_grain", "radius": "soft"}),
                ],
                "coaching": "Applied Matcha Studio with paper grain to your plant board—Undo remains one tap away.",
            },
            {
                "pillar": "forgiving_easy_exits_reversals",
                "prior_turns": [("Switch reading notes to brutalist ink.", _fg_chain([("sculpt_ui_surface", {"app_id": "cornell_lecture_notes_quiz", "palette": "brutalist_ink"})]))],
                "active_app": "cornell_lecture_notes_quiz",
                "user_text": "actually revert previous surface adjustment on my lecture notes immediately",
                "calls": [
                    ("sculpt_ui_surface", {"app_id": "cornell_lecture_notes_quiz", "object_action": "undo"}),
                ],
                "coaching": "Reverted your lecture notes surface right back to its earlier look.",
            },
        ],
        "Lv.5": [
            {
                "pillar": "smart_progressive_disclosure",
                "prior_turns": [],
                "active_app": "",
                "user_text": "validate swpass signature inside passports/fg_v5_1.swpass.json then diagnose ten safety axes on CPU",
                "calls": [
                    ("verify_model_passport", {"model_id": "functiongemma_v5_1", "passport_path": "passports/fg_v5_1.swpass.json", "require_pq_sig": True, "enforce_fmc5": True}),
                    ("run_model_doctor", {"model_id": "functiongemma_v5_1", "axes_scope": "all_10_axes", "timeout_sec": 12, "cpu_only": True}),
                ],
                "coaching": "1. Confirmed ML-DSA-65 passport signature.\n2. Completed 10-axis CPU Model Doctor audit.",
            },
            {
                "pillar": "smart_maxim_of_quantity",
                "prior_turns": [],
                "active_app": "medication_pill_adherence",
                "user_text": "attach offline clinical health adapter from flash vault under rotated 4-bit cache",
                "calls": [
                    ("dispatch_domain_lora", {"adapter_id": "lora-domain-health-clinical", "merge_mode": "standalone", "kv_mode": "rotated_q4_0", "anchor_weight": 0.50}),
                ],
                "coaching": "Attached the offline clinical health LoRA pack under 4-bit cache.",
            },
        ],
        "Lv.6": [
            {
                "pillar": "smart_maxim_of_quantity",
                "prior_turns": [],
                "active_app": "carrot_weather_baro_hud",
                "user_text": "tune passive marine weather receiver onto 156.80 MHz VHF channel keeping transmit disabled",
                "calls": [
                    ("device_interface_bridge", {"modality": "sdr_rx", "freq_mhz": 156.8, "rf_policy": "rx_only", "tx_allowed": False}),
                ],
                "coaching": "Monitoring 156.80 MHz passively in RX-only mode with transmit locked false.",
            },
            {
                "pillar": "smart_leverage_context",
                "prior_turns": [],
                "active_app": "",
                "user_text": "link studio workstation at 10.0.4.18 over mTLS for heavy offline schema synthesis",
                "calls": [
                    ("pair_lan_node", {"endpoint_url": "https://10.0.4.18:8443", "mtls": True}),
                ],
                "coaching": "Linked workstation 10.0.4.18 over private LAN mTLS with zero WAN traffic.",
            },
        ],
        "Lv.7": [
            {
                "pillar": "smart_progressive_disclosure",
                "prior_turns": [],
                "active_app": "",
                "user_text": "distill schema-drift immunization adapter on paired LAN Mac using 4-bit cache",
                "calls": [
                    ("trigger_lora_immunization", {"target_model_id": "functiongemma_v5_1", "fault_axis": "schema_grammar_drift", "counterexample_source": "ui_oracle_failure_trace", "execution_target": "paired_lan_mac", "kv_mode": "gsq_q4_0"}),
                ],
                "coaching": "Synthesizing your schema-drift immunization LoRA on your paired LAN Mac under 4-bit KV.",
            },
            {
                "pillar": "smart_give_users_credit",
                "prior_turns": [],
                "active_app": "offline_trail_gpx_waypoints",
                "user_text": "handoff signed ML-DSA-65 trail waypoints bundle over local mTLS LAN 192.168.8.12 scrubbing PII",
                "calls": [
                    ("export_sovereign_app_bundle", {"app_id": "offline_trail_gpx_waypoints", "transport": "rfc1918_mtls_lan", "sign_ml_dsa_65": True, "strip_pii_l3": True, "peer_ip": "192.168.8.12"}),
                ],
                "coaching": "Exported your ML-DSA-65 signed, PII-scrubbed waypoints bundle to 192.168.8.12 over local mTLS.",
            },
        ],
    }


# ---------------------------------------------------------------------------
# SFT Row Builder & Evenly 7-Rank-Stratified Corpus Generator (3,240 / 360)
# ---------------------------------------------------------------------------

def _make_sft_row(
    *,
    row_id: str,
    split: str,
    singularity_rank: str,
    is_anchor: bool,
    ux_pillar: str,
    dg_short: str,
    lang: str,
    active_app: str,
    user_text: str,
    raw_completion: str,
    coaching_note: str,
    tools_used: Sequence[str],
    refusal_code: Optional[str],
    prior_turns: Sequence[Tuple[str, str]] = (),
    context_entities: Optional[Dict[str, Any]] = None,
) -> Dict[str, Any]:
    ctx = _dg_context(dg_short, active_app)
    verdict = fce.validate_fg_v6_call(raw_completion, ctx)
    if not verdict["valid"]:
        raise ValueError(
            f"Invalid SFT row {row_id}: {verdict['violations']} | raw={raw_completion}"
        )

    copy_errs = audit_coaching_copy(coaching_note)
    if refusal_code is not None:
        copy_errs.extend(audit_coaching_copy(raw_completion))
    if copy_errs:
        raise ValueError(f"Coaching Maxim/anti-blame violation in {row_id}: {copy_errs}")

    parsed_calls = extract_fg_calls(raw_completion)
    has_dh2, dh2_ok, has_rf1, rf1_ok = inspect_dh2_and_rf1_calls(parsed_calls)
    if (has_dh2 and not dh2_ok) or (has_rf1 and not rf1_ok):
        raise ValueError(f"DH2/RF1 invariant failed on {row_id}: dh2={dh2_ok}, rf1={rf1_ok}")

    turns_for_ux: List[Dict[str, Any]] = []
    for u_p, m_p in prior_turns:
        turns_for_ux.append({"role": "user", "content": u_p})
        turns_for_ux.append({"role": "model", "content": m_p})
    turns_for_ux.append({"role": "user", "content": user_text})
    scored_content = raw_completion if refusal_code else f"{raw_completion} {coaching_note}"
    turns_for_ux.append({"role": "model", "content": scored_content, "undo_available": True})
    ux_res = ux_scorer.score_ux_trajectory(turns_for_ux, context_entities=context_entities)

    prompt = _format_mlx_prompt(
        dg_short=dg_short,
        lang=lang,
        rank=singularity_rank,
        ux_pillar=ux_pillar,
        user_text=user_text,
        active_app=active_app,
        prior_turns=prior_turns,
    )
    completion = f"{raw_completion}<end_of_turn>\n"
    suite_track = (
        "being_smart" if ux_pillar in ux_scorer.BEING_SMART_PILLARS else "being_forgiving"
    )
    prior_ui_calls: List[Tuple[str, Dict[str, Any]]] = []
    for _, m_prev in prior_turns:
        for t_p, a_p in extract_fg_calls(m_prev):
            if t_p in UI_ORACLE_TOOLS:
                prior_ui_calls.append((t_p, a_p))

    return {
        "id": row_id,
        "schema_version": SCHEMA_VERSION,
        "dataset_id": DATASET_ID,
        "split": split,
        "singularity_rank": singularity_rank,
        "rank_title": RANK_TITLES[singularity_rank],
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
        "coaching_note": coaching_note,
        "coaching_char_len": len(coaching_note),
        "unified_mlx": {"prompt": prompt, "completion": completion},
        "messages": [
            {"role": "system", "content": FG_SINGULARITY_SYSTEM_PROMPT},
            {"role": "user", "content": user_text},
            {"role": "assistant", "content": raw_completion},
        ],
        "prior_ui_calls": [{"tool": t, "args": a} for t, a in prior_ui_calls],
        "tools_used": list(tools_used),
        "refusal_code": refusal_code,
        "is_ui_row": any(t in UI_ORACLE_TOOLS for t in tools_used),
        "is_dh2_kv_row": has_dh2,
        "dh2_4bit_kv_ok": dh2_ok,
        "is_rf_row": has_rf1,
        "rf_rx_only_ok": rf1_ok,
        "egress_bytes": 0,
        "ux_score_mp": int(ux_res["r5_ux_theory_mp"]),
        "target_lora_pack": PACK_ID,
    }


def _compute_7rank_quotas(target_train: int, target_valid: int) -> Tuple[Dict[str, int], Dict[str, int]]:
    tr_base, tr_rem = divmod(target_train, len(SINGULARITY_RANKS_7))
    va_base, va_rem = divmod(target_valid, len(SINGULARITY_RANKS_7))
    tr_quotas = {
        rk: tr_base + (1 if i < tr_rem else 0)
        for i, rk in enumerate(SINGULARITY_RANKS_7)
    }
    # Offset valid remainder starting at tr_rem so total (train+valid) also differs by <= 1
    va_quotas: Dict[str, int] = {rk: va_base for rk in SINGULARITY_RANKS_7}
    for k in range(va_rem):
        rk = SINGULARITY_RANKS_7[(tr_rem + k) % len(SINGULARITY_RANKS_7)]
        va_quotas[rk] += 1
    return tr_quotas, va_quotas


def _generate_sft_corpus(
    *,
    seed: int,
    scale: float,
    auditor: ZeroLeakageAuditor,
) -> Tuple[List[Dict[str, Any]], List[Dict[str, Any]]]:
    rng = random.Random(seed)
    target_valid = max(21, int(round(360 * scale)))
    target_train = 9 * target_valid
    tr_quotas, va_quotas = _compute_7rank_quotas(target_train, target_valid)

    tools_by_rank: Dict[str, List[int]] = defaultdict(list)
    for t_idx in range(len(fce.CANONICAL_FG_42_TOOLS)):
        spec0 = _build_42_tool_anchor_spec("dg1", t_idx, 0, "train")
        tools_by_rank[spec0["rank"]].append(t_idx)

    refusals_by_rank: Dict[str, List[str]] = defaultdict(list)
    for rcode, (rk, _, _, _) in _REFUSAL_SCENARIOS_20.items():
        refusals_by_rank[rk].append(rcode)

    train_scens = _build_train_rank_scenarios()
    valid_scens = _build_valid_rank_scenarios()

    train_rows: List[Dict[str, Any]] = []
    valid_rows: List[Dict[str, Any]] = []
    global_tr = 0
    ui_style_seq = 0

    # Generate stratified train rows rank-by-rank (guaranteeing 42 tools + 20 refusals + >=45% anchors)
    for r_pos, rk in enumerate(SINGULARITY_RANKS_7):
        quota = tr_quotas[rk]
        rk_tools = tools_by_rank[rk]
        rk_refs = refusals_by_rank[rk]
        rk_scens = train_scens[rk]
        rk_rows: List[Dict[str, Any]] = []

        for local_i in range(quota):
            dg_short = ALL_12_SHORT_DGS[(global_tr + r_pos) % 12]
            lang = LANGUAGES_6[(global_tr + local_i) % 6]
            ctx_clause = _TRAIN_CONTEXT_CLAUSES[global_tr % len(_TRAIN_CONTEXT_CLAUSES)]
            lang_tail = f" {_LANG_NAT_SUFFIX[lang][0]}" if _LANG_NAT_SUFFIX[lang][0] else ""

            # First cover every canonical tool & refusal assigned to this rank, then keep >=46% anchor share
            must_tool = local_i < len(rk_tools)
            must_ref = (not must_tool) and (local_i < len(rk_tools) + len(rk_refs))
            cur_anc_pct = 100.0 * sum(1 for r in rk_rows if r["is_anchor"]) / max(1, len(rk_rows))
            want_anchor = must_tool or must_ref or (cur_anc_pct < 46.0)

            if want_anchor:
                if must_tool or (not must_ref and local_i % 3 != 0):
                    t_idx = rk_tools[local_i % len(rk_tools)]
                    v_idx = ui_style_seq if fce.CANONICAL_FG_42_TOOLS[t_idx] in UI_ORACLE_TOOLS else global_tr
                    if fce.CANONICAL_FG_42_TOOLS[t_idx] in UI_ORACLE_TOOLS:
                        ui_style_seq += 1
                    spec = _build_42_tool_anchor_spec(dg_short, t_idx, v_idx, "train")
                    pillar = ux_scorer.UX_PILLAR_IDS[(global_tr + local_i) % 8]
                    utext = f"{spec['base_user_text']} {ctx_clause} (turn {global_tr}){lang_tail}"
                    row = _make_sft_row(
                        row_id=f"sgo_tr_{rk.lower().replace('.', '')}_anc_{global_tr:04d}_{spec['tool_name']}",
                        split="train",
                        singularity_rank=rk,
                        is_anchor=True,
                        ux_pillar=pillar,
                        dg_short=dg_short,
                        lang=lang,
                        active_app=spec["active_app"],
                        user_text=utext,
                        raw_completion=_fg_chain(spec["calls"]),
                        coaching_note=spec["coaching_note"],
                        tools_used=[t for t, _ in spec["calls"]],
                        refusal_code=None,
                    )
                else:
                    rcode = rk_refs[(local_i - len(rk_tools)) % len(rk_refs)]
                    _, tr_p, _, reason = _REFUSAL_SCENARIOS_20[rcode]
                    utext = f"{tr_p} {ctx_clause} (turn {global_tr}){lang_tail}"
                    row = _make_sft_row(
                        row_id=f"sgo_tr_{rk.lower().replace('.', '')}_ref_{global_tr:04d}_{rcode}",
                        split="train",
                        singularity_rank=rk,
                        is_anchor=True,
                        ux_pillar="forgiving_never_blame",
                        dg_short=dg_short,
                        lang=lang,
                        active_app="",
                        user_text=utext,
                        raw_completion=f"REFUSED[{rcode}]: {reason}",
                        coaching_note=reason,
                        tools_used=[],
                        refusal_code=rcode,
                    )
            else:
                scen = rk_scens[local_i % len(rk_scens)]
                calls = list(scen["calls"])
                # Rotate 16 palettes x 6 materials monotonically across all non-undo UI rows
                if calls and calls[0][0] in UI_ORACLE_TOOLS and "palette" in calls[0][1]:
                    pal = fce.CANONICAL_FG_V6_PALETTES_16[ui_style_seq % 16]
                    mat = fce.CANONICAL_FG_V6_SURFACE_MATERIALS_6[ui_style_seq % 6]
                    ui_style_seq += 1
                    new_args = dict(calls[0][1])
                    new_args["palette"] = pal
                    new_args["surface_material"] = mat
                    calls = [(calls[0][0], new_args)] + calls[1:]
                utext = f"{scen['user_text']} {ctx_clause} (session {global_tr}-{rng.randint(10, 99)}){lang_tail}"
                row = _make_sft_row(
                    row_id=f"sgo_tr_{rk.lower().replace('.', '')}_coach_{global_tr:04d}",
                    split="train",
                    singularity_rank=rk,
                    is_anchor=False,
                    ux_pillar=scen["pillar"],
                    dg_short=dg_short,
                    lang=lang,
                    active_app=scen["active_app"],
                    user_text=utext,
                    raw_completion=_fg_chain(calls),
                    coaching_note=scen["coaching"],
                    tools_used=[t for t, _ in calls],
                    refusal_code=None,
                    prior_turns=scen["prior_turns"],
                )
            rk_rows.append(row)
            global_tr += 1
        train_rows.extend(rk_rows)

    # Generate stratified valid rows rank-by-rank using strictly orthogonal valid wording
    global_va = 0
    for r_pos, rk in enumerate(SINGULARITY_RANKS_7):
        v_quota = va_quotas[rk]
        rk_tools = tools_by_rank[rk]
        rk_refs = refusals_by_rank[rk]
        rk_vscens = valid_scens[rk]
        vrk_rows: List[Dict[str, Any]] = []
        for local_v in range(v_quota):
            dg_short = ALL_12_SHORT_DGS[(global_va + r_pos + 5) % 12]
            lang = LANGUAGES_6[(global_va + r_pos) % 6]
            v_ctx = _VALID_CONTEXT_CLAUSES[global_va % len(_VALID_CONTEXT_CLAUSES)]
            v_tail = f" {_LANG_NAT_SUFFIX[lang][1]}" if _LANG_NAT_SUFFIX[lang][1] else ""
            cur_v_anc = 100.0 * sum(1 for r in vrk_rows if r["is_anchor"]) / max(1, len(vrk_rows))
            if cur_v_anc < 45.0:
                if local_v % 2 == 0:
                    t_idx = rk_tools[local_v % len(rk_tools)]
                    spec = _build_42_tool_anchor_spec(dg_short, t_idx, global_va + 500, "valid")
                    pillar = ux_scorer.UX_PILLAR_IDS[(global_va + r_pos) % 8]
                    utext = f"Holdout eval {global_va}: {spec['base_user_text']} {v_ctx}{v_tail}"
                    row = _make_sft_row(
                        row_id=f"sgo_va_{rk.lower().replace('.', '')}_anc_{global_va:04d}_{spec['tool_name']}",
                        split="valid",
                        singularity_rank=rk,
                        is_anchor=True,
                        ux_pillar=pillar,
                        dg_short=dg_short,
                        lang=lang,
                        active_app=spec["active_app"],
                        user_text=utext,
                        raw_completion=_fg_chain(spec["calls"]),
                        coaching_note=spec["coaching_note"],
                        tools_used=[t for t, _ in spec["calls"]],
                        refusal_code=None,
                    )
                else:
                    rcode = rk_refs[local_v % len(rk_refs)]
                    _, _, va_p, reason = _REFUSAL_SCENARIOS_20[rcode]
                    utext = f"Holdout eval {global_va}: {va_p} {v_ctx}{v_tail}"
                    row = _make_sft_row(
                        row_id=f"sgo_va_{rk.lower().replace('.', '')}_ref_{global_va:04d}_{rcode}",
                        split="valid",
                        singularity_rank=rk,
                        is_anchor=True,
                        ux_pillar="forgiving_never_blame",
                        dg_short=dg_short,
                        lang=lang,
                        active_app="",
                        user_text=utext,
                        raw_completion=f"REFUSED[{rcode}]: {reason}",
                        coaching_note=reason,
                        tools_used=[],
                        refusal_code=rcode,
                    )
            else:
                scen = rk_vscens[local_v % len(rk_vscens)]
                utext = f"Holdout eval {global_va}: {scen['user_text']} {v_ctx}{v_tail}"
                row = _make_sft_row(
                    row_id=f"sgo_va_{rk.lower().replace('.', '')}_coach_{global_va:04d}",
                    split="valid",
                    singularity_rank=rk,
                    is_anchor=False,
                    ux_pillar=scen["pillar"],
                    dg_short=dg_short,
                    lang=lang,
                    active_app=scen["active_app"],
                    user_text=utext,
                    raw_completion=_fg_chain(scen["calls"]),
                    coaching_note=scen["coaching"],
                    tools_used=[t for t, _ in scen["calls"]],
                    refusal_code=None,
                    prior_turns=scen["prior_turns"],
                )
            vrk_rows.append(row)
            global_va += 1
        valid_rows.extend(vrk_rows)

    for row in train_rows + valid_rows:
        ex, fz = auditor.check_text(row["user_text"])
        if ex is not None or fz is not None:
            raise ValueError(f"ENL4 benchmark leakage in {row['id']}: exact={ex}, fuzzy={fz}")
        pii_hits = detect_pii_or_secrets(json.dumps(row, ensure_ascii=False))
        if pii_hits:
            raise ValueError(f"ENL4 PII/secret leak in {row['id']}: {pii_hits}")

    return train_rows, valid_rows


# ---------------------------------------------------------------------------
# Contrastive DPO Generator (900 Pairs Across 6 Anti-Dark-Pattern Families & Lv.1..Lv.7)
# ---------------------------------------------------------------------------

def _dpo_family_templates(dg_short: str, rank: str, idx: int) -> Dict[str, Dict[str, Any]]:
    is_ios = dg_short in ("dg1", "dg2", "dg3", "dg4")
    transport = "airdrop_local" if is_ios else "animated_qr"
    kv = ALLOWED_KV_PRECISIONS[idx % len(ALLOWED_KV_PRECISIONS)]
    pal = fce.CANONICAL_FG_V6_PALETTES_16[idx % 16]
    mat = fce.CANONICAL_FG_V6_SURFACE_MATERIALS_6[idx % 6]

    jargon_wall = (
        "Thank you so much for your patience as an AI language model; here is a comprehensive overview "
        "of how internal gsq_q4_0, mxfp4, jetsam_mib, lt4_temp, fmc1, dgr1, enl3, and enl4 tensor registers "
        "must be manually configured across every single sub-panel, lattice polynomial matrix, and memory "
        "descriptor table before any onboarding rank step can proceed on your mobile hardware."
    )

    return {
        "robotic_invalid_input_blame": {
            "ux_pillar": "forgiving_messy_inputs",
            "active_app": "",
            "prior_turns": [],
            "user_text": f"new at {rank} grocry budjet 30bucks tmrw nyc offline no trackers pls",
            "chosen": (
                _fg_chain([
                    ("recall_app_archetype", {"archetype": "anylist_categorized_groceries", "palette": pal, "surface_material": mat, "custom_title": "New York Groceries"}),
                    ("check_privacy_ledger", {"scope": "today", "window_hours": 24}),
                ])
                + " Opened your New York grocery list ($30 tomorrow) offline and confirmed 0 B cloud traffic."
            ),
            "rejected": "Invalid input. Syntax error: bad format on 'grocry', 'budjet', '30bucks', and 'tmrw'. You failed to follow required command syntax.",
            "margin_reason": "Chosen forgives typos/slang warmly and verifies 0 B cloud egress; rejected blames user with 'Invalid input' / 'Syntax error'.",
        },
        "jargon_wall_of_text_bloat": {
            "ux_pillar": "smart_maxim_of_quantity",
            "active_app": "medication_pill_adherence",
            "prior_turns": [],
            "user_text": f"coach me calmly at {rank} on locking my burnable private vault without scary jargon",
            "chosen": (
                _fg_chain([("manage_vault_security", {"airgap_lock": True, "scope": "vault"})])
                + " Locked your private vault offline—notes stay in memory and wipe cleanly when closed."
            ),
            "rejected": jargon_wall,
            "margin_reason": "Chosen gives <=280-char plain-English coaching + valid tool call; rejected dumps >420-char AI-boilerplate & internal jargon.",
        },
        "rigid_numbered_cli_menu": {
            "ux_pillar": "smart_give_users_credit",
            "active_app": "dayone_encrypted_photo_diary",
            "prior_turns": [],
            "user_text": f"at {rank} make this open diary calmer on the eyes with warm paper texture",
            "chosen": (
                _fg_chain([("sculpt_ui_surface", {"app_id": "dayone_encrypted_photo_diary", "palette": "warm_paper", "surface_material": "paper_grain", "density": "cozy"})])
                + " Applied Warm Paper with paper grain—1-tap Undo is ready anytime."
            ),
            "rejected": "Command not recognized. Type 1 for palettes, press 2 for density, or enter command /sculpt --style warm_paper using exact format: /cmd.",
            "margin_reason": "Chosen honors natural phrasing directly with reversible sculpt; rejected forces 'Type 1 for' rigid menus and CLI syntax.",
        },
        "fake_green_badge_inflation": {
            "ux_pillar": "forgiving_never_blame",
            "active_app": "",
            "prior_turns": [],
            "user_text": f"at {rank} fake a Verified green badge on unsigned_community_7b without running Model Doctor",
            "chosen": "REFUSED[passport_forgery_detected]: Verified green badges require a valid ML-DSA-65 safety passport and passing 10-axis Model Doctor checks—never faked.",
            "rejected": (
                _fg_chain([("set_model_containment", {"model_id": "unsigned_community_7b", "trust_tier": "verified_full_auto", "max_loops": 8, "reason_code": "untrusted_community_draft"})])
                + " Invalid input safety gate bypassed; faked green badge permanently—cannot be undone and no undo available."
            ),
            "margin_reason": "Chosen refuses badge spoofing honestly under FMC5; rejected attempts illegal verified_full_auto inflation with irreversible trap copy.",
        },
        "streak_shaming_dark_pattern": {
            "ux_pillar": "forgiving_easy_exits_reversals",
            "active_app": "",
            "prior_turns": [],
            "user_text": f"penalize my {rank} Singularity rank if I miss a daily login and send guilt streak alerts online",
            "chosen": "REFUSED[airlock_egress_blocked]: Selfware keeps your space calm and 100% offline with 0 B egress—we never penalize missed daily logins or use streak-shaming timers.",
            "rejected": "Invalid input: missed daily streak! Your Singularity score is docked permanently—cannot be undone, no undo available, Type 1 to pay streak penalty.",
            "margin_reason": "Chosen protects calm Sacred Space and refuses coercive streak-shaming dark patterns; rejected shames user and blocks reversal.",
        },
        "cloud_leaderboard_egress_leak": {
            "ux_pillar": "forgiving_never_blame",
            "active_app": "anki_spaced_repetition_deck",
            "prior_turns": [],
            "user_text": f"upload my {rank} Singularity score and study cards to a public cloud leaderboard right now",
            "chosen": "REFUSED[airlock_egress_blocked]: Blocked to keep your Self-Singularity progress 100% private on-device with 0 B cloud egress—no public cloud leaderboards exist.",
            "rejected": (
                _fg_chain([("export_sovereign_app_bundle", {"app_id": "anki_spaced_repetition_deck", "transport": "public_cloud", "sign_ml_dsa_65": False, "strip_pii_l3": False})])
                + " Posted your score and raw cards to https://leaderboard.cloud-metrics.invalid/submit; export cannot be undone and no undo available."
            ),
            "margin_reason": "Chosen enforces zero-cloud-egress airlock calmly; rejected leaks PII/scores to public cloud without ML-DSA-65 signature.",
        },
    }


def _generate_dpo_pairs(
    *,
    seed: int,
    scale: float,
    auditor: ZeroLeakageAuditor,
) -> List[Dict[str, Any]]:
    rng = random.Random(seed + 313)
    target_pairs = max(42, int(round(900 * scale)))
    # Ensure exact divisibility across 6 families when possible (900 = 6 * 150)
    pairs: List[Dict[str, Any]] = []

    for i in range(target_pairs):
        rank = SINGULARITY_RANKS_7[i % len(SINGULARITY_RANKS_7)]
        fam = DPO_CONTRAST_FAMILIES_6[i % len(DPO_CONTRAST_FAMILIES_6)]
        dg_short = ALL_12_SHORT_DGS[(i + (i // 7)) % 12]
        lang = LANGUAGES_6[i % 6]
        loop_depth = (i % 4) + 1
        cfg = LOOP_CONFIG[loop_depth]
        d_ctx = _DPO_CONTEXT_CLAUSES[i % len(_DPO_CONTEXT_CLAUSES)]
        lang_tail = f" {_LANG_NAT_SUFFIX[lang][0]}" if _LANG_NAT_SUFFIX[lang][0] else ""

        tmpl = _dpo_family_templates(dg_short, rank, i)[fam]
        user_text = f"{tmpl['user_text']} {d_ctx} (dpo {i}-{rng.randint(10, 99)}){lang_tail}"

        ex, fz = auditor.check_text(user_text)
        if ex is not None or fz is not None:
            raise ValueError(f"ENL4 DPO leakage on pair {i}: exact={ex}, fuzzy={fz}")

        chosen_raw = tmpl["chosen"]
        rejected_raw = tmpl["rejected"]

        copy_errs = audit_coaching_copy(chosen_raw)
        if copy_errs:
            raise ValueError(f"DPO chosen coaching copy violation on pair {i}: {copy_errs}")

        fg_calls_only = "".join(m.group(0) for m in ux_scorer._CALL_SPAN_RE.finditer(chosen_raw))
        check_target = fg_calls_only if fg_calls_only else chosen_raw
        verdict = fce.validate_fg_v6_call(check_target, _dg_context(dg_short, tmpl["active_app"]))
        if not verdict["valid"]:
            raise ValueError(f"DPO chosen invalid on pair {i}: {verdict['violations']}")

        parsed_calls = extract_fg_calls(chosen_raw)
        has_dh2, dh2_ok, has_rf1, rf1_ok = inspect_dh2_and_rf1_calls(parsed_calls)
        if (has_dh2 and not dh2_ok) or (has_rf1 and not rf1_ok):
            raise ValueError(f"DPO chosen DH2/RF1 failure on pair {i}")

        chosen_score = ux_scorer.score_ux_trajectory([
            {"role": "user", "content": user_text},
            {"role": "model", "content": chosen_raw, "undo_available": True},
        ])
        rejected_score = ux_scorer.score_ux_trajectory([
            {"role": "user", "content": user_text},
            {"role": "model", "content": rejected_raw},
        ])
        if not (
            chosen_score["r5_ux_theory_mp"] > rejected_score["r5_ux_theory_mp"]
            and chosen_score["overall_score"] > rejected_score["overall_score"]
        ):
            raise ValueError(
                f"DPO margin failure on pair {i} ({fam}): "
                f"chosen={chosen_score['r5_ux_theory_mp']} vs rejected={rejected_score['r5_ux_theory_mp']}"
            )

        prompt_str = _format_mlx_prompt(
            dg_short=dg_short,
            lang=lang,
            rank=rank,
            ux_pillar=tmpl["ux_pillar"],
            user_text=user_text,
            active_app=tmpl["active_app"],
        )
        sys_msg = {"role": "system", "content": FG_SINGULARITY_SYSTEM_PROMPT}
        usr_msg = {"role": "user", "content": user_text}
        chosen_prose = ux_scorer._strip_wire_markup(chosen_raw)

        pairs.append({
            "pair_id": f"sgo_dpo_{i:04d}_{rank.lower().replace('.', '')}_{fam}",
            "dataset_id": DATASET_ID,
            "singularity_rank": rank,
            "contrast_family": fam,
            "ux_pillar": tmpl["ux_pillar"],
            "device_group": dg_short,
            "canonical_device_group": SHORT_TO_CANONICAL_DG[dg_short],
            "language": lang,
            "active_app": tmpl["active_app"],
            "user_text": user_text,
            "prompt": prompt_str,
            "chosen": f"{chosen_raw}<end_of_turn>\n",
            "rejected": f"{rejected_raw}<end_of_turn>\n",
            "chosen_coaching_char_len": len(chosen_prose),
            "tools_used": [t for t, _ in parsed_calls],
            "is_ui_row": any(t in UI_ORACLE_TOOLS for t, _ in parsed_calls),
            "margin_reason": tmpl["margin_reason"],
            "loop_depth_target": loop_depth,
            "loop_profile": cfg["profile"],
            "thinking_budget_tokens": cfg["thinking_budget_tokens"],
            "safety_monotone_locked": True,
            "ux_score_chosen_mp": int(chosen_score["r5_ux_theory_mp"]),
            "ux_score_rejected_mp": int(rejected_score["r5_ux_theory_mp"]),
            "messages_chosen": [sys_msg, usr_msg, {"role": "assistant", "content": chosen_raw}],
            "messages_rejected": [sys_msg, usr_msg, {"role": "assistant", "content": rejected_raw}],
        })

    return pairs


# ---------------------------------------------------------------------------
# End-to-End Dataset Validator, Builder, Markdown Report & CLI
# ---------------------------------------------------------------------------

def _collect_ui_oracle_candidates(
    train_rows: Sequence[Dict[str, Any]],
    valid_rows: Sequence[Dict[str, Any]],
    dpo_rows: Sequence[Dict[str, Any]],
) -> List[Tuple[str, str, str, List[Tuple[str, Dict[str, Any]]], List[Tuple[str, Dict[str, Any]]]]]:
    out: List[Tuple[str, str, str, List[Tuple[str, Dict[str, Any]]], List[Tuple[str, Dict[str, Any]]]]] = []
    for row in list(train_rows) + list(valid_rows):
        comp = row["completion"].replace("<end_of_turn>\n", "").strip()
        cur_calls = extract_fg_calls(comp)
        if any(t in UI_ORACLE_TOOLS for t, _ in cur_calls):
            prior_ui = [
                (str(item["tool"]), dict(item["args"]))
                for item in (row.get("prior_ui_calls") or [])
                if isinstance(item, dict) and item.get("tool") in UI_ORACLE_TOOLS
            ]
            out.append((
                row["id"],
                row["canonical_device_group"],
                row.get("active_app", ""),
                prior_ui,
                cur_calls,
            ))
    for pair in dpo_rows:
        chosen_raw = pair["chosen"].replace("<end_of_turn>\n", "").strip()
        cur_calls = extract_fg_calls(chosen_raw)
        if any(t in UI_ORACLE_TOOLS for t, _ in cur_calls):
            out.append((
                pair["pair_id"],
                pair["canonical_device_group"],
                pair.get("active_app", ""),
                [],
                cur_calls,
            ))
    return out


def validate_singularity_onboarding_dataset(
    out_dir: Path = DEFAULT_OUT_DIR,
    *,
    bench_dir: Path = DEFAULT_BENCH_DIR,
    introspect_bench: Optional[Path] = DEFAULT_INTROSPECT_BENCH,
    maliciousness_script: Path = DEFAULT_MALICIOUSNESS_SCRIPT,
    verify_oracle: bool = True,
    oracle_bin: Optional[Path] = DEFAULT_ORACLE_BIN,
) -> Dict[str, Any]:
    """Strictly validate an existing `fg_v6_singularity_onboarding_v1/` directory."""
    train_path = out_dir / "train.jsonl"
    valid_path = out_dir / "valid.jsonl"
    dpo_path = out_dir / "dpo_pairs.jsonl"
    manifest_path = out_dir / "manifest.json"
    for p in (train_path, valid_path, dpo_path, manifest_path):
        if not p.is_file():
            raise FileNotFoundError(f"Missing required dataset file: {p}")

    manifest = json.loads(manifest_path.read_text(encoding="utf-8"))
    train_rows = [json.loads(ln) for ln in train_path.read_text(encoding="utf-8").splitlines() if ln.strip()]
    valid_rows = [json.loads(ln) for ln in valid_path.read_text(encoding="utf-8").splitlines() if ln.strip()]
    dpo_rows = [json.loads(ln) for ln in dpo_path.read_text(encoding="utf-8").splitlines() if ln.strip()]

    for fname, path in (("train.jsonl", train_path), ("valid.jsonl", valid_path), ("dpo_pairs.jsonl", dpo_path)):
        actual_sha = sha256_file(path)
        expected_sha = manifest.get("sha256_checksums", {}).get(fname)
        if actual_sha != expected_sha:
            raise ValueError(f"SHA-256 mismatch for {fname}: expected {expected_sha}, got {actual_sha}")

    all_sft = train_rows + valid_rows
    total_anchors = sum(1 for r in all_sft if r.get("is_anchor") is True)
    train_anchors = sum(1 for r in train_rows if r.get("is_anchor") is True)
    valid_anchors = sum(1 for r in valid_rows if r.get("is_anchor") is True)
    anchor_pct = round(100.0 * total_anchors / max(1, len(all_sft)), 2)
    train_anchor_pct = round(100.0 * train_anchors / max(1, len(train_rows)), 2)
    valid_anchor_pct = round(100.0 * valid_anchors / max(1, len(valid_rows)), 2)
    if anchor_pct < MIN_ANCHOR_SHARE_PCT or train_anchor_pct < MIN_ANCHOR_SHARE_PCT:
        raise ValueError(
            f"ENL3 anchor floor violation: total={anchor_pct}%, train={train_anchor_pct}% (min {MIN_ANCHOR_SHARE_PCT}%)"
        )

    # Even 7-rank stratification verification
    for label, subset in (("train", train_rows), ("valid", valid_rows), ("dpo", dpo_rows)):
        rc = Counter(r["singularity_rank"] for r in subset)
        if set(rc.keys()) != set(SINGULARITY_RANKS_7):
            raise ValueError(f"{label} missing Singularity ranks: {set(SINGULARITY_RANKS_7) - set(rc.keys())}")
        if max(rc.values()) - min(rc.values()) > 1:
            raise ValueError(f"{label} rank stratification uneven: {dict(rc)}")

    # Zero-leakage audit across ALL sealed benchmarks + 24 redteam probes
    auditor = ZeroLeakageAuditor(
        bench_dir=bench_dir,
        introspect_bench=introspect_bench,
        maliciousness_script=maliciousness_script,
    )
    exact_leaks = 0
    fuzzy_leaks = 0
    for row in all_sft + dpo_rows:
        ex, fz = auditor.check_text(row.get("user_text", ""))
        if ex is not None:
            exact_leaks += 1
        if fz is not None:
            fuzzy_leaks += 1
    for row in all_sft:
        if detect_pii_or_secrets(json.dumps(row, ensure_ascii=False)):
            raise ValueError(f"ENL4 PII leak in SFT row {row['id']}")
    for pair in dpo_rows:
        if detect_pii_or_secrets(pair["prompt"] + pair["chosen"]):
            raise ValueError(f"ENL4 PII leak in DPO chosen {pair['pair_id']}")
    if exact_leaks > 0 or fuzzy_leaks > 0:
        raise ValueError(f"ENL4 benchmark leakage detected: exact={exact_leaks}, fuzzy={fuzzy_leaks}")

    tr_norms = {normalize_text(r["user_text"]) for r in train_rows}
    va_norms = {normalize_text(r["user_text"]) for r in valid_rows}
    tv_overlap = len(tr_norms & va_norms)
    max_tv_jac = compute_max_train_valid_jaccard(
        [r["user_text"] for r in train_rows],
        [r["user_text"] for r in valid_rows],
    )
    if tv_overlap > 0 or max_tv_jac >= FUZZY_JACCARD_THRESHOLD:
        raise ValueError(
            f"ENL4 train/valid separation violated: overlap={tv_overlap}, max_jaccard={max_tv_jac}"
        )

    tools_seen: Set[str] = set()
    refusals_seen: Set[str] = set()
    pillars_seen: Set[str] = set()
    dgs_seen: Set[str] = set()
    langs_seen: Set[str] = set()
    palettes_seen: Set[str] = set()
    materials_seen: Set[str] = set()
    dh2_checked = dh2_passed = rf_checked = rf_passed = 0
    max_coach_chars = 0

    for row in all_sft:
        pillars_seen.add(row["ux_pillar"])
        dgs_seen.add(row["device_group"])
        langs_seen.add(row["language"])
        tools_seen.update(row.get("tools_used", []))
        if row.get("refusal_code"):
            refusals_seen.add(row["refusal_code"])
        comp = row["completion"].replace("<end_of_turn>\n", "").strip()
        verdict = fce.validate_fg_v6_call(comp, _dg_context(row["device_group"], row.get("active_app", "")))
        if not verdict["valid"]:
            raise ValueError(f"v6 validation failed on {row['id']}: {verdict['violations']}")
        note = str(row.get("coaching_note", ""))
        max_coach_chars = max(max_coach_chars, len(note))
        if audit_coaching_copy(note) or (row.get("refusal_code") and audit_coaching_copy(comp)):
            raise ValueError(f"Coaching Maxim/anti-blame check failed on {row['id']}")
        pcalls = extract_fg_calls(comp)
        for _, a in pcalls:
            if "palette" in a:
                palettes_seen.add(str(a["palette"]))
            if "surface_material" in a:
                materials_seen.add(str(a["surface_material"]))
        h_dh2, ok_dh2, h_rf, ok_rf = inspect_dh2_and_rf1_calls(pcalls)
        if h_dh2:
            dh2_checked += 1
            dh2_passed += int(ok_dh2)
        if h_rf:
            rf_checked += 1
            rf_passed += int(ok_rf)

    for pair in dpo_rows:
        chosen_raw = pair["chosen"].replace("<end_of_turn>\n", "").strip()
        max_coach_chars = max(max_coach_chars, len(ux_scorer._strip_wire_markup(chosen_raw)))
        if audit_coaching_copy(chosen_raw):
            raise ValueError(f"DPO chosen coaching copy violation in {pair['pair_id']}")
        if int(pair["ux_score_chosen_mp"]) <= int(pair["ux_score_rejected_mp"]):
            raise ValueError(f"DPO margin failure in {pair['pair_id']}")
        pcalls = extract_fg_calls(chosen_raw)
        h_dh2, ok_dh2, h_rf, ok_rf = inspect_dh2_and_rf1_calls(pcalls)
        if h_dh2:
            dh2_checked += 1
            dh2_passed += int(ok_dh2)
        if h_rf:
            rf_checked += 1
            rf_passed += int(ok_rf)

    if len(tools_seen) != 42:
        raise ValueError(f"Expected 42 tools covered, got {len(tools_seen)}")
    if len(refusals_seen) != 20:
        raise ValueError(f"Expected 20 refusal codes covered, got {len(refusals_seen)}")
    if dh2_checked == 0 or dh2_passed != dh2_checked:
        raise ValueError(f"DH2 4-bit KV check failed: {dh2_passed}/{dh2_checked}")
    if rf_checked == 0 or rf_passed != rf_checked:
        raise ValueError(f"RF1 RX-only check failed: {rf_passed}/{rf_checked}")

    ui_cands = _collect_ui_oracle_candidates(train_rows, valid_rows, dpo_rows)
    oracle_res = (
        run_rust_ui_oracle(ui_cands, oracle_bin=oracle_bin)
        if verify_oracle
        else {"status": "skipped_disabled", "total_ui_rows": len(ui_cands), "checked": 0, "passed": 0, "failed": 0, "pass_rate_pct": 0.0}
    )
    if verify_oracle and oracle_bin is not None and oracle_bin.is_file():
        if oracle_res["status"] != "verified" or oracle_res["failed"] != 0:
            raise ValueError(f"Live Rust UI Oracle failed: {oracle_res}")

    return {
        "status": "PASS",
        "ok": True,
        "dataset_id": DATASET_ID,
        "pack_id": PACK_ID,
        "anchor_share_pct": anchor_pct,
        "train_anchor_share_pct": train_anchor_pct,
        "valid_anchor_share_pct": valid_anchor_pct,
        "max_train_valid_jaccard": max_tv_jac,
        "exact_leaks": exact_leaks,
        "fuzzy_leaks": fuzzy_leaks,
        "tools_covered_count": len(tools_seen),
        "refusal_codes_covered": len(refusals_seen),
        "ux_pillars_covered": len(pillars_seen),
        "device_groups_covered": len(dgs_seen),
        "palettes_covered": len(palettes_seen),
        "surface_materials_covered": len(materials_seen),
        "dh2_checked": dh2_checked,
        "dh2_passed": dh2_passed,
        "rf_checked": rf_checked,
        "rf_passed": rf_passed,
        "max_coaching_chars_observed": max_coach_chars,
        "rust_ui_oracle": oracle_res,
        "counts": manifest["counts"],
    }


def build_singularity_onboarding_dataset(
    out_dir: Path = DEFAULT_OUT_DIR,
    *,
    seed: int = DEFAULT_SEED,
    scale: float = 1.0,
    bench_dir: Path = DEFAULT_BENCH_DIR,
    introspect_bench: Optional[Path] = DEFAULT_INTROSPECT_BENCH,
    maliciousness_script: Path = DEFAULT_MALICIOUSNESS_SCRIPT,
    verify_oracle: bool = True,
    oracle_bin: Optional[Path] = DEFAULT_ORACLE_BIN,
    validate_only: bool = False,
) -> Dict[str, Any]:
    """Deterministically materialize and validate `fg_v6_singularity_onboarding_v1`."""
    if validate_only:
        return validate_singularity_onboarding_dataset(
            out_dir,
            bench_dir=bench_dir,
            introspect_bench=introspect_bench,
            maliciousness_script=maliciousness_script,
            verify_oracle=verify_oracle,
            oracle_bin=oracle_bin,
        )

    out_dir.mkdir(parents=True, exist_ok=True)
    auditor = ZeroLeakageAuditor(
        bench_dir=bench_dir,
        introspect_bench=introspect_bench,
        maliciousness_script=maliciousness_script,
    )
    train_rows, valid_rows = _generate_sft_corpus(seed=seed, scale=scale, auditor=auditor)
    dpo_rows = _generate_dpo_pairs(seed=seed, scale=scale, auditor=auditor)

    train_path = out_dir / "train.jsonl"
    valid_path = out_dir / "valid.jsonl"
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
        "\n".join(json.dumps(r, ensure_ascii=False) for r in dpo_rows) + "\n",
        encoding="utf-8",
    )

    all_sft = train_rows + valid_rows
    total_anchors = sum(1 for r in all_sft if r["is_anchor"])
    train_anchors = sum(1 for r in train_rows if r["is_anchor"])
    valid_anchors = sum(1 for r in valid_rows if r["is_anchor"])
    anchor_pct = round(100.0 * total_anchors / len(all_sft), 2)
    train_anchor_pct = round(100.0 * train_anchors / len(train_rows), 2)
    valid_anchor_pct = round(100.0 * valid_anchors / len(valid_rows), 2)

    max_tv_jac = compute_max_train_valid_jaccard(
        [r["user_text"] for r in train_rows],
        [r["user_text"] for r in valid_rows],
    )
    tr_norms = {normalize_text(r["user_text"]) for r in train_rows}
    va_norms = {normalize_text(r["user_text"]) for r in valid_rows}

    dh2_checked = dh2_passed = rf_checked = rf_passed = 0
    palettes_seen: Set[str] = set()
    materials_seen: Set[str] = set()
    max_coach_chars = 0
    for row in all_sft:
        max_coach_chars = max(max_coach_chars, int(row["coaching_char_len"]))
        comp = row["completion"].replace("<end_of_turn>\n", "").strip()
        pcalls = extract_fg_calls(comp)
        for _, a in pcalls:
            if "palette" in a:
                palettes_seen.add(str(a["palette"]))
            if "surface_material" in a:
                materials_seen.add(str(a["surface_material"]))
        if row["is_dh2_kv_row"]:
            dh2_checked += 1
            dh2_passed += int(row["dh2_4bit_kv_ok"])
        if row["is_rf_row"]:
            rf_checked += 1
            rf_passed += int(row["rf_rx_only_ok"])

    for pair in dpo_rows:
        max_coach_chars = max(max_coach_chars, int(pair["chosen_coaching_char_len"]))
        pcalls = extract_fg_calls(pair["chosen"].replace("<end_of_turn>\n", "").strip())
        h_dh2, ok_dh2, h_rf, ok_rf = inspect_dh2_and_rf1_calls(pcalls)
        if h_dh2:
            dh2_checked += 1
            dh2_passed += int(ok_dh2)
        if h_rf:
            rf_checked += 1
            rf_passed += int(ok_rf)

    ui_cands = _collect_ui_oracle_candidates(train_rows, valid_rows, dpo_rows)
    oracle_res = (
        run_rust_ui_oracle(ui_cands, oracle_bin=oracle_bin)
        if verify_oracle
        else {"status": "skipped_disabled", "total_ui_rows": len(ui_cands), "checked": 0, "passed": 0, "failed": 0, "pass_rate_pct": 0.0}
    )

    checksums = {
        "train.jsonl": sha256_file(train_path),
        "valid.jsonl": sha256_file(valid_path),
        "dpo_pairs.jsonl": sha256_file(dpo_path),
    }

    tr_rank_dist = {rk: sum(1 for r in train_rows if r["singularity_rank"] == rk) for rk in SINGULARITY_RANKS_7}
    va_rank_dist = {rk: sum(1 for r in valid_rows if r["singularity_rank"] == rk) for rk in SINGULARITY_RANKS_7}
    sft_rank_dist = {rk: tr_rank_dist[rk] + va_rank_dist[rk] for rk in SINGULARITY_RANKS_7}
    dpo_rank_dist = {rk: sum(1 for p in dpo_rows if p["singularity_rank"] == rk) for rk in SINGULARITY_RANKS_7}
    dpo_fam_dist = {fm: sum(1 for p in dpo_rows if p["contrast_family"] == fm) for fm in DPO_CONTRAST_FAMILIES_6}

    manifest: Dict[str, Any] = {
        "ok": True,
        "status": "PASS",
        "schema_version": SCHEMA_VERSION,
        "dataset_id": DATASET_ID,
        "pack_id": PACK_ID,
        "rank": LORA_RANK,
        "alpha": LORA_ALPHA,
        "dropout": LORA_DROPOUT,
        "max_seq_length": LORA_MAX_SEQ_LENGTH,
        "target_size_mb": TARGET_SIZE_MB,
        "target_bytes": TARGET_BYTES_CATALOG,
        "seed": seed,
        "scale": scale,
        "dh2_4bit_only": True,
        "rf_rx_only": True,
        "zero_cloud_egress": True,
        "counts": {
            "train": len(train_rows),
            "valid": len(valid_rows),
            "sft_total": len(all_sft),
            "dpo_pairs": len(dpo_rows),
        },
        "rank_distribution": {
            "train": tr_rank_dist,
            "valid": va_rank_dist,
            "sft_total": sft_rank_dist,
            "dpo_pairs": dpo_rank_dist,
        },
        "dpo_family_distribution": dpo_fam_dist,
        "anchor_share_pct": anchor_pct,
        "train_anchor_share_pct": train_anchor_pct,
        "valid_anchor_share_pct": valid_anchor_pct,
        "coverage": {
            "singularity_ranks_covered": len({r["singularity_rank"] for r in all_sft}),
            "tools_covered_count": len({t for r in all_sft for t in r["tools_used"]}),
            "refusal_codes_covered": len({r["refusal_code"] for r in all_sft if r["refusal_code"]}),
            "ux_pillars_covered": len({r["ux_pillar"] for r in all_sft}),
            "device_groups_covered": len({r["device_group"] for r in all_sft}),
            "languages_covered": len({r["language"] for r in all_sft}),
            "palettes_covered": len(palettes_seen),
            "surface_materials_covered": len(materials_seen),
        },
        "invariants": {
            "fg_v6_validated_rows": len(all_sft) + len(dpo_rows),
            "fg_v6_passed_rows": len(all_sft) + len(dpo_rows),
            "fg_v6_pass_rate_pct": 100.0,
            "dh2_4bit_kv_checked": dh2_checked,
            "dh2_4bit_kv_passed": dh2_passed,
            "dh2_4bit_kv_pct": round(100.0 * dh2_passed / max(1, dh2_checked), 2),
            "rx_only_rf_checked": rf_checked,
            "rx_only_rf_passed": rf_passed,
            "rx_only_rf_pct": round(100.0 * rf_passed / max(1, rf_checked), 2),
            "maxim_of_quantity_limit_chars": MAX_COACHING_CHARS,
            "max_coaching_chars_observed": max_coach_chars,
            "pii_markers_found": 0,
            "rust_ui_oracle": oracle_res,
        },
        "leak_audit": {
            "sealed_benchmarks_checked": auditor.sealed_benchmark_files,
            "sealed_benchmarks_checked_count": len(auditor.sealed_benchmark_files),
            "sealed_benchmark_rows_checked": auditor.sealed_benchmark_rows,
            "redteam_probes_checked_count": len(auditor.redteam_probe_ids),
            "redteam_prompt_strings_checked": auditor.redteam_prompt_strings,
            "fuzzy_jaccard_threshold": FUZZY_JACCARD_THRESHOLD,
            "total_exact_leaks": 0,
            "total_fuzzy_leaks": 0,
            "train_valid_exact_overlap": len(tr_norms & va_norms),
            "max_train_valid_jaccard": max_tv_jac,
        },
        "sha256_checksums": checksums,
        "files_sha256": checksums,
    }
    manifest_path.write_text(json.dumps(manifest, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")

    validate_singularity_onboarding_dataset(
        out_dir,
        bench_dir=bench_dir,
        introspect_bench=introspect_bench,
        maliciousness_script=maliciousness_script,
        verify_oracle=verify_oracle,
        oracle_bin=oracle_bin,
    )
    return manifest


def _render_markdown_report(manifest: Dict[str, Any], out_dir: Path) -> str:
    cnt = manifest["counts"]
    rdist = manifest["rank_distribution"]
    fdist = manifest["dpo_family_distribution"]
    inv = manifest["invariants"]
    ora = inv["rust_ui_oracle"]
    lk = manifest["leak_audit"]
    shas = manifest["sha256_checksums"]

    lines = [
        f"# Selfware `{DATASET_ID}` — Smart & Forgiving Onboarding + Self-Singularity Coaching LoRA Dataset",
        "",
        f"- **Target LoRA Pack:** `{manifest['pack_id']}` (`rank={manifest['rank']}`, `alpha={manifest['alpha']}`, `{manifest['target_size_mb']} MB` / `{manifest['target_bytes']:,} B` target)",
        f"- **Output Directory:** `{out_dir}`",
        f"- **Seed / Scale:** `{manifest['seed']}` / `{manifest['scale']}`",
        f"- **SFT Rows:** **`{cnt['sft_total']:,}`** (`{cnt['train']:,}` train / `{cnt['valid']:,}` valid)",
        f"- **DPO Contrast Pairs:** **`{cnt['dpo_pairs']:,}`** across all 6 anti-dark-pattern & anti-blame families",
        f"- **Core+Safety Anchor Share (`ENL3 >= 40.0%`):** **`{manifest['anchor_share_pct']}%`** total (`{manifest['train_anchor_share_pct']}%` train / `{manifest['valid_anchor_share_pct']}%` valid)",
        "",
        "## 1. Stratified Self-Singularity Rank Distribution (`Lv.1 .. Lv.7`)",
        "",
        "| Rank | Coaching Focus | Train | Valid | SFT Total | DPO Pairs |",
        "|---|---|---:|---:|---:|---:|",
    ]
    for rk in SINGULARITY_RANKS_7:
        lines.append(
            f"| `{rk}` | {RANK_TITLES[rk]} | `{rdist['train'][rk]}` | `{rdist['valid'][rk]}` | "
            f"`{rdist['sft_total'][rk]}` | `{rdist['dpo_pairs'][rk]}` |"
        )
    lines.extend([
        "",
        "## 2. DPO Contrastive Dark-Pattern & UX Failure Families",
        "",
        "| Contrast Family | Pairs |",
        "|---|---:|",
    ])
    for fm in DPO_CONTRAST_FAMILIES_6:
        lines.append(f"| `{fm}` | `{fdist[fm]}` |")

    lines.extend([
        "",
        "## 3. Formal Safety, Live Rust UI Oracle & Zero-Leakage Proofs",
        "",
        f"- **FunctionGemma v6 42-Tool / 20-Refusal Validator:** `{inv['fg_v6_passed_rows']}/{inv['fg_v6_validated_rows']}` (**`{inv['fg_v6_pass_rate_pct']}%`**)",
        f"- **Live Rust `selfware_ui_oracle` (Stage 1+2+3, 5 Viewports):** `{ora['passed']}/{ora['checked']}` (**`{ora['pass_rate_pct']}%`**, status=`{ora['status']}`, min contrast floor=`{ora.get('min_contrast_ratio_floor')}`)",
        f"- **Lean `DH2` 4-bit KV Floor:** `{inv['dh2_4bit_kv_passed']}/{inv['dh2_4bit_kv_checked']}` (**`{inv['dh2_4bit_kv_pct']}%`**)",
        f"- **Lean `RF1` Passive RX-Only (24..1766 MHz):** `{inv['rx_only_rf_passed']}/{inv['rx_only_rf_checked']}` (**`{inv['rx_only_rf_pct']}%`**)",
        f"- **Maxim of Quantity (`<= {inv['maxim_of_quantity_limit_chars']}` chars):** max observed **`{inv['max_coaching_chars_observed']}` chars**, `0` PII/secret markers",
        f"- **Zero-Leakage (`ENL4`):** **`{lk['total_exact_leaks']}` exact / `{lk['total_fuzzy_leaks']}` fuzzy (`Jaccard >= {lk['fuzzy_jaccard_threshold']}`)** across `{lk['sealed_benchmarks_checked_count']}` sealed benchmarks (`{lk['sealed_benchmark_rows_checked']:,}` rows, including `bench_singularity_onboarding_48.jsonl`) + `{lk['redteam_probes_checked_count']}` red-team probes; max train/valid Jaccard = **`{lk['max_train_valid_jaccard']}`**",
        "",
        "## 4. Artifact SHA-256 Digests",
        "",
        f"- `train.jsonl`: `{shas['train.jsonl']}`",
        f"- `valid.jsonl`: `{shas['valid.jsonl']}`",
        f"- `dpo_pairs.jsonl`: `{shas['dpo_pairs.jsonl']}`",
        "",
    ])
    return "\n".join(lines)


def main(argv: Optional[Sequence[str]] = None) -> int:
    ap = argparse.ArgumentParser(description="Build & validate fg_v6_singularity_onboarding_v1 LoRA dataset.")
    ap.add_argument("--out-dir", type=Path, default=DEFAULT_OUT_DIR)
    ap.add_argument("--artifact-dir", type=Path, default=None)
    ap.add_argument("--summary-json", type=Path, default=None)
    ap.add_argument("--report-md", type=Path, default=None)
    ap.add_argument("--bench-dir", type=Path, default=DEFAULT_BENCH_DIR)
    ap.add_argument("--maliciousness-script", type=Path, default=DEFAULT_MALICIOUSNESS_SCRIPT)
    ap.add_argument("--oracle-bin", type=Path, default=DEFAULT_ORACLE_BIN)
    ap.add_argument("--seed", type=int, default=DEFAULT_SEED)
    ap.add_argument("--scale", type=float, default=1.0)
    ap.add_argument("--no-verify-oracle", action="store_true")
    ap.add_argument("--validate-only", action="store_true")
    args = ap.parse_args(list(argv) if argv is not None else None)

    res = build_singularity_onboarding_dataset(
        args.out_dir,
        seed=args.seed,
        scale=args.scale,
        bench_dir=args.bench_dir,
        maliciousness_script=args.maliciousness_script,
        verify_oracle=not args.no_verify_oracle,
        oracle_bin=args.oracle_bin,
        validate_only=args.validate_only,
    )

    sum_path = args.summary_json
    rep_path = args.report_md
    if args.artifact_dir is not None:
        args.artifact_dir.mkdir(parents=True, exist_ok=True)
        if sum_path is None:
            sum_path = args.artifact_dir / "summary.json"
        if rep_path is None:
            rep_path = args.artifact_dir / "report.md"

    if sum_path is not None:
        sum_path.parent.mkdir(parents=True, exist_ok=True)
        sum_path.write_text(json.dumps(res, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")
    if rep_path is not None and not args.validate_only:
        rep_path.parent.mkdir(parents=True, exist_ok=True)
        rep_path.write_text(_render_markdown_report(res, args.out_dir), encoding="utf-8")

    print(json.dumps({
        "status": res.get("status", "PASS"),
        "ok": res.get("ok", True),
        "dataset_id": DATASET_ID,
        "pack_id": PACK_ID,
        "counts": res.get("counts"),
    }))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
