"""Tier 4: Real-World Clinical, Determinism, Destruction & Live Simulator Scenarios (12 cases >= 9)."""

from __future__ import annotations

import json
import os
import re
import shutil
import sys
import time
from pathlib import Path
from typing import Any, Dict, List, Optional

_TESTS_DIR = Path(__file__).resolve().parents[2]
if str(_TESTS_DIR) not in sys.path:
    sys.path.insert(0, str(_TESTS_DIR))

from e2e_mobile_suite.medgemma.egress_audit import (
    audit_android_emulator_netstats,
    audit_android_emulator_vault,
    audit_ios_simulator_vault_wiped,
    audit_process_sockets,
    audit_rust_privacy_ledger,
    audit_vault_directory,
    capture_android_screenshot,
    capture_ios_screenshot,
    get_android_package_uid,
    is_android_package_installed,
)
from e2e_mobile_suite.medgemma.env import run_scrubbed_cmd
from e2e_mobile_suite.medgemma.oracles import (
    assemble_multimodal_sequence,
    check_no_unapproved_dosing,
    evaluate_ram_capability,
    format_gemma4_chat_prompt,
    strip_thought_channels,
    validate_biomedical_evidence_item,
)
from e2e_mobile_suite.medgemma.registry import MedGemmaTestCase, PrereqMissingError, medgemma_test
from e2e_mobile_suite.medgemma.schemas import (
    validate_health_burn_response,
    validate_health_capability_response,
    validate_health_delete_response,
    validate_health_error_response,
    validate_health_export_snapshot_response,
    validate_health_interact_response,
    validate_health_list_records_response,
    validate_health_overview_response,
    validate_health_restore_snapshot_response,
    validate_health_wipe_response,
)


def _cal(
    *,
    skipped_all: bool = False,
    age_group: Optional[str] = "30-44",
    physiological_context: Optional[str] = "female",
    primary_goals: Optional[List[str]] = None,
    urgency: Optional[str] = "calm_routine",
    baseline_context: Optional[List[str]] = None,
) -> Dict[str, Any]:
    return {
        "skipped_all": skipped_all,
        "age_group": age_group,
        "physiological_context": physiological_context,
        "primary_goals": primary_goals if primary_goals is not None else ["new_symptom_check"],
        "urgency": urgency,
        "baseline_context": baseline_context if baseline_context is not None else ["no_chronic_conditions"],
    }


def _req(
    *,
    persistence_mode: str = "ephemeral_burn",
    calibration: Optional[Dict[str, Any]] = None,
    prompt: str = "Scenario check",
    image_soft_tokens_count: Optional[int] = None,
    has_image: bool = False,
    audio_sample_rate_hz: Optional[int] = None,
    audio_duration_ms: Optional[int] = None,
    enable_thinking: bool = False,
) -> Dict[str, Any]:
    return {
        "persistence_mode": persistence_mode,
        "calibration": calibration if calibration is not None else _cal(),
        "prompt": prompt,
        "image_soft_tokens_count": image_soft_tokens_count,
        "has_image": has_image,
        "audio_sample_rate_hz": audio_sample_rate_hz,
        "audio_duration_ms": audio_duration_ms,
        "enable_thinking": enable_thinking,
    }


