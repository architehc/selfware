#!/usr/bin/env python3
"""Stdlib-only Mobile C99 FFI Header, Rust Export, and Binary Symbol Parity Auditor.

Verifies 100% bidirectional parity across:
  1. Canonical C99 ABI header (`crates/selfware-mobile/include/selfware_mobile.h`)
  2. SwiftPM fallback header (`mobile/ios/SelfwareSubstrate/Sources/CSelfwareMobile/include/c_selfware_mobile.h`)
  3. Rust FFI exports (`#[no_mangle] pub [unsafe] extern "C" fn sw_mobile_*` in `crates/selfware-mobile/src/ffi.rs`)
  4. Optional compiled native binaries and XCFrameworks (`libselfware_mobile.a`,
     `libselfware_mobile.so`, `SelfwareCore.xcframework`) via `nm` / `llvm-nm`,
     including XCFramework embedded headers (`Headers/selfware_mobile.h`) and
     `module.modulemap`.

Emits structured JSON and/or Markdown reports and exits non-zero on any drift:
  - Exit 0: 100% parity (0 missing symbols, 0 extra symbols, 0 stale headers, 0 arity drift)
  - Exit 1: Parity drift or missing required staged binary
  - Exit 2: Invalid CLI arguments, missing required source file, or missing `nm`/`llvm-nm`

Compatible with Python 3.9+ using only the Python standard library.
"""

from __future__ import annotations

import argparse
from dataclasses import dataclass, field
import hashlib
import json
import os
import pathlib
import plistlib
import re
import shutil
import struct
import subprocess
import sys
from typing import Any, Dict, Iterable, List, Optional, Sequence, Set, Tuple


SYMBOL_PREFIX = "sw_mobile_"

DEFAULT_CANONICAL_HEADER = pathlib.Path("crates/selfware-mobile/include/selfware_mobile.h")
DEFAULT_SPM_HEADER = pathlib.Path(
    "mobile/ios/SelfwareSubstrate/Sources/CSelfwareMobile/include/c_selfware_mobile.h"
)
DEFAULT_FFI_RS = pathlib.Path("crates/selfware-mobile/src/ffi.rs")
DEFAULT_STAGED_XCFRAMEWORK_CANDIDATES: Tuple[pathlib.Path, ...] = (
    pathlib.Path("mobile/ios/SelfwareSubstrateApp/Frameworks/SelfwareCore.xcframework"),
    pathlib.Path("mobile/ios/SelfwareCore.xcframework"),
)
DEFAULT_STAGED_ANDROID_JNILIBS = pathlib.Path(
    "mobile/android/SelfwareSubstrate/app/src/main/jniLibs"
)

ELF_MAGIC = b"\x7fELF"
AR_MAGIC = b"!<arch>\n"
MACHO_MAGICS = (
    b"\xfe\xed\xfa\xce",  # MH_MAGIC
    b"\xce\xfa\xed\xfe",  # MH_CIGAM
    b"\xfe\xed\xfa\xcf",  # MH_MAGIC_64
    b"\xcf\xfa\xed\xfe",  # MH_CIGAM_64
    b"\xca\xfe\xba\xbe",  # FAT_MAGIC
    b"\xbe\xba\xfe\xca",  # FAT_CIGAM
)

_C_DECL_START_RE = re.compile(r"\b(sw_mobile_[A-Za-z0-9_]+)\s*\(")
_RUST_EXTERN_FN_RE = re.compile(
    r'\bpub\s+(?:unsafe\s+)?extern\s+"C"\s+fn\s+([A-Za-z0-9_]+)\s*\('
)
_NO_MANGLE_ATTR_RE = re.compile(
    r"#\[\s*(?:unsafe\s*\(\s*no_mangle\s*\)|no_mangle)\s*\]"
)


@dataclass(frozen=True)
class SymbolSpec:
    name: str
    line: int
    param_count: int

    def to_dict(self) -> Dict[str, Any]:
        return {
            "name": self.name,
            "line": self.line,
            "param_count": self.param_count,
        }


@dataclass
class HeaderParseResult:
    source: str
    symbols: Dict[str, SymbolSpec] = field(default_factory=dict)
    ordered_names: List[str] = field(default_factory=list)
    duplicates: List[str] = field(default_factory=list)
    sha256: str = ""
    size_bytes: int = 0


@dataclass
class RustFfiParseResult:
    source: str
    symbols: Dict[str, SymbolSpec] = field(default_factory=dict)
    ordered_names: List[str] = field(default_factory=list)
    duplicates: List[str] = field(default_factory=list)
    missing_no_mangle: List[str] = field(default_factory=list)
    non_sw_mobile_exports: List[str] = field(default_factory=list)
    sha256: str = ""
    size_bytes: int = 0


@dataclass
class BinaryAudit:
    label: str
    path: str
    binary_format: str
    nm_command: List[str] = field(default_factory=list)
    nm_returncode: Optional[int] = None
    size_bytes: int = 0
    sha256: str = ""
    expected_count: int = 0
    defined_count: int = 0
    matched_count: int = 0
    coverage_pct: float = 0.0
    missing_symbols: List[str] = field(default_factory=list)
    extra_symbols: List[str] = field(default_factory=list)
    status: str = "FAIL"
    errors: List[str] = field(default_factory=list)
    warnings: List[str] = field(default_factory=list)

    def to_dict(self) -> Dict[str, Any]:
        return {
            "label": self.label,
            "path": self.path,
            "binary_format": self.binary_format,
            "nm_command": list(self.nm_command),
            "nm_returncode": self.nm_returncode,
            "size_bytes": self.size_bytes,
            "sha256": self.sha256,
            "expected_count": self.expected_count,
            "defined_count": self.defined_count,
            "matched_count": self.matched_count,
            "coverage_pct": round(self.coverage_pct, 2),
            "missing_symbols": list(self.missing_symbols),
            "extra_symbols": list(self.extra_symbols),
            "status": self.status,
            "errors": list(self.errors),
            "warnings": list(self.warnings),
        }


