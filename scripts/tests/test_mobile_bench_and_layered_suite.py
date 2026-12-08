"""Unit tests for M4/M5/M6 mobile benchmark and layered suite script helpers."""

from __future__ import annotations

import importlib.util
import os
import subprocess
import sys
import tempfile
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parents[2]


def _load_module(name: str, path: Path):
    spec = importlib.util.spec_from_file_location(name, str(path))
    assert spec is not None and spec.loader is not None
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod


def test_bench_mobile_models_rejects_empty_serial_and_sim_udid() -> None:
    script = REPO_ROOT / "scripts" / "bench_mobile_models.py"
    with tempfile.TemporaryDirectory(prefix="sw_bench_cli_") as tmp:
        out_dir = Path(tmp) / "out_should_not_exist"
        stage_dir = Path(tmp) / "stage_should_not_exist"
        for bad_flag, bad_val in [
            ("--serial", ""),
            ("--serial", "   "),
            ("--sim-udid", ""),
            ("--sim-udid", "   "),
        ]:
            proc = subprocess.run(
                [
                    sys.executable,
                    str(script),
                    "--target",
                    "local-adb",
                    bad_flag,
                    bad_val,
                    "--out-dir",
                    str(out_dir),
                    "--stage-dir",
                    str(stage_dir),
                ],
                capture_output=True,
                text=True,
                timeout=10,
                check=False,
            )
            assert proc.returncode == 2, f"Expected exit 2 for {bad_flag}={bad_val!r}: {proc.stderr}"
            assert not out_dir.exists(), f"{bad_flag}={bad_val!r} must not create out_dir"
            assert not stage_dir.exists(), f"{bad_flag}={bad_val!r} must not create stage_dir"


def test_bench_and_layered_extract_chunked_json_reject_malformed_chunks() -> None:
    bench_mod = _load_module("bench_mobile_models", REPO_ROOT / "scripts" / "bench_mobile_models.py")
    layered_mod = _load_module("run_layered_mobile_suite", REPO_ROOT / "scripts" / "run_layered_mobile_suite.py")

    valid_colon = 'SELFWARE_M4_BENCH_CHUNK 0:{"ok": \nSELFWARE_M4_BENCH_CHUNK 1:true}'
    valid_slash = 'XCUITEST_BENCH_CHUNK 1/2 {"ok":\nXCUITEST_BENCH_CHUNK 2/2 true}'
    malformed_cases = [
        ("dup_chunk_colon", 'SELFWARE_M4_BENCH_CHUNK 0:{"a": 1}\nSELFWARE_M4_BENCH_CHUNK 0:{"b": 1}', "SELFWARE_M4_BENCH_CHUNK"),
        ("non_contig_colon", 'SELFWARE_M4_BENCH_CHUNK 0:{"a": 1}\nSELFWARE_M4_BENCH_CHUNK 2:{"b": 2}', "SELFWARE_M4_BENCH_CHUNK"),
        ("mismatch_total_slash", 'XCUITEST_BENCH_CHUNK 1/2 {"a": 1}\nXCUITEST_BENCH_CHUNK 2/3 {}', "XCUITEST_BENCH_CHUNK"),
        ("corrupt_json", "SELFWARE_M4_BENCH_CHUNK 0:{not-valid-json", "SELFWARE_M4_BENCH_CHUNK"),
        ("non_dict_json", "SELFWARE_M4_BENCH_CHUNK 0:[1, 2, 3]", "SELFWARE_M4_BENCH_CHUNK"),
    ]

    for mod in (bench_mod, layered_mod):
        assert mod.extract_chunked_json(valid_colon, "SELFWARE_M4_BENCH_CHUNK") == {"ok": True}
        assert mod.extract_chunked_json(valid_slash, "XCUITEST_BENCH_CHUNK") == {"ok": True}
        for label, raw, prefix in malformed_cases:
            assert mod.extract_chunked_json(raw, prefix) is None, f"{mod.__name__} accepted {label}"


def test_prefer_python3_with_pil_filters_command_line_tools_and_normalizes_paths() -> None:
    layered_mod = _load_module("run_layered_mobile_suite", REPO_ROOT / "scripts" / "run_layered_mobile_suite.py")
    sys.path.insert(0, str(REPO_ROOT / "tests"))
    try:
        from e2e_mobile_suite import harness as harness_mod
    finally:
        sys.path.pop(0)

    clt_dir_slash = "/Library/Developer/CommandLineTools/usr/bin/"
    usr_bin = "/usr/bin"
    with tempfile.TemporaryDirectory(prefix="sw_pil_path_") as tmp:
        fake_no_pil_dir = Path(tmp) / "no_pil_bin"
        fake_no_pil_dir.mkdir()
        fake_py = fake_no_pil_dir / "python3"
        fake_py.write_text("#!/bin/sh\nexit 1\n", encoding="utf-8")
        fake_py.chmod(0o755)

        exe_dir = str(Path(sys.executable).parent)
        test_path = os.pathsep.join([str(fake_no_pil_dir) + "/", clt_dir_slash, usr_bin + "/", exe_dir])

        for fn in (harness_mod.prefer_python3_with_pil_in_path, layered_mod.prefer_python3_with_pil_in_path):
            resolved = fn(test_path)
            parts = resolved.split(os.pathsep)
            assert not any(
                os.path.normpath(p).startswith("/Library/Developer/CommandLineTools") for p in parts
            ), f"CLT dir leaked into PATH: {parts}"
            assert all(p == os.path.normpath(p) for p in parts), f"Unnormalized path in {parts}"
            if Path("/usr/bin/python3").is_file():
                # First entry must be able to import PIL
                proc = subprocess.run(
                    [str(Path(parts[0]) / "python3"), "-c", "import PIL"],
                    capture_output=True,
                    timeout=5,
                    check=False,
                )
                assert proc.returncode == 0, f"Leading python3 {parts[0]} lacks PIL"


