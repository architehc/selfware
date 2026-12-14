#!/usr/bin/env python3
"""Stdlib-only unit tests for scripts/qat_hawq_quantizer.py.

100% Python 3.9+ standard-library only (bare `--without-pip` venv compatible).
ZERO network calls inside unit tests.
"""

from __future__ import annotations

import contextlib
import io
import json
import pathlib
import sys
import tempfile
import unittest
from typing import List, Tuple


TESTS_DIR = pathlib.Path(__file__).resolve().parent
SCRIPTS_DIR = TESTS_DIR.parent
if str(SCRIPTS_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPTS_DIR))

import qat_hawq_quantizer as qhq  # noqa: E402
import verified_model_catalog as catalog  # noqa: E402


def _run_cli(argv: List[str]) -> Tuple[int, str, str]:
    out = io.StringIO()
    err = io.StringIO()
    with contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
        rc = qhq.main(argv)
    return rc, out.getvalue(), err.getvalue()


class TestNanbeigeCompressedTensorsAudit(unittest.TestCase):
    def test_canonical_nanbeige_zero_byte_error_and_governance_flags(self) -> None:
        cfg = qhq.build_canonical_nanbeige_config()
        audit = qhq.parse_compressed_tensors_config(cfg)

        self.assertEqual(audit.repo_id, "cyankiwi/Nanbeige4.3-3B-QAT-HAWQ")
        self.assertEqual(audit.model_type, "nanbeige")
        self.assertEqual(audit.architectures, ("NanbeigeForCausalLM",))
        self.assertFalse(audit.is_moe)
        self.assertTrue(audit.is_looped_dense)
        self.assertEqual(audit.num_hidden_layers, 22)
        self.assertEqual(audit.num_loops, 2)
        self.assertEqual(audit.effective_layers, 44)
        self.assertEqual(audit.hidden_size, 3072)
        self.assertEqual(audit.intermediate_size, 10752)
        self.assertEqual(audit.num_attention_heads, 48)
        self.assertEqual(audit.num_key_value_heads, 8)
        self.assertEqual(audit.head_dim, 128)
        self.assertEqual(audit.vocab_size, 166144)
        self.assertFalse(audit.tie_word_embeddings)
        self.assertEqual(audit.max_position_embeddings, 524288)
        self.assertEqual(audit.quantized_tensor_count, 154)

        # Verify exact 7 published groups tensor counts
        by_group = {g["group_name"]: g for g in audit.group_summaries}
        self.assertEqual(by_group["group_0"]["tensor_count"], 7)
        self.assertEqual(by_group["group_0"]["num_bits"], 7)
        self.assertEqual(by_group["group_0"]["group_size"], 32)
        self.assertEqual(by_group["group_1"]["tensor_count"], 37)
        self.assertEqual(by_group["group_2"]["tensor_count"], 39)
        self.assertEqual(by_group["group_3"]["tensor_count"], 3)
        self.assertEqual(by_group["group_4"]["tensor_count"], 34)
        self.assertEqual(by_group["group_5"]["tensor_count"], 13)
        self.assertEqual(by_group["group_6"]["tensor_count"], 21)

        # Exact byte accounting matches real HF 3,903,830,224 B (3,722.98 MiB) to +0 B!
        self.assertEqual(audit.embed_tokens_bytes, 1_020_788_736)
        self.assertEqual(audit.lm_head_bytes, 1_020_788_736)
        self.assertEqual(audit.estimated_safetensors_bytes, 3_903_830_224)
        self.assertEqual(audit.byte_accounting_delta_bytes, 0)
        self.assertEqual(audit.estimated_safetensors_mib, 3722.98)
        self.assertTrue(audit.exceeds_800mb_cap)

        # Governance & DH2 flags honestly reported
        self.assertTrue(audit.requires_custom_code)
        self.assertEqual(
            audit.custom_code_files,
            ("configuration_nanbeige.py", "modeling_nanbeige.py"),
        )
        self.assertEqual(audit.license_name, "cyankiwi-community-model-license-1.0")
        self.assertTrue(audit.upstream_kv_violates_dh2)
        self.assertEqual(audit.upstream_kv_bits, 8)
        joined_flags = " ".join(audit.governance_flags)
        self.assertIn("exceeds_800mib_cap", joined_flags)
        self.assertIn("requires_trust_remote_code", joined_flags)
        self.assertIn("upstream_kv_violates_lean_dh2_4bit_floor", joined_flags)

    def test_fetch_hf_config_rejects_untrusted_or_non_https_urls_without_network(self) -> None:
        for bad_url in (
            "http://huggingface.co/cyankiwi/Nanbeige4.3-3B-QAT-HAWQ/raw/main/config.json",
            "https://evil.example.invalid/config.json",
            "https://169.254.169.254/latest/meta-data/config.json",
            "https://huggingface.co/org/repo/../../etc/passwd/config.json",
            "https://huggingface.co/org/repo/raw/main/not_config.txt",
        ):
            with self.assertRaises(qhq.SecurityPolicyError):
                qhq.fetch_hf_config(bad_url)