@dataclass
class HeaderDriftAudit:
    label: str
    path: str
    exists: bool = False
    size_bytes: int = 0
    sha256: str = ""
    byte_identical: bool = False
    require_byte_identical: bool = False
    symbol_count: int = 0
    missing_symbols: List[str] = field(default_factory=list)
    extra_symbols: List[str] = field(default_factory=list)
    duplicate_symbols: List[str] = field(default_factory=list)
    arity_mismatches: List[Dict[str, Any]] = field(default_factory=list)
    modulemap_present: Optional[bool] = None
    status: str = "FAIL"
    errors: List[str] = field(default_factory=list)

    def to_dict(self) -> Dict[str, Any]:
        return {
            "label": self.label,
            "path": self.path,
            "exists": self.exists,
            "size_bytes": self.size_bytes,
            "sha256": self.sha256,
            "byte_identical": self.byte_identical,
            "require_byte_identical": self.require_byte_identical,
            "symbol_count": self.symbol_count,
            "missing_symbols": list(self.missing_symbols),
            "extra_symbols": list(self.extra_symbols),
            "duplicate_symbols": list(self.duplicate_symbols),
            "arity_mismatches": list(self.arity_mismatches),
            "modulemap_present": self.modulemap_present,
            "status": self.status,
            "errors": list(self.errors),
        }


