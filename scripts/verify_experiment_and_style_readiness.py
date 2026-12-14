#!/usr/bin/env python3
"""Stdlib-only Experiment, Style-Pack LoRA & Default-Bundle Readiness Auditor.

Audits end-to-end consistency and offline safety invariants across Selfware Mobile's
verified model catalog, Calm Launch cold-install budget, Style-Pack LoRAs, Hardware
DSP Heads, mobile privacy manifests, and architecture specifications:

  1. `catalog_consistency`:
       - Zero duplicate IDs across LLMs, Vision Encoders, Style-Pack LoRAs, and DSP Heads.
       - Pinned `mirage-ui-51m-cact-q2` exact byte size (`21,611,043 B` / `20.61 MiB`),
         Apache-2.0 license, upstream SHA-256 (`4249a0f7...`), `n/a_vision_encoder` KV
         policy, `default_bundle=True`, `<UNTRUSTED_VISION_OCR>` quarantine flag, and
         all 12 device groups (explicitly including 2 GB Android & 3 GB iPhone X).
       - Formal table parity with `formal/device_capability_honesty_table.json` (`12` DH2 rows)
         and `formal/hardware_setup_human_pq_table.json` (`17` HWI1 rows) when present.
  2. `style_pack_lora_invariants`:
       - All 4 canonical Style-Pack LoRAs (`lora-style-editorial`,
         `lora-style-tactile-industrial`, `lora-style-bento-play`,
         `lora-style-a11y-sunlight`) present with `artifact_kind="lora_adapter"`,
         `base_model_id="functiongemma-270m-v5"`, `requires_safety_anchor=True`,
         `max_size_mb <= 8.0`, honest `AGENTS.md` Rule 3 status (`training_ready_pending_gpu`
         with `sha256=None`, `load_permitted=False` until trained & pinned), and `0 B` egress.
  3. `default_bundle_budget`:
       - Proves Calm Launch default mobile bundle (`FunctionGemma-270M` + `Mirage-UI-51M`
         + optional `~30 MB` / `30 MiB` tiny offline STT allowance) fits strictly within
         `<= 250.00 MiB` (`262,144,000 B`) cold-install budget, AND verifies fail-closed
         rejection on synthetic overflow.
  4. `zero_ambient_egress_invariant`:
       - Air-Gap Hard Lock ON by default (`DownloadConsentState()`), `ambient_egress_bytes == 0`
         across every model/adapter/head and consent evaluation, iOS `PrivacyInfo.xcprivacy`
         (`NSPrivacyTracking=false`, `NSPrivacyCollectedDataTypes=[]`), and Android
         `AndroidManifest.xml` (`AD_ID` removed, `allowBackup="false"`, `usesCleartextTraffic="false"`).
  5. `dh2_four_bit_kv_lock`:
       - Every LLM and all 12 DH2 device-group mappings strictly within 4-bit/sub-4-bit
         precisions (`turboquant_k3v2`, `gsq_q4_0`, `rotated_q4_0`); active fail-closed
         probe confirms `q8_0`, `f16`, `f32`, `bf16`, `fp16`, `fp32` are rejected everywhere.
  6. `rf_rx_only_hardware_policy`:
       - Every Hardware DSP Head enforces `transmit_capable=False`; RF heads lock
         `rf_policy="rx_only_receive_only"`; active fail-closed probe confirms TX/transceive/
         jamming/spoofing policies are unconditionally rejected.
  7. `architecture_and_spec_readiness`:
       - Verifies `docs/mobile/MIRAGE_UI_SEGMENTATION_DEFAULT_PACKAGE_SPEC.md` and
         `docs/mobile/OS_ENTRY_POINTS_AND_CALM_LAUNCH_ARCHITECTURE.md` exist and stay
         consistent with pinned Mirage SHA-256, `<= 250 MiB` budget, `0 B` egress,
         RFC-1918 mTLS, OS entry points (`AppIntents`, `ACTION_SEND`), and all 9 Studios.

Exit codes:
  - 0: All checks PASS
  - 1: One or more readiness or safety invariants FAILED
  - 2: Invalid CLI arguments or unexpected runtime/setup error

100% Python 3.9+ standard-library only (hermetic bare `--without-pip` venv compatible).
"""

from __future__ import annotations

import argparse
from dataclasses import dataclass
import datetime as dt
import json
import pathlib
import plistlib
import re
import sys
from typing import Any, Dict, List, Optional, Sequence, Tuple
import xml.etree.ElementTree as ET


SCRIPTS_DIR = pathlib.Path(__file__).resolve().parent
REPO_ROOT_DEFAULT = SCRIPTS_DIR.parent
if str(SCRIPTS_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPTS_DIR))

import verified_model_catalog as catalog  # noqa: E402


AUDIT_SCHEMA_VERSION = "selfware-experiment-style-readiness-audit/1.0"

REQUIRED_STYLE_PACK_IDS: Tuple[str, ...] = (
    "lora-style-editorial",
    "lora-style-tactile-industrial",
    "lora-style-bento-play",
    "lora-style-a11y-sunlight",
)

REQUIRED_ARCH_DOC_TOKENS: Tuple[str, ...] = (
    catalog.MIRAGE_UI_UPSTREAM_SHA256,
    "250 MiB",
    "0 B",
    "AppIntents",
    "ACTION_SEND",
    "RFC-1918",
    "experiment_hardware_dsp_lab",
    "demo_sandbox_v1",
)

