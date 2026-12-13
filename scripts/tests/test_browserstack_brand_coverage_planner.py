#!/usr/bin/env python3
"""Stdlib-only unit tests for scripts/browserstack_brand_coverage_planner.py.

Verifies:
  1. OEM brand classification (Apple, Samsung, Google, OnePlus, Motorola,
     Xiaomi, Redmi, Poco, Oppo, Vivo, Realme, Nothing, Huawei, Honor, Sony, Asus, etc.).
  2. Foldable, tablet, and phone form-factor detection (including precedence).
  3. OS version parsing, beta handling, and iOS/Android tested-diff exclusion.
  4. Deterministic priority ranking with synthetic catalogs:
     Tier 1 (0-coverage OEM brands round-robin) > Tier 2 (untested foldables) >
     Tier 3 (untested OS floors) > Tier 4 (regression re-checks) > Tier 5 (depth).
  5. Multi-wave summary.json receipt discovery and Rule 3 catalog-gap honesty.
  6. Offline CLI execution and credential sanitization (zero external deps, bare-venv safe).
"""

from __future__ import annotations

import base64
import contextlib
import io
import json
import pathlib
import random
import sys
import tempfile
import unittest

SCRIPTS_DIR = pathlib.Path(__file__).resolve().parent.parent
if str(SCRIPTS_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPTS_DIR))

import browserstack_brand_coverage_planner as planner  # noqa: E402


class TestBrandAndFormFactorClassification(unittest.TestCase):
    def test_classify_brand_all_major_oems(self) -> None:
        cases = [
            ("iPhone 17 Pro", "ios", "Apple"),
            ("iPad Pro 13 2025", "ios", "Apple"),
            ("Samsung Galaxy S26", "android", "Samsung"),
            ("Samsung Galaxy Z Fold 6", "android", "Samsung"),
            ("Google Pixel 11 Pro XL", "android", "Google"),
            ("Pixel 9 Pro Fold", "android", "Google"),
            ("OnePlus 13R", "android", "OnePlus"),
            ("OnePlus Open", "android", "OnePlus"),
            ("Motorola Moto G71 5G", "android", "Motorola"),
            ("Motorola Razr 50 Ultra", "android", "Motorola"),
            ("Huawei Nova 11 SE", "android", "Huawei"),
            ("Honor Magic V3", "android", "Honor"),
            ("Xiaomi 14 Ultra", "android", "Xiaomi"),
            ("Xiaomi Mix Fold 3", "android", "Xiaomi"),
            ("Xiaomi Redmi Note 12", "android", "Redmi"),
            ("Redmi K70 Pro", "android", "Redmi"),
            ("Poco F6 Pro", "android", "Poco"),
            ("Oppo Find X7", "android", "Oppo"),
            ("Vivo X100 Pro", "android", "Vivo"),
            ("iQOO 12", "android", "Vivo"),
            ("Realme GT 6", "android", "Realme"),
            ("Nothing Phone (2a)", "android", "Nothing"),
            ("Sony Xperia 1 VI", "android", "Sony"),
            ("Asus ROG Phone 8", "android", "Asus"),
            ("Nokia G60 5G", "android", "Nokia"),
            ("Lenovo Tab P12", "android", "Lenovo"),
            ("Solana Seeker", "android", "Solana Mobile"),
        ]
        for device, plat, expected in cases:
            with self.subTest(device=device):
                self.assertEqual(planner.classify_brand(device, plat), expected)

    def test_classify_form_factor_foldables_tablets_and_phones(self) -> None:
        foldables = [
            "Samsung Galaxy Z Fold 6",
            "Samsung Galaxy Z Flip 6",
            "Google Pixel 9 Pro Fold",
            "OnePlus Open",
            "Motorola Razr 50",
            "Huawei Mate X5",
            "Huawei Pocket 2",
            "Xiaomi Mix Fold 3",
            "Oppo Find N3",
            "Vivo X Fold 3",
            "Honor Magic V3",
            "Microsoft Surface Duo 2",
        ]
        for dev in foldables:
            with self.subTest(foldable=dev):
                self.assertEqual(planner.classify_form_factor(dev, "android"), "foldable")

        tablets = [
            "iPad 9th",
            "iPad Pro 13 2025",
            "iPad Mini 2026",
            "Samsung Galaxy Tab S12 Plus",
            "Samsung Galaxy Tab A9 Plus",
            "Google Pixel Tablet",
            "Huawei MatePad Pro",
            "Xiaomi Pad 6",
            "OnePlus Pad",
            "Lenovo Tab P12",
        ]
        for dev in tablets:
            with self.subTest(tablet=dev):
                plat = "ios" if dev.startswith("iPad") else "android"
                self.assertEqual(planner.classify_form_factor(dev, plat), "tablet")

        phones = [
            "Samsung Galaxy S26",
            "Google Pixel 11 Pro XL",
            "Huawei Nova 11 SE",
            "iPhone 17 Pro",
            "Nothing Phone 2",
            "Xiaomi 14",
        ]
        for dev in phones:
            with self.subTest(phone=dev):
                plat = "ios" if dev.startswith("iPhone") else "android"
                self.assertEqual(planner.classify_form_factor(dev, plat), "phone")


