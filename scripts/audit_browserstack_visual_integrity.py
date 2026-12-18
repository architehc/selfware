#!/usr/bin/env python3
"""Pure-stdlib BrowserStack visual QA integrity gate and receipt auditor.

Implements fail-closed pixel and metadata verification without third-party
dependencies (100% Python standard library: `struct`, `zlib`, `json`, `math`,
`pathlib`, `xml.etree.ElementTree`) so CI parity suites run hermetically inside
a bare `python3 -m venv` with zero external packages:

1. Pure-Python PNG decoder (`IHDR` + concatenated `IDAT` `zlib.decompress` +
   exact scanline unfiltering for PNG Filter Types `0..4` None/Sub/Up/Average/
   Paeth across 8-bit/16-bit Grayscale, RGB, Indexed-Palette, Grayscale+Alpha,
   and RGBA) plus pure-Python PNG encoder for hermetic unit testing.
2. Exact pixel telemetry: `mean_luminance`, `std_luminance`, `raw_mean_luminance`,
   `raw_std_luminance`, `interior_std_luminance`, `pillarbox_ratio` (border /
   pillarbox padding ratio), and `bottom_strip_contrast`.
3. Fail-closed visual gates:
   - `BLANK_OR_SOLID_FRAME`: `std_luminance < 0.02` (or full-screen mobile app
     interior canvas `interior_std_luminance < 0.02` when OS status/nav chrome
     frames an otherwise blank `#FFFFFF` surface).
   - `THEME_LUMA_POLARITY_MISMATCH`: filename/caption claims dark polarity
     (`nocturne` / `night` / `oled` / `dark`) while `mean_luminance > 0.30`
     (accounting for centered tablet `.page` dark modals), OR claims light
     polarity (`kaleido` / `archival_day` / `light` / `day`) while
     `mean_luminance < 0.22`.
   - `FOREGROUND_PACKAGE_OR_LAUNCHER_ESCAPE`: inspects companion Appium /
     UIAutomator / XCUITest Hierarchy XML, `summary.json` / `session_detail.json`
     foreground package & session error states, device logs, and mobile
     home-launcher wallpaper/chrome invariants so Android/iOS launcher escapes
     are never counted as `non_blank_healthy: true`.
4. Honest session-scope separation (`AGENTS.md` Rule 3): classifies sessions
   into `ui_fixture_sessions` vs `live_inference_sessions` (and flags failed /
   incomplete sessions and duplicate/orphan `summary.json` screenshot paths).
"""
from __future__ import annotations

import argparse
from dataclasses import asdict, dataclass, field
import datetime as dt
import hashlib
import json
import math
import pathlib
import re
import struct
import sys
from typing import Any, Dict, List, Mapping, Optional, Sequence, Set, Tuple
import xml.etree.ElementTree as ET
import zlib

SCHEMA_VERSION = "selfware-bs-visual-integrity-audit/1.0"
PNG_SIGNATURE = b"\x89PNG\r\n\x1a\n"

GATE_BLANK_OR_SOLID = "BLANK_OR_SOLID_FRAME"
GATE_THEME_POLARITY = "THEME_LUMA_POLARITY_MISMATCH"
GATE_LAUNCHER_ESCAPE = "FOREGROUND_PACKAGE_OR_LAUNCHER_ESCAPE"

BLANK_STD_LUMA_THRESHOLD = 0.02
DARK_THEME_MAX_MEAN_LUMA = 0.30
LIGHT_THEME_MIN_MEAN_LUMA = 0.22
PILLARBOX_BLACK_MAX_CHANNEL = 12

DARK_POLARITY_TOKENS: Set[str] = {"nocturne", "night", "oled", "dark"}
LIGHT_POLARITY_TOKENS: Set[str] = {"kaleido", "light", "day"}

SELFWARE_ALLOWED_PACKAGE_SUBSTRINGS: Tuple[str, ...] = (
    "design.selfware",
    "com.selfware",
    "selfwaresubstrate",
    "selfware_substrate",
    "selfware.substrate",
)

SYSTEM_UI_IGNORED_PACKAGES: Set[str] = {
    "com.android.systemui",
    "android",
}

KNOWN_LAUNCHER_PACKAGES: Set[str] = {
    "com.google.android.apps.nexuslauncher",
    "com.sec.android.app.launcher",
    "com.android.launcher",
    "com.android.launcher2",
    "com.android.launcher3",
    "com.miui.home",
    "com.oneplus.launcher",
    "net.oneplus.launcher",
    "com.oppo.launcher",
    "com.coloros.safecenter",
    "com.huawei.android.launcher",
    "com.hihonor.android.launcher",
    "com.motorola.launcher3",
    "com.nothing.launcher",
    "com.teslacoilsw.launcher",
    "com.microsoft.launcher",
    "com.sonymobile.home",
    "com.asus.launcher",
    "com.lge.launcher2",
    "com.lge.launcher3",
    "com.apple.springboard",
    "springboard",
}

LAUNCHER_XML_RESOURCE_HINTS: Tuple[str, ...] = (
    ":id/workspace",
    ":id/hotseat",
    ":id/search_container_hotseat",
    ":id/apps_list_view",
    ":id/qsb_widget",
    ":id/launcher",
    "nexuslauncheractivity",
)

COMPOSITE_ROOT_IMAGE_PATTERNS: Tuple[str, ...] = (
    "contact_sheet",
    "visual_board",
    "master_matrix",
    "master_visual_board",
    "leaderboard",
    "scorecard",
)


@dataclass(frozen=True)
class PngImage:
    """Decoded 8-bit RGB (+ optional alpha) image produced purely via stdlib."""

    width: int
    height: int
    bit_depth: int
    color_type: int
    rgb: bytes
    alpha: Optional[bytes] = None
    filter_counts: Mapping[int, int] = field(default_factory=dict)


def paeth_predictor(a: int, b: int, c: int) -> int:
    """PNG specification Paeth predictor (RFC 2083 Section 6.6)."""
    p = a + b - c
    pa = p - a if p >= a else a - p
    pb = p - b if p >= b else b - p
    pc = p - c if p >= c else c - p
    if pa <= pb and pa <= pc:
        return a
    if pb <= pc:
        return b
    return c


def _png_chunk(chunk_type: bytes, payload: bytes) -> bytes:
    crc = zlib.crc32(chunk_type + payload) & 0xFFFFFFFF
    return struct.pack(">I", len(payload)) + chunk_type + payload + struct.pack(">I", crc)


def encode_png_bytes(
    width: int,
    height: int,
    pixels: bytes,
    *,
    color_type: int = 2,
    filter_type: int = 0,
) -> bytes:
    """Encode an 8-bit Grayscale (`0`), RGB (`2`), or RGBA (`6`) image to PNG bytes.

    Supports all 5 PNG scanline filter modes (`0..4`) for roundtrip testing.
    """
    if width <= 0 or height <= 0:
        raise ValueError(f"Invalid PNG dimensions: {width}x{height}")
    channels = {0: 1, 2: 3, 6: 4}.get(color_type)
    if channels is None:
        raise ValueError(f"Unsupported encode color_type={color_type}; expected 0, 2, or 6")
    if filter_type not in (0, 1, 2, 3, 4):
        raise ValueError(f"Unsupported PNG filter_type={filter_type}; expected 0..4")

    stride = width * channels
    if len(pixels) != stride * height:
        raise ValueError(
            f"Expected {stride * height} pixel bytes for {width}x{height} color_type={color_type}, "
            f"got {len(pixels)}"
        )

    raw = bytearray()
    prev = bytes(stride)
    for y in range(height):
        row = pixels[y * stride : (y + 1) * stride]
        raw.append(filter_type)
        if filter_type == 0:
            raw.extend(row)
        elif filter_type == 1:
            for i in range(stride):
                left = row[i - channels] if i >= channels else 0
                raw.append((row[i] - left) & 0xFF)
        elif filter_type == 2:
            for i in range(stride):
                raw.append((row[i] - prev[i]) & 0xFF)
        elif filter_type == 3:
            for i in range(stride):
                left = row[i - channels] if i >= channels else 0
                raw.append((row[i] - ((left + prev[i]) >> 1)) & 0xFF)
        elif filter_type == 4:
            for i in range(stride):
                left = row[i - channels] if i >= channels else 0
                up = prev[i]
                up_left = prev[i - channels] if i >= channels else 0
                raw.append((row[i] - paeth_predictor(left, up, up_left)) & 0xFF)
        prev = row

    ihdr = struct.pack(">IIBBBBB", width, height, 8, color_type, 0, 0, 0)
    idat = zlib.compress(bytes(raw), level=6)
    return (
        PNG_SIGNATURE
        + _png_chunk(b"IHDR", ihdr)
        + _png_chunk(b"IDAT", idat)
        + _png_chunk(b"IEND", b"")
    )


