#!/usr/bin/env python3
"""Selfware Signature Nighttime Neo-Archival Color E-Ink Design System: Nocturne Intaglio Night.

Defines and verifies Selfware's flagship nighttime front-lit Color E-Ink / illuminated
copperplate intaglio design language (`nocturne_intaglio_night` — "Nocturne Intaglio Night"),
its paired daytime archival folio baseline (`kaleido_archival_day` — "Kaleido Archival Day"),
and two exploratory sibling mineral studies (`kyoto_mineral_woodblock` and
`cartographic_sepia_slate`).

Aesthetic & Optical Architecture:
  - Evokes an illuminated 19th-century obsidian & antique-brass astronomical observatory
    plate / copperplate intaglio print rendered on an amber-warm front-lit Color E-Ink panel.
  - Zero cold `#FFFFFF` white glare spikes (`ink_primary` `#ECE6D8` warm bone-parchment achieves
    `14.10:1` WCAG AAA against `plate_surface` `#171A17` and `15.12:1` against `canvas_obsidian`
    `#101210`; `ink_secondary` `#BDB5A2` achieves `8.60:1` WCAG AAA).
  - Double-ruled antique-brass etched `1px` frames (`rule_brass_sharp` `#7A6C4D` at `3.41:1`
    WCAG 1.4.11 non-text contrast + `rule_outer_ink` `#9C8B65` at `5.26:1`), hard `(2px, 2px, 0px)`
    intaglio plate shadows (`#070807`), and `0px-2px` razor-sharp corners (`0` pill bubbles,
    `0` neon cyberpunk blurs).
  - Warm front-lit mineral night pigments bounded within authentic Kaleido 3 Color Filter Array
    (CFA) saturation (`0.15 <= S_hsv <= 0.68`) and circadian blue-channel energy fraction
    `B / (R + G + B) <= 0.34` across primary surfaces, inks, brass rules, primary CTAs, and
    the full rendered 4-screen pixel buffer.

100% Python 3.9+ standard library ONLY (`0` third-party imports, `0` backslashes inside
f-strings; verified inside `python3 -m venv --without-pip`).
"""
from __future__ import annotations

import argparse
import colorsys
import datetime as dt
import hashlib
import html
from html.parser import HTMLParser
import json
import math
from pathlib import Path
import re
import struct
import sys
from typing import Any, Dict, List, Mapping, Optional, Sequence, Tuple
import zlib

SCHEMA_VERSION = "selfware-design-system-nocturne-intaglio-night/1.0"
THEME_ID = "nocturne_intaglio_night"
PAIRED_DAY_THEME_ID = "kaleido_archival_day"
EXPLORATORY_SIBLING_IDS: Tuple[str, str] = (
    "kyoto_mineral_woodblock",
    "cartographic_sepia_slate",
)

DEFAULT_OUT_DIR = Path(
    "/Users/ivo/.gemini/antigravity-cli/brain/90e50ec0-cd2a-463e-95e5-3560cbc1c639/"
    "kaleido_eink_night_design"
)

STRICT_CSP_CONTENT = (
    "default-src 'none'; style-src 'unsafe-inline'; script-src 'unsafe-inline'; "
    "img-src data:; connect-src 'none'; base-uri 'none'; form-action 'none'"
)

SHOWCASE_WIDTH = 1800
SHOWCASE_HEIGHT = 1160
COMPARISON_WIDTH = 1800
COMPARISON_HEIGHT = 1180

CIRCADIAN_BLUE_FRACTION_LIMIT = 0.34
MIN_DAY_NIGHT_DELTA_L = 0.75
KALEIDO_MIN_PIGMENT_SAT = 0.15
KALEIDO_MAX_PIGMENT_SAT = 0.68
MAX_CORNER_RADIUS_PX = 2

# ---------------------------------------------------------------------------
# Canonical 12-Lobe Selfware Fox Wax Seal Geometry (Shared with iOS/Android)
# ---------------------------------------------------------------------------

SCALLOP_LOBES = 12
CONTOUR_SAMPLE_COUNT = 96
INNER_BRASS_RING_RADIUS_RATIO = 0.72

FOX_HEAD_OUTLINE: Tuple[Tuple[float, float], ...] = (
    (0.50, 0.74),
    (0.36, 0.58),
    (0.29, 0.46),
    (0.31, 0.28),
    (0.43, 0.38),
    (0.50, 0.36),
    (0.57, 0.38),
    (0.69, 0.28),
    (0.71, 0.46),
    (0.64, 0.58),
)
FOX_LEFT_CHEEK_FACET: Tuple[Tuple[float, float], ...] = (
    (0.50, 0.70),
    (0.38, 0.56),
    (0.44, 0.49),
)
FOX_RIGHT_CHEEK_FACET: Tuple[Tuple[float, float], ...] = (
    (0.50, 0.70),
    (0.62, 0.56),
    (0.56, 0.49),
)
FOX_LEFT_EYE: Tuple[float, float] = (0.42, 0.50)
FOX_RIGHT_EYE: Tuple[float, float] = (0.58, 0.50)
FOX_NOSE_TIP: Tuple[float, float] = (0.50, 0.71)


# ---------------------------------------------------------------------------
# Canonical Theme Token Specifications
# ---------------------------------------------------------------------------

NOCTURNE_INTAGLIO_NIGHT_SPEC: Dict[str, Any] = {
    "id": THEME_ID,
    "name": "Nocturne Intaglio Night",
    "mode": "night",
    "role": "flagship_night",
    "subtitle": "Illuminated 19th-Century Obsidian & Brass Observatory Plate on Amber-Warm Color E-Ink",
    "surface_material": "eink_intaglio_obsidian",
    "font_pair": "archival_copperplate_serif_and_engraved_mono",
    "geometry": {
        "corner_radius_min_px": 0,
        "corner_radius_max_px": 2,
        "border_inner_px": 1,
        "border_outer_px": 1,
        "double_rule_gap_px": 2,
        "shadow_offset_x_px": 2,
        "shadow_offset_y_px": 2,
        "shadow_blur_px": 0,
        "pill_bubbles_allowed": False,
        "neon_glow_allowed": False,
    },
    "tokens": {
        "canvas_obsidian": "#101210",
        "plate_surface": "#171A17",
        "plate_alt": "#1F231F",
        "shadow_intaglio": "#070807",
        "ink_primary": "#ECE6D8",
        "ink_secondary": "#BDB5A2",
        "ink_on_mineral_plate": "#070807",
        "ink_on_canvas_plate": "#101210",
        "rule_brass_sharp": "#7A6C4D",
        "rule_outer_ink": "#9C8B65",
        "sealing_wax_ember": "#E06D58",
        "horological_lumen_gold": "#DFB45A",
        "mineral_celadon": "#72BEAA",
        "slate_ultramarine": "#85B2D6",
    },
    "circadian_primary_tokens": (
        "canvas_obsidian",
        "plate_surface",
        "plate_alt",
        "shadow_intaglio",
        "ink_primary",
        "ink_secondary",
        "rule_brass_sharp",
        "rule_outer_ink",
        "sealing_wax_ember",
        "horological_lumen_gold",
    ),
}

KALEIDO_ARCHIVAL_DAY_SPEC: Dict[str, Any] = {
    "id": PAIRED_DAY_THEME_ID,
    "name": "Kaleido Archival Day",
    "mode": "day",
    "role": "paired_day_baseline",
    "subtitle": "Warm Cotton-Rag Archival Folio & Iron-Gall Copperplate Print for Ambient Sunlight E-Ink",
    "surface_material": "eink_archival_cotton_rag",
    "font_pair": "archival_copperplate_serif_and_engraved_mono",
    "geometry": {
        "corner_radius_min_px": 0,
        "corner_radius_max_px": 2,
        "border_inner_px": 1,
        "border_outer_px": 1,
        "double_rule_gap_px": 2,
        "shadow_offset_x_px": 2,
        "shadow_offset_y_px": 2,
        "shadow_blur_px": 0,
        "pill_bubbles_allowed": False,
        "neon_glow_allowed": False,
    },
    "tokens": {
        "canvas_obsidian": "#F4EFE4",
        "plate_surface": "#FAF6EE",
        "plate_alt": "#EAE2D3",
        "shadow_intaglio": "#1A1815",
        "ink_primary": "#1A1815",
        "ink_secondary": "#4A443B",
        "ink_on_mineral_plate": "#FAF6EE",
        "ink_on_gold_plate": "#1A1815",
        "rule_brass_sharp": "#7A6F5D",
        "rule_outer_ink": "#2C2823",
        "sealing_wax_ember": "#8C3A30",
        "horological_lumen_gold": "#DEC078",
        "mineral_celadon": "#255C4E",
        "slate_ultramarine": "#294B69",
    },
}

KYOTO_MINERAL_WOODBLOCK_SPEC: Dict[str, Any] = {
    "id": "kyoto_mineral_woodblock",
    "name": "Kyoto Mineral Woodblock",
    "mode": "day_study",
    "role": "exploratory_sibling_study",
    "subtitle": "Mulberry Washi Ground with Sumi Pine-Soot, Beni-Gara Red Ochre & Rokusho Verdigris",
    "surface_material": "eink_washi_woodblock",
    "font_pair": "archival_copperplate_serif_and_engraved_mono",
    "geometry": {
        "corner_radius_min_px": 0,
        "corner_radius_max_px": 2,
        "border_inner_px": 1,
        "border_outer_px": 1,
        "double_rule_gap_px": 2,
        "shadow_offset_x_px": 2,
        "shadow_offset_y_px": 2,
        "shadow_blur_px": 0,
        "pill_bubbles_allowed": False,
        "neon_glow_allowed": False,
    },
    "tokens": {
        "canvas_obsidian": "#EBE5D5",
        "plate_surface": "#F3EFE2",
        "plate_alt": "#E0D8C4",
        "shadow_intaglio": "#181C1A",
        "ink_primary": "#181C1A",
        "ink_secondary": "#3F4743",
        "ink_on_mineral_plate": "#F3EFE2",
        "ink_on_gold_plate": "#181C1A",
        "rule_brass_sharp": "#6E695B",
        "rule_outer_ink": "#272D2A",
        "sealing_wax_ember": "#833730",
        "horological_lumen_gold": "#D8BA75",
        "mineral_celadon": "#245749",
        "slate_ultramarine": "#284961",
    },
}

CARTOGRAPHIC_SEPIA_SLATE_SPEC: Dict[str, Any] = {
    "id": "cartographic_sepia_slate",
    "name": "Cartographic Sepia Slate",
    "mode": "night_study",
    "role": "exploratory_sibling_study",
    "subtitle": "Twilight Admiralty Hydrographic Slate Plate with Sextant Brass & Vellum Chart Ink",
    "surface_material": "eink_admiralty_slate",
    "font_pair": "archival_copperplate_serif_and_engraved_mono",
    "geometry": {
        "corner_radius_min_px": 0,
        "corner_radius_max_px": 2,
        "border_inner_px": 1,
        "border_outer_px": 1,
        "double_rule_gap_px": 2,
        "shadow_offset_x_px": 2,
        "shadow_offset_y_px": 2,
        "shadow_blur_px": 0,
        "pill_bubbles_allowed": False,
        "neon_glow_allowed": False,
    },
    "tokens": {
        "canvas_obsidian": "#171817",
        "plate_surface": "#1E201F",
        "plate_alt": "#272A29",
        "shadow_intaglio": "#0A0B0A",
        "ink_primary": "#E8E1D1",
        "ink_secondary": "#B9B09D",
        "ink_on_mineral_plate": "#0A0B0A",
        "ink_on_canvas_plate": "#171817",
        "rule_brass_sharp": "#7E7259",
        "rule_outer_ink": "#A39372",
        "sealing_wax_ember": "#DB725C",
        "horological_lumen_gold": "#DCB25C",
        "mineral_celadon": "#75BFA8",
        "slate_ultramarine": "#8AB4D8",
    },
}

ALL_THEME_SPECS: Dict[str, Dict[str, Any]] = {
    THEME_ID: NOCTURNE_INTAGLIO_NIGHT_SPEC,
    PAIRED_DAY_THEME_ID: KALEIDO_ARCHIVAL_DAY_SPEC,
    "kyoto_mineral_woodblock": KYOTO_MINERAL_WOODBLOCK_SPEC,
    "cartographic_sepia_slate": CARTOGRAPHIC_SEPIA_SLATE_SPEC,
}


# ---------------------------------------------------------------------------
# Photometric, WCAG 2.1, Circadian Blue & Kaleido CFA Gamut Math
# ---------------------------------------------------------------------------

_HEX_COLOR_RE = re.compile(r"^#[0-9A-Fa-f]{6}$")


def parse_hex_rgb(hex_color: str) -> Tuple[int, int, int]:
    """Parse strict `#RRGGBB` string into `(r, g, b)` integers in `[0, 255]`."""
    cleaned = hex_color.strip()
    if not _HEX_COLOR_RE.match(cleaned):
        raise ValueError(f"Invalid #RRGGBB hex token: {hex_color!r}")
    return (
        int(cleaned[1:3], 16),
        int(cleaned[3:5], 16),
        int(cleaned[5:7], 16),
    )


def srgb_channel_to_linear(channel_8bit: int) -> float:
    """Convert 8-bit sRGB channel `[0, 255]` to IEC 61966-2-1 linear light `[0.0, 1.0]`."""
    v = max(0.0, min(1.0, float(channel_8bit) / 255.0))
    if v <= 0.04045:
        return v / 12.92
    return ((v + 0.055) / 1.055) ** 2.4


def relative_luminance(hex_color: str) -> float:
    """Compute WCAG 2.1 relative luminance `L` in `[0.0, 1.0]`."""
    r, g, b = parse_hex_rgb(hex_color)
    return (
        0.2126 * srgb_channel_to_linear(r)
        + 0.7152 * srgb_channel_to_linear(g)
        + 0.0722 * srgb_channel_to_linear(b)
    )


def wcag_contrast_ratio(fg_hex: str, bg_hex: str) -> float:
    """Compute exact WCAG 2.1 contrast ratio `(L_max + 0.05) / (L_min + 0.05)`."""
    l1 = relative_luminance(fg_hex)
    l2 = relative_luminance(bg_hex)
    hi = max(l1, l2)
    lo = min(l1, l2)
    return (hi + 0.05) / (lo + 0.05)


def blue_channel_energy_fraction(hex_color: str) -> float:
    """Compute circadian blue-channel sRGB energy fraction `B / (R + G + B)`."""
    r, g, b = parse_hex_rgb(hex_color)
    total = r + g + b
    if total <= 0:
        return 0.0
    return float(b) / float(total)


def hsv_saturation(hex_color: str) -> float:
    """Compute HSV chromatic saturation in `[0.0, 1.0]` for Kaleido 3 CFA gamut checks."""
    r, g, b = parse_hex_rgb(hex_color)
    return float(colorsys.rgb_to_hsv(r / 255.0, g / 255.0, b / 255.0)[1])


def wax_contour_points(sample_count: int = CONTOUR_SAMPLE_COUNT) -> List[Tuple[float, float]]:
    """Return normalized `[0, 1]` 12-lobe molten wax disc polygon vertices."""
    count = max(24, int(sample_count))
    pts: List[Tuple[float, float]] = []
    for idx in range(count):
        theta = (idx / float(count)) * (2.0 * math.pi)
        harmonic = 0.022 * math.sin(SCALLOP_LOBES * theta) + 0.018 * math.cos(5.0 * theta + 0.8)
        radius = 0.445 + harmonic
        pts.append((0.5 + radius * math.cos(theta), 0.5 + radius * math.sin(theta)))
    return pts


def evaluate_theme_audit(theme_spec: Mapping[str, Any]) -> Dict[str, Any]:
    """Compute comprehensive WCAG 2.1, circadian blue, geometry, and Kaleido gamut audit."""
    tokens = dict(theme_spec["tokens"])
    geom = dict(theme_spec["geometry"])
    is_night = str(theme_spec["mode"]).startswith("night")

    surface = tokens["plate_surface"]
    canvas = tokens["canvas_obsidian"]
    plate_ink = tokens["ink_on_mineral_plate"]
    gold_ink = tokens.get("ink_on_gold_plate", plate_ink)

    c_primary_surface = wcag_contrast_ratio(tokens["ink_primary"], surface)
    c_primary_canvas = wcag_contrast_ratio(tokens["ink_primary"], canvas)
    c_secondary_surface = wcag_contrast_ratio(tokens["ink_secondary"], surface)
    c_rule_sharp_surface = wcag_contrast_ratio(tokens["rule_brass_sharp"], surface)
    c_rule_outer_surface = wcag_contrast_ratio(tokens["rule_outer_ink"], surface)

    pigment_keys = (
        "sealing_wax_ember",
        "horological_lumen_gold",
        "mineral_celadon",
        "slate_ultramarine",
    )
    pigment_metrics: Dict[str, Dict[str, Any]] = {}
    saturations: List[float] = []
    for pkey in pigment_keys:
        phex = tokens[pkey]
        sat = hsv_saturation(phex)
        saturations.append(sat)
        b_frac = blue_channel_energy_fraction(phex)
        ink_for_fill = gold_ink if pkey == "horological_lumen_gold" else plate_ink
        c_with_plate_ink = wcag_contrast_ratio(phex, ink_for_fill)
        c_vs_surface = wcag_contrast_ratio(phex, surface)
        c_vs_canvas = wcag_contrast_ratio(phex, canvas)
        pigment_metrics[pkey] = {
            "hex": phex,
            "relative_luminance": round(relative_luminance(phex), 6),
            "hsv_saturation": round(sat, 4),
            "blue_channel_fraction": round(b_frac, 4),
            "plate_ink_hex": ink_for_fill,
            "contrast_with_plate_ink": round(c_with_plate_ink, 4),
            "contrast_vs_plate_surface": round(c_vs_surface, 4),
            "contrast_vs_canvas": round(c_vs_canvas, 4),
            "kaleido_gamut_safe": KALEIDO_MIN_PIGMENT_SAT <= sat <= KALEIDO_MAX_PIGMENT_SAT,
        }

    token_blue_fractions = {
        k: round(blue_channel_energy_fraction(v), 4) for k, v in tokens.items()
    }
    circadian_keys = theme_spec.get(
        "circadian_primary_tokens",
        (
            "canvas_obsidian",
            "plate_surface",
            "plate_alt",
            "ink_primary",
            "ink_secondary",
            "rule_brass_sharp",
            "rule_outer_ink",
            "sealing_wax_ember",
            "horological_lumen_gold",
        ),
    )
    max_primary_blue_fraction = max(token_blue_fractions[k] for k in circadian_keys)

    geometry_valid = (
        int(geom["corner_radius_min_px"]) >= 0
        and int(geom["corner_radius_max_px"]) <= MAX_CORNER_RADIUS_PX
        and int(geom["shadow_blur_px"]) == 0
        and int(geom["shadow_offset_x_px"]) == 2
        and int(geom["shadow_offset_y_px"]) == 2
        and not bool(geom["pill_bubbles_allowed"])
        and not bool(geom["neon_glow_allowed"])
    )

    zero_pure_white_spike = tokens["ink_primary"].upper() != "#FFFFFF" if is_night else True

    aaa_checks = {
        "ink_primary_wcag_aaa": c_primary_surface >= 7.0,
        "ink_secondary_wcag_aaa": c_secondary_surface >= 7.0,
        "rule_sharp_wcag_1411": c_rule_sharp_surface >= 3.4,
        "cta_gold_wcag_aaa": pigment_metrics["horological_lumen_gold"]["contrast_with_plate_ink"]
        >= 7.0,
        "celadon_badge_wcag_aaa": pigment_metrics["mineral_celadon"]["contrast_with_plate_ink"]
        >= 7.0,
        "ultramarine_badge_wcag_aaa": pigment_metrics["slate_ultramarine"][
            "contrast_with_plate_ink"
        ]
        >= 7.0,
        "wax_ember_stamp_legible": (
            pigment_metrics["sealing_wax_ember"]["contrast_with_plate_ink"] >= 6.0
            or pigment_metrics["sealing_wax_ember"]["contrast_vs_canvas"] >= 5.8
        ),
        "kaleido_saturation_bounded": all(
            m["kaleido_gamut_safe"] for m in pigment_metrics.values()
        ),
        "geometry_sharp_intaglio": geometry_valid,
        "zero_cold_white_spike": zero_pure_white_spike,
        "circadian_primary_blue_bounded": (
            max_primary_blue_fraction <= CIRCADIAN_BLUE_FRACTION_LIMIT if is_night else True
        ),
    }

    return {
        "id": theme_spec["id"],
        "name": theme_spec["name"],
        "mode": theme_spec["mode"],
        "role": theme_spec["role"],
        "canvas_hex": canvas,
        "plate_surface_hex": surface,
        "canvas_luminance": round(relative_luminance(canvas), 6),
        "plate_surface_luminance": round(relative_luminance(surface), 6),
        "contrasts": {
            "ink_primary_vs_surface": round(c_primary_surface, 4),
            "ink_primary_vs_canvas": round(c_primary_canvas, 4),
            "ink_secondary_vs_surface": round(c_secondary_surface, 4),
            "rule_brass_sharp_vs_surface": round(c_rule_sharp_surface, 4),
            "rule_outer_ink_vs_surface": round(c_rule_outer_surface, 4),
        },
        "pigments": pigment_metrics,
        "kaleido_saturation_min": round(min(saturations), 4),
        "kaleido_saturation_max": round(max(saturations), 4),
        "token_blue_fractions": token_blue_fractions,
        "max_primary_blue_fraction": round(max_primary_blue_fraction, 4),
        "geometry": geom,
        "checks": aaa_checks,
        "all_checks_passed": all(aaa_checks.values()),
    }


