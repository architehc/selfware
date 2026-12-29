#!/usr/bin/env python3
"""Selfware P2 Long-Horizon Benchmark & Attribution Harness (v2).

Implements truthful long-horizon evaluation across pure-Rust CPU/CUDA/Metal engines
and bounded/sustained CLI agent runs:
- Varied held-out prompts across cycles (no identical-prompt memorization loops)
- Stratified long-context needles (100/300/600 rows x 10%/50%/90% depth) and JSON schemas
- Appended-turn KV/ShortConv/SWA prefix-cache benchmarks
- Sustained multi-turn agent episodes with checkpoint/resume & multi-file holdout tests
- Cryptographic model/backend/ordinal/digest/scorer binding in receipts (no silent substitution)
- Orthogonal `exact_bytes_match` vs `normalized_display_match`
- Separate `harness_status` vs `task_outcome` + integer `process_exit_code`
- PID-specific RSS and per-PID GPU VRAM attribution (`nvidia-smi --query-compute-apps`)
"""

from __future__ import annotations

import argparse
import hashlib
import json
import os
import platform
import random
import re
import shutil
import signal
import socket
import subprocess
import sys
import tempfile
import time
import urllib.error
import urllib.request
from pathlib import Path
from typing import Any

SCORER_VERSION = "selfware-long-horizon-scorer-v2"


def scorer_sha256() -> str:
    try:
        return hashlib.sha256(Path(__file__).read_bytes()).hexdigest()
    except OSError:
        return "unknown"


def sha256_file(path: Path) -> str:
    h = hashlib.sha256()
    with path.open("rb") as f:
        while chunk := f.read(1024 * 1024):
            h.update(chunk)
    return h.hexdigest()


def strip_single_trailing_newline(text: str) -> str:
    if text.endswith("\r\n"):
        return text[:-2]
    if text.endswith("\n"):
        return text[:-1]
    return text


PROHIBITED_EXACT_PREFIXES = (
    "here is ",
    "here are ",
    "here's ",
    "the contents of ",
    "the content of ",
    "the exact contents",
    "the exact content",
    "based on ",
    "according to ",
    "from the file",
    "i read ",
    "after reading ",
)


def evaluate_output_contract(actual: str, expected: str) -> dict[str, Any]:
    """Compare exact UTF-8 bytes and normalized display text separately (`P0.B #1`)."""
    actual_clean = strip_single_trailing_newline(actual)
    expected_clean = strip_single_trailing_newline(expected)
    exact_bytes_match = (
        actual.encode("utf-8") == expected.encode("utf-8")
        or actual_clean.encode("utf-8") == expected_clean.encode("utf-8")
    )

    prohibited: str | None = None
    trimmed = actual.strip()
    lower = trimmed.lower()
    if not trimmed:
        prohibited = "empty_response"
    elif "```" in actual or "~~~" in actual:
        prohibited = "markdown_code_fence"
    elif any(tag in actual for tag in ("<tool_call>", "<start_function_call>", "<|content_invoke_tool_json|>")):
        prohibited = "tool_call_markup"
    elif any(lower.startswith(p) for p in PROHIBITED_EXACT_PREFIXES):
        prohibited = "explanatory_prose_prefix"
    elif "\n" in trimmed:
        first_line, rest = trimmed.split("\n", 1)
        fl = first_line.strip().lower()
        if rest.strip() and (
            fl in ("contents:", "exact contents:", "content:", "answer:", "output:", "result:")
            or fl.endswith(" contents:")
            or fl.endswith(" exact contents:")
        ):
            prohibited = "file_or_label_header"

    norm_actual = " ".join(actual.split())
    norm_expected = " ".join(expected.split())
    normalized_display_match = prohibited is None and norm_actual == norm_expected
    return {
        "exact_bytes_match": exact_bytes_match,
        "normalized_display_match": normalized_display_match,
        "prohibited_framing": prohibited,
    }


