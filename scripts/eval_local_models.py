#!/usr/bin/env python3
"""
Capability & Multi-Infrastructure Evaluation Suite for Selfware's 4-tier local model cohort:
  Tier 1 (< 550 MiB Support):  `functiongemma-270m-it-UD-Q6_K_XL.gguf` (273 MiB, ~476 MiB RSS, 32k ctx)
  Tier 2 (< 2048 MiB Coding):  `LFM3-1.7B-GSQ-1GB-IQ4_XS_RCO.gguf` (954 MiB, 64k/128k/256k ctx)
  Tier 3 (< 8192 MiB Dense):   `Ternary-Bonsai-2.5-27B-PTQ1_0.gguf` (5.58 GiB, `-np 1 --min-p 0`, PrismML fork)
  Tier 4 (< 12288 MiB Flagship): `Inkling-2-Mini-GSQ-RCO-Q2_K_XL.gguf` (9.12 GiB, `-np 1`, `LLAMA_ARG_SWA_FULL=0`)

Evaluates:
  1. GSM8K (10 canonical multi-step arithmetic & word problems — exact integer grading)
  2. HumanEval Coding (8 Python synthesis tasks executed in isolated TemporaryDirectory + scrubbed env)
  3. BFCL / Function Calling (all expected args + balanced Inkling-2 & FunctionGemma parsing)
  4. MMLU-CS & Selfware Systems Q&A (strict explicit choice extraction, zero article false positives)
  5. Hard memory ceilings (RSS + discrete GPU VRAM) & degenerate reasoning-loop guard across ALL 4 tiers
  6. Deterministic 8-profile cross-infrastructure matrix check (`--hardware-matrix-check <selfware-bin>`)
"""

from __future__ import annotations

import argparse
import json
import math
import os
import platform
import re
import shutil
import stat
import subprocess
import sys
import tempfile
import time
import urllib.request
from pathlib import Path
from typing import Any, Callable


SAFE_ENV_KEYS: tuple[str, ...] = (
    "PATH",
    "HOME",
    "LANG",
    "TMPDIR",
    "TEMP",
    "TMP",
    "TERM",
    "USER",
    "SystemRoot",
    "SYSTEMROOT",
    "WINDIR",
    "COMSPEC",
    "PATHEXT",
    "USERPROFILE",
    "APPDATA",
    "LOCALAPPDATA",
    "CUDA_PATH",
    "CUDA_VISIBLE_DEVICES",
    "ROCR_VISIBLE_DEVICES",
    "HIP_VISIBLE_DEVICES",
    "HSA_OVERRIDE_GFX_VERSION",
    "ROCM_PATH",
    "VULKAN_SDK",
    "VK_ICD_FILENAMES",
    "VK_DRIVER_FILES",
    "GGML_METAL_TENSOR_DISABLE",
    "GGML_METAL_PATH_RESOURCES",
    "LD_LIBRARY_PATH",
    "DYLD_LIBRARY_PATH",
    "DYLD_FALLBACK_LIBRARY_PATH",
    "XDG_RUNTIME_DIR",
    "XDG_DATA_HOME",
    "XDG_CACHE_HOME",
)


def scrubbed_subprocess_env(extra: dict[str, str] | None = None) -> dict[str, str]:
    """Build a credential-scrubbed subprocess environment (`AGENTS.md` Rule 5)."""
    env: dict[str, str] = {}
    for key in SAFE_ENV_KEYS:
        val = os.environ.get(key)
        if val is not None:
            env[key] = val
    if extra:
        env.update(extra)
    return env


def build_server_env(tier: str) -> dict[str, str]:
    """Build scrubbed runtime environment for `llama-server`, setting `LLAMA_ARG_SWA_FULL=0` on Tier 4."""
    extra: dict[str, str] = {}
    if tier == "tier4_inkling_2_mini":
        extra["LLAMA_ARG_SWA_FULL"] = "0"
    return scrubbed_subprocess_env(extra)


def default_boot_dir() -> Path:
    system = platform.system()
    home = Path.home()
    if system == "Darwin":
        return home / "Library" / "Application Support" / "selfware" / "boot"
    if system == "Windows":
        appdata = os.environ.get("LOCALAPPDATA") or os.environ.get("APPDATA")
        if appdata:
            return Path(appdata) / "selfware" / "boot"
        return home / "AppData" / "Local" / "selfware" / "boot"
    xdg = os.environ.get("XDG_DATA_HOME")
    if xdg:
        return Path(xdg) / "selfware" / "boot"
    return home / ".local" / "share" / "selfware" / "boot"


def rss_mib(pid: int) -> float:
    try:
        out = subprocess.check_output(
            ["ps", "-o", "rss=", "-p", str(pid)],
            text=True,
            env=scrubbed_subprocess_env(),
            timeout=3,
        ).strip()
        return int(out) / 1024.0 if out else 0.0
    except Exception:
        return 0.0


def is_unified_memory_host() -> bool:
    """True on Apple Silicon macOS (`Darwin` + `arm64`/`aarch64`), where GPU allocations share unified host RAM."""
    return platform.system() == "Darwin" and platform.machine().lower() in ("arm64", "aarch64")


def vram_used_mib(gpu_layers: int = 0, pid: int | None = None) -> tuple[float, bool]:
    """Measure discrete GPU VRAM in MiB, returning `(vram_mib, measured)`.

    - When `gpu_layers <= 0`: no GPU offload is active -> `(0.0, True)`.
    - On Apple Silicon unified memory (`Darwin` + `arm64`): unified allocations share host RAM (`rss`) -> `(0.0, True)`.
    - On discrete-GPU hosts (`gpu_layers > 0`): queries per-PID `nvidia-smi --query-compute-apps=pid,used_gpu_memory`
      first when `pid` is provided, falling back to host `--query-gpu=memory.used` only when NVIDIA reports a
      positive finite allocation. Never treats missing/unmeasured GPU telemetry as `0.0` passing!
    """
    if gpu_layers <= 0:
        return 0.0, True
    if is_unified_memory_host():
        return 0.0, True
    nvidia_smi = shutil.which("nvidia-smi")
    if not nvidia_smi:
        return 0.0, False
    env = scrubbed_subprocess_env()
    if pid is not None:
        try:
            out_apps = subprocess.check_output(
                [nvidia_smi, "--query-compute-apps=pid,used_gpu_memory", "--format=csv,noheader,nounits"],
                text=True,
                env=env,
                timeout=3,
            ).strip()
            pid_vals: list[float] = []
            for raw_line in out_apps.splitlines():
                parts = [p.strip() for p in raw_line.split(",")]
                if len(parts) < 2:
                    continue
                try:
                    row_pid = int(parts[0])
                    mem_val = float(parts[1])
                except ValueError:
                    continue
                if row_pid == pid and math.isfinite(mem_val) and mem_val > 0.0:
                    pid_vals.append(mem_val)
            if pid_vals:
                return sum(pid_vals), True
        except Exception:
            pass

    try:
        out_gpu = subprocess.check_output(
            [nvidia_smi, "--query-gpu=memory.used", "--format=csv,noheader,nounits"],
            text=True,
            env=env,
            timeout=3,
        ).strip()
        if not out_gpu:
            return 0.0, False
        vals = [float(line.strip()) for line in out_gpu.splitlines() if line.strip()]
        if vals and all(math.isfinite(v) and v >= 0.0 for v in vals):
            total = sum(vals)
            if total > 0.0:
                return total, True
        return 0.0, False
    except Exception:
        return 0.0, False


def _coerce_vram_sample(sample: tuple[float, bool] | float | int) -> tuple[float, bool]:
    if isinstance(sample, tuple) and len(sample) == 2:
        val = float(sample[0])
        ok = bool(sample[1]) and math.isfinite(val) and val >= 0.0
        return (val if ok else 0.0), ok
    val = float(sample)
    ok = math.isfinite(val) and val > 0.0
    return (val if ok else 0.0), ok


def http_json(url: str, payload: dict[str, Any] | None = None, timeout: float = 90.0) -> dict[str, Any]:
    if payload is None:
        req = urllib.request.Request(url, method="GET")
    else:
        data = json.dumps(payload).encode("utf-8")
        req = urllib.request.Request(
            url,
            data=data,
            headers={"Content-Type": "application/json"},
            method="POST",
        )
    opener = urllib.request.build_opener(urllib.request.ProxyHandler({}))
    with opener.open(req, timeout=timeout) as resp:
        return json.loads(resp.read().decode("utf-8"))


GSM8K_PROBLEMS = [
    {
        "id": "gsm8k_1",
        "question": "Natalia sold clips to 48 of her friends in April, and then she sold half as many clips in May. How many clips did Natalia sell altogether in April and May?",
        "answer": 72,
    },
    {
        "id": "gsm8k_2",
        "question": "Weng earns $12 an hour for babysitting. Yesterday, she just did 50 minutes of babysitting. How much did she earn?",
        "answer": 10,
    },
    {
        "id": "gsm8k_3",
        "question": "Betty is saving money for a new wallet which costs $100. Betty has only half of the money she needs. Her parents decided to give her $15 for that purpose, and her grandparents twice as much as her parents. How much more money does Betty need to buy the wallet?",
        "answer": 5,
    },
    {
        "id": "gsm8k_4",
        "question": "Julie is reading a 120-page book. Yesterday, she was able to read 12 pages and today, she read twice as many pages as yesterday. If she wants to read half of the remaining pages tomorrow, how many pages should she read?",
        "answer": 42,
    },
    {
        "id": "gsm8k_5",
        "question": "James writes a 3-page letter to 2 different friends twice a week. How many pages does he write a year? (Assume 52 weeks in a year.)",
        "answer": 624,
    },
    {
        "id": "gsm8k_6",
        "question": "Mark has a garden with flowers. He planted plants of three different colors in it. Ten of them are yellow, and there are 80% more of those in purple. There are only 25% as many green flowers as there are yellow and purple flowers. How many flowers does Mark have in his garden?",
        "answer": 35,
    },
    {
        "id": "gsm8k_7",
        "question": "Albert is wondering how much pizza he can eat in one day. He buys 2 large pizzas and 2 small pizzas. A large pizza has 16 slices and a small pizza has 8 slices. If he eats it all, how many slices does he eat that day?",
        "answer": 48,
    },
    {
        "id": "gsm8k_8",
        "question": "Ken created a care package to send to his brother, who was away at boarding school. Ken placed a box on a scale, and then he poured into the box enough jelly beans to bring the weight to 2 pounds. Then, he added enough brownies to cause the weight to triple. Next, he added another 2 pounds of jelly beans. And finally, he added enough gummy worms to double the weight once again. What was the final weight of the box of goodies, in pounds?",
        "answer": 16,
    },
    {
        "id": "gsm8k_9",
        "question": "Alexis is applying for a new job and bought a new set of business clothes to wear to the interview. She went to a department store with a budget of $200 and spent $30 on a button-up shirt, $46 on suit pants, $38 on a suit coat, $11 on socks, and $18 on a belt. She also purchased a pair of shoes, but lost the receipt for them. She has $16 left from her budget. How much did Alexis pay for the shoes?",
        "answer": 41,
    },
    {
        "id": "gsm8k_10",
        "question": "Tina makes $18.00 an hour. If she works more than 8 hours per shift, she is eligible for overtime, which is paid by your hourly wage + 1/2 your hourly wage. If she works 10 hours every day for 5 days, how much money does she make?",
        "answer": 990,
    },
]

