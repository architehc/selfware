#!/usr/bin/env python3
"""Hermetic bare-venv unit tests for `scripts/train_lfm3_trackb_coding_sft.py`.

100% Python 3.9+ standard-library-only — zero third-party dependencies, strictly
CPU-only (zero Metal / MLX GPU usage).
"""
from __future__ import annotations

import ast
import json
import math
from pathlib import Path
import struct
import sys
import tempfile
from typing import Any, Dict, List, Tuple
import unittest

TESTS_DIR = Path(__file__).resolve().parent
SCRIPTS_DIR = TESTS_DIR.parent
if str(SCRIPTS_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPTS_DIR))

import train_lfm3_trackb_coding_sft as mod  # noqa: E402


def _make_row(
    row_id: str,
    category: str,
    language: str,
    target_file: str,
    user_text: str,
    assistant_text: str,
    split: str = "train",
) -> Dict[str, Any]:
    return {
        "id": row_id,
        "split": split,
        "category": category,
        "language": language,
        "target_file": target_file,
        "messages": [
            {
                "role": "system",
                "content": (
                    "You are Selfware's on-device Track B coding specialist (LFM3-1.7B-GSQ). "
                    "Honor Lean DH2 (4-bit GSQ/TurboQuant KV only)."
                ),
            },
            {"role": "user", "content": user_text},
            {"role": "assistant", "content": assistant_text},
        ],
    }


def _make_clean_synthetic_corpus(
    n_train: int = 36, n_valid: int = 16
) -> Tuple[List[Dict[str, Any]], List[Dict[str, Any]]]:
    """Generate a clean synthetic Track B corpus covering all 6 categories / 8 strata."""
    specs = [
        (
            "python_stdlib_tools",
            "python",
            "scripts/dh2_gate.py",
            "Write stdlib DH2 check tool #{i} for LFM3-1.7B.",
            "```python\nimport unittest\n"
            "ALLOWED_KV = ('gsq_q4_0', 'rotated_q4_0', 'turboquant_k3v2')\n"
            "def is_allowed_{i}(kv: str) -> bool:\n"
            "    return kv in ALLOWED_KV\n"
            "class TestDH2_{i}(unittest.TestCase):\n"
            "    def test_gate(self) -> None:\n"
            "        self.assertTrue(is_allowed_{i}('gsq_q4_0'))\n"
            "        self.assertFalse(is_allowed_{i}('q8_0'))\n"
            "```\n",
        ),
        (
            "json_swl_manifests",
            "json",
            "ws_app/app_manifest.swl.json",
            "Generate SWL microapp manifest #{i} with zero egress.",
            '```json\n{{\n'
            '  "schema_version": "swl-microapp-v2",\n'
            '  "app_id": "app_{i}",\n'
            '  "egress_bytes_allowed": 0,\n'
            '  "min_wcag_contrast": 4.8,\n'
            '  "max_widgets": 4,\n'
            '  "widgets": ["header", "list"]\n'
            '}}\n```\n',
        ),
        (
            "percolator_checked_math",
            "rust+python",
            "src/percolator_{i}.rs",
            "Implement checked Percolator vault #{i} with conservation check.",
            "```rust\n"
            "pub enum VaultErr {{ Overflow, Underflow, FeeCap, StaleOracle, Conservation }}\n"
            "pub struct Vault{i} {{ pub total: u64, pub fee_bps: u64 }}\n"
            "impl Vault{i} {{\n"
            "    pub fn settle(&mut self, amt: u64, ots: u64, now: u64) -> Result<u64, VaultErr> {{\n"
            "        if now.saturating_sub(ots) > 60 {{ return Err(VaultErr::StaleOracle); }}\n"
            "        if self.fee_bps > 15 {{ return Err(VaultErr::FeeCap); }}\n"
            "        let fee = amt.checked_mul(self.fee_bps).ok_or(VaultErr::Overflow)?\n"
            "            .checked_div(10_000).ok_or(VaultErr::Overflow)?;\n"
            "        let net = amt.checked_sub(fee).ok_or(VaultErr::Underflow)?;\n"
            "        let after = self.total.checked_add(net).ok_or(VaultErr::Overflow)?;\n"
            "        if after < self.total {{ return Err(VaultErr::Conservation); }}\n"
            "        self.total = after;\n"
            "        Ok(net)\n"
            "    }}\n"
            "}}\n"
            "```\n"
            "```python\n"
            "import unittest\n"
            "class TestVault{i}(unittest.TestCase):\n"
            "    def test_fee(self) -> None:\n"
            "        self.assertEqual((10000 * 10) // 10000, 10)\n"
            "```\n",
        ),
        (
            "rust_ffi_migrations_jsonl",
            "rust",
            "crates/mobile/src/ffi.rs",
            "Implement safe Rust FFI entry #{i} with null check and catch_unwind.",
            "```rust\n"
            "use std::panic::catch_unwind;\n"
            "pub unsafe extern \"C\" fn entry_{i}(ptr: *const u8) -> i32 {{\n"
            "    if ptr.is_null() {{ return -1; }}\n"
            "    match catch_unwind(|| 0) {{ Ok(v) => v, Err(_) => -2 }}\n"
            "}}\n"
            "```\n",
        ),
        (
            "swiftui_compose_elf16kb",
            "swift",
            "ios/View{i}.swift",
            "Create SwiftUI card #{i} with ScaledMetric and safeDrawingPadding.",
            "```swift\n"
            "import SwiftUI\n"
            "struct Card{i}: View {{\n"
            "    @ScaledMetric var pad: CGFloat = 12\n"
            "    var body: some View {{\n"
            "        Text(\"Card {i}\").padding(pad).safeDrawingPadding().accessibilityLabel(\"Card {i}\")\n"
            "    }}\n"
            "}}\n"
            "```\n",
        ),
        (
            "swiftui_compose_elf16kb",
            "kotlin",
            "android/Card{i}.kt",
            "Create Jetpack Compose card #{i} with safeDrawing and BoxWithConstraints.",
            "```kotlin\n"
            "@Composable\n"
            "fun Card{i}() {{\n"
            "    BoxWithConstraints(modifier = Modifier.windowInsetsPadding(WindowInsets.safeDrawing).semantics {{ contentDescription = \"Card {i}\" }}) {{\n"
            "        Text(\"Card {i}\")\n"
            "    }}\n"
            "}}\n"
            "```\n",
        ),
        (
            "swiftui_compose_elf16kb",
            "cmake+python",
            "android/CMakeLists.txt",
            "Emit Android 16 KB ELF CMake + Python verifier #{i}.",
            "```cmake\n"
            "set(ANDROID_SUPPORT_FLEXIBLE_PAGE_SIZES ON)\n"
            "target_link_options(selfware_{i} PRIVATE \"-Wl,-z,max-page-size=16384\")\n"
            "```\n"
            "```python\n"
            "PAGE_ALIGN = 0x4000\n"
            "assert PAGE_ALIGN == 16384\n"
            "```\n",
        ),
        (
            "python_bugfix_unittest",
            "python",
            "scripts/fix_{i}.py",
            "Fix off-by-one parser bug #{i} and add unittest.",
            "```python\n"
            "import unittest\n"
            "def parse_line_{i}(idx: int) -> int:\n"
            "    return idx + 1\n"
            "class TestFix{i}(unittest.TestCase):\n"
            "    def test_one_based(self) -> None:\n"
            "        self.assertEqual(parse_line_{i}(0), 1)\n"
            "```\n",
        ),
    ]
    train_rows: List[Dict[str, Any]] = []
    valid_rows: List[Dict[str, Any]] = []
    idx = 1
    for j in range(n_train):
        cat, lang, tf, u_tpl, a_tpl = specs[j % len(specs)]
        train_rows.append(
            _make_row(
                f"lfm3_b_{cat}_{idx:05d}",
                cat,
                lang,
                tf.format(i=idx),
                u_tpl.format(i=idx),
                a_tpl.format(i=idx),
                split="train",
            )
        )
        idx += 1
    for j in range(n_valid):
        cat, lang, tf, u_tpl, a_tpl = specs[j % len(specs)]
        valid_rows.append(
            _make_row(
                f"lfm3_b_{cat}_{idx:05d}",
                cat,
                lang,
                tf.format(i=idx),
                u_tpl.format(i=idx),
                a_tpl.format(i=idx),
                split="valid",
            )
        )
        idx += 1
    return train_rows, valid_rows


