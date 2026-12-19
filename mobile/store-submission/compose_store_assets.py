#!/usr/bin/env python3
"""
Selfware Store Asset Composer v0.9.22 (Apple App Store & Google Play).

Aligned with Selfware Mobile Substrate v0.9.22:
  - 28 pre-compiled native UiNodeKind widgets (including Grid, SuggestionChips,
    KanbanBoard, and FlashcardDeck)
  - 10 strictly local SWL actions (including InvokePeripheral)

Frames raw iOS Simulator / Android Emulator / physical device screenshots into
store-compliant, opaque RGB (zero-alpha) PNG marketing assets at exact store
resolutions, plus renders the standalone 1024x500 Google Play Feature Graphic:

  - ios_6_9         : 1320 x 2868  (Apple App Store 6.9" iPhone Display)
  - ios_6_7         : 1290 x 2796  (Apple App Store 6.7" iPhone Display)
  - android_phone   : 1080 x 1920  (Google Play Phone Screenshot)
  - android_feature : 1024 x 500   (Google Play Feature Graphic)
  - ios_ipad_13     : 2064 x 2752  (Optional Apple App Store 13" iPad Display)

Uses Pillow (PIL) when installed for crisp Architectural Light + Dark typography,
rounded device bezels, and anti-aliased vector emblems. Falls back gracefully to
macOS `sips` (for screenshot resize/pad) or a pure-Python stdlib PNG writer so
the script remains dependency-tolerant in minimal CI containers.

Examples:
  # Compose all targets from a single raw screenshot
  python3 compose_store_assets.py \
    --input /path/to/ios_simulator_phi.png \
    --output-dir /tmp/selfware-store-assets \
    --badge "0 B CLOUD EGRESS · ON-DEVICE" \
    --headline "Speak to Become Any App" \
    --subheadline "28 native widgets · AES-256 local vault · Instant rollback"

  # Batch-compose from a JSON slide manifest
  python3 compose_store_assets.py --manifest slides.json --output-dir ./out

  # Render only the 1024x500 Google Play Feature Graphic
  python3 compose_store_assets.py --feature-only --output-dir ./out

  # Run a zero-input smoke demo verifying all output dimensions & RGB headers
  python3 compose_store_assets.py --demo --output-dir /tmp/selfware-demo-assets
"""

from __future__ import annotations

import argparse
import json
import math
import shutil
import struct
import subprocess
import sys
import zlib
from dataclasses import dataclass
from pathlib import Path
from typing import Dict, List, Optional, Sequence, Tuple

try:
    from PIL import Image, ImageDraw, ImageFont

    HAS_PIL = True
except ImportError:
    HAS_PIL = False

RELEASE_VERSION = "0.9.22"
NATIVE_WIDGET_COUNT = 28
LOCAL_SWL_ACTION_COUNT = 10

# Architectural Light + Dark ("Less Phi") + Cool Steel-Cobalt + Emerald palette
# Mirrors mobile/ios/.../SelfwareTheme.swift & mobile/android/.../SelfwareTheme.kt
THEME_DARK: Dict[str, Tuple[int, int, int]] = {
    "canvas": (10, 12, 15),             # #0A0C0F Studio Carbon
    "panel": (17, 20, 24),              # #111418
    "panel_alt": (22, 27, 34),          # #161B22
    "hairline": (31, 36, 44),           # #1F242C
    "text_primary": (240, 244, 248),    # #F0F4F8
    "text_secondary": (159, 176, 192),  # #9FB0C0
    "text_muted": (125, 142, 159),      # #7D8E9F
    "accent": (96, 165, 250),           # #60A5FA Cool Steel-Cobalt Dark
    "accent_alt": (59, 130, 246),       # #3B82F6 Cool Steel-Cobalt
    "verified": (52, 211, 153),         # #34D399 Emerald Dark
    "info": (96, 165, 250),             # #60A5FA
    "orb_bars": (241, 245, 249),        # #F1F5F9 Chalk acoustic bars
    "bezel_fill": (17, 20, 24),         # #111418
    "bezel_outline": (35, 42, 52),      # #232A34
}

THEME_LIGHT: Dict[str, Tuple[int, int, int]] = {
    "canvas": (248, 249, 250),          # #F8F9FA Crisp Paper
    "panel": (255, 255, 255),           # #FFFFFF
    "panel_alt": (241, 245, 249),       # #F1F5F9
    "hairline": (226, 232, 240),        # #E2E8F0
    "text_primary": (15, 23, 42),       # #0F172A
    "text_secondary": (71, 85, 105),    # #475569
    "text_muted": (82, 96, 113),        # #526071
    "accent": (37, 99, 235),            # #2563EB Cool Steel-Cobalt Light
    "accent_alt": (59, 130, 246),       # #3B82F6
    "verified": (5, 150, 105),          # #059669 Emerald Light
    "info": (37, 99, 235),              # #2563EB
    "orb_bars": (241, 245, 249),        # #F1F5F9
    "bezel_fill": (20, 24, 31),         # #14181F Anodized slate frame on Crisp Paper
    "bezel_outline": (203, 213, 225),   # #CBD5E1
}

# Default module-level palette (Architectural Dark)
PALETTE: Dict[str, Tuple[int, int, int]] = dict(THEME_DARK)
THEMES: Dict[str, Dict[str, Tuple[int, int, int]]] = {
    "dark": THEME_DARK,
    "light": THEME_LIGHT,
}


