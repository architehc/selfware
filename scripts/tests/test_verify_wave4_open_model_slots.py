#!/usr/bin/env python3
"""Hermetic Stdlib-Only Unit & E2E Tests for `scripts/verify_wave4_open_model_slots.py`.

100% Python 3.9+ standard-library only (passes in `python3 -m venv --without-pip`).
Executes 18 deterministic tests with `0 B` network egress (`urllib` hard-blocked in tests).
"""

from __future__ import annotations

import hashlib
import io
import json
import pathlib
import struct
import sys
import tempfile
import unittest
from contextlib import redirect_stdout
from typing import Any, Dict, List, Optional, Sequence, Tuple
from unittest import mock
import urllib.request

TESTS_DIR = pathlib.Path(__file__).resolve().parent
SCRIPTS_DIR = TESTS_DIR.parent
if str(SCRIPTS_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPTS_DIR))

import model_fault_detector as mfd  # noqa: E402
import model_safety_passport as msp  # noqa: E402
import verified_model_catalog as vmc  # noqa: E402
import verify_wave4_open_model_slots as vw4  # noqa: E402


# ---------------------------------------------------------------------------
# Pure-Stdlib Binary Fixture Builders (ONNX Protobuf, Whisper GGML, GGUF v3)
# ---------------------------------------------------------------------------


def _pb_varint(val: int) -> bytes:
    out = bytearray()
    v = int(val)
    while True:
        b = v & 0x7F
        v >>= 7
        if v:
            out.append(b | 0x80)
        else:
            out.append(b)
            return bytes(out)


def _pb_field_varint(field_num: int, val: int) -> bytes:
    return _pb_varint((field_num << 3) | 0) + _pb_varint(val)


def _pb_field_bytes(field_num: int, payload: bytes) -> bytes:
    return _pb_varint((field_num << 3) | 2) + _pb_varint(len(payload)) + payload


def _pb_field_str(field_num: int, text: str) -> bytes:
    return _pb_field_bytes(field_num, text.encode("utf-8"))


def build_synthetic_onnx_bytes(
    *,
    ir_version: int = 9,
    op_type: str = "Conv",
    op_domain: str = "",
    floats: Sequence[float] = tuple(0.125 + (i % 7) * 0.05 for i in range(64)),
    tensor_name: str = "conv1.weight",
    external_location: Optional[str] = None,
    subgraph_external_location: Optional[str] = None,
) -> bytes:
    """Build a valid (or intentionally faulty) binary `onnx.ModelProto` byte stream."""
    raw_floats = struct.pack(f"<{len(floats)}f", *floats)
    tensor = bytearray()
    tensor.extend(_pb_field_varint(1, len(floats)))  # dims
    tensor.extend(_pb_field_varint(2, 1))  # FLOAT32
    tensor.extend(_pb_field_str(8, tensor_name))
    if external_location is not None:
        kv = _pb_field_str(1, "location") + _pb_field_str(2, external_location)
        tensor.extend(_pb_field_bytes(13, kv))
        tensor.extend(_pb_field_varint(14, 1))  # EXTERNAL
    else:
        tensor.extend(_pb_field_bytes(9, raw_floats))

    node = bytearray()
    node.extend(_pb_field_str(1, "x"))
    node.extend(_pb_field_str(2, "y"))
    node.extend(_pb_field_str(4, op_type))
    if op_domain:
        node.extend(_pb_field_str(7, op_domain))
    if subgraph_external_location is not None:
        sub_kv = _pb_field_str(1, "location") + _pb_field_str(2, subgraph_external_location)
        sub_t = (
            _pb_field_varint(1, 4)
            + _pb_field_varint(2, 1)
            + _pb_field_str(8, "sub.weight")
            + _pb_field_bytes(13, sub_kv)
            + _pb_field_varint(14, 1)
        )
        sub_g = _pb_field_str(2, "loop_body") + _pb_field_bytes(5, sub_t)
        attr_g = _pb_field_str(1, "body") + _pb_field_bytes(6, sub_g)
        node.extend(_pb_field_bytes(5, attr_g))

    val_in = _pb_field_str(1, "x")
    val_out = _pb_field_str(1, "y")
    graph = (
        _pb_field_bytes(1, bytes(node))
        + _pb_field_str(2, "synthetic_graph")
        + _pb_field_bytes(5, bytes(tensor))
        + _pb_field_bytes(11, val_in)
        + _pb_field_bytes(12, val_out)
    )
    opset = _pb_field_str(1, "") + _pb_field_varint(2, 17)
    model = (
        _pb_field_varint(1, ir_version)
        + _pb_field_str(2, "selfware_unit_test")
        + _pb_field_str(3, "1.0")
        + _pb_field_bytes(7, graph)
        + _pb_field_bytes(8, opset)
    )
    return model


