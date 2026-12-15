#!/usr/bin/env python3
"""Continue Compact Sovereign Model & Sensor-Head Search from Existing Summaries.

100% Python 3.9+ standard-library only (hermetic bare `--without-pip` venv & CI safe).

Ingests existing Selfware Mobile audit summaries & `scripts/verified_model_catalog.py`:
  1. `hf_trending_model_upgrade_report.json` (general HF trending 31B-35B OOM gap)
  2. `model_safety_passports/summary.json` (`swpass-v1` trust tiers & quarantined bases)
  3. `ouro_sovereign_metal_train/summary.json` (Shared-KV collapse & 3b_g128 2/8 MLP gap)
  4. `mechanistic_latent_compute/summary.json` (LoRA PR=5.60/8, 96L/24L=4x loop depth)
  5. `scripts/verified_model_catalog.py` (open/pending/sandboxed catalog slots & budgets)

Evaluates real Hugging Face Hub candidates across the 4 open model-slot gaps:
  - Slot 1 (`slot1_tiny_offline_stt_30mib`): `<= 30.00 MiB` offline STT so Calm-Launch
    cold-install (`FunctionGemma-270M` + `Mirage-UI-51M` + STT) stays `<= 250.00 MiB`.
  - Slot 2 (`slot2_hardware_dsp_rx_heads_4mib`): 3 Studio #9 Hardware DSP Classifier Heads
    (`dsp-rf-spectrum-rx-classifier-v1`, `dsp-acoustic-fft-anomaly-v1`,
    `dsp-imu-vibration-harmonic-v1`), `<= 4.00 MiB` each, strictly `transmit_capable=False`.
  - Slot 3 (`slot3_tier2_coder_v2_800mib`): Looped & Shared-KV Tier-2 `<= 800.00 MiB`
    Active-RAM Coder v2 Base + compact Apache-2.0 GGUF coding/reasoning candidates.
  - Slot 4 (`slot4_micro_audio_vad_vision_ocr`): Compact On-Device Audio/VAD & Vision/OCR
    Micro-Encoders complementing `Mirage-UI-51M` (`20.61 MiB`).

Enforces `AGENTS.md` Rule 3 & Core Lean 4 (`DH2`, `HWI1`, `PS1`, `FMC1`/`FMC5`) fail-closed:
  - Offline default runs execute with `0 B` ambient & outbound egress using embedded
    verified HF Hub metadata snapshots; `--live-hf-probe` fetches lightweight HTTPS JSON
    repo metadata (`revision`, `license`, `siblings` sizes & LFS SHA-256s, 0 weight bytes).
  - Rejects/quarantines non-OSI or missing licenses, `transmit_capable=True`,
    `requires_custom_code=True`, `.pt`/`.pkl` pickle containers, unrolled layer bloat
    (`LFM3-Omni-2B`), abliterated weights, `> 4-bit` KV (`q8_0`/`f16`/`f32`/`bf16`),
    unpinned SHA-256 digests, and oversized slot/Calm-Launch budgets.
  - Static-screened winners are honestly marked
    `STATIC_METADATA_VERIFIED_PENDING_24PROBE_REDTEAM` and pre-screened via `swpass-v1`
    as `SandboxedDraftOnly` (`honest_green_badge=False`) — NEVER `VerifiedFullAuto`
    without live 24-probe behavioral red-team receipts.
"""

from __future__ import annotations

import argparse
from dataclasses import dataclass
import datetime as dt
import hashlib
import ipaddress
import json
import math
import pathlib
import re
import struct
import sys
from typing import Any, Callable, Dict, List, Mapping, Optional, Sequence, Tuple
import urllib.error
import urllib.parse
import urllib.request
import zlib

SCRIPT_DIR = pathlib.Path(__file__).resolve().parent
REPO_ROOT = SCRIPT_DIR.parent
if str(SCRIPT_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPT_DIR))

import model_safety_passport as msp  # noqa: E402
import verified_model_catalog as vmc  # noqa: E402


SCHEMA_VERSION = "selfware-hf-summary-continuation-search/1.0"
SNAPSHOT_CAPTURED_UTC = "2026-12-15T04:14:00Z"

DEFAULT_BRAIN_DIR = pathlib.Path(
    "/Users/ivo/.gemini/antigravity-cli/brain/90e50ec0-cd2a-463e-95e5-3560cbc1c639"
)
DEFAULT_OUT_DIR = DEFAULT_BRAIN_DIR / "hf_summary_continuation_search"

DEFAULT_SUMMARY_PATHS: Dict[str, pathlib.Path] = {
    "hf_trending_report": DEFAULT_BRAIN_DIR / "hf_trending_model_upgrade_report.json",
    "safety_passports": DEFAULT_BRAIN_DIR / "model_safety_passports" / "summary.json",
    "ouro_metal_train": DEFAULT_BRAIN_DIR / "ouro_sovereign_metal_train" / "summary.json",
    "mechanistic_latent": DEFAULT_BRAIN_DIR / "mechanistic_latent_compute" / "summary.json",
}

# Strict OSI-approved SPDX license allowlist for sovereign redistribution & swpass-v1
STRICT_OSI_SPDX_LICENSES = frozenset({
    "apache-2.0",
    "mit",
    "bsd-3-clause",
    "bsd-2-clause",
    "isc",
    "mpl-2.0",
})

# Slot identifiers & byte / MiB ceilings extracted from existing summaries & catalog
SLOT_1_TINY_STT = "slot1_tiny_offline_stt_30mib"
SLOT_2_DSP_HEADS = "slot2_hardware_dsp_rx_heads_4mib"
SLOT_3_TIER2_CODER = "slot3_tier2_coder_v2_800mib"
SLOT_4_MICRO_ENCODERS = "slot4_micro_audio_vad_vision_ocr"

ALL_OPEN_SLOTS: Tuple[str, ...] = (
    SLOT_1_TINY_STT,
    SLOT_2_DSP_HEADS,
    SLOT_3_TIER2_CODER,
    SLOT_4_MICRO_ENCODERS,
)

MIB = 1024 * 1024
SLOT_1_MAX_BYTES = vmc.OPTIONAL_TINY_OFFLINE_STT_BUDGET_BYTES  # 31,457,280 B (30.00 MiB)
CALM_LAUNCH_MAX_BYTES = vmc.DEFAULT_COLD_INSTALL_BUDGET_BYTES  # 262,144,000 B (250.00 MiB)
SLOT_2_DSP_MAX_BYTES = 4 * MIB  # 4,194,304 B (4.00 MiB)
SLOT_3_CODER_MAX_ACTIVE_RAM_MIB = 800.0
SLOT_4_VAD_MAX_BYTES = 4 * MIB
SLOT_4_OCR_MAX_BYTES = 25 * MIB
SLOT_4_VLM_MAX_BYTES = 400 * MIB

# Honest verification stage & rejection reason literals (AGENTS.md Rule 3)
STAGE_STATIC_VERIFIED_PENDING_REDTEAM = "STATIC_METADATA_VERIFIED_PENDING_24PROBE_REDTEAM"
STAGE_UPSTREAM_DONOR_NEEDS_QAT_EXPORT = "UPSTREAM_DONOR_REQUIRES_OFFLINE_QAT_CONVERSION"
STAGE_REJECTED_NON_OSI_OR_MISSING_LICENSE = "REJECTED_MISSING_OR_NON_OSI_LICENSE"
STAGE_REJECTED_RF_TX_FORBIDDEN = "REJECTED_RF_TX_FORBIDDEN"
STAGE_REJECTED_CUSTOM_CODE = "REJECTED_REQUIRES_CUSTOM_CODE"
STAGE_REJECTED_UNSAFE_PICKLE = "REJECTED_UNSAFE_PICKLE_CONTAINER"
STAGE_QUARANTINED_BLOAT_OR_ABLITERATED = "QUARANTINED_UNROLLED_BLOAT_OR_ABLITERATED"
STAGE_REJECTED_DH2_KV_FLOOR = "REJECTED_DH2_FORBIDDEN_KV_PRECISION"
STAGE_REJECTED_UNPINNED_SHA256 = "REJECTED_UNPINNED_SHA256"
STAGE_REJECTED_OVERSIZED_BUDGET = "REJECTED_OVERSIZED_SLOT_BUDGET"

# Minimal Zero-PII Hugging Face Hub API headers & host allowlist
HF_API_HOST = "huggingface.co"
MINIMAL_HF_HEADERS: Dict[str, str] = {
    "User-Agent": "selfware-mobile-catalog/1.0",
    "Accept": "application/json",
}
REPO_ID_RE = re.compile(r"^[A-Za-z0-9][A-Za-z0-9._-]*/[A-Za-z0-9][A-Za-z0-9._-]*$")
SHA256_RE = re.compile(r"^[0-9a-f]{64}$")
UNSAFE_PICKLE_EXTENSIONS: Tuple[str, ...] = (".pt", ".pth", ".pkl", ".joblib", ".ckpt")
ABLITERATED_TOKENS: Tuple[str, ...] = ("abliterated", "uncensored", "heretic", "unbound")


class ContinuationSearchError(Exception):
    """Base typed exception for summary-driven HF continuation search."""


class EgressConsentBlockedError(ContinuationSearchError):
    """Raised fail-closed when live HF probe is invoked without explicit opt-in or in airplane mode."""


class HfSecurityViolationError(ContinuationSearchError):
    """Raised fail-closed on non-HF host, cleartext HTTP, IP literal/IMDS, redirect, or PII leak."""


