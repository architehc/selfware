# Configuration Reference

Selfware is configured via TOML files. Config is loaded from (in order of priority):

1. `--config <path>` CLI argument
2. `SELFWARE_CONFIG` environment variable
3. `selfware.toml` in the current directory
4. `~/.config/selfware/config.toml`

The first file found is the one loaded, with one exception: a `selfware.toml`
discovered in the current directory that you have not trusted (`selfware
trust`) does not replace your `~/.config/selfware/config.toml` — the home
config stays the base and the checkout file only overlays non-privileged keys
(model, `context_length`, `[agent]` limits, `[ui]`, …). Its `endpoint` (when
the home config sets an endpoint or `api_key`), `api_key`, `execution_mode`,
`[safety]`, `[[hooks]]`, `[mcp]`, `[yolo]`, `[agent] post_edit_test_command` /
`require_verification_before_completion` and profile endpoints / credentials
are ignored with a warning, so a repository cannot withdraw your own deny
globs, hooks or endpoint by shipping a config file. Trusting the repository
restores the plain first-file-wins selection.

## Precedence Chain

Once a config file is selected, individual *values* are resolved through a
cascade. Higher layers override lower layers:

```
built-in defaults  <  model-defaults profile  <  TOML file  <  env var  <  CLI flag
```

| Layer | Example source | Notes |
|-------|----------------|-------|
| 1. Built-in defaults | `default_endpoint()`, `default_temperature()` | Compiled in |
| 2. Model-defaults profile | Built-in rule matched by the configured model name (e.g. Nemotron 3 Ultra, GLM-5.2, Qwen3.6) | Fills only fields you did **not** set explicitly via TOML or env |
| 3. TOML file | `selfware.toml` top-level fields | Loaded once |
| 4. Env var | `SELFWARE_TEMPERATURE=0.2` | Per-process |
| 5. CLI flag | `selfware --max-turns 20` | Per-invocation; only some settings have flags |

`--endpoint <URL>` and `--model <MODEL>` are global CLI flags (overriding
`endpoint` and `model` per invocation, alongside `SELFWARE_ENDPOINT` and
`SELFWARE_MODEL`; endpoint-benchmarking and diagnostic subcommands such as
`selfware bench`, `selfware long-run`, and `selfware doctor` also accept
`-e` / `--endpoint`), whereas `temperature` does not have a `--temperature`
CLI flag — configure `temperature` in TOML, select a `--profile <name>`, or use
the `SELFWARE_TEMPERATURE` environment variable for per-invocation overrides.
The CLI flags that adjust configuration are `--endpoint <URL>`,
`--model <MODEL>`, `--mode` / `-m` / `-y` / `--daemon` (execution mode),
`--offline` and `--allow-offline-fallback` (zero-internet offline mode and
explicit permission for automatic failover to local FunctionGemma 270M neural
inference when the primary endpoint is unreachable initially or mid-run),
`--profile <name>` (built-in profiles `architect`, `swarm-8`, `batch-16`,
`batch-32`, `visual`, `quick`, `mobile` — overrides `max_tokens`,
`temperature`, iteration and timeout limits), `--max-turns`,
`--max-budget-tokens`, `--max-wall-secs`, `--max-cost-usd` (run bounds;
explicit `0` is rejected), and `--theme` / `--compact` / `--verbose` /
`--show-tokens` / `--ascii` (display).

For example, given:

```toml
# selfware.toml
endpoint    = "http://localhost:8000/v1"
model       = "Qwen/Qwen3.5-27B"
temperature = 0.7
```

```bash
SELFWARE_TEMPERATURE=0.5 selfware --max-turns 20 run "..."
```

…the agent ends up with:

- `endpoint = "http://localhost:8000/v1"` and `model = "Qwen/Qwen3.5-27B"` *(from the TOML file; no env var or CLI flag overrides them)*
- `temperature = 0.5` *(from the env var, which beats the TOML value)*
- `agent.max_iterations = 20` *(from the `--max-turns` CLI flag)*

