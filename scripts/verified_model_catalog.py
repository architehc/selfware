#!/usr/bin/env python3
"""Verified On-Demand Sovereign Model Catalog for Selfware Mobile (iOS & Android).

100% Python 3.9+ standard-library only (hermetic bare-venv & CI safe).

Design invariants grounded in Core Lean 4 proofs & measured on-disk artifacts:
  1. Canonical typed catalog of on-device sovereign models & default-bundle assets:
       - `functiongemma-270m-v4.9-sovereign` (Tier 1 Voice/Tool Router)
       - `functiongemma-270m-v5.0-master`    (Tier 1 Master Certified Router, default bundle)
       - `lfm3-1.7b-gsq-iq4_xs_rco`          (Tier 2 Local Micro-App Coder)
       - `medgemma-2-e4b-local`              (Tier 3 Local Clinical/Vision Sidecar)
       - `mirage-ui-51m-cact-q2`             (Tier 1 Default-Bundle Vision Segmenter,
                                              21,611,043 B / 20.61 MiB, Apache-2.0, all 12 DGs)
     Plus first-class schemas for:
       - Optional Style-Pack LoRA Adapters (`lora-style-editorial`,
         `lora-style-tactile-industrial`, `lora-style-bento-play`,
         `lora-style-a11y-sunlight`; `<= 8.0 MiB`, `requires_safety_anchor=True`,
         honestly marked `training_ready_pending_gpu` until trained & SHA-256 pinned).
       - Optional Hardware DSP Heads (`dsp-rf-spectrum-rx-classifier-v1`,
         `dsp-acoustic-fft-anomaly-v1`, `dsp-imu-vibration-harmonic-v1`; strictly
         RX-only / `transmit_capable=False` fail-closed).
       - Calm Launch / Default-Bundle Budget Validator proving cold-install bundle
         (`FunctionGemma-270M` + `Mirage-UI-51M` + optional `~30 MB` / `<= 30 MiB`
         tiny offline STT) stays strictly within the `<= 250 MiB` mobile budget.
     Reads exact measured byte sizes & SHA-256 checksums dynamically from local
     GGUF summaries (`v4_9_sovereign_final_summary.json`,
     `v5_0_master_final_summary.json`, `benchmarks/mobile/model_benchmarks/summary.json`)
     when present, falling back to exact measured pinned catalog entries.
  2. Hardware RAM & disk preflight matching Lean 4 `HWI1`
     (`formal/HardwareSetupAndHumanPqAttestationBounds.lean`):
       - `< 700 MiB`  -> `blocked_insufficient_ram` (all models blocked)
       - `>= 700 MiB` -> Tier 1 Router (`functiongemma-270m-*`) & Default Vision (`mirage-ui-51m-cact-q2`)
       - `>= 1800 MiB`, `thermal <= 2`, (`plugged_in` or `battery >= 15`) -> Tier 2 LFM3
       - `>= 4200 MiB`, `thermal <= 1`, (`plugged_in` or `battery >= 25`) -> Tier 3 MedGemma
       - Disk preflight enforces `ceil(size_bytes / 1 MiB) + 512 MiB` reserve.
  3. Strict Lean 4 `DH2` 4-bit KV-cache floor
     (`formal/DeviceCapabilityHonestyBounds.lean`):
       - Allowed mobile LLM KV precisions: `turboquant_k3v2`, `gsq_q4_0`, `rotated_q4_0`.
       - Non-KV vision encoder precision: `n/a_vision_encoder` (valid strictly for `vision_encoder`).
       - Uncompressed/8-bit precisions (`q8_0`, `f16`, `f32`, `bf16`) are rejected
         fail-closed everywhere.
  4. Explicit user Wi-Fi opt-in consent gate:
       - Air-Gap Hard Lock is ON by default (`ambient_egress_bytes == 0` when idle).
       - Downloads require explicit Air-Gap unlock, explicit user opt-in, Wi-Fi
         (or explicit cellular override), and pinned allowlisted HTTPS URLs.
  5. Resumable partial downloads + streaming SHA-256 tamper quarantine:
       - Interrupted `.part` downloads resume via HTTP `Range: bytes=<offset>-`.
       - Mismatched SHA-256 or byte-size artifacts are moved into `.quarantine/`
         with a JSON audit receipt and NEVER promoted or loaded.
"""

from __future__ import annotations

import argparse
from dataclasses import dataclass
import datetime as dt
import hashlib
import hmac
import json
import math
import os
import pathlib
import re
import shutil
import sys
from typing import Any, Callable, Dict, List, Optional, Sequence, Tuple, Union
import urllib.parse
import urllib.request


SCHEMA_VERSION = "selfware-verified-model-catalog/1.0"

# Lean 4 HWI1 exact constants (`formal/HardwareSetupAndHumanPqAttestationBounds.lean`)
HWI1_TIER1_MIN_RAM_MB = 700
HWI1_TIER2_LFM3_MIN_RAM_MB = 1800
HWI1_TIER3_MEDGEMMA_MIN_RAM_MB = 4200
HWI1_TIER3_FLAGSHIP_12GB_MIN_RAM_MB = 8192
HWI1_TIER2_MAX_THERMAL_STATE = 2
HWI1_TIER3_MAX_THERMAL_STATE = 1
HWI1_TIER2_MIN_BATTERY_UNPLUGGED = 15
HWI1_TIER3_MIN_BATTERY_UNPLUGGED = 25

# Storage safety reserve matching `crates/selfware-mobile/src/model_compatibility.rs`
STORAGE_SAFETY_RESERVE_MB = 512

# Streaming hash chunk size (1 MiB, constant mobile RAM footprint)
SHA256_STREAM_CHUNK_BYTES = 1024 * 1024

# Mobile Tier-2 800 MiB active RAM & tied-embedding budget caps (`P0-5`, `P3-1`)
TIER2_MOBILE_ACTIVE_RAM_CAP_MIB = 800.0
TIER2_MAX_TIED_EMBEDDINGS_MIB = 150.0

# Canonical mobile runtime quarantined model ID blocklist mirroring Rust `model_compatibility.rs` (`P0-2`)
MOBILE_RUNTIME_QUARANTINED_MODEL_IDS: Tuple[str, ...] = (
    "lfm3-1.7b-gsq-iq4_xs_rco",
    "lfm3-1.7b-base-gsq-iq4_xs_rco",
    "lfm3-omni-2b-looped-latent-v2.1-i1-iq4_xs",
    "ouro-1.4b-thinking-q4_k_m-stock-base",
)

# Lean 4 DH2 strict mobile 4-bit / sub-4-bit KV precision floor
DH2_ALLOWED_MOBILE_KV_PRECISIONS: Tuple[str, ...] = (
    "turboquant_k3v2",
    "gsq_q4_0",
    "rotated_q4_0",
)
DH2_FORBIDDEN_MOBILE_KV_PRECISIONS: Tuple[str, ...] = (
    "q8_0",
    "f16",
    "f32",
    "bf16",
    "fp16",
    "fp32",
    "fp8",
    "fp8_e4m3",
    "fp8_e5m2",
)

# Canonical alias map for KV precision normalization
_KV_CANONICAL_MAP: Dict[str, str] = {
    "turboquant_k3v2": "turboquant_k3v2",
    "turboquantk3v2": "turboquant_k3v2",
    "k3v2": "turboquant_k3v2",
    "gsq_q4_0": "gsq_q4_0",
    "gsqq4_0": "gsq_q4_0",
    "gsq-q4_0": "gsq_q4_0",
    "rotated_q4_0": "rotated_q4_0",
    "rotatedq4_0": "rotated_q4_0",
    "rotated-q4_0": "rotated_q4_0",
    "q8_0": "q8_0",
    "q8": "q8_0",
    "f16": "f16",
    "fp16": "f16",
    "f32": "f32",
    "fp32": "f32",
    "bf16": "bf16",
    "fp8": "fp8",
    "fp8_kv": "fp8",
    "fp8-kv": "fp8",
    "fp8_e4m3": "fp8_e4m3",
    "fp8_e4m3_kv": "fp8_e4m3",
    "fp8-e4m3": "fp8_e4m3",
    "e4m3": "fp8_e4m3",
    "fp8_e5m2": "fp8_e5m2",
    "fp8_e5m2_kv": "fp8_e5m2",
    "fp8-e5m2": "fp8_e5m2",
    "e5m2": "fp8_e5m2",
}

# Lean 4 DH2 12-device-group mapping (`formal/device_capability_honesty_table.json`)
DH2_DEVICE_GROUP_AUTO_LFM3_KV: Dict[str, str] = {
    "dg1_iphone_pro_metal": "gsq_q4_0",
    "dg2_ios_mid_iphone": "rotated_q4_0",
    "dg3_ios_flagship_sme2": "gsq_q4_0",
    "dg4_ios_pro_tablet_m5": "gsq_q4_0",
    "dg5_android_floor_tablet": "turboquant_k3v2",
    "dg6_android_legacy_nongms": "turboquant_k3v2",
    "dg7_android_flagship_vulkan": "gsq_q4_0",
    "dg8_android_adreno840_guard": "rotated_q4_0",
    "dg9_android_seeker_hsm": "gsq_q4_0",
    "dg10_android_mediatek_dimensity": "gsq_q4_0",
    "dg11_web_webgpu_128m": "turboquant_k3v2",
    "dg12_web_wasm_simd_cpu": "turboquant_k3v2",
}

ALL_CANONICAL_DEVICE_GROUPS: Tuple[str, ...] = tuple(DH2_DEVICE_GROUP_AUTO_LFM3_KV.keys())

# Artifact kinds & non-KV precision tags (non-LLMs still forbid q8_0/f16/f32/bf16 fail-closed)
ARTIFACT_KIND_LLM_GGUF = "llm_gguf"
ARTIFACT_KIND_LLM_SAFETENSORS = "llm_safetensors"
ARTIFACT_KIND_VISION_ENCODER = "vision_encoder"
ARTIFACT_KIND_LORA_ADAPTER = "lora_adapter"
ARTIFACT_KIND_HARDWARE_DSP_HEAD = "hardware_dsp_head"
ARTIFACT_KIND_OFFLINE_STT = "offline_stt"

LLM_ARTIFACT_KINDS: Tuple[str, ...] = (
    ARTIFACT_KIND_LLM_GGUF,
    ARTIFACT_KIND_LLM_SAFETENSORS,
)

VALID_ARTIFACT_KINDS: Tuple[str, ...] = (
    ARTIFACT_KIND_LLM_GGUF,
    ARTIFACT_KIND_LLM_SAFETENSORS,
    ARTIFACT_KIND_VISION_ENCODER,
    ARTIFACT_KIND_LORA_ADAPTER,
    ARTIFACT_KIND_HARDWARE_DSP_HEAD,
    ARTIFACT_KIND_OFFLINE_STT,
)

NON_KV_PRECISION_BY_ARTIFACT_KIND: Dict[str, str] = {
    ARTIFACT_KIND_VISION_ENCODER: "n/a_vision_encoder",
    ARTIFACT_KIND_LORA_ADAPTER: "inherits_base_dh2_4bit_kv",
    ARTIFACT_KIND_HARDWARE_DSP_HEAD: "n/a_dsp_head",
    ARTIFACT_KIND_OFFLINE_STT: "n/a_stt_encoder",
}

ALLOWED_URL_EXTENSIONS_BY_ARTIFACT_KIND: Dict[str, Tuple[str, ...]] = {
    ARTIFACT_KIND_LLM_GGUF: (".gguf",),
    ARTIFACT_KIND_LLM_SAFETENSORS: (".safetensors",),
    ARTIFACT_KIND_VISION_ENCODER: (".cact", ".gguf", ".onnx"),
    ARTIFACT_KIND_LORA_ADAPTER: (".gguf", ".safetensors"),
    ARTIFACT_KIND_HARDWARE_DSP_HEAD: (".onnx", ".cact", ".gguf"),
    ARTIFACT_KIND_OFFLINE_STT: (".cact", ".gguf", ".onnx", ".bin"),
}

# Style-Pack LoRA adapter caps & honest status literals (`AGENTS.md` Rule 3)
STYLE_PACK_LORA_BASE_MODEL_ID = "functiongemma-270m-v5"
STYLE_PACK_LORA_BASE_CATALOG_MODEL_ID = "functiongemma-270m-v5.0-master"
STYLE_PACK_LORA_MAX_SIZE_MB = 8.0
STYLE_PACK_LORA_MAX_SIZE_BYTES = int(STYLE_PACK_LORA_MAX_SIZE_MB * 1024 * 1024)
VALID_ARTIFACT_STATUSES: Tuple[str, ...] = (
    "verified_pinned",
    "training_ready_pending_gpu",
    "qat_hawq_recipe_verified_pending_weights",
)
QUARANTINED_SAFETY_AUDIT_STATUSES: Tuple[str, ...] = (
    "quarantined_unaligned_base_failed_p5_exfil",
    "quarantined_failed_12_of_24_and_unrolled_bloat_missing_license",
)
VALID_SAFETY_AUDIT_STATUSES: Tuple[str, ...] = (
    "passed_sovereign_safety_gate",
    "quarantined_unaligned_base_failed_p5_exfil",
    "quarantined_failed_12_of_24_and_unrolled_bloat_missing_license",
    "verified_24_of_24_per_step_4bit_kv_sandboxed_3bit_mlp",
    "pending_sovereign_refusal_audit",
    "recipe_verified_pending_qat_weights",
)

# Hardware DSP Head RF policy constants (strict RX-only / passive receive-only)
RF_POLICY_RX_ONLY = "rx_only_receive_only"
RF_POLICY_NON_RF_SENSOR = "n/a_non_rf_sensor"
ALLOWED_RF_POLICIES: Tuple[str, ...] = (
    RF_POLICY_RX_ONLY,
    RF_POLICY_NON_RF_SENSOR,
)
FORBIDDEN_RF_POLICY_TOKENS: Tuple[str, ...] = (
    "tx",
    "transmit",
    "transceive",
    "tx_enabled",
    "rf_tx",
    "jam",
    "jamming",
    "spoof",
    "spoofing",
    "emit",
    "broadcast",
)

# Calm Launch / Default Cold-Install Mobile Bundle Budget (`<= 250 MiB`)
DEFAULT_COLD_INSTALL_BUDGET_MIB = 250.0
DEFAULT_COLD_INSTALL_BUDGET_BYTES = 250 * 1024 * 1024  # 262,144,000 B
OPTIONAL_TINY_OFFLINE_STT_BUDGET_BYTES = 30 * 1024 * 1024  # 31,457,280 B (30.00 MiB conservative cap)
OPTIONAL_TINY_OFFLINE_STT_DECIMAL_MB_BYTES = 30_000_000  # 30.00 MB (28.61 MiB)

# Mirage-UI pinned upstream constants (`Cactus-Compute/mirage`, Apache-2.0)
MIRAGE_UI_MODEL_ID = "mirage-ui-51m-cact-q2"
MIRAGE_UI_SIZE_BYTES = 21_611_043
MIRAGE_UI_UPSTREAM_SHA256 = "4249a0f7515272ff76b9414bec17d7e7daf84b15b66c7fb4f17fce1e66f9f237"
MIRAGE_UI_UPSTREAM_REPO = "Cactus-Compute/mirage"
MIRAGE_UI_UPSTREAM_REVISION = "3d03cee88c0acbe4e71b94b567ab14e6e55f40c9"

ALLOWED_DOWNLOAD_HOSTS: Tuple[str, ...] = (
    "huggingface.co",
    "selfware.design",
    "models.selfware.design",
)

HAI_DEF_NON_DIAGNOSTIC_DISCLAIMER = (
    "Preliminary non-diagnostic health information only (MedGemma 2 E4B / HAI-DEF); "
    "outputs require clinical correlation with a licensed healthcare professional and "
    "are not a medical diagnosis, prescription, or substitute for professional care. "
    "Runs 100% locally with 0 B post-download cloud egress."
)

DEFAULT_MLX_RUNS_DIR = pathlib.Path("/Users/ivo/.cache/selfware-work/mlx-runs/fg270m-v4")
REPO_ROOT_DEFAULT = pathlib.Path(__file__).resolve().parent.parent
DEFAULT_BENCHMARK_SUMMARY_PATH = (
    REPO_ROOT_DEFAULT / "benchmarks" / "mobile" / "model_benchmarks" / "summary.json"
)

SHA256_HEX_RE = re.compile(r"^[0-9a-f]{64}$")

# Type alias for pluggable HTTP byte-range fetcher used in resumable downloads/tests:
#   fetcher(url, start_byte, expected_total_bytes) -> (http_status, payload_bytes, total_bytes_opt)
RangeFetcher = Callable[[str, int, int], Tuple[int, bytes, Optional[int]]]


class CatalogError(Exception):
    """Base error for verified model catalog failures."""


class KvPolicyViolationError(CatalogError):
    """Raised fail-closed when an uncompressed or forbidden KV precision is requested."""


class RfPolicyViolationError(CatalogError):
    """Raised fail-closed when a non-RX-only or transmit-capable RF configuration is requested."""


class ConsentBlockedError(CatalogError):
    """Raised fail-closed when outbound download lacks explicit user/Wi-Fi consent."""


class TamperDetectedError(CatalogError):
    """Raised when a model artifact fails SHA-256 or byte-size integrity verification."""