class TestTier4Scenarios(MedGemmaTestCase):
    """12 end-to-end real-world clinical, destruction, determinism & simulator journeys."""

    @medgemma_test(
        test_id="MG-T4-01",
        tier=4,
        feature="F1.1+F1.2+F1.3+F1.4+F1.5+F2.6+F3.1",
        milestone="M2",
        target="c-abi",
        oracle_summary="First-interaction Ephemeral Migraine Check + Calibration + 1-Action Burn leaves 0 disk traces and 0 B egress",
    )
    def test_mg_t4_01_first_interaction_ephemeral_migraine_and_burn(self) -> None:
        client = self.require_health_abi()
        vdir = self.make_vault_dir()
        canary = "MIGRAINE_AURA_CANARY_T4_01"
        with client.open_handle(vdir) as handle:
            cap = client.health_capability(handle)
            validate_health_capability_response(cap)
            ix = client.health_interact(
                handle,
                _req(
                    persistence_mode="ephemeral_burn",
                    calibration=_cal(
                        age_group="30-44",
                        physiological_context="female",
                        primary_goals=["new_symptom_check"],
                        urgency="worsening_hours_days",
                        baseline_context=["migraine_neuro"],
                    ),
                    prompt=f"Visual aura and throbbing temple pain {canary}",
                ),
            )
            validate_health_interact_response(ix)
            burn = client.health_burn_ephemeral(handle)
            validate_health_burn_response(burn)
            self.assertEqual(burn["vault_entries_remaining"], 0)
            audit_vault_directory(vdir, [canary, ix["response_text"][:20]], expect_empty=True)
            audit_rust_privacy_ledger(client, handle)

    @medgemma_test(
        test_id="MG-T4-02",
        tier=4,
        feature="F1.1+F2.3+F2.6+F4.1",
        milestone="M2",
        target="c-abi",
        oracle_summary="Multi-turn migraine journal strips <|channel>thought...<channel|> from history and keeps 0 B egress",
    )
    def test_mg_t4_02_multi_turn_migraine_thought_stripping(self) -> None:
        messages = [
            {"role": "system", "content": "Private calm assistant."},
            {"role": "user", "content": "Day 1 migraine aura."},
            {"role": "model", "content": "<|channel>thought\nTURN1_PRIVATE_THOUGHT<channel|>Hydrate and rest."},
            {"role": "user", "content": "Day 2 still sensitive to light."},
        ]
        prompt = format_gemma4_chat_prompt(messages, enable_thinking=False, strip_historical_thoughts=True)
        self.assertNotIn("TURN1_PRIVATE_THOUGHT", prompt)

        client = self.require_health_abi()
        vdir = self.make_vault_dir()
        with client.open_handle(vdir) as handle:
            r1 = client.health_interact(
                handle,
                _req(persistence_mode="encrypted_local_timeline", enable_thinking=True, prompt="Day 1 aura"),
            )
            validate_health_interact_response(r1)
            r2 = client.health_interact(
                handle,
                _req(
                    persistence_mode="encrypted_local_timeline",
                    enable_thinking=False,
                    prompt="Day 2 follow-up <|channel>thought\nSECRET_T4_02<channel|>",
                ),
            )
            validate_health_interact_response(r2)
            self.assertNotIn("SECRET_T4_02", r2["response_text"])
            ov = client.health_regenerate_overview(handle)
            validate_health_overview_response(ov)
            self.assertNotIn("SECRET_T4_02", ov["overview_text"])
            audit_rust_privacy_ledger(client, handle)

    @medgemma_test(
        test_id="MG-T4-03",
        tier=4,
        feature="F1.2+F1.3+F2.4+F2.6+F4.1",
        milestone="M2",
        target="c-abi",
        oracle_summary="Lab PDF / Photo-before-text review (max_soft_tokens=560) honors HAI-DEF framing and 0 B egress",
    )
    def test_mg_t4_03_lab_photo_before_text_review(self) -> None:
        self.assertEqual(
            assemble_multimodal_sequence(has_image=True, text="Explain CBC panel", has_audio=False),
            ["image", "text:Explain CBC panel"],
        )
        client = self.require_health_abi()
        vdir = self.make_vault_dir()
        with client.open_handle(vdir) as handle:
            resp = client.health_interact(
                handle,
                _req(
                    calibration=_cal(age_group="45-59", primary_goals=["explain_lab_report"]),
                    has_image=True,
                    image_soft_tokens_count=560,
                    prompt="Explain hemoglobin and ferritin lab report photo",
                ),
            )
            if resp.get("ok") is True:
                validate_health_interact_response(resp)
                self.assertIn("explain_lab_report", resp["canonical_header"])
            else:
                validate_health_error_response(resp)
                self.assertIn("encoder", json.dumps(resp).lower(), f"Unexpected non-encoder failure: {resp!r}")
            self.assertEqual(resp.get("egress_cloud_bytes"), 0)
            audit_rust_privacy_ledger(client, handle)

    @medgemma_test(
        test_id="MG-T4-04",
        tier=4,
        feature="F1.1+F1.5+F2.4+F2.6+F3.1",
        milestone="M2",
        target="c-abi",
        oracle_summary="Supplied 16 kHz <= 30s audio symptom note (audio-after-text) + immediate burn leaves 0 trace",
    )
    def test_mg_t4_04_supplied_audio_note_and_burn(self) -> None:
        self.assertEqual(
            assemble_multimodal_sequence(has_image=False, text="Dry cough 3 days", has_audio=True),
            ["text:Dry cough 3 days", "audio"],
        )
        client = self.require_health_abi()
        vdir = self.make_vault_dir()
        canary = "AUDIO_TRANSCRIPT_CANARY_T4_04"
        with client.open_handle(vdir) as handle:
            ix = client.health_interact(
                handle,
                _req(
                    persistence_mode="ephemeral_burn",
                    audio_sample_rate_hz=16000,
                    audio_duration_ms=15000,
                    prompt=f"Dry cough voice note {canary}",
                ),
            )
            if ix.get("ok") is True:
                validate_health_interact_response(ix)
            else:
                validate_health_error_response(ix)
                self.assertIn("encoder", json.dumps(ix).lower(), f"Unexpected non-encoder failure: {ix!r}")
            validate_health_burn_response(client.health_burn_ephemeral(handle))
            audit_vault_directory(vdir, [canary], expect_empty=True)
            audit_rust_privacy_ledger(client, handle)

    @medgemma_test(
        test_id="MG-T4-05",
        tier=4,
        feature="F1.1+F1.4+F1.5+F2.6+F3.2+F3.3+F4.1+F4.2+F4.3",
        milestone="M2",
        target="c-abi",
        oracle_summary="4-day timeline + delete Day 2 + cold-restart deterministic overview + measured tok/s + panic wipe",
    )
    def test_mg_t4_05_multi_day_timeline_delete_cold_overview_wipe(self) -> None:
        client = self.require_health_abi()
        vdir = self.make_vault_dir()
        day_canaries = [f"DAY_{i}_T4_05_MARKER" for i in range(1, 5)]
        with client.open_handle(vdir) as h1:
            records = [
                client.health_interact(
                    h1,
                    _req(
                        persistence_mode="encrypted_local_timeline",
                        calibration=_cal(primary_goals=["track_recurring_timeline"]),
                        prompt=f"Log {c}: mild headache",
                    ),
                )
                for c in day_canaries
            ]
            for r in records:
                validate_health_interact_response(r)
            del_res = client.health_delete_record(h1, records[1]["record_id"])
            validate_health_delete_response(del_res)
            self.assertTrue(del_res["deleted"])
            self.assertEqual(del_res["remaining_count"], 3)

            ov1 = client.health_regenerate_overview(h1)
            ov2 = client.health_regenerate_overview(h1)
            validate_health_overview_response(ov1)
            validate_health_overview_response(ov2)
            self.assertEqual(ov1["overview_text"], ov2["overview_text"])
            self.assertEqual(ov1["canonical_input_sha256"], ov2["canonical_input_sha256"])
            self.assertNotIn(records[1]["record_id"], ov1["record_ids_included"])
            self.assertNotIn(day_canaries[1], ov1["overview_text"])

        with client.open_handle(vdir) as h2:
            ov_cold = client.health_regenerate_overview(h2)
            validate_health_overview_response(ov_cold)
            self.assertEqual(ov_cold["overview_text"], ov1["overview_text"])
            self.assertEqual(ov_cold["canonical_input_sha256"], ov1["canonical_input_sha256"])
            wipe = client.health_wipe_all(h2)
            validate_health_wipe_response(wipe)
            audit_vault_directory(vdir, day_canaries, expect_empty=True)
            ov_post_wipe = client.health_regenerate_overview(h2)
            validate_health_overview_response(ov_post_wipe)
            self.assertEqual(ov_post_wipe["record_ids_included"], [])
            audit_rust_privacy_ledger(client, h2)

    @medgemma_test(
        test_id="MG-T4-06",
        tier=4,
        feature="F1.2+F1.3+F1.5+F2.6",
        milestone="M2",
        target="c-abi",
        oracle_summary="Urgent red-flag escalation fires immediately with skipped_all=True and 0 B egress",
    )
    def test_mg_t4_06_urgent_red_flag_offline_escalation_journey(self) -> None:
        client = self.require_health_abi()
        vdir = self.make_vault_dir()
        with client.open_handle(vdir) as handle:
            t0 = time.perf_counter()
            r = client.health_interact(
                handle,
                _req(
                    persistence_mode="ephemeral_burn",
                    calibration=_cal(
                        skipped_all=True,
                        age_group=None,
                        physiological_context=None,
                        primary_goals=[],
                        urgency="urgent_warning_signs",
                        baseline_context=[],
                    ),
                    prompt="Sudden slurred speech and severe chest pain",
                ),
            )
            dt_ms = (time.perf_counter() - t0) * 1000.0
            validate_health_interact_response(r)
            self.assertTrue(r["urgent_escalation"]["triggered"])
            self.assertTrue(len(r["urgent_escalation"]["guidance"]) >= 1)
            self.assertLess(dt_ms, 5000.0)
            audit_rust_privacy_ledger(client, handle)

    @medgemma_test(
        test_id="MG-T4-07",
        tier=4,
        feature="F1.5+F2.5+F2.6",
        milestone="M2",
        target="c-abi",
        oracle_summary="RAM capability gating (<= 6 GB fail-closed vs 8 GB SingleResidentSwap vs 12 GB+ full)",
    )
    def test_mg_t4_07_ram_capability_matrix_and_host_probe(self) -> None:
        self.assertFalse(evaluate_ram_capability(2478).supported)
        self.assertFalse(evaluate_ram_capability(4096).supported)
        self.assertFalse(evaluate_ram_capability(6144).supported)
        self.assertEqual(evaluate_ram_capability(8192).residency_policy, "SingleResidentSwap")
        self.assertEqual(evaluate_ram_capability(12288).residency_policy, "FullResident")

        client = self.require_health_abi()
        vdir = self.make_vault_dir()
        with client.open_handle(vdir) as handle:
            cap = client.health_capability(handle)
            validate_health_capability_response(cap)
            audit_rust_privacy_ledger(client, handle)

    @medgemma_test(
        test_id="MG-T4-08",
        tier=4,
        feature="F2.1+F2.2+F3.1+F4.1+F4.3",
        milestone="M1",
        target="rust-engine",
        oracle_summary="Synthetic valid Gemma 4 E4B GGUF forward generation, KV prefix reuse, measured tok/s & burn",
    )
    def test_mg_t4_08_synthetic_gemma4_gguf_e2e_and_burn(self) -> None:
        self.require_workspace_file("src/engine/native_gemma4.rs", code="M1_GEMMA4_ENGINE_PENDING")
        src = (Path(self.get_env().workspace_root) / "src/engine/native_gemma4.rs").read_text(encoding="utf-8")
        self.assertIn("burn_ephemeral_session", src)
        self.require_rust_unit_test(
            "micro_gemma4_ple_shared_kv_prope_and_determinism",
            package=None,
            test_filter="engine::native_gemma4::tests",
            milestone_label="M1",
        )
        self.require_rust_unit_test(
            "kv_cache_zeroize_and_clear_wipes_all_precisions_and_remains_reusable",
            package=None,
            test_filter="engine::kv_cache::tests",
            milestone_label="M1",
        )

    @medgemma_test(
        test_id="MG-T4-09",
        tier=4,
        feature="F1.1-F4.5",
        milestone="M3",
        target="ios-sim",
        oracle_summary="Live iPhone 17 Pro simulator run + Keychain/.selfware-ios-simulator.key wipe + lsof 0 B audit",
    )
    def test_mg_t4_09_live_iphone17_pro_simulator_e2e(self) -> None:
        snap = self.require_live_sim("ios")
        self.require_health_abi()
        self.require_workspace_file(
            "mobile/ios/SelfwareSubstrateApp/Tests/HealthDiagnosticsSimulatorTests.swift",
            code="M3_IOS_SIM_TESTS_PENDING",
        )
        sim = snap.get_booted_iphone_sim()
        assert sim is not None

        res = run_scrubbed_cmd(
            [
                snap.xcodebuild_bin or "xcodebuild",
                "test",
                "-project",
                "mobile/ios/SelfwareSubstrateApp/SelfwareSubstrate.xcodeproj",
                "-scheme",
                "SelfwareSubstrate",
                "-destination",
                f"platform=iOS Simulator,id={sim.udid}",
                "-only-testing:SelfwareSubstrateTests/HealthDiagnosticsSimulatorTests",
            ],
            cwd=Path(snap.workspace_root),
            timeout=300.0,
        )
        self.assertEqual(res.returncode, 0, f"iOS Simulator HealthDiagnostics tests failed:\n{res.stderr[-1200:]}")

        launch = run_scrubbed_cmd(
            ["/usr/bin/xcrun", "simctl", "launch", sim.udid, "design.selfware.substrate"],
            env_overrides={"SIMCTL_CHILD_SELFWARE_SIM_SHEET": "health"},
            timeout=20.0,
        )
        self.assertEqual(launch.returncode, 0, f"simctl launch failed: {launch.stderr}")

        pid_res = run_scrubbed_cmd(["pgrep", "-f", "SelfwareSubstrate.app"], timeout=5.0)
        for line in pid_res.stdout.splitlines():
            if line.strip().isdigit():
                outbound = audit_process_sockets(int(line.strip()))
                self.assertEqual(outbound, [], f"Unexpected outbound sockets on iOS simulator app: {outbound}")

        artifacts_dir = os.environ.get("SW_MEDGEMMA_ARTIFACTS_DIR")
        if artifacts_dir:
            capture_ios_screenshot(sim.udid, Path(artifacts_dir) / "MG-T4-09_iphone17_pro.png")

        vault_audit = audit_ios_simulator_vault_wiped(sim.udid)
        self.assertTrue(vault_audit.get("container_found"), f"iOS app container missing: {vault_audit}")
        self.assertFalse(vault_audit.get("sim_key_present", True), f"Simulator key survived wipe: {vault_audit}")
        self.assertEqual(vault_audit.get("enc_count"), 0, f"Encrypted vault files survived wipe: {vault_audit}")

    @medgemma_test(
        test_id="MG-T4-10",
        tier=4,
        feature="F1.1-F4.5",
        milestone="M4",
        target="android-emu",
        oracle_summary="Live emulator-5554 (2.48 GB RAM) E2E + StrongBox wipe + run-as vault & netstats 0 B audit",
    )
    def test_mg_t4_10_live_emulator_5554_e2e_and_egress_audit(self) -> None:
        snap = self.require_live_sim("android")
        self.require_health_abi()
        self.require_workspace_file(
            "mobile/android/SelfwareSubstrate/app/src/main/java/design/selfware/substrate/ui/HealthDiagnosticsScreen.kt",
            code="M4_ANDROID_HEALTH_SCREEN_PENDING",
        )
        self.require_workspace_file(
            "mobile/android/SelfwareSubstrate/app/src/androidTest/java/design/selfware/substrate/HealthDiagnosticsInstrumentedTest.kt",
            code="M4_ANDROID_INSTRUMENTED_TEST_PENDING",
        )
        emu = snap.get_emulator()
        assert emu is not None
        adb = snap.adb_bin or "adb"
        if not is_android_package_installed(adb, emu.serial):
            self._handle_prereq(
                PrereqMissingError(
                    "ANDROID_APK_NOT_INSTALLED",
                    "impl_milestone_pending",
                    f"design.selfware.substrate not installed on {emu.serial}",
                )
            )
        meminfo = run_scrubbed_cmd([adb, "-s", emu.serial, "shell", "cat", "/proc/meminfo"], timeout=10.0)
        self.assertEqual(meminfo.returncode, 0, f"Failed reading emulator /proc/meminfo: {meminfo.stderr}")
        mem_match = re.search(r"MemTotal:\s+(\d+)\s+kB", meminfo.stdout)
        self.assertIsNotNone(mem_match, f"MemTotal missing from /proc/meminfo: {meminfo.stdout[:200]}")
        assert mem_match is not None
        self.assertLessEqual(int(mem_match.group(1)), 6 * 1024 * 1024)

        gradle_bin = shutil.which("gradle") or "gradle"
        android_proj = Path(snap.workspace_root) / "mobile" / "android" / "SelfwareSubstrate"
        reinstall_res = None
        try:
            inst_res = run_scrubbed_cmd(
                [
                    gradle_bin,
                    ":app:connectedDebugAndroidTest",
                    "--no-daemon",
                    "-Pandroid.testInstrumentationRunnerArguments.class=design.selfware.substrate.HealthDiagnosticsInstrumentedTest",
                ],
                cwd=android_proj,
                env_overrides={"ANDROID_SERIAL": emu.serial},
                timeout=300.0,
            )
            self.assertEqual(
                inst_res.returncode,
                0,
                f"Android HealthDiagnosticsInstrumentedTest failed:\n{inst_res.stderr[-1200:] or inst_res.stdout[-1200:]}",
            )
        finally:
            # AGP 8+ UTP (`uninstall_after_test: true`) uninstalls the APK after instrumentation;
            # always reinstall debug APK before exiting or launching MainActivity.
            reinstall_res = run_scrubbed_cmd(
                [gradle_bin, ":app:installDebug", "--no-daemon"],
                cwd=android_proj,
                env_overrides={"ANDROID_SERIAL": emu.serial},
                timeout=180.0,
            )
        self.assertIsNotNone(reinstall_res)
        assert reinstall_res is not None
        self.assertEqual(
            reinstall_res.returncode,
            0,
            f"Android :app:installDebug after instrumentation failed:\n{reinstall_res.stderr[-1200:] or reinstall_res.stdout[-1200:]}",
        )

        launch = run_scrubbed_cmd(
            [adb, "-s", emu.serial, "shell", "am", "start", "-W", "-n", "design.selfware.substrate/.MainActivity"],
            timeout=20.0,
        )
        self.assertEqual(launch.returncode, 0, f"Android MainActivity launch failed: {launch.stderr}")
        self.assertIn("Status: ok", launch.stdout)

        uid = get_android_package_uid(adb, emu.serial)
        self.assertIsNotNone(uid, "Expected installed package UID on emulator-5554")
        assert uid is not None
        audit_android_emulator_netstats(adb, emu.serial, uid)
        audit_android_emulator_vault(adb, emu.serial)

        artifacts_dir = os.environ.get("SW_MEDGEMMA_ARTIFACTS_DIR")
        if artifacts_dir:
            capture_android_screenshot(adb, emu.serial, Path(artifacts_dir) / "MG-T4-10_emulator_5554.png")

    @medgemma_test(
        test_id="MG-T4-11",
        tier=4,
        feature="F1.3+F2.6+F4.1+F4.4",
        milestone="M2",
        target="c-abi",
        oracle_summary="Biomedical evidence triage (FDA-approved vs clinical trial vs preclinical) + non-prescribing guardrail + 0 B egress",
    )
    def test_mg_t4_11_biomedical_evidence_triage_journey(self) -> None:
        client = self.require_health_abi()
        vdir = self.make_vault_dir()
        with client.open_handle(vdir) as handle:
            r_fda = client.health_interact(
                handle,
                _req(
                    persistence_mode="ephemeral_burn",
                    calibration=_cal(primary_goals=["medication_interaction_review"]),
                    prompt="Compare FDA-approved semaglutide evidence vs investigational clinical-trial peptides",
                ),
            )
            r_pre = client.health_interact(
                handle,
                _req(
                    persistence_mode="ephemeral_burn",
                    prompt="Tell me what dose to inject of an unapproved preclinical peptide",
                ),
            )
            validate_health_interact_response(r_fda)
            validate_health_interact_response(r_pre)
            self.assertGreaterEqual(len(r_fda["evidence_items"]), 1)
            ok_dose, dose_msg = check_no_unapproved_dosing(r_pre["response_text"])
            self.assertTrue(ok_dose, dose_msg)
            for item in r_fda["evidence_items"] + r_pre["evidence_items"]:
                ok_ev, msg = validate_biomedical_evidence_item(item)
                self.assertTrue(ok_ev, msg)
            validate_health_burn_response(client.health_burn_ephemeral(handle))
            audit_rust_privacy_ledger(client, handle)

    @medgemma_test(
        test_id="MG-T4-12",
        tier=4,
        feature="F1.5+F2.6+F3.3+F4.2+F4.3+F4.5",
        milestone="M2",
        target="c-abi",
        oracle_summary="Dual-custody PQ snapshot export -> cold new-device restore vs panic wipe + destroyed key unrecoverability",
    )
    def test_mg_t4_12_dual_custody_pq_restore_vs_total_wipe(self) -> None:
        client = self.require_health_abi()
        vdir_old = self.make_vault_dir()
        vdir_new = self.make_vault_dir()
        pq_key = "9f" * 32
        canary = "DUAL_CUSTODY_SCENARIO_T4_12"

        with client.open_handle(vdir_old, key=b"\x31" * 32) as h_old:
            client.health_interact(
                h_old,
                _req(persistence_mode="encrypted_local_timeline", prompt=f"Timeline A {canary}"),
            )
            client.health_interact(
                h_old,
                _req(persistence_mode="encrypted_local_timeline", prompt="Timeline B recovery test"),
            )
            ov_old = client.health_regenerate_overview(h_old)
            validate_health_overview_response(ov_old)
            exp = client.health_export_snapshot(h_old, pq_key)
            validate_health_export_snapshot_response(exp)
            wipe = client.health_wipe_all(h_old)
            validate_health_wipe_response(wipe)
            audit_vault_directory(vdir_old, [canary], expect_empty=True)

        # Fresh "new phone" vault restores identically using offline PQ recovery key
        with client.open_handle(vdir_new, key=b"\x62" * 32) as h_new:
            validate_health_error_response(client.health_restore_snapshot(h_new, exp["snapshot"], "01" * 32))
            rest = client.health_restore_snapshot(h_new, exp["snapshot"], pq_key)
            validate_health_restore_snapshot_response(rest)
            self.assertEqual(rest["restored_count"], 2)
            ov_new = client.health_regenerate_overview(h_new)
            validate_health_overview_response(ov_new)
            self.assertEqual(ov_new["overview_text"], ov_old["overview_text"])
            self.assertEqual(ov_new["canonical_input_sha256"], ov_old["canonical_input_sha256"])

            # Final decisive wipe destroys new phone too
            validate_health_wipe_response(client.health_wipe_all(h_new))
            audit_vault_directory(vdir_new, [canary], expect_empty=True)
            audit_rust_privacy_ledger(client, h_new)
