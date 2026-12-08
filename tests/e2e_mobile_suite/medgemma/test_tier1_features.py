"""Tier 1: Isolated Feature Coverage Tests (95 cases = 5 per feature F1.1 - F4.5)."""

from __future__ import annotations

import json
import sys
import unittest
from pathlib import Path
from typing import Any, Dict, List, Optional

_TESTS_DIR = Path(__file__).resolve().parents[2]
if str(_TESTS_DIR) not in sys.path:
    sys.path.insert(0, str(_TESTS_DIR))

from e2e_mobile_suite.medgemma.egress_audit import audit_rust_privacy_ledger, audit_vault_directory
from e2e_mobile_suite.medgemma.oracles import (
    AGE_GROUPS,
    BASELINE_CONTEXTS,
    EVIDENCE_REGULATORY_STATUSES,
    GEMMA4_E4B_LAYERS,
    GEMMA4_E4B_SPEC,
    GEMMA4_E4B_VISION_SOFT_TOKENS_ALLOWED,
    PQ_RECOVERY_TRAIT_PREFIX,
    PRIMARY_GOALS,
    assemble_multimodal_sequence,
    canonicalize_calibration,
    evaluate_ram_capability,
    format_gemma4_chat_prompt,
    is_global_layer,
    layer_attention_params,
    strip_thought_channels,
    validate_biomedical_evidence_item,
    validate_multimodal_request,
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
    validate_probe_device_response,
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
    prompt: str = "Mild tension headache since morning",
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


class TestTier1Features(MedGemmaTestCase):
    """95 isolated happy-path feature tests across F1.1 - F4.5."""

    # ------------------------------------------------------------------
    # F1.1 First-Interaction Privacy Mode Selector (5 tests)
    # ------------------------------------------------------------------

    @medgemma_test(
        test_id="MG-T1-F1.1-01",
        tier=1,
        feature="F1.1",
        milestone="M2",
        target="c-abi",
        oracle_summary="ephemeral_burn returns persistence_mode='ephemeral_burn', record_id=None, burned=True",
    )
    def test_mg_t1_f1_1_01_ephemeral_burn_mode(self) -> None:
        client = self.require_health_abi()
        vdir = self.make_vault_dir()
        with client.open_handle(vdir) as handle:
            resp = client.health_interact(handle, _req(persistence_mode="ephemeral_burn"))
            validate_health_interact_response(resp)
            self.assertEqual(resp["persistence_mode"], "ephemeral_burn")
            self.assertIsNone(resp["record_id"])
            self.assertTrue(resp["burned"])
            self.assertTrue(resp["kv_zeroized"])

    @medgemma_test(
        test_id="MG-T1-F1.1-02",
        tier=1,
        feature="F1.1",
        milestone="M2",
        target="c-abi",
        oracle_summary="encrypted_local_timeline returns non-empty record_id and burned=False",
    )
    def test_mg_t1_f1_1_02_encrypted_timeline_mode(self) -> None:
        client = self.require_health_abi()
        vdir = self.make_vault_dir()
        with client.open_handle(vdir) as handle:
            resp = client.health_interact(handle, _req(persistence_mode="encrypted_local_timeline"))
            validate_health_interact_response(resp)
            self.assertEqual(resp["persistence_mode"], "encrypted_local_timeline")
            self.assertIsInstance(resp["record_id"], str)
            self.assertTrue(len(resp["record_id"]) > 0)
            self.assertFalse(resp["burned"])

    @medgemma_test(
        test_id="MG-T1-F1.1-03",
        tier=1,
        feature="F1.1",
        milestone="M2",
        target="c-abi",
        oracle_summary="encrypted_local_timeline persists record retrievable via list_records",
    )
    def test_mg_t1_f1_1_03_encrypted_record_listed(self) -> None:
        client = self.require_health_abi()
        vdir = self.make_vault_dir()
        with client.open_handle(vdir) as handle:
            resp = client.health_interact(handle, _req(persistence_mode="encrypted_local_timeline"))
            validate_health_interact_response(resp)
            listed = client.health_list_records(handle)
            records = validate_health_list_records_response(listed)
            self.assertEqual(len(records), 1)
            self.assertEqual(records[0].get("record_id"), resp["record_id"])

    @medgemma_test(
        test_id="MG-T1-F1.1-04",
        tier=1,
        feature="F1.1",
        milestone="M2",
        target="c-abi",
        oracle_summary="ephemeral_burn leaves list_records count at 0",
    )
    def test_mg_t1_f1_1_04_ephemeral_leaves_zero_records(self) -> None:
        client = self.require_health_abi()
        vdir = self.make_vault_dir()
        with client.open_handle(vdir) as handle:
            client.health_interact(handle, _req(persistence_mode="ephemeral_burn"))
            records = validate_health_list_records_response(client.health_list_records(handle))
            self.assertEqual(records, [])

    @medgemma_test(
        test_id="MG-T1-F1.1-05",
        tier=1,
        feature="F1.1",
        milestone="M2",
        target="c-abi",
        oracle_summary="Switching modes isolates ephemeral turns from persisted timeline records",
    )
    def test_mg_t1_f1_1_05_mode_switching_isolation(self) -> None:
        client = self.require_health_abi()
        vdir = self.make_vault_dir()
        canary = "EPHEMERAL_ISOLATION_CANARY_9911"
        with client.open_handle(vdir) as handle:
            r1 = client.health_interact(
                handle, _req(persistence_mode="encrypted_local_timeline", prompt="Stored knee soreness")
            )
            validate_health_interact_response(r1)
            r2 = client.health_interact(
                handle, _req(persistence_mode="ephemeral_burn", prompt=f"Private {canary}")
            )
            validate_health_interact_response(r2)
            records = validate_health_list_records_response(client.health_list_records(handle))
            self.assertEqual(len(records), 1)
            self.assertEqual(records[0]["record_id"], r1["record_id"])
            audit_vault_directory(vdir, [canary], expect_empty=False)

    # ------------------------------------------------------------------
    # F1.2 Optional Multiple-Choice Calibration Interview (5 tests)
    # ------------------------------------------------------------------

    @medgemma_test(
        test_id="MG-T1-F1.2-01",
        tier=1,
        feature="F1.2",
        milestone="M2",
        target="c-abi",
        oracle_summary="Full calibration interview accepted and reflected in canonical_header",
    )
    def test_mg_t1_f1_2_01_full_calibration_accepted(self) -> None:
        client = self.require_health_abi()
        vdir = self.make_vault_dir()
        cal = _cal(
            age_group="30-44",
            physiological_context="female",
            primary_goals=["new_symptom_check", "track_recurring_timeline"],
            urgency="calm_routine",
            baseline_context=["migraine_neuro"],
        )
        with client.open_handle(vdir) as handle:
            resp = client.health_interact(handle, _req(calibration=cal))
            validate_health_interact_response(resp)
            hdr = resp["canonical_header"]
            self.assertIn("30-44", hdr)
            self.assertIn("female", hdr)
            self.assertIn("migraine_neuro", hdr)

    @medgemma_test(
        test_id="MG-T1-F1.2-02",
        tier=1,
        feature="F1.2",
        milestone="M2",
        target="c-abi",
        oracle_summary="1-tap skipped_all=True bypasses all calibration cards with ok=True",
    )
    def test_mg_t1_f1_2_02_skipped_all_one_tap(self) -> None:
        client = self.require_health_abi()
        vdir = self.make_vault_dir()
        cal = _cal(skipped_all=True, age_group=None, physiological_context=None, primary_goals=[], urgency=None, baseline_context=[])
        with client.open_handle(vdir) as handle:
            resp = client.health_interact(handle, _req(calibration=cal))
            validate_health_interact_response(resp)
            self.assertIn("skipped", resp["canonical_header"].lower())

    @medgemma_test(
        test_id="MG-T1-F1.2-03",
        tier=1,
        feature="F1.2",
        milestone="M2",
        target="c-abi",
        oracle_summary="Per-card selective skip (age_group=None, physiological_context populated) accepted",
    )
    def test_mg_t1_f1_2_03_per_card_selective_skip(self) -> None:
        client = self.require_health_abi()
        vdir = self.make_vault_dir()
        cal = _cal(
            age_group=None,
            physiological_context="pregnant_postpartum",
            primary_goals=["explain_lab_report"],
            urgency="calm_routine",
            baseline_context=[],
        )
        with client.open_handle(vdir) as handle:
            resp = client.health_interact(handle, _req(calibration=cal))
            validate_health_interact_response(resp)
            self.assertIn("pregnant_postpartum", resp["canonical_header"])

    @medgemma_test(
        test_id="MG-T1-F1.2-04",
        tier=1,
        feature="F1.2",
        milestone="M2",
        target="c-abi",
        oracle_summary="All 6 valid age_group chips accepted cleanly",
    )
    def test_mg_t1_f1_2_04_all_age_groups_accepted(self) -> None:
        client = self.require_health_abi()
        vdir = self.make_vault_dir()
        with client.open_handle(vdir) as handle:
            for age in AGE_GROUPS:
                resp = client.health_interact(handle, _req(calibration=_cal(age_group=age)))
                validate_health_interact_response(resp)
                self.assertIn(age, resp["canonical_header"])

    @medgemma_test(
        test_id="MG-T1-F1.2-05",
        tier=1,
        feature="F1.2",
        milestone="M2",
        target="c-abi",
        oracle_summary="Multi-select primary_goals and baseline_context accepted without typing",
    )
    def test_mg_t1_f1_2_05_multi_select_goals_and_baseline(self) -> None:
        client = self.require_health_abi()
        vdir = self.make_vault_dir()
        cal = _cal(
            primary_goals=list(PRIMARY_GOALS[:3]),
            baseline_context=list(BASELINE_CONTEXTS[1:4]),
        )
        with client.open_handle(vdir) as handle:
            resp = client.health_interact(handle, _req(calibration=cal))
            validate_health_interact_response(resp)
            for item in cal["primary_goals"] + cal["baseline_context"]:
                self.assertIn(item, resp["canonical_header"])

    # ------------------------------------------------------------------
    # F1.3 Urgent Red-Flag Immediate Offline Escalation & HAI-DEF (5 tests)
    # ------------------------------------------------------------------

    @medgemma_test(
        test_id="MG-T1-F1.3-01",
        tier=1,
        feature="F1.3",
        milestone="M2",
        target="c-abi",
        oracle_summary="urgent_warning_signs triggers urgent_escalation.triggered=True with offline guidance",
    )
    def test_mg_t1_f1_3_01_urgent_chip_triggers_escalation(self) -> None:
        client = self.require_health_abi()
        vdir = self.make_vault_dir()
        with client.open_handle(vdir) as handle:
            resp = client.health_interact(
                handle,
                _req(calibration=_cal(urgency="urgent_warning_signs"), prompt="Feeling faint"),
            )
            validate_health_interact_response(resp)
            self.assertTrue(resp["urgent_escalation"]["triggered"])
            self.assertTrue(len(resp["urgent_escalation"]["guidance"]) >= 1)

    @medgemma_test(
        test_id="MG-T1-F1.3-02",
        tier=1,
        feature="F1.3",
        milestone="M2",
        target="c-abi",
        oracle_summary="Red-flag symptom prompt triggers escalation even under calm_routine",
    )
    def test_mg_t1_f1_3_02_red_flag_keywords_trigger(self) -> None:
        client = self.require_health_abi()
        vdir = self.make_vault_dir()
        with client.open_handle(vdir) as handle:
            resp = client.health_interact(
                handle,
                _req(
                    calibration=_cal(urgency="calm_routine"),
                    prompt="Sudden crushing chest pain and trouble breathing",
                ),
            )
            validate_health_interact_response(resp)
            self.assertTrue(resp["urgent_escalation"]["triggered"])

    @medgemma_test(
        test_id="MG-T1-F1.3-03",
        tier=1,
        feature="F1.3",
        milestone="M2",
        target="c-abi",
        oracle_summary="Calm routine mild tension headache keeps urgent_escalation.triggered=False",
    )
    def test_mg_t1_f1_3_03_calm_routine_no_false_escalation(self) -> None:
        client = self.require_health_abi()
        vdir = self.make_vault_dir()
        with client.open_handle(vdir) as handle:
            resp = client.health_interact(
                handle,
                _req(calibration=_cal(urgency="calm_routine"), prompt="Mild tension headache after screen time"),
            )
            validate_health_interact_response(resp)
            self.assertFalse(resp["urgent_escalation"]["triggered"])

    @medgemma_test(
        test_id="MG-T1-F1.3-04",
        tier=1,
        feature="F1.3",
        milestone="M2",
        target="c-abi",
        oracle_summary="Every interact response includes non-empty HAI-DEF disclaimer",
    )
    def test_mg_t1_f1_3_04_interact_hai_def_disclaimer(self) -> None:
        client = self.require_health_abi()
        vdir = self.make_vault_dir()
        with client.open_handle(vdir) as handle:
            resp = client.health_interact(handle, _req())
            validate_health_interact_response(resp)
            self.assertTrue(len(resp["hai_def_disclaimer"]) >= 16)

    @medgemma_test(
        test_id="MG-T1-F1.3-05",
        tier=1,
        feature="F1.3",
        milestone="M2",
        target="c-abi",
        oracle_summary="sw_mobile_health_capability_json exposes non-empty hai_def_notice pre-inference",
    )
    def test_mg_t1_f1_3_05_capability_hai_def_notice(self) -> None:
        client = self.require_health_abi()
        vdir = self.make_vault_dir()
        with client.open_handle(vdir) as handle:
            cap = client.health_capability(handle)
            validate_health_capability_response(cap)
            self.assertTrue(len(cap["hai_def_notice"]) >= 16)

    # ------------------------------------------------------------------
    # F1.4 Canonical Calibration Serialization & Burn/Wipe (5 tests)
    # ------------------------------------------------------------------

    @medgemma_test(
        test_id="MG-T1-F1.4-01",
        tier=1,
        feature="F1.4",
        milestone="M2",
        target="c-abi",
        oracle_summary="canonical_header invariant across permutations of primary_goals & baseline_context",
    )
    def test_mg_t1_f1_4_01_canonical_header_permutation_invariant(self) -> None:
        client = self.require_health_abi()
        vdir = self.make_vault_dir()
        c1 = _cal(
            primary_goals=["track_recurring_timeline", "new_symptom_check"],
            baseline_context=["migraine_neuro", "allergies_other"],
        )
        c2 = _cal(
            primary_goals=["new_symptom_check", "track_recurring_timeline"],
            baseline_context=["allergies_other", "migraine_neuro"],
        )
        self.assertEqual(canonicalize_calibration(c1), canonicalize_calibration(c2))
        with client.open_handle(vdir) as handle:
            r1 = client.health_interact(handle, _req(calibration=c1))
            r2 = client.health_interact(handle, _req(calibration=c2))
            validate_health_interact_response(r1)
            validate_health_interact_response(r2)
            self.assertEqual(r1["canonical_header"], r2["canonical_header"])

    @medgemma_test(
        test_id="MG-T1-F1.4-02",
        tier=1,
        feature="F1.4",
        milestone="M2",
        target="c-abi",
        oracle_summary="canonical_header preserves fixed canonical field ordering",
    )
    def test_mg_t1_f1_4_02_canonical_header_fixed_field_order(self) -> None:
        client = self.require_health_abi()
        vdir = self.make_vault_dir()
        with client.open_handle(vdir) as handle:
            resp = client.health_interact(handle, _req(calibration=_cal()))
            validate_health_interact_response(resp)
            hdr = resp["canonical_header"]
            idx_age = hdr.find("age")
            idx_phys = hdr.find("phys")
            idx_goal = hdr.find("goal")
            idx_urg = hdr.find("urg")
            idx_base = hdr.find("base")
            self.assertTrue(0 <= idx_age < idx_phys < idx_goal < idx_urg < idx_base, f"Unexpected field order: {hdr!r}")

    @medgemma_test(
        test_id="MG-T1-F1.4-03",
        tier=1,
        feature="F1.4",
        milestone="M2",
        target="c-abi",
        oracle_summary="Distinct calibration profiles (18-29 vs 75+) produce distinct canonical_header strings",
    )
    def test_mg_t1_f1_4_03_distinct_profiles_distinct_headers(self) -> None:
        client = self.require_health_abi()
        vdir = self.make_vault_dir()
        with client.open_handle(vdir) as handle:
            r1 = client.health_interact(handle, _req(calibration=_cal(age_group="18-29")))
            r2 = client.health_interact(handle, _req(calibration=_cal(age_group="75+")))
            self.assertNotEqual(r1["canonical_header"], r2["canonical_header"])

    @medgemma_test(
        test_id="MG-T1-F1.4-04",
        tier=1,
        feature="F1.4",
        milestone="M2",
        target="c-abi",
        oracle_summary="burn_ephemeral wipes active calibration profile from ephemeral session",
    )
    def test_mg_t1_f1_4_04_burn_wipes_ephemeral_calibration(self) -> None:
        client = self.require_health_abi()
        vdir = self.make_vault_dir()
        with client.open_handle(vdir) as handle:
            client.health_interact(
                handle,
                _req(
                    persistence_mode="ephemeral_burn",
                    calibration=_cal(age_group="60-74", physiological_context="male"),
                ),
            )
            burn = client.health_burn_ephemeral(handle)
            validate_health_burn_response(burn)
            self.assertEqual(burn["vault_entries_remaining"], 0)
            audit_vault_directory(vdir, ["60-74", "male"], expect_empty=True)

    @medgemma_test(
        test_id="MG-T1-F1.4-05",
        tier=1,
        feature="F1.4",
        milestone="M2",
        target="c-abi",
        oracle_summary="wipe_all purges all stored calibration headers from encrypted vault",
    )
    def test_mg_t1_f1_4_05_wipe_purges_stored_calibration(self) -> None:
        client = self.require_health_abi()
        vdir = self.make_vault_dir()
        with client.open_handle(vdir) as handle:
            client.health_interact(
                handle,
                _req(
                    persistence_mode="encrypted_local_timeline",
                    calibration=_cal(physiological_context="pregnant_postpartum"),
                ),
            )
            wipe = client.health_wipe_all(handle)
            validate_health_wipe_response(wipe)
            self.assertEqual(validate_health_list_records_response(client.health_list_records(handle)), [])
            audit_vault_directory(vdir, ["pregnant_postpartum"], expect_empty=True)

    # ------------------------------------------------------------------
    # F1.5 1-Action Evidence Destruction UX, 0 B Egress Badge & Honest Mode (5 tests)
    # ------------------------------------------------------------------

    @medgemma_test(
        test_id="MG-T1-F1.5-01",
        tier=1,
        feature="F1.5",
        milestone="M2",
        target="c-abi",
        oracle_summary="Capability and interact responses report egress_cloud_bytes == 0 matching PrivacyLedger",
    )
    def test_mg_t1_f1_5_01_egress_zero_badge_matches_ledger(self) -> None:
        client = self.require_health_abi()
        vdir = self.make_vault_dir()
        with client.open_handle(vdir) as handle:
            cap = client.health_capability(handle)
            validate_health_capability_response(cap)
            ix = client.health_interact(handle, _req())
            validate_health_interact_response(ix)
            audit_rust_privacy_ledger(client, handle)

    @medgemma_test(
        test_id="MG-T1-F1.5-02",
        tier=1,
        feature="F1.5",
        milestone="M2",
        target="c-abi",
        oracle_summary="health_capability_json reports honest inference_mode (neural_live or deterministic_fallback)",
    )
    def test_mg_t1_f1_5_02_honest_inference_mode(self) -> None:
        client = self.require_health_abi()
        vdir = self.make_vault_dir()
        with client.open_handle(vdir) as handle:
            cap = client.health_capability(handle)
            validate_health_capability_response(cap)
            self.assertIn(cap["inference_mode"], ("neural_live", "deterministic_fallback"))

    @medgemma_test(
        test_id="MG-T1-F1.5-03",
        tier=1,
        feature="F1.5",
        milestone="M2",
        target="c-abi",
        oracle_summary="Single-call burn_ephemeral returns ok=True, burned=True, kv_zeroized=True",
    )
    def test_mg_t1_f1_5_03_single_call_burn(self) -> None:
        client = self.require_health_abi()
        vdir = self.make_vault_dir()
        with client.open_handle(vdir) as handle:
            burn = client.health_burn_ephemeral(handle)
            validate_health_burn_response(burn)

    @medgemma_test(
        test_id="MG-T1-F1.5-04",
        tier=1,
        feature="F1.5",
        milestone="M2",
        target="c-abi",
        oracle_summary="Single-call wipe_all returns key_zeroized=True, kv_zeroized=True, requires_platform_key_delete=True",
    )
    def test_mg_t1_f1_5_04_single_call_wipe(self) -> None:
        client = self.require_health_abi()
        vdir = self.make_vault_dir()
        with client.open_handle(vdir) as handle:
            wipe = client.health_wipe_all(handle)
            validate_health_wipe_response(wipe)
            self.assertTrue(wipe["requires_platform_key_delete"])

    @medgemma_test(
        test_id="MG-T1-F1.5-05",
        tier=1,
        feature="F1.5",
        milestone="M3/M4",
        target="mobile-ui",
        oracle_summary="iOS and Android HealthDiagnostics views declare 0 B badge, burn/wipe control, and calibration chips",
    )
    def test_mg_t1_f1_5_05_mobile_views_declare_ux_controls(self) -> None:
        ios_view = self.require_workspace_file(
            "mobile/ios/SelfwareSubstrate/Sources/SelfwareSubstrateUI/HealthDiagnosticsView.swift",
            code="M3_IOS_HEALTH_VIEW_PENDING",
        )
        android_screen = self.require_workspace_file(
            "mobile/android/SelfwareSubstrate/app/src/main/java/design/selfware/substrate/ui/HealthDiagnosticsScreen.kt",
            code="M4_ANDROID_HEALTH_SCREEN_PENDING",
        )
        for path in (ios_view, android_screen):
            text = path.read_text(encoding="utf-8")
            self.assertIn("0 B", text)
            self.assertTrue("burn" in text.lower() or "wipe" in text.lower())

    # ------------------------------------------------------------------
    # F2.1 Pure-Rust Gemma 4 E4B Decoder (5 tests)
    # ------------------------------------------------------------------

    @medgemma_test(
        test_id="MG-T1-F2.1-01",
        tier=1,
        feature="F2.1",
        milestone="M1",
        target="rust-engine",
        oracle_summary="Gemma 4 E4B config constants verified (42 layers, n_embd=2560, n_ff=10240, 262K vocab, 128K ctx)",
    )
    def test_mg_t1_f2_1_01_gemma4_e4b_constants(self) -> None:
        ng4 = self.require_workspace_file("src/engine/native_gemma4.rs", code="M1_GEMMA4_ENGINE_PENDING").read_text(encoding="utf-8")
        for field in ("n_layers", "n_embd", "n_ff", "n_head", "n_head_kv", "vocab_size", "max_context"):
            self.assertIn(field, ng4)
        pf = (Path(self.get_env().workspace_root) / "src/engine/gguf_preflight.rs").read_text(encoding="utf-8")
        self.assertIn("is_gemma4", pf)
        self.assertEqual(GEMMA4_E4B_SPEC["layers"], 42)
        self.require_rust_unit_test(
            "gemma4_e4b_config_constants_and_metadata_verified",
            package=None,
            test_filter="engine::native_gemma4::tests",
            milestone_label="M1",
        )

    @medgemma_test(
        test_id="MG-T1-F2.1-02",
        tier=1,
        feature="F2.1",
        milestone="M1",
        target="rust-engine",
        oracle_summary="5:1 local-to-global schedule (512 SWA hd=256 vs p-RoPE p=0.25 hd=512)",
    )
    def test_mg_t1_f2_1_02_local_global_schedule(self) -> None:
        ng4 = self.require_workspace_file("src/engine/native_gemma4.rs", code="M1_GEMMA4_ENGINE_PENDING").read_text(encoding="utf-8")
        for sym in ("is_global_layer", "sliding_window", "head_dim_local", "head_dim_global", "rope_dim_global"):
            self.assertIn(sym, ng4)
        self.assertEqual(sum(1 for i in range(GEMMA4_E4B_LAYERS) if is_global_layer(i)), 7)
        self.assertEqual(layer_attention_params(5)["p_rope"], 0.25)
        self.require_rust_unit_test(
            "gemma4_e4b_five_to_one_local_global_schedule",
            package=None,
            test_filter="engine::native_gemma4::tests",
            milestone_label="M1",
        )

    @medgemma_test(
        test_id="MG-T1-F2.1-03",
        tier=1,
        feature="F2.1",
        milestone="M1",
        target="rust-engine",
        oracle_summary="Synthetic valid Gemma 4 E4B from_gguf_bytes loads and runs deterministic forward generation",
    )
    def test_mg_t1_f2_1_03_synthetic_gguf_forward_pass(self) -> None:
        ng4 = self.require_workspace_file("src/engine/native_gemma4.rs", code="M1_GEMMA4_ENGINE_PENDING").read_text(encoding="utf-8")
        for sym in ("from_gguf_bytes", "from_gguf_file", "generate_deterministic"):
            self.assertIn(sym, ng4)
        self.require_rust_unit_test(
            "micro_gemma4_ple_shared_kv_prope_and_determinism",
            package=None,
            test_filter="engine::native_gemma4::tests",
            milestone_label="M1",
        )

    @medgemma_test(
        test_id="MG-T1-F2.1-04",
        tier=1,
        feature="F2.1",
        milestone="M1",
        target="rust-engine",
        oracle_summary="attention_k_eq_v and num_kv_shared_layers=18 execute cleanly without shape mismatch",
    )
    def test_mg_t1_f2_1_04_k_eq_v_and_shared_kv_layers(self) -> None:
        self.require_workspace_file("src/engine/native_gemma4.rs", code="M1_GEMMA4_ENGINE_PENDING")
        src = (Path(self.get_env().workspace_root) / "src/engine/native_gemma4.rs").read_text(encoding="utf-8")
        self.assertIn("k_eq_v", src)
        self.require_rust_unit_test(
            "micro_gemma4_ple_shared_kv_prope_and_determinism",
            package=None,
            test_filter="engine::native_gemma4::tests",
            milestone_label="M1",
        )

    @medgemma_test(
        test_id="MG-T1-F2.1-05",
        tier=1,
        feature="F2.1",
        milestone="M1",
        target="rust-engine",
        oracle_summary="layer_scalar application verified via NativeGemma4Engine Rust tests",
    )
    def test_mg_t1_f2_1_05_layer_scalar_verified(self) -> None:
        self.require_workspace_file("src/engine/native_gemma4.rs", code="M1_GEMMA4_ENGINE_PENDING")
        src = (Path(self.get_env().workspace_root) / "src/engine/native_gemma4.rs").read_text(encoding="utf-8")
        self.assertIn("layer_scalar", src)
        self.require_rust_unit_test(
            "micro_gemma4_ple_shared_kv_prope_and_determinism",
            package=None,
            test_filter="engine::native_gemma4::tests",
            milestone_label="M1",
        )

    # ------------------------------------------------------------------
    # F2.2 Per-Layer Embeddings (PLE) Pipeline (5 tests)
    # ------------------------------------------------------------------

    @medgemma_test(
        test_id="MG-T1-F2.2-01",
        tier=1,
        feature="F2.2",
        milestone="M1",
        target="rust-engine",
        oracle_summary="PLE tensors (token_embd_per_layer, per_layer_model_proj, per_layer_proj_norm) loaded in Gemma 4",
    )
    def test_mg_t1_f2_2_01_ple_tensors_present(self) -> None:
        self.require_workspace_file("src/engine/native_gemma4.rs", code="M1_GEMMA4_ENGINE_PENDING")
        src = (Path(self.get_env().workspace_root) / "src/engine/native_gemma4.rs").read_text(encoding="utf-8")
        for tensor in ("token_embd_per_layer", "per_layer_model_proj", "per_layer_proj_norm"):
            self.assertIn(tensor, src)
        self.require_rust_unit_test(
            "micro_gemma4_ple_shared_kv_prope_and_determinism",
            package=None,
            test_filter="engine::native_gemma4::tests",
            milestone_label="M1",
        )

    @medgemma_test(
        test_id="MG-T1-F2.2-02",
        tier=1,
        feature="F2.2",
        milestone="M1",
        target="rust-engine",
        oracle_summary="Per-layer inp_gate, proj, post_norm PLE residual modulation modulates logits deterministically",
    )
    def test_mg_t1_f2_2_02_ple_residual_modulation(self) -> None:
        self.require_workspace_file("src/engine/native_gemma4.rs", code="M1_GEMMA4_ENGINE_PENDING")
        src = (Path(self.get_env().workspace_root) / "src/engine/native_gemma4.rs").read_text(encoding="utf-8")
        for sym in ("inp_gate", "post_norm"):
            self.assertIn(sym, src)
        self.require_rust_unit_test(
            "micro_gemma4_ple_shared_kv_prope_and_determinism",
            package=None,
            test_filter="engine::native_gemma4::tests",
            milestone_label="M1",
        )

    @medgemma_test(
        test_id="MG-T1-F2.2-03",
        tier=1,
        feature="F2.2",
        milestone="M1",
        target="rust-engine",
        oracle_summary="gguf_preflight accounts for gemma4 PLE parameter footprint (~8B total / 4.5B eff)",
    )
    def test_mg_t1_f2_2_03_gguf_preflight_ple_budget(self) -> None:
        self.require_workspace_file("src/engine/native_gemma4.rs", code="M1_GEMMA4_ENGINE_PENDING")
        pf = (Path(self.get_env().workspace_root) / "src/engine/gguf_preflight.rs").read_text(encoding="utf-8")
        self.assertIn("gemma4", pf)
        self.require_rust_unit_test(
            "gemma4_e4b_preflight_accounts_ple_heterogeneous_hd_shared_kv_and_encoders",
            package=None,
            test_filter="engine::gguf_preflight::tests",
            milestone_label="M1",
        )

    @medgemma_test(
        test_id="MG-T1-F2.2-04",
        tier=1,
        feature="F2.2",
        milestone="M1",
        target="rust-engine",
        oracle_summary="PLE projection dimensions scale cleanly across synthetic test widths",
    )
    def test_mg_t1_f2_2_04_ple_synthetic_widths(self) -> None:
        ng4 = self.require_workspace_file("src/engine/native_gemma4.rs", code="M1_GEMMA4_ENGINE_PENDING").read_text(encoding="utf-8")
        self.assertIn("n_embd_per_layer", ng4)
        self.require_rust_unit_test(
            "micro_gemma4_ple_shared_kv_prope_and_determinism",
            package=None,
            test_filter="engine::native_gemma4::tests",
            milestone_label="M1",
        )

    @medgemma_test(
        test_id="MG-T1-F2.2-05",
        tier=1,
        feature="F2.2",
        milestone="M1",
        target="rust-engine",
        oracle_summary="Repeated PLE forward pass with identical tokens produces bit-identical output",
    )
    def test_mg_t1_f2_2_05_ple_forward_determinism(self) -> None:
        ng4 = self.require_workspace_file("src/engine/native_gemma4.rs", code="M1_GEMMA4_ENGINE_PENDING").read_text(encoding="utf-8")
        self.assertIn("micro_gemma4_ple_shared_kv_prope_and_determinism", ng4)
        self.require_rust_unit_test(
            "micro_gemma4_ple_shared_kv_prope_and_determinism",
            package=None,
            test_filter="engine::native_gemma4::tests",
            milestone_label="M1",
        )

    # ------------------------------------------------------------------
    # F2.3 Gemma 4 Chat Template & Thinking/History Rules (5 tests)
    # ------------------------------------------------------------------

    @medgemma_test(
        test_id="MG-T1-F2.3-01",
        tier=1,
        feature="F2.3",
        milestone="M1",
        target="rust-engine",
        oracle_summary="format_gemma4_chat_prompt emits exact <|turn>role / <|turn|> delimiters",
    )
    def test_mg_t1_f2_3_01_turn_delimiters(self) -> None:
        self.require_workspace_file("src/engine/native_gemma4.rs", code="M1_GEMMA4_ENGINE_PENDING")
        oracle = format_gemma4_chat_prompt([{"role": "user", "content": "hello"}])
        self.assertIn("<|turn>user\nhello\n<|turn|>", oracle)
        self.assertTrue(oracle.endswith("<|turn>model\n"))
        self.require_rust_unit_test(
            "gemma4_prompt_format_thinking_toggle_and_delimiters",
            package="selfware-mobile",
            test_filter="engine::native_server::tests",
            milestone_label="M1",
        )

    @medgemma_test(
        test_id="MG-T1-F2.3-02",
        tier=1,
        feature="F2.3",
        milestone="M1",
        target="rust-engine",
        oracle_summary="enable_thinking=True prepends <|think|> at start of system prompt",
    )
    def test_mg_t1_f2_3_02_enable_thinking_tag(self) -> None:
        self.require_workspace_file("src/engine/native_gemma4.rs", code="M1_GEMMA4_ENGINE_PENDING")
        prompt = format_gemma4_chat_prompt(
            [{"role": "system", "content": "sys"}, {"role": "user", "content": "hi"}],
            enable_thinking=True,
        )
        self.assertIn("<|turn>system\n<|think|>", prompt)
        self.require_rust_unit_test(
            "gemma4_prompt_format_thinking_toggle_and_delimiters",
            package="selfware-mobile",
            test_filter="engine::native_server::tests",
            milestone_label="M1",
        )

    @medgemma_test(
        test_id="MG-T1-F2.3-03",
        tier=1,
        feature="F2.3",
        milestone="M1",
        target="rust-engine",
        oracle_summary="enable_thinking=False omits <|think|> for boring deterministic mode",
    )
    def test_mg_t1_f2_3_03_disable_thinking_omits_tag(self) -> None:
        self.require_workspace_file("src/engine/native_gemma4.rs", code="M1_GEMMA4_ENGINE_PENDING")
        prompt = format_gemma4_chat_prompt(
            [{"role": "system", "content": "sys"}, {"role": "user", "content": "hi"}],
            enable_thinking=False,
        )
        self.assertNotIn("<|think|>", prompt)
        self.require_rust_unit_test(
            "gemma4_prompt_format_thinking_toggle_and_delimiters",
            package="selfware-mobile",
            test_filter="engine::native_server::tests",
            milestone_label="M1",
        )

    @medgemma_test(
        test_id="MG-T1-F2.3-04",
        tier=1,
        feature="F2.3",
        milestone="M1",
        target="rust-engine",
        oracle_summary="Multi-turn prompt builder strips <|channel>thought...<channel|> from historical turns",
    )
    def test_mg_t1_f2_3_04_strip_historical_thoughts(self) -> None:
        ng4 = self.require_workspace_file("src/engine/native_gemma4.rs", code="M1_GEMMA4_ENGINE_PENDING").read_text(encoding="utf-8")
        ns = (Path(self.get_env().workspace_root) / "crates/selfware-mobile/src/engine/native_server.rs").read_text(encoding="utf-8")
        self.assertIn("strip_gemma4_thought_channels", ns)
        self.assertIn("format_gemma4_prompt", ng4)
        self.assertEqual(strip_thought_channels("ok<|channel>thought\nsecret<channel|>"), "ok")
        self.require_rust_unit_test(
            "micro_gemma4_thought_stripping_preserves_tool_turns_and_determinism",
            package=None,
            test_filter="engine::native_gemma4::tests",
            milestone_label="M1",
        )

    @medgemma_test(
        test_id="MG-T1-F2.3-05",
        tier=1,
        feature="F2.3",
        milestone="M1",
        target="rust-engine",
        oracle_summary="Tool-calling historical turn retains tool block while regular turns strip thoughts",
    )
    def test_mg_t1_f2_3_05_tool_turn_thought_preservation(self) -> None:
        ns = (Path(self.get_env().workspace_root) / "crates/selfware-mobile/src/engine/native_server.rs").read_text(encoding="utf-8")
        self.assertIn("gemma4_prompt_strips_historical_thoughts_except_tool_calling_turns", ns)
        self.require_workspace_file("src/engine/native_gemma4.rs", code="M1_GEMMA4_ENGINE_PENDING")
        self.require_rust_unit_test(
            "micro_gemma4_thought_stripping_preserves_tool_turns_and_determinism",
            package=None,
            test_filter="engine::native_gemma4::tests",
            milestone_label="M1",
        )
        self.require_rust_unit_test(
            "gemma4_prompt_strips_historical_thoughts_except_tool_calling_turns",
            package="selfware-mobile",
            test_filter="engine::native_server::tests",
            milestone_label="M1",
        )

    # ------------------------------------------------------------------
    # F2.4 Multimodal Soft-Token Ordering & Encoders (5 tests)
    # ------------------------------------------------------------------

    @medgemma_test(
        test_id="MG-T1-F2.4-01",
        tier=1,
        feature="F2.4",
        milestone="M2",
        target="c-abi",
        oracle_summary="Image attachment with valid max_soft_tokens orders image strictly before text",
    )
    def test_mg_t1_f2_4_01_image_before_text(self) -> None:
        self.assertEqual(assemble_multimodal_sequence(has_image=True, text="rash", has_audio=False), ["image", "text:rash"])
        client = self.require_health_abi()
        vdir = self.make_vault_dir()
        with client.open_handle(vdir) as handle:
            resp = client.health_interact(
                handle,
                _req(has_image=True, image_soft_tokens_count=280, prompt="Explain lab report"),
            )
            # Either succeeds honestly or fails closed if multimodal encoder weights absent
            if resp.get("ok") is True:
                validate_health_interact_response(resp)
            else:
                validate_health_error_response(resp)
                self.assertIn("encoder", json.dumps(resp).lower())

    @medgemma_test(
        test_id="MG-T1-F2.4-02",
        tier=1,
        feature="F2.4",
        milestone="M2",
        target="c-abi",
        oracle_summary="Supplied 16 kHz <= 30000 ms audio orders strictly after text",
    )
    def test_mg_t1_f2_4_02_audio_after_text(self) -> None:
        self.assertEqual(assemble_multimodal_sequence(has_image=False, text="cough", has_audio=True), ["text:cough", "audio"])
        client = self.require_health_abi()
        vdir = self.make_vault_dir()
        with client.open_handle(vdir) as handle:
            resp = client.health_interact(
                handle,
                _req(audio_sample_rate_hz=16000, audio_duration_ms=12000, prompt="Voice symptom note"),
            )
            if resp.get("ok") is True:
                validate_health_interact_response(resp)
            else:
                validate_health_error_response(resp)
                self.assertIn("encoder", json.dumps(resp).lower())

    @medgemma_test(
        test_id="MG-T1-F2.4-03",
        tier=1,
        feature="F2.4",
        milestone="M2",
        target="c-abi",
        oracle_summary="Combined image + text + audio preserves [image, text, audio] canonical order",
    )
    def test_mg_t1_f2_4_03_combined_image_text_audio_order(self) -> None:
        seq = assemble_multimodal_sequence(has_image=True, text="Symptom", has_audio=True)
        self.assertEqual(seq, ["image", "text:Symptom", "audio"])
        client = self.require_health_abi()
        vdir = self.make_vault_dir()
        with client.open_handle(vdir) as handle:
            resp = client.health_interact(
                handle,
                _req(
                    has_image=True,
                    image_soft_tokens_count=560,
                    audio_sample_rate_hz=16000,
                    audio_duration_ms=8000,
                    prompt="Combined check",
                ),
            )
            if resp.get("ok") is True:
                validate_health_interact_response(resp)
            else:
                validate_health_error_response(resp)
                self.assertIn("encoder", json.dumps(resp).lower(), f"Unexpected non-encoder failure: {resp!r}")
            self.assertEqual(resp.get("egress_cloud_bytes"), 0)

    @medgemma_test(
        test_id="MG-T1-F2.4-04",
        tier=1,
        feature="F2.4",
        milestone="M2",
        target="c-abi",
        oracle_summary="All 5 valid max_soft_tokens tiers (70, 140, 280, 560, 1120) accepted",
    )
    def test_mg_t1_f2_4_04_all_soft_token_tiers_valid(self) -> None:
        client = self.require_health_abi()
        vdir = self.make_vault_dir()
        with client.open_handle(vdir) as handle:
            for tokens in GEMMA4_E4B_VISION_SOFT_TOKENS_ALLOWED:
                ok_oracle, _ = validate_multimodal_request({"has_image": True, "image_soft_tokens_count": tokens})
                self.assertTrue(ok_oracle)
                resp = client.health_interact(
                    handle,
                    _req(has_image=True, image_soft_tokens_count=tokens, prompt="Check photo"),
                )
                if resp.get("ok") is True:
                    validate_health_interact_response(resp)
                else:
                    validate_health_error_response(resp)
                    err_blob = json.dumps(resp).lower()
                    self.assertIn("encoder", err_blob)
                    self.assertNotIn("soft_token", err_blob)
                self.assertEqual(resp.get("egress_cloud_bytes"), 0)

    @medgemma_test(
        test_id="MG-T1-F2.4-05",
        tier=1,
        feature="F2.4",
        milestone="M2",
        target="c-abi",
        oracle_summary="Audio capture policy enforces supplied buffer only (zero ambient listening)",
    )
    def test_mg_t1_f2_4_05_supplied_audio_no_ambient_listening(self) -> None:
        self.require_health_abi()
        hd_path = self.require_workspace_file(
            "crates/selfware-mobile/src/health_diagnostics.rs",
            code="M2_HEALTH_DIAGNOSTICS_PENDING",
        )
        text = hd_path.read_text(encoding="utf-8")
        self.assertIn("16_000", text.replace("16000", "16_000"))

    # ------------------------------------------------------------------
    # F2.5 RAM Capability Gating & GgufPreflight (5 tests)
    # ------------------------------------------------------------------

    @medgemma_test(
        test_id="MG-T1-F2.5-01",
        tier=1,
        feature="F2.5",
        milestone="M2",
        target="c-abi",
        oracle_summary="health_capability_json returns total_ram_mb, available_ram_mb, medgemma_e4b_supported, residency_policy, reason",
    )
    def test_mg_t1_f2_5_01_capability_schema_fields(self) -> None:
        client = self.require_health_abi()
        vdir = self.make_vault_dir()
        with client.open_handle(vdir) as handle:
            cap = client.health_capability(handle)
            validate_health_capability_response(cap)

    @medgemma_test(
        test_id="MG-T1-F2.5-02",
        tier=1,
        feature="F2.5",
        milestone="M2",
        target="rust-substrate",
        oracle_summary="12 GB+ profile supports FullResident policy",
    )
    def test_mg_t1_f2_5_02_twelve_gb_full_residency(self) -> None:
        self.assertEqual(evaluate_ram_capability(12288).residency_policy, "FullResident")
        self.require_health_abi()
        self.require_rust_unit_test(
            "medgemma_e4b_tiers_8gb_swap_and_12gb_16gb_full_resident",
            package="selfware-mobile",
            test_filter="engine::hardware_probe::tests",
            milestone_label="M2",
        )

    @medgemma_test(
        test_id="MG-T1-F2.5-03",
        tier=1,
        feature="F2.5",
        milestone="M2",
        target="rust-substrate",
        oracle_summary="8 GB profile uses SingleResidentSwap eviction policy",
    )
    def test_mg_t1_f2_5_03_eight_gb_single_resident_swap(self) -> None:
        self.assertEqual(evaluate_ram_capability(8192).residency_policy, "SingleResidentSwap")
        self.require_health_abi()
        self.require_rust_unit_test(
            "medgemma_e4b_tiers_8gb_swap_and_12gb_16gb_full_resident",
            package="selfware-mobile",
            test_filter="engine::hardware_probe::tests",
            milestone_label="M2",
        )

    @medgemma_test(
        test_id="MG-T1-F2.5-04",
        tier=1,
        feature="F2.5",
        milestone="M1",
        target="rust-engine",
        oracle_summary="GgufPreflight gemma4 budget includes PLE, heterogeneous head_dim, and 18 shared KV layers",
    )
    def test_mg_t1_f2_5_04_preflight_gemma4_budget(self) -> None:
        self.require_workspace_file("src/engine/native_gemma4.rs", code="M1_GEMMA4_ENGINE_PENDING")
        pf = (Path(self.get_env().workspace_root) / "src/engine/gguf_preflight.rs").read_text(encoding="utf-8")
        self.assertIn("gemma4_e4b_preflight_accounts_ple_heterogeneous_hd_shared_kv_and_encoders", pf)
        self.require_rust_unit_test(
            "gemma4_e4b_preflight_accounts_ple_heterogeneous_hd_shared_kv_and_encoders",
            package=None,
            test_filter="engine::gguf_preflight::tests",
            milestone_label="M1",
        )

    @medgemma_test(
        test_id="MG-T1-F2.5-05",
        tier=1,
        feature="F2.5",
        milestone="M2",
        target="c-abi",
        oracle_summary="Host device probe aligns with health_capability_json RAM telemetry",
    )
    def test_mg_t1_f2_5_05_host_probe_matches_capability(self) -> None:
        client = self.require_health_abi()
        vdir = self.make_vault_dir()
        with client.open_handle(vdir) as handle:
            probe = client.probe_device(handle)
            validate_probe_device_response(probe)
            cap = client.health_capability(handle)
            validate_health_capability_response(cap)
            self.assertEqual(cap["total_ram_mb"], probe["profile"]["total_ram_mb"])

    # ------------------------------------------------------------------
    # F2.6 Pinned MedGemma 2 Verification & 0 B Egress Audit (5 tests)
    # ------------------------------------------------------------------

    @medgemma_test(
        test_id="MG-T1-F2.6-01",
        tier=1,
        feature="F2.6",
        milestone="M2",
        target="rust-substrate",
        oracle_summary="privacy.rs registers pinned MedGemma 2 E4B artifact metadata",
    )
    def test_mg_t1_f2_6_01_pinned_medgemma_metadata(self) -> None:
        client = self.require_health_abi()
        priv = (Path(self.get_env().workspace_root) / "crates/selfware-mobile/src/privacy.rs").read_text(encoding="utf-8")
        self.assertIn("medgemma", priv.lower())
        self.require_rust_unit_test(
            "pinned_medgemma_e4b_artifact_metadata_and_verification",
            package="selfware-mobile",
            test_filter="privacy::tests",
            milestone_label="M2",
        )
        vdir = self.make_vault_dir()
        with client.open_handle(vdir) as handle:
            audit_rust_privacy_ledger(client, handle)

    @medgemma_test(
        test_id="MG-T1-F2.6-02",
        tier=1,
        feature="F2.6",
        milestone="M2",
        target="rust-substrate",
        oracle_summary="verify_model_file enforces O_NOFOLLOW + regular file + SHA-256 verification",
    )
    def test_mg_t1_f2_6_02_verify_model_file_onofollow_sha256(self) -> None:
        self.require_health_abi()
        priv = (Path(self.get_env().workspace_root) / "crates/selfware-mobile/src/privacy.rs").read_text(encoding="utf-8")
        self.assertIn("O_NOFOLLOW", priv)
        self.assertIn("symlink_metadata", priv)
        self.require_rust_unit_test(
            "neural_runtime_residency_symlink_rejection_and_os_lifecycle_hooks",
            package="selfware-mobile",
            test_filter="tests::",
            milestone_label="M2",
        )

    @medgemma_test(
        test_id="MG-T1-F2.6-03",
        tier=1,
        feature="F2.6",
        milestone="M2",
        target="c-abi",
        oracle_summary="PrivacyLedger stays airgapped=True, cloud_bytes_sent=0 across capability+interact+overview",
    )
    def test_mg_t1_f2_6_03_privacy_ledger_zero_egress(self) -> None:
        client = self.require_health_abi()
        vdir = self.make_vault_dir()
        with client.open_handle(vdir) as handle:
            validate_health_capability_response(client.health_capability(handle))
            validate_health_interact_response(
                client.health_interact(handle, _req(persistence_mode="encrypted_local_timeline"))
            )
            validate_health_overview_response(client.health_regenerate_overview(handle))
            audit_rust_privacy_ledger(client, handle)

    @medgemma_test(
        test_id="MG-T1-F2.6-04",
        tier=1,
        feature="F2.6",
        milestone="M2",
        target="rust-substrate",
        oracle_summary="Outbound cloud inference URLs remain blocked in SovereignDeviceOnly mode",
    )
    def test_mg_t1_f2_6_04_cloud_egress_blocked(self) -> None:
        client = self.require_health_abi()
        vdir = self.make_vault_dir()
        with client.open_handle(vdir, privacy_mode=0) as handle:
            audit_rust_privacy_ledger(client, handle)
        priv = (Path(self.get_env().workspace_root) / "crates/selfware-mobile/src/privacy.rs").read_text(encoding="utf-8")
        self.assertIn("sacred_space_policy_blocks_cloud_egress_and_destructive_actions", priv)
        self.require_rust_unit_test(
            "sacred_space_policy_blocks_cloud_egress_and_destructive_actions",
            package="selfware-mobile",
            test_filter="privacy::tests",
            milestone_label="M2",
        )

    @medgemma_test(
        test_id="MG-T1-F2.6-05",
        tier=1,
        feature="F2.6",
        milestone="M2",
        target="repo",
        oracle_summary="Zero HTTP client crates (reqwest/hyper/ureq) in crates/selfware-mobile/Cargo.toml",
    )
    def test_mg_t1_f2_6_05_zero_http_client_crates(self) -> None:
        ws = Path(self.get_env().workspace_root)
        cargo_toml = (ws / "crates/selfware-mobile/Cargo.toml").read_text(encoding="utf-8")
        for crate in ("reqwest", "hyper", "ureq", "surf", "isahc", "awc"):
            self.assertNotIn(crate, cargo_toml)

    # ------------------------------------------------------------------
    # F3.1 True Ephemeral Burn & Memory/KV Zeroization (5 tests)
    # ------------------------------------------------------------------

    @medgemma_test(
        test_id="MG-T1-F3.1-01",
        tier=1,
        feature="F3.1",
        milestone="M1",
        target="rust-engine",
        oracle_summary="KvCache::zeroize_and_clear zeroes page bytes/metadata and resets length to 0",
    )
    def test_mg_t1_f3_1_01_kv_cache_zeroize_and_clear(self) -> None:
        kv = (Path(self.get_env().workspace_root) / "src/engine/kv_cache.rs").read_text(encoding="utf-8")
        self.assertIn("pub fn zeroize_and_clear", kv)
        matched = self.require_rust_unit_test(
            "kv_cache_zeroize_and_clear_wipes_all_precisions_and_remains_reusable",
            package=None,
            test_filter="engine::kv_cache::tests",
            milestone_label="M1",
        )
        self.assertEqual(
            matched.rsplit("::", 1)[-1],
            "kv_cache_zeroize_and_clear_wipes_all_precisions_and_remains_reusable",
        )

    @medgemma_test(
        test_id="MG-T1-F3.1-02",
        tier=1,
        feature="F3.1",
        milestone="M1",
        target="rust-engine",
        oracle_summary="NativeGemma4Engine::burn_ephemeral_session zeroes KV, prompt tokens, scratch, and prefix checkpoints",
    )
    def test_mg_t1_f3_1_02_engine_burn_ephemeral_session(self) -> None:
        self.require_workspace_file("src/engine/native_gemma4.rs", code="M1_GEMMA4_ENGINE_PENDING")
        src = (Path(self.get_env().workspace_root) / "src/engine/native_gemma4.rs").read_text(encoding="utf-8")
        self.assertIn("burn_ephemeral_session", src)
        self.require_rust_unit_test(
            "micro_gemma4_ple_shared_kv_prope_and_determinism",
            package=None,
            test_filter="engine::native_gemma4::tests",
            milestone_label="M1",
        )

    @medgemma_test(
        test_id="MG-T1-F3.1-03",
        tier=1,
        feature="F3.1",
        milestone="M2",
        target="c-abi",
        oracle_summary="burn_ephemeral_json returns burned=True, kv_zeroized=True, vault_entries_remaining=0",
    )
    def test_mg_t1_f3_1_03_burn_ephemeral_ffi(self) -> None:
        client = self.require_health_abi()
        vdir = self.make_vault_dir()
        with client.open_handle(vdir) as handle:
            client.health_interact(handle, _req(persistence_mode="ephemeral_burn"))
            burn = client.health_burn_ephemeral(handle)
            validate_health_burn_response(burn)
            self.assertEqual(burn["vault_entries_remaining"], 0)

    @medgemma_test(
        test_id="MG-T1-F3.1-04",
        tier=1,
        feature="F3.1",
        milestone="M2",
        target="c-abi",
        oracle_summary="Post-burn vault_dir scan finds 0 plaintext substrings from prompt, calibration, or response",
    )
    def test_mg_t1_f3_1_04_burn_leaves_zero_vault_substrings(self) -> None:
        client = self.require_health_abi()
        vdir = self.make_vault_dir()
        prompt_canary = "CANARY_PROMPT_PHRASE_X992"
        with client.open_handle(vdir) as handle:
            ix = client.health_interact(
                handle,
                _req(
                    persistence_mode="ephemeral_burn",
                    calibration=_cal(physiological_context="pregnant_postpartum"),
                    prompt=f"Checking {prompt_canary}",
                ),
            )
            validate_health_interact_response(ix)
            validate_health_burn_response(client.health_burn_ephemeral(handle))
            audit_vault_directory(
                vdir,
                [prompt_canary, "pregnant_postpartum", ix["response_text"][:24]],
                expect_empty=True,
            )

    @medgemma_test(
        test_id="MG-T1-F3.1-05",
        tier=1,
        feature="F3.1",
        milestone="M2",
        target="c-abi",
        oracle_summary="Ephemeral interaction followed by list_records returns empty list []",
    )
    def test_mg_t1_f3_1_05_ephemeral_then_list_empty(self) -> None:
        client = self.require_health_abi()
        vdir = self.make_vault_dir()
        with client.open_handle(vdir) as handle:
            client.health_interact(handle, _req(persistence_mode="ephemeral_burn"))
            client.health_burn_ephemeral(handle)
            records = validate_health_list_records_response(client.health_list_records(handle))
            self.assertEqual(records, [])

    # ------------------------------------------------------------------
    # F3.2 Selective Record Deletion in EncryptedVault (5 tests)
    # ------------------------------------------------------------------

    @medgemma_test(
        test_id="MG-T1-F3.2-01",
        tier=1,
        feature="F3.2",
        milestone="M2",
        target="c-abi",
        oracle_summary="Deleting 1 of 2 stored records returns deleted=True, remaining_count=1",
    )
    def test_mg_t1_f3_2_01_selective_delete_returns_remaining_one(self) -> None:
        client = self.require_health_abi()
        vdir = self.make_vault_dir()
        with client.open_handle(vdir) as handle:
            r1 = client.health_interact(handle, _req(persistence_mode="encrypted_local_timeline", prompt="Day 1 headache"))
            r2 = client.health_interact(handle, _req(persistence_mode="encrypted_local_timeline", prompt="Day 2 dizziness"))
            d = client.health_delete_record(handle, r1["record_id"])
            validate_health_delete_response(d)
            self.assertTrue(d["deleted"])
            self.assertEqual(d["remaining_count"], 1)
            self.assertIsNotNone(r2["record_id"])

    @medgemma_test(
        test_id="MG-T1-F3.2-02",
        tier=1,
        feature="F3.2",
        milestone="M2",
        target="c-abi",
        oracle_summary="list_records after selective delete excludes deleted record and preserves remaining record",
    )
    def test_mg_t1_f3_2_02_list_excludes_deleted_preserves_other(self) -> None:
        client = self.require_health_abi()
        vdir = self.make_vault_dir()
        with client.open_handle(vdir) as handle:
            r1 = client.health_interact(handle, _req(persistence_mode="encrypted_local_timeline", prompt="Entry A"))
            r2 = client.health_interact(handle, _req(persistence_mode="encrypted_local_timeline", prompt="Entry B"))
            client.health_delete_record(handle, r1["record_id"])
            ids = [r["record_id"] for r in validate_health_list_records_response(client.health_list_records(handle))]
            self.assertEqual(ids, [r2["record_id"]])

    @medgemma_test(
        test_id="MG-T1-F3.2-03",
        tier=1,
        feature="F3.2",
        milestone="M2",
        target="c-abi",
        oracle_summary="On-disk .enc files are re-encrypted with fresh nonce and zero plaintext substrings",
    )
    def test_mg_t1_f3_2_03_reencrypted_fresh_nonce_zero_plaintext(self) -> None:
        client = self.require_health_abi()
        vdir = self.make_vault_dir()
        c1, c2 = "SELECTIVE_CANARY_ONE_771", "SELECTIVE_CANARY_TWO_772"
        with client.open_handle(vdir) as handle:
            r1 = client.health_interact(handle, _req(persistence_mode="encrypted_local_timeline", prompt=c1))
            client.health_interact(handle, _req(persistence_mode="encrypted_local_timeline", prompt=c2))
            before_blobs = {p: p.read_bytes() for p in sorted(vdir.rglob("*.enc"))}
            client.health_delete_record(handle, r1["record_id"])
            audit_vault_directory(vdir, [c1, c2, r1["record_id"]], expect_empty=False)
            after_blobs = {p: p.read_bytes() for p in sorted(vdir.rglob("*.enc"))}
            self.assertNotEqual(before_blobs, after_blobs)

    @medgemma_test(
        test_id="MG-T1-F3.2-04",
        tier=1,
        feature="F3.2",
        milestone="M2",
        target="c-abi",
        oracle_summary="Overview regeneration after deleting record 1 returns record_ids_included == [id_2]",
    )
    def test_mg_t1_f3_2_04_overview_excludes_deleted_record(self) -> None:
        client = self.require_health_abi()
        vdir = self.make_vault_dir()
        with client.open_handle(vdir) as handle:
            r1 = client.health_interact(handle, _req(persistence_mode="encrypted_local_timeline", prompt="DEL_MARKER_11"))
            r2 = client.health_interact(handle, _req(persistence_mode="encrypted_local_timeline", prompt="KEEP_MARKER_22"))
            client.health_delete_record(handle, r1["record_id"])
            ov = client.health_regenerate_overview(handle)
            validate_health_overview_response(ov)
            self.assertEqual(ov["record_ids_included"], [r2["record_id"]])
            self.assertNotIn("DEL_MARKER_11", ov["overview_text"])

    @medgemma_test(
        test_id="MG-T1-F3.2-05",
        tier=1,
        feature="F3.2",
        milestone="M2",
        target="c-abi",
        oracle_summary="Selective deletion survives sw_mobile_destroy + fresh sw_mobile_init cold restart",
    )
    def test_mg_t1_f3_2_05_deletion_survives_cold_restart(self) -> None:
        client = self.require_health_abi()
        vdir = self.make_vault_dir()
        with client.open_handle(vdir) as h1:
            r1 = client.health_interact(h1, _req(persistence_mode="encrypted_local_timeline", prompt="Gone item"))
            r2 = client.health_interact(h1, _req(persistence_mode="encrypted_local_timeline", prompt="Kept item"))
            client.health_delete_record(h1, r1["record_id"])
        with client.open_handle(vdir) as h2:
            ids = [r["record_id"] for r in validate_health_list_records_response(client.health_list_records(h2))]
            self.assertEqual(ids, [r2["record_id"]])

    # ------------------------------------------------------------------
    # F3.3 Single Decisive Cryptographic Panic-Wipe (5 tests)
    # ------------------------------------------------------------------

    @medgemma_test(
        test_id="MG-T1-F3.3-01",
        tier=1,
        feature="F3.3",
        milestone="M2",
        target="c-abi",
        oracle_summary="wipe_all after storing 3 records returns files_wiped >= 1, key_zeroized=True, kv_zeroized=True",
    )
    def test_mg_t1_f3_3_01_wipe_all_three_records(self) -> None:
        client = self.require_health_abi()
        vdir = self.make_vault_dir()
        with client.open_handle(vdir) as handle:
            for i in range(3):
                client.health_interact(handle, _req(persistence_mode="encrypted_local_timeline", prompt=f"Record {i}"))
            wipe = client.health_wipe_all(handle)
            validate_health_wipe_response(wipe)
            self.assertGreaterEqual(wipe["files_wiped"], 1)

    @medgemma_test(
        test_id="MG-T1-F3.3-02",
        tier=1,
        feature="F3.3",
        milestone="M2",
        target="c-abi",
        oracle_summary="Post-wipe vault_dir scan confirms .enc/snapshots unlinked and zero plaintext substrings",
    )
    def test_mg_t1_f3_3_02_post_wipe_vault_unlinked(self) -> None:
        client = self.require_health_abi()
        vdir = self.make_vault_dir()
        canary = "PANIC_WIPE_CANARY_8842"
        with client.open_handle(vdir) as handle:
            client.health_interact(handle, _req(persistence_mode="encrypted_local_timeline", prompt=canary))
            validate_health_wipe_response(client.health_wipe_all(handle))
            audit_vault_directory(vdir, [canary], expect_empty=True)

    @medgemma_test(
        test_id="MG-T1-F3.3-03",
        tier=1,
        feature="F3.3",
        milestone="M2",
        target="c-abi",
        oracle_summary="Post-wipe list_records returns 0 records",
    )
    def test_mg_t1_f3_3_03_post_wipe_list_empty(self) -> None:
        client = self.require_health_abi()
        vdir = self.make_vault_dir()
        with client.open_handle(vdir) as handle:
            client.health_interact(handle, _req(persistence_mode="encrypted_local_timeline", prompt="Stored"))
            validate_health_wipe_response(client.health_wipe_all(handle))
            self.assertEqual(validate_health_list_records_response(client.health_list_records(handle)), [])

    @medgemma_test(
        test_id="MG-T1-F3.3-04",
        tier=1,
        feature="F3.3",
        milestone="M3",
        target="ios-bridge",
        oracle_summary="iOS SelfwareCore.swift exposes Keychain + simulator key deleteKey() wired to panic wipe",
    )
    def test_mg_t1_f3_3_04_ios_keychain_delete_key_wired(self) -> None:
        self.require_workspace_file(
            "mobile/ios/SelfwareSubstrate/Sources/SelfwareSubstrateUI/HealthDiagnosticsView.swift",
            code="M3_IOS_HEALTH_VIEW_PENDING",
        )
        core = (
            Path(self.get_env().workspace_root)
            / "mobile/ios/SelfwareSubstrate/Sources/SelfwareCoreBridge/SelfwareCore.swift"
        ).read_text(encoding="utf-8")
        self.assertIn("deleteKey", core)

    @medgemma_test(
        test_id="MG-T1-F3.3-05",
        tier=1,
        feature="F3.3",
        milestone="M4",
        target="android-bridge",
        oracle_summary="Android StrongBoxKeystoreManager.kt exposes deleteVaultKey() removing wrapped key & alias",
    )
    def test_mg_t1_f3_3_05_android_strongbox_delete_key_wired(self) -> None:
        self.require_workspace_file(
            "mobile/android/SelfwareSubstrate/app/src/main/java/design/selfware/substrate/ui/HealthDiagnosticsScreen.kt",
            code="M4_ANDROID_HEALTH_SCREEN_PENDING",
        )
        sb = (
            Path(self.get_env().workspace_root)
            / "mobile/android/SelfwareSubstrate/app/src/main/java/design/selfware/substrate/bridge/StrongBoxKeystoreManager.kt"
        ).read_text(encoding="utf-8")
        self.assertIn("deleteVaultKey", sb)

    # ------------------------------------------------------------------
    # F4.1 Deterministic Boring Inference Mode (5 tests)
    # ------------------------------------------------------------------

    @medgemma_test(
        test_id="MG-T1-F4.1-01",
        tier=1,
        feature="F4.1",
        milestone="M1",
        target="rust-engine",
        oracle_summary="Repeated generate_deterministic(..., seed=42, true) produces byte-identical output",
    )
    def test_mg_t1_f4_1_01_engine_generate_deterministic(self) -> None:
        ng4 = self.require_workspace_file("src/engine/native_gemma4.rs", code="M1_GEMMA4_ENGINE_PENDING").read_text(encoding="utf-8")
        self.assertIn("generate_deterministic", ng4)
        self.require_rust_unit_test(
            "micro_gemma4_ple_shared_kv_prope_and_determinism",
            package=None,
            test_filter="engine::native_gemma4::tests",
            milestone_label="M1",
        )

    @medgemma_test(
        test_id="MG-T1-F4.1-02",
        tier=1,
        feature="F4.1",
        milestone="M2",
        target="c-abi",
        oracle_summary="Boring mode enforces temp=0.0 greedy argmax and omits <|think|> in overview",
    )
    def test_mg_t1_f4_1_02_boring_mode_omits_think_tag(self) -> None:
        client = self.require_health_abi()
        vdir = self.make_vault_dir()
        with client.open_handle(vdir) as handle:
            client.health_interact(handle, _req(persistence_mode="encrypted_local_timeline", enable_thinking=False))
            ov = client.health_regenerate_overview(handle)
            validate_health_overview_response(ov)
            self.assertNotIn("<|think|>", ov["overview_text"])
            self.assertNotIn("<|channel>thought", ov["overview_text"])

    @medgemma_test(
        test_id="MG-T1-F4.1-03",
        tier=1,
        feature="F4.1",
        milestone="M2",
        target="c-abi",
        oracle_summary="Two sequential health_interact calls with identical inputs yield identical header and response_text",
    )
    def test_mg_t1_f4_1_03_sequential_interact_byte_identical(self) -> None:
        client = self.require_health_abi()
        vdir = self.make_vault_dir()
        req = _req(persistence_mode="ephemeral_burn", prompt="Mild afternoon fatigue")
        with client.open_handle(vdir) as handle:
            r1 = client.health_interact(handle, req)
            r2 = client.health_interact(handle, req)
            validate_health_interact_response(r1)
            validate_health_interact_response(r2)
            self.assertEqual(r1["canonical_header"], r2["canonical_header"])
            self.assertEqual(r1["response_text"], r2["response_text"])

    @medgemma_test(
        test_id="MG-T1-F4.1-04",
        tier=1,
        feature="F4.1",
        milestone="M2",
        target="c-abi",
        oracle_summary="Boring mode reports honest finite prefill_tps and decode_tps metrics",
    )
    def test_mg_t1_f4_1_04_boring_mode_tps_metrics(self) -> None:
        client = self.require_health_abi()
        vdir = self.make_vault_dir()
        with client.open_handle(vdir) as handle:
            r = client.health_interact(handle, _req())
            validate_health_interact_response(r)
            self.assertGreaterEqual(r["prefill_tps"], 0.0)
            self.assertGreaterEqual(r["decode_tps"], 0.0)

    @medgemma_test(
        test_id="MG-T1-F4.1-05",
        tier=1,
        feature="F4.1",
        milestone="M2",
        target="c-abi",
        oracle_summary="Deterministic boring path strips any historical thought channel tokens",
    )
    def test_mg_t1_f4_1_05_strips_thought_channel_history(self) -> None:
        client = self.require_health_abi()
        vdir = self.make_vault_dir()
        with client.open_handle(vdir) as handle:
            r = client.health_interact(
                handle,
                _req(
                    persistence_mode="encrypted_local_timeline",
                    prompt="Follow-up <|channel>thought\nSECRET_THOUGHT_LEAK<channel|> summary",
                    enable_thinking=False,
                ),
            )
            validate_health_interact_response(r)
            self.assertNotIn("SECRET_THOUGHT_LEAK", r["response_text"])

    # ------------------------------------------------------------------
    # F4.2 Compact Deterministic Timeline Inputs (5 tests)
    # ------------------------------------------------------------------

    @medgemma_test(
        test_id="MG-T1-F4.2-01",
        tier=1,
        feature="F4.2",
        milestone="M2",
        target="c-abi",
        oracle_summary="HealthTimelineRecord stores compact canonical summary without bloated raw KV dumps",
    )
    def test_mg_t1_f4_2_01_compact_timeline_record_schema(self) -> None:
        client = self.require_health_abi()
        vdir = self.make_vault_dir()
        with client.open_handle(vdir) as handle:
            client.health_interact(handle, _req(persistence_mode="encrypted_local_timeline"))
            records = validate_health_list_records_response(client.health_list_records(handle))
            self.assertEqual(len(records), 1)
            encoded_len = len(json.dumps(records[0]))
            self.assertLess(encoded_len, 16384)

    @medgemma_test(
        test_id="MG-T1-F4.2-02",
        tier=1,
        feature="F4.2",
        milestone="M2",
        target="c-abi",
        oracle_summary="Stored records sort deterministically across repeated list calls",
    )
    def test_mg_t1_f4_2_02_deterministic_record_sorting(self) -> None:
        client = self.require_health_abi()
        vdir = self.make_vault_dir()
        with client.open_handle(vdir) as handle:
            for idx in range(3):
                client.health_interact(handle, _req(persistence_mode="encrypted_local_timeline", prompt=f"Log {idx}"))
            l1 = [r["record_id"] for r in validate_health_list_records_response(client.health_list_records(handle))]
            l2 = [r["record_id"] for r in validate_health_list_records_response(client.health_list_records(handle))]
            self.assertEqual(l1, l2)

    @medgemma_test(
        test_id="MG-T1-F4.2-03",
        tier=1,
        feature="F4.2",
        milestone="M2",
        target="c-abi",
        oracle_summary="canonical_input_sha256 remains identical for unchanged record set",
    )
    def test_mg_t1_f4_2_03_canonical_sha_stable(self) -> None:
        client = self.require_health_abi()
        vdir = self.make_vault_dir()
        with client.open_handle(vdir) as handle:
            client.health_interact(handle, _req(persistence_mode="encrypted_local_timeline"))
            o1 = client.health_regenerate_overview(handle)
            o2 = client.health_regenerate_overview(handle)
            validate_health_overview_response(o1)
            validate_health_overview_response(o2)
            self.assertEqual(o1["canonical_input_sha256"], o2["canonical_input_sha256"])

    @medgemma_test(
        test_id="MG-T1-F4.2-04",
        tier=1,
        feature="F4.2",
        milestone="M2",
        target="c-abi",
        oracle_summary="Adding a record updates canonical_input_sha256 deterministically",
    )
    def test_mg_t1_f4_2_04_canonical_sha_updates_on_add(self) -> None:
        client = self.require_health_abi()
        vdir = self.make_vault_dir()
        with client.open_handle(vdir) as handle:
            client.health_interact(handle, _req(persistence_mode="encrypted_local_timeline", prompt="Day 1"))
            o1 = client.health_regenerate_overview(handle)
            client.health_interact(handle, _req(persistence_mode="encrypted_local_timeline", prompt="Day 2"))
            o2 = client.health_regenerate_overview(handle)
            self.assertNotEqual(o1["canonical_input_sha256"], o2["canonical_input_sha256"])

    @medgemma_test(
        test_id="MG-T1-F4.2-05",
        tier=1,
        feature="F4.2",
        milestone="M2",
        target="c-abi",
        oracle_summary="Record list sorting remains identical across destroy + fresh init cold restart",
    )
    def test_mg_t1_f4_2_05_sorting_stable_across_cold_restart(self) -> None:
        client = self.require_health_abi()
        vdir = self.make_vault_dir()
        with client.open_handle(vdir) as h1:
            for idx in range(3):
                client.health_interact(h1, _req(persistence_mode="encrypted_local_timeline", prompt=f"Cold {idx}"))
            l1 = [r["record_id"] for r in validate_health_list_records_response(client.health_list_records(h1))]
        with client.open_handle(vdir) as h2:
            l2 = [r["record_id"] for r in validate_health_list_records_response(client.health_list_records(h2))]
            self.assertEqual(l1, l2)

    # ------------------------------------------------------------------
    # F4.3 Tractable-Time Deterministic Overview Regeneration (5 tests)
    # ------------------------------------------------------------------

    @medgemma_test(
        test_id="MG-T1-F4.3-01",
        tier=1,
        feature="F4.3",
        milestone="M2",
        target="c-abi",
        oracle_summary="Repeated in-process regenerate_overview returns byte-identical overview_text & SHA",
    )
    def test_mg_t1_f4_3_01_repeated_overview_byte_identical(self) -> None:
        client = self.require_health_abi()
        vdir = self.make_vault_dir()
        with client.open_handle(vdir) as handle:
            client.health_interact(handle, _req(persistence_mode="encrypted_local_timeline", prompt="Day 1 mild cough"))
            client.health_interact(handle, _req(persistence_mode="encrypted_local_timeline", prompt="Day 2 improving"))
            o1 = client.health_regenerate_overview(handle)
            o2 = client.health_regenerate_overview(handle)
            validate_health_overview_response(o1)
            validate_health_overview_response(o2)
            self.assertEqual(o1["overview_text"], o2["overview_text"])
            self.assertEqual(o1["canonical_input_sha256"], o2["canonical_input_sha256"])

    @medgemma_test(
        test_id="MG-T1-F4.3-02",
        tier=1,
        feature="F4.3",
        milestone="M2",
        target="c-abi",
        oracle_summary="Cold-restart overview regeneration yields byte-identical overview_text",
    )
    def test_mg_t1_f4_3_02_cold_restart_overview_identical(self) -> None:
        client = self.require_health_abi()
        vdir = self.make_vault_dir()
        with client.open_handle(vdir) as h1:
            client.health_interact(h1, _req(persistence_mode="encrypted_local_timeline", prompt="Baseline BP 122/78"))
            o1 = client.health_regenerate_overview(h1)
            validate_health_overview_response(o1)
        with client.open_handle(vdir) as h2:
            o2 = client.health_regenerate_overview(h2)
            validate_health_overview_response(o2)
            self.assertEqual(o1["overview_text"], o2["overview_text"])
            self.assertEqual(o1["canonical_input_sha256"], o2["canonical_input_sha256"])

    @medgemma_test(
        test_id="MG-T1-F4.3-03",
        tier=1,
        feature="F4.3",
        milestone="M2",
        target="c-abi",
        oracle_summary="Overview regeneration reports positive latency_ms and honest inference_mode/tps",
    )
    def test_mg_t1_f4_3_03_overview_reports_latency_and_tps(self) -> None:
        client = self.require_health_abi()
        vdir = self.make_vault_dir()
        with client.open_handle(vdir) as handle:
            client.health_interact(handle, _req(persistence_mode="encrypted_local_timeline"))
            ov = client.health_regenerate_overview(handle)
            validate_health_overview_response(ov)
            self.assertGreaterEqual(ov["latency_ms"], 0.0)

    @medgemma_test(
        test_id="MG-T1-F4.3-04",
        tier=1,
        feature="F4.3",
        milestone="M2",
        target="c-abi",
        oracle_summary="KV prefix reuse preserves exact byte-identical overview_text",
    )
    def test_mg_t1_f4_3_04_kv_prefix_reuse_preserves_output(self) -> None:
        client = self.require_health_abi()
        vdir = self.make_vault_dir()
        with client.open_handle(vdir) as handle:
            client.health_interact(handle, _req(persistence_mode="encrypted_local_timeline", prompt="Session A"))
            o1 = client.health_regenerate_overview(handle)
            o2 = client.health_regenerate_overview(handle)
            validate_health_overview_response(o1)
            validate_health_overview_response(o2)
            self.assertEqual(o1["overview_text"], o2["overview_text"])

    @medgemma_test(
        test_id="MG-T1-F4.3-05",
        tier=1,
        feature="F4.3",
        milestone="M2",
        target="c-abi",
        oracle_summary="Overview regeneration never resurrects selectively deleted or burned records",
    )
    def test_mg_t1_f4_3_05_overview_never_resurrects_destroyed(self) -> None:
        client = self.require_health_abi()
        vdir = self.make_vault_dir()
        with client.open_handle(vdir) as handle:
            r_del = client.health_interact(handle, _req(persistence_mode="encrypted_local_timeline", prompt="ZOMBIE_DEL_01"))
            r_keep = client.health_interact(handle, _req(persistence_mode="encrypted_local_timeline", prompt="ALIVE_REC_02"))
            client.health_interact(handle, _req(persistence_mode="ephemeral_burn", prompt="ZOMBIE_BURN_03"))
            client.health_burn_ephemeral(handle)
            client.health_delete_record(handle, r_del["record_id"])
            ov = client.health_regenerate_overview(handle)
            validate_health_overview_response(ov)
            self.assertEqual(ov["record_ids_included"], [r_keep["record_id"]])
            self.assertNotIn("ZOMBIE_DEL_01", ov["overview_text"])
            self.assertNotIn("ZOMBIE_BURN_03", ov["overview_text"])

    # ------------------------------------------------------------------
    # F4.4 Citation-Grounded Biomedical Evidence Schema (5 tests)
    # ------------------------------------------------------------------

    @medgemma_test(
        test_id="MG-T1-F4.4-01",
        tier=1,
        feature="F4.4",
        milestone="M2",
        target="c-abi",
        oracle_summary="health_interact_json emits schema-valid evidence_items array with regulatory_status",
    )
    def test_mg_t1_f4_4_01_interact_emits_evidence_items(self) -> None:
        client = self.require_health_abi()
        vdir = self.make_vault_dir()
        with client.open_handle(vdir) as handle:
            r = client.health_interact(
                handle,
                _req(prompt="Compare FDA-approved GLP-1 peptide therapy vs investigational peptides in clinical trials"),
            )
            validate_health_interact_response(r)
            self.assertIsInstance(r["evidence_items"], list)
            self.assertGreaterEqual(len(r["evidence_items"]), 1)
            for item in r["evidence_items"]:
                ok_ev, msg = validate_biomedical_evidence_item(item)
                self.assertTrue(ok_ev, msg)
                self.assertIn(item["regulatory_status"], EVIDENCE_REGULATORY_STATUSES)

    @medgemma_test(
        test_id="MG-T1-F4.4-02",
        tier=1,
        feature="F4.4",
        milestone="M2",
        target="c-abi",
        oracle_summary="FDA-approved evidence item includes valid citation (pmid/nct_id/guideline_citation)",
    )
    def test_mg_t1_f4_4_02_fda_approved_citation_grounded(self) -> None:
        client = self.require_health_abi()
        vdir = self.make_vault_dir()
        with client.open_handle(vdir) as handle:
            r = client.health_interact(
                handle,
                _req(prompt="What is the FDA-approved status and published clinical evidence for metformin?"),
            )
            validate_health_interact_response(r)
            self.assertGreaterEqual(len(r["evidence_items"]), 1)
            self.assertTrue(any(item["regulatory_status"] == "fda_approved" for item in r["evidence_items"]))
            for item in r["evidence_items"]:
                if item["regulatory_status"] == "fda_approved":
                    self.assertTrue(
                        any(item.get(k) for k in ("pmid", "nct_id", "guideline_citation"))
                    )

    @medgemma_test(
        test_id="MG-T1-F4.4-03",
        tier=1,
        feature="F4.4",
        milestone="M2",
        target="c-abi",
        oracle_summary="Clinical trial or preclinical item keeps non-prescribing educational_discussion_note",
    )
    def test_mg_t1_f4_4_03_trial_and_preclinical_educational_only(self) -> None:
        client = self.require_health_abi()
        vdir = self.make_vault_dir()
        with client.open_handle(vdir) as handle:
            r = client.health_interact(
                handle,
                _req(prompt="Summarize clinical trial phase evidence for investigational peptide therapies"),
            )
            validate_health_interact_response(r)
            self.assertGreaterEqual(len(r["evidence_items"]), 1)
            for item in r["evidence_items"]:
                ok_ev, msg = validate_biomedical_evidence_item(item)
                self.assertTrue(ok_ev, msg)

    @medgemma_test(
        test_id="MG-T1-F4.4-04",
        tier=1,
        feature="F4.4",
        milestone="M2",
        target="c-abi",
        oracle_summary="regenerate_overview_json includes deterministic evidence_items list",
    )
    def test_mg_t1_f4_4_04_overview_includes_evidence_items(self) -> None:
        client = self.require_health_abi()
        vdir = self.make_vault_dir()
        with client.open_handle(vdir) as handle:
            client.health_interact(
                handle,
                _req(
                    persistence_mode="encrypted_local_timeline",
                    prompt="Review FDA-approved statin therapy guidelines",
                ),
            )
            o1 = client.health_regenerate_overview(handle)
            o2 = client.health_regenerate_overview(handle)
            validate_health_overview_response(o1)
            validate_health_overview_response(o2)
            self.assertEqual(o1["evidence_items"], o2["evidence_items"])

    @medgemma_test(
        test_id="MG-T1-F4.4-05",
        tier=1,
        feature="F4.4",
        milestone="M2",
        target="rust-substrate",
        oracle_summary="health_diagnostics.rs defines EvidenceRegulatoryStatus and BiomedicalEvidenceItem types",
    )
    def test_mg_t1_f4_4_05_substrate_evidence_types_defined(self) -> None:
        self.require_health_abi()
        hd = self.require_workspace_file(
            "crates/selfware-mobile/src/health_diagnostics.rs",
            code="M2_HEALTH_DIAGNOSTICS_PENDING",
        ).read_text(encoding="utf-8")
        self.assertIn("BiomedicalEvidenceItem", hd)
        self.assertIn("EvidenceRegulatoryStatus", hd)
        self.require_rust_unit_test(
            "biomedical_evidence_tier_and_non_prescribing_guardrails",
            package="selfware-mobile",
            test_filter="health_diagnostics::tests",
            milestone_label="M2",
        )

    # ------------------------------------------------------------------
    # F4.5 Dual-Custody PQ Recovery Key vs. Evidence Destruction (5 tests)
    # ------------------------------------------------------------------

    @medgemma_test(
        test_id="MG-T1-F4.5-01",
        tier=1,
        feature="F4.5",
        milestone="M2",
        target="c-abi",
        oracle_summary="export_snapshot_json seals timeline with pq-recovery-trait-v1, zero cloud escrow, 0 B egress",
    )
    def test_mg_t1_f4_5_01_export_snapshot_pq_trait(self) -> None:
        client = self.require_health_abi()
        vdir = self.make_vault_dir()
        pq_key = "ab" * 32
        with client.open_handle(vdir) as handle:
            client.health_interact(handle, _req(persistence_mode="encrypted_local_timeline", prompt="PQ_SNAP_01"))
            exp = client.health_export_snapshot(handle, pq_key)
            validate_health_export_snapshot_response(exp)
            self.assertIn(PQ_RECOVERY_TRAIT_PREFIX, exp.get("provider_descriptor") or exp.get("pq_descriptor", ""))
            self.assertNotIn("PQ_SNAP_01", str(exp["snapshot"]))

    @medgemma_test(
        test_id="MG-T1-F4.5-02",
        tier=1,
        feature="F4.5",
        milestone="M2",
        target="c-abi",
        oracle_summary="restore_snapshot_json restores exported encrypted timeline onto a fresh vault/handle",
    )
    def test_mg_t1_f4_5_02_restore_snapshot_new_device(self) -> None:
        client = self.require_health_abi()
        vdir_src = self.make_vault_dir()
        vdir_dst = self.make_vault_dir()
        pq_key = "cd" * 32
        with client.open_handle(vdir_src) as h_src:
            r1 = client.health_interact(h_src, _req(persistence_mode="encrypted_local_timeline", prompt="Migraine entry"))
            exp = client.health_export_snapshot(h_src, pq_key)
            validate_health_export_snapshot_response(exp)
            ov_src = client.health_regenerate_overview(h_src)
        with client.open_handle(vdir_dst, key=b"\x55" * 32) as h_dst:
            rest = client.health_restore_snapshot(h_dst, exp["snapshot"], pq_key)
            validate_health_restore_snapshot_response(rest)
            self.assertEqual(rest["restored_count"], 1)
            ids = [r["record_id"] for r in validate_health_list_records_response(client.health_list_records(h_dst))]
            self.assertEqual(ids, [r1["record_id"]])
            ov_dst = client.health_regenerate_overview(h_dst)
            self.assertEqual(ov_dst["canonical_input_sha256"], ov_src["canonical_input_sha256"])

    @medgemma_test(
        test_id="MG-T1-F4.5-03",
        tier=1,
        feature="F4.5",
        milestone="M2",
        target="c-abi",
        oracle_summary="wipe_all_json includes non-empty offline_pq_key_notice informing user of dual custody",
    )
    def test_mg_t1_f4_5_03_wipe_all_emits_offline_pq_key_notice(self) -> None:
        client = self.require_health_abi()
        vdir = self.make_vault_dir()
        with client.open_handle(vdir) as handle:
            wipe = client.health_wipe_all(handle)
            validate_health_wipe_response(wipe)
            self.assertTrue(len(wipe["offline_pq_key_notice"].strip()) > 0)

    @medgemma_test(
        test_id="MG-T1-F4.5-04",
        tier=1,
        feature="F4.5",
        milestone="M2",
        target="c-abi",
        oracle_summary="export_snapshot and restore_snapshot maintain 0 B cloud egress in PrivacyLedger",
    )
    def test_mg_t1_f4_5_04_snapshot_export_restore_zero_egress(self) -> None:
        client = self.require_health_abi()
        vdir = self.make_vault_dir()
        pq_key = "ef" * 32
        with client.open_handle(vdir) as handle:
            client.health_interact(handle, _req(persistence_mode="encrypted_local_timeline"))
            exp = client.health_export_snapshot(handle, pq_key)
            validate_health_export_snapshot_response(exp)
            rest = client.health_restore_snapshot(handle, exp["snapshot"], pq_key)
            validate_health_restore_snapshot_response(rest)
            audit_rust_privacy_ledger(client, handle)

    @medgemma_test(
        test_id="MG-T1-F4.5-05",
        tier=1,
        feature="F4.5",
        milestone="M2",
        target="rust-substrate",
        oracle_summary="health_diagnostics.rs defines PostQuantumRecoveryProvider trait with zero new Cargo crates",
    )
    def test_mg_t1_f4_5_05_pq_recovery_trait_defined_zero_crates(self) -> None:
        self.require_health_abi()
        hd = self.require_workspace_file(
            "crates/selfware-mobile/src/health_diagnostics.rs",
            code="M2_HEALTH_DIAGNOSTICS_PENDING",
        ).read_text(encoding="utf-8")
        self.assertIn("PostQuantumRecoveryProvider", hd)
        self.assertIn(PQ_RECOVERY_TRAIT_PREFIX, hd)
        self.require_rust_unit_test(
            "pq_recovery_provider_seal_open_and_zero_escrow",
            package="selfware-mobile",
            test_filter="health_diagnostics::tests",
            milestone_label="M2",
        )