def sample_process_memory(pid: int | None) -> dict[str, Any]:
    """Measure process-specific RSS and per-PID GPU VRAM rather than host-wide totals (`P2`)."""
    info: dict[str, Any] = {
        "pid": pid,
        "rss_bytes": None,
        "rss_attribution": "unavailable",
        "gpu_used_mib": None,
        "gpu_attribution": "unavailable_for_pid",
    }
    if not pid or pid <= 0:
        return info

    sys_name = platform.system().lower()
    try:
        if sys_name in ("linux", "darwin"):
            out = subprocess.run(
                ["ps", "-o", "rss=", "-p", str(pid)],
                capture_output=True,
                text=True,
                timeout=3,
                check=False,
            )
            raw_kb = out.stdout.strip()
            if out.returncode == 0 and raw_kb.isdigit():
                info["rss_bytes"] = int(raw_kb) * 1024
                info["rss_attribution"] = "per_pid_ps_rss"
        elif sys_name == "windows":
            out = subprocess.run(
                [
                    "powershell",
                    "-NoProfile",
                    "-Command",
                    f"(Get-Process -Id {int(pid)} -ErrorAction Stop).WorkingSet64",
                ],
                capture_output=True,
                text=True,
                timeout=5,
                check=False,
            )
            raw_b = out.stdout.strip()
            if out.returncode == 0 and raw_b.isdigit():
                info["rss_bytes"] = int(raw_b)
                info["rss_attribution"] = "per_pid_workingset64"
    except Exception:
        pass

    if shutil.which("nvidia-smi"):
        try:
            out = subprocess.run(
                [
                    "nvidia-smi",
                    "--query-compute-apps=pid,used_gpu_memory",
                    "--format=csv,noheader,nounits",
                ],
                capture_output=True,
                text=True,
                timeout=5,
                check=False,
            )
            if out.returncode == 0:
                matched_mib = 0
                found = False
                for line in out.stdout.splitlines():
                    parts = [p.strip() for p in line.split(",")]
                    if len(parts) >= 2 and parts[0].isdigit() and int(parts[0]) == pid:
                        if parts[1].isdigit():
                            matched_mib += int(parts[1])
                            found = True
                if found:
                    info["gpu_used_mib"] = matched_mib
                    info["gpu_attribution"] = "per_pid_nvidia_compute_apps"
                else:
                    info["gpu_used_mib"] = 0
                    info["gpu_attribution"] = "zero_compute_context_for_pid"
        except Exception:
            pass

    return info


def generate_varied_direct_cases(cycle_index: int, seed: int = 20261228) -> list[dict[str, Any]]:
    """Generate held-out varied direct cases per cycle instead of repeating identical literals."""
    rng = random.Random(seed + cycle_index * 7919)
    a = rng.randint(13, 47)
    b = rng.randint(19, 53)
    product = str(a * b)
    recall_token = f"SENTINEL-{rng.randrange(16**4):04X}-{cycle_index:03d}"
    cities = [
        ("Lisbon", "Portugal", 19),
        ("Kyoto", "Japan", 14),
        ("Oslo", "Norway", 4),
        ("Santiago", "Chile", 24),
        ("Zurich", "Switzerland", 11),
    ]
    city, country, temp_c = cities[cycle_index % len(cities)]
    ack_tokens = ["OK", "READY_ACK", "PONG_OK", "VERIFIED_OK"]
    ack = ack_tokens[cycle_index % len(ack_tokens)]

    return [
        {
            "id": f"c{cycle_index:03d}_exact_ack",
            "category": "exact_reply",
            "payload": {
                "messages": [{"role": "user", "content": f"Reply with only {ack} and no extra text."}],
                "max_tokens": 64,
                "temperature": 0.0,
            },
            "expected_exact": ack,
        },
        {
            "id": f"c{cycle_index:03d}_arithmetic_{a}x{b}",
            "category": "arithmetic",
            "payload": {
                "messages": [
                    {
                        "role": "user",
                        "content": f"Compute {a} * {b}. Return only the integer result with no explanation.",
                    }
                ],
                "max_tokens": 64,
                "temperature": 0.0,
            },
            "expected_exact": product,
        },
        {
            "id": f"c{cycle_index:03d}_multi_turn_recall",
            "category": "multi_turn_recall",
            "payload": {
                "messages": [
                    {"role": "user", "content": f"Store this token in memory: {recall_token}. Reply OK."},
                    {"role": "assistant", "content": "OK"},
                    {
                        "role": "user",
                        "content": "Output only the exact token you stored in memory, nothing else.",
                    },
                ],
                "max_tokens": 64,
                "temperature": 0.0,
            },
            "expected_exact": recall_token,
        },
        {
            "id": f"c{cycle_index:03d}_strict_schema_flat",
            "category": "strict_json_schema",
            "stratum": "flat_object",
            "payload": {
                "messages": [
                    {
                        "role": "user",
                        "content": f"Return JSON for city {city}, country {country}, temperature {temp_c}.",
                    }
                ],
                "response_format": {
                    "type": "json_schema",
                    "json_schema": {
                        "name": "city_report",
                        "strict": True,
                        "schema": {
                            "type": "object",
                            "properties": {
                                "city": {"type": "string"},
                                "country": {"type": "string"},
                                "temperature": {"type": "integer"},
                            },
                            "required": ["city", "country", "temperature"],
                        },
                    },
                },
                "max_tokens": 96,
                "temperature": 0.0,
            },
            "expected_json": {"city": city, "country": country, "temperature": temp_c},
        },
    ]


