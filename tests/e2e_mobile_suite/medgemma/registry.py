"""Test registry, PrereqMissingError, and unittest/CLI bridge for MedGemma E2E."""

from __future__ import annotations

import os
import tempfile
import unittest
from dataclasses import dataclass
from pathlib import Path
from typing import Callable, Dict, List, Optional, Tuple

from .env import EnvironmentSnapshot, cached_cargo_test_lib, get_env_snapshot
from .ffi_client import MedGemmaFfiClient


class PrereqMissingError(RuntimeError):
    """Raised when a test cannot execute due to a missing external or pending-milestone prereq."""

    VALID_CATEGORIES = ("external_hardware_or_env", "impl_milestone_pending")

    def __init__(self, code: str, category: str, detail: str) -> None:
        if category not in self.VALID_CATEGORIES:
            raise ValueError(f"Invalid prereq category {category!r}")
        self.code = code
        self.category = category
        self.detail = detail
        super().__init__(f"[PREREQ_MISSING:{category}:{code}] {detail}")


@dataclass
class MedGemmaTestSpec:
    test_id: str
    tier: int
    feature: str
    milestone: str
    target: str
    oracle_summary: str
    func: Callable[..., Any]
    cls_name: str = ""
    method_name: str = ""


MEDGEMMA_REGISTRY: List[MedGemmaTestSpec] = []
_RUNNER_MODE: str = "unittest"  # "cli" when invoked from run_medgemma_e2e.py


def set_runner_mode(mode: str) -> None:
    global _RUNNER_MODE
    if mode not in ("cli", "unittest"):
        raise ValueError(f"Invalid runner mode {mode!r}")
    _RUNNER_MODE = mode


def get_runner_mode() -> str:
    return _RUNNER_MODE


def is_strict_impl() -> bool:
    return os.environ.get("SW_MEDGEMMA_STRICT_IMPL", "0") == "1"


def is_live_sim_enabled() -> bool:
    return os.environ.get("SW_MEDGEMMA_LIVE_SIM", "0") == "1"


def medgemma_test(
    *,
    test_id: str,
    tier: int,
    feature: str,
    milestone: str,
    target: str,
    oracle_summary: str,
) -> Callable[[Callable[..., Any]], Callable[..., Any]]:
    """Attach E2E metadata and register a TestCase method in MEDGEMMA_REGISTRY."""

    def decorator(fn: Callable[..., Any]) -> Callable[..., Any]:
        spec = MedGemmaTestSpec(
            test_id=test_id,
            tier=tier,
            feature=feature,
            milestone=milestone,
            target=target,
            oracle_summary=oracle_summary,
            func=fn,
            method_name=fn.__name__,
        )
        setattr(fn, "_medgemma_spec", spec)
        if not any(existing.test_id == test_id for existing in MEDGEMMA_REGISTRY):
            MEDGEMMA_REGISTRY.append(spec)
        return fn

    return decorator


class MedGemmaTestCase(unittest.TestCase):
    """Base TestCase bridging PrereqMissingError cleanly between unittest and CLI runner."""

    _ffi_client_cache: Optional[MedGemmaFfiClient] = None

    def setUp(self) -> None:
        super().setUp()
        self._temp_dirs: List[tempfile.TemporaryDirectory[str]] = []

    def tearDown(self) -> None:
        for td in reversed(self._temp_dirs):
            td.cleanup()
        super().tearDown()

    def make_vault_dir(self, prefix: str = "mg_vault_") -> Path:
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

    def require_ffi_client(self) -> MedGemmaFfiClient:
        if MedGemmaTestCase._ffi_client_cache is not None:
            return MedGemmaTestCase._ffi_client_cache
        try:
            client = MedGemmaFfiClient()
        except FileNotFoundError as exc:
            self._handle_prereq(
                PrereqMissingError("DYLIB_MISSING", "external_hardware_or_env", str(exc))
            )
            raise  # unreachable
        MedGemmaTestCase._ffi_client_cache = client
        return client

    def require_health_abi(self) -> MedGemmaFfiClient:
        client = self.require_ffi_client()
        status = client.probe_health_abi()
        if status.state != "ready":
            stale_note = f" ({status.staleness_detail})" if status.stale else ""
            self._handle_prereq(
                PrereqMissingError(
                    "HEALTH_ABI_PENDING",
                    "impl_milestone_pending",
                    f"0/9 sw_mobile_health_* C-ABI symbols exported in {status.dylib_path}{stale_note}",
                )
            )
        return client

    def require_rust_unit_test(
        self,
        exact_test_name: str,
        *,
        package: Optional[str] = "selfware-mobile",
        test_filter: Optional[str] = None,
        milestone_label: str = "M1/M2",
        exact_filter: bool = False,
    ) -> str:
        # Only invoke `cargo test` subprocesses when explicitly requested via
        # --run-cargo / SW_MEDGEMMA_RUN_CARGO=1; never silently return green.
        if os.environ.get("SW_MEDGEMMA_RUN_CARGO", "0") != "1":
            self._handle_prereq(
                PrereqMissingError(
                    "CARGO_EXECUTION_DISABLED",
                    "external_hardware_or_env",
                    "Pass --run-cargo (or SW_MEDGEMMA_RUN_CARGO=1) to execute Rust engine/substrate unit tests",
                )
            )
        snap = self.get_env()
        if not snap.cargo_bin:
            self._handle_prereq(
                PrereqMissingError("CARGO_MISSING", "external_hardware_or_env", "cargo binary not found")
            )
        res, outcomes = cached_cargo_test_lib(
            package=package,
            test_filter=test_filter,
            exact=exact_filter,
        )
        if res.returncode != 0:
            self.fail(
                f"cargo test -p {package or 'workspace'} --lib failed (rc={res.returncode}):\n"
                f"{res.stderr[-1200:] or res.stdout[-1200:]}"
            )

        def _matches_exact_rust_test(full_name: str, expected: str) -> bool:
            return full_name == expected or full_name.rsplit("::", 1)[-1] == expected

        matched = {
            name: st
            for name, st in outcomes.items()
            if _matches_exact_rust_test(name, exact_test_name)
        }
        if not matched:
            # If health ABI is already exported (post-M2), missing expected test is a hard failure.
            client_ready = False
            try:
                client_ready = MedGemmaFfiClient().health_ready
            except FileNotFoundError:
                client_ready = False
            if client_ready:
                self.fail(
                    f"Expected Rust unit test {exact_test_name!r} missing after M2 landed"
                )
            self._handle_prereq(
                PrereqMissingError(
                    "RUST_UNIT_TEST_MISSING",
                    "impl_milestone_pending",
                    f"Exact Rust unit test {exact_test_name!r} not found in cargo test output ({milestone_label})",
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
                    f"Pass --live-sim (or SW_MEDGEMMA_LIVE_SIM=1) to execute live {platform_name} simulator E2E",
                )
            )
        if platform_name == "ios":
            if not snap.get_booted_iphone_sim():
                self._handle_prereq(
                    PrereqMissingError(
                        "IOS_SIM_NOT_BOOTED",
                        "external_hardware_or_env",
                        "No booted iPhone simulator found via xcrun simctl",
                    )
                )
        elif platform_name == "android":
            if not snap.get_emulator():
                self._handle_prereq(
                    PrereqMissingError(
                        "ANDROID_EMU_OFFLINE",
                        "external_hardware_or_env",
                        "emulator-5554 not online via adb devices",
                    )
                )
        return snap

    def require_workspace_file(self, rel_path: str, code: str = "M3_M4_ARTIFACT_PENDING") -> Path:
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
