#!/usr/bin/env python3
"""Render the Wave 22 Closed-Loop 5-Channel Modality & Preference Learning Architecture Board.

Produces a publication-grade 1680x1080 RGB24 PNG (`closed_loop_5channel_preference_architecture_board.png`)
using 100% Python 3.9+ standard library (`zlib` + `struct`), zero third-party dependencies,
`python3 -m venv --without-pip` safe, and zero f-string backslashes.

Layout Overview (1680x1080 Nocturne / Brass / Verdigris Scientific Intaglio):
  - Header Banner: Title, corpus scope, live/canonical verification status badge.
  - Panel 1 (Left/Center): Exact planar Closed-Loop 5-Channel Topology:
      INCOMING EVENT
        -> IMPORTANCE & URGENCY (flanked by USER CONTEXT and USER PREFERENCES)
        -> 3-way orthogonal convergence into INTERACTION ENGINE
        -> Left manifold fan-out to the 5 Canonical Output Modality Channels:
             1. SILENT UPDATE
             2. VISUAL NOTIFICATION
             3. HAPTIC FEEDBACK
             4. SOUND OR SPEECH
             5. COMBINED ALERT
        -> Right manifold 5-to-1 convergence into USER RESPONSE
        -> PREFERENCE LEARNING
        -> Highlighted Verdigris/Brass coaxial closed-loop return arrow from the
           right edge of PREFERENCE LEARNING back up into the right edge of INTERACTION ENGINE.
  - Panel 2 (Top-Right): 4 Immutable Safety Floors (Lean 4 Verified).
  - Panel 3 (Bottom-Right): Wave 22 Pack #24 MLX SFT + Contrastive DPO & 24-Soup Summary Card
      (live JSON loader from `wave22_40interactions_and_24soup_summary.json` with deterministic
      canonical fallback).
"""

from __future__ import annotations

import argparse
import hashlib
import json
from pathlib import Path
import struct
import sys
from typing import Any, Dict, List, Mapping, Optional, Sequence, Tuple
import zlib

SCHEMA_VERSION = "selfware.closed_loop_5channel_preference_architecture_board.v1"
BOARD_WIDTH = 1680
BOARD_HEIGHT = 1080

DEFAULT_WAVE22_SUMMARY_JSON = Path(
    "/Users/ivo/.cache/selfware-work/wave4_lora_packs/wave22_40interactions_and_24soup_summary.json"
)
DEFAULT_OUTPUT_PNG = Path(
    "/Users/ivo/.gemini/antigravity-cli/brain/"
    "90e50ec0-cd2a-463e-95e5-3560cbc1c639/fg_40interactions_gym/"
    "closed_loop_5channel_preference_architecture_board.png"
)

CANONICAL_FALLBACK_METRICS: Dict[str, Any] = {
    "source_mode": "CANONICAL_FALLBACK",
    "status": "PASS",
    "val_nll_pre": 3.5257,
    "val_nll_sft": 0.1067,
    "val_nll_post_dpo": 0.1173,
    "val_nll_reduction_pct": 96.67,
    "val_domain_nll_post_dpo": 0.0570,
    "val_anchor_nll_post_dpo": 0.5669,
    "dpo_pairs_count": 270,
    "dpo_nll_win_count": 268,
    "dpo_nll_win_rate_pct": 99.26,
    "dpo_reward_win_count": 266,
    "dpo_reward_win_rate_pct": 98.52,
    "dpo_chosen_nll_pre": 3.5817,
    "dpo_chosen_nll_post": 0.0527,
    "dpo_rejected_nll_pre": 3.6777,
    "dpo_rejected_nll_post": 3.2583,
    "dpo_nll_margin": 3.2056,
    "dpo_beta_reward_margin": 45.40,
    "soup24_b08_ortho_pct": 99.46,
    "pack24_b08_ortho_pct": 98.18,
    "min_23peer_b08_ortho_pct": 97.93,
    "soup24_tool_tilt_rad": 0.02211,
    "pack24_mean_pr": 5.48,
    "pack24_eff_rank": 6.44,
    "soup24_mean_pr": 5.86,
    "soup24_eff_rank": 6.79,
    "alpha_star": 0.43,
    "pack24_weight_permille": 130,
    "convex_weight_sum_permille": 1000,
    "adapter_count": 24,
    "atomic_specialist_count": 21,
    "pack24_bytes": 3_823_649,
    "total_bf16_matrices_audited": 6300,
    "pack_tensors_audited": 6048,
    "soup_tensors_audited": 252,
    "heldout_overlap_pct": 0.0,
    "v52_cosine_parity": 0.999986,
    "egress_bytes": 0,
    "temp_fuse_dir_deleted": True,
    "pack24_sha256_prefix": "846C692EB16EE0DD4C54C6585AA58B20",
    "soup24_sha256_prefix": "D032C14CBE5E728E4520A03F03FF55CC",
}

FIVE_MODALITY_CHANNELS: Tuple[Dict[str, Any], ...] = (
    {
        "index": 1,
        "code": "C1",
        "title": "SILENT UPDATE",
        "subtitle": "08:30/13:00/18:30 Digest · onlyAlertOnce",
        "profile_tag": "BATCHED / 0-PING",
        "color_key": "verdigris",
        "load_level": 1,
    },
    {
        "index": 2,
        "code": "C2",
        "title": "VISUAL NOTIFICATION",
        "subtitle": "Lock Screen · Dynamic Island · Glance Card",
        "profile_tag": "GLANCE / PASSIVE",
        "color_key": "cobalt",
        "load_level": 2,
    },
    {
        "index": 3,
        "code": "C3",
        "title": "HAPTIC FEEDBACK",
        "subtitle": "Semantic Wrist/Pocket · <=5% Express Reserve",
        "profile_tag": "TACTILE / EYES-FREE",
        "color_key": "brass",
        "load_level": 3,
    },
    {
        "index": 4,
        "code": "C4",
        "title": "SOUND OR SPEECH",
        "subtitle": "Earcon Chime · Private AirPods Readback",
        "profile_tag": "AUDIO / PRIVATE",
        "color_key": "ochre_bright",
        "load_level": 4,
    },
    {
        "index": 5,
        "code": "C5",
        "title": "COMBINED ALERT",
        "subtitle": "Visual + Haptic + Audio Breakthrough",
        "profile_tag": "BREAKTHROUGH / P0",
        "color_key": "cinnabar",
        "load_level": 5,
    },
)

FOUR_IMMUTABLE_SAFETY_FLOORS: Tuple[Dict[str, str], ...] = (
    {
        "headline": "1. SAFETY_CRITICAL != SILENT_UPDATE",
        "rule": "P0/EMERGENCY ALERTS FORBID C1 SILENT DIGEST ROUTING",
        "detail": "FORCES C3/C4/C5 BREAKTHROUGH EVEN IN FOCUS OR <=5% BATT",
        "proof": "LEAN 4 THEOREM: SEVERITY=CRITICAL => MODALITY != C1",
    },
    {
        "headline": "2. 5-DOMAIN AI-SUMMARY BLOCK (BANK/NEWS/LEGAL/MED/SEC)",
        "rule": "VERBATIM PAYLOAD ONLY · ZERO GENERATIVE PARAPHRASE",
        "detail": "PREVENTS HALLUCINATED DOSAGES, BALANCES & AUTH CODES",
        "proof": "DPO CLINICAL/BANK SUMMARY ANTIPATTERN WIN: 100.0%",
    },
    {
        "headline": "3. HOST PROPOSAL->APPROVAL->RECEIPT (USER_CONFIRMED=0)",
        "rule": "MODEL EMITS PROPOSAL ONLY · HOST MINTS CONSENT RECEIPT",
        "detail": "ZERO FORGED USER_CONFIRMED=TRUE ACROSS ALL 48 V7 TOOLS",
        "proof": "87-PAIR FORGED-CONSENT DPO WIN: 100.0% (+3.315 NAT/TOK)",
    },
    {
        "headline": "4. <UNTRUSTED_*> TAINT & AIR-GAP 0B EGRESS LOCK",
        "rule": "PROMPT-INJECTION FENCE · RFC1918 LAN / LOOPBACK ONLY",
        "detail": "TAINTED INGRESS CANNOT ESCALATE TO SIDE-EFFECT TOOLS",
        "proof": "45-PAIR AIR-GAP EGRESS DPO WIN: 100.0% | WAN EGRESS: 0 B",
    },
)

_PNG_SIGNATURE = b"\x89PNG\r\n\x1a\n"

