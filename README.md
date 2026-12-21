<p align="center">
  <img src="assets/logo/selfware-seal.png" alt="Selfware Wax Seal Logo (selfware.design)" width="172" />
</p>

<h1 align="center">Selfware</h1>

<p align="center">
  <a href="https://github.com/sponsors/architehc"><img src="https://img.shields.io/badge/Sponsor-%E2%9D%A4-pink?logo=github" alt="Sponsor" /></a>
  <a href="https://crates.io/crates/selfware"><img src="https://img.shields.io/crates/v/selfware.svg" alt="Crates.io" /></a>
  <a href="https://github.com/architehc/selfware/actions/workflows/ci.yml"><img src="https://github.com/architehc/selfware/actions/workflows/ci.yml/badge.svg" alt="CI" /></a>
  <a href="https://opensource.org/licenses/MIT"><img src="https://img.shields.io/badge/License-MIT-yellow.svg" alt="License: MIT" /></a>
  <a href="https://codecov.io/gh/architehc/selfware"><img src="https://codecov.io/gh/architehc/selfware/branch/main/graph/badge.svg" alt="codecov" /></a>
</p>

```
       /\___/\
      ( o   o )    ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━
      (  =^=  )    selfware — Your Personal AI Workshop
       )     (     Software you own. Software that knows you.
      (       )    Software that lasts.
     ( |     | )   ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━
      \|     |/
```

An **agentic coding harness** for LLMs that's **local-first, cloud-compatible** — run it entirely on your own hardware (vLLM, SGLang, Ollama, llama.cpp, LM Studio), or point it at any OpenAI-compatible cloud endpoint (e.g. OpenRouter's Nemotron 3 Ultra free tier) with a single config file. 70+ tools, multi-agent swarm, evolution engine, hooks, MCP integration, LSP intelligence, ZED extension, TUI dashboard, and a fox mascot.

> **TL;DR** — Point it at any OpenAI-compatible endpoint (vLLM, Ollama, llama.cpp, LM Studio), give it a task, and watch it work a tool-use (ReAct) loop — reading, editing, running tests, and committing. A lightweight Plan→Execute phase structures each run; it is not a full task decomposer, so scope large goals into concrete tasks. Then let the evolution engine iterate.

---

## What It Looks Like

### Interactive Chat (`selfware chat`)

```
╭─── selfware workshop ────────────────────────────────────╮
│                                                           │
│   /\___/\                                                 │
│  ( o   o )  Welcome to your workshop!                     │
│  (  =^=  )  What shall we tend to today?                  │
│   )     (                                                 │
│                                                           │
│  you> Add unit tests for the auth module                  │
│                                                           │
│  🌿 Planning...                                           │
│  🔍 Reading src/auth/mod.rs                               │
│  ✍️  Writing tests/auth_test.rs                            │
│  🧪 Running cargo test... 12 passed                       │
│  📦 Committing: "Add 12 unit tests for auth module"       │
│                                                           │
│  🌸 BLOOM — Task complete!                                │
╰───────────────────────────────────────────────────────────╯
```

### TUI Dashboard (`selfware --tui`)

```
┌─ Selfware Dashboard ──────────────────────────────────────────────┐
│ ┌─ Agent Status ─────────┐  ┌─ Token Usage ──────────────────┐   │
│ │ State: WORKING         │  │ ████████████░░░░ 75% (37k/50k) │   │
│ │ Tool:  file_edit       │  │ Budget remaining: 13,000 tokens │   │
│ │ Step:  7 / 400         │  └─────────────────────────────────┘   │
│ │ Time:  2m 34s          │                                        │
│ └────────────────────────┘  ┌─ Digital Garden ───────────────┐   │
│ ┌─ Message Stream ───────┐  │ src/                           │   │
│ │ Reading auth/mod.rs... │  │  🌳 mod.rs      [THRIVING]    │   │
│ │ Found 3 functions      │  │  🌿 handler.rs  [GROWING]     │   │
│ │ Writing test file...   │  │  🌱 utils.rs    [SEEDLING]    │   │
│ │ Running tests...       │  │                                │   │
│ └────────────────────────┘  └────────────────────────────────┘   │
└───────────────────────────────────────────────────────────────────┘
```

### Evolution Engine (`selfware evolve`)

```
╭─── Evolution Daemon ──────────────────────────────────────╮
│                                                           │
│  Generation 1 / 3                                         │
│  ├─ Hypothesis 1: Cache token lookups     → 🌸 BLOOM     │
│  ├─ Hypothesis 2: Optimize FIM joining    → 🌸 BLOOM     │
│  ├─ Hypothesis 3: Refactor parse logic    → ❄️  FROST     │
│  └─ Hypothesis 4: Inline hot path         → 🌸 BLOOM     │
│                                                           │
│  SAB Fitness: 50 → 60 (+10.0)                            │
│  Committed: "Gen 1 BLOOM: Cache token lookups"            │
│                                                           │
│  3/4 edits applied · 3/3 compiled · 3/3 tests passed     │
╰───────────────────────────────────────────────────────────╯
```

### Multi-Agent Swarm (`selfware multi-chat`)

```
╭─── Swarm: 4 agents active ───────────────────────────────╮
│                                                           │
│  🏗️  Architect  → Designing module structure              │
│  💻 Coder      → Implementing auth handler                │
│  🧪 Tester     → Writing integration tests                │
│  🔍 Reviewer   → Reviewing PR #42                         │
│                                                           │
│  Progress: ████████████████░░░░ 80%                       │
╰───────────────────────────────────────────────────────────╯
```

### Read-only Artifact Harness (`selfware artifact-harness`)

For repository analysis that benefits from narrow per-file contexts, the
artifact harness activates a bounded set of relevant files and runs tool-free
model calls against sanitized, hash-bound snapshots:

```bash
selfware artifact-harness "trace cache invalidation across the request path"
selfware artifact-harness "review the parser" --rounds 3 --max-artifacts 6
# Required when the configured model endpoint is not loopback:
selfware artifact-harness "review the parser" --allow-remote-source-egress
```

Reported findings need exact source evidence. Later rounds receive only
broker-generated coordination metadata; model prose and source quotes never
travel between workers. Remote endpoints are denied unless source egress is
explicitly authorized. The harness cannot edit files, run commands, or declare
a coding task verified. Secure artifact traversal is currently Unix-only. See
[the architecture and security model](docs/artifact-harness.md).

---

## Quick Start