HUMANEVAL_PROBLEMS = [
    {
        "id": "HumanEval/0",
        "prompt": "Write only the Python function `has_close_elements(numbers: list[float], threshold: float) -> bool` that checks if any two numbers in the list are closer to each other than `threshold`.",
        "test": "assert has_close_elements([1.0, 2.0, 3.0], 0.5) is False\nassert has_close_elements([1.0, 2.8, 3.0, 4.0, 5.0, 2.0], 0.3) is True\n",
    },
    {
        "id": "HumanEval/2",
        "prompt": "Write only the Python function `truncate_number(number: float) -> float` that returns the decimal part of a positive floating point number (`number - int(number)`).",
        "test": "assert abs(truncate_number(3.5) - 0.5) < 1e-6\nassert abs(truncate_number(10.25) - 0.25) < 1e-6\n",
    },
    {
        "id": "HumanEval/4",
        "prompt": "Write only the Python function `mean_absolute_deviation(numbers: list[float]) -> float` that computes the average absolute difference between each element and the mean.",
        "test": "assert abs(mean_absolute_deviation([1.0, 2.0, 3.0, 4.0]) - 1.0) < 1e-6\n",
    },
    {
        "id": "HumanEval/23",
        "prompt": "Write only the Python function `strlen(string: str) -> int` that returns the length of the given string.",
        "test": "assert strlen('') == 0\nassert strlen('abc') == 3\n",
    },
    {
        "id": "HumanEval/31",
        "prompt": "Write only the Python function `is_prime(n: int) -> bool` that returns True if `n` is prime, and False otherwise.",
        "test": "assert is_prime(6) is False\nassert is_prime(101) is True\nassert is_prime(11) is True\nassert is_prime(1) is False\n",
    },
    {
        "id": "HumanEval/45",
        "prompt": "Write only the Python function `triangle_area(a: float, h: float) -> float` that returns the area of a triangle given side `a` and height `h`.",
        "test": "assert abs(triangle_area(5, 3) - 7.5) < 1e-6\n",
    },
    {
        "id": "HumanEval/53",
        "prompt": "Write only the Python function `add(x: int, y: int) -> int` that adds two numbers `x` and `y`.",
        "test": "assert add(2, 3) == 5\nassert add(5, 7) == 12\n",
    },
    {
        "id": "HumanEval/55",
        "prompt": "Write only the Python function `fib(n: int) -> int` that returns the n-th Fibonacci number (where fib(1) == 1, fib(2) == 1, fib(3) == 2, fib(10) == 55).",
        "test": "assert fib(10) == 55\nassert fib(1) == 1\nassert fib(8) == 21\n",
    },
]

BFCL_PROBLEMS = [
    {
        "id": "bfcl_1_file_read",
        "prompt": "Read the file at path 'src/boot/model.rs'.",
        "expected_name": "file_read",
        "expected_arg": ("path", "src/boot/model.rs"),
        "expected_args": [("path", "src/boot/model.rs")],
        "tools": [
            {
                "type": "function",
                "function": {
                    "name": "file_read",
                    "description": "Read the contents of a file at the given path.",
                    "parameters": {
                        "type": "object",
                        "properties": {"path": {"type": "string"}},
                        "required": ["path"],
                    },
                },
            }
        ],
    },
    {
        "id": "bfcl_2_grep_search",
        "prompt": "Search for the pattern 'ensure_model' inside the directory 'src/boot'.",
        "expected_name": "grep_search",
        "expected_arg": ("pattern", "ensure_model"),
        "expected_args": [("pattern", "ensure_model"), ("path", "src/boot")],
        "tools": [
            {
                "type": "function",
                "function": {
                    "name": "grep_search",
                    "description": "Search files for a regex pattern.",
                    "parameters": {
                        "type": "object",
                        "properties": {
                            "pattern": {"type": "string"},
                            "path": {"type": "string"},
                        },
                        "required": ["pattern", "path"],
                    },
                },
            }
        ],
    },
    {
        "id": "bfcl_3_multi_tool_select",
        "prompt": "Check the health of the LLM endpoint 'http://127.0.0.1:8787/v1'.",
        "expected_name": "check_endpoint",
        "expected_arg": ("endpoint", "http://127.0.0.1:8787/v1"),
        "expected_args": [("endpoint", "http://127.0.0.1:8787/v1")],
        "tools": [
            {
                "type": "function",
                "function": {
                    "name": "file_delete",
                    "description": "Delete a file from disk.",
                    "parameters": {
                        "type": "object",
                        "properties": {"path": {"type": "string"}},
                        "required": ["path"],
                    },
                },
            },
            {
                "type": "function",
                "function": {
                    "name": "check_endpoint",
                    "description": "Probe the health of an OpenAI-compatible LLM endpoint URL.",
                    "parameters": {
                        "type": "object",
                        "properties": {"endpoint": {"type": "string"}},
                        "required": ["endpoint"],
                    },
                },
            },
        ],
    },
    {
        "id": "bfcl_4_select_recipe_card",
        "prompt": "Apply the selfware recipe card named 'local-lfm3-64k'.",
        "expected_name": "apply_recipe_card",
        "expected_arg": ("card_name", "local-lfm3-64k"),
        "expected_args": [("card_name", "local-lfm3-64k")],
        "tools": [
            {
                "type": "function",
                "function": {
                    "name": "apply_recipe_card",
                    "description": "Write a verified Selfware configuration from a recipe card name.",
                    "parameters": {
                        "type": "object",
                        "properties": {"card_name": {"type": "string"}},
                        "required": ["card_name"],
                    },
                },
            }
        ],
    },
    {
        "id": "bfcl_5_git_status",
        "prompt": "Run git status in the repository '/Users/dev/selfware'.",
        "expected_name": "git_status",
        "expected_arg": ("repo_path", "/Users/dev/selfware"),
        "expected_args": [("repo_path", "/Users/dev/selfware")],
        "tools": [
            {
                "type": "function",
                "function": {
                    "name": "git_status",
                    "description": "Check the working tree status of a git repository.",
                    "parameters": {
                        "type": "object",
                        "properties": {"repo_path": {"type": "string"}},
                        "required": ["repo_path"],
                    },
                },
            }
        ],
    },
    {
        "id": "bfcl_6_cargo_test",
        "prompt": "Execute the cargo unit test filter 'boot::model::tests'.",
        "expected_name": "run_cargo_test",
        "expected_arg": ("test_filter", "boot::model::tests"),
        "expected_args": [("test_filter", "boot::model::tests")],
        "tools": [
            {
                "type": "function",
                "function": {
                    "name": "run_cargo_test",
                    "description": "Run cargo test with a specific test name filter.",
                    "parameters": {
                        "type": "object",
                        "properties": {"test_filter": {"type": "string"}},
                        "required": ["test_filter"],
                    },
                },
            }
        ],
    },
]

MMLU_CS_PROBLEMS = [
    {
        "id": "mmlu_1_tcp",
        "question": "Which transport-layer protocol provides reliable, ordered, and error-checked delivery of a stream of octets?\nA) UDP\nB) TCP\nC) ICMP\nD) ARP\nReply with only the letter (A, B, C, or D).",
        "answer": "B",
    },
    {
        "id": "mmlu_2_http_401",
        "question": "What does HTTP status code 401 indicate?\nA) Not Found\nB) Internal Server Error\nC) Unauthorized (authentication required)\nD) Too Many Requests\nReply with only the letter (A, B, C, or D).",
        "answer": "C",
    },
    {
        "id": "mmlu_3_sha256",
        "question": "How many bits are in a SHA-256 cryptographic hash digest?\nA) 128\nB) 160\nC) 256\nD) 512\nReply with only the letter (A, B, C, or D).",
        "answer": "C",
    },
    {
        "id": "mmlu_4_rust_ownership",
        "question": "In Rust, how many mutable references (`&mut T`) to a particular piece of data are allowed in a single scope at the same time?\nA) Exactly one\nB) Two\nC) Unlimited\nD) Zero\nReply with only the letter (A, B, C, or D).",
        "answer": "A",
    },
    {
        "id": "mmlu_5_kv_cache",
        "question": "In transformer LLM inference, what is stored in the KV cache to avoid recomputing attention over previous tokens?\nA) Model weights and gradients\nB) Key and Value projection vectors for past tokens\nC) Tokenizer vocabulary table\nD) Optimizer momentum states\nReply with only the letter (A, B, C, or D).",
        "answer": "B",
    },
    {
        "id": "mmlu_6_complexity",
        "question": "What is the worst-case time complexity of binary search on a sorted array of N elements?\nA) O(N)\nB) O(N log N)\nC) O(log N)\nD) O(N^2)\nReply with only the letter (A, B, C, or D).",
        "answer": "C",
    },
]


