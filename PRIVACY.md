# Privacy Policy

**Selfware is local-first by default: it runs on your machine, collects zero analytics or usage telemetry, and makes outbound network connections only to endpoints and services you explicitly configure or invoke.**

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

1. **Configured LLM endpoint** — Defaults to local loopback (`http://127.0.0.1:8000/v1` / `http://127.0.0.1:8787/v1`). Prompts and tool context are sent to a remote provider (such as OpenRouter, OpenAI, or an enterprise gateway) only when you explicitly configure a remote `endpoint`.
2. **Explicit model or runtime downloads** — Commands that fetch local GGUF weights or runtime packs (such as `selfware boot`, `selfware guide --use`, `selfware models pull`, or `selfware init --with-boot-assistant`) download SHA-256-verified artifacts from Hugging Face (`huggingface.co`) or GitHub Releases (`github.com`).
3. **Explicitly configured MCP servers & network tools** — Remote MCP servers you configure and network-capable agent tools (`http_request`, `web_search`, `browser_*`) connect to external hosts only when invoked under your active execution-mode, permission, and SSRF-guardrail policy.
4. **Explicitly configured OTLP collector** — Only if you set `OTEL_EXPORTER_OTLP_ENDPOINT` / OTLP telemetry export.

## Zero-Internet Offline Mode (`--offline`)

Passing `--offline` (or setting `SELFWARE_OFFLINE=1` or `[agent] offline_mode = true`) enforces **loopback-only zero internet egress**:

- Only loopback endpoints (`127.0.0.1`, `::1`, `localhost`) are permitted.
- All non-loopback LLM requests, Hugging Face / runtime downloads, remote endpoint probes, and non-loopback OTLP exports fail closed before DNS resolution or socket connection (`offline_egress_blocked`).

## Encryption at Rest

Session checkpoints can be encrypted at rest using AES-256-GCM with keys stored in your OS keychain or derived via PBKDF2-HMAC-SHA256 (`100,000` iterations).

## Your Control

- Delete all local Selfware state at any time: `rm -rf ~/.selfware ~/.config/selfware ~/.local/share/selfware` (plus `~/Library/Application Support/selfware` on macOS).
- Audit every line of source code: MIT licensed, with no proprietary telemetry blobs.
