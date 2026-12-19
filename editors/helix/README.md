# Selfware Code Map -- Helix Integration

Helix does not have a plugin API yet. Integration works through shell commands
and the built-in `:sh` command.

## Prerequisites

```sh
# Verify rust-analyzer is detected
hx --health rust
```

## Setup

Add custom key bindings in `~/.config/helix/config.toml` using an explicit absolute path to your trusted system `selfware` installation (for example `/usr/local/bin/selfware` or `/opt/homebrew/bin/selfware`):

```toml
[keys.normal.space.c]
m = ":sh /usr/local/bin/selfware graph ."
f = ":sh /usr/local/bin/selfware graph . --focus '%{filename}'"
a = ":sh /usr/local/bin/selfware graph . --focus agent"
d = ":sh /usr/local/bin/selfware graph . --focus agent --depth 1"
```

> **Security Warning (`%{filename}` & `PATH`):**
> 1. Always invoke an absolute external path such as `/usr/local/bin/selfware` instead of a bare `selfware` binary name so an untrusted repository cannot shadow `selfware` via `PATH`.
> 2. Helix expands `%{filename}` textually before invoking the system shell (`sh -c`). Single-quoting `'%{filename}'` handles spaces and common metacharacters (`$`, `` ` ``, `;`, `&`), **but cannot prevent shell breakout if a filename contains a literal single quote (`'`)**. Only use the `%{filename}` binding in trusted repositories whose file paths you control; when inspecting untrusted checkouts, omit the `f` binding or run `/usr/local/bin/selfware graph .` from a separate terminal.

## Usage

| Key | Action |
|-----|--------|
| `<space>cm` | Show full code map summary |
| `<space>cf` | Show graph focused on current file |
| `<space>ca` | Show agent module summary |
| `<space>cd` | List agent module dependencies |

## How it works

Each binding shells out to `selfware graph` to render a workspace or focused
subgraph summary in the Helix command output area.

For a richer experience, run `selfware graph` in a separate terminal pane
(e.g. via tmux/zellij) and use Helix's `:sh` to trigger refreshes.

## Generating the graph

```sh
/usr/local/bin/selfware graph . --json > codegraph.json
# produces codegraph.json in the project root
```