Run `selfware config show` to print the effective configuration annotated
with the source (default / TOML / env / CLI) of every value.

### Model-defaults profiles and the unknown-model fallback

Layer 2 matches the configured `model` against built-in glob patterns
(`qwen38-flash-*`, `*nemotron-3-ultra*`, `qwen3.6-*`, `*glm-5.2*`, `claude-*`, `gpt-*`, ...). Matching is
case-insensitive and tries the full model id **and** its last `/`-separated
segment, so provider-prefixed ids (`qwen/qwen3.6-27b`) and path-qualified
local ids (`/home/rig/models/qwen3.6-27b`, as served by sglang/vLLM) match
the same profile as the bare name.

When **no** profile matches and `context_length` is not set explicitly, the
loader does NOT keep the 1M built-in default (that value describes the
shipped default model; applied to an arbitrary local model it derives a
budget that overflows the real window). Instead it assumes a conservative
**32,768-token** context and logs a prominent `UNKNOWN MODEL` warning. With
the stock `max_tokens` this leaves only the 2,048-token conversation floor —
functional, but heavily degraded.

Set `context_length` explicitly per profile to the model's real context
window (the value you pass to vLLM `--max-model-len` or the sglang
equivalent), either top-level or in each `[models.*]` section:

```toml
model = "/home/rig/models/qwen38-unc-kt"
context_length = 32768   # real window of the served model
```

`selfware autoconfig` / `unpack` detect the real value from the endpoint's
`/models` and write it for you. An explicit `context_length` always wins
over the fallback.

## Top-Level Settings

```toml
# API endpoint URL (must start with http:// or https://)
# Default (`Config::default()`): "https://llm.selfware.design/v1"
# Override per invocation with `--endpoint <URL>` (or `-e` / `--endpoint` on `bench`/`doctor`/`long-run`).
# Pass `--offline` (`SELFWARE_OFFLINE=1`) to block all non-loopback endpoints, or
# `--allow-offline-fallback` to permit automatic failover to local neural inference when unreachable.
endpoint = "http://localhost:8000/v1"

# Model identifier sent to the API
# Default: "deepseek-v4.1-flash"
model = "Qwen/Qwen3-Coder-Next-FP8"

# Maximum tokens in the model response
# Default: 65536
max_tokens = 65536

# Sampling temperature (0.0 = deterministic, higher = more creative)
# Default: 1.0
temperature = 1.0

# API key (prefer env var or keyring instead -- see below)
# api_key = "sk-..."
```

### API Key Resolution

The API key is resolved in this priority order:

1. `SELFWARE_API_KEY` environment variable (highest priority, never persisted)
2. System keyring if a key is already stored there
3. `api_key` field in config file (plaintext on disk -- warns, errors in strict mode)

```bash
# Set via environment (recommended for CI/scripts)
export SELFWARE_API_KEY="sk-..."

# Write to the OS keyring interactively for the active endpoint (prompts when stdin/stderr are terminals)
selfware config set-key

# Write to the OS keyring non-interactively via stdin or env (required when stdin is piped or `--no-input` is active; avoids argv secret exposure)
printf '%s\n' "$SELFWARE_API_KEY" | selfware config set-key --api-key-stdin
selfware config set-key --from-env

# Selfware reads from the system keyring automatically once stored via `selfware config set-key`.
```

### Extra Body Fields

Merge arbitrary fields into every chat-completion API request. Useful for backend-specific extensions:

```toml
[extra_body]
chat_template_kwargs = { enable_thinking = false }
```

### `context_mode`

Evolve workspace context tier. `"auto"` (default) measures each tier and picks
the richest one fitting `context_fit_ratio` of the usable window; or pin a tier:
`"map"`, `"lite"`, `"compact"`, `"full"`, `"full_extended"`.

### `context_fit_ratio`

Fraction of the usable window (`context_length` minus output reserve) the
composed context may occupy in `auto` mode. Default `0.70`, range `0.1..=1.0`.