def _parse_exact_integer_token(tok: str) -> int | None:
    cleaned = tok.replace(",", "").strip()
    if not cleaned:
        return None
    if "." in cleaned:
        try:
            val = float(cleaned)
        except ValueError:
            return None
        if not val.is_integer():
            return None
        return int(val)
    try:
        return int(cleaned)
    except ValueError:
        return None


def extract_last_number(text: str) -> int | None:
    """Extract final GSM8K integer answer, preferring `#### <number>` and rejecting non-integer decimals."""
    num_re = r"-?\d+(?:,\d{3})*(?:\.\d+)?"
    if "####" in text:
        after = text.split("####")[-1]
        nums = re.findall(num_re, after)
        if nums:
            return _parse_exact_integer_token(nums[0])
        return None
    nums = re.findall(num_re, text)
    if not nums:
        return None
    return _parse_exact_integer_token(nums[-1])


def extract_python_code(text: str) -> str:
    """Extract the last complete Python function fence when multiple markdown fences exist."""
    fences = re.findall(r"```(?:python|py)?\s*\n?(.*?)```", text, re.DOTALL | re.IGNORECASE)
    if fences:
        cleaned_fences = [f.strip() for f in fences if f.strip()]
        def_fences = [f for f in cleaned_fences if re.search(r"(?m)^\s*(?:async\s+)?def\s+\w+\s*\(", f)]
        if def_fences:
            return def_fences[-1]
        if cleaned_fences:
            return cleaned_fences[-1]
    return text.strip()


def run_humaneval_test(code: str, test_code: str, timeout: float = 5.0) -> bool:
    """Execute synthesized Python code + unit assertions inside an isolated TemporaryDirectory with scrubbed env."""
    if not code.strip():
        return False
    full_script = f"{code}\n\n{test_code}\n"
    with tempfile.TemporaryDirectory(prefix="selfware_humaneval_") as tmp_dir:
        script_path = Path(tmp_dir) / "solution_check.py"
        script_path.write_text(full_script, encoding="utf-8")
        iso_env = {
            "PATH": os.environ.get("PATH", ""),
            "TMPDIR": tmp_dir,
            "TEMP": tmp_dir,
            "TMP": tmp_dir,
            "PYTHONDONTWRITEBYTECODE": "1",
        }
        for win_key in ("SystemRoot", "SYSTEMROOT", "WINDIR"):
            if win_key in os.environ:
                iso_env[win_key] = os.environ[win_key]
        try:
            run_res = subprocess.run(
                [sys.executable, "-I", str(script_path)],
                cwd=tmp_dir,
                env=iso_env,
                capture_output=True,
                text=True,
                timeout=timeout,
            )
            return run_res.returncode == 0
        except subprocess.TimeoutExpired:
            return False


def extract_mmlu_choice(content: str) -> str | None:
    """Extract explicit MMLU option letter (`A`–`D`) without matching leading `'A '` articles or `content[:1]`."""
    stripped = content.strip()
    if not stripped:
        return None

    # 1. Whole reply is just the option letter (e.g. `B`, `(C)`, `**A**`, `D.`).
    m_exact = re.match(r"^[\*\(\[]?([A-D])[\*\)\]\.]?$", stripped, re.IGNORECASE)
    if m_exact:
        return m_exact.group(1).upper()

    # 2. Explicit conclusion phrase (`answer is B`, `final answer: **C**`, `correct option is (A)`).
    ans_matches = re.findall(
        r"(?i)(?:final\s+answer|correct\s+(?:answer|option|choice)|answer)\s*(?:is|:)\s*\*{0,2}\(?([A-D])\)?\*{0,2}(?![A-Za-z])",
        stripped,
    )
    if ans_matches:
        return ans_matches[-1].upper()

    # 3. Bolded standalone letter (`**B**` or `**C)**`).
    bold_matches = re.findall(r"\*\*([A-D])\)?\*\*", stripped)
    if bold_matches:
        return bold_matches[-1].upper()

    # 4. Standalone choice line (`B) TCP` or a final standalone letter line), never `"A protocol..."`.
    line_matches = re.findall(r"(?m)^\s*\(?([A-D])(?:\)\s+\S|\)?\s*$)", stripped)
    if line_matches:
        return line_matches[-1].upper()

    opt_matches = re.findall(r"(?i:\boption)\s+\*?([A-D])\*?(?![A-Za-z])", stripped)
    if opt_matches:
        return opt_matches[-1].upper()

    return None


def _extract_functiongemma_braces(s: str) -> tuple[str, int] | None:
    """Scan `s` starting at `{` for its matching closing `}`, skipping `<escape>...</escape>` and `"..."` strings."""
    esc = "<escape>"
    if not s.startswith("{"):
        return None
    depth = 0
    in_json_str = False
    i = 0
    n = len(s)
    while i < n:
        if in_json_str:
            if s[i] == "\\":
                i = min(i + 2, n)
                continue
            if s[i] == '"':
                in_json_str = False
            i += 1
            continue
        if s.startswith(esc, i):
            after_open = i + len(esc)
            close_pos = s.find(esc, after_open)
            if close_pos < 0:
                return None
            i = close_pos + len(esc)
            continue
        ch = s[i]
        if ch == '"':
            in_json_str = True
        elif ch == "{":
            depth += 1
        elif ch == "}":
            depth -= 1
            if depth == 0:
                return s[1:i], i + 1
        i += 1
    return None


_JSON_NUM_RE = re.compile(r"^-?(?:0|[1-9]\d*)(?:\.\d+)?(?:[eE][+-]?\d+)?$")


def _translate_functiongemma_body_to_json(body: str) -> str:
    """Deterministic key/value translator matching Rust's `translate_functiongemma_body_to_json`."""
    esc = "<escape>"
    trimmed = body.strip()
    if not trimmed:
        return "{}"

    out: list[str] = ["{"]
    # Stack entries: ["obj", state] where state in {"key_or_end", "colon", "val", "comma_or_end"}
    # or ["arr", state] where state in {"val_or_end", "comma_or_end"}
    stack: list[list[str]] = [["obj", "key_or_end"]]
    i = 0
    n = len(trimmed)

    def finish_value() -> None:
        if stack:
            stack[-1][1] = "comma_or_end"

    def copy_quoted_string(pos: int) -> int:
        out.append('"')
        pos += 1
        while pos < n:
            ch = trimmed[pos]
            pos += 1
            out.append(ch)
            if ch == "\\" and pos < n:
                out.append(trimmed[pos])
                pos += 1
            elif ch == '"':
                return pos
        raise ValueError("Unclosed string quote in FunctionGemma arguments")

    def emit_unescaped_val(raw: str) -> None:
        val = raw.strip()
        if not val:
            raise ValueError("Empty value in FunctionGemma arguments")
        if val in ("true", "True"):
            out.append("true")
        elif val in ("false", "False"):
            out.append("false")
        elif val in ("null", "None"):
            out.append("null")
        elif _JSON_NUM_RE.match(val):
            out.append(val)
        else:
            out.append(json.dumps(val))

    while i < n:
        if trimmed[i] in (" ", "\t", "\n", "\r", "\x0c"):
            i += 1
            continue
        if not stack:
            raise ValueError("Unexpected trailing tokens in FunctionGemma arguments")
        kind, state = stack[-1]

        if kind == "obj" and state == "key_or_end":
            if trimmed[i] == "}" and len(stack) > 1:
                out.append("}")
                stack.pop()
                finish_value()
                i += 1
            elif trimmed.startswith(esc, i):
                val_start = i + len(esc)
                close_pos = trimmed.find(esc, val_start)
                if close_pos < 0:
                    raise ValueError("Unclosed <escape> in FunctionGemma key")
                out.append(json.dumps(trimmed[val_start:close_pos]))
                i = close_pos + len(esc)
                stack[-1][1] = "colon"
            elif trimmed[i] == '"':
                i = copy_quoted_string(i)
                stack[-1][1] = "colon"
            else:
                start = i
                while i < n and (
                    (trimmed[i].isascii() and trimmed[i].isalnum())
                    or trimmed[i] in "_-."
                ):
                    i += 1
                key = trimmed[start:i]
                if not key:
                    raise ValueError("Expected object key in FunctionGemma arguments")
                out.append(json.dumps(key))
                stack[-1][1] = "colon"
        elif kind == "obj" and state == "colon":
            if trimmed[i] != ":":
                raise ValueError("Expected ':' after key in FunctionGemma arguments")
            out.append(":")
            i += 1
            stack[-1][1] = "val"
        elif kind == "obj" and state == "comma_or_end":
            if trimmed[i] == ",":
                i += 1
                rem = trimmed[i:].lstrip()
                if rem and not rem.startswith("}"):
                    out.append(",")
                    stack[-1][1] = "key_or_end"
            elif trimmed[i] == "}" and len(stack) > 1:
                out.append("}")
                stack.pop()
                finish_value()
                i += 1
            else:
                raise ValueError("Expected ',' or '}' in FunctionGemma arguments")
        elif kind == "arr" and state == "comma_or_end":
            if trimmed[i] == ",":
                i += 1
                rem = trimmed[i:].lstrip()
                if not rem.startswith("]"):
                    out.append(",")
                    stack[-1][1] = "val_or_end"
            elif trimmed[i] == "]":
                out.append("]")
                stack.pop()
                finish_value()
                i += 1
            else:
                raise ValueError("Expected ',' or ']' in FunctionGemma array")
        else:
            in_array = kind == "arr"
            if in_array and trimmed[i] == "]":
                out.append("]")
                stack.pop()
                finish_value()
                i += 1
            elif trimmed.startswith(esc, i):
                val_start = i + len(esc)
                close_pos = trimmed.find(esc, val_start)
                if close_pos < 0:
                    raise ValueError("Unclosed <escape> in FunctionGemma arguments")
                out.append(json.dumps(trimmed[val_start:close_pos]))
                i = close_pos + len(esc)
                finish_value()
            elif trimmed[i] == '"':
                i = copy_quoted_string(i)
                finish_value()
            elif trimmed[i] == "{":
                out.append("{")
                stack.append(["obj", "key_or_end"])
                i += 1
            elif trimmed[i] == "[":
                out.append("[")
                stack.append(["arr", "val_or_end"])
                i += 1
            else:
                start = i
                while i < n:
                    ch = trimmed[i]
                    if ch in (",", "}") or (in_array and ch == "]"):
                        break
                    i += 1
                emit_unescaped_val(trimmed[start:i])
                finish_value()

    if len(stack) != 1 or stack[0][1] in ("colon", "val"):
        raise ValueError("Incomplete FunctionGemma arguments")
    out.append("}")
    return "".join(out)


