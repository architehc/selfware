# Privacy Policy

**Selfware runs on your machine, collects zero analytics or usage telemetry, and makes outbound network connections only to your active LLM endpoint (or zero external hosts in `--offline` mode) and services you explicitly invoke.**

## Default Local-First Guarantees

- **Zero background telemetry or analytics** — Selfware never phones home, checks for updates in the background, collects usage statistics, or embeds third-party analytics SDKs.
- **No account or registration required** — Every CLI, TUI, LSP, and local GGUF feature runs without signing in to any Selfware service.
- **Untrusted repository protection** — Opening an untrusted checkout containing a `selfware.toml` cannot silently redirect your prompts or global API keys to a remote endpoint, nor execute repository hooks or MCP servers, unless you explicitly approve that file with `selfware trust` (or select it explicitly via `-c` / `SELFWARE_CONFIG`).
- **Opt-in OpenTelemetry (OTLP) only** — Diagnostic logs stay on disk by default. OpenTelemetry trace/metric export over the network is disabled unless you explicitly set `OTEL_EXPORTER_OTLP_ENDPOINT` (or configure an OTLP endpoint), and non-loopback OTLP export is blocked whenever `--offline` is active.

## What Stays on Your Machine

- Code analysis, workspace indexing, and local pure-Rust / `llama-server` GGUF inference
- Session checkpoints, memory, trust registry, and audit state (`~/.selfware/`)
- User configuration (`~/.config/selfware/` or `%USERPROFILE%\.config\selfware\`)
- Local logs and cached bootstrap weights (`~/.local/share/selfware/` on Linux, `~/Library/Application Support/selfware/` on macOS, `%LOCALAPPDATA%\selfware\` on Windows)

## When Network Requests Occur

When not running in `--offline` mode, Selfware makes outbound network requests **only** for actions you configure or trigger:

1. **Active LLM endpoint** — When no config file or `SELFWARE_ENDPOINT` override is present, `Config::default()` points `endpoint` to the hosted Selfware inference endpoint (`https://llm.selfware.design/v1`, `model = "deepseek-v4.1-flash"`, with `[agent] max_iterations = 400`), so running tasks without configuring a local endpoint sends prompts and tool context to `https://llm.selfware.design/v1` (with automatic failover to local FunctionGemma / GGUF if unreachable when `agent.auto_offline_fallback = true`). To keep inference strictly on your machine, configure a local loopback `endpoint` (`http://127.0.0.1:8000/v1`, `http://127.0.0.1:11434/v1`, or `http://127.0.0.1:8787/v1` via `selfware boot`, `selfware init`, or `selfware.toml`) or pass `--offline` / `SELFWARE_OFFLINE=1`.
2. **Explicit model or runtime downloads** — Commands that fetch local GGUF weights or runtime packs (such as `selfware boot`, `selfware guide --use`, `selfware models download`, or `selfware init --with-boot-assistant`) download SHA-256-verified artifacts from Hugging Face (`huggingface.co`) or GitHub Releases (`github.com`).
3. **Explicitly configured MCP servers & network tools** — Remote MCP servers you configure and network-capable agent tools (`http_request`, `web_search`, `browser_*`) connect to external hosts only when invoked under your active execution-mode, permission, and SSRF-guardrail policy.
4. **Explicitly configured OTLP collector** — Only if you set `OTEL_EXPORTER_OTLP_ENDPOINT` / OTLP telemetry export.

## Zero-Internet Offline Mode (`--offline`)

Passing `--offline` (or setting `SELFWARE_OFFLINE=1` or `[agent] offline_mode = true`) enforces **loopback-only zero internet egress**:

- Only loopback endpoints (`127.0.0.1`, `::1`, `localhost`) are permitted, activating local FunctionGemma / GGUF fallback when no local server is configured.
- All non-loopback LLM requests (including the default hosted `https://llm.selfware.design/v1` endpoint), Hugging Face / runtime downloads, remote endpoint probes, and non-loopback OTLP exports fail closed before DNS resolution or socket connection (`offline_egress_blocked`).

## Encryption at Rest

Session checkpoints can be encrypted at rest using AES-256-GCM with keys stored in your OS keychain or derived via PBKDF2-HMAC-SHA256 (`100,000` iterations).

## Your Control

- Delete all local Selfware state at any time: `rm -rf ~/.selfware ~/.config/selfware ~/.local/share/selfware` (plus `~/Library/Application Support/selfware` on macOS).
- Audit every line of source code: MIT licensed, with no proprietary telemetry blobs.