## `[agent]` -- Agent Behavior

```toml
[agent]
# Maximum tool-call iterations per task
# Default: 400
max_iterations = 400

# Timeout per agent step in seconds
# Default: 300
step_timeout_secs = 300

# Token budget for a single session
# Default: 0 (derived at load time as 60% of context_length)
token_budget = 500000

# Use native function calling (requires backend support like sglang --tool-call-parser)
# When false (default), tools are embedded in the system prompt
# Default: false
native_function_calling = false

# Stream LLM responses as they arrive
# Default: true
streaming = true

# Minimum steps before the agent can declare task completion
# Prevents premature self-termination
# Default: 3
min_completion_steps = 3

# Done-check: ask the model "are you done?" in a short side call on the
# finish stall, near/at the iteration cap and at the deadline wrap-up, and
# accept DONE only with evidence the harness recorded (changed files, checks
# after the last change, reads). Off by default (measurement only).
# Default: false
done_check = false

# Require at least one verification (cargo_check/cargo_test/cargo_clippy)
# before accepting task completion. A test run that executes zero tests, or
# whose output is piped/redirected, does not count.
# Default: true
require_verification_before_completion = true

# Fail any single LLM call that runs longer than this many wall-clock seconds
# with a typed error (terminal for that call, not retried). Omit the field for
# uncapped (explicit `0` is rejected), so slow local endpoints keep working.
# See README "Built-in Model Profiles" for profile-backed values.
# Default: unset
max_call_secs = 600
```

## `[safety]` -- Safety Guardrails

```toml
[safety]
# Glob patterns for paths the agent may read/write
# Default: ["./**"]
allowed_paths = ["./**"]

# Glob patterns for paths the agent must never touch.
# Denylist semantics: entries here are UNIONED with the built-in defaults at
# load time — an explicit key can only ADD restrictions, never remove the
# safety defaults. Default (always in effect):
#   ["**/.env", "**/.env.local", "**/.env.*", "**/*.env", "**/.ssh",
#    "**/.ssh/**", "**/secrets", "**/secrets/**",
#    "**/.git/hooks/**", "**/.git/config", "**/.git/commondir",
#    "**/.git/config.worktree", "**/.git/modules/**", "**/.git/worktrees/**"]
denied_paths = [
    "**/vault/**",  # example: an extra deny-glob added to the defaults
]

# Git branches that cannot be pushed to directly
# Default: ["main", "master"]
# Note: this guards `git push` only (the git_push tool and explicit
# `git push <remote> <branch>` via shell_exec) — committing directly on a
# protected branch is NOT blocked.
protected_branches = ["main", "master"]

# Tools that require user confirmation before execution
# Default: ["git_push", "file_delete", "shell_exec"]
require_confirmation = ["git_push", "file_delete", "shell_exec"]

# Reject config files with group/world-readable permissions (mode & 0o077 != 0)
# Also activated via SELFWARE_STRICT_PERMISSIONS=1
# Default: false
strict_permissions = false

# Pre-authorized permission grants to reduce confirmation prompts
# See examples below
permissions = []

# Scan tool output for prompt-injection patterns before it enters the
# model's context; high-severity findings are neutralized in place (the
# offending line is replaced and flagged — the result is never dropped).
# Default: true
trust_gate_tool_results = true
```

### Permission Grants

Pre-authorize specific tools to skip confirmation prompts:

```toml
[[safety.permissions]]
tool_pattern = "file_*"
resource_pattern = "./src/**"
reason = "Allow all file operations in src/"

[[safety.permissions]]
tool_pattern = "shell_exec"
expires_at = "2025-12-31T23:59:59Z"
reason = "Temporary shell access for this sprint"

[[safety.permissions]]
tool_pattern = "cargo_*"
reason = "Always allow cargo commands"
```

