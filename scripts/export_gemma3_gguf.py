#!/usr/bin/env python3
"""Fuse MLX LoRA adapters and export Gemma3/FunctionGemma 270M to GGUF v3 + Q8_0/Q6_K.

CI-parity safe: starts with `from __future__ import annotations` and keeps all
ML/HF/numpy imports (`mlx`, `mlx_lm`, `numpy`) strictly lazy inside execution
helpers so `python3 -I` and bare-venv `unittest` checks pass without optional deps.
"""

from __future__ import annotations

import argparse
import json
import os
from pathlib import Path
import shutil
import stat
import struct
import subprocess
import sys
import tempfile
from typing import Any, Dict, List, Optional, Sequence, Tuple


REPO_ROOT = Path(__file__).resolve().parents[1]
DISK_GUARD_SCRIPT = REPO_ROOT / "scripts" / "disk_guard.sh"
MIN_FREE_DISK_MB = 204800
DEFAULT_BASELINE_GGUF = (
    Path.home()
    / "Library"
    / "Application Support"
    / "selfware"
    / "boot"
    / "functiongemma-270m-it-UD-Q6_K_XL.gguf"
)
DEFAULT_LLAMA_QUANTIZE = Path("/opt/homebrew/bin/llama-quantize")

GGUF_MAGIC = b"GGUF"
GGUF_VERSION = 3
DEFAULT_GGUF_ALIGNMENT = 32

# GGUF KV Value Types
GGUF_TYPE_UINT8 = 0
GGUF_TYPE_INT8 = 1
GGUF_TYPE_UINT16 = 2
GGUF_TYPE_INT16 = 3
GGUF_TYPE_UINT32 = 4
GGUF_TYPE_INT32 = 5
GGUF_TYPE_FLOAT32 = 6
GGUF_TYPE_BOOL = 7
GGUF_TYPE_STRING = 8
GGUF_TYPE_ARRAY = 9
GGUF_TYPE_UINT64 = 10
GGUF_TYPE_INT64 = 11
GGUF_TYPE_FLOAT64 = 12

# GGML Tensor Dtypes
GGML_TYPE_F32 = 0
GGML_TYPE_F16 = 1
GGML_TYPE_Q4_0 = 2
GGML_TYPE_Q8_0 = 8
GGML_TYPE_Q6_K = 14
GGML_TYPE_BF16 = 30

# Exact GGML block geometry `(block_elems, block_bytes)` matching `src/engine/gguf_preflight.rs`
_GGML_BLOCK_GEOMETRY: Dict[int, Tuple[int, int]] = {
    0: (1, 4),      # F32
    1: (1, 2),      # F16
    2: (32, 18),    # Q4_0
    3: (32, 20),    # Q4_1
    6: (32, 22),    # Q5_0
    7: (32, 24),    # Q5_1
    8: (32, 34),    # Q8_0
    9: (32, 36),    # Q8_1
    10: (256, 84),  # Q2_K
    11: (256, 110), # Q3_K
    12: (256, 144), # Q4_K
    13: (256, 176), # Q5_K
    14: (256, 210), # Q6_K
    15: (256, 292), # Q8_K
    20: (32, 18),   # IQ4_NL
    23: (256, 136), # IQ4_XS
    30: (1, 2),     # BF16
}


def ggml_tensor_nbytes(dims: Sequence[int], ttype: int) -> int:
    """Compute exact serialized byte length for a GGML tensor, validating type & block divisibility."""
    geom = _GGML_BLOCK_GEOMETRY.get(int(ttype))
    if geom is None:
        raise ValueError(f"Unsupported GGML tensor type: {ttype}")
    block_elems, block_bytes = geom
    if any(int(d) < 0 for d in dims):
        raise ValueError(f"Negative tensor dimension in dims={list(dims)}")
    if not dims:
        return 0
    if block_elems > 1 and int(dims[0]) % block_elems != 0:
        raise ValueError(
            f"Tensor dims[0]={dims[0]} not divisible by block size {block_elems} for ttype={ttype}"
        )
    elements = 1
    for d in dims:
        elements *= int(d)
    if elements == 0:
        return 0
    n_blocks = (elements + block_elems - 1) // block_elems
    return n_blocks * block_bytes

# GGUF file_type enum values
GGUF_FILE_TYPE_F32 = 0
GGUF_FILE_TYPE_F16 = 1
GGUF_FILE_TYPE_BF16 = 32

_SCALAR_STRUCT_FMT: Dict[int, str] = {
    GGUF_TYPE_UINT8: "<B",
    GGUF_TYPE_INT8: "<b",
    GGUF_TYPE_UINT16: "<H",
    GGUF_TYPE_INT16: "<h",
    GGUF_TYPE_UINT32: "<I",
    GGUF_TYPE_INT32: "<i",
    GGUF_TYPE_FLOAT32: "<f",
    GGUF_TYPE_BOOL: "<?",
    GGUF_TYPE_UINT64: "<Q",
    GGUF_TYPE_INT64: "<q",
    GGUF_TYPE_FLOAT64: "<d",
}


def align_up(value: int, alignment: int = DEFAULT_GGUF_ALIGNMENT) -> int:
    if alignment <= 1:
        return value
    rem = value % alignment
    return value if rem == 0 else value + (alignment - rem)


def run_disk_guard_check(min_free_mb: int = MIN_FREE_DISK_MB) -> None:
    if not DISK_GUARD_SCRIPT.is_file():
        return
    proc = subprocess.run(
        ["bash", str(DISK_GUARD_SCRIPT), "check", "--min-free-mb", str(min_free_mb)],
        cwd=str(REPO_ROOT),
        text=True,
        capture_output=True,
        timeout=30,
    )
    if proc.returncode != 0:
        raise RuntimeError(
            f"disk_guard.sh check failed (min_free_mb={min_free_mb}): "
            f"{(proc.stdout + proc.stderr).strip()}"
        )


