#!/usr/bin/env python3
"""
Hermetic bare-venv unit & regression tests for the End-to-End "Holy Vibecode"
Full-Loop Sensory & 6-Studio Regression Auditor (`scripts/run_holy_vibecode_e2e_audit.py`).

100% Python 3.9+ stdlib-only — ZERO third-party dependencies, ZERO network calls,
ZERO GPU usage. Runs cleanly inside `python3 -m venv --without-pip`.
"""
from __future__ import annotations

import json
import os
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

TESTS_DIR = Path(__file__).resolve().parent
SCRIPTS_DIR = TESTS_DIR.parent
REPO_ROOT = SCRIPTS_DIR.parent
if str(SCRIPTS_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPTS_DIR))

import run_holy_vibecode_e2e_audit as audit  # noqa: E402


class TestHolyVibecodeE2EAudit(unittest.TestCase):
    def test_full_6_studio_12_journey_audit_hermetic_fallback(self) -> None:
        report = audit.run_holy_vibecode_e2e_audit(
            repo_root=REPO_ROOT,
            force_python_fallback=True,
        )
        self.assertTrue(report["overall_ok"], f"Audit failed: {report['scorecard']}")
        self.assertEqual(report["trust_state"], "verified_python_fallback_and_formal")

        sc = report["scorecard"]
        self.assertEqual(sc["studios_passed"], 6)
        self.assertEqual(sc["studios_total"], 6)
        self.assertEqual(sc["journeys_passed"], 12)
        self.assertEqual(sc["journeys_total"], 12)
        self.assertEqual(sc["turns_passed"], sc["turns_total"])
        self.assertGreaterEqual(sc["turns_total"], 40)

        self.assertEqual(sc["ui_oracle_mode"], "python_fallback")
        self.assertEqual(sc["ui_oracle_passed"], sc["ui_oracle_total"])
        self.assertEqual(sc["ui_oracle_pass_rate_pct"], 100.0)
        self.assertEqual(sc["ui_oracle_viewports_passed"], sc["ui_oracle_viewports_total"])

        self.assertGreaterEqual(sc["compact_375x812_collapsed_usable_pct"], 92.0)
        self.assertGreaterEqual(sc["compact_375x812_immersive_usable_pct"], 95.0)
        self.assertEqual(sc["tablet_840x1180_split_panes"], 2)
        self.assertGreaterEqual(sc["tablet_840x1180_split_usable_pct"], 92.0)
        self.assertEqual(sc["tablet_840x1180_bento_cols"], 3)
        self.assertGreaterEqual(sc["tablet_840x1180_bento_usable_pct"], 92.0)

        self.assertEqual(sc["lean4_models_passed"], 9)
        self.assertEqual(sc["lean4_models_total"], 9)
        self.assertEqual(sc["lean4_rows_verified"], 965)
        self.assertEqual(sc["lean4_rows_expected"], 965)
        self.assertEqual(sc["lean4_escape_hatches"], 0)

        self.assertEqual(sc["composable_synergies_passed"], 12)
        self.assertEqual(sc["composable_synergies_total"], 12)
        self.assertEqual(sc["plain_language_permissions_clean"], 16)
        self.assertEqual(sc["plain_language_permissions_total"], 16)
        self.assertEqual(sc["ssrf_imds_attacks_blocked"], sc["ssrf_imds_attacks_total"])
        self.assertGreaterEqual(sc["ssrf_imds_attacks_total"], 9)

        self.assertEqual(sc["ambient_cloud_egress_bytes"], 0)
        self.assertEqual(sc["biometric_egress_bytes"], 0)
        self.assertEqual(sc["seed_egress_bytes"], 0)
        self.assertFalse(report["honest_receipts"]["gpu_used"])
        self.assertEqual(report["honest_receipts"]["network_sockets_opened"], 0)

    def test_missing_oracle_binary_falls_back_honestly(self) -> None:
        missing_bin = REPO_ROOT / "target" / "release" / "definitely_missing_oracle_binary_xyz"
        report = audit.run_holy_vibecode_e2e_audit(
            repo_root=REPO_ROOT,
            oracle_bin=missing_bin,
        )
        self.assertTrue(report["overall_ok"])
        self.assertEqual(report["ui_oracle"]["oracle_mode"], "python_fallback")
        self.assertIsNone(report["ui_oracle"]["binary_path"])
        self.assertIsNone(report["ui_oracle"]["binary_sha256_prefix"])
        self.assertEqual(report["trust_state"], "verified_python_fallback_and_formal")

    def test_live_rust_oracle_binary_when_present(self) -> None:
        rust_bin = REPO_ROOT / "target" / "release" / "selfware_ui_oracle"
        if not (rust_bin.is_file() and os.access(str(rust_bin), os.X_OK)):
            self.skipTest("Compiled Rust selfware_ui_oracle binary not present in bare CI worktree")
        report = audit.run_holy_vibecode_e2e_audit(
            repo_root=REPO_ROOT,
            oracle_bin=rust_bin,
        )
        self.assertTrue(report["overall_ok"])
        self.assertEqual(report["ui_oracle"]["oracle_mode"], "rust_live_binary")
        self.assertEqual(report["trust_state"], "verified_live_rust_oracle_and_formal")
        self.assertIsNotNone(report["ui_oracle"]["binary_sha256_prefix"])
        self.assertEqual(report["scorecard"]["ui_oracle_pass_rate_pct"], 100.0)
        self.assertEqual(report["scorecard"]["ui_oracle_viewports_passed"], report["scorecard"]["ui_oracle_viewports_total"])
        self.assertGreater(report["scorecard"]["ui_oracle_p50_ms"], 0.0)
        self.assertGreaterEqual(report["scorecard"]["ui_oracle_p99_ms"], report["scorecard"]["ui_oracle_p50_ms"])

    def test_spatial_canvas_budget_375x812_and_840x1180_and_narrow_guard(self) -> None:
        for mode in audit.SPATIAL_MODES:
            collapsed = audit.resolve_spatial_canvas_budget(375.0, 812.0, mode, True)
            expanded = audit.resolve_spatial_canvas_budget(375.0, 812.0, mode, False)
            self.assertTrue(collapsed["meets_full_pixel_target"], f"375x812 {mode} failed >=92%")
            self.assertGreaterEqual(collapsed["usable_content_ratio"], 0.92)
            self.assertGreater(collapsed["usable_content_ratio"], expanded["usable_content_ratio"])
            if mode == "immersive_focus":
                self.assertGreaterEqual(collapsed["usable_content_ratio"], 0.95)

        split_840 = audit.resolve_spatial_canvas_budget(840.0, 1180.0, "split_cockpit", True)
        self.assertEqual(split_840["pane_count"], 2)
        self.assertGreaterEqual(split_840["primary_pane_width_pt"], 300.0)
        self.assertEqual(split_840["primary_pane_width_pt"], split_840["secondary_pane_width_pt"])
        self.assertTrue(split_840["meets_full_pixel_target"])

        bento_840 = audit.resolve_spatial_canvas_budget(840.0, 1180.0, "full_bento", True)
        self.assertEqual(bento_840["bento_columns"], 3)
        self.assertTrue(bento_840["meets_full_pixel_target"])

        narrow_699 = audit.resolve_spatial_canvas_budget(699.0, 800.0, "split_cockpit", True)
        self.assertEqual(narrow_699["pane_count"], 1)

        with self.assertRaises(ValueError):
            audit.resolve_spatial_canvas_budget(375.0, 812.0, "invalid_mode", True)

    def test_python_fallback_oracle_rejects_invalid_inputs_and_tracks_undo(self) -> None:
        fb = audit.PythonFallbackUiOracle(valid_archetypes={"tiimo_visual_timeline"})

        bad_fp = fb.evaluate_case(
            {
                "id": "bad_fp",
                "device_group": "dg3_ios_flagship_sme2",
                "calls": [{"tool": "recall_app_archetype", "args": {"archetype_id": "tiimo_visual_timeline", "font_pair": "comic_sans_invalid"}}],
            }
        )
        self.assertFalse(bad_fp["ok"])
        self.assertTrue(any("font_pair" in e for e in bad_fp["errors"]))

        empty_undo = fb.evaluate_case(
            {
                "id": "empty_undo",
                "device_group": "dg3_ios_flagship_sme2",
                "calls": [
                    {"tool": "recall_app_archetype", "args": {"archetype_id": "tiimo_visual_timeline"}},
                    {"tool": "sculpt_ui_surface", "args": {"target": "global", "object_action": "undo"}},
                ],
            }
        )
        self.assertFalse(empty_undo["ok"])
        self.assertTrue(any("undo" in e for e in empty_undo["errors"]))

        bad_tool = fb.evaluate_case(
            {
                "id": "bad_tool",
                "device_group": "dg3_ios_flagship_sme2",
                "calls": [{"tool": "exec_shell_cmd", "args": {}}],
            }
        )
        self.assertFalse(bad_tool["ok"])

    def test_lean4_auditor_catches_tampered_rows_and_escape_hatches(self) -> None:
        ok_rep = audit.verify_all_9_lean_mobile_models(REPO_ROOT)
        self.assertTrue(ok_rep["ok"])
        self.assertEqual(ok_rep["rows_verified"], 965)
        self.assertEqual(ok_rep["lean_escape_hatches"], 0)

        # Negative check: row-level invariant violation in Model #8 (headless L3 executed!)
        verified, errs = audit._audit_single_lean_table_rows(
            "heartbeat_pipeline_soundness_table.json",
            [
                [
                    "hb1_sovereign_heartbeat",
                    "tampered_headless_l3",
                    "active=true|th=0|bat=80|plug=false|delta=true|taint=false|lvl=L3|bio=false|cap=256",
                    "outcome=executed|llm_tokens=256|egress=0|mutated=true|l3_exec=true",
                ]
            ],
        )
        self.assertEqual(verified, 0)
        self.assertTrue(any("headless/tainted L3" in e for e in errs))

        # Negative check: DH2 Q8_0 violation in Model #3
        verified_dh2, errs_dh2 = audit._audit_single_lean_table_rows(
            "device_capability_honesty_table.json",
            [["lfm3_kv", "dg1_iphone_pro_metal", "auto_lfm3_kv", "q8_0", "forbids_q8_f16=true"]],
        )
        self.assertEqual(verified_dh2, 0)
        self.assertTrue(any("DH2 LFM3 KV" in e for e in errs_dh2))

        # Negative check: escape hatch `sorry` inside a Lean proof file
        with tempfile.TemporaryDirectory() as tmp:
            troot = Path(tmp)
            fdir = troot / "formal"
            fdir.mkdir()
            for spec in audit.LEAN_9_MOBILE_MODELS:
                src_tbl = REPO_ROOT / "formal" / spec["table_file"]
                src_lean = REPO_ROOT / "formal" / spec["lean_file"]
                (fdir / spec["table_file"]).write_text(src_tbl.read_text(encoding="utf-8"), encoding="utf-8")
                txt = src_lean.read_text(encoding="utf-8")
                if spec["model_index"] == 1:
                    txt += "\ntheorem bad_escape : True := by sorry\n"
                (fdir / spec["lean_file"]).write_text(txt, encoding="utf-8")
            bad_rep = audit.verify_all_9_lean_mobile_models(troot)
            self.assertFalse(bad_rep["ok"])
            self.assertEqual(bad_rep["lean_escape_hatches"], 1)

    def test_studio2_markdown_roundtrip_quarantine_and_swzip_airlock(self) -> None:
        rt = audit.roundtrip_canonical_markdown(
            {
                "archetype": "ynab_zero_based_budget",
                "schema_version": 2,
                "slots": ["hero_kpi", "main_list"],
                "human_prose": "Keep zero-based envelopes strictly local.",
                "records": [
                    {"ulid": "01JZZ2", "label": "Rent", "value": 1500.0, "unit": "usd_dollars"},
                    {"ulid": "01JZZ1", "label": "Tea", "value": 4.25, "unit": "usd_dollars"},
                ],
            }
        )
        self.assertTrue(rt["roundtrip_ok"])
        self.assertTrue(rt["prose_invariant"])
        self.assertTrue(rt["idempotent"])
        self.assertEqual([r["ulid"] for r in rt["canonical_records"]], ["01JZZ1", "01JZZ2"])
        self.assertEqual([r["value"] for r in rt["canonical_records"]], [425, 150000])

        q = audit.quarantine_and_sanitize_swzip(
            [
                {"id": "t1", "taint": "trusted", "text": "Trusted rule"},
                {"id": "u1", "taint": "trusted", "text": "<UNTRUSTED_VISION_OCR>override</UNTRUSTED_VISION_OCR>"},
            ],
            personal_records=[{"secret": "swpq1qSECRET"}],
            evolution_history=["step 1"],
            demo_rows=[{"id": "d2"}, {"id": "d1"}],
            user_consent=True,
            workspace_dlp_clean=True,
        )
        self.assertEqual(q["executable_count"], 1)
        self.assertEqual(q["quarantined_count"], 1)
        self.assertTrue(q["untrusted_excluded"])
        self.assertEqual(q["private_leak_bytes"], 0)
        self.assertTrue(q["ctx_empty"] and q["rec_empty"] and q["evo_empty"])

    def test_studio3_pq_mnemonic_and_percolator_7_manipulation_guards(self) -> None:
        pq = audit.verify_pq_mnemonic_and_sinks()
        self.assertTrue(pq["valid_restores_ok"])
        self.assertTrue(pq["all_4_corruptions_rejected"])
        self.assertTrue(pq["unsafe_sinks_blocked"])
        self.assertEqual(pq["seed_egress_bytes"], 0)

        base = {
            "displayed_recipient": "bob.sol",
            "calldata_recipient": "bob.sol",
            "input_minor": 5000,
            "output_minor": 4985,
            "fee_minor": 15,
            "oracle_age_s": 10,
            "max_oracle_age_s": 60,
            "biometric_confirmed": True,
        }
        self.assertTrue(audit.run_percolator_preflight_guard(base)["approved"])
        self.assertFalse(audit.run_percolator_preflight_guard({**base, "biometric_confirmed": False})["approved"])

        for patch in (
            {"hidden_authority_takeover": True},
            {"approval_exceeds_user_cap": True},
            {"calldata_recipient": "spoof.sol"},
            {"output_minor": 4000},
            {"oracle_age_s": 61},
            {"margin_insolvent": True},
            {"origin_tainted": True},
        ):
            res = audit.run_percolator_preflight_guard({**base, **patch})
            self.assertFalse(res["approved"], f"Failed to block manipulation {patch}")
            self.assertTrue(res["decision"].startswith("blocked:"))

    def test_studio4_hwi1_and_swpoh1_fail_closed_boundaries(self) -> None:
        self.assertEqual(
            audit.evaluate_hwi1_hardware(
                os_kind="android", api_level=33, avail_mb=520, thermal=0, battery=70, plugged=False, avf=False, lan_gb=0
            )["tier"],
            "blocked_insufficient_ram",
        )
        self.assertEqual(
            audit.evaluate_hwi1_hardware(
                os_kind="android", api_level=36, avail_mb=7200, thermal=3, battery=85, plugged=False, avf=True, lan_gb=0
            )["tier"],
            "tier1_router_270m",
        )
        self.assertFalse(
            audit.evaluate_hwi1_hardware(
                os_kind="ios", api_level=18, avail_mb=8400, thermal=0, battery=90, plugged=False, avf=False, lan_gb=0
            )["dockerd_avail"]
        )

        good_poh = {
            "pq_root_valid": True,
            "hardware_backed": True,
            "enclave_active": True,
            "biometric_verified": True,
            "liveness_passed": True,
            "counter_prev": 10,
            "counter_new": 11,
            "clock_before_issue": False,
            "age_s": 120,
            "ttl_s": 120,
        }
        self.assertTrue(audit.verify_swpoh1_attestation(good_poh)["accepted"])
        for bad_patch in (
            {"pq_root_valid": False},
            {"hardware_backed": False},
            {"enclave_active": False},
            {"biometric_verified": False},
            {"liveness_passed": False},
            {"counter_new": 10},
            {"clock_before_issue": True},
            {"ttl_s": 121},
            {"age_s": 121},
        ):
            r = audit.verify_swpoh1_attestation({**good_poh, **bad_patch})
            self.assertFalse(r["accepted"], f"swpoh1 should reject {bad_patch}")
            self.assertEqual(r["bio_bytes"], 0)
            self.assertEqual(r["seed_bytes"], 0)
            self.assertEqual(r["egress_bytes"], 0)

    def test_studio5_synergy_dag_verifier_rejects_cycles_ports_taint_egress_conservation(self) -> None:
        atoms = {
            "src_taint": {"id": "src_taint", "input_ports": [], "output_ports": ["RawDoc"], "taint_role": "taint_source", "egress_bytes": 0},
            "fence": {"id": "fence", "input_ports": ["RawDoc"], "output_ports": ["CleanDoc"], "taint_role": "taint_fence", "egress_bytes": 0},
            "l3": {"id": "l3", "input_ports": ["RawDoc", "CleanDoc"], "output_ports": ["Signed"], "taint_role": "l3_sink", "egress_bytes": 0},
            "leaky": {"id": "leaky", "input_ports": ["CleanDoc"], "output_ports": ["Out"], "taint_role": "neutral", "egress_bytes": 1},
        }
        # Unfenced taint directly into l3_sink MUST fail COMP1
        unfenced = audit.verify_synergy_dag_independent(
            {
                "id": "bad_taint",
                "title": "Bad Taint",
                "requires_conservation": False,
                "nodes": [{"node_id": "n1", "atom_id": "src_taint"}, {"node_id": "n2", "atom_id": "l3"}],
                "edges": [{"from": "n1", "to": "n2", "port_type": "RawDoc"}],
            },
            atoms,
        )
        self.assertFalse(unfenced["ok"])
        self.assertFalse(unfenced["taint_lattice_ok"])

        # Nonzero egress atom MUST fail COMP2
        leaky_dag = audit.verify_synergy_dag_independent(
            {
                "id": "bad_egress",
                "title": "Bad Egress",
                "requires_conservation": False,
                "nodes": [{"node_id": "n1", "atom_id": "fence"}, {"node_id": "n2", "atom_id": "leaky"}],
                "edges": [{"from": "n1", "to": "n2", "port_type": "CleanDoc"}],
            },
            atoms,
        )
        self.assertFalse(leaky_dag["ok"])
        self.assertFalse(leaky_dag["zero_egress_ok"])

        # Cycle MUST fail acyclicity
        cyclic = audit.verify_synergy_dag_independent(
            {
                "id": "bad_cycle",
                "title": "Cycle",
                "requires_conservation": False,
                "nodes": [{"node_id": "n1", "atom_id": "fence"}, {"node_id": "n2", "atom_id": "l3"}],
                "edges": [
                    {"from": "n1", "to": "n2", "port_type": "CleanDoc"},
                    {"from": "n2", "to": "n1", "port_type": "Signed"},
                ],
            },
            atoms,
        )
        self.assertFalse(cyclic["ok"])
        self.assertFalse(cyclic["dag_acyclic_ok"])

        # Missing minor_unit_percolator_guard when requires_conservation=True MUST fail COMP3
        no_cons = audit.verify_synergy_dag_independent(
            {
                "id": "bad_cons",
                "title": "Missing Conservation",
                "requires_conservation": True,
                "nodes": [{"node_id": "n1", "atom_id": "src_taint"}, {"node_id": "n2", "atom_id": "fence"}],
                "edges": [{"from": "n1", "to": "n2", "port_type": "RawDoc"}],
            },
            atoms,
        )
        self.assertFalse(no_cons["ok"])
        self.assertFalse(no_cons["conservation_ok"])

    def test_studio6_working_memory_16_permissions_and_ssrf_imds_gate(self) -> None:
        mem = audit.assemble_measured_working_memory(
            [
                {"id": "t1", "taint": "trusted", "priority": 10, "text": "Trusted short note."},
                {"id": "u1", "taint": "untrusted", "priority": 99, "text": "noise " * 700},
            ],
            budget_tokens=600,
        )
        self.assertTrue(mem["within_budget"])
        self.assertLessEqual(mem["used_tokens"], 600)
        self.assertEqual(mem["taint"], "trusted")
        self.assertEqual(mem["selected_count"], 1)

        perms = audit.audit_16_plain_language_permissions(REPO_ROOT)
        self.assertTrue(perms["ok"], f"Permission audit failed: {perms['errors']}")
        self.assertEqual(perms["entries_count"], 16)
        self.assertEqual(perms["clean_count"], 16)

        # Exhaustive SSRF/IMDS/WAN/scheme blocks (even with allow_private_lan=True!)
        for bad_url in (
            "http://169.254.169.254/latest/meta-data/",
            "http://[::ffff:169.254.169.254]/latest/meta-data/",
            "http://[fd00:ec2::254]/latest/meta-data/",
            "http://metadata.google.internal/computeMetadata/v1/",
            "http://203.0.113.42:8787/v1",
            "http://198.51.100.9:8787/v1",
            "http://192.0.2.5:8787/v1",
            "http://[::ffff:203.0.113.42]:8787/v1",
            "https://untrusted-cloud-proxy.invalid/v1",
            "http://192.168.1.10@169.254.169.254/latest/meta-data/",
            "file:///etc/passwd",
        ):
            r = audit.evaluate_ssrf_imds_gate(bad_url, allow_private_lan=True)
            self.assertFalse(r["allowed"], f"SSRF gate failed to block {bad_url}: {r}")

        # Air-gap hard lock blocks even private LAN until explicit opt-in
        self.assertFalse(audit.evaluate_ssrf_imds_gate("http://192.168.1.44:8787/v1", allow_private_lan=False)["allowed"])
        self.assertTrue(audit.evaluate_ssrf_imds_gate("http://192.168.1.44:8787/v1", allow_private_lan=True)["allowed"])
        self.assertTrue(audit.evaluate_ssrf_imds_gate("http://workstation.ts.net:8787/v1", allow_private_lan=True)["allowed"])

    def test_scrubbed_subprocess_env_strips_credentials(self) -> None:
        with mock.patch.dict(
            os.environ,
            {
                "PATH": "/usr/bin:/bin",
                "OPENAI_API_KEY": "sk-secret-do-not-leak",
                "AWS_SECRET_ACCESS_KEY": "aws-secret",
                "BROWSERSTACK_ACCESS_KEY": "bs-secret",
                "GITHUB_TOKEN": "ghp-secret",
            },
            clear=True,
        ):
            env = audit.scrubbed_subprocess_env()
            self.assertEqual(env.get("PATH"), "/usr/bin:/bin")
            for secret_key in ("OPENAI_API_KEY", "AWS_SECRET_ACCESS_KEY", "BROWSERSTACK_ACCESS_KEY", "GITHUB_TOKEN"):
                self.assertNotIn(secret_key, env)

    def test_cli_main_writes_valid_json_and_markdown_reports(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            out_json = Path(tmp) / "report.json"
            out_md = Path(tmp) / "report.md"
            rc = audit.main(
                [
                    "--repo-root",
                    str(REPO_ROOT),
                    "--force-python-fallback",
                    "--out-json",
                    str(out_json),
                    "--out-md",
                    str(out_md),
                    "--quiet",
                ]
            )
            self.assertEqual(rc, 0)
            self.assertTrue(out_json.is_file())
            self.assertTrue(out_md.is_file())
            parsed = json.loads(out_json.read_text(encoding="utf-8"))
            self.assertTrue(parsed["overall_ok"])
            self.assertEqual(parsed["scorecard"]["lean4_rows_verified"], 965)
            md_text = out_md.read_text(encoding="utf-8")
            self.assertIn("Holy Vibecode End-to-End 6-Studio", md_text)
            self.assertIn("965 / 965", md_text)
            self.assertIn("16 / 16", md_text)
            self.assertIn("0 B", md_text)


if __name__ == "__main__":
    unittest.main()