Fields:
- `tool_pattern` -- tool name or glob (e.g., `"file_*"`, `"shell_exec"`)
- `resource_pattern` -- optional path glob the grant applies to
- `expires_at` -- optional ISO 8601 expiry timestamp
- `reason` -- optional human-readable justification

## `[ui]` -- User Interface

```toml
[ui]
# Color theme: "amber", "ocean", "minimal", "high-contrast"
# Default: "amber"
theme = "amber"

# Enable spinner and progress bar animations
# Default: true
animations = true

# Animation speed multiplier (1.0 = normal, 2.0 = faster)
# Default: 1.0
animation_speed = 1.0

# Start in compact mode (less visual chrome)
# Default: false
compact_mode = false

# Start in verbose mode (detailed tool output)
# Default: false
verbose_mode = false

# Always show token usage after responses
# Default: false
show_tokens = false
```

## `[retry]` -- API Retry Settings

```toml
[retry]
# Maximum retries before failing
# Default: 5
max_retries = 5

# Initial delay before first retry (milliseconds)
# Default: 1000
base_delay_ms = 1000

# Upper bound for retry delay (milliseconds)
# Default: 60000
max_delay_ms = 60000
```

## `[yolo]` -- YOLO Mode Settings

```toml
[yolo]
# Enable YOLO mode by default
# Default: false
enabled = false

# Maximum operations before requiring check-in (0 = unlimited)
# Default: 0
max_operations = 0

# Maximum hours before requiring check-in (0 = unlimited)
# Default: 0.0
max_hours = 0.0

# Allow git push in YOLO mode
# Default: true
allow_git_push = true

# Allow destructive shell commands (rm -rf, etc.) in YOLO mode
# Default: false
allow_destructive_shell = false

# Path to JSONL audit log file
# audit_log_path = "/tmp/selfware-audit.jsonl"

# Send status updates every N operations
# Default: 100
status_interval = 100
```

## `[continuous_work]` -- Long-Running Sessions

```toml
[continuous_work]
# Enable periodic checkpointing
# Default: true
enabled = true

# Save checkpoint after this many tool calls
# Default: 10
checkpoint_interval_tools = 10

# Save checkpoint after this many seconds
# Default: 300
checkpoint_interval_secs = 300

# Enable automatic recovery on failure
# Default: true
auto_recovery = true

# Maximum recovery attempts per failure
# Default: 3
max_recovery_attempts = 3
```

## `[[hooks]]` -- Event Hooks

See [Hooks Guide](hooks.md) for full documentation.

```toml
[[hooks]]
event = "PostToolUse"
match_tools = ["file_write", "file_edit"]
command = "cargo fmt -- {path}"
timeout_secs = 30

[[hooks]]
event = "Stop"
command = "cargo test --quiet 2>&1 | tail -5"
timeout_secs = 120
```

## `[mcp]` -- MCP Server Connections

See [MCP Guide](mcp.md) for full documentation.

```toml
[[mcp.servers]]
name = "github"
command = "npx"
args = ["-y", "@modelcontextprotocol/server-github"]
env = { GITHUB_TOKEN = "ghp_..." }
init_timeout_secs = 30
```

## `[qa]` -- Quality Assurance

```toml
[qa]
# QA profile: "standard", "strict", or "minimal"
# Default: "standard"
profile = "standard"

# Maximum auto-fix iterations for lint/format errors
# Default: 3
auto_fix_iterations = 3

# Maximum retry iterations for test failures
# Default: 2
test_retry_iterations = 2
```

**Profiles:**

| Profile | Checks | Use Case |
|---------|--------|----------|
| `standard` | syntax + format + lint + test | Normal development |
| `strict` | All checks + security audit + higher thresholds | Production code |
| `minimal` | Syntax + type check only | Fast iteration |

**Quality Grades:**

| Grade | Score |
|-------|-------|
| S | >= 95% |
| A | >= 90% |
| B | >= 80% |
| C | >= 70% |
| D | >= 60% |
| F | < 60% |

## `[models.*]` -- Named Model Profiles

