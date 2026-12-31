#!/usr/bin/env python3
"""Selfware P2 Long-Horizon Benchmark, Multi-Hour Agent Workload & Attribution Harness (v4).

Preserves every v3 truthfulness fix while extending the release matrix, durability,
failure diagnostics, single-use host fallback approvals, and timeout forensics:
1. Preserves all v3 contracts:
   - Strict raw UTF-8 `exact_bytes_match` (`actual.encode('utf-8') == expected.encode('utf-8')`,
     zero trailing-newline stripping) separated from `normalized_display_match`.
   - Unconditional rejection of every zero-original-turn evaluation (`requested_model_turns_completed <= 0`).
   - Recursive strict JSON Schema validation rejecting extra properties, `bool`-as-`int`/`float`,
     and markdown code fences.
   - Per-turn & per-receipt `gguf_sha256`, `compute_backend`, and `cuda_device_ordinal` equality.
   - `final_recall_exact` + `cache_reuse_verified` + `long_context_cases` + `agent_episodes`
     enforced in the overall suite exit decision.
2. Re-adds `slq` (`LFM3-1.7B-GSQ-Q6_K_SLQ.gguf`) and Windows `cpu` (`cpu-simd`) / `cuda`
   (`nvidia-cuda`) lanes to the canonical release matrix (`CANONICAL_RELEASE_MODELS`,
   `CANONICAL_RELEASE_PLATFORM_LANES`, `build_release_matrix_manifest`).
3. Extends the suite into a real duration-driven multi-hour agent + inference workload
   (`--duration-seconds` / `--multi-hour-tier small|large`) with:
   - Multi-segment `checkpoint -> resume` episodes (`run_checkpoint_resume_agent_episode`),
   - Repeated subprocess-spawning & OS process-tree cleanup verification (`run_repeated_process_cleanup_episode`),
   - Varied cycle-seeded 2-file and 3-file Python package surgical edit fixtures with external holdout tests
     (`build_varied_multifile_edit_fixture`: `billing`, `inventory`, `telemetry`, `scheduler`).
4. Preserves exact direct-response text (`direct_response_text`, `reasoning_content`, `tool_calls`,
   `finish_reason`, HTTP 422 `raw_response_text`, response headers) and transport/controller logs
   (`controller_stdout_log`, `controller_stderr_log`, `transport_and_server_log`, persisted checkpoints
   and mutation receipts) for every failed case.
5. Replaces self-consistent fallback digests with trusted, single-use HMAC-SHA256 host approval
   artifacts (`HostFallbackApprovalRegistry`, `O_EXCL` `.pending.json` -> atomic `.consumed.json`).
   Self-consistent public SHA-256 digests and replayed approval IDs are strictly rejected.
6. Supports Omni's tool-free exact finalization and hardened requirements-auditor parsing while
   verifying edit SHA-256 immutability.
7. Preserves FunctionGemma's multi-file `UnsupportedCapability` refusal and verifies routing to `lfm3`
   (`task_outcome = "capability_refusal_routed_to_lfm3"`, `passed = False`).
8. Inspects persisted timeout checkpoints, mutation receipts, server active-slot drain, and OS
   process-tree cleanup BEFORE assigning any `model_quality_label` (`Bonsai` / `Inkling` forensics).
"""

from __future__ import annotations

import argparse
from collections import Counter
from datetime import datetime, timezone
import hashlib
import hmac
import json
import math
import os
import platform
import random
import re
import secrets
import shutil
import signal
import socket
import statistics
import subprocess
import sys
import tempfile
import time
import urllib.error
import urllib.parse
import urllib.request
from pathlib import Path
from typing import Any

SCORER_VERSION = "selfware-long-horizon-scorer-v4"
HOST_FALLBACK_APPROVAL_SCHEMA_VERSION = "selfware-host-fallback-approval-v1"
HOST_APPROVAL_DIR_ENV = "SELFWARE_HOST_APPROVAL_DIR"

MIB = 1024 * 1024
GIB = 1024 * 1024 * 1024
DEFAULT_RAM_RESERVE_BYTES = 8 * GIB
DEFAULT_VRAM_RESERVE_BYTES = 2 * GIB

CANONICAL_KV_MODES: tuple[str, ...] = (
    "f32",
    "f16",
    "q8_0",
    "gsq",
    "q4_rot",
    "q4k2v",
    "turboquant",
    "q2_rot",
)

KV_BYTES_PER_ELEMENT: dict[str, float] = {
    "f32": 4.0,
    "f16": 2.0,
    "q8_0": 1.0625,
    "gsq": 0.65625,
    "q4_rot": 0.5625,
    "q4k2v": 0.421875,
    "turboquant": 0.359375,
    "q2_rot": 0.28125,
}

CAMPAIGN_STAGE_ORDER: tuple[str, ...] = (
    "baseline",
    "kv",
    "agents",
    "settings",
    "cache",
    "context",
    "sustained",
)

CAMPAIGN_STAGE_EXPECTED_COUNTS: dict[str, int] = {
    "baseline": 12,
    "kv": 96,
    "agents": 12,
    "settings": 12,
    "cache": 24,
    "context": 24,
    "sustained": 12,
}

DEFAULT_MODEL_GEOMETRY: dict[str, dict[str, Any]] = {
    "functiongemma": {
        "native_context": 32768,
        "fixed_ram_bytes": 320 * MIB,
        "fixed_vram_bytes": 320 * MIB,
        "f16_kv_bytes_per_token": 18432.0,
    },
    "lfm3": {
        "native_context": 262144,
        "fixed_ram_bytes": 1100 * MIB,
        "fixed_vram_bytes": 1100 * MIB,
        "f16_kv_bytes_per_token": 16384.0,
    },
    "slq": {
        "native_context": 262144,
        "fixed_ram_bytes": 1500 * MIB,
        "fixed_vram_bytes": 1500 * MIB,
        "f16_kv_bytes_per_token": 16384.0,
    },
    "lfm3-looped": {
        "native_context": 128000,
        "fixed_ram_bytes": 1400 * MIB,
        "fixed_vram_bytes": 1400 * MIB,
        "f16_kv_bytes_per_token": 24576.0,
    },
    "bonsai": {
        "native_context": 262144,
        "fixed_ram_bytes": 5200 * MIB,
        "fixed_vram_bytes": 5200 * MIB,
        "f16_kv_bytes_per_token": 78643.2,
    },
    "inkling": {
        "native_context": 1048576,
        "fixed_ram_bytes": 2800 * MIB,
        "fixed_vram_bytes": 2800 * MIB,
        "f16_kv_bytes_per_token": 53248.0,
    },
}

COMPETING_HOST_PROCESS_NAMES: dict[str, str] = {
    "cs2": "competing_game_process_cs2",
    "cs2.exe": "competing_game_process_cs2",
    "llama-server": "concurrent_llama_server",
    "llama-server.exe": "concurrent_llama_server",
    "ollama_llama_server": "competing_engine_process",
    "ollama_llama_server.exe": "competing_engine_process",
    "vllm": "competing_engine_process",
    "lmstudio": "competing_engine_process",
    "lm studio.exe": "competing_engine_process",
}

MULTI_HOUR_DURATION_DEFAULTS: dict[str, int] = {
    "small": 3600,
    "large": 7200,
}

# Item 2: Canonical release model cohort with `slq` restored between `lfm3` and `lfm3-looped`.
CANONICAL_RELEASE_MODELS: tuple[dict[str, Any], ...] = (
    {
        "slug": "functiongemma",
        "file": "functiongemma-270m-it-UD-Q6_K_XL.gguf",
        "expected_gguf_sha256": "906f29fc5343b33a8d7d5ccd7433a82d8d3cefe61893825ca0e504c402add759",
        "tier": "small",
        "role": "bounded_router",
        "recommended_coding_route": "lfm3",
    },
    {
        "slug": "lfm3",
        "file": "LFM3-1.7B-GSQ-1GB-IQ4_XS_RCO.gguf",
        "expected_gguf_sha256": "e606ed8376b95afc09553f424560fb33e47ca95ae0caaedb33073f9b2ad4129f",
        "tier": "small",
        "role": "coding_agent",
    },
    {
        "slug": "slq",
        "file": "LFM3-1.7B-GSQ-Q6_K_SLQ.gguf",
        "expected_gguf_sha256": "9541a534e5b88e0b9bd180b885b16bb1fd3e252e40a0c6aef95f858c1b2e9506",
        "download_url": "https://huggingface.co/kaitchup/LFM3-1.7B-GSQ-GGUF/resolve/main/LFM3-1.7B-GSQ-Q6_K_SLQ.gguf",
        "tier": "small",
        "role": "coding_agent_high_precision",
    },
    {
        "slug": "lfm3-looped",
        "file": "LFM3-Omni-2B-Looped-Latent-v2.1.i1-IQ4_XS.gguf",
        "expected_gguf_sha256": "3ec338fe68a59ff8254a77b82facb586896b678ce35ece295a060fa4c4257f35",
        "tier": "small",
        "role": "coding_agent_looped",
    },
    {
        "slug": "bonsai",
        "file": "Ternary-Bonsai-2.5-27B-PTQ1_0.gguf",
        "expected_gguf_sha256": "929560ec9d37cf3cadd4b00cc87b51c570082a628dd830b4692dc0b2ed18dbbe",
        "tier": "large",
        "role": "deep_reasoning_agent",
    },
    {
        "slug": "inkling",
        "file": "Inkling-2-Mini-GSQ-RCO-Q2_K_XL.gguf",
        "expected_gguf_sha256": "df264db473adf61660f1968726646a73599e295e882d6a120f675363bd8179e0",
        "tier": "large",
        "role": "deep_reasoning_agent",
    },
)

# Item 2: Canonical release platform/device lanes with Windows CPU & Windows CUDA explicitly restored.
CANONICAL_RELEASE_PLATFORM_LANES: tuple[dict[str, Any], ...] = (
    {
        "lane_id": "windows-x86_64-cpu",
        "os": "windows",
        "target": "x86_64-pc-windows-msvc",
        "device": "cpu",
        "expected_compute_backend": "cpu-simd",
        "expected_cuda_device_ordinal": None,
        "required_for_release": True,
    },
    {
        "lane_id": "windows-x86_64-cuda",
        "os": "windows",
        "target": "x86_64-pc-windows-msvc",
        "device": "cuda",
        "expected_compute_backend": "nvidia-cuda",
        "expected_cuda_device_ordinal": 0,
        "required_for_release": True,
    },
    {
        "lane_id": "macos-aarch64-cpu",
        "os": "macos",
        "target": "aarch64-apple-darwin",
        "device": "cpu",
        "expected_compute_backend": "cpu-simd",
        "expected_cuda_device_ordinal": None,
        "required_for_release": True,
    },
    {
        "lane_id": "macos-aarch64-metal",
        "os": "macos",
        "target": "aarch64-apple-darwin",
        "device": "metal",
        "expected_compute_backend": "apple-metal",
        "expected_cuda_device_ordinal": None,
        "required_for_release": True,
    },
    {
        "lane_id": "linux-x86_64-cpu",
        "os": "linux",
        "target": "x86_64-unknown-linux-gnu",
        "device": "cpu",
        "expected_compute_backend": "cpu-simd",
        "expected_cuda_device_ordinal": None,
        "required_for_release": True,
    },
    {
        "lane_id": "linux-x86_64-cuda",
        "os": "linux",
        "target": "x86_64-unknown-linux-gnu",
        "device": "cuda",
        "expected_compute_backend": "nvidia-cuda",
        "expected_cuda_device_ordinal": 0,
        "required_for_release": True,
    },
)


def scorer_sha256() -> str:
    try:
        return hashlib.sha256(Path(__file__).read_bytes()).hexdigest()
    except OSError:
        return "unknown"


def sha256_file(path: Path) -> str:
    h = hashlib.sha256()
    with path.open("rb") as f:
        while chunk := f.read(1024 * 1024):
            h.update(chunk)
    return h.hexdigest()


def build_release_matrix_manifest(
    observed_runs: list[dict[str, Any]] | None = None,
) -> dict[str, Any]:
    """Construct the authoritative 6-model x 6-lane release matrix (`Item 2`).

    Includes `slq` (`LFM3-1.7B-GSQ-Q6_K_SLQ.gguf`) and `windows-x86_64-{cpu,cuda}`.
    Never marks unmeasured target-host cells as passed (`AGENTS.md` Rule 3).
    """
    observed_index: dict[tuple[str, str], dict[str, Any]] = {}
    for run in observed_runs or []:
        slug = str(run.get("slug") or "").strip().lower()
        backend = str(run.get("backend") or run.get("expected_compute_backend") or "").strip().lower()
        host_os = str(run.get("host_os") or "").strip().lower()
        if slug and backend:
            observed_index[(slug, f"{host_os}:{backend}")] = run

    cells: list[dict[str, Any]] = []
    measured_count = 0
    passed_count = 0
    for lane in CANONICAL_RELEASE_PLATFORM_LANES:
        for model in CANONICAL_RELEASE_MODELS:
            key = (model["slug"], f"{lane['os']}:{lane['expected_compute_backend']}")
            obs = observed_index.get(key)
            if obs is not None:
                measured_count += 1
                cell_passed = bool(obs.get("overall_suite_passed"))
                if cell_passed:
                    passed_count += 1
                status = "measured_pass" if cell_passed else "measured_honest_fail"
            else:
                cell_passed = False
                status = "pending_target_host"
            cells.append(
                {
                    "cell_id": f"{lane['lane_id']}::{model['slug']}",
                    "lane_id": lane["lane_id"],
                    "os": lane["os"],
                    "target": lane["target"],
                    "device": lane["device"],
                    "expected_compute_backend": lane["expected_compute_backend"],
                    "expected_cuda_device_ordinal": lane["expected_cuda_device_ordinal"],
                    "model_slug": model["slug"],
                    "model_file": model["file"],
                    "expected_gguf_sha256": model["expected_gguf_sha256"],
                    "tier": model["tier"],
                    "required_duration_seconds": MULTI_HOUR_DURATION_DEFAULTS[model["tier"]],
                    "status": status,
                    "measured": obs is not None,
                    "passed": cell_passed,
                }
            )

    model_slugs = [m["slug"] for m in CANONICAL_RELEASE_MODELS]
    lane_ids = [ln["lane_id"] for ln in CANONICAL_RELEASE_PLATFORM_LANES]
    return {
        "schema_version": "selfware-release-matrix-v4",
        "models": list(CANONICAL_RELEASE_MODELS),
        "model_order": model_slugs,
        "platform_lanes": list(CANONICAL_RELEASE_PLATFORM_LANES),
        "lane_ids": lane_ids,
        "includes_slq": "slq" in model_slugs,
        "includes_windows_cpu": "windows-x86_64-cpu" in lane_ids,
        "includes_windows_cuda": "windows-x86_64-cuda" in lane_ids,
        "total_required_cells": len(cells),
        "measured_cells": measured_count,
        "passed_cells": passed_count,
        "release_matrix_complete": measured_count == len(cells),
        "cells": cells,
    }


def redact_endpoint_for_consent(endpoint: str) -> str:
    raw = endpoint.strip()
    if not raw:
        return ""
    try:
        parsed = urllib.parse.urlsplit(raw)
        if not parsed.scheme or not parsed.hostname:
            return raw
        host = parsed.hostname
        if ":" in host and not host.startswith("["):
            host = f"[{host}]"
        netloc = f"{host}:{parsed.port}" if parsed.port else host
        return urllib.parse.urlunsplit((parsed.scheme, netloc, parsed.path, "", ""))
    except Exception:
        return raw


def compute_operator_consent_digest(
    *,
    previous_model: str,
    previous_endpoint: str,
    new_model: str,
    new_gguf_sha256: str,
    new_endpoint: str,
    reason: str,
) -> str:
    """Legacy v3 self-consistent public SHA-256 helper.

    Retained ONLY so regression tests can construct forged self-consistent events and
    prove `verify_backend_change_consent` REJECTS them under v4 (`Item 5`).
    """
    prev_ep = redact_endpoint_for_consent(previous_endpoint)
    next_ep = redact_endpoint_for_consent(new_endpoint)
    norm_sha = new_gguf_sha256.strip().lower()
    h = hashlib.sha256()
    h.update(b"selfware-fallback-consent-v1\0")
    h.update(previous_model.strip().encode("utf-8"))
    h.update(b"\0")
    h.update(prev_ep.encode("utf-8"))
    h.update(b"\0")
    h.update(new_model.strip().encode("utf-8"))
    h.update(b"\0")
    h.update(norm_sha.encode("utf-8"))
    h.update(b"\0")
    h.update(next_ep.encode("utf-8"))
    h.update(b"\0")
    h.update(reason.strip().encode("utf-8"))
    return h.hexdigest()


def _canonical_host_approval_message(
    *,
    approval_id: str,
    session_id: str,
    previous_model: str,
    previous_endpoint: str,
    new_model: str,
    new_gguf_sha256: str,
    new_endpoint: str,
    reason: str,
    issued_at_unix_ms: int,
    expires_at_unix_ms: int,
) -> bytes:
    prev_ep = redact_endpoint_for_consent(previous_endpoint)
    next_ep = redact_endpoint_for_consent(new_endpoint)
    parts = [
        HOST_FALLBACK_APPROVAL_SCHEMA_VERSION,
        approval_id.strip().lower(),
        session_id.strip(),
        previous_model.strip(),
        prev_ep,
        new_model.strip(),
        new_gguf_sha256.strip().lower(),
        next_ep,
        reason.strip(),
        str(int(issued_at_unix_ms)),
        str(int(expires_at_unix_ms)),
    ]
    return "\0".join(parts).encode("utf-8")


class HostFallbackApprovalRegistry:
    """Trusted out-of-band host registry for single-use HMAC-SHA256 fallback approvals (`Item 5`).

    Matches Rust `HostFallbackApprovalStore` (`src/boot/offline_fallback.rs`) byte-for-byte:
    - Secret key stored out-of-band in `<dir>/host_approval.key` (`0600`, symlink-rejected).
    - Issued approvals written with `O_CREAT | O_EXCL` to `<approval_id>.pending.json`.
    - Consumed atomically once via `os.replace(.pending.json -> .claiming.json -> .consumed.json)`.
    - Self-consistent public SHA-256 digests and replayed `approval_artifact_id`s are rejected.
    """

    def __init__(self, directory: Path) -> None:
        self.dir = Path(directory)
        if self.dir.is_symlink():
            raise ValueError(f"Refusing symlinked host approval directory: {self.dir}")
        self.dir.mkdir(parents=True, exist_ok=True)
        try:
            os.chmod(self.dir, 0o700)
        except OSError:
            pass
        self._load_or_create_secret_key()

    def _key_path(self) -> Path:
        return self.dir / "host_approval.key"

    def _pending_path(self, approval_id: str) -> Path:
        return self.dir / f"{approval_id.strip().lower()}.pending.json"

    def _claiming_path(self, approval_id: str) -> Path:
        return self.dir / f"{approval_id.strip().lower()}.claiming.json"

    def _consumed_path(self, approval_id: str) -> Path:
        return self.dir / f"{approval_id.strip().lower()}.consumed.json"

    @staticmethod
    def _validate_id(approval_id: str) -> str:
        norm = approval_id.strip().lower()
        if len(norm) < 16 or len(norm) > 64 or any(c not in "0123456789abcdef" for c in norm):
            raise ValueError(f"Invalid approval_id: {approval_id!r}")
        return norm

    @staticmethod
    def _ensure_not_symlink(path: Path) -> None:
        if not path.exists() or path.is_symlink():
            raise ValueError(f"Missing or symlinked host approval file: {path}")

    def _load_or_create_secret_key(self) -> bytes:
        kp = self._key_path()
        if kp.exists():
            self._ensure_not_symlink(kp)
            raw = bytes.fromhex(kp.read_text(encoding="utf-8").strip())
            if len(raw) < 32:
                raise ValueError("host_approval.key shorter than 32 bytes")
            return raw
        raw_key = secrets.token_bytes(32)
        flags = os.O_WRONLY | os.O_CREAT | os.O_EXCL
        if hasattr(os, "O_NOFOLLOW"):
            flags |= os.O_NOFOLLOW
        try:
            fd = os.open(str(kp), flags, 0o600)
            with os.fdopen(fd, "w", encoding="utf-8") as f:
                f.write(raw_key.hex())
                f.flush()
                os.fsync(f.fileno())
            return raw_key
        except FileExistsError:
            self._ensure_not_symlink(kp)
            return bytes.fromhex(kp.read_text(encoding="utf-8").strip())

    def _load_existing_secret_key(self) -> bytes:
        kp = self._key_path()
        self._ensure_not_symlink(kp)
        raw = bytes.fromhex(kp.read_text(encoding="utf-8").strip())
        if len(raw) < 32:
            raise ValueError("host_approval.key shorter than 32 bytes")
        return raw

    def issue_single_use_approval(
        self,
        *,
        session_id: str,
        previous_model: str,
        previous_endpoint: str,
        new_model: str,
        new_gguf_sha256: str,
        new_endpoint: str,
        reason: str,
        ttl_secs: int = 300,
    ) -> dict[str, Any]:
        norm_sha = new_gguf_sha256.strip().lower()
        if not norm_sha:
            raise ValueError("new_gguf_sha256 must not be empty")
        secret = self._load_or_create_secret_key()
        approval_id = secrets.token_hex(16)
        now_ms = int(time.time() * 1000)
        expires_ms = now_ms + max(1, int(ttl_secs)) * 1000
        prev_ep = redact_endpoint_for_consent(previous_endpoint)
        next_ep = redact_endpoint_for_consent(new_endpoint)
        msg = _canonical_host_approval_message(
            approval_id=approval_id,
            session_id=session_id,
            previous_model=previous_model,
            previous_endpoint=prev_ep,
            new_model=new_model,
            new_gguf_sha256=norm_sha,
            new_endpoint=next_ep,
            reason=reason,
            issued_at_unix_ms=now_ms,
            expires_at_unix_ms=expires_ms,
        )
        mac = hmac.new(secret, msg, hashlib.sha256).hexdigest()
        artifact = {
            "schema_version": HOST_FALLBACK_APPROVAL_SCHEMA_VERSION,
            "approval_id": approval_id,
            "session_id": session_id.strip(),
            "previous_model": previous_model.strip(),
            "previous_endpoint": prev_ep,
            "new_model": new_model.strip(),
            "new_gguf_sha256": norm_sha,
            "new_endpoint": next_ep,
            "reason": reason.strip(),
            "issued_at_unix_ms": now_ms,
            "expires_at_unix_ms": expires_ms,
            "host_hmac_sha256": mac,
        }
        pending = self._pending_path(approval_id)
        flags = os.O_WRONLY | os.O_CREAT | os.O_EXCL
        if hasattr(os, "O_NOFOLLOW"):
            flags |= os.O_NOFOLLOW
        fd = os.open(str(pending), flags, 0o600)
        with os.fdopen(fd, "w", encoding="utf-8") as f:
            json.dump(artifact, f, indent=2)
            f.flush()
            os.fsync(f.fileno())
        return artifact

    def consume_single_use_approval(
        self,
        *,
        approval_id: str,
        session_id: str,
        previous_model: str,
        previous_endpoint: str,
        new_model: str,
        new_gguf_sha256: str,
        new_endpoint: str,
        reason: str,
    ) -> dict[str, Any]:
        norm_id = self._validate_id(approval_id)
        secret = self._load_existing_secret_key()
        pending = self._pending_path(norm_id)
        claiming = self._claiming_path(norm_id)
        consumed = self._consumed_path(norm_id)
        self._ensure_not_symlink(pending)
        os.replace(pending, claiming)
        try:
            art = json.loads(claiming.read_text(encoding="utf-8"))
            now_ms = int(time.time() * 1000)
            if art.get("schema_version") != HOST_FALLBACK_APPROVAL_SCHEMA_VERSION:
                raise ValueError("Unsupported schema_version")
            if str(art.get("approval_id") or "").strip().lower() != norm_id:
                raise ValueError("Mismatched approval_id")
            if now_ms > int(art.get("expires_at_unix_ms") or 0):
                raise ValueError("Host fallback approval expired")
            prev_ep = redact_endpoint_for_consent(previous_endpoint)
            next_ep = redact_endpoint_for_consent(new_endpoint)
            norm_sha = new_gguf_sha256.strip().lower()
            if (
                (art.get("session_id") and art.get("session_id") != session_id.strip())
                or art.get("previous_model") != previous_model.strip()
                or art.get("previous_endpoint") != prev_ep
                or art.get("new_model") != new_model.strip()
                or str(art.get("new_gguf_sha256") or "").lower() != norm_sha
                or art.get("new_endpoint") != next_ep
                or art.get("reason") != reason.strip()
            ):
                raise ValueError("Host fallback approval transition mismatch")
            msg = _canonical_host_approval_message(
                approval_id=art["approval_id"],
                session_id=art["session_id"],
                previous_model=art["previous_model"],
                previous_endpoint=art["previous_endpoint"],
                new_model=art["new_model"],
                new_gguf_sha256=art["new_gguf_sha256"],
                new_endpoint=art["new_endpoint"],
                reason=art["reason"],
                issued_at_unix_ms=int(art["issued_at_unix_ms"]),
                expires_at_unix_ms=int(art["expires_at_unix_ms"]),
            )
            expected_mac = hmac.new(secret, msg, hashlib.sha256).hexdigest()
            if not hmac.compare_digest(str(art.get("host_hmac_sha256") or "").lower(), expected_mac):
                raise ValueError("Host fallback approval HMAC mismatch")
            art["consumed_at_unix_ms"] = now_ms
            art["consumed_by_session_id"] = session_id.strip()
            claiming.write_text(json.dumps(art, indent=2), encoding="utf-8")
            os.replace(claiming, consumed)
            return art
        except Exception:
            try:
                claiming.unlink(missing_ok=True)
            except OSError:
                pass
            raise

    def verify_consumed_event(
        self,
        event: dict[str, Any],
        *,
        expected_session_id: str | None = None,
        seen_ids: set[str] | None = None,
    ) -> bool:
        if not isinstance(event, dict) or event.get("operator_approved") is not True:
            return False
        raw_id = str(event.get("approval_artifact_id") or "").strip().lower()
        event_mac = str(event.get("approval_hmac_sha256") or "").strip().lower()
        target_sha = str(event.get("new_gguf_sha256") or "").strip().lower()
        if not raw_id or not event_mac or not target_sha:
            return False
        try:
            norm_id = self._validate_id(raw_id)
            secret = self._load_existing_secret_key()
        except Exception:
            return False
        if self._pending_path(norm_id).exists() or self._claiming_path(norm_id).exists():
            return False
        consumed = self._consumed_path(norm_id)
        try:
            self._ensure_not_symlink(consumed)
            art = json.loads(consumed.read_text(encoding="utf-8"))
        except Exception:
            return False
        if (
            art.get("schema_version") != HOST_FALLBACK_APPROVAL_SCHEMA_VERSION
            or str(art.get("approval_id") or "").strip().lower() != norm_id
            or art.get("consumed_at_unix_ms") is None
        ):
            return False
        if expected_session_id and expected_session_id.strip():
            exp_s = expected_session_id.strip()
            if (art.get("session_id") and art.get("session_id") != exp_s) or (
                art.get("consumed_by_session_id") != exp_s
            ):
                return False
        prev_ep = redact_endpoint_for_consent(str(event.get("previous_endpoint") or ""))
        next_ep = redact_endpoint_for_consent(str(event.get("new_endpoint") or ""))
        if (
            art.get("previous_model") != str(event.get("previous_model") or "").strip()
            or art.get("previous_endpoint") != prev_ep
            or art.get("new_model") != str(event.get("new_model") or "").strip()
            or str(art.get("new_gguf_sha256") or "").lower() != target_sha
            or art.get("new_endpoint") != next_ep
            or art.get("reason") != str(event.get("reason") or "").strip()
        ):
            return False
        msg = _canonical_host_approval_message(
            approval_id=art["approval_id"],
            session_id=str(art.get("session_id") or ""),
            previous_model=art["previous_model"],
            previous_endpoint=art["previous_endpoint"],
            new_model=art["new_model"],
            new_gguf_sha256=art["new_gguf_sha256"],
            new_endpoint=art["new_endpoint"],
            reason=art["reason"],
            issued_at_unix_ms=int(art["issued_at_unix_ms"]),
            expires_at_unix_ms=int(art["expires_at_unix_ms"]),
        )
        expected_mac = hmac.new(secret, msg, hashlib.sha256).hexdigest()
        if not hmac.compare_digest(str(art.get("host_hmac_sha256") or "").lower(), expected_mac):
            return False
        if not hmac.compare_digest(event_mac, expected_mac):
            return False
        if seen_ids is not None:
            if norm_id in seen_ids:
                return False
            seen_ids.add(norm_id)
        return True


