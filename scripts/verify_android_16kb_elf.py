#!/usr/bin/env python3
"""Stdlib-only Android 15/16 16 KB ELF page-alignment verifier.

Parses ELF64/ELF32 program headers directly (no external readelf/llvm-objdump/zipalign)
for standalone `.so` files, directories of `.so` files, `.apk` archives, and `.aab`
bundles. Verifies every 64-bit `PT_LOAD` segment meets Android 15/16 & Google Play
16 KB page-size requirements:

  1. `p_align >= 16384` (0x4000) and power-of-two (e.g. 0x4000, 0x10000).
  2. ELF page congruence: `(p_vaddr % min_align) == (p_offset % min_align)`.
  3. No 16 KB virtual page overlap between `PT_LOAD` segments with differing flags.
  4. For `.apk` files (when `--check-zip-align` is enabled, the default):
     `.so` entries are stored uncompressed (`ZIP_STORED`) and their raw ZIP payload
     offset (computed from the local file header) is aligned to `min_align` (16384).

Compatible with Python 3.9+ using only the Python standard library.
"""

from __future__ import annotations

import argparse
from dataclasses import dataclass, field
import json
import pathlib
import struct
import sys
from typing import Any, BinaryIO, Dict, Iterable, List, Optional, Sequence, Tuple
import zipfile


ELF_MAGIC = b"\x7fELF"
ELFCLASS32 = 1
ELFCLASS64 = 2
ELFDATA2LSB = 1
ELFDATA2MSB = 2

PT_LOAD = 1
PT_GNU_RELRO = 0x6474E552

PF_X = 0x1
PF_W = 0x2
PF_R = 0x4

DEFAULT_MIN_ALIGN = 16384  # 0x4000 (16 KiB)

ZIP_LOCAL_HEADER_MAGIC = 0x04034B50
ZIP_LOCAL_HEADER_FMT = "<IHHHHHIIIHH"
ZIP_LOCAL_HEADER_SIZE = struct.calcsize(ZIP_LOCAL_HEADER_FMT)  # 30 bytes

MACHINE_NAMES: Dict[int, str] = {
    3: "x86",
    40: "ARM",
    62: "x86_64",
    183: "AArch64",
    243: "RISC-V",
}


def is_power_of_two(value: int) -> bool:
    return value > 0 and (value & (value - 1)) == 0


def format_flags(p_flags: int) -> str:
    chars = []
    if p_flags & PF_R:
        chars.append("R")
    if p_flags & PF_W:
        chars.append("W")
    if p_flags & PF_X:
        chars.append("E")
    return " ".join(chars) if chars else "-"


@dataclass
class LoadSegment:
    index: int
    p_flags: int
    p_offset: int
    p_vaddr: int
    p_filesz: int
    p_memsz: int
    p_align: int

    @property
    def flags_str(self) -> str:
        return format_flags(self.p_flags)

    def to_dict(self) -> Dict[str, Any]:
        return {
            "index": self.index,
            "flags": self.flags_str,
            "p_flags": self.p_flags,
            "p_offset": self.p_offset,
            "p_offset_hex": hex(self.p_offset),
            "p_vaddr": self.p_vaddr,
            "p_vaddr_hex": hex(self.p_vaddr),
            "p_filesz": self.p_filesz,
            "p_memsz": self.p_memsz,
            "p_align": self.p_align,
            "p_align_hex": hex(self.p_align),
        }


@dataclass
class RelroSegment:
    p_offset: int
    p_vaddr: int
    p_filesz: int
    p_memsz: int
    contained_in_load: bool
    end_aligned: bool

    def to_dict(self) -> Dict[str, Any]:
        return {
            "p_offset": self.p_offset,
            "p_vaddr": self.p_vaddr,
            "p_filesz": self.p_filesz,
            "p_memsz": self.p_memsz,
            "end_vaddr_hex": hex(self.p_vaddr + self.p_memsz),
            "contained_in_load": self.contained_in_load,
            "end_aligned": self.end_aligned,
        }


@dataclass
class ZipEntryAlignment:
    compress_type: int
    uncompressed: bool
    data_offset: int
    align_ok: bool
    required_align: int

    def to_dict(self) -> Dict[str, Any]:
        return {
            "compress_type": self.compress_type,
            "uncompressed": self.uncompressed,
            "data_offset": self.data_offset,
            "data_offset_hex": hex(self.data_offset),
            "mod_required_align": self.data_offset % self.required_align if self.required_align > 0 else 0,
            "align_ok": self.align_ok,
            "required_align": self.required_align,
        }


