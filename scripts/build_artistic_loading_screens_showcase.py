#!/usr/bin/env python3
"""Selfware SovereignFlowyLoadingKit — Interactive Web Gallery & Pure-Python 3x2 Storyboard Builder.

Generates:
  1. Single-file, zero-tracker, zero-`url(...)`, strict-CSP (`connect-src 'none'`)
     interactive HTML/SVG/CSS showcase (`index.html`) featuring all 6 artistic
     flowy waiting canvases, Dark/Light/AAA themes, honest byte-vs-indeterminate
     telemetry toggle, and full `prefers-reduced-motion: reduce` compliance.
  2. Pure-Python 3x2 anti-aliased storyboard PNG (`loading_screens_storyboard.png`,
     960x640) using only `zlib` + `struct` (zero Pillow/matplotlib/external deps).

100% Python 3.9+ standard-library-only.
"""
from __future__ import annotations

import argparse
import binascii
import json
import math
from pathlib import Path
import struct
from typing import Any, Dict, List, Optional, Sequence, Tuple
import zlib

DEFAULT_OUT_DIR = Path(
    "/Users/ivo/.gemini/antigravity-cli/brain/90e50ec0-cd2a-463e-95e5-3560cbc1c639/"
    "artistic_loading_screens_showcase"
)

REDUCED_MOTION_FROZEN_PHASE = 0.25
GOLDEN_RATIO = 1.6180339887498949

FOX_HEAD_OUTLINE: Tuple[Tuple[float, float], ...] = (
    (0.50, 0.74), (0.36, 0.58), (0.29, 0.46), (0.31, 0.28), (0.43, 0.38),
    (0.50, 0.36), (0.57, 0.38), (0.69, 0.28), (0.71, 0.46), (0.64, 0.58),
)

CANVAS_STYLES: Tuple[Dict[str, Any], ...] = (
    {
        "id": "auroraSilkRibbon",
        "wire_id": "model_cold_load_hawq",
        "index": 1,
        "name": "Aurora Silk Ribbon",
        "phase_title": "Hydrating QAT-HAWQ Tensors",
        "subtitle": "Streaming quantized weights into active RAM (<= 800 MiB budget).",
        "telemetry_tag": "RAM <= 800 MiB · QAT-HAWQ",
        "cycle_seconds": 6.4,
        "surface": "#071318",
        "ink": "#F0FDFA",
        "muted": "#99D5CE",
        "primary": "#2DD4BF",
        "secondary": "#818CF8",
        "tertiary": "#F472B6",
        "sample_loaded_mib": 412.0,
        "sample_total_mib": 780.0,
    },
    {
        "id": "inkSumiBloom",
        "wire_id": "voice_thinking_morph",
        "index": 2,
        "name": "Sumi-e Ink Bloom",
        "phase_title": "Sculpting Micro-App from Voice",
        "subtitle": "FunctionGemma composing calm local UI nodes from speech.",
        "telemetry_tag": "FunctionGemma · Local Voice",
        "cycle_seconds": 5.8,
        "surface": "#0D0E16",
        "ink": "#F8FAFC",
        "muted": "#B8C1D9",
        "primary": "#A78BFA",
        "secondary": "#E2E8F0",
        "tertiary": "#38BDF8",
        "sample_loaded_mib": None,
        "sample_total_mib": None,
    },
    {
        "id": "moltenWaxPour",
        "wire_id": "pq_signing_attestation",
        "index": 3,
        "name": "Molten Wax Pour",
        "phase_title": "Sealing ML-DSA-65 Enclave",
        "subtitle": "Swirling molten wax into the brass ring before stamping the Fox seal.",
        "telemetry_tag": "ML-DSA-65 · Local Enclave",
        "cycle_seconds": 4.8,
        "surface": "#16090F",
        "ink": "#FFF1F2",
        "muted": "#E4B2BE",
        "primary": "#FB7185",
        "secondary": "#34D399",
        "tertiary": "#FCD34D",
        "sample_loaded_mib": None,
        "sample_total_mib": None,
    },
    {
        "id": "celestialOrrery",
        "wire_id": "lean4_formal_verification",
        "index": 4,
        "name": "Celestial Orrery",
        "phase_title": "Verifying Lean 4 UI Oracle",
        "subtitle": "Aligning golden-ratio harmonic proofs across Rust and Lean 4.",
        "telemetry_tag": "Lean 4 + Rust Oracle",
        "cycle_seconds": 7.2,
        "surface": "#0A0F1C",
        "ink": "#FEFCE8",
        "muted": "#C7C9D9",
        "primary": "#FBBF24",
        "secondary": "#60A5FA",
        "tertiary": "#FEF3C7",
        "sample_loaded_mib": None,
        "sample_total_mib": None,
    },
    {
        "id": "prismCausticWave",
        "wire_id": "vision_ocr_sensor_dsp",
        "index": 5,
        "name": "Prism Caustic Wave",
        "phase_title": "Running Local Vision & DSP",
        "subtitle": "Sweeping refractive light caustics across OCR, audio, and RTL-SDR buffers.",
        "telemetry_tag": "Vision OCR / Sensor DSP",
        "cycle_seconds": 5.2,
        "surface": "#07111B",
        "ink": "#F0F9FF",
        "muted": "#A8CBE0",
        "primary": "#38BDF8",
        "secondary": "#C084FC",
        "tertiary": "#6EE7B7",
        "sample_loaded_mib": None,
        "sample_total_mib": None,
    },
    {
        "id": "kineticPaperFold",
        "wire_id": "app_builder_migration",
        "index": 6,
        "name": "Kinetic Paper Fold",
        "phase_title": "Unfolding Sovereign Workspace",
        "subtitle": "Unfolding translucent vellum planes into balanced Bento cards.",
        "telemetry_tag": "Vault Migration · Local FS",
        "cycle_seconds": 4.6,
        "surface": "#111214",
        "ink": "#FAFAF9",
        "muted": "#C2C4C8",
        "primary": "#F59E0B",
        "secondary": "#94A3B8",
        "tertiary": "#34D399",
        "sample_loaded_mib": 196.0,
        "sample_total_mib": 256.0,
    },
)


def _clamp_unit(value: float, min_val: float = 0.04, max_val: float = 0.96) -> float:
    return min(max_val, max(min_val, value))


def effective_phase(raw_phase: float, reduce_motion: bool = False) -> float:
    if reduce_motion or not math.isfinite(raw_phase):
        return REDUCED_MOTION_FROZEN_PHASE
    wrapped = raw_phase - math.floor(raw_phase)
    return 0.0 if wrapped >= 1.0 else max(0.0, wrapped)


def aurora_silk_ribbon_points(
    layer_index: int,
    phase: float,
    *,
    reduce_motion: bool = False,
    sample_count: int = 48,
) -> List[Tuple[float, float]]:
    p = effective_phase(phase, reduce_motion)
    count = max(8, int(sample_count))
    layer = float(max(0, layer_index))
    tau = 2.0 * math.pi * p
    base_y = 0.32 + layer * 0.17
    out: List[Tuple[float, float]] = []
    for idx in range(count):
        t = idx / float(count - 1)
        x = 0.04 + 0.92 * t
        wave1 = 0.13 * math.sin(t * 2.0 * math.pi * (1.15 + 0.15 * layer) + tau + layer * 1.1)
        wave2 = 0.055 * math.cos(t * 3.0 * math.pi - tau + layer * 2.0)
        out.append((x, _clamp_unit(base_y + wave1 + wave2, 0.06, 0.94)))
    return out


def sumi_ink_petal_contour(
    petal_index: int,
    *,
    petal_count: int = 6,
    phase: float,
    reduce_motion: bool = False,
    sample_count: int = 40,
) -> List[Tuple[float, float]]:
    p = effective_phase(phase, reduce_motion)
    total = max(3, int(petal_count))
    count = max(12, int(sample_count))
    idx_d = float(petal_index)
    tau = 2.0 * math.pi * p
    base_angle = (idx_d / float(total)) * 2.0 * math.pi + 0.35 * math.sin(tau)
    bloom = 0.80 + 0.14 * math.sin(tau + idx_d * (math.pi / 3.0))
    offset_dist = 0.165 * bloom
    cx = 0.5 + offset_dist * math.cos(base_angle)
    cy = 0.5 + offset_dist * math.sin(base_angle)
    cos_a = math.cos(base_angle)
    sin_a = math.sin(base_angle)
    out: List[Tuple[float, float]] = []
    for i in range(count):
        theta = (i / float(count)) * 2.0 * math.pi
        r_local = (0.145 * bloom) * (1.0 + 0.42 * math.cos(theta) + 0.12 * math.sin(2.0 * theta + idx_d))
        lx = r_local * math.cos(theta) * 1.18
        ly = r_local * math.sin(theta) * 0.72
        rx = cx + lx * cos_a - ly * sin_a
        ry = cy + lx * sin_a + ly * cos_a
        out.append((_clamp_unit(rx), _clamp_unit(ry)))
    return out


def molten_wax_spiral_points(
    strand_index: int,
    phase: float,
    *,
    reduce_motion: bool = False,
    sample_count: int = 64,
) -> List[Tuple[float, float]]:
    p = effective_phase(phase, reduce_motion)
    count = max(16, int(sample_count))
    strand = float(max(0, strand_index))
    tau = 2.0 * math.pi * p
    turns = 2.1
    out: List[Tuple[float, float]] = []
    for i in range(count):
        t = i / float(count - 1)
        theta = strand * (2.0 * math.pi / 3.0) + t * turns * 2.0 * math.pi - tau
        radius = 0.42 * (1.0 - 0.74 * t) + 0.018 * math.sin(6.0 * t * math.pi + tau + strand)
        out.append((_clamp_unit(0.5 + radius * math.cos(theta)), _clamp_unit(0.5 + radius * math.sin(theta))))
    return out