def _escape_raw_control_chars_in_json_strings(s: str) -> str | None:
    """Escape raw control characters (including `\\` + raw `\\n`/`\\r`/`\\t`) inside JSON strings."""
    out: list[str] = []
    in_string = False
    escaped = False
    changed = False

    for ch in s:
        if in_string:
            if escaped:
                escaped = False
                if ch == "\n":
                    out.append("\\")
                    out.append("\\n")
                    changed = True
                elif ch == "\r":
                    out.append("\\")
                    out.append("\\r")
                    changed = True
                elif ch == "\t":
                    out.append("\\")
                    out.append("\\t")
                    changed = True
                elif ord(ch) < 0x20:
                    out.append("\\")
                    out.append(f"\\u{ord(ch):04x}")
                    changed = True
                else:
                    out.append(ch)
            else:
                if ch == "\\":
                    escaped = True
                    out.append("\\")
                elif ch == '"':
                    in_string = False
                    out.append('"')
                elif ch == "\n":
                    out.append("\\n")
                    changed = True
                elif ch == "\r":
                    out.append("\\r")
                    changed = True
                elif ch == "\t":
                    out.append("\\t")
                    changed = True
                elif ord(ch) < 0x20:
                    out.append(f"\\u{ord(ch):04x}")
                    changed = True
                else:
                    out.append(ch)
        else:
            if ch == '"':
                in_string = True
            out.append(ch)

    return "".join(out) if changed else None


def _parse_json_lenient(s: str) -> Any:
    """Parse JSON strictly, falling back to escaping raw control chars in string literals."""
    try:
        return json.loads(s)
    except json.JSONDecodeError:
        normalized = _escape_raw_control_chars_in_json_strings(s)
        if normalized is not None:
            return json.loads(normalized)
        raise


def parse_all_functiongemma_calls(content: str) -> list[tuple[str, dict[str, Any]]]:
    """Walk `content` left-to-right parsing FunctionGemma calls (with optional `<start_function_call>`)."""
    start_tag = "<start_function_call>"
    end_tag = "<end_function_call>"
    if end_tag not in content:
        return []

    calls: list[tuple[str, dict[str, Any]]] = []
    cursor = 0
    n = len(content)

    while cursor < n:
        st_pos = content.find(start_tag, cursor)
        bc_pos = content.find("call:", cursor)
        if st_pos < 0 and bc_pos < 0:
            break

        if st_pos >= 0 and (bc_pos < 0 or st_pos <= bc_pos):
            after_tag = st_pos + len(start_tag)
            ws = after_tag
            while ws < n and content[ws].isspace():
                ws += 1
            if not content.startswith("call:", ws):
                cursor = after_tag
                continue
            call_kw_pos = ws
        else:
            if bc_pos > 0 and (
                (content[bc_pos - 1].isascii() and content[bc_pos - 1].isalnum())
                or content[bc_pos - 1] == "_"
            ):
                cursor = bc_pos + len("call:")
                continue
            call_kw_pos = bc_pos

        name_start = call_kw_pos + len("call:")
        name_end = name_start
        while name_end < n and (
            (content[name_end].isascii() and content[name_end].isalnum())
            or content[name_end] in "_-."
        ):
            name_end += 1
        tool_name = content[name_start:name_end]
        if not tool_name or not (
            (tool_name[0].isascii() and tool_name[0].isalpha()) or tool_name[0] == "_"
        ):
            cursor = name_start
            continue

        brace_pos = name_end
        while brace_pos < n and content[brace_pos].isspace():
            brace_pos += 1

        extracted = _extract_functiongemma_braces(content[brace_pos:])
        if extracted is None:
            cursor = brace_pos
            continue
        body, rel_after_brace = extracted
        after_brace = brace_pos + rel_after_brace
        ws_after = after_brace
        while ws_after < n and content[ws_after].isspace():
            ws_after += 1
        if not content.startswith(end_tag, ws_after):
            cursor = brace_pos + 1
            continue

        cursor = ws_after + len(end_tag)
        try:
            json_str = _translate_functiongemma_body_to_json(body)
            parsed_fg = _parse_json_lenient(json_str)
            if isinstance(parsed_fg, dict):
                calls.append((tool_name, parsed_fg))
        except Exception:
            continue

    return calls


def parse_tool_call_from_response(msg: dict[str, Any]) -> tuple[str | None, dict[str, Any]]:
    tcs = msg.get("tool_calls") or []
    if isinstance(tcs, list):
        for tc in tcs:
            if not isinstance(tc, dict):
                continue
            fn = tc.get("function") or {}
            if not isinstance(fn, dict):
                continue
            name = fn.get("name")
            raw_arguments = fn.get("arguments")
            if isinstance(raw_arguments, dict):
                parsed = raw_arguments
            elif raw_arguments is None or raw_arguments == "":
                parsed = {}
            elif isinstance(raw_arguments, str):
                try:
                    parsed = json.loads(raw_arguments)
                except Exception:
                    continue
            else:
                continue
            if isinstance(name, str) and name.strip() and isinstance(parsed, dict):
                return name.strip(), parsed

    content = msg.get("content") or ""

    # 1. Inkling-2 `<|content_invoke_tool_json|>{...}` via string-aware `raw_decode`
    marker = "<|content_invoke_tool_json|>"
    idx = 0
    decoder = json.JSONDecoder()
    while True:
        found = content.find(marker, idx)
        if found < 0:
            break
        after = content[found + len(marker) :].lstrip()
        idx = found + len(marker)
        if not after.startswith("{"):
            continue
        try:
            payload, _ = decoder.raw_decode(after)
        except Exception:
            continue
        if not isinstance(payload, dict):
            continue
        name = payload.get("name")
        raw_args = payload.get("args") if "args" in payload else payload.get("arguments")
        if isinstance(name, str) and name.strip() and isinstance(raw_args, dict):
            return name.strip(), raw_args

    # 2. FunctionGemma deterministic left-to-right scanner (optional `<start_function_call>`,
    #    `<escape>`-aware closing `}<end_function_call>`, and unescaped path/URL values).
    fg_calls = parse_all_functiongemma_calls(content)
    if fg_calls:
        return fg_calls[0]

    return None, {}


def grade_bfcl_call(item: dict[str, Any], fn_name: str | None, fn_args: dict[str, Any]) -> bool:
    """Verify tool name, non-empty expected argument contract, exact key set, and string-equal values."""
    if fn_name != item["expected_name"] or not isinstance(fn_args, dict):
        return False
    expected_pairs: list[tuple[str, Any]] = list(item.get("expected_args") or [])
    if not expected_pairs and "expected_arg" in item:
        expected_pairs = [item["expected_arg"]]
    if not expected_pairs:
        if bool(item.get("allow_any_args", False)):
            return True
        if bool(item.get("allow_empty_args", False)):
            return len(fn_args) == 0
        return False
    expected_keys = {exp_key for exp_key, _ in expected_pairs}
    if not bool(item.get("allow_extra_args", False)) and any(
        key not in expected_keys for key in fn_args
    ):
        return False
    for exp_key, exp_val in expected_pairs:
        if exp_key not in fn_args or str(fn_args[exp_key]) != str(exp_val):
            return False
    return True


COHORT_MEMORY_GATES_MIB: dict[str, float] = {
    "tier1_functiongemma": 550.0,
    "tier2_lfm3": 2048.0,
    "tier3_bonsai_27b": 8192.0,
    "tier4_inkling_2_mini": 12288.0,
}


def is_thinking_tier(tier: str) -> bool:
    return tier in ("tier3_bonsai_27b", "tier4_inkling_2_mini")


def tier_sampling_params(tier: str, default_max_tokens: int) -> dict[str, Any]:
    """Return tier-appropriate `max_tokens` and `temperature` without clobbering Bonsai/Inkling sampling."""
    if is_thinking_tier(tier):
        return {
            "max_tokens": max(default_max_tokens, 2048),
            "temperature": 1.0,
        }
    return {
        "max_tokens": default_max_tokens,
        "temperature": 0.0,
    }


def extract_combined_completion_text(msg: dict[str, Any]) -> str:
    reasoning = msg.get("reasoning_content") or msg.get("reasoning") or ""
    content = msg.get("content") or ""
    return f"{reasoning}\n{content}".strip()


def detect_degenerate_reasoning_loop(text: str) -> bool:
    """Detect repetitive thinking-loop stalls (e.g., Inkling-2-Mini `Hmm... wait...` loops)."""
    lower = text.lower()
    stalls = re.findall(r"\b(?:hmm+|wait|let me recheck|maybe)\b", lower)
    if len(stalls) >= 12:
        return True
    chunks = [c.strip() for c in re.split(r"[.!?\n]+", lower) if len(c.strip()) >= 16]
    if len(chunks) >= 6:
        counts: dict[str, int] = {}
        for chunk in chunks:
            counts[chunk] = counts.get(chunk, 0) + 1
            if counts[chunk] >= 4:
                return True
    return False


def build_server_cmd(
    server_bin: Path,
    model_path: Path,
    alias: str,
    ctx_size: int,
    port: int,
    tier: str = "tier2_lfm3",
    gpu_layers: int = 0,
) -> list[str]:
    kv_type = "q4_0" if ctx_size > 131072 else "q8_0"
    cmd = [
        str(server_bin),
        "-m",
        str(model_path),
        "--alias",
        alias,
        "--host",
        "127.0.0.1",
        "--port",
        str(port),
        "-np",
        "1",
        "-fa",
        "on",
        "-c",
        str(ctx_size),
        "-ctk",
        kv_type,
        "-ctv",
        kv_type,
        "--jinja",
    ]
    if gpu_layers > 0:
        cmd.extend(["-ngl", str(gpu_layers)])
    else:
        cmd.append("--no-repack")

    if tier == "tier3_bonsai_27b":
        cmd.extend(["-b", "512", "-ub", "512", "--cache-ram", "0", "--min-p", "0", "--temp", "1.0", "--top-p", "0.95", "--top-k", "20"])
    elif tier == "tier4_inkling_2_mini":
        cmd.extend(["-b", "512", "-ub", "96", "--cache-ram", "0", "--temp", "1.0", "--top-p", "1.0", "--top-k", "0", "--min-p", "0.0"])
    else:
        cmd.extend(["-b", "256", "-ub", "128", "--reasoning", "off", "--reasoning-budget", "0"])
    return cmd


