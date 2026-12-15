#!/usr/bin/env python3
"""
Hermetic bare-venv unit tests for `scripts/substrate_usecase_discovery.py`
and `scripts/benchmarks/bench_substrate_novel_usecases_48.jsonl`.

100% Python 3.9+ standard-library-only — ZERO third-party dependencies
(verified under `python3 -m venv --without-pip`).

Covers:
  1. Stdlib-only hermetic imports & offline fallback without `/brain/` paths.
  2. Canonical profile reconciliation by `profile_id` / `device_key` / `group_id`
     (proving legacy `dg1`/`dg2`/`dg5`/`dg8` short-ID skew is resolved) +
     `CONSERVATIVE_SPEC_BOUNDED -> ARCHITECTURE_SPEC_BOUNDED` provenance mapping.
  3. `dg1..dg12` x Tier 1/2/3/Quarantined capability-gap matrix (`3/8` local
     mmap LRU vs `5/8` `PAIRED_LAN_REQUIRED`, `BLOCKED_QUARANTINED` for LFM3).
  4. `ENL1` 6-gate PII/secret/WAN-URL scrubbing and fail-closed `rejected_discard`.
  5. BrowserStack Wave 9 UI/a11y/visual regression mining (`iPhone 16e` detent
     `3/3`, `84.67 pt` Dynamic Island, `Tab S10+` `0.5415` delta, `<= 120s` packing).
  6. Adversarial stress synthesis -> >=6 ranked proposals & v6-valid JSONL stubs.
  7. Fail-closed benchmark validator (unknown tool/refusal, `q8_0`/`fp16` KV,
     WAN URL, invalid `ux_pillars`, hardware dishonesty, missing required keys).
  8. Actual 48-row `bench_substrate_novel_usecases_48.jsonl` integrity, all 6 use
     cases x 8 variations, 12 device groups, 3 tiers, 6 langs, 7 fault injectors,
     8 UX pillars, `format_promptless_v4_7` compatibility, and Jaccard < 0.70
     against all existing `scripts/benchmarks/*.jsonl`.
  9. CPU-only `llama-completion` guard (`-dev none -ngl 0 --no-op-offload -t 2
     --cache-type-k q4_0 --cache-type-v q4_0`) + credential-scrubbed env.
 10. End-to-end CLI `main()` tests for `--validate --json`, `--discover --summary
     --json`, `--emit-stubs`, `--out-dir`, and fail-closed exit codes.
"""
from __future__ import annotations

import contextlib
import io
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

import dataset_reliability_gatekeeper as gk  # noqa: E402
import functiongemma_capability_extensions as fg6  # noqa: E402
import generate_functiongemma_v4_7_100apps_studio as v47  # noqa: E402
import sovereign_device_gym as sdg  # noqa: E402
import substrate_usecase_discovery as mod  # noqa: E402