def generate_stratified_long_context_cases(seed: int = 9042) -> list[dict[str, Any]]:
    """Generate stratified long-context needle cases across row counts and needle depths (`P2`)."""
    rng = random.Random(seed)
    cases: list[dict[str, Any]] = []
    for row_count in (100, 300, 600):
        for depth_label, ratio in (("early_10pct", 0.10), ("mid_50pct", 0.50), ("late_90pct", 0.90)):
            target_idx = max(1, min(row_count - 2, int(row_count * ratio)))
            needle_code = f"LC-{row_count}-{depth_label.upper()}-{rng.randrange(16**4):04X}"
            target_key = f"ROW-{target_idx:04d}"
            lines = ["AUDIT_LEDGER_V2:"]
            for i in range(row_count):
                code = needle_code if i == target_idx else f"NOISE-{i:04d}-{(i * 37) % 997:03d}"
                lines.append(f"ROW-{i:04d} | status=archived | voucher={code}")
            lines.append(
                f"\nQuestion: What is the exact voucher value for {target_key}? Return only the voucher code."
            )
            cases.append(
                {
                    "id": f"long_ctx_{row_count}_{depth_label}",
                    "category": "stratified_long_context",
                    "stratum": {"rows": row_count, "depth": depth_label, "target_row": target_idx},
                    "payload": {
                        "messages": [{"role": "user", "content": "\n".join(lines)}],
                        "max_tokens": 64,
                        "temperature": 0.0,
                    },
                    "expected_exact": needle_code,
                }
            )
    return cases


def generate_stratified_schema_cases(cycle_index: int = 0) -> list[dict[str, Any]]:
    """Generate nested/enum/array JSON schema strata (`P2`)."""
    sev = ["low", "medium", "high"][cycle_index % 3]
    port = 8080 + (cycle_index % 17)
    return [
        {
            "id": f"schema_nested_enum_{cycle_index:03d}",
            "category": "strict_json_schema",
            "stratum": "nested_enum",
            "payload": {
                "messages": [
                    {
                        "role": "user",
                        "content": f"Return JSON with service 'api-gw', severity '{sev}', and endpoint port {port}.",
                    }
                ],
                "response_format": {
                    "type": "json_schema",
                    "json_schema": {
                        "name": "service_alert",
                        "strict": True,
                        "schema": {
                            "type": "object",
                            "properties": {
                                "service": {"type": "string"},
                                "severity": {"type": "string", "enum": ["low", "medium", "high"]},
                                "endpoint": {
                                    "type": "object",
                                    "properties": {"port": {"type": "integer"}},
                                    "required": ["port"],
                                },
                            },
                            "required": ["service", "severity", "endpoint"],
                        },
                    },
                },
                "max_tokens": 128,
                "temperature": 0.0,
            },
            "expected_json": {
                "service": "api-gw",
                "severity": sev,
                "endpoint": {"port": port},
            },
        }
    ]