def get_theme_palette(theme: str) -> Dict[str, Tuple[int, int, int]]:
    return THEMES.get(theme.strip().lower(), THEME_DARK)


@dataclass(frozen=True)
class TargetSpec:
    key: str
    width: int
    height: int
    label: str
    is_feature_graphic: bool = False


TARGETS: Dict[str, TargetSpec] = {
    "ios_6_9": TargetSpec("ios_6_9", 1320, 2868, 'App Store 6.9" iPhone'),
    "ios_6_7": TargetSpec("ios_6_7", 1290, 2796, 'App Store 6.7" iPhone'),
    "android_phone": TargetSpec("android_phone", 1080, 1920, "Google Play Phone"),
    "android_feature": TargetSpec(
        "android_feature", 1024, 500, "Google Play Feature Graphic", is_feature_graphic=True
    ),
    "ios_ipad_13": TargetSpec("ios_ipad_13", 2064, 2752, 'App Store 13" iPad'),
}

DEFAULT_TARGET_KEYS = ("ios_6_9", "ios_6_7", "android_phone", "android_feature")


@dataclass(frozen=True)
class SlideSpec:
    slug: str
    input_path: Optional[Path]
    badge: str
    headline: str
    subheadline: str
    accent_hex: str = "#60A5FA"
    badge_color_hex: str = "#34D399"
    theme: str = "dark"


DEFAULT_SLIDES: Tuple[SlideSpec, ...] = (
    SlideSpec(
        slug="01_voice_morph",
        input_path=None,
        badge="100% ON-DEVICE VOICE MORPH",
        headline="Speak to Become Any App",
        subheadline="Fullscreen substrate with Floating Phi Orb & 6-action Radial Ring.",
        accent_hex="#60A5FA",
        badge_color_hex="#60A5FA",
        theme="dark",
    ),
    SlideSpec(
        slug="02_native_widgets",
        input_path=None,
        badge="RESPONSIVE GRID · 28 WIDGETS",
        headline="Real Native UI. Zero WebViews.",
        subheadline="Adaptive grids, Kanban boards, flashcard decks, charts, and chips.",
        accent_hex="#2563EB",
        badge_color_hex="#2563EB",
        theme="light",
    ),
    SlideSpec(
        slug="03_privacy_ledger",
        input_path=None,
        badge="AIR-GAP VERIFIED · 0 B CLOUD",
        headline="Privacy You Can Audit Live",
        subheadline="Air-Gap Hard Lock, AES-256-GCM hardware vault, and 0 B cloud egress.",
        accent_hex="#059669",
        badge_color_hex="#059669",
        theme="light",
    ),
    SlideSpec(
        slug="04_model_manager",
        input_path=None,
        badge="SHA-256 PINNED GGUF WEIGHTS",
        headline="Optional Local AI, Your Rules",
        subheadline="FunctionGemma 270M + LFM3-1.7B GSQ-RCO with 4-bit RotatedQ4_0 KV.",
        accent_hex="#60A5FA",
        badge_color_hex="#34D399",
        theme="dark",
    ),
    SlideSpec(
        slug="05_instant_rollback",
        input_path=None,
        badge="ATOMIC ENCRYPTED SNAPSHOTS",
        headline="Iterate Freely. Undo in One Tap.",
        subheadline="Every layout morph saves an encrypted snapshot for instant rollback.",
        accent_hex="#2563EB",
        badge_color_hex="#059669",
        theme="light",
    ),
)


def parse_hex_rgb(value: str, fallback: Tuple[int, int, int]) -> Tuple[int, int, int]:
    text = value.strip().lstrip("#")
    if len(text) == 6:
        try:
            return (int(text[0:2], 16), int(text[2:4], 16), int(text[4:6], 16))
        except ValueError:
            pass
    return fallback


def blend_rgb(
    base: Tuple[int, int, int],
    over: Tuple[int, int, int],
    alpha: float,
) -> Tuple[int, int, int]:
    a = max(0.0, min(1.0, alpha))
    inv = 1.0 - a
    return (
        int(round(base[0] * inv + over[0] * a)),
        int(round(base[1] * inv + over[1] * a)),
        int(round(base[2] * inv + over[2] * a)),
    )


def inspect_png_header(path: Path) -> Tuple[int, int, int]:
    """Read (width, height, color_type) directly from PNG IHDR without Pillow."""
    raw = path.read_bytes()
    if len(raw) < 29 or raw[:8] != b"\x89PNG\r\n\x1a\n":
        raise ValueError(f"{path} is not a valid PNG file")
    chunk_type = raw[12:16]
    if chunk_type != b"IHDR":
        raise ValueError(f"{path} missing leading IHDR chunk")
    width, height, _bit_depth, color_type = struct.unpack(">IIBB", raw[16:26])
    return width, height, color_type


# ---------------------------------------------------------------------------
# Pure-Python stdlib PNG writer (zero-dependency fallback)
# ---------------------------------------------------------------------------


def _png_chunk(tag: bytes, data: bytes) -> bytes:
    crc = zlib.crc32(tag + data) & 0xFFFFFFFF
    return struct.pack(">I", len(data)) + tag + data + struct.pack(">I", crc)


