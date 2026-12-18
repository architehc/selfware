# ZED Extension Guide

Selfware includes a Zed editor extension that launches `selfware lsp` for editor navigation and exposes `/selfware-graph` in the Assistant for workspace graph exploration.

## Features

- Language server integration for **Rust**, **Python**, **TypeScript**, **JavaScript**, **Go**
- Workspace graph slash command: `/selfware-graph`
- Context server wiring for MCP-style integrations

## Prerequisites

1. Install selfware via the signature/checksum-verifying installer (requires `curl`, `tar`/`unzip`, `sha256sum` or `shasum`, and `cosign` v2+; or pass `--sha256 <64-hex> --allow-unverified-cosign`), or via Cargo:
   ```bash
   curl -fsSL https://raw.githubusercontent.com/architehc/selfware/main/scripts/install.sh | bash
   ```

2. Have a running LLM backend (see [Getting Started](getting-started.md))

3. Install the [ZED editor](https://zed.dev/)

## Installation

### From the ZED Extension Directory

The extension is published as `selfware` in the ZED extension marketplace. Install it from:

**ZED menu -> Extensions -> Search "selfware" -> Install**

### From Source

1. Build the extension:
   ```bash
   cd zed-extension
   cargo build --release --target wasm32-wasip1
   ```

2. Install it into ZED's extension directory (see ZED docs for the exact path).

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
| `endpoint` | string | `"http://localhost:8000/v1"` | LLM API endpoint URL |
| `model` | string | `"Qwen/Qwen3-Coder-Next-FP8"` | Model identifier |
| `binary_path` | string | none | Optional explicit absolute path to a trusted `selfware` binary outside the opened worktree |
| `allow_worktree_binary` | boolean | `false` | Explicitly permit an absolute `binary_path` inside the opened worktree (trusted repositories only) |

The extension passes `endpoint` and `model` as environment variables (`SELFWARE_ENDPOINT`, `SELFWARE_MODEL`) to the `selfware lsp` and `selfware mcp-server` processes. To point at a custom verified build outside the repository, set `lsp.selfware.binary.path` (or `lsp.selfware.settings.binary_path`) for LSP/graph and `context_servers.selfware.command.path` (or `context_servers.selfware.settings.binary_path`) for the MCP context server.

## Slash Commands

Use `/selfware-graph` in the Assistant to render a workspace graph for the current worktree. The command accepts an optional format plus an optional focus path.

## How It Works

The extension starts `selfware lsp` as a background process. Communication happens over the LSP protocol (JSON-RPC over stdio). The extension:

1. Resolves a verified absolute `selfware` binary outside the opened worktree (via `worktree.which("selfware")` or standard system paths `/opt/homebrew/bin/selfware`, `/usr/local/bin/selfware`, `/usr/bin/selfware`). It fails closed rather than falling back to a bare `selfware` `PATH` lookup or executing unverified binaries inside the opened worktree.
2. Starts `selfware lsp` with the configured environment variables
3. Passes initialization options including endpoint, model, and capabilities
4. Routes `/selfware-graph` through the editor command path for workspace graph generation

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