def celestial_orrery_lissajous_points(
    orbit_index: int,
    phase: float,
    *,
    reduce_motion: bool = False,
    sample_count: int = 72,
) -> List[Tuple[float, float]]:
    p = effective_phase(phase, reduce_motion)
    count = max(24, int(sample_count))
    ratios = ((2.0, 3.0), (3.0, 5.0), (5.0, 8.0))
    idx = abs(orbit_index) % len(ratios)
    freq_a, freq_b = ratios[idx]
    amp = 0.38 - float(idx) * 0.065
    direction = 1.0 if (idx % 2 == 0) else -1.0
    delta = (math.pi / 4.0) + math.pi * p * direction
    out: List[Tuple[float, float]] = []
    for i in range(count):
        u = (i / float(count)) * 2.0 * math.pi
        out.append((_clamp_unit(0.5 + amp * math.sin(freq_a * u + delta)), _clamp_unit(0.5 + amp * math.sin(freq_b * u))))
    return out


def celestial_orrery_node(
    orbit_index: int,
    phase: float,
    *,
    reduce_motion: bool = False,
) -> Tuple[float, float]:
    p = effective_phase(phase, reduce_motion)
    ratios = ((2.0, 3.0), (3.0, 5.0), (5.0, 8.0))
    idx = abs(orbit_index) % len(ratios)
    freq_a, freq_b = ratios[idx]
    amp = 0.38 - float(idx) * 0.065
    direction = 1.0 if (idx % 2 == 0) else -1.0
    delta = (math.pi / 4.0) + math.pi * p * direction
    u = 2.0 * math.pi * p + float(idx) * (2.0 * math.pi / 3.0)
    return (_clamp_unit(0.5 + amp * math.sin(freq_a * u + delta)), _clamp_unit(0.5 + amp * math.sin(freq_b * u)))


def prism_caustic_wave_points(
    band_index: int,
    phase: float,
    *,
    reduce_motion: bool = False,
    sample_count: int = 56,
) -> List[Tuple[float, float]]:
    p = effective_phase(phase, reduce_motion)
    count = max(12, int(sample_count))
    band = float(max(0, band_index))
    tau = 2.0 * math.pi * p
    center_y = 0.24 + band * 0.17
    out: List[Tuple[float, float]] = []
    for i in range(count):
        t = i / float(count - 1)
        x = 0.06 + 0.88 * t
        caustic = 0.095 * math.sin(t * 3.0 * math.pi + tau + band * 0.85) * math.cos(t * 1.5 * math.pi - tau)
        shimmer = 0.045 * math.sin(t * 5.0 * math.pi - tau + band * 1.4)
        out.append((x, _clamp_unit(center_y + caustic + shimmer, 0.06, 0.94)))
    return out


def kinetic_paper_fold_quads(
    phase: float,
    *,
    reduce_motion: bool = False,
) -> List[Tuple[Tuple[float, float], Tuple[float, float], Tuple[float, float], Tuple[float, float]]]:
    p = effective_phase(phase, reduce_motion)
    unfold = 0.5 - 0.5 * math.cos(2.0 * math.pi * p)
    shear = (1.0 - unfold) * 0.055
    targets = (
        (0.13, 0.15, 0.47, 0.46, -1.0),
        (0.53, 0.15, 0.87, 0.46, 1.0),
        (0.13, 0.54, 0.47, 0.85, -1.0),
        (0.53, 0.54, 0.87, 0.85, 1.0),
    )
    quads: List[Tuple[Tuple[float, float], Tuple[float, float], Tuple[float, float], Tuple[float, float]]] = []
    for idx, (tx0, ty0, tx1, ty1, side) in enumerate(targets):
        fold_bias_x = -0.11 if (idx % 2 == 0) else 0.11
        fold_bias_y = -0.10 if (idx < 2) else 0.10
        fx0, fx1 = 0.5 + fold_bias_x - 0.12, 0.5 + fold_bias_x + 0.12
        fy0, fy1 = 0.5 + fold_bias_y - 0.11, 0.5 + fold_bias_y + 0.11
        x0 = fx0 + (tx0 - fx0) * unfold
        x1 = fx1 + (tx1 - fx1) * unfold
        y0 = fy0 + (ty0 - fy0) * unfold
        y1 = fy1 + (ty1 - fy1) * unfold
        s = shear * side
        quads.append((
            (_clamp_unit(x0 + s, 0.06, 0.94), _clamp_unit(y0 - abs(s) * 0.6, 0.06, 0.94)),
            (_clamp_unit(x1 + s * 0.4, 0.06, 0.94), _clamp_unit(y0 + abs(s) * 0.4, 0.06, 0.94)),
            (_clamp_unit(x1 - s, 0.06, 0.94), _clamp_unit(y1 + abs(s) * 0.6, 0.06, 0.94)),
            (_clamp_unit(x0 - s * 0.4, 0.06, 0.94), _clamp_unit(y1 - abs(s) * 0.4, 0.06, 0.94)),
        ))
    return quads


def sample_primary_path(style_id: str, phase: float, *, reduce_motion: bool = False) -> List[Tuple[float, float]]:
    if style_id in ("auroraSilkRibbon", "model_cold_load_hawq"):
        return aurora_silk_ribbon_points(0, phase, reduce_motion=reduce_motion)
    if style_id in ("inkSumiBloom", "voice_thinking_morph"):
        return sumi_ink_petal_contour(0, phase=phase, reduce_motion=reduce_motion)
    if style_id in ("moltenWaxPour", "pq_signing_attestation"):
        return molten_wax_spiral_points(0, phase, reduce_motion=reduce_motion)
    if style_id in ("celestialOrrery", "lean4_formal_verification"):
        return celestial_orrery_lissajous_points(0, phase, reduce_motion=reduce_motion)
    if style_id in ("prismCausticWave", "vision_ocr_sensor_dsp"):
        return prism_caustic_wave_points(0, phase, reduce_motion=reduce_motion)
    if style_id in ("kineticPaperFold", "app_builder_migration"):
        pts: List[Tuple[float, float]] = []
        for q in kinetic_paper_fold_quads(phase, reduce_motion=reduce_motion):
            pts.extend(q)
        return pts
    raise ValueError(f"Unknown style_id: {style_id!r}")


def _hex_to_rgb(hex_str: str) -> Tuple[int, int, int]:
    s = hex_str.strip().lstrip("#")
    return int(s[0:2], 16), int(s[2:4], 16), int(s[4:6], 16)


def _write_png_rgb(path: Path, width: int, height: int, pixels: bytearray) -> None:
    def chunk(tag: bytes, data: bytes) -> bytes:
        return struct.pack(">I", len(data)) + tag + data + struct.pack(">I", binascii.crc32(tag + data) & 0xFFFFFFFF)

    raw = bytearray()
    stride = width * 3
    for y in range(height):
        raw.append(0)
        raw.extend(pixels[y * stride : (y + 1) * stride])
    ihdr = struct.pack(">IIBBBBB", width, height, 8, 2, 0, 0, 0)
    png = b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", ihdr) + chunk(b"IDAT", zlib.compress(bytes(raw), 6)) + chunk(b"IEND", b"")
    path.write_bytes(png)