def build_gemma3_tensor_maps(num_layers: int = 18) -> Tuple[Dict[str, str], Dict[str, str]]:
    """Return (norm_hf_to_gguf, weight_hf_to_gguf) covering all 236 Gemma3 tensors."""
    norm_map: Dict[str, str] = {
        "model.norm.weight": "output_norm.weight",
    }
    weight_map: Dict[str, str] = {
        "model.embed_tokens.weight": "token_embd.weight",
    }
    for layer in range(num_layers):
        norm_map[f"model.layers.{layer}.input_layernorm.weight"] = f"blk.{layer}.attn_norm.weight"
        norm_map[f"model.layers.{layer}.self_attn.q_norm.weight"] = f"blk.{layer}.attn_q_norm.weight"
        norm_map[f"model.layers.{layer}.self_attn.k_norm.weight"] = f"blk.{layer}.attn_k_norm.weight"
        norm_map[f"model.layers.{layer}.post_attention_layernorm.weight"] = (
            f"blk.{layer}.post_attention_norm.weight"
        )
        norm_map[f"model.layers.{layer}.pre_feedforward_layernorm.weight"] = (
            f"blk.{layer}.ffn_norm.weight"
        )
        norm_map[f"model.layers.{layer}.post_feedforward_layernorm.weight"] = (
            f"blk.{layer}.post_ffw_norm.weight"
        )

        weight_map[f"model.layers.{layer}.self_attn.q_proj.weight"] = f"blk.{layer}.attn_q.weight"
        weight_map[f"model.layers.{layer}.self_attn.k_proj.weight"] = f"blk.{layer}.attn_k.weight"
        weight_map[f"model.layers.{layer}.self_attn.v_proj.weight"] = f"blk.{layer}.attn_v.weight"
        weight_map[f"model.layers.{layer}.self_attn.o_proj.weight"] = (
            f"blk.{layer}.attn_output.weight"
        )
        weight_map[f"model.layers.{layer}.mlp.gate_proj.weight"] = f"blk.{layer}.ffn_gate.weight"
        weight_map[f"model.layers.{layer}.mlp.up_proj.weight"] = f"blk.{layer}.ffn_up.weight"
        weight_map[f"model.layers.{layer}.mlp.down_proj.weight"] = f"blk.{layer}.ffn_down.weight"
    return norm_map, weight_map


def apply_norm_offset_f32_bytes(values: Sequence[float]) -> bytes:
    """Pure-Python helper baking Gemma3's `+1.0` RMSNorm offset into little-endian F32."""
    return b"".join(struct.pack("<f", float(v) + 1.0) for v in values)


def _read_exact(fp: Any, n: int) -> bytes:
    data = fp.read(n)
    if len(data) != n:
        raise EOFError(f"Unexpected EOF while reading GGUF: wanted {n} bytes, got {len(data)}")
    return data


def _read_gguf_string(fp: Any) -> str:
    (slen,) = struct.unpack("<Q", _read_exact(fp, 8))
    raw = _read_exact(fp, slen)
    return raw.decode("utf-8")


def _read_gguf_value(fp: Any, vtype: int) -> Tuple[Any, Optional[int]]:
    if vtype == GGUF_TYPE_STRING:
        return _read_gguf_string(fp), None
    if vtype == GGUF_TYPE_ARRAY:
        elem_type, count = struct.unpack("<IQ", _read_exact(fp, 12))
        items: List[Any] = []
        for _ in range(count):
            val, _ = _read_gguf_value(fp, elem_type)
            items.append(val)
        return items, elem_type
    fmt = _SCALAR_STRUCT_FMT.get(vtype)
    if fmt is None:
        raise ValueError(f"Unsupported GGUF KV value type: {vtype}")
    sz = struct.calcsize(fmt)
    (val,) = struct.unpack(fmt, _read_exact(fp, sz))
    return val, None


def read_gguf_header(
    gguf_path: Path,
) -> Tuple[int, int, List[Tuple[str, int, Any, Optional[int]]], List[Tuple[str, List[int], int, int]], int]:
    """Parse GGUF v3 header (version, n_tensors, kv_entries, tensor_infos, data_offset)."""
    with gguf_path.open("rb") as fp:
        magic = _read_exact(fp, 4)
        if magic != GGUF_MAGIC:
            raise ValueError(f"{gguf_path}: invalid magic {magic!r}, expected {GGUF_MAGIC!r}")
        version, n_tensors, n_kv = struct.unpack("<IQQ", _read_exact(fp, 20))
        if version != GGUF_VERSION:
            raise ValueError(f"{gguf_path}: unsupported GGUF version {version} (expected {GGUF_VERSION})")

        kv_entries: List[Tuple[str, int, Any, Optional[int]]] = []
        for _ in range(n_kv):
            key = _read_gguf_string(fp)
            (vtype,) = struct.unpack("<I", _read_exact(fp, 4))
            val, elem_type = _read_gguf_value(fp, vtype)
            kv_entries.append((key, vtype, val, elem_type))

        tensor_infos: List[Tuple[str, List[int], int, int]] = []
        for _ in range(n_tensors):
            tname = _read_gguf_string(fp)
            (n_dims,) = struct.unpack("<I", _read_exact(fp, 4))
            dims = list(struct.unpack(f"<{n_dims}Q", _read_exact(fp, 8 * n_dims)))
            ttype, toffset = struct.unpack("<IQ", _read_exact(fp, 12))
            tensor_infos.append((tname, dims, ttype, toffset))

        header_end = fp.tell()

    alignment = DEFAULT_GGUF_ALIGNMENT
    for key, _vt, val, _et in kv_entries:
        if key == "general.alignment" and isinstance(val, int) and val > 0:
            alignment = val
            break
    data_offset = align_up(header_end, alignment)
    return version, n_tensors, kv_entries, tensor_infos, data_offset


