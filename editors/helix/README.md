# Selfware Code Map -- Helix Integration

Helix does not have a plugin API yet. Integration works through shell commands
and the built-in `:sh` command.

## Prerequisites

```sh
# Verify rust-analyzer is detected
hx --health rust
```

## Setup

Add custom key bindings in `~/.config/helix/config.toml`:

```toml
[keys.normal.space.c]
m = ":sh selfware graph ."
f = ":sh selfware graph . --focus %{filename}"
a = ":sh selfware graph . --focus agent"
d = ":sh selfware graph . --focus agent --depth 1"
```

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
selfware graph . --json > codegraph.json
# produces codegraph.json in the project root
```