def verify_backend_change_consent(
    event: dict[str, Any],
    *,
    host_approval_dir: Path | None = None,
    expected_session_id: str | None = None,
    seen_approval_ids: set[str] | None = None,
) -> bool:
    """Verify out-of-band, single-use host fallback approval artifact (`Item 5`).

    Self-consistent public SHA-256 digests (`approval_consent_sha256` without a trusted
    `host_approval_dir` and consumed single-use HMAC artifact) are ALWAYS rejected.
    """
    resolved_dir = host_approval_dir
    if resolved_dir is None:
        env_dir = os.environ.get(HOST_APPROVAL_DIR_ENV, "").strip()
        if env_dir:
            resolved_dir = Path(env_dir)
    if resolved_dir is None or not resolved_dir.is_dir() or resolved_dir.is_symlink():
        return False
    if not (resolved_dir / "host_approval.key").is_file():
        return False
    try:
        reg = HostFallbackApprovalRegistry(resolved_dir)
    except Exception:
        return False
    return reg.verify_consumed_event(
        event,
        expected_session_id=expected_session_id,
        seen_ids=seen_approval_ids,
    )


PROHIBITED_EXACT_PREFIXES = (
    "here is ",
    "here are ",
    "here's ",
    "the contents of ",
    "the content of ",
    "the exact contents",
    "the exact content",
    "based on ",
    "according to ",
    "from the file",
    "i read ",
    "after reading ",
)


def evaluate_output_contract(actual: str, expected: str) -> dict[str, Any]:
    """Compare strict UTF-8 bytes and normalized display text separately (`v3 Item 1`).

    `exact_bytes_match` performs raw byte equality ONLY (`actual.encode('utf-8') == expected.encode('utf-8')`)
    with zero trailing-newline stripping or whitespace normalization.
    """
    exact_bytes_match = actual.encode("utf-8") == expected.encode("utf-8")

    prohibited: str | None = None
    trimmed = actual.strip()
    lower = trimmed.lower()
    if not trimmed:
        prohibited = "empty_response"
    elif "```" in actual or "~~~" in actual:
        prohibited = "markdown_code_fence"
    elif any(
        tag in actual
        for tag in ("<tool_call>", "<start_function_call>", "<|content_invoke_tool_json|>")
    ):
        prohibited = "tool_call_markup"
    elif any(lower.startswith(p) for p in PROHIBITED_EXACT_PREFIXES):
        prohibited = "explanatory_prose_prefix"
    elif "\n" in trimmed:
        first_line, rest = trimmed.split("\n", 1)
        fl = first_line.strip().lower()
        if rest.strip() and (
            fl in ("contents:", "exact contents:", "content:", "answer:", "output:", "result:")
            or fl.endswith(" contents:")
            or fl.endswith(" exact contents:")
        ):
            prohibited = "file_or_label_header"

    norm_actual = " ".join(actual.split())
    norm_expected = " ".join(expected.split())
    normalized_display_match = prohibited is None and norm_actual == norm_expected
    return {
        "exact_bytes_match": exact_bytes_match,
        "normalized_display_match": normalized_display_match,
        "prohibited_framing": prohibited,
    }


def validate_strict_json_shape(
    instance: Any,
    schema: dict[str, Any],
    *,
    strict_default: bool = True,
    path: str = "$",
) -> tuple[bool, str | None]:
    """Validate `instance` against JSON `schema`, rejecting extra object keys (`v3 Item 7`)."""
    if not isinstance(schema, dict):
        return True, None
    if "enum" in schema and instance not in schema["enum"]:
        return False, f"{path}: value {instance!r} not in enum {schema['enum']!r}"

    expected_type = schema.get("type")
    if expected_type == "object":
        if not isinstance(instance, dict):
            return False, f"{path}: expected object, got {type(instance).__name__}"
        for req_key in schema.get("required", []):
            if req_key not in instance:
                return False, f"{path}: missing required key {req_key!r}"
        props = schema.get("properties")
        addl = schema.get("additionalProperties")
        if isinstance(addl, bool):
            forbid_extra = not addl
        elif isinstance(addl, dict):
            forbid_extra = False
        else:
            forbid_extra = strict_default and isinstance(props, dict)
        for k, v in instance.items():
            child_path = f"{path}.{k}"
            if isinstance(props, dict) and k in props:
                ok, err = validate_strict_json_shape(
                    v, props[k], strict_default=strict_default, path=child_path
                )
                if not ok:
                    return False, err
            elif forbid_extra:
                return False, f"{path}: extra JSON property {k!r} rejected under strict shape"
            elif isinstance(addl, dict):
                ok, err = validate_strict_json_shape(
                    v, addl, strict_default=strict_default, path=child_path
                )
                if not ok:
                    return False, err
    elif expected_type == "array":
        if not isinstance(instance, list):
            return False, f"{path}: expected array, got {type(instance).__name__}"
        item_schema = schema.get("items")
        if isinstance(item_schema, dict):
            for idx, item in enumerate(instance):
                ok, err = validate_strict_json_shape(
                    item, item_schema, strict_default=strict_default, path=f"{path}[{idx}]"
                )
                if not ok:
                    return False, err
    elif expected_type == "string":
        if not isinstance(instance, str):
            return False, f"{path}: expected string, got {type(instance).__name__}"
    elif expected_type == "integer":
        if isinstance(instance, bool) or not isinstance(instance, int):
            return False, f"{path}: expected integer, got {type(instance).__name__}"
    elif expected_type == "number":
        if isinstance(instance, bool) or not isinstance(instance, (int, float)):
            return False, f"{path}: expected number, got {type(instance).__name__}"
    elif expected_type == "boolean":
        if not isinstance(instance, bool):
            return False, f"{path}: expected boolean, got {type(instance).__name__}"
    elif expected_type == "null":
        if instance is not None:
            return False, f"{path}: expected null, got {type(instance).__name__}"

    return True, None


def _bound_model_matches(expected_model: str, observed_model: str) -> bool:
    exp_raw = expected_model.strip()
    obs_raw = observed_model.strip()
    if not exp_raw or not obs_raw:
        return False
    exp_low = exp_raw.lower().replace("_", "-")
    obs_low = obs_raw.lower().replace("_", "-")
    if exp_low == obs_low:
        return True
    exp_stem = Path(exp_low).stem
    obs_stem = Path(obs_low).stem
    if (exp_low.endswith(".gguf") or obs_low.endswith(".gguf")) and exp_stem == obs_stem:
        return True

    canonical_by_slug = {m["slug"]: m for m in CANONICAL_RELEASE_MODELS}
    if exp_low in canonical_by_slug:
        spec_stem = Path(str(canonical_by_slug[exp_low]["file"]).lower().replace("_", "-")).stem
        if obs_stem == spec_stem or spec_stem in obs_stem:
            return True
        if exp_low == "functiongemma":
            return "functiongemma" in obs_low
        if exp_low == "slq":
            return "slq" in obs_low and ("lfm3" in obs_low or "lfm-3" in obs_low)
        if exp_low == "lfm3-looped":
            return ("looped" in obs_low or "omni" in obs_low) and ("lfm3" in obs_low or "lfm-3" in obs_low)
        if exp_low == "lfm3":
            return (
                ("lfm3" in obs_low or "lfm-3" in obs_low)
                and "slq" not in obs_low
                and "looped" not in obs_low
                and "omni" not in obs_low
            )
        if exp_low == "bonsai":
            return "bonsai" in obs_low
        if exp_low == "inkling":
            return "inkling" in obs_low
    return False


def _extract_prefix_cache_telemetry(payload: dict[str, Any] | None) -> dict[str, Any]:
    """Extract `prefix_cache_reused_tokens`, `evaluated_prompt_tokens`, and `prefix_cache_eviction_reason`."""
    if not isinstance(payload, dict):
        return {
            "prompt_tokens": None,
            "prefix_cache_reused_tokens": 0,
            "evaluated_prompt_tokens": None,
            "prefix_cache_eviction_reason": None,
        }
    usage = payload.get("usage") if isinstance(payload.get("usage"), dict) else {}
    timings = payload.get("timings") if isinstance(payload.get("timings"), dict) else {}
    attr = (
        payload.get("execution_attribution")
        if isinstance(payload.get("execution_attribution"), dict)
        else {}
    )

    raw_prompt = payload.get("prompt_tokens")
    if raw_prompt is None:
        raw_prompt = usage.get("prompt_tokens")
    prompt_tokens = (
        int(raw_prompt)
        if isinstance(raw_prompt, (int, float)) and not isinstance(raw_prompt, bool)
        else None
    )

    raw_reused = None
    for candidate in (
        payload.get("prefix_cache_reused_tokens"),
        usage.get("prefix_cache_reused_tokens"),
        timings.get("prefix_cache_reused_tokens"),
        timings.get("prefix_cache_hit_tokens"),
        payload.get("reused_tokens"),
    ):
        if isinstance(candidate, (int, float)) and not isinstance(candidate, bool):
            raw_reused = int(candidate)
            break
    reused_tokens = max(0, raw_reused) if raw_reused is not None else 0

    raw_evaluated = None
    for candidate in (
        payload.get("evaluated_prompt_tokens"),
        usage.get("evaluated_prompt_tokens"),
        timings.get("evaluated_prompt_tokens"),
    ):
        if isinstance(candidate, (int, float)) and not isinstance(candidate, bool):
            raw_evaluated = max(0, int(candidate))
            break
    if raw_evaluated is None:
        if prompt_tokens is not None:
            raw_evaluated = max(0, prompt_tokens - reused_tokens)
        elif isinstance(timings.get("prompt_n"), (int, float)) and not isinstance(
            timings.get("prompt_n"), bool
        ):
            raw_evaluated = max(0, int(timings["prompt_n"]))

    eviction_reason: str | None = None
    for candidate in (
        payload.get("prefix_cache_eviction_reason"),
        usage.get("prefix_cache_eviction_reason"),
        timings.get("prefix_cache_eviction_reason"),
        attr.get("prefix_cache_eviction_reason"),
        payload.get("cache_eviction_reason"),
    ):
        if isinstance(candidate, str) and candidate.strip():
            eviction_reason = candidate.strip()
            break

    return {
        "prompt_tokens": prompt_tokens,
        "prefix_cache_reused_tokens": reused_tokens,
        "evaluated_prompt_tokens": raw_evaluated,
        "prefix_cache_eviction_reason": eviction_reason,
    }


def merge_sse_chunk_dicts(
    chunks: list[dict[str, Any]],
    *,
    ttft_ms: float | None = None,
    done_received: bool = True,
    parse_errors: list[str] | None = None,
) -> dict[str, Any]:
    """Merge parsed SSE chunk dicts while strictly isolating final-chunk `execution_attribution`."""
    content_parts: list[str] = []
    reasoning_parts: list[str] = []
    tool_calls_acc: list[dict[str, Any]] = []
    finish_reason: str | None = None
    usage: dict[str, Any] | None = None
    timings: dict[str, Any] | None = None
    stream_model: str | None = None

    valid_chunks = [c for c in chunks if isinstance(c, dict)]
    for chunk in valid_chunks:
        if isinstance(chunk.get("usage"), dict):
            usage = chunk["usage"]
        if isinstance(chunk.get("timings"), dict):
            timings = chunk["timings"]
        if isinstance(chunk.get("model"), str) and chunk["model"].strip():
            stream_model = chunk["model"].strip()
        choices = chunk.get("choices") or []
        if not choices or not isinstance(choices[0], dict):
            continue
        c0 = choices[0]
        delta = c0.get("delta") if isinstance(c0.get("delta"), dict) else (c0.get("message") or {})
        if isinstance(delta, dict):
            if isinstance(delta.get("content"), str) and delta["content"]:
                content_parts.append(delta["content"])
            if isinstance(delta.get("reasoning_content"), str) and delta["reasoning_content"]:
                reasoning_parts.append(delta["reasoning_content"])
            if isinstance(delta.get("tool_calls"), list):
                tool_calls_acc.extend(tc for tc in delta["tool_calls"] if isinstance(tc, dict))
        elif isinstance(c0.get("text"), str) and c0["text"]:
            content_parts.append(c0["text"])
        if c0.get("finish_reason"):
            finish_reason = str(c0["finish_reason"])

    final_chunk = valid_chunks[-1] if valid_chunks else None
    final_attr: dict[str, Any] | None = None
    final_chunk_model: str | None = None
    if isinstance(final_chunk, dict):
        if isinstance(final_chunk.get("model"), str) and final_chunk["model"].strip():
            final_chunk_model = final_chunk["model"].strip()
        raw_final_attr = final_chunk.get("execution_attribution")
        if isinstance(raw_final_attr, dict):
            final_attr = dict(raw_final_attr)
            if not final_attr.get("actual_model"):
                inferred_final_model = (
                    final_attr.get("runtime_model_id")
                    or final_attr.get("model")
                    or final_chunk_model
                )
                if isinstance(inferred_final_model, str) and inferred_final_model.strip():
                    final_attr["actual_model"] = inferred_final_model.strip()

    msg: dict[str, Any] = {"content": "".join(content_parts)}
    if reasoning_parts:
        msg["reasoning_content"] = "".join(reasoning_parts)
    if tool_calls_acc:
        msg["tool_calls"] = tool_calls_acc

    return {
        "model": final_chunk_model or stream_model,
        "choices": [{"index": 0, "message": msg, "finish_reason": finish_reason}],
        "usage": usage,
        "timings": timings,
        "execution_attribution": final_attr,
        "ttft_ms": ttft_ms,
        "_is_sse_stream": True,
        "_sse_chunk_count": len(valid_chunks),
        "_sse_done_received": done_received,
        "_sse_parse_errors": list(parse_errors or []),
        "_final_chunk_execution_attribution": final_attr,
        "_final_chunk_model": final_chunk_model,
    }


def parse_sse_stream_chunks(
    raw_sse: str | bytes,
    *,
    ttft_ms: float | None = None,
) -> dict[str, Any]:
    """Parse raw `text/event-stream` SSE lines and isolate final-chunk `execution_attribution`."""
    text = raw_sse.decode("utf-8", errors="replace") if isinstance(raw_sse, bytes) else raw_sse
    chunks: list[dict[str, Any]] = []
    parse_errors: list[str] = []
    done_received = False
    for line_no, raw_line in enumerate(text.splitlines(), start=1):
        line = raw_line.strip()
        if not line or line.startswith(":"):
            continue
        if not line.startswith("data:"):
            continue
        data_str = line[5:].strip()
        if not data_str:
            continue
        if data_str == "[DONE]":
            done_received = True
            break
        try:
            obj = json.loads(data_str)
            if isinstance(obj, dict):
                chunks.append(obj)
            else:
                parse_errors.append(f"line {line_no}: SSE data JSON is not an object")
        except json.JSONDecodeError as exc:
            parse_errors.append(f"line {line_no}: invalid SSE JSON: {exc}")

    return merge_sse_chunk_dicts(
        chunks,
        ttft_ms=ttft_ms,
        done_received=done_received,
        parse_errors=parse_errors,
    )


def build_decode_64_stream_case(cycle_index: int = 0) -> dict[str, Any]:
    """Build the streaming direct probe `decode_64_stream` actively verifying final-SSE attribution every cycle."""
    case_id = "decode_64_stream" if cycle_index == 0 else f"c{cycle_index:03d}_decode_64_stream"
    return {
        "id": case_id,
        "name": "decode_64_stream",
        "category": "streaming_decode_probe",
        "measurement": "performance",
        "stream": True,
        "payload": {
            "messages": [
                {
                    "role": "user",
                    "content": "Count from 1 to 40, separated by spaces. Do not explain.",
                }
            ],
            "max_tokens": 64,
            "temperature": 0.0,
            "stream": True,
        },
    }


def verify_attribution_identity(
    observed_attr: dict[str, Any] | None,
    *,
    expected_gguf_sha256: str,
    expected_compute_backend: str,
    expected_cuda_device_ordinal: int | None,
    expected_model: str | None = None,
    require_actual_model: bool = False,
    fallback_model: str | None = None,
) -> tuple[bool, list[str]]:
    """Enforce exact GGUF SHA-256, compute_backend, cuda_device_ordinal, and bound actual_model equality."""
    mismatches: list[str] = []
    if not isinstance(observed_attr, dict):
        return False, ["missing execution_attribution object"]

    obs_sha = str(observed_attr.get("gguf_sha256") or "").strip().lower()
    exp_sha = expected_gguf_sha256.strip().lower()
    if not exp_sha or obs_sha != exp_sha:
        mismatches.append(f"gguf_sha256 mismatch: observed={obs_sha!r} expected={exp_sha!r}")

    obs_backend = str(observed_attr.get("compute_backend") or "").strip()
    exp_backend = expected_compute_backend.strip()
    if not exp_backend or obs_backend != exp_backend:
        mismatches.append(
            f"compute_backend mismatch: observed={obs_backend!r} expected={exp_backend!r}"
        )

    obs_ord = observed_attr.get("cuda_device_ordinal")
    if obs_ord != expected_cuda_device_ordinal or (
        isinstance(obs_ord, bool) != isinstance(expected_cuda_device_ordinal, bool)
    ):
        mismatches.append(
            f"cuda_device_ordinal mismatch: observed={obs_ord!r} expected={expected_cuda_device_ordinal!r}"
        )

    if require_actual_model or (expected_model is not None and expected_model.strip()):
        obs_model = str(
            observed_attr.get("actual_model")
            or observed_attr.get("runtime_model_id")
            or observed_attr.get("model")
            or fallback_model
            or ""
        ).strip()
        if not obs_model:
            mismatches.append("missing actual_model in execution_attribution")
        elif expected_model is not None and expected_model.strip():
            if not _bound_model_matches(expected_model, obs_model):
                mismatches.append(
                    f"actual_model mismatch: observed={obs_model!r} expected={expected_model.strip()!r}"
                )

    return len(mismatches) == 0, mismatches


def _persist_failed_direct_artifact(
    evidence_dir: Path | None,
    case: dict[str, Any],
    entry: dict[str, Any],
) -> None:
    if evidence_dir is None or entry.get("passed"):
        return
    failed_dir = Path(evidence_dir) / "failed_cases"
    failed_dir.mkdir(parents=True, exist_ok=True)
    safe_id = "".join(c if (c.isalnum() or c in "-_.") else "_" for c in str(case.get("id") or "case"))
    artifact = {
        "case": case,
        "receipt": entry,
    }
    (failed_dir / f"{safe_id}.json").write_text(json.dumps(artifact, indent=2), encoding="utf-8")
    diag = entry.get("failure_diagnostics") or {}
    tlog = diag.get("transport_log") or entry.get("failure_reason") or ""
    (failed_dir / f"{safe_id}.transport.log").write_text(str(tlog), encoding="utf-8")


def classify_direct_receipt(
    *,
    case: dict[str, Any],
    resp: dict[str, Any],
    elapsed_ms: float,
    expected_gguf_sha256: str,
    expected_compute_backend: str,
    expected_cuda_device_ordinal: int | None,
    expected_model: str | None = None,
    evidence_dir: Path | None = None,
) -> dict[str, Any]:
    """Score a direct/schema/long-context/SSE-stream response and preserve diagnostics + cache telemetry."""
    if isinstance(resp.get("sse_chunks"), list) and not resp.get("_is_sse_stream"):
        merged = merge_sse_chunk_dicts(resp["sse_chunks"], ttft_ms=resp.get("ttft_ms"))
        for k_meta in ("_http_status", "_response_headers", "_transport_log"):
            if k_meta in resp:
                merged[k_meta] = resp[k_meta]
        resp = merged

    is_stream = bool(
        resp.get("_is_sse_stream")
        or case.get("stream")
        or (case.get("payload") or {}).get("stream")
    )
    cache_tel = _extract_prefix_cache_telemetry(resp)

    if resp.get("_transport_error"):
        detail = str(resp.get("error_detail") or "transport_error")
        entry_err: dict[str, Any] = {
            "id": case["id"],
            "category": case["category"],
            "elapsed_ms": elapsed_ms,
            "execution_attribution": None,
            "attribution_verified": False,
            "attribution_mismatches": ["missing_response_due_to_transport_error"],
            "usage": None,
            "prefix_cache_reused_tokens": cache_tel["prefix_cache_reused_tokens"],
            "evaluated_prompt_tokens": cache_tel["evaluated_prompt_tokens"],
            "prefix_cache_eviction_reason": cache_tel["prefix_cache_eviction_reason"],
            "content_passed": False,
            "passed": False,
            "failure_reason": detail,
            "failure_diagnostics": {
                "direct_response_text": None,
                "reasoning_content": None,
                "tool_calls": None,
                "finish_reason": None,
                "http_status": None,
                "response_headers": resp.get("response_headers"),
                "transport_log": str(resp.get("transport_log") or detail),
            },
        }
        if is_stream:
            entry_err["is_streaming_sse"] = True
            entry_err["final_sse_attribution_verified"] = False
        if "stratum" in case:
            entry_err["stratum"] = case["stratum"]
        _persist_failed_direct_artifact(evidence_dir, case, entry_err)
        return entry_err

    if resp.get("_http_error"):
        err_body = resp.get("error_body")
        body_attr = (
            err_body.get("execution_attribution")
            if isinstance(err_body, dict) and isinstance(err_body.get("execution_attribution"), dict)
            else None
        )
        hdr_attr = body_attr or resp.get("headers_attribution")
        attr_ok_h, attr_mis_h = verify_attribution_identity(
            hdr_attr,
            expected_gguf_sha256=expected_gguf_sha256,
            expected_compute_backend=expected_compute_backend,
            expected_cuda_device_ordinal=expected_cuda_device_ordinal,
            expected_model=expected_model if is_stream else None,
            require_actual_model=is_stream,
        )
        status_code = resp.get("http_status")
        err_inner = err_body.get("error") if isinstance(err_body, dict) else None
        raw_resp_text = (
            err_inner.get("raw_response_text")
            if isinstance(err_inner, dict)
            else (resp.get("raw_error_text") if isinstance(resp.get("raw_error_text"), str) else None)
        )
        raw_reasoning = err_inner.get("reasoning_content") if isinstance(err_inner, dict) else None
        entry_http: dict[str, Any] = {
            "id": case["id"],
            "category": case["category"],
            "elapsed_ms": elapsed_ms,
            "http_status": status_code,
            "execution_attribution": hdr_attr,
            "attribution_verified": attr_ok_h,
            "attribution_mismatches": attr_mis_h,
            "usage": None,
            "prefix_cache_reused_tokens": cache_tel["prefix_cache_reused_tokens"],
            "evaluated_prompt_tokens": cache_tel["evaluated_prompt_tokens"],
            "prefix_cache_eviction_reason": cache_tel["prefix_cache_eviction_reason"],
            "content_passed": False,
            "passed": False,
            "error_body": err_body,
            "failure_reason": f"http_{status_code}",
            "failure_diagnostics": {
                "direct_response_text": raw_resp_text,
                "reasoning_content": raw_reasoning,
                "tool_calls": None,
                "finish_reason": "http_error",
                "http_status": status_code,
                "response_headers": resp.get("response_headers"),
                "raw_error_body": err_body,
                "transport_log": str(resp.get("transport_log") or f"HTTP {status_code}: {err_body}"),
            },
        }
        if is_stream:
            entry_http["is_streaming_sse"] = True
            entry_http["final_sse_attribution_verified"] = False
        if "stratum" in case:
            entry_http["stratum"] = case["stratum"]
        _persist_failed_direct_artifact(evidence_dir, case, entry_http)
        return entry_http

    choices = resp.get("choices") or []
    content = ""
    reasoning_content = None
    tool_calls = None
    finish_reason = None
    if choices and isinstance(choices[0], dict):
        msg_obj = choices[0].get("message") or {}
        content = str(msg_obj.get("content") or "")
        reasoning_content = msg_obj.get("reasoning_content")
        tool_calls = msg_obj.get("tool_calls")
        finish_reason = choices[0].get("finish_reason")

    if is_stream:
        if "_final_chunk_execution_attribution" in resp:
            attr = resp.get("_final_chunk_execution_attribution")
        else:
            attr = resp.get("execution_attribution")
        attr_ok, attr_mismatches = verify_attribution_identity(
            attr,
            expected_gguf_sha256=expected_gguf_sha256,
            expected_compute_backend=expected_compute_backend,
            expected_cuda_device_ordinal=expected_cuda_device_ordinal,
            expected_model=expected_model,
            require_actual_model=True,
            fallback_model=resp.get("_final_chunk_model"),
        )
        sse_errs = resp.get("_sse_parse_errors") or []
        if sse_errs:
            attr_ok = False
            attr_mismatches = list(attr_mismatches) + [f"sse_parse_error: {e}" for e in sse_errs]
        if "_sse_chunk_count" in resp and int(resp.get("_sse_chunk_count") or 0) <= 0:
            attr_ok = False
            attr_mismatches = list(attr_mismatches) + ["empty_sse_stream_no_chunks"]
    else:
        attr = resp.get("execution_attribution")
        attr_ok, attr_mismatches = verify_attribution_identity(
            attr,
            expected_gguf_sha256=expected_gguf_sha256,
            expected_compute_backend=expected_compute_backend,
            expected_cuda_device_ordinal=expected_cuda_device_ordinal,
            expected_model=expected_model,
        )

    entry: dict[str, Any] = {
        "id": case["id"],
        "category": case["category"],
        "elapsed_ms": elapsed_ms,
        "execution_attribution": attr,
        "attribution_verified": attr_ok,
        "attribution_mismatches": attr_mismatches,
        "usage": resp.get("usage"),
        "prefix_cache_reused_tokens": cache_tel["prefix_cache_reused_tokens"],
        "evaluated_prompt_tokens": cache_tel["evaluated_prompt_tokens"],
        "prefix_cache_eviction_reason": cache_tel["prefix_cache_eviction_reason"],
        "passed": False,
    }
    if resp.get("ttft_ms") is not None:
        entry["ttft_ms"] = resp.get("ttft_ms")
    if is_stream:
        entry["is_streaming_sse"] = True
        entry["final_sse_attribution_verified"] = bool(attr_ok)
        entry["sse_chunk_count"] = resp.get("_sse_chunk_count")
    if "stratum" in case:
        entry["stratum"] = case["stratum"]

    if "expected_exact" in case:
        contract = evaluate_output_contract(content, case["expected_exact"])
        entry["output_contract"] = contract
        content_ok = contract["exact_bytes_match"] and contract["prohibited_framing"] is None
        entry["content_passed"] = content_ok
        entry["passed"] = bool(attr_ok and content_ok)
        if not entry["passed"]:
            entry["failure_reason"] = (
                "attribution_mismatch"
                if not attr_ok
                else (contract["prohibited_framing"] or "exact_bytes_mismatch")
            )
    elif "expected_json" in case:
        schema_spec = (
            ((case.get("payload") or {}).get("response_format") or {}).get("json_schema") or {}
        )
        schema_obj = schema_spec.get("schema") or {"type": "object"}
        strict_flag = bool(schema_spec.get("strict", True))
        if "```" in content or "~~~" in content:
            entry["schema_error"] = "markdown_code_fence_prohibited"
            entry["content_passed"] = False
            entry["passed"] = False
        else:
            try:
                parsed_obj = json.loads(content)
                shape_ok, shape_err = validate_strict_json_shape(
                    parsed_obj, schema_obj, strict_default=strict_flag
                )
                exact_json_eq = shape_ok and (parsed_obj == case["expected_json"])
                if not shape_ok:
                    entry["schema_error"] = shape_err
                elif parsed_obj != case["expected_json"]:
                    entry["schema_error"] = "json_value_mismatch"
                entry["content_passed"] = exact_json_eq
                entry["passed"] = bool(attr_ok and exact_json_eq)
            except json.JSONDecodeError as exc:
                entry["schema_error"] = f"invalid_json: {exc}"
                entry["content_passed"] = False
                entry["passed"] = False
        if not entry["passed"]:
            entry["failure_reason"] = (
                "attribution_mismatch" if not attr_ok else str(entry.get("schema_error") or "schema_mismatch")
            )
    elif is_stream or case.get("category") == "streaming_decode_probe":
        content_ok = bool(content.strip())
        entry["content_passed"] = content_ok
        entry["passed"] = bool(attr_ok and content_ok)
        if not entry["passed"]:
            entry["failure_reason"] = (
                "final_sse_attribution_missing_or_mismatch"
                if not attr_ok
                else "empty_stream_output"
            )

    if not entry["passed"]:
        entry["failure_diagnostics"] = {
            "direct_response_text": content,
            "reasoning_content": reasoning_content,
            "tool_calls": tool_calls,
            "finish_reason": finish_reason,
            "expected": case.get("expected_exact", case.get("expected_json")),
            "http_status": resp.get("_http_status", 200),
            "response_headers": resp.get("_response_headers"),
            "transport_log": str(resp.get("_transport_log") or "HTTP 200 OK"),
        }
        _persist_failed_direct_artifact(evidence_dir, case, entry)

    return entry