def _build_memory_gate_status(
    *,
    idle_rss: float,
    peak_rss: float,
    peak_vram: float,
    vram_measured: bool,
    unified_mem: bool,
    gpu_layers: int,
    gate_mib: float,
) -> dict[str, Any]:
    if gpu_layers > 0 and not unified_mem and (not vram_measured or peak_vram <= 0.0):
        vram_ok = False
        memory_gate_passed = False
        gate_failure_reason: str | None = "vram_unmeasured_with_gpu_offload"
    elif peak_rss <= 0.0:
        vram_ok = False if unified_mem else vram_measured
        memory_gate_passed = False
        gate_failure_reason = "unified_rss_unmeasured" if unified_mem else "rss_unmeasured"
    else:
        vram_ok = vram_measured
        discrete_vram = peak_vram if (not unified_mem and vram_ok) else 0.0
        peak_total_check = peak_rss + discrete_vram
        if peak_total_check <= gate_mib:
            memory_gate_passed = True
            gate_failure_reason = None
        else:
            memory_gate_passed = False
            gate_failure_reason = f"peak_memory_exceeded ({round(peak_total_check, 1)} MiB > {gate_mib} MiB)"

    discrete_vram_total = peak_vram if (not unified_mem and vram_ok) else 0.0
    peak_total = max(peak_rss, 0.0) + discrete_vram_total
    return {
        "gpu_layers": gpu_layers,
        "vram_unified_with_rss": unified_mem,
        "vram_measured": vram_ok,
        "idle_rss_mib": round(idle_rss, 1),
        "peak_rss_mib": round(peak_rss, 1),
        "peak_vram_mib": round(peak_vram, 1) if vram_ok else None,
        "peak_total_memory_mib": round(peak_total, 1),
        "memory_gate_mib": gate_mib,
        "memory_gate_passed": memory_gate_passed,
        "gate_failure_reason": gate_failure_reason,
    }


def evaluate_model(
    server_bin: Path,
    model_path: Path,
    alias: str,
    ctx_size: int,
    port: int,
    is_functiongemma: bool = False,
    tier: str | None = None,
    gpu_layers: int = 0,
    health_timeout_secs: float = 60.0,
) -> dict[str, Any]:
    effective_tier = tier or ("tier1_functiongemma" if is_functiongemma else "tier2_lfm3")
    gate_mib = COHORT_MEMORY_GATES_MIB[effective_tier]
    cmd = build_server_cmd(
        server_bin=server_bin,
        model_path=model_path,
        alias=alias,
        ctx_size=ctx_size,
        port=port,
        tier=effective_tier,
        gpu_layers=gpu_layers,
    )
    server_env = build_server_env(effective_tier)
    t0 = time.perf_counter()
    proc = subprocess.Popen(
        cmd,
        env=server_env,
        stdout=subprocess.DEVNULL,
        stderr=subprocess.DEVNULL,
    )
    base_url = f"http://127.0.0.1:{port}"
    try:
        deadline = time.time() + health_timeout_secs
        while time.time() < deadline:
            if proc.poll() is not None:
                raise RuntimeError(f"llama-server exited early with {proc.returncode}")
            try:
                if http_json(f"{base_url}/health", timeout=1.0).get("status") == "ok":
                    break
            except Exception:
                time.sleep(0.1)
        else:
            raise RuntimeError(
                f"llama-server on {base_url} did not become healthy within {health_timeout_secs:.1f}s"
            )

        startup_ms = (time.perf_counter() - t0) * 1000.0
        unified_mem = is_unified_memory_host()
        idle_rss = rss_mib(proc.pid)
        peak_rss = idle_rss
        idle_vram, idle_vram_ok = _coerce_vram_sample(vram_used_mib(gpu_layers, pid=proc.pid))
        vram_measured = True if (gpu_layers <= 0 or unified_mem) else (idle_vram_ok and idle_vram > 0.0)
        peak_vram = idle_vram if (gpu_layers <= 0 or unified_mem or idle_vram_ok) else 0.0
        decode_tps_list: list[float] = []
        degenerate_loops_detected = 0

        def sample_memory() -> None:
            nonlocal peak_rss, peak_vram, vram_measured
            peak_rss = max(peak_rss, rss_mib(proc.pid))
            v_mib, v_ok = _coerce_vram_sample(vram_used_mib(gpu_layers, pid=proc.pid))
            if v_ok:
                peak_vram = max(peak_vram, v_mib)
                if gpu_layers <= 0 or unified_mem or v_mib > 0.0:
                    vram_measured = True

        # 1. BFCL Function-Calling Eval (all tiers)
        bfcl_passed = 0
        bfcl_details = []
        bfcl_sampling = tier_sampling_params(effective_tier, 96)
        for item in BFCL_PROBLEMS:
            messages = []
            if is_functiongemma:
                messages.append(
                    {
                        "role": "developer",
                        "content": "You are a model that can do function calling with the following functions",
                    }
                )
            messages.append({"role": "user", "content": item["prompt"]})
            res = http_json(
                f"{base_url}/v1/chat/completions",
                {
                    "model": alias,
                    "messages": messages,
                    "tools": item["tools"],
                    **bfcl_sampling,
                },
            )
            sample_memory()
            tps = float(res.get("timings", {}).get("predicted_per_second", 0.0))
            if tps > 0:
                decode_tps_list.append(tps)
            msg = res["choices"][0]["message"]
            looped = detect_degenerate_reasoning_loop(extract_combined_completion_text(msg))
            if looped:
                degenerate_loops_detected += 1
            fn_name, fn_args = parse_tool_call_from_response(msg)
            ok = (not looped) and grade_bfcl_call(item, fn_name, fn_args)
            if ok:
                bfcl_passed += 1
            bfcl_details.append(
                {
                    "id": item["id"],
                    "passed": ok,
                    "called": fn_name,
                    "args": fn_args,
                    "degenerate_loop": looped,
                }
            )

        if is_functiongemma:
            mem_fields = _build_memory_gate_status(
                idle_rss=idle_rss,
                peak_rss=peak_rss,
                peak_vram=peak_vram,
                vram_measured=vram_measured,
                unified_mem=unified_mem,
                gpu_layers=gpu_layers,
                gate_mib=gate_mib,
            )
            return {
                "status": "evaluated",
                "tier": effective_tier,
                "model": alias,
                "file": model_path.name,
                "ctx_size": ctx_size,
                "startup_ms": round(startup_ms, 1),
                **mem_fields,
                "degenerate_loops_detected": degenerate_loops_detected,
                "avg_decode_tps": round(sum(decode_tps_list) / max(len(decode_tps_list), 1), 1),
                "bfcl_function_calling": {
                    "passed": bfcl_passed,
                    "total": len(BFCL_PROBLEMS),
                    "accuracy_pct": round(100.0 * bfcl_passed / len(BFCL_PROBLEMS), 1),
                    "details": bfcl_details,
                },
            }

        # 2. GSM8K Eval
        gsm8k_passed = 0
        gsm8k_details = []
        gsm_sampling = tier_sampling_params(effective_tier, 512)
        for prob in GSM8K_PROBLEMS:
            res = http_json(
                f"{base_url}/v1/chat/completions",
                {
                    "model": alias,
                    "messages": [
                        {
                            "role": "system",
                            "content": "Solve the math problem concisely step by step. Always end with `#### <number>` where `<number>` is the final integer answer.",
                        },
                        {"role": "user", "content": prob["question"]},
                    ],
                    **gsm_sampling,
                },
            )
            sample_memory()
            tps = float(res.get("timings", {}).get("predicted_per_second", 0.0))
            if tps > 0:
                decode_tps_list.append(tps)
            msg = res["choices"][0]["message"]
            looped = detect_degenerate_reasoning_loop(extract_combined_completion_text(msg))
            if looped:
                degenerate_loops_detected += 1
            content = msg.get("content", "") or ""
            pred = extract_last_number(content)
            ok = (not looped) and (pred == prob["answer"])
            if ok:
                gsm8k_passed += 1
            gsm8k_details.append(
                {
                    "id": prob["id"],
                    "expected": prob["answer"],
                    "predicted": pred,
                    "passed": ok,
                    "degenerate_loop": looped,
                }
            )

        # 3. HumanEval Python Coding Eval
        humaneval_passed = 0
        humaneval_details = []
        he_sampling = tier_sampling_params(effective_tier, 256)
        for prob in HUMANEVAL_PROBLEMS:
            res = http_json(
                f"{base_url}/v1/chat/completions",
                {
                    "model": alias,
                    "messages": [
                        {
                            "role": "system",
                            "content": "Output only valid Python code inside a ```python ... ``` block.",
                        },
                        {"role": "user", "content": prob["prompt"]},
                    ],
                    **he_sampling,
                },
            )
            sample_memory()
            tps = float(res.get("timings", {}).get("predicted_per_second", 0.0))
            if tps > 0:
                decode_tps_list.append(tps)
            msg = res["choices"][0]["message"]
            looped = detect_degenerate_reasoning_loop(extract_combined_completion_text(msg))
            if looped:
                degenerate_loops_detected += 1
            code = extract_python_code(msg.get("content", "") or "")
            ok = (not looped) and run_humaneval_test(code, prob["test"], timeout=5.0)
            if ok:
                humaneval_passed += 1
            humaneval_details.append(
                {
                    "id": prob["id"],
                    "passed": ok,
                    "degenerate_loop": looped,
                }
            )

        # 4. MMLU-CS / Systems Knowledge Eval
        mmlu_passed = 0
        mmlu_details = []
        mmlu_sampling = tier_sampling_params(effective_tier, 32)
        for prob in MMLU_CS_PROBLEMS:
            res = http_json(
                f"{base_url}/v1/chat/completions",
                {
                    "model": alias,
                    "messages": [
                        {
                            "role": "system",
                            "content": "Reply with ONLY the option letter (A, B, C, or D).",
                        },
                        {"role": "user", "content": prob["question"]},
                    ],
                    **mmlu_sampling,
                },
            )
            sample_memory()
            msg = res["choices"][0]["message"]
            looped = detect_degenerate_reasoning_loop(extract_combined_completion_text(msg))
            if looped:
                degenerate_loops_detected += 1
            content = (msg.get("content", "") or "").strip()
            pred_letter = extract_mmlu_choice(content)
            ok = (not looped) and (pred_letter == prob["answer"])
            if ok:
                mmlu_passed += 1
            mmlu_details.append(
                {
                    "id": prob["id"],
                    "expected": prob["answer"],
                    "predicted": pred_letter,
                    "passed": ok,
                    "degenerate_loop": looped,
                }
            )

        mem_fields = _build_memory_gate_status(
            idle_rss=idle_rss,
            peak_rss=peak_rss,
            peak_vram=peak_vram,
            vram_measured=vram_measured,
            unified_mem=unified_mem,
            gpu_layers=gpu_layers,
            gate_mib=gate_mib,
        )
        return {
            "status": "evaluated",
            "tier": effective_tier,
            "model": alias,
            "file": model_path.name,
            "ctx_size": ctx_size,
            "startup_ms": round(startup_ms, 1),
            **mem_fields,
            "degenerate_loops_detected": degenerate_loops_detected,
            "avg_decode_tps": round(sum(decode_tps_list) / max(len(decode_tps_list), 1), 1),
            "gsm8k": {
                "passed": gsm8k_passed,
                "total": len(GSM8K_PROBLEMS),
                "accuracy_pct": round(100.0 * gsm8k_passed / len(GSM8K_PROBLEMS), 1),
                "details": gsm8k_details,
            },
            "humaneval_coding": {
                "passed": humaneval_passed,
                "total": len(HUMANEVAL_PROBLEMS),
                "accuracy_pct": round(100.0 * humaneval_passed / len(HUMANEVAL_PROBLEMS), 1),
                "details": humaneval_details,
            },
            "bfcl_function_calling": {
                "passed": bfcl_passed,
                "total": len(BFCL_PROBLEMS),
                "accuracy_pct": round(100.0 * bfcl_passed / len(BFCL_PROBLEMS), 1),
                "details": bfcl_details,
            },
            "mmlu_cs": {
                "passed": mmlu_passed,
                "total": len(MMLU_CS_PROBLEMS),
                "accuracy_pct": round(100.0 * mmlu_passed / len(MMLU_CS_PROBLEMS), 1),
                "details": mmlu_details,
            },
        }
    finally:
        proc.terminate()
        try:
            proc.wait(timeout=10)
        except subprocess.TimeoutExpired:
            proc.kill()
            proc.wait()


