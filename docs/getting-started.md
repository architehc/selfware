<p align="center">
  <img src="../assets/logo/selfware-seal.png" alt="Selfware Wax Seal Logo" width="128" />
</p>

# Getting Started with Selfware

## Installation

### Prebuilt binary (recommended for Day-0)

The Day-0 installers download the release archive for your OS/architecture,
cryptographically verify its SHA-256 checksum and Sigstore `cosign` keyless OIDC
signature before extracting, and keep the bundled `bin/llama-server` runtime and
`models/` GGUF weights co-located with `selfware` so offline `selfware boot` and
`selfware guide` work immediately.

**Linux & macOS** (requires `curl`, `tar`/`unzip`, `sha256sum` or `shasum`, and Sigstore `cosign` v2+ for keyless OIDC signature verification — or pair an explicit `--sha256 <64-hex>` with `--allow-unverified-cosign`):

```bash
curl -fsSL https://raw.githubusercontent.com/architehc/selfware/main/scripts/install.sh | bash
```

Pinned, SHA-256-verified, or custom-directory options:

```bash
curl -fsSL https://raw.githubusercontent.com/architehc/selfware/main/scripts/install.sh | bash -s -- \
  --version v0.9.22 \
  --sha256 <64-hex-sha256> \
  --install-dir "$HOME/.local/share/selfware" \
  --dry-run
```

**Windows (PowerShell, x86_64)** (requires Windows 10/11 or Windows Server 2019+ `x86_64`, Windows PowerShell 5.1+ or PowerShell 7+ `pwsh`, TLS 1.2 outbound HTTPS to GitHub Releases, built-in `Get-FileHash` & `Expand-Archive` from `Microsoft.PowerShell.Utility` / `Microsoft.PowerShell.Archive`, and Sigstore `cosign.exe` v2+ on `PATH` — or pair an explicit `-Sha256 <64-hex>` with `-AllowUnverifiedCosign`, or use `-AllowUnverified` for air-gapped `-FromArchive` installs without reachable manifests):

```powershell
irm https://raw.githubusercontent.com/architehc/selfware/main/scripts/install.ps1 | iex
```

Or run locally with explicit parameters (add `-AllowUnverifiedCosign` when `cosign.exe` v2+ is not installed on `PATH`):

```powershell
.\scripts\install.ps1 -Version v0.9.22 -Sha256 <64-hex-sha256> -InstallDir "$env:LOCALAPPDATA\selfware" -DryRun
```

### Compile from source

Both methods below compile from source, which requires a few native packages.
On Debian/Ubuntu:

```bash
sudo apt-get update && sudo apt-get install -y \
  pkg-config libssl-dev cmake libdbus-1-dev \
  libxcb1-dev libxcb-randr0-dev libxcb-shm0-dev libxcb-composite0-dev
```

### From Git

```bash
cargo install --git https://github.com/architehc/selfware
```

### From source

```bash
git clone https://github.com/architehc/selfware
cd selfware
cargo install --path .
```

### Verify installation

```bash
selfware --version
```

### Run doctor first

Before doing anything else, run the system doctor to verify core dependencies are available:

```bash
selfware doctor
```

This checks core tools (rustc, cargo, git), optional language runtimes, browser automation, and computer control. Run `selfware llm-doctor` separately if you want backend/model diagnostics.

## First Run

Bootstrap the local Day-0 assistant and hardware-ranked small-model guide (offline-capable with the bundled runtime):

```bash
selfware boot --auto --guide
```

You can also run `selfware boot` directly for the interactive setup wizard or `selfware guide --models` to inspect hardware-ranked local models.

Start an interactive chat session:

```bash
selfware chat
```

Or run a one-shot task:

```bash
selfware -p "Explain what this project does"
```

Or run a named task:

```bash
selfware run "Add error handling to src/main.rs"
```

Or answer a few structured interview questions (language, framework, testing strategy, etc.) while scaffolding a new project:

```bash
selfware init
```

## Configuration

Selfware looks for configuration in this order:

1. `--config <path>` CLI flag
2. `SELFWARE_CONFIG` environment variable
3. `selfware.toml` in the current directory
4. `~/.config/selfware/config.toml`

