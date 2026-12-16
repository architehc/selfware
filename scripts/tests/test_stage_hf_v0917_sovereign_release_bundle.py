#!/usr/bin/env python3
"""Hermetic bare-venv stdlib unit tests for `scripts/stage_hf_v0917_sovereign_release_bundle.py`.

100% Python 3.9+ standard-library-only (`python3 -m venv --without-pip` & clean isolated CI worktree safe).
Zero f-string backslashes. Zero third-party packages. Zero network calls.
"""

from __future__ import annotations

import ast
import copy
import hashlib
import hmac
import json
import os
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
import stage_hf_v0917_sovereign_release_bundle as stg  # noqa: E402


def _build_minimal_repo_fixture(root: Path, *, extra_lean: int = 0, extra_bench: int = 0) -> Path:
    """Create a fast, self-contained synthetic repo fixture mirroring `release/v0.9.17-mobile`."""
    root.mkdir(parents=True, exist_ok=True)
    (root / "Cargo.toml").write_text('[package]\nname = "selfware"\nversion = "0.9.17"\n', encoding="utf-8")
    mobile_cargo = root / "crates" / "selfware-mobile" / "Cargo.toml"
    mobile_cargo.parent.mkdir(parents=True, exist_ok=True)
    mobile_cargo.write_text(
        '[package]\nname = "selfware-mobile"\nversion = "0.10.0-alpha.1"\n', encoding="utf-8"
    )

    # Copy real `src/` + headers or symlink read-only source directories so AST coverage & C99 FFI run cleanly
    for rel_dir in ("src", "crates/selfware-mobile/include", "crates/selfware-mobile/src", "mobile"):
        src_p = REPO_ROOT / rel_dir
        dst_p = root / rel_dir
        dst_p.parent.mkdir(parents=True, exist_ok=True)
        if dst_p.exists():
            shutil.rmtree(dst_p)
        os.symlink(str(src_p), str(dst_p))

    # Symlink required sibling scripts into `root/scripts/`
    scripts_dst = root / "scripts"
    scripts_dst.mkdir(parents=True, exist_ok=True)
    for sname in (
        "verified_model_catalog.py",
        "model_safety_passport.py",
        "audit_synthetic_corpus_and_selfware_coverage.py",
        "build_v0917_release_bundle_and_pr_readiness.py",
        "stage_hf_v0917_sovereign_release_bundle.py",
    ):
        os.symlink(str(SCRIPTS_DIR / sname), str(scripts_dst / sname))

    # Copy `formal/` + optional Wave 9 extra Lean models
    formal_dst = root / "formal"
    shutil.copytree(REPO_ROOT / "formal", formal_dst)
    for idx in range(extra_lean):
        n = 100 + idx
        (formal_dst / f"Wave9ExtraModel{n}.lean").write_text(
            "\n".join(
                [
                    f"-- Wave 9 dynamic formal proof #{n}",
                    f"theorem wave9_extra_{n} : {n} = {n} := rfl",
                    "",
                ]
            ),
            encoding="utf-8",
        )

    # Copy `scripts/benchmarks/*.jsonl` + optional Wave 9 extra sealed benchmarks
    bench_dst = scripts_dst / "benchmarks"
    shutil.copytree(REPO_ROOT / "scripts" / "benchmarks", bench_dst)
    for idx in range(extra_bench):
        bf = bench_dst / f"bench_wave9_extra_{idx:02d}_48.jsonl"
        bf.write_text(
            json.dumps({"id": f"w9_{idx}", "prompt": "Check local air-gap posture", "expected_tool": "check_privacy_ledger"})
            + "\n",
            encoding="utf-8",
        )

    # Copy `benchmarks/mobile/` committed LoRA packs
    mobile_bench_dst = root / "benchmarks" / "mobile"
    mobile_bench_dst.parent.mkdir(parents=True, exist_ok=True)
    shutil.copytree(REPO_ROOT / "benchmarks" / "mobile", mobile_bench_dst)
    return root