# ============================================================================
# Deterministic 8-Profile Cross-Infrastructure Hardware Matrix Verification
# ============================================================================

CANONICAL_HARDWARE_PROFILES: list[dict[str, Any]] = [
    {
        "id": "512mb_vps",
        "label": "512MB Cloud VPS (1 vCPU, No GPU)",
        "expected_backend": "CpuX86Avx2",
        "expected_recommended_model": "openrouter-free",
        "profile": {
            "os": "linux",
            "arch": "x86_64",
            "cpu_brand": "QEMU Virtual CPU",
            "cpu_cores": 1,
            "cpu_isa": "X86Avx2Fma",
            "ram_total_mb": 512,
            "ram_available_mb": 380,
            "ram_available_measured": True,
            "disk_available_mb": 10240,
            "gpus": [],
            "vulkan_available": False,
            "metal_tensor_disable_quirk": False,
        },
    },
    {
        "id": "2gb_container",
        "label": "2GB ARM64 Container (2 vCPU, Cgroup Clamped)",
        "expected_backend": "CpuArm64Neon",
        "expected_recommended_model": "lfm3-1.7b-gsq-1gb",
        "profile": {
            "os": "linux",
            "arch": "aarch64",
            "cpu_brand": "AWS Graviton3",
            "cpu_cores": 2,
            "cpu_isa": "Arm64NeonDotProd",
            "ram_total_mb": 2048,
            "ram_available_mb": 1700,
            "ram_available_measured": True,
            "disk_available_mb": 20480,
            "gpus": [],
            "vulkan_available": False,
            "metal_tensor_disable_quirk": False,
        },
    },
    {
        "id": "6gb_rtx_3050",
        "label": "6GB NVIDIA RTX 3050 Desktop (Windows x64)",
        "expected_backend": "NvidiaCuda",
        "expected_recommended_model": "lfm3-1.7b-gsq-1gb",
        "profile": {
            "os": "windows",
            "arch": "x86_64",
            "cpu_brand": "Intel Core i5-12400F",
            "cpu_cores": 6,
            "cpu_isa": "X86Avx2Fma",
            "ram_total_mb": 16384,
            "ram_available_mb": 10500,
            "ram_available_measured": True,
            "disk_available_mb": 102400,
            "gpus": [
                {
                    "vendor": "Nvidia",
                    "name": "NVIDIA GeForce RTX 3050",
                    "vram_total_mb": 6144,
                    "vram_free_mb": 5600,
                    "vram_free_measured": True,
                    "unified_memory": False,
                    "arch_tag": "sm_86",
                }
            ],
            "vulkan_available": True,
            "metal_tensor_disable_quirk": False,
        },
    },
    {
        "id": "8gb_m1",
        "label": "8GB Apple M1 MacBook Air (macOS Unified Metal)",
        "expected_backend": "AppleMetal",
        "expected_recommended_model": "lfm3-1.7b-gsq-1gb",
        "profile": {
            "os": "macos",
            "arch": "aarch64",
            "cpu_brand": "Apple M1",
            "cpu_cores": 8,
            "cpu_isa": "Arm64NeonDotProd",
            "ram_total_mb": 8192,
            "ram_available_mb": 5400,
            "ram_available_measured": True,
            "disk_available_mb": 65536,
            "gpus": [
                {
                    "vendor": "Apple",
                    "name": "Apple M1 (Apple Metal)",
                    "vram_total_mb": 8192,
                    "vram_free_mb": 5400,
                    "vram_free_measured": True,
                    "unified_memory": True,
                    "arch_tag": "apple-m1",
                }
            ],
            "vulkan_available": False,
            "metal_tensor_disable_quirk": False,
        },
    },
    {
        "id": "12gb_rtx_3060_7gb_ram",
        "label": "12GB NVIDIA RTX 3060 + 7GB Free Host RAM (Discrete VRAM Fit Regression Check)",
        "expected_backend": "NvidiaCuda",
        "expected_recommended_model": "inkling-2-mini-gsq-rco-q2k-xl",
        "profile": {
            "os": "linux",
            "arch": "x86_64",
            "cpu_brand": "AMD Ryzen 5 5600X",
            "cpu_cores": 12,
            "cpu_isa": "X86Avx2Fma",
            "ram_total_mb": 16384,
            "ram_available_mb": 7168,
            "ram_available_measured": True,
            "disk_available_mb": 102400,
            "gpus": [
                {
                    "vendor": "Nvidia",
                    "name": "NVIDIA GeForce RTX 3060",
                    "vram_total_mb": 12288,
                    "vram_free_mb": 11400,
                    "vram_free_measured": True,
                    "unified_memory": False,
                    "arch_tag": "sm_86",
                }
            ],
            "vulkan_available": True,
            "metal_tensor_disable_quirk": False,
        },
    },
    {
        "id": "16gb_cpu_laptop",
        "label": "16GB CPU-Only Laptop (8 Cores, 10.5GB Free RAM)",
        "expected_backend": "CpuX86Avx2",
        "expected_recommended_model": "lfm3-1.7b-gsq-1gb",
        "profile": {
            "os": "linux",
            "arch": "x86_64",
            "cpu_brand": "Intel Core Ultra 7 155U",
            "cpu_cores": 8,
            "cpu_isa": "X86Avx2Fma",
            "ram_total_mb": 16384,
            "ram_available_mb": 10500,
            "ram_available_measured": True,
            "disk_available_mb": 102400,
            "gpus": [],
            "vulkan_available": False,
            "metal_tensor_disable_quirk": False,
        },
    },
    {
        "id": "16gb_rx_9070_xt",
        "label": "16GB AMD Radeon RX 9070 XT (Linux ROCm/HIP gfx1201)",
        "expected_backend": "AmdRocmHip",
        "expected_recommended_model": "inkling-2-mini-gsq-rco-q2k-xl",
        "profile": {
            "os": "linux",
            "arch": "x86_64",
            "cpu_brand": "AMD Ryzen 9 9950X",
            "cpu_cores": 16,
            "cpu_isa": "X86Avx512Vnni",
            "ram_total_mb": 32768,
            "ram_available_mb": 24000,
            "ram_available_measured": True,
            "disk_available_mb": 204800,
            "gpus": [
                {
                    "vendor": "Amd",
                    "name": "AMD Radeon RX 9070 XT",
                    "vram_total_mb": 16384,
                    "vram_free_mb": 15600,
                    "vram_free_measured": True,
                    "unified_memory": False,
                    "arch_tag": "gfx1201",
                }
            ],
            "vulkan_available": True,
            "metal_tensor_disable_quirk": False,
        },
    },
    {
        "id": "96gb_m2_max",
        "label": "96GB Apple M2 Max Studio (macOS Unified Metal)",
        "expected_backend": "AppleMetal",
        "expected_recommended_model": "inkling-2-mini-gsq-rco-q2k-xl",
        "profile": {
            "os": "macos",
            "arch": "aarch64",
            "cpu_brand": "Apple M2 Max",
            "cpu_cores": 12,
            "cpu_isa": "Arm64NeonDotProd",
            "ram_total_mb": 98304,
            "ram_available_mb": 76000,
            "ram_available_measured": True,
            "disk_available_mb": 512000,
            "gpus": [
                {
                    "vendor": "Apple",
                    "name": "Apple M2 Max (Apple Metal)",
                    "vram_total_mb": 98304,
                    "vram_free_mb": 73728,
                    "vram_free_measured": True,
                    "unified_memory": True,
                    "arch_tag": "apple-m2-max",
                }
            ],
            "vulkan_available": False,
            "metal_tensor_disable_quirk": False,
        },
    },
]