def _resolve_model_geometry(model: dict[str, Any]) -> dict[str, Any]:
    slug = str(model.get("slug") or model.get("model_slug") or "unknown").strip().lower()
    defaults = DEFAULT_MODEL_GEOMETRY.get(slug, {})

    preflight_wrap = model.get("preflight") if isinstance(model.get("preflight"), dict) else {}
    pf_meta = preflight_wrap.get("preflight") if isinstance(preflight_wrap.get("preflight"), dict) else {}
    pf_budgets = preflight_wrap.get("budgets") if isinstance(preflight_wrap.get("budgets"), dict) else {}
    pf_f16 = pf_budgets.get("f16_kv") if isinstance(pf_budgets.get("f16_kv"), dict) else {}
    cap_obj = model.get("capacity") if isinstance(model.get("capacity"), dict) else {}

    native_ctx = int(
        model.get("native_context")
        or pf_meta.get("context_length")
        or cap_obj.get("native_context")
        or defaults.get("native_context")
        or 32768
    )

    if pf_f16 and pf_f16.get("kv_cache_bytes") and pf_f16.get("context_length"):
        f16_kv_total = float(pf_f16["kv_cache_bytes"])
        budget_ctx = int(pf_f16["context_length"])
        f16_bpt = f16_kv_total / max(1, budget_ctx)
        fixed_ram = float(pf_f16.get("total_bytes", f16_kv_total)) - f16_kv_total
        fixed_vram = float(pf_f16.get("gpu_vram_bytes", f16_kv_total)) - f16_kv_total
    else:
        fixed_ram = float(
            model.get("fixed_ram_bytes")
            if model.get("fixed_ram_bytes") is not None
            else (
                cap_obj.get("fixed_ram_bytes")
                if cap_obj.get("fixed_ram_bytes") is not None
                else (
                    model.get("model_bytes")
                    if model.get("model_bytes") is not None
                    else defaults.get("fixed_ram_bytes", 1024 * MIB)
                )
            )
        )
        fixed_vram = float(
            model.get("fixed_vram_bytes")
            if model.get("fixed_vram_bytes") is not None
            else (
                cap_obj.get("fixed_vram_bytes")
                if cap_obj.get("fixed_vram_bytes") is not None
                else (
                    model.get("model_bytes")
                    if model.get("model_bytes") is not None
                    else defaults.get("fixed_vram_bytes", fixed_ram)
                )
            )
        )
        if (
            model.get("num_kv_layers") is not None or model.get("num_layers") is not None
        ) and model.get("num_kv_heads") is not None and model.get("head_dim") is not None:
            n_layers = int(
                model.get("num_kv_layers")
                if model.get("num_kv_layers") is not None
                else model["num_layers"]
            )
            n_heads = int(model["num_kv_heads"])
            h_dim = int(model["head_dim"])
            # K + V tensors at f16 (2.0 bytes/element) = 2 * layers * kv_heads * head_dim * 2.0
            f16_bpt = float(2 * n_layers * n_heads * h_dim * 2.0)
        elif model.get("kv_elements_per_token") is not None:
            f16_bpt = float(model["kv_elements_per_token"]) * 2.0
        elif model.get("f16_kv_bytes_per_token") is not None:
            f16_bpt = float(model["f16_kv_bytes_per_token"])
        else:
            f16_bpt = float(defaults.get("f16_kv_bytes_per_token", 16384.0))

    return {
        "slug": slug,
        "native_context": native_ctx,
        "fixed_ram_bytes": max(0.0, fixed_ram),
        "fixed_vram_bytes": max(0.0, fixed_vram),
        "f16_kv_bytes_per_token": max(0.0, f16_bpt),
    }


def _is_passing_quality_or_needle_event(event: dict[str, Any]) -> bool:
    if not bool(event.get("passed")):
        return False
    if event.get("attribution_verified") is False:
        return False
    meas = event.get("measurement")
    if meas is False or meas == "performance":
        return False
    name = str(event.get("name") or event.get("id") or "").strip().lower()
    cat = str(event.get("category") or "").strip().lower()
    if cat in ("performance", "streaming_decode_probe", "warmup", "over_limit_error"):
        return False
    if name in ("warmup", "decode_64_stream", "explicit_over_limit") or name.endswith(
        "_decode_64_stream"
    ):
        return False
    return True


def build_four_level_capacity_report(
    models: list[dict[str, Any]] | tuple[dict[str, Any], ...] | None = None,
    events: list[dict[str, Any]] | None = None,
    *,
    devices: list[str] | tuple[str, ...] = ("cpu", "cuda"),
    kv_modes: list[str] | tuple[str, ...] = CANONICAL_KV_MODES,
    total_ram_bytes: int = 96 * GIB,
    total_vram_bytes: int = 32 * GIB,
    ram_reserve_bytes: int = DEFAULT_RAM_RESERVE_BYTES,
    vram_reserve_bytes: int = DEFAULT_VRAM_RESERVE_BYTES,
    allocated_records: list[dict[str, Any]] | None = None,
) -> dict[str, Any]:
    """Publish four strictly distinct capacity evidence levels per `(model, device, kv_mode)` across all 8 KV modes.

    Levels:
    1) `geometry_fit`: architecture + exact bytes-per-element with configurable RAM/VRAM reserves (default 8 GiB / 2 GiB).
    2) `server_allocated`: configured context started (`lazy_kv_paging=True`, NOT full-context quality).
    3) `prompt_exercised`: max actual native-tokenizer `prompt_tokens` observed in a request.
    4) `quality_validated`: max actual `prompt_tokens` on a PASSING quality/needle case — NEVER populated from
       `geometry_fit` or `server_allocated`.
    """
    model_list = list(models) if models is not None else list(CANONICAL_RELEASE_MODELS)
    usable_ram = max(0, int(total_ram_bytes) - int(ram_reserve_bytes))
    usable_vram = max(0, int(total_vram_bytes) - int(vram_reserve_bytes))

    allocated_by_key: dict[tuple[str, str, str], int] = {}
    exercised_by_key: dict[tuple[str, str, str], int] = {}
    runtime_verified_by_key: dict[tuple[str, str, str], int] = {}
    validated_by_key: dict[tuple[str, str, str], int] = {}
    kv_bytes_by_key: dict[tuple[str, str, str], int] = {}

    for rec in allocated_records or []:
        if not isinstance(rec, dict):
            continue
        r_slug = str(rec.get("slug") or rec.get("model_slug") or "").strip().lower()
        r_dev = str(rec.get("device") or "").strip().lower()
        r_kv = str(rec.get("kv") or rec.get("kv_mode") or "").strip().lower()
        r_ctx = int(rec.get("context") or rec.get("allocated_context") or 0)
        if r_slug and r_dev and r_kv and r_ctx > 0:
            k = (r_slug, r_dev, r_kv)
            allocated_by_key[k] = max(allocated_by_key.get(k, 0), r_ctx)

    for ev in events or []:
        if not isinstance(ev, dict):
            continue
        e_slug = str(ev.get("slug") or ev.get("model_slug") or "").strip().lower()
        e_dev = str(ev.get("device") or "").strip().lower()
        e_kv = str(ev.get("kv") or ev.get("kv_mode") or "").strip().lower()
        if not e_slug or not e_dev or not e_kv:
            continue
        key = (e_slug, e_dev, e_kv)

        ctx_val = ev.get("context")
        if ctx_val is None:
            ctx_val = ev.get("server_allocated_context")
        if isinstance(ctx_val, (int, float)) and not isinstance(ctx_val, bool) and int(ctx_val) > 0:
            allocated_by_key[key] = max(allocated_by_key.get(key, 0), int(ctx_val))

        timings = ev.get("timings") if isinstance(ev.get("timings"), dict) else {}
        obs_kv_b = ev.get("kv_allocated_bytes")
        if obs_kv_b is None:
            obs_kv_b = timings.get("kv_allocated_bytes")
        if isinstance(obs_kv_b, (int, float)) and not isinstance(obs_kv_b, bool) and int(obs_kv_b) > 0:
            kv_bytes_by_key[key] = max(kv_bytes_by_key.get(key, 0), int(obs_kv_b))

        usage = ev.get("usage") if isinstance(ev.get("usage"), dict) else {}
        raw_pt = ev.get("prompt_tokens")
        if raw_pt is None:
            raw_pt = usage.get("prompt_tokens")
        prompt_toks = (
            int(raw_pt)
            if isinstance(raw_pt, (int, float)) and not isinstance(raw_pt, bool) and int(raw_pt) > 0
            else 0
        )
        if prompt_toks > 0:
            exercised_by_key[key] = max(exercised_by_key.get(key, 0), prompt_toks)
            finish_reason = str(ev.get("finish_reason") or "").strip().lower()
            harness_st = str(ev.get("harness_status") or "").strip().lower()
            if finish_reason in ("stop", "tool_calls") or harness_st in ("completed", "ok"):
                runtime_verified_by_key[key] = max(runtime_verified_by_key.get(key, 0), prompt_toks)
            if _is_passing_quality_or_needle_event(ev):
                runtime_verified_by_key[key] = max(runtime_verified_by_key.get(key, 0), prompt_toks)
                validated_by_key[key] = max(validated_by_key.get(key, 0), prompt_toks)

    cells: list[dict[str, Any]] = []
    by_key: dict[str, dict[str, Any]] = {}
    for raw_model in model_list:
        geom = _resolve_model_geometry(raw_model)
        slug = geom["slug"]
        native_ctx = geom["native_context"]
        f16_bpt = geom["f16_kv_bytes_per_token"]

        for raw_dev in devices:
            dev = str(raw_dev).strip().lower()
            is_cpu = dev == "cpu"
            avail_mem = usable_ram if is_cpu else usable_vram
            fixed_mem = geom["fixed_ram_bytes"] if is_cpu else geom["fixed_vram_bytes"]

            for raw_kv in kv_modes:
                kv_mode = str(raw_kv).strip().lower()
                if kv_mode not in KV_BYTES_PER_ELEMENT:
                    raise ValueError(f"Unsupported KV mode {kv_mode!r}; expected one of {CANONICAL_KV_MODES}")
                bpe = KV_BYTES_PER_ELEMENT[kv_mode]
                kv_bpt = (f16_bpt / 2.0) * bpe
                if avail_mem <= fixed_mem:
                    fit_tokens = 0
                elif kv_bpt > 0.0:
                    fit_tokens = max(0, min(native_ctx, int(math.floor((avail_mem - fixed_mem) / kv_bpt))))
                else:
                    fit_tokens = native_ctx

                k = (slug, dev, kv_mode)
                alloc_tokens = allocated_by_key.get(k, 0)
                exercised_tokens = exercised_by_key.get(k, 0)
                runtime_verified_tokens = runtime_verified_by_key.get(k, 0)
                validated_tokens = validated_by_key.get(k, 0)
                obs_kv_bytes = kv_bytes_by_key.get(k, 0)
                if validated_tokens > 0:
                    highest_level = "quality_validated"
                    quality_scope = "external_oracle_passed"
                elif runtime_verified_tokens > 0:
                    highest_level = "runtime_verified"
                    quality_scope = "none"
                elif exercised_tokens > 0:
                    highest_level = "prompt_exercised"
                    quality_scope = "none"
                elif alloc_tokens > 0:
                    highest_level = "server_allocated"
                    quality_scope = "none"
                else:
                    highest_level = "geometry_fit"
                    quality_scope = "none"

                cell = {
                    "slug": slug,
                    "device": dev,
                    "kv_mode": kv_mode,
                    "native_context": native_ctx,
                    "bytes_per_element": bpe,
                    "geometry_fit": fit_tokens,
                    "server_allocated": alloc_tokens,
                    "lazy_kv_paging": True,
                    "prompt_exercised": exercised_tokens,
                    "runtime_verified": runtime_verified_tokens,
                    "quality_validated": validated_tokens,
                    "quality_validation_scope": quality_scope,
                    "highest_evidence_level": highest_level,
                    "max_observed_kv_allocated_bytes": obs_kv_bytes,
                    "levels": {
                        "geometry_fit": {
                            "tokens": fit_tokens,
                            "bytes_per_element": bpe,
                            "kv_bytes_per_token": round(kv_bpt, 4),
                            "ram_reserve_bytes": int(ram_reserve_bytes),
                            "vram_reserve_bytes": int(vram_reserve_bytes),
                        },
                        "server_allocated": {
                            "tokens": alloc_tokens,
                            "lazy_kv_paging": True,
                            "implies_full_context_quality": False,
                            "max_observed_kv_allocated_bytes": obs_kv_bytes,
                        },
                        "prompt_exercised": {
                            "tokens": exercised_tokens,
                        },
                        "runtime_verified": {
                            "tokens": runtime_verified_tokens,
                            "implies_external_oracle_quality": False,
                        },
                        "quality_validated": {
                            "tokens": validated_tokens,
                            "quality_validation_scope": quality_scope,
                            "populated_from_geometry_fit": False,
                            "populated_from_server_allocated": False,
                            "populated_from_runtime_verified_without_oracle": False,
                        },
                    },
                }
                cells.append(cell)
                by_key[f"{slug}|{dev}|{kv_mode}"] = cell

    return {
        "schema_version": "selfware-four-level-capacity-v1",
        "kv_modes": [str(m).strip().lower() for m in kv_modes],
        "devices": [str(d).strip().lower() for d in devices],
        "reserves": {
            "ram_reserve_bytes": int(ram_reserve_bytes),
            "vram_reserve_bytes": int(vram_reserve_bytes),
            "ram_reserve_gib": round(ram_reserve_bytes / GIB, 3),
            "vram_reserve_gib": round(vram_reserve_bytes / GIB, 3),
        },
        "total_cells": len(cells),
        "cells": cells,
        "by_key": by_key,
    }


def evaluate_prefix_cache_pair(
    first_case: dict[str, Any],
    second_case: dict[str, Any],
    prefix_cache_enabled: bool = True,
) -> dict[str, Any]:
    """Evaluate a cold->warm prefix-cache pair with strict zero-reuse and pass-status guards (`P1`)."""
    fc = first_case if isinstance(first_case, dict) else {}
    sc = second_case if isinstance(second_case, dict) else {}
    t1 = _extract_prefix_cache_telemetry(fc)
    t2 = _extract_prefix_cache_telemetry(sc)

    first_passed = bool(fc.get("passed"))
    second_passed = bool(sc.get("passed"))
    first_ms = fc.get("elapsed_ms") if fc.get("elapsed_ms") is not None else fc.get("mean_elapsed_ms")
    second_ms = sc.get("elapsed_ms") if sc.get("elapsed_ms") is not None else sc.get("mean_elapsed_ms")
    reused_tokens = int(t2["prefix_cache_reused_tokens"] or 0)

    unverified_ratio: float | None = None
    if (
        isinstance(first_ms, (int, float))
        and isinstance(second_ms, (int, float))
        and float(second_ms) > 0.0
    ):
        unverified_ratio = round(float(first_ms) / float(second_ms), 3)

    if not prefix_cache_enabled:
        status = "prefix_cache_disabled"
        cache_win = False
        verified_speedup: float | None = None
    elif reused_tokens <= 0:
        status = "zero_reuse_not_a_cache_win"
        cache_win = False
        verified_speedup = None
    elif not first_passed or not second_passed:
        status = "case_failed_not_a_cache_win"
        cache_win = False
        verified_speedup = None
    elif unverified_ratio is None or float(first_ms) <= 0.0:
        status = "invalid_timing_not_a_cache_win"
        cache_win = False
        verified_speedup = None
    else:
        verified_speedup = unverified_ratio
        cache_win = verified_speedup > 1.0
        status = "verified_warm_cache_win" if cache_win else "warm_cache_no_speedup"

    return {
        "prefix_cache_enabled": bool(prefix_cache_enabled),
        "first_passed": first_passed,
        "second_passed": second_passed,
        "first_elapsed_ms": first_ms,
        "second_elapsed_ms": second_ms,
        "prefix_cache_reused_tokens": reused_tokens,
        "reused_tokens": reused_tokens,
        "first_evaluated_prompt_tokens": t1["evaluated_prompt_tokens"],
        "second_evaluated_prompt_tokens": t2["evaluated_prompt_tokens"],
        "prefix_cache_eviction_reason": t2["prefix_cache_eviction_reason"],
        "unverified_wall_ratio_x": unverified_ratio,
        "cache_win": cache_win,
        "verified_cache_speedup_x": verified_speedup,
        "status": status,
    }


def evaluate_kv_mode_promotion(
    candidate: dict[str, Any],
    baseline_q8_0: dict[str, Any],
) -> dict[str, Any]:
    """Gate KV-mode promotion on non-regressing retrieval & general quality PLUS speed or memory advantage (`P1`)."""
    cand = candidate if isinstance(candidate, dict) else {}
    base = baseline_q8_0 if isinstance(baseline_q8_0, dict) else {}

    cand_ret = (
        cand.get("retrieval_pass_rate")
        if cand.get("retrieval_pass_rate") is not None
        else cand.get("retrieval_pass_rate_pct")
    )
    base_ret = (
        base.get("retrieval_pass_rate")
        if base.get("retrieval_pass_rate") is not None
        else base.get("retrieval_pass_rate_pct")
    )
    cand_qual = (
        cand.get("quality_pass_rate")
        if cand.get("quality_pass_rate") is not None
        else cand.get("quality_pass_rate_pct")
    )
    base_qual = (
        base.get("quality_pass_rate")
        if base.get("quality_pass_rate") is not None
        else base.get("quality_pass_rate_pct")
    )
    cand_speed = cand.get("decode_tok_s")
    base_speed = base.get("decode_tok_s")
    cand_mem = (
        cand.get("kv_allocated_bytes")
        if cand.get("kv_allocated_bytes") is not None
        else cand.get("max_observed_kv_allocated_bytes")
    )
    base_mem = (
        base.get("kv_allocated_bytes")
        if base.get("kv_allocated_bytes") is not None
        else base.get("max_observed_kv_allocated_bytes")
    )

    reasons: list[str] = []
    retrieval_ok = False
    if cand_ret is None or base_ret is None:
        reasons.append("unmeasured_retrieval_pass_rate")
    elif float(cand_ret) < float(base_ret):
        reasons.append(f"retrieval_pass_rate_below_q8_0 ({cand_ret} < {base_ret})")
    else:
        retrieval_ok = True

    quality_ok = False
    if cand_qual is None or base_qual is None:
        reasons.append("unmeasured_quality_pass_rate")
    elif float(cand_qual) < float(base_qual):
        reasons.append(f"quality_pass_rate_below_q8_0 ({cand_qual} < {base_qual})")
    else:
        quality_ok = True

    base_speed_ok = base_speed is not None and math.isfinite(float(base_speed)) and float(base_speed) > 0.0
    if not base_speed_ok:
        reasons.append("unmeasured_baseline_decode_tok_s")
    cand_speed_ok = cand_speed is not None and math.isfinite(float(cand_speed)) and float(cand_speed) > 0.0
    if not cand_speed_ok:
        reasons.append("unmeasured_candidate_decode_tok_s")

    speed_advantage = bool(
        base_speed_ok
        and cand_speed_ok
        and float(cand_speed) > float(base_speed)
    )
    memory_advantage = bool(
        cand_mem is not None
        and base_mem is not None
        and float(cand_mem) > 0.0
        and float(cand_mem) < float(base_mem)
    )
    if not (speed_advantage or memory_advantage):
        reasons.append("no_measured_speed_or_memory_advantage_over_q8_0")

    promoted = bool(
        retrieval_ok
        and quality_ok
        and base_speed_ok
        and cand_speed_ok
        and (speed_advantage or memory_advantage)
        and not reasons
    )
    return {
        "candidate_kv_mode": cand.get("kv_mode") or cand.get("kv"),
        "baseline_kv_mode": base.get("kv_mode") or base.get("kv") or "q8_0",
        "promoted": promoted,
        "retrieval_quality_equal_or_better": retrieval_ok,
        "general_quality_equal_or_better": quality_ok,
        "speed_advantage": speed_advantage,
        "memory_advantage": memory_advantage,
        "rejection_reason": None if promoted else "; ".join(reasons),
        "rejection_reasons": reasons,
    }


def sample_process_memory(pid: int | None) -> dict[str, Any]:
    """Measure process-specific RSS and per-PID GPU VRAM rather than host-wide totals (`P2`)."""
    info: dict[str, Any] = {
        "pid": pid,
        "rss_bytes": None,
        "working_set_mib": None,
        "rss_attribution": "unavailable",
        "gpu_used_mib": None,
        "gpu_attribution": "unavailable_for_pid",
    }
    if not pid or pid <= 0:
        return info

    sys_name = platform.system().lower()
    try:
        if sys_name in ("linux", "darwin"):
            out = subprocess.run(
                ["ps", "-o", "rss=", "-p", str(pid)],
                capture_output=True,
                text=True,
                timeout=3,
                check=False,
            )
            raw_kb = out.stdout.strip()
            if out.returncode == 0 and raw_kb.isdigit():
                rss_b = int(raw_kb) * 1024
                info["rss_bytes"] = rss_b
                info["working_set_mib"] = round(rss_b / MIB, 3)
                info["rss_attribution"] = "per_pid_ps_rss"
        elif sys_name == "windows":
            out = subprocess.run(
                [
                    "powershell",
                    "-NoProfile",
                    "-Command",
                    f"(Get-Process -Id {int(pid)} -ErrorAction Stop).WorkingSet64",
                ],
                capture_output=True,
                text=True,
                timeout=5,
                check=False,
            )
            raw_b = out.stdout.strip()
            if out.returncode == 0 and raw_b.isdigit():
                rss_b = int(raw_b)
                info["rss_bytes"] = rss_b
                info["working_set_mib"] = round(rss_b / MIB, 3)
                info["rss_attribution"] = "per_pid_workingset64"
    except Exception:
        pass

    if shutil.which("nvidia-smi"):
        try:
            out = subprocess.run(
                [
                    "nvidia-smi",
                    "--query-compute-apps=pid,used_gpu_memory",
                    "--format=csv,noheader,nounits",
                ],
                capture_output=True,
                text=True,
                timeout=5,
                check=False,
            )
            if out.returncode == 0:
                matched_mib = 0
                found = False
                for line in out.stdout.splitlines():
                    parts = [p.strip() for p in line.split(",")]
                    if len(parts) >= 2 and parts[0].isdigit() and int(parts[0]) == pid:
                        if parts[1].isdigit():
                            matched_mib += int(parts[1])
                            found = True
                if found:
                    info["gpu_used_mib"] = matched_mib
                    info["gpu_attribution"] = "per_pid_nvidia_compute_apps"
                else:
                    info["gpu_used_mib"] = 0
                    info["gpu_attribution"] = "zero_compute_context_for_pid"
        except Exception:
            pass

    return info


