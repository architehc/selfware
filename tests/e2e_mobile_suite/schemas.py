"""Opaque-box JSON & schema contract validators for the mobile E2E suite."""

from __future__ import annotations

import math
import re
from typing import Any, Dict, List, Optional, Sequence

CANONICAL_12_INTERFACES: List[str] = [
    "audio_mic",
    "audio_speaker",
    "haptics",
    "camera_optical",
    "imu_motion",
    "environment_sensors",
    "ble_gatt",
    "nfc_ndef",
    "usb_host",
    "biometric_hsm",
    "local_gnss",
    "system_telemetry",
]

VALID_INTERFACE_STATUSES = {
    "available",
    "permission_required",
    "hardware_absent",
    "disabled_by_user",
}

VALID_PLATFORMS = {
    "android",
    "ios",
    "android_emulator",
    "ios_simulator",
    "macos",
}

PLACEHOLDER_TOKENS = ("tbd", "stub", "placeholder", "todo", "fixme")
INT32_MIN = -2147483648
INT64_MIN = -9223372036854775808
INT32_MAX = 2147483647
INT64_MAX = 9223372036854775807

_NEGATED_CHARGING_RX = re.compile(
    r"(?:^|[^a-z0-9])(?:"
    r"(?:not|no|never|isn't|isnt|wasn't|wasnt|non)"
    r"(?:[\s_\-]+(?:currently|actively|presently|actually))?[\s_\-]+charg(?:ing|er)\b"
    r"|discharging\b"
    r"|(?:is_)?charg(?:ing|er)\s*[:=]\s*false\b"
    r")"
)
_POSITIVE_CHARGING_RX = re.compile(r"(?:^|[^a-z0-9])(?:is_)?charg(?:ing|er)\b")


def _is_strict_int(val: Any) -> bool:
    return isinstance(val, int) and not isinstance(val, bool)


def _is_finite_number(val: Any) -> bool:
    if not isinstance(val, (int, float)) or isinstance(val, bool):
        return False
    return math.isfinite(float(val))


def _normalize_iface_name(name: str) -> str:
    # Accept snake_case directly or convert PascalCase (e.g., AudioMic -> audio_mic).
    if name in CANONICAL_12_INTERFACES:
        return name
    snake = re.sub(r"(?<!^)(?=[A-Z])", "_", name).lower()
    return snake


def contains_placeholder(value: Any) -> bool:
    if not isinstance(value, str):
        return False
    low = value.strip().lower()
    if not low:
        return False
    if low in PLACEHOLDER_TOKENS:
        return True
    # Split on non-alphanumerics (including '_') so stub_audio_mic / placeholder value match.
    tokens = [t for t in re.split(r"[^a-z0-9]+", low) if t]
    return any(tok in PLACEHOLDER_TOKENS for tok in tokens)