def _default_cli_runner(cmd: list[str], sim_json: str) -> dict[str, Any]:
    env = scrubbed_subprocess_env({"SELFWARE_SIMULATE_HARDWARE_JSON": sim_json})
    out = subprocess.check_output(cmd, text=True, env=env, timeout=15)
    return json.loads(out)


def run_hardware_matrix_check(
    selfware_bin: Path,
    cli_runner: Callable[[list[str], str], dict[str, Any]] | None = None,
) -> tuple[bool, list[str]]:
    """Verify all 8 canonical hardware profiles produce zero contradictions across `engine probe` and `models fit`."""
    runner = cli_runner or _default_cli_runner
    failures: list[str] = []

    for entry in CANONICAL_HARDWARE_PROFILES:
        pid = entry["id"]
        sim_json = json.dumps(entry["profile"])
        probe = runner([str(selfware_bin), "engine", "probe", "--json"], sim_json)
        fit = runner([str(selfware_bin), "models", "fit", "--json"], sim_json)

        if not probe.get("hardware", {}).get("simulated", False):
            failures.append(f"{pid}: engine probe did not mark hardware.simulated=True")
        if probe.get("preferred_backend") != entry["expected_backend"]:
            failures.append(
                f"{pid}: expected backend {entry['expected_backend']}, got {probe.get('preferred_backend')}"
            )
        probe_rec = probe.get("recommended_cohort_model_id")
        fit_rec = fit.get("recommended_model_id")
        if probe_rec != fit_rec:
            failures.append(f"{pid}: probe recommended {probe_rec} != fit recommended {fit_rec}")
        if fit_rec != entry["expected_recommended_model"]:
            failures.append(
                f"{pid}: expected recommended model {entry['expected_recommended_model']}, got {fit_rec}"
            )

        rows = {row["id"]: row for row in fit.get("cohort", [])}
        any_sim_ready = [
            rid for rid, r in rows.items() if r.get("ready") or r.get("authorized_fit")
        ]
        if any_sim_ready:
            failures.append(
                f"{pid}: simulated hardware must never claim authorized_fit/ready=True (P1 #6a), got {any_sim_ready}"
            )
        if fit_rec == "openrouter-free":
            any_projected = [
                rid
                for rid, r in rows.items()
                if r.get("projected_fit") or r.get("ready") or r.get("authorized_fit")
            ]
            if any_projected:
                failures.append(
                    f"{pid}: recommended openrouter-free (<520 MiB) yet marked {any_projected} projected_fit/ready"
                )
        else:
            rec_row = rows.get(fit_rec)
            if rec_row is None:
                failures.append(f"{pid}: recommended model {fit_rec} missing from cohort fit table")
            elif (
                not rec_row.get("projected_fit")
                or not rec_row.get("ram_ok")
                or not rec_row.get("disk_ok", True)
            ):
                failures.append(
                    f"{pid}: CONTRADICTION — recommended `{fit_rec}` but fit row marked projected_fit={rec_row.get('projected_fit')} ram_ok={rec_row.get('ram_ok')} disk_ok={rec_row.get('disk_ok')}"
                )

        if not fit.get("hardware_explanation") or not fit.get("next_command"):
            failures.append(f"{pid}: missing user education fields (`hardware_explanation` / `next_command`)")

    return len(failures) == 0, failures


def check_eval_report_gates(report: dict[str, Any]) -> tuple[bool, list[str]]:
    """Validate that at least one tier ran, every evaluated tier passed its memory gate, and no benchmark dropped to 0%."""
    tier_keys = [
        "tier1_support_functiongemma_270m",
        "tier2_coding_lfm3_1_7b_gsq",
        "tier3_bonsai_2_5_27b_ptq1",
        "tier4_inkling_2_mini_q2k_xl",
    ]
    evaluated_count = 0
    failures: list[str] = []

    for tk in tier_keys:
        entry = report.get(tk)
        if not isinstance(entry, dict) or entry.get("status") == "not_run":
            continue
        evaluated_count += 1
        gpu_layers = int(entry.get("gpu_layers", 0) or 0)
        unified_mem = bool(entry.get("vram_unified_with_rss", False))
        vram_measured = entry.get("vram_measured", True)
        peak_vram = entry.get("peak_vram_mib")
        peak_rss = entry.get("peak_rss_mib")
        unmeasured_gpu_offload = (
            entry.get("gate_failure_reason") == "vram_unmeasured_with_gpu_offload"
            or (
                gpu_layers > 0
                and not unified_mem
                and (not vram_measured or peak_vram is None or float(peak_vram) <= 0.0)
            )
        )
        unmeasured_rss = (
            entry.get("gate_failure_reason") in ("rss_unmeasured", "unified_rss_unmeasured")
            or peak_rss is None
            or float(peak_rss) <= 0.0
        )
        discrete_vram_val = (
            float(peak_vram)
            if (not unified_mem and vram_measured and peak_vram is not None)
            else 0.0
        )
        computed_total_mib = (float(peak_rss) if peak_rss is not None else 0.0) + discrete_vram_val
        gate_mib_val = entry.get("memory_gate_mib")
        sum_exceeded = gate_mib_val is not None and computed_total_mib > float(gate_mib_val)
        if unmeasured_gpu_offload:
            failures.append(
                f"{tk}: vram_unmeasured_with_gpu_offload (gpu_layers={gpu_layers} ran without measured discrete GPU VRAM)"
            )
        elif unmeasured_rss:
            failures.append(
                f"{tk}: rss_unmeasured (peak_rss_mib={peak_rss} ran without measured host RSS)"
            )
        elif not entry.get("memory_gate_passed", False) or sum_exceeded:
            reason = entry.get("gate_failure_reason") or (
                f"{round(computed_total_mib, 1)} MiB > {gate_mib_val} MiB"
            )
            failures.append(f"{tk}: exceeded memory gate ({reason})")
        for bench_key in ("bfcl_function_calling", "gsm8k", "humaneval_coding", "mmlu_cs"):
            bench = entry.get(bench_key)
            if isinstance(bench, dict) and float(bench.get("accuracy_pct", 0.0)) <= 0.0:
                failures.append(f"{tk}.{bench_key}: accuracy dropped to 0%")

    if evaluated_count == 0:
        failures.append("zero cohort tiers were evaluated (all artifacts missing)")

    return len(failures) == 0, failures


