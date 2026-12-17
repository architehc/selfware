# Codegraph JSON Schema (`codegraph.json`, Schema v2)

Selfware exports a deterministic, measured workspace code graph in JSON, Mermaid, Graphviz DOT, PlantUML, and ASCII formats. The JSON format (`schema_version: 2`) is shared across CLI consumers, `evolve::Graph`, and the Selfware editor integrations (VS Code, JetBrains, Neovim, Sublime Text, and Zed).

## Exporting `codegraph.json`

```bash
# Machine-readable raw JSON on stdout (no banner or Markdown fences):
selfware graph . --output-format json > codegraph.json
# Shorthand alias:
selfware graph . --json > codegraph.json

# Focused neighborhood subgraph (raw JSON):
selfware graph . --focus MyStruct --depth 2 --max-nodes 40 --json > codegraph.json

# Assistant / Markdown fenced output (includes human summary header + ```json block):
selfware --quiet --no-color --ascii graph . --format json --max-nodes 40
```

## Top-Level Schema

| Field | Type | Description |
|-------|------|-------------|
| `schema_version` | `integer` (`2`) | Canonical codegraph schema version (`CODEGRAPH_SCHEMA_VERSION = 2`). |
| `root` | `string` | Workspace root path scanned to produce the graph. |
| `name` | `string` | Workspace / crate display name. |
| `incomplete` | `boolean` | `true` whenever `truncated`, `omitted_nodes > 0`, `cycles_partial`, `scan_omissions` has omissions, or an explicit `focus` matched zero nodes. |
| `truncated` | `boolean` | `true` when `--max-nodes` or `--depth` omitted reachable nodes. |
| `omitted_nodes` | `integer` | Count of reachable nodes omitted by `--max-nodes` or `--depth`. |
| `cycles_partial` | `boolean` | `true` when cycle enumeration hit its safety cap (`cycle_count` is a lower bound). |
| `cycle_count` | `integer` | Detected cycle count (lower bound when `cycles_partial` or `truncated` is `true`). |
| `cycles_display` | `string` | Honest human display string (e.g. `">=1000 (partial, cycle cap reached)"` or `"0"`). |
| `focus` | `string?` | Optional `--focus` query when neighborhood filtering was requested. |
| `focus_matched` | `boolean` | Whether `focus` matched at least one node (`true` when unfiltered). |
| `scan_omissions` | `object` | Structured filesystem omission counters (`walk_errors`, `unsafe_or_hardlink_skipped`, `unreadable_files`, `invalid_utf8_files`, `nested_git_repositories_omitted`, `pruned_private_dirs`, `private_root_refused`, `git_probe_failed`, `gitignore_bypassed_for_ignored_root`). |
| `summary` | `object` | Aggregate counts: `node_count`, `edge_count`, `file_count`, `function_count`, `type_count`, `import_edges`, `dependency_edges`, `contains_edges`, `total_tokens`. |
| `nodes` | `Node[]` | Sorted array of graph nodes. |
| `edges` | `Edge[]` | Sorted array of directed graph edges. |

## Node Object (`nodes[]`)

| Field | Type | Description |
|-------|------|-------------|
| `id` | `string` | Stable unique node identifier. |
| `label` | `string` | Qualified display label. |
| `name` | `string` | Short unqualified symbol or file name. |
| `kind` | `string` | Entity kind (`file`, `module`, `function`, `struct`, `enum`, `trait`, `impl`, `const`, `type`, `macro`, `package`, `test`, `concept`). |
| `tokens` | `integer` | Measured token count via `token_count::estimate_content_tokens` on the file or item span. |
| `lines` | `integer` | Line count of the file or item span. |
| `path` | `string?` | Workspace-relative file path (used by VS Code & `evolve`). |
| `file` | `string?` | Workspace-relative file path alias (used by Neovim & Sublime Text Code Map plugins). |
| `line_number` | `integer?` | 1-based starting line number, when applicable. |
| `line_range` | `[integer, integer]?` | 1-based inclusive `[start_line, end_line]` span, when applicable. |
| `children` | `string[]` | Sorted IDs of child nodes linked by `contains` edges. |
| `deps` | `string[]` | Sorted IDs of target nodes linked by outgoing dependency/import/call/implements edges. |

## Edge Object (`edges[]`)

| Field | Type | Description |
|-------|------|-------------|
| `source` | `string` | Source node `id`. |
| `target` | `string` | Target node `id`. |
| `kind` | `string` | Relationship kind (`contains`, `depends`, `imports`, `calls`, `implements`, `extends`). |
| `weight` | `integer` | Positive integer edge weight (default `1`). |