def extract_tokenizer_kvs_from_gguf(
    baseline_gguf_path: Path,
) -> List[Tuple[str, int, Any, Optional[int]]]:
    """Extract `tokenizer.*` KVs verbatim from baseline GGUF, excluding `quantize.imatrix.*`."""
    _version, _nt, kv_entries, _ti, _doff = read_gguf_header(baseline_gguf_path)
    out: List[Tuple[str, int, Any, Optional[int]]] = []
    for key, vtype, val, elem_type in kv_entries:
        if key.startswith("quantize.imatrix."):
            continue
        if key.startswith("tokenizer."):
            out.append((key, vtype, val, elem_type))
    if not out:
        raise ValueError(f"No tokenizer.* KVs found in {baseline_gguf_path}")
    return out


def _pack_gguf_string(s: str) -> bytes:
    raw = s.encode("utf-8")
    return struct.pack("<Q", len(raw)) + raw


def _pack_gguf_value(vtype: int, value: Any, elem_type: Optional[int] = None) -> bytes:
    if vtype == GGUF_TYPE_STRING:
        return _pack_gguf_string(str(value))
    if vtype == GGUF_TYPE_ARRAY:
        if elem_type is None:
            raise ValueError("GGUF array KV requires elem_type")
        items = list(value)
        chunks = [struct.pack("<IQ", elem_type, len(items))]
        if elem_type == GGUF_TYPE_STRING:
            for item in items:
                chunks.append(_pack_gguf_string(str(item)))
        else:
            fmt = _SCALAR_STRUCT_FMT.get(elem_type)
            if fmt is None:
                raise ValueError(f"Unsupported GGUF array element type: {elem_type}")
            for item in items:
                chunks.append(struct.pack(fmt, item))
        return b"".join(chunks)
    fmt = _SCALAR_STRUCT_FMT.get(vtype)
    if fmt is None:
        raise ValueError(f"Unsupported GGUF scalar KV type: {vtype}")
    return struct.pack(fmt, value)


def _is_macos_system_root_symlink(candidate: Path, target_dir: Path, full_dir: Path) -> bool:
    if sys.platform != "darwin":
        return False
    if candidate == target_dir or candidate == full_dir:
        return False
    return str(candidate) in ("/var", "/tmp", "/etc")


def _ensure_no_symlink_dir(directory: Path) -> Path:
    """Reject any symlinked directory or symlinked ancestor BEFORE `mkdir`, then create and verify."""
    target_dir = Path(directory)
    if str(target_dir) == "":
        raise ValueError("Output directory path must not be empty")

    raw_cur = Path(target_dir.anchor) if target_dir.is_absolute() else Path(".")
    raw_parts = target_dir.parts[1:] if target_dir.is_absolute() else target_dir.parts
    for idx, part in enumerate(raw_parts):
        if part in ("", "."):
            continue
        raw_cur = raw_cur / part
        is_leaf = idx == len(raw_parts) - 1
        try:
            st = os.lstat(raw_cur)
        except FileNotFoundError:
            continue
        full_probe = Path(os.path.abspath(target_dir))
        if stat.S_ISLNK(st.st_mode):
            if is_leaf or not _is_macos_system_root_symlink(raw_cur, target_dir, full_probe):
                raise ValueError(f"Refusing symlinked output directory or ancestor: {raw_cur}")
        elif not stat.S_ISDIR(st.st_mode):
            raise NotADirectoryError(f"Refusing non-directory output path or ancestor: {raw_cur}")

    full_dir = Path(os.path.abspath(target_dir))
    for anc in (full_dir, *full_dir.parents):
        try:
            st = os.lstat(anc)
        except FileNotFoundError:
            continue
        if stat.S_ISLNK(st.st_mode):
            if not _is_macos_system_root_symlink(anc, target_dir, full_dir):
                raise ValueError(f"Refusing symlinked output directory or ancestor: {anc}")
        elif not stat.S_ISDIR(st.st_mode):
            raise NotADirectoryError(f"Refusing non-directory output path or ancestor: {anc}")

    target_dir.mkdir(parents=True, exist_ok=True)
    st_after = os.lstat(target_dir)
    if stat.S_ISLNK(st_after.st_mode) or not stat.S_ISDIR(st_after.st_mode):
        raise ValueError(f"Output directory is not a real directory: {target_dir}")
    return target_dir.resolve()


def _open_temp_file_no_follow(target: Path) -> Tuple[int, Path, Path]:
    target = Path(target)
    parent_real = _ensure_no_symlink_dir(target.parent)
    try:
        dst_st = os.lstat(target)
        if not stat.S_ISLNK(dst_st.st_mode) and stat.S_ISDIR(dst_st.st_mode):
            raise IsADirectoryError(f"Refusing to overwrite directory with GGUF file: {target}")
    except FileNotFoundError:
        pass
    flags = os.O_WRONLY | os.O_CREAT | os.O_EXCL | getattr(os, "O_NOFOLLOW", 0)
    tmp_path = target.parent / f".{target.name}.tmp.{os.getpid()}.{os.urandom(8).hex()}"
    fd = os.open(str(tmp_path), flags, 0o644)
    return fd, tmp_path, parent_real


