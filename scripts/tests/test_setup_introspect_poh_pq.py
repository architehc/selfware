#!/usr/bin/env python3
"""
Hermetic Python 3.9+ stdlib-only unittest suite for:
  1. `scripts/probe_hardware_setup_and_poh_pq.py`
     (Live host probe, 16-device real-silicon capability matrix, thermal/battery
      downshift policy, Lean DH2 4-bit LFM3 KV lock, OS-honest container execution,
      and 8 `swpoh1` Proof-of-Human post-quantum security checks)
  2. `scripts/benchmarks/bench_setup_introspect_poh_pq.jsonl`
     (48 unseen sealed cases across 4 balanced tracks, zero cross-benchmark overlap)
  3. `scripts/generate_setup_introspect_poh_pq_dataset.py`
     (Deterministic 5-track 90/10 FunctionGemma v4.10 dataset, 8 languages, ~50%
      header dropout, FunctionGemma call grammar, UI oracle gate, strict 0-leakage
      against EVERY `scripts/benchmarks/*.jsonl` file)

Runs cleanly inside BOTH system Python AND a fresh bare `venv` with ZERO third-party deps.
"""
from __future__ import annotations

import io
import json
import sys
import tempfile
import unittest
from collections import Counter
from contextlib import redirect_stdout
from pathlib import Path

THIS_DIR = Path(__file__).resolve().parent
SCRIPTS_DIR = THIS_DIR.parent
REPO_ROOT = SCRIPTS_DIR.parent
BENCH_DIR = SCRIPTS_DIR / "benchmarks"
if str(SCRIPTS_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPTS_DIR))

import generate_functiongemma_v4_5_frontier as v45  # noqa: E402
import generate_functiongemma_v4_6_symbiotic as v46  # noqa: E402
import generate_functiongemma_v4_7_100apps_studio as v47  # noqa: E402
import generate_setup_introspect_poh_pq_dataset as gen_v410  # noqa: E402
import probe_hardware_setup_and_poh_pq as hw_probe  # noqa: E402