def test_probe_solana_seeker_tool_requires_foreground_matches_rust_and_maps() -> None:
    import json
    import re

    probe_mod = _load_module("probe_solana_seeker_adb", REPO_ROOT / "scripts" / "probe_solana_seeker_adb.py")
    peripherals_src = (REPO_ROOT / "crates" / "selfware-mobile" / "src" / "peripherals.rs").read_text(encoding="utf-8")

    # Parse `tool_name: "...".to_string(), ... requires_foreground: true|false` from Rust mapped_tools_for
    rust_tools = dict(
        re.findall(
            r'tool_name:\s*"([^"]+)"\.to_string\(\),\s*category:\s*"[^"]+"\.to_string\(\),\s*requires_foreground:\s*(true|false)',
            peripherals_src,
        )
    )
    assert rust_tools, "Failed to parse Rust MappedToolDescriptor table"
    assert rust_tools["usb_host_enumerate_transfer"] == "true"

    for iface in probe_mod.ALL_INTERFACES:
        tools = probe_mod.mapped_tools_for_android(iface, "available")
        assert tools, f"Expected mapped tools for available interface {iface}"
        for tool in tools:
            name = tool["tool_name"]
            assert name in rust_tools, f"Tool {name} missing from Rust peripherals.rs"
            expected = rust_tools[name] == "true"
            assert tool["requires_foreground"] is expected, (
                f"Parity mismatch for {iface}/{name}: Python={tool['requires_foreground']} vs Rust={expected}"
            )

    usb_tools = probe_mod.mapped_tools_for_android("usb_host", "available")
    assert len(usb_tools) == 1
    assert usb_tools[0]["tool_name"] == "usb_host_enumerate_transfer"
    assert usb_tools[0]["requires_foreground"] is True

    # Also verify all checked-in capability_maps/*.json match Rust requires_foreground flags.
    cap_dir = REPO_ROOT / "benchmarks" / "mobile" / "capability_maps"
    for path in sorted(cap_dir.glob("*.json")):
        data = json.loads(path.read_text(encoding="utf-8"))
        for entry in data.get("interfaces", []):
            for tool in entry.get("mapped_tools", []):
                name = tool["tool_name"]
                if name in rust_tools:
                    expected = rust_tools[name] == "true"
                    assert tool["requires_foreground"] is expected, (
                        f"Capability map {path.name} {entry['interface']}/{name} "
                        f"requires_foreground={tool['requires_foreground']} != Rust {expected}"
                    )


def test_run_layered_mobile_suite_rejects_empty_sim_udid_and_boot_probe() -> None:
    script = REPO_ROOT / "scripts" / "run_layered_mobile_suite.py"
    layered_mod = _load_module("run_layered_mobile_suite", script)

    assert layered_mod.is_ios_simulator_booted("") is False
    assert layered_mod.is_ios_simulator_booted("   ") is False
    assert layered_mod.is_ios_simulator_booted("nonexistent-udid-0000") is False

    with tempfile.TemporaryDirectory(prefix="sw_layered_cli_") as tmp:
        out_dir = Path(tmp) / "out_should_not_exist"
        for bad_flag, bad_val in [
            ("--serial", ""),
            ("--serial", "   "),
            ("--sim-udid", ""),
            ("--sim-udid", "   "),
            ("--devices", " , "),
        ]:
            proc = subprocess.run(
                [
                    sys.executable,
                    str(script),
                    "--target",
                    "simulators",
                    "--layers",
                    "1",
                    bad_flag,
                    bad_val,
                    "--out-dir",
                    str(out_dir),
                ],
                capture_output=True,
                text=True,
                timeout=10,
                check=False,
            )
            assert proc.returncode == 2, f"Expected exit 2 for {bad_flag}={bad_val!r}: {proc.stderr}"
            assert not out_dir.exists(), f"{bad_flag}={bad_val!r} must not create out_dir"
            if bad_flag == "--sim-udid":
                assert "Error: --sim-udid cannot be empty" in proc.stderr