def _publish_temp_no_symlink(tmp_path: Path, target: Path, expected_parent_real: Path) -> Path:
    tmp_st = os.lstat(tmp_path)
    if stat.S_ISLNK(tmp_st.st_mode) or not stat.S_ISREG(tmp_st.st_mode):
        raise ValueError(f"Staged GGUF temporary file is not a regular file: {tmp_path}")
    if target.is_symlink():
        os.unlink(target)
    os.replace(tmp_path, target)
    post_st = os.lstat(target)
    if stat.S_ISLNK(post_st.st_mode) or not stat.S_ISREG(post_st.st_mode):
        raise ValueError(f"Published GGUF output is not a regular file: {target}")
    if target.resolve().parent != expected_parent_real:
        raise ValueError(f"Published GGUF output {target} escaped requested directory {expected_parent_real}")
    return target


def _copy_file_atomic_no_symlink(src_path: Path, dst_path: Path) -> Path:
    fd, tmp_path, parent_real = _open_temp_file_no_follow(dst_path)
    published = False
    try:
        with os.fdopen(fd, "wb") as out_fp, Path(src_path).open("rb") as in_fp:
            shutil.copyfileobj(in_fp, out_fp, length=1024 * 1024)
            out_fp.flush()
            os.fsync(out_fp.fileno())
        _publish_temp_no_symlink(tmp_path, dst_path, parent_real)
        published = True
    finally:
        if not published:
            try:
                os.unlink(tmp_path)
            except FileNotFoundError:
                pass
    return dst_path


def write_gguf_v3(
    output_path: Path,
    kv_entries: Sequence[Tuple[str, int, Any, Optional[int]]],
    tensors: Sequence[Tuple[str, Sequence[int], int, bytes]],
    *,
    alignment: int = DEFAULT_GGUF_ALIGNMENT,
) -> Path:
    """Serialize a GGUF v3 file atomically as a regular non-symlink file with 32-byte alignment."""
    output_path = Path(output_path)
    parent_real = _ensure_no_symlink_dir(output_path.parent)

    header_parts: List[bytes] = [
        GGUF_MAGIC,
        struct.pack("<IQQ", GGUF_VERSION, len(tensors), len(kv_entries)),
    ]
    for key, vtype, val, elem_type in kv_entries:
        header_parts.append(_pack_gguf_string(key))
        header_parts.append(struct.pack("<I", vtype))
        header_parts.append(_pack_gguf_value(vtype, val, elem_type))

    cur_offset = 0
    for tname, dims, ttype, raw_bytes in tensors:
        header_parts.append(_pack_gguf_string(tname))
        header_parts.append(struct.pack("<I", len(dims)))
        header_parts.append(struct.pack(f"<{len(dims)}Q", *[int(d) for d in dims]))
        header_parts.append(struct.pack("<IQ", int(ttype), cur_offset))
        cur_offset = align_up(cur_offset + len(raw_bytes), alignment)

    header_bytes = b"".join(header_parts)
    padded_header_len = align_up(len(header_bytes), alignment)
    header_pad = b"\x00" * (padded_header_len - len(header_bytes))

    fd, tmp_path, _ = _open_temp_file_no_follow(output_path)
    published = False
    try:
        with os.fdopen(fd, "wb") as fp:
            fp.write(header_bytes)
            fp.write(header_pad)
            written_rel = 0
            for _tname, _dims, _ttype, raw_bytes in tensors:
                fp.write(raw_bytes)
                written_rel += len(raw_bytes)
                aligned_rel = align_up(written_rel, alignment)
                if aligned_rel > written_rel:
                    fp.write(b"\x00" * (aligned_rel - written_rel))
                    written_rel = aligned_rel
            fp.flush()
            os.fsync(fp.fileno())
        _publish_temp_no_symlink(tmp_path, output_path, parent_real)
        published = True
    finally:
        if not published:
            try:
                os.unlink(tmp_path)
            except FileNotFoundError:
                pass

    return output_path


def validate_gguf_v3_gemma3(gguf_path: Path, expected_tensors: int = 236) -> Dict[str, Any]:
    """Validate GGUF v3 header, architecture, alignment, tensor count, and regular-file invariant."""
    if not gguf_path.exists():
        raise FileNotFoundError(f"GGUF does not exist: {gguf_path}")
    if gguf_path.is_symlink():
        raise ValueError(f"GGUF must be a regular file, not a symlink: {gguf_path}")
    if not gguf_path.is_file():
        raise ValueError(f"GGUF is not a regular file: {gguf_path}")

    version, n_tensors, kv_entries, tensor_infos, data_offset = read_gguf_header(gguf_path)
    kv_map = {k: v for k, _vt, v, _et in kv_entries}
    arch = kv_map.get("general.architecture")
    if arch != "gemma3":
        raise ValueError(f"{gguf_path}: general.architecture={arch!r}, expected 'gemma3'")
    if n_tensors != expected_tensors or len(tensor_infos) != expected_tensors:
        raise ValueError(
            f"{gguf_path}: tensor count {n_tensors}/{len(tensor_infos)} != {expected_tensors}"
        )
    alignment = DEFAULT_GGUF_ALIGNMENT
    raw_align = kv_map.get("general.alignment")
    if isinstance(raw_align, int) and raw_align > 0:
        alignment = max(DEFAULT_GGUF_ALIGNMENT, raw_align)

    if data_offset % alignment != 0 or data_offset % DEFAULT_GGUF_ALIGNMENT != 0:
        raise ValueError(f"{gguf_path}: data_offset {data_offset} is not {alignment}-byte aligned")

    for bad_key in kv_map:
        if bad_key.startswith("quantize.imatrix."):
            raise ValueError(f"{gguf_path}: forbidden imatrix KV present: {bad_key}")

    file_size = gguf_path.stat().st_size
    seen_names: set[str] = set()
    spans: List[Tuple[int, int, str]] = []
    for name, dims, ttype, off in tensor_infos:
        if name in seen_names:
            raise ValueError(f"{gguf_path}: duplicate tensor name {name!r}")
        seen_names.add(name)
        if off % alignment != 0 or off % DEFAULT_GGUF_ALIGNMENT != 0:
            raise ValueError(f"{gguf_path}: unaligned tensor offset for {name!r}: {off}")
        nbytes = ggml_tensor_nbytes(dims, ttype)
        end_abs = data_offset + off + nbytes
        if end_abs > file_size:
            raise ValueError(
                f"{gguf_path}: tensor {name!r} span [{data_offset + off}, {end_abs}) exceeds file size {file_size}"
            )
        spans.append((off, off + nbytes, name))

    spans.sort(key=lambda item: (item[0], item[1]))
    prev_end = -1
    prev_name = ""
    for start, end, name in spans:
        if start < prev_end:
            raise ValueError(
                f"{gguf_path}: overlapping tensor spans: {prev_name!r} ends at {prev_end}, {name!r} starts at {start}"
            )
        prev_end = end
        prev_name = name

    return {
        "path": str(gguf_path),
        "size_bytes": file_size,
        "version": version,
        "n_tensors": n_tensors,
        "n_kv": len(kv_entries),
        "data_offset": data_offset,
        "architecture": arch,
    }


