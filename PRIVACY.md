# Privacy Policy

**Selfware runs on your machine, collects zero analytics or usage telemetry, and makes outbound network connections only to your active LLM endpoint (or loopback-only harness connections in `--offline` mode; pair with `--sandbox` for kernel-level child-binary syscall containment) and services you explicitly invoke.**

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

| Destination / Host | When Contacted | Blocked in `--offline`? |
|---|---|---|
| `https://llm.selfware.design/v1` (or your configured `endpoint`) | Hosted LLM inference / readiness verification after explicit interactive consent or explicit `--endpoint` / `SELFWARE_ENDPOINT` / saved config selection (unattended runs with no explicit endpoint selection refuse before any network request; `selfware doctor` on an unconfigured install stays local and does not probe this cloud default). | Yes (`offline_egress_blocked` unless loopback) |
| `huggingface.co`, `github.com` | Explicit GGUF model or runtime pack downloads (`selfware boot`, `selfware guide --use`, `selfware models download`, `selfware init --with-boot-assistant`) or opt-in `SELFWARE_ALLOW_HF_TOKENIZER_DOWNLOAD=1` cache misses. | Yes |
| `registry.ollama.ai` (via local `ollama pull`) | Only when you explicitly run and confirm `selfware unpack` with an Ollama backend model pull. | Yes |
| npm registry / Playwright browser download CDN (`registry.npmjs.org`, `playwright.azureedge.net` / Playwright CDN) | Only when you explicitly opt in to browser / Playwright runtime installation or `package_install` outside offline mode. | Yes (`npm_config_offline=true`, `PLAYWRIGHT_SKIP_BROWSER_DOWNLOAD=1`, and offline package/browser tool gates) |
| Configured remote MCP servers, agent HTTP/search/browser tools, or `OTEL_EXPORTER_OTLP_ENDPOINT` | Only when explicitly configured/invoked under active execution-mode, permission, taint-airlock, and SSRF-guardrail policy. | Yes (non-loopback refused) |

1. **Active LLM endpoint** — When no config file or `SELFWARE_ENDPOINT` override is present, `Config::default()` points `endpoint` to the hosted Selfware inference endpoint (`https://llm.selfware.design/v1`, `model = "deepseek-v4.1-flash"`, with `[agent] max_iterations = 400`). Unattended runs without an explicit endpoint choice (`--endpoint`, `SELFWARE_ENDPOINT`, loaded config file, or local/offline selection) refuse execution before making any network request, even if `--model` or `SELFWARE_MODEL` was supplied alone; interactive startup prompts for explicit provider choice before contacting `https://llm.selfware.design/v1` (with automatic failover to local FunctionGemma / GGUF if unreachable when `agent.auto_offline_fallback = true`). To keep inference strictly on your machine, configure a local loopback `endpoint` (`http://127.0.0.1:8000/v1`, `http://127.0.0.1:11434/v1`, or `http://127.0.0.1:8787/v1` via `selfware boot`, `selfware init`, or `selfware.toml`) or pass `--offline` / `SELFWARE_OFFLINE=1`.
2. **Explicit model, runtime, or Ollama unpack downloads** — Commands that fetch local GGUF weights or runtime packs (such as `selfware boot`, `selfware guide --use`, `selfware models download`, or `selfware init --with-boot-assistant`) download SHA-256-verified artifacts from Hugging Face (`huggingface.co`) or GitHub Releases (`github.com`). Running and confirming `selfware unpack` with an Ollama target invokes `ollama pull`, which contacts `registry.ollama.ai`.
3. **Cache-only Hugging Face tokenizer boundary (opt-in `SELFWARE_ALLOW_HF_TOKENIZER_DOWNLOAD=1`)** — Token estimation (`src/token_count.rs`) and `ApiClient::new` BPE warmup resolve model-family `tokenizer.json` files **strictly from your local Hugging Face cache by default** (`HF_HUB_CACHE` / `~/.cache/huggingface/hub/`), falling back locally to the embedded `tiktoken` (`cl100k_base`) BPE estimator with **zero** outbound requests to `huggingface.co` on a cache miss. Selfware only fetches a missing `tokenizer.json` if you explicitly set `SELFWARE_ALLOW_HF_TOKENIZER_DOWNLOAD=1` (and neither `--offline`, `SELFWARE_OFFLINE`, nor `HF_HUB_OFFLINE` is active), forwarding `HF_TOKEN` / `HUGGING_FACE_HUB_TOKEN` **strictly to `https://huggingface.co` only** (never to custom mirrors or cross-host redirects) and logging an explicit `INFO` disclosure with the scrubbed `GET` URL.
4. **Opt-in Phi Web Panel speech proxy (`src/evolve/server/speech.rs`)** — Disabled by default; only active when you explicitly set both `SELFWARE_PHI_TTS_ENDPOINT` and `SELFWARE_PHI_TTS_TOKEN` and invoke speech actions in the Phi Web Panel, bridging strictly to an authenticated local HTTP loopback IP speech worker (`no_proxy`, redirects disabled).
5. **Explicitly configured MCP servers & network-capable agent/browser/package tools** — Remote MCP servers you configure and network-, browser-, or package-capable agent tools (`http_request`, `web_search`, `browser_*`, `page_control`, `package_*`, `shell_exec`, including explicit non-offline npm / Playwright browser setup) connect to external hosts only when invoked under your active execution-mode, permission, taint-airlock, and SSRF-guardrail policy.
6. **Explicitly configured OTLP collector** — Only if you set `OTEL_EXPORTER_OTLP_ENDPOINT` / OTLP telemetry export.