Define multiple LLM backends for different purposes. The top-level
`endpoint`/`model`/... fields define the primary (`default`) profile; named
profiles are picked up automatically by the features that need them — for
example, the vision/screenshot tools use a `[models.vision]` profile when one
is defined and vision-capable. There is no CLI flag to switch between named
profiles.

```toml
[models.coder]
endpoint = "http://localhost:8000/v1"
model = "Qwen/Qwen3-Coder-Next-FP8"
max_tokens = 65536
temperature = 1.0
modalities = ["text"]
context_length = 131072

[models.vision]
endpoint = "http://localhost:8001/v1"
model = "Qwen/Qwen2.5-VL-72B"
api_key = "sk-..."
max_tokens = 8192
temperature = 0.7
modalities = ["text", "vision"]
context_length = 32768
```

A `"default"` profile is auto-generated from the top-level `endpoint`/`model`/`api_key` fields if not explicitly defined.

### `[models.embedding]` -- Vector Search Embeddings

The RAG index (`/scan` in chat) embeds code chunks with an OpenAI-compatible
`/v1/embeddings` endpoint when an `[models.embedding]` profile is defined,
falling back to offline TF-IDF otherwise. The vector dimension is discovered
from the endpoint's first successful response and then enforced for the life
of the index. `context_length` retains its normal meaning: model context tokens.
The profile's `api_key` is sent as a bearer token; if unset, the top-level
`api_key` is used (e.g. the same OpenRouter key usually serves both chat and
embeddings).

```toml
[models.embedding]
endpoint = "https://openrouter.ai/api/v1"
model = "qwen/qwen3-embedding-8b"
context_length = 32768  # model context window, in tokens
```

Verified against OpenRouter `qwen/qwen3-embedding-8b` (4096-dim): semantically
equivalent code clusters at cos ≈ 0.88 vs ≈ 0.27 for unrelated text.

Profile fields:
- `endpoint` -- API endpoint URL
- `model` -- model identifier
- `api_key` -- optional per-profile API key
- `max_tokens` -- max response tokens (default: 65536)
- `temperature` -- sampling temperature (default: 1.0)
- `modalities` -- `["text"]` or `["text", "vision"]` (default: `["text"]`)
- `context_length` -- context window in tokens (default: 1048576; falls back to 32768 with a loud warning when the model matches no built-in profile — set it explicitly per profile)
- `extra_body` -- per-profile extra request fields

## `[resources]` -- Resource Limits

```toml
[resources]
# (Internal resource management settings -- typically left at defaults)
```

## `[review]` -- Code-Review Reading

A task classified as a code review first gets a deterministic inventory and
reading plan. With `shard_reading` on (the default) the harness then reads
the plan before the main loop starts, with parallel side calls ("shards"):
each shard is a fresh request holding a measured slice of the planned files
(fetched through `file_read` and the same redaction/trust gate as any tool
result) and returns per-file notes plus findings with an evidence quote.
Only a shard that returned a usable answer counts toward review coverage; a
finding is recorded only when its quote is on the cited line (a quote found
a few lines away corrects the line; anything else is reported as
unverified). A shard that fails is retried once with thinking off, then its
files stay unread and the main agent is sent to read them. The main agent
keeps `file_read` for follow-up and writes the final review.

A circuit breaker stops the shard reading when shards fail systematically —
the model cannot produce the JSON shard answer, or the endpoint only returns
errors or times out — instead of running every shard twice: when the first
N completed attempts all failed (N = twice the parallelism, 4 to 16) or 12
of the last 16 did. Calls cut at the synthesis reserve do not count. Calls
in flight finish; nothing new starts; what is unread goes to the main agent
exactly as for a shard that failed its retry. The recorded healthy reviews
(125 shards, 6 in parallel) had at most 1 failure at the start and 5 in any
16 attempts. The run summary says `shard reading stopped after N/M shards:
<reason>`, the JSON result carries `review_coverage.shards.tripped` and the
failed attempts by kind (`failed_format`, `failed_transport`,
`failed_timeout`, `reserve_cuts`), and `stream-json` gets a
`review_shards_breaker` turn decision.