def build_gemma3_metadata_kvs(
    cfg: Dict[str, Any],
    *,
    model_name: str,
    file_type: int,
    tokenizer_kvs: Sequence[Tuple[str, int, Any, Optional[int]]],
) -> List[Tuple[str, int, Any, Optional[int]]]:
    """Build exact GGUF v3 KV metadata entries for Gemma3 / FunctionGemma 270M."""
    head_dim = int(cfg.get("head_dim", 256))
    kvs: List[Tuple[str, int, Any, Optional[int]]] = [
        ("general.architecture", GGUF_TYPE_STRING, "gemma3", None),
        ("general.type", GGUF_TYPE_STRING, "model", None),
        ("general.name", GGUF_TYPE_STRING, model_name, None),
        ("general.finetune", GGUF_TYPE_STRING, "ft", None),
        ("general.basename", GGUF_TYPE_STRING, "Functiongemma-270M-It", None),
        ("general.size_label", GGUF_TYPE_STRING, "270M", None),
        ("general.license", GGUF_TYPE_STRING, "gemma", None),
        ("general.sampling.top_k", GGUF_TYPE_INT32, 64, None),
        ("general.sampling.top_p", GGUF_TYPE_FLOAT32, 0.95, None),
        ("general.quantization_version", GGUF_TYPE_UINT32, 2, None),
        ("general.file_type", GGUF_TYPE_UINT32, int(file_type), None),
        ("gemma3.block_count", GGUF_TYPE_UINT32, int(cfg.get("num_hidden_layers", 18)), None),
        (
            "gemma3.context_length",
            GGUF_TYPE_UINT32,
            int(cfg.get("max_position_embeddings", 32768)),
            None,
        ),
        ("gemma3.embedding_length", GGUF_TYPE_UINT32, int(cfg.get("hidden_size", 640)), None),
        ("gemma3.feed_forward_length", GGUF_TYPE_UINT32, int(cfg.get("intermediate_size", 2048)), None),
        ("gemma3.attention.head_count", GGUF_TYPE_UINT32, int(cfg.get("num_attention_heads", 4)), None),
        (
            "gemma3.attention.head_count_kv",
            GGUF_TYPE_UINT32,
            int(cfg.get("num_key_value_heads", 1)),
            None,
        ),
        ("gemma3.attention.key_length", GGUF_TYPE_UINT32, head_dim, None),
        ("gemma3.attention.value_length", GGUF_TYPE_UINT32, head_dim, None),
        ("gemma3.attention.sliding_window", GGUF_TYPE_UINT32, int(cfg.get("sliding_window", 512)), None),
        (
            "gemma3.attention.sliding_window_pattern",
            GGUF_TYPE_UINT32,
            int(cfg.get("_sliding_window_pattern", 6)),
            None,
        ),
        ("gemma3.rope.freq_base", GGUF_TYPE_FLOAT32, float(cfg.get("rope_theta", 1_000_000.0)), None),
        (
            "gemma3.rope.freq_base_swa",
            GGUF_TYPE_FLOAT32,
            float(cfg.get("rope_local_base_freq", 10_000.0)),
            None,
        ),
        (
            "gemma3.attention.layer_norm_rms_epsilon",
            GGUF_TYPE_FLOAT32,
            float(cfg.get("rms_norm_eps", 1e-6)),
            None,
        ),
        (
            "gemma3.attention.query_pre_attn_scalar",
            GGUF_TYPE_FLOAT32,
            float(cfg.get("query_pre_attn_scalar", head_dim)),
            None,
        ),
    ]
    kvs.extend(tokenizer_kvs)
    return kvs