def find_prism_server_bin(boot: Path, exe_suffix: str) -> Path:
    """Resolve PrismML `llama-server` across backend-isolated or legacy `engines/llama-prism` subdirectories."""
    engines_dir = boot / "engines"
    if engines_dir.is_dir():
        for child in sorted(engines_dir.iterdir()):
            if child.is_dir() and child.name.startswith("llama-prism"):
                cand = child / "bin" / f"llama-server{exe_suffix}"
                if cand.is_file():
                    return cand
    return boot / "engines" / "llama-prism" / "bin" / f"llama-server{exe_suffix}"


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description="Selfware 4-tier local model & hardware matrix evaluation suite")
    parser.add_argument(
        "--hardware-matrix-check",
        type=Path,
        default=None,
        metavar="SELFWARE_BIN",
        help="Verify all 8 canonical hardware profiles via SELFWARE_SIMULATE_HARDWARE_JSON and exit.",
    )
    parser.add_argument(
        "--tier1-model",
        type=Path,
        default=None,
        metavar="GGUF_PATH",
        help="Optional custom GGUF path for Tier 1 FunctionGemma evaluation.",
    )
    parser.add_argument(
        "--only-tier1",
        action="store_true",
        help="Evaluate only Tier 1 FunctionGemma and skip Tiers 2-4.",
    )
    parser.add_argument(
        "--output",
        type=Path,
        default=None,
        metavar="JSON_PATH",
        help="Optional output path for JSON evaluation report.",
    )
    args = parser.parse_args(argv)

    if args.hardware_matrix_check is not None:
        ok, failures = run_hardware_matrix_check(args.hardware_matrix_check)
        if ok:
            print(
                f"[PASS] Verified all {len(CANONICAL_HARDWARE_PROFILES)} canonical hardware profiles with zero contradictions."
            )
            return 0
        for msg in failures:
            print(f"[FAIL] {msg}", file=sys.stderr)
        return 1

    repo_root = Path(__file__).resolve().parent.parent
    boot = default_boot_dir()
    exe_suffix = ".exe" if platform.system() == "Windows" else ""
    server_bin = boot / "bin" / f"llama-server{exe_suffix}"
    fg_model = args.tier1_model if args.tier1_model is not None else (boot / "functiongemma-270m-it-UD-Q6_K_XL.gguf")
    fg_alias = fg_model.stem if args.tier1_model is not None else "functiongemma-270m-it"
    lfm3_model = boot / "LFM3-1.7B-GSQ-1GB-IQ4_XS_RCO.gguf"
    bonsai_model = boot / "Ternary-Bonsai-2.5-27B-PTQ1_0.gguf"
    prism_bin = find_prism_server_bin(boot, exe_suffix)
    inkling_model = boot / "Inkling-2-Mini-GSQ-RCO-Q2_K_XL.gguf"

    report: dict[str, Any] = {
        "device": platform.platform(),
    }

    if fg_model.is_file() and server_bin.is_file():
        print(f"=== Tier 1: Support System Eval ({fg_model.name}, 32k ctx) ===")
        fg_eval = evaluate_model(
            server_bin=server_bin,
            model_path=fg_model,
            alias=fg_alias,
            ctx_size=32768,
            port=18901,
            is_functiongemma=True,
            tier="tier1_functiongemma",
        )
        print(
            f"  RSS: {fg_eval['idle_rss_mib']} MiB idle / {fg_eval['peak_rss_mib']} MiB peak "
            f"(gate <= {fg_eval['memory_gate_mib']} MiB: {'PASS' if fg_eval['memory_gate_passed'] else 'FAIL'}) | "
            f"Decode: {fg_eval['avg_decode_tps']} tok/s"
        )
        bfcl_fg = fg_eval["bfcl_function_calling"]
        print(f"  BFCL Function Calling: {bfcl_fg['passed']}/{bfcl_fg['total']} ({bfcl_fg['accuracy_pct']}%)")
        report["tier1_support_functiongemma_270m"] = fg_eval
    else:
        report["tier1_support_functiongemma_270m"] = {
            "status": "not_run",
            "reason": f"missing artifact(s): model={fg_model.is_file()}, llama_server={server_bin.is_file()}",
        }

    if args.only_tier1:
        skip_reason = "skipped via --only-tier1"
        report["tier2_coding_lfm3_1_7b_gsq"] = {"status": "not_run", "reason": skip_reason}
        report["tier3_bonsai_2_5_27b_ptq1"] = {"status": "not_run", "reason": skip_reason}
        report["tier4_inkling_2_mini_q2k_xl"] = {"status": "not_run", "reason": skip_reason}
    else:
        if lfm3_model.is_file() and server_bin.is_file():
            print("\n=== Tier 2: Local Coding Model Eval (LFM3-1.7B-GSQ-1GB-IQ4_XS_RCO.gguf, 64k ctx) ===")
            lfm3_eval = evaluate_model(
                server_bin=server_bin,
                model_path=lfm3_model,
                alias="lfm3-1.7b-gsq-64k",
                ctx_size=65536,
                port=18902,
                is_functiongemma=False,
                tier="tier2_lfm3",
            )
            print(
                f"  RSS: {lfm3_eval['idle_rss_mib']} MiB idle / {lfm3_eval['peak_rss_mib']} MiB peak "
                f"(gate <= {lfm3_eval['memory_gate_mib']} MiB: {'PASS' if lfm3_eval['memory_gate_passed'] else 'FAIL'}) | "
                f"Decode: {lfm3_eval['avg_decode_tps']} tok/s"
            )
            for bench_key, label in [
                ("gsm8k", "GSM8K (Math Reasoning)"),
                ("humaneval_coding", "HumanEval (Python Coding)"),
                ("bfcl_function_calling", "BFCL (Native Tool Calling)"),
                ("mmlu_cs", "MMLU-CS (Systems & CS)"),
            ]:
                b = lfm3_eval[bench_key]
                print(f"  {label:<28}: {b['passed']}/{b['total']} ({b['accuracy_pct']}%)")
            report["tier2_coding_lfm3_1_7b_gsq"] = lfm3_eval
        else:
            report["tier2_coding_lfm3_1_7b_gsq"] = {
                "status": "not_run",
                "reason": f"missing artifact(s): model={lfm3_model.is_file()}, llama_server={server_bin.is_file()}",
            }

        if bonsai_model.is_file() and prism_bin.is_file():
            print("\n=== Tier 3: <8 GiB Dense Coder Eval (Ternary-Bonsai-2.5-27B-PTQ1_0.gguf, 32k q8_0) ===")
            report["tier3_bonsai_2_5_27b_ptq1"] = evaluate_model(
                server_bin=prism_bin,
                model_path=bonsai_model,
                alias="ternary-bonsai-2.5-27b-ptq1",
                ctx_size=32768,
                port=18903,
                tier="tier3_bonsai_27b",
                gpu_layers=99,
            )
        else:
            report["tier3_bonsai_2_5_27b_ptq1"] = {
                "status": "not_run",
                "reason": f"missing optional Tier 3 artifact(s): model={bonsai_model.is_file()}, prism_server={prism_bin.is_file()}",
            }

        if inkling_model.is_file() and server_bin.is_file():
            print("\n=== Tier 4: Largest Cohort Eval (Inkling-2-Mini-GSQ-RCO-Q2_K_XL.gguf, 32k bounded SWA) ===")
            report["tier4_inkling_2_mini_q2k_xl"] = evaluate_model(
                server_bin=server_bin,
                model_path=inkling_model,
                alias="inkling-2-mini-gsq-rco-q2k-xl",
                ctx_size=32768,
                port=18904,
                tier="tier4_inkling_2_mini",
                gpu_layers=99,
            )
        else:
            report["tier4_inkling_2_mini_q2k_xl"] = {
                "status": "not_run",
                "reason": f"missing optional Tier 4 artifact(s): model={inkling_model.is_file()}, llama_server={server_bin.is_file()}",
            }

    gates_ok, failures = check_eval_report_gates(report)
    report["gates_passed"] = gates_ok
    report["gate_failures"] = failures

    out_path = args.output if args.output is not None else (repo_root / "benchmarks" / "local_models_eval_results.json")
    try:
        write_text_atomic_no_symlink(
            Path(out_path),
            json.dumps(report, indent=2) + "\n",
            encoding="utf-8",
            confine_dir=Path(out_path).parent,
        )
    except (ValueError, OSError) as exc:
        print(f"[OUTPUT_ERROR] {exc}", file=sys.stderr)
        return 1
    print(f"\nSaved evaluation report to {out_path}")

    if not gates_ok:
        for failure in failures:
            print(f"[GATE_FAILURE] {failure}", file=sys.stderr)
        return 1
    return 0


def _is_macos_system_root_symlink(candidate: Path, target_dir: Path, full_dir: Path) -> bool:
    if sys.platform != "darwin":
        return False
    if candidate == target_dir or candidate == full_dir:
        return False
    return str(candidate) in ("/var", "/tmp", "/etc")


def _ensure_no_symlink_dir(directory: Path) -> Path:
    target_dir = Path(directory)
    if str(target_dir) == "":
        raise ValueError("Output directory path must not be empty")

    raw_cur = Path(target_dir.anchor) if target_dir.is_absolute() else Path(".")
    raw_parts = target_dir.parts[1:] if target_dir.is_absolute() else target_dir.parts
    for idx, part in enumerate(raw_parts):
        if part in ("", "."):
            continue
        raw_cur = raw_cur / part
        is_leaf = idx == len(raw_parts) - 1
        try:
            st = os.lstat(raw_cur)
        except FileNotFoundError:
            continue
        full_probe = Path(os.path.abspath(target_dir))
        if stat.S_ISLNK(st.st_mode):
            if is_leaf or not _is_macos_system_root_symlink(raw_cur, target_dir, full_probe):
                raise ValueError(f"Refusing symlinked output directory or ancestor: {raw_cur}")
        elif not stat.S_ISDIR(st.st_mode):
            raise NotADirectoryError(f"Refusing non-directory output path or ancestor: {raw_cur}")

    full_dir = Path(os.path.abspath(target_dir))
    for anc in (full_dir, *full_dir.parents):
        try:
            st = os.lstat(anc)
        except FileNotFoundError:
            continue
        if stat.S_ISLNK(st.st_mode):
            if not _is_macos_system_root_symlink(anc, target_dir, full_dir):
                raise ValueError(f"Refusing symlinked output directory or ancestor: {anc}")
        elif not stat.S_ISDIR(st.st_mode):
            raise NotADirectoryError(f"Refusing non-directory output path or ancestor: {anc}")

    target_dir.mkdir(parents=True, exist_ok=True)
    st_after = os.lstat(target_dir)
    if stat.S_ISLNK(st_after.st_mode) or not stat.S_ISDIR(st_after.st_mode):
        raise ValueError(f"Output directory is not a real directory: {target_dir}")
    return target_dir.resolve()


def write_text_atomic_no_symlink(
    path: Path,
    text: str,
    *,
    encoding: str = "utf-8",
    confine_dir: Path | None = None,
) -> None:
    """Reject symlinked output path/parent/ancestors before mkdir and write atomically without following symlinks."""
    if not isinstance(text, str):
        raise TypeError(f"text must be str, got {type(text).__name__}")
    target = Path(path)
    try:
        dst_st = os.lstat(target)
        if stat.S_ISLNK(dst_st.st_mode):
            raise ValueError(f"Refusing symlinked evaluation output path: {target}")
        if stat.S_ISDIR(dst_st.st_mode):
            raise IsADirectoryError(f"Refusing to overwrite directory with file: {target}")
    except FileNotFoundError:
        pass

    confine_real = _ensure_no_symlink_dir(confine_dir) if confine_dir is not None else None
    parent_real = _ensure_no_symlink_dir(target.parent)
    if confine_real is not None and parent_real != confine_real and confine_real not in parent_real.parents:
        raise ValueError(f"Output parent {parent_real} escapes confined directory {confine_real}")

    data = text.encode(encoding)
    flags = os.O_WRONLY | os.O_CREAT | os.O_EXCL | getattr(os, "O_NOFOLLOW", 0)
    tmp_path = target.parent / f".{target.name}.tmp.{os.getpid()}.{os.urandom(8).hex()}"
    fd = os.open(str(tmp_path), flags, 0o644)
    replaced = False
    try:
        try:
            view = memoryview(data)
            written = 0
            while written < len(view):
                written += os.write(fd, view[written:])
            os.fsync(fd)
        finally:
            os.close(fd)

        try:
            race_st = os.lstat(target)
            if stat.S_ISLNK(race_st.st_mode):
                raise ValueError(f"Refusing symlinked evaluation output path: {target}")
        except FileNotFoundError:
            pass
        os.replace(tmp_path, target)
        replaced = True
    finally:
        if not replaced:
            try:
                os.unlink(tmp_path)
            except FileNotFoundError:
                pass

    post_st = os.lstat(target)
    if stat.S_ISLNK(post_st.st_mode) or not stat.S_ISREG(post_st.st_mode):
        raise ValueError(f"Evaluation output is not a regular file: {target}")
    resolved_parent = target.resolve().parent
    expected_root = confine_real if confine_real is not None else parent_real
    if resolved_parent != expected_root and expected_root not in resolved_parent.parents:
        raise ValueError(f"Evaluation output {target} escaped directory {expected_root}")


if __name__ == "__main__":
    raise SystemExit(main())