```toml
[review]
shard_reading = true        # false: the main agent reads every file itself
shard_parallelism = 6       # also bounded by [concurrency] max_streams / max_global
shard_tokens = 32000        # measured file-content tokens per shard (big files split by line range)
shard_max_tokens = 12288    # output budget of one shard call, reasoning included
shard_thinking = true       # first attempt under the synthesis workload quota; the retry runs with thinking off
shard_time_cap_secs = 1200  # per shard call; agent.max_call_secs tightens it
```

A small scope is spread over the parallelism (shards of at least 8k tokens)
instead of one call. Progress (`shard N/M`, files covered, findings) is
shown in the terminal, as TUI status and as `turn_decision` events in
`stream-json`; the run summary's coverage line and the JSON result's
`review_coverage.shards` say how many shards ran, in parallel, what they
cost and how many findings were verified.

## `[evolution]` -- Self-Improvement Daemon

```toml
[evolution]
# Source files containing prompt construction logic
prompt_logic = []
# Source files containing tool implementations
tool_code = []
# Source files containing cognitive architecture
cognitive = []
# Config keys the agent can modify
config_keys = []
```

## `[computer]` -- Desktop Automation

### `[computer.window_policy]` -- Window placement and ownership

Optional. With **no** policy configured, the window manager
(`computer::WindowManager`) is unrestricted: any window may be moved, resized,
minimized or closed, there are no bounds checks, and `wmctrl -e` positions are
sent exactly as requested. Configure a policy to opt into restrictions; only
the rules you set are enforced.

```toml
[computer.window_policy]
# Only windows whose (trimmed) title starts with this prefix may be moved,
# resized, minimized or closed. Every mutating operation shares this gate.
# Default: unset (every window may be changed)
owned_title_prefix = "sw-"

# Device-coordinate region that moves and resizes must keep the window inside
# (x >= x_min, x + width <= x_max, y >= y_min, y + height <= y_max). A request
# that would leave the region is refused before anything is sent.
# Default: unset (no bounds)
visible_region = { x_min = 0, x_max = 7680, y_min = 768, y_max = 2928 }

# Divisor applied to `wmctrl -e` POSITION requests (sizes pass through 1:1).
# Some compositors multiply position requests — mutter at 200% scaling
# doubles them — so set 2 there. 0 is treated as 1.
# Default: 1
request_scale = 2

# After a move or resize, re-read the geometry with `wmctrl -lG`. A move that
# landed outside `visible_region` is clamped back once; a second miss, or a
# window that cannot be found in the listing, is reported as an error rather
# than left off-screen.
# Default: false
verify_after_move = true
```

The block above is the exact policy for the maintainer's desktop described in
`AGENTS.md` Rule 6 (GNOME X11 at 200% scale, 7680x2928 screen, visible area
x 0–7680 / y 768–2928 with a small monitor above it, `sw-*` study terminals).
Other machines should leave the section out or set only the rules they need.

## Feature Flags (Cargo)

Selfware uses Cargo feature flags to gate optional modules. Enable them with `cargo build --features <flag>` (or `cargo install --git https://github.com/architehc/selfware --features <flag>`).

Enabled by default: `tui`, `resilience`, `execution-modes`, `log-analysis`, `self-improvement`, `consolidation`.