@dataclass
class LibraryAudit:
    source: str
    entry: str
    elf_class: int = 0
    endian: str = "unknown"
    machine: int = 0
    machine_name: str = "unknown"
    load_segments: List[LoadSegment] = field(default_factory=list)
    min_p_align: Optional[int] = None
    relro: Optional[RelroSegment] = None
    zip_alignment: Optional[ZipEntryAlignment] = None
    status: str = "FAIL"
    skipped_32bit: bool = False
    errors: List[str] = field(default_factory=list)
    warnings: List[str] = field(default_factory=list)

    @property
    def basename(self) -> str:
        return pathlib.PurePosixPath(self.entry.replace("\\", "/")).name

    @property
    def elf_class_name(self) -> str:
        if self.elf_class == ELFCLASS64:
            return "ELF64"
        if self.elf_class == ELFCLASS32:
            return "ELF32"
        return "INVALID"

    def to_dict(self) -> Dict[str, Any]:
        return {
            "source": self.source,
            "entry": self.entry,
            "basename": self.basename,
            "elf_class": self.elf_class_name,
            "endian": self.endian,
            "machine": self.machine,
            "machine_name": self.machine_name,
            "load_segment_count": len(self.load_segments),
            "min_p_align": self.min_p_align,
            "min_p_align_hex": hex(self.min_p_align) if self.min_p_align is not None else None,
            "p_aligns_hex": [hex(seg.p_align) for seg in self.load_segments],
            "load_segments": [seg.to_dict() for seg in self.load_segments],
            "relro": self.relro.to_dict() if self.relro is not None else None,
            "zip_alignment": self.zip_alignment.to_dict() if self.zip_alignment is not None else None,
            "status": self.status,
            "skipped_32bit": self.skipped_32bit,
            "errors": list(self.errors),
            "warnings": list(self.warnings),
        }