# Minimal 5x7 crisp bitmap glyphs for storyboard titles and honest telemetry labels
_FONT_5X7: Dict[str, Tuple[int, ...]] = {
    "A": (0x0E, 0x11, 0x11, 0x1F, 0x11, 0x11, 0x11), "B": (0x1E, 0x11, 0x11, 0x1E, 0x11, 0x11, 0x1E),
    "C": (0x0E, 0x11, 0x10, 0x10, 0x10, 0x11, 0x0E), "D": (0x1C, 0x12, 0x11, 0x11, 0x11, 0x12, 0x1C),
    "E": (0x1F, 0x10, 0x10, 0x1E, 0x10, 0x10, 0x1F), "F": (0x1F, 0x10, 0x10, 0x1E, 0x10, 0x10, 0x10),
    "G": (0x0E, 0x11, 0x10, 0x17, 0x11, 0x11, 0x0F), "H": (0x11, 0x11, 0x11, 0x1F, 0x11, 0x11, 0x11),
    "I": (0x0E, 0x04, 0x04, 0x04, 0x04, 0x04, 0x0E), "J": (0x07, 0x02, 0x02, 0x02, 0x12, 0x12, 0x0C),
    "K": (0x11, 0x12, 0x14, 0x18, 0x14, 0x12, 0x11), "L": (0x10, 0x10, 0x10, 0x10, 0x10, 0x10, 0x1F),
    "M": (0x11, 0x1B, 0x15, 0x15, 0x11, 0x11, 0x11), "N": (0x11, 0x19, 0x15, 0x13, 0x11, 0x11, 0x11),
    "O": (0x0E, 0x11, 0x11, 0x11, 0x11, 0x11, 0x0E), "P": (0x1E, 0x11, 0x11, 0x1E, 0x10, 0x10, 0x10),
    "Q": (0x0E, 0x11, 0x11, 0x11, 0x15, 0x12, 0x0D), "R": (0x1E, 0x11, 0x11, 0x1E, 0x14, 0x12, 0x11),
    "S": (0x0F, 0x10, 0x10, 0x0E, 0x01, 0x01, 0x1E), "T": (0x1F, 0x04, 0x04, 0x04, 0x04, 0x04, 0x04),
    "U": (0x11, 0x11, 0x11, 0x11, 0x11, 0x11, 0x0E), "V": (0x11, 0x11, 0x11, 0x11, 0x11, 0x0A, 0x04),
    "W": (0x11, 0x11, 0x11, 0x15, 0x15, 0x1B, 0x11), "X": (0x11, 0x11, 0x0A, 0x04, 0x0A, 0x11, 0x11),
    "Y": (0x11, 0x11, 0x0A, 0x04, 0x04, 0x04, 0x04), "Z": (0x1F, 0x01, 0x02, 0x04, 0x08, 0x10, 0x1F),
    "0": (0x0E, 0x11, 0x13, 0x15, 0x19, 0x11, 0x0E), "1": (0x04, 0x0C, 0x04, 0x04, 0x04, 0x04, 0x0E),
    "2": (0x0E, 0x11, 0x01, 0x06, 0x08, 0x10, 0x1F), "3": (0x1E, 0x01, 0x01, 0x0E, 0x01, 0x01, 0x1E),
    "4": (0x02, 0x06, 0x0A, 0x12, 0x1F, 0x02, 0x02), "5": (0x1F, 0x10, 0x1E, 0x01, 0x01, 0x11, 0x0E),
    "6": (0x06, 0x08, 0x10, 0x1E, 0x11, 0x11, 0x0E), "7": (0x1F, 0x01, 0x02, 0x04, 0x08, 0x08, 0x08),
    "8": (0x0E, 0x11, 0x11, 0x0E, 0x11, 0x11, 0x0E), "9": (0x0E, 0x11, 0x11, 0x0F, 0x01, 0x02, 0x0C),
    ".": (0x00, 0x00, 0x00, 0x00, 0x00, 0x0C, 0x0C), "-": (0x00, 0x00, 0x00, 0x1F, 0x00, 0x00, 0x00),
    "/": (0x01, 0x02, 0x02, 0x04, 0x08, 0x08, 0x10), ":": (0x00, 0x0C, 0x0C, 0x00, 0x0C, 0x0C, 0x00),
    "<": (0x02, 0x04, 0x08, 0x10, 0x08, 0x04, 0x02), "=": (0x00, 0x00, 0x1F, 0x00, 0x1F, 0x00, 0x00),
    "(": (0x02, 0x04, 0x08, 0x08, 0x08, 0x04, 0x02), ")": (0x08, 0x04, 0x02, 0x02, 0x02, 0x04, 0x08),
    "+": (0x00, 0x04, 0x04, 0x1F, 0x04, 0x04, 0x00), "_": (0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x1F),
    "|": (0x04, 0x04, 0x04, 0x04, 0x04, 0x04, 0x04), "%": (0x19, 0x19, 0x02, 0x04, 0x08, 0x13, 0x13),
    " ": (0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00),
}


class _CanvasBuffer:
    """Fast pure-Python alpha-blended RGB framebuffer."""

    def __init__(self, width: int, height: int, bg: Tuple[int, int, int]) -> None:
        self.w = width
        self.h = height
        self.pix = bytearray(bg * (width * height))

    def blend_px(self, x: int, y: int, rgb: Tuple[int, int, int], alpha: float) -> None:
        if x < 0 or y < 0 or x >= self.w or y >= self.h or alpha <= 0.0:
            return
        a = 1.0 if alpha >= 1.0 else alpha
        inv = 1.0 - a
        off = (y * self.w + x) * 3
        self.pix[off] = int(self.pix[off] * inv + rgb[0] * a)
        self.pix[off + 1] = int(self.pix[off + 1] * inv + rgb[1] * a)
        self.pix[off + 2] = int(self.pix[off + 2] * inv + rgb[2] * a)

    def fill_rect(self, x0: int, y0: int, w: int, h: int, rgb: Tuple[int, int, int], alpha: float = 1.0) -> None:
        x_start, x_end = max(0, x0), min(self.w, x0 + w)
        y_start, y_end = max(0, y0), min(self.h, y0 + h)
        if alpha >= 0.999:
            row = bytes(rgb) * (x_end - x_start)
            for y in range(y_start, y_end):
                off = (y * self.w + x_start) * 3
                self.pix[off : off + len(row)] = row
        else:
            for y in range(y_start, y_end):
                for x in range(x_start, x_end):
                    self.blend_px(x, y, rgb, alpha)

    def stroke_rect(self, x0: int, y0: int, w: int, h: int, rgb: Tuple[int, int, int], alpha: float = 1.0) -> None:
        self.fill_rect(x0, y0, w, 1, rgb, alpha)
        self.fill_rect(x0, y0 + h - 1, w, 1, rgb, alpha)
        self.fill_rect(x0, y0, 1, h, rgb, alpha)
        self.fill_rect(x0 + w - 1, y0, 1, h, rgb, alpha)

    def fill_poly(self, pts: Sequence[Tuple[float, float]], rgb: Tuple[int, int, int], alpha: float) -> None:
        if len(pts) < 3 or alpha <= 0.0:
            return
        ys = [p[1] for p in pts]
        y_min = max(0, int(math.floor(min(ys))))
        y_max = min(self.h - 1, int(math.ceil(max(ys))))
        n = len(pts)
        for y in range(y_min, y_max + 1):
            yf = y + 0.5
            xs: List[float] = []
            j = n - 1
            for i in range(n):
                xi, yi = pts[i]
                xj, yj = pts[j]
                if (yi <= yf < yj) or (yj <= yf < yi):
                    xs.append(xi + (yf - yi) * (xj - xi) / (yj - yi))
                j = i
            xs.sort()
            for k in range(0, len(xs) - 1, 2):
                x0 = max(0, int(math.ceil(xs[k])))
                x1 = min(self.w - 1, int(math.floor(xs[k + 1])))
                for x in range(x0, x1 + 1):
                    self.blend_px(x, y, rgb, alpha)

    def draw_disc(self, cx: float, cy: float, radius: float, rgb: Tuple[int, int, int], alpha: float = 1.0) -> None:
        x0 = max(0, int(math.floor(cx - radius - 1.5)))
        x1 = min(self.w - 1, int(math.ceil(cx + radius + 1.5)))
        y0 = max(0, int(math.floor(cy - radius - 1.5)))
        y1 = min(self.h - 1, int(math.ceil(cy + radius + 1.5)))
        for y in range(y0, y1 + 1):
            dy = y - cy
            for x in range(x0, x1 + 1):
                d = math.hypot(x - cx, dy)
                if d <= radius + 1.0:
                    cov = 1.0 if d <= radius - 0.5 else max(0.0, (radius + 1.0 - d) / 1.5)
                    self.blend_px(x, y, rgb, alpha * cov)

    def draw_segment(
        self,
        p0: Tuple[float, float],
        p1: Tuple[float, float],
        rgb: Tuple[int, int, int],
        thickness: float = 1.8,
        alpha: float = 1.0,
    ) -> None:
        x0, y0 = p0
        x1, y1 = p1
        dx, dy = x1 - x0, y1 - y0
        seg_len2 = dx * dx + dy * dy
        rad = max(0.75, thickness * 0.5)
        bx0 = max(0, int(math.floor(min(x0, x1) - rad - 1.2)))
        bx1 = min(self.w - 1, int(math.ceil(max(x0, x1) + rad + 1.2)))
        by0 = max(0, int(math.floor(min(y0, y1) - rad - 1.2)))
        by1 = min(self.h - 1, int(math.ceil(max(y0, y1) + rad + 1.2)))
        for y in range(by0, by1 + 1):
            for x in range(bx0, bx1 + 1):
                if seg_len2 < 1e-6:
                    dist = math.hypot(x - x0, y - y0)
                else:
                    t = max(0.0, min(1.0, ((x - x0) * dx + (y - y0) * dy) / seg_len2))
                    dist = math.hypot(x - (x0 + t * dx), y - (y0 + t * dy))
                if dist <= rad + 1.0:
                    cov = 1.0 if dist <= rad - 0.35 else max(0.0, (rad + 1.0 - dist) / 1.35)
                    self.blend_px(x, y, rgb, alpha * cov)

    def draw_polyline(
        self,
        pts: Sequence[Tuple[float, float]],
        rgb: Tuple[int, int, int],
        thickness: float = 1.8,
        alpha: float = 1.0,
        closed: bool = False,
    ) -> None:
        if len(pts) < 2:
            return
        for i in range(len(pts) - 1):
            self.draw_segment(pts[i], pts[i + 1], rgb, thickness=thickness, alpha=alpha)
        if closed:
            self.draw_segment(pts[-1], pts[0], rgb, thickness=thickness, alpha=alpha)

    def draw_circle(
        self,
        cx: float,
        cy: float,
        radius: float,
        rgb: Tuple[int, int, int],
        thickness: float = 1.4,
        alpha: float = 0.7,
        dashed: bool = False,
    ) -> None:
        steps = max(48, int(radius * 2.2))
        pts = [
            (cx + radius * math.cos(2.0 * math.pi * i / steps), cy + radius * math.sin(2.0 * math.pi * i / steps))
            for i in range(steps)
        ]
        for i in range(steps):
            if dashed and (i % 4) >= 2:
                continue
            self.draw_segment(pts[i], pts[(i + 1) % steps], rgb, thickness=thickness, alpha=alpha)

    def draw_text(self, x: int, y: int, text: str, rgb: Tuple[int, int, int], scale: int = 1, alpha: float = 1.0) -> None:
        cursor = x
        for ch in text.upper():
            glyph = _FONT_5X7.get(ch, _FONT_5X7[" "])
            for row_i, bits in enumerate(glyph):
                for col_i in range(5):
                    if bits & (1 << (4 - col_i)):
                        self.fill_rect(cursor + col_i * scale, y + row_i * scale, scale, scale, rgb, alpha)
            cursor += 6 * scale


