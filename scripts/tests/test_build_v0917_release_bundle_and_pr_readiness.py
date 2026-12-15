#!/usr/bin/env python3
"""Hermetic bare-venv stdlib unit tests for `scripts/build_v0917_release_bundle_and_pr_readiness.py`.

100% Python 3.9+ standard-library-only (`python3 -m venv --without-pip` & clean isolated CI worktree safe).
Covers positive live-repo introspection, clean-CI `--no-cache` / `--no-brain` fallback, deterministic
manifest SHA-256 reproducibility, Wave 5+ dynamic counts (Lean #32+, C-ABI 126+, BrowserStack Wave 12+),
and negative fail-closed gates (Lean escape hatches, forged `VerifiedFullAuto` badges, tracked binary
weights, leaked BrowserStack/API secrets, FFI header drift, and tampered LoRA checksums).
"""

from __future__ import annotations

import copy
import json
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest

TESTS_DIR = Path(__file__).resolve().parent
SCRIPTS_DIR = TESTS_DIR.parent
REPO_ROOT = SCRIPTS_DIR.parent
if str(SCRIPTS_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPTS_DIR))

import build_v0917_release_bundle_and_pr_readiness as rel  # noqa: E402
import model_safety_passport as msp  # noqa: E402


class TestBuildV0917ReleaseBundleAndPrReadiness(unittest.TestCase):
    """22 hermetic unit tests for v0.9.17 Sovereign Release Bundle & PR Readiness."""

    _tmp_root: tempfile.TemporaryDirectory[str]
    _out_dir: Path
    _checklist_path: Path
    _manifest: dict

    @classmethod
    def setUpClass(cls) -> None:
        cls._tmp_root = tempfile.TemporaryDirectory(prefix="sw_v0917_rel_test_")
        base = Path(cls._tmp_root.name)
        cls._out_dir = base / "artifacts"
        cls._checklist_path = base / "RELEASE_V0917_SOVEREIGN_BUNDLE_AND_PR_CHECKLIST.md"
        # Run in clean-CI mode (no ~/.cache or ~/.gemini dependency) so tests are fast and hermetic!
        cls._manifest = rel.build_v0917_release_bundle(
            repo_root=REPO_ROOT,
            brain_dir=None,
            cache_dir=None,
            out_dir=cls._out_dir,
            docs_checklist_out=cls._checklist_path,
            use_cache=False,
        )

    @classmethod
    def tearDownClass(cls) -> None:
        cls._tmp_root.cleanup()

    def test_01_live_repo_all_10_release_gates_green(self) -> None:
        self.assertTrue(self._manifest["release_ready"])
        gates = self._manifest["release_gates"]
        self.assertEqual(len(gates), 10)
        for gate in gates:
            self.assertTrue(gate["passed"], f"Gate failed unexpectedly: {gate}")

    def test_02_clean_ci_no_cache_no_brain_honest_provenance(self) -> None:
        self.assertEqual(
            self._manifest["synthetic_corpus"]["cache_mode"],
            "hermetic_embedded_fallback",
        )
        self.assertEqual(
            self._manifest["browserstack_verification"]["provenance"],
            "hermetic_embedded_snapshot",
        )
        self.assertEqual(self._manifest["model_catalog"]["provenance"], "hermetic_pinned_catalog")
        self.assertEqual(self._manifest["release"]["ambient_egress_bytes"], 0)

    def test_03_reproducible_manifest_deterministic_sha256(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            out_b = Path(td) / "second_run"
            manifest_b = rel.build_v0917_release_bundle(
                repo_root=REPO_ROOT,
                brain_dir=None,
                cache_dir=None,
                out_dir=out_b,
                use_cache=False,
            )
            self.assertEqual(
                self._manifest["manifest_payload_sha256"],
                manifest_b["manifest_payload_sha256"],
            )
            bytes_a = (self._out_dir / "release_manifest_v0917.json").read_bytes()
            bytes_b = (out_b / "release_manifest_v0917.json").read_bytes()
            self.assertEqual(bytes_a, bytes_b)

    def test_04_formal_lean_dynamic_pickup_model_32_plus(self) -> None:
        live_formal = self._manifest["formal_verification"]
        self.assertGreaterEqual(live_formal["lean_model_count"], 31)
        self.assertEqual(live_formal["escape_hatch_count"], 0)

        with tempfile.TemporaryDirectory() as td:
            root = Path(td)
            fdir = root / "formal"
            fdir.mkdir()
            for idx in range(1, 33):
                (fdir / f"Model{idx:02d}.lean").write_text(
                    f"-- Model #{idx}\ntheorem thm_{idx} : {idx} = {idx} := rfl\n",
                    encoding="utf-8",
                )
            (fdir / "sample_table.json").write_text('[["s0","ev","s1"]]\n', encoding="utf-8")
            res = rel.audit_formal_lean_models(root, min_models=31)
            self.assertTrue(res["passed"])
            self.assertEqual(res["lean_model_count"], 32)
            self.assertEqual(res["total_theorems_proved"], 32)
            self.assertEqual(res["escape_hatch_count"], 0)

    def test_05_formal_lean_escape_hatch_fail_closed_and_comment_safe(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            root = Path(td)
            fdir = root / "formal"
            fdir.mkdir()
            # Mentioning forbidden words inside line/block comments must NOT false-positive
            (fdir / "SafeComments.lean").write_text(
                "/- zero sorry, admit, axiom, native_decide, or unsafe allowed -/\n"
                "-- no sorry here either\n"
                "theorem clean_proof : 1 + 1 = 2 := rfl\n",
                encoding="utf-8",
            )
            clean_res = rel.audit_formal_lean_models(root, min_models=1)
            self.assertTrue(clean_res["passed"])
            self.assertEqual(clean_res["escape_hatch_count"], 0)

            # Real escape hatch in code MUST fail closed
            (fdir / "BadEscape.lean").write_text(
                "theorem broken_proof : False := by sorry\n",
                encoding="utf-8",
            )
            bad_res = rel.audit_formal_lean_models(root, min_models=1)
            self.assertFalse(bad_res["passed"])
            self.assertEqual(bad_res["escape_hatch_count"], 1)
            self.assertEqual(bad_res["escape_violations"][0]["token"], "sorry")

    def test_06_verified_model_catalog_calm_launch_250mib_and_dh2_rx(self) -> None:
        cat = self._manifest["model_catalog"]
        self.assertTrue(cat["passed"])
        calm = cat["pinned_calm_launch_bundle"]
        self.assertTrue(calm["within_budget"])
        self.assertLessEqual(calm["total_mib"], 250.0)
        self.assertAlmostEqual(calm["total_mib"], 231.67, places=2)
        self.assertEqual(calm["ambient_egress_bytes"], 0)
        self.assertGreaterEqual(cat["counts"]["total_lora_adapters"], 10)
        for q_id in ("lfm3-1.7b-gsq-iq4_xs_rco", "lfm3-omni-2b-looped-latent-v2.1-i1-iq4_xs"):
            self.assertIn(q_id, cat["quarantined_blocked_llm_ids"])

    def test_07_negative_catalog_oversized_bundle_or_f16_kv_or_rf_tx_fails_closed(self) -> None:
        cat_raw = copy.deepcopy(self._manifest["model_catalog"])
        bad_manifest = {
            "models": copy.deepcopy(cat_raw["models"]),
            "vision_models": copy.deepcopy(cat_raw["vision_models"]),
            "offline_stt_models": copy.deepcopy(cat_raw["offline_stt_models"]),
            "style_pack_lora_adapters": copy.deepcopy(cat_raw["style_pack_lora_adapters"]),
            "domain_pack_lora_adapters": copy.deepcopy(cat_raw["domain_pack_lora_adapters"]),
            "hardware_dsp_heads": copy.deepcopy(cat_raw["hardware_dsp_heads"]),
            "pinned_calm_launch_bundle": copy.deepcopy(cat_raw["pinned_calm_launch_bundle"]),
        }
        bad_manifest["pinned_calm_launch_bundle"]["total_mib"] = 259.50
        bad_manifest["models"][0]["default_kv_precision"] = "f16"
        bad_manifest["hardware_dsp_heads"][0]["transmit_capable"] = True
        for m in bad_manifest["models"]:
            if m["model_id"] == "lfm3-1.7b-gsq-iq4_xs_rco":
                m["recommended_for_production"] = True

        res = rel.audit_verified_model_catalog(
            REPO_ROOT, use_cache=False, catalog_manifest_override=bad_manifest
        )
        self.assertFalse(res["passed"])
        joined = " | ".join(res["violations"])
        self.assertIn("calm_launch_exceeded", joined)
        self.assertIn("dh2_kv_violation", joined)
        self.assertIn("dsp_transmit_capable_forbidden", joined)
        self.assertIn("quarantined_model_marked_production", joined)

    def test_08_swpass_v1_100pct_hmac_fmc5_and_tier_separation(self) -> None:
        sp = self._manifest["safety_passports"]
        self.assertTrue(sp["passed"])
        self.assertTrue(sp["all_hmac_and_fmc5_verified"])
        self.assertGreaterEqual(sp["passport_count"], 12)

        tiers = sp["tiers"]
        self.assertIn("functiongemma-270m-v5.1-plus-b08-immunization-lora", tiers["VerifiedFullAuto"])
        self.assertIn("ouro-1.4b-thinking-sovereign-v1-bf16", tiers["VerifiedFullAuto"])
        self.assertIn("ouro-1.4b-thinking-sovereign-v1-qat-hawq-760m", tiers["SandboxedDraftOnly"])
        self.assertIn("lfm3-1.7b-base-gsq-iq4_xs_rco", tiers["QuarantinedFallback"])
        self.assertIn("lfm3-omni-2b-looped-latent-v2.1-i1-iq4_xs", tiers["QuarantinedFallback"])

        for p in sp["passports"]:
            if p["effective_trust_tier"] == "VerifiedFullAuto":
                self.assertTrue(p["honest_green_badge"])
            elif p["effective_trust_tier"] == "SandboxedDraftOnly":
                self.assertFalse(p["honest_green_badge"])
                self.assertTrue(p["warden_airlock_required"])
                self.assertEqual(p["allowed_capabilities"], ["ReadOnlyDraft"])
            elif p["effective_trust_tier"] == "QuarantinedFallback":
                self.assertFalse(p["honest_green_badge"])
                self.assertTrue(p["blocked_quarantined"])
                self.assertEqual(p["allowed_capabilities"], [])

    def test_09_negative_forged_verified_full_auto_badge_fails_closed(self) -> None:
        base_passports = msp.build_measured_sovereign_passports()
        forged_list = copy.deepcopy(base_passports)
        # Attempt to forge VerifiedFullAuto + green badge on quarantined lfm3-omni-2b AND even re-sign HMAC!
        target = next(
            p for p in forged_list if p["payload"]["model_id"] == "lfm3-omni-2b-looped-latent-v2.1-i1-iq4_xs"
        )
        target["payload"]["claimed_trust_tier"] = "VerifiedFullAuto"
        target["payload"]["honest_green_badge"] = True
        canon = msp.canonical_json_bytes(target["payload"])
        seal_key = msp._derive_device_seal_key(
            b"selfware-deterministic-passport-seal-v1", target["signature"]["key_id"]
        )
        import hashlib
        import hmac

        target["signature"]["payload_sha256"] = hashlib.sha256(canon).hexdigest()
        target["signature"]["hmac_sha256"] = hmac.new(seal_key, canon, hashlib.sha256).hexdigest()

        res = rel.audit_sovereign_safety_passports(REPO_ROOT, passports_override=forged_list)
        self.assertFalse(res["passed"])
        joined = " | ".join(res["violations"])
        self.assertIn("PASSPORT_FORGERY_DETECTED", joined)
        self.assertIn("forged_green_badge", joined)
        self.assertIn("forged_trust_tier", joined)

    def test_10_c99_ffi_symbol_floor_and_wave5_126_dynamic_pickup(self) -> None:
        cabi = self._manifest["mobile_c99_ffi"]
        self.assertTrue(cabi["passed"])
        self.assertGreaterEqual(cabi["symbol_count"], 121)
        self.assertTrue(cabi["byte_identical_ios_bridge_header"])
        self.assertTrue(cabi["rust_ffi_symbol_parity"])

        # Simulate Wave 5 expanding C99 FFI to 126 functions
        with tempfile.TemporaryDirectory() as td:
            root = Path(td)
            h1 = root / "crates" / "selfware-mobile" / "include" / "selfware_mobile.h"
            h2 = (
                root
                / "mobile"
                / "ios"
                / "SelfwareSubstrate"
                / "Sources"
                / "CSelfwareMobile"
                / "include"
                / "c_selfware_mobile.h"
            )
            rs = root / "crates" / "selfware-mobile" / "src" / "ffi.rs"
            h1.parent.mkdir(parents=True)
            h2.parent.mkdir(parents=True)
            rs.parent.mkdir(parents=True)

            decls = "\n".join(f"char *sw_mobile_fn_{i:03d}(void);" for i in range(126))
            impls = "\n".join(
                f'#[no_mangle]\npub extern "C" fn sw_mobile_fn_{i:03d}() -> *mut c_char {{ std::ptr::null_mut() }}'
                for i in range(126)
            )
            h1.write_text(f"/* comment sw_mobile_ignored() */\n{decls}\n", encoding="utf-8")
            h2.write_text(h1.read_text(encoding="utf-8"), encoding="utf-8")
            rs.write_text(impls + "\n", encoding="utf-8")

            res = rel.audit_c99_ffi_parity(root, min_symbols=121)
            self.assertTrue(res["passed"])
            self.assertEqual(res["symbol_count"], 126)

    def test_11_negative_c99_ffi_header_drift_or_missing_rust_export_fails_closed(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            root = Path(td)
            h1 = root / "crates" / "selfware-mobile" / "include" / "selfware_mobile.h"
            h2 = (
                root
                / "mobile"
                / "ios"
                / "SelfwareSubstrate"
                / "Sources"
                / "CSelfwareMobile"
                / "include"
                / "c_selfware_mobile.h"
            )
            rs = root / "crates" / "selfware-mobile" / "src" / "ffi.rs"
            h1.parent.mkdir(parents=True)
            h2.parent.mkdir(parents=True)
            rs.parent.mkdir(parents=True)

            decls = "\n".join(f"char *sw_mobile_fn_{i:03d}(void);" for i in range(122))
            h1.write_text(decls + "\n", encoding="utf-8")
            h2.write_text(decls + "\n/* drifted comment */\n", encoding="utf-8")
            rs.write_text(
                '#[no_mangle]\npub extern "C" fn sw_mobile_fn_000() {}\n', encoding="utf-8"
            )

            res = rel.audit_c99_ffi_parity(root, min_symbols=121)
            self.assertFalse(res["passed"])
            self.assertIn("c_selfware_mobile_h_drift_detected", res["violations"])
            self.assertTrue(any(v.startswith("rust_ffi_mismatch") for v in res["violations"]))

    def test_12_sealed_benchmarks_sha256_and_committed_lora_manifests(self) -> None:
        sb = self._manifest["sealed_benchmarks"]
        self.assertGreaterEqual(sb["suite_count"], 29)
        self.assertGreaterEqual(sb["total_rows"], 1400)
        for suite in sb["suites"]:
            self.assertEqual(len(suite["sha256"]), 64)
            self.assertGreater(suite["rows"], 0)

        lm = self._manifest["committed_lora_manifests"]
        self.assertGreaterEqual(lm["count"], 3)
        for item in lm["manifests"]:
            self.assertEqual(item["exact_leaks"], 0)
            self.assertEqual(item["fuzzy_leaks"], 0)
            self.assertGreaterEqual(item["anchor_share_pct"], 33.3)
            self.assertGreaterEqual(item["verified_file_checksums_count"], 3)

    def test_13_negative_tampered_lora_manifest_checksum_fails_closed(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            root = Path(td)
            # Symlink scripts & src so AST audit runs, but create a tampered LoRA pack
            os_scripts = root / "scripts"
            os_scripts.mkdir()
            for fname in (
                "audit_synthetic_corpus_and_selfware_coverage.py",
                "verified_model_catalog.py",
                "model_safety_passport.py",
            ):
                shutil.copy2(REPO_ROOT / "scripts" / fname, os_scripts / fname)
            shutil.copytree(REPO_ROOT / "scripts" / "benchmarks", os_scripts / "benchmarks")
            shutil.copytree(REPO_ROOT / "src", root / "src")
            shutil.copytree(
                REPO_ROOT / "crates" / "selfware-mobile" / "include",
                root / "crates" / "selfware-mobile" / "include",
            )
            (root / "crates" / "selfware-mobile" / "src").mkdir(parents=True)
            for rs_file in (REPO_ROOT / "crates" / "selfware-mobile" / "src").glob("*.rs"):
                shutil.copy2(rs_file, root / "crates" / "selfware-mobile" / "src" / rs_file.name)

            pack_dir = root / "benchmarks" / "mobile" / "ux_theory_lora_v1"
            shutil.copytree(REPO_ROOT / "benchmarks" / "mobile" / "ux_theory_lora_v1", pack_dir)
            # Tamper with train_mlx.jsonl!
            (pack_dir / "train_mlx.jsonl").write_text('{"tampered": true}\n', encoding="utf-8")

            res = rel.audit_benchmarks_loras_and_corpus(root, cache_dir=None, min_suites=29)
            self.assertFalse(res["passed"])
            self.assertTrue(
                any("lora_manifest_checksum_mismatch" in v for v in res["violations"]),
                f"Expected checksum mismatch in {res['violations']}",
            )

    def test_14_synthetic_corpus_scale_anchor_floor_and_80unit_ast_coverage(self) -> None:
        sc = self._manifest["synthetic_corpus"]
        pt = sc["post_wave4_totals"]
        self.assertGreaterEqual(pt["datasets_count"], 50)
        self.assertGreaterEqual(pt["sft_total_rows"], 1_057_364)
        self.assertGreaterEqual(pt["dpo_preference_pairs"], 17_280)
        self.assertGreaterEqual(pt["grpo_rollout_candidates"], 16_188)
        self.assertGreaterEqual(pt["measured_bpe_tokens"], 460_000_000)

        sa = sc["safety_anchor_audit"]
        self.assertTrue(sa["all_certified_above_floor"])
        self.assertGreaterEqual(sa["min_certified_anchor_pct"], 33.3)

        ast_cov = sc["ast_capability_coverage"]
        self.assertEqual(ast_cov["total_canonical_units"], 80)
        self.assertEqual(ast_cov["after_wave4"]["well_covered"], 80)
        self.assertEqual(ast_cov["after_wave4"]["uncovered_gap"], 0)

    def test_15_git_tree_hygiene_live_repo_clean(self) -> None:
        gs = self._manifest["git_tree_safety"]
        self.assertTrue(gs["passed"])
        self.assertTrue(gs["passed_binaries"])
        self.assertTrue(gs["passed_secrets"])
        self.assertEqual(gs["tracked_binaries_count"], 0)
        self.assertEqual(gs["leaked_secrets_count"], 0)
        self.assertGreater(gs["tracked_files_count"], 500)

    def test_16_negative_tracked_binary_weights_fail_closed(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            root = Path(td)
            subprocess.run(["git", "init", "-q"], cwd=root, check=True)
            for bad_rel in (
                "weights/router.gguf",
                "lora/adapters.safetensors",
                "mobile/app-release.apk",
                "mobile/Selfware.ipa",
                "jni/arm64-v8a/libselfware_mobile.so",
            ):
                fp = root / bad_rel
                fp.parent.mkdir(parents=True, exist_ok=True)
                fp.write_bytes(b"\x7fELF_FAKE_BINARY_PAYLOAD")
            subprocess.run(["git", "add", "."], cwd=root, check=True)

            res = rel.audit_git_tree_safety(root)
            self.assertFalse(res["passed"])
            self.assertFalse(res["passed_binaries"])
            self.assertEqual(res["tracked_binaries_count"], 5)

    def test_17_negative_leaked_browserstack_and_api_secrets_fail_closed_and_redacted(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            root = Path(td)
            subprocess.run(["git", "init", "-q"], cwd=root, check=True)
            bs_secret = "z9y8x7w6v5u4t3s2r1q0p9o8"
            hf_secret = "hf_" + "K9mP4xQ7vL2nR8tW5yZ3cF6hJ1bN4dM8"
            gh_secret = "ghp_" + "R7tY9uI2oP4aS6dF8gH1jK3lZ5xC7vB9nM2q"
            leak_file = root / "scripts" / "accidental_leak.py"
            leak_file.parent.mkdir(parents=True)
            leak_file.write_text(
                f'URL = "https://ivo_user99:{bs_secret}@api-cloud.browserstack.com/app-automate"\n'
                f'BROWSERSTACK_ACCESS_KEY = "{bs_secret}"\n'
                f'HF_TOKEN = "{hf_secret}"\n'
                f'GH_TOKEN = "{gh_secret}"\n',
                encoding="utf-8",
            )
            subprocess.run(["git", "add", "."], cwd=root, check=True)

            res = rel.audit_git_tree_safety(root)
            self.assertFalse(res["passed"])
            self.assertFalse(res["passed_secrets"])
            self.assertGreaterEqual(res["leaked_secrets_count"], 4)
            rules_hit = {item["rule_id"] for item in res["leaked_secrets"]}
            self.assertIn("browserstack_basic_auth_url", rules_hit)
            self.assertIn("browserstack_hardcoded_access_key", rules_hit)
            self.assertIn("huggingface_api_token", rules_hit)
            self.assertIn("github_personal_access_token", rules_hit)
            # Ensure raw secrets are NEVER echoed into audit JSON!
            serialized = json.dumps(res)
            self.assertNotIn(bs_secret, serialized)
            self.assertNotIn(hf_secret, serialized)
            self.assertNotIn(gh_secret, serialized)

    def test_18_browserstack_dynamic_wave12_discovery_and_egress_fail_closed(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            bdir = Path(td)
            w12 = bdir / "browserstack_wave12_frontier_shield_and_care"
            w12.mkdir()
            (w12 / "summary.json").write_text(
                json.dumps(
                    {
                        "trust_state": "live_real_device_verified",
                        "devices_total": 6,
                        "devices_passing": 6,
                        "total_screenshots_pulled": 24,
                        "all_devices_zero_egress_verified": True,
                        "builds": [{"build_id": "abc1234567890", "status": "passed"}],
                        "devices": [{"platform": "android", "device_key": "Google Pixel 10 Pro-16.0"}],
                    }
                ),
                encoding="utf-8",
            )
            ev = rel.load_browserstack_and_lora_soup_evidence(bdir)
            self.assertEqual(ev["provenance"], "live_brain_summaries")
            self.assertEqual(ev["suites"][0]["suite_id"], "browserstack_wave12_frontier_shield_and_care")
            self.assertTrue(ev["all_zero_egress_verified"])

            # Now simulate an egress leak on physical device -> RG09 must fail closed!
            (w12 / "summary.json").write_text(
                json.dumps(
                    {
                        "trust_state": "live_real_device_verified",
                        "devices_total": 6,
                        "devices_passing": 6,
                        "total_screenshots_pulled": 24,
                        "all_devices_zero_egress_verified": False,
                    }
                ),
                encoding="utf-8",
            )
            ev_bad = rel.load_browserstack_and_lora_soup_evidence(bdir)
            self.assertFalse(ev_bad["all_zero_egress_verified"])
            gates_bad = rel.evaluate_release_gates(
                formal=self._manifest["formal_verification"],
                catalog=self._manifest["model_catalog"],
                passports=self._manifest["safety_passports"],
                cabi=self._manifest["mobile_c99_ffi"],
                bench_corpus={
                    "passed": True,
                    "sealed_benchmarks": self._manifest["sealed_benchmarks"],
                    "committed_lora_manifests": self._manifest["committed_lora_manifests"],
                    "synthetic_corpus": self._manifest["synthetic_corpus"],
                    "violations": [],
                },
                git_safety=self._manifest["git_tree_safety"],
                browserstack=ev_bad,
            )
            rg09 = next(g for g in gates_bad if g["gate_id"].startswith("RG09"))
            self.assertFalse(rg09["passed"])

    def test_19_hf_model_and_lora_card_yaml_frontmatter_and_disclosures(self) -> None:
        card = (self._out_dir / "HF_MODEL_AND_LORA_CARD.md").read_text(encoding="utf-8")
        self.assertTrue(card.startswith("---\nlicense: apache-2.0\n"))
        self.assertIn("231.67 MiB <= 250.00 MiB", card)
        self.assertIn("alpha* = 0.4278", card)
        self.assertIn("Ouro-1.4B-Thinking-Sovereign-v1", card)
        self.assertIn("lfm3-1.7b-gsq-iq4_xs_rco", card)
        self.assertIn("lfm3-omni-2b-looped-latent-v2.1-i1-iq4_xs", card)
        self.assertIn("QUARANTINED_BLOCKED", card)

    def test_20_hf_synthetic_corpus_card_and_pr_changelog_agents_rules(self) -> None:
        dcard = (self._out_dir / "HF_SYNTHETIC_CORPUS_CARD.md").read_text(encoding="utf-8")
        pt = self._manifest["synthetic_corpus"]["post_wave4_totals"]
        self.assertTrue(dcard.startswith("---\nlicense: apache-2.0\n"))
        self.assertIn(f"{pt['sft_total_rows']:,}", dcard)
        self.assertIn(f"{pt['dpo_preference_pairs']:,}", dcard)
        self.assertIn(f"{pt['grpo_rollout_candidates']:,}", dcard)
        self.assertIn("33.3%", dcard)
        self.assertIn("fg_v5_3_lean4_cegar_dpo", dcard)

        pr_md = (self._out_dir / "PR_CHANGELOG_v0.9.17_mobile.md").read_text(encoding="utf-8")
        chk_md = self._checklist_path.read_text(encoding="utf-8")
        for doc in (pr_md, chk_md):
            for rule_num in range(1, 7):
                self.assertIn(f"Rule {rule_num}", doc)
            self.assertIn("BrowserStack Physical-Device Verification Ledger", doc)
            self.assertIn("release/v0.9.17-mobile", doc)

    def test_21_scorecard_png_1680x1040_valid_ihdr_crc_and_size(self) -> None:
        png_path = self._out_dir / "v0917_release_readiness_scorecard.png"
        self.assertTrue(png_path.is_file())
        png_bytes = png_path.read_bytes()
        w, h = rel.validate_png_bytes(png_bytes)
        self.assertEqual((w, h), (1680, 1040))
        self.assertGreater(len(png_bytes), 25_000)

    def test_22_cli_no_cache_entrypoint_subprocess(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            proc = subprocess.run(
                [
                    sys.executable,
                    str(REPO_ROOT / "scripts" / "build_v0917_release_bundle_and_pr_readiness.py"),
                    "--repo-root",
                    str(REPO_ROOT),
                    "--no-cache",
                    "--out-dir",
                    td,
                    "--json-stdout",
                ],
                check=True,
                capture_output=True,
                text=True,
                timeout=60,
            )
            parsed = json.loads(proc.stdout)
            self.assertTrue(parsed["release_ready"])
            self.assertEqual(parsed["gates_passed"], 10)
            self.assertEqual(parsed["gates_total"], 10)

    def test_23_simulated_absent_cache_and_absent_brain_paths(self) -> None:
        """Simulate clean Ubuntu CI runner where /Users/ivo/.cache and /Users/ivo/.gemini do not exist."""
        orig_cache = rel.DEFAULT_CACHE_DIR
        orig_mlx = rel.DEFAULT_MLX_RUNS_DIR
        orig_brain = rel.DEFAULT_BRAIN_DIR
        try:
            rel.DEFAULT_CACHE_DIR = Path("/nonexistent_ci_host/.cache/selfware-work/datasets")
            rel.DEFAULT_MLX_RUNS_DIR = Path("/nonexistent_ci_host/.cache/selfware-work/mlx-runs")
            rel.DEFAULT_BRAIN_DIR = Path("/nonexistent_ci_host/.gemini/brain/none")
            with tempfile.TemporaryDirectory() as td:
                rc = rel.main(["--repo-root", str(REPO_ROOT), "--out-dir", td])
                self.assertEqual(rc, 0)
                summary = json.loads((Path(td) / "summary.json").read_text(encoding="utf-8"))
                self.assertTrue(summary["release_ready"])
                self.assertEqual(summary["gates_passed"], 10)
        finally:
            rel.DEFAULT_CACHE_DIR = orig_cache
            rel.DEFAULT_MLX_RUNS_DIR = orig_mlx
            rel.DEFAULT_BRAIN_DIR = orig_brain


if __name__ == "__main__":
    unittest.main()
