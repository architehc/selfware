"""
Selfware Code Map -- Sublime Text plugin scaffold.

Install: copy this file to Packages/User/selfware_codemap.py

Commands (available in the command palette):
  - selfware_open_codemap   — show graph nodes in a quick panel
  - selfware_context_add    — add current file's node to context
  - selfware_inspect        — show node details in an HTML popup
"""

import errno
import html
import json
import os
import stat

import sublime
import sublime_plugin


# ---------------------------------------------------------------------------
# State
# ---------------------------------------------------------------------------

MAX_CODEGRAPH_BYTES = 32 * 1024 * 1024

_graphs = {}         # workspace_folder -> parsed codegraph.json
_context = {}        # node_id -> node dict
_budget = 128000     # token budget


def _workspace_folder(window):
    """Return the first open folder for `window`, or None."""
    if not window:
        return None
    folders = window.folders()
    if not folders:
        return None
    return os.path.abspath(folders[0])


def _graph_candidates(folder):
    """Return candidate codegraph.json paths (<root>/codegraph.json, <root>/.selfware/codegraph.json)."""
    return [
        (os.path.join(folder, "codegraph.json"), None),
        (os.path.join(folder, ".selfware", "codegraph.json"), os.path.join(folder, ".selfware")),
    ]


def _resolve_regular_graph_path(folder):
    """Return the first existing regular non-symlink codegraph.json path (matching VS Code and JetBrains)."""
    folder_st = os.lstat(folder)
    if stat.S_ISLNK(folder_st.st_mode) or not stat.S_ISDIR(folder_st.st_mode):
        raise ValueError("workspace root is a symlink or not a directory")

    refused_error = None
    for candidate, subdir in _graph_candidates(folder):
        if subdir is not None:
            try:
                sub_st = os.lstat(subdir)
            except FileNotFoundError:
                continue
            if stat.S_ISLNK(sub_st.st_mode) or not stat.S_ISDIR(sub_st.st_mode):
                refused_error = ValueError(".selfware must be a regular non-symlink directory")
                continue
        try:
            st = os.lstat(candidate)
        except FileNotFoundError:
            continue
        if stat.S_ISLNK(st.st_mode) or not stat.S_ISREG(st.st_mode):
            refused_error = ValueError("codegraph.json must be a regular non-symlink file")
            continue
        return candidate

    if refused_error is not None:
        raise refused_error
    raise FileNotFoundError("codegraph.json not found")


def _graph_path(window):
    """Return the preferred codegraph.json path in the first open folder."""
    folder = _workspace_folder(window)
    if not folder:
        return None
    try:
        return _resolve_regular_graph_path(folder)
    except (FileNotFoundError, OSError, ValueError):
        return os.path.join(folder, "codegraph.json")


def _read_regular_graph_file(folder, path):
    folder_st = os.lstat(folder)
    if stat.S_ISLNK(folder_st.st_mode) or not stat.S_ISDIR(folder_st.st_mode):
        raise ValueError("workspace root is a symlink or not a directory")

    rel = os.path.relpath(path, folder)
    parts = rel.split(os.sep)
    if ".." in parts or os.path.isabs(rel):
        raise ValueError("codegraph.json must reside inside workspace root")
    cur = folder
    for seg in parts[:-1]:
        if seg in ("", "."):
            continue
        cur = os.path.join(cur, seg)
        dir_st = os.lstat(cur)
        if stat.S_ISLNK(dir_st.st_mode) or not stat.S_ISDIR(dir_st.st_mode):
            raise ValueError("codegraph.json parent directory must not be a symlink")

    st = os.lstat(path)
    if stat.S_ISLNK(st.st_mode) or not stat.S_ISREG(st.st_mode):
        raise ValueError("codegraph.json must be a regular non-symlink file")
    if st.st_size > MAX_CODEGRAPH_BYTES:
        raise ValueError("codegraph.json exceeds 32 MiB limit")

    flags = os.O_RDONLY | getattr(os, "O_NOFOLLOW", 0)
    fd = os.open(path, flags)
    try:
        fst = os.fstat(fd)
        if not stat.S_ISREG(fst.st_mode):
            raise ValueError("codegraph.json is not a regular file")
        if fst.st_size > MAX_CODEGRAPH_BYTES:
            raise ValueError("codegraph.json exceeds 32 MiB limit")
        chunks = []
        total = 0
        while True:
            chunk = os.read(fd, 65536)
            if not chunk:
                break
            total += len(chunk)
            if total > MAX_CODEGRAPH_BYTES:
                raise ValueError("codegraph.json exceeds 32 MiB limit")
            chunks.append(chunk)
    finally:
        os.close(fd)

    return b"".join(chunks).decode("utf-8")