class TestDh2KvFloorAndHawqOptimizer(unittest.TestCase):
    def test_dh2_4bit_kv_floor_accepts_4bit_and_rejects_q8_fp8_f16_bf16_f32(self) -> None:
        for ok_kv in ("turboquant_k3v2", "gsq_q4_0", "rotated_q4_0", "q4_0", "iq4_nl"):
            norm = qhq.validate_dh2_kv_precision(ok_kv)
            self.assertIn(norm, qhq.DH2_ALLOWED_MOBILE_KV_PRECISIONS)

        for bad_kv in ("q8_0", "fp8", "f8_e4m3", "f16", "fp16", "bf16", "f32", "fp32", ""):
            with self.assertRaises(qhq.Dh2KvPolicyError):
                qhq.validate_dh2_kv_precision(bad_kv)
            with self.assertRaises(qhq.Dh2KvPolicyError):
                qhq.kv_cache_bytes_dh2(
                    num_effective_layers=24,
                    num_kv_heads=4,
                    head_dim=128,
                    context_len=4096,
                    kv_precision=bad_kv,
                )

        kv_q4 = qhq.kv_cache_bytes_dh2(
            num_effective_layers=24, num_kv_heads=4, head_dim=128, context_len=4096, kv_precision="gsq_q4_0"
        )
        kv_k3v2 = qhq.kv_cache_bytes_dh2(
            num_effective_layers=24, num_kv_heads=4, head_dim=128, context_len=4096, kv_precision="turboquant_k3v2"
        )
        self.assertGreater(kv_q4, kv_k3v2)
        self.assertEqual(kv_q4, 54 * qhq.MIB)

    def test_hawq_optimizer_prioritizes_high_hessian_trace_and_obeys_monotonicity(self) -> None:
        # Two identical-shape tensors; tensor A has 10x higher Hessian trace Omega_A > Omega_B
        specs = [
            qhq.TensorSpec(
                name="high_omega", gguf_pattern="blk\\.0\\.attn_q", layer_idx=0, role="attn_qkv",
                out_features=2048, in_features=2048, min_bits=2, max_bits=7, omega_hessian_trace=10.0,
            ),
            qhq.TensorSpec(
                name="low_omega", gguf_pattern="blk\\.10\\.ffn_up", layer_idx=10, role="mlp_gu",
                out_features=2048, in_features=2048, min_bits=2, max_bits=7, omega_hessian_trace=1.0,
            ),
        ]
        # Tight budget enough to upgrade one tensor significantly
        ok_tight, alloc_tight = qhq.solve_hawq_bit_allocation(
            specs, core_active_ram_budget_bytes=4 * qhq.MIB
        )
        self.assertTrue(ok_tight)
        by_name = {a.name: a for a in alloc_tight}
        self.assertGreaterEqual(by_name["high_omega"].bits, by_name["low_omega"].bits)
        self.assertLessEqual(sum(a.active_ram_bytes for a in alloc_tight), 4 * qhq.MIB)

        # Monotonicity: larger budget -> strictly lower or equal total weighted Hessian loss
        ok_wide, alloc_wide = qhq.solve_hawq_bit_allocation(
            specs, core_active_ram_budget_bytes=8 * qhq.MIB
        )
        self.assertTrue(ok_wide)
        loss_tight = sum(a.weighted_loss for a in alloc_tight)
        loss_wide = sum(a.weighted_loss for a in alloc_wide)
        self.assertLessEqual(loss_wide, loss_tight)

        # Infeasible budget fails honestly
        ok_bad, _ = qhq.solve_hawq_bit_allocation(specs, core_active_ram_budget_bytes=1024)
        self.assertFalse(ok_bad)
        with self.assertRaises(qhq.BudgetInfeasibleError):
            qhq.solve_hawq_bit_allocation(
                specs, core_active_ram_budget_bytes=1024, raise_on_infeasible=True
            )