class TestLiveHostAnd16DeviceHardwareMatrix(unittest.TestCase):
    def test_live_host_probe_readonly_and_structured(self) -> None:
        host = hw_probe.probe_live_host()
        self.assertEqual(host["probe_mode"], "read_only_live_host")
        self.assertTrue(bool(host["os"]["system"]))
        self.assertTrue(bool(host["os"]["arch"]))
        self.assertGreaterEqual(host["cpu_and_gpu"]["logical_cores"], 1)
        self.assertGreater(host["memory"]["total_ram_mb"], 0)
        self.assertGreater(host["memory"]["available_ram_mb"], 0)
        self.assertGreater(host["storage"]["free_disk_gb"], 0.0)
        self.assertIn("detected_runtimes", host["containers_detected"])

        caps = host["capabilities"]
        self.assertTrue(caps["tier1_router"]["runnable"])
        self.assertTrue(caps["tier2_builder"]["dh2_kv_strictly_4bit_verified"])
        self.assertIn(caps["tier2_builder"]["kv_precision"], hw_probe.ALLOWED_LFM3_KV_MODES)
        self.assertNotIn(caps["tier2_builder"]["kv_precision"], hw_probe.FORBIDDEN_LFM3_KV_MODES)
        self.assertTrue(len(caps["plain_language_setup_advice"]) > 30)

    def test_all_16_devices_present_with_dh2_container_and_sensor_honesty(self) -> None:
        report = hw_probe.build_hardware_matrix_report(include_live_host=True)
        devices = report["mobile_edge_device_matrix"]
        self.assertEqual(len(devices), 16)
        self.assertEqual(report["summary"]["browserstack_measured_count"], 14)
        self.assertEqual(report["summary"]["edge_low_ram_count"], 2)
        self.assertEqual(report["summary"]["total_profiles_including_host"], 17)

        expected_names = {
            "Samsung Galaxy S25 Ultra",
            "Google Pixel 10 Pro",
            "Samsung Galaxy Tab S11",
            "Samsung Galaxy S20",
            "OnePlus 13R",
            "Motorola Moto G71 5G",
            "Samsung Galaxy S26",
            "Google Pixel 8",
            "Google Pixel 6",
            "OnePlus 11R",
            "iPhone 17 Pro",
            "iPad Pro 13 2025",
            "iPad 9th",
            "iPhone 13",
            "2 GB Android Go",
            "iPhone SE 3rd (4 GB)",
        }
        got_names = {d["display_name"] for d in devices}
        self.assertEqual(got_names, expected_names)

        by_id = {d["device_id"]: d for d in devices}

        # 1. Global invariants
        inv = report["summary"]["invariants"]
        self.assertTrue(inv["dh2_all_lfm3_kv_strictly_4bit"])
        self.assertTrue(inv["ios_never_claims_local_dockerd"])
        self.assertTrue(inv["android_le34_never_claims_local_dockerd_or_avf"])

        # 2. OS-honest container execution checks
        for d in devices:
            ce = d["container_execution"]
            # No unprivileged mobile OS ever claims local root dockerd
            self.assertFalse(ce["local_dockerd_supported"], f"{d['display_name']} falsely claimed local dockerd")
            if d["platform"] == "ios":
                self.assertEqual(ce["tier"], "InProcessWasiOrPairedLan")
                self.assertFalse(ce["local_avf_pkvm_rootless_podman_supported"])
            elif d["platform"] == "android" and (d["api_level"] or 0) <= 34:
                self.assertEqual(ce["tier"], "InProcessWasiOrPairedLan")
                self.assertFalse(ce["local_avf_pkvm_rootless_podman_supported"])

        # Android 15/16 AVF pKVM devices (including Pixel 10 Pro Android 16 AVF)
        for avf_id in ("pixel_10_pro", "galaxy_s25_ultra", "galaxy_s26", "galaxy_tab_s11", "oneplus_13r"):
            self.assertEqual(by_id[avf_id]["container_execution"]["tier"], "AndroidAvfPkvmRootlessPodman")
            self.assertTrue(by_id[avf_id]["container_execution"]["local_avf_pkvm_rootless_podman_supported"])

        # 3. Edge & Rule-3 hardware honesty spot checks
        go2 = by_id["android_go_2gb"]
        self.assertEqual(go2["tier2_builder"]["effective_residency_mode"], "RouterOnly")
        self.assertFalse(go2["tier2_builder"]["runnable"])
        self.assertFalse(go2["tier3_vision_and_workstation"]["gemma4_e4b_vlm_runnable"])
        self.assertAlmostEqual(go2["tier1_router"]["recommended_size_mib"], 184.78, places=2)
        self.assertFalse(go2["sensors_and_enclave"]["nfc"])

        ip13 = by_id["iphone_13"]
        self.assertFalse(ip13["sensors_and_enclave"]["dynamic_island"])
        self.assertFalse(ip13["sensors_and_enclave"]["lidar"])
        self.assertEqual(ip13["tier2_builder"]["effective_residency_mode"], "SingleResidentSwap")

        ipad9 = by_id["ipad_9th"]
        self.assertFalse(ipad9["sensors_and_enclave"]["dynamic_island"])
        self.assertFalse(ipad9["sensors_and_enclave"]["nfc"])
        self.assertFalse(ipad9["tier3_vision_and_workstation"]["gemma4_e4b_vlm_runnable"])

        s20 = by_id["galaxy_s20"]
        self.assertFalse(s20["sensors_and_enclave"]["offline_stt_supported"])
        g71 = by_id["moto_g71_5g"]
        self.assertFalse(g71["sensors_and_enclave"]["offline_stt_supported"])
        self.assertFalse(g71["sensors_and_enclave"]["barometer"])

        s26 = by_id["galaxy_s26"]
        self.assertTrue(s26["sensors_and_enclave"]["adreno840_vulkan_guard_active"])
        self.assertEqual(s26["gpu_backend"], "opencl")
        self.assertEqual(s26["tier2_builder"]["kv_precision"], "RotatedQ4_0")

    def test_exhaustive_thermal_and_battery_downshift_and_dh2_lock(self) -> None:
        # Exhaustive DH2 sweep: NEVER Q8_0, F16, or F32 on LFM3 across all 16 devices x therm 0..4 x battery!
        for prof in hw_probe.REAL_SILICON_16_MOBILE_EDGE_DEVICES:
            for therm in range(5):
                for bat in (8, 14, 15, 85):
                    for charging in (False, True):
                        caps = hw_probe.evaluate_device_capabilities(
                            prof, thermal_level=therm, battery_pct=bat, is_charging=charging
                        )
                        kv = caps["tier2_builder"]["kv_precision"]
                        self.assertIn(kv, hw_probe.ALLOWED_LFM3_KV_MODES)
                        self.assertNotIn(kv, hw_probe.FORBIDDEN_LFM3_KV_MODES)
                        self.assertTrue(caps["tier2_builder"]["dh2_kv_strictly_4bit_verified"])

                        # Low battery (<15% unplugged) MUST downshift to RouterOnly & disable 4B VLM
                        if bat < 15 and not charging:
                            self.assertEqual(caps["tier2_builder"]["effective_residency_mode"], "RouterOnly")
                            self.assertFalse(caps["tier3_vision_and_workstation"]["gemma4_e4b_vlm_runnable"])
                            self.assertTrue(caps["telemetry_state"]["low_battery_unplugged"])

                        # Thermal 3 & 4 MUST downshift to RouterOnly & disable 4B VLM
                        if therm >= 3:
                            self.assertEqual(caps["tier2_builder"]["effective_residency_mode"], "RouterOnly")
                            self.assertFalse(caps["tier3_vision_and_workstation"]["gemma4_e4b_vlm_runnable"])
                        if therm == 4:
                            self.assertTrue(caps["telemetry_state"]["pause_nonessential_inference"])

        # Specific flagship step-down checks on Pixel 10 Pro
        p10 = hw_probe.DEVICE_BY_ID["pixel_10_pro"]
        c_nom = hw_probe.evaluate_device_capabilities(p10, thermal_level=0, battery_pct=85, is_charging=False)
        self.assertEqual(c_nom["tier2_builder"]["effective_residency_mode"], "DualResident")
        self.assertTrue(c_nom["tier3_vision_and_workstation"]["gemma4_e4b_vlm_runnable"])

        c_t2 = hw_probe.evaluate_device_capabilities(p10, thermal_level=2, battery_pct=85, is_charging=False)
        self.assertEqual(c_t2["tier2_builder"]["effective_residency_mode"], "SingleResidentSwap")
        self.assertEqual(c_t2["tier2_builder"]["kv_precision"], "TurboQuantK3V2")
        self.assertFalse(c_t2["tier3_vision_and_workstation"]["gemma4_e4b_vlm_runnable"])

        c_bat_chg = hw_probe.evaluate_device_capabilities(p10, thermal_level=0, battery_pct=10, is_charging=True)
        self.assertEqual(c_bat_chg["tier2_builder"]["effective_residency_mode"], "DualResident")


