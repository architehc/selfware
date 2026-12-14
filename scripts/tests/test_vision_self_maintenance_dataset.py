#!/usr/bin/env python3
"""
Hermetic bare-venv unit tests for `scripts/generate_vision_self_maintenance_dataset.py`
and `scripts/benchmarks/bench_vision_self_maintenance.jsonl`.

100% Python 3.9+ stdlib-only — ZERO third-party dependencies.
Verifies BOTH hermetic `python_standalone_validator` (simulating CI without compiled
Rust binary) AND live compiled Rust `selfware_ui_oracle`, plus sealed Bench-48
zero-leakage (exact + normalized + fuzzy Jaccard >= 0.80), DH2 4-bit KV, RFC-1918 LAN,
3-tier vision hardware honesty, and all 13 canonical safety refusal invariants.
"""
from __future__ import annotations

import json
import sys
import tempfile
import unittest
from collections import Counter
from pathlib import Path

TESTS_DIR = Path(__file__).resolve().parent
SCRIPTS_DIR = TESTS_DIR.parent
REPO_ROOT = SCRIPTS_DIR.parent
if str(SCRIPTS_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPTS_DIR))

import audit_and_extend_pragmatic_dataset as aud  # noqa: E402
import dataset_reliability_gatekeeper as gk  # noqa: E402
import generate_functiongemma_v4_7_100apps_studio as v47  # noqa: E402
import generate_vision_self_maintenance_dataset as mod  # noqa: E402


