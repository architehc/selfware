#!/usr/bin/env python3
"""Stdlib-only unit tests for scripts/verify_mobile_ffi_binary_parity.py."""

from __future__ import annotations

import contextlib
import io
import json
import os
import pathlib
import plistlib
import stat
import struct
import sys
import tempfile
import textwrap
import unittest
from typing import Dict, List, Optional, Sequence, Tuple


SCRIPTS_DIR = pathlib.Path(__file__).resolve().parent.parent
REPO_ROOT = SCRIPTS_DIR.parent
if str(SCRIPTS_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPTS_DIR))

import verify_mobile_ffi_binary_parity as verifier  # noqa: E402


SAMPLE_HEADER = textwrap.dedent(
    """\
    /*
     * Sample C99 header. Comment mention: sw_mobile_commented_out(void);
     */
    #ifndef SELFWARE_MOBILE_H
    #define SELFWARE_MOBILE_H

    #include <stddef.h>
    #include <stdint.h>

    #define SW_MOBILE_KEY_LEN 32u

    typedef struct SwMobileHandle SwMobileHandle;
    typedef void (*sw_mobile_ignored_cb)(const char *token, void *user_data);

    // Line comment: char *sw_mobile_not_a_decl(void);
    SwMobileHandle *sw_mobile_init(
        const char *vault_dir_utf8,
        const uint8_t *device_key_32,
        size_t device_key_len
    );

    char *sw_mobile_list_personas_json(void);

    void sw_mobile_destroy(SwMobileHandle *handle);

    #endif
    """
)

SAMPLE_FFI_RS = textwrap.dedent(
    """\
    //! Sample Rust FFI exports.
    // pub unsafe extern "C" fn sw_mobile_line_commented() {}
    /*
     * Nested /* block comment: pub extern "C" fn sw_mobile_block_commented() {} */
     */
    const DOC_EXAMPLE: &str = r#"pub unsafe extern "C" fn sw_mobile_in_raw_str() {}"#;

    #[no_mangle]
    pub unsafe extern "C" fn sw_mobile_init(
        vault_dir_utf8: *const c_char,
        device_key_32: *const u8,
        device_key_len: usize,
    ) -> *mut SwMobileHandle {
        std::ptr::null_mut()
    }

    #[no_mangle]
    #[allow(clippy::missing_safety_doc)]
    pub extern "C" fn sw_mobile_list_personas_json() -> *mut c_char {
        std::ptr::null_mut()
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn sw_mobile_destroy(handle: *mut SwMobileHandle) {}
    """
)


def make_synthetic_elf64_bytes(*, e_type: int = 3) -> bytes:
    """Create minimal valid ELF64 header bytes (ET_DYN=3 for .so, ET_REL=1 for .o)."""
    e_ident = b"\x7fELF" + bytes([2, 1, 1, 0]) + (b"\x00" * 8)
    rest = struct.pack("<HHIQQQIHHHHHH", e_type, 183, 1, 0, 0, 0, 0, 64, 56, 0, 0, 0, 0)
    return e_ident + rest


def make_synthetic_macho64_bytes() -> bytes:
    """Create minimal Mach-O 64-bit little-endian header bytes."""
    return b"\xcf\xfa\xed\xfe" + (b"\x00" * 28)


def _make_ar_member(name: str, payload: bytes) -> bytes:
    hdr = (
        name.encode("ascii").ljust(16, b" ")[:16]
        + b"0           "  # mtime (12)
        + b"0     "  # uid (6)
        + b"0     "  # gid (6)
        + b"100644  "  # mode (8)
        + str(len(payload)).encode("ascii").ljust(10, b" ")[:10]
        + b"`\n"
    )
    assert len(hdr) == 60
    pad = b"\n" if (len(payload) & 1) else b""
    return hdr + payload + pad


def make_synthetic_ar_archive(members: Sequence[Tuple[str, bytes]]) -> bytes:
    out = bytearray(b"!<arch>\n")
    for name, payload in members:
        out.extend(_make_ar_member(name, payload))
    return bytes(out)


