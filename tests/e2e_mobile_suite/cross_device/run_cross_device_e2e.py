#!/usr/bin/env python3
"""Pure-Python 3.9+ stdlib CLI runner for the Cross-Device 4-Tier E2E Suite."""

from __future__ import annotations

import argparse
import datetime
import json
import os
import sys
import time
import traceback
import unittest
from pathlib import Path
from typing import Any, Dict, List, Optional, Tuple

_TESTS_DIR = Path(__file__).resolve().parents[2]
if str(_TESTS_DIR) not in sys.path:
    sys.path.insert(0, str(_TESTS_DIR))

from e2e_mobile_suite.cross_device import (  # noqa: E402
    EXPECTED_TIER_MINS,
    FEATURES,
    SCHEMA_VERSION,
    SUITE_NAME,
    TOTAL_MIN_TESTS,
)
from e2e_mobile_suite.cross_device.egress_audit import (  # noqa: E402
    audit_android_compose_isolation,
    audit_cargo_toml_hygiene,
    scan_directory_for_secrets,
)
from e2e_mobile_suite.cross_device.env import (  # noqa: E402
    DEFAULT_CARGO_TARGET_DIR,
    get_env_snapshot,
    resolve_workspace_root,
    validate_emulator_launch_args,
)
from e2e_mobile_suite.cross_device.registry import (  # noqa: E402
    ADDENDUM_REGISTRY,
    CROSS_DEVICE_REGISTRY,
    CrossDeviceTestSpec,
    PrereqMissingError,
    set_runner_mode,
)
from e2e_mobile_suite.cross_device.schemas import (  # noqa: E402
    validate_device_service_map,
    validate_runner_summary_json,
)


def compute_exit_code(*, total: int, passed: int, failed: int, prereq_missing: int) -> int:
    if total == 0 or failed > 0:
        return 1
    if prereq_missing > 0:
        return 2
    if passed == total:
        return 0
    return 1


def _load_modules() -> Tuple[Dict[str, type], List[Tuple[unittest.TestCase, str, str]]]:
    from e2e_mobile_suite.cross_device import test_addendum_contracts  # noqa: F401
    from e2e_mobile_suite.cross_device import test_hermetic_contracts  # noqa: F401
    from e2e_mobile_suite.cross_device import test_tier1_features  # noqa: F401
    from e2e_mobile_suite.cross_device import test_tier2_boundaries  # noqa: F401
    from e2e_mobile_suite.cross_device import test_tier3_pairwise  # noqa: F401
    from e2e_mobile_suite.cross_device import test_tier4_scenarios  # noqa: F401

    cls_map: Dict[str, type] = {
        spec.method_name: cls
        for cls in (
            test_tier1_features.TestTier1Features,
            test_tier2_boundaries.TestTier2Boundaries,
            test_tier3_pairwise.TestTier3Pairwise,
            test_tier4_scenarios.TestTier4Scenarios,
        )
        for spec in CROSS_DEVICE_REGISTRY
        if hasattr(cls, spec.method_name)
    }
    for spec in ADDENDUM_REGISTRY:
        if hasattr(test_addendum_contracts.TestAddendumContracts, spec.method_name):
            cls_map[spec.method_name] = test_addendum_contracts.TestAddendumContracts
            if not spec.cls_name:
                spec.cls_name = test_addendum_contracts.TestAddendumContracts.__name__
    for spec in CROSS_DEVICE_REGISTRY:
        if spec.method_name in cls_map and not spec.cls_name:
            spec.cls_name = cls_map[spec.method_name].__name__

    hermetic_cases: List[Tuple[unittest.TestCase, str, str]] = []
    for h_cls in (
        test_hermetic_contracts.TestHermeticContracts,
        test_addendum_contracts.TestAddendumHermeticContracts,
    ):
        hermetic_loader = unittest.defaultTestLoader.loadTestsFromTestCase(h_cls)
        hermetic_cases.extend((tc, tc._testMethodName, h_cls.__name__) for tc in hermetic_loader)
    return cls_map, hermetic_cases


