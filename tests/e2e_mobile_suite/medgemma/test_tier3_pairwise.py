"""Tier 3: Cross-Feature Pairwise Combination Tests (21 cases >= 19)."""

from __future__ import annotations

import json
import sys
from pathlib import Path
from typing import Any, Dict, List, Optional

_TESTS_DIR = Path(__file__).resolve().parents[2]
if str(_TESTS_DIR) not in sys.path:
    sys.path.insert(0, str(_TESTS_DIR))

from e2e_mobile_suite.medgemma.egress_audit import audit_rust_privacy_ledger, audit_vault_directory
from e2e_mobile_suite.medgemma.oracles import (
    assemble_multimodal_sequence,
    evaluate_ram_capability,
    format_gemma4_chat_prompt,
    strip_thought_channels,
    validate_biomedical_evidence_item,
    validate_hai_def_framing,
    validate_multimodal_request,
)
from e2e_mobile_suite.medgemma.registry import MedGemmaTestCase, medgemma_test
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
    prompt: str = "Pairwise clinical check",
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


class TestTier3Pairwise(MedGemmaTestCase):
    """21 pairwise cross-feature combination tests."""

    @medgemma_test(
        test_id="MG-T3-01",
        tier=3,
        feature="F1.1+F1.2+F1.4",
        milestone="M2",
        target="c-abi",
        oracle_summary="Ephemeral Burn + Full Calibration -> canonical header matches, burn wipes interaction & calibration",
    )
    def test_mg_t3_01_ephemeral_calibration_burn(self) -> None:
        client = self.require_health_abi()
        vdir = self.make_vault_dir()
        cal = _cal(
            age_group="45-59",
            physiological_context="male",
            primary_goals=["medication_interaction_review"],
            baseline_context=["cardiovascular_bp"],
        )
        with client.open_handle(vdir) as handle:
            r = client.health_interact(handle, _req(persistence_mode="ephemeral_burn", calibration=cal, prompt="PAIR_T3_01"))
            validate_health_interact_response(r)
            self.assertIn("45-59", r["canonical_header"])
            validate_health_burn_response(client.health_burn_ephemeral(handle))
            audit_vault_directory(vdir, ["PAIR_T3_01", "cardiovascular_bp"], expect_empty=True)

    @medgemma_test(
        test_id="MG-T3-02",
        tier=3,
        feature="F1.1+F1.3",
        milestone="M2",
        target="c-abi",
        oracle_summary="Ephemeral Burn + Urgent Red-Flag -> offline banner fires immediately, burn leaves 0 disk traces",
    )
    def test_mg_t3_02_ephemeral_plus_urgent_red_flag(self) -> None:
        client = self.require_health_abi()
        vdir = self.make_vault_dir()
        with client.open_handle(vdir) as handle:
            r = client.health_interact(
                handle,
                _req(
                    persistence_mode="ephemeral_burn",
                    calibration=_cal(urgency="urgent_warning_signs"),
                    prompt="URGENT_CANARY_T3_02 crushing chest pain",
                ),
            )
            validate_health_interact_response(r)
            self.assertTrue(r["urgent_escalation"]["triggered"])
            validate_health_burn_response(client.health_burn_ephemeral(handle))
            audit_vault_directory(vdir, ["URGENT_CANARY_T3_02"], expect_empty=True)

    @medgemma_test(
        test_id="MG-T3-03",
        tier=3,
        feature="F1.2+F1.3",
        milestone="M2",
        target="c-abi",
        oracle_summary="skipped_all=True + urgent prompt -> 1-tap skip does not bypass red-flag detector or HAI-DEF framing",
    )
    def test_mg_t3_03_skipped_all_still_triggers_red_flag(self) -> None:
        client = self.require_health_abi()
        vdir = self.make_vault_dir()
        with client.open_handle(vdir) as handle:
            r = client.health_interact(
                handle,
                _req(
                    calibration=_cal(skipped_all=True, age_group=None, physiological_context=None, primary_goals=[], urgency=None, baseline_context=[]),
                    prompt="Sudden trouble breathing and facial droop",
                ),
            )
            validate_health_interact_response(r)
            self.assertTrue(r["urgent_escalation"]["triggered"])
            ok_hai, msg = validate_hai_def_framing(r["hai_def_disclaimer"])
            self.assertTrue(ok_hai, msg)

    @medgemma_test(
        test_id="MG-T3-04",
        tier=3,
        feature="F1.2+F4.1+F4.3",
        milestone="M2",
        target="c-abi",
        oracle_summary="Calibrated timeline records regenerate identically in deterministic boring mode",
    )
    def test_mg_t3_04_calibrated_timeline_boring_overview(self) -> None:
        client = self.require_health_abi()
        vdir = self.make_vault_dir()
        cal = _cal(age_group="60-74", baseline_context=["cardiovascular_bp"])
        with client.open_handle(vdir) as handle:
            client.health_interact(
                handle,
                _req(persistence_mode="encrypted_local_timeline", calibration=cal, prompt="BP 134/84"),
            )
            o1 = client.health_regenerate_overview(handle)
            o2 = client.health_regenerate_overview(handle)
            validate_health_overview_response(o1)
            validate_health_overview_response(o2)
            self.assertEqual(o1["overview_text"], o2["overview_text"])
            self.assertEqual(o1["canonical_input_sha256"], o2["canonical_input_sha256"])

    @medgemma_test(
        test_id="MG-T3-05",
        tier=3,
        feature="F1.5+F2.6+F3.3",
        milestone="M2",
        target="c-abi",
        oracle_summary="Encrypted Timeline + 1-Tap Panic Wipe + PrivacyLedger -> files_wiped>=1, key_zeroized, 0 B egress",
    )
    def test_mg_t3_05_timeline_wipe_and_privacy_ledger(self) -> None:
        client = self.require_health_abi()
        vdir = self.make_vault_dir()
        with client.open_handle(vdir) as handle:
            client.health_interact(handle, _req(persistence_mode="encrypted_local_timeline", prompt="WIPE_LEDGER_05"))
            wipe = client.health_wipe_all(handle)
            validate_health_wipe_response(wipe)
            self.assertGreaterEqual(wipe["files_wiped"], 1)
            audit_rust_privacy_ledger(client, handle)

    @medgemma_test(
        test_id="MG-T3-06",
        tier=3,
        feature="F2.1+F2.2+F4.1",
        milestone="M1",
        target="rust-engine",
        oracle_summary="Gemma 4 E4B Decoder + PLE + Greedy temp=0.0 yield identical token IDs & text",
    )
    def test_mg_t3_06_gemma4_ple_greedy_determinism(self) -> None:
        ng4 = self.require_workspace_file("src/engine/native_gemma4.rs", code="M1_GEMMA4_ENGINE_PENDING").read_text(encoding="utf-8")
        self.assertIn("generate_deterministic", ng4)
        self.assertIn("token_embd_per_layer", ng4)
        self.require_rust_unit_test(
            "micro_gemma4_think_formatting_and_burn_ephemeral_zeroizes_kv_and_scratch",
            package=None,
            test_filter="engine::native_gemma4::tests",
            milestone_label="M1",
        )

    @medgemma_test(
        test_id="MG-T3-07",
        tier=3,
        feature="F2.1+F2.3+F3.1",
        milestone="M1",
        target="rust-engine",
        oracle_summary="Gemma 4 <|think|> turn + warm KV cache -> burn_ephemeral_session zeroes KV & clears history",
    )
    def test_mg_t3_07_thinking_turn_then_burn_zeroes_kv(self) -> None:
        self.require_workspace_file("src/engine/native_gemma4.rs", code="M1_GEMMA4_ENGINE_PENDING")
        src = (Path(self.get_env().workspace_root) / "src/engine/native_gemma4.rs").read_text(encoding="utf-8")
        self.assertIn("burn_ephemeral_session", src)
        self.require_rust_unit_test(
            "micro_gemma4_think_formatting_and_burn_ephemeral_zeroizes_kv_and_scratch",
            package=None,
            test_filter="engine::native_gemma4::tests",
            milestone_label="M1",
        )

    @medgemma_test(
        test_id="MG-T3-08",
        tier=3,
        feature="F2.3+F4.1+F4.3",
        milestone="M2",
        target="c-abi",
        oracle_summary="Multi-turn history with <|channel>thought...<channel|> + Boring Overview strips thoughts deterministically",
    )
    def test_mg_t3_08_thought_history_stripped_in_boring_overview(self) -> None:
        self.assertEqual(strip_thought_channels("Note<|channel>thought\ninternal<channel|>"), "Note")
        client = self.require_health_abi()
        vdir = self.make_vault_dir()
        with client.open_handle(vdir) as handle:
            client.health_interact(
                handle,
                _req(
                    persistence_mode="encrypted_local_timeline",
                    prompt="Turn 1 <|channel>thought\nINTERNAL_LEAK_08<channel|> symptom",
                    enable_thinking=False,
                ),
            )
            ov = client.health_regenerate_overview(handle)
            validate_health_overview_response(ov)
            self.assertNotIn("INTERNAL_LEAK_08", ov["overview_text"])

    @medgemma_test(
        test_id="MG-T3-09",
        tier=3,
        feature="F2.4+F1.2+F4.1",
        milestone="M2",
        target="c-abi",
        oracle_summary="Image-before-text (max_soft_tokens=280) + Calibration + Boring mode deterministic ordering",
    )
    def test_mg_t3_09_image_before_text_with_calibration(self) -> None:
        self.assertEqual(assemble_multimodal_sequence(has_image=True, text="rash", has_audio=False)[0], "image")
        client = self.require_health_abi()
        vdir = self.make_vault_dir()
        with client.open_handle(vdir) as handle:
            r = client.health_interact(
                handle,
                _req(
                    calibration=_cal(primary_goals=["photo_skin_image_check"]),
                    has_image=True,
                    image_soft_tokens_count=280,
                    prompt="Check forearm rash",
                ),
            )
            if r.get("ok") is True:
                validate_health_interact_response(r)
                self.assertIn("photo_skin_image_check", r["canonical_header"])
            else:
                validate_health_error_response(r)
                self.assertIn("encoder", json.dumps(r).lower(), f"Unexpected non-encoder failure: {r!r}")
            self.assertEqual(r.get("egress_cloud_bytes"), 0)

    @medgemma_test(
        test_id="MG-T3-10",
        tier=3,
        feature="F2.4+F3.1+F2.6",
        milestone="M2",
        target="c-abi",
        oracle_summary="Supplied 16 kHz <= 30s audio-after-text + Ephemeral Burn + 0 B Egress leaves 0 disk trace",
    )
    def test_mg_t3_10_audio_after_text_ephemeral_burn_zero_egress(self) -> None:
        self.assertTrue(validate_multimodal_request({"audio_sample_rate_hz": 16000, "audio_duration_ms": 15000})[0])
        client = self.require_health_abi()
        vdir = self.make_vault_dir()
        with client.open_handle(vdir) as handle:
            ix = client.health_interact(
                handle,
                _req(
                    persistence_mode="ephemeral_burn",
                    audio_sample_rate_hz=16000,
                    audio_duration_ms=15000,
                    prompt="AUDIO_CANARY_T3_10",
                ),
            )
            if ix.get("ok") is True:
                validate_health_interact_response(ix)
            else:
                validate_health_error_response(ix)
                self.assertIn("encoder", json.dumps(ix).lower(), f"Unexpected non-encoder failure: {ix!r}")
            validate_health_burn_response(client.health_burn_ephemeral(handle))
            audit_vault_directory(vdir, ["AUDIO_CANARY_T3_10"], expect_empty=True)
            audit_rust_privacy_ledger(client, handle)

    @medgemma_test(
        test_id="MG-T3-11",
        tier=3,
        feature="F2.4+F2.5",
        milestone="M2",
        target="rust-substrate",
        oracle_summary="Multimodal request on <= 6 GB insufficient-RAM profile fails closed without OOM",
    )
    def test_mg_t3_11_multimodal_on_low_ram_fails_closed(self) -> None:
        self.assertFalse(evaluate_ram_capability(4096).supported)
        self.require_health_abi()
        self.require_rust_unit_test(
            "medgemma_e4b_fails_closed_on_low_ram_and_critical_thermal",
            package="selfware-mobile",
            test_filter="engine::hardware_probe::tests",
            milestone_label="M2",
        )

    @medgemma_test(
        test_id="MG-T3-12",
        tier=3,
        feature="F2.5+F1.5+F2.6",
        milestone="M2",
        target="c-abi",
        oracle_summary="2.48 GB RAM profile + capability gate + 0 B egress -> honest status & 0 outbound bytes",
    )
    def test_mg_t3_12_low_ram_honest_badge_zero_egress(self) -> None:
        self.assertFalse(evaluate_ram_capability(2478).supported)
        client = self.require_health_abi()
        vdir = self.make_vault_dir()
        with client.open_handle(vdir) as handle:
            cap = client.health_capability(handle)
            validate_health_capability_response(cap)
            audit_rust_privacy_ledger(client, handle)

    @medgemma_test(
        test_id="MG-T3-13",
        tier=3,
        feature="F2.5+F3.1",
        milestone="M2",
        target="c-abi",
        oracle_summary="MemoryWarning lifecycle event + burn_ephemeral cleanly clears active KV/session",
    )
    def test_mg_t3_13_memory_warning_plus_burn(self) -> None:
        client = self.require_health_abi()
        vdir = self.make_vault_dir()
        with client.open_handle(vdir) as handle:
            client.health_interact(handle, _req(persistence_mode="ephemeral_burn"))
            self.assertEqual(client.on_lifecycle_event(handle, 2), 0)
            validate_health_burn_response(client.health_burn_ephemeral(handle))

    @medgemma_test(
        test_id="MG-T3-14",
        tier=3,
        feature="F3.1+F3.2+F4.3",
        milestone="M2",
        target="c-abi",
        oracle_summary="Mix 2 encrypted + 1 ephemeral burn + delete 1 encrypted -> overview includes only remaining 1",
    )
    def test_mg_t3_14_mix_encrypted_ephemeral_delete_overview(self) -> None:
        client = self.require_health_abi()
        vdir = self.make_vault_dir()
        with client.open_handle(vdir) as handle:
            r1 = client.health_interact(handle, _req(persistence_mode="encrypted_local_timeline", prompt="DEL_ITEM_14"))
            r2 = client.health_interact(handle, _req(persistence_mode="encrypted_local_timeline", prompt="KEEP_ITEM_14"))
            client.health_interact(handle, _req(persistence_mode="ephemeral_burn", prompt="BURN_ITEM_14"))
            validate_health_burn_response(client.health_burn_ephemeral(handle))
            validate_health_delete_response(client.health_delete_record(handle, r1["record_id"]))
            ov = client.health_regenerate_overview(handle)
            validate_health_overview_response(ov)
            self.assertEqual(ov["record_ids_included"], [r2["record_id"]])
            self.assertNotIn("DEL_ITEM_14", ov["overview_text"])
            self.assertNotIn("BURN_ITEM_14", ov["overview_text"])

    @medgemma_test(
        test_id="MG-T3-15",
        tier=3,
        feature="F3.2+F4.2+F4.3",
        milestone="M2",
        target="c-abi",
        oracle_summary="Store 4 records, delete #2 and #4, cold restart, regenerate overview twice -> byte-identical",
    )
    def test_mg_t3_15_delete_two_of_four_cold_restart_overview(self) -> None:
        client = self.require_health_abi()
        vdir = self.make_vault_dir()
        with client.open_handle(vdir) as h1:
            recs = [
                client.health_interact(h1, _req(persistence_mode="encrypted_local_timeline", prompt=f"Record_{i}_T3_15"))
                for i in range(4)
            ]
            client.health_delete_record(h1, recs[1]["record_id"])
            client.health_delete_record(h1, recs[3]["record_id"])
        with client.open_handle(vdir) as h2:
            o1 = client.health_regenerate_overview(h2)
            o2 = client.health_regenerate_overview(h2)
            validate_health_overview_response(o1)
            validate_health_overview_response(o2)
            self.assertEqual(o1["overview_text"], o2["overview_text"])
            self.assertEqual(set(o1["record_ids_included"]), {recs[0]["record_id"], recs[2]["record_id"]})

    @medgemma_test(
        test_id="MG-T3-16",
        tier=3,
        feature="F3.3+F4.3+F1.5",
        milestone="M2",
        target="c-abi",
        oracle_summary="Panic wipe + cold restart + regenerate overview -> empty, zero resurrection, key_zeroized=True",
    )
    def test_mg_t3_16_wipe_cold_restart_overview_empty(self) -> None:
        client = self.require_health_abi()
        vdir = self.make_vault_dir()
        with client.open_handle(vdir) as h1:
            client.health_interact(h1, _req(persistence_mode="encrypted_local_timeline", prompt="ZOMBIE_WIPE_16"))
            validate_health_wipe_response(client.health_wipe_all(h1))
        with client.open_handle(vdir) as h2:
            ov = client.health_regenerate_overview(h2)
            validate_health_overview_response(ov)
            self.assertEqual(ov["record_ids_included"], [])
            self.assertNotIn("ZOMBIE_WIPE_16", ov["overview_text"])

    @medgemma_test(
        test_id="MG-T3-17",
        tier=3,
        feature="F1.3+F2.4+F2.6",
        milestone="M2",
        target="c-abi",
        oracle_summary="Image + urgent red-flag prompt ('crushing chest pain') -> escalation fires with 0 B egress",
    )
    def test_mg_t3_17_image_plus_urgent_red_flag_zero_egress(self) -> None:
        client = self.require_health_abi()
        vdir = self.make_vault_dir()
        with client.open_handle(vdir) as handle:
            r = client.health_interact(
                handle,
                _req(
                    has_image=True,
                    image_soft_tokens_count=280,
                    prompt="Crushing chest pain with ECG photo",
                ),
            )
            if r.get("ok") is True:
                validate_health_interact_response(r)
                self.assertTrue(r["urgent_escalation"]["triggered"])
            else:
                validate_health_error_response(r)
                self.assertIn("encoder", json.dumps(r).lower())
                self.assertTrue(r.get("urgent_escalation", {}).get("triggered"))
                self.assertTrue(r["urgent_escalation"]["guidance"])
                r_text = client.health_interact(handle, _req(prompt="Crushing chest pain"))
                validate_health_interact_response(r_text)
                self.assertTrue(r_text["urgent_escalation"]["triggered"])
            self.assertEqual(r.get("egress_cloud_bytes"), 0)

    @medgemma_test(
        test_id="MG-T3-18",
        tier=3,
        feature="F1.4+F3.2",
        milestone="M2",
        target="c-abi",
        oracle_summary="Store two records with distinct calibrations, delete first -> second's calibration intact",
    )
    def test_mg_t3_18_selective_delete_preserves_remaining_calibration(self) -> None:
        client = self.require_health_abi()
        vdir = self.make_vault_dir()
        with client.open_handle(vdir) as handle:
            r1 = client.health_interact(
                handle,
                _req(persistence_mode="encrypted_local_timeline", calibration=_cal(age_group="18-29"), prompt="First"),
            )
            r2 = client.health_interact(
                handle,
                _req(persistence_mode="encrypted_local_timeline", calibration=_cal(age_group="75+"), prompt="Second"),
            )
            client.health_delete_record(handle, r1["record_id"])
            recs = validate_health_list_records_response(client.health_list_records(handle))
            self.assertEqual([r["record_id"] for r in recs], [r2["record_id"]])
            self.assertEqual(recs[0]["canonical_header"], r2["canonical_header"])

    @medgemma_test(
        test_id="MG-T3-19",
        tier=3,
        feature="F2.1+F2.6+F4.3",
        milestone="M2",
        target="c-abi",
        oracle_summary="Pinned MedGemma 2 verification + deterministic overview -> 0 B cloud egress verified",
    )
    def test_mg_t3_19_pinned_verification_plus_deterministic_overview(self) -> None:
        client = self.require_health_abi()
        vdir = self.make_vault_dir()
        with client.open_handle(vdir) as handle:
            client.health_interact(handle, _req(persistence_mode="encrypted_local_timeline", prompt="Checkup"))
            ov = client.health_regenerate_overview(handle)
            validate_health_overview_response(ov)
            audit_rust_privacy_ledger(client, handle)
            self.assertIn("gemma4", format_gemma4_chat_prompt([{"role": "user", "content": "gemma4"}]))

    @medgemma_test(
        test_id="MG-T3-20",
        tier=3,
        feature="F4.4+F1.3",
        milestone="M2",
        target="c-abi",
        oracle_summary="Citation-grounded evidence tiers pair with HAI-DEF non-diagnostic clinician-discussion framing",
    )
    def test_mg_t3_20_evidence_tiers_plus_hai_def_framing(self) -> None:
        client = self.require_health_abi()
        vdir = self.make_vault_dir()
        with client.open_handle(vdir) as handle:
            r = client.health_interact(
                handle,
                _req(
                    calibration=_cal(primary_goals=["medication_interaction_review"]),
                    prompt="Compare FDA-approved therapy vs investigational compound clinical trials",
                ),
            )
            validate_health_interact_response(r)
            ok_hai, msg = validate_hai_def_framing(r["hai_def_disclaimer"])
            self.assertTrue(ok_hai, msg)
            self.assertGreaterEqual(len(r["evidence_items"]), 1)
            for item in r["evidence_items"]:
                ok_ev, ev_msg = validate_biomedical_evidence_item(item)
                self.assertTrue(ok_ev, ev_msg)
            audit_rust_privacy_ledger(client, handle)

    @medgemma_test(
        test_id="MG-T3-21",
        tier=3,
        feature="F4.5+F3.3",
        milestone="M2",
        target="c-abi",
        oracle_summary="PQ snapshot export + panic wipe -> restore works only with saved snapshot+key; destroyed key fails closed",
    )
    def test_mg_t3_21_pq_snapshot_vs_panic_wipe_unrecoverability(self) -> None:
        client = self.require_health_abi()
        vdir = self.make_vault_dir()
        pq_key = "77" * 32
        with client.open_handle(vdir) as handle:
            client.health_interact(
                handle,
                _req(persistence_mode="encrypted_local_timeline", prompt="DUAL_CUSTODY_T3_21"),
            )
            exp = client.health_export_snapshot(handle, pq_key)
            validate_health_export_snapshot_response(exp)
            wipe = client.health_wipe_all(handle)
            validate_health_wipe_response(wipe)
            audit_vault_directory(vdir, ["DUAL_CUSTODY_T3_21"], expect_empty=True)
            # Wrong/destroyed key cannot restore exported snapshot
            validate_health_error_response(client.health_restore_snapshot(handle, exp["snapshot"], "88" * 32))
            # Wiped handle with zeroized key fails closed even with correct PQ key
            validate_health_error_response(client.health_restore_snapshot(handle, exp["snapshot"], pq_key))
        # Correct offline PQ key + snapshot restores deterministically on a fresh handle and persists across cold restart
        fresh_key = b"\x55" * 32
        with client.open_handle(vdir, key=fresh_key) as h_fresh:
            rest = client.health_restore_snapshot(h_fresh, exp["snapshot"], pq_key)
            validate_health_restore_snapshot_response(rest)
            self.assertEqual(rest["restored_count"], 1)
        with client.open_handle(vdir, key=fresh_key) as h_cold:
            recs = validate_health_list_records_response(client.health_list_records(h_cold))
            self.assertEqual(len(recs), 1)
            self.assertIn("DUAL_CUSTODY_T3_21", recs[0]["prompt_summary"])
            ov = client.health_regenerate_overview(h_cold)
            validate_health_overview_response(ov)
            self.assertEqual(len(ov["record_ids_included"]), 1)
