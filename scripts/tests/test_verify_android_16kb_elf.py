#!/usr/bin/env python3
"""Stdlib-only unit tests for scripts/verify_android_16kb_elf.py."""

from __future__ import annotations

import contextlib
import io
import json
import pathlib
import struct
import subprocess
import sys
import tempfile
import unittest
import zipfile
from typing import Dict, List, Optional, Sequence, Tuple


SCRIPTS_DIR = pathlib.Path(__file__).resolve().parent.parent
if str(SCRIPTS_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPTS_DIR))

import verify_android_16kb_elf as verifier  # noqa: E402


def build_synthetic_elf64(
    segments: Sequence[Tuple[int, int, int, int, int, int, int]],
    *,
    endian: str = "<",
    machine: int = 183,
) -> bytes:
    """Build a minimal valid ELF64 binary with the supplied program headers.

    Each tuple in `segments` is:
        (p_type, p_flags, p_offset, p_vaddr, p_filesz, p_memsz, p_align)
    """
    ei_data = verifier.ELFDATA2LSB if endian == "<" else verifier.ELFDATA2MSB
    e_ident = (
        b"\x7fELF"
        + bytes([verifier.ELFCLASS64, ei_data, 1, 0])
        + (b"\x00" * 8)
    )
    e_phoff = 64
    e_phentsize = 56
    e_phnum = len(segments)
    ehdr = e_ident + struct.pack(
        endian + "HHIQQQIHHHHHH",
        3,  # ET_DYN
        machine,
        1,  # EV_CURRENT
        0,  # e_entry
        e_phoff,
        0,  # e_shoff
        0,  # e_flags
        64,  # e_ehsize
        e_phentsize,
        e_phnum,
        0,  # e_shentsize
        0,  # e_shnum
        0,  # e_shstrndx
    )
    assert len(ehdr) == 64

    phdrs = bytearray()
    for p_type, p_flags, p_offset, p_vaddr, p_filesz, p_memsz, p_align in segments:
        phdrs.extend(
            struct.pack(
                endian + "IIQQQQQQ",
                p_type,
                p_flags,
                p_offset,
                p_vaddr,
                p_vaddr,  # p_paddr
                p_filesz,
                p_memsz,
                p_align,
            )
        )
    return ehdr + bytes(phdrs)


def build_synthetic_elf32(
    segments: Sequence[Tuple[int, int, int, int, int, int, int]],
    *,
    endian: str = "<",
    machine: int = 40,
) -> bytes:
    """Build a minimal valid ELF32 binary with the supplied program headers.

    Each tuple in `segments` is:
        (p_type, p_flags, p_offset, p_vaddr, p_filesz, p_memsz, p_align)
    """
    ei_data = verifier.ELFDATA2LSB if endian == "<" else verifier.ELFDATA2MSB
    e_ident = (
        b"\x7fELF"
        + bytes([verifier.ELFCLASS32, ei_data, 1, 0])
        + (b"\x00" * 8)
    )
    e_phoff = 52
    e_phentsize = 32
    e_phnum = len(segments)
    ehdr = e_ident + struct.pack(
        endian + "HHIIIIIHHHHHH",
        3,  # ET_DYN
        machine,
        1,  # EV_CURRENT
        0,  # e_entry
        e_phoff,
        0,  # e_shoff
        0,  # e_flags
        52,  # e_ehsize
        e_phentsize,
        e_phnum,
        0,
        0,
        0,
    )
    assert len(ehdr) == 52

    phdrs = bytearray()
    for p_type, p_flags, p_offset, p_vaddr, p_filesz, p_memsz, p_align in segments:
        phdrs.extend(
            struct.pack(
                endian + "IIIIIIII",
                p_type,
                p_offset,
                p_vaddr,
                p_vaddr,  # p_paddr
                p_filesz,
                p_memsz,
                p_flags,
                p_align,
            )
        )
    return ehdr + bytes(phdrs)