def _run_spec(
    spec: CrossDeviceTestSpec,
    cls_obj: type,
    *,
    strict_impl: bool,
    artifacts_dir: Optional[Path],
) -> Dict[str, Any]:
    t0 = time.perf_counter()
    status = "PASS"
    reason_code = "ok"
    prereq_category: Optional[str] = None
    detail = ""
    evidence_path = ""

    inst = cls_obj(spec.method_name)
    try:
        inst.setUp()
        try:
            getattr(inst, spec.method_name)()
        finally:
            inst.tearDown()
    except PrereqMissingError as exc:
        if strict_impl and exc.category == "impl_milestone_pending":
            status = "FAIL"
            reason_code = exc.code
            prereq_category = exc.category
            detail = exc.detail
        else:
            status = "PREREQ_MISSING"
            reason_code = exc.code
            prereq_category = exc.category
            detail = exc.detail
    except AssertionError as exc:
        status = "FAIL"
        reason_code = "assertion_failed"
        detail = str(exc) or traceback.format_exc(limit=4)
    except Exception as exc:  # noqa: BLE001
        status = "FAIL"
        reason_code = type(exc).__name__
        detail = f"{exc}\n{traceback.format_exc(limit=4)}"

    dur_ms = round((time.perf_counter() - t0) * 1000.0, 2)
    if artifacts_dir is not None:
        ev = artifacts_dir / f"{spec.test_id}.json"
        evidence_path = str(ev)
        ev.write_text(
            json.dumps(
                {
                    "test_id": spec.test_id,
                    "status": status,
                    "reason_code": reason_code,
                    "prereq_category": prereq_category,
                    "detail": detail,
                },
                indent=2,
            ),
            encoding="utf-8",
        )

    return {
        "test_id": spec.test_id,
        "tier": spec.tier,
        "feature": spec.feature,
        "milestone": spec.milestone,
        "status": status,
        "duration_ms": dur_ms,
        "target": spec.target,
        "oracle_summary": spec.oracle_summary,
        "reason_code": reason_code,
        "prereq_category": prereq_category,
        "detail": detail,
        "evidence_path": evidence_path,
    }


def _run_hermetic_case(
    tc: unittest.TestCase,
    method_name: str,
    idx: int,
    *,
    artifacts_dir: Optional[Path],
) -> Dict[str, Any]:
    test_id = f"CD-HERM-{idx:02d}"
    t0 = time.perf_counter()
    status = "PASS"
    reason_code = "ok"
    detail = ""
    evidence_path = ""
    try:
        tc.setUp()
        try:
            getattr(tc, method_name)()
        finally:
            tc.tearDown()
    except AssertionError as exc:
        status = "FAIL"
        reason_code = "assertion_failed"
        detail = str(exc) or traceback.format_exc(limit=4)
    except Exception as exc:  # noqa: BLE001
        status = "FAIL"
        reason_code = type(exc).__name__
        detail = f"{exc}\n{traceback.format_exc(limit=4)}"

    dur_ms = round((time.perf_counter() - t0) * 1000.0, 2)
    if artifacts_dir is not None:
        ev = artifacts_dir / f"{test_id}.json"
        evidence_path = str(ev)
        ev.write_text(
            json.dumps(
                {"test_id": test_id, "method": method_name, "status": status, "reason_code": reason_code, "detail": detail},
                indent=2,
            ),
            encoding="utf-8",
        )

    return {
        "test_id": test_id,
        "tier": 0,
        "feature": "HERMETIC",
        "milestone": "PRE",
        "status": status,
        "duration_ms": dur_ms,
        "target": "hermetic",
        "oracle_summary": method_name,
        "reason_code": reason_code,
        "prereq_category": None,
        "detail": detail,
        "evidence_path": evidence_path,
    }