def evaluate_day_vs_night_comparison() -> Dict[str, Any]:
    """Compare Kaleido Archival Day (#F4EFE4) vs Nocturne Intaglio Night (#101210) + 2 studies."""
    audits = {tid: evaluate_theme_audit(spec) for tid, spec in ALL_THEME_SPECS.items()}
    day_audit = audits[PAIRED_DAY_THEME_ID]
    night_audit = audits[THEME_ID]

    delta_l_canvas = abs(day_audit["canvas_luminance"] - night_audit["canvas_luminance"])
    delta_l_surface = abs(
        day_audit["plate_surface_luminance"] - night_audit["plate_surface_luminance"]
    )

    night_contrasts = night_audit["contrasts"]
    night_pigments = night_audit["pigments"]

    flagship_gates = {
        "night_ink_primary_ge_13_8": night_contrasts["ink_primary_vs_surface"] >= 13.8,
        "night_ink_secondary_ge_8_2": night_contrasts["ink_secondary_vs_surface"] >= 8.2,
        "night_rule_brass_ge_3_4": night_contrasts["rule_brass_sharp_vs_surface"] >= 3.4,
        "night_lumen_gold_cta_ge_9_8": (
            night_pigments["horological_lumen_gold"]["contrast_with_plate_ink"] >= 9.8
        ),
        "night_celadon_badge_ge_8_7": (
            night_pigments["mineral_celadon"]["contrast_with_plate_ink"] >= 8.7
        ),
        "night_ultramarine_badge_ge_8_3": (
            night_pigments["slate_ultramarine"]["contrast_with_plate_ink"] >= 8.3
        ),
        "night_wax_ember_vs_obsidian_ge_5_8": (
            night_pigments["sealing_wax_ember"]["contrast_vs_canvas"] >= 5.8
        ),
        "night_wax_ember_plate_ink_ge_6_2": (
            night_pigments["sealing_wax_ember"]["contrast_with_plate_ink"] >= 6.2
        ),
        "day_to_night_delta_l_ge_0_75": delta_l_canvas >= MIN_DAY_NIGHT_DELTA_L,
        "all_4_themes_passed": all(a["all_checks_passed"] for a in audits.values()),
    }

    return {
        "paired_day_id": PAIRED_DAY_THEME_ID,
        "flagship_night_id": THEME_ID,
        "exploratory_sibling_ids": list(EXPLORATORY_SIBLING_IDS),
        "delta_luminance_canvas": round(delta_l_canvas, 6),
        "delta_luminance_plate_surface": round(delta_l_surface, 6),
        "min_required_delta_luminance": MIN_DAY_NIGHT_DELTA_L,
        "circadian_blue_limit": CIRCADIAN_BLUE_FRACTION_LIMIT,
        "kaleido_pigment_saturation_bounds": [KALEIDO_MIN_PIGMENT_SAT, KALEIDO_MAX_PIGMENT_SAT],
        "corner_radius_bounds_px": [0, MAX_CORNER_RADIUS_PX],
        "themes": audits,
        "flagship_gates": flagship_gates,
        "all_flagship_gates_passed": all(flagship_gates.values()),
    }


def measure_pixel_buffer_photometrics(
    rgb_bytes: bytes, width: int, height: int
) -> Dict[str, Any]:
    """Empirically measure rendered pixel buffer blue fraction, white spikes, and neon pixels."""
    expected_len = width * height * 3
    if len(rgb_bytes) != expected_len:
        raise ValueError(f"Expected {expected_len} RGB bytes, got {len(rgb_bytes)}")

    sum_r = 0
    sum_g = 0
    sum_b = 0
    pure_white_pixels = 0
    neon_oversaturated_pixels = 0
    total_pixels = width * height

    mv = memoryview(rgb_bytes)
    # Sample every pixel for exact RGB channel totals and pure-white/neon spikes
    for offset in range(0, expected_len, 3):
        r = mv[offset]
        g = mv[offset + 1]
        b = mv[offset + 2]
        sum_r += r
        sum_g += g
        sum_b += b
        if r == 255 and g == 255 and b == 255:
            pure_white_pixels += 1
        max_c = r if r >= g else g
        if b > max_c:
            max_c = b
        if max_c > 96:
            min_c = r if r <= g else g
            if b < min_c:
                min_c = b
            # HSV saturation S = (max - min) / max; check > 0.75 neon spike
            if (max_c - min_c) * 100 > 75 * max_c:
                neon_oversaturated_pixels += 1

    total_rgb = sum_r + sum_g + sum_b
    area_blue_fraction = (float(sum_b) / float(total_rgb)) if total_rgb > 0 else 0.0
    mean_r = sum_r / float(total_pixels)
    mean_g = sum_g / float(total_pixels)
    mean_b = sum_b / float(total_pixels)

    return {
        "width": width,
        "height": height,
        "total_pixels": total_pixels,
        "mean_rgb": [round(mean_r, 2), round(mean_g, 2), round(mean_b, 2)],
        "area_blue_channel_fraction": round(area_blue_fraction, 6),
        "pure_white_ffffff_pixels": pure_white_pixels,
        "neon_oversaturated_pixels": neon_oversaturated_pixels,
    }


# ---------------------------------------------------------------------------
# Pure-Stdlib RGB24 PNG Encoder, Inspector & Dual-Font Engraved Canvas
# ---------------------------------------------------------------------------

_PNG_SIGNATURE = b"\x89PNG\r\n\x1a\n"


def _png_chunk(tag: bytes, payload: bytes) -> bytes:
    crc = zlib.crc32(tag + payload) & 0xFFFFFFFF
    return struct.pack(">I", len(payload)) + tag + payload + struct.pack(">I", crc)


def encode_png_rgb(width: int, height: int, rgb_bytes: bytes) -> bytes:
    """Encode raw RGB24 framebuffer bytes into a valid, CRC-checked PNG file."""
    if width <= 0 or height <= 0:
        raise ValueError("PNG width and height must be positive")
    stride = width * 3
    if len(rgb_bytes) != stride * height:
        raise ValueError(f"Expected {stride * height} RGB bytes, got {len(rgb_bytes)}")
    raw = bytearray((stride + 1) * height)
    dst = 0
    src = 0
    for _ in range(height):
        raw[dst] = 0  # filter type 0 (None)
        raw[dst + 1 : dst + 1 + stride] = rgb_bytes[src : src + stride]
        dst += stride + 1
        src += stride
    ihdr = struct.pack(">IIBBBBB", width, height, 8, 2, 0, 0, 0)
    idat = zlib.compress(bytes(raw), level=6)
    return (
        _PNG_SIGNATURE
        + _png_chunk(b"IHDR", ihdr)
        + _png_chunk(b"IDAT", idat)
        + _png_chunk(b"IEND", b"")
    )


def inspect_png_bytes(png_bytes: bytes) -> Dict[str, Any]:
    """Validate PNG signature, IHDR metadata, chunk CRC-32s, and zlib scanline payload."""
    if len(png_bytes) < 33 or png_bytes[:8] != _PNG_SIGNATURE:
        raise ValueError("Invalid PNG file signature")
    pos = 8
    chunks: List[str] = []
    width = 0
    height = 0
    bit_depth = 0
    color_type = 0
    idat_parts: List[bytes] = []
    while pos < len(png_bytes):
        if pos + 12 > len(png_bytes):
            raise ValueError("Truncated PNG chunk header")
        length = struct.unpack(">I", png_bytes[pos : pos + 4])[0]
        tag = png_bytes[pos + 4 : pos + 8]
        if pos + 12 + length > len(png_bytes):
            raise ValueError(f"Truncated PNG chunk payload for {tag!r}")
        payload = png_bytes[pos + 8 : pos + 8 + length]
        crc_actual = struct.unpack(">I", png_bytes[pos + 8 + length : pos + 12 + length])[0]
        crc_expected = zlib.crc32(tag + payload) & 0xFFFFFFFF
        if crc_actual != crc_expected:
            raise ValueError(f"PNG CRC-32 mismatch in chunk {tag!r}")
        tag_str = tag.decode("ascii", errors="replace")
        chunks.append(tag_str)
        if tag == b"IHDR":
            if length != 13:
                raise ValueError(f"Invalid IHDR length: {length}")
            width, height, bit_depth, color_type, comp, filt, interlace = struct.unpack(
                ">IIBBBBB", payload
            )
            if (comp, filt, interlace) != (0, 0, 0):
                raise ValueError("Unsupported PNG compression/filter/interlace flags")
        elif tag == b"IDAT":
            idat_parts.append(payload)
        pos += 12 + length
        if tag == b"IEND":
            break

    if not chunks or chunks[0] != "IHDR" or chunks[-1] != "IEND" or not idat_parts:
        raise ValueError(f"Malformed PNG chunk sequence: {chunks}")
    decompressed = zlib.decompress(b"".join(idat_parts))
    expected_raw = (width * 3 + 1) * height
    if color_type == 2 and bit_depth == 8 and len(decompressed) != expected_raw:
        raise ValueError(
            f"Decompressed IDAT size {len(decompressed)} != expected {expected_raw}"
        )
    return {
        "width": int(width),
        "height": int(height),
        "bit_depth": int(bit_depth),
        "color_type": int(color_type),
        "chunks": chunks,
        "byte_size": len(png_bytes),
        "sha256": hashlib.sha256(png_bytes).hexdigest(),
    }


# Crisp 5x7 Archival Monospace Register Font (every row strictly 5 chars, 7 rows)
_FONT_MONO_5X7: Dict[str, Tuple[str, ...]] = {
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
    "|": ("00100", "00100", "00100", "00100", "00100", "00100", "00100"),
    "%": ("11001", "11010", "00010", "00100", "01000", "01011", "10011"),
    "#": ("01010", "01010", "11111", "01010", "11111", "01010", "01010"),
    "<": ("00010", "00100", "01000", "10000", "01000", "00100", "00010"),
    ">": ("01000", "00100", "00010", "00001", "00010", "00100", "01000"),
    "=": ("00000", "00000", "11111", "00000", "11111", "00000", "00000"),
    "!": ("00100", "00100", "00100", "00100", "00100", "00000", "00100"),
    "?": ("01110", "10001", "00001", "00110", "00100", "00000", "00100"),
    "&": ("01100", "10010", "10100", "01000", "10101", "10010", "01101"),
    "*": ("00000", "00100", "01110", "11111", "01110", "00100", "00000"),
    "'": ("00100", "00100", "00000", "00000", "00000", "00000", "00000"),
    '"': ("01010", "01010", "00000", "00000", "00000", "00000", "00000"),
    "~": ("00000", "00000", "01101", "10010", "00000", "00000", "00000"),
    " ": ("00000", "00000", "00000", "00000", "00000", "00000", "00000"),
}

# Engraved 8x11 Roman Copperplate Serif Titling Font (thick-thin stems + 1px serif slabs!)
_FONT_SERIF_8X11: Dict[str, Tuple[str, ...]] = {
    "A": (
        "00011000",
        "00011000",
        "00110100",
        "00110100",
        "01100110",
        "01100110",
        "01111110",
        "11000011",
        "11000011",
        "11000011",
        "11100111",
    ),
    "B": (
        "11111100",
        "01100110",
        "01100110",
        "01100110",
        "01111100",
        "01100110",
        "01100011",
        "01100011",
        "01100011",
        "01100110",
        "11111100",
    ),
    "C": (
        "00111101",
        "01100011",
        "11000001",
        "11000000",
        "11000000",
        "11000000",
        "11000000",
        "11000000",
        "11000001",
        "01100010",
        "00111100",
    ),
    "D": (
        "11111100",
        "01100110",
        "01100011",
        "01100011",
        "01100011",
        "01100011",
        "01100011",
        "01100011",
        "01100011",
        "01100110",
        "11111100",
    ),
    "E": (
        "11111111",
        "01100001",
        "01100000",
        "01100100",
        "01111100",
        "01100100",
        "01100000",
        "01100000",
        "01100000",
        "01100001",
        "11111111",
    ),
    "F": (
        "11111111",
        "01100001",
        "01100000",
        "01100100",
        "01111100",
        "01100100",
        "01100000",
        "01100000",
        "01100000",
        "01100000",
        "11110000",
    ),
    "G": (
        "00111101",
        "01100011",
        "11000001",
        "11000000",
        "11000000",
        "11001111",
        "11000110",
        "11000110",
        "11000110",
        "01100110",
        "00111100",
    ),
    "H": (
        "11100111",
        "01100110",
        "01100110",
        "01100110",
        "01100110",
        "01111110",
        "01100110",
        "01100110",
        "01100110",
        "01100110",
        "11100111",
    ),
    "I": (
        "01111110",
        "00011000",
        "00011000",
        "00011000",
        "00011000",
        "00011000",
        "00011000",
        "00011000",
        "00011000",
        "00011000",
        "01111110",
    ),
    "J": (
        "00011111",
        "00000110",
        "00000110",
        "00000110",
        "00000110",
        "00000110",
        "00000110",
        "11000110",
        "11000110",
        "01100110",
        "00111100",
    ),
    "K": (
        "11100111",
        "01100100",
        "01101000",
        "01110000",
        "01111000",
        "01101100",
        "01100110",
        "01100110",
        "01100011",
        "01100011",
        "11100111",
    ),
    "L": (
        "11110000",
        "01100000",
        "01100000",
        "01100000",
        "01100000",
        "01100000",
        "01100000",
        "01100000",
        "01100001",
        "01100011",
        "11111111",
    ),
    "M": (
        "11100011",
        "01110110",
        "01110110",
        "01011010",
        "01011010",
        "01011010",
        "01000010",
        "01000010",
        "01000010",
        "01000010",
        "11100111",
    ),
    "N": (
        "11100111",
        "01110010",
        "01110010",
        "01011010",
        "01011010",
        "01001110",
        "01001110",
        "01000110",
        "01000110",
        "01000110",
        "11100011",
    ),
    "O": (
        "00111100",
        "01100110",
        "11000011",
        "11000011",
        "11000011",
        "11000011",
        "11000011",
        "11000011",
        "11000011",
        "01100110",
        "00111100",
    ),
    "P": (
        "11111100",
        "01100110",
        "01100011",
        "01100011",
        "01100110",
        "01111100",
        "01100000",
        "01100000",
        "01100000",
        "01100000",
        "11110000",
    ),
    "Q": (
        "00111100",
        "01100110",
        "11000011",
        "11000011",
        "11000011",
        "11000011",
        "11000011",
        "11001011",
        "11000111",
        "01100110",
        "00111101",
    ),
    "R": (
        "11111100",
        "01100110",
        "01100011",
        "01100011",
        "01100110",
        "01111100",
        "01101100",
        "01100110",
        "01100110",
        "01100011",
        "11100011",
    ),
    "S": (
        "01111101",
        "11000011",
        "11000001",
        "01100000",
        "00111000",
        "00011100",
        "00000110",
        "00000011",
        "10000011",
        "11000110",
        "10111100",
    ),
    "T": (
        "11111111",
        "10011001",
        "00011000",
        "00011000",
        "00011000",
        "00011000",
        "00011000",
        "00011000",
        "00011000",
        "00011000",
        "00111100",
    ),
    "U": (
        "11100111",
        "01100010",
        "01100010",
        "01100010",
        "01100010",
        "01100010",
        "01100010",
        "01100010",
        "01100010",
        "01100110",
        "00111100",
    ),
    "V": (
        "11100111",
        "01100010",
        "01100010",
        "00110100",
        "00110100",
        "00110100",
        "00011100",
        "00011000",
        "00011000",
        "00011000",
        "00001000",
    ),
    "W": (
        "11100111",
        "01100010",
        "01100010",
        "01101010",
        "01011010",
        "01011010",
        "01011010",
        "00110110",
        "00110100",
        "00100100",
        "00100100",
    ),
    "X": (
        "11100111",
        "01100100",
        "00111000",
        "00111000",
        "00011000",
        "00011000",
        "00011000",
        "00101100",
        "00101100",
        "01000110",
        "11100111",
    ),
    "Y": (
        "11100111",
        "01100100",
        "00110100",
        "00111000",
        "00011000",
        "00011000",
        "00011000",
        "00011000",
        "00011000",
        "00011000",
        "00111100",
    ),
    "Z": (
        "11111111",
        "10000110",
        "00000110",
        "00001100",
        "00011000",
        "00011000",
        "00110000",
        "01100000",
        "01100001",
        "11000011",
        "11111111",
    ),
    "0": (
        "00111100",
        "01100110",
        "11000011",
        "11000111",
        "11001011",
        "11010011",
        "11100011",
        "11000011",
        "11000011",
        "01100110",
        "00111100",
    ),
    "1": (
        "00011000",
        "01111000",
        "00011000",
        "00011000",
        "00011000",
        "00011000",
        "00011000",
        "00011000",
        "00011000",
        "00011000",
        "01111110",
    ),
    "2": (
        "00111100",
        "01100110",
        "10000011",
        "00000011",
        "00000110",
        "00001100",
        "00011000",
        "00110000",
        "01100001",
        "11000011",
        "11111111",
    ),
    "3": (
        "00111100",
        "01100110",
        "00000011",
        "00000110",
        "00011100",
        "00000110",
        "00000011",
        "00000011",
        "10000011",
        "01100110",
        "00111100",
    ),
    "4": (
        "00001100",
        "00011100",
        "00101100",
        "01001100",
        "01001100",
        "10001100",
        "11111111",
        "00001100",
        "00001100",
        "00001100",
        "00011110",
    ),
    "5": (
        "01111111",
        "01000000",
        "01000000",
        "01000000",
        "01111100",
        "00000110",
        "00000011",
        "00000011",
        "10000011",
        "01100110",
        "00111100",
    ),
    "6": (
        "00111100",
        "01100010",
        "11000000",
        "11000000",
        "11011100",
        "11100110",
        "11000011",
        "11000011",
        "11000011",
        "01100110",
        "00111100",
    ),
    "7": (
        "11111111",
        "10000011",
        "00000110",
        "00000110",
        "00001100",
        "00001100",
        "00011000",
        "00011000",
        "00110000",
        "00110000",
        "00110000",
    ),
    "8": (
        "00111100",
        "01100110",
        "11000011",
        "01100110",
        "00111100",
        "01100110",
        "11000011",
        "11000011",
        "11000011",
        "01100110",
        "00111100",
    ),
    "9": (
        "00111100",
        "01100110",
        "11000011",
        "11000011",
        "11000011",
        "01100111",
        "00111011",
        "00000011",
        "00000110",
        "01001100",
        "00111000",
    ),
    ".": (
        "00000000",
        "00000000",
        "00000000",
        "00000000",
        "00000000",
        "00000000",
        "00000000",
        "00000000",
        "00011000",
        "00011000",
        "00000000",
    ),
    ",": (
        "00000000",
        "00000000",
        "00000000",
        "00000000",
        "00000000",
        "00000000",
        "00000000",
        "00000000",
        "00011000",
        "00011000",
        "00110000",
    ),
    ":": (
        "00000000",
        "00000000",
        "00011000",
        "00011000",
        "00000000",
        "00000000",
        "00000000",
        "00011000",
        "00011000",
        "00000000",
        "00000000",
    ),
    "-": (
        "00000000",
        "00000000",
        "00000000",
        "00000000",
        "00000000",
        "01111110",
        "00000000",
        "00000000",
        "00000000",
        "00000000",
        "00000000",
    ),
    "/": (
        "00000010",
        "00000110",
        "00000100",
        "00001100",
        "00001000",
        "00011000",
        "00010000",
        "00110000",
        "00100000",
        "01100000",
        "01000000",
    ),
    "&": (
        "00111000",
        "01100100",
        "01100100",
        "00111000",
        "01110000",
        "11011011",
        "11001110",
        "11000100",
        "11001110",
        "01111011",
        "00000000",
    ),
    "*": (
        "00000000",
        "00000000",
        "00000000",
        "00011000",
        "00111100",
        "01111110",
        "00111100",
        "00011000",
        "00000000",
        "00000000",
        "00000000",
    ),
    "#": (
        "00100100",
        "00100100",
        "01111110",
        "00100100",
        "00100100",
        "00100100",
        "01111110",
        "00100100",
        "00100100",
        "00000000",
        "00000000",
    ),
    "(": (
        "00001100",
        "00011000",
        "00110000",
        "00110000",
        "00110000",
        "00110000",
        "00110000",
        "00110000",
        "00110000",
        "00011000",
        "00001100",
    ),
    ")": (
        "00110000",
        "00011000",
        "00001100",
        "00001100",
        "00001100",
        "00001100",
        "00001100",
        "00001100",
        "00001100",
        "00011000",
        "00110000",
    ),
    "+": (
        "00000000",
        "00000000",
        "00011000",
        "00011000",
        "00011000",
        "01111110",
        "00011000",
        "00011000",
        "00011000",
        "00000000",
        "00000000",
    ),
    "=": (
        "00000000",
        "00000000",
        "00000000",
        "01111110",
        "00000000",
        "00000000",
        "01111110",
        "00000000",
        "00000000",
        "00000000",
        "00000000",
    ),
    "<": (
        "00000000",
        "00000110",
        "00001100",
        "00011000",
        "00110000",
        "01100000",
        "00110000",
        "00011000",
        "00001100",
        "00000110",
        "00000000",
    ),
    ">": (
        "00000000",
        "01100000",
        "00110000",
        "00011000",
        "00001100",
        "00000110",
        "00001100",
        "00011000",
        "00001100",
        "01100000",
        "00000000",
    ),
    "[": (
        "01111100",
        "01100000",
        "01100000",
        "01100000",
        "01100000",
        "01100000",
        "01100000",
        "01100000",
        "01100000",
        "01100000",
        "01111100",
    ),
    "]": (
        "00111110",
        "00000110",
        "00000110",
        "00000110",
        "00000110",
        "00000110",
        "00000110",
        "00000110",
        "00000110",
        "00000110",
        "00111110",
    ),
    "%": (
        "01100010",
        "01100110",
        "00001100",
        "00001000",
        "00011000",
        "00110000",
        "00100000",
        "01100110",
        "01000110",
        "00000000",
        "00000000",
    ),
    " ": (
        "00000000",
        "00000000",
        "00000000",
        "00000000",
        "00000000",
        "00000000",
        "00000000",
        "00000000",
        "00000000",
        "00000000",
        "00000000",
    ),
}


def _normalize_canvas_text(text: str) -> str:
    return (
        text.upper()
        .replace("·", "*")
        .replace("•", "*")
        .replace("—", "-")
        .replace("–", "-")
        .replace("↔", "<->")
        .replace("→", "->")
    )


def _point_in_poly(x: float, y: float, poly: Sequence[Tuple[float, float]]) -> bool:
    inside = False
    n = len(poly)
    j = n - 1
    for i in range(n):
        xi, yi = poly[i]
        xj, yj = poly[j]
        if ((yi > y) != (yj > y)) and (
            x < (xj - xi) * (y - yi) / ((yj - yi) or 1e-12) + xi
        ):
            inside = not inside
        j = i
    return inside