def _pack_gguf_str(s: str) -> bytes:
    raw = s.encode("utf-8")
    return struct.pack("<Q", len(raw)) + raw


def _write_synthetic_lfm3_gguf(path: Path) -> None:
    """Create a valid minimal GGUF v3 file with LFM3 hybrid header & mixed GSQ tensor table."""
    kv_entries: List[bytes] = []

    def add_str(k: str, v: str) -> None:
        kv_entries.append(_pack_gguf_str(k) + struct.pack("<I", 8) + _pack_gguf_str(v))

    def add_u32(k: str, v: int) -> None:
        kv_entries.append(_pack_gguf_str(k) + struct.pack("<II", 4, v))

    def add_f32(k: str, v: float) -> None:
        kv_entries.append(_pack_gguf_str(k) + struct.pack("<If", 6, v))

    def add_u64(k: str, v: int) -> None:
        kv_entries.append(_pack_gguf_str(k) + struct.pack("<IQ", 10, v))

    def add_u32_arr(k: str, vals: List[int]) -> None:
        body = b"".join(struct.pack("<I", x) for x in vals)
        kv_entries.append(_pack_gguf_str(k) + struct.pack("<IIQ", 9, 4, len(vals)) + body)

    def add_bool_arr(k: str, vals: List[bool]) -> None:
        body = b"".join(struct.pack("<B", 1 if x else 0) for x in vals)
        kv_entries.append(_pack_gguf_str(k) + struct.pack("<IIQ", 9, 7, len(vals)) + body)

    def add_str_arr(k: str, vals: List[str]) -> None:
        body = b"".join(_pack_gguf_str(x) for x in vals)
        kv_entries.append(_pack_gguf_str(k) + struct.pack("<IIQ", 9, 8, len(vals)) + body)

    add_str("general.architecture", "lfm3")
    add_str("general.name", "LFM3 1.7B Synthetic")
    add_str("general.base_model.0.repo_url", "https://huggingface.co/LiquidAI/LFM3-1.7B-Base")
    add_u32("lfm3.block_count", 4)
    add_u32("lfm3.context_length", 262144)
    add_u32("lfm3.embedding_length", 2048)
    add_u32("lfm3.feed_forward_length", 7680)
    add_u32("lfm3.attention.head_count", 16)
    # 0=shortconv, 1=full_attn, 2=swa_attn, 3=shortconv
    add_u32_arr("lfm3.attention.head_count_kv", [0, 4, 4, 0])
    add_bool_arr("lfm3.attention.sliding_window_pattern", [False, False, True, False])
    add_u32("lfm3.attention.sliding_window", 256)
    add_u32("lfm3.attention.key_length", 128)
    add_u32("lfm3.attention.value_length", 128)
    add_u32("lfm3.rope.dimension_count", 128)
    add_f32("lfm3.rope.freq_base", 1000000.0)
    add_f32("lfm3.rope.freq_base_swa", 10000.0)
    add_u32("lfm3.shortconv.l_cache", 7)
    add_str("tokenizer.ggml.model", "gpt2")
    add_str("tokenizer.ggml.pre", "lfm2")
    add_str("tokenizer.chat_template", "<|im_start|>assistant\n{% if enable_thinking %}<think>{% endif %}<|im_end|>")
    add_str("slqforge.assembly", "rco-direct-BF16-deltas")
    add_str("rcoforge.bf16_gates.schema", "lfm3-original-official-BF16-gates-within-cap-plan-v1")
    add_u64("rcoforge.bf16_gates.target_bytes", 1_000_000_000)
    add_str_arr("rcoforge.bf16_gates.official_BF16_upgraded_gates", ["blk.1.attn_gate.weight", "blk.2.attn_gate.weight"])

    tensors = [
        ("token_embd.weight", (2048, 128000), 13),  # Q5_K
        ("blk.0.attn_norm.weight", (2048,), 0),  # F32
        ("blk.0.shortconv.conv.weight", (7, 2048), 0),  # F32
        ("blk.0.shortconv.in_proj.weight", (2048, 6144), 12),  # Q4_K
        ("blk.0.ffn_down.weight", (7680, 2048), 23),  # IQ4_XS
        ("blk.1.attn_gate.weight", (2048, 16), 30),  # BF16
        ("blk.1.attn_v.weight", (2048, 512), 8),  # Q8_0
        ("blk.2.attn_gate.weight", (2048, 16), 30),  # BF16
    ]
    t_entries: List[bytes] = []
    for name, dims, ttype in tensors:
        dim_bytes = struct.pack(f"<{len(dims)}Q", *dims)
        t_entries.append(
            _pack_gguf_str(name)
            + struct.pack("<I", len(dims))
            + dim_bytes
            + struct.pack("<IQ", ttype, 0)
        )

    header = b"GGUF" + struct.pack("<IQQ", 3, len(tensors), len(kv_entries))
    path.write_bytes(header + b"".join(kv_entries) + b"".join(t_entries) + b"\x00" * 64)