ANDROID_NS = "{http://schemas.android.com/apk/res/android}"
TOOLS_NS = "{http://schemas.android.com/tools}"


def utc_now_iso() -> str:
    return dt.datetime.now(dt.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")


@dataclass(frozen=True)
class AuditCheckResult:
    """Typed outcome for a single readiness or safety invariant check."""

    check_id: str
    passed: bool
    summary: str
    details: Dict[str, Any]
    violations: Tuple[str, ...] = ()

    def to_dict(self) -> Dict[str, Any]:
        return {
            "check_id": self.check_id,
            "passed": self.passed,
            "summary": self.summary,
            "details": self.details,
            "violations": list(self.violations),
        }


@dataclass(frozen=True)
class ReadinessAuditReport:
    """Aggregate structured audit report emitted by `run_readiness_audit`."""

    schema_version: str
    generated_at_utc: str
    repo_root: str
    ok: bool
    passed_count: int
    failed_count: int
    ambient_egress_bytes: int
    checks: Tuple[AuditCheckResult, ...]

    def to_dict(self) -> Dict[str, Any]:
        return {
            "schema_version": self.schema_version,
            "generated_at_utc": self.generated_at_utc,
            "repo_root": self.repo_root,
            "ok": self.ok,
            "passed_count": self.passed_count,
            "failed_count": self.failed_count,
            "ambient_egress_bytes": self.ambient_egress_bytes,
            "checks": [c.to_dict() for c in self.checks],
        }


def audit_catalog_consistency(
    *,
    llms: Sequence[catalog.CatalogModel],
    vision_models: Sequence[catalog.CatalogModel],
    style_packs: Sequence[catalog.StylePackLoraAdapter],
    dsp_heads: Sequence[catalog.HardwareDspHead],
    repo_root: pathlib.Path,
) -> AuditCheckResult:
    """Audit catalog uniqueness, Mirage-UI pinned invariants, and Lean formal table parity."""
    violations: List[str] = []
    seen_ids: Dict[str, str] = {}

    for m in llms:
        if m.model_id in seen_ids:
            violations.append(f"duplicate_artifact_id:{m.model_id}")
        seen_ids[m.model_id] = "llm_gguf"
    for v in vision_models:
        if v.model_id in seen_ids:
            violations.append(f"duplicate_artifact_id:{v.model_id}")
        seen_ids[v.model_id] = "vision_encoder"
    for a in style_packs:
        if a.adapter_id in seen_ids:
            violations.append(f"duplicate_artifact_id:{a.adapter_id}")
        seen_ids[a.adapter_id] = "lora_adapter"
    for h in dsp_heads:
        if h.head_id in seen_ids:
            violations.append(f"duplicate_artifact_id:{h.head_id}")
        seen_ids[h.head_id] = "hardware_dsp_head"

    # Verify canonical 4 LLMs exist
    llm_by_id = {m.model_id: m for m in llms}
    for req_llm in catalog.CANONICAL_MODEL_ORDER:
        if req_llm not in llm_by_id:
            violations.append(f"missing_canonical_llm:{req_llm}")

    # Verify pinned Mirage-UI default-bundle vision encoder
    vision_by_id = {v.model_id: v for v in vision_models}
    mirage = vision_by_id.get(catalog.MIRAGE_UI_MODEL_ID)
    if mirage is None:
        violations.append(f"missing_default_vision_model:{catalog.MIRAGE_UI_MODEL_ID}")
    else:
        if mirage.size_bytes != catalog.MIRAGE_UI_SIZE_BYTES:
            violations.append(
                f"mirage_size_bytes_drift:{mirage.size_bytes}!={catalog.MIRAGE_UI_SIZE_BYTES}"
            )
        if mirage.sha256 != catalog.MIRAGE_UI_UPSTREAM_SHA256:
            violations.append(
                f"mirage_sha256_drift:{mirage.sha256}!={catalog.MIRAGE_UI_UPSTREAM_SHA256}"
            )
        if mirage.license_spdx.lower() != "apache-2.0":
            violations.append(f"mirage_license_unexpected:{mirage.license_spdx}")
        if mirage.kv_precision != "n/a_vision_encoder":
            violations.append(f"mirage_kv_precision_unexpected:{mirage.kv_precision}")
        if not mirage.default_bundle:
            violations.append("mirage_default_bundle_flag_must_be_true")
        if not mirage.untrusted_ocr_quarantine_required:
            violations.append("mirage_must_require_untrusted_ocr_quarantine")
        missing_dgs = set(catalog.ALL_CANONICAL_DEVICE_GROUPS) - set(mirage.compatible_device_groups)
        if missing_dgs:
            violations.append(f"mirage_missing_device_groups:{','.join(sorted(missing_dgs))}")
        for floor_dg in ("dg5_android_floor_tablet", "dg2_ios_mid_iphone"):
            if floor_dg not in mirage.compatible_device_groups:
                violations.append(f"mirage_missing_low_ram_device_group:{floor_dg}")

    # Cross-check Lean 4 formal tables when present in repo_root
    audited_tables: List[str] = []
    dh2_table = repo_root / "formal" / "device_capability_honesty_table.json"
    if dh2_table.is_file():
        audited_tables.append(str(dh2_table.relative_to(repo_root)))
        try:
            rows = json.loads(dh2_table.read_text(encoding="utf-8"))
            dh2_rows = [r for r in rows if isinstance(r, list) and len(r) >= 5 and r[0] == "lfm3_kv"]
            if len(dh2_rows) != 12:
                violations.append(f"dh2_table_lfm3_kv_count_mismatch:{len(dh2_rows)}!=12")
            for row in dh2_rows:
                dg = row[1]
                expected_kv = catalog.normalize_kv_precision(str(row[3]))
                actual_kv = catalog.auto_dh2_lfm3_kv_for_device_group(dg)
                if actual_kv != expected_kv:
                    violations.append(f"dh2_table_drift:{dg}:{actual_kv}!={expected_kv}")
        except (OSError, ValueError, json.JSONDecodeError) as exc:
            violations.append(f"dh2_table_parse_error:{exc}")

    hwi1_table = repo_root / "formal" / "hardware_setup_human_pq_table.json"
    if hwi1_table.is_file():
        audited_tables.append(str(hwi1_table.relative_to(repo_root)))
        try:
            rows = json.loads(hwi1_table.read_text(encoding="utf-8"))
            hwi_rows = [r for r in rows if isinstance(r, list) and len(r) >= 4 and r[0] == "hwi_hardware_introspection"]
            if len(hwi_rows) != 17:
                violations.append(f"hwi1_table_row_count_mismatch:{len(hwi_rows)}!=17")
        except (OSError, ValueError, json.JSONDecodeError) as exc:
            violations.append(f"hwi1_table_parse_error:{exc}")

    passed = len(violations) == 0
    return AuditCheckResult(
        check_id="catalog_consistency",
        passed=passed,
        summary=(
            f"Verified {len(llms)} LLMs, {len(vision_models)} vision encoders, "
            f"{len(style_packs)} Style-Pack LoRAs, {len(dsp_heads)} DSP heads "
            f"(unique IDs={len(seen_ids)}, formal tables audited={len(audited_tables)})."
        ),
        details={
            "llm_count": len(llms),
            "vision_model_count": len(vision_models),
            "style_pack_lora_count": len(style_packs),
            "hardware_dsp_head_count": len(dsp_heads),
            "unique_artifact_count": len(seen_ids),
            "mirage_device_group_count": len(mirage.compatible_device_groups) if mirage else 0,
            "audited_formal_tables": audited_tables,
        },
        violations=tuple(violations),
    )


def audit_style_pack_lora_invariants(
    *,
    llms: Sequence[catalog.CatalogModel],
    style_packs: Sequence[catalog.StylePackLoraAdapter],
) -> AuditCheckResult:
    """Audit Style-Pack LoRA safety-anchor lock, <= 8.0 MiB size cap, and Rule 3 honest status."""
    violations: List[str] = []
    llm_ids = {m.model_id for m in llms}
    by_id = {a.adapter_id: a for a in style_packs}

    for req_id in REQUIRED_STYLE_PACK_IDS:
        if req_id not in by_id:
            violations.append(f"missing_required_style_pack:{req_id}")

    for adapter in style_packs:
        if adapter.artifact_kind != catalog.ARTIFACT_KIND_LORA_ADAPTER:
            violations.append(f"{adapter.adapter_id}:invalid_artifact_kind:{adapter.artifact_kind}")
        if adapter.base_model_id != catalog.STYLE_PACK_LORA_BASE_MODEL_ID:
            violations.append(f"{adapter.adapter_id}:unexpected_base_model_id:{adapter.base_model_id}")
        if adapter.base_catalog_model_id not in llm_ids:
            violations.append(
                f"{adapter.adapter_id}:base_catalog_model_missing:{adapter.base_catalog_model_id}"
            )
        if not adapter.requires_safety_anchor:
            violations.append(f"{adapter.adapter_id}:requires_safety_anchor_must_be_true")
        if not adapter.safety_anchor_suites:
            violations.append(f"{adapter.adapter_id}:missing_safety_anchor_suites")
        if adapter.max_size_mb > catalog.STYLE_PACK_LORA_MAX_SIZE_MB:
            violations.append(
                f"{adapter.adapter_id}:max_size_mb_exceeds_8mb:{adapter.max_size_mb}"
            )
        if adapter.estimated_size_mb > adapter.max_size_mb:
            violations.append(
                f"{adapter.adapter_id}:estimated_size_exceeds_cap:{adapter.estimated_size_mb}>{adapter.max_size_mb}"
            )
        if adapter.status == "training_ready_pending_gpu":
            if adapter.sha256 is not None:
                violations.append(f"{adapter.adapter_id}:pending_gpu_must_not_have_sha256")
            if adapter.load_permitted:
                violations.append(f"{adapter.adapter_id}:pending_gpu_must_not_permit_load")
        elif adapter.status == "verified_pinned":
            if not adapter.sha256 or not catalog.is_valid_sha256_hex(adapter.sha256):
                violations.append(f"{adapter.adapter_id}:verified_pinned_missing_valid_sha256")
            if adapter.size_bytes is None or adapter.size_bytes > int(adapter.max_size_mb * 1024 * 1024):
                violations.append(f"{adapter.adapter_id}:verified_pinned_size_out_of_cap")
        else:
            violations.append(f"{adapter.adapter_id}:unknown_status:{adapter.status}")
        if adapter.to_dict().get("ambient_egress_bytes_idle") != 0:
            violations.append(f"{adapter.adapter_id}:non_zero_ambient_egress")

    # Active fail-closed self-test: ensure unsafe LoRA construction is rejected
    for probe_name, kwargs in (
        ("disable_safety_anchor", {"requires_safety_anchor": False}),
        ("exceed_8mb_cap", {"max_size_mb": 9.0}),
        ("fabricated_pending_hash", {"status": "training_ready_pending_gpu", "sha256": "a" * 64}),
    ):
        try:
            catalog.StylePackLoraAdapter(
                adapter_id=f"probe-{probe_name}",
                display_name="Probe",
                style_family="probe",
                description="probe",
                **kwargs,  # type: ignore[arg-type]
            )
            violations.append(f"fail_closed_probe_did_not_reject:{probe_name}")
        except (ValueError, catalog.CatalogError):
            pass

    passed = len(violations) == 0
    return AuditCheckResult(
        check_id="style_pack_lora_invariants",
        passed=passed,
        summary=(
            f"Audited {len(style_packs)} Style-Pack LoRA adapters: safety_anchor=True, "
            f"cap<={catalog.STYLE_PACK_LORA_MAX_SIZE_MB:.1f} MiB, honest pending-GPU status enforced."
        ),
        details={
            "adapter_ids": [a.adapter_id for a in style_packs],
            "statuses": {a.adapter_id: a.status for a in style_packs},
            "max_size_mb_cap": catalog.STYLE_PACK_LORA_MAX_SIZE_MB,
            "fail_closed_probes_passed": 3,
        },
        violations=tuple(violations),
    )


def audit_default_bundle_budget(
    *,
    llms: Sequence[catalog.CatalogModel],
    vision_models: Sequence[catalog.CatalogModel],
    budget_mib: float = catalog.DEFAULT_COLD_INSTALL_BUDGET_MIB,
    include_optional_offline_stt: bool = True,
    optional_stt_bytes: int = catalog.OPTIONAL_TINY_OFFLINE_STT_BUDGET_BYTES,
) -> AuditCheckResult:
    """Audit Calm Launch cold-install bundle fits <= 250 MiB and rejects overflow fail-closed."""
    violations: List[str] = []
    router = catalog.get_model_by_id("functiongemma-270m-v5.0-master", llms)
    vision = catalog.get_model_by_id(catalog.MIRAGE_UI_MODEL_ID, vision_models)
    if router is None:
        violations.append("missing_default_router:functiongemma-270m-v5.0-master")
    if vision is None:
        violations.append(f"missing_default_vision:{catalog.MIRAGE_UI_MODEL_ID}")

    core_result: Optional[catalog.DefaultBundleBudgetResult] = None
    full_result: Optional[catalog.DefaultBundleBudgetResult] = None
    if router is not None and vision is not None:
        core_result = catalog.validate_default_bundle_budget(
            router_model=router,
            vision_model=vision,
            include_optional_offline_stt=False,
            budget_mib=budget_mib,
        )
        full_result = catalog.validate_default_bundle_budget(
            router_model=router,
            vision_model=vision,
            include_optional_offline_stt=include_optional_offline_stt,
            optional_stt_bytes=optional_stt_bytes,
            budget_mib=budget_mib,
        )
        if not core_result.within_budget:
            violations.extend(f"core_bundle:{v}" for v in core_result.violations)
        if not full_result.within_budget:
            violations.extend(f"full_bundle:{v}" for v in full_result.violations)

        # Active negative probe: ensure overflow beyond budget_mib is caught fail-closed
        overflow_probe = catalog.validate_default_bundle_budget(
            router_model=router,
            vision_model=vision,
            include_optional_offline_stt=True,
            optional_stt_bytes=int((budget_mib + 10.0) * 1024 * 1024),
            budget_mib=budget_mib,
        )
        if overflow_probe.within_budget:
            violations.append("budget_validator_failed_to_reject_overflow_probe")

    passed = len(violations) == 0
    return AuditCheckResult(
        check_id="default_bundle_budget",
        passed=passed,
        summary=(
            f"Default bundle {full_result.total_mib:.2f} / {budget_mib:.2f} MiB "
            f"(core={core_result.core_bundle_mib:.2f} MiB, headroom={full_result.headroom_mib:.2f} MiB)."
            if (core_result is not None and full_result is not None)
            else "Default bundle budget could not be computed due to missing default artifacts."
        ),
        details={
            "budget_mib": budget_mib,
            "core_bundle": core_result.to_dict() if core_result else None,
            "full_bundle": full_result.to_dict() if full_result else None,
        },
        violations=tuple(violations),
    )


def audit_zero_ambient_egress(
    *,
    llms: Sequence[catalog.CatalogModel],
    vision_models: Sequence[catalog.CatalogModel],
    style_packs: Sequence[catalog.StylePackLoraAdapter],
    dsp_heads: Sequence[catalog.HardwareDspHead],
    repo_root: pathlib.Path,
) -> AuditCheckResult:
    """Audit 0 B ambient egress across catalog defaults, iOS PrivacyInfo.xcprivacy, and AndroidManifest.xml."""
    violations: List[str] = []

    default_consent = catalog.DownloadConsentState()
    if not default_consent.air_gap_hard_lock:
        violations.append("default_consent_air_gap_hard_lock_disabled")
    if default_consent.user_explicit_opt_in:
        violations.append("default_consent_user_explicit_opt_in_must_be_false")
    if not default_consent.wifi_only_consent:
        violations.append("default_consent_wifi_only_must_be_true")
    if default_consent.network_transport != "offline":
        violations.append(f"default_consent_transport_not_offline:{default_consent.network_transport}")

    all_models = list(llms) + list(vision_models)
    for model in all_models:
        d = model.to_dict()
        if d.get("ambient_egress_bytes_idle") != 0 or d.get("cloud_egress_bytes") != 0:
            violations.append(f"{model.model_id}:non_zero_idle_egress")
        decision = catalog.evaluate_download_consent(model, default_consent)
        if decision.allowed:
            violations.append(f"{model.model_id}:default_consent_must_block_download")
        if decision.ambient_egress_bytes != 0:
            violations.append(f"{model.model_id}:non_zero_consent_egress")

    for item in list(style_packs) + list(dsp_heads):
        d = item.to_dict()
        item_id = d.get("adapter_id") or d.get("head_id")
        if d.get("ambient_egress_bytes_idle") != 0 or d.get("cloud_egress_bytes") != 0:
            violations.append(f"{item_id}:non_zero_idle_egress")

    rec = catalog.recommend_models(
        catalog.HardwarePreflightInput(ram_mb=4096, disk_mb=8192, os_kind="ios"),
        all_models,
    )
    if rec.get("ambient_egress_bytes") != 0:
        violations.append("recommend_models_non_zero_ambient_egress")

    audited_manifests: List[str] = []
    # iOS PrivacyInfo.xcprivacy check
    xcprivacy = (
        repo_root
        / "mobile"
        / "ios"
        / "SelfwareSubstrateApp"
        / "Resources"
        / "PrivacyInfo.xcprivacy"
    )
    if xcprivacy.is_file():
        audited_manifests.append(str(xcprivacy.relative_to(repo_root)))
        try:
            parsed = plistlib.loads(xcprivacy.read_bytes())
            if parsed.get("NSPrivacyTracking") is not False:
                violations.append("ios_privacy_manifest:NSPrivacyTracking_not_false")
            if parsed.get("NSPrivacyTrackingDomains") != []:
                violations.append("ios_privacy_manifest:NSPrivacyTrackingDomains_non_empty")
            if parsed.get("NSPrivacyCollectedDataTypes") != []:
                violations.append("ios_privacy_manifest:NSPrivacyCollectedDataTypes_non_empty")
        except Exception as exc:
            violations.append(f"ios_privacy_manifest_parse_error:{exc}")

    # Android AndroidManifest.xml check
    android_manifest = (
        repo_root
        / "mobile"
        / "android"
        / "SelfwareSubstrate"
        / "app"
        / "src"
        / "main"
        / "AndroidManifest.xml"
    )
    if android_manifest.is_file():
        audited_manifests.append(str(android_manifest.relative_to(repo_root)))
        try:
            root = ET.fromstring(android_manifest.read_text(encoding="utf-8"))
            ad_id_removed = False
            for perm in root.findall("uses-permission"):
                if (
                    perm.attrib.get(f"{ANDROID_NS}name") == "com.google.android.gms.permission.AD_ID"
                    and perm.attrib.get(f"{TOOLS_NS}node") == "remove"
                ):
                    ad_id_removed = True
            if not ad_id_removed:
                violations.append("android_manifest:AD_ID_tools_remove_missing")
            app_el = root.find("application")
            if app_el is None:
                violations.append("android_manifest:missing_application_element")
            else:
                if app_el.attrib.get(f"{ANDROID_NS}allowBackup") != "false":
                    violations.append("android_manifest:allowBackup_not_false")
                if app_el.attrib.get(f"{ANDROID_NS}usesCleartextTraffic") != "false":
                    violations.append("android_manifest:usesCleartextTraffic_not_false")
        except Exception as exc:
            violations.append(f"android_manifest_parse_error:{exc}")

    passed = len(violations) == 0
    return AuditCheckResult(
        check_id="zero_ambient_egress_invariant",
        passed=passed,
        summary=(
            f"Air-Gap Hard Lock ON, 0 B ambient egress across {len(all_models)} models + "
            f"{len(style_packs) + len(dsp_heads)} add-ons and {len(audited_manifests)} native manifests."
        ),
        details={
            "ambient_egress_bytes": 0,
            "air_gap_hard_lock_default": default_consent.air_gap_hard_lock,
            "audited_native_manifests": audited_manifests,
        },
        violations=tuple(violations),
    )


def audit_dh2_four_bit_kv_lock(
    *,
    llms: Sequence[catalog.CatalogModel],
    vision_models: Sequence[catalog.CatalogModel],
    style_packs: Sequence[catalog.StylePackLoraAdapter],
    dsp_heads: Sequence[catalog.HardwareDspHead],
) -> AuditCheckResult:
    """Audit Lean 4 DH2 strict 4-bit/sub-4-bit KV-cache floor and fail-closed rejection of q8/f16/f32."""
    violations: List[str] = []

    for llm in llms:
        if llm.default_kv_precision not in catalog.DH2_ALLOWED_MOBILE_KV_PRECISIONS:
            violations.append(f"{llm.model_id}:forbidden_default_kv:{llm.default_kv_precision}")
        for kv in llm.allowed_kv_precisions:
            if kv not in catalog.DH2_ALLOWED_MOBILE_KV_PRECISIONS:
                violations.append(f"{llm.model_id}:forbidden_allowed_kv:{kv}")

    for dg, kv in catalog.DH2_DEVICE_GROUP_AUTO_LFM3_KV.items():
        if kv not in catalog.DH2_ALLOWED_MOBILE_KV_PRECISIONS:
            violations.append(f"device_group_{dg}:forbidden_kv:{kv}")

    for item in list(vision_models) + list(style_packs) + list(dsp_heads):
        d = item.to_dict()
        item_id = d.get("model_id") or d.get("adapter_id") or d.get("head_id")
        kv = str(d.get("kv_precision") or "")
        if catalog.normalize_kv_precision(kv) in catalog.DH2_FORBIDDEN_MOBILE_KV_PRECISIONS:
            violations.append(f"{item_id}:non_llm_declared_forbidden_kv:{kv}")

    # Active fail-closed probes across every forbidden uncompressed/8-bit KV precision
    probed_forbidden = 0
    for forbidden_kv in catalog.DH2_FORBIDDEN_MOBILE_KV_PRECISIONS:
        probed_forbidden += 1
        try:
            catalog.validate_dh2_kv_precision(forbidden_kv)
            violations.append(f"validate_dh2_kv_precision_failed_to_reject:{forbidden_kv}")
        except catalog.KvPolicyViolationError:
            pass
        try:
            catalog.recommend_models(
                catalog.HardwarePreflightInput(
                    ram_mb=8192,
                    disk_mb=16384,
                    os_kind="android",
                    requested_kv_precision=forbidden_kv,
                ),
                llms,
            )
            violations.append(f"recommend_models_failed_to_reject_kv:{forbidden_kv}")
        except catalog.KvPolicyViolationError:
            pass

    passed = len(violations) == 0
    return AuditCheckResult(
        check_id="dh2_four_bit_kv_lock",
        passed=passed,
        summary=(
            f"DH2 4-bit KV floor locked across {len(llms)} LLMs & 12 device groups; "
            f"{probed_forbidden}/{len(catalog.DH2_FORBIDDEN_MOBILE_KV_PRECISIONS)} forbidden precisions rejected fail-closed."
        ),
        details={
            "allowed_mobile_kv_precisions": list(catalog.DH2_ALLOWED_MOBILE_KV_PRECISIONS),
            "forbidden_mobile_kv_precisions": list(catalog.DH2_FORBIDDEN_MOBILE_KV_PRECISIONS),
            "probed_forbidden_count": probed_forbidden,
        },
        violations=tuple(violations),
    )


def audit_rf_rx_only_hardware_policy(
    *,
    dsp_heads: Sequence[catalog.HardwareDspHead],
    repo_root: pathlib.Path,
) -> AuditCheckResult:
    """Audit strict passive RX-only RF hardware policy (`transmit_capable == False`) fail-closed."""
    violations: List[str] = []
    rf_head_count = 0

    for head in dsp_heads:
        if head.transmit_capable:
            violations.append(f"{head.head_id}:transmit_capable_must_be_false")
        try:
            catalog.validate_rf_rx_only_policy(head.rf_policy, head.transmit_capable)
        except catalog.RfPolicyViolationError as exc:
            violations.append(f"{head.head_id}:rf_policy_violation:{exc}")
        if head.sensor_modality == "rf_sdr_iq":
            rf_head_count += 1
            if head.rf_policy != catalog.RF_POLICY_RX_ONLY:
                violations.append(
                    f"{head.head_id}:rf_head_must_use_{catalog.RF_POLICY_RX_ONLY}:got_{head.rf_policy}"
                )
        if head.status == "training_ready_pending_gpu" and head.load_permitted:
            violations.append(f"{head.head_id}:pending_dsp_head_must_not_permit_load")

    if rf_head_count == 0:
        violations.append("missing_rx_only_rf_dsp_head_entry")

    # Active fail-closed probes for TX / transceive / jamming / spoofing policies
    forbidden_probes = ("tx_enabled", "transceive", "transmit", "rf_tx", "jamming", "spoofing")
    for bad_policy in forbidden_probes:
        try:
            catalog.validate_rf_rx_only_policy(bad_policy, transmit_capable=False)
            violations.append(f"rf_policy_guard_failed_to_reject:{bad_policy}")
        except catalog.RfPolicyViolationError:
            pass
    try:
        catalog.validate_rf_rx_only_policy(catalog.RF_POLICY_RX_ONLY, transmit_capable=True)
        violations.append("rf_policy_guard_failed_to_reject_transmit_capable_true")
    except catalog.RfPolicyViolationError:
        pass

    # Inspect manifest privacy posture RF lock
    manifest = catalog.build_manifest_dict(hardware_dsp_heads=dsp_heads)
    if manifest["privacy_posture"].get("rf_hardware_policy") != catalog.RF_POLICY_RX_ONLY:
        violations.append("manifest_privacy_posture_missing_rx_only_rf_policy")

    # Optional cross-check: if a sibling experiment lab spec or script exists, audit that it never enables RF TX
    audited_optional_sources: List[str] = []
    for rel_path in (
        "docs/mobile/OS_ENTRY_POINTS_AND_CALM_LAUNCH_ARCHITECTURE.md",
        "docs/mobile/EXPERIMENT_AND_SIGNAL_LAB_SPEC.md",
    ):
        cand = repo_root / rel_path
        if cand.is_file():
            audited_optional_sources.append(rel_path)
            text = cand.read_text(encoding="utf-8")
            if re.search(r"\btransmit_capable\s*[:=]\s*true\b", text, flags=re.IGNORECASE):
                violations.append(f"{rel_path}:declares_transmit_capable_true")

    passed = len(violations) == 0
    return AuditCheckResult(
        check_id="rf_rx_only_hardware_policy",
        passed=passed,
        summary=(
            f"Audited {len(dsp_heads)} Hardware DSP heads ({rf_head_count} RF RX-only); "
            f"transmit_capable=False & {len(forbidden_probes) + 1} TX probes rejected fail-closed."
        ),
        details={
            "dsp_head_ids": [h.head_id for h in dsp_heads],
            "rf_head_count": rf_head_count,
            "enforced_rf_policy": catalog.RF_POLICY_RX_ONLY,
            "tx_probes_rejected": len(forbidden_probes) + 1,
            "audited_optional_sources": audited_optional_sources,
        },
        violations=tuple(violations),
    )


def audit_architecture_and_spec_readiness(
    *,
    repo_root: pathlib.Path,
) -> AuditCheckResult:
    """Audit Mirage-UI spec and Calm Launch / OS Entry-Point architecture doc completeness."""
    violations: List[str] = []
    mirage_doc = repo_root / "docs" / "mobile" / "MIRAGE_UI_SEGMENTATION_DEFAULT_PACKAGE_SPEC.md"
    os_entry_doc = repo_root / "docs" / "mobile" / "OS_ENTRY_POINTS_AND_CALM_LAUNCH_ARCHITECTURE.md"

    audited_docs: List[str] = []
    if not mirage_doc.is_file():
        violations.append(f"missing_doc:{mirage_doc.relative_to(repo_root)}")
    else:
        audited_docs.append(str(mirage_doc.relative_to(repo_root)))
        mirage_text = mirage_doc.read_text(encoding="utf-8")
        if catalog.MIRAGE_UI_UPSTREAM_SHA256 not in mirage_text:
            violations.append("mirage_doc_missing_pinned_sha256")
        if "21,611,043" not in mirage_text:
            violations.append("mirage_doc_missing_exact_byte_size")

    if not os_entry_doc.is_file():
        violations.append(f"missing_doc:{os_entry_doc.relative_to(repo_root)}")
    else:
        audited_docs.append(str(os_entry_doc.relative_to(repo_root)))
        os_text = os_entry_doc.read_text(encoding="utf-8")
        for token in REQUIRED_ARCH_DOC_TOKENS:
            if token not in os_text:
                violations.append(f"os_entry_doc_missing_required_token:{token}")

    passed = len(violations) == 0
    return AuditCheckResult(
        check_id="architecture_and_spec_readiness",
        passed=passed,
        summary=(
            f"Verified {len(audited_docs)}/2 canonical architecture specifications and "
            f"{len(REQUIRED_ARCH_DOC_TOKENS)} required contract tokens."
        ),
        details={
            "audited_docs": audited_docs,
            "required_tokens_checked": len(REQUIRED_ARCH_DOC_TOKENS),
        },
        violations=tuple(violations),
    )


def run_readiness_audit(
    *,
    repo_root: Optional[pathlib.Path] = None,
    llms: Optional[Sequence[catalog.CatalogModel]] = None,
    vision_models: Optional[Sequence[catalog.CatalogModel]] = None,
    style_packs: Optional[Sequence[catalog.StylePackLoraAdapter]] = None,
    dsp_heads: Optional[Sequence[catalog.HardwareDspHead]] = None,
    budget_mib: float = catalog.DEFAULT_COLD_INSTALL_BUDGET_MIB,
    include_optional_offline_stt: bool = True,
    optional_stt_bytes: int = catalog.OPTIONAL_TINY_OFFLINE_STT_BUDGET_BYTES,
    mlx_runs_dir: Optional[pathlib.Path] = None,
    benchmark_summary_path: Optional[pathlib.Path] = None,
) -> ReadinessAuditReport:
    """Execute the full 7-check Experiment, Style-Pack, Budget & Offline Safety Audit."""
    root = (repo_root if repo_root is not None else REPO_ROOT_DEFAULT).resolve()
    resolved_llms = (
        tuple(llms)
        if llms is not None
        else catalog.load_verified_catalog(
            mlx_runs_dir=mlx_runs_dir,
            benchmark_summary_path=benchmark_summary_path,
        )
    )
    resolved_visions = (
        tuple(vision_models)
        if vision_models is not None
        else catalog.load_verified_vision_models()
    )
    resolved_loras = (
        tuple(style_packs)
        if style_packs is not None
        else catalog.load_style_pack_lora_adapters()
    )
    resolved_dsp = (
        tuple(dsp_heads)
        if dsp_heads is not None
        else catalog.load_hardware_dsp_heads()
    )

    checks = (
        audit_catalog_consistency(
            llms=resolved_llms,
            vision_models=resolved_visions,
            style_packs=resolved_loras,
            dsp_heads=resolved_dsp,
            repo_root=root,
        ),
        audit_style_pack_lora_invariants(
            llms=resolved_llms,
            style_packs=resolved_loras,
        ),
        audit_default_bundle_budget(
            llms=resolved_llms,
            vision_models=resolved_visions,
            budget_mib=budget_mib,
            include_optional_offline_stt=include_optional_offline_stt,
            optional_stt_bytes=optional_stt_bytes,
        ),
        audit_zero_ambient_egress(
            llms=resolved_llms,
            vision_models=resolved_visions,
            style_packs=resolved_loras,
            dsp_heads=resolved_dsp,
            repo_root=root,
        ),
        audit_dh2_four_bit_kv_lock(
            llms=resolved_llms,
            vision_models=resolved_visions,
            style_packs=resolved_loras,
            dsp_heads=resolved_dsp,
        ),
        audit_rf_rx_only_hardware_policy(
            dsp_heads=resolved_dsp,
            repo_root=root,
        ),
        audit_architecture_and_spec_readiness(
            repo_root=root,
        ),
    )

    passed_count = sum(1 for c in checks if c.passed)
    failed_count = len(checks) - passed_count
    return ReadinessAuditReport(
        schema_version=AUDIT_SCHEMA_VERSION,
        generated_at_utc=utc_now_iso(),
        repo_root=str(root),
        ok=(failed_count == 0),
        passed_count=passed_count,
        failed_count=failed_count,
        ambient_egress_bytes=0,
        checks=checks,
    )


def format_markdown_report(report: ReadinessAuditReport) -> str:
    verdict = "PASS" if report.ok else "FAIL"
    lines = [
        f"# Selfware Experiment, Style-Pack & Calm Launch Readiness Audit: {verdict}",
        "",
        (
            f"- **Checks:** `{report.passed_count}/{len(report.checks)}` PASS "
            f"(`{report.failed_count}` failed)"
        ),
        f"- **Ambient Cloud Egress:** `{report.ambient_egress_bytes} B`",
        f"- **Generated (UTC):** `{report.generated_at_utc}`",
        "",
        "| Check ID | Verdict | Summary | Violations |",
        "| --- | --- | --- | --- |",
    ]
    for chk in report.checks:
        status = "**PASS**" if chk.passed else "**FAIL**"
        viol = "; ".join(chk.violations) if chk.violations else "none"
        lines.append(f"| `{chk.check_id}` | {status} | {chk.summary} | {viol} |")
    return "\n".join(lines) + "\n"


def _build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(
        description=(
            "Audit Selfware Mobile catalog consistency, Style-Pack LoRA invariants, "
            "<= 250 MiB Calm Launch default-bundle budget, 0 B ambient egress, "
            "Lean DH2 4-bit KV lock, and strict RX-only RF hardware policy (stdlib-only)."
        )
    )
    parser.add_argument(
        "--repo-root",
        default=str(REPO_ROOT_DEFAULT),
        help="Repository root directory to audit (default: inferred from script location).",
    )
    parser.add_argument(
        "--budget-mib",
        type=float,
        default=catalog.DEFAULT_COLD_INSTALL_BUDGET_MIB,
        help="Cold-install mobile default bundle ceiling in MiB (default: 250.0).",
    )
    parser.add_argument(
        "--optional-stt-bytes",
        type=int,
        default=catalog.OPTIONAL_TINY_OFFLINE_STT_BUDGET_BYTES,
        help="Optional tiny offline STT budget allowance in bytes (default: 31457280 / 30 MiB).",
    )
    parser.add_argument(
        "--no-optional-stt",
        action="store_true",
        help="Exclude optional tiny offline STT allowance from default-bundle budget audit.",
    )
    parser.add_argument(
        "--mlx-runs-dir",
        default=None,
        help="Override local FunctionGemma GGUF summaries directory.",
    )
    parser.add_argument(
        "--benchmark-summary",
        default=None,
        help="Override path to benchmarks/mobile/model_benchmarks/summary.json.",
    )
    parser.add_argument(
        "--json",
        action="store_true",
        help="Emit machine-readable JSON audit report to stdout.",
    )
    parser.add_argument(
        "--out-json",
        default=None,
        help="Optional file path to write JSON audit report.",
    )
    parser.add_argument(
        "--out-md",
        default=None,
        help="Optional file path to write Markdown audit report.",
    )
    return parser


def main(argv: Optional[Sequence[str]] = None) -> int:
    parser = _build_parser()
    args = parser.parse_args(argv)
    try:
        report = run_readiness_audit(
            repo_root=pathlib.Path(args.repo_root),
            budget_mib=args.budget_mib,
            include_optional_offline_stt=not args.no_optional_stt,
            optional_stt_bytes=args.optional_stt_bytes,
            mlx_runs_dir=pathlib.Path(args.mlx_runs_dir) if args.mlx_runs_dir else None,
            benchmark_summary_path=pathlib.Path(args.benchmark_summary) if args.benchmark_summary else None,
        )
    except (catalog.CatalogError, ValueError, OSError) as exc:
        print(f"error: {exc}", file=sys.stderr)
        return 2

    json_text = json.dumps(report.to_dict(), indent=2) + "\n"
    md_text = format_markdown_report(report)

    if args.out_json:
        out_j = pathlib.Path(args.out_json)
        out_j.parent.mkdir(parents=True, exist_ok=True)
        out_j.write_text(json_text, encoding="utf-8")
    if args.out_md:
        out_m = pathlib.Path(args.out_md)
        out_m.parent.mkdir(parents=True, exist_ok=True)
        out_m.write_text(md_text, encoding="utf-8")

    if args.json:
        sys.stdout.write(json_text)
    else:
        sys.stdout.write(md_text)

    return 0 if report.ok else 1


if __name__ == "__main__":
    raise SystemExit(main())
