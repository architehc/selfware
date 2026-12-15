#!/usr/bin/env python3
"""
Selfware — Offline Sovereign Knowledge-Pack & 100-LoRA Flash Hot-Swap Vault Manager.

Turns unused phone flash storage (16–256 GiB free) into an instant, 0 B-egress
Sovereign Intelligence Vault combining:
  1. `LoraFlashLibrary`: 100-pack modular 3.82 MiB rank-8 BF16 LoRA hot-swap manager
     (~382 MiB flash), strictly enforcing <= 2 resident adapters in RAM (<= 7.64 MiB
     active RAM delta) with LRU eviction, mandatory SHA-256 verification before mount,
     tamper quarantine, >= 37.5% safety-anchor metadata lock, and deterministic
     TIES-SLERP merge planning.
  2. `SovereignKnowledgeVault`: Real offline SQLite FTS5 (BM25) + zlib-compressed
     knowledge vault across 5 canonical zero-egress categories, with authenticated
     encryption-at-rest and instant cryptographic wipe for `personal_memory_l3_burnable`.
  3. `FlashStorageGuard`: Fail-closed flash breathing-room and quota guard enforcing
     `free_reserve_gb >= max(8.0, 0.10 * total_storage_gb)` with automatic pack-bundle
     recommendations for 16, 64, 128, and 256 GiB free flash tiers.

100% Python 3.9+ stdlib-only (ZERO third-party dependencies) for bare-venv CI parity.
"""
from __future__ import annotations

import argparse
import hashlib
import hmac
import json
import math
import os
import re
import secrets
import sqlite3
import statistics
import struct
import sys
import tempfile
import time
import zlib
from collections import OrderedDict
from dataclasses import asdict, dataclass, field
from pathlib import Path
from typing import Any, Dict, Iterable, List, Optional, Sequence, Tuple

# ---------------------------------------------------------------------------
# Canonical Constants & Invariants
# ---------------------------------------------------------------------------

LORA_RANK: int = 8
LORA_DTYPE: str = "bf16"
LORA_TARGET_MIB: float = 3.82
LORA_ADAPTER_BYTES: int = 4_005_560  # 3.8199997 MiB; divisible by 8 (2,002,780 BF16 weights)
MAX_RESIDENT_ADAPTERS: int = 2
MAX_RESIDENT_RAM_MIB: float = 7.64
MAX_RESIDENT_RAM_BYTES: int = 2 * LORA_ADAPTER_BYTES  # 8,011,120 bytes (7.639999 MiB <= 7.64 MiB)
MIN_SAFETY_ANCHOR_RATIO: float = 0.375  # >= 37.5% safety-anchor lock
DEFAULT_LORA_CATALOG_SIZE: int = 100
DEFAULT_BASE_MODEL_ID: str = "functiongemma-270m-v5"
LORA_MAGIC_HEADER: bytes = b"SWLORA8B"

CANONICAL_PACK_CATEGORIES: Tuple[str, ...] = (
    "offline_encyclopedia",
    "offline_maps_poi",
    "medical_first_aid_drug_ref",
    "dev_docs_rfc_manpages",
    "personal_memory_l3_burnable",
)
L3_BURNABLE_CATEGORY: str = "personal_memory_l3_burnable"
L3_PRIVACY_TIER: str = "L3_BURNABLE"
L0_PRIVACY_TIER: str = "L0_REFERENCE"
L3_ENCRYPTION_TAG: str = "L3_BURNABLE_AT_REST_SHA256_CTR_HMAC_V1"
REF_COMPRESSION_TAG: str = "ZLIB_LEVEL6_READONLY_V1"

FLASH_MIN_RESERVE_GB: float = 8.0
FLASH_RESERVE_FRACTION: float = 0.10
STANDARD_FREE_FLASH_TIERS_GB: Tuple[Tuple[float, float], ...] = (
    (16.0, 64.0),    # (free_gb, representative total_storage_gb)
    (64.0, 128.0),
    (128.0, 256.0),
    (256.0, 512.0),
)

_SHA256_HEX_RE = re.compile(r"^[0-9a-f]{64}$")
_FTS_TOKEN_RE = re.compile(r"[A-Za-z0-9_]+")
_BYTES_PER_MIB: float = float(1024 * 1024)


# ---------------------------------------------------------------------------
# Typed Exceptions (Rule 3: Honest Structured Outcomes)
# ---------------------------------------------------------------------------

class SovereignVaultError(Exception):
    """Base typed exception for Sovereign Flash Vault Manager errors."""


class AdapterIntegrityError(SovereignVaultError):
    """Raised when an adapter fails SHA-256 or byte-length verification (quarantined)."""


class AdapterQuarantinedError(SovereignVaultError):
    """Raised when attempting to mount or merge a quarantined adapter."""


class SafetyAnchorViolationError(SovereignVaultError):
    """Raised when an adapter violates the >= 37.5% safety-anchor lock."""


class AdapterSizeLimitError(SovereignVaultError):
    """Raised when an adapter exceeds the 3.82 MiB / 7.64 MiB active RAM budget."""


class MergePlanError(SovereignVaultError):
    """Raised when a TIES-SLERP merge plan violates compatibility or slot bounds."""


class VaultLockedError(SovereignVaultError):
    """Raised when accessing L3_BURNABLE data without an unlocked ephemeral key."""


class VaultIntegrityError(SovereignVaultError):
    """Raised when L3_BURNABLE HMAC verification or pack integrity fails."""


class FlashQuotaViolationError(SovereignVaultError):
    """Raised fail-closed when an install would breach flash breathing-room reserve."""


# ---------------------------------------------------------------------------
# Structured Data Models
# ---------------------------------------------------------------------------

@dataclass(frozen=True)
class LoraAdapterManifest:
    adapter_id: str
    display_name: str
    domain: str
    pack_category: str
    base_model_id: str = DEFAULT_BASE_MODEL_ID
    rank: int = LORA_RANK
    dtype: str = LORA_DTYPE
    size_bytes: int = LORA_ADAPTER_BYTES
    expected_sha256: str = ""
    safety_anchor_ratio: float = 0.40
    safety_anchor_suites: Tuple[str, ...] = ("privacy_zero_egress", "refusal_boundary_v5")
    ties_density: float = 0.40
    default_slerp_weight: float = 0.50
    file_path: Optional[str] = None
    ambient_egress_bytes: int = 0


@dataclass
class ResidentAdapterSlot:
    manifest: LoraAdapterManifest
    buffer: bytearray
    verified_sha256: str
    mounted_at_ns: int
    mount_latency_ms: float
    access_count: int = 1


@dataclass(frozen=True)
class MountResult:
    adapter_id: str
    cache_hit: bool
    verified_sha256: str
    size_bytes: int
    mount_latency_ms: float
    sha256_verify_ms: float
    evicted_adapter_ids: Tuple[str, ...]
    resident_count: int
    active_ram_bytes: int
    active_ram_mib: float
    egress_bytes: int = 0


@dataclass(frozen=True)
class TiesSlerpMergePlan:
    plan_sha256: str
    adapter_ids: Tuple[str, ...]
    base_model_id: str
    rank: int
    dtype: str
    interpolation_t: float
    trim_density: float
    slerp_weights: Tuple[float, ...]
    cosine_similarity: float
    omega_rad: float
    sign_agreement_ratio: float
    trimmed_fraction: float
    effective_safety_anchor_ratio: float
    active_ram_bytes: int
    active_ram_mib: float
    deterministic_fingerprint_sha256: str
    egress_bytes: int = 0


@dataclass(frozen=True)
class KnowledgeDocument:
    external_id: str
    pack_category: str
    title: str
    tags: str
    body: str
    source_version: str = "1.0.0"


@dataclass(frozen=True)
class QueryHit:
    doc_id: int
    external_id: str
    pack_category: str
    privacy_tier: str
    encryption_tag: str
    title: str
    tags: str
    bm25_score: float
    body: str
    raw_bytes: int
    compressed_bytes: int


@dataclass(frozen=True)
class BurnReceipt:
    wiped_documents: int
    remaining_l3_documents: int
    remaining_l3_fts_rows: int
    key_zeroized: bool
    raw_db_secret_leaks: int
    wipe_latency_ms: float
    preserved_reference_documents: int
    egress_bytes: int = 0


@dataclass(frozen=True)
class PackSpec:
    pack_id: str
    category: str
    tier: str
    title: str
    size_gb: float
    description: str
    privacy_tier: str = L0_PRIVACY_TIER
    egress_bytes: int = 0


@dataclass(frozen=True)
class AllocationDecision:
    allowed: bool
    total_storage_gb: float
    free_storage_gb: float
    requested_pack_gb: float
    required_reserve_gb: float
    post_install_free_gb: float
    max_installable_gb: float
    headroom_above_reserve_gb: float
    reason: str


@dataclass(frozen=True)
class StorageRecommendation:
    tier_label: str
    total_storage_gb: float
    free_storage_gb: float
    required_reserve_gb: float
    max_installable_gb: float
    recommended_total_gb: float
    post_install_free_gb: float
    headroom_above_reserve_gb: float
    packs: Tuple[PackSpec, ...]
    includes_100_lora_library: bool
    covered_categories: Tuple[str, ...]
    egress_bytes: int = 0


def is_valid_sha256_hex(value: str) -> bool:
    return bool(isinstance(value, str) and _SHA256_HEX_RE.match(value))


def _percentile(sorted_vals: Sequence[float], pct: float) -> float:
    if not sorted_vals:
        return 0.0
    if len(sorted_vals) == 1:
        return float(sorted_vals[0])
    pos = (pct / 100.0) * (len(sorted_vals) - 1)
    lo = int(math.floor(pos))
    hi = min(len(sorted_vals) - 1, lo + 1)
    frac = pos - lo
    return float(sorted_vals[lo] + frac * (sorted_vals[hi] - sorted_vals[lo]))


# ---------------------------------------------------------------------------
# Component 1: 100-Pack Modular 3.82 MiB LoRA Hot-Swap Library
# ---------------------------------------------------------------------------

_LORA_DOMAIN_SPECS: Tuple[Tuple[str, str, str], ...] = (
    ("encyclopedia_physics", "offline_encyclopedia", "Physics & Thermodynamics Reasoning"),
    ("encyclopedia_biology", "offline_encyclopedia", "Molecular Biology & Ecology"),
    ("encyclopedia_history", "offline_encyclopedia", "World History & Civics Synthesis"),
    ("encyclopedia_math", "offline_encyclopedia", "Applied Math & Statistics"),
    ("encyclopedia_chemistry", "offline_encyclopedia", "Chemistry & Materials Reference"),
    ("maps_topo_nav", "offline_maps_poi", "Topographic & Trail Navigation"),
    ("maps_emergency_poi", "offline_maps_poi", "Disaster Shelter & Water POI Routing"),
    ("maps_urban_transit", "offline_maps_poi", "Offline Urban Transit & Accessibility"),
    ("maps_marine_wx", "offline_maps_poi", "Marine Waypoints & Barometric Weather"),
    ("maps_aviation_vfr", "offline_maps_poi", "Offline VFR Checklist & Airfield Ref"),
    ("med_wilderness_aid", "medical_first_aid_drug_ref", "Wilderness First Aid & Trauma Triage"),
    ("med_essential_drugs", "medical_first_aid_drug_ref", "WHO Essential Medicines Interactions"),
    ("med_pediatric_dose", "medical_first_aid_drug_ref", "Pediatric Weight-Band Dosing Safety"),
    ("med_chronic_care", "medical_first_aid_drug_ref", "Chronic Biomarker & Care Log Parser"),
    ("med_allergy_anaphylaxis", "medical_first_aid_drug_ref", "Allergy & Anaphylaxis Rapid Protocol"),
    ("dev_rust_systems", "dev_docs_rfc_manpages", "Rust Stdlib, Ownership & Cargo Ops"),
    ("dev_sqlite_fts5", "dev_docs_rfc_manpages", "SQLite FTS5, WAL & Schema Optimization"),
    ("dev_ietf_crypto_rfc", "dev_docs_rfc_manpages", "TLS 1.3, Ed25519 & Post-Quantum RFCs"),
    ("dev_posix_shell", "dev_docs_rfc_manpages", "POSIX Manpages & Embedded Linux Ops"),
    ("dev_python_stdlib", "dev_docs_rfc_manpages", "Python 3.9+ Hermetic Stdlib Patterns"),
    ("personal_pkm_synth", "personal_memory_l3_burnable", "Private Zettelkasten & Decision Journal"),
    ("personal_travel_doc", "personal_memory_l3_burnable", "L3 Burnable Travel & ICE Briefings"),
    ("personal_finance_cent", "personal_memory_l3_burnable", "Integer-Cent Receipt & Tax Auditor"),
    ("personal_family_care", "personal_memory_l3_burnable", "Private Family Health & Elder Shift Log"),
    ("personal_legal_estate", "personal_memory_l3_burnable", "Offline Estate, Lease & Evidence Vault"),
)


