"""Strict JSON schema validators for capability maps, M1-M4 C-ABI payloads, and runner output."""

from __future__ import annotations

import math
import re
from typing import Any, Dict, List, Optional

from .oracles import (
    ALLOWED_COMPUTE_BACKENDS,
    ALLOWED_OS_TYPES,
    CANONICAL_INTERFACES,
    INTERFACE_AVAILABILITIES,
    MEDICAL_TEMPLATE_IDS,
    is_finite_non_negative,
    parse_phone_tooling_prompt,
)

ALLOWED_COMPAT_STATUSES = ("compatible", "tight", "incompatible")
ALLOWED_RUNNER_STATUSES = ("PASS", "FAIL", "PREREQ_MISSING")
ALLOWED_LAYER_SKIP_REASONS = (
    "SKIPPED_LOCKED_SCREEN",
    "SKIPPED_API37_UPSTREAM_ESPRESSO",
    "SKIPPED_NO_BROWSERSTACK_CREDS",
    "SKIPPED_NO_SEEKER_ADB",
    "SKIPPED_NO_EMULATOR",
    "SKIPPED_NO_IOS_SIM",
    "SKIPPED_NO_CACHED_MEDGEMMA_WEIGHTS",
)


def _assert_bool(obj: Dict[str, Any], key: str) -> bool:
    val = obj.get(key)
    if not isinstance(val, bool):
        raise AssertionError(f"Expected bool for {key!r}, got {type(val).__name__}: {val!r}")
    return val


def _assert_int(obj: Dict[str, Any], key: str, *, min_val: int = 0) -> int:
    val = obj.get(key)
    if type(val) is not int or val < min_val:
        raise AssertionError(f"Expected int >= {min_val} for {key!r}, got {val!r}")
    return val


def _assert_str(obj: Dict[str, Any], key: str, *, non_empty: bool = True) -> str:
    val = obj.get(key)
    if not isinstance(val, str):
        raise AssertionError(f"Expected str for {key!r}, got {type(val).__name__}: {val!r}")
    if non_empty and not val.strip():
        raise AssertionError(f"Expected non-empty str for {key!r}")
    return val


def validate_device_service_map(payload: Dict[str, Any], *, require_all_12: bool = True) -> None:
    """Validate a DeviceServiceMap capability map JSON.

    Accepts `seeker_specific`, `saga_specific`, or `solana_mobile_specific` list key
    while strictly rejecting `"Saga"` device model / device_id mislabeling.
    """
    if not isinstance(payload, dict):
        raise AssertionError(f"DeviceServiceMap must be dict, got {type(payload).__name__}")

    device_id = _assert_str(payload, "device_id")
    platform = _assert_str(payload, "platform")
    _assert_str(payload, "os_version")
    _assert_int(payload, "total_ram_mb", min_val=0)

    device_model = payload.get("device_model")
    if device_model is not None and not isinstance(device_model, str):
        raise AssertionError(f"device_model must be string or null, got {device_model!r}")

    for label_name, label_val in (("device_id", device_id), ("device_model", device_model or "")):
        low = label_val.lower()
        if re.search(r"(?:^|[^a-z0-9])saga\d*(?:$|[^a-z0-9])", low):
            raise AssertionError(f"Rejected mislabeled Saga identity in {label_name}: {label_val!r}")

    if "airgap_verified" in payload:
        if payload["airgap_verified"] is not True:
            raise AssertionError(f"Expected airgap_verified=True, got {payload['airgap_verified']!r}")

    if platform == "ios_simulator":
        if payload.get("jetsam_available_ram_mb") is not None:
            raise AssertionError("ios_simulator must never report jetsam_available_ram_mb")
        if payload.get("jetsam_gate_eligible") is True:
            raise AssertionError("ios_simulator must never set jetsam_gate_eligible=True")

    interfaces = payload.get("interfaces")
    if not isinstance(interfaces, list):
        raise AssertionError("DeviceServiceMap.interfaces must be a list")

    seen: List[str] = []
    for entry in interfaces:
        if not isinstance(entry, dict):
            raise AssertionError(f"Interface entry must be dict, got {entry!r}")
        iface = _assert_str(entry, "interface")
        if iface not in CANONICAL_INTERFACES:
            raise AssertionError(f"Unknown peripheral interface {iface!r}")
        status = _assert_str(entry, "status")
        if status not in INTERFACE_AVAILABILITIES:
            raise AssertionError(f"Unknown interface availability status {status!r}")
        tools = entry.get("mapped_tools")
        if not isinstance(tools, list):
            raise AssertionError(f"Interface {iface!r} mapped_tools must be list")
        if status == "hardware_absent" and len(tools) != 0:
            raise AssertionError(f"hardware_absent interface {iface!r} must emit mapped_tools: [], got {tools!r}")
        seen.append(iface)

    if len(seen) != len(set(seen)):
        dups = sorted({i for i in seen if seen.count(i) > 1})
        raise AssertionError(f"DeviceServiceMap contains duplicate interfaces: {dups}")

    if require_all_12:
        missing = [i for i in CANONICAL_INTERFACES if i not in seen]
        if missing:
            raise AssertionError(f"DeviceServiceMap missing canonical interfaces: {missing}")

    seeker_entries = None
    for key in ("seeker_specific", "saga_specific", "solana_mobile_specific"):
        if key in payload:
            seeker_entries = payload[key]
            break
    if seeker_entries is not None and not isinstance(seeker_entries, list):
        raise AssertionError(f"Seeker specific field must be list, got {type(seeker_entries).__name__}")


