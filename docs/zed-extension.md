# ZED Extension Guide

Selfware includes a Zed editor extension that launches `selfware lsp` for editor navigation and exposes `/selfware-graph` in the Assistant for workspace graph exploration.

## Features

- Language server integration for **Rust**, **Python**, **TypeScript**, **JavaScript**, **Go**
- Workspace graph slash command: `/selfware-graph`
- Context server wiring for MCP-style integrations

## Prerequisites

1. Install selfware via Cargo (`cargo install --locked selfware`) or download and inspect the signature/checksum-verifying `v0.9.26+` release installer (requires `curl`, `tar`/`unzip`, `sha256sum` or `shasum`, and `cosign` v2+):
   ```bash
   curl -fsSL https://github.com/architehc/selfware/releases/latest/download/install.sh -o install.sh
   less install.sh   # inspect before running
   bash install.sh
   ```

   > **Release tag note:** Standalone `install.sh` / `install.ps1` release assets and signed `SHA256SUMS` manifests are attached starting in `v0.9.26`. `/releases/latest/download/install.sh` (`install.ps1`) only resolves when the latest published GitHub Release is `v0.9.26` or newer (older pre-`v0.9.26` source-only tags do not attach standalone installer scripts, and `/releases/download/v0.9.26/...` resolves once tag `v0.9.26` is published on GitHub Releases). Before `v0.9.26` is published — or on hosts targeting older tags — use `cargo install --locked selfware`, build from source, or run `scripts/install.sh --from-archive` (`scripts/install.ps1 -FromArchive`) against a locally built archive.

2. Have a running LLM backend (see [Getting Started](getting-started.md))

3. Install the [ZED editor](https://zed.dev/)

## Installation (Local Dev Extension / Source Install)

The Zed integration is currently shipped in-tree as a local dev extension / scaffold (see [`editors/README.md`](../editors/README.md)) and is not yet published on the Zed Extension Marketplace.

### Install as a Zed Dev Extension

1. Open Zed and run **Zed -> Extensions -> Install Dev Extension** (or `zed: install dev extension` from the command palette).
2. Select the repository's `zed-extension/` directory. Zed compiles the WebAssembly extension (`wasm32-wasip1`) locally and loads it into your editor.

### Manual WASM Build from Source

1. Build the WebAssembly target directly:
   ```bash
   cd zed-extension
   cargo build --release --target wasm32-wasip1
   ```

2. Point Zed's **Install Dev Extension** flow at `zed-extension/` (or copy the compiled extension bundle into Zed's local extensions directory).

## Configuration

### ZED Settings

Add Selfware LSP and MCP context-server configuration to your Zed `settings.json`:

```json
{
  "lsp": {
    "selfware": {
      "binary": {
        "path": "/usr/local/bin/selfware"
      },
      "settings": {
        "endpoint": "http://localhost:8000/v1",
        "model": "Qwen/Qwen3-Coder-Next-FP8"
      }
    }
  },
  "context_servers": {
    "selfware": {
      "settings": {
        "endpoint": "http://localhost:8000/v1",
        "model": "Qwen/Qwen3-Coder-Next-FP8"
      }
    }
  }
}
```

#### Settings Reference (`lsp.selfware.settings` & `context_servers.selfware.settings`)

| Setting | Type | Default | Description |
|---------|------|---------|-------------|
| `endpoint` | string | `"http://localhost:8000/v1"` | LLM API endpoint URL (user global settings only) |
| `model` | string | `"Qwen/Qwen3-Coder-Next-FP8"` | Model identifier |
| `binary_path` | string | none | Optional explicit absolute path to a trusted `selfware` (`selfware` or `selfware.exe`) binary outside all opened worktrees (user global settings only) |

> **Security Gate (Worktree Isolation):** Worktree and project settings (`.zed/settings.json`) can **never** self-authorize binaries inside an opened worktree or override `endpoint`, `SELFWARE_ENDPOINT`, `binary_path`, `binary` (`path`, `arguments`, `env`), or `command` (`path`, `args`, `env`). Setting `allow_worktree_binary` is always rejected fail-closed. Candidate executables must be absolute paths outside all opened worktrees with leaf name `selfware` (or `selfware.exe`): on Unix/macOS, both worktree roots and candidate paths are canonicalized (`realpath` / symlink-hop resolution) so the resolved target must also reside outside every opened worktree and keep leaf name `selfware`; on Windows WASM builds, pure-Rust Win32 path normalization rejects traversal, ADS, 8.3 short-name, and loopback/admin-share UNC forms and probes `--version` on the normalized non-worktree path.

The extension passes `endpoint` and `model` from trusted user settings as environment variables (`SELFWARE_ENDPOINT`, `SELFWARE_MODEL`) to the `selfware lsp` and `selfware mcp-server` processes. To point at a custom verified build outside the repository, set `lsp.selfware.binary.path` (or `lsp.selfware.settings.binary_path`) for LSP/graph and `context_servers.selfware.command.path` (or `context_servers.selfware.settings.binary_path`) for the MCP context server in your global Zed user `settings.json`.

## Slash Commands

Use `/selfware-graph` in the Assistant to render a workspace graph for the current worktree. The command accepts an optional format plus an optional focus path.

## How It Works

The extension starts `selfware lsp` as a background process. Communication happens over the LSP protocol (JSON-RPC over stdio). The extension:

1. Resolves a verified absolute `selfware` binary outside all opened worktrees (via trusted user `binary.path` / `binary_path`, `worktree.which("selfware")`, or standard system paths `/opt/homebrew/bin/selfware`, `/usr/local/bin/selfware`, `/usr/bin/selfware`), canonicalizing Unix/macOS symlink targets (`realpath`) and normalizing/probing Windows paths (`--version`). It fails closed rather than falling back to a bare `selfware` `PATH` lookup or executing binaries inside an opened worktree.
2. Starts `selfware lsp` (and `selfware mcp-server` when configured as a context server) with the validated environment variables
3. Passes initialization options containing the configured `endpoint` and `model`
4. Invokes the resolved non-worktree `selfware` binary directly via `zed_extension_api::process::Command` (`selfware --quiet --no-color --ascii graph <worktree_root> --format <format> --max-nodes 40 [--focus <focus>]`) when `/selfware-graph` runs, returning the rendered graph stdout as Assistant slash-command output

## Supported Languages

The extension registers the selfware language server for:

- Rust
- Python
- TypeScript
- JavaScript
- Go

## Troubleshooting

### Extension not loading

Verify selfware is on your PATH:
```bash
which selfware
selfware --version
```

### LSP features not appearing

1. Check your LLM backend is running:
   ```bash
   curl http://localhost:8000/v1/models
   ```

2. Verify ZED settings are correct (endpoint and model)

3. Check ZED's extension log for errors

### Wrong model or endpoint

The extension reads LSP settings from `lsp.selfware.settings` (plus optional `lsp.selfware.binary.path`) and MCP context-server settings from `context_servers.selfware.settings` (plus optional `context_servers.selfware.command.path`) in Zed's `settings.json`. Do not use a top-level `"selfware"` key, which Zed ignores.
