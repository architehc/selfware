# Known Limitations & Model Requirements

Selfware is powerful but not magic. This document explains what works, what doesn't, and what model capabilities are needed for each feature.

## Model Size Requirements by Feature

Not every feature works with every model. Here's what to expect:

| Feature | Minimum Model | Recommended | Notes |
|---------|--------------|-------------|-------|
| Simple file edits | 1.5B | 4B | Basic search/replace |
| Bug fixes (easy) | 4B | 9B | Single-file, clear errors |
| Bug fixes (hard) | 9B | 27B+ | Multi-file, subtle logic |
| Test generation | 4B | 9B | Quality scales with size |
| Refactoring | 9B | 27B+ | Needs architectural understanding |
| Multi-step tasks | 9B | 27B+ | Planning + execution |
| Tool calling (native) | 4B | 9B | Requires backend support (sglang/vllm) |
| Tool calling (XML) | 1.5B | 4B | Works with any backend |
| Swarm coordination | 27B+ | 35B+ | Multiple agents need strong reasoning |
| Evolution engine | 27B+ | 35B+ | Hypothesis generation requires deep understanding |
| Code generation (new project) | 4B | 9B | Templates help weaker models |
| Security audit | 27B+ | 35B+ | Requires security domain knowledge |
| Visual analysis (VLM) | 7B VLM | 30B VLM | Requires vision-capable model |

## What Selfware Cannot Do

### Fundamental Limitations
- **Cannot guarantee correct code** — LLM output is probabilistic, not proven
- **Cannot replace code review** — generated code should always be reviewed by a human
- **Cannot understand business context** — it knows code, not your business requirements
- **Not air-gapped by default, and `--offline` vs `--sandbox` cover two distinct layers** — unless `--offline` (`SELFWARE_OFFLINE=1` or `[agent] offline_mode = true`) is active, Selfware connects to your configured LLM `endpoint` (which defaults in `Config::default()` to `https://llm.selfware.design/v1` only after explicit interactive consent or explicit endpoint configuration; unattended runs without an explicit endpoint choice refuse before making any network request), performs explicit model/runtime/unpack downloads when invoked (`selfware boot`, `selfware models download`, confirmed `selfware unpack` via `registry.ollama.ai`, explicit non-offline npm/Playwright setup, or opt-in `SELFWARE_ALLOW_HF_TOKENIZER_DOWNLOAD=1`), and exposes permission- and SSRF-gated network and shell tools (`http_request`, `web_search`, `browser_*`, `page_control`, `package_*`, `shell_exec`, plus any configured MCP servers). When `--offline` is active, Selfware enforces a **two-layer loopback-only policy** (see [PRIVACY.md](../PRIVACY.md)): (1) cooperative userspace loopback-only zero-egress refuses non-loopback requests (`offline_egress_blocked`) across all built-in HTTP, readiness, `boot`, `guide`, `auto-config`, `doctor` / `llm-doctor`, endpoint-scout, download, OTLP telemetry, package, and browser gates — plus recognized network CLIs, package/runner launchers, inline scripting network imports, scanned workspace scripts, and explicit remote URI arguments across `shell_exec`, interactive `!cmd` passthrough, `pty_shell`, `process_start`, `hooks`, and `MCP` stdio launchers — while propagating cooperative offline flags (`CARGO_NET_OFFLINE=true`, `PIP_NO_INDEX=1`, `npm_config_offline=true`, `PLAYWRIGHT_SKIP_BROWSER_DOWNLOAD=1`, `HF_HUB_OFFLINE=1`, `TRANSFORMERS_OFFLINE=1`); whereas (2) unrecognized local binaries and arbitrary native executables allow through Layer 1, so universal kernel-enforced zero-egress (`connect()` syscall isolation) across arbitrary native binaries, unknown launchers, custom `build.rs` / test executables, or third-party local MCP stdio servers requires OS/container `--sandbox` network-namespace containment (`--sandbox` / `container_run --network none` / `deploy/contained/run-contained.sh`) or an OS network firewall/namespace.
- **No true task decomposition** — the agent runs a ReAct-style tool-use loop with a fixed Plan→Execute template; it does not decompose a goal into a tracked subtask plan. Break large goals into concrete tasks yourself.

### Safety Limitations
- **Cannot prevent all prompt injection** — adversarial inputs may influence the agent
- **Cannot guarantee sandbox escape is impossible** — defense-in-depth, not absolute containment
- **Cannot detect all malicious patterns** — shell command filtering is regex-based, not a full parser
- **Host shell bypasses file path-denies** — allow/deny path globs govern the *file* tools; host `shell_exec` is governed separately (its cwd plus a regex command filter), so a host shell command (e.g. `cat` or `curl` when not offline) can read files or reach network hosts that file-deny globs or tool gates would block. On the host process there is no OS-level sandbox (namespaces/seccomp); containment is cooperative unless you run inside container isolation (`yolo.sandbox = true` or `deploy/contained/run-contained.sh` with `DOCKER-USER` network lockdown). For unattended host runs, stay in Normal mode, pass `--offline` when internet egress is unwanted, and keep secrets out of the working tree.
- **Cannot prevent TOCTOU races in all cases** — mitigated but not eliminated