## Zero-Internet Offline Mode (`--offline`)

Passing `--offline` (or setting `SELFWARE_OFFLINE=1` or `[agent] offline_mode = true`) enforces a **two-layer loopback-only offline policy**:

- **Layer 1 — Cooperative userspace harness & CLI zero-egress enforcement (all platforms, unprivileged)**:
  - Only loopback endpoints (`127.0.0.1`, `::1`, `localhost`) are permitted across every built-in HTTP, URL, readiness, `boot`, `guide`, `auto-config`, `doctor` / `llm-doctor`, endpoint-scout, package, browser, interpreter, and launcher gate, activating local FunctionGemma / GGUF fallback when no local server is configured.
  - Non-loopback requests are refused fail-closed (`offline_egress_blocked`) before HTTP client construction, DNS resolution, config writes, or socket creation across **LLM inference & readiness/doctor probes** (including the default hosted `https://llm.selfware.design/v1` endpoint), **boot/model/Ollama/Playwright/tokenizer downloads** (overriding `SELFWARE_ALLOW_HF_TOKENIZER_DOWNLOAD=1`), **OTLP telemetry**, **network-capable agent tools** (`http_request`, `web_search`, `vision_analyze`, `browser_*`, `page_control`, `package_*`, `git_push`, `container_pull`, `compose_up`, and `container_run` forced to `--network none --pull never`), **and built-in command/interpreter launchers** (`shell_exec`, interactive `!cmd` shell passthrough, `pty_shell`, `process_start`, `hooks`, and `MCP` stdio launchers).
  - Spawned child processes (`cargo_*`, `package_*`, `shell_exec`, interactive `!cmd`, `pty_shell`, `process_start`, `hooks`, and `MCP` stdio servers) automatically receive cooperative offline registry/hub environment flags (`CARGO_NET_OFFLINE=true` plus `cargo --offline`, `PIP_NO_INDEX=1`, `npm_config_offline=true`, `PLAYWRIGHT_SKIP_BROWSER_DOWNLOAD=1`, `HF_HUB_OFFLINE=1`, `TRANSFORMERS_OFFLINE=1`).
- **Layer 2 — OS / container network-namespace containment (`--sandbox` / container execution)**:
  - Cooperative userspace gates cannot intercept raw `connect()` syscalls made directly by arbitrary native executables, unknown launchers, custom `build.rs` scripts, compiled test binaries, or third-party local MCP stdio servers. Universal zero-egress containment across arbitrary native binaries therefore requires OS/container `--sandbox` network-namespace isolation (`--sandbox` / `container_run --network none` / `deploy/contained/run-contained.sh`) or an OS-level network firewall/namespace.