class TestOsParsingAndTestedDiff(unittest.TestCase):
    def test_parse_os_version_and_split(self) -> None:
        v16 = planner.parse_os_version("16.0")
        self.assertEqual((v16.major, v16.minor, v16.is_beta), (16, 0, False))

        v18b = planner.parse_os_version("18 Beta")
        self.assertEqual((v18b.major, v18b.is_beta, v18b.major_label), (18, True, "18 Beta"))

        v26 = planner.parse_os_version("26.6.1")
        self.assertEqual((v26.major, v26.minor, v26.patch, v26.is_beta), (26, 6, 1, False))

        name, osv = planner.split_device_and_os("Samsung Galaxy S26-16.0")
        self.assertEqual((name, osv), ("Samsung Galaxy S26", "16.0"))

        name_b, osv_b = planner.split_device_and_os("Google Pixel 9-18 Beta")
        self.assertEqual((name_b, osv_b), ("Google Pixel 9", "18 Beta"))

    def test_parse_catalog_filters_emulators_and_deduplicates(self) -> None:
        raw = [
            {"os": "android", "os_version": "16.0", "device": "Samsung Galaxy S26", "realMobile": True},
            {"os": "android", "os_version": "16.0", "device": "Samsung Galaxy S26", "realMobile": True},
            {"os": "android", "os_version": "16.0", "device": "Pixel Emulator", "realMobile": False},
            {"os": "android", "os_version": "12.0", "device": "Huawei Nova 11 SE", "realMobile": True, "device_limit": 0},
        ]
        parsed = planner.parse_catalog(raw, real_only=True, exclude_zero_limit=False)
        self.assertEqual(len(parsed), 2)
        self.assertEqual({d.device for d in parsed}, {"Samsung Galaxy S26", "Huawei Nova 11 SE"})

        parsed_no_zero = planner.parse_catalog(raw, real_only=True, exclude_zero_limit=True)
        self.assertEqual([d.device for d in parsed_no_zero], ["Samsung Galaxy S26"])

    def test_ios_major_version_matches_minor_receipt_and_excludes_failed_runs(self) -> None:
        raw_catalog = [
            {"os": "ios", "os_version": "26", "device": "iPhone 17 Pro", "realMobile": True, "device_limit": 40},
            {"os": "ios", "os_version": "18", "device": "iPad 9th", "realMobile": True, "device_limit": 5},
            {"os": "ios", "os_version": "16", "device": "iPhone 14", "realMobile": True, "device_limit": 16},
            {"os": "ios", "os_version": "10", "device": "iPhone 7", "realMobile": True, "device_limit": 5},
        ]
        catalog = planner.parse_catalog(raw_catalog)

        with tempfile.TemporaryDirectory() as tmp:
            root = pathlib.Path(tmp)
            (root / "ios_real_devices").mkdir()
            (root / "ios_real_devices" / "summary.json").write_text(
                json.dumps(
                    {
                        "devices": {
                            "iPhone 17 Pro-26.6": {
                                "device": "iPhone 17 Pro",
                                "os": "ios",
                                "os_version": "26.6",
                                "status": "passed",
                                "testcases_status": {"passed": 2, "failed": 0},
                                "receipts": [{"cloud_egress_bytes": 0}],
                            }
                        }
                    }
                ),
                encoding="utf-8",
            )
            (root / "wave3_eval").mkdir()
            (root / "wave3_eval" / "summary.json").write_text(
                json.dumps(
                    {
                        "devices": {
                            "iPad 9th-18.6": {
                                "platform": "ios",
                                "device": "iPad 9th",
                                "os_version": "18.6",
                                "status": "passed",
                                "passed": 2,
                                "failed": 0,
                                "total_tests": 2,
                                "zero_egress_verified": True,
                            }
                        },
                        "harness_compatibility_observations": {
                            "iPhone 14-16.3": {
                                "status": "failed",
                                "root_cause": "legacy dyld",
                            }
                        },
                    }
                ),
                encoding="utf-8",
            )

            tested, loaded = planner.discover_tested_devices(root)
            self.assertEqual(len(loaded), 2)
            plan = planner.build_coverage_plan(
                catalog,
                tested,
                wave_size=5,
                min_ios_os=16,
                summaries_loaded=loaded,
            )

        # iPhone 17 Pro-26 and iPad 9th-18 must be excluded as already passing.
        # iPhone 7-10 must be excluded as below min_ios_os=16.
        # iPhone 14-16 failed previously so it MUST remain eligible (Tier 3 untested OS 16).
        planned_keys = [d["device_key"] for d in plan["next_priority_wave"]]
        self.assertEqual(planned_keys, ["iPhone 14-16"])
        self.assertEqual(plan["catalog_summary"]["excluded_below_os_floor"], 1)
        self.assertEqual(plan["tested_coverage"]["passing_devices_count"], 2)
        self.assertEqual(plan["tested_coverage"]["non_passing_devices_count"], 1)