def validate_probe_device_response(payload: Dict[str, Any]) -> None:
    if payload.get("ok") is not True:
        raise AssertionError(f"probe_device failed: {payload}")
    for key in ("profile", "plan", "neural", "cpu_accel", "vulkan_gpu", "peripherals", "lifecycle"):
        if key not in payload:
            raise AssertionError(f"probe_device missing key {key!r}")
    cloud_egress = payload.get("cloud_egress_bytes")
    if type(cloud_egress) is not int or cloud_egress != 0:
        raise AssertionError(f"Expected cloud_egress_bytes == 0, got {cloud_egress!r}")


def validate_privacy_ledger_response(payload: Dict[str, Any]) -> None:
    if payload.get("ok") is not True:
        raise AssertionError(f"privacy_ledger failed: {payload}")
    _assert_bool(payload, "airgapped")
    ledger = payload.get("ledger")
    if not isinstance(ledger, dict):
        raise AssertionError(f"privacy_ledger missing 'ledger' dict: {payload}")
    cloud_bytes = _assert_int(ledger, "cloud_bytes_sent", min_val=0)
    if cloud_bytes != 0:
        raise AssertionError(f"cloud_bytes_sent must be 0, got {cloud_bytes!r}")
    _assert_int(ledger, "lan_bytes_sent", min_val=0)
    _assert_int(ledger, "egress_blocks", min_val=0)
    _assert_bool(ledger, "on_device_voice_only")
    if not isinstance(ledger.get("verified_models"), list):
        raise AssertionError("ledger.verified_models must be a list")


def validate_set_interface_enabled_response(payload: Dict[str, Any]) -> None:
    if payload.get("ok") is not True:
        raise AssertionError(f"set_interface_enabled failed: {payload}")
    iface = _assert_str(payload, "interface")
    if iface not in CANONICAL_INTERFACES:
        raise AssertionError(f"Unknown interface {iface!r}")
    _assert_bool(payload, "enabled")
    disabled = payload.get("disabled_interfaces")
    if not isinstance(disabled, list):
        raise AssertionError(f"disabled_interfaces must be list, got {disabled!r}")


def validate_interface_toggles_response(payload: Dict[str, Any]) -> None:
    if payload.get("ok") is not True:
        raise AssertionError(f"get_interface_toggles_json failed: {payload}")
    toggles = payload.get("toggles") or payload.get("interfaces")
    if not isinstance(toggles, list) or len(toggles) != 12:
        raise AssertionError(f"Expected 12 interface toggle entries, got {toggles!r}")
    seen: List[str] = []
    for item in toggles:
        if not isinstance(item, dict):
            raise AssertionError(f"Toggle entry must be dict: {item!r}")
        iface = _assert_str(item, "interface")
        if iface not in CANONICAL_INTERFACES:
            raise AssertionError(f"Unknown toggle interface {iface!r}")
        status = _assert_str(item, "status")
        if status not in INTERFACE_AVAILABILITIES:
            raise AssertionError(f"Unknown toggle status {status!r}")
        _assert_bool(item, "user_enabled")
        if not isinstance(item.get("mapped_tools"), list):
            raise AssertionError(f"Toggle {iface!r} missing mapped_tools list")
        seen.append(iface)
    missing = [i for i in CANONICAL_INTERFACES if i not in seen]
    if missing:
        raise AssertionError(f"Interface toggles missing canonical entries: {missing}")