| Feature | Description |
|---------|-------------|
| `extras` | Convenience flag: all default modules plus `hot-reload`, `vlm-bench`, `bench-harness` |
| `tui` | TUI dashboard mode with animations and demos |
| `resilience` | Error recovery and self-healing |
| `execution-modes` | Auto-edit, yolo, daemon modes |
| `log-analysis` | Log file analysis tools |
| `self-improvement` | Evolution and self-improvement daemon |
| `consolidation` | Memory consolidation ("sleep") system |
| `hot-reload` | Dynamic library hot-reload (security-sensitive, off by default) |
| `vlm-bench` | Vision LLM benchmarking |
| `bench-harness` | Concurrent benchmark harness for throughput testing |
| `redis` | Redis backend for workflow state (requires a Redis server) |
| `vendored-openssl` | Vendored OpenSSL for cross-compilation (used by release builds) |
| `system-tests` | System-level E2E tests (require a live LLM endpoint; not included in `extras`) |
| `integration` | Endpoint-dependent integration tests (not included in `extras`) |
| `context-select`, `tool-verify` | Benchmark experiments under `experiments/` |

The `system-tests` feature is intended for manual testing against a live backend. It is not enabled by default or by `extras` because it requires a running LLM endpoint.

CI tests the endpoint-free `extras` configuration and compiles/lints
`--all-features`. Do not use `cargo test --all-features` as a local substitute:
it also runs the `integration` and `system-tests` suites, which require their
external services. Enable those suites deliberately when the services exist.

## Environment Variables

All environment variables override their corresponding config file values.

| Variable | Description | Example |
|----------|-------------|---------|
| `SELFWARE_API_KEY` | API authentication key | `sk-...` |
| `SELFWARE_ENDPOINT` | API endpoint URL | `http://localhost:8000/v1` |
| `SELFWARE_MODEL` | Model identifier | `Qwen/Qwen3-Coder-Next-FP8` |
| `SELFWARE_MAX_TOKENS` | Max response tokens | `65536` |
| `SELFWARE_TEMPERATURE` | Sampling temperature | `1.0` |
| `SELFWARE_TIMEOUT` | Step timeout in seconds | `300` |
| `SELFWARE_THEME` | UI color theme | `amber` |
| `SELFWARE_MODE` | Execution mode | `normal`, `auto-edit`, `yolo`, `daemon` |
| `SELFWARE_LOG_LEVEL` | Log level (fallback for `RUST_LOG`) | `info`, `debug`, `trace` |
| `SELFWARE_CONFIG` | Config file path override | `/path/to/config.toml` |
| `SELFWARE_STRICT_PERMISSIONS` | Enforce strict file permissions | `1` |
| `SELFWARE_ASCII` | ASCII-only output (no emoji) | `1` |
| `SELFWARE_EVENT_LOG` | Task lifecycle event log path (`selfware tasks`, `selfware task show`, `selfware agents`), or `off`. Default `~/.selfware/state/events.jsonl` | `off` |
| `NO_COLOR` | Disable colored output (standard) | `1` |

## Complete Example Config

```toml
# ~/.config/selfware/config.toml

endpoint = "http://192.168.1.170:8000/v1"
model = "Qwen/Qwen3-Coder-Next-FP8"
max_tokens = 65536
temperature = 1.0

[agent]
max_iterations = 400
step_timeout_secs = 300
token_budget = 500000
streaming = true
native_function_calling = false

[safety]
allowed_paths = ["./**"]
denied_paths = ["**/.env", "**/.ssh/**"]
protected_branches = ["main"]
require_confirmation = ["git_push", "file_delete"]

[[safety.permissions]]
tool_pattern = "cargo_*"
reason = "Always allow cargo commands"

[ui]
theme = "amber"
animations = true
compact_mode = false

[retry]
max_retries = 5
base_delay_ms = 1000

[yolo]
enabled = false
allow_destructive_shell = false

[continuous_work]
enabled = true
checkpoint_interval_tools = 10

[[hooks]]
event = "PostToolUse"
match_tools = ["file_write", "file_edit"]
command = "cargo fmt -- {path}"
timeout_secs = 30

[[hooks]]
event = "Stop"
command = "cargo test --quiet 2>&1 | tail -5"
timeout_secs = 120

[qa]
profile = "standard"

[[mcp.servers]]
name = "github"
command = "npx"
args = ["-y", "@modelcontextprotocol/server-github"]
env = { GITHUB_TOKEN = "ghp_..." }
```