def parse_elf_bytes(
    data: bytes,
    *,
    source: str,
    entry: str,
    min_align: int = DEFAULT_MIN_ALIGN,
    strict_32bit: bool = False,
    zip_alignment: Optional[ZipEntryAlignment] = None,
    allow_compressed: bool = False,
) -> LibraryAudit:
    """Parse an ELF binary from raw bytes and verify 16 KB PT_LOAD alignment."""
    audit = LibraryAudit(source=source, entry=entry, zip_alignment=zip_alignment)

    if not is_power_of_two(min_align):
        audit.errors.append(f"min_align must be a power of two, got {min_align}")
        audit.status = "FAIL"
        return audit

    if len(data) < 16 or data[:4] != ELF_MAGIC:
        audit.errors.append("not a valid ELF binary (missing 0x7f 'ELF' magic header)")
        audit.status = "FAIL"
        return audit

    ei_class = data[4]
    ei_data = data[5]
    audit.elf_class = ei_class

    if ei_data == ELFDATA2LSB:
        endian_prefix = "<"
        audit.endian = "little"
    elif ei_data == ELFDATA2MSB:
        endian_prefix = ">"
        audit.endian = "big"
    else:
        audit.errors.append(f"unsupported ELF data encoding EI_DATA={ei_data}")
        audit.status = "FAIL"
        return audit

    if ei_class == ELFCLASS64:
        if len(data) < 64:
            audit.errors.append(f"truncated ELF64 header ({len(data)} bytes < 64)")
            audit.status = "FAIL"
            return audit
        e_machine = struct.unpack_from(endian_prefix + "H", data, 18)[0]
        e_phoff = struct.unpack_from(endian_prefix + "Q", data, 32)[0]
        e_phentsize, e_phnum = struct.unpack_from(endian_prefix + "HH", data, 54)
        min_phdr_size = 56
    elif ei_class == ELFCLASS32:
        if len(data) < 52:
            audit.errors.append(f"truncated ELF32 header ({len(data)} bytes < 52)")
            audit.status = "FAIL"
            return audit
        e_machine = struct.unpack_from(endian_prefix + "H", data, 18)[0]
        e_phoff = struct.unpack_from(endian_prefix + "I", data, 28)[0]
        e_phentsize, e_phnum = struct.unpack_from(endian_prefix + "HH", data, 42)
        min_phdr_size = 32
    else:
        audit.errors.append(f"unsupported ELF class EI_CLASS={ei_class}")
        audit.status = "FAIL"
        return audit

    audit.machine = e_machine
    audit.machine_name = MACHINE_NAMES.get(e_machine, f"machine-{e_machine}")

    if e_phnum == 0:
        audit.errors.append("ELF binary contains zero program headers (e_phnum=0)")
        audit.status = "FAIL"
        return audit

    if e_phentsize < min_phdr_size:
        audit.errors.append(
            f"ELF program header entry size too small ({e_phentsize} < {min_phdr_size})"
        )
        audit.status = "FAIL"
        return audit

    phdr_table_end = e_phoff + (e_phnum * e_phentsize)
    if e_phoff == 0 or phdr_table_end > len(data):
        audit.errors.append(
            f"ELF program header table out of bounds "
            f"(e_phoff={e_phoff}, count={e_phnum}, entsize={e_phentsize}, file_size={len(data)})"
        )
        audit.status = "FAIL"
        return audit

    raw_relro: Optional[Tuple[int, int, int, int]] = None
    load_idx = 0

    for i in range(e_phnum):
        off = e_phoff + i * e_phentsize
        if ei_class == ELFCLASS64:
            p_type, p_flags, p_offset, p_vaddr, _p_paddr, p_filesz, p_memsz, p_align = (
                struct.unpack_from(endian_prefix + "IIQQQQQQ", data, off)
            )
        else:
            p_type, p_offset, p_vaddr, _p_paddr, p_filesz, p_memsz, p_flags, p_align = (
                struct.unpack_from(endian_prefix + "IIIIIIII", data, off)
            )

        if p_type == PT_LOAD:
            audit.load_segments.append(
                LoadSegment(
                    index=load_idx,
                    p_flags=p_flags,
                    p_offset=p_offset,
                    p_vaddr=p_vaddr,
                    p_filesz=p_filesz,
                    p_memsz=p_memsz,
                    p_align=p_align,
                )
            )
            load_idx += 1
        elif p_type == PT_GNU_RELRO:
            raw_relro = (p_offset, p_vaddr, p_filesz, p_memsz)

    if not audit.load_segments:
        audit.errors.append("ELF binary contains zero PT_LOAD segments")
        audit.status = "FAIL"
        return audit

    audit.min_p_align = min(seg.p_align for seg in audit.load_segments)

    if raw_relro is not None:
        r_off, r_vaddr, r_filesz, r_memsz = raw_relro
        r_end = r_vaddr + r_memsz
        contained = any(
            seg.p_vaddr <= r_vaddr and r_end <= (seg.p_vaddr + seg.p_memsz)
            for seg in audit.load_segments
        )
        end_aligned = (r_end % min_align) == 0
        audit.relro = RelroSegment(
            p_offset=r_off,
            p_vaddr=r_vaddr,
            p_filesz=r_filesz,
            p_memsz=r_memsz,
            contained_in_load=contained,
            end_aligned=end_aligned,
        )
        if not contained:
            audit.warnings.append(
                f"PT_GNU_RELRO [{hex(r_vaddr)}, {hex(r_end)}) extends past its containing "
                "PT_LOAD segment (legacy LLD < 18 layout)"
            )

    # Android's 16 KB page-size mandate targets 64-bit ABIs (arm64-v8a / x86_64).
    if ei_class == ELFCLASS32 and not strict_32bit:
        audit.skipped_32bit = True
        audit.status = "SKIP_32BIT"
        return audit

    # 1. Check p_align and offset/vaddr congruence on every PT_LOAD segment.
    for seg in audit.load_segments:
        if not is_power_of_two(seg.p_align) or seg.p_align < min_align:
            audit.errors.append(
                f"PT_LOAD[{seg.index}] ({seg.flags_str}) p_align={hex(seg.p_align)} "
                f"({seg.p_align}) < required {hex(min_align)} ({min_align})"
            )
        if (seg.p_vaddr % min_align) != (seg.p_offset % min_align):
            audit.errors.append(
                f"PT_LOAD[{seg.index}] ({seg.flags_str}) offset/vaddr not congruent mod "
                f"{hex(min_align)}: p_offset%align={hex(seg.p_offset % min_align)} != "
                f"p_vaddr%align={hex(seg.p_vaddr % min_align)}"
            )

    # 2. Check no two PT_LOAD segments with differing permissions share a min_align page.
    page_ranges: List[Tuple[LoadSegment, int, int]] = []
    for seg in audit.load_segments:
        if seg.p_memsz == 0:
            continue
        start_page = seg.p_vaddr // min_align
        end_page = (seg.p_vaddr + seg.p_memsz - 1) // min_align
        page_ranges.append((seg, start_page, end_page))

    for i in range(len(page_ranges)):
        seg_a, start_a, end_a = page_ranges[i]
        for j in range(i + 1, len(page_ranges)):
            seg_b, start_b, end_b = page_ranges[j]
            if seg_a.p_flags == seg_b.p_flags:
                continue
            overlap_start = max(start_a, start_b)
            overlap_end = min(end_a, end_b)
            if overlap_start <= overlap_end:
                audit.errors.append(
                    f"PT_LOAD[{seg_a.index}] ({seg_a.flags_str}) and "
                    f"PT_LOAD[{seg_b.index}] ({seg_b.flags_str}) share {min_align}-byte "
                    f"virtual page {hex(overlap_start * min_align)}"
                )

    # 3. Check APK ZIP payload alignment (when provided for .apk entries).
    if zip_alignment is not None:
        if not zip_alignment.uncompressed:
            if not allow_compressed:
                audit.errors.append(
                    f"APK entry is compressed (compress_type={zip_alignment.compress_type}); "
                    "set packaging.jniLibs.useLegacyPackaging = false for 16 KB direct mmap"
                )
        elif not zip_alignment.align_ok:
            audit.errors.append(
                f"APK uncompressed .so payload offset {hex(zip_alignment.data_offset)} is not "
                f"{zip_alignment.required_align}-byte aligned "
                f"(mod={zip_alignment.data_offset % zip_alignment.required_align})"
            )

    audit.status = "FAIL" if audit.errors else "PASS"
    return audit