def validate_build_device_prompt_response(payload: Dict[str, Any]) -> None:
    if payload.get("ok") is not True:
        raise AssertionError(f"build_device_prompt_json failed: {payload}")
    prompt = _assert_str(payload, "prompt")
    parsed = parse_phone_tooling_prompt(prompt)
    if not parsed.has_zero_egress_header:
        raise AssertionError("Device prompt missing `0 B post-download cloud egress` header")
    _assert_str(payload, "device_id")
    _assert_str(payload, "platform")
    for k in ("ready_count", "permission_required_count", "unavailable_count", "disabled_by_user_count"):
        _assert_int(payload, k, min_val=0)
    egress = _assert_int(payload, "cloud_egress_bytes", min_val=0)
    if egress != 0:
        raise AssertionError(f"Expected cloud_egress_bytes == 0, got {egress}")


def validate_addendum_device_prompt_response(
    payload: Dict[str, Any],
    *,
    expected_os_type: Optional[str] = None,
    expected_os_version: Optional[str] = None,
    expected_device_model: Optional[str] = None,
    expected_compute_backend: Optional[str] = None,
    expected_api_level: Optional[int] = None,
) -> None:
    """Validate M1+ Addendum fields on `sw_mobile_build_device_prompt_json`."""
    validate_build_device_prompt_response(payload)
    os_type = _assert_str(payload, "os_type")
    if os_type not in ALLOWED_OS_TYPES:
        raise AssertionError(f"Invalid os_type {os_type!r}; expected one of {ALLOWED_OS_TYPES}")
    os_version = _assert_str(payload, "os_version")
    device_model = _assert_str(payload, "device_model")
    if re.search(r"(?:^|[^a-z0-9])saga\d*(?:$|[^a-z0-9])", device_model.lower()):
        raise AssertionError(f"Rejected mislabeled Saga device_model: {device_model!r}")
    compute_backend = _assert_str(payload, "compute_backend")
    if compute_backend not in ALLOWED_COMPUTE_BACKENDS:
        raise AssertionError(
            f"Invalid compute_backend {compute_backend!r}; expected one of {ALLOWED_COMPUTE_BACKENDS}"
        )
    if os_type == "Android":
        api_level = _assert_int(payload, "api_level", min_val=21)
        if expected_api_level is not None and api_level != expected_api_level:
            raise AssertionError(f"Expected api_level={expected_api_level}, got {api_level}")
    if expected_os_type is not None and os_type != expected_os_type:
        raise AssertionError(f"Expected os_type={expected_os_type!r}, got {os_type!r}")
    if expected_os_version is not None and expected_os_version not in os_version:
        raise AssertionError(f"Expected {expected_os_version!r} in os_version={os_version!r}")
    if expected_device_model is not None and expected_device_model.lower() not in device_model.lower():
        raise AssertionError(f"Expected {expected_device_model!r} in device_model={device_model!r}")
    if expected_compute_backend is not None and compute_backend != expected_compute_backend:
        raise AssertionError(
            f"Expected compute_backend={expected_compute_backend!r}, got {compute_backend!r}"
        )


def validate_workspace_ok_response(payload: Dict[str, Any]) -> None:
    if payload.get("ok") is not True:
        raise AssertionError(f"workspace operation failed: {payload}")
    if "cloud_egress_bytes" in payload and payload["cloud_egress_bytes"] != 0:
        raise AssertionError(f"Non-zero egress in workspace op: {payload['cloud_egress_bytes']!r}")


def validate_workspace_list_response(payload: Dict[str, Any]) -> None:
    validate_workspace_ok_response(payload)
    wss = payload.get("workspaces")
    if not isinstance(wss, list):
        raise AssertionError(f"workspaces must be list, got {wss!r}")


def validate_workspace_files_response(payload: Dict[str, Any]) -> None:
    validate_workspace_ok_response(payload)
    files = payload.get("files")
    if not isinstance(files, list):
        raise AssertionError(f"files must be list, got {files!r}")


def validate_workspace_log_response(payload: Dict[str, Any]) -> None:
    validate_workspace_ok_response(payload)
    commits = payload.get("commits")
    if not isinstance(commits, list):
        raise AssertionError(f"commits must be list, got {commits!r}")