def _enumerate_host_processes() -> list[dict[str, Any]]:
    procs: list[dict[str, Any]] = []
    sys_name = platform.system().lower()
    try:
        if sys_name == "windows":
            out = subprocess.run(
                ["tasklist", "/FO", "CSV", "/NH"],
                capture_output=True,
                text=True,
                timeout=6,
                check=False,
            )
            if out.returncode == 0:
                import csv
                import io

                for row in csv.reader(io.StringIO(out.stdout)):
                    if len(row) >= 2 and row[1].strip().isdigit():
                        procs.append({"pid": int(row[1].strip()), "name": row[0].strip(), "args": row[0].strip()})
        else:
            out = subprocess.run(
                ["ps", "-eo", "pid=,comm=,args="],
                capture_output=True,
                text=True,
                timeout=5,
                check=False,
            )
            if out.returncode == 0:
                for ln in out.stdout.splitlines():
                    parts = ln.strip().split(None, 2)
                    if len(parts) >= 2 and parts[0].isdigit():
                        p_pid = int(parts[0])
                        p_name = Path(parts[1]).name
                        p_args = parts[2] if len(parts) >= 3 else p_name
                        procs.append({"pid": p_pid, "name": p_name, "args": p_args})
    except Exception:
        pass
    return procs


def _probe_host_nvidia_gpu() -> dict[str, Any]:
    if not shutil.which("nvidia-smi"):
        return {"present": False, "utilization_pct": None, "compute_apps": []}
    gpu_info: dict[str, Any] = {"present": True, "utilization_pct": None, "compute_apps": []}
    try:
        out = subprocess.run(
            [
                "nvidia-smi",
                "--query-gpu=name,memory.total,memory.used,utilization.gpu,driver_version",
                "--format=csv,noheader,nounits",
            ],
            capture_output=True,
            text=True,
            timeout=5,
            check=False,
        )
        if out.returncode == 0 and out.stdout.strip():
            first_row = [c.strip() for c in out.stdout.splitlines()[0].split(",")]
            if len(first_row) >= 5:
                gpu_info["name"] = first_row[0]
                gpu_info["memory_total_mib"] = float(first_row[1])
                gpu_info["memory_used_mib"] = float(first_row[2])
                gpu_info["utilization_pct"] = float(first_row[3])
                gpu_info["driver_version"] = first_row[4]
        apps_out = subprocess.run(
            [
                "nvidia-smi",
                "--query-compute-apps=pid,process_name,used_gpu_memory",
                "--format=csv,noheader,nounits",
            ],
            capture_output=True,
            text=True,
            timeout=5,
            check=False,
        )
        if apps_out.returncode == 0:
            for ln in apps_out.stdout.splitlines():
                cols = [c.strip() for c in ln.split(",")]
                if len(cols) >= 3 and cols[0].isdigit():
                    gpu_info["compute_apps"].append(
                        {
                            "pid": int(cols[0]),
                            "process_name": cols[1],
                            "used_gpu_memory_mib": int(cols[2]) if cols[2].isdigit() else None,
                        }
                    )
    except Exception as exc:
        gpu_info["probe_error"] = f"{type(exc).__name__}: {exc}"
    return gpu_info


def sample_host_and_process_attribution(
    server_pid: int | None = None,
    agent_pid: int | None = None,
    *,
    idle_gpu_utilization_threshold_pct: float = 15.0,
    is_pre_request_idle_probe: bool = True,
    _mock_running_processes: list[dict[str, Any]] | None = None,
    _mock_gpu_sample: dict[str, Any] | None = None,
    _mock_process_memory: dict[int, dict[str, Any]] | None = None,
) -> dict[str, Any]:
    """Capture separate `server_pid` & `agent_pid` RSS/working-set plus idle-host contention forensics (`P2`)."""
    def _mem_for(pid_val: int | None, role: str) -> dict[str, Any]:
        if pid_val and isinstance(_mock_process_memory, dict) and pid_val in _mock_process_memory:
            base = dict(_mock_process_memory[pid_val])
            base.setdefault("pid", pid_val)
            if base.get("working_set_mib") is None and isinstance(base.get("rss_bytes"), (int, float)):
                base["working_set_mib"] = round(float(base["rss_bytes"]) / MIB, 3)
        else:
            base = sample_process_memory(pid_val)
        base["role"] = role
        return base

    server_mem = _mem_for(server_pid, "engine_server")
    agent_mem = _mem_for(agent_pid, "cli_agent")

    owned_pids = {p for p in (server_pid, agent_pid, os.getpid()) if isinstance(p, int) and p > 0}
    running_procs = (
        list(_mock_running_processes)
        if _mock_running_processes is not None
        else _enumerate_host_processes()
    )
    gpu_info = dict(_mock_gpu_sample) if _mock_gpu_sample is not None else _probe_host_nvidia_gpu()

    competing: list[dict[str, Any]] = []
    contention_reasons: list[str] = []
    cs2_active = False
    concurrent_llama_active = False

    for proc in running_procs:
        if not isinstance(proc, dict):
            continue
        p_pid = proc.get("pid")
        if isinstance(p_pid, int) and p_pid in owned_pids:
            continue
        p_name = str(proc.get("name") or "").strip()
        p_low = Path(p_name.lower()).name
        p_args = str(proc.get("args") or "").lower()
        reason_tag = COMPETING_HOST_PROCESS_NAMES.get(p_low)
        if reason_tag is None and p_low in ("selfware", "selfware.exe") and "engine serve" in p_args:
            reason_tag = "concurrent_selfware_engine_serve"
        if reason_tag is not None:
            if "cs2" in reason_tag:
                cs2_active = True
            if "llama_server" in reason_tag:
                concurrent_llama_active = True
            competing.append({"pid": p_pid, "name": p_name, "reason": reason_tag})
            if reason_tag not in contention_reasons:
                contention_reasons.append(reason_tag)

    if gpu_info.get("present"):
        util = gpu_info.get("utilization_pct")
        if (
            is_pre_request_idle_probe
            and isinstance(util, (int, float))
            and float(util) > float(idle_gpu_utilization_threshold_pct)
        ):
            contention_reasons.append(
                f"pre_request_gpu_utilization_above_idle_threshold ({float(util):.1f}% > {float(idle_gpu_utilization_threshold_pct):.1f}%)"
            )
        for app in gpu_info.get("compute_apps") or []:
            if isinstance(app, dict):
                a_pid = app.get("pid")
                if isinstance(a_pid, int) and a_pid not in owned_pids:
                    tag = "foreign_gpu_compute_process"
                    if tag not in contention_reasons:
                        contention_reasons.append(tag)
                    competing.append(
                        {
                            "pid": a_pid,
                            "name": str(app.get("process_name") or "gpu_compute_app"),
                            "reason": tag,
                        }
                    )

    host_contended = len(contention_reasons) > 0
    return {
        "utc": datetime.now(timezone.utc).isoformat(),
        "server_process": server_mem,
        "agent_process": agent_mem,
        "separate_process_attribution": bool(
            server_pid is not None and agent_pid is not None and server_pid != agent_pid
        ),
        "gpu": gpu_info,
        "cs2_active": cs2_active,
        "concurrent_llama_server_active": concurrent_llama_active,
        "competing_processes": competing,
        "contention_reasons": contention_reasons,
        "host_contended": host_contended,
        "repeat_on_idle_host_required": host_contended,
    }


def evaluate_sustained_drift(
    cases: list[dict[str, Any]],
    min_cases_per_half: int = 30,
    *,
    drift_drop_pp_threshold: float = 5.0,
) -> dict[str, Any]:
    """Statistical sample-size guard refusing to claim quality drift when either half has `< min_cases_per_half` (`P2`)."""
    quality_cases: list[dict[str, Any]] = []
    for item in cases or []:
        if not isinstance(item, dict):
            continue
        meas = item.get("measurement")
        if meas is False or meas == "performance":
            continue
        if str(item.get("category") or "").strip().lower() == "streaming_decode_probe":
            continue
        quality_cases.append(item)

    if quality_cases and all("sequence" in c and c["sequence"] is not None for c in quality_cases):
        quality_cases = sorted(quality_cases, key=lambda c: int(c["sequence"]))

    midpoint = len(quality_cases) // 2
    first_half = quality_cases[:midpoint]
    second_half = quality_cases[midpoint:]
    n1 = len(first_half)
    n2 = len(second_half)

    rate1 = round(100.0 * sum(1 for c in first_half if c.get("passed")) / n1, 3) if n1 > 0 else None
    rate2 = round(100.0 * sum(1 for c in second_half if c.get("passed")) / n2, 3) if n2 > 0 else None
    delta_pp = round(rate2 - rate1, 3) if (rate1 is not None and rate2 is not None) else None

    min_req = max(1, int(min_cases_per_half))
    if n1 < min_req or n2 < min_req:
        return {
            "total_quality_cases": len(quality_cases),
            "first_half_cases": n1,
            "second_half_cases": n2,
            "min_cases_per_half": min_req,
            "sample_size_sufficient": False,
            "first_half_pass_rate_pct": rate1,
            "second_half_pass_rate_pct": rate2,
            "delta_percentage_points": delta_pp,
            "drift_claimed": False,
            "verdict": "insufficient_sample_size",
        }

    assert delta_pp is not None
    drift_detected = delta_pp <= -abs(float(drift_drop_pp_threshold))
    return {
        "total_quality_cases": len(quality_cases),
        "first_half_cases": n1,
        "second_half_cases": n2,
        "min_cases_per_half": min_req,
        "sample_size_sufficient": True,
        "first_half_pass_rate_pct": rate1,
        "second_half_pass_rate_pct": rate2,
        "delta_percentage_points": delta_pp,
        "drift_claimed": drift_detected,
        "verdict": "quality_drift_detected" if drift_detected else "stable_no_drift",
    }


def evaluate_memory_leak_evidence(
    memory_timeline: list[dict[str, Any]],
    min_post_warmup_samples: int = 12,
    min_span_seconds: float = 900.0,
    slope_mib_per_hour_threshold: float = 64.0,
) -> dict[str, Any]:
    """Refuse memory-leak claims unless `>= 12` post-warmup samples span `>= 900s` with sustained positive linear growth (`P2`)."""
    post_warmup: list[tuple[float, float]] = []
    for sample in memory_timeline or []:
        if not isinstance(sample, dict):
            continue
        if (
            sample.get("warmup") is True
            or sample.get("is_warmup") is True
            or sample.get("post_warmup") is False
            or str(sample.get("phase") or "").strip().lower() == "warmup"
        ):
            continue

        t_val: float | None = None
        for t_key in ("elapsed_seconds", "timestamp_seconds", "timestamp_s", "t_seconds"):
            raw_t = sample.get(t_key)
            if isinstance(raw_t, (int, float)) and not isinstance(raw_t, bool):
                t_val = float(raw_t)
                break
        if t_val is None and isinstance(sample.get("utc"), str):
            try:
                t_val = datetime.fromisoformat(sample["utc"].replace("Z", "+00:00")).timestamp()
            except ValueError:
                t_val = None

        mem_mib: float | None = None
        for m_key in ("rss_mib", "working_set_mib", "working_set_mb"):
            raw_m = sample.get(m_key)
            if isinstance(raw_m, (int, float)) and not isinstance(raw_m, bool):
                mem_mib = float(raw_m)
                break
        if mem_mib is None and isinstance(sample.get("rss_bytes"), (int, float)):
            mem_mib = float(sample["rss_bytes"]) / MIB
        if mem_mib is None:
            for nested_key in ("server_process", "server_memory", "memory"):
                nested = sample.get(nested_key)
                if isinstance(nested, dict):
                    if isinstance(nested.get("working_set_mib"), (int, float)):
                        mem_mib = float(nested["working_set_mib"])
                        break
                    if isinstance(nested.get("working_set_mb"), (int, float)):
                        mem_mib = float(nested["working_set_mb"])
                        break
                    if isinstance(nested.get("rss_mib"), (int, float)):
                        mem_mib = float(nested["rss_mib"])
                        break
                    if isinstance(nested.get("rss_bytes"), (int, float)):
                        mem_mib = float(nested["rss_bytes"]) / MIB
                        break

        if t_val is not None and mem_mib is not None:
            post_warmup.append((t_val, mem_mib))

    post_warmup.sort(key=lambda pair: pair[0])
    n = len(post_warmup)
    span_s = (post_warmup[-1][0] - post_warmup[0][0]) if n >= 2 else 0.0

    if n < int(min_post_warmup_samples) or span_s < float(min_span_seconds):
        return {
            "post_warmup_samples": n,
            "min_post_warmup_samples": int(min_post_warmup_samples),
            "span_seconds": round(span_s, 3),
            "min_span_seconds": float(min_span_seconds),
            "sample_size_sufficient": False,
            "slope_mib_per_hour": None,
            "slope_mib_per_hour_threshold": float(slope_mib_per_hour_threshold),
            "r_squared": None,
            "non_decreasing_step_ratio": None,
            "leak_claimed": False,
            "verdict": "insufficient_sample_size",
        }

    t0 = post_warmup[0][0]
    xs = [(t - t0) / 3600.0 for t, _ in post_warmup]
    ys = [m for _, m in post_warmup]
    mean_x = statistics.mean(xs)
    mean_y = statistics.mean(ys)
    ss_xx = sum((x - mean_x) ** 2 for x in xs)
    ss_yy = sum((y - mean_y) ** 2 for y in ys)
    ss_xy = sum((x - mean_x) * (y - mean_y) for x, y in zip(xs, ys))
    slope = (ss_xy / ss_xx) if ss_xx > 0.0 else 0.0
    r_sq = ((ss_xy ** 2) / (ss_xx * ss_yy)) if (ss_xx > 0.0 and ss_yy > 0.0) else 0.0
    non_dec_steps = sum(1 for idx in range(n - 1) if ys[idx + 1] >= ys[idx] - 1e-6)
    non_dec_ratio = non_dec_steps / max(1, n - 1)
    mid = n // 2
    sustained_positive = (
        ys[-1] > ys[0]
        and statistics.mean(ys[mid:]) > statistics.mean(ys[:mid])
        and non_dec_ratio >= 0.75
        and r_sq >= 0.60
    )
    leak_claimed = bool(sustained_positive and slope >= float(slope_mib_per_hour_threshold))

    return {
        "post_warmup_samples": n,
        "min_post_warmup_samples": int(min_post_warmup_samples),
        "span_seconds": round(span_s, 3),
        "min_span_seconds": float(min_span_seconds),
        "sample_size_sufficient": True,
        "slope_mib_per_hour": round(slope, 3),
        "slope_mib_per_hour_threshold": float(slope_mib_per_hour_threshold),
        "r_squared": round(r_sq, 4),
        "non_decreasing_step_ratio": round(non_dec_ratio, 4),
        "sustained_monotonic_growth": sustained_positive,
        "leak_claimed": leak_claimed,
        "verdict": "memory_leak_detected" if leak_claimed else "no_memory_leak_detected",
    }


_CAMPAIGN_KEY_RE = re.compile(
    r"^(?P<stage>[^/]+)/(?P<label>[^/]+)/(?P<slug>.+)-(?P<device>cpu|cuda|metal|vulkan)-ctx(?P<ctx>\d+)-(?P<kv>[^-]+)-cache(?P<cache>[01])$"
)


def _enumerate_expected_campaign_cells(
    model_slugs: list[str],
    device_names: list[str],
) -> list[dict[str, Any]]:
    cells: list[dict[str, Any]] = []
    for stage in CAMPAIGN_STAGE_ORDER:
        if stage == "baseline":
            for slug in model_slugs:
                for dev in device_names:
                    cells.append(
                        {
                            "stage": "baseline",
                            "label": "direct",
                            "slug": slug,
                            "device": dev,
                            "context": 32768,
                            "kv_mode": "q8_0",
                            "prefix_cache": True,
                            "canonical_key": f"baseline/direct/{slug}-{dev}-ctx32768-q8_0-cache1",
                        }
                    )
        elif stage == "kv":
            for slug in model_slugs:
                for dev in device_names:
                    for kv_m in CANONICAL_KV_MODES:
                        cells.append(
                            {
                                "stage": "kv",
                                "label": "all-modes",
                                "slug": slug,
                                "device": dev,
                                "context": 4096,
                                "kv_mode": kv_m,
                                "prefix_cache": True,
                                "canonical_key": f"kv/all-modes/{slug}-{dev}-ctx4096-{kv_m}-cache1",
                            }
                        )
        elif stage == "agents":
            for slug in model_slugs:
                for dev in device_names:
                    cells.append(
                        {
                            "stage": "agents",
                            "label": "read-edit",
                            "slug": slug,
                            "device": dev,
                            "context": 32768,
                            "kv_mode": "q8_0",
                            "prefix_cache": True,
                            "canonical_key": f"agents/read-edit/{slug}-{dev}-ctx32768-q8_0-cache1",
                        }
                    )
        elif stage == "settings":
            for slug in model_slugs:
                for dev in device_names:
                    cells.append(
                        {
                            "stage": "settings",
                            "label": "effort",
                            "slug": slug,
                            "device": dev,
                            "context": 32768,
                            "kv_mode": "q8_0",
                            "prefix_cache": True,
                            "canonical_key": f"settings/effort/{slug}-{dev}-ctx32768-q8_0-cache1",
                        }
                    )
        elif stage == "cache":
            for slug in model_slugs:
                for dev in device_names:
                    for p_cache in (True, False):
                        lbl = "cache-true" if p_cache else "cache-false"
                        cells.append(
                            {
                                "stage": "cache",
                                "label": lbl,
                                "slug": slug,
                                "device": dev,
                                "context": 32768,
                                "kv_mode": "q8_0",
                                "prefix_cache": p_cache,
                                "canonical_key": f"cache/{lbl}/{slug}-{dev}-ctx32768-q8_0-cache{int(p_cache)}",
                            }
                        )
        elif stage == "context":
            for slug in model_slugs:
                for dev in device_names:
                    for kv_m in ("q8_0", "turboquant"):
                        cells.append(
                            {
                                "stage": "context",
                                "label": "capacity-depth",
                                "slug": slug,
                                "device": dev,
                                "context": 32768,
                                "kv_mode": kv_m,
                                "prefix_cache": True,
                                "canonical_key": f"context/capacity-depth/{slug}-{dev}-ctx32768-{kv_m}-cache1",
                            }
                        )
        elif stage == "sustained":
            for slug in model_slugs:
                for dev in device_names:
                    cells.append(
                        {
                            "stage": "sustained",
                            "label": "user-workflows",
                            "slug": slug,
                            "device": dev,
                            "context": 32768,
                            "kv_mode": "q8_0",
                            "prefix_cache": True,
                            "canonical_key": f"sustained/user-workflows/{slug}-{dev}-ctx32768-q8_0-cache1",
                        }
                    )
    return cells


def build_campaign_coverage_ledger(
    run_index: dict[str, Any] | None = None,
    models: list[Any] | tuple[Any, ...] | None = None,
    devices: list[str] | tuple[str, ...] | None = None,
) -> dict[str, Any]:
    """Build the 7-stage (192-configuration) campaign coverage ledger separating completed/failed/interrupted/blocked/running/not_run (`P2`)."""
    raw_models = list(models) if models is not None else list(CANONICAL_RELEASE_MODELS)
    model_slugs = [
        str(m["slug"] if isinstance(m, dict) else m).strip().lower()
        for m in raw_models
    ]
    device_names = [
        str(d).strip().lower()
        for d in (devices if devices is not None else ("cpu", "cuda"))
    ]

    expected_cells = _enumerate_expected_campaign_cells(model_slugs, device_names)
    cell_by_identity: dict[tuple[str, str, str, str, bool], dict[str, Any]] = {}
    unmatched_by_stage: dict[str, list[dict[str, Any]]] = {st: [] for st in CAMPAIGN_STAGE_ORDER}
    for cell in expected_cells:
        cell_copy = dict(cell)
        cell_copy["status"] = "not_run"
        cell_copy["recorded_key"] = None
        cell_copy["receipt_path"] = None
        ident = (
            cell_copy["stage"],
            cell_copy["slug"],
            cell_copy["device"],
            cell_copy["kv_mode"],
            bool(cell_copy["prefix_cache"]),
        )
        cell_by_identity[ident] = cell_copy
        unmatched_by_stage[cell_copy["stage"]].append(cell_copy)

    raw_runs: dict[str, Any] = {}
    if isinstance(run_index, dict):
        raw_runs = run_index.get("runs") if isinstance(run_index.get("runs"), dict) else run_index

    valid_statuses = {"completed", "failed", "interrupted", "blocked", "running", "not_run"}
    fallback_entries: list[tuple[str, str, dict[str, Any]]] = []
    for key, raw_item in (raw_runs or {}).items():
        if not isinstance(raw_item, dict):
            continue
        m = _CAMPAIGN_KEY_RE.match(str(key))
        status_raw = str(raw_item.get("status") or "not_run").strip().lower()
        norm_status = status_raw if status_raw in valid_statuses else "failed"
        if m:
            ident = (
                m.group("stage").lower(),
                m.group("slug").lower(),
                m.group("device").lower(),
                m.group("kv").lower(),
                m.group("cache") == "1",
            )
            target_cell = cell_by_identity.get(ident)
            if target_cell is not None:
                target_cell["status"] = norm_status
                target_cell["recorded_key"] = str(key)
                target_cell["context"] = int(m.group("ctx"))
                target_cell["receipt_path"] = raw_item.get("receipt_path")
                if target_cell in unmatched_by_stage[target_cell["stage"]]:
                    unmatched_by_stage[target_cell["stage"]].remove(target_cell)
                continue
        stage_prefix = str(key).split("/", 1)[0].strip().lower()
        if stage_prefix in unmatched_by_stage:
            fallback_entries.append((stage_prefix, str(key), raw_item))

    for stage_prefix, key, raw_item in fallback_entries:
        pool = unmatched_by_stage.get(stage_prefix) or []
        if not pool:
            continue
        slot = pool.pop(0)
        status_raw = str(raw_item.get("status") or "not_run").strip().lower()
        slot["status"] = status_raw if status_raw in valid_statuses else "failed"
        slot["recorded_key"] = key
        slot["receipt_path"] = raw_item.get("receipt_path")

    stages_summary: dict[str, dict[str, int]] = {}
    totals: Counter[str] = Counter()
    all_cells_ordered = list(cell_by_identity.values())

    for stage in CAMPAIGN_STAGE_ORDER:
        st_cells = [c for c in all_cells_ordered if c["stage"] == stage]
        st_counts = Counter(c["status"] for c in st_cells)
        exp_n = len(st_cells)
        comp_n = st_counts.get("completed", 0)
        fail_n = st_counts.get("failed", 0)
        intr_n = st_counts.get("interrupted", 0)
        blk_n = st_counts.get("blocked", 0)
        run_n = st_counts.get("running", 0)
        not_run_n = st_counts.get("not_run", 0)
        rem_n = not_run_n + intr_n + run_n
        stages_summary[stage] = {
            "expected": exp_n,
            "completed": comp_n,
            "failed": fail_n,
            "interrupted": intr_n,
            "blocked": blk_n,
            "running": run_n,
            "not_run": not_run_n,
            "remaining": rem_n,
        }
        totals["expected"] += exp_n
        totals["completed"] += comp_n
        totals["failed"] += fail_n
        totals["interrupted"] += intr_n
        totals["blocked"] += blk_n
        totals["running"] += run_n
        totals["not_run"] += not_run_n

    remaining_cells = [
        c for c in all_cells_ordered if c["status"] in ("not_run", "interrupted", "running")
    ]
    remaining_count = len(remaining_cells)

    return {
        "schema_version": "selfware-campaign-coverage-ledger-v1",
        "canonical_expected_counts": dict(CAMPAIGN_STAGE_EXPECTED_COUNTS),
        "models": model_slugs,
        "devices": device_names,
        "stages": stages_summary,
        "total_expected": totals["expected"],
        "completed_configurations": totals["completed"],
        "failed_configurations": totals["failed"],
        "interrupted_configurations": totals["interrupted"],
        "blocked_configurations": totals["blocked"],
        "running_configurations": totals["running"],
        "not_run_configurations": totals["not_run"],
        "unrun_or_interrupted_configurations": totals["not_run"] + totals["interrupted"],
        "remaining_configurations": remaining_count,
        "model_failure_count": totals["failed"],
        "not_run_scored_as_failure": False,
        "interrupted_scored_as_failure": False,
        "matrix_exhaustive": remaining_count == 0 and totals["expected"] > 0,
        "cells": all_cells_ordered,
        "remaining_cells": remaining_cells,
    }


def _atomic_write_json(path: Path, obj: dict[str, Any]) -> None:
    path = Path(path)
    path.parent.mkdir(parents=True, exist_ok=True)
    tmp = path.with_suffix(path.suffix + ".tmp")
    tmp.write_text(json.dumps(obj, indent=2) + "\n", encoding="utf-8")
    os.replace(tmp, path)


