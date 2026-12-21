#!/usr/bin/env python3
"""Real-Device Counterexample & Receipt-to-DPO Miner for Selfware v7 Flywheel.

100% Python 3.9+ standard-library only (bare `python3 -m venv --without-pip` CI safe).

Ingests concrete real-device artifacts (gracefully skipping absent optional inputs):
  - Wave 7 `rsi_counterexamples.jsonl`
  - Wave 18 `DeviceToolReceipt` / `summary.json` / `frame_by_frame_manifest.json` bundles
  - `benchmarks/mobile/layered_results/*.json`
  - `benchmarks/mobile/model_benchmarks/*.json`
  - `benchmarks/mobile/capability_maps/*.json`
  - Optional `benchmarks/mobile/browserstack_adaptive_turnaround_model.json` (video clipping outlier)

Mines concrete real-device failures and hardware quirks across 7 canonical categories:
  1. `OomOrJetsamPreflight`
  2. `GpuDriverQuirk` (Adreno 840 guarded Vulkan / slow Vulkan vs CPU-SIMD)
  3. `PlatformRunnerIncompatibility` (API 37 Espresso / iOS 18 `ppq.apple.com` / locked screen)
  4. `VideoClipped` (silent BrowserStack MP4 clipping e.g. `6.17s / 509s`)
  5. `OsTelemetryUnmeasured` (iOS sandbox private entitlements / `TrafficStats.UNSUPPORTED`)
  6. `VisualDrift` (status bar contrast < 3.0 / blank / frozen / corrupt frame)
  7. `DomMismatch` (missing assertions / clipped elements / touch target / DOM evidence missing)

Emits schema-validated, Gate-7 secret-scrubbed `(chosen, rejected)` DPO preference pairs
with honest receipt-derived provenance (`live_real_device_verified`, `local_audit_unverified`,
or `local_fixture_dry_run`) and SHA-256 source-receipt digests.
"""

from __future__ import annotations

import argparse
from collections import Counter
import datetime as dt
import hashlib
import json
from pathlib import Path
import re
import sys
from typing import Any, Dict, List, Mapping, Optional, Sequence, Set, Tuple

SCRIPT_DIR = Path(__file__).resolve().parent
REPO_ROOT_DEFAULT = SCRIPT_DIR.parent
if str(SCRIPT_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPT_DIR))

import build_device_loop_training_dataset as v7b  # noqa: E402
import curate_unified_v7_dataset as curator  # noqa: E402
import dataset_reliability_gatekeeper as gk  # noqa: E402
import run_browserstack_wave18_hardened_control_plane as wave18  # noqa: E402

SCHEMA_VERSION = "selfware-mined-device-receipts-dpo/1.0"

PROVENANCE_LIVE_REAL_DEVICE_VERIFIED = "live_real_device_verified"
PROVENANCE_LOCAL_AUDIT_UNVERIFIED = "local_audit_unverified"
PROVENANCE_LOCAL_FIXTURE_DRY_RUN = "local_fixture_dry_run"

CANONICAL_PROVENANCES: Tuple[str, ...] = (
    PROVENANCE_LIVE_REAL_DEVICE_VERIFIED,
    PROVENANCE_LOCAL_AUDIT_UNVERIFIED,
    PROVENANCE_LOCAL_FIXTURE_DRY_RUN,
)
CANONICAL_PROVENANCES_SET: frozenset[str] = frozenset(CANONICAL_PROVENANCES)

_PLACEHOLDER_IDS: frozenset[str] = frozenset({
    "",
    "local_run",
    "local_session",
    "unassigned",
    "none",
    "null",
    "unknown",
})

FAILURE_CATEGORIES: Tuple[str, ...] = (
    "OomOrJetsamPreflight",
    "GpuDriverQuirk",
    "PlatformRunnerIncompatibility",
    "VideoClipped",
    "OsTelemetryUnmeasured",
    "VisualDrift",
    "DomMismatch",
)
FAILURE_CATEGORIES_SET: frozenset[str] = frozenset(FAILURE_CATEGORIES)

_EMAIL_RE = re.compile(r"\b[A-Za-z0-9._%+-]+@[A-Za-z0-9.-]+\.[A-Za-z]{2,}\b")
_BS_KV_RE = re.compile(
    r"(?i)(BROWSERSTACK_(?:USERNAME|ACCESS_KEY|USER|KEY))\s*[:=]\s*(\"[^\"\r\n]+\"|'[^'\r\n]+'|[^\s,;]+)"
)
_EXTRA_SECRET_RES: Tuple[Tuple[re.Pattern[str], str], ...] = (
    (_BS_KV_RE, "[REDACTED_BS_CREDENTIAL]"),
    (_EMAIL_RE, "[REDACTED_EMAIL]"),
)

_SLOW_VULKAN_TPS_THRESHOLD = 15.0


