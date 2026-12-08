"""Test registry, PrereqMissingError, and unittest/CLI bridge for Cross-Device E2E."""

from __future__ import annotations

import os
import tempfile
import unittest
from dataclasses import dataclass
from pathlib import Path
from typing import Any, Callable, Dict, List, Optional

from .env import EnvironmentSnapshot, cached_cargo_test_lib, get_env_snapshot, has_browserstack_creds
from .ffi_client import CrossDeviceFfiClient


class PrereqMissingError(RuntimeError):
    """Raised when a test cannot run due to missing external hardware/env or pending milestone."""

    VALID_CATEGORIES = ("external_hardware_or_env", "impl_milestone_pending")

    def __init__(self, code: str, category: str, detail: str) -> None:
        if category not in self.VALID_CATEGORIES:
            raise ValueError(f"Invalid prereq category {category!r}")
        self.code = code
        self.category = category
        self.detail = detail
        super().__init__(f"[PREREQ_MISSING:{category}:{code}] {detail}")


@dataclass
class CrossDeviceTestSpec:
    test_id: str
    tier: int
    feature: str
    milestone: str
    target: str
    oracle_summary: str
    func: Callable[..., Any]
    cls_name: str = ""
    method_name: str = ""


CROSS_DEVICE_REGISTRY: List[CrossDeviceTestSpec] = []
ADDENDUM_REGISTRY: List[CrossDeviceTestSpec] = []
_RUNNER_MODE: str = "unittest"


def set_runner_mode(mode: str) -> None:
    global _RUNNER_MODE
    if mode not in ("cli", "unittest"):
        raise ValueError(f"Invalid runner mode {mode!r}")
    _RUNNER_MODE = mode


def get_runner_mode() -> str:
    return _RUNNER_MODE


def is_strict_impl() -> bool:
    return os.environ.get("SW_CD_STRICT_IMPL", "0") == "1"


def is_live_sim_enabled() -> bool:
    return os.environ.get("SW_CD_LIVE_SIM", "0") == "1"


def is_live_seeker_enabled() -> bool:
    return os.environ.get("SW_CD_LIVE_SEEKER", "0") == "1"


def is_live_browserstack_enabled() -> bool:
    return os.environ.get("SW_CD_LIVE_BROWSERSTACK", "0") == "1"


def cross_device_test(
    *,
    test_id: str,
    tier: int,
    feature: str,
    milestone: str,
    target: str,
    oracle_summary: str,
) -> Callable[[Callable[..., Any]], Callable[..., Any]]:
    def decorator(fn: Callable[..., Any]) -> Callable[..., Any]:
        spec = CrossDeviceTestSpec(
            test_id=test_id,
            tier=tier,
            feature=feature,
            milestone=milestone,
            target=target,
            oracle_summary=oracle_summary,
            func=fn,
            method_name=fn.__name__,
        )
        setattr(fn, "_cross_device_spec", spec)
        if not any(existing.test_id == test_id for existing in CROSS_DEVICE_REGISTRY):
            CROSS_DEVICE_REGISTRY.append(spec)
        return fn

    return decorator


def addendum_test(
    *,
    test_id: str,
    feature: str,
    milestone: str,
    target: str,
    oracle_summary: str,
) -> Callable[[Callable[..., Any]], Callable[..., Any]]:
    def decorator(fn: Callable[..., Any]) -> Callable[..., Any]:
        spec = CrossDeviceTestSpec(
            test_id=test_id,
            tier=5,
            feature=feature,
            milestone=milestone,
            target=target,
            oracle_summary=oracle_summary,
            func=fn,
            method_name=fn.__name__,
        )
        setattr(fn, "_cross_device_spec", spec)
        if not any(existing.test_id == test_id for existing in ADDENDUM_REGISTRY):
            ADDENDUM_REGISTRY.append(spec)
        return fn

    return decorator