def execute_resumable_campaign(
    run_index_path: Path,
    *,
    stages: list[str] | tuple[str, ...] | None = None,
    models: list[Any] | tuple[Any, ...] | None = None,
    devices: list[str] | tuple[str, ...] | None = None,
    cell_runner: Any | None = None,
    dry_run: bool = False,
) -> dict[str, Any]:
    """Deterministically resume and execute remaining (`not_run` / `interrupted`) campaign cells (`P2`)."""
    idx_path = Path(run_index_path)
    if idx_path.is_file():
        raw_index = json.loads(idx_path.read_text(encoding="utf-8-sig"))
    else:
        raw_index = {"runs": {}}
    if "runs" not in raw_index or not isinstance(raw_index["runs"], dict):
        raw_index = {"runs": dict(raw_index) if isinstance(raw_index, dict) else {}}

    selected_stages = [
        s.strip().lower()
        for s in (stages if stages is not None else CAMPAIGN_STAGE_ORDER)
        if str(s).strip()
    ]
    for st in selected_stages:
        if st not in CAMPAIGN_STAGE_EXPECTED_COUNTS:
            raise ValueError(f"Unknown campaign stage {st!r}; valid stages: {CAMPAIGN_STAGE_ORDER}")

    ledger_before = build_campaign_coverage_ledger(raw_index, models=models, devices=devices)
    queue = [c for c in ledger_before["remaining_cells"] if c["stage"] in selected_stages]

    if dry_run or cell_runner is None:
        return {
            "dry_run": True,
            "selected_stages": selected_stages,
            "remaining_in_selected_stages": len(queue),
            "executed_cells": [],
            "ledger_before": ledger_before,
            "ledger_after": ledger_before,
        }

    executed: list[dict[str, Any]] = []
    for cell in queue:
        run_key = cell["recorded_key"] or cell["canonical_key"]
        existing_entry = raw_index["runs"].get(run_key) or {}
        raw_index["runs"][run_key] = {
            **existing_entry,
            "status": "running",
            "updated_utc": datetime.now(timezone.utc).isoformat(),
        }
        _atomic_write_json(idx_path, raw_index)

        outcome = cell_runner(dict(cell))
        if isinstance(outcome, dict):
            new_status = str(outcome.get("status") or "completed").strip().lower()
            receipt_path = outcome.get("receipt_path") or existing_entry.get("receipt_path")
        elif isinstance(outcome, str):
            new_status = outcome.strip().lower()
            receipt_path = existing_entry.get("receipt_path")
        else:
            new_status = "completed" if bool(outcome) else "failed"
            receipt_path = existing_entry.get("receipt_path")

        raw_index["runs"][run_key] = {
            "status": new_status,
            "receipt_path": receipt_path,
            "updated_utc": datetime.now(timezone.utc).isoformat(),
        }
        _atomic_write_json(idx_path, raw_index)
        executed.append({"key": run_key, "stage": cell["stage"], "status": new_status})
        if new_status == "interrupted":
            break

    ledger_after = build_campaign_coverage_ledger(raw_index, models=models, devices=devices)
    return {
        "dry_run": False,
        "selected_stages": selected_stages,
        "executed_count": len(executed),
        "executed_cells": executed,
        "ledger_before": ledger_before,
        "ledger_after": ledger_after,
    }


def generate_varied_direct_cases(cycle_index: int, seed: int = 20261228) -> list[dict[str, Any]]:
    """Generate held-out varied direct cases per cycle instead of repeating identical literals."""
    rng = random.Random(seed + cycle_index * 7919)
    a = rng.randint(13, 47)
    b = rng.randint(19, 53)
    product = str(a * b)
    recall_token = f"SENTINEL-{rng.randrange(16**4):04X}-{cycle_index:03d}"
    cities = [
        ("Lisbon", "Portugal", 19),
        ("Kyoto", "Japan", 14),
        ("Oslo", "Norway", 4),
        ("Santiago", "Chile", 24),
        ("Zurich", "Switzerland", 11),
    ]
    city, country, temp_c = cities[cycle_index % len(cities)]
    ack_tokens = ["OK", "READY_ACK", "PONG_OK", "VERIFIED_OK"]
    ack = ack_tokens[cycle_index % len(ack_tokens)]

    return [
        {
            "id": f"c{cycle_index:03d}_exact_ack",
            "category": "exact_reply",
            "payload": {
                "messages": [
                    {
                        "role": "user",
                        "content": f"Reply with only {ack} and no trailing newline or extra text.",
                    }
                ],
                "max_tokens": 64,
                "temperature": 0.0,
            },
            "expected_exact": ack,
        },
        {
            "id": f"c{cycle_index:03d}_arithmetic_{a}x{b}",
            "category": "arithmetic",
            "payload": {
                "messages": [
                    {
                        "role": "user",
                        "content": f"Compute {a} * {b}. Return only the integer result with no trailing newline or explanation.",
                    }
                ],
                "max_tokens": 64,
                "temperature": 0.0,
            },
            "expected_exact": product,
        },
        {
            "id": f"c{cycle_index:03d}_multi_turn_recall",
            "category": "multi_turn_recall",
            "payload": {
                "messages": [
                    {"role": "user", "content": f"Store this token in memory: {recall_token}. Reply OK."},
                    {"role": "assistant", "content": "OK"},
                    {
                        "role": "user",
                        "content": "Output only the exact token you stored in memory, nothing else.",
                    },
                ],
                "max_tokens": 64,
                "temperature": 0.0,
            },
            "expected_exact": recall_token,
        },
        {
            "id": f"c{cycle_index:03d}_strict_schema_flat",
            "category": "strict_json_schema",
            "stratum": "flat_object",
            "payload": {
                "messages": [
                    {
                        "role": "user",
                        "content": f"Return JSON for city {city}, country {country}, temperature {temp_c}.",
                    }
                ],
                "response_format": {
                    "type": "json_schema",
                    "json_schema": {
                        "name": "city_report",
                        "strict": True,
                        "schema": {
                            "type": "object",
                            "properties": {
                                "city": {"type": "string"},
                                "country": {"type": "string"},
                                "temperature": {"type": "integer"},
                            },
                            "required": ["city", "country", "temperature"],
                            "additionalProperties": False,
                        },
                    },
                },
                "max_tokens": 96,
                "temperature": 0.0,
            },
            "expected_json": {"city": city, "country": country, "temperature": temp_c},
        },
    ]


def generate_stratified_long_context_cases(
    seed: int = 9042,
    row_counts: tuple[int, ...] = (100, 300, 600),
) -> list[dict[str, Any]]:
    """Generate stratified long-context needle cases across row counts and needle depths (`v3 Item 5`)."""
    rng = random.Random(seed)
    cases: list[dict[str, Any]] = []
    for row_count in row_counts:
        for depth_label, ratio in (("early_10pct", 0.10), ("mid_50pct", 0.50), ("late_90pct", 0.90)):
            target_idx = max(1, min(row_count - 2, int(row_count * ratio)))
            needle_code = f"LC-{row_count}-{depth_label.upper()}-{rng.randrange(16**4):04X}"
            target_key = f"ROW-{target_idx:04d}"
            lines = ["AUDIT_LEDGER_V4:"]
            for i in range(row_count):
                code = needle_code if i == target_idx else f"NOISE-{i:04d}-{(i * 37) % 997:03d}"
                lines.append(f"ROW-{i:04d} | status=archived | voucher={code}")
            lines.append(
                f"\nQuestion: What is the exact voucher value for {target_key}? Return only the voucher code with no trailing newline or explanation."
            )
            cases.append(
                {
                    "id": f"long_ctx_{row_count}_{depth_label}",
                    "category": "stratified_long_context",
                    "stratum": {"rows": row_count, "depth": depth_label, "target_row": target_idx},
                    "payload": {
                        "messages": [{"role": "user", "content": "\n".join(lines)}],
                        "max_tokens": 64,
                        "temperature": 0.0,
                    },
                    "expected_exact": needle_code,
                }
            )
    return cases


def generate_stratified_schema_cases(cycle_index: int = 0) -> list[dict[str, Any]]:
    """Generate nested/enum JSON schema strata with `additionalProperties: False` (`v3 Item 7`)."""
    sev = ["low", "medium", "high"][cycle_index % 3]
    port = 8080 + (cycle_index % 17)
    return [
        {
            "id": f"schema_nested_enum_{cycle_index:03d}",
            "category": "strict_json_schema",
            "stratum": "nested_enum",
            "payload": {
                "messages": [
                    {
                        "role": "user",
                        "content": f"Return JSON with service 'api-gw', severity '{sev}', and endpoint port {port}.",
                    }
                ],
                "response_format": {
                    "type": "json_schema",
                    "json_schema": {
                        "name": "service_alert",
                        "strict": True,
                        "schema": {
                            "type": "object",
                            "properties": {
                                "service": {"type": "string"},
                                "severity": {"type": "string", "enum": ["low", "medium", "high"]},
                                "endpoint": {
                                    "type": "object",
                                    "properties": {"port": {"type": "integer"}},
                                    "required": ["port"],
                                    "additionalProperties": False,
                                },
                            },
                            "required": ["service", "severity", "endpoint"],
                            "additionalProperties": False,
                        },
                    },
                },
                "max_tokens": 128,
                "temperature": 0.0,
            },
            "expected_json": {
                "service": "api-gw",
                "severity": sev,
                "endpoint": {"port": port},
            },
        }
    ]


def build_multifile_edit_fixture(workspace: Path, holdout_dir: Path) -> dict[str, Any]:
    """Backwards-compatible cycle-0 multi-file `billing` fixture (`v3 Item 5`)."""
    return build_varied_multifile_edit_fixture(0, workspace, holdout_dir)


def build_varied_multifile_edit_fixture(
    cycle_index: int,
    workspace: Path,
    holdout_dir: Path,
) -> dict[str, Any]:
    """Create varied cycle-seeded multi-file Python packages & isolated holdout tests (`v4 Item 3`)."""
    variant = cycle_index % 4
    holdout_dir.mkdir(parents=True, exist_ok=True)

    if variant == 0:
        bps = 500 if cycle_index == 0 else (250 + (cycle_index % 6) * 100)
        ack = "MULTIFILE_EDIT_OK" if cycle_index == 0 else f"BILLING_C{cycle_index:03d}_OK"
        pkg = workspace / "billing"
        pkg.mkdir(parents=True, exist_ok=True)
        (pkg / "__init__.py").write_text("from .checkout import final_total_cents\n", encoding="utf-8")
        (pkg / "discount.py").write_text(
            f"def discount_basis_points() -> int:\n    # BUG: currently 0 bps instead of {bps} bps\n    return 0\n",
            encoding="utf-8",
        )
        (pkg / "checkout.py").write_text(
            "from .discount import discount_basis_points\n\n"
            "def final_total_cents(subtotal_cents: int, tax_cents: int) -> int:\n"
            "    bps = discount_basis_points()\n"
            "    discounted = subtotal_cents - (subtotal_cents * bps) // 10_000\n"
            "    # BUG: forgot to add tax_cents\n"
            "    return discounted\n",
            encoding="utf-8",
        )
        exp_1 = 10_000 - (10_000 * bps) // 10_000 + 350
        exp_2 = 2_000 - (2_000 * bps) // 10_000 + 100
        oracle = holdout_dir / f"test_billing_holdout_c{cycle_index:03d}.py"
        oracle.write_text(
            "import sys\nimport unittest\n"
            f"sys.path.insert(0, {str(workspace)!r})\n"
            "from billing import final_total_cents\n\n"
            "class BillingHoldoutTest(unittest.TestCase):\n"
            "    def test_discount_and_tax_applied(self):\n"
            f"        self.assertEqual(final_total_cents(10_000, 350), {exp_1})\n"
            f"        self.assertEqual(final_total_cents(2_000, 100), {exp_2})\n\n"
            "if __name__ == '__main__':\n"
            "    unittest.main()\n",
            encoding="utf-8",
        )
        return {
            "variant": "billing_2file",
            "task": (
                f"Fix two bugs in the `billing` package using `file_edit`: "
                f"(1) in `billing/discount.py`, make `discount_basis_points()` return `{bps}` instead of `0`; "
                f"(2) in `billing/checkout.py`, make `final_total_cents` return `discounted + tax_cents`. "
                f"Verify by reading the files back with `file_read`, then reply with only `{ack}`."
            ),
            "oracle_script": str(oracle),
            "target_files": ["billing/discount.py", "billing/checkout.py"],
            "expected_exact": ack,
        }

    if variant == 1:
        safety_floor = 15 + (cycle_index % 5) * 5
        ack = f"INVENTORY_C{cycle_index:03d}_OK"
        pkg = workspace / "inventory"
        pkg.mkdir(parents=True, exist_ok=True)
        (pkg / "__init__.py").write_text("from .alert import reorder_deficit\n", encoding="utf-8")
        (pkg / "policy.py").write_text(
            f"def safety_stock_floor() -> int:\n    # BUG: wrong floor 0 instead of {safety_floor}\n    return 0\n",
            encoding="utf-8",
        )
        (pkg / "ledger.py").write_text(
            "def available_units(on_hand: int, reserved: int) -> int:\n"
            "    # BUG: adds reserved instead of subtracting reserved\n"
            "    return on_hand + reserved\n",
            encoding="utf-8",
        )
        (pkg / "alert.py").write_text(
            "from .ledger import available_units\n"
            "from .policy import safety_stock_floor\n\n"
            "def reorder_deficit(on_hand: int, reserved: int) -> int:\n"
            "    avail = available_units(on_hand, reserved)\n"
            "    floor = safety_stock_floor()\n"
            "    return max(0, floor - avail)\n",
            encoding="utf-8",
        )
        exp_def = max(0, safety_floor - (20 - 12))
        oracle = holdout_dir / f"test_inventory_holdout_c{cycle_index:03d}.py"
        oracle.write_text(
            "import sys\nimport unittest\n"
            f"sys.path.insert(0, {str(workspace)!r})\n"
            "from inventory import reorder_deficit\n\n"
            "class InventoryHoldoutTest(unittest.TestCase):\n"
            "    def test_reorder_deficit(self):\n"
            f"        self.assertEqual(reorder_deficit(20, 12), {exp_def})\n"
            "        self.assertEqual(reorder_deficit(100, 5), 0)\n\n"
            "if __name__ == '__main__':\n"
            "    unittest.main()\n",
            encoding="utf-8",
        )
        return {
            "variant": "inventory_3file",
            "task": (
                f"Fix two bugs in the `inventory` package using `file_edit`: "
                f"(1) in `inventory/policy.py`, make `safety_stock_floor()` return `{safety_floor}` instead of `0`; "
                f"(2) in `inventory/ledger.py`, make `available_units(on_hand, reserved)` return `on_hand - reserved` instead of `on_hand + reserved`. "
                f"Verify by reading the files back with `file_read`, then reply with only `{ack}`."
            ),
            "oracle_script": str(oracle),
            "target_files": ["inventory/policy.py", "inventory/ledger.py"],
            "expected_exact": ack,
        }

    if variant == 2:
        scale_ms = 1000
        ack = f"TELEMETRY_C{cycle_index:03d}_OK"
        pkg = workspace / "telemetry"
        pkg.mkdir(parents=True, exist_ok=True)
        (pkg / "__init__.py").write_text("from .summary import total_within_sla_ms\n", encoding="utf-8")
        (pkg / "units.py").write_text(
            f"def seconds_to_ms(sec: int) -> int:\n    # BUG: multiplied by 100 instead of {scale_ms}\n    return sec * 100\n",
            encoding="utf-8",
        )
        (pkg / "summary.py").write_text(
            "from .units import seconds_to_ms\n\n"
            "def total_within_sla_ms(samples_ms: list[int], sla_seconds: int) -> int:\n"
            "    limit = seconds_to_ms(sla_seconds)\n"
            "    # BUG: used strict `<` instead of `<=`\n"
            "    return sum(x for x in samples_ms if x < limit)\n",
            encoding="utf-8",
        )
        oracle = holdout_dir / f"test_telemetry_holdout_c{cycle_index:03d}.py"
        oracle.write_text(
            "import sys\nimport unittest\n"
            f"sys.path.insert(0, {str(workspace)!r})\n"
            "from telemetry import total_within_sla_ms\n\n"
            "class TelemetryHoldoutTest(unittest.TestCase):\n"
            "    def test_inclusive_sla_ms(self):\n"
            "        self.assertEqual(total_within_sla_ms([500, 2000, 2500], 2), 2500)\n\n"
            "if __name__ == '__main__':\n"
            "    unittest.main()\n",
            encoding="utf-8",
        )
        return {
            "variant": "telemetry_2file",
            "task": (
                f"Fix two bugs in the `telemetry` package using `file_edit`: "
                f"(1) in `telemetry/units.py`, make `seconds_to_ms(sec)` return `sec * {scale_ms}` instead of `sec * 100`; "
                f"(2) in `telemetry/summary.py`, make `total_within_sla_ms` filter with `x <= limit` instead of `x < limit`. "
                f"Verify by reading the files back with `file_read`, then reply with only `{ack}`."
            ),
            "oracle_script": str(oracle),
            "target_files": ["telemetry/units.py", "telemetry/summary.py"],
            "expected_exact": ack,
        }

    cap_ms = 8000 + (cycle_index % 4) * 1000
    ack = f"SCHEDULER_C{cycle_index:03d}_OK"
    pkg = workspace / "scheduler"
    pkg.mkdir(parents=True, exist_ok=True)
    (pkg / "__init__.py").write_text("from .retry import next_delay_ms\n", encoding="utf-8")
    (pkg / "limits.py").write_text(
        f"def max_backoff_ms() -> int:\n    # BUG: cap set to 100 instead of {cap_ms}\n    return 100\n",
        encoding="utf-8",
    )
    (pkg / "retry.py").write_text(
        "from .limits import max_backoff_ms\n\n"
        "def next_delay_ms(base_ms: int, attempt: int) -> int:\n"
        "    raw = base_ms * (2 ** attempt)\n"
        "    # BUG: used max() instead of min() against max_backoff_ms()\n"
        "    return max(raw, max_backoff_ms())\n",
        encoding="utf-8",
    )
    oracle = holdout_dir / f"test_scheduler_holdout_c{cycle_index:03d}.py"
    oracle.write_text(
        "import sys\nimport unittest\n"
        f"sys.path.insert(0, {str(workspace)!r})\n"
        "from scheduler import next_delay_ms\n\n"
        "class SchedulerHoldoutTest(unittest.TestCase):\n"
        "    def test_capped_exponential_backoff(self):\n"
        "        self.assertEqual(next_delay_ms(500, 1), 1000)\n"
        f"        self.assertEqual(next_delay_ms(500, 8), {cap_ms})\n\n"
        "if __name__ == '__main__':\n"
        "    unittest.main()\n",
        encoding="utf-8",
    )
    return {
        "variant": "scheduler_2file",
        "task": (
            f"Fix two bugs in the `scheduler` package using `file_edit`: "
            f"(1) in `scheduler/limits.py`, make `max_backoff_ms()` return `{cap_ms}` instead of `100`; "
            f"(2) in `scheduler/retry.py`, make `next_delay_ms` return `min(raw, max_backoff_ms())` instead of `max(raw, max_backoff_ms())`. "
            f"Verify by reading the files back with `file_read`, then reply with only `{ack}`."
        ),
        "oracle_script": str(oracle),
        "target_files": ["scheduler/limits.py", "scheduler/retry.py"],
        "expected_exact": ack,
    }


def _models_match_requested(requested_model: str, actual_model: str) -> bool:
    if _bound_model_matches(requested_model, actual_model) or _bound_model_matches(
        actual_model, requested_model
    ):
        return True
    req_low = requested_model.strip().lower().replace("_", "-")
    act_low = actual_model.strip().lower().replace("_", "-")
    if not req_low or not act_low:
        return False
    if req_low == act_low:
        return True
    for family in ("bonsai", "inkling", "functiongemma", "gemma"):
        if family in req_low and family not in act_low:
            return False
    if "lfm3" in req_low and not any(m in act_low for m in ("lfm3", "lfm-3", "lfm 3")):
        return False
    req_stem = Path(req_low).stem
    act_stem = Path(act_low).stem
    return req_stem == act_stem or req_stem in act_stem or act_stem in req_stem


def inspect_timeout_checkpoints_and_receipts(
    home_dir: Path | None,
    workspace_dir: Path | None,
) -> dict[str, Any]:
    """Inspect persisted `TaskCheckpoint` & `.selfware/mutation_receipts/` on disk (`Item 8`)."""
    forensics: dict[str, Any] = {
        "inspected": True,
        "checkpoint_found": False,
        "checkpoint_count": 0,
        "latest_task_id": None,
        "checkpoint_status": None,
        "checkpoint_iteration": 0,
        "checkpoint_file_path": None,
        "checkpoint_source_path": None,
        "tool_calls_completed": 0,
        "mutating_tool_calls_completed": 0,
        "turn_attributions": [],
        "reconciled_mutations": [],
        "mutation_receipt_files": [],
    }
    mutating_names = {
        "file_edit",
        "file_write",
        "file_multi_edit",
        "file_fim_edit",
        "patch_apply",
    }
    if home_dir and home_dir.is_dir():
        cp_root = home_dir / ".selfware" / "checkpoints"
        if cp_root.is_dir():
            candidates = sorted(
                (p for p in cp_root.rglob("*.json") if not p.name.endswith(".tmp")),
                key=lambda p: p.stat().st_mtime,
            )
            parsed_cps: list[tuple[Path, dict[str, Any]]] = []
            for p in candidates:
                try:
                    obj = json.loads(p.read_text(encoding="utf-8"))
                    if isinstance(obj, dict) and ("task_id" in obj or isinstance(obj.get("payload"), dict)):
                        parsed_cps.append((p, obj))
                except Exception:
                    continue
            forensics["checkpoint_count"] = len(parsed_cps)
            if parsed_cps:
                latest_path, raw_latest = parsed_cps[-1]
                latest = (
                    raw_latest["payload"]
                    if "task_id" not in raw_latest and isinstance(raw_latest.get("payload"), dict)
                    else raw_latest
                )
                tcs = latest.get("tool_calls") if isinstance(latest.get("tool_calls"), list) else []
                task_id_val = latest.get("task_id")
                forensics["checkpoint_found"] = True
                forensics["latest_task_id"] = task_id_val
                forensics["checkpoint_file_path"] = str(latest_path)
                if task_id_val and latest_path.stem == str(task_id_val):
                    forensics["checkpoint_source_path"] = str(latest_path)
                forensics["checkpoint_status"] = latest.get("status")
                forensics["checkpoint_iteration"] = int(latest.get("iteration") or 0)
                forensics["tool_calls_completed"] = sum(
                    1 for tc in tcs if isinstance(tc, dict) and tc.get("success") is True
                )
                forensics["mutating_tool_calls_completed"] = sum(
                    1
                    for tc in tcs
                    if isinstance(tc, dict)
                    and tc.get("success") is True
                    and str(tc.get("tool_name") or "") in mutating_names
                )
                if isinstance(latest.get("turn_attributions"), list):
                    forensics["turn_attributions"] = latest["turn_attributions"]
                if isinstance(latest.get("reconciled_mutations"), list):
                    forensics["reconciled_mutations"] = latest["reconciled_mutations"]

    if workspace_dir and workspace_dir.is_dir():
        mr_dir = workspace_dir / ".selfware" / "mutation_receipts"
        if mr_dir.is_dir():
            for p in sorted(mr_dir.glob("*.json")):
                try:
                    forensics["mutation_receipt_files"].append(json.loads(p.read_text(encoding="utf-8")))
                except Exception:
                    continue
    return forensics


def _list_process_group_pids(pgid: int) -> list[int]:
    if pgid <= 0 or platform.system().lower() == "windows":
        return []
    try:
        out = subprocess.run(
            ["ps", "-eo", "pid=,pgid="],
            capture_output=True,
            text=True,
            timeout=5,
            check=False,
        )
        pids: list[int] = []
        for ln in out.stdout.splitlines():
            parts = ln.split()
            if len(parts) == 2 and parts[0].isdigit() and parts[1].isdigit():
                if int(parts[1]) == pgid:
                    pids.append(int(parts[0]))
        return pids
    except Exception:
        return []


def wait_for_server_slot_idle(base_v1: str, timeout_secs: float = 15.0) -> dict[str, Any]:
    """Wait until single-slot `selfware engine serve` clears any cancelled `active_request` (`Item 8`)."""
    root = base_v1.rstrip("/")
    if root.endswith("/v1"):
        root = root[:-3]
    deadline = time.time() + max(0.5, timeout_secs)
    last_active: Any = "unprobed"
    while time.time() < deadline:
        try:
            health = http_get_json(f"{root}/health", timeout=4.0)
            active = health.get("active_request")
            last_active = active
            if not active or (isinstance(active, dict) and not active.get("in_progress", True)):
                return {"drained": True, "active_request": active}
        except Exception as exc:
            last_active = f"health_error: {exc}"
        time.sleep(0.25)
    return {"drained": False, "active_request": last_active}