def write_stdlib_rgb_png(
    output_path: Path,
    width: int,
    height: int,
    accent: Tuple[int, int, int],
    theme: str = "dark",
) -> None:
    """Write a valid opaque RGB (color_type=2) Architectural Light/Dark + accent gradient PNG using stdlib only."""
    pal = get_theme_palette(theme)
    bg = pal["canvas"]
    panel = pal["panel"]
    rows = bytearray()
    band_y0 = int(height * 0.14)
    band_y1 = int(height * 0.146)
    frame_x0 = int(width * 0.12)
    frame_x1 = int(width * 0.88)
    frame_y0 = int(height * 0.24)
    frame_y1 = int(height * 0.92)

    for y in range(height):
        rows.append(0)  # filter type 0 (None)
        if band_y0 <= y < band_y1:
            row = bytes(accent) * width
        elif frame_y0 <= y < frame_y1:
            left = bytes(bg) * frame_x0
            mid = bytes(panel) * (frame_x1 - frame_x0)
            right = bytes(bg) * (width - frame_x1)
            row = left + mid + right
        else:
            t = y / max(1, height - 1)
            c = blend_rgb(panel, bg, min(1.0, t * 1.4))
            row = bytes(c) * width
        rows.extend(row)

    ihdr = struct.pack(">IIBBBBB", width, height, 8, 2, 0, 0, 0)
    compressed = zlib.compress(bytes(rows), level=6)
    payload = (
        b"\x89PNG\r\n\x1a\n"
        + _png_chunk(b"IHDR", ihdr)
        + _png_chunk(b"IDAT", compressed)
        + _png_chunk(b"IEND", b"")
    )
    output_path.parent.mkdir(parents=True, exist_ok=True)
    output_path.write_bytes(payload)


def compose_with_sips_fallback(
    input_path: Optional[Path],
    output_path: Path,
    spec: TargetSpec,
    accent: Tuple[int, int, int],
    theme: str = "dark",
) -> None:
    """Fallback composer when Pillow is absent: uses macOS `sips` if present, else stdlib PNG."""
    if input_path is not None:
        if not input_path.is_file():
            raise FileNotFoundError(f"input screenshot not found: {input_path}")
        inspect_png_header(input_path)
    output_path.parent.mkdir(parents=True, exist_ok=True)
    pal = get_theme_palette(theme)
    pad_r, pad_g, pad_b = pal["canvas"]
    pad_hex = f"{pad_r:02X}{pad_g:02X}{pad_b:02X}"
    sips_bin = shutil.which("sips")
    if sips_bin and input_path and input_path.is_file() and not spec.is_feature_graphic:
        tmp_scaled = output_path.with_suffix(".sips_tmp.png")
        try:
            max_side = min(int(spec.width * 0.86), int(spec.height * 0.72))
            subprocess.run(
                [sips_bin, "-s", "format", "png", "-Z", str(max_side), str(input_path), "--out", str(tmp_scaled)],
                check=True,
                stdout=subprocess.DEVNULL,
                stderr=subprocess.DEVNULL,
            )
            subprocess.run(
                [
                    sips_bin,
                    "-s",
                    "format",
                    "png",
                    "-p",
                    str(spec.height),
                    str(spec.width),
                    "--padColor",
                    pad_hex,
                    str(tmp_scaled),
                    "--out",
                    str(output_path),
                ],
                check=True,
                stdout=subprocess.DEVNULL,
                stderr=subprocess.DEVNULL,
            )
            return
        finally:
            if tmp_scaled.exists():
                tmp_scaled.unlink()
    write_stdlib_rgb_png(output_path, spec.width, spec.height, accent, theme=theme)


# ---------------------------------------------------------------------------
# High-craft Pillow composer
# ---------------------------------------------------------------------------


def _find_font(size: int, bold: bool = False, mono: bool = False) -> "ImageFont.FreeTypeFont | ImageFont.ImageFont":
    if mono:
        candidates = [
            "/System/Library/Fonts/SFNSMono.ttf",
            "/System/Library/Fonts/Menlo.ttc",
            "/Library/Fonts/SF-Mono-Semibold.otf",
            "/usr/share/fonts/truetype/dejavu/DejaVuSansMono-Bold.ttf",
            "/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf",
        ]
    elif bold:
        candidates = [
            "/System/Library/Fonts/SFNS.ttf",
            "/System/Library/Fonts/Supplemental/Arial Bold.ttf",
            "/System/Library/Fonts/HelveticaNeue.ttc",
            "/System/Library/Fonts/Helvetica.ttc",
            "/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf",
        ]
    else:
        candidates = [
            "/System/Library/Fonts/SFNS.ttf",
            "/System/Library/Fonts/HelveticaNeue.ttc",
            "/System/Library/Fonts/Supplemental/Arial.ttf",
            "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
        ]
    for path in candidates:
        if Path(path).is_file():
            try:
                return ImageFont.truetype(path, size=size)
            except OSError:
                continue
    return ImageFont.load_default()


def _wrap_text(
    draw: "ImageDraw.ImageDraw",
    text: str,
    font: "ImageFont.FreeTypeFont | ImageFont.ImageFont",
    max_width: int,
) -> List[str]:
    words = text.split()
    if not words:
        return []
    lines: List[str] = []
    current = words[0]
    for word in words[1:]:
        candidate = f"{current} {word}"
        bbox = draw.textbbox((0, 0), candidate, font=font)
        if (bbox[2] - bbox[0]) <= max_width:
            current = candidate
        else:
            lines.append(current)
            current = word
    lines.append(current)
    return lines