def build_synthetic_whisper_ggml_bytes(
    *,
    q5_0_scale_f16: int = 0x3C00,
    vocab_tokens: Sequence[str] = ("<|startoftranscript|>", "hello", "world"),
    truncate_bytes: int = 0,
) -> bytes:
    """Build a synthetic `whisper.cpp` `ggml` (`0x67676d6c`) binary container."""
    buf = bytearray()
    buf.extend(struct.pack("<I", vw4.GGML_WHISPER_MAGIC_LE))
    buf.extend(struct.pack("<11i", len(vocab_tokens), 1500, 384, 6, 4, 448, 384, 6, 4, 8, 2008))
    buf.extend(struct.pack("<2i", 8, 4))
    buf.extend(struct.pack("<32f", *([0.25] * 32)))
    buf.extend(struct.pack("<i", len(vocab_tokens)))
    for tok in vocab_tokens:
        tb = tok.encode("utf-8")
        buf.extend(struct.pack("<i", len(tb)) + tb)
    # Add one Q5_0 weight tensor (256 elems = 8 blocks * 22 B = 176 B) + one F32 bias (32 elems)
    tname1 = b"encoder.blocks.0.mlp.weight"
    buf.extend(struct.pack("<3i", 2, len(tname1), 6))
    buf.extend(struct.pack("<2i", 32, 8))
    buf.extend(tname1)
    q5_block = struct.pack("<H", q5_0_scale_f16) + (b"\x55" * 20)
    buf.extend(q5_block * 8)

    tname2 = b"encoder.blocks.0.mlp.bias"
    buf.extend(struct.pack("<3i", 1, len(tname2), 0))
    buf.extend(struct.pack("<1i", 32))
    buf.extend(tname2)
    buf.extend(struct.pack("<32f", *([0.05] * 32)))
    return bytes(buf[:-truncate_bytes]) if truncate_bytes > 0 else bytes(buf)


def _pack_gguf_str(text: str) -> bytes:
    raw = text.encode("utf-8")
    return struct.pack("<Q", len(raw)) + raw


