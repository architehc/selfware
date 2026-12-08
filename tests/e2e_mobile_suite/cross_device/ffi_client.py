"""Phased ctypes C99 ABI client for libselfware_mobile.{dylib,so}.

Enforces strict 3-state probing per milestone group:
- 0/N symbols present -> `state="pending"` (raises `PrereqMissingError` in tests)
- 1..N-1/N symbols present -> immediate `AssertionError` (catches partial/broken FFI builds)
- N/N symbols present -> `state="ready"` and binds live C-ABI functions

Every returned `*mut c_char` is decoded as UTF-8 JSON and freed via `sw_mobile_free_string`.
"""

from __future__ import annotations

import ctypes
import json
from contextlib import contextmanager
from dataclasses import dataclass
from pathlib import Path
from typing import Any, Dict, Iterator, List, Optional, Tuple

from .env import check_dylib_staleness, resolve_dylib_path, resolve_workspace_root

BASELINE_REQUIRED_SYMBOLS: Tuple[str, ...] = (
    "sw_mobile_init",
    "sw_mobile_destroy",
    "sw_mobile_free_string",
    "sw_mobile_probe_device_json",
    "sw_mobile_load_models",
    "sw_mobile_route_voice_intent",
    "sw_mobile_voice_command",
    "sw_mobile_dispatch_action",
    "sw_mobile_build_or_edit_micro_app",
    "sw_mobile_list_micro_apps_json",
    "sw_mobile_get_micro_app_json",
    "sw_mobile_rollback_micro_app",
    "sw_mobile_privacy_ledger_json",
    "sw_mobile_on_lifecycle_event",
    "sw_mobile_jepa_suggest_next_steps",
    "sw_mobile_peripherals_update_inventory",
    "sw_mobile_peripherals_authorize",
    "sw_mobile_peripherals_authorize_command",
    "sw_mobile_peripherals_revoke",
    "sw_mobile_peripherals_audit_json",
    "sw_mobile_peripherals_recommend_json",
    "sw_mobile_peripherals_decode_ble_json",
    "sw_mobile_peripherals_decode_ndef_json",
    "sw_mobile_peripherals_benchmark_json",
    "sw_mobile_list_personas_json",
    "sw_mobile_set_persona",
    "sw_mobile_render_persona_copy_json",
    "sw_mobile_record_energy_snapshot",
    "sw_mobile_benchmark_model_json",
    "sw_mobile_health_capability_json",
    "sw_mobile_health_interact_json",
    "sw_mobile_health_burn_ephemeral_json",
    "sw_mobile_health_list_records_json",
    "sw_mobile_health_delete_record_json",
    "sw_mobile_health_regenerate_overview_json",
    "sw_mobile_health_wipe_all_json",
    "sw_mobile_health_export_snapshot_json",
    "sw_mobile_health_restore_snapshot_json",
)

M1_PERIPHERALS_PROMPT_SYMBOLS: Tuple[str, ...] = (
    "sw_mobile_set_interface_enabled",
    "sw_mobile_get_interface_toggles_json",
    "sw_mobile_build_device_prompt_json",
)

M2_WORKSPACE_SCM_SYMBOLS: Tuple[str, ...] = (
    "sw_mobile_workspace_create",
    "sw_mobile_workspace_list_json",
    "sw_mobile_workspace_switch",
    "sw_mobile_workspace_write_file",
    "sw_mobile_workspace_read_file",
    "sw_mobile_workspace_list_files_json",
    "sw_mobile_workspace_commit",
    "sw_mobile_workspace_branch_create",
    "sw_mobile_workspace_branch_switch",
    "sw_mobile_workspace_rollback",
    "sw_mobile_workspace_log_json",
)

M3_MODEL_COMPATIBILITY_SYMBOLS: Tuple[str, ...] = (
    "sw_mobile_evaluate_model_compatibility_json",
)

M4_MEDICAL_PIPELINE_SYMBOLS: Tuple[str, ...] = (
    "sw_mobile_list_medical_templates_json",
    "sw_mobile_clinical_math_json",
    "sw_mobile_select_clinical_model_tier_json",
)