def build_synthetic_zip(
    path: pathlib.Path,
    entries: Sequence[Tuple[str, bytes, int, Optional[int]]],
) -> pathlib.Path:
    """Write a synthetic APK/AAB ZIP archive with optional payload byte alignment.

    Each entry tuple is: (arcname, payload, compress_type, align_bytes_or_None).
    When `align_bytes` is set and `compress_type == ZIP_STORED`, inserts extra-field
    padding into the local file header (mirroring Android zipalign) so the raw payload
    offset starts on an exact multiple of `align_bytes`.
    """
    with zipfile.ZipFile(path, "w") as zf:
        for arcname, payload, compress_type, align_bytes in entries:
            zi = zipfile.ZipInfo(arcname)
            zi.compress_type = compress_type
            if align_bytes is not None and compress_type == zipfile.ZIP_STORED:
                # Current write position is where the local header will begin.
                current_pos = zf.fp.tell()
                base_data_pos = current_pos + 30 + len(arcname.encode("utf-8"))
                pad = (-base_data_pos) % align_bytes
                zi.extra = b"\x00" * pad
            zf.writestr(zi, payload)
    return path


def valid_16k_segments(p_align: int = 0x4000) -> List[Tuple[int, int, int, int, int, int, int]]:
    return [
        (verifier.PT_LOAD, verifier.PF_R, 0x0000, 0x0000, 0x1000, 0x1000, p_align),
        (verifier.PT_LOAD, verifier.PF_R | verifier.PF_X, 0x1000, 0x5000, 0x2000, 0x2000, p_align),
        (verifier.PT_LOAD, verifier.PF_R | verifier.PF_W, 0x3000, 0xB000, 0x0400, 0x1000, p_align),
        (verifier.PT_GNU_RELRO, verifier.PF_R, 0x3000, 0xB000, 0x0400, 0x1000, 1),
    ]


def unaligned_4k_segments() -> List[Tuple[int, int, int, int, int, int, int]]:
    return [
        (verifier.PT_LOAD, verifier.PF_R, 0x0000, 0x0000, 0x1000, 0x1000, 0x1000),
        (verifier.PT_LOAD, verifier.PF_R | verifier.PF_X, 0x1000, 0x2000, 0x2000, 0x2000, 0x1000),
        (verifier.PT_LOAD, verifier.PF_R | verifier.PF_W, 0x3000, 0x5000, 0x0400, 0x0800, 0x1000),
    ]