def validate_model_compatibility_response(payload: Dict[str, Any]) -> None:
    if payload.get("ok") is not True:
        raise AssertionError(f"evaluate_model_compatibility failed: {payload}")
    dm = payload.get("device_metrics")
    if not isinstance(dm, dict):
        raise AssertionError("Missing device_metrics dict")
    _assert_str(dm, "platform")
    _assert_int(dm, "total_ram_mb", min_val=0)
    _assert_int(dm, "free_storage_mb", min_val=0)
    _assert_str(dm, "thermal_state")
    _assert_str(dm, "medgemma_residency_tier")
    if not isinstance(dm.get("accelerators"), list):
        raise AssertionError("device_metrics.accelerators must be list")

    models = payload.get("models")
    if not isinstance(models, list) or not models:
        raise AssertionError("models must be a non-empty list")
    for m in models:
        if not isinstance(m, dict):
            raise AssertionError(f"model entry must be dict: {m!r}")
        _assert_str(m, "model_id")
        _assert_str(m, "filename")
        _assert_str(m, "tier")
        _assert_int(m, "size_bytes", min_val=1)
        _assert_int(m, "estimated_ram_mb", min_val=1)
        _assert_int(m, "storage_required_mb", min_val=1)
        status = _assert_str(m, "status")
        if status not in ALLOWED_COMPAT_STATUSES:
            raise AssertionError(f"Invalid compatibility status {status!r}")
        reasons = m.get("reasons")
        if not isinstance(reasons, list) or not reasons:
            raise AssertionError(f"Model {m.get('model_id')} must include honest reasons list")
        _assert_bool(m, "cached_on_disk")
        _assert_bool(m, "sha256_verified")


def validate_medical_templates_response(payload: Dict[str, Any]) -> None:
    if payload.get("ok") is not True:
        raise AssertionError(f"list_medical_templates failed: {payload}")
    templates = payload.get("templates")
    if not isinstance(templates, list):
        raise AssertionError("templates must be list")
    ids = {t.get("template_id") for t in templates if isinstance(t, dict)}
    missing = [tid for tid in MEDICAL_TEMPLATE_IDS if tid not in ids]
    if missing:
        raise AssertionError(f"Missing medical templates: {missing}")


def validate_clinical_math_response(payload: Dict[str, Any]) -> None:
    if payload.get("ok") is not True:
        raise AssertionError(f"clinical_math failed: {payload}")
    _assert_bool(payload, "deterministic_compiled_math")
    if payload.get("deterministic_compiled_math") is not True:
        raise AssertionError("clinical_math must set deterministic_compiled_math=True")
    if payload.get("educational_only") is not True:
        raise AssertionError("clinical_math must set educational_only=True")
    if payload.get("op") == "cardiometabolic_unit_normalize" or payload.get("kind") == "cardiometabolic_normalize":
        norm_val = payload.get("normalized_value")
        if isinstance(norm_val, bool) or not isinstance(norm_val, (int, float)) or not math.isfinite(float(norm_val)):
            raise AssertionError(f"cardiometabolic normalized_value must be finite non-null number, got {norm_val!r}")


def validate_select_clinical_tier_response(payload: Dict[str, Any]) -> None:
    if payload.get("ok") is not True:
        raise AssertionError(f"select_clinical_model_tier failed: {payload}")
    _assert_str(payload, "selected_tier")
    _assert_bool(payload, "allow_multimodal_encoders")


def validate_runner_summary_json(summary: Dict[str, Any]) -> None:
    """Validate runner output JSON enforcing honest reporting (AGENTS.md Rule 3)."""
    if not isinstance(summary, dict):
        raise AssertionError("Runner summary must be a dict")
    _assert_int(summary, "schema_version", min_val=1)
    _assert_str(summary, "suite_name")
    total = _assert_int(summary, "total", min_val=0)
    passed = _assert_int(summary, "passed", min_val=0)
    failed = _assert_int(summary, "failed", min_val=0)
    prereq = _assert_int(summary, "prereq_missing", min_val=0)
    if passed + failed + prereq != total:
        raise AssertionError("passed + failed + prereq_missing != total")
    exit_code = _assert_int(summary, "exit_code", min_val=0)
    if exit_code == 0 and (passed == 0 or failed > 0):
        raise AssertionError("exit_code == 0 requires passed > 0 and failed == 0")
    cloud_egress = summary.get("cloud_egress_bytes", 0)
    if type(cloud_egress) is not int or cloud_egress != 0:
        raise AssertionError(f"Non-zero cloud_egress_bytes in runner summary: {cloud_egress!r}")

    for rec in summary.get("results", []):
        st = rec.get("status")
        if st not in ALLOWED_RUNNER_STATUSES:
            raise AssertionError(f"Unknown test result status {st!r}")
        if not is_finite_non_negative(rec.get("duration_ms", 0.0)):
            raise AssertionError(f"Invalid duration_ms in {rec!r}")
