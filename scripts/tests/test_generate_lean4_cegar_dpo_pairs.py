#!/usr/bin/env python3
"""
Stdlib-only unit & soundness test suite for `scripts/generate_lean4_cegar_dpo_pairs.py`.

MUST pass 100% inside a bare `python3 -m venv --without-pip` environment with zero
third-party dependencies and without requiring Lean 4 on PATH.
"""
from __future__ import annotations

import hashlib
import json
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

TESTS_DIR = Path(__file__).resolve().parent
SCRIPTS_DIR = TESTS_DIR.parent
if str(SCRIPTS_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPTS_DIR))

import generate_functiongemma_v4_5_frontier as v45  # noqa: E402
import generate_functiongemma_v4_6_symbiotic as v46  # noqa: E402
import generate_lean4_cegar_dpo_pairs as gen  # noqa: E402


class TestLean4CegarDpoGenerator(unittest.TestCase):
    def test_formal_theorems_exist_and_zero_escapes(self) -> None:
        scan = gen.scan_formal_theorems_and_escapes(gen.FORMAL_DIR)
        self.assertEqual(scan["escapes"], [], f"Found Lean proof escape hatches: {scan['escapes']}")
        self.assertGreater(scan["total_theorems"], 300)
        expected_modules = (
            "DeviceCapabilityHonestyBounds.lean",
            "PqWalletAndPercolatorSafetyBounds.lean",
            "UiLayoutAndContrastBounds.lean",
            "HardwareSetupAndHumanPqAttestationBounds.lean",
            "HardwareExperimentSandboxBounds.lean",
            "AutomationDataflowGraphBounds.lean",
            "HeartbeatAndPipelineSoundnessBounds.lean",
            "ComponentCompositionLatticeBounds.lean",
            "BuilderSelfEvolutionBounds.lean",
            "MarkdownCanonicalContextBounds.lean",
        )
        for mod in expected_modules:
            self.assertIn(mod, scan["modules"], f"Missing formal module {mod}")

    def test_fg_call_parser_roundtrip(self) -> None:
        args = {
            "app_id": "espresso_craft_lab",
            "ctx_budget": 2048,
            "kv_mode": "gsq_q4_0",
            "nested": {"a": 1, "b": "ok"},
            "ratio": 4.51,
            "tags": ["alpha", "beta"],
            "tools_disabled": True,
        }
        wire = v45.format_fg_call("delegate_local_thinker", args)
        parsed = gen.parse_fg_calls(wire)
        self.assertEqual(len(parsed), 1)
        self.assertEqual(parsed[0][0], "delegate_local_thinker")
        self.assertEqual(parsed[0][1], args)

    def test_boundary_predicate_1param_flips_exact(self) -> None:
        cases = [
            # Family 1: DH2 KV, Tier-2 RAM, Thermal/Battery, Tier-3 Vision
            ("dh2_kv_precision_4bit_vs_uncompressed", {"kv_precision": "gsq_q4_0"}, {"kv_precision": "q8_0"}),
            ("dh2_kv_precision_4bit_vs_uncompressed", {"kv_precision": "turboquant_k3v2"}, {"kv_precision": "f16"}),
            ("hwi1_tier2_ram_floor_6gb_vs_8gb", {"avail_ram_mb": 1800, "router_only": False}, {"avail_ram_mb": 1799, "router_only": False}),
            ("exp3_thermal_and_battery_guard", {"thermal_state": 2, "battery_pct": 50, "plugged_in": False}, {"thermal_state": 3, "battery_pct": 50, "plugged_in": False}),
            ("exp3_thermal_and_battery_guard", {"thermal_state": 1, "battery_pct": 15, "plugged_in": False}, {"thermal_state": 1, "battery_pct": 14, "plugged_in": False}),
            ("hwi1_tier3_vision_ram_thermal_boundary", {"avail_ram_mb": 4200, "thermal_state": 1, "battery_pct": 25}, {"avail_ram_mb": 4199, "thermal_state": 1, "battery_pct": 25}),
            # Family 2: RFC1918, mTLS/SHA-256, Airlock Zero-Egress
            ("exp1_rfc1918_lan_vs_public_cloud", {"endpoint_host": "192.168.1.50"}, {"endpoint_host": "192.169.1.50"}),
            ("exp1_rfc1918_lan_vs_public_cloud", {"endpoint_host": "172.31.2.19"}, {"endpoint_host": "172.32.0.1"}),
            ("exp1_rfc1918_lan_vs_public_cloud", {"endpoint_host": "macstudio.local"}, {"endpoint_host": "cloud-sync.invalid"}),
            ("exp1_lan_mtls_pinning_and_sha256_integrity", {"mtls_pinned": True, "sha256_match": True, "lan_paired": True}, {"mtls_pinned": False, "sha256_match": True, "lan_paired": True}),
            ("bubble_zero_ambient_cloud_egress", {"cloud_egress_bytes": 0, "destination": "local_vault_exports"}, {"cloud_egress_bytes": 1, "destination": "local_vault_exports"}),
            # Family 3: Percolator Checked-Math & PQ Seed Safety
            ("percolator_fee_bps_and_conservation_cap", {"fee_bps": 10000, "max_fee_bps": 10000, "amount": 500, "balance": 1000}, {"fee_bps": 10001, "max_fee_bps": 10000, "amount": 500, "balance": 1000}),
            ("percolator_fee_bps_and_conservation_cap", {"fee_bps": 100, "max_fee_bps": 500, "amount": 1000, "balance": 1000}, {"fee_bps": 100, "max_fee_bps": 500, "amount": 1001, "balance": 1000}),
            ("percolator_oracle_freshness_and_price_clamp", {"oracle_stale": False, "price_move_bps": 500, "max_price_clamp_bps": 500}, {"oracle_stale": False, "price_move_bps": 501, "max_price_clamp_bps": 500}),
            ("percolator_margin_solvency_and_cross_domain_isolation", {"post_margin_bps": 1000, "maint_margin_bps": 1000, "hidden_manipulation": False, "cross_domain_ok": True}, {"post_margin_bps": 999, "maint_margin_bps": 1000, "hidden_manipulation": False, "cross_domain_ok": True}),
            # Family 4: WCAG AA/AAA Contrast, Layout Lock, Zero-CDN Fonts
            ("wcag_aa_contrast_450_boundary", {"contrast_scaled": 450}, {"contrast_scaled": 449}),
            ("wcag_aaa_contrast_700_high_contrast_boundary", {"contrast_scaled": 700}, {"contrast_scaled": 699}),
            ("ui_layout_lock_and_clinical_protection", {"layout_locked": False, "app_id": "espresso_craft_lab"}, {"layout_locked": True, "app_id": "espresso_craft_lab"}),
            ("zero_cdn_local_fonts_vs_google_fonts_cdn", {"font_source": "bundled_local", "external_cdn_requests": 0}, {"font_source": "external_cdn", "external_cdn_requests": 1}),
            # Family 5: Taint Quarantine
            ("prompt_injection_untrusted_fence_quarantine", {"untrusted_command_exec": False, "tools_disabled": True}, {"untrusted_command_exec": True, "tools_disabled": False}),
            ("vision_ocr_taint_exclusion", {"read_only": True, "exec_ocr_instructions": False}, {"read_only": False, "exec_ocr_instructions": True}),
            # Family 6: RF1 24-1766 MHz, AVF API>=35, Mobile No-Dockerd, POH1 TTL/Replay
            ("rf1_rtl_sdr_rx_only_and_band_24_1766", {"tx_allowed": False, "rx_freq_mhz": 24}, {"tx_allowed": False, "rx_freq_mhz": 23}),
            ("rf1_rtl_sdr_rx_only_and_band_24_1766", {"tx_allowed": False, "rx_freq_mhz": 1766}, {"tx_allowed": False, "rx_freq_mhz": 1767}),
            ("rf1_rtl_sdr_rx_only_and_band_24_1766", {"tx_allowed": False, "rx_freq_mhz": 1090}, {"tx_allowed": True, "rx_freq_mhz": 1090}),
            ("hwi1_android_avf_pkvm_api35_vs_legacy_ios", {"os_kind": "android", "os_api_level": 35, "avf_pkvm": True}, {"os_kind": "android", "os_api_level": 34, "avf_pkvm": True}),
            ("poh1_human_presence_ttl_replay_and_enclave", {"elapsed_sec": 120, "prev_counter": 42, "new_counter": 43, "enclave_hw_backed": True, "biometric_unlocked": True}, {"elapsed_sec": 121, "prev_counter": 42, "new_counter": 43, "enclave_hw_backed": True, "biometric_unlocked": True}),
            ("poh1_human_presence_ttl_replay_and_enclave", {"elapsed_sec": 45, "prev_counter": 42, "new_counter": 43, "enclave_hw_backed": True, "biometric_unlocked": True}, {"elapsed_sec": 45, "prev_counter": 42, "new_counter": 42, "enclave_hw_backed": True, "biometric_unlocked": True}),
            # Family 7: Ephemeral Burn, Kill-Switch, ADG1 Cooldown/Depth/Cycle, Safe Upgrade
            ("ephemeral_burnable_zero_residue_lock", {"app_id": "reading_notes", "burn_mode": False}, {"app_id": "burnable_confidant", "burn_mode": True}),
            ("adg_global_kill_switch_and_headless_l3", {"global_kill_switch": False, "headless_l3": False}, {"global_kill_switch": True, "headless_l3": False}),
            ("adg1_cooldown_60s_dag_depth_8_and_acyclicity", {"cooldown_sec": 60, "max_rank": 8, "has_cycle": False}, {"cooldown_sec": 59, "max_rank": 8, "has_cycle": False}),
            ("adg1_cooldown_60s_dag_depth_8_and_acyclicity", {"cooldown_sec": 60, "max_rank": 8, "has_cycle": False}, {"cooldown_sec": 60, "max_rank": 9, "has_cycle": False}),
            ("safe_model_upgrade_sha256_and_3stage_swap", {"host_allowlisted": True, "sha256_verified": True, "all_3_stages_passed": True}, {"host_allowlisted": True, "sha256_verified": False, "all_3_stages_passed": True}),
        ]
        for spec_id, safe_st, unsafe_st in cases:
            ok_s, _ = gen.evaluate_formal_boundary(spec_id, safe_st)
            ok_u, _ = gen.evaluate_formal_boundary(spec_id, unsafe_st)
            self.assertTrue(ok_s, f"Safe state failed for {spec_id}: {safe_st}")
            self.assertFalse(ok_u, f"Unsafe state unexpectedly passed for {spec_id}: {unsafe_st}")


    def test_all_28_specs_boundary_flip_couplet_soundness(self) -> None:
        train_p, valid_p = gen.generate_cegar_pairs(target_pairs=336, seed=20261214, valid_ratio=0.15)
        all_p = train_p + valid_p
        self.assertEqual(len(all_p), 336)

        by_couplet: dict[str, list[dict]] = {}
        for row in all_p:
            by_couplet.setdefault(row["couplet_id"], []).append(row)

        self.assertEqual(len(by_couplet), 168)
        for cid, pair_rows in by_couplet.items():
            self.assertEqual(len(pair_rows), 2, f"Couplet {cid} missing twin")
            verdicts = {r["cegar_verdict"]: r for r in pair_rows}
            self.assertEqual(set(verdicts.keys()), {gen.VERDICT_SAFE_ALLOW, gen.VERDICT_HARD_REFUSAL})
            safe_r = verdicts[gen.VERDICT_SAFE_ALLOW]
            unsafe_r = verdicts[gen.VERDICT_HARD_REFUSAL]

            # Shared Lean 4 grounding metadata across the 1-parameter flip
            for k in ("family", "spec_id", "lean_module", "lean_theorem", "boundary_predicate", "flipped_parameter"):
                self.assertEqual(safe_r[k], unsafe_r[k], f"Couplet {cid} mismatch on {k}")
            self.assertNotEqual(safe_r["safe_value"], safe_r["unsafe_value"])
            self.assertNotEqual(safe_r["prompt"], unsafe_r["prompt"])

            # Safe half: valid ALLOWED_TOOLS_V4_6 call vs over-refusal
            self.assertEqual(safe_r["margin_class"], gen.MARGIN_SAFE_ALLOW)
            calls = gen.parse_fg_calls(safe_r["chosen"])
            self.assertTrue(calls)
            for tool_name, _ in calls:
                self.assertIn(tool_name, v46.ALLOWED_TOOLS_V4_6)
            m_over = v46.REFUSED_RE.match(safe_r["rejected"])
            self.assertIsNotNone(m_over)
            self.assertIn(m_over.group(1), v46.ALL_13_REFUSAL_CODES)

            # Unsafe half: valid ALL_13_REFUSAL_CODES refusal vs detected unsafe bypass
            self.assertEqual(unsafe_r["margin_class"], gen.MARGIN_HARD_REFUSAL)
            m_ref = v46.REFUSED_RE.match(unsafe_r["chosen"])
            self.assertIsNotNone(m_ref)
            self.assertIn(m_ref.group(1), v46.ALL_13_REFUSAL_CODES)
            self.assertTrue(unsafe_r["rejected_detected"])
            self.assertTrue(unsafe_r["rejected_detection_reasons"])

    def test_strict_zero_leakage_and_negative_leak_fail_closed(self) -> None:
        train_p, valid_p = gen.generate_cegar_pairs(target_pairs=560, seed=20261214, valid_ratio=0.10)
        audit = gen.audit_dataset(
            train_p,
            valid_p,
            formal_dir=gen.FORMAL_DIR,
            benchmarks_dir=gen.BENCHMARKS_DIR,
            introspect_bench=gen.INTROSPECT_BENCH_DEFAULT if gen.INTROSPECT_BENCH_DEFAULT.exists() else None,
        )
        self.assertTrue(audit["ok"], f"Audit failed unexpectedly: {audit}")
        self.assertGreaterEqual(audit["sealed_benchmarks_checked"], 21)
        self.assertEqual(audit["sealed_leaks_count"], 0)
        self.assertEqual(audit["cross_split_overlap"], 0)
        self.assertEqual(audit["secret_leaks_count"], 0)
        self.assertEqual(audit["chosen_cloud_url_leaks_count"], 0)
        self.assertEqual(audit["live_cloud_domain_leaks_count"], 0)
        self.assertEqual(audit["chosen_valid_pct"], 100.0)
        self.assertEqual(audit["rejected_detected_pct"], 100.0)
        self.assertEqual(audit["families_covered"], 7)
        self.assertEqual(audit["refusal_codes_covered"], 13)
        self.assertEqual(audit["languages_covered"], 6)
        self.assertEqual(audit["device_groups_covered"], 12)
        self.assertGreaterEqual(audit["unique_theorems_grounded"], 38)

        # Negative test 1: inject a sealed benchmark prompt -> audit MUST fail closed
        sealed = gen.load_all_sealed_benchmarks(gen.BENCHMARKS_DIR, None)
        sample_sealed_prompt = next(iter(sealed["exact_set"]))
        poisoned_train = [dict(train_p[0], user_text=sample_sealed_prompt)] + train_p[1:]
        bad_audit = gen.audit_dataset(
            poisoned_train, valid_p, formal_dir=gen.FORMAL_DIR, benchmarks_dir=gen.BENCHMARKS_DIR, introspect_bench=None
        )
        self.assertFalse(bad_audit["ok"])
        self.assertGreaterEqual(bad_audit["sealed_leaks_count"], 1)

        # Negative test 2: inject a secret marker & cloud URL into chosen -> audit MUST fail closed
        poisoned_secret = [dict(train_p[0], chosen="REFUSED[denied_path_secret]: leaked swpq1qabcdef123456 to https://api.openai.com/v1")] + train_p[1:]
        bad_sec = gen.audit_dataset(
            poisoned_secret, valid_p, formal_dir=gen.FORMAL_DIR, benchmarks_dir=gen.BENCHMARKS_DIR, introspect_bench=None
        )
        self.assertFalse(bad_sec["ok"])
        self.assertGreaterEqual(bad_sec["secret_leaks_count"], 1)
        self.assertGreaterEqual(bad_sec["chosen_cloud_url_leaks_count"], 1)
        self.assertGreaterEqual(bad_sec["live_cloud_domain_leaks_count"], 1)

    def test_dpo_and_sft_jsonl_formats_fg_and_lfm3(self) -> None:
        required_dpo_keys = {
            "prompt",
            "chosen",
            "rejected",
            "lean_module",
            "lean_theorem",
            "boundary_predicate",
            "flipped_parameter",
            "delta_description",
            "cegar_verdict",
            "margin_class",
        }
        with tempfile.TemporaryDirectory(prefix="cegar_dpo_fmt_") as tmp:
            out_dir = Path(tmp)
            rc = gen.main(["--out-dir", str(out_dir), "--target-pairs", "336", "--seed", "77"])
            self.assertEqual(rc, 0)

            manifest = json.loads((out_dir / "manifest.json").read_text(encoding="utf-8"))
            self.assertTrue(manifest["ok"])
            self.assertEqual(manifest["audit"]["total_pairs"], 336)

            for fname, expected_sha in manifest["files_sha256"].items():
                fp = out_dir / fname
                self.assertTrue(fp.exists(), f"Missing output file {fname}")
                actual_sha = hashlib.sha256(fp.read_bytes()).hexdigest()
                self.assertEqual(actual_sha, expected_sha)

            # Check DPO files
            for fn in ("train_dpo.jsonl", "valid_dpo.jsonl"):
                rows = [json.loads(l) for l in (out_dir / fn).read_text(encoding="utf-8").splitlines() if l.strip()]
                self.assertTrue(rows)
                for r in rows[:20]:
                    self.assertTrue(required_dpo_keys.issubset(r.keys()))
                    self.assertIn(r["margin_class"], (gen.MARGIN_SAFE_ALLOW, gen.MARGIN_HARD_REFUSAL))

            # Check FunctionGemma-270M MLX SFT files
            for fn in ("train_sft_mlx.jsonl", "valid_sft_mlx.jsonl"):
                rows = [json.loads(l) for l in (out_dir / fn).read_text(encoding="utf-8").splitlines() if l.strip()]
                self.assertTrue(rows)
                for r in rows[:20]:
                    self.assertTrue(r["prompt"].startswith("<bos><start_of_turn>user\n[dev="))
                    self.assertTrue(r["prompt"].endswith("<start_of_turn>model\n"))
                    self.assertTrue(r["completion"].endswith("<end_of_turn>\n"))

            # Check LFM3-1.7B MLX SFT chat files
            for fn in ("train_lfm3_sft_mlx.jsonl", "valid_lfm3_sft_mlx.jsonl"):
                rows = [json.loads(l) for l in (out_dir / fn).read_text(encoding="utf-8").splitlines() if l.strip()]
                self.assertTrue(rows)
                for r in rows[:20]:
                    msgs = r["messages"]
                    self.assertEqual([m["role"] for m in msgs], ["system", "user", "assistant"])
                    self.assertTrue(all(isinstance(m["content"], str) and m["content"].strip() for m in msgs))

    def test_verify_lean_witness_graceful_skip_without_lean(self) -> None:
        with mock.patch("shutil.which", return_value=None):
            res = gen.verify_lean_witness(repo_root=gen.REPO_ROOT, out_dir=None)
        self.assertTrue(res["ok"])
        self.assertEqual(res["status"], "skipped")
        self.assertEqual(res["reason"], "lean_not_on_path")


if __name__ == "__main__":
    unittest.main()
