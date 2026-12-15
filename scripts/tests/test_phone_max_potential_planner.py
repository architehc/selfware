#!/usr/bin/env python3
"""Unit tests for scripts/phone_max_potential_planner.py.

100% Python 3.9+ standard-library only (verified under `python3 -m venv --without-pip`).
"""

from __future__ import annotations

import ast
import io
import json
import pathlib
import sys
import tempfile
import unittest
from contextlib import redirect_stdout

SCRIPTS_DIR = pathlib.Path(__file__).resolve().parent.parent
if str(SCRIPTS_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPTS_DIR))

import phone_max_potential_planner as pmp


class TestPhoneMaxPotentialPlanner(unittest.TestCase):
    """Comprehensive invariants for 4-plane silicon, flash vaults, EXP3 nocturnal & PNG."""

    def test_01_all_8_browserstack_devices_present_and_measured(self) -> None:
        self.assertEqual(len(pmp.VERIFIED_DEVICES), 8)
        expected_short = {
            "iPhone 16 Pro Max",
            "iPad Air 13 M3",
            "iPhone 16e",
            "iPhone 15",
            "Galaxy S25 Ultra",
            "Pixel 10 Pro",
            "Galaxy Tab S10+",
            "Moto G71",
        }
        actual_short = {d["short_name"] for d in pmp.VERIFIED_DEVICES}
        self.assertEqual(actual_short, expected_short)
        for dev in pmp.VERIFIED_DEVICES:
            self.assertEqual(dev["cloud_egress_bytes"], 0)
            self.assertGreater(dev["total_ram_mib"], 5000)
            self.assertGreater(dev["usable_ram_ceiling_mib"], 2500)
            self.assertGreater(dev["free_flash_gib"], 50.0)
            self.assertGreater(dev["q4_0_270m_tok_s"], 40.0)
            self.assertGreater(dev["cold_io_mb_s"], 450.0)
            self.assertLess(dev["pq_mldsa65_ms"], 10.0)

    def test_02_device_resolution_aliases_and_unknown_rejection(self) -> None:
        self.assertEqual(pmp.resolve_device("iPhone 16 Pro Max")["device_model"], "iPhone17,2")
        self.assertEqual(pmp.resolve_device("iPhone 16e-18")["device_model"], "iPhone17,5")
        self.assertEqual(pmp.resolve_device("ipad air 13")["device_model"], "iPad15,6")
        self.assertEqual(pmp.resolve_device("Galaxy Tab S10+")["device_model"], "samsung SM-X826B")
        self.assertEqual(pmp.resolve_device("Moto G71")["device_model"], "motorola moto g71 5G")
        with self.assertRaises(KeyError):
            pmp.resolve_device("NonExistent Phone 99")

    def test_03_four_plane_non_overlapping_placement_and_ram_fit_all_8(self) -> None:
        for dev in pmp.VERIFIED_DEVICES:
            plan = pmp.allocate_compute_planes(dev)
            self.assertTrue(plan["non_overlapping_planes_verified"], dev["short_name"])
            self.assertEqual(plan["cloud_egress_bytes"], 0)
            ids = []
            for pkey in (
                "plane_1_npu",
                "plane_2_gpu_sme2",
                "plane_3_cpu_ecores_crypto_dsp",
                "plane_4_cold_flash_nvme_ufs",
            ):
                for w in plan[pkey]["workloads"]:
                    ids.append(w["workload_id"])
            self.assertEqual(len(ids), len(set(ids)), f"Overlapping workload on {dev['short_name']}")
            rs = plan["ram_summary"]
            self.assertTrue(rs["fits_within_ceiling"], dev["short_name"])
            self.assertGreaterEqual(rs["headroom_ram_mib"], 512.0, dev["short_name"])
            self.assertLess(rs["total_active_ram_mib"], rs["usable_ram_ceiling_mib"])

    def test_04_plane1_npu_power_envelope_and_exact_footprints(self) -> None:
        dev = pmp.resolve_device("iPhone 16 Pro Max")
        p1 = pmp.allocate_compute_planes(dev)["plane_1_npu"]
        low_w, high_w = p1["power_envelope_w"]
        self.assertGreaterEqual(low_w, 1.0)
        self.assertLessEqual(high_w, 2.0)
        by_id = {w["workload_id"]: w for w in p1["workloads"]}
        self.assertAlmostEqual(by_id["moonshine_streaming_stt"]["flash_mib"], 27.0, places=2)
        self.assertAlmostEqual(by_id["mirage_ui_51m"]["flash_mib"], 20.61, places=2)
        self.assertIn("local_embed_wakeword_vad", by_id)

    def test_05_plane2_mobile_tier_cap_800mib_and_a18_pro_reflex_speed(self) -> None:
        a18_pro = pmp.resolve_device("iPhone 16 Pro Max")
        p2_a18 = pmp.allocate_compute_planes(a18_pro)["plane_2_gpu_sme2"]
        by_id = {w["workload_id"]: w for w in p2_a18["workloads"]}
        fg = by_id["functiongemma_270m_v5_1"]
        self.assertAlmostEqual(fg["flash_mib"], 265.44, places=2)
        self.assertAlmostEqual(fg["measured_tok_s"], 251.9, places=1)
        self.assertLess(fg["reflex_latency_ms"], 45.0)
        ouro = by_id["ouro_1_4b_thinking_sovereign_v1"]
        self.assertLessEqual(ouro["active_ram_mib"], 760.0)
        self.assertLessEqual(ouro["active_ram_mib"], 800.0)
        self.assertEqual(ouro["loop_steps"], 4)
        self.assertEqual(ouro["effective_layers"], 96)
        self.assertIn(ouro["kv_policy"], pmp.ALLOWED_DH2_KV_MODES)
        self.assertFalse(ouro["paging_required"])

        for dev in pmp.VERIFIED_DEVICES:
            p2 = pmp.allocate_compute_planes(dev)["plane_2_gpu_sme2"]
            self.assertTrue(p2["mobile_tier_cap_satisfied"], dev["short_name"])
            self.assertLessEqual(p2["mobile_tier_model_ram_mib"], 800.0)

    def test_06_plane3_security_pq_rx_only_sdr_and_lora_swap_under_15ms(self) -> None:
        for dev in pmp.VERIFIED_DEVICES:
            plan = pmp.allocate_compute_planes(dev)
            p3 = plan["plane_3_cpu_ecores_crypto_dsp"]
            by_id = {w["workload_id"]: w for w in p3["workloads"]}
            self.assertIn("rust_airlock_and_streaming_fault_watchdog", by_id)
            pq = by_id["pq_fips_mldsa65_mlkem768"]
            self.assertTrue(pq["sla_under_10ms"], dev["short_name"])
            self.assertGreaterEqual(pq["measured_roundtrip_ms"], 1.09)
            self.assertLessEqual(pq["measured_roundtrip_ms"], 5.29)
            dsp = by_id["pure_rust_sensor_dsp_hal"]
            self.assertFalse(dsp["rf_tx_allowed"])
            self.assertEqual(dsp["rf_band_mhz"], [24.0, 1766.0])
            lora = by_id["active_modular_lora_slots"]
            self.assertLessEqual(lora["active_ram_mib"], 7.64)
            self.assertLess(lora["swap_latency_ms"], 15.0, dev["short_name"])

    def test_07_qwen4_eligibility_honesty_across_all_8_devices(self) -> None:
        eligible_names = set()
        for dev in pmp.VERIFIED_DEVICES:
            q4 = pmp.evaluate_qwen4_eligibility(dev, dev["free_flash_gib"])
            if q4["eligible"]:
                eligible_names.add(dev["short_name"])
                self.assertEqual(q4["verdict"], pmp.QWEN4_VERDICT_ELIGIBLE)
                self.assertEqual(dev["platform"], "android")
                self.assertGreaterEqual(dev["total_ram_mib"] / 1024.0, 10.0)
                self.assertGreaterEqual(dev["free_flash_gib"], 64.0)
            else:
                self.assertEqual(q4["verdict"], pmp.QWEN4_VERDICT_PAIRED_LAN)
        self.assertEqual(eligible_names, {"Galaxy S25 Ultra", "Pixel 10 Pro", "Galaxy Tab S10+"})

    def test_08_qwen4_blocked_below_64gib_on_android_and_blocked_on_ios_even_at_256gib(self) -> None:
        pixel = pmp.resolve_device("Pixel 10 Pro")
        for low_flash in (16.0, 32.0, 63.9):
            q4 = pmp.evaluate_qwen4_eligibility(pixel, low_flash)
            self.assertFalse(q4["eligible"])
            self.assertEqual(q4["verdict"], pmp.QWEN4_VERDICT_FLASH_BLOCKED)
            fa = pmp.allocate_flash_storage(pixel, free_flash_gib=low_flash)
            self.assertEqual(fa["qwen4_offload_gib"], 0.0)

        # At 64.0 GiB free flash, Pixel 10 Pro cleanly qualifies AND retains OS reserve + World Vaults
        fa64 = pmp.allocate_flash_storage(pixel, free_flash_gib=64.0)
        self.assertTrue(fa64["qwen4_eligibility"]["eligible"])
        self.assertAlmostEqual(fa64["qwen4_offload_gib"], 32.74, places=2)
        self.assertGreater(fa64["world_vaults_gib"], 10.0)
        self.assertTrue(fa64["reserve_invariant_ok"])

        # iOS devices & Moto G71 remain PAIRED_LAN_REQUIRED even with 256 GiB free flash
        for name in ("iPhone 16 Pro Max", "iPhone 16e", "iPhone 15", "iPad Air 13 M3", "Moto G71"):
            dev = pmp.resolve_device(name)
            q4 = pmp.evaluate_qwen4_eligibility(dev, 256.0)
            self.assertFalse(q4["eligible"], name)
            self.assertEqual(q4["verdict"], pmp.QWEN4_VERDICT_PAIRED_LAN, name)

    def test_09_flash_breathing_reserve_invariant_across_all_devices_and_tiers(self) -> None:
        required_vaults = {
            "wikipedia_zim_fts5",
            "osm_continental_vector",
            "medical_first_aid_drug",
            "offline_dev_docs_rfcs",
            "encrypted_personal_rag",
        }
        for dev in pmp.VERIFIED_DEVICES:
            for flash_gb in (dev["free_flash_gib"], 16.0, 32.0, 64.0, 128.0, 256.0):
                fa = pmp.allocate_flash_storage(dev, free_flash_gib=float(flash_gb))
                expected_min_res = max(8.0, 0.10 * float(flash_gb))
                self.assertTrue(fa["reserve_invariant_ok"], f"{dev['short_name']} @ {flash_gb}G")
                self.assertGreaterEqual(fa["os_reserve_gib"], expected_min_res)
                self.assertLessEqual(
                    fa["total_allocated_gib"] + fa["os_reserve_gib"],
                    float(flash_gb) + 1e-3,
                    f"Over-allocated {dev['short_name']} @ {flash_gb}G",
                )
                self.assertEqual(fa["lora_pack_count"], 100)
                self.assertAlmostEqual(fa["lora_library_flash_mib"], 382.0, places=1)
                self.assertEqual(set(fa["world_vaults"].keys()), required_vaults)
                self.assertEqual(fa["cloud_egress_bytes"], 0)

    def test_10_tight_and_insufficient_flash_fail_closed_safely(self) -> None:
        dev = pmp.resolve_device("iPhone 16e")
        # Below 8 GiB -> reserves 100% for OS, 0 usable allocated
        fa6 = pmp.allocate_flash_storage(dev, free_flash_gib=6.0)
        self.assertEqual(fa6["status"], "INSUFFICIENT_FLASH_BELOW_8GIB_RESERVE")
        self.assertEqual(fa6["total_allocated_gib"], 0.0)
        self.assertEqual(fa6["os_reserve_gib"], 6.0)
        self.assertTrue(fa6["reserve_invariant_ok"])

        # Slightly above 8 GiB (8.5 GiB) -> must never overflow 0.5 GiB usable budget
        fa85 = pmp.allocate_flash_storage(dev, free_flash_gib=8.5)
        self.assertEqual(fa85["status"], "COMPACT_COLD_INSTALL_ONLY")
        self.assertGreaterEqual(fa85["os_reserve_gib"], 8.0)
        self.assertLessEqual(fa85["total_allocated_gib"] + fa85["os_reserve_gib"], 8.5 + 1e-3)
        self.assertTrue(fa85["reserve_invariant_ok"])

        with self.assertRaises(ValueError):
            pmp.allocate_flash_storage(dev, free_flash_gib=-1.0)

    def test_11_nocturnal_exp3_happy_path_boundary(self) -> None:
        dev = pmp.resolve_device("iPhone 16 Pro Max")
        # Exact passing boundary: plugged_in=True, battery_pct=80, thermal_state=1, screen_locked=True
        sched = pmp.plan_nocturnal_consolidation(
            dev,
            plugged_in=True,
            battery_pct=80,
            thermal_state=1,
            screen_locked=True,
            kv_policy="turboquant_k3v2",
        )
        self.assertTrue(sched["eligible"])
        self.assertEqual(sched["status"], "SCHEDULED_OVERNIGHT_EXP3_PASS")
        self.assertEqual(sched["violations"], [])
        self.assertFalse(sched["requires_network_connectivity"])
        self.assertTrue(sched["burnable_excluded"])
        self.assertEqual(sched["cloud_egress_bytes"], 0)
        phase_ids = [p["phase_id"] for p in sched["phases"]]
        self.assertEqual(
            phase_ids,
            [
                "p1_rag_reindex_compact",
                "p2_model_doctor_10axis",
                "p3_device_gym_verify",
                "p4_skill_lora_graduation",
            ],
        )

    def test_12_nocturnal_exp3_fail_closed_entry_rejections(self) -> None:
        dev = pmp.resolve_device("Galaxy S25 Ultra")
        bad_cases = [
            {"plugged_in": False, "battery_pct": 100, "thermal_state": 0, "screen_locked": True},
            {"plugged_in": True, "battery_pct": 79, "thermal_state": 0, "screen_locked": True},
            {"plugged_in": True, "battery_pct": 100, "thermal_state": 2, "screen_locked": True},
            {"plugged_in": True, "battery_pct": 100, "thermal_state": 3, "screen_locked": True},
            {"plugged_in": True, "battery_pct": 100, "thermal_state": 0, "screen_locked": False},
            {"plugged_in": True, "battery_pct": 100, "thermal_state": 0, "screen_locked": True, "kv_policy": "f16"},
            {"plugged_in": True, "battery_pct": 100, "thermal_state": 0, "screen_locked": True, "global_kill_switch": True},
        ]
        for kwargs in bad_cases:
            sched = pmp.plan_nocturnal_consolidation(dev, **kwargs)
            self.assertFalse(sched["eligible"], f"Should block: {kwargs}")
            self.assertEqual(sched["status"], "BLOCKED_EXP3_GUARD")
            self.assertEqual(sched["phases"], [])
            self.assertGreater(len(sched["violations"]), 0)
            self.assertEqual(sched["cloud_egress_bytes"], 0)

    def test_13_nocturnal_mid_run_unplug_and_thermal_abort_zero_data_loss(self) -> None:
        dev = pmp.resolve_device("Pixel 10 Pro")
        sched = pmp.plan_nocturnal_consolidation(dev, plugged_in=True, battery_pct=92, thermal_state=0, screen_locked=True)
        self.assertTrue(sched["eligible"])

        unplug = pmp.simulate_nocturnal_interrupt(
            sched, phase_index=1, completed_step=40, plugged_in=False, thermal_state=0, battery_pct=91, screen_locked=True
        )
        self.assertTrue(unplug["aborted"])
        self.assertEqual(unplug["status"], "ABORTED_CLEAN_CHECKPOINT")
        self.assertEqual(unplug["saved_step"], 40)
        self.assertTrue(unplug["zero_data_loss"])
        self.assertIn("UNPLUGGED_MID_RUN", unplug["abort_reasons"])
        self.assertEqual(unplug["cloud_egress_bytes"], 0)

        thermal = pmp.simulate_nocturnal_interrupt(
            sched, phase_index=3, completed_step=70, plugged_in=True, thermal_state=2, battery_pct=95, screen_locked=True
        )
        self.assertTrue(thermal["aborted"])
        self.assertEqual(thermal["status"], "ABORTED_CLEAN_CHECKPOINT")
        self.assertEqual(thermal["saved_step"], 70)
        self.assertTrue(thermal["zero_data_loss"])
        self.assertIn("THERMAL_SPIKE_STATE_2", thermal["abort_reasons"])

        ok_continue = pmp.simulate_nocturnal_interrupt(
            sched, phase_index=2, completed_step=30, plugged_in=True, thermal_state=1, battery_pct=88, screen_locked=True
        )
        self.assertFalse(ok_continue["aborted"])
        self.assertEqual(ok_continue["status"], "CONTINUING_WITHIN_EXP3_BOUNDS")

    def test_14_screen_density_and_spatial_freedom_compact_vs_split_pane(self) -> None:
        iphone16e = pmp.allocate_screen_spatial_budget(pmp.resolve_device("iPhone 16e"))
        ipad13 = pmp.allocate_screen_spatial_budget(pmp.resolve_device("iPad Air 13"))
        tabs10 = pmp.allocate_screen_spatial_budget(pmp.resolve_device("Galaxy Tab S10+"))

        self.assertEqual(iphone16e["max_concurrent_panes"], 1)
        self.assertEqual(iphone16e["viewport_class"], "compact_single_focus")
        self.assertEqual(iphone16e["min_touch_target"], 44)
        self.assertGreaterEqual(iphone16e["canvas_utilization_pct"], 90.0)
        self.assertAlmostEqual(iphone16e["wave9_measured_top_safe_margin_pt"], 69.67, places=2)

        for tab in (ipad13, tabs10):
            self.assertGreaterEqual(tab["max_concurrent_panes"], 2)
            self.assertEqual(tab["viewport_class"], "tablet_split_pane_multi_studio")
            self.assertGreaterEqual(tab["canvas_utilization_pct"], 94.0)

        for dev in pmp.VERIFIED_DEVICES:
            sc = pmp.allocate_screen_spatial_budget(dev)
            self.assertLess(sc["safe_usable_height"], sc["logical_height"])
            self.assertLess(sc["full_bleed_canvas_height"], sc["safe_usable_height"])
            self.assertGreaterEqual(sc["canvas_utilization_pct"], 90.0)
            self.assertGreaterEqual(sc["min_touch_target"], 44)

    def test_15_stdlib_png_blueprint_rendering_and_crc32_integrity(self) -> None:
        summary = pmp.build_full_plan("all")
        with tempfile.TemporaryDirectory() as tmp:
            out_png = pathlib.Path(tmp) / "phone_max_potential_blueprint.png"
            meta = pmp.render_blueprint_png(summary, out_png)
            self.assertTrue(out_png.exists())
            raw = out_png.read_bytes()
            w, h = pmp.inspect_png_header(raw)
            self.assertEqual((w, h), (1840, 1240))
            self.assertEqual(meta["width"], 1840)
            self.assertEqual(meta["height"], 1240)
            self.assertGreater(len(raw), 20_000)
            self.assertEqual(len(meta["sha256"]), 64)

    def test_16_cli_json_and_out_dir_render_png_end_to_end(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            out_dir = pathlib.Path(tmp) / "out"
            buf = io.StringIO()
            with redirect_stdout(buf):
                rc = pmp.main(
                    [
                        "--device",
                        "iPhone 16 Pro Max",
                        "--free-flash-gb",
                        "64",
                        "--out-dir",
                        str(out_dir),
                        "--render-png",
                        "--json",
                    ]
                )
            self.assertEqual(rc, 0)
            parsed = json.loads(buf.getvalue())
            self.assertEqual(parsed["devices_count"], 1)
            self.assertEqual(parsed["devices"][0]["short_name"], "iPhone 16 Pro Max")
            self.assertTrue(parsed["invariants"]["all_flash_os_reserve_ok"])
            self.assertTrue((out_dir / "summary.json").exists())
            self.assertTrue((out_dir / "report.md").exists())
            self.assertTrue((out_dir / "phone_max_potential_blueprint.png").exists())

    def test_17_full_8_device_plan_global_invariants(self) -> None:
        summary = pmp.build_full_plan("all")
        self.assertEqual(summary["devices_count"], 8)
        inv = summary["invariants"]
        self.assertEqual(inv["zero_cloud_egress_bytes"], 0)
        self.assertTrue(inv["all_zero_egress_verified"])
        self.assertTrue(inv["all_fit_usable_ram_ceiling"])
        self.assertTrue(inv["all_mobile_tier_le_800_mib"])
        self.assertTrue(inv["all_flash_os_reserve_ok"])
        self.assertTrue(inv["all_four_planes_non_overlapping"])
        self.assertEqual(inv["qwen4_local_eligible_count"], 3)
        self.assertEqual(inv["qwen4_paired_lan_or_blocked_count"], 5)

    def test_18_strict_stdlib_only_imports_ast_audit(self) -> None:
        src = (SCRIPTS_DIR / "phone_max_potential_planner.py").read_text(encoding="utf-8")
        tree = ast.parse(src)
        allowed = {
            "__future__",
            "argparse",
            "datetime",
            "hashlib",
            "json",
            "math",
            "pathlib",
            "struct",
            "sys",
            "typing",
            "zlib",
        }
        imported = set()
        for node in ast.walk(tree):
            if isinstance(node, ast.Import):
                for alias in node.names:
                    imported.add(alias.name.split(".")[0])
            elif isinstance(node, ast.ImportFrom) and node.module:
                imported.add(node.module.split(".")[0])
        self.assertTrue(imported.issubset(allowed), f"Non-stdlib imports detected: {imported - allowed}")


if __name__ == "__main__":
    unittest.main()