def write_fake_nm(
    directory: pathlib.Path,
    *,
    stdout_by_filename: Dict[str, str],
    stderr_by_filename: Optional[Dict[str, str]] = None,
    rc_by_filename: Optional[Dict[str, int]] = None,
) -> pathlib.Path:
    """Write an executable Python-based mock `nm` script for deterministic testing."""
    script_path = directory / "fake_nm"
    payload = {
        "stdout": stdout_by_filename,
        "stderr": stderr_by_filename or {},
        "rc": rc_by_filename or {},
    }
    data_path = directory / "fake_nm_data.json"
    data_path.write_text(json.dumps(payload), encoding="utf-8")

    script_src = (
        f"#!{sys.executable}\n"
        "import json, pathlib, sys\n"
        f"cfg = json.loads(pathlib.Path({str(data_path)!r}).read_text(encoding='utf-8'))\n"
        "target = pathlib.Path(sys.argv[-1])\n"
        "key = target.name\n"
        "full_key = str(target)\n"
        "out = cfg['stdout'].get(full_key, cfg['stdout'].get(key, ''))\n"
        "err = cfg['stderr'].get(full_key, cfg['stderr'].get(key, ''))\n"
        "rc = cfg['rc'].get(full_key, cfg['rc'].get(key, 0))\n"
        "sys.stdout.write(out)\n"
        "sys.stderr.write(err)\n"
        "raise SystemExit(rc)\n"
    )
    script_path.write_text(script_src, encoding="utf-8")
    script_path.chmod(script_path.stat().st_mode | stat.S_IXUSR | stat.S_IXGRP | stat.S_IXOTH)
    return script_path


def scaffold_synthetic_repo(
    root: pathlib.Path,
    *,
    canonical_header: str = SAMPLE_HEADER,
    spm_header: str = SAMPLE_HEADER,
    ffi_rs: str = SAMPLE_FFI_RS,
) -> pathlib.Path:
    hdr_path = root / verifier.DEFAULT_CANONICAL_HEADER
    spm_path = root / verifier.DEFAULT_SPM_HEADER
    ffi_path = root / verifier.DEFAULT_FFI_RS
    for p, content in (
        (hdr_path, canonical_header),
        (spm_path, spm_header),
        (ffi_path, ffi_rs),
    ):
        p.parent.mkdir(parents=True, exist_ok=True)
        p.write_text(content, encoding="utf-8")
    return root


def build_synthetic_xcframework(
    xcf_dir: pathlib.Path,
    *,
    header_text_by_slice: Dict[str, str],
    include_modulemap: bool = True,
) -> pathlib.Path:
    xcf_dir.mkdir(parents=True, exist_ok=True)
    libs = []
    macho_ar = make_synthetic_ar_archive(
        [
            ("__.SYMDEF SORTED", b"\x00" * 128),
            ("selfware.o", make_synthetic_macho64_bytes()),
        ]
    )
    for slice_id, hdr_text in header_text_by_slice.items():
        slice_dir = xcf_dir / slice_id
        hdr_dir = slice_dir / "Headers"
        hdr_dir.mkdir(parents=True, exist_ok=True)
        (hdr_dir / "selfware_mobile.h").write_text(hdr_text, encoding="utf-8")
        if include_modulemap:
            (hdr_dir / "module.modulemap").write_text(
                'module CSelfwareMobile {\n    header "selfware_mobile.h"\n    export *\n}\n',
                encoding="utf-8",
            )
        (slice_dir / "libselfware_mobile.a").write_bytes(macho_ar)
        entry = {
            "BinaryPath": "libselfware_mobile.a",
            "HeadersPath": "Headers",
            "LibraryIdentifier": slice_id,
            "LibraryPath": "libselfware_mobile.a",
            "SupportedArchitectures": ["arm64"],
            "SupportedPlatform": "ios",
        }
        if "simulator" in slice_id:
            entry["SupportedPlatformVariant"] = "simulator"
        libs.append(entry)

    plist = {
        "AvailableLibraries": libs,
        "CFBundlePackageType": "XFWK",
        "XCFrameworkFormatVersion": "1.0",
    }
    (xcf_dir / "Info.plist").write_bytes(plistlib.dumps(plist))
    return xcf_dir