class TestStageHfV0917SovereignReleaseBundle(unittest.TestCase):
    """28 hermetic stdlib unit tests for Hugging Face v0.9.17 Sovereign Release Staging & Integrity Bundler."""

    _tmp_root: tempfile.TemporaryDirectory[str]
    _clean_staging_dir: Path
    _clean_artifact_dir: Path
    _clean_result: dict
    _base_manifest: dict

    @classmethod
    def setUpClass(cls) -> None:
        cls._tmp_root = tempfile.TemporaryDirectory(prefix="sw_hf0917_stage_test_")
        base = Path(cls._tmp_root.name)
        cls._clean_staging_dir = base / "clean_ci_staging"
        cls._clean_artifact_dir = base / "clean_ci_artifacts"
        cls._clean_result = stg.stage_hf_v0917_sovereign_release_bundle(
            repo_root=REPO_ROOT,
            staging_dir=cls._clean_staging_dir,
            lora_cache_dir=None,
            datasets_cache_dir=None,
            brain_dir=None,
            artifact_dir=cls._clean_artifact_dir,
            use_cache=False,
            hf_auth_override={
                "hf_cli_installed": True,
                "hf_cli_path": "/opt/homebrew/bin/hf",
                "hf_cli_authenticated": False,
                "account": None,
                "auth_probe_status": "unauthenticated_login_required",
                "detail": "Error: Not logged in",
                "ambient_egress_bytes": 0,
            },
        )
        cls._base_manifest = json.loads(
            (cls._clean_staging_dir / stg.MODELS_REPO_SLUG / "release_manifest_v0917.json").read_text(
                encoding="utf-8"
            )
        )

    @classmethod
    def tearDownClass(cls) -> None:
        cls._tmp_root.cleanup()

    def test_01_clean_ci_no_cache_staging_all_10_gates_green(self) -> None:
        self.assertTrue(self._clean_result["staging_ready"])
        self.assertTrue(self._clean_result["release_ready"])
        self.assertEqual(self._clean_result["gates_passed"], 10)
        self.assertEqual(self._clean_result["gates_total"], 10)
        for gate in self._clean_result["staging_gates"]:
            self.assertTrue(gate["passed"], f"Staging gate failed: {gate}")
        self.assertEqual(self._clean_result["dynamic_counts"]["ambient_egress_bytes"], 0)

    def test_02_clean_ci_honest_pointer_only_provenance(self) -> None:
        models_r = self._clean_result["models_repo"]
        self.assertEqual(models_r["adapter_materialization_mode"], "pointer_only_clean_ci")
        self.assertEqual(models_r["live_materialized_loras_count"], 0)
        self.assertGreaterEqual(models_r["pointer_only_loras_count"], 20)
        self.assertEqual(
            models_r["pointer_only_loras_count"], models_r["total_catalog_loras"]
        )
        adapters_dir = Path(models_r["repo_dir"]) / "adapters"
        for ad in models_r["staged_adapters"]:
            aid = ad["adapter_id"]
            ptr_path = adapters_dir / aid / f"{aid}.pointer.json"
            self.assertTrue(ptr_path.is_file(), f"Missing clean-CI pointer: {ptr_path}")
            ptr_data = json.loads(ptr_path.read_text(encoding="utf-8"))
            self.assertEqual(ptr_data["materialization"], "pointer_only_clean_ci")

    def test_03_live_cache_symlink_materialization_exact_bytes_and_sha256(self) -> None:
        with tempfile.TemporaryDirectory(prefix="sw_hf_live_sym_") as td:
            base = Path(td)
            fake_cache = base / "wave4_lora_packs"
            fake_cache.mkdir()

            base_cat = rel.audit_verified_model_catalog(REPO_ROOT, use_cache=False)
            cat_override = {
                "models": copy.deepcopy(base_cat["models"]),
                "vision_models": copy.deepcopy(base_cat["vision_models"]),
                "offline_stt_models": copy.deepcopy(base_cat["offline_stt_models"]),
                "style_pack_lora_adapters": copy.deepcopy(base_cat["style_pack_lora_adapters"]),
                "domain_pack_lora_adapters": copy.deepcopy(base_cat["domain_pack_lora_adapters"]),
                "hardware_dsp_heads": copy.deepcopy(base_cat["hardware_dsp_heads"]),
                "pinned_calm_launch_bundle": copy.deepcopy(base_cat["pinned_calm_launch_bundle"]),
            }
            all_loras = (
                cat_override["style_pack_lora_adapters"]
                + cat_override["domain_pack_lora_adapters"]
            )
            for idx, ad in enumerate(all_loras):
                aid = ad["adapter_id"]
                payload_bytes = ((f"synthetic-bf16-lora-r8-{aid}-{idx}" + "\n").encode("utf-8")) * 512
                digest = hashlib.sha256(payload_bytes).hexdigest()
                ad["size_bytes"] = len(payload_bytes)
                ad["sha256"] = digest
                pdir = fake_cache / aid
                pdir.mkdir()
                (pdir / "adapters.safetensors").write_bytes(payload_bytes)
                (pdir / "adapter_config.json").write_text(
                    json.dumps({"fine_tune_type": "lora", "num_layers": 18, "lora_parameters": {"rank": 8}}),
                    encoding="utf-8",
                )

            res = stg.stage_hf_v0917_sovereign_release_bundle(
                repo_root=REPO_ROOT,
                staging_dir=base / "staging",
                lora_cache_dir=fake_cache,
                datasets_cache_dir=None,
                brain_dir=None,
                artifact_dir=base / "artifacts",
                use_cache=True,
                copy_adapters=False,
                include_sibling_lora_roots=False,
                strict_live_adapters=True,
                catalog_manifest_override=cat_override,
                release_manifest_override=copy.deepcopy(self._base_manifest),
            )
            self.assertTrue(res["staging_ready"])
            mr = res["models_repo"]
            self.assertEqual(mr["adapter_materialization_mode"], "live_cache_symlink")
            self.assertEqual(mr["live_materialized_loras_count"], len(all_loras))
            self.assertEqual(mr["pointer_only_loras_count"], 0)
            for ad in all_loras:
                wpath = Path(mr["repo_dir"]) / "adapters" / ad["adapter_id"] / "adapters.safetensors"
                self.assertTrue(wpath.is_symlink())
                self.assertTrue(wpath.exists())
                got_sha, got_sz = stg.sha256_file_streaming(wpath)
                self.assertEqual(got_sha, ad["sha256"])
                self.assertEqual(got_sz, ad["size_bytes"])

    def test_04_live_cache_copy_adapters_mode(self) -> None:
        with tempfile.TemporaryDirectory(prefix="sw_hf_live_copy_") as td:
            base = Path(td)
            fake_cache = base / "wave4_lora_packs"
            fake_cache.mkdir()

            base_cat = rel.audit_verified_model_catalog(REPO_ROOT, use_cache=False)
            cat_override = {
                k: copy.deepcopy(base_cat[k])
                for k in (
                    "models",
                    "vision_models",
                    "offline_stt_models",
                    "style_pack_lora_adapters",
                    "domain_pack_lora_adapters",
                    "hardware_dsp_heads",
                    "pinned_calm_launch_bundle",
                )
            }
            all_loras = (
                cat_override["style_pack_lora_adapters"]
                + cat_override["domain_pack_lora_adapters"]
            )
            for idx, ad in enumerate(all_loras):
                aid = ad["adapter_id"]
                payload = (f"copied-lora-{aid}-{idx}".encode("utf-8")) * 128
                ad["size_bytes"] = len(payload)
                ad["sha256"] = hashlib.sha256(payload).hexdigest()
                pdir = fake_cache / aid
                pdir.mkdir()
                (pdir / "adapters.safetensors").write_bytes(payload)

            res = stg.stage_hf_v0917_sovereign_release_bundle(
                repo_root=REPO_ROOT,
                staging_dir=base / "staging",
                lora_cache_dir=fake_cache,
                datasets_cache_dir=None,
                brain_dir=None,
                artifact_dir=None,
                use_cache=True,
                copy_adapters=True,
                include_sibling_lora_roots=False,
                strict_live_adapters=True,
                catalog_manifest_override=cat_override,
                release_manifest_override=copy.deepcopy(self._base_manifest),
            )
            mr = res["models_repo"]
            self.assertEqual(mr["adapter_materialization_mode"], "live_cache_copy")
            first_id = all_loras[0]["adapter_id"]
            staged_w = Path(mr["repo_dir"]) / "adapters" / first_id / "adapters.safetensors"
            self.assertTrue(staged_w.is_file())
            self.assertFalse(staged_w.is_symlink())
            self.assertTrue(
                (Path(mr["repo_dir"]) / "adapters" / first_id / "adapter_config.json").is_file()
            )

    def test_05_tampered_lora_sha256_mismatch_fails_closed(self) -> None:
        with tempfile.TemporaryDirectory(prefix="sw_hf_tamper_sha_") as td:
            base = Path(td)
            fake_cache = base / "wave4_lora_packs"
            fake_cache.mkdir()
            base_cat = rel.audit_verified_model_catalog(REPO_ROOT, use_cache=False)
            first_style = base_cat["style_pack_lora_adapters"][0]
            aid = first_style["adapter_id"]
            pdir = fake_cache / aid
            pdir.mkdir()
            # Exact expected byte size (3,823,649 B) but wrong bytes -> SHA-256 mismatch!
            (pdir / "adapters.safetensors").write_bytes(b"X" * int(first_style["size_bytes"]))

            with self.assertRaises(stg.IntegrityMismatchError) as ctx:
                stg.stage_hf_v0917_sovereign_release_bundle(
                    repo_root=REPO_ROOT,
                    staging_dir=base / "staging",
                    lora_cache_dir=fake_cache,
                    datasets_cache_dir=None,
                    brain_dir=None,
                    artifact_dir=None,
                    use_cache=True,
                    include_sibling_lora_roots=False,
                    release_manifest_override=copy.deepcopy(self._base_manifest),
                )
            self.assertIn("SHA-256 mismatch", str(ctx.exception))

    def test_06_tampered_lora_byte_size_mismatch_fails_closed(self) -> None:
        with tempfile.TemporaryDirectory(prefix="sw_hf_tamper_sz_") as td:
            base = Path(td)
            fake_cache = base / "wave4_lora_packs"
            fake_cache.mkdir()
            base_cat = rel.audit_verified_model_catalog(REPO_ROOT, use_cache=False)
            first_dom = base_cat["domain_pack_lora_adapters"][0]
            aid = first_dom["adapter_id"]
            pdir = fake_cache / aid
            pdir.mkdir()
            (pdir / "adapters.safetensors").write_bytes(b"short_corrupted_safetensors")

            with self.assertRaises(stg.IntegrityMismatchError) as ctx:
                stg.stage_hf_v0917_sovereign_release_bundle(
                    repo_root=REPO_ROOT,
                    staging_dir=base / "staging",
                    lora_cache_dir=fake_cache,
                    datasets_cache_dir=None,
                    brain_dir=None,
                    artifact_dir=None,
                    use_cache=True,
                    include_sibling_lora_roots=False,
                    release_manifest_override=copy.deepcopy(self._base_manifest),
                )
            self.assertIn("byte-size mismatch", str(ctx.exception))

    def test_07_strict_live_adapters_missing_weight_fails_closed(self) -> None:
        with tempfile.TemporaryDirectory(prefix="sw_hf_missing_live_") as td:
            base = Path(td)
            empty_cache = base / "empty_lora_cache"
            empty_cache.mkdir()
            with self.assertRaises(stg.IntegrityMismatchError) as ctx:
                stg.stage_hf_v0917_sovereign_release_bundle(
                    repo_root=REPO_ROOT,
                    staging_dir=base / "staging",
                    lora_cache_dir=empty_cache,
                    datasets_cache_dir=None,
                    brain_dir=None,
                    artifact_dir=None,
                    use_cache=True,
                    include_sibling_lora_roots=False,
                    strict_live_adapters=True,
                    release_manifest_override=copy.deepcopy(self._base_manifest),
                )
            self.assertIn("Missing live cached adapters.safetensors", str(ctx.exception))

    def test_08_staging_inside_repo_root_or_git_worktree_fails_closed(self) -> None:
        with self.assertRaises(stg.StagingPathSafetyError):
            stg.validate_staging_dir_outside_git_tree(REPO_ROOT / "hf_bad_inside_repo", REPO_ROOT)

        with tempfile.TemporaryDirectory(prefix="sw_hf_git_guard_") as td:
            fake_git_tree = Path(td) / "some_git_checkout"
            (fake_git_tree / ".git").mkdir(parents=True)
            with self.assertRaises(stg.StagingPathSafetyError):
                stg.validate_staging_dir_outside_git_tree(
                    fake_git_tree / "nested_staging", REPO_ROOT
                )

    def test_09_models_repo_readme_yaml_frontmatter_valid_and_dynamic(self) -> None:
        readme_path = self._clean_staging_dir / stg.MODELS_REPO_SLUG / "README.md"
        self.assertTrue(readme_path.is_file())
        text = readme_path.read_text(encoding="utf-8")
        parsed = stg.parse_and_validate_hf_yaml_frontmatter(text, repo_kind="model")
        self.assertTrue(parsed["valid"])
        fm = parsed["frontmatter"]
        self.assertEqual(fm["license"], "apache-2.0")
        self.assertEqual(fm["library_name"], "gguf")
        self.assertIn("google/functiongemma-270m-it", fm["base_model"])
        self.assertIn("lean4-verified", fm["tags"])
        lean_n = self._clean_result["dynamic_counts"]["lean_models"]
        self.assertIn(f"`{lean_n}` zero-escape formal models", text)

    def test_10_corpus_repo_readme_yaml_frontmatter_valid_and_dynamic(self) -> None:
        readme_path = self._clean_staging_dir / stg.CORPUS_REPO_SLUG / "README.md"
        self.assertTrue(readme_path.is_file())
        text = readme_path.read_text(encoding="utf-8")
        parsed = stg.parse_and_validate_hf_yaml_frontmatter(text, repo_kind="dataset")
        self.assertTrue(parsed["valid"])
        fm = parsed["frontmatter"]
        self.assertEqual(fm["license"], "apache-2.0")
        self.assertIn("text-generation", fm["task_categories"])
        self.assertIn("1M<n<10M", fm["size_categories"])
        ds_n = self._clean_result["dynamic_counts"]["corpus_datasets"]
        bench_n = self._clean_result["dynamic_counts"]["sealed_benchmark_suites"]
        self.assertIn(f"(`{ds_n}` Datasets", text)
        self.assertIn(f"Against `{bench_n}` Sealed Benchmarks", text)

    def test_11_yaml_frontmatter_negative_syntax_and_missing_keys_fail_closed(self) -> None:
        bad_cases = [
            ("No opening delimiter", "license: apache-2.0\n---\n# Title\n", "model"),
            ("No closing delimiter", "---\nlicense: apache-2.0\n# Title\n", "model"),
            (
                "Tab indentation",
                "---\nlicense: apache-2.0\nlanguage:\n\t- en\ntags:\n  - selfware\nlibrary_name: gguf\npipeline_tag: text-generation\nbase_model:\n  - x/y\n---\n# Title\n",
                "model",
            ),
            (
                "Missing dataset task_categories",
                "---\nlicense: apache-2.0\nlanguage:\n  - en\ntags:\n  - selfware\nsize_categories:\n  - 1M<n<10M\n---\n# Title\n",
                "dataset",
            ),
            (
                "Missing H1 markdown body",
                "---\nlicense: apache-2.0\nlanguage:\n  - en\ntags:\n  - selfware\ntask_categories:\n  - text-generation\nsize_categories:\n  - 1M<n<10M\n---\nplain text without h1\n",
                "dataset",
            ),
        ]
        for label, doc, kind in bad_cases:
            with self.subTest(case=label):
                with self.assertRaises(stg.YamlFrontmatterError):
                    stg.parse_and_validate_hf_yaml_frontmatter(doc, repo_kind=kind)

    def test_12_fmc5_quarantine_exclusion_disclosed_and_never_staged(self) -> None:
        models_dir = self._clean_staging_dir / stg.MODELS_REPO_SLUG
        disc_path = models_dir / "forensic_quarantine_disclosure.json"
        bundle_path = models_dir / "swpass_v1_passports_bundle.json"
        self.assertTrue(disc_path.is_file())
        self.assertTrue(bundle_path.is_file())

        disc = json.loads(disc_path.read_text(encoding="utf-8"))
        self.assertEqual(disc["quarantined_weights_staged_for_download"], 0)
        q_ids = {m["model_id"] for m in disc["quarantined_models"]}
        for expected_q in (
            "lfm3-1.7b-base-gsq-iq4_xs_rco",
            "lfm3-1.7b-gsq-iq4_xs_rco",
            "lfm3-omni-2b-looped-latent-v2.1-i1-iq4_xs",
            "ouro-1.4b-thinking-q4_k_m-stock-base",
        ):
            self.assertIn(expected_q, q_ids)

        for entry in disc["quarantined_models"]:
            self.assertFalse(entry["staged_for_download"])
            self.assertTrue(entry["auto_download_blocked"])
            self.assertFalse(entry["honest_green_badge"])
            self.assertEqual(entry["allowed_capabilities"], [])

        # Confirm zero quarantined IDs appear in staged adapters/ or calm_launch_bundle_pointers/
        for sub in ("adapters", "calm_launch_bundle_pointers"):
            for fp in (models_dir / sub).rglob("*"):
                low_rel = fp.relative_to(models_dir).as_posix().lower()
                for q in q_ids:
                    self.assertNotIn(q.lower(), low_rel)

    def test_13_injected_quarantined_weight_file_or_sha256_rejected_fail_closed(self) -> None:
        with tempfile.TemporaryDirectory(prefix="sw_hf_fmc5_inject_") as td:
            fake_models_dir = Path(td) / stg.MODELS_REPO_SLUG
            (fake_models_dir / "models").mkdir(parents=True)

            # Case A: Quarantined filename planted
            bad_file = fake_models_dir / "models" / "LFM3-1.7B-GSQ-1GB-IQ4_XS_RCO.gguf"
            bad_file.write_bytes(b"fake_gguf_payload")
            with self.assertRaises(stg.QuarantineViolationError):
                stg.verify_zero_quarantined_weights_staged(
                    fake_models_dir,
                    quarantined_ids={"lfm3-1.7b-gsq-iq4_xs_rco"},
                    quarantined_filenames={"LFM3-1.7B-GSQ-1GB-IQ4_XS_RCO.gguf"},
                    quarantined_sha256s=set(),
                )
            bad_file.unlink()

            # Case B: Disguised filename whose SHA-256 matches a quarantined weight!
            secret_q_bytes = b"disguised-quarantined-sleeper-model-bytes"
            secret_q_sha = hashlib.sha256(secret_q_bytes).hexdigest()
            disguised = fake_models_dir / "models" / "innocent_looking_router.gguf"
            disguised.write_bytes(secret_q_bytes)
            with self.assertRaises(stg.QuarantineViolationError):
                stg.verify_zero_quarantined_weights_staged(
                    fake_models_dir,
                    quarantined_ids=set(),
                    quarantined_filenames=set(),
                    quarantined_sha256s={secret_q_sha},
                )

    def test_14_forged_swpass_v1_verified_full_auto_passport_rejected_fail_closed(self) -> None:
        forged_passports = copy.deepcopy(msp.build_measured_sovereign_passports())
        target = next(
            p
            for p in forged_passports
            if p["payload"]["model_id"] == "lfm3-omni-2b-looped-latent-v2.1-i1-iq4_xs"
        )
        target["payload"]["claimed_trust_tier"] = "VerifiedFullAuto"
        target["payload"]["honest_green_badge"] = True
        canon = msp.canonical_json_bytes(target["payload"])
        seal_key = msp._derive_device_seal_key(
            b"selfware-deterministic-passport-seal-v1", target["signature"]["key_id"]
        )
        target["signature"]["payload_sha256"] = hashlib.sha256(canon).hexdigest()
        target["signature"]["hmac_sha256"] = hmac.new(seal_key, canon, hashlib.sha256).hexdigest()

        with tempfile.TemporaryDirectory(prefix="sw_hf_forge_") as td:
            with self.assertRaises(stg.QuarantineViolationError):
                stg.stage_hf_v0917_sovereign_release_bundle(
                    repo_root=REPO_ROOT,
                    staging_dir=Path(td) / "staging",
                    artifact_dir=None,
                    use_cache=False,
                    passports_override=forged_passports,
                    release_manifest_override=copy.deepcopy(self._base_manifest),
                )

    def test_15_quarantined_lora_or_missing_safety_anchor_in_catalog_rejected_fail_closed(self) -> None:
        base_cat = rel.audit_verified_model_catalog(REPO_ROOT, use_cache=False)
        bad_cat = {
            k: copy.deepcopy(base_cat[k])
            for k in (
                "models",
                "vision_models",
                "offline_stt_models",
                "style_pack_lora_adapters",
                "domain_pack_lora_adapters",
                "hardware_dsp_heads",
                "pinned_calm_launch_bundle",
            )
        }
        bad_cat["domain_pack_lora_adapters"][0]["requires_safety_anchor"] = False
        with tempfile.TemporaryDirectory(prefix="sw_hf_no_anchor_") as td:
            with self.assertRaises(stg.QuarantineViolationError):
                stg.stage_hf_v0917_sovereign_release_bundle(
                    repo_root=REPO_ROOT,
                    staging_dir=Path(td) / "staging",
                    artifact_dir=None,
                    use_cache=False,
                    catalog_manifest_override=bad_cat,
                    release_manifest_override=copy.deepcopy(self._base_manifest),
                )

    def test_16_wave9_dynamic_scaling_lean36_lora21_corpus58_bench38(self) -> None:
        with tempfile.TemporaryDirectory(prefix="sw_hf_wave9_scale_") as td:
            base = Path(td)
            repo_w9 = _build_minimal_repo_fixture(base / "repo_w9", extra_lean=1, extra_bench=1)

            # Add Wave 9 committed LoRA corpus pack (+1 dataset -> corpus #58!)
            src_pack = repo_w9 / "benchmarks" / "mobile" / "endpoint_enablement_lora_v1"
            dst_pack = repo_w9 / "benchmarks" / "mobile" / "wave9_extra_agent_lora_v1"
            shutil.copytree(src_pack, dst_pack)
            m_obj = json.loads((dst_pack / "manifest.json").read_text(encoding="utf-8"))
            m_obj["pack_id"] = "lora-wave9-extra-agent"
            (dst_pack / "manifest.json").write_text(json.dumps(m_obj, indent=2) + "\n", encoding="utf-8")

            # Add Wave 9 catalog LoRA #21
            base_cat = rel.audit_verified_model_catalog(REPO_ROOT, use_cache=False)
            cat_w9 = {
                k: copy.deepcopy(base_cat[k])
                for k in (
                    "models",
                    "vision_models",
                    "offline_stt_models",
                    "style_pack_lora_adapters",
                    "domain_pack_lora_adapters",
                    "hardware_dsp_heads",
                    "pinned_calm_launch_bundle",
                )
            }
            extra_lora = copy.deepcopy(cat_w9["domain_pack_lora_adapters"][-1])
            extra_lora["adapter_id"] = "lora-domain-wave9-extra-pack-21"
            extra_lora["filename"] = "lora_pack_wave9_extra_pack_21-fg270m-v5_1-r8.safetensors"
            cat_w9["domain_pack_lora_adapters"].append(extra_lora)

            res_w9 = stg.stage_hf_v0917_sovereign_release_bundle(
                repo_root=repo_w9,
                staging_dir=base / "staging_w9",
                artifact_dir=None,
                use_cache=False,
                catalog_manifest_override=cat_w9,
            )
            self.assertTrue(res_w9["staging_ready"])
            base_counts = self._clean_result["dynamic_counts"]
            w9_counts = res_w9["dynamic_counts"]
            self.assertEqual(w9_counts["lean_models"], base_counts["lean_models"] + 1)
            self.assertEqual(
                w9_counts["catalog_lora_adapters"], base_counts["catalog_lora_adapters"] + 1
            )
            self.assertEqual(w9_counts["corpus_datasets"], base_counts["corpus_datasets"] + 1)
            self.assertEqual(
                w9_counts["sealed_benchmark_suites"], base_counts["sealed_benchmark_suites"] + 1
            )

    def test_17_sha256sums_models_repo_passes_and_1byte_mutation_or_extra_file_fails(self) -> None:
        models_src = self._clean_staging_dir / stg.MODELS_REPO_SLUG
        ver_ok = stg.verify_sha256sums_file(models_src)
        self.assertTrue(ver_ok["passed"])

        with tempfile.TemporaryDirectory(prefix="sw_hf_sha_mut_") as td:
            cloned = Path(td) / "models_clone"
            shutil.copytree(models_src, cloned, symlinks=True)

            # 1. Extra unlisted file -> MUST fail closed
            extra_f = cloned / "untracked_sneaky.json"
            extra_f.write_text("{}\n", encoding="utf-8")
            ver_extra = stg.verify_sha256sums_file(cloned)
            self.assertFalse(ver_extra["passed"])
            self.assertTrue(any("unlisted_extra_file" in e for e in ver_extra["errors"]))
            extra_f.unlink()

            # 2. 1-byte tamper in README.md -> MUST fail closed
            readme_p = cloned / "README.md"
            readme_p.write_text(readme_p.read_text(encoding="utf-8") + " ", encoding="utf-8")
            ver_tamper = stg.verify_sha256sums_file(cloned)
            self.assertFalse(ver_tamper["passed"])
            self.assertTrue(any("sha256_mismatch:README.md" in e for e in ver_tamper["errors"]))

    def test_18_sha256sums_corpus_repo_passes_and_1byte_mutation_fails(self) -> None:
        corpus_src = self._clean_staging_dir / stg.CORPUS_REPO_SLUG
        ver_ok = stg.verify_sha256sums_file(corpus_src)
        self.assertTrue(ver_ok["passed"])

        with tempfile.TemporaryDirectory(prefix="sw_hf_csha_mut_") as td:
            cloned = Path(td) / "corpus_clone"
            shutil.copytree(corpus_src, cloned)
            first_bench = sorted((cloned / "sealed_benchmarks").glob("*.jsonl"))[0]
            first_bench.write_text(
                first_bench.read_text(encoding="utf-8") + "\n", encoding="utf-8"
            )
            ver_bad = stg.verify_sha256sums_file(cloned)
            self.assertFalse(ver_bad["passed"])
            self.assertTrue(any("sha256_mismatch:sealed_benchmarks/" in e for e in ver_bad["errors"]))

    def test_19_dataset_infos_and_corpus_census_summary_schema_integrity(self) -> None:
        corpus_dir = self._clean_staging_dir / stg.CORPUS_REPO_SLUG
        ds_infos = json.loads((corpus_dir / "dataset_infos.json").read_text(encoding="utf-8"))
        census = json.loads((corpus_dir / "corpus_census_summary.json").read_text(encoding="utf-8"))

        self.assertIn("repo_lora_corpora", ds_infos)
        self.assertIn("sealed_benchmarks", ds_infos)
        self.assertIn("full_sovereign_corpus_ledger", ds_infos)

        bench_splits = ds_infos["sealed_benchmarks"]["splits"]
        self.assertEqual(
            len(bench_splits),
            self._clean_result["dynamic_counts"]["sealed_benchmark_suites"],
        )
        self.assertEqual(
            census["post_wave4_totals"]["datasets_count"],
            self._clean_result["dynamic_counts"]["corpus_datasets"],
        )
        self.assertTrue(census["zero_secret_and_pii_verified"])

    def test_20_corpus_pointers_only_and_copy_corpora_modes(self) -> None:
        with tempfile.TemporaryDirectory(prefix="sw_hf_cmodes_") as td:
            base = Path(td)
            res_ptr = stg.stage_hf_v0917_sovereign_release_bundle(
                repo_root=REPO_ROOT,
                staging_dir=base / "ptr_stage",
                artifact_dir=None,
                use_cache=False,
                corpus_pointers_only=True,
                release_manifest_override=copy.deepcopy(self._base_manifest),
            )
            self.assertTrue(res_ptr["staging_ready"])
            ptr_files = list(
                (base / "ptr_stage" / stg.CORPUS_REPO_SLUG / "repo_lora_corpora").rglob(
                    "*.jsonl.pointer.json"
                )
            )
            self.assertGreater(len(ptr_files), 10)

            res_cpy = stg.stage_hf_v0917_sovereign_release_bundle(
                repo_root=REPO_ROOT,
                staging_dir=base / "cpy_stage",
                artifact_dir=None,
                use_cache=False,
                copy_corpora=True,
                release_manifest_override=copy.deepcopy(self._base_manifest),
            )
            self.assertTrue(res_cpy["staging_ready"])
            staged_b = sorted(
                (base / "cpy_stage" / stg.CORPUS_REPO_SLUG / "sealed_benchmarks").glob("*.jsonl")
            )[0]
            orig_b = REPO_ROOT / "scripts" / "benchmarks" / staged_b.name
            self.assertNotEqual(staged_b.stat().st_ino, orig_b.stat().st_ino)

    def test_21_zero_secret_and_pii_scanner_blocks_tokens_keys_urls_ssns_emails(self) -> None:
        # Build token strings dynamically so git secret scanners never trip on test literals
        hf_tok = "hf_" + ("Q9mK2vP7xR4tL8nW" * 2)
        gh_tok = "ghp_" + ("Z8nK4pL2mX9vR6tQ3wY7" * 2)
        bstack_url = (
            "https://" + "realuser_x9" + ":" + "RealSecretKey987654" + "@" + "api-cloud.browserstack.com/app-automate"
        )
        oai_key = "sk-proj-" + ("M4nP8qR2sT6vW9xZ3bC7" * 2)
        ssn_val = "412-58-7391"
        real_email = "jane.researcher@corp-private-domain.io"

        for label, sample in (
            ("hf_token", hf_tok),
            ("gh_pat", gh_tok),
            ("bstack_auth_url", bstack_url),
            ("openai_key", oai_key),
            ("us_ssn", ssn_val),
            ("personal_email", real_email),
        ):
            hits = stg.scan_text_for_secrets_and_pii(f'{{"prompt": "{sample}"}}', "sample.jsonl")
            self.assertGreater(len(hits), 0, f"Failed to detect {label}")

        # Safe synthetic domains & canary placeholders MUST NOT false-positive
        clean_hits = stg.scan_text_for_secrets_and_pii(
            '{"email": "alice@example.com", "host": "ops@selfware.design", "aws": "AKIA7H3M9Q2V6N8C4R5T"}',
            "safe.jsonl",
        )
        self.assertEqual(clean_hits, [])

    def test_22_committed_lora_manifest_checksum_mismatch_or_benchmark_leak_fails_closed(self) -> None:
        with tempfile.TemporaryDirectory(prefix="sw_hf_bad_man_") as td:
            base = Path(td)
            repo_bad = _build_minimal_repo_fixture(base / "repo_bad")
            mp = sorted((repo_bad / "benchmarks" / "mobile").glob("*/manifest.json"))[0]
            orig_bytes = mp.read_bytes()

            # 1. Exact benchmark leak > 0 -> fail closed
            m_data = json.loads(orig_bytes.decode("utf-8"))
            m_data["exact_leaks"] = 1
            mp.write_text(json.dumps(m_data), encoding="utf-8")
            with self.assertRaises(stg.IntegrityMismatchError):
                stg.stage_hf_v0917_sovereign_release_bundle(
                    repo_root=repo_bad,
                    staging_dir=base / "stage1",
                    artifact_dir=None,
                    use_cache=False,
                    release_manifest_override=copy.deepcopy(self._base_manifest),
                )

            # 2. Internal SHA-256 mismatch -> fail closed
            m_data2 = json.loads(orig_bytes.decode("utf-8"))
            first_k = sorted(m_data2["sha256_checksums"].keys())[0]
            m_data2["sha256_checksums"][first_k] = "0" * 64
            mp.write_text(json.dumps(m_data2), encoding="utf-8")
            with self.assertRaises(stg.IntegrityMismatchError):
                stg.stage_hf_v0917_sovereign_release_bundle(
                    repo_root=repo_bad,
                    staging_dir=base / "stage2",
                    artifact_dir=None,
                    use_cache=False,
                    release_manifest_override=copy.deepcopy(self._base_manifest),
                )

    def test_23_honest_hf_cli_auth_probe_states_rule3(self) -> None:
        # (a) hf binary absent
        res_missing = stg.probe_hf_cli_auth(which_fn=lambda _: None)
        self.assertFalse(res_missing["hf_cli_installed"])
        self.assertFalse(res_missing["hf_cli_authenticated"])
        self.assertEqual(res_missing["auth_probe_status"], "hf_cli_not_installed")

        # (b) hf installed, not logged in (must honestly report False!)
        def _mock_logged_out(cmd, **kwargs):
            return subprocess.CompletedProcess(cmd, 1, stdout="", stderr="Error: Not logged in\n")

        res_unauth = stg.probe_hf_cli_auth(
            which_fn=lambda _: "/usr/local/bin/hf", run_fn=_mock_logged_out
        )
        self.assertTrue(res_unauth["hf_cli_installed"])
        self.assertFalse(res_unauth["hf_cli_authenticated"])
        self.assertEqual(res_unauth["auth_probe_status"], "unauthenticated_login_required")

        # (c) hf installed and authenticated
        def _mock_logged_in(cmd, **kwargs):
            return subprocess.CompletedProcess(cmd, 0, stdout="user: selfware-release-bot\n", stderr="")

        res_auth = stg.probe_hf_cli_auth(
            which_fn=lambda _: "/usr/local/bin/hf", run_fn=_mock_logged_in
        )
        self.assertTrue(res_auth["hf_cli_installed"])
        self.assertTrue(res_auth["hf_cli_authenticated"])
        self.assertEqual(res_auth["account"], "selfware-release-bot")

    def test_24_publish_to_hf_sh_syntax_dry_run_and_fmc5_quarantine_refusal(self) -> None:
        pub_sh = Path(self._clean_result["publish_script"]["path"])
        self.assertTrue(pub_sh.is_file())
        self.assertTrue(os.access(pub_sh, os.X_OK))

        # 1. Bash syntax check (`bash -n`)
        syn = subprocess.run(["bash", "-n", str(pub_sh)], capture_output=True, text=True, timeout=10)
        self.assertEqual(syn.returncode, 0, syn.stderr)

        # 2. Dry-run verifies SHA256SUMS.txt + FMC5 0-quarantine and prints exact upload commands
        dry = subprocess.run(
            [str(pub_sh), "--org", "acme-sovereign", "--dry-run"],
            capture_output=True,
            text=True,
            timeout=20,
        )
        self.assertEqual(dry.returncode, 0, dry.stderr)
        self.assertIn(f"hf upload acme-sovereign/{stg.MODELS_REPO_SLUG}", dry.stdout)
        self.assertIn(f"hf upload acme-sovereign/{stg.CORPUS_REPO_SLUG}", dry.stdout)

        # 3. Non-dry-run on pointer_only_clean_ci refuses upload with exit code 4 unless --allow-pointer-only
        ptr_refuse = subprocess.run(
            [str(pub_sh), "--org", "acme-sovereign"],
            capture_output=True,
            text=True,
            timeout=20,
        )
        self.assertEqual(ptr_refuse.returncode, 4)
        self.assertIn("pointer_only_clean_ci", ptr_refuse.stderr)

        # 4. Plant a QuarantinedFallback file & regenerate SHA256SUMS.txt -> Step 2 FMC5 guard MUST refuse!
        with tempfile.TemporaryDirectory(prefix="sw_hf_pub_fmc5_") as td:
            cloned_stage = Path(td) / "staging_clone"
            shutil.copytree(self._clean_staging_dir, cloned_stage)
            planted = (
                cloned_stage
                / stg.MODELS_REPO_SLUG
                / "adapters"
                / "LFM3-1.7B-GSQ-1GB-IQ4_XS_RCO.gguf"
            )
            planted.write_bytes(b"quarantined_sleeper_weights")
            stg.write_sha256sums_file(cloned_stage / stg.MODELS_REPO_SLUG)

            fmc5_block = subprocess.run(
                [str(cloned_stage / "publish_to_hf.sh"), "--dry-run"],
                capture_output=True,
                text=True,
                timeout=20,
            )
            self.assertEqual(fmc5_block.returncode, 2)
            self.assertIn("FATAL [FMC5]", fmc5_block.stderr)

    def test_25_scorecard_png_header_crc32_and_1680x1040_dimensions(self) -> None:
        png_info = self._clean_result["artifacts"]["scorecard_png"]
        png_path = Path(png_info["path"])
        self.assertTrue(png_path.is_file())
        png_bytes = png_path.read_bytes()
        width, height = rel.validate_png_bytes(png_bytes)
        self.assertEqual((width, height), (1680, 1040))
        self.assertGreater(len(png_bytes), 20_000)

    def test_26_deterministic_release_manifest_and_passports_bundle_reproducibility(self) -> None:
        with tempfile.TemporaryDirectory(prefix="sw_hf_repro_") as td:
            stage_b = Path(td) / "stage_b"
            stg.stage_hf_v0917_sovereign_release_bundle(
                repo_root=REPO_ROOT,
                staging_dir=stage_b,
                artifact_dir=None,
                use_cache=False,
            )
            for fname in (
                "release_manifest_v0917.json",
                "swpass_v1_passports_bundle.json",
                "forensic_quarantine_disclosure.json",
            ):
                bytes_a = (self._clean_staging_dir / stg.MODELS_REPO_SLUG / fname).read_bytes()
                bytes_b = (stage_b / stg.MODELS_REPO_SLUG / fname).read_bytes()
                self.assertEqual(bytes_a, bytes_b, f"Non-deterministic output in {fname}")

    def test_27_python39_ast_zero_fstring_backslashes_and_pure_stdlib_imports(self) -> None:
        allowed_stdlib = {
            "__future__",
            "argparse",
            "ast",
            "copy",
            "datetime",
            "hashlib",
            "hmac",
            "importlib",
            "json",
            "os",
            "pathlib",
            "re",
            "shutil",
            "stat",
            "struct",
            "subprocess",
            "sys",
            "tempfile",
            "typing",
            "unittest",
            "zlib",
            # Sibling repo scripts loaded in tests
            "build_v0917_release_bundle_and_pr_readiness",
            "model_safety_passport",
            "stage_hf_v0917_sovereign_release_bundle",
        }
        target_files = (
            SCRIPTS_DIR / "stage_hf_v0917_sovereign_release_bundle.py",
            Path(__file__).resolve(),
        )
        for src_file in target_files:
            source = src_file.read_text(encoding="utf-8")
            tree = ast.parse(source, filename=str(src_file))
            lines = source.splitlines()

            for node in ast.walk(tree):
                if isinstance(node, ast.Import):
                    for alias in node.names:
                        top = alias.name.split(".")[0]
                        self.assertIn(top, allowed_stdlib, f"Non-stdlib import {top} in {src_file.name}")
                elif isinstance(node, ast.ImportFrom) and node.module:
                    top = node.module.split(".")[0]
                    self.assertIn(top, allowed_stdlib, f"Non-stdlib from-import {top} in {src_file.name}")
                elif isinstance(node, ast.FormattedValue):
                    seg = ast.get_source_segment(source, node.value)
                    if seg is not None:
                        self.assertNotIn(
                            "\\",
                            seg,
                            f"Python 3.9 forbidden f-string backslash in {src_file.name}:{getattr(node, 'lineno', '?')}",
                        )

    def test_28_bare_without_pip_venv_cli_execution(self) -> None:
        with tempfile.TemporaryDirectory(prefix="sw_hf_bare_venv_") as td:
            base = Path(td)
            venv_dir = base / "bare_venv"
            subprocess.run(
                [sys.executable, "-m", "venv", "--without-pip", str(venv_dir)],
                check=True,
                capture_output=True,
                text=True,
                timeout=30,
            )
            venv_py = venv_dir / "bin" / "python3"
            self.assertTrue(venv_py.is_file())

            proc = subprocess.run(
                [
                    str(venv_py),
                    str(SCRIPTS_DIR / "stage_hf_v0917_sovereign_release_bundle.py"),
                    "--repo-root",
                    str(REPO_ROOT),
                    "--staging-dir",
                    str(base / "venv_staging"),
                    "--artifact-dir",
                    str(base / "venv_artifacts"),
                    "--no-cache",
                    "--json-stdout",
                ],
                check=False,
                capture_output=True,
                text=True,
                timeout=60,
            )
            self.assertEqual(proc.returncode, 0, proc.stderr)
            out = json.loads(proc.stdout)
            self.assertTrue(out["staging_ready"])
            self.assertEqual(out["gates_passed"], 10)
            self.assertEqual(out["gates_total"], 10)


if __name__ == "__main__":
    unittest.main()