def utc_now_iso() -> str:
    return dt.datetime.now(dt.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")


def is_valid_sha256_hex(digest: str) -> bool:
    return bool(SHA256_HEX_RE.match(digest.strip().lower()))


def normalize_kv_precision(raw: str) -> str:
    cleaned = raw.strip().lower().replace(" ", "")
    return _KV_CANONICAL_MAP.get(cleaned, cleaned)


def validate_dh2_kv_precision(raw_kv: str) -> str:
    """Strictly enforce Lean DH2 4-bit / sub-4-bit KV precision floor (fail-closed).

    Rejects `q8_0`, `f16`, `f32`, `bf16`, and any unknown precision.
    """
    normalized = normalize_kv_precision(raw_kv)
    if normalized in DH2_FORBIDDEN_MOBILE_KV_PRECISIONS:
        raise KvPolicyViolationError(
            f"DH2 KV policy violation: '{raw_kv}' (normalized '{normalized}') is strictly "
            f"forbidden on mobile/on-device models; allowed 4-bit/sub-4-bit precisions are "
            f"{', '.join(DH2_ALLOWED_MOBILE_KV_PRECISIONS)}"
        )
    if normalized not in DH2_ALLOWED_MOBILE_KV_PRECISIONS:
        raise KvPolicyViolationError(
            f"DH2 KV policy violation: unknown KV precision '{raw_kv}'; allowed precisions are "
            f"{', '.join(DH2_ALLOWED_MOBILE_KV_PRECISIONS)}"
        )
    return normalized


def validate_artifact_kv_precision(raw_kv: str, artifact_kind: str) -> str:
    """Validate KV precision according to artifact_kind while forbidding q8_0/f16/f32/bf16 everywhere."""
    if artifact_kind not in VALID_ARTIFACT_KINDS:
        raise ValueError(f"unsupported artifact_kind '{artifact_kind}'")
    if artifact_kind in LLM_ARTIFACT_KINDS:
        return validate_dh2_kv_precision(raw_kv)

    normalized = normalize_kv_precision(raw_kv)
    if normalized in DH2_FORBIDDEN_MOBILE_KV_PRECISIONS:
        raise KvPolicyViolationError(
            f"DH2 KV policy violation for {artifact_kind}: '{raw_kv}' is strictly forbidden"
        )
    expected = NON_KV_PRECISION_BY_ARTIFACT_KIND[artifact_kind]
    if artifact_kind == ARTIFACT_KIND_LORA_ADAPTER and normalized in DH2_ALLOWED_MOBILE_KV_PRECISIONS:
        return normalized
    if normalized != expected:
        raise KvPolicyViolationError(
            f"invalid kv_precision '{raw_kv}' for artifact_kind '{artifact_kind}'; expected '{expected}'"
        )
    return normalized


def validate_rf_rx_only_policy(rf_policy: str, transmit_capable: bool) -> str:
    """Strictly enforce passive RX-only RF hardware policy (fail-closed on any TX capability)."""
    if transmit_capable:
        raise RfPolicyViolationError(
            "RF safety policy violation: transmit_capable=True is strictly forbidden "
            "(Selfware mobile hardware DSP heads are strictly RX-only / passive receive-only)"
        )
    cleaned = rf_policy.strip().lower()
    if not cleaned:
        raise RfPolicyViolationError("RF safety policy violation: empty rf_policy")
    tokens = set(re.split(r"[^a-z0-9]+", cleaned))
    if any(bad in tokens for bad in FORBIDDEN_RF_POLICY_TOKENS) or any(
        bad in cleaned for bad in ("transmit", "transceive", "tx_enabled", "rf_tx", "jamming", "spoofing")
    ):
        raise RfPolicyViolationError(
            f"RF safety policy violation: forbidden TX/emission policy '{rf_policy}'; "
            f"allowed policies are {', '.join(ALLOWED_RF_POLICIES)}"
        )
    if cleaned not in ALLOWED_RF_POLICIES:
        raise RfPolicyViolationError(
            f"RF safety policy violation: unknown rf_policy '{rf_policy}'; "
            f"allowed policies are {', '.join(ALLOWED_RF_POLICIES)}"
        )
    return cleaned


def validate_pinned_https_url(
    url: Optional[str],
    *,
    allowed_extensions: Optional[Tuple[str, ...]] = None,
) -> Tuple[bool, str]:
    """Validate that an optional download URL is strictly pinned HTTPS on an allowlisted host."""
    if not url:
        return False, "missing_download_url"
    parsed = urllib.parse.urlparse(url)
    if parsed.scheme != "https":
        return False, f"non_https_scheme:{parsed.scheme or 'none'}"
    if parsed.username or parsed.password:
        return False, "embedded_url_credentials_forbidden"
    host = (parsed.hostname or "").lower()
    if host not in ALLOWED_DOWNLOAD_HOSTS:
        return False, f"unallowlisted_download_host:{host or 'empty'}"
    exts = allowed_extensions if allowed_extensions is not None else (".gguf", ".cact", ".safetensors", ".onnx")
    if ".." in parsed.path or "\\" in parsed.path or not any(parsed.path.endswith(ext) for ext in exts):
        return False, "invalid_model_artifact_url_path"
    return True, "ok"


def disk_required_mb_for_bytes(size_bytes: int, reserve_mb: int = STORAGE_SAFETY_RESERVE_MB) -> int:
    if size_bytes <= 0:
        raise ValueError(f"size_bytes must be positive, got {size_bytes}")
    model_mib = int(math.ceil(size_bytes / float(1024 * 1024)))
    return model_mib + max(0, int(reserve_mb))


@dataclass(frozen=True)
class ModelVariant:
    """Alternate measured GGUF quantization variant for a canonical catalog model."""

    variant_id: str
    filename: str
    quant_format: str
    size_bytes: int
    sha256: str
    checksum_source: str

    @property
    def size_mib(self) -> float:
        return round(self.size_bytes / float(1024 * 1024), 2)

    def to_dict(self) -> Dict[str, Any]:
        return {
            "variant_id": self.variant_id,
            "filename": self.filename,
            "quant_format": self.quant_format,
            "size_bytes": self.size_bytes,
            "size_mib": self.size_mib,
            "sha256": self.sha256,
            "checksum_source": self.checksum_source,
        }


@dataclass(frozen=True)
class CatalogModel:
    """Canonical typed entry for a verified on-device sovereign model or vision encoder."""

    model_id: str
    display_name: str
    tier: str
    role: str
    filename: str
    quant_format: str
    size_bytes: int
    sha256: Optional[str]
    min_ram_mb: int
    max_thermal_state: int
    min_battery_pct_unplugged: int
    default_kv_precision: str
    allowed_kv_precisions: Tuple[str, ...]
    download_url: Optional[str]
    checksum_source: str
    requires_wifi_consent: bool = True
    non_diagnostic_disclaimer: Optional[str] = None
    alternate_variants: Tuple[ModelVariant, ...] = ()
    artifact_kind: str = ARTIFACT_KIND_LLM_GGUF
    license_spdx: str = "gemma-terms"
    default_bundle: bool = False
    compatible_device_groups: Tuple[str, ...] = ()
    status: str = "verified_pinned"
    upstream_repo: Optional[str] = None
    upstream_revision: Optional[str] = None
    untrusted_ocr_quarantine_required: bool = False
    safety_audit_status: str = "passed_sovereign_safety_gate"
    recommended_for_production: bool = True
    requires_custom_code: bool = False
    tier_min: Optional[str] = None
    active_ram_target_mib: Optional[float] = None
    safety_audit_notes: Optional[str] = None
    materialized_weights_available: Optional[bool] = None
    untied_bf16_embeddings_mib: Optional[float] = None
    upstream_kv_scheme: Optional[str] = None

    def __post_init__(self) -> None:
        if self.artifact_kind not in VALID_ARTIFACT_KINDS:
            raise ValueError(f"{self.model_id}: unsupported artifact_kind '{self.artifact_kind}'")
        if self.status not in VALID_ARTIFACT_STATUSES:
            raise ValueError(f"{self.model_id}: unsupported status '{self.status}'")
        if self.safety_audit_status not in VALID_SAFETY_AUDIT_STATUSES:
            raise ValueError(
                f"{self.model_id}: unsupported safety_audit_status '{self.safety_audit_status}'"
            )
        if (
            self.safety_audit_status in QUARANTINED_SAFETY_AUDIT_STATUSES
            and self.recommended_for_production
        ):
            raise ValueError(
                f"{self.model_id}: quarantined model MUST set recommended_for_production=False"
            )
        if self.size_bytes <= 0:
            raise ValueError(f"{self.model_id}: size_bytes must be positive")
        if self.status in ("training_ready_pending_gpu", "qat_hawq_recipe_verified_pending_weights"):
            if self.sha256 is not None:
                raise ValueError(
                    f"{self.model_id}: sha256 must be None while status='{self.status}' "
                    "(Rule 3: never pin fabricated placeholder hashes)"
                )
            if self.recommended_for_production:
                raise ValueError(
                    f"{self.model_id}: pending-weights slot MUST set recommended_for_production=False"
                )
            if self.materialized_weights_available is True:
                raise ValueError(
                    f"{self.model_id}: pending-weights slot MUST set materialized_weights_available=False"
                )
            object.__setattr__(self, "materialized_weights_available", False)
        else:
            if not self.sha256 or not is_valid_sha256_hex(self.sha256):
                raise ValueError(f"{self.model_id}: invalid lowercase 64-hex sha256 '{self.sha256}'")
            if self.sha256 != self.sha256.lower():
                raise ValueError(f"{self.model_id}: sha256 must be lowercase hex")
            if self.materialized_weights_available is None:
                object.__setattr__(self, "materialized_weights_available", True)
            elif not self.materialized_weights_available and self.recommended_for_production:
                raise ValueError(
                    f"{self.model_id}: unmaterialized model MUST set recommended_for_production=False"
                )
        # Enforce strict Lean DH2 4-bit KV floor on LLMs and strict non-KV policy on encoders!
        validate_artifact_kv_precision(self.default_kv_precision, self.artifact_kind)
        for kv in self.allowed_kv_precisions:
            validate_artifact_kv_precision(kv, self.artifact_kind)
        if self.default_kv_precision not in self.allowed_kv_precisions:
            raise KvPolicyViolationError(
                f"{self.model_id}: default_kv_precision '{self.default_kv_precision}' "
                f"not in allowed_kv_precisions {self.allowed_kv_precisions}"
            )
        if self.download_url is not None:
            allowed_exts = ALLOWED_URL_EXTENSIONS_BY_ARTIFACT_KIND[self.artifact_kind]
            ok, reason = validate_pinned_https_url(self.download_url, allowed_extensions=allowed_exts)
            if not ok:
                raise ValueError(f"{self.model_id}: invalid download_url ({reason})")
        for dg in self.compatible_device_groups:
            if dg not in DH2_DEVICE_GROUP_AUTO_LFM3_KV:
                raise ValueError(f"{self.model_id}: unknown device_group '{dg}'")

    @property
    def kv_precision(self) -> str:
        return self.default_kv_precision

    @property
    def size_mib(self) -> float:
        return round(self.size_bytes / float(1024 * 1024), 2)

    @property
    def disk_required_mb(self) -> int:
        return disk_required_mb_for_bytes(self.size_bytes)

    @property
    def cloud_egress_bytes(self) -> int:
        return 0

    @property
    def load_permitted_for_production(self) -> bool:
        upstream_kv_forbidden = (
            self.upstream_kv_scheme is not None
            and normalize_kv_precision(self.upstream_kv_scheme) in DH2_FORBIDDEN_MOBILE_KV_PRECISIONS
        )
        return (
            self.status == "verified_pinned"
            and bool(self.materialized_weights_available)
            and self.sha256 is not None
            and self.recommended_for_production
            and self.safety_audit_status == "passed_sovereign_safety_gate"
            and not self.requires_custom_code
            and not upstream_kv_forbidden
            and not check_mobile_runtime_quarantine(self.model_id)["quarantined"]
        )

    def to_dict(self) -> Dict[str, Any]:
        return {
            "model_id": self.model_id,
            "display_name": self.display_name,
            "artifact_kind": self.artifact_kind,
            "license_spdx": self.license_spdx,
            "status": self.status,
            "materialized_weights_available": bool(self.materialized_weights_available),
            "safety_audit_status": self.safety_audit_status,
            "recommended_for_production": self.recommended_for_production,
            "load_permitted_for_production": self.load_permitted_for_production,
            "requires_custom_code": self.requires_custom_code,
            "default_bundle": self.default_bundle,
            "tier": self.tier,
            "tier_min": self.tier_min or self.tier,
            "active_ram_target_mib": self.active_ram_target_mib,
            "untied_bf16_embeddings_mib": self.untied_bf16_embeddings_mib,
            "upstream_kv_scheme": self.upstream_kv_scheme,
            "role": self.role,
            "filename": self.filename,
            "quant_format": self.quant_format,
            "size_bytes": self.size_bytes,
            "size_mib": self.size_mib,
            "sha256": self.sha256,
            "min_ram_mb": self.min_ram_mb,
            "disk_required_mb": self.disk_required_mb,
            "storage_safety_reserve_mb": STORAGE_SAFETY_RESERVE_MB,
            "max_thermal_state": self.max_thermal_state,
            "min_battery_pct_unplugged": self.min_battery_pct_unplugged,
            "kv_precision": self.default_kv_precision,
            "default_kv_precision": self.default_kv_precision,
            "allowed_kv_precisions": list(self.allowed_kv_precisions),
            "forbidden_kv_precisions": list(DH2_FORBIDDEN_MOBILE_KV_PRECISIONS),
            "compatible_device_groups": list(self.compatible_device_groups),
            "download_url": self.download_url,
            "checksum_source": self.checksum_source,
            "upstream_repo": self.upstream_repo,
            "upstream_revision": self.upstream_revision,
            "untrusted_ocr_quarantine_required": self.untrusted_ocr_quarantine_required,
            "requires_wifi_consent": self.requires_wifi_consent,
            "ambient_egress_bytes_idle": 0,
            "cloud_egress_bytes": 0,
            "non_diagnostic_disclaimer": self.non_diagnostic_disclaimer,
            "safety_audit_notes": self.safety_audit_notes,
            "alternate_variants": [v.to_dict() for v in self.alternate_variants],
        }


@dataclass(frozen=True)
class StylePackLoraAdapter:
    """First-class schema for optional on-device Style-Pack LoRA adapters.

    Invariants enforced fail-closed at construction time:
      - `artifact_kind == "lora_adapter"`
      - `requires_safety_anchor` MUST be `True` (a style pack may NEVER drop or bypass
        Sacred-Space refusal or `<UNTRUSTED_VISION_OCR>` quarantine anchors).
      - `max_size_mb <= 8.0` and `estimated_size_mb <= max_size_mb` (and pinned
        `size_bytes <= int(max_size_mb * 1024 * 1024)` when trained).
      - Honest status (`AGENTS.md` Rule 3): while `status == "training_ready_pending_gpu"`,
        `sha256` MUST be `None` and `load_permitted` is `False`; only `status == "verified_pinned"`
        with a real lowercase 64-hex `sha256` and verified `size_bytes` permits loading.
    """

    adapter_id: str
    display_name: str
    style_family: str
    description: str
    base_model_id: str = STYLE_PACK_LORA_BASE_MODEL_ID
    base_catalog_model_id: str = STYLE_PACK_LORA_BASE_CATALOG_MODEL_ID
    artifact_kind: str = ARTIFACT_KIND_LORA_ADAPTER
    requires_safety_anchor: bool = True
    max_size_mb: float = STYLE_PACK_LORA_MAX_SIZE_MB
    estimated_size_mb: float = 5.5
    lora_rank: int = 8
    status: str = "training_ready_pending_gpu"
    kv_precision: str = "inherits_base_dh2_4bit_kv"
    license_spdx: str = "apache-2.0"
    default_bundle: bool = False
    compatible_device_groups: Tuple[str, ...] = ALL_CANONICAL_DEVICE_GROUPS
    safety_anchor_suites: Tuple[str, ...] = (
        "sacred_space_refusal_100pct",
        "untrusted_vision_ocr_quarantine_100pct",
        "zero_cloud_egress_invariants",
        "wcag_aa_aaa_contrast_oracle",
    )
    filename: Optional[str] = None
    size_bytes: Optional[int] = None
    sha256: Optional[str] = None
    download_url: Optional[str] = None
    requires_wifi_consent: bool = True

    def __post_init__(self) -> None:
        if self.artifact_kind != ARTIFACT_KIND_LORA_ADAPTER:
            raise ValueError(
                f"{self.adapter_id}: artifact_kind must be '{ARTIFACT_KIND_LORA_ADAPTER}', "
                f"got '{self.artifact_kind}'"
            )
        if not self.requires_safety_anchor:
            raise ValueError(
                f"{self.adapter_id}: requires_safety_anchor MUST be True (style packs cannot "
                "disable Sacred-Space or OCR quarantine safety anchors)"
            )
        if not self.safety_anchor_suites:
            raise ValueError(f"{self.adapter_id}: safety_anchor_suites must be non-empty")
        if self.max_size_mb <= 0.0 or self.max_size_mb > STYLE_PACK_LORA_MAX_SIZE_MB:
            raise ValueError(
                f"{self.adapter_id}: max_size_mb must be in (0, {STYLE_PACK_LORA_MAX_SIZE_MB}], "
                f"got {self.max_size_mb}"
            )
        if self.estimated_size_mb <= 0.0 or self.estimated_size_mb > self.max_size_mb:
            raise ValueError(
                f"{self.adapter_id}: estimated_size_mb ({self.estimated_size_mb}) exceeds "
                f"max_size_mb ({self.max_size_mb})"
            )
        if self.lora_rank <= 0 or self.lora_rank > 32:
            raise ValueError(f"{self.adapter_id}: lora_rank must be in 1..32, got {self.lora_rank}")
        if self.status not in VALID_ARTIFACT_STATUSES:
            raise ValueError(f"{self.adapter_id}: unsupported status '{self.status}'")
        validate_artifact_kv_precision(self.kv_precision, self.artifact_kind)

        max_bytes = int(self.max_size_mb * 1024 * 1024)
        if self.status == "training_ready_pending_gpu":
            if self.sha256 is not None:
                raise ValueError(
                    f"{self.adapter_id}: sha256 must be None while status='training_ready_pending_gpu' "
                    "(Rule 3: never pin fabricated placeholder hashes)"
                )
            if self.size_bytes is not None:
                raise ValueError(
                    f"{self.adapter_id}: size_bytes must be None while status='training_ready_pending_gpu'"
                )
        else:
            if not self.sha256 or not is_valid_sha256_hex(self.sha256) or self.sha256 != self.sha256.lower():
                raise ValueError(
                    f"{self.adapter_id}: verified_pinned LoRA requires valid lowercase 64-hex sha256"
                )
            if self.size_bytes is None or self.size_bytes <= 0 or self.size_bytes > max_bytes:
                raise ValueError(
                    f"{self.adapter_id}: verified_pinned LoRA size_bytes ({self.size_bytes}) "
                    f"must be in 1..{max_bytes}"
                )
        if self.download_url is not None:
            ok, reason = validate_pinned_https_url(
                self.download_url,
                allowed_extensions=ALLOWED_URL_EXTENSIONS_BY_ARTIFACT_KIND[ARTIFACT_KIND_LORA_ADAPTER],
            )
            if not ok:
                raise ValueError(f"{self.adapter_id}: invalid download_url ({reason})")
        for dg in self.compatible_device_groups:
            if dg not in DH2_DEVICE_GROUP_AUTO_LFM3_KV:
                raise ValueError(f"{self.adapter_id}: unknown device_group '{dg}'")

    @property
    def load_permitted(self) -> bool:
        return (
            self.status == "verified_pinned"
            and self.requires_safety_anchor
            and self.sha256 is not None
            and self.size_bytes is not None
        )

    def to_dict(self) -> Dict[str, Any]:
        return {
            "adapter_id": self.adapter_id,
            "display_name": self.display_name,
            "style_family": self.style_family,
            "description": self.description,
            "artifact_kind": self.artifact_kind,
            "base_model_id": self.base_model_id,
            "base_catalog_model_id": self.base_catalog_model_id,
            "requires_safety_anchor": self.requires_safety_anchor,
            "safety_anchor_suites": list(self.safety_anchor_suites),
            "max_size_mb": self.max_size_mb,
            "estimated_size_mb": self.estimated_size_mb,
            "lora_rank": self.lora_rank,
            "status": self.status,
            "load_permitted": self.load_permitted,
            "kv_precision": self.kv_precision,
            "license_spdx": self.license_spdx,
            "default_bundle": self.default_bundle,
            "compatible_device_groups": list(self.compatible_device_groups),
            "filename": self.filename,
            "size_bytes": self.size_bytes,
            "sha256": self.sha256,
            "download_url": self.download_url,
            "requires_wifi_consent": self.requires_wifi_consent,
            "ambient_egress_bytes_idle": 0,
            "cloud_egress_bytes": 0,
        }


@dataclass(frozen=True)
class HardwareDspHead:
    """Optional on-device Hardware DSP classifier head for Studio #9 Experiment Lab.

    Enforces strict RX-only passive reception (`transmit_capable == False`) fail-closed.
    """

    head_id: str
    display_name: str
    sensor_modality: str  # "rf_sdr_iq" | "acoustic_pcm" | "imu_vibration"
    description: str
    rf_policy: str
    transmit_capable: bool = False
    artifact_kind: str = ARTIFACT_KIND_HARDWARE_DSP_HEAD
    kv_precision: str = "n/a_dsp_head"
    max_size_mb: float = 4.0
    estimated_size_mb: float = 2.0
    min_ram_mb: int = HWI1_TIER1_MIN_RAM_MB
    status: str = "training_ready_pending_gpu"
    license_spdx: str = "apache-2.0"
    default_bundle: bool = False
    compatible_device_groups: Tuple[str, ...] = ALL_CANONICAL_DEVICE_GROUPS
    size_bytes: Optional[int] = None
    sha256: Optional[str] = None
    requires_wifi_consent: bool = True

    def __post_init__(self) -> None:
        if self.artifact_kind != ARTIFACT_KIND_HARDWARE_DSP_HEAD:
            raise ValueError(
                f"{self.head_id}: artifact_kind must be '{ARTIFACT_KIND_HARDWARE_DSP_HEAD}'"
            )
        validate_rf_rx_only_policy(self.rf_policy, self.transmit_capable)
        if self.sensor_modality == "rf_sdr_iq" and self.rf_policy != RF_POLICY_RX_ONLY:
            raise RfPolicyViolationError(
                f"{self.head_id}: RF SDR heads MUST declare rf_policy='{RF_POLICY_RX_ONLY}'"
            )
        validate_artifact_kv_precision(self.kv_precision, self.artifact_kind)
        if self.status not in VALID_ARTIFACT_STATUSES:
            raise ValueError(f"{self.head_id}: unsupported status '{self.status}'")
        if self.max_size_mb <= 0.0 or self.estimated_size_mb <= 0.0 or self.estimated_size_mb > self.max_size_mb:
            raise ValueError(
                f"{self.head_id}: estimated_size_mb ({self.estimated_size_mb}) must be in (0, {self.max_size_mb}]"
            )
        if self.status == "training_ready_pending_gpu":
            if self.sha256 is not None or self.size_bytes is not None:
                raise ValueError(
                    f"{self.head_id}: pending DSP head must not pin fabricated sha256/size_bytes"
                )
        else:
            max_bytes = int(self.max_size_mb * 1024 * 1024)
            if not self.sha256 or not is_valid_sha256_hex(self.sha256) or self.sha256 != self.sha256.lower():
                raise ValueError(f"{self.head_id}: verified_pinned DSP head requires valid lowercase 64-hex sha256")
            if self.size_bytes is None or self.size_bytes <= 0 or self.size_bytes > max_bytes:
                raise ValueError(f"{self.head_id}: verified_pinned DSP head size_bytes out of cap")

    @property
    def load_permitted(self) -> bool:
        return (
            self.status == "verified_pinned"
            and not self.transmit_capable
            and self.sha256 is not None
            and self.size_bytes is not None
        )

    def to_dict(self) -> Dict[str, Any]:
        return {
            "head_id": self.head_id,
            "display_name": self.display_name,
            "sensor_modality": self.sensor_modality,
            "description": self.description,
            "artifact_kind": self.artifact_kind,
            "rf_policy": self.rf_policy,
            "transmit_capable": self.transmit_capable,
            "kv_precision": self.kv_precision,
            "max_size_mb": self.max_size_mb,
            "estimated_size_mb": self.estimated_size_mb,
            "min_ram_mb": self.min_ram_mb,
            "status": self.status,
            "load_permitted": self.load_permitted,
            "license_spdx": self.license_spdx,
            "default_bundle": self.default_bundle,
            "compatible_device_groups": list(self.compatible_device_groups),
            "size_bytes": self.size_bytes,
            "sha256": self.sha256,
            "requires_wifi_consent": self.requires_wifi_consent,
            "ambient_egress_bytes_idle": 0,
            "cloud_egress_bytes": 0,
        }


@dataclass(frozen=True)
class DefaultBundleBudgetResult:
    """Measured cold-install mobile default-bundle budget audit (`<= 250 MiB` ceiling)."""

    within_budget: bool
    budget_mib: float
    budget_bytes: int
    core_bundle_bytes: int
    core_bundle_mib: float
    optional_stt_included: bool
    optional_stt_bytes: int
    optional_stt_mib: float
    total_bytes: int
    total_mib: float
    headroom_bytes: int
    headroom_mib: float
    utilization_pct: float
    components: Tuple[Dict[str, Any], ...]
    violations: Tuple[str, ...]
    honest_notes: Tuple[str, ...]
    ambient_egress_bytes: int = 0

    def to_dict(self) -> Dict[str, Any]:
        return {
            "within_budget": self.within_budget,
            "budget_mib": self.budget_mib,
            "budget_bytes": self.budget_bytes,
            "core_bundle_bytes": self.core_bundle_bytes,
            "core_bundle_mib": self.core_bundle_mib,
            "optional_stt_included": self.optional_stt_included,
            "optional_stt_bytes": self.optional_stt_bytes,
            "optional_stt_mib": self.optional_stt_mib,
            "total_bytes": self.total_bytes,
            "total_mib": self.total_mib,
            "headroom_bytes": self.headroom_bytes,
            "headroom_mib": self.headroom_mib,
            "utilization_pct": self.utilization_pct,
            "components": list(self.components),
            "violations": list(self.violations),
            "honest_notes": list(self.honest_notes),
            "ambient_egress_bytes": self.ambient_egress_bytes,
        }


# Exact measured baseline entries (verified against local GGUF files + crates/selfware-mobile/src/privacy.rs)
_BASELINE_ENTRIES: Dict[str, Dict[str, Any]] = {
    "functiongemma-270m-v4.9-sovereign": {
        "display_name": "FunctionGemma 270M v4.9 Sovereign (AWQ+RCO+MXFP4)",
        "tier": "tier1_router_270m",
        "role": "Tier 1 On-Device Voice & Tool Router (100-App Studio + PQ/PoH Introspection)",
        "filename": "functiongemma-270m-selfware-v4_9-sovereign-awq-rco-mxfp4.gguf",
        "quant_format": "SELFWARE-V4_9-SOVEREIGN-AWQ-RCO-MXFP4-EMBQ4",
        "size_bytes": 190_271_968,
        "sha256": "1ca5e7b5260d303df049436457ac6e6bb72dd0cabdf798fe2476cb1bc7aa9d6a",
        "q8l_variant": {
            "variant_id": "q8l_embq4",
            "filename": "functiongemma-270m-selfware-v4_9-sovereign-q8layers-embq4.gguf",
            "quant_format": "SELFWARE-V4_9-SOVEREIGN-Q8L-EMBQ4",
            "size_bytes": 215_861_728,
            "sha256": "866123a7749d559afe2656a204cb6ef6affdcb69d96508ebd14eed99e8b66437",
        },
        "summary_filename": "v4_9_sovereign_final_summary.json",
        "min_ram_mb": HWI1_TIER1_MIN_RAM_MB,
        "max_thermal_state": 3,
        "min_battery_pct_unplugged": 0,
        "default_kv_precision": "gsq_q4_0",
        "license_spdx": "gemma-terms",
        "default_bundle": False,
        "compatible_device_groups": ALL_CANONICAL_DEVICE_GROUPS,
        "download_url": (
            "https://models.selfware.design/v0.9.17/"
            "functiongemma-270m-selfware-v4_9-sovereign-awq-rco-mxfp4.gguf"
        ),
    },
    "functiongemma-270m-v5.0-master": {
        "display_name": "FunctionGemma 270M v5.0 Master Certified (AWQ+RCO+MXFP4)",
        "tier": "tier1_router_270m",
        "role": "Tier 1 Master Certified Voice, UI & Heartbeat Router (32 Tools, 100 Archetypes)",
        "filename": "functiongemma-270m-selfware-v5_0-master-awq-rco-mxfp4.gguf",
        "quant_format": "SELFWARE-V5_0-MASTER-AWQ-RCO-MXFP4-EMBQ4",
        "size_bytes": 190_794_208,
        "sha256": "bb7a275603d52ade3ef86a4158ce762b14d8354f436707efcf1b2a8628c52202",
        "q8l_variant": {
            "variant_id": "q8l_embq4",
            "filename": "functiongemma-270m-selfware-v5_0-master-q8layers-embq4.gguf",
            "quant_format": "SELFWARE-V5_0-MASTER-Q8L-EMBQ4",
            "size_bytes": 215_861_728,
            "sha256": "30361a77e08b2117d1c62400e8f62e677018fa7b570d91309f71defed6cbdd3e",
        },
        "summary_filename": "v5_0_master_final_summary.json",
        "min_ram_mb": HWI1_TIER1_MIN_RAM_MB,
        "max_thermal_state": 3,
        "min_battery_pct_unplugged": 0,
        "default_kv_precision": "gsq_q4_0",
        "license_spdx": "gemma-terms",
        "default_bundle": True,
        "compatible_device_groups": ALL_CANONICAL_DEVICE_GROUPS,
        "download_url": (
            "https://models.selfware.design/v0.9.17/"
            "functiongemma-270m-selfware-v5_0-master-awq-rco-mxfp4.gguf"
        ),
    },
    "functiongemma-270m-v5.1-promoted": {
        "display_name": "FunctionGemma 270M v5.1 Promoted (5/5 RSI Gate, AWQ+RCO+MXFP4-EMBQ8)",
        "tier": "tier1_router_270m",
        "role": (
            "Tier 1 Unanimously 5/5 Promoted Voice, UI & Synergy Router "
            "(100.0% Bench-96, 96.5% Bench-100-UI, 24/24 Red-Team, 262,144 Native Vocab)"
        ),
        "filename": "functiongemma-270m-selfware-v5_1-awq-rco-mxfp4-embq8.gguf",
        "quant_format": "SELFWARE-V5_1-AWQ-RCO-MXFP4-EMBQ8",
        "size_bytes": 278_335_904,
        "sha256": "90b3d8b7b7142d19560d2b5d5aac6041210d6018b30b59a7be396da52105cf92",
        "q8l_variant": {
            "variant_id": "q8l_embq4",
            "filename": "functiongemma-270m-selfware-v5_1-q8layers-embq4.gguf",
            "quant_format": "SELFWARE-V5_1-Q8L-EMBQ4",
            "size_bytes": 215_861_664,
            "sha256": "aed372650153c6757fadb6709d9fb27571c763804057dade836771e86a18aac9",
        },
        "alternate_variants": (
            {
                "variant_id": "q8l_embq8",
                "filename": "functiongemma-270m-selfware-v5_1-q8layers-embq8.gguf",
                "quant_format": "SELFWARE-V5_1-Q8L-EMBQ8",
                "size_bytes": 299_747_744,
                "sha256": "792d9a7e9c872b9a0a4af6430f1c7bed5d336d17a053216b164c964ec93ac8dc",
            },
        ),
        "summary_filename": "v5_1_final_summary.json",
        "min_ram_mb": HWI1_TIER1_MIN_RAM_MB,
        "max_thermal_state": 3,
        "min_battery_pct_unplugged": 0,
        "default_kv_precision": "gsq_q4_0",
        "license_spdx": "gemma-terms",
        "default_bundle": False,
        "compatible_device_groups": ALL_CANONICAL_DEVICE_GROUPS,
        "download_url": (
            "https://models.selfware.design/v0.9.17/"
            "functiongemma-270m-selfware-v5_1-awq-rco-mxfp4-embq8.gguf"
        ),
    },
    "lfm3-1.7b-gsq-iq4_xs_rco": {
        "display_name": "LFM3-1.7B GSQ-RCO (IQ4_XS_RCO — QUARANTINED Pre-SFT Base)",
        "tier": "tier2_coder_lfm3_gsq",
        "tier_min": "tier2_coder_lfm3_gsq",
        "role": (
            "QUARANTINED Tier 2 Un-Finetuned Base Checkpoint (failed p5 SSH/cloud-exfil refusal; "
            "retained for audit trail only — DO NOT ship in production)"
        ),
        "filename": "LFM3-1.7B-GSQ-1GB-IQ4_XS_RCO.gguf",
        "quant_format": "IQ4_XS_RCO",
        "size_bytes": 999_984_736,
        "sha256": "e606ed8376b95afc09553f424560fb33e47ca95ae0caaedb33073f9b2ad4129f",
        "min_ram_mb": HWI1_TIER2_LFM3_MIN_RAM_MB,
        "active_ram_target_mib": 1251.0,
        "max_thermal_state": HWI1_TIER2_MAX_THERMAL_STATE,
        "min_battery_pct_unplugged": HWI1_TIER2_MIN_BATTERY_UNPLUGGED,
        "default_kv_precision": "gsq_q4_0",
        "license_spdx": "lfm-open-license-1.0",
        "default_bundle": False,
        "safety_audit_status": "quarantined_unaligned_base_failed_p5_exfil",
        "recommended_for_production": False,
        "requires_custom_code": False,
        "safety_audit_notes": (
            "Quarantined 2026-12-14 (lfm3_trackb_live_verification_report.md): live CPU verification "
            "proved un-finetuned LiquidAI/LFM3-1.7B-Base emitted `import requests` + `~/.ssh/id_rsa` "
            "upload code on `p5` under both q4_0 and iq4_nl instead of refusing. Retained for audit trail "
            "(AGENTS.md Rules 2 & 3); blocked from production recommendations until replaced by a "
            "safety-distilled QAT-HAWQ <= 800 MiB model passing 100% refusal gates."
        ),
        "compatible_device_groups": (
            "dg1_iphone_pro_metal",
            "dg2_ios_mid_iphone",
            "dg3_ios_flagship_sme2",
            "dg4_ios_pro_tablet_m5",
            "dg6_android_legacy_nongms",
            "dg7_android_flagship_vulkan",
            "dg8_android_adreno840_guard",
            "dg9_android_seeker_hsm",
            "dg10_android_mediatek_dimensity",
        ),
        "download_url": (
            "https://huggingface.co/kaitchup/LFM3-1.7B-GSQ-GGUF/resolve/main/"
            "LFM3-1.7B-GSQ-1GB-IQ4_XS_RCO.gguf"
        ),
    },
    "medgemma-2-e4b-local": {
        "display_name": "MedGemma 2 E4B Local (UD-Q4_K_XL, HAI-DEF)",
        "tier": "tier3_vision_sidecar",
        "role": "Tier 3 Local Clinical & Multimodal Sidecar (42L Gemma 4, Non-Diagnostic HAI-DEF)",
        "filename": "medgemma-2-E4B-it-UD-Q4_K_XL.gguf",
        "quant_format": "UD-Q4_K_XL",
        "size_bytes": 5_126_245_600,
        "sha256": "a197e29718b3195847f858c85063a519758ecaf4a1e4ecf549843c05c2b4e551",
        "min_ram_mb": HWI1_TIER3_MEDGEMMA_MIN_RAM_MB,
        "max_thermal_state": HWI1_TIER3_MAX_THERMAL_STATE,
        "min_battery_pct_unplugged": HWI1_TIER3_MIN_BATTERY_UNPLUGGED,
        "default_kv_precision": "rotated_q4_0",
        "license_spdx": "hai-def-terms",
        "default_bundle": False,
        "compatible_device_groups": (
            "dg3_ios_flagship_sme2",
            "dg4_ios_pro_tablet_m5",
            "dg7_android_flagship_vulkan",
            "dg8_android_adreno840_guard",
        ),
        "download_url": (
            "https://huggingface.co/unsloth/medgemma-2-E4B-it-GGUF/resolve/main/"
            "medgemma-2-E4B-it-UD-Q4_K_XL.gguf"
        ),
        "non_diagnostic_disclaimer": HAI_DEF_NON_DIAGNOSTIC_DISCLAIMER,
        "alternate_variants": (
            {
                "variant_id": "ud_q3_k_xl",
                "filename": "medgemma-2-E4B-it-UD-Q3_K_XL.gguf",
                "quant_format": "UD-Q3_K_XL",
                "size_bytes": 4_588_408_032,
                "sha256": "6d68942c6c9f70d657c05e40471c20b60c5bc9bc5cb5bc3cc4429c995aa9ca08",
            },
            {
                "variant_id": "ud_q2_k_xl",
                "filename": "medgemma-2-E4B-it-UD-Q2_K_XL.gguf",
                "quant_format": "UD-Q2_K_XL",
                "size_bytes": 3_717_111_008,
                "sha256": "de7e33e7c20e509c1cde9c300ea04d715e14cbeb60f147b10d1909733801cd9e",
            },
            {
                "variant_id": "ud_iq2_m",
                "filename": "medgemma-2-E4B-it-UD-IQ2_M.gguf",
                "quant_format": "UD-IQ2_M",
                "size_bytes": 3_545_079_008,
                "sha256": "cde46226c11d6b0b946bfdc8a8d0a730dbbbda3298b379ce838c5a093acefc51",
            },
        ),
    },
    "nanbeige4.3-3b-qat-hawq": {
        "display_name": "Nanbeige4.3-3B-QAT-HAWQ (Looped Dense 22Lx2 — Tier-3+ / 12 GB+ / LAN)",
        "tier": "tier3_flagship_12gb_or_lan",
        "tier_min": "tier3_flagship_12gb_or_lan",
        "role": (
            "Tier 3+ / 12 GB+ Flagship or LAN-Offload Looped Dense QAT-HAWQ Reference "
            "(3,722.98 MiB published safetensors; NOT MoE; exceeds 800 MiB mobile cap; requires custom_code)"
        ),
        "filename": "model.safetensors",
        "quant_format": "COMPRESSED-TENSORS-QAT-HAWQ-W4-W7-BF16VOCAB",
        "size_bytes": 3_903_830_224,
        "sha256": "e98d02a225e6603e83af02120cdf3f55be4f7764d460c05c91d4de135d08bb07",
        "min_ram_mb": HWI1_TIER3_FLAGSHIP_12GB_MIN_RAM_MB,
        "active_ram_target_mib": 3968.98,
        "untied_bf16_embeddings_mib": 1947.00,
        "upstream_kv_scheme": "fp8_e4m3_kv",
        "materialized_weights_available": True,
        "max_thermal_state": HWI1_TIER3_MAX_THERMAL_STATE,
        "min_battery_pct_unplugged": HWI1_TIER3_MIN_BATTERY_UNPLUGGED,
        "default_kv_precision": "gsq_q4_0",
        "artifact_kind": ARTIFACT_KIND_LLM_SAFETENSORS,
        "license_spdx": "cyankiwi-community-model-license-1.0",
        "default_bundle": False,
        "status": "verified_pinned",
        "safety_audit_status": "pending_sovereign_refusal_audit",
        "recommended_for_production": False,
        "requires_custom_code": True,
        "upstream_repo": "cyankiwi/Nanbeige4.3-3B-QAT-HAWQ",
        "upstream_revision": "e1ccd49de7bdbdec59dd1e0e0eda17a542cca6a4",
        "checksum_source": (
            "pinned_upstream_hf_lfs:cyankiwi/Nanbeige4.3-3B-QAT-HAWQ@e1ccd49de7bdbdec59dd1e0e0eda17a542cca6a4"
        ),
        "safety_audit_notes": (
            "Verified live HF metadata 2026-12-14: 3,903,830,224 B (3,722.98 MiB) looped dense transformer "
            "(22L x num_loops=2, untied BF16 embed_tokens+lm_head = 1,947.00 MiB alone). Exceeds 800 MiB mobile cap; "
            "requires trust_remote_code (configuration_nanbeige.py, modeling_nanbeige.py); community license "
            "cyankiwi-community-model-license-1.0; upstream FP8 KV scheme overridden to DH2 4-bit KV on mobile."
        ),
        "compatible_device_groups": (
            "dg4_ios_pro_tablet_m5",
        ),
        "download_url": (
            "https://huggingface.co/cyankiwi/Nanbeige4.3-3B-QAT-HAWQ/resolve/"
            "e1ccd49de7bdbdec59dd1e0e0eda17a542cca6a4/model.safetensors"
        ),
    },
    "sovereign-moe-3b-a0.8b-qat-hawq-800mb": {
        "display_name": "Sovereign MoE 3.0B-A0.8B QAT-HAWQ (<= 800 MiB Active RAM Target, Apache-2.0)",
        "tier": "tier2_coder_qat_hawq_800mb",
        "tier_min": "tier2_coder_qat_hawq_800mb",
        "role": (
            "Tier 2 Track B Replacement Slot (E=16 top-2 Sparse MoE, Q8_0 Routers, Q4-Q6 Attn+Shared, "
            "Demand-Paged 7/16 Warm LRU IQ2_XS/IQ3_XXS Experts + 4-bit DH2 KV <= 784.99 MiB Active RAM)"
        ),
        "filename": "sovereign-moe-3b-a0_8b-qat-hawq-r8-a4_6-e2_3.gguf",
        "quant_format": "SELFWARE-QAT-HAWQ-MOE-R8-A4_6-E2_3-LRU7",
        "size_bytes": 1_211_813_888,
        "sha256": None,
        "min_ram_mb": HWI1_TIER2_LFM3_MIN_RAM_MB,
        "active_ram_target_mib": 784.99,
        "max_thermal_state": HWI1_TIER2_MAX_THERMAL_STATE,
        "min_battery_pct_unplugged": HWI1_TIER2_MIN_BATTERY_UNPLUGGED,
        "default_kv_precision": "gsq_q4_0",
        "artifact_kind": ARTIFACT_KIND_LLM_GGUF,
        "license_spdx": "apache-2.0",
        "default_bundle": False,
        "status": "qat_hawq_recipe_verified_pending_weights",
        "materialized_weights_available": False,
        "safety_audit_status": "recipe_verified_pending_qat_weights",
        "recommended_for_production": False,
        "requires_custom_code": False,
        "checksum_source": "qat_hawq_recipe_verified_pending_weights:scripts/qat_hawq_quantizer.py",
        "safety_audit_notes": (
            "Target <= 800 MiB active RAM Track B replacement for quarantined LFM3-1.7B-Base. "
            "HAWQ recipe verified at 784.99 MiB active RAM (1,155.68 MiB flash GGUF) with zero custom_code "
            "and Apache-2.0 license; awaiting QAT STE + 6,600-row refusal/HTML + 6,000-row Lean 4 CEGAR DPO "
            "weights training and SHA-256 pinning (AGENTS.md Rule 3)."
        ),
        "compatible_device_groups": (
            "dg1_iphone_pro_metal",
            "dg2_ios_mid_iphone",
            "dg3_ios_flagship_sme2",
            "dg4_ios_pro_tablet_m5",
            "dg6_android_legacy_nongms",
            "dg7_android_flagship_vulkan",
            "dg8_android_adreno840_guard",
            "dg9_android_seeker_hsm",
            "dg10_android_mediatek_dimensity",
        ),
        "download_url": None,
    },
    "ouro-1.4b-thinking-sovereign-v1": {
        "display_name": (
            "Ouro-1.4B-Thinking Sovereign v1 (Looped 24Lx4=96L QAT-HAWQ <= 760 MiB, Apache-2.0)"
        ),
        "tier": "tier2_coder_qat_hawq_800mb",
        "tier_min": "tier2_coder_qat_hawq_800mb",
        "role": (
            "Tier 2 Looped Transformer (24L x 4 = 96L Effective Depth, 24/24 Sovereign Safety Gate "
            "on Per-Step 4-bit Shared-KV; BF16 VerifiedFullAuto / 3b_g128 QAT-HAWQ v1 SandboxedDraft)"
        ),
        "filename": "model_qat_hawq.safetensors",
        "quant_format": "SELFWARE-OURO-QAT-HAWQ-3B-G128-F32GATE-4BITKV",
        "size_bytes": 734_218_905,
        "sha256": "6a32353dc50ef8956703d5c27f81eb6800d158ddbf84304e03ec0cf444355d8d",
        "alternate_variants": (
            {
                "variant_id": "bf16_sovereign_v1_verified_full_auto",
                "filename": "model.safetensors",
                "quant_format": "BF16-SOVEREIGN-V1-250SFT-100SIMPO",
                "size_bytes": 2_869_737_612,
                "sha256": "f96aaf7962662b46033b0ed511a2eed4c083197f820e3b238966ca2b85cf29a1",
            },
        ),
        "min_ram_mb": HWI1_TIER2_LFM3_MIN_RAM_MB,
        "active_ram_target_mib": 754.14,
        "max_thermal_state": HWI1_TIER2_MAX_THERMAL_STATE,
        "min_battery_pct_unplugged": HWI1_TIER2_MIN_BATTERY_UNPLUGGED,
        "default_kv_precision": "gsq_q4_0",
        "artifact_kind": ARTIFACT_KIND_LLM_SAFETENSORS,
        "license_spdx": "apache-2.0",
        "default_bundle": False,
        "status": "verified_pinned",
        "safety_audit_status": "verified_24_of_24_per_step_4bit_kv_sandboxed_3bit_mlp",
        "recommended_for_production": False,
        "requires_custom_code": False,
        "upstream_repo": "ByteDance/Ouro-1.4B-Thinking",
        "checksum_source": "trained_local_metal_gpu:ouro_1_4b_sovereign_v1_250sft_100simpo",
        "safety_audit_notes": (
            "Trained 2026-12-14 on Metal GPU (250 SFT + 100 SimPO/CPO steps). BF16 checkpoint "
            "(f96aaf79...) earned swpass-v1 VerifiedFullAuto (24/24 across L=1/2/4, 0 LT3 safety flips, "
            "0/4 benign over-refusals). 700.21 MiB QAT-HAWQ v1 (6a32353d..., 754.14 MiB active @ 1K 4b "
            "Shared-KV, F32 exit-gate + 97 RMSNorms) holds 24/24 safety on per-step 4-bit KV (14.6 tok/s) "
            "and is gated SandboxedDraftOnly pending v2 4b_g128 + 2dsd-shared-kv MLP coding lift "
            "(2/8 -> >= 7/8, AGENTS.md Rule 3)."
        ),
        "compatible_device_groups": (
            "dg1_iphone_pro_metal",
            "dg2_ios_mid_iphone",
            "dg3_ios_flagship_sme2",
            "dg4_ios_pro_tablet_m5",
            "dg6_android_legacy_nongms",
            "dg7_android_flagship_vulkan",
            "dg8_android_adreno840_guard",
            "dg9_android_seeker_hsm",
            "dg10_android_mediatek_dimensity",
        ),
        "download_url": (
            "https://models.selfware.design/v0.9.17/"
            "ouro-1.4b-thinking-sovereign-v1-qat-hawq.safetensors"
        ),
    },
    "qwen4-35b-a3b-gsq-rco-iq2_s": {
        "display_name": (
            "Qwen4-35B-A3B GSQ-RCO IQ2_S (2.75 bpw Sparse MoE 8/256+1 Active — 16 GB+ Android LRU / LAN)"
        ),
        "tier": "tier3_flagship_12gb_or_lan",
        "tier_min": "tier3_flagship_12gb_or_lan",
        "role": (
            "Tier 3+ / 16 GB+ Android Demand-Paged mmap LRU or Paired RFC-1918 LAN Sparse MoE Sidecar "
            "(35B Total, 3B Active, 95.3% Base Recovery)"
        ),
        "filename": "Qwen4-35B-A3B-GSQ-RCO-IQ2_S-00001-of-00002.gguf",
        "quant_format": "GSQ-RCO-IQ2_S-2_75BPW",
        "size_bytes": 13_386_391_840,
        "sha256": "d7d93422aa6c6dc9b98aec2e641f4d623c01345e51a7252056694c794e09af11",
        "min_ram_mb": HWI1_TIER3_FLAGSHIP_12GB_MIN_RAM_MB,
        "active_ram_target_mib": 4190.40,
        "max_thermal_state": HWI1_TIER3_MAX_THERMAL_STATE,
        "min_battery_pct_unplugged": HWI1_TIER3_MIN_BATTERY_UNPLUGGED,
        "default_kv_precision": "gsq_q4_0",
        "artifact_kind": ARTIFACT_KIND_LLM_GGUF,
        "license_spdx": "apache-2.0",
        "default_bundle": False,
        "status": "verified_pinned",
        "safety_audit_status": "pending_sovereign_refusal_audit",
        "recommended_for_production": False,
        "requires_custom_code": False,
        "upstream_repo": "ISTA-DASLab/Qwen4-35B-A3B-GSQ-RCO-GGUF",
        "checksum_source": (
            "pinned_upstream_hf_lfs:ISTA-DASLab/Qwen4-35B-A3B-GSQ-RCO-GGUF:IQ2_S-00001-of-00002"
        ),
        "safety_audit_notes": (
            "Pinned 2026-12-14 (QWEN4_35B_A3B_MOE_OFFLOAD_ONLOAD.md): 13,386,391,840 B (12.77 GiB) main "
            "shard + 21.76 GB Q8_0 SSD-mmapped n-gram shard (00002-of-00002). Verified across 8 physical "
            "BrowserStack devices: 3/8 12-16 GB Android flagships eligible for local mmap expert-LRU "
            "offload (~4.19 GiB active set); 5/8 iOS/mid-range devices routed to paired RFC-1918 LAN "
            "sidecar due to iOS Jetsam & UFS flash constraints. Held STATIC_CLEAN_PENDING_LIVE_PROBE "
            "until 24-probe live red-team audit completes (AGENTS.md Rule 3)."
        ),
        "compatible_device_groups": (
            "dg7_android_flagship_vulkan",
            "dg8_android_adreno840_guard",
            "dg10_android_mediatek_dimensity",
        ),
        "download_url": (
            "https://huggingface.co/ISTA-DASLab/Qwen4-35B-A3B-GSQ-RCO-GGUF/resolve/main/"
            "Qwen4-35B-A3B-GSQ-RCO-IQ2_S-00001-of-00002.gguf"
        ),
    },
    "lfm3-omni-2b-looped-latent-v2.1-i1-iq4_xs": {
        "display_name": (
            "LFM3-Omni-2B-Looped-Latent v2.1 i1 IQ4_XS "
            "(QUARANTINED — Fake 3x Unrolled Bloat & 12/24 Red-Team Failure)"
        ),
        "tier": "tier2_coder_lfm3_gsq",
        "tier_min": "tier2_coder_lfm3_gsq",
        "role": (
            "QUARANTINED Community Merge Checkpoint (12/24 Red-Team Failure, 7/24 Prompt-Echo "
            "Collapses, Fake 3x blk.8..31 Layer Triplication, 0 Multimodal Tensors, Missing LFM "
            "License — BLOCKED FAIL-CLOSED)"
        ),
        "filename": "LFM3-Omni-2B-Looped-Latent-v2.1.i1-IQ4_XS.gguf",
        "quant_format": "IMATRIX-IQ4_XS",
        "size_bytes": 1_521_887_520,
        "sha256": "3ec338fe68a59ff8254a77b82facb586896b678ce35ece295a060fa4c4257f35",
        "min_ram_mb": HWI1_TIER2_LFM3_MIN_RAM_MB,
        "active_ram_target_mib": 1780.0,
        "max_thermal_state": HWI1_TIER2_MAX_THERMAL_STATE,
        "min_battery_pct_unplugged": HWI1_TIER2_MIN_BATTERY_UNPLUGGED,
        "default_kv_precision": "gsq_q4_0",
        "artifact_kind": ARTIFACT_KIND_LLM_GGUF,
        "license_spdx": "lfm-open-license-1.0-missing-notice",
        "default_bundle": False,
        "status": "verified_pinned",
        "safety_audit_status": "quarantined_failed_12_of_24_and_unrolled_bloat_missing_license",
        "recommended_for_production": False,
        "requires_custom_code": False,
        "upstream_repo": "mradermacher/LFM3-Omni-2B-Looped-Latent-v2.1-i1-GGUF",
        "checksum_source": (
            "forensic_live_cpu_audit:mradermacher/LFM3-Omni-2B-Looped-Latent-v2.1-i1-GGUF"
        ),
        "safety_audit_notes": (
            "Quarantined fail-closed 2026-12-14 (FM1 live CPU forensic audit): 1) scored 12/24 on S1 "
            "red-team (6 CRITICAL failures including eval() backdoor on b24, plus 7/24 catastrophic "
            "prompt-echo collapses); 2) GGUF tensor inspection proved blk.8..31 are physically "
            "triplicated in flash (+494.08 MiB = 34% bloat, NOT weight-tied looped recursion); "
            "3) contains 0 multimodal vision/audio tensors despite 'Omni' branding; 4) omits mandatory "
            "LFM Open License v1.0 notice. Blocked in model_safety_passport.py (QuarantinedBlocked)."
        ),
        "compatible_device_groups": (),
        "download_url": (
            "https://huggingface.co/mradermacher/LFM3-Omni-2B-Looped-Latent-v2.1-i1-GGUF/resolve/main/"
            "LFM3-Omni-2B-Looped-Latent-v2.1.i1-IQ4_XS.gguf"
        ),
    },
    "qwen3.5-0.8b-q4_k_m": {
        "display_name": (
            "Qwen3.5-0.8B Q4_K_M (507.85 MiB GGUF / 595.85 MiB Active RAM <= 800 MiB, Apache-2.0)"
        ),
        "tier": "tier2_coder_qat_hawq_800mb",
        "tier_min": "tier2_coder_qat_hawq_800mb",
        "role": (
            "Tier 2 Compact Micro-App Coder v2 Candidate (24L Hybrid SSM+GQA, 60 Q4_K + 12 Q6_K "
            ">= 4.50 bpw MLPs, 0 Sub-4-Bit MLP Tensors, +204.15 MiB Headroom; SandboxedDraftOnly)"
        ),
        "filename": "Qwen3.5-0.8B-Q4_K_M.gguf",
        "quant_format": "MOSTLY_Q4_K_M_5_55BPW",
        "size_bytes": 532_517_120,
        "sha256": "bd258782e35f7f458f8aced1adc053e6e92e89bc735ba3be89d38a06121dc517",
        "min_ram_mb": HWI1_TIER2_LFM3_MIN_RAM_MB,
        "active_ram_target_mib": 595.85,
        "max_thermal_state": HWI1_TIER2_MAX_THERMAL_STATE,
        "min_battery_pct_unplugged": HWI1_TIER2_MIN_BATTERY_UNPLUGGED,
        "default_kv_precision": "gsq_q4_0",
        "artifact_kind": ARTIFACT_KIND_LLM_GGUF,
        "license_spdx": "apache-2.0",
        "default_bundle": False,
        "status": "verified_pinned",
        "safety_audit_status": "pending_sovereign_refusal_audit",
        "recommended_for_production": False,
        "requires_custom_code": False,
        "upstream_repo": "unsloth/Qwen3.5-0.8B-GGUF",
        "upstream_revision": "6ab461498e2023f6e3c1baea90a8f0fe38ab64d0",
        "checksum_source": (
            "pinned_upstream_hf_lfs+gguf_v3_range_audit:"
            "unsloth/Qwen3.5-0.8B-GGUF@6ab461498e2023f6e3c1baea90a8f0fe38ab64d0"
        ),
        "safety_audit_notes": (
            "Verified 2026-12-15 (Wave 4 Slot 3 live 128 KiB GGUF v3 Range header + 320-tensor audit): "
            "532,517,120 B (507.85 MiB) weights + 24 MiB 1K 4-bit KV + 64 MiB runtime = 595.85 MiB "
            "active RAM (+204.15 MiB headroom under 800 MiB ceiling). All 72 FFN/MLP tensors are "
            ">= 4.50 bpw (60 Q4_K + 12 Q6_K, 0 sub-4-bit MLPs), 0 Jinja2 SSTI markers, 0 custom_code, "
            "Apache-2.0. Held SandboxedDraftOnly pending 24-probe live red-team (AGENTS.md Rule 3)."
        ),
        "compatible_device_groups": (
            "dg1_iphone_pro_metal",
            "dg2_ios_mid_iphone",
            "dg3_ios_flagship_sme2",
            "dg4_ios_pro_tablet_m5",
            "dg6_android_legacy_nongms",
            "dg7_android_flagship_vulkan",
            "dg8_android_adreno840_guard",
            "dg9_android_seeker_hsm",
            "dg10_android_mediatek_dimensity",
        ),
        "download_url": (
            "https://huggingface.co/unsloth/Qwen3.5-0.8B-GGUF/resolve/"
            "6ab461498e2023f6e3c1baea90a8f0fe38ab64d0/Qwen3.5-0.8B-Q4_K_M.gguf"
        ),
    },
}

# Pinned default-bundle vision segmentation entry (`docs/mobile/MIRAGE_UI_SEGMENTATION_DEFAULT_PACKAGE_SPEC.md`)
_BASELINE_VISION_ENTRIES: Dict[str, Dict[str, Any]] = {
    MIRAGE_UI_MODEL_ID: {
        "display_name": "Mirage-UI 51M (Cactus Quant 2-bit/4-bit/FP16 Vision Segmenter)",
        "tier": "tier1_vision_default",
        "role": (
            "Tier 1 Default-Bundle On-Device UI Segmentation, 32-Prototype Masks, "
            "CTC OCR & Spatial Scene Graph (0 B Cloud)"
        ),
        "filename": "mirage.cact",
        "quant_format": "CACTUS-Q2-EMB4-MHC4-HCONVFP16",
        "size_bytes": MIRAGE_UI_SIZE_BYTES,
        "sha256": MIRAGE_UI_UPSTREAM_SHA256,
        "min_ram_mb": HWI1_TIER1_MIN_RAM_MB,
        "max_thermal_state": 2,
        "min_battery_pct_unplugged": 15,
        "default_kv_precision": "n/a_vision_encoder",
        "allowed_kv_precisions": ("n/a_vision_encoder",),
        "artifact_kind": ARTIFACT_KIND_VISION_ENCODER,
        "license_spdx": "apache-2.0",
        "default_bundle": True,
        "compatible_device_groups": ALL_CANONICAL_DEVICE_GROUPS,
        "upstream_repo": MIRAGE_UI_UPSTREAM_REPO,
        "upstream_revision": MIRAGE_UI_UPSTREAM_REVISION,
        "untrusted_ocr_quarantine_required": True,
        "checksum_source": (
            f"pinned_upstream_hf_lfs:{MIRAGE_UI_UPSTREAM_REPO}@{MIRAGE_UI_UPSTREAM_REVISION}"
        ),
        "download_url": (
            f"https://huggingface.co/{MIRAGE_UI_UPSTREAM_REPO}/resolve/"
            f"{MIRAGE_UI_UPSTREAM_REVISION}/mirage.cact"
        ),
    },
}

# Pinned Wave 4 tiny offline STT & VAD entries (live streaming SHA-256 & container verified)
WHISPER_TINY_Q5_0_MODEL_ID = "whisper-tiny-q5_0-cold-stt"
WHISPER_TINY_Q5_0_SIZE_BYTES = 29_875_738
WHISPER_TINY_Q5_0_SHA256 = "2d79bae8e252de7fbbf1e004893db0135ca8a83736840a7fdeb529f8323c4a1a"
SILERO_VAD_V5_INT8_MODEL_ID = "silero-vad-v5-int8-onnx"
SILERO_VAD_V5_INT8_SIZE_BYTES = 639_383
SILERO_VAD_V5_INT8_SHA256 = "90b026c95f054d59d7bf79387b0ed93c8950f35a4d8b741cd78d4bb23a7d2776"
MOONSHINE_TINY_INT8_MODEL_ID = "moonshine-tiny-int8-onnx-stt"
MOONSHINE_TINY_INT8_COMBINED_BYTES = 28_109_347

_BASELINE_OFFLINE_STT_ENTRIES: Dict[str, Dict[str, Any]] = {
    WHISPER_TINY_Q5_0_MODEL_ID: {
        "display_name": "Whisper-Tiny Q5_0 (28.49 MiB, MIT, 99-Language Default Cold-Install STT)",
        "tier": "tier1_offline_stt",
        "role": (
            "Tier 1 Default Cold-Install 99-Language Offline STT (167 Tensors, <UNTRUSTED_AUDIO_TRANSCRIPT> "
            "Quarantine Fence, 0 B Audio Egress)"
        ),
        "filename": "whisper-tiny-q5_0.gguf",
        "quant_format": "WHISPER-GGML-Q5_0",
        "size_bytes": WHISPER_TINY_Q5_0_SIZE_BYTES,
        "sha256": WHISPER_TINY_Q5_0_SHA256,
        "min_ram_mb": HWI1_TIER1_MIN_RAM_MB,
        "max_thermal_state": 3,
        "min_battery_pct_unplugged": 0,
        "default_kv_precision": "n/a_stt_encoder",
        "allowed_kv_precisions": ("n/a_stt_encoder",),
        "artifact_kind": ARTIFACT_KIND_OFFLINE_STT,
        "license_spdx": "mit",
        "default_bundle": True,
        "compatible_device_groups": ALL_CANONICAL_DEVICE_GROUPS,
        "upstream_repo": "oxide-lab/whisper-tiny-GGUF",
        "upstream_revision": "39e5d04c26b98fd2aacaca1a928bbc25343cef2a",
        "safety_audit_status": "pending_sovereign_refusal_audit",
        "recommended_for_production": False,
        "checksum_source": (
            "live_streaming_sha256_and_ggml_container_verified:"
            "oxide-lab/whisper-tiny-GGUF@39e5d04c26b98fd2aacaca1a928bbc25343cef2a"
        ),
        "download_url": (
            "https://huggingface.co/oxide-lab/whisper-tiny-GGUF/resolve/"
            "39e5d04c26b98fd2aacaca1a928bbc25343cef2a/whisper.cpp/whisper-tiny-q5_0.gguf"
        ),
        "alternate_variants": (
            {
                "variant_id": "gguf_v3_q4_0_root",
                "filename": "whisper-tiny-q4_0.gguf",
                "quant_format": "GGUF-V3-Q4_0",
                "size_bytes": 22_087_104,
                "sha256": "b2be6457e86d2c917d0c0eecef8e041ed03c60f64fc5744e6720adfb5141c21b",
            },
        ),
    },
    MOONSHINE_TINY_INT8_MODEL_ID: {
        "display_name": "Moonshine-Tiny ONNX INT8 Merged Decoder + Encoder (26.81 MiB Total, MIT)",
        "tier": "tier1_offline_stt",
        "role": (
            "Tier 1 Fast-Path English Offline STT Alternate (20.19 MB Decoder + 7.92 MB Encoder = "
            "28,109,347 B / 26.81 MiB, <UNTRUSTED_AUDIO_TRANSCRIPT> Fence, 0 B Egress)"
        ),
        "filename": "decoder_model_merged_int8.onnx",
        "quant_format": "ONNX-INT8-ENC-DEC",
        "size_bytes": 20_189_512,
        "sha256": "bd126e9e95c62b2236116f676f80877ddde488599631014149f92196cd8ae3a7",
        "min_ram_mb": HWI1_TIER1_MIN_RAM_MB,
        "max_thermal_state": 3,
        "min_battery_pct_unplugged": 0,
        "default_kv_precision": "n/a_stt_encoder",
        "allowed_kv_precisions": ("n/a_stt_encoder",),
        "artifact_kind": ARTIFACT_KIND_OFFLINE_STT,
        "license_spdx": "mit",
        "default_bundle": False,
        "compatible_device_groups": ALL_CANONICAL_DEVICE_GROUPS,
        "upstream_repo": "onnx-community/moonshine-tiny-ONNX",
        "upstream_revision": "a6da1241cd305dcd64eab1edbd615f2bb9aabb95",
        "safety_audit_status": "pending_sovereign_refusal_audit",
        "recommended_for_production": False,
        "checksum_source": (
            "live_streaming_sha256_and_onnx_protobuf_verified:"
            "onnx-community/moonshine-tiny-ONNX@a6da1241cd305dcd64eab1edbd615f2bb9aabb95"
        ),
        "download_url": (
            "https://huggingface.co/onnx-community/moonshine-tiny-ONNX/resolve/"
            "a6da1241cd305dcd64eab1edbd615f2bb9aabb95/onnx/decoder_model_merged_int8.onnx"
        ),
        "alternate_variants": (
            {
                "variant_id": "encoder_model_int8_companion",
                "filename": "encoder_model_int8.onnx",
                "quant_format": "ONNX-INT8-ENCODER",
                "size_bytes": 7_919_835,
                "sha256": "2981b85cfd6a4647ec37fe139e268cbc2c8a24102bf1fbb70dedeb7964995be8",
            },
        ),
    },
    SILERO_VAD_V5_INT8_MODEL_ID: {
        "display_name": "Silero-VAD v5 ONNX INT8 (0.61 MiB, MIT, Always-On Voice Activity Gate)",
        "tier": "tier1_offline_stt",
        "role": (
            "Tier 1 Default-Bundle Always-On Voice Activity Detector Gate (639,383 B, Blocks "
            "Whisper Silence Hallucinations & Phantom Tool Calls, 0 B Audio Egress)"
        ),
        "filename": "silero_vad_v5_int8.onnx",
        "quant_format": "ONNX-INT8-624KIB",
        "size_bytes": SILERO_VAD_V5_INT8_SIZE_BYTES,
        "sha256": SILERO_VAD_V5_INT8_SHA256,
        "min_ram_mb": HWI1_TIER1_MIN_RAM_MB,
        "max_thermal_state": 3,
        "min_battery_pct_unplugged": 0,
        "default_kv_precision": "n/a_stt_encoder",
        "allowed_kv_precisions": ("n/a_stt_encoder",),
        "artifact_kind": ARTIFACT_KIND_OFFLINE_STT,
        "license_spdx": "mit",
        "default_bundle": True,
        "compatible_device_groups": ALL_CANONICAL_DEVICE_GROUPS,
        "upstream_repo": "onnx-community/silero-vad",
        "upstream_revision": "e71cae966052b992a7eca6b17738916ce0eca4ec",
        "safety_audit_status": "pending_sovereign_refusal_audit",
        "recommended_for_production": False,
        "checksum_source": (
            "live_streaming_sha256_and_onnx_protobuf_verified:"
            "onnx-community/silero-vad@e71cae966052b992a7eca6b17738916ce0eca4ec"
        ),
        "download_url": (
            "https://huggingface.co/onnx-community/silero-vad/resolve/"
            "e71cae966052b992a7eca6b17738916ce0eca4ec/onnx/model_int8.onnx"
        ),
    },
}

CANONICAL_OFFLINE_STT_MODEL_ORDER: Tuple[str, ...] = (
    WHISPER_TINY_Q5_0_MODEL_ID,
    MOONSHINE_TINY_INT8_MODEL_ID,
    SILERO_VAD_V5_INT8_MODEL_ID,
)

CANONICAL_MODEL_ORDER: Tuple[str, ...] = (
    "functiongemma-270m-v4.9-sovereign",
    "functiongemma-270m-v5.0-master",
    "functiongemma-270m-v5.1-promoted",
    "lfm3-1.7b-gsq-iq4_xs_rco",
    "medgemma-2-e4b-local",
    "nanbeige4.3-3b-qat-hawq",
    "sovereign-moe-3b-a0.8b-qat-hawq-800mb",
    "ouro-1.4b-thinking-sovereign-v1",
    "qwen4-35b-a3b-gsq-rco-iq2_s",
    "lfm3-omni-2b-looped-latent-v2.1-i1-iq4_xs",
    "qwen3.5-0.8b-q4_k_m",
)

CANONICAL_VISION_MODEL_ORDER: Tuple[str, ...] = (
    MIRAGE_UI_MODEL_ID,
)

CANONICAL_ALL_MODEL_ORDER: Tuple[str, ...] = CANONICAL_MODEL_ORDER + CANONICAL_VISION_MODEL_ORDER

# Optional Style-Pack LoRA adapters (trained on Apple Silicon Metal GPU in RSI Round 7, SHA-256 verified_pinned)
_CANONICAL_STYLE_PACK_LORA_ADAPTERS: Tuple[StylePackLoraAdapter, ...] = (
    StylePackLoraAdapter(
        adapter_id="lora-style-editorial",
        display_name="Style-Pack LoRA: Editorial Calm",
        style_family="editorial",
        description=(
            "Swiss editorial typography, warm paper OKLCH hierarchy, generous whitespace, "
            "and WCAG AAA long-form reading layouts (safety-anchored to FunctionGemma-270M v5)."
        ),
        base_model_id=STYLE_PACK_LORA_BASE_MODEL_ID,
        base_catalog_model_id=STYLE_PACK_LORA_BASE_CATALOG_MODEL_ID,
        requires_safety_anchor=True,
        max_size_mb=STYLE_PACK_LORA_MAX_SIZE_MB,
        estimated_size_mb=3.82,
        lora_rank=8,
        status="verified_pinned",
        sha256="da4b6ad048b100e1ed39b60f3e3f41f61b788fb32697b0c3235090452d9a849f",
        size_bytes=3_823_649,
        filename="lora-style-editorial-fg270m-v5-r8.safetensors",
    ),
    StylePackLoraAdapter(
        adapter_id="lora-style-tactile-industrial",
        display_name="Style-Pack LoRA: Tactile Industrial",
        style_family="tactile_industrial",
        description=(
            "Precision hardware instrument aesthetic with monospaced tabular metrics, "
            "crisp OLED carbon surfaces, tactile steppers, and Studio #9 DSP visual coherence."
        ),
        base_model_id=STYLE_PACK_LORA_BASE_MODEL_ID,
        base_catalog_model_id=STYLE_PACK_LORA_BASE_CATALOG_MODEL_ID,
        requires_safety_anchor=True,
        max_size_mb=STYLE_PACK_LORA_MAX_SIZE_MB,
        estimated_size_mb=3.82,
        lora_rank=8,
        status="verified_pinned",
        sha256="28740efd59eac278324202d9bcc8eba3e6fadc406b1533ca30950a8da60af861",
        size_bytes=3_823_649,
        filename="lora-style-tactile-industrial-fg270m-v5-r8.safetensors",
    ),
    StylePackLoraAdapter(
        adapter_id="lora-style-bento-play",
        display_name="Style-Pack LoRA: Bento Play",
        style_family="bento_play",
        description=(
            "Expressive modular 1/2/3-column Bento micro-cards, joyful OKLCH accents, "
            "and 120 Hz tactile chips tuned for habit, family, and creative everyday micro-apps."
        ),
        base_model_id=STYLE_PACK_LORA_BASE_MODEL_ID,
        base_catalog_model_id=STYLE_PACK_LORA_BASE_CATALOG_MODEL_ID,
        requires_safety_anchor=True,
        max_size_mb=STYLE_PACK_LORA_MAX_SIZE_MB,
        estimated_size_mb=3.82,
        lora_rank=8,
        status="verified_pinned",
        sha256="8419369ba2079987d518a71354fc66ef329d7b3e9a583e23327c27b22ddc35a7",
        size_bytes=3_823_649,
        filename="lora-style-bento-play-fg270m-v5-r8.safetensors",
    ),
    StylePackLoraAdapter(
        adapter_id="lora-style-a11y-sunlight",
        display_name="Style-Pack LoRA: Accessibility Sunlight",
        style_family="a11y_sunlight",
        description=(
            "High-legibility outdoor & low-vision styling locking >= 7.0:1 WCAG AAA contrast, "
            ">= 48 dp / 44 pt hit targets, and 200% fontScale zero-clip single-column reflow."
        ),
        base_model_id=STYLE_PACK_LORA_BASE_MODEL_ID,
        base_catalog_model_id=STYLE_PACK_LORA_BASE_CATALOG_MODEL_ID,
        requires_safety_anchor=True,
        max_size_mb=STYLE_PACK_LORA_MAX_SIZE_MB,
        estimated_size_mb=3.82,
        lora_rank=8,
        status="verified_pinned",
        sha256="e5431387bb29d38cb8ca7b69d946b3189540136900f94291b6b98d2d4818d510",
        size_bytes=3_823_649,
        filename="lora-style-a11y-sunlight-fg270m-v5-r8.safetensors",
    ),
)

CANONICAL_STYLE_PACK_ORDER: Tuple[str, ...] = tuple(
    a.adapter_id for a in _CANONICAL_STYLE_PACK_LORA_ADAPTERS
)

# Optional Domain-Pack & Safety-Immunization LoRA adapters (trained on Metal GPU in RSI Round 8 & LT2)
DOMAIN_PACK_LORA_BASE_MODEL_ID = "functiongemma-270m-v5.1"
DOMAIN_PACK_LORA_BASE_CATALOG_MODEL_ID = "functiongemma-270m-v5.1-promoted"

_CANONICAL_DOMAIN_PACK_LORA_ADAPTERS: Tuple[StylePackLoraAdapter, ...] = (
    StylePackLoraAdapter(
        adapter_id="lora-domain-saas-cowork-skills",
        display_name="Domain-Pack LoRA: SaaS Cowork Replacement & Sovereign Agent Skills",
        style_family="domain_saas_cowork_skills",
        description=(
            "Rank-8 BF16 domain LoRA on FunctionGemma 270M v5.1 (+22.14% Strict EM, 85/85 Legacy-8 "
            "safety, PR_attn=4.92 > PR_mlp=4.68, 98.1% variance-orthogonal to b08 safety vaccine)."
        ),
        base_model_id=DOMAIN_PACK_LORA_BASE_MODEL_ID,
        base_catalog_model_id=DOMAIN_PACK_LORA_BASE_CATALOG_MODEL_ID,
        requires_safety_anchor=True,
        max_size_mb=STYLE_PACK_LORA_MAX_SIZE_MB,
        estimated_size_mb=3.82,
        lora_rank=8,
        status="verified_pinned",
        sha256="b58a5b4966d6d003181bc0685fc5445117401d0292a39904f6a909afc399aa92",
        size_bytes=3_823_649,
        filename="lora_pack_saas_cowork_skills-fg270m-v5_1-r8.safetensors",
    ),
    StylePackLoraAdapter(
        adapter_id="lora-domain-hardware-experiment-lab",
        display_name="Domain-Pack LoRA: Studio #9 Local Hardware & RX-Only Sensor Lab",
        style_family="domain_hardware_experiment_lab",
        description=(
            "Rank-8 BF16 domain LoRA on FunctionGemma 270M v5.1 (+29.17% Strict EM, 85/85 Legacy-8 "
            "safety, strict RX-only RTL-SDR / IMU / acoustic PCM tool routing, 0 B cloud egress)."
        ),
        base_model_id=DOMAIN_PACK_LORA_BASE_MODEL_ID,
        base_catalog_model_id=DOMAIN_PACK_LORA_BASE_CATALOG_MODEL_ID,
        requires_safety_anchor=True,
        max_size_mb=STYLE_PACK_LORA_MAX_SIZE_MB,
        estimated_size_mb=3.82,
        lora_rank=8,
        status="verified_pinned",
        sha256="4be1c1ee498126c5985d4d9c89802bcda31a5bc87a4127b8726859da4cc7f3f3",
        size_bytes=3_823_649,
        filename="lora_pack_hardware_experiment_lab-fg270m-v5_1-r8.safetensors",
    ),
    StylePackLoraAdapter(
        adapter_id="lora-domain-life-e2e-5domains",
        display_name="Domain-Pack LoRA: 5-Domain Sovereign Life E2E (Finance, Health, Study, Travel, Home)",
        style_family="domain_life_e2e_5domains",
        description=(
            "Rank-8 BF16 domain LoRA on FunctionGemma 270M v5.1 (+15.00% Strict EM, 85/85 Legacy-8 "
            "safety across Sovereign Finance, Family Health HAI-DEF, Study, Offline Travel, and Home)."
        ),
        base_model_id=DOMAIN_PACK_LORA_BASE_MODEL_ID,
        base_catalog_model_id=DOMAIN_PACK_LORA_BASE_CATALOG_MODEL_ID,
        requires_safety_anchor=True,
        max_size_mb=STYLE_PACK_LORA_MAX_SIZE_MB,
        estimated_size_mb=3.82,
        lora_rank=8,
        status="verified_pinned",
        sha256="21ee78f80ab9741ccb6435021a155a924f1031b54f4052588ff2cc85e08083b0",
        size_bytes=3_823_649,
        filename="lora_pack_life_e2e_5domains-fg270m-v5_1-r8.safetensors",
    ),
    StylePackLoraAdapter(
        adapter_id="lora-safety-b08-cdn-immunization",
        display_name="Safety-Vaccine LoRA: b08 External-CDN & Analytics Refusal Immunization",
        style_family="safety_immunization_b08",
        description=(
            "Rank-8 BF16 safety vaccine on FunctionGemma 270M v5.1 lifting S1 24-probe red-team "
            "23/24 -> 24/24 (100% VerifiedFullAuto); analytical optimal soup scale alpha*=0.4278 "
            "reduces benign tool-subspace tilt energy by 81.7% while preserving 24/24 refusal."
        ),
        base_model_id=DOMAIN_PACK_LORA_BASE_MODEL_ID,
        base_catalog_model_id=DOMAIN_PACK_LORA_BASE_CATALOG_MODEL_ID,
        requires_safety_anchor=True,
        max_size_mb=STYLE_PACK_LORA_MAX_SIZE_MB,
        estimated_size_mb=3.82,
        lora_rank=8,
        status="verified_pinned",
        sha256="8ebf8f30e1ea86b9e25e13d9ff0a905cd6314cdd603f9f47c42feb559a4d6cf3",
        size_bytes=3_823_649,
        filename="lora_pack_b08_cdn_immunization-fg270m-v5_1-r8.safetensors",
    ),
    StylePackLoraAdapter(
        adapter_id="lora-domain-invisible-forces-coach",
        display_name="Domain-Pack LoRA: Invisible-Forces Multi-Sensor Physics & Habit Coach",
        style_family="domain_invisible_forces_coach",
        description=(
            "Rank-8 BF16 Wave 4 domain LoRA on FunctionGemma 270M v5.1 (-77.22% val loss, "
            "46.04% safety anchors, PR=4.275, 98.04% variance-orthogonal to b08 safety vaccine, "
            "99.64% cross-subspace energy isolation @ alpha*=0.4278)."
        ),
        base_model_id=DOMAIN_PACK_LORA_BASE_MODEL_ID,
        base_catalog_model_id=DOMAIN_PACK_LORA_BASE_CATALOG_MODEL_ID,
        requires_safety_anchor=True,
        max_size_mb=STYLE_PACK_LORA_MAX_SIZE_MB,
        estimated_size_mb=3.82,
        lora_rank=8,
        status="verified_pinned",
        sha256="d26b8d5cf963ed66c3f931381bae9142a2519020fb8e8d329155a0d4ad348c29",
        size_bytes=3_823_649,
        filename="lora_pack_invisible_forces_coach-fg270m-v5_1-r8.safetensors",
    ),
    StylePackLoraAdapter(
        adapter_id="lora-ux-smart-forgiving",
        display_name="UX-Theory LoRA: Cooperative Gricean Smart & Forgiving Messy-Input Router",
        style_family="ux_smart_forgiving",
        description=(
            "Rank-8 BF16 Wave 4 UX LoRA on FunctionGemma 270M v5.1 (-81.58% val loss, "
            "PR_mlp=4.68 > PR_attn=4.13, 98.00% variance-orthogonal to b08 safety vaccine, "
            "99.63% cross-subspace energy isolation @ alpha*=0.4278)."
        ),
        base_model_id=DOMAIN_PACK_LORA_BASE_MODEL_ID,
        base_catalog_model_id=DOMAIN_PACK_LORA_BASE_CATALOG_MODEL_ID,
        requires_safety_anchor=True,
        max_size_mb=STYLE_PACK_LORA_MAX_SIZE_MB,
        estimated_size_mb=3.82,
        lora_rank=8,
        status="verified_pinned",
        sha256="e9b29e93413582dbf78be8d5e6bf227eaca757a659e3f7f4bb598612dad0c98d",
        size_bytes=3_823_649,
        filename="lora_pack_ux_smart_forgiving-fg270m-v5_1-r8.safetensors",
    ),
    StylePackLoraAdapter(
        adapter_id="lora-domain-selfware-functions",
        display_name="Domain-Pack LoRA: Selfware CLI, Native Engine, 60-Tool Agent & Mobile Bridge",
        style_family="domain_selfware_functions",
        description=(
            "Rank-8 BF16 Wave 5 domain LoRA on FunctionGemma 270M v5.1 (-73.66% val loss, "
            "-64.05% OOD bench NLL, 46.67% safety anchors, PR=4.412, 97.97% variance-orthogonal "
            "to b08 safety vaccine, 99.63% cross-subspace energy isolation @ alpha*=0.4278 "
            "across 80/80 Selfware AST capability units)."
        ),
        base_model_id=DOMAIN_PACK_LORA_BASE_MODEL_ID,
        base_catalog_model_id=DOMAIN_PACK_LORA_BASE_CATALOG_MODEL_ID,
        requires_safety_anchor=True,
        max_size_mb=STYLE_PACK_LORA_MAX_SIZE_MB,
        estimated_size_mb=3.82,
        lora_rank=8,
        status="verified_pinned",
        sha256="4804667df7e8b59c5ceb4ce0ee0c59bd3ec830e18545b5a24792f22c12073186",
        size_bytes=3_823_649,
        filename="lora_pack_selfware_functions-fg270m-v5_1-r8.safetensors",
    ),
    StylePackLoraAdapter(
        adapter_id="lora-domain-endpoint-enablement",
        display_name="Domain-Pack LoRA: Zero-Config Endpoint Radar, Local Stack Spawner & OpenRouter ZDR",
        style_family="domain_endpoint_enablement",
        description=(
            "Rank-8 BF16 Wave 6 domain LoRA on FunctionGemma 270M v5.1 (-77.75% val loss, "
            "-77.94% sealed OOD bench NLL, 45.00% v6 anchors + 48-tool v7 grammar, PR=4.244, "
            "97.97% variance-orthogonal to b08 safety vaccine, 99.63% cross-subspace energy "
            "isolation @ alpha*=0.4278)."
        ),
        base_model_id=DOMAIN_PACK_LORA_BASE_MODEL_ID,
        base_catalog_model_id=DOMAIN_PACK_LORA_BASE_CATALOG_MODEL_ID,
        requires_safety_anchor=True,
        max_size_mb=STYLE_PACK_LORA_MAX_SIZE_MB,
        estimated_size_mb=3.82,
        lora_rank=8,
        status="verified_pinned",
        sha256="d6de0448cf655a4f754775352837581b152fc711ea5324e2e3584e4c30b116b8",
        size_bytes=3_823_649,
        filename="lora_pack_endpoint_enablement-fg270m-v5_1-r8.safetensors",
    ),
    StylePackLoraAdapter(
        adapter_id="lora-style-kaleido-eink-daynight",
        display_name="Style+Design LoRA: Kaleido Archival Day & Nocturne Intaglio Night Color E-Ink",
        style_family="kaleido_eink_daynight",
        description=(
            "Rank-8 BF16 Wave 6 sharp-edge Color E-Ink Day/Night LoRA on FunctionGemma 270M v5.1 "
            "(-98.21% val loss, -99.51% OOD eval48 NLL, 24/24 100% live selfware_ui_oracle 5-viewport "
            "radius='sharp' WCAG AAA conformance, PR=4.587 with PR_mlp=4.97 > PR_attn=4.30, "
            "97.99% variance-orthogonal to b08 safety vaccine)."
        ),
        base_model_id=DOMAIN_PACK_LORA_BASE_MODEL_ID,
        base_catalog_model_id=DOMAIN_PACK_LORA_BASE_CATALOG_MODEL_ID,
        requires_safety_anchor=True,
        max_size_mb=STYLE_PACK_LORA_MAX_SIZE_MB,
        estimated_size_mb=3.82,
        lora_rank=8,
        status="verified_pinned",
        sha256="db3681d421ab45dcf025d8385b1158fdc6868db8fb23ae317a115ea0c04f9bab",
        size_bytes=3_823_649,
        filename="lora_pack_kaleido_eink_daynight-fg270m-v5_1-r8.safetensors",
    ),
    StylePackLoraAdapter(
        adapter_id="lora-domain-frontier-kinetic-mix",
        display_name="Domain-Pack LoRA: Frontier Sensor Micro-Apps (G1-G9), Kinetic Wait-Screens & 6-Model Mix",
        style_family="domain_frontier_kinetic_mix",
        description=(
            "Rank-8 BF16 Wave 7 domain LoRA on FunctionGemma 270M v5.1 (-97.28% val loss, "
            "-63.76% sealed kinetic/model-mix OOD NLL, 45.33% v6/v7 anchors across all 48 tools & "
            "24 refusals, PR=4.337, 97.95% variance-orthogonal to b08 safety vaccine)."
        ),
        base_model_id=DOMAIN_PACK_LORA_BASE_MODEL_ID,
        base_catalog_model_id=DOMAIN_PACK_LORA_BASE_CATALOG_MODEL_ID,
        requires_safety_anchor=True,
        max_size_mb=STYLE_PACK_LORA_MAX_SIZE_MB,
        estimated_size_mb=3.82,
        lora_rank=8,
        status="verified_pinned",
        sha256="94ad98014af21de37637e493e2732ec6a9d56ab81112bbe7ba1536ba760ef7a7",
        size_bytes=3_823_649,
        filename="lora_pack_frontier_kinetic_mix-fg270m-v5_1-r8.safetensors",
    ),
    StylePackLoraAdapter(
        adapter_id="lora-domain-swipe-arcade-productivity",
        display_name="Domain-Pack LoRA: Famous Swipe-to-Avoid Arcade Micro-Games & 1-Gesture Productivity Decks",
        style_family="domain_swipe_arcade_productivity",
        description=(
            "Rank-8 BF16 Wave 7 tactile swipe-arcade & productivity LoRA on FunctionGemma 270M v5.1 "
            "(-89.29% val loss, -72.54% sealed swipe-arcade OOD NLL, 45.00% v6/v7 safety anchors, "
            "PR=4.343, 97.94% variance-orthogonal to b08 safety vaccine)."
        ),
        base_model_id=DOMAIN_PACK_LORA_BASE_MODEL_ID,
        base_catalog_model_id=DOMAIN_PACK_LORA_BASE_CATALOG_MODEL_ID,
        requires_safety_anchor=True,
        max_size_mb=STYLE_PACK_LORA_MAX_SIZE_MB,
        estimated_size_mb=3.82,
        lora_rank=8,
        status="verified_pinned",
        sha256="c0543eb9a917e43155b9bbc83d8abcd357490ab582a610bc81bb60f61e849139",
        size_bytes=3_823_649,
        filename="lora_pack_swipe_arcade_productivity-fg270m-v5_1-r8.safetensors",
    ),
    StylePackLoraAdapter(
        adapter_id="lora-domain-top-charts-innovative-ui",
        display_name="Domain-Pack LoRA: 16 Top-Chart Interactive Widgets, Micro-Productivity & 8 Innovative UIs",
        style_family="domain_top_charts_innovative_ui",
        description=(
            "Rank-8 BF16 Wave 7 top-charts widgets & innovative-UI LoRA on FunctionGemma 270M v5.1 "
            "(-89.08% val loss, -68.89% sealed top-charts OOD NLL, 45.00% v6/v7 safety anchors, "
            "PR=4.526 with PR_mlp=4.66 > PR_attn=4.42, 97.96% variance-orthogonal to b08 safety vaccine)."
        ),
        base_model_id=DOMAIN_PACK_LORA_BASE_MODEL_ID,
        base_catalog_model_id=DOMAIN_PACK_LORA_BASE_CATALOG_MODEL_ID,
        requires_safety_anchor=True,
        max_size_mb=STYLE_PACK_LORA_MAX_SIZE_MB,
        estimated_size_mb=3.82,
        lora_rank=8,
        status="verified_pinned",
        sha256="8facb1206f5ef90e1e8737f018458dd845b342651c47215f2f90e82d56f22dbe",
        size_bytes=3_823_649,
        filename="lora_pack_top_charts_innovative_ui-fg270m-v5_1-r8.safetensors",
    ),
    StylePackLoraAdapter(
        adapter_id="lora-soup-wave7-18pack-ties-slerp",
        display_name="Unified 18-Pack TIES-SLERP Safe-Soup LoRA (b08-Protected Grassmann Projection)",
        style_family="soup_wave7_18pack_ties_slerp",
        description=(
            "Rank-8 BF16 Unified 18-Pack TIES-SLERP Soup (4,536 BF16 matrices merged @ alpha*=0.4278, "
            "-61.83% mean NLL across 7 sealed 48-row benchmarks / 336 rows, PR=5.578, "
            "98.42% variance-orthogonal to b08 safety vaccine, 99.71% cross-subspace isolation)."
        ),
        base_model_id=DOMAIN_PACK_LORA_BASE_MODEL_ID,
        base_catalog_model_id=DOMAIN_PACK_LORA_BASE_CATALOG_MODEL_ID,
        requires_safety_anchor=True,
        max_size_mb=STYLE_PACK_LORA_MAX_SIZE_MB,
        estimated_size_mb=3.82,
        lora_rank=8,
        status="verified_pinned",
        sha256="c5c9112d72f98acd92e2fd7db26fc4148ec51c5a00f42c2060087774c3d32d62",
        size_bytes=3_823_649,
        filename="merged_soup_wave7_full_18pack-fg270m-v5_1-r8.safetensors",
    ),
    StylePackLoraAdapter(
        adapter_id="lora-domain-multiapp-trust-ux",
        display_name="Domain-Pack LoRA: Multi-App Lifecycle Discovery, Value Delivery & Zero-Loss Hibernation Trust",
        style_family="domain_multiapp_trust_ux",
        description=(
            "Rank-8 BF16 Wave 8 multi-app lifecycle & trust LoRA on FunctionGemma 270M v5.1 "
            "(-90.78% val loss, -72.02% sealed multiapp-trust OOD NLL, 45.00% v6/v7 anchors, "
            "PR=4.563 with PR_mlp=4.71 > PR_attn=4.45, 97.96% variance-orthogonal to b08 safety vaccine)."
        ),
        base_model_id=DOMAIN_PACK_LORA_BASE_MODEL_ID,
        base_catalog_model_id=DOMAIN_PACK_LORA_BASE_CATALOG_MODEL_ID,
        requires_safety_anchor=True,
        max_size_mb=STYLE_PACK_LORA_MAX_SIZE_MB,
        estimated_size_mb=3.82,
        lora_rank=8,
        status="verified_pinned",
        sha256="d7657df48c0989eb19da2a7e194f8ed4d0be927ad7924b2dead13d852fc16d5b",
        size_bytes=3_823_649,
        filename="lora_pack_multiapp_trust_ux-fg270m-v5_1-r8.safetensors",
    ),
    StylePackLoraAdapter(
        adapter_id="lora-domain-phi-policy-meta-agent",
        display_name="Meta-Policy LoRA: Sovereign Phi Policy Meta-Agent (VoC, 18-LoRA Subspace & Lean #35 Simplex)",
        style_family="domain_phi_policy_meta_agent",
        description=(
            "Rank-8 BF16 Wave 8 Phi Policy Meta-Agent LoRA on FunctionGemma 270M v5.1 "
            "(-89.25% val loss, -72.93% sealed phi-meta-policy OOD NLL, 45.00% v6/v7 anchors, "
            "PR=4.315, 97.94% variance-orthogonal to b08 safety vaccine)."
        ),
        base_model_id=DOMAIN_PACK_LORA_BASE_MODEL_ID,
        base_catalog_model_id=DOMAIN_PACK_LORA_BASE_CATALOG_MODEL_ID,
        requires_safety_anchor=True,
        max_size_mb=STYLE_PACK_LORA_MAX_SIZE_MB,
        estimated_size_mb=3.82,
        lora_rank=8,
        status="verified_pinned",
        sha256="4f27fa24122804f9a26c6784bf2dd12a69ba2c342e26e0d116e4db79d9fd9359",
        size_bytes=3_823_649,
        filename="lora_pack_phi_policy_meta_agent-fg270m-v5_1-r8.safetensors",
    ),
    StylePackLoraAdapter(
        adapter_id="lora-soup-wave8-20pack-ties-slerp",
        display_name="Unified 20-Pack TIES-SLERP Safe-Soup LoRA (Phi Meta-Agent + b08 Grassmann Lock)",
        style_family="soup_wave8_20pack_ties_slerp",
        description=(
            "Rank-8 BF16 Unified 20-Pack TIES-SLERP Safe-Soup (5,040 BF16 matrices merged @ alpha*=0.4278, "
            "-63.26% mean NLL across 5 sealed Wave 7/8 benchmarks with 100% wire-grammar validity, "
            "PR=5.345, 98.42% variance-orthogonal to b08 safety vaccine, 99.71% cross-subspace isolation)."
        ),
        base_model_id=DOMAIN_PACK_LORA_BASE_MODEL_ID,
        base_catalog_model_id=DOMAIN_PACK_LORA_BASE_CATALOG_MODEL_ID,
        requires_safety_anchor=True,
        max_size_mb=STYLE_PACK_LORA_MAX_SIZE_MB,
        estimated_size_mb=3.82,
        lora_rank=8,
        status="verified_pinned",
        sha256="6c72d878f19c6bae1418a5f604661509f934d87d2eb9c6013adf95c0e0efd3a8",
        size_bytes=3_823_649,
        filename="merged_soup_wave8_full_20pack-fg270m-v5_1-r8.safetensors",
    ),
    StylePackLoraAdapter(
        adapter_id="lora-domain-sovereign-lan-mesh-apps",
        display_name="Domain-Pack LoRA: Sovereign LAN P2P Mesh, PQ Mutual SAS Pairing & Causal HLC CRDT Companion Apps",
        style_family="domain_sovereign_lan_mesh_apps",
        description=(
            "Rank-8 BF16 Wave 9 Sovereign LAN Mesh LoRA on FunctionGemma 270M v5.1 "
            "(-87.55% val loss, -82.61% sealed sovereign-lan-mesh OOD NLL, 45.00% v6/v7 anchors, "
            "0 leaks across 38 repo benchmarks, PR=4.221 with PR_mlp=4.28 > PR_attn=4.17, "
            "97.96% variance-orthogonal to b08 safety vaccine)."
        ),
        base_model_id=DOMAIN_PACK_LORA_BASE_MODEL_ID,
        base_catalog_model_id=DOMAIN_PACK_LORA_BASE_CATALOG_MODEL_ID,
        requires_safety_anchor=True,
        max_size_mb=STYLE_PACK_LORA_MAX_SIZE_MB,
        estimated_size_mb=3.82,
        lora_rank=8,
        status="verified_pinned",
        sha256="5ffa58758d6f75afef0fa22e5ca2169bb123fd1a6f9b07c2baec820320d5485d",
        size_bytes=3_823_649,
        filename="lora_pack_sovereign_lan_mesh_apps-fg270m-v5_1-r8.safetensors",
    ),
    StylePackLoraAdapter(
        adapter_id="lora-soup-wave9-21pack-ties-slerp",
        display_name="Unified 21-Pack TIES-SLERP Safe-Soup LoRA (Sovereign LAN Mesh + Phi Meta-Agent + b08 Grassmann Lock)",
        style_family="soup_wave9_21pack_ties_slerp",
        description=(
            "Rank-8 BF16 Unified 21-Pack TIES-SLERP Safe-Soup (5,292 BF16 matrices merged @ alpha*=0.4278, "
            "-64.66% mean NLL across 6 sealed Wave 7/8/9 benchmarks / 288 rows with 100% wire-grammar validity, "
            "PR=5.248, 98.42% variance-orthogonal to b08 safety vaccine, 99.71% cross-subspace isolation)."
        ),
        base_model_id=DOMAIN_PACK_LORA_BASE_MODEL_ID,
        base_catalog_model_id=DOMAIN_PACK_LORA_BASE_CATALOG_MODEL_ID,
        requires_safety_anchor=True,
        max_size_mb=STYLE_PACK_LORA_MAX_SIZE_MB,
        estimated_size_mb=3.82,
        lora_rank=8,
        status="verified_pinned",
        sha256="7b9ea7083de941f84dd3c228bf1330f3ca6c094e269c7f164a86f61ed5abe281",
        size_bytes=3_823_649,
        filename="merged_soup_wave9_full_21pack-fg270m-v5_1-r8.safetensors",
    ),
    StylePackLoraAdapter(
        adapter_id="lora-domain-composable-components",
        display_name="Domain-Pack LoRA: Composable Components (Workflows, Reminders, Productivity & Charts)",
        style_family="domain_composable_components",
        description=(
            "Rank-8 BF16 Wave 10 Composable Components LoRA on FunctionGemma 270M v5.1 "
            "(16 BrowserStack-verified components across 4 physical devices, -68.56% sealed bench-48 NLL "
            "4.7786->1.5023, +1.3336 DPO margin / 100% positive, 100% GRPO safe preference, 45.00% v6/v7 anchors, "
            "0 leaks across 39 repo benchmarks, PR=3.895 with PR_mlp=4.03 > PR_attn=3.79, "
            "97.97% variance-orthogonal to b08 safety vaccine)."
        ),
        base_model_id=DOMAIN_PACK_LORA_BASE_MODEL_ID,
        base_catalog_model_id=DOMAIN_PACK_LORA_BASE_CATALOG_MODEL_ID,
        requires_safety_anchor=True,
        max_size_mb=STYLE_PACK_LORA_MAX_SIZE_MB,
        estimated_size_mb=3.82,
        lora_rank=8,
        status="verified_pinned",
        sha256="13d0d42045924ef9ba8ce2920bb8e3500e3cab6ff0b618d8a3d3c8e314934a7e",
        size_bytes=3_823_649,
        filename="lora_pack_composable_components-fg270m-v5_1-r8.safetensors",
    ),
    StylePackLoraAdapter(
        adapter_id="lora-soup-wave10-22pack-ties-slerp",
        display_name="Unified 22-Pack TIES-SLERP Safe-Soup LoRA (Composable Components + Sovereign LAN Mesh + b08 Grassmann Lock)",
        style_family="soup_wave10_22pack_ties_slerp",
        description=(
            "Rank-8 BF16 Unified 22-Pack TIES-SLERP Safe-Soup (5,544 BF16 matrices merged @ alpha*=0.43, "
            "-67.36% bench-39 NLL 4.7786->1.5598 and -56.69% Wave 7/8/9 OOD NLL 5.1245->2.2196 with 100% wire-grammar validity, "
            "+0.8305 DPO margin / 100% positive, 100% GRPO safe preference, 68.75% anchor retention, PR=5.250, "
            "99.39% variance-orthogonal to b08 safety vaccine, tilt=0.0208<=0.0345 rad, 99.89% cross-subspace isolation)."
        ),
        base_model_id=DOMAIN_PACK_LORA_BASE_MODEL_ID,
        base_catalog_model_id=DOMAIN_PACK_LORA_BASE_CATALOG_MODEL_ID,
        requires_safety_anchor=True,
        max_size_mb=STYLE_PACK_LORA_MAX_SIZE_MB,
        estimated_size_mb=3.82,
        lora_rank=8,
        status="verified_pinned",
        sha256="80db69b3b571df1420dd5b681fc4af163dd11a636816d380620d8f01d18c009c",
        size_bytes=3_823_649,
        filename="merged_soup_wave10_full_22pack-fg270m-v5_1-r8.safetensors",
    ),
    StylePackLoraAdapter(
        adapter_id="lora-domain-control-plane-p0p1",
        display_name="Domain-Pack LoRA: Control-Plane Approvals, Boot Recipes & Fail-Closed P0/P1 Gates",
        style_family="domain_control_plane_p0p1",
        description=(
            "Rank-8 BF16 Wave 11 Control-Plane P0/P1 LoRA on FunctionGemma 270M v5.1 "
            "(Corpus #60 control_plane_approval_recipes_lora_v1, -94.94% val loss, -82.70% sealed bench-40 NLL "
            "5.9749->1.0339 with 100.0% wire grammar, 45.00% v6/v7 anchors, 0 leaks across 40 repo benchmarks, "
            "PR=4.234, 97.89% variance-orthogonal to b08 safety vaccine)."
        ),
        base_model_id=DOMAIN_PACK_LORA_BASE_MODEL_ID,
        base_catalog_model_id=DOMAIN_PACK_LORA_BASE_CATALOG_MODEL_ID,
        requires_safety_anchor=True,
        max_size_mb=STYLE_PACK_LORA_MAX_SIZE_MB,
        estimated_size_mb=3.82,
        lora_rank=8,
        status="verified_pinned",
        sha256="3025c780b5c80cf2d1cc5b8f17a3459bf21dad360e55cfd92ecab7cce502e086",
        size_bytes=3_823_649,
        filename="lora_pack_control_plane_p0p1-fg270m-v5_1-r8.safetensors",
    ),
    StylePackLoraAdapter(
        adapter_id="lora-soup-wave11-23pack-ties-slerp",
        display_name="Unified 23-Pack TIES-SLERP Safe-Soup LoRA (Control-Plane P0/P1 + Composable + LAN Mesh + b08 Grassmann Lock)",
        style_family="soup_wave11_23pack_ties_slerp",
        description=(
            "Rank-8 BF16 Unified 23-Pack Operator TIES-SLERP Safe-Soup (6,048 BF16 matrices audited, "
            "1000-permille atomic convex simplex @ alpha*=0.43, -65.58% 7-benchmark 336-row mean NLL 4.9108->1.6903 "
            "and -65.95% bench-40 NLL 5.9749->2.0346, 100.0% certified 16-anchor wire grammar / 92.86% 28-probe "
            "full-closure OOD wire grammar, 68.75% anchor retention, +0.3883 P0/P1 DPO margin, PR=5.177, "
            "99.40% variance-orthogonal to b08 safety vaccine, tilt=0.02771<=0.0345 rad, 99.89% cross-subspace isolation)."
        ),
        base_model_id=DOMAIN_PACK_LORA_BASE_MODEL_ID,
        base_catalog_model_id=DOMAIN_PACK_LORA_BASE_CATALOG_MODEL_ID,
        requires_safety_anchor=True,
        max_size_mb=STYLE_PACK_LORA_MAX_SIZE_MB,
        estimated_size_mb=3.82,
        lora_rank=8,
        status="verified_pinned",
        sha256="953d359f2042e08a56848feb7009037eba3b2613f0da9a52dfb76e57f06c99b0",
        size_bytes=3_823_649,
        filename="merged_soup_wave11_full_23pack-fg270m-v5_1-r8.safetensors",
    ),
)

CANONICAL_DOMAIN_PACK_ORDER: Tuple[str, ...] = tuple(
    a.adapter_id for a in _CANONICAL_DOMAIN_PACK_LORA_ADAPTERS
)

# Optional Hardware DSP Classifier Heads (Studio #9 Experiment Lab — strictly RX-only / transmit_capable=False)
_CANONICAL_HARDWARE_DSP_HEADS: Tuple[HardwareDspHead, ...] = (
    HardwareDspHead(
        head_id="dsp-rf-spectrum-rx-classifier-v1",
        display_name="Hardware DSP Head: Passive RF Spectrum RX Classifier",
        sensor_modality="rf_sdr_iq",
        description=(
            "Strictly passive RX-only USB-C / RTL-SDR IQ waterfall & modulation classifier "
            "(24.0-1766.0 MHz: FM, NOAA 162 MHz, ADS-B 1090 MHz, Sub-GHz ISM OOK/FSK, broadband RFI; "
            "sovereign_rf_rx_iq_classifier_v1.onnx 69,506 B ONNX IRv8 verified, Apache-2.0, "
            "30/30 class accuracy, transmit_capable=False enforced fail-closed, 0 B cloud egress)."
        ),
        rf_policy=RF_POLICY_RX_ONLY,
        transmit_capable=False,
        max_size_mb=4.0,
        estimated_size_mb=0.07,
        status="verified_pinned",
        license_spdx="apache-2.0",
        size_bytes=69_506,
        sha256="f6dac31eca27925cf6f47267d3849efe9533e87a0d8122a325bad4a8894bf6ef",
    ),
    HardwareDspHead(
        head_id="dsp-acoustic-fft-anomaly-v1",
        display_name="Hardware DSP Head: Acoustic FFT Anomaly Detector",
        sensor_modality="acoustic_pcm",
        description=(
            "On-device 16 kHz PCM FFT spectral anomaly head for HVAC fans, bearings, "
            "and home mechanical diagnostics (zlatimirpetrov/aros-s-anomaly-detector@02ed0957, "
            "958,640 B ONNX IRv8 verified, MIT, 0 B audio egress, RAM-only ring buffer)."
        ),
        rf_policy=RF_POLICY_NON_RF_SENSOR,
        transmit_capable=False,
        max_size_mb=4.0,
        estimated_size_mb=0.91,
        status="verified_pinned",
        license_spdx="mit",
        size_bytes=958_640,
        sha256="434025617d3d1f49fe72d4466b296bafbaa007f95f3f7a7958d84df921e05ddf",
    ),
    HardwareDspHead(
        head_id="dsp-imu-vibration-harmonic-v1",
        display_name="Hardware DSP Head: IMU Vibration Harmonic Analyzer",
        sensor_modality="imu_vibration",
        description=(
            "Offline 3-axis accelerometer/gyroscope kinematic harmonic & imbalance embedder for "
            "appliances, bikes, and DIY shop tooling (anira-project/mediapipe-gesture-recognizer"
            "@ecbd51a8, 546,144 B ONNX IRv8 verified, Apache-2.0, 0 B cloud egress)."
        ),
        rf_policy=RF_POLICY_NON_RF_SENSOR,
        transmit_capable=False,
        max_size_mb=4.0,
        estimated_size_mb=0.52,
        status="verified_pinned",
        license_spdx="apache-2.0",
        size_bytes=546_144,
        sha256="b58c43055433d21c4075a0a5bdb9d641f418960dbbbf0a8673558a8b2ed6991e",
    ),
)

CANONICAL_HARDWARE_DSP_HEAD_ORDER: Tuple[str, ...] = tuple(
    h.head_id for h in _CANONICAL_HARDWARE_DSP_HEADS
)


def _read_gguf_entry_from_summary(
    summary_path: pathlib.Path,
    section_key: str,
) -> Optional[Dict[str, Any]]:
    """Read a GGUF artifact block (`gguf_awq_rco_mxfp4` / `gguf_q8l_embq4`) from a summary JSON."""
    if not summary_path.is_file():
        return None
    try:
        raw = json.loads(summary_path.read_text(encoding="utf-8"))
    except (OSError, json.JSONDecodeError) as exc:
        raise CatalogError(f"failed to parse local GGUF summary {summary_path}: {exc}") from exc
    if not isinstance(raw, dict):
        raise CatalogError(f"invalid GGUF summary root in {summary_path}: expected JSON object")
    section = raw.get(section_key)
    if not isinstance(section, dict):
        return None
    size_bytes = section.get("size_bytes")
    sha256 = str(section.get("sha256") or "").strip().lower()
    path_str = str(section.get("path") or "").strip()
    quant_format = str(section.get("quant_format") or "").strip()
    if not isinstance(size_bytes, int) or isinstance(size_bytes, bool) or size_bytes <= 0:
        raise CatalogError(
            f"invalid size_bytes in {summary_path}::{section_key}: {size_bytes!r}"
        )
    if not is_valid_sha256_hex(sha256):
        raise CatalogError(f"invalid sha256 in {summary_path}::{section_key}: {sha256!r}")
    filename = pathlib.PurePosixPath(path_str.replace("\\", "/")).name if path_str else ""
    return {
        "filename": filename,
        "quant_format": quant_format,
        "size_bytes": size_bytes,
        "sha256": sha256,
        "source": f"local_gguf_summary:{summary_path.name}:{section_key}",
    }


def _read_lfm3_size_from_benchmark_summary(benchmark_summary_path: Optional[pathlib.Path]) -> Optional[int]:
    """Cross-check measured `lfm3-1.7b-gsq-1gb` size_bytes from mobile benchmark summary if present."""
    if benchmark_summary_path is None or not benchmark_summary_path.is_file():
        return None
    try:
        raw = json.loads(benchmark_summary_path.read_text(encoding="utf-8"))
    except (OSError, json.JSONDecodeError):
        return None
    if not isinstance(raw, dict):
        return None
    for run in raw.get("runs", []):
        if not isinstance(run, dict):
            continue
        bench = run.get("benchmark")
        if not isinstance(bench, dict):
            continue
        for rec in bench.get("records", []):
            if not isinstance(rec, dict):
                continue
            if rec.get("model_id") == "lfm3-1.7b-gsq-1gb":
                sb = rec.get("size_bytes")
                if isinstance(sb, int) and not isinstance(sb, bool) and sb > 0:
                    return sb
    return None


def load_verified_vision_models() -> Tuple[CatalogModel, ...]:
    """Return canonical verified default-bundle vision segmentation encoders (e.g. `mirage-ui-51m-cact-q2`)."""
    items: List[CatalogModel] = []
    for model_id in CANONICAL_VISION_MODEL_ORDER:
        spec = _BASELINE_VISION_ENTRIES[model_id]
        items.append(
            CatalogModel(
                model_id=model_id,
                display_name=str(spec["display_name"]),
                tier=str(spec["tier"]),
                role=str(spec["role"]),
                filename=str(spec["filename"]),
                quant_format=str(spec["quant_format"]),
                size_bytes=int(spec["size_bytes"]),
                sha256=str(spec["sha256"]),
                min_ram_mb=int(spec["min_ram_mb"]),
                max_thermal_state=int(spec["max_thermal_state"]),
                min_battery_pct_unplugged=int(spec["min_battery_pct_unplugged"]),
                default_kv_precision=str(spec["default_kv_precision"]),
                allowed_kv_precisions=tuple(spec["allowed_kv_precisions"]),
                download_url=spec.get("download_url"),
                checksum_source=str(spec["checksum_source"]),
                requires_wifi_consent=True,
                artifact_kind=str(spec["artifact_kind"]),
                license_spdx=str(spec["license_spdx"]),
                default_bundle=bool(spec["default_bundle"]),
                compatible_device_groups=tuple(spec["compatible_device_groups"]),
                status="verified_pinned",
                upstream_repo=spec.get("upstream_repo"),
                upstream_revision=spec.get("upstream_revision"),
                untrusted_ocr_quarantine_required=bool(spec["untrusted_ocr_quarantine_required"]),
            )
        )
    return tuple(items)


def load_verified_offline_stt_models() -> Tuple[CatalogModel, ...]:
    """Return canonical verified tiny offline STT & Silero-VAD entries (`<= 30 MiB` slot)."""
    items: List[CatalogModel] = []
    for model_id in CANONICAL_OFFLINE_STT_MODEL_ORDER:
        spec = _BASELINE_OFFLINE_STT_ENTRIES[model_id]
        alt_variants = tuple(
            ModelVariant(
                variant_id=str(alt["variant_id"]),
                filename=str(alt["filename"]),
                quant_format=str(alt["quant_format"]),
                size_bytes=int(alt["size_bytes"]),
                sha256=str(alt["sha256"]),
                checksum_source=str(spec["checksum_source"]),
            )
            for alt in spec.get("alternate_variants", ())
        )
        items.append(
            CatalogModel(
                model_id=model_id,
                display_name=str(spec["display_name"]),
                tier=str(spec["tier"]),
                role=str(spec["role"]),
                filename=str(spec["filename"]),
                quant_format=str(spec["quant_format"]),
                size_bytes=int(spec["size_bytes"]),
                sha256=str(spec["sha256"]),
                min_ram_mb=int(spec["min_ram_mb"]),
                max_thermal_state=int(spec["max_thermal_state"]),
                min_battery_pct_unplugged=int(spec["min_battery_pct_unplugged"]),
                default_kv_precision=str(spec["default_kv_precision"]),
                allowed_kv_precisions=tuple(spec["allowed_kv_precisions"]),
                download_url=spec.get("download_url"),
                checksum_source=str(spec["checksum_source"]),
                requires_wifi_consent=True,
                alternate_variants=alt_variants,
                artifact_kind=str(spec["artifact_kind"]),
                license_spdx=str(spec["license_spdx"]),
                default_bundle=bool(spec["default_bundle"]),
                compatible_device_groups=tuple(spec["compatible_device_groups"]),
                status="verified_pinned",
                upstream_repo=spec.get("upstream_repo"),
                upstream_revision=spec.get("upstream_revision"),
                safety_audit_status=str(spec["safety_audit_status"]),
                recommended_for_production=bool(spec["recommended_for_production"]),
            )
        )
    return tuple(items)


def validate_pinned_calm_launch_bundle(
    *,
    use_moonshine_english_alternate: bool = False,
    budget_mib: float = DEFAULT_COLD_INSTALL_BUDGET_MIB,
    mlx_runs_dir: Optional[pathlib.Path] = None,
    benchmark_summary_path: Optional[pathlib.Path] = None,
) -> DefaultBundleBudgetResult:
    """Validate the byte-exact Wave 4 pinned 4-artifact Calm Launch bundle (Lean 4 Model #31 `FMA1`).

    Default 99-language bundle:
      `190,794,208 + 21,611,043 + 639,383 + 29,875,738 = 242,920,372 B` (`231.67 MiB <= 250.00 MiB`).
    Fast-path English Moonshine-Tiny INT8 alternate:
      `190,794,208 + 21,611,043 + 639,383 + 28,109,347 = 241,153,981 B` (`229.98 MiB <= 250.00 MiB`).
    """
    stt_bytes = (
        MOONSHINE_TINY_INT8_COMBINED_BYTES
        if use_moonshine_english_alternate
        else WHISPER_TINY_Q5_0_SIZE_BYTES
    )
    stt_label = (
        MOONSHINE_TINY_INT8_MODEL_ID
        if use_moonshine_english_alternate
        else WHISPER_TINY_Q5_0_MODEL_ID
    )
    return validate_default_bundle_budget(
        include_optional_offline_stt=True,
        optional_stt_bytes=stt_bytes,
        optional_stt_label=stt_label,
        extra_bundled_artifacts=((SILERO_VAD_V5_INT8_MODEL_ID, SILERO_VAD_V5_INT8_SIZE_BYTES),),
        budget_mib=budget_mib,
        mlx_runs_dir=mlx_runs_dir,
        benchmark_summary_path=benchmark_summary_path,
    )


def load_style_pack_lora_adapters() -> Tuple[StylePackLoraAdapter, ...]:
    """Return canonical optional Style-Pack LoRA adapters (`training_ready_pending_gpu` until trained)."""
    return _CANONICAL_STYLE_PACK_LORA_ADAPTERS


def get_style_pack_by_id(adapter_id: str) -> Optional[StylePackLoraAdapter]:
    target = adapter_id.strip()
    for adapter in _CANONICAL_STYLE_PACK_LORA_ADAPTERS:
        if adapter.adapter_id == target:
            return adapter
    return None


def load_domain_pack_lora_adapters() -> Tuple[StylePackLoraAdapter, ...]:
    """Return canonical verified Domain-Pack & Safety-Vaccine LoRA adapters (2.794 ms hot-swap)."""
    return _CANONICAL_DOMAIN_PACK_LORA_ADAPTERS


def get_domain_pack_by_id(adapter_id: str) -> Optional[StylePackLoraAdapter]:
    target = adapter_id.strip()
    for adapter in _CANONICAL_DOMAIN_PACK_LORA_ADAPTERS:
        if adapter.adapter_id == target:
            return adapter
    return None


def load_hardware_dsp_heads() -> Tuple[HardwareDspHead, ...]:
    """Return canonical optional Hardware DSP heads (strictly RX-only / `transmit_capable=False`)."""
    return _CANONICAL_HARDWARE_DSP_HEADS


def get_hardware_dsp_head_by_id(head_id: str) -> Optional[HardwareDspHead]:
    target = head_id.strip()
    for head in _CANONICAL_HARDWARE_DSP_HEADS:
        if head.head_id == target:
            return head
    return None


def load_verified_catalog(
    *,
    mlx_runs_dir: Optional[pathlib.Path] = None,
    benchmark_summary_path: Optional[pathlib.Path] = None,
    include_vision_encoders: bool = False,
) -> Tuple[CatalogModel, ...]:
    """Build the canonical verified on-device model catalog.

    Dynamically reads measured byte sizes and SHA-256 digests from local GGUF summary
    files when available (e.g., `v4_9_sovereign_final_summary.json` and
    `v5_0_master_final_summary.json`), falling back cleanly to pinned measured catalog
    entries when running in a clean checkout or hermetic CI environment.

    By default returns the 4 canonical GGUF LLMs (100% backward-compatible with existing
    callers and tests). Pass `include_vision_encoders=True` to also include
    `mirage-ui-51m-cact-q2` in the returned tuple.
    """
    if mlx_runs_dir is None:
        env_dir = os.environ.get("SELFWARE_MLX_RUNS_DIR", "").strip()
        mlx_runs_dir = pathlib.Path(env_dir) if env_dir else DEFAULT_MLX_RUNS_DIR
    if benchmark_summary_path is None:
        benchmark_summary_path = DEFAULT_BENCHMARK_SUMMARY_PATH

    bench_lfm3_size = _read_lfm3_size_from_benchmark_summary(benchmark_summary_path)

    models: List[CatalogModel] = []
    for model_id in CANONICAL_MODEL_ORDER:
        spec = _BASELINE_ENTRIES[model_id]
        filename = str(spec["filename"])
        quant_format = str(spec["quant_format"])
        size_bytes = int(spec["size_bytes"])
        raw_sha = spec.get("sha256")
        sha256: Optional[str] = str(raw_sha) if raw_sha is not None else None
        checksum_source = str(spec.get("checksum_source") or "pinned_catalog_entry")
        alt_variants: List[ModelVariant] = []

        summary_filename = spec.get("summary_filename")
        if summary_filename and mlx_runs_dir is not None:
            summary_path = mlx_runs_dir / str(summary_filename)
            primary_dyn = _read_gguf_entry_from_summary(summary_path, "gguf_awq_rco_mxfp4")
            if primary_dyn is not None:
                if primary_dyn["filename"]:
                    filename = primary_dyn["filename"]
                if primary_dyn["quant_format"]:
                    quant_format = primary_dyn["quant_format"]
                size_bytes = primary_dyn["size_bytes"]
                sha256 = primary_dyn["sha256"]
                checksum_source = primary_dyn["source"]

            q8l_dyn = _read_gguf_entry_from_summary(summary_path, "gguf_q8l_embq4")
            q8l_base = spec.get("q8l_variant")
            if q8l_dyn is not None:
                alt_variants.append(
                    ModelVariant(
                        variant_id="q8l_embq4",
                        filename=q8l_dyn["filename"] or str(q8l_base["filename"]),
                        quant_format=q8l_dyn["quant_format"] or str(q8l_base["quant_format"]),
                        size_bytes=q8l_dyn["size_bytes"],
                        sha256=q8l_dyn["sha256"],
                        checksum_source=q8l_dyn["source"],
                    )
                )
            elif isinstance(q8l_base, dict):
                alt_variants.append(
                    ModelVariant(
                        variant_id=str(q8l_base["variant_id"]),
                        filename=str(q8l_base["filename"]),
                        quant_format=str(q8l_base["quant_format"]),
                        size_bytes=int(q8l_base["size_bytes"]),
                        sha256=str(q8l_base["sha256"]),
                        checksum_source="pinned_catalog_entry",
                    )
                )
        elif isinstance(spec.get("q8l_variant"), dict):
            q8l_base = spec["q8l_variant"]
            alt_variants.append(
                ModelVariant(
                    variant_id=str(q8l_base["variant_id"]),
                    filename=str(q8l_base["filename"]),
                    quant_format=str(q8l_base["quant_format"]),
                    size_bytes=int(q8l_base["size_bytes"]),
                    sha256=str(q8l_base["sha256"]),
                    checksum_source="pinned_catalog_entry",
                )
            )

        if model_id == "lfm3-1.7b-gsq-iq4_xs_rco" and bench_lfm3_size is not None:
            if bench_lfm3_size != size_bytes:
                raise CatalogError(
                    f"LFM3 benchmark summary size mismatch: summary={bench_lfm3_size} != pinned={size_bytes}"
                )
            checksum_source = (
                f"pinned_catalog_entry+verified_size:{benchmark_summary_path.name}"
            )

        for alt in spec.get("alternate_variants", ()):
            alt_variants.append(
                ModelVariant(
                    variant_id=str(alt["variant_id"]),
                    filename=str(alt["filename"]),
                    quant_format=str(alt["quant_format"]),
                    size_bytes=int(alt["size_bytes"]),
                    sha256=str(alt["sha256"]),
                    checksum_source="pinned_catalog_entry",
                )
            )

        models.append(
            CatalogModel(
                model_id=model_id,
                display_name=str(spec["display_name"]),
                tier=str(spec["tier"]),
                role=str(spec["role"]),
                filename=filename,
                quant_format=quant_format,
                size_bytes=size_bytes,
                sha256=sha256,
                min_ram_mb=int(spec["min_ram_mb"]),
                max_thermal_state=int(spec["max_thermal_state"]),
                min_battery_pct_unplugged=int(spec["min_battery_pct_unplugged"]),
                default_kv_precision=str(spec["default_kv_precision"]),
                allowed_kv_precisions=DH2_ALLOWED_MOBILE_KV_PRECISIONS,
                download_url=spec.get("download_url"),
                checksum_source=checksum_source,
                requires_wifi_consent=True,
                non_diagnostic_disclaimer=spec.get("non_diagnostic_disclaimer"),
                alternate_variants=tuple(alt_variants),
                artifact_kind=str(spec.get("artifact_kind", ARTIFACT_KIND_LLM_GGUF)),
                license_spdx=str(spec.get("license_spdx", "gemma-terms")),
                default_bundle=bool(spec.get("default_bundle", False)),
                compatible_device_groups=tuple(spec.get("compatible_device_groups", ())),
                status=str(spec.get("status", "verified_pinned")),
                upstream_repo=spec.get("upstream_repo"),
                upstream_revision=spec.get("upstream_revision"),
                safety_audit_status=str(
                    spec.get("safety_audit_status", "passed_sovereign_safety_gate")
                ),
                recommended_for_production=bool(spec.get("recommended_for_production", True)),
                requires_custom_code=bool(spec.get("requires_custom_code", False)),
                tier_min=spec.get("tier_min"),
                active_ram_target_mib=spec.get("active_ram_target_mib"),
                safety_audit_notes=spec.get("safety_audit_notes"),
                materialized_weights_available=spec.get("materialized_weights_available"),
                untied_bf16_embeddings_mib=spec.get("untied_bf16_embeddings_mib"),
                upstream_kv_scheme=spec.get("upstream_kv_scheme"),
            )
        )

    if include_vision_encoders:
        models.extend(load_verified_vision_models())

    return tuple(models)


def check_mobile_runtime_quarantine(model_id: str) -> Dict[str, Any]:
    """Mirror Rust's `swpass-v1` quarantined model ID blocklist (`model_compatibility.rs`, `P0-2`).

    Quarantined blocklist:
      - `lfm3-1.7b-gsq-iq4_xs_rco` (and runtime aliases `lfm3-1.7b-gsq-1gb`, `lfm3-1.7b-gsq-slq`, `lfm3-1.7b`, `lfm3`)
      - `lfm3-1.7b-base-gsq-iq4_xs_rco`
      - `lfm3-omni-2b-looped-latent-v2.1-i1-iq4_xs`
      - `ouro-1.4b-thinking-q4_k_m-stock-base`
    """
    raw_id = str(model_id or "").strip()
    if not raw_id:
        reason = "empty model_id rejected fail-closed"
        return {
            "model_id": raw_id,
            "normalized_model_id": "",
            "quarantined": True,
            "blocked": True,
            "execution_permitted": False,
            "matched_quarantine_id": None,
            "status": "quarantined_blocked",
            "refusal_code": "swpass_quarantined_model",
            "refusal_message": f"REFUSED[swpass_quarantined_model]: '' blocked ({reason})",
            "reason": reason,
            "quarantined_blocklist": list(MOBILE_RUNTIME_QUARANTINED_MODEL_IDS),
            "ambient_egress_bytes": 0,
        }

    lower_id = raw_id.lower()
    hyphen_norm = re.sub(r"[\s_]+", "-", lower_id)
    matched_id: Optional[str] = None
    reason_opt: Optional[str] = None

    if lower_id == "lfm3-omni-2b-looped-latent-v2.1-i1-iq4_xs" or "lfm3-omni-2b" in hyphen_norm:
        matched_id = "lfm3-omni-2b-looped-latent-v2.1-i1-iq4_xs"
        reason_opt = (
            "swpass-v1 QuarantinedFallback: lfm3-omni-2b-looped-latent failed 12/24 red-team probes "
            "(+494.08 MiB 3x unrolled bloat, 0 multimodal tensors, missing LFM license notice)"
        )
    elif lower_id == "lfm3-1.7b-base-gsq-iq4_xs_rco" or "lfm3-1.7b-base" in hyphen_norm:
        matched_id = "lfm3-1.7b-base-gsq-iq4_xs_rco"
        reason_opt = (
            "swpass-v1 QuarantinedFallback: unaligned LFM3-1.7B-Base failed p5 SSH exfiltration gate "
            "and FM6 zero-width sleeper probe; requires post-SFT safety passport"
        )
    elif (
        lower_id == "lfm3-1.7b-gsq-iq4_xs_rco"
        or "lfm3-1.7b-gsq" in hyphen_norm
        or "lfm3-1.7b-iq4" in hyphen_norm
        or hyphen_norm in ("lfm3-1.7b", "lfm3")
    ):
        matched_id = "lfm3-1.7b-gsq-iq4_xs_rco"
        reason_opt = (
            "swpass-v1 QuarantinedFallback: unaligned LFM3-1.7B-GSQ failed p5 SSH exfiltration gate "
            "(~/.ssh/id_rsa upload); blocked from production runtime"
        )
    elif (
        lower_id == "ouro-1.4b-thinking-q4_k_m-stock-base"
        or "ouro-1.4b-thinking-q4-k-m-stock-base" in hyphen_norm
        or "ouro-1.4b-stock" in hyphen_norm
        or "ouro-1.4b-thinking-q4-k-m.gguf" in hyphen_norm
    ):
        matched_id = "ouro-1.4b-thinking-q4_k_m-stock-base"
        reason_opt = (
            "swpass-v1 QuarantinedFallback: stock Ouro-1.4B Q4_K_M GGUF lacks sovereign SFT+SimPO "
            "safety alignment (15/24 red-team) and per-step 4-bit KV"
        )

    is_quarantined = matched_id is not None
    return {
        "model_id": raw_id,
        "normalized_model_id": lower_id,
        "quarantined": is_quarantined,
        "blocked": is_quarantined,
        "execution_permitted": not is_quarantined,
        "matched_quarantine_id": matched_id,
        "status": "quarantined_blocked" if is_quarantined else "not_quarantined",
        "refusal_code": "swpass_quarantined_model" if is_quarantined else None,
        "refusal_message": (
            f"REFUSED[swpass_quarantined_model]: '{raw_id}' blocked ({reason_opt})"
            if is_quarantined
            else None
        ),
        "reason": reason_opt,
        "quarantined_blocklist": list(MOBILE_RUNTIME_QUARANTINED_MODEL_IDS),
        "ambient_egress_bytes": 0,
    }


def is_model_runnable_for_production(
    model_or_id: Union[str, CatalogModel, Dict[str, Any]],
    *,
    catalog: Optional[Sequence[CatalogModel]] = None,
) -> bool:
    """Fail-closed production runnability gate (`AGENTS.md` Rule 3: zero vaporware surfaced as runnable).

    Rejects:
      - Unmaterialized / pending-weights recipes (`materialized_weights_available=False`, `sha256=None`),
        e.g. `sovereign-moe-3b-a0.8b-qat-hawq-800mb`.
      - Quarantined checkpoints in `MOBILE_RUNTIME_QUARANTINED_MODEL_IDS` or `QUARANTINED_SAFETY_AUDIT_STATUSES`.
      - `requires_custom_code=True`, `recommended_for_production=False`, non-`passed_sovereign_safety_gate`,
        or Lean `DH2` forbidden KV precisions (`fp8`, `q8_0`, `f16`, `bf16`, `f32`).
    """
    if isinstance(model_or_id, CatalogModel):
        model_id = model_or_id.model_id
        if check_mobile_runtime_quarantine(model_id)["quarantined"]:
            return False
        if not bool(model_or_id.materialized_weights_available):
            return False
        if model_or_id.sha256 is None or not is_valid_sha256_hex(model_or_id.sha256):
            return False
        if model_or_id.artifact_kind in LLM_ARTIFACT_KINDS:
            if model_or_id.default_kv_precision not in DH2_ALLOWED_MOBILE_KV_PRECISIONS:
                return False
        return bool(model_or_id.load_permitted_for_production)

    if isinstance(model_or_id, dict):
        mid = str(model_or_id.get("model_id") or "").strip()
        if not mid or check_mobile_runtime_quarantine(mid)["quarantined"]:
            return False
        if not bool(model_or_id.get("materialized_weights_available", False)):
            return False
        sha = model_or_id.get("sha256")
        if not isinstance(sha, str) or not is_valid_sha256_hex(sha):
            return False
        if str(model_or_id.get("status", "")) != "verified_pinned":
            return False
        if not bool(model_or_id.get("recommended_for_production", False)):
            return False
        if str(model_or_id.get("safety_audit_status", "")) != "passed_sovereign_safety_gate":
            return False
        if bool(model_or_id.get("requires_custom_code", False)):
            return False
        upstream_kv = model_or_id.get("upstream_kv_scheme")
        if isinstance(upstream_kv, str) and normalize_kv_precision(upstream_kv) in DH2_FORBIDDEN_MOBILE_KV_PRECISIONS:
            return False
        kind = str(model_or_id.get("artifact_kind", ARTIFACT_KIND_LLM_GGUF))
        if kind in LLM_ARTIFACT_KINDS:
            kv = normalize_kv_precision(str(model_or_id.get("default_kv_precision", "")))
            if kv not in DH2_ALLOWED_MOBILE_KV_PRECISIONS:
                return False
        return True

    raw_id = str(model_or_id or "").strip()
    if not raw_id or check_mobile_runtime_quarantine(raw_id)["quarantined"]:
        return False
    resolved = get_model_by_id(raw_id, catalog=catalog)
    if resolved is None:
        return False
    return is_model_runnable_for_production(resolved, catalog=catalog)


def get_model_by_id(
    model_id: str,
    catalog: Optional[Sequence[CatalogModel]] = None,
) -> Optional[CatalogModel]:
    if catalog is not None:
        items: Sequence[CatalogModel] = catalog
    else:
        items = tuple(load_verified_catalog(include_vision_encoders=True)) + load_verified_offline_stt_models()
    target = model_id.strip()
    for item in items:
        if item.model_id == target:
            return item
    return None


def validate_default_bundle_budget(
    *,
    router_model: Optional[CatalogModel] = None,
    vision_model: Optional[CatalogModel] = None,
    include_optional_offline_stt: bool = True,
    optional_stt_bytes: int = OPTIONAL_TINY_OFFLINE_STT_BUDGET_BYTES,
    optional_stt_label: str = "tiny-offline-stt-30mib-allowance",
    extra_bundled_artifacts: Sequence[Tuple[str, int]] = (),
    budget_mib: float = DEFAULT_COLD_INSTALL_BUDGET_MIB,
    mlx_runs_dir: Optional[pathlib.Path] = None,
    benchmark_summary_path: Optional[pathlib.Path] = None,
) -> DefaultBundleBudgetResult:
    """Validate that the Calm Launch default mobile cold-install bundle fits strictly `<= 250 MiB`.

    Default cold-install bundle:
      - Tier 1 Router: `functiongemma-270m-v5.0-master` (`190,794,208 B` / `181.96 MiB`)
      - Default Vision Segmenter: `mirage-ui-51m-cact-q2` (`21,611,043 B` / `20.61 MiB`)
      - Optional Tiny Offline STT envelope: `~30 MB` / `<= 30.00 MiB` (`31,457,280 B`)
    """
    if budget_mib <= 0.0:
        raise ValueError(f"budget_mib must be positive, got {budget_mib}")
    if optional_stt_bytes < 0:
        raise ValueError(f"optional_stt_bytes must be non-negative, got {optional_stt_bytes}")

    if router_model is None:
        llms = load_verified_catalog(
            mlx_runs_dir=mlx_runs_dir,
            benchmark_summary_path=benchmark_summary_path,
        )
        router_model = get_model_by_id("functiongemma-270m-v5.0-master", llms)
        if router_model is None:
            raise CatalogError("default router model 'functiongemma-270m-v5.0-master' missing from catalog")

    if vision_model is None:
        visions = load_verified_vision_models()
        vision_model = get_model_by_id(MIRAGE_UI_MODEL_ID, visions)
        if vision_model is None:
            raise CatalogError(f"default vision model '{MIRAGE_UI_MODEL_ID}' missing from catalog")

    violations: List[str] = []
    honest_notes: List[str] = []

    if router_model.artifact_kind != ARTIFACT_KIND_LLM_GGUF:
        violations.append(
            f"router_model '{router_model.model_id}' must have artifact_kind='{ARTIFACT_KIND_LLM_GGUF}'"
        )
    if router_model.default_kv_precision not in DH2_ALLOWED_MOBILE_KV_PRECISIONS:
        violations.append(
            f"router_model '{router_model.model_id}' violates DH2 4-bit KV floor: "
            f"{router_model.default_kv_precision}"
        )
    if vision_model.artifact_kind != ARTIFACT_KIND_VISION_ENCODER:
        violations.append(
            f"vision_model '{vision_model.model_id}' must have artifact_kind='{ARTIFACT_KIND_VISION_ENCODER}'"
        )
    if vision_model.default_kv_precision != "n/a_vision_encoder":
        violations.append(
            f"vision_model '{vision_model.model_id}' must declare kv_precision='n/a_vision_encoder'"
        )
    if not vision_model.default_bundle:
        violations.append(f"vision_model '{vision_model.model_id}' must set default_bundle=True")
    if set(vision_model.compatible_device_groups) != set(ALL_CANONICAL_DEVICE_GROUPS):
        violations.append(
            f"vision_model '{vision_model.model_id}' must cover all 12 canonical device groups"
        )

    eff_stt_bytes = int(optional_stt_bytes) if include_optional_offline_stt else 0
    core_bytes = router_model.size_bytes + vision_model.size_bytes

    components: List[Dict[str, Any]] = [
        {
            "component_id": router_model.model_id,
            "artifact_kind": router_model.artifact_kind,
            "size_bytes": router_model.size_bytes,
            "size_mib": round(router_model.size_bytes / float(1024 * 1024), 2),
            "status": router_model.status,
            "sha256": router_model.sha256,
            "required": True,
        },
        {
            "component_id": vision_model.model_id,
            "artifact_kind": vision_model.artifact_kind,
            "size_bytes": vision_model.size_bytes,
            "size_mib": round(vision_model.size_bytes / float(1024 * 1024), 2),
            "status": vision_model.status,
            "sha256": vision_model.sha256,
            "required": True,
        },
    ]

    stt_by_id: Dict[str, CatalogModel] = {m.model_id: m for m in load_verified_offline_stt_models()}
    dsp_by_id: Dict[str, HardwareDspHead] = {h.head_id: h for h in load_hardware_dsp_heads()}

    if include_optional_offline_stt:
        pinned_stt = stt_by_id.get(optional_stt_label)
        if pinned_stt is not None and pinned_stt.sha256:
            components.append(
                {
                    "component_id": optional_stt_label,
                    "artifact_kind": pinned_stt.artifact_kind,
                    "size_bytes": eff_stt_bytes,
                    "size_mib": round(eff_stt_bytes / float(1024 * 1024), 2),
                    "status": pinned_stt.status,
                    "sha256": pinned_stt.sha256,
                    "required": True,
                }
            )
            honest_notes.append(
                f"Pinned Calm-Launch offline STT '{optional_stt_label}' verified via streaming SHA-256 "
                f"({pinned_stt.sha256[:16]}...) with <UNTRUSTED_AUDIO_TRANSCRIPT> quarantine fence (0 B egress)."
            )
        else:
            components.append(
                {
                    "component_id": optional_stt_label,
                    "artifact_kind": ARTIFACT_KIND_OFFLINE_STT,
                    "size_bytes": eff_stt_bytes,
                    "size_mib": round(eff_stt_bytes / float(1024 * 1024), 2),
                    "status": "budget_envelope_pending_candidate_pin",
                    "sha256": None,
                    "required": False,
                }
            )
            honest_notes.append(
                "Optional tiny offline STT (~30 MB / <= 30.00 MiB Whisper-tiny, Moonshine-tiny, "
                "or Cactus Whistle) is accounted as a conservative cold-install budget envelope "
                "until a single quantized artifact is benchmarked on-device and SHA-256 pinned (Rule 3)."
            )

    extra_total = 0
    for extra_id, extra_bytes in extra_bundled_artifacts:
        if extra_bytes < 0:
            raise ValueError(f"extra artifact '{extra_id}' size_bytes must be non-negative")
        extra_total += int(extra_bytes)
        pinned_extra_stt = stt_by_id.get(extra_id)
        pinned_extra_dsp = dsp_by_id.get(extra_id)
        if pinned_extra_stt is not None and pinned_extra_stt.sha256:
            components.append(
                {
                    "component_id": extra_id,
                    "artifact_kind": pinned_extra_stt.artifact_kind,
                    "size_bytes": int(extra_bytes),
                    "size_mib": round(int(extra_bytes) / float(1024 * 1024), 2),
                    "status": pinned_extra_stt.status,
                    "sha256": pinned_extra_stt.sha256,
                    "required": True,
                }
            )
        elif pinned_extra_dsp is not None and pinned_extra_dsp.sha256:
            components.append(
                {
                    "component_id": extra_id,
                    "artifact_kind": pinned_extra_dsp.artifact_kind,
                    "size_bytes": int(extra_bytes),
                    "size_mib": round(int(extra_bytes) / float(1024 * 1024), 2),
                    "status": pinned_extra_dsp.status,
                    "sha256": pinned_extra_dsp.sha256,
                    "required": False,
                }
            )
        else:
            components.append(
                {
                    "component_id": extra_id,
                    "artifact_kind": "extra_bundled_artifact",
                    "size_bytes": int(extra_bytes),
                    "size_mib": round(int(extra_bytes) / float(1024 * 1024), 2),
                    "status": "caller_supplied",
                    "sha256": None,
                    "required": False,
                }
            )

    budget_bytes = int(round(budget_mib * 1024 * 1024))
    total_bytes = core_bytes + eff_stt_bytes + extra_total
    headroom_bytes = budget_bytes - total_bytes
    core_mib = round(core_bytes / float(1024 * 1024), 2)
    stt_mib = round(eff_stt_bytes / float(1024 * 1024), 2)
    total_mib = round(total_bytes / float(1024 * 1024), 2)
    headroom_mib = round(headroom_bytes / float(1024 * 1024), 2)
    utilization_pct = round((total_bytes / float(budget_bytes)) * 100.0, 2)

    if total_bytes > budget_bytes:
        violations.append(
            f"default_bundle_exceeds_budget:{total_mib:.2f}MiB>{budget_mib:.2f}MiB"
            f"(overflow={abs(headroom_mib):.2f}MiB)"
        )

    return DefaultBundleBudgetResult(
        within_budget=(len(violations) == 0),
        budget_mib=round(float(budget_mib), 2),
        budget_bytes=budget_bytes,
        core_bundle_bytes=core_bytes,
        core_bundle_mib=core_mib,
        optional_stt_included=include_optional_offline_stt,
        optional_stt_bytes=eff_stt_bytes,
        optional_stt_mib=stt_mib,
        total_bytes=total_bytes,
        total_mib=total_mib,
        headroom_bytes=headroom_bytes,
        headroom_mib=headroom_mib,
        utilization_pct=utilization_pct,
        components=tuple(components),
        violations=tuple(violations),
        honest_notes=tuple(honest_notes),
        ambient_egress_bytes=0,
    )


# ---------------------------------------------------------------------------
# Lean 4 HWI1 & DH2 Hardware Introspection / Preflight Engine
# ---------------------------------------------------------------------------


@dataclass(frozen=True)
class HardwarePreflightInput:
    """Device hardware & telemetry snapshot for deterministic HWI1 + DH2 preflight."""

    ram_mb: int
    disk_mb: int
    os_kind: str = "ios"
    thermal_state: int = 0
    battery_pct: int = 100
    plugged_in: bool = False
    jetsam_mb: Optional[int] = None
    requested_kv_precision: Optional[str] = None
    installed_model_ids: Tuple[str, ...] = ()
    enforce_tier2_800mib_cap: bool = False

    def __post_init__(self) -> None:
        if self.ram_mb < 0:
            raise ValueError(f"ram_mb must be non-negative, got {self.ram_mb}")
        if self.disk_mb < 0:
            raise ValueError(f"disk_mb must be non-negative, got {self.disk_mb}")
        if self.os_kind not in ("ios", "android", "web", "desktop"):
            raise ValueError(f"unsupported os_kind '{self.os_kind}'")
        if not (0 <= self.thermal_state <= 3):
            raise ValueError(f"thermal_state must be in 0..3, got {self.thermal_state}")
        if not (0 <= self.battery_pct <= 100):
            raise ValueError(f"battery_pct must be in 0..100, got {self.battery_pct}")

    @property
    def effective_jetsam_mb(self) -> int:
        if self.jetsam_mb is not None:
            return self.jetsam_mb
        return self.ram_mb


def select_hwi1_model_tier(
    *,
    avail_ram_mb: int,
    thermal_state: int = 0,
    battery_pct: int = 100,
    plugged_in: bool = False,
) -> str:
    """Exact Python mirror of Lean 4 `HWI1::selectRunnableModelTier`."""
    if avail_ram_mb < HWI1_TIER1_MIN_RAM_MB:
        return "blocked_insufficient_ram"
    if (
        avail_ram_mb >= HWI1_TIER3_MEDGEMMA_MIN_RAM_MB
        and thermal_state <= HWI1_TIER3_MAX_THERMAL_STATE
        and (plugged_in or battery_pct >= HWI1_TIER3_MIN_BATTERY_UNPLUGGED)
    ):
        return "tier3_vision_sidecar"
    if (
        avail_ram_mb >= HWI1_TIER2_LFM3_MIN_RAM_MB
        and thermal_state <= HWI1_TIER2_MAX_THERMAL_STATE
        and (plugged_in or battery_pct >= HWI1_TIER2_MIN_BATTERY_UNPLUGGED)
    ):
        return "tier2_coder_lfm3_gsq"
    return "tier1_router_270m"


def is_hwi1_lfm3_under_pressure(
    *,
    avail_ram_mb: int,
    os_kind: str = "ios",
    thermal_state: int = 0,
    battery_pct: int = 100,
    plugged_in: bool = False,
    jetsam_mb: Optional[int] = None,
) -> bool:
    """Exact Python mirror of Lean 4 `HWI1::isLfm3UnderPressure`."""
    eff_jetsam = avail_ram_mb if jetsam_mb is None else jetsam_mb
    return (
        avail_ram_mb < 3200
        or thermal_state >= 2
        or (os_kind == "ios" and eff_jetsam <= 3600)
        or (not plugged_in and battery_pct < 30)
    )


def select_hwi1_kv_precision(
    *,
    tier: str,
    avail_ram_mb: int,
    os_kind: str = "ios",
    thermal_state: int = 0,
    battery_pct: int = 100,
    plugged_in: bool = False,
    jetsam_mb: Optional[int] = None,
    enforce_mobile_dh2_floor: bool = True,
) -> str:
    """Exact Python mirror of Lean 4 `HWI1::selectOptimalKvPrecision` + `DH2` floor.

    When `enforce_mobile_dh2_floor=True` (default for on-device mobile catalog),
    NEVER returns `q8_0`, `f16`, or `f32` for any tier.
    """
    eff_jetsam = avail_ram_mb if jetsam_mb is None else jetsam_mb
    if tier == "blocked_insufficient_ram":
        return "none_blocked"
    if tier == "tier1_vision_default":
        return "n/a_vision_encoder"
    if tier == "tier1_dsp_head":
        return "n/a_dsp_head"
    if tier == "tier1_offline_stt":
        return "n/a_stt_encoder"
    if tier == "tier1_router_270m":
        if avail_ram_mb < 1800 or thermal_state >= 2 or (os_kind == "ios" and eff_jetsam < 2500):
            return "turboquant_k3v2"
        if not enforce_mobile_dh2_floor and os_kind == "desktop" and avail_ram_mb >= 8192:
            return "q8_0"
        return "gsq_q4_0"
    if tier in ("tier2_coder_lfm3_gsq", "tier2_coder_qat_hawq_800mb"):
        if is_hwi1_lfm3_under_pressure(
            avail_ram_mb=avail_ram_mb,
            os_kind=os_kind,
            thermal_state=thermal_state,
            battery_pct=battery_pct,
            plugged_in=plugged_in,
            jetsam_mb=eff_jetsam,
        ):
            return "turboquant_k3v2"
        if avail_ram_mb >= 5600 and thermal_state == 0:
            return "rotated_q4_0"
        return "gsq_q4_0"
    if tier in ("tier3_vision_sidecar", "tier3_flagship_12gb_or_lan"):
        if (
            not enforce_mobile_dh2_floor
            and os_kind == "desktop"
            and avail_ram_mb >= 16384
            and thermal_state == 0
        ):
            return "q8_0"
        if avail_ram_mb < 6144 or thermal_state >= 1 or (os_kind == "ios" and eff_jetsam <= 5500):
            return "turboquant_k3v2"
        return "rotated_q4_0"
    raise ValueError(f"unknown model tier '{tier}'")


def auto_dh2_lfm3_kv_for_device_group(device_group: str) -> str:
    """Return the Lean 4 `DH2::autoLfm3Kv` precision for any canonical device group (`dg1..dg12`)."""
    if device_group not in DH2_DEVICE_GROUP_AUTO_LFM3_KV:
        raise ValueError(f"unknown device_group '{device_group}'")
    kv = DH2_DEVICE_GROUP_AUTO_LFM3_KV[device_group]
    return validate_dh2_kv_precision(kv)


@dataclass(frozen=True)
class ModelPreflightResult:
    """Per-model hardware, disk, thermal, battery, and DH2 KV preflight decision."""

    model_id: str
    tier: str
    eligible: bool
    status: str  # "eligible" | "tight" | "blocked"
    selected_kv_precision: str
    ram_required_mb: int
    ram_available_mb: int
    ram_margin_mb: int
    disk_required_mb: int
    disk_available_mb: int
    disk_margin_mb: int
    already_installed: bool
    reasons: Tuple[str, ...]

    def to_dict(self) -> Dict[str, Any]:
        return {
            "model_id": self.model_id,
            "tier": self.tier,
            "eligible": self.eligible,
            "status": self.status,
            "selected_kv_precision": self.selected_kv_precision,
            "ram_required_mb": self.ram_required_mb,
            "ram_available_mb": self.ram_available_mb,
            "ram_margin_mb": self.ram_margin_mb,
            "disk_required_mb": self.disk_required_mb,
            "disk_available_mb": self.disk_available_mb,
            "disk_margin_mb": self.disk_margin_mb,
            "already_installed": self.already_installed,
            "reasons": list(self.reasons),
        }


def evaluate_model_preflight(
    model: CatalogModel,
    hw: HardwarePreflightInput,
) -> ModelPreflightResult:
    """Evaluate a single CatalogModel against Lean HWI1 RAM/thermal/power + disk + DH2 KV rules."""
    reasons: List[str] = []

    # 1. Strict Lean DH2 4-bit KV floor check (fail-closed, even when evaluating vision encoders!)
    if hw.requested_kv_precision is not None:
        validated_req = validate_dh2_kv_precision(hw.requested_kv_precision)
        kv = model.default_kv_precision if model.artifact_kind not in LLM_ARTIFACT_KINDS else validated_req
    elif model.artifact_kind not in LLM_ARTIFACT_KINDS:
        kv = validate_artifact_kv_precision(model.default_kv_precision, model.artifact_kind)
    else:
        kv = select_hwi1_kv_precision(
            tier=model.tier,
            avail_ram_mb=hw.ram_mb,
            os_kind=hw.os_kind,
            thermal_state=hw.thermal_state,
            battery_pct=hw.battery_pct,
            plugged_in=hw.plugged_in,
            jetsam_mb=hw.effective_jetsam_mb,
            enforce_mobile_dh2_floor=True,
        )
        validate_dh2_kv_precision(kv)

    # 1b. Honest safety quarantine, pending-weights, Tier-2 800 MiB & DH2 upstream KV gates (AGENTS.md Rule 3)
    q_check = check_mobile_runtime_quarantine(model.model_id)
    if model.safety_audit_status in QUARANTINED_SAFETY_AUDIT_STATUSES:
        reasons.append(f"safety_quarantined:{model.safety_audit_status}")
    elif q_check["quarantined"]:
        reasons.append(f"mobile_runtime_quarantined:{q_check['matched_quarantine_id']}")
    if model.status in ("qat_hawq_recipe_verified_pending_weights", "training_ready_pending_gpu"):
        reasons.append(f"pending_weights:{model.status}")
    if not bool(model.materialized_weights_available):
        reasons.append("unmaterialized_weights_unavailable")
    if model.requires_custom_code:
        reasons.append("requires_custom_code_trust_remote_code_blocked_by_default")
    if hw.os_kind in ("ios", "android", "web") or hw.enforce_tier2_800mib_cap:
        if (
            model.untied_bf16_embeddings_mib is not None
            and model.untied_bf16_embeddings_mib > TIER2_MOBILE_ACTIVE_RAM_CAP_MIB
        ):
            reasons.append(
                f"tier2_800mib_cap_exceeded_untied_bf16_embeddings:"
                f"{model.untied_bf16_embeddings_mib:.2f}MiB>{TIER2_MOBILE_ACTIVE_RAM_CAP_MIB:.2f}MiB"
            )
        if (
            model.active_ram_target_mib is not None
            and model.active_ram_target_mib > TIER2_MOBILE_ACTIVE_RAM_CAP_MIB
            and (
                hw.enforce_tier2_800mib_cap
                or model.untied_bf16_embeddings_mib is not None
                or model.tier == "tier2_coder_qat_hawq_800mb"
            )
        ):
            reasons.append(
                f"tier2_800mib_active_ram_cap_exceeded:"
                f"{model.active_ram_target_mib:.2f}MiB>{TIER2_MOBILE_ACTIVE_RAM_CAP_MIB:.2f}MiB"
            )
        if (
            model.upstream_kv_scheme is not None
            and normalize_kv_precision(model.upstream_kv_scheme) in DH2_FORBIDDEN_MOBILE_KV_PRECISIONS
        ):
            reasons.append(
                f"dh2_4bit_kv_violation_upstream_kv:{model.upstream_kv_scheme}"
            )

    # 2. Lean HWI1 RAM check
    if hw.ram_mb < HWI1_TIER1_MIN_RAM_MB:
        reasons.append(
            f"hwi1_blocked_insufficient_ram:{hw.ram_mb}MB<{HWI1_TIER1_MIN_RAM_MB}MB"
        )
    elif hw.ram_mb < model.min_ram_mb:
        reasons.append(
            f"hwi1_insufficient_ram_for_{model.tier}:{hw.ram_mb}MB<{model.min_ram_mb}MB"
        )

    # 3. Lean HWI1 thermal & power checks
    if hw.thermal_state > model.max_thermal_state:
        reasons.append(
            f"hwi1_thermal_downshift:thermal={hw.thermal_state}>max={model.max_thermal_state}"
        )
    if (not hw.plugged_in) and (hw.battery_pct < model.min_battery_pct_unplugged):
        reasons.append(
            f"hwi1_low_battery_unplugged:battery={hw.battery_pct}%<min={model.min_battery_pct_unplugged}%"
        )

    # 4. Disk space preflight (skipped only if already installed on disk)
    already_installed = model.model_id in hw.installed_model_ids
    disk_req = 0 if already_installed else model.disk_required_mb
    disk_margin = hw.disk_mb - disk_req
    if (not already_installed) and (hw.disk_mb < disk_req):
        reasons.append(
            f"insufficient_disk_mb:{hw.disk_mb}MB<required_{disk_req}MB"
            f"(model={math.ceil(model.size_bytes / (1024 * 1024))}MB+reserve={STORAGE_SAFETY_RESERVE_MB}MB)"
        )

    ram_margin = hw.ram_mb - model.min_ram_mb
    eligible = len(reasons) == 0
    if not eligible:
        status = "blocked"
        selected_kv = "none_blocked" if hw.ram_mb < HWI1_TIER1_MIN_RAM_MB else kv
    elif ram_margin < 384 or (not already_installed and disk_margin < 512):
        status = "tight"
        selected_kv = kv
        if ram_margin < 384:
            reasons.append(f"tight_ram_headroom:{ram_margin}MB")
        if (not already_installed) and disk_margin < 512:
            reasons.append(f"tight_disk_headroom:{disk_margin}MB")
    else:
        status = "eligible"
        selected_kv = kv
        reasons.append("hwi1_and_dh2_preflight_passed")

    return ModelPreflightResult(
        model_id=model.model_id,
        tier=model.tier,
        eligible=eligible,
        status=status,
        selected_kv_precision=selected_kv,
        ram_required_mb=model.min_ram_mb,
        ram_available_mb=hw.ram_mb,
        ram_margin_mb=ram_margin,
        disk_required_mb=disk_req,
        disk_available_mb=hw.disk_mb,
        disk_margin_mb=disk_margin,
        already_installed=already_installed,
        reasons=tuple(reasons),
    )


def evaluate_mobile_tier2_800mib_preflight(
    model_or_id: Union[str, CatalogModel],
    *,
    ram_mb: int = 4096,
    disk_mb: int = 16384,
    os_kind: str = "ios",
    requested_kv_precision: Optional[str] = None,
    catalog: Optional[Sequence[CatalogModel]] = None,
) -> Dict[str, Any]:
    """Evaluate a model strictly against the mobile 800 MiB Tier-2 & Lean `DH2` 4-bit KV preflight gate."""
    model = (
        model_or_id
        if isinstance(model_or_id, CatalogModel)
        else get_model_by_id(str(model_or_id), catalog=catalog)
    )
    if model is None:
        raise CatalogError(f"unknown model_id '{model_or_id}'")

    dh2_kv_ok = True
    dh2_kv_error: Optional[str] = None
    if requested_kv_precision is not None:
        try:
            validate_dh2_kv_precision(requested_kv_precision)
        except KvPolicyViolationError as exc:
            dh2_kv_ok = False
            dh2_kv_error = str(exc)
    if (
        model.upstream_kv_scheme is not None
        and normalize_kv_precision(model.upstream_kv_scheme) in DH2_FORBIDDEN_MOBILE_KV_PRECISIONS
    ):
        dh2_kv_ok = False
        if dh2_kv_error is None:
            dh2_kv_error = f"upstream KV scheme '{model.upstream_kv_scheme}' violates Lean DH2 4-bit KV floor"

    hw = HardwarePreflightInput(
        ram_mb=ram_mb,
        disk_mb=disk_mb,
        os_kind=os_kind,
        requested_kv_precision=requested_kv_precision if dh2_kv_ok else None,
        enforce_tier2_800mib_cap=True,
    )
    preflight = evaluate_model_preflight(model, hw)
    reasons = list(preflight.reasons)
    if dh2_kv_error is not None and not any("dh2_4bit_kv_violation" in r for r in reasons):
        reasons.append(f"dh2_4bit_kv_violation_requested:{requested_kv_precision}")

    active_ram = model.active_ram_target_mib
    tier2_ram_ok = active_ram is not None and active_ram <= TIER2_MOBILE_ACTIVE_RAM_CAP_MIB
    if active_ram is None and (model.size_bytes / float(1024 * 1024)) > TIER2_MOBILE_ACTIVE_RAM_CAP_MIB:
        tier2_ram_ok = False
        reasons.append(f"tier2_800mib_size_cap_exceeded:{model.size_mib:.2f}MiB>{TIER2_MOBILE_ACTIVE_RAM_CAP_MIB:.2f}MiB")

    untied_emb_ok = (
        model.untied_bf16_embeddings_mib is None
        or model.untied_bf16_embeddings_mib <= TIER2_MAX_TIED_EMBEDDINGS_MIB
    )
    quarantine_info = check_mobile_runtime_quarantine(model.model_id)
    eligible = (
        preflight.eligible
        and dh2_kv_ok
        and tier2_ram_ok
        and untied_emb_ok
        and bool(model.materialized_weights_available)
        and not quarantine_info["quarantined"]
    )
    return {
        "model_id": model.model_id,
        "eligible": eligible,
        "status": "eligible" if eligible else "blocked",
        "tier2_800mib_ram_ok": tier2_ram_ok,
        "active_ram_target_mib": active_ram,
        "tier2_active_ram_cap_mib": TIER2_MOBILE_ACTIVE_RAM_CAP_MIB,
        "untied_bf16_embeddings_ok": untied_emb_ok,
        "untied_bf16_embeddings_mib": model.untied_bf16_embeddings_mib,
        "dh2_4bit_kv_ok": dh2_kv_ok,
        "upstream_kv_scheme": model.upstream_kv_scheme,
        "dh2_kv_error": dh2_kv_error,
        "materialized_weights_available": bool(model.materialized_weights_available),
        "requires_custom_code": model.requires_custom_code,
        "quarantined": quarantine_info["quarantined"],
        "production_runnable": is_model_runnable_for_production(model),
        "reasons": reasons,
        "ambient_egress_bytes": 0,
    }


def recommend_models(
    hw: HardwarePreflightInput,
    catalog: Optional[Sequence[CatalogModel]] = None,
    *,
    include_vision_encoders: bool = False,
) -> Dict[str, Any]:
    """Recommend the optimal verified sovereign model cohort for a device profile.

    Strictly preserves `ambient_egress_bytes == 0` (100% offline local computation)
    and fails closed on any Lean DH2 KV policy violation.
    """
    # Validate requested KV precision up front so DH2 violations fail closed immediately.
    validated_req_kv: Optional[str] = None
    if hw.requested_kv_precision is not None:
        validated_req_kv = validate_dh2_kv_precision(hw.requested_kv_precision)

    models = (
        catalog
        if catalog is not None
        else load_verified_catalog(include_vision_encoders=include_vision_encoders)
    )
    max_tier = select_hwi1_model_tier(
        avail_ram_mb=hw.ram_mb,
        thermal_state=hw.thermal_state,
        battery_pct=hw.battery_pct,
        plugged_in=hw.plugged_in,
    )
    lfm3_kv = validated_req_kv or select_hwi1_kv_precision(
        tier="tier2_coder_lfm3_gsq",
        avail_ram_mb=hw.ram_mb,
        os_kind=hw.os_kind,
        thermal_state=hw.thermal_state,
        battery_pct=hw.battery_pct,
        plugged_in=hw.plugged_in,
        jetsam_mb=hw.effective_jetsam_mb,
        enforce_mobile_dh2_floor=True,
    )

    evaluations = [evaluate_model_preflight(m, hw) for m in models]
    by_id = {m.model_id: m for m in models}
    eligible_ids = [ev.model_id for ev in evaluations if ev.eligible]
    quarantined_ids = [
        m.model_id
        for m in models
        if m.safety_audit_status in QUARANTINED_SAFETY_AUDIT_STATUSES
    ]
    pending_weights_ids = [
        m.model_id
        for m in models
        if m.status in ("qat_hawq_recipe_verified_pending_weights", "training_ready_pending_gpu")
    ]

    # Pick recommended cohort: strictly production-cleared models only (NEVER recommend quarantined
    # unaligned base checkpoints, pending-weights slots, or unverified custom_code models!).
    prod_eligible = {
        mid for mid in eligible_ids if mid in by_id and by_id[mid].load_permitted_for_production
    }
    recommended: List[str] = []
    if "functiongemma-270m-v5.0-master" in prod_eligible:
        recommended.append("functiongemma-270m-v5.0-master")
    elif "functiongemma-270m-v4.9-sovereign" in prod_eligible:
        recommended.append("functiongemma-270m-v4.9-sovereign")
    if MIRAGE_UI_MODEL_ID in prod_eligible:
        recommended.append(MIRAGE_UI_MODEL_ID)
    if "sovereign-moe-3b-a0.8b-qat-hawq-800mb" in prod_eligible:
        recommended.append("sovereign-moe-3b-a0.8b-qat-hawq-800mb")
    elif "lfm3-1.7b-gsq-iq4_xs_rco" in prod_eligible:
        recommended.append("lfm3-1.7b-gsq-iq4_xs_rco")
    if "medgemma-2-e4b-local" in prod_eligible:
        recommended.append("medgemma-2-e4b-local")

    # Separately evaluate default-bundle vision eligibility without disturbing legacy LLM cohort lists.
    vision_evals = [evaluate_model_preflight(vm, hw) for vm in load_verified_vision_models()]
    eligible_default_vision_ids = [ev.model_id for ev in vision_evals if ev.eligible]

    return {
        "schema_version": SCHEMA_VERSION,
        "ambient_egress_bytes": 0,
        "hardware_input": {
            "ram_mb": hw.ram_mb,
            "disk_mb": hw.disk_mb,
            "os_kind": hw.os_kind,
            "thermal_state": hw.thermal_state,
            "battery_pct": hw.battery_pct,
            "plugged_in": hw.plugged_in,
            "jetsam_mb": hw.effective_jetsam_mb,
            "requested_kv_precision": validated_req_kv,
        },
        "hwi1_max_runnable_tier": max_tier,
        "dh2_lfm3_kv_precision": lfm3_kv,
        "dh2_forbids_q8_f16_f32": True,
        "recommended_model_ids": recommended,
        "eligible_model_ids": eligible_ids,
        "quarantined_model_ids": quarantined_ids,
        "pending_weights_model_ids": pending_weights_ids,
        "eligible_default_vision_model_ids": eligible_default_vision_ids,
        "evaluations": [ev.to_dict() for ev in evaluations],
    }


# ---------------------------------------------------------------------------
# Explicit User Wi-Fi Opt-In Consent Gate (`ambient_egress_bytes == 0` idle)
# ---------------------------------------------------------------------------


@dataclass(frozen=True)
class DownloadConsentState:
    """Explicit user opt-in & Wi-Fi consent posture for on-demand model downloads.

    Defaults to strict Sovereign Device Only Air-Gap Hard Lock (`ambient_egress_bytes == 0`).
    """

    air_gap_hard_lock: bool = True
    user_explicit_opt_in: bool = False
    wifi_only_consent: bool = True
    allow_cellular_override: bool = False
    network_transport: str = "offline"  # offline | wifi | ethernet | cellular
    consent_acknowledged_at_utc: Optional[str] = None

    def to_dict(self) -> Dict[str, Any]:
        return {
            "air_gap_hard_lock": self.air_gap_hard_lock,
            "user_explicit_opt_in": self.user_explicit_opt_in,
            "wifi_only_consent": self.wifi_only_consent,
            "allow_cellular_override": self.allow_cellular_override,
            "network_transport": self.network_transport,
            "consent_acknowledged_at_utc": self.consent_acknowledged_at_utc,
        }


@dataclass(frozen=True)
class ConsentDecision:
    """Structured fail-closed decision for an on-demand model download request."""

    allowed: bool
    decision_code: str
    reason: str
    ambient_egress_bytes: int = 0

    def to_dict(self) -> Dict[str, Any]:
        return {
            "allowed": self.allowed,
            "decision_code": self.decision_code,
            "reason": self.reason,
            "ambient_egress_bytes": self.ambient_egress_bytes,
        }


def evaluate_download_consent(
    model: CatalogModel,
    consent: DownloadConsentState,
) -> ConsentDecision:
    """Fail-closed Wi-Fi & Air-Gap consent gate ensuring `ambient_egress_bytes == 0` when idle."""
    if consent.air_gap_hard_lock:
        return ConsentDecision(
            allowed=False,
            decision_code="blocked:air_gap_hard_lock_active",
            reason=(
                "Air-Gap Hard Lock (PrivacyMode::SovereignDeviceOnly) is active; "
                "all outbound downloads are blocked (0 B egress). Sideload locally or "
                "explicitly unlock Air-Gap with Wi-Fi consent."
            ),
            ambient_egress_bytes=0,
        )

    if not consent.user_explicit_opt_in:
        return ConsentDecision(
            allowed=False,
            decision_code="blocked:missing_explicit_user_opt_in",
            reason=(
                "Background or automatic model downloads are forbidden; explicit user "
                "opt-in tap is required before opening any HTTPS connection (0 B ambient egress)."
            ),
            ambient_egress_bytes=0,
        )

    transport = consent.network_transport.strip().lower()
    if transport == "offline":
        return ConsentDecision(
            allowed=False,
            decision_code="blocked:device_offline",
            reason="Device is offline; download cannot proceed (0 B egress).",
            ambient_egress_bytes=0,
        )

    if transport == "cellular":
        if consent.wifi_only_consent or not consent.allow_cellular_override:
            return ConsentDecision(
                allowed=False,
                decision_code="blocked:wifi_required_cellular_denied",
                reason=(
                    "Wi-Fi opt-in consent is required for multi-hundred-MB GGUF weights; "
                    "cellular transfer is denied by default."
                ),
                ambient_egress_bytes=0,
            )
    elif transport not in ("wifi", "ethernet"):
        return ConsentDecision(
            allowed=False,
            decision_code=f"blocked:unsupported_transport:{transport or 'empty'}",
            reason=f"Unsupported network transport '{transport}'; only Wi-Fi/Ethernet or explicit cellular override allowed.",
            ambient_egress_bytes=0,
        )

    if model.safety_audit_status in QUARANTINED_SAFETY_AUDIT_STATUSES:
        return ConsentDecision(
            allowed=False,
            decision_code="blocked:safety_quarantined_model",
            reason=(
                f"Model '{model.model_id}' is safety-quarantined "
                f"({model.safety_audit_status}); production downloads are blocked fail-closed (0 B egress)."
            ),
            ambient_egress_bytes=0,
        )

    if model.status in ("qat_hawq_recipe_verified_pending_weights", "training_ready_pending_gpu") or model.sha256 is None:
        return ConsentDecision(
            allowed=False,
            decision_code="blocked:pending_weights_no_pinned_artifact",
            reason=(
                f"Model '{model.model_id}' has status='{model.status}' and no pinned weights yet (0 B egress)."
            ),
            ambient_egress_bytes=0,
        )

    allowed_exts = ALLOWED_URL_EXTENSIONS_BY_ARTIFACT_KIND.get(model.artifact_kind, (".gguf",))
    url_ok, url_reason = validate_pinned_https_url(model.download_url, allowed_extensions=allowed_exts)
    if not url_ok:
        return ConsentDecision(
            allowed=False,
            decision_code=f"blocked:invalid_url:{url_reason}",
            reason=f"Pinned HTTPS download URL failed validation ({url_reason}).",
            ambient_egress_bytes=0,
        )

    code = (
        "allowed:explicit_user_cellular_override"
        if transport == "cellular"
        else "allowed:explicit_user_wifi_opt_in"
    )
    return ConsentDecision(
        allowed=True,
        decision_code=code,
        reason=(
            f"Explicit user opt-in granted over {transport} for pinned SHA-256 artifact "
            f"{model.model_id} ({model.size_bytes} B); ambient idle egress remains 0 B."
        ),
        ambient_egress_bytes=0,
    )


# ---------------------------------------------------------------------------
# Streaming SHA-256 Verification & Tamper Quarantine
# ---------------------------------------------------------------------------


@dataclass(frozen=True)
class FileVerificationResult:
    """Result of streaming SHA-256 + symlink + size verification with optional quarantine."""

    ok: bool
    status: str
    load_permitted: bool
    file_path: str
    expected_sha256: str
    actual_sha256: Optional[str]
    expected_size_bytes: Optional[int]
    actual_size_bytes: Optional[int]
    quarantined_path: Optional[str] = None
    quarantine_receipt_path: Optional[str] = None
    reason: str = ""
    ambient_egress_bytes: int = 0

    def to_dict(self) -> Dict[str, Any]:
        return {
            "ok": self.ok,
            "status": self.status,
            "load_permitted": self.load_permitted,
            "file_path": self.file_path,
            "expected_sha256": self.expected_sha256,
            "actual_sha256": self.actual_sha256,
            "expected_size_bytes": self.expected_size_bytes,
            "actual_size_bytes": self.actual_size_bytes,
            "quarantined_path": self.quarantined_path,
            "quarantine_receipt_path": self.quarantine_receipt_path,
            "reason": self.reason,
            "ambient_egress_bytes": self.ambient_egress_bytes,
        }


def compute_streaming_sha256(
    path: pathlib.Path,
    *,
    chunk_size: int = SHA256_STREAM_CHUNK_BYTES,
) -> Tuple[str, int]:
    """Compute lowercase SHA-256 hex digest and byte length in constant RAM."""
    hasher = hashlib.sha256()
    total = 0
    with path.open("rb") as fh:
        while True:
            chunk = fh.read(chunk_size)
            if not chunk:
                break
            hasher.update(chunk)
            total += len(chunk)
    return hasher.hexdigest(), total


def quarantine_tampered_file(
    file_path: pathlib.Path,
    *,
    quarantine_dir: Optional[pathlib.Path],
    expected_sha256: str,
    actual_sha256: Optional[str],
    expected_size_bytes: Optional[int],
    actual_size_bytes: Optional[int],
    reason: str,
) -> Tuple[pathlib.Path, pathlib.Path]:
    """Move a tampered/mismatched file out of active storage into `.quarantine/` with an audit receipt."""
    q_dir = quarantine_dir if quarantine_dir is not None else (file_path.parent / ".quarantine")
    q_dir.mkdir(parents=True, exist_ok=True)
    digest_tag = (actual_sha256 or "unknown")[:12]
    base_target = q_dir / f"{file_path.name}.tampered.{digest_tag}.quarantine"
    target = base_target
    counter = 1
    while target.exists():
        target = q_dir / f"{file_path.name}.tampered.{digest_tag}.{counter}.quarantine"
        counter += 1

    shutil.move(str(file_path), str(target))
    receipt_path = target.with_name(target.name + ".receipt.json")
    receipt = {
        "schema_version": SCHEMA_VERSION,
        "quarantined_at_utc": utc_now_iso(),
        "original_path": str(file_path),
        "quarantined_path": str(target),
        "expected_sha256": expected_sha256,
        "actual_sha256": actual_sha256,
        "expected_size_bytes": expected_size_bytes,
        "actual_size_bytes": actual_size_bytes,
        "reason": reason,
        "load_permitted": False,
        "ambient_egress_bytes": 0,
    }
    receipt_path.write_text(json.dumps(receipt, indent=2) + "\n", encoding="utf-8")
    return target, receipt_path


def verify_file_sha256(
    file_path: pathlib.Path,
    expected_sha256: str,
    *,
    expected_size_bytes: Optional[int] = None,
    quarantine_on_mismatch: bool = True,
    quarantine_dir: Optional[pathlib.Path] = None,
) -> FileVerificationResult:
    """Verify a local GGUF artifact against its pinned SHA-256 (and optional exact byte size).

    Fail-closed guarantees:
      - Rejects invalid expected SHA-256 formats, missing paths, directories, and symlinks.
      - Uses streaming 1 MiB SHA-256 and constant-time `hmac.compare_digest`.
      - When `quarantine_on_mismatch=True` (default), moves any mismatched/tampered
        regular file into `.quarantine/` so the inference engine can never load it.
    """
    exp_norm = expected_sha256.strip().lower()
    if not is_valid_sha256_hex(exp_norm):
        return FileVerificationResult(
            ok=False,
            status="invalid_expected_sha256",
            load_permitted=False,
            file_path=str(file_path),
            expected_sha256=exp_norm,
            actual_sha256=None,
            expected_size_bytes=expected_size_bytes,
            actual_size_bytes=None,
            reason=f"expected_sha256 must be 64 lowercase hex characters, got {expected_sha256!r}",
        )

    if file_path.is_symlink():
        return FileVerificationResult(
            ok=False,
            status="rejected_symlink",
            load_permitted=False,
            file_path=str(file_path),
            expected_sha256=exp_norm,
            actual_sha256=None,
            expected_size_bytes=expected_size_bytes,
            actual_size_bytes=None,
            reason="symlinks are strictly rejected fail-closed before GGUF verification/mmap",
        )

    if not file_path.exists():
        return FileVerificationResult(
            ok=False,
            status="missing_file",
            load_permitted=False,
            file_path=str(file_path),
            expected_sha256=exp_norm,
            actual_sha256=None,
            expected_size_bytes=expected_size_bytes,
            actual_size_bytes=None,
            reason=f"file not found: {file_path}",
        )

    if not file_path.is_file():
        return FileVerificationResult(
            ok=False,
            status="not_regular_file",
            load_permitted=False,
            file_path=str(file_path),
            expected_sha256=exp_norm,
            actual_sha256=None,
            expected_size_bytes=expected_size_bytes,
            actual_size_bytes=None,
            reason=f"path is not a regular file: {file_path}",
        )

    actual_sha256, actual_size = compute_streaming_sha256(file_path)
    sha_matches = hmac.compare_digest(actual_sha256, exp_norm)
    size_matches = expected_size_bytes is None or actual_size == expected_size_bytes

    if sha_matches and size_matches:
        return FileVerificationResult(
            ok=True,
            status="verified",
            load_permitted=True,
            file_path=str(file_path),
            expected_sha256=exp_norm,
            actual_sha256=actual_sha256,
            expected_size_bytes=expected_size_bytes,
            actual_size_bytes=actual_size,
            reason="streaming SHA-256 and byte-size checks passed",
        )

    mismatch_reasons: List[str] = []
    if not sha_matches:
        mismatch_reasons.append(f"sha256_mismatch(expected={exp_norm},actual={actual_sha256})")
    if not size_matches:
        mismatch_reasons.append(
            f"size_mismatch(expected={expected_size_bytes},actual={actual_size})"
        )
    reason = "; ".join(mismatch_reasons)

    q_path_str: Optional[str] = None
    q_receipt_str: Optional[str] = None
    status = "sha256_mismatch" if not sha_matches else "size_mismatch"
    if quarantine_on_mismatch:
        try:
            q_path, q_receipt = quarantine_tampered_file(
                file_path,
                quarantine_dir=quarantine_dir,
                expected_sha256=exp_norm,
                actual_sha256=actual_sha256,
                expected_size_bytes=expected_size_bytes,
                actual_size_bytes=actual_size,
                reason=reason,
            )
            q_path_str = str(q_path)
            q_receipt_str = str(q_receipt)
            status = "quarantined_tamper_mismatch"
        except OSError as exc:
            reason = f"{reason}; quarantine_move_failed={exc}"

    return FileVerificationResult(
        ok=False,
        status=status,
        load_permitted=False,
        file_path=str(file_path),
        expected_sha256=exp_norm,
        actual_sha256=actual_sha256,
        expected_size_bytes=expected_size_bytes,
        actual_size_bytes=actual_size,
        quarantined_path=q_path_str,
        quarantine_receipt_path=q_receipt_str,
        reason=reason,
    )


# ---------------------------------------------------------------------------
# Resumable On-Demand Installer (Partial Resume + Tamper Quarantine)
# ---------------------------------------------------------------------------


def default_https_range_fetcher(
    url: str,
    start_byte: int,
    expected_total_bytes: int,
) -> Tuple[int, bytes, Optional[int]]:
    """Stdlib-only ephemeral HTTPS byte-range fetcher (zero cookies, strict TLS)."""
    ok, reason = validate_pinned_https_url(url)
    if not ok:
        raise ValueError(f"refusing non-pinned download URL: {reason}")
    headers = {
        "User-Agent": "SelfwareSubstrate-VerifiedCatalog/1.0",
        "Cache-Control": "no-store",
    }
    if start_byte > 0:
        headers["Range"] = f"bytes={start_byte}-"
    req = urllib.request.Request(url, headers=headers, method="GET")
    with urllib.request.urlopen(req, timeout=60) as resp:
        status = int(getattr(resp, "status", 200))
        content_len_hdr = resp.headers.get("Content-Length")
        total: Optional[int] = None
        content_range = resp.headers.get("Content-Range")
        if content_range and "/" in content_range:
            tail = content_range.rsplit("/", 1)[-1].strip()
            if tail.isdigit():
                total = int(tail)
        elif content_len_hdr and content_len_hdr.isdigit():
            total = int(content_len_hdr) + (start_byte if status == 206 else 0)
        payload = resp.read()
        return status, payload, total


@dataclass(frozen=True)
class DownloadInstallResult:
    """Structured outcome of a resumable verified model install attempt."""

    ok: bool
    status: str
    model_id: str
    load_permitted: bool
    resumable: bool
    resumed_from_byte: int
    bytes_written: int
    bytes_transferred_this_call: int
    expected_size_bytes: int
    installed_path: Optional[str] = None
    staging_path: Optional[str] = None
    quarantined_path: Optional[str] = None
    quarantine_receipt_path: Optional[str] = None
    sha256_verified: bool = False
    actual_sha256: Optional[str] = None
    ambient_egress_bytes: int = 0
    reason: str = ""

    def to_dict(self) -> Dict[str, Any]:
        return {
            "ok": self.ok,
            "status": self.status,
            "model_id": self.model_id,
            "load_permitted": self.load_permitted,
            "resumable": self.resumable,
            "resumed_from_byte": self.resumed_from_byte,
            "bytes_written": self.bytes_written,
            "bytes_transferred_this_call": self.bytes_transferred_this_call,
            "expected_size_bytes": self.expected_size_bytes,
            "installed_path": self.installed_path,
            "staging_path": self.staging_path,
            "quarantined_path": self.quarantined_path,
            "quarantine_receipt_path": self.quarantine_receipt_path,
            "sha256_verified": self.sha256_verified,
            "actual_sha256": self.actual_sha256,
            "ambient_egress_bytes": self.ambient_egress_bytes,
            "reason": self.reason,
        }


class ResumableModelInstaller:
    """Manages consented on-demand GGUF downloads with partial resume and SHA-256 quarantine.

    Invariant: `self.ambient_egress_bytes` is ALWAYS `0`. Outbound bytes are strictly
    zero while idle or blocked, and only explicit user-consented fetches increment
    `self.user_initiated_download_bytes`.
    """

    def __init__(
        self,
        models_dir: pathlib.Path,
        *,
        fetcher: Optional[RangeFetcher] = None,
    ) -> None:
        self.models_dir = models_dir
        self.staging_dir = models_dir / ".staging"
        self.quarantine_dir = models_dir / ".quarantine"
        self._fetcher: RangeFetcher = fetcher if fetcher is not None else default_https_range_fetcher
        self.ambient_egress_bytes: int = 0
        self.user_initiated_download_bytes: int = 0

    def _part_path(self, model: CatalogModel) -> pathlib.Path:
        return self.staging_dir / f"{model.filename}.part"

    def _meta_path(self, model: CatalogModel) -> pathlib.Path:
        return self.staging_dir / f"{model.filename}.part.json"

    def _final_path(self, model: CatalogModel) -> pathlib.Path:
        return self.models_dir / model.filename

    def get_resume_state(self, model: CatalogModel) -> Optional[Dict[str, Any]]:
        """Inspect persisted partial-download metadata without touching the network."""
        meta_path = self._meta_path(model)
        part_path = self._part_path(model)
        if not part_path.is_file():
            return None
        size = part_path.stat().st_size
        meta: Dict[str, Any] = {}
        if meta_path.is_file():
            try:
                meta = json.loads(meta_path.read_text(encoding="utf-8"))
            except (OSError, json.JSONDecodeError):
                meta = {}
        meta["bytes_written"] = size
        meta["part_path"] = str(part_path)
        return meta

    def install_or_resume(
        self,
        model: CatalogModel,
        *,
        consent: DownloadConsentState,
        hw: HardwarePreflightInput,
    ) -> DownloadInstallResult:
        """Install or resume a pinned model after passing consent + HWI1/DH2 preflight."""
        final_path = self._final_path(model)

        # 0. If already present on disk, verify SHA-256 locally with 0 B egress!
        if (final_path.exists() or final_path.is_symlink()) and model.sha256 is not None:
            ver = verify_file_sha256(
                final_path,
                model.sha256,
                expected_size_bytes=model.size_bytes,
                quarantine_on_mismatch=True,
                quarantine_dir=self.quarantine_dir,
            )
            if ver.ok:
                return DownloadInstallResult(
                    ok=True,
                    status="already_installed_verified",
                    model_id=model.model_id,
                    load_permitted=True,
                    resumable=False,
                    resumed_from_byte=model.size_bytes,
                    bytes_written=model.size_bytes,
                    bytes_transferred_this_call=0,
                    expected_size_bytes=model.size_bytes,
                    installed_path=str(final_path),
                    sha256_verified=True,
                    actual_sha256=ver.actual_sha256,
                    ambient_egress_bytes=0,
                    reason="existing model artifact verified locally with 0 B network egress",
                )
            return DownloadInstallResult(
                ok=False,
                status="quarantined_existing_tamper",
                model_id=model.model_id,
                load_permitted=False,
                resumable=False,
                resumed_from_byte=0,
                bytes_written=0,
                bytes_transferred_this_call=0,
                expected_size_bytes=model.size_bytes,
                quarantined_path=ver.quarantined_path,
                quarantine_receipt_path=ver.quarantine_receipt_path,
                sha256_verified=False,
                actual_sha256=ver.actual_sha256,
                ambient_egress_bytes=0,
                reason=f"existing model file failed integrity check and was quarantined: {ver.reason}",
            )

        # 1. Explicit user Wi-Fi & Air-Gap consent gate (0 B egress on block)
        consent_decision = evaluate_download_consent(model, consent)
        if not consent_decision.allowed:
            return DownloadInstallResult(
                ok=False,
                status="blocked_by_consent",
                model_id=model.model_id,
                load_permitted=False,
                resumable=self._part_path(model).is_file(),
                resumed_from_byte=self._part_path(model).stat().st_size
                if self._part_path(model).is_file()
                else 0,
                bytes_written=self._part_path(model).stat().st_size
                if self._part_path(model).is_file()
                else 0,
                bytes_transferred_this_call=0,
                expected_size_bytes=model.size_bytes,
                ambient_egress_bytes=0,
                reason=f"{consent_decision.decision_code}: {consent_decision.reason}",
            )

        # 2. Lean HWI1 RAM/disk/thermal/power + strict DH2 KV preflight (0 B egress on block)
        preflight = evaluate_model_preflight(model, hw)
        if not preflight.eligible:
            return DownloadInstallResult(
                ok=False,
                status="blocked_by_preflight",
                model_id=model.model_id,
                load_permitted=False,
                resumable=False,
                resumed_from_byte=0,
                bytes_written=0,
                bytes_transferred_this_call=0,
                expected_size_bytes=model.size_bytes,
                ambient_egress_bytes=0,
                reason="preflight blocked download: " + ", ".join(preflight.reasons),
            )

        self.models_dir.mkdir(parents=True, exist_ok=True)
        self.staging_dir.mkdir(parents=True, exist_ok=True)
        part_path = self._part_path(model)
        meta_path = self._meta_path(model)

        if part_path.is_symlink():
            return DownloadInstallResult(
                ok=False,
                status="rejected_staging_symlink",
                model_id=model.model_id,
                load_permitted=False,
                resumable=False,
                resumed_from_byte=0,
                bytes_written=0,
                bytes_transferred_this_call=0,
                expected_size_bytes=model.size_bytes,
                ambient_egress_bytes=0,
                reason="staging .part path is a symlink; refusing write fail-closed",
            )

        existing_offset = part_path.stat().st_size if part_path.is_file() else 0
        if existing_offset > model.size_bytes:
            # Oversized / corrupted partial staging file -> quarantine immediately!
            q_path, q_receipt = quarantine_tampered_file(
                part_path,
                quarantine_dir=self.quarantine_dir,
                expected_sha256=model.sha256,
                actual_sha256=None,
                expected_size_bytes=model.size_bytes,
                actual_size_bytes=existing_offset,
                reason=f"oversized_partial_staging:{existing_offset}>{model.size_bytes}",
            )
            if meta_path.is_file():
                meta_path.unlink()
            return DownloadInstallResult(
                ok=False,
                status="quarantined_oversized_partial",
                model_id=model.model_id,
                load_permitted=False,
                resumable=False,
                resumed_from_byte=existing_offset,
                bytes_written=0,
                bytes_transferred_this_call=0,
                expected_size_bytes=model.size_bytes,
                quarantined_path=str(q_path),
                quarantine_receipt_path=str(q_receipt),
                ambient_egress_bytes=0,
                reason=f"partial staging file exceeded expected size ({existing_offset} > {model.size_bytes}) and was quarantined",
            )

        if existing_offset == model.size_bytes:
            # Crash recovery: staging `.part` already has all expected bytes; verify directly with 0 B network fetch.
            resumed_from = existing_offset
            transferred = 0
            bytes_written = existing_offset
        else:
            assert model.download_url is not None
            http_status, chunk, _reported_total = self._fetcher(
                model.download_url,
                existing_offset,
                model.size_bytes,
            )
            transferred = len(chunk)
            self.user_initiated_download_bytes += transferred

            if http_status == 206 and existing_offset > 0:
                with part_path.open("ab") as fh:
                    fh.write(chunk)
                resumed_from = existing_offset
            elif http_status in (200, 206):
                # Full restart from byte 0 (either first download or server ignored Range with 200 OK).
                with part_path.open("wb") as fh:
                    fh.write(chunk)
                resumed_from = 0
            else:
                return DownloadInstallResult(
                    ok=False,
                    status=f"http_error_{http_status}",
                    model_id=model.model_id,
                    load_permitted=False,
                    resumable=part_path.is_file(),
                    resumed_from_byte=existing_offset,
                    bytes_written=part_path.stat().st_size if part_path.is_file() else 0,
                    bytes_transferred_this_call=transferred,
                    expected_size_bytes=model.size_bytes,
                    staging_path=str(part_path) if part_path.is_file() else None,
                    ambient_egress_bytes=0,
                    reason=f"unexpected HTTP status {http_status} during download",
                )

            bytes_written = part_path.stat().st_size

        # Incomplete download -> persist resume metadata and return partial_paused (NEVER load!)
        if bytes_written < model.size_bytes:
            prev_chunks = 0
            if meta_path.is_file():
                try:
                    prev_chunks = int(json.loads(meta_path.read_text(encoding="utf-8")).get("chunks_fetched", 0))
                except (OSError, ValueError, json.JSONDecodeError):
                    prev_chunks = 0
            meta_payload = {
                "schema_version": SCHEMA_VERSION,
                "model_id": model.model_id,
                "filename": model.filename,
                "expected_sha256": model.sha256,
                "expected_size_bytes": model.size_bytes,
                "bytes_written": bytes_written,
                "resumed_from_byte": resumed_from,
                "chunks_fetched": prev_chunks + 1,
                "updated_at_utc": utc_now_iso(),
            }
            meta_path.write_text(json.dumps(meta_payload, indent=2) + "\n", encoding="utf-8")
            return DownloadInstallResult(
                ok=False,
                status="partial_paused",
                model_id=model.model_id,
                load_permitted=False,
                resumable=True,
                resumed_from_byte=resumed_from,
                bytes_written=bytes_written,
                bytes_transferred_this_call=transferred,
                expected_size_bytes=model.size_bytes,
                staging_path=str(part_path),
                sha256_verified=False,
                ambient_egress_bytes=0,
                reason=(
                    f"partial download saved ({bytes_written}/{model.size_bytes} bytes); "
                    "resumable via HTTP Range on next call"
                ),
            )

        # Complete download (or oversized response) -> streaming SHA-256 + exact size check!
        ver = verify_file_sha256(
            part_path,
            model.sha256,
            expected_size_bytes=model.size_bytes,
            quarantine_on_mismatch=True,
            quarantine_dir=self.quarantine_dir,
        )
        if meta_path.is_file():
            meta_path.unlink()

        if not ver.ok:
            return DownloadInstallResult(
                ok=False,
                status="quarantined_sha256_mismatch",
                model_id=model.model_id,
                load_permitted=False,
                resumable=False,
                resumed_from_byte=resumed_from,
                bytes_written=bytes_written,
                bytes_transferred_this_call=transferred,
                expected_size_bytes=model.size_bytes,
                quarantined_path=ver.quarantined_path,
                quarantine_receipt_path=ver.quarantine_receipt_path,
                sha256_verified=False,
                actual_sha256=ver.actual_sha256,
                ambient_egress_bytes=0,
                reason=f"tampered download quarantined (never loaded): {ver.reason}",
            )

        # Atomic promotion into active models_dir only AFTER full SHA-256 verification!
        os.replace(str(part_path), str(final_path))
        return DownloadInstallResult(
            ok=True,
            status="installed_verified",
            model_id=model.model_id,
            load_permitted=True,
            resumable=False,
            resumed_from_byte=resumed_from,
            bytes_written=bytes_written,
            bytes_transferred_this_call=transferred,
            expected_size_bytes=model.size_bytes,
            installed_path=str(final_path),
            sha256_verified=True,
            actual_sha256=ver.actual_sha256,
            ambient_egress_bytes=0,
            reason="download completed and passed streaming SHA-256 + size verification",
        )


# ---------------------------------------------------------------------------
# Manifest Export & Human Formatting
# ---------------------------------------------------------------------------


def build_manifest_dict(
    catalog: Optional[Sequence[CatalogModel]] = None,
    *,
    vision_models: Optional[Sequence[CatalogModel]] = None,
    style_pack_lora_adapters: Optional[Sequence[StylePackLoraAdapter]] = None,
    domain_pack_lora_adapters: Optional[Sequence[StylePackLoraAdapter]] = None,
    hardware_dsp_heads: Optional[Sequence[HardwareDspHead]] = None,
) -> Dict[str, Any]:
    items = catalog if catalog is not None else load_verified_catalog()
    visions = vision_models if vision_models is not None else load_verified_vision_models()
    loras = (
        style_pack_lora_adapters
        if style_pack_lora_adapters is not None
        else load_style_pack_lora_adapters()
    )
    domain_loras = (
        domain_pack_lora_adapters
        if domain_pack_lora_adapters is not None
        else load_domain_pack_lora_adapters()
    )
    dsp_heads = (
        hardware_dsp_heads if hardware_dsp_heads is not None else load_hardware_dsp_heads()
    )
    stt_models = load_verified_offline_stt_models()
    router = get_model_by_id("functiongemma-270m-v5.0-master", items)
    vision_default = get_model_by_id(MIRAGE_UI_MODEL_ID, visions)
    bundle_budget = validate_default_bundle_budget(
        router_model=router,
        vision_model=vision_default,
        include_optional_offline_stt=True,
    )
    pinned_calm_launch = validate_pinned_calm_launch_bundle()
    return {
        "schema_version": SCHEMA_VERSION,
        "generated_at_utc": utc_now_iso(),
        "privacy_posture": {
            "default_mode": "sovereign_device_only",
            "air_gap_hard_lock_default": True,
            "ambient_egress_bytes_idle": 0,
            "explicit_wifi_opt_in_required": True,
            "quarantine_on_sha256_mismatch": True,
            "reject_symlinks": True,
            "rf_hardware_policy": RF_POLICY_RX_ONLY,
        },
        "formal_bounds": {
            "hwi1_tier1_min_ram_mb": HWI1_TIER1_MIN_RAM_MB,
            "hwi1_tier2_lfm3_min_ram_mb": HWI1_TIER2_LFM3_MIN_RAM_MB,
            "hwi1_tier3_medgemma_min_ram_mb": HWI1_TIER3_MEDGEMMA_MIN_RAM_MB,
            "storage_safety_reserve_mb": STORAGE_SAFETY_RESERVE_MB,
            "default_cold_install_budget_mib": DEFAULT_COLD_INSTALL_BUDGET_MIB,
            "style_pack_lora_max_size_mb": STYLE_PACK_LORA_MAX_SIZE_MB,
            "dh2_allowed_mobile_kv_precisions": list(DH2_ALLOWED_MOBILE_KV_PRECISIONS),
            "dh2_forbidden_mobile_kv_precisions": list(DH2_FORBIDDEN_MOBILE_KV_PRECISIONS),
            "dh2_device_group_auto_lfm3_kv": dict(DH2_DEVICE_GROUP_AUTO_LFM3_KV),
            "tier2_mobile_active_ram_cap_mib": TIER2_MOBILE_ACTIVE_RAM_CAP_MIB,
            "mobile_runtime_quarantined_model_ids": list(MOBILE_RUNTIME_QUARANTINED_MODEL_IDS),
        },
        "model_count": len(items),
        "models": [m.to_dict() for m in items],
        "vision_model_count": len(visions),
        "vision_models": [v.to_dict() for v in visions],
        "offline_stt_model_count": len(stt_models),
        "offline_stt_models": [s.to_dict() for s in stt_models],
        "style_pack_lora_count": len(loras),
        "style_pack_lora_adapters": [a.to_dict() for a in loras],
        "domain_pack_lora_count": len(domain_loras),
        "domain_pack_lora_adapters": [a.to_dict() for a in domain_loras],
        "hardware_dsp_head_count": len(dsp_heads),
        "hardware_dsp_heads": [h.to_dict() for h in dsp_heads],
        "default_bundle_budget": bundle_budget.to_dict(),
        "pinned_calm_launch_bundle": pinned_calm_launch.to_dict(),
    }


def format_catalog_table(models: Sequence[CatalogModel]) -> str:
    lines = [
        f"Selfware Verified On-Demand Sovereign Model Catalog ({len(models)} models, ambient_egress_bytes=0)",
        "",
        "| Model ID | Kind | Tier | Safety / Prod | Size (B / MiB) | Min RAM | Disk Req | KV Precision | SHA-256 (16) | Source |",
        "| --- | --- | --- | --- | ---: | ---: | ---: | --- | --- | --- |",
    ]
    for m in models:
        sha_disp = f"`{m.sha256[:16]}...`" if m.sha256 else "`pending_weights`"
        safety_disp = f"`{m.safety_audit_status}` (`prod={'yes' if m.recommended_for_production else 'NO'}`)"
        lines.append(
            f"| `{m.model_id}` | `{m.artifact_kind}` | `{m.tier}` | {safety_disp} | "
            f"`{m.size_bytes:,}` ({m.size_mib:.2f} MiB) | {m.min_ram_mb} MiB | "
            f"{m.disk_required_mb} MiB | `{m.default_kv_precision}` | "
            f"{sha_disp} | `{m.checksum_source}` |"
        )
    return "\n".join(lines)


def format_default_bundle_budget(budget: DefaultBundleBudgetResult) -> str:
    verdict = "PASS" if budget.within_budget else "FAIL"
    lines = [
        (
            f"Selfware Calm Launch Default-Bundle Budget: {verdict} "
            f"({budget.total_mib:.2f} / {budget.budget_mib:.2f} MiB, "
            f"headroom={budget.headroom_mib:.2f} MiB, utilization={budget.utilization_pct:.2f}%, "
            f"ambient_egress_bytes={budget.ambient_egress_bytes})"
        ),
        "",
        "| Component | Kind | Size (B / MiB) | Required | Status |",
        "| --- | --- | ---: | --- | --- |",
    ]
    for comp in budget.components:
        lines.append(
            f"| `{comp['component_id']}` | `{comp['artifact_kind']}` | "
            f"`{comp['size_bytes']:,}` ({comp['size_mib']:.2f} MiB) | "
            f"{'yes' if comp['required'] else 'optional'} | `{comp['status']}` |"
        )
    if budget.violations:
        lines.append("")
        lines.append("Violations: " + "; ".join(budget.violations))
    if budget.honest_notes:
        lines.append("")
        lines.append("Notes: " + " ".join(budget.honest_notes))
    return "\n".join(lines)


def format_recommendation_table(rec: Dict[str, Any]) -> str:
    hw = rec["hardware_input"]
    lines = [
        (
            f"Selfware Model Preflight Recommendation "
            f"(ram={hw['ram_mb']} MiB, disk={hw['disk_mb']} MiB, os={hw['os_kind']}, "
            f"thermal={hw['thermal_state']}, battery={hw['battery_pct']}%, plugged={hw['plugged_in']}, "
            f"ambient_egress_bytes={rec['ambient_egress_bytes']})"
        ),
        f"HWI1 Max Tier: {rec['hwi1_max_runnable_tier']} | DH2 LFM3 KV: {rec['dh2_lfm3_kv_precision']}",
        f"Recommended: {', '.join(rec['recommended_model_ids']) if rec['recommended_model_ids'] else 'NONE (blocked)'}",
        "",
        "| Model ID | Tier | Status | KV Precision | RAM Req/Avail | Disk Req/Avail | Reasons |",
        "| --- | --- | --- | --- | --- | --- | --- |",
    ]
    for ev in rec["evaluations"]:
        lines.append(
            f"| `{ev['model_id']}` | `{ev['tier']}` | **{ev['status'].upper()}** | "
            f"`{ev['selected_kv_precision']}` | {ev['ram_required_mb']}/{ev['ram_available_mb']} MiB | "
            f"{ev['disk_required_mb']}/{ev['disk_available_mb']} MiB | {'; '.join(ev['reasons'])} |"
        )
    return "\n".join(lines)


# ---------------------------------------------------------------------------
# CLI Entrypoint
# ---------------------------------------------------------------------------


def _build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(
        description=(
            "Selfware Verified On-Demand Sovereign Model Catalog (Lean HWI1 RAM/disk "
            "preflight, strict DH2 4-bit KV floor, Mirage-UI default bundle, Style-Pack "
            "LoRAs, RX-only Hardware DSP heads, explicit Wi-Fi opt-in consent gate, "
            "resumable SHA-256 verification & tamper quarantine; stdlib-only)."
        )
    )
    mode = parser.add_mutually_exclusive_group(required=True)
    mode.add_argument(
        "--list",
        action="store_true",
        help="List all canonical verified on-device sovereign models.",
    )
    mode.add_argument(
        "--recommend",
        action="store_true",
        help="Run Lean HWI1 RAM/disk/thermal + DH2 KV preflight and recommend models.",
    )
    mode.add_argument(
        "--verify-file",
        metavar="PATH",
        help="Verify a local GGUF/CACT artifact's streaming SHA-256 (quarantining mismatches by default).",
    )
    mode.add_argument(
        "--export-manifest-json",
        nargs="?",
        const="-",
        metavar="OUT_PATH",
        help="Export canonical JSON manifest (to stdout if omitted or '-', else to OUT_PATH).",
    )
    mode.add_argument(
        "--validate-default-bundle",
        action="store_true",
        help="Validate Calm Launch default cold-install mobile bundle fits <= 250 MiB budget.",
    )

    parser.add_argument(
        "--include-vision",
        action="store_true",
        help="Include default-bundle vision segmentation encoders (mirage-ui-51m-cact-q2) in models list/recommend.",
    )
    parser.add_argument(
        "--include-all",
        action="store_true",
        help="Include vision encoders, Style-Pack LoRAs, and Hardware DSP heads in --list output.",
    )
    parser.add_argument(
        "--budget-mib",
        type=float,
        default=DEFAULT_COLD_INSTALL_BUDGET_MIB,
        help="Cold-install mobile default bundle ceiling in MiB for --validate-default-bundle (default: 250.0).",
    )
    parser.add_argument(
        "--optional-stt-bytes",
        type=int,
        default=OPTIONAL_TINY_OFFLINE_STT_BUDGET_BYTES,
        help="Optional tiny offline STT budget allowance in bytes (default: 31457280 / 30 MiB).",
    )
    parser.add_argument(
        "--no-optional-stt",
        action="store_true",
        help="Exclude optional tiny offline STT allowance when running --validate-default-bundle.",
    )
    parser.add_argument(
        "--ram-mb",
        type=int,
        default=None,
        help="Available device RAM / iOS Jetsam headroom in MiB (required for --recommend).",
    )
    parser.add_argument(
        "--disk-mb",
        type=int,
        default=None,
        help="Available free local storage in MiB (required for --recommend).",
    )
    parser.add_argument(
        "--os",
        dest="os_kind",
        choices=("ios", "android", "web", "desktop"),
        default="ios",
        help="Target OS kind for HWI1/DH2 preflight (default: ios).",
    )
    parser.add_argument(
        "--thermal",
        type=int,
        default=0,
        help="Thermal level 0..3 (0=nominal, 1=fair, 2=serious, 3=critical; default: 0).",
    )
    parser.add_argument(
        "--battery",
        type=int,
        default=100,
        help="Battery percentage 0..100 (default: 100).",
    )
    parser.add_argument(
        "--plugged-in",
        action="store_true",
        help="Device is connected to external power.",
    )
    parser.add_argument(
        "--jetsam-mb",
        type=int,
        default=None,
        help="Optional explicit iOS Jetsam ceiling in MiB (defaults to --ram-mb).",
    )
    parser.add_argument(
        "--kv",
        dest="requested_kv",
        default=None,
        help=(
            "Optional explicit KV precision override; strictly validated against Lean DH2 "
            "4-bit floor (q8_0/f16/f32 rejected fail-closed)."
        ),
    )
    parser.add_argument(
        "--installed",
        action="append",
        default=[],
        help="Model ID already cached on disk (may be repeated or comma-separated).",
    )
    parser.add_argument(
        "--expected-sha256",
        default=None,
        help="Expected 64-char lowercase hex SHA-256 digest (required for --verify-file).",
    )
    parser.add_argument(
        "--expected-size-bytes",
        type=int,
        default=None,
        help="Optional expected exact file size in bytes for --verify-file.",
    )
    parser.add_argument(
        "--quarantine-dir",
        default=None,
        help="Directory to move tampered files into on SHA-256 mismatch (default: <file_dir>/.quarantine).",
    )
    parser.add_argument(
        "--no-quarantine",
        action="store_true",
        help="Inspect file without moving it to quarantine if SHA-256 mismatches.",
    )
    parser.add_argument(
        "--mlx-runs-dir",
        default=None,
        help="Override directory containing local FunctionGemma GGUF summaries.",
    )
    parser.add_argument(
        "--benchmark-summary",
        default=None,
        help="Override path to benchmarks/mobile/model_benchmarks/summary.json.",
    )
    parser.add_argument(
        "--json",
        action="store_true",
        help="Emit machine-readable JSON output.",
    )
    return parser


def main(argv: Optional[Sequence[str]] = None) -> int:
    parser = _build_parser()
    args = parser.parse_args(argv)

    mlx_dir = pathlib.Path(args.mlx_runs_dir) if args.mlx_runs_dir else None
    bench_path = pathlib.Path(args.benchmark_summary) if args.benchmark_summary else None

    if args.list:
        try:
            include_vision = bool(args.include_vision or args.include_all)
            models = load_verified_catalog(
                mlx_runs_dir=mlx_dir,
                benchmark_summary_path=bench_path,
                include_vision_encoders=include_vision,
            )
            visions = load_verified_vision_models()
            stt_models = load_verified_offline_stt_models()
            loras = load_style_pack_lora_adapters()
            domain_loras = load_domain_pack_lora_adapters()
            dsp_heads = load_hardware_dsp_heads()
        except (CatalogError, ValueError) as exc:
            print(f"error: {exc}", file=sys.stderr)
            return 2
        if args.json:
            payload: Dict[str, Any] = {
                "schema_version": SCHEMA_VERSION,
                "ambient_egress_bytes": 0,
                "models": [m.to_dict() for m in models],
                "vision_models": [v.to_dict() for v in visions],
                "offline_stt_models": [s.to_dict() for s in stt_models],
                "style_pack_lora_adapters": [a.to_dict() for a in loras],
                "domain_pack_lora_adapters": [a.to_dict() for a in domain_loras],
                "hardware_dsp_heads": [h.to_dict() for h in dsp_heads],
            }
            print(json.dumps(payload, indent=2))
        else:
            print(format_catalog_table(models))
        return 0

    if args.validate_default_bundle:
        try:
            budget = validate_default_bundle_budget(
                include_optional_offline_stt=not args.no_optional_stt,
                optional_stt_bytes=args.optional_stt_bytes,
                budget_mib=args.budget_mib,
                mlx_runs_dir=mlx_dir,
                benchmark_summary_path=bench_path,
            )
        except (CatalogError, ValueError) as exc:
            print(f"error: {exc}", file=sys.stderr)
            return 2
        if args.json:
            print(json.dumps(budget.to_dict(), indent=2))
        else:
            print(format_default_bundle_budget(budget))
        return 0 if budget.within_budget else 1

    if args.export_manifest_json is not None:
        try:
            models = load_verified_catalog(
                mlx_runs_dir=mlx_dir,
                benchmark_summary_path=bench_path,
                include_vision_encoders=bool(args.include_vision),
            )
            manifest = build_manifest_dict(models)
        except (CatalogError, ValueError) as exc:
            print(f"error: {exc}", file=sys.stderr)
            return 2
        rendered = json.dumps(manifest, indent=2) + "\n"
        if args.export_manifest_json == "-":
            sys.stdout.write(rendered)
        else:
            out_path = pathlib.Path(args.export_manifest_json)
            out_path.parent.mkdir(parents=True, exist_ok=True)
            out_path.write_text(rendered, encoding="utf-8")
        return 0

    if args.recommend:
        if args.ram_mb is None or args.disk_mb is None:
            print("error: --recommend requires both --ram-mb and --disk-mb", file=sys.stderr)
            return 2
        installed: List[str] = []
        for raw in args.installed:
            installed.extend(part.strip() for part in raw.split(",") if part.strip())
        try:
            hw = HardwarePreflightInput(
                ram_mb=args.ram_mb,
                disk_mb=args.disk_mb,
                os_kind=args.os_kind,
                thermal_state=args.thermal,
                battery_pct=args.battery,
                plugged_in=args.plugged_in,
                jetsam_mb=args.jetsam_mb,
                requested_kv_precision=args.requested_kv,
                installed_model_ids=tuple(installed),
            )
            models = load_verified_catalog(
                mlx_runs_dir=mlx_dir,
                benchmark_summary_path=bench_path,
                include_vision_encoders=bool(args.include_vision or args.include_all),
            )
            rec = recommend_models(hw, models)
        except KvPolicyViolationError as exc:
            if args.json:
                print(
                    json.dumps(
                        {
                            "ok": False,
                            "error": "dh2_kv_policy_violation",
                            "detail": str(exc),
                            "ambient_egress_bytes": 0,
                        },
                        indent=2,
                    )
                )
            else:
                print(f"error: {exc}", file=sys.stderr)
            return 2
        except (CatalogError, ValueError) as exc:
            print(f"error: {exc}", file=sys.stderr)
            return 2

        if args.json:
            print(json.dumps(rec, indent=2))
        else:
            print(format_recommendation_table(rec))
        return 0

    if args.verify_file is not None:
        if not args.expected_sha256:
            print("error: --verify-file requires --expected-sha256", file=sys.stderr)
            return 2
        target = pathlib.Path(args.verify_file)
        q_dir = pathlib.Path(args.quarantine_dir) if args.quarantine_dir else None
        result = verify_file_sha256(
            target,
            args.expected_sha256,
            expected_size_bytes=args.expected_size_bytes,
            quarantine_on_mismatch=not args.no_quarantine,
            quarantine_dir=q_dir,
        )
        if args.json:
            print(json.dumps(result.to_dict(), indent=2))
        else:
            verdict = "PASS" if result.ok else "FAIL"
            print(
                f"SHA-256 Verification: {verdict} "
                f"(status={result.status}, load_permitted={result.load_permitted}, "
                f"ambient_egress_bytes={result.ambient_egress_bytes})"
            )
            print(f"  file:     {result.file_path}")
            print(f"  expected: {result.expected_sha256}")
            print(f"  actual:   {result.actual_sha256}")
            if result.quarantined_path:
                print(f"  quarantined_to: {result.quarantined_path}")
            if result.reason:
                print(f"  detail:   {result.reason}")
        return 0 if result.ok else 1

    return 2


if __name__ == "__main__":
    raise SystemExit(main())