def _map_pts(pts: Sequence[Tuple[float, float]], x0: float, y0: float, w: float, h: float) -> List[Tuple[float, float]]:
    return [(x0 + px * w, y0 + py * h) for px, py in pts]


def _map_radial_pts(pts: Sequence[Tuple[float, float]], x0: float, y0: float, w: float, h: float) -> List[Tuple[float, float]]:
    side = min(w, h)
    ox = x0 + (w - side) * 0.5
    oy = y0 + (h - side) * 0.5
    return [(ox + px * side, oy + py * side) for px, py in pts]


def _render_panel_artwork(
    buf: _CanvasBuffer,
    style: Dict[str, Any],
    ax: float,
    ay: float,
    aw: float,
    ah: float,
    phase: float,
) -> None:
    p1 = _hex_to_rgb(style["primary"])
    p2 = _hex_to_rgb(style["secondary"])
    p3 = _hex_to_rgb(style["tertiary"])
    ink = _hex_to_rgb(style["ink"])
    sid = style["id"]

    # Subtle ambient radial glow centered in art stage
    cx, cy = ax + aw * 0.5, ay + ah * 0.5
    side = min(aw, ah)
    rx0, ry0 = cx - side * 0.5, cy - side * 0.5
    buf.draw_disc(cx, cy, side * 0.45, p1, alpha=0.07)
    buf.draw_disc(cx, cy, side * 0.25, p2, alpha=0.06)

    if sid == "auroraSilkRibbon":
        cols = (p1, p2, p3)
        for layer in range(3):
            pts = _map_pts(aurora_silk_ribbon_points(layer, phase), ax, ay, aw, ah)
            half_h = ah * (0.095 - layer * 0.016)
            upper = [(x, y - half_h) for x, y in pts]
            lower = [(x, y + half_h) for x, y in reversed(pts)]
            buf.fill_poly(upper + lower, cols[layer], alpha=0.24)
            buf.draw_polyline(pts, cols[layer], thickness=5.4, alpha=0.22)
            buf.draw_polyline(pts, cols[layer], thickness=2.1, alpha=0.95)
    elif sid == "inkSumiBloom":
        cols = (p1, p2, p3)
        for petal in range(6):
            pts = _map_radial_pts(sumi_ink_petal_contour(petal, phase=phase), ax, ay, aw, ah)
            c = cols[petal % 3]
            buf.fill_poly(pts, c, alpha=0.22 if petal % 2 == 0 else 0.15)
            buf.draw_polyline(pts, c, thickness=1.6, alpha=0.82, closed=True)
        buf.draw_disc(cx, cy, side * 0.10, p2, alpha=0.35)
        buf.draw_disc(cx, cy, side * 0.055, ink, alpha=0.82)
    elif sid == "moltenWaxPour":
        cols = (p1, p2, p3)
        for strand in range(3):
            pts = _map_radial_pts(molten_wax_spiral_points(strand, phase), ax, ay, aw, ah)
            buf.draw_polyline(pts, cols[strand], thickness=7.5 if strand == 0 else 5.0, alpha=0.24)
            buf.draw_polyline(pts, cols[strand], thickness=4.0 if strand == 0 else 2.5, alpha=0.92)
        ring_r = side * 0.36
        buf.draw_circle(cx, cy, ring_r, p3, thickness=2.2, alpha=0.88)
        fox_box = side * 0.44
        fox_pts = _map_pts(FOX_HEAD_OUTLINE, cx - fox_box * 0.5, cy - fox_box * 0.5, fox_box, fox_box)
        buf.fill_poly(fox_pts, ink, alpha=0.28)
        buf.draw_polyline(fox_pts, p3, thickness=1.5, alpha=0.95, closed=True)
    elif sid == "celestialOrrery":
        outer_r = side * 0.44
        buf.draw_circle(cx, cy, outer_r, p1, thickness=1.3, alpha=0.40, dashed=True)
        buf.draw_circle(cx, cy, outer_r / GOLDEN_RATIO, p3, thickness=1.1, alpha=0.44)
        cols = (p1, p2, p3)
        for orbit in range(3):
            pts = _map_radial_pts(celestial_orrery_lissajous_points(orbit, phase), ax, ay, aw, ah)
            buf.draw_polyline(pts, cols[orbit], thickness=1.9 if orbit == 0 else 1.3, alpha=0.80, closed=True)
            nx, ny = celestial_orrery_node(orbit, phase)
            px, py = rx0 + nx * side, ry0 + ny * side
            buf.draw_disc(px, py, 7.0 if orbit == 0 else 5.2, cols[orbit], alpha=0.28)
            buf.draw_disc(px, py, 3.8 if orbit == 0 else 2.8, cols[orbit], alpha=0.98)
        buf.draw_disc(cx, cy, 4.0, p1, alpha=0.98)
    elif sid == "prismCausticWave":
        fx, fy, fw, fh = int(ax + aw * 0.08), int(ay + ah * 0.14), int(aw * 0.84), int(ah * 0.72)
        buf.fill_rect(fx, fy, fw, fh, p1, alpha=0.09)
        buf.stroke_rect(fx, fy, fw, fh, ink, alpha=0.26)
        cols = (p1, p2, p3, ink)
        for band in range(4):
            pts = _map_pts(prism_caustic_wave_points(band, phase), ax, ay, aw, ah)
            c = cols[band % 4]
            buf.draw_polyline(pts, c, thickness=8.2, alpha=0.22)
            buf.draw_polyline(pts, c, thickness=2.0, alpha=0.95)
    elif sid == "kineticPaperFold":
        quads = kinetic_paper_fold_quads(phase)
        tints = (p1, p2, p3, p1)
        for idx, q in enumerate(quads):
            pts = _map_pts(q, ax, ay, aw, ah)
            tint = tints[idx % 4]
            buf.fill_poly(pts, tint, alpha=0.28 if idx == 0 else 0.19)
            buf.draw_polyline(pts, ink, thickness=1.5, alpha=0.78, closed=True)
            buf.draw_segment(pts[0], pts[2], tint, thickness=1.1, alpha=0.62)


def render_storyboard_png(out_path: Path, phase: float = 0.25) -> Dict[str, Any]:
    """Render a crisp 960x640 pure-Python 3x2 storyboard PNG showcasing all 6 flowy waiting canvases."""
    width, height = 960, 640
    bg = (6, 11, 17)
    buf = _CanvasBuffer(width, height, bg)

    # Top title strip
    buf.fill_rect(0, 0, width, 54, (11, 19, 28), 1.0)
    buf.fill_rect(0, 53, width, 1, (45, 212, 191), 0.38)
    buf.draw_text(18, 13, "SELFWARE SOVEREIGN FLOWY LOADING KIT - 6 GENERATIVE CANVASES", (240, 253, 250), scale=2)
    buf.draw_text(18, 35, "BIT-EXACT SWIFTUI + COMPOSE + WEB | HONEST PROGRESS | REDUCE MOTION READY | 0 B CLOUD EGRESS", (153, 213, 206), scale=1)

    panel_w, panel_h = 296, 272
    gap_x, gap_y = 18, 18
    margin_x, top_y = 18, 66
    panel_phases = (0.18, 0.25, 0.31, 0.22, 0.34, 0.25)

    for idx, style in enumerate(CANVAS_STYLES):
        col = idx % 3
        row = idx // 3
        px = margin_x + col * (panel_w + gap_x)
        py = top_y + row * (panel_h + gap_y)

        surf = _hex_to_rgb(style["surface"])
        prim = _hex_to_rgb(style["primary"])
        ink = _hex_to_rgb(style["ink"])
        muted = _hex_to_rgb(style["muted"])

        buf.fill_rect(px, py, panel_w, panel_h, surf, 1.0)
        buf.stroke_rect(px, py, panel_w, panel_h, prim, 0.45)

        art_x, art_y, art_w, art_h = px + 8, py + 8, panel_w - 16, 194
        buf.stroke_rect(art_x, art_y, art_w, art_h, ink, 0.14)
        _render_panel_artwork(buf, style, float(art_x), float(art_y), float(art_w), float(art_h), panel_phases[idx])

        # Panel footer title + wire ID + honest progress readout
        cap_y = py + 210
        buf.draw_text(px + 12, cap_y, f"{style['index']}. {style['name']}", ink, scale=1)
        buf.draw_text(px + 12, cap_y + 14, style["wire_id"], prim, scale=1)

        loaded = style["sample_loaded_mib"]
        total = style["sample_total_mib"]
        if loaded is not None and total:
            frac = min(1.0, max(0.0, loaded / total))
            bar_x, bar_y, bar_w, bar_h = px + 12, cap_y + 30, panel_w - 24, 6
            buf.fill_rect(bar_x, bar_y, bar_w, bar_h, ink, 0.16)
            buf.fill_rect(bar_x, bar_y, max(6, int(bar_w * frac)), bar_h, prim, 0.95)
            buf.draw_text(px + 12, cap_y + 42, f"{int(loaded)}/{int(total)} MIB ({int(round(frac * 100))}%) | 0 B EGRESS", muted, scale=1)
        else:
            buf.draw_text(px + 12, cap_y + 34, "INDETERMINATE | 0 B CLOUD EGRESS", muted, scale=1)

    out_path.parent.mkdir(parents=True, exist_ok=True)
    _write_png_rgb(out_path, width, height, buf.pix)
    return {
        "path": str(out_path),
        "width": width,
        "height": height,
        "bytes": out_path.stat().st_size,
        "panels_rendered": len(CANVAS_STYLES),
        "phase_default": phase,
    }


