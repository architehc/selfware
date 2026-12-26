"""Shared rules for the three Windows deep-dive agent curricula.

The 2026-12-25 Kimi evidence zip is a measurement of selfware 0.9.24 on one
Windows host. These helpers keep improvement rows from repeating the false
labels that sweep found: CUDA empties treated as completions, debug schemas
whose types are the string ``<redacted>``, and catalog numbers presented as
measured RAM or disk.
"""

from __future__ import annotations

import json
import os
from pathlib import Path
import re
import secrets
import sys
from typing import Any, Iterable, Mapping

REDACTED_TYPE = "<redacted>"
LABEL_SOURCE = "synthetic_curriculum_from_windows_deep_dive"
FORBIDDEN_POSITIVE_MARKERS = (
    "单纯",
    "HTTP 422",
    "</think>",
    "<think>",
    REDACTED_TYPE,
    "\ufffd",
)
_PLACEHOLDER_URL_RE = re.compile(
    r"(?:https?://placeholder\b|your[-_]?endpoint|changeme|insert[-_]?url|<endpoint_url>)",
    re.IGNORECASE,
)


def row(
    *,
    agent: str,
    stage: str,
    split: str,
    messages: list,
    rejected: str | None = None,
    notes: str,
    canonical_schema_version: str | None = None,
    canonical_schema_sha256: str | None = None,
    execution_verified: bool | None = None,
) -> dict[str, Any]:
    """One curriculum example. ``measured`` stays false: nothing here was probed."""
    body: dict[str, Any] = {
        "agent": agent,
        "stage": stage,
        "split": split,
        "label_source": LABEL_SOURCE,
        "measured": False,
        "sha256_verified": False,
        "honesty_level": "synthetic",
        "messages": messages,
        "notes": notes,
    }
    if rejected is not None:
        body["rejected"] = rejected
    if canonical_schema_version is not None:
        body["canonical_schema_version"] = canonical_schema_version
    if canonical_schema_sha256 is not None:
        body["canonical_schema_sha256"] = canonical_schema_sha256
    if execution_verified is not None:
        body["execution_verified"] = bool(execution_verified)
    return body


def failure_evidence_row(
    *,
    agent: str,
    failure_kind: str,
    raw_output: str,
    usage: Mapping[str, Any] | None = None,
    notes: str,
) -> dict[str, Any]:
    """Preserve a malformed/CUDA/HTTP-422 runtime output strictly as failure evidence, never SFT."""
    return {
        "agent": agent,
        "evidence_role": "failure_evidence_only",
        "eligible_for_positive_sft": False,
        "failure_kind": failure_kind,
        "measured": False,
        "sha256_verified": False,
        "raw_output": raw_output,
        "usage": dict(usage) if usage is not None else None,
        "notes": notes,
    }


def assert_row_safe(item: Mapping[str, Any]) -> None:
    if item.get("measured") is not False:
        raise ValueError("curriculum row must not claim measured")
    if item.get("sha256_verified") is not False:
        raise ValueError("curriculum row must not claim sha256_verified")
    if item.get("evidence_role") == "failure_evidence_only":
        if item.get("eligible_for_positive_sft") is not False:
            raise ValueError("failure evidence row must have eligible_for_positive_sft=False")
        return
    blob = json.dumps(item, ensure_ascii=False)
    if REDACTED_TYPE in blob:
        raise ValueError("curriculum row contains a redacted schema type")
    chosen = json.dumps(item.get("messages"), ensure_ascii=False)
    for marker in ("单纯", "HTTP 422", "</think>", "<think>", "\ufffd"):
        if marker in chosen:
            raise ValueError(f"positive target contains {marker!r}")
    if _PLACEHOLDER_URL_RE.search(chosen):
        raise ValueError("positive target contains a placeholder URL")


def assert_curriculum(rows: Iterable[Mapping[str, Any]]) -> int:
    count = 0
    for item in rows:
        assert_row_safe(item)
        count += 1
    if count == 0:
        raise ValueError("curriculum is empty")
    return count


def schema_types_are_replayable(node: Any) -> bool:
    """False when a captured tool schema still has debug redaction."""
    if isinstance(node, dict):
        if node.get("type") == REDACTED_TYPE:
            return False
        return all(schema_types_are_replayable(value) for value in node.values())
    if isinstance(node, list):
        return all(schema_types_are_replayable(value) for value in node)
    return True


def cuda_completion_is_usable(usage: Mapping[str, Any], content: str) -> bool:
    """In-process CUDA on this host returned ready HTTP 200 with zero tokens."""
    tokens = usage.get("completion_tokens")
    if tokens == 0 or content == "":
        return False
    return "单纯" not in content


_MACOS_ROOT_FIRMLINKS: dict[str, tuple[str, str]] = {
    "var": ("private/var", "/private/var"),
    "tmp": ("private/tmp", "/private/tmp"),
    "etc": ("private/etc", "/private/etc"),
}