class TestPriorityRankingSyntheticCatalog(unittest.TestCase):
    def _build_synthetic_catalog_and_tested(self):
        raw_catalog = [
            # Already tested brands (Samsung, Google, OnePlus, Motorola, Apple)
            {"os": "android", "os_version": "16.0", "device": "Samsung Galaxy S26", "realMobile": True, "device_tier": "Tier 1", "device_limit": 80},
            {"os": "android", "os_version": "15.0", "device": "Samsung Galaxy S25 Ultra", "realMobile": True, "device_tier": "Tier 4", "device_limit": 5},
            {"os": "android", "os_version": "16.0", "device": "Google Pixel 10 Pro", "realMobile": True, "device_tier": "Tier 4", "device_limit": 5},
            {"os": "android", "os_version": "15.0", "device": "OnePlus 13R", "realMobile": True, "device_tier": "Tier 4", "device_limit": 5},
            {"os": "android", "os_version": "11.0", "device": "Motorola Moto G71 5G", "realMobile": True, "device_tier": "Tier 4", "device_limit": 5},
            {"os": "ios", "os_version": "26", "device": "iPhone 17 Pro", "realMobile": True, "device_tier": "Tier 2", "device_limit": 40},
            # Untested 0-coverage OEM brands (Xiaomi, Oppo, Vivo, Nothing — with 2 Xiaomi devices to test round-robin!)
            {"os": "android", "os_version": "15.0", "device": "Xiaomi 14", "realMobile": True, "device_tier": "Tier 3", "device_limit": 16},
            {"os": "android", "os_version": "15.0", "device": "Xiaomi 13", "realMobile": True, "device_tier": "Tier 4", "device_limit": 5},
            {"os": "android", "os_version": "14.0", "device": "Oppo Find X7", "realMobile": True, "device_tier": "Tier 3", "device_limit": 16},
            {"os": "android", "os_version": "14.0", "device": "Vivo X100", "realMobile": True, "device_tier": "Tier 4", "device_limit": 5},
            {"os": "android", "os_version": "14.0", "device": "Nothing Phone 2", "realMobile": True, "device_tier": "Tier 4", "device_limit": 5},
            # Untested Foldables from already-covered brands (Tier 2!)
            {"os": "android", "os_version": "15.0", "device": "Samsung Galaxy Z Fold 6", "realMobile": True, "device_tier": "Tier 3", "device_limit": 16},
            {"os": "android", "os_version": "15.0", "device": "Google Pixel 9 Pro Fold", "realMobile": True, "device_tier": "Tier 4", "device_limit": 5},
            # Untested OS floors/ceilings from already-covered brands (Tier 3!)
            {"os": "android", "os_version": "17.0", "device": "Google Pixel 11", "realMobile": True, "device_tier": "Tier 3", "device_limit": 16},
            {"os": "ios", "os_version": "17", "device": "iPhone 15 Pro", "realMobile": True, "device_tier": "Tier 2", "device_limit": 40},
            # Depth candidates (Tier 5!)
            {"os": "android", "os_version": "14.0", "device": "OnePlus 12R", "realMobile": True, "device_tier": "Tier 4", "device_limit": 5},
            {"os": "android", "os_version": "16.0", "device": "Samsung Galaxy Tab S11", "realMobile": True, "device_tier": "Tier 2", "device_limit": 40},
        ]

        tested = [
            planner.TestedDeviceRecord(
                device_key=k,
                device=planner.split_device_and_os(k)[0],
                platform=plat,
                os_version=planner.split_device_and_os(k)[1],
                os_info=planner.parse_os_version(planner.split_device_and_os(k)[1]),
                brand=planner.classify_brand(planner.split_device_and_os(k)[0], plat),
                form_factor=planner.classify_form_factor(planner.split_device_and_os(k)[0], plat),
                status="passed",
                passed=11 if plat == "android" else 2,
                failed=0,
                total_tests=11 if plat == "android" else 2,
                zero_egress_verified=True,
                source_summary="synthetic/summary.json",
            )
            for k, plat in [
                ("Samsung Galaxy S26-16.0", "android"),
                ("Samsung Galaxy S25 Ultra-15.0", "android"),
                ("Google Pixel 10 Pro-16.0", "android"),
                ("OnePlus 13R-15.0", "android"),
                ("Motorola Moto G71 5G-11.0", "android"),
                ("iPhone 17 Pro-26.6", "ios"),
            ]
        ]
        return raw_catalog, tested

    def test_strict_priority_tier_ordering_and_recheck_inclusion(self) -> None:
        raw_catalog, tested = self._build_synthetic_catalog_and_tested()
        catalog = planner.parse_catalog(raw_catalog)

        plan = planner.build_coverage_plan(
            catalog,
            tested,
            wave_size=10,
            batch_size=2,
            regression_rechecks=["Samsung Galaxy S26-16.0"],
        )
        wave = plan["next_priority_wave"]
        self.assertEqual(len(wave), 10)

        # Tier 1: All 4 0-coverage brands (Nothing, Oppo, Vivo, Xiaomi) come FIRST (ranks 1-4)!
        tier1 = [x for x in wave if x["priority_tier"] == 1]
        self.assertEqual(len(tier1), 4)
        self.assertEqual(
            {x["brand"] for x in tier1},
            {"Nothing", "Oppo", "Vivo", "Xiaomi"},
        )
        self.assertEqual([x["rank"] for x in tier1], [1, 2, 3, 4])
        # Second Xiaomi (Xiaomi 13) must NOT jump ahead of Foldables/OS-floors/Recheck!
        self.assertIn("Xiaomi 14-15.0", [x["device_key"] for x in tier1])
        self.assertNotIn("Xiaomi 13-15.0", [x["device_key"] for x in tier1])

        # Tier 2: Untested Foldables come NEXT (ranks 5-6)!
        tier2 = [x for x in wave if x["priority_tier"] == 2]
        self.assertEqual(len(tier2), 2)
        self.assertEqual([x["rank"] for x in tier2], [5, 6])
        self.assertEqual(
            {x["device_key"] for x in tier2},
            {"Google Pixel 9 Pro Fold-15.0", "Samsung Galaxy Z Fold 6-15.0"},
        )
        self.assertTrue(all(x["form_factor"] == "foldable" for x in tier2))

        # Tier 3: Untested OS versions (Android 17 & iOS 17) come NEXT (ranks 7-8)!
        tier3 = [x for x in wave if x["priority_tier"] == 3]
        self.assertEqual(len(tier3), 2)
        self.assertEqual([x["rank"] for x in tier3], [7, 8])
        self.assertEqual(
            {x["device_key"] for x in tier3},
            {"Google Pixel 11-17.0", "iPhone 15 Pro-17"},
        )

        # Tier 4: Explicit Regression Re-check (Galaxy S26-16.0) comes NEXT (rank 9)!
        tier4 = [x for x in wave if x["priority_tier"] == 4]
        self.assertEqual(len(tier4), 1)
        self.assertEqual(tier4[0]["rank"], 9)
        self.assertEqual(tier4[0]["device_key"], "Samsung Galaxy S26-16.0")
        self.assertTrue(tier4[0]["is_regression_recheck"])
        self.assertTrue(tier4[0]["previously_tested"])

        # Tier 5: Fleet depth fills rank 10 (tablet is untested form factor -> Tab S11 wins!)
        tier5 = [x for x in wave if x["priority_tier"] == 5]
        self.assertEqual(len(tier5), 1)
        self.assertEqual(tier5[0]["rank"], 10)
        self.assertEqual(tier5[0]["device_key"], "Samsung Galaxy Tab S11-16.0")

        # Verify batches never mix Android and iOS
        for batch in plan["recommended_batches"]:
            self.assertLessEqual(len(batch["devices"]), 2)
            self.assertIn(batch["platform"], ("android", "ios"))

    def test_determinism_under_shuffled_catalog_input(self) -> None:
        raw_catalog, tested = self._build_synthetic_catalog_and_tested()
        baseline_plan = planner.build_coverage_plan(
            planner.parse_catalog(raw_catalog),
            tested,
            wave_size=10,
            regression_rechecks=["Samsung Galaxy S26-16.0"],
        )
        baseline_keys = [x["device_key"] for x in baseline_plan["next_priority_wave"]]

        rng = random.Random(42)
        for _ in range(5):
            shuffled = list(raw_catalog)
            rng.shuffle(shuffled)
            plan = planner.build_coverage_plan(
                planner.parse_catalog(shuffled),
                tested,
                wave_size=10,
                regression_rechecks=["Samsung Galaxy S26-16.0"],
            )
            self.assertEqual(
                [x["device_key"] for x in plan["next_priority_wave"]],
                baseline_keys,
            )


