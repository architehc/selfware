#!/usr/bin/env python3
"""Standalone opaque-box E2E test runner for tests/e2e_suite/.

Fail-closed contract (AGENTS.md Rule 3):
  Exits 0 ONLY when total > 0, failed == 0, errored == 0, and skipped == 0.
"""

from __future__ import annotations

import argparse
import fnmatch
import io
import json
import os
import platform
import sys
import time
import types
import unittest
from collections import defaultdict
from pathlib import Path
from typing import Any, Dict, Iterable, List, Optional, Sequence, Set, Tuple

SUITE_DIR: Path = Path(__file__).resolve().parent
REPO_ROOT: Path = SUITE_DIR.parents[1]
if str(REPO_ROOT) not in sys.path:
    sys.path.insert(0, str(REPO_ROOT))

# Guard against a stray `tests` package in user site-packages shadowing REPO_ROOT/tests
# (which intentionally has no __init__.py).
if "tests" not in sys.modules:
    _tests_ns = types.ModuleType("tests")
    _tests_ns.__path__ = [str(REPO_ROOT / "tests")]
    _tests_ns.__package__ = "tests"
    sys.modules["tests"] = _tests_ns
else:
    _existing_tests = sys.modules["tests"]
    _existing_paths = list(getattr(_existing_tests, "__path__", []))
    if str(REPO_ROOT / "tests") not in _existing_paths:
        _ns_pkg = types.ModuleType("tests")
        _ns_pkg.__path__ = [str(REPO_ROOT / "tests")]
        _ns_pkg.__package__ = "tests"
        sys.modules["tests"] = _ns_pkg

from tests.e2e_suite.harness import (  # noqa: E402
    assert_frozen_boot_fg_intact,
    assert_no_repo_teamwork_dir,
    get_e2e_meta,
    reset_binary_cache,
    resolve_selfware_bin,
)


def _iter_test_cases(suite: unittest.TestSuite) -> Iterable[unittest.TestCase]:
    for item in suite:
        if isinstance(item, unittest.TestSuite):
            for sub in _iter_test_cases(item):
                yield sub
        else:
            yield item


def _parse_multi_values(raw_list: Optional[Sequence[str]]) -> Set[str]:
    out: Set[str] = set()
    if not raw_list:
        return out
    for item in raw_list:
        for tok in item.split(","):
            val = tok.strip()
            if val:
                out.add(val)
    return out


def _normalize_milestones(raw: Set[str]) -> Set[str]:
    out: Set[str] = set()
    for m in raw:
        up = m.upper()
        if up == "M0":
            out.add("M0_BASELINE")
        else:
            out.add(up)
    return out


def _matches_patterns(meta: Dict[str, Any], patterns: Sequence[str]) -> bool:
    if not patterns:
        return True
    haystacks = [
        meta["test_id"].lower(),
        meta["name"].lower(),
        meta["method"].lower(),
        meta["area"].lower(),
    ]
    for pat in patterns:
        p = pat.lower()
        for h in haystacks:
            if p in h or fnmatch.fnmatch(h, p):
                return True
    return False


class _StructuredResult(unittest.TestResult):
    def __init__(self, *, failfast: bool = False, verbose: bool = False, stream: Any = None) -> None:
        super().__init__()
        self.failfast = failfast
        self.verbose = verbose
        self.stream = stream or sys.stdout
        self.records: List[Dict[str, Any]] = []
        self._start_times: Dict[str, float] = {}

    def startTest(self, test: unittest.TestCase) -> None:
        super().startTest(test)
        self._start_times[test.id()] = time.monotonic()

    def _record(
        self,
        test: unittest.TestCase,
        status: str,
        detail: str = "",
    ) -> None:
        dt = time.monotonic() - self._start_times.get(test.id(), time.monotonic())
        meta = get_e2e_meta(test)
        rec = {
            "test_id": meta["test_id"],
            "name": meta["name"],
            "method": meta["method"],
            "tier": meta["tier"],
            "area": meta["area"],
            "features": list(meta["features"]),
            "milestone": meta["milestone"],
            "status": status,
            "duration_s": round(dt, 4),
            "detail": detail,
        }
        self.records.append(rec)
        if self.verbose and self.stream is not None:
            feat_str = ",".join(meta["features"])
            self.stream.write(
                f"[{status:6s}] {meta['test_id']} (T{meta['tier']} {meta['milestone']} {feat_str}) "
                f"{meta['method']} ({dt:.2f}s)\n"
            )
            if detail and status in ("FAIL", "ERROR", "SKIP"):
                for ln in detail.rstrip().splitlines()[:12]:
                    self.stream.write(f"    {ln}\n")
            self.stream.flush()

    def addSuccess(self, test: unittest.TestCase) -> None:
        super().addSuccess(test)
        self._record(test, "PASS")

    def addFailure(self, test: unittest.TestCase, err: Any) -> None:
        super().addFailure(test, err)
        self._record(test, "FAIL", self._exc_info_to_string(err, test))

    def addError(self, test: unittest.TestCase, err: Any) -> None:
        super().addError(test, err)
        self._record(test, "ERROR", self._exc_info_to_string(err, test))

    def addSkip(self, test: unittest.TestCase, reason: str) -> None:
        super().addSkip(test, reason)
        self._record(test, "SKIP", reason)

    def addExpectedFailure(self, test: unittest.TestCase, err: Any) -> None:
        super().addExpectedFailure(test, err)
        self._record(test, "FAIL", "Unexpectedly marked expectedFailure: " + self._exc_info_to_string(err, test))

    def addUnexpectedSuccess(self, test: unittest.TestCase) -> None:
        super().addUnexpectedSuccess(test)
        self._record(test, "FAIL", "Unexpected success on expectedFailure")