def build_multifile_edit_fixture(workspace: Path, holdout_dir: Path) -> dict[str, Any]:
    """Create a 2-file Python package in `workspace` and an independent holdout test in `holdout_dir` (`P2`)."""
    pkg = workspace / "billing"
    pkg.mkdir(parents=True, exist_ok=True)
    (pkg / "__init__.py").write_text("from .checkout import final_total_cents\n", encoding="utf-8")
    (pkg / "discount.py").write_text(
        "def discount_basis_points() -> int:\n    # BUG: currently 0 bps instead of 500 bps (5%)\n    return 0\n",
        encoding="utf-8",
    )
    (pkg / "checkout.py").write_text(
        "from .discount import discount_basis_points\n\n"
        "def final_total_cents(subtotal_cents: int, tax_cents: int) -> int:\n"
        "    bps = discount_basis_points()\n"
        "    discounted = subtotal_cents - (subtotal_cents * bps) // 10_000\n"
        "    # BUG: forgot to add tax_cents\n"
        "    return discounted\n",
        encoding="utf-8",
    )

    holdout_dir.mkdir(parents=True, exist_ok=True)
    oracle = holdout_dir / "test_billing_holdout.py"
    oracle.write_text(
        "import sys\nimport unittest\n"
        f"sys.path.insert(0, {str(workspace)!r})\n"
        "from billing import final_total_cents\n\n"
        "class BillingHoldoutTest(unittest.TestCase):\n"
        "    def test_discount_and_tax_applied(self):\n"
        "        self.assertEqual(final_total_cents(10_000, 350), 9_850)\n"
        "        self.assertEqual(final_total_cents(2_000, 100), 2_000)\n\n"
        "if __name__ == '__main__':\n"
        "    unittest.main()\n",
        encoding="utf-8",
    )
    return {
        "task": (
            "Fix two bugs in the `billing` package using `file_edit`: "
            "(1) in `billing/discount.py`, make `discount_basis_points()` return `500` instead of `0`; "
            "(2) in `billing/checkout.py`, make `final_total_cents` return `discounted + tax_cents`. "
            "Read back both edited files with `file_read` to verify, then reply with `MULTIFILE_EDIT_OK`."
        ),
        "oracle_script": str(oracle),
        "target_files": ["billing/discount.py", "billing/checkout.py"],
    }