class TestHonestCatalogGapsAndCli(unittest.TestCase):
    def test_honest_gap_reporting_and_platform_scoping(self) -> None:
        raw_android = [
            {"os": "android", "os_version": "16.0", "device": "Samsung Galaxy S26", "realMobile": True},
            {"os": "android", "os_version": "12.0", "device": "Huawei Nova 11 SE", "realMobile": True, "device_limit": 0},
        ]
        catalog = planner.parse_catalog(raw_android, platform_filter="android")
        plan = planner.build_coverage_plan(
            catalog,
            [],
            wave_size=4,
            platform_filter="android",
        )
        # Apple MUST NOT be listed as absent when scoped strictly to Android!
        self.assertNotIn("Apple", plan["catalog_summary"]["absent_target_brands"])
        self.assertIn("Xiaomi", plan["catalog_summary"]["absent_target_brands"])
        self.assertEqual(plan["catalog_summary"]["form_factors"]["foldable"], 0)
        self.assertTrue(
            any("0 physical foldable" in g for g in plan["catalog_summary"]["honest_catalog_gaps"])
        )
        self.assertTrue(
            any("device_limit=0" in g for g in plan["catalog_summary"]["honest_catalog_gaps"])
        )

    def test_offline_cli_writes_json_and_markdown(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = pathlib.Path(tmp)
            cat_path = root / "catalog.json"
            cat_path.write_text(
                json.dumps(
                    [
                        {"os": "android", "os_version": "16.0", "device": "Samsung Galaxy S26", "realMobile": True},
                        {"os": "android", "os_version": "14.0", "device": "Xiaomi 14", "realMobile": True},
                        {"os": "android", "os_version": "15.0", "device": "Samsung Galaxy Z Fold 6", "realMobile": True},
                    ]
                ),
                encoding="utf-8",
            )
            summaries_dir = root / "summaries"
            summaries_dir.mkdir()
            (summaries_dir / "summary.json").write_text(
                json.dumps(
                    {
                        "devices": {
                            "Samsung Galaxy S26-16.0": {
                                "device": "Samsung Galaxy S26-16.0",
                                "status": "passed",
                                "passed": 11,
                                "failed": 0,
                                "total_tests": 11,
                                "metrics": {
                                    "trafficstats_tx_delta_bytes": 0,
                                    "zero_egress_verified": True,
                                },
                            }
                        }
                    }
                ),
                encoding="utf-8",
            )
            json_out = root / "plan.json"
            md_out = root / "plan.md"

            buf = io.StringIO()
            with contextlib.redirect_stdout(buf):
                rc = planner.main(
                    [
                        "--catalog-json",
                        str(cat_path),
                        "--summaries-dir",
                        str(summaries_dir),
                        "--platform",
                        "android",
                        "--wave-size",
                        "3",
                        "--recheck",
                        "Samsung Galaxy S26-16.0",
                        "--json-out",
                        str(json_out),
                        "--md-out",
                        str(md_out),
                        "--stdout-format",
                        "json",
                    ]
                )
            self.assertEqual(rc, 0)
            self.assertEqual(json.loads(buf.getvalue())["schema_version"], planner.SCHEMA_VERSION)
            self.assertTrue(json_out.is_file())
            self.assertTrue(md_out.is_file())

            data = json.loads(json_out.read_text(encoding="utf-8"))
            self.assertEqual(
                [x["device_key"] for x in data["next_priority_wave"]],
                ["Xiaomi 14-14.0", "Samsung Galaxy Z Fold 6-15.0", "Samsung Galaxy S26-16.0"],
            )
            md = md_out.read_text(encoding="utf-8")
            self.assertIn("Xiaomi 14-14.0", md)
            self.assertIn("Samsung Galaxy Z Fold 6-15.0", md)
            self.assertIn("Samsung Galaxy S26-16.0", md)

    def test_sanitize_text_redacts_credentials(self) -> None:
        user = "bs_test_user"
        key = "Sup3rS3cret+Key/99"
        b64 = base64.b64encode(f"{user}:{key}".encode("utf-8")).decode("ascii")
        sample = f"err https://{user}:{key}@api.example.com Basic {b64} key={key}"
        cleaned = planner.sanitize_text(sample, user, key)
        self.assertNotIn(key, cleaned)
        self.assertNotIn(b64, cleaned)
        self.assertIn("[REDACTED]", cleaned)


if __name__ == "__main__":
    unittest.main()