def _summarize_buckets(records: Sequence[Dict[str, Any]], key: str) -> Dict[str, Dict[str, int]]:
    buckets: Dict[str, Dict[str, int]] = defaultdict(
        lambda: {"total": 0, "passed": 0, "failed": 0, "errored": 0, "skipped": 0}
    )
    for rec in records:
        label = str(rec[key])
        b = buckets[label]
        b["total"] += 1
        st = rec["status"]
        if st == "PASS":
            b["passed"] += 1
        elif st == "FAIL":
            b["failed"] += 1
        elif st == "ERROR":
            b["errored"] += 1
        else:
            b["skipped"] += 1
    return dict(sorted(buckets.items()))


def build_arg_parser() -> argparse.ArgumentParser:
    p = argparse.ArgumentParser(description="Standalone opaque-box E2E test runner for selfware")
    p.add_argument("--bin", dest="bin_path", default=None, help="Path to selfware binary (sets SELFWARE_BIN)")
    p.add_argument("--tier", action="append", default=None, help="Filter tiers (e.g. 1,2,3,4 or all)")
    p.add_argument("--feature", action="append", default=None, help="Filter features (e.g. F1,F5)")
    p.add_argument("--milestone", action="append", default=None, help="Filter milestones (e.g. M0_BASELINE,M1..M6)")
    p.add_argument("-k", "--pattern", action="append", default=None, help="Filter test id/name/area pattern")
    p.add_argument("--json", action="store_true", help="Emit structured JSON report to stdout")
    p.add_argument("--report", type=Path, default=None, help="Write structured JSON report to PATH")
    p.add_argument("--list", action="store_true", help="List matching tests without executing")
    p.add_argument("-x", "--fail-fast", action="store_true", help="Stop on first failure/error")
    p.add_argument("-v", "--verbose", action="store_true", help="Verbose per-test output")
    p.add_argument("--timeout", type=float, default=None, help="Override default subprocess timeout in seconds")
    return p