class TestParsersAndFormatDetection(unittest.TestCase):
    def test_parse_c_header_exports_ignores_comments_macros_and_typedefs(self) -> None:
        parsed = verifier.parse_c_header_exports(SAMPLE_HEADER, source="sample.h")
        self.assertEqual(
            parsed.ordered_names,
            ["sw_mobile_init", "sw_mobile_list_personas_json", "sw_mobile_destroy"],
        )
        self.assertEqual(parsed.duplicates, [])
        self.assertEqual(parsed.symbols["sw_mobile_init"].param_count, 3)
        self.assertEqual(parsed.symbols["sw_mobile_list_personas_json"].param_count, 0)
        self.assertEqual(parsed.symbols["sw_mobile_destroy"].param_count, 1)

    def test_parse_c_header_detects_duplicates(self) -> None:
        dup_hdr = SAMPLE_HEADER + "\nvoid sw_mobile_destroy(SwMobileHandle *handle);\n"
        parsed = verifier.parse_c_header_exports(dup_hdr)
        self.assertEqual(parsed.duplicates, ["sw_mobile_destroy"])

    def test_parse_rust_ffi_exports_handles_comments_raw_strings_and_attributes(self) -> None:
        parsed = verifier.parse_rust_ffi_exports(SAMPLE_FFI_RS, source="ffi.rs")
        self.assertEqual(
            parsed.ordered_names,
            ["sw_mobile_init", "sw_mobile_list_personas_json", "sw_mobile_destroy"],
        )
        self.assertEqual(parsed.missing_no_mangle, [])
        self.assertEqual(parsed.non_sw_mobile_exports, [])
        self.assertEqual(parsed.duplicates, [])
        self.assertEqual(parsed.symbols["sw_mobile_init"].param_count, 3)
        self.assertEqual(parsed.symbols["sw_mobile_list_personas_json"].param_count, 0)
        self.assertEqual(parsed.symbols["sw_mobile_destroy"].param_count, 1)

    def test_parse_rust_ffi_flags_missing_no_mangle_and_bad_prefix(self) -> None:
        bad_ffi = textwrap.dedent(
            """\
            pub unsafe extern "C" fn sw_mobile_unmangled(handle: *mut SwMobileHandle) {}

            #[no_mangle]
            pub extern "C" fn other_prefix_fn() -> i32 { 0 }
            """
        )
        parsed = verifier.parse_rust_ffi_exports(bad_ffi)
        self.assertEqual(parsed.missing_no_mangle, ["sw_mobile_unmangled"])
        self.assertEqual(parsed.non_sw_mobile_exports, ["other_prefix_fn"])

    def test_detect_binary_format_for_elf_macho_and_archives(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            td = pathlib.Path(tmp)

            so_path = td / "libselfware_mobile.so"
            so_path.write_bytes(make_synthetic_elf64_bytes(e_type=3))
            self.assertEqual(verifier.detect_binary_format(so_path), "elf_shared")

            obj_path = td / "selfware.o"
            obj_path.write_bytes(make_synthetic_elf64_bytes(e_type=1))
            self.assertEqual(verifier.detect_binary_format(obj_path), "elf_object")

            dylib_path = td / "libselfware_mobile.dylib"
            dylib_path.write_bytes(make_synthetic_macho64_bytes())
            self.assertEqual(verifier.detect_binary_format(dylib_path), "macho_binary")

            # Large __.SYMDEF (> 64 KiB) followed by Mach-O object member
            macho_ar = td / "libios.a"
            macho_ar.write_bytes(
                make_synthetic_ar_archive(
                    [
                        ("__.SYMDEF SORTED", b"\x00" * 80_000),
                        ("core.o", make_synthetic_macho64_bytes()),
                    ]
                )
            )
            self.assertEqual(verifier.detect_binary_format(macho_ar), "macho_archive")

            elf_ar = td / "libandroid.a"
            elf_ar.write_bytes(
                make_synthetic_ar_archive(
                    [
                        ("/", b"\x00" * 1024),
                        ("core.o", make_synthetic_elf64_bytes(e_type=1)),
                    ]
                )
            )
            self.assertEqual(verifier.detect_binary_format(elf_ar), "elf_archive")

    def test_parse_nm_defined_text_symbols_respects_abi_prefix_and_global_T(self) -> None:
        macho_out = textwrap.dedent(
            """\
            libselfware_mobile.a(core.o):
            0000000000000100 T _sw_mobile_init
            0000000000000120 t _sw_mobile_private_helper
                             U _sw_mobile_undefined_ref
            0000000000000140 T sw_mobile_missing_leading_underscore
            0000000000000160 T _sw_mobile_destroy
            """
        )
        self.assertEqual(
            verifier.parse_nm_defined_text_symbols(macho_out, binary_format="macho_archive"),
            {"sw_mobile_init", "sw_mobile_destroy"},
        )

        elf_out = textwrap.dedent(
            """\
            0000000000000200 T sw_mobile_init
            0000000000000220 t sw_mobile_local_fn
            0000000000000240 T _sw_mobile_wrong_macho_prefix
            0000000000000260 T sw_mobile_destroy
            """
        )
        self.assertEqual(
            verifier.parse_nm_defined_text_symbols(elf_out, binary_format="elf_shared"),
            {"sw_mobile_init", "sw_mobile_destroy"},
        )


class TestSourceAndBinaryParityAuditor(unittest.TestCase):
    def test_source_only_parity_pass(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            repo = scaffold_synthetic_repo(pathlib.Path(tmp))
            report = verifier.audit_mobile_ffi_parity(repo_root=repo)
            self.assertTrue(report["ok"])
            self.assertEqual(report["verdict"], "PASS")
            self.assertEqual(report["verification_mode"], "source_only")
            self.assertEqual(report["canonical_symbol_count"], 3)
            self.assertEqual(report["rust_ffi"]["status"], "PASS")
            self.assertEqual(report["swiftpm_header"]["status"], "PASS")
            self.assertTrue(report["swiftpm_header"]["byte_identical"])

    def test_source_drift_missing_ffi_symbol_fails(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            trimmed_ffi = SAMPLE_FFI_RS.replace("sw_mobile_destroy", "sw_mobile_other")
            repo = scaffold_synthetic_repo(pathlib.Path(tmp), ffi_rs=trimmed_ffi)
            report = verifier.audit_mobile_ffi_parity(repo_root=repo)
            self.assertFalse(report["ok"])
            self.assertEqual(report["rust_ffi"]["missing_in_ffi"], ["sw_mobile_destroy"])
            self.assertEqual(report["rust_ffi"]["missing_in_header"], ["sw_mobile_other"])

    def test_source_drift_parameter_arity_mismatch_fails(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            bad_ffi = SAMPLE_FFI_RS.replace(
                "pub unsafe extern \"C\" fn sw_mobile_destroy(handle: *mut SwMobileHandle) {}",
                "pub unsafe extern \"C\" fn sw_mobile_destroy(handle: *mut SwMobileHandle, extra: u32) {}",
            )
            repo = scaffold_synthetic_repo(pathlib.Path(tmp), ffi_rs=bad_ffi)
            report = verifier.audit_mobile_ffi_parity(repo_root=repo)
            self.assertFalse(report["ok"])
            self.assertEqual(
                report["rust_ffi"]["arity_mismatches"],
                [{"symbol": "sw_mobile_destroy", "header_params": 1, "ffi_params": 2}],
            )

    def test_swiftpm_header_drift_fails(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            stale_spm = SAMPLE_HEADER.replace("char *sw_mobile_list_personas_json(void);", "")
            repo = scaffold_synthetic_repo(pathlib.Path(tmp), spm_header=stale_spm)
            report = verifier.audit_mobile_ffi_parity(repo_root=repo)
            self.assertFalse(report["ok"])
            self.assertEqual(report["swiftpm_header"]["status"], "FAIL")
            self.assertEqual(
                report["swiftpm_header"]["missing_symbols"],
                ["sw_mobile_list_personas_json"],
            )

    def test_staged_xcframework_and_android_so_full_pass_including_apple_bitcode_warn(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            td = pathlib.Path(tmp)
            repo = scaffold_synthetic_repo(td / "repo")

            xcf = build_synthetic_xcframework(
                repo / "mobile/ios/SelfwareSubstrateApp/Frameworks/SelfwareCore.xcframework",
                header_text_by_slice={
                    "ios-arm64": SAMPLE_HEADER,
                    "ios-arm64-simulator": SAMPLE_HEADER,
                },
            )
            android_so = (
                repo
                / "mobile/android/SelfwareSubstrate/app/src/main/jniLibs/arm64-v8a/libselfware_mobile.so"
            )
            android_so.parent.mkdir(parents=True, exist_ok=True)
            android_so.write_bytes(make_synthetic_elf64_bytes(e_type=3))

            macho_nm_out = (
                "00000001 T _sw_mobile_init\n"
                "00000002 T _sw_mobile_list_personas_json\n"
                "00000003 T _sw_mobile_destroy\n"
            )
            elf_nm_out = (
                "00000001 T sw_mobile_init\n"
                "00000002 T sw_mobile_list_personas_json\n"
                "00000003 T sw_mobile_destroy\n"
            )
            apple_bitcode_stderr = (
                "/usr/bin/nm: error: libselfware_mobile.a(compiler_builtins.o): "
                "Unknown attribute kind (105) (Producer: 'LLVM22' Reader: 'LLVM21')\n"
                "libselfware_mobile.a:compiler_builtins.o: no symbols\n"
            )

            fake_nm = write_fake_nm(
                td,
                stdout_by_filename={
                    str(xcf / "ios-arm64/libselfware_mobile.a"): macho_nm_out,
                    str(xcf / "ios-arm64-simulator/libselfware_mobile.a"): macho_nm_out,
                    str(android_so): elf_nm_out,
                },
                stderr_by_filename={
                    str(xcf / "ios-arm64/libselfware_mobile.a"): apple_bitcode_stderr,
                },
                rc_by_filename={
                    str(xcf / "ios-arm64/libselfware_mobile.a"): 1,
                },
            )

            report = verifier.audit_mobile_ffi_parity(
                repo_root=repo,
                check_staged=True,
                require_staged=True,
                nm_bin=str(fake_nm),
            )
            self.assertTrue(report["ok"], msg=json.dumps(report, indent=2))
            self.assertEqual(report["verification_mode"], "source_and_binaries")
            self.assertEqual(report["summary"]["xcframework_headers_passed"], 2)
            self.assertEqual(report["summary"]["binaries_passed"], 3)
            self.assertEqual(report["summary"]["binaries_failed"], 0)
            ios_arm64_audit = next(
                b for b in report["binaries"] if "ios-arm64/libselfware_mobile.a" in b["label"]
            )
            self.assertEqual(ios_arm64_audit["coverage_pct"], 100.0)
            self.assertEqual(len(ios_arm64_audit["warnings"]), 1)

    def test_stale_xcframework_header_and_missing_binary_symbol_fail(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            td = pathlib.Path(tmp)
            repo = scaffold_synthetic_repo(td / "repo")

            stale_hdr = SAMPLE_HEADER.replace("void sw_mobile_destroy(SwMobileHandle *handle);", "")
            xcf = build_synthetic_xcframework(
                repo / "mobile/ios/SelfwareSubstrateApp/Frameworks/SelfwareCore.xcframework",
                header_text_by_slice={"ios-arm64-simulator": stale_hdr},
            )

            fake_nm = write_fake_nm(
                td,
                stdout_by_filename={
                    str(xcf / "ios-arm64-simulator/libselfware_mobile.a"): (
                        "00000001 T _sw_mobile_init\n"
                        "00000002 T _sw_mobile_list_personas_json\n"
                        "00000004 T _sw_mobile_ghost_export\n"
                    )
                },
            )

            report = verifier.audit_mobile_ffi_parity(
                repo_root=repo,
                binaries=[xcf],
                nm_bin=str(fake_nm),
            )
            self.assertFalse(report["ok"])
            self.assertEqual(report["xcframework_headers"][0]["status"], "FAIL")
            self.assertEqual(
                report["xcframework_headers"][0]["missing_symbols"],
                ["sw_mobile_destroy"],
            )
            self.assertEqual(report["binaries"][0]["status"], "FAIL")
            self.assertEqual(report["binaries"][0]["missing_symbols"], ["sw_mobile_destroy"])
            self.assertEqual(report["binaries"][0]["extra_symbols"], ["sw_mobile_ghost_export"])

    def test_fatal_nm_error_fails_loudly(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            td = pathlib.Path(tmp)
            repo = scaffold_synthetic_repo(td / "repo")
            so_path = td / "libselfware_mobile.so"
            so_path.write_bytes(make_synthetic_elf64_bytes(e_type=3))

            fake_nm = write_fake_nm(
                td,
                stdout_by_filename={str(so_path): "00000001 T sw_mobile_init\n"},
                stderr_by_filename={str(so_path): "nm: truncated file\n"},
                rc_by_filename={str(so_path): 1},
            )
            report = verifier.audit_mobile_ffi_parity(
                repo_root=repo,
                binaries=[so_path],
                nm_bin=str(fake_nm),
            )
            self.assertFalse(report["ok"])
            self.assertEqual(report["binaries"][0]["status"], "FAIL")
            self.assertTrue(
                any("exited with code 1" in e for e in report["binaries"][0]["errors"])
            )

    def test_require_staged_fails_when_staged_binaries_missing(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            repo = scaffold_synthetic_repo(pathlib.Path(tmp))
            report = verifier.audit_mobile_ffi_parity(
                repo_root=repo,
                require_staged=True,
            )
            self.assertFalse(report["ok"])
            self.assertEqual(len(report["errors"]), 2)

    def test_cli_json_md_outputs_and_exit_codes(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            td = pathlib.Path(tmp)
            repo = scaffold_synthetic_repo(td / "repo")
            json_out = td / "out" / "report.json"
            md_out = td / "out" / "report.md"

            buf = io.StringIO()
            with contextlib.redirect_stdout(buf):
                rc = verifier.main(
                    [
                        "--repo-root",
                        str(repo),
                        "--json",
                        "--json-out",
                        str(json_out),
                        "--md-out",
                        str(md_out),
                    ]
                )
            self.assertEqual(rc, 0)
            parsed_stdout = json.loads(buf.getvalue())
            self.assertTrue(parsed_stdout["ok"])
            self.assertEqual(json.loads(json_out.read_text(encoding="utf-8")), parsed_stdout)
            md_text = md_out.read_text(encoding="utf-8")
            self.assertIn("Mobile C99 FFI & Binary Symbol Parity Audit: PASS", md_text)

            # Introduce drift and verify exit code 1
            (repo / verifier.DEFAULT_SPM_HEADER).write_text("/* empty */\n", encoding="utf-8")
            buf_fail = io.StringIO()
            with contextlib.redirect_stdout(buf_fail):
                rc_fail = verifier.main(["--repo-root", str(repo)])
            self.assertEqual(rc_fail, 1)
            self.assertIn("FAIL", buf_fail.getvalue())

            # Missing repo source file -> exit code 2
            buf_err = io.StringIO()
            with contextlib.redirect_stderr(buf_err):
                rc_missing = verifier.main(["--repo-root", str(td / "nonexistent")])
            self.assertEqual(rc_missing, 2)


class TestLiveRepositorySourceParity(unittest.TestCase):
    def test_live_repo_headers_and_ffi_rs_have_100_percent_parity(self) -> None:
        report = verifier.audit_mobile_ffi_parity(repo_root=REPO_ROOT)
        self.assertTrue(report["ok"], msg=verifier.format_markdown_report(report))
        self.assertGreaterEqual(report["canonical_symbol_count"], 112)
        self.assertEqual(report["rust_ffi"]["missing_in_ffi"], [])
        self.assertEqual(report["rust_ffi"]["missing_in_header"], [])
        self.assertEqual(report["rust_ffi"]["missing_no_mangle"], [])
        self.assertEqual(report["rust_ffi"]["arity_mismatches"], [])
        self.assertEqual(report["swiftpm_header"]["missing_symbols"], [])
        self.assertEqual(report["swiftpm_header"]["extra_symbols"], [])
        self.assertEqual(report["swiftpm_header"]["arity_mismatches"], [])


if __name__ == "__main__":
    unittest.main()