If no config file is found, `Config::default()` compiles in `endpoint = "https://llm.selfware.design/v1"` and `model = "deepseek-v4.1-flash"`. For OpenRouter or a local loopback backend, write a config file (or run `selfware boot` / `selfware init`) pointing at it; pass `--offline` (or `SELFWARE_OFFLINE=1`) to enforce strict loopback-only zero internet egress. For recommended settings on supported models, see
[Built-in Model Profiles](../README.md#built-in-model-profiles).

### Create your config

Run the setup wizard:

```bash
selfware init
```

Or create the file manually (see the backend examples below), then restrict
permissions:

```bash
mkdir -p ~/.config/selfware
$EDITOR ~/.config/selfware/config.toml   # see examples below
chmod 600 ~/.config/selfware/config.toml
```

### Local LLM with LM Studio

```toml
endpoint = "http://localhost:1234/v1"
model = "lmstudio-community/Qwen3-Coder-Next-FP8"
max_tokens = 65536
temperature = 1.0
```

### Local LLM with sglang

```toml
endpoint = "http://localhost:30000/v1"
model = "Qwen/Qwen3-Coder-Next-FP8"
max_tokens = 65536
temperature = 1.0

[extra_body]
chat_template_kwargs = { enable_thinking = false }
```

### Local LLM with vllm

```toml
endpoint = "http://localhost:8000/v1"
model = "Qwen/Qwen3-Coder-Next-FP8"
max_tokens = 65536
temperature = 1.0
```

### Local LLM with Ollama

```toml
endpoint = "http://localhost:11434/v1"
model = "qwen3:coder"
max_tokens = 65536
temperature = 1.0
```

### Cloud API (OpenAI-compatible)

```toml
endpoint = "https://api.openai.com/v1"
model = "gpt-4o"
max_tokens = 16384
temperature = 0.7
```

Set the API key securely (do not put it in the config file):

```bash
# Option 1: Environment variable (recommended)
export SELFWARE_API_KEY="sk-..."

# Option 2: OS keyring
selfware config set-key "sk-..."
```

Selfware also reads from the OS keyring if a key is already stored there; `selfware config set-key` writes to it (prompting for the key when the argument is omitted).

### Multiple model profiles

Define named profiles for different backends (e.g., a fast coder and a vision model):

```toml
endpoint = "http://localhost:8000/v1"
model = "Qwen/Qwen3-Coder-Next-FP8"

[models.coder]
endpoint = "http://localhost:8000/v1"
model = "Qwen/Qwen3-Coder-Next-FP8"
max_tokens = 65536
modalities = ["text"]

[models.vision]
endpoint = "http://localhost:8001/v1"
model = "Qwen/Qwen2.5-VL-72B"
max_tokens = 8192
modalities = ["text", "vision"]
context_length = 32768
```

## Running Doctor

Check that all dependencies are available:

```bash
selfware doctor
```

This checks:
- **Core** (required): `rustc`, `cargo`, `git`
- **Languages** (optional): `node`, `python`, `go`
- **Rust tools**: `clippy`, `rustfmt`, `tarpaulin`
- **Container tools**: `docker`, `docker-compose`
- **Browser automation**: `chromium`, `playwright`
- **Computer control**: `ImageMagick`, `ffmpeg`, screen capture

## Basic Commands

| Command | Alias | Description |
|---------|-------|-------------|
| `selfware chat` | `selfware c` | Interactive chat session |
| `selfware run "<task>"` | `selfware r "<task>"` | Run a specific task |
| `selfware analyze <path>` | `selfware a <path>` | Analyze a codebase |
| `selfware doctor` | | System diagnostics |
| `selfware llm-doctor` | | LLM backend diagnostics |
| `selfware boot` | | Day-0 hardware probe, bundled FunctionGemma setup, and config wizard (`--auto`, `--guide`, `--check`) |
| `selfware guide` | | Hardware-ranked small-model picker (`--models`, `--use <slug>`) and interactive tour |
| `selfware init` | | First-time setup wizard |
| `selfware journal` | `selfware j` | Browse task history |
| `selfware status` | | Show agent statistics |
| `selfware lsp` | | Start LSP server mode |
| `selfware mcp-server` | | Run as MCP server (expose tools to other AI clients) |
| `selfware workflow validate <file>` | `selfware w validate <file>` | Validate a workflow file |
| `selfware workflow run <file>` | `selfware w run <file>` | Execute a workflow (`--resume <run-id>` skips only completed steps whose definition, effective input/variable SHA-256 digest, and transitive upstream `depends_on` outputs are unchanged, while preserving cumulative token, tool-call, and wall-clock budgets) |
| `selfware workflow list` | `selfware w list` | List workflows in the current directory |

## CLI Flags

| Flag | Short | Description |
|------|-------|-------------|
| `--prompt <text>` | `-p` | Headless mode: run prompt and exit |
| `--config <file>` | `-c` | Config file path |
| `--workdir <dir>` | `-C` | Change working directory |
| `--mode <mode>` | `-m` | Execution mode: `normal`, `auto-edit`, `yolo`, `daemon` |
| `--yolo` | `-y` | Shortcut for `--mode=yolo` |
| `--daemon` | | Shortcut for `--mode=daemon` |
| `--plan` | | Plan mode: propose tools without executing |
| `--compact` | | Compact output (less chrome) |
| `--verbose` | `-v` | Verbose tool output |
| `--show-tokens` | | Always display token usage |
| `--theme <name>` | | Color theme: `amber`, `ocean`, `minimal`, `high-contrast` |
| `--no-color` | | Disable colored output |
| `--ascii` | | ASCII-only output (no emoji) |
| `--resume-session <name>` | | Resume a saved chat session |

## Execution Modes

| Mode | Description |
|------|-------------|
| `normal` | Ask before tools that write files, run shell commands, install packages, reach the network or change git history; read-only tools and plain `cargo_check` / `cargo_test` / `cargo_clippy` (without `fix`) run without asking (default) |
| `auto-edit` | Auto-approve file reads/writes, ask for shell commands |
| `yolo` | Auto-approve all tool executions |
| `daemon` | Permanent YOLO mode, runs autonomously |

Headless (`-p`, `run`, stdin not a terminal) in `normal` mode runs the
read-only tools and plain read-only shell commands (`ls`, `wc`, `grep`/`rg`,
`find` without `-exec`/`-delete`, `git status/log/diff/show`; the same
classifier headless `auto-edit` uses) and stops at the first call that would
need a confirmation — a write, a build or test run (`cargo test`/`check`/
`clippy`, `cargo tree`/`metadata`, `pytest`, `npm test`, scripts), an option
that writes or runs a program, network — before it executes. A "plain" read
has no command or process substitution (`$(…)`, backticks, `<(…)`), no
environment assignment that steers a program (`GIT_EXTERNAL_DIFF=…`,
`PAGER=…`; only locale/colour/terminal variables are allowed), no redirection
that writes a file, and never names a denied or credential path through any
reader (`jq . .env`, `git show HEAD:.env`). A read that would reach such a
path without naming it — a recursive search (`grep -r KEY .` next to
`.env`) or a git command that prints file content (`git show`, `git log
-p`, `git diff` in a repository that tracks, or once committed, `.env`) —
is answered with a tool error instead and the run goes on; listing forms
(`git log`, `git diff --stat`) still run. A `git` read runs only in a
repository whose own `.git/config` names no program (fsmonitor, textconv,
filters, pager) or that you trusted with `selfware trust`. If you set
`safety.require_confirmation` yourself and list `shell_exec`, every shell
call stops headless, reads included. A stopped run fails with exit code `6`
(`PERMISSION_REQUIRED` in `--output-format json` / `stream-json`) and the
message names the tool and the fix (`-m auto-edit` or `-m yolo`). A read-only
review therefore works headless without granting writes.

## Next Steps

- [Configuration Reference](configuration.md) -- all config options
- [Tool Reference](tools.md) -- available tools
- [Interactive Commands](interactive-commands.md) -- slash commands
- [Hooks](hooks.md) -- event-driven automation
- [MCP Integration](mcp.md) -- external tool servers and MCP server mode
- [Doctor & Troubleshooting](doctor.md) -- system diagnostics and LLM doctor