def main(argv: Optional[Sequence[str]] = None) -> int:
    parser = build_arg_parser()
    args = parser.parse_args(argv)

    if args.bin_path is not None:
        os.environ["SELFWARE_BIN"] = args.bin_path
        reset_binary_cache()
    if args.timeout is not None and args.timeout > 0.0:
        os.environ["SELFWARE_E2E_TIMEOUT_S"] = str(args.timeout)

    raw_tiers = _parse_multi_values(args.tier)
    selected_tiers: Set[int] = set()
    if raw_tiers and "all" not in {t.lower() for t in raw_tiers}:
        for t in raw_tiers:
            try:
                selected_tiers.add(int(t))
            except ValueError:
                parser.error(f"invalid --tier value {t!r}: expected integer tier or 'all'")

    selected_features = {f.upper() for f in _parse_multi_values(args.feature)}
    selected_milestones = _normalize_milestones(_parse_multi_values(args.milestone))
    patterns = list(args.pattern or [])

    loader = unittest.TestLoader()
    discovered = loader.discover(start_dir=str(SUITE_DIR), pattern="test_tier*.py", top_level_dir=str(REPO_ROOT))
    all_cases = list(_iter_test_cases(discovered))

    selected_cases: List[unittest.TestCase] = []
    for case in all_cases:
        meta = get_e2e_meta(case)
        if selected_tiers and meta["tier"] not in selected_tiers:
            continue
        if selected_features and not (selected_features & {f.upper() for f in meta["features"]}):
            continue
        if selected_milestones and meta["milestone"].upper() not in selected_milestones:
            continue
        if not _matches_patterns(meta, patterns):
            continue
        selected_cases.append(case)

    if args.list:
        listed = [
            {
                "test_id": m["test_id"],
                "tier": m["tier"],
                "area": m["area"],
                "features": list(m["features"]),
                "milestone": m["milestone"],
                "name": m["name"],
                "method": m["method"],
            }
            for m in (get_e2e_meta(c) for c in selected_cases)
        ]
        if args.json:
            payload = {"total": len(listed), "tests": listed}
            print(json.dumps(payload, indent=2))
        else:
            for item in listed:
                print(
                    f"{item['test_id']:10s}  T{item['tier']}  {item['area']:3s}  "
                    f"{','.join(item['features']):10s}  {item['milestone']:11s}  {item['method']}"
                )
            print(f"\nTotal listed: {len(listed)}")
        return 0 if listed else 1

    try:
        resolved_bin = str(resolve_selfware_bin())
    except RuntimeError as exc:
        err_report = {
            "overall_status": "ERROR",
            "exit_code": 1,
            "error": str(exc),
            "counts": {"total": 0, "passed": 0, "failed": 0, "errored": 1, "skipped": 0},
        }
        if args.report:
            args.report.parent.mkdir(parents=True, exist_ok=True)
            args.report.write_text(json.dumps(err_report, indent=2) + "\n", encoding="utf-8")
        if args.json:
            print(json.dumps(err_report, indent=2))
        else:
            print(f"[ERROR] {exc}", file=sys.stderr)
        return 1

    # Materialize frozen boot_fg heldout splits on clean CI checkouts before test execution.
    try:
        assert_frozen_boot_fg_intact()
    except AssertionError:
        pass

    suite = unittest.TestSuite(selected_cases)
    text_stream: Any = io.StringIO() if args.json else sys.stdout
    result = _StructuredResult(failfast=args.fail_fast, verbose=args.verbose and not args.json, stream=text_stream)

    t0 = time.monotonic()
    suite.run(result)
    total_duration = time.monotonic() - t0

    hygiene_errors: List[str] = []
    for chk in (assert_no_repo_teamwork_dir, assert_frozen_boot_fg_intact):
        try:
            chk()
        except AssertionError as exc:
            hygiene_errors.append(str(exc))

    total = len(result.records)
    passed = sum(1 for r in result.records if r["status"] == "PASS")
    failed = sum(1 for r in result.records if r["status"] == "FAIL")
    errored = sum(1 for r in result.records if r["status"] == "ERROR") + len(hygiene_errors)
    skipped = sum(1 for r in result.records if r["status"] == "SKIP")

    exit_code = 0 if (total > 0 and failed == 0 and errored == 0 and skipped == 0) else 1
    overall_status = "PASS" if exit_code == 0 else "FAIL"

    by_tier = _summarize_buckets(result.records, "tier")
    by_milestone = _summarize_buckets(result.records, "milestone")

    report: Dict[str, Any] = {
        "overall_status": overall_status,
        "exit_code": exit_code,
        "binary": resolved_bin,
        "python_version": platform.python_version(),
        "duration_s": round(total_duration, 4),
        "counts": {
            "total": total,
            "passed": passed,
            "failed": failed,
            "errored": errored,
            "skipped": skipped,
        },
        "by_tier": by_tier,
        "by_milestone": by_milestone,
        "hygiene_errors": hygiene_errors,
        "results": result.records,
    }

    if args.report is not None:
        args.report.parent.mkdir(parents=True, exist_ok=True)
        args.report.write_text(json.dumps(report, indent=2) + "\n", encoding="utf-8")

    if args.json:
        print(json.dumps(report, indent=2))
    else:
        print("\n=== E2E Summary ===")
        print(f"Binary   : {resolved_bin}")
        print(f"Python   : {platform.python_version()}")
        print(f"Duration : {total_duration:.2f}s")
        print(f"Counts   : total={total} passed={passed} failed={failed} errored={errored} skipped={skipped}")
        print("\nBy Tier:")
        for t_key, b in by_tier.items():
            print(
                f"  Tier {t_key}: total={b['total']} passed={b['passed']} "
                f"failed={b['failed']} errored={b['errored']} skipped={b['skipped']}"
            )
        print("\nBy Milestone:")
        for m_key, b in by_milestone.items():
            print(
                f"  {m_key:11s}: total={b['total']} passed={b['passed']} "
                f"failed={b['failed']} errored={b['errored']} skipped={b['skipped']}"
            )
        if hygiene_errors:
            print("\nHygiene Errors:")
            for he in hygiene_errors:
                print(f"  - {he}")
        if not args.verbose and (failed > 0 or errored > 0):
            print("\nFailed/Errored Tests:")
            for r in result.records:
                if r["status"] in ("FAIL", "ERROR"):
                    first_line = r["detail"].strip().splitlines()[-1] if r["detail"].strip() else ""
                    print(f"  [{r['status']}] {r['test_id']} ({r['milestone']}): {first_line[:160]}")
        print(f"\nOverall  : {overall_status} (exit_code={exit_code})")

    return exit_code


if __name__ == "__main__":
    raise SystemExit(main())