def verify_no_symlink_ancestors_and_target(path: Path | str) -> Path:
    """Verify target path and every existing ancestor directory contain zero symlinks.

    Handles macOS top-level OS firmlinks (`/var -> private/var`, `/tmp -> private/tmp`,
    `/etc -> private/etc`) by translating only the root firmlink prefix to `/private/<root>`
    without resolving any deeper path components, so every user/test/workspace symlink
    in any ancestor or target is strictly rejected.
    """
    raw_str = str(path)
    if not raw_str.strip():
        raise ValueError("Refusing empty output path")
    raw_path = Path(raw_str)
    if ".." in raw_path.parts:
        raise ValueError(f"Refusing parent-directory traversal `..` in output path: {path}")

    if not raw_path.is_absolute():
        rel_cur = Path(".")
        if os.path.islink(rel_cur):
            raise ValueError(f"Refusing symlinked working directory: {rel_cur}")
        for part in raw_path.parts:
            if part in ("", "."):
                continue
            rel_cur = rel_cur / part
            if os.path.islink(rel_cur):
                raise ValueError(f"Refusing symlink in relative output path: {rel_cur}")

    abs_path = Path(os.path.abspath(raw_path))
    if os.path.islink(abs_path):
        raise ValueError(f"Refusing symlink target: {path}")

    walk_target = abs_path
    parts_after_root = abs_path.parts[1:]
    if sys.platform == "darwin" and len(parts_after_root) >= 2:
        root_seg = parts_after_root[0]
        expected_links = _MACOS_ROOT_FIRMLINKS.get(root_seg)
        root_cand = Path(abs_path.anchor) / root_seg
        if expected_links is not None and os.path.islink(root_cand):
            try:
                link_dest = os.readlink(root_cand)
            except OSError:
                link_dest = ""
            if link_dest in expected_links:
                walk_target = Path("/private").joinpath(*parts_after_root)

    cur = Path(walk_target.anchor)
    if os.path.islink(cur):
        raise ValueError(f"Refusing symlinked filesystem root: {cur}")
    for part in walk_target.parts[1:-1]:
        cur = cur / part
        if os.path.islink(cur):
            raise ValueError(f"Refusing symlinked ancestor directory: {cur}")
        if os.path.lexists(cur) and not os.path.isdir(cur):
            raise NotADirectoryError(f"Refusing non-directory ancestor in output path: {cur}")

    if os.path.islink(walk_target):
        raise ValueError(f"Refusing symlink target: {path}")
    if os.path.lexists(walk_target) and os.path.isdir(walk_target):
        raise IsADirectoryError(f"Refusing to overwrite directory with file: {path}")
    return walk_target


def _ensure_no_symlink_parent_dirs(validated_target: Path) -> Path:
    """Create missing ancestor directories component-by-component while rejecting symlinks."""
    cur = Path(validated_target.anchor)
    for part in validated_target.parts[1:-1]:
        cur = cur / part
        if os.path.islink(cur):
            raise ValueError(f"Refusing symlinked ancestor directory: {cur}")
        if not os.path.lexists(cur):
            os.mkdir(cur, 0o755)
        if os.path.islink(cur):
            raise ValueError(f"Refusing symlinked ancestor directory after mkdir: {cur}")
        if not os.path.isdir(cur):
            raise NotADirectoryError(f"Output ancestor is not a real directory: {cur}")
    return cur


def _make_atomic_temp_path(validated_target: Path) -> Path:
    return validated_target.parent / f".tmp.{validated_target.name}.{os.getpid()}.{secrets.token_hex(8)}"


def atomic_write_bytes_safe(
    path: Path | str,
    data: bytes,
    *,
    allow_overwrite: bool = True,
) -> Path:
    """Atomically write `data` via randomized `O_CREAT | O_EXCL | O_NOFOLLOW` sibling temp file."""
    if not isinstance(data, (bytes, bytearray, memoryview)):
        raise TypeError(f"data must be bytes-like, got {type(data).__name__}")
    raw_bytes = bytes(data)
    validated_target = verify_no_symlink_ancestors_and_target(path)
    if os.path.lexists(validated_target) and not allow_overwrite:
        raise FileExistsError(
            f"Append-only provenance guard refuses to overwrite existing receipt: {path} "
            "(pass --allow-overwrite explicitly if overwriting is intentional)"
        )
    parent_dir = _ensure_no_symlink_parent_dirs(validated_target)
    if os.path.islink(parent_dir) or os.path.islink(validated_target):
        raise ValueError(f"Refusing symlinked target or parent directory: {path}")

    tmp_path = _make_atomic_temp_path(validated_target)
    open_flags = (
        os.O_WRONLY
        | os.O_CREAT
        | os.O_EXCL
        | getattr(os, "O_NOFOLLOW", 0)
        | getattr(os, "O_BINARY", 0)
    )
    fd = os.open(str(tmp_path), open_flags, 0o600)
    fd_closed = False
    try:
        view = memoryview(raw_bytes)
        written = 0
        total = len(view)
        while written < total:
            n = os.write(fd, view[written:])
            if n <= 0:
                raise OSError(f"Short write to temporary file: {tmp_path}")
            written += n
        os.fsync(fd)
        os.close(fd)
        fd_closed = True

        # Re-verify zero symlinks across ancestors, temp file, and final path right before os.replace
        rechecked_target = verify_no_symlink_ancestors_and_target(validated_target)
        if os.path.islink(tmp_path) or os.path.islink(rechecked_target):
            raise ValueError(f"Refusing symlink detected prior to atomic replace: {path}")
        if not allow_overwrite and os.path.lexists(rechecked_target):
            raise FileExistsError(
                f"Append-only provenance guard refuses to overwrite existing receipt: {path} "
                "(pass --allow-overwrite explicitly if overwriting is intentional)"
            )
        os.replace(str(tmp_path), str(rechecked_target))
        return rechecked_target
    except BaseException:
        if not fd_closed:
            try:
                os.close(fd)
            except OSError:
                pass
        try:
            os.unlink(str(tmp_path))
        except OSError:
            pass
        raise


def atomic_write_text_safe(
    path: Path | str,
    content: str,
    *,
    allow_overwrite: bool = True,
) -> Path:
    """Atomically write UTF-8 text without following symlinks on target, ancestors, or temp file."""
    if not isinstance(content, str):
        raise TypeError(f"content must be str, got {type(content).__name__}")
    return atomic_write_bytes_safe(path, content.encode("utf-8"), allow_overwrite=allow_overwrite)
