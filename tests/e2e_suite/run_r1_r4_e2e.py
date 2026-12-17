#!/usr/bin/env python3
"""Standalone fail-closed opaque-box E2E test runner for R1-R4 (tests/e2e_suite/).

Fail-closed offline contract (AGENTS.md Rule 3):
  Exits 0 ONLY when total > 0, failed == 0, errored == 0, skipped == 0,
  and repository cleanliness invariants hold.

Modes:
  - Default: discover and run `test_tier*_r*.py` in `tests/e2e_suite/`.
  - --self-test: verify `r1_r4_harness.py` shims/mocks/receipts + AST stdlib check across `*r*.py`.
  - --live: run gated live probes (R1 container daemon, R2 BrowserStack/SDKs, R3 HF trending API)
            and emit honest structured receipts (`pass` vs `blocked_by_environment` vs `fail`).
"""

from __future__ import annotations

import argparse
import base64
import fnmatch
import hashlib
import io
import json
import os
import platform
import shutil
import sys
import types
import unittest
import urllib.error
import urllib.request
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

import time  # noqa: E402

from tests.e2e_suite.r1_r4_harness import (  # noqa: E402
    ALL_BROWSERSTACK_RECEIPT_KINDS,
    ALL_OS_FAMILIES,
    CANONICAL_27_UI_WIDGETS,
    VALID_R1_R4_REQS,
    FakeContainerRuntimeBin,
    IsolatedEnv,
    MockBrowserStackServer,
    MockCanaryOpenAIServer,
    MockHuggingFaceServer,
    assert_frozen_boot_fg_intact,
    assert_no_repo_teamwork_dir,
    check_python_stdlib_only_ast,
    get_r1_r4_meta,
    make_browserstack_receipt,
    make_minimal_gguf_v3,
    probe_live_browserstack_env,
    probe_live_container_runtime,
    probe_live_hf_network,
    probe_live_mobile_sdks,
    reset_binary_cache,
    resolve_selfware_bin,
    run_shell_script,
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


def _matches_patterns(meta: Dict[str, Any], patterns: Sequence[str]) -> bool:
    if not patterns:
        return True
    haystacks = [
        meta["test_id"].lower(),
        meta["name"].lower(),
        meta["method"].lower(),
        meta["area"].lower(),
        meta["req"].lower(),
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

    def _record(self, test: unittest.TestCase, status: str, detail: str = "") -> None:
        dt = time.monotonic() - self._start_times.get(test.id(), time.monotonic())
        meta = get_r1_r4_meta(test)
        rec = {
            "test_id": meta["test_id"],
            "name": meta["name"],
            "method": meta["method"],
            "tier": meta["tier"],
            "req": meta["req"],
            "reqs": list(meta["reqs"]),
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
            req_str = meta["req"] or meta["milestone"]
            self.stream.write(
                f"[{status:6s}] {meta['test_id']} (T{meta['tier']} {req_str} {feat_str}) "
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
        val = rec.get(key)
        labels = val if isinstance(val, (list, tuple)) else [val]
        for raw_label in labels:
            label = str(raw_label) if raw_label else "UNSET"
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


def _write_report(path: Optional[Path], payload: Dict[str, Any]) -> None:
    if path is None:
        return
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(json.dumps(payload, indent=2) + "\n", encoding="utf-8")


# ---------------------------------------------------------------------------
# --self-test: Harness Shims, Mock Servers, Receipt Builders & AST Compliance
# ---------------------------------------------------------------------------


def _http_json(
    url: str,
    *,
    method: str = "GET",
    body: Optional[Dict[str, Any]] = None,
    headers: Optional[Dict[str, str]] = None,
) -> Tuple[int, Any]:
    data = json.dumps(body).encode("utf-8") if body is not None else None
    req_headers = dict(headers or {})
    if data is not None:
        req_headers.setdefault("Content-Type", "application/json")
    req = urllib.request.Request(url, data=data, headers=req_headers, method=method)
    try:
        with urllib.request.urlopen(req, timeout=5.0) as resp:
            raw = resp.read().decode("utf-8")
            return int(getattr(resp, "status", 200)), json.loads(raw) if raw else None
    except urllib.error.HTTPError as exc:
        raw = exc.read().decode("utf-8", errors="replace")
        try:
            parsed = json.loads(raw)
        except Exception:
            parsed = raw
        return int(exc.code), parsed


def _run_self_tests(*, verbose: bool = False) -> Tuple[List[Dict[str, Any]], List[str]]:
    checks: List[Dict[str, Any]] = []
    hygiene_errors: List[str] = []

    def _run_check(name: str, fn: Any) -> None:
        t0 = time.monotonic()
        try:
            detail = fn()
            dt = round(time.monotonic() - t0, 4)
            checks.append({"check": name, "status": "PASS", "duration_s": dt, "detail": detail or "ok"})
            if verbose:
                print(f"[PASS  ] self-test/{name} ({dt:.2f}s)")
        except Exception as exc:
            dt = round(time.monotonic() - t0, 4)
            checks.append({"check": name, "status": "FAIL", "duration_s": dt, "detail": repr(exc)})
            if verbose:
                print(f"[FAIL  ] self-test/{name} ({dt:.2f}s): {exc}")

    def _chk_ast_stdlib() -> str:
        targets: Set[Path] = {
            SUITE_DIR / "harness.py",
            SUITE_DIR / "r1_r4_harness.py",
            SUITE_DIR / "run_r1_r4_e2e.py",
        }
        for p in sorted(SUITE_DIR.glob("*r*.py")):
            targets.add(p)
        violations: List[str] = []
        for fp in sorted(targets):
            violations.extend(check_python_stdlib_only_ast(fp))
        if violations:
            raise AssertionError("AST stdlib violations:\n" + "\n".join(violations))
        return f"checked {len(targets)} file(s)"

    def _chk_27_widgets() -> str:
        if len(CANONICAL_27_UI_WIDGETS) != 27:
            raise AssertionError(f"expected 27 widgets, got {len(CANONICAL_27_UI_WIDGETS)}")
        if len(set(CANONICAL_27_UI_WIDGETS)) != 27:
            raise AssertionError("duplicate widgets in CANONICAL_27_UI_WIDGETS")
        for req_w in ("SuggestionChips", "KanbanBoard", "FlashcardDeck"):
            if req_w not in CANONICAL_27_UI_WIDGETS:
                raise AssertionError(f"missing {req_w} from CANONICAL_27_UI_WIDGETS")
        if "Grid" in CANONICAL_27_UI_WIDGETS:
            raise AssertionError("stale widget 'Grid' must not appear in CANONICAL_27_UI_WIDGETS")
        return "27 canonical widgets verified"

    def _chk_fake_container_runtime() -> str:
        with IsolatedEnv("self_test_rt") as env:
            with FakeContainerRuntimeBin(present_bins=("podman", "podman-compose"), root_dir=env.root) as rt:
                rt.set_command_result("podman", "build", exit_code=0, stdout="built podman")
                probe_env = rt.env_overrides()
                # Confirm `docker` is hidden even if installed on host
                path_val = str(probe_env["PATH"])
                if shutil.which("docker", path=path_val) is not None:
                    raise AssertionError("docker should be hidden from PATH when omitted from present_bins")
                if shutil.which("podman", path=path_val) is None:
                    raise AssertionError("podman shim missing from PATH")

                receipt_dir = env.workdir / "receipts"
                receipt_dir.mkdir(parents=True, exist_ok=True)
                script = env.workdir / "test_rt.sh"
                script.write_text(
                    "#!/usr/bin/env bash\n"
                    "set -euo pipefail\n"
                    "podman info >/dev/null\n"
                    "podman compose version >/dev/null\n"
                    f"podman run --rm --userns=keep-id -v \"{receipt_dir}:/receipts:Z\" img --json-out /receipts/alpine-3.21.json\n",
                    encoding="utf-8",
                )
                run_shell_script(script, [], env=env, extra_env=probe_env).assert_ok()
                inv = rt.read_invocations("podman")
                if len(inv) != 3:
                    raise AssertionError(f"expected 3 podman invocations, got {len(inv)}")
                run_rec = inv[2]
                if not run_rec["has_selinux_z"] or not run_rec["has_userns_keep_id"]:
                    raise AssertionError(f"expected :Z and --userns=keep-id flags recorded: {run_rec}")
                receipt_fp = receipt_dir / "alpine-3.21.json"
                if not receipt_fp.is_file():
                    raise AssertionError("expected fake podman run to emit OS matrix receipt")
                rec_json = json.loads(receipt_fp.read_text(encoding="utf-8"))
                if rec_json["binary_linkage"]["libc_family"] != "musl":
                    raise AssertionError(f"unexpected receipt payload: {rec_json}")

                rt.set_command_result("podman", "info", exit_code=1, stderr="daemon stopped")
                fail_res = run_shell_script(
                    script,
                    [],
                    env=env,
                    extra_env=probe_env,
                )
                if fail_res.returncode == 0:
                    raise AssertionError("expected failing podman info to return non-zero")

                # Verify env-sanitizer resilience: strip all FAKE_CONTAINER_* vars
                rt.set_command_result("podman", "info", exit_code=0, stdout="podman sanitized ok")
                rt.clear_invocations()
                stripped_env = {
                    "PATH": path_val,
                    "FAKE_CONTAINER_SPEC_FILE": None,
                    "FAKE_CONTAINER_LOG_FILE": None,
                    "FAKE_CONTAINER_BIN_DIR": None,
                }
                san_res = run_shell_script(script, [], env=env, extra_env=stripped_env)
                san_res.assert_ok("shim failed when FAKE_CONTAINER_* env vars stripped")
                san_inv = rt.read_invocations("podman")
                if len(san_inv) != 3:
                    raise AssertionError(
                        f"expected 3 podman invocations with FAKE_CONTAINER_* stripped, got {len(san_inv)}"
                    )
        return "FakeContainerRuntimeBin shims, hiding, env-sanitizer resilience, flags, receipts & failure injection ok"

    def _chk_mock_hf() -> str:
        with MockHuggingFaceServer() as hf:
            code, models = _http_json(f"{hf.base_url}/api/models?sort=trendingScore&search=functiongemma")
            if code != 200 or not isinstance(models, list) or len(models) != 1:
                raise AssertionError(f"unexpected HF search response: {code} {models}")
            repo = models[0]["id"]
            fname = models[0]["siblings"][0]["rfilename"]
            expected_sha = models[0]["siblings"][0]["lfs"]["sha256"]

            with urllib.request.urlopen(f"{hf.base_url}/{repo}/resolve/main/{fname}", timeout=5.0) as resp:
                raw_gguf = resp.read()
            if hashlib.sha256(raw_gguf).hexdigest() != expected_sha:
                raise AssertionError("GGUF SHA-256 mismatch on clean download")

            hf.set_failure_mode("corrupt_sha")
            with urllib.request.urlopen(f"{hf.base_url}/{repo}/resolve/main/{fname}", timeout=5.0) as resp:
                bad_gguf = resp.read()
            if hashlib.sha256(bad_gguf).hexdigest() == expected_sha:
                raise AssertionError("corrupt_sha mode failed to perturb downloaded bytes")

            hf.set_failure_mode("http_500")
            err_code, _ = _http_json(f"{hf.base_url}/api/models?sort=trendingScore")
            if err_code != 500:
                raise AssertionError(f"expected HTTP 500, got {err_code}")
        return "MockHuggingFaceServer trending search, GGUF SHA-256, corrupt & 500 injection ok"

    def _chk_mock_canary() -> str:
        with MockCanaryOpenAIServer(mode="valid_tool_call") as srv:
            hc, hbody = _http_json(srv.health_url)
            if hc != 200 or hbody.get("status") != "ok":
                raise AssertionError(f"unexpected /health response: {hc} {hbody}")
            mc, mbody = _http_json(f"{srv.endpoint_v1}/models")
            if mc != 200 or not mbody.get("data"):
                raise AssertionError(f"unexpected /v1/models response: {mc} {mbody}")
            cc, cbody = _http_json(
                f"{srv.endpoint_v1}/chat/completions",
                method="POST",
                body={"model": srv.model_id, "messages": [{"role": "user", "content": "hi"}]},
            )
            if cc != 200 or not cbody["choices"][0]["message"].get("tool_calls"):
                raise AssertionError(f"expected valid tool call, got {cc} {cbody}")

            srv.set_mode("malformed_tool_call")
            _, bad_body = _http_json(
                f"{srv.endpoint_v1}/chat/completions",
                method="POST",
                body={"model": srv.model_id, "messages": [{"role": "user", "content": "hi"}]},
            )
            bad_args = bad_body["choices"][0]["message"]["tool_calls"][0]["function"]["arguments"]
            try:
                json.loads(bad_args)
                raise AssertionError("expected malformed_tool_call to produce invalid JSON arguments")
            except json.JSONDecodeError:
                pass

            srv.set_mode("http_503")
            ec, _ = _http_json(
                f"{srv.endpoint_v1}/chat/completions",
                method="POST",
                body={"model": srv.model_id, "messages": [{"role": "user", "content": "hi"}]},
            )
            if ec != 503:
                raise AssertionError(f"expected HTTP 503, got {ec}")
        return "MockCanaryOpenAIServer health, models, tool-call, malformed & 503 modes ok"

    def _chk_mock_browserstack() -> str:
        expected_pillars = {
            "mobile_web": "web_automate",
            "desktop_web": "web_automate",
            "app_automate": "app_automate",
            "accessibility": "accessibility",
            "percy": "percy",
            "load_test": "load_test",
            "test_management": "test_management",
        }
        for kind in ALL_BROWSERSTACK_RECEIPT_KINDS:
            for os_fam in ALL_OS_FAMILIES:
                rec = make_browserstack_receipt(kind, os_fam)
                if not rec["verified_live"] or rec["status"] != "passed":
                    raise AssertionError(f"invalid valid-receipt for {kind}/{os_fam}: {rec}")
                if rec.get("pillar") != expected_pillars[kind]:
                    raise AssertionError(f"unexpected pillar for {kind}/{os_fam}: {rec}")
                if int(rec.get("probed_at_ms") or 0) <= 0:
                    raise AssertionError(f"probed_at_ms must be > 0 for {kind}/{os_fam}: {rec}")
                if os_fam == "Linux" and rec.get("provenance") != "local_container":
                    raise AssertionError(f"Linux receipt must declare local_container provenance: {rec}")
                if kind == "app_automate" and not rec.get("peripheral_inventory", {}).get("verified_live"):
                    raise AssertionError(f"app_automate peripheral_inventory.verified_live must be True: {rec}")
        bad_missing = make_browserstack_receipt("mobile_web", "iOS", valid=False, defect="missing_session_id")
        if bad_missing["session_id"] or bad_missing["verified_live"]:
            raise AssertionError(f"expected missing_session_id defect: {bad_missing}")
        bad_hal = make_browserstack_receipt("app_automate", "Android", valid=False, defect="incomplete_hal")
        if len(bad_hal["peripheral_inventory"]["interfaces"]) != 11:
            raise AssertionError("expected incomplete_hal to drop 1 interface (11 remaining)")
        unverified_web = make_browserstack_receipt("mobile_web", "iOS", defect="unverified_live")
        if unverified_web["verified_live"] is not False:
            raise AssertionError(f"expected unverified_live mobile_web verified_live=False: {unverified_web}")
        unverified_app = make_browserstack_receipt("app_automate", "Android", defect="unverified_live")
        if (
            unverified_app["verified_live"] is not False
            or unverified_app["peripheral_inventory"]["verified_live"] is not False
            or unverified_app["peripheral_inventory"]["ram_measured"] is not False
        ):
            raise AssertionError(f"expected unverified_live app_automate flags False: {unverified_app}")

        with MockBrowserStackServer(require_auth=True, expected_user="u", expected_key="secret123") as bs:
            unauth_code, _ = _http_json(f"{bs.base_url}/app-automate/plan.json")
            if unauth_code != 401:
                raise AssertionError(f"expected 401 without auth, got {unauth_code}")
            tok = base64.b64encode(b"u:secret123").decode("ascii")
            hdrs = {"Authorization": f"Basic {tok}"}
            ok_code, plan = _http_json(f"{bs.base_url}/app-automate/plan.json", headers=hdrs)
            if ok_code != 200 or "parallel_sessions_max_allowed" not in plan:
                raise AssertionError(f"expected 200 plan.json, got {ok_code} {plan}")
            for ep in ("/percy/builds", "/accessibility/scans", "/load/runs", "/test-management/runs"):
                pc, _ = _http_json(f"{bs.base_url}{ep}", method="POST", body={"test": True}, headers=hdrs)
                if pc not in (200, 201):
                    raise AssertionError(f"expected 200/201 for {ep}, got {pc}")
            for req in bs.requests:
                if "secret123" in json.dumps(req):
                    raise AssertionError("MockBrowserStackServer leaked Authorization secret into request log")
        return "MockBrowserStackServer 4-pillar API, 7x5 receipt matrix & secret redaction ok"

    def _chk_env_probes() -> str:
        # Ensure missing creds returns blocked_by_environment and echoes zero secrets
        saved_u = os.environ.pop("BROWSERSTACK_USERNAME", None)
        saved_k = os.environ.pop("BROWSERSTACK_ACCESS_KEY", None)
        try:
            bs_probe = probe_live_browserstack_env(verify_live_api=False)
            if bs_probe["status"] != "blocked_by_environment":
                raise AssertionError(f"expected blocked_by_environment when creds unset: {bs_probe}")
        finally:
            if saved_u is not None:
                os.environ["BROWSERSTACK_USERNAME"] = saved_u
            if saved_k is not None:
                os.environ["BROWSERSTACK_ACCESS_KEY"] = saved_k
        for p in (probe_live_container_runtime(), probe_live_mobile_sdks()):
            if p["status"] not in ("ready", "blocked_by_environment"):
                raise AssertionError(f"unexpected probe status: {p}")
        return "Honest live probe receipts verified"

    def _chk_meta_and_gguf() -> str:
        with IsolatedEnv("self_test_gguf") as env:
            gp = make_minimal_gguf_v3(env.workdir / "tiny.gguf", architecture="gemma3")
            if not gp.is_file() or gp.read_bytes()[:4] != b"GGUF":
                raise AssertionError("make_minimal_gguf_v3 produced invalid header")
        return "make_minimal_gguf_v3 & IsolatedEnv ok"

    for name, fn in (
        ("ast_stdlib_only", _chk_ast_stdlib),
        ("canonical_27_widgets", _chk_27_widgets),
        ("fake_container_runtime", _chk_fake_container_runtime),
        ("mock_huggingface_server", _chk_mock_hf),
        ("mock_canary_openai_server", _chk_mock_canary),
        ("mock_browserstack_and_receipts", _chk_mock_browserstack),
        ("honest_env_probes", _chk_env_probes),
        ("gguf_and_isolated_env", _chk_meta_and_gguf),
    ):
        _run_check(name, fn)

    for chk in (assert_no_repo_teamwork_dir, assert_frozen_boot_fg_intact):
        try:
            chk()
        except AssertionError as exc:
            hygiene_errors.append(str(exc))

    return checks, hygiene_errors


# ---------------------------------------------------------------------------
# --live: Honest Gated Live Environment Probes (R1, R2, R3)
# ---------------------------------------------------------------------------


def _run_live_probes(selected_reqs: Set[str], *, verbose: bool = False) -> Tuple[List[Dict[str, Any]], List[str]]:
    probes_to_run: List[Tuple[str, Any]] = []
    if not selected_reqs or "R1" in selected_reqs:
        probes_to_run.append(("R1", probe_live_container_runtime))
    if not selected_reqs or "R2" in selected_reqs:
        probes_to_run.append(("R2", lambda: probe_live_browserstack_env(verify_live_api=True)))
        probes_to_run.append(("R2", probe_live_mobile_sdks))
    if not selected_reqs or "R3" in selected_reqs:
        probes_to_run.append(("R3", probe_live_hf_network))

    receipts: List[Dict[str, Any]] = []
    for req_tag, fn in probes_to_run:
        t0 = time.monotonic()
        try:
            res = fn()
            dt = round(time.monotonic() - t0, 4)
            raw_status = res.get("status", "blocked_by_environment")
            mapped_status = "pass" if raw_status == "ready" else (
                "blocked_by_environment" if raw_status == "blocked_by_environment" else "fail"
            )
            rec = {
                "probe": res.get("probe", "unknown"),
                "req": res.get("req", req_tag),
                "status": mapped_status,
                "reason": res.get("reason", ""),
                "details": res.get("details", {}),
                "checked_at_utc": res.get("checked_at_utc", ""),
                "duration_s": dt,
            }
        except Exception as exc:
            dt = round(time.monotonic() - t0, 4)
            rec = {
                "probe": getattr(fn, "__name__", "unknown"),
                "req": req_tag,
                "status": "fail",
                "reason": repr(exc),
                "details": {},
                "checked_at_utc": "",
                "duration_s": dt,
            }
        receipts.append(rec)
        if verbose:
            print(f"[{rec['status']:22s}] {rec['req']} {rec['probe']} ({rec['duration_s']:.2f}s) - {rec['reason']}")

    hygiene_errors: List[str] = []
    for chk in (assert_no_repo_teamwork_dir, assert_frozen_boot_fg_intact):
        try:
            chk()
        except AssertionError as exc:
            hygiene_errors.append(str(exc))

    return receipts, hygiene_errors


# ---------------------------------------------------------------------------
# CLI Argument Parser & Entrypoint
# ---------------------------------------------------------------------------


def build_arg_parser() -> argparse.ArgumentParser:
    p = argparse.ArgumentParser(
        description="Standalone fail-closed opaque-box R1-R4 E2E test runner for selfware"
    )
    p.add_argument("--bin", dest="bin_path", default=None, help="Path to selfware binary (sets SELFWARE_BIN)")
    p.add_argument("--tier", action="append", default=None, help="Filter tiers (1, 2, 3, 4, or all)")
    p.add_argument("--req", action="append", default=None, help="Filter requirements (R1, R2, R3, R4)")
    p.add_argument("-k", "--pattern", action="append", default=None, help="Filter test id/name/req pattern")
    p.add_argument("--json", action="store_true", help="Emit structured JSON report to stdout")
    p.add_argument("--report", type=Path, default=None, help="Write structured JSON report to PATH")
    p.add_argument("--list", action="store_true", help="List matching tests without executing")
    p.add_argument("-x", "--fail-fast", action="store_true", help="Stop on first failure/error")
    p.add_argument("-v", "--verbose", action="store_true", help="Verbose per-test output")
    p.add_argument("--timeout", type=float, default=None, help="Override default subprocess timeout in seconds")
    p.add_argument(
        "--self-test",
        action="store_true",
        help="Run internal self-tests of r1_r4_harness.py shims/mocks and AST stdlib compliance",
    )
    p.add_argument(
        "--live",
        action="store_true",
        help="Run gated live environment probes (R1 runtime, R2 BrowserStack/SDKs, R3 HF) with honest blocker receipts",
    )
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
                val = int(t)
            except ValueError:
                parser.error(f"invalid --tier value {t!r}: expected 1..4 or 'all'")
                return 2
            if val not in (1, 2, 3, 4):
                parser.error(f"invalid --tier value {t!r}: expected 1..4 or 'all'")
            selected_tiers.add(val)

    raw_reqs = {r.upper() for r in _parse_multi_values(args.req)}
    selected_reqs: Set[str] = set()
    if raw_reqs and "ALL" not in raw_reqs:
        for r in raw_reqs:
            if r not in VALID_R1_R4_REQS:
                parser.error(f"invalid --req value {r!r}: expected R1, R2, R3, or R4")
            selected_reqs.add(r)

    if args.self_test:
        t0 = time.monotonic()
        checks, hygiene_errors = _run_self_tests(verbose=args.verbose and not args.json)
        dt = round(time.monotonic() - t0, 4)
        total = len(checks)
        passed = sum(1 for c in checks if c["status"] == "PASS")
        failed = sum(1 for c in checks if c["status"] == "FAIL")
        errored = len(hygiene_errors)
        exit_code = 0 if (total > 0 and failed == 0 and errored == 0) else 1
        report: Dict[str, Any] = {
            "mode": "self_test",
            "overall_status": "PASS" if exit_code == 0 else "FAIL",
            "exit_code": exit_code,
            "python_version": platform.python_version(),
            "duration_s": dt,
            "counts": {
                "total": total,
                "passed": passed,
                "failed": failed,
                "errored": errored,
                "skipped": 0,
            },
            "hygiene_errors": hygiene_errors,
            "checks": checks,
        }
        _write_report(args.report, report)
        if args.json:
            print(json.dumps(report, indent=2))
        else:
            print("\n=== R1-R4 Harness Self-Test Summary ===")
            print(f"Python   : {platform.python_version()}")
            print(f"Duration : {dt:.2f}s")
            print(f"Counts   : total={total} passed={passed} failed={failed} errored={errored}")
            if hygiene_errors:
                for he in hygiene_errors:
                    print(f"  [HYGIENE] {he}")
            print(f"Overall  : {report['overall_status']} (exit_code={exit_code})")
        return exit_code

    if args.live:
        t0 = time.monotonic()
        receipts, hygiene_errors = _run_live_probes(selected_reqs, verbose=args.verbose and not args.json)
        dt = round(time.monotonic() - t0, 4)
        total = len(receipts)
        passed = sum(1 for r in receipts if r["status"] == "pass")
        blocked = sum(1 for r in receipts if r["status"] == "blocked_by_environment")
        failed = sum(1 for r in receipts if r["status"] == "fail") + len(hygiene_errors)
        exit_code = 0 if (total > 0 and failed == 0 and blocked == 0) else 1
        if failed > 0:
            overall = "FAIL"
        elif blocked > 0:
            overall = "BLOCKED_BY_ENVIRONMENT"
        else:
            overall = "PASS"
        report = {
            "mode": "live_probes",
            "overall_status": overall,
            "exit_code": exit_code,
            "python_version": platform.python_version(),
            "duration_s": dt,
            "counts": {
                "total": total,
                "passed": passed,
                "blocked_by_environment": blocked,
                "failed": failed,
            },
            "hygiene_errors": hygiene_errors,
            "receipts": receipts,
        }
        _write_report(args.report, report)
        if args.json:
            print(json.dumps(report, indent=2))
        else:
            print("\n=== R1-R4 Live Environment Probe Summary ===")
            print(f"Python   : {platform.python_version()}")
            print(f"Duration : {dt:.2f}s")
            print(f"Counts   : total={total} passed={passed} blocked_by_environment={blocked} failed={failed}")
            for rec in receipts:
                print(f"  [{rec['status']}] {rec['req']} {rec['probe']}: {rec['reason']}")
            print(f"Overall  : {overall} (exit_code={exit_code})")
        return exit_code

    patterns = list(args.pattern or [])
    loader = unittest.TestLoader()
    discovered = loader.discover(
        start_dir=str(SUITE_DIR),
        pattern="test_tier*_r[1-4]_*.py",
        top_level_dir=str(REPO_ROOT),
    )
    all_cases = list(_iter_test_cases(discovered))

    selected_cases: List[unittest.TestCase] = []
    for case in all_cases:
        meta = get_r1_r4_meta(case)
        if selected_tiers and meta["tier"] not in selected_tiers:
            continue
        if selected_reqs and not (selected_reqs & {r.upper() for r in meta["reqs"]}):
            continue
        if not _matches_patterns(meta, patterns):
            continue
        selected_cases.append(case)

    if args.list:
        listed = [
            {
                "test_id": m["test_id"],
                "tier": m["tier"],
                "req": m["req"],
                "reqs": list(m["reqs"]),
                "features": list(m["features"]),
                "area": m["area"],
                "name": m["name"],
                "method": m["method"],
            }
            for m in (get_r1_r4_meta(c) for c in selected_cases)
        ]
        if args.json:
            payload = {"total": len(listed), "tests": listed}
            print(json.dumps(payload, indent=2))
        else:
            for item in listed:
                print(
                    f"{item['test_id']:10s}  T{item['tier']}  {item['req']:11s}  "
                    f"{','.join(item['features']):10s}  {item['method']}"
                )
            print(f"\nTotal listed: {len(listed)}")
        return 0 if listed else 1

    try:
        resolved_bin = str(resolve_selfware_bin())
    except RuntimeError as exc:
        err_report = {
            "mode": "offline_suite",
            "overall_status": "ERROR",
            "exit_code": 1,
            "error": str(exc),
            "counts": {"total": 0, "passed": 0, "failed": 0, "errored": 1, "skipped": 0},
        }
        _write_report(args.report, err_report)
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
    result = _StructuredResult(
        failfast=args.fail_fast,
        verbose=args.verbose and not args.json,
        stream=text_stream,
    )

    t0 = time.monotonic()
    suite.run(result)
    total_duration = time.monotonic() - t0

    hygiene_errors = []
    for chk in (assert_no_repo_teamwork_dir, assert_frozen_boot_fg_intact):
        try:
            chk()
        except AssertionError as exc:
            hygiene_errors.append(str(exc))

    # Enforce AST stdlib-only check on all R1-R4 suite files in offline run
    for fp in sorted(SUITE_DIR.glob("test_tier*_r[1-4]_*.py")):
        ast_violations = check_python_stdlib_only_ast(fp)
        hygiene_errors.extend(ast_violations)

    total = len(result.records)
    passed = sum(1 for r in result.records if r["status"] == "PASS")
    failed = sum(1 for r in result.records if r["status"] == "FAIL")
    errored = sum(1 for r in result.records if r["status"] == "ERROR") + len(hygiene_errors)
    skipped = sum(1 for r in result.records if r["status"] == "SKIP")

    exit_code = 0 if (total > 0 and failed == 0 and errored == 0 and skipped == 0) else 1
    overall_status = "PASS" if exit_code == 0 else "FAIL"

    by_tier = _summarize_buckets(result.records, "tier")
    by_req = _summarize_buckets(result.records, "reqs")
    by_feature = _summarize_buckets(result.records, "features")

    report = {
        "mode": "offline_suite",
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
        "by_req": by_req,
        "by_feature": by_feature,
        "hygiene_errors": hygiene_errors,
        "results": result.records,
    }

    _write_report(args.report, report)

    if args.json:
        print(json.dumps(report, indent=2))
    else:
        print("\n=== R1-R4 E2E Summary ===")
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
        print("\nBy Requirement:")
        for r_key, b in by_req.items():
            print(
                f"  {r_key:11s}: total={b['total']} passed={b['passed']} "
                f"failed={b['failed']} errored={b['errored']} skipped={b['skipped']}"
            )
        if hygiene_errors:
            print("\nHygiene/AST Errors:")
            for he in hygiene_errors:
                print(f"  - {he}")
        if not args.verbose and (failed > 0 or errored > 0):
            print("\nFailed/Errored Tests:")
            for r in result.records:
                if r["status"] in ("FAIL", "ERROR"):
                    first_line = r["detail"].strip().splitlines()[-1] if r["detail"].strip() else ""
                    print(f"  [{r['status']}] {r['test_id']} ({r['req']}): {first_line[:160]}")
        print(f"\nOverall  : {overall_status} (exit_code={exit_code})")

    return exit_code


if __name__ == "__main__":
    raise SystemExit(main())