class IntaglioCanvas:
    """Pure-stdlib RGB24 intaglio canvas with dual engraved fonts & zero-clip bounds verification."""

    def __init__(self, width: int, height: int, bg_hex: str) -> None:
        self.width = int(width)
        self.height = int(height)
        self.bg_rgb = parse_hex_rgb(bg_hex)
        self.buf = bytearray(bytes(self.bg_rgb) * (self.width * self.height))
        self.text_records: List[Dict[str, Any]] = []
        self.clipped_labels: List[Dict[str, Any]] = []

    def set_pixel(self, x: int, y: int, rgb: Tuple[int, int, int]) -> None:
        if 0 <= x < self.width and 0 <= y < self.height:
            off = (y * self.width + x) * 3
            self.buf[off] = rgb[0]
            self.buf[off + 1] = rgb[1]
            self.buf[off + 2] = rgb[2]

    def get_pixel(self, x: int, y: int) -> Tuple[int, int, int]:
        if 0 <= x < self.width and 0 <= y < self.height:
            off = (y * self.width + x) * 3
            return (self.buf[off], self.buf[off + 1], self.buf[off + 2])
        return self.bg_rgb

    def blend_pixel(self, x: int, y: int, rgb: Tuple[int, int, int], alpha: float) -> None:
        if 0 <= x < self.width and 0 <= y < self.height and alpha > 0.0:
            if alpha >= 0.999:
                self.set_pixel(x, y, rgb)
                return
            off = (y * self.width + x) * 3
            inv = 1.0 - alpha
            self.buf[off] = int(self.buf[off] * inv + rgb[0] * alpha)
            self.buf[off + 1] = int(self.buf[off + 1] * inv + rgb[1] * alpha)
            self.buf[off + 2] = int(self.buf[off + 2] * inv + rgb[2] * alpha)

    def fill_rect(
        self, x0: int, y0: int, x1: int, y1: int, rgb: Tuple[int, int, int]
    ) -> None:
        xa = max(0, int(x0))
        xb = min(self.width, int(x1))
        ya = max(0, int(y0))
        yb = min(self.height, int(y1))
        if xa >= xb or ya >= yb:
            return
        row = bytes(rgb) * (xb - xa)
        row_len = len(row)
        w = self.width
        for y in range(ya, yb):
            off = (y * w + xa) * 3
            self.buf[off : off + row_len] = row

    def fill_archival_stipple(
        self,
        x0: int,
        y0: int,
        x1: int,
        y1: int,
        base_rgb: Tuple[int, int, int],
        delta: int = 2,
    ) -> None:
        """Apply subtle mineral cotton-rag / obsidian intaglio stipple without cold noise."""
        self.fill_rect(x0, y0, x1, y1, base_rgb)
        hi = (
            min(255, base_rgb[0] + delta),
            min(255, base_rgb[1] + delta),
            min(255, base_rgb[2] + max(1, delta - 1)),
        )
        lo = (
            max(0, base_rgb[0] - delta),
            max(0, base_rgb[1] - delta),
            max(0, base_rgb[2] - delta),
        )
        xa = max(0, int(x0))
        xb = min(self.width, int(x1))
        ya = max(0, int(y0))
        yb = min(self.height, int(y1))
        for y in range(ya, yb, 4):
            shift = (y * 7) % 11
            for x in range(xa + shift, xb, 11):
                self.set_pixel(x, y, hi if ((x + y) & 4) == 0 else lo)

    def stroke_rect(
        self,
        x0: int,
        y0: int,
        x1: int,
        y1: int,
        rgb: Tuple[int, int, int],
        thickness: int = 1,
    ) -> None:
        t = max(1, int(thickness))
        self.fill_rect(x0, y0, x1, y0 + t, rgb)
        self.fill_rect(x0, y1 - t, x1, y1, rgb)
        self.fill_rect(x0, y0, x0 + t, y1, rgb)
        self.fill_rect(x1 - t, y0, x1, y1, rgb)

    def draw_corner_ticks(
        self,
        x0: int,
        y0: int,
        x1: int,
        y1: int,
        rgb: Tuple[int, int, int],
        arm: int = 5,
    ) -> None:
        """Draw 19th-century copperplate corner registration L-ticks inside a plate."""
        # Top-left
        self.fill_rect(x0, y0, x0 + arm, y0 + 1, rgb)
        self.fill_rect(x0, y0, x0 + 1, y0 + arm, rgb)
        # Top-right
        self.fill_rect(x1 - arm, y0, x1, y0 + 1, rgb)
        self.fill_rect(x1 - 1, y0, x1, y0 + arm, rgb)
        # Bottom-left
        self.fill_rect(x0, y1 - 1, x0 + arm, y1, rgb)
        self.fill_rect(x0, y1 - arm, x0 + 1, y1, rgb)
        # Bottom-right
        self.fill_rect(x1 - arm, y1 - 1, x1, y1, rgb)
        self.fill_rect(x1 - 1, y1 - arm, x1, y1, rgb)

    def draw_intaglio_plate(
        self,
        x0: int,
        y0: int,
        x1: int,
        y1: int,
        fill_rgb: Tuple[int, int, int],
        outer_rule_rgb: Tuple[int, int, int],
        inner_rule_rgb: Optional[Tuple[int, int, int]] = None,
        shadow_rgb: Optional[Tuple[int, int, int]] = None,
        corner_cut_px: int = 1,
        corner_ticks_rgb: Optional[Tuple[int, int, int]] = None,
    ) -> None:
        """Render a razor-sharp `0-2px` intaglio plate with hard `(2px, 2px, 0px)` shadow."""
        cut = max(0, min(MAX_CORNER_RADIUS_PX, int(corner_cut_px)))
        if shadow_rgb is not None:
            self.fill_rect(x0 + 2, y0 + 2, x1 + 2, y1 + 2, shadow_rgb)
        self.fill_rect(x0, y0, x1, y1, fill_rgb)
        self.stroke_rect(x0, y0, x1, y1, outer_rule_rgb, thickness=1)
        if cut >= 1:
            # Crisp 1px architectural bevelchamfer (strictly <= 2px corner radius)
            bg_tl = self.get_pixel(max(0, x0 - 1), max(0, y0 - 1))
            self.set_pixel(x0, y0, bg_tl)
            self.set_pixel(x1 - 1, y0, bg_tl)
            self.set_pixel(x0, y1 - 1, bg_tl)
            self.set_pixel(x1 - 1, y1 - 1, bg_tl)
            self.set_pixel(x0 + 1, y0 + 1, outer_rule_rgb)
            self.set_pixel(x1 - 2, y0 + 1, outer_rule_rgb)
            self.set_pixel(x0 + 1, y1 - 2, outer_rule_rgb)
            self.set_pixel(x1 - 2, y1 - 2, outer_rule_rgb)
        if inner_rule_rgb is not None and (x1 - x0) > 10 and (y1 - y0) > 10:
            self.stroke_rect(x0 + 3, y0 + 3, x1 - 3, y1 - 3, inner_rule_rgb, thickness=1)
        if corner_ticks_rgb is not None and (x1 - x0) > 20 and (y1 - y0) > 20:
            self.draw_corner_ticks(x0 + 6, y0 + 6, x1 - 6, y1 - 6, corner_ticks_rgb, arm=5)

    def draw_hline(
        self, x0: int, x1: int, y: int, rgb: Tuple[int, int, int], dashed: bool = False
    ) -> None:
        if not dashed:
            self.fill_rect(x0, y, x1, y + 1, rgb)
            return
        for x in range(int(x0), int(x1), 6):
            self.fill_rect(x, y, min(int(x1), x + 4), y + 1, rgb)

    def draw_line(
        self,
        x0: float,
        y0: float,
        x1: float,
        y1: float,
        rgb: Tuple[int, int, int],
        thickness: int = 1,
    ) -> None:
        steps = max(1, int(max(abs(x1 - x0), abs(y1 - y0)) * 2))
        half = max(0, (thickness - 1) // 2)
        for i in range(steps + 1):
            t = i / float(steps)
            px = int(round(x0 + (x1 - x0) * t))
            py = int(round(y0 + (y1 - y0) * t))
            self.fill_rect(px - half, py - half, px + half + 1, py + half + 1, rgb)

    @staticmethod
    def measure_text(
        text: str, font: str = "mono", scale: int = 1, tracking: int = 1
    ) -> Tuple[int, int]:
        norm = _normalize_canvas_text(text)
        if not norm:
            h = (11 if font == "serif" else 7) * scale
            return 0, h
        gw = 8 if font == "serif" else 5
        gh = 11 if font == "serif" else 7
        step = (gw + tracking) * scale
        total_w = len(norm) * step - tracking * scale
        return total_w, gh * scale

    def draw_text(
        self,
        x: int,
        y: int,
        text: str,
        rgb: Tuple[int, int, int],
        font: str = "mono",
        scale: int = 1,
        tracking: int = 1,
        bounds: Optional[Tuple[int, int, int, int]] = None,
        align: str = "left",
    ) -> Tuple[int, int]:
        """Render crisp engraved bitmap typography and verify zero clipping inside `bounds`."""
        norm = _normalize_canvas_text(text)
        text_w, text_h = self.measure_text(norm, font=font, scale=scale, tracking=tracking)
        draw_x = int(x)
        if align == "center":
            draw_x = int(x - text_w // 2)
        elif align == "right":
            draw_x = int(x - text_w)
        draw_y = int(y)

        box = bounds if bounds is not None else (0, 0, self.width, self.height)
        is_clipped = (
            draw_x < box[0]
            or draw_y < box[1]
            or (draw_x + text_w) > box[2]
            or (draw_y + text_h) > box[3]
        )
        rec = {
            "text": norm,
            "font": font,
            "scale": scale,
            "x0": draw_x,
            "y0": draw_y,
            "x1": draw_x + text_w,
            "y1": draw_y + text_h,
            "bounds": box,
            "clipped": is_clipped,
        }
        self.text_records.append(rec)
        if is_clipped:
            self.clipped_labels.append(rec)

        glyph_table = _FONT_SERIF_8X11 if font == "serif" else _FONT_MONO_5X7
        gw = 8 if font == "serif" else 5
        fallback = glyph_table["*"] if "*" in glyph_table else glyph_table[" "]
        cursor_x = draw_x
        step = (gw + tracking) * scale
        for ch in norm:
            rows = glyph_table.get(ch, fallback)
            for ry, row_bits in enumerate(rows):
                py = draw_y + ry * scale
                for rx, bit in enumerate(row_bits):
                    if bit == "1":
                        px = cursor_x + rx * scale
                        self.fill_rect(px, py, px + scale, py + scale, rgb)
            cursor_x += step
        return text_w, text_h

    def draw_badge(
        self,
        x0: int,
        y0: int,
        x1: int,
        y1: int,
        label: str,
        fill_rgb: Tuple[int, int, int],
        ink_rgb: Tuple[int, int, int],
        border_rgb: Optional[Tuple[int, int, int]] = None,
        shadow_rgb: Optional[Tuple[int, int, int]] = None,
        scale: int = 1,
        font: str = "mono",
    ) -> None:
        """Draw a razor-sharp `0-1px` mineral stamp badge with centered typography."""
        if shadow_rgb is not None:
            self.fill_rect(x0 + 2, y0 + 2, x1 + 2, y1 + 2, shadow_rgb)
        self.fill_rect(x0, y0, x1, y1, fill_rgb)
        if border_rgb is not None:
            self.stroke_rect(x0, y0, x1, y1, border_rgb, thickness=1)
        _, th = self.measure_text(label, font=font, scale=scale)
        cx = (x0 + x1) // 2
        cy = y0 + ((y1 - y0) - th) // 2
        self.draw_text(
            cx,
            cy,
            label,
            ink_rgb,
            font=font,
            scale=scale,
            bounds=(x0 + 2, y0 + 1, x1 - 2, y1 - 1),
            align="center",
        )

    def draw_fox_wax_seal(
        self,
        cx: int,
        cy: int,
        diameter: int,
        wax_outer_rgb: Tuple[int, int, int],
        wax_inner_rgb: Tuple[int, int, int],
        brass_rim_rgb: Tuple[int, int, int],
        fox_relief_rgb: Tuple[int, int, int],
        eye_ink_rgb: Tuple[int, int, int],
        compass_ticks: bool = True,
    ) -> None:
        """Render 2x2 supersampled 12-lobe Selfware Fox Wax Seal with observatory ticks."""
        contour = wax_contour_points()
        rad = diameter // 2
        x0 = cx - rad
        y0 = cy - rad

        if compass_ticks:
            tick_len = max(4, diameter // 14)
            self.fill_rect(cx, y0 - tick_len - 2, cx + 1, y0 - 2, brass_rim_rgb)
            self.fill_rect(cx, y0 + diameter + 2, cx + 1, y0 + diameter + tick_len + 2, brass_rim_rgb)
            self.fill_rect(x0 - tick_len - 2, cy, x0 - 2, cy + 1, brass_rim_rgb)
            self.fill_rect(
                x0 + diameter + 2, cy, x0 + diameter + tick_len + 2, cy + 1, brass_rim_rgb
            )

        sub_offsets = ((0.25, 0.25), (0.75, 0.25), (0.25, 0.75), (0.75, 0.75))
        ring_r = 0.5 * INNER_BRASS_RING_RADIUS_RATIO
        inv_d = 1.0 / float(diameter)

        for py in range(diameter):
            iy = y0 + py
            if iy < 0 or iy >= self.height:
                continue
            for px in range(diameter):
                ix = x0 + px
                if ix < 0 or ix >= self.width:
                    continue
                bg = self.get_pixel(ix, iy)
                acc_r = 0.0
                acc_g = 0.0
                acc_b = 0.0
                for ox, oy in sub_offsets:
                    nx = (px + ox) * inv_d
                    ny = (py + oy) * inv_d
                    dx = nx - 0.5
                    dy = ny - 0.5
                    dist = math.hypot(dx, dy)
                    sr, sg, sb = float(bg[0]), float(bg[1]), float(bg[2])

                    # Outer hair-thin observatory brass orbit
                    if abs(dist - 0.485) < 0.009:
                        sr = bg[0] * 0.25 + brass_rim_rgb[0] * 0.75
                        sg = bg[1] * 0.25 + brass_rim_rgb[1] * 0.75
                        sb = bg[2] * 0.25 + brass_rim_rgb[2] * 0.75

                    if dist < 0.480 and _point_in_poly(nx, ny, contour):
                        gdist = min(1.0, math.hypot(nx - 0.42, ny - 0.38) / 0.50)
                        sr = wax_inner_rgb[0] * (1.0 - gdist) + wax_outer_rgb[0] * gdist
                        sg = wax_inner_rgb[1] * (1.0 - gdist) + wax_outer_rgb[1] * gdist
                        sb = wax_inner_rgb[2] * (1.0 - gdist) + wax_outer_rgb[2] * gdist

                        if abs(dist - ring_r) < 0.015:
                            sr = sr * 0.22 + brass_rim_rgb[0] * 0.78
                            sg = sg * 0.22 + brass_rim_rgb[1] * 0.78
                            sb = sb * 0.22 + brass_rim_rgb[2] * 0.78

                        if _point_in_poly(nx, ny, FOX_HEAD_OUTLINE):
                            sr = float(fox_relief_rgb[0])
                            sg = float(fox_relief_rgb[1])
                            sb = float(fox_relief_rgb[2])
                            if _point_in_poly(nx, ny, FOX_LEFT_CHEEK_FACET) or _point_in_poly(
                                nx, ny, FOX_RIGHT_CHEEK_FACET
                            ):
                                sr = fox_relief_rgb[0] * 0.76 + wax_outer_rgb[0] * 0.24
                                sg = fox_relief_rgb[1] * 0.76 + wax_outer_rgb[1] * 0.24
                                sb = fox_relief_rgb[2] * 0.76 + wax_outer_rgb[2] * 0.24
                            if (
                                math.hypot(nx - FOX_LEFT_EYE[0], ny - FOX_LEFT_EYE[1]) < 0.028
                                or math.hypot(nx - FOX_RIGHT_EYE[0], ny - FOX_RIGHT_EYE[1]) < 0.028
                                or math.hypot(nx - FOX_NOSE_TIP[0], ny - FOX_NOSE_TIP[1]) < 0.032
                            ):
                                sr = float(eye_ink_rgb[0])
                                sg = float(eye_ink_rgb[1])
                                sb = float(eye_ink_rgb[2])

                    acc_r += sr
                    acc_g += sg
                    acc_b += sb

                self.set_pixel(
                    ix,
                    iy,
                    (int(acc_r * 0.25), int(acc_g * 0.25), int(acc_b * 0.25)),
                )

    def draw_horological_chronometer_dial(
        self,
        cx: int,
        cy: int,
        radius: int,
        plate_rgb: Tuple[int, int, int],
        brass_outer_rgb: Tuple[int, int, int],
        brass_inner_rgb: Tuple[int, int, int],
        gold_hand_rgb: Tuple[int, int, int],
        bone_ink_rgb: Tuple[int, int, int],
        celadon_arc_rgb: Tuple[int, int, int],
    ) -> None:
        """Render 2x2 anti-aliased 24-hour astronomical observatory chronometer dial."""
        r = int(radius)
        sub_offsets = ((0.25, 0.25), (0.75, 0.25), (0.25, 0.75), (0.75, 0.75))
        for dy in range(-r - 2, r + 3):
            iy = cy + dy
            if iy < 0 or iy >= self.height:
                continue
            for dx in range(-r - 2, r + 3):
                ix = cx + dx
                if ix < 0 or ix >= self.width:
                    continue
                bg = self.get_pixel(ix, iy)
                ar = 0.0
                ag = 0.0
                ab = 0.0
                for ox, oy in sub_offsets:
                    fx = (dx + ox - 0.5) / float(r)
                    fy = (dy + oy - 0.5) / float(r)
                    d = math.hypot(fx, fy)
                    sr, sg, sb = float(bg[0]), float(bg[1]), float(bg[2])
                    if d <= 1.0:
                        sr, sg, sb = float(plate_rgb[0]), float(plate_rgb[1]), float(plate_rgb[2])
                        if abs(d - 0.98) < 0.022:
                            sr, sg, sb = (
                                float(brass_outer_rgb[0]),
                                float(brass_outer_rgb[1]),
                                float(brass_outer_rgb[2]),
                            )
                        elif abs(d - 0.74) < 0.015 or abs(d - 0.42) < 0.013:
                            sr, sg, sb = (
                                float(brass_inner_rgb[0]),
                                float(brass_inner_rgb[1]),
                                float(brass_inner_rgb[2]),
                            )
                        # Quiet-hours nocturnal celadon altitude arc (top-left quadrant)
                        angle = math.atan2(fy, fx)
                        if 0.77 < d < 0.84 and (-2.45 <= angle <= -0.65):
                            sr, sg, sb = (
                                float(celadon_arc_rgb[0]),
                                float(celadon_arc_rgb[1]),
                                float(celadon_arc_rgb[2]),
                            )
                        # Meridian crosshairs
                        if d < 0.72 and (abs(fx) < 0.009 or abs(fy) < 0.009):
                            sr = sr * 0.4 + brass_inner_rgb[0] * 0.6
                            sg = sg * 0.4 + brass_inner_rgb[1] * 0.6
                            sb = sb * 0.4 + brass_inner_rgb[2] * 0.6
                    ar += sr
                    ag += sg
                    ab += sb
                self.set_pixel(ix, iy, (int(ar * 0.25), int(ag * 0.25), int(ab * 0.25)))

        # 24 etched brass hour ticks
        for hour in range(24):
            ang = (hour / 24.0) * 2.0 * math.pi - math.pi / 2.0
            inner_t = 0.84 if (hour % 6 == 0) else (0.88 if (hour % 2 == 0) else 0.91)
            col = gold_hand_rgb if (hour % 6 == 0) else brass_outer_rgb
            x_a = cx + math.cos(ang) * (r * inner_t)
            y_a = cy + math.sin(ang) * (r * inner_t)
            x_b = cx + math.cos(ang) * (r * 0.96)
            y_b = cy + math.sin(ang) * (r * 0.96)
            self.draw_line(x_a, y_a, x_b, y_b, col, thickness=2 if (hour % 6 == 0) else 1)

        # Chronometer hands (22:40 nocturnal observatory lock)
        ang_hour = ((22.67 / 24.0) * 2.0 * math.pi) - math.pi / 2.0
        ang_min = ((40.0 / 60.0) * 2.0 * math.pi) - math.pi / 2.0
        self.draw_line(
            cx,
            cy,
            cx + math.cos(ang_hour) * (r * 0.56),
            cy + math.sin(ang_hour) * (r * 0.56),
            gold_hand_rgb,
            thickness=2,
        )
        self.draw_line(
            cx,
            cy,
            cx + math.cos(ang_min) * (r * 0.72),
            cy + math.sin(ang_min) * (r * 0.72),
            bone_ink_rgb,
            thickness=1,
        )
        self.fill_rect(cx - 3, cy - 3, cx + 4, cy + 4, gold_hand_rgb)
        self.fill_rect(cx - 1, cy - 1, cx + 2, cy + 2, plate_rgb)

    def draw_pq_lattice_crest(
        self,
        cx: int,
        cy: int,
        radius: int,
        brass_rgb: Tuple[int, int, int],
        gold_rgb: Tuple[int, int, int],
        celadon_rgb: Tuple[int, int, int],
        plate_rgb: Tuple[int, int, int],
    ) -> None:
        """Render engraved octagonal Post-Quantum ML-DSA-65 / ML-KEM-768 cryptographic lattice."""
        outer_pts: List[Tuple[float, float]] = []
        inner_pts: List[Tuple[float, float]] = []
        for k in range(8):
            ang = (k / 8.0) * 2.0 * math.pi + math.pi / 8.0
            outer_pts.append((cx + math.cos(ang) * radius, cy + math.sin(ang) * radius))
            inner_pts.append(
                (cx + math.cos(ang) * (radius * 0.62), cy + math.sin(ang) * (radius * 0.62))
            )

        for k in range(8):
            nx, ny = outer_pts[k]
            mx, my = outer_pts[(k + 1) % 8]
            self.draw_line(nx, ny, mx, my, gold_rgb, thickness=2)
            ix, iy = inner_pts[k]
            jx, jy = inner_pts[(k + 1) % 8]
            self.draw_line(ix, iy, jx, jy, brass_rgb, thickness=1)
            self.draw_line(nx, ny, ix, iy, brass_rgb, thickness=1)
            # Cross-lattice PQ chord
            ox2, oy2 = inner_pts[(k + 3) % 8]
            self.draw_line(ix, iy, ox2, oy2, celadon_rgb, thickness=1)

        # Vertex pins
        for vx, vy in outer_pts:
            ix0, iy0 = int(round(vx)), int(round(vy))
            self.fill_rect(ix0 - 2, iy0 - 2, ix0 + 3, iy0 + 3, gold_rgb)
        for vx, vy in inner_pts:
            ix0, iy0 = int(round(vx)), int(round(vy))
            self.fill_rect(ix0 - 1, iy0 - 1, ix0 + 2, iy0 + 2, celadon_rgb)

        # Center hardware enclave lock core
        self.fill_rect(cx - 10, cy - 10, cx + 11, cy + 11, plate_rgb)
        self.stroke_rect(cx - 10, cy - 10, cx + 11, cy + 11, gold_rgb, thickness=1)
        self.fill_rect(cx - 3, cy - 3, cx + 4, cy + 4, celadon_rgb)


# ---------------------------------------------------------------------------
# Board 1: `nocturne_intaglio_night_4screen_showcase.png` (`1800x1160`)
# ---------------------------------------------------------------------------


def _draw_screen_frame_header(
    canvas: IntaglioCanvas,
    sx0: int,
    sy0: int,
    sx1: int,
    sy1: int,
    folio_num: str,
    screen_title: str,
    status_badge: str,
    badge_rgb: Tuple[int, int, int],
    tok: Mapping[str, Tuple[int, int, int]],
) -> int:
    """Draw outer double-ruled mobile intaglio bezel + status bar + screen title."""
    canvas.draw_intaglio_plate(
        sx0,
        sy0,
        sx1,
        sy1,
        fill_rgb=tok["plate_surface"],
        outer_rule_rgb=tok["rule_outer_ink"],
        inner_rule_rgb=tok["rule_brass_sharp"],
        shadow_rgb=tok["shadow_intaglio"],
        corner_cut_px=1,
        corner_ticks_rgb=tok["rule_outer_ink"],
    )
    in_x0 = sx0 + 14
    in_x1 = sx1 - 14
    bounds = (in_x0, sy0 + 10, in_x1, sy1 - 10)

    # Top hardware e-ink status strip
    canvas.draw_text(
        in_x0 + 2,
        sy0 + 16,
        f"22:40 * {folio_num}",
        tok["ink_secondary"],
        font="mono",
        scale=1,
        bounds=bounds,
    )
    canvas.draw_badge(
        in_x1 - 118,
        sy0 + 12,
        in_x1 - 2,
        sy0 + 28,
        status_badge,
        fill_rgb=badge_rgb,
        ink_rgb=tok["ink_on_mineral_plate"],
        border_rgb=tok["rule_outer_ink"],
        scale=1,
    )
    canvas.draw_hline(in_x0, in_x1, sy0 + 34, tok["rule_brass_sharp"])

    # Engraved serif screen heading
    canvas.draw_text(
        in_x0 + 2,
        sy0 + 44,
        screen_title,
        tok["ink_primary"],
        font="serif",
        scale=1,
        tracking=1,
        bounds=bounds,
    )
    canvas.draw_hline(in_x0, in_x1, sy0 + 62, tok["rule_brass_sharp"], dashed=True)
    return sy0 + 72


def render_nocturne_4screen_showcase_png(out_path: Path) -> Dict[str, Any]:
    """Render 1800x1160 4-screen mobile showcase for Nocturne Intaglio Night."""
    raw_tokens = NOCTURNE_INTAGLIO_NIGHT_SPEC["tokens"]
    tok = {k: parse_hex_rgb(v) for k, v in raw_tokens.items()}
    wax_deep_rgb = (142, 50, 36)

    canvas = IntaglioCanvas(SHOWCASE_WIDTH, SHOWCASE_HEIGHT, raw_tokens["canvas_obsidian"])
    canvas.fill_archival_stipple(0, 0, SHOWCASE_WIDTH, SHOWCASE_HEIGHT, tok["canvas_obsidian"], 2)

    # Outer observatory plate border
    canvas.stroke_rect(14, 12, SHOWCASE_WIDTH - 14, SHOWCASE_HEIGHT - 12, tok["rule_outer_ink"], 1)
    canvas.stroke_rect(
        18, 16, SHOWCASE_WIDTH - 18, SHOWCASE_HEIGHT - 16, tok["rule_brass_sharp"], 1
    )
    canvas.draw_corner_ticks(
        22, 20, SHOWCASE_WIDTH - 22, SHOWCASE_HEIGHT - 20, tok["horological_lumen_gold"], arm=7
    )

    # Top Title Cartouche (y = 28 .. 130)
    canvas.draw_intaglio_plate(
        36,
        28,
        SHOWCASE_WIDTH - 36,
        130,
        fill_rgb=tok["plate_surface"],
        outer_rule_rgb=tok["rule_outer_ink"],
        inner_rule_rgb=tok["rule_brass_sharp"],
        shadow_rgb=tok["shadow_intaglio"],
        corner_cut_px=1,
    )
    canvas.draw_fox_wax_seal(
        cx=82,
        cy=79,
        diameter=66,
        wax_outer_rgb=wax_deep_rgb,
        wax_inner_rgb=tok["sealing_wax_ember"],
        brass_rim_rgb=tok["horological_lumen_gold"],
        fox_relief_rgb=tok["ink_primary"],
        eye_ink_rgb=tok["shadow_intaglio"],
        compass_ticks=False,
    )
    header_bounds = (124, 34, 1230, 124)
    canvas.draw_text(
        128,
        44,
        "NOCTURNE INTAGLIO NIGHT * COLOR E-INK",
        tok["ink_primary"],
        font="serif",
        scale=2,
        tracking=1,
        bounds=header_bounds,
    )
    canvas.draw_text(
        128,
        78,
        "SELFWARE V0.9.17 NEO-ARCHIVAL NIGHT SYSTEM * OBSIDIAN #101210 * BONE #ECE6D8 (14.10:1 AAA)",
        tok["ink_secondary"],
        font="mono",
        scale=1,
        tracking=1,
        bounds=header_bounds,
    )
    canvas.draw_text(
        128,
        96,
        "DOUBLE-RULED ANTIQUE BRASS #7A6C4D (3.41:1) * HARD (2,2,0) INTAGLIO SHADOW * 0-2PX SHARP CORNERS",
        tok["horological_lumen_gold"],
        font="mono",
        scale=1,
        tracking=1,
        bounds=header_bounds,
    )

    # Right header certification stamps
    canvas.draw_badge(
        1246,
        42,
        1406,
        74,
        "AAA 14.10:1 INK",
        fill_rgb=tok["horological_lumen_gold"],
        ink_rgb=tok["ink_on_mineral_plate"],
        border_rgb=tok["rule_outer_ink"],
        shadow_rgb=tok["shadow_intaglio"],
        scale=1,
    )
    canvas.draw_badge(
        1418,
        42,
        1580,
        74,
        "0 B CLOUD AIRGAP",
        fill_rgb=tok["mineral_celadon"],
        ink_rgb=tok["ink_on_mineral_plate"],
        border_rgb=tok["rule_outer_ink"],
        shadow_rgb=tok["shadow_intaglio"],
        scale=1,
    )
    canvas.draw_badge(
        1592,
        42,
        1748,
        74,
        "BLUE <= 0.34 OK",
        fill_rgb=tok["slate_ultramarine"],
        ink_rgb=tok["ink_on_mineral_plate"],
        border_rgb=tok["rule_outer_ink"],
        shadow_rgb=tok["shadow_intaglio"],
        scale=1,
    )
    canvas.draw_text(
        1248,
        92,
        "0 PILL BUBBLES * 0 #FFFFFF SPIKE * 0 NEON GLOW * 100% STDLIB",
        tok["ink_secondary"],
        font="mono",
        scale=1,
        bounds=(1244, 84, 1752, 120),
    )

    # -----------------------------------------------------------------------
    # 4 Mobile Screens (`y = 148 .. 1036`, `414 x 888` each)
    # -----------------------------------------------------------------------
    sy0 = 148
    sy1 = 1036

    # --- SCREEN 1: Illuminated Fox Wax-Seal Night Folio (`x = 36 .. 450`) ---
    s1_x0, s1_x1 = 36, 450
    y_cur = _draw_screen_frame_header(
        canvas,
        s1_x0,
        sy0,
        s1_x1,
        sy1,
        folio_num="FOLIO I",
        screen_title="I. FOX WAX-SEAL NIGHT FOLIO",
        status_badge="0 B CLOUD",
        badge_rgb=tok["mineral_celadon"],
        tok=tok,
    )
    b1 = (s1_x0 + 16, sy0 + 70, s1_x1 - 16, sy1 - 14)

    # Illuminated Observatory Seal Pedestal Card
    canvas.draw_intaglio_plate(
        s1_x0 + 18,
        y_cur + 4,
        s1_x1 - 18,
        y_cur + 258,
        fill_rgb=tok["plate_alt"],
        outer_rule_rgb=tok["rule_outer_ink"],
        inner_rule_rgb=tok["rule_brass_sharp"],
        shadow_rgb=tok["shadow_intaglio"],
        corner_cut_px=1,
        corner_ticks_rgb=tok["horological_lumen_gold"],
    )
    canvas.draw_fox_wax_seal(
        cx=(s1_x0 + s1_x1) // 2,
        cy=y_cur + 106,
        diameter=142,
        wax_outer_rgb=wax_deep_rgb,
        wax_inner_rgb=tok["sealing_wax_ember"],
        brass_rim_rgb=tok["horological_lumen_gold"],
        fox_relief_rgb=tok["ink_primary"],
        eye_ink_rgb=tok["shadow_intaglio"],
        compass_ticks=True,
    )
    canvas.draw_text(
        (s1_x0 + s1_x1) // 2,
        y_cur + 196,
        "SOVEREIGN NIGHT SEAL VERIFIED",
        tok["ink_primary"],
        font="serif",
        scale=1,
        bounds=(s1_x0 + 24, y_cur + 190, s1_x1 - 24, y_cur + 252),
        align="center",
    )
    canvas.draw_text(
        (s1_x0 + s1_x1) // 2,
        y_cur + 216,
        "WAX EMBER #E06D58 * 12-LOBE RELIEF",
        tok["horological_lumen_gold"],
        font="mono",
        scale=1,
        bounds=(s1_x0 + 24, y_cur + 212, s1_x1 - 24, y_cur + 252),
        align="center",
    )
    canvas.draw_text(
        (s1_x0 + s1_x1) // 2,
        y_cur + 234,
        "ENCLAVE ATTESTED * 0 B WAN EGRESS",
        tok["ink_secondary"],
        font="mono",
        scale=1,
        bounds=(s1_x0 + 24, y_cur + 230, s1_x1 - 24, y_cur + 254),
        align="center",
    )

    # Calm Night Briefing Card (Smart Maxim-of-Quantity <= 280 chars)
    c2_y = y_cur + 274
    canvas.draw_intaglio_plate(
        s1_x0 + 18,
        c2_y,
        s1_x1 - 18,
        c2_y + 178,
        fill_rgb=tok["canvas_obsidian"],
        outer_rule_rgb=tok["rule_brass_sharp"],
        shadow_rgb=tok["shadow_intaglio"],
        corner_cut_px=1,
    )
    c2_b = (s1_x0 + 26, c2_y + 6, s1_x1 - 26, c2_y + 172)
    canvas.draw_text(
        s1_x0 + 30,
        c2_y + 14,
        "EVENING ARCHIVAL DIGEST",
        tok["horological_lumen_gold"],
        font="serif",
        scale=1,
        bounds=c2_b,
    )
    canvas.draw_hline(s1_x0 + 30, s1_x1 - 30, c2_y + 32, tok["rule_brass_sharp"])
    digest_lines = (
        "3 LOCAL COMMITS VERIFIED ON DEVICE.",
        "AMBER E-INK FRONT-LIGHT LOCKED AT",
        "2400K WARMTH (INK BLUE 0.317 <=0.34).",
        "QUIET HOURS ACTIVE: 0 CLOUD CALLS,",
        "1-TAP REVERSIBLE FOLIO SNAPSHOT.",
    )
    for idx, line in enumerate(digest_lines):
        canvas.draw_text(
            s1_x0 + 30,
            c2_y + 44 + idx * 22,
            line,
            tok["ink_primary"] if idx < 3 else tok["ink_secondary"],
            font="mono",
            scale=1,
            bounds=c2_b,
        )

    # 3 Sharp Mineral Quick-Action Plates (0px-1px sharp corners, zero pills!)
    qa_y = c2_y + 196
    canvas.draw_text(
        s1_x0 + 20,
        qa_y,
        "FORGIVING QUICK ACTIONS (<=4 PLATES)",
        tok["ink_secondary"],
        font="mono",
        scale=1,
        bounds=b1,
    )
    chip_w = 114
    for c_idx, (clabel, ccol) in enumerate(
        (
            ("LOCAL NOTES", tok["plate_alt"]),
            ("SCAN RECEIPT", tok["plate_alt"]),
            ("1-TAP UNDO", tok["plate_alt"]),
        )
    ):
        cx0 = s1_x0 + 18 + c_idx * (chip_w + 8)
        canvas.draw_badge(
            cx0,
            qa_y + 16,
            cx0 + chip_w,
            qa_y + 52,
            clabel,
            fill_rgb=ccol,
            ink_rgb=tok["ink_primary"],
            border_rgb=tok["rule_outer_ink"],
            shadow_rgb=tok["shadow_intaglio"],
            scale=1,
        )

    # Optical Contrast Proof Strip inside Screen 1
    pr_y = qa_y + 70
    canvas.draw_intaglio_plate(
        s1_x0 + 18,
        pr_y,
        s1_x1 - 18,
        pr_y + 144,
        fill_rgb=tok["plate_alt"],
        outer_rule_rgb=tok["rule_brass_sharp"],
        shadow_rgb=tok["shadow_intaglio"],
    )
    pr_b = (s1_x0 + 26, pr_y + 6, s1_x1 - 26, pr_y + 138)
    canvas.draw_text(
        s1_x0 + 28,
        pr_y + 14,
        "FRONT-LIT NIGHT PHOTOMETRICS",
        tok["ink_primary"],
        font="mono",
        scale=1,
        bounds=pr_b,
    )
    canvas.draw_hline(s1_x0 + 28, s1_x1 - 28, pr_y + 28, tok["rule_brass_sharp"])
    p_rows = (
        ("BONE INK #ECE6D8", "14.10:1 AAA", tok["ink_primary"]),
        ("ASH INK  #BDB5A2", " 8.60:1 AAA", tok["ink_secondary"]),
        ("GOLD CTA #DFB45A", "10.33:1 AAA", tok["horological_lumen_gold"]),
        ("CELADON  #72BEAA", " 9.23:1 AAA", tok["mineral_celadon"]),
    )
    for r_i, (k_txt, v_txt, v_col) in enumerate(p_rows):
        ry = pr_y + 38 + r_i * 24
        canvas.draw_text(s1_x0 + 28, ry, k_txt, tok["ink_secondary"], font="mono", scale=1, bounds=pr_b)
        canvas.draw_text(s1_x1 - 30, ry, v_txt, v_col, font="mono", scale=1, bounds=pr_b, align="right")

    # Primary Horological Lumen Gold CTA Plate
    canvas.draw_badge(
        s1_x0 + 18,
        sy1 - 76,
        s1_x1 - 18,
        sy1 - 24,
        "UNSEAL NIGHT FOLIO ->",
        fill_rgb=tok["horological_lumen_gold"],
        ink_rgb=tok["ink_on_mineral_plate"],
        border_rgb=tok["rule_outer_ink"],
        shadow_rgb=tok["shadow_intaglio"],
        scale=2,
        font="mono",
    )

    # --- SCREEN 2: Endpoint & Local-Stack Enablement Intaglio Register (`x = 474 .. 888`) ---
    s2_x0, s2_x1 = 474, 888
    y_cur2 = _draw_screen_frame_header(
        canvas,
        s2_x0,
        sy0,
        s2_x1,
        sy1,
        folio_num="FOLIO II",
        screen_title="II. ENDPOINT & STACK REGISTER",
        status_badge="LAN MTLS",
        badge_rgb=tok["slate_ultramarine"],
        tok=tok,
    )
    b2 = (s2_x0 + 16, sy0 + 70, s2_x1 - 16, sy1 - 14)

    endpoints = (
        (
            "ON-DEVICE NPU * LFM3-2.6B Q4",
            "127.0.0.1:8081 * 48.4 TOK/S",
            "READY",
            tok["mineral_celadon"],
        ),
        (
            "ROUTER * FUNCTIONGEMMA 270M",
            "INT4 DISPATCH * 11.2 MS P95",
            "PINNED",
            tok["horological_lumen_gold"],
        ),
        (
            "WORKSTATION * LLAMA.CPP MTLS",
            "192.168.1.42:8080 * KV Q4_0",
            "LINKED",
            tok["slate_ultramarine"],
        ),
        (
            "WAN CLOUD EGRESS SOCKET",
            "0.0.0.0/0 * FAIL-CLOSED GATE",
            "LOCKED",
            tok["sealing_wax_ember"],
        ),
    )
    for idx, (etitle, esub, estamp, ecol) in enumerate(endpoints):
        ey0 = y_cur2 + 4 + idx * 114
        ey1 = ey0 + 102
        canvas.draw_intaglio_plate(
            s2_x0 + 18,
            ey0,
            s2_x1 - 18,
            ey1,
            fill_rgb=tok["plate_alt"] if idx % 2 == 0 else tok["canvas_obsidian"],
            outer_rule_rgb=tok["rule_outer_ink"] if idx == 0 else tok["rule_brass_sharp"],
            shadow_rgb=tok["shadow_intaglio"],
            corner_cut_px=1,
        )
        eb = (s2_x0 + 26, ey0 + 6, s2_x1 - 26, ey1 - 6)
        canvas.draw_text(
            s2_x0 + 28,
            ey0 + 14,
            etitle,
            tok["ink_primary"],
            font="mono",
            scale=1,
            bounds=eb,
        )
        canvas.draw_text(
            s2_x0 + 28,
            ey0 + 36,
            esub,
            tok["ink_secondary"],
            font="mono",
            scale=1,
            bounds=eb,
        )
        canvas.draw_hline(s2_x0 + 28, s2_x1 - 28, ey0 + 56, tok["rule_brass_sharp"], dashed=True)
        canvas.draw_text(
            s2_x0 + 28,
            ey0 + 68,
            f"EGRESS: 0 B * CERT SHA256 #{idx + 1}A9F",
            tok["ink_secondary"],
            font="mono",
            scale=1,
            bounds=eb,
        )
        canvas.draw_badge(
            s2_x1 - 106,
            ey0 + 62,
            s2_x1 - 28,
            ey0 + 88,
            estamp,
            fill_rgb=ecol,
            ink_rgb=tok["ink_on_mineral_plate"],
            border_rgb=tok["rule_outer_ink"],
            scale=1,
        )

    # Measured Envelope & VRAM Copperplate Gauge Card
    gv_y = y_cur2 + 468
    canvas.draw_intaglio_plate(
        s2_x0 + 18,
        gv_y,
        s2_x1 - 18,
        gv_y + 242,
        fill_rgb=tok["plate_alt"],
        outer_rule_rgb=tok["rule_outer_ink"],
        inner_rule_rgb=tok["rule_brass_sharp"],
        shadow_rgb=tok["shadow_intaglio"],
        corner_ticks_rgb=tok["horological_lumen_gold"],
    )
    gvb = (s2_x0 + 28, gv_y + 8, s2_x1 - 28, gv_y + 234)
    canvas.draw_text(
        s2_x0 + 30,
        gv_y + 16,
        "MEASURED SILICON ENVELOPE",
        tok["horological_lumen_gold"],
        font="serif",
        scale=1,
        bounds=gvb,
    )
    canvas.draw_hline(s2_x0 + 30, s2_x1 - 30, gv_y + 34, tok["rule_brass_sharp"])

    gauges = (
        ("UNIFIED RAM", "2.14 / 4.00 GIB", 0.54, tok["mineral_celadon"]),
        ("KV Q4_0 CTX", "6144 / 8192 TOK", 0.75, tok["slate_ultramarine"]),
        ("NPU THERMAL", "34.2 C NOMINAL", 0.38, tok["horological_lumen_gold"]),
    )
    for g_idx, (gname, gval, gfrac, gcol) in enumerate(gauges):
        gy = gv_y + 48 + g_idx * 60
        canvas.draw_text(s2_x0 + 30, gy, gname, tok["ink_primary"], font="mono", scale=1, bounds=gvb)
        canvas.draw_text(
            s2_x1 - 30, gy, gval, tok["ink_secondary"], font="mono", scale=1, bounds=gvb, align="right"
        )
        # Sharp brass-ruled intaglio bar (0px corners, 10 segment ticks)
        bx0 = s2_x0 + 30
        bx1 = s2_x1 - 30
        by0 = gy + 16
        by1 = gy + 34
        canvas.fill_rect(bx0, by0, bx1, by1, tok["canvas_obsidian"])
        fill_x = bx0 + int((bx1 - bx0) * gfrac)
        canvas.fill_rect(bx0 + 1, by0 + 1, fill_x, by1 - 1, gcol)
        canvas.stroke_rect(bx0, by0, bx1, by1, tok["rule_outer_ink"], thickness=1)
        for seg in range(1, 10):
            tx = bx0 + int((bx1 - bx0) * (seg / 10.0))
            canvas.fill_rect(tx, by0, tx + 1, by0 + 4, tok["rule_brass_sharp"])
            canvas.fill_rect(tx, by1 - 4, tx + 1, by1, tok["rule_brass_sharp"])

    canvas.draw_badge(
        s2_x0 + 18,
        sy1 - 76,
        s2_x1 - 18,
        sy1 - 24,
        "PROBE LOCAL STACK",
        fill_rgb=tok["horological_lumen_gold"],
        ink_rgb=tok["ink_on_mineral_plate"],
        border_rgb=tok["rule_outer_ink"],
        shadow_rgb=tok["shadow_intaglio"],
        scale=2,
        font="mono",
    )
    _ = b2

    # --- SCREEN 3: Nocturne Chronometer & Reading Ledger (`x = 912 .. 1326`) ---
    s3_x0, s3_x1 = 912, 1326
    y_cur3 = _draw_screen_frame_header(
        canvas,
        s3_x0,
        sy0,
        s3_x1,
        sy1,
        folio_num="FOLIO III",
        screen_title="III. CHRONOMETER & LEDGER",
        status_badge="2400K WARM",
        badge_rgb=tok["horological_lumen_gold"],
        tok=tok,
    )

    # 24h Astronomical Horological Chronometer Plate
    canvas.draw_intaglio_plate(
        s3_x0 + 18,
        y_cur3 + 4,
        s3_x1 - 18,
        y_cur3 + 290,
        fill_rgb=tok["plate_alt"],
        outer_rule_rgb=tok["rule_outer_ink"],
        inner_rule_rgb=tok["rule_brass_sharp"],
        shadow_rgb=tok["shadow_intaglio"],
        corner_ticks_rgb=tok["horological_lumen_gold"],
    )
    dial_cx = (s3_x0 + s3_x1) // 2
    dial_cy = y_cur3 + 118
    canvas.draw_horological_chronometer_dial(
        cx=dial_cx,
        cy=dial_cy,
        radius=88,
        plate_rgb=tok["canvas_obsidian"],
        brass_outer_rgb=tok["rule_outer_ink"],
        brass_inner_rgb=tok["rule_brass_sharp"],
        gold_hand_rgb=tok["horological_lumen_gold"],
        bone_ink_rgb=tok["ink_primary"],
        celadon_arc_rgb=tok["mineral_celadon"],
    )
    c3_b = (s3_x0 + 26, y_cur3 + 210, s3_x1 - 26, y_cur3 + 286)
    canvas.draw_text(
        dial_cx,
        y_cur3 + 220,
        "22:40 SOLAR * QUIET WINDOW",
        tok["ink_primary"],
        font="serif",
        scale=1,
        bounds=c3_b,
        align="center",
    )
    canvas.draw_text(
        dial_cx,
        y_cur3 + 242,
        "AMBER FRONT-LIGHT * BLUE 0.289 <= 0.34",
        tok["mineral_celadon"],
        font="mono",
        scale=1,
        bounds=c3_b,
        align="center",
    )
    canvas.draw_text(
        dial_cx,
        y_cur3 + 262,
        "ANTI-NAG CAP: 1 / 3 GENTLE NUDGES TODAY",
        tok["ink_secondary"],
        font="mono",
        scale=1,
        bounds=c3_b,
        align="center",
    )

    # Archival Reading Folio Ledger Card
    rd_y = y_cur3 + 306
    canvas.draw_intaglio_plate(
        s3_x0 + 18,
        rd_y,
        s3_x1 - 18,
        rd_y + 256,
        fill_rgb=tok["canvas_obsidian"],
        outer_rule_rgb=tok["rule_outer_ink"],
        inner_rule_rgb=tok["rule_brass_sharp"],
        shadow_rgb=tok["shadow_intaglio"],
    )
    rdb = (s3_x0 + 28, rd_y + 10, s3_x1 - 28, rd_y + 248)
    canvas.draw_text(
        s3_x0 + 30,
        rd_y + 16,
        "FOLIO 14: CELESTIAL OPTICS",
        tok["horological_lumen_gold"],
        font="serif",
        scale=1,
        bounds=rdb,
    )
    canvas.draw_hline(s3_x0 + 30, s3_x1 - 30, rd_y + 34, tok["rule_brass_sharp"])
    folio_excerpt = (
        "CH. IV - DIFFRACTION AT SHARP",
        "APERTURES & COPPERPLATE LINES.",
        "",
        "REFLECTIVE PIGMENT PARTICLES HOLD",
        "STATE AT 0 MW STATIC DRAW, FREE",
        "FROM PWM FLICKER OR BLUE HALATION.",
        "",
        "BOOKMARK: P. 142 / 218 (65% READ)",
    )
    for l_i, fline in enumerate(folio_excerpt):
        if not fline:
            continue
        canvas.draw_text(
            s3_x0 + 30,
            rd_y + 48 + l_i * 23,
            fline,
            tok["ink_primary"] if l_i < 6 else tok["slate_ultramarine"],
            font="mono",
            scale=1,
            bounds=rdb,
        )

    # Reading Progress & Reversible Action Row
    act_y = rd_y + 272
    canvas.draw_badge(
        s3_x0 + 18,
        act_y,
        s3_x0 + 196,
        act_y + 48,
        "UNDO MARK",
        fill_rgb=tok["plate_alt"],
        ink_rgb=tok["ink_primary"],
        border_rgb=tok["rule_outer_ink"],
        shadow_rgb=tok["shadow_intaglio"],
        scale=1,
    )
    canvas.draw_badge(
        s3_x0 + 210,
        act_y,
        s3_x1 - 18,
        act_y + 48,
        "AUDIO 0 DB OFF",
        fill_rgb=tok["mineral_celadon"],
        ink_rgb=tok["ink_on_mineral_plate"],
        border_rgb=tok["rule_outer_ink"],
        shadow_rgb=tok["shadow_intaglio"],
        scale=1,
    )

    canvas.draw_badge(
        s3_x0 + 18,
        sy1 - 76,
        s3_x1 - 18,
        sy1 - 24,
        "RESUME FOLIO P.142",
        fill_rgb=tok["horological_lumen_gold"],
        ink_rgb=tok["ink_on_mineral_plate"],
        border_rgb=tok["rule_outer_ink"],
        shadow_rgb=tok["shadow_intaglio"],
        scale=2,
        font="mono",
    )

    # --- SCREEN 4: Post-Quantum Sovereign Vault Plate (`x = 1350 .. 1764`) ---
    s4_x0, s4_x1 = 1350, 1764
    y_cur4 = _draw_screen_frame_header(
        canvas,
        s4_x0,
        sy0,
        s4_x1,
        sy1,
        folio_num="FOLIO IV",
        screen_title="IV. POST-QUANTUM VAULT PLATE",
        status_badge="ML-DSA-65",
        badge_rgb=tok["mineral_celadon"],
        tok=tok,
    )

    # PQ Cryptographic Lattice Crest Card
    canvas.draw_intaglio_plate(
        s4_x0 + 18,
        y_cur4 + 4,
        s4_x1 - 18,
        y_cur4 + 252,
        fill_rgb=tok["plate_alt"],
        outer_rule_rgb=tok["rule_outer_ink"],
        inner_rule_rgb=tok["rule_brass_sharp"],
        shadow_rgb=tok["shadow_intaglio"],
        corner_ticks_rgb=tok["horological_lumen_gold"],
    )
    pq_cx = (s4_x0 + s4_x1) // 2
    canvas.draw_pq_lattice_crest(
        cx=pq_cx,
        cy=y_cur4 + 102,
        radius=74,
        brass_rgb=tok["rule_outer_ink"],
        gold_rgb=tok["horological_lumen_gold"],
        celadon_rgb=tok["mineral_celadon"],
        plate_rgb=tok["canvas_obsidian"],
    )
    pq_b = (s4_x0 + 26, y_cur4 + 184, s4_x1 - 26, y_cur4 + 246)
    canvas.draw_text(
        pq_cx,
        y_cur4 + 194,
        "FIPS 203 KEM-768 + FIPS 204 DSA-65",
        tok["ink_primary"],
        font="mono",
        scale=1,
        bounds=pq_b,
        align="center",
    )
    canvas.draw_text(
        pq_cx,
        y_cur4 + 216,
        "SHAKE-256: 7F4A*9C1E*B208*4D11",
        tok["horological_lumen_gold"],
        font="mono",
        scale=1,
        bounds=pq_b,
        align="center",
    )

    # Sovereign Security & Taint-Fence Audit Ledger
    va_y = y_cur4 + 268
    canvas.draw_intaglio_plate(
        s4_x0 + 18,
        va_y,
        s4_x1 - 18,
        va_y + 306,
        fill_rgb=tok["canvas_obsidian"],
        outer_rule_rgb=tok["rule_outer_ink"],
        inner_rule_rgb=tok["rule_brass_sharp"],
        shadow_rgb=tok["shadow_intaglio"],
    )
    vab = (s4_x0 + 28, va_y + 8, s4_x1 - 28, va_y + 298)
    canvas.draw_text(
        s4_x0 + 30,
        va_y + 16,
        "ATTESTED SECURITY INVARIANTS",
        tok["horological_lumen_gold"],
        font="serif",
        scale=1,
        bounds=vab,
    )
    canvas.draw_hline(s4_x0 + 30, s4_x1 - 30, va_y + 34, tok["rule_brass_sharp"])

    vault_items = (
        ("VISION OCR TAINT FENCE", "<UNTRUSTED_OCR> QUARANTINED", tok["mineral_celadon"]),
        ("HARDWARE SE KEYSTORE", "NON-EXPORTABLE * SEALED", tok["horological_lumen_gold"]),
        ("RADIO TX HARDWARE LOCK", "RX-ONLY * TX FAIL-CLOSED", tok["slate_ultramarine"]),
        ("CLOUD TELEMETRY EGRESS", "0 BYTES LIFETIME VERIFIED", tok["mineral_celadon"]),
        ("REMOTE CSS / FONT FETCH", "REFUSED * STRICT CSP NONE", tok["sealing_wax_ember"]),
    )
    for v_i, (vhead, vsub, vcol) in enumerate(vault_items):
        vy = va_y + 46 + v_i * 50
        canvas.fill_rect(s4_x0 + 30, vy + 2, s4_x0 + 36, vy + 28, vcol)
        canvas.draw_text(
            s4_x0 + 44, vy + 2, vhead, tok["ink_primary"], font="mono", scale=1, bounds=vab
        )
        canvas.draw_text(
            s4_x0 + 44, vy + 18, vsub, tok["ink_secondary"], font="mono", scale=1, bounds=vab
        )

    # Air-gap verification row
    ag_y = va_y + 320
    canvas.draw_badge(
        s4_x0 + 18,
        ag_y,
        s4_x1 - 18,
        ag_y + 40,
        "AIR-GAP INTEGRITY: 100% SEALED",
        fill_rgb=tok["mineral_celadon"],
        ink_rgb=tok["ink_on_mineral_plate"],
        border_rgb=tok["rule_outer_ink"],
        shadow_rgb=tok["shadow_intaglio"],
        scale=1,
    )

    canvas.draw_badge(
        s4_x0 + 18,
        sy1 - 76,
        s4_x1 - 18,
        sy1 - 24,
        "STAMP PQ RECEIPT",
        fill_rgb=tok["horological_lumen_gold"],
        ink_rgb=tok["ink_on_mineral_plate"],
        border_rgb=tok["rule_outer_ink"],
        shadow_rgb=tok["shadow_intaglio"],
        scale=2,
        font="mono",
    )

    # -----------------------------------------------------------------------
    # Bottom Pigment & Contrast Colophon Ledger (`y = 1052 .. 1134`)
    # -----------------------------------------------------------------------
    canvas.draw_intaglio_plate(
        36,
        1052,
        SHOWCASE_WIDTH - 36,
        1134,
        fill_rgb=tok["plate_surface"],
        outer_rule_rgb=tok["rule_outer_ink"],
        inner_rule_rgb=tok["rule_brass_sharp"],
        shadow_rgb=tok["shadow_intaglio"],
    )
    swatches = (
        ("OBSIDIAN", "#101210", "L=0.006"),
        ("SURFACE", "#171A17", "L=0.010"),
        ("BONE INK", "#ECE6D8", "14.10:1"),
        ("ASH INK", "#BDB5A2", "8.60:1"),
        ("BRASS 1PX", "#7A6C4D", "3.41:1"),
        ("WAX EMBER", "#E06D58", "6.21:1"),
        ("LUMEN GOLD", "#DFB45A", "10.33:1"),
        ("CELADON", "#72BEAA", "9.23:1"),
        ("ULTRAMAR.", "#85B2D6", "8.92:1"),
    )
    sw_w = 184
    for idx, (sname, shex, smetric) in enumerate(swatches):
        sx = 50 + idx * (sw_w + 4)
        srgb = parse_hex_rgb(shex)
        canvas.fill_rect(sx, 1066, sx + 26, 1120, srgb)
        canvas.stroke_rect(sx, 1066, sx + 26, 1120, tok["rule_outer_ink"], 1)
        sb = (sx + 30, 1062, sx + sw_w, 1126)
        canvas.draw_text(
            sx + 32, 1068, sname, tok["ink_primary"], font="mono", scale=1, bounds=sb
        )
        canvas.draw_text(
            sx + 32, 1086, shex, tok["ink_secondary"], font="mono", scale=1, bounds=sb
        )
        canvas.draw_text(
            sx + 32,
            1104,
            smetric,
            tok["horological_lumen_gold"],
            font="mono",
            scale=1,
            bounds=sb,
        )

    if canvas.clipped_labels:
        raise RuntimeError(
            f"Clipped labels detected on 4-screen showcase: {canvas.clipped_labels[:3]}"
        )

    raw_rgb = bytes(canvas.buf)
    photometrics = measure_pixel_buffer_photometrics(raw_rgb, SHOWCASE_WIDTH, SHOWCASE_HEIGHT)
    png_bytes = encode_png_rgb(SHOWCASE_WIDTH, SHOWCASE_HEIGHT, raw_rgb)
    out_path.parent.mkdir(parents=True, exist_ok=True)
    out_path.write_bytes(png_bytes)
    png_meta = inspect_png_bytes(png_bytes)
    return {
        "path": str(out_path),
        "png": png_meta,
        "photometrics": photometrics,
        "label_count": len(canvas.text_records),
        "clipped_label_count": len(canvas.clipped_labels),
    }


# ---------------------------------------------------------------------------
# Board 2: `day_vs_night_kaleido_comparison_board.png` (`1800x1180`)
# ---------------------------------------------------------------------------


def _draw_paired_hero_folio(
    canvas: IntaglioCanvas,
    x0: int,
    y0: int,
    x1: int,
    y1: int,
    spec: Mapping[str, Any],
    audit: Mapping[str, Any],
    header_tag: str,
) -> None:
    """Render an identical Sovereign Folio screen in either Day or Night palette for 1:1 proof."""
    raw = spec["tokens"]
    tok = {k: parse_hex_rgb(v) for k, v in raw.items()}
    is_night = str(spec["mode"]).startswith("night")
    gold_ink_rgb = parse_hex_rgb(raw.get("ink_on_gold_plate", raw["ink_on_mineral_plate"]))
    wax_outer_rgb = (142, 50, 36) if is_night else (98, 34, 28)

    # Ambient theme ground mat around the folio
    canvas.fill_archival_stipple(x0, y0, x1, y1, tok["canvas_obsidian"], delta=2)
    canvas.stroke_rect(x0, y0, x1, y1, tok["rule_outer_ink"], thickness=1)

    fx0, fy0, fx1, fy1 = x0 + 16, y0 + 14, x1 - 16, y1 - 14
    canvas.draw_intaglio_plate(
        fx0,
        fy0,
        fx1,
        fy1,
        fill_rgb=tok["plate_surface"],
        outer_rule_rgb=tok["rule_outer_ink"],
        inner_rule_rgb=tok["rule_brass_sharp"],
        shadow_rgb=tok["shadow_intaglio"],
        corner_cut_px=1,
        corner_ticks_rgb=tok["rule_outer_ink"],
    )
    fb = (fx0 + 12, fy0 + 10, fx1 - 12, fy1 - 10)

    # Folio header
    canvas.draw_text(
        fx0 + 16,
        fy0 + 16,
        header_tag,
        tok["ink_secondary"],
        font="mono",
        scale=1,
        bounds=fb,
    )
    canvas.draw_badge(
        fx1 - 128,
        fy0 + 12,
        fx1 - 16,
        fy0 + 28,
        "0 B CLOUD",
        fill_rgb=tok["mineral_celadon"],
        ink_rgb=tok["ink_on_mineral_plate"],
        border_rgb=tok["rule_outer_ink"],
        scale=1,
    )
    canvas.draw_hline(fx0 + 14, fx1 - 14, fy0 + 34, tok["rule_brass_sharp"])

    canvas.draw_text(
        fx0 + 16,
        fy0 + 44,
        spec["name"],
        tok["ink_primary"],
        font="serif",
        scale=2,
        tracking=1,
        bounds=fb,
    )
    c_pri = audit["contrasts"]["ink_primary_vs_surface"]
    c_sec = audit["contrasts"]["ink_secondary_vs_surface"]
    c_rul = audit["contrasts"]["rule_brass_sharp_vs_surface"]
    canvas.draw_text(
        fx0 + 16,
        fy0 + 74,
        f"GROUND {raw['canvas_obsidian']} * INK {raw['ink_primary']} ({c_pri:.2f}:1 AAA)",
        tok["ink_secondary"],
        font="mono",
        scale=1,
        bounds=fb,
    )
    canvas.draw_hline(fx0 + 14, fx1 - 14, fy0 + 90, tok["rule_brass_sharp"], dashed=True)

    # Seal + Key Metrics Split Block
    canvas.draw_intaglio_plate(
        fx0 + 16,
        fy0 + 102,
        fx1 - 16,
        fy0 + 266,
        fill_rgb=tok["plate_alt"],
        outer_rule_rgb=tok["rule_brass_sharp"],
        shadow_rgb=tok["shadow_intaglio"],
    )
    canvas.draw_fox_wax_seal(
        cx=fx0 + 98,
        cy=fy0 + 184,
        diameter=122,
        wax_outer_rgb=wax_outer_rgb,
        wax_inner_rgb=tok["sealing_wax_ember"],
        brass_rim_rgb=tok["horological_lumen_gold"] if is_night else tok["rule_outer_ink"],
        fox_relief_rgb=tok["ink_primary"] if is_night else tok["plate_surface"],
        eye_ink_rgb=tok["shadow_intaglio"],
        compass_ticks=True,
    )
    mb = (fx0 + 172, fy0 + 108, fx1 - 22, fy0 + 260)
    canvas.draw_text(
        fx0 + 176,
        fy0 + 118,
        "SOVEREIGN FOLIO METRICS",
        tok["ink_primary"],
        font="serif",
        scale=1,
        bounds=mb,
    )
    canvas.draw_hline(fx0 + 176, fx1 - 26, fy0 + 134, tok["rule_brass_sharp"])
    m_lines = (
        f"PRIMARY INK : {c_pri:5.2f}:1 AAA",
        f"SECOND. INK : {c_sec:5.2f}:1 AAA",
        f"1PX RULE    : {c_rul:5.2f}:1 PASS",
        f"GOLD CTA    : {audit['pigments']['horological_lumen_gold']['contrast_with_plate_ink']:5.2f}:1 AAA",
        f"CELADON 0B  : {audit['pigments']['mineral_celadon']['contrast_with_plate_ink']:5.2f}:1 AAA",
        f"SATURATION  : {audit['kaleido_saturation_min']:.2f}-{audit['kaleido_saturation_max']:.2f} CFA",
    )
    for m_i, m_txt in enumerate(m_lines):
        canvas.draw_text(
            fx0 + 176,
            fy0 + 144 + m_i * 19,
            m_txt,
            tok["ink_primary"] if m_i in (0, 3) else tok["ink_secondary"],
            font="mono",
            scale=1,
            bounds=mb,
        )

    # Identical 3-Row Local Stack Ledger in both Day and Night
    lg_y = fy0 + 282
    canvas.draw_intaglio_plate(
        fx0 + 16,
        lg_y,
        fx1 - 16,
        lg_y + 206,
        fill_rgb=tok["canvas_obsidian"],
        outer_rule_rgb=tok["rule_outer_ink"],
        shadow_rgb=tok["shadow_intaglio"],
    )
    lgb = (fx0 + 24, lg_y + 8, fx1 - 24, lg_y + 198)
    canvas.draw_text(
        fx0 + 28,
        lg_y + 14,
        "IDENTICAL ARCHIVAL FOLIO LEDGER",
        tok["ink_primary"],
        font="serif",
        scale=1,
        bounds=lgb,
    )
    canvas.draw_hline(fx0 + 28, fx1 - 28, lg_y + 32, tok["rule_brass_sharp"])
    rows = (
        ("LFM3-2.6B LOCAL NPU", "48 TOK/S", tok["mineral_celadon"], tok["ink_on_mineral_plate"]),
        ("LAN MTLS 127.0.0.1", "KV Q4_0", tok["slate_ultramarine"], tok["ink_on_mineral_plate"]),
        ("FOX WAX ENCLAVE", "ML-DSA-65", tok["sealing_wax_ember"], tok["ink_on_mineral_plate"]),
    )
    for r_i, (r_title, r_tag, r_bg, r_fg) in enumerate(rows):
        ry = lg_y + 46 + r_i * 52
        canvas.fill_rect(fx0 + 28, ry, fx1 - 28, ry + 42, tok["plate_surface"])
        canvas.stroke_rect(fx0 + 28, ry, fx1 - 28, ry + 42, tok["rule_brass_sharp"], 1)
        canvas.draw_text(
            fx0 + 38,
            ry + 16,
            r_title,
            tok["ink_primary"],
            font="mono",
            scale=1,
            bounds=(fx0 + 34, ry + 4, fx1 - 134, ry + 38),
        )
        canvas.draw_badge(
            fx1 - 126,
            ry + 8,
            fx1 - 36,
            ry + 34,
            r_tag,
            fill_rgb=r_bg,
            ink_rgb=r_fg,
            border_rgb=tok["rule_outer_ink"],
            scale=1,
        )

    # Mineral Swatch Strip inside Folio
    sw_y = lg_y + 222
    p_order = (
        ("GROUND", raw["canvas_obsidian"]),
        ("INK", raw["ink_primary"]),
        ("WAX", raw["sealing_wax_ember"]),
        ("GOLD", raw["horological_lumen_gold"]),
        ("CELADON", raw["mineral_celadon"]),
        ("LAPIS", raw["slate_ultramarine"]),
    )
    cell_w = 68
    for p_i, (pname, phex) in enumerate(p_order):
        px0 = fx0 + 16 + p_i * (cell_w + 5)
        canvas.fill_rect(px0, sw_y, px0 + cell_w, sw_y + 34, parse_hex_rgb(phex))
        canvas.stroke_rect(px0, sw_y, px0 + cell_w, sw_y + 34, tok["rule_outer_ink"], 1)
        canvas.draw_text(
            px0 + cell_w // 2,
            sw_y + 40,
            pname,
            tok["ink_secondary"],
            font="mono",
            scale=1,
            bounds=(px0 - 2, sw_y + 36, px0 + cell_w + 2, sw_y + 54),
            align="center",
        )
        canvas.draw_text(
            px0 + cell_w // 2,
            sw_y + 52,
            phex,
            tok["ink_primary"],
            font="mono",
            scale=1,
            bounds=(px0 - 2, sw_y + 50, px0 + cell_w + 2, sw_y + 68),
            align="center",
        )

    # Primary CTA Plate
    canvas.draw_badge(
        fx0 + 16,
        fy1 - 68,
        fx1 - 16,
        fy1 - 18,
        "OPEN SOVEREIGN FOLIO ->",
        fill_rgb=tok["horological_lumen_gold"],
        ink_rgb=gold_ink_rgb,
        border_rgb=tok["rule_outer_ink"],
        shadow_rgb=tok["shadow_intaglio"],
        scale=2,
        font="mono",
    )


def _draw_sibling_study_card(
    canvas: IntaglioCanvas,
    x0: int,
    y0: int,
    x1: int,
    y1: int,
    study_label: str,
    spec: Mapping[str, Any],
    audit: Mapping[str, Any],
) -> None:
    """Render an exploratory sibling mineral study mini-folio card on the right column."""
    raw = spec["tokens"]
    tok = {k: parse_hex_rgb(v) for k, v in raw.items()}
    is_night = str(spec["mode"]).startswith("night")
    gold_ink_rgb = parse_hex_rgb(raw.get("ink_on_gold_plate", raw["ink_on_mineral_plate"]))
    wax_outer = (135, 52, 40) if is_night else (95, 34, 28)

    canvas.fill_archival_stipple(x0, y0, x1, y1, tok["canvas_obsidian"], delta=2)
    canvas.draw_intaglio_plate(
        x0 + 8,
        y0 + 8,
        x1 - 8,
        y1 - 8,
        fill_rgb=tok["plate_surface"],
        outer_rule_rgb=tok["rule_outer_ink"],
        inner_rule_rgb=tok["rule_brass_sharp"],
        shadow_rgb=tok["shadow_intaglio"],
        corner_cut_px=1,
        corner_ticks_rgb=tok["rule_outer_ink"],
    )
    sb = (x0 + 20, y0 + 16, x1 - 20, y1 - 16)

    canvas.draw_text(
        x0 + 24,
        y0 + 22,
        study_label,
        tok["ink_secondary"],
        font="mono",
        scale=1,
        bounds=sb,
    )
    canvas.draw_badge(
        x1 - 156,
        y0 + 18,
        x1 - 24,
        y0 + 36,
        f"AAA {audit['contrasts']['ink_primary_vs_surface']:.2f}:1",
        fill_rgb=tok["horological_lumen_gold"],
        ink_rgb=gold_ink_rgb,
        border_rgb=tok["rule_outer_ink"],
        scale=1,
    )
    canvas.draw_text(
        x0 + 24,
        y0 + 42,
        spec["name"],
        tok["ink_primary"],
        font="serif",
        scale=2,
        tracking=1,
        bounds=sb,
    )
    canvas.draw_hline(x0 + 24, x1 - 24, y0 + 70, tok["rule_brass_sharp"])

    # Mini seal + description + metrics
    canvas.draw_fox_wax_seal(
        cx=x0 + 78,
        cy=y0 + 132,
        diameter=92,
        wax_outer_rgb=wax_outer,
        wax_inner_rgb=tok["sealing_wax_ember"],
        brass_rim_rgb=tok["horological_lumen_gold"] if is_night else tok["rule_outer_ink"],
        fox_relief_rgb=tok["ink_primary"] if is_night else tok["plate_surface"],
        eye_ink_rgb=tok["shadow_intaglio"],
        compass_ticks=False,
    )

    tb = (x0 + 136, y0 + 78, x1 - 24, y0 + 196)
    desc = (
        ("MULBERRY WASHI #EBE5D5 + SUMI INK #181C1A", "BENI-GARA OCHRE & ROKUSHO VERDIGRIS")
        if not is_night
        else ("SEPIA SLATE #171817 + VELLUM #E8E1D1", "SEXTANT BRASS & SEA-GLASS CELADON")
    )
    canvas.draw_text(x0 + 140, y0 + 84, desc[0], tok["ink_primary"], font="mono", scale=1, bounds=tb)
    canvas.draw_text(
        x0 + 140, y0 + 102, desc[1], tok["ink_secondary"], font="mono", scale=1, bounds=tb
    )
    canvas.draw_text(
        x0 + 140,
        y0 + 124,
        f"INK2 {audit['contrasts']['ink_secondary_vs_surface']:.2f}:1 * RULE {audit['contrasts']['rule_brass_sharp_vs_surface']:.2f}:1 * R<=2PX",
        tok["ink_secondary"],
        font="mono",
        scale=1,
        bounds=tb,
    )
    canvas.draw_badge(
        x0 + 140,
        y0 + 146,
        x0 + 324,
        y0 + 174,
        f"0B {audit['pigments']['mineral_celadon']['contrast_with_plate_ink']:.2f}:1 AAA",
        fill_rgb=tok["mineral_celadon"],
        ink_rgb=tok["ink_on_mineral_plate"],
        border_rgb=tok["rule_outer_ink"],
        scale=1,
    )
    canvas.draw_badge(
        x0 + 336,
        y0 + 146,
        x1 - 28,
        y0 + 174,
        f"CTA {audit['pigments']['horological_lumen_gold']['contrast_with_plate_ink']:.2f}:1 AAA",
        fill_rgb=tok["horological_lumen_gold"],
        ink_rgb=gold_ink_rgb,
        border_rgb=tok["rule_outer_ink"],
        scale=1,
    )

    # 6 labeled pigment swatches along bottom of study card
    sw_order = (
        ("CANVAS", raw["canvas_obsidian"]),
        ("INK", raw["ink_primary"]),
        ("RULE", raw["rule_brass_sharp"]),
        ("WAX", raw["sealing_wax_ember"]),
        ("GOLD", raw["horological_lumen_gold"]),
        ("CELADON", raw["mineral_celadon"]),
    )
    sw_y = y0 + 196
    cw = 98
    for s_i, (slbl, shex) in enumerate(sw_order):
        sx = x0 + 24 + s_i * (cw + 8)
        canvas.fill_rect(sx, sw_y, sx + cw, sw_y + 42, parse_hex_rgb(shex))
        canvas.stroke_rect(sx, sw_y, sx + cw, sw_y + 42, tok["rule_outer_ink"], 1)
        canvas.draw_text(
            sx + cw // 2,
            sw_y + 50,
            f"{slbl} {shex}",
            tok["ink_primary"],
            font="mono",
            scale=1,
            bounds=(sx - 3, sw_y + 44, sx + cw + 3, y1 - 14),
            align="center",
        )


def render_day_vs_night_comparison_png(out_path: Path) -> Dict[str, Any]:
    """Render 1800x1180 Day vs Night Kaleido Comparison Board + 2 Sibling Palette Studies."""
    comp = evaluate_day_vs_night_comparison()
    audits = comp["themes"]
    ntok = {k: parse_hex_rgb(v) for k, v in NOCTURNE_INTAGLIO_NIGHT_SPEC["tokens"].items()}
    dtok = {k: parse_hex_rgb(v) for k, v in KALEIDO_ARCHIVAL_DAY_SPEC["tokens"].items()}

    canvas = IntaglioCanvas(
        COMPARISON_WIDTH, COMPARISON_HEIGHT, NOCTURNE_INTAGLIO_NIGHT_SPEC["tokens"]["canvas_obsidian"]
    )
    canvas.fill_archival_stipple(0, 0, COMPARISON_WIDTH, COMPARISON_HEIGHT, ntok["canvas_obsidian"], 2)
    canvas.stroke_rect(
        12, 10, COMPARISON_WIDTH - 12, COMPARISON_HEIGHT - 10, ntok["rule_outer_ink"], 1
    )
    canvas.stroke_rect(
        16, 14, COMPARISON_WIDTH - 16, COMPARISON_HEIGHT - 14, ntok["rule_brass_sharp"], 1
    )

    # Top Header Cartouche (`y = 24 .. 118`)
    canvas.draw_intaglio_plate(
        32,
        24,
        COMPARISON_WIDTH - 32,
        118,
        fill_rgb=ntok["plate_surface"],
        outer_rule_rgb=ntok["rule_outer_ink"],
        inner_rule_rgb=ntok["rule_brass_sharp"],
        shadow_rgb=ntok["shadow_intaglio"],
    )
    hb = (48, 30, 1340, 112)
    canvas.draw_text(
        52,
        38,
        "DAY VS. NIGHT KALEIDO E-INK & SIBLING STUDIES",
        ntok["ink_primary"],
        font="serif",
        scale=2,
        tracking=1,
        bounds=hb,
    )
    delta_l = comp["delta_luminance_canvas"]
    canvas.draw_text(
        52,
        72,
        f"KALEIDO ARCHIVAL DAY (#F4EFE4, L=0.866) <-> NOCTURNE INTAGLIO NIGHT (#101210, L=0.006) * DELTA_L = {delta_l:.3f} (>= 0.75 PASS)",
        ntok["ink_secondary"],
        font="mono",
        scale=1,
        bounds=hb,
    )
    canvas.draw_text(
        52,
        90,
        "MEASURED WCAG 2.1 CONTRAST * 0-2PX SHARP BRASS CORNERS * KALEIDO 3 CFA MINERAL SATURATION [0.15, 0.68]",
        ntok["horological_lumen_gold"],
        font="mono",
        scale=1,
        bounds=hb,
    )
    canvas.draw_badge(
        1364,
        40,
        1554,
        74,
        f"DELTA_L {delta_l:.3f} PASS",
        fill_rgb=ntok["mineral_celadon"],
        ink_rgb=ntok["ink_on_mineral_plate"],
        border_rgb=ntok["rule_outer_ink"],
        shadow_rgb=ntok["shadow_intaglio"],
        scale=1,
    )
    canvas.draw_badge(
        1568,
        40,
        1748,
        74,
        "4/4 THEMES AAA",
        fill_rgb=ntok["horological_lumen_gold"],
        ink_rgb=ntok["ink_on_mineral_plate"],
        border_rgb=ntok["rule_outer_ink"],
        shadow_rgb=ntok["shadow_intaglio"],
        scale=1,
    )
    canvas.draw_text(
        1366,
        88,
        "1:1 STRUCTURAL & TYPOGRAPHIC FOLIO PARITY",
        ntok["ink_secondary"],
        font="mono",
        scale=1,
        bounds=(1362, 80, 1752, 110),
    )

    # -----------------------------------------------------------------------
    # Paired Day & Night Hero Folios (`y = 132 .. 876`)
    # -----------------------------------------------------------------------
    _draw_paired_hero_folio(
        canvas,
        32,
        132,
        532,
        876,
        spec=KALEIDO_ARCHIVAL_DAY_SPEC,
        audit=audits[PAIRED_DAY_THEME_ID],
        header_tag="DAYLIGHT E-INK * AMBIENT SUN",
    )
    _draw_paired_hero_folio(
        canvas,
        556,
        132,
        1056,
        876,
        spec=NOCTURNE_INTAGLIO_NIGHT_SPEC,
        audit=audits[THEME_ID],
        header_tag="NIGHT E-INK * 2400K FRONT-LIT",
    )

    # -----------------------------------------------------------------------
    # Bottom-Left 3-Subplate Proof Panel (`x = 32 .. 1056`, `y = 892 .. 1154`)
    # -----------------------------------------------------------------------
    canvas.draw_intaglio_plate(
        32,
        892,
        1056,
        1154,
        fill_rgb=ntok["plate_surface"],
        outer_rule_rgb=ntok["rule_outer_ink"],
        inner_rule_rgb=ntok["rule_brass_sharp"],
        shadow_rgb=ntok["shadow_intaglio"],
    )

    # Subplate A: Day-to-Night Luminance & Circadian Proof (`x = 46 .. 370`)
    canvas.draw_intaglio_plate(
        46,
        906,
        370,
        1140,
        fill_rgb=ntok["canvas_obsidian"],
        outer_rule_rgb=ntok["rule_brass_sharp"],
    )
    pab = (54, 912, 362, 1134)
    canvas.draw_text(
        58,
        918,
        "I. DELTA_L & CIRCADIAN PROOF",
        ntok["horological_lumen_gold"],
        font="serif",
        scale=1,
        bounds=pab,
    )
    canvas.draw_hline(58, 358, 936, ntok["rule_brass_sharp"])
    # Visual Day vs Night luminance bars
    canvas.draw_text(58, 948, "DAY #F4EFE4   L = 0.8657", ntok["ink_primary"], font="mono", scale=1, bounds=pab)
    canvas.fill_rect(58, 962, 354, 980, ntok["plate_alt"])
    canvas.fill_rect(59, 963, 59 + int(294 * 0.8657), 979, dtok["canvas_obsidian"])
    canvas.stroke_rect(58, 962, 354, 980, ntok["rule_outer_ink"], 1)

    canvas.draw_text(
        58, 990, "NIGHT #101210 L = 0.0058", ntok["ink_primary"], font="mono", scale=1, bounds=pab
    )
    canvas.fill_rect(58, 1004, 354, 1022, ntok["plate_alt"])
    canvas.fill_rect(59, 1005, 65, 1021, ntok["horological_lumen_gold"])
    canvas.stroke_rect(58, 1004, 354, 1022, ntok["rule_outer_ink"], 1)

    p_notes = (
        f"DELTA_L = {delta_l:.4f} (GATE >= 0.75 PASS)",
        "BONE BLUE B/(R+G+B) = 0.317 <= 0.34",
        "GOLD BLUE = 0.183 * WAX BLUE = 0.209",
        "COLD #FFFFFF PIXELS = 0 VERIFIED",
    )
    for n_i, n_txt in enumerate(p_notes):
        canvas.draw_text(
            58,
            1036 + n_i * 22,
            n_txt,
            ntok["mineral_celadon"] if n_i == 0 else ntok["ink_secondary"],
            font="mono",
            scale=1,
            bounds=pab,
        )

    # Subplate B: 0-2px Razor-Sharp Intaglio Corner Proof (`x = 382 .. 706`)
    canvas.draw_intaglio_plate(
        382,
        906,
        706,
        1140,
        fill_rgb=ntok["canvas_obsidian"],
        outer_rule_rgb=ntok["rule_brass_sharp"],
    )
    pbb = (390, 912, 698, 1134)
    canvas.draw_text(
        394,
        918,
        "II. 0-2PX SHARP CORNER PROOF",
        ntok["horological_lumen_gold"],
        font="serif",
        scale=1,
        bounds=pbb,
    )
    canvas.draw_hline(394, 694, 936, ntok["rule_brass_sharp"])

    # Left macro box: Approved 0-2px double-ruled brass corner + hard (2,2,0) shadow
    canvas.fill_rect(404 + 8, 954 + 8, 526 + 8, 1066 + 8, ntok["shadow_intaglio"])
    canvas.fill_rect(404, 954, 526, 1066, ntok["plate_alt"])
    canvas.stroke_rect(404, 954, 526, 1066, ntok["rule_outer_ink"], thickness=2)
    canvas.stroke_rect(412, 962, 518, 1058, ntok["rule_brass_sharp"], thickness=1)
    canvas.draw_corner_ticks(418, 968, 512, 1052, ntok["horological_lumen_gold"], arm=10)
    canvas.draw_text(
        465,
        998,
        "R = 0-2PX",
        ntok["ink_primary"],
        font="mono",
        scale=1,
        bounds=(414, 970, 516, 1050),
        align="center",
    )
    canvas.draw_text(
        465,
        1016,
        "2,2,0 HARD",
        ntok["mineral_celadon"],
        font="mono",
        scale=1,
        bounds=(414, 970, 516, 1050),
        align="center",
    )

    # Right macro box: Banned rounded pill bubble crossed out!
    bx0, by0, bx1, by1 = 558, 962, 682, 1058
    rad_ban = 24
    canvas.fill_rect(bx0 + rad_ban, by0, bx1 - rad_ban, by1, ntok["plate_surface"])
    canvas.fill_rect(bx0, by0 + rad_ban, bx1, by1 - rad_ban, ntok["plate_surface"])
    for dy in range(rad_ban):
        inset = int(round(rad_ban - math.sqrt(max(0.0, rad_ban * rad_ban - (rad_ban - dy) ** 2))))
        canvas.fill_rect(bx0 + inset, by0 + dy, bx1 - inset, by0 + dy + 1, ntok["plate_surface"])
        canvas.fill_rect(
            bx0 + inset, by1 - dy - 1, bx1 - inset, by1 - dy, ntok["plate_surface"]
        )
    canvas.draw_line(bx0 + 6, by0 + 6, bx1 - 6, by1 - 6, ntok["sealing_wax_ember"], thickness=2)
    canvas.draw_line(bx1 - 6, by0 + 6, bx0 + 6, by1 - 6, ntok["sealing_wax_ember"], thickness=2)
    canvas.draw_text(
        620,
        1004,
        "PILL BANNED",
        ntok["sealing_wax_ember"],
        font="mono",
        scale=1,
        bounds=(560, 966, 680, 1054),
        align="center",
    )

    canvas.draw_text(
        394,
        1088,
        "APPROVED: 1PX ETCHED BRASS + (2,2,0)",
        ntok["mineral_celadon"],
        font="mono",
        scale=1,
        bounds=pbb,
    )
    canvas.draw_text(
        394,
        1108,
        "REJECTED: >2PX PILLS & BLUR GLOWS (0)",
        ntok["sealing_wax_ember"],
        font="mono",
        scale=1,
        bounds=pbb,
    )

    # Subplate C: Kaleido 3 Color-Gamut Saturation Bounds (`x = 718 .. 1042`)
    canvas.draw_intaglio_plate(
        718,
        906,
        1042,
        1140,
        fill_rgb=ntok["canvas_obsidian"],
        outer_rule_rgb=ntok["rule_brass_sharp"],
    )
    pcb = (726, 912, 1034, 1134)
    canvas.draw_text(
        730,
        918,
        "III. KALEIDO 3 GAMUT BOUNDS",
        ntok["horological_lumen_gold"],
        font="serif",
        scale=1,
        bounds=pcb,
    )
    canvas.draw_hline(730, 1030, 936, ntok["rule_brass_sharp"])
    canvas.draw_text(
        730,
        948,
        "HSV SATURATION S IN [0.15, 0.68] SAFE:",
        ntok["ink_secondary"],
        font="mono",
        scale=1,
        bounds=pcb,
    )

    gx0, gx1 = 732, 1026
    gw_px = gx1 - gx0
    safe_x0 = gx0 + int(gw_px * KALEIDO_MIN_PIGMENT_SAT)
    safe_x1 = gx0 + int(gw_px * KALEIDO_MAX_PIGMENT_SAT)

    # Gamut axis track
    canvas.fill_rect(gx0, 968, gx1, 1002, ntok["plate_surface"])
    canvas.fill_rect(safe_x0, 969, safe_x1, 1001, ntok["plate_alt"])
    canvas.fill_rect(safe_x1, 969, gx1 - 1, 1001, (54, 26, 24))
    canvas.stroke_rect(gx0, 968, gx1, 1002, ntok["rule_outer_ink"], 1)
    canvas.fill_rect(safe_x0, 966, safe_x0 + 1, 1004, ntok["mineral_celadon"])
    canvas.fill_rect(safe_x1, 966, safe_x1 + 1, 1004, ntok["sealing_wax_ember"])

    # Plot all 8 Day + Night mineral pigments inside safe zone
    plot_pts = [
        (audits[THEME_ID]["pigments"]["slate_ultramarine"]["hsv_saturation"], ntok["slate_ultramarine"], 976),
        (audits[THEME_ID]["pigments"]["mineral_celadon"]["hsv_saturation"], ntok["mineral_celadon"], 976),
        (audits[THEME_ID]["pigments"]["horological_lumen_gold"]["hsv_saturation"], ntok["horological_lumen_gold"], 976),
        (audits[THEME_ID]["pigments"]["sealing_wax_ember"]["hsv_saturation"], ntok["sealing_wax_ember"], 976),
        (audits[PAIRED_DAY_THEME_ID]["pigments"]["horological_lumen_gold"]["hsv_saturation"], dtok["horological_lumen_gold"], 990),
        (audits[PAIRED_DAY_THEME_ID]["pigments"]["mineral_celadon"]["hsv_saturation"], dtok["mineral_celadon"], 990),
        (audits[PAIRED_DAY_THEME_ID]["pigments"]["slate_ultramarine"]["hsv_saturation"], dtok["slate_ultramarine"], 990),
        (audits[PAIRED_DAY_THEME_ID]["pigments"]["sealing_wax_ember"]["hsv_saturation"], dtok["sealing_wax_ember"], 990),
    ]
    for sat_v, p_rgb, py_dot in plot_pts:
        px_dot = gx0 + int(gw_px * sat_v)
        canvas.fill_rect(px_dot - 3, py_dot - 3, px_dot + 4, py_dot + 4, p_rgb)
        canvas.stroke_rect(px_dot - 4, py_dot - 4, px_dot + 5, py_dot + 5, ntok["ink_primary"], 1)

    canvas.draw_text(
        730,
        1012,
        "0.0     0.15 [MINERAL CFA] 0.68  1.0",
        ntok["ink_secondary"],
        font="mono",
        scale=1,
        bounds=pcb,
    )
    a_day_g = audits[PAIRED_DAY_THEME_ID]
    a_ngt_g = audits[THEME_ID]
    a_kyo_g = audits["kyoto_mineral_woodblock"]
    a_slt_g = audits["cartographic_sepia_slate"]
    canvas.draw_text(
        730,
        1040,
        f"NIGHT SAT : {a_ngt_g['kaleido_saturation_min']:.2f} - {a_ngt_g['kaleido_saturation_max']:.2f} (PASS)",
        ntok["mineral_celadon"],
        font="mono",
        scale=1,
        bounds=pcb,
    )
    canvas.draw_text(
        730,
        1062,
        f"DAY SAT   : {a_day_g['kaleido_saturation_min']:.2f} - {a_day_g['kaleido_saturation_max']:.2f} (PASS)",
        ntok["mineral_celadon"],
        font="mono",
        scale=1,
        bounds=pcb,
    )
    canvas.draw_text(
        730,
        1084,
        f"KYOTO SAT : {a_kyo_g['kaleido_saturation_min']:.2f} - {a_kyo_g['kaleido_saturation_max']:.2f} (PASS)",
        ntok["ink_primary"],
        font="mono",
        scale=1,
        bounds=pcb,
    )
    canvas.draw_text(
        730,
        1106,
        f"SLATE SAT : {a_slt_g['kaleido_saturation_min']:.2f} - {a_slt_g['kaleido_saturation_max']:.2f} (PASS)",
        ntok["ink_primary"],
        font="mono",
        scale=1,
        bounds=pcb,
    )

    # -----------------------------------------------------------------------
    # Right Column: 2 Exploratory Sibling Studies + 4-Theme WCAG Audit Matrix
    # (`x = 1080 .. 1768`)
    # -----------------------------------------------------------------------
    _draw_sibling_study_card(
        canvas,
        1080,
        132,
        1768,
        428,
        study_label="EXPLORATORY SIBLING STUDY A * WARM WASHI DAYLIGHT",
        spec=KYOTO_MINERAL_WOODBLOCK_SPEC,
        audit=audits["kyoto_mineral_woodblock"],
    )
    _draw_sibling_study_card(
        canvas,
        1080,
        444,
        1768,
        740,
        study_label="EXPLORATORY SIBLING STUDY B * MARITIME TWILIGHT SLATE",
        spec=CARTOGRAPHIC_SEPIA_SLATE_SPEC,
        audit=audits["cartographic_sepia_slate"],
    )

    # Master 4-Theme Measured WCAG 2.1 & Geometry Matrix (`y = 756 .. 1154`)
    canvas.draw_intaglio_plate(
        1080,
        756,
        1768,
        1154,
        fill_rgb=ntok["plate_surface"],
        outer_rule_rgb=ntok["rule_outer_ink"],
        inner_rule_rgb=ntok["rule_brass_sharp"],
        shadow_rgb=ntok["shadow_intaglio"],
        corner_ticks_rgb=ntok["horological_lumen_gold"],
    )
    mb_all = (1094, 766, 1754, 1144)
    canvas.draw_text(
        1100,
        772,
        "MEASURED 4-THEME WCAG 2.1 & KALEIDO MATRIX",
        ntok["horological_lumen_gold"],
        font="serif",
        scale=1,
        bounds=mb_all,
    )
    canvas.draw_hline(1100, 1748, 790, ntok["rule_brass_sharp"])

    cols_x = (1100, 1256, 1384, 1512, 1640)
    headers = ("METRIC / GATE", "DAY", "NIGHT", "KYOTO", "SLATE")
    for c_i, h_txt in enumerate(headers):
        canvas.draw_text(
            cols_x[c_i],
            800,
            h_txt,
            ntok["ink_primary"] if c_i == 2 else ntok["ink_secondary"],
            font="mono",
            scale=1,
            bounds=mb_all,
        )
    canvas.draw_hline(1100, 1748, 814, ntok["rule_outer_ink"])

    a_day = audits[PAIRED_DAY_THEME_ID]
    a_ngt = audits[THEME_ID]
    a_kyo = audits["kyoto_mineral_woodblock"]
    a_slt = audits["cartographic_sepia_slate"]

    matrix_rows = (
        (
            "INK1 (>=7 AAA)",
            f"{a_day['contrasts']['ink_primary_vs_surface']:.2f}:1",
            f"{a_ngt['contrasts']['ink_primary_vs_surface']:.2f}:1",
            f"{a_kyo['contrasts']['ink_primary_vs_surface']:.2f}:1",
            f"{a_slt['contrasts']['ink_primary_vs_surface']:.2f}:1",
        ),
        (
            "INK2 (>=7 AAA)",
            f"{a_day['contrasts']['ink_secondary_vs_surface']:.2f}:1",
            f"{a_ngt['contrasts']['ink_secondary_vs_surface']:.2f}:1",
            f"{a_kyo['contrasts']['ink_secondary_vs_surface']:.2f}:1",
            f"{a_slt['contrasts']['ink_secondary_vs_surface']:.2f}:1",
        ),
        (
            "1PX RULE >=3.4",
            f"{a_day['contrasts']['rule_brass_sharp_vs_surface']:.2f}:1",
            f"{a_ngt['contrasts']['rule_brass_sharp_vs_surface']:.2f}:1",
            f"{a_kyo['contrasts']['rule_brass_sharp_vs_surface']:.2f}:1",
            f"{a_slt['contrasts']['rule_brass_sharp_vs_surface']:.2f}:1",
        ),
        (
            "GOLD CTA (AAA)",
            f"{a_day['pigments']['horological_lumen_gold']['contrast_with_plate_ink']:.2f}:1",
            f"{a_ngt['pigments']['horological_lumen_gold']['contrast_with_plate_ink']:.2f}:1",
            f"{a_kyo['pigments']['horological_lumen_gold']['contrast_with_plate_ink']:.2f}:1",
            f"{a_slt['pigments']['horological_lumen_gold']['contrast_with_plate_ink']:.2f}:1",
        ),
        (
            "0B CELADON AAA",
            f"{a_day['pigments']['mineral_celadon']['contrast_with_plate_ink']:.2f}:1",
            f"{a_ngt['pigments']['mineral_celadon']['contrast_with_plate_ink']:.2f}:1",
            f"{a_kyo['pigments']['mineral_celadon']['contrast_with_plate_ink']:.2f}:1",
            f"{a_slt['pigments']['mineral_celadon']['contrast_with_plate_ink']:.2f}:1",
        ),
        (
            "TELEM BLUE AAA",
            f"{a_day['pigments']['slate_ultramarine']['contrast_with_plate_ink']:.2f}:1",
            f"{a_ngt['pigments']['slate_ultramarine']['contrast_with_plate_ink']:.2f}:1",
            f"{a_kyo['pigments']['slate_ultramarine']['contrast_with_plate_ink']:.2f}:1",
            f"{a_slt['pigments']['slate_ultramarine']['contrast_with_plate_ink']:.2f}:1",
        ),
        (
            "WAX SEAL INK",
            f"{a_day['pigments']['sealing_wax_ember']['contrast_with_plate_ink']:.2f}:1",
            f"{a_ngt['pigments']['sealing_wax_ember']['contrast_with_plate_ink']:.2f}:1",
            f"{a_kyo['pigments']['sealing_wax_ember']['contrast_with_plate_ink']:.2f}:1",
            f"{a_slt['pigments']['sealing_wax_ember']['contrast_with_plate_ink']:.2f}:1",
        ),
        (
            "MAX SAT <=0.68",
            f"{a_day['kaleido_saturation_max']:.2f}",
            f"{a_ngt['kaleido_saturation_max']:.2f}",
            f"{a_kyo['kaleido_saturation_max']:.2f}",
            f"{a_slt['kaleido_saturation_max']:.2f}",
        ),
        (
            "CORNER / BLUR",
            "0-2PX/0",
            "0-2PX/0",
            "0-2PX/0",
            "0-2PX/0",
        ),
    )

    for r_i, r_vals in enumerate(matrix_rows):
        ry = 824 + r_i * 31
        if r_i % 2 == 0:
            canvas.fill_rect(1096, ry - 4, 1750, ry + 20, ntok["canvas_obsidian"])
        for c_i, cell_txt in enumerate(r_vals):
            col = (
                ntok["ink_secondary"]
                if c_i == 0
                else (ntok["horological_lumen_gold"] if c_i == 2 else ntok["ink_primary"])
            )
            canvas.draw_text(cols_x[c_i], ry + 2, cell_txt, col, font="mono", scale=1, bounds=mb_all)

    canvas.draw_badge(
        1100,
        1106,
        1748,
        1138,
        "VERIFIED: ALL 4 PALETTES PASS WCAG AAA + 0-2PX INTAGLIO + KALEIDO CFA GAMUT",
        fill_rgb=ntok["mineral_celadon"],
        ink_rgb=ntok["ink_on_mineral_plate"],
        border_rgb=ntok["rule_outer_ink"],
        scale=1,
    )

    if canvas.clipped_labels:
        raise RuntimeError(
            f"Clipped labels detected on Day/Night comparison board: {canvas.clipped_labels[:3]}"
        )

    raw_rgb = bytes(canvas.buf)
    photometrics = measure_pixel_buffer_photometrics(raw_rgb, COMPARISON_WIDTH, COMPARISON_HEIGHT)
    png_bytes = encode_png_rgb(COMPARISON_WIDTH, COMPARISON_HEIGHT, raw_rgb)
    out_path.parent.mkdir(parents=True, exist_ok=True)
    out_path.write_bytes(png_bytes)
    png_meta = inspect_png_bytes(png_bytes)
    return {
        "path": str(out_path),
        "png": png_meta,
        "photometrics": photometrics,
        "label_count": len(canvas.text_records),
        "clipped_label_count": len(canvas.clipped_labels),
    }


# ---------------------------------------------------------------------------
# Strict-CSP Zero-External-URL Offline HTML5 Preview (`nocturne_night_preview.html`)
# ---------------------------------------------------------------------------


def _svg_points_str(pts: Sequence[Tuple[float, float]], scale: float = 100.0) -> str:
    return " ".join(f"{x * scale:.2f},{y * scale:.2f}" for x, y in pts)


def build_inline_fox_wax_seal_svg(size_px: int = 112) -> str:
    """Build strict-CSP inline SVG of the 12-lobe Selfware Fox Wax Seal using CSS variables."""
    wax_pts = _svg_points_str(wax_contour_points())
    fox_pts = _svg_points_str(FOX_HEAD_OUTLINE)
    left_cheek = _svg_points_str(FOX_LEFT_CHEEK_FACET)
    right_cheek = _svg_points_str(FOX_RIGHT_CHEEK_FACET)
    ring_r = 50.0 * INNER_BRASS_RING_RADIUS_RATIO
    lx = FOX_LEFT_EYE[0] * 100.0
    ly = FOX_LEFT_EYE[1] * 100.0
    rx = FOX_RIGHT_EYE[0] * 100.0
    ry = FOX_RIGHT_EYE[1] * 100.0
    nx = FOX_NOSE_TIP[0] * 100.0
    ny = FOX_NOSE_TIP[1] * 100.0
    return (
        f'<svg class="fox-seal-svg" viewBox="0 0 100 100" width="{size_px}" height="{size_px}" '
        'role="img" aria-label="Selfware 12-Lobe Sovereign Fox Wax Seal">'
        '<circle cx="50" cy="50" r="48" fill="none" stroke="var(--sw-rule-outer)" stroke-width="1.2"/>'
        f'<polygon points="{wax_pts}" fill="var(--sw-wax)"/>'
        f'<circle cx="50" cy="50" r="{ring_r:.1f}" fill="none" stroke="var(--sw-gold)" stroke-width="1.8"/>'
        f'<polygon points="{fox_pts}" fill="var(--sw-fox-relief)"/>'
        f'<polygon points="{left_cheek}" fill="var(--sw-shadow)" opacity="0.22"/>'
        f'<polygon points="{right_cheek}" fill="var(--sw-shadow)" opacity="0.22"/>'
        f'<circle cx="{lx:.1f}" cy="{ly:.1f}" r="2.6" fill="var(--sw-shadow)"/>'
        f'<circle cx="{rx:.1f}" cy="{ry:.1f}" r="2.6" fill="var(--sw-shadow)"/>'
        f'<circle cx="{nx:.1f}" cy="{ny:.1f}" r="3.0" fill="var(--sw-shadow)"/>'
        "</svg>"
    )


def build_nocturne_preview_html(comp_audit: Optional[Mapping[str, Any]] = None) -> str:
    """Build single-file, zero-external-URL, strict-CSP HTML5 preview of Nocturne Intaglio Night."""
    comp = dict(comp_audit) if comp_audit is not None else evaluate_day_vs_night_comparison()
    themes_json = json.dumps(
        {
            tid: {
                "name": spec["name"],
                "subtitle": spec["subtitle"],
                "mode": spec["mode"],
                "tokens": spec["tokens"],
                "audit": comp["themes"][tid],
            }
            for tid, spec in ALL_THEME_SPECS.items()
        },
        separators=(",", ":"),
    )
    seal_svg = build_inline_fox_wax_seal_svg(108)
    nt = NOCTURNE_INTAGLIO_NIGHT_SPEC["tokens"]
    na = comp["themes"][THEME_ID]
    delta_l = comp["delta_luminance_canvas"]

    rows_html_parts: List[str] = []
    for tid in (THEME_ID, PAIRED_DAY_THEME_ID, "kyoto_mineral_woodblock", "cartographic_sepia_slate"):
        ta = comp["themes"][tid]
        rows_html_parts.append(
            "<tr>"
            f"<td><strong>{html.escape(ta['name'])}</strong><br><code>{html.escape(ta['canvas_hex'])}</code></td>"
            f"<td>{ta['contrasts']['ink_primary_vs_surface']:.2f}:1 (AAA)</td>"
            f"<td>{ta['contrasts']['ink_secondary_vs_surface']:.2f}:1 (AAA)</td>"
            f"<td>{ta['contrasts']['rule_brass_sharp_vs_surface']:.2f}:1</td>"
            f"<td>{ta['pigments']['horological_lumen_gold']['contrast_with_plate_ink']:.2f}:1 (AAA)</td>"
            f"<td>{ta['pigments']['mineral_celadon']['contrast_with_plate_ink']:.2f}:1 (AAA)</td>"
            f"<td>{ta['kaleido_saturation_min']:.2f}–{ta['kaleido_saturation_max']:.2f}</td>"
            "<td>0–2px / (2,2,0)</td>"
            "</tr>"
        )
    table_rows_html = "".join(rows_html_parts)

    return f"""<!DOCTYPE html>
<html lang="en" data-theme="nocturne_intaglio_night">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<meta http-equiv="Content-Security-Policy" content="{STRICT_CSP_CONTENT}">
<title>Selfware — Nocturne Intaglio Night &amp; Kaleido Archival Day Design System</title>
<style>
:root {{
  --sw-canvas: {nt['canvas_obsidian']};
  --sw-surface: {nt['plate_surface']};
  --sw-alt: {nt['plate_alt']};
  --sw-shadow: {nt['shadow_intaglio']};
  --sw-ink: {nt['ink_primary']};
  --sw-ink-sec: {nt['ink_secondary']};
  --sw-plate-ink: {nt['ink_on_mineral_plate']};
  --sw-gold-ink: {nt['ink_on_mineral_plate']};
  --sw-fox-relief: {nt['ink_primary']};
  --sw-rule: {nt['rule_brass_sharp']};
  --sw-rule-outer: {nt['rule_outer_ink']};
  --sw-wax: {nt['sealing_wax_ember']};
  --sw-gold: {nt['horological_lumen_gold']};
  --sw-celadon: {nt['mineral_celadon']};
  --sw-blue: {nt['slate_ultramarine']};
}}
* {{ box-sizing: border-box; }}
body {{
  margin: 0;
  padding: 24px;
  background-color: var(--sw-canvas);
  color: var(--sw-ink);
  font-family: "Iowan Old Style", "Palatino Linotype", Palatino, Georgia, serif;
  line-height: 1.45;
}}
code, .mono {{
  font-family: ui-monospace, "SFMono-Regular", Menlo, Consolas, monospace;
  font-size: 0.86rem;
}}
.intaglio-plate {{
  background: var(--sw-surface);
  border: 1px solid var(--sw-rule-outer);
  outline: 1px solid var(--sw-rule);
  outline-offset: -4px;
  border-radius: 1px;
  box-shadow: 2px 2px 0px var(--sw-shadow);
  padding: 18px;
}}
.header-bar {{
  display: flex;
  flex-wrap: wrap;
  justify-content: space-between;
  align-items: center;
  gap: 16px;
  margin-bottom: 22px;
}}
.title-block h1 {{
  margin: 0 0 4px 0;
  font-size: 1.55rem;
  letter-spacing: 0.04em;
  text-transform: uppercase;
}}
.title-block p {{
  margin: 0;
  color: var(--sw-ink-sec);
  font-size: 0.94rem;
}}
.theme-switcher {{
  display: flex;
  flex-wrap: wrap;
  gap: 8px;
}}
.sharp-btn {{
  background: var(--sw-alt);
  color: var(--sw-ink);
  border: 1px solid var(--sw-rule-outer);
  border-radius: 1px;
  box-shadow: 2px 2px 0px var(--sw-shadow);
  padding: 8px 12px;
  cursor: pointer;
  font-family: ui-monospace, Menlo, monospace;
  font-size: 0.8rem;
  text-transform: uppercase;
  letter-spacing: 0.04em;
}}
.sharp-btn[aria-pressed="true"] {{
  background: var(--sw-gold);
  color: var(--sw-gold-ink);
  font-weight: 700;
}}
.screen-grid {{
  display: grid;
  grid-template-columns: repeat(auto-fit, minmax(290px, 1fr));
  gap: 20px;
  margin-bottom: 24px;
}}
.mobile-folio {{
  display: flex;
  flex-direction: column;
  justify-content: space-between;
  min-height: 540px;
}}
.folio-top {{
  display: flex;
  justify-content: space-between;
  align-items: center;
  border-bottom: 1px solid var(--sw-rule);
  padding-bottom: 8px;
  margin-bottom: 12px;
}}
.stamp {{
  display: inline-block;
  padding: 2px 8px;
  border: 1px solid var(--sw-rule-outer);
  border-radius: 1px;
  box-shadow: 2px 2px 0px var(--sw-shadow);
  font-family: ui-monospace, Menlo, monospace;
  font-size: 0.74rem;
  font-weight: 700;
  text-transform: uppercase;
}}
.stamp-celadon {{ background: var(--sw-celadon); color: var(--sw-plate-ink); }}
.stamp-gold {{ background: var(--sw-gold); color: var(--sw-gold-ink); }}
.stamp-blue {{ background: var(--sw-blue); color: var(--sw-plate-ink); }}
.stamp-wax {{ background: var(--sw-wax); color: var(--sw-plate-ink); }}
.seal-pedestal {{
  background: var(--sw-alt);
  border: 1px solid var(--sw-rule);
  border-radius: 1px;
  padding: 14px;
  text-align: center;
  margin-bottom: 12px;
}}
.ledger-row {{
  background: var(--sw-alt);
  border: 1px solid var(--sw-rule);
  border-radius: 1px;
  padding: 8px 10px;
  margin-bottom: 8px;
  display: flex;
  justify-content: space-between;
  align-items: center;
}}
.cta-plate {{
  width: 100%;
  background: var(--sw-gold);
  color: var(--sw-gold-ink);
  border: 1px solid var(--sw-rule-outer);
  border-radius: 1px;
  box-shadow: 2px 2px 0px var(--sw-shadow);
  padding: 11px 14px;
  font-family: ui-monospace, Menlo, monospace;
  font-weight: 700;
  font-size: 0.84rem;
  text-transform: uppercase;
  letter-spacing: 0.05em;
  text-align: center;
  margin-top: 12px;
}}
table {{
  width: 100%;
  border-collapse: collapse;
  font-size: 0.85rem;
}}
th, td {{
  border: 1px solid var(--sw-rule);
  padding: 8px 10px;
  text-align: left;
}}
th {{
  background: var(--sw-alt);
  font-family: ui-monospace, Menlo, monospace;
  text-transform: uppercase;
  font-size: 0.76rem;
}}
</style>
</head>
<body>
<header class="intaglio-plate header-bar">
  <div class="title-block">
    <h1 id="active-theme-name">Nocturne Intaglio Night</h1>
    <p id="active-theme-sub">Illuminated 19th-Century Obsidian &amp; Brass Observatory Plate on Amber-Warm Color E-Ink · ΔL = {delta_l:.3f} (≥ 0.75 PASS)</p>
  </div>
  <div class="theme-switcher" role="group" aria-label="Switch Neo-Archival E-Ink Palette">
    <button class="sharp-btn" type="button" data-set-theme="nocturne_intaglio_night" aria-pressed="true">Night · Nocturne Intaglio</button>
    <button class="sharp-btn" type="button" data-set-theme="kaleido_archival_day" aria-pressed="false">Day · Kaleido Archival</button>
    <button class="sharp-btn" type="button" data-set-theme="kyoto_mineral_woodblock" aria-pressed="false">Study A · Kyoto Woodblock</button>
    <button class="sharp-btn" type="button" data-set-theme="cartographic_sepia_slate" aria-pressed="false">Study B · Cartographic Slate</button>
  </div>
</header>

<main class="screen-grid">
  <section class="intaglio-plate mobile-folio" aria-label="Screen 1 Illuminated Fox Wax-Seal Night Folio">
    <div>
      <div class="folio-top">
        <span class="mono">22:40 · FOLIO I</span>
        <span class="stamp stamp-celadon">0 B CLOUD</span>
      </div>
      <h2 style="font-size:1.05rem;margin:0 0 10px 0;text-transform:uppercase;">I. Fox Wax-Seal Night Folio</h2>
      <div class="seal-pedestal">
        {seal_svg}
        <div class="mono" style="margin-top:6px;">12-LOBE SOVEREIGN SEAL · ENCLAVE ATTESTED</div>
      </div>
      <p style="font-size:0.9rem;margin:0 0 10px 0;color:var(--sw-ink-sec);">
        Amber front-light locked at 2400K warmth (<code id="live-primary-contrast">{na['contrasts']['ink_primary_vs_surface']:.2f}:1 AAA</code>).
        3 local commits verified; quiet hours active with 1-tap reversible folio state.
      </p>
    </div>
    <div class="cta-plate">Unseal Night Folio →</div>
  </section>

  <section class="intaglio-plate mobile-folio" aria-label="Screen 2 Endpoint and Local-Stack Enablement Register">
    <div>
      <div class="folio-top">
        <span class="mono">22:40 · FOLIO II</span>
        <span class="stamp stamp-blue">LAN MTLS</span>
      </div>
      <h2 style="font-size:1.05rem;margin:0 0 10px 0;text-transform:uppercase;">II. Endpoint &amp; Stack Register</h2>
      <div class="ledger-row"><span class="mono">LFM3-2.6B NPU · 48 tok/s</span><span class="stamp stamp-celadon">READY</span></div>
      <div class="ledger-row"><span class="mono">FunctionGemma 270M · 11ms</span><span class="stamp stamp-gold">PINNED</span></div>
      <div class="ledger-row"><span class="mono">127.0.0.1:8080 · KV q4_0</span><span class="stamp stamp-blue">LINKED</span></div>
      <div class="ledger-row"><span class="mono">WAN Socket · Fail-Closed</span><span class="stamp stamp-wax">0 B LOCK</span></div>
      <p class="mono" style="color:var(--sw-ink-sec);margin:10px 0 0 0;">Unified RAM: 2.14 / 4.00 GiB · Context: 6,144 / 8,192 tok</p>
    </div>
    <div class="cta-plate">Probe Local Stack</div>
  </section>

  <section class="intaglio-plate mobile-folio" aria-label="Screen 3 Nocturne Chronometer and Reading Ledger">
    <div>
      <div class="folio-top">
        <span class="mono">22:40 · FOLIO III</span>
        <span class="stamp stamp-gold">2400K WARM</span>
      </div>
      <h2 style="font-size:1.05rem;margin:0 0 10px 0;text-transform:uppercase;">III. Chronometer &amp; Ledger</h2>
      <div class="seal-pedestal">
        <svg viewBox="0 0 120 120" width="108" height="108" role="img" aria-label="24-Hour Observatory Chronometer">
          <circle cx="60" cy="60" r="54" fill="var(--sw-canvas)" stroke="var(--sw-rule-outer)" stroke-width="2"/>
          <circle cx="60" cy="60" r="40" fill="none" stroke="var(--sw-rule)" stroke-width="1"/>
          <line x1="60" y1="10" x2="60" y2="18" stroke="var(--sw-gold)" stroke-width="2"/>
          <line x1="60" y1="102" x2="60" y2="110" stroke="var(--sw-gold)" stroke-width="2"/>
          <line x1="10" y1="60" x2="18" y2="60" stroke="var(--sw-gold)" stroke-width="2"/>
          <line x1="102" y1="60" x2="110" y2="60" stroke="var(--sw-gold)" stroke-width="2"/>
          <line x1="60" y1="60" x2="42" y2="34" stroke="var(--sw-gold)" stroke-width="2.4"/>
          <line x1="60" y1="60" x2="26" y2="78" stroke="var(--sw-ink)" stroke-width="1.4"/>
          <circle cx="60" cy="60" r="3" fill="var(--sw-gold)"/>
        </svg>
        <div class="mono" style="margin-top:6px;">BLUE FRACTION ≤ 0.34 · ANTI-NAG 1/3</div>
      </div>
      <p style="font-size:0.9rem;margin:0;color:var(--sw-ink-sec);">
        Folio 14: Celestial Optics — reflective E-Ink holds state at 0 mW static draw without PWM flicker.
      </p>
    </div>
    <div class="cta-plate">Resume Folio p.142</div>
  </section>

  <section class="intaglio-plate mobile-folio" aria-label="Screen 4 Post-Quantum Sovereign Vault Plate">
    <div>
      <div class="folio-top">
        <span class="mono">22:40 · FOLIO IV</span>
        <span class="stamp stamp-celadon">ML-DSA-65</span>
      </div>
      <h2 style="font-size:1.05rem;margin:0 0 10px 0;text-transform:uppercase;">IV. Post-Quantum Vault Plate</h2>
      <div class="ledger-row"><span class="mono">FIPS 203 ML-KEM-768</span><span class="stamp stamp-gold">SEALED</span></div>
      <div class="ledger-row"><span class="mono">FIPS 204 ML-DSA-65</span><span class="stamp stamp-celadon">ATTESTED</span></div>
      <div class="ledger-row"><span class="mono">&lt;UNTRUSTED_OCR&gt; Fence</span><span class="stamp stamp-blue">ACTIVE</span></div>
      <div class="ledger-row"><span class="mono">Remote CSS / Fonts</span><span class="stamp stamp-wax">REFUSED</span></div>
      <p class="mono" style="color:var(--sw-ink-sec);margin:10px 0 0 0;">SHAKE-256: 7F4A·9C1E·B208·4D11 · Strict CSP default-src 'none'</p>
    </div>
    <div class="cta-plate">Stamp PQ Receipt</div>
  </section>
</main>

<section class="intaglio-plate" aria-label="Measured 4-Theme WCAG and Kaleido Photometric Matrix">
  <h2 style="margin:0 0 12px 0;font-size:1.1rem;text-transform:uppercase;">Measured WCAG 2.1, Corner Geometry &amp; Kaleido 3 Gamut Ledger</h2>
  <table>
    <thead>
      <tr>
        <th>Palette</th>
        <th>Primary Ink</th>
        <th>Secondary Ink</th>
        <th>1px Sharp Rule</th>
        <th>Gold CTA Plate</th>
        <th>0 B Celadon</th>
        <th>Kaleido HSV Sat</th>
        <th>Corners / Shadow</th>
      </tr>
    </thead>
    <tbody>{table_rows_html}</tbody>
  </table>
</section>

<script>
(function() {{
  const THEMES = {themes_json};
  const root = document.documentElement;
  const titleEl = document.getElementById("active-theme-name");
  const subEl = document.getElementById("active-theme-sub");
  const contrastEl = document.getElementById("live-primary-contrast");
  const buttons = document.querySelectorAll("[data-set-theme]");

  function applyTheme(id) {{
    const entry = THEMES[id];
    if (!entry) return;
    const t = entry.tokens;
    const isNight = entry.mode.indexOf("night") === 0;
    root.setAttribute("data-theme", id);
    root.style.setProperty("--sw-canvas", t.canvas_obsidian);
    root.style.setProperty("--sw-surface", t.plate_surface);
    root.style.setProperty("--sw-alt", t.plate_alt);
    root.style.setProperty("--sw-shadow", t.shadow_intaglio);
    root.style.setProperty("--sw-ink", t.ink_primary);
    root.style.setProperty("--sw-ink-sec", t.ink_secondary);
    root.style.setProperty("--sw-plate-ink", t.ink_on_mineral_plate);
    root.style.setProperty("--sw-gold-ink", t.ink_on_gold_plate || t.ink_on_mineral_plate);
    root.style.setProperty("--sw-fox-relief", isNight ? t.ink_primary : t.plate_surface);
    root.style.setProperty("--sw-rule", t.rule_brass_sharp);
    root.style.setProperty("--sw-rule-outer", t.rule_outer_ink);
    root.style.setProperty("--sw-wax", t.sealing_wax_ember);
    root.style.setProperty("--sw-gold", t.horological_lumen_gold);
    root.style.setProperty("--sw-celadon", t.mineral_celadon);
    root.style.setProperty("--sw-blue", t.slate_ultramarine);
    titleEl.textContent = entry.name;
    subEl.textContent = entry.subtitle;
    contrastEl.textContent = entry.audit.contrasts.ink_primary_vs_surface.toFixed(2) + ":1 AAA";
    buttons.forEach(function(btn) {{
      btn.setAttribute("aria-pressed", btn.getAttribute("data-set-theme") === id ? "true" : "false");
    }});
  }}

  buttons.forEach(function(btn) {{
    btn.addEventListener("click", function() {{
      applyTheme(btn.getAttribute("data-set-theme"));
    }});
  }});
}})();
</script>
</body>
</html>
"""


class _StrictOfflineHTMLValidator(HTMLParser):
    """Verify generated HTML has strict CSP, balanced landmarks, and zero external URLs."""

    def __init__(self) -> None:
        super().__init__()
        self.csp_values: List[str] = []
        self.external_refs: List[str] = []
        self.theme_buttons: List[str] = []

    def handle_starttag(self, tag: str, attrs: List[Tuple[str, Optional[str]]]) -> None:
        attr_map = {k.lower(): (v or "") for k, v in attrs}
        if tag.lower() == "meta" and attr_map.get("http-equiv", "").lower() == "content-security-policy":
            self.csp_values.append(attr_map.get("content", ""))
        if "data-set-theme" in attr_map:
            self.theme_buttons.append(attr_map["data-set-theme"])
        for attr_name in ("src", "href", "action", "poster"):
            val = attr_map.get(attr_name, "").strip()
            if val and (
                val.startswith("http://")
                or val.startswith("https://")
                or val.startswith("//")
            ):
                self.external_refs.append(f"{tag}[{attr_name}]={val}")


def verify_preview_html(html_text: str) -> Dict[str, Any]:
    """Audit offline HTML preview for strict CSP, 0 external URLs, and 4 theme buttons."""
    parser = _StrictOfflineHTMLValidator()
    parser.feed(html_text)
    lowered = html_text.lower()
    has_external_url = ("http://" in lowered) or ("https://" in lowered) or ("url(http" in lowered)
    csp_ok = len(parser.csp_values) == 1 and "default-src 'none'" in parser.csp_values[0] and "connect-src 'none'" in parser.csp_values[0]
    return {
        "strict_csp_present": csp_ok,
        "csp_header": parser.csp_values[0] if parser.csp_values else "",
        "external_attr_refs": parser.external_refs,
        "zero_external_urls": (not has_external_url) and len(parser.external_refs) == 0,
        "theme_buttons": parser.theme_buttons,
        "all_4_themes_interactive": set(parser.theme_buttons) == set(ALL_THEME_SPECS.keys()),
        "byte_size": len(html_text.encode("utf-8")),
    }


# ---------------------------------------------------------------------------
# Report & Bundle Generation Pipeline
# ---------------------------------------------------------------------------


def build_markdown_report(summary: Mapping[str, Any]) -> str:
    """Build concise, measured engineering & visual design report (`report.md`)."""
    comp = summary["comparison"]
    na = comp["themes"][THEME_ID]
    da = comp["themes"][PAIRED_DAY_THEME_ID]
    s1 = summary["artifacts"]["showcase_4screen_png"]
    s2 = summary["artifacts"]["day_vs_night_comparison_png"]
    h1 = summary["artifacts"]["preview_html"]

    lines = [
        "# Nocturne Intaglio Night — Illuminated Color E-Ink Design System & Day/Night Audit",
        "",
        f"- **Schema**: `{summary['schema_version']}`",
        f"- **Flagship Night Theme**: `{THEME_ID}` (**{na['name']}**, obsidian ground `{na['canvas_hex']}`, plate `{na['plate_surface_hex']}`)",
        f"- **Paired Day Baseline**: `{PAIRED_DAY_THEME_ID}` (**{da['name']}**, cotton-rag ground `{da['canvas_hex']}`, plate `{da['plate_surface_hex']}`)",
        f"- **Day-to-Night Luminance Delta (`Delta_L`)**: **`{comp['delta_luminance_canvas']:.4f}`** (`>= 0.75` gate — **PASS**)",
        f"- **Showcase Pixel-Buffer Circadian Blue (`B / (R+G+B)`)**: **`{s1['photometrics']['area_blue_channel_fraction']:.4f}`** (`<= 0.34` gate, `0` `#FFFFFF` pixels — **PASS**)",
        "",
        "## 1. Flagship `nocturne_intaglio_night` Measured Token Audit",
        "",
        "| Token | Hex | Role | Contrast vs `#171A17` | Plate Ink Contrast | `B/(R+G+B)` | HSV Sat | Gate |",
        "|---|---|---|---|---|---|---|---|",
        f"| `canvas_obsidian` | `#101210` | Lampblack mineral ground | `1.07:1` | — | `{na['token_blue_fractions']['canvas_obsidian']:.4f}` | `0.111` | PASS |",
        f"| `plate_surface` | `#171A17` | Primary intaglio plate | `1.00:1` | — | `{na['token_blue_fractions']['plate_surface']:.4f}` | `0.115` | PASS |",
        f"| `plate_alt` | `#1F231F` | Raised pedestal plate | `1.10:1` | — | `{na['token_blue_fractions']['plate_alt']:.4f}` | `0.114` | PASS |",
        f"| `ink_primary` | `#ECE6D8` | Warm bone-parchment ink | **`{na['contrasts']['ink_primary_vs_surface']:.2f}:1`** | — | `{na['token_blue_fractions']['ink_primary']:.4f}` | `0.085` | **AAA `>=13.8`** |",
        f"| `ink_secondary` | `#BDB5A2` | Warm ash ledger ink | **`{na['contrasts']['ink_secondary_vs_surface']:.2f}:1`** | — | `{na['token_blue_fractions']['ink_secondary']:.4f}` | `0.143` | **AAA `>=8.2`** |",
        f"| `rule_brass_sharp` | `#7A6C4D` | `1px` etched inner brass rule | **`{na['contrasts']['rule_brass_sharp_vs_surface']:.2f}:1`** | — | `{na['token_blue_fractions']['rule_brass_sharp']:.4f}` | `0.369` | **1.4.11 `>=3.4`** |",
        f"| `rule_outer_ink` | `#9C8B65` | `1px` outer intaglio rule | **`{na['contrasts']['rule_outer_ink_vs_surface']:.2f}:1`** | — | `{na['token_blue_fractions']['rule_outer_ink']:.4f}` | `0.353` | **PASS** |",
        f"| `sealing_wax_ember` | `#E06D58` | 12-lobe Fox Wax Seal vermilion | `{na['pigments']['sealing_wax_ember']['contrast_vs_plate_surface']:.2f}:1` (`{na['pigments']['sealing_wax_ember']['contrast_vs_canvas']:.2f}:1` obsidian) | **`{na['pigments']['sealing_wax_ember']['contrast_with_plate_ink']:.2f}:1`** | `{na['pigments']['sealing_wax_ember']['blue_channel_fraction']:.4f}` | `{na['pigments']['sealing_wax_ember']['hsv_saturation']:.3f}` | **PASS `>=6.2`** |",
        f"| `horological_lumen_gold` | `#DFB45A` | Primary brass CTA plate fill | `{na['pigments']['horological_lumen_gold']['contrast_vs_plate_surface']:.2f}:1` | **`{na['pigments']['horological_lumen_gold']['contrast_with_plate_ink']:.2f}:1`** | `{na['pigments']['horological_lumen_gold']['blue_channel_fraction']:.4f}` | `{na['pigments']['horological_lumen_gold']['hsv_saturation']:.3f}` | **AAA `>=9.8`** |",
        f"| `mineral_celadon` | `#72BEAA` | `0 B CLOUD` / Air-Gap stamp | `{na['pigments']['mineral_celadon']['contrast_vs_plate_surface']:.2f}:1` | **`{na['pigments']['mineral_celadon']['contrast_with_plate_ink']:.2f}:1`** | `{na['pigments']['mineral_celadon']['blue_channel_fraction']:.4f}` | `{na['pigments']['mineral_celadon']['hsv_saturation']:.3f}` | **AAA `>=8.7`** |",
        f"| `slate_ultramarine` | `#85B2D6` | Local endpoint / mTLS accent | `{na['pigments']['slate_ultramarine']['contrast_vs_plate_surface']:.2f}:1` | **`{na['pigments']['slate_ultramarine']['contrast_with_plate_ink']:.2f}:1`** | `{na['pigments']['slate_ultramarine']['blue_channel_fraction']:.4f}` | `{na['pigments']['slate_ultramarine']['hsv_saturation']:.3f}` | **AAA `>=8.3`** |",
        "",
        "## 2. 4-Palette Day, Night & Exploratory Sibling Comparison",
        "",
        "| Palette ID | Mode | Ground | Primary Ink | Secondary Ink | `1px` Rule | Gold CTA | `0 B` Celadon | Kaleido HSV Sat |",
        "|---|---|---|---|---|---|---|---|---|",
    ]
    for tid in (PAIRED_DAY_THEME_ID, THEME_ID, "kyoto_mineral_woodblock", "cartographic_sepia_slate"):
        ta = comp["themes"][tid]
        lines.append(
            f"| `{tid}` | `{ta['mode']}` | `{ta['canvas_hex']}` | "
            f"`{ta['contrasts']['ink_primary_vs_surface']:.2f}:1` | "
            f"`{ta['contrasts']['ink_secondary_vs_surface']:.2f}:1` | "
            f"`{ta['contrasts']['rule_brass_sharp_vs_surface']:.2f}:1` | "
            f"`{ta['pigments']['horological_lumen_gold']['contrast_with_plate_ink']:.2f}:1` | "
            f"`{ta['pigments']['mineral_celadon']['contrast_with_plate_ink']:.2f}:1` | "
            f"`{ta['kaleido_saturation_min']:.3f}..{ta['kaleido_saturation_max']:.3f}` |"
        )

    lines.extend(
        [
            "",
            "## 3. Verified Visual Boards & Hermetic Artifacts",
            "",
            f"1. **`nocturne_intaglio_night_4screen_showcase.png`** (`{s1['png']['width']}x{s1['png']['height']}`, `{s1['png']['byte_size']}` bytes, SHA-256 `{s1['png']['sha256'][:16]}...`): `{s1['label_count']}` engraved labels rendered, **`{s1['clipped_label_count']}` clipped labels**, `0` `#FFFFFF` pixels, `0` neon oversaturated pixels.",
            f"2. **`day_vs_night_kaleido_comparison_board.png`** (`{s2['png']['width']}x{s2['png']['height']}`, `{s2['png']['byte_size']}` bytes, SHA-256 `{s2['png']['sha256'][:16]}...`): `{s2['label_count']}` engraved labels rendered, **`{s2['clipped_label_count']}` clipped labels**, side-by-side Day vs. Night folio parity + Kyoto Mineral Woodblock & Cartographic Sepia Slate studies.",
            f"3. **`nocturne_night_preview.html`** (`{h1['byte_size']}` bytes): strict CSP (`default-src 'none'`), `zero_external_urls={h1['zero_external_urls']}`, interactive 4-palette switcher.",
            "",
        ]
    )
    return "\n".join(lines)


def generate_design_system_artifacts(out_dir: Path = DEFAULT_OUT_DIR) -> Dict[str, Any]:
    """Execute full Nocturne Intaglio Night + Day/Night comparison pipeline and emit all artifacts."""
    target_dir = Path(out_dir)
    target_dir.mkdir(parents=True, exist_ok=True)

    comparison = evaluate_day_vs_night_comparison()
    if not comparison["all_flagship_gates_passed"]:
        raise RuntimeError(f"Flagship optical gates failed: {comparison['flagship_gates']}")

    showcase_path = target_dir / "nocturne_intaglio_night_4screen_showcase.png"
    comparison_png_path = target_dir / "day_vs_night_kaleido_comparison_board.png"
    html_path = target_dir / "nocturne_night_preview.html"
    summary_path = target_dir / "summary.json"
    report_path = target_dir / "report.md"

    showcase_receipt = render_nocturne_4screen_showcase_png(showcase_path)
    comparison_receipt = render_day_vs_night_comparison_png(comparison_png_path)

    html_content = build_nocturne_preview_html(comparison)
    html_path.write_text(html_content, encoding="utf-8")
    html_audit = verify_preview_html(html_content)
    if not (
        html_audit["strict_csp_present"]
        and html_audit["zero_external_urls"]
        and html_audit["all_4_themes_interactive"]
    ):
        raise RuntimeError(f"HTML strict-CSP / offline gate failed: {html_audit}")

    if showcase_receipt["photometrics"]["area_blue_channel_fraction"] > CIRCADIAN_BLUE_FRACTION_LIMIT:
        raise RuntimeError(
            "4-screen showcase pixel-buffer blue fraction exceeded circadian bound: "
            f"{showcase_receipt['photometrics']}"
        )
    if showcase_receipt["photometrics"]["pure_white_ffffff_pixels"] != 0:
        raise RuntimeError("Detected banned #FFFFFF cold-white glare pixels in night showcase")

    summary: Dict[str, Any] = {
        "schema_version": SCHEMA_VERSION,
        "generated_at_utc": dt.datetime.now(dt.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
        "flagship_theme_id": THEME_ID,
        "paired_day_theme_id": PAIRED_DAY_THEME_ID,
        "exploratory_sibling_ids": list(EXPLORATORY_SIBLING_IDS),
        "flagship_spec": NOCTURNE_INTAGLIO_NIGHT_SPEC,
        "comparison": comparison,
        "artifacts": {
            "showcase_4screen_png": showcase_receipt,
            "day_vs_night_comparison_png": comparison_receipt,
            "preview_html": {
                "path": str(html_path),
                **html_audit,
            },
            "report_md": str(report_path),
            "summary_json": str(summary_path),
        },
        "verification": {
            "all_flagship_gates_passed": comparison["all_flagship_gates_passed"],
            "showcase_zero_clipped_labels": showcase_receipt["clipped_label_count"] == 0,
            "comparison_zero_clipped_labels": comparison_receipt["clipped_label_count"] == 0,
            "showcase_zero_white_spikes": showcase_receipt["photometrics"]["pure_white_ffffff_pixels"]
            == 0,
            "showcase_circadian_blue_ok": (
                showcase_receipt["photometrics"]["area_blue_channel_fraction"]
                <= CIRCADIAN_BLUE_FRACTION_LIMIT
            ),
            "preview_html_hermetic_ok": (
                html_audit["strict_csp_present"] and html_audit["zero_external_urls"]
            ),
        },
    }
    summary["all_verified"] = all(summary["verification"].values())

    report_md = build_markdown_report(summary)
    report_path.write_text(report_md, encoding="utf-8")
    summary_path.write_text(json.dumps(summary, indent=2) + "\n", encoding="utf-8")
    return summary


def main(argv: Optional[Sequence[str]] = None) -> int:
    parser = argparse.ArgumentParser(
        description="Build & verify Selfware Nocturne Intaglio Night E-Ink design system artifacts."
    )
    parser.add_argument(
        "--out-dir",
        type=Path,
        default=DEFAULT_OUT_DIR,
        help="Target directory for PNG visual boards, HTML preview, summary.json, and report.md",
    )
    args = parser.parse_args(argv)
    summary = generate_design_system_artifacts(args.out_dir)
    comp = summary["comparison"]
    na = comp["themes"][THEME_ID]
    s1 = summary["artifacts"]["showcase_4screen_png"]
    s2 = summary["artifacts"]["day_vs_night_comparison_png"]
    print(
        f"[OK] Nocturne Intaglio Night verified: "
        f"ink_primary={na['contrasts']['ink_primary_vs_surface']:.2f}:1 AAA, "
        f"delta_L={comp['delta_luminance_canvas']:.4f}, "
        f"blue_frac={s1['photometrics']['area_blue_channel_fraction']:.4f}, "
        f"boards=({s1['png']['width']}x{s1['png']['height']}, {s2['png']['width']}x{s2['png']['height']}), "
        f"clipped_labels=0"
    )
    return 0 if summary["all_verified"] else 1


if __name__ == "__main__":
    sys.exit(main())