def _svg_pts(pts: Sequence[Tuple[float, float]], w: float = 320.0, h: float = 200.0) -> str:
    return " ".join(f"{x * w:.2f},{y * h:.2f}" for x, y in pts)


def _svg_radial_pts(pts: Sequence[Tuple[float, float]], w: float = 320.0, h: float = 200.0) -> str:
    side = min(w, h)
    ox, oy = (w - side) * 0.5, (h - side) * 0.5
    return " ".join(f"{ox + x * side:.2f},{oy + y * side:.2f}" for x, y in pts)


def build_style_svg(
    style: Dict[str, Any],
    *,
    phase: float = REDUCED_MOTION_FROZEN_PHASE,
    svg_id: str,
    width: int = 320,
    height: int = 200,
    decorative: bool = False,
) -> str:
    """Build a self-contained inline SVG with ZERO `url(...)` references for any of the 6 styles."""
    w, h = float(width), float(height)
    side = min(w, h)
    ox, oy = (w - side) * 0.5, (h - side) * 0.5
    sid = style["id"]
    p1, p2, p3, ink, surf = style["primary"], style["secondary"], style["tertiary"], style["ink"], style["surface"]
    parts: List[str] = [
        f'<rect x="0" y="0" width="{width}" height="{height}" rx="12" fill="{surf}"/>',
        f'<circle cx="{w*0.5:.1f}" cy="{h*0.5:.1f}" r="{side*0.45:.1f}" fill="{p1}" opacity="0.08"/>',
    ]
    if sid == "auroraSilkRibbon":
        cols = (p1, p2, p3)
        for layer in range(3):
            pts = aurora_silk_ribbon_points(layer, phase)
            half_h = 0.085 - layer * 0.014
            poly_pts = [(x, max(0.02, y - half_h)) for x, y in pts] + [(x, min(0.98, y + half_h)) for x, y in reversed(pts)]
            parts.append(f'<polygon class="flowy-ribbon-{layer}" points="{_svg_pts(poly_pts, w, h)}" fill="{cols[layer]}" opacity="0.24"/>')
            parts.append(f'<polyline class="flowy-spine-{layer}" points="{_svg_pts(pts, w, h)}" fill="none" stroke="{cols[layer]}" stroke-width="2.4" stroke-linecap="round" opacity="0.94"/>')
    elif sid == "inkSumiBloom":
        cols = (p1, p2, p3)
        for petal in range(6):
            pts = sumi_ink_petal_contour(petal, phase=phase)
            c = cols[petal % 3]
            op = "0.24" if petal % 2 == 0 else "0.16"
            parts.append(f'<polygon class="flowy-petal-{petal}" points="{_svg_radial_pts(pts, w, h)}" fill="{c}" opacity="{op}" stroke="{c}" stroke-width="1.4" stroke-opacity="0.80"/>')
        parts.append(f'<circle cx="{w*0.5:.1f}" cy="{h*0.5:.1f}" r="{side*0.095:.1f}" fill="{p2}" opacity="0.35"/>')
        parts.append(f'<circle cx="{w*0.5:.1f}" cy="{h*0.5:.1f}" r="{side*0.05:.1f}" fill="{ink}" opacity="0.85"/>')
    elif sid == "moltenWaxPour":
        cols = (p1, p2, p3)
        for strand in range(3):
            pts = molten_wax_spiral_points(strand, phase)
            sw = "4.8" if strand == 0 else "3.0"
            parts.append(f'<polyline class="flowy-spiral-{strand}" points="{_svg_radial_pts(pts, w, h)}" fill="none" stroke="{cols[strand]}" stroke-width="{sw}" stroke-linecap="round" opacity="0.88"/>')
        ring_r = side * 0.36
        parts.append(f'<circle cx="{w*0.5:.1f}" cy="{h*0.5:.1f}" r="{ring_r:.1f}" fill="none" stroke="{p3}" stroke-width="2.2" opacity="0.86"/>')
        fox_box = side * 0.44
        fx0, fy0 = w * 0.5 - fox_box * 0.5, h * 0.5 - fox_box * 0.5
        fpts = " ".join(f"{fx0 + x * fox_box:.2f},{fy0 + y * fox_box:.2f}" for x, y in FOX_HEAD_OUTLINE)
        parts.append(f'<polygon points="{fpts}" fill="{ink}" opacity="0.28" stroke="{p3}" stroke-width="1.4"/>')
    elif sid == "celestialOrrery":
        outer_r = side * 0.44
        parts.append(f'<circle cx="{w*0.5:.1f}" cy="{h*0.5:.1f}" r="{outer_r:.1f}" fill="none" stroke="{p1}" stroke-width="1.2" stroke-dasharray="4 4" opacity="0.40"/>')
        parts.append(f'<circle cx="{w*0.5:.1f}" cy="{h*0.5:.1f}" r="{outer_r/GOLDEN_RATIO:.1f}" fill="none" stroke="{p3}" stroke-width="1.1" opacity="0.44"/>')
        cols = (p1, p2, p3)
        for orbit in range(3):
            pts = celestial_orrery_lissajous_points(orbit, phase)
            parts.append(f'<polygon class="flowy-orbit-{orbit}" points="{_svg_radial_pts(pts, w, h)}" fill="none" stroke="{cols[orbit]}" stroke-width="{1.8 if orbit == 0 else 1.25}" opacity="0.80"/>')
            nx, ny = celestial_orrery_node(orbit, phase)
            parts.append(f'<circle class="flowy-node-{orbit}" cx="{ox + nx*side:.2f}" cy="{oy + ny*side:.2f}" r="{4.4 if orbit == 0 else 3.2}" fill="{cols[orbit]}"/>')
        parts.append(f'<circle cx="{w*0.5:.1f}" cy="{h*0.5:.1f}" r="4.0" fill="{p1}"/>')
    elif sid == "prismCausticWave":
        parts.append(f'<rect x="{w*0.08:.1f}" y="{h*0.14:.1f}" width="{w*0.84:.1f}" height="{h*0.72:.1f}" rx="12" fill="{p1}" opacity="0.09" stroke="{ink}" stroke-opacity="0.24"/>')
        cols = (p1, p2, p3, ink)
        for band in range(4):
            pts = prism_caustic_wave_points(band, phase)
            c = cols[band % 4]
            parts.append(f'<polyline class="flowy-caustic-glow-{band}" points="{_svg_pts(pts, w, h)}" fill="none" stroke="{c}" stroke-width="8.0" stroke-linecap="round" opacity="0.22"/>')
            parts.append(f'<polyline class="flowy-caustic-{band}" points="{_svg_pts(pts, w, h)}" fill="none" stroke="{c}" stroke-width="2.0" stroke-linecap="round" opacity="0.94"/>')
    elif sid == "kineticPaperFold":
        quads = kinetic_paper_fold_quads(phase)
        tints = (p1, p2, p3, p1)
        for idx, q in enumerate(quads):
            c = tints[idx % 4]
            parts.append(f'<polygon class="flowy-quad-{idx}" points="{_svg_pts(q, w, h)}" fill="{c}" opacity="{0.28 if idx == 0 else 0.19}" stroke="{ink}" stroke-width="1.4" stroke-opacity="0.72"/>')
            parts.append(f'<line class="flowy-crease-{idx}" x1="{q[0][0]*w:.2f}" y1="{q[0][1]*h:.2f}" x2="{q[2][0]*w:.2f}" y2="{q[2][1]*h:.2f}" stroke="{c}" stroke-width="1.1" stroke-dasharray="3 3" opacity="0.65"/>')

    aria = 'aria-hidden="true"' if decorative else f'role="img" aria-label="{style["name"]} generative waiting artwork"'
    return (
        f'<svg id="{svg_id}" class="flowy-svg" data-style="{sid}" viewBox="0 0 {width} {height}" '
        f'width="{width}" height="{height}" {aria}>' + "".join(parts) + "</svg>"
    )