def _load_graph(window):
    folder = _workspace_folder(window)
    if not folder:
        sublime.status_message("selfware: codegraph.json not found")
        return []
    try:
        path = _resolve_regular_graph_path(folder)
        raw = _read_regular_graph_file(folder, path)
        parsed = json.loads(raw)
    except FileNotFoundError:
        _graphs.pop(folder, None)
        sublime.status_message("selfware: codegraph.json not found")
        return []
    except OSError as exc:
        _graphs.pop(folder, None)
        if exc.errno == getattr(errno, "ELOOP", None):
            sublime.status_message("selfware: refusing symlinked codegraph.json")
        else:
            sublime.status_message("selfware: failed to read codegraph.json")
        return []
    except (UnicodeDecodeError, ValueError) as exc:
        _graphs.pop(folder, None)
        sublime.status_message("selfware: {}".format(exc))
        return []

    if not isinstance(parsed, dict):
        _graphs.pop(folder, None)
        sublime.status_message("selfware: codegraph.json root must be an object")
        return []

    _graphs[folder] = parsed
    nodes = parsed.get("nodes", [])
    return nodes if isinstance(nodes, list) else []


def _nodes(window):
    folder = _workspace_folder(window)
    if not folder:
        return []
    cached = _graphs.get(folder)
    if cached is None:
        return _load_graph(window)
    nodes = cached.get("nodes", [])
    return nodes if isinstance(nodes, list) else []


def _context_tokens():
    return sum(n.get("tokens", 0) for n in _context.values())


def _update_status(view):
    used = _context_tokens()
    view.set_status("selfware", "ctx {}/{} tok".format(used, _budget))


# ---------------------------------------------------------------------------
# Commands
# ---------------------------------------------------------------------------

class SelfwareOpenCodemapCommand(sublime_plugin.WindowCommand):
    """Open a quick panel listing all graph nodes."""

    def run(self):
        nodes = _nodes(self.window)
        if not nodes:
            return

        self._nodes = nodes
        items = [
            "[{}] {}  ({} tok)".format(
                n.get("kind", "?"), n.get("id", "?"), n.get("tokens", 0)
            )
            for n in nodes
        ]
        self.window.show_quick_panel(items, self._on_select)

    def _on_select(self, idx):
        if idx < 0:
            return
        node = self._nodes[idx]
        _show_inspect_popup(self.window.active_view(), node)


class SelfwareContextAddCommand(sublime_plugin.TextCommand):
    """Add the current file's graph node to the context set."""

    def run(self, edit):
        path = self.view.file_name()
        if not path:
            return
        for node in _nodes(self.view.window()):
            if node.get("file") and path.endswith(node["file"]):
                _context[node["id"]] = node
                sublime.status_message("+ {} ({} tok)".format(
                    node["id"], node.get("tokens", 0)))
                _update_status(self.view)
                return
        sublime.status_message("selfware: no graph node for this file")


class SelfwareInspectCommand(sublime_plugin.TextCommand):
    """Show an HTML popup with details for the current file's node."""

    def run(self, edit):
        path = self.view.file_name()
        if not path:
            return
        for node in _nodes(self.view.window()):
            if node.get("file") and path.endswith(node["file"]):
                _show_inspect_popup(self.view, node)
                return
        sublime.status_message("selfware: no graph node for this file")


# ---------------------------------------------------------------------------
# Helpers
# ---------------------------------------------------------------------------

def _show_inspect_popup(view, node):
    if not view or not isinstance(node, dict):
        return
    raw_deps = node.get("deps", [])
    deps = raw_deps if isinstance(raw_deps, list) else []
    deps_html = (
        "".join("<li>{}</li>".format(html.escape(str(d), quote=True)) for d in deps)
        or "<li>none</li>"
    )
    popup_html = """
    <body>
        <h4>{id}</h4>
        <p>Kind: {kind}<br>File: {file}<br>Tokens: {tokens}</p>
        <p>Dependencies:</p>
        <ul>{deps}</ul>
    </body>
    """.format(
        id=html.escape(str(node.get("id", "?")), quote=True),
        kind=html.escape(str(node.get("kind", "?")), quote=True),
        file=html.escape(str(node.get("file", "?")), quote=True),
        tokens=html.escape(str(node.get("tokens", 0)), quote=True),
        deps=deps_html,
    )
    view.show_popup(popup_html, max_width=500, max_height=400)