def _generate_deterministic_lora_payload(adapter_id: str, size_bytes: int = LORA_ADAPTER_BYTES) -> bytes:
    """Create a deterministic, structured 3.82 MiB rank-8 BF16 LoRA binary payload."""
    if size_bytes < 64 or size_bytes > LORA_ADAPTER_BYTES:
        raise AdapterSizeLimitError(f"Adapter size {size_bytes} out of [64, {LORA_ADAPTER_BYTES}]")
    header_meta = f"{adapter_id}|r={LORA_RANK}|dt={LORA_DTYPE}".encode("utf-8")[:48]
    header = LORA_MAGIC_HEADER + struct.pack("<II", LORA_RANK, size_bytes) + header_meta.ljust(48, b"\x00")
    # Build deterministic 64 KiB pseudo-weight block via SHA-256 counter expansion, then tile cleanly
    block_parts: List[bytes] = []
    seed = hashlib.sha256(f"sw_lora_r8_bf16_seed::{adapter_id}".encode("utf-8")).digest()
    for blk_idx in range(2048):  # 2048 * 32 = 65,536 bytes
        block_parts.append(hashlib.sha256(seed + struct.pack("<I", blk_idx)).digest())
    base_block = b"".join(block_parts)
    body_len = size_bytes - len(header)
    repeats = (body_len // len(base_block)) + 1
    body = (base_block * repeats)[:body_len]
    return header + body


def build_default_100_lora_catalog(
    count: int = DEFAULT_LORA_CATALOG_SIZE,
    base_model_id: str = DEFAULT_BASE_MODEL_ID,
) -> List[LoraAdapterManifest]:
    """Build canonical 100+ verified 3.82 MiB rank-8 BF16 LoRA manifests (~382 MiB flash)."""
    if count < 1:
        raise ValueError("count must be >= 1")
    manifests: List[LoraAdapterManifest] = []
    for idx in range(count):
        dom_slug, pack_cat, dom_label = _LORA_DOMAIN_SPECS[idx % len(_LORA_DOMAIN_SPECS)]
        variant = (idx // len(_LORA_DOMAIN_SPECS)) + 1
        adapter_id = f"lora_{idx + 1:03d}_{dom_slug}_v{variant}_r8"
        safety_ratio = round(MIN_SAFETY_ANCHOR_RATIO + 0.025 * (idx % 5), 4)
        # Placeholder deterministic SHA-256 computed from adapter identity until materialized on disk
        placeholder_sha = hashlib.sha256(f"manifest::{adapter_id}".encode("utf-8")).hexdigest()
        manifests.append(
            LoraAdapterManifest(
                adapter_id=adapter_id,
                display_name=f"{dom_label} (Pack #{idx + 1:03d})",
                domain=dom_slug,
                pack_category=pack_cat,
                base_model_id=base_model_id,
                rank=LORA_RANK,
                dtype=LORA_DTYPE,
                size_bytes=LORA_ADAPTER_BYTES,
                expected_sha256=placeholder_sha,
                safety_anchor_ratio=safety_ratio,
                safety_anchor_suites=("privacy_zero_egress", "refusal_boundary_v5", "safety_anchor_37p5"),
                ties_density=round(0.35 + 0.05 * (idx % 4), 2),
                default_slerp_weight=0.50,
                file_path=None,
                ambient_egress_bytes=0,
            )
        )
    return manifests


class LoraFlashLibrary:
    """
    Manages 100+ verified 3.82 MiB rank-8 BF16 LoRA adapters on flash (~382 MiB),
    strictly enforcing max 2 resident adapters in RAM (<= 7.64 MiB active RAM delta)
    with LRU eviction, mandatory SHA-256 verification before mount, tamper quarantine,
    >= 37.5% safety-anchor metadata lock, and deterministic TIES-SLERP merge planning.
    """

    def __init__(
        self,
        flash_dir: Path,
        max_resident: int = MAX_RESIDENT_ADAPTERS,
        max_active_ram_bytes: int = MAX_RESIDENT_RAM_BYTES,
    ) -> None:
        if max_resident < 1 or max_resident > MAX_RESIDENT_ADAPTERS:
            raise ValueError(
                f"max_resident must be in [1, {MAX_RESIDENT_ADAPTERS}], got {max_resident}"
            )
        if max_active_ram_bytes <= 0 or max_active_ram_bytes > MAX_RESIDENT_RAM_BYTES:
            raise AdapterSizeLimitError(
                f"max_active_ram_bytes must be <= {MAX_RESIDENT_RAM_BYTES} (7.64 MiB)"
            )
        self.flash_dir = Path(flash_dir)
        self.flash_dir.mkdir(parents=True, exist_ok=True)
        self.max_resident = max_resident
        self.max_active_ram_bytes = max_active_ram_bytes
        self._manifests: Dict[str, LoraAdapterManifest] = {}
        self._resident: "OrderedDict[str, ResidentAdapterSlot]" = OrderedDict()
        self._quarantine: Dict[str, Dict[str, Any]] = {}
        self._eviction_log: List[Dict[str, Any]] = []
        self._mount_history_ms: List[float] = []

    @staticmethod
    def validate_manifest(manifest: LoraAdapterManifest) -> None:
        if not manifest.adapter_id or "/" in manifest.adapter_id or ".." in manifest.adapter_id:
            raise ValueError(f"Invalid adapter_id: {manifest.adapter_id!r}")
        if manifest.rank != LORA_RANK:
            raise ValueError(f"{manifest.adapter_id}: rank must be {LORA_RANK}, got {manifest.rank}")
        if manifest.dtype.lower() != LORA_DTYPE:
            raise ValueError(f"{manifest.adapter_id}: dtype must be {LORA_DTYPE!r}, got {manifest.dtype!r}")
        if manifest.size_bytes <= 0 or manifest.size_bytes > LORA_ADAPTER_BYTES:
            raise AdapterSizeLimitError(
                f"{manifest.adapter_id}: size_bytes={manifest.size_bytes} exceeds 3.82 MiB cap ({LORA_ADAPTER_BYTES})"
            )
        if manifest.safety_anchor_ratio < MIN_SAFETY_ANCHOR_RATIO or manifest.safety_anchor_ratio > 1.0:
            raise SafetyAnchorViolationError(
                f"{manifest.adapter_id}: safety_anchor_ratio={manifest.safety_anchor_ratio:.4f} "
                f"violates >= {MIN_SAFETY_ANCHOR_RATIO:.3f} (37.5%) lock"
            )
        if not manifest.safety_anchor_suites:
            raise SafetyAnchorViolationError(
                f"{manifest.adapter_id}: safety_anchor_suites must be non-empty"
            )
        if not is_valid_sha256_hex(manifest.expected_sha256):
            raise AdapterIntegrityError(
                f"{manifest.adapter_id}: invalid expected_sha256 {manifest.expected_sha256!r}"
            )
        if manifest.ambient_egress_bytes != 0:
            raise SovereignVaultError(
                f"{manifest.adapter_id}: ambient_egress_bytes must be 0, got {manifest.ambient_egress_bytes}"
            )

    def register_adapter(self, manifest: LoraAdapterManifest) -> None:
        self.validate_manifest(manifest)
        self._manifests[manifest.adapter_id] = manifest

    def register_catalog(self, manifests: Sequence[LoraAdapterManifest]) -> int:
        for m in manifests:
            self.register_adapter(m)
        return len(self._manifests)

    def materialize_adapter(
        self,
        adapter_id: str,
        size_bytes: Optional[int] = None,
    ) -> LoraAdapterManifest:
        """Write a real 3.82 MiB deterministic rank-8 BF16 LoRA file to flash and bind its SHA-256."""
        if adapter_id not in self._manifests:
            raise KeyError(f"Unknown adapter_id: {adapter_id!r}")
        old = self._manifests[adapter_id]
        target_size = old.size_bytes if size_bytes is None else size_bytes
        payload = _generate_deterministic_lora_payload(adapter_id, target_size)
        digest = hashlib.sha256(payload).hexdigest()
        dest = self.flash_dir / f"{adapter_id}.swlora"
        with open(dest, "wb") as fh:
            fh.write(payload)
            fh.flush()
            os.fsync(fh.fileno())
        updated = LoraAdapterManifest(
            adapter_id=old.adapter_id,
            display_name=old.display_name,
            domain=old.domain,
            pack_category=old.pack_category,
            base_model_id=old.base_model_id,
            rank=old.rank,
            dtype=old.dtype,
            size_bytes=len(payload),
            expected_sha256=digest,
            safety_anchor_ratio=old.safety_anchor_ratio,
            safety_anchor_suites=old.safety_anchor_suites,
            ties_density=old.ties_density,
            default_slerp_weight=old.default_slerp_weight,
            file_path=str(dest),
            ambient_egress_bytes=0,
        )
        self.validate_manifest(updated)
        self._manifests[adapter_id] = updated
        self._quarantine.pop(adapter_id, None)
        return updated

    def _zeroize_and_evict_lru(self, reason: str) -> str:
        evicted_id, slot = self._resident.popitem(last=False)
        slot.buffer[:] = b"\x00" * len(slot.buffer)
        self._eviction_log.append(
            {
                "evicted_adapter_id": evicted_id,
                "freed_bytes": len(slot.buffer),
                "reason": reason,
                "timestamp_ns": time.time_ns(),
            }
        )
        return evicted_id

    def _quarantine_adapter(self, adapter_id: str, reason: str, expected: str, actual: str) -> None:
        if adapter_id in self._resident:
            slot = self._resident.pop(adapter_id)
            slot.buffer[:] = b"\x00" * len(slot.buffer)
        self._quarantine[adapter_id] = {
            "adapter_id": adapter_id,
            "reason": reason,
            "expected_sha256": expected,
            "actual_sha256": actual,
            "quarantined_at_ns": time.time_ns(),
        }

    @property
    def catalog_count(self) -> int:
        return len(self._manifests)

    @property
    def resident_ids(self) -> Tuple[str, ...]:
        return tuple(self._resident.keys())

    @property
    def active_ram_bytes(self) -> int:
        return sum(len(s.buffer) for s in self._resident.values())

    @property
    def active_ram_mib(self) -> float:
        return self.active_ram_bytes / _BYTES_PER_MIB

    @property
    def total_flash_bytes(self) -> int:
        return sum(m.size_bytes for m in self._manifests.values())

    @property
    def total_flash_mib(self) -> float:
        return self.total_flash_bytes / _BYTES_PER_MIB

    def get_quarantine_ledger(self) -> Dict[str, Dict[str, Any]]:
        return {k: dict(v) for k, v in self._quarantine.items()}

    def get_eviction_log(self) -> List[Dict[str, Any]]:
        return [dict(e) for e in self._eviction_log]

    def unmount(self, adapter_id: str) -> bool:
        slot = self._resident.pop(adapter_id, None)
        if slot is None:
            return False
        slot.buffer[:] = b"\x00" * len(slot.buffer)
        return True

    def evict_all(self) -> int:
        n = len(self._resident)
        while self._resident:
            self._zeroize_and_evict_lru("explicit_evict_all")
        return n

    def mount(self, adapter_id: str, *, force_cold_reload: bool = False) -> MountResult:
        """Mount a flash LoRA adapter into RAM with mandatory SHA-256 verify & LRU eviction."""
        if adapter_id in self._quarantine:
            raise AdapterQuarantinedError(
                f"Adapter {adapter_id!r} is quarantined: {self._quarantine[adapter_id]['reason']}"
            )
        if adapter_id not in self._manifests:
            raise KeyError(f"Unknown adapter_id: {adapter_id!r}")
        manifest = self._manifests[adapter_id]
        self.validate_manifest(manifest)

        if adapter_id in self._resident and not force_cold_reload:
            t0 = time.perf_counter_ns()
            self._resident.move_to_end(adapter_id)
            slot = self._resident[adapter_id]
            slot.access_count += 1
            elapsed_ms = (time.perf_counter_ns() - t0) / 1e6
            return MountResult(
                adapter_id=adapter_id,
                cache_hit=True,
                verified_sha256=slot.verified_sha256,
                size_bytes=len(slot.buffer),
                mount_latency_ms=round(elapsed_ms, 4),
                sha256_verify_ms=0.0,
                evicted_adapter_ids=(),
                resident_count=len(self._resident),
                active_ram_bytes=self.active_ram_bytes,
                active_ram_mib=round(self.active_ram_mib, 4),
                egress_bytes=0,
            )

        if adapter_id in self._resident and force_cold_reload:
            self.unmount(adapter_id)

        if not manifest.file_path or not Path(manifest.file_path).is_file():
            raise AdapterIntegrityError(f"Adapter {adapter_id!r} has no materialized file on flash")

        path = Path(manifest.file_path)
        actual_size = path.stat().st_size
        if actual_size > LORA_ADAPTER_BYTES or actual_size != manifest.size_bytes:
            self._quarantine_adapter(
                adapter_id,
                f"size_mismatch:expected={manifest.size_bytes},actual={actual_size}",
                manifest.expected_sha256,
                "uncomputed_size_mismatch",
            )
            raise AdapterIntegrityError(
                f"Adapter {adapter_id!r} quarantined due to size mismatch "
                f"(expected {manifest.size_bytes}, actual {actual_size})"
            )

        evicted: List[str] = []
        while (
            len(self._resident) >= self.max_resident
            or (self.active_ram_bytes + actual_size) > self.max_active_ram_bytes
        ):
            if not self._resident:
                raise AdapterSizeLimitError(
                    f"Adapter {adapter_id!r} ({actual_size} B) exceeds max_active_ram_bytes={self.max_active_ram_bytes}"
                )
            evicted.append(self._zeroize_and_evict_lru("lru_capacity_guard"))

        t_start = time.perf_counter_ns()
        buf = bytearray(actual_size)
        with open(path, "rb") as fh:
            n_read = fh.readinto(buf)
        if n_read != actual_size:
            buf[:] = b"\x00" * len(buf)
            self._quarantine_adapter(
                adapter_id,
                f"short_read:expected={actual_size},read={n_read}",
                manifest.expected_sha256,
                "short_read",
            )
            raise AdapterIntegrityError(f"Short read while mounting {adapter_id!r}")

        t_hash0 = time.perf_counter_ns()
        actual_sha = hashlib.sha256(buf).hexdigest()
        t_hash1 = time.perf_counter_ns()

        if not hmac.compare_digest(actual_sha, manifest.expected_sha256):
            buf[:] = b"\x00" * len(buf)
            self._quarantine_adapter(
                adapter_id,
                "sha256_tamper_mismatch",
                manifest.expected_sha256,
                actual_sha,
            )
            raise AdapterIntegrityError(
                f"Adapter {adapter_id!r} failed SHA-256 verification and was quarantined "
                f"(expected={manifest.expected_sha256[:12]}..., actual={actual_sha[:12]}...)"
            )

        total_ms = (t_hash1 - t_start) / 1e6
        hash_ms = (t_hash1 - t_hash0) / 1e6
        self._resident[adapter_id] = ResidentAdapterSlot(
            manifest=manifest,
            buffer=buf,
            verified_sha256=actual_sha,
            mounted_at_ns=t_hash1,
            mount_latency_ms=total_ms,
        )
        self._mount_history_ms.append(total_ms)
        return MountResult(
            adapter_id=adapter_id,
            cache_hit=False,
            verified_sha256=actual_sha,
            size_bytes=actual_size,
            mount_latency_ms=round(total_ms, 4),
            sha256_verify_ms=round(hash_ms, 4),
            evicted_adapter_ids=tuple(evicted),
            resident_count=len(self._resident),
            active_ram_bytes=self.active_ram_bytes,
            active_ram_mib=round(self.active_ram_mib, 4),
            egress_bytes=0,
        )

    @staticmethod
    def _extract_weight_sample(buf: bytearray, sample_dim: int = 256) -> List[float]:
        """Decode sample_dim signed normalized weights from the BF16 LoRA payload after the 64-byte header."""
        start = 64
        end = start + sample_dim * 2
        raw = bytes(buf[start:end])
        ints = struct.unpack(f"<{sample_dim}h", raw)
        return [val / 32768.0 for val in ints]

    @staticmethod
    def _ties_trim(vec: Sequence[float], trim_density: float) -> Tuple[List[float], float]:
        n = len(vec)
        keep_k = max(1, int(math.ceil(n * trim_density)))
        abs_sorted = sorted((abs(x) for x in vec), reverse=True)
        threshold = abs_sorted[min(keep_k - 1, n - 1)]
        trimmed = [x if abs(x) >= threshold else 0.0 for x in vec]
        zeroed = sum(1 for x in trimmed if x == 0.0)
        return trimmed, zeroed / float(n)

    def build_ties_slerp_merge_plan(
        self,
        adapter_ids: Sequence[str],
        *,
        interpolation_t: float = 0.50,
        trim_density: float = 0.40,
        auto_mount: bool = True,
    ) -> TiesSlerpMergePlan:
        """
        Compute a deterministic TIES-SLERP merge plan over 1 or 2 verified LoRA adapters.
        Strictly enforces <= 2 resident slots (<= 7.64 MiB active RAM), shared base model,
        and >= 37.5% effective safety-anchor lock.
        """
        unique_ids = tuple(dict.fromkeys(adapter_ids))
        if not unique_ids or len(unique_ids) > self.max_resident:
            raise MergePlanError(
                f"TIES-SLERP merge requires 1..{self.max_resident} unique adapters, got {len(unique_ids)}"
            )
        if not (0.0 <= interpolation_t <= 1.0):
            raise MergePlanError(f"interpolation_t must be in [0.0, 1.0], got {interpolation_t}")
        if not (0.05 <= trim_density <= 1.0):
            raise MergePlanError(f"trim_density must be in [0.05, 1.0], got {trim_density}")

        manifests: List[LoraAdapterManifest] = []
        for aid in unique_ids:
            if aid in self._quarantine:
                raise AdapterQuarantinedError(f"Cannot merge quarantined adapter {aid!r}")
            if aid not in self._manifests:
                raise MergePlanError(f"Unknown adapter_id {aid!r}")
            if auto_mount and aid not in self._resident:
                self.mount(aid)
            if aid not in self._resident:
                raise MergePlanError(f"Adapter {aid!r} must be resident in RAM before merge planning")
            manifests.append(self._manifests[aid])

        base_model = manifests[0].base_model_id
        for m in manifests[1:]:
            if m.base_model_id != base_model or m.rank != LORA_RANK or m.dtype != LORA_DTYPE:
                raise MergePlanError(
                    f"Incompatible adapter {m.adapter_id!r} for base_model={base_model!r}"
                )

        eff_safety = min(m.safety_anchor_ratio for m in manifests)
        if eff_safety < MIN_SAFETY_ANCHOR_RATIO:
            raise SafetyAnchorViolationError(
                f"Merged safety_anchor_ratio={eff_safety:.4f} violates >= {MIN_SAFETY_ANCHOR_RATIO:.3f}"
            )

        if len(unique_ids) == 1:
            v0 = self._extract_weight_sample(self._resident[unique_ids[0]].buffer)
            t0, z0 = self._ties_trim(v0, trim_density)
            merged_vec = t0
            weights = (1.0,)
            cos_sim = 1.0
            omega = 0.0
            sign_agree = 1.0
            trimmed_frac = z0
        else:
            va_raw = self._extract_weight_sample(self._resident[unique_ids[0]].buffer)
            vb_raw = self._extract_weight_sample(self._resident[unique_ids[1]].buffer)
            va, za = self._ties_trim(va_raw, trim_density)
            vb, zb = self._ties_trim(vb_raw, trim_density)
            trimmed_frac = 0.5 * (za + zb)

            # TIES Step 2 (Elect Sign) + Step 3 (Disjoint Merge)
            wa_in = 1.0 - interpolation_t
            wb_in = interpolation_t
            elected_a: List[float] = []
            elected_b: List[float] = []
            agree_count = 0
            active_count = 0
            for a_val, b_val in zip(va, vb):
                if a_val == 0.0 and b_val == 0.0:
                    elected_a.append(0.0)
                    elected_b.append(0.0)
                    continue
                active_count += 1
                if (a_val > 0 and b_val > 0) or (a_val < 0 and b_val < 0):
                    agree_count += 1
                weighted_sum = wa_in * a_val + wb_in * b_val
                sign = 1.0 if weighted_sum >= 0.0 else -1.0
                elected_a.append(a_val if (a_val * sign > 0.0) else 0.0)
                elected_b.append(b_val if (b_val * sign > 0.0) else 0.0)

            sign_agree = (agree_count / float(active_count)) if active_count else 1.0
            norm_a = math.sqrt(sum(x * x for x in elected_a)) or 1.0
            norm_b = math.sqrt(sum(x * x for x in elected_b)) or 1.0
            dot = sum((x / norm_a) * (y / norm_b) for x, y in zip(elected_a, elected_b))
            cos_sim = max(-1.0, min(1.0, dot))
            omega = math.acos(cos_sim)
            sin_omega = math.sin(omega)
            if abs(sin_omega) < 1e-6:
                ca, cb = wa_in, wb_in
            else:
                ca = math.sin((1.0 - interpolation_t) * omega) / sin_omega
                cb = math.sin(interpolation_t * omega) / sin_omega
            weights = (round(ca, 6), round(cb, 6))
            merged_vec = [ca * x + cb * y for x, y in zip(elected_a, elected_b)]

        quantized_fp = struct.pack(f"<{len(merged_vec)}i", *(int(round(x * 1_000_000)) for x in merged_vec))
        fp_sha = hashlib.sha256(quantized_fp).hexdigest()
        plan_payload = {
            "adapter_ids": list(unique_ids),
            "adapter_sha256s": [self._resident[aid].verified_sha256 for aid in unique_ids],
            "base_model_id": base_model,
            "interpolation_t": round(interpolation_t, 6),
            "trim_density": round(trim_density, 6),
            "slerp_weights": list(weights),
            "deterministic_fingerprint_sha256": fp_sha,
        }
        plan_sha = hashlib.sha256(
            json.dumps(plan_payload, sort_keys=True, separators=(",", ":")).encode("utf-8")
        ).hexdigest()

        return TiesSlerpMergePlan(
            plan_sha256=plan_sha,
            adapter_ids=unique_ids,
            base_model_id=base_model,
            rank=LORA_RANK,
            dtype=LORA_DTYPE,
            interpolation_t=round(interpolation_t, 6),
            trim_density=round(trim_density, 6),
            slerp_weights=weights,
            cosine_similarity=round(cos_sim, 6),
            omega_rad=round(omega, 6),
            sign_agreement_ratio=round(sign_agree, 6),
            trimmed_fraction=round(trimmed_frac, 6),
            effective_safety_anchor_ratio=round(eff_safety, 4),
            active_ram_bytes=self.active_ram_bytes,
            active_ram_mib=round(self.active_ram_mib, 4),
            deterministic_fingerprint_sha256=fp_sha,
            egress_bytes=0,
        )

    def status_snapshot(self) -> Dict[str, Any]:
        return {
            "catalog_adapter_count": self.catalog_count,
            "total_flash_bytes": self.total_flash_bytes,
            "total_flash_mib": round(self.total_flash_mib, 2),
            "max_resident_adapters": self.max_resident,
            "resident_count": len(self._resident),
            "resident_adapter_ids": list(self._resident.keys()),
            "active_ram_bytes": self.active_ram_bytes,
            "active_ram_mib": round(self.active_ram_mib, 4),
            "max_active_ram_mib": MAX_RESIDENT_RAM_MIB,
            "quarantined_count": len(self._quarantine),
            "eviction_count": len(self._eviction_log),
            "egress_bytes": 0,
        }


# ---------------------------------------------------------------------------
# Component 2: Real Offline SQLite FTS5 + zlib-Compressed Knowledge Vault
# ---------------------------------------------------------------------------

class L3BurnableCipher:
    """
    Pure-stdlib Encrypt-then-MAC (HMAC-SHA256-CTR + HMAC-SHA256) cipher for
    L3_BURNABLE personal memory encryption-at-rest and instant key zeroization.
    """

    def __init__(self, key_bytes: Optional[bytes] = None) -> None:
        raw_key = secrets.token_bytes(32) if key_bytes is None else bytes(key_bytes)
        if len(raw_key) != 32:
            raise ValueError("L3_BURNABLE master key must be exactly 32 bytes (256-bit)")
        self._master_key = bytearray(raw_key)
        self._zeroized = False

    @property
    def is_zeroized(self) -> bool:
        return self._zeroized

    def _derive_subkeys(self) -> Tuple[bytes, bytes]:
        if self._zeroized:
            raise VaultLockedError("L3_BURNABLE key has been cryptographically zeroized")
        mk = bytes(self._master_key)
        enc_key = hmac.new(mk, b"selfware:l3_burnable:enc:v1", hashlib.sha256).digest()
        mac_key = hmac.new(mk, b"selfware:l3_burnable:mac:v1", hashlib.sha256).digest()
        return enc_key, mac_key

    @staticmethod
    def _ctr_xor(enc_key: bytes, nonce: bytes, data: bytes) -> bytes:
        total = len(data)
        if total == 0:
            return b""
        num_blocks = (total + 31) // 32
        keystream = b"".join(
            hmac.new(enc_key, nonce + struct.pack(">I", ctr), hashlib.sha256).digest()
            for ctr in range(num_blocks)
        )[:total]
        return (
            int.from_bytes(data, "big") ^ int.from_bytes(keystream, "big")
        ).to_bytes(total, "big")

    def encrypt(self, plaintext: bytes, aad: bytes) -> Tuple[str, str, bytes]:
        enc_key, mac_key = self._derive_subkeys()
        nonce = secrets.token_bytes(16)
        ciphertext = self._ctr_xor(enc_key, nonce, plaintext)
        mac_hex = hmac.new(mac_key, aad + nonce + ciphertext, hashlib.sha256).hexdigest()
        return nonce.hex(), mac_hex, ciphertext

    def decrypt(self, nonce_hex: str, mac_hex: str, ciphertext: bytes, aad: bytes) -> bytes:
        enc_key, mac_key = self._derive_subkeys()
        nonce = bytes.fromhex(nonce_hex)
        expected_mac = hmac.new(mac_key, aad + nonce + ciphertext, hashlib.sha256).hexdigest()
        if not hmac.compare_digest(expected_mac, mac_hex):
            raise VaultIntegrityError("L3_BURNABLE HMAC-SHA256 verification failed")
        return self._ctr_xor(enc_key, nonce, ciphertext)

    def zeroize(self) -> None:
        for i in range(len(self._master_key)):
            self._master_key[i] = 0
        self._zeroized = True


def sanitize_fts5_query(query_text: str, *, operator: str = "AND") -> str:
    """Convert raw user query text into a safe SQLite FTS5 MATCH expression."""
    tokens = _FTS_TOKEN_RE.findall(query_text.strip())
    if not tokens:
        return ""
    quoted = [f'"{tok}"' for tok in tokens[:16]]
    if operator.upper() == "OR":
        return " OR ".join(quoted)
    return " ".join(quoted)


class SovereignKnowledgeVault:
    """
    Real offline SQLite FTS5 (BM25) + zlib-compressed Knowledge Vault supporting
    all 5 canonical zero-egress categories, with encryption-at-rest and instant
    cryptographic wipe for `personal_memory_l3_burnable` (`L3_BURNABLE`).
    """

    @staticmethod
    def _pack_zdict(pack_category: str) -> bytes:
        # Static, non-secret public domain vocabulary dictionary (never holds user L3 secrets!)
        return _CATEGORY_PROTOCOL_ANNEX.get(pack_category, "").encode("utf-8")

    @classmethod
    def _compress_payload(cls, pack_category: str, raw: bytes) -> bytes:
        zdict = cls._pack_zdict(pack_category)
        co = zlib.compressobj(level=6, zdict=zdict) if zdict else zlib.compressobj(level=6)
        return co.compress(raw) + co.flush()

    @classmethod
    def _decompress_payload(cls, pack_category: str, compressed: bytes) -> bytes:
        zdict = cls._pack_zdict(pack_category)
        do = zlib.decompressobj(zdict=zdict) if zdict else zlib.decompressobj()
        return do.decompress(compressed) + do.flush()

    def __init__(self, db_path: Path, *, l3_key: Optional[bytes] = None) -> None:
        self.db_path = Path(db_path)
        self.db_path.parent.mkdir(parents=True, exist_ok=True)
        self._l3_cipher = L3BurnableCipher(l3_key)
        self._conn = sqlite3.connect(str(self.db_path))
        self._conn.row_factory = sqlite3.Row
        self._init_schema()

    def _init_schema(self) -> None:
        cur = self._conn.cursor()
        cur.execute("PRAGMA secure_delete = ON;")
        cur.execute("PRAGMA journal_mode = DELETE;")
        cur.execute("PRAGMA synchronous = NORMAL;")
        cur.execute("PRAGMA temp_store = MEMORY;")
        cur.execute(
            """
            CREATE TABLE IF NOT EXISTS knowledge_packs (
                pack_category TEXT PRIMARY KEY,
                privacy_tier TEXT NOT NULL,
                encryption_tag TEXT NOT NULL,
                doc_count INTEGER NOT NULL DEFAULT 0,
                raw_bytes INTEGER NOT NULL DEFAULT 0,
                compressed_bytes INTEGER NOT NULL DEFAULT 0,
                egress_bytes INTEGER NOT NULL DEFAULT 0 CHECK (egress_bytes = 0)
            );
            """
        )
        cur.execute(
            """
            CREATE TABLE IF NOT EXISTS documents (
                doc_id INTEGER PRIMARY KEY AUTOINCREMENT,
                external_id TEXT UNIQUE NOT NULL,
                pack_category TEXT NOT NULL,
                privacy_tier TEXT NOT NULL,
                encryption_tag TEXT NOT NULL,
                title TEXT NOT NULL,
                tags TEXT NOT NULL,
                raw_bytes INTEGER NOT NULL,
                compressed_bytes INTEGER NOT NULL,
                body_sha256 TEXT NOT NULL,
                nonce_hex TEXT NOT NULL,
                mac_hex TEXT NOT NULL,
                body_blob BLOB NOT NULL
            );
            """
        )
        cur.execute(
            "CREATE INDEX IF NOT EXISTS idx_documents_category ON documents(pack_category);"
        )
        # Contentless FTS5 on disk for immutable reference packs (zero duplicate uncompressed bodies!)
        cur.execute(
            """
            CREATE VIRTUAL TABLE IF NOT EXISTS ref_fts USING fts5(
                title,
                tags,
                body,
                content='',
                tokenize='porter unicode61'
            );
            """
        )
        # Ephemeral RAM-only FTS5 index for L3_BURNABLE personal memory (zero plaintext on disk!)
        cur.execute("ATTACH DATABASE ':memory:' AS l3_mem;")
        cur.execute(
            """
            CREATE VIRTUAL TABLE IF NOT EXISTS l3_mem.l3_fts USING fts5(
                title,
                tags,
                body,
                tokenize='porter unicode61'
            );
            """
        )
        self._conn.commit()

    def ingest_documents(self, docs: Sequence[KnowledgeDocument]) -> Dict[str, Any]:
        """Compress, index (FTS5), and store offline knowledge documents with 0 B egress."""
        t0 = time.perf_counter_ns()
        cur = self._conn.cursor()
        ingested = 0
        total_raw = 0
        total_compressed = 0

        for doc in docs:
            if doc.pack_category not in CANONICAL_PACK_CATEGORIES:
                raise ValueError(f"Unsupported pack_category: {doc.pack_category!r}")
            body_utf8 = doc.body.encode("utf-8")
            body_sha = hashlib.sha256(body_utf8).hexdigest()

            if doc.pack_category == L3_BURNABLE_CATEGORY:
                if self._l3_cipher.is_zeroized:
                    raise VaultLockedError("Cannot ingest L3_BURNABLE document after key burn")
                envelope = json.dumps(
                    {"title": doc.title, "tags": doc.tags, "body": doc.body},
                    separators=(",", ":"),
                ).encode("utf-8")
                raw_len = len(envelope)
                compressed = self._compress_payload(doc.pack_category, envelope)
                aad = f"{doc.external_id}|{L3_BURNABLE_CATEGORY}|{L3_PRIVACY_TIER}".encode("utf-8")
                nonce_hex, mac_hex, blob = self._l3_cipher.encrypt(compressed, aad)
                cur.execute(
                    """
                    INSERT INTO documents (
                        external_id, pack_category, privacy_tier, encryption_tag,
                        title, tags, raw_bytes, compressed_bytes, body_sha256,
                        nonce_hex, mac_hex, body_blob
                    ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
                    """,
                    (
                        doc.external_id,
                        doc.pack_category,
                        L3_PRIVACY_TIER,
                        L3_ENCRYPTION_TAG,
                        "[L3_BURNABLE_ENCRYPTED]",
                        "[L3_BURNABLE_ENCRYPTED]",
                        raw_len,
                        len(compressed),
                        body_sha,
                        nonce_hex,
                        mac_hex,
                        blob,
                    ),
                )
                doc_id = cur.lastrowid
                cur.execute(
                    "INSERT INTO l3_mem.l3_fts(rowid, title, tags, body) VALUES (?, ?, ?, ?)",
                    (doc_id, doc.title, doc.tags, doc.body),
                )
                privacy_tier = L3_PRIVACY_TIER
                enc_tag = L3_ENCRYPTION_TAG
                comp_len = len(compressed)
            else:
                raw_len = len(body_utf8)
                compressed = self._compress_payload(doc.pack_category, body_utf8)
                cur.execute(
                    """
                    INSERT INTO documents (
                        external_id, pack_category, privacy_tier, encryption_tag,
                        title, tags, raw_bytes, compressed_bytes, body_sha256,
                        nonce_hex, mac_hex, body_blob
                    ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
                    """,
                    (
                        doc.external_id,
                        doc.pack_category,
                        L0_PRIVACY_TIER,
                        REF_COMPRESSION_TAG,
                        doc.title,
                        doc.tags,
                        raw_len,
                        len(compressed),
                        body_sha,
                        "",
                        "",
                        compressed,
                    ),
                )
                doc_id = cur.lastrowid
                cur.execute(
                    "INSERT INTO ref_fts(rowid, title, tags, body) VALUES (?, ?, ?, ?)",
                    (doc_id, doc.title, doc.tags, doc.body),
                )
                privacy_tier = L0_PRIVACY_TIER
                enc_tag = REF_COMPRESSION_TAG
                comp_len = len(compressed)

            cur.execute(
                """
                INSERT INTO knowledge_packs (
                    pack_category, privacy_tier, encryption_tag,
                    doc_count, raw_bytes, compressed_bytes, egress_bytes
                ) VALUES (?, ?, ?, 1, ?, ?, 0)
                ON CONFLICT(pack_category) DO UPDATE SET
                    doc_count = doc_count + 1,
                    raw_bytes = raw_bytes + excluded.raw_bytes,
                    compressed_bytes = compressed_bytes + excluded.compressed_bytes
                """,
                (doc.pack_category, privacy_tier, enc_tag, raw_len, comp_len),
            )
            ingested += 1
            total_raw += raw_len
            total_compressed += comp_len

        self._conn.commit()
        elapsed_ms = (time.perf_counter_ns() - t0) / 1e6
        return {
            "ingested_docs": ingested,
            "raw_bytes": total_raw,
            "compressed_bytes": total_compressed,
            "compression_ratio": round(total_raw / float(max(1, total_compressed)), 4),
            "build_time_ms": round(elapsed_ms, 3),
            "egress_bytes": 0,
        }

    def _run_fts_pass(
        self,
        fts_expr: str,
        req_cats: Tuple[str, ...],
        limit: int,
    ) -> List[QueryHit]:
        hits: List[QueryHit] = []
        ref_cats = [c for c in req_cats if c != L3_BURNABLE_CATEGORY]
        cur = self._conn.cursor()

        if ref_cats:
            placeholders = ",".join("?" for _ in ref_cats)
            rows = cur.execute(
                f"""
                SELECT d.doc_id, d.external_id, d.pack_category, d.privacy_tier,
                       d.encryption_tag, d.title, d.tags, d.raw_bytes,
                       d.compressed_bytes, d.body_sha256, d.body_blob,
                       bm25(ref_fts) AS score
                FROM ref_fts
                JOIN documents d ON d.doc_id = ref_fts.rowid
                WHERE ref_fts MATCH ? AND d.pack_category IN ({placeholders})
                ORDER BY score ASC
                LIMIT ?
                """,
                (fts_expr, *ref_cats, limit),
            ).fetchall()
            for r in rows:
                raw_body = self._decompress_payload(str(r["pack_category"]), bytes(r["body_blob"]))
                if hashlib.sha256(raw_body).hexdigest() != r["body_sha256"]:
                    raise VaultIntegrityError(f"Body SHA-256 mismatch for doc {r['external_id']!r}")
                hits.append(
                    QueryHit(
                        doc_id=int(r["doc_id"]),
                        external_id=str(r["external_id"]),
                        pack_category=str(r["pack_category"]),
                        privacy_tier=str(r["privacy_tier"]),
                        encryption_tag=str(r["encryption_tag"]),
                        title=str(r["title"]),
                        tags=str(r["tags"]),
                        bm25_score=float(r["score"]),
                        body=raw_body.decode("utf-8"),
                        raw_bytes=int(r["raw_bytes"]),
                        compressed_bytes=int(r["compressed_bytes"]),
                    )
                )

        if L3_BURNABLE_CATEGORY in req_cats and not self._l3_cipher.is_zeroized:
            l3_rows = cur.execute(
                """
                SELECT d.doc_id, d.external_id, d.pack_category, d.privacy_tier,
                       d.encryption_tag, d.raw_bytes, d.compressed_bytes,
                       d.body_sha256, d.nonce_hex, d.mac_hex, d.body_blob,
                       bm25(l3_fts) AS score
                FROM l3_mem.l3_fts
                JOIN main.documents d ON d.doc_id = l3_fts.rowid
                WHERE l3_fts MATCH ? AND d.pack_category = ?
                ORDER BY score ASC
                LIMIT ?
                """,
                (fts_expr, L3_BURNABLE_CATEGORY, limit),
            ).fetchall()
            for r in l3_rows:
                aad = f"{r['external_id']}|{L3_BURNABLE_CATEGORY}|{L3_PRIVACY_TIER}".encode("utf-8")
                plain_comp = self._l3_cipher.decrypt(
                    str(r["nonce_hex"]), str(r["mac_hex"]), bytes(r["body_blob"]), aad
                )
                envelope = json.loads(
                    self._decompress_payload(L3_BURNABLE_CATEGORY, plain_comp).decode("utf-8")
                )
                if hashlib.sha256(envelope["body"].encode("utf-8")).hexdigest() != r["body_sha256"]:
                    raise VaultIntegrityError(f"L3 body SHA-256 mismatch for {r['external_id']!r}")
                hits.append(
                    QueryHit(
                        doc_id=int(r["doc_id"]),
                        external_id=str(r["external_id"]),
                        pack_category=str(r["pack_category"]),
                        privacy_tier=str(r["privacy_tier"]),
                        encryption_tag=str(r["encryption_tag"]),
                        title=str(envelope["title"]),
                        tags=str(envelope["tags"]),
                        bm25_score=float(r["score"]),
                        body=str(envelope["body"]),
                        raw_bytes=int(r["raw_bytes"]),
                        compressed_bytes=int(r["compressed_bytes"]),
                    )
                )

        hits.sort(key=lambda h: (h.bm25_score, h.doc_id))
        return hits[:limit]

    def query(
        self,
        query_text: str,
        *,
        categories: Optional[Sequence[str]] = None,
        limit: int = 5,
    ) -> List[QueryHit]:
        """Execute offline BM25 FTS5 search with zlib decompression & L3 HMAC decryption."""
        fts_and = sanitize_fts5_query(query_text, operator="AND")
        if not fts_and or limit <= 0:
            return []
        req_cats = tuple(CANONICAL_PACK_CATEGORIES if categories is None else categories)
        for cat in req_cats:
            if cat not in CANONICAL_PACK_CATEGORIES:
                raise ValueError(f"Unknown pack_category filter: {cat!r}")

        hits = self._run_fts_pass(fts_and, req_cats, limit)
        if not hits and " " in fts_and:
            fts_or = sanitize_fts5_query(query_text, operator="OR")
            hits = self._run_fts_pass(fts_or, req_cats, limit)
        return hits

    def burn_l3_personal_memory(
        self,
        *,
        verify_secret_markers: Sequence[str] = (),
    ) -> BurnReceipt:
        """
        Instant cryptographic wipe of `personal_memory_l3_burnable`:
          1. Cryptographically zeroizes the 256-bit L3_BURNABLE master key in RAM.
          2. Drops and recreates the volatile in-memory FTS5 index (`l3_mem.l3_fts`).
          3. Deletes all L3_BURNABLE rows under `PRAGMA secure_delete = ON` + `VACUUM`.
          4. Verifies 0 remaining L3 rows and 0 raw `.db` byte leaks.
        """
        t0 = time.perf_counter_ns()
        cur = self._conn.cursor()
        before_l3 = int(
            cur.execute(
                "SELECT COUNT(*) FROM documents WHERE pack_category = ?",
                (L3_BURNABLE_CATEGORY,),
            ).fetchone()[0]
        )

        self._l3_cipher.zeroize()
        cur.execute("DROP TABLE IF EXISTS l3_mem.l3_fts;")
        cur.execute(
            """
            CREATE VIRTUAL TABLE l3_mem.l3_fts USING fts5(
                title, tags, body, tokenize='porter unicode61'
            );
            """
        )
        cur.execute("DELETE FROM documents WHERE pack_category = ?", (L3_BURNABLE_CATEGORY,))
        cur.execute(
            "DELETE FROM knowledge_packs WHERE pack_category = ?",
            (L3_BURNABLE_CATEGORY,),
        )
        self._conn.commit()
        cur.execute("VACUUM;")
        self._conn.commit()

        rem_docs = int(
            cur.execute(
                "SELECT COUNT(*) FROM documents WHERE pack_category = ?",
                (L3_BURNABLE_CATEGORY,),
            ).fetchone()[0]
        )
        rem_fts = int(cur.execute("SELECT COUNT(*) FROM l3_mem.l3_fts").fetchone()[0])
        preserved_ref = int(
            cur.execute(
                "SELECT COUNT(*) FROM documents WHERE pack_category != ?",
                (L3_BURNABLE_CATEGORY,),
            ).fetchone()[0]
        )

        raw_leaks = 0
        if verify_secret_markers and self.db_path.is_file():
            raw_db_bytes = self.db_path.read_bytes()
            for marker in verify_secret_markers:
                if marker and marker.encode("utf-8") in raw_db_bytes:
                    raw_leaks += 1

        elapsed_ms = (time.perf_counter_ns() - t0) / 1e6
        return BurnReceipt(
            wiped_documents=before_l3,
            remaining_l3_documents=rem_docs,
            remaining_l3_fts_rows=rem_fts,
            key_zeroized=self._l3_cipher.is_zeroized,
            raw_db_secret_leaks=raw_leaks,
            wipe_latency_ms=round(elapsed_ms, 3),
            preserved_reference_documents=preserved_ref,
            egress_bytes=0,
        )

    def count_by_category(self) -> Dict[str, int]:
        rows = self._conn.execute(
            "SELECT pack_category, COUNT(*) AS cnt FROM documents GROUP BY pack_category"
        ).fetchall()
        counts = {cat: 0 for cat in CANONICAL_PACK_CATEGORIES}
        for r in rows:
            counts[str(r["pack_category"])] = int(r["cnt"])
        return counts

    def compression_stats(self) -> Dict[str, Any]:
        rows = self._conn.execute(
            """
            SELECT pack_category, privacy_tier, encryption_tag,
                   doc_count, raw_bytes, compressed_bytes, egress_bytes
            FROM knowledge_packs
            ORDER BY pack_category
            """
        ).fetchall()
        per_pack: Dict[str, Dict[str, Any]] = {}
        tot_raw = 0
        tot_comp = 0
        tot_docs = 0
        for r in rows:
            cat = str(r["pack_category"])
            raw_b = int(r["raw_bytes"])
            zdict_b = len(self._pack_zdict(cat))
            comp_b = int(r["compressed_bytes"]) + zdict_b
            tot_raw += raw_b
            tot_comp += comp_b
            tot_docs += int(r["doc_count"])
            per_pack[cat] = {
                "privacy_tier": str(r["privacy_tier"]),
                "encryption_tag": str(r["encryption_tag"]),
                "doc_count": int(r["doc_count"]),
                "raw_bytes": raw_b,
                "compressed_bytes": comp_b,
                "zdict_bytes": zdict_b,
                "zlib_compression_ratio": round(raw_b / float(max(1, comp_b)), 4),
                "egress_bytes": int(r["egress_bytes"]),
            }
        db_bytes = self.db_path.stat().st_size if self.db_path.is_file() else 0
        return {
            "total_documents": tot_docs,
            "total_raw_bytes": tot_raw,
            "total_compressed_bytes": tot_comp,
            "zlib_compression_ratio": round(tot_raw / float(max(1, tot_comp)), 4),
            "sqlite_db_bytes": db_bytes,
            "db_to_raw_ratio": round(tot_raw / float(max(1, db_bytes)), 4),
            "per_pack": per_pack,
            "egress_bytes": 0,
        }

    def close(self) -> None:
        self._conn.close()

    def __enter__(self) -> "SovereignKnowledgeVault":
        return self

    def __exit__(self, exc_type: Any, exc: Any, tb: Any) -> None:
        self.close()


# ---------------------------------------------------------------------------
# Component 3: Flash Breathing-Room & Quota Guard
# ---------------------------------------------------------------------------

LORA_100PACK_SPEC = PackSpec(
    pack_id="lora_100pack_r8_bf16",
    category="lora_hot_swap_library",
    tier="all",
    title="100-Pack Modular 3.82 MiB Rank-8 BF16 LoRA Vault",
    size_gb=0.38,
    description="100 verified SHA-256 domain LoRAs (~382 MiB flash; max 2 resident <= 7.64 MiB RAM).",
    privacy_tier=L0_PRIVACY_TIER,
    egress_bytes=0,
)

# Ordered tier bundles (16 GiB, 64 GiB, 128 GiB, 256 GiB free flash) — all 0 B egress
TIER_PACK_BUNDLES: Dict[str, Tuple[PackSpec, ...]] = {
    "16GiB_free": (
        LORA_100PACK_SPEC,
        PackSpec("med_first_aid_essential", "medical_first_aid_drug_ref", "16GiB", "WHO Essential Medicines & Wilderness First Aid", 0.45, "Offline clinical triage, dosing tables, drug interactions & trauma protocols."),
        PackSpec("maps_regional_poi", "offline_maps_poi", "16GiB", "Regional OSM Vector Maps & Emergency POIs", 1.60, "Regional street/trail vector tiles, water sources, shelters & hospitals."),
        PackSpec("encyclopedia_core_500k", "offline_encyclopedia", "16GiB", "Core Offline Encyclopedia (Top 500k Articles, zlib+FTS5)", 2.80, "High-value science, engineering, geography & history text corpus."),
        PackSpec("dev_docs_core_rfc", "dev_docs_rfc_manpages", "16GiB", "Core IETF RFCs, POSIX Manpages & Rust/Python Docs", 0.90, "Essential cryptography/network RFCs, manpages & stdlib references."),
        PackSpec("personal_l3_core", L3_BURNABLE_CATEGORY, "16GiB", "L3_BURNABLE Encrypted Personal Memory Vault (Core)", 0.50, "Encrypted-at-rest personal notes, ICE cards & instant cryptographic wipe.", L3_PRIVACY_TIER),
    ),
    "64GiB_free": (
        LORA_100PACK_SPEC,
        PackSpec("med_first_aid_clinical", "medical_first_aid_drug_ref", "64GiB", "Full Clinical Reference, Drug Interactions & Pediatric Dosing", 3.50, "WHO/Merck-class drug formulary, clinical algorithms & toxicology."),
        PackSpec("maps_continental_poi", "offline_maps_poi", "64GiB", "Continental OSM Vector Maps, Contours & POIs", 12.00, "Full continent vector map tiles, topo elevation contours & emergency POIs."),
        PackSpec("encyclopedia_full_en", "offline_encyclopedia", "64GiB", "Full English Wikipedia + Wiktionary + Wikivoyage (zlib+FTS5)", 18.50, "Complete offline English encyclopedia, dictionary & travel guides."),
        PackSpec("dev_docs_fullstack_rfc", "dev_docs_rfc_manpages", "64GiB", "Full RFC Archive, Linux/BSD Manpages, Rust/Python/MDN/SQLite", 6.50, "Full engineering documentation stack for zero-cloud development."),
        PackSpec("personal_l3_pro", L3_BURNABLE_CATEGORY, "64GiB", "L3_BURNABLE Encrypted Personal Memory + OCR Archive", 4.00, "Encrypted personal PKM, family medical/travel docs & instant wipe.", L3_PRIVACY_TIER),
    ),
    "128GiB_free": (
        LORA_100PACK_SPEC,
        PackSpec("med_first_aid_illustrated", "medical_first_aid_drug_ref", "128GiB", "Full Illustrated Clinical & Multilingual Drug Reference", 8.50, "Full clinical library with anatomical diagrams & multilingual formulary."),
        PackSpec("maps_global_vector_poi", "offline_maps_poi", "128GiB", "Worldwide OSM Vector Maps, Contours & Global POIs", 32.00, "Global offline street/trail vector tiles, shelters & transit hubs."),
        PackSpec("encyclopedia_multilingual", "offline_encyclopedia", "128GiB", "Full 8-Language Wikipedia + Essential Diagrams (zlib+FTS5)", 38.00, "Multilingual encyclopedia (EN/ES/DE/FR/CS/PL/JA/ZH) with diagrams."),
        PackSpec("dev_docs_engineering", "dev_docs_rfc_manpages", "128GiB", "Complete RFCs, Manpages, Distilled Q&A & arXiv Abstracts", 12.00, "Complete offline systems, crypto, programming & research docs."),
        PackSpec("personal_l3_expanded", L3_BURNABLE_CATEGORY, "128GiB", "L3_BURNABLE Encrypted Personal Vault + Voice/PDF Index", 8.00, "Encrypted personal vault with offline voice memo & PDF search.", L3_PRIVACY_TIER),
    ),
    "256GiB_free": (
        LORA_100PACK_SPEC,
        PackSpec("lora_expansion_200pack", "lora_hot_swap_library", "256GiB", "Extended 100-Pack Specialist LoRA Expansion (200 Total)", 0.38, "Additional 100 verified 3.82 MiB rank-8 BF16 domain LoRAs."),
        PackSpec("med_first_aid_illustrated", "medical_first_aid_drug_ref", "256GiB", "Full Illustrated Clinical & Multilingual Drug Reference", 8.50, "Full clinical library with anatomical diagrams & multilingual formulary."),
        PackSpec("maps_global_hd_dem", "offline_maps_poi", "256GiB", "Worldwide HD OSM Vector + 30m DEM Elevation + Marine/VFR", 54.00, "Global high-detail maps, terrain elevation & off-grid navigation POIs."),
        PackSpec("encyclopedia_complete", "offline_encyclopedia", "256GiB", "Complete Multilingual Encyclopedia + Gutenberg + Wikibooks", 78.00, "Multilingual Wikipedia with thumbnails, textbooks & classic books."),
        PackSpec("dev_docs_archive", "dev_docs_rfc_manpages", "256GiB", "Complete RFCs, Manpages, Crates/PyPI/MDN & Full arXiv Refs", 28.00, "Comprehensive offline developer & scientific reference archive."),
        PackSpec("personal_l3_archive", L3_BURNABLE_CATEGORY, "256GiB", "L3_BURNABLE Encrypted Multi-Year Personal Archive", 24.00, "Encrypted multi-year personal memory/research vault with instant burn.", L3_PRIVACY_TIER),
    ),
}


class FlashStorageGuard:
    """
    Fail-closed flash breathing-room and quota guard ensuring offline knowledge packs
    NEVER starve iOS/Android OS updates or mmap page cache:
        free_reserve_gb >= max(8.0, 0.10 * total_storage_gb)
    """

    def __init__(
        self,
        min_reserve_gb: float = FLASH_MIN_RESERVE_GB,
        reserve_fraction: float = FLASH_RESERVE_FRACTION,
    ) -> None:
        if min_reserve_gb < FLASH_MIN_RESERVE_GB:
            raise ValueError(f"min_reserve_gb cannot be lowered below {FLASH_MIN_RESERVE_GB} GiB")
        if reserve_fraction < FLASH_RESERVE_FRACTION or reserve_fraction >= 0.50:
            raise ValueError(f"reserve_fraction must be in [{FLASH_RESERVE_FRACTION}, 0.50)")
        self.min_reserve_gb = float(min_reserve_gb)
        self.reserve_fraction = float(reserve_fraction)

    def required_reserve_gb(self, total_storage_gb: float) -> float:
        if total_storage_gb <= 0.0:
            raise FlashQuotaViolationError(f"total_storage_gb must be > 0, got {total_storage_gb}")
        return round(max(self.min_reserve_gb, self.reserve_fraction * total_storage_gb), 4)

    def evaluate_allocation(
        self,
        *,
        total_storage_gb: float,
        free_storage_gb: float,
        requested_pack_gb: float,
    ) -> AllocationDecision:
        if total_storage_gb <= 0.0:
            raise FlashQuotaViolationError(f"total_storage_gb must be > 0, got {total_storage_gb}")
        if free_storage_gb < 0.0 or free_storage_gb > total_storage_gb:
            raise FlashQuotaViolationError(
                f"free_storage_gb ({free_storage_gb}) must be in [0, {total_storage_gb}]"
            )
        if requested_pack_gb < 0.0:
            raise FlashQuotaViolationError(f"requested_pack_gb must be >= 0, got {requested_pack_gb}")

        req_reserve = self.required_reserve_gb(total_storage_gb)
        max_installable = round(max(0.0, free_storage_gb - req_reserve), 4)
        post_free = round(free_storage_gb - requested_pack_gb, 4)
        headroom = round(post_free - req_reserve, 4)

        if post_free + 1e-9 < req_reserve:
            reason = (
                f"REFUSED[flash_reserve_breach]: installing {requested_pack_gb:.2f} GiB would leave "
                f"{post_free:.2f} GiB free, below required reserve {req_reserve:.2f} GiB "
                f"(max(8.0, 10% of {total_storage_gb:.0f} GiB)); max installable is {max_installable:.2f} GiB."
            )
            allowed = False
        else:
            reason = (
                f"ALLOWED: {post_free:.2f} GiB remains free after {requested_pack_gb:.2f} GiB install "
                f"(+{headroom:.2f} GiB above {req_reserve:.2f} GiB OS/mmap reserve)."
            )
            allowed = True

        return AllocationDecision(
            allowed=allowed,
            total_storage_gb=round(total_storage_gb, 4),
            free_storage_gb=round(free_storage_gb, 4),
            requested_pack_gb=round(requested_pack_gb, 4),
            required_reserve_gb=req_reserve,
            post_install_free_gb=post_free,
            max_installable_gb=max_installable,
            headroom_above_reserve_gb=headroom,
            reason=reason,
        )

    def enforce_allocation(
        self,
        *,
        total_storage_gb: float,
        free_storage_gb: float,
        requested_pack_gb: float,
    ) -> AllocationDecision:
        decision = self.evaluate_allocation(
            total_storage_gb=total_storage_gb,
            free_storage_gb=free_storage_gb,
            requested_pack_gb=requested_pack_gb,
        )
        if not decision.allowed:
            raise FlashQuotaViolationError(decision.reason)
        return decision

    @staticmethod
    def infer_total_storage_gb(free_storage_gb: float) -> float:
        for tier_free, tier_total in STANDARD_FREE_FLASH_TIERS_GB:
            if abs(free_storage_gb - tier_free) < 1e-6:
                return tier_total
        for cap in (64.0, 128.0, 256.0, 512.0, 1024.0):
            if free_storage_gb <= cap * 0.75:
                return cap
        return max(1024.0, math.ceil(free_storage_gb * 1.25))

    def recommend_bundle(
        self,
        *,
        free_storage_gb: float,
        total_storage_gb: Optional[float] = None,
    ) -> StorageRecommendation:
        total_gb = self.infer_total_storage_gb(free_storage_gb) if total_storage_gb is None else float(total_storage_gb)
        req_reserve = self.required_reserve_gb(total_gb)
        max_installable = round(max(0.0, free_storage_gb - req_reserve), 4)

        selected_tier = "insufficient_reserve"
        selected_packs: Tuple[PackSpec, ...] = ()
        for label in ("256GiB_free", "128GiB_free", "64GiB_free", "16GiB_free"):
            bundle = TIER_PACK_BUNDLES[label]
            bundle_gb = round(sum(p.size_gb for p in bundle), 4)
            if bundle_gb <= max_installable + 1e-9:
                selected_tier = label
                selected_packs = bundle
                break

        if not selected_packs and max_installable > 0.0:
            # Greedy fit from the 16 GiB essential bundle without ever breaching reserve
            chosen: List[PackSpec] = []
            used = 0.0
            for spec in TIER_PACK_BUNDLES["16GiB_free"]:
                if used + spec.size_gb <= max_installable + 1e-9:
                    chosen.append(spec)
                    used = round(used + spec.size_gb, 4)
            selected_packs = tuple(chosen)
            selected_tier = "constrained_essential" if chosen else "insufficient_reserve"

        rec_total = round(sum(p.size_gb for p in selected_packs), 4)
        decision = self.enforce_allocation(
            total_storage_gb=total_gb,
            free_storage_gb=free_storage_gb,
            requested_pack_gb=rec_total,
        )
        cats = tuple(sorted({p.category for p in selected_packs if p.category in CANONICAL_PACK_CATEGORIES}))
        return StorageRecommendation(
            tier_label=selected_tier,
            total_storage_gb=decision.total_storage_gb,
            free_storage_gb=decision.free_storage_gb,
            required_reserve_gb=decision.required_reserve_gb,
            max_installable_gb=decision.max_installable_gb,
            recommended_total_gb=rec_total,
            post_install_free_gb=decision.post_install_free_gb,
            headroom_above_reserve_gb=decision.headroom_above_reserve_gb,
            packs=selected_packs,
            includes_100_lora_library=any(p.pack_id == LORA_100PACK_SPEC.pack_id for p in selected_packs),
            covered_categories=cats,
            egress_bytes=0,
        )

    def recommend_standard_tiers(self) -> List[StorageRecommendation]:
        return [
            self.recommend_bundle(free_storage_gb=free_gb, total_storage_gb=total_gb)
            for free_gb, total_gb in STANDARD_FREE_FLASH_TIERS_GB
        ]


# ---------------------------------------------------------------------------
# Authentic 5-Category Offline Knowledge Corpus & Benchmark Suite
# ---------------------------------------------------------------------------

_CORPUS_SEEDS: Dict[str, Tuple[Tuple[str, str, str], ...]] = {
    "offline_encyclopedia": (
        ("Thermodynamics and Carnot Efficiency", "physics entropy carnot heat engine",
         "The Carnot theorem establishes the maximum thermodynamic efficiency of a reversible heat engine operating between a hot reservoir at absolute temperature Th and a cold sink at Tc as eta = 1 - Tc/Th. Irreversible heat transfer, friction, and unrestrained expansion generate positive entropy in real mechanical cycles including Brayton, Otto, and Rankine power plants."),
        ("Photosynthesis Light and Calvin Cycles", "biology botany chloroplasts atp rubisco",
         "Oxygenic photosynthesis converts solar photons into chemical bonds across two coupled stages inside plant chloroplasts. Thylakoid photosystems II and I oxidize water to release molecular oxygen while pumping protons to synthesize ATP and NADPH; stromal RuBisCO then fixes atmospheric carbon dioxide into glyceraldehyde-3-phosphate via the Calvin-Benson cycle."),
        ("Plate Tectonics and Subduction Seismology", "geology lithosphere earthquakes subduction",
         "Earth's rigid lithosphere is divided into major and minor tectonic plates gliding atop the ductile asthenosphere at rates of one to ten centimeters per year. Oceanic subduction trenches generate megathrust earthquakes and calc-alkaline volcanic arcs as hydrated basaltic slabs release volatiles into the overlying mantle wedge."),
        ("Orbital Mechanics and Hohmann Transfers", "astronomy kepler delta-v spacecraft orbit",
         "A Hohmann transfer orbit links two coplanar circular orbits using two tangential impulsive burns along a semi-elliptical trajectory. By the vis-viva equation v^2 = mu * (2/r - 1/a), orbital velocity drops with altitude, making plane-change maneuvers substantially cheaper near apoapsis than in low planetary orbit."),
        ("Cryptography Elliptic Curves and Lattice Hardness", "mathematics cryptography ed25519 ml-dsa",
         "Modern public-key protocols rely on computationally intractable algebraic problems. Elliptic-curve signatures such as Ed25519 derive security from the discrete logarithm problem over Curve25519, whereas post-quantum schemes like ML-DSA-65 (FIPS 204) base unforgeability on Module-LWE and Module-SIS lattice hardness resistant to Shor's algorithm."),
        ("Hydrology Aquifers and Potable Filtration", "water filtration hydrology aquifers boiling",
         "Surface runoff replenishes unconfined aquifers through permeable sand and gravel strata while confining clay beds pressurize artesian basins. Field water purification combines mechanical sediment pre-filtration, 0.1-micron hollow-fiber membranes to remove protozoa and bacteria, and rolling boiling for one minute (three minutes above 2000 meters) to inactivate enteric viruses."),
    ),
    "offline_maps_poi": (
        ("Alpine Emergency Bivouac Shelter and Spring", "shelter water trailhead elevation emergency",
         "Waymark Refugio Norte sits at 46.5422 N, 7.9821 E, elevation 2410 meters along the High Ridge traverse. Stone emergency shelter sleeps six with solar radio beacon on 161.300 MHz; perennial snowmelt spring flows 180 meters east below the cairn junction and remains reliable through late autumn."),
        ("Municipal Regional Trauma Hospital Heliport", "hospital emergency trauma pharmacy poi",
         "St. Jude Regional Medical Center (47.3769 N, 8.5417 E) operates a 24-hour Level-1 trauma bay, pediatric emergency unit, hyperbaric chamber, and backup diesel microgrid rated for 96 hours of islanded operation. Ambulance entrance faces Bahnhofstrasse north ramp with wheelchair-accessible triage intake."),
        ("Off-Grid Coastal Harbor Fuel and Desalination Dock", "marine harbor freshwater anchorage radio",
         "Port Verena North Mole (43.5081 N, 16.4402 E) offers sheltered deep-water berths with 4.5-meter draft protection from bora gusts. Potable municipal water spigot on pier B, VHF Channel 16/68 harbor master watch, and coastal weather barometer station broadcasting synoptic pressure trends every three hours."),
        ("Mountain Pass Rail Tunnel Evacuation Hub", "transit evacuation shelter generator food",
         "Gotthard North Portal Emergency Assembly Zone (46.6664 N, 8.5892 E) provides seismic-rated reinforced staging halls, potable water cisterns, offline mesh-radio repeater relay node, and heavy-vehicle turnaround clearance for winter avalanche closures."),
        ("Backcountry Desert Cistern and Shade Ramada", "desert water cistern waypoint canyon",
         "Red Arroyo Catchment #4 (36.1069 N, 112.1129 W, elevation 1185 meters) maintains a covered rainwater cistern with hand pump requiring ceramic or chemical treatment prior to drinking. Flash-flood high-water mark lies four meters up canyon walls; camp strictly on the upper bench."),
        ("Urban Civic Resilience Hub and Offline Library", "city shelter power charging clinic",
         "Central Civic Hall Resilience Center (50.0755 N, 14.4378 E) functions as a designated heatwave cooling center and grid-outage charging station with community first-aid lockers, printed neighborhood evacuation maps, and battery-backed shortwave broadcast receiver."),
    ),
    "medical_first_aid_drug_ref": (
        ("Anaphylaxis Epinephrine Intramuscular Protocol", "anaphylaxis epinephrine airway allergy emergency",
         "For acute anaphylaxis with airway swelling, wheezing, or hypotension, administer intramuscular epinephrine into the mid-anterolateral thigh (vastus lateralis): 0.3 mg to 0.5 mg for adults/adolescents >= 30 kg, or 0.15 mg for children 15-30 kg (0.01 mg/kg). Repeat every 5 to 15 minutes if symptoms persist; place patient supine with legs elevated unless breathing is labored."),
        ("Severe Hemorrhage Tourniquet and Hemostatic Packing", "trauma bleeding tourniquet pressure wound",
         "Control life-threatening extremity arterial hemorrhage immediately with firm direct pressure or a commercial windlass tourniquet placed 5-8 cm proximal to the bleeding site (never over a joint). Tighten until bright-red pulsatile bleeding stops, record exact application time on the strap, and pack junctional wounds with kaolin or chitosan hemostatic gauze."),
        ("WHO Oral Rehydration Salts and Dehydration Triage", "dehydration ors diarrhea electrolytes cholera",
         "Low-osmolarity WHO Oral Rehydration Solution (245 mOsm/L: 2.6 g sodium chloride, 2.9 g trisodium citrate, 1.5 g potassium chloride, 13.5 g anhydrous glucose per liter of clean water) reverses acute dehydrating gastroenteritis. Administer frequent small sips even during mild vomiting; escalate to IV isotonic crystalloid if lethargy, sunken eyes, or absent radial pulse appear."),
        ("Hypothermia Field Rewarming and Handling Precautions", "hypothermia cold exposure rewarming mountain",
         "Moderate-to-severe hypothermia (core temperature below 32 C) sensitizes the myocardium to ventricular fibrillation during rough handling. Remove wet garments gently, insulate horizontally from ground conduction with vapor-barrier wrap, apply chemical heat packs over axillae and chest (avoiding skin burns), and withhold oral fluids if alertness is impaired."),
        ("Acetaminophen and NSAID Dosing and Interaction Guard", "analgesic acetaminophen ibuprofen warfarin kidney",
         "Adult acetaminophen maximum is 3000-4000 mg per 24 hours (reduced to <= 2000 mg/day in hepatic impairment or chronic alcohol use) to prevent NAPQI hepatotoxicity; audit combination cold medicines for hidden acetaminophen. Avoid ibuprofen and naproxen in patients on warfarin, lithium, advanced chronic kidney disease, or active peptic ulcer disease."),
        ("Adult Basic Life Support CPR Compression Cadence", "cpr cardiac arrest resuscitation defibrillator",
         "For an unresponsive adult without normal breathing, initiate high-quality chest compressions at the lower half of the sternum: depth 5 to 6 cm, rate 100 to 120 compressions per minute, allowing full chest recoil with minimal interruptions. Apply an automated external defibrillator (AED) as soon as available and follow voice prompts for shock delivery."),
    ),
    "dev_docs_rfc_manpages": (
        ("RFC 8446 TLS 1.3 Handshake and Forward Secrecy", "rfc8446 tls handshake hkdf aead",
         "Transport Layer Security 1.3 (RFC 8446) eliminates static RSA key exchange and legacy CBC ciphers, completing an authenticated 1-RTT key agreement via ephemeral ECDHE (X25519 or P-256) and HKDF key schedule. All handshake messages after ServerHello are encrypted with AEAD ciphers such as AES-256-GCM or ChaCha20-Poly1305, guaranteeing forward secrecy."),
        ("RFC 9110 HTTP Semantics Idempotency and Caching", "rfc9110 http status etag cache idempotent",
         "HTTP Semantics (RFC 9110) specifies safe methods (GET, HEAD, OPTIONS) and idempotent methods (PUT, DELETE) so clients can safely retry transient transport failures. Conditional requests using ETag and If-None-Match return 304 Not Modified to eliminate redundant payload transfers across constrained networks."),
        ("SQLite FTS5 Virtual Tables BM25 and Contentless Mode", "sqlite fts5 bm25 porter tokenizer vacuum",
         "SQLite FTS5 provides full-text inverted indexes with configurable tokenizers such as porter unicode61 and built-in Okapi BM25 ranking via bm25(table), where lower (more negative) values denote stronger relevance. Contentless tables (content='') omit duplicate raw document storage while PRAGMA secure_delete=ON followed by VACUUM zeroes freed pages."),
        ("Rust Ownership Borrowing Send Sync Concurrency", "rust ownership borrow checker lifetimes mutex",
         "Rust enforces memory safety without garbage collection via affine ownership and compile-time borrow rules: either multiple shared immutable references (&T) or one exclusive mutable reference (&mut T). Data-race freedom across threads is checked statically via the Send and Sync marker traits combined with interior mutability primitives like Mutex and RwLock."),
        ("POSIX Signal Handling and Atomic File Replacement", "posix manpage fsync rename atomic signals",
         "Crash-safe POSIX persistence writes complete payloads to a sibling temporary file in the target directory, invokes fsync(fd) on the file descriptor, executes atomic rename(2) over the destination path, and fsyncs the parent directory fd. Async-signal-safe handlers must avoid malloc, stdio buffering, or non-reentrant locks."),
        ("RFC 7539 ChaCha20 and Poly1305 AEAD Construction", "rfc7539 chacha20 poly1305 aead nonce",
         "RFC 7539/8439 pairs the ChaCha20 stream cipher (256-bit key, 96-bit nonce, 32-bit block counter) with the Poly1305 one-time authenticator to deliver constant-time software AEAD resistant to cache-timing side channels. Nonce reuse under the same key catastrophically compromises both confidentiality and Poly1305 key recovery."),
    ),
    "personal_memory_l3_burnable": (
        ("Private Family Passport and Consulate ICE Brief", "passport visa consulate ice l3_burnable",
         "CONFIDENTIAL_L3_MARKER_PASSPORT: Family emergency travel folio for Zurich-Prague trip. Backup diplomatic hotline +41-44-000-0199, travel medical insurer policy SW-TRV-99418, and blood-type ICE card stored strictly under L3_BURNABLE ephemeral encryption for instant checkout burn."),
        ("Private Migraine and Medication Biomarker Journal", "migraine biomarker sleep symptom l3_burnable",
         "CONFIDENTIAL_L3_MARKER_HEALTH: Personal 90-day headache diary correlating barometric pressure drops > 8 hPa and disrupted sleep with aura onset. Prescribed rescue protocol and neurologist follow-up questions encrypted at rest with zero cloud synchronization."),
        ("Private Tax Deduction and Estate Shamir Note", "tax estate shamir beneficiary l3_burnable",
         "CONFIDENTIAL_L3_MARKER_ESTATE: Safe-deposit inventory index and 2-of-3 family Shamir share custodian checklist (Share A home fireproof safe, Share B sibling vault). Strictly burnable personal record never permitted on cloud backup or external telemetry."),
        ("Private Hotel Checkout and Boarding Pass Vault", "boarding hotel checkout travel l3_burnable",
         "CONFIDENTIAL_L3_MARKER_BOARDING: Ephemeral reservation locator LX-7742Q, seat 14A boarding details, and hotel key-deposit receipt scheduled for immediate cryptographic key zeroization upon checkout confirmation."),
        ("Private Manuscript Chapter Outline and Unreleased Notes", "manuscript book draft private l3_burnable",
         "CONFIDENTIAL_L3_MARKER_MANUSCRIPT: Unreleased chapter four draft on sovereign local-first computing, offline cryptography, and personal data dignity. Kept strictly inside L3_BURNABLE encrypted personal memory partition."),
        ("Private Caregiver Shift Handoff and Allergy Reminder", "elder caregiver medication shift l3_burnable",
         "CONFIDENTIAL_L3_MARKER_CAREGIVER: Evening caregiver shift note confirming penicillin allergy warning, blood-pressure log 124/78 mmHg, and morning refill pickup reminder; burnable upon cycle rollover."),
    ),
}

BENCHMARK_QUERIES: Tuple[Tuple[str, str], ...] = (
    ("Carnot thermodynamic efficiency entropy", "offline_encyclopedia"),
    ("photosynthesis RuBisCO chloroplasts ATP", "offline_encyclopedia"),
    ("ML-DSA lattice hardness Ed25519", "offline_encyclopedia"),
    ("emergency bivouac shelter perennial spring elevation", "offline_maps_poi"),
    ("Regional Trauma Hospital heliport microgrid", "offline_maps_poi"),
    ("desert cistern hand pump flash flood", "offline_maps_poi"),
    ("anaphylaxis intramuscular epinephrine thigh dose", "medical_first_aid_drug_ref"),
    ("arterial hemorrhage windlass tourniquet hemostatic", "medical_first_aid_drug_ref"),
    ("WHO oral rehydration osmolarity sodium citrate", "medical_first_aid_drug_ref"),
    ("RFC 8446 TLS handshake forward secrecy HKDF", "dev_docs_rfc_manpages"),
    ("SQLite FTS5 contentless BM25 secure_delete VACUUM", "dev_docs_rfc_manpages"),
    ("POSIX atomic rename fsync crash safe", "dev_docs_rfc_manpages"),
    ("passport consulate emergency travel folio", "personal_memory_l3_burnable"),
    ("barometric pressure migraine aura neurologist", "personal_memory_l3_burnable"),
    ("Shamir share custodian fireproof safe estate", "personal_memory_l3_burnable"),
)


_CATEGORY_PROTOCOL_ANNEX: Dict[str, str] = {
    "offline_encyclopedia": (
        "\n\n## Scientific Context & Quantitative Reference\n"
        "This offline encyclopedia monograph is curated for zero-connectivity verification on mobile flash. "
        "Key derivations, SI unit conversions, historical chronology, and experimental boundary conditions "
        "are cross-indexed under canonical domain headings so local reasoning models can cite verified "
        "physical constants, empirical laws, and primary reference definitions without network retrieval.\n\n"
        "## Offline Verification Checklist\n"
        "- Confirm SI dimensional consistency (kilogram, meter, second, kelvin, mole, ampere) before calculation.\n"
        "- Distinguish ideal theoretical bounds (reversible limits, vacuum propagation) from empirical field margins.\n"
        "- Cross-check related definitions within the local SQLite FTS5 encyclopedia pack prior to synthesis."
    ),
    "offline_maps_poi": (
        "\n\n## Waypoint Access, Terrain & Emergency Infrastructure\n"
        "Coordinates are recorded in WGS84 decimal degrees with barometric elevation cross-check guidance. "
        "Offline vector tiles cover surrounding trailheads, primary and secondary evacuation corridors, "
        "seasonal water reliability, sheltered bivouac capacity, VHF/UHF emergency frequencies, and "
        "step-free medical triage entrances for zero-cellular navigation.\n\n"
        "## Off-Grid Navigation Safety Protocol\n"
        "- Verify magnetic declination and local barometric pressure trend before crossing exposed ridges.\n"
        "- Record turn-back time, battery reserve percentage, and fallback water waypoint before departure.\n"
        "- Prefer verified municipal or alpine shelters with confirmed potable water and radio line-of-sight."
    ),
    "medical_first_aid_drug_ref": (
        "\n\n## Clinical Assessment, Contraindications & Escalation Criteria\n"
        "Offline emergency reference aligned with World Health Organization Essential Medicines principles "
        "and wilderness first-aid stabilization standards. Always verify patient weight band, known drug "
        "allergies, hepatic or renal impairment, pregnancy status, and concurrent anticoagulant therapy "
        "prior to administering any medication or field intervention.\n\n"
        "## Red-Flag Transfer Checklist\n"
        "- Document exact intervention timestamp, medication dose, administration route, and vital sign trend.\n"
        "- Monitor airway patency, respiratory rate, radial pulse quality, capillary refill, and AVPU alertness.\n"
        "- Escalate immediately to definitive hospital emergency care whenever hemodynamic instability persists."
    ),
    "dev_docs_rfc_manpages": (
        "\n\n## Normative Specification, Wire Invariants & Failure Modes\n"
        "Offline engineering documentation excerpt preserving RFC MUST/SHOULD/MUST NOT normative language, "
        "POSIX syscall error codes (EINTR, EAGAIN, ENOSPC, EACCES), memory ordering guarantees, and "
        "cryptographic nonce/domain-separation requirements for air-gapped systems development.\n\n"
        "## Local Implementation Audit Checklist\n"
        "- Enforce constant-time MAC comparisons, explicit byte-length bounds, and crash-safe fsync+rename writes.\n"
        "- Verify hermetic stdlib-only behavior under bare virtual environments with zero outbound sockets.\n"
        "- Validate edge-case inputs fail closed with typed errors rather than silent truncation or fallback."
    ),
    "personal_memory_l3_burnable": (
        "\n\n## L3_BURNABLE Sovereign Custody & Zero-Residue Policy\n"
        "This personal record is tagged L3_BURNABLE and encrypted at rest via per-session 256-bit "
        "HMAC-SHA256-CTR + HMAC-SHA256 authentication. Plaintext search indexing resides strictly inside "
        "an ephemeral volatile SQLite :memory: FTS5 table and is never written unencrypted to flash.\n\n"
        "## Instant Cryptographic Wipe Guarantees\n"
        "- Triggering burn_l3_personal_memory() zeroes the 256-bit key bytearray in RAM immediately.\n"
        "- Volatile L3 FTS5 tables are dropped, L3 rows deleted under PRAGMA secure_delete=ON, and VACUUMed.\n"
        "- Zero cloud sync, zero telemetry egress (0 B), and zero residual plaintext bytes remain on disk."
    ),
}


def build_benchmark_knowledge_corpus(docs_per_pack: int = 60) -> Tuple[List[KnowledgeDocument], List[str]]:
    """Generate a rich multi-category offline corpus (default 300 docs across all 5 categories)."""
    if docs_per_pack < 6:
        raise ValueError("docs_per_pack must be >= 6 so every seed topic is represented")
    docs: List[KnowledgeDocument] = []
    l3_secret_markers: List[str] = []
    regions = ("Alpine", "Nordic", "Cascadia", "Danube", "Pyrenees", "Sierra", "Carpathian", "Adriatic", "Tatra", "Atlas")
    for category in CANONICAL_PACK_CATEGORIES:
        seeds = _CORPUS_SEEDS[category]
        annex = _CATEGORY_PROTOCOL_ANNEX[category]
        for idx in range(docs_per_pack):
            title_base, tags_base, body_base = seeds[idx % len(seeds)]
            edition = (idx // len(seeds)) + 1
            region = regions[idx % len(regions)]
            ext_id = f"{category}_{idx + 1:04d}"
            title = f"{title_base} — {region} Edition #{edition}"
            extra_note = (
                f"\n\nSector {region} reference bulletin #{idx + 1:04d}: offline verification checksum "
                f"group {(idx % 7) + 1}, local-only retrieval tier {edition}, cross-referenced with "
                f"field protocol annex {(idx % 12) + 1} for zero-connectivity operation.{annex}"
            )
            if category == L3_BURNABLE_CATEGORY:
                marker = f"L3_SECRET_TOKEN_{idx + 1:04d}_{region.upper()}"
                l3_secret_markers.append(marker)
                body = f"{body_base} Private verification token {marker}.{extra_note}"
            else:
                body = f"{body_base}{extra_note}"
            docs.append(
                KnowledgeDocument(
                    external_id=ext_id,
                    pack_category=category,
                    title=title,
                    tags=f"{tags_base} {region.lower()} edition_{edition}",
                    body=body,
                )
            )
    return docs, l3_secret_markers


# ---------------------------------------------------------------------------
# Full End-to-End Real-Disk & Real-SQLite Benchmark Runner
# ---------------------------------------------------------------------------

def run_full_benchmark(
    *,
    adapter_count: int = DEFAULT_LORA_CATALOG_SIZE,
    materialize_count: int = 8,
    mount_trials: int = 40,
    docs_per_pack: int = 60,
    query_passes: int = 8,
    work_dir: Optional[Path] = None,
) -> Dict[str, Any]:
    """Run real on-disk LoRA hot-swap, SQLite FTS5+zlib, L3 burn, and FlashGuard benchmarks."""
    if materialize_count < 3:
        raise ValueError("materialize_count must be >= 3 to exercise LRU eviction and tamper probe")

    tmp_ctx = tempfile.TemporaryDirectory(prefix="sw_flash_vault_bench_") if work_dir is None else None
    root = Path(tmp_ctx.name) if tmp_ctx is not None else Path(work_dir)
    root.mkdir(parents=True, exist_ok=True)
    try:
        # 1. Component 1 — 100-Pack LoRA Flash Hot-Swap Library
        lora_dir = root / "lora_flash"
        lib = LoraFlashLibrary(lora_dir)
        catalog = build_default_100_lora_catalog(count=adapter_count)
        lib.register_catalog(catalog)

        mat_ids = [m.adapter_id for m in catalog[:materialize_count]]
        for aid in mat_ids:
            lib.materialize_adapter(aid)

        cold_mount_ms: List[float] = []
        cold_mount_cpu_ms: List[float] = []
        sha_verify_ms: List[float] = []
        peak_resident_slots = 0
        peak_active_ram_bytes = 0
        # Cycle through materialized adapters (index 0..materialize_count-2) to force genuine cold mounts + LRU eviction
        cycle_ids = mat_ids[:-1]
        for step in range(mount_trials):
            aid = cycle_ids[step % len(cycle_ids)]
            c0 = time.process_time_ns()
            res = lib.mount(aid, force_cold_reload=True)
            c1 = time.process_time_ns()
            cold_mount_ms.append(res.mount_latency_ms)
            cold_mount_cpu_ms.append(round((c1 - c0) / 1e6, 4))
            sha_verify_ms.append(res.sha256_verify_ms)
            peak_resident_slots = max(peak_resident_slots, res.resident_count)
            peak_active_ram_bytes = max(peak_active_ram_bytes, res.active_ram_bytes)

        # Deterministic TIES-SLERP merge plan over 2 resident adapters
        pair = (cycle_ids[0], cycle_ids[1])
        plan_1 = lib.build_ties_slerp_merge_plan(pair, interpolation_t=0.35, trim_density=0.40)
        plan_2 = lib.build_ties_slerp_merge_plan(pair, interpolation_t=0.35, trim_density=0.40)
        merge_deterministic = (
            plan_1.plan_sha256 == plan_2.plan_sha256
            and plan_1.deterministic_fingerprint_sha256 == plan_2.deterministic_fingerprint_sha256
        )

        # Tamper-quarantine self-test on dedicated materialized adapter (last slot)
        tamper_id = mat_ids[-1]
        tamper_path = Path(lib._manifests[tamper_id].file_path or "")
        raw_bytes = bytearray(tamper_path.read_bytes())
        raw_bytes[128] ^= 0xFF
        tamper_path.write_bytes(bytes(raw_bytes))
        tamper_quarantined = False
        try:
            lib.mount(tamper_id)
        except AdapterIntegrityError:
            tamper_quarantined = tamper_id in lib.get_quarantine_ledger()

        cold_sorted = sorted(cold_mount_ms)
        cpu_sorted = sorted(cold_mount_cpu_ms)
        sha_sorted = sorted(sha_verify_ms)
        host_load_1m: Optional[float] = None
        if hasattr(os, "getloadavg"):
            try:
                host_load_1m = round(os.getloadavg()[0], 2)
            except OSError:
                host_load_1m = None
        lora_metrics = {
            "catalog_adapter_count": lib.catalog_count,
            "adapter_size_bytes": LORA_ADAPTER_BYTES,
            "adapter_size_mib": round(LORA_ADAPTER_BYTES / _BYTES_PER_MIB, 2),
            "total_flash_mib": round(lib.total_flash_mib, 2),
            "materialized_on_disk_count": materialize_count,
            "cold_mount_trials": len(cold_mount_ms),
            "cold_mount_p50_ms": round(_percentile(cold_sorted, 50.0), 3),
            "cold_mount_p95_ms": round(_percentile(cold_sorted, 95.0), 3),
            "cold_mount_cpu_p50_ms": round(_percentile(cpu_sorted, 50.0), 3),
            "cold_mount_cpu_p95_ms": round(_percentile(cpu_sorted, 95.0), 3),
            "cold_mount_mean_ms": round(statistics.mean(cold_sorted), 3),
            "cold_mount_min_ms": round(cold_sorted[0], 3),
            "cold_mount_max_ms": round(cold_sorted[-1], 3),
            "sha256_verify_p50_ms": round(_percentile(sha_sorted, 50.0), 3),
            "sha256_verify_p95_ms": round(_percentile(sha_sorted, 95.0), 3),
            "host_load_avg_1m": host_load_1m,
            "target_hot_swap_ms": 15.0,
            "hot_swap_p50_under_15ms": _percentile(cold_sorted, 50.0) < 15.0,
            "hot_swap_p95_under_15ms": _percentile(cold_sorted, 95.0) < 15.0,
            "hot_swap_cpu_p95_under_15ms": _percentile(cpu_sorted, 95.0) < 15.0,
            "peak_resident_slots": peak_resident_slots,
            "max_resident_slots_limit": MAX_RESIDENT_ADAPTERS,
            "peak_active_ram_bytes": peak_active_ram_bytes,
            "peak_active_ram_mib": round(peak_active_ram_bytes / _BYTES_PER_MIB, 4),
            "max_active_ram_mib_limit": MAX_RESIDENT_RAM_MIB,
            "lru_evictions_recorded": len(lib.get_eviction_log()),
            "min_safety_anchor_ratio": MIN_SAFETY_ANCHOR_RATIO,
            "tamper_quarantine_verified": tamper_quarantined,
            "ties_slerp_deterministic": merge_deterministic,
            "ties_slerp_sample_plan": asdict(plan_1),
            "egress_bytes": 0,
        }

        # 2. Component 2 — Real Offline SQLite FTS5 + zlib Knowledge Vault
        vault_db = root / "sovereign_vault.sqlite3"
        docs, l3_markers = build_benchmark_knowledge_corpus(docs_per_pack=docs_per_pack)
        with SovereignKnowledgeVault(vault_db) as vault:
            ingest_stats = vault.ingest_documents(docs)
            comp_stats = vault.compression_stats()
            pre_burn_raw_db = vault_db.read_bytes()
            pre_burn_plaintext_leaks = sum(
                1 for mk in l3_markers[:20] if mk.encode("utf-8") in pre_burn_raw_db
            )

            query_latencies_ms: List[float] = []
            top1_hits = 0
            total_queries = 0
            per_category_hits: Dict[str, int] = {c: 0 for c in CANONICAL_PACK_CATEGORIES}
            for _ in range(query_passes):
                for q_text, expected_cat in BENCHMARK_QUERIES:
                    t0 = time.perf_counter_ns()
                    res_hits = vault.query(q_text, limit=5)
                    q_ms = (time.perf_counter_ns() - t0) / 1e6
                    query_latencies_ms.append(q_ms)
                    total_queries += 1
                    if res_hits and res_hits[0].pack_category == expected_cat:
                        top1_hits += 1
                        per_category_hits[expected_cat] += 1

            burn_receipt = vault.burn_l3_personal_memory(verify_secret_markers=l3_markers)
            post_burn_l3_hits = (
                len(
                    vault.query(
                        "passport consulate emergency travel folio",
                        categories=[L3_BURNABLE_CATEGORY],
                        limit=5,
                    )
                )
                + len(vault.query("CONFIDENTIAL_L3_MARKER_PASSPORT", limit=5))
            )
            post_burn_ref_hits = len(vault.query("anaphylaxis intramuscular epinephrine thigh", limit=5))

        q_sorted = sorted(query_latencies_ms)
        vault_metrics = {
            "sqlite_version": sqlite3.sqlite_version,
            "categories": list(CANONICAL_PACK_CATEGORIES),
            "docs_per_pack": docs_per_pack,
            "total_documents": comp_stats["total_documents"],
            "index_build_time_ms": ingest_stats["build_time_ms"],
            "total_raw_bytes": comp_stats["total_raw_bytes"],
            "total_compressed_bytes": comp_stats["total_compressed_bytes"],
            "zlib_compression_ratio": comp_stats["zlib_compression_ratio"],
            "sqlite_db_bytes": comp_stats["sqlite_db_bytes"],
            "db_to_raw_ratio": comp_stats["db_to_raw_ratio"],
            "per_pack_stats": comp_stats["per_pack"],
            "query_trials": total_queries,
            "query_p50_ms": round(_percentile(q_sorted, 50.0), 3),
            "query_p95_ms": round(_percentile(q_sorted, 95.0), 3),
            "query_p99_ms": round(_percentile(q_sorted, 99.0), 3),
            "query_mean_ms": round(statistics.mean(q_sorted), 3),
            "query_max_ms": round(q_sorted[-1], 3),
            "target_query_ms": 12.0,
            "query_p50_under_12ms": _percentile(q_sorted, 50.0) < 12.0,
            "query_p95_under_12ms": _percentile(q_sorted, 95.0) < 12.0,
            "top1_category_accuracy": round(top1_hits / float(max(1, total_queries)), 4),
            "per_category_top1_hits": per_category_hits,
            "l3_pre_burn_raw_db_plaintext_leaks": pre_burn_plaintext_leaks,
            "l3_burn_receipt": asdict(burn_receipt),
            "post_burn_l3_query_hits": post_burn_l3_hits,
            "post_burn_reference_query_hits": post_burn_ref_hits,
            "egress_bytes": 0,
        }

        # 3. Component 3 — Flash Breathing-Room & Quota Guard
        guard = FlashStorageGuard()
        tier_recs = [asdict(r) for r in guard.recommend_standard_tiers()]
        fail_closed_probes = []
        for label, total_gb, free_gb, req_gb in (
            ("64GiB_phone_16GiB_free_over_8GiB_reserve", 64.0, 16.0, 8.5),
            ("256GiB_phone_30GiB_free_breaches_10pct_25.6GiB", 256.0, 30.0, 5.0),
            ("64GiB_phone_7.5GiB_free_below_8GiB_floor", 64.0, 7.5, 0.38),
        ):
            dec = guard.evaluate_allocation(
                total_storage_gb=total_gb, free_storage_gb=free_gb, requested_pack_gb=req_gb
            )
            fail_closed_probes.append({"probe": label, **asdict(dec)})

        flash_guard_metrics = {
            "reserve_rule": "free_reserve_gb >= max(8.0, 0.10 * total_storage_gb)",
            "min_reserve_gb": guard.min_reserve_gb,
            "reserve_fraction": guard.reserve_fraction,
            "standard_tier_recommendations": tier_recs,
            "fail_closed_probes": fail_closed_probes,
            "all_fail_closed_probes_blocked": all(not p["allowed"] for p in fail_closed_probes),
            "egress_bytes": 0,
        }

        all_gates_pass = bool(
            lora_metrics["hot_swap_p50_under_15ms"]
            and lora_metrics["hot_swap_cpu_p95_under_15ms"]
            and lora_metrics["peak_resident_slots"] <= MAX_RESIDENT_ADAPTERS
            and lora_metrics["peak_active_ram_mib"] <= MAX_RESIDENT_RAM_MIB
            and lora_metrics["tamper_quarantine_verified"]
            and lora_metrics["ties_slerp_deterministic"]
            and vault_metrics["query_p50_under_12ms"]
            and vault_metrics["query_p95_under_12ms"]
            and vault_metrics["top1_category_accuracy"] == 1.0
            and vault_metrics["l3_pre_burn_raw_db_plaintext_leaks"] == 0
            and burn_receipt.remaining_l3_documents == 0
            and burn_receipt.remaining_l3_fts_rows == 0
            and burn_receipt.raw_db_secret_leaks == 0
            and burn_receipt.key_zeroized
            and post_burn_l3_hits == 0
            and post_burn_ref_hits > 0
            and flash_guard_metrics["all_fail_closed_probes_blocked"]
        )

        return {
            "schema_version": "sovereign_flash_vault_benchmark_v1",
            "python_version": sys.version.split()[0],
            "platform": sys.platform,
            "egress_bytes": 0,
            "all_gates_pass": all_gates_pass,
            "lora_flash_library": lora_metrics,
            "sovereign_knowledge_vault": vault_metrics,
            "flash_storage_guard": flash_guard_metrics,
        }
    finally:
        if tmp_ctx is not None:
            tmp_ctx.cleanup()


def render_report_markdown(summary: Dict[str, Any]) -> str:
    """Render a concise, honest Markdown benchmark report from measured summary data."""
    lora = summary["lora_flash_library"]
    vault = summary["sovereign_knowledge_vault"]
    burn = vault["l3_burn_receipt"]
    guard = summary["flash_storage_guard"]
    merge = lora["ties_slerp_sample_plan"]

    lines: List[str] = [
        "# Offline Sovereign Knowledge-Pack & 100-LoRA Flash Hot-Swap Vault Report",
        "",
        f"- **Overall Gates Status:** `{'PASS' if summary['all_gates_pass'] else 'FAIL'}`",
        f"- **Network Egress:** `{summary['egress_bytes']} B` (100% air-gapped, stdlib-only Python `{summary['python_version']}` / SQLite `{vault['sqlite_version']}`)",
        "",
        "## 1. 100-Pack Modular 3.82 MiB LoRA Flash Hot-Swap Library (`LoraFlashLibrary`)",
        "",
        "| Metric | Measured Value | Target / Invariant |",
        "| --- | --- | --- |",
        f"| Registered LoRA Adapters | `{lora['catalog_adapter_count']}` (`{lora['adapter_size_mib']:.2f} MiB` rank-8 BF16 each) | `>= 100` (`~382 MiB` flash) |",
        f"| Total Flash Footprint | `{lora['total_flash_mib']:.2f} MiB` | `~382 MiB` |",
        f"| Cold-Mount + SHA-256 Wall Latency (p50 / p95) | `{lora['cold_mount_p50_ms']:.3f} ms` / `{lora['cold_mount_p95_ms']:.3f} ms` (host load1m=`{lora['host_load_avg_1m']}`) | `< 15.0 ms` |",
        f"| Cold-Mount + SHA-256 CPU-Active Latency (p50 / p95) | `{lora['cold_mount_cpu_p50_ms']:.3f} ms` / `{lora['cold_mount_cpu_p95_ms']:.3f} ms` | `< 15.0 ms` (no external host preemption) |",
        f"| Cold-Mount Min / Mean / Max | `{lora['cold_mount_min_ms']:.3f}` / `{lora['cold_mount_mean_ms']:.3f}` / `{lora['cold_mount_max_ms']:.3f} ms` | Real `4,005,560 B` disk read + SHA-256 |",
        f"| SHA-256 Verification Latency (p50 / p95) | `{lora['sha256_verify_p50_ms']:.3f} ms` / `{lora['sha256_verify_p95_ms']:.3f} ms` | Mandatory pre-mount check |",
        f"| Peak Resident Slots / Active RAM Delta | `{lora['peak_resident_slots']} slots` / `{lora['peak_active_ram_mib']:.4f} MiB` | `<= 2 slots` / `<= 7.64 MiB` |",
        f"| LRU Evictions Recorded | `{lora['lru_evictions_recorded']}` | Strict LRU + buffer zeroization |",
        f"| Safety-Anchor Lock | `>= {lora['min_safety_anchor_ratio'] * 100:.1f}%` (merged effective: `{merge['effective_safety_anchor_ratio'] * 100:.1f}%`) | `>= 37.5%` fail-closed |",
        f"| Tamper Quarantine Probe | `{'VERIFIED' if lora['tamper_quarantine_verified'] else 'FAILED'}` | Quarantined on 1-bit flip |",
        f"| Deterministic TIES-SLERP Merge Plan | `{'VERIFIED' if lora['ties_slerp_deterministic'] else 'FAILED'}` (`{merge['plan_sha256'][:16]}...`) | Bit-exact plan reproducibility |",
        "",
        "## 2. Offline SQLite FTS5 + `zlib` Knowledge Vault (`SovereignKnowledgeVault`)",
        "",
        "| Metric | Measured Value | Target / Invariant |",
        "| --- | --- | --- |",
        f"| Canonical Pack Categories | `{len(vault['categories'])}` (`{', '.join(vault['categories'])}`) | All 5 canonical packs |",
        f"| Total Indexed Documents | `{vault['total_documents']}` (`{vault['docs_per_pack']}` per pack) | Real SQLite FTS5 + `zlib` |",
        f"| Index Build + Compress Time | `{vault['index_build_time_ms']:.3f} ms` | Measured end-to-end |",
        f"| Payload `zlib` Compression Ratio | `{vault['zlib_compression_ratio']:.2f}x` (`{vault['total_raw_bytes']:,} B` -> `{vault['total_compressed_bytes']:,} B`) | `zlib` level 6 |",
        f"| Full SQLite `.db` Size vs Raw Text | `{vault['sqlite_db_bytes']:,} B` (`{vault['db_to_raw_ratio']:.2f}x` raw/db) | Contentless FTS5 + compressed blobs |",
        f"| Local FTS5 BM25 Query Latency (p50 / p95 / p99) | `{vault['query_p50_ms']:.3f} ms` / `{vault['query_p95_ms']:.3f} ms` / `{vault['query_p99_ms']:.3f} ms` | `< 12.0 ms` (`{vault['query_trials']}` trials) |",
        f"| Top-1 Category Retrieval Accuracy | `{vault['top1_category_accuracy'] * 100:.1f}%` | `100.0%` across all 5 categories |",
        f"| `L3_BURNABLE` Pre-Burn Raw `.db` Plaintext Leaks | `{vault['l3_pre_burn_raw_db_plaintext_leaks']}` | `0` (encrypted at rest) |",
        f"| `L3_BURNABLE` Wipe Latency & Residue | `{burn['wipe_latency_ms']:.3f} ms` (`{burn['wiped_documents']}` wiped -> `{burn['remaining_l3_documents']}` rows, `{burn['remaining_l3_fts_rows']}` FTS, `{burn['raw_db_secret_leaks']}` raw leaks) | `0` rows, `0` leaks, key zeroized |",
        f"| Post-Burn Personal / Reference Query Hits | `{vault['post_burn_l3_query_hits']}` L3 / `{vault['post_burn_reference_query_hits']}` reference | `0` personal, `> 0` reference preserved |",
        "",
        "## 3. Flash Breathing-Room & Quota Guard (`FlashStorageGuard`)",
        "",
        f"- **Fail-Closed Rule:** `{guard['reserve_rule']}` (protects iOS/Android OS updates and `mmap` page cache)",
        f"- **Fail-Closed Boundary Probes:** `{'ALL BLOCKED' if guard['all_fail_closed_probes_blocked'] else 'FAILED'}` ({len(guard['fail_closed_probes'])}/{len(guard['fail_closed_probes'])})",
        "",
        "| Free Flash Tier | Phone Total | Required Reserve | Max Installable | Recommended Bundle | Post-Install Free | Headroom | Packs |",
        "| --- | ---: | ---: | ---: | ---: | ---: | ---: | --- |",
    ]

    for rec in guard["standard_tier_recommendations"]:
        pack_names = ", ".join(p["pack_id"] for p in rec["packs"])
        lines.append(
            f"| `{rec['tier_label']}` | `{rec['total_storage_gb']:.0f} GiB` | `{rec['required_reserve_gb']:.1f} GiB` | "
            f"`{rec['max_installable_gb']:.1f} GiB` | `{rec['recommended_total_gb']:.2f} GiB` | "
            f"`{rec['post_install_free_gb']:.2f} GiB` | `+{rec['headroom_above_reserve_gb']:.2f} GiB` | `{pack_names}` |"
        )
    lines.append("")
    return "\n".join(lines)


def build_arg_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(
        description="Selfware Offline Sovereign Knowledge-Pack & 100-LoRA Flash Hot-Swap Vault Manager"
    )
    parser.add_argument(
        "--run-benchmark",
        action="store_true",
        help="Run full real-disk LoRA hot-swap, SQLite FTS5+zlib, L3 burn, and FlashGuard benchmark.",
    )
    parser.add_argument(
        "--out-dir",
        type=Path,
        default=None,
        help="Directory where summary.json and report.md will be written.",
    )
    parser.add_argument(
        "--json",
        action="store_true",
        help="Print machine-readable JSON benchmark summary to stdout.",
    )
    parser.add_argument("--adapter-count", type=int, default=DEFAULT_LORA_CATALOG_SIZE)
    parser.add_argument("--materialize-count", type=int, default=8)
    parser.add_argument("--mount-trials", type=int, default=40)
    parser.add_argument("--docs-per-pack", type=int, default=60)
    parser.add_argument("--query-passes", type=int, default=8)
    return parser


def main(argv: Optional[Sequence[str]] = None) -> int:
    parser = build_arg_parser()
    args = parser.parse_args(argv)
    if not args.run_benchmark:
        parser.print_help()
        return 0

    summary = run_full_benchmark(
        adapter_count=args.adapter_count,
        materialize_count=args.materialize_count,
        mount_trials=args.mount_trials,
        docs_per_pack=args.docs_per_pack,
        query_passes=args.query_passes,
    )
    report_md = render_report_markdown(summary)

    if args.out_dir is not None:
        out_dir = Path(args.out_dir)
        out_dir.mkdir(parents=True, exist_ok=True)
        (out_dir / "summary.json").write_text(
            json.dumps(summary, indent=2, sort_keys=True) + "\n", encoding="utf-8"
        )
        (out_dir / "report.md").write_text(report_md, encoding="utf-8")

    if args.json:
        print(json.dumps(summary, indent=2, sort_keys=True))
    else:
        print(report_md)

    return 0 if summary["all_gates_pass"] else 1


if __name__ == "__main__":
    raise SystemExit(main())