def _build_css() -> str:
    return """
    :root {
      --bg: #070C12; --bg-card: #0F1722; --bg-surface: #152130;
      --line: #273A4E; --fg: #F1F8F6; --muted: #A9C2BA;
      --accent: #2DD4BF; --on-accent: #04201C;
    }
    [data-theme="light"] {
      --bg: #F6F5F0; --bg-card: #FFFFFF; --bg-surface: #ECEAE2;
      --line: #C7C5BC; --fg: #111827; --muted: #3F4A59;
      --accent: #0F766E; --on-accent: #FFFFFF;
    }
    [data-theme="aaa"] {
      --bg: #000000; --bg-card: #0A0A0C; --bg-surface: #141418;
      --line: #E4E4E7; --fg: #FFFFFF; --muted: #E4E4E7;
      --accent: #FDE047; --on-accent: #000000;
    }
    * { box-sizing: border-box; }
    body { margin: 0; font-family: system-ui, -apple-system, sans-serif; background: var(--bg); color: var(--fg); line-height: 1.5; }
    .site-head, .site-foot { max-width: 72rem; margin: 0 auto; padding: 1rem 1.25rem; color: var(--muted); font-size: 0.92rem; }
    .site-head { display: flex; flex-wrap: wrap; justify-content: space-between; align-items: center; gap: 0.75rem; border-bottom: 1px solid var(--line); }
    .site-head nav { display: flex; gap: 1.25rem; flex-wrap: wrap; }
    .site-head a { color: var(--accent); font-weight: 700; text-decoration: none; padding: 0.35rem 0.25rem; }
    .site-head a:focus-visible, button:focus-visible { outline: 3px solid var(--accent); outline-offset: 3px; }
    main { max-width: 72rem; margin: 0 auto; padding: 1.75rem 1.25rem 3.5rem; }
    h1 { font-size: clamp(1.5rem, 2.8vw, 2.1rem); margin: 0 0 0.5rem; }
    h2 { font-size: 1.3rem; margin: 2.25rem 0 0.85rem; }
    h3 { font-size: 1rem; margin: 0 0 0.25rem; }
    .lead { margin: 0 0 1.25rem; color: var(--muted); max-width: 64ch; }
    .toolbar { display: flex; flex-wrap: wrap; gap: 0.5rem; margin-bottom: 1.25rem; align-items: center; }
    .chip { background: var(--bg-surface); color: var(--fg); border: 1px solid var(--line); border-radius: 999px; padding: 0.55rem 0.95rem; min-height: 44px; font-weight: 600; font-size: 0.88rem; cursor: pointer; }
    .chip[aria-pressed="true"] { background: var(--accent); color: var(--on-accent); border-color: var(--accent); }
    .hero-stage { display: grid; grid-template-columns: repeat(auto-fit, minmax(280px, 1fr)); gap: 1.5rem; align-items: center; background: var(--bg-card); border: 1px solid var(--line); border-radius: 1.25rem; padding: 1.5rem; }
    .canvas-wrap { width: 100%; border-radius: 1rem; overflow: hidden; border: 1px solid var(--line); background: #070C12; }
    .flowy-svg { display: block; width: 100%; height: auto; }
    .meta-panel { display: flex; flex-direction: column; gap: 0.75rem; }
    .wire-pill { display: inline-block; font-family: ui-monospace, monospace; font-size: 0.82rem; padding: 0.28rem 0.65rem; border-radius: 999px; background: var(--bg-surface); border: 1px solid var(--line); color: var(--fg); }
    .progress-track { width: 100%; height: 10px; border-radius: 999px; background: var(--bg-surface); overflow: hidden; border: 1px solid var(--line); }
    .progress-fill { height: 100%; background: var(--accent); border-radius: 999px; transition: width 220ms ease; }
    .status-line { margin: 0; font-family: ui-monospace, monospace; font-size: 0.86rem; color: var(--muted); }
    .gallery-grid { display: grid; grid-template-columns: repeat(auto-fit, minmax(270px, 1fr)); gap: 1rem; }
    .gallery-card { background: var(--bg-card); border: 1px solid var(--line); border-radius: 1rem; padding: 0.9rem; display: flex; flex-direction: column; gap: 0.65rem; text-align: left; color: var(--fg); cursor: pointer; min-height: 44px; }
    .gallery-card[aria-pressed="true"] { border-color: var(--accent); box-shadow: 0 0 0 2px var(--accent); }
    .card-desc { margin: 0; font-size: 0.88rem; color: var(--muted); }
    .card-meta { margin: 0; font-family: ui-monospace, monospace; font-size: 0.78rem; color: var(--muted); }
    @keyframes calmPulse { 0%, 100% { opacity: 0.85; } 50% { opacity: 1.0; } }
    .live-dot { display: inline-block; width: 8px; height: 8px; border-radius: 999px; background: var(--accent); margin-right: 6px; animation: calmPulse 2.4s ease-in-out infinite; }
    body.reduce-motion .live-dot { animation: none; }
    @media (prefers-reduced-motion: reduce) {
      .live-dot, .progress-fill { animation: none !important; transition: none !important; }
    }
    """