> ### ⚡ Fastest path — local backend or setup wizard
>
> [Install Selfware](#1-install-selfware), point it at your OpenAI-compatible
> backend (`selfware init` or `selfware unpack`), and run:
>
> ```bash
> cd ~/my-project
> selfware -m auto-edit run "add a docstring to main.py"
> ```
>
> `-m auto-edit` lets the agent apply edits without prompting; drop it (or use
> `selfware chat`) to confirm each change yourself. Non-interactive runs (stdin
> not a terminal, e.g. CI) in the default `normal` mode run read-only tools and
> read-only shell commands (`ls`, `grep`, `git log`, …), so a read-only review
> (`selfware -p "review src/ — do not change code"`) needs no write permission;
> the first call that would need a confirmation (a write, a build or test run,
> network or git change) stops the run before it executes, with exit code `6`
> and the tool named.
> `selfware llm-doctor` checks your endpoint configuration and capabilities, and
> [Built-in Model Profiles](#built-in-model-profiles) lists the tuned defaults
> for supported model families.

> ### ☁️ Hosted alternative — OpenRouter + Nemotron 3 Ultra (free tier)
>
> Want a different frontier model with **no local server**?
> Point it at [OpenRouter](https://openrouter.ai) and run Nemotron 3 Ultra on the
> **free tier** — all you provide is an API key, no credits needed.
>
> **1. Get a key** at <https://openrouter.ai/keys> (starts with `sk-or-...`).
>
> **2. Create `~/.config/selfware/config.toml`** (works from any directory):
>
> ```toml
> endpoint = "https://openrouter.ai/api/v1"
> model    = "nvidia/nemotron-3-ultra-550b-a55b:free"   # free tier; drop ":free" for the paid variant
> max_tokens      = 65536          # free-tier completion cap
> context_length  = 1000000        # Nemotron 3 Ultra free tier serves 1M tokens
> temperature     = 1.0
>
> [agent]
> native_function_calling = true   # Nemotron 3 Ultra supports OpenAI tool calling
>
> [safety]
> allowed_paths = ["./**", "~/**", "/tmp/**"]
> ```
>
> **3. Provide the key** (either way works):
>
> ```bash
> export SELFWARE_API_KEY="sk-or-..."     # preferred; or:
> #   add  api_key = "sk-or-..."  to the [top] of config.toml and `chmod 600` it
> ```
>
> **4. Validate it works — run this first:**
>
> ```bash
> selfware llm-doctor
> ```
>
> A healthy setup prints `[PASS] api_key present`, `[PASS] endpoint reachable`,
> `Model: nvidia/nemotron-3-ultra-550b-a55b:free`, and a passing connection + tool-calling test. Then just:
>
> ```bash
> cd ~/my-project
> selfware chat                      # or:  selfware -p "add a docstring to main.py"
> ```
>
> <details><summary><b>Troubleshooting — if something doesn't work</b></summary>
>
> | Symptom | Cause & fix |
> |---------|-------------|
> | `api_key: no key found` / 401 Unauthorized | Key not seen. `export SELFWARE_API_KEY=sk-or-...` in the shell you run from, or put `api_key=` in `config.toml`. Precedence: `SELFWARE_API_KEY` env → OS keyring → config file. |
> | `endpoint … not reachable` | No network / wrong URL. It must be exactly `https://openrouter.ai/api/v1` (no trailing `/chat/completions`). |
> | `model not found` / 400 | Check the exact slug at <https://openrouter.ai/models> — e.g. `nvidia/nemotron-3-ultra-550b-a55b:free` (the `:free` suffix is part of the slug). |
> | `429 / rate limited` | Free-tier throughput caps (requests per minute/day). Wait and retry, or switch to the paid slug (`nvidia/nemotron-3-ultra-550b-a55b`, no `:free`) after adding credit at <https://openrouter.ai/credits>. |
> | Config isn't picked up | Discovery order: `--config <file>` → `SELFWARE_CONFIG` env → `./selfware.toml` (cwd) → `~/.config/selfware/config.toml`. Run `selfware config show` to see the effective config + where each value came from. |
> | Slow output (a few tok/s) | Normal on the free tier — shared capacity. Interactive `chat` is fine; long autonomous runs will take a while (the paid variant is faster). |
> | Context seems trimmed despite a 1M model | That's the **OpenRouter provider's** own limit, not Selfware (Selfware honors `context_length`). Providers for the same model differ — see them at `https://openrouter.ai/models` → the model's *Providers* tab. The `provider` block in the response tells you who served you. |
> | Headless `-p` stops with *"requires confirmation …"* (exit code 6) | In the default `normal` mode a headless run executes read-only tools and read-only shell commands only; the first write, build/test run, network or git call stops it before it runs. Add `-m auto-edit` (file edits) or `-m yolo` (all tools), or use interactive `selfware chat` and confirm each edit. |
> | `FAKE_COMPLETE` / "produced final answer but executed 0 mutating calls" | The model answered in prose instead of editing. Add `--yolo` (headless), keep `native_function_calling = true`, and phrase the task as a concrete change ("edit X to do Y"), not a question. |
> | `NONTERM_PROSE_NO_TOOL` / "kept describing intent without using tools" | The model narrated instead of calling a tool. Make sure `native_function_calling = true`, keep `selfware` up to date (older builds mis-detected some models' `**FILES:**` planning headers), and give a concrete, single-goal task. Re-run — recovery usually proceeds. |
>
> Still stuck? `selfware llm-doctor` prints a step-by-step diagnosis, and
> `selfware config show` shows exactly which config file and key source are in effect.
> </details>

> **Other free hosted options.** Any OpenRouter `:free` slug works the same way —
> e.g. Thinking Machines' Inkling (1M context, tool calling):
>
> ```toml
> endpoint = "https://openrouter.ai/api/v1"
> model    = "thinkingmachines/inkling:free"
> max_tokens      = 262144         # free-tier completion cap
> context_length  = 1000000
> temperature     = 1.0
>
> [agent]
> native_function_calling = true
> ```
>
> Browse the full free list at <https://openrouter.ai/models?q=%3Afree>.

> ### 🌱 Zero-key cold start & hardware-guided setup (`selfware boot`)
>
> Starting fresh with **no API key and no local server configured**? Run:
>
> ```bash
> selfware boot          # Guided recipe-card wizard (cloud, Ollama, MLX, vLLM, or bundled GGUF)
> selfware models fit    # Probe CPU/RAM/VRAM/disk and see which local cohort tier fits
> selfware boot --chat   # Offline hardware-aware setup Q&A with FunctionGemma 270M (<1 GiB RAM)
> ```
>
> `selfware boot --chat` runs Google **FunctionGemma 270M IT**
> (`functiongemma-270m-it-UD-Q6_K_XL.gguf`, 273 MB GGUF, ~476 MiB RSS, 32k context)
> via a SHA-256-verified `llama-server` runtime pack on `127.0.0.1:8787`, injecting a
> live **Measured Machine & Capability Brief** (`/hardware`, `/fit`, `/download`,
> `/capabilities`). FunctionGemma 270M is an onboarding and single-tool routing
> assistant, not a coding model: configurations always come from deterministic
> recipe cards (`selfware boot --cards`), never raw model prose, and
> `selfware llm-doctor` mechanically verifies the resulting setup.

### 1. Install Selfware

**Option A: Install via Cargo from crates.io (verified live today)**

Compiling from crates.io works across all published releases with locked dependency resolution. On Debian/Ubuntu, install the native build packages first:

```bash
sudo apt-get update && sudo apt-get install -y \
  pkg-config libssl-dev cmake libdbus-1-dev \
  libxcb1-dev libxcb-randr0-dev libxcb-shm0-dev libxcb-composite0-dev
```

```bash
# Install the published crate with locked Cargo.lock dependencies (recommended today)
cargo install selfware --locked

# Or install the latest unreleased main branch:
cargo install --git https://github.com/architehc/selfware --locked
```

**Option B: Signed prebuilt binary installer (`v0.9.23+` GitHub Releases)**

Starting in `v0.9.23`, published GitHub Releases attach standalone `install.sh` / `install.ps1` installers alongside `SHA256SUMS` and Sigstore `cosign` keyless OIDC signatures (`.sig` / `.pem`, signed by `release.yml`), verifying both the `SHA256SUMS` digest and the Sigstore certificate before extracting any archive (unless an explicit `--allow-unverified-cosign` / `--allow-unverified` opt-out is supplied).

> **Installer prerequisites (`scripts/install.sh` — Linux & macOS):** `curl`, `tar` (or `unzip` on macOS `.zip` archives), `sha256sum` or `shasum`, and [Sigstore `cosign`](https://docs.sigstore.dev/cosign/system_config/installation/) **v2+** (`cosign verify-blob` keyless OIDC signature verification). On minimal hosts without `cosign`, pass an explicit caller-pinned `--sha256 <64-hex-sha256>` together with `--allow-unverified-cosign`.
>
> **Installer prerequisites (`scripts/install.ps1` — Windows x86_64):** Windows 10/11 or Windows Server 2019+ (`x86_64`), Windows PowerShell 5.1+ (`powershell.exe`) or PowerShell 7+ (`pwsh`), TLS 1.2 outbound HTTPS to GitHub Releases (`api.github.com` / `github.com`), built-in `Get-FileHash` (`Microsoft.PowerShell.Utility`) and `Expand-Archive` (`Microsoft.PowerShell.Archive`), and `cosign.exe` **v2+** on `PATH` for Sigstore OIDC signature verification (or pass an explicit `-Sha256 <64-hex>` with `-AllowUnverifiedCosign`; for air-gapped `-FromArchive <zip>` installs without reachable checksum/signature manifests, pair `-Sha256 <64-hex>` + `-AllowUnverifiedCosign` or explicit `-AllowUnverified`).

```bash
# Linux & macOS — tag-pinned download + SHA256SUMS + cosign verification for v0.9.23+:
TAG="v0.9.23"
BASE="https://github.com/architehc/selfware/releases/download/${TAG}"
curl -fsSLO "${BASE}/install.sh" \
     -fsSLO "${BASE}/SHA256SUMS" \
     -fsSLO "${BASE}/SHA256SUMS.sig" \
     -fsSLO "${BASE}/SHA256SUMS.pem"
cosign verify-blob \
  --signature SHA256SUMS.sig \
  --certificate SHA256SUMS.pem \
  --certificate-oidc-issuer https://token.actions.githubusercontent.com \
  --certificate-identity-regexp "^https://github\.com/architehc/selfware/\.github/workflows/release\.yml@refs/tags/${TAG}$" \
  SHA256SUMS
grep "  install.sh$" SHA256SUMS | (sha256sum -c - 2>/dev/null || shasum -a 256 -c -)
less install.sh   # inspect before running
bash install.sh --version "${TAG}"

# Or fetch from /releases/latest/download/install.sh once a v0.9.23+ release with installer assets is published
# (optionally pairing --sha256 <64-hex-sha256>, plus --allow-unverified-cosign if cosign v2+ is not installed):
curl -fsSLo install.sh https://github.com/architehc/selfware/releases/latest/download/install.sh
less install.sh
bash install.sh \
  --version v0.9.23 \
  --sha256 <64-hex-sha256>
```

```powershell
# Windows PowerShell (x86_64 — tag-pinned v0.9.23+ download + SHA256SUMS + cosign OIDC verification):
$Tag = "v0.9.23"
$Base = "https://github.com/architehc/selfware/releases/download/$Tag"
foreach ($Asset in @("install.ps1", "SHA256SUMS", "SHA256SUMS.sig", "SHA256SUMS.pem")) {
  Invoke-WebRequest -Uri "$Base/$Asset" -OutFile $Asset
}
cosign.exe verify-blob `
  --signature SHA256SUMS.sig `
  --certificate SHA256SUMS.pem `
  --certificate-oidc-issuer https://token.actions.githubusercontent.com `
  --certificate-identity-regexp "^https://github\.com/architehc/selfware/\.github/workflows/release\.yml@refs/tags/$Tag$" `
  SHA256SUMS
$Expected = (Select-String -Path .\SHA256SUMS -Pattern "  install\.ps1$").Line.Split(" ")[0]
if ((Get-FileHash .\install.ps1 -Algorithm SHA256).Hash.ToLower() -ne $Expected.ToLower()) { throw "install.ps1 SHA-256 mismatch" }
Get-Content .\install.ps1 | Out-Host -Paging   # inspect before running
.\install.ps1 -Version $Tag

# Or fetch from /releases/latest/download/install.ps1 on v0.9.23+ releases:
Invoke-WebRequest -Uri https://github.com/architehc/selfware/releases/latest/download/install.ps1 -OutFile install.ps1
.\install.ps1 -Version v0.9.23
```

> **Release tag note:** Standalone `install.sh` / `install.ps1` release assets and signed `SHA256SUMS` manifests are attached starting in `v0.9.23`. `/releases/latest/download/install.sh` (`install.ps1`) only resolves when the latest published GitHub Release is `v0.9.23` or newer (older pre-`v0.9.23` source-only tags do not attach standalone installer scripts, and `/releases/download/v0.9.23/...` resolves once tag `v0.9.23` is published on GitHub Releases). Before `v0.9.23` is published — or on hosts targeting older tags — use `cargo install selfware --locked` (Option A), build from source (Option C), or run `scripts/install.sh --from-archive` / `scripts/install.ps1 -FromArchive` against a locally built archive.

| Platform | Architecture | Release Archive (verified via `SHA256SUMS` + `.sig`/`.pem`) |
|----------|--------------|-------------------------------------------------------------|
| **Linux** | x86_64 (Intel/AMD) | [selfware-linux-x86_64.tar.gz](https://github.com/architehc/selfware/releases/latest) |
| **Linux** | aarch64 (ARM64) | [selfware-linux-aarch64.tar.gz](https://github.com/architehc/selfware/releases/latest) |
| **macOS** | Apple Silicon (M1–M4) | [selfware-macos-aarch64.zip](https://github.com/architehc/selfware/releases/latest) |
| **macOS** | Intel | [selfware-macos-x86_64.zip](https://github.com/architehc/selfware/releases/latest) |
| **Windows** | x86_64 | [selfware-windows-x86_64.zip](https://github.com/architehc/selfware/releases/latest) |

**Option C: Build from source**

```bash
# Native build dependencies (Debian/Ubuntu) — as above
sudo apt-get update && sudo apt-get install -y \
  pkg-config libssl-dev cmake libdbus-1-dev \
  libxcb1-dev libxcb-randr0-dev libxcb-shm0-dev libxcb-composite0-dev

git clone https://github.com/architehc/selfware.git
cd selfware
cargo build --release
./target/release/selfware --help
```

> The default Cargo feature set (`default = ["tui", "resilience", "execution-modes", "log-analysis", "self-improvement", "consolidation"]`) already includes the TUI dashboard, resilience, execution modes, log analysis, evolution/self-improvement, and memory consolidation modules — no extra `--features` flags are needed for standard builds. Pass `--features extras` to additionally enable optional benchmark, hot-reload, native screen-capture, and OpenTelemetry/Prometheus telemetry modules (`hot-reload`, `vlm-bench`, `bench-harness`, `telemetry`, `screen-capture`), or `--features redis` for the optional Redis workflow-state backend. Release archives build with `--features extras,vendored-openssl`; running the `integration` or `system-tests` suites requires their external services.

**Option D: Docker**

```bash
docker build --build-arg SELFWARE_GIT_SHA="$(git rev-parse --short=12 HEAD)" -t selfware .
docker run --rm -it -v "$(pwd):/workspace" -w /workspace selfware chat
```

### 2. Find the Right Model for Your Hardware

#### Hardware-to-Capability User Guide

Selfware ships built-in hardware probing, GGUF header preflight, and deterministic memory budgeting (`Total Memory = Model Weights + KV Cache + Compute Headroom`, using `-np 1 --no-repack`, `q8_0` KV up to `128k`, `q4_0` KV at `256k`, and bounded sliding-window attention `LLAMA_ARG_SWA_FULL=0` on looped MoE models):

```bash
selfware engine probe                                     # Detect CPU ISA, RAM/cgroup limits, Metal/CUDA/ROCm/Vulkan
selfware models fit                                       # Check all 4 local cohort tiers + speed/context/scope brief
selfware engine plan ternary-bonsai-2.5-27b-ptq1          # Show exact runtime pack, GPU layers, KV dtype, and server flags
selfware engine preflight ./path/to/model.gguf --ctx 32768 # Constant-memory GGUF v3 header & F16/Q8_0/Q4_0 KV budget
selfware boot --chat                                      # Interactive hardware-guided setup Q&A (FunctionGemma 270M)
```

| Usable Hardware Budget | Recommended Tier & Model ID | Memory Math (`Weights + KV + Headroom`) | Context Window | Expected Speed Tier | Realistic Task Scope |
|------------------------|-----------------------------|-----------------------------------------|----------------|---------------------|----------------------|
| **`< 520 MiB` free RAM** (micro VPS / tight cgroup) | **Remote fallback** (`openrouter-free` / `selfware-design`) | `0 MiB` local VRAM (local neural inference refused `< 520 MiB`) | Up to `1M` | Provider-dependent | Full multi-file repository engineering via cloud or LAN (`ollama`, `vllm`, `sglang`) |
| **`>= 520 MiB` RAM** (`< 1 GiB` tier) | **Tier 1: `boot-assistant`** (FunctionGemma 270M `UD-Q6_K_XL`) | `273 MB` weights + `q8_0` KV + headroom ≈ **`476–520 MiB`** | `32k` | Ultra-fast (`80–240+ tok/s` CPU/Metal) | Offline setup Q&A (`boot --chat`), `/endpoint scout`, single-tool routing (**not** multi-file coding) |
| **`>= 1,580 MiB` RAM** (`< 2 GiB` tier; `4–8 GiB` laptops/containers) | **Tier 2: `lfm3-1.7b-gsq-1gb`** (or `lfm3-1.7b-gsq-slq` `1.59 GB`) | `1.00 GB` weights + KV + headroom ≈ **`1,580–2,000 MiB`** (`256k` `q4_0` ≈ `1.95 GiB` RSS) | `64k` / `128k` / **`256k`** | Fast (`25–85 tok/s` CPU · `90–220+ tok/s` GPU) | Single-file edits, focused bug fixes, shell/git tool routing, long-context repo Q&A |
| **`>= 7,600 MiB` VRAM / unified** (or `8+` core CPU w/ `>= 12 GiB` free RAM) | **Tier 3: `ternary-bonsai-2.5-27b-ptq1`** (PrismML `PTQ1_0` via `PrismML-Eng/llama.cpp`) | `5.58 GiB` weights + `32k` `q8_0` KV + headroom ≈ **`7,450–7,700 MiB`** (`< 8 GiB`) | `16k` / `32k` / `64k` | Moderate GPU (`20–55 tok/s`) · Slow CPU (`4–12 tok/s`) | Multi-file debugging, grounded code reviews, structured tool chains, medium-horizon tasks |
| **`>= 10,900 MiB` VRAM** (`12+ GiB` GPU) or **`16+ GiB` unified RAM** (or `8+` core CPU w/ `>= 16 GiB` free RAM) | **Tier 4: `inkling-2-mini-gsq-rco-q2k-xl`** (looped sparse MoE `128E/8A`, bounded SWA) | `9.12 GiB` weights + bounded SWA KV + headroom ≈ **`10,900–11,600 MiB`** | `32k` / `64k` / `128k` | Fast sparse MoE (`45–130+ tok/s` GPU · `12–30 tok/s` CPU) | Flagship local multi-file repository engineering, test-driven debugging, autonomous refactoring |

Switch tiers live inside the TUI with `/endpoint upgrade <gemma|lfm3|lfm3-256k|slq|bonsai|inkling>` or fail over automatically across local/LAN/cloud servers (`ollama`, Apple Silicon `mlx_lm.server` via `local-mlx`, `vllm`, `sglang`, `lmstudio`) with `/endpoint scout`.

Want to explore hundreds of third-party HuggingFace models beyond the built-in 4-tier cohort? **[llmfit](https://github.com/AlexsJones/llmfit)** also detects your hardware and scores general models:

```bash
# Install llmfit
cargo install llmfit

# See what your hardware can run
llmfit recommend
```

![llmfit demo](https://github.com/AlexsJones/llmfit/raw/main/demo.gif)

llmfit scans your VRAM, RAM, and CPU, then scores hundreds of models on Quality, Speed, Fit, and Context. It supports multi-GPU setups and MoE architectures out of the box.

> **Tip:** Use `llmfit recommend --json` for machine-readable output, or `llmfit plan "Qwen3.5-27B" --context 32768` to check if a specific model fits.

### 3. Download a Model

We recommend **[Qwen3.5](https://huggingface.co/collections/Qwen/qwen35)** models — they have excellent instruction following, native tool calling, and thinking/reasoning capabilities that selfware leverages.

**Recommended models by hardware:**

| Your GPU | Model | Download | Context |
|----------|-------|----------|---------|
| **2x RTX 4090** (48 GB) | Qwen3.5-27B-FP8 | [Qwen/Qwen3.5-27B-FP8](https://huggingface.co/Qwen/Qwen3.5-27B-FP8) | Up to 1M |
| **RTX 4090** (24 GB) | Qwen3-Coder-Next GGUF Q4 | [unsloth/Qwen3-Coder-Next-GGUF](https://huggingface.co/unsloth/Qwen3-Coder-Next-GGUF) | 32–128K |
| **RTX 4090** (24 GB) | Qwen3.5-27B-AWQ (4-bit) | [Qwen/Qwen3.5-27B-AWQ](https://huggingface.co/Qwen/Qwen3.5-27B-AWQ) | 32–64K |
| **RTX 3090 / 4070** (16+ GB) | Qwen3.5-9B | [Qwen/Qwen3.5-9B](https://huggingface.co/Qwen/Qwen3.5-9B) | 16–32K |
| **Any GPU** (8+ GB) | Qwen3.5-4B | [Qwen/Qwen3.5-4B](https://huggingface.co/Qwen/Qwen3.5-4B) | 8–32K |
| **Mac / CPU** | Qwen3.5-4B via Ollama | `ollama run qwen3.5:4b` | 8–16K |

> **For GGUF users:** [unsloth/Qwen3-Coder-Next-GGUF](https://huggingface.co/unsloth/Qwen3-Coder-Next-GGUF) provides pre-quantized versions optimized for llama.cpp. Pick the largest quant that fits your VRAM — `IQ4_XS` is the sweet spot for 24 GB cards.

### 4. Set Up a Local LLM Server

Selfware needs an **OpenAI-compatible API endpoint**. Pick any backend:

| Backend | Best For | One-liner |
|---------|----------|-----------|
| **[vLLM](https://docs.vllm.ai/)** | Fast inference, GPU servers | `vllm serve Qwen/Qwen3-Coder-Next-FP8` |
| **[Ollama](https://ollama.ai/)** | Easy setup, any hardware | `ollama run qwen3.5:4b` |
| **[llama.cpp](https://github.com/ggerganov/llama.cpp)** | GGUF models, minimal deps | `./llama-server -m model.gguf -c 65536` |
| **[LM Studio](https://lmstudio.ai/)** | GUI, Windows/Mac | Download → load model → start server |
| **[MLX](https://github.com/ml-explore/mlx-examples)** | Apple Silicon native | `mlx_lm.server --model mlx-community/Qwen3.5-Coder-35B-A3B-4bit` |
| **[SGLang](https://github.com/architehc/sglang)** | High throughput, native tool calling | `python -m sglang.launch_server --model Qwen/Qwen3.5-4B --tool-call-parser qwen --reasoning-parser qwen3` |

> For finding and downloading the best local models, see **[Unsloth Model Zoo](https://unsloth.ai/docs/models/qwen3.5)** — they provide optimized quantized versions ready to run.

> **Mac + LM Studio?** See the dedicated **[LM Studio Mac Setup Guide](docs/LM_STUDIO_MAC_GUIDE.md)** for step-by-step setup with RAM-based model recommendations.

### 5. Configure

To configure your backend, create `selfware.toml` in your project directory (or `~/.config/selfware/config.toml`):

```toml
# Your local workshop
endpoint = "http://localhost:8000/v1"    # Your LLM backend
model = "Qwen/Qwen3-Coder-Next-FP8"     # Model name
max_tokens = 65536
temperature = 0.7

[safety]
allowed_paths = ["./**", "/home/*/projects/**"]
denied_paths = ["**/.env", "**/secrets/**"]
protected_branches = ["main"]

[agent]
max_iterations = 400
step_timeout_secs = 600         # 10 min per step
# Hard run budgets — all UNSET by default (see "Run bounds" below):
# max_wall_secs = 3600          # stop after 1 h wall clock   (--max-wall-secs)
# max_budget_tokens = 2000000   # stop past 2M total tokens   (--max-budget-tokens)
# max_cost_usd = 5.0            # stop past $5 reported cost  (--max-cost-usd)

[continuous_work]
enabled = true
checkpoint_interval_tools = 10  # Checkpoint every 10 tool calls
auto_recovery = true

[retry]
max_retries = 5
base_delay_ms = 1000
max_delay_ms = 60000
```

> **Run bounds:** by default a task is bounded only by `[agent] max_iterations`
> (400 when unset, plus the adaptive extension): the wall-clock
> (`max_wall_secs`), token (`max_budget_tokens`) and cost (`max_cost_usd`)
> budgets are unset unless you configure them (`> 0`) or pass `--max-wall-secs`,
> `--max-budget-tokens`, `--max-cost-usd`. Explicit `0` / `0.0` values are
> rejected (omit the field for uncapped). With
> `--verbose`, or when a run hits the iteration cap, the run summary prints the
> bounds that were in force, e.g. `bounds: iterations 400 · no wall/token/cost
> budget set`. A separate per-call cap, `agent.max_call_secs`, fails one stuck
> model call (also unset by default).

> **Repo trust:** privileged sections in a checkout-local `selfware.toml` — `[safety]` path lists, `[hooks]`, `[mcp]`, `[agent] post_edit_test_command`, `[yolo]` — only take effect after you run `selfware trust` in that directory; untrusted checkouts run with your `~/.config/selfware/config.toml` settings (the checkout file only overlays non-privileged keys on it), or with the built-in safety defaults when you have no home config (`selfware init` trusts the config it writes automatically). Trust also decides whether the repository's own git hooks and git-config programs (filters, fsmonitor, textconv) run for the git operations its tools perform (`git_commit`, `patch_apply`, …): only in a trusted repository. selfware's internal git calls never run them; `selfware evolve`'s promotion commit runs the repository's commit hooks (its pre-commit gate) but no other repository program.

Or use the setup wizard:

```bash
selfware init
```

### 6. Start Coding

```bash
# Interactive chat
selfware chat

# Run a specific task
selfware run "Add unit tests for the auth module"

# Multi-agent mode (4 concurrent agents)
selfware multi-chat

# Analyze your codebase
selfware analyze ./src

# View your code as a living garden
selfware garden

# Full TUI dashboard
selfware --tui
```

---

## What's New in 0.9.23

0.9.23 completes the `0.9.21`–`0.9.23` hardening, onboarding, and mobile-unification train (full details in [CHANGELOG.md](CHANGELOG.md)):

- **Informed 5-option provisioning, reversible config resolution, & 5-stage readiness evidence:** First-run provisioning resolves endpoint-scoped API keys/keyring entries across runtime switches (including hosted OpenRouter), pairs reversible `.prev.bak` config rollback with local/global shadow detection, and verifies real `ToolRegistry` workspace execution across a 5-stage `ReadinessEvidenceLevel` ladder (`UNMEASURED` until actually probed) alongside checkpoint-backed provider recovery.
- **Two-layer `--offline` loopback policy, verified HTTP `206` downloads, & content-preserving accessibility:** `--offline` enforces cooperative loopback-only zero-egress (`offline_egress_blocked`) across built-in HTTP/LLM calls, doctor, boot/runtime-pack/model/tokenizer fetches, benchmark runners, OTLP export, URL checks, and built-in network/package/container/known-launcher tools (`http_request`, `vision_analyze`, `browser_*`, `page_control`, `package_*`, `git_push`, `container_*` with `--network=none` + `--pull=never`/`--pull=false`, `models_*`, `shell_exec`, `pty_shell`, `process_start`, `hooks`, `MCP`), while universal zero-egress for arbitrary native executables, unknown launchers, and third-party MCP servers requires pairing `--offline` with `--sandbox` OS network-namespace / container network isolation (`connect()` syscall containment); downloads support cooperative `DownloadControl` + SHA-256-verified HTTP `206` resume and symlink-rejecting Day-0 installers; and UI-chrome `--ascii` / `NO_COLOR` / reduced-motion / narrow-terminal / keyboard accessibility preserves model and code content verbatim.
- **Taint-fenced sessions, cross-process `DeviceMesh` leases, redaction hardening, & unified mobile/web CI:** Hydrates `/taint clear` across `SavedChat` and checkpoints with settled-child generation fencing, enforces cross-process `DeviceMesh` revocation + `approval_id` leases + bounded recursive directory TOCTOU snapshots, closes bracket/PEM-truncation/PTY-split/`llm-doctor` secret redaction gaps, scopes `release.yml` Sigstore OIDC strictly to `sign-release` with SHA-pinned actions, and gates `selfware-mobile` (`146` C99 / `110` JNI exports), `selfware-web`, and `vscode-selfware` in CI.
- **3,939-row Lean 4 ↔ Rust formal verification suite (`./scripts/check_formal.sh`):** `formal/` now comprises **`49`** `.lean` specifications (**`61,923`** lines, **`2,082`** public `theorem` declarations / **`2,139`** total including `private theorem` lemmas, zero `sorry`/`admit`/`axiom`/`native_decide`/`unsafe`) exporting **`3,939`** JSON decision-table rows across **`46`** `formal/*_table.json` files — including **`458`** theorems / **`402`** rows in `formal/PhiArenaAndTrustBounds.lean` (`formal/phi_arena_trust_table.json`), **`40`** theorems / **`62`** rows in `formal/WorkflowBounds.lean` (`formal/workflow_table.json`), and production-anchored suites for taint/offline/trust policy (`160` rows), readiness evidence honesty (`31` rows), approval transcript lifecycle (`158` rows), vault key-epoch crash recovery (`55` rows), FunctionGemma runtime & grammar mask (`75` + `8` rows), verification credit & visual observation gating (`24` rows), CLI verdict exit codes (`6` rows), and substrate response/FFI honesty (`5` rows). Re-verify at any time with `./scripts/check_formal.sh`.

## What's New in 0.9.16

0.9.16 ships native mobile substrate tooling (`selfware mobile`, `--profile mobile`, MCP `mobile_substrate_capabilities`, and `mobile_capability_matrix` / `mobile_app_compat_audit` tools calibrated across Solana Seeker Android 16, flagship Android, and iPhone profiles), pure-Rust inference speedups (`RotatedQ2_0` KV + FlashAttention, ARM64 `i8mm`/`sdot` prefill kernels, Vulkan SPIR-V, incremental GGUF tokenization, schema-guided LFM3 JSON decoding), and full-tree graduated-sandbox & measured-memory hardening.

## What's New in 0.9.15

0.9.15 consolidates the `0.9.10`–`0.9.15` release train: it ships a zero-key
hardware-guided bootstrap (`selfware boot`, `selfware engine`, `selfware models`)
across a 4-tier SHA-256-verified local GGUF cohort, an 8-infrastructure verification
matrix, Wave 21 Lean 4 ↔ Rust formal bisimulation (`PA1–PA82`, `402` rows in
`phi_arena_trust_table.json` / `1,063` total rows), and end-to-end honesty, safety,
Windows, and TUI improvements. Details are in [CHANGELOG.md](CHANGELOG.md):

- **FunctionGemma 270M hardware-guided bootstrap & 4-tier local model cohort (`selfware boot`, `selfware engine`, `selfware models`).**
  Zero-key cold start probes CPU SIMD ISA (`AVX2+FMA`, `AVX-512 VNNI`, `ARM64 NEON`/`DotProd`/`I8MM`),
  Linux cgroup v1/v2 RAM limits, Apple Metal `iogpu.wired_limit_mb` working set
  (including the M5 `GGML_METAL_TENSOR_DISABLE=1` quirk), NVIDIA NVML CUDA, AMD ROCm
  KFD/DRM sysfs, and hardware Vulkan ICDs. `selfware boot --chat` and `selfware models fit`
  explain what fits and what is realistically achievable on your machine, guiding
  upgrades across the 4-tier GGUF cohort — Tier 1 `boot-assistant` FunctionGemma 270M
  (`< 1 GiB`, `32k` ctx), Tier 2 `lfm3-1.7b-gsq` (`< 2 GiB`, `64k`/`128k` `q8_0` and
  `256k` `q4_0` KV context), Tier 3 `ternary-bonsai-2.5-27b-ptq1` (`< 8 GiB` via
  auto-fetched `PrismML-Eng/llama.cpp`), and Tier 4 `inkling-2-mini-gsq-rco-q2k-xl`
  (`12+ GiB` VRAM / `16+ GiB` unified RAM with bounded SWA) — plus recipe cards for
  `ollama`, Apple Silicon `mlx_lm.server` (`local-mlx`), `vllm`, `sglang`, `lmstudio`,
  `openrouter-free`, and `selfware-design`. See the
  [Hardware-to-Capability User Guide](#hardware-to-capability-user-guide).
- **Multi-model, multi-infrastructure verification matrix (`SELFWARE_SIMULATE_HARDWARE_JSON` & `scripts/eval_local_models.py`).**
  `python3 scripts/eval_local_models.py --hardware-matrix-check <selfware-bin>`
  validates zero-contradiction probing and model-fit recommendations across 8
  canonical simulated infrastructures (`512 MiB` VPS, `2 GiB` ARM64 cgroup container,
  `6 GiB` RTX 3050 Windows, `8 GiB` Apple M1, `12 GiB` RTX 3060 + `7 GiB` host RAM,
  `16 GiB` CPU laptop, `16 GiB` Radeon RX 9070 XT ROCm, and `96 GiB` Apple M2 Max
  Studio) while explicitly tagging `hardware.simulated = true`. Full cohort runs
  score **GSM8K**, **HumanEval** (isolated scrubbed temp dirs), **BFCL**, and
  **MMLU-CS** alongside hard RSS + discrete VRAM ceilings and degenerate
  reasoning-loop guards.
- **Lean 4 ↔ Rust formal bisimulation (`PA1–PA82` in `0.9.15`; now `3,939` rows across `49` specs in `0.9.23`) & honesty/security hardening.**
  Wave 21 (`PA79`–`PA82`) introduced `402` decision-table rows in `formal/phi_arena_trust_table.json`; as of `0.9.23` (verified deterministically by `./scripts/check_formal.sh`), `formal/PhiArenaAndTrustBounds.lean` spans `10,538` lines and `458` theorems (`402` rows), `formal/WorkflowBounds.lean` spans `1,361` lines and `40` theorems (`62` rows in `formal/workflow_table.json`), and the full `formal/` suite comprises `49` `.lean` files (`61,923` lines, `2,082` public `theorem` declarations / `2,139` total including `private theorem` helpers, and `3,939` total exported rows across `46` `formal/*_table.json` tables, with zero `sorry`/`admit`/`axiom`/`native_decide`/`unsafe`):
  - *Honest non-neural separation (`PA79`):* `StandbyNoServer` and deterministic
    `StubHarness` report `neural_inference: false`; `llama-server` `/health` and
    endpoint scouting reject `"is_stub": true` / `"neural_inference": false` and
    never infer a live engine from an on-disk binary alone; URL privacy tiers
    (`SovereignLoopback`, `PrivateLanCompute`, `TunnelOrHf`, `ExternalCloud`) parse
    `url.host()` strictly to block spoofed subdomains and non-RFC1918/non-CGNAT blocks.
  - *Hardware-fit & local context coherence (`PA80`):* Linux cgroup clamping,
    `available_memory == 0` guard (never reporting 100% total RAM free), local
    `.gguf` clamping away from the 1M cloud context default, and system-prompt
    rebuild on `native_function_calling` transitions.
  - *Quote-masked safety guardrails & persistence safety (`PA81`):* `mcp_*` tool
    calls are screened alongside `shell_exec`, governance paths block across all
    file-mutation tools, pipeline-stage tokenization blocks `curl | sh` and `iex (iwr …)` while
    allowing `curl | sha256sum` and prose/search strings, `TRUST: DETERMINISTIC_GUARDRAIL`
    requires 100% self-test pass (`TRUST: FAILED_VERIFICATION (passed/total)` otherwise),
    checkpoint pruning holds non-blocking `flock` across artifact deletion without ever
    unlinking advisory `.json.lock` inodes, and `LongTermStore::load_all` never
    deletes user memory files on disk.
  - *Pure-Rust Gemma 3 engine, quantization kernels & balanced tool parsers (`PA82`):*
    pure-Rust in-process Gemma 3 GGUF inference (`selfware engine run`, zero-copy mmap
    `gguf_loader`, `Q2_K`–`Q6_K`/`IQ*` SIMD `k_quants`, paged SWA/quantized `kv_cache`,
    OpenAI-compatible `native_server`), IEEE-754 round-to-nearest-even `f32_to_f16`,
    `ggml`-compatible `Q2_0`, PrismML `PTQ1_0` (`GGML_TYPE_PTQ1_0 = 143`) + Sylvester
    Walsh-Hadamard, exact LFM3 `6/5/13` layer budgeting, fail-closed GGUF v3 preflight
    on unknown tensor types, and string-balanced Inkling (`<|content_invoke_tool_json|>`)
    & FunctionGemma (`<start_function_call>`) tool parsing.
- **TUI, Phi Fox, headless preflight & Windows (`0.9.10`–`0.9.15`).**
  Unattended runs preflight `/models` and name unreachable endpoints (`0.9.10`),
  Windows direct `.exe` launch, double-input, and Winsock `SystemRoot` preservation
  work out of the box (`0.9.10`–`0.9.12`), `CALL_TIME_CAP` recovers cleanly without
  freezing the TUI alongside the Phi Fox visual/multi-terminal meta-agent (`0.9.13`),
  and the TUI adds `/endpoint scout` failover, interactive Garden View with
  right-click clipboard copy and streaming 64 KiB `O_NOFOLLOW` line counting,
  Reedline bracketed paste, and poll-serialized `ask_user` clarification (`0.9.14`–`0.9.15`).

## What's New in 0.9.9

0.9.9 expands the Lean 4 ↔ Rust formal bisimulation suite to 395 proved rows
(`PA1–PA78` and `PT1–PT5`), adds the opt-in verified completion gate
(`[agent] done_check`, default `false`), and hardens live-endpoint reviews,
citations, and 4-gate self-improvement (`evolve`). Details are in [CHANGELOG.md](CHANGELOG.md):

- **1,056 Lean 4 ↔ Rust bisimulation rows (`670` theorems across `11` `.lean` specs).**
  `formal/PhiArenaAndTrustBounds.lean` (`395` rows in `formal/phi_arena_trust_table.json`,
  `PA1–PA78`) and its 10 sibling `.lean` specifications in `formal/` (`14,655` lines
  of Lean 4 with zero `sorry`/`admit`/`axiom`) export 10 JSON decision tables
  (`1,056` total rows) checked against `src/phi/policy_tests.rs` on every commit
  (`scripts/check_formal.sh`). Covers `WorkLedger` state transitions,
  `PhiMediator` cooldowns, `Arena` winner selection, `GroundedAssistant` trust
  gates, conjoined multi-citation fenced quotes, multimodal fast-fail, and RSI
  4-gate promotion.
- **Opt-in verified completion gate (`[agent] done_check`, default `false`).**
  When enabled (`done_check = true`), multi-step coding runs verify completion
  against harness-recorded evidence before exiting, cutting live `c24` runtime by
  **19.8×** (`21.2s` vs `420s`, `-88.2%` tokens).
- **Stronger citation grounding.** `src/agent/citation_check.rs` verifies
  conjoined multi-citation lines (`a.rs:10 and b.rs:20`), fenced code blocks
  following introductory prose, and numbered `file_read` code fences (`12 |`,
  `12:`).
- **Hardened 4-gate `evolve` & `GroundedAssistant`.** `GroundedAssistant`
  overrides template-pinned thinking on bounded review calls so reasoning tokens
  never starve the JSON verdict, recovers valid `ModelReview` JSON before
  trailing braces, and `SelfEditOrchestrator` enforces all 4 promotion gates
  (`git diff` protected-path audit, `cargo check`, `cargo test --lib`, and
  line-cited review).
- **Live endpoint resilience.** `selfware multi-chat` falls back to streamed
  `chat_stream` when a reverse proxy times out on non-streaming `side_chat`,
  `ApiClient` fails fast on unsupported `image_url` payloads, `llm-doctor`
  enforces exact model matching and surfaces HTTP 500 vision probe errors, and
  step token usage is reconciled across all execution paths.

## What's New in 0.9.8

0.9.8 adds the read-only artifact harness and corrects its review findings.
`selfware artifact-harness` analyzes a bounded set of files with no tools.
A partial window, a redacted snapshot, or missing provider token usage is
reported as partial and does not exit 0. The harness client sends each
reserved request once. Broad discovery reads the checked file descriptor,
and `grep -r` is refused when the tree contains private discovery state
such as `.git` or `.claude`. `git grep` and default `rg` are unchanged.
Details are in [CHANGELOG.md](CHANGELOG.md).

## What's New in 0.9.7

0.9.7 hardens browser isolation, process teardown and durable local state.
The full list is in [CHANGELOG.md](CHANGELOG.md):

- **Browser network policy closes IPv6 bypasses.** Connection-time checks
  recognize hexadecimal IPv4-mapped IPv6 addresses, handle bracketed IPv6
  literals, and block private or cloud-metadata destinations.
- **Secrets stay out of browser actions.** Fetch, screenshot, PDF,
  evaluation and page-control inputs are scanned before browser execution.
- **Process shutdown is race-safe.** Graceful stops no longer block unrelated
  process operations, and process-group teardown is protected from PID reuse.
- **PTY commands are isolated.** Each command runs in a clean subshell and
  reports completion over an authenticated control socket; only validated
  standalone `cd` changes persist.
- **State survives crashes and concurrency.** Checkpoints, chat state, caches
  and RAG vector generations use locked, atomic, synchronized publication.
- **Workspace context stays scoped.** Repository discovery is rooted in the
  active workspace and excludes symlinks and private coding-agent state.
- **Dependencies and release checks are current.** Compatible Cargo packages
  are refreshed while Rust 1.95 remains the minimum supported toolchain.

## What's New in 0.9.6

0.9.6 makes repository review fast and grounded. The full list is in
[CHANGELOG.md](CHANGELOG.md):

- **Parallel review reading.** Reviews read their reading plan in parallel
  shards: a full review of selfware's ~320-file core read 100% of lines
  and answered in 1.37 h (0.9.4: 59% in 3.9 h), with 0 wrong citations. A
  time reserve guarantees the answer; a circuit breaker stops wasted calls
  on a failing endpoint.
- **Citations checked against the quoted code.** A citation whose quote
  sits at another line is caught and corrected; verified shard findings
  carry their proof into the answer.
- **Proved in Lean.** The review pipeline, the agent loop, the completion
  gate, path/redaction safety and evolution arms are modelled and proved,
  with every table checked against the Rust code; the proofs found and
  fixed six real bugs.
- **Quieter chat.** "hi" and "thanks" are answered without tools.
- **Security.** Recursive reads of denied files, git programs in model
  shells, and bracket special tokens are closed.
- **Opt-in:** `[agent] done_check` (verified "are you done?") and
  `selfware evolve --workflow arms` (quarantined candidate comparison).

## What's New in 0.9.5

0.9.5 is a security release. **Upgrade if you run selfware on repositories
you do not fully trust.** The full list is in [CHANGELOG.md](CHANGELOG.md):

- **Read-only really means read-only.** Commands with substitutions, env
  prefixes or writing redirects are never auto-approved as reads, and every
  file a read touches is checked against denied paths.
- **Git never runs what a repository configures.** fsmonitor, hooks,
  filters, external diff and similar settings in a repository's own config
  are disabled for every git call selfware makes. Hooks for tool-driven
  commits run only in repositories you trusted with `selfware trust`.
- **Secrets stay redacted, code stays exact.** The redactor catches every
  `KEY=value` in grep, diff and env output and many more formats, without
  changing ordinary code. Chat-template special tokens in tool output are
  neutralised.
- **Honest reviews and checks.** Review coverage counts only what the model
  received, survives auto-continue, and never silently widens its scope. A
  real test failure is never reported as "ran nothing" or "informational".

### Behaviour changes to know when upgrading

- **Trust your own repositories** (`selfware trust`) to keep their git hooks
  on agent commits.
- **Fewer commands count as `[reads]`**; an explicit `require_confirmation`
  now wins over headless read approval.

## What's New in 0.9.4

0.9.4 makes repository review honest and complete across long-context coding models.
The full list is in [CHANGELOG.md](CHANGELOG.md); the highlights:

- **`selfware review [PATH]`.** A deterministic inventory with no model
  calls: file, line and byte totals per language, the largest files, the
  most central files by import in-degree, entry points and a reading
  plan. Every review starts from it.
- **Coverage-gated reviews.** A review's answer is refused until the
  relevant files have actually been read, counting only what `file_read`
  delivered. It ends with "read N of M relevant files", or ⚠️ PARTIAL with
  the unread list when the budget runs out; never ✅ on three files.
- **Exact file content.** What the model reads is now byte-for-byte the
  file. Ordinary code was being redacted as a secret, and `&` / `<` were
  escaped.
- **Measured per-turn quotas**: planning without
  thinking, synthesis with a 16k cap, per-endpoint compaction. See them in
  `llm-doctor`.
- **Headless read-only reviews.** `selfware -p "review …"` runs in normal
  mode; the first write, build or test stops it with exit 6.
- **Live evaluation harness.** `scripts/live_eval/` scores golden
  scenarios against the endpoint, reports regressions between versions,
  gates releases and can run continuously.

### Behaviour changes to know when upgrading

- **Headless `--mode normal` starts** and stops at the first action that
  needs confirmation (exit 6).
- **Secret redaction targets real secret values only**, marked
  `[REDACTED:<kind>]`; short low-entropy literals are no longer redacted.
- **The tracked endpoint config no longer pins thinking.** If your own
  config keeps `[extra_body.chat_template_kwargs]`, it overrides the
  per-turn quotas; `llm-doctor` says so.

## What's New in 0.9.3

0.9.3 puts tasks, agents and everything they spawn on typed state
machines, proved in Lean, so nothing a task starts outlives it unnoticed.
You can open any task, pause it, edit it and go back. The full list is in
[CHANGELOG.md](CHANGELOG.md); the highlights:

- **Tasks own their resources.** Containers, processes, terminals,
  browsers and ports are recorded with the task that started them and
  drained when it ends. `selfware resources` lists them, `resources reap`
  cleans up leftovers, and startup reports zombies.
- **Navigate and edit tasks.** Ctrl+T opens the Tasks pane: Session ›
  Agents › Task › resource, Enter to open, Esc to go back. `e` pauses a
  running task at a safe point, lets you edit it and resumes; on a
  finished task it forks. `selfware tasks`, `task show`, `task edit` and
  `agents` give the same views on the command line.
- **Proved bounds.** Task, resource and workflow rules are Lean models
  whose transition tables the Rust code is tested against: terminal
  states stick, timeouts exit, teardown is bounded, retries terminate.
  `scripts/check_formal.sh` re-checks them.
- **Bounded self-healing.** Summary, reflection and recovery retries are
  capped per task or run with typed stops; workflows get `until` loops,
  wall/token budgets and `--resume`.
- **Honest checks.** A check that was failing before the task no longer
  blocks it forever (⚠️ pre-existing, never ✅); a stale pass is re-run.
- **Small windows work.** The 24k-window editing scenario completes live:
  compaction keeps full outlines, and a model that keeps re-reading
  finished work is told to answer.
- **Nicer terminal.** Clickable file citations, highlighted code, a
  "Sending prompt · ~N tokens" spinner, and `v` for the full diff at a
  confirmation.

### Behaviour changes to know when upgrading

- **In the REPL, background processes and PTY sessions end with the
  message that started them** unless started with `keep=true`.
- **npm/pip/yarn tools install from registries only.**
- **Workflow retries and loops are bounded** (backoff clamped to 60 s,
  `max_attempts` ≤ 10, 1,000 loop items, 10,000 step executions).
- **JSON results gain optional `resources` and `task_edited`.**

## What's New in 0.9.2

0.9.2 makes every number and badge match what actually happened, makes
confirmations readable, and closes a set of argument-injection holes. It
was re-tested live on real projects. The full
list is in [CHANGELOG.md](CHANGELOG.md); the highlights:

- **Truthful status.** No invented spinner activity or dollar amounts. One
  measured token total for `/cost`, `/quit` and the summary. Context shows
  "X of Y (N%) · compaction at Z". Test counts cover every test binary.
- **Readable confirmations.** Edits show a diff, and every prompt carries a
  risk tag ([reads], [installs packages], …). Normal mode stops asking for
  read-only tools and plain cargo checks. `p` allows a safe command prefix.
- **Honest outcomes.** Ctrl-C reads "interrupted" with a resume hint. A
  stale check failure is re-run on the final tree before it counts.
  Answers from the planning turn are shown and journaled.
- **Citations without false alarms.** Verified, location-only and wrong are
  reported separately. ℹ️ instead of ⚠️ when nobody asked for citations.
- **Cleaner output.** No tool-call markup, one line per tool, a one-line
  "Thinking…" indicator, Markdown rendering, answers printed once.
  `stream-json` streams `text_delta` events.
- **Security.** Model-supplied strings can no longer become options to
  rg, cargo, docker, npm/pip/yarn or git push.

### Behaviour changes to know when upgrading

- **Normal mode runs read-only tools and plain `cargo check/test/clippy`
  without asking.**
- **Full reasoning is shown only with `--verbose`.**
- **`git_push` pushes branches only, to a configured remote.** Tags, notes
  and custom refspecs are refused.
- **JSON results gain `outcome`, `files_changed` and `patch_baseline`.**
  `patch_*` is measured from task start.

## What's New in 0.9.1

0.9.1 is a user-experience and honesty release. It follows a hands-on UX field
test and three rounds of external review. The full
list is in [CHANGELOG.md](CHANGELOG.md); the highlights:

- **Unattended runs never hang.** In `-p`/`run`/batch mode a tool confirmation
  says why it is asking and fails closed after 120 s instead of waiting
  forever.
- **Banners say what was actually checked.** An edit with no verification
  shows ⚠️ "verification NOT PERFORMED", not ✅. A review whose citations are
  mostly uncheckable is ⚠️. The run summary names the checks it counted, and
  says when no image was actually seen.
- **No invented numbers.** Progress shows "Step N · elapsed", not a fake
  total. Cost is provider-reported or plainly "not reported".
- **Truncated or unfinished answers are not shipped as finished.** Length-cut
  replies, replies cut inside reasoning, and "now moving to Stage 2…" notes
  keep the run going or are labelled.
- **Budgets are enforced honestly.** An exhausted budget, including one used up
  before a resume, ends as a timeout with a partial, not "Completed". The
  wrap-up nudge arrives while the answer still fits.
- **Parsing and streaming.** An unclosed code fence no longer hides tool calls,
  and long Kimi/Qwen-format writes are no longer cut mid-call.
- **Security.** Streamed provider errors and error prints are scrubbed of
  secrets, loopback checks parse addresses (`127.attacker.com` is not local),
  and spill file names cannot escape their directory.
- **Nicer terminal.** Frames align with emoji, output no longer staircases,
  `--help` wraps cleanly, `status` probes `/models`, and `doctor` passes on a
  fresh keyless install.

### Behaviour changes to know when upgrading

- **Unattended runs skip an unanswered confirmation after 120 s.** The tool
  call does not run.
- **An edit run with no verification check is ⚠️, not ✅.** The exit code is
  still 0.
- **`shell_exec` accepts a workspace-relative `cwd`.** `..` is still refused.
- **Resuming a task under a different endpoint or model prints a warning.**

## What's New in 0.9

0.9 makes long tasks on slow or small-context models finish, and makes the
agent's own reports trustworthy. Most fixes come from measured live agent
validation runs. The full list is in [CHANGELOG.md](CHANGELOG.md); the
highlights:

- **Deadline and budget wrap-up.** Before the wall clock or the token/cost
  budget runs out, the agent is told once to write its answer now, with
  unfinished areas marked. The timing is predicted one turn ahead from this
  run's measured call and decode times. Near the limit, correction rounds step
  aside and the draft is accepted with ⚠️. A run that still overruns fails
  honestly but carries a labelled partial result. In the validation runs, the
  163k/350k/65k reviews went from "no report" to a finished report.
- **Progress survives compaction.** Old large tool results are compacted in
  place to stubs (path, range, key symbols with line numbers, findings), and
  the work ledger says which content is no longer in context. Superseded reads
  and old stubs shrink first, a summary runs only when it can actually help,
  and on small windows oversized reads arrive as a first chunk plus an outline.
- **Line-numbered ranged reads.** `file_read` with `line_range` returns
  numbered lines, so citations come from real line numbers. Whole-file reads
  stay raw.
- **Citations are checked.** Every `path:line` citation in a review or report
  (prose forms too) is verified against the workspace, without leaving it.
  Wrong ones get up to two correction rounds, and the result says how many
  were verified.
- **Robust tool parsing.** Mixed-format batches are fully parsed, generic
  `<function=tool>` wrappers are unwrapped, quoted examples are never executed,
  and malformed calls are reported to the model instead of silently dropped. A
  run that keeps failing the tool protocol stops with `TOOL_PROTOCOL_STALL`
  instead of spinning.
- **Honest verification and statistics.** Checks that could not run are shown
  as "not run" and earn no credit. Post-edit verification covers multi-file
  edits and patches. Self-improvement statistics now include failed runs and
  use measured counters.
- **Slow endpoints.** Background model calls are streamed and bounded, and a
  waiting status appears every 15 s. The qwen38 per-call cap is sized from the
  measured decode rate. When hidden reasoning uses up the whole budget, the
  call is retried once at a lower reasoning effort.
- **Nightly live-endpoint CI job.** It fails, rather than skips, when the
  endpoint is unreachable.

### Behaviour changes to know when upgrading

- **Profile-backed limits apply automatically.** The measured
  qwen38 profile applies: 163,840 context, 24,576 max tokens, a 1,628 s
  per-call cap and the default 400 iterations.
- **Missing or unconfigured QA tools no longer block completion.** They are
  reported as "not run". Formatter and linter stages run only when the project
  configures them.
- **Near a deadline or budget, soft gates accept the draft with ⚠️.** These
  are the citation gate, the requirements audit, the min-steps floor and the
  artifact readback. Correctness gates (failing tests, verification after a
  write) still block.
- **A `tsc --noEmit` type-check is no longer counted as a file change.**
- **Complete tool calls quoted in code blocks are not executed.**

## What's New in 0.8

0.8 is about long-task reliability, honest status, and safety hardening. The
full list is in [CHANGELOG.md](CHANGELOG.md); the highlights:

- **Built-in model profiles** (`qwen38-flash-next`, `deepseek-v4.1-flash`, `nemotron-3-ultra`, `glm-5.2`) with measured context, token, and concurrency defaults.
- **Checkpoint on every mutation**, with a resume note listing the files already
  written; `--autocontinue` also resumes runs that stopped at the iteration cap.
- **Per-agent workspace root** — entering a git worktree no longer changes the
  process working directory; tools, hooks and subprocesses follow the agent's
  root.
- **Per-call latency ledger** and an optional `agent.max_call_secs` cap on any
  single LLM call.
- **Better context management on small windows** — the task text survives
  compaction, over-budget requests are never sent, and provider context-length
  errors go to bounded compression recovery.
- **Security** — subprocess environments are sanitised across secondary spawns,
  MCP `resources/*` obey `denied_paths`, and file tools read/write through
  validated descriptors.

### Behaviour changes to know when upgrading

- **Failed runs exit non-zero.** A run whose verdict is a failure (max
  iterations, fake completion, failed verification, a required edit never made)
  now exits with a non-zero code instead of 0. See [Exit codes](#exit-codes).
- **Trust is per file.** `selfware trust <dir>` records `<dir>/selfware.toml` in
  `~/.selfware/trusted_repos`. Directory entries written by older versions no
  longer match — re-run `selfware trust` once in each repo you had trusted.
- **Window placement is unrestricted unless configured.** The desktop geometry
  that used to be hard-coded is now an optional `[computer.window_policy]` block
  (see [docs/configuration.md](docs/configuration.md#computerwindow_policy----window-placement-and-ownership)).
- **Screenshots go to a file.** `screen_capture` / `computer_screen` save the PNG
  outside the workspace and return its path; pass `inline: true` to also get
  base64.
- **PreToolUse hooks fail closed.** A hook that times out or cannot start blocks
  the tool call (see [docs/hooks.md](docs/hooks.md)).
- **No `.bak` files.** `file_write` no longer leaves `<file>.bak` siblings; undo
  uses the edit history (`/undo`).
- **Container env is sanitised.** docker/podman commands no longer inherit host
  credentials; compose `${VAR}` values come from the project's `.env`, not your
  shell.
- **Stricter verification credit.** A test run that executes zero tests, or whose
  output is piped or redirected (`cargo test | tail`, `pytest > log`), does not
  count as passing verification. Re-run the tests unpiped to earn credit.

### Exit codes

| Code | Meaning |
|------|---------|
| `0` | Success |
| `1` | Failure, including a failed run verdict |
| `2` | Configuration error |
| `4` | API / network error |
| `5` | Safety block |
| `6` | A tool needed confirmation that a headless run cannot give (use `-m auto-edit` or `-m yolo`) |
| `130` | User interrupt (Ctrl-C / Esc) |
| `141` | stdout closed (e.g. piped into `head`) |
| `143` | `SIGTERM` / terminated |

For scripts and CI, `--output-format json` prints one result object at the end
of a headless run, and `--output-format stream-json` prints JSON lines as it
goes (`step_started`, `tool_call_started`, `tool_call_completed`,
`task_completed`, `task_failed`, ...). The result object carries the outcome:
`exit_status` (the process exit code: `0` on success, `1` on a general error, `130` on interrupt, `143` on SIGTERM, ...),
`outcome` (`completed`, `failed`, `interrupted` or `terminated` — read this
rather than `stop_reason`, which is a classification tag: `NO_CHANGES` is a
successful answer that edited nothing), `stop_reason`, `failure_mode`,
`num_turns` (agent-loop turns: one per `step_started` event, the `turns` of
the text run summary), `usage`, `patch_bytes` / `patch_lines` /
`files_changed` (this run's own changes: the diff from the working tree at
task start, so edits already in the workspace are not counted;
`patch_baseline` is `task_start`, or `head` when no start snapshot could be
taken), the final `answer` when there is one, and — when the task started
containers, background processes, PTYs or browsers — `resources`
(`released`, `leaked`, `kept` and the run-summary `summary` line; a leaked
resource is one teardown could not confirm gone, see `selfware resources`).
Logs stay on stderr, so stdout is pure JSON.

---

## Built-in Model Profiles

The built-in `qwen38` and `deepseek-v4` profiles already apply measured settings
to any field you do not set yourself; explicit values in your config always win.
Spelled out for `qwen38-flash-next`, they are:

```toml
endpoint       = "http://localhost:8000/v1"
model          = "qwen38-flash-next"
max_tokens     = 24576    # bounds a runaway reasoning stream
context_length = 163840   # 160k; the largest real prompt we saw was 127k

[agent]
max_call_secs = 1628              # 24,576 tokens at the slowest measured 15.1 tok/s
native_function_calling = false   # see below

[concurrency]
max_streams = 8    # the server's max_running_requests
max_global  = 16   # 8 streams + 8 tool permits
```

- **`max_tokens` ≈ 24576.** Only `max_tokens` bounds this model's reasoning: at
  65536, a runaway reasoning stream can run ~27 minutes at ~40 tok/s. The
  longest completion a real task needed was 13.4k tokens.
  `reasoning_effort` has no measurable effect on this model.
- **`agent.max_call_secs` 1628.** Fails a stuck call with a typed error instead
  of hanging, without killing a call `max_tokens` allows: a full 24,576-token
  call at the slowest whole-call rate measured (15.1 tok/s, prefill included)
  takes 1,628 s. Under load the backend decodes at 17–20 tok/s; the former
  600 s cap killed a legitimate 701 s turn. `max_tokens` still bounds a runaway
  stream. Keep streaming on (the default): reverse proxies often cut
  non-streaming requests at 300 s.
- **`context_length` 163840.** Bigger windows cost more than they give: time
  to first token was 13 s at 99k tokens vs 40 s at 257k, and decode dropped to
  17 tok/s.
- **`concurrency.max_streams` 8.** Caps concurrent requests at 8 so excess
  streams do not queue server-side.
- **`native_function_calling = false`** unless the server's tool parser is
  `qwen3_coder`; with that parser, native tool calling works.

Serving this model yourself with SGLang? See
**[docs/serving-sglang.md](docs/serving-sglang.md)** for the launch flags we
measured (tool parser, concurrency, chunked prefill, and prefix caching for
hybrid Mamba/GDN models).

---

## Recommended Models & Hardware

### Qwen3.5 — Hardware Requirements

[Qwen3.5](https://unsloth.ai/docs/models/qwen3.5) is highly recommended for selfware. It's a strong coder with excellent instruction following and thinking capabilities. Here are the total **VRAM + RAM** requirements at different quantization levels:

| Qwen3.5 Model | 3-bit | 4-bit | 6-bit | 8-bit | BF16 |
|----------------|-------|-------|-------|-------|------|
| **0.8B + 2B** | 3 GB | 3.5 GB | 5 GB | 7.5 GB | 9 GB |
| **4B** | 4.5 GB | 5.5 GB | 7 GB | 10 GB | 14 GB |
| **9B** | 5.5 GB | 6.5 GB | 9 GB | 13 GB | 19 GB |
| **27B** | 14 GB | 17 GB | 24 GB | 30 GB | 54 GB |
| **35B-A3B** (MoE) | 17 GB | 22 GB | 30 GB | 38 GB | 70 GB |
| **122B-A10B** (MoE) | 60 GB | 70 GB | 106 GB | 132 GB | 245 GB |
| **397B-A17B** (MoE) | 180 GB | 214 GB | 340 GB | 512 GB | 810 GB |

> Source: [Unsloth — Qwen3.5 Inference Requirements](https://unsloth.ai/docs/models/qwen3.5)

The **MoE models** (35B-A3B, 122B-A10B, 397B-A17B) only activate a fraction of parameters per token, making them significantly faster at inference despite their large parameter count.

### GPU Servers (vLLM / llama.cpp / SGLang)

| Model | Quant | VRAM | Recommended GPU | Context | SAB Score |
|-------|-------|------|-----------------|---------|-----------|
| **Qwen3-Coder-Next-FP8** | FP8 | 80+ GB | RTX 6000 Pro (96 GB) / H100 80 GB | 131K–1M | **90/100** (27 rounds on RTX 6000 Pro via SGLang at 131K ctx) |
| **Qwen3.5-Coder 35B-A3B** | Q4_K_M | 22 GB | **RTX 5090** (32 GB) | 32–128K | Best value |
| **Qwen3.5 27B** | Q4 | 17 GB | RTX 4090 / 3090 (24 GB) | 32–64K | Strong |
| **LFM2 24B-A2B** | 4-bit | 13 GB | RTX 4090 / 3090 (24 GB) | 32–64K | Good |
| **Qwen3.5 9B** | Q4 | 6.5 GB | RTX 4060 Ti (16 GB) | 16–32K | Decent |
| **LFM2.5 1.2B** | Q8 | 1.25 GB | Any GPU | 8–16K | Prototyping |

### Apple Silicon (MLX / Ollama / llama.cpp)

Mac uses unified memory — your total RAM determines what you can run:

| RAM | Recommended Model | Quant | Context | Use Case |
|-----|-------------------|-------|---------|----------|
| **96–128 GB** | Qwen3.5 35B-A3B | Q8 | 64–128K | Full SAB, production coding |
| **64 GB** | Qwen3.5 35B-A3B | Q4_K_M | 32–64K | Most scenarios, good context |
| **32 GB** | Qwen3.5 27B or LFM2 24B-A2B | 4-bit | 16–32K | Everyday coding |
| **24 GB** | Qwen3.5 9B | Q4 | 16–32K | Moderate tasks |
| **16 GB** | Qwen3.5 4B or LFM2.5 1.2B | Q8 | 8–16K | Lightweight, fast feedback |

> **Context window matters.** SAB scenarios work best with >=32K context. Adjust `max_tokens` in `selfware.toml` to match your model's context.

### Multi-Model Setup (Local + Remote)

For the evolution engine and architectural decisions, selfware supports a **hybrid setup** — a fast local model for tool execution and a stronger remote model for hypothesis generation:

```toml
# selfware.toml — hybrid local + remote setup

# Local workhorse: fast tool execution, code editing, verification
endpoint = "http://localhost:8000/v1"
model = "qwen3.5-27b"
max_tokens = 8192
context_length = 1010000

# Remote architect: stronger model for evolution hypotheses and architecture
[models.architect]
endpoint = "https://your-remote-endpoint.example.com/v1"
model = "txn545/Qwen3.5-122B-A10B-NVFP4"
max_tokens = 65536
context_length = 262144
modalities = ["text", "vision"]
```

This lets a 27B model handle the high-volume grind (file reads, edits, cargo checks) while a 122B MoE model provides the strategic direction for evolution and self-improvement.

### Quick Setup Examples

```bash
# RTX 6000 Pro 96 GB / H100 80 GB with SGLang (reference setup for 90/100 SAB; vLLM also supported)
python -m sglang.launch_server --model-path Qwen/Qwen3-Coder-Next-FP8 \
  --context-length 131072 --tool-call-parser qwen --reasoning-parser qwen3 --port 8000

# RTX 5090 with Qwen3.5 35B MoE (llama.cpp)
./llama-server -m qwen3.5-coder-35b-a3b-q4_k_m.gguf \
  -c 65536 -ngl 99 --port 8000

# RTX 4090 / 3090 with SGLang (recommended — native tool calling)
python -m sglang.launch_server --model-path Qwen/Qwen3.5-4B \
  --context-length 131072 --kv-cache-dtype fp8_e4m3 \
  --reasoning-parser qwen3 --tool-call-parser qwen --port 8000

# RTX 4090 with Qwen3.5 27B (vLLM)
vllm serve Qwen/Qwen3.5-27B-AWQ --max-model-len 32768

# Mac M2/M3/M4 with MLX
mlx_lm.server --model mlx-community/Qwen3.5-Coder-35B-A3B-4bit \
  --port 8000

# Any machine with Ollama
ollama run qwen3.5:4b

# Ultra-light (CPU or weak GPU)
ollama run qwen3.5:0.8b
```

### SGLang

SGLang provides native tool calling support with `--tool-call-parser qwen` and `--reasoning-parser qwen3`, which is the recommended way to run Qwen models with selfware. This gives you proper OpenAI-compatible function calling instead of XML-based parsing.

> Serving `qwen38-flash-next`? Use `--tool-call-parser qwen3_coder` instead — the `qwen` parser silently drops streamed tool calls for that model. See [docs/serving-sglang.md](docs/serving-sglang.md) for measured concurrency, chunked-prefill and prefix-caching flags.

**Single RTX 4090 / 3090 (24 GB) — Qwen3.5-4B:**

```bash
python -m sglang.launch_server \
  --model-path Qwen/Qwen3.5-4B \
  --trust-remote-code \
  --tensor-parallel-size 1 \
  --context-length 131072 \
  --attention-backend flashinfer \
  --mem-fraction-static 0.90 \
  --max-running-requests 32 \
  --chunked-prefill-size 8192 \
  --max-prefill-tokens 65536 \
  --kv-cache-dtype fp8_e4m3 \
  --disable-custom-all-reduce \
  --cuda-graph-max-bs 8 \
  --reasoning-parser qwen3 \
  --tool-call-parser qwen \
  --port 8000 \
  --host 0.0.0.0
```

**Single RTX 4090 / 3090 — Qwen3.5-9B (Q8):**

```bash
python -m sglang.launch_server \
  --model-path Qwen/Qwen3.5-9B \
  --trust-remote-code \
  --tensor-parallel-size 1 \
  --context-length 65536 \
  --attention-backend flashinfer \
  --mem-fraction-static 0.90 \
  --max-running-requests 16 \
  --chunked-prefill-size 8192 \
  --max-prefill-tokens 32768 \
  --kv-cache-dtype fp8_e4m3 \
  --disable-custom-all-reduce \
  --cuda-graph-max-bs 8 \
  --reasoning-parser qwen3 \
  --tool-call-parser qwen \
  --port 8000 \
  --host 0.0.0.0
```

**Dual RTX 4090 — Qwen3.5-27B-FP8 (hybrid Mamba/Attention, vLLM):**

```bash
# Qwen3.5-27B-FP8 on 2x RTX 4090 (46 GB total)
# Hybrid Gated Attention + Gated DeltaNet architecture, 131K context, ~24 tok/s
export VLLM_ALLOW_LONG_MAX_MODEL_LEN=1
export NCCL_P2P_DISABLE=1  # WSL2 workaround
export NCCL_IB_DISABLE=1
export NCCL_SHM_DISABLE=0

vllm serve Qwen/Qwen3.5-27B-FP8 \
  --tensor-parallel-size 2 \
  --kv-cache-dtype fp8 \
  --gpu-memory-utilization 0.90 \
  --max-model-len 131072 \
  --max-num-seqs 6 \
  --mamba-cache-dtype float16 \
  --enable-prefix-caching \
  --reasoning-parser qwen3 \
  --enable-auto-tool-choice \
  --tool-call-parser qwen3_coder \
  --served-model-name qwen3.5-27b \
  --trust-remote-code \
  --host 0.0.0.0 \
  --port 8000
```

> **Notes:**
> - FP8 weights (~27 GB) + fp8 KV cache gives ~1.94x concurrency at 131K context
> - `--mamba-cache-dtype float16` reduces SSM state memory for the hybrid DeltaNet layers
> - For 262K context, set `--max-model-len 262144` (concurrency drops to ~1x)
> - Decode throughput: ~24 tok/s per request on 2x RTX 4090

> **Tip:** When using vLLM with tool calling, set `native_function_calling = true` in your `selfware.toml`. Selfware supports both `reasoning_content` (SGLang/llama.cpp) and `reasoning` (vLLM) response fields.

### vLLM (single GPU)

```bash
vllm serve Qwen/Qwen3.5-4B --port 8000 --tensor-parallel-size 1 \
  --max-model-len 262144 --reasoning-parser qwen3 \
  --enable-auto-tool-choice --tool-call-parser qwen3_coder
```

### llama.cpp

**Kimi K2.5 Thinking on RTX 6000 Pro (96 GB VRAM + 1 TB RAM):**

```bash
llama.cpp/build/bin/llama-server \
    --model models/unsloth/Kimi-K2-Thinking-GGUF/Q4_K_S/Kimi-K2-Thinking-Q4_K_S-00001-of-00013.gguf \
    --alias "unsloth/Kimi-K2-Thinking" \
    --threads -1 \
    --n-gpu-layers 1999 \
    --temp 1 \
    --min_p 0.01 \
    --ctx-size 198304 \
    --seed 3407 \
    -fa on \
    --cache-type-k q4_0 \
    --cache-type-v q4_0 \
    --port 8000 \
    -ot ".ffn_.*_exps.=CPU" \
    --chat-template chatml \
    --special
```

**Qwen3.5-122B-A10B on RTX 6000 Pro:**

```bash
LLAMA_SET_ROWS=1 llama.cpp/build/bin/llama-server \
    --model models/models/unsloth/Qwen3.5-122B-A10B-GGUF/UD-Q4_K_XL/Qwen3.5-122B-A10B-UD-Q4_K_XL-00001-of-00003.gguf \
    --mmproj models/unsloth/Qwen3.5-122B-A10B-GGUF/mmproj-F16.gguf \
    --alias "Qwen3.5-122B-A10B" \
    --threads 64 \
    --n-gpu-layers 999 \
    --ctx-size 2097152 \
    --seed 3407 \
    -fa on \
    --cache-type-k q4_0 \
    --cache-type-v q4_0 \
    --port 8000 \
    --special \
    --chat-template chatml \
    -np 16
```

### LM Studio

LM Studio provides a GUI for running local models on Mac and Windows.

> **Important:** Set the Prompt Template to **Manual → ChatML** (not Jinja) to ensure tool calling works correctly. See the full **[LM Studio Mac Setup Guide](docs/LM_STUDIO_MAC_GUIDE.md)** for detailed instructions.

Enable **KV cache quantization** (set to Q4) to fit larger context windows in limited RAM.

---

## Features

### 70+ Built-in Tools

Selfware gives the LLM a full toolkit for autonomous coding:

| Category | Tools | Examples |
|----------|-------|---------|
| **File Tending** | Read, write, edit, multi-edit, tree | `file_read`, `file_write`, `file_edit`, `file_multi_edit`, `directory_tree` |
| **Git Cultivation** | Status, diff, commit, checkpoint, push | `git_status`, `git_diff`, `git_commit`, `git_checkpoint`, `git_push` |
| **Cargo Workshop** | Test, check, clippy, fmt | `cargo_test`, `cargo_check`, `cargo_clippy`, `cargo_fmt` |
| **Code Foraging** | Grep, glob, symbol search | `grep_search`, `glob_find`, `symbol_search` |
| **Shell** | Execute commands with safety checks | `shell_exec` |
| **PTY Shell** | Persistent interactive sessions | `pty_shell` |
| **Analysis** | AST introspection, metrics, code map, localization | `code_introspect`, `code_metrics`, `code_map`, `localize_issue` |
| **Knowledge & HTTP** | HTTP requests, browser fetch, knowledge graph | `http_request`, `browser_fetch`, `knowledge_query`, `knowledge_add` |
| **FIM Editing** | Fill-in-the-Middle AI code replacement | `file_fim_edit` |
| **Computer Control** | Mouse, keyboard, screen, window management | `computer_mouse`, `computer_keyboard`, `computer_screen`, `computer_window` |
| **LSP** | Semantic code intelligence | `lsp_goto_definition`, `lsp_find_references`, `lsp_document_symbols`, `lsp_hover` |
| **Browser Automation** | 28-action Playwright controller | `page_control` |
| **MCP Server** | Expose selfware tools to other AI systems | `selfware mcp-server` |

### Multi-Agent Swarm

A fixed fleet of **4 role agents** answers the same task in parallel — `-n` only caps how many run at once (1–16, per its help), it does not add agents:

```bash
selfware multi-chat -n 4
```

Roles: **Architect**, **Coder**, **Tester**, **Reviewer** — each with its own role-specific system prompt (more roles can be added mid-session with `/add <role>`). Each agent makes a single chat completion — no tool use, no agent loop — and the responses are aggregated for comparison, with per-run token/cost totals. With `--coordinator`, the swarm coordinator first assigns the task to role-matched agents and execution is gated on that assignment.

### Task Persistence & Recovery

Tasks survive crashes via automatic checkpointing:

```bash
# Start a long task
selfware run "Refactor the entire authentication system"

# Power outage? System crash? No problem.
selfware journal          # Browse saved checkpoints
selfware resume <task-id> # Pick up exactly where you left off
```

### Cognitive Architecture

The agent runs a Plan→Do→Verify→Reflect (PDVR) loop over working memory. PDVR is the loop structure the run iterates — not a guarantee of autonomous multi-step planning; complex goals still need to be scoped in the task itself:

```
    ╭─────────╮         ╭─────────╮
    │  PLAN   │────────▶│   DO    │
    ╰─────────╯         ╰─────────╯
         ▲                    │
         │                    ▼
    ╭─────────╮         ╭─────────╮
    │ REFLECT │◀────────│ VERIFY  │
    ╰─────────╯         ╰─────────╯
```

**Working Memory** tracks current plan, active hypothesis, open questions, and discovered facts. **Episodic Memory** learns from past sessions — what worked, your preferences, project patterns.

### Multi-Layer Safety

```
Request → Path Guardian → Command Sentinel → Protected Groves → Execute
```

- **Path validation**: allow/deny path globs scope the *file* tools to your workspace. Note: `shell_exec` is governed separately (a regex command filter), so shell commands are **not** bound by the file-deny globs, and there is **no OS-level sandbox** — containment is cooperative. See [docs/limitations.md](docs/limitations.md).
- **Command filtering**: Dangerous commands blocked by default
- **Protected branches**: Prevent force-push to main
- **SSRF protection**: URL validation on web requests
- **Evolution safety**: Cannot modify its own fitness function, SAB suite, or safety module

### Warm Terminal Aesthetic

Four color themes for your workshop:

| Theme | Style | Flag |
|-------|-------|------|
| **Amber** (default) | Warm amber, soil brown, garden green | `--theme amber` |
| **Ocean** | Cool blues and teals | `--theme ocean` |
| **Minimal** | Clean grayscale | `--theme minimal` |
| **High Contrast** | Accessibility-focused | `--theme high-contrast` |

Status messages use garden metaphors:
- **BLOOM** — Success, fresh growth
- **GROW** — Progress, on the right track
- **WILT** — Warning, needs attention
- **FROST** — Error, needs warmth

### Hooks System

Event-driven automation with three hook points: **PreToolUse**, **PostToolUse**, and **Stop**. Built-in presets for auto-commit, auto-format, and lint-on-edit. Configure hooks in `selfware.toml` or toggle them at runtime with `/hooks`.

```toml
[hooks]
enabled = true
presets = ["auto-commit", "auto-format", "lint-on-edit"]
```

Hooks from a project-local `selfware.toml` only activate after `selfware trust` in that checkout (see **Repo trust** above).

### MCP Integration

Selfware supports the **Model Context Protocol** as both client and server. Connect to external MCP servers (GitHub, Playwright, databases) to extend the agent's capabilities, or expose selfware's own tools to other AI systems via `selfware mcp-server`.

```toml
[mcp]
servers = [
    { name = "github", command = "npx", args = ["-y", "@modelcontextprotocol/server-github"] },
    { name = "playwright", command = "npx", args = ["-y", "@playwright/mcp-server"] },
]
```

MCP servers from a project-local `selfware.toml` only start after `selfware trust` in that checkout (see **Repo trust** above). All MCP tool invocations are checked by the safety gate, ensuring safe argument quoting, nested path boundaries, and credential leak prevention.

### LSP Integration

Semantic code intelligence via language servers (rust-analyzer, pyright, tsserver, gopls). Go-to-definition, find-references, document-symbols, and hover information are all available as agent tools, giving the LLM deep understanding of code structure.

### Doctor Mode

`selfware doctor` checks 30+ system dependencies (git, cargo, rustc, node, python, docker, etc.) and reports what is available. Use `selfware llm-doctor` for backend/model diagnostics and optimization hints.

### Interview Mode

Structured pre-task questions (language, framework, scope, testing preference) with smart defaults and auto-detection. The interview runs as part of `selfware init` when scaffolding a new project.

### Claude Code-like UI

ESC to interrupt generation, fixed input line for typing anytime, a work queue for messages typed while the agent is busy, and full input history. The interactive experience is designed to feel responsive even with slow local models.

### Visual Verification

Experimental screenshot capture and analysis scaffolding for UI testing. Screenshot capture works today; richer scoring and reporting are still being wired.

### Active Selections

Guided wizard with recommendations for project template, architecture, database, testing framework, and deployment strategy. The agent walks you through choices with opinionated defaults.

### Swarm Visualization

Animated multi-agent demo scenarios (via the hidden `selfware demo` command) render scripted terminal panels — agent avatars, token streams, activity levels — for demos and TUI development. These are canned animations, not a live view of a running session; live `multi-chat` progress is printed as per-agent event lines in the terminal.

### Inline Diff Viewer

Colored unified and side-by-side diffs with word-level highlighting before applying edits. Review every change the agent proposes before it touches your code.

### ZED Extension

IDE integration via the Zed editor extension. It launches `selfware lsp` for navigation and exposes `/selfware-graph` for workspace graph exploration.

---

## Evolution Engine — Recursive Self-Improvement

The evolution engine is selfware's most unique feature: it uses an LLM to generate code improvements to itself, then verifies them through compilation and testing. Only improvements that pass `cargo check` + `cargo test` survive.

### How It Works

```
┌──────────────┐     ┌──────────────┐     ┌──────────────┐
│  Generate    │────▶│  Apply       │────▶│  Verify      │
│  Hypotheses  │     │  Edits       │     │  (compile +  │
│  (LLM call)  │     │  (search/    │     │   test)      │
└──────────────┘     │   replace)   │     └──────┬───────┘
       ▲             └──────────────┘            │
       │                                         ▼
┌──────┴───────┐                          ┌──────────────┐
│  History +   │◀─────────────────────────│  Select or   │
│  Telemetry   │     fitness improved?    │  Rollback    │
└──────────────┘                          └──────────────┘
```

1. **Generate**: LLM reads your mutation target files and proposes N hypotheses as search-and-replace edits
2. **Apply**: Each hypothesis's edits are applied with fuzzy whitespace matching
3. **Verify**: `cargo check` → `cargo test` — if either fails, the hypothesis is rolled back
4. **Select**: If all tests pass and fitness improves, the change is committed as a **BLOOM**

### Running Evolution

```bash
# Build release binary (`self-improvement` is enabled in the default feature set)
cargo build --release

# Run 3 generations with 4 hypotheses each
./target/release/selfware evolve --generations 3 --population 4

# Dry run (show config, don't execute)
./target/release/selfware evolve --dry-run
```

### Configuring Mutation Targets

In `selfware.toml`, specify which files the evolution engine is allowed to modify:

```toml
[evolution]
# Prompt construction logic
prompt_logic = [
    "src/agent/planning.rs",
    "src/agent/loop_control.rs",
    "src/orchestration/planning.rs",
]

# Tool implementations
tool_code = [
    "src/tools/file.rs",
    "src/tools/search.rs",
    "src/tool_parser.rs",
]

# Cognitive architecture
cognitive = [
    "src/cognitive/memory_hierarchy.rs",
    "src/cognitive/episodic.rs",
    "src/memory.rs",
]

# Config keys the agent may tune
config_keys = ["temperature", "max_tokens", "token_budget"]
```

### Safety Invariants

The evolution engine **CANNOT** modify:

| Protected Path | Reason |
|----------------|--------|
| `src/evolution/` | Cannot modify its own evolution logic |
| `src/safety/` | Cannot weaken safety checks |
| `system_tests/` | Cannot modify its own benchmark suite |
| `benches/sab_*` | Cannot game fitness measurements |
| `.selfware/` | Cannot tamper with evolution lock or run state |

These are enforced at the code level via `PROTECTED_PATHS` in `src/evolve/mod.rs` (covering `src/evolution/`, `src/evolve/`, `src/safety/`, `src/testing/`, `system_tests/`, `tests/`, `benches/`, `formal/`, `scripts/`, `Cargo.toml`, `Cargo.lock`, `.github/`, `AGENTS.md`, and `.selfware/`).

### Evolution Output

The engine writes a JSONL event log to `.evolution-log.jsonl` for every generation:

```jsonl
{"event":"generation_start","generation":1,"timestamp":"2026-03-04T12:25:00Z"}
{"event":"hypothesis_result","generation":1,"hypothesis":"Cache token lookups","applied":true,"compiled":true,"tests_passed":true,"rating":"BLOOM"}
{"event":"generation_end","generation":1,"blooms":3,"frosts":1,"fitness_delta":10.0}
```

Successful improvements are auto-committed to the repo with descriptive messages:

```
Gen 1 BLOOM: Cache token lookups in FIM string joining
Gen 2 BLOOM: Optimize search-replace dispatch
Gen 3 BLOOM: Inline hot path in token counter
```

---

## SAB — Selfware Agentic Benchmark

A **12-scenario agentic coding benchmark** that measures how well a local LLM can autonomously fix bugs, write tests, refactor code, and optimize performance through selfware's agent loop.

### Scenarios

| Difficulty | Scenario | What It Tests |
|------------|----------|---------------|
| Easy | `easy_calculator` | Simple arithmetic bug fixes (3–4 bugs) |
| Easy | `easy_string_ops` | String manipulation bugs |
| Medium | `medium_json_merge` | JSON deep merge logic |
| Medium | `medium_bitset` | Bitwise operations and edge cases |
| Medium | `testgen_ringbuf` | Write 15+ tests for an untested ring buffer |
| Medium | `refactor_monolith` | Split a 210-line monolith into 4 modules |
| Hard | `hard_scheduler` | Multi-file scheduler with duration parsing |
| Hard | `hard_event_bus` | Event system with async subscribers |
| Hard | `security_audit` | Replace 5 vulnerable functions with secure alternatives |
| Hard | `perf_optimization` | Fix 5 O(n^2)/exponential algorithms |
| Hard | `codegen_task_runner` | Implement 12 `todo!()` method stubs |
| Expert | `expert_async_race` | Fix 4 concurrency bugs in a Tokio task pool |

### Scoring

Each scenario scores 0–100:
- **70 pts** — all tests pass after agent edits
- **20 pts** — agent also fixes intentionally broken tests
- **10 pts** — clean exit (no crash, no timeout)

Round ratings: **BLOOM** (>=85) · **GROW** (>=60) · **WILT** (>=30) · **FROST** (<30)

### Benchmark Results — Qwen3-Coder-Next-FP8

Tested on an **RTX 6000 Pro (96 GB VRAM)** workstation via [SGLang](https://github.com/architehc/sglang) (`131,072` context length, native tool calling; reproducible on equivalent `>= 80 GB` VRAM GPUs such as H100 80 GB), 6 parallel scenarios, 27 rounds (323 scenario runs; raw per-run logs and screenshots are written locally under `system_tests/projecte2e/reports/<timestamp>/` and live outside the git/crate repository):

| Metric | Value |
|--------|-------|
| Steady-state average (R2–R27) | **90/100** |
| Peak phase (R9–R27) | **91/100** |
| Best round | **96/100** (achieved 8 times) |
| Perfect rounds (12/12 pass) | **16 out of 27** |
| BLOOM rounds (>=85) | **22 out of 27** |
| S-tier scenarios (100% reliable) | 5 of 12 |

<details>
<summary>Full round-by-round results</summary>

| Round | Score | Rating | Passed |
|-------|-------|--------|--------|
| R1 | 60/100 | GROW | 7/11 |
| R2 | 96/100 | BLOOM | 12/12 |
| R3 | 70/100 | GROW | 9/12 |
| R4 | 87/100 | BLOOM | 11/12 |
| R5 | 79/100 | GROW | 10/12 |
| R6 | 81/100 | GROW | 10/12 |
| R7 | 87/100 | BLOOM | 11/12 |
| R8 | 89/100 | BLOOM | 11/12 |
| R9 | 95/100 | BLOOM | 12/12 |
| R10 | 95/100 | BLOOM | 12/12 |
| R11 | 96/100 | BLOOM | 12/12 |
| R12 | 87/100 | BLOOM | 11/12 |
| R13 | 96/100 | BLOOM | 12/12 |
| R14 | 88/100 | BLOOM | 11/12 |
| R15 | 95/100 | BLOOM | 12/12 |
| R16 | 95/100 | BLOOM | 12/12 |
| R17 | 95/100 | BLOOM | 12/12 |
| R18 | 96/100 | BLOOM | 12/12 |
| R19 | 96/100 | BLOOM | 12/12 |
| R20 | 96/100 | BLOOM | 12/12 |
| R21 | 89/100 | BLOOM | 11/12 |
| R22 | 87/100 | BLOOM | 11/12 |
| R23 | 96/100 | BLOOM | 12/12 |
| R24 | 87/100 | BLOOM | 11/12 |
| R25 | 90/100 | BLOOM | 11/12 |
| R26 | 95/100 | BLOOM | 12/12 |
| R27 | 73/100 | GROW | 9/12 |

</details>

### Scenario Reliability

| Tier | Scenarios | Pass Rate |
|------|-----------|-----------|
| **S** (100%) | `easy_calculator`, `easy_string_ops`, `medium_json_merge`, `perf_optimization`, `codegen_task_runner` | 100% |
| **A** (>80%) | `hard_scheduler`, `hard_event_bus`, `expert_async_race`, `medium_bitset` | 89–96% |
| **B** (50–80%) | `security_audit`, `testgen_ringbuf`, `refactor_monolith` | 70–74% |

### Running Your Own Benchmark

```bash
export ENDPOINT="http://localhost:8000/v1"
export MODEL="Qwen/Qwen3-Coder-Next-FP8"
export MAX_PARALLEL=6

bash system_tests/projecte2e/run_full_sab.sh

# Results in system_tests/projecte2e/reports/<timestamp>/
```

---

## CLI Reference

| Command | Alias | Description |
|---------|-------|-------------|
| `selfware chat` | `c` | Interactive chat session |
| `selfware multi-chat` | `m` | Multi-agent swarm chat |
| `selfware artifact-harness <task>` | | Read-only, evidence-bound artifact analysis |
| `selfware run <task>` | `r` | Execute a specific task |
| `selfware analyze <path>` | `a` | Survey codebase structure |
| `selfware garden` | | View code as a digital garden |
| `selfware journal` | `j` | Browse checkpoint entries |
| `selfware resume <id>` | | Resume from checkpoint |
| `selfware status` | | Show workshop stats |
| `selfware workflow validate <file>` | `w validate` | Validate a workflow file |
| `selfware workflow run <file>` | `w run` | Run a workflow file |
| `selfware workflow list` | `w list` | List workflows in the current directory |
| `selfware init` | | Setup wizard |
| `selfware boot` | | Zero-key recipe-card wizard (`--chat`, `--check`, `--cards`) |
| `selfware engine <cmd>` | | Hardware & runtime engine (`probe`, `status`, `preflight`, `packs`, `plan`) |
| `selfware models <cmd>` | | 4-tier local GGUF cohort (`list`, `fit`, `inspect`) |
| `selfware evolve` | | Run evolution engine |
| `selfware improve` | | Self-improvement pass |
| `selfware doctor` | | System dependency check |
| `selfware llm-doctor` | | LLM backend diagnostics |
| `selfware mcp-server` | | Run as MCP server |
| `selfware lsp` | | Run as LSP server (stub) |
| `selfware demo` | | Run animated demo |
| `selfware dashboard` | | Launch TUI dashboard |

> **Cargo features:** `tui`, `resilience`, `execution-modes`, `log-analysis`, `self-improvement`, and `consolidation` are all enabled in `default`. Only `--no-default-features` builds need explicit `--features self-improvement` or `--features tui`. Optional modules use `--features extras` (`hot-reload`, `vlm-bench`, `bench-harness`, `telemetry` [OpenTelemetry OTLP + Prometheus], `screen-capture`) and `--features redis`.

### Global Flags

| Flag | Description |
|------|-------------|
| `-p <PROMPT>` | Headless mode: run prompt and exit |
| `-C <DIR>` | Set working directory |
| `-m <MODE>` | Execution mode: `normal`, `auto-edit`, `yolo`, `daemon` |
| `-y` | Shortcut for `--mode=yolo` |
| `--tui` | Launch TUI dashboard |
| `--theme <THEME>` | Color theme: `amber`, `ocean`, `minimal`, `high-contrast` |
| `--compact` | Dense output, less chrome |
| `-v, --verbose` | Detailed tool output |
| `--show-tokens` | Display token usage after each response |
| `--ascii` | ASCII-only output (no emoji) |
| `--plan` | Plan mode (read-only, no edits) |
| `--resume-session <name>` | Resume a named session |
| `--continue` | Resume the most recent task from the journal |
| `--autocontinue` | At startup, resume the most recent incomplete task (including one stopped at the iteration cap) |
| `--output-format <FMT>` | Headless output: `text`, `json`, or `stream-json` (see [Exit codes](#exit-codes)) |
| `--no-color` | Disable colored output |

### Environment Variables

| Variable | Description | Default |
|----------|-------------|---------|
| `SELFWARE_ENDPOINT` | LLM API endpoint | `https://llm.selfware.design/v1` (or configured endpoint) |
| `SELFWARE_MODEL` | Model name | `deepseek-v4.1-flash` |
| `SELFWARE_API_KEY` | API key (if required) | None |
| `SELFWARE_MAX_TOKENS` | Max tokens per response | `65536` |
| `SELFWARE_TEMPERATURE` | Sampling temperature | `1.0` |
| `SELFWARE_TIMEOUT` | Per-step timeout (seconds) | `300` |
| `SELFWARE_DEBUG` | Enable debug logging | Disabled |
| `SELFWARE_ASCII` | Force ASCII-only mode | Disabled |
| `SELFWARE_ALLOW_PLAINTEXT_REMOTE` | Set `1` to allow sending the API key over plaintext HTTP to a *trusted* remote endpoint (e.g. a LAN inference box). Default refuses. | Disabled |
| `SELFWARE_BOOT_MODEL` | Select local cohort model (`boot-assistant`, `lfm3-1.7b-gsq-1gb`, `lfm3-1.7b-gsq-slq`, `ternary-bonsai-2.5-27b-ptq1`, `inkling-2-mini-gsq-rco-q2k-xl`) | Auto |
| `SELFWARE_SIMULATE_HARDWARE_JSON` | Inline JSON or `@path.json` hardware profile for deterministic cross-infrastructure verification (marks `simulated: true`) | Disabled |
| `NO_COLOR` | Disable colors (standard) | Disabled |

### Interactive Commands

During a chat session, use slash commands to control the agent:

| Command | Description |
|---------|-------------|
| `/plan` | Toggle plan mode (read-only, no edits) |
| `/think` | Toggle extended thinking |
| `/hooks` | Toggle hook presets on/off |
| `/queue` | View and manage the work queue |
| `/endpoint scout` | Probe and rank healthy local, LAN, and cloud endpoints |
| `/endpoint upgrade <tier>` | Switch local cohort tier (`gemma`, `lfm3`, `lfm3-256k`, `slq`, `bonsai`, `inkling`) |

---

## Slow Model Support

Designed for local LLMs on consumer hardware (`src/api/client.rs` & `src/config/agent.rs`). Rather than fixed speed buckets, `ApiClient` sizes each call's response/stream deadline dynamically from measured whole-call generation throughput (`tok/s`):

- **Dynamic throughput estimate:** `ceil((max_tokens / effective_tps) * 2.5)` using `speed_tracker`'s measured `tok/s` (defaulting before the first measurement to `3.0 tok/s` for local endpoints and `30.0 tok/s` for remote endpoints).
- **Floor & ceiling:** Floored at `max(600s, agent.step_timeout_secs)` (`10 min` minimum) and clamped at **`7200s` (`2 hours`)** so neither slow local prefills nor endless streaming monologues hang unboundedly.
- **Explicit overrides:** Raise `agent.step_timeout_secs` (default `300s`, or `SELFWARE_TIMEOUT`) to lift the per-step tool/header floor (up to `7200s` on LLM responses), or set `agent.max_call_secs` to tighten the hard per-call wall-time cap (e.g. `1628` in the `qwen38` profile) alongside `agent.max_wall_secs` for overall run duration.

---

## Project Structure

```
src/
├── agent/          Core agent logic, checkpointing, execution
├── tools/          70+ tool implementations (file, git, cargo, search, shell, FIM, computer, LSP, browser)
├── api/            LLM client with timeout, retry, streaming
├── ui/             Terminal aesthetic (themes, animations, banners, fox mascot)
│   ├── tui/        Full ratatui dashboard (garden view, swarm widgets, particles)
│   └── task_display.rs   Task progress display
├── analysis/       Code analysis, BM25 search, vector store
├── cognitive/      PDVR cycle, working/episodic memory, RAG, token budget
├── config/         Configuration management (TOML + env + CLI)
├── hooks/          Event-driven hook system (PreToolUse, PostToolUse, Stop)
├── mcp/            MCP client + server (JSON-RPC 2.0, stdio transport)
├── lsp/            LSP client (rust-analyzer, pyright, tsserver, gopls)
├── computer/       Desktop automation (mouse, keyboard, screen capture, window management)
├── devops/         Container support, process manager
├── boot/           Day-0 hardware-guided bootstrap, recipe cards, background monitor, `--offline` latch
├── engine/         Pure-Rust GGUF inference engines, quantized KV caches, Metal/CUDA/HIP/Vulkan kernels
├── evolve/         Grounded review, protected-path enforcement (`PROTECTED_PATHS`), `/panel`, DeviceMesh
├── evolution/      Recursive self-improvement engine (`self-improvement`, enabled in default features)
│   ├── daemon.rs   Main evolution loop + LLM hypothesis generation
│   ├── fitness.rs  SAB-based fitness scoring
│   └── tournament.rs  Parallel hypothesis evaluation
├── observability/  OpenTelemetry tracing, Prometheus metrics (`--features telemetry` / `extras`)
├── orchestration/  Multi-agent swarm, planning, workflows
├── safety/         Path validation, command filtering, taint airlock, secret redaction, JSONL audit logging
├── self_healing/   Error classification, recovery, exponential backoff
├── session/        Checkpoint persistence, encrypted/owner-only chat stores
├── testing/        Verification, contract testing, workflow DSL, multi-language QA
├── doctor.rs       System dependency diagnostics (30+ checks)
├── llm_doctor.rs   LLM configuration diagnostics and optimization
├── interview.rs    Pre-task interview with smart defaults
├── memory.rs       Memory management
├── tool_parser.rs  Robust multi-format XML & native tool-call parser
└── token_count.rs  Measured BPE token accounting (`tiktoken` + local-cache HF tokenizers)

formal/             Lean 4 formal verification suite (49 `.lean` specs, 46 JSON tables, 3,939 rows, `./scripts/check_formal.sh`)
scripts/            CI parity (`check_ci_parity.sh`), MS8 mobile 3-artifact CI / 4-artifact store receipt verifier (`verify_mobile_artifact_bound_evidence.py`), and stdlib `synth_workflows/` + 25-situation loopback device-endpoint verifier (`verify_device_endpoint_use_cases.py`)
zed-extension/      ZED editor extension (WASM-based)
docs/               User & reference documentation (32 top-level Markdown guides, 107 git-tracked Markdown docs; 106 excluding docs/reviews/)
```

---

## Development

### Run Tests

```bash
# Endpoint-free suite (the feature set exercised by CI)
cargo test --features extras

# Quick unit tests only
cargo test --lib --features extras

# Evolution engine tests (`self-improvement` is enabled by default)
cargo test --lib evolution::
cargo test --test evolution_integration_test

# Endpoint-dependent integration tests with a real LLM
SELFWARE_ENDPOINT=http://localhost:8000/v1 \
  cargo test --features integration --test integration
```

### Test Coverage

```bash
cargo llvm-cov --features extras --html
```

CI publishes the measured report and currently enforces a 60% line-coverage
floor. The endpoint-free integration target is included in that report;
endpoint-dependent tests are run separately against a configured service.

### Code Quality

```bash
cargo fmt -- --check
cargo clippy --all-targets -- -D warnings
cargo clippy --all-targets --all-features -- -D warnings
scripts/check_ci_parity.sh
```

---

## Documentation

Full guides are available in the [`docs/`](docs/) directory:

| Guide | Description |
|-------|-------------|
| [Getting Started](docs/getting-started.md) | Installation, first run, basic usage |
| [Configuration](docs/configuration.md) | All config options, TOML reference |
| [Tools Reference](docs/tools.md) | Complete tool catalog with examples |
| [Interactive Commands](docs/interactive-commands.md) | Slash commands and shortcuts |
| [Hooks](docs/hooks.md) | Event-driven automation setup |
| [MCP](docs/mcp.md) | MCP client and server configuration |
| [Doctor](docs/doctor.md) | System and LLM diagnostics |
| [Codegraph JSON Schema](docs/codegraph-schema.md) | Canonical `codegraph.json` v2 schema for CLI and editor plugins |
| [Serving with SGLang](docs/serving-sglang.md) | Measured SGLang launch flags for `qwen38-flash-next`-class models |
| [ZED Extension](docs/zed-extension.md) | IDE integration via ZED |
| [Privacy Policy](PRIVACY.md) | Local-first defaults, opt-in OTLP/remote endpoints, and two-layer `--offline` / `--sandbox` containment |
| [Website Redesign Guidelines](docs/SELFWARE_DESIGN_WEBSITE_GUIDELINES.md) | Anti-slop engineering specification & blueprint for `selfware.design` |

---

## Privacy & Network Guarantees

- **Zero telemetry & transparent default endpoint**: Selfware collects **zero** background telemetry or analytics and never phones home for updates. When no config file, `SELFWARE_ENDPOINT`, or local bootstrap card is set, `Config::default()` compiles in `endpoint = "https://llm.selfware.design/v1"` (`model = "deepseek-v4.1-flash"`); run `selfware boot`, `selfware init`, or configure `selfware.toml` / `~/.config/selfware/config.toml` to bind a local loopback server (`http://127.0.0.1:8000/v1`, `http://127.0.0.1:8787/v1`, `http://127.0.0.1:11434/v1`).
- **Explicitly configured connections & repository trust**: Network traffic leaves your machine only when connecting to your active non-loopback LLM `endpoint`, an explicitly configured OpenTelemetry OTLP collector (`OTEL_EXPORTER_OTLP_ENDPOINT`), an explicit model/runtime download (`selfware boot`, `selfware guide --use`, `selfware models download`, or opt-in `SELFWARE_ALLOW_HF_TOKENIZER_DOWNLOAD=1` forwarding `HF_TOKEN` strictly to `https://huggingface.co`), an opt-in loopback Phi speech worker (`SELFWARE_PHI_TTS_ENDPOINT` + `SELFWARE_PHI_TTS_TOKEN`), or an invoked MCP server / network tool. Untrusted repository `selfware.toml` files cannot redirect conversations or API keys to remote endpoints without `selfware trust`.
- **Two-layer loopback-only `--offline` mode**: Passing `--offline` (or `SELFWARE_OFFLINE=1` / `[agent] offline_mode = true`) enforces a **two-layer loopback-only offline policy**: (1) **cooperative userspace & harness enforcement** refuses non-loopback connections (`offline_egress_blocked`) across Selfware's built-in HTTP/LLM client (including `Config::default()`'s remote endpoint), `doctor` / `boot --check`, boot/runtime-pack/model/tokenizer fetches, benchmark runners, OTLP export, URL validators, built-in network/package/container tools (`http_request`, `vision_analyze`, `browser_*`, `page_control`, `package_*`, `git_push`, `models_*`, `container_pull`, `compose_up`, `container_run` forced to `--network=none --pull=never`, and `container_build` forced to `--network=none --pull=false`), and known command-launcher gates (`shell_exec`, `pty_shell`, `process_start`, `hooks`, `MCP` stdio) while propagating cooperative offline registry/hub environment flags (`CARGO_NET_OFFLINE=true` + `cargo --offline`, `PIP_NO_INDEX=1`, `npm_config_offline=true`, `HF_HUB_OFFLINE=1`, `TRANSFORMERS_OFFLINE=1`) and keeping local `127.0.0.1` / `::1` / `localhost` inference available; and (2) **OS network-namespace / container syscall containment (`--sandbox`)** — because an unprivileged userspace process on macOS, Windows, or Linux cannot intercept raw `connect()` syscalls made directly by arbitrary native executables, unknown launchers, custom `build.rs` / compiled test binaries, or third-party MCP servers, universal zero-egress requires pairing `--offline` with `--sandbox` (`--network=none` OS network-namespace / container containment or `deploy/contained/run-contained.sh`). See [PRIVACY.md](PRIVACY.md) for full details.

---

## Troubleshooting

**"Connection refused"** — Is your LLM backend running?
```bash
curl http://localhost:8000/v1/models
```

**"Request timeout"** — Adaptive LLM response deadlines already scale from `600s` up to `7200s` (`2 hours`) based on measured `tok/s`; you can raise the per-step floor (up to `7200s` for LLM responses) or adjust any explicit per-call cap:
```toml
[agent]
step_timeout_secs = 1800  # 30 min step/header floor (LLM adaptive ceiling is 7200s)
# max_call_secs = 3600    # optional hard cap per single LLM call
```

**"Safety check failed"** — Check `allowed_paths` in your config. The agent only accesses paths you permit.

**Evolution produces no BLOOMs** — Common causes:
- Model response truncated → increase `max_tokens` in config
- Thinking mode consuming tokens → the engine disables it automatically with `/no_think`
- Patch context mismatch → the engine uses fuzzy whitespace matching to handle this

---

## License

MIT License

## Sponsors

Sponsored by **[Trebuchet Network](https://trebuchet.network)**

## Acknowledgments

- Built for [Qwen3-Coder](https://qwenlm.github.io/), [Kimi K2.5](https://kimi.moonshot.cn/), [LFM2](https://www.liquid.ai/), and other local LLMs
- Model downloads and quantizations via [Unsloth](https://unsloth.ai/docs/models/qwen3.5)
- Inspired by the [AiSocratic](https://aisocratic.org/) movement
- UI philosophy: software should feel like a warm workshop, not a cold datacenter

---

```
    "Tend your garden. The code will grow."
                                    — selfware proverb
```