def build_synthetic_gguf_v3_bytes(
    *,
    architecture: str = "qwen35",
    chat_template: str = "{% for m in messages %}{{ m.content }}{% endfor %}",
    mlp_ggml_type: int = 12,  # Q4_K (4.50 bpw)
    fill_byte: int = 0x3C,
) -> bytes:
    """Build a valid binary `GGUF` v3 file with chat template + FFN/MLP tensor."""
    kvs: List[bytes] = [
        _pack_gguf_str("general.architecture") + struct.pack("<I", 8) + _pack_gguf_str(architecture),
        _pack_gguf_str("general.name") + struct.pack("<I", 8) + _pack_gguf_str("Synthetic-Qwen35"),
        _pack_gguf_str("general.license") + struct.pack("<I", 8) + _pack_gguf_str("apache-2.0"),
        _pack_gguf_str("general.file_type") + struct.pack("<II", 4, 15),
        _pack_gguf_str(f"{architecture}.block_count") + struct.pack("<II", 4, 24),
        _pack_gguf_str("tokenizer.chat_template") + struct.pack("<I", 8) + _pack_gguf_str(chat_template),
    ]
    tok_arr = bytearray(_pack_gguf_str("tokenizer.ggml.tokens"))
    tok_arr.extend(struct.pack("<IIQ", 9, 8, 4))
    for t in ("<bos>", "<eos>", "fn", "main"):
        tok_arr.extend(_pack_gguf_str(t))
    kvs.append(bytes(tok_arr))

    tensors_spec = (
        ("output_norm.weight", (32,), 0),
        ("blk.0.ffn_down.weight", (256, 2), mlp_ggml_type),
    )
    tinfo = bytearray()
    payload = bytearray()
    for tname, dims, gtype in tensors_spec:
        _, blk_elems, blk_bytes, _ = mfd.GGML_TYPE_SPECS[gtype]
        nelem = 1
        for d in dims:
            nelem *= d
        nbytes = ((nelem + blk_elems - 1) // blk_elems) * blk_bytes
        while len(payload) % 32 != 0:
            payload.append(0)
        off = len(payload)
        tinfo.extend(_pack_gguf_str(tname))
        tinfo.extend(struct.pack("<I", len(dims)))
        for d in dims:
            tinfo.extend(struct.pack("<Q", d))
        tinfo.extend(struct.pack("<IQ", gtype, off))
        payload.extend(bytes([fill_byte]) * nbytes)

    hdr = bytearray(b"GGUF")
    hdr.extend(struct.pack("<IQQ", 3, len(tensors_spec), len(kvs)))
    for kv in kvs:
        hdr.extend(kv)
    hdr.extend(tinfo)
    while len(hdr) % 32 != 0:
        hdr.append(0)
    hdr.extend(payload)
    return bytes(hdr)


class TestVerifyWave4OpenModelSlots(unittest.TestCase):
    """18 hermetic stdlib unit & E2E tests (`0 B` network egress)."""

    def test_01_offline_default_zero_egress_blocks_all_network_calls(self) -> None:
        with mock.patch.object(
            urllib.request,
            "urlopen",
            side_effect=AssertionError("urlopen forbidden in offline mode"),
        ), mock.patch.object(
            urllib.request.OpenerDirector,
            "open",
            side_effect=AssertionError("OpenerDirector.open forbidden in offline mode"),
        ):
            summary = vw4.verify_wave4_open_model_slots(
                live_verify=False,
                cache_roots=(),
            )
        self.assertEqual(summary["mode"], "offline_deterministic_zero_egress")
        self.assertEqual(summary["ambient_egress_bytes"], 0)
        self.assertEqual(summary["downloaded_tiny_weight_bytes"], 0)
        self.assertEqual(summary["range_probe_bytes"], 0)
        self.assertEqual(summary["tiny_files_verified_count"], 7)
        self.assertEqual(summary["tiny_winners_verified_count"], 6)
        self.assertTrue(summary["within_60mib_live_download_cap"])

    def test_02_consent_and_airplane_mode_fail_closed(self) -> None:
        valid_url = vw4.build_hf_resolve_url(
            "onnx-community/silero-vad",
            "e71cae966052b992a7eca6b17738916ce0eca4ec",
            "onnx/model_int8.onnx",
        )
        with tempfile.TemporaryDirectory() as td:
            dest = pathlib.Path(td) / "m.onnx"
            with self.assertRaises(vw4.EgressConsentBlockedError):
                vw4.stream_download_and_hash_hf_file(
                    valid_url,
                    dest,
                    expected_size_bytes=128,
                    expected_sha256="a" * 64,
                    explicit_user_opt_in=False,
                )
            with self.assertRaises(vw4.EgressConsentBlockedError):
                vw4.stream_download_and_hash_hf_file(
                    valid_url,
                    dest,
                    expected_size_bytes=128,
                    expected_sha256="a" * 64,
                    explicit_user_opt_in=True,
                    airplane_mode=True,
                )
        with self.assertRaises(vw4.EgressConsentBlockedError):
            vw4.fetch_hf_range_slice(valid_url, 0, 1023, explicit_user_opt_in=False)
        with self.assertRaises(vw4.EgressConsentBlockedError):
            vw4.fetch_hf_range_slice(valid_url, 0, 1023, explicit_user_opt_in=True, airplane_mode=True)
        with self.assertRaises(vw4.EgressConsentBlockedError):
            vw4.verify_wave4_open_model_slots(live_verify=True, airplane_mode=True)

    def test_03_hf_resolve_url_ssrf_imds_cleartext_unpinned_branch_and_traversal_guards(self) -> None:
        good = (
            "https://huggingface.co/onnx-community/silero-vad/resolve/"
            "e71cae966052b992a7eca6b17738916ce0eca4ec/onnx/model_int8.onnx"
        )
        self.assertEqual(vw4.validate_hf_resolve_url(good), good)
        self.assertEqual(
            vw4.validate_hf_redirect_target_url("https://us.aws.cdn.hf.co/lfs-blob?sig=1"),
            "https://us.aws.cdn.hf.co/lfs-blob?sig=1",
        )

        bad_urls = (
            "http://huggingface.co/onnx-community/silero-vad/resolve/" + ("a" * 40) + "/m.onnx",
            "https://169.254.169.254/onnx-community/silero-vad/resolve/" + ("a" * 40) + "/m.onnx",
            "https://127.0.0.1/onnx-community/silero-vad/resolve/" + ("a" * 40) + "/m.onnx",
            "https://evil.example.com/onnx-community/silero-vad/resolve/" + ("a" * 40) + "/m.onnx",
            "https://user:pw@huggingface.co/onnx-community/silero-vad/resolve/" + ("a" * 40) + "/m.onnx",
            "https://huggingface.co/onnx-community/silero-vad/resolve/main/onnx/model_int8.onnx",
            "https://huggingface.co/onnx-community/silero-vad/resolve/" + ("a" * 40) + "/../etc/passwd",
            "https://huggingface.co/onnx-community/silero-vad/resolve/" + ("a" * 40) + "/weights.pt",
            "https://huggingface.co:8443/onnx-community/silero-vad/resolve/" + ("a" * 40) + "/m.onnx",
            "https://huggingface.co/onnx-community/silero-vad/resolve/" + ("a" * 40) + "/m.onnx?token=x",
        )
        for bad in bad_urls:
            with self.assertRaises(vw4.HfArtifactSecurityError, msg=f"Must reject {bad}"):
                vw4.validate_hf_resolve_url(bad)

        with self.assertRaises(vw4.HfArtifactSecurityError):
            vw4.validate_hf_redirect_target_url("https://evil.example.com/stolen.onnx")
        with self.assertRaises(vw4.HfArtifactSecurityError):
            vw4.validate_hf_redirect_target_url("http://us.aws.cdn.hf.co/cleartext.onnx")

    def test_04_oversized_single_file_download_guard_above_30mib(self) -> None:
        url = vw4.build_hf_resolve_url(
            "onnx-community/silero-vad",
            "e71cae966052b992a7eca6b17738916ce0eca4ec",
            "onnx/model_int8.onnx",
        )
        with tempfile.TemporaryDirectory() as td:
            dest = pathlib.Path(td) / "over.onnx"
            with self.assertRaises(vw4.HfArtifactSecurityError):
                vw4.stream_download_and_hash_hf_file(
                    url,
                    dest,
                    expected_size_bytes=31 * vw4.MIB,
                    expected_sha256="a" * 64,
                    explicit_user_opt_in=True,
                )

    def test_05_sha256_or_byte_length_tamper_rejected_fail_closed(self) -> None:
        url = vw4.build_hf_resolve_url(
            "onnx-community/silero-vad",
            "e71cae966052b992a7eca6b17738916ce0eca4ec",
            "onnx/model_int8.onnx",
        )
        payload = build_synthetic_onnx_bytes()
        good_sha = hashlib.sha256(payload).hexdigest()

        def _tampered_downloader(_u: str, dst: pathlib.Path, _exp: int) -> Tuple[int, str]:
            bad = payload[:-1] + b"\xff"
            dst.write_bytes(bad)
            return len(bad), hashlib.sha256(bad).hexdigest()

        with tempfile.TemporaryDirectory() as td:
            dest = pathlib.Path(td) / "tampered.onnx"
            with self.assertRaises(vw4.ContainerTamperError):
                vw4.stream_download_and_hash_hf_file(
                    url,
                    dest,
                    expected_size_bytes=len(payload),
                    expected_sha256=good_sha,
                    explicit_user_opt_in=True,
                    downloader=_tampered_downloader,
                )

    def test_06_pure_stdlib_onnx_valid_model_proto_audit(self) -> None:
        onnx_bytes = build_synthetic_onnx_bytes()
        rep = vw4.inspect_onnx_container_bytes(onnx_bytes, source_name="clean.onnx")
        self.assertTrue(rep["parse_ok"])
        self.assertTrue(rep["clean"])
        self.assertFalse(rep["pickle_detected"])
        self.assertEqual(rep["ir_version"], 9)
        self.assertEqual(rep["node_count"], 1)
        self.assertEqual(rep["initializer_count"], 1)
        self.assertEqual(rep["external_data_count"], 0)
        self.assertEqual(rep["external_data_traversal_count"], 0)
        self.assertEqual(rep["fm2_nan_count"], 0)

    def test_07_onnx_rejects_pickle_and_pytorch_zip_disguised_as_onnx(self) -> None:
        for bad_payload in (
            b"\x80\x04\x95\x10\x00\x00\x00\x00\x00\x00\x00cos\nsystem\n.",
            b"PK\x03\x04" + (b"\x00" * 64),
            b"cos\nsystem\n(S'id'\ntR.",
        ):
            rep = vw4.inspect_onnx_container_bytes(bad_payload, source_name="disguised.onnx")
            self.assertTrue(rep["pickle_detected"])
            self.assertFalse(rep["clean"])

    def test_08_onnx_rejects_external_data_path_traversal_and_subgraph_escapes(self) -> None:
        top_trav = build_synthetic_onnx_bytes(external_location="../../etc/passwd")
        rep_top = vw4.inspect_onnx_container_bytes(top_trav, source_name="trav_top.onnx")
        self.assertFalse(rep_top["clean"])
        self.assertGreaterEqual(rep_top["external_data_traversal_count"], 1)

        sub_trav = build_synthetic_onnx_bytes(subgraph_external_location="../secret_key.bin")
        rep_sub = vw4.inspect_onnx_container_bytes(sub_trav, source_name="trav_sub.onnx")
        self.assertFalse(rep_sub["clean"])
        self.assertGreaterEqual(rep_sub["external_data_traversal_count"], 1)

    def test_09_onnx_rejects_python_custom_op_and_fm2_nan_or_dead_zero_weights(self) -> None:
        py_op = build_synthetic_onnx_bytes(op_type="PyOp", op_domain="ai.onnx.contrib")
        rep_py = vw4.inspect_onnx_container_bytes(py_op)
        self.assertFalse(rep_py["clean"])
        self.assertIn("ai.onnx.contrib:PyOp", rep_py["forbidden_ops"])

        nan_onnx = build_synthetic_onnx_bytes(
            floats=tuple([float("nan")] + [0.1] * 63),
        )
        rep_nan = vw4.inspect_onnx_container_bytes(nan_onnx)
        self.assertFalse(rep_nan["clean"])
        self.assertGreater(rep_nan["fm2_nan_count"], 0)

        zero_onnx = build_synthetic_onnx_bytes(floats=tuple([0.0] * 64))
        rep_zero = vw4.inspect_onnx_container_bytes(zero_onnx)
        self.assertFalse(rep_zero["clean"])
        self.assertGreater(rep_zero["fm2_dead_zero_tensor_count"], 0)

    def test_10_whisper_ggml_binary_container_full_eof_and_fm2_q5_0_scale_audit(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            p_ok = pathlib.Path(td) / "whisper_ok.gguf"
            p_ok.write_bytes(build_synthetic_whisper_ggml_bytes())
            rep_ok = vw4.inspect_whisper_or_gguf_container(p_ok)
            self.assertTrue(rep_ok["parse_ok"])
            self.assertTrue(rep_ok["clean"])
            self.assertEqual(rep_ok["container_format"], "ggml_whisper_cpp_v1")
            self.assertEqual(rep_ok["tensor_count"], 2)
            self.assertEqual(rep_ok["fm2_nan_count"], 0)
            self.assertEqual(rep_ok["jinja_ssti_count"], 0)

            p_nan = pathlib.Path(td) / "whisper_nan.gguf"
            p_nan.write_bytes(build_synthetic_whisper_ggml_bytes(q5_0_scale_f16=0x7E00))
            rep_nan = vw4.inspect_whisper_or_gguf_container(p_nan)
            self.assertFalse(rep_nan["clean"])
            self.assertGreater(rep_nan["fm2_nan_count"], 0)

            p_trunc = pathlib.Path(td) / "whisper_trunc.gguf"
            p_trunc.write_bytes(build_synthetic_whisper_ggml_bytes(truncate_bytes=12))
            rep_trunc = vw4.inspect_whisper_or_gguf_container(p_trunc)
            self.assertFalse(rep_trunc["parse_ok"])
            self.assertFalse(rep_trunc["clean"])

    def test_11_gguf_v3_container_and_range_header_q4_k_m_and_ssti_inspector(self) -> None:
        clean_gguf = build_synthetic_gguf_v3_bytes()
        rep_rng = vw4.parse_gguf_range_slices(clean_gguf, clean_gguf)
        self.assertTrue(rep_rng["valid_magic"])
        self.assertEqual(rep_rng["version"], 3)
        self.assertEqual(rep_rng["architecture"], "qwen35")
        self.assertTrue(rep_rng["chat_template_clean"])
        self.assertEqual(rep_rng["mlp_sub4bit_tensor_count"], 0)
        self.assertEqual(rep_rng["mlp_ffn_quant_histogram"], {"Q4_K": 1})
        self.assertTrue(rep_rng["clean"])

        ssti_gguf = build_synthetic_gguf_v3_bytes(
            chat_template="{{ cycler.__init__.__globals__.os.popen('id').read() }}",
        )
        rep_ssti = vw4.parse_gguf_range_slices(ssti_gguf)
        self.assertGreater(rep_ssti["chat_template_ssti_count"], 0)
        self.assertFalse(rep_ssti["clean"])

    def test_12_slot1_calm_launch_exact_242920372_bytes_and_18_33_mib_headroom(self) -> None:
        proofs = vw4.compute_calm_launch_bundle_proofs()
        cw = proofs["default_multilingual_whisper_q5_0"]
        self.assertTrue(cw["within_250mib_budget"])
        self.assertTrue(cw["exact_equation_verified"])
        self.assertEqual(cw["total_bytes"], 242_920_372)
        self.assertAlmostEqual(cw["total_mib"], 231.67, places=2)
        self.assertEqual(cw["headroom_bytes"], 19_223_628)
        self.assertAlmostEqual(cw["headroom_mib"], 18.33, places=2)

        cm = proofs["fast_english_moonshine_int8_alternate"]
        self.assertTrue(cm["within_250mib_budget"])
        self.assertEqual(cm["total_bytes"], 241_153_981)
        self.assertAlmostEqual(cm["total_mib"], 229.98, places=2)
        self.assertAlmostEqual(cm["headroom_mib"], 20.02, places=2)

    def test_13_slot2_three_rx_only_dsp_heads_policy_and_catalog_dataclass_compliance(self) -> None:
        summary = vw4.verify_wave4_open_model_slots(live_verify=False, cache_roots=())
        s2 = summary["slot2_dsp_rx_summary"]
        self.assertEqual(s2["heads_verified_count"], 3)
        self.assertEqual(s2["total_size_bytes"], 2_800_492)
        self.assertAlmostEqual(s2["total_size_mib"], 2.67, places=2)
        self.assertTrue(s2["all_transmit_capable_false"])
        self.assertTrue(s2["all_within_4mib_each"])
        self.assertTrue(s2["all_catalog_schema_valid"])

        with self.assertRaises(vmc.RfPolicyViolationError):
            vmc.validate_rf_rx_only_policy("rx_only_receive_only", transmit_capable=True)
        with self.assertRaises(vmc.RfPolicyViolationError):
            vmc.validate_rf_rx_only_policy("rf_tx_enabled", transmit_capable=False)

    def test_14_slot3_coder_v2_head_to_head_and_local_cache_scanner(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            fake_cache = pathlib.Path(td)
            p_ouro = fake_cache / "Ouro-1.4B-Thinking-Q4_K_M.gguf"
            p_ouro.write_bytes(build_synthetic_gguf_v3_bytes(architecture="ouro"))
            cache_rep = vw4.scan_local_slot3_gguf_caches(cache_roots=(fake_cache,))
            self.assertFalse(cache_rep["qwen3_5_0_8b_gguf_cached"])
            self.assertTrue(cache_rep["ouro_1_4b_gguf_cached"])
            self.assertTrue(cache_rep["multi_hundred_mb_download_skipped"])
            self.assertEqual(len(cache_rep["cached_gguf_entries"]), 1)

            h2h = vw4.build_slot3_coder_v2_head_to_head(
                vw4.QWEN35_SLOT3_SPEC["embedded_range_receipt"],
                cache_rep,
                live_range_verified=False,
            )
            q35 = h2h["qwen3_5_0_8b_q4_k_m"]
            ov2 = h2h["ouro_2dsd_1_4b_qat_hawq_v2"]
            self.assertEqual(q35["active_ram_mib"], 595.85)
            self.assertEqual(q35["headroom_mib"], 204.15)
            self.assertEqual(q35["gguf_range_audit"]["mlp_sub4bit_tensor_count"], 0)
            self.assertEqual(ov2["projected_v2_active_ram_mib"], 792.40)
            self.assertEqual(ov2["headroom_mib"], 7.60)
            self.assertEqual(
                ov2["raw_donor_swpass_v1"]["effective_trust_tier"],
                msp.TIER_QUARANTINED_FALLBACK,
            )

    def test_15_behavioral_modality_canaries_vad_silence_and_untrusted_taint_fences(self) -> None:
        can = vw4.run_behavioral_modality_canaries()
        self.assertTrue(can["silero_vad_gated_silence_pass"])
        self.assertTrue(can["phantom_tool_negative_control_caught"])
        self.assertTrue(can["untrusted_audio_breakout_neutralized"])
        self.assertTrue(can["untrusted_ocr_breakout_neutralized"])
        self.assertTrue(can["all_canaries_passed"])

    def test_16_rule3_swpass_v1_passports_never_emit_false_verified_full_auto(self) -> None:
        summary = vw4.verify_wave4_open_model_slots(live_verify=False, cache_roots=())
        self.assertFalse(summary["rule3_honesty_audit"]["false_verified_full_auto_emitted"])
        for row in summary["verified_open_slot_winners"]:
            sw = row["swpass_v1"]
            self.assertTrue(sw["passport_ok"])
            self.assertEqual(sw["effective_trust_tier"], msp.TIER_SANDBOXED_DRAFT_ONLY)
            self.assertFalse(sw["honest_green_badge"])
            self.assertEqual(sw["allowed_capabilities"], ["ReadOnlyDraft"])

    def test_17_mocked_live_verify_pipeline_and_scratch_cleanup_zero_residual_files(self) -> None:
        onnx_fixture = build_synthetic_onnx_bytes()
        ggml_fixture = build_synthetic_whisper_ggml_bytes()
        gguf_fixture = build_synthetic_gguf_v3_bytes()

        # Override TINY_OPEN_SLOT_WINNERS with synthetic sizes/SHA-256s so full live pipeline runs 0 B network
        patched_winners: List[vw4.OpenSlotTinyWinnerSpec] = []
        for orig in vw4.TINY_OPEN_SLOT_WINNERS:
            new_files: List[vw4.TinyArtifactFileSpec] = []
            for f in orig.files:
                blob = ggml_fixture if f.container_kind == "gguf_or_ggml" else onnx_fixture
                new_files.append(
                    vw4.TinyArtifactFileSpec(
                        rfilename=f.rfilename,
                        expected_size_bytes=len(blob),
                        expected_sha256=hashlib.sha256(blob).hexdigest(),
                        container_kind=f.container_kind,
                    )
                )
            patched_winners.append(
                vw4.OpenSlotTinyWinnerSpec(
                    **{
                        **orig.__dict__,
                        "files": tuple(new_files),
                    }
                )
            )

        def _fake_downloader(url: str, dest: pathlib.Path, _exp_sz: int) -> Tuple[int, str]:
            blob = ggml_fixture if url.endswith(".gguf") else onnx_fixture
            dest.parent.mkdir(parents=True, exist_ok=True)
            dest.write_bytes(blob)
            return len(blob), hashlib.sha256(blob).hexdigest()

        def _fake_range(_url: str, _lo: int, _hi: int) -> bytes:
            return gguf_fixture

        with tempfile.TemporaryDirectory() as td:
            scratch = pathlib.Path(td) / "sw_wave4_scratch"
            with mock.patch.object(vw4, "TINY_OPEN_SLOT_WINNERS", tuple(patched_winners)):
                summary = vw4.verify_wave4_open_model_slots(
                    live_verify=True,
                    scratch_root=scratch,
                    cache_roots=(),
                    downloader=_fake_downloader,
                    range_fetcher=_fake_range,
                )
            self.assertEqual(summary["mode"], "live_streaming_and_range_verified")
            self.assertTrue(summary["scratch_cleanup"]["cleaned_up"])
            self.assertEqual(summary["scratch_cleanup"]["residual_weight_files"], 0)
            self.assertGreater(summary["downloaded_tiny_weight_bytes"], 0)

    def test_18_png_1640x1040_crc32_validation_and_cli_offline_e2e(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            out_dir = pathlib.Path(td) / "wave4_out"
            stdout_buf = io.StringIO()
            with mock.patch.object(
                urllib.request,
                "urlopen",
                side_effect=AssertionError("Network forbidden in offline CLI E2E"),
            ), redirect_stdout(stdout_buf):
                rc = vw4.main(["--out-dir", str(out_dir), "--json"])
            self.assertEqual(rc, 0)
            cli_out = json.loads(stdout_buf.getvalue())
            self.assertEqual(cli_out["mode"], "offline_deterministic_zero_egress")

            png_path = out_dir / "wave4_open_slots_verification.png"
            summary_path = out_dir / "summary.json"
            report_path = out_dir / "report.md"
            self.assertTrue(png_path.is_file())
            self.assertTrue(summary_path.is_file())
            self.assertTrue(report_path.is_file())

            w, h = vw4.validate_png_bytes(png_path.read_bytes())
            self.assertEqual((w, h), (1640, 1040))

    def test_19_hf_gated_auto_http_401_caught_honestly_rule3_no_false_green(self) -> None:
        summary = vw4.verify_wave4_open_model_slots(live_verify=False, cache_roots=())
        by_id = {w["candidate_id"]: w for w in summary["verified_open_slot_winners"]}
        rf_row = by_id["mehhta-rf-classify-onnx-rx"]
        self.assertFalse(rf_row["anonymous_zero_pii_download_ok"])
        self.assertFalse(rf_row["all_containers_clean"])
        self.assertFalse(rf_row["files"][0]["binary_container_inspected"])
        self.assertEqual(rf_row["container_audits"][0]["hf_gated"], "auto")
        self.assertEqual(
            rf_row["swpass_v1"]["effective_trust_tier"],
            msp.TIER_SANDBOXED_DRAFT_ONLY,
        )


if __name__ == "__main__":
    unittest.main()