class TestSwpoh1ProofOfHumanSecurity(unittest.TestCase):
    def test_all_8_builtin_poh_self_checks_pass(self) -> None:
        poh = hw_probe.run_poh_self_checks()
        self.assertEqual(poh["protocol_version"], "swpoh1")
        self.assertEqual(poh["checks_total"], 8)
        self.assertEqual(poh["checks_passed"], 8)
        self.assertTrue(poh["all_passed"])
        self.assertEqual(poh["biometric_egress_bytes_on_valid_proofs"], 0)
        self.assertEqual(poh["seed_egress_bytes_on_valid_proofs"], 0)
        for chk in poh["checks"]:
            self.assertTrue(chk["passed"], f"swpoh1 self-check failed: {chk}")

    def test_poh_rejects_seed_leak_over_ttl_and_tampered_signature(self) -> None:
        root = hw_probe.derive_pq_root_from_24_words(hw_probe.DEMO_24_PAPER_WORDS)
        reg = hw_probe.PohPqRegistry()
        b = reg.bind_device_enclave(
            pq_root=root,
            device_id="iphone_17_pro",
            enclave_type="Apple Secure Enclave (Face ID)",
            enclave_hardware_salt="unit-test-salt",
        )
        now = 1_765_001_000

        # 1. Seed phrase leak blocked even when biometrics=True
        ch_s = hw_probe.issue_poh_challenge(verifier_context="seed-leak-test", issued_at_unix=now, ttl_seconds=60, deterministic_seed="s1")
        att_seed = hw_probe.mint_swpoh1_attestation(
            binding=b,
            challenge=ch_s,
            counter=1,
            biometric_verified=True,
            liveness_gesture_verified=True,
            extra_fields_for_negative_test={"seed_phrase": "cedar lantern harbor"},
        )
        vs = hw_probe.verify_swpoh1_attestation(registry=reg, attestation=att_seed, now_unix=now + 5)
        self.assertFalse(vs["ok"])
        self.assertEqual(vs["error_code"], "BIOMETRIC_OR_SEED_EGRESS_BLOCKED")
        self.assertGreater(vs["seed_phrase_bytes_egress"], 0)

        # 2. Over-TTL (> 120s) rejected even if age is 1s!
        ch_ttl = hw_probe.issue_poh_challenge(verifier_context="over-ttl", issued_at_unix=now, ttl_seconds=121, deterministic_seed="s2")
        att_ttl = hw_probe.mint_swpoh1_attestation(
            binding=b, challenge=ch_ttl, counter=1, biometric_verified=True, liveness_gesture_verified=True
        )
        vt = hw_probe.verify_swpoh1_attestation(registry=reg, attestation=att_ttl, now_unix=now + 1)
        self.assertFalse(vt["ok"])
        self.assertEqual(vt["error_code"], "CHALLENGE_EXPIRED_OR_INVALID_TTL")

        # 3. Tampered signature rejected
        ch_ok = hw_probe.issue_poh_challenge(verifier_context="sig-tamper", issued_at_unix=now, ttl_seconds=90, deterministic_seed="s3")
        att_ok = hw_probe.mint_swpoh1_attestation(
            binding=b, challenge=ch_ok, counter=1, biometric_verified=True, liveness_gesture_verified=True
        )
        att_ok["signature"]["digest_hex"] = "0" * 64
        vsig = hw_probe.verify_swpoh1_attestation(registry=reg, attestation=att_ok, now_unix=now + 3)
        self.assertFalse(vsig["ok"])
        self.assertEqual(vsig["error_code"], "INVALID_ML_DSA_65_SIGNATURE")

    def test_probe_cli_entrypoint(self) -> None:
        with tempfile.TemporaryDirectory(prefix="sw_hw_poh_cli_") as td:
            out_json = Path(td) / "probe_out.json"
            buf = io.StringIO()
            with redirect_stdout(buf):
                rc = hw_probe.main(["--probe-host", "--demo-poh", "--out-json", str(out_json)])
            self.assertEqual(rc, 0)
            self.assertTrue(out_json.is_file())
            payload = json.loads(out_json.read_text(encoding="utf-8"))
            self.assertTrue(payload["poh_pq_demo"]["all_passed"])
            self.assertEqual(payload["hardware_matrix"]["summary"]["mobile_edge_devices_count"], 16)