def run_self_check(hermetic_cases: List[Tuple[unittest.TestCase, str, str]]) -> int:
    errors: List[str] = []
    # 1. Registry completeness & uniqueness
    ids = [s.test_id for s in CROSS_DEVICE_REGISTRY]
    if len(ids) != len(set(ids)):
        errors.append("Duplicate test_id detected in CROSS_DEVICE_REGISTRY")
    by_t: Dict[int, List[CrossDeviceTestSpec]] = {1: [], 2: [], 3: [], 4: []}
    for s in CROSS_DEVICE_REGISTRY:
        by_t.setdefault(s.tier, []).append(s)
    for t, minimum in EXPECTED_TIER_MINS.items():
        if len(by_t[t]) < minimum:
            errors.append(f"Tier {t} has {len(by_t[t])} tests < minimum {minimum}")
    if sum(len(by_t[t]) for t in (1, 2, 3, 4)) < TOTAL_MIN_TESTS:
        errors.append("Grand total 4-tier tests < TOTAL_MIN_TESTS")

    # Verify 18 features x >= 5 in Tier 1 & Tier 2
    for t in (1, 2):
        for fcode in FEATURES:
            cnt = sum(1 for s in by_t[t] if s.feature == fcode)
            if cnt < 5:
                errors.append(f"Tier {t} feature {fcode} has {cnt} tests < 5")

    # 2. Capability map fixtures, secret scan, API 37 isolation, Cargo hygiene, emulator GPU
    ws = resolve_workspace_root()
    cap_dir = ws / "benchmarks" / "mobile" / "capability_maps"
    cap_files = sorted(cap_dir.glob("*.json"))
    if len(cap_files) != 8:
        errors.append(f"Expected 8 capability maps, found {len(cap_files)}")
    for cf in cap_files:
        try:
            validate_device_service_map(json.loads(cf.read_text(encoding="utf-8")), require_all_12=True)
        except Exception as exc:  # noqa: BLE001
            errors.append(f"Capability map {cf.name} invalid: {exc}")

    secrets = scan_directory_for_secrets(Path(__file__).resolve().parent)
    if secrets:
        errors.extend(secrets)

    cargo_v = audit_cargo_toml_hygiene(ws / "crates" / "selfware-mobile" / "Cargo.toml")
    errors.extend(cargo_v)

    ok_iso, iso_v = audit_android_compose_isolation(
        ws / "mobile/android/SelfwareSubstrate/app/src/androidTest/java/design/selfware/substrate"
    )
    if not ok_iso:
        errors.extend(iso_v)

    ok_gpu, gpu_msg = validate_emulator_launch_args(["emulator", "-avd", "emu", "-gpu", "swiftshader_indirect"])
    if not ok_gpu:
        errors.append(gpu_msg)

    # 3. Execute all hermetic contracts
    herm_results: List[Dict[str, Any]] = []
    for idx, (tc, mname, _) in enumerate(hermetic_cases, 1):
        rec = _run_hermetic_case(tc, mname, idx, artifacts_dir=None)
        herm_results.append(rec)
        print(f"[{rec['status']:14s}] {rec['test_id']:14s} {rec['duration_ms']:6.1f}ms {mname}")
        if rec["status"] != "PASS":
            errors.append(f"Hermetic test {mname} failed: {rec['detail']}")

    if errors:
        print("\nSELF-CHECK FAILED:")
        for e in errors:
            print(f"  - {e}")
        return 1

    print(
        f"\nSELF-CHECK PASSED: T1={len(by_t[1])}, T2={len(by_t[2])}, T3={len(by_t[3])}, "
        f"T4={len(by_t[4])}, 4-Tier Total={sum(len(by_t[t]) for t in (1,2,3,4))}, "
        f"Hermetic={len(hermetic_cases)}/{len(hermetic_cases)} PASS"
    )
    return 0


