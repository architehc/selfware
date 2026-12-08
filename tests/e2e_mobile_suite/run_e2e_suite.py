#!/usr/bin/env python3
"""Standalone CLI runner for the opaque-box 4-tier mobile E2E test suite."""

from __future__ import annotations

import argparse
import datetime
import json
import os
import sys
import time
import traceback
from pathlib import Path
from typing import Any, Dict, List, Optional

# Support direct execution (`python3 tests/e2e_mobile_suite/run_e2e_suite.py`)
if __package__ is None or __package__ == "":
    _tests_dir = str(Path(__file__).resolve().parents[1])
    if _tests_dir not in sys.path:
        sys.path.insert(0, _tests_dir)
    __package__ = "e2e_mobile_suite"
    import e2e_mobile_suite  # noqa: F401

from . import SCHEMA_VERSION, SUITE_NAME  # noqa: E402
from .harness import PrereqMissingError, TEST_REGISTRY, TestSpec, get_env_snapshot  # noqa: E402


def compute_exit_code(*, total: int, passed: int, failed: int, prereq_missing: int) -> int:
    if total == 0 or failed > 0:
        return 1
    if prereq_missing > 0:
        return 2
    if passed == total:
        return 0
    return 1


def _load_all_tiers() -> None:
    from . import test_tier1_features  # noqa: F401
    from . import test_tier2_boundaries  # noqa: F401
    from . import test_tier3_pairwise  # noqa: F401
    from . import test_tier4_scenarios  # noqa: F401


def _run_one(spec: TestSpec, *, strict_impl: bool, artifacts_dir: Optional[Path]) -> Dict[str, Any]:
    t0 = time.perf_counter()
    status = "PASS"
    reason_code = "ok"
    prereq_category: Optional[str] = None
    detail = ""
    evidence_path = ""

    try:
        spec.func()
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


def main(argv: Optional[List[str]] = None) -> int:
    parser = argparse.ArgumentParser(description="Run opaque-box 4-tier mobile E2E test suite")
    parser.add_argument("--tier", choices=("1", "2", "3", "4", "all"), default="all")
    parser.add_argument("--strict-impl", action="store_true", help="Fail on impl_milestone_pending")
    parser.add_argument("--live-seeker", action="store_true", help="Enable live Solana Seeker checks")
    parser.add_argument("--live-browserstack", action="store_true", help="Enable live BrowserStack checks")
    parser.add_argument("--json-out", type=Path, default=None, help="Write structured JSON report to path")
    parser.add_argument("--artifacts-dir", type=Path, default=None, help="Directory for per-test evidence JSONs")
    args = parser.parse_args(argv)

    os.environ["SW_E2E_STRICT_IMPL"] = "1" if args.strict_impl else "0"
    os.environ["SW_E2E_LIVE_SEEKER"] = "1" if args.live_seeker else "0"
    os.environ["SW_E2E_LIVE_BROWSERSTACK"] = "1" if args.live_browserstack else "0"

    if args.artifacts_dir is not None:
        args.artifacts_dir.mkdir(parents=True, exist_ok=True)

    _load_all_tiers()
    snap = get_env_snapshot(refresh=True)

    selected = [
        spec
        for spec in TEST_REGISTRY
        if args.tier == "all" or str(spec.tier) == args.tier
    ]

    results: List[Dict[str, Any]] = []
    for spec in selected:
        rec = _run_one(spec, strict_impl=args.strict_impl, artifacts_dir=args.artifacts_dir)
        results.append(rec)
        tag = rec["status"]
        extra = f" ({rec['prereq_category']}: {rec['reason_code']})" if tag != "PASS" else ""
        print(f"[{tag:14s}] {rec['test_id']:9s} ({rec['feature']:14s}) {rec['duration_ms']:7.1f}ms{extra}", flush=True)

    passed = sum(1 for r in results if r["status"] == "PASS")
    failed = sum(1 for r in results if r["status"] == "FAIL")
    prereq_missing = sum(1 for r in results if r["status"] == "PREREQ_MISSING")
    total = len(results)
    exit_code = compute_exit_code(
        total=total, passed=passed, failed=failed, prereq_missing=prereq_missing
    )

    by_tier: Dict[str, Dict[str, int]] = {}
    by_feature: Dict[str, Dict[str, int]] = {}
    by_prereq_category: Dict[str, int] = {
        "external_hardware_or_env": 0,
        "impl_milestone_pending": 0,
    }
    status_field_map = {
        "PASS": "passed",
        "FAIL": "failed",
        "PREREQ_MISSING": "prereq_missing",
    }
    for r in results:
        sk = status_field_map[r["status"]]
        tk = str(r["tier"])
        bt = by_tier.setdefault(tk, {"total": 0, "passed": 0, "failed": 0, "prereq_missing": 0})
        bt["total"] += 1
        bt[sk] += 1

        fk = r["feature"]
        bf = by_feature.setdefault(fk, {"total": 0, "passed": 0, "failed": 0, "prereq_missing": 0})
        bf["total"] += 1
        bf[sk] += 1

        if r["status"] == "PREREQ_MISSING" and r["prereq_category"]:
            by_prereq_category[r["prereq_category"]] = (
                by_prereq_category.get(r["prereq_category"], 0) + 1
            )

    summary = {
        "schema_version": SCHEMA_VERSION,
        "suite_name": SUITE_NAME,
        "timestamp_utc": datetime.datetime.now(datetime.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
        "tier_filter": args.tier,
        "strict_impl": args.strict_impl,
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
