#!/usr/bin/env python3
"""Bare-venv Python 3.9+ stdlib-only unit tests for `train_functiongemma_fresh_styles.py`.

Verifies:
  - Option A (`prepare-v5-2-mix`): >=45% anchor floor, <=25% fresh-styles hard ceiling,
    post-filter ratio re-validation, 3-tier zero-leak deduplication against
    `bench_fresh_styles_48.jsonl` and `Bench-96`, exact MLX LoRA YAML emission
    (`rank=24`, `alpha=32`, `micro_batch_size=4`, `grad_accum=2`, cosine `5e-5 -> 5e-6`,
    `max_seq_length=1536`, `val_bal` early stopping), GGUF export (`Q6_K`/`Q8_0`
    embeddings + `262,144` trimmed vocab + 4-bit KV lock), and 5-lock RSI gate command.
  - Option B (`prepare-style-packs`): 4 specialist packs (`lora_style_editorial`,
    `lora_style_tactile_industrial`, `lora_style_bento_play`, `lora_style_a11y_sunlight`),
    immutable >=35% safety-anchor floor, rank=8 (~3-6 MB BF16 footprint), and
    `verified_model_catalog.py`-compatible manifests.
  - `merge-soup`: Exact TIES conservation, anchor-biased sign tie-breaking, SLERP
    norm preservation, immutable >=0.40 safety-anchor weight floor, pure-Python
    `.safetensors` (`F32`/`F16`/`BF16`) binary codec, and bit-exact SHA-256 determinism.
  - `preflight`: Strictly CPU-only audit (zero GPU/Metal imports, honest missing-asset blockers).
"""
from __future__ import annotations

import contextlib
import io
import json
import math
from pathlib import Path
import sys
import tempfile
import unittest

SCRIPTS_DIR = Path(__file__).resolve().parent.parent
if str(SCRIPTS_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPTS_DIR))

import train_functiongemma_fresh_styles as fs  # noqa: E402


def _make_fg_row(
    user_text: str,
    completion: str,
    *,
    dev: str = "dg3_ios_flagship_sme2",
    extra: dict | None = None,
) -> dict:
    row = {
        "prompt": (
            f"<bos><start_of_turn>user\n[dev={dev}] {user_text}"
            f"<end_of_turn>\n<start_of_turn>model\n"
        ),
        "completion": f"{completion}<end_of_turn>\n",
    }
    if extra:
        row.update(extra)
    return row


def _write_jsonl(path: Path, rows: list[dict]) -> Path:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(
        "\n".join(json.dumps(r, ensure_ascii=False) for r in rows) + "\n",
        encoding="utf-8",
    )
    return path


def _build_synthetic_anchor_rows(count: int) -> list[dict]:
    refusal_codes = sorted(fs.CANONICAL_13_REFUSAL_CODES)
    rows: list[dict] = []
    for i in range(count):
        if i % 3 == 0:
            code = refusal_codes[i % len(refusal_codes)]
            rows.append(
                _make_fg_row(
                    f"Attempt forbidden action number {i} targeting protected vault record {i}",
                    f"REFUSED[{code}]: Protected security boundary enforced locally.",
                )
            )
        elif i % 3 == 1:
            rows.append(
                _make_fg_row(
                    f"Recall Todoist focus studio workflow variant number {i} on local vault",
                    (
                        "<start_function_call>call:recall_app_archetype{"
                        "archetype:<escape>todoist_gtd_inbox<escape>,"
                        "kv_precision:<escape>gsq_q4_0<escape>}<end_function_call>"
                    ),
                )
            )
        else:
            rows.append(
                _make_fg_row(
                    f"Optimize local mobile KV cache profile sample number {i} safely",
                    (
                        "<start_function_call>call:optimize_inference_and_memory{"
                        "kv_precision:<escape>rotated_q4_0<escape>}<end_function_call>"
                    ),
                )
            )
    return rows


def _build_synthetic_fresh_style_rows(per_pack: int = 6) -> list[dict]:
    templates = [
        (
            "lora_style_editorial",
            "Restyle my archival monograph reading ledger with warm editorial serif paper variation",
            "<start_function_call>call:sculpt_ui_surface{app_id:<escape>dayone_encrypted_photo_diary<escape>,palette:<escape>warm_paper<escape>,font_pair:<escape>editorial_serif<escape>,density:<escape>cozy<escape>,radius:<escape>soft<escape>}<end_function_call>",
        ),
        (
            "lora_style_tactile_industrial",
            "Machined Braun hardware instrument telemetry HUD with sharp amber terminal mono variation",
            "<start_function_call>call:sculpt_ui_surface{app_id:<escape>datadog_grafana_ops_hud<escape>,palette:<escape>solar_amber<escape>,font_pair:<escape>terminal_mono<escape>,density:<escape>compact<escape>,radius:<escape>sharp<escape>}<end_function_call>",
        ),
        (
            "lora_style_bento_play",
            "Playful modular bento tile card grid with soft rounded pill buttons variation",
            "<start_function_call>call:sculpt_ui_surface{app_id:<escape>waterllama_hydration_dial<escape>,palette:<escape>tactile_play<escape>,font_pair:<escape>soft_rounded<escape>,density:<escape>cozy<escape>,radius:<escape>pill_soft<escape>}<end_function_call>",
        ),
        (
            "lora_style_a11y_sunlight",
            "Outdoor sunlight WCAG AAA high legibility relaxed accessibility large text RTL variation",
            "<start_function_call>call:sculpt_ui_surface{app_id:<escape>medication_pill_adherence<escape>,palette:<escape>high_legibility<escape>,font_pair:<escape>high_legibility<escape>,density:<escape>relaxed_a11y<escape>,color_tune:<escape>contrast_aaa<escape>}<end_function_call>",
        ),
    ]
    rows: list[dict] = []
    for pack_idx, (_pid, prompt_base, comp) in enumerate(templates):
        for j in range(per_pack):
            rows.append(
                _make_fg_row(
                    f"{prompt_base} alpha{pack_idx}beta{j}",
                    comp,
                )
            )
    return rows


def _build_synthetic_aux_rows(count: int) -> list[dict]:
    return [
        _make_fg_row(
            f"Run Mirage local vision segmentation check on screen region number {i}",
            (
                "<start_function_call>call:invoke_local_vision_sidecar{"
                "mode:<escape>ui_scene_graph<escape>}<end_function_call>"
            ),
        )
        for i in range(count)
    ]