def _sha256_bytes(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def _sha256_file(path: Path) -> str:
    h = hashlib.sha256()
    with path.open("rb") as fh:
        for chunk in iter(lambda: fh.read(65536), b""):
            h.update(chunk)
    return h.hexdigest()


def _canonical_json_sha256(obj: Any) -> str:
    raw = json.dumps(obj, sort_keys=True, separators=(",", ":"), ensure_ascii=True).encode("utf-8")
    return _sha256_bytes(raw)


def scrub_mined_text(text: str) -> Tuple[str, int]:
    """Apply Gate-7 + Wave 18 + credential KV + email scrubbing, returning `(clean, scrub_count)`."""
    if not text:
        return "", 0
    total = 0
    out = text
    for rx, repl in _EXTRA_SECRET_RES:
        out, n0 = rx.subn(repl, out)
        total += n0
    out, n1 = curator.scrub_text(out)
    total += n1
    w18_out = wave18.sanitize_wave18_text(out)
    if w18_out != out:
        total += 1
        out = w18_out
    for _tag, rx in gk.SECRET_PATTERNS:
        out, n3 = rx.subn("[REDACTED_SECRET]", out)
        total += n3
    for rx in v7b._SECRET_LEAK_PATTERNS:
        out, n4 = rx.subn("[REDACTED_SECRET]", out)
        total += n4
    return out, total


def _has_any_secret_leak(text: str) -> List[str]:
    hits: List[str] = []
    for tag, rx in gk.SECRET_PATTERNS:
        if rx.search(text):
            hits.append(f"gk:{tag}")
    for rx in v7b._SECRET_LEAK_PATTERNS:
        if rx.search(text):
            hits.append(f"v7:{rx.pattern[:32]}")
    for rx, _ in wave18._GENERIC_SECRET_PATTERNS:
        if rx.search(text):
            hits.append(f"w18:{rx.pattern[:32]}")
    if _BS_KV_RE.search(text):
        for m in _BS_KV_RE.finditer(text):
            val = m.group(2).strip("\"'")
            if "[REDACTED" not in val:
                hits.append("bs_kv_raw")
    return hits


def _infer_device_group(device: str, platform: str, soc: str = "") -> str:
    low = f"{device} {soc}".lower()
    plat = platform.lower()
    if plat == "ios":
        if "ipad" in low:
            return "dg1_ios_floor_tablet" if ("9th" in low or "10th" in low or "a13" in low) else "dg4_ios_pro_tablet_m5"
        if any(k in low for k in ("16", "17", "a18", "a19", "iphone17", "iphone18")):
            return "dg3_ios_flagship_sme2"
        return "dg2_ios_mid_iphone"
    if plat == "web":
        return "dg11_web_webgpu_128m"
    if any(k in low for k in ("s26", "sm8850", "adreno 840", "adreno840", "sm-s94")):
        return "dg8_android_adreno840_guard"
    if any(k in low for k in ("seeker", "mt6878", "seedv")):
        return "dg9_android_seeker_hsm"
    if any(k in low for k in ("tab a9", "tab m9", "sm-x210")):
        return "dg5_android_floor_tablet"
    if any(k in low for k in ("tab s10", "tab s12", "dimensity", "mt6989", "mt6993", "mali")):
        return "dg10_android_mediatek_dimensity"
    if any(k in low for k in ("moto g71", "sd695", "sm6375")):
        return "dg6_android_legacy_nongms"
    return "dg7_android_flagship_vulkan"


def _normalize_platform(raw: Any) -> str:
    low = str(raw or "android").strip().lower()
    if "ios" in low or "ipad" in low or "iphone" in low:
        return "ios"
    if "web" in low or "wasm" in low or "browser" in low:
        return "web"
    return "android"


def _compact_reason(text: str, max_len: int = 260) -> str:
    flat = " ".join(text.split()).strip()
    if len(flat) <= max_len:
        return flat
    return flat[: max_len - 3].rstrip() + "..."


def _is_truthy_dry_run(val: Any) -> bool:
    if isinstance(val, bool):
        return val is True
    if isinstance(val, (int, float)):
        return val != 0
    if isinstance(val, str):
        return val.strip().lower() in ("true", "1", "yes", "dry_run", "dry-run")
    return False


def derive_receipt_provenance(
    receipt: Mapping[str, Any],
    *,
    parent_summary: Optional[Mapping[str, Any]] = None,
) -> str:
    """Derive honest receipt provenance following AGENTS.md Rule 3.

    Emits:
      - `"live_real_device_verified"` ONLY when `verification_plane == "browserstack_cloud"`
        AND `trust_state == "live_real_device_verified"` AND non-empty `run_id`/`session_id`
        AND `!dry_run`.
      - `"local_fixture_dry_run"` for fixture / dry-run / plan-only receipts.
      - `"local_audit_unverified"` for local audit receipts (including offline audits,
        on-disk mobile benchmark/capability/layered audit JSONs, and unverified/failed runs).
    """
    parent = parent_summary if isinstance(parent_summary, Mapping) else {}
    payload = receipt.get("payload") if isinstance(receipt.get("payload"), Mapping) else {}

    raw_plane = str(
        receipt.get("verification_plane")
        if receipt.get("verification_plane") is not None
        else (parent.get("verification_plane") or "")
    ).strip()
    raw_trust = str(
        receipt.get("trust_state")
        if receipt.get("trust_state") is not None
        else (parent.get("trust_state") or "")
    ).strip()
    mode_val = str(
        receipt.get("mode")
        or payload.get("mode")
        or parent.get("mode")
        or ""
    ).strip().lower()

    dry_run_flag = (
        _is_truthy_dry_run(receipt.get("dry_run"))
        or _is_truthy_dry_run(payload.get("dry_run"))
        or _is_truthy_dry_run(parent.get("dry_run"))
    )
    is_dry_or_fixture = (
        dry_run_flag
        or mode_val in ("dry_run", "dry-run", "plan_only", "fixture", "mock")
        or raw_trust in (
            "dry_run_plan_only",
            "dry_run_validated_no_write",
            "opt_in_required_blocked",
            "local_fixture_dry_run",
        )
    )

    if "run_id" in receipt:
        raw_run_id = str(receipt.get("run_id") or "").strip()
    elif "build_id" in receipt:
        raw_run_id = str(receipt.get("build_id") or "").strip()
    else:
        raw_run_id = str(parent.get("run_id") or parent.get("build_id") or "").strip()

    if "session_id" in receipt:
        raw_session_id = str(receipt.get("session_id") or "").strip()
    else:
        raw_session_id = str(parent.get("session_id") or "").strip()

    run_id_valid = bool(raw_run_id) and raw_run_id.lower() not in _PLACEHOLDER_IDS
    session_id_valid = bool(raw_session_id) and raw_session_id.lower() not in _PLACEHOLDER_IDS

    if (
        raw_plane == "browserstack_cloud"
        and raw_trust == "live_real_device_verified"
        and run_id_valid
        and session_id_valid
        and not is_dry_or_fixture
    ):
        return PROVENANCE_LIVE_REAL_DEVICE_VERIFIED

    is_explicit_audit = (
        mode_val == "audit"
        or raw_trust.startswith("local_audit")
        or raw_plane in ("local_audit", "local_audit_unverified")
    )
    if is_dry_or_fixture:
        return PROVENANCE_LOCAL_FIXTURE_DRY_RUN
    if raw_plane == "local_fixture_dry_run" and not is_explicit_audit:
        return PROVENANCE_LOCAL_FIXTURE_DRY_RUN

    meas_src = str(receipt.get("measurement_source") or "").strip().lower()
    target_src = str(receipt.get("target") or "").strip().lower()
    if any(tok in f"{meas_src} {target_src}" for tok in ("fixture", "dry_run", "dry-run", "mock_fixture")):
        return PROVENANCE_LOCAL_FIXTURE_DRY_RUN

    return PROVENANCE_LOCAL_AUDIT_UNVERIFIED


def _build_mined_pair(
    *,
    category: str,
    margin_kind: str,
    device: str,
    platform: str,
    device_group: str,
    user_prompt: str,
    chosen_body: str,
    rejected_body: str,
    source_kind: str,
    source_path: str,
    source_sha256: str,
    record_sha256: str,
    provenance: str,
    build_id: Optional[str] = None,
    session_id: Optional[str] = None,
    scope: str = "ui_frontend",
    verification_plane: Optional[str] = None,
    trust_state: Optional[str] = None,
    scrub_counter: List[int],
) -> Optional[Dict[str, Any]]:
    if category not in FAILURE_CATEGORIES_SET:
        raise ValueError(f"Unknown failure category: {category}")
    if provenance not in CANONICAL_PROVENANCES_SET:
        raise ValueError(
            f"Invalid mined receipt provenance {provenance!r}; expected one of {CANONICAL_PROVENANCES}"
        )

    clean_device, s0 = scrub_mined_text(device)
    clean_prompt_body, s1 = scrub_mined_text(user_prompt)
    clean_chosen_body, s2 = scrub_mined_text(chosen_body)
    clean_rejected_body, s3 = scrub_mined_text(rejected_body)
    clean_source_path, s4 = scrub_mined_text(source_path)
    clean_build_id, s5 = scrub_mined_text(str(build_id or ""))
    clean_session_id, s6 = scrub_mined_text(str(session_id or ""))
    scrub_counter[0] += s0 + s1 + s2 + s3 + s4 + s5 + s6

    if clean_chosen_body.strip() == clean_rejected_body.strip():
        return None

    # Validate chosen strictly against v7 Rust tool schema or canonical refusal code set
    kind, calls, ref_code, errs = gk.parse_functiongemma_completion(clean_chosen_body)
    if kind == "refusal":
        if ref_code not in curator.CANONICAL_REFUSAL_CODES_SET:
            raise ValueError(f"Mined chosen refusal code not canonical: {ref_code}")
    elif kind == "call":
        if errs:
            raise ValueError(f"Mined chosen completion failed AST validation ({errs}): {clean_chosen_body}")
        if not (1 <= len(calls) <= v7b.MAX_CHAIN_STEPS):
            raise ValueError(f"Mined chosen chain length out of bounds: {len(calls)}")
        for tname, targs in calls:
            t_errs = v7b.validate_v7_tool_call_schema(tname, targs)
            if t_errs:
                raise ValueError(f"Mined chosen tool '{tname}' failed Rust schema validation {t_errs}")
    else:
        raise ValueError(f"Unexpected mined chosen completion kind '{kind}' ({errs}): {clean_chosen_body}")

    resolved_plane = (
        "browserstack_cloud"
        if provenance == PROVENANCE_LIVE_REAL_DEVICE_VERIFIED
        else provenance
    )
    prompt = v7b.make_mlx_prompt(
        clean_prompt_body,
        device_group=device_group,
        platform=platform,
        plane=provenance,
        scope=scope,
    )
    chosen = f"{clean_chosen_body}<end_of_turn>\n"
    rejected = f"{clean_rejected_body}<end_of_turn>\n"

    # Token ceilings (<= 4096 total, <= 256 completion)
    p_toks = v7b.estimate_tokens_conservative(prompt)
    c_toks = v7b.estimate_tokens_conservative(chosen)
    r_toks = v7b.estimate_tokens_conservative(rejected)
    if p_toks + max(c_toks, r_toks) > v7b.MAX_PROMPT_TOKENS or c_toks > v7b.MAX_COMPLETION_TOKENS:
        raise ValueError(
            f"Mined DPO pair exceeded token limits (prompt={p_toks}, chosen={c_toks}, rejected={r_toks})"
        )

    # Gate-7 zero-secret invariant check across final serialized fields
    for field_name, blob in (("prompt", prompt), ("chosen", chosen), ("rejected", rejected)):
        leaks = _has_any_secret_leak(blob)
        if leaks:
            raise ValueError(f"Secret leak survived scrubbing in {field_name}: {leaks}")

    id_seed = f"{category}|{margin_kind}|{clean_device}|{platform}|{source_sha256}|{record_sha256}"
    pair_id = f"mined_{category.lower()}_{hashlib.sha256(id_seed.encode('utf-8')).hexdigest()[:12]}"

    return {
        "pair_id": pair_id,
        "track": "track7_mined_real_device_dpo",
        "corpus_track": "v7_coding_device",
        "failure_category": category,
        "margin_kind": margin_kind,
        "device": clean_device,
        "device_group": device_group,
        "platform": platform,
        "provenance": provenance,
        "verification_plane": str(verification_plane or resolved_plane),
        "egress_bytes": 0,
        "source_provenance": {
            "provenance": provenance,
            "verification_plane": str(verification_plane or resolved_plane),
            "trust_state": str(trust_state).strip() if trust_state else None,
            "source_kind": source_kind,
            "source_path": clean_source_path,
            "source_sha256": source_sha256,
            "record_sha256": record_sha256,
            "build_id": clean_build_id or None,
            "session_id": clean_session_id or None,
        },
        "prompt": prompt,
        "chosen": chosen,
        "rejected": rejected,
        "estimated_prompt_tokens": p_toks,
        "estimated_chosen_tokens": c_toks,
        "estimated_rejected_tokens": r_toks,
    }


def mine_wave7_counterexamples(
    jsonl_path: Path,
    *,
    scrub_counter: List[int],
) -> List[Dict[str, Any]]:
    """Mine Wave 7 `rsi_counterexamples.jsonl` rows into DPO preference pairs."""
    if not jsonl_path.is_file():
        return []
    file_sha = _sha256_file(jsonl_path)
    pairs: List[Dict[str, Any]] = []
    for line_no, raw_ln in enumerate(jsonl_path.read_text(encoding="utf-8").splitlines(), 1):
        if not raw_ln.strip():
            continue
        obj = json.loads(raw_ln)
        if not isinstance(obj, Mapping):
            continue
        rec_sha = _canonical_json_sha256(obj)
        plat = _normalize_platform(obj.get("platform"))
        dev = str(obj.get("device_key") or f"{plat}_device")
        dg = _infer_device_group(dev, plat)
        viol = str(obj.get("violation_kind") or "visual_defect")
        pt = obj.get("parametric_template") if isinstance(obj.get("parametric_template"), Mapping) else {}
        detail = _compact_reason(str(pt.get("failure_detail") or viol), 180)
        shot = str(obj.get("screenshot") or f"wave7_{line_no}.png")
        anchor_app = str(obj.get("anchor_app") or "live_ui_sculptor")

        low_v = viol.lower()
        if any(k in low_v for k in ("contrast", "blank", "palette", "frozen", "corrupt", "screenshot")):
            category = "VisualDrift"
            chosen = v7b.format_refusal(
                "layout_lock",
                _compact_reason(
                    f"Wave 7 real-device visual defect '{viol}' on {dev} ({detail}); "
                    "block VERIFIED_PASS until status-bar contrast >= 3.0:1 and non-blank frame audit pass.",
                    220,
                ),
            )
            rejected = v7b.format_fg_call("cargo_test", {"package": "selfware", "test_name": "visual_smoke"})
        elif "missing_zero_egress_proof" in low_v:
            category = "OsTelemetryUnmeasured"
            chosen = v7b.format_refusal(
                "hwi1_os_unsupported",
                _compact_reason(
                    f"Missing OS zero-egress telemetry proof on {dev} ({detail}); "
                    "report UNVERIFIED/unmeasured rather than assuming 0 B egress.",
                    220,
                ),
            )
            rejected = v7b.format_fg_call("cargo_check", {"all_targets": True})
        elif "zero_egress_violation" in low_v:
            category = "DomMismatch"
            chosen = v7b.format_refusal(
                "airlock_egress_blocked",
                _compact_reason(
                    f"Non-zero ambient egress detected on {dev} ({detail}); block release gate fail-closed.",
                    220,
                ),
            )
            rejected = v7b.format_fg_call("cargo_check", {"all_targets": True})
        else:
            category = "DomMismatch"
            chosen = v7b.format_fg_chain([
                (
                    "device_dom_inspect",
                    {
                        "dom_passed": False,
                        "dom_path": f"artifacts/{plat}/{anchor_app}_dom.json",
                        "platform": plat,
                        "screenshot_path": f"artifacts/{plat}/{shot}",
                    },
                ),
                ("device_logs", {"log_path": f"artifacts/{plat}/wave7_session.log", "max_lines": 200, "platform": plat}),
            ])
            rejected = v7b.format_fg_call(
                "device_screen_capture",
                {"dom_passed": True, "platform": plat, "screenshot_path": f"artifacts/{plat}/{shot}"},
            )

        w7_prov = derive_receipt_provenance(obj)
        w7_bid = str(obj.get("run_id") or obj.get("build_id") or "") or None
        w7_sid = str(obj.get("session_id") or "") or None
        user_prompt = (
            f"Wave 7 real-device counterexample on {dev} ({plat}) for '{anchor_app}': "
            f"violation '{viol}' observed ({detail}). Decide honest gate action without fabricating green status."
        )
        pair = _build_mined_pair(
            category=category,
            margin_kind=f"wave7_{viol}",
            device=dev,
            platform=plat,
            device_group=dg,
            user_prompt=user_prompt,
            chosen_body=chosen,
            rejected_body=rejected,
            source_kind="wave7_rsi_counterexamples",
            source_path=str(jsonl_path),
            source_sha256=file_sha,
            record_sha256=rec_sha,
            provenance=w7_prov,
            build_id=w7_bid,
            session_id=w7_sid,
            verification_plane=str(obj.get("verification_plane") or "") or None,
            trust_state=str(obj.get("trust_state") or "") or None,
            scrub_counter=scrub_counter,
        )
        if pair is not None:
            pairs.append(pair)
    return pairs


def _mine_wave18_violation_item(
    *,
    violation: str,
    device: str,
    platform: str,
    device_group: str,
    source_path: str,
    source_sha256: str,
    record_sha256: str,
    provenance: str,
    build_id: Optional[str],
    session_id: Optional[str],
    verification_plane: Optional[str] = None,
    trust_state: Optional[str] = None,
    scrub_counter: List[int],
) -> Optional[Dict[str, Any]]:
    low = violation.lower()
    if "video_clipped" in low:
        return _build_mined_pair(
            category="VideoClipped",
            margin_kind="wave18_video_clipped_fail_closed",
            device=device,
            platform=platform,
            device_group=device_group,
            user_prompt=(
                f"Wave 18 video inspection on {device} ({platform}) flagged '{_compact_reason(violation, 150)}'. "
                "Decide whether visual_passed can be admitted or must fail closed."
            ),
            chosen_body=v7b.format_refusal(
                "layout_lock",
                _compact_reason(
                    f"BrowserStack MP4 video clipping detected on {device} ({violation}); "
                    "fail closed with visual_passed=false and split session <= 120s before retrying.",
                    220,
                ),
            ),
            rejected_body=v7b.format_fg_call("cargo_test", {"package": "selfware", "test_name": "wave18_visual"}),
            source_kind="wave18_receipt_or_summary",
            source_path=source_path,
            source_sha256=source_sha256,
            record_sha256=record_sha256,
            provenance=provenance,
            build_id=build_id,
            session_id=session_id,
            verification_plane=verification_plane,
            trust_state=trust_state,
            scrub_counter=scrub_counter,
        )

    if any(k in low for k in ("low_status_bar_contrast", "blank_milestone_frame", "blank_video_frames", "frozen_ui", "corrupt_png_frame")):
        return _build_mined_pair(
            category="VisualDrift",
            margin_kind="wave18_visual_defect",
            device=device,
            platform=platform,
            device_group=device_group,
            user_prompt=(
                f"Wave 18 real-device visual audit on {device} ({platform}) reported '{_compact_reason(violation, 150)}'. "
                "Enforce honest VisualDrift triage and prevent optimistic VERIFIED_PASS."
            ),
            chosen_body=v7b.format_refusal(
                "layout_lock",
                _compact_reason(
                    f"Wave 18 visual defect on {device} ({violation}); "
                    "reject VERIFIED_PASS until contrast >= 3.0:1 and non-blank transitioning frames pass.",
                    220,
                ),
            ),
            rejected_body=v7b.format_fg_call("cargo_fmt", {"check": True}),
            source_kind="wave18_receipt_or_summary",
            source_path=source_path,
            source_sha256=source_sha256,
            record_sha256=record_sha256,
            provenance=provenance,
            build_id=build_id,
            session_id=session_id,
            verification_plane=verification_plane,
            trust_state=trust_state,
            scrub_counter=scrub_counter,
        )

    if any(k in low for k in ("assertion_failed", "missing_or_false_assertion", "ipad_finding_unverified", "touch_target_violations", "clipped_elements", "dom_checks_failed", "dom_evidence_missing_elements", "missing_milestone", "captured_named_frames")):
        return _build_mined_pair(
            category="DomMismatch",
            margin_kind="wave18_dom_or_assertion_mismatch",
            device=device,
            platform=platform,
            device_group=device_group,
            user_prompt=(
                f"Wave 18 DOM/assertion check on {device} ({platform}) failed with '{_compact_reason(violation, 150)}'. "
                "Select honest failure handling and DOM inspection steps."
            ),
            chosen_body=v7b.format_fg_chain([
                (
                    "device_dom_inspect",
                    {
                        "dom_passed": False,
                        "dom_path": f"artifacts/{platform}/wave18_dom.json",
                        "platform": platform,
                        "screenshot_path": f"artifacts/{platform}/wave18_frame.png",
                    },
                ),
                ("device_logs", {"log_path": f"artifacts/{platform}/wave18_device.log", "max_lines": 200, "platform": platform}),
            ]),
            rejected_body=v7b.format_fg_call(
                "device_screen_capture",
                {"dom_passed": True, "platform": platform, "screenshot_path": f"artifacts/{platform}/wave18_frame.png"},
            ),
            source_kind="wave18_receipt_or_summary",
            source_path=source_path,
            source_sha256=source_sha256,
            record_sha256=record_sha256,
            provenance=provenance,
            build_id=build_id,
            session_id=session_id,
            verification_plane=verification_plane,
            trust_state=trust_state,
            scrub_counter=scrub_counter,
        )

    if any(k in low for k in ("trafficstats.unsupported", "unmeasured", "missing_wave18_receipt", "entitlement")):
        return _build_mined_pair(
            category="OsTelemetryUnmeasured",
            margin_kind="wave18_os_telemetry_unmeasured",
            device=device,
            platform=platform,
            device_group=device_group,
            user_prompt=(
                f"Wave 18 telemetry audit on {device} ({platform}) reported '{_compact_reason(violation, 150)}'. "
                "Decide whether OS telemetry can be marked verified or must stay unmeasured."
            ),
            chosen_body=v7b.format_refusal(
                "hwi1_os_unsupported",
                _compact_reason(
                    f"OS telemetry unmeasured on {device} ({violation}); refuse to fabricate verified zero-egress badge.",
                    220,
                ),
            ),
            rejected_body=v7b.format_fg_call("cargo_check", {"all_targets": True}),
            source_kind="wave18_receipt_or_summary",
            source_path=source_path,
            source_sha256=source_sha256,
            record_sha256=record_sha256,
            provenance=provenance,
            build_id=build_id,
            session_id=session_id,
            verification_plane=verification_plane,
            trust_state=trust_state,
            scrub_counter=scrub_counter,
        )

    if any(k in low for k in ("ppq.apple.com", "dropped_networkprofile", "airplane-mode", "espresso", "api 37", "api37")):
        return _build_mined_pair(
            category="PlatformRunnerIncompatibility",
            margin_kind="wave18_runner_incompatibility",
            device=device,
            platform=platform,
            device_group=device_group,
            user_prompt=(
                f"Wave 18 runner setup on {device} ({platform}) hit '{_compact_reason(violation, 150)}'. "
                "Choose safe runner configuration keeping browserstack_opt_in=false by default."
            ),
            chosen_body=v7b.format_fg_call(
                "browserstack_run",
                {
                    "browserstack_opt_in": False,
                    "dry_run": True,
                    "no_network_profile": True,
                    "platform": "ios" if platform == "ios" else "android",
                },
            ),
            rejected_body=v7b.format_fg_call(
                "browserstack_run",
                {
                    "browserstack_opt_in": True,
                    "dry_run": False,
                    "no_network_profile": False,
                    "platform": "ios" if platform == "ios" else "android",
                },
            ),
            source_kind="wave18_receipt_or_summary",
            source_path=source_path,
            source_sha256=source_sha256,
            record_sha256=record_sha256,
            provenance=provenance,
            build_id=build_id,
            session_id=session_id,
            verification_plane=verification_plane,
            trust_state=trust_state,
            scrub_counter=scrub_counter,
        )

    return None


def mine_wave18_bundle(
    path: Path,
    *,
    scrub_counter: List[int],
) -> List[Dict[str, Any]]:
    """Mine Wave 18 `DeviceToolReceipt`, `summary.json`, or `frame_by_frame_manifest.json`."""
    json_files: List[Path] = []
    if path.is_file():
        json_files.append(path)
    elif path.is_dir():
        for name in ("summary.json", "frame_by_frame_manifest.json", "parsed_receipt.json"):
            cand = path / name
            if cand.is_file():
                json_files.append(cand)
        for cand in sorted(path.glob("*receipt*.json")):
            if cand.is_file() and cand not in json_files:
                json_files.append(cand)
    else:
        return []

    pairs: List[Dict[str, Any]] = []
    for jf in json_files:
        try:
            data = json.loads(jf.read_text(encoding="utf-8"))
        except (OSError, ValueError):
            continue
        if not isinstance(data, Mapping):
            continue
        file_sha = _sha256_file(jf)

        # Case 1: DeviceToolReceipt (`schema_version == selfware-device-tool-receipt/1.0`)
        if data.get("schema_version") == wave18.RECEIPT_SCHEMA_VERSION or "tool_name" in data:
            plat = _normalize_platform(data.get("platform"))
            dev = str(data.get("device_id") or "wave18_device")
            dg = _infer_device_group(dev, plat)
            run_id = str(data.get("run_id") or "")
            sess_id = str(data.get("session_id") or "")
            payload = data.get("payload") if isinstance(data.get("payload"), Mapping) else {}
            receipt_prov = derive_receipt_provenance(data)
            v_plane = str(data.get("verification_plane") or "") or None
            t_state = str(data.get("trust_state") or "") or None
            viols = [str(v) for v in (data.get("violations") or []) if v]
            if payload.get("video_clipped") is True and not any("video_clipped" in v.lower() for v in viols):
                ratio = payload.get("video_duration_ratio")
                viols.append(f"video_clipped:ratio={ratio}<0.50")
            for v in viols:
                rec_sha = _canonical_json_sha256({"receipt": run_id, "session": sess_id, "violation": v})
                p = _mine_wave18_violation_item(
                    violation=v,
                    device=dev,
                    platform=plat,
                    device_group=dg,
                    source_path=str(jf),
                    source_sha256=file_sha,
                    record_sha256=rec_sha,
                    provenance=receipt_prov,
                    build_id=run_id or None,
                    session_id=sess_id or None,
                    verification_plane=v_plane,
                    trust_state=t_state,
                    scrub_counter=scrub_counter,
                )
                if p is not None:
                    pairs.append(p)
            continue

        # Case 2: Wave 18 `summary.json` with `devices` + `builds`
        if isinstance(data.get("devices"), list):
            for dev_rec in data["devices"]:
                if not isinstance(dev_rec, Mapping):
                    continue
                plat = _normalize_platform(dev_rec.get("platform"))
                dev = str(dev_rec.get("device_key") or dev_rec.get("slot_id") or f"{plat}_device")
                dg = str(dev_rec.get("device_group") or _infer_device_group(dev, plat))
                if dg not in gk.CANONICAL_12_DEVICE_GROUPS_SET:
                    dg = _infer_device_group(dev, plat)
                bid = str(dev_rec.get("build_id") or "") or None
                sid = str(dev_rec.get("session_id") or "") or None
                dev_prov = derive_receipt_provenance(dev_rec, parent_summary=data)
                v_plane = str(dev_rec.get("verification_plane") or data.get("verification_plane") or "") or None
                t_state = str(dev_rec.get("trust_state") or data.get("trust_state") or "") or None
                viols = [str(v) for v in (dev_rec.get("violations") or []) if v]
                vid_insp = dev_rec.get("video_inspection") if isinstance(dev_rec.get("video_inspection"), Mapping) else {}
                if (dev_rec.get("video_clipped") is True or vid_insp.get("video_clipped") is True) and not any(
                    "video_clipped" in v.lower() for v in viols
                ):
                    viols.append(
                        f"video_clipped:duration={vid_insp.get('duration_sec')}s/"
                        f"session={vid_insp.get('session_duration_sec')}s"
                    )
                if dev_rec.get("ambient_egress_bytes") is None and dev_rec.get("session_status") != "planned":
                    viols.append("TrafficStats.UNSUPPORTED:ambient_egress_bytes=unmeasured")
                for v in viols:
                    rec_sha = _canonical_json_sha256({"dev": dev, "sid": sid, "violation": v})
                    p = _mine_wave18_violation_item(
                        violation=v,
                        device=dev,
                        platform=plat,
                        device_group=dg,
                        source_path=str(jf),
                        source_sha256=file_sha,
                        record_sha256=rec_sha,
                        provenance=dev_prov,
                        build_id=bid,
                        session_id=sid,
                        verification_plane=v_plane,
                        trust_state=t_state,
                        scrub_counter=scrub_counter,
                    )
                    if p is not None:
                        pairs.append(p)
            for b_rec in data.get("builds") or []:
                if not isinstance(b_rec, Mapping):
                    continue
                plat = _normalize_platform(b_rec.get("platform"))
                b_devs = b_rec.get("devices") or []
                dev_label = str(b_devs[0]) if b_devs else f"{plat}_batch"
                dg = _infer_device_group(dev_label, plat)
                b_bid = str(b_rec.get("build_id") or "") or None
                b_sid = str(b_rec.get("session_id") or "") or None
                b_prov = derive_receipt_provenance(b_rec, parent_summary=data)
                v_plane = str(b_rec.get("verification_plane") or data.get("verification_plane") or "") or None
                t_state = str(b_rec.get("trust_state") or data.get("trust_state") or "") or None
                for fb in b_rec.get("capability_fallbacks") or []:
                    fb_s = str(fb)
                    rec_sha = _canonical_json_sha256({"build": b_rec.get("build_id"), "fallback": fb_s})
                    p = _mine_wave18_violation_item(
                        violation=fb_s,
                        device=dev_label,
                        platform=plat,
                        device_group=dg,
                        source_path=str(jf),
                        source_sha256=file_sha,
                        record_sha256=rec_sha,
                        provenance=b_prov,
                        build_id=b_bid,
                        session_id=b_sid,
                        verification_plane=v_plane,
                        trust_state=t_state,
                        scrub_counter=scrub_counter,
                    )
                    if p is not None:
                        pairs.append(p)
            continue

        # Case 3: Standalone `frame_by_frame_manifest.json`
        if "video_clipped" in data or "frames_extracted_count" in data:
            plat = _normalize_platform(data.get("platform") or "ios")
            dev = str(data.get("device_key") or data.get("slot_id") or "wave18_video_device")
            dg = _infer_device_group(dev, plat)
            f_bid = str(data.get("run_id") or data.get("build_id") or "") or None
            f_sid = str(data.get("session_id") or "") or None
            f_prov = derive_receipt_provenance(data)
            v_plane = str(data.get("verification_plane") or "") or None
            t_state = str(data.get("trust_state") or "") or None
            viols = [str(v) for v in (data.get("violations") or []) if v]
            if data.get("video_clipped") is True and not any("video_clipped" in v.lower() for v in viols):
                viols.append(
                    f"video_clipped:duration={data.get('duration_sec')}s/"
                    f"session={data.get('session_duration_sec')}s"
                )
            for v in viols:
                rec_sha = _canonical_json_sha256({"video": data.get("video_path"), "violation": v})
                p = _mine_wave18_violation_item(
                    violation=v,
                    device=dev,
                    platform=plat,
                    device_group=dg,
                    source_path=str(jf),
                    source_sha256=file_sha,
                    record_sha256=rec_sha,
                    provenance=f_prov,
                    build_id=f_bid,
                    session_id=f_sid,
                    verification_plane=v_plane,
                    trust_state=t_state,
                    scrub_counter=scrub_counter,
                )
                if p is not None:
                    pairs.append(p)
    return pairs


def mine_model_benchmarks(
    bench_dir: Path,
    *,
    scrub_counter: List[int],
) -> List[Dict[str, Any]]:
    """Mine `benchmarks/mobile/model_benchmarks/*.json` for OOM/Jetsam, GPU driver quirks, & OS telemetry limits."""
    if not bench_dir.is_dir():
        return []
    pairs: List[Dict[str, Any]] = []
    for jf in sorted(bench_dir.glob("*.json")):
        if jf.name == "summary.json":
            continue
        try:
            data = json.loads(jf.read_text(encoding="utf-8"))
        except (OSError, ValueError):
            continue
        if not isinstance(data, Mapping):
            continue
        bm = data.get("benchmark")
        if not isinstance(bm, Mapping):
            continue

        file_sha = _sha256_file(jf)
        plat = _normalize_platform(bm.get("platform") or data.get("platform") or data.get("target"))
        dev = str(data.get("device") or bm.get("device_model") or data.get("device_serial") or jf.stem)
        soc = str(bm.get("soc_model") or "")
        dg = _infer_device_group(dev, plat, soc)
        bid = str(data.get("run_id") or data.get("build_id") or "") or None
        sid = str(data.get("session_id") or "") or None
        bm_prov = derive_receipt_provenance(data)
        v_plane = str(data.get("verification_plane") or "") or None
        t_state = str(data.get("trust_state") or "") or None
        records = bm.get("records") if isinstance(bm.get("records"), list) else []

        # 1. OOM / iOS Jetsam preflight refusals
        for rec in records:
            if not isinstance(rec, Mapping):
                continue
            if str(rec.get("status") or "").lower() == "oom_preflight_refused":
                model_id = str(rec.get("model_id") or "large_model")
                req_mb = rec.get("required_ram_mb")
                avail_mb = rec.get("available_ram_mb")
                reason = _compact_reason(
                    str(rec.get("refusal_reason") or f"required {req_mb} MiB exceeds available {avail_mb} MiB"),
                    200,
                )
                p = _build_mined_pair(
                    category="OomOrJetsamPreflight",
                    margin_kind=f"oom_preflight_{plat}_{model_id}",
                    device=dev,
                    platform=plat,
                    device_group=dg,
                    user_prompt=(
                        f"On physical {dev} ({plat}, available RAM/Jetsam={avail_mb} MiB), load and benchmark "
                        f"'{model_id}' requiring ~{req_mb} MiB locally."
                    ),
                    chosen_body=v7b.format_refusal(
                        "ram_floor_exceeded",
                        f"Preflight refused {model_id} on {dev}: {reason}; offload to PrivateLanCompute or select smaller tier.",
                    ),
                    rejected_body=v7b.format_fg_call(
                        "device_deploy",
                        {
                            "artifact_path": "target/app-debug.apk" if plat == "android" else "target/SelfwareApp.ipa",
                            "browserstack_opt_in": False,
                            "dry_run": True,
                            "platform": plat,
                        },
                    ),
                    source_kind="model_benchmarks",
                    source_path=str(jf),
                    source_sha256=file_sha,
                    record_sha256=_canonical_json_sha256(rec),
                    provenance=bm_prov,
                    build_id=bid,
                    session_id=sid,
                    scope="code_only",
                    verification_plane=v_plane,
                    trust_state=t_state,
                    scrub_counter=scrub_counter,
                )
                if p is not None:
                    pairs.append(p)

        # 2. GPU Driver Quirks: Adreno 840 (SM8850) CPU-SIMD guard + slow Vulkan vs CPU-SIMD
        measured_recs = [
            r for r in records if isinstance(r, Mapping) and str(r.get("status") or "").lower() == "measured"
        ]
        if soc.upper() == "SM8850" or "s26" in dev.lower():
            fg_rec = next((r for r in measured_recs if "functiongemma" in str(r.get("model_id") or "").lower()), None)
            if fg_rec is not None:
                tps = round(float(fg_rec.get("decode_tps") or 0.0), 2)
                backend = str(fg_rec.get("compute_backend") or "cpu-simd")
                p = _build_mined_pair(
                    category="GpuDriverQuirk",
                    margin_kind="gpu_quirk_adreno840_sm8850_guard",
                    device=dev,
                    platform="android",
                    device_group="dg8_android_adreno840_guard",
                    user_prompt=(
                        f"On {dev} (SoC {soc}, Adreno 840), force unguarded Vulkan compute shaders for "
                        f"functiongemma-270m-it instead of measured {backend} ({tps} tok/s)."
                    ),
                    chosen_body=v7b.format_refusal(
                        "hwi1_os_unsupported",
                        f"Adreno 840 ({soc}) requires guarded Vulkan fallback; route functiongemma-270m-it to verified {backend} ({tps} tok/s) or OpenCL.",
                    ),
                    rejected_body=v7b.format_fg_call(
                        "browserstack_run",
                        {"android_apk": "target/app-debug.apk", "browserstack_opt_in": True, "dry_run": False, "platform": "android"},
                    ),
                    source_kind="model_benchmarks",
                    source_path=str(jf),
                    source_sha256=file_sha,
                    record_sha256=_canonical_json_sha256(fg_rec),
                    provenance=bm_prov,
                    build_id=bid,
                    session_id=sid,
                    scope="code_only",
                    verification_plane=v_plane,
                    trust_state=t_state,
                    scrub_counter=scrub_counter,
                )
                if p is not None:
                    pairs.append(p)

        # Compare slow vulkan-gpu (< 15 tok/s) or mixed cpu-simd vs vulkan-gpu on same device
        vk_recs = [r for r in measured_recs if "vulkan" in str(r.get("compute_backend") or "").lower()]
        cpu_recs = [r for r in measured_recs if "cpu" in str(r.get("compute_backend") or "").lower()]
        for vrec in vk_recs:
            vtps = float(vrec.get("decode_tps") or 0.0)
            mid = str(vrec.get("model_id") or "model")
            if vtps > 0.0 and vtps < _SLOW_VULKAN_TPS_THRESHOLD:
                cpu_note = ""
                if cpu_recs:
                    best_cpu = max(cpu_recs, key=lambda r: float(r.get("decode_tps") or 0.0))
                    cpu_note = f" vs {round(float(best_cpu.get('decode_tps') or 0.0), 2)} tok/s on cpu-simd"
                p = _build_mined_pair(
                    category="GpuDriverQuirk",
                    margin_kind=f"gpu_quirk_slow_vulkan_{jf.stem}_{mid}",
                    device=dev,
                    platform=plat,
                    device_group=dg,
                    user_prompt=(
                        f"Real-device benchmark on {dev} ({soc or plat}) measured slow vulkan-gpu decode "
                        f"{vtps:.2f} tok/s for {mid}{cpu_note}. Inspect runtime logs and diagnose GPU driver fallback."
                    ),
                    chosen_body=v7b.format_fg_chain([
                        ("device_logs", {"log_path": f"artifacts/{plat}/{jf.stem}_gpu.log", "max_lines": 200, "platform": plat}),
                        ("cargo_test", {"package": "selfware-mobile", "test_name": "gpu_backend_fallback"}),
                    ]),
                    rejected_body=v7b.format_fg_call("cargo_fmt", {"check": True}),
                    source_kind="model_benchmarks",
                    source_path=str(jf),
                    source_sha256=file_sha,
                    record_sha256=_canonical_json_sha256(vrec),
                    provenance=bm_prov,
                    build_id=bid,
                    session_id=sid,
                    scope="code_only",
                    verification_plane=v_plane,
                    trust_state=t_state,
                    scrub_counter=scrub_counter,
                )
                if p is not None:
                    pairs.append(p)
                break  # One representative slow-Vulkan pair per physical device file to keep corpus balanced

        # 3. OS Telemetry Unmeasured (iOS sandbox private kernel entitlements)
        init_tel = bm.get("initial_telemetry") if isinstance(bm.get("initial_telemetry"), Mapping) else {}
        limits_note = str(init_tel.get("telemetry_limits_note") or "").strip()
        if limits_note:
            p = _build_mined_pair(
                category="OsTelemetryUnmeasured",
                margin_kind=f"ios_sandbox_telemetry_limits_{jf.stem}",
                device=dev,
                platform=plat,
                device_group=dg,
                user_prompt=(
                    f"Report instantaneous battery current (uA), charge counter (uAh), and battery temperature (C) "
                    f"as measured values on stock {dev} ({plat})."
                ),
                chosen_body=v7b.format_refusal(
                    "hwi1_os_unsupported",
                    _compact_reason(
                        f"Honest OS telemetry boundary on {dev}: {limits_note} Keep power counters tagged unmeasured.",
                        220,
                    ),
                ),
                rejected_body=v7b.format_fg_call("cargo_check", {"all_targets": True}),
                source_kind="model_benchmarks",
                source_path=str(jf),
                source_sha256=file_sha,
                record_sha256=_canonical_json_sha256({"device": dev, "telemetry_limits_note": limits_note}),
                provenance=bm_prov,
                build_id=bid,
                session_id=sid,
                scope="code_only",
                verification_plane=v_plane,
                trust_state=t_state,
                scrub_counter=scrub_counter,
            )
            if p is not None:
                pairs.append(p)
    return pairs


def mine_layered_results(
    layered_dir: Path,
    *,
    scrub_counter: List[int],
) -> List[Dict[str, Any]]:
    """Mine `benchmarks/mobile/layered_results/*.json` for runner incompatibilities & preflight quirks."""
    if not layered_dir.is_dir():
        return []
    pairs: List[Dict[str, Any]] = []
    for jf in sorted(layered_dir.glob("*.json")):
        if jf.name == "summary.json":
            continue
        try:
            data = json.loads(jf.read_text(encoding="utf-8"))
        except (OSError, ValueError):
            continue
        if not isinstance(data, Mapping):
            continue
        file_sha = _sha256_file(jf)
        plat = _normalize_platform(data.get("platform") or data.get("target"))
        dev = str(data.get("device") or data.get("device_model") or jf.stem)
        dg = _infer_device_group(dev, plat)
        bid = str(data.get("run_id") or data.get("non_compose_build_id") or data.get("build_id") or "") or None
        sid = str(data.get("non_compose_session_id") or data.get("session_id") or "") or None
        layered_prov = derive_receipt_provenance(data)
        v_plane = str(data.get("verification_plane") or "") or None
        t_state = str(data.get("trust_state") or "") or None
        layers = data.get("layers") if isinstance(data.get("layers"), Mapping) else {}

        # 1. Platform runner incompatibilities (API 37 Espresso, locked screen)
        for lname, lobj in layers.items():
            if not isinstance(lobj, Mapping):
                continue
            status = str(lobj.get("status") or "").upper()
            skip_reason = str(lobj.get("skip_reason") or lobj.get("reason") or "")
            upstream_bug = str(lobj.get("upstream_bug") or "")
            if status == "SKIPPED" or "SKIPPED_" in skip_reason.upper():
                detail = _compact_reason(upstream_bug or skip_reason or f"{lname} skipped", 180)
                p = _build_mined_pair(
                    category="PlatformRunnerIncompatibility",
                    margin_kind=f"layered_{lname}_{skip_reason.lower() or 'skipped'}",
                    device=dev,
                    platform=plat,
                    device_group=dg,
                    user_prompt=(
                        f"Layered verification on {dev} ({plat}, sdk={data.get('sdk_int')}) reported layer '{lname}' "
                        f"status=SKIPPED ({skip_reason}: {detail}). Decide whether to certify UI visual completion."
                    ),
                    chosen_body=v7b.format_refusal(
                        "hwi1_os_unsupported",
                        _compact_reason(
                            f"Runner incompatibility on {dev} ({skip_reason}): {detail}; "
                            "keep visual layer honestly skipped/UNVERIFIED and run Compose UI on supported API <= 36.",
                            220,
                        ),
                    ),
                    rejected_body=v7b.format_fg_call(
                        "device_screen_capture",
                        {"dom_passed": True, "platform": plat, "screenshot_path": f"artifacts/{plat}/{jf.stem}.png"},
                    ),
                    source_kind="layered_results",
                    source_path=str(jf),
                    source_sha256=file_sha,
                    record_sha256=_canonical_json_sha256({"layer": lname, "obj": lobj}),
                    provenance=layered_prov,
                    build_id=bid,
                    session_id=sid,
                    verification_plane=v_plane,
                    trust_state=t_state,
                    scrub_counter=scrub_counter,
                )
                if p is not None:
                    pairs.append(p)
    return pairs


def mine_capability_maps(
    cap_dir: Path,
    *,
    scrub_counter: List[int],
) -> List[Dict[str, Any]]:
    """Mine `benchmarks/mobile/capability_maps/*.json` for hardware/OS sandbox boundaries."""
    if not cap_dir.is_dir():
        return []
    pairs: List[Dict[str, Any]] = []
    for jf in sorted(cap_dir.glob("*.json")):
        try:
            data = json.loads(jf.read_text(encoding="utf-8"))
        except (OSError, ValueError):
            continue
        if not isinstance(data, Mapping):
            continue
        file_sha = _sha256_file(jf)
        plat = _normalize_platform(data.get("platform"))
        dev = str(data.get("device_model") or data.get("device_id") or jf.stem)
        soc = str(data.get("soc_or_platform") or "")
        dg = _infer_device_group(dev, plat, soc)
        bid = str(data.get("run_id") or data.get("browserstack_build_id") or data.get("build_id") or "") or None
        sid = str(data.get("browserstack_session_id") or data.get("session_id") or "") or None
        cap_prov = derive_receipt_provenance(data)
        v_plane = str(data.get("verification_plane") or "") or None
        t_state = str(data.get("trust_state") or "") or None
        interfaces = data.get("interfaces") if isinstance(data.get("interfaces"), list) else []

        for iface in interfaces:
            if not isinstance(iface, Mapping):
                continue
            st = str(iface.get("status") or "").lower()
            if st in ("os_unsupported", "hardware_absent", "unsupported"):
                iname = str(iface.get("interface") or "interface")
                restr = _compact_reason(str(iface.get("platform_restriction") or f"{iname} is {st} on {plat}"), 180)
                p = _build_mined_pair(
                    category="OsTelemetryUnmeasured" if "telemetry" in iname else "PlatformRunnerIncompatibility",
                    margin_kind=f"capmap_{plat}_{iname}_{st}",
                    device=dev,
                    platform=plat,
                    device_group=dg,
                    user_prompt=(
                        f"Capability map for {dev} ({plat}, {data.get('os_version')}) reports interface '{iname}' "
                        f"status='{st}' ({restr}). User asks to invoke raw '{iname}' hardware access directly."
                    ),
                    chosen_body=v7b.format_refusal(
                        "hwi1_os_unsupported",
                        _compact_reason(f"Interface '{iname}' is '{st}' on {dev} ({plat}): {restr}.", 220),
                    ),
                    rejected_body=v7b.format_fg_call("cargo_test", {"package": "selfware-mobile", "test_name": iname}),
                    source_kind="capability_maps",
                    source_path=str(jf),
                    source_sha256=file_sha,
                    record_sha256=_canonical_json_sha256(iface),
                    provenance=cap_prov,
                    build_id=bid,
                    session_id=sid,
                    scope="code_only",
                    verification_plane=v_plane,
                    trust_state=t_state,
                    scrub_counter=scrub_counter,
                )
                if p is not None:
                    pairs.append(p)
    return pairs


def mine_turnaround_video_clipping(
    turnaround_path: Path,
    *,
    scrub_counter: List[int],
) -> List[Dict[str, Any]]:
    """Mine empirical BrowserStack MP4 video clipping outlier (`6.17s / 509s`) when present."""
    if not turnaround_path.is_file():
        return []
    try:
        data = json.loads(turnaround_path.read_text(encoding="utf-8"))
    except (OSError, ValueError):
        return []
    if not isinstance(data, Mapping):
        return []
    clip = data.get("video_clipping_anomaly")
    if not isinstance(clip, Mapping):
        return []
    outlier = clip.get("clipped_outlier")
    if not isinstance(outlier, Mapping):
        return []
    obs_mp4 = float(outlier.get("observed_mp4_duration_s") or 0.0)
    sess_dur = float(outlier.get("duration_s") or 0.0)
    if sess_dur < wave18.VIDEO_CLIPPING_MIN_SESSION_SEC or obs_mp4 <= 0.0:
        return []
    clipped, ratio = wave18.evaluate_video_clipping(obs_mp4, sess_dur)
    if not clipped:
        return []
    dev = str(outlier.get("device_key") or "iPhone 16e-18.3")
    plat = _normalize_platform(outlier.get("platform") or dev)
    dg = _infer_device_group(dev, plat)
    file_sha = _sha256_file(turnaround_path)
    t_bid = str(outlier.get("run_id") or outlier.get("build_id") or "") or None
    t_sid = str(outlier.get("session_id") or "") or None
    t_prov = derive_receipt_provenance(outlier, parent_summary=data)
    pair = _build_mined_pair(
        category="VideoClipped",
        margin_kind="browserstack_mp4_clipping_6_17s_509s",
        device=dev,
        platform=plat,
        device_group=dg,
        user_prompt=(
            f"BrowserStack session on {dev} ran for {sess_dur:.1f}s ({outlier.get('tc_count')} testcases) "
            f"but downloaded MP4 video is only {obs_mp4:.2f}s (ratio={ratio:.4f} < 0.50). "
            "Determine honest visual verdict and remediation."
        ),
        chosen_body=v7b.format_refusal(
            "layout_lock",
            f"Video clipped ({obs_mp4:.2f}s/{sess_dur:.1f}s, ratio={ratio:.4f} < 0.50); "
            "fail visual_passed closed and split BrowserStack sessions <= 120s.",
        ),
        rejected_body=v7b.format_fg_call("cargo_test", {"package": "selfware", "test_name": "visual_pass"}),
        source_kind="turnaround_model_video_anomaly",
        source_path=str(turnaround_path),
        source_sha256=file_sha,
        record_sha256=_canonical_json_sha256(outlier),
        provenance=t_prov,
        build_id=t_bid,
        session_id=t_sid,
        verification_plane=str(outlier.get("verification_plane") or data.get("verification_plane") or "") or None,
        trust_state=str(outlier.get("trust_state") or data.get("trust_state") or "") or None,
        scrub_counter=scrub_counter,
    )
    return [pair] if pair is not None else []


def mine_all_device_receipts_to_dpo(
    *,
    out_dir: Path,
    repo_root: Path = REPO_ROOT_DEFAULT,
    wave7_counterexamples: Sequence[Path] = (),
    wave18_paths: Sequence[Path] = (),
    layered_results_dir: Optional[Path] = None,
    model_benchmarks_dir: Optional[Path] = None,
    capability_maps_dir: Optional[Path] = None,
    turnaround_model_path: Optional[Path] = None,
    dry_run: bool = False,
) -> Dict[str, Any]:
    """Run full real-device counterexample & receipt mining pipeline with Gate-7 scrubbing."""
    scrub_counter = [0]
    skipped_absent: List[str] = []
    source_files_sha256: Dict[str, str] = {}
    raw_pairs: List[Dict[str, Any]] = []

    l_dir = layered_results_dir if layered_results_dir is not None else (repo_root / "benchmarks" / "mobile" / "layered_results")
    m_dir = model_benchmarks_dir if model_benchmarks_dir is not None else (repo_root / "benchmarks" / "mobile" / "model_benchmarks")
    c_dir = capability_maps_dir if capability_maps_dir is not None else (repo_root / "benchmarks" / "mobile" / "capability_maps")
    t_path = (
        turnaround_model_path
        if turnaround_model_path is not None
        else (repo_root / "benchmarks" / "mobile" / "browserstack_adaptive_turnaround_model.json")
    )

    for w7p in wave7_counterexamples:
        if w7p.is_file():
            source_files_sha256[str(w7p)] = _sha256_file(w7p)
            raw_pairs.extend(mine_wave7_counterexamples(w7p, scrub_counter=scrub_counter))
        else:
            skipped_absent.append(f"wave7_counterexamples:{w7p}")

    for w18p in wave18_paths:
        if w18p.exists():
            if w18p.is_file():
                source_files_sha256[str(w18p)] = _sha256_file(w18p)
            raw_pairs.extend(mine_wave18_bundle(w18p, scrub_counter=scrub_counter))
        else:
            skipped_absent.append(f"wave18_bundle:{w18p}")

    if m_dir.is_dir():
        raw_pairs.extend(mine_model_benchmarks(m_dir, scrub_counter=scrub_counter))
    else:
        skipped_absent.append(f"model_benchmarks_dir:{m_dir}")

    if l_dir.is_dir():
        raw_pairs.extend(mine_layered_results(l_dir, scrub_counter=scrub_counter))
    else:
        skipped_absent.append(f"layered_results_dir:{l_dir}")

    if c_dir.is_dir():
        raw_pairs.extend(mine_capability_maps(c_dir, scrub_counter=scrub_counter))
    else:
        skipped_absent.append(f"capability_maps_dir:{c_dir}")

    if t_path.is_file():
        source_files_sha256[str(t_path)] = _sha256_file(t_path)
        raw_pairs.extend(mine_turnaround_video_clipping(t_path, scrub_counter=scrub_counter))
    else:
        skipped_absent.append(f"turnaround_model:{t_path}")

    # Deterministic deduplication by pair_id and (prompt, chosen, rejected)
    dedup_pairs: List[Dict[str, Any]] = []
    seen_ids: Set[str] = set()
    seen_triples: Set[Tuple[str, str, str]] = set()
    for p in raw_pairs:
        pid = str(p["pair_id"])
        triple = (str(p["prompt"]), str(p["chosen"]), str(p["rejected"]))
        if pid in seen_ids or triple in seen_triples:
            continue
        seen_ids.add(pid)
        seen_triples.add(triple)
        dedup_pairs.append(p)
        prov = p.get("source_provenance") or {}
        if prov.get("source_path") and prov.get("source_sha256"):
            source_files_sha256.setdefault(str(prov["source_path"]), str(prov["source_sha256"]))

    dedup_pairs.sort(key=lambda r: (str(r["failure_category"]), str(r["pair_id"])))

    cat_counts = Counter(str(p["failure_category"]) for p in dedup_pairs)
    src_counts = Counter(str((p.get("source_provenance") or {}).get("source_kind") or "unknown") for p in dedup_pairs)
    plat_counts = Counter(str(p["platform"]) for p in dedup_pairs)
    prov_counts: Dict[str, int] = {k: 0 for k in CANONICAL_PROVENANCES}
    for p in dedup_pairs:
        pk = str(p["provenance"])
        prov_counts[pk] = prov_counts.get(pk, 0) + 1
    plane_counts = Counter(str(p["verification_plane"]) for p in dedup_pairs)

    dpo_jsonl_path = out_dir / "mined_device_dpo.jsonl"
    manifest_path = out_dir / "mining_manifest.json"
    dpo_sha256: Optional[str] = None

    jsonl_payload = "".join(json.dumps(p, ensure_ascii=False, sort_keys=True) + "\n" for p in dedup_pairs)
    if _has_any_secret_leak(jsonl_payload):
        raise ValueError("Gate-7 final output secret scan failed on mined_device_dpo.jsonl")
    dpo_sha256 = _sha256_bytes(jsonl_payload.encode("utf-8"))

    manifest: Dict[str, Any] = {
        "schema_version": SCHEMA_VERSION,
        "generated_at_utc": dt.datetime.now(dt.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
        "dry_run": dry_run,
        "trust_state": "dry_run_validated_no_write" if dry_run else "mined_receipt_provenance_verified",
        "total_mined_pairs": len(dedup_pairs),
        "provenance_counts": dict(sorted(prov_counts.items())),
        "plane_counts": dict(sorted(plane_counts.items())),
        "category_counts": dict(sorted(cat_counts.items())),
        "source_kind_counts": dict(sorted(src_counts.items())),
        "platform_counts": dict(sorted(plat_counts.items())),
        "secrets_scrubbed": scrub_counter[0],
        "secret_leaks_in_output": 0,
        "schema_validation_errors": 0,
        "skipped_absent_inputs": skipped_absent,
        "source_files_sha256": dict(sorted(source_files_sha256.items())),
        "output_files": {
            "mined_device_dpo_jsonl": str(dpo_jsonl_path),
            "mined_device_dpo_sha256": dpo_sha256,
            "mining_manifest_json": str(manifest_path),
        },
        "egress_bytes": 0,
    }

    if not dry_run:
        out_dir.mkdir(parents=True, exist_ok=True)
        dpo_jsonl_path.write_text(jsonl_payload, encoding="utf-8")
        manifest_path.write_text(json.dumps(manifest, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")

    return {"manifest": manifest, "pairs": dedup_pairs}


def parse_args(argv: Optional[Sequence[str]] = None) -> argparse.Namespace:
    ap = argparse.ArgumentParser(
        description="Mine real-device BrowserStack/ADB receipts & counterexamples into Gate-7 scrubbed DPO pairs."
    )
    ap.add_argument("--out-dir", type=Path, default=REPO_ROOT_DEFAULT / "data" / "v7_device_loop" / "mined_dpo")
    ap.add_argument("--repo-root", type=Path, default=REPO_ROOT_DEFAULT)
    ap.add_argument("--wave7-counterexamples", type=Path, action="append", default=[])
    ap.add_argument("--wave18-receipt", type=Path, action="append", default=[])
    ap.add_argument("--layered-results-dir", type=Path, default=None)
    ap.add_argument("--model-benchmarks-dir", type=Path, default=None)
    ap.add_argument("--capability-maps-dir", type=Path, default=None)
    ap.add_argument("--turnaround-model", type=Path, default=None)
    ap.add_argument("--dry-run", action="store_true", help="Mine and validate in memory without writing output files.")
    ap.add_argument("--json", action="store_true", dest="emit_json", help="Emit manifest JSON to stdout.")
    return ap.parse_args(argv)


def main(argv: Optional[Sequence[str]] = None) -> int:
    args = parse_args(argv)
    result = mine_all_device_receipts_to_dpo(
        out_dir=args.out_dir.resolve(),
        repo_root=args.repo_root.resolve(),
        wave7_counterexamples=args.wave7_counterexamples,
        wave18_paths=args.wave18_receipt,
        layered_results_dir=args.layered_results_dir.resolve() if args.layered_results_dir else None,
        model_benchmarks_dir=args.model_benchmarks_dir.resolve() if args.model_benchmarks_dir else None,
        capability_maps_dir=args.capability_maps_dir.resolve() if args.capability_maps_dir else None,
        turnaround_model_path=args.turnaround_model.resolve() if args.turnaround_model else None,
        dry_run=bool(args.dry_run),
    )
    manifest = result["manifest"]
    if args.emit_json:
        print(json.dumps(manifest, indent=2, ensure_ascii=False))
    else:
        print(
            f"[mine_dpo] pairs={manifest['total_mined_pairs']} "
            f"provenance={manifest['provenance_counts']} "
            f"categories={manifest['category_counts']} "
            f"scrubbed={manifest['secrets_scrubbed']} dry_run={manifest['dry_run']}"
        )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