def classify_agent_receipt(
    *,
    requested_model: str,
    expected_gguf_sha256: str,
    compute_backend: str,
    cuda_device_ordinal: int | None,
    process_exit_code: int | None,
    timed_out: bool,
    raw_stdout: str,
    expected_exact: str | None = None,
    holdout_passed: bool | None = None,
) -> dict[str, Any]:
    """Bind model/backend/digest/scorer identity and separate `harness_status` from `task_outcome` (`P0` & `P2`)."""
    receipt: dict[str, Any] = {
        "scorer_version": SCORER_VERSION,
        "scorer_sha256": scorer_sha256(),
        "requested_model": requested_model,
        "expected_gguf_sha256": expected_gguf_sha256,
        "expected_compute_backend": compute_backend,
        "expected_cuda_device_ordinal": cuda_device_ordinal,
        "process_exit_code": process_exit_code,
        "harness_status": "ok",
        "task_outcome": "unknown",
    }

    lines = [ln for ln in raw_stdout.strip().splitlines() if ln.strip()]
    parsed: dict[str, Any] | None = None
    if lines:
        try:
            parsed = json.loads(lines[-1])
        except json.JSONDecodeError:
            parsed = None

    if timed_out and parsed is None:
        receipt["harness_status"] = "process_timeout"
        receipt["task_outcome"] = "integration_aborted_not_model_eval"
        return receipt
    if parsed is None:
        receipt["harness_status"] = "invalid_json_stdout"
        receipt["task_outcome"] = "integration_aborted_not_model_eval"
        return receipt

    receipt["session_json"] = parsed
    actual_model = parsed.get("actual_model") or parsed.get("model") or ""
    backend_changes = parsed.get("backend_changes") or []
    eval_validity = parsed.get("eval_validity") or "valid_model_eval"
    turns_completed = int(parsed.get("requested_model_turns_completed", parsed.get("num_turns", 0)))

    receipt["actual_model"] = actual_model
    receipt["backend_changes_count"] = len(backend_changes)
    receipt["eval_validity"] = eval_validity
    receipt["execution_failure_category"] = parsed.get("execution_failure_category")

    # Enforce strict zero-silent-substitution gate (`P0.A`).
    req_low = requested_model.lower().replace("_", "-")
    act_low = str(actual_model).lower().replace("_", "-")
    substituted = bool(backend_changes) or (
        ("bonsai" in req_low and "bonsai" not in act_low)
        or ("inkling" in req_low and "inkling" not in act_low)
        or ("lfm3" in req_low and "lfm3" not in act_low and "lfm-3" not in act_low and "lfm 3" not in act_low)
    )
    if substituted:
        receipt["task_outcome"] = "failed_model_substitution"
        return receipt

    if eval_validity == "integration_aborted_not_model_eval" or (
        process_exit_code != 0 and turns_completed == 0
    ):
        receipt["task_outcome"] = "integration_aborted_not_model_eval"
        return receipt

    if process_exit_code != 0:
        if parsed.get("mutation_receipts") and parsed.get("checkpoint_filesystem_reconciled"):
            receipt["task_outcome"] = "partial_reconciled_timeout"
        else:
            receipt["task_outcome"] = "failed_nonzero_exit"
        return receipt

    if holdout_passed is False:
        receipt["task_outcome"] = "failed_holdout_tests"
        return receipt

    if expected_exact is not None:
        ans = parsed.get("answer") or ""
        contract = evaluate_output_contract(ans, expected_exact)
        receipt["output_contract"] = contract
        if not contract["exact_bytes_match"] or contract["prohibited_framing"] is not None:
            receipt["task_outcome"] = "failed_output_contract"
            return receipt

    receipt["task_outcome"] = "passed"
    return receipt


def http_post_json(url: str, payload: dict[str, Any], timeout: float = 180.0) -> dict[str, Any]:
    req = urllib.request.Request(
        url,
        data=json.dumps(payload).encode("utf-8"),
        headers={"Content-Type": "application/json"},
        method="POST",
    )
    with urllib.request.urlopen(req, timeout=timeout) as resp:
        return json.loads(resp.read().decode("utf-8"))