def _build_js(styles_json: str) -> str:
    return f"""
    (() => {{
      const STYLES = {styles_json};
      const FOX_OUTLINE = {json.dumps(list(FOX_HEAD_OUTLINE))};
      const GOLDEN = {GOLDEN_RATIO};
      const FROZEN_PHASE = {REDUCED_MOTION_FROZEN_PHASE};
      let activeId = STYLES[0].id;
      let progressMode = 'measured';
      const mq = window.matchMedia ? window.matchMedia('(prefers-reduced-motion: reduce)') : {{ matches: false }};
      let reduceMotion = Boolean(mq.matches);
      const startTime = performance.now();

      const heroSvg = document.getElementById('hero-flowy-svg');
      const heroTitle = document.getElementById('hero-phase-title');
      const heroSub = document.getElementById('hero-phase-sub');
      const heroWire = document.getElementById('hero-wire-id');
      const heroTag = document.getElementById('hero-telemetry-tag');
      const heroProgressText = document.getElementById('hero-progress-text');
      const heroBarWrap = document.getElementById('hero-bar-wrap');
      const heroBarFill = document.getElementById('hero-bar-fill');
      const reduceBtn = document.getElementById('btn-reduce-motion');
      const modeBtn = document.getElementById('btn-progress-mode');

      function clampU(v, lo = 0.04, hi = 0.96) {{ return Math.min(hi, Math.max(lo, v)); }}
      function effPhase(raw) {{ if (reduceMotion) return FROZEN_PHASE; const w = raw - Math.floor(raw); return w >= 1 ? 0 : Math.max(0, w); }}
      function ptsStr(pts, w, h) {{ return pts.map(p => (p[0]*w).toFixed(2) + ',' + (p[1]*h).toFixed(2)).join(' '); }}
      function radialPtsStr(pts, w, h) {{ const s = Math.min(w, h), ox = (w - s) * 0.5, oy = (h - s) * 0.5; return pts.map(p => (ox + p[0]*s).toFixed(2) + ',' + (oy + p[1]*s).toFixed(2)).join(' '); }}

      function auroraPts(layer, p, n = 48) {{
        const tau = 2 * Math.PI * p, baseY = 0.32 + layer * 0.17, out = [];
        for (let i = 0; i < n; i++) {{
          const t = i / (n - 1), x = 0.04 + 0.92 * t;
          const w1 = 0.13 * Math.sin(t * 2 * Math.PI * (1.15 + 0.15 * layer) + tau + layer * 1.1);
          const w2 = 0.055 * Math.cos(t * 3 * Math.PI - tau + layer * 2.0);
          out.push([x, clampU(baseY + w1 + w2, 0.06, 0.94)]);
        }}
        return out;
      }}
      function petalPts(idx, p, total = 6, n = 40) {{
        const tau = 2 * Math.PI * p;
        const a = (idx / total) * 2 * Math.PI + 0.35 * Math.sin(tau);
        const bloom = 0.80 + 0.14 * Math.sin(tau + idx * (Math.PI / 3));
        const off = 0.165 * bloom, cx = 0.5 + off * Math.cos(a), cy = 0.5 + off * Math.sin(a);
        const ca = Math.cos(a), sa = Math.sin(a), out = [];
        for (let i = 0; i < n; i++) {{
          const th = (i / n) * 2 * Math.PI;
          const rl = (0.145 * bloom) * (1 + 0.42 * Math.cos(th) + 0.12 * Math.sin(2 * th + idx));
          const lx = rl * Math.cos(th) * 1.18, ly = rl * Math.sin(th) * 0.72;
          out.push([clampU(cx + lx * ca - ly * sa), clampU(cy + lx * sa + ly * ca)]);
        }}
        return out;
      }}
      function spiralPts(strand, p, n = 64) {{
        const tau = 2 * Math.PI * p, out = [];
        for (let i = 0; i < n; i++) {{
          const t = i / (n - 1);
          const th = strand * (2 * Math.PI / 3) + t * 2.1 * 2 * Math.PI - tau;
          const r = 0.42 * (1 - 0.74 * t) + 0.018 * Math.sin(6 * t * Math.PI + tau + strand);
          out.push([clampU(0.5 + r * Math.cos(th)), clampU(0.5 + r * Math.sin(th))]);
        }}
        return out;
      }}
      function lissajousPts(orbit, p, n = 72) {{
        const ratios = [[2,3],[3,5],[5,8]], [fa, fb] = ratios[orbit % 3];
        const amp = 0.38 - (orbit % 3) * 0.065, dir = (orbit % 2 === 0) ? 1 : -1;
        const delta = Math.PI / 4 + Math.PI * p * dir, out = [];
        for (let i = 0; i < n; i++) {{
          const u = (i / n) * 2 * Math.PI;
          out.push([clampU(0.5 + amp * Math.sin(fa * u + delta)), clampU(0.5 + amp * Math.sin(fb * u))]);
        }}
        return out;
      }}
      function lissajousNode(orbit, p) {{
        const ratios = [[2,3],[3,5],[5,8]], [fa, fb] = ratios[orbit % 3];
        const amp = 0.38 - (orbit % 3) * 0.065, dir = (orbit % 2 === 0) ? 1 : -1;
        const delta = Math.PI / 4 + Math.PI * p * dir;
        const u = 2 * Math.PI * p + (orbit % 3) * (2 * Math.PI / 3);
        return [clampU(0.5 + amp * Math.sin(fa * u + delta)), clampU(0.5 + amp * Math.sin(fb * u))];
      }}
      function causticPts(band, p, n = 56) {{
        const tau = 2 * Math.PI * p, cy = 0.24 + band * 0.17, out = [];
        for (let i = 0; i < n; i++) {{
          const t = i / (n - 1), x = 0.06 + 0.88 * t;
          const c1 = 0.095 * Math.sin(t * 3 * Math.PI + tau + band * 0.85) * Math.cos(t * 1.5 * Math.PI - tau);
          const c2 = 0.045 * Math.sin(t * 5 * Math.PI - tau + band * 1.4);
          out.push([x, clampU(cy + c1 + c2, 0.06, 0.94)]);
        }}
        return out;
      }}
      function foldQuads(p) {{
        const u = 0.5 - 0.5 * Math.cos(2 * Math.PI * p), sh = (1 - u) * 0.055;
        const T = [[0.13,0.15,0.47,0.46,-1],[0.53,0.15,0.87,0.46,1],[0.13,0.54,0.47,0.85,-1],[0.53,0.54,0.87,0.85,1]];
        return T.map((r, i) => {{
          const bx = i % 2 === 0 ? -0.11 : 0.11, by = i < 2 ? -0.10 : 0.10;
          const x0 = (0.5+bx-0.12) + (r[0]-(0.5+bx-0.12))*u, x1 = (0.5+bx+0.12) + (r[2]-(0.5+bx+0.12))*u;
          const y0 = (0.5+by-0.11) + (r[1]-(0.5+by-0.11))*u, y1 = (0.5+by+0.11) + (r[3]-(0.5+by+0.11))*u;
          const s = sh * r[4];
          return [
            [clampU(x0+s,0.06,0.94), clampU(y0-Math.abs(s)*0.6,0.06,0.94)],
            [clampU(x1+s*0.4,0.06,0.94), clampU(y0+Math.abs(s)*0.4,0.06,0.94)],
            [clampU(x1-s,0.06,0.94), clampU(y1+Math.abs(s)*0.6,0.06,0.94)],
            [clampU(x0-s*0.4,0.06,0.94), clampU(y1-Math.abs(s)*0.4,0.06,0.94)],
          ];
        }});
      }}
      function renderSvgMarkup(style, p, w, h) {{
        const p1 = style.primary, p2 = style.secondary, p3 = style.tertiary, ink = style.ink, surf = style.surface;
        let out = '<rect x="0" y="0" width="' + w + '" height="' + h + '" rx="12" fill="' + surf + '"/>'
          + '<circle cx="' + (w*0.5).toFixed(1) + '" cy="' + (h*0.5).toFixed(1) + '" r="' + (Math.min(w,h)*0.44).toFixed(1) + '" fill="' + p1 + '" opacity="0.08"/>';
        if (style.id === 'auroraSilkRibbon') {{
          const cols = [p1, p2, p3];
          for (let l = 0; l < 3; l++) {{
            const pts = auroraPts(l, p), hh = 0.085 - l * 0.014;
            const poly = pts.map(q => [q[0], Math.max(0.02, q[1]-hh)]).concat(pts.slice().reverse().map(q => [q[0], Math.min(0.98, q[1]+hh)]));
            out += '<polygon points="' + ptsStr(poly,w,h) + '" fill="' + cols[l] + '" opacity="0.24"/>';
            out += '<polyline points="' + ptsStr(pts,w,h) + '" fill="none" stroke="' + cols[l] + '" stroke-width="2.4" stroke-linecap="round" opacity="0.94"/>';
          }}
        }} else if (style.id === 'inkSumiBloom') {{
          const cols = [p1, p2, p3], s = Math.min(w, h);
          for (let k = 0; k < 6; k++) {{
            const pts = petalPts(k, p), c = cols[k % 3];
            out += '<polygon points="' + radialPtsStr(pts,w,h) + '" fill="' + c + '" opacity="' + (k%2===0?'0.24':'0.16') + '" stroke="' + c + '" stroke-width="1.4" stroke-opacity="0.8"/>';
          }}
          out += '<circle cx="' + (w*0.5) + '" cy="' + (h*0.5) + '" r="' + (s*0.095).toFixed(1) + '" fill="' + p2 + '" opacity="0.35"/>';
          out += '<circle cx="' + (w*0.5) + '" cy="' + (h*0.5) + '" r="' + (s*0.05).toFixed(1) + '" fill="' + ink + '" opacity="0.85"/>';
        }} else if (style.id === 'moltenWaxPour') {{
          const cols = [p1, p2, p3], s = Math.min(w, h);
          for (let st = 0; st < 3; st++) {{
            out += '<polyline points="' + radialPtsStr(spiralPts(st,p),w,h) + '" fill="none" stroke="' + cols[st] + '" stroke-width="' + (st===0?'4.8':'3.0') + '" stroke-linecap="round" opacity="0.88"/>';
          }}
          const rr = s*0.36, fb = s*0.44, fx0 = w*0.5-fb*0.5, fy0 = h*0.5-fb*0.5;
          out += '<circle cx="' + (w*0.5) + '" cy="' + (h*0.5) + '" r="' + rr.toFixed(1) + '" fill="none" stroke="' + p3 + '" stroke-width="2.2" opacity="0.86"/>';
          out += '<polygon points="' + FOX_OUTLINE.map(q => (fx0+q[0]*fb).toFixed(2)+','+(fy0+q[1]*fb).toFixed(2)).join(' ') + '" fill="' + ink + '" opacity="0.28" stroke="' + p3 + '" stroke-width="1.4"/>';
        }} else if (style.id === 'celestialOrrery') {{
          const s = Math.min(w, h), ox = (w - s) * 0.5, oy = (h - s) * 0.5, or = s*0.44, cols = [p1, p2, p3];
          out += '<circle cx="' + (w*0.5) + '" cy="' + (h*0.5) + '" r="' + or.toFixed(1) + '" fill="none" stroke="' + p1 + '" stroke-width="1.2" stroke-dasharray="4 4" opacity="0.4"/>';
          out += '<circle cx="' + (w*0.5) + '" cy="' + (h*0.5) + '" r="' + (or/GOLDEN).toFixed(1) + '" fill="none" stroke="' + p3 + '" stroke-width="1.1" opacity="0.44"/>';
          for (let o = 0; o < 3; o++) {{
            out += '<polygon points="' + radialPtsStr(lissajousPts(o,p),w,h) + '" fill="none" stroke="' + cols[o] + '" stroke-width="' + (o===0?'1.8':'1.25') + '" opacity="0.8"/>';
            const nd = lissajousNode(o, p);
            out += '<circle cx="' + (ox + nd[0]*s).toFixed(2) + '" cy="' + (oy + nd[1]*s).toFixed(2) + '" r="' + (o===0?'4.4':'3.2') + '" fill="' + cols[o] + '"/>';
          }}
          out += '<circle cx="' + (w*0.5) + '" cy="' + (h*0.5) + '" r="4.0" fill="' + p1 + '"/>';
        }} else if (style.id === 'prismCausticWave') {{
          const cols = [p1, p2, p3, ink];
          out += '<rect x="' + (w*0.08).toFixed(1) + '" y="' + (h*0.14).toFixed(1) + '" width="' + (w*0.84).toFixed(1) + '" height="' + (h*0.72).toFixed(1) + '" rx="12" fill="' + p1 + '" opacity="0.09" stroke="' + ink + '" stroke-opacity="0.24"/>';
          for (let b = 0; b < 4; b++) {{
            const pts = ptsStr(causticPts(b,p),w,h), c = cols[b%4];
            out += '<polyline points="' + pts + '" fill="none" stroke="' + c + '" stroke-width="8" stroke-linecap="round" opacity="0.22"/>';
            out += '<polyline points="' + pts + '" fill="none" stroke="' + c + '" stroke-width="2" stroke-linecap="round" opacity="0.94"/>';
          }}
        }} else {{
          const qs = foldQuads(p), tints = [p1, p2, p3, p1];
          qs.forEach((q, i) => {{
            const c = tints[i%4];
            out += '<polygon points="' + ptsStr(q,w,h) + '" fill="' + c + '" opacity="' + (i===0?'0.28':'0.19') + '" stroke="' + ink + '" stroke-width="1.4" stroke-opacity="0.72"/>';
            out += '<line x1="' + (q[0][0]*w).toFixed(2) + '" y1="' + (q[0][1]*h).toFixed(2) + '" x2="' + (q[2][0]*w).toFixed(2) + '" y2="' + (q[2][1]*h).toFixed(2) + '" stroke="' + c + '" stroke-width="1.1" stroke-dasharray="3 3" opacity="0.65"/>';
          }});
        }}
        return out;
      }}

      function updateMeta() {{
        const st = STYLES.find(x => x.id === activeId) || STYLES[0];
        heroTitle.textContent = st.phase_title;
        heroSub.textContent = st.subtitle;
        heroWire.textContent = st.wire_id;
        heroTag.textContent = st.telemetry_tag;
        heroSvg.setAttribute('aria-label', st.name + ' generative waiting artwork' + (reduceMotion ? ' (static calm mode)' : ''));
        const hasRealBytes = progressMode === 'measured' && st.sample_loaded_mib !== null && st.sample_total_mib > 0;
        if (hasRealBytes) {{
          const pct = Math.min(100, Math.round((st.sample_loaded_mib / st.sample_total_mib) * 100));
          heroBarWrap.hidden = false;
          heroBarFill.style.width = pct + '%';
          heroProgressText.textContent = st.sample_loaded_mib + ' / ' + st.sample_total_mib + ' MiB (' + pct + '%) · Real Measured Bytes · 0 B Cloud Egress';
        }} else {{
          heroBarWrap.hidden = true;
          heroProgressText.textContent = 'In progress · indeterminate (no fabricated % timer) · 0 B Cloud Egress';
        }}
        document.querySelectorAll('[data-select-style]').forEach(el => {{
          el.setAttribute('aria-pressed', String(el.dataset.selectStyle === st.id));
        }});
      }}

      function renderAllFrames(now) {{
        const elapsed = (now - startTime) / 1000.0;
        const active = STYLES.find(x => x.id === activeId) || STYLES[0];
        heroSvg.innerHTML = renderSvgMarkup(active, effPhase(elapsed / active.cycle_seconds), 480, 280);
        STYLES.forEach(st => {{
          const el = document.getElementById('card-svg-' + st.id);
          if (el) el.innerHTML = renderSvgMarkup(st, effPhase(elapsed / st.cycle_seconds), 320, 196);
        }});
        if (!reduceMotion) requestAnimationFrame(renderAllFrames);
      }}

      function syncReduceMotion(on) {{
        reduceMotion = Boolean(on);
        document.body.classList.toggle('reduce-motion', reduceMotion);
        reduceBtn.setAttribute('aria-pressed', String(reduceMotion));
        reduceBtn.textContent = reduceMotion ? 'Reduce Motion: ON (Static Calm)' : 'Reduce Motion: OFF';
        updateMeta();
        renderAllFrames(performance.now());
      }}

      document.querySelectorAll('[data-select-style]').forEach(el => {{
        el.addEventListener('click', () => {{ activeId = el.dataset.selectStyle; updateMeta(); if (reduceMotion) renderAllFrames(performance.now()); }});
      }});
      document.querySelectorAll('[data-theme-btn]').forEach(btn => {{
        btn.addEventListener('click', () => {{
          const t = btn.dataset.themeBtn;
          if (t === 'dark') document.documentElement.removeAttribute('data-theme');
          else document.documentElement.setAttribute('data-theme', t);
          document.querySelectorAll('[data-theme-btn]').forEach(b => b.setAttribute('aria-pressed', String(b.dataset.themeBtn === t)));
        }});
      }});
      modeBtn.addEventListener('click', () => {{
        progressMode = progressMode === 'measured' ? 'indeterminate' : 'measured';
        modeBtn.setAttribute('aria-pressed', String(progressMode === 'indeterminate'));
        modeBtn.textContent = progressMode === 'measured' ? 'Telemetry: Real Bytes when known' : 'Telemetry: Force Indeterminate';
        updateMeta();
      }});
      reduceBtn.addEventListener('click', () => syncReduceMotion(!reduceMotion));
      syncReduceMotion(reduceMotion);
    }})();
    """