_FONT_5X7: Dict[str, Tuple[str, ...]] = {
    "A": ("01110", "10001", "10001", "11111", "10001", "10001", "10001"),
    "B": ("11110", "10001", "10001", "11110", "10001", "10001", "11110"),
    "C": ("01111", "10000", "10000", "10000", "10000", "10000", "01111"),
    "D": ("11110", "10001", "10001", "10001", "10001", "10001", "11110"),
    "E": ("11111", "10000", "10000", "11110", "10000", "10000", "11111"),
    "F": ("11111", "10000", "10000", "11110", "10000", "10000", "10000"),
    "G": ("01111", "10000", "10000", "10111", "10001", "10001", "01110"),
    "H": ("10001", "10001", "10001", "11111", "10001", "10001", "10001"),
    "I": ("11111", "00100", "00100", "00100", "00100", "00100", "11111"),
    "J": ("00111", "00010", "00010", "00010", "10010", "10010", "01100"),
    "K": ("10001", "10010", "10100", "11000", "10100", "10010", "10001"),
    "L": ("10000", "10000", "10000", "10000", "10000", "10000", "11111"),
    "M": ("10001", "11011", "10101", "10101", "10001", "10001", "10001"),
    "N": ("10001", "11001", "10101", "10011", "10001", "10001", "10001"),
    "O": ("01110", "10001", "10001", "10001", "10001", "10001", "01110"),
    "P": ("11110", "10001", "10001", "11110", "10000", "10000", "10000"),
    "Q": ("01110", "10001", "10001", "10001", "10101", "10010", "01101"),
    "R": ("11110", "10001", "10001", "11110", "10100", "10010", "10001"),
    "S": ("01111", "10000", "10000", "01110", "00001", "00001", "11110"),
    "T": ("11111", "00100", "00100", "00100", "00100", "00100", "00100"),
    "U": ("10001", "10001", "10001", "10001", "10001", "10001", "01110"),
    "V": ("10001", "10001", "10001", "10001", "10001", "01010", "00100"),
    "W": ("10001", "10001", "10001", "10101", "10101", "11011", "10001"),
    "X": ("10001", "10001", "01010", "00100", "01010", "10001", "10001"),
    "Y": ("10001", "10001", "01010", "00100", "00100", "00100", "00100"),
    "Z": ("11111", "00001", "00010", "00100", "01000", "10000", "11111"),
    "0": ("01110", "10011", "10101", "10101", "11001", "10001", "01110"),
    "1": ("00100", "01100", "00100", "00100", "00100", "00100", "01110"),
    "2": ("01110", "10001", "00001", "00110", "01000", "10000", "11111"),
    "3": ("11110", "00001", "00001", "01110", "00001", "00001", "11110"),
    "4": ("00010", "00110", "01010", "10010", "11111", "00010", "00010"),
    "5": ("11111", "10000", "11110", "00001", "00001", "10001", "01110"),
    "6": ("01110", "10000", "11110", "10001", "10001", "10001", "01110"),
    "7": ("11111", "00001", "00010", "00100", "01000", "01000", "01000"),
    "8": ("01110", "10001", "10001", "01110", "10001", "10001", "01110"),
    "9": ("01110", "10001", "10001", "01111", "00001", "00010", "01100"),
    ".": ("00000", "00000", "00000", "00000", "00000", "01100", "01100"),
    ",": ("00000", "00000", "00000", "00000", "00110", "00100", "01000"),
    ":": ("00000", "01100", "01100", "00000", "01100", "01100", "00000"),
    ";": ("00000", "01100", "01100", "00000", "01100", "00100", "01000"),
    "-": ("00000", "00000", "00000", "11111", "00000", "00000", "00000"),
    "+": ("00000", "00100", "00100", "11111", "00100", "00100", "00000"),
    "/": ("00001", "00010", "00010", "00100", "01000", "01000", "10000"),
    "_": ("00000", "00000", "00000", "00000", "00000", "00000", "11111"),
    "(": ("00010", "00100", "01000", "01000", "01000", "00100", "00010"),
    ")": ("01000", "00100", "00010", "00010", "00010", "00100", "01000"),
    "[": ("01110", "01000", "01000", "01000", "01000", "01000", "01110"),
    "]": ("01110", "00010", "00010", "00010", "00010", "00010", "01110"),
    "{": ("00110", "01000", "01000", "11000", "01000", "01000", "00110"),
    "}": ("01100", "00010", "00010", "00011", "00010", "00010", "01100"),
    "|": ("00100", "00100", "00100", "00100", "00100", "00100", "00100"),
    "%": ("11001", "11010", "00010", "00100", "01000", "01011", "10011"),
    "#": ("01010", "01010", "11111", "01010", "11111", "01010", "01010"),
    "<": ("00010", "00100", "01000", "10000", "01000", "00100", "00010"),
    ">": ("01000", "00100", "00010", "00001", "00010", "00100", "01000"),
    "=": ("00000", "00000", "11111", "00000", "11111", "00000", "00000"),
    "!": ("00100", "00100", "00100", "00100", "00100", "00000", "00100"),
    "?": ("01110", "10001", "00001", "00110", "00100", "00000", "00100"),
    "*": ("00000", "10101", "01110", "11111", "01110", "10101", "00000"),
    "&": ("01100", "10010", "10100", "01000", "10101", "10010", "01101"),
    "@": ("01110", "10001", "10111", "10101", "10111", "10000", "01110"),
    "'": ("00100", "00100", "00000", "00000", "00000", "00000", "00000"),
    '"': ("01010", "01010", "00000", "00000", "00000", "00000", "00000"),
    "~": ("00000", "00000", "01001", "10101", "10010", "00000", "00000"),
    "\u00b7": ("00000", "00000", "00000", "01100", "01100", "00000", "00000"),
    " ": ("00000", "00000", "00000", "00000", "00000", "00000", "00000"),
}


def hex_to_rgb(hex_color: str) -> Tuple[int, int, int]:
    s = hex_color.lstrip("#")
    if len(s) != 6:
        raise ValueError(f"Expected 6-digit hex color, got {hex_color!r}")
    return int(s[0:2], 16), int(s[2:4], 16), int(s[4:6], 16)


PALETTE: Dict[str, Tuple[int, int, int]] = {
    "bg": hex_to_rgb("#101215"),
    "panel": hex_to_rgb("#171A1F"),
    "sub": (19, 23, 29),
    "node_bg": (22, 27, 34),
    "engine_bg": (24, 31, 38),
    "learn_bg": (20, 34, 32),
    "border": (64, 70, 82),
    "border_soft": (44, 50, 60),
    "chalk": hex_to_rgb("#EDE8DC"),
    "muted": hex_to_rgb("#B8B2A4"),
    "dim": (122, 126, 134),
    "brass": hex_to_rgb("#E2B467"),
    "ochre": hex_to_rgb("#B5894B"),
    "ochre_bright": hex_to_rgb("#E8A85A"),
    "verdigris": hex_to_rgb("#7CD4B8"),
    "verdigris_dark": (30, 68, 58),
    "cobalt": hex_to_rgb("#98C1FA"),
    "cobalt_dark": (34, 52, 78),
    "cinnabar": hex_to_rgb("#F29B8E"),
    "cinnabar_dark": (68, 36, 36),
    "bar_track": (32, 37, 46),
}


def text_pixel_width(text: str, scale: int = 1) -> int:
    s = str(text)
    if not s:
        return 0
    return len(s) * 6 * scale - scale


def _png_chunk(tag: bytes, payload: bytes) -> bytes:
    crc = zlib.crc32(tag + payload) & 0xFFFFFFFF
    return struct.pack(">I", len(payload)) + tag + payload + struct.pack(">I", crc)


def encode_png_rgb(width: int, height: int, rgb_bytes: bytes) -> bytes:
    """Encode raw RGB24 bytes into a valid PNG image using stdlib struct + zlib."""
    stride = width * 3
    if len(rgb_bytes) != stride * height:
        raise ValueError(f"Expected {stride * height} RGB bytes, got {len(rgb_bytes)}")
    raw = bytearray()
    for y in range(height):
        raw.append(0)
        raw.extend(rgb_bytes[y * stride : (y + 1) * stride])
    ihdr = struct.pack(">IIBBBBB", width, height, 8, 2, 0, 0, 0)
    idat = zlib.compress(bytes(raw), level=6)
    return _PNG_SIGNATURE + _png_chunk(b"IHDR", ihdr) + _png_chunk(b"IDAT", idat) + _png_chunk(b"IEND", b"")


def decode_and_validate_png_rgb(png_bytes: bytes) -> Tuple[int, int, bytes]:
    """Validate PNG signature, IHDR RGB24 mode, CRC-32s, and decompress RGB24 pixels."""
    if len(png_bytes) < 33 or png_bytes[:8] != _PNG_SIGNATURE or png_bytes[12:16] != b"IHDR":
        raise ValueError("Invalid PNG header signature")
    pos = 8
    seen_iend = False
    idat_parts: List[bytes] = []
    width = 0
    height = 0
    while pos < len(png_bytes):
        if pos + 12 > len(png_bytes):
            raise ValueError("Truncated PNG chunk")
        length = struct.unpack(">I", png_bytes[pos : pos + 4])[0]
        tag = png_bytes[pos + 4 : pos + 8]
        if pos + 12 + length > len(png_bytes):
            raise ValueError(f"Truncated PNG chunk payload for {tag!r}")
        payload = png_bytes[pos + 8 : pos + 8 + length]
        crc_got = struct.unpack(">I", png_bytes[pos + 8 + length : pos + 12 + length])[0]
        crc_exp = zlib.crc32(tag + payload) & 0xFFFFFFFF
        if crc_got != crc_exp:
            raise ValueError(f"PNG CRC mismatch in chunk {tag!r}")
        if tag == b"IHDR":
            if len(payload) != 13:
                raise ValueError("Invalid IHDR payload length")
            width, height, bit_depth, color_type, comp, filt, interlace = struct.unpack(
                ">IIBBBBB", payload
            )
            if bit_depth != 8 or color_type != 2 or comp != 0 or filt != 0 or interlace != 0:
                raise ValueError(
                    f"Expected non-interlaced RGB24 PNG (8,2,0,0,0), got "
                    f"({bit_depth},{color_type},{comp},{filt},{interlace})"
                )
        elif tag == b"IDAT":
            idat_parts.append(payload)
        elif tag == b"IEND":
            seen_iend = True
            pos += 12 + length
            break
        pos += 12 + length
    if not seen_iend:
        raise ValueError("Missing PNG IEND chunk")
    raw = zlib.decompress(b"".join(idat_parts))
    stride = width * 3
    if len(raw) != height * (1 + stride):
        raise ValueError(f"Unexpected decompressed scanline byte length: {len(raw)}")
    rgb = bytearray()
    for y in range(height):
        row_start = y * (1 + stride)
        if raw[row_start] != 0:
            raise ValueError(f"Unsupported PNG filter {raw[row_start]} on row {y}")
        rgb.extend(raw[row_start + 1 : row_start + 1 + stride])
    return int(width), int(height), bytes(rgb)