def compute_zip_local_data_offset(fp: BinaryIO, info: zipfile.ZipInfo) -> int:
    """Compute exact byte offset of a ZIP entry's payload using its local file header."""
    fp.seek(info.header_offset)
    raw = fp.read(ZIP_LOCAL_HEADER_SIZE)
    if len(raw) != ZIP_LOCAL_HEADER_SIZE:
        raise ValueError(
            f"truncated ZIP local header for {info.filename!r} at offset {info.header_offset}"
        )
    fields = struct.unpack(ZIP_LOCAL_HEADER_FMT, raw)
    sig = fields[0]
    if sig != ZIP_LOCAL_HEADER_MAGIC:
        raise ValueError(
            f"invalid ZIP local header signature {hex(sig)} for {info.filename!r} "
            f"at offset {info.header_offset}"
        )
    filename_len = fields[9]
    extra_len = fields[10]
    return info.header_offset + ZIP_LOCAL_HEADER_SIZE + filename_len + extra_len


def _is_zip_file(path: pathlib.Path) -> bool:
    if path.suffix.lower() in (".apk", ".aab", ".zip"):
        return True
    try:
        with path.open("rb") as fp:
            return fp.read(4) == b"PK\x03\x04"
    except OSError:
        return False


def inspect_archive(
    path: pathlib.Path,
    *,
    min_align: int = DEFAULT_MIN_ALIGN,
    strict_32bit: bool = False,
    check_zip_align: bool = True,
    allow_compressed: bool = False,
) -> List[LibraryAudit]:
    """Inspect every `.so` entry inside an `.apk`, `.aab`, or `.zip` archive."""
    audits: List[LibraryAudit] = []
    with zipfile.ZipFile(path, "r") as zf, path.open("rb") as raw_fp:
        names = set(zf.namelist())
        is_aab = path.suffix.lower() == ".aab" or "BundleConfig.pb" in names
        so_infos = sorted(
            (info for info in zf.infolist() if info.filename.endswith(".so") and not info.is_dir()),
            key=lambda info: info.filename,
        )
        for info in so_infos:
            zip_alignment: Optional[ZipEntryAlignment] = None
            if check_zip_align and not is_aab:
                data_offset = compute_zip_local_data_offset(raw_fp, info)
                uncompressed = info.compress_type == zipfile.ZIP_STORED
                align_ok = uncompressed and ((data_offset % min_align) == 0)
                zip_alignment = ZipEntryAlignment(
                    compress_type=info.compress_type,
                    uncompressed=uncompressed,
                    data_offset=data_offset,
                    align_ok=align_ok,
                    required_align=min_align,
                )
            data = zf.read(info.filename)
            audits.append(
                parse_elf_bytes(
                    data,
                    source=str(path),
                    entry=info.filename,
                    min_align=min_align,
                    strict_32bit=strict_32bit,
                    zip_alignment=zip_alignment,
                    allow_compressed=allow_compressed,
                )
            )
    return audits