### Performance Limitations
- **Slow with small models** — 1.5B models may take minutes per response
- **Context window limits** — very large codebases may not fit in context even at 128K tokens
- **Memory usage scales with context** — 128K context on a 27B model needs significant RAM
- **No GPU sharing** — selfware doesn't manage GPU allocation between agents

### Feature Limitations
- **Evolution engine is experimental** — enabled in default builds (`self-improvement` feature), requires careful configuration
- **Computer control is platform-dependent** — full support on macOS, limited on Linux/Windows
- **PTY shell doesn't work on Windows** — uses Unix pseudo-terminals
- **LSP requires language servers installed** — rust-analyzer, pyright, etc. must be on PATH
- **Visual verification requires VLM** — standard text models cannot analyze screenshots
- **`UiFrontend` completion gates require opt-in BrowserStack cloud witnesses, and iOS cannot measure kernel UID socket counters** — UI/frontend mutation tasks (`TaskVerificationScope::UiFrontend`) block completion until a live `VerificationPlane::BrowserStackCloud` (`live_real_device_verified`) device witness with both DOM assertions (`dom_assertions_count > 0`) and healthy video/screenshot frames (`total_healthy_frames > 0`) is recorded at the tip `mutation_sequence` (`browserstack_run` with explicit `browserstack_opt_in: true`, which transmits target build/web artifacts and retrieves screenshots, DOM snapshots, video, and logs from BrowserStack Cloud and is refused under `--offline`; local `--dry-run` / `--audit-dir` inspections are non-gating unless hash-bound to a pinned live run, and FunctionGemma 270M ships `browserstack_opt_in: false` so FG-driven UI tasks require desktop verifier / operator opt-in — see [PRIVACY.md](../PRIVACY.md)). On mobile, Android verifies `0 B` post-lock per-UID TX deltas via `TrafficStats`, whereas the iOS Darwin sandbox does not expose per-UID kernel socket byte counters and therefore reports OS-socket egress as `UNMEASURED (iOS Sandbox)`.

## Weaker Model Tips

If you're running a 4B or smaller model:

1. **Use templates** — `selfware init` with `--template rust` scaffolds the project correctly so the model only fills in business logic
2. **Use Plan Mode** — `/plan` lets the model think before acting, reducing errors
3. **Keep tasks small** — "add a function that does X" works better than "build the entire auth system"
4. **Enable native function calling** — `native_function_calling = true` in config, with sglang/vllm backend. XML parsing is less reliable with small models
5. **Lower max_iterations** — prevent long loops: `max_iterations = 20`
6. **Use the interview mode** — structured questions help the model understand what you want
7. **Check the doctor** — `selfware doctor` ensures your environment is set up correctly

## Benchmark Reproduction

To reproduce the SAB 90/100 score:

```bash
# Requirements:
# - Qwen3-Coder-Next-FP8 on an RTX 6000 Pro 96GB (reference workstation) or H100 80GB / equivalent >=80GB VRAM GPU
# - sglang with native tool calling
# - 131072 context length

# Start the backend
python -m sglang.launch_server \
  --model-path Qwen/Qwen3-Coder-Next-FP8 \
  --context-length 131072 \
  --tool-call-parser qwen \
  --reasoning-parser qwen3 \
  --port 8000

# Configure selfware
cat > selfware.toml << 'EOF'
endpoint = "http://localhost:8000/v1"
model = "Qwen/Qwen3-Coder-Next-FP8"
max_tokens = 65536

[agent]
native_function_calling = true
max_iterations = 400
step_timeout_secs = 600
EOF

# Run the benchmark
export ENDPOINT="http://localhost:8000/v1"
export MODEL="Qwen/Qwen3-Coder-Next-FP8"
export MAX_PARALLEL=6
bash system_tests/projecte2e/run_full_sab.sh
```

Results vary by model, quantization, and context length. The 90/100 score was achieved with:
- Model: Qwen3-Coder-Next-FP8 (FP8 quantization)
- Context: 131072 tokens
- Backend: sglang with native tool calling
- Hardware: RTX 6000 Pro (96 GB VRAM workstation; reproducible on equivalent `>= 80 GB` VRAM GPUs such as H100 80 GB)
- Rounds: 27 rounds, 323 scenario runs (raw per-run logs and screenshots are written locally under `system_tests/projecte2e/reports/<timestamp>/` and live outside the git and crates.io repository)