class CrossDeviceTestCase(unittest.TestCase):
    """Base TestCase bridging PrereqMissingError between unittest discovery and CLI runner."""

    _ffi_client_cache: Optional[CrossDeviceFfiClient] = None

    def setUp(self) -> None:
        super().setUp()
        self._temp_dirs: List[tempfile.TemporaryDirectory[str]] = []

    def tearDown(self) -> None:
        for td in reversed(self._temp_dirs):
            td.cleanup()
        super().tearDown()

    def make_vault_dir(self, prefix: str = "cd_vault_") -> Path:
        td = tempfile.TemporaryDirectory(prefix=prefix)
        self._temp_dirs.append(td)
        return Path(td.name)

    def _handle_prereq(self, exc: PrereqMissingError) -> None:
        if get_runner_mode() == "cli":
            raise exc
        if is_strict_impl() and exc.category == "impl_milestone_pending":
            self.fail(f"{exc.code}: {exc.detail}")
        self.skipTest(str(exc))

    def get_env(self, refresh: bool = False) -> EnvironmentSnapshot:
        return get_env_snapshot(refresh=refresh)

    def require_ffi_client(self) -> CrossDeviceFfiClient:
        if CrossDeviceTestCase._ffi_client_cache is not None:
            return CrossDeviceTestCase._ffi_client_cache
        try:
            client = CrossDeviceFfiClient()
        except FileNotFoundError as exc:
            self._handle_prereq(
                PrereqMissingError("DYLIB_MISSING", "external_hardware_or_env", str(exc))
            )
            raise
        CrossDeviceTestCase._ffi_client_cache = client
        return client

    def require_milestone_abi(self, group: str, code: str) -> CrossDeviceFfiClient:
        client = self.require_ffi_client()
        status = client.milestone_statuses[group]
        if status.state != "ready":
            stale_note = f" ({status.staleness_detail})" if status.stale else ""
            self._handle_prereq(
                PrereqMissingError(
                    code,
                    "impl_milestone_pending",
                    f"0/{len(status.missing)} {group} C-ABI symbols exported in {status.dylib_path}{stale_note}",
                )
            )
        return client

    def require_m1_abi(self) -> CrossDeviceFfiClient:
        return self.require_milestone_abi("m1_peripherals_prompt", "M1_ABI_PENDING")

    def require_m2_abi(self) -> CrossDeviceFfiClient:
        return self.require_milestone_abi("m2_workspace_scm", "M2_ABI_PENDING")

    def require_m3_abi(self) -> CrossDeviceFfiClient:
        return self.require_milestone_abi("m3_model_compatibility", "M3_ABI_PENDING")

    def require_m4_abi(self) -> CrossDeviceFfiClient:
        return self.require_milestone_abi("m4_medical_pipeline", "M4_ABI_PENDING")

    def require_workspace_file(self, rel_path: str, code: str = "NATIVE_FILE_PENDING") -> Path:
        ws = Path(self.get_env().workspace_root)
        target = ws / rel_path
        if not target.is_file():
            self._handle_prereq(
                PrereqMissingError(
                    code,
                    "impl_milestone_pending",
                    f"Expected deliverable {rel_path} not yet created",
                )
            )
        return target

    def require_rust_unit_test(
        self,
        exact_test_name: str,
        *,
        package: Optional[str] = "selfware-mobile",
        test_filter: Optional[str] = None,
        milestone_label: str = "M1-M4",
        exact_filter: bool = False,
        exact_match: bool = True,
    ) -> str:
        if os.environ.get("SW_CD_RUN_CARGO", "0") != "1":
            self._handle_prereq(
                PrereqMissingError(
                    "CARGO_EXECUTION_DISABLED",
                    "external_hardware_or_env",
                    "Pass --run-cargo (or SW_CD_RUN_CARGO=1) to execute Rust unit tests",
                )
            )
        snap = self.get_env()
        if not snap.cargo_bin:
            self._handle_prereq(
                PrereqMissingError("CARGO_MISSING", "external_hardware_or_env", "cargo binary not found")
            )
        res, outcomes = cached_cargo_test_lib(package=package, test_filter=test_filter, exact=exact_filter)
        if res.returncode != 0:
            self.fail(f"cargo test failed (rc={res.returncode}):\n{(res.stderr or res.stdout)[-1200:]}")
        if exact_match:
            matched = {
                name: st
                for name, st in outcomes.items()
                if name == exact_test_name or name.rsplit("::", 1)[-1] == exact_test_name
            }
        else:
            matched = {
                name: st
                for name, st in outcomes.items()
                if not exact_test_name or exact_test_name in name
            }
        if not matched:
            self._handle_prereq(
                PrereqMissingError(
                    "RUST_UNIT_TEST_MISSING",
                    "impl_milestone_pending",
                    f"Rust unit test {exact_test_name!r} not found in cargo test output ({milestone_label})",
                )
            )
        failed = {k: v for k, v in matched.items() if v != "ok"}
        if failed:
            self.fail(f"Rust unit test(s) failed: {failed}")
        return next(iter(matched.keys()))

    def require_live_sim(self, platform_name: str) -> EnvironmentSnapshot:
        snap = self.get_env(refresh=True)
        if not is_live_sim_enabled():
            self._handle_prereq(
                PrereqMissingError(
                    "LIVE_SIM_DISABLED",
                    "external_hardware_or_env",
                    f"Pass --live-sim to execute live {platform_name} simulator checks",
                )
            )
        if platform_name == "ios" and not snap.get_booted_iphone_sim():
            self._handle_prereq(
                PrereqMissingError("SKIPPED_NO_IOS_SIM", "external_hardware_or_env", "No booted iOS simulator found")
            )
        if platform_name == "android" and not snap.get_emulator():
            self._handle_prereq(
                PrereqMissingError("SKIPPED_NO_EMULATOR", "external_hardware_or_env", "emulator-5554 not online")
            )
        return snap

    def require_live_seeker(self) -> EnvironmentSnapshot:
        snap = self.get_env(refresh=True)
        if not is_live_seeker_enabled():
            self._handle_prereq(
                PrereqMissingError(
                    "LIVE_SEEKER_DISABLED",
                    "external_hardware_or_env",
                    "Pass --live-seeker to execute read-only/isolated Solana Seeker checks",
                )
            )
        if not snap.get_seeker():
            self._handle_prereq(
                PrereqMissingError(
                    "SKIPPED_NO_SEEKER_ADB",
                    "external_hardware_or_env",
                    "Physical Solana Seeker SM02G4061995835 not attached over ADB",
                )
            )
        return snap

    def require_live_browserstack(self) -> EnvironmentSnapshot:
        snap = self.get_env(refresh=True)
        if not is_live_browserstack_enabled() or not has_browserstack_creds():
            self._handle_prereq(
                PrereqMissingError(
                    "SKIPPED_NO_BROWSERSTACK_CREDS",
                    "external_hardware_or_env",
                    "BrowserStack live execution disabled or BROWSERSTACK_*/BS_* env vars unset",
                )
            )
        return snap