def inspect_path(
    path: pathlib.Path,
    *,
    min_align: int = DEFAULT_MIN_ALIGN,
    strict_32bit: bool = False,
    check_zip_align: bool = True,
    allow_compressed: bool = False,
) -> List[LibraryAudit]:
    """Inspect a `.so` file, `.apk`/`.aab` archive, or directory of `.so` files."""
    if not path.exists():
        raise FileNotFoundError(f"target path does not exist: {path}")

    if path.is_dir():
        so_files = sorted(p for p in path.rglob("*.so") if p.is_file())
        audits: List[LibraryAudit] = []
        for so_file in so_files:
            rel = so_file.relative_to(path).as_posix()
            audits.append(
                parse_elf_bytes(
                    so_file.read_bytes(),
                    source=str(path),
                    entry=rel,
                    min_align=min_align,
                    strict_32bit=strict_32bit,
                    zip_alignment=None,
                    allow_compressed=allow_compressed,
                )
            )
        return audits

    if _is_zip_file(path):
        return inspect_archive(
            path,
            min_align=min_align,
            strict_32bit=strict_32bit,
            check_zip_align=check_zip_align,
            allow_compressed=allow_compressed,
        )

    return [
        parse_elf_bytes(
            path.read_bytes(),
            source=str(path),
            entry=path.name,
            min_align=min_align,
            strict_32bit=strict_32bit,
            zip_alignment=None,
            allow_compressed=allow_compressed,
        )
    ]


def verify_targets(
    paths: Sequence[pathlib.Path],
    *,
    min_align: int = DEFAULT_MIN_ALIGN,
    strict_32bit: bool = False,
    check_zip_align: bool = True,
    allow_compressed: bool = False,
    allow_empty: bool = False,
    require_libs: Iterable[str] = (),
) -> Dict[str, Any]:
    """Verify one or more `.so`/`.apk`/`.aab`/directory targets and return a structured report."""
    audits: List[LibraryAudit] = []
    top_errors: List[str] = []

    for path in paths:
        audits.extend(
            inspect_path(
                path,
                min_align=min_align,
                strict_32bit=strict_32bit,
                check_zip_align=check_zip_align,
                allow_compressed=allow_compressed,
            )
        )

    passed = [a for a in audits if a.status == "PASS"]
    failed = [a for a in audits if a.status == "FAIL"]
    skipped_32bit = [a for a in audits if a.status == "SKIP_32BIT"]

    present_basenames = {a.basename for a in audits}
    required_clean = [lib.strip() for lib in require_libs if lib.strip()]
    missing_required = [lib for lib in required_clean if lib not in present_basenames]
    if missing_required:
        top_errors.append(
            "missing required native libraries: " + ", ".join(missing_required)
        )

    if not audits and not allow_empty:
        top_errors.append("no .so native libraries found in target(s)")
    elif audits and not passed and not failed and skipped_32bit and not allow_empty:
        top_errors.append("only 32-bit ELF libraries found; zero 64-bit ELF64 libraries verified")

    ok = (len(failed) == 0) and (len(top_errors) == 0)

    return {
        "ok": ok,
        "min_align": min_align,
        "min_align_hex": hex(min_align),
        "total_libraries": len(audits),
        "passed_count": len(passed),
        "failed_count": len(failed),
        "skipped_32bit_count": len(skipped_32bit),
        "missing_required_libs": missing_required,
        "errors": top_errors,
        "libraries": [a.to_dict() for a in audits],
    }