def decode_png_bytes(data: bytes, *, verify_crc: bool = True) -> PngImage:
    """Decode non-interlaced PNG bytes into packed 8-bit RGB (+ optional alpha).

    Supports PNG Filter Types `0..4` (None, Sub, Up, Average, Paeth) across
    8-bit and 16-bit Grayscale (`0`), RGB (`2`), Palette (`3`), Grayscale+Alpha
    (`4`), and RGBA (`6`).
    """
    if len(data) < 33 or data[:8] != PNG_SIGNATURE:
        raise ValueError("Invalid PNG signature or truncated stream")

    pos = 8
    seen_ihdr = False
    seen_iend = False
    width = height = bit_depth = color_type = comp_method = filt_method = interlace = 0
    palette: bytes = b""
    trns: bytes = b""
    idat_chunks: List[bytes] = []

    while pos + 12 <= len(data):
        length = struct.unpack(">I", data[pos : pos + 4])[0]
        chunk_type = data[pos + 4 : pos + 8]
        chunk_end = pos + 8 + length
        if chunk_end + 4 > len(data):
            raise ValueError(f"Truncated PNG chunk {chunk_type!r}")
        chunk_data = data[pos + 8 : chunk_end]
        expected_crc = struct.unpack(">I", data[chunk_end : chunk_end + 4])[0]
        if verify_crc:
            actual_crc = zlib.crc32(chunk_type + chunk_data) & 0xFFFFFFFF
            if actual_crc != expected_crc:
                raise ValueError(
                    f"PNG CRC mismatch in chunk {chunk_type.decode('latin1', errors='replace')}: "
                    f"expected 0x{expected_crc:08x}, got 0x{actual_crc:08x}"
                )
        pos = chunk_end + 4

        if chunk_type == b"IHDR":
            if length != 13 or seen_ihdr:
                raise ValueError("Malformed or duplicate IHDR chunk")
            (
                width,
                height,
                bit_depth,
                color_type,
                comp_method,
                filt_method,
                interlace,
            ) = struct.unpack(">IIBBBBB", chunk_data)
            seen_ihdr = True
        elif chunk_type == b"PLTE":
            palette = chunk_data
        elif chunk_type == b"tRNS":
            trns = chunk_data
        elif chunk_type == b"IDAT":
            idat_chunks.append(chunk_data)
        elif chunk_type == b"IEND":
            seen_iend = True
            break

    if not seen_ihdr or not idat_chunks or not seen_iend:
        raise ValueError("Incomplete PNG stream (missing IHDR, IDAT, or IEND)")
    if width <= 0 or height <= 0:
        raise ValueError(f"Invalid PNG geometry: {width}x{height}")
    if comp_method != 0 or filt_method != 0:
        raise ValueError(f"Unsupported PNG compression/filter method: {comp_method}/{filt_method}")
    if interlace != 0:
        raise ValueError("Interlaced Adam7 PNG streams are not supported")
    if bit_depth not in (8, 16):
        raise ValueError(f"Unsupported PNG bit depth: {bit_depth} (expected 8 or 16)")
    if color_type == 3 and bit_depth != 8:
        raise ValueError(f"Unsupported indexed-palette bit depth: {bit_depth}")

    channels = {0: 1, 2: 3, 3: 1, 4: 2, 6: 4}.get(color_type)
    if channels is None:
        raise ValueError(f"Unsupported PNG color_type: {color_type}")
    if color_type == 3 and len(palette) < 3:
        raise ValueError("Indexed-color PNG missing PLTE palette chunk")

    step_bytes = bit_depth // 8
    bpp = channels * step_bytes
    stride = width * bpp
    raw = zlib.decompress(b"".join(idat_chunks))
    expected_raw_len = height * (1 + stride)
    if len(raw) < expected_raw_len:
        raise ValueError(
            f"Decompressed IDAT too short: expected >= {expected_raw_len} B, got {len(raw)} B"
        )

    rgb = bytearray(width * height * 3)
    has_alpha = color_type in (4, 6) or (color_type == 3 and bool(trns))
    alpha_buf: Optional[bytearray] = bytearray(width * height) if has_alpha else None
    prev = bytearray(stride)
    zero_stride = bytes(stride)
    filter_counts: Dict[int, int] = {0: 0, 1: 0, 2: 0, 3: 0, 4: 0}

    idx = 0
    for y in range(height):
        flt = raw[idx]
        s = idx + 1
        e = s + stride
        idx = e
        rslice = raw[s:e]
        if flt not in filter_counts:
            raise ValueError(f"Invalid PNG scanline filter type {flt} at row {y}")
        filter_counts[flt] += 1

        if flt == 0:
            row = bytearray(rslice)
        elif flt == 1:
            row = bytearray(rslice)
            for i in range(bpp, stride):
                row[i] = (row[i] + row[i - bpp]) & 0xFF
        elif flt == 2:
            if rslice == zero_stride:
                row = prev
            else:
                row = bytearray((a + b) & 0xFF for a, b in zip(rslice, prev))
        elif flt == 3:
            row = bytearray(rslice)
            p_row = prev
            for i in range(bpp):
                row[i] = (row[i] + (p_row[i] >> 1)) & 0xFF
            for i in range(bpp, stride):
                row[i] = (row[i] + ((row[i - bpp] + p_row[i]) >> 1)) & 0xFF
        else:  # flt == 4 (Paeth)
            if rslice == zero_stride:
                row = prev
            else:
                row = bytearray(rslice)
                p_row = prev
                nz_prefix = stride - len(rslice.lstrip(b"\x00"))
                nz_end = max(bpp, len(rslice.rstrip(b"\x00")))
                if nz_prefix >= bpp:
                    row[:nz_prefix] = p_row[:nz_prefix]
                    start_i = nz_prefix
                else:
                    for i in range(bpp):
                        row[i] = (row[i] + p_row[i]) & 0xFF
                    start_i = bpp

                for i in range(start_i, nz_end):
                    a = row[i - bpp]
                    b = p_row[i]
                    c = p_row[i - bpp]
                    pr = a + b - c
                    pa = pr - a if pr >= a else a - pr
                    pb = pr - b if pr >= b else b - pr
                    pc = pr - c if pr >= c else c - pr
                    pred = a if (pa <= pb and pa <= pc) else (b if pb <= pc else c)
                    row[i] = (row[i] + pred) & 0xFF

                if nz_end < stride:
                    if row[nz_end - bpp : nz_end] == p_row[nz_end - bpp : nz_end]:
                        row[nz_end:stride] = p_row[nz_end:stride]
                    else:
                        for i in range(nz_end, stride):
                            a = row[i - bpp]
                            b = p_row[i]
                            c = p_row[i - bpp]
                            pr = a + b - c
                            pa = pr - a if pr >= a else a - pr
                            pb = pr - b if pr >= b else b - pr
                            pc = pr - c if pr >= c else c - pr
                            pred = a if (pa <= pb and pa <= pc) else (b if pb <= pc else c)
                            row[i] = (row[i] + pred) & 0xFF

        prev = row
        out_off = y * width * 3
        out_end = out_off + width * 3
        a_off = y * width

        if color_type == 2 and step_bytes == 1:
            rgb[out_off:out_end] = row
        elif color_type == 6 and step_bytes == 1:
            rgb[out_off:out_end:3] = row[0:stride:4]
            rgb[out_off + 1 : out_end : 3] = row[1:stride:4]
            rgb[out_off + 2 : out_end : 3] = row[2:stride:4]
            if alpha_buf is not None:
                alpha_buf[a_off : a_off + width] = row[3:stride:4]
        elif color_type == 0 and step_bytes == 1:
            rgb[out_off:out_end:3] = row
            rgb[out_off + 1 : out_end : 3] = row
            rgb[out_off + 2 : out_end : 3] = row
        elif color_type == 4 and step_bytes == 1:
            g_plane = row[0:stride:2]
            rgb[out_off:out_end:3] = g_plane
            rgb[out_off + 1 : out_end : 3] = g_plane
            rgb[out_off + 2 : out_end : 3] = g_plane
            if alpha_buf is not None:
                alpha_buf[a_off : a_off + width] = row[1:stride:2]
        elif color_type == 3:
            plte_entries = len(palette) // 3
            for x in range(width):
                p_idx = row[x]
                dst = out_off + x * 3
                if p_idx < plte_entries:
                    rgb[dst : dst + 3] = palette[p_idx * 3 : p_idx * 3 + 3]
                if alpha_buf is not None:
                    alpha_buf[a_off + x] = trns[p_idx] if p_idx < len(trns) else 255
        else:
            # 16-bit per channel: take MSB byte
            if color_type == 2:
                rgb[out_off:out_end:3] = row[0:stride:6]
                rgb[out_off + 1 : out_end : 3] = row[2:stride:6]
                rgb[out_off + 2 : out_end : 3] = row[4:stride:6]
            elif color_type == 6:
                rgb[out_off:out_end:3] = row[0:stride:8]
                rgb[out_off + 1 : out_end : 3] = row[2:stride:8]
                rgb[out_off + 2 : out_end : 3] = row[4:stride:8]
                if alpha_buf is not None:
                    alpha_buf[a_off : a_off + width] = row[6:stride:8]
            elif color_type == 0:
                g16 = row[0:stride:2]
                rgb[out_off:out_end:3] = g16
                rgb[out_off + 1 : out_end : 3] = g16
                rgb[out_off + 2 : out_end : 3] = g16
            elif color_type == 4:
                g16 = row[0:stride:4]
                rgb[out_off:out_end:3] = g16
                rgb[out_off + 1 : out_end : 3] = g16
                rgb[out_off + 2 : out_end : 3] = g16
                if alpha_buf is not None:
                    alpha_buf[a_off : a_off + width] = row[2:stride:4]

    return PngImage(
        width=width,
        height=height,
        bit_depth=bit_depth,
        color_type=color_type,
        rgb=bytes(rgb),
        alpha=bytes(alpha_buf) if alpha_buf is not None else None,
        filter_counts=filter_counts,
    )


