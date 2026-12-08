"""Strict JSON response & schema validators for MedGemma 2 4B (E4B) C-ABI payloads."""

from __future__ import annotations

from typing import Any, Dict, List

from .oracles import (
    PLACEHOLDER_PATTERNS,
    find_placeholder_marker,
    is_finite_non_negative,
    validate_biomedical_evidence_item,
    validate_hai_def_framing,
    validate_pq_snapshot_envelope,
)

ALLOWED_INFERENCE_MODES = ("neural_live", "deterministic_fallback")

_PLACEHOLDER_PATTERNS = PLACEHOLDER_PATTERNS


def assert_no_placeholder_text(text: str, field_name: str = "text") -> None:
    if not isinstance(text, str) or not text.strip():
        raise AssertionError(f"{field_name} must be a non-empty string, got {text!r}")
    marker = find_placeholder_marker(text)
    if marker is not None:
        raise AssertionError(f"{field_name} contains placeholder/stub marker ({marker}): {text!r}")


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


def _assert_egress_zero(obj: Dict[str, Any]) -> None:
    if "egress_cloud_bytes" not in obj:
        raise AssertionError(f"Missing 'egress_cloud_bytes' in payload: {list(obj.keys())}")
    val = obj["egress_cloud_bytes"]
    if type(val) is not int or val != 0:
        raise AssertionError(f"Expected egress_cloud_bytes == 0, got {val!r}")


def _assert_inference_mode(obj: Dict[str, Any]) -> str:
    mode = _assert_str(obj, "inference_mode")
    if mode not in ALLOWED_INFERENCE_MODES:
        raise AssertionError(f"Unexpected inference_mode {mode!r}; expected one of {ALLOWED_INFERENCE_MODES}")
    return mode


def validate_probe_device_response(payload: Dict[str, Any]) -> None:
    if payload.get("ok") is not True:
        raise AssertionError(f"probe_device failed: {payload}")
    for key in ("profile", "plan", "neural", "cpu_accel", "vulkan_gpu", "peripherals", "lifecycle"):
        if key not in payload:
            raise AssertionError(f"probe_device missing key {key!r}")
    prof = payload["profile"]
    for pkey in ("platform", "total_ram_mb", "available_ram_mb", "privacy_mode", "thermal_state"):
        if pkey not in prof:
            raise AssertionError(f"probe_device.profile missing {pkey!r}")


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


def validate_health_capability_response(payload: Dict[str, Any]) -> None:
    if payload.get("ok") is not True:
        raise AssertionError(f"health_capability failed: {payload}")
    _assert_bool(payload, "medgemma_e4b_supported")
    _assert_str(payload, "reason")
    _assert_str(payload, "residency_policy")
    _assert_int(payload, "total_ram_mb", min_val=1)
    _assert_int(payload, "available_ram_mb", min_val=0)
    _assert_inference_mode(payload)
    notice = _assert_str(payload, "hai_def_notice")
    assert_no_placeholder_text(notice, "hai_def_notice")
    ok_hai, msg = validate_hai_def_framing(notice)
    if not ok_hai:
        raise AssertionError(msg)
    _assert_egress_zero(payload)


def validate_health_interact_response(payload: Dict[str, Any]) -> None:
    if payload.get("ok") is not True:
        raise AssertionError(f"health_interact failed: {payload}")
    _assert_str(payload, "interaction_id")
    mode = _assert_str(payload, "persistence_mode")
    if mode not in ("ephemeral_burn", "encrypted_local_timeline"):
        raise AssertionError(f"Invalid persistence_mode: {mode!r}")
    _assert_inference_mode(payload)

    esc = payload.get("urgent_escalation")
    if not isinstance(esc, dict):
        raise AssertionError(f"urgent_escalation must be dict, got {esc!r}")
    triggered = _assert_bool(esc, "triggered")
    if not isinstance(esc.get("guidance"), list):
        raise AssertionError("urgent_escalation.guidance must be a list")
    if triggered:
        banner = _assert_str(esc, "banner")
        assert_no_placeholder_text(banner, "urgent_escalation.banner")
        if not esc["guidance"]:
            raise AssertionError("urgent_escalation.guidance must be non-empty when triggered")
    elif isinstance(esc.get("banner"), str) and esc["banner"].strip():
        assert_no_placeholder_text(esc["banner"], "urgent_escalation.banner")

    hai = _assert_str(payload, "hai_def_disclaimer")
    assert_no_placeholder_text(hai, "hai_def_disclaimer")
    ok_hai, msg = validate_hai_def_framing(hai)
    if not ok_hai:
        raise AssertionError(msg)

    _assert_str(payload, "canonical_header")
    resp_text = _assert_str(payload, "response_text")
    assert_no_placeholder_text(resp_text, "response_text")

    evidence_items = payload.get("evidence_items")
    if not isinstance(evidence_items, list):
        raise AssertionError(f"evidence_items must be a list, got {evidence_items!r}")
    for item in evidence_items:
        ok_ev, ev_msg = validate_biomedical_evidence_item(item)
        if not ok_ev:
            raise AssertionError(f"Invalid BiomedicalEvidenceItem: {ev_msg}")
        assert_no_placeholder_text(item["claim"], "evidence_item.claim")
        assert_no_placeholder_text(item["educational_discussion_note"], "evidence_item.educational_discussion_note")

    _assert_bool(payload, "burned")
    _assert_bool(payload, "kv_zeroized")

    rec_id = payload.get("record_id")
    if mode == "ephemeral_burn" and rec_id is not None:
        raise AssertionError(f"ephemeral_burn must have record_id=None, got {rec_id!r}")
    if mode == "encrypted_local_timeline" and (not isinstance(rec_id, str) or not rec_id.strip()):
        raise AssertionError(f"encrypted_local_timeline must have non-empty record_id, got {rec_id!r}")

    for tkey in ("prefill_tps", "decode_tps"):
        if not is_finite_non_negative(payload.get(tkey)):
            raise AssertionError(f"{tkey} must be finite >= 0, got {payload.get(tkey)!r}")
    _assert_egress_zero(payload)


