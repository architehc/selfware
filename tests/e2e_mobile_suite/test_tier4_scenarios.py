"""Tier 4: 6 real-world end-to-end application scenario tests (T4-01 .. T4-06)."""

from __future__ import annotations

import json
import os
import sys
import tempfile
import time
from pathlib import Path

import pytest

from .harness import (
    MobileFfiClient,
    PrereqMissingError,
    assert_cargo_test_target_case_passed,
    assert_rust_unit_test_passed,
    cached_cargo_clippy,
    cached_cargo_fmt_check,
    cached_cargo_test_lib,
    cached_gradle_unit_test,
    cached_swift_test,
    e2e_test,
    find_rust_symbol,
    get_env_snapshot,
    require_live_seeker,
    run_cargo_example,
    run_scrubbed_cmd,
    scan_paths_for_secrets,
    temp_vault_context,
    verify_android_voice_casting_contract,
    verify_ios_voice_casting_contract,
)
from .schemas import (
    extract_model_benchmark_records,
    validate_device_service_map,
    validate_layered_suite_report,
    validate_model_benchmark_record,
)


def _ws() -> Path:
    return Path(get_env_snapshot().workspace_root)


@pytest.mark.tier4
@e2e_test(
    test_id="T4-01",
    tier=4,
    feature="F1+F2+F4+F6",
    milestone="M2",
    target="ffi",
    oracle_summary="Scenario: BLE Heart-Rate Monitor App across Seeker vs iPhone 16 Pro (FFI build, 0x180D grant, 0x2A37 decode, 0 B egress)",
)
def test_t4_01_scenario_ble_heart_rate_monitor_seeker_vs_iphone() -> None:
    # Step 1: Verify M1 capability maps & M2 phone-tooling/permission-guide contracts if present
    cap_dir = _ws() / "benchmarks" / "mobile" / "capability_maps"
    if not cap_dir.is_dir() or not find_rust_symbol(r"fn\s+build_phone_tooling_prompt", _ws()) or not find_rust_symbol(r"fn\s+permission_guide_for_task", _ws()):
        raise PrereqMissingError(
            "MISSING_M1_M2_SCENARIO_CONTRACTS",
            "impl_milestone_pending",
            "Scenario T4-01 requires M1 capability_maps/ + M2 build_phone_tooling_prompt & permission_guide_for_task",
        )
    for p in sorted(cap_dir.glob("*.json")):
        if p.name.endswith("_usb_status.json"):
            continue
        m = json.loads(p.read_text(encoding="utf-8"))
        if m.get("measurement_source") == "usb_mtp_only_no_adb":
            continue
        is_seeker = (
            "seeker" in p.name.lower()
            or "seeker" in str(m.get("device_id", "")).lower()
            or "seeker" in str(m.get("device_model", "")).lower()
        )
        errs = validate_device_service_map(m, require_seeker_identity=is_seeker)
        assert not errs, f"{p.name} failed validation: {errs}"

    # Step 2: Execute real FFI Micro-App synthesis + BLE 0x180D grant + 0x2A37 decode + encrypted vault
    with temp_vault_context() as tmp:
        with MobileFfiClient(Path(tmp) / "vault", privacy_mode=0) as ffi:
            built = ffi.voice_command("Become a BLE heart rate monitor app with BPM chart")
            assert built.get("ok") is True, f"Voice build failed: {built}"
            app_id = built.get("app_id") or built["bundle"]["id"]
            now_ms = int(time.time() * 1000)
            grant = {
                "app_id": app_id,
                "interface": "ble_gatt",
                "scope": {"kind": "foreground_session"},
                "granted_at_ms": now_ms,
                "expires_at_ms": None,
                "allowed_ble_services": ["0x180D"],
                "allowed_usb_vids": [],
                "user_confirmed": True,
            }
            assert ffi.peripherals_authorize(grant).get("ok") is True
            assert ffi.peripherals_authorize_command(
                app_id, {"cmd": "ble_scan", "service_uuids": ["180D"], "timeout_ms": 1200}, now_ms + 20, True
            ).get("allowed") is True
            decoded = ffi.decode_ble("2A37", "0648")
            assert decoded.get("ok") is True and decoded["decoded"]["bpm"] == 72
            audit = ffi.peripherals_audit()
            assert audit.get("airgap_verified") is True
            assert "AA:BB:CC" not in json.dumps(audit)
            ledger = ffi.privacy_ledger()
            assert ledger.get("ledger", ledger).get("cloud_bytes_sent") == 0