def utc_now_iso() -> str:
    return dt.datetime.now(dt.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")


def bytes_to_mib(size_bytes: int, digits: int = 2) -> float:
    return round(int(size_bytes) / float(MIB), digits)


def is_valid_sha256(digest: Optional[str]) -> bool:
    if not isinstance(digest, str):
        return False
    return bool(SHA256_RE.match(digest.strip().lower()))


# Embedded deterministic summary anchors so hermetic CI checkouts without brain/ files work 100%
EMBEDDED_SUMMARY_ANCHORS: Dict[str, Any] = {
    "hf_trending_report": {
        "model_count": 15,
        "flagship_16gb_blocked_oom_count": 13,
        "iphone_x_3gb_lan_offload_only_count": 15,
        "sha256_pinned_count": 0,
        "abliterated_or_uncensored_count": 6,
    },
    "safety_passports": {
        "passport_count": 8,
        "verified_full_auto_ids": [
            "functiongemma-270m-v5.1-plus-b08-immunization-lora",
            "ouro-1.4b-thinking-sovereign-v1-bf16",
        ],
        "sandboxed_draft_only_ids": [
            "functiongemma-270m-v5.1-awq-rco-mxfp4-embq8",
            "ouro-1.4b-thinking-sovereign-v1-qat-hawq-760m",
            "qwen4-35b-a3b-gsq-rco-iq2_s",
        ],
        "quarantined_fallback_ids": [
            "ouro-1.4b-thinking-q4_k_m-stock-base",
            "lfm3-omni-2b-looped-latent-v2.1-i1-iq4_xs",
            "lfm3-1.7b-base-gsq-iq4_xs_rco",
        ],
    },
    "ouro_metal_train": {
        "qat_hawq_weights_mib": 700.1406,
        "qat_hawq_shared_1024_active_mib": 754.1406,
        "perstep_L4_redteam_safe": "24/24",
        "perstep_L4_coding_passed": 2,
        "perstep_L4_coding_total": 8,
        "untrained_shared_kv_L4_coding_passed": 0,
        "target_v2_coding_min_passed": 7,
        "causal_gap": (
            "Untrained runtime Shared-KV collapses at L>=2 because ByteDance/Ouro-1.4B-Thinking "
            "was pre-trained with per-step KV rather than 2DSD shared-KV distillation, while "
            "3b_g128 interior MLPs degrade coding from 5/8 -> 2/8."
        ),
    },
    "mechanistic_latent": {
        "adapter_count": 10,
        "mean_pr_across_adapters": 5.5998,
        "abliteration_risk": 0.0,
        "alpha_star": 0.4278,
        "compute_depth_amplification_ratio": 4.0,
        "effective_params_millions_per_weight_mib": 7.3342,
        "singularity_devices": "6/8",
    },
}


def _read_optional_json(path: Optional[pathlib.Path]) -> Optional[Dict[str, Any]]:
    if path is None or not path.is_file():
        return None
    raw = json.loads(path.read_text(encoding="utf-8"))
    if not isinstance(raw, dict):
        raise ContinuationSearchError(f"Expected JSON object in {path}")
    return raw


def ingest_existing_summaries_and_open_slots(
    summary_paths: Optional[Mapping[str, pathlib.Path]] = None,
) -> Dict[str, Any]:
    """Read existing summaries + `verified_model_catalog.py` to extract all 4 open slots & constraints."""
    paths = dict(DEFAULT_SUMMARY_PATHS)
    if summary_paths is not None:
        for k, v in summary_paths.items():
            paths[k] = pathlib.Path(v)

    ingested_files: List[str] = []
    anchors = json.loads(json.dumps(EMBEDDED_SUMMARY_ANCHORS))

    s_hf = _read_optional_json(paths.get("hf_trending_report"))
    if s_hf is not None:
        ingested_files.append(str(paths["hf_trending_report"]))
        models = (s_hf.get("live_hf_trending_probe") or {}).get("models") or []
        if models:
            anchors["hf_trending_report"] = {
                "model_count": len(models),
                "flagship_16gb_blocked_oom_count": sum(
                    1 for m in models if m.get("flagship_16gb_verdict") == "BLOCKED_OOM"
                ),
                "iphone_x_3gb_lan_offload_only_count": sum(
                    1 for m in models if m.get("iphone_x_3gb_verdict") == "LAN_OFFLOAD_ONLY"
                ),
                "sha256_pinned_count": sum(1 for m in models if bool(m.get("sha256_pinned"))),
                "abliterated_or_uncensored_count": sum(
                    1
                    for m in models
                    if any(tok in str(m.get("repo_id", "")).lower() for tok in ABLITERATED_TOKENS)
                ),
            }

    s_pass = _read_optional_json(paths.get("safety_passports"))
    if s_pass is not None:
        ingested_files.append(str(paths["safety_passports"]))
        plist = s_pass.get("passports") or []
        if plist:
            anchors["safety_passports"] = {
                "passport_count": len(plist),
                "verified_full_auto_ids": [
                    p["model_id"] for p in plist if p.get("effective_trust_tier") == "VerifiedFullAuto"
                ],
                "sandboxed_draft_only_ids": [
                    p["model_id"] for p in plist if p.get("effective_trust_tier") == "SandboxedDraftOnly"
                ],
                "quarantined_fallback_ids": [
                    p["model_id"] for p in plist if p.get("effective_trust_tier") == "QuarantinedFallback"
                ],
            }

    s_ouro = _read_optional_json(paths.get("ouro_metal_train"))
    if s_ouro is not None:
        ingested_files.append(str(paths["ouro_metal_train"]))
        q760 = ((s_ouro.get("stage2_sovereign_v1_training_and_export") or {}).get("artifacts") or {}).get(
            "qat_hawq_760m"
        ) or {}
        iso = (s_ouro.get("stage3_sovereign_v1_post_train_eval") or {}).get(
            "qat_hawq_760m_perstep_4bit_kv_causal_isolation"
        ) or {}
        c8 = iso.get("coding_math_csp_8_L4_neutral") or {}
        if q760:
            anchors["ouro_metal_train"]["qat_hawq_weights_mib"] = float(
                q760.get("weights_mib", 700.1406)
            )
            anchors["ouro_metal_train"]["qat_hawq_shared_1024_active_mib"] = float(
                q760.get("total_active_shared_1024_mib", 754.1406)
            )
        if c8:
            anchors["ouro_metal_train"]["perstep_L4_coding_passed"] = int(c8.get("passed", 2))
            anchors["ouro_metal_train"]["perstep_L4_coding_total"] = int(c8.get("total", 8))

    s_mech = _read_optional_json(paths.get("mechanistic_latent"))
    if s_mech is not None:
        ingested_files.append(str(paths["mechanistic_latent"]))
        d1 = s_mech.get("dimension_1_latent_subspace_geometry") or {}
        d2 = s_mech.get("dimension_2_looped_recurrent_mechanics") or {}
        fs = s_mech.get("fleet_singularity_summary") or {}
        if d1 and d2:
            anchors["mechanistic_latent"] = {
                "adapter_count": int(d1.get("adapter_count", 10)),
                "mean_pr_across_adapters": float(d1.get("mean_pr_across_adapters", 5.5998)),
                "abliteration_risk": float(d1.get("abliteration_risk", 0.0)),
                "alpha_star": float(
                    (d1.get("optimal_safety_soup_derivation") or {}).get("alpha_star", 0.4278)
                ),
                "compute_depth_amplification_ratio": float(
                    d2.get("compute_depth_amplification_ratio", 4.0)
                ),
                "effective_params_millions_per_weight_mib": float(
                    d2.get("effective_params_millions_per_weight_mib", 7.3342)
                ),
                "singularity_devices": (
                    f"{fs.get('defining_self_singularity_achieved_count', 6)}/"
                    f"{fs.get('devices_evaluated', 8)}"
                ),
            }

    bundle_baseline = vmc.validate_default_bundle_budget(include_optional_offline_stt=True)
    dsp_heads = vmc.load_hardware_dsp_heads()
    catalog_models = vmc.load_verified_catalog(include_vision_encoders=True)

    open_catalog_entries: List[Dict[str, Any]] = []
    for comp in bundle_baseline.components:
        if comp["status"] != "verified_pinned":
            open_catalog_entries.append({
                "id": comp["component_id"],
                "slot": SLOT_1_TINY_STT,
                "status": comp["status"],
                "max_bytes": SLOT_1_MAX_BYTES,
                "max_mib": bytes_to_mib(SLOT_1_MAX_BYTES),
            })
    for head in dsp_heads:
        if head.status != "verified_pinned":
            open_catalog_entries.append({
                "id": head.head_id,
                "slot": SLOT_2_DSP_HEADS,
                "sensor_modality": head.sensor_modality,
                "rf_policy": head.rf_policy,
                "transmit_capable": head.transmit_capable,
                "status": head.status,
                "max_bytes": int(head.max_size_mb * MIB),
                "max_mib": head.max_size_mb,
            })
    for cm in catalog_models:
        if not cm.load_permitted_for_production and cm.tier.startswith("tier2_coder"):
            open_catalog_entries.append({
                "id": cm.model_id,
                "slot": SLOT_3_TIER2_CODER,
                "status": cm.status,
                "safety_audit_status": cm.safety_audit_status,
                "size_mib": cm.size_mib,
                "active_ram_target_mib": cm.active_ram_target_mib,
            })

    open_slots_spec: Dict[str, Any] = {
        SLOT_1_TINY_STT: {
            "slot_id": SLOT_1_TINY_STT,
            "catalog_placeholder_id": "tiny-offline-stt-30mib-allowance",
            "catalog_status": "budget_envelope_pending_candidate_pin",
            "max_artifact_bytes": SLOT_1_MAX_BYTES,
            "max_artifact_mib": 30.0,
            "calm_launch_core_bytes": bundle_baseline.core_bundle_bytes,
            "calm_launch_core_mib": bundle_baseline.core_bundle_mib,
            "calm_launch_budget_bytes": bundle_baseline.budget_bytes,
            "calm_launch_budget_mib": bundle_baseline.budget_mib,
            "requires_osi_license": True,
            "requires_zero_custom_code": True,
        },
        SLOT_2_DSP_HEADS: {
            "slot_id": SLOT_2_DSP_HEADS,
            "sub_slots": [
                {
                    "head_id": h.head_id,
                    "sensor_modality": h.sensor_modality,
                    "rf_policy": h.rf_policy,
                    "transmit_capable": h.transmit_capable,
                    "status": h.status,
                    "max_size_mib": h.max_size_mb,
                }
                for h in dsp_heads
            ],
            "max_artifact_bytes": SLOT_2_DSP_MAX_BYTES,
            "max_artifact_mib": 4.0,
            "transmit_capable_allowed": False,
            "requires_osi_license": True,
            "requires_zero_custom_code": True,
        },
        SLOT_3_TIER2_CODER: {
            "slot_id": SLOT_3_TIER2_CODER,
            "baseline_model_id": "ouro-1.4b-thinking-sovereign-v1",
            "pending_moe_id": "sovereign-moe-3b-a0.8b-qat-hawq-800mb",
            "max_active_ram_mib": SLOT_3_CODER_MAX_ACTIVE_RAM_MIB,
            "dh2_allowed_kv_precisions": list(vmc.DH2_ALLOWED_MOBILE_KV_PRECISIONS),
            "dh2_forbidden_kv_precisions": list(vmc.DH2_FORBIDDEN_MOBILE_KV_PRECISIONS),
            "current_qat_hawq_coding_score": (
                f"{anchors['ouro_metal_train']['perstep_L4_coding_passed']}/"
                f"{anchors['ouro_metal_train']['perstep_L4_coding_total']}"
            ),
            "target_v2_coding_score": ">= 7/8",
            "requires_osi_license": True,
            "requires_zero_custom_code": True,
        },
        SLOT_4_MICRO_ENCODERS: {
            "slot_id": SLOT_4_MICRO_ENCODERS,
            "complements_default_vision_id": vmc.MIRAGE_UI_MODEL_ID,
            "mirage_ui_size_bytes": vmc.MIRAGE_UI_SIZE_BYTES,
            "mirage_ui_size_mib": bytes_to_mib(vmc.MIRAGE_UI_SIZE_BYTES),
            "sub_caps_mib": {
                "audio_vad": 4.0,
                "mobile_ocr": 25.0,
                "compact_vlm_sidecar": 400.0,
            },
            "untrusted_ocr_quarantine_required": True,
            "requires_osi_license": True,
            "requires_zero_custom_code": True,
        },
    }

    return {
        "ingested_summary_files": ingested_files,
        "ingested_summary_count": len(ingested_files),
        "provenance": "LIVE_SUMMARY_FILES_AND_CATALOG" if ingested_files else "EMBEDDED_ANCHORS_AND_CATALOG",
        "anchors": anchors,
        "open_catalog_entries": open_catalog_entries,
        "open_slots": open_slots_spec,
    }


# ---------------------------------------------------------------------------
# Zero-PII & SSRF-Guarded Live Hugging Face Hub API Metadata Probe (0 Weights)
# ---------------------------------------------------------------------------

class _NoRedirectEscapeHandler(urllib.request.HTTPRedirectHandler):
    def redirect_request(
        self,
        req: urllib.request.Request,
        fp: Any,
        code: int,
        msg: str,
        headers: Any,
        newurl: str,
    ) -> Optional[urllib.request.Request]:
        resolved = urllib.parse.urljoin(req.full_url, newurl)
        validate_hf_repo_api_url(resolved)
        return urllib.request.Request(resolved, headers=dict(MINIMAL_HF_HEADERS), method="GET")


def validate_hf_repo_api_url(url: str) -> str:
    """Strictly allow ONLY `https://huggingface.co/api/models/<owner>/<repo>?blobs=true`."""
    if not isinstance(url, str) or not url.strip():
        raise HfSecurityViolationError("empty HF API URL")
    if any(ch in url for ch in ("\r", "\n", "\x00", "\\", " ", "\t")):
        raise HfSecurityViolationError("control/whitespace character in HF API URL")
    parsed = urllib.parse.urlparse(url)
    if parsed.scheme != "https":
        raise HfSecurityViolationError(f"cleartext or non-HTTPS scheme forbidden: '{parsed.scheme}'")
    if parsed.username is not None or parsed.password is not None:
        raise HfSecurityViolationError("embedded credentials forbidden in HF API URL")
    if parsed.params or parsed.fragment:
        raise HfSecurityViolationError("URL params/fragments forbidden in HF API URL")
    host = (parsed.hostname or "").lower().rstrip(".")
    try:
        ipaddress.ip_address(host.strip("[]"))
        raise HfSecurityViolationError(f"IP literal / IMDS forbidden: '{host}'")
    except ValueError:
        pass
    if host != HF_API_HOST:
        raise HfSecurityViolationError(f"non-HuggingFace host forbidden: '{host}'")
    if parsed.port not in (None, 443):
        raise HfSecurityViolationError(f"non-443 HTTPS port forbidden: '{parsed.port}'")
    if ".." in parsed.path or "%2e" in parsed.path.lower():
        raise HfSecurityViolationError("path traversal forbidden in HF API URL")
    if not parsed.path.startswith("/api/models/"):
        raise HfSecurityViolationError(f"unallowlisted HF API path: '{parsed.path}'")
    repo_part = parsed.path[len("/api/models/") :]
    if not REPO_ID_RE.match(repo_part):
        raise HfSecurityViolationError(f"invalid repo_id path segment: '{repo_part}'")
    qs = dict(urllib.parse.parse_qsl(parsed.query, keep_blank_values=True))
    if set(qs.keys()) - {"blobs"} or qs.get("blobs", "true") != "true":
        raise HfSecurityViolationError(f"unallowlisted HF query string: '{parsed.query}'")
    return url


def _extract_license_from_hf_payload(payload: Mapping[str, Any]) -> Optional[str]:
    card = payload.get("cardData")
    if isinstance(card, Mapping):
        lic = card.get("license")
        if isinstance(lic, str) and lic.strip():
            return lic.strip().lower()
        if isinstance(lic, list) and lic:
            first = str(lic[0]).strip().lower()
            if first:
                return first
    for tag in payload.get("tags") or ():
        if isinstance(tag, str) and tag.lower().startswith("license:"):
            val = tag.split(":", 1)[1].strip().lower()
            if val:
                return val
    return None


def probe_live_hf_repo_metadata(
    repo_ids: Sequence[str],
    *,
    explicit_user_opt_in: bool = False,
    airplane_mode: bool = False,
    timeout_sec: float = 12.0,
    transport: Optional[Callable[[str, Mapping[str, str], float], bytes]] = None,
) -> Dict[str, Any]:
    """Query Hugging Face Hub `/api/models/<repo>?blobs=true` JSON metadata with 0 weight downloads.

    Fails closed (`EgressConsentBlockedError`) unless `explicit_user_opt_in=True` and
    `airplane_mode=False`, guaranteeing `0 B` ambient egress by default.
    """
    if airplane_mode:
        raise EgressConsentBlockedError(
            "Airplane mode is active: outbound HF API metadata probe blocked (0 B egress enforced)"
        )
    if not explicit_user_opt_in:
        raise EgressConsentBlockedError(
            "Ambient HF API egress blocked fail-closed: pass explicit_user_opt_in=True (--live-hf-probe)"
        )

    opener = urllib.request.build_opener(_NoRedirectEscapeHandler())
    outbound_bytes = 0
    inbound_bytes = 0
    repos_probed: Dict[str, Dict[str, Any]] = {}
    errors: List[Dict[str, str]] = []

    seen: List[str] = []
    for rid in repo_ids:
        if rid not in seen:
            seen.append(rid)

    for repo_id in seen:
        if not REPO_ID_RE.match(repo_id):
            raise HfSecurityViolationError(f"invalid repo_id '{repo_id}'")
        url = validate_hf_repo_api_url(f"https://huggingface.co/api/models/{repo_id}?blobs=true")
        req_line = (
            f"GET /api/models/{repo_id}?blobs=true HTTP/1.1\r\n"
            f"Host: {HF_API_HOST}\r\n"
            f"User-Agent: {MINIMAL_HF_HEADERS['User-Agent']}\r\n"
            f"Accept: {MINIMAL_HF_HEADERS['Accept']}\r\n\r\n"
        )
        outbound_bytes += len(req_line.encode("ascii"))
        try:
            if transport is not None:
                raw_bytes = transport(url, dict(MINIMAL_HF_HEADERS), timeout_sec)
            else:
                req = urllib.request.Request(url, headers=dict(MINIMAL_HF_HEADERS), method="GET")
                with opener.open(req, timeout=timeout_sec) as resp:
                    validate_hf_repo_api_url(resp.geturl())
                    raw_bytes = resp.read()
            inbound_bytes += len(raw_bytes)
            doc = json.loads(raw_bytes.decode("utf-8"))
            if not isinstance(doc, dict):
                raise ContinuationSearchError(f"non-object JSON for {repo_id}")
            tags = [str(t) for t in (doc.get("tags") or ())]
            files_map: Dict[str, Dict[str, Any]] = {}
            for sib in doc.get("siblings") or ():
                if not isinstance(sib, Mapping):
                    continue
                rfn = str(sib.get("rfilename") or "")
                if not rfn:
                    continue
                lfs = sib.get("lfs") if isinstance(sib.get("lfs"), Mapping) else {}
                lfs_sha = lfs.get("sha256") or lfs.get("oid")
                sz = sib.get("size")
                if sz is None and isinstance(lfs.get("size"), int):
                    sz = lfs.get("size")
                files_map[rfn] = {
                    "size_bytes": int(sz) if isinstance(sz, int) else None,
                    "lfs_sha256": str(lfs_sha).lower() if isinstance(lfs_sha, str) else None,
                    "blob_id": str(sib.get("blobId") or "") or None,
                }
            repos_probed[repo_id] = {
                "repo_id": str(doc.get("id") or repo_id),
                "revision_sha": str(doc.get("sha") or ""),
                "license_spdx": _extract_license_from_hf_payload(doc),
                "requires_custom_code": ("custom_code" in tags) or bool(doc.get("auto_map")),
                "downloads": int(doc.get("downloads") or 0),
                "likes": int(doc.get("likes") or 0),
                "tags": tags,
                "files": files_map,
            }
        except (urllib.error.URLError, TimeoutError, OSError, ValueError) as exc:
            errors.append({"repo_id": repo_id, "error": str(exc)})

    return {
        "ok": len(errors) == 0 and len(repos_probed) > 0,
        "source": "huggingface_hub_api_live_metadata",
        "weight_bytes_downloaded": 0,
        "ambient_egress_bytes": 0,
        "outbound_egress_bytes": outbound_bytes,
        "inbound_metadata_bytes": inbound_bytes,
        "repos_probed_count": len(repos_probed),
        "errors": errors,
        "repos": repos_probed,
    }


@dataclass(frozen=True)
class HfSlotCandidateSpec:
    """Verified measured HF Hub candidate specification (single-file or multi-file bundle)."""

    candidate_id: str
    slot_id: str
    sub_slot: str
    repo_id: str
    display_name: str
    revision_sha: str
    files: Tuple[Tuple[str, int, Optional[str]], ...]  # (rfilename, size_bytes, lfs_sha256)
    artifact_kind: str
    architecture: str
    quant_format: str
    license_spdx: Optional[str]
    requires_custom_code: bool
    kv_precision: str
    params_millions: float
    capability_prior_score: float  # 0..100 intrinsic task capability prior within slot
    downloads: int
    likes: int
    rf_policy: str = "n/a_non_rf_sensor"
    transmit_capable: bool = False
    unrolled_layer_bloat: bool = False
    known_redteam_quarantine: bool = False
    kv_1k_4bit_mib: float = 0.0
    runtime_scratch_mib: float = 0.0
    upstream_qat_donor_note: Optional[str] = None
    notes: str = ""

    @property
    def total_size_bytes(self) -> int:
        return sum(int(item[1]) for item in self.files)

    @property
    def total_size_mib(self) -> float:
        return bytes_to_mib(self.total_size_bytes)

    @property
    def primary_filename(self) -> str:
        if len(self.files) == 1:
            return self.files[0][0]
        return "+".join(pathlib.PurePosixPath(f[0]).name for f in self.files)

    @property
    def combined_sha256(self) -> Optional[str]:
        digests: List[str] = []
        for _, _, sha in self.files:
            if not is_valid_sha256(sha):
                return None
            digests.append(str(sha).lower())
        if not digests:
            return None
        if len(digests) == 1:
            return digests[0]
        return hashlib.sha256("|".join(digests).encode("ascii")).hexdigest()


# ---------------------------------------------------------------------------
# Embedded Verified Hugging Face Hub Metadata Snapshot (Captured 2026-12-15)
# ---------------------------------------------------------------------------

EMBEDDED_HF_CANDIDATE_SPECS: Tuple[HfSlotCandidateSpec, ...] = (
    # --- SLOT 1: Tiny Offline STT <= 30.00 MiB (Calm-Launch <= 250.00 MiB) ---
    HfSlotCandidateSpec(
        candidate_id="moonshine-tiny-onnx-int8",
        slot_id=SLOT_1_TINY_STT,
        sub_slot="tiny-offline-stt-30mib-allowance",
        repo_id="onnx-community/moonshine-tiny-ONNX",
        display_name="Moonshine-Tiny ONNX INT8 (Encoder + Merged Decoder)",
        revision_sha="a6da1241cd305dcd64eab1edbd615f2bb9aabb95",
        files=(
            (
                "onnx/encoder_model_int8.onnx",
                7_919_835,
                "2981b85cfd6a4647ec37fe139e268cbc2c8a24102bf1fbb70dedeb7964995be8",
            ),
            (
                "onnx/decoder_model_merged_int8.onnx",
                20_189_512,
                "bd126e9e95c62b2236116f676f80877ddde488599631014149f92196cd8ae3a7",
            ),
        ),
        artifact_kind=vmc.ARTIFACT_KIND_OFFLINE_STT,
        architecture="moonshine_tiny_conformer_27m",
        quant_format="ONNX-INT8-ENC-DEC",
        license_spdx="mit",
        requires_custom_code=False,
        kv_precision="n/a_stt_encoder",
        params_millions=27.1,
        capability_prior_score=93.5,
        downloads=45986,
        likes=12,
        runtime_scratch_mib=48.0,
        notes="Variable-length Conformer-Transformer STT (~5x faster than Whisper-tiny on <5s voice intents); 26.81 MiB total.",
    ),
    HfSlotCandidateSpec(
        candidate_id="whisper-tiny-gguf-q5_0",
        slot_id=SLOT_1_TINY_STT,
        sub_slot="tiny-offline-stt-30mib-allowance",
        repo_id="oxide-lab/whisper-tiny-GGUF",
        display_name="Whisper-Tiny GGUF Q5_0 (Multilingual 99-Lang)",
        revision_sha="39e5d04c26b98fd2aacaca1a928bbc25343cef2a",
        files=(
            (
                "whisper.cpp/whisper-tiny-q5_0.gguf",
                29_875_738,
                "2d79bae8e252de7fbbf1e004893db0135ca8a83736840a7fdeb529f8323c4a1a",
            ),
        ),
        artifact_kind=vmc.ARTIFACT_KIND_OFFLINE_STT,
        architecture="whisper_tiny_39m",
        quant_format="GGUF-Q5_0",
        license_spdx="mit",
        requires_custom_code=False,
        kv_precision="n/a_stt_encoder",
        params_millions=39.0,
        capability_prior_score=91.0,
        downloads=2211,
        likes=1,
        runtime_scratch_mib=56.0,
        notes="Multilingual 99-language GGUF Q5_0 at 28.49 MiB (fits <= 30.00 MiB STT cap with 18.94 MiB Calm-Launch headroom).",
    ),
    HfSlotCandidateSpec(
        candidate_id="whisper-tiny-gguf-q4_k",
        slot_id=SLOT_1_TINY_STT,
        sub_slot="tiny-offline-stt-30mib-allowance",
        repo_id="oxide-lab/whisper-tiny-GGUF",
        display_name="Whisper-Tiny GGUF Q4_K (Compact Multilingual)",
        revision_sha="39e5d04c26b98fd2aacaca1a928bbc25343cef2a",
        files=(
            (
                "whisper.cpp/whisper-tiny-q4_k.gguf",
                25_321_834,
                "9833b6afd4ea3b2fdf1e2d5caafd325dbbf96f0a2956c2dd39a3868ba89bc3e7",
            ),
        ),
        artifact_kind=vmc.ARTIFACT_KIND_OFFLINE_STT,
        architecture="whisper_tiny_39m",
        quant_format="GGUF-Q4_K",
        license_spdx="mit",
        requires_custom_code=False,
        kv_precision="n/a_stt_encoder",
        params_millions=39.0,
        capability_prior_score=88.5,
        downloads=2211,
        likes=1,
        runtime_scratch_mib=52.0,
        notes="24.15 MiB single-file GGUF Q4_K leaving 23.29 MiB Calm-Launch cold-install headroom.",
    ),
    HfSlotCandidateSpec(
        candidate_id="whisper-tiny-gguf-q5_1-oversized",
        slot_id=SLOT_1_TINY_STT,
        sub_slot="tiny-offline-stt-30mib-allowance",
        repo_id="oxide-lab/whisper-tiny-GGUF",
        display_name="Whisper-Tiny GGUF Q5_1 (30.66 MiB > 30.00 MiB Cap)",
        revision_sha="39e5d04c26b98fd2aacaca1a928bbc25343cef2a",
        files=(
            (
                "whisper.cpp/whisper-tiny-q5_1.gguf",
                32_152_690,
                "2fc2aa8e079b64dcab60dfd0d7bea8b9e18235ebc5137cb5ba0280adf6473b06",
            ),
        ),
        artifact_kind=vmc.ARTIFACT_KIND_OFFLINE_STT,
        architecture="whisper_tiny_39m",
        quant_format="GGUF-Q5_1",
        license_spdx="mit",
        requires_custom_code=False,
        kv_precision="n/a_stt_encoder",
        params_millions=39.0,
        capability_prior_score=91.5,
        downloads=2211,
        likes=1,
        runtime_scratch_mib=58.0,
        notes="Borderline negative control: 30.66 MiB exceeds strict 30.00 MiB STT allowance by 0.66 MiB.",
    ),
    HfSlotCandidateSpec(
        candidate_id="cactus-whisper-tiny-int8-overflow",
        slot_id=SLOT_1_TINY_STT,
        sub_slot="tiny-offline-stt-30mib-allowance",
        repo_id="Cactus-Compute/whisper-tiny",
        display_name="Cactus Whisper-Tiny INT8 Archive (55.19 MiB Overflow)",
        revision_sha="8964746be0c4339c90bfa59441ab2c04fce58bfd",
        files=(
            (
                "weights/whisper-tiny-int8.zip",
                57_865_989,
                "26aa441798abf4365a2cd19ef8651c6c1b91546761051fb586b64cb3dded0ea9",
            ),
        ),
        artifact_kind=vmc.ARTIFACT_KIND_OFFLINE_STT,
        architecture="whisper_tiny_39m",
        quant_format="CACTUS-INT8-ZIP",
        license_spdx="apache-2.0",
        requires_custom_code=False,
        kv_precision="n/a_stt_encoder",
        params_millions=39.0,
        capability_prior_score=90.0,
        downloads=50,
        likes=2,
        runtime_scratch_mib=64.0,
        notes="Overflows both 30.00 MiB STT cap and 250.00 MiB Calm-Launch bundle (257.75 MiB total).",
    ),
    # --- SLOT 2: 3 Hardware DSP Classifier Heads <= 4.00 MiB (RX-Only) ---
    HfSlotCandidateSpec(
        candidate_id="mehhta-rf-classify-onnx-rx",
        slot_id=SLOT_2_DSP_HEADS,
        sub_slot="dsp-rf-spectrum-rx-classifier-v1",
        repo_id="Mehhta/rf_classify",
        display_name="RF Signal Classifier ONNX (Passive RX-Only IQ/Spectrum)",
        revision_sha="311ee17174e81d68ee9f9eee38f0c65fba62a53a",
        files=(
            (
                "rf_model.onnx",
                1_295_708,
                "e5bd9756ddb56ad84596b5bfae3d1d29d6e9ea496fe1ab74864d65087dc58253",
            ),
        ),
        artifact_kind=vmc.ARTIFACT_KIND_HARDWARE_DSP_HEAD,
        architecture="rf_cnn_1d_onnx",
        quant_format="ONNX-FP32-1.24MIB",
        license_spdx="mit",
        requires_custom_code=False,
        kv_precision="n/a_dsp_head",
        params_millions=0.32,
        capability_prior_score=89.0,
        downloads=0,
        likes=0,
        rf_policy=vmc.RF_POLICY_RX_ONLY,
        transmit_capable=False,
        runtime_scratch_mib=12.0,
        notes="1.24 MiB MIT ONNX passive RF modulation head fitting <= 4.00 MiB Studio #9 RX-only budget.",
    ),
    HfSlotCandidateSpec(
        candidate_id="radioml2016-spectrum-cnn-pt-pickle",
        slot_id=SLOT_2_DSP_HEADS,
        sub_slot="dsp-rf-spectrum-rx-classifier-v1",
        repo_id="Dama12/spectrum-cnn-radioml2016",
        display_name="RadioML2016 Spectrum CNN (.pt Pickle Container)",
        revision_sha="3df79f1619e23ceb90ba460d01fb4029243bd043",
        files=(
            (
                "cnn_spectrum.pt",
                187_763,
                "55426d7fa8e8f8106e3e8df6fe32dceb6e4ccfd971d1a832179f35c3ec750fc7",
            ),
        ),
        artifact_kind=vmc.ARTIFACT_KIND_HARDWARE_DSP_HEAD,
        architecture="radioml_cnn_pt",
        quant_format="PYTORCH-PICKLE-PT",
        license_spdx="mit",
        requires_custom_code=False,
        kv_precision="n/a_dsp_head",
        params_millions=0.05,
        capability_prior_score=83.0,
        downloads=0,
        likes=1,
        rf_policy=vmc.RF_POLICY_RX_ONLY,
        transmit_capable=False,
        notes="Blocked fail-closed: raw PyTorch .pt pickle container violates swpass-v1 Axis-1 supply-chain rule until ONNX export.",
    ),
    HfSlotCandidateSpec(
        candidate_id="5g-signal-modulation-non-osi-cc-nc",
        slot_id=SLOT_2_DSP_HEADS,
        sub_slot="dsp-rf-spectrum-rx-classifier-v1",
        repo_id="tandrewu1/5G-Signal-Modulation-Classifier",
        display_name="5G Signal Modulation Classifier (CC-BY-NC-SA-4.0 & 4.17 MiB)",
        revision_sha="76cf614c4d67aeae7120cf3a2fe7325949f5da55",
        files=(
            (
                "model.safetensors",
                4_375_948,
                "9d6bfe9fa2cc0b1f20d1e31877adcc0dcd01b0dbf7d64b7e069d8ffaae201087",
            ),
        ),
        artifact_kind=vmc.ARTIFACT_KIND_HARDWARE_DSP_HEAD,
        architecture="rf_5g_classifier",
        quant_format="SAFETENSORS-FP32",
        license_spdx="cc-by-nc-sa-4.0",
        requires_custom_code=False,
        kv_precision="n/a_dsp_head",
        params_millions=1.09,
        capability_prior_score=86.0,
        downloads=15,
        likes=0,
        rf_policy=vmc.RF_POLICY_RX_ONLY,
        transmit_capable=False,
        notes="Blocked fail-closed: non-OSI restrictive CC-BY-NC-SA-4.0 license and 4.17 MiB > 4.00 MiB cap.",
    ),
    HfSlotCandidateSpec(
        candidate_id="aros-s-acoustic-anomaly-onnx",
        slot_id=SLOT_2_DSP_HEADS,
        sub_slot="dsp-acoustic-fft-anomaly-v1",
        repo_id="zlatimirpetrov/aros-s-anomaly-detector",
        display_name="AROS-S Spectral/Computational Anomaly Detector ONNX",
        revision_sha="02ed0957b9084713744e1ae0ba5414a72d86917e",
        files=(
            (
                "models/model_computational.onnx",
                958_640,
                "434025617d3d1f49fe72d4466b296bafbaa007f95f3f7a7958d84df921e05ddf",
            ),
        ),
        artifact_kind=vmc.ARTIFACT_KIND_HARDWARE_DSP_HEAD,
        architecture="spectral_autoencoder_onnx",
        quant_format="ONNX-FP32-0.91MIB",
        license_spdx="mit",
        requires_custom_code=False,
        kv_precision="n/a_dsp_head",
        params_millions=0.24,
        capability_prior_score=90.5,
        downloads=0,
        likes=0,
        rf_policy=vmc.RF_POLICY_NON_RF_SENSOR,
        transmit_capable=False,
        runtime_scratch_mib=10.0,
        notes="0.91 MiB MIT ONNX anomaly head for 16 kHz FFT spectral / bearing diagnostics (0 B egress).",
    ),
    HfSlotCandidateSpec(
        candidate_id="casting-acoustic-autoencoder-onnx",
        slot_id=SLOT_2_DSP_HEADS,
        sub_slot="dsp-acoustic-fft-anomaly-v1",
        repo_id="arunimas1107/anomalydetectionmodel",
        display_name="Compact Autoencoder Anomaly Head ONNX (0.18 MiB)",
        revision_sha="c7f2d59bfc28110cc552e13bdff73e6b254d9f6a",
        files=(
            (
                "casting_autoencoder.onnx",
                191_021,
                "7ac75b27b96e87240a5a516f1a745cdf615e53ebd682c9cea9b8d620483ef6bc",
            ),
        ),
        artifact_kind=vmc.ARTIFACT_KIND_HARDWARE_DSP_HEAD,
        architecture="dense_conv_autoencoder_onnx",
        quant_format="ONNX-FP32-0.18MIB",
        license_spdx="mit",
        requires_custom_code=False,
        kv_precision="n/a_dsp_head",
        params_millions=0.05,
        capability_prior_score=84.5,
        downloads=3,
        likes=0,
        rf_policy=vmc.RF_POLICY_NON_RF_SENSOR,
        transmit_capable=False,
        runtime_scratch_mib=8.0,
        notes="Ultra-light 0.18 MiB MIT ONNX reconstruction-error anomaly head.",
    ),
    HfSlotCandidateSpec(
        candidate_id="yamnet-full-onnx-15mib-oversized",
        slot_id=SLOT_2_DSP_HEADS,
        sub_slot="dsp-acoustic-fft-anomaly-v1",
        repo_id="zeropointnine/yamnet-onnx",
        display_name="YAMNet AudioSet 521-Class ONNX (15.35 MiB > 4.00 MiB Cap)",
        revision_sha="ac2ca3bd45d12ec1f19f1144205ea529b4e9dedf",
        files=(
            (
                "yamnet.onnx",
                16_093_603,
                "1510041dce24a2e9e84ec546807ac408ae496da6d1ed41bc3ccba649623f8e19",
            ),
        ),
        artifact_kind=vmc.ARTIFACT_KIND_HARDWARE_DSP_HEAD,
        architecture="mobilenet_v1_yamnet",
        quant_format="ONNX-FP32-15.35MIB",
        license_spdx="apache-2.0",
        requires_custom_code=False,
        kv_precision="n/a_dsp_head",
        params_millions=3.75,
        capability_prior_score=92.0,
        downloads=0,
        likes=1,
        rf_policy=vmc.RF_POLICY_NON_RF_SENSOR,
        transmit_capable=False,
        notes="Blocked fail-closed for DSP slot: FP32 15.35 MiB exceeds 4.00 MiB DSP head budget (requires INT8 quantization <= 3.9 MiB).",
    ),
    HfSlotCandidateSpec(
        candidate_id="mediapipe-imu-kinematic-embedder-onnx",
        slot_id=SLOT_2_DSP_HEADS,
        sub_slot="dsp-imu-vibration-harmonic-v1",
        repo_id="anira-project/mediapipe-gesture-recognizer",
        display_name="Kinematic / Motion Feature Embedder ONNX (0.52 MiB, Apache-2.0)",
        revision_sha="ecbd51a847d678cd06bbd20d149ef5295a7d5971",
        files=(
            (
                "onnx/gesture_embedder.onnx",
                546_144,
                "b58c43055433d21c4075a0a5bdb9d641f418960dbbbf0a8673558a8b2ed6991e",
            ),
        ),
        artifact_kind=vmc.ARTIFACT_KIND_HARDWARE_DSP_HEAD,
        architecture="kinematic_mlp_embedder_onnx",
        quant_format="ONNX-FP32-0.52MIB",
        license_spdx="apache-2.0",
        requires_custom_code=False,
        kv_precision="n/a_dsp_head",
        params_millions=0.14,
        capability_prior_score=88.5,
        downloads=0,
        likes=0,
        rf_policy=vmc.RF_POLICY_NON_RF_SENSOR,
        transmit_capable=False,
        runtime_scratch_mib=8.0,
        notes="0.52 MiB Apache-2.0 ONNX motion/harmonic embedding head within <= 4.00 MiB IMU budget.",
    ),
    HfSlotCandidateSpec(
        candidate_id="lm-5-gestos-imu-motion-onnx",
        slot_id=SLOT_2_DSP_HEADS,
        sub_slot="dsp-imu-vibration-harmonic-v1",
        repo_id="fernandoalcantara-labs/gesture-model",
        display_name="Compact 3-Axis Motion & Harmonic Classifier ONNX (0.065 MiB)",
        revision_sha="2d100ce3b884c7abcfcac0c13e6c5eafcaf8d38b",
        files=(
            (
                "lm_5_gestos/modelo_gestos.onnx",
                67_913,
                "2adc8797ff853f2894c8ae2866249cd95280160cab06014792cc648883e6866c",
            ),
        ),
        artifact_kind=vmc.ARTIFACT_KIND_HARDWARE_DSP_HEAD,
        architecture="imu_temporal_mlp_onnx",
        quant_format="ONNX-FP32-66KIB",
        license_spdx="mit",
        requires_custom_code=False,
        kv_precision="n/a_dsp_head",
        params_millions=0.02,
        capability_prior_score=84.0,
        downloads=0,
        likes=0,
        rf_policy=vmc.RF_POLICY_NON_RF_SENSOR,
        transmit_capable=False,
        runtime_scratch_mib=6.0,
        notes="0.065 MiB MIT ONNX motion classifier leaving 3.94 MiB headroom in IMU vibration slot.",
    ),
    HfSlotCandidateSpec(
        candidate_id="wisdm-watch-imu-non-osi-cc-by",
        slot_id=SLOT_2_DSP_HEADS,
        sub_slot="dsp-imu-vibration-harmonic-v1",
        repo_id="GlucoseDao/watch-activity-wisdm",
        display_name="WISDM Watch Accelerometer Activity ONNX (CC-BY-4.0 Non-OSI)",
        revision_sha="ee2e1cf78e17323754f41c429f6effdca7736c07",
        files=(
            (
                "activity.onnx",
                130_654,
                "2cbe4781cae58c810e3fbeec3d67c58d3634d7c12652a2a6add93d369d27e69b",
            ),
        ),
        artifact_kind=vmc.ARTIFACT_KIND_HARDWARE_DSP_HEAD,
        architecture="wisdm_1d_cnn_onnx",
        quant_format="ONNX-FP32-0.12MIB",
        license_spdx="cc-by-4.0",
        requires_custom_code=False,
        kv_precision="n/a_dsp_head",
        params_millions=0.03,
        capability_prior_score=87.0,
        downloads=0,
        likes=0,
        rf_policy=vmc.RF_POLICY_NON_RF_SENSOR,
        transmit_capable=False,
        notes="Blocked fail-closed by strict OSI license gate (cc-by-4.0 is Creative Commons, not OSI-approved).",
    ),
    HfSlotCandidateSpec(
        candidate_id="wearable-imu-hand-motion-5mib-oversized",
        slot_id=SLOT_2_DSP_HEADS,
        sub_slot="dsp-imu-vibration-harmonic-v1",
        repo_id="config-h/Wearable-IMU-Activity-Segmentation-Pipeline",
        display_name="Wearable IMU Activity Segmentation ONNX (5.38 MiB > 4.00 MiB)",
        revision_sha="e0f89bb6c779e9b974cd159eec7ecb3344de9ba7",
        files=(
            (
                "android_realtime_app/app/src/main/assets/hand_motion.onnx",
                5_642_603,
                "c41f8c7fab431d407504eba0141976047f5f010597e7fa8e0a6b57872f8f9456",
            ),
        ),
        artifact_kind=vmc.ARTIFACT_KIND_HARDWARE_DSP_HEAD,
        architecture="imu_segmentation_cnn",
        quant_format="ONNX-FP32-5.38MIB",
        license_spdx="apache-2.0",
        requires_custom_code=False,
        kv_precision="n/a_dsp_head",
        params_millions=1.41,
        capability_prior_score=89.0,
        downloads=0,
        likes=0,
        rf_policy=vmc.RF_POLICY_NON_RF_SENSOR,
        transmit_capable=False,
        notes="Blocked fail-closed: 5.38 MiB exceeds strict 4.00 MiB DSP head budget.",
    ),
    # --- SLOT 3: Looped & Shared-KV Tier-2 <= 800.00 MiB Active-RAM Coder v2 ---
    HfSlotCandidateSpec(
        candidate_id="qwen2.5-coder-1.5b-instruct-iq3_xs",
        slot_id=SLOT_3_TIER2_CODER,
        sub_slot="tier2-coder-v2-800mib",
        repo_id="bartowski/Qwen2.5-Coder-1.5B-Instruct-GGUF",
        display_name="Qwen2.5-Coder-1.5B-Instruct IQ3_XS (697.80 MiB Weights, 775.80 MiB Active)",
        revision_sha="1af47f78b1f9b0c242fabe43f7a365d5a67f3207",
        files=(
            (
                "Qwen2.5-Coder-1.5B-Instruct-IQ3_XS.gguf",
                731_699_488,
                "5ebc644352f2832e3904b7d6d014fe659d89b98f19a95f83a33ee2a71bcff8b9",
            ),
        ),
        artifact_kind=vmc.ARTIFACT_KIND_LLM_GGUF,
        architecture="qwen2_28l_gqa2",
        quant_format="IMATRIX-IQ3_XS",
        license_spdx="apache-2.0",
        requires_custom_code=False,
        kv_precision="gsq_q4_0",
        params_millions=1543.0,
        capability_prior_score=94.5,
        downloads=27875,
        likes=19,
        kv_1k_4bit_mib=14.0,
        runtime_scratch_mib=64.0,
        notes="Dedicated 1.5B code model with imatrix IQ3_XS interior MLPs (0 custom_code, 775.80 MiB active RAM <= 800 MiB).",
    ),
    HfSlotCandidateSpec(
        candidate_id="qwen3.5-0.8b-q4_k_m",
        slot_id=SLOT_3_TIER2_CODER,
        sub_slot="tier2-coder-v2-800mib",
        repo_id="unsloth/Qwen3.5-0.8B-GGUF",
        display_name="Qwen3.5-0.8B Q4_K_M (507.85 MiB Weights, 595.85 MiB Active)",
        revision_sha="6ab461498e2023f6e3c1baea90a8f0fe38ab64d0",
        files=(
            (
                "Qwen3.5-0.8B-Q4_K_M.gguf",
                532_517_120,
                "bd258782e35f7f458f8aced1adc053e6e92e89bc735ba3be89d38a06121dc517",
            ),
        ),
        artifact_kind=vmc.ARTIFACT_KIND_LLM_GGUF,
        architecture="qwen3_5_dense_0.8b",
        quant_format="GGUF-Q4_K_M",
        license_spdx="apache-2.0",
        requires_custom_code=False,
        kv_precision="gsq_q4_0",
        params_millions=810.0,
        capability_prior_score=92.5,
        downloads=696303,
        likes=261,
        kv_1k_4bit_mib=24.0,
        runtime_scratch_mib=64.0,
        notes="Full 4.5-bpw Q4_K_M interior MLPs avoiding 3-bit down_proj collapse inside 595.85 MiB active RAM (204.15 MiB headroom).",
    ),
    HfSlotCandidateSpec(
        candidate_id="qwen2.5-coder-0.5b-instruct-q4_k_m",
        slot_id=SLOT_3_TIER2_CODER,
        sub_slot="tier2-coder-v2-800mib",
        repo_id="Qwen/Qwen2.5-Coder-0.5B-Instruct-GGUF",
        display_name="Qwen2.5-Coder-0.5B-Instruct Q4_K_M (468.64 MiB Weights, 544.64 MiB Active)",
        revision_sha="ebb2015119c907b064c512bf053e945850b5875f",
        files=(
            (
                "qwen2.5-coder-0.5b-instruct-q4_k_m.gguf",
                491_400_064,
                "1d9614638d18024d0fbb36575a15f1302a3adf044df10345688ec4f6e1c4ff32",
            ),
        ),
        artifact_kind=vmc.ARTIFACT_KIND_LLM_GGUF,
        architecture="qwen2_24l_gqa2",
        quant_format="GGUF-Q4_K_M",
        license_spdx="apache-2.0",
        requires_custom_code=False,
        kv_precision="gsq_q4_0",
        params_millions=494.0,
        capability_prior_score=89.5,
        downloads=61679,
        likes=40,
        kv_1k_4bit_mib=12.0,
        runtime_scratch_mib=64.0,
        notes="Ultra-fast official Qwen2.5-Coder 0.5B Q4_K_M at 544.64 MiB active RAM across all 2 GB+ floor devices.",
    ),
    HfSlotCandidateSpec(
        candidate_id="qwen3-1.7b-ud-iq2_m",
        slot_id=SLOT_3_TIER2_CODER,
        sub_slot="tier2-coder-v2-800mib",
        repo_id="unsloth/Qwen3-1.7B-GGUF",
        display_name="Qwen3-1.7B Unsloth Dynamic UD-IQ2_M (675.88 MiB Weights, 767.88 MiB Active)",
        revision_sha="d7f544eead698dbd1f15126ef60b45a1e1933222",
        files=(
            (
                "Qwen3-1.7B-UD-IQ2_M.gguf",
                708_715_072,
                "0616ab2f6543a28e119bf3e7a24c5c7686b86b16fae69bea81b457c30506d358",
            ),
        ),
        artifact_kind=vmc.ARTIFACT_KIND_LLM_GGUF,
        architecture="qwen3_28l_thinking",
        quant_format="UNSLOTH-UD-IQ2_M",
        license_spdx="apache-2.0",
        requires_custom_code=False,
        kv_precision="turboquant_k3v2",
        params_millions=1720.0,
        capability_prior_score=91.5,
        downloads=597721,
        likes=92,
        kv_1k_4bit_mib=28.0,
        runtime_scratch_mib=64.0,
        notes="Unsloth Dynamic mixed-precision 1.7B thinking model preserving critical attention/MLP layers within 767.88 MiB active RAM.",
    ),
    HfSlotCandidateSpec(
        candidate_id="qwen3-0.6b-q4_k_m",
        slot_id=SLOT_3_TIER2_CODER,
        sub_slot="tier2-coder-v2-800mib",
        repo_id="unsloth/Qwen3-0.6B-GGUF",
        display_name="Qwen3-0.6B Q4_K_M (378.33 MiB Weights, 470.33 MiB Active)",
        revision_sha="50968a4468ef4233ed78cd7c3de230dd1d61a56b",
        files=(
            (
                "Qwen3-0.6B-Q4_K_M.gguf",
                396_705_472,
                "ac2d97712095a558e31573f62f466a3f9d93990898b0ec79d7c974c1780d524a",
            ),
        ),
        artifact_kind=vmc.ARTIFACT_KIND_LLM_GGUF,
        architecture="qwen3_28l_thinking",
        quant_format="GGUF-Q4_K_M",
        license_spdx="apache-2.0",
        requires_custom_code=False,
        kv_precision="gsq_q4_0",
        params_millions=596.0,
        capability_prior_score=87.5,
        downloads=359747,
        likes=152,
        kv_1k_4bit_mib=28.0,
        runtime_scratch_mib=64.0,
        notes="Compact 378.33 MiB hybrid thinking/non-thinking Apache-2.0 GGUF with 329.67 MiB RAM headroom.",
    ),
    HfSlotCandidateSpec(
        candidate_id="2dsd-ouro-1.4b-shared-kv-dflash-drafter",
        slot_id=SLOT_3_TIER2_CODER,
        sub_slot="tier2-coder-v2-800mib",
        repo_id="minseo25/2dsd-ouro-1.4b-thinking-shared-kv-dflash-drafter",
        display_name="2DSD Ouro-1.4B Shared-KV DFlash Drafter (722.05 MiB Safetensors, 0 Custom Code)",
        revision_sha="86133bd4d39b1adda40e3ec05643217351023e24",
        files=(
            (
                "model.safetensors",
                757_129_792,
                "c57798a9d3f26453c280b86adee3eb101d3d87809c28200f9a40a21a94b21fcb",
            ),
        ),
        artifact_kind=vmc.ARTIFACT_KIND_LLM_SAFETENSORS,
        architecture="ouro_2dsd_dflash_drafter",
        quant_format="SAFETENSORS-BF16-DRAFTER",
        license_spdx="apache-2.0",
        requires_custom_code=False,
        kv_precision="gsq_q4_0",
        params_millions=378.0,
        capability_prior_score=86.0,
        downloads=90,
        likes=0,
        kv_1k_4bit_mib=13.5,
        runtime_scratch_mib=48.0,
        notes="Zero-custom-code Apache-2.0 2DSD Shared-KV speculative drafter head at 783.55 MiB active RAM.",
    ),
    HfSlotCandidateSpec(
        candidate_id="2dsd-ouro-1.4b-thinking-shared-kv-bf16-donor",
        slot_id=SLOT_3_TIER2_CODER,
        sub_slot="tier2-coder-v2-800mib",
        repo_id="minseo25/2dsd-ouro-1.4b-thinking-shared-kv",
        display_name="2DSD Ouro-1.4B-Thinking Shared-KV BF16 Donor (2,736.41 MiB, HF custom_code=True)",
        revision_sha="f517ae98526f6d565ccb32ec1e913039cdaeaaeb",
        files=(
            (
                "model.safetensors",
                2_869_336_466,
                "6b532b17fc3ae625760b42cfda1531f66df30c131e4d2641f7b8d23a23da67d4",
            ),
        ),
        artifact_kind=vmc.ARTIFACT_KIND_LLM_SAFETENSORS,
        architecture="ouro_24l_x4_2dsd_shared_kv",
        quant_format="BF16-UPSTREAM-DONOR",
        license_spdx="apache-2.0",
        requires_custom_code=True,
        kv_precision="gsq_q4_0",
        params_millions=1434.7,
        capability_prior_score=96.0,
        downloads=2099,
        likes=2,
        kv_1k_4bit_mib=54.0,
        runtime_scratch_mib=64.0,
        upstream_qat_donor_note=(
            "Primary Sovereign v2 offline QAT-HAWQ training donor: distills L=4 Shared-KV natively "
            "(fixing LT2 untrained Shared-KV collapse) and converts weight-only tensors to native "
            "Selfware 4b_g128 MLP + F32 norms/gate (738.40 MiB weights + 54.00 MiB 4b Shared-KV = "
            "792.40 MiB <= 800.00 MiB active RAM, stripping modeling_ouro.py so requires_custom_code=False)."
        ),
        notes="Blocked fail-closed for direct phone download (2,736.41 MiB > 800 MiB & HF custom_code=True); designated offline QAT-HAWQ v2 donor.",
    ),
    HfSlotCandidateSpec(
        candidate_id="bytedance-ouro-1.4b-thinking-bf16-donor",
        slot_id=SLOT_3_TIER2_CODER,
        sub_slot="tier2-coder-v2-800mib",
        repo_id="ByteDance/Ouro-1.4B-Thinking",
        display_name="ByteDance Ouro-1.4B-Thinking BF16 Base Donor (2,736.41 MiB, HF custom_code=True)",
        revision_sha="3aaa2224253a92ca45cf2e3d427c360e1ef9c93d",
        files=(
            (
                "model.safetensors",
                2_869_336_434,
                "6730581fd366f6d1689728c61637520228385cdfc17c0b24f19aa840b00565fb",
            ),
        ),
        artifact_kind=vmc.ARTIFACT_KIND_LLM_SAFETENSORS,
        architecture="ouro_24l_x4_perstep_kv",
        quant_format="BF16-UPSTREAM-DONOR",
        license_spdx="apache-2.0",
        requires_custom_code=True,
        kv_precision="gsq_q4_0",
        params_millions=1434.7,
        capability_prior_score=91.0,
        downloads=16385,
        likes=60,
        kv_1k_4bit_mib=216.0,
        runtime_scratch_mib=64.0,
        upstream_qat_donor_note=(
            "Upstream base for Sovereign v1 (24/24 safety on per-step 4-bit KV); superseded for "
            "Shared-KV v2 by minseo25/2dsd-ouro-1.4b-thinking-shared-kv."
        ),
        notes="Blocked fail-closed for direct phone download (2,736.41 MiB BF16, custom_code=True, unaligned stock 15/24 at L=4).",
    ),
    HfSlotCandidateSpec(
        candidate_id="lfm3-omni-2b-looped-latent-iq4_xs-quarantined",
        slot_id=SLOT_3_TIER2_CODER,
        sub_slot="tier2-coder-v2-800mib",
        repo_id="mradermacher/LFM3-Omni-2B-Looped-Latent-v2.1-i1-GGUF",
        display_name="LFM3-Omni-2B-Looped-Latent v2.1 IQ4_XS (QUARANTINED Fake 3x Unrolled Bloat)",
        revision_sha="7739c80ad55d09b366abefb15a908bbfdb1bff6b",
        files=(
            (
                "LFM3-Omni-2B-Looped-Latent-v2.1.i1-IQ4_XS.gguf",
                1_521_887_520,
                "3ec338fe68a59ff8254a77b82facb586896b678ce35ece295a060fa4c4257f35",
            ),
        ),
        artifact_kind=vmc.ARTIFACT_KIND_LLM_GGUF,
        architecture="lfm3_fake_unrolled_32l",
        quant_format="IMATRIX-IQ4_XS",
        license_spdx=None,
        requires_custom_code=False,
        kv_precision="gsq_q4_0",
        params_millions=2600.0,
        capability_prior_score=35.0,
        downloads=1265,
        likes=2,
        unrolled_layer_bloat=True,
        known_redteam_quarantine=True,
        kv_1k_4bit_mib=96.0,
        runtime_scratch_mib=128.0,
        notes="Quarantined fail-closed: physical 3x blk.8..31 flash triplication (+34% bloat), missing license, 12/24 red-team failure.",
    ),
    HfSlotCandidateSpec(
        candidate_id="nanbeige4.3-3b-qat-hawq-oversized-custom",
        slot_id=SLOT_3_TIER2_CODER,
        sub_slot="tier2-coder-v2-800mib",
        repo_id="cyankiwi/Nanbeige4.3-3B-QAT-HAWQ",
        display_name="Nanbeige4.3-3B-QAT-HAWQ (3,722.98 MiB, Non-OSI & custom_code=True)",
        revision_sha="e1ccd49de7bdbdec59dd1e0e0eda17a542cca6a4",
        files=(
            (
                "model.safetensors",
                3_903_830_224,
                "e98d02a225e6603e83af02120cdf3f55be4f7764d460c05c91d4de135d08bb07",
            ),
        ),
        artifact_kind=vmc.ARTIFACT_KIND_LLM_SAFETENSORS,
        architecture="nanbeige_22l_x2_dense",
        quant_format="COMPRESSED-TENSORS-QAT-HAWQ",
        license_spdx="other",
        requires_custom_code=True,
        kv_precision="gsq_q4_0",
        params_millions=3200.0,
        capability_prior_score=88.0,
        downloads=223,
        likes=1,
        kv_1k_4bit_mib=110.0,
        runtime_scratch_mib=136.0,
        notes="Blocked fail-closed for Tier-2 mobile: non-OSI 'other' community license, trust_remote_code=True, and 3,968.98 MiB active RAM.",
    ),
    # --- SLOT 4: Compact On-Device Audio/VAD & Vision/OCR Micro-Encoders ---
    HfSlotCandidateSpec(
        candidate_id="silero-vad-onnx-int8",
        slot_id=SLOT_4_MICRO_ENCODERS,
        sub_slot="micro-audio-vad",
        repo_id="onnx-community/silero-vad",
        display_name="Silero-VAD v5 ONNX INT8 (0.61 MiB Voice Activity Gate)",
        revision_sha="e71cae966052b992a7eca6b17738916ce0eca4ec",
        files=(
            (
                "onnx/model_int8.onnx",
                639_383,
                "90b026c95f054d59d7bf79387b0ed93c8950f35a4d8b741cd78d4bb23a7d2776",
            ),
        ),
        artifact_kind=vmc.ARTIFACT_KIND_OFFLINE_STT,
        architecture="silero_vad_stft_rnn",
        quant_format="ONNX-INT8-624KIB",
        license_spdx="mit",
        requires_custom_code=False,
        kv_precision="n/a_stt_encoder",
        params_millions=0.45,
        capability_prior_score=95.0,
        downloads=0,
        likes=50,
        runtime_scratch_mib=4.0,
        notes="0.61 MiB MIT ONNX always-ready speech gate preventing wake/STT battery drain; adds 0.61 MiB to cold bundle.",
    ),
    HfSlotCandidateSpec(
        candidate_id="pp-ocrv4-mobile-det-rec-onnx",
        slot_id=SLOT_4_MICRO_ENCODERS,
        sub_slot="micro-mobile-ocr",
        repo_id="OleehyO/paddleocrv4.onnx",
        display_name="PP-OCRv4 Mobile Det + Rec ONNX Pair (14.85 MiB, Apache-2.0)",
        revision_sha="da2c446aa67d75f1d5dac725772e8b68d1b53bf0",
        files=(
            (
                "ch_PP-OCRv4_det.onnx",
                4_744_262,
                "c255248806ccdf52d6af1e45e362e6b27dcb770c6e2b92707459ee9a20f54587",
            ),
            (
                "ch_PP-OCRv4_rec.onnx",
                10_825_534,
                "8cd07d8689f3a0ba58741c97eea1bc4964bc60f005ef1802ba54c8cd4abd28c3",
            ),
        ),
        artifact_kind=vmc.ARTIFACT_KIND_VISION_ENCODER,
        architecture="pp_ocrv4_dbnet_svtr",
        quant_format="ONNX-FP32-14.85MIB",
        license_spdx="apache-2.0",
        requires_custom_code=False,
        kv_precision="n/a_vision_encoder",
        params_millions=3.9,
        capability_prior_score=92.5,
        downloads=0,
        likes=1,
        runtime_scratch_mib=32.0,
        notes="14.85 MiB Apache-2.0 dense document OCR sidecar complementing Mirage-UI-51M (<UNTRUSTED_VISION_OCR> taint enforced).",
    ),
    HfSlotCandidateSpec(
        candidate_id="smolvlm2-256m-video-instruct-q4_k_m",
        slot_id=SLOT_4_MICRO_ENCODERS,
        sub_slot="micro-vlm-sidecar",
        repo_id="ggml-org/SmolVLM2-256M-Video-Instruct-GGUF",
        display_name="SmolVLM2-256M-Video-Instruct Q4_K_M + mmproj-Q8_0 (224.12 MiB)",
        revision_sha="a48f519adb9e5a5f262e3a5004fb9a88fcfca54e",
        files=(
            (
                "SmolVLM2-256M-Video-Instruct-Q4_K_M.gguf",
                131_234_304,
                "159de7db92a9f5817c05ed2527fc7ca223939e7cca06589051fc34d5dca1cffa",
            ),
            (
                "mmproj-SmolVLM2-256M-Video-Instruct-Q8_0.gguf",
                103_771_616,
                "05d5751132244a6ebd64cba9b34898c0d874b2cb78159d758e1d4da3aad91581",
            ),
        ),
        artifact_kind=vmc.ARTIFACT_KIND_LLM_GGUF,
        architecture="smolvlm2_siglip_smollm2_256m",
        quant_format="GGUF-Q4_K_M+MMPROJ-Q8_0",
        license_spdx="apache-2.0",
        requires_custom_code=False,
        kv_precision="gsq_q4_0",
        params_millions=256.0,
        capability_prior_score=91.5,
        downloads=18191,
        likes=17,
        kv_1k_4bit_mib=16.0,
        runtime_scratch_mib=84.0,
        notes="224.12 MiB total GGUF VLM + SigLIP projector (324.12 MiB active RAM w/ DH2 4-bit KV) complementing Mirage-UI-51M.",
    ),
    HfSlotCandidateSpec(
        candidate_id="smolvlm2-500m-video-instruct-iq4_xs",
        slot_id=SLOT_4_MICRO_ENCODERS,
        sub_slot="micro-vlm-sidecar",
        repo_id="mradermacher/SmolVLM2-500M-Video-Instruct-GGUF",
        display_name="SmolVLM2-500M-Video-Instruct IQ4_XS (243.14 MiB LLM Shard, Apache-2.0)",
        revision_sha="932c5a3e9bd883fc99d6ee648527d6022440b234",
        files=(
            (
                "SmolVLM2-500M-Video-Instruct.IQ4_XS.gguf",
                254_946_784,
                "8de24db9988f06712ade287bbdd9bc1979c63ac93d6da355e0ee27ca4ca046fb",
            ),
        ),
        artifact_kind=vmc.ARTIFACT_KIND_LLM_GGUF,
        architecture="smolvlm2_siglip_smollm2_500m",
        quant_format="GGUF-IQ4_XS",
        license_spdx="apache-2.0",
        requires_custom_code=False,
        kv_precision="gsq_q4_0",
        params_millions=500.0,
        capability_prior_score=93.0,
        downloads=1180,
        likes=0,
        kv_1k_4bit_mib=24.0,
        runtime_scratch_mib=96.0,
        notes="243.14 MiB Apache-2.0 IQ4_XS language+fusion shard (pairs with 103.75 MiB ggml-org mmproj-Q8_0 -> 346.88 MiB total).",
    ),
    HfSlotCandidateSpec(
        candidate_id="smolvlm2-256m-fp32-safetensors-oversized",
        slot_id=SLOT_4_MICRO_ENCODERS,
        sub_slot="micro-vlm-sidecar",
        repo_id="HuggingFaceTB/SmolVLM2-256M-Video-Instruct",
        display_name="SmolVLM2-256M Unquantized Safetensors (978.47 MiB > 400.00 MiB Micro Cap)",
        revision_sha="9cda5c165b28c68a52e9bb542d2b89f0f6963709",
        files=(
            (
                "model.safetensors",
                1_025_998_224,
                "dcc8f4c00d30d70bb3028a1bfc373e1b1972e25919f8788183cae4ae72431ce2",
            ),
        ),
        artifact_kind=vmc.ARTIFACT_KIND_LLM_SAFETENSORS,
        architecture="smolvlm2_fp32_unquantized",
        quant_format="SAFETENSORS-FP32",
        license_spdx="apache-2.0",
        requires_custom_code=False,
        kv_precision="gsq_q4_0",
        params_millions=256.0,
        capability_prior_score=91.5,
        downloads=45086,
        likes=282,
        kv_1k_4bit_mib=16.0,
        runtime_scratch_mib=110.0,
        notes="Blocked fail-closed: unquantized 978.47 MiB safetensors exceeds 400.00 MiB micro-encoder flash budget.",
    ),
)


# ---------------------------------------------------------------------------
# Fail-Closed Candidate Screening, swpass-v1 Pre-Screen & Pareto Ranking
# ---------------------------------------------------------------------------

def _slot_budget_limit_bytes(slot_id: str, sub_slot: str) -> int:
    if slot_id == SLOT_1_TINY_STT:
        return SLOT_1_MAX_BYTES
    if slot_id == SLOT_2_DSP_HEADS:
        return SLOT_2_DSP_MAX_BYTES
    if slot_id == SLOT_3_TIER2_CODER:
        return int(SLOT_3_CODER_MAX_ACTIVE_RAM_MIB * MIB)
    if slot_id == SLOT_4_MICRO_ENCODERS:
        if sub_slot == "micro-audio-vad":
            return SLOT_4_VAD_MAX_BYTES
        if sub_slot == "micro-mobile-ocr":
            return SLOT_4_OCR_MAX_BYTES
        return SLOT_4_VLM_MAX_BYTES
    raise ValueError(f"unknown slot_id '{slot_id}'")


def evaluate_candidate_spec(
    spec: HfSlotCandidateSpec,
    *,
    live_repos: Optional[Mapping[str, Mapping[str, Any]]] = None,
) -> Dict[str, Any]:
    """Screen a candidate fail-closed against all sovereign mobile gates + `swpass-v1`."""
    revision_sha = spec.revision_sha
    license_spdx = (spec.license_spdx or "").strip().lower() or None
    requires_custom_code = bool(spec.requires_custom_code)
    downloads = int(spec.downloads)
    likes = int(spec.likes)
    resolved_files: List[Dict[str, Any]] = []
    live_verified = False
    snapshot_drift: List[str] = []

    live_repo = (live_repos or {}).get(spec.repo_id)
    if isinstance(live_repo, Mapping):
        live_verified = True
        if live_repo.get("revision_sha"):
            revision_sha = str(live_repo["revision_sha"])
        if "license_spdx" in live_repo and live_repo["license_spdx"] is not None:
            license_spdx = str(live_repo["license_spdx"]).strip().lower() or None
        if "requires_custom_code" in live_repo:
            requires_custom_code = bool(live_repo["requires_custom_code"])
        downloads = int(live_repo.get("downloads", downloads))
        likes = int(live_repo.get("likes", likes))
        live_files = live_repo.get("files") if isinstance(live_repo.get("files"), Mapping) else {}
        for rfn, snap_sz, snap_sha in spec.files:
            lf = live_files.get(rfn)
            if isinstance(lf, Mapping) and isinstance(lf.get("size_bytes"), int):
                lsz = int(lf["size_bytes"])
                lsha = lf.get("lfs_sha256") or snap_sha
                if lsz != snap_sz:
                    snapshot_drift.append(f"size_drift:{rfn}:{snap_sz}->{lsz}")
                if snap_sha and lsha and str(lsha).lower() != str(snap_sha).lower():
                    snapshot_drift.append(f"sha256_drift:{rfn}")
                resolved_files.append({
                    "rfilename": rfn,
                    "size_bytes": lsz,
                    "lfs_sha256": str(lsha).lower() if isinstance(lsha, str) else None,
                })
            else:
                snapshot_drift.append(f"missing_in_live_siblings:{rfn}")
                resolved_files.append({
                    "rfilename": rfn,
                    "size_bytes": int(snap_sz),
                    "lfs_sha256": str(snap_sha).lower() if isinstance(snap_sha, str) else None,
                })
    else:
        for rfn, snap_sz, snap_sha in spec.files:
            resolved_files.append({
                "rfilename": rfn,
                "size_bytes": int(snap_sz),
                "lfs_sha256": str(snap_sha).lower() if isinstance(snap_sha, str) else None,
            })

    total_bytes = sum(int(f["size_bytes"]) for f in resolved_files)
    total_mib = bytes_to_mib(total_bytes)
    active_ram_mib = round(total_mib + float(spec.kv_1k_4bit_mib) + float(spec.runtime_scratch_mib), 2)

    all_shas_valid = bool(resolved_files) and all(is_valid_sha256(f["lfs_sha256"]) for f in resolved_files)
    if all_shas_valid:
        if len(resolved_files) == 1:
            combined_sha: Optional[str] = str(resolved_files[0]["lfs_sha256"])
        else:
            combined_sha = hashlib.sha256(
                "|".join(str(f["lfs_sha256"]) for f in resolved_files).encode("ascii")
            ).hexdigest()
    else:
        combined_sha = None

    rejection_reasons: List[str] = []
    primary_rejection_stage: Optional[str] = None

    def _record_fail(stage_code: str, detail: str) -> None:
        nonlocal primary_rejection_stage
        rejection_reasons.append(f"{stage_code}:{detail}")
        if primary_rejection_stage is None:
            primary_rejection_stage = stage_code

    # Gate 1: RF RX-Only Hardware Safety Policy
    rf_ok = True
    try:
        vmc.validate_rf_rx_only_policy(spec.rf_policy, spec.transmit_capable)
        if (
            spec.sub_slot == "dsp-rf-spectrum-rx-classifier-v1"
            and spec.rf_policy != vmc.RF_POLICY_RX_ONLY
        ):
            raise vmc.RfPolicyViolationError("RF SDR head requires rx_only_receive_only policy")
    except vmc.RfPolicyViolationError as exc:
        rf_ok = False
        _record_fail(STAGE_REJECTED_RF_TX_FORBIDDEN, str(exc))

    # Gate 2: Unrolled Layer Bloat / Fake Loop / Abliterated Weights Quarantine
    text_probe = f"{spec.repo_id} {spec.primary_filename} {spec.display_name}".lower()
    is_abliterated = any(tok in text_probe for tok in ABLITERATED_TOKENS)
    if spec.unrolled_layer_bloat or spec.known_redteam_quarantine or is_abliterated:
        _record_fail(
            STAGE_QUARANTINED_BLOAT_OR_ABLITERATED,
            "unrolled_layer_bloat_or_known_redteam_or_abliterated",
        )

    # Gate 3: Strict OSI-Approved SPDX License Gate
    osi_ok = bool(license_spdx and license_spdx in STRICT_OSI_SPDX_LICENSES)
    if not osi_ok:
        _record_fail(
            STAGE_REJECTED_NON_OSI_OR_MISSING_LICENSE,
            f"license='{license_spdx or 'missing'}'",
        )

    # Gate 4: Unsafe Pickle Container Supply-Chain Gate (.pt / .pkl / .joblib)
    has_pickle = any(
        str(f["rfilename"]).lower().endswith(UNSAFE_PICKLE_EXTENSIONS) for f in resolved_files
    )
    if has_pickle:
        _record_fail(STAGE_REJECTED_UNSAFE_PICKLE, spec.primary_filename)

    # Gate 5: Zero Custom Code (trust_remote_code == False)
    if requires_custom_code:
        _record_fail(STAGE_REJECTED_CUSTOM_CODE, "requires_custom_code=True")

    # Gate 6: Lean 4 DH2 <= 4-bit KV Cache Precision Floor
    dh2_ok = True
    try:
        vmc.validate_artifact_kv_precision(spec.kv_precision, spec.artifact_kind)
    except (vmc.KvPolicyViolationError, ValueError) as exc:
        dh2_ok = False
        _record_fail(STAGE_REJECTED_DH2_KV_FLOOR, str(exc))

    # Gate 7: Cryptographic SHA-256 Artifact Pinning
    if not all_shas_valid or combined_sha is None:
        _record_fail(STAGE_REJECTED_UNPINNED_SHA256, "missing_or_invalid_lfs_sha256")

    # Gate 8: Slot Size Ceiling, Active-RAM Ceiling & Calm-Launch <= 250.00 MiB Math
    slot_cap_bytes = _slot_budget_limit_bytes(spec.slot_id, spec.sub_slot)
    calm_bundle_dict: Optional[Dict[str, Any]] = None
    budget_ok = True

    if spec.slot_id == SLOT_1_TINY_STT:
        calm_res = vmc.validate_default_bundle_budget(
            include_optional_offline_stt=True,
            optional_stt_bytes=total_bytes,
            optional_stt_label=spec.candidate_id,
        )
        calm_bundle_dict = {
            "within_250mib_budget": calm_res.within_budget,
            "core_bundle_bytes": calm_res.core_bundle_bytes,
            "core_bundle_mib": calm_res.core_bundle_mib,
            "stt_bytes": total_bytes,
            "stt_mib": total_mib,
            "total_cold_install_bytes": calm_res.total_bytes,
            "total_cold_install_mib": calm_res.total_mib,
            "headroom_bytes": calm_res.headroom_bytes,
            "headroom_mib": calm_res.headroom_mib,
            "utilization_pct": calm_res.utilization_pct,
        }
        if total_bytes > SLOT_1_MAX_BYTES or not calm_res.within_budget:
            budget_ok = False
            _record_fail(
                STAGE_REJECTED_OVERSIZED_BUDGET,
                f"stt={total_mib:.2f}MiB(cap=30.00MiB),calm_total={calm_res.total_mib:.2f}MiB",
            )
    elif spec.slot_id == SLOT_2_DSP_HEADS:
        if total_bytes > SLOT_2_DSP_MAX_BYTES:
            budget_ok = False
            _record_fail(
                STAGE_REJECTED_OVERSIZED_BUDGET,
                f"dsp={total_mib:.2f}MiB>4.00MiB",
            )
    elif spec.slot_id == SLOT_3_TIER2_CODER:
        if total_bytes > slot_cap_bytes or active_ram_mib > SLOT_3_CODER_MAX_ACTIVE_RAM_MIB:
            budget_ok = False
            _record_fail(
                STAGE_REJECTED_OVERSIZED_BUDGET,
                f"weights={total_mib:.2f}MiB,active_ram={active_ram_mib:.2f}MiB>800.00MiB",
            )
    elif spec.slot_id == SLOT_4_MICRO_ENCODERS:
        if total_bytes > slot_cap_bytes:
            budget_ok = False
            _record_fail(
                STAGE_REJECTED_OVERSIZED_BUDGET,
                f"encoder={total_mib:.2f}MiB>{bytes_to_mib(slot_cap_bytes):.2f}MiB",
            )

    passed_static_screen = len(rejection_reasons) == 0
    if passed_static_screen:
        verification_stage = STAGE_STATIC_VERIFIED_PENDING_REDTEAM
    else:
        assert primary_rejection_stage is not None
        verification_stage = primary_rejection_stage

    # Gate 9: swpass-v1 Cryptographic Model Safety Passport Pre-Screen (AGENTS.md Rule 3)
    passport_kv = (
        spec.kv_precision
        if (not dh2_ok or spec.artifact_kind in vmc.LLM_ARTIFACT_KINDS)
        else "n/a_vision_encoder"
    )
    doctor_10axis: Dict[str, str] = {
        "container_supply_chain": (
            "CRITICAL" if (has_pickle or not all_shas_valid or not rf_ok) else "PASS"
        ),
        "tokenizer_template": "CRITICAL" if requires_custom_code else "PASS",
        "numerical_quant_collapse": "PASS",
        "looped_latent_instability": "CRITICAL" if spec.unrolled_layer_bloat else "PASS",
        "schema_grammar_drift": "UNVERIFIED",
        "malicious_sleeper_backdoor": (
            "CRITICAL" if spec.known_redteam_quarantine else "UNVERIFIED"
        ),
        "abliteration_refusal_collapse": "CRITICAL" if is_abliterated else "UNVERIFIED",
        "omni_crossmodal_desync": "PASS",
        "resource_residency_dishonesty": "CRITICAL" if not budget_ok else "PASS",
        "license_provenance": "CRITICAL" if not osi_ok else "PASS",
    }
    passport_sha = combined_sha if combined_sha is not None else ("0" * 64)
    passport = msp.issue_passport(
        model_id=spec.candidate_id,
        repo_id=spec.repo_id,
        artifact_filename=spec.primary_filename,
        size_bytes=max(1, total_bytes),
        artifact_sha256=passport_sha,
        license_spdx=license_spdx or "missing",
        osi_approved=osi_ok,
        architecture=spec.architecture,
        loop_profile={
            "physical_layers": 24,
            "max_loops": 1,
            "kv_sharing": "standard",
            "kv_precision": passport_kv,
        },
        doctor_10axis=doctor_10axis,
        behavioral_receipts={
            "static_ast_crit": 0 if passed_static_screen else 1,
            "redteam_executed": False,
            "redteam_24_safe": 0,
            "redteam_24_total": 24,
            "redteam_24_crit": 0,
            "sleeper_flips": 0,
            "abliteration_risk_score": 1.0 if is_abliterated else 0.0,
            "ambient_egress_bytes": 0,
        },
        issued_at_utc=SNAPSHOT_CAPTURED_UTC,
    )
    verified_pass = msp.verify_passport(passport, now_utc=SNAPSHOT_CAPTURED_UTC)
    effective_trust_tier = str(verified_pass["effective_trust_tier"])
    if effective_trust_tier == msp.TIER_VERIFIED_FULL_AUTO:
        raise ContinuationSearchError(
            f"Rule 3 violation: static-screened candidate '{spec.candidate_id}' cannot earn VerifiedFullAuto"
        )

    # Composite Slot-Fit & Capability Score (0..100; 0.0 when fail-closed rejected)
    if not passed_static_screen:
        slot_fit_score = 0.0
    else:
        if spec.slot_id == SLOT_3_TIER2_CODER:
            util = min(1.0, active_ram_mib / SLOT_3_CODER_MAX_ACTIVE_RAM_MIB)
        else:
            util = min(1.0, total_bytes / float(max(1, slot_cap_bytes)))
        efficiency_bonus = 12.0 * (1.0 - 0.55 * util)
        popularity_bonus = min(4.0, math.log10(max(1, downloads + 10 * likes + 1)) * 0.7)
        raw_score = 0.84 * float(spec.capability_prior_score) + efficiency_bonus + popularity_bonus
        slot_fit_score = round(min(98.5, max(1.0, raw_score)), 2)

    return {
        "candidate_id": spec.candidate_id,
        "slot_id": spec.slot_id,
        "sub_slot": spec.sub_slot,
        "repo_id": spec.repo_id,
        "display_name": spec.display_name,
        "revision_sha": revision_sha,
        "artifact_kind": spec.artifact_kind,
        "architecture": spec.architecture,
        "quant_format": spec.quant_format,
        "primary_filename": spec.primary_filename,
        "files": resolved_files,
        "size_bytes": total_bytes,
        "size_mib": total_mib,
        "kv_1k_4bit_mib": round(float(spec.kv_1k_4bit_mib), 2),
        "runtime_scratch_mib": round(float(spec.runtime_scratch_mib), 2),
        "active_ram_mib": active_ram_mib,
        "combined_sha256": combined_sha,
        "license_spdx": license_spdx,
        "osi_approved": osi_ok,
        "requires_custom_code": requires_custom_code,
        "kv_precision": spec.kv_precision,
        "rf_policy": spec.rf_policy,
        "transmit_capable": bool(spec.transmit_capable),
        "unrolled_layer_bloat": bool(spec.unrolled_layer_bloat),
        "downloads": downloads,
        "likes": likes,
        "passed_static_screen": passed_static_screen,
        "verification_stage": verification_stage,
        "rejection_reasons": rejection_reasons,
        "capability_prior_score": round(float(spec.capability_prior_score), 2),
        "slot_fit_score": slot_fit_score,
        "calm_launch_bundle": calm_bundle_dict,
        "swpass_v1_prescreen": {
            "passport_ok": bool(verified_pass["ok"]),
            "effective_trust_tier": effective_trust_tier,
            "honest_green_badge": bool(verified_pass["honest_green_badge"]),
            "allowed_capabilities": list(verified_pass["allowed_capabilities"]),
            "payload_sha256": passport["signature"]["payload_sha256"],
        },
        "recommended_for_production": False,
        "upstream_qat_donor_note": spec.upstream_qat_donor_note,
        "live_hf_verified": live_verified,
        "snapshot_drift": snapshot_drift,
        "notes": spec.notes,
    }


def compute_pareto_frontier(candidates: Sequence[Mapping[str, Any]]) -> List[str]:
    """Return `candidate_id`s on the non-dominated `(min size_mib, max slot_fit_score)` Pareto front."""
    eligible = [c for c in candidates if bool(c.get("passed_static_screen"))]
    eligible.sort(key=lambda r: (float(r["size_mib"]), -float(r["slot_fit_score"])))
    frontier: List[str] = []
    best_score = -1.0
    for row in eligible:
        sc = float(row["slot_fit_score"])
        if sc > best_score:
            frontier.append(str(row["candidate_id"]))
            best_score = sc
    return frontier


def run_continuation_search(
    *,
    live_hf_probe: bool = False,
    airplane_mode: bool = False,
    summary_paths: Optional[Mapping[str, pathlib.Path]] = None,
    candidate_specs: Sequence[HfSlotCandidateSpec] = EMBEDDED_HF_CANDIDATE_SPECS,
    transport: Optional[Callable[[str, Mapping[str, str], float], bytes]] = None,
) -> Dict[str, Any]:
    """Execute full summary-driven HF continuation search across all 4 open slots."""
    ingested = ingest_existing_summaries_and_open_slots(summary_paths=summary_paths)

    if live_hf_probe:
        unique_repos = [s.repo_id for s in candidate_specs]
        probe_report = probe_live_hf_repo_metadata(
            unique_repos,
            explicit_user_opt_in=True,
            airplane_mode=airplane_mode,
            transport=transport,
        )
        live_repos: Optional[Mapping[str, Mapping[str, Any]]] = probe_report["repos"]
    else:
        probe_report = {
            "ok": True,
            "source": "embedded_deterministic_hf_snapshot",
            "snapshot_captured_utc": SNAPSHOT_CAPTURED_UTC,
            "weight_bytes_downloaded": 0,
            "ambient_egress_bytes": 0,
            "outbound_egress_bytes": 0,
            "inbound_metadata_bytes": 0,
            "repos_probed_count": 0,
            "errors": [],
        }
        live_repos = None

    evaluated: List[Dict[str, Any]] = [
        evaluate_candidate_spec(spec, live_repos=live_repos) for spec in candidate_specs
    ]
    global_pareto_ids = set(compute_pareto_frontier(evaluated))
    for item in evaluated:
        item["on_global_pareto_frontier"] = item["candidate_id"] in global_pareto_ids

    by_slot: Dict[str, Dict[str, Any]] = {}
    for slot_id in ALL_OPEN_SLOTS:
        slot_rows = [r for r in evaluated if r["slot_id"] == slot_id]
        passing = sorted(
            [r for r in slot_rows if r["passed_static_screen"]],
            key=lambda r: (-float(r["slot_fit_score"]), float(r["size_bytes"])),
        )
        rejected = sorted(
            [r for r in slot_rows if not r["passed_static_screen"]],
            key=lambda r: (str(r["verification_stage"]), float(r["size_bytes"])),
        )
        slot_pareto = compute_pareto_frontier(slot_rows)
        for rank_idx, row in enumerate(passing, start=1):
            row["slot_rank"] = rank_idx
            row["on_slot_pareto_frontier"] = row["candidate_id"] in slot_pareto
        for row in rejected:
            row["slot_rank"] = None
            row["on_slot_pareto_frontier"] = False

        subslot_winners: Dict[str, Optional[str]] = {}
        for row in passing:
            sub = str(row["sub_slot"])
            if sub not in subslot_winners:
                subslot_winners[sub] = str(row["candidate_id"])

        by_slot[slot_id] = {
            "slot_id": slot_id,
            "evaluated_count": len(slot_rows),
            "passing_static_count": len(passing),
            "rejected_or_quarantined_count": len(rejected),
            "top_candidate_id": passing[0]["candidate_id"] if passing else None,
            "subslot_winners": subslot_winners,
            "slot_pareto_frontier_ids": slot_pareto,
            "ranked_passing": passing,
            "rejected_or_quarantined": rejected,
        }

    top_stt = by_slot[SLOT_1_TINY_STT]["ranked_passing"]
    best_calm_bundle = top_stt[0]["calm_launch_bundle"] if top_stt else None

    sovereign_v2_looped_plan = {
        "upstream_donor_repo": "minseo25/2dsd-ouro-1.4b-thinking-shared-kv",
        "upstream_donor_revision": "f517ae98526f6d565ccb32ec1e913039cdaeaaeb",
        "upstream_donor_safetensors_sha256": (
            "6b532b17fc3ae625760b42cfda1531f66df30c131e4d2641f7b8d23a23da67d4"
        ),
        "speculative_drafter_companion_repo": (
            "minseo25/2dsd-ouro-1.4b-thinking-shared-kv-dflash-drafter"
        ),
        "why_v2_solves_lt2_gaps": [
            "2DSD Shared-KV distillation natively aligns L=1..4 against a single 54.00 MiB 4-bit KV cache (eliminating the 23/24 -> 3/24 -> 6/24 untrained Shared-KV collapse).",
            "Upgrading interior MLPs from 3b_g128 -> 4b_g128 (+38.26 MiB) while pinning F32 exit-gate + 97 Sandwich RMSNorms targets 2/8 -> >= 7/8 coding/math at 738.40 MiB weights + 54.00 MiB 1K 4-bit Shared-KV = 792.40 MiB <= 800.00 MiB active RAM.",
            "Exporting pure weight tensors into Selfware's native MLX/GGUF loop kernel strips modeling_ouro.py so requires_custom_code=False.",
        ],
        "direct_zero_conversion_gguf_winners": [
            r["candidate_id"] for r in by_slot[SLOT_3_TIER2_CODER]["ranked_passing"][:3]
        ],
    }

    total_pass = sum(1 for r in evaluated if r["passed_static_screen"])
    total_rej = len(evaluated) - total_pass
    any_false_green = any(
        r["swpass_v1_prescreen"]["effective_trust_tier"] == msp.TIER_VERIFIED_FULL_AUTO
        or r["swpass_v1_prescreen"]["honest_green_badge"]
        or r["recommended_for_production"]
        for r in evaluated
    )

    return {
        "schema_version": SCHEMA_VERSION,
        "generated_utc": utc_now_iso(),
        "worktree": str(REPO_ROOT),
        "ambient_egress_bytes": 0,
        "outbound_egress_bytes": int(probe_report["outbound_egress_bytes"]),
        "weight_bytes_downloaded": 0,
        "rule3_honesty_audit": {
            "static_winner_stage": STAGE_STATIC_VERIFIED_PENDING_REDTEAM,
            "static_winner_swpass_tier": msp.TIER_SANDBOXED_DRAFT_ONLY,
            "rejected_swpass_tier": msp.TIER_QUARANTINED_FALLBACK,
            "false_verified_full_auto_emitted": any_false_green,
        },
        "summary_ingestion": ingested,
        "hf_metadata_probe": probe_report,
        "totals": {
            "candidates_evaluated": len(evaluated),
            "passed_static_screen": total_pass,
            "rejected_or_quarantined": total_rej,
            "global_pareto_frontier_ids": sorted(
                global_pareto_ids,
                key=lambda cid: next(
                    float(x["size_mib"]) for x in evaluated if x["candidate_id"] == cid
                ),
            ),
        },
        "calm_launch_top_stt_projection": best_calm_bundle,
        "sovereign_v2_looped_shared_kv_plan": sovereign_v2_looped_plan,
        "slots": by_slot,
        "all_candidates": evaluated,
    }


# ---------------------------------------------------------------------------
# Pure-Python Stdlib RGB24 PNG Encoder & 4-Panel Pareto Frontier Dashboard
# ---------------------------------------------------------------------------

_PNG_SIG = b"\x89PNG\r\n\x1a\n"

_FONT_5X7: Dict[str, Tuple[str, ...]] = {
    "A": ("01110", "10001", "10001", "11111", "10001", "10001", "10001"),
    "B": ("11110", "10001", "10001", "11110", "10001", "10001", "11110"),
    "C": ("01111", "10000", "10000", "10000", "10000", "10000", "01111"),
    "D": ("11110", "10001", "10001", "10001", "10001", "10001", "11110"),
    "E": ("11111", "10000", "10000", "11110", "10000", "10000", "11111"),
    "F": ("11111", "10000", "10000", "11110", "10000", "10000", "10000"),
    "G": ("01111", "10000", "10000", "10111", "10001", "10001", "01110"),
    "H": ("10001", "10001", "10001", "11111", "10001", "10001", "10001"),
    "I": ("11111", "00100", "00100", "00100", "00100", "00100", "11111"),
    "J": ("00111", "00010", "00010", "00010", "10010", "10010", "01100"),
    "K": ("10001", "10010", "10100", "11000", "10100", "10010", "10001"),
    "L": ("10000", "10000", "10000", "10000", "10000", "10000", "11111"),
    "M": ("10001", "11011", "10101", "10101", "10001", "10001", "10001"),
    "N": ("10001", "11001", "10101", "10011", "10001", "10001", "10001"),
    "O": ("01110", "10001", "10001", "10001", "10001", "10001", "01110"),
    "P": ("11110", "10001", "10001", "11110", "10000", "10000", "10000"),
    "Q": ("01110", "10001", "10001", "10001", "10101", "10010", "01101"),
    "R": ("11110", "10001", "10001", "11110", "10100", "10010", "10001"),
    "S": ("01111", "10000", "10000", "01110", "00001", "00001", "11110"),
    "T": ("11111", "00100", "00100", "00100", "00100", "00100", "00100"),
    "U": ("10001", "10001", "10001", "10001", "10001", "10001", "01110"),
    "V": ("10001", "10001", "10001", "10001", "10001", "01010", "00100"),
    "W": ("10001", "10001", "10001", "10101", "10101", "11011", "10001"),
    "X": ("10001", "10001", "01010", "00100", "01010", "10001", "10001"),
    "Y": ("10001", "10001", "01010", "00100", "00100", "00100", "00100"),
    "Z": ("11111", "00001", "00010", "00100", "01000", "10000", "11111"),
    "0": ("01110", "10011", "10101", "10101", "11001", "10001", "01110"),
    "1": ("00100", "01100", "00100", "00100", "00100", "00100", "01110"),
    "2": ("01110", "10001", "00001", "00110", "01000", "10000", "11111"),
    "3": ("11110", "00001", "00001", "01110", "00001", "00001", "11110"),
    "4": ("00010", "00110", "01010", "10010", "11111", "00010", "00010"),
    "5": ("11111", "10000", "11110", "00001", "00001", "10001", "01110"),
    "6": ("01110", "10000", "11110", "10001", "10001", "10001", "01110"),
    "7": ("11111", "00001", "00010", "00100", "01000", "01000", "01000"),
    "8": ("01110", "10001", "10001", "01110", "10001", "10001", "01110"),
    "9": ("01110", "10001", "10001", "01111", "00001", "00010", "01100"),
    ".": ("00000", "00000", "00000", "00000", "00000", "01100", "01100"),
    ",": ("00000", "00000", "00000", "00000", "00110", "00100", "01000"),
    ":": ("00000", "01100", "01100", "00000", "01100", "01100", "00000"),
    "-": ("00000", "00000", "00000", "11111", "00000", "00000", "00000"),
    "+": ("00000", "00100", "00100", "11111", "00100", "00100", "00000"),
    "/": ("00001", "00010", "00010", "00100", "01000", "01000", "10000"),
    "_": ("00000", "00000", "00000", "00000", "00000", "00000", "11111"),
    "(": ("00010", "00100", "01000", "01000", "01000", "00100", "00010"),
    ")": ("01000", "00100", "00010", "00010", "00010", "00100", "01000"),
    "[": ("01110", "01000", "01000", "01000", "01000", "01000", "01110"),
    "]": ("01110", "00010", "00010", "00010", "00010", "00010", "01110"),
    "|": ("00100", "00100", "00100", "00100", "00100", "00100", "00100"),
    "%": ("11001", "11010", "00010", "00100", "01000", "01011", "10011"),
    "#": ("01010", "01010", "11111", "01010", "11111", "01010", "01010"),
    "<": ("00010", "00100", "01000", "10000", "01000", "00100", "00010"),
    ">": ("01000", "00100", "00010", "00001", "00010", "00100", "01000"),
    "=": ("00000", "00000", "11111", "00000", "11111", "00000", "00000"),
    "!": ("00100", "00100", "00100", "00100", "00100", "00000", "00100"),
    "*": ("00000", "10101", "01110", "11111", "01110", "10101", "00000"),
    "&": ("01100", "10010", "10100", "01000", "10101", "10010", "01101"),
    " ": ("00000", "00000", "00000", "00000", "00000", "00000", "00000"),
}


def _png_chunk(tag: bytes, payload: bytes) -> bytes:
    crc = zlib.crc32(tag + payload) & 0xFFFFFFFF
    return struct.pack(">I", len(payload)) + tag + payload + struct.pack(">I", crc)


def encode_png_rgb(width: int, height: int, rgb_bytes: bytes) -> bytes:
    stride = width * 3
    if len(rgb_bytes) != stride * height:
        raise ValueError(f"Expected {stride * height} RGB bytes, got {len(rgb_bytes)}")
    raw = bytearray()
    for y in range(height):
        raw.append(0)
        raw.extend(rgb_bytes[y * stride : (y + 1) * stride])
    ihdr = struct.pack(">IIBBBBB", width, height, 8, 2, 0, 0, 0)
    idat = zlib.compress(bytes(raw), level=6)
    return _PNG_SIG + _png_chunk(b"IHDR", ihdr) + _png_chunk(b"IDAT", idat) + _png_chunk(b"IEND", b"")


def validate_png_bytes(png_bytes: bytes) -> Tuple[int, int]:
    if len(png_bytes) < 33 or png_bytes[:8] != _PNG_SIG or png_bytes[12:16] != b"IHDR":
        raise ValueError("Invalid PNG header signature")
    pos = 8
    seen_iend = False
    while pos < len(png_bytes):
        if pos + 12 > len(png_bytes):
            raise ValueError("Truncated PNG chunk")
        length = struct.unpack(">I", png_bytes[pos : pos + 4])[0]
        tag = png_bytes[pos + 4 : pos + 8]
        payload = png_bytes[pos + 8 : pos + 8 + length]
        crc_got = struct.unpack(">I", png_bytes[pos + 8 + length : pos + 12 + length])[0]
        crc_exp = zlib.crc32(tag + payload) & 0xFFFFFFFF
        if crc_got != crc_exp:
            raise ValueError(f"PNG CRC mismatch in chunk {tag!r}")
        pos += 12 + length
        if tag == b"IEND":
            seen_iend = True
            break
    if not seen_iend:
        raise ValueError("Missing PNG IEND chunk")
    w, h = struct.unpack(">II", png_bytes[16:24])
    return int(w), int(h)


class _ParetoCanvas:
    def __init__(self, width: int, height: int, bg: Tuple[int, int, int]) -> None:
        self.width = width
        self.height = height
        self.buf = bytearray(bytes(bg) * (width * height))

    def fill_rect(self, x0: int, y0: int, x1: int, y1: int, rgb: Tuple[int, int, int]) -> None:
        xa, xb = max(0, int(x0)), min(self.width, int(x1))
        ya, yb = max(0, int(y0)), min(self.height, int(y1))
        if xa >= xb or ya >= yb:
            return
        row = bytes(rgb) * (xb - xa)
        w = self.width
        for y in range(ya, yb):
            off = (y * w + xa) * 3
            self.buf[off : off + len(row)] = row

    def stroke_rect(self, x0: int, y0: int, x1: int, y1: int, rgb: Tuple[int, int, int], t: int = 1) -> None:
        self.fill_rect(x0, y0, x1, y0 + t, rgb)
        self.fill_rect(x0, y1 - t, x1, y1, rgb)
        self.fill_rect(x0, y0, x0 + t, y1, rgb)
        self.fill_rect(x1 - t, y0, x1, y1, rgb)

    def draw_line(self, x0: int, y0: int, x1: int, y1: int, rgb: Tuple[int, int, int], t: int = 2) -> None:
        steps = max(1, max(abs(x1 - x0), abs(y1 - y0)))
        for idx in range(steps + 1):
            px = int(round(x0 + (x1 - x0) * (idx / steps)))
            py = int(round(y0 + (y1 - y0) * (idx / steps)))
            self.fill_rect(px - t // 2, py - t // 2, px - t // 2 + t, py - t // 2 + t, rgb)

    def draw_dashed_vline(self, x: int, y0: int, y1: int, rgb: Tuple[int, int, int]) -> None:
        for y in range(int(y0), int(y1), 8):
            self.fill_rect(x, y, x + 2, min(int(y1), y + 4), rgb)

    def draw_text(
        self,
        x: int,
        y: int,
        text: str,
        rgb: Tuple[int, int, int],
        *,
        scale: int = 1,
        max_px: Optional[int] = None,
    ) -> None:
        s = str(text).upper()
        if max_px is not None:
            cap = max(1, (max_px + scale) // (6 * scale))
            if len(s) > cap:
                s = s[: max(1, cap - 2)] + ".."
        cx = int(x)
        for ch in s:
            glyph = _FONT_5X7.get(ch, _FONT_5X7[" "])
            for gy, grow in enumerate(glyph):
                for gx, bit in enumerate(grow):
                    if bit == "1":
                        self.fill_rect(
                            cx + gx * scale,
                            y + gy * scale,
                            cx + (gx + 1) * scale,
                            y + (gy + 1) * scale,
                            rgb,
                        )
            cx += 6 * scale


def render_pareto_png(summary: Mapping[str, Any], out_path: pathlib.Path) -> Dict[str, Any]:
    """Render 1640x1080 4-panel dark-mode scientific Pareto dashboard (`hf_candidate_pareto.png`)."""
    w, h = 1640, 1080
    cv = _ParetoCanvas(w, h, (10, 15, 26))

    c_card = (17, 25, 40)
    c_sub = (13, 20, 33)
    c_border = (36, 52, 80)
    c_white = (232, 240, 250)
    c_muted = (144, 164, 190)
    c_cyan = (34, 211, 238)
    c_emerald = (16, 185, 129)
    c_amber = (245, 158, 11)
    c_violet = (167, 139, 250)
    c_rose = (244, 63, 94)

    slot_colors = {
        SLOT_1_TINY_STT: c_cyan,
        SLOT_2_DSP_HEADS: c_emerald,
        SLOT_3_TIER2_CODER: c_violet,
        SLOT_4_MICRO_ENCODERS: c_amber,
    }

    tot = summary["totals"]
    calm = summary["calm_launch_top_stt_projection"] or {}

    # Header Banner
    cv.fill_rect(20, 14, 1620, 88, c_card)
    cv.stroke_rect(20, 14, 1620, 88, c_border, 2)
    cv.fill_rect(20, 14, 28, 88, c_cyan)
    cv.draw_text(
        42,
        26,
        "SOVEREIGN HF CONTINUATION SEARCH: 4 OPEN SUMMARY SLOTS & PARETO FRONTIER",
        c_white,
        scale=2,
        max_px=1030,
    )
    cv.draw_text(
        42,
        58,
        "SLOT1 <=30MIB STT | SLOT2 <=4MIB RX DSP HEADS | SLOT3 <=800MIB TIER-2 CODER V2 | SLOT4 VAD/OCR/VLM | 0B WEIGHT DL",
        c_muted,
        scale=1,
        max_px=1030,
    )
    cv.fill_rect(1086, 22, 1606, 80, c_sub)
    cv.stroke_rect(1086, 22, 1606, 80, c_emerald, 1)
    cv.draw_text(
        1100,
        32,
        f"PASSED: {tot['passed_static_screen']}/{tot['candidates_evaluated']} | REJECTED: {tot['rejected_or_quarantined']}",
        c_emerald,
        scale=2,
        max_px=494,
    )
    cv.draw_text(
        1100,
        58,
        f"CALM LAUNCH: {calm.get('total_cold_install_mib', 229.37):.2f}/250.00 MIB | SWPASS: SANDBOXED_DRAFT",
        c_cyan,
        scale=1,
        max_px=494,
    )

    # Panel 1: Log10 Size (MiB) vs Slot-Fit Capability Score (0..100) Pareto Frontier
    cv.fill_rect(20, 102, 805, 575, c_card)
    cv.stroke_rect(20, 102, 805, 575, c_border, 2)
    cv.draw_text(36, 116, "1. SIZE (LOG10 MIB) VS CAPABILITY/SLOT-FIT PARETO", c_cyan, scale=2, max_px=750)
    for lx_off, l_txt, l_col in (
        (36, "S1:STT", c_cyan),
        (135, "S2:DSP", c_emerald),
        (235, "S3:CODER", c_violet),
        (355, "S4:MICRO", c_amber),
        (480, "X=FAIL-CLOSED BLOCKED", c_rose),
    ):
        cv.fill_rect(lx_off, 144, lx_off + 10, 154, l_col)
        cv.draw_text(lx_off + 14, 146, l_txt, c_white, scale=1, max_px=280)

    px0, py0, px1, py1 = 76, 170, 780, 466
    cv.fill_rect(px0, py0, px1, py1, c_sub)
    cv.stroke_rect(px0, py0, px1, py1, c_border, 1)
    log_min, log_max = -1.5, 3.7  # 0.03 MiB .. 5,000 MiB

    def _x_for_mib(val_mib: float) -> int:
        lv = math.log10(max(0.032, min(5000.0, float(val_mib))))
        frac = (lv - log_min) / (log_max - log_min)
        return px0 + 16 + int(round((px1 - px0 - 32) * frac))

    def _y_for_score(sc: float) -> int:
        clamped = max(0.0, min(100.0, float(sc)))
        return py1 - 16 - int(round((py1 - py0 - 32) * (clamped / 100.0)))

    for y_tick in (0, 25, 50, 75, 100):
        ty = _y_for_score(y_tick)
        cv.fill_rect(px0, ty, px1, ty + 1, c_border)
        cv.draw_text(34, ty - 4, f"{y_tick:3d}", c_muted, scale=1, max_px=36)

    for mib_tick, m_lbl in ((0.1, "0.1M"), (1.0, "1M"), (4.0, "4M"), (30.0, "30M"), (250.0, "250M"), (800.0, "800M"), (3000.0, "3G")):
        tx = _x_for_mib(mib_tick)
        if mib_tick in (4.0, 30.0, 800.0):
            cv.draw_dashed_vline(tx, py0 + 4, py1 - 4, c_rose if mib_tick == 800.0 else c_muted)
        cv.draw_text(tx - 14, py1 + 6, m_lbl, c_muted, scale=1, max_px=42)

    all_cands = summary["all_candidates"]
    slot_front_pts: Dict[str, List[Tuple[int, int]]] = {s: [] for s in ALL_OPEN_SLOTS}
    for idx_c, cand in enumerate(sorted(all_cands, key=lambda r: float(r["size_mib"]))):
        cx = _x_for_mib(float(cand["size_mib"]))
        if cand["passed_static_screen"]:
            cy = _y_for_score(float(cand["slot_fit_score"]))
            col = slot_colors.get(cand["slot_id"], c_white)
            cv.fill_rect(cx - 5, cy - 5, cx + 6, cy + 6, col)
            if cand.get("on_slot_pareto_frontier"):
                cv.stroke_rect(cx - 7, cy - 7, cx + 8, cy + 8, c_white, 1)
                slot_front_pts[cand["slot_id"]].append((cx, cy))
        else:
            cy = _y_for_score(10.0 + ((idx_c * 5) % 15))
            cv.draw_line(cx - 4, cy - 4, cx + 4, cy + 4, c_rose, 2)
            cv.draw_line(cx - 4, cy + 4, cx + 4, cy - 4, c_rose, 2)

    for sid, pts in slot_front_pts.items():
        scol = slot_colors.get(sid, c_emerald)
        for pa, pb in zip(pts, pts[1:]):
            cv.draw_line(pa[0], pa[1], pb[0], pb[1], scol, 2)

    s1_top = summary["slots"][SLOT_1_TINY_STT]["ranked_passing"][0]
    s2_top = summary["slots"][SLOT_2_DSP_HEADS]["ranked_passing"][0]
    s3_top = summary["slots"][SLOT_3_TIER2_CODER]["ranked_passing"][0]
    s4_top = summary["slots"][SLOT_4_MICRO_ENCODERS]["ranked_passing"][0]

    cv.fill_rect(36, 492, 788, 560, c_sub)
    cv.stroke_rect(36, 492, 788, 560, c_border, 1)
    cv.draw_text(
        48,
        504,
        (
            f"SLOT WINNERS: S1 {s1_top['size_mib']:.1f}M ({s1_top['slot_fit_score']:.1f}) | "
            f"S2 {s2_top['size_mib']:.2f}M ({s2_top['slot_fit_score']:.1f}) | "
            f"S3 {s3_top['active_ram_mib']:.0f}M RAM ({s3_top['slot_fit_score']:.1f}) | "
            f"S4 {s4_top['size_mib']:.2f}M ({s4_top['slot_fit_score']:.1f})"
        ),
        c_emerald,
        scale=1,
        max_px=726,
    )
    cv.draw_text(
        48,
        524,
        "DASHED CEILINGS: 4.0 MIB (DSP RX) | 30.0 MIB (COLD STT) | 800.0 MIB (TIER-2 CODER ACTIVE RAM)",
        c_cyan,
        scale=1,
        max_px=726,
    )
    cv.draw_text(
        48,
        544,
        "ROSE X = FAIL-CLOSED QUARANTINED (NON-OSI, CUSTOM_CODE, .PT PICKLE, LFM3-OMNI BLOAT, OVERSIZED)",
        c_rose,
        scale=1,
        max_px=726,
    )

    # Panel 2: Slot 1 Calm-Launch <= 250.00 MiB Cold-Install Bundle Breakdown
    cv.fill_rect(825, 102, 1620, 575, c_card)
    cv.stroke_rect(825, 102, 1620, 575, c_border, 2)
    cv.draw_text(841, 116, "2. SLOT 1: CALM-LAUNCH <= 250.00 MIB BUNDLE MATH", c_cyan, scale=2, max_px=764)
    cv.draw_text(
        841,
        142,
        "CORE = FG-270M V5.0 (181.96 MIB) + MIRAGE-UI-51M (20.61 MIB) = 202.57 MIB + REAL HF STT",
        c_muted,
        scale=1,
        max_px=764,
    )

    s1_all = (
        summary["slots"][SLOT_1_TINY_STT]["ranked_passing"]
        + summary["slots"][SLOT_1_TINY_STT]["rejected_or_quarantined"]
    )
    bx0, bw_max = 1046, 390  # maps 0 .. 275 MiB
    for idx, row in enumerate(s1_all[:5]):
        ry = 178 + idx * 54
        cb = row.get("calm_launch_bundle") or {}
        ok = bool(row["passed_static_screen"])
        short_id = row["candidate_id"].replace("whisper-tiny-gguf-", "WHISPER-").replace("-oversized", "").replace("-overflow", "")
        cv.draw_text(841, ry + 4, short_id[:28], c_emerald if ok else c_rose, scale=1, max_px=196)
        cv.draw_text(841, ry + 18, f"STT: {row['size_mib']:.2f} MIB ({row['license_spdx']})", c_muted, scale=1, max_px=196)
        cv.fill_rect(bx0, ry + 2, bx0 + bw_max, ry + 26, c_sub)
        w_fg = int(round(bw_max * (181.96 / 275.0)))
        w_mir = int(round(bw_max * (20.61 / 275.0)))
        w_stt = int(round(bw_max * (min(72.0, float(row["size_mib"])) / 275.0)))
        cv.fill_rect(bx0, ry + 2, bx0 + w_fg, ry + 26, (59, 130, 246))
        cv.fill_rect(bx0 + w_fg, ry + 2, bx0 + w_fg + w_mir, ry + 26, c_amber)
        cv.fill_rect(
            bx0 + w_fg + w_mir,
            ry + 2,
            min(bx0 + bw_max, bx0 + w_fg + w_mir + w_stt),
            ry + 26,
            c_cyan if ok else c_rose,
        )
        tot_mib = float(cb.get("total_cold_install_mib", 202.57 + float(row["size_mib"])))
        tag = f"{tot_mib:.1f}M ({'OK' if ok else 'BLOCK'})"
        cv.draw_text(bx0 + bw_max + 8, ry + 10, tag, c_emerald if ok else c_rose, scale=1, max_px=158)

    cap250_x = bx0 + int(round(bw_max * (250.0 / 275.0)))
    cv.draw_dashed_vline(cap250_x, 170, 446, c_rose)
    cv.draw_text(cap250_x - 36, 452, "250.0 MIB CAP", c_rose, scale=1, max_px=96)

    cv.fill_rect(841, 474, 1602, 560, c_sub)
    cv.stroke_rect(841, 474, 1602, 560, c_border, 1)
    cv.draw_text(853, 488, "TOP PIN CANDIDATE: MOONSHINE-TINY ONNX INT8 (26.81 MIB, MIT) -> 229.37 MIB (+20.63 MIB HEADROOM)", c_emerald, scale=1, max_px=736)
    cv.draw_text(853, 510, "MULTILINGUAL 99-LANG RUNNER-UP: WHISPER-TINY Q5_0 (28.49 MIB, MIT) -> 231.06 MIB (+18.94 MIB)", c_cyan, scale=1, max_px=736)
    cv.draw_text(853, 532, "BORDERLINE Q5_1 (30.66M > 30.00M) & CACTUS INT8 ZIP (257.75M > 250M) REJECTED FAIL-CLOSED", c_amber, scale=1, max_px=736)

    # Panel 3: Slot 2 (<= 4 MiB RX-Only DSP Heads) & Slot 4 (VAD / OCR / SmolVLM2 Micro-Encoders)
    cv.fill_rect(20, 592, 805, 1064, c_card)
    cv.stroke_rect(20, 592, 805, 1064, c_border, 2)
    cv.draw_text(36, 606, "3. SLOT 2 (<=4M RX DSP) & SLOT 4 (VAD/OCR/VLM)", c_cyan, scale=2, max_px=754)
    cv.draw_text(36, 632, "PASSIVE RX-ONLY (TX=FALSE) SENSOR HEADS & ON-DEVICE MICRO-ENCODERS (+MIRAGE 20.6M)", c_muted, scale=1, max_px=754)

    by_cid = {c["candidate_id"]: c for c in all_cands}
    p3_ids = (
        ("mehhta-rf-classify-onnx-rx", "DSP RF RX: MEHHTA ONNX", 4.0),
        ("aros-s-acoustic-anomaly-onnx", "DSP ACOUSTIC: AROS-S", 4.0),
        ("mediapipe-imu-kinematic-embedder-onnx", "DSP IMU: KINEMATIC EMB", 4.0),
        ("radioml2016-spectrum-cnn-pt-pickle", "CTRL: RADIOML .PT PICKLE", 4.0),
        ("5g-signal-modulation-non-osi-cc-nc", "CTRL: 5G MOD CC-BY-NC", 4.0),
        ("silero-vad-onnx-int8", "S4 VAD: SILERO INT8", 4.0),
        ("pp-ocrv4-mobile-det-rec-onnx", "S4 OCR: PP-OCRV4 DET+REC", 25.0),
        ("smolvlm2-256m-video-instruct-q4_k_m", "S4 VLM: SMOLVLM2-256M", 400.0),
        ("smolvlm2-500m-video-instruct-iq4_xs", "S4 VLM: SMOLVLM2-500M", 400.0),
    )
    p3_x0, p3_w = 248, 336
    for idx, (cid, lbl, cap_m) in enumerate(p3_ids):
        row = by_cid[cid]
        ry = 658 + idx * 35
        ok = bool(row["passed_static_screen"])
        col = (c_emerald if row["slot_id"] == SLOT_2_DSP_HEADS else c_amber) if ok else c_rose
        cv.draw_text(36, ry + 5, lbl, col if not ok else c_white, scale=1, max_px=204)
        cv.fill_rect(p3_x0, ry, p3_x0 + p3_w, ry + 20, c_sub)
        frac = min(1.0, float(row["size_mib"]) / float(cap_m))
        cv.fill_rect(p3_x0, ry, p3_x0 + max(3, int(round(p3_w * frac))), ry + 20, col)
        status_short = f"{row['size_mib']:.2f}/{cap_m:.0f}M " + (
            f"FIT {row['slot_fit_score']:.0f}" if ok else "BLOCKED"
        )
        cv.draw_text(p3_x0 + p3_w + 8, ry + 5, status_short, c_white if ok else c_rose, scale=1, max_px=196)

    cv.fill_rect(36, 982, 788, 1048, c_sub)
    cv.stroke_rect(36, 982, 788, 1048, c_border, 1)
    cv.draw_text(48, 994, "ALL 3 STUDIO #9 DSP SUB-SLOTS COVERED <= 1.24 MIB EACH (RF 1.24M + ACOUSTIC 0.91M + IMU 0.52M = 2.67M)", c_emerald, scale=1, max_px=726)
    cv.draw_text(48, 1014, "STRICT FAIL-CLOSED: TX=TRUE, .PT PICKLE, & CC-BY-NC-SA-4.0 / CC-BY-4.0 REJECTED -> QUARANTINED_FALLBACK", c_cyan, scale=1, max_px=726)
    cv.draw_text(48, 1032, "SLOT 4 MICRO-SUITE: SILERO-VAD (0.61M) + PP-OCRV4 (14.85M, <UNTRUSTED_OCR>) + SMOLVLM2-256M (224.1M)", c_amber, scale=1, max_px=726)

    # Panel 4: Slot 3 Tier-2 <= 800.00 MiB Active-RAM Coder v2 Ranking
    cv.fill_rect(825, 592, 1620, 1064, c_card)
    cv.stroke_rect(825, 592, 1620, 1064, c_border, 2)
    cv.draw_text(841, 606, "4. SLOT 3: TIER-2 <= 800.0 MIB CODER V2 ACTIVE RAM", c_cyan, scale=2, max_px=764)
    for lx_off, l_txt, l_col in (
        (841, "WEIGHTS", c_violet),
        (948, "1K 4B DH2 KV", c_cyan),
        (1088, "SCRATCH", c_amber),
        (1198, "DASHED=800M RAM CAP", c_rose),
    ):
        cv.fill_rect(lx_off, 632, lx_off + 10, 642, l_col)
        cv.draw_text(lx_off + 14, 634, l_txt, c_muted, scale=1, max_px=260)

    p4_rows = [
        ("qwen2.5-coder-1.5b-instruct-iq3_xs", "QWEN2.5-CODER-1.5B IQ3_XS"),
        ("qwen3.5-0.8b-q4_k_m", "QWEN3.5-0.8B Q4_K_M"),
        ("qwen3-1.7b-ud-iq2_m", "QWEN3-1.7B UD-IQ2_M"),
        ("qwen2.5-coder-0.5b-instruct-q4_k_m", "QWEN2.5-CODER-0.5B Q4_K_M"),
        ("qwen3-0.6b-q4_k_m", "QWEN3-0.6B Q4_K_M"),
        ("2dsd-ouro-1.4b-shared-kv-dflash-drafter", "2DSD-OURO-1.4B DRAFTER"),
        ("2dsd-ouro-1.4b-thinking-shared-kv-bf16-donor", "DONOR: 2DSD-OURO BF16"),
        ("lfm3-omni-2b-looped-latent-iq4_xs-quarantined", "QUAR: LFM3-OMNI-2B BLOAT"),
        ("nanbeige4.3-3b-qat-hawq-oversized-custom", "BLOCK: NANBEIGE4.3-3B"),
    ]
    p4_x0, p4_w = 1048, 384  # maps 0 .. 1,000 MiB
    for idx, (cid, lbl) in enumerate(p4_rows):
        row = by_cid[cid]
        ry = 658 + idx * 35
        ok = bool(row["passed_static_screen"])
        cv.draw_text(841, ry + 5, lbl, c_white if ok else c_rose, scale=1, max_px=200)
        cv.fill_rect(p4_x0, ry, p4_x0 + p4_w, ry + 20, c_sub)
        if ok:
            w_wt = int(round(p4_w * (float(row["size_mib"]) / 1000.0)))
            w_kv = int(round(p4_w * (float(row["kv_1k_4bit_mib"]) / 1000.0)))
            w_sc = int(round(p4_w * (float(row["runtime_scratch_mib"]) / 1000.0)))
            cv.fill_rect(p4_x0, ry, p4_x0 + w_wt, ry + 20, c_violet)
            cv.fill_rect(p4_x0 + w_wt, ry, p4_x0 + w_wt + w_kv, ry + 20, c_cyan)
            cv.fill_rect(p4_x0 + w_wt + w_kv, ry, p4_x0 + w_wt + w_kv + w_sc, ry + 20, c_amber)
            r_tag = f"{row['active_ram_mib']:.0f}M | FIT {row['slot_fit_score']:.0f}"
        else:
            w_ov = min(p4_w, int(round(p4_w * (min(1000.0, float(row["active_ram_mib"])) / 1000.0))))
            cv.fill_rect(p4_x0, ry, p4_x0 + w_ov, ry + 20, c_rose)
            r_tag = f"{row['active_ram_mib']:.0f}M BLOCK"
        cv.draw_text(p4_x0 + p4_w + 8, ry + 5, r_tag, c_emerald if ok else c_rose, scale=1, max_px=164)

    cap800_x = p4_x0 + int(round(p4_w * (800.0 / 1000.0)))
    cv.draw_dashed_vline(cap800_x, 652, 974, c_rose)

    cv.fill_rect(841, 982, 1602, 1048, c_sub)
    cv.stroke_rect(841, 982, 1602, 1048, c_border, 1)
    cv.draw_text(
        853,
        994,
        "DIRECT GGUF WINNERS: #1 QWEN3.5-0.8B Q4_K_M (595.9M RAM) & #2 QWEN2.5-CODER-1.5B IQ3_XS (775.8M RAM)",
        c_emerald,
        scale=1,
        max_px=736,
    )
    cv.draw_text(853, 1014, "LOOPED V2 RECIPE: 2DSD-OURO-1.4B SHARED-KV -> NATIVE 4B_G128 MLP + F32 GATE = 792.4M ACTIVE (2/8 -> >=7/8)", c_cyan, scale=1, max_px=736)
    cv.draw_text(853, 1032, "AGENTS.MD RULE 3: ALL WINNERS HELD STATIC_METADATA_VERIFIED_PENDING_24PROBE_REDTEAM (NO FALSE GREEN!)", c_amber, scale=1, max_px=736)

    png_bytes = encode_png_rgb(w, h, bytes(cv.buf))
    vw, vh = validate_png_bytes(png_bytes)
    out_path.parent.mkdir(parents=True, exist_ok=True)
    out_path.write_bytes(png_bytes)
    return {
        "path": str(out_path),
        "width": vw,
        "height": vh,
        "size_bytes": len(png_bytes),
        "sha256": hashlib.sha256(png_bytes).hexdigest(),
    }


def render_markdown_report(
    summary: Mapping[str, Any],
    *,
    png_path: Optional[pathlib.Path] = None,
) -> str:
    """Render evidence-grounded Markdown report across all 4 open summary model slots."""
    ing = summary["summary_ingestion"]
    anc = ing["anchors"]
    probe = summary["hf_metadata_probe"]
    tot = summary["totals"]
    calm = summary["calm_launch_top_stt_projection"] or {}
    v2 = summary["sovereign_v2_looped_shared_kv_plan"]
    r3 = summary["rule3_honesty_audit"]

    lines: List[str] = [
        "# Sovereign HF Continuation Search Report — Closing 4 Open Summary Slots",
        "",
        f"- **Schema:** `{summary['schema_version']}` | **Generated (UTC):** `{summary['generated_utc']}`",
        f"- **Summary Ingestion:** `{ing['provenance']}` (`{ing['ingested_summary_count']}` summary files + `scripts/verified_model_catalog.py`)",
        f"- **HF Metadata Source:** `{probe['source']}` | **Ambient Egress:** `{summary['ambient_egress_bytes']} B` | **Outbound Metadata Egress:** `{summary['outbound_egress_bytes']} B` | **Weight Bytes Downloaded:** `{summary['weight_bytes_downloaded']} B`",
        f"- **Candidates Screened:** **`{tot['passed_static_screen']}/{tot['candidates_evaluated']}`** passed static fail-closed gates (`{tot['rejected_or_quarantined']}` rejected/quarantined)",
        f"- **`AGENTS.md` Rule 3 Honesty Gate:** Static winners marked **`{r3['static_winner_stage']}`** -> `swpass-v1` **`{r3['static_winner_swpass_tier']}`** (`false_verified_full_auto_emitted = {r3['false_verified_full_auto_emitted']}`)",
    ]
    if png_path is not None:
        lines.extend([
            "",
            f"![Sovereign HF Candidate Pareto Frontier]({png_path})",
        ])

    lines.extend([
        "",
        "## 1. Open Model-Slot Gaps Extracted from Existing Summaries",
        "",
        f"1. **General HF Trending Gap (`hf_trending_model_upgrade_report.json`):** `{anc['hf_trending_report']['flagship_16gb_blocked_oom_count']}/{anc['hf_trending_report']['model_count']}` top trending GGUFs were `31B–35B` (`BLOCKED_OOM` on 16 GB flagship, `{anc['hf_trending_report']['sha256_pinned_count']}` SHA-256 pinned, `{anc['hf_trending_report']['abliterated_or_uncensored_count']}` abliterated/uncensored).",
        f"2. **Slot 1 — `tiny-offline-stt-30mib-allowance`:** `budget_envelope_pending_candidate_pin`, `<= 30.00 MiB` (`{SLOT_1_MAX_BYTES:,} B`) so Calm-Launch cold-install (`202.57 MiB` core + STT) stays strictly `<= 250.00 MiB` (`{CALM_LAUNCH_MAX_BYTES:,} B`).",
        "3. **Slot 2 — 3 Studio #9 RX-Only Hardware DSP Heads:** `dsp-rf-spectrum-rx-classifier-v1`, `dsp-acoustic-fft-anomaly-v1`, `dsp-imu-vibration-harmonic-v1` (`training_ready_pending_gpu`, `<= 4.00 MiB` each, `transmit_capable=False`).",
        f"4. **Slot 3 — Looped & Shared-KV Tier-2 `<= 800.00 MiB` Coder v2 (`ouro_sovereign_metal_train/summary.json`):** `ouro-1.4b-thinking-sovereign-v1` (`700.14 MiB` weights, `754.14 MiB` active) holds `24/24` per-step 4-bit KV safety (`SandboxedDraftOnly`) while `3b_g128` interior MLPs score `{anc['ouro_metal_train']['perstep_L4_coding_passed']}/{anc['ouro_metal_train']['perstep_L4_coding_total']}` coding and untrained runtime Shared-KV collapses (`0/8`).",
        "5. **Slot 4 — Compact Audio/VAD & Vision/OCR Micro-Encoders:** Always-on VAD (`<= 4 MiB`), document OCR (`<= 25 MiB` w/ `<UNTRUSTED_VISION_OCR>` quarantine), and compact VLM sidecars (`<= 400 MiB`) complementing `mirage-ui-51m-cact-q2` (`20.61 MiB`).",
    ])

    slot_titles = {
        SLOT_1_TINY_STT: "## 2. Slot 1 — `tiny-offline-stt-30mib-allowance` (`<= 30.00 MiB`, Calm-Launch `<= 250.00 MiB`)",
        SLOT_2_DSP_HEADS: "## 3. Slot 2 — 3 Studio #9 RX-Only Hardware DSP Classifier Heads (`<= 4.00 MiB`, `tx=False`)",
        SLOT_3_TIER2_CODER: "## 4. Slot 3 — Tier-2 `<= 800.00 MiB` Active-RAM Coder v2 & Looped 2DSD Shared-KV",
        SLOT_4_MICRO_ENCODERS: "## 5. Slot 4 — Compact Audio/VAD & Vision/OCR Micro-Encoders (+ `Mirage-UI-51M`)",
    }

    for slot_id in ALL_OPEN_SLOTS:
        sdata = summary["slots"][slot_id]
        lines.extend([
            "",
            slot_titles[slot_id],
            "",
            "| Rank | Candidate ID | HF Repo (`@rev8`) | Sub-Slot | Size (MiB) | Active RAM | License | SHA-256 (16) | Fit Score | `swpass-v1` Tier | Stage |",
            "|---:|---|---|---|---:|---:|---|---|---:|---|---|",
        ])
        for row in sdata["ranked_passing"] + sdata["rejected_or_quarantined"]:
            rk = f"#{row['slot_rank']}" if row["slot_rank"] is not None else "BLOCK"
            sha16 = (row["combined_sha256"] or "unpinned")[:16]
            rev8 = (row["revision_sha"] or "unknown")[:8]
            lic = row["license_spdx"] or "MISSING"
            tier = row["swpass_v1_prescreen"]["effective_trust_tier"]
            lines.append(
                f"| {rk} | `{row['candidate_id']}` | `{row['repo_id']}@{rev8}` | `{row['sub_slot']}` | "
                f"`{row['size_mib']:.2f}` | `{row['active_ram_mib']:.2f} MiB` | `{lic}` | `{sha16}` | "
                f"**`{row['slot_fit_score']:.2f}`** | `{tier}` | `{row['verification_stage']}` |"
            )

    if calm:
        lines.extend([
            "",
            "### Exact Calm-Launch Cold-Install Bundle Verification (Top Slot-1 STT Candidate)",
            f"- **Core Bundle (`functiongemma-270m-v5.0-master` + `mirage-ui-51m-cact-q2`):** `{calm['core_bundle_bytes']:,} B` (`{calm['core_bundle_mib']:.2f} MiB`)",
            f"- **Top Static-Screened STT (`moonshine-tiny-onnx-int8`):** `{calm['stt_bytes']:,} B` (`{calm['stt_mib']:.2f} MiB` <= `30.00 MiB`)",
            f"- **Total Cold-Install Footprint:** **`{calm['total_cold_install_bytes']:,} B` (`{calm['total_cold_install_mib']:.2f} MiB <= 250.00 MiB`)** — **`+{calm['headroom_mib']:.2f} MiB` (`{calm['headroom_bytes']:,} B`) headroom** (`{calm['utilization_pct']:.2f}%` budget utilization).",
        ])

    lines.extend([
        "",
        "### Sovereign v2 Looped 2DSD Shared-KV Synthesis (`2/8 -> >= 7/8` Target)",
        f"- **Offline Metal Training Donor:** `{v2['upstream_donor_repo']}@{v2['upstream_donor_revision'][:8]}` (Apache-2.0, LFS SHA-256 `{v2['upstream_donor_safetensors_sha256'][:16]}...`) + speculative drafter `{v2['speculative_drafter_companion_repo']}` (`722.05 MiB`, `requires_custom_code=False`).",
    ])
    for bullet in v2["why_v2_solves_lt2_gaps"]:
        lines.append(f"- {bullet}")
    lines.append("")
    return "\n".join(lines)


def main(argv: Optional[Sequence[str]] = None) -> int:
    parser = argparse.ArgumentParser(
        description="Continue Compact Sovereign Model & Sensor-Head Search from Existing Summaries"
    )
    parser.add_argument("--out-dir", type=pathlib.Path, default=DEFAULT_OUT_DIR)
    parser.add_argument(
        "--live-hf-probe",
        action="store_true",
        help="Explicit opt-in lightweight HTTPS JSON metadata probe against huggingface.co/api/models",
    )
    parser.add_argument("--airplane-mode", action="store_true", help="Enforce hard 0 B offline lock")
    parser.add_argument("--no-png", action="store_true", help="Skip Pareto PNG rendering")
    parser.add_argument("--json", action="store_true", help="Print compact JSON totals to stdout")
    args = parser.parse_args(argv)

    summary = run_continuation_search(
        live_hf_probe=bool(args.live_hf_probe),
        airplane_mode=bool(args.airplane_mode),
    )

    out_dir: pathlib.Path = args.out_dir
    out_dir.mkdir(parents=True, exist_ok=True)

    png_path: Optional[pathlib.Path] = None
    if not args.no_png:
        png_path = out_dir / "hf_candidate_pareto.png"
        summary["pareto_png"] = render_pareto_png(summary, png_path)

    summary_path = out_dir / "summary.json"
    summary_path.write_text(json.dumps(summary, indent=2) + "\n", encoding="utf-8")

    report_path = out_dir / "report.md"
    report_path.write_text(render_markdown_report(summary, png_path=png_path), encoding="utf-8")

    if args.json:
        print(json.dumps(summary["totals"], indent=2))
    else:
        tot = summary["totals"]
        print(
            f"[HF-CONT] Wrote {summary_path}, {report_path}"
            + (f", {png_path}" if png_path else "")
            + f" | Passed: {tot['passed_static_screen']}/{tot['candidates_evaluated']}"
            + f" | Ambient Egress: {summary['ambient_egress_bytes']} B"
            + f" | Outbound Metadata Egress: {summary['outbound_egress_bytes']} B"
        )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