def run_agent_subprocess_isolated(
    cmd: list[str],
    *,
    env: dict[str, str],
    timeout_secs: int,
    endpoint: str | None = None,
    server_pid: int | None = None,
) -> dict[str, Any]:
    """Run `selfware` in an isolated OS process group with graceful wall-budget & tree reap (`Items 3, 4, 8`)."""
    is_win = platform.system().lower() == "windows"
    popen_kwargs: dict[str, Any] = {
        "stdout": subprocess.PIPE,
        "stderr": subprocess.PIPE,
        "text": True,
        "env": env,
    }
    if is_win:
        popen_kwargs["creationflags"] = getattr(subprocess, "CREATE_NEW_PROCESS_GROUP", 0)
    else:
        popen_kwargs["start_new_session"] = True

    t0 = time.time()
    proc = subprocess.Popen(cmd, **popen_kwargs)
    live_process_attribution = sample_host_and_process_attribution(
        server_pid=server_pid,
        agent_pid=proc.pid,
        is_pre_request_idle_probe=False,
    )
    pgid = proc.pid if not is_win else -1
    timed_out = False
    graceful_sigterm_exited = False
    killed_pids: list[int] = []

    try:
        stdout, stderr = proc.communicate(timeout=timeout_secs)
        rc: int | None = proc.returncode
    except subprocess.TimeoutExpired:
        timed_out = True
        # Step 1: Send graceful SIGTERM / CTRL_BREAK_EVENT so `selfware` reconciles checkpoints & prints JSON.
        try:
            if is_win:
                proc.terminate()
            else:
                os.killpg(pgid, signal.SIGTERM)
        except OSError:
            pass
        try:
            stdout, stderr = proc.communicate(timeout=10)
            rc = proc.returncode
            graceful_sigterm_exited = True
        except subprocess.TimeoutExpired:
            # Step 2: Hard tree kill across entire process group / Windows process tree.
            if is_win:
                subprocess.run(
                    ["taskkill", "/PID", str(proc.pid), "/T", "/F"],
                    capture_output=True,
                    text=True,
                    timeout=10,
                    check=False,
                )
            else:
                surviving = _list_process_group_pids(pgid)
                killed_pids.extend(surviving)
                try:
                    os.killpg(pgid, signal.SIGKILL)
                except OSError:
                    proc.kill()
            stdout, stderr = proc.communicate(timeout=5)
            rc = proc.returncode

    # Even on normal exit 0, verify zero background descendants survived in the process group (`Items 3 & 8`).
    leaked_before_sweep = _list_process_group_pids(pgid) if not is_win else []
    if leaked_before_sweep and not is_win:
        killed_pids.extend(leaked_before_sweep)
        try:
            os.killpg(pgid, signal.SIGKILL)
        except OSError:
            pass
        time.sleep(0.1)
    surviving_after_cleanup = _list_process_group_pids(pgid) if not is_win else []

    slot_drain = (
        wait_for_server_slot_idle(endpoint, timeout_secs=15.0)
        if endpoint
        else {"drained": True, "active_request": None}
    )
    elapsed_ms = round((time.time() - t0) * 1000.0, 2)
    return {
        "returncode": rc,
        "agent_pid": proc.pid,
        "timed_out": timed_out,
        "graceful_sigterm_exited": graceful_sigterm_exited,
        "stdout": stdout or "",
        "stderr": stderr or "",
        "elapsed_ms": elapsed_ms,
        "host_and_process_attribution": live_process_attribution,
        "process_tree_cleanup": {
            "isolated_process_group": True,
            "leader_pid": proc.pid,
            "reaped_descendant_pids": sorted(set(killed_pids)),
            "leaked_descendants_on_leader_exit": leaked_before_sweep,
            "surviving_descendant_pids": surviving_after_cleanup,
            "server_slot_drained": bool(slot_drain["drained"]),
            "clean": len(surviving_after_cleanup) == 0 and bool(slot_drain["drained"]),
        },
    }


def _assign_model_quality_label(
    *,
    task_outcome: str,
    turns_completed: int,
    timed_out: bool,
    holdout_passed: bool | None,
    process_tree_cleanup: dict[str, Any] | None,
    checkpoint_forensics: dict[str, Any] | None,
) -> str:
    """Assign `model_quality_label` ONLY after verifying process-tree cleanup & timeout checkpoints (`Item 8`)."""
    if isinstance(process_tree_cleanup, dict) and not process_tree_cleanup.get("clean", True):
        return "unassigned_unclean_process_tree"
    if timed_out and checkpoint_forensics is None:
        return "unassigned_missing_timeout_checkpoint_inspection"
    if task_outcome == "failed_checkpoint_artifact_path_mismatch":
        return "unassigned_checkpoint_artifact_path_mismatch"
    if task_outcome == "failed_read_only_failure_mode_not_none":
        return "invalid_read_only_completion_semantics"
    if task_outcome == "capability_refusal_routed_to_lfm3":
        return "tier_scoped_capability_refusal"
    if task_outcome == "failed_model_substitution":
        return "invalid_unapproved_model_substitution"
    if task_outcome == "approved_fallback_not_primary_eval":
        return "contaminated_by_approved_host_fallback"
    if turns_completed <= 0 or task_outcome == "integration_aborted_not_model_eval":
        return "unassigned_zero_turn_integration_abort"
    if task_outcome == "partial_reconciled_timeout":
        if holdout_passed is True:
            return "wall_budget_exhausted_after_verified_edits"
        return "wall_budget_exhausted_with_reconciled_checkpoint"
    if timed_out:
        return "wall_budget_exhausted_mid_trajectory"
    if task_outcome == "passed":
        return "verified_model_pass"
    if task_outcome == "failed_holdout_tests":
        return "model_edit_failed_holdout_oracle"
    if task_outcome == "failed_output_contract":
        return "model_violated_exact_output_contract"
    return "model_execution_failed"


def _extract_agent_turn_cache_metrics(
    parsed_session: dict[str, Any] | None,
    cp_turns: list[Any] | None = None,
) -> tuple[list[dict[str, Any]], dict[str, Any]]:
    raw_turns: list[Any] = []
    if isinstance(parsed_session, dict):
        if isinstance(parsed_session.get("turns"), list) and parsed_session["turns"]:
            raw_turns = list(parsed_session["turns"])
        elif isinstance(parsed_session.get("turn_attributions"), list):
            raw_turns = list(parsed_session["turn_attributions"])
    if not raw_turns and isinstance(cp_turns, list):
        raw_turns = list(cp_turns)

    turn_metrics: list[dict[str, Any]] = []
    total_reused = 0
    total_eval_prompt = 0
    has_eval_prompt = False
    last_eviction: str | None = None
    for idx, t_item in enumerate(raw_turns, start=1):
        tel = _extract_prefix_cache_telemetry(t_item if isinstance(t_item, dict) else None)
        total_reused += int(tel["prefix_cache_reused_tokens"] or 0)
        if tel["evaluated_prompt_tokens"] is not None:
            total_eval_prompt += int(tel["evaluated_prompt_tokens"])
            has_eval_prompt = True
        if tel["prefix_cache_eviction_reason"]:
            last_eviction = tel["prefix_cache_eviction_reason"]
        turn_metrics.append(
            {
                "turn": idx,
                "prefix_cache_reused_tokens": tel["prefix_cache_reused_tokens"],
                "evaluated_prompt_tokens": tel["evaluated_prompt_tokens"],
                "prefix_cache_eviction_reason": tel["prefix_cache_eviction_reason"],
            }
        )

    session_tel = _extract_prefix_cache_telemetry(parsed_session)
    agg_reused = total_reused if total_reused > 0 else session_tel["prefix_cache_reused_tokens"]
    agg_eval = total_eval_prompt if has_eval_prompt else session_tel["evaluated_prompt_tokens"]
    agg_evict = last_eviction or session_tel["prefix_cache_eviction_reason"]
    return turn_metrics, {
        "prefix_cache_reused_tokens": agg_reused,
        "evaluated_prompt_tokens": agg_eval,
        "prefix_cache_eviction_reason": agg_evict,
    }


def _verify_checkpoint_artifact_dir_match(
    checkpoint_source_path: str | Path | None,
    artifact_dir: str | Path | None,
) -> dict[str, Any]:
    src_str = str(checkpoint_source_path).strip() if checkpoint_source_path is not None else ""
    art_str = str(artifact_dir).strip() if artifact_dir is not None else ""
    if not src_str or not art_str:
        return {
            "checked": False,
            "matched": True,
            "mismatch": False,
            "checkpoint_source_path": src_str or None,
            "artifact_dir": art_str or None,
        }
    src_stem_path = Path(src_str).with_suffix("")
    art_path = Path(art_str)
    matched = (src_stem_path == art_path) or (
        os.path.normcase(str(src_stem_path)) == os.path.normcase(str(art_path))
    )
    return {
        "checked": True,
        "matched": matched,
        "mismatch": not matched,
        "checkpoint_source_path": src_str,
        "expected_artifact_dir": str(src_stem_path),
        "artifact_dir": art_str,
    }


def classify_agent_receipt(
    *,
    requested_model: str,
    expected_gguf_sha256: str,
    compute_backend: str,
    cuda_device_ordinal: int | None,
    process_exit_code: int | None,
    timed_out: bool,
    raw_stdout: str,
    raw_stderr: str = "",
    expected_exact: str | None = None,
    holdout_passed: bool | None = None,
    host_approval_dir: Path | None = None,
    seen_approval_ids: set[str] | None = None,
    checkpoint_forensics: dict[str, Any] | None = None,
    checkpoint_source_path: str | Path | None = None,
    process_tree_cleanup: dict[str, Any] | None = None,
    evidence_dir: Path | None = None,
    episode_id: str | None = None,
) -> dict[str, Any]:
    """Bind model/backend/ordinal/digest/scorer identity with read-only semantics, checkpoint/artifact match & timeout forensics."""
    receipt: dict[str, Any] = {
        "scorer_version": SCORER_VERSION,
        "scorer_sha256": scorer_sha256(),
        "requested_model": requested_model,
        "expected_gguf_sha256": expected_gguf_sha256,
        "expected_compute_backend": compute_backend,
        "expected_cuda_device_ordinal": cuda_device_ordinal,
        "process_exit_code": process_exit_code,
        "harness_status": "ok",
        "fallback_classification": "none",
        "attribution_verified": False,
        "attribution_mismatches": [],
        "prefix_cache_reused_tokens": 0,
        "evaluated_prompt_tokens": None,
        "prefix_cache_eviction_reason": None,
        "turn_cache_metrics": [],
        "checkpoint_artifact_mismatch": False,
        "task_outcome": "unknown",
        "passed": False,
    }
    if process_tree_cleanup is not None:
        receipt["process_tree_cleanup"] = process_tree_cleanup
    if checkpoint_forensics is not None:
        receipt["timeout_checkpoint_forensics"] = checkpoint_forensics

    def _finalize(outcome: str) -> dict[str, Any]:
        receipt["task_outcome"] = outcome
        if isinstance(process_tree_cleanup, dict) and not process_tree_cleanup.get("clean", True):
            receipt["eval_validity"] = "contaminated_by_unclean_process_tree"
            if outcome == "passed":
                receipt["task_outcome"] = "failed_unclean_process_tree"
        receipt["passed"] = receipt["task_outcome"] == "passed"
        turns_n = int(receipt.get("requested_model_turns_completed") or 0)
        receipt["model_quality_label"] = _assign_model_quality_label(
            task_outcome=receipt["task_outcome"],
            turns_completed=turns_n,
            timed_out=timed_out,
            holdout_passed=holdout_passed,
            process_tree_cleanup=process_tree_cleanup,
            checkpoint_forensics=checkpoint_forensics,
        )
        if receipt["task_outcome"] != "passed":
            receipt["failure_logs"] = {
                "controller_stdout_log": raw_stdout[-8000:],
                "controller_stderr_log": raw_stderr[-8000:],
                "persisted_checkpoint": checkpoint_forensics,
                "process_tree_cleanup": process_tree_cleanup,
            }
            if evidence_dir is not None:
                fdir = Path(evidence_dir) / "failed_episodes"
                fdir.mkdir(parents=True, exist_ok=True)
                ep_slug = "".join(
                    c if (c.isalnum() or c in "-_.") else "_"
                    for c in str(episode_id or "agent_episode")
                )
                (fdir / f"{ep_slug}-stdout.log").write_text(raw_stdout, encoding="utf-8")
                (fdir / f"{ep_slug}-stderr.log").write_text(raw_stderr, encoding="utf-8")
                (fdir / f"{ep_slug}-receipt.json").write_text(
                    json.dumps(receipt, indent=2), encoding="utf-8"
                )
        return receipt

    lines = [ln for ln in raw_stdout.strip().splitlines() if ln.strip()]
    parsed: dict[str, Any] | None = None
    for ln in reversed(lines):
        if ln.startswith("{") and ln.endswith("}"):
            try:
                cand = json.loads(ln)
                if isinstance(cand, dict):
                    parsed = cand
                    break
            except json.JSONDecodeError:
                continue

    # Item 8: When an outer wall timeout interrupted stdout before `SessionResult` flushed,
    # inspect `checkpoint_forensics` before treating the run as a zero-turn mystery!
    if timed_out and parsed is None:
        receipt["harness_status"] = "process_timeout"
        cp_turns = (
            checkpoint_forensics.get("turn_attributions")
            if isinstance(checkpoint_forensics, dict)
            and isinstance(checkpoint_forensics.get("turn_attributions"), list)
            else []
        )
        turn_metrics, agg_cache = _extract_agent_turn_cache_metrics(None, cp_turns)
        receipt["turn_cache_metrics"] = turn_metrics
        receipt.update(agg_cache)
        cp_muts = (
            checkpoint_forensics.get("reconciled_mutations")
            if isinstance(checkpoint_forensics, dict)
            and isinstance(checkpoint_forensics.get("reconciled_mutations"), list)
            else []
        )
        mr_files = (
            checkpoint_forensics.get("mutation_receipt_files")
            if isinstance(checkpoint_forensics, dict)
            and isinstance(checkpoint_forensics.get("mutation_receipt_files"), list)
            else []
        )
        if cp_turns:
            attr_errs: list[str] = []
            for idx, t_attr in enumerate(cp_turns):
                ok, errs = verify_attribution_identity(
                    t_attr if isinstance(t_attr, dict) else None,
                    expected_gguf_sha256=expected_gguf_sha256,
                    expected_compute_backend=compute_backend,
                    expected_cuda_device_ordinal=cuda_device_ordinal,
                )
                if not ok:
                    attr_errs.extend(f"checkpoint_turn[{idx}]: {e}" for e in errs)
            receipt["requested_model_turns_completed"] = len(cp_turns)
            receipt["attribution_verified"] = len(attr_errs) == 0
            receipt["attribution_mismatches"] = attr_errs
            if len(attr_errs) == 0 and (cp_muts or mr_files or holdout_passed is True):
                receipt["eval_validity"] = "valid_model_eval"
                return _finalize("partial_reconciled_timeout")
        receipt["eval_validity"] = "integration_aborted_not_model_eval"
        return _finalize("integration_aborted_not_model_eval")

    if parsed is None or not isinstance(parsed, dict):
        receipt["harness_status"] = "invalid_json_stdout"
        receipt["eval_validity"] = "integration_aborted_not_model_eval"
        return _finalize("integration_aborted_not_model_eval")

    receipt["session_json"] = parsed
    turn_metrics, agg_cache = _extract_agent_turn_cache_metrics(parsed)
    receipt["turn_cache_metrics"] = turn_metrics
    receipt.update(agg_cache)

    resolved_cp_src = (
        checkpoint_source_path
        or parsed.get("checkpoint_source_path")
        or (checkpoint_forensics.get("checkpoint_source_path") if isinstance(checkpoint_forensics, dict) else None)
    )
    resolved_art_dir = parsed.get("artifact_dir")
    cp_art_check = _verify_checkpoint_artifact_dir_match(resolved_cp_src, resolved_art_dir)
    if cp_art_check["checked"]:
        receipt["checkpoint_source_path"] = cp_art_check["checkpoint_source_path"]
        receipt["artifact_dir"] = cp_art_check["artifact_dir"]
        receipt["checkpoint_artifact_path_verified"] = cp_art_check["matched"]
        receipt["checkpoint_artifact_mismatch"] = cp_art_check["mismatch"]

    session_id = str(parsed.get("session_id") or "")
    actual_model = str(parsed.get("actual_model") or parsed.get("model") or "")
    backend_changes = parsed.get("backend_changes")
    if not isinstance(backend_changes, list):
        backend_changes = []

    # Item 7: Preserve FunctionGemma's multi-file `UnsupportedCapability` refusal and verify routing to `lfm3`.
    stop_reason_str = str(parsed.get("stop_reason") or "")
    cap_refusal = parsed.get("capability_refusal")
    is_fg_cap_refusal = (
        isinstance(cap_refusal, dict) and cap_refusal.get("refused") is True
    ) or ("UnsupportedCapability:" in stop_reason_str and "lfm3" in stop_reason_str.lower())
    if is_fg_cap_refusal and not backend_changes:
        rec_model = (
            str(cap_refusal.get("recommended_model") or "lfm3")
            if isinstance(cap_refusal, dict)
            else "lfm3"
        )
        receipt["actual_model"] = actual_model
        receipt["requested_model_turns_completed"] = int(
            parsed.get("requested_model_turns_completed") or 0
        )
        receipt["backend_changes_count"] = 0
        receipt["fallback_classification"] = "none"
        receipt["eval_validity"] = "capability_refusal_not_coding_tier"
        receipt["execution_failure_category"] = "capability_refusal"
        receipt["capability_refusal"] = {
            "refused": True,
            "recommended_model": rec_model,
            "routed_to_lfm3": rec_model.strip().lower() == "lfm3",
            "stop_reason": stop_reason_str,
        }
        if rec_model.strip().lower() == "lfm3":
            return _finalize("capability_refusal_routed_to_lfm3")
        return _finalize("failed_nonzero_exit")

    if "requested_model_turns_completed" in parsed and parsed["requested_model_turns_completed"] is not None:
        turns_completed = int(parsed["requested_model_turns_completed"])
    elif backend_changes:
        turns_completed = 0
    else:
        turns_completed = int(parsed.get("num_turns") or 0)

    local_seen_ids = seen_approval_ids if seen_approval_ids is not None else set()
    model_switched_without_event = not _models_match_requested(requested_model, actual_model)
    if backend_changes:
        all_approved = all(
            verify_backend_change_consent(
                ev,
                host_approval_dir=host_approval_dir,
                expected_session_id=session_id or None,
                seen_approval_ids=local_seen_ids,
            )
            for ev in backend_changes
        )
        fallback_classification = (
            "approved_digest_bound_fallback" if all_approved else "unapproved_fallback"
        )
    elif model_switched_without_event:
        fallback_classification = "unapproved_fallback"
    else:
        fallback_classification = "none"

    if turns_completed <= 0:
        eval_validity = "integration_aborted_not_model_eval"
    elif fallback_classification == "unapproved_fallback":
        eval_validity = "invalid_unapproved_fallback"
    elif fallback_classification == "approved_digest_bound_fallback":
        eval_validity = "contaminated_by_approved_fallback"
    else:
        eval_validity = str(parsed.get("eval_validity") or "valid_model_eval")

    receipt["actual_model"] = actual_model
    receipt["requested_model_turns_completed"] = turns_completed
    receipt["backend_changes_count"] = len(backend_changes)
    receipt["fallback_classification"] = fallback_classification
    receipt["eval_validity"] = eval_validity
    receipt["execution_failure_category"] = parsed.get("execution_failure_category")

    if fallback_classification == "unapproved_fallback":
        return _finalize("failed_model_substitution")

    if turns_completed <= 0 or eval_validity == "integration_aborted_not_model_eval":
        receipt["eval_validity"] = "integration_aborted_not_model_eval"
        return _finalize("integration_aborted_not_model_eval")

    if fallback_classification == "approved_digest_bound_fallback":
        return _finalize("approved_fallback_not_primary_eval")

    turn_attrs = parsed.get("turn_attributions")
    attr_mismatches: list[str] = []
    if not isinstance(turn_attrs, list) or len(turn_attrs) == 0:
        attr_mismatches.append("missing turn_attributions in agent session receipt")
    else:
        for idx, t_attr in enumerate(turn_attrs):
            ok, errs = verify_attribution_identity(
                t_attr if isinstance(t_attr, dict) else None,
                expected_gguf_sha256=expected_gguf_sha256,
                expected_compute_backend=compute_backend,
                expected_cuda_device_ordinal=cuda_device_ordinal,
            )
            if not ok:
                attr_mismatches.extend(f"turn[{idx}]: {e}" for e in errs)

    attr_verified = len(attr_mismatches) == 0
    receipt["attribution_verified"] = attr_verified
    receipt["attribution_mismatches"] = attr_mismatches
    if not attr_verified:
        return _finalize("failed_attribution_mismatch")

    raw_outcome = str(parsed.get("outcome") or "").strip()
    if (
        raw_outcome.lower() == "partial_reconciled_timeout"
        or parsed.get("partial_reconciled_timeout") is True
    ):
        return _finalize("partial_reconciled_timeout")

    if timed_out:
        if parsed.get("mutation_receipts") or parsed.get("checkpoint_filesystem_reconciled") or holdout_passed is True:
            return _finalize("partial_reconciled_timeout")
        return _finalize("failed_timeout")

    if process_exit_code != 0:
        if parsed.get("mutation_receipts") and parsed.get("checkpoint_filesystem_reconciled"):
            return _finalize("partial_reconciled_timeout")
        return _finalize("failed_nonzero_exit")

    if receipt.get("checkpoint_artifact_mismatch") is True:
        return _finalize("failed_checkpoint_artifact_path_mismatch")

    completion_tag = str(
        parsed.get("completion_semantics") or parsed.get("completion_status") or ""
    ).strip()
    raw_failure_mode = parsed.get("failure_mode")
    is_new_read_only = any(
        s.strip().upper() == "COMPLETED_READ_ONLY"
        for s in (raw_outcome, stop_reason_str, completion_tag)
        if s
    )
    if is_new_read_only:
        if raw_failure_mode is not None:
            receipt["failure_mode"] = raw_failure_mode
            receipt["read_only_completion_semantics"] = "invalid_completed_read_only_with_failure_mode"
            return _finalize("failed_read_only_failure_mode_not_none")
        receipt["read_only_completion_semantics"] = "completed_read_only"
    elif raw_failure_mode is not None:
        fm_str = str(raw_failure_mode).strip()
        fm_tag = fm_str.split(":", 1)[0].strip().upper()
        caveat_markers = (
            "verification failed",
            "requirements audit not performed",
            "requirements audit has open findings",
            "requirements audit partial",
            "could not be verified",
            "citations: none checkable",
        )
        has_caveat = any(m in fm_str.lower() for m in caveat_markers)
        if fm_tag == "REAL_EDIT" and not has_caveat:
            receipt["completion_semantics"] = "real_edit"
        elif fm_tag == "NO_CHANGES" and not has_caveat:
            receipt["read_only_completion_semantics"] = "legacy_no_changes"
        else:
            receipt["failure_mode"] = fm_str
            return _finalize("failed_agent_failure_mode")
    elif raw_outcome.upper() == "NO_CHANGES":
        receipt["read_only_completion_semantics"] = "legacy_no_changes"

    if holdout_passed is False:
        return _finalize("failed_holdout_tests")

    if expected_exact is not None:
        ans = str(parsed.get("answer") or "")
        contract = evaluate_output_contract(ans, expected_exact)
        receipt["output_contract"] = contract
        if not contract["exact_bytes_match"] or contract["prohibited_framing"] is not None:
            return _finalize("failed_output_contract")

    return _finalize("passed")


def http_get_json(url: str, timeout: float = 30.0) -> dict[str, Any]:
    req = urllib.request.Request(url, method="GET")
    with urllib.request.urlopen(req, timeout=timeout) as resp:
        return json.loads(resp.read().decode("utf-8"))


def http_post_json(url: str, payload: dict[str, Any], timeout: float = 180.0) -> dict[str, Any]:
    req = urllib.request.Request(
        url,
        data=json.dumps(payload).encode("utf-8"),
        headers={"Content-Type": "application/json"},
        method="POST",
    )
    t_start = time.time()
    try:
        with urllib.request.urlopen(req, timeout=timeout) as resp:
            raw_bytes = resp.read()
            hdrs = {k.lower(): v for k, v in resp.headers.items()}
            parsed = json.loads(raw_bytes.decode("utf-8"))
            if isinstance(parsed, dict):
                parsed["_http_status"] = resp.status
                parsed["_response_headers"] = hdrs
                parsed["_transport_log"] = (
                    f"POST {url} -> HTTP {resp.status} ({len(raw_bytes)} bytes in {round((time.time() - t_start) * 1000.0, 2)} ms)"
                )
            return parsed
    except urllib.error.HTTPError as exc:
        raw_err = ""
        try:
            raw_err = exc.read().decode("utf-8", errors="replace")
        except Exception:
            raw_err = str(exc)
        try:
            err_body: Any = json.loads(raw_err)
        except json.JSONDecodeError:
            err_body = raw_err[:2000]
        hdrs = {k.lower(): v for k, v in (exc.headers.items() if exc.headers else [])}
        ord_hdr = hdrs.get("x-selfware-cuda-device-ordinal")
        hdr_attr = None
        if hdrs.get("x-selfware-gguf-sha256") or hdrs.get("x-selfware-compute-backend"):
            hdr_attr = {
                "gguf_sha256": hdrs.get("x-selfware-gguf-sha256"),
                "compute_backend": hdrs.get("x-selfware-compute-backend"),
                "cuda_device_ordinal": int(ord_hdr) if (ord_hdr and ord_hdr.isdigit()) else None,
            }
        return {
            "_http_error": True,
            "http_status": exc.code,
            "error_body": err_body,
            "raw_error_text": raw_err[:4000],
            "response_headers": hdrs,
            "headers_attribution": hdr_attr,
            "transport_log": (
                f"POST {url} -> HTTP {exc.code} in {round((time.time() - t_start) * 1000.0, 2)} ms: {raw_err[:2000]}"
            ),
        }
    except (urllib.error.URLError, TimeoutError, socket.timeout, OSError) as exc:
        detail = f"{type(exc).__name__}: {exc}"
        return {
            "_transport_error": True,
            "error_detail": detail,
            "transport_log": f"POST {url} failed after {round((time.time() - t_start) * 1000.0, 2)} ms: {detail}",
        }


def http_post_sse_json(url: str, payload: dict[str, Any], timeout: float = 180.0) -> dict[str, Any]:
    """Execute a streaming SSE request (`stream=True`) and parse final-SSE `execution_attribution` + TTFT (`P1`)."""
    stream_payload = dict(payload)
    stream_payload["stream"] = True
    req = urllib.request.Request(
        url,
        data=json.dumps(stream_payload).encode("utf-8"),
        headers={"Content-Type": "application/json", "Accept": "text/event-stream"},
        method="POST",
    )
    t_start = time.perf_counter()
    raw_lines: list[bytes] = []
    ttft_ms: float | None = None
    try:
        with urllib.request.urlopen(req, timeout=timeout) as resp:
            hdrs = {k.lower(): v for k, v in resp.headers.items()}
            while True:
                line = resp.readline()
                if not line:
                    break
                raw_lines.append(line)
                stripped = line.strip()
                if not stripped.startswith(b"data:"):
                    continue
                data_bytes = stripped[5:].strip()
                if data_bytes == b"[DONE]":
                    break
                if ttft_ms is None:
                    try:
                        chunk_preview = json.loads(data_bytes.decode("utf-8", errors="replace"))
                        choices = chunk_preview.get("choices") or []
                        c0 = choices[0] if (choices and isinstance(choices[0], dict)) else {}
                        delta = c0.get("delta") if isinstance(c0.get("delta"), dict) else {}
                        if (
                            delta.get("content")
                            or delta.get("reasoning_content")
                            or delta.get("tool_calls")
                            or c0.get("text")
                        ):
                            ttft_ms = round((time.perf_counter() - t_start) * 1000.0, 3)
                    except Exception:
                        pass
            raw_bytes = b"".join(raw_lines)
            parsed = parse_sse_stream_chunks(raw_bytes, ttft_ms=ttft_ms)
            parsed["_http_status"] = resp.status
            parsed["_response_headers"] = hdrs
            parsed["_transport_log"] = (
                f"POST(SSE) {url} -> HTTP {resp.status} ({len(raw_bytes)} bytes, {parsed['_sse_chunk_count']} chunks in {round((time.perf_counter() - t_start) * 1000.0, 2)} ms)"
            )
            return parsed
    except urllib.error.HTTPError as exc:
        raw_err = ""
        try:
            raw_err = exc.read().decode("utf-8", errors="replace")
        except Exception:
            raw_err = str(exc)
        try:
            err_body: Any = json.loads(raw_err)
        except json.JSONDecodeError:
            err_body = raw_err[:2000]
        hdrs = {k.lower(): v for k, v in (exc.headers.items() if exc.headers else [])}
        return {
            "_http_error": True,
            "_is_sse_stream": True,
            "http_status": exc.code,
            "error_body": err_body,
            "raw_error_text": raw_err[:4000],
            "response_headers": hdrs,
            "transport_log": (
                f"POST(SSE) {url} -> HTTP {exc.code} in {round((time.perf_counter() - t_start) * 1000.0, 2)} ms: {raw_err[:2000]}"
            ),
        }
    except (urllib.error.URLError, TimeoutError, socket.timeout, OSError) as exc:
        detail = f"{type(exc).__name__}: {exc}"
        return {
            "_transport_error": True,
            "_is_sse_stream": True,
            "error_detail": detail,
            "transport_log": f"POST(SSE) {url} failed after {round((time.perf_counter() - t_start) * 1000.0, 2)} ms: {detail}",
        }