def build_showcase_html() -> str:
    first = CANVAS_STYLES[0]
    hero_svg = build_style_svg(first, phase=REDUCED_MOTION_FROZEN_PHASE, svg_id="hero-flowy-svg", width=480, height=280)
    style_chips = "\n".join(
        f'<button type="button" class="chip" data-select-style="{s["id"]}" aria-pressed="{"true" if i == 0 else "false"}">'
        f'{s["index"]}. {s["name"]}</button>'
        for i, s in enumerate(CANVAS_STYLES)
    )
    gallery_cards = "\n".join(
        f'<button type="button" class="gallery-card" data-select-style="{s["id"]}" aria-pressed="{"true" if i == 0 else "false"}">'
        f'{build_style_svg(s, phase=REDUCED_MOTION_FROZEN_PHASE, svg_id="card-svg-" + s["id"], width=320, height=196, decorative=True)}'
        f'<h3>{s["index"]}. {s["name"]}</h3>'
        f'<p class="card-meta">{s["wire_id"]} · {s["telemetry_tag"]}</p>'
        f'<p class="card-desc">{s["subtitle"]}</p>'
        f'</button>'
        for i, s in enumerate(CANVAS_STYLES)
    )
    styles_json = json.dumps(list(CANVAS_STYLES), ensure_ascii=False)
    css = _build_css()
    js = _build_js(styles_json)
    return f"""<!doctype html>
<html lang="en">
<head>
  <meta charset="utf-8">
  <meta name="viewport" content="width=device-width, initial-scale=1">
  <meta http-equiv="Content-Security-Policy" content="default-src 'none'; style-src 'unsafe-inline'; script-src 'unsafe-inline'; connect-src 'none'; img-src 'self' data:;">
  <title>Selfware SovereignFlowyLoadingKit — 6 Artistic Waiting Canvases</title>
  <style>{css}</style>
</head>
<body>
  <header class="site-head" aria-label="Selfware Sovereign Flowy Loading Kit Header">
    <strong>Selfware SovereignFlowyLoadingKit</strong>
    <nav aria-label="Showcase sections">
      <a href="#live-stage-section">Live Stage</a>
      <a href="#all-six-gallery">All 6 Waiting Canvases</a>
      <a href="#honesty-contract">Honest Telemetry &amp; Accessibility</a>
    </nav>
  </header>
  <main>
    <section id="live-stage-section" aria-label="Interactive Flowy Waiting Canvas Stage">
      <h1>Artistic Flowy Waiting Screens for Local-First AI</h1>
      <p class="lead">Six calm, generative canvases replacing generic spinners across iOS SwiftUI, Android Jetpack Compose, and Sovereign Web — honest byte-or-indeterminate telemetry, full Reduce Motion compliance, zero external assets, and 0 B cloud egress.</p>
      <div class="toolbar" role="group" aria-label="Theme palette selector">
        <button type="button" class="chip" data-theme-btn="dark" aria-pressed="true">Dark Sovereign</button>
        <button type="button" class="chip" data-theme-btn="light" aria-pressed="false">Light Paper</button>
        <button type="button" class="chip" data-theme-btn="aaa" aria-pressed="false">AAA High-Contrast</button>
        <button type="button" class="chip" id="btn-reduce-motion" aria-pressed="false">Reduce Motion: OFF</button>
        <button type="button" class="chip" id="btn-progress-mode" aria-pressed="false">Telemetry: Real Bytes when known</button>
      </div>
      <div class="toolbar" role="group" aria-label="Waiting state selector">
        {style_chips}
      </div>
      <div class="hero-stage">
        <div class="canvas-wrap">{hero_svg}</div>
        <div class="meta-panel">
          <div>
            <span class="wire-pill" id="hero-wire-id">{first["wire_id"]}</span>
            <span class="wire-pill" id="hero-telemetry-tag">{first["telemetry_tag"]}</span>
          </div>
          <h2 id="hero-phase-title" style="margin:0.25rem 0 0;">{first["phase_title"]}</h2>
          <p id="hero-phase-sub" class="card-desc">{first["subtitle"]}</p>
          <div id="hero-bar-wrap" class="progress-track" aria-label="Measured byte progress bar">
            <div id="hero-bar-fill" class="progress-fill" style="width:53%;"></div>
          </div>
          <p id="hero-progress-text" class="status-line" role="status"><span class="live-dot" aria-hidden="true"></span>412 / 780 MiB (53%) · Real Measured Bytes · 0 B Cloud Egress</p>
        </div>
      </div>
    </section>
    <section id="all-six-gallery" aria-label="All Six Generative Waiting Canvases">
      <h2>All 6 Generative Waiting States (Click Any Canvas to Inspect)</h2>
      <div class="gallery-grid">
        {gallery_cards}
      </div>
    </section>
    <section id="honesty-contract" aria-label="Honest Telemetry and Accessibility Guarantees">
      <h2>Honest Telemetry &amp; Accessibility Guarantees</h2>
      <p class="lead">Every canvas strictly honors measured byte progress (`loadedMiB / totalMiB`) or explicit `indeterminate` status with zero fake 0 to 99 percent progress timers. Enabling Reduce Motion freezes every evaluator deterministically at phase 0.25 to render a serene static artwork with zero oscillation.</p>
    </section>
  </main>
  <footer class="site-foot">
    <p>Selfware SovereignFlowyLoadingKit · Bit-Exact iOS SwiftUI, Android Compose &amp; Sovereign Web · 0 B Cloud Egress</p>
  </footer>
  <script>{js}</script>
</body>
</html>
"""


def generate_showcase(out_dir: Path = DEFAULT_OUT_DIR) -> Dict[str, Any]:
    out_dir = Path(out_dir)
    out_dir.mkdir(parents=True, exist_ok=True)
    html_path = out_dir / "index.html"
    png_path = out_dir / "loading_screens_storyboard.png"
    html_text = build_showcase_html()
    html_path.write_text(html_text, encoding="utf-8")
    png_meta = render_storyboard_png(png_path)
    summary = {
        "ok": True,
        "html_path": str(html_path),
        "html_bytes": len(html_text.encode("utf-8")),
        "png_storyboard": png_meta,
        "styles_count": len(CANVAS_STYLES),
        "style_wire_ids": [s["wire_id"] for s in CANVAS_STYLES],
        "zero_url_refs": ("url(" not in html_text.lower()),
    }
    (out_dir / "summary.json").write_text(json.dumps(summary, indent=2) + "\n", encoding="utf-8")
    return summary


def main(argv: Optional[Sequence[str]] = None) -> int:
    ap = argparse.ArgumentParser(description="Build Selfware SovereignFlowyLoadingKit web gallery and 3x2 PNG storyboard.")
    ap.add_argument("--out-dir", type=Path, default=DEFAULT_OUT_DIR)
    args = ap.parse_args(argv)
    rep = generate_showcase(args.out_dir)
    print(json.dumps(rep, indent=2))
    return 0 if rep["ok"] else 1


if __name__ == "__main__":
    raise SystemExit(main())