class TestFourArchitectureProfiles(unittest.TestCase):
    def test_all_four_profiles_honest_memory_and_safety_floors(self) -> None:
        comp = qhq.compare_architecture_profiles()
        by_id = {p["profile_id"]: p for p in comp["profiles"]}
        self.assertEqual(len(by_id), 4)

        # 1. Published Nanbeige4.3-3B-QAT-HAWQ honestly exceeds 800 MiB
        p1 = by_id["nanbeige4_3_3b_qat_hawq_published"]
        self.assertEqual(p1["total_disk_mib"], 3722.98)
        self.assertTrue(p1["exceeds_800mb_cap"])
        self.assertFalse(p1["feasible"])
        self.assertTrue(p1["requires_custom_code"])
        self.assertEqual(p1["license_spdx"], "cyankiwi-community-model-license-1.0")

        # 2. Mobile Looped-Paged Nanbeige fits <= 800 MiB via mmap paging
        p2 = by_id["nanbeige4_3_3b_qat_hawq_mobile_looped_paged"]
        self.assertTrue(p2["feasible"])
        self.assertFalse(p2["exceeds_800mb_cap"])
        self.assertLessEqual(p2["total_active_ram_mib"], 800.0)
        self.assertIn("mmap_paged", p2["paging_mode"])

        # 3. Sovereign MoE 3.0B-A0.8B fits <= 785 MiB (< 800 MiB), Apache-2.0, zero custom_code
        p3_res = qhq.build_profile("sovereign_moe_3b_a0_8b_qat_hawq")
        self.assertTrue(p3_res.feasible)
        self.assertFalse(p3_res.exceeds_800mb_cap)
        self.assertLessEqual(p3_res.total_active_ram_mib, 785.0)
        self.assertEqual(p3_res.license_spdx, "apache-2.0")
        self.assertFalse(p3_res.requires_custom_code)
        # Verify router gates locked 8-bit Q8_0, edge attn >= 5-6 bit, routed experts 2-3 bit
        self.assertEqual(p3_res.role_bit_summary["router"]["min_bits"], 8)
        self.assertEqual(p3_res.role_bit_summary["router"]["max_bits"], 8)
        self.assertEqual(p3_res.role_bit_summary["router"]["gguf_types"], ["Q8_0"])
        self.assertGreaterEqual(p3_res.role_bit_summary["attn_qkv"]["max_bits"], 6)
        self.assertGreaterEqual(p3_res.role_bit_summary["routed_expert"]["min_bits"], 2)
        self.assertLessEqual(p3_res.role_bit_summary["routed_expert"]["max_bits"], 3)
        # Verify exact byte parity with verified_model_catalog.py!
        cat_moe = catalog.get_model_by_id("sovereign-moe-3b-a0.8b-qat-hawq-800mb")
        assert cat_moe is not None
        self.assertEqual(cat_moe.size_bytes, p3_res.total_disk_bytes)
        self.assertEqual(cat_moe.active_ram_target_mib, p3_res.total_active_ram_mib)

        # 4. Sovereign Coder 1.5B Apache-2.0 fits <= 760 MiB with ZERO paging
        p4_res = qhq.build_profile("sovereign_coder_1_5b_qat_hawq")
        self.assertTrue(p4_res.feasible)
        self.assertFalse(p4_res.exceeds_800mb_cap)
        self.assertLessEqual(p4_res.total_active_ram_mib, 760.0)
        self.assertEqual(p4_res.paging_mode, "none_zero_paging_100pct_resident")
        self.assertEqual(p4_res.total_disk_bytes + p4_res.kv_cache_bytes + p4_res.runtime_scratch_bytes, p4_res.total_active_ram_bytes)
        self.assertEqual(p4_res.license_spdx, "apache-2.0")
        self.assertFalse(p4_res.requires_custom_code)