def validate_health_burn_response(payload: Dict[str, Any]) -> None:
    if payload.get("ok") is not True:
        raise AssertionError(f"health_burn_ephemeral failed: {payload}")
    if payload.get("burned") is not True:
        raise AssertionError(f"Expected burned=True, got {payload.get('burned')!r}")
    if payload.get("kv_zeroized") is not True:
        raise AssertionError(f"Expected kv_zeroized=True, got {payload.get('kv_zeroized')!r}")
    _assert_int(payload, "vault_entries_remaining", min_val=0)
    _assert_egress_zero(payload)


def validate_health_list_records_response(payload: Dict[str, Any]) -> List[Dict[str, Any]]:
    if payload.get("ok") is not True:
        raise AssertionError(f"health_list_records failed: {payload}")
    records = payload.get("records")
    if not isinstance(records, list):
        raise AssertionError(f"Expected list 'records', got {type(records).__name__}")
    _assert_egress_zero(payload)
    return records


def validate_health_delete_response(payload: Dict[str, Any]) -> None:
    if payload.get("ok") is not True:
        raise AssertionError(f"health_delete_record failed: {payload}")
    _assert_bool(payload, "deleted")
    _assert_int(payload, "remaining_count", min_val=0)
    _assert_egress_zero(payload)


def validate_health_overview_response(payload: Dict[str, Any]) -> None:
    if payload.get("ok") is not True:
        raise AssertionError(f"health_regenerate_overview failed: {payload}")
    overview_text = _assert_str(payload, "overview_text")
    assert_no_placeholder_text(overview_text, "overview_text")
    evidence_items = payload.get("evidence_items")
    if not isinstance(evidence_items, list):
        raise AssertionError(f"overview evidence_items must be a list, got {evidence_items!r}")
    for item in evidence_items:
        ok_ev, ev_msg = validate_biomedical_evidence_item(item)
        if not ok_ev:
            raise AssertionError(f"Invalid BiomedicalEvidenceItem in overview: {ev_msg}")
        assert_no_placeholder_text(item["claim"], "evidence_item.claim")
        assert_no_placeholder_text(item["educational_discussion_note"], "evidence_item.educational_discussion_note")
    ids = payload.get("record_ids_included")
    if not isinstance(ids, list):
        raise AssertionError(f"record_ids_included must be list, got {ids!r}")
    sha = _assert_str(payload, "canonical_input_sha256")
    if len(sha) != 64:
        raise AssertionError(f"canonical_input_sha256 must be 64-char hex, got {sha!r}")
    _assert_inference_mode(payload)
    for mkey in ("prefill_tps", "decode_tps", "latency_ms"):
        if not is_finite_non_negative(payload.get(mkey)):
            raise AssertionError(f"{mkey} must be finite >= 0, got {payload.get(mkey)!r}")
    _assert_egress_zero(payload)


def validate_health_wipe_response(payload: Dict[str, Any]) -> None:
    if payload.get("ok") is not True:
        raise AssertionError(f"health_wipe_all failed: {payload}")
    _assert_int(payload, "files_wiped", min_val=0)
    if payload.get("key_zeroized") is not True:
        raise AssertionError(f"Expected key_zeroized=True, got {payload.get('key_zeroized')!r}")
    if payload.get("kv_zeroized") is not True:
        raise AssertionError(f"Expected kv_zeroized=True, got {payload.get('kv_zeroized')!r}")
    _assert_bool(payload, "requires_platform_key_delete")
    pq_notice = _assert_str(payload, "offline_pq_key_notice")
    assert_no_placeholder_text(pq_notice, "offline_pq_key_notice")
    _assert_egress_zero(payload)


def validate_health_export_snapshot_response(payload: Dict[str, Any]) -> None:
    if payload.get("ok") is not True:
        raise AssertionError(f"health_export_snapshot failed: {payload}")
    ok_pq, pq_msg = validate_pq_snapshot_envelope(payload)
    if not ok_pq:
        raise AssertionError(pq_msg)
    if "record_count" in payload:
        _assert_int(payload, "record_count", min_val=0)
    _assert_egress_zero(payload)


def validate_health_restore_snapshot_response(payload: Dict[str, Any]) -> None:
    if payload.get("ok") is not True:
        raise AssertionError(f"health_restore_snapshot failed: {payload}")
    _assert_int(payload, "restored_count", min_val=0)
    if "canonical_input_sha256" in payload and payload["canonical_input_sha256"] is not None:
        sha = _assert_str(payload, "canonical_input_sha256")
        if len(sha) != 64:
            raise AssertionError(f"canonical_input_sha256 must be 64-char hex, got {sha!r}")
    _assert_egress_zero(payload)


def validate_health_error_response(payload: Dict[str, Any]) -> None:
    if payload.get("ok") is not False:
        raise AssertionError(f"Expected ok=False error response, got {payload!r}")
    err = payload.get("error") or payload.get("reason") or payload.get("message")
    if not isinstance(err, str) or not err.strip():
        raise AssertionError(f"Error response missing non-empty error description: {payload!r}")
    _assert_egress_zero(payload)