def _fuse_mlx_adapter(base_model: str, adapter_path: Path, fused_dir: Path) -> Path:
    """Lazy-import MLX and fuse LoRA/4-bit QLoRA adapters into standalone HF Gemma3 safetensors."""
    import mlx.core as mx
    from mlx.utils import tree_unflatten
    import mlx_lm.utils as mlx_utils

    model, tokenizer, config = mlx_utils.load(
        base_model,
        adapter_path=str(adapter_path),
        return_config=True,
    )
    fused_linears = []
    for name, module in model.named_modules():
        if hasattr(module, "fuse"):
            try:
                # `dequantize=True` cleanly dequantizes 4-bit QLoRA `QuantizedLinear` + `LoRALinear`
                # layers into dense float tensors ready for GGUF v3 / GSQ-RCO max-4-bit export.
                fused_linears.append((name, module.fuse(dequantize=True)))
            except TypeError:
                fused_linears.append((name, module.fuse()))
    if fused_linears:
        model.update_modules(tree_unflatten(fused_linears))

    # Dequantize any remaining QuantizedEmbedding / QuantizedLinear layers left from a 4-bit QLoRA base model.
    dequantize_fn = getattr(mlx_utils, "dequantize_model", None)
    if callable(dequantize_fn):
        dequantize_fn(model)
    else:
        deq_linears = [
            (name, module.to_linear())
            for name, module in model.named_modules()
            if hasattr(module, "to_linear") and hasattr(module, "scales")
        ]
        if deq_linears:
            model.update_modules(tree_unflatten(deq_linears))
    mx.eval(model.parameters())
    if isinstance(config, dict):
        config = {k: v for k, v in config.items() if k not in ("quantization", "quantization_config")}

    fused_dir.mkdir(parents=True, exist_ok=True)
    mlx_utils.save(fused_dir, base_model, model, tokenizer, config, donate_model=False)
    return fused_dir


def _load_and_convert_hf_tensors(
    fused_dir: Path,
    *,
    intermediate_dtype: str = "bf16",
) -> Tuple[Dict[str, Any], List[Tuple[str, List[int], int, bytes]]]:
    """Lazy-import mlx.core & numpy to convert HF Gemma3 safetensors to GGUF tensors."""
    import mlx.core as mx
    import numpy as np

    cfg_path = fused_dir / "config.json"
    if not cfg_path.is_file():
        raise FileNotFoundError(f"Missing config.json in fused dir: {fused_dir}")
    cfg = json.loads(cfg_path.read_text(encoding="utf-8"))
    num_layers = int(cfg.get("num_hidden_layers", 18))
    norm_map, weight_map = build_gemma3_tensor_maps(num_layers=num_layers)

    safetensors_files = sorted(fused_dir.glob("*.safetensors"))
    if not safetensors_files:
        raise FileNotFoundError(f"No .safetensors files found in {fused_dir}")

    raw_weights: Dict[str, Any] = {}
    for st_file in safetensors_files:
        loaded = mx.load(str(st_file))
        for k, v in loaded.items():
            clean_k = k[len("language_model.") :] if k.startswith("language_model.") else k
            raw_weights[clean_k] = v

    # Deterministic GGUF tensor order: output_norm, token_embd, then layers 0..N-1
    ordered_hf_names: List[str] = ["model.norm.weight", "model.embed_tokens.weight"]
    layer_suffixes = [
        "input_layernorm.weight",
        "self_attn.q_proj.weight",
        "self_attn.k_proj.weight",
        "self_attn.v_proj.weight",
        "self_attn.o_proj.weight",
        "self_attn.q_norm.weight",
        "self_attn.k_norm.weight",
        "post_attention_layernorm.weight",
        "pre_feedforward_layernorm.weight",
        "mlp.gate_proj.weight",
        "mlp.up_proj.weight",
        "mlp.down_proj.weight",
        "post_feedforward_layernorm.weight",
    ]
    for layer in range(num_layers):
        for suffix in layer_suffixes:
            ordered_hf_names.append(f"model.layers.{layer}.{suffix}")

    missing = [n for n in ordered_hf_names if n not in raw_weights]
    if missing:
        raise KeyError(f"Missing expected Gemma3 HF tensors ({len(missing)}): {missing[:5]}")

    dtype_norm = intermediate_dtype.lower()
    if dtype_norm not in ("bf16", "f16", "f32"):
        raise ValueError(f"Unsupported intermediate_dtype: {intermediate_dtype}")

    converted: List[Tuple[str, List[int], int, bytes]] = []
    for hf_name in ordered_hf_names:
        arr = raw_weights[hf_name]
        gguf_dims = list(reversed(arr.shape))
        if hf_name in norm_map:
            gguf_name = norm_map[hf_name]
            arr_f32 = arr.astype(mx.float32) + 1.0
            mx.eval(arr_f32)
            np_arr = np.asarray(arr_f32, dtype="<f4")
            converted.append((gguf_name, gguf_dims, GGML_TYPE_F32, np_arr.tobytes()))
        elif hf_name in weight_map:
            gguf_name = weight_map[hf_name]
            if dtype_norm == "bf16":
                arr_u16 = arr.astype(mx.bfloat16).view(mx.uint16)
                mx.eval(arr_u16)
                np_arr = np.asarray(arr_u16, dtype="<u2")
                converted.append((gguf_name, gguf_dims, GGML_TYPE_BF16, np_arr.tobytes()))
            elif dtype_norm == "f16":
                arr_f16 = arr.astype(mx.float16)
                mx.eval(arr_f16)
                np_arr = np.asarray(arr_f16, dtype="<f2")
                converted.append((gguf_name, gguf_dims, GGML_TYPE_F16, np_arr.tobytes()))
            else:
                arr_f32 = arr.astype(mx.float32)
                mx.eval(arr_f32)
                np_arr = np.asarray(arr_f32, dtype="<f4")
                converted.append((gguf_name, gguf_dims, GGML_TYPE_F32, np_arr.tobytes()))
        else:
            raise KeyError(f"Unmapped HF tensor: {hf_name}")

    return cfg, converted


def _resolve_llama_quantize(explicit: Optional[Path]) -> Path:
    if explicit is not None and explicit.is_file():
        return explicit
    if DEFAULT_LLAMA_QUANTIZE.is_file():
        return DEFAULT_LLAMA_QUANTIZE
    found = shutil.which("llama-quantize")
    if found:
        return Path(found)
    raise FileNotFoundError("Could not locate `llama-quantize` binary.")