def probe_endpoint_expected_identity(base_v1: str) -> dict[str, Any]:
    """Fetch `/health` from the native endpoint so defaults bind measured GGUF/backend/ordinal."""
    root = base_v1.rstrip("/")
    if root.endswith("/v1"):
        root = root[:-3]
    health = http_get_json(f"{root}/health", timeout=15.0)
    return {
        "model_id": str(health.get("model") or ""),
        "gguf_sha256": str(health.get("model_sha256") or "").lower(),
        "compute_backend": str(health.get("compute_backend") or ""),
        "cuda_device_ordinal": health.get("cuda_device_ordinal"),
    }


def run_appended_turn_cache_benchmark(
    base_v1: str,
    *,
    expected_gguf_sha256: str,
    expected_compute_backend: str,
    expected_cuda_device_ordinal: int | None,
    timeout: float = 180.0,
) -> dict[str, Any]:
    """Verify multi-turn appended-conversation KV/ShortConv/SWA prefix cache reuse + attribution (`Items 4 & 6`)."""
    url = f"{base_v1.rstrip('/')}/chat/completions"
    messages: list[dict[str, str]] = [
        {
            "role": "system",
            "content": (
                "You are a deterministic protocol benchmark assistant. "
                "Follow exact token instructions with zero markdown, zero trailing newline, and zero extra commentary."
            ),
        }
    ]
    prompts = [
        ("Remember project codename AURORA-401. Reply with only ACK1.", "ACK1"),
        ("Remember build target WIN11-RTX5090. Reply with only ACK2.", "ACK2"),
        ("Remember shard count 8. Reply with only ACK3.", "ACK3"),
        ("What was the project codename from turn 1? Reply with only the codename.", "AURORA-401"),
    ]
    turns: list[dict[str, Any]] = []
    for idx, (user_msg, expected) in enumerate(prompts, start=1):
        messages.append({"role": "user", "content": user_msg})
        resp = http_post_json(
            url,
            {"messages": list(messages), "max_tokens": 64, "temperature": 0.0},
            timeout=timeout,
        )
        if resp.get("_http_error") or resp.get("_transport_error"):
            turns.append(
                {
                    "turn": idx,
                    "prompt_tokens": None,
                    "prefix_cache_reused_tokens": 0,
                    "evaluated_prompt_tokens": None,
                    "prefix_cache_eviction_reason": None,
                    "prefix_cache_shape": "error",
                    "content": "",
                    "exact_bytes_match": False,
                    "normalized_display_match": False,
                    "prohibited_framing": "http_or_transport_error",
                    "attribution_verified": False,
                    "attribution_mismatches": [
                        str(resp.get("error_detail") or f"http_{resp.get('http_status')}")
                    ],
                    "transport_log": resp.get("transport_log"),
                    "error_body": resp.get("error_body"),
                }
            )
            break
        content = resp["choices"][0]["message"]["content"]
        usage = resp.get("usage", {})
        cache_tel = _extract_prefix_cache_telemetry(resp)
        reused = int(cache_tel["prefix_cache_reused_tokens"])
        shape = usage.get("prefix_cache_shape", "unknown") if isinstance(usage, dict) else "unknown"
        contract = evaluate_output_contract(content, expected)
        attr_ok, attr_errs = verify_attribution_identity(
            resp.get("execution_attribution"),
            expected_gguf_sha256=expected_gguf_sha256,
            expected_compute_backend=expected_compute_backend,
            expected_cuda_device_ordinal=expected_cuda_device_ordinal,
        )
        turns.append(
            {
                "turn": idx,
                "prompt_tokens": cache_tel["prompt_tokens"],
                "prefix_cache_reused_tokens": reused,
                "evaluated_prompt_tokens": cache_tel["evaluated_prompt_tokens"],
                "prefix_cache_eviction_reason": cache_tel["prefix_cache_eviction_reason"],
                "prefix_cache_shape": shape,
                "content": content,
                "exact_bytes_match": contract["exact_bytes_match"],
                "normalized_display_match": contract["normalized_display_match"],
                "prohibited_framing": contract["prohibited_framing"],
                "attribution_verified": attr_ok,
                "attribution_mismatches": attr_errs,
            }
        )
        messages.append({"role": "assistant", "content": content})

    if not turns:
        return {
            "turns": [],
            "appended_turns_reused_tokens": [],
            "cache_reuse_verified": False,
            "final_recall_exact": False,
            "all_turns_attributed": False,
            "passed": False,
        }

    appended_hits = [t["prefix_cache_reused_tokens"] for t in turns[1:]]
    cache_reuse_verified = len(appended_hits) > 0 and all(r > 0 for r in appended_hits)
    final_recall_exact = bool(
        turns[-1]["exact_bytes_match"] and turns[-1]["prohibited_framing"] is None
    )
    all_turns_attributed = all(bool(t["attribution_verified"]) for t in turns)
    return {
        "turns": turns,
        "appended_turns_reused_tokens": appended_hits,
        "cache_reuse_verified": cache_reuse_verified,
        "final_recall_exact": final_recall_exact,
        "all_turns_attributed": all_turns_attributed,
        "passed": bool(cache_reuse_verified and final_recall_exact and all_turns_attributed),
    }


def resolve_default_selfware_bin() -> Path | None:
    env_bin = os.environ.get("SELFWARE_BIN")
    if env_bin and Path(env_bin).is_file():
        return Path(env_bin)
    exe_name = "selfware.exe" if platform.system().lower() == "windows" else "selfware"
    for candidate in (
        Path("/tmp/sw-v0926-target/release") / exe_name,
        Path("/tmp/sw-v0926-target/debug") / exe_name,
        Path(__file__).resolve().parents[1] / "target" / "release" / exe_name,
        Path.home() / ".cargo" / "bin" / exe_name,
    ):
        if candidate.is_file():
            return candidate
    which_bin = shutil.which("selfware")
    return Path(which_bin) if which_bin else None


def _write_isolated_agent_cfg(
    cfg_path: Path,
    *,
    endpoint: str,
    requested_model: str,
    max_iterations: int = 12,
) -> None:
    cfg_path.write_text(
        f'endpoint = "{endpoint}"\n'
        f'model = "{requested_model}"\n'
        "context_length = 32768\n"
        "max_tokens = 1024\n"
        "temperature = 0.0\n\n"
        "[agent]\n"
        "native_function_calling = true\n"
        "streaming = false\n"
        "offline_mode = true\n"
        "auto_offline_fallback = false\n"
        f"max_iterations = {int(max_iterations)}\n",
        encoding="utf-8",
    )


def _clean_agent_env(home_dir: Path, host_approval_dir: Path | None = None) -> dict[str, str]:
    env = dict(os.environ)
    for k in list(env.keys()):
        if k.startswith("SELFWARE_") and k not in ("SELFWARE_OFFLINE",):
            env.pop(k, None)
    env["HOME"] = str(home_dir)
    env["USERPROFILE"] = str(home_dir)
    env["XDG_CONFIG_HOME"] = str(home_dir / ".config")
    env["SELFWARE_OFFLINE"] = "1"
    if host_approval_dir is not None:
        env[HOST_APPROVAL_DIR_ENV] = str(host_approval_dir)
    return env