## Encryption & Integrity at Rest

Selfware uses distinct at-rest storage protections for named chat transcripts versus resumable task checkpoints:

- **Named chat stores (`SavedChat` / `ChatStore`) — keychain-backed AES-256-GCM with lazy 256-bit OS keychain key provisioning and owner-only redacted fallback**: When you run `/chat save` (or save via `ChatStore` under `~/.local/share/selfware/chats/<name>.json`, `~/Library/Application Support/selfware/chats/` on macOS, or `%LOCALAPPDATA%\selfware\chats\` on Windows), Selfware checks the OS keychain (`keyring` service `selfware`) for an existing chat-encryption master key and **lazily generates and persists a random 256-bit master key in the OS keychain on the first encrypted chat save** when no key pre-exists. Named transcripts are then encrypted at rest with **AES-256-GCM** (`EncryptionManager`, derived via PBKDF2-HMAC-SHA256 with `100,000` iterations and per-installation `encryption_salt`, reporting `ChatSaveStatus::Encrypted`). On headless systems without an available keyring daemon, `ChatStore` logs an explicit warning (`ChatSaveStatus::Plaintext`) and falls back to owner-only (`0700` directory / `0600` file) secret-redacted JSON rather than silently claiming encryption.
- **Resumable task checkpoints (`TaskCheckpoint` / `.delta.jsonl`) — secret-redacted, HMAC-SHA256 signed plaintext JSON / zstd**: Crash-recovery and resumable task checkpoints stored in `~/.local/share/selfware/checkpoints/` (or `<workspace>/.selfware/checkpoints/`) are **not** AES-256-GCM encrypted. Instead, they pass through secret redaction prior to serialization, are written with owner-only permissions (`0700` directories / `0600` files on Unix) as plaintext JSON or zstd-compressed JSON envelopes (plus `.delta.jsonl` journals), and are authenticated with SHA-256 + a local 32-byte **HMAC-SHA256** key (`checkpoint_hmac_key`) to detect corruption or tampering before `selfware resume`.

## Your Control

- **Delete all local Selfware state, keychain credentials, and cached tokenizers at any time**:
  - **Filesystem state & weights**: `rm -rf ~/.selfware ~/.config/selfware ~/.local/share/selfware` (plus `~/Library/Application Support/selfware` on macOS, or `%USERPROFILE%\.selfware`, `%USERPROFILE%\.config\selfware`, and `%LOCALAPPDATA%\selfware` on Windows).
  - **OS keychain encryption & API keys** (`selfware` chat-encryption master key and all endpoint-scoped `selfware-api-key` credentials — note that API keys are stored per endpoint origin/account, so iterate until all entries for `selfware-api-key` are removed):
    - macOS: `while security delete-generic-password -s selfware >/dev/null 2>&1; do :; done` and `while security delete-generic-password -s selfware-api-key >/dev/null 2>&1; do :; done`
    - Linux (`libsecret`): `secret-tool clear service selfware` and `secret-tool clear service selfware-api-key`
    - Windows (PowerShell / `cmd.exe`): `cmdkey /list | Select-String -Pattern 'Target:\s*(.*selfware.*)' | ForEach-Object { cmdkey /delete:($_.Matches[0].Groups[1].Value.Trim()) }` (or in `cmd.exe`: `for /f "tokens=1,2*" %A in ('cmdkey /list ^| findstr /i "selfware"') do @if /i "%A"=="Target:" cmdkey /delete:%C`)
  - **Hugging Face tokenizer cache** (if populated by HF tools or opt-in `SELFWARE_ALLOW_HF_TOKENIZER_DOWNLOAD=1`): `~/.cache/huggingface/hub/` (or `$HF_HUB_CACHE`).
- Audit every line of source code: MIT licensed, with no proprietary telemetry blobs.