class VerifyAndroid16KbElfTests(unittest.TestCase):
    def test_elf64_passing_16kb_and_64kb(self) -> None:
        for align in (0x4000, 0x10000):
            with self.subTest(p_align=hex(align)):
                elf = build_synthetic_elf64(valid_16k_segments(align))
                audit = verifier.parse_elf_bytes(elf, source="mem", entry="libok.so")
                self.assertEqual(audit.status, "PASS", msg=audit.errors)
                self.assertEqual(audit.elf_class, verifier.ELFCLASS64)
                self.assertEqual(audit.machine_name, "AArch64")
                self.assertEqual(audit.min_p_align, align)
                self.assertEqual(len(audit.load_segments), 3)
                self.assertIsNotNone(audit.relro)
                assert audit.relro is not None
                self.assertTrue(audit.relro.contained_in_load)
                self.assertTrue(audit.relro.end_aligned)
                self.assertEqual(audit.warnings, [])

    def test_elf64_big_endian_passing(self) -> None:
        elf = build_synthetic_elf64(valid_16k_segments(0x4000), endian=">", machine=62)
        audit = verifier.parse_elf_bytes(elf, source="mem", entry="libbe.so")
        self.assertEqual(audit.status, "PASS", msg=audit.errors)
        self.assertEqual(audit.endian, "big")
        self.assertEqual(audit.machine_name, "x86_64")

    def test_elf64_failing_4kb_alignment(self) -> None:
        elf = build_synthetic_elf64(unaligned_4k_segments())
        audit = verifier.parse_elf_bytes(elf, source="mem", entry="lib4k.so")
        self.assertEqual(audit.status, "FAIL")
        self.assertEqual(audit.min_p_align, 0x1000)
        self.assertTrue(any("0x1000" in err for err in audit.errors), msg=audit.errors)

    def test_elf64_mixed_alignment_fails(self) -> None:
        segs = [
            (verifier.PT_LOAD, verifier.PF_R, 0x0000, 0x0000, 0x1000, 0x1000, 0x4000),
            (verifier.PT_LOAD, verifier.PF_R | verifier.PF_X, 0x1000, 0x5000, 0x1000, 0x1000, 0x1000),
        ]
        elf = build_synthetic_elf64(segs)
        audit = verifier.parse_elf_bytes(elf, source="mem", entry="libmixed.so")
        self.assertEqual(audit.status, "FAIL")
        self.assertEqual(audit.min_p_align, 0x1000)
        self.assertTrue(any("PT_LOAD[1]" in err for err in audit.errors), msg=audit.errors)

    def test_elf64_non_power_of_two_p_align_fails(self) -> None:
        segs = [
            (verifier.PT_LOAD, verifier.PF_R, 0x0000, 0x0000, 0x1000, 0x1000, 0x6000),
        ]
        elf = build_synthetic_elf64(segs)
        audit = verifier.parse_elf_bytes(elf, source="mem", entry="libnpot.so")
        self.assertEqual(audit.status, "FAIL")
        self.assertTrue(any("0x6000" in err for err in audit.errors), msg=audit.errors)

    def test_elf64_incongruent_offset_vaddr_fails(self) -> None:
        segs = [
            (verifier.PT_LOAD, verifier.PF_R, 0x0000, 0x0000, 0x1000, 0x1000, 0x4000),
            # p_offset % 0x4000 == 0x1000, p_vaddr % 0x4000 == 0x2000 -> incongruent!
            (verifier.PT_LOAD, verifier.PF_R | verifier.PF_X, 0x1000, 0x6000, 0x1000, 0x1000, 0x4000),
        ]
        elf = build_synthetic_elf64(segs)
        audit = verifier.parse_elf_bytes(elf, source="mem", entry="libincong.so")
        self.assertEqual(audit.status, "FAIL")
        self.assertTrue(any("congruent" in err for err in audit.errors), msg=audit.errors)

    def test_elf64_overlapping_16kb_virtual_page_different_perms_fails(self) -> None:
        segs = [
            # Both segments lie in 16 KB virtual page 0x0000..0x3fff with different flags.
            (verifier.PT_LOAD, verifier.PF_R | verifier.PF_X, 0x0000, 0x0000, 0x1000, 0x1000, 0x4000),
            (verifier.PT_LOAD, verifier.PF_R | verifier.PF_W, 0x2000, 0x2000, 0x0500, 0x0500, 0x4000),
        ]
        elf = build_synthetic_elf64(segs)
        audit = verifier.parse_elf_bytes(elf, source="mem", entry="liboverlap.so")
        self.assertEqual(audit.status, "FAIL")
        self.assertTrue(any("share 16384-byte virtual page" in err for err in audit.errors), msg=audit.errors)

    def test_relro_overflow_warning_detected(self) -> None:
        # Mirrors legacy LLD 14 layout (e.g. graphics-path 1.0.1) where PT_GNU_RELRO extends past PT_LOAD.
        segs = [
            (verifier.PT_LOAD, verifier.PF_R | verifier.PF_X, 0x0000, 0x0000, 0x1C40, 0x1C40, 0x4000),
            (verifier.PT_LOAD, verifier.PF_R | verifier.PF_W, 0x1C40, 0x5C40, 0x0390, 0x0390, 0x4000),
            (verifier.PT_GNU_RELRO, verifier.PF_R, 0x1C40, 0x5C40, 0x0390, 0x03C0, 1),
        ]
        elf = build_synthetic_elf64(segs)
        audit = verifier.parse_elf_bytes(elf, source="mem", entry="liboldrelro.so")
        self.assertEqual(audit.status, "PASS")
        self.assertIsNotNone(audit.relro)
        assert audit.relro is not None
        self.assertFalse(audit.relro.contained_in_load)
        self.assertTrue(any("PT_GNU_RELRO" in w for w in audit.warnings), msg=audit.warnings)

    def test_elf32_skipped_by_default_and_enforced_with_strict_32bit(self) -> None:
        elf32 = build_synthetic_elf32(unaligned_4k_segments())
        audit_default = verifier.parse_elf_bytes(elf32, source="mem", entry="lib32.so")
        self.assertEqual(audit_default.status, "SKIP_32BIT")
        self.assertTrue(audit_default.skipped_32bit)
        self.assertEqual(audit_default.elf_class_name, "ELF32")

        audit_strict = verifier.parse_elf_bytes(
            elf32, source="mem", entry="lib32.so", strict_32bit=True
        )
        self.assertEqual(audit_strict.status, "FAIL")

    def test_corrupt_and_truncated_elf_inputs_fail(self) -> None:
        cases = [
            ("not_elf", b"NOT_AN_ELF_FILE_AT_ALL"),
            ("truncated_ehdr", b"\x7fELF\x02\x01\x01\x00" + b"\x00" * 16),
            ("zero_phnum", build_synthetic_elf64([])),
            (
                "no_pt_load",
                build_synthetic_elf64(
                    [(verifier.PT_GNU_RELRO, verifier.PF_R, 0, 0, 0x100, 0x100, 1)]
                ),
            ),
        ]
        for label, blob in cases:
            with self.subTest(case=label):
                audit = verifier.parse_elf_bytes(blob, source="mem", entry=f"{label}.so")
                self.assertEqual(audit.status, "FAIL")
                self.assertTrue(audit.errors)

    def test_apk_zip_passing_and_failing_variants(self) -> None:
        elf_16k = build_synthetic_elf64(valid_16k_segments(0x4000))
        elf_64k = build_synthetic_elf64(valid_16k_segments(0x10000))
        elf_4k = build_synthetic_elf64(unaligned_4k_segments())

        with tempfile.TemporaryDirectory() as tmp:
            tmp_dir = pathlib.Path(tmp)

            # 1. Passing APK: uncompressed + 16 KB ZIP aligned + ELF64 >= 0x4000.
            good_apk = build_synthetic_zip(
                tmp_dir / "good.apk",
                [
                    ("AndroidManifest.xml", b"manifest", zipfile.ZIP_DEFLATED, None),
                    ("lib/arm64-v8a/libselfware_mobile.so", elf_16k, zipfile.ZIP_STORED, 16384),
                    ("lib/arm64-v8a/libselfware_mobile_jni.so", elf_64k, zipfile.ZIP_STORED, 16384),
                ],
            )
            rep_good = verifier.verify_targets(
                [good_apk],
                require_libs=["libselfware_mobile.so", "libselfware_mobile_jni.so"],
            )
            self.assertTrue(rep_good["ok"], msg=rep_good)
            self.assertEqual(rep_good["passed_count"], 2)
            self.assertEqual(rep_good["failed_count"], 0)

            # 2. Failing APK: one library has 0x1000 ELF alignment.
            bad_elf_apk = build_synthetic_zip(
                tmp_dir / "bad_elf.apk",
                [
                    ("lib/arm64-v8a/libselfware_mobile_jni.so", elf_16k, zipfile.ZIP_STORED, 16384),
                    ("lib/arm64-v8a/libselfware_mobile.so", elf_4k, zipfile.ZIP_STORED, 16384),
                ],
            )
            rep_bad_elf = verifier.verify_targets([bad_elf_apk])
            self.assertFalse(rep_bad_elf["ok"])
            self.assertEqual(rep_bad_elf["passed_count"], 1)
            self.assertEqual(rep_bad_elf["failed_count"], 1)
            failing = [lib for lib in rep_bad_elf["libraries"] if lib["status"] == "FAIL"]
            self.assertEqual(failing[0]["basename"], "libselfware_mobile.so")

            # 3. Failing APK: ELF is 16 KB aligned, but ZIP payload offset is NOT 16 KB aligned.
            bad_zip_offset_apk = build_synthetic_zip(
                tmp_dir / "bad_zip_offset.apk",
                [
                    ("AndroidManifest.xml", b"x" * 17, zipfile.ZIP_STORED, None),
                    ("lib/arm64-v8a/libselfware_mobile.so", elf_16k, zipfile.ZIP_STORED, None),
                ],
            )
            rep_bad_off = verifier.verify_targets([bad_zip_offset_apk])
            self.assertFalse(rep_bad_off["ok"])
            self.assertTrue(
                any("not 16384-byte aligned" in e for e in rep_bad_off["libraries"][0]["errors"]),
                msg=rep_bad_off,
            )
            rep_no_zip_check = verifier.verify_targets(
                [bad_zip_offset_apk], check_zip_align=False
            )
            self.assertTrue(rep_no_zip_check["ok"])

            # 4. Failing APK: compressed .so (useLegacyPackaging = true) fails by default.
            compressed_apk = build_synthetic_zip(
                tmp_dir / "compressed.apk",
                [
                    ("lib/arm64-v8a/libselfware_mobile.so", elf_16k, zipfile.ZIP_DEFLATED, None),
                ],
            )
            rep_comp = verifier.verify_targets([compressed_apk])
            self.assertFalse(rep_comp["ok"])
            self.assertTrue(
                any("compressed" in e for e in rep_comp["libraries"][0]["errors"]),
                msg=rep_comp,
            )
            rep_comp_allowed = verifier.verify_targets([compressed_apk], allow_compressed=True)
            self.assertTrue(rep_comp_allowed["ok"])

            # 5. AAB bundle: compressed .so entries are normal in AABs; ELF still verified.
            good_aab = build_synthetic_zip(
                tmp_dir / "good.aab",
                [
                    ("BundleConfig.pb", b"cfg", zipfile.ZIP_DEFLATED, None),
                    ("base/lib/arm64-v8a/libselfware_mobile.so", elf_16k, zipfile.ZIP_DEFLATED, None),
                ],
            )
            rep_aab = verifier.verify_targets([good_aab])
            self.assertTrue(rep_aab["ok"], msg=rep_aab)

            # 6. Empty APK fails honestly unless allow_empty=True.
            empty_apk = build_synthetic_zip(
                tmp_dir / "empty.apk",
                [("AndroidManifest.xml", b"m", zipfile.ZIP_DEFLATED, None)],
            )
            rep_empty = verifier.verify_targets([empty_apk])
            self.assertFalse(rep_empty["ok"])
            self.assertTrue(verifier.verify_targets([empty_apk], allow_empty=True)["ok"])

            # 7. Missing required library fails even if other libs pass.
            rep_missing_req = verifier.verify_targets(
                [good_apk], require_libs=["libmissing.so"]
            )
            self.assertFalse(rep_missing_req["ok"])
            self.assertEqual(rep_missing_req["missing_required_libs"], ["libmissing.so"])

    def test_directory_scan_and_cli_exit_codes(self) -> None:
        elf_16k = build_synthetic_elf64(valid_16k_segments(0x4000))
        elf_4k = build_synthetic_elf64(unaligned_4k_segments())

        with tempfile.TemporaryDirectory() as tmp:
            tmp_dir = pathlib.Path(tmp)
            ok_dir = tmp_dir / "ok_libs" / "arm64-v8a"
            ok_dir.mkdir(parents=True)
            (ok_dir / "liba.so").write_bytes(elf_16k)

            buf = io.StringIO()
            with contextlib.redirect_stdout(buf):
                rc = verifier.main([str(tmp_dir / "ok_libs"), "--json"])
            self.assertEqual(rc, 0)
            payload: Dict[str, object] = json.loads(buf.getvalue())
            self.assertTrue(payload["ok"])
            self.assertEqual(payload["passed_count"], 1)

            bad_so = tmp_dir / "libbad.so"
            bad_so.write_bytes(elf_4k)
            buf_bad = io.StringIO()
            with contextlib.redirect_stdout(buf_bad):
                rc_bad = verifier.main([str(bad_so)])
            self.assertEqual(rc_bad, 1)
            self.assertIn("FAIL", buf_bad.getvalue())
            self.assertIn("0x1000", buf_bad.getvalue())

            buf_err = io.StringIO()
            with contextlib.redirect_stderr(buf_err):
                rc_missing = verifier.main([str(tmp_dir / "does_not_exist.apk")])
            self.assertEqual(rc_missing, 2)

            # Standalone subprocess execution check.
            proc = subprocess.run(
                [sys.executable, str(SCRIPTS_DIR / "verify_android_16kb_elf.py"), str(ok_dir / "liba.so")],
                capture_output=True,
                text=True,
                check=False,
            )
            self.assertEqual(proc.returncode, 0, msg=proc.stdout + proc.stderr)
            self.assertIn("PASS", proc.stdout)


if __name__ == "__main__":
    unittest.main()