def _draw_background(
    width: int,
    height: int,
    accent: Tuple[int, int, int],
    pal: Optional[Dict[str, Tuple[int, int, int]]] = None,
    is_light: bool = False,
) -> "Image.Image":
    p = pal or PALETTE
    img = Image.new("RGB", (width, height), p["canvas"])
    draw = ImageDraw.Draw(img)

    # Subtle architectural gradient
    top_tint = blend_rgb(p["canvas"], p["panel"] if is_light else p["panel_alt"], 0.72)
    bottom_tint = blend_rgb(p["canvas"], p["panel_alt"], 0.45 if is_light else 0.0)
    for y in range(height):
        t = min(1.0, y / max(1, height * 0.65))
        c = blend_rgb(top_tint, bottom_tint, t)
        draw.line([(0, y), (width, y)], fill=c)

    # Soft concentric Steel-Cobalt / accent halo behind top banner
    cx = width // 2
    cy = int(height * 0.22)
    max_r = int(min(width, height) * 0.62)
    for step in range(18, 0, -1):
        r = int(max_r * (step / 18.0))
        alpha = (0.008 if is_light else 0.012) * ((19 - step) / 18.0)
        glow = blend_rgb(p["canvas"], accent, alpha * 4.5)
        draw.ellipse([cx - r, cy - r, cx + r, cy + r], outline=glow, width=max(2, max_r // 36))

    return img


def _draw_obsidian_background(
    width: int,
    height: int,
    accent: Tuple[int, int, int],
) -> "Image.Image":
    return _draw_background(width, height, accent, THEME_DARK, is_light=False)


def _draw_selfware_orb_emblem(
    draw: "ImageDraw.ImageDraw",
    cx: int,
    cy: int,
    radius: int,
    accent: Tuple[int, int, int],
    pal: Optional[Dict[str, Tuple[int, int, int]]] = None,
) -> None:
    """Draw the geometric Selfware Voice Morph Orb matching Android ic_launcher.xml."""
    p = pal or PALETTE
    plate_r = int(radius * 1.32)
    plate_box = [cx - plate_r, cy - plate_r, cx + plate_r, cy + plate_r]
    draw.rounded_rectangle(
        plate_box,
        radius=int(plate_r * 0.36),
        fill=p["panel"],
        outline=p["hairline"],
        width=max(2, radius // 20),
    )

    outer_r = int(radius * 0.96)
    draw.ellipse(
        [cx - outer_r, cy - outer_r, cx + outer_r, cy + outer_r],
        outline=p["hairline"],
        width=max(2, radius // 22),
    )

    orb_r = int(radius * 0.72)
    draw.ellipse(
        [cx - orb_r, cy - orb_r, cx + orb_r, cy + orb_r],
        outline=accent,
        width=max(4, radius // 10),
    )

    # Chalk acoustic voice-morph bars (#F1F5F9 on dark, primary ink on light)
    bar_fill = p["text_primary"] if p["canvas"][0] > 128 else p["orb_bars"]
    bar_w = max(5, radius // 9)
    offsets = [(-0.30, 0.22), (0.0, 0.42), (0.30, 0.22)]
    for x_frac, h_frac in offsets:
        bx = int(cx + radius * x_frac)
        bh = int(radius * h_frac)
        draw.rounded_rectangle(
            [bx - bar_w // 2, cy - bh, bx + bar_w // 2, cy + bh],
            radius=bar_w // 2,
            fill=bar_fill,
        )


def _create_synthetic_demo_screen(slide: SlideSpec, width: int = 1170, height: int = 2532) -> "Image.Image":
    """Generate a clean synthetic Selfware architectural device mockup for --demo testing."""
    pal = get_theme_palette(slide.theme)
    accent = parse_hex_rgb(slide.accent_hex, pal["accent"])
    badge_rgb = parse_hex_rgb(slide.badge_color_hex, pal["verified"])
    img = Image.new("RGB", (width, height), pal["canvas"])
    draw = ImageDraw.Draw(img)

    font_title = _find_font(52, bold=True)
    font_sub = _find_font(34, bold=False)
    font_mono = _find_font(28, mono=True)
    font_kpi = _find_font(74, bold=True)

    pad = 64
    # Status bar mock
    draw.text((pad, 52), "9:41", fill=pal["text_primary"], font=font_sub)
    draw.text((width - 280, 52), "AIR-GAP ON", fill=pal["verified"], font=font_mono)

    # Header card
    y = 148
    draw.rounded_rectangle(
        [pad, y, width - pad, y + 260],
        radius=36,
        fill=pal["panel"],
        outline=blend_rgb(pal["hairline"], accent, 0.45),
        width=3,
    )
    draw.text((pad + 42, y + 36), slide.badge, fill=badge_rgb, font=font_mono)
    draw.text((pad + 42, y + 92), slide.headline[:28], fill=pal["text_primary"], font=font_title)
    draw.text((pad + 42, y + 174), "AES-256-GCM Vault · 0 B Cloud Egress", fill=pal["text_secondary"], font=font_sub)

    # Two KPI cards
    y += 304
    card_w = (width - pad * 2 - 32) // 2
    for idx, (lbl, val, color) in enumerate(
        [("CLOUD BYTES", "0 B", pal["verified"]), ("WIDGETS", "28", accent)]
    ):
        x0 = pad + idx * (card_w + 32)
        draw.rounded_rectangle(
            [x0, y, x0 + card_w, y + 220],
            radius=30,
            fill=pal["panel"],
            outline=pal["hairline"],
            width=2,
        )
        draw.text((x0 + 36, y + 32), lbl, fill=pal["text_muted"], font=font_mono)
        draw.text((x0 + 36, y + 92), val, fill=color, font=font_kpi)

    # Native chart card
    y += 264
    chart_h = 560
    draw.rounded_rectangle(
        [pad, y, width - pad, y + chart_h],
        radius=36,
        fill=pal["panel"],
        outline=pal["hairline"],
        width=2,
    )
    draw.text((pad + 40, y + 36), "NATIVE 120 HZ TELEMETRY", fill=pal["text_muted"], font=font_mono)
    bars = [0.35, 0.52, 0.44, 0.72, 0.65, 0.88, 0.79, 0.94]
    bx_start = pad + 56
    bw = (width - pad * 2 - 112 - 24 * (len(bars) - 1)) // len(bars)
    for i, frac in enumerate(bars):
        bx = bx_start + i * (bw + 24)
        bh = int(340 * frac)
        by = y + chart_h - 60 - bh
        bar_col = accent if i >= len(bars) - 2 else blend_rgb(pal["panel_alt"], accent, 0.55)
        draw.rounded_rectangle([bx, by, bx + bw, y + chart_h - 60], radius=16, fill=bar_col)

    # Bottom Floating Phi Orb
    _draw_selfware_orb_emblem(draw, width // 2, height - 340, 120, accent, pal=pal)
    draw.text(
        (width // 2 - 220, height - 150),
        "Tap Phi Orb to Morph",
        fill=pal["text_secondary"],
        font=font_sub,
    )
    return img


def compose_screenshot_pil(
    slide: SlideSpec,
    spec: TargetSpec,
    output_path: Path,
    demo_mode: bool = False,
) -> None:
    is_light = slide.theme.strip().lower() == "light"
    pal = get_theme_palette(slide.theme)
    accent = parse_hex_rgb(slide.accent_hex, pal["accent"])
    badge_rgb = parse_hex_rgb(slide.badge_color_hex, pal["verified"])
    canvas = _draw_background(spec.width, spec.height, accent, pal=pal, is_light=is_light)
    draw = ImageDraw.Draw(canvas)

    scale = min(spec.width / 1080.0, spec.height / 1920.0)
    margin_x = int(72 * scale)
    top_y = int(spec.height * 0.044)

    # 1. Honest status badge pill
    font_badge = _find_font(max(20, int(23 * scale)), mono=True)
    badge_text = slide.badge.upper()
    b_box = draw.textbbox((0, 0), badge_text, font=font_badge)
    b_tw = b_box[2] - b_box[0]
    b_th = b_box[3] - b_box[1]
    bw = b_tw + int(48 * scale)
    bh = b_th + int(24 * scale)
    bx0 = (spec.width - bw) // 2
    pill_fill = blend_rgb(pal["panel"], badge_rgb, 0.10 if is_light else 0.14)
    pill_border = blend_rgb(pal["panel"], badge_rgb, 0.45 if is_light else 0.55)
    draw.rounded_rectangle(
        [bx0, top_y, bx0 + bw, top_y + bh],
        radius=bh // 2,
        fill=pill_fill,
        outline=pill_border,
        width=max(2, int(2 * scale)),
    )
    draw.text(
        (bx0 + (bw - b_tw) // 2 - b_box[0], top_y + (bh - b_th) // 2 - b_box[1]),
        badge_text,
        fill=badge_rgb,
        font=font_badge,
    )

    # 2. Headline + Subheadline
    cursor_y = top_y + bh + int(30 * scale)
    font_head = _find_font(max(42, int(64 * scale)), bold=True)
    head_lines = _wrap_text(draw, slide.headline, font_head, spec.width - margin_x * 2)
    for line in head_lines[:2]:
        lb = draw.textbbox((0, 0), line, font=font_head)
        lw = lb[2] - lb[0]
        lh = lb[3] - lb[1]
        draw.text(((spec.width - lw) // 2 - lb[0], cursor_y - lb[1]), line, fill=pal["text_primary"], font=font_head)
        cursor_y += lh + int(16 * scale)

    cursor_y += int(8 * scale)
    font_sub = _find_font(max(24, int(31 * scale)), bold=False)
    sub_lines = _wrap_text(draw, slide.subheadline, font_sub, spec.width - margin_x * 2)
    for line in sub_lines[:2]:
        lb = draw.textbbox((0, 0), line, font=font_sub)
        lw = lb[2] - lb[0]
        lh = lb[3] - lb[1]
        draw.text(((spec.width - lw) // 2 - lb[0], cursor_y - lb[1]), line, fill=pal["text_secondary"], font=font_sub)
        cursor_y += lh + int(12 * scale)

    # 3. Load or synthesize raw device screenshot
    if slide.input_path and slide.input_path.is_file():
        src_img = Image.open(slide.input_path).convert("RGB")
    elif demo_mode:
        src_img = _create_synthetic_demo_screen(slide)
    else:
        raise FileNotFoundError(
            f"Missing raw screenshot for slide '{slide.slug}'. Pass --input or run with --demo."
        )

    # 4. Fit screenshot cleanly inside a rounded device bezel preserving aspect ratio
    frame_top = cursor_y + int(36 * scale)
    frame_bottom = spec.height - int(52 * scale)
    avail_h = max(200, frame_bottom - frame_top)
    avail_w = spec.width - int(margin_x * 1.8)

    bezel_pad = int(18 * scale)
    inner_max_w = avail_w - bezel_pad * 2
    inner_max_h = avail_h - bezel_pad * 2

    src_ratio = src_img.width / max(1, src_img.height)
    fit_w = inner_max_w
    fit_h = int(round(fit_w / src_ratio))
    if fit_h > inner_max_h:
        fit_h = inner_max_h
        fit_w = int(round(fit_h * src_ratio))

    resized = src_img.resize((fit_w, fit_h), Image.Resampling.LANCZOS)

    screen_x0 = (spec.width - fit_w) // 2
    screen_y0 = frame_top + (avail_h - fit_h) // 2
    bezel_box = [
        screen_x0 - bezel_pad,
        screen_y0 - bezel_pad,
        screen_x0 + fit_w + bezel_pad,
        screen_y0 + fit_h + bezel_pad,
    ]
    outer_radius = int(50 * scale)
    inner_radius = int(36 * scale)

    # Subtle outer accent halo border + hardware bezel body
    draw.rounded_rectangle(
        [bezel_box[0] - 3, bezel_box[1] - 3, bezel_box[2] + 3, bezel_box[3] + 3],
        radius=outer_radius + 3,
        outline=blend_rgb(pal["hairline"], accent, 0.32),
        width=max(2, int(2 * scale)),
    )
    draw.rounded_rectangle(
        bezel_box,
        radius=outer_radius,
        fill=pal["bezel_fill"],
        outline=pal["bezel_outline"],
        width=max(3, int(3 * scale)),
    )

    # Rounded mask for screenshot corners
    mask = Image.new("L", (fit_w, fit_h), 0)
    mask_draw = ImageDraw.Draw(mask)
    mask_draw.rounded_rectangle([0, 0, fit_w, fit_h], radius=inner_radius, fill=255)
    canvas.paste(resized, (screen_x0, screen_y0), mask)

    # Ensure strictly opaque RGB output (Apple App Store rejects alpha channels)
    output_path.parent.mkdir(parents=True, exist_ok=True)
    canvas.convert("RGB").save(output_path, format="PNG", optimize=True)


def compose_feature_graphic_pil(
    output_path: Path,
    accent_hex: str = "#60A5FA",
    theme: str = "dark",
) -> None:
    """Render the exact 1024x500 opaque RGB Google Play Feature Graphic."""
    width, height = 1024, 500
    is_light = theme.strip().lower() == "light"
    pal = get_theme_palette(theme)
    accent = parse_hex_rgb(accent_hex, pal["accent"])
    canvas = _draw_background(width, height, accent, pal=pal, is_light=is_light)
    draw = ImageDraw.Draw(canvas)

    # Crisp subtle frame border
    draw.rectangle([16, 16, width - 17, height - 17], outline=pal["hairline"], width=2)

    # Left geometric Selfware Orb emblem
    _draw_selfware_orb_emblem(draw, cx=198, cy=250, radius=104, accent=accent, pal=pal)

    # Right typography stack
    tx = 374
    font_kicker = _find_font(19, mono=True)
    font_title = _find_font(68, bold=True)
    font_sub = _find_font(28, bold=False)
    font_pill = _find_font(16, mono=True)

    draw.text((tx, 96), "SOVEREIGN MOBILE SUBSTRATE", fill=accent, font=font_kicker)
    draw.text((tx, 130), "Selfware", fill=pal["text_primary"], font=font_title)
    draw.text(
        (tx, 214),
        "Speak to build private on-device micro-apps.",
        fill=pal["text_secondary"],
        font=font_sub,
    )
    draw.text(
        (tx, 252),
        "Fullscreen Phi Orb · Adaptive Grid · Instant rollback.",
        fill=pal["text_muted"],
        font=font_sub,
    )

    # Three honest telemetry pills
    pills = [
        ("28 NATIVE WIDGETS", pal["accent"]),
        ("AES-256 VAULT", pal["accent_alt"]),
        ("0 B CLOUD EGRESS", pal["verified"]),
    ]
    px = tx
    py = 334
    for label, col in pills:
        bb = draw.textbbox((0, 0), label, font=font_pill)
        tw = bb[2] - bb[0]
        th = bb[3] - bb[1]
        pw = tw + 26
        ph = th + 18
        draw.rounded_rectangle(
            [px, py, px + pw, py + ph],
            radius=ph // 2,
            fill=blend_rgb(pal["panel"], col, 0.14),
            outline=blend_rgb(pal["panel"], col, 0.55),
            width=2,
        )
        draw.text((px + (pw - tw) // 2 - bb[0], py + (ph - th) // 2 - bb[1]), label, fill=col, font=font_pill)
        px += pw + 10

    output_path.parent.mkdir(parents=True, exist_ok=True)
    canvas.convert("RGB").save(output_path, format="PNG", optimize=True)


def load_manifest_slides(manifest_path: Path) -> List[SlideSpec]:
    data = json.loads(manifest_path.read_text(encoding="utf-8"))
    slides_raw = data.get("slides", data) if isinstance(data, dict) else data
    if not isinstance(slides_raw, list) or not slides_raw:
        raise ValueError("Manifest JSON must contain a non-empty list of slides")
    base_dir = manifest_path.parent
    result: List[SlideSpec] = []
    for idx, item in enumerate(slides_raw, start=1):
        raw_input = item.get("input") or item.get("path")
        input_path = (base_dir / raw_input).resolve() if raw_input else None
        theme = str(item.get("theme", "dark")).strip().lower()
        if theme not in ("dark", "light"):
            theme = "dark"
        default_accent = "#2563EB" if theme == "light" else "#60A5FA"
        default_badge = "#059669" if theme == "light" else "#34D399"
        result.append(
            SlideSpec(
                slug=str(item.get("slug", f"{idx:02d}_slide")),
                input_path=input_path,
                badge=str(item.get("badge", "0 B CLOUD EGRESS · ON-DEVICE")),
                headline=str(item.get("headline", "Speak to Become Any App")),
                subheadline=str(
                    item.get("subheadline", "28 native widgets · AES-256 local vault · Instant rollback")
                ),
                accent_hex=str(item.get("accent_hex", default_accent)),
                badge_color_hex=str(item.get("badge_color_hex", default_badge)),
                theme=theme,
            )
        )
    return result


def collect_slides_from_dir(directory: Path) -> List[SlideSpec]:
    images = sorted(
        p for p in directory.iterdir() if p.is_file() and p.suffix.lower() in {".png", ".jpg", ".jpeg"}
    )
    if not images:
        raise FileNotFoundError(f"No PNG/JPG screenshots found in {directory}")
    slides: List[SlideSpec] = []
    for idx, img_path in enumerate(images):
        template = DEFAULT_SLIDES[idx % len(DEFAULT_SLIDES)]
        slides.append(
            SlideSpec(
                slug=f"{idx + 1:02d}_{img_path.stem}",
                input_path=img_path,
                badge=template.badge,
                headline=template.headline,
                subheadline=template.subheadline,
                accent_hex=template.accent_hex,
                badge_color_hex=template.badge_color_hex,
                theme=template.theme,
            )
        )
    return slides


def verify_rendered_png(path: Path, expected_w: int, expected_h: int) -> None:
    w, h, color_type = inspect_png_header(path)
    if (w, h) != (expected_w, expected_h):
        raise RuntimeError(
            f"Dimension mismatch for {path}: expected {expected_w}x{expected_h}, got {w}x{h}"
        )
    # PNG color_type 2 = truecolor RGB (no alpha). Reject RGBA (6) / GA (4) for App Store compliance.
    if color_type in (4, 6):
        raise RuntimeError(
            f"Alpha channel detected in {path} (color_type={color_type}); stores require opaque RGB PNG"
        )
    if color_type != 2:
        raise RuntimeError(
            f"Unsupported PNG color_type={color_type} in {path}; stores require opaque RGB (color_type=2)"
        )

    raw = path.read_bytes()
    if len(raw) < 33 or raw[:8] != b"\x89PNG\r\n\x1a\n":
        raise ValueError(f"{path} is not a valid PNG file")

    pos = 8
    seen_ihdr = False
    idat_count = 0
    saw_iend = False

    while pos < len(raw):
        if pos + 12 > len(raw):
            raise ValueError(f"Truncated PNG chunk header at offset {pos} in {path}")
        chunk_len = struct.unpack(">I", raw[pos : pos + 4])[0]
        tag = raw[pos + 4 : pos + 8]
        data_start = pos + 8
        data_end = data_start + chunk_len
        crc_end = data_end + 4
        if crc_end > len(raw):
            raise ValueError(f"Truncated PNG chunk {tag!r} payload/CRC in {path}")

        expected_crc = struct.unpack(">I", raw[data_end:crc_end])[0]
        actual_crc = zlib.crc32(raw[pos + 4 : data_end]) & 0xFFFFFFFF
        if actual_crc != expected_crc:
            raise RuntimeError(
                f"PNG CRC mismatch in {path} chunk {tag!r}: expected 0x{expected_crc:08x}, got 0x{actual_crc:08x}"
            )

        if pos == 8 and tag != b"IHDR":
            raise ValueError(f"{path} missing leading IHDR chunk")

        if tag == b"IHDR":
            if seen_ihdr:
                raise RuntimeError(f"Duplicate IHDR chunk in {path}")
            if chunk_len != 13:
                raise ValueError(f"Invalid IHDR chunk length {chunk_len} in {path}")
            ihdr_w, ihdr_h, bit_depth, ihdr_color_type, compression, filter_method, interlace = struct.unpack(
                ">IIBBBBB", raw[data_start:data_end]
            )
            if (ihdr_w, ihdr_h) != (expected_w, expected_h):
                raise RuntimeError(
                    f"Dimension mismatch for {path}: expected {expected_w}x{expected_h}, got {ihdr_w}x{ihdr_h}"
                )
            if ihdr_color_type in (4, 6):
                raise RuntimeError(
                    f"Alpha channel detected in {path} (color_type={ihdr_color_type}); stores require opaque RGB PNG"
                )
            if ihdr_color_type != 2:
                raise RuntimeError(
                    f"Unsupported PNG color_type={ihdr_color_type} in {path}; stores require opaque RGB (color_type=2)"
                )
            if bit_depth != 8:
                raise RuntimeError(
                    f"Unsupported PNG bit_depth={bit_depth} in {path}; stores require 8-bit RGB"
                )
            if compression != 0 or filter_method != 0 or interlace > 1:
                raise RuntimeError(
                    f"Invalid IHDR compression/filter/interlace ({compression}/{filter_method}/{interlace}) in {path}"
                )
            seen_ihdr = True
        elif tag == b"tRNS":
            raise RuntimeError(
                f"Alpha transparency chunk tRNS detected in {path}; stores require opaque RGB PNG"
            )
        elif tag == b"IDAT":
            idat_count += 1
        elif tag == b"IEND":
            if chunk_len != 0:
                raise RuntimeError(f"Non-empty IEND chunk in {path}")
            saw_iend = True
            pos = crc_end
            break

        pos = crc_end

    if not seen_ihdr:
        raise ValueError(f"{path} missing IHDR chunk")
    if idat_count == 0:
        raise RuntimeError(f"Missing IDAT chunk in {path}")
    if not saw_iend:
        raise RuntimeError(f"Missing terminating IEND chunk in {path}")
    if pos != len(raw):
        raise RuntimeError(
            f"Trailing bytes after IEND in {path} ({len(raw) - pos} extra bytes)"
        )


def parse_args(argv: Optional[Sequence[str]] = None) -> argparse.Namespace:
    parser = argparse.ArgumentParser(
        description="Render Apple App Store and Google Play marketing screenshots & feature graphic."
    )
    parser.add_argument("--input", type=Path, help="Single raw device/simulator screenshot (PNG/JPG)")
    parser.add_argument("--input-dir", type=Path, help="Directory of raw screenshots to batch-compose")
    parser.add_argument("--manifest", type=Path, help="JSON slide manifest describing screenshots & captions")
    parser.add_argument(
        "--output-dir",
        type=Path,
        default=Path("store_assets_out"),
        help="Destination directory for rendered PNGs (default: ./store_assets_out)",
    )
    parser.add_argument(
        "--targets",
        type=str,
        default=",".join(DEFAULT_TARGET_KEYS),
        help=(
            "Comma-separated targets from: "
            + ",".join(TARGETS.keys())
            + " (or 'all' for default 4 store targets)"
        ),
    )
    parser.add_argument("--badge", type=str, default="0 B CLOUD EGRESS · ON-DEVICE")
    parser.add_argument("--headline", type=str, default="Speak to Become Any App")
    parser.add_argument(
        "--subheadline",
        type=str,
        default="28 native widgets · AES-256 local vault · Instant rollback",
    )
    parser.add_argument("--accent", type=str, default="#60A5FA", help="Hex accent color (#RRGGBB)")
    parser.add_argument(
        "--theme",
        type=str,
        choices=["dark", "light"],
        default="dark",
        help="Architectural frame theme (dark or light)",
    )
    parser.add_argument(
        "--feature-only",
        action="store_true",
        help="Render only the 1024x500 Google Play Feature Graphic",
    )
    parser.add_argument(
        "--demo",
        action="store_true",
        help="Render a self-test suite with synthetic device frames (no input screenshot needed)",
    )
    return parser.parse_args(argv)


def main(argv: Optional[Sequence[str]] = None) -> int:
    args = parse_args(argv)

    if args.feature_only:
        selected_keys = ["android_feature"]
    elif args.targets.strip().lower() == "all":
        selected_keys = list(DEFAULT_TARGET_KEYS)
    else:
        selected_keys = [k.strip() for k in args.targets.split(",") if k.strip()]

    unknown = [k for k in selected_keys if k not in TARGETS]
    if unknown:
        print(f"error: unknown target(s): {', '.join(unknown)}", file=sys.stderr)
        return 2

    selected_specs = [TARGETS[k] for k in selected_keys]
    needs_screenshots = any(not s.is_feature_graphic for s in selected_specs)

    slides: List[SlideSpec] = []
    if needs_screenshots:
        if args.manifest:
            slides = load_manifest_slides(args.manifest)
        elif args.input_dir:
            slides = collect_slides_from_dir(args.input_dir)
        elif args.input:
            slides = [
                SlideSpec(
                    slug=args.input.stem,
                    input_path=args.input,
                    badge=args.badge,
                    headline=args.headline,
                    subheadline=args.subheadline,
                    accent_hex=args.accent,
                    theme=args.theme,
                )
            ]
        elif args.demo:
            slides = list(DEFAULT_SLIDES[:3])
        else:
            print(
                "error: provide --input, --input-dir, --manifest, --feature-only, or --demo",
                file=sys.stderr,
            )
            return 2

    mode_label = "Pillow (high-craft)" if HAS_PIL else "stdlib/sips fallback (install Pillow for typography)"
    print(f"[compose_store_assets] renderer={mode_label}")
    rendered_paths: List[Path] = []

    for spec in selected_specs:
        if spec.is_feature_graphic:
            out_path = args.output_dir / "android" / "google_play_feature_graphic_1024x500.png"
            pal = get_theme_palette(args.theme)
            accent = parse_hex_rgb(args.accent, pal["accent"])
            if HAS_PIL:
                compose_feature_graphic_pil(out_path, accent_hex=args.accent, theme=args.theme)
            else:
                compose_with_sips_fallback(None, out_path, spec, accent, theme=args.theme)
            verify_rendered_png(out_path, spec.width, spec.height)
            rendered_paths.append(out_path)
            print(f"  OK {spec.key:15s} {spec.width}x{spec.height} -> {out_path}")
            continue

        subdir = "ios" if spec.key.startswith("ios") else "android"
        for slide in slides:
            out_path = args.output_dir / subdir / spec.key / f"{slide.slug}_{spec.width}x{spec.height}.png"
            pal = get_theme_palette(slide.theme)
            accent = parse_hex_rgb(slide.accent_hex, pal["accent"])
            if HAS_PIL:
                compose_screenshot_pil(slide, spec, out_path, demo_mode=args.demo)
            else:
                compose_with_sips_fallback(slide.input_path, out_path, spec, accent, theme=slide.theme)
            verify_rendered_png(out_path, spec.width, spec.height)
            rendered_paths.append(out_path)
            print(f"  OK {spec.key:15s} {spec.width}x{spec.height} -> {out_path}")

    print(f"[compose_store_assets] generated and verified {len(rendered_paths)} opaque RGB PNG asset(s).")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