def sha256_bytes(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def sha256_file(path: pathlib.Path) -> str:
    h = hashlib.sha256()
    with path.open("rb") as fp:
        for chunk in iter(lambda: fp.read(65536), b""):
            h.update(chunk)
    return h.hexdigest()


def strip_c_comments(text: str) -> str:
    """Strip C99 `/* ... */` and `// ...` comments while preserving line numbers."""
    out: List[str] = []
    i = 0
    n = len(text)
    while i < n:
        ch = text[i]
        nxt = text[i + 1] if i + 1 < n else ""
        if ch == "/" and nxt == "/":
            out.append("  ")
            i += 2
            while i < n and text[i] != "\n":
                out.append(" ")
                i += 1
        elif ch == "/" and nxt == "*":
            out.append("  ")
            i += 2
            while i < n:
                if text[i] == "*" and i + 1 < n and text[i + 1] == "/":
                    out.append("  ")
                    i += 2
                    break
                out.append("\n" if text[i] == "\n" else " ")
                i += 1
        elif ch in ('"', "'"):
            quote = ch
            out.append(ch)
            i += 1
            while i < n:
                c = text[i]
                out.append(c)
                i += 1
                if c == "\\" and i < n:
                    out.append(text[i])
                    i += 1
                elif c == quote:
                    break
        else:
            out.append(ch)
            i += 1
    return "".join(out)


def strip_rust_comments(text: str) -> str:
    """Strip Rust `// ...` and nested `/* ... */` comments while preserving lines and literals."""
    out: List[str] = []
    i = 0
    n = len(text)
    while i < n:
        ch = text[i]
        nxt = text[i + 1] if i + 1 < n else ""

        # Line comment
        if ch == "/" and nxt == "/":
            out.append("  ")
            i += 2
            while i < n and text[i] != "\n":
                out.append(" ")
                i += 1
            continue

        # Nested block comment
        if ch == "/" and nxt == "*":
            depth = 1
            out.append("  ")
            i += 2
            while i < n and depth > 0:
                if text[i] == "/" and i + 1 < n and text[i + 1] == "*":
                    depth += 1
                    out.append("  ")
                    i += 2
                elif text[i] == "*" and i + 1 < n and text[i + 1] == "/":
                    depth -= 1
                    out.append("  ")
                    i += 2
                else:
                    out.append("\n" if text[i] == "\n" else " ")
                    i += 1
            continue

        # Raw string literal: r"...", r#"..."#, br#"..."# — blank contents, preserve newlines.
        if ch in ("r", "b") and (
            (ch == "r" and i + 1 < n and text[i + 1] in ('"', "#"))
            or (
                ch == "b"
                and i + 2 < n
                and text[i + 1] == "r"
                and text[i + 2] in ('"', "#")
            )
        ):
            start = i
            if ch == "b":
                i += 2
            else:
                i += 1
            hashes = 0
            while i < n and text[i] == "#":
                hashes += 1
                i += 1
            if i < n and text[i] == '"':
                i += 1
                closing = '"' + ("#" * hashes)
                end_idx = text.find(closing, i)
                if end_idx == -1:
                    chunk = text[start:]
                    out.append("".join("\n" if c == "\n" else " " for c in chunk))
                    break
                chunk = text[start : end_idx + len(closing)]
                out.append("".join("\n" if c == "\n" else " " for c in chunk))
                i = end_idx + len(closing)
                continue
            out.append(text[start:i])
            continue

        # Normal string literal — keep exact `"C"` (for `extern "C"`), blank other payloads.
        if ch == '"':
            start = i
            i += 1
            while i < n:
                c = text[i]
                i += 1
                if c == "\\" and i < n:
                    i += 1
                elif c == '"':
                    break
            lit = text[start:i]
            if lit == '"C"':
                out.append(lit)
            else:
                out.append('"' + "".join("\n" if c == "\n" else " " for c in lit[1:-1]) + '"')
            continue

        out.append(ch)
        i += 1

    return "".join(out)


def _extract_balanced_parens(text: str, open_paren_idx: int) -> Optional[Tuple[str, int]]:
    """Return `(inside_text, close_paren_idx)` for `(` at `open_paren_idx`."""
    if open_paren_idx >= len(text) or text[open_paren_idx] != "(":
        return None
    depth = 0
    for idx in range(open_paren_idx, len(text)):
        ch = text[idx]
        if ch == "(":
            depth += 1
        elif ch == ")":
            depth -= 1
            if depth == 0:
                return text[open_paren_idx + 1 : idx], idx
    return None


def _count_params(param_str: str, *, is_c: bool) -> int:
    s = param_str.strip()
    if not s:
        return 0
    if is_c and re.fullmatch(r"void", s):
        return 0
    depth = 0
    parts: List[str] = []
    cur: List[str] = []
    for ch in s:
        if ch in "([<":
            depth += 1
            cur.append(ch)
        elif ch in ")]>":
            depth = max(0, depth - 1)
            cur.append(ch)
        elif ch == "," and depth == 0:
            segment = "".join(cur).strip()
            if segment:
                parts.append(segment)
            cur = []
        else:
            cur.append(ch)
    tail = "".join(cur).strip()
    if tail:
        parts.append(tail)
    return len(parts)


def parse_c_header_exports(text: str, *, source: str = "<header>") -> HeaderParseResult:
    """Parse every C99 `sw_mobile_*` function declaration from a header file."""
    raw_bytes = text.encode("utf-8")
    result = HeaderParseResult(
        source=source,
        sha256=sha256_bytes(raw_bytes),
        size_bytes=len(raw_bytes),
    )

    cleaned = strip_c_comments(text)
    # Blank out preprocessor directive lines while preserving newlines & character offsets.
    lines_out: List[str] = []
    for line in cleaned.splitlines(keepends=True):
        if line.lstrip().startswith("#"):
            newline = "\n" if line.endswith("\n") else ""
            lines_out.append(" " * (len(line) - len(newline)) + newline)
        else:
            lines_out.append(line)
    scrubbed = "".join(lines_out)

    for match in _C_DECL_START_RE.finditer(scrubbed):
        sym = match.group(1)
        open_idx = match.end() - 1
        # Exclude function pointer typedefs like `typedef void (*sw_mobile_cb)(...);`
        line_start = scrubbed.rfind("\n", 0, match.start()) + 1
        prefix_on_line = scrubbed[line_start : match.start()]
        if "typedef" in prefix_on_line or prefix_on_line.rstrip().endswith("(*"):
            continue

        balanced = _extract_balanced_parens(scrubbed, open_idx)
        if balanced is None:
            continue
        params_str, close_idx = balanced
        # Confirm declaration ends with `;` (allowing whitespace or C attributes between `)` and `;`).
        after = scrubbed[close_idx + 1 :].lstrip()
        if not after.startswith(";"):
            continue

        line_no = scrubbed.count("\n", 0, match.start()) + 1
        param_count = _count_params(params_str, is_c=True)
        if sym in result.symbols:
            result.duplicates.append(sym)
        else:
            result.symbols[sym] = SymbolSpec(name=sym, line=line_no, param_count=param_count)
            result.ordered_names.append(sym)

    return result


def _preceding_rust_attributes(scrubbed_text: str, fn_start_idx: int) -> str:
    """Collect the contiguous Rust `#[...]` attribute block directly preceding a `pub` fn."""
    idx = fn_start_idx
    attrs: List[str] = []
    while idx > 0:
        # Skip whitespace backwards
        while idx > 0 and scrubbed_text[idx - 1].isspace():
            idx -= 1
        if idx == 0 or scrubbed_text[idx - 1] != "]":
            break
        # Find matching `[` backwards
        depth = 0
        j = idx - 1
        while j >= 0:
            ch = scrubbed_text[j]
            if ch == "]":
                depth += 1
            elif ch == "[":
                depth -= 1
                if depth == 0:
                    break
            j -= 1
        if j <= 0 or scrubbed_text[j - 1] != "#":
            break
        attrs.append(scrubbed_text[j - 1 : idx])
        idx = j - 1
    attrs.reverse()
    return "\n".join(attrs)


def parse_rust_ffi_exports(text: str, *, source: str = "<ffi.rs>") -> RustFfiParseResult:
    """Parse every `pub [unsafe] extern "C" fn` export in `ffi.rs` and verify `#[no_mangle]`."""
    raw_bytes = text.encode("utf-8")
    result = RustFfiParseResult(
        source=source,
        sha256=sha256_bytes(raw_bytes),
        size_bytes=len(raw_bytes),
    )

    scrubbed = strip_rust_comments(text)
    for match in _RUST_EXTERN_FN_RE.finditer(scrubbed):
        sym = match.group(1)
        open_idx = match.end() - 1
        balanced = _extract_balanced_parens(scrubbed, open_idx)
        if balanced is None:
            continue
        params_str, _close_idx = balanced
        line_no = scrubbed.count("\n", 0, match.start()) + 1

        if not sym.startswith(SYMBOL_PREFIX):
            result.non_sw_mobile_exports.append(sym)
            continue

        attrs_block = _preceding_rust_attributes(scrubbed, match.start())
        if not _NO_MANGLE_ATTR_RE.search(attrs_block):
            result.missing_no_mangle.append(sym)

        param_count = _count_params(params_str, is_c=False)
        if sym in result.symbols:
            result.duplicates.append(sym)
        else:
            result.symbols[sym] = SymbolSpec(name=sym, line=line_no, param_count=param_count)
            result.ordered_names.append(sym)

    return result


def resolve_nm_tool(explicit: Optional[str] = None) -> Optional[str]:
    """Locate an executable `nm` or `llvm-nm` binary."""
    if explicit:
        expanded = os.path.expanduser(explicit)
        if os.path.isfile(expanded) and os.access(expanded, os.X_OK):
            return expanded
        resolved = shutil.which(expanded)
        return resolved

    for candidate in ("nm", "llvm-nm"):
        found = shutil.which(candidate)
        if found:
            return found
    return None


def _detect_ar_member_format(path: pathlib.Path) -> str:
    """Walk `ar` archive headers (skipping symbol tables) to classify member object format."""
    try:
        with path.open("rb") as fp:
            if fp.read(8) != AR_MAGIC:
                return "unknown"
            # Inspect up to 16 members (skipping __.SYMDEF, /, //, and BSD long-name tables).
            for _ in range(16):
                hdr = fp.read(60)
                if len(hdr) < 60:
                    break
                name_field = hdr[:16].decode("ascii", errors="replace").strip()
                size_str = hdr[48:58].decode("ascii", errors="replace").strip()
                try:
                    member_size = int(size_str)
                except ValueError:
                    break
                payload_start = fp.tell()

                # BSD extended filename `#1/<n>` stores `<n>` bytes of filename before object bytes.
                ext_len = 0
                effective_name = name_field
                if name_field.startswith("#1/"):
                    try:
                        ext_len = int(name_field[3:])
                    except ValueError:
                        ext_len = 0
                    if ext_len > 0:
                        ext_bytes = fp.read(min(ext_len, member_size))
                        effective_name = ext_bytes.rstrip(b"\x00").decode("ascii", errors="replace")

                if effective_name.startswith("__.SYMDEF") or effective_name in ("/", "//"):
                    # Symbol table member: Apple/BSD uses __.SYMDEF, GNU ELF uses / and //.
                    if effective_name.startswith("__.SYMDEF"):
                        # Keep walking to confirm member magic if possible, or remember hint.
                        pass
                else:
                    magic = fp.read(4)
                    if magic == ELF_MAGIC:
                        return "elf_archive"
                    if magic in MACHO_MAGICS:
                        return "macho_archive"

                next_off = payload_start + member_size + (member_size & 1)
                fp.seek(next_off)
    except OSError:
        return "unreadable"

    return "ar_archive"


def detect_binary_format(path: pathlib.Path) -> str:
    """Detect whether a binary is ELF shared/object, Mach-O binary/archive, or ELF archive."""
    try:
        with path.open("rb") as fp:
            head = fp.read(64)
    except OSError:
        return "unreadable"

    if head.startswith(ELF_MAGIC) and len(head) >= 18:
        ei_data = head[5]
        endian = "<" if ei_data == 1 else ">"
        e_type = struct.unpack_from(endian + "H", head, 16)[0]
        return "elf_shared" if e_type == 3 else "elf_object"

    if head.startswith(AR_MAGIC):
        return _detect_ar_member_format(path)

    if any(head.startswith(magic) for magic in MACHO_MAGICS):
        return "macho_binary"

    return "unknown"


def parse_nm_defined_text_symbols(
    stdout: str,
    *,
    binary_format: str,
) -> Set[str]:
    """Extract global defined text (`T`) `sw_mobile_*` symbols from `nm` output."""
    defined: Set[str] = set()
    expect_macho_prefix = binary_format in ("macho_archive", "macho_binary")
    expect_elf_no_prefix = binary_format in ("elf_shared", "elf_object", "elf_archive")

    for raw_line in stdout.splitlines():
        line = raw_line.strip()
        if not line or line.endswith(":"):
            continue
        parts = line.split()
        if len(parts) < 2:
            continue
        sym_type = parts[-2]
        sym_name = parts[-1]
        if sym_type != "T":
            continue

        if expect_macho_prefix:
            if sym_name.startswith("_" + SYMBOL_PREFIX):
                defined.add(sym_name[1:])
        elif expect_elf_no_prefix:
            if sym_name.startswith(SYMBOL_PREFIX):
                defined.add(sym_name)
        else:
            # Unknown / mock / generic archive format: accept either convention.
            if sym_name.startswith("_" + SYMBOL_PREFIX):
                defined.add(sym_name[1:])
            elif sym_name.startswith(SYMBOL_PREFIX):
                defined.add(sym_name)

    return defined


def _stderr_only_known_llvm_bitcode_mismatch(stderr: str) -> bool:
    """Return True if non-empty stderr lines are exclusively LLVM bitcode/empty-object notices.

    Apple `nm` (LLVM 21) emits `Unknown attribute kind (...)` on Rust 1.96 / LLVM 22
    `compiler_builtins` bitcode archive members (alongside benign `: no symbols` notices)
    while still writing the full defined Mach-O symbol table for `selfware_mobile` to stdout.
    """
    meaningful = [line.strip() for line in stderr.splitlines() if line.strip()]
    if not meaningful:
        return False
    saw_bitcode_attr = False
    for line in meaningful:
        if "Unknown attribute kind" in line:
            saw_bitcode_attr = True
            continue
        if line.endswith(": no symbols") or "has no symbols" in line:
            continue
        return False
    return saw_bitcode_attr


def inspect_binary(
    path: pathlib.Path,
    expected_symbols: Set[str],
    *,
    nm_bin: str,
    label: Optional[str] = None,
) -> BinaryAudit:
    """Inspect a single compiled `.a`, `.so`, or `.dylib` binary via `nm` / `llvm-nm`."""
    bin_label = label or path.name
    audit = BinaryAudit(
        label=bin_label,
        path=str(path),
        binary_format="missing",
        expected_count=len(expected_symbols),
    )

    if not path.is_file():
        audit.errors.append(f"binary file not found: {path}")
        audit.status = "FAIL"
        return audit

    audit.size_bytes = path.stat().st_size
    if audit.size_bytes == 0:
        audit.errors.append(f"binary file is empty (0 bytes): {path}")
        audit.status = "FAIL"
        return audit

    audit.sha256 = sha256_file(path)
    audit.binary_format = detect_binary_format(path)

    if audit.binary_format == "elf_shared":
        nm_flags = ["-D", "--defined-only"]
    else:
        nm_flags = ["-g", "--defined-only"]

    cmd = [nm_bin, *nm_flags, str(path)]
    audit.nm_command = cmd

    try:
        proc = subprocess.run(
            cmd,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            text=True,
            check=False,
        )
    except OSError as exc:
        audit.errors.append(f"failed to execute {nm_bin}: {exc}")
        audit.status = "FAIL"
        return audit

    audit.nm_returncode = proc.returncode
    stderr_clean = proc.stderr.strip()

    if proc.returncode != 0:
        if not proc.stdout.strip():
            audit.errors.append(
                f"{nm_bin} exited with code {proc.returncode} and empty stdout: {stderr_clean}"
            )
            audit.status = "FAIL"
            return audit
        if _stderr_only_known_llvm_bitcode_mismatch(proc.stderr):
            audit.warnings.append(
                f"{nm_bin} exited with code {proc.returncode} on LLVM bitcode archive member(s) "
                f"(Unknown attribute kind); parsed full defined symbol table from stdout"
            )
        else:
            audit.errors.append(
                f"{nm_bin} exited with code {proc.returncode}: {stderr_clean}"
            )
            audit.status = "FAIL"
            return audit

    defined = parse_nm_defined_text_symbols(proc.stdout, binary_format=audit.binary_format)
    matched = expected_symbols & defined
    audit.defined_count = len(defined)
    audit.matched_count = len(matched)
    audit.missing_symbols = sorted(expected_symbols - defined)
    audit.extra_symbols = sorted(defined - expected_symbols)
    audit.coverage_pct = (
        (100.0 * len(matched) / len(expected_symbols)) if expected_symbols else 100.0
    )

    if audit.missing_symbols:
        audit.errors.append(
            f"missing {len(audit.missing_symbols)} expected sw_mobile_* symbol(s) in {bin_label}"
        )
    if audit.extra_symbols:
        audit.errors.append(
            f"unexpected {len(audit.extra_symbols)} undocumented sw_mobile_* symbol(s) in {bin_label}"
        )

    audit.status = "FAIL" if audit.errors else "PASS"
    return audit


def compare_header_to_canonical(
    path: pathlib.Path,
    canonical: HeaderParseResult,
    canonical_bytes: bytes,
    *,
    label: str,
    require_byte_identical: bool = False,
    modulemap_path: Optional[pathlib.Path] = None,
) -> HeaderDriftAudit:
    """Compare a secondary or XCFramework C99 header against the canonical `selfware_mobile.h`."""
    audit = HeaderDriftAudit(
        label=label,
        path=str(path),
        require_byte_identical=require_byte_identical,
    )
    if modulemap_path is not None:
        audit.modulemap_present = modulemap_path.is_file()
        if not audit.modulemap_present:
            audit.errors.append(f"missing module.modulemap at {modulemap_path}")

    if not path.is_file():
        audit.errors.append(f"header file not found: {path}")
        audit.status = "FAIL"
        return audit

    raw = path.read_bytes()
    audit.exists = True
    audit.size_bytes = len(raw)
    audit.sha256 = sha256_bytes(raw)
    audit.byte_identical = raw == canonical_bytes

    try:
        parsed = parse_c_header_exports(raw.decode("utf-8"), source=str(path))
    except UnicodeDecodeError as exc:
        audit.errors.append(f"header is not valid UTF-8: {exc}")
        audit.status = "FAIL"
        return audit

    canonical_names = set(canonical.symbols.keys())
    other_names = set(parsed.symbols.keys())
    audit.symbol_count = len(other_names)
    audit.missing_symbols = sorted(canonical_names - other_names)
    audit.extra_symbols = sorted(other_names - canonical_names)
    audit.duplicate_symbols = sorted(set(parsed.duplicates))

    for sym in sorted(canonical_names & other_names):
        c_arity = canonical.symbols[sym].param_count
        o_arity = parsed.symbols[sym].param_count
        if c_arity != o_arity:
            audit.arity_mismatches.append(
                {
                    "symbol": sym,
                    "canonical_params": c_arity,
                    "other_params": o_arity,
                }
            )

    if audit.missing_symbols:
        audit.errors.append(
            f"missing {len(audit.missing_symbols)} symbol declaration(s) vs canonical selfware_mobile.h"
        )
    if audit.extra_symbols:
        audit.errors.append(
            f"extra {len(audit.extra_symbols)} stale symbol declaration(s) vs canonical selfware_mobile.h"
        )
    if audit.duplicate_symbols:
        audit.errors.append(
            f"duplicate symbol declaration(s): {', '.join(audit.duplicate_symbols)}"
        )
    if audit.arity_mismatches:
        audit.errors.append(
            f"{len(audit.arity_mismatches)} parameter arity mismatch(es) vs canonical selfware_mobile.h"
        )
    if require_byte_identical and not audit.byte_identical:
        audit.errors.append(
            "header bytes differ from canonical crates/selfware-mobile/include/selfware_mobile.h"
        )

    audit.status = "FAIL" if audit.errors else "PASS"
    return audit


def inspect_xcframework(
    xcf_dir: pathlib.Path,
    canonical: HeaderParseResult,
    canonical_bytes: bytes,
    *,
    nm_bin: str,
) -> Tuple[List[HeaderDriftAudit], List[BinaryAudit], List[str]]:
    """Inspect every slice inside an Apple `.xcframework` bundle."""
    header_audits: List[HeaderDriftAudit] = []
    binary_audits: List[BinaryAudit] = []
    errors: List[str] = []

    if not xcf_dir.is_dir():
        errors.append(f"XCFramework directory not found: {xcf_dir}")
        return header_audits, binary_audits, errors

    info_plist_path = xcf_dir / "Info.plist"
    if not info_plist_path.is_file():
        errors.append(f"XCFramework missing Info.plist: {info_plist_path}")
        return header_audits, binary_audits, errors

    try:
        plist_data = plistlib.loads(info_plist_path.read_bytes())
    except Exception as exc:
        errors.append(f"failed to parse XCFramework Info.plist ({info_plist_path}): {exc}")
        return header_audits, binary_audits, errors

    libraries = plist_data.get("AvailableLibraries")
    if not isinstance(libraries, list) or not libraries:
        errors.append(f"XCFramework Info.plist lists zero AvailableLibraries: {info_plist_path}")
        return header_audits, binary_audits, errors

    expected_names = set(canonical.symbols.keys())
    sorted_libs = sorted(
        libraries,
        key=lambda item: str(item.get("LibraryIdentifier", "")),
    )
    for lib in sorted_libs:
        lib_id = str(lib.get("LibraryIdentifier", "unknown"))
        lib_path_rel = str(lib.get("LibraryPath", "libselfware_mobile.a"))
        headers_rel = str(lib.get("HeadersPath", "Headers"))

        slice_dir = xcf_dir / lib_id
        bin_path = slice_dir / lib_path_rel
        hdr_path = slice_dir / headers_rel / "selfware_mobile.h"
        modulemap_path = slice_dir / headers_rel / "module.modulemap"

        header_audits.append(
            compare_header_to_canonical(
                hdr_path,
                canonical,
                canonical_bytes,
                label=f"{xcf_dir.name}/{lib_id}/Headers/selfware_mobile.h",
                require_byte_identical=True,
                modulemap_path=modulemap_path,
            )
        )
        binary_audits.append(
            inspect_binary(
                bin_path,
                expected_names,
                nm_bin=nm_bin,
                label=f"{xcf_dir.name}/{lib_id}/{lib_path_rel}",
            )
        )

    return header_audits, binary_audits, errors


def discover_staged_targets(repo_root: pathlib.Path) -> Tuple[List[pathlib.Path], List[pathlib.Path]]:
    """Discover gitignored staged iOS XCFrameworks and Android `libselfware_mobile.so` binaries."""
    xcframeworks: List[pathlib.Path] = []
    for rel in DEFAULT_STAGED_XCFRAMEWORK_CANDIDATES:
        candidate = repo_root / rel
        if candidate.is_dir():
            xcframeworks.append(candidate)

    android_sos: List[pathlib.Path] = []
    jnilibs_root = repo_root / DEFAULT_STAGED_ANDROID_JNILIBS
    if jnilibs_root.is_dir():
        for so_path in sorted(jnilibs_root.rglob("libselfware_mobile.so")):
            if so_path.is_file():
                android_sos.append(so_path)

    return xcframeworks, android_sos


def audit_mobile_ffi_parity(
    *,
    repo_root: pathlib.Path,
    canonical_header_path: Optional[pathlib.Path] = None,
    spm_header_path: Optional[pathlib.Path] = None,
    ffi_rs_path: Optional[pathlib.Path] = None,
    binaries: Sequence[pathlib.Path] = (),
    check_staged: bool = False,
    require_staged: bool = False,
    nm_bin: Optional[str] = None,
) -> Dict[str, Any]:
    """Run full C99 header <-> SwiftPM header <-> Rust FFI <-> binary symbol parity audit."""
    hdr_path = canonical_header_path or (repo_root / DEFAULT_CANONICAL_HEADER)
    spm_path = spm_header_path or (repo_root / DEFAULT_SPM_HEADER)
    ffi_path = ffi_rs_path or (repo_root / DEFAULT_FFI_RS)

    for required_label, req_path in (
        ("canonical header", hdr_path),
        ("SwiftPM header", spm_path),
        ("Rust FFI source", ffi_path),
    ):
        if not req_path.is_file():
            raise FileNotFoundError(f"missing {required_label}: {req_path}")

    canonical_bytes = hdr_path.read_bytes()
    canonical = parse_c_header_exports(canonical_bytes.decode("utf-8"), source=str(hdr_path))
    ffi_parsed = parse_rust_ffi_exports(ffi_path.read_text(encoding="utf-8"), source=str(ffi_path))

    top_errors: List[str] = []

    if not canonical.symbols:
        top_errors.append(f"zero sw_mobile_* declarations parsed from {hdr_path}")
    if canonical.duplicates:
        top_errors.append(
            f"duplicate declarations in canonical header: {', '.join(sorted(set(canonical.duplicates)))}"
        )

    # Compare SwiftPM header against canonical header
    spm_audit = compare_header_to_canonical(
        spm_path,
        canonical,
        canonical_bytes,
        label="SwiftPM c_selfware_mobile.h",
        require_byte_identical=False,
    )

    # Bidirectional parity: canonical header <-> Rust ffi.rs
    header_names = set(canonical.symbols.keys())
    ffi_names = set(ffi_parsed.symbols.keys())
    missing_in_ffi = sorted(header_names - ffi_names)
    missing_in_header = sorted(ffi_names - header_names)
    ffi_arity_mismatches: List[Dict[str, Any]] = []
    for sym in sorted(header_names & ffi_names):
        h_arity = canonical.symbols[sym].param_count
        f_arity = ffi_parsed.symbols[sym].param_count
        if h_arity != f_arity:
            ffi_arity_mismatches.append(
                {
                    "symbol": sym,
                    "header_params": h_arity,
                    "ffi_params": f_arity,
                }
            )

    ffi_errors: List[str] = []
    if missing_in_ffi:
        ffi_errors.append(
            f"{len(missing_in_ffi)} header symbol(s) missing from ffi.rs: {', '.join(missing_in_ffi)}"
        )
    if missing_in_header:
        ffi_errors.append(
            f"{len(missing_in_header)} ffi.rs symbol(s) missing from selfware_mobile.h: {', '.join(missing_in_header)}"
        )
    if ffi_parsed.missing_no_mangle:
        ffi_errors.append(
            f"{len(ffi_parsed.missing_no_mangle)} extern \"C\" fn(s) missing #[no_mangle]: "
            + ", ".join(sorted(ffi_parsed.missing_no_mangle))
        )
    if ffi_parsed.non_sw_mobile_exports:
        ffi_errors.append(
            f"unexpected non-sw_mobile_* extern \"C\" fn(s) in ffi.rs: "
            + ", ".join(sorted(ffi_parsed.non_sw_mobile_exports))
        )
    if ffi_parsed.duplicates:
        ffi_errors.append(
            f"duplicate ffi.rs exports: {', '.join(sorted(set(ffi_parsed.duplicates)))}"
        )
    if ffi_arity_mismatches:
        ffi_errors.append(
            f"{len(ffi_arity_mismatches)} parameter arity mismatch(es) between selfware_mobile.h and ffi.rs"
        )

    ffi_parity_ok = not ffi_errors

    # Collect binary and XCFramework targets
    inspect_targets: List[Tuple[str, pathlib.Path]] = []
    seen_resolved: Set[pathlib.Path] = set()

    def _add_target(kind: str, target_path: pathlib.Path) -> None:
        resolved = target_path.resolve() if target_path.exists() else target_path
        if resolved not in seen_resolved:
            seen_resolved.add(resolved)
            inspect_targets.append((kind, target_path))

    for user_target in binaries:
        if user_target.suffix == ".xcframework" or (
            user_target.is_dir() and (user_target / "Info.plist").is_file()
        ):
            _add_target("xcframework", user_target)
        else:
            _add_target("binary", user_target)

    staged_xcfs: List[pathlib.Path] = []
    staged_android_sos: List[pathlib.Path] = []
    if check_staged or require_staged:
        staged_xcfs, staged_android_sos = discover_staged_targets(repo_root)
        for xcf in staged_xcfs:
            _add_target("xcframework", xcf)
        for so_path in staged_android_sos:
            _add_target("binary", so_path)
        if require_staged:
            if not staged_xcfs:
                top_errors.append(
                    "missing required staged iOS SelfwareCore.xcframework under "
                    "mobile/ios/SelfwareSubstrateApp/Frameworks/SelfwareCore.xcframework"
                )
            if not staged_android_sos:
                top_errors.append(
                    "missing required staged Android libselfware_mobile.so under "
                    "mobile/android/SelfwareSubstrate/app/src/main/jniLibs/"
                )

    xcf_header_audits: List[HeaderDriftAudit] = []
    binary_audits: List[BinaryAudit] = []
    resolved_nm: Optional[str] = None

    if inspect_targets:
        resolved_nm = resolve_nm_tool(nm_bin)
        if resolved_nm is None:
            raise RuntimeError(
                "cannot inspect compiled binaries: neither `nm` nor `llvm-nm` found in PATH"
            )

        for kind, target_path in inspect_targets:
            if kind == "xcframework":
                h_audits, b_audits, xcf_errs = inspect_xcframework(
                    target_path,
                    canonical,
                    canonical_bytes,
                    nm_bin=resolved_nm,
                )
                xcf_header_audits.extend(h_audits)
                binary_audits.extend(b_audits)
                top_errors.extend(xcf_errs)
            else:
                try:
                    rel_label = target_path.resolve().relative_to(repo_root.resolve()).as_posix()
                except ValueError:
                    rel_label = str(target_path)
                binary_audits.append(
                    inspect_binary(
                        target_path,
                        header_names,
                        nm_bin=resolved_nm,
                        label=rel_label,
                    )
                )

    all_headers_ok = spm_audit.status == "PASS" and all(
        h.status == "PASS" for h in xcf_header_audits
    )
    all_binaries_ok = all(b.status == "PASS" for b in binary_audits)
    overall_ok = (
        not top_errors
        and ffi_parity_ok
        and all_headers_ok
        and all_binaries_ok
    )

    verification_mode = "source_and_binaries" if binary_audits else "source_only"

    return {
        "ok": overall_ok,
        "verdict": "PASS" if overall_ok else "FAIL",
        "verification_mode": verification_mode,
        "repo_root": str(repo_root),
        "nm_tool": resolved_nm,
        "canonical_symbol_count": len(canonical.symbols),
        "canonical_symbols": sorted(header_names),
        "canonical_header": {
            "path": str(hdr_path),
            "size_bytes": canonical.size_bytes,
            "sha256": canonical.sha256,
            "symbol_count": len(canonical.symbols),
            "duplicates": sorted(set(canonical.duplicates)),
        },
        "swiftpm_header": spm_audit.to_dict(),
        "rust_ffi": {
            "path": str(ffi_path),
            "size_bytes": ffi_parsed.size_bytes,
            "sha256": ffi_parsed.sha256,
            "symbol_count": len(ffi_parsed.symbols),
            "missing_in_ffi": missing_in_ffi,
            "missing_in_header": missing_in_header,
            "missing_no_mangle": sorted(ffi_parsed.missing_no_mangle),
            "non_sw_mobile_exports": sorted(ffi_parsed.non_sw_mobile_exports),
            "duplicates": sorted(set(ffi_parsed.duplicates)),
            "arity_mismatches": ffi_arity_mismatches,
            "status": "PASS" if ffi_parity_ok else "FAIL",
            "errors": ffi_errors,
        },
        "xcframework_headers": [h.to_dict() for h in xcf_header_audits],
        "binaries": [b.to_dict() for b in binary_audits],
        "summary": {
            "canonical_symbols": len(canonical.symbols),
            "swiftpm_symbols": spm_audit.symbol_count,
            "rust_ffi_symbols": len(ffi_parsed.symbols),
            "xcframework_headers_checked": len(xcf_header_audits),
            "xcframework_headers_passed": sum(
                1 for h in xcf_header_audits if h.status == "PASS"
            ),
            "binaries_inspected": len(binary_audits),
            "binaries_passed": sum(1 for b in binary_audits if b.status == "PASS"),
            "binaries_failed": sum(1 for b in binary_audits if b.status != "PASS"),
        },
        "errors": top_errors,
    }


def format_markdown_report(report: Dict[str, Any]) -> str:
    """Render a crisp GitHub-flavored Markdown audit report."""
    lines: List[str] = []
    verdict = report["verdict"]
    summary = report["summary"]
    lines.append(f"# Mobile C99 FFI & Binary Symbol Parity Audit: {verdict}")
    lines.append("")
    lines.append(
        f"- **Verification Mode:** `{report['verification_mode']}`"
        + (f" (`nm`: `{report['nm_tool']}`)" if report.get("nm_tool") else "")
    )
    lines.append(f"- **Canonical C99 Exports (`selfware_mobile.h`):** `{summary['canonical_symbols']}`")
    lines.append(f"- **SwiftPM Header Exports (`c_selfware_mobile.h`):** `{summary['swiftpm_symbols']}`")
    lines.append(f"- **Rust `#[no_mangle] extern \"C\"` Exports (`ffi.rs`):** `{summary['rust_ffi_symbols']}`")
    lines.append(
        f"- **XCFramework Headers Verified:** "
        f"`{summary['xcframework_headers_passed']}/{summary['xcframework_headers_checked']}`"
    )
    lines.append(
        f"- **Compiled Binaries Verified:** "
        f"`{summary['binaries_passed']}/{summary['binaries_inspected']}`"
    )
    lines.append("")

    # Source & header table
    lines.append("## Source & C99 Header Parity")
    lines.append("")
    lines.append("| Artifact | Symbols | Missing | Extra | Arity Drift | Byte Match | Status |")
    lines.append("| --- | ---: | ---: | ---: | ---: | --- | --- |")

    canon = report["canonical_header"]
    lines.append(
        f"| `selfware_mobile.h` (canonical) | {canon['symbol_count']} | 0 | 0 | 0 | baseline | "
        f"**{'PASS' if not canon['duplicates'] and canon['symbol_count'] > 0 else 'FAIL'}** |"
    )

    spm = report["swiftpm_header"]
    lines.append(
        f"| `{spm['label']}` | {spm['symbol_count']} | {len(spm['missing_symbols'])} | "
        f"{len(spm['extra_symbols'])} | {len(spm['arity_mismatches'])} | "
        f"{'exact' if spm['byte_identical'] else 'symbols-only'} | **{spm['status']}** |"
    )

    ffi = report["rust_ffi"]
    lines.append(
        f"| `crates/selfware-mobile/src/ffi.rs` | {ffi['symbol_count']} | "
        f"{len(ffi['missing_in_ffi'])} | {len(ffi['missing_in_header'])} | "
        f"{len(ffi['arity_mismatches'])} | n/a | **{ffi['status']}** |"
    )

    for hdr in report["xcframework_headers"]:
        lines.append(
            f"| `{hdr['label']}` | {hdr['symbol_count']} | {len(hdr['missing_symbols'])} | "
            f"{len(hdr['extra_symbols'])} | {len(hdr['arity_mismatches'])} | "
            f"{'exact' if hdr['byte_identical'] else 'DRIFT'} | **{hdr['status']}** |"
        )

    lines.append("")

    # Compiled binaries table
    lines.append("## Compiled Native Binary Symbol Coverage")
    lines.append("")
    if report["binaries"]:
        lines.append("| Binary | Format | Size (MiB) | Defined / Expected | Coverage | Missing | Extra | Status |")
        lines.append("| --- | --- | ---: | ---: | ---: | ---: | ---: | --- |")
        for b in report["binaries"]:
            size_mib = b["size_bytes"] / (1024.0 * 1024.0)
            lines.append(
                f"| `{b['label']}` | `{b['binary_format']}` | {size_mib:.2f} | "
                f"{b['matched_count']} / {b['expected_count']} | {b['coverage_pct']:.2f}% | "
                f"{len(b['missing_symbols'])} | {len(b['extra_symbols'])} | **{b['status']}** |"
            )
    else:
        lines.append(
            "_No compiled binaries were inspected (`source_only` mode). "
            "Pass `--check-staged` or `--binary <path>` to verify native `.a`/`.so`/`.xcframework` symbol tables._"
        )

    # Diagnostics
    diagnostics: List[str] = []
    for err in report["errors"]:
        diagnostics.append(f"- **ERROR:** {err}")
    for err in spm["errors"]:
        diagnostics.append(f"- **ERROR [`{spm['label']}`]:** {err}")
    for err in ffi["errors"]:
        diagnostics.append(f"- **ERROR [`ffi.rs`]:** {err}")
    for hdr in report["xcframework_headers"]:
        for err in hdr["errors"]:
            diagnostics.append(f"- **ERROR [`{hdr['label']}`]:** {err}")
        if hdr["missing_symbols"]:
            diagnostics.append(
                f"  - Missing in `{hdr['label']}`: `{', '.join(hdr['missing_symbols'])}`"
            )
    for b in report["binaries"]:
        for err in b["errors"]:
            diagnostics.append(f"- **ERROR [`{b['label']}`]:** {err}")
        if b["missing_symbols"]:
            diagnostics.append(
                f"  - Missing in `{b['label']}`: `{', '.join(b['missing_symbols'])}`"
            )
        if b["extra_symbols"]:
            diagnostics.append(
                f"  - Extra in `{b['label']}`: `{', '.join(b['extra_symbols'])}`"
            )
        for warn in b["warnings"]:
            diagnostics.append(f"- **WARN [`{b['label']}`]:** {warn}")

    if diagnostics:
        lines.append("")
        lines.append("## Diagnostics")
        lines.append("")
        lines.extend(diagnostics)

    return "\n".join(lines) + "\n"


def _parse_args(argv: Optional[Sequence[str]] = None) -> argparse.Namespace:
    default_repo = pathlib.Path(__file__).resolve().parent.parent
    parser = argparse.ArgumentParser(
        description=(
            "Audit C99 FFI header, Rust #[no_mangle] extern \"C\" export, and compiled "
            "iOS/Android native binary symbol parity (stdlib-only, Python 3.9+)."
        )
    )
    parser.add_argument(
        "--repo-root",
        type=pathlib.Path,
        default=default_repo,
        help="Repository root directory (default: parent of scripts/).",
    )
    parser.add_argument(
        "--canonical-header",
        type=pathlib.Path,
        default=None,
        help="Override path to canonical selfware_mobile.h.",
    )
    parser.add_argument(
        "--spm-header",
        type=pathlib.Path,
        default=None,
        help="Override path to SwiftPM c_selfware_mobile.h.",
    )
    parser.add_argument(
        "--ffi-rs",
        type=pathlib.Path,
        default=None,
        help="Override path to crates/selfware-mobile/src/ffi.rs.",
    )
    parser.add_argument(
        "--binary",
        action="append",
        type=pathlib.Path,
        default=[],
        help=(
            "Compiled binary (.a, .so, .dylib) or .xcframework directory to inspect via "
            "nm/llvm-nm (may be repeated)."
        ),
    )
    parser.add_argument(
        "--check-staged",
        action="store_true",
        help="Auto-discover and inspect staged iOS SelfwareCore.xcframework and Android jniLibs .so files.",
    )
    parser.add_argument(
        "--require-staged",
        action="store_true",
        help="Like --check-staged, and fail if either staged iOS XCFramework or Android .so is missing.",
    )
    parser.add_argument(
        "--nm",
        default=None,
        help="Explicit path to nm or llvm-nm executable.",
    )
    parser.add_argument(
        "--json",
        action="store_true",
        help="Print JSON audit report to stdout instead of Markdown.",
    )
    parser.add_argument(
        "--json-out",
        type=pathlib.Path,
        default=None,
        help="Write JSON audit report to this file path.",
    )
    parser.add_argument(
        "--md-out",
        type=pathlib.Path,
        default=None,
        help="Write Markdown audit report to this file path.",
    )
    return parser.parse_args(argv)


def main(argv: Optional[Sequence[str]] = None) -> int:
    args = _parse_args(argv)
    try:
        report = audit_mobile_ffi_parity(
            repo_root=args.repo_root,
            canonical_header_path=args.canonical_header,
            spm_header_path=args.spm_header,
            ffi_rs_path=args.ffi_rs,
            binaries=args.binary,
            check_staged=args.check_staged,
            require_staged=args.require_staged,
            nm_bin=args.nm,
        )
    except (FileNotFoundError, RuntimeError, OSError, ValueError) as exc:
        print(f"error: {exc}", file=sys.stderr)
        return 2

    json_text = json.dumps(report, indent=2) + "\n"
    md_text = format_markdown_report(report)

    if args.json_out is not None:
        args.json_out.parent.mkdir(parents=True, exist_ok=True)
        args.json_out.write_text(json_text, encoding="utf-8")

    if args.md_out is not None:
        args.md_out.parent.mkdir(parents=True, exist_ok=True)
        args.md_out.write_text(md_text, encoding="utf-8")

    if args.json:
        sys.stdout.write(json_text)
    else:
        sys.stdout.write(md_text)

    return 0 if report["ok"] else 1


if __name__ == "__main__":
    raise SystemExit(main())