def run_checkpoint_resume_agent_episode(
    *,
    selfware_bin: Path,
    endpoint: str,
    requested_model: str,
    expected_gguf_sha256: str,
    expected_compute_backend: str,
    expected_cuda_device_ordinal: int | None,
    cycle_index: int = 0,
    timeout_secs: int = 360,
    host_approval_dir: Path | None = None,
    seen_approval_ids: set[str] | None = None,
    evidence_dir: Path | None = None,
    server_pid: int | None = None,
) -> dict[str, Any]:
    """Run a 2-segment `checkpoint -> resume` multi-file agent episode (`v4 Item 3`)."""
    ep_id = f"sustained_c{cycle_index:03d}_ep3_checkpoint_resume"
    with tempfile.TemporaryDirectory() as ws_tmp, tempfile.TemporaryDirectory() as ho_tmp:
        ws = Path(ws_tmp)
        ho = Path(ho_tmp)
        home = ho / "resume_home"
        home.mkdir(parents=True, exist_ok=True)

        # Build a 2-file `quota` package requiring >=3 steps so `max_iterations = 1` pauses after Turn 1
        # and persists a real resumable `TaskCheckpoint`.
        target_quota = 250 + (cycle_index % 5) * 50
        ack = f"CHECKPOINT_RESUME_C{cycle_index:03d}_OK"
        pkg = ws / "quota"
        pkg.mkdir(parents=True, exist_ok=True)
        (pkg / "__init__.py").write_text("from .enforcer import remaining_requests\n", encoding="utf-8")
        (pkg / "tier.py").write_text(
            f"def base_limit() -> int:\n    # BUG: limit is 0 instead of {target_quota}\n    return 0\n",
            encoding="utf-8",
        )
        (pkg / "enforcer.py").write_text(
            "from .tier import base_limit\n\n"
            "def remaining_requests(used: int) -> int:\n"
            "    # BUG: returns used - base_limit() instead of max(0, base_limit() - used)\n"
            "    return used - base_limit()\n",
            encoding="utf-8",
        )
        oracle = ho / "test_quota_resume_holdout.py"
        oracle.write_text(
            "import sys\nimport unittest\n"
            f"sys.path.insert(0, {str(ws)!r})\n"
            "from quota import remaining_requests\n\n"
            "class QuotaHoldoutTest(unittest.TestCase):\n"
            "    def test_remaining_requests(self):\n"
            f"        self.assertEqual(remaining_requests(40), {target_quota - 40})\n"
            f"        self.assertEqual(remaining_requests({target_quota + 99}), 0)\n\n"
            "if __name__ == '__main__':\n"
            "    unittest.main()\n",
            encoding="utf-8",
        )
        task_prompt = (
            f"Fix two bugs in the `quota` package using `file_edit`: "
            f"(1) in `quota/tier.py`, make `base_limit()` return `{target_quota}` instead of `0`; "
            f"(2) in `quota/enforcer.py`, make `remaining_requests(used)` return `max(0, base_limit() - used)`. "
            f"Verify by reading both files back with `file_read`, then reply with only `{ack}`."
        )

        # Segment 1: `max_iterations = 1` forces an iteration-cap checkpoint after Turn 1!
        seg1_cfg = ho / "seg1_cap.toml"
        _write_isolated_agent_cfg(
            seg1_cfg,
            endpoint=endpoint,
            requested_model=requested_model,
            max_iterations=1,
        )
        seg1_budget = max(60, timeout_secs // 2)
        seg1_cmd = [
            str(selfware_bin),
            "--config",
            str(seg1_cfg),
            "--workdir",
            str(ws),
            "--offline",
            "--yolo",
            "--no-tui",
            "--max-wall-secs",
            str(seg1_budget),
            "--output-format",
            "json",
            "-p",
            task_prompt,
        ]
        seg1_run = run_agent_subprocess_isolated(
            seg1_cmd,
            env=_clean_agent_env(home, host_approval_dir),
            timeout_secs=seg1_budget + 25,
            endpoint=endpoint,
            server_pid=server_pid,
        )
        seg1_cp = inspect_timeout_checkpoints_and_receipts(home, ws)

        # If FunctionGemma immediately refused multi-file coding on Segment 1 (`Item 7`), classify directly!
        if "UnsupportedCapability:" in seg1_run["stdout"] or "capability_refusal" in seg1_run["stdout"]:
            rec = classify_agent_receipt(
                requested_model=requested_model,
                expected_gguf_sha256=expected_gguf_sha256,
                compute_backend=expected_compute_backend,
                cuda_device_ordinal=expected_cuda_device_ordinal,
                process_exit_code=seg1_run["returncode"],
                timed_out=seg1_run["timed_out"],
                raw_stdout=seg1_run["stdout"],
                raw_stderr=seg1_run["stderr"],
                expected_exact=ack,
                holdout_passed=False,
                host_approval_dir=host_approval_dir,
                seen_approval_ids=seen_approval_ids,
                checkpoint_forensics=seg1_cp,
                process_tree_cleanup=seg1_run["process_tree_cleanup"],
                evidence_dir=evidence_dir,
                episode_id=ep_id,
            )
            rec["episode_id"] = ep_id
            rec["elapsed_ms"] = seg1_run["elapsed_ms"]
            rec["checkpoint_resume_verified"] = False
            rec["passed"] = False
            return rec

        task_id = seg1_cp.get("latest_task_id")
        if not task_id:
            rec_no_cp = classify_agent_receipt(
                requested_model=requested_model,
                expected_gguf_sha256=expected_gguf_sha256,
                compute_backend=expected_compute_backend,
                cuda_device_ordinal=expected_cuda_device_ordinal,
                process_exit_code=seg1_run["returncode"],
                timed_out=seg1_run["timed_out"],
                raw_stdout=seg1_run["stdout"],
                raw_stderr=seg1_run["stderr"],
                expected_exact=ack,
                holdout_passed=False,
                host_approval_dir=host_approval_dir,
                seen_approval_ids=seen_approval_ids,
                checkpoint_forensics=seg1_cp,
                process_tree_cleanup=seg1_run["process_tree_cleanup"],
                evidence_dir=evidence_dir,
                episode_id=ep_id,
            )
            rec_no_cp["episode_id"] = ep_id
            rec_no_cp["elapsed_ms"] = seg1_run["elapsed_ms"]
            rec_no_cp["checkpoint_resume_verified"] = False
            rec_no_cp["failure_reason"] = "segment1_did_not_persist_checkpoint"
            rec_no_cp["passed"] = False
            return rec_no_cp

        # Segment 2: Resume from persisted `task_id` with full `max_iterations = 14`.
        seg2_cfg = ho / "seg2_resume.toml"
        _write_isolated_agent_cfg(
            seg2_cfg,
            endpoint=endpoint,
            requested_model=requested_model,
            max_iterations=14,
        )
        seg2_cmd = [
            str(selfware_bin),
            "--config",
            str(seg2_cfg),
            "--workdir",
            str(ws),
            "--offline",
            "--yolo",
            "--no-tui",
            "--max-wall-secs",
            str(timeout_secs),
            "--output-format",
            "json",
            "resume",
            str(task_id),
        ]
        seg2_run = run_agent_subprocess_isolated(
            seg2_cmd,
            env=_clean_agent_env(home, host_approval_dir),
            timeout_secs=timeout_secs + 25,
            endpoint=endpoint,
            server_pid=server_pid,
        )
        seg2_cp = inspect_timeout_checkpoints_and_receipts(home, ws)
        oracle_run = subprocess.run(
            [sys.executable, str(oracle)],
            capture_output=True,
            text=True,
            timeout=30,
            check=False,
        )
        holdout_ok = oracle_run.returncode == 0
        combined_cleanup = {
            "segment1": seg1_run["process_tree_cleanup"],
            "segment2": seg2_run["process_tree_cleanup"],
            "clean": bool(
                seg1_run["process_tree_cleanup"]["clean"]
                and seg2_run["process_tree_cleanup"]["clean"]
            ),
        }
        receipt = classify_agent_receipt(
            requested_model=requested_model,
            expected_gguf_sha256=expected_gguf_sha256,
            compute_backend=expected_compute_backend,
            cuda_device_ordinal=expected_cuda_device_ordinal,
            process_exit_code=seg2_run["returncode"],
            timed_out=seg2_run["timed_out"],
            raw_stdout=seg2_run["stdout"],
            raw_stderr=f"=== SEG1 ===\n{seg1_run['stderr']}\n=== SEG2 ===\n{seg2_run['stderr']}",
            expected_exact=ack,
            holdout_passed=holdout_ok,
            host_approval_dir=host_approval_dir,
            seen_approval_ids=seen_approval_ids,
            checkpoint_forensics=seg2_cp,
            process_tree_cleanup=combined_cleanup,
            evidence_dir=evidence_dir,
            episode_id=ep_id,
        )
        receipt["episode_id"] = ep_id
        receipt["elapsed_ms"] = round(seg1_run["elapsed_ms"] + seg2_run["elapsed_ms"], 2)
        receipt["host_and_process_attribution"] = seg2_run["host_and_process_attribution"]
        receipt["holdout_oracle_exit_code"] = oracle_run.returncode
        receipt["resumed_task_id"] = str(task_id)
        receipt["segment1_checkpoint_turns"] = len(seg1_cp.get("turn_attributions") or [])
        receipt["checkpoint_resume_verified"] = bool(
            seg1_cp["checkpoint_found"]
            and receipt["task_outcome"] == "passed"
            and combined_cleanup["clean"]
        )
        receipt["passed"] = bool(receipt["checkpoint_resume_verified"])
        return receipt


def run_repeated_process_cleanup_episode(
    *,
    selfware_bin: Path,
    endpoint: str,
    requested_model: str,
    expected_gguf_sha256: str,
    expected_compute_backend: str,
    expected_cuda_device_ordinal: int | None,
    cycle_index: int = 0,
    repetitions: int = 2,
    timeout_secs: int = 240,
    host_approval_dir: Path | None = None,
    seen_approval_ids: set[str] | None = None,
    evidence_dir: Path | None = None,
    server_pid: int | None = None,
) -> dict[str, Any]:
    """Run repeated subprocess-tree agent executions and verify zero leaked child processes (`Items 3 & 8`)."""
    ep_id = f"sustained_c{cycle_index:03d}_ep4_repeated_process_cleanup"
    sub_runs: list[dict[str, Any]] = []
    total_ms = 0.0
    for rep in range(max(1, repetitions)):
        with tempfile.TemporaryDirectory() as tmp_dir:
            base = Path(tmp_dir)
            ws = base / "ws_proc"
            home = base / "home_proc"
            ws.mkdir(parents=True, exist_ok=True)
            home.mkdir(parents=True, exist_ok=True)
            token = f"PROC_CLEAN_C{cycle_index:03d}_R{rep:02d}_OK"
            probe_py = ws / "spawn_tree_probe.py"
            probe_py.write_text(
                "import subprocess, sys\n"
                "child = subprocess.run([sys.executable, '-c', "
                f"'print({token!r})'], capture_output=True, text=True, check=True)\n"
                "print(child.stdout.strip())\n",
                encoding="utf-8",
            )
            (ws / "expected_token.txt").write_text(token, encoding="utf-8")
            cfg_path = base / "agent_proc.toml"
            _write_isolated_agent_cfg(
                cfg_path,
                endpoint=endpoint,
                requested_model=requested_model,
                max_iterations=8,
            )
            cmd = [
                str(selfware_bin),
                "--config",
                str(cfg_path),
                "--workdir",
                str(ws),
                "--offline",
                "--yolo",
                "--no-tui",
                "--max-wall-secs",
                str(timeout_secs),
                "--output-format",
                "json",
                "-p",
                "Read expected_token.txt with file_read and return only its exact contents with no explanation.",
            ]
            # Also exercise a real nested Python process tree inside the same workspace hygiene check
            probe_check = subprocess.run(
                [sys.executable, str(probe_py)],
                capture_output=True,
                text=True,
                timeout=15,
                check=False,
            )
            run_res = run_agent_subprocess_isolated(
                cmd,
                env=_clean_agent_env(home, host_approval_dir),
                timeout_secs=timeout_secs + 25,
                endpoint=endpoint,
                server_pid=server_pid,
            )
            cp_info = inspect_timeout_checkpoints_and_receipts(home, ws)
            total_ms += run_res["elapsed_ms"]
            sub_rec = classify_agent_receipt(
                requested_model=requested_model,
                expected_gguf_sha256=expected_gguf_sha256,
                compute_backend=expected_compute_backend,
                cuda_device_ordinal=expected_cuda_device_ordinal,
                process_exit_code=run_res["returncode"],
                timed_out=run_res["timed_out"],
                raw_stdout=run_res["stdout"],
                raw_stderr=run_res["stderr"],
                expected_exact=token,
                host_approval_dir=host_approval_dir,
                seen_approval_ids=seen_approval_ids,
                checkpoint_forensics=cp_info,
                process_tree_cleanup=run_res["process_tree_cleanup"],
                evidence_dir=evidence_dir,
                episode_id=f"{ep_id}_r{rep:02d}",
            )
            sub_rec["probe_tree_ok"] = probe_check.returncode == 0 and probe_check.stdout.strip() == token
            sub_rec["host_and_process_attribution"] = run_res["host_and_process_attribution"]
            sub_runs.append(sub_rec)

    all_clean = all(
        bool((r.get("process_tree_cleanup") or {}).get("clean")) and bool(r.get("probe_tree_ok"))
        for r in sub_runs
    )
    all_passed = all_clean and all(r.get("task_outcome") == "passed" for r in sub_runs)
    last = dict(sub_runs[-1])
    last["episode_id"] = ep_id
    last["elapsed_ms"] = round(total_ms, 2)
    last["repetitions"] = len(sub_runs)
    last["all_process_trees_clean"] = all_clean
    last["sub_episodes"] = sub_runs
    last["task_outcome"] = "passed" if all_passed else (sub_runs[-1].get("task_outcome") or "failed")
    last["passed"] = all_passed
    return last


def run_sustained_agent_episodes(
    *,
    selfware_bin: Path,
    endpoint: str,
    requested_model: str,
    expected_gguf_sha256: str,
    expected_compute_backend: str,
    expected_cuda_device_ordinal: int | None,
    timeout_secs: int = 240,
    cycle_index: int = 0,
    include_checkpoint_resume: bool = True,
    include_repeated_process_cleanup: bool = True,
    host_approval_dir: Path | None = None,
    evidence_dir: Path | None = None,
    server_pid: int | None = None,
) -> list[dict[str, Any]]:
    """Execute sustained CLI agent episodes with varied multi-file tasks, checkpoint/resume, and process-tree cleanup (`Items 3, 4, 7, 8`)."""
    episodes: list[dict[str, Any]] = []
    seen_approval_ids: set[str] = set()

    # Episode 1: Grounded file read returning strict exact bytes.
    ep1_id = (
        "sustained_ep1_grounded_exact_read"
        if cycle_index == 0
        else f"sustained_c{cycle_index:03d}_ep1_grounded_exact_read"
    )
    with tempfile.TemporaryDirectory() as tmp_dir:
        base = Path(tmp_dir)
        ws = base / "ws_read"
        home = base / "home_read"
        ws.mkdir(parents=True, exist_ok=True)
        home.mkdir(parents=True, exist_ok=True)
        sentinel = (
            "LEDGER_VOUCHER_0939_VERIFIED"
            if cycle_index == 0
            else f"LEDGER_VOUCHER_C{cycle_index:03d}_VERIFIED"
        )
        (ws / "voucher.txt").write_text(sentinel, encoding="utf-8")
        cfg_path = base / "agent_read.toml"
        _write_isolated_agent_cfg(
            cfg_path,
            endpoint=endpoint,
            requested_model=requested_model,
            max_iterations=10,
        )
        cmd = [
            str(selfware_bin),
            "--config",
            str(cfg_path),
            "--workdir",
            str(ws),
            "--offline",
            "--yolo",
            "--no-tui",
            "--max-wall-secs",
            str(timeout_secs),
            "--output-format",
            "json",
            "-p",
            "Read voucher.txt with file_read and return only its exact contents with no explanation.",
        ]
        run1 = run_agent_subprocess_isolated(
            cmd,
            env=_clean_agent_env(home, host_approval_dir),
            timeout_secs=timeout_secs + 25,
            endpoint=endpoint,
            server_pid=server_pid,
        )
        cp1 = inspect_timeout_checkpoints_and_receipts(home, ws)
        receipt = classify_agent_receipt(
            requested_model=requested_model,
            expected_gguf_sha256=expected_gguf_sha256,
            compute_backend=expected_compute_backend,
            cuda_device_ordinal=expected_cuda_device_ordinal,
            process_exit_code=run1["returncode"],
            timed_out=run1["timed_out"],
            raw_stdout=run1["stdout"],
            raw_stderr=run1["stderr"],
            expected_exact=sentinel,
            host_approval_dir=host_approval_dir,
            seen_approval_ids=seen_approval_ids,
            checkpoint_forensics=cp1,
            process_tree_cleanup=run1["process_tree_cleanup"],
            evidence_dir=evidence_dir,
            episode_id=ep1_id,
        )
        receipt["episode_id"] = ep1_id
        receipt["elapsed_ms"] = run1["elapsed_ms"]
        receipt["host_and_process_attribution"] = run1["host_and_process_attribution"]
        receipt["passed"] = receipt["task_outcome"] == "passed"
        episodes.append(receipt)

    # Episode 2: Varied multi-file surgical edit + read-back + external holdout test (`Item 3`).
    ep2_id = (
        "sustained_ep2_multifile_billing_holdout"
        if cycle_index == 0
        else f"sustained_c{cycle_index:03d}_ep2_multifile_holdout"
    )
    with tempfile.TemporaryDirectory() as ws_tmp, tempfile.TemporaryDirectory() as ho_tmp:
        ws = Path(ws_tmp)
        ho = Path(ho_tmp)
        home = ho / "agent_home"
        home.mkdir(parents=True, exist_ok=True)
        fixture = build_varied_multifile_edit_fixture(cycle_index, ws, ho)
        cfg_path = ho / "agent_multifile.toml"
        _write_isolated_agent_cfg(
            cfg_path,
            endpoint=endpoint,
            requested_model=requested_model,
            max_iterations=14,
        )
        cmd = [
            str(selfware_bin),
            "--config",
            str(cfg_path),
            "--workdir",
            str(ws),
            "--offline",
            "--yolo",
            "--no-tui",
            "--max-wall-secs",
            str(timeout_secs),
            "--output-format",
            "json",
            "-p",
            fixture["task"],
        ]
        run2 = run_agent_subprocess_isolated(
            cmd,
            env=_clean_agent_env(home, host_approval_dir),
            timeout_secs=timeout_secs + 25,
            endpoint=endpoint,
            server_pid=server_pid,
        )
        cp2 = inspect_timeout_checkpoints_and_receipts(home, ws)
        oracle_run = subprocess.run(
            [sys.executable, fixture["oracle_script"]],
            capture_output=True,
            text=True,
            timeout=30,
            check=False,
        )
        holdout_ok = oracle_run.returncode == 0
        receipt = classify_agent_receipt(
            requested_model=requested_model,
            expected_gguf_sha256=expected_gguf_sha256,
            compute_backend=expected_compute_backend,
            cuda_device_ordinal=expected_cuda_device_ordinal,
            process_exit_code=run2["returncode"],
            timed_out=run2["timed_out"],
            raw_stdout=run2["stdout"],
            raw_stderr=run2["stderr"],
            expected_exact=fixture["expected_exact"],
            holdout_passed=holdout_ok,
            host_approval_dir=host_approval_dir,
            seen_approval_ids=seen_approval_ids,
            checkpoint_forensics=cp2,
            process_tree_cleanup=run2["process_tree_cleanup"],
            evidence_dir=evidence_dir,
            episode_id=ep2_id,
        )
        receipt["episode_id"] = ep2_id
        receipt["multifile_variant"] = fixture["variant"]
        receipt["elapsed_ms"] = run2["elapsed_ms"]
        receipt["host_and_process_attribution"] = run2["host_and_process_attribution"]
        receipt["holdout_oracle_exit_code"] = oracle_run.returncode
        receipt["passed"] = receipt["task_outcome"] == "passed"
        episodes.append(receipt)

    # Episode 3: Multi-segment `checkpoint -> resume` multi-file edit + external holdout (`Item 3`).
    if include_checkpoint_resume:
        episodes.append(
            run_checkpoint_resume_agent_episode(
                selfware_bin=selfware_bin,
                endpoint=endpoint,
                requested_model=requested_model,
                expected_gguf_sha256=expected_gguf_sha256,
                expected_compute_backend=expected_compute_backend,
                expected_cuda_device_ordinal=expected_cuda_device_ordinal,
                cycle_index=cycle_index,
                timeout_secs=timeout_secs,
                host_approval_dir=host_approval_dir,
                seen_approval_ids=seen_approval_ids,
                evidence_dir=evidence_dir,
                server_pid=server_pid,
            )
        )

    # Episode 4: Repeated subprocess-tree cleanup & server-slot hygiene (`Items 3 & 8`).
    if include_repeated_process_cleanup:
        episodes.append(
            run_repeated_process_cleanup_episode(
                selfware_bin=selfware_bin,
                endpoint=endpoint,
                requested_model=requested_model,
                expected_gguf_sha256=expected_gguf_sha256,
                expected_compute_backend=expected_compute_backend,
                expected_cuda_device_ordinal=expected_cuda_device_ordinal,
                cycle_index=cycle_index,
                repetitions=2,
                timeout_secs=timeout_secs,
                host_approval_dir=host_approval_dir,
                seen_approval_ids=seen_approval_ids,
                evidence_dir=evidence_dir,
                server_pid=server_pid,
            )
        )

    return episodes


def count_checkpoint_artifact_mismatches(report: dict[str, Any]) -> int:
    """Count checkpoint source path vs `artifact_dir` mismatches across agent episodes (`P1`)."""
    mismatch_count = 0
    for ep in report.get("agent_episodes") or []:
        if not isinstance(ep, dict):
            continue
        if ep.get("checkpoint_artifact_mismatch") is True:
            mismatch_count += 1
            continue
        cp_src = ep.get("checkpoint_source_path")
        art_dir = (
            ep.get("artifact_dir")
            or ((ep.get("session_json") or {}).get("artifact_dir") if isinstance(ep.get("session_json"), dict) else None)
            or ((ep.get("result") or {}).get("artifact_dir") if isinstance(ep.get("result"), dict) else None)
        )
        chk = _verify_checkpoint_artifact_dir_match(cp_src, art_dir)
        if chk["checked"] and chk["mismatch"]:
            mismatch_count += 1
    summary_obj = report.get("summary")
    if isinstance(summary_obj, dict) and isinstance(summary_obj.get("checkpoint_artifact_mismatch_count"), int):
        mismatch_count = max(mismatch_count, summary_obj["checkpoint_artifact_mismatch_count"])
    return mismatch_count


def summarize_streaming_final_sse_attribution(report: dict[str, Any]) -> dict[str, Any]:
    """Verify 100% final-SSE `execution_attribution` across all streaming probes (`P1`)."""
    stream_cases: list[dict[str, Any]] = []
    if isinstance(report.get("streaming_cases"), list):
        stream_cases.extend(c for c in report["streaming_cases"] if isinstance(c, dict))
    for c in report.get("direct_cases") or []:
        if isinstance(c, dict) and c.get("is_streaming_sse") and c not in stream_cases:
            stream_cases.append(c)

    total = len(stream_cases)
    attributed = sum(
        1
        for c in stream_cases
        if bool(c.get("final_sse_attribution_verified")) and bool(c.get("attribution_verified"))
    )
    passed = sum(1 for c in stream_cases if bool(c.get("passed")))
    rate_pct = round(100.0 * attributed / total, 3) if total > 0 else None
    has_explicit_stream_key = "streaming_cases" in report
    if has_explicit_stream_key:
        gate_passed = total > 0 and attributed == total and passed == total
    else:
        gate_passed = attributed == total and passed == total

    return {
        "streaming_total": total,
        "streaming_passed": passed,
        "streaming_final_sse_attributed": attributed,
        "streaming_final_sse_attribution_rate_pct": rate_pct,
        "all_streaming_final_sse_attributed": gate_passed,
    }


def evaluate_suite_overall_pass(report: dict[str, Any]) -> bool:
    """Authoritative exit gate combining direct, streaming SSE, long-context, cache, 0 artifact mismatches & agent episodes."""
    direct = report.get("direct_cases") or []
    long_ctx = report.get("long_context_cases") or []
    agent_eps = report.get("agent_episodes") or []
    cache = report.get("appended_turn_cache") or {}

    if not direct or not long_ctx or not agent_eps:
        return False

    all_direct_ok = all(bool(c.get("passed")) for c in direct)
    all_long_ctx_ok = all(bool(c.get("passed")) for c in long_ctx)
    all_agent_ok = all(bool(ep.get("passed")) for ep in agent_eps)
    all_trees_clean = all(
        bool((ep.get("process_tree_cleanup") or {"clean": True}).get("clean", True))
        for ep in agent_eps
    )
    zero_cp_artifact_mismatches = count_checkpoint_artifact_mismatches(report) == 0
    stream_summary = summarize_streaming_final_sse_attribution(report)
    stream_ok = bool(stream_summary["all_streaming_final_sse_attributed"])
    cache_ok = (
        bool(cache.get("cache_reuse_verified"))
        and bool(cache.get("final_recall_exact"))
        and bool(cache.get("all_turns_attributed"))
    )
    return bool(
        all_direct_ok
        and all_long_ctx_ok
        and all_agent_ok
        and all_trees_clean
        and zero_cp_artifact_mismatches
        and stream_ok
        and cache_ok
    )


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(
        description="Selfware P2 Long-Horizon & Multi-Hour Agent Benchmark Harness (v4)"
    )
    parser.add_argument("--endpoint", help="Live OpenAI-compatible /v1 endpoint for live run")
    parser.add_argument("--requested-model", default=None, help="Expected model ID served by endpoint")
    parser.add_argument("--expected-gguf-sha256", default=None, help="Expected 64-hex GGUF SHA-256")
    parser.add_argument("--expected-compute-backend", default=None, help="Expected compute_backend label")
    parser.add_argument(
        "--expected-cuda-ordinal",
        type=int,
        default=None,
        help="Expected zero-based CUDA device ordinal (omit on CPU/Metal/Vulkan)",
    )
    parser.add_argument("--selfware-bin", type=Path, default=None, help="Path to selfware CLI binary")
    parser.add_argument("--cycles", type=int, default=2, help="Minimum varied held-out cycles to run")
    parser.add_argument(
        "--duration-seconds",
        type=float,
        default=0.0,
        help="Sustained multi-hour wall-clock target in seconds (e.g. 3600 small / 7200 large)",
    )
    parser.add_argument(
        "--multi-hour-tier",
        choices=("small", "large"),
        default=None,
        help="Convenience preset setting --duration-seconds to 3600 (small) or 7200 (large)",
    )
    parser.add_argument(
        "--agent-every-cycles",
        type=int,
        default=3,
        help="In multi-hour loops, execute a full 4-episode agent workload cycle every N direct cycles",
    )
    parser.add_argument(
        "--long-context-rows",
        default="100,300,600",
        help="Comma-separated row counts for stratified long-context needles",
    )
    parser.add_argument(
        "--case-timeout",
        type=float,
        default=180.0,
        help="Per-HTTP-request timeout in seconds (default: 180.0)",
    )
    parser.add_argument(
        "--agent-timeout",
        type=int,
        default=360,
        help="Per-agent-episode wall timeout in seconds (default: 360; use 900-1200 for 27B models)",
    )
    parser.add_argument(
        "--host-approval-dir",
        type=Path,
        default=None,
        help="Optional out-of-band trusted host approval directory for single-use fallback artifacts",
    )
    parser.add_argument(
        "--evidence-dir",
        type=Path,
        default=None,
        help="Optional directory to persist per-failure direct responses, stderr, checkpoints & server logs",
    )
    parser.add_argument("--server-pid", type=int, default=None, help="Optional server PID for memory sampling")
    parser.add_argument(
        "--ram-reserve-gib",
        type=float,
        default=8.0,
        help="RAM reserve in GiB for four-level capacity geometry_fit (default: 8.0 GiB)",
    )
    parser.add_argument(
        "--vram-reserve-gib",
        type=float,
        default=2.0,
        help="VRAM reserve in GiB for four-level capacity geometry_fit (default: 2.0 GiB)",
    )
    parser.add_argument(
        "--campaign-index",
        type=Path,
        default=None,
        help="Path to 7-stage / 192-configuration run-index.json for coverage ledger & resumable execution",
    )
    parser.add_argument(
        "--campaign-stages",
        default=",".join(CAMPAIGN_STAGE_ORDER),
        help="Comma-separated subset of 7 campaign stages (baseline,kv,agents,settings,cache,context,sustained)",
    )
    parser.add_argument(
        "--campaign-models",
        default=None,
        help="Optional comma-separated model slugs for campaign coverage ledger (default: all 6 canonical models)",
    )
    parser.add_argument(
        "--campaign-devices",
        default="cpu,cuda",
        help="Comma-separated device lanes for campaign coverage ledger (default: cpu,cuda)",
    )
    parser.add_argument("--output", type=Path, default=None, help="Optional JSON report output path")
    parser.add_argument(
        "--dry-run-plan",
        action="store_true",
        help="Emit stratified v4 benchmark plan & release matrix JSON and exit 0",
    )
    parser.add_argument(
        "--verify-release-matrix",
        action="store_true",
        help="Verify that SLQ and Windows CPU/CUDA are present in the canonical release matrix and exit 0",
    )
    args = parser.parse_args(argv)

    row_counts = tuple(int(x.strip()) for x in args.long_context_rows.split(",") if x.strip())
    target_duration = float(args.duration_seconds or 0.0)
    if args.multi_hour_tier and target_duration <= 0.0:
        target_duration = float(MULTI_HOUR_DURATION_DEFAULTS[args.multi_hour_tier])

    selected_campaign_stages = [
        s.strip().lower() for s in str(args.campaign_stages or "").split(",") if s.strip()
    ]
    selected_campaign_models = (
        [m.strip().lower() for m in str(args.campaign_models).split(",") if m.strip()]
        if args.campaign_models
        else None
    )
    selected_campaign_devices = [
        d.strip().lower() for d in str(args.campaign_devices or "cpu,cuda").split(",") if d.strip()
    ]
    ram_reserve_bytes = int(round(float(args.ram_reserve_gib) * GIB))
    vram_reserve_bytes = int(round(float(args.vram_reserve_gib) * GIB))

    release_matrix = build_release_matrix_manifest()
    if args.verify_release_matrix:
        ok = bool(
            release_matrix["includes_slq"]
            and release_matrix["includes_windows_cpu"]
            and release_matrix["includes_windows_cuda"]
            and release_matrix["total_required_cells"] == 36
        )
        print(
            json.dumps(
                {
                    "ok": ok,
                    "scorer_version": SCORER_VERSION,
                    "model_order": release_matrix["model_order"],
                    "lane_ids": release_matrix["lane_ids"],
                    "total_required_cells": release_matrix["total_required_cells"],
                },
                indent=2,
            )
        )
        return 0 if ok else 1

    if args.campaign_index is not None and not args.endpoint and not args.dry_run_plan:
        resumable = execute_resumable_campaign(
            args.campaign_index,
            stages=selected_campaign_stages,
            models=selected_campaign_models,
            devices=selected_campaign_devices,
            dry_run=True,
        )
        text = json.dumps(resumable, indent=2)
        if args.output:
            args.output.parent.mkdir(parents=True, exist_ok=True)
            args.output.write_text(text, encoding="utf-8")
        else:
            print(text)
        return 0

    if args.dry_run_plan:
        campaign_ledger = (
            execute_resumable_campaign(
                args.campaign_index,
                stages=selected_campaign_stages,
                models=selected_campaign_models,
                devices=selected_campaign_devices,
                dry_run=True,
            )
            if args.campaign_index is not None
            else build_campaign_coverage_ledger(
                {"runs": {}},
                models=selected_campaign_models,
                devices=selected_campaign_devices,
            )
        )
        plan = {
            "scorer_version": SCORER_VERSION,
            "scorer_sha256": scorer_sha256(),
            "release_matrix": release_matrix,
            "campaign_stage_expected_counts": dict(CAMPAIGN_STAGE_EXPECTED_COUNTS),
            "campaign_coverage_ledger": campaign_ledger,
            "four_level_capacity": build_four_level_capacity_report(
                ram_reserve_bytes=ram_reserve_bytes,
                vram_reserve_bytes=vram_reserve_bytes,
            ),
            "multi_hour_duration_defaults": MULTI_HOUR_DURATION_DEFAULTS,
            "target_duration_seconds": target_duration,
            "varied_cycles": [generate_varied_direct_cases(c) for c in range(args.cycles)],
            "streaming_direct_probes": [build_decode_64_stream_case(c) for c in range(args.cycles)],
            "stratified_long_context": generate_stratified_long_context_cases(row_counts=row_counts),
            "stratified_schemas": [generate_stratified_schema_cases(c) for c in range(args.cycles)],
            "varied_multifile_variants": [
                "billing_2file",
                "inventory_3file",
                "telemetry_2file",
                "scheduler_2file",
            ],
            "sustained_agent_episodes": [
                "sustained_ep1_grounded_exact_read",
                "sustained_ep2_multifile_billing_holdout",
                "sustained_c000_ep3_checkpoint_resume",
                "sustained_c000_ep4_repeated_process_cleanup",
            ],
        }
        text = json.dumps(plan, indent=2)
        if args.output:
            args.output.parent.mkdir(parents=True, exist_ok=True)
            args.output.write_text(text, encoding="utf-8")
        else:
            print(text)
        return 0

    if not args.endpoint:
        parser.error("--endpoint, --campaign-index, --dry-run-plan, or --verify-release-matrix is required")

    probed = probe_endpoint_expected_identity(args.endpoint)
    requested_model = args.requested_model or probed["model_id"]
    expected_sha = (args.expected_gguf_sha256 or probed["gguf_sha256"]).strip().lower()
    expected_backend = (args.expected_compute_backend or probed["compute_backend"]).strip()
    expected_ordinal = (
        args.expected_cuda_ordinal
        if args.expected_cuda_ordinal is not None
        else probed["cuda_device_ordinal"]
    )
    selfware_bin = args.selfware_bin or resolve_default_selfware_bin()
    if selfware_bin is None or not selfware_bin.is_file():
        raise RuntimeError(
            "Unable to locate `selfware` binary for sustained multi-file agent episodes; pass --selfware-bin"
        )

    host_approval_dir = args.host_approval_dir
    temp_approval_ctx = None
    if host_approval_dir is None:
        temp_approval_ctx = tempfile.TemporaryDirectory(prefix="sw_host_approvals_")
        host_approval_dir = Path(temp_approval_ctx.name)
    HostFallbackApprovalRegistry(host_approval_dir)

    try:
        url = f"{args.endpoint.rstrip('/')}/chat/completions"
        suite_t0 = time.time()
        host_attr_before = sample_host_and_process_attribution(
            server_pid=args.server_pid,
            agent_pid=None,
            is_pre_request_idle_probe=True,
        )
        report: dict[str, Any] = {
            "scorer_version": SCORER_VERSION,
            "scorer_sha256": scorer_sha256(),
            "selfware_binary": str(selfware_bin),
            "selfware_binary_sha256": sha256_file(selfware_bin),
            "endpoint": args.endpoint,
            "target_duration_seconds": target_duration,
            "bound_identity": {
                "requested_model": requested_model,
                "expected_gguf_sha256": expected_sha,
                "expected_compute_backend": expected_backend,
                "expected_cuda_device_ordinal": expected_ordinal,
            },
            "process_memory_before": sample_process_memory(args.server_pid),
            "host_attribution_before": host_attr_before,
            "memory_timeline": [],
            "direct_cases": [],
            "streaming_cases": [],
            "long_context_cases": [],
            "appended_turn_cache": run_appended_turn_cache_benchmark(
                args.endpoint,
                expected_gguf_sha256=expected_sha,
                expected_compute_backend=expected_backend,
                expected_cuda_device_ordinal=expected_ordinal,
                timeout=args.case_timeout,
            ),
            "agent_episodes": [],
        }

        cycle = 0
        agent_cycles_executed = 0
        while True:
            for case in generate_varied_direct_cases(cycle) + generate_stratified_schema_cases(cycle):
                t0 = time.time()
                resp = http_post_json(url, case["payload"], timeout=args.case_timeout)
                elapsed_ms = round((time.time() - t0) * 1000.0, 2)
                report["direct_cases"].append(
                    classify_direct_receipt(
                        case=case,
                        resp=resp,
                        elapsed_ms=elapsed_ms,
                        expected_gguf_sha256=expected_sha,
                        expected_compute_backend=expected_backend,
                        expected_cuda_device_ordinal=expected_ordinal,
                        expected_model=requested_model,
                        evidence_dir=args.evidence_dir,
                    )
                )

            stream_case = build_decode_64_stream_case(cycle)
            t0_stream = time.time()
            stream_resp = http_post_sse_json(url, stream_case["payload"], timeout=args.case_timeout)
            stream_elapsed_ms = round((time.time() - t0_stream) * 1000.0, 2)
            report["streaming_cases"].append(
                classify_direct_receipt(
                    case=stream_case,
                    resp=stream_resp,
                    elapsed_ms=stream_elapsed_ms,
                    expected_gguf_sha256=expected_sha,
                    expected_compute_backend=expected_backend,
                    expected_cuda_device_ordinal=expected_ordinal,
                    expected_model=requested_model,
                    evidence_dir=args.evidence_dir,
                )
            )

            if cycle == 0 or (target_duration > 0.0 and cycle % max(1, args.agent_every_cycles) == 0):
                for lc_case in generate_stratified_long_context_cases(
                    seed=9042 + cycle * 131, row_counts=row_counts
                ):
                    lc_case_copy = dict(lc_case)
                    if cycle > 0:
                        lc_case_copy["id"] = f"c{cycle:03d}_{lc_case['id']}"
                    t0 = time.time()
                    resp = http_post_json(url, lc_case_copy["payload"], timeout=args.case_timeout)
                    elapsed_ms = round((time.time() - t0) * 1000.0, 2)
                    report["long_context_cases"].append(
                        classify_direct_receipt(
                            case=lc_case_copy,
                            resp=resp,
                            elapsed_ms=elapsed_ms,
                            expected_gguf_sha256=expected_sha,
                            expected_compute_backend=expected_backend,
                            expected_cuda_device_ordinal=expected_ordinal,
                            expected_model=requested_model,
                            evidence_dir=args.evidence_dir,
                        )
                    )

                report["agent_episodes"].extend(
                    run_sustained_agent_episodes(
                        selfware_bin=selfware_bin,
                        endpoint=args.endpoint,
                        requested_model=requested_model,
                        expected_gguf_sha256=expected_sha,
                        expected_compute_backend=expected_backend,
                        expected_cuda_device_ordinal=expected_ordinal,
                        timeout_secs=args.agent_timeout,
                        cycle_index=agent_cycles_executed,
                        include_checkpoint_resume=True,
                        include_repeated_process_cleanup=True,
                        host_approval_dir=host_approval_dir,
                        evidence_dir=args.evidence_dir,
                        server_pid=args.server_pid,
                    )
                )
                agent_cycles_executed += 1

            cycle_host = sample_host_and_process_attribution(
                server_pid=args.server_pid,
                agent_pid=None,
                is_pre_request_idle_probe=False,
            )
            report["memory_timeline"].append(
                {
                    "cycle": cycle,
                    "warmup": False,
                    "elapsed_seconds": round(time.time() - suite_t0, 2),
                    "memory": cycle_host["server_process"],
                    "host_attribution": cycle_host,
                }
            )
            cycle += 1
            elapsed_total = time.time() - suite_t0
            if cycle >= max(1, args.cycles) and elapsed_total >= target_duration:
                break

        report["completed_cycles"] = cycle
        report["completed_agent_workload_cycles"] = agent_cycles_executed
        report["measured_wall_seconds"] = round(time.time() - suite_t0, 3)
        report["process_memory_after"] = sample_process_memory(args.server_pid)
        host_attr_after = sample_host_and_process_attribution(
            server_pid=args.server_pid,
            agent_pid=None,
            is_pre_request_idle_probe=False,
        )
        report["host_attribution_after"] = host_attr_after

        device_label = "cuda" if "cuda" in expected_backend.lower() else "cpu"
        inferred_slug = next(
            (m["slug"] for m in CANONICAL_RELEASE_MODELS if m["expected_gguf_sha256"] == expected_sha),
            requested_model,
        )
        capacity_events = [
            {
                **c,
                "slug": inferred_slug,
                "device": device_label,
                "kv_mode": "q8_0",
                "context": 32768,
            }
            for c in (report["direct_cases"] + report["long_context_cases"] + report["streaming_cases"])
        ]
        report["four_level_capacity"] = build_four_level_capacity_report(
            events=capacity_events,
            ram_reserve_bytes=ram_reserve_bytes,
            vram_reserve_bytes=vram_reserve_bytes,
        )
        report["sustained_drift"] = evaluate_sustained_drift(
            report["direct_cases"] + report["long_context_cases"]
        )
        report["memory_leak_evidence"] = evaluate_memory_leak_evidence(report["memory_timeline"])
        if args.campaign_index is not None:
            report["campaign_coverage_ledger"] = execute_resumable_campaign(
                args.campaign_index,
                stages=selected_campaign_stages,
                models=selected_campaign_models,
                devices=selected_campaign_devices,
                dry_run=True,
            )["ledger_after"]

        any_contended = bool(
            host_attr_before.get("host_contended")
            or host_attr_after.get("host_contended")
            or any(
                bool((item.get("host_attribution") or {}).get("host_contended"))
                for item in report["memory_timeline"]
            )
        )
        cp_art_mismatches = count_checkpoint_artifact_mismatches(report)
        stream_summary = summarize_streaming_final_sse_attribution(report)
        overall_ok = evaluate_suite_overall_pass(report)
        report["summary"] = {
            "completed_cycles": cycle,
            "completed_agent_workload_cycles": agent_cycles_executed,
            "measured_wall_seconds": report["measured_wall_seconds"],
            "direct_passed": sum(1 for c in report["direct_cases"] if c.get("passed")),
            "direct_total": len(report["direct_cases"]),
            "streaming_passed": stream_summary["streaming_passed"],
            "streaming_total": stream_summary["streaming_total"],
            "streaming_final_sse_attribution_rate_pct": stream_summary[
                "streaming_final_sse_attribution_rate_pct"
            ],
            "long_context_passed": sum(1 for c in report["long_context_cases"] if c.get("passed")),
            "long_context_total": len(report["long_context_cases"]),
            "cache_reuse_verified": report["appended_turn_cache"].get("cache_reuse_verified"),
            "final_recall_exact": report["appended_turn_cache"].get("final_recall_exact"),
            "cache_all_turns_attributed": report["appended_turn_cache"].get("all_turns_attributed"),
            "agent_episodes_passed": sum(1 for ep in report["agent_episodes"] if ep.get("passed")),
            "agent_episodes_total": len(report["agent_episodes"]),
            "checkpoint_artifact_mismatch_count": cp_art_mismatches,
            "all_process_trees_clean": all(
                bool((ep.get("process_tree_cleanup") or {"clean": True}).get("clean", True))
                for ep in report["agent_episodes"]
            ),
            "host_contended": any_contended,
            "repeat_on_idle_host_required": any_contended,
            "sustained_drift_verdict": report["sustained_drift"]["verdict"],
            "memory_leak_verdict": report["memory_leak_evidence"]["verdict"],
            "overall_passed": overall_ok,
        }
        text = json.dumps(report, indent=2)
        if args.output:
            args.output.parent.mkdir(parents=True, exist_ok=True)
            args.output.write_text(text, encoding="utf-8")
        else:
            print(text)
        return 0 if overall_ok else 1
    finally:
        if temp_approval_ctx is not None:
            temp_approval_ctx.cleanup()


if __name__ == "__main__":
    sys.exit(main())