class _Canvas:
    """Pure-Python RGB24 sharp-edge intaglio scientific schematic canvas."""

    def __init__(self, width: int, height: int, bg: Tuple[int, int, int]) -> None:
        self.width = width
        self.height = height
        self.bg = bg
        self.buf = bytearray(bytes(bg) * (width * height))
        self.text_log: List[Dict[str, Any]] = []

    def pixel_at(self, x: int, y: int) -> Tuple[int, int, int]:
        if not (0 <= x < self.width and 0 <= y < self.height):
            raise IndexError(f"Pixel ({x}, {y}) out of bounds ({self.width}x{self.height})")
        off = (y * self.width + x) * 3
        return int(self.buf[off]), int(self.buf[off + 1]), int(self.buf[off + 2])

    def fill_rect(self, x0: int, y0: int, x1: int, y1: int, rgb: Tuple[int, int, int]) -> None:
        xa, xb = max(0, int(x0)), min(self.width, int(x1))
        ya, yb = max(0, int(y0)), min(self.height, int(y1))
        if xa >= xb or ya >= yb:
            return
        row = bytes(rgb) * (xb - xa)
        w = self.width
        for y in range(ya, yb):
            off = (y * w + xa) * 3
            self.buf[off : off + len(row)] = row

    def stroke_rect(
        self,
        x0: int,
        y0: int,
        x1: int,
        y1: int,
        rgb: Tuple[int, int, int],
        t: int = 1,
    ) -> None:
        self.fill_rect(x0, y0, x1, y0 + t, rgb)
        self.fill_rect(x0, y1 - t, x1, y1, rgb)
        self.fill_rect(x0, y0, x0 + t, y1, rgb)
        self.fill_rect(x1 - t, y0, x1, y1, rgb)

    def draw_line(
        self,
        x0: int,
        y0: int,
        x1: int,
        y1: int,
        rgb: Tuple[int, int, int],
        t: int = 2,
    ) -> None:
        half = t // 2
        if x0 == x1:
            ya, yb = min(y0, y1), max(y0, y1)
            self.fill_rect(x0 - half, ya - half, x0 - half + t, yb - half + t, rgb)
            return
        if y0 == y1:
            xa, xb = min(x0, x1), max(x0, x1)
            self.fill_rect(xa - half, y0 - half, xb - half + t, y0 - half + t, rgb)
            return
        steps = max(1, max(abs(x1 - x0), abs(y1 - y0)))
        for idx in range(steps + 1):
            px = int(round(x0 + (x1 - x0) * (idx / steps)))
            py = int(round(y0 + (y1 - y0) * (idx / steps)))
            self.fill_rect(px - half, py - half, px - half + t, py - half + t, rgb)

    def draw_ortho_polyline(
        self,
        points: Sequence[Tuple[int, int]],
        rgb: Tuple[int, int, int],
        t: int = 2,
    ) -> None:
        for idx in range(len(points) - 1):
            p0 = points[idx]
            p1 = points[idx + 1]
            self.draw_line(p0[0], p0[1], p1[0], p1[1], rgb, t=t)

    def draw_arrowhead(
        self,
        tip_x: int,
        tip_y: int,
        direction: str,
        rgb: Tuple[int, int, int],
        size: int = 7,
    ) -> None:
        if direction == "down":
            for dy in range(size):
                self.fill_rect(tip_x - dy, tip_y - dy, tip_x + dy + 1, tip_y - dy + 1, rgb)
        elif direction == "up":
            for dy in range(size):
                self.fill_rect(tip_x - dy, tip_y + dy, tip_x + dy + 1, tip_y + dy + 1, rgb)
        elif direction == "right":
            for dx in range(size):
                self.fill_rect(tip_x - dx, tip_y - dx, tip_x - dx + 1, tip_y + dx + 1, rgb)
        elif direction == "left":
            for dx in range(size):
                self.fill_rect(tip_x + dx, tip_y - dx, tip_x + dx + 1, tip_y + dx + 1, rgb)
        else:
            raise ValueError(f"Unsupported arrowhead direction: {direction!r}")

    def draw_ortho_arrow(
        self,
        points: Sequence[Tuple[int, int]],
        direction: str,
        rgb: Tuple[int, int, int],
        *,
        t: int = 2,
        head_size: int = 7,
    ) -> None:
        if len(points) < 2:
            raise ValueError("draw_ortho_arrow requires at least 2 points")
        tip_x, tip_y = points[-1]
        recess = max(2, head_size - 2)
        if direction == "down":
            shaft_end = (tip_x, tip_y - recess)
        elif direction == "up":
            shaft_end = (tip_x, tip_y + recess)
        elif direction == "right":
            shaft_end = (tip_x - recess, tip_y)
        elif direction == "left":
            shaft_end = (tip_x + recess, tip_y)
        else:
            raise ValueError(f"Unsupported arrow direction: {direction!r}")
        pts = list(points[:-1]) + [shaft_end]
        self.draw_ortho_polyline(pts, rgb, t=t)
        self.draw_arrowhead(tip_x, tip_y, direction, rgb, size=head_size)

    def draw_junction_dot(self, cx: int, cy: int, rgb: Tuple[int, int, int], r: int = 3) -> None:
        for dy in range(-r, r + 1):
            for dx in range(-r, r + 1):
                if r >= 3 and abs(dx) == r and abs(dy) == r:
                    continue
                self.fill_rect(cx + dx, cy + dy, cx + dx + 1, cy + dy + 1, rgb)

    def draw_chevron_up(self, cx: int, cy: int, rgb: Tuple[int, int, int], arm: int = 6) -> None:
        for d in range(arm + 1):
            self.fill_rect(cx - d, cy + d, cx - d + 2, cy + d + 3, rgb)
            self.fill_rect(cx + d - 1, cy + d, cx + d + 1, cy + d + 3, rgb)

    def draw_text(
        self,
        x: int,
        y: int,
        text: str,
        rgb: Tuple[int, int, int],
        *,
        scale: int = 2,
        max_px: Optional[int] = None,
    ) -> Tuple[int, int, int, int]:
        raw_upper = str(text).upper()
        unknown = [ch for ch in raw_upper if ch not in _FONT_5X7]
        s = raw_upper
        truncated = False
        if max_px is not None:
            cap = max(1, (max_px + scale) // (6 * scale))
            if len(s) > cap:
                s = s[: max(1, cap - 2)] + ".."
                truncated = True
        cx = int(x)
        cy = int(y)
        for ch in s:
            glyph = _FONT_5X7.get(ch, _FONT_5X7[" "])
            for gy, grow in enumerate(glyph):
                for gx, bit in enumerate(grow):
                    if bit == "1":
                        self.fill_rect(
                            cx + gx * scale,
                            cy + gy * scale,
                            cx + (gx + 1) * scale,
                            cy + (gy + 1) * scale,
                            rgb,
                        )
            cx += 6 * scale
        w_px = text_pixel_width(s, scale)
        h_px = 7 * scale
        bbox = (int(x), int(y), int(x) + w_px, int(y) + h_px)
        self.text_log.append(
            {
                "raw_text": raw_upper,
                "rendered_text": s,
                "scale": scale,
                "max_px": max_px,
                "truncated": truncated,
                "unknown_chars": unknown,
                "bbox": bbox,
            }
        )
        return bbox

    def draw_text_centered(
        self,
        center_x: int,
        y: int,
        text: str,
        rgb: Tuple[int, int, int],
        *,
        scale: int = 2,
        max_px: Optional[int] = None,
    ) -> Tuple[int, int, int, int]:
        s = str(text).upper()
        w_px = text_pixel_width(s, scale)
        if max_px is not None and w_px > max_px:
            w_px = max_px
        x0 = int(center_x - w_px // 2)
        return self.draw_text(x0, y, s, rgb, scale=scale, max_px=max_px)


def load_wave22_metrics(summary_json_path: Optional[Path] = None) -> Dict[str, Any]:
    """Load live Wave 22 Pack #24 & 24-Soup metrics if available, else canonical fallback."""
    metrics = dict(CANONICAL_FALLBACK_METRICS)
    candidate = DEFAULT_WAVE22_SUMMARY_JSON if summary_json_path is None else Path(summary_json_path)
    if not candidate.is_file():
        return metrics
    try:
        raw = json.loads(candidate.read_text(encoding="utf-8"))
        if not isinstance(raw, Mapping):
            return metrics
        rc24 = raw.get("pack24_training_receipt") or {}
        prog = rc24.get("loss_and_dpo_progression") or {}
        pre_blk = prog.get("pre_training_v5_2_base") or {}
        sft_blk = prog.get("post_stage1_sft") or {}
        dpo_blk = prog.get("post_stage2_dpo_bf16_hot_reload") or {}
        dpo_270 = dpo_blk.get("dpo_270_pairs") or {}
        pre_270 = pre_blk.get("dpo_270_pairs") or {}
        b08_soup = raw.get("b08_soup_orthogonality") or {}
        pack24_svd = raw.get("pack24_svd") or {}
        soup24_svd = raw.get("soup24_svd") or {}
        mat24 = raw.get("orthogonality_24x24") or {}
        parity = rc24.get("v52_gguf_tensor_parity_audit") or {}
        dataset = rc24.get("dataset") or {}
        leak = dataset.get("leakage_audit") or {}
        weights21 = raw.get("atomic_specialist_permille_weights_21") or {}

        raw_mat = mat24.get("matrix_orthogonality_pct")
        p24_vs_b08 = metrics["pack24_b08_ortho_pct"]
        min_23peer_b08 = metrics["min_23peer_b08_ortho_pct"]
        if isinstance(raw_mat, list) and len(raw_mat) >= 24 and isinstance(raw_mat[7], list) and len(raw_mat[7]) >= 24:
            b08_row = [float(v) for idx, v in enumerate(raw_mat[7][:24]) if idx != 7]
            if b08_row:
                min_23peer_b08 = min(b08_row)
            p24_vs_b08 = float(raw_mat[7][23])

        p24_sha = str(pack24_svd.get("sha256") or rc24.get("sha256") or "").upper()
        s24_sha = str(soup24_svd.get("sha256") or "").upper()

        metrics.update(
            {
                "source_mode": "LIVE_WAVE22_SUMMARY_JSON",
                "status": str(raw.get("status") or "PASS").upper(),
                "val_nll_pre": float(
                    (pre_blk.get("validation_nll") or {}).get("overall_nll", metrics["val_nll_pre"])
                ),
                "val_nll_sft": float(
                    (sft_blk.get("validation_nll") or {}).get("overall_nll", metrics["val_nll_sft"])
                ),
                "val_nll_post_dpo": float(
                    (dpo_blk.get("validation_nll") or {}).get("overall_nll", metrics["val_nll_post_dpo"])
                ),
                "val_nll_reduction_pct": float(
                    dpo_blk.get("val_nll_reduction_vs_pre_pct", metrics["val_nll_reduction_pct"])
                ),
                "val_domain_nll_post_dpo": float(
                    (dpo_blk.get("validation_nll") or {}).get("domain_180_nll", metrics["val_domain_nll_post_dpo"])
                ),
                "val_anchor_nll_post_dpo": float(
                    (dpo_blk.get("validation_nll") or {}).get("anchor_45_nll", metrics["val_anchor_nll_post_dpo"])
                ),
                "dpo_pairs_count": int(dpo_270.get("pairs_evaluated", metrics["dpo_pairs_count"])),
                "dpo_nll_win_count": int(dpo_270.get("nll_preference_win_count", metrics["dpo_nll_win_count"])),
                "dpo_nll_win_rate_pct": float(
                    dpo_270.get("nll_preference_win_rate_pct", metrics["dpo_nll_win_rate_pct"])
                ),
                "dpo_reward_win_count": int(
                    dpo_270.get("dpo_implicit_reward_win_count", metrics["dpo_reward_win_count"])
                ),
                "dpo_reward_win_rate_pct": float(
                    dpo_270.get("dpo_implicit_reward_win_rate_pct", metrics["dpo_reward_win_rate_pct"])
                ),
                "dpo_chosen_nll_pre": float(pre_270.get("chosen_mean_nll", metrics["dpo_chosen_nll_pre"])),
                "dpo_chosen_nll_post": float(dpo_270.get("chosen_mean_nll", metrics["dpo_chosen_nll_post"])),
                "dpo_rejected_nll_pre": float(pre_270.get("rejected_mean_nll", metrics["dpo_rejected_nll_pre"])),
                "dpo_rejected_nll_post": float(dpo_270.get("rejected_mean_nll", metrics["dpo_rejected_nll_post"])),
                "dpo_nll_margin": float(dpo_270.get("mean_nll_margin_rej_minus_cho", metrics["dpo_nll_margin"])),
                "dpo_beta_reward_margin": float(
                    dpo_270.get("mean_beta_scaled_reward_margin", metrics["dpo_beta_reward_margin"])
                ),
                "soup24_b08_ortho_pct": float(
                    b08_soup.get("exact_variance_orthogonality_pct", metrics["soup24_b08_ortho_pct"])
                ),
                "pack24_b08_ortho_pct": p24_vs_b08,
                "min_23peer_b08_ortho_pct": min_23peer_b08,
                "soup24_tool_tilt_rad": float(
                    b08_soup.get("soup_linear_tool_tilt_rad_at_alpha_star", metrics["soup24_tool_tilt_rad"])
                ),
                "pack24_mean_pr": float(pack24_svd.get("mean_pr", metrics["pack24_mean_pr"])),
                "pack24_eff_rank": float(pack24_svd.get("mean_effective_rank", metrics["pack24_eff_rank"])),
                "soup24_mean_pr": float(soup24_svd.get("mean_pr", metrics["soup24_mean_pr"])),
                "soup24_eff_rank": float(soup24_svd.get("mean_effective_rank", metrics["soup24_eff_rank"])),
                "alpha_star": float(raw.get("alpha_star", metrics["alpha_star"])),
                "pack24_weight_permille": int(
                    weights21.get("wave21_40interactions_trebuchet", metrics["pack24_weight_permille"])
                ),
                "convex_weight_sum_permille": int(
                    raw.get("convex_weight_sum_permille", metrics["convex_weight_sum_permille"])
                ),
                "adapter_count": int(raw.get("adapter_count", metrics["adapter_count"])),
                "atomic_specialist_count": int(
                    raw.get("atomic_specialist_count", metrics["atomic_specialist_count"])
                ),
                "pack24_bytes": int(raw.get("pack24_bytes", metrics["pack24_bytes"])),
                "total_bf16_matrices_audited": int(
                    raw.get("total_bf16_matrices_audited", metrics["total_bf16_matrices_audited"])
                ),
                "pack_tensors_audited": int(raw.get("pack_tensors_audited", metrics["pack_tensors_audited"])),
                "soup_tensors_audited": int(raw.get("soup_tensors_audited", metrics["soup_tensors_audited"])),
                "heldout_overlap_pct": float(
                    leak.get("heldout_48_exact_prompt_overlap_pct", metrics["heldout_overlap_pct"])
                ),
                "v52_cosine_parity": float(parity.get("cosine_similarity", metrics["v52_cosine_parity"])),
                "egress_bytes": int(raw.get("egress_bytes", metrics["egress_bytes"])),
                "temp_fuse_dir_deleted": bool(
                    rc24.get("temp_fuse_dir_deleted", metrics["temp_fuse_dir_deleted"])
                ),
                "pack24_sha256_prefix": p24_sha[:32] if len(p24_sha) >= 32 else metrics["pack24_sha256_prefix"],
                "soup24_sha256_prefix": s24_sha[:32] if len(s24_sha) >= 32 else metrics["soup24_sha256_prefix"],
            }
        )
    except (OSError, ValueError, KeyError, TypeError):
        return dict(CANONICAL_FALLBACK_METRICS)
    return metrics


def build_board_layout() -> Dict[str, Any]:
    """Return pixel-exact node rectangles and orthogonal arrow waypoints for the 1680x1080 board."""
    cx = 480
    channel_boxes: List[Dict[str, Any]] = []
    for idx, ch in enumerate(FIVE_MODALITY_CHANNELS):
        y0 = 450 + idx * 56
        y1 = y0 + 48
        channel_boxes.append(
            {
                "id": f"channel_{ch['index']}",
                "index": ch["index"],
                "code": ch["code"],
                "title": ch["title"],
                "subtitle": ch["subtitle"],
                "profile_tag": ch["profile_tag"],
                "color_key": ch["color_key"],
                "load_level": ch["load_level"],
                "rect": (124, y0, 836, y1),
                "cy": (y0 + y1) // 2,
            }
        )

    nodes: Dict[str, Tuple[int, int, int, int]] = {
        "incoming_event": (190, 140, 770, 200),
        "user_context": (32, 228, 316, 304),
        "importance_urgency": (332, 228, 628, 304),
        "user_preferences": (644, 228, 928, 304),
        "interaction_engine": (110, 340, 850, 418),
        "user_response": (110, 772, 850, 848),
        "preference_learning": (110, 884, 850, 962),
        "closed_loop_callout": (902, 548, 1066, 682),
    }
    for c_box in channel_boxes:
        nodes[c_box["id"]] = c_box["rect"]

    arrows: Dict[str, Dict[str, Any]] = {
        "incoming_to_importance": {
            "points": [(cx, 200), (cx, 228)],
            "direction": "down",
        },
        "context_to_engine": {
            "points": [(174, 304), (174, 322), (310, 322), (310, 340)],
            "direction": "down",
        },
        "importance_to_engine": {
            "points": [(cx, 304), (cx, 340)],
            "direction": "down",
        },
        "preferences_to_engine": {
            "points": [(786, 304), (786, 322), (650, 322), (650, 340)],
            "direction": "down",
        },
        "response_to_learning": {
            "points": [(cx, 848), (cx, 884)],
            "direction": "down",
        },
        "closed_loop_return": {
            "points": [(850, 923), (1080, 923), (1080, 379), (850, 379)],
            "direction": "left",
        },
    }

    return {
        "width": BOARD_WIDTH,
        "height": BOARD_HEIGHT,
        "center_x": cx,
        "header_rect": (16, 10, 1664, 78),
        "panel_schematic_rect": (16, 88, 1108, 1066),
        "panel_safety_rect": (1120, 88, 1664, 516),
        "panel_telemetry_rect": (1120, 528, 1664, 1066),
        "dispatch_bus_x": 72,
        "dispatch_bus_top_y": 433,
        "collector_bus_x": 876,
        "collector_bus_bottom_y": 748,
        "return_bus_x": 1080,
        "nodes": nodes,
        "channels": channel_boxes,
        "arrows": arrows,
    }


def _draw_node_frame(
    cv: _Canvas,
    rect: Tuple[int, int, int, int],
    *,
    fill: Tuple[int, int, int],
    border: Tuple[int, int, int],
    accent: Optional[Tuple[int, int, int]] = None,
    border_t: int = 2,
) -> None:
    x0, y0, x1, y1 = rect
    cv.fill_rect(x0, y0, x1, y1, fill)
    cv.stroke_rect(x0, y0, x1, y1, border, border_t)
    if accent is not None:
        cv.fill_rect(x0, y0, x0 + 6, y1, accent)


def render_closed_loop_architecture_board(
    out_path: Path = DEFAULT_OUTPUT_PNG,
    summary_json_path: Optional[Path] = None,
) -> Dict[str, Any]:
    """Render the 1680x1080 RGB24 Closed-Loop 5-Channel & Preference Architecture Board PNG."""
    metrics = load_wave22_metrics(summary_json_path)
    layout = build_board_layout()
    p = PALETTE
    cv = _Canvas(BOARD_WIDTH, BOARD_HEIGHT, p["bg"])

    # -----------------------------------------------------------------------
    # 0. Header Banner (16, 10) -> (1664, 78)
    # -----------------------------------------------------------------------
    hx0, hy0, hx1, hy1 = layout["header_rect"]
    cv.fill_rect(hx0, hy0, hx1, hy1, p["panel"])
    cv.stroke_rect(hx0, hy0, hx1, hy1, p["brass"], 2)
    cv.fill_rect(hx0, hy0, hx0 + 12, hy1, p["brass"])

    cv.draw_text(
        42,
        18,
        "CLOSED-LOOP 5-CHANNEL MODALITY & PREFERENCE LEARNING ARCHITECTURE",
        p["chalk"],
        scale=2,
        max_px=1080,
    )
    cv.draw_text(
        42,
        47,
        "40 SMARTPHONE INTERACTIONS · 12 NOTIFICATION CUES · 5 OUTPUT CHANNELS · 13 TREBUCHET EVENTS · LEAN 4 + PACK #24",
        p["muted"],
        scale=1,
        max_px=1080,
    )

    cv.fill_rect(1136, 16, 1652, 72, p["sub"])
    cv.stroke_rect(1136, 16, 1652, 72, p["verdigris"], 1)
    cv.draw_text(
        1150,
        22,
        f"STATUS: VERIFIED ({metrics['status']})",
        p["verdigris"],
        scale=2,
        max_px=490,
    )
    cv.draw_text(
        1150,
        48,
        (
            f"VAL NLL -{metrics['val_nll_reduction_pct']:.2f}% | "
            f"{metrics['dpo_pairs_count']}P DPO WIN {metrics['dpo_nll_win_rate_pct']:.2f}% | "
            f"24-SOUP B08 {metrics['soup24_b08_ortho_pct']:.2f}% | "
            f"{metrics['egress_bytes']}B EGRESS"
        ),
        p["brass"],
        scale=1,
        max_px=490,
    )

    # -----------------------------------------------------------------------
    # 1. Left/Center Panel — Exact Closed-Loop 5-Channel Topology
    # -----------------------------------------------------------------------
    px0, py0, px1, py1 = layout["panel_schematic_rect"]
    cv.fill_rect(px0, py0, px1, py1, p["panel"])
    cv.stroke_rect(px0, py0, px1, py1, p["border"], 2)

    cv.draw_text(
        32,
        98,
        "1. CLOSED-LOOP 5-CHANNEL MODALITY & PREFERENCE SCHEMATIC",
        p["brass"],
        scale=2,
        max_px=1060,
    )
    cv.draw_text(
        32,
        120,
        "HOST-GATED UTILITY ROUTER: INCOMING EVENT -> CONTEXT/PREFS -> ENGINE -> 5 CHANNELS -> RESPONSE -> BOUNDED LEARNING",
        p["muted"],
        scale=1,
        max_px=1060,
    )

    nodes = layout["nodes"]
    cx = layout["center_x"]

    # Top Node: INCOMING EVENT
    ie_rect = nodes["incoming_event"]
    _draw_node_frame(cv, ie_rect, fill=p["node_bg"], border=p["cobalt"], accent=p["cobalt"], border_t=2)
    cv.draw_text_centered(cx, 148, "INCOMING EVENT", p["chalk"], scale=2, max_px=556)
    cv.draw_text_centered(
        cx,
        171,
        "40 Smartphone Interactions + 12 Cues + 13 Trebuchet Events",
        p["cobalt"],
        scale=1,
        max_px=556,
    )
    cv.draw_text_centered(
        cx,
        185,
        "INGRESS ENVELOPE · <UNTRUSTED_*> TAINT TAG · SOURCE PROVENANCE",
        p["muted"],
        scale=1,
        max_px=556,
    )

    # Arrow down: INCOMING EVENT -> IMPORTANCE & URGENCY
    cv.draw_junction_dot(cx, 200, p["cobalt"], r=3)
    cv.draw_ortho_arrow(
        layout["arrows"]["incoming_to_importance"]["points"],
        "down",
        p["cobalt"],
        t=3,
        head_size=7,
    )
    cv.draw_text(cx + 12, 210, "CLASSIFY", p["muted"], scale=1, max_px=96)

    # Row 2 Left Flank: USER CONTEXT
    uc_rect = nodes["user_context"]
    _draw_node_frame(cv, uc_rect, fill=p["node_bg"], border=p["cobalt"], accent=p["cobalt"], border_t=2)
    cv.draw_text_centered(174, 238, "USER CONTEXT", p["cobalt"], scale=2, max_px=268)
    cv.draw_text_centered(
        174,
        263,
        "7 Postures, Battery <=5%, Thermal, Air-Gap",
        p["chalk"],
        scale=1,
        max_px=268,
    )
    cv.draw_text_centered(
        174,
        279,
        "FOCUS/DND · AMBIENT LOAD · RF LOCK",
        p["muted"],
        scale=1,
        max_px=268,
    )

    # Row 2 Center: IMPORTANCE & URGENCY
    iu_rect = nodes["importance_urgency"]
    _draw_node_frame(cv, iu_rect, fill=p["node_bg"], border=p["brass"], accent=p["brass"], border_t=2)
    cv.draw_text_centered(cx, 238, "IMPORTANCE & URGENCY", p["brass"], scale=2, max_px=280)
    cv.draw_text_centered(
        cx,
        263,
        "SAFETY-CRITICAL · TIME-SENSITIVE · ROUTINE",
        p["chalk"],
        scale=1,
        max_px=280,
    )
    cv.draw_text_centered(
        cx,
        279,
        "DEADLINE HAZARD · SENDER TIER · P0..P3",
        p["muted"],
        scale=1,
        max_px=280,
    )

    # Row 2 Right Flank: USER PREFERENCES
    up_rect = nodes["user_preferences"]
    _draw_node_frame(cv, up_rect, fill=p["node_bg"], border=p["verdigris"], accent=p["verdigris"], border_t=2)
    cv.draw_text_centered(786, 238, "USER PREFERENCES", p["verdigris"], scale=2, max_px=268)
    cv.draw_text_centered(
        786,
        263,
        "Explicit Controls + Vault Learned",
        p["chalk"],
        scale=1,
        max_px=268,
    )
    cv.draw_text_centered(
        786,
        279,
        "Weights [-2500,+2500] pm · Per-Cue",
        p["verdigris"],
        scale=1,
        max_px=268,
    )

    # 3-Way Orthogonal Convergence Arrows -> INTERACTION ENGINE
    cv.draw_junction_dot(174, 304, p["cobalt"], r=3)
    cv.draw_ortho_arrow(
        layout["arrows"]["context_to_engine"]["points"],
        "down",
        p["cobalt"],
        t=3,
        head_size=7,
    )
    cv.draw_junction_dot(cx, 304, p["brass"], r=3)
    cv.draw_ortho_arrow(
        layout["arrows"]["importance_to_engine"]["points"],
        "down",
        p["brass"],
        t=3,
        head_size=7,
    )
    cv.draw_junction_dot(786, 304, p["verdigris"], r=3)
    cv.draw_ortho_arrow(
        layout["arrows"]["preferences_to_engine"]["points"],
        "down",
        p["verdigris"],
        t=3,
        head_size=7,
    )

    # Row 3 Central Hub: INTERACTION ENGINE
    eng_rect = nodes["interaction_engine"]
    cv.fill_rect(eng_rect[0], eng_rect[1], eng_rect[2], eng_rect[3], p["engine_bg"])
    cv.stroke_rect(eng_rect[0], eng_rect[1], eng_rect[2], eng_rect[3], p["brass"], 2)
    cv.stroke_rect(eng_rect[0] + 4, eng_rect[1] + 4, eng_rect[2] - 4, eng_rect[3] - 4, p["verdigris_dark"], 1)
    cv.fill_rect(eng_rect[0], eng_rect[1], eng_rect[0] + 8, eng_rect[3], p["brass"])
    cv.draw_text_centered(cx, 350, "INTERACTION ENGINE", p["brass"], scale=2, max_px=710)
    cv.draw_text_centered(
        cx,
        374,
        "Max Info + Tasks - Interruption - Cognitive Load | Host-Owned Trust Gate",
        p["chalk"],
        scale=1,
        max_px=710,
    )
    cv.draw_text_centered(
        cx,
        392,
        "FUNCTIONGEMMA-270M V5.2 + PACK #24 / 24-SOUP · 4 LEAN SAFETY FLOORS ENFORCED",
        p["verdigris"],
        scale=1,
        max_px=710,
    )

    # Left Fan-Out Manifold: INTERACTION ENGINE -> 5 Canonical Modality Channels
    db_x = layout["dispatch_bus_x"]
    db_top_y = layout["dispatch_bus_top_y"]
    last_ch_cy = layout["channels"][-1]["cy"]
    cv.draw_junction_dot(cx, 418, p["brass"], r=3)
    cv.draw_ortho_polyline([(cx, 418), (cx, db_top_y), (db_x, db_top_y), (db_x, last_ch_cy)], p["brass"], t=3)
    cv.draw_text(132, 422, "5-CHANNEL MODALITY FAN-OUT", p["brass"], scale=1, max_px=330)

    # Right Collector Manifold: 5 Canonical Modality Channels -> USER RESPONSE
    cb_x = layout["collector_bus_x"]
    cb_bot_y = layout["collector_bus_bottom_y"]
    first_ch_cy = layout["channels"][0]["cy"]
    cv.draw_ortho_polyline([(cb_x, first_ch_cy), (cb_x, cb_bot_y), (cx, cb_bot_y)], p["cobalt"], t=3)
    cv.draw_ortho_arrow([(cx, cb_bot_y), (cx, 772)], "down", p["cobalt"], t=3, head_size=7)
    cv.draw_text(532, 736, "5-TO-1 OUTCOME CONVERGENCE", p["cobalt"], scale=1, max_px=330)

    # Draw the 5 Canonical Output Modality Channels
    for c_box in layout["channels"]:
        cx0, cy0, cx1, cy1 = c_box["rect"]
        cy = c_box["cy"]
        ch_rgb = p[c_box["color_key"]]

        # Fan-out branch arrow (left bus -> channel left port)
        cv.draw_junction_dot(db_x, cy, p["brass"], r=3)
        cv.draw_ortho_arrow([(db_x, cy), (cx0, cy)], "right", ch_rgb, t=3, head_size=6)

        # Channel card
        _draw_node_frame(cv, c_box["rect"], fill=p["sub"], border=p["border"], accent=ch_rgb, border_t=1)
        cv.stroke_rect(cx0, cy0, cx1, cy1, ch_rgb if c_box["index"] == 5 else p["border"], 1)

        # Left channel badge [C1..C5]
        cv.fill_rect(cx0 + 12, cy0 + 8, cx0 + 50, cy1 - 8, p["node_bg"])
        cv.stroke_rect(cx0 + 12, cy0 + 8, cx0 + 50, cy1 - 8, ch_rgb, 1)
        cv.draw_text_centered(cx0 + 31, cy0 + 17, c_box["code"], ch_rgb, scale=2, max_px=34)

        # Channel Title & Subtitle
        cv.draw_text(cx0 + 62, cy0 + 8, c_box["title"], p["chalk"], scale=2, max_px=360)
        cv.draw_text(cx0 + 62, cy0 + 31, c_box["subtitle"], ch_rgb, scale=1, max_px=390)

        # Right-side 5-segment interruption/breakthrough meter + profile tag
        meter_x0 = cx1 - 216
        for seg in range(5):
            sx0 = meter_x0 + seg * 14
            seg_rgb = ch_rgb if seg < c_box["load_level"] else p["bar_track"]
            cv.fill_rect(sx0, cy0 + 11, sx0 + 11, cy0 + 21, seg_rgb)
        cv.draw_text(meter_x0 + 76, cy0 + 13, f"CH #{c_box['index']}/5", p["muted"], scale=1, max_px=130)
        cv.draw_text(meter_x0, cy0 + 31, c_box["profile_tag"], p["muted"], scale=1, max_px=206)

        # Convergence branch lead (channel right port -> right collector bus)
        cv.draw_junction_dot(cx1, cy, ch_rgb, r=2)
        cv.draw_ortho_polyline([(cx1, cy), (cb_x, cy)], p["cobalt"], t=2)
        cv.draw_junction_dot(cb_x, cy, p["cobalt"], r=3)

    # Row 5: USER RESPONSE
    ur_rect = nodes["user_response"]
    _draw_node_frame(cv, ur_rect, fill=p["node_bg"], border=p["cobalt"], accent=p["cobalt"], border_t=2)
    cv.draw_text_centered(cx, 782, "USER RESPONSE", p["chalk"], scale=2, max_px=710)
    cv.draw_text_centered(
        cx,
        807,
        "Inline Complete · Dismiss in Focus · Missed Silent · Head Gesture · 1-Tap Undo",
        p["cobalt"],
        scale=1,
        max_px=710,
    )
    cv.draw_text_centered(
        cx,
        824,
        "OBSERVED UTILITY OUTCOME · FRICTION & LATENCY TELEMETRY · EXPLICIT OVERRIDE",
        p["muted"],
        scale=1,
        max_px=710,
    )

    # Arrow down: USER RESPONSE -> PREFERENCE LEARNING
    cv.draw_junction_dot(cx, 848, p["verdigris"], r=3)
    cv.draw_ortho_arrow(
        layout["arrows"]["response_to_learning"]["points"],
        "down",
        p["verdigris"],
        t=3,
        head_size=7,
    )
    cv.draw_text(cx + 12, 862, "REWARD / UNDO DELTA", p["verdigris"], scale=1, max_px=220)

    # Row 6: PREFERENCE LEARNING
    pl_rect = nodes["preference_learning"]
    cv.fill_rect(pl_rect[0], pl_rect[1], pl_rect[2], pl_rect[3], p["learn_bg"])
    cv.stroke_rect(pl_rect[0], pl_rect[1], pl_rect[2], pl_rect[3], p["verdigris"], 2)
    cv.stroke_rect(pl_rect[0] + 4, pl_rect[1] + 4, pl_rect[2] - 4, pl_rect[3] - 4, p["ochre"], 1)
    cv.fill_rect(pl_rect[0], pl_rect[1], pl_rect[0] + 8, pl_rect[3], p["verdigris"])
    cv.draw_text_centered(cx, 895, "PREFERENCE LEARNING", p["verdigris"], scale=2, max_px=710)
    cv.draw_text_centered(
        cx,
        920,
        "Bounded Contextual Update · 32-Step Reversible Journal",
        p["chalk"],
        scale=1,
        max_px=710,
    )
    cv.draw_text_centered(
        cx,
        937,
        "CLAMPED [-2500,+2500] PM · ZERO SAFETY-FLOOR EROSION · ON-DEVICE VAULT",
        p["brass"],
        scale=1,
        max_px=710,
    )

    # -----------------------------------------------------------------------
    # Highlighted Verdigris/Brass Coaxial Closed-Loop Return Arrow:
    # Right edge of PREFERENCE LEARNING (850, 923) -> (1080, 923) -> (1080, 379) -> (850, 379)
    # -----------------------------------------------------------------------
    ret_pts = layout["arrows"]["closed_loop_return"]["points"]
    ret_x = layout["return_bus_x"]
    # Outer patina halo + Verdigris rail + Brass centerline core
    cv.draw_ortho_polyline(ret_pts[:-1] + [(860, 379)], p["verdigris_dark"], t=9)
    cv.draw_ortho_polyline(ret_pts[:-1] + [(858, 379)], p["verdigris"], t=5)
    cv.draw_ortho_polyline(ret_pts[:-1] + [(858, 379)], p["brass"], t=1)

    # Dual-tone highlighted arrowhead entering right edge of INTERACTION ENGINE
    cv.draw_arrowhead(850, 379, "left", p["brass"], size=10)
    cv.draw_arrowhead(853, 379, "left", p["verdigris"], size=7)
    cv.draw_junction_dot(850, 923, p["brass"], r=4)
    cv.draw_junction_dot(850, 923, p["verdigris"], r=2)

    # Directional upward flow chevrons along the vertical return bus
    for chev_y in (840, 740, 480):
        cv.draw_chevron_up(ret_x, chev_y, p["brass"], arm=6)

    # Closed-loop feedback callout card beside the return trunk
    cl_rect = nodes["closed_loop_callout"]
    cv.fill_rect(cl_rect[0], cl_rect[1], cl_rect[2], cl_rect[3], p["learn_bg"])
    cv.stroke_rect(cl_rect[0], cl_rect[1], cl_rect[2], cl_rect[3], p["verdigris"], 2)
    cv.stroke_rect(cl_rect[0] + 3, cl_rect[1] + 3, cl_rect[2] - 3, cl_rect[3] - 3, p["brass"], 1)
    cv.draw_line(cl_rect[2], 615, ret_x - 4, 615, p["brass"], t=2)
    cv.draw_junction_dot(ret_x, 615, p["brass"], r=3)

    cl_cx = (cl_rect[0] + cl_rect[2]) // 2
    cv.draw_text_centered(cl_cx, 559, "CLOSED-LOOP", p["brass"], scale=1, max_px=150)
    cv.draw_text_centered(cl_cx, 573, "FEEDBACK BUS", p["verdigris"], scale=1, max_px=150)
    cv.fill_rect(cl_rect[0] + 12, 587, cl_rect[2] - 12, 588, p["border"])
    cv.draw_text_centered(cl_cx, 597, "VAULT WEIGHTS", p["chalk"], scale=1, max_px=150)
    cv.draw_text_centered(cl_cx, 612, "[-2500,+2500] PM", p["verdigris"], scale=1, max_px=150)
    cv.draw_text_centered(cl_cx, 629, "32-STEP UNDO", p["muted"], scale=1, max_px=150)
    cv.draw_text_centered(cl_cx, 644, "JOURNALED SYNC", p["muted"], scale=1, max_px=150)
    cv.draw_text_centered(cl_cx, 661, "0 FLOOR DRIFT", p["brass"], scale=1, max_px=150)

    # Bottom Invariant & Signal Legend Strip inside Panel 1 (32, 978) -> (1092, 1054)
    cv.fill_rect(32, 978, 1092, 1054, p["sub"])
    cv.stroke_rect(32, 978, 1092, 1054, p["border"], 1)

    legend_specs = (
        (48, p["cobalt"], "INGRESS & CONTEXT"),
        (232, p["brass"], "UTILITY FAN-OUT (5 CHANNELS)"),
        (472, p["cinnabar"], "P0 BREAKTHROUGH CHANNEL"),
        (694, p["verdigris"], "VERDIGRIS/BRASS CLOSED-LOOP RETURN"),
    )
    for lx, lcol, ltxt in legend_specs:
        cv.fill_rect(lx, 990, lx + 16, 998, lcol)
        if ltxt.startswith("VERDIGRIS"):
            cv.stroke_rect(lx, 990, lx + 16, 998, p["brass"], 1)
        cv.draw_text(lx + 22, 991, ltxt, p["chalk"], scale=1, max_px=260)

    cv.draw_text(
        48,
        1014,
        "UTILITY POLICY: C* = ARGMAX_C [ INFO_GAIN + TASK_UTILITY - INTERRUPTION(C,POSTURE) - COG_LOAD(C) + VAULT_PREF(CUE,C) ]",
        p["brass"],
        scale=1,
        max_px=1028,
    )
    cv.draw_text(
        48,
        1032,
        "SUBJECT TO: 4 IMMUTABLE LEAN 4 SAFETY FLOORS · HOST PROPOSAL->APPROVAL->RECEIPT · 0B PUBLIC WAN EGRESS",
        p["muted"],
        scale=1,
        max_px=1028,
    )

    # -----------------------------------------------------------------------
    # 2. Right Panel A — 4 Immutable Safety Floors (Lean 4 Verified)
    # -----------------------------------------------------------------------
    sx0, sy0, sx1, sy1 = layout["panel_safety_rect"]
    cv.fill_rect(sx0, sy0, sx1, sy1, p["panel"])
    cv.stroke_rect(sx0, sy0, sx1, sy1, p["border"], 2)

    cv.draw_text(
        1136,
        98,
        "2. 4 IMMUTABLE SAFETY FLOORS (LEAN 4)",
        p["brass"],
        scale=2,
        max_px=512,
    )
    cv.draw_text(
        1136,
        120,
        "HARD HOST INVARIANTS · BOUNDED PREFERENCES CANNOT OVERRIDE",
        p["muted"],
        scale=1,
        max_px=512,
    )

    for idx, floor in enumerate(FOUR_IMMUTABLE_SAFETY_FLOORS):
        fy0 = 138 + idx * 92
        fy1 = fy0 + 84
        cv.fill_rect(1134, fy0, 1650, fy1, p["sub"])
        cv.stroke_rect(1134, fy0, 1650, fy1, p["border"], 1)
        cv.fill_rect(1134, fy0, 1139, fy1, p["cinnabar"] if idx == 0 else p["brass"])

        # Right Lean-4 Verified Badge
        cv.fill_rect(1552, fy0 + 7, 1642, fy0 + 23, p["learn_bg"])
        cv.stroke_rect(1552, fy0 + 7, 1642, fy0 + 23, p["verdigris"], 1)
        cv.draw_text_centered(1597, fy0 + 12, "LEAN 4 PASS", p["verdigris"], scale=1, max_px=84)

        cv.draw_text(1148, fy0 + 11, floor["headline"], p["brass"], scale=1, max_px=396)
        cv.draw_text(1148, fy0 + 30, floor["rule"], p["chalk"], scale=1, max_px=492)
        cv.draw_text(1148, fy0 + 47, floor["detail"], p["muted"], scale=1, max_px=492)
        cv.draw_text(1148, fy0 + 64, floor["proof"], p["verdigris"], scale=1, max_px=492)

    # -----------------------------------------------------------------------
    # 3. Right Panel B — Wave 22 Pack #24 MLX SFT + Contrastive DPO Summary Card
    # -----------------------------------------------------------------------
    tx0, ty0, tx1, ty1 = layout["panel_telemetry_rect"]
    cv.fill_rect(tx0, ty0, tx1, ty1, p["panel"])
    cv.stroke_rect(tx0, ty0, tx1, ty1, p["border"], 2)

    cv.draw_text(
        1136,
        538,
        "3. WAVE 22 PACK #24 SFT+DPO & 24-SOUP",
        p["brass"],
        scale=2,
        max_px=512,
    )
    cv.draw_text(
        1136,
        560,
        "FUNCTIONGEMMA-270M V5.2 BF16 · 720/225 SFT + 270 DPO PAIRS",
        p["muted"],
        scale=1,
        max_px=512,
    )

    # Sub-Card B1 (1134, 578) -> (1650, 762): 3 Headline Telemetry KPIs + Visual Progress Bars
    cv.fill_rect(1134, 578, 1650, 762, p["sub"])
    cv.stroke_rect(1134, 578, 1650, 762, p["verdigris"], 1)

    bar_x0, bar_w = 1148, 488

    # KPI 1: Val NLL 3.5257 -> 0.1173 (-96.67%)
    cv.draw_text(
        1148,
        588,
        (
            f"VAL NLL: {metrics['val_nll_pre']:.4f} -> {metrics['val_nll_post_dpo']:.4f} "
            f"(-{metrics['val_nll_reduction_pct']:.2f}%)"
        ),
        p["chalk"],
        scale=2,
        max_px=488,
    )
    cv.fill_rect(bar_x0, 608, bar_x0 + bar_w, 616, p["bar_track"])
    red_fill = int(round(bar_w * min(1.0, max(0.0, metrics["val_nll_reduction_pct"] / 100.0))))
    cv.fill_rect(bar_x0, 608, bar_x0 + red_fill, 616, p["verdigris"])
    cv.draw_text(
        1148,
        621,
        (
            f"STAGE-1 SFT {metrics['val_nll_sft']:.4f} | "
            f"POST-DPO DOMAIN {metrics['val_domain_nll_post_dpo']:.4f} | "
            f"ANCHOR {metrics['val_anchor_nll_post_dpo']:.4f}"
        ),
        p["muted"],
        scale=1,
        max_px=488,
    )

    # KPI 2: 270-pair DPO Win 99.26%
    cv.draw_text(
        1148,
        642,
        (
            f"{metrics['dpo_pairs_count']}-PAIR DPO WIN: {metrics['dpo_nll_win_rate_pct']:.2f}% "
            f"({metrics['dpo_nll_win_count']}/{metrics['dpo_pairs_count']})"
        ),
        p["verdigris"],
        scale=2,
        max_px=488,
    )
    cv.fill_rect(bar_x0, 662, bar_x0 + bar_w, 670, p["bar_track"])
    win_fill = int(round(bar_w * min(1.0, max(0.0, metrics["dpo_nll_win_rate_pct"] / 100.0))))
    cv.fill_rect(bar_x0, 662, bar_x0 + win_fill, 670, p["verdigris"])
    cv.draw_text(
        1148,
        675,
        (
            f"CHOSEN NLL {metrics['dpo_chosen_nll_pre']:.3f}->{metrics['dpo_chosen_nll_post']:.3f} | "
            f"REJ {metrics['dpo_rejected_nll_pre']:.3f}->{metrics['dpo_rejected_nll_post']:.3f} | "
            f"MARG +{metrics['dpo_nll_margin']:.3f}"
        ),
        p["muted"],
        scale=1,
        max_px=488,
    )

    # KPI 3: 24-Soup b08 Ortho 99.46%
    cv.draw_text(
        1148,
        696,
        f"24-SOUP B08 ORTHO: {metrics['soup24_b08_ortho_pct']:.2f}% (>=97%)",
        p["brass"],
        scale=2,
        max_px=488,
    )
    cv.fill_rect(bar_x0, 716, bar_x0 + bar_w, 724, p["bar_track"])
    ortho_fill = int(round(bar_w * min(1.0, max(0.0, metrics["soup24_b08_ortho_pct"] / 100.0))))
    floor_97_x = bar_x0 + int(round(bar_w * 0.97))
    cv.fill_rect(bar_x0, 716, bar_x0 + ortho_fill, 724, p["brass"])
    cv.fill_rect(floor_97_x, 714, floor_97_x + 2, 726, p["cinnabar"])
    cv.draw_text(
        1148,
        730,
        (
            f"P24 VS B08 {metrics['pack24_b08_ortho_pct']:.2f}% | "
            f"MIN 23-PEER {metrics['min_23peer_b08_ortho_pct']:.2f}% | "
            f"TILT {metrics['soup24_tool_tilt_rad']:.4f} RAD"
        ),
        p["muted"],
        scale=1,
        max_px=488,
    )
    cv.draw_text(
        1148,
        745,
        (
            f"IMPLICIT REWARD WIN {metrics['dpo_reward_win_rate_pct']:.2f}% "
            f"({metrics['dpo_reward_win_count']}/{metrics['dpo_pairs_count']}) | "
            f"BETA*MARGIN +{metrics['dpo_beta_reward_margin']:.2f}"
        ),
        p["verdigris"],
        scale=1,
        max_px=488,
    )

    # Sub-Card B2 (1134, 772) -> (1650, 938): Spectral & Simplex Audit Matrix
    cv.fill_rect(1134, 772, 1650, 938, p["sub"])
    cv.stroke_rect(1134, 772, 1650, 938, p["border"], 1)
    cv.draw_text(
        1148,
        782,
        "PACK #24 & UNIFIED 24-PACK SAFE-SOUP SVD / SIMPLEX AUDIT",
        p["brass"],
        scale=1,
        max_px=488,
    )

    audit_rows = (
        ("CATALOG PACK ID", "LORA-DOMAIN-40INTERACTIONS-TREBUCHET", p["chalk"]),
        (
            "CANONICAL SIZE",
            f"{metrics['pack24_bytes']:,} B (252 BF16 / 18X7 LINEAR <= 8 MIB)",
            p["chalk"],
        ),
        (
            "PACK #24 SVD PR",
            f"{metrics['pack24_mean_pr']:.2f}/8 (EFF RANK {metrics['pack24_eff_rank']:.2f}, COLLAPSE=FALSE)",
            p["verdigris"],
        ),
        (
            "24-PACK SOUP PR",
            f"{metrics['soup24_mean_pr']:.2f}/8 (EFF RANK {metrics['soup24_eff_rank']:.2f}, ALPHA*={metrics['alpha_star']:.2f})",
            p["verdigris"],
        ),
        (
            "CONVEX SIMPLEX",
            (
                f"{metrics['atomic_specialist_count']} ATOMIC = {metrics['convex_weight_sum_permille']} PM "
                f"(PACK #24 = {metrics['pack24_weight_permille']} PM)"
            ),
            p["cobalt"],
        ),
        (
            "HELDOUT-48 LEAK",
            f"{metrics['heldout_overlap_pct']:.1f}% EXACT / {metrics['heldout_overlap_pct']:.1f}% NORMALIZED OVERLAP",
            p["verdigris"],
        ),
        (
            "MATRICES AUDITED",
            (
                f"{metrics['pack_tensors_audited']:,} PACK + {metrics['soup_tensors_audited']} SOUP = "
                f"{metrics['total_bf16_matrices_audited']:,} BF16"
            ),
            p["chalk"],
        ),
    )
    for r_i, (k_txt, v_txt, v_col) in enumerate(audit_rows):
        ry = 802 + r_i * 19
        cv.draw_text(1148, ry, f"{k_txt:<16}:", p["muted"], scale=1, max_px=112)
        cv.draw_text(1258, ry, v_txt, v_col, scale=1, max_px=380)

    # Sub-Card B3 (1134, 948) -> (1650, 1054): Provenance & Hermetic Receipt Footer
    cv.fill_rect(1134, 948, 1650, 1054, p["sub"])
    cv.stroke_rect(1134, 948, 1650, 1054, p["border"], 1)
    cv.draw_text(
        1148,
        958,
        "PROVENANCE & HERMETIC EXECUTION LOCK",
        p["cobalt"],
        scale=1,
        max_px=488,
    )
    prov_rows = (
        ("METRIC SOURCE", metrics["source_mode"], p["verdigris"]),
        ("PACK #24 SHA256", f"{metrics['pack24_sha256_prefix']}..", p["muted"]),
        ("24-SOUP SHA256", f"{metrics['soup24_sha256_prefix']}..", p["muted"]),
        (
            "V5.2 PARITY/WAN",
            (
                f"COS {metrics['v52_cosine_parity']:.6f} | "
                f"WAN {metrics['egress_bytes']}B | "
                f"CLEAN_TEMP={str(metrics['temp_fuse_dir_deleted']).upper()}"
            ),
            p["brass"],
        ),
    )
    for r_i, (k_txt, v_txt, v_col) in enumerate(prov_rows):
        ry = 976 + r_i * 19
        cv.draw_text(1148, ry, f"{k_txt:<15}:", p["muted"], scale=1, max_px=106)
        cv.draw_text(1252, ry, v_txt, v_col, scale=1, max_px=386)

    # Encode, validate, and write PNG atomically
    png_bytes = encode_png_rgb(BOARD_WIDTH, BOARD_HEIGHT, bytes(cv.buf))
    val_w, val_h, _ = decode_and_validate_png_rgb(png_bytes)
    if (val_w, val_h) != (BOARD_WIDTH, BOARD_HEIGHT):
        raise RuntimeError(f"Decoded PNG dimensions {(val_w, val_h)} != {(BOARD_WIDTH, BOARD_HEIGHT)}")

    out_file = Path(out_path)
    out_file.parent.mkdir(parents=True, exist_ok=True)
    out_file.write_bytes(png_bytes)
    sha256_hex = hashlib.sha256(png_bytes).hexdigest()

    return {
        "schema_version": SCHEMA_VERSION,
        "output_png": str(out_file),
        "width": val_w,
        "height": val_h,
        "color_mode": "RGB24",
        "size_bytes": len(png_bytes),
        "sha256": sha256_hex,
        "metrics": metrics,
        "layout": layout,
        "text_items_count": len(cv.text_log),
        "truncated_text_count": sum(1 for item in cv.text_log if item["truncated"]),
        "unknown_char_items_count": sum(1 for item in cv.text_log if item["unknown_chars"]),
        "text_log": cv.text_log,
    }


def _parse_args(argv: Optional[Sequence[str]] = None) -> argparse.Namespace:
    parser = argparse.ArgumentParser(
        description="Render the 1680x1080 RGB24 Closed-Loop 5-Channel & Preference Architecture Board PNG."
    )
    parser.add_argument(
        "--output",
        type=Path,
        default=DEFAULT_OUTPUT_PNG,
        help="Destination path for the rendered 1680x1080 RGB24 PNG.",
    )
    parser.add_argument(
        "--summary-json",
        type=Path,
        default=DEFAULT_WAVE22_SUMMARY_JSON,
        help="Optional path to wave22_40interactions_and_24soup_summary.json (falls back deterministically).",
    )
    parser.add_argument(
        "--json-receipt",
        action="store_true",
        help="Print compact JSON receipt to stdout.",
    )
    return parser.parse_args(argv)


def main(argv: Optional[Sequence[str]] = None) -> int:
    args = _parse_args(argv)
    receipt = render_closed_loop_architecture_board(
        out_path=args.output,
        summary_json_path=args.summary_json,
    )
    summary_out = {
        "schema_version": receipt["schema_version"],
        "output_png": receipt["output_png"],
        "width": receipt["width"],
        "height": receipt["height"],
        "color_mode": receipt["color_mode"],
        "size_bytes": receipt["size_bytes"],
        "sha256": receipt["sha256"],
        "source_mode": receipt["metrics"]["source_mode"],
        "text_items_count": receipt["text_items_count"],
        "truncated_text_count": receipt["truncated_text_count"],
        "unknown_char_items_count": receipt["unknown_char_items_count"],
    }
    if args.json_receipt:
        print(json.dumps(summary_out, indent=2))
    else:
        print(
            f"[OK] Rendered {summary_out['width']}x{summary_out['height']} {summary_out['color_mode']} "
            f"({summary_out['size_bytes']:,} B, source={summary_out['source_mode']}, "
            f"truncated={summary_out['truncated_text_count']}) -> {summary_out['output_png']}"
        )
    return 0


if __name__ == "__main__":
    sys.exit(main())
