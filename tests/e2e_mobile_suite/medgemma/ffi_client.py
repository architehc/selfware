"""Dual-phase ctypes C99 ABI client for libselfware_mobile.dylib.

Always binds baseline 27-symbol ABI functions (init/destroy/free_string/
probe_device_json/privacy_ledger_json/on_lifecycle_event) and enforces the
3-state MedGemma Health ABI probe:
- 0/9 sw_mobile_health_* exported -> pending (Pre-M2)
- 1..8/9 exported -> immediate AssertionError (partial ABI build)
- 9/9 exported -> strict live C-ABI binding and JSON verification (Post-M2)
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
    "sw_mobile_privacy_ledger_json",
    "sw_mobile_on_lifecycle_event",
)

HEALTH_ABI_SYMBOLS: Tuple[str, ...] = (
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

DEFAULT_TEST_KEY: bytes = b"\x42" * 32


@dataclass(frozen=True)
class HealthAbiStatus:
    state: str  # "pending" | "ready"
    present: List[str]
    missing: List[str]
    dylib_path: str
    stale: bool
    staleness_detail: str


class MedGemmaFfiClient:
    """Thread-safe wrapper around libselfware_mobile.dylib via ctypes."""

    def __init__(self, dylib_path: Optional[Path] = None) -> None:
        resolved = dylib_path or resolve_dylib_path()
        if resolved is None or not resolved.is_file():
            raise FileNotFoundError(
                "libselfware_mobile.dylib not found under CARGO_TARGET_DIR/{release,debug}"
            )
        self.dylib_path: Path = resolved
        self._lib = ctypes.CDLL(str(resolved))
        self._bind_baseline()
        self.health_abi_status = self.probe_health_abi()

    def _bind_baseline(self) -> None:
        for sym in BASELINE_REQUIRED_SYMBOLS:
            if not hasattr(self._lib, sym):
                raise AssertionError(f"Missing baseline C-ABI symbol {sym!r} in {self.dylib_path}")

        self._lib.sw_mobile_init.argtypes = [
            ctypes.c_char_p,
            ctypes.c_void_p,
            ctypes.c_size_t,
            ctypes.c_uint8,
        ]
        self._lib.sw_mobile_init.restype = ctypes.c_void_p

        self._lib.sw_mobile_destroy.argtypes = [ctypes.c_void_p]
        self._lib.sw_mobile_destroy.restype = None

        self._lib.sw_mobile_free_string.argtypes = [ctypes.c_void_p]
        self._lib.sw_mobile_free_string.restype = None

        self._lib.sw_mobile_probe_device_json.argtypes = [ctypes.c_void_p]
        self._lib.sw_mobile_probe_device_json.restype = ctypes.c_void_p

        self._lib.sw_mobile_privacy_ledger_json.argtypes = [ctypes.c_void_p]
        self._lib.sw_mobile_privacy_ledger_json.restype = ctypes.c_void_p

        self._lib.sw_mobile_on_lifecycle_event.argtypes = [ctypes.c_void_p, ctypes.c_uint32]
        self._lib.sw_mobile_on_lifecycle_event.restype = ctypes.c_int32

    def probe_health_abi(self) -> HealthAbiStatus:
        present = [sym for sym in HEALTH_ABI_SYMBOLS if hasattr(self._lib, sym)]
        missing = [sym for sym in HEALTH_ABI_SYMBOLS if sym not in present]
        stale, stale_detail = check_dylib_staleness(self.dylib_path, resolve_workspace_root())

        if 0 < len(present) < len(HEALTH_ABI_SYMBOLS):
            raise AssertionError(
                f"PARTIAL_HEALTH_ABI_EXPORT: {len(present)}/{len(HEALTH_ABI_SYMBOLS)} symbols exported in "
                f"{self.dylib_path}; present={present}, missing={missing}"
            )

        if len(present) == len(HEALTH_ABI_SYMBOLS):
            self._bind_health_abi()
            return HealthAbiStatus(
                state="ready",
                present=present,
                missing=[],
                dylib_path=str(self.dylib_path),
                stale=stale,
                staleness_detail=stale_detail,
            )

        return HealthAbiStatus(
            state="pending",
            present=[],
            missing=missing,
            dylib_path=str(self.dylib_path),
            stale=stale,
            staleness_detail=stale_detail,
        )

    def _bind_health_abi(self) -> None:
        self._lib.sw_mobile_health_capability_json.argtypes = [ctypes.c_void_p]
        self._lib.sw_mobile_health_capability_json.restype = ctypes.c_void_p

        self._lib.sw_mobile_health_interact_json.argtypes = [ctypes.c_void_p, ctypes.c_char_p]
        self._lib.sw_mobile_health_interact_json.restype = ctypes.c_void_p

        self._lib.sw_mobile_health_burn_ephemeral_json.argtypes = [ctypes.c_void_p]
        self._lib.sw_mobile_health_burn_ephemeral_json.restype = ctypes.c_void_p

        self._lib.sw_mobile_health_list_records_json.argtypes = [ctypes.c_void_p]
        self._lib.sw_mobile_health_list_records_json.restype = ctypes.c_void_p

        self._lib.sw_mobile_health_delete_record_json.argtypes = [ctypes.c_void_p, ctypes.c_char_p]
        self._lib.sw_mobile_health_delete_record_json.restype = ctypes.c_void_p

        self._lib.sw_mobile_health_regenerate_overview_json.argtypes = [ctypes.c_void_p]
        self._lib.sw_mobile_health_regenerate_overview_json.restype = ctypes.c_void_p

        self._lib.sw_mobile_health_wipe_all_json.argtypes = [ctypes.c_void_p]
        self._lib.sw_mobile_health_wipe_all_json.restype = ctypes.c_void_p

        self._lib.sw_mobile_health_export_snapshot_json.argtypes = [ctypes.c_void_p, ctypes.c_char_p]
        self._lib.sw_mobile_health_export_snapshot_json.restype = ctypes.c_void_p

        self._lib.sw_mobile_health_restore_snapshot_json.argtypes = [
            ctypes.c_void_p,
            ctypes.c_char_p,
            ctypes.c_char_p,
        ]
        self._lib.sw_mobile_health_restore_snapshot_json.restype = ctypes.c_void_p

    @property
    def health_ready(self) -> bool:
        return self.health_abi_status.state == "ready"

    def _take_json(self, ptr: Optional[int], fn_name: str) -> Dict[str, Any]:
        if not ptr:
            raise AssertionError(f"{fn_name} returned NULL pointer instead of JSON string")
        try:
            raw = ctypes.cast(ptr, ctypes.c_char_p).value
            if raw is None:
                raise AssertionError(f"{fn_name} returned unreadable C string pointer")
            text = raw.decode("utf-8")
            parsed = json.loads(text)
            if not isinstance(parsed, dict):
                raise AssertionError(f"{fn_name} returned non-object JSON: {parsed!r}")
            return parsed
        finally:
            self._lib.sw_mobile_free_string(ptr)

    # ------------------------------------------------------------------
    # Baseline 27-symbol ABI methods
    # ------------------------------------------------------------------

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

    def probe_device(self, handle: Optional[int]) -> Dict[str, Any]:
        ptr = self._lib.sw_mobile_probe_device_json(handle)
        return self._take_json(ptr, "sw_mobile_probe_device_json")

    def privacy_ledger(self, handle: Optional[int]) -> Dict[str, Any]:
        ptr = self._lib.sw_mobile_privacy_ledger_json(handle)
        return self._take_json(ptr, "sw_mobile_privacy_ledger_json")

    def on_lifecycle_event(self, handle: Optional[int], event_code: int) -> int:
        return int(self._lib.sw_mobile_on_lifecycle_event(handle, ctypes.c_uint32(event_code)))

    # ------------------------------------------------------------------
    # MedGemma Health 9-symbol ABI methods (Post-M2)
    # ------------------------------------------------------------------

    def _ensure_health_ready(self) -> None:
        if not self.health_ready:
            raise RuntimeError("MedGemma sw_mobile_health_* symbols are not exported in dylib")

    def health_capability(self, handle: Optional[int]) -> Dict[str, Any]:
        self._ensure_health_ready()
        ptr = self._lib.sw_mobile_health_capability_json(handle)
        return self._take_json(ptr, "sw_mobile_health_capability_json")

    def health_interact(self, handle: Optional[int], request_payload: Any) -> Dict[str, Any]:
        self._ensure_health_ready()
        if request_payload is None:
            raw_arg = None
        elif isinstance(request_payload, str):
            raw_arg = request_payload.encode("utf-8")
        elif isinstance(request_payload, bytes):
            raw_arg = request_payload
        else:
            raw_arg = json.dumps(request_payload).encode("utf-8")
        ptr = self._lib.sw_mobile_health_interact_json(handle, raw_arg)
        return self._take_json(ptr, "sw_mobile_health_interact_json")

    def health_burn_ephemeral(self, handle: Optional[int]) -> Dict[str, Any]:
        self._ensure_health_ready()
        ptr = self._lib.sw_mobile_health_burn_ephemeral_json(handle)
        return self._take_json(ptr, "sw_mobile_health_burn_ephemeral_json")

    def health_list_records(self, handle: Optional[int]) -> Dict[str, Any]:
        self._ensure_health_ready()
        ptr = self._lib.sw_mobile_health_list_records_json(handle)
        return self._take_json(ptr, "sw_mobile_health_list_records_json")

    def health_delete_record(self, handle: Optional[int], record_id: Optional[str]) -> Dict[str, Any]:
        self._ensure_health_ready()
        arg = record_id.encode("utf-8") if record_id is not None else None
        ptr = self._lib.sw_mobile_health_delete_record_json(handle, arg)
        return self._take_json(ptr, "sw_mobile_health_delete_record_json")

    def health_regenerate_overview(self, handle: Optional[int]) -> Dict[str, Any]:
        self._ensure_health_ready()
        ptr = self._lib.sw_mobile_health_regenerate_overview_json(handle)
        return self._take_json(ptr, "sw_mobile_health_regenerate_overview_json")

    def health_wipe_all(self, handle: Optional[int]) -> Dict[str, Any]:
        self._ensure_health_ready()
        ptr = self._lib.sw_mobile_health_wipe_all_json(handle)
        return self._take_json(ptr, "sw_mobile_health_wipe_all_json")

    def health_export_snapshot(self, handle: Optional[int], recovery_key_hex: Optional[str]) -> Dict[str, Any]:
        self._ensure_health_ready()
        key_arg = recovery_key_hex.encode("utf-8") if recovery_key_hex is not None else None
        ptr = self._lib.sw_mobile_health_export_snapshot_json(handle, key_arg)
        return self._take_json(ptr, "sw_mobile_health_export_snapshot_json")

    def health_restore_snapshot(
        self,
        handle: Optional[int],
        snapshot_payload: Any,
        recovery_key_hex: Optional[str],
    ) -> Dict[str, Any]:
        self._ensure_health_ready()
        if snapshot_payload is None:
            snap_arg = None
        elif isinstance(snapshot_payload, str):
            snap_arg = snapshot_payload.encode("utf-8")
        elif isinstance(snapshot_payload, bytes):
            snap_arg = snapshot_payload
        else:
            snap_arg = json.dumps(snapshot_payload).encode("utf-8")
        key_arg = recovery_key_hex.encode("utf-8") if recovery_key_hex is not None else None
        ptr = self._lib.sw_mobile_health_restore_snapshot_json(handle, snap_arg, key_arg)
        return self._take_json(ptr, "sw_mobile_health_restore_snapshot_json")