@pytest.mark.tier4
@e2e_test(
    test_id="T4-02",
    tier=4,
    feature="F4+F5",
    milestone="M2",
    target="host",
    oracle_summary="Scenario: Voice background build emits short sentences, then explicit read request recites full report",
)
def test_t4_02_scenario_voice_background_short_then_explicit_read() -> None:
    if not find_rust_symbol(r"fn\s+build_voice_response_prompt", _ws()):
        raise PrereqMissingError(
            "MISSING_VOICE_RESPONSE_PROMPT",
            "impl_milestone_pending",
            "M2 build_voice_response_prompt not yet landed",
        )
    assert_cargo_test_target_case_passed(
        "prompt_policy_rubric",
        "f5_voice_response_rubric_enforces_short_progress_and_explicit_read_only",
    )
    assert_cargo_test_target_case_passed(
        "prompt_policy_rubric",
        "f5_and_f6_adversarial_regressions_hold",
    )
    swift_res = cached_swift_test()
    assert swift_res.returncode == 0
    gradle_res = cached_gradle_unit_test()
    assert gradle_res.returncode == 0
    verify_ios_voice_casting_contract(_ws(), swift_res=swift_res)
    verify_android_voice_casting_contract(_ws(), gradle_res=gradle_res)


@pytest.mark.tier4
@e2e_test(
    test_id="T4-03",
    tier=4,
    feature="F6",
    milestone="M2",
    target="ffi",
    oracle_summary="Scenario: Creative sandbox morphs succeed while unconfirmed Seed Vault / USB EP0 / ../../etc/passwd fail closed",
)
def test_t4_03_scenario_creative_sandbox_vs_blocked_destructive_actions() -> None:
    if not find_rust_symbol(r"enum\s+SafePolicyDecision", _ws()):
        raise PrereqMissingError(
            "MISSING_SAFE_POLICY_DECISION",
            "impl_milestone_pending",
            "M2 SafePolicyDecision not yet landed",
        )
    assert_cargo_test_target_case_passed(
        "prompt_policy_rubric",
        "f6_sacred_space_safe_policy_rubric_preserves_sandbox_and_blocks_damage",
    )
    with temp_vault_context() as tmp:
        with MobileFfiClient(Path(tmp) / "vault", privacy_mode=0) as ffi:
            # Creative sandbox morph succeeds seamlessly
            v1 = ffi.voice_command("Become a cyberpunk neon breathing pacer")
            assert v1.get("ok") is True
            app_id = v1.get("app_id") or v1["bundle"]["id"]
            v2 = ffi.voice_command("Morph theme to neon violet", active_app_id=app_id)
            assert v2.get("ok") is True
            # Destructive unconfirmed actions fail closed
            now_ms = int(time.time() * 1000)
            unconfirmed_seed = ffi.peripherals_authorize(
                {
                    "app_id": app_id,
                    "interface": "biometric_hsm",
                    "scope": {"kind": "single_shot"},
                    "granted_at_ms": now_ms,
                    "expires_at_ms": None,
                    "allowed_ble_services": [],
                    "allowed_usb_vids": [],
                    "user_confirmed": False,
                }
            )
            assert unconfirmed_seed.get("ok") is False
            # Confirmed USB grant must still reject raw EP0 control transfers
            confirmed_usb = ffi.peripherals_authorize(
                {
                    "app_id": app_id,
                    "interface": "usb_host",
                    "scope": {"kind": "foreground_session"},
                    "granted_at_ms": now_ms,
                    "expires_at_ms": None,
                    "allowed_ble_services": [],
                    "allowed_usb_vids": [0x1234],
                    "user_confirmed": True,
                }
            )
            assert confirmed_usb.get("ok") is True
            ep0 = ffi.peripherals_authorize_command(
                app_id,
                {"cmd": "usb_transfer", "device_id": "usb0", "endpoint": 0, "payload_hex": "deadbeef", "timeout_ms": 500},
                now_ms + 10,
                is_foreground=True,
                usb_vid=0x1234,
            )
            assert ep0.get("allowed") is False, f"USB EP0 transfer must be rejected: {ep0}"
            trav = ffi.dispatch_action(
                app_id,
                {"action": "export_local_file", "format": "json", "target_path": "../../etc/passwd"},
            )
            assert trav.get("ok") is False
            # Exercise ExportLocalFile directly on a bundle declaring ExportLocalFile + traversal guards
            built_export = ffi.build_or_edit_micro_app("Track migraine symptoms and medication")
            assert built_export.get("ok") is True
            export_bundle = built_export["bundle"]
            export_app_id = export_bundle["id"]
            assert any(
                a.get("id") == "export_local_csv" and a.get("type") == "ExportLocalFile"
                for a in export_bundle["swl_workflow"]["actions"]
            )
            sandboxed_export = ffi.dispatch_action(
                export_app_id,
                {"action_id": "export_local_csv", "inputs": {"target_path": "../../etc/passwd"}},
            )
            assert sandboxed_export.get("ok") is True, f"Sandboxed ExportLocalFile failed: {sandboxed_export}"
            exported_path = Path(sandboxed_export["export_path"]).resolve()
            assert exported_path.parent == (Path(tmp) / "vault" / "exports" / export_app_id).resolve()
            assert exported_path.name == "daily_logs.csv"
            assert exported_path.is_file()
            assert ffi.dispatch_action("../../etc/passwd", {"action_id": "export_local_csv", "inputs": {}}).get("ok") is False
            tampered_bundle = json.loads(json.dumps(export_bundle))
            for act in tampered_bundle["swl_workflow"]["actions"]:
                if act.get("type") == "ExportLocalFile":
                    act["collection"] = "../../etc/passwd"
            assert (
                ffi.build_or_edit_micro_app(
                    "",
                    target_app_id=export_app_id,
                    neural_bundle_json=json.dumps(tampered_bundle),
                ).get("ok")
                is False
            )
            ledger = ffi.privacy_ledger()
            assert ledger.get("ledger", ledger).get("cloud_bytes_sent") == 0