def format_report_table(report: Dict[str, Any]) -> str:
    """Render a readable summary table of every audited `.so` library."""
    lines: List[str] = []
    verdict = "PASS" if report["ok"] else "FAIL"
    lines.append(
        f"Android 16 KB ELF Alignment Check: {verdict} "
        f"(min_align={report['min_align_hex']} / {report['min_align']} B, "
        f"passed={report['passed_count']}, failed={report['failed_count']}, "
        f"skipped_32bit={report['skipped_32bit_count']})"
    )

    if report["libraries"]:
        lines.append("")
        lines.append(
            "| Library | ELF | Arch | PT_LOAD | p_align | APK ZIP Align | GNU_RELRO | Status |"
        )
        lines.append(
            "| --- | --- | --- | ---: | --- | --- | --- | --- |"
        )
        for lib in report["libraries"]:
            aligns = ",".join(sorted(set(lib["p_aligns_hex"]))) if lib["p_aligns_hex"] else "-"
            zip_info = lib["zip_alignment"]
            if zip_info is None:
                zip_col = "n/a"
            elif not zip_info["uncompressed"]:
                zip_col = f"COMPRESSED({zip_info['compress_type']})"
            elif zip_info["align_ok"]:
                zip_col = f"OK ({zip_info['data_offset_hex']})"
            else:
                zip_col = (
                    f"UNALIGNED ({zip_info['data_offset_hex']}, "
                    f"mod={zip_info['mod_required_align']})"
                )

            relro = lib["relro"]
            if relro is None:
                relro_col = "none"
            else:
                parts = []
                parts.append("in-LOAD" if relro["contained_in_load"] else "OVERFLOW")
                if relro["end_aligned"]:
                    parts.append("16KB-end")
                relro_col = ",".join(parts)

            lines.append(
                f"| `{lib['entry']}` | {lib['elf_class']} | {lib['machine_name']} | "
                f"{lib['load_segment_count']} | `{aligns}` | {zip_col} | {relro_col} | "
                f"**{lib['status']}** |"
            )

    for err in report["errors"]:
        lines.append(f"ERROR: {err}")

    for lib in report["libraries"]:
        for err in lib["errors"]:
            lines.append(f"ERROR [{lib['entry']}]: {err}")
        for warn in lib["warnings"]:
            lines.append(f"WARN  [{lib['entry']}]: {warn}")

    return "\n".join(lines)


def _parse_args(argv: Optional[Sequence[str]] = None) -> argparse.Namespace:
    parser = argparse.ArgumentParser(
        description=(
            "Verify Android 15/16 16 KB ELF PT_LOAD page alignment (p_align >= 16384) "
            "for .so binaries, directories, .apk archives, and .aab bundles (stdlib-only)."
        )
    )
    parser.add_argument(
        "targets",
        nargs="+",
        help="Path(s) to .so files, .apk/.aab archives, or directories containing .so files.",
    )
    parser.add_argument(
        "--min-align",
        type=lambda s: int(s, 0),
        default=DEFAULT_MIN_ALIGN,
        help="Minimum required PT_LOAD p_align in bytes (supports hex, e.g. 0x4000; default: 16384).",
    )
    parser.add_argument(
        "--strict-32bit",
        action="store_true",
        help="Also enforce min-align on 32-bit ELF32 libraries instead of skipping them.",
    )
    parser.add_argument(
        "--no-check-zip-align",
        action="store_true",
        help="Skip checking APK ZIP uncompressed storage and 16 KB local-header data offset alignment.",
    )
    parser.add_argument(
        "--allow-compressed",
        action="store_true",
        help="Allow compressed .so entries inside APKs (legacy extractNativeLibs packaging).",
    )
    parser.add_argument(
        "--allow-empty",
        action="store_true",
        help="Do not fail if target archive/directory contains zero ELF64 .so libraries.",
    )
    parser.add_argument(
        "--require-lib",
        action="append",
        default=[],
        help="Require a specific .so basename to be present (may be repeated or comma-separated).",
    )
    parser.add_argument(
        "--json",
        action="store_true",
        help="Emit machine-readable JSON report instead of human table.",
    )
    return parser.parse_args(argv)


def main(argv: Optional[Sequence[str]] = None) -> int:
    args = _parse_args(argv)
    paths = [pathlib.Path(t) for t in args.targets]
    for p in paths:
        if not p.exists():
            print(f"error: target path not found: {p}", file=sys.stderr)
            return 2

    if not is_power_of_two(args.min_align):
        print(f"error: --min-align must be a positive power of two, got {args.min_align}", file=sys.stderr)
        return 2

    require_libs: List[str] = []
    for raw in args.require_lib:
        require_libs.extend(part.strip() for part in raw.split(",") if part.strip())

    try:
        report = verify_targets(
            paths,
            min_align=args.min_align,
            strict_32bit=args.strict_32bit,
            check_zip_align=not args.no_check_zip_align,
            allow_compressed=args.allow_compressed,
            allow_empty=args.allow_empty,
            require_libs=require_libs,
        )
    except (zipfile.BadZipFile, ValueError, OSError) as exc:
        print(f"error: failed to inspect target: {exc}", file=sys.stderr)
        return 2

    if args.json:
        print(json.dumps(report, indent=2))
    else:
        print(format_report_table(report))

    return 0 if report["ok"] else 1


if __name__ == "__main__":
    raise SystemExit(main())