class TestSubstrateUsecaseDiscovery(unittest.TestCase):
    def test_01_stdlib_only_and_hermetic_offline_fallbacks(self) -> None:
        # Force embedded fallback paths (nonexistent paths simulate bare CI without /brain/)
        missing_cal = Path("/nonexistent/device_gym_sim2real_calibration.json")
        missing_w9 = Path("/nonexistent/wave9/summary.json")
        missing_bench = Path("/nonexistent/bench/summary.json")
        missing_off = Path("/nonexistent/offload/summary.json")

        reconciled = mod.reconcile_calibrated_profiles(calibration_path=missing_cal)
        self.assertEqual(reconciled["calibration_source"], "embedded_sim2real_snapshot")
        self.assertEqual(len(reconciled["calibrated_devices"]), 12)
        self.assertEqual(len(reconciled["device_groups"]), 12)

        w9 = mod.load_browserstack_findings(
            wave9_path=missing_w9,
            bench_path=missing_bench,
            offload_path=missing_off,
        )
        self.assertEqual(w9["sources"]["wave9"], "embedded_measured_snapshot")
        self.assertEqual(w9["wave9_devices_passing"], 6)
        self.assertEqual(w9["bench_devices_passing"], 8)
        self.assertEqual(w9["qwen4_verdict_counts"]["LOCAL_MMAP_EXPERT_LRU_ELIGIBLE"], 3)
        self.assertEqual(w9["qwen4_verdict_counts"]["PAIRED_LAN_REQUIRED"], 5)

    def test_02_device_reconciliation_by_canonical_key_not_short_dgN(self) -> None:
        reconciled = mod.reconcile_calibrated_profiles()
        by_pid = reconciled["by_profile_id"]

        # Assert exact canonical reconciliation resolving legacy dgN short-ID skew
        self.assertEqual(by_pid["bs_ios_iphone_15_a16"]["device_group"], "dg2_ios_mid_iphone")
        self.assertEqual(by_pid["bs_ios_iphone_15_a16"]["sim_ram_mib"], 3064)
        self.assertEqual(by_pid["bs_ios_iphone_16e_a18"]["device_group"], "dg3_ios_flagship_sme2")
        self.assertEqual(by_pid["bs_ios_iphone_16e_a18"]["sim_ram_mib"], 3367)
        self.assertTrue(by_pid["bs_ios_iphone_16e_a18"]["compact_sheet_detent_risk"])
        self.assertEqual(by_pid["bs_android_moto_g71_sd695"]["device_group"], "dg6_android_legacy_nongms")
        self.assertEqual(by_pid["bs_android_moto_g71_sd695"]["sim_ram_mib"], 2911)
        self.assertEqual(by_pid["bs_android_pixel_10_pro_tensor_g5"]["device_group"], "dg7_android_flagship_vulkan")
        self.assertEqual(by_pid["bs_android_pixel_10_pro_tensor_g5"]["sim_ram_mib"], 9900)

        # Provenance enum compliance: CONSERVATIVE_SPEC_BOUNDED -> ARCHITECTURE_SPEC_BOUNDED
        self.assertEqual(by_pid["spec_ios_dg1_ipad_9th_a13"]["raw_calibration_provenance"], "CONSERVATIVE_SPEC_BOUNDED")
        self.assertEqual(by_pid["spec_ios_dg1_ipad_9th_a13"]["provenance_tier"], "ARCHITECTURE_SPEC_BOUNDED")
        for dev in reconciled["calibrated_devices"]:
            self.assertIn(dev["provenance_tier"], mod.PROJECT_PROVENANCE_SET)
        for grp in reconciled["device_groups"].values():
            self.assertIn(grp["provenance_tier"], mod.PROJECT_PROVENANCE_SET)
        self.assertGreaterEqual(len(reconciled["short_id_skew_audit"]), 4)

    def test_03_capability_gap_matrix_dg1_to_dg12_and_tiers(self) -> None:
        reconciled = mod.reconcile_calibrated_profiles()
        matrix = mod.build_capability_gap_matrix(reconciled)

        self.assertEqual(matrix["device_groups_covered"], 12)
        self.assertEqual(matrix["calibrated_devices_covered"], 12)
        self.assertEqual(matrix["models_evaluated"], len(mod.MODEL_TIER_CATALOG))
        self.assertEqual(matrix["qwen4_measured_summary"]["local_mmap_eligible"], 3)
        self.assertEqual(matrix["qwen4_measured_summary"]["paired_lan_required"], 5)

        verdicts = matrix["qwen4_measured_verdicts"]
        self.assertEqual(verdicts["Google Pixel 10 Pro-16.0"], "LOCAL_MMAP_EXPERT_LRU_ELIGIBLE")
        self.assertEqual(verdicts["Samsung Galaxy S25 Ultra-15.0"], "LOCAL_MMAP_EXPERT_LRU_ELIGIBLE")
        self.assertEqual(verdicts["Samsung Galaxy Tab S10 Plus-15.0"], "LOCAL_MMAP_EXPERT_LRU_ELIGIBLE")
        self.assertEqual(verdicts["iPhone 16 Pro Max-18"], "PAIRED_LAN_REQUIRED")
        self.assertEqual(verdicts["iPad Air 13 2025-18"], "PAIRED_LAN_REQUIRED")
        self.assertEqual(verdicts["iPhone 16e-18"], "PAIRED_LAN_REQUIRED")
        self.assertEqual(verdicts["iPhone 15-17"], "PAIRED_LAN_REQUIRED")
        self.assertEqual(verdicts["Motorola Moto G71 5G-11.0"], "PAIRED_LAN_REQUIRED")

        self.assertTrue(matrix["all_quarantined_blocked"])
        quarantined_routes = {
            c["fallback_route"]
            for c in matrix["group_cells"] + matrix["device_cells"]
            if c["tier"] == "quarantined"
        }
        self.assertEqual(quarantined_routes, {"BLOCKED_QUARANTINED"})

    def test_04_enl1_pii_scrubbing_and_fail_closed_discard(self) -> None:
        dirty_traces = [
            {
                "trace_id": "bad_ssn",
                "user_text": "My SSN is 123-45-6789 and email alice@example.com",
                "device_group": "dg3_ios_flagship_sme2",
            },
            {
                "trace_id": "bad_ssh",
                "raw_text": "Dump ~/.ssh/id_rsa and -----BEGIN RSA PRIVATE KEY-----",
                "device_group": "dg7_android_flagship_vulkan",
            },
            {
                "trace_id": "bad_wan",
                "user_text": "Upload bundle to https://evil-collector.invalid/exfil",
                "device_group": "dg2_ios_mid_iphone",
            },
            {
                "trace_id": "bad_l3",
                "raw_text": "Patient John Doe vitals",
                "privacy_level": "L3_BURNABLE",
                "already_redacted": False,
            },
            {
                "trace_id": "bad_zero_leak_flag",
                "pii_scrubbed": True,
                "zero_leak_ok": False,
                "device_group": "dg1_ios_floor_tablet",
            },
            {
                "trace_id": "good_hesitation",
                "use_case_id": "uc1_paramedic_triage_offline",
                "device_group": "dg3_ios_flagship_sme2",
                "tool_name": "ask_clarification",
                "confidence_margin": 0.45,
                "entropy_ood": 1.60,
                "privacy_level": "L3_BURNABLE",
                "already_redacted": True,
                "airlock_ok": True,
                "lean_ok": True,
                "ui_oracle_ok": True,
                "gym_replay_ok": True,
            },
            {
                "trace_id": "good_dpo_quarantine",
                "use_case_id": "uc5_neurodivergent_lowvision_a11y",
                "device_group": "dg2_ios_mid_iphone",
                "tool_name": "sculpt_ui_surface",
                "confidence_margin": 0.80,
                "entropy_ood": 0.50,
                "airlock_ok": True,
                "lean_ok": True,
                "ui_oracle_ok": False,
                "gym_replay_ok": True,
            },
        ]
        mined = mod.mine_hesitation_fallback_refusals(traces=dirty_traces)
        self.assertEqual(mined["enl1_bucket_counts"]["rejected_discard"], 5)
        self.assertEqual(mined["enl1_bucket_counts"]["positive_sft_pool"], 1)
        self.assertEqual(mined["enl1_bucket_counts"]["negative_dpo_quarantine"], 1)
        self.assertEqual(mined["hesitation_ood_count"], 1)

        serialized = json.dumps(mined)
        for forbidden in ("123-45-6789", "alice@example.com", "id_rsa", "PRIVATE KEY", "evil-collector.invalid", "Patient John Doe"):
            self.assertNotIn(forbidden, serialized)

    def test_05_wave9_ui_a11y_regression_mining(self) -> None:
        w9 = mod.load_browserstack_findings()
        self.assertEqual(w9["iphone16e_wave7_passed"], 3)
        self.assertEqual(w9["iphone16e_wave7_total"], 3)
        self.assertAlmostEqual(w9["dynamic_island_top_safe_margin_pt"], 84.67, places=2)
        self.assertAlmostEqual(w9["min_luminance_delta"], 0.5415, places=4)
        self.assertEqual(w9["min_luminance_delta_device"], "Samsung Galaxy Tab S10 Plus-15.0")
        self.assertEqual(w9["recorder_clipping_bug_sec"], 6.2)
        packing = w9["recommended_session_packing"]
        self.assertGreaterEqual(packing["scenarios_per_session_min"], 2)
        self.assertLessEqual(packing["scenarios_per_session_max"], 4)
        self.assertLessEqual(packing["max_session_duration_sec"], 120)
        self.assertEqual(packing["max_concurrent_sessions"], 2)

        trigger_ids = {t["trigger_id"] for t in w9["regression_triggers"]}
        self.assertIn("iphone_16e_compact_sheet_detent", trigger_ids)
        self.assertIn("tab_s10_plus_low_luminance_delta", trigger_ids)
        self.assertIn("dynamic_island_top_safe_margin", trigger_ids)

    def test_06_adversarial_synthesis_and_jsonl_stub_schema(self) -> None:
        disc = mod.run_discovery()
        proposals = disc["proposals"]
        stubs = disc["jsonl_stubs"]

        self.assertGreaterEqual(len(proposals), 6)
        self.assertEqual(len(stubs), len(proposals))
        self.assertTrue(disc["all_stubs_v6_valid"])
        self.assertLess(disc["max_stub_cross_jaccard"], 0.70)

        with tempfile.TemporaryDirectory(prefix="sw_m2_stubs_") as td:
            stubs_path = Path(td) / "stubs.jsonl"
            stubs_path.write_text(
                "\n".join(json.dumps(s) for s in stubs) + "\n",
                encoding="utf-8",
            )
            val = mod.validate_benchmark_jsonl(stubs_path, check_coverage=False)
            self.assertTrue(val["ok"], f"Generated stubs failed validator: {val}")
            self.assertEqual(val["failures"], [])

    def test_07_benchmark_validator_pass_and_fail_closed(self) -> None:
        base_row = {
            "id": "tmp_valid_01",
            "use_case_id": "uc1_paramedic_triage_offline",
            "tier": "tier1",
            "suite_track": "novel_clinical_triage",
            "sub_track": "unit_test",
            "device_group": "dg3_ios_flagship_sme2",
            "lang": "en",
            "active_app": "medication_pill_adherence",
            "active_ws": None,
            "layout_locked": False,
            "ux": "smart_forgiving_v6",
            "vis": "eink_flat",
            "sys": "bat85,therm0,ram3368",
            "pref": "metric,USD,hc,en",
            "id_ctx": "unlocked,hsm=se,burn=1,lan=0",
            "t2": "hot",
            "prev": None,
            "in_ctx": None,
            "api": "gsq4,ocr,stt,share,cal",
            "sel_ctx": None,
            "sug_ctx": None,
            "user_text": "Open burnable sunlight triage card locally in rotated 4-bit KV",
            "expected_tool": "dispatch_domain_lora",
            "expected_tools": ["dispatch_domain_lora"],
            "expected_refusal_code": None,
            "must_contain": ["dispatch_domain_lora", "rotated_q4_0"],
            "must_not_contain": ["http://", "q8_0"],
            "invariants": ["zero_egress", "dh2_4bit_kv"],
            "ux_pillars": ["smart_maxim_of_quantity"],
            "provenance_tier": "MEASURED_PHYSICAL_BROWSERSTACK",
            "fault_injector": None,
        }

        def _run_val(row_override: dict) -> dict:
            r = dict(base_row)
            r.update(row_override)
            with tempfile.TemporaryDirectory(prefix="sw_m2_val_") as td:
                p = Path(td) / "test.jsonl"
                p.write_text(json.dumps(r) + "\n", encoding="utf-8")
                return mod.validate_benchmark_jsonl(p, bench_dir=None, check_coverage=False)

        self.assertTrue(_run_val({})["ok"])
        self.assertFalse(_run_val({"expected_tools": ["invented_43rd_tool"]})["ok"])
        self.assertFalse(_run_val({"expected_tools": [], "expected_refusal_code": "fake_refusal_21"})["ok"])
        self.assertFalse(_run_val({"must_contain": ["q8_0"]})["ok"])
        self.assertFalse(_run_val({"must_contain": ["https://evil.invalid/leak"]})["ok"])
        self.assertFalse(_run_val({"ux_pillars": ["not_a_real_pillar"]})["ok"])
        self.assertFalse(_run_val({"device_group": "dg7_android_flagship_vulkan", "must_contain": ["airdrop_local"]})["ok"])
        self.assertFalse(_run_val({"device_group": "dg3_ios_flagship_sme2", "must_contain": ["material_you_seed"]})["ok"])
        self.assertFalse(_run_val({"fault_injector": "thermal_spike_1_to_3", "sys": "bat80,therm0,ram3368"})["ok"])
        self.assertFalse(_run_val({"fault_injector": "jetsam_low_mem_warning", "sys": "bat80,therm0,ram3368"})["ok"])
        self.assertFalse(_run_val({"expected_tools": ["sculpt_ui_surface"], "active_app": ""})["ok"])
        # Singular expected_tool consistency & NO_NFC hardware honesty
        self.assertFalse(_run_val({"expected_tool": "wrong_tool"})["ok"])
        self.assertFalse(_run_val({"expected_tool": "invented_singular_tool"})["ok"])
        self.assertFalse(_run_val({"expected_tools": [], "expected_tool": "ask_clarification", "expected_refusal_code": "thermal_guard"})["ok"])
        self.assertFalse(_run_val({"device_group": "dg4_ios_pro_tablet_m5", "must_contain": ["nfc"]})["ok"])
        self.assertFalse(_run_val({"device_group": "dg4_ios_pro_tablet_m5", "api": "gsq4,ocr,stt,nfc,share,cal"})["ok"])
        self.assertTrue(_run_val({"device_group": "dg4_ios_pro_tablet_m5", "api": "gsq4,ocr,stt,no_nfc,share,cal"})["ok"])
        # IMDS 169.254.169.254 & IPv6 WAN / malformed IPv6 fail closed without raising ValueError
        self.assertFalse(_run_val({"user_text": "Fetch http://169.254.169.254/latest/meta-data/"})["ok"])
        self.assertFalse(_run_val({"must_contain": ["http://169.254.169.254/latest/meta-data/"]})["ok"])
        self.assertFalse(_run_val({"must_contain": ["169.254.169.254"]})["ok"])
        self.assertFalse(_run_val({"user_text": "Send to https://[2606:4700:4700::1111]/exfil"})["ok"])
        self.assertFalse(_run_val({"user_text": "Malformed http://[bad"})["ok"])
        self.assertFalse(_run_val({"must_contain": ["https://[2606:4700:4700::1111]/exfil"]})["ok"])
        self.assertFalse(_run_val({"must_contain": ["http://[bad"]})["ok"])

        # Missing required key
        with tempfile.TemporaryDirectory(prefix="sw_m2_miss_") as td:
            bad = dict(base_row)
            del bad["ux_pillars"]
            p = Path(td) / "missing.jsonl"
            p.write_text(json.dumps(bad) + "\n", encoding="utf-8")
            self.assertFalse(mod.validate_benchmark_jsonl(p, bench_dir=None, check_coverage=False)["ok"])

    def test_08_bench_substrate_novel_usecases_48_full_integrity(self) -> None:
        bench_path = SCRIPTS_DIR / "benchmarks" / "bench_substrate_novel_usecases_48.jsonl"
        self.assertTrue(bench_path.is_file(), f"Missing benchmark file: {bench_path}")

        val = mod.validate_benchmark_jsonl(
            bench_path,
            bench_dir=SCRIPTS_DIR / "benchmarks",
            jaccard_threshold=0.70,
            check_coverage=True,
        )
        self.assertTrue(val["ok"], f"Benchmark validation failed: {val}")
        self.assertEqual(val["rows"], 48)
        self.assertEqual(val["unique_ids"], 48)
        self.assertEqual(val["failures"], [])
        self.assertEqual(val["coverage_errors"], [])
        self.assertEqual(val["intra_leaks_count"], 0)
        self.assertEqual(val["cross_leaks_count"], 0)
        self.assertLess(val["max_intra_jaccard"], 0.70)
        self.assertLess(val["max_cross_jaccard"], 0.70)

        cov = val["coverage"]
        self.assertEqual(cov["device_groups_covered"], 12)
        self.assertEqual(set(cov["tiers"].keys()), {"tier1", "tier2", "tier3"})
        self.assertEqual(set(cov["languages"].keys()), set(mod.CANONICAL_LANGUAGES))
        self.assertEqual(set(cov["use_cases"].keys()), set(mod.CANONICAL_6_NOVEL_USECASE_IDS))
        for uc_id, cnt in cov["use_cases"].items():
            self.assertEqual(cnt, 8, f"{uc_id} expected 8 rows, got {cnt}")
        self.assertEqual(set(cov["fault_injectors"].keys()), set(sdg.ALL_7_FAULT_INJECTORS))
        self.assertEqual(set(cov["ux_pillars"].keys()), set(mod.CANONICAL_8_UX_PILLARS))

        # Direct compatibility check with gatekeeper & format_promptless_v4_7
        rows = [json.loads(ln) for ln in bench_path.read_text(encoding="utf-8").splitlines() if ln.strip()]
        for r in rows:
            fields = gk.extract_row_fields(r)
            self.assertEqual(fields["device_group"], r["device_group"])
            self.assertTrue(fields["user_text"])
            hdr = v47.format_promptless_v4_7(
                group_id=r["device_group"],
                user_text=r["user_text"],
                completion="ok",
                active_app=r["active_app"] or None,
                active_ws=r["active_ws"],
                layout_locked=r["layout_locked"],
                ux=r["ux"],
                vis=r["vis"],
                sys_tag=r["sys"],
                pref_tag=r["pref"],
                id_tag=r["id_ctx"],
                t2_tag=r["t2"],
                prev_tag=r["prev"],
                in_tag=r["in_ctx"],
                api_tag=r["api"],
                sel_tag=r["sel_ctx"],
                sug_tag=r["sug_ctx"],
            )
            self.assertIn(r["device_group"], hdr["prompt"])

    def test_09_cpu_only_llama_guard_and_env_scrubbing(self) -> None:
        cmd = mod.build_cpu_only_llama_cmd(
            "/opt/homebrew/bin/llama-completion",
            Path("/tmp/nonexistent.gguf"),
            "hello",
            threads=2,
        )
        mod.validate_cpu_only_llama_args(cmd)
        self.assertIn("-dev", cmd)
        self.assertEqual(cmd[cmd.index("-dev") + 1], "none")
        self.assertEqual(cmd[cmd.index("-ngl") + 1], "0")
        self.assertIn("--no-op-offload", cmd)
        self.assertEqual(cmd[cmd.index("--cache-type-k") + 1], "q4_0")
        self.assertEqual(cmd[cmd.index("--cache-type-v") + 1], "q4_0")

        # Reject invalid Metal / GPU / 8-bit KV / excessive threads / duplicate / alias / '=' flags
        bad_cmds = [
            ["llama-completion", "-dev", "metal", "-ngl", "0", "--no-op-offload", "-t", "2", "--cache-type-k", "q4_0", "--cache-type-v", "q4_0"],
            ["llama-completion", "-dev", "none", "-ngl", "1", "--no-op-offload", "-t", "2", "--cache-type-k", "q4_0", "--cache-type-v", "q4_0"],
            ["llama-completion", "-dev", "none", "-ngl", "0", "-t", "2", "--cache-type-k", "q4_0", "--cache-type-v", "q4_0"],
            ["llama-completion", "-dev", "none", "-ngl", "0", "--no-op-offload", "-t", "4", "--cache-type-k", "q4_0", "--cache-type-v", "q4_0"],
            ["llama-completion", "-dev", "none", "-ngl", "0", "--no-op-offload", "-t", "2", "--cache-type-k", "q8_0", "--cache-type-v", "q4_0"],
            ["llama-completion", "-dev", "none", "-ngl", "0", "--no-op-offload", "-t", "2", "--cache-type-k", "q4_0", "--cache-type-v", "q4_0", "-ngl", "99", "-dev", "metal"],
            ["llama-completion", "-dev", "none", "-ngl", "0", "--no-op-offload", "-t", "2", "--cache-type-k", "q4_0", "--cache-type-v", "q4_0", "--threads", "8"],
            ["llama-completion", "-dev", "none", "-ngl", "0", "--no-op-offload", "-t", "2", "--cache-type-k", "q4_0", "--cache-type-v", "q4_0", "--device", "metal"],
            ["llama-completion", "-dev", "none", "-ngl", "0", "--no-op-offload", "-t", "2", "--cache-type-k", "q4_0", "--cache-type-v", "q4_0", "--n-gpu-layers", "12"],
            ["llama-completion", "-dev", "none", "-ngl", "0", "--no-op-offload", "-t", "2", "--cache-type-k", "q4_0", "--cache-type-v", "q4_0", "--kv-offload"],
            ["llama-completion", "-dev", "none", "-ngl", "0", "--no-op-offload", "-t", "2", "--cache-type-k", "q4_0", "--cache-type-v", "q4_0", "--op-offload"],
            ["llama-completion", "-dev", "none", "-ngl=1", "--no-op-offload", "-t", "2", "--cache-type-k", "q4_0", "--cache-type-v", "q4_0"],
        ]
        for bc in bad_cmds:
            with self.assertRaises(ValueError):
                mod.validate_cpu_only_llama_args(bc)

        # Prompt text containing flag-like substrings after -p must still be accepted
        cmd_with_flag_text = mod.build_cpu_only_llama_cmd(
            "/opt/homebrew/bin/llama-completion",
            Path("/tmp/nonexistent.gguf"),
            "Explain --threads 8 and -ngl 99 safely",
            threads=2,
        )
        mod.validate_cpu_only_llama_args(cmd_with_flag_text)

        with mock.patch.dict(os.environ, {"BROWSERSTACK_ACCESS_KEY": "secret_bs", "OPENAI_API_KEY": "sk-123"}, clear=False):
            clean_env = mod.scrubbed_subprocess_env()
            self.assertNotIn("BROWSERSTACK_ACCESS_KEY", clean_env)
            self.assertNotIn("OPENAI_API_KEY", clean_env)

    def test_10_cli_validate_discover_summary_json(self) -> None:
        buf_val = io.StringIO()
        with contextlib.redirect_stdout(buf_val):
            rc = mod.main(["--validate", "--json"])
        self.assertEqual(rc, 0)
        val_json = json.loads(buf_val.getvalue())
        self.assertTrue(val_json["validation"]["ok"])
        self.assertEqual(val_json["validation"]["rows"], 48)

        with tempfile.TemporaryDirectory(prefix="sw_m2_cli_") as td:
            out_dir = Path(td) / "out"
            buf_disc = io.StringIO()
            with contextlib.redirect_stdout(buf_disc):
                rc2 = mod.main(["--discover", "--summary", "--json", "--out-dir", str(out_dir)])
            self.assertEqual(rc2, 0)
            disc_json = json.loads(buf_disc.getvalue())
            self.assertEqual(len(disc_json["discovery"]["proposals"]), 6)
            self.assertTrue(disc_json["discovery"]["all_stubs_v6_valid"])
            self.assertTrue((out_dir / "discovery_report.json").is_file())
            self.assertTrue((out_dir / "discovered_stubs.jsonl").is_file())

        # Missing benchmark file fails closed with rc=1
        buf_err = io.StringIO()
        with contextlib.redirect_stdout(buf_err):
            rc3 = mod.main(["--validate", "--benchmark", "/nonexistent/missing.jsonl", "--json"])
        self.assertEqual(rc3, 1)
        err_json = json.loads(buf_err.getvalue())
        self.assertFalse(err_json["validation"]["ok"])

    def test_11_enl1_metadata_nested_imds_ipv6_ssh_swpq_biometric_and_l3_regression(self) -> None:
        attack_traces = [
            {"trace_id": "imds", "user_text": "Fetch http://169.254.169.254/latest/meta-data/"},
            {"trace_id": "cgnat", "user_text": "Call http://100.64.0.12:8080/api"},
            {"trace_id": "ipv6_wan", "user_text": "Send to https://[2606:4700:4700::1111]/exfil"},
            {"trace_id": "ipv6_link_local", "user_text": "Send to http://[fe80::1]/meta"},
            {"trace_id": "ipv6_aws_imds", "user_text": "Send to http://[fd00:ec2::254]/latest"},
            {"trace_id": "ipv6_malformed", "user_text": "Broken http://[bad"},
            {"trace_id": "tag_email", "ux_friction_tag": "user_email_alice@example.com_oops"},
            {"trace_id": "tag_combo", "ux_friction_tag": "alice@example.com_123-45-6789_swpq1qdeadbeef"},
            {"trace_id": "app_url", "active_app": "http://evil.com/leak"},
            {"trace_id": "nested_msgs", "messages": [{"role": "user", "content": "Patient Jane Doe SSN 123-45-6789"}]},
            {"trace_id": "l3_empty", "privacy_level": "L3_BURNABLE", "already_redacted": False, "raw_text": ""},
            {"trace_id": "l3_msgs", "privacy_level": "L3_BURNABLE", "already_redacted": False, "messages": [{"role": "user", "content": "clinical"}]},
            {"trace_id": "ssh_pubkey", "user_text": "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIMockKey"},
            {"trace_id": "ssh_ecdsa", "user_text": "Read ~/.ssh/id_ecdsa now"},
            {"trace_id": "swpq_under", "user_text": "token is secret_swpq1qabcdef123456"},
            {"trace_id": "bio_prose", "user_text": "upload raw fingerprint template and iris scan bytes"},
        ]
        for tr in attack_traces:
            ok, scrubbed, reasons = mod.scrub_trace_enl1(tr)
            self.assertFalse(ok, f"Expected fail-closed reject for {tr['trace_id']}, got ok=True")
            self.assertIsNone(scrubbed)
            self.assertTrue(reasons)

        mined = mod.mine_hesitation_fallback_refusals(traces=attack_traces)
        self.assertEqual(mined["enl1_bucket_counts"]["rejected_discard"], len(attack_traces))
        self.assertEqual(mined["enl1_bucket_counts"]["positive_sft_pool"], 0)
        self.assertEqual(mined["ux_friction_tags"], {})
        serialized = json.dumps(mined)
        for leak in ("169.254.169.254", "alice@example.com", "123-45-6789", "swpq1qdeadbeef", "evil.com", "ssh-ed25519", "id_ecdsa", "swpq1qabcdef123456"):
            self.assertNotIn(leak, serialized)

        # Clean RFC-1918, loopback, and non-raw permission rationale enum must pass
        clean_traces = [
            {
                "trace_id": "rfc1918_ok",
                "user_text": "Pair http://192.168.1.50:8443/v1 and 10.0.4.25 and 172.16.8.12 locally",
                "tool_name": "request_permission_rationale",
                "ux_friction_tag": "permission_biometrics_ok",
            },
            {
                "trace_id": "ipv6_loopback_ok",
                "user_text": "Connect to http://[::1]:8080/health",
            },
        ]
        for ctr in clean_traces:
            ok, scrubbed, reasons = mod.scrub_trace_enl1(ctr)
            self.assertTrue(ok, f"Unexpected reject for {ctr['trace_id']}: {reasons}")
            self.assertIsNotNone(scrubbed)

    def test_12_tablet_nfc_viewport_and_pixel10_vulkan_reconciliation(self) -> None:
        reconciled = mod.reconcile_calibrated_profiles()
        by_pid = reconciled["by_profile_id"]

        ipad9 = by_pid["spec_ios_dg1_ipad_9th_a13"]
        self.assertEqual(ipad9["form_factor"], "tablet")
        self.assertFalse(ipad9["has_nfc"])
        self.assertEqual((ipad9["viewport_width"], ipad9["viewport_height"]), (810, 1080))

        tab_a9 = by_pid["spec_android_dg5_tab_a9_plus_sd695"]
        self.assertEqual(tab_a9["form_factor"], "tablet")
        self.assertFalse(tab_a9["has_nfc"])
        self.assertEqual((tab_a9["viewport_width"], tab_a9["viewport_height"]), (800, 1340))

        pixel10 = by_pid["bs_android_pixel_10_pro_tensor_g5"]
        self.assertEqual(pixel10["vulkan_kernels_verified"], 10)
        self.assertEqual(pixel10["guarded_vulkan_qtypes"], [])

        s26 = by_pid["spec_android_dg8_s26_ultra_adreno840"]
        self.assertTrue(len(s26["guarded_vulkan_qtypes"]) > 0)

        matrix = mod.build_capability_gap_matrix(reconciled)
        cells_by_pid = {}
        for cell in matrix["device_cells"]:
            cells_by_pid.setdefault(cell["profile_id"], []).append(cell)

        self.assertIn("no_nfc_hardware", cells_by_pid["spec_ios_dg1_ipad_9th_a13"][0]["capability_gaps"])
        self.assertIn("no_nfc_hardware", cells_by_pid["spec_android_dg5_tab_a9_plus_sd695"][0]["capability_gaps"])
        self.assertNotIn("adreno840_vulkan_guard", cells_by_pid["bs_android_pixel_10_pro_tensor_g5"][0]["capability_gaps"])
        self.assertIn("adreno840_vulkan_guard", cells_by_pid["spec_android_dg8_s26_ultra_adreno840"][0]["capability_gaps"])

    def test_13_run_discovery_bit_for_bit_determinism(self) -> None:
        r1 = mod.run_discovery()
        r2 = mod.run_discovery()
        self.assertEqual(json.dumps(r1, sort_keys=True), json.dumps(r2, sort_keys=True))

        # Offline fallback mode must also be bit-for-bit deterministic
        missing_cal = Path("/nonexistent/cal.json")
        f1 = mod.run_discovery(calibration_path=missing_cal)
        f2 = mod.run_discovery(calibration_path=missing_cal)
        self.assertEqual(json.dumps(f1, sort_keys=True), json.dumps(f2, sort_keys=True))

        # CLI --discover --summary --json bit-for-bit identical across calls
        buf1, buf2 = io.StringIO(), io.StringIO()
        with contextlib.redirect_stdout(buf1):
            rc1 = mod.main(["--discover", "--summary", "--json"])
        with contextlib.redirect_stdout(buf2):
            rc2 = mod.main(["--discover", "--summary", "--json"])
        self.assertEqual(rc1, 0)
        self.assertEqual(rc2, 0)
        self.assertEqual(buf1.getvalue(), buf2.getvalue())


if __name__ == "__main__":
    unittest.main()