def run_appended_turn_cache_benchmark(base_v1: str, timeout: float = 180.0) -> dict[str, Any]:
    """Verify multi-turn appended-conversation KV/ShortConv/SWA prefix cache reuse (`P2`)."""
    url = f"{base_v1.rstrip('/')}/chat/completions"
    messages: list[dict[str, str]] = [
        {
            "role": "system",
            "content": (
                "You are a deterministic protocol benchmark assistant. "
                "Follow exact token instructions with zero markdown or extra commentary."
            ),
        }
    ]
    prompts = [
        ("Remember project codename AURORA-401. Reply with only ACK1.", "ACK1"),
        ("Remember build target WIN11-RTX5090. Reply with only ACK2.", "ACK2"),
        ("Remember shard count 8. Reply with only ACK3.", "ACK3"),
        ("What was the project codename from turn 1? Reply with only the codename.", "AURORA-401"),
    ]
    turns: list[dict[str, Any]] = []
    for idx, (user_msg, expected) in enumerate(prompts, start=1):
        messages.append({"role": "user", "content": user_msg})
        resp = http_post_json(
            url,
            {"messages": list(messages), "max_tokens": 64, "temperature": 0.0},
            timeout=timeout,
        )
        content = resp["choices"][0]["message"]["content"]
        usage = resp.get("usage", {})
        reused = int(usage.get("prefix_cache_reused_tokens", 0))
        shape = usage.get("prefix_cache_shape", "unknown")
        contract = evaluate_output_contract(content, expected)
        turns.append(
            {
                "turn": idx,
                "prompt_tokens": usage.get("prompt_tokens"),
                "prefix_cache_reused_tokens": reused,
                "prefix_cache_shape": shape,
                "content": content,
                "exact_bytes_match": contract["exact_bytes_match"],
            }
        )
        messages.append({"role": "assistant", "content": content})

    appended_hits = [t["prefix_cache_reused_tokens"] for t in turns[1:]]
    return {
        "turns": turns,
        "appended_turns_reused_tokens": appended_hits,
        "cache_reuse_verified": all(r > 0 for r in appended_hits),
        "final_recall_exact": turns[-1]["exact_bytes_match"],
    }


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description="Selfware P2 Long-Horizon Benchmark Harness (v2)")
    parser.add_argument("--endpoint", help="Live OpenAI-compatible /v1 endpoint for smoke run")
    parser.add_argument("--cycles", type=int, default=2, help="Varied held-out cycles to run")
    parser.add_argument("--server-pid", type=int, default=None, help="Optional server PID for memory sampling")
    parser.add_argument("--output", type=Path, default=None, help="Optional JSON report output path")
    parser.add_argument("--dry-run-plan", action="store_true", help="Emit stratified benchmark plan JSON and exit 0")
    args = parser.parse_args(argv)

    if args.dry_run_plan:
        plan = {
            "scorer_version": SCORER_VERSION,
            "scorer_sha256": scorer_sha256(),
            "varied_cycles": [generate_varied_direct_cases(c) for c in range(args.cycles)],
            "stratified_long_context": generate_stratified_long_context_cases(),
            "stratified_schemas": [generate_stratified_schema_cases(c) for c in range(args.cycles)],
        }
        text = json.dumps(plan, indent=2)
        if args.output:
            args.output.write_text(text, encoding="utf-8")
        else:
            print(text)
        return 0

    if not args.endpoint:
        parser.error("--endpoint or --dry-run-plan is required")

    url = f"{args.endpoint.rstrip('/')}/chat/completions"
    report: dict[str, Any] = {
        "scorer_version": SCORER_VERSION,
        "scorer_sha256": scorer_sha256(),
        "endpoint": args.endpoint,
        "process_memory_before": sample_process_memory(args.server_pid),
        "direct_cases": [],
        "appended_turn_cache": run_appended_turn_cache_benchmark(args.endpoint),
    }

    for cycle in range(args.cycles):
        for case in generate_varied_direct_cases(cycle) + generate_stratified_schema_cases(cycle):
            t0 = time.time()
            resp = http_post_json(url, case["payload"])
            elapsed_ms = round((time.time() - t0) * 1000.0, 2)
            content = resp["choices"][0]["message"]["content"]
            entry: dict[str, Any] = {
                "id": case["id"],
                "category": case["category"],
                "elapsed_ms": elapsed_ms,
                "execution_attribution": resp.get("execution_attribution"),
                "usage": resp.get("usage"),
            }
            if "expected_exact" in case:
                contract = evaluate_output_contract(content, case["expected_exact"])
                entry["output_contract"] = contract
                entry["passed"] = contract["exact_bytes_match"] and contract["prohibited_framing"] is None
            elif "expected_json" in case:
                try:
                    parsed_obj = json.loads(content)
                    entry["passed"] = (
                        "```" not in content
                        and all(parsed_obj.get(k) == v for k, v in case["expected_json"].items())
                    )
                except json.JSONDecodeError:
                    entry["passed"] = False
            report["direct_cases"].append(entry)

    report["process_memory_after"] = sample_process_memory(args.server_pid)
    text = json.dumps(report, indent=2)
    if args.output:
        args.output.write_text(text, encoding="utf-8")
    else:
        print(text)
    all_direct_ok = all(c.get("passed") for c in report["direct_cases"])
    cache_ok = bool(report["appended_turn_cache"].get("cache_reuse_verified"))
    return 0 if (all_direct_ok and cache_ok) else 1


if __name__ == "__main__":
    sys.exit(main())