def detect_active_viewport_bbox(img: PngImage) -> Tuple[int, int, int, int]:
    """Locate active non-pillarbox `(x0, y0, x1_excl, y1_excl)` bounds inside `img`."""
    w, h = img.width, img.height
    if w < 16 or h < 16:
        return 0, 0, w, h

    buf = img.rgb
    probe_ys = sorted({h // 6, h // 3, h // 2, (2 * h) // 3, (5 * h) // 6})
    x0 = 0
    max_trim_x = w // 3
    while x0 < max_trim_x:
        if any(
            max(
                buf[(py * w + x0) * 3],
                buf[(py * w + x0) * 3 + 1],
                buf[(py * w + x0) * 3 + 2],
            )
            > PILLARBOX_BLACK_MAX_CHANNEL
            for py in probe_ys
        ):
            break
        x0 += 1

    x1 = w - 1
    min_keep_x1 = (2 * w) // 3
    while x1 >= min_keep_x1:
        if any(
            max(
                buf[(py * w + x1) * 3],
                buf[(py * w + x1) * 3 + 1],
                buf[(py * w + x1) * 3 + 2],
            )
            > PILLARBOX_BLACK_MAX_CHANNEL
            for py in probe_ys
        ):
            break
        x1 -= 1

    if x1 - x0 + 1 < max(4, w // 5):
        x0, x1 = 0, w - 1

    probe_xs = sorted(
        {
            x0 + (x1 - x0) // 6,
            x0 + (x1 - x0) // 3,
            x0 + (x1 - x0) // 2,
            x0 + (2 * (x1 - x0)) // 3,
            x0 + (5 * (x1 - x0)) // 6,
        }
    )
    y0 = 0
    max_trim_y = h // 4
    while y0 < max_trim_y:
        if any(
            max(
                buf[(y0 * w + px) * 3],
                buf[(y0 * w + px) * 3 + 1],
                buf[(y0 * w + px) * 3 + 2],
            )
            > PILLARBOX_BLACK_MAX_CHANNEL
            for px in probe_xs
        ):
            break
        y0 += 1

    y1 = h - 1
    min_keep_y1 = (3 * h) // 4
    while y1 >= min_keep_y1:
        if any(
            max(
                buf[(y1 * w + px) * 3],
                buf[(y1 * w + px) * 3 + 1],
                buf[(y1 * w + px) * 3 + 2],
            )
            > PILLARBOX_BLACK_MAX_CHANNEL
            for px in probe_xs
        ):
            break
        y1 -= 1

    if y1 - y0 + 1 < max(4, h // 5):
        y0, y1 = 0, h - 1

    return x0, y0, x1 + 1, y1 + 1


def _region_luma_mean_std(
    rgb: bytes,
    img_width: int,
    x0: int,
    y0: int,
    x1: int,
    y1: int,
    *,
    step_x: int = 1,
    step_y: int = 1,
) -> Tuple[float, float]:
    """Compute Rec.709 `(mean_luminance, std_luminance)` on `[x0..x1) x [y0..y1)`."""
    if x1 <= x0 or y1 <= y0:
        return 0.0, 0.0

    if step_x == 1 and step_y == 1 and x0 == 0 and x1 == img_width:
        start = y0 * img_width * 3
        end = y1 * img_width * 3
        r_plane = rgb[start:end:3]
        g_plane = rgb[start + 1 : end : 3]
        b_plane = rgb[start + 2 : end : 3]
        n = len(r_plane)
        if n == 0:
            return 0.0, 0.0
        inv_255 = 1.0 / 255.0
        mean_y = (
            0.2126 * sum(r_plane) + 0.7152 * sum(g_plane) + 0.0722 * sum(b_plane)
        ) * inv_255 / n
        sum_y2 = 0.0
        c_r = 0.2126 * inv_255
        c_g = 0.7152 * inv_255
        c_b = 0.0722 * inv_255
        for r, g, b in zip(r_plane, g_plane, b_plane):
            lum = c_r * r + c_g * g + c_b * b
            sum_y2 += lum * lum
        var_y = max(0.0, (sum_y2 / n) - (mean_y * mean_y))
        return mean_y, math.sqrt(var_y)

    inv_255 = 1.0 / 255.0
    c_r = 0.2126 * inv_255
    c_g = 0.7152 * inv_255
    c_b = 0.0722 * inv_255
    sum_y = 0.0
    sum_y2 = 0.0
    n = 0
    row_stride = img_width * 3
    sx3 = step_x * 3
    for y in range(y0, y1, step_y):
        base = y * row_stride
        start_o = base + x0 * 3
        end_o = base + x1 * 3
        for off in range(start_o, end_o, sx3):
            lum = c_r * rgb[off] + c_g * rgb[off + 1] + c_b * rgb[off + 2]
            sum_y += lum
            sum_y2 += lum * lum
            n += 1
    if n == 0:
        return 0.0, 0.0
    mean_y = sum_y / n
    var_y = max(0.0, (sum_y2 / n) - (mean_y * mean_y))
    return mean_y, math.sqrt(var_y)


def infer_claimed_theme_polarity(name: str, caption: str = "") -> Optional[str]:
    """Infer claimed `'dark'` or `'light'` polarity from filename/caption tokens."""
    combined = f"{name} {caption}".strip().lower()
    if not combined:
        return None
    # Split camelCase before tokenizing non-alphanumerics
    de_camel = re.sub(r"([a-z])([A-Z])", r"\1_\2", f"{name} {caption}").lower()
    tokens = set(t for t in re.split(r"[^a-z0-9]+", de_camel) if t)
    has_dark = bool(tokens & DARK_POLARITY_TOKENS)
    has_light = bool(tokens & LIGHT_POLARITY_TOKENS) or ("archival_day" in combined)
    if has_dark and not has_light:
        return "dark"
    if has_light and not has_dark:
        return "light"
    return None


def _is_selfware_package(pkg: str) -> bool:
    low = pkg.strip().lower()
    if not low:
        return False
    return any(sub in low for sub in SELFWARE_ALLOWED_PACKAGE_SUBSTRINGS)


def _is_launcher_or_foreign_package(pkg: str) -> bool:
    low = pkg.strip().lower()
    if not low or low in SYSTEM_UI_IGNORED_PACKAGES:
        return False
    if low in KNOWN_LAUNCHER_PACKAGES:
        return True
    if any(tok in low for tok in ("launcher", "springboard", "miui.home", "trebuchet")):
        return True
    return not _is_selfware_package(low)


def inspect_hierarchy_xml_text(xml_text: str) -> Dict[str, Any]:
    """Inspect Appium / UIAutomator / XCUITest hierarchy XML for launcher escapes."""
    packages: Set[str] = set()
    launcher_resource_hits: List[str] = []
    parse_mode = "element_tree"

    try:
        root = ET.fromstring(xml_text)
        for elem in root.iter():
            for attr in ("package", "bundleId", "bundle_id", "application"):
                val = elem.attrib.get(attr)
                if val and val.strip():
                    packages.add(val.strip())
            tag_low = elem.tag.lower()
            if "xcuielementtypeapplication" in tag_low:
                app_name = (elem.attrib.get("name") or elem.attrib.get("label") or "").strip()
                if app_name:
                    packages.add(app_name)
            rid = (elem.attrib.get("resource-id") or elem.attrib.get("name") or "").lower()
            for hint in LAUNCHER_XML_RESOURCE_HINTS:
                if hint in rid and hint not in launcher_resource_hits:
                    launcher_resource_hits.append(hint)
    except ET.ParseError:
        parse_mode = "regex_fallback"
        for m in re.finditer(r'\b(?:package|bundleId|bundle_id)\s*=\s*"([^"]+)"', xml_text):
            if m.group(1).strip():
                packages.add(m.group(1).strip())
        low_xml = xml_text.lower()
        for hint in LAUNCHER_XML_RESOURCE_HINTS:
            if hint in low_xml:
                launcher_resource_hits.append(hint)

    non_sys_pkgs = sorted(p for p in packages if p.strip().lower() not in SYSTEM_UI_IGNORED_PACKAGES)
    foreign_or_launcher = [p for p in non_sys_pkgs if _is_launcher_or_foreign_package(p)]
    has_selfware = any(_is_selfware_package(p) for p in non_sys_pkgs)

    escaped = False
    reasons: List[str] = []
    for p in foreign_or_launcher:
        low_p = p.lower()
        if low_p in KNOWN_LAUNCHER_PACKAGES or "launcher" in low_p or "springboard" in low_p:
            escaped = True
            reasons.append(f"xml_launcher_package:{p}")
    if non_sys_pkgs and not has_selfware:
        escaped = True
        reasons.append(f"xml_missing_selfware_package:{','.join(non_sys_pkgs[:3])}")
    if launcher_resource_hits and not has_selfware:
        escaped = True
        reasons.append(f"xml_launcher_resource:{','.join(launcher_resource_hits[:3])}")

    return {
        "parse_mode": parse_mode,
        "packages": non_sys_pkgs,
        "has_selfware_package": has_selfware,
        "launcher_escape": escaped,
        "reasons": reasons,
    }


def _discover_companion_xml(png_path: pathlib.Path) -> Optional[pathlib.Path]:
    """Find companion hierarchy XML next to `png_path` or its parent device dir."""
    parent = png_path.parent
    candidates = [
        png_path.with_suffix(".xml"),
        parent / f"{png_path.stem}_hierarchy.xml",
        parent / f"{png_path.stem}_page_source.xml",
        parent / "hierarchy.xml",
        parent / "page_source.xml",
        parent / "window_dump.xml",
    ]
    if parent.name == "screenshots":
        dev_dir = parent.parent
        candidates.extend(
            [
                dev_dir / f"{png_path.stem}.xml",
                dev_dir / "hierarchy.xml",
                dev_dir / "page_source.xml",
                dev_dir / "window_dump.xml",
            ]
        )
    for cand in candidates:
        if cand.is_file():
            return cand
    return None


def _compute_launcher_visual_features(
    img: PngImage,
    x0: int,
    y0: int,
    x1: int,
    y1: int,
) -> Dict[str, Any]:
    """Compute fast pure-stdlib wallpaper vs structured-app-chrome metrics."""
    vw = x1 - x0
    vh = y1 - y0
    if vw < 16 or vh < 16:
        return {
            "mean_saturation": 0.0,
            "top3_color_bin_ratio": 1.0,
            "flat_header_row_ratio": 1.0,
            "header_sharp_edge_density": 0.0,
            "visual_launcher_suspect": False,
            "visual_launcher_reason": None,
        }

    sx = max(1, vw // 90)
    sy = max(1, vh // 160)
    xs = list(range(x0, x1, sx))
    ys = list(range(y0, y1, sy))
    gw = len(xs)
    gh = len(ys)
    buf = img.rgb
    w3 = img.width * 3

    grid: List[List[Tuple[int, int, int]]] = []
    for py in ys:
        base = py * w3
        grid.append([(buf[base + px * 3], buf[base + px * 3 + 1], buf[base + px * 3 + 2]) for px in xs])

    bins: Dict[Tuple[int, int, int], int] = {}
    sat_sum = 0.0
    n_body = 0
    by0 = int(gh * 0.06)
    by1 = max(by0 + 1, int(gh * 0.92))
    for gy in range(by0, min(gh, by1)):
        for r, g, b in grid[gy]:
            mx = r if r >= g else g
            if b > mx:
                mx = b
            mn = r if r <= g else g
            if b < mn:
                mn = b
            sat_sum += ((mx - mn) / mx) if mx > 3 else 0.0
            q = (r >> 4, g >> 4, b >> 4)
            bins[q] = bins.get(q, 0) + 1
            n_body += 1

    mean_sat = sat_sum / max(1, n_body)
    top3_ratio = sum(sorted(bins.values(), reverse=True)[:3]) / max(1, n_body)

    hy0 = int(gh * 0.07)
    hy1 = max(hy0 + 1, int(gh * 0.48))
    flat_rows = 0
    tot_rows = 0
    sharp_edges = 0
    tot_pairs = 0
    for gy in range(hy0, min(gh, hy1)):
        tot_rows += 1
        row = grid[gy]
        row_bins: Dict[Tuple[int, int, int], int] = {}
        prev_luma: Optional[float] = None
        for r, g, b in row:
            q = (r >> 4, g >> 4, b >> 4)
            row_bins[q] = row_bins.get(q, 0) + 1
            lum = 0.2126 * r + 0.7152 * g + 0.0722 * b
            if prev_luma is not None:
                if abs(lum - prev_luma) > 55.0:
                    sharp_edges += 1
                tot_pairs += 1
            prev_luma = lum
        if row_bins and (max(row_bins.values()) / max(1, gw)) >= 0.55:
            flat_rows += 1

    flat_top_ratio = flat_rows / max(1, tot_rows)
    edge_density = sharp_edges / max(1, tot_pairs)

    suspect = False
    reason: Optional[str] = None
    if vw >= 180 and vh >= 300:
        if flat_top_ratio < 0.35 and mean_sat >= 0.24 and top3_ratio < 0.64:
            suspect = True
            reason = (
                f"visual_wallpaper_launcher_l1(flat_top={flat_top_ratio:.3f}<0.35,"
                f"sat={mean_sat:.3f}>=0.24,top3={top3_ratio:.3f}<0.64)"
            )
        elif flat_top_ratio < 0.36 and top3_ratio < 0.60 and edge_density <= 0.035:
            suspect = True
            reason = (
                f"visual_pastel_launcher_l2(flat_top={flat_top_ratio:.3f}<0.36,"
                f"top3={top3_ratio:.3f}<0.60,edge_top={edge_density:.3f}<=0.035)"
            )

    return {
        "mean_saturation": round(mean_sat, 4),
        "top3_color_bin_ratio": round(top3_ratio, 4),
        "flat_header_row_ratio": round(flat_top_ratio, 4),
        "header_sharp_edge_density": round(edge_density, 4),
        "visual_launcher_suspect": suspect,
        "visual_launcher_reason": reason,
    }


def _evaluate_metadata_launcher_escape(
    metadata: Optional[Mapping[str, Any]],
    hierarchy_xml_text: Optional[str],
) -> Tuple[bool, List[str]]:
    """Evaluate deterministic XML / JSON / session foreground-package launcher escapes."""
    reasons: List[str] = []
    if metadata:
        if metadata.get("launcher_escape") is True or metadata.get("is_home_launcher") is True:
            reasons.append("metadata_explicit_launcher_escape")
        for key in (
            "foreground_package",
            "active_package",
            "current_package",
            "window_package",
            "top_activity",
            "bundle_id",
            "bundleId",
        ):
            raw_val = metadata.get(key)
            if isinstance(raw_val, str) and raw_val.strip():
                pkg = raw_val.strip().split("/")[0]
                if _is_launcher_or_foreign_package(pkg):
                    reasons.append(f"metadata_{key}:{raw_val.strip()}")

        sess_status = str(metadata.get("session_status") or "").strip().lower()
        tc_passed = metadata.get("testcases_passed")
        frame_name = str(metadata.get("frame_name") or "").lower()
        if sess_status in ("error", "timedout"):
            reasons.append(f"unlaunched_session_status:{sess_status}")
        elif (
            sess_status == "running"
            and (tc_passed == 0 or tc_passed is None)
            and "invisible_forces_frame" in frame_name
        ):
            reasons.append("incomplete_running_session_fallback_frame")

    if hierarchy_xml_text:
        xml_res = inspect_hierarchy_xml_text(hierarchy_xml_text)
        if xml_res["launcher_escape"]:
            reasons.extend(xml_res["reasons"])

    return bool(reasons), reasons


def audit_png_bytes(
    png_bytes: bytes,
    *,
    name: str = "frame.png",
    caption: str = "",
    metadata: Optional[Mapping[str, Any]] = None,
    hierarchy_xml_text: Optional[str] = None,
    verify_crc: bool = True,
) -> Dict[str, Any]:
    """Decode and audit a single PNG byte buffer against fail-closed visual QA gates."""
    stem = pathlib.Path(name).stem
    img = decode_png_bytes(png_bytes, verify_crc=verify_crc)
    raw_w, raw_h = img.width, img.height
    x0, y0, x1, y1 = detect_active_viewport_bbox(img)
    vp_w = x1 - x0
    vp_h = y1 - y0
    pillarbox_ratio = max(0.0, 1.0 - (vp_w * vp_h) / float(max(1, raw_w * raw_h)))

    raw_mean, raw_std = _region_luma_mean_std(img.rgb, raw_w, 0, 0, raw_w, raw_h)
    if x0 == 0 and y0 == 0 and x1 == raw_w and y1 == raw_h:
        vp_mean, vp_std = raw_mean, raw_std
    else:
        vp_mean, vp_std = _region_luma_mean_std(img.rgb, raw_w, x0, y0, x1, y1)

    if vp_w >= 100 and vp_h >= 100:
        ix0 = x0 + max(1, int(round(vp_w * 0.05)))
        ix1 = x0 + max(ix0 - x0 + 1, int(round(vp_w * 0.95)))
        iy0 = y0 + max(1, int(round(vp_h * 0.07)))
        iy1 = y0 + max(iy0 - y0 + 1, int(round(vp_h * 0.91)))
        int_mean, int_std = _region_luma_mean_std(img.rgb, raw_w, ix0, iy0, ix1, iy1)
    else:
        int_mean, int_std = vp_mean, vp_std

    # Bottom-strip contrast (detects modal bottom-edge bleed-through)
    strip_h = max(1, int(round(vp_h * 0.04)))
    by0 = max(y0, y1 - strip_h)
    b_mean, b_std = _region_luma_mean_std(img.rgb, raw_w, x0, by0, x1, y1)
    ly0 = y0 + int(round(vp_h * 0.84))
    ly1 = max(ly0 + 1, by0)
    low_mean, _ = _region_luma_mean_std(img.rgb, raw_w, x0, ly0, x1, ly1)
    bottom_luma_delta = abs(b_mean - low_mean)
    bottom_strip_contrast = max(bottom_luma_delta, b_std)
    bottom_bleed_suspect = bool(
        vp_h >= 200 and b_std >= 0.16 and bottom_luma_delta >= 0.30
    )

    # Centered tablet `.page` modal detection (e.g. 720x960 iPad Air 13 dark modal over light backdrop)
    aspect_wh = vp_w / float(max(1, vp_h))
    cx0 = x0 + int(round(vp_w * 0.20))
    cx1 = max(cx0 + 1, x0 + int(round(vp_w * 0.80)))
    cy0 = y0 + int(round(vp_h * 0.18))
    cy1 = max(cy0 + 1, y0 + int(round(vp_h * 0.82)))
    center_mean, _ = _region_luma_mean_std(img.rgb, raw_w, cx0, cy0, cx1, cy1)

    top_margin_y1 = max(y0 + 1, y0 + int(round(vp_h * 0.10)))
    left_margin_x1 = max(x0 + 1, x0 + int(round(vp_w * 0.12)))
    right_margin_x0 = min(x1 - 1, x0 + int(round(vp_w * 0.88)))
    tm_mean, _ = _region_luma_mean_std(img.rgb, raw_w, x0, y0, x1, top_margin_y1)
    lm_mean, _ = _region_luma_mean_std(img.rgb, raw_w, x0, y0, left_margin_x1, y1)
    rm_mean, _ = _region_luma_mean_std(img.rgb, raw_w, right_margin_x0, y0, x1, y1)
    margin_mean = (tm_mean + lm_mean + rm_mean) / 3.0

    is_tablet_centered_modal = bool(
        vp_w >= 500
        and 0.65 <= aspect_wh <= 1.55
        and margin_mean >= 0.55
        and (margin_mean - center_mean) >= 0.25
    )

    launcher_feats = _compute_launcher_visual_features(img, x0, y0, x1, y1)

    gate_failures: List[str] = []
    failure_reasons: List[str] = []

    # Gate 1: BLANK_OR_SOLID_FRAME
    is_blank = (vp_std < BLANK_STD_LUMA_THRESHOLD) or (
        vp_w >= 100 and vp_h >= 100 and int_std < BLANK_STD_LUMA_THRESHOLD
    )
    if is_blank:
        gate_failures.append(GATE_BLANK_OR_SOLID)
        if vp_std < BLANK_STD_LUMA_THRESHOLD:
            failure_reasons.append(
                f"std_luminance={vp_std:.4f} < {BLANK_STD_LUMA_THRESHOLD:.2f}"
            )
        else:
            failure_reasons.append(
                f"interior_std_luminance={int_std:.4f} < {BLANK_STD_LUMA_THRESHOLD:.2f} "
                f"(blank app canvas inside OS chrome)"
            )

    # Gate 2: THEME_LUMA_POLARITY_MISMATCH
    claimed_polarity = infer_claimed_theme_polarity(stem, caption=caption)
    effective_polarity_luma = (
        center_mean if (claimed_polarity == "dark" and is_tablet_centered_modal) else vp_mean
    )
    if claimed_polarity == "dark":
        if effective_polarity_luma > DARK_THEME_MAX_MEAN_LUMA or (
            not is_tablet_centered_modal and raw_mean > DARK_THEME_MAX_MEAN_LUMA
        ):
            gate_failures.append(GATE_THEME_POLARITY)
            failure_reasons.append(
                f"claimed=dark but mean_luminance={vp_mean:.4f} "
                f"(raw={raw_mean:.4f}, effective={effective_polarity_luma:.4f}) > {DARK_THEME_MAX_MEAN_LUMA:.2f}"
            )
    elif claimed_polarity == "light":
        if effective_polarity_luma < LIGHT_THEME_MIN_MEAN_LUMA:
            gate_failures.append(GATE_THEME_POLARITY)
            failure_reasons.append(
                f"claimed=light but mean_luminance={vp_mean:.4f} < {LIGHT_THEME_MIN_MEAN_LUMA:.2f}"
            )

    # Gate 3: FOREGROUND_PACKAGE_OR_LAUNCHER_ESCAPE
    meta_dict = dict(metadata or {})
    meta_dict.setdefault("frame_name", name)
    meta_escape, meta_reasons = _evaluate_metadata_launcher_escape(meta_dict, hierarchy_xml_text)
    visual_escape = bool(not is_blank and launcher_feats["visual_launcher_suspect"])
    if meta_escape or visual_escape:
        gate_failures.append(GATE_LAUNCHER_ESCAPE)
        failure_reasons.extend(meta_reasons)
        if visual_escape and launcher_feats["visual_launcher_reason"]:
            failure_reasons.append(str(launcher_feats["visual_launcher_reason"]))

    return {
        "name": stem,
        "file": pathlib.Path(name).name,
        "raw_width_px": raw_w,
        "raw_height_px": raw_h,
        "viewport_width_px": vp_w,
        "viewport_height_px": vp_h,
        "viewport_bbox": [x0, y0, x1, y1],
        "bit_depth": img.bit_depth,
        "color_type": img.color_type,
        "pillarbox_ratio": round(pillarbox_ratio, 4),
        "border_pillarbox_ratio": round(pillarbox_ratio, 4),
        "raw_mean_luminance": round(raw_mean, 4),
        "raw_std_luminance": round(raw_std, 4),
        "mean_luminance": round(vp_mean, 4),
        "std_luminance": round(vp_std, 4),
        "interior_mean_luminance": round(int_mean, 4),
        "interior_std_luminance": round(int_std, 4),
        "center_modal_luminance": round(center_mean, 4),
        "is_tablet_centered_modal": is_tablet_centered_modal,
        "claimed_theme_polarity": claimed_polarity,
        "effective_polarity_luminance": round(effective_polarity_luma, 4),
        "bottom_strip_mean_luminance": round(b_mean, 4),
        "bottom_strip_std_luminance": round(b_std, 4),
        "bottom_strip_luma_delta": round(bottom_luma_delta, 4),
        "bottom_strip_contrast": round(bottom_strip_contrast, 4),
        "bottom_bleed_through_suspect": bottom_bleed_suspect,
        "mean_saturation": launcher_feats["mean_saturation"],
        "top3_color_bin_ratio": launcher_feats["top3_color_bin_ratio"],
        "flat_header_row_ratio": launcher_feats["flat_header_row_ratio"],
        "header_sharp_edge_density": launcher_feats["header_sharp_edge_density"],
        "gate_failures": gate_failures,
        "failure_reasons": failure_reasons,
        "non_blank_healthy": len(gate_failures) == 0,
    }


def audit_png_file(
    png_path: pathlib.Path,
    *,
    caption: str = "",
    metadata: Optional[Mapping[str, Any]] = None,
    hierarchy_xml_path: Optional[pathlib.Path] = None,
    verify_crc: bool = True,
) -> Dict[str, Any]:
    """Audit a PNG file on disk, auto-discovering companion hierarchy XML if present."""
    raw = png_path.read_bytes()
    sha256_hex = hashlib.sha256(raw).hexdigest()
    xml_path = hierarchy_xml_path or _discover_companion_xml(png_path)
    xml_text = (
        xml_path.read_text(encoding="utf-8", errors="replace")
        if (xml_path is not None and xml_path.is_file())
        else None
    )
    res = audit_png_bytes(
        raw,
        name=png_path.name,
        caption=caption,
        metadata=metadata,
        hierarchy_xml_text=xml_text,
        verify_crc=verify_crc,
    )
    res["path"] = str(png_path)
    res["size_bytes"] = len(raw)
    res["sha256"] = sha256_hex
    res["companion_xml_path"] = str(xml_path) if xml_path is not None else None
    return res


def classify_session_execution_scope(
    suite_name: str,
    summary_meta: Mapping[str, Any],
    device_record: Optional[Mapping[str, Any]] = None,
) -> Dict[str, Any]:
    """Separate `ui_fixture_sessions` vs `live_inference_sessions` (`AGENTS.md` Rule 3).

    Fail-closed rule: a session is classified as `live_inference` ONLY when
    measured real-weight on-device LLM/GGUF decode telemetry is present (e.g.
    `browserstack_real_device_benchmarks` with non-zero `q4_0_270m` tok/s),
    never for synthetic `4 KiB` `pread` proxies (`qwen4_moe_offload`) or
    deterministic SwiftUI/Compose UI fixture studios (Waves 7-18, Pass A-C,
    Deep Visual Tour, Invisible Forces).
    """
    low_suite = (
        f"{suite_name} {summary_meta.get('suite', '')} {summary_meta.get('schema_version', '')}"
    ).lower()
    rec = dict(device_record or {})

    if "qwen4_moe_offload" in low_suite:
        return {
            "session_bucket": "ui_fixture_sessions",
            "is_live_inference": False,
            "execution_evidence": "synthetic_4kib_pread_microbenchmark_no_real_weights",
        }

    explicit_mode = str(
        rec.get("inference_execution_mode")
        or summary_meta.get("inference_execution_mode")
        or ""
    ).lower()
    if explicit_mode == "live_gguf_weights" or rec.get("live_gguf_inference_measured") is True:
        return {
            "session_bucket": "live_inference_sessions",
            "is_live_inference": True,
            "execution_evidence": "explicit_live_gguf_inference_measured",
        }

    # Check real-device benchmark tok/s telemetry
    has_measured_tok_s = False
    for key in ("q4_0_270m_tok_s", "decode_tok_per_sec", "gguf_tok_per_sec", "tok_per_sec"):
        val = rec.get(key)
        if isinstance(val, (int, float)) and not isinstance(val, bool) and float(val) > 0.0:
            has_measured_tok_s = True
            break
    if not has_measured_tok_s and "real_device_benchmarks" in low_suite:
        # Inspect nested benchmark probe payload in browserstack_real_device_benchmarks
        probe = rec.get("benchmark_probe") or rec.get("probe") or rec.get("metrics") or {}
        if isinstance(probe, dict) and probe:
            has_measured_tok_s = True
        elif str(summary_meta.get("trust_state", "")).lower() == "live_real_device_measured":
            has_measured_tok_s = True

    if has_measured_tok_s:
        return {
            "session_bucket": "live_inference_sessions",
            "is_live_inference": True,
            "execution_evidence": "measured_on_device_gguf_benchmark_telemetry",
        }

    return {
        "session_bucket": "ui_fixture_sessions",
        "is_live_inference": False,
        "execution_evidence": "ui_contract_and_rust_policy_fixture",
    }


def _is_composite_root_png(png_path: pathlib.Path, suite_dir: pathlib.Path) -> bool:
    if png_path.parent != suite_dir:
        return False
    low = png_path.stem.lower()
    return any(pat in low for pat in COMPOSITE_ROOT_IMAGE_PATTERNS)


def _extract_device_log_launcher_hints(dev_dir: pathlib.Path) -> List[str]:
    """Scan device logs for fatal app crashes without recovery."""
    hints: List[str] = []
    for log_path in sorted(dev_dir.glob("*.log")):
        try:
            txt = log_path.read_text(encoding="utf-8", errors="replace")
        except OSError:
            continue
        if "FATAL EXCEPTION" in txt and "design.selfware.substrate" in txt:
            hints.append(f"{log_path.name}:fatal_exception_in_selfware_substrate")
    return hints


def audit_browserstack_suite_dir(
    suite_dir: pathlib.Path,
    *,
    verify_crc: bool = True,
) -> Dict[str, Any]:
    """Audit an entire BrowserStack suite folder (`summary.json` + device folders + PNGs)."""
    suite_dir = suite_dir.resolve()
    if not suite_dir.is_dir():
        raise FileNotFoundError(f"BrowserStack suite directory does not exist: {suite_dir}")

    summary_path = suite_dir / "summary.json"
    summary: Dict[str, Any] = (
        json.loads(summary_path.read_text(encoding="utf-8"))
        if summary_path.is_file()
        else {}
    )
    report_md_path = suite_dir / "report.md"

    summary_devices: List[Mapping[str, Any]] = [
        d for d in (summary.get("devices") or []) if isinstance(d, dict)
    ]

    # Map milestone captions, summary screenshot references, and device records
    caption_by_stem: Dict[str, str] = {}
    frame_meta_by_path: Dict[str, Dict[str, Any]] = {}
    summary_all_ref_list: List[str] = []
    summary_unique_ref_paths: Set[str] = set()
    device_rec_by_dir: Dict[str, Mapping[str, Any]] = {}
    stale_prefix_remapped_count = 0

    def _resolve_ref_path(raw_str: str) -> Tuple[str, Optional[str], bool]:
        cand = pathlib.Path(raw_str)
        if cand.exists():
            resolved = cand.resolve()
            if suite_dir in resolved.parents:
                dev_name = (
                    resolved.parent.parent.name if resolved.parent.name == "screenshots" else None
                )
                return str(resolved), dev_name, False
        if cand.parent.name == "screenshots":
            dev_name = cand.parent.parent.name
            remapped = suite_dir / dev_name / "screenshots" / cand.name
            if remapped.exists():
                return str(remapped.resolve()), dev_name, True
        return raw_str, None, False

    for dev_rec in summary_devices:
        for r in dev_rec.get("receipts") or []:
            if isinstance(r, dict):
                for ms in r.get("milestones") or []:
                    if isinstance(ms, dict) and ms.get("name"):
                        caption_by_stem[str(ms["name"]).strip()] = str(ms.get("detail") or "")
        for sa in dev_rec.get("screenshot_audits") or []:
            if isinstance(sa, dict) and sa.get("path"):
                norm_p, _, _ = _resolve_ref_path(str(sa["path"]))
                frame_meta_by_path[norm_p] = dict(sa)
        for sp_raw in dev_rec.get("screenshot_paths") or []:
            if isinstance(sp_raw, str) and sp_raw.strip():
                norm_sp, dev_name, was_remapped = _resolve_ref_path(sp_raw)
                if was_remapped:
                    stale_prefix_remapped_count += 1
                summary_all_ref_list.append(norm_sp)
                summary_unique_ref_paths.add(norm_sp)
                if dev_name:
                    device_rec_by_dir[dev_name] = dev_rec

    # Discover device subdirectories (or flat PNG directory fallback)
    device_subdirs = sorted(
        d
        for d in suite_dir.iterdir()
        if d.is_dir() and ((d / "screenshots").is_dir() or (d / "session_detail.json").is_file())
    )

    ui_fixture_sessions: List[Dict[str, Any]] = []
    live_inference_sessions: List[Dict[str, Any]] = []
    failed_or_incomplete_sessions: List[Dict[str, Any]] = []
    device_audits: List[Dict[str, Any]] = []

    gate_counts_all: Dict[str, int] = {
        GATE_BLANK_OR_SOLID: 0,
        GATE_THEME_POLARITY: 0,
        GATE_LAUNCHER_ESCAPE: 0,
    }
    gate_counts_referenced: Dict[str, int] = {
        GATE_BLANK_OR_SOLID: 0,
        GATE_THEME_POLARITY: 0,
        GATE_LAUNCHER_ESCAPE: 0,
    }

    total_device_pngs = 0
    healthy_device_pngs = 0
    total_referenced_pngs_found = 0
    healthy_referenced_pngs = 0
    orphan_pngs_count = 0

    def _record_frame_counters(frame_res: Mapping[str, Any], is_ref: bool) -> None:
        nonlocal total_device_pngs, healthy_device_pngs
        nonlocal total_referenced_pngs_found, healthy_referenced_pngs, orphan_pngs_count
        total_device_pngs += 1
        if frame_res["non_blank_healthy"]:
            healthy_device_pngs += 1
        for g in frame_res["gate_failures"]:
            gate_counts_all[g] = gate_counts_all.get(g, 0) + 1
        if is_ref:
            total_referenced_pngs_found += 1
            if frame_res["non_blank_healthy"]:
                healthy_referenced_pngs += 1
            for g in frame_res["gate_failures"]:
                gate_counts_referenced[g] = gate_counts_referenced.get(g, 0) + 1
        else:
            orphan_pngs_count += 1

    if device_subdirs:
        matched_summary_slots: Set[int] = set()
        for dev_dir in device_subdirs:
            dev_rec = device_rec_by_dir.get(dev_dir.name)
            if dev_rec is None:
                # Match by slugified device_key if screenshot_paths were empty
                for idx_s, cand_rec in enumerate(summary_devices):
                    if idx_s in matched_summary_slots:
                        continue
                    slug_cand = re.sub(
                        r"[^a-z0-9]+",
                        "_",
                        f"{cand_rec.get('platform', '')}_{cand_rec.get('device_key', '')}".lower(),
                    ).strip("_")
                    if slug_cand and slug_cand == dev_dir.name.lower():
                        dev_rec = cand_rec
                        matched_summary_slots.add(idx_s)
                        break
            else:
                for idx_s, cand_rec in enumerate(summary_devices):
                    if cand_rec is dev_rec:
                        matched_summary_slots.add(idx_s)

            sess_detail_path = dev_dir / "session_detail.json"
            sess_detail: Dict[str, Any] = (
                json.loads(sess_detail_path.read_text(encoding="utf-8"))
                if sess_detail_path.is_file()
                else {}
            )
            raw_sess_status = str(
                (dev_rec or {}).get("session_status")
                or sess_detail.get("status")
                or (sess_detail.get("automation_session") or {}).get("status")
                or "unknown"
            ).lower()

            tcs = sess_detail.get("testcases")
            tc_passed: Optional[int] = None
            if isinstance(tcs, list):
                flat_tcs: List[Mapping[str, Any]] = []
                for item in tcs:
                    if isinstance(item, dict):
                        if isinstance(item.get("testcases"), list):
                            flat_tcs.extend(x for x in item["testcases"] if isinstance(x, dict))
                        else:
                            flat_tcs.append(item)
                if flat_tcs:
                    tc_passed = sum(
                        1 for tc in flat_tcs if str(tc.get("status", "")).lower() == "passed"
                    )

            scope = classify_session_execution_scope(suite_dir.name, summary, dev_rec)
            log_hints = _extract_device_log_launcher_hints(dev_dir)

            shots_dir = dev_dir / "screenshots"
            png_files = sorted(shots_dir.glob("*.png")) if shots_dir.is_dir() else []

            frames: List[Dict[str, Any]] = []
            for png_p in png_files:
                norm_p = str(png_p.resolve())
                is_ref = (norm_p in summary_unique_ref_paths) if summary_unique_ref_paths else True
                f_meta = dict(frame_meta_by_path.get(norm_p) or {})
                if dev_rec:
                    for k in ("foreground_package", "active_package", "bundle_id"):
                        if k in dev_rec and k not in f_meta:
                            f_meta[k] = dev_rec[k]
                f_meta["session_status"] = raw_sess_status
                f_meta["testcases_passed"] = tc_passed
                f_meta["frame_name"] = png_p.name
                cap = caption_by_stem.get(png_p.stem, "")
                f_audit = audit_png_file(
                    png_p,
                    caption=cap,
                    metadata=f_meta,
                    verify_crc=verify_crc,
                )
                f_audit["referenced_in_summary"] = is_ref
                frames.append(f_audit)
                _record_frame_counters(f_audit, is_ref)

            ref_frames = [f for f in frames if f["referenced_in_summary"]]
            healthy_ref = sum(1 for f in ref_frames if f["non_blank_healthy"])
            healthy_all = sum(1 for f in frames if f["non_blank_healthy"])
            claimed_healthy = (dev_rec or {}).get("healthy_frames_count")

            expected_ref_count = len((dev_rec or {}).get("screenshot_paths") or [])
            session_entry = {
                "device_dir": dev_dir.name,
                "slot_id": (dev_rec or {}).get("slot_id"),
                "device_key": (dev_rec or {}).get("device_key") or dev_dir.name,
                "platform": (dev_rec or {}).get("platform")
                or ("ios" if dev_dir.name.startswith("ios_") else "android"),
                "session_id": (dev_rec or {}).get("session_id") or sess_detail.get("hashed_id"),
                "session_status": raw_sess_status,
                "listed_in_summary": dev_rec is not None,
                "session_bucket": scope["session_bucket"],
                "execution_evidence": scope["execution_evidence"],
                "screenshots_on_disk": len(frames),
                "screenshots_healthy_on_disk": healthy_all,
                "screenshots_referenced": len(ref_frames),
                "screenshots_healthy_referenced": healthy_ref,
                "summary_claimed_healthy_frames": claimed_healthy,
                "log_hints": log_hints,
                "visual_integrity_passed": (
                    raw_sess_status == "passed"
                    and dev_rec is not None
                    and (
                        (len(ref_frames) > 0 and healthy_ref == len(ref_frames))
                        or (expected_ref_count == 0 and len(frames) == 0)
                    )
                ),
            }

            if (
                raw_sess_status != "passed"
                or dev_rec is None
                or (expected_ref_count > 0 and len(frames) == 0)
            ):
                failed_or_incomplete_sessions.append(session_entry)
            if scope["is_live_inference"]:
                live_inference_sessions.append(session_entry)
            else:
                ui_fixture_sessions.append(session_entry)

            device_audits.append(
                {
                    **session_entry,
                    "frames": frames,
                }
            )

        # Also classify any summary.json sessions that had no screenshots directory (e.g. benchmark-only runs)
        for idx_s, cand_rec in enumerate(summary_devices):
            if idx_s in matched_summary_slots:
                continue
            scope = classify_session_execution_scope(suite_dir.name, summary, cand_rec)
            st = str(cand_rec.get("session_status") or cand_rec.get("status") or "passed").lower()
            session_entry = {
                "device_dir": None,
                "slot_id": cand_rec.get("slot_id"),
                "device_key": cand_rec.get("device_key"),
                "platform": cand_rec.get("platform"),
                "session_id": cand_rec.get("session_id"),
                "session_status": st,
                "listed_in_summary": True,
                "session_bucket": scope["session_bucket"],
                "execution_evidence": scope["execution_evidence"],
                "screenshots_on_disk": 0,
                "screenshots_healthy_on_disk": 0,
                "screenshots_referenced": 0,
                "screenshots_healthy_referenced": 0,
                "summary_claimed_healthy_frames": cand_rec.get("healthy_frames_count"),
                "log_hints": [],
                "visual_integrity_passed": st == "passed" and scope["is_live_inference"],
            }
            if st != "passed":
                failed_or_incomplete_sessions.append(session_entry)
            if scope["is_live_inference"]:
                live_inference_sessions.append(session_entry)
            else:
                ui_fixture_sessions.append(session_entry)
    else:
        # Flat or nested screenshot folder without device session subdirectories
        png_files = sorted(
            p
            for p in suite_dir.rglob("*.png")
            if "video_frames" not in p.parts and not _is_composite_root_png(p, suite_dir)
        )
        frames = []
        for png_p in png_files:
            norm_p = str(png_p.resolve())
            is_ref = (norm_p in summary_unique_ref_paths) if summary_unique_ref_paths else True
            f_audit = audit_png_file(
                png_p,
                caption=caption_by_stem.get(png_p.stem, ""),
                metadata=frame_meta_by_path.get(norm_p),
                verify_crc=verify_crc,
            )
            f_audit["referenced_in_summary"] = is_ref
            frames.append(f_audit)
            _record_frame_counters(f_audit, is_ref)
        if frames or summary_devices:
            scope = classify_session_execution_scope(suite_dir.name, summary, None)
            entry = {
                "device_dir": suite_dir.name,
                "slot_id": "flat_directory",
                "device_key": suite_dir.name,
                "platform": "mixed",
                "session_id": None,
                "session_status": "audited",
                "listed_in_summary": bool(summary),
                "session_bucket": scope["session_bucket"],
                "execution_evidence": scope["execution_evidence"],
                "screenshots_on_disk": len(frames),
                "screenshots_healthy_on_disk": sum(1 for f in frames if f["non_blank_healthy"]),
                "screenshots_referenced": len(frames),
                "screenshots_healthy_referenced": sum(1 for f in frames if f["non_blank_healthy"]),
                "summary_claimed_healthy_frames": None,
                "log_hints": [],
                "visual_integrity_passed": all(f["non_blank_healthy"] for f in frames),
            }
            if scope["is_live_inference"]:
                live_inference_sessions.append(entry)
            else:
                ui_fixture_sessions.append(entry)
            device_audits.append({**entry, "frames": frames})

    composite_sheets = sorted(
        str(p) for p in suite_dir.glob("*.png") if _is_composite_root_png(p, suite_dir)
    )
    summary_claimed_total = summary.get("total_screenshots_pulled")
    summary_claimed_healthy_sum = sum(
        int(d.get("healthy_frames_count") or 0)
        for d in summary_devices
        if isinstance(d.get("healthy_frames_count"), int)
    )
    duplicate_ref_count = max(0, len(summary_all_ref_list) - len(summary_unique_ref_paths))

    receipt_discrepancies: List[str] = []
    if not report_md_path.is_file() and summary_path.is_file():
        receipt_discrepancies.append("missing_report_md")
    if stale_prefix_remapped_count > 0:
        receipt_discrepancies.append(
            f"stale_path_prefix_in_summary_json:{stale_prefix_remapped_count}_remapped"
        )
    if duplicate_ref_count > 0:
        receipt_discrepancies.append(
            f"duplicate_summary_screenshot_paths:{duplicate_ref_count}_duplicates_"
            f"({len(summary_all_ref_list)}_entries_vs_{len(summary_unique_ref_paths)}_unique)"
        )
    if summary_claimed_healthy_sum > healthy_referenced_pngs:
        receipt_discrepancies.append(
            f"optimistic_healthy_frames_overclaim:claimed={summary_claimed_healthy_sum}_"
            f"vs_measured={healthy_referenced_pngs}"
        )
    if failed_or_incomplete_sessions:
        receipt_discrepancies.append(
            f"failed_or_unlisted_on_disk_sessions:{len(failed_or_incomplete_sessions)}"
        )

    return {
        "schema_version": SCHEMA_VERSION,
        "audited_at_utc": dt.datetime.now(dt.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
        "suite_dir": str(suite_dir),
        "suite_name": suite_dir.name,
        "summary_present": summary_path.is_file(),
        "report_md_present": report_md_path.is_file(),
        "upstream_schema_version": summary.get("schema_version"),
        "upstream_trust_state": summary.get("trust_state"),
        "session_scope_breakdown": {
            "ui_fixture_sessions_count": len(ui_fixture_sessions),
            "live_inference_sessions_count": len(live_inference_sessions),
            "failed_or_incomplete_sessions_count": len(failed_or_incomplete_sessions),
        },
        "ui_fixture_sessions": ui_fixture_sessions,
        "live_inference_sessions": live_inference_sessions,
        "failed_or_incomplete_sessions": failed_or_incomplete_sessions,
        "metrics": {
            "device_dirs_on_disk": len(device_subdirs),
            "summary_devices_listed": len(summary_devices),
            "summary_devices_claiming_pass": summary.get("devices_passing"),
            "summary_claimed_screenshots_pulled": summary_claimed_total,
            "summary_screenshot_path_entries": len(summary_all_ref_list),
            "summary_unique_referenced_screenshots": len(summary_unique_ref_paths),
            "duplicate_summary_screenshot_refs": duplicate_ref_count,
            "summary_claimed_healthy_frames": summary_claimed_healthy_sum
            if summary_devices
            else None,
            "measured_referenced_screenshots_total": total_referenced_pngs_found,
            "measured_referenced_screenshots_healthy": healthy_referenced_pngs,
            "measured_referenced_screenshots_failed": (
                total_referenced_pngs_found - healthy_referenced_pngs
            ),
            "measured_all_device_screenshots_total": total_device_pngs,
            "measured_all_device_screenshots_healthy": healthy_device_pngs,
            "measured_all_device_screenshots_failed": total_device_pngs - healthy_device_pngs,
            "orphan_unreferenced_screenshots_on_disk": orphan_pngs_count,
            "composite_contact_sheets_skipped": len(composite_sheets),
            "gate_failures_all_device_frames": gate_counts_all,
            "gate_failures_referenced_frames": gate_counts_referenced,
        },
        "receipt_discrepancies": receipt_discrepancies,
        "suite_visual_gate_passed": (
            total_device_pngs > 0
            and healthy_device_pngs == total_device_pngs
            and not failed_or_incomplete_sessions
        )
        if not live_inference_sessions
        else (not failed_or_incomplete_sessions and healthy_device_pngs == total_device_pngs),
        "devices": device_audits,
    }


def render_markdown_summary(audit_results: Sequence[Mapping[str, Any]]) -> str:
    """Render a concise Markdown visual-integrity summary table across audited suites."""
    lines: List[str] = [
        "# BrowserStack Pure-Stdlib Visual QA Integrity Audit",
        "",
        f"- **Schema Version:** `{SCHEMA_VERSION}`",
        "- **Gates Enforced:** `BLANK_OR_SOLID_FRAME` (`std_luma < 0.02`), "
        "`THEME_LUMA_POLARITY_MISMATCH` (`dark > 0.30` / `light < 0.22`), "
        "`FOREGROUND_PACKAGE_OR_LAUNCHER_ESCAPE`",
        "",
        "| Suite | Scope (`UI Fixture` / `Live Inference`) | Ref Healthy / Unique | All Disk Healthy / Total | Blank | Polarity | Launcher | Discrepancies |",
        "|---|---|---:|---:|---:|---:|---:|---|",
    ]
    for res in audit_results:
        m = res["metrics"]
        sb = res["session_scope_breakdown"]
        ga = m["gate_failures_all_device_frames"]
        disc = ", ".join(res["receipt_discrepancies"]) if res["receipt_discrepancies"] else "none"
        lines.append(
            f"| `{res['suite_name']}` | `{sb['ui_fixture_sessions_count']}` fixture / "
            f"`{sb['live_inference_sessions_count']}` live | "
            f"`{m['measured_referenced_screenshots_healthy']}/{m['measured_referenced_screenshots_total']}` | "
            f"`{m['measured_all_device_screenshots_healthy']}/{m['measured_all_device_screenshots_total']}` | "
            f"`{ga.get(GATE_BLANK_OR_SOLID, 0)}` | "
            f"`{ga.get(GATE_THEME_POLARITY, 0)}` | "
            f"`{ga.get(GATE_LAUNCHER_ESCAPE, 0)}` | {disc} |"
        )
    lines.append("")
    return "\n".join(lines)


def main(argv: Optional[Sequence[str]] = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "targets",
        nargs="+",
        type=pathlib.Path,
        help="One or more BrowserStack suite directories or PNG files to audit.",
    )
    parser.add_argument(
        "--all-suites",
        action="store_true",
        help="Treat target directory as a parent root and audit all `browserstack_*` subdirectories.",
    )
    parser.add_argument(
        "--json-out",
        type=pathlib.Path,
        default=None,
        help="Optional output path for full JSON audit receipt.",
    )
    parser.add_argument(
        "--markdown-out",
        type=pathlib.Path,
        default=None,
        help="Optional output path for Markdown summary table.",
    )
    parser.add_argument(
        "--compact",
        action="store_true",
        help="Omit per-frame arrays in stdout JSON summary for concise CLI output.",
    )
    parser.add_argument(
        "--strict",
        action="store_true",
        help="Exit non-zero (1) if any visual gate failure or failed session is detected.",
    )
    parser.add_argument(
        "--no-verify-crc",
        action="store_true",
        help="Skip PNG chunk CRC32 verification.",
    )
    args = parser.parse_args(argv)

    verify_crc = not args.no_verify_crc
    suite_dirs: List[pathlib.Path] = []
    single_pngs: List[pathlib.Path] = []

    for tgt in args.targets:
        if args.all_suites and tgt.is_dir():
            suite_dirs.extend(sorted(d for d in tgt.glob("browserstack_*") if d.is_dir()))
        elif tgt.is_dir():
            suite_dirs.append(tgt)
        elif tgt.is_file() and tgt.suffix.lower() == ".png":
            single_pngs.append(tgt)
        else:
            raise FileNotFoundError(f"Unsupported or missing audit target: {tgt}")

    suite_results = [
        audit_browserstack_suite_dir(sd, verify_crc=verify_crc) for sd in suite_dirs
    ]
    png_results = [audit_png_file(sp, verify_crc=verify_crc) for sp in single_pngs]

    total_ui_fixture = sum(
        r["session_scope_breakdown"]["ui_fixture_sessions_count"] for r in suite_results
    )
    total_live_inf = sum(
        r["session_scope_breakdown"]["live_inference_sessions_count"] for r in suite_results
    )

    payload: Dict[str, Any] = {
        "schema_version": SCHEMA_VERSION,
        "suites_audited": len(suite_results),
        "single_pngs_audited": len(png_results),
        "ui_fixture_sessions_total": total_ui_fixture,
        "live_inference_sessions_total": total_live_inf,
        "suites": suite_results,
        "pngs": png_results,
    }

    if args.json_out is not None:
        args.json_out.parent.mkdir(parents=True, exist_ok=True)
        args.json_out.write_text(json.dumps(payload, indent=2) + "\n", encoding="utf-8")

    if args.markdown_out is not None and suite_results:
        args.markdown_out.parent.mkdir(parents=True, exist_ok=True)
        args.markdown_out.write_text(
            render_markdown_summary(suite_results), encoding="utf-8"
        )

    out_payload = payload
    if args.compact:
        compact_suites = []
        for sr in suite_results:
            cp = dict(sr)
            cp["devices"] = [
                {k: v for k, v in dev.items() if k != "frames"} for dev in sr["devices"]
            ]
            compact_suites.append(cp)
        out_payload = {
            **payload,
            "suites": compact_suites,
        }

    sys.stdout.write(json.dumps(out_payload, indent=2) + "\n")

    if args.strict:
        any_suite_fail = any(not r["suite_visual_gate_passed"] for r in suite_results)
        any_png_fail = any(not p["non_blank_healthy"] for p in png_results)
        if any_suite_fail or any_png_fail:
            return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