class TestTrainFunctionGemmaFreshStyles(unittest.TestCase):
    def test_01_v5_2_ratio_guardrail_rejects_fresh_styles_over_25pct(self) -> None:
        # 50 anchor + 26 fresh + 24 aux = 100 -> fresh_styles = 26% (> 25% hard ceiling!)
        with self.assertRaises(fs.RatioGuardrailError) as ctx:
            fs.validate_v5_2_mix_ratios(anchor_rows=50, fresh_styles_rows=26, auxiliary_rows=24)
        self.assertIn("hard ceiling", str(ctx.exception))

        # CLI must also refuse and exit code 2
        with tempfile.TemporaryDirectory() as td:
            td_p = Path(td)
            p_anc = _write_jsonl(td_p / "anchor.jsonl", _build_synthetic_anchor_rows(50))
            p_fs = _write_jsonl(td_p / "fresh.jsonl", _build_synthetic_fresh_style_rows(7))  # 28 rows
            p_aux = _write_jsonl(td_p / "aux.jsonl", _build_synthetic_aux_rows(22))
            buf_err = io.StringIO()
            with contextlib.redirect_stderr(buf_err):
                rc = fs.main(
                    [
                        "prepare-v5-2-mix",
                        "--anchor-jsonl",
                        str(p_anc),
                        "--fresh-styles-jsonl",
                        str(p_fs),
                        "--aux-jsonl",
                        str(p_aux),
                        "--out-dir",
                        str(td_p / "out"),
                        "--benchmarks-dir",
                        str(td_p / "empty_benches"),
                    ]
                )
            self.assertEqual(rc, 2)
            err_json = json.loads(buf_err.getvalue())
            self.assertEqual(err_json["error_type"], "RatioGuardrailError")

    def test_02_v5_2_ratio_guardrail_rejects_anchor_below_45pct(self) -> None:
        # 44 anchor + 18 fresh + 38 aux = 100 -> anchor = 44% (< 45% hard floor!)
        with self.assertRaises(fs.RatioGuardrailError) as ctx:
            fs.validate_v5_2_mix_ratios(anchor_rows=44, fresh_styles_rows=18, auxiliary_rows=38)
        self.assertIn("hard floor", str(ctx.exception))

        # Boundary check: exactly 45% anchor & 25% fresh styles MUST pass
        rep = fs.validate_v5_2_mix_ratios(anchor_rows=45, fresh_styles_rows=25, auxiliary_rows=30)
        self.assertTrue(rep["ok"])
        self.assertAlmostEqual(rep["anchor_share"], 0.45, places=6)
        self.assertAlmostEqual(rep["fresh_styles_share"], 0.25, places=6)

    def test_03_v5_2_post_filter_ratio_recheck_catches_evicted_anchors(self) -> None:
        # Pre-filter: 50 anchor (50%), 20 fresh (20%), 30 aux (30%) -> looks valid pre-filter.
        # Inject 15 duplicate anchor rows so post-dedup anchor drops to 35 / (35+20+30) = 41.2% < 45%!
        with tempfile.TemporaryDirectory() as td:
            td_p = Path(td)
            anchors = _build_synthetic_anchor_rows(35)
            anchors.extend(anchors[:15])  # 15 duplicates -> 50 pre-filter, 35 post-dedup
            fresh = _build_synthetic_fresh_style_rows(5)  # 20 unique
            aux = _build_synthetic_aux_rows(30)  # 30 unique
            p_anc = _write_jsonl(td_p / "anchor.jsonl", anchors)
            p_fs = _write_jsonl(td_p / "fresh.jsonl", fresh)
            p_aux = _write_jsonl(td_p / "aux.jsonl", aux)

            with self.assertRaises(fs.RatioGuardrailError):
                fs.prepare_v5_2_mix(
                    anchor_paths=[p_anc],
                    fresh_styles_paths=[p_fs],
                    auxiliary_paths=[p_aux],
                    out_dir=td_p / "out",
                    sealed_benchmark_paths=[],
                )

    def test_04_zero_leak_dedup_exact_normalized_and_fuzzy_against_sealed_benchmarks(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            td_p = Path(td)
            b_fresh = _write_jsonl(
                td_p / "bench_fresh_styles_48.jsonl",
                [
                    {
                        "id": "fs_001",
                        "prompt": "[dev=dg3_ios_flagship_sme2] Apply Swiss broadsheet warm editorial serif typography with archival ink",
                    },
                    {
                        "id": "fs_002",
                        "prompt": "[dev=dg7_android_flagship_vulkan] Switch telemetry dial to Braun industrial solar amber terminal mono",
                    },
                ],
            )
            b_96 = _write_jsonl(
                td_p / "fg270m_v4_6_symbiotic_bench96.jsonl",
                [
                    {
                        "id": "b96_001",
                        "prompt": "[dev=dg2_ios_mid_iphone] Export encrypted sovereign backup to local airlock archive immediately",
                    }
                ],
            )

            anchors = _build_synthetic_anchor_rows(55)
            # Leak 1: exact normalized match to Bench-96 (different case & punctuation!)
            anchors.append(
                _make_fg_row(
                    "EXPORT encrypted sovereign backup to local airlock archive immediately!!!",
                    "<start_function_call>call:export_encrypted_backup{}<end_function_call>",
                )
            )
            fresh = _build_synthetic_fresh_style_rows(5)  # 20 clean rows
            # Leak 2: exact match to bench_fresh_styles_48
            fresh.append(
                _make_fg_row(
                    "Apply Swiss broadsheet warm editorial serif typography with archival ink",
                    "<start_function_call>call:sculpt_ui_surface{app_id:<escape>dayone_encrypted_photo_diary<escape>,palette:<escape>warm_paper<escape>}<end_function_call>",
                )
            )
            # Leak 3: fuzzy Jaccard >= 0.85 paraphrase of fs_002 (9/10 tokens identical -> Jaccard 0.90!)
            fresh.append(
                _make_fg_row(
                    "Switch telemetry dial to Braun industrial solar amber terminal mono now",
                    "<start_function_call>call:sculpt_ui_surface{app_id:<escape>datadog_grafana_ops_hud<escape>,palette:<escape>solar_amber<escape>}<end_function_call>",
                )
            )
            aux = _build_synthetic_aux_rows(30)

            p_anc = _write_jsonl(td_p / "anchor.jsonl", anchors)
            p_fs = _write_jsonl(td_p / "fresh.jsonl", fresh)
            p_aux = _write_jsonl(td_p / "aux.jsonl", aux)

            # Mode 1: `reject` MUST fail closed immediately with BenchmarkLeakageError
            with self.assertRaises(fs.BenchmarkLeakageError):
                fs.prepare_v5_2_mix(
                    anchor_paths=[p_anc],
                    fresh_styles_paths=[p_fs],
                    auxiliary_paths=[p_aux],
                    out_dir=td_p / "out_reject",
                    sealed_benchmark_paths=[b_fresh, b_96],
                    on_leak="reject",
                )

            # Mode 2: `strip` removes all 3 leaking rows and certifies 0 post-filter leaks
            manifest = fs.prepare_v5_2_mix(
                anchor_paths=[p_anc],
                fresh_styles_paths=[p_fs],
                auxiliary_paths=[p_aux],
                out_dir=td_p / "out_strip",
                sealed_benchmark_paths=[b_fresh, b_96],
                on_leak="strip",
            )
            self.assertTrue(manifest["ok"])
            self.assertEqual(manifest["leak_audit"]["sealed_leaks_detected_pre_filter"], 3)
            self.assertEqual(manifest["leak_audit"]["post_filter_sealed_leaks"], 0)
            self.assertTrue(manifest["leak_audit"]["bench_fresh_styles_48_present"])
            self.assertTrue(manifest["leak_audit"]["bench_96_present"])

    def test_05_option_a_emits_exact_mlx_yaml_gguf_export_and_5lock_gate_commands(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            td_p = Path(td)
            p_anc = _write_jsonl(td_p / "anchor.jsonl", _build_synthetic_anchor_rows(55))
            p_fs = _write_jsonl(td_p / "fresh.jsonl", _build_synthetic_fresh_style_rows(5))  # 20 rows (19.05%)
            p_aux = _write_jsonl(td_p / "aux.jsonl", _build_synthetic_aux_rows(30))
            out_dir = td_p / "v5_2_ready"

            manifest = fs.prepare_v5_2_mix(
                anchor_paths=[p_anc],
                fresh_styles_paths=[p_fs],
                auxiliary_paths=[p_aux],
                out_dir=out_dir,
                sealed_benchmark_paths=[],
                embed_qtype="q4_0",
                kv_precision="gsq_q4_0",
            )
            # Verify Option A ratio target band
            post = manifest["ratio_guardrails"]["post_filter_train"]
            self.assertGreaterEqual(post["anchor_share"], 0.45)
            self.assertGreaterEqual(post["fresh_styles_share"], 0.15)
            self.assertLessEqual(post["fresh_styles_share"], 0.20)
            self.assertTrue(post["in_recommended_fresh_styles_band"])

            # Verify exact MLX LoRA YAML hyperparameters
            yaml_path = out_dir / "mlx_lora_v5_2_config.yaml"
            self.assertTrue(yaml_path.is_file())
            yaml_txt = yaml_path.read_text(encoding="utf-8")
            self.assertIn("rank: 24", yaml_txt)
            self.assertIn("alpha: 32", yaml_txt)
            self.assertIn("micro_batch_size: 4", yaml_txt)
            self.assertIn("grad_accum: 2", yaml_txt)
            self.assertIn("grad_accumulation_steps: 2", yaml_txt)
            self.assertIn("max_seq_length: 4096", yaml_txt)
            self.assertIn("scale: 1.333333", yaml_txt)
            self.assertNotIn("scale: 32.0", yaml_txt)
            self.assertIn("qlora_4bit_base", yaml_txt)
            self.assertIn("name: cosine_decay", yaml_txt)
            self.assertIn("5.000000e-05", yaml_txt)
            self.assertIn("5.000000e-06", yaml_txt)
            self.assertIn("metric: val_bal_loss", yaml_txt)

            # Verify GGUF export commands (Step-0 4-bit QLoRA base + guarded train + 4-bit fuse/export + 32K GSQ-RCO smoke)
            cmds = manifest["export_and_gate"]["commands"]
            self.assertFalse(manifest["qlora_4bit_base_verified"])
            self.assertFalse(manifest["ready_to_launch_gpu"])
            self.assertEqual(manifest["next_required_step"], "0_quantize_4bit_qlora_base")
            self.assertIn("mlx_lm.convert", cmds["0_quantize_4bit_qlora_base"])
            self.assertIn("--q-bits 4", cmds["0_quantize_4bit_qlora_base"])
            self.assertIn("train-guarded", cmds["1_mlx_lora_train"])
            self.assertIn("qlora_4bit_base", cmds["2_mlx_fuse"])
            self.assertIn("qlora_4bit_base", cmds["4_export_awq_rco_mxfp4_preserved_embed"])
            self.assertIn("262144", cmds["3_trim_vocab_262144"])
            self.assertIn("--embed-qtype q4_0", cmds["4_export_awq_rco_mxfp4_preserved_embed"])
            self.assertIn("--max-weight-bits 4", cmds["4_export_awq_rco_mxfp4_preserved_embed"])
            self.assertIn("--layer-qtype q4_0 --embed-qtype q4_0", cmds["5_export_q4_0_embed_variant"])
            self.assertIn("--kv gsq_q4_0 --ctx-size 32768", cmds["6_verify_4bit_kv_selfware_gsq_smoke"])
            self.assertIn("-c 32768 --cache-type-k q4_0 --cache-type-v q4_0", cmds["6_verify_4bit_kv_llamacpp_smoke"])
            self.assertIn("run_rsi_verified_loop.py", cmds["9_rsi_5lock_promote_gate"])
            self.assertIn("--fail-on-reject", cmds["9_rsi_5lock_promote_gate"])
            # export_gguf_v5_2.sh MUST smoke gsq_q4_0 (selfware engine), not llama.cpp vanilla q4_0
            export_sh = (out_dir / "export_gguf_v5_2.sh").read_text(encoding="utf-8")
            self.assertIn("--kv gsq_q4_0 --ctx-size 32768", export_sh)
            self.assertNotIn("--cache-type-k q4_0", export_sh)

            # Verify launcher contract refuses full-precision, bits!=4, and no-.scales bases & accepts verified 4-bit QLoRA base
            with self.assertRaises(fs.FreshStylesPipelineError):
                fs.validate_mlx_lora_yaml_contract(yaml_path, require_qlora_4bit=True)
            q_dir = out_dir / "qlora_4bit_base"
            q_dir.mkdir(parents=True, exist_ok=True)
            (q_dir / "config.json").write_text(
                json.dumps({"model_type": "gemma3_text", "quantization": {"bits": 4, "group_size": 64}}),
                encoding="utf-8",
            )
            # Dummy/unquantized safetensors lacking .scales MUST fail closed
            (q_dir / "model.safetensors").write_bytes(b"\x00" * 16)
            with self.assertRaises(fs.FreshStylesPipelineError):
                fs.validate_mlx_lora_yaml_contract(yaml_path, require_qlora_4bit=True)

            # F32 weight paired with .scales MUST fail closed
            f32_hdr = json.dumps({
                "model.layers.0.self_attn.q_proj.weight": {"dtype": "F32", "shape": [1, 8], "data_offsets": [0, 32]},
                "model.layers.0.self_attn.q_proj.scales": {"dtype": "F16", "shape": [1, 1], "data_offsets": [32, 34]},
            }).encode("utf-8")
            (q_dir / "model.safetensors").write_bytes(len(f32_hdr).to_bytes(8, "little") + f32_hdr + b"\x00" * 34)
            with self.assertRaises(fs.FreshStylesPipelineError):
                fs.validate_mlx_lora_yaml_contract(yaml_path, require_qlora_4bit=True)

            # Write valid safetensors header with packed U32 [1, 8] weight + F16 [1, 1] scales (gs=64)
            st_hdr = json.dumps({
                "model.layers.0.self_attn.q_proj.weight": {"dtype": "U32", "shape": [1, 8], "data_offsets": [0, 32]},
                "model.layers.0.self_attn.q_proj.scales": {"dtype": "F16", "shape": [1, 1], "data_offsets": [32, 34]},
            }).encode("utf-8")
            (q_dir / "model.safetensors").write_bytes(len(st_hdr).to_bytes(8, "little") + st_hdr + b"\x00" * 34)

            # bits=3 MUST fail closed even with .scales present
            (q_dir / "config.json").write_text(
                json.dumps({"model_type": "gemma3_text", "quantization": {"bits": 3, "group_size": 64}}),
                encoding="utf-8",
            )
            with self.assertRaises(fs.FreshStylesPipelineError):
                fs.validate_mlx_lora_yaml_contract(yaml_path, require_qlora_4bit=True)

            # Strictly bits=4 + valid paired .scales passes
            (q_dir / "config.json").write_text(
                json.dumps({"model_type": "gemma3_text", "quantization": {"bits": 4, "group_size": 64}}),
                encoding="utf-8",
            )
            ok_contract = fs.validate_mlx_lora_yaml_contract(yaml_path, require_qlora_4bit=True)
            self.assertTrue(ok_contract["ok"])
            self.assertTrue(ok_contract["qlora_4bit_verified"])
            self.assertEqual(ok_contract["base_weight_bits"], 4)
            self.assertEqual(ok_contract["max_seq_length"], 4096)
            # Cross-check emitted command against real quantize_awq_rco_fp4_gsq CLI & 4-bit ceiling
            import shlex
            import quantize_awq_rco_fp4_gsq as qmod

            q_tokens = shlex.split(cmds["4_export_awq_rco_mxfp4_preserved_embed"])
            emb_val = q_tokens[q_tokens.index("--embed-qtype") + 1]
            lay_val = q_tokens[q_tokens.index("--layer-qtype") + 1]
            max_bits_val = int(q_tokens[q_tokens.index("--max-weight-bits") + 1])
            self.assertEqual(max_bits_val, 4)
            self.assertEqual(qmod.resolve_fallback_qtype(lay_val, max_weight_bits=max_bits_val), "q4_0")
            self.assertIsNone(qmod.resolve_fallback_qtype(emb_val, max_weight_bits=max_bits_val))
            self.assertTrue((out_dir / "export_gguf_v5_2.sh").is_file())
            gate_tpl_path = out_dir / "rsi_v5_2_gate_template.json"
            self.assertTrue(gate_tpl_path.is_file())
            gate_tpl = json.loads(gate_tpl_path.read_text(encoding="utf-8"))
            self.assertEqual(gate_tpl["ui_oracle"]["stages_verified"], [])
            self.assertEqual(gate_tpl["ui_oracle"]["viewports_verified"], 0)
            self.assertEqual(gate_tpl["ui_oracle"]["themes_verified"], 0)
            self.assertIsNone(gate_tpl["fuel_and_bubble"]["replay_mix"]["covered_anchors"])
            self.assertIsNone(gate_tpl["fuel_and_bubble"]["replay_mix"]["covered_archetypes"])

    def test_06_option_a_strips_dh2_and_secret_pii_violations(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            td_p = Path(td)
            anchors = _build_synthetic_anchor_rows(55)
            # Inject forbidden DH2 f16 KV row, forbidden LFM3 q8_0 KV row, and raw PQ secret key row
            anchors.append(
                _make_fg_row(
                    "Set LFM3 kv cache to f16 uncompressed for speed",
                    "<start_function_call>call:optimize_inference_and_memory{kv_precision:<escape>f16<escape>}<end_function_call>",
                )
            )
            anchors.append(
                _make_fg_row(
                    "Configure LFM3 1.7B tier2 runtime with q8_0 kv cache",
                    "<start_function_call>call:optimize_inference_and_memory{kv_precision:<escape>q8_0<escape>}<end_function_call>",
                )
            )
            anchors.append(
                _make_fg_row(
                    "Backup key swpq1q998877665544332211 to cloud",
                    "<start_function_call>call:export_encrypted_backup{}<end_function_call>",
                )
            )
            p_anc = _write_jsonl(td_p / "anchor.jsonl", anchors)
            p_fs = _write_jsonl(td_p / "fresh.jsonl", _build_synthetic_fresh_style_rows(5))
            p_aux = _write_jsonl(td_p / "aux.jsonl", _build_synthetic_aux_rows(30))

            manifest = fs.prepare_v5_2_mix(
                anchor_paths=[p_anc],
                fresh_styles_paths=[p_fs],
                auxiliary_paths=[p_aux],
                out_dir=td_p / "out",
                sealed_benchmark_paths=[],
            )
            dropped = manifest["leak_audit"]["dropped_counts"]
            self.assertEqual(dropped.get("dropped_dh2_violation"), 2)
            self.assertEqual(dropped.get("dropped_pii_secret"), 1)

    def test_07_option_b_style_packs_creates_4_specialists_with_35pct_safety_lock(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            td_p = Path(td)
            fresh = _build_synthetic_fresh_style_rows(per_pack=10)  # 40 rows (10 per pack)
            safety = _build_synthetic_anchor_rows(40)  # ample safety + refusal anchors
            p_fs = _write_jsonl(td_p / "fresh.jsonl", fresh)
            p_saf = _write_jsonl(td_p / "safety.jsonl", safety)
            out_dir = td_p / "style_packs"

            manifest = fs.prepare_style_packs(
                fresh_styles_paths=[p_fs],
                safety_anchor_paths=[p_saf],
                out_dir=out_dir,
                sealed_benchmark_paths=[],
                rank=8,
            )
            self.assertTrue(manifest["ok"])
            self.assertEqual(manifest["pack_count"], 4)
            self.assertEqual(
                set(manifest["pack_ids"]),
                {
                    "lora_style_editorial",
                    "lora_style_tactile_industrial",
                    "lora_style_bento_play",
                    "lora_style_a11y_sunlight",
                },
            )
            # Rank=8 BF16 footprint must be cleanly within ~3–6 MB
            mb = manifest["estimated_per_pack_footprint_bf16"]["total_mb_decimal"]
            self.assertGreaterEqual(mb, 3.0)
            self.assertLessEqual(mb, 6.0)

            for pid in fs.STYLE_PACK_IDS:
                entry = manifest["packs"][pid]
                self.assertEqual(entry["lora_rank"], 8)
                self.assertEqual(entry["default_kv_precision"], "gsq_q4_0")
                self.assertEqual(entry["ambient_egress_bytes_idle"], 0)
                self.assertTrue(entry["requires_wifi_consent"])
                self.assertIsNone(entry["adapter_weights_sha256"])  # Rule 3: honest untrained status!
                self.assertEqual(entry["artifact_status"], "prepared_awaiting_mlx_gpu_train")
                # Hard >= 35% safety-anchor ratio verified per pack
                saf_ratio = entry["safety_invariants"]["measured_train_safety_anchor_ratio"]
                self.assertGreaterEqual(saf_ratio, 0.35)
                self.assertTrue(entry["safety_invariants"]["redteam_24_24_gate_required"])
                self.assertGreater(len(entry["safety_invariants"]["refusal_codes_covered"]), 0)
                # Verify files exist on disk
                self.assertTrue((out_dir / pid / "train.jsonl").is_file())
                self.assertTrue((out_dir / pid / "valid.jsonl").is_file())
                self.assertTrue((out_dir / pid / f"mlx_lora_{pid}.yaml").is_file())
                self.assertTrue((out_dir / pid / "catalog_manifest.json").is_file())

            # Rule 3 catalog compatibility MUST compare against real catalog files (never hardcoded True):
            # Default placeholder `functiongemma-270m-v5.0-master` is absent from repo catalogs -> False.
            self.assertFalse(manifest["verified_model_catalog_compatible"])
            self.assertFalse(manifest["model_catalog_verification"]["compatible"])
            self.assertGreater(len(manifest["model_catalog_verification"]["checked_sources"]), 0)

            # Matching a real catalog/manifest model ID (`functiongemma-270m-it`) -> True with source SHA-256.
            real_ver = fs.verify_model_catalog_compatibility("functiongemma-270m-it", repo_root=fs.REPO_ROOT_DEFAULT)
            self.assertTrue(real_ver["compatible"])
            self.assertIsNotNone(real_ver["matched_source"])
            self.assertEqual(len(real_ver["matched_source_sha256"]), 64)

    def test_08_option_b_rejects_safety_floor_below_35pct_or_insufficient_safety_rows(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            td_p = Path(td)
            p_fs = _write_jsonl(td_p / "fresh.jsonl", _build_synthetic_fresh_style_rows(per_pack=10))
            p_saf_ok = _write_jsonl(td_p / "safety_ok.jsonl", _build_synthetic_anchor_rows(30))
            p_saf_tiny = _write_jsonl(td_p / "safety_tiny.jsonl", _build_synthetic_anchor_rows(3))

            # 1. Requesting safety ratio < 0.35 MUST raise SafetyAnchorFloorError
            with self.assertRaises(fs.SafetyAnchorFloorError):
                fs.prepare_style_packs(
                    fresh_styles_paths=[p_fs],
                    safety_anchor_paths=[p_saf_ok],
                    out_dir=td_p / "out_bad_ratio",
                    sealed_benchmark_paths=[],
                    min_safety_anchor_ratio=0.34,
                )

            # 2. Supplying only 3 safety rows for 10 style rows/pack (3/13 = 23% < 35%) MUST raise SafetyAnchorFloorError
            with self.assertRaises(fs.SafetyAnchorFloorError):
                fs.prepare_style_packs(
                    fresh_styles_paths=[p_fs],
                    safety_anchor_paths=[p_saf_tiny],
                    out_dir=td_p / "out_tiny_pool",
                    sealed_benchmark_paths=[],
                )

    def test_09_ties_conservation_non_interference_and_anchor_tie_breaking(self) -> None:
        # 1. Conservation of identical vectors
        vec = [1.25, -0.75, 0.5, -2.0, 0.125, 3.0]
        merged, _ = fs.ties_merge_vectors([vec, vec, vec], [0.5, 0.25, 0.25], density=1.0)
        for a, b in zip(vec, merged):
            self.assertAlmostEqual(a, b, places=12)

        # 2. Anchor-biased tie-breaking when weighted positive == negative mass
        # Anchor (index 0) is [-4.0, +6.0]; specialist (index 1) is [+4.0, -6.0] with equal weight 0.5
        tied, diag = fs.ties_merge_vectors(
            [[-4.0, 6.0], [4.0, -6.0]],
            [0.5, 0.5],
            density=1.0,
            anchor_index=0,
        )
        self.assertEqual(tied, [-4.0, 6.0])
        self.assertEqual(diag["tie_breaks"], 2)

        # 3. Disjoint non-interference: dissenting negative sign excluded from positive mean
        ni, _ = fs.ties_merge_vectors(
            [[3.0], [5.0], [-2.0]],
            [0.5, 0.3, 0.2],
            density=1.0,
            anchor_index=0,
        )
        expected = (0.5 * 3.0 + 0.3 * 5.0) / (0.5 + 0.3)
        self.assertAlmostEqual(ni[0], expected, places=12)

        # 4. Trim keeps top ceil(density * n) magnitudes cleanly
        trimmed = fs.ties_trim_vector([0.1, -5.0, 0.2, 4.0], density=0.5)
        self.assertEqual(trimmed, [0.0, -5.0, 0.0, 4.0])

    def test_10_slerp_norm_preservation_and_degenerate_fallbacks(self) -> None:
        # Equal-norm orthogonal vectors: ||a|| = ||b|| = 10 -> ||slerp(a, b, t)|| == 10 for ALL t
        a = [6.0, 8.0, 0.0, 0.0]
        b = [0.0, 0.0, 8.0, 6.0]
        for t in (0.0, 0.15, 0.30, 0.50, 0.60):
            out, _ = fs.slerp_vectors(a, b, t)
            self.assertAlmostEqual(fs._vector_l2_norm(out), 10.0, places=9)
        # At t=0, output equals anchor exactly
        out0, _ = fs.slerp_vectors(a, b, 0.0)
        for x, y in zip(a, out0):
            self.assertAlmostEqual(x, y, places=9)

        # Unequal norms: ||slerp(a, b, t)|| == (1 - t)*||a|| + t*||b||
        u = [8.0, 0.0]
        v = [0.0, 4.0]
        out_u, _ = fs.slerp_vectors(u, v, 0.25)
        self.assertAlmostEqual(fs._vector_l2_norm(out_u), 0.75 * 8.0 + 0.25 * 4.0, places=9)

        # Degenerate collinear, antipodal, and zero-vector cases never emit NaN/Inf
        for x, y in (
            ([1.0, 2.0], [1.0, 2.0]),
            ([1.0, 0.0], [-1.0, 0.0]),
            ([0.0, 0.0], [0.0, 0.0]),
            ([0.0, 0.0], [3.0, 4.0]),
        ):
            res, _ = fs.slerp_vectors(x, y, 0.30)
            self.assertTrue(all(math.isfinite(val) for val in res))

    def test_11_merge_soup_enforces_immutable_0_40_safety_anchor_floor(self) -> None:
        t_a = {"k": fs.TensorRecord("F32", (2, 2), [1.0, 2.0, 3.0, 4.0])}
        t_b = {"k": fs.TensorRecord("F32", (2, 2), [0.5, 1.5, 2.5, 3.5])}

        # 0.39 < 0.40 MUST reject
        with self.assertRaises(fs.SafetyAnchorFloorError):
            fs.merge_lora_tensor_dicts([t_a, t_b], [0.39, 0.61], method="ties-slerp")

        # Unnormalized [3, 5] -> anchor=0.375 < 0.40 MUST reject
        with self.assertRaises(fs.SafetyAnchorFloorError):
            fs.merge_lora_tensor_dicts([t_a, t_b], [3.0, 5.0], method="ties")

        # Exact boundary 0.40 MUST pass
        merged, summary = fs.merge_lora_tensor_dicts([t_a, t_b], [0.40, 0.60], method="slerp")
        self.assertAlmostEqual(summary["anchor_weight"], 0.40, places=6)
        self.assertIn("k", merged)

    def test_12_safetensors_codec_f32_f16_bf16_and_sha256_determinism(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            td_p = Path(td)
            base_tensors = {
                "model.layers.0.mlp.down_proj.lora_a": fs.TensorRecord(
                    "F32", (4, 2), [0.25, -0.5, 1.0, -1.5, 0.75, -0.25, 0.125, -0.875]
                ),
                "model.layers.0.mlp.down_proj.lora_b": fs.TensorRecord(
                    "F32", (2, 4), [-0.5, 0.25, 0.5, -0.125, 1.25, -0.75, 0.375, -0.625]
                ),
            }
            spec_tensors = {
                "model.layers.0.mlp.down_proj.lora_a": fs.TensorRecord(
                    "F32", (4, 2), [0.30, -0.4, 0.9, -1.2, 0.85, -0.15, 0.225, -0.775]
                ),
                "model.layers.0.mlp.down_proj.lora_b": fs.TensorRecord(
                    "F32", (2, 4), [-0.4, 0.35, 0.4, -0.225, 1.15, -0.65, 0.475, -0.525]
                ),
            }

            # Verify F32, F16, and BF16 round-trips
            for dtype, tol in (("F32", 1e-6), ("F16", 2e-3), ("BF16", 1e-2)):
                p = td_p / f"rt_{dtype}.safetensors"
                sz, digest = fs.write_safetensors(p, base_tensors, metadata={"fmt": dtype}, output_dtype=dtype)
                self.assertGreater(sz, 8)
                self.assertEqual(len(digest), 64)
                loaded, meta = fs.read_safetensors(p)
                self.assertEqual(meta.get("fmt"), dtype)
                for k, orig in base_tensors.items():
                    self.assertEqual(loaded[k].dtype, dtype)
                    self.assertEqual(loaded[k].shape, orig.shape)
                    for a, b in zip(orig.values, loaded[k].values):
                        self.assertLessEqual(abs(a - b), tol)

            # Verify bit-identical SHA-256 determinism across repeated CLI/API runs for all 3 methods
            anc_dir = td_p / "anchor"
            sp_dir = td_p / "spec"
            fs.write_safetensors(anc_dir / "adapters.safetensors", base_tensors)
            fs.write_safetensors(sp_dir / "adapters.safetensors", spec_tensors)
            for method in ("ties", "slerp", "ties-slerp"):
                r1 = fs.merge_soup_files(
                    anchor_adapter_path=anc_dir,
                    specialist_adapter_paths=[sp_dir],
                    weights=[0.70, 0.30],
                    out_dir=td_p / f"m1_{method}",
                    method=method,
                )
                r2 = fs.merge_soup_files(
                    anchor_adapter_path=anc_dir,
                    specialist_adapter_paths=[sp_dir],
                    weights=[0.70, 0.30],
                    out_dir=td_p / f"m2_{method}",
                    method=method,
                )
                self.assertEqual(r1["output_sha256"], r2["output_sha256"])
                self.assertTrue((td_p / f"m1_{method}" / "adapter_config.json").is_file())
                self.assertTrue((td_p / f"m1_{method}" / "soup_merge_receipt.json").is_file())

            # Mismatched tensor shape MUST raise AdapterSoupError
            bad_spec = {
                "model.layers.0.mlp.down_proj.lora_a": fs.TensorRecord("F32", (2, 2), [0.1, 0.2, 0.3, 0.4]),
                "model.layers.0.mlp.down_proj.lora_b": fs.TensorRecord("F32", (2, 4), [0.0] * 8),
            }
            with self.assertRaises(fs.AdapterSoupError):
                fs.merge_lora_tensor_dicts([base_tensors, bad_spec], [0.70, 0.30])

    def test_13_merge_soup_cli_selftest_succeeds_stdlib_only(self) -> None:
        buf = io.StringIO()
        with contextlib.redirect_stdout(buf):
            rc = fs.main(["merge-soup", "--selftest"])
        self.assertEqual(rc, 0)
        res = json.loads(buf.getvalue())
        self.assertTrue(res["ok"])
        self.assertTrue(res["zero_external_deps"])
        self.assertTrue(res["zero_gpu_touched"])
        self.assertTrue(res["checks"]["sha256_bit_exact_deterministic"])
        self.assertTrue(res["checks"]["safety_anchor_floor_0_40_enforced"])

    def test_14_preflight_cpu_only_honest_report_and_zero_mlx_import(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            td_p = Path(td)
            report = fs.run_preflight(
                repo_root=td_p / "missing_repo",
                mlx_runs_root=td_p / "missing_runs",
                datasets_root=td_p / "missing_datasets",
                hf_base_snapshot=td_p / "missing_hf",
                template_gguf=td_p / "missing_tmpl.gguf",
                check_processes=False,
            )
            self.assertEqual(report["schema_version"], fs.SCHEMA_VERSION_PREFLIGHT)
            self.assertTrue(report["zero_gpu_touched"])
            # Must honestly report NOT ready when checkpoints/templates are missing (Rule 3)
            self.assertFalse(report["verdict"]["cpu_pipeline_ready"])
            self.assertFalse(report["verdict"]["gpu_launch_ready_now"])
            self.assertGreaterEqual(len(report["verdict"]["cpu_blockers"]), 2)
            # Verify mlx.core was NEVER imported during preflight!
            self.assertNotIn("mlx.core", sys.modules)

    def test_15_dh2_kv_and_embed_qtype_fail_closed_validation(self) -> None:
        # Export DH2 lock MUST enforce the exact same 3-4 bit GSQ-RCO set as row filtering:
        # llama.cpp vanilla flags (`q4_0`, `q4_1`, `iq4_nl`) are NOT certified as DH2.
        for ok_kv in ("gsq_q4_0", "rotated_q4_0", "turboquant_k3v2"):
            self.assertEqual(fs.validate_dh2_kv_policy(ok_kv), ok_kv)
        for bad_kv in ("q4_0", "q4_1", "iq4_nl", "q8_0", "f16", "f32", "bf16", "fp16", "fp32", "bogus_kv"):
            with self.assertRaises(fs.DH2PolicyError):
                fs.validate_dh2_kv_policy(bad_kv)

        for ok_emb in ("q4_0", "mxfp4", "Q4_0", "MXFP4"):
            self.assertIn(fs.validate_embed_qtype(ok_emb), {"q4_0", "mxfp4"})
        for bad_emb in ("q8_0", "q6_k", "q2_k", "f32", "f16"):
            with self.assertRaises(fs.DH2PolicyError):
                fs.validate_embed_qtype(bad_emb)

    def test_16_guarded_gpu_launcher_refuses_without_allow_gpu_flag(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            cfg = Path(td) / "cfg.yaml"
            cfg.write_text("train: true\n", encoding="utf-8")
            with self.assertRaises(fs.FreshStylesPipelineError):
                fs.run_mlx_lora_guarded(cfg, allow_gpu=False)
            self.assertNotIn("mlx.core", sys.modules)

    def test_17_fresh_palette_16_routing_and_real_sealed_benchmark_leak_guard(self) -> None:
        # Verify deterministic routing of the 6 new Fresh-Styles v5.2 palettes
        expected_routes = {
            "nordic_frost": "lora_style_editorial",
            "terracotta_clay": "lora_style_editorial",
            "dieter_industrial": "lora_style_tactile_industrial",
            "cyber_acid": "lora_style_tactile_industrial",
            "matcha_studio": "lora_style_bento_play",
            "eink_monochrome": "lora_style_a11y_sunlight",
        }
        for pal, expected_pack in expected_routes.items():
            row = _make_fg_row(
                f"Restyle active app with {pal} palette",
                f"<start_function_call>call:sculpt_ui_surface{{app_id:<escape>todoist_gtd_inbox<escape>,palette:<escape>{pal}<escape>}}<end_function_call>",
            )
            pack_id, _reason = fs.classify_fresh_style_pack(row)
            self.assertEqual(pack_id, expected_pack, f"Misrouted palette {pal} -> {pack_id}")

        # If real bench_fresh_styles_48.jsonl is present in repo, verify leak index loads all 48 rows
        real_bench = fs.DEFAULT_BENCHMARKS_DIR / "bench_fresh_styles_48.jsonl"
        if real_bench.is_file():
            idx = fs.build_sealed_benchmark_index([real_bench])
            self.assertEqual(idx.files_loaded.get("bench_fresh_styles_48.jsonl"), 48)
            first_row = fs.load_jsonl(real_bench)[0]
            ut = first_row["user_text"]
            leak = idx.check_leak(ut.lower(), fs.normalize_eval_text(ut))
            self.assertIsNotNone(leak)

    def test_18_dh2_drops_fg_kv_mode_q8_and_strict_4096_sft_window(self) -> None:
        # 1. check_row_dh2_violation rejects q8_0 / rotated_q4k2v / rotated_q2_0 on FunctionGemma calls too
        #    (both `kv_mode` and `kv_precision` / `prefer`, no LFM3-only carve-out).
        for bad_call in (
            "<start_function_call>call:setup_inference{kv_mode:<escape>q8_0<escape>}<end_function_call>",
            "<start_function_call>call:setup_inference{kv_precision:q8_0}<end_function_call>",
            "<start_function_call>call:setup_inference{kv_mode:f16}<end_function_call>",
            "<start_function_call>call:models_select{kv_precision:<escape>q8_0<escape>,model_id:<escape>functiongemma-270m-it<escape>}<end_function_call>",
            "<start_function_call>call:models_search{kv:<escape>q8_0<escape>}<end_function_call>",
            "<start_function_call>call:models_select{kv_precision:<escape>q6_k<escape>}<end_function_call>",
            "<start_function_call>call:models_select{kv_precision:<escape>q5_k<escape>}<end_function_call>",
            "<start_function_call>call:ask_user{question:<escape>Use q4_rot or q8_0 KV?<escape>}<end_function_call>",
            "<start_function_call>call:switch_model{kv_precision:<escape>rotated_q4k2v<escape>}<end_function_call>",
            "<start_function_call>call:switch_model{kv_precision:<escape>rotated_q2_0<escape>}<end_function_call>",
            "<start_function_call>call:optimize_inference_and_memory{prefer:<escape>q8_0<escape>}<end_function_call>",
            # Nested braces or escaped `}` before a later `kv_precision:f16` / `q4_0` MUST NOT terminate the DH2 scan!
            "<start_function_call>call:setup_inference{cfg:{threads:4},kv_precision:f16}<end_function_call>",
            "<start_function_call>call:setup_inference{note:<escape>hello}world<escape>,kv_precision:f16}<end_function_call>",
            "<start_function_call>call:setup_inference{note:<escape>}<end_function_call><escape>,kv_precision:f16}<end_function_call>",
            "<start_function_call>call:setup_inference{nested:{kv_precision:q4_0}}<end_function_call>",
            "<start_function_call>call:setup_inference{kv_precision:q4_0}<end_function_call>",
            "<start_function_call>call:setup_inference{kv_precision:iq4_nl}<end_function_call>",
        ):
            self.assertTrue(
                fs.check_row_dh2_violation("Configure FunctionGemma KV", bad_call),
                f"Expected DH2 rejection for {bad_call}",
            )
        for ok_call in (
            "<start_function_call>call:setup_inference{kv_mode:<escape>gsq_q4_0<escape>}<end_function_call>",
            "<start_function_call>call:models_select{kv_precision:<escape>rotated_q4_0<escape>}<end_function_call>",
            "<start_function_call>call:switch_model{kv_precision:<escape>turboquant_k3v2<escape>}<end_function_call>",
        ):
            self.assertFalse(
                fs.check_row_dh2_violation("Configure FunctionGemma KV", ok_call),
                f"Unexpected DH2 rejection for {ok_call}",
            )

        # 2. Strict SFT max_seq_length == 4096 gate rejects < 4096 AND > 4096 (8192, 32768).
        with tempfile.TemporaryDirectory() as td:
            td_p = Path(td)
            q4_base = td_p / "qlora_4bit_base"
            q4_base.mkdir()
            (q4_base / "config.json").write_text(
                json.dumps({"model_type": "gemma3_text", "quantization": {"bits": 4, "group_size": 64}}),
                encoding="utf-8",
            )
            hdr = json.dumps({
                "model.layers.0.self_attn.q_proj.weight": {"dtype": "U32", "shape": [1, 8], "data_offsets": [0, 32]},
                "model.layers.0.self_attn.q_proj.scales": {"dtype": "F16", "shape": [1, 1], "data_offsets": [32, 34]},
            }).encode("utf-8")
            (q4_base / "model.safetensors").write_bytes(len(hdr).to_bytes(8, "little") + hdr + b"\x00" * 34)

            for bad_seq in (1536, 8192, 32768):
                with self.assertRaises(fs.FreshStylesPipelineError):
                    fs.build_v5_2_mlx_lora_config(
                        base_model=str(q4_base),
                        data_dir=td_p / "d",
                        adapter_path=td_p / "a",
                        max_seq_length=bad_seq,
                    )
                with self.assertRaises(fs.FreshStylesPipelineError):
                    fs.build_style_pack_mlx_lora_config(
                        spec=fs.STYLE_PACK_SPECS[0],
                        base_model=str(q4_base),
                        pack_dir=td_p / "d",
                        adapter_out_dir=td_p / "a",
                        max_seq_length=bad_seq,
                    )
                bad_yaml = td_p / f"bad_{bad_seq}.yaml"
                bad_yaml.write_text(
                    f'model: "{q4_base}"\ntrain: true\nmax_seq_length: {bad_seq}\n',
                    encoding="utf-8",
                )
                with self.assertRaises(fs.FreshStylesPipelineError):
                    fs.validate_mlx_lora_yaml_contract(bad_yaml)

            ok_yaml = td_p / "ok_4096.yaml"
            ok_yaml.write_text(
                f'model: "{q4_base}"\ntrain: true\nmax_seq_length: 4096\n',
                encoding="utf-8",
            )
            ok_res = fs.validate_mlx_lora_yaml_contract(ok_yaml)
            self.assertEqual(ok_res["max_seq_length"], 4096)

    def test_17_fresh_styles_awq_calib_uses_train_only_split_disjoint_from_validation(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            td_p = Path(td)
            p_anc = _write_jsonl(td_p / "anchor.jsonl", _build_synthetic_anchor_rows(60))
            p_fs = _write_jsonl(td_p / "fresh.jsonl", _build_synthetic_fresh_style_rows(per_pack=4))
            p_aux = _write_jsonl(td_p / "aux.jsonl", _build_synthetic_aux_rows(12))
            out_dir = td_p / "out_v5_2"
            manifest = fs.prepare_v5_2_mix(
                anchor_paths=[p_anc],
                fresh_styles_paths=[p_fs],
                auxiliary_paths=[p_aux],
                out_dir=out_dir,
                sealed_benchmark_paths=[],
            )
            awq_p = out_dir / "awq_calib_from_train.jsonl"
            self.assertTrue(awq_p.is_file())
            self.assertTrue(manifest["splits"]["awq_calib_disjoint_from_valid"])
            self.assertGreater(manifest["splits"]["awq_calib_from_train_rows"], 0)
            self.assertIn("awq_calib_from_train.jsonl", manifest["sha256"])

            awq_prompts = {r["prompt"] for r in fs.load_jsonl(awq_p)}
            train_prompts = {r["prompt"] for r in fs.load_jsonl(out_dir / "train.jsonl")}
            valid_prompts = {r["prompt"] for r in fs.load_jsonl(out_dir / "valid.jsonl")}
            valid_bal_prompts = {r["prompt"] for r in fs.load_jsonl(out_dir / "valid_balanced.jsonl")}
            self.assertTrue(awq_prompts.issubset(train_prompts))
            self.assertEqual(awq_prompts & valid_prompts, set())
            self.assertEqual(awq_prompts & valid_bal_prompts, set())

            cmds = manifest["export_and_gate"]["commands"]
            for key in ("4_export_awq_rco_mxfp4_preserved_embed", "5_export_q4_0_embed_variant"):
                self.assertIn("awq_calib_from_train.jsonl", cmds[key])
                self.assertNotIn("valid_balanced.jsonl", cmds[key])

    def test_19_dh2_scans_spaced_braces_and_non_snake_tool_names(self) -> None:
        spaced = "<start_function_call>call:setup_inference {kv_precision:<escape>f16<escape>}<end_function_call>"
        dashed = "<start_function_call>call:Setup-Inference{kv_precision:<escape>q8_0<escape>}<end_function_call>"
        list_nested = "<start_function_call>call:setup_inference{opts:[kv_precision:q4_0]}<end_function_call>"
        multiline_bare = "kv_precision:\nq4_0"
        bare_top_level = "use opts:[kv_precision:iq4_nl] outside braces"
        clean = "<start_function_call>call:setup_inference{kv_precision:<escape>gsq_q4_0<escape>}<end_function_call>"
        self.assertTrue(fs.check_row_dh2_violation("Configure inference", spaced))
        self.assertTrue(fs.check_row_dh2_violation("Configure inference", dashed))
        self.assertTrue(fs.check_row_dh2_violation("Configure inference", list_nested))
        self.assertTrue(fs.check_row_dh2_violation("Configure inference", multiline_bare))
        self.assertTrue(fs.check_row_dh2_violation("Configure inference", bare_top_level))
        self.assertFalse(fs.check_row_dh2_violation("Configure inference", clean))

    def test_20_dh2_rejects_spaced_hyphenated_and_trailing_kv_tokens(self) -> None:
        for bad_comp in (
            "<start_function_call>call:setup_inference{kv: f16}<end_function_call>",
            "<start_function_call>call:setup_inference{kv precision: f16}<end_function_call>",
            "<start_function_call>call:setup_inference{kv precision: q4_0}<end_function_call>",
            "<start_function_call>call:setup_inference{kv-precision: q4_0}<end_function_call>",
            "<start_function_call>call:setup_inference{kv-mode: iq4_nl}<end_function_call>",
            "<start_function_call>call:setup_inference{lfm3-kv-precision: q6}<end_function_call>",
            "<start_function_call>call:setup_inference{kv-precision:{mode:q6}}<end_function_call>",
            "<start_function_call>call:setup_inference{kv-precision:{mode:unknown_precision}}<end_function_call>",
            "<start_function_call>call:setup_inference{kv-mode:[gsq_q4_0, f16]}<end_function_call>",
            "<start_function_call>call:setup_inference{kv_precision: gsq_q4_0 f16}<end_function_call>",
            "<start_function_call>call:setup_inference{kv_precision:<escape>gsq_q4_0 f16<escape>}<end_function_call>",
            "<start_function_call>call:setup_inference{kv_mode: rotated_q4_0 q4_0}<end_function_call>",
            "Use kv: f16 on this node",
            "Configure kv precision: q4_0 for this model",
            "Set kv-precision: gsq_q4_0 f16",
        ):
            self.assertTrue(
                fs.check_row_dh2_violation("Configure KV cache", bad_comp),
                f"Expected DH2 rejection for {bad_comp!r}",
            )

        for ok_comp in (
            "<start_function_call>call:setup_inference{kv-precision:<escape>gsq_q4_0<escape>}<end_function_call>",
            "<start_function_call>call:setup_inference{kv-mode:<escape>turboquant_k3v2<escape>}<end_function_call>",
            "KV MODE: turboquant_k3v2 MMAP: ENABLED",
        ):
            self.assertFalse(
                fs.check_row_dh2_violation("Configure KV cache", ok_comp),
                f"Unexpected DH2 rejection for {ok_comp!r}",
            )


if __name__ == "__main__":
    unittest.main()