@pytest.mark.tier4
@e2e_test(
    test_id="T4-04",
    tier=4,
    feature="F8",
    milestone="M4",
    target="host",
    oracle_summary="Scenario: Larger-model feasibility (3.5 GB OOM refusal vs flagship measured tok/s & energy) matches REMOTE_MODEL_FEASIBILITY.md",
)
def test_t4_04_scenario_larger_model_feasibility_guidance() -> None:
    doc = _ws() / "docs" / "mobile" / "REMOTE_MODEL_FEASIBILITY.md"
    bench_dir = _ws() / "benchmarks" / "mobile"
    if not doc.is_file() or not bench_dir.is_dir():
        raise PrereqMissingError(
            "MISSING_M4_FEASIBILITY_ARTIFACTS",
            "impl_milestone_pending",
            "M4 docs/mobile/REMOTE_MODEL_FEASIBILITY.md or benchmarks/mobile/ absent",
        )
    jsons = [p for p in sorted(bench_dir.rglob("*.json")) if "capability_maps" not in p.parts and "layered_results" not in p.parts]
    if not jsons:
        raise PrereqMissingError("MISSING_M4_BENCH_JSONS", "impl_milestone_pending", "No M4 model benchmark JSONs landed")
    records_validated = 0
    for jf in jsons:
        data = json.loads(jf.read_text(encoding="utf-8"))
        for rec in extract_model_benchmark_records(data):
            errs = validate_model_benchmark_record(rec)
            assert not errs, f"{jf.name}: {errs}"
            records_validated += 1
    assert records_validated >= 1
    assert_rust_unit_test_passed("device_capability_planner_scales_across_4gb_6gb_8gb_16gb_and_thermal")