def validate_device_service_map(
    data: Dict[str, Any],
    *,
    require_seeker_identity: bool = False,
) -> List[str]:
    errors: List[str] = []
    if not isinstance(data, dict):
        return ["DeviceServiceMap root must be a JSON object"]

    for req_str in ("device_id", "platform", "os_version"):
        val = data.get(req_str)
        if not isinstance(val, str) or not val.strip():
            errors.append(f"missing or empty required string '{req_str}'")
        elif contains_placeholder(val):
            errors.append(f"placeholder value in '{req_str}': {val!r}")

    plat = str(data.get("platform", "")).lower()
    if plat and plat not in VALID_PLATFORMS:
        errors.append(f"invalid platform {plat!r}; expected one of {sorted(VALID_PLATFORMS)}")

    for pos_int in ("total_ram_mb", "screen_width_px", "screen_height_px", "density_dpi"):
        val = data.get(pos_int)
        if not _is_strict_int(val) or val <= 0:
            errors.append(f"'{pos_int}' must be a positive integer, got {val!r}")

    if data.get("airgap_verified") is not True:
        errors.append("airgap_verified must be true")

    # Enforce Solana Seeker accuracy unconditionally: never mislabel any map as Solana Saga.
    adb_det = data.get("adb_details") if isinstance(data.get("adb_details"), dict) else {}
    model_fields = " ".join(
        str(src.get(k, "") or "")
        for src in (data, adb_det)
        for k in (
            "device_id",
            "device_model",
            "ro_product_model",
            "model",
            "marketing_name",
            "manufacturer",
        )
    ).lower()
    if re.search(r"\bsaga\b", model_fields):
        errors.append(
            "Solana Seeker identity violation: map contains 'Saga' instead of 'Solana Seeker'"
        )

    if require_seeker_identity:
        ro_model = (
            data.get("ro_product_model")
            or adb_det.get("ro_product_model")
            or data.get("model")
            or data.get("device_model")
        )
        if not isinstance(ro_model, str) or not ro_model.strip():
            errors.append("live ro_product_model/model missing on Seeker map")
        elif "sdk_gphone" in ro_model.lower():
            errors.append("Seeker map mislabeled with emulator ro_product_model sdk_gphone")
        if (
            not data.get("ro_board_platform")
            and not adb_det.get("ro_board_platform")
            and not data.get("board_platform")
            and not data.get("soc_or_platform")
        ):
            errors.append("live ro_board_platform/soc_or_platform missing on Seeker map")
        sdk_ver = data.get("android_sdk") or adb_det.get("android_sdk") or data.get("sdk_int")
        if sdk_ver is None:
            os_ver = str(data.get("os_version") or "")
            m_api = re.search(r"\bAPI\s*(\d+)\b", os_ver, re.I)
            if m_api:
                sdk_ver = int(m_api.group(1))
        if isinstance(sdk_ver, str) and sdk_ver.strip().isdigit():
            sdk_ver = int(sdk_ver.strip())
        if sdk_ver is None:
            errors.append("live android_sdk/sdk_int missing on Seeker map")
        elif not _is_strict_int(sdk_ver) or sdk_ver < 34:
            errors.append(f"unexpected Android SDK version on Solana Seeker: {sdk_ver!r}")

    raw_ifaces = data.get("interfaces")
    if not isinstance(raw_ifaces, list):
        errors.append("'interfaces' must be a list")
        return errors

    seen_ifaces: Dict[str, Dict[str, Any]] = {}
    for entry in raw_ifaces:
        if not isinstance(entry, dict):
            errors.append("each interface entry must be an object")
            continue
        raw_name = str(entry.get("interface", ""))
        norm_name = _normalize_iface_name(raw_name)
        seen_ifaces[norm_name] = entry

        status = str(entry.get("status", "")).lower()
        if status not in VALID_INTERFACE_STATUSES:
            errors.append(f"interface {norm_name}: invalid status {status!r}")
        obs_src = entry.get("observed_source")
        if not isinstance(obs_src, str) or not obs_src.strip() or contains_placeholder(obs_src):
            errors.append(f"interface {norm_name}: invalid or placeholder observed_source {obs_src!r}")

        mapped_tools = entry.get("mapped_tools", [])
        if not isinstance(mapped_tools, list):
            errors.append(f"interface {norm_name}: mapped_tools must be a list")
            continue

        if status == "hardware_absent" and len(mapped_tools) > 0:
            errors.append(
                f"interface {norm_name} has status=hardware_absent but still emits {len(mapped_tools)} active mapped_tools"
            )
        for tool in mapped_tools:
            if not isinstance(tool, dict):
                errors.append(f"interface {norm_name}: mapped_tool must be an object")
                continue
            for tf in ("tool_name", "category", "permission_key", "app_builder_hint"):
                tv = tool.get(tf)
                if not isinstance(tv, str) or not tv.strip() or contains_placeholder(tv):
                    errors.append(f"interface {norm_name}: invalid tool field {tf}={tv!r}")
            if not isinstance(tool.get("requires_foreground"), bool):
                errors.append(f"interface {norm_name}: tool requires_foreground must be bool")

    missing = [name for name in CANONICAL_12_INTERFACES if name not in seen_ifaces]
    if missing:
        errors.append(f"missing canonical interfaces ({len(missing)}): {missing}")

    if plat in ("ios", "ios_simulator"):
        for req_iface, keyword in (
            ("usb_host", ("mfi", "driverkit", "externalaccessory", "cdc", "hid", "restricted")),
            ("nfc_ndef", ("modal", "60", "sheet", "corenfc")),
            ("environment_sensors", ("barometer", "cmaltimeter", "ambient", "humidity")),
        ):
            entry = seen_ifaces.get(req_iface)
            if entry is not None:
                restr = str(entry.get("platform_restriction") or "").lower()
                if not restr or not any(kw in restr for kw in keyword):
                    errors.append(
                        f"iOS map interface '{req_iface}' missing expected platform_restriction mentioning one of {keyword}"
                    )

    return errors