MILESTONE_SYMBOL_GROUPS: Dict[str, Tuple[str, ...]] = {
    "m1_peripherals_prompt": M1_PERIPHERALS_PROMPT_SYMBOLS,
    "m2_workspace_scm": M2_WORKSPACE_SCM_SYMBOLS,
    "m3_model_compatibility": M3_MODEL_COMPATIBILITY_SYMBOLS,
    "m4_medical_pipeline": M4_MEDICAL_PIPELINE_SYMBOLS,
}

DEFAULT_TEST_KEY: bytes = b"\x42" * 32


@dataclass(frozen=True)
class MilestoneAbiStatus:
    group: str
    state: str  # "pending" | "ready"
    present: List[str]
    missing: List[str]
    dylib_path: str
    stale: bool
    staleness_detail: str


class CrossDeviceFfiClient:
    """Thread-safe phased ctypes wrapper around libselfware_mobile.{dylib,so}."""

    def __init__(self, dylib_path: Optional[Path] = None) -> None:
        resolved = dylib_path or resolve_dylib_path()
        if resolved is None or not resolved.is_file():
            raise FileNotFoundError(
                "libselfware_mobile.{dylib,so} not found under CARGO_TARGET_DIR/{release,debug}"
            )
        self.dylib_path: Path = resolved
        self._lib = ctypes.CDLL(str(resolved))
        self._bind_baseline()
        self.milestone_statuses: Dict[str, MilestoneAbiStatus] = {
            group: self._probe_group(group, syms)
            for group, syms in MILESTONE_SYMBOL_GROUPS.items()
        }

    def _bind_baseline(self) -> None:
        for sym in BASELINE_REQUIRED_SYMBOLS:
            if not hasattr(self._lib, sym):
                raise AssertionError(f"Missing baseline C-ABI symbol {sym!r} in {self.dylib_path}")

        self._lib.sw_mobile_init.argtypes = [ctypes.c_char_p, ctypes.c_void_p, ctypes.c_size_t, ctypes.c_uint8]
        self._lib.sw_mobile_init.restype = ctypes.c_void_p

        self._lib.sw_mobile_destroy.argtypes = [ctypes.c_void_p]
        self._lib.sw_mobile_destroy.restype = None

        self._lib.sw_mobile_free_string.argtypes = [ctypes.c_void_p]
        self._lib.sw_mobile_free_string.restype = None

        for fn_1 in (
            "sw_mobile_probe_device_json",
            "sw_mobile_list_micro_apps_json",
            "sw_mobile_privacy_ledger_json",
            "sw_mobile_peripherals_audit_json",
            "sw_mobile_health_capability_json",
            "sw_mobile_health_burn_ephemeral_json",
            "sw_mobile_health_list_records_json",
            "sw_mobile_health_regenerate_overview_json",
            "sw_mobile_health_wipe_all_json",
        ):
            fn = getattr(self._lib, fn_1)
            fn.argtypes = [ctypes.c_void_p]
            fn.restype = ctypes.c_void_p

        for fn_2 in (
            "sw_mobile_load_models",
            "sw_mobile_route_voice_intent",
            "sw_mobile_get_micro_app_json",
            "sw_mobile_peripherals_update_inventory",
            "sw_mobile_peripherals_authorize",
            "sw_mobile_peripherals_revoke",
            "sw_mobile_set_persona",
            "sw_mobile_render_persona_copy_json",
            "sw_mobile_record_energy_snapshot",
            "sw_mobile_benchmark_model_json",
            "sw_mobile_health_interact_json",
            "sw_mobile_health_delete_record_json",
            "sw_mobile_health_export_snapshot_json",
        ):
            fn = getattr(self._lib, fn_2)
            fn.argtypes = [ctypes.c_void_p, ctypes.c_char_p]
            fn.restype = ctypes.c_void_p

        self._lib.sw_mobile_dispatch_action.argtypes = [ctypes.c_void_p, ctypes.c_char_p, ctypes.c_char_p]
        self._lib.sw_mobile_dispatch_action.restype = ctypes.c_void_p

        self._lib.sw_mobile_health_restore_snapshot_json.argtypes = [ctypes.c_void_p, ctypes.c_char_p, ctypes.c_char_p]
        self._lib.sw_mobile_health_restore_snapshot_json.restype = ctypes.c_void_p

        self._lib.sw_mobile_voice_command.argtypes = [
            ctypes.c_void_p, ctypes.c_char_p, ctypes.c_char_p, ctypes.c_void_p, ctypes.c_void_p
        ]
        self._lib.sw_mobile_voice_command.restype = ctypes.c_void_p

        self._lib.sw_mobile_build_or_edit_micro_app.argtypes = [
            ctypes.c_void_p, ctypes.c_char_p, ctypes.c_char_p, ctypes.c_char_p, ctypes.c_void_p, ctypes.c_void_p
        ]
        self._lib.sw_mobile_build_or_edit_micro_app.restype = ctypes.c_void_p

        self._lib.sw_mobile_rollback_micro_app.argtypes = [ctypes.c_void_p, ctypes.c_char_p, ctypes.c_uint64]
        self._lib.sw_mobile_rollback_micro_app.restype = ctypes.c_void_p

        self._lib.sw_mobile_on_lifecycle_event.argtypes = [ctypes.c_void_p, ctypes.c_uint32]
        self._lib.sw_mobile_on_lifecycle_event.restype = ctypes.c_int32

        self._lib.sw_mobile_jepa_suggest_next_steps.argtypes = [
            ctypes.c_void_p, ctypes.c_char_p, ctypes.c_char_p, ctypes.c_uint32
        ]
        self._lib.sw_mobile_jepa_suggest_next_steps.restype = ctypes.c_void_p

        self._lib.sw_mobile_peripherals_authorize_command.argtypes = [
            ctypes.c_void_p, ctypes.c_char_p, ctypes.c_char_p, ctypes.c_uint64, ctypes.c_uint8, ctypes.c_int32
        ]
        self._lib.sw_mobile_peripherals_authorize_command.restype = ctypes.c_void_p

        self._lib.sw_mobile_peripherals_recommend_json.argtypes = [ctypes.c_char_p]
        self._lib.sw_mobile_peripherals_recommend_json.restype = ctypes.c_void_p

        self._lib.sw_mobile_peripherals_decode_ble_json.argtypes = [ctypes.c_char_p, ctypes.c_char_p]
        self._lib.sw_mobile_peripherals_decode_ble_json.restype = ctypes.c_void_p

        self._lib.sw_mobile_peripherals_decode_ndef_json.argtypes = [ctypes.c_char_p]
        self._lib.sw_mobile_peripherals_decode_ndef_json.restype = ctypes.c_void_p

        self._lib.sw_mobile_peripherals_benchmark_json.argtypes = [ctypes.c_uint32]
        self._lib.sw_mobile_peripherals_benchmark_json.restype = ctypes.c_void_p

        self._lib.sw_mobile_list_personas_json.argtypes = []
        self._lib.sw_mobile_list_personas_json.restype = ctypes.c_void_p

    def _probe_group(self, group: str, syms: Tuple[str, ...]) -> MilestoneAbiStatus:
        present = [s for s in syms if hasattr(self._lib, s)]
        missing = [s for s in syms if s not in present]
        stale, stale_detail = check_dylib_staleness(self.dylib_path, resolve_workspace_root())
        if 0 < len(present) < len(syms):
            raise AssertionError(
                f"PARTIAL_MILESTONE_ABI_EXPORT({group}): {len(present)}/{len(syms)} symbols exported in "
                f"{self.dylib_path}; present={present}, missing={missing}"
            )
        if len(present) == len(syms):
            self._bind_group(group)
            return MilestoneAbiStatus(
                group=group,
                state="ready",
                present=present,
                missing=[],
                dylib_path=str(self.dylib_path),
                stale=stale,
                staleness_detail=stale_detail,
            )
        return MilestoneAbiStatus(
            group=group,
            state="pending",
            present=[],
            missing=missing,
            dylib_path=str(self.dylib_path),
            stale=stale,
            staleness_detail=stale_detail,
        )

    def _bind_group(self, group: str) -> None:
        if group == "m1_peripherals_prompt":
            self._lib.sw_mobile_set_interface_enabled.argtypes = [
                ctypes.c_void_p, ctypes.c_char_p, ctypes.c_char_p, ctypes.c_bool
            ]
            self._lib.sw_mobile_set_interface_enabled.restype = ctypes.c_void_p
            self._lib.sw_mobile_get_interface_toggles_json.argtypes = [ctypes.c_void_p, ctypes.c_char_p]
            self._lib.sw_mobile_get_interface_toggles_json.restype = ctypes.c_void_p
            self._lib.sw_mobile_build_device_prompt_json.argtypes = [
                ctypes.c_void_p, ctypes.c_char_p, ctypes.c_char_p
            ]
            self._lib.sw_mobile_build_device_prompt_json.restype = ctypes.c_void_p
        elif group == "m2_workspace_scm":
            for sym in ("sw_mobile_workspace_list_json",):
                fn = getattr(self._lib, sym)
                fn.argtypes = [ctypes.c_void_p]
                fn.restype = ctypes.c_void_p
            for sym in (
                "sw_mobile_workspace_switch",
                "sw_mobile_workspace_list_files_json",
                "sw_mobile_workspace_log_json",
            ):
                fn = getattr(self._lib, sym)
                fn.argtypes = [ctypes.c_void_p, ctypes.c_char_p]
                fn.restype = ctypes.c_void_p
            for sym in (
                "sw_mobile_workspace_create",
                "sw_mobile_workspace_read_file",
                "sw_mobile_workspace_commit",
                "sw_mobile_workspace_branch_create",
                "sw_mobile_workspace_branch_switch",
                "sw_mobile_workspace_rollback",
            ):
                fn = getattr(self._lib, sym)
                fn.argtypes = [ctypes.c_void_p, ctypes.c_char_p, ctypes.c_char_p]
                fn.restype = ctypes.c_void_p
            self._lib.sw_mobile_workspace_write_file.argtypes = [
                ctypes.c_void_p, ctypes.c_char_p, ctypes.c_char_p, ctypes.c_char_p
            ]
            self._lib.sw_mobile_workspace_write_file.restype = ctypes.c_void_p
        elif group == "m3_model_compatibility":
            self._lib.sw_mobile_evaluate_model_compatibility_json.argtypes = [
                ctypes.c_void_p, ctypes.c_char_p, ctypes.c_char_p, ctypes.c_uint32
            ]
            self._lib.sw_mobile_evaluate_model_compatibility_json.restype = ctypes.c_void_p
        elif group == "m4_medical_pipeline":
            self._lib.sw_mobile_list_medical_templates_json.argtypes = [ctypes.c_void_p]
            self._lib.sw_mobile_list_medical_templates_json.restype = ctypes.c_void_p
            self._lib.sw_mobile_clinical_math_json.argtypes = [ctypes.c_void_p, ctypes.c_char_p]
            self._lib.sw_mobile_clinical_math_json.restype = ctypes.c_void_p
            self._lib.sw_mobile_select_clinical_model_tier_json.argtypes = [ctypes.c_void_p, ctypes.c_char_p]
            self._lib.sw_mobile_select_clinical_model_tier_json.restype = ctypes.c_void_p

    def is_group_ready(self, group: str) -> bool:
        return self.milestone_statuses[group].state == "ready"

    @staticmethod
    def _enc_opt(val: Optional[Any]) -> Optional[bytes]:
        if val is None:
            return None
        if isinstance(val, bytes):
            return val
        if isinstance(val, str):
            return val.encode("utf-8")
        return json.dumps(val).encode("utf-8")

    def _take_json(self, ptr: Optional[int], fn_name: str) -> Dict[str, Any]:
        if not ptr:
            raise AssertionError(f"{fn_name} returned NULL pointer instead of JSON string")
        try:
            raw = ctypes.cast(ptr, ctypes.c_char_p).value
            if raw is None:
                raise AssertionError(f"{fn_name} returned unreadable C string pointer")
            parsed = json.loads(raw.decode("utf-8"))
            if not isinstance(parsed, dict):
                raise AssertionError(f"{fn_name} returned non-object JSON: {parsed!r}")
            return parsed
        finally:
            self._lib.sw_mobile_free_string(ptr)

    def free_string_null_safe(self) -> None:
        self._lib.sw_mobile_free_string(None)

    def destroy_null_safe(self) -> None:
        self._lib.sw_mobile_destroy(None)

    def init_handle(
        self,
        vault_dir: Optional[Path],
        key: Optional[bytes] = DEFAULT_TEST_KEY,
        privacy_mode: int = 0,
        key_len_override: Optional[int] = None,
    ) -> Optional[int]:
        dir_arg = str(vault_dir).encode("utf-8") if vault_dir is not None else None
        if key is not None:
            buf = (ctypes.c_uint8 * len(key))(*key)
            key_ptr = ctypes.cast(buf, ctypes.c_void_p)
            klen = len(key) if key_len_override is None else key_len_override
        else:
            key_ptr = None
            klen = 0 if key_len_override is None else key_len_override
        return self._lib.sw_mobile_init(dir_arg, key_ptr, klen, ctypes.c_uint8(privacy_mode))

    def destroy_handle(self, handle: Optional[int]) -> None:
        self._lib.sw_mobile_destroy(handle)

    @contextmanager
    def open_handle(
        self,
        vault_dir: Path,
        key: bytes = DEFAULT_TEST_KEY,
        privacy_mode: int = 0,
    ) -> Iterator[int]:
        handle = self.init_handle(vault_dir, key=key, privacy_mode=privacy_mode)
        if not handle:
            raise AssertionError(f"sw_mobile_init returned NULL for vault_dir={vault_dir}")
        try:
            yield handle
        finally:
            self.destroy_handle(handle)

    # ---- Baseline C-ABI ----

    def probe_device(self, handle: Optional[int]) -> Dict[str, Any]:
        return self._take_json(self._lib.sw_mobile_probe_device_json(handle), "sw_mobile_probe_device_json")

    def privacy_ledger(self, handle: Optional[int]) -> Dict[str, Any]:
        return self._take_json(self._lib.sw_mobile_privacy_ledger_json(handle), "sw_mobile_privacy_ledger_json")

    def load_models(self, handle: Optional[int], models_dir: Optional[Path]) -> Dict[str, Any]:
        arg = str(models_dir).encode("utf-8") if models_dir is not None else None
        return self._take_json(self._lib.sw_mobile_load_models(handle, arg), "sw_mobile_load_models")

    def voice_command(self, handle: Optional[int], transcript: Optional[str], active_app_id: Optional[str] = None) -> Dict[str, Any]:
        return self._take_json(
            self._lib.sw_mobile_voice_command(handle, self._enc_opt(transcript), self._enc_opt(active_app_id), None, None),
            "sw_mobile_voice_command",
        )

    def dispatch_action(self, handle: Optional[int], app_id: Optional[str], payload: Any) -> Dict[str, Any]:
        return self._take_json(
            self._lib.sw_mobile_dispatch_action(handle, self._enc_opt(app_id), self._enc_opt(payload)),
            "sw_mobile_dispatch_action",
        )

    def build_or_edit_micro_app(
        self,
        handle: Optional[int],
        prompt: Optional[str],
        target_app_id: Optional[str] = None,
        neural_bundle_json: Optional[Any] = None,
    ) -> Dict[str, Any]:
        return self._take_json(
            self._lib.sw_mobile_build_or_edit_micro_app(
                handle, self._enc_opt(prompt), self._enc_opt(target_app_id), self._enc_opt(neural_bundle_json), None, None
            ),
            "sw_mobile_build_or_edit_micro_app",
        )

    def list_micro_apps(self, handle: Optional[int]) -> Dict[str, Any]:
        return self._take_json(self._lib.sw_mobile_list_micro_apps_json(handle), "sw_mobile_list_micro_apps_json")

    def get_micro_app(self, handle: Optional[int], app_id: Optional[str]) -> Dict[str, Any]:
        return self._take_json(
            self._lib.sw_mobile_get_micro_app_json(handle, self._enc_opt(app_id)), "sw_mobile_get_micro_app_json"
        )

    def rollback_micro_app(self, handle: Optional[int], app_id: Optional[str], target_version: int = 0) -> Dict[str, Any]:
        return self._take_json(
            self._lib.sw_mobile_rollback_micro_app(handle, self._enc_opt(app_id), ctypes.c_uint64(target_version)),
            "sw_mobile_rollback_micro_app",
        )

    def on_lifecycle_event(self, handle: Optional[int], event_code: int) -> int:
        return int(self._lib.sw_mobile_on_lifecycle_event(handle, ctypes.c_uint32(event_code)))

    def jepa_suggest_next_steps(
        self, handle: Optional[int], transcript: Optional[str], active_app_id: Optional[str] = None, top_k: int = 4
    ) -> Dict[str, Any]:
        return self._take_json(
            self._lib.sw_mobile_jepa_suggest_next_steps(
                handle, self._enc_opt(transcript), self._enc_opt(active_app_id), ctypes.c_uint32(top_k)
            ),
            "sw_mobile_jepa_suggest_next_steps",
        )

    def peripherals_update_inventory(self, handle: Optional[int], inventory: Any) -> Dict[str, Any]:
        return self._take_json(
            self._lib.sw_mobile_peripherals_update_inventory(handle, self._enc_opt(inventory)),
            "sw_mobile_peripherals_update_inventory",
        )

    def peripherals_authorize(self, handle: Optional[int], grant: Any) -> Dict[str, Any]:
        return self._take_json(
            self._lib.sw_mobile_peripherals_authorize(handle, self._enc_opt(grant)),
            "sw_mobile_peripherals_authorize",
        )

    def peripherals_authorize_command(
        self, handle: Optional[int], app_id: Optional[str], cmd: Any, now_ms: int, is_foreground: bool, usb_vid: int = -1
    ) -> Dict[str, Any]:
        return self._take_json(
            self._lib.sw_mobile_peripherals_authorize_command(
                handle,
                self._enc_opt(app_id),
                self._enc_opt(cmd),
                ctypes.c_uint64(now_ms),
                ctypes.c_uint8(1 if is_foreground else 0),
                ctypes.c_int32(usb_vid),
            ),
            "sw_mobile_peripherals_authorize_command",
        )

    def peripherals_revoke(self, handle: Optional[int], app_id: Optional[str] = None) -> Dict[str, Any]:
        return self._take_json(
            self._lib.sw_mobile_peripherals_revoke(handle, self._enc_opt(app_id)),
            "sw_mobile_peripherals_revoke",
        )

    def peripherals_audit(self, handle: Optional[int]) -> Dict[str, Any]:
        return self._take_json(self._lib.sw_mobile_peripherals_audit_json(handle), "sw_mobile_peripherals_audit_json")

    def peripherals_decode_ble(self, char_uuid: str, payload_hex: str) -> Dict[str, Any]:
        return self._take_json(
            self._lib.sw_mobile_peripherals_decode_ble_json(self._enc_opt(char_uuid), self._enc_opt(payload_hex)),
            "sw_mobile_peripherals_decode_ble_json",
        )

    def peripherals_decode_ndef(self, payload_hex: str) -> Dict[str, Any]:
        return self._take_json(
            self._lib.sw_mobile_peripherals_decode_ndef_json(self._enc_opt(payload_hex)),
            "sw_mobile_peripherals_decode_ndef_json",
        )

    def record_energy_snapshot(self, handle: Optional[int], snapshot: Any) -> Dict[str, Any]:
        return self._take_json(
            self._lib.sw_mobile_record_energy_snapshot(handle, self._enc_opt(snapshot)),
            "sw_mobile_record_energy_snapshot",
        )

    def benchmark_model(self, handle: Optional[int], req: Any) -> Dict[str, Any]:
        return self._take_json(
            self._lib.sw_mobile_benchmark_model_json(handle, self._enc_opt(req)),
            "sw_mobile_benchmark_model_json",
        )

    def health_interact(self, handle: Optional[int], req: Any) -> Dict[str, Any]:
        return self._take_json(
            self._lib.sw_mobile_health_interact_json(handle, self._enc_opt(req)),
            "sw_mobile_health_interact_json",
        )

    def health_burn_ephemeral(self, handle: Optional[int]) -> Dict[str, Any]:
        return self._take_json(
            self._lib.sw_mobile_health_burn_ephemeral_json(handle), "sw_mobile_health_burn_ephemeral_json"
        )

    def health_list_records(self, handle: Optional[int]) -> Dict[str, Any]:
        return self._take_json(
            self._lib.sw_mobile_health_list_records_json(handle), "sw_mobile_health_list_records_json"
        )

    def health_wipe_all(self, handle: Optional[int]) -> Dict[str, Any]:
        return self._take_json(self._lib.sw_mobile_health_wipe_all_json(handle), "sw_mobile_health_wipe_all_json")

    def health_export_snapshot(self, handle: Optional[int], key_hex: str) -> Dict[str, Any]:
        return self._take_json(
            self._lib.sw_mobile_health_export_snapshot_json(handle, self._enc_opt(key_hex)),
            "sw_mobile_health_export_snapshot_json",
        )

    def health_restore_snapshot(self, handle: Optional[int], snapshot: Any, key_hex: str) -> Dict[str, Any]:
        return self._take_json(
            self._lib.sw_mobile_health_restore_snapshot_json(handle, self._enc_opt(snapshot), self._enc_opt(key_hex)),
            "sw_mobile_health_restore_snapshot_json",
        )

    # ---- M1 C-ABI ----

    def set_interface_enabled(self, handle: Optional[int], app_id: Optional[str], iface: Optional[str], enabled: bool) -> Dict[str, Any]:
        return self._take_json(
            self._lib.sw_mobile_set_interface_enabled(handle, self._enc_opt(app_id), self._enc_opt(iface), bool(enabled)),
            "sw_mobile_set_interface_enabled",
        )

    def get_interface_toggles(self, handle: Optional[int], app_id: Optional[str]) -> Dict[str, Any]:
        return self._take_json(
            self._lib.sw_mobile_get_interface_toggles_json(handle, self._enc_opt(app_id)),
            "sw_mobile_get_interface_toggles_json",
        )

    def build_device_prompt(self, handle: Optional[int], cap_map: Optional[Any], app_id: Optional[str] = None) -> Dict[str, Any]:
        return self._take_json(
            self._lib.sw_mobile_build_device_prompt_json(handle, self._enc_opt(cap_map), self._enc_opt(app_id)),
            "sw_mobile_build_device_prompt_json",
        )

    # ---- M2 C-ABI ----

    def workspace_create(self, handle: Optional[int], ws_id: Optional[str], desc: Optional[str] = None) -> Dict[str, Any]:
        return self._take_json(
            self._lib.sw_mobile_workspace_create(handle, self._enc_opt(ws_id), self._enc_opt(desc)),
            "sw_mobile_workspace_create",
        )

    def workspace_list(self, handle: Optional[int]) -> Dict[str, Any]:
        return self._take_json(self._lib.sw_mobile_workspace_list_json(handle), "sw_mobile_workspace_list_json")

    def workspace_switch(self, handle: Optional[int], ws_id: Optional[str]) -> Dict[str, Any]:
        return self._take_json(
            self._lib.sw_mobile_workspace_switch(handle, self._enc_opt(ws_id)), "sw_mobile_workspace_switch"
        )

    def workspace_write_file(self, handle: Optional[int], ws_id: Optional[str], rel_path: Optional[str], content: Optional[str]) -> Dict[str, Any]:
        return self._take_json(
            self._lib.sw_mobile_workspace_write_file(
                handle, self._enc_opt(ws_id), self._enc_opt(rel_path), self._enc_opt(content)
            ),
            "sw_mobile_workspace_write_file",
        )

    def workspace_read_file(self, handle: Optional[int], ws_id: Optional[str], rel_path: Optional[str]) -> Dict[str, Any]:
        return self._take_json(
            self._lib.sw_mobile_workspace_read_file(handle, self._enc_opt(ws_id), self._enc_opt(rel_path)),
            "sw_mobile_workspace_read_file",
        )

    def workspace_list_files(self, handle: Optional[int], ws_id: Optional[str]) -> Dict[str, Any]:
        return self._take_json(
            self._lib.sw_mobile_workspace_list_files_json(handle, self._enc_opt(ws_id)),
            "sw_mobile_workspace_list_files_json",
        )

    def workspace_commit(self, handle: Optional[int], ws_id: Optional[str], message: Optional[str]) -> Dict[str, Any]:
        return self._take_json(
            self._lib.sw_mobile_workspace_commit(handle, self._enc_opt(ws_id), self._enc_opt(message)),
            "sw_mobile_workspace_commit",
        )

    def workspace_branch_create(self, handle: Optional[int], ws_id: Optional[str], branch: Optional[str]) -> Dict[str, Any]:
        return self._take_json(
            self._lib.sw_mobile_workspace_branch_create(handle, self._enc_opt(ws_id), self._enc_opt(branch)),
            "sw_mobile_workspace_branch_create",
        )

    def workspace_branch_switch(self, handle: Optional[int], ws_id: Optional[str], branch: Optional[str]) -> Dict[str, Any]:
        return self._take_json(
            self._lib.sw_mobile_workspace_branch_switch(handle, self._enc_opt(ws_id), self._enc_opt(branch)),
            "sw_mobile_workspace_branch_switch",
        )

    def workspace_rollback(self, handle: Optional[int], ws_id: Optional[str], target: Optional[str]) -> Dict[str, Any]:
        return self._take_json(
            self._lib.sw_mobile_workspace_rollback(handle, self._enc_opt(ws_id), self._enc_opt(target)),
            "sw_mobile_workspace_rollback",
        )

    def workspace_log(self, handle: Optional[int], ws_id: Optional[str]) -> Dict[str, Any]:
        return self._take_json(
            self._lib.sw_mobile_workspace_log_json(handle, self._enc_opt(ws_id)), "sw_mobile_workspace_log_json"
        )

    # ---- M3 C-ABI ----

    def evaluate_model_compatibility(
        self,
        handle: Optional[int],
        probe_override: Optional[Any] = None,
        models_dir: Optional[Path] = None,
        context_len: int = 4096,
    ) -> Dict[str, Any]:
        mdir = str(models_dir) if models_dir is not None else None
        return self._take_json(
            self._lib.sw_mobile_evaluate_model_compatibility_json(
                handle, self._enc_opt(probe_override), self._enc_opt(mdir), ctypes.c_uint32(context_len)
            ),
            "sw_mobile_evaluate_model_compatibility_json",
        )

    # ---- M4 C-ABI ----

    def list_medical_templates(self, handle: Optional[int]) -> Dict[str, Any]:
        return self._take_json(
            self._lib.sw_mobile_list_medical_templates_json(handle), "sw_mobile_list_medical_templates_json"
        )

    def clinical_math(self, handle: Optional[int], request: Any) -> Dict[str, Any]:
        return self._take_json(
            self._lib.sw_mobile_clinical_math_json(handle, self._enc_opt(request)),
            "sw_mobile_clinical_math_json",
        )

    def select_clinical_model_tier(self, handle: Optional[int], probe: Optional[Any] = None) -> Dict[str, Any]:
        return self._take_json(
            self._lib.sw_mobile_select_clinical_model_tier_json(handle, self._enc_opt(probe)),
            "sw_mobile_select_clinical_model_tier_json",
        )