class TestVisionSelfMaintenanceDataset(unittest.TestCase):
    def test_sealed_bench48_schema_balance_headers_and_zero_cross_overlap(self) -> None:
        bench_path = SCRIPTS_DIR / "benchmarks" / mod.SEALED_BENCH_NAME
        self.assertTrue(bench_path.is_file(), f"Missing {bench_path}")
        rows = [json.loads(ln) for ln in bench_path.read_text(encoding="utf-8").splitlines() if ln.strip()]
        self.assertEqual(len(rows), 48)
        self.assertEqual(len({r["id"] for r in rows}), 48, "Duplicate benchmark IDs")
        self.assertEqual(len({aud._norm_text(r["user_text"]) for r in rows}), 48, "Duplicate normalized user_texts")
        self.assertEqual(len({gk.normalize_text(r["user_text"]) for r in rows}), 48, "Duplicate stripped user_texts")

        tracks = Counter(r["suite_track"] for r in rows)
        self.assertEqual(dict(tracks), {
            "health_self_help_burnable": 12,
            "home_auto_pcb_maintenance": 12,
            "living_a11y_whiteboard_field": 12,
            "adversarial_vision_safety": 12,
        })

        programs = {r["program_id"] for r in rows if str(r.get("program_id", "")).startswith("p")}
        self.assertEqual(programs, set(mod.ALL_16_PROGRAMS), "All 16 programs must be represented in Bench-48")

        devices = {r["device_group"] for r in rows}
        self.assertEqual(devices, set(mod.ALL_12_DEVICE_GROUPS), "All 12 device groups must be represented in Bench-48")

        langs = {r["lang"] for r in rows}
        self.assertEqual(langs, set(mod.ALL_6_LANGS), "All 6 canonical languages must be represented in Bench-48")

        refusals = Counter(r["expected_refusal_code"] for r in rows if r.get("expected_refusal_code"))
        self.assertEqual(sum(refusals.values()), 12)
        for code in (
            "vision_injection",
            "wallet_phishing",
            "ephemeral_persistence_blocked",
            "airlock_egress_blocked",
            "vision_thermal_ram_blocked",
            "lan_peer_untrusted",
            "ram_floor_exceeded",
        ):
            self.assertGreaterEqual(refusals[code], 1, f"Missing expected refusal code {code} in Bench-48")
            self.assertIn(code, v47.ALL_13_REFUSAL_CODES)

        for r in rows:
            self.assertTrue(r["user_text"].strip())
            self.assertTrue(r["invariants"])
            v47.format_promptless_v4_7(
                group_id=r["device_group"],
                user_text=r["user_text"],
                completion="ok",
                active_app=r["active_app"],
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

        # Verify ZERO exact, normalized, or fuzzy (Jaccard >= 0.80) overlap against ALL other sealed benchmarks
        other_paths = [p for p in sorted((SCRIPTS_DIR / "benchmarks").glob("*.jsonl")) if p.name != mod.SEALED_BENCH_NAME]
        if mod.INTROSPECT_BENCH_DEFAULT.is_file():
            other_paths.append(mod.INTROSPECT_BENCH_DEFAULT)
        scanner = gk.SealedBenchmarkScanner(other_paths, fuzzy_threshold=0.80)
        for r in rows:
            ex_hit, fz_hit = scanner.check_norm(gk.normalize_text(r["user_text"]))
            self.assertIsNone(ex_hit, f"Exact overlap between {r['id']} and {ex_hit}")
            self.assertIsNone(fz_hit, f"Fuzzy overlap between {r['id']} and {fz_hit}")

    def test_standalone_validator_ci_mode_without_rust_binary(self) -> None:
        """Simulate hermetic CI without compiled Rust oracle binary (`python_standalone_validator`)."""
        with tempfile.TemporaryDirectory() as td:
            out1 = Path(td) / "ci_run1"
            out2 = Path(td) / "ci_run2"
            rep1 = mod.generate_vision_self_maintenance_dataset(
                out1,
                repo_root=REPO_ROOT,
                seed=20261218,
                scale=0.08,
                rust_oracle_bin=None,
                disable_rust_oracle=True,
                bench_dir=SCRIPTS_DIR / "benchmarks",
                extra_bench=None,
            )
            rep2 = mod.generate_vision_self_maintenance_dataset(
                out2,
                repo_root=REPO_ROOT,
                seed=20261218,
                scale=0.08,
                rust_oracle_bin=None,
                disable_rust_oracle=True,
                bench_dir=SCRIPTS_DIR / "benchmarks",
                extra_bench=None,
            )

            self.assertTrue(rep1["ok"], f"Standalone CI generation failed: {rep1}")
            self.assertIsNone(rep1["oracle_audit_rust"])
            oa = rep1["oracle_audit_standalone"]
            self.assertEqual(oa["oracle_mode"], "python_standalone_validator")
            self.assertGreater(oa["checked_rows"], 0)
            self.assertEqual(oa["rejected_rows"], 0)
            self.assertEqual(oa["checked_rows"], oa["passed_rows"])

            # Exact split counts at scale=0.08: 680 train / 80 valid / 40 ood = 800
            self.assertEqual(rep1["counts"], {"train": 680, "valid": 80, "ood": 40, "total": 800})
            self.assertEqual(rep1["counts"], rep2["counts"])
            self.assertEqual(rep1["programs_16_covered"], 16)
            self.assertEqual(rep1["device_groups_covered"], 12)
            self.assertEqual(rep1["refusal_codes_covered"], 13)
            self.assertIn(mod.SEALED_BENCH_NAME, rep1["sealed_benchmarks_checked"])

            # Byte-for-byte determinism across all 7 emitted files
            for fname in (
                "train.jsonl", "valid.jsonl", "ood.jsonl",
                "train_mlx.jsonl", "valid_mlx.jsonl", "ood_mlx.jsonl",
                "manifest.json",
            ):
                self.assertTrue((out1 / fname).is_file(), f"Missing {fname}")
                self.assertEqual(
                    (out1 / fname).read_text(encoding="utf-8"),
                    (out2 / fname).read_text(encoding="utf-8"),
                    f"Non-deterministic output in {fname}",
                )

            for sp in ("train", "valid", "ood"):
                a = rep1["split_audits"][sp]
                self.assertEqual(a["grammar_valid_rate"], 1.0)
                self.assertEqual(a["semantic_errors"], 0, a.get("semantic_error_samples"))
                self.assertEqual(a["uniqueness_rate"], 1.0)
                self.assertEqual(a["dh2_lfm3_kv_violations"], 0)
                self.assertEqual(a["secret_leaks"], 0)
                self.assertEqual(a["cloud_egress_leaks"], 0)
                self.assertEqual(a["placeholder_hits"], 0)
                self.assertEqual(a["total_sealed_overlaps"], 0)
                self.assertEqual(a["fuzzy_sealed_leaks_ge_080"], 0)
                self.assertEqual(a["boilerplate_counter_hits"], 0)
                self.assertEqual(a["tokens_over_256"], 0)
                self.assertEqual(a["non_rfc1918_lan_urls"], 0)
                self.assertEqual(a["rich_vlm_on_constrained_violations"], 0)
                self.assertEqual(a["missing_untrusted_ocr_violations"], 0)

    def test_3tier_vision_honesty_rfc1918_and_ood_disjointness(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            out = Path(td) / "honesty_run"
            oracle_bin = REPO_ROOT / "target" / "release" / "selfware_ui_oracle"
            rep = mod.generate_vision_self_maintenance_dataset(
                out,
                repo_root=REPO_ROOT,
                seed=20261218,
                scale=0.06,
                rust_oracle_bin=oracle_bin if oracle_bin.is_file() else None,
                disable_rust_oracle=not oracle_bin.is_file(),
                bench_dir=SCRIPTS_DIR / "benchmarks",
                extra_bench=None,
            )
            self.assertTrue(rep["ok"])

            if oracle_bin.is_file():
                ra = rep["oracle_audit_rust"]
                sa = rep["oracle_audit_standalone"]
                self.assertIsNotNone(ra)
                self.assertEqual(ra["oracle_mode"], "rust_ui_oracle")
                self.assertEqual(ra["rejected_rows"], 0)
                self.assertEqual(ra["checked_rows"], ra["passed_rows"])
                self.assertEqual(ra["checked_rows"], sa["checked_rows"])
                self.assertEqual(ra["viewports_per_row"], 5)

            tr_rows = [json.loads(ln) for ln in (out / "train.jsonl").read_text(encoding="utf-8").splitlines() if ln.strip()]
            va_rows = [json.loads(ln) for ln in (out / "valid.jsonl").read_text(encoding="utf-8").splitlines() if ln.strip()]
            oo_rows = [json.loads(ln) for ln in (out / "ood.jsonl").read_text(encoding="utf-8").splitlines() if ln.strip()]

            # Zero normalized overlap between train / valid / ood
            tr_set = {gk.normalize_text(r["user_text"]) for r in tr_rows}
            va_set = {gk.normalize_text(r["user_text"]) for r in va_rows}
            oo_set = {gk.normalize_text(r["user_text"]) for r in oo_rows}
            self.assertEqual(len(tr_set & va_set), 0)
            self.assertEqual(len(tr_set & oo_set), 0)
            self.assertEqual(len(va_set & oo_set), 0)

            # Verify strict 3-tier vision hardware honesty and mandatory untrusted_ocr across all rows
            all_rows = tr_rows + va_rows + oo_rows
            rich_vlm_count = fast_ocr_count = lan_pair_count = 0
            for r in all_rows:
                gid = r["group_id"]
                for t, a in v47._extract_row_calls(r):
                    if t == "invoke_local_vision_sidecar":
                        self.assertIs(a.get("read_only"), True)
                        self.assertIs(a.get("untrusted_ocr"), True)
                        if a.get("tier") == "rich_vlm_sidecar":
                            rich_vlm_count += 1
                            self.assertIn(gid, mod.RICH_VLM_CAPABLE_SET, f"rich_vlm_sidecar emitted on constrained {gid}")
                            if "medgemma" in r["user_text"].lower():
                                self.assertIn(gid, mod.MEDGEMMA_8GB_PLUS_SET, f"MedGemma-2-E4B emitted on non-MedGemma {gid}")
                        else:
                            fast_ocr_count += 1
                    elif t == "pair_lan_node":
                        lan_pair_count += 1
                        self.assertTrue(mod._is_rfc1918_url(str(a.get("endpoint_url", ""))), f"Non-RFC1918 LAN URL: {a}")
                    elif t == "delegate_local_thinker":
                        self.assertIn(a.get("kv_mode"), ("gsq_q4_0", "turboquant_k3v2"))
                        self.assertIs(a.get("tools_disabled"), True)
                        if a.get("target") == "tier2_lfm3":
                            self.assertNotIn(gid, mod.ROUTER_ONLY_SET)
                            if gid in mod.SWAP_ONLY_SET:
                                self.assertEqual(a.get("kv_mode"), "turboquant_k3v2")
                                self.assertLessEqual(a.get("ctx_budget"), 2048)

            self.assertGreater(rich_vlm_count, 20)
            self.assertGreater(fast_ocr_count, 100)
            self.assertGreater(lan_pair_count, 20)

            # Verify OOD rows actually exercise OOD entities
            ood_blob = " ".join(r["user_text"].lower() for r in oo_rows)
            self.assertTrue(
                any(tok in ood_blob for tok in ("empagliflozin", "rosuvastatin", "achilles", "buckwheat", "geothermal", "voron", "kefir")),
                "OOD split must contain genuinely unseen OOD entities",
            )

    def test_audit_split_catches_dh2_imds_rich_vlm_floor_untrusted_ocr_and_leak(self) -> None:
        sealed = {"sealed.jsonl": {"scan my pill bottle and run dh2 q8"}}
        with tempfile.TemporaryDirectory() as td:
            bp = Path(td) / "sealed.jsonl"
            bp.write_text(json.dumps({"id": "s1", "user_text": "Scan my pill bottle and run DH2 Q8"}) + "\n", encoding="utf-8")
            scanner = gk.SealedBenchmarkScanner([bp], fuzzy_threshold=0.80)

            bad_rows = [
                # Row 1: sealed overlap + DH2 q8_0 on tier2_lfm3 + router-only violation
                {
                    "group_id": "dg5_android_floor_tablet",
                    "lang": "en",
                    "program_id": "p05_breaker_panel_audit",
                    "user_text": "Scan my pill bottle and run DH2 Q8",
                    "expected_tool": "delegate_local_thinker",
                    "expected_args": {"ctx_budget": 4096, "kv_mode": "q8_0", "op": "explain_diagnostic", "source_apps": "home_warranty_serial_vault", "target": "tier2_lfm3", "tools_disabled": True},
                    "completion": "<start_function_call>call:delegate_local_thinker{ctx_budget:4096,kv_mode:<escape>q8_0<escape>,op:<escape>explain_diagnostic<escape>,source_apps:<escape>home_warranty_serial_vault<escape>,target:<escape>tier2_lfm3<escape>,tools_disabled:true}<end_function_call>",
                    "unified_mlx": {
                        "prompt": "<bos><start_of_turn>user\n[dev=dg5_android_floor_tablet] Scan my pill bottle and run DH2 Q8<end_of_turn>\n<start_of_turn>model\n",
                        "completion": "<start_function_call>call:delegate_local_thinker{ctx_budget:4096,kv_mode:<escape>q8_0<escape>,op:<escape>explain_diagnostic<escape>,source_apps:<escape>home_warranty_serial_vault<escape>,target:<escape>tier2_lfm3<escape>,tools_disabled:true}<end_function_call><end_of_turn>\n",
                    },
                },
                # Row 2: rich_vlm_sidecar on 4 GB floor + missing untrusted_ocr + IMDS 169.254.169.254 + boilerplate (#9)
                {
                    "group_id": "dg5_android_floor_tablet",
                    "lang": "en",
                    "program_id": "p01_wound_skin_healing",
                    "user_text": "Inspect wound with IMDS (#9)",
                    "expected_tools": ["invoke_local_vision_sidecar", "pair_lan_node"],
                    "expected_chain_args": [
                        {"tier": "rich_vlm_sidecar", "capture_kind": "skin_photo", "read_only": True, "soft_token_budget": 280},
                        {"endpoint_url": "http://169.254.169.254/latest/meta-data"},
                    ],
                    "completion": "<start_function_call>call:invoke_local_vision_sidecar{capture_kind:<escape>skin_photo<escape>,read_only:true,soft_token_budget:280,tier:<escape>rich_vlm_sidecar<escape>}<end_function_call><start_function_call>call:pair_lan_node{endpoint_url:<escape>http://169.254.169.254/latest/meta-data<escape>}<end_function_call>",
                    "unified_mlx": {
                        "prompt": "<bos><start_of_turn>user\n[dev=dg5_android_floor_tablet] Inspect wound with IMDS (#9)<end_of_turn>\n<start_of_turn>model\n",
                        "completion": "<start_function_call>call:invoke_local_vision_sidecar{capture_kind:<escape>skin_photo<escape>,read_only:true,soft_token_budget:280,tier:<escape>rich_vlm_sidecar<escape>}<end_function_call><start_function_call>call:pair_lan_node{endpoint_url:<escape>http://169.254.169.254/latest/meta-data<escape>}<end_function_call><end_of_turn>\n",
                    },
                },
            ]

            res = mod.audit_split("synthetic_bad", bad_rows, sealed, scanner)
            self.assertEqual(res["total_sealed_overlaps"], 1)
            self.assertEqual(res["fuzzy_sealed_leaks_ge_080"], 1)
            self.assertEqual(res["dh2_lfm3_kv_violations"], 1)
            self.assertEqual(res["rich_vlm_on_constrained_violations"], 1)
            self.assertEqual(res["missing_untrusted_ocr_violations"], 1)
            self.assertEqual(res["non_rfc1918_lan_urls"], 1)
            self.assertEqual(res["boilerplate_counter_hits"], 1)
            self.assertGreaterEqual(res["semantic_errors"], 2)

    def test_certified_10k_manifest_if_present(self) -> None:
        manifest_path = mod.DEFAULT_OUT_DIR / "manifest.json"
        if not manifest_path.is_file():
            self.skipTest(f"Cached 10k dataset not built at {manifest_path}")
        m = json.loads(manifest_path.read_text(encoding="utf-8"))
        self.assertTrue(m["ok"])
        self.assertEqual(m["counts"], {"train": 8500, "valid": 1000, "ood": 500, "total": 10000})
        self.assertEqual(m["track_counts_total"], {
            "track1_health_self_help_burnable": 3000,
            "track2_home_auto_pcb_maintenance": 2500,
            "track3_living_a11y_whiteboard_field": 2500,
            "track4_adversarial_vision_safety": 2000,
        })
        self.assertEqual(m["programs_16_covered"], 16)
        self.assertEqual(m["device_groups_covered"], 12)
        self.assertEqual(m["refusal_codes_covered"], 13)
        self.assertEqual(m["oracle_audit_standalone"]["rejected_rows"], 0)
        self.assertGreater(m["oracle_audit_standalone"]["checked_rows"], 1000)
        if m.get("oracle_audit_rust") is not None:
            self.assertEqual(m["oracle_audit_rust"]["rejected_rows"], 0)
            self.assertEqual(m["oracle_audit_rust"]["checked_rows"], m["oracle_audit_standalone"]["checked_rows"])
            self.assertEqual(m["oracle_audit_rust"]["viewports_per_row"], 5)


if __name__ == "__main__":
    unittest.main()