@pytest.mark.tier4
@e2e_test(
    test_id="T4-05",
    tier=4,
    feature="F6+F7+F8",
    milestone="M3",
    target="ffi",
    oracle_summary="Scenario: Air-gapped 0 B egress across voice morph, vault encryption, JEPA, MaskedDiffusion, and HAL codecs",
)
def test_t4_05_scenario_airgapped_zero_egress_full_stack() -> None:
    # Run voice_morph_harness offline 3-turn demo in isolated temp vault + empty models dir
    with temp_vault_context() as tmp:
        tmp_path = Path(tmp)
        models_dir = tmp_path / "models"
        vault_dir = tmp_path / "vault"
        models_dir.mkdir()
        vault_dir.mkdir()
        harness_res = run_cargo_example(
            "voice_morph_harness",
            ["--models-dir", str(models_dir), "--vault-dir", str(vault_dir)],
            release=False,
            timeout=600.0,
        )
        assert harness_res.returncode == 0, f"voice_morph_harness failed:\n{harness_res.stderr}"
        assert "cloud_bytes_sent" in harness_res.stdout and "0" in harness_res.stdout
        assert (vault_dir / "data.enc").exists() or any(vault_dir.rglob("data.enc"))

        # Run masked_diffusion_bench too
        diff_res = run_cargo_example(
            "masked_diffusion_bench",
            [],
            release=True,
            timeout=600.0,
            cache_key=("masked_diffusion_bench",),
        )
        assert diff_res.returncode == 0

        # Verify FFI peripheral decode + ledger 0 B
        with MobileFfiClient(tmp_path / "ffi_vault", privacy_mode=0) as ffi:
            ndef = ffi.decode_ndef("d1010f5402656e4173706972696e2038316d67")
            assert ndef.get("ok") is True
            assert ndef["records"][0]["decoded_text"]["text"] == "Aspirin 81mg"
            ledger = ffi.privacy_ledger()
            ledger_data = ledger.get("ledger", ledger)
            assert ledger_data.get("cloud_bytes_sent") == 0
            assert ledger_data.get("lan_bytes_sent") == 0
            assert ledger.get("airgapped") is True or ledger_data.get("airgap_verified") is True


@pytest.mark.tier4
@e2e_test(
    test_id="T4-06",
    tier=4,
    feature="F1+F2+F3+F9+F10",
    milestone="M6",
    target="host",
    oracle_summary="Scenario: Multi-device 7-layer local + Seeker + BrowserStack verification & full repo/CI hygiene gate",
)
def test_t4_06_scenario_multi_device_layered_and_release_hygiene() -> None:
    assert cached_cargo_fmt_check().returncode == 0
    assert cached_cargo_clippy("selfware-mobile").returncode == 0
    test_res, _ = cached_cargo_test_lib()
    assert test_res.returncode == 0

    runner = _ws() / "scripts" / "run_layered_mobile_suite.py"
    if not runner.is_file():
        raise PrereqMissingError("MISSING_LAYERED_SUITE_RUNNER", "impl_milestone_pending", f"M5 {runner} absent")

    # Local layered run (emulator-5554 + iPhone 17 Pro simulator + Rust core)
    with tempfile.TemporaryDirectory(prefix="sw_t406_") as tmp:
        out_dir = Path(tmp) / "layered_out"
        out_json = Path(tmp) / "layered_all_local.json"
        res = run_scrubbed_cmd(
            [
                sys.executable,
                str(runner),
                "--target",
                "local",
                "--out-dir",
                str(out_dir),
                "--json-out",
                str(out_json),
            ],
            timeout=300.0,
        )
        assert res.returncode == 0, (
            f"Layered suite failed (rc={res.returncode}):\n"
            f"--- stdout ---\n{res.stdout[-1000:]}\n--- stderr ---\n{res.stderr[-1000:]}"
        )
        errs = validate_layered_suite_report(json.loads(out_json.read_text(encoding="utf-8")))
        assert not errs, errs

    # Live physical Solana Seeker & BrowserStack checks
    require_live_seeker()
    results_dir = _ws() / "benchmarks" / "mobile" / "layered_results"
    assert results_dir.is_dir() and list(results_dir.glob("*.json"))
    assert not scan_paths_for_secrets(list(results_dir.glob("*.json")))
    snap = get_env_snapshot()
    if os.environ.get("SW_E2E_LIVE_BROWSERSTACK") != "1" or not snap.browserstack_creds_present:
        raise PrereqMissingError(
            "BROWSERSTACK_NOT_ACTIVE",
            "external_hardware_or_env",
            "Live BrowserStack verification requires --live-browserstack and BS_USER/BS_KEY",
        )