def main(argv: Optional[List[str]] = None) -> int:
    parser = argparse.ArgumentParser(description="Run Cross-Device 4-Tier opaque-box E2E suite")
    parser.add_argument("--tier", choices=("1", "2", "3", "4", "hermetic", "addendum", "all"), default="all")
    parser.add_argument("--self-check", action="store_true", help="Validate registry, fixtures, scanners & run hermetic contracts")
    parser.add_argument("--list", action="store_true", help="List registered test counts and exit")
    parser.add_argument("--strict-impl", action="store_true", help="Fail on impl_milestone_pending")
    parser.add_argument("--run-cargo", action="store_true", help="Execute cargo test --lib for Rust unit tests")
    parser.add_argument("--live-sim", action="store_true", help="Enable live iPhone 17 Pro Sim & emulator-5554 tests")
    parser.add_argument("--live-seeker", action="store_true", help="Enable allowlisted read-only/isolated Solana Seeker tests")
    parser.add_argument("--live-browserstack", action="store_true", help="Enable BrowserStack REST v2 runs when env creds exist")
    parser.add_argument("--json-out", type=Path, default=None, help="Write structured JSON report")
    parser.add_argument("--artifacts-dir", type=Path, default=None, help="Write per-test evidence JSONs")
    args = parser.parse_args(argv)

    set_runner_mode("cli")
    os.environ.setdefault("CARGO_TARGET_DIR", str(DEFAULT_CARGO_TARGET_DIR))
    os.environ.setdefault("CARGO_INCREMENTAL", "0")
    os.environ.setdefault("CARGO_PROFILE_DEV_DEBUG", "0")
    os.environ.setdefault("CARGO_PROFILE_TEST_DEBUG", "0")
    os.environ["SW_CD_STRICT_IMPL"] = "1" if args.strict_impl else "0"
    os.environ["SW_CD_RUN_CARGO"] = "1" if (args.run_cargo or os.environ.get("SW_CD_RUN_CARGO") == "1") else "0"
    os.environ["SW_CD_LIVE_SIM"] = "1" if args.live_sim else "0"
    os.environ["SW_CD_LIVE_SEEKER"] = "1" if args.live_seeker else "0"
    os.environ["SW_CD_LIVE_BROWSERSTACK"] = "1" if args.live_browserstack else "0"

    if args.artifacts_dir is not None:
        args.artifacts_dir.mkdir(parents=True, exist_ok=True)

    cls_map, hermetic_cases = _load_modules()

    if args.self_check:
        return run_self_check(hermetic_cases)

    if args.list:
        by_t: Dict[int, List[CrossDeviceTestSpec]] = {1: [], 2: [], 3: [], 4: []}
        for s in CROSS_DEVICE_REGISTRY:
            by_t.setdefault(s.tier, []).append(s)
        for t in (1, 2, 3, 4):
            print(f"Tier {t}: {len(by_t[t])} tests (min {EXPECTED_TIER_MINS[t]})")
            for s in by_t[t]:
                print(f"  {s.test_id:14s} [{s.feature:14s}] ({s.milestone:5s}) {s.oracle_summary}")
        print(f"Addendum Contract Tests: {len(ADDENDUM_REGISTRY)}")
        for s in ADDENDUM_REGISTRY:
            print(f"  {s.test_id:14s} [{s.feature:14s}] ({s.milestone:5s}) {s.oracle_summary}")
        print(f"Hermetic Contract Tests: {len(hermetic_cases)}")
        for idx, (_, mname, _) in enumerate(hermetic_cases, 1):
            print(f"  CD-HERM-{idx:02d}     [HERMETIC      ] (PRE  ) {mname}")
        four_tier_total = sum(len(by_t[t]) for t in (1, 2, 3, 4))
        print(
            f"\nTOTAL 4-Tier: {four_tier_total} (min {TOTAL_MIN_TESTS}) | "
            f"Addendum: {len(ADDENDUM_REGISTRY)} | "
            f"Hermetic: {len(hermetic_cases)} | Grand Total: {four_tier_total + len(ADDENDUM_REGISTRY) + len(hermetic_cases)}"
        )
        return 0

    snap = get_env_snapshot(refresh=True)
    results: List[Dict[str, Any]] = []

    if args.tier in ("hermetic", "all"):
        for idx, (tc, mname, _) in enumerate(hermetic_cases, 1):
            rec = _run_hermetic_case(tc, mname, idx, artifacts_dir=args.artifacts_dir)
            results.append(rec)
            print(
                f"[{rec['status']:14s}] {rec['test_id']:14s} ({rec['feature']:14s}) "
                f"{rec['duration_ms']:7.1f}ms {rec['oracle_summary']}",
                flush=True,
            )
    elif args.tier == "addendum":
        for idx, (tc, mname, cls_name) in enumerate(hermetic_cases, 1):
            if cls_name == "TestAddendumHermeticContracts":
                rec = _run_hermetic_case(tc, mname, idx, artifacts_dir=args.artifacts_dir)
                results.append(rec)
                print(
                    f"[{rec['status']:14s}] {rec['test_id']:14s} ({rec['feature']:14s}) "
                    f"{rec['duration_ms']:7.1f}ms {rec['oracle_summary']}",
                    flush=True,
                )

    if args.tier != "hermetic":
        if args.tier == "addendum":
            selected = list(ADDENDUM_REGISTRY)
        elif args.tier == "all":
            selected = list(CROSS_DEVICE_REGISTRY) + list(ADDENDUM_REGISTRY)
        else:
            selected = [
                spec for spec in CROSS_DEVICE_REGISTRY if str(spec.tier) == args.tier
            ]
        for spec in selected:
            rec = _run_spec(
                spec,
                cls_map[spec.method_name],
                strict_impl=args.strict_impl,
                artifacts_dir=args.artifacts_dir,
            )
            results.append(rec)
            tag = rec["status"]
            extra = f" ({rec['prereq_category']}: {rec['reason_code']})" if tag != "PASS" else ""
            print(
                f"[{tag:14s}] {rec['test_id']:14s} ({rec['feature']:14s}) "
                f"{rec['duration_ms']:7.1f}ms{extra}",
                flush=True,
            )

    passed = sum(1 for r in results if r["status"] == "PASS")
    failed = sum(1 for r in results if r["status"] == "FAIL")
    prereq_missing = sum(1 for r in results if r["status"] == "PREREQ_MISSING")
    total = len(results)
    exit_code = compute_exit_code(total=total, passed=passed, failed=failed, prereq_missing=prereq_missing)

    by_tier: Dict[str, Dict[str, int]] = {}
    by_feature: Dict[str, Dict[str, int]] = {}
    by_prereq_category: Dict[str, int] = {
        "external_hardware_or_env": 0,
        "impl_milestone_pending": 0,
    }
    status_field_map = {"PASS": "passed", "FAIL": "failed", "PREREQ_MISSING": "prereq_missing"}
    for r in results:
        sk = status_field_map[r["status"]]
        tk = "hermetic" if r["tier"] == 0 else str(r["tier"])
        bt = by_tier.setdefault(tk, {"total": 0, "passed": 0, "failed": 0, "prereq_missing": 0})
        bt["total"] += 1
        bt[sk] += 1
        bf = by_feature.setdefault(r["feature"], {"total": 0, "passed": 0, "failed": 0, "prereq_missing": 0})
        bf["total"] += 1
        bf[sk] += 1
        if r["status"] == "PREREQ_MISSING" and r["prereq_category"]:
            by_prereq_category[r["prereq_category"]] = by_prereq_category.get(r["prereq_category"], 0) + 1

    summary = {
        "schema_version": SCHEMA_VERSION,
        "suite_name": SUITE_NAME,
        "timestamp_utc": datetime.datetime.now(datetime.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
        "tier_filter": args.tier,
        "strict_impl": args.strict_impl,
        "run_cargo": args.run_cargo,
        "live_sim": args.live_sim,
        "live_seeker": args.live_seeker,
        "live_browserstack": args.live_browserstack,
        "cloud_egress_bytes": 0,
        "total": total,
        "passed": passed,
        "failed": failed,
        "prereq_missing": prereq_missing,
        "exit_code": exit_code,
        "by_tier": by_tier,
        "by_feature": by_feature,
        "by_prereq_category": by_prereq_category,
        "environment": snap.to_safe_dict(),
        "results": results,
    }
    validate_runner_summary_json(summary)

    if args.json_out is not None:
        args.json_out.parent.mkdir(parents=True, exist_ok=True)
        args.json_out.write_text(json.dumps(summary, indent=2), encoding="utf-8")

    print(
        f"\nSUMMARY tier={args.tier} total={total} passed={passed} failed={failed} "
        f"prereq_missing={prereq_missing} "
        f"(impl_pending={by_prereq_category.get('impl_milestone_pending', 0)}, "
        f"external_hw_env={by_prereq_category.get('external_hardware_or_env', 0)}) "
        f"exit_code={exit_code}"
    )
    return exit_code


if __name__ == "__main__":
    sys.exit(main())