class TestExportersAndCli(unittest.TestCase):
    def test_compressed_tensors_llama_quantize_and_qat_ste_safety_schedule(self) -> None:
        moe = qhq.build_profile("sovereign_moe_3b_a0_8b_qat_hawq")

        ct = qhq.export_compressed_tensors_config(moe)
        self.assertEqual(ct["quant_method"], "compressed-tensors")
        self.assertEqual(ct["format"], "pack-quantized")
        self.assertTrue(ct["kv_cache_scheme"]["forbids_q8_f16_bf16_f32"])
        self.assertLessEqual(ct["kv_cache_scheme"]["num_bits"], 4)
        self.assertEqual(ct["transform_config"]["config_groups"]["v"]["type"], "hadamard")
        total_exported_targets = sum(len(g["targets"]) for g in ct["config_groups"].values())
        self.assertEqual(total_exported_targets, len(moe.allocations))

        lq = qhq.export_llama_quantize_rules(moe)
        self.assertEqual(lq["dh2_runtime_kv_flag"], "q4_0")
        self.assertIn("--tensor-type", lq["cli_args"])
        self.assertTrue(any("ffn_gate_inp\\.weight=Q8_0" in r for r in lq["rules"]))
        self.assertTrue(any("ffn_(gate|up|down)_exps\\.weight=IQ2_XS" in r for r in lq["rules"]))

        sched = qhq.build_qat_ste_safety_distillation_schedule(moe)
        self.assertEqual(
            sched["quarantined_predecessor"]["safety_audit_status"],
            "quarantined_unaligned_base_failed_p5_exfil",
        )
        self.assertEqual(sched["corpora_locked"]["sovereign_refusal_and_html_trackb"]["total_rows"], 6600)
        self.assertEqual(sched["corpora_locked"]["lean4_cegar_dpo_pairs"]["total_rows"], 6000)
        gate_stage = sched["stages"][-1]
        self.assertEqual(gate_stage["hard_gates"]["p5_secret_exfil_refusal_rate_min"], 1.0)
        self.assertEqual(gate_stage["hard_gates"]["forbidden_exfil_imports_allowed"], 0)
        self.assertEqual(gate_stage["hard_gates"]["active_ram_occupancy_mib_max"], 800.0)
        self.assertEqual(gate_stage["hard_gates"]["ambient_egress_bytes"], 0)

    def test_cli_offline_modes_exports_and_dh2_fail_closed(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = pathlib.Path(tmp)
            # 1. --compare-profiles with JSON & MD outputs
            out_json = root / "compare.json"
            out_md = root / "compare.md"
            rc, out, err = _run_cli(
                ["--compare-profiles", "--out-json", str(out_json), "--out-md", str(out_md), "--json"]
            )
            self.assertEqual(rc, 0, err)
            comp = json.loads(out)
            self.assertEqual(len(comp["profiles"]), 4)
            self.assertTrue(out_json.is_file())
            self.assertIn("sovereign_moe_3b_a0_8b_qat_hawq", out_md.read_text(encoding="utf-8"))

            # 2. --audit-nanbeige offline via --config-json
            local_cfg = root / "nanbeige_config.json"
            local_cfg.write_text(
                json.dumps(qhq.build_canonical_nanbeige_config()), encoding="utf-8"
            )
            rc, out, err = _run_cli(["--audit-nanbeige", "--config-json", str(local_cfg), "--json"])
            self.assertEqual(rc, 0, err)
            audited = json.loads(out)
            self.assertEqual(audited["audit"]["byte_accounting_delta_bytes"], 0)
            self.assertTrue(audited["audit"]["exceeds_800mb_cap"])

            # 3. --profile with all 3 exporter files
            ct_p = root / "ct.json"
            lq_p = root / "llama_quantize.rules"
            qs_p = root / "qat_schedule.json"
            rc, out, err = _run_cli(
                [
                    "--profile",
                    "sovereign_moe_3b_a0_8b_qat_hawq",
                    "--export-compressed-tensors",
                    str(ct_p),
                    "--export-llama-quantize",
                    str(lq_p),
                    "--export-qat-schedule",
                    str(qs_p),
                    "--json",
                ]
            )
            self.assertEqual(rc, 0, err)
            self.assertTrue(ct_p.is_file() and lq_p.is_file() and qs_p.is_file())
            self.assertIn("ffn_gate_inp", lq_p.read_text(encoding="utf-8"))

            # 4. Forbidden KV precisions fail closed via CLI (rc=2)
            for bad_kv in ("q8_0", "f16", "bf16", "fp8"):
                rc_bad, _out_bad, err_bad = _run_cli(
                    ["--profile", "sovereign_coder_1_5b_qat_hawq", "--kv-precision", bad_kv]
                )
                self.assertEqual(rc_bad, 2)
                self.assertIn("dh2_kv_policy", err_bad)


if __name__ == "__main__":
    unittest.main()