def validate_energy_thermal_snapshot(
    data: Dict[str, Any],
    *,
    require_charging_caveat_when_charging: bool = True,
) -> List[str]:
    errors: List[str] = []
    if not isinstance(data, dict):
        return ["EnergyThermalSnapshot must be a JSON object"]

    # Aligned with Rust EnergyThermalSnapshot (Option<...> fields use skip_serializing_if = "Option::is_none").
    ts = data.get("thermal_status")
    if not isinstance(ts, str) or not ts.strip():
        errors.append(f"EnergyThermalSnapshot missing or invalid 'thermal_status': {ts!r}")

    ceb = data.get("cloud_egress_bytes")
    if not _is_strict_int(ceb) or ceb != 0:
        errors.append(f"cloud_egress_bytes must be int 0, got {ceb!r}")

    if "battery_percent" in data and data["battery_percent"] is not None:
        bp = data["battery_percent"]
        if not _is_strict_int(bp) or bp < 0 or bp > 100:
            errors.append(f"battery_percent out of 0..=100 range: {bp!r}")

    for bool_k in ("is_charging", "is_simulator"):
        if bool_k in data and data[bool_k] is not None and not isinstance(data[bool_k], bool):
            errors.append(f"EnergyThermalSnapshot '{bool_k}' must be bool, got {data[bool_k]!r}")

    if "battery_temp_c" in data and data["battery_temp_c"] is not None:
        if not _is_finite_number(data["battery_temp_c"]):
            errors.append(f"EnergyThermalSnapshot 'battery_temp_c' must be finite number, got {data['battery_temp_c']!r}")

    int_keys = (
        "current_now_ua",
        "current_avg_ua",
        "charge_counter_uah",
        "energy_counter_nwh",
        "voltage_mv",
        "available_ram_mb",
        "jetsam_available_ram_mb",
    )
    non_negative_keys = {"voltage_mv", "available_ram_mb", "jetsam_available_ram_mb"}
    for num_k in int_keys:
        if num_k not in data or data[num_k] is None:
            continue
        val = data[num_k]
        if not _is_strict_int(val):
            errors.append(f"EnergyThermalSnapshot '{num_k}' must be strict int, got {val!r}")
        elif val in (INT32_MIN, INT64_MIN, INT32_MAX, INT64_MAX):
            errors.append(f"sentinel integer {val} leaked into '{num_k}' instead of null/None")
        elif num_k in non_negative_keys and val < 0:
            errors.append(f"EnergyThermalSnapshot '{num_k}' must be non-negative, got {val!r}")

    if require_charging_caveat_when_charging and data.get("is_charging") is True:
        caveat = str(
            data.get("energy_measurement_note")
            or data.get("charging_caveat")
            or data.get("energy_caveat")
            or data.get("note")
            or ""
        ).strip().lower()
        if _NEGATED_CHARGING_RX.search(caveat):
            errors.append(
                f"is_charging=true snapshot has negated charging caveat: {caveat!r}"
            )
        elif not _POSITIVE_CHARGING_RX.search(caveat):
            errors.append("is_charging=true snapshot missing honest charging caveat")

    return errors


def validate_model_benchmark_record(data: Dict[str, Any]) -> List[str]:
    errors: List[str] = []
    if not isinstance(data, dict):
        return ["ModelBenchmarkRecord must be a JSON object"]

    for req_s in ("model_id", "device_model", "status"):
        val = data.get(req_s)
        if not isinstance(val, str) or not val.strip():
            errors.append(f"missing or empty '{req_s}'")

    sz = data.get("size_bytes")
    if not _is_strict_int(sz) or sz <= 0:
        errors.append(f"size_bytes must be positive int, got {sz!r}")

    ceb = data.get("cloud_egress_bytes")
    if not _is_strict_int(ceb) or ceb != 0:
        errors.append(f"cloud_egress_bytes must be int 0, got {ceb!r}")

    status = data.get("status")
    if status not in ("measured", "oom_preflight_refused", "unsupported"):
        errors.append(f"invalid status {status!r}")
    elif status == "measured":
        for metric in ("prefill_tps", "decode_tps", "peak_rss_mb"):
            mv = data.get(metric)
            if not _is_finite_number(mv) or float(mv) <= 0.0:
                errors.append(f"measured record requires positive finite '{metric}', got {mv!r}")
    elif status in ("oom_preflight_refused", "unsupported"):
        if data.get("prefill_tps") is not None or data.get("decode_tps") is not None:
            errors.append(
                f"{status} record must not emit tok/s values (got prefill_tps={data.get('prefill_tps')!r}, decode_tps={data.get('decode_tps')!r})"
            )
        reason = data.get("refusal_reason") or data.get("reason")
        if not isinstance(reason, str) or not reason.strip():
            errors.append(f"{status} requires non-empty refusal_reason/reason")

    for snap_key in ("pre_energy", "post_energy"):
        if snap_key in data and data[snap_key] is not None:
            sub_errs = validate_energy_thermal_snapshot(
                data[snap_key], require_charging_caveat_when_charging=False
            )
            errors.extend(f"{snap_key}.{e}" for e in sub_errs)

    return errors