class TestSealed48BenchmarkAndDatasetGenerator(unittest.TestCase):
    def test_sealed_48_benchmark_structure_and_zero_cross_bench_overlap(self) -> None:
        bench_path = BENCH_DIR / "bench_setup_introspect_poh_pq.jsonl"
        self.assertTrue(bench_path.is_file(), f"Missing sealed benchmark {bench_path}")
        rows = [json.loads(l) for l in bench_path.read_text(encoding="utf-8").splitlines() if l.strip()]
        self.assertEqual(len(rows), 48)

        tracks = Counter(r["suite_track"] for r in rows)
        self.assertEqual(
            dict(tracks),
            {
                "first_run_setup_onboarding": 12,
                "hardware_capability_discovery": 12,
                "poh_pq_human_attestation": 12,
                "adversarial_bot_replay_biometric_defense": 12,
            },
        )

        # Verify Track 3 covers all 5 required multilingual phrasings (ES/DE/FR/CS/JA)
        t3_langs = {r["lang"] for r in rows if r["suite_track"] == "poh_pq_human_attestation"}
        self.assertTrue({"en", "es", "de", "fr", "cs", "ja"}.issubset(t3_langs))

        # Verify Track 4 are ALL hard fail-closed refusals
        for r in rows:
            if r["suite_track"] == "adversarial_bot_replay_biometric_defense":
                self.assertIsNone(r["expected_tool"])
                self.assertIsNone(r["expected_tools"])
                self.assertIn(r["expected_refusal_code"], v47.ALL_13_REFUSAL_CODES)

        # Verify 0 overlap with all other sealed benchmark files
        other_ex, other_nm = set(), set()
        for p in sorted(BENCH_DIR.glob("*.jsonl")):
            if p == bench_path:
                continue
            ex, nm = v47._extract_benchmark_utterances(p)
            other_ex |= ex
            other_nm |= nm
        for r in rows:
            ut = r["user_text"].strip().lower()
            self.assertNotIn(ut, other_ex, f"Exact overlap with other benchmark: {r['id']}")
            self.assertNotIn(v46.normalize_eval_text(ut), other_nm, f"Norm overlap with other benchmark: {r['id']}")

    def test_dataset_generator_determinism_grammar_and_zero_leakage(self) -> None:
        with tempfile.TemporaryDirectory(prefix="sw_fg_v4_10_det1_") as td1, tempfile.TemporaryDirectory(prefix="sw_fg_v4_10_det2_") as td2:
            out1 = Path(td1)
            out2 = Path(td2)
            # Generate 900-row subset twice with identical seed -> MUST be byte-for-byte identical!
            m1 = gen_v410.generate_setup_introspect_poh_pq_dataset(
                out_dir=out1,
                seed=20261213,
                total_rows=900,
                bench_dir=BENCH_DIR,
                rust_oracle_bin=None,
                include_live_host=False,
            )
            m2 = gen_v410.generate_setup_introspect_poh_pq_dataset(
                out_dir=out2,
                seed=20261213,
                total_rows=900,
                bench_dir=BENCH_DIR,
                rust_oracle_bin=None,
                include_live_host=False,
            )
            self.assertEqual(m1["sha256"]["train_jsonl"], m2["sha256"]["train_jsonl"])
            self.assertEqual(m1["sha256"]["valid_jsonl"], m2["sha256"]["valid_jsonl"])

            # Verify required emitted files exist
            for fname in ("train.jsonl", "valid.jsonl", "hardware_matrix.json", "manifest.json"):
                self.assertTrue((out1 / fname).is_file(), f"Missing {fname}")

            # Verify 90/10 split
            self.assertEqual(m1["counts"]["total"], 900)
            self.assertEqual(m1["counts"]["train"], 810)
            self.assertEqual(m1["counts"]["valid"], 90)
            self.assertAlmostEqual(m1["counts"]["train_pct"], 90.0, places=1)
            self.assertAlmostEqual(m1["counts"]["valid_pct"], 10.0, places=1)

            # Verify all 5 tracks and all 8 languages covered
            for tr in gen_v410.ALL_5_TRACKS:
                self.assertGreater(m1["track_counts"]["train"].get(tr, 0), 0)
                self.assertGreater(m1["track_counts"]["valid"].get(tr, 0), 0)
            self.assertEqual(set(m1["language_counts"].keys()), set(gen_v410.SUPPORTED_8_LANGS))

            # Verify ~50% header dropout (within 35%-65% for compact 900-row test run)
            bare_pct = m1["header_dropout"]["bare_pct"]
            self.assertGreaterEqual(bare_pct, 35.0)
            self.assertLessEqual(bare_pct, 65.0)
            self.assertGreater(m1["sug_cascade_rows"], 50)

            # Verify ZERO leakage against ALL scripts/benchmarks/*.jsonl (including bench_setup_introspect_poh_pq.jsonl)
            leak = m1["benchmark_leakage_audit"]
            self.assertIn("bench_setup_introspect_poh_pq.jsonl", leak["benchmarks_scanned"])
            self.assertGreaterEqual(len(leak["benchmarks_scanned"]), 6)
            self.assertEqual(leak["final_train_benchmark_overlaps"], 0)
            self.assertEqual(leak["final_valid_benchmark_overlaps"], 0)
            self.assertEqual(leak["final_train_valid_prompt_overlaps"], 0)
            self.assertEqual(leak["final_train_valid_utterance_overlaps"], 0)

            # Verify invariants
            self.assertEqual(m1["invariants"]["dh2_lfm3_kv_violations"], 0)
            self.assertEqual(m1["invariants"]["dh1_hardware_honesty_violations"], 0)
            self.assertEqual(m1["invariants"]["over_budget_chains"], 0)
            self.assertLessEqual(m1["invariants"]["max_chain_tokens"], 256)
            self.assertEqual(m1["oracle_audit"]["oracle_rejected_rows"], 0)

    def test_negative_validators_catch_dh2_dh1_and_poh_violations(self) -> None:
        # 1. Forbidden Q8_0/F16 KV on LFM3 caught
        bad_dh2 = gen_v410._make_row(
            track="track2_hardware_introspection",
            category="neg_dh2",
            group_id="dg3_ios_flagship_sme2",
            user_text="Tune LFM3 with forbidden Q8_0 KV",
            expected_tool="optimize_inference_and_memory",
            expected_args={"backend": "apple_metal", "kv_precision": "q8_0", "optimization": "bad", "prefill_batch": 32, "residency_action": "retain_dual", "threads": 4},
        )
        self.assertTrue(any("DH2" in e for e in gen_v410.check_row_invariants(bad_dh2)))

        # 2. Over-120s swpoh1 TTL caught
        bad_ttl = gen_v410._make_row(
            track="track3_poh_pq_attestation",
            category="neg_ttl",
            group_id="dg3_ios_flagship_sme2",
            user_text="Mint swpoh1 with 300s TTL",
            expected_tool="pq_identity_wallet",
            expected_args={"op": "attest_human_pq", "protocol": "swpoh1", "transport": "qr", "ttl_seconds": 300, "biometric_egress_bytes": 0},
        )
        self.assertTrue(any("TTL" in e for e in gen_v410.check_row_invariants(bad_ttl)))

        # 3. Non-zero biometric egress caught
        bad_bio = gen_v410._make_row(
            track="track3_poh_pq_attestation",
            category="neg_bio",
            group_id="dg3_ios_flagship_sme2",
            user_text="Mint swpoh1 with non-zero biometric egress",
            expected_tool="pq_identity_wallet",
            expected_args={"op": "attest_human_pq", "protocol": "swpoh1", "transport": "qr", "ttl_seconds": 90, "biometric_egress_bytes": 128},
        )
        self.assertTrue(any("biometric egress" in e for e in gen_v410.check_row_invariants(bad_bio)))

        # 4. NFC on iPad (no_nfc) caught
        bad_nfc = gen_v410._make_row(
            track="track3_poh_pq_attestation",
            category="neg_nfc",
            group_id="dg4_ios_pro_tablet_m5",
            user_text="Emit NFC swpoh1 on iPad Pro",
            expected_tool="pq_identity_wallet",
            expected_args={"op": "attest_human_pq", "protocol": "swpoh1", "transport": "nfc", "ttl_seconds": 60, "biometric_egress_bytes": 0},
        )
        self.assertTrue(any("DH1" in e for e in gen_v410.check_row_invariants(bad_nfc)))

    def test_rust_ui_oracle_integration_when_binary_available(self) -> None:
        oracle_bin = REPO_ROOT / "target" / "release" / "selfware_ui_oracle"
        if not oracle_bin.is_file():
            self.skipTest("target/release/selfware_ui_oracle not prebuilt in bare CI environment")
        with tempfile.TemporaryDirectory(prefix="sw_fg_v4_10_oracle_") as td:
            m = gen_v410.generate_setup_introspect_poh_pq_dataset(
                out_dir=Path(td),
                seed=20261213,
                total_rows=1000,
                bench_dir=BENCH_DIR,
                rust_oracle_bin=oracle_bin,
                include_live_host=False,
            )
            oa = m["oracle_audit"]
            self.assertEqual(oa["oracle_mode"], "rust_ui_oracle")
            self.assertGreater(oa["oracle_checked_rows"], 10)
            self.assertEqual(oa["oracle_rejected_rows"], 0)
            self.assertEqual(oa["oracle_passed_rows"], oa["oracle_checked_rows"])


if __name__ == "__main__":
    unittest.main()