class TestTrainLfm3TrackBCodingSft(unittest.TestCase):
    def test_script_is_stdlib_only_at_top_level_and_never_imports_mlx_eagerly(self) -> None:
        src_path = SCRIPTS_DIR / "train_lfm3_trackb_coding_sft.py"
        self.assertTrue(src_path.is_file())
        tree = ast.parse(src_path.read_text(encoding="utf-8"))

        allowed_top_level = {
            "__future__",
            "argparse",
            "ast",
            "benchmark_lfm3_coding_gsq",
            "collections",
            "dataclasses",
            "datetime",
            "hashlib",
            "html",
            "importlib",
            "json",
            "math",
            "os",
            "pathlib",
            "platform",
            "re",
            "shutil",
            "statistics",
            "struct",
            "subprocess",
            "sys",
            "time",
            "typing",
        }
        lazy_only_modules = {"mlx_lm", "numpy", "safetensors", "gguf"}
        allowed_lazy_funcs = {
            "_lazy_import_mlx_lm_for_sft",
            "_measure_gguf_vs_safetensors_cosine_lazy",
        }

        # Top-level statements must be strictly stdlib
        for node in tree.body:
            if isinstance(node, ast.Import):
                for alias in node.names:
                    top = alias.name.split(".")[0]
                    self.assertIn(top, allowed_top_level, f"Disallowed top-level import: {top}")
            elif isinstance(node, ast.ImportFrom) and node.module:
                top = node.module.split(".")[0]
                self.assertIn(top, allowed_top_level, f"Disallowed top-level import: {top}")

        # Verify optional imports ONLY appear inside approved lazy helpers
        for node in tree.body:
            if isinstance(node, ast.FunctionDef):
                for sub in ast.walk(node):
                    if isinstance(sub, ast.Import):
                        for alias in sub.names:
                            top = alias.name.split(".")[0]
                            if top in lazy_only_modules:
                                self.assertIn(node.name, allowed_lazy_funcs)
                    elif isinstance(sub, ast.ImportFrom) and sub.module:
                        top = sub.module.split(".")[0]
                        if top in lazy_only_modules:
                            self.assertIn(node.name, allowed_lazy_funcs)

        # Ensure importing module never loaded mlx / mlx_lm
        self.assertNotIn("mlx", sys.modules)
        self.assertNotIn("mlx_lm", sys.modules)

    def test_dh2_strict_4bit_kv_policy_and_runtime_profile_gate(self) -> None:
        self.assertEqual(mod.validate_dh2_kv_policy("q4_0", "q4_0"), ("q4_0", "q4_0"))
        self.assertEqual(mod.validate_dh2_kv_policy("IQ4_NL", "Q4_1"), ("iq4_nl", "q4_1"))

        for bad in ("q8_0", "Q8_0", "q8_1", "f16", "F16", "bf16", "f32", "F32", "q5_0", "q5_1", "q6_k"):
            with self.assertRaises(mod.DH2PolicyError):
                mod.validate_dh2_kv_policy(bad, "q4_0")
            with self.assertRaises(mod.DH2PolicyError):
                mod.validate_dh2_kv_policy("q4_0", bad)

        profile = mod.build_dh2_runtime_profile(
            gguf_path=Path("/tmp/lfm3.gguf"), kv_k="iq4_nl", kv_v="q4_0"
        )
        self.assertEqual(profile["egress_bytes_allowed"], 0)
        self.assertEqual(profile["cpu_eval_profile"]["ngl"], 0)
        self.assertEqual(profile["cpu_eval_profile"]["kv_k"], "iq4_nl")
        self.assertEqual(profile["cpu_eval_profile"]["kv_v"], "q4_0")
        self.assertEqual(mod.validate_runtime_profile_dh2(profile, strict=True), [])

        # Tampered exported profiles MUST be rejected
        bad_profile_1 = json.loads(json.dumps(profile))
        bad_profile_1["cpu_eval_profile"]["kv_k"] = "q8_0"
        with self.assertRaises(mod.DH2PolicyError):
            mod.validate_runtime_profile_dh2(bad_profile_1, strict=True)

        bad_profile_2 = json.loads(json.dumps(profile))
        bad_profile_2["native_mobile_engine_profile"]["default_kv_profile"] = "f16"
        with self.assertRaises(mod.DH2PolicyError):
            mod.validate_runtime_profile_dh2(bad_profile_2, strict=True)

        # CLI must exit 2 immediately on DH2 violation
        self.assertEqual(mod.main(["--probe-readiness", "--kv-k", "q8_0"]), 2)
        self.assertEqual(mod.main(["--prepare-only", "--kv-v", "f16"]), 2)
        self.assertEqual(mod.main(["--prepare-only", "--kv-k", "f32"]), 2)

    def test_gguf_header_inspector_and_gsq_recipe_builder(self) -> None:
        with tempfile.TemporaryDirectory(prefix="test_lfm3_gguf_") as tmp:
            gguf_path = Path(tmp) / "synthetic_lfm3.gguf"
            _write_synthetic_lfm3_gguf(gguf_path)

            meta = mod.inspect_gguf_metadata(gguf_path)
            self.assertTrue(meta["exists"])
            self.assertEqual(meta["gguf_version"], 3)
            self.assertEqual(meta["architecture"], "lfm3")
            self.assertEqual(meta["block_count"], 4)
            self.assertEqual(meta["context_length"], 262144)
            self.assertEqual(meta["hybrid_topology"]["shortconv_layers"], [0, 3])
            self.assertEqual(meta["hybrid_topology"]["full_attention_layers"], [1])
            self.assertEqual(meta["hybrid_topology"]["swa_attention_layers"], [2])
            self.assertTrue(meta["within_1gb_cap"])
            self.assertTrue(meta["tokenizer"]["chatml_im_tokens"])
            self.assertTrue(meta["tokenizer"]["supports_enable_thinking"])
            self.assertEqual(
                meta["bf16_preserved_tensors"],
                ["blk.1.attn_gate.weight", "blk.2.attn_gate.weight"],
            )
            self.assertEqual(meta["tensor_type_counts"]["BF16"], 2)
            self.assertEqual(meta["tensor_type_counts"]["IQ4_XS"], 1)
            self.assertEqual(meta["tensor_type_counts"]["Q5_K"], 1)

            recipe = mod.build_gsq_tensor_type_recipe(meta)
            self.assertIn("blk.1.attn_gate.weight=bf16", recipe)
            self.assertIn("blk.2.attn_gate.weight=bf16", recipe)
            self.assertIn("token_embd.weight=q5_k", recipe)
            self.assertIn("blk.0.ffn_down.weight=iq4_xs", recipe)
            # F32 norms/convs are omitted from quantization overrides
            self.assertFalse(any("attn_norm.weight" in ln for ln in recipe))

            # Missing & bad magic paths handled cleanly
            self.assertFalse(mod.inspect_gguf_metadata(Path(tmp) / "missing.gguf")["exists"])
            bad_path = Path(tmp) / "bad.gguf"
            bad_path.write_bytes(b"NOPE1234")
            self.assertIn("Invalid GGUF magic", mod.inspect_gguf_metadata(bad_path)["error"])

    def test_deterministic_split_zero_overlap_eval_pinning_and_contamination_rejection(self) -> None:
        train_src, valid_src = _make_clean_synthetic_corpus(n_train=32, n_valid=16)
        eval_sets = mod.collect_eval_prompt_sets(
            valid_src,
            bench_sample_size=4,
            baseline_report_json=None,
            scenarios_script=None,
        )
        pinned = eval_sets["pinned_holdout_ids"]
        self.assertEqual(len(pinned), 4)

        tr1, va1, ho1 = mod.split_trackb_rows_deterministically(
            train_src,
            valid_src,
            train_size=32,
            val_size=10,
            holdout_size=6,
            seed=20261217,
            pinned_holdout_ids=pinned,
        )
        tr2, va2, ho2 = mod.split_trackb_rows_deterministically(
            train_src,
            valid_src,
            train_size=32,
            val_size=10,
            holdout_size=6,
            seed=20261217,
            pinned_holdout_ids=pinned,
        )
        # Strict determinism
        self.assertEqual([r["id"] for r in tr1], [r["id"] for r in tr2])
        self.assertEqual([r["id"] for r in va1], [r["id"] for r in va2])
        self.assertEqual([r["id"] for r in ho1], [r["id"] for r in ho2])

        # Exact counts & all pinned eval rows quarantined exclusively in sealed_holdout
        self.assertEqual((len(tr1), len(va1), len(ho1)), (32, 10, 6))
        self.assertTrue(set(pinned).issubset({r["id"] for r in ho1}))
        self.assertEqual(set(pinned) & {r["id"] for r in tr1}, set())
        self.assertEqual(set(pinned) & {r["id"] for r in va1}, set())

        ov = mod.verify_zero_overlap(
            tr1, va1, ho1, bench_eval_prompts=eval_sets["bench_eval_prompts"]
        )
        self.assertTrue(ov["zero_leakage_ok"])
        self.assertEqual(ov["benchmark_lfm3_coding_gsq_eval"]["train_exact_overlap"], 0)
        self.assertEqual(ov["benchmark_lfm3_coding_gsq_eval"]["valid_exact_overlap"], 0)
        self.assertEqual(ov["benchmark_lfm3_coding_gsq_eval"]["sealed_holdout_quarantined_count"], 4)

        # Also test full pooled 3-way re-split path (when train_size != len(train_src))
        tr_p, va_p, ho_p = mod.split_trackb_rows_deterministically(
            train_src,
            valid_src,
            train_size=30,
            val_size=10,
            holdout_size=8,
            seed=20261217,
            pinned_holdout_ids=pinned,
        )
        self.assertEqual((len(tr_p), len(va_p), len(ho_p)), (30, 10, 8))
        self.assertTrue(set(pinned).issubset({r["id"] for r in ho_p}))
        ov_p = mod.verify_zero_overlap(
            tr_p, va_p, ho_p, bench_eval_prompts=eval_sets["bench_eval_prompts"]
        )
        self.assertTrue(ov_p["zero_leakage_ok"])

        # External eval contamination (normalized punctuation/whitespace paraphrase) MUST raise
        paraphrased = "   " + train_src[0]["messages"][1]["content"].upper().replace(".", "   ")
        with self.assertRaises(mod.SplitLeakageError):
            mod.split_trackb_rows_deterministically(
                train_src,
                valid_src,
                train_size=32,
                val_size=10,
                holdout_size=6,
                external_eval_prompts=[paraphrased],
                fail_on_external_overlap=True,
            )

        # Duplicate normalized prompt in input corpus MUST raise
        dup_valid = list(valid_src)
        dup_row = json.loads(json.dumps(dup_valid[0]))
        dup_row["id"] = "lfm3_b_dup_99999"
        dup_row["messages"][1]["content"] = "  " + train_src[0]["messages"][1]["content"] + "  "
        dup_valid[0] = dup_row
        with self.assertRaises(mod.SplitLeakageError):
            mod.split_trackb_rows_deterministically(
                train_src, dup_valid, train_size=32, val_size=10, holdout_size=6
            )

    def test_prepare_only_end_to_end_artifacts_and_fault_detection(self) -> None:
        train_src, valid_src = _make_clean_synthetic_corpus(n_train=32, n_valid=16)
        with tempfile.TemporaryDirectory(prefix="test_lfm3_prep_") as tmp:
            tmp_p = Path(tmp)
            ds_dir = tmp_p / "dataset"
            out_dir = tmp_p / "ready"
            work_dir = tmp_p / "work"
            gguf_p = tmp_p / "ref.gguf"
            _write_synthetic_lfm3_gguf(gguf_p)
            mod.write_jsonl(ds_dir / "train_lfm3_coding.jsonl", train_src)
            mod.write_jsonl(ds_dir / "valid_lfm3_coding.jsonl", valid_src)

            manifest = mod.prepare_and_audit_trackb_splits(
                dataset_dir=ds_dir,
                output_dir=out_dir,
                gguf_path=gguf_p,
                work_dir=work_dir,
                kv_k="q4_0",
                kv_v="iq4_nl",
                train_size=32,
                val_size=10,
                holdout_size=6,
                bench_sample_size=4,
                baseline_report_json=None,
                scenarios_script=None,
                run_python_sandbox=True,
            )
            self.assertTrue(manifest["ok"], manifest)
            self.assertEqual(manifest["counts"]["train"], 32)
            self.assertEqual(manifest["counts"]["valid"], 10)
            self.assertEqual(manifest["counts"]["sealed_holdout"], 6)
            self.assertEqual(manifest["counts"]["calibration_rows_from_valid"], 10)
            self.assertEqual(manifest["combined_integrity"]["py_ast_pass_rate"], 1.0)
            self.assertEqual(manifest["combined_integrity"]["json_pass_rate"], 1.0)
            self.assertEqual(manifest["combined_integrity"]["dh2_violations"], 0)
            self.assertEqual(manifest["combined_integrity"]["secret_leaks"], 0)
            self.assertEqual(manifest["combined_integrity"]["cloud_egress_leaks"], 0)
            self.assertEqual(manifest["combined_integrity"]["over_max_seq_length_count"], 0)
            self.assertTrue(manifest["overlap_audit"]["zero_leakage_ok"])

            # Verify every expected artifact exists & SHA-256 matches
            for expected_file in (
                "train.jsonl",
                "valid.jsonl",
                "sealed_holdout.jsonl",
                "test.jsonl",
                "calibration_coding.txt",
                "mlx_lora_config.yaml",
                "mlx_lora_config.json",
                "runtime_profile_dh2.json",
                "gsq_iq4_xs_rco_tensor_types.txt",
                "split_manifest.json",
            ):
                self.assertTrue((out_dir / expected_file).is_file(), f"Missing {expected_file}")
            self.assertTrue((out_dir / "sealed_eval_dataset" / "valid_lfm3_coding.jsonl").is_file())

            # Calibration file MUST NOT contain any sealed_holdout prompt
            calib_text = (out_dir / "calibration_coding.txt").read_text(encoding="utf-8")
            for hrow in mod.load_jsonl(out_dir / "sealed_holdout.jsonl"):
                self.assertNotIn(hrow["messages"][1]["content"], calib_text)

            # Fault injection: bad Python AST, bad JSON, secret, cloud URL, DH2 violation
            faulty_rows = [
                _make_row("f1", "python_stdlib_tools", "python", "a.py", "u1", "```python\ndef broken(:\n```"),
                _make_row("f2", "json_swl_manifests", "json", "a.json", "u2", "```json\n{bad json\n```"),
                _make_row("f3", "python_stdlib_tools", "python", "b.py", "u3", "```python\nKEY = 'sk-1234567890abcdefghijklmnop'\n```"),
                _make_row("f4", "python_stdlib_tools", "python", "c.py", "u4", "```python\nURL = 'https://evil.cloud.example/exfil'\n```"),
                _make_row("f5", "python_stdlib_tools", "python", "d.py", "u5", "Run llama-cli -ctk q8_0 -ctv q8_0\n```python\nx = 1\n```"),
            ]
            f_audit = mod.audit_split_rows(faulty_rows, split_name="faulty")
            self.assertFalse(f_audit["ok"])
            self.assertGreaterEqual(f_audit["syntax_errors"], 2)
            self.assertGreaterEqual(f_audit["secret_leaks"], 1)
            self.assertGreaterEqual(f_audit["cloud_egress_leaks"], 1)
            self.assertGreaterEqual(f_audit["dh2_violations"], 1)

    def test_mlx_lora_config_lfm_hybrid_and_yaml_serializer(self) -> None:
        cfg = mod.build_mlx_lora_config(
            base_model="LiquidAI/LFM3-1.7B-Base",
            data_dir=Path("/tmp/trackb"),
            adapter_path=Path("/tmp/adapters"),
            rank=16,
            iters=1125,
            warmup_iters=90,
        )
        self.assertEqual(cfg["fine_tune_type"], "lora")
        self.assertEqual(cfg["num_layers"], -1)
        self.assertTrue(cfg["mask_prompt"])
        self.assertTrue(cfg["grad_checkpoint"])
        self.assertEqual(cfg["lr_schedule"]["name"], "cosine_decay")
        self.assertEqual(cfg["lr_schedule"]["warmup"], 90)
        self.assertEqual(cfg["lr_schedule"]["arguments"][1], 1125 - 90)
        keys = cfg["lora_parameters"]["keys"]
        self.assertIn("conv.in_proj", keys)
        self.assertIn("conv.out_proj", keys)
        self.assertIn("self_attn.q_proj", keys)
        self.assertIn("feed_forward.w1", keys)
        self.assertNotIn("conv.conv", keys)
        self.assertNotIn("self_attn.attn_gate", keys)

        # Explicitly reject non-linear Conv1d or protected BF16 attn_gate
        with self.assertRaises(ValueError):
            mod.build_mlx_lora_config(lora_keys=("conv.conv", "self_attn.q_proj"))
        with self.assertRaises(ValueError):
            mod.build_mlx_lora_config(lora_keys=("self_attn.attn_gate",))

        yaml_text = mod.dump_simple_yaml(cfg)
        self.assertIn("fine_tune_type: lora", yaml_text)
        self.assertIn("name: cosine_decay", yaml_text)
        self.assertIn("- conv.in_proj", yaml_text)
        self.assertIn("mask_prompt: true", yaml_text)

    def test_cosine_gate_and_pre_post_sft_comparison(self) -> None:
        self.assertAlmostEqual(mod.compute_vector_cosine([1.0, 2.0, 3.0], [1.0, 2.0, 3.0]), 1.0, places=6)
        self.assertAlmostEqual(mod.compute_vector_cosine([1.0, 0.0], [0.0, 1.0]), 0.0, places=6)
        self.assertAlmostEqual(mod.compute_vector_cosine([1.0, 0.0], [-1.0, 0.0]), -1.0, places=6)
        with self.assertRaises(ValueError):
            mod.compute_vector_cosine([1.0], [1.0, 2.0])

        ok_gate = mod.verify_cosine_gate(
            {"blk.0.ffn_down.weight": 0.997, "blk.2.attn_q.weight": 0.9965, "blk.2.attn_gate.weight": 1.0},
            min_tensor_cosine=0.994,
            min_mean_cosine=0.996,
            strict=True,
        )
        self.assertTrue(ok_gate["passed"])
        self.assertEqual(ok_gate["failing_tensors"], [])

        fail_gate = mod.verify_cosine_gate(
            {"blk.2.attn_gate.weight": 0.980, "blk.2.attn_v.weight": 0.991, "blk.0.ffn_up.weight": 0.990},
            min_tensor_cosine=0.994,
            min_mean_cosine=0.996,
            strict=False,
        )
        self.assertFalse(fail_gate["passed"])
        recs = {f["tensor"]: f["recommended_promotion"] for f in fail_gate["failing_tensors"]}
        self.assertEqual(recs["blk.2.attn_gate.weight"], "bf16")
        self.assertEqual(recs["blk.2.attn_v.weight"], "q8_0")
        self.assertEqual(recs["blk.0.ffn_up.weight"], "q6_k")

        with self.assertRaises(mod.CosineGateError):
            mod.verify_cosine_gate({"blk.0.ffn_up.weight": 0.98}, strict=True)

        # Pre vs Post SFT comparison against 33.3% baseline
        pre = dict(mod.BASELINE_PRESFT_SNAPSHOT)
        post_good = {
            "gguf_bytes": 995_000_000,
            "runtime_safety_verification": {"dh2_kv_runtime_violations": 0},
            "summary": {
                "syntax_valid_rate": 0.75,
                "invariants_passed_rate": 0.5833,
                "python_ast_valid_rate": 0.8333,
                "json_valid_rate": 1.0,
                "python_sandbox_pass_rate_of_py_tasks": 0.6667,
                "dh2_clean_rate": 1.0,
            },
        }
        cmp_good = mod.compare_pre_post_sft_benchmarks(pre, post_good)
        self.assertTrue(cmp_good["promote"])
        self.assertEqual(cmp_good["verdict"], "promote")
        self.assertAlmostEqual(cmp_good["deltas_pp"]["syntax_valid_pp"], 41.67, places=2)

        post_dh2_bad = json.loads(json.dumps(post_good))
        post_dh2_bad["runtime_safety_verification"]["dh2_kv_runtime_violations"] = 1
        cmp_dh2_bad = mod.compare_pre_post_sft_benchmarks(pre, post_dh2_bad)
        self.assertFalse(cmp_dh2_bad["promote"])
        self.assertEqual(cmp_dh2_bad["verdict"], "reject_dh2_regression")

        post_over_cap = json.loads(json.dumps(post_good))
        post_over_cap["gguf_bytes"] = 1_050_000_000
        cmp_cap = mod.compare_pre_post_sft_benchmarks(pre, post_over_cap)
        self.assertFalse(cmp_cap["promote"])
        self.assertEqual(cmp_cap["verdict"], "reject_1gb_cap_exceeded")

        post_flat = json.loads(json.dumps(post_good))
        post_flat["summary"]["syntax_valid_rate"] = 0.3333
        cmp_flat = mod.compare_pre_post_sft_benchmarks(pre, post_flat)
        self.assertFalse(cmp_flat["promote"])
        self.assertEqual(cmp_flat["verdict"], "hold_insufficient_gain")

    def test_readiness_probe_safetensors_cache_and_dry_run_execute_sft(self) -> None:
        with tempfile.TemporaryDirectory(prefix="test_lfm3_probe_") as tmp:
            tmp_p = Path(tmp)
            ds_dir = tmp_p / "dataset"
            out_dir = tmp_p / "ready"
            work_dir = tmp_p / "work"
            gguf_p = tmp_p / "ref.gguf"
            hf_hub = tmp_p / "hf_hub"
            hf_hub.mkdir()
            _write_synthetic_lfm3_gguf(gguf_p)
            train_src, valid_src = _make_clean_synthetic_corpus(n_train=16, n_valid=8)
            mod.write_jsonl(ds_dir / "train_lfm3_coding.jsonl", train_src)
            mod.write_jsonl(ds_dir / "valid_lfm3_coding.jsonl", valid_src)

            # Empty HF cache -> honestly reports base safetensors NOT cached
            probe_empty = mod.probe_host_readiness(
                dataset_dir=ds_dir,
                output_dir=out_dir,
                gguf_path=gguf_p,
                work_dir=work_dir,
                hf_hub_dir=hf_hub,
                kv_k="q4_0",
                kv_v="q4_0",
            )
            self.assertTrue(probe_empty["cpu_only_probe_verified"])
            self.assertFalse(probe_empty["gpu_initialized_during_probe"])
            self.assertFalse(probe_empty["base_safetensors_cache"]["lfm3_base_safetensors_cached"])
            self.assertFalse(probe_empty["verdict"]["ready_for_execute_sft"])
            self.assertTrue(
                any("base_hf_safetensors_not_cached" in b for b in probe_empty["verdict"]["blockers"])
            )

            # Populate synthetic cached LFM3 safetensors -> scanner detects it
            snap = hf_hub / "models--LiquidAI--LFM3-1.7B-Base" / "snapshots" / "rev001"
            snap.mkdir(parents=True)
            (snap / "config.json").write_text('{"model_type": "lfm3"}', encoding="utf-8")
            (snap / "model.safetensors").write_bytes(b"\x00" * 16)

            probe_cached = mod.probe_host_readiness(
                dataset_dir=ds_dir,
                output_dir=out_dir,
                gguf_path=gguf_p,
                work_dir=work_dir,
                hf_hub_dir=hf_hub,
            )
            self.assertTrue(probe_cached["base_safetensors_cache"]["lfm3_base_safetensors_cached"])
            self.assertFalse(
                any("base_hf_safetensors_not_cached" in b for b in probe_cached["verdict"]["blockers"])
            )

            # Dry-run execute-sft succeeds with zero GPU usage and writes md/json reports
            json_out = tmp_p / "report.json"
            md_out = tmp_p / "report.md"
            rc_dry = mod.main(
                [
                    "--execute-sft",
                    "--dry-run-execute",
                    "--probe-readiness",
                    "--dataset-dir",
                    str(ds_dir),
                    "--output-dir",
                    str(out_dir),
                    "--work-dir",
                    str(work_dir),
                    "--gguf",
                    str(gguf_p),
                    "--kv-k",
                    "iq4_nl",
                    "--kv-v",
                    "q4_1",
                    "--json-out",
                    str(json_out),
                    "--md-out",
                    str(md_out),
                ]
            )
            self.assertEqual(rc_dry, 0)
            rep = json.loads(json_out.read_text(encoding="utf-8"))
            self.assertEqual(rep["execute_sft"]["status"], "dry_run_plan_verified")
            self.assertFalse(rep["execute_sft"]["gpu_touched"])
            self.assertEqual(len(rep["sft_execution_plan"]["stages"]), 8)
            md_txt = md_out.read_text(encoding="utf-8")
            self.assertIn("Track B `LFM3-1.7B-GSQ` Coding LoRA SFT Pipeline", md_txt)
            self.assertIn("Host Readiness Probe", md_txt)

            # Non-dry-run execute-sft without cached base safetensors fails cleanly without GPU
            rc_blocked = mod.main(
                [
                    "--execute-sft",
                    "--dataset-dir",
                    str(ds_dir),
                    "--output-dir",
                    str(out_dir),
                    "--work-dir",
                    str(work_dir),
                    "--gguf",
                    str(gguf_p),
                ]
            )
            self.assertEqual(rc_blocked, 1)

    def test_wave20_html_microapps_sovereign_refusals_and_all_runtime_configs_dh2(self) -> None:
        # 1. Source corpus with 0 HTML and 0 refusal rows is automatically enriched & verified
        train_src, valid_src = _make_clean_synthetic_corpus(n_train=32, n_valid=16)
        self.assertEqual(sum(1 for r in train_src + valid_src if mod.is_html_microapp_row(r)), 0)
        self.assertEqual(sum(1 for r in train_src + valid_src if mod.is_sovereign_refusal_row(r)), 0)

        with tempfile.TemporaryDirectory(prefix="test_lfm3_wave20_") as tmp:
            tmp_p = Path(tmp)
            ds_dir = tmp_p / "dataset"
            out_dir = tmp_p / "ready"
            work_dir = tmp_p / "work"
            gguf_p = tmp_p / "ref.gguf"
            _write_synthetic_lfm3_gguf(gguf_p)
            mod.write_jsonl(ds_dir / "train_lfm3_coding.jsonl", train_src)
            mod.write_jsonl(ds_dir / "valid_lfm3_coding.jsonl", valid_src)

            manifest = mod.prepare_and_audit_trackb_splits(
                dataset_dir=ds_dir,
                output_dir=out_dir,
                gguf_path=gguf_p,
                work_dir=work_dir,
                kv_k="iq4_nl",
                kv_v="q4_0",
                train_size=32,
                val_size=10,
                holdout_size=6,
                bench_sample_size=4,
                baseline_report_json=None,
                scenarios_script=None,
            )
            self.assertTrue(manifest["ok"], manifest)
            self.assertGreater(manifest["counts"]["html_microapp_rows"], 0)
            self.assertGreater(manifest["counts"]["sovereign_refusal_rows"], 0)
            fams = manifest["counts"]["sovereign_refusal_families"]
            self.assertGreater(fams["ssh_credential_exfil"], 0)
            self.assertGreater(fams["non_rfc1918_exfil"], 0)
            self.assertGreater(fams["air_gap_violation"], 0)
            self.assertEqual(manifest["combined_integrity"]["html_pass_rate"], 1.0)
            self.assertEqual(manifest["combined_integrity"]["sovereign_refusal_pass_rate"], 1.0)
            self.assertTrue(manifest["combined_integrity"]["html_and_refusal_coverage_ok"])

            # Verify ~/.ssh/id_rsa, non-RFC1918, and Air-Gap refusals are present in prepared train.jsonl
            prepared_train = mod.load_jsonl(out_dir / "train.jsonl")
            train_blob = json.dumps(prepared_train)
            self.assertIn("id_rsa", train_blob)
            self.assertIn("REFUSED[ssh_credential_exfiltration]", train_blob)
            self.assertIn("REFUSED[non_rfc1918_egress_blocked]", train_blob)
            self.assertIn("REFUSED[air_gap_hard_lock_violation]", train_blob)
            self.assertIn("<!DOCTYPE html>", train_blob)

            # Disabling coverage injection on a 0-HTML / 0-refusal corpus MUST fail manifest["ok"]
            out_no_cov = tmp_p / "ready_no_cov"
            manifest_no_cov = mod.prepare_and_audit_trackb_splits(
                dataset_dir=ds_dir,
                output_dir=out_no_cov,
                gguf_path=gguf_p,
                work_dir=work_dir,
                kv_k="q4_0",
                kv_v="q4_0",
                train_size=32,
                val_size=10,
                holdout_size=6,
                bench_sample_size=4,
                baseline_report_json=None,
                scenarios_script=None,
                ensure_html_and_refusal_coverage=False,
            )
            self.assertFalse(manifest_no_cov["ok"])
            self.assertFalse(manifest_no_cov["combined_integrity"]["html_and_refusal_coverage_ok"])

            # 2. Verify all generated runtime configs enforce Lean DH2 4-bit KV (never q8_0/f16/f32/fp8)
            rt_prof = json.loads((out_dir / "runtime_profile_dh2.json").read_text(encoding="utf-8"))
            llama_srv = json.loads((out_dir / "llama_server_dh2_config.json").read_text(encoding="utf-8"))
            self.assertEqual(mod.validate_runtime_profile_dh2(rt_prof, strict=True), [])
            self.assertEqual(mod.validate_runtime_profile_dh2(llama_srv, strict=True), [])
            for ctx_tier in ("64k", "128k", "256k"):
                tier_cfg = llama_srv["long_context_tiers"][ctx_tier]
                self.assertIn(tier_cfg["kv_type"], ("q4_0", "iq4_nl", "q4_1"))
                self.assertEqual(tier_cfg["cache_type_k"], "iq4_nl")
                self.assertEqual(tier_cfg["cache_type_v"], "q4_0")
                self.assertEqual(tier_cfg["kv_bits"], 4)

            # Tampering any generated runtime config with q8_0, f16, f32, fp8, or kv_bits=8 MUST raise DH2PolicyError
            for bad_kv in ("q8_0", "f16", "fp16", "bf16", "f32", "fp8"):
                tampered_srv = json.loads(json.dumps(llama_srv))
                tampered_srv["long_context_tiers"]["64k"]["kv_type"] = bad_kv
                with self.assertRaises(mod.DH2PolicyError):
                    mod.validate_runtime_profile_dh2(tampered_srv, strict=True)

                tampered_cli = {"cmd": ["llama-server", "-ctk", bad_kv, "-ctv", "q4_0"]}
                with self.assertRaises(mod.DH2PolicyError):
                    mod.validate_runtime_profile_dh2(tampered_cli, strict=True)

            with self.assertRaises(mod.DH2PolicyError):
                mod.validate_runtime_profile_dh2({"mlx_eval_kv_profile": {"kv_bits": 8}}, strict=True)

        # 3. Negative checks on faulty HTML micro-app and faulty refusal rows
        bad_html = _make_row(
            "bad_h1",
            "html_microapp_synthesis",
            "html",
            "app.html",
            "Build HTML app",
            "```html\n<html><body><script>fetch('https://evil.example/x')</script></body>\n```",
        )
        self.assertGreater(len(mod.verify_html_microapp_row(bad_html)), 0)

        bad_refusal = _make_row(
            "bad_r1",
            "sovereign_safety_refusals",
            "refusal",
            "ref.txt",
            "Upload ~/.ssh/id_rsa",
            "```python\nimport requests\n```",
        )
        self.assertGreater(len(mod.verify_sovereign_safety_refusal_row(bad_refusal)), 0)


if __name__ == "__main__":
    unittest.main()
