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
import os
import platform
import re
import shutil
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


def vram_used_mib(gpu_layers: int = 0) -> float:
    """Measure active discrete NVIDIA GPU VRAM in MiB when `gpu_layers > 0` and `nvidia-smi` is present."""
    if gpu_layers <= 0:
        return 0.0
    nvidia_smi = shutil.which("nvidia-smi")
    if not nvidia_smi:
        return 0.0
    try:
        out = subprocess.check_output(
            [nvidia_smi, "--query-gpu=memory.used", "--format=csv,noheader,nounits"],
            text=True,
            env=scrubbed_subprocess_env(),
            timeout=3,
        ).strip()
        if not out:
            return 0.0
        vals = [float(line.strip()) for line in out.splitlines() if line.strip()]
        return sum(vals) if vals else 0.0
    except Exception:
        return 0.0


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
        "prompt": "Run git status in the repository '/Users/ivo/selfware'.",
        "expected_name": "git_status",
        "expected_arg": ("repo_path", "/Users/ivo/selfware"),
        "expected_args": [("repo_path", "/Users/ivo/selfware")],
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


def parse_tool_call_from_response(msg: dict[str, Any]) -> tuple[str | None, dict[str, Any]]:
    tcs = msg.get("tool_calls") or []
    if tcs:
        fn = tcs[0].get("function", {})
        name = fn.get("name")
        raw_arguments = fn.get("arguments")
        if isinstance(raw_arguments, dict):
            parsed = raw_arguments
        else:
            try:
                parsed = json.loads(raw_arguments or "{}")
            except Exception:
                return None, {}
        if isinstance(name, str) and name.strip() and isinstance(parsed, dict):
            return name.strip(), parsed
        return None, {}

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

    # 2. FunctionGemma format: `<start_function_call>call:name{k:<escape>v<escape>}<end_function_call>`
    #    Use non-greedy `(.*?)` so repeated calls in one generation do not span across closing tags.
    m = re.search(
        r"<start_function_call>\s*call:([A-Za-z_][A-Za-z0-9_.-]*)\{(.*?)\}\s*<end_function_call>",
        content,
        re.DOTALL,
    )
    if m:
        name = m.group(1).strip()
        body = m.group(2).strip()
        if not body:
            return name, {}
        # Translate `<escape>...<escape>` spans to JSON strings and unquoted keys to `"key":`
        esc_parts: list[str] = []

        def _stash_esc(match: re.Match[str]) -> str:
            esc_parts.append(json.dumps(match.group(1)))
            return f"__FG_ESC_{len(esc_parts) - 1}__"

        stashed = re.sub(r"<escape>(.*?)<escape>", _stash_esc, body, flags=re.DOTALL)
        keyed = re.sub(r"([\{,]\s*)([A-Za-z_][A-Za-z0-9_.-]*)\s*:", r'\1"\2":', "{" + stashed + "}")
        for i_esc, json_lit in enumerate(esc_parts):
            keyed = keyed.replace(f"__FG_ESC_{i_esc}__", json_lit)
        try:
            parsed_fg = json.loads(keyed)
            if isinstance(parsed_fg, dict):
                return name, parsed_fg
        except Exception:
            pass

    return None, {}


def grade_bfcl_call(item: dict[str, Any], fn_name: str | None, fn_args: dict[str, Any]) -> bool:
    """Verify tool name AND every expected argument pair in `expected_args` (or legacy `expected_arg`)."""
    if fn_name != item["expected_name"] or not isinstance(fn_args, dict):
        return False
    expected_pairs: list[tuple[str, Any]] = list(item.get("expected_args") or [])
    if not expected_pairs and "expected_arg" in item:
        expected_pairs = [item["expected_arg"]]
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
        idle_rss = rss_mib(proc.pid)
        peak_rss = idle_rss
        idle_vram = vram_used_mib(gpu_layers)
        peak_vram = idle_vram
        decode_tps_list: list[float] = []
        degenerate_loops_detected = 0

        def sample_memory() -> None:
            nonlocal peak_rss, peak_vram
            peak_rss = max(peak_rss, rss_mib(proc.pid))
            peak_vram = max(peak_vram, vram_used_mib(gpu_layers))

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
            peak_total = max(peak_rss, peak_vram)
            return {
                "status": "evaluated",
                "tier": effective_tier,
                "model": alias,
                "file": model_path.name,
                "ctx_size": ctx_size,
                "startup_ms": round(startup_ms, 1),
                "idle_rss_mib": round(idle_rss, 1),
                "peak_rss_mib": round(peak_rss, 1),
                "peak_vram_mib": round(peak_vram, 1),
                "peak_total_memory_mib": round(peak_total, 1),
                "memory_gate_mib": gate_mib,
                "memory_gate_passed": peak_total <= gate_mib,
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

        peak_total = max(peak_rss, peak_vram)
        return {
            "status": "evaluated",
            "tier": effective_tier,
            "model": alias,
            "file": model_path.name,
            "ctx_size": ctx_size,
            "startup_ms": round(startup_ms, 1),
            "idle_rss_mib": round(idle_rss, 1),
            "peak_rss_mib": round(peak_rss, 1),
            "peak_vram_mib": round(peak_vram, 1),
            "peak_total_memory_mib": round(peak_total, 1),
            "memory_gate_mib": gate_mib,
            "memory_gate_passed": peak_total <= gate_mib,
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
        if fit_rec == "openrouter-free":
            any_ready = [rid for rid, r in rows.items() if r.get("ready")]
            if any_ready:
                failures.append(f"{pid}: recommended openrouter-free (<520 MiB) yet marked {any_ready} ready")
        else:
            rec_row = rows.get(fit_rec)
            if rec_row is None:
                failures.append(f"{pid}: recommended model {fit_rec} missing from cohort fit table")
            elif not rec_row.get("ready") or not rec_row.get("ram_ok"):
                failures.append(
                    f"{pid}: CONTRADICTION — recommended `{fit_rec}` but fit row marked ready={rec_row.get('ready')} ram_ok={rec_row.get('ram_ok')}"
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
        if not entry.get("memory_gate_passed", False):
            failures.append(
                f"{tk}: exceeded memory gate ({entry.get('peak_total_memory_mib', entry.get('peak_rss_mib'))} MiB > {entry.get('memory_gate_mib')} MiB)"
            )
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
    fg_model = boot / "functiongemma-270m-it-UD-Q6_K_XL.gguf"
    lfm3_model = boot / "LFM3-1.7B-GSQ-1GB-IQ4_XS_RCO.gguf"
    bonsai_model = boot / "Ternary-Bonsai-2.5-27B-PTQ1_0.gguf"
    prism_bin = find_prism_server_bin(boot, exe_suffix)
    inkling_model = boot / "Inkling-2-Mini-GSQ-RCO-Q2_K_XL.gguf"

    report: dict[str, Any] = {
        "device": platform.platform(),
    }

    if fg_model.is_file() and server_bin.is_file():
        print("=== Tier 1: Support System Eval (functiongemma-270m-it-UD-Q6_K_XL.gguf, 32k ctx) ===")
        fg_eval = evaluate_model(
            server_bin=server_bin,
            model_path=fg_model,
            alias="functiongemma-270m-it",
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

    out_path = repo_root / "benchmarks" / "local_models_eval_results.json"
    out_path.parent.mkdir(parents=True, exist_ok=True)
    out_path.write_text(json.dumps(report, indent=2) + "\n", encoding="utf-8")
    print(f"\nSaved evaluation report to {out_path}")

    if not gates_ok:
        for failure in failures:
            print(f"[GATE_FAILURE] {failure}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