def _quantize_gguf(
    llama_quantize_bin: Path,
    intermediate_gguf: Path,
    output_gguf: Path,
    quant_type: str,
    *,
    token_embedding_type: Optional[str] = None,
) -> Path:
    output_gguf = Path(output_gguf)
    parent_real = _ensure_no_symlink_dir(output_gguf.parent)
    try:
        dst_st = os.lstat(output_gguf)
        if not stat.S_ISLNK(dst_st.st_mode) and stat.S_ISDIR(dst_st.st_mode):
            raise IsADirectoryError(f"Refusing to overwrite directory with GGUF file: {output_gguf}")
    except FileNotFoundError:
        pass

    q_upper = quant_type.upper()
    if q_upper in ("F16", "BF16", "F32"):
        return _copy_file_atomic_no_symlink(intermediate_gguf, output_gguf)

    tmp_dir = Path(
        tempfile.mkdtemp(prefix=f".{output_gguf.name}.quant.", dir=str(output_gguf.parent))
    )
    tmp_out = tmp_dir / "quantized.gguf"
    cmd = [str(llama_quantize_bin)]
    emb_type = token_embedding_type
    if emb_type is None and q_upper == "Q6_K":
        emb_type = "Q8_0"
    if emb_type:
        cmd.extend(["--token-embedding-type", emb_type])
    cmd.extend([str(intermediate_gguf), str(tmp_out), q_upper])

    try:
        proc = subprocess.run(cmd, text=True, capture_output=True, timeout=300)
        if proc.returncode != 0:
            raise RuntimeError(
                f"llama-quantize failed ({proc.returncode}): {(proc.stdout + proc.stderr)[-1200:]}"
            )
        _publish_temp_no_symlink(tmp_out, output_gguf, parent_real)
    finally:
        shutil.rmtree(tmp_dir, ignore_errors=True)
    return output_gguf


def _verify_with_selfware(
    selfware_bin: Path,
    gguf_path: Path,
    *,
    kv_precision: str = "gsq_q4_0",
) -> Dict[str, Any]:
    preflight = subprocess.run(
        [str(selfware_bin), "engine", "preflight", str(gguf_path), "--json"],
        cwd=str(REPO_ROOT),
        text=True,
        capture_output=True,
        timeout=60,
    )
    if preflight.returncode != 0:
        raise RuntimeError(f"selfware engine preflight failed: {preflight.stderr}")

    prompt = (
        "<bos><start_of_turn>user\n"
        "Respond with OK.<end_of_turn>\n"
        "<start_of_turn>model\n"
    )
    run_proc = subprocess.run(
        [
            str(selfware_bin),
            "engine",
            "run",
            str(gguf_path),
            "--prompt",
            prompt,
            "--kv",
            kv_precision,
            "--max-tokens",
            "32",
            "--temperature",
            "0.0",
            "--json",
        ],
        cwd=str(REPO_ROOT),
        text=True,
        capture_output=True,
        timeout=120,
    )
    if run_proc.returncode != 0:
        raise RuntimeError(f"selfware engine run failed: {run_proc.stderr}")
    return {
        "preflight": json.loads(preflight.stdout),
        "engine_run": json.loads(run_proc.stdout),
    }


def export_gemma3_to_gguf(
    *,
    model: str,
    adapter_path: Optional[Path],
    fused_dir: Optional[Path],
    output_path: Path,
    quant: str = "Q4_0",
    extra_outputs: Sequence[Tuple[str, Path]] = (),
    intermediate_dtype: str = "bf16",
    token_embedding_type: Optional[str] = None,
    baseline_gguf: Path = DEFAULT_BASELINE_GGUF,
    model_name: str = "Selfware-FunctionGemma-270M-Boot-FT",
    llama_quantize_bin: Optional[Path] = None,
    keep_intermediate: bool = False,
    verify_selfware: Optional[Path] = None,
    skip_disk_guard: bool = False,
    min_free_mb: int = MIN_FREE_DISK_MB,
) -> Dict[str, Any]:
    if not skip_disk_guard:
        run_disk_guard_check(min_free_mb=int(min_free_mb))

    if not baseline_gguf.is_file():
        raise FileNotFoundError(
            f"Baseline GGUF required for exact Gemma3 tokenizer KVs not found: {baseline_gguf}"
        )
    tokenizer_kvs = extract_tokenizer_kvs_from_gguf(baseline_gguf)

    created_temp_fused = False
    work_dir = Path(tempfile.mkdtemp(prefix="selfware_gguf_export_"))
    try:
        if fused_dir is None:
            if adapter_path is not None:
                fused_dir = work_dir / "fused_hf"
                created_temp_fused = True
                _fuse_mlx_adapter(model, adapter_path, fused_dir)
            else:
                model_path = Path(model)
                if model_path.is_dir():
                    fused_dir = model_path
                else:
                    raise ValueError("Provide --adapter-path or --fused-dir (or local --model dir).")

        cfg, tensors = _load_and_convert_hf_tensors(
            fused_dir,
            intermediate_dtype=intermediate_dtype,
        )
        num_layers = int(cfg.get("num_hidden_layers", 18))
        expected_tensors = 2 + 13 * num_layers

        file_type_map = {
            "bf16": GGUF_FILE_TYPE_BF16,
            "f16": GGUF_FILE_TYPE_F16,
            "f32": GGUF_FILE_TYPE_F32,
        }
        kv_entries = build_gemma3_metadata_kvs(
            cfg,
            model_name=model_name,
            file_type=file_type_map[intermediate_dtype.lower()],
            tokenizer_kvs=tokenizer_kvs,
        )

        inter_gguf = work_dir / f"intermediate.{intermediate_dtype.lower()}.gguf"
        write_gguf_v3(inter_gguf, kv_entries, tensors, alignment=DEFAULT_GGUF_ALIGNMENT)
        validate_gguf_v3_gemma3(inter_gguf, expected_tensors=expected_tensors)

        lq_bin = _resolve_llama_quantize(llama_quantize_bin)
        targets: List[Tuple[str, Path]] = [(quant, Path(output_path)), *[(q, Path(p)) for q, p in extra_outputs]]
        exported: List[Dict[str, Any]] = []
        for q_type, out_p in targets:
            _quantize_gguf(
                lq_bin,
                inter_gguf,
                out_p,
                q_type,
                token_embedding_type=token_embedding_type,
            )
            info = validate_gguf_v3_gemma3(out_p, expected_tensors=expected_tensors)
            info["quant"] = q_type.upper()
            if verify_selfware is not None:
                info["selfware_verify"] = _verify_with_selfware(verify_selfware, out_p)
            exported.append(info)

        if keep_intermediate:
            kept_inter = Path(output_path).with_suffix(f".{intermediate_dtype.lower()}.gguf")
            _copy_file_atomic_no_symlink(inter_gguf, kept_inter)

        return {"exported": exported}
    finally:
        if not keep_intermediate:
            shutil.rmtree(work_dir, ignore_errors=True)
            if created_temp_fused and fused_dir is not None and fused_dir.exists():
                shutil.rmtree(fused_dir, ignore_errors=True)
        if not skip_disk_guard:
            run_disk_guard_check(min_free_mb=int(min_free_mb))