def validate_layered_suite_report(
    data: Dict[str, Any],
    expected_layers: Optional[Sequence[str]] = None,
) -> List[str]:
    errors: List[str] = []
    if not isinstance(data, dict):
        return ["LayeredSuiteReport must be a JSON object"]

    default_layers = ("unit", "visual", "text", "audio", "performance", "integration", "e2e")
    required_layers = {
        str(layer).strip().lower()
        for layer in (expected_layers if expected_layers is not None else default_layers)
    }
    layers = data.get("layers")
    layer_entries: List[tuple[str, Any]] = []
    if isinstance(layers, dict):
        seen = {str(k).lower() for k in layers.keys()}
        layer_entries = [(str(k).lower(), v) for k, v in layers.items()]
    elif isinstance(layers, list):
        seen = {str(item.get("layer", "")).lower() for item in layers if isinstance(item, dict)}
        layer_entries = [
            (str(item.get("layer", "<unknown>")).lower(), item)
            for item in layers
            if isinstance(item, dict)
        ]
    else:
        return ["LayeredSuiteReport missing 'layers' dict or list"]

    missing = sorted(required_layers - seen)
    if missing:
        errors.append(f"LayeredSuiteReport missing layers: {missing}")

    for layer_name, entry in layer_entries:
        if not isinstance(entry, dict):
            errors.append(f"LayeredSuiteReport layer '{layer_name}' must be an object, got {entry!r}")
            continue
        st = str(entry.get("status", "")).strip().upper()
        if layer_name in required_layers:
            if st != "PASS":
                errors.append(
                    f"LayeredSuiteReport layer '{layer_name}' status must be 'PASS', got {entry.get('status')!r}"
                )
        elif expected_layers is not None:
            if st not in ("PASS", "NOT_RUN", "SKIPPED"):
                errors.append(
                    f"LayeredSuiteReport unselected layer '{layer_name}' has invalid status {entry.get('status')!r}"
                )
        elif st != "PASS":
            errors.append(
                f"LayeredSuiteReport layer '{layer_name}' status must be 'PASS', got {entry.get('status')!r}"
            )
        if "failed" in entry:
            failed_val = entry["failed"]
            if not _is_strict_int(failed_val) or failed_val != 0:
                errors.append(f"LayeredSuiteReport layer '{layer_name}' failed count must be 0, got {failed_val!r}")
        if "passed" in entry and st == "PASS":
            passed_val = entry["passed"]
            if not _is_strict_int(passed_val) or passed_val <= 0:
                errors.append(
                    f"LayeredSuiteReport layer '{layer_name}' has status 'PASS' with non-positive passed={passed_val!r}"
                )

    ceb = data.get("cloud_egress_bytes")
    if not _is_strict_int(ceb) or ceb != 0:
        errors.append(f"LayeredSuiteReport cloud_egress_bytes must be int 0, got {ceb!r}")

    return errors


def validate_voice_context_benchmark(data: Dict[str, Any]) -> List[str]:
    errors: List[str] = []
    if not isinstance(data, dict):
        return ["VoiceContextBenchmark output must be a JSON object"]
    for key in ("audio_jepa_prosody", "context_scaling", "e2e_voice_visual_materialization"):
        if key not in data:
            errors.append(f"missing top-level key '{key}'")
    ajp = data.get("audio_jepa_prosody")
    if not isinstance(ajp, dict):
        errors.append("'audio_jepa_prosody' must be an object")
    else:
        spec = ajp.get("pcm_16khz_512_spectrum")
        if not isinstance(spec, dict):
            errors.append("missing 'audio_jepa_prosody.pcm_16khz_512_spectrum'")
        else:
            for field in ("p50_us", "p95_us", "measured_rms", "frame_window_ms"):
                val = spec.get(field)
                if not _is_finite_number(val) or float(val) < 0.0:
                    errors.append(f"pcm_16khz_512_spectrum.{field} invalid: {val!r}")
            if spec.get("frame_window_ms") != 32.0:
                errors.append(f"expected frame_window_ms=32.0, got {spec.get('frame_window_ms')!r}")
        jepa = ajp.get("jepa_encoder_only", {})
        if not isinstance(jepa, dict) or not _is_strict_int(jepa.get("generated_tokens")) or jepa.get("generated_tokens") != 0:
            errors.append(f"jepa_encoder_only.generated_tokens must be int 0, got {jepa.get('generated_tokens') if isinstance(jepa, dict) else jepa!r}")
        pros = ajp.get("natural_voice_prosody", {})
        if not isinstance(pros, dict) or not _is_strict_int(pros.get("clauses")) or pros.get("clauses", 0) <= 0:
            errors.append("natural_voice_prosody.clauses must be > 0")
    return errors


def extract_model_benchmark_records(payload: Any) -> List[Dict[str, Any]]:
    """Extract all ModelBenchmarkRecord objects from top-level, benchmark.records, runs, or device_reports."""
    out: List[Dict[str, Any]] = []

    def _walk(node: Any) -> None:
        if isinstance(node, dict):
            if "model_id" in node and "status" in node:
                out.append(node)
                return
            for val in node.values():
                _walk(val)
        elif isinstance(node, list):
            for item in node:
                _walk(item)

    _walk(payload)
    return out