def _parse_extra_quant(raw: str) -> Tuple[str, Path]:
    if ":" not in raw:
        raise argparse.ArgumentTypeError(f"Expected QUANT:PATH, got {raw!r}")
    q, p = raw.split(":", 1)
    return q.strip().upper(), Path(p.strip())


def build_arg_parser() -> argparse.ArgumentParser:
    p = argparse.ArgumentParser(
        description="Fuse MLX LoRA/4-bit QLoRA adapters and export Gemma3/FunctionGemma 270M to max-4-bit GGUF v3 (Q4_0/IQ4_XS/IQ3_XS default)."
    )
    p.add_argument("--model", default="unsloth/functiongemma-270m-it", help="Base HF model repo or local path.")
    p.add_argument("--adapter-path", type=Path, default=None, help="Optional MLX LoRA/QLoRA adapter directory.")
    p.add_argument("--fused-dir", type=Path, default=None, help="Pre-fused HF safetensors directory.")
    p.add_argument("--output", type=Path, required=True, help="Output GGUF file path.")
    p.add_argument(
        "--quant",
        default="Q4_0",
        choices=["Q4_0", "IQ4_XS", "IQ4_NL", "Q4_K_M", "IQ3_XS", "Q3_K_M", "Q6_K", "Q8_0", "F16", "BF16", "F32"],
        help="Primary GGUF quant type (universal max-4-bit default: Q4_0; combine with quantize_awq_rco_fp4_gsq.py for AWQ+RCO MXFP4).",
    )
    p.add_argument(
        "--extra-quant",
        action="append",
        default=[],
        type=_parse_extra_quant,
        help="Additional QUANT:PATH output to quantize from the same intermediate GGUF (e.g. Q6_K:/path/out.gguf).",
    )
    p.add_argument("--intermediate-dtype", default="bf16", choices=["bf16", "f16", "f32"], help="Intermediate unquantized GGUF dtype.")
    p.add_argument("--token-embedding-type", default=None, help="Optional llama-quantize --token-embedding-type override (defaults to Q8_0 for Q6_K).")
    p.add_argument("--baseline-gguf", type=Path, default=DEFAULT_BASELINE_GGUF, help="Baseline GGUF path for verbatim tokenizer.* KVs.")
    p.add_argument("--model-name", default="Selfware-FunctionGemma-270M-Boot-FT", help="GGUF general.name metadata value.")
    p.add_argument("--llama-quantize", type=Path, default=None, help="Path to llama-quantize binary.")
    p.add_argument("--keep-intermediate", action="store_true", help="Keep intermediate BF16/F16 GGUF and temp fused dirs.")
    p.add_argument("--verify-selfware", type=Path, default=None, help="Optional selfware binary to run engine preflight & run check.")
    p.add_argument("--skip-disk-guard", action="store_true", help="Skip scripts/disk_guard.sh check.")
    p.add_argument(
        "--min-free-mb",
        type=int,
        default=MIN_FREE_DISK_MB,
        help="Minimum free disk space in MiB required by scripts/disk_guard.sh.",
    )
    return p


def main(argv: Optional[Sequence[str]] = None) -> int:
    parser = build_arg_parser()
    args = parser.parse_args(argv)
    try:
        result = export_gemma3_to_gguf(
            model=args.model,
            adapter_path=args.adapter_path,
            fused_dir=args.fused_dir,
            output_path=args.output,
            quant=args.quant,
            extra_outputs=args.extra_quant,
            intermediate_dtype=args.intermediate_dtype,
            token_embedding_type=args.token_embedding_type,
            baseline_gguf=args.baseline_gguf,
            model_name=args.model_name,
            llama_quantize_bin=args.llama_quantize,
            keep_intermediate=args.keep_intermediate,
            verify_selfware=args.verify_selfware,
            skip_disk_guard=args.skip_disk_guard,
            min_free_mb=args.min_free_mb,
        )
    except (ValueError, OSError) as exc:
        print(f"[ERROR] {exc}", file=sys.stderr)
        return 1
    print(json.dumps(result, indent=2))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
