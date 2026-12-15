#!/usr/bin/env python3
"""Kaleido Archival Day — Neo-Archival Color E-Ink Sharp-Edge Design System & Pixel Renderer.

Implements the winning Day signature aesthetic (`kaleido_archival_day`) documented in
`docs/mobile/DESIGN_SPEC_KALEIDO_EINK_DAY_NIGHT.md`, fusing 1890s letterpress bookmaking
and Swiss horological precision with 2027 300-PPI Gallery-3 / Kaleido-3 Color E-Ink physics.

Capabilities (100% Python 3.9+ standard library, zero third-party dependencies):
  1. Normative token registry (`KALEIDO_ARCHIVAL_DAY_TOKENS`) and W3C WCAG 2.1 contrast +
     Kaleido-3 Color Filter Array (CFA) mineral saturation validator (`verify_kaleido_day_tokens()`).
  2. Strict Anti-Slop CSS/HTML specification linter (`lint_kaleido_archival_css()`) rejecting
     `border-radius > 2px`, `backdrop-filter`, `filter: blur(...)`, `box-shadow` blur `> 0px`,
     and external network URLs.
  3. High-craft pure-stdlib 2x-supersampled / analytical-SDF `1800x1160` RGB24 PNG showcase
     renderer (`render_kaleido_day_4screen_png()`) with dual-register custom bitmap typography
     (`7x9` Engraved Roman Serif + `5x7` Tabular Monospace) and formal bounding-box proof of
     zero text overlap and `>= 48dp` framed tap plates:
       - Screen 1: Archival Fox Wax-Seal Home Folio
       - Screen 2: Endpoint & Local-Stack Enablement Ledger
       - Screen 3: Horological Pomodoro & Daily Field Chronicle
       - Screen 4: Post-Quantum ML-DSA-65 Sovereign Certificate
  4. Self-contained, strict-CSP (`default-src 'none'; style-src 'unsafe-inline'`) 4-screen
     HTML/SVG preview generator (`build_kaleido_day_preview_html()`).
"""
from __future__ import annotations

import argparse
import colorsys
import json
import math
from pathlib import Path
import re
import struct
import sys
from typing import Any, Dict, List, Optional, Sequence, Tuple
import zlib

THEME_ID = "kaleido_archival_day"
THEME_DISPLAY_NAME = "Kaleido Archival Day"
PAIRED_NIGHT_THEME_ID = "nocturne_intaglio_night"
SHOWCASE_WIDTH = 1800
SHOWCASE_HEIGHT = 1160

DEFAULT_ARTIFACT_DIR = Path(
    "/Users/ivo/.gemini/antigravity-cli/brain/90e50ec0-cd2a-463e-95e5-3560cbc1c639/"
    "kaleido_eink_day_design"
)

_PNG_SIGNATURE = b"\x89PNG\r\n\x1a\n"

# ---------------------------------------------------------------------------
# 1. Normative Token Set — Kaleido Archival Day
# ---------------------------------------------------------------------------

KALEIDO_ARCHIVAL_DAY_TOKENS: Dict[str, Any] = {
    "theme_id": THEME_ID,
    "display_name": THEME_DISPLAY_NAME,
    "paired_night_theme_id": PAIRED_NIGHT_THEME_ID,
    "era_synthesis": "1890s Florentine Letterpress & Swiss Horology x 2027 300-PPI Kaleido-3 Color E-Ink",
    "surfaces": {
        "canvas_vellum": "#F4EFE4",
        "plate_surface": "#FAF7F0",
        "plate_alt": "#EAE3D2",
        "seal_relief_white": "#FFFFFF",
    },
    "inks": {
        "ink_primary": "#161513",
        "ink_secondary": "#3D3932",
        "rule_sharp": "#1B1917",
        "rule_hairline": "#756D5E",
        "arch_outer_ink": "#181614",
        "arch_inner_rule": "#8A8170",
    },
    "mineral_pigments": {
        "cinnabar_wax": {
            "hex": "#A62B22",
            "paired_ink": "#FFFFFF",
            "alt_vellum_ink": "#FAF7F0",
            "role": "Selfware Fox Wax Seal vermilion & firewall [DENY] seal",
            "min_surface_contrast": 5.8,
            "min_paired_ink_contrast": 6.7,
        },
        "prussian_cobalt": {
            "hex": "#19445C",
            "paired_ink": "#FAF7F0",
            "role": "Primary chamfered action plate fill & [BOUND] socket stamp",
            "min_surface_contrast": 8.9,
            "min_paired_ink_contrast": 8.9,
        },
        "verdigris_patina": {
            "hex": "#1E5647",
            "paired_ink": "#FAF7F0",
            "role": "Verified 0 B CLOUD, Air-Gap [ACTIVE], & SEALED ON SILICON stamp",
            "min_surface_contrast": 7.6,
            "min_paired_ink_contrast": 7.6,
        },
        "ochre_brass": {
            "hex": "#6E4B11",
            "paired_ink": "#FAF7F0",
            "role": "Thermal/RAM brass gauge bar, horological collet & [STANDBY] stamp",
            "min_surface_contrast": 7.2,
            "min_paired_ink_contrast": 7.2,
        },
    },
    "geometry_laws": {
        "allowed_corner_radii_px": [0, 2],
        "ledger_corner_radius_px": 0,
        "action_plate_corner_radius_px": 2,
        "forbidden_saas_radius_min_px": 8,
        "glassmorphism_blur_allowed": False,
        "double_hairline_border": {
            "outer_px": 1,
            "outer_hex": "#181614",
            "vellum_gap_px": 2,
            "vellum_gap_hex": "#F4EFE4",
            "inner_px": 1,
            "inner_hex": "#8A8170",
        },
        "letterpress_shadow": {
            "offset_x_px": 2,
            "offset_y_px": 2,
            "blur_px": 0,
            "spread_px": 0,
            "color_hex": "#161513",
        },
        "min_tap_plate_dp": 48,
        "min_tap_plate_pt": 44,
        "min_inter_plate_gap_px": 8,
    },
    "candidate_studies_evaluated": [
        {
            "id": "study_a_florentine_letterpress_folio",
            "title": "A. Florentine Letterpress Folio",
            "contribution": "Warm cotton-rag vellum (#F4EFE4), double-ruled frames, engraved Roman serif heads, cinnabar Fox Wax Seal, hard 2px impression shadows",
        },
        {
            "id": "study_b_swiss_horological_instrument",
            "title": "B. Swiss Horological Instrument",
            "contribution": "60-tick precision chronometer dial, mitered 90-degree corner brackets, chamfered 2px push-plates, segmented brass bar gauges",
        },
        {
            "id": "study_c_kyoto_mineral_woodblock",
            "title": "C. Kyoto Mineral Woodblock",
            "contribution": "Desaturated natural mineral pigments (cinnabar, Prussian cobalt, verdigris patina, ochre brass) tuned for Kaleido-3 CFA reflectance",
        },
        {
            "id": "study_d_venetian_cartographic_ledger",
            "title": "D. Venetian Cartographic Ledger",
            "contribution": "0px orthogonal double-entry socket registers, tabular lining monospace telemetry, guilloche post-quantum certificate indenture",
        },
    ],
}

# Bit-exact normalized [0, 1] Selfware Fox Wax Seal geometry
FOX_HEAD_OUTLINE: Tuple[Tuple[float, float], ...] = (
    (0.50, 0.75),
    (0.35, 0.58),
    (0.28, 0.45),
    (0.30, 0.26),
    (0.43, 0.37),
    (0.50, 0.35),
    (0.57, 0.37),
    (0.70, 0.26),
    (0.72, 0.45),
    (0.65, 0.58),
)
FOX_LEFT_CHEEK_FACET: Tuple[Tuple[float, float], ...] = (
    (0.50, 0.71),
    (0.37, 0.56),
    (0.44, 0.48),
)
FOX_RIGHT_CHEEK_FACET: Tuple[Tuple[float, float], ...] = (
    (0.50, 0.71),
    (0.63, 0.56),
    (0.56, 0.48),
)
FOX_FOREHEAD_CREST: Tuple[Tuple[float, float], ...] = (
    (0.50, 0.55),
    (0.45, 0.41),
    (0.50, 0.37),
    (0.55, 0.41),
)
FOX_LEFT_EYE: Tuple[float, float] = (0.42, 0.50)
FOX_RIGHT_EYE: Tuple[float, float] = (0.58, 0.50)
FOX_NOSE_TIP: Tuple[float, float] = (0.50, 0.72)


# ---------------------------------------------------------------------------
# 2. Colorimetric & W3C WCAG 2.1 Verification Engine
# ---------------------------------------------------------------------------

def hex_to_rgb(hex_color: str) -> Tuple[int, int, int]:
    """Parse `#RRGGBB` into an `(R, G, B)` integer tuple in `0..255`."""
    cleaned = hex_color.strip()
    if cleaned.startswith("#"):
        cleaned = cleaned[1:]
    if len(cleaned) != 6 or not all(ch in "0123456789abcdefABCDEF" for ch in cleaned):
        raise ValueError(f"Invalid 6-digit hex color: {hex_color!r}")
    return int(cleaned[0:2], 16), int(cleaned[2:4], 16), int(cleaned[4:6], 16)


def srgb_channel_to_linear(channel_8bit: int) -> float:
    """Convert an 8-bit sRGB channel (`0..255`) to IEC 61966-2-1 linear light."""
    c = max(0.0, min(1.0, channel_8bit / 255.0))
    if c <= 0.04045:
        return c / 12.92
    return ((c + 0.055) / 1.055) ** 2.4


def relative_luminance(hex_color: str) -> float:
    """Compute exact W3C WCAG 2.1 relative luminance `L` in `[0.0, 1.0]`."""
    r, g, b = hex_to_rgb(hex_color)
    return (
        0.2126 * srgb_channel_to_linear(r)
        + 0.7152 * srgb_channel_to_linear(g)
        + 0.0722 * srgb_channel_to_linear(b)
    )


def contrast_ratio(fg_hex: str, bg_hex: str) -> float:
    """Compute exact W3C WCAG 2.1 contrast ratio `(L_max + 0.05) / (L_min + 0.05)`."""
    l1 = relative_luminance(fg_hex)
    l2 = relative_luminance(bg_hex)
    hi = max(l1, l2)
    lo = min(l1, l2)
    return (hi + 0.05) / (lo + 0.05)


def measure_mineral_pigment_optics(
    pigment_hex: str,
    vellum_hex: str = "#F4EFE4",
    cfa_vellum_floor: float = 0.18,
) -> Dict[str, float]:
    """Measure sRGB chroma, Kaleido-3 CFA reflected HSV saturation, and raw sRGB HSV/HSL.

    Kaleido-3 passive Color Filter Array (CFA) microfilters reflect ambient illumination
    with an ~18% cotton-rag vellum front-sheet Fresnel scatter floor:
    `C_cfa = (1 - floor) * C_pigment + floor * C_vellum`.
    """
    r, g, b = hex_to_rgb(pigment_hex)
    vr, vg, vb = hex_to_rgb(vellum_hex)
    rf, gf, bf = r / 255.0, g / 255.0, b / 255.0
    vrf, vgf, vbf = vr / 255.0, vg / 255.0, vb / 255.0

    _, raw_hsv_s, raw_hsv_v = colorsys.rgb_to_hsv(rf, gf, bf)
    _, raw_hls_l, raw_hls_s = colorsys.rgb_to_hls(rf, gf, bf)
    srgb_chroma = max(rf, gf, bf) - min(rf, gf, bf)

    keep = 1.0 - cfa_vellum_floor
    kr = keep * rf + cfa_vellum_floor * vrf
    kg = keep * gf + cfa_vellum_floor * vgf
    kb = keep * bf + cfa_vellum_floor * vbf
    _, cfa_hsv_s, cfa_hsv_v = colorsys.rgb_to_hsv(kr, kg, kb)

    return {
        "srgb_chroma": round(srgb_chroma, 4),
        "kaleido_cfa_hsv_saturation": round(cfa_hsv_s, 4),
        "kaleido_cfa_hsv_value": round(cfa_hsv_v, 4),
        "raw_srgb_hsv_saturation": round(raw_hsv_s, 4),
        "raw_srgb_hsv_value": round(raw_hsv_v, 4),
        "raw_srgb_hsl_saturation": round(raw_hls_s, 4),
        "raw_srgb_hsl_lightness": round(raw_hls_l, 4),
        "max_channel_8bit": float(max(r, g, b)),
    }


def verify_kaleido_day_tokens(tokens: Optional[Dict[str, Any]] = None) -> Dict[str, Any]:
    """Run exhaustive W3C WCAG 2.1 & Kaleido-3 optical checks on `KALEIDO_ARCHIVAL_DAY_TOKENS`."""
    spec = tokens or KALEIDO_ARCHIVAL_DAY_TOKENS
    surfaces = spec["surfaces"]
    inks = spec["inks"]
    pigments = spec["mineral_pigments"]
    geom = spec["geometry_laws"]

    checks: List[Dict[str, Any]] = []
    violations: List[str] = []

    def record_contrast(
        check_id: str,
        fg_hex: str,
        bg_hex: str,
        min_required: float,
        wcag_tier: str,
    ) -> float:
        measured = round(contrast_ratio(fg_hex, bg_hex), 3)
        passed = measured >= min_required
        checks.append(
            {
                "id": check_id,
                "fg": fg_hex,
                "bg": bg_hex,
                "measured_contrast": measured,
                "min_required": min_required,
                "wcag_tier": wcag_tier,
                "passed": passed,
            }
        )
        if not passed:
            violations.append(
                f"{check_id}: contrast {measured:.3f}:1 < required {min_required:.2f}:1 ({fg_hex} vs {bg_hex})"
            )
        return measured

    plate = surfaces["plate_surface"]
    vellum = surfaces["canvas_vellum"]
    alt = surfaces["plate_alt"]

    record_contrast("ink_primary_on_plate_surface", inks["ink_primary"], plate, 14.8, "WCAG_AAA_14_8")
    record_contrast("ink_primary_on_canvas_vellum", inks["ink_primary"], vellum, 14.0, "WCAG_AAA")
    record_contrast("ink_primary_on_plate_alt", inks["ink_primary"], alt, 12.0, "WCAG_AAA")
    record_contrast("ink_secondary_on_plate_surface", inks["ink_secondary"], plate, 9.4, "WCAG_AAA_9_4")
    record_contrast("ink_secondary_on_canvas_vellum", inks["ink_secondary"], vellum, 9.0, "WCAG_AAA")
    record_contrast("rule_sharp_on_plate_surface", inks["rule_sharp"], plate, 13.5, "WCAG_AAA_BORDER")
    record_contrast("rule_hairline_on_plate_surface", inks["rule_hairline"], plate, 3.8, "WCAG_1_4_11")
    record_contrast("rule_hairline_on_canvas_vellum", inks["rule_hairline"], vellum, 3.8, "WCAG_1_4_11")
    record_contrast("arch_outer_ink_on_plate_surface", inks["arch_outer_ink"], plate, 14.0, "ARCH_BORDER")
    record_contrast("arch_inner_rule_on_plate_surface", inks["arch_inner_rule"], plate, 3.0, "WCAG_1_4_11")

    pigment_reports: Dict[str, Any] = {}
    for pname, pmeta in pigments.items():
        phex = pmeta["hex"]
        paired_ink = pmeta["paired_ink"]
        min_surf = float(pmeta["min_surface_contrast"])
        min_ink = float(pmeta["min_paired_ink_contrast"])

        surf_cr = record_contrast(f"{pname}_on_plate_surface", phex, plate, min_surf, "MINERAL_SURFACE")
        ink_cr = record_contrast(
            f"paired_ink_on_{pname}",
            paired_ink,
            phex,
            min_ink,
            "WCAG_AAA" if min_ink >= 7.0 else "WCAG_AA_HIGH",
        )
        optics = measure_mineral_pigment_optics(phex, vellum_hex=vellum)

        # Enforce zero neon glare: Kaleido-3 CFA HSV saturation <= 0.68, sRGB chroma <= 0.68, max RGB < 220
        cfa_ok = optics["kaleido_cfa_hsv_saturation"] <= 0.68
        chroma_ok = optics["srgb_chroma"] <= 0.68
        no_neon_ok = optics["max_channel_8bit"] <= 215.0
        if not (cfa_ok and chroma_ok and no_neon_ok):
            violations.append(
                f"{pname}: failed Kaleido mineral gamut gate (optics={optics})"
            )

        pigment_reports[pname] = {
            "hex": phex,
            "paired_ink": paired_ink,
            "contrast_on_plate_surface": surf_cr,
            "paired_ink_contrast": ink_cr,
            "optics": optics,
            "kaleido_gamut_passed": cfa_ok and chroma_ok and no_neon_ok,
        }

    # Geometry law assertions
    allowed_radii = tuple(geom["allowed_corner_radii_px"])
    if allowed_radii != (0, 2):
        violations.append(f"allowed_corner_radii_px must be strictly [0, 2], got {allowed_radii}")
    if geom["glassmorphism_blur_allowed"] is not False:
        violations.append("glassmorphism_blur_allowed must be False")
    shadow = geom["letterpress_shadow"]
    if (shadow["offset_x_px"], shadow["offset_y_px"], shadow["blur_px"]) != (2, 2, 0):
        violations.append(f"letterpress_shadow must be 2px 2px 0px, got {shadow}")
    if int(geom["min_tap_plate_dp"]) < 48 or int(geom["min_tap_plate_pt"]) < 44:
        violations.append("min_tap_plate must be >= 48dp / 44pt")

    return {
        "theme_id": spec["theme_id"],
        "passed": len(violations) == 0,
        "total_contrast_checks": len(checks),
        "violations": violations,
        "contrast_checks": checks,
        "mineral_pigment_reports": pigment_reports,
        "luminance_map": {
            key: round(relative_luminance(val), 5)
            for group in (surfaces, inks)
            for key, val in group.items()
        },
    }


# ---------------------------------------------------------------------------
# 3. Strict Anti-Slop CSS & HTML Specification Linter
# ---------------------------------------------------------------------------

_RE_BORDER_RADIUS = re.compile(r"border(?:-(?:top|bottom)-(?:left|right))?-radius\s*:\s*([^;\}]+)", re.IGNORECASE)
_RE_BACKDROP_FILTER = re.compile(r"(?:-webkit-)?backdrop-filter\s*:\s*([^;\}]+)", re.IGNORECASE)
_RE_FILTER_BLUR = re.compile(r"filter\s*:\s*[^;\}]*\bblur\s*\(", re.IGNORECASE)
_RE_BOX_SHADOW = re.compile(r"box-shadow\s*:\s*([^;\}]+)", re.IGNORECASE)
_RE_EXTERNAL_URL = re.compile(r"(?:https?://|//(?:fonts|cdn|unpkg|jsdelivr)|@import\s+url\()", re.IGNORECASE)
_RE_CSS_COMMENT = re.compile(r"/\*.*?\*/", re.DOTALL)
_RE_LENGTH_TOKEN = re.compile(r"(-?\d+(?:\.\d+)?)\s*(px|rem|em|%|pt|vw|vh)?", re.IGNORECASE)


def _length_to_px(val: float, unit: str) -> float:
    u = (unit or "px").lower()
    if u == "px":
        return val
    if u in ("rem", "em"):
        return val * 16.0
    if u == "pt":
        return val * (4.0 / 3.0)
    if u in ("%", "vw", "vh"):
        return 999.0 if val > 0 else 0.0
    return val


def lint_kaleido_archival_css(source_text: str) -> Dict[str, Any]:
    """Lint CSS or HTML source against Neo-Archival Sharp-Edge & Zero-Slop laws.

    Rejects:
      - `border-radius > 2px` (forbids bubbly `>= 8px` cards and `999px`/`50%` pills)
      - `backdrop-filter` / `-webkit-backdrop-filter` (unless `none`)
      - `filter: blur(...)`
      - `box-shadow` with `blur-radius > 0px`
      - External `http://` or `https://` URLs / external font imports
    """
    stripped = _RE_CSS_COMMENT.sub("", source_text)
    violations: List[Dict[str, str]] = []

    for match in _RE_BORDER_RADIUS.finditer(stripped):
        raw_val = match.group(1).strip()
        for num_s, unit_s in _RE_LENGTH_TOKEN.findall(raw_val):
            px_val = _length_to_px(float(num_s), unit_s)
            if px_val < 0.0 or px_val > 2.0 or px_val not in (0.0, 2.0):
                violations.append(
                    {
                        "rule": "zero_pill_sharp_corner_radius",
                        "detail": f"Forbidden border-radius '{raw_val}' ({px_val:.2f}px); strictly 0px or 2px allowed",
                    }
                )
                break

    for match in _RE_BACKDROP_FILTER.finditer(stripped):
        raw_val = match.group(1).strip().lower()
        if raw_val != "none":
            violations.append(
                {
                    "rule": "no_glassmorphic_backdrop_filter",
                    "detail": f"Forbidden backdrop-filter '{raw_val}'; glassmorphic blur causes E-Ink ghosting",
                }
            )

    if _RE_FILTER_BLUR.search(stripped):
        violations.append(
            {
                "rule": "no_gaussian_filter_blur",
                "detail": "Forbidden filter: blur(...) declaration detected",
            }
        )

    for match in _RE_BOX_SHADOW.finditer(stripped):
        raw_val = match.group(1).strip()
        if raw_val.lower() == "none":
            continue
        for shadow_layer in raw_val.split(","):
            # Remove hex or rgb(...) color tokens before extracting numeric lengths
            cleaned_layer = re.sub(r"#[0-9a-fA-F]{3,8}", " ", shadow_layer)
            cleaned_layer = re.sub(r"rgba?\([^)]*\)", " ", cleaned_layer, flags=re.IGNORECASE)
            cleaned_layer = cleaned_layer.replace("inset", " ")
            lengths = [
                _length_to_px(float(n), u)
                for n, u in _RE_LENGTH_TOKEN.findall(cleaned_layer)
            ]
            # CSS box-shadow order: offset-x, offset-y, [blur-radius], [spread-radius]
            if len(lengths) >= 3 and lengths[2] > 0.0:
                violations.append(
                    {
                        "rule": "hard_letterpress_zero_blur_shadow",
                        "detail": f"Forbidden box-shadow blur {lengths[2]:.2f}px in '{raw_val}'; blur must be 0px",
                    }
                )
                break

    for match in _RE_EXTERNAL_URL.finditer(stripped):
        violations.append(
            {
                "rule": "zero_external_network_urls",
                "detail": f"Forbidden external URL reference '{match.group(0)}'; must be 100% self-contained",
            }
        )

    return {
        "passed": len(violations) == 0,
        "violation_count": len(violations),
        "violations": violations,
    }


# ---------------------------------------------------------------------------
# 4. Dual-Register Custom Bitmap Typography (7x9 Engraved Serif + 5x7 Mono)
# ---------------------------------------------------------------------------

# 7x9 Engraved Roman Serif uppercase + digits with 1px horizontal serif terminals
_FONT_SERIF_7X9: Dict[str, Tuple[str, ...]] = {
    "A": (
        "0011100",
        "0010100",
        "0100010",
        "0100010",
        "0111110",
        "1000001",
        "1000001",
        "1000001",
        "1110111",
    ),
    "B": (
        "1111110",
        "0100001",
        "0100001",
        "0100001",
        "0111110",
        "0100001",
        "0100001",
        "0100001",
        "1111110",
    ),
    "C": (
        "0011111",
        "0100001",
        "1000000",
        "1000000",
        "1000000",
        "1000000",
        "1000000",
        "0100001",
        "0011110",
    ),
    "D": (
        "1111100",
        "0100010",
        "0100001",
        "0100001",
        "0100001",
        "0100001",
        "0100001",
        "0100010",
        "1111100",
    ),
    "E": (
        "1111111",
        "0100001",
        "0100000",
        "0100100",
        "0111100",
        "0100100",
        "0100000",
        "0100001",
        "1111111",
    ),
    "F": (
        "1111111",
        "0100001",
        "0100000",
        "0100100",
        "0111100",
        "0100100",
        "0100000",
        "0100000",
        "1110000",
    ),
    "G": (
        "0011111",
        "0100001",
        "1000000",
        "1000000",
        "1001111",
        "1000010",
        "1000010",
        "0100010",
        "0011110",
    ),
    "H": (
        "1110111",
        "0100010",
        "0100010",
        "0100010",
        "0111110",
        "0100010",
        "0100010",
        "0100010",
        "1110111",
    ),
    "I": (
        "0111110",
        "0001000",
        "0001000",
        "0001000",
        "0001000",
        "0001000",
        "0001000",
        "0001000",
        "0111110",
    ),
    "J": (
        "0011111",
        "0000100",
        "0000100",
        "0000100",
        "0000100",
        "0000100",
        "1000100",
        "1000100",
        "0111000",
    ),
    "K": (
        "1110111",
        "0100010",
        "0100100",
        "0101000",
        "0110000",
        "0101000",
        "0100100",
        "0100010",
        "1110111",
    ),
    "L": (
        "1110000",
        "0100000",
        "0100000",
        "0100000",
        "0100000",
        "0100000",
        "0100000",
        "0100001",
        "1111111",
    ),
    "M": (
        "1100011",
        "0110110",
        "0101010",
        "0101010",
        "0101010",
        "0100010",
        "0100010",
        "0100010",
        "1110111",
    ),
    "N": (
        "1100111",
        "0110010",
        "0101010",
        "0101010",
        "0100110",
        "0100110",
        "0100010",
        "0100010",
        "1110010",
    ),
    "O": (
        "0011100",
        "0100010",
        "1000001",
        "1000001",
        "1000001",
        "1000001",
        "1000001",
        "0100010",
        "0011100",
    ),
    "P": (
        "1111110",
        "0100001",
        "0100001",
        "0100001",
        "0111110",
        "0100000",
        "0100000",
        "0100000",
        "1110000",
    ),
    "Q": (
        "0011100",
        "0100010",
        "1000001",
        "1000001",
        "1000001",
        "1001001",
        "1000101",
        "0100010",
        "0011101",
    ),
    "R": (
        "1111110",
        "0100001",
        "0100001",
        "0100001",
        "0111110",
        "0101000",
        "0100100",
        "0100010",
        "1110011",
    ),
    "S": (
        "0111111",
        "1000001",
        "1000000",
        "0110000",
        "0011100",
        "0000110",
        "0000001",
        "1000001",
        "1111110",
    ),
    "T": (
        "1111111",
        "1001001",
        "0001000",
        "0001000",
        "0001000",
        "0001000",
        "0001000",
        "0001000",
        "0011100",
    ),
    "U": (
        "1110111",
        "0100010",
        "0100010",
        "0100010",
        "0100010",
        "0100010",
        "0100010",
        "0100010",
        "0011100",
    ),
    "V": (
        "1110111",
        "0100010",
        "0100010",
        "0100010",
        "0010100",
        "0010100",
        "0010100",
        "0001000",
        "0001000",
    ),
    "W": (
        "1100011",
        "0100010",
        "0100010",
        "0101010",
        "0101010",
        "0101010",
        "0110110",
        "0010100",
        "0010100",
    ),
    "X": (
        "1110111",
        "0100010",
        "0010100",
        "0010100",
        "0001000",
        "0010100",
        "0010100",
        "0100010",
        "1110111",
    ),
    "Y": (
        "1110111",
        "0100010",
        "0010100",
        "0010100",
        "0001000",
        "0001000",
        "0001000",
        "0001000",
        "0011100",
    ),
    "Z": (
        "1111111",
        "1000010",
        "0000100",
        "0001000",
        "0010000",
        "0100000",
        "0100000",
        "1000001",
        "1111111",
    ),
    "0": (
        "0011100",
        "0100010",
        "1000011",
        "1000101",
        "1001001",
        "1010001",
        "1100001",
        "0100010",
        "0011100",
    ),
    "1": (
        "0001000",
        "0011000",
        "0101000",
        "0001000",
        "0001000",
        "0001000",
        "0001000",
        "0001000",
        "0111110",
    ),
    "2": (
        "0111100",
        "1000010",
        "0000010",
        "0000100",
        "0001000",
        "0010000",
        "0100000",
        "1000001",
        "1111111",
    ),
    "3": (
        "0111100",
        "1000010",
        "0000010",
        "0000100",
        "0011100",
        "0000010",
        "0000010",
        "1000010",
        "0111100",
    ),
    "4": (
        "0000100",
        "0001100",
        "0010100",
        "0100100",
        "1000100",
        "1111111",
        "0000100",
        "0000100",
        "0001110",
    ),
    "5": (
        "1111110",
        "1000000",
        "1000000",
        "1111100",
        "0000010",
        "0000010",
        "0000010",
        "1000010",
        "0111100",
    ),
    "6": (
        "0011110",
        "0100000",
        "1000000",
        "1011100",
        "1100010",
        "1000010",
        "1000010",
        "0100010",
        "0011100",
    ),
    "7": (
        "1111111",
        "1000010",
        "0000100",
        "0000100",
        "0001000",
        "0001000",
        "0010000",
        "0010000",
        "0010000",
    ),
    "8": (
        "0111100",
        "1000010",
        "1000010",
        "0100100",
        "0011000",
        "0100100",
        "1000010",
        "1000010",
        "0111100",
    ),
    "9": (
        "0011100",
        "0100010",
        "1000010",
        "1000010",
        "0111110",
        "0000010",
        "0000010",
        "0000100",
        "0111000",
    ),
    ":": (
        "0000000",
        "0000000",
        "0011000",
        "0011000",
        "0000000",
        "0011000",
        "0011000",
        "0000000",
        "0000000",
    ),
    "-": (
        "0000000",
        "0000000",
        "0000000",
        "0000000",
        "0111110",
        "0000000",
        "0000000",
        "0000000",
        "0000000",
    ),
    ".": (
        "0000000",
        "0000000",
        "0000000",
        "0000000",
        "0000000",
        "0000000",
        "0000000",
        "0011000",
        "0011000",
    ),
    "/": (
        "0000010",
        "0000010",
        "0000100",
        "0001000",
        "0001000",
        "0010000",
        "0100000",
        "0100000",
        "0000000",
    ),
    " ": (
        "0000000",
        "0000000",
        "0000000",
        "0000000",
        "0000000",
        "0000000",
        "0000000",
        "0000000",
        "0000000",
    ),
}

# 5x7 Crisp Tabular Monospace font for IPv4 endpoints, hex fingerprints, and badges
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
    "&": ("01100", "10010", "10100", "01000", "10101", "10010", "01101"),
    "*": ("00000", "10101", "01110", "11111", "01110", "10101", "00000"),
    "'": ("00100", "00100", "00000", "00000", "00000", "00000", "00000"),
    " ": ("00000", "00000", "00000", "00000", "00000", "00000", "00000"),
}


# ---------------------------------------------------------------------------
# 5. Pure-Stdlib RGB24 PNG Encoder & Archival Letterpress Canvas
# ---------------------------------------------------------------------------

def _png_chunk(tag: bytes, data: bytes) -> bytes:
    crc = zlib.crc32(tag + data) & 0xFFFFFFFF
    return struct.pack(">I", len(data)) + tag + data + struct.pack(">I", crc)


def encode_png_rgb(width: int, height: int, rgb_buffer: bytes) -> bytes:
    """Encode packed RGB24 pixels into a valid PNG image using stdlib `zlib` + `struct`."""
    stride = width * 3
    if len(rgb_buffer) != stride * height:
        raise ValueError(f"RGB buffer size {len(rgb_buffer)} != {stride * height}")
    raw = bytearray()
    for y in range(height):
        raw.append(0)  # Filter type 0 (None)
        raw.extend(rgb_buffer[y * stride : (y + 1) * stride])
    ihdr = struct.pack(">IIBBBBB", width, height, 8, 2, 0, 0, 0)
    idat = zlib.compress(bytes(raw), level=6)
    return (
        _PNG_SIGNATURE
        + _png_chunk(b"IHDR", ihdr)
        + _png_chunk(b"IDAT", idat)
        + _png_chunk(b"IEND", b"")
    )


def inspect_png_bytes(png_bytes: bytes) -> Dict[str, Any]:
    """Validate PNG header, IHDR dimensions, CRC-32 integrity, and chunk completeness."""
    if len(png_bytes) < 33 or png_bytes[:8] != _PNG_SIGNATURE or png_bytes[12:16] != b"IHDR":
        raise ValueError("Invalid PNG signature or missing leading IHDR chunk")
    pos = 8
    width = 0
    height = 0
    seen_chunks: List[str] = []
    while pos < len(png_bytes):
        if pos + 12 > len(png_bytes):
            raise ValueError("Truncated PNG chunk header")
        length = struct.unpack(">I", png_bytes[pos : pos + 4])[0]
        tag = png_bytes[pos + 4 : pos + 8]
        if pos + 12 + length > len(png_bytes):
            raise ValueError("Truncated PNG chunk payload")
        payload = png_bytes[pos + 8 : pos + 8 + length]
        expected_crc = struct.unpack(">I", png_bytes[pos + 8 + length : pos + 12 + length])[0]
        actual_crc = zlib.crc32(tag + payload) & 0xFFFFFFFF
        if expected_crc != actual_crc:
            raise ValueError(f"CRC mismatch on chunk {tag!r}")
        tag_str = tag.decode("ascii")
        seen_chunks.append(tag_str)
        if tag == b"IHDR":
            width, height = struct.unpack(">II", payload[:8])
        pos += 12 + length
    if "IHDR" not in seen_chunks or "IDAT" not in seen_chunks or seen_chunks[-1] != "IEND":
        raise ValueError(f"Incomplete PNG chunks: {seen_chunks}")
    return {"width": width, "height": height, "chunks": seen_chunks, "byte_length": len(png_bytes)}


def _point_in_poly(x: float, y: float, poly: Sequence[Tuple[float, float]]) -> bool:
    inside = False
    n = len(poly)
    j = n - 1
    for i in range(n):
        xi, yi = poly[i]
        xj, yj = poly[j]
        if ((yi > y) != (yj > y)) and (x < (xj - xi) * (y - yi) / ((yj - yi) or 1e-12) + xi):
            inside = not inside
        j = i
    return inside


def _wax_contour_points(sample_count: int = 96, lobes: int = 12) -> List[Tuple[float, float]]:
    pts: List[Tuple[float, float]] = []
    for idx in range(sample_count):
        theta = (idx / float(sample_count)) * (2.0 * math.pi)
        harmonic = 0.018 * math.sin(lobes * theta) + 0.012 * math.cos(6.0 * theta + 0.6)
        r = 0.418 + harmonic
        pts.append((0.5 + r * math.cos(theta), 0.5 + r * math.sin(theta)))
    return pts


def _dist_point_to_segment(
    px: float,
    py: float,
    ax: float,
    ay: float,
    bx: float,
    by: float,
) -> float:
    vx = bx - ax
    vy = by - ay
    wx = px - ax
    wy = py - ay
    denom = vx * vx + vy * vy
    if denom <= 1e-12:
        return math.hypot(px - ax, py - ay)
    t = max(0.0, min(1.0, (wx * vx + wy * vy) / denom))
    proj_x = ax + t * vx
    proj_y = ay + t * vy
    return math.hypot(px - proj_x, py - proj_y)


class ArchivalCanvas:
    """High-craft pure-stdlib RGB24 rasterizer with cotton-rag paper texture & layout audit."""

    def __init__(self, width: int, height: int, base_hex: str = "#F4EFE4") -> None:
        self.width = width
        self.height = height
        self.stride = width * 3
        r0, g0, b0 = hex_to_rgb(base_hex)
        self.buf = bytearray(width * height * 3)
        self.text_boxes: List[Dict[str, Any]] = []
        self.tap_plates: List[Dict[str, Any]] = []
        self.screen_viewports: Dict[str, Tuple[int, int, int, int]] = {}
        self._fill_cotton_rag_ground(r0, g0, b0)

    def _fill_cotton_rag_ground(self, r0: int, g0: int, b0: int) -> None:
        """Apply a subtle `+-2` deterministic paper-fiber micro-grain across the vellum sheet."""
        tile_w = 256
        tiles: List[bytes] = []
        for ty in range(16):
            row_tile = bytearray(tile_w * 3)
            for tx in range(tile_w):
                # Deterministic integer hash for fine cotton-rag paper fibers
                h = ((tx * 73 + ty * 151) ^ (tx * ty * 19)) & 31
                delta = 0
                if h == 0:
                    delta = -2
                elif h in (1, 2, 3):
                    delta = -1
                elif h in (28, 29, 30):
                    delta = 1
                elif h == 31:
                    delta = 2
                # Subtle horizontal laid-paper watermark line every 8px
                if (ty & 7) == 0 and (tx & 3) != 0:
                    delta -= 1
                off = tx * 3
                row_tile[off] = max(0, min(255, r0 + delta))
                row_tile[off + 1] = max(0, min(255, g0 + delta))
                row_tile[off + 2] = max(0, min(255, b0 + delta))
            repeats = (self.width + tile_w - 1) // tile_w
            full_row = (bytes(row_tile) * repeats)[: self.stride]
            tiles.append(full_row)

        for y in range(self.height):
            start = y * self.stride
            self.buf[start : start + self.stride] = tiles[y & 15]

    def fill_rect(self, x: int, y: int, w: int, h: int, color_hex: str) -> None:
        if w <= 0 or h <= 0:
            return
        x0 = max(0, x)
        y0 = max(0, y)
        x1 = min(self.width, x + w)
        y1 = min(self.height, y + h)
        if x1 <= x0 or y1 <= y0:
            return
        rgb = bytes(hex_to_rgb(color_hex))
        span = rgb * (x1 - x0)
        span_bytes = len(span)
        for yy in range(y0, y1):
            off = yy * self.stride + x0 * 3
            self.buf[off : off + span_bytes] = span

    def fill_chamfer_rect_2px(self, x: int, y: int, w: int, h: int, color_hex: str) -> None:
        """Fill a `2px` chamfered rectangle (strictly `corner_radius_px = 2`, zero round pills)."""
        if w <= 4 or h <= 4:
            self.fill_rect(x, y, w, h, color_hex)
            return
        self.fill_rect(x + 2, y, w - 4, 1, color_hex)
        self.fill_rect(x + 1, y + 1, w - 2, 1, color_hex)
        self.fill_rect(x, y + 2, w, h - 4, color_hex)
        self.fill_rect(x + 1, y + h - 2, w - 2, 1, color_hex)
        self.fill_rect(x + 2, y + h - 1, w - 4, 1, color_hex)

    def stroke_rect(self, x: int, y: int, w: int, h: int, color_hex: str, thickness: int = 1) -> None:
        t = max(1, thickness)
        self.fill_rect(x, y, w, t, color_hex)
        self.fill_rect(x, y + h - t, w, t, color_hex)
        self.fill_rect(x, y, t, h, color_hex)
        self.fill_rect(x + w - t, y, t, h, color_hex)

    def stroke_chamfer_rect_2px(
        self,
        x: int,
        y: int,
        w: int,
        h: int,
        border_hex: str,
        fill_hex: str,
        thickness: int = 1,
    ) -> None:
        """Draw a `2px` chamfered plate with crisp `1px` or `2px` bevel border."""
        self.fill_chamfer_rect_2px(x, y, w, h, border_hex)
        inset = max(1, thickness)
        self.fill_chamfer_rect_2px(x + inset, y + inset, w - 2 * inset, h - 2 * inset, fill_hex)

    def draw_double_hairline_frame(
        self,
        x: int,
        y: int,
        w: int,
        h: int,
        outer_hex: str = "#181614",
        gap_hex: str = "#F4EFE4",
        inner_hex: str = "#8A8170",
        interior_hex: Optional[str] = "#FAF7F0",
    ) -> None:
        """Draw normative 1px outer ink + 2px inner vellum gap + 1px inner rule frame."""
        self.stroke_rect(x, y, w, h, outer_hex, thickness=1)
        self.stroke_rect(x + 1, y + 1, w - 2, h - 2, gap_hex, thickness=2)
        self.stroke_rect(x + 3, y + 3, w - 6, h - 6, inner_hex, thickness=1)
        if interior_hex is not None:
            self.fill_rect(x + 4, y + 4, w - 8, h - 8, interior_hex)

    def draw_mitered_brackets(
        self,
        x: int,
        y: int,
        w: int,
        h: int,
        arm_px: int = 10,
        thickness: int = 2,
        color_hex: str = "#1B1917",
    ) -> None:
        """Draw 90-degree horological mitered corner L-brackets at all 4 corners."""
        # Top-left
        self.fill_rect(x, y, arm_px, thickness, color_hex)
        self.fill_rect(x, y, thickness, arm_px, color_hex)
        # Top-right
        self.fill_rect(x + w - arm_px, y, arm_px, thickness, color_hex)
        self.fill_rect(x + w - thickness, y, thickness, arm_px, color_hex)
        # Bottom-left
        self.fill_rect(x, y + h - thickness, arm_px, thickness, color_hex)
        self.fill_rect(x, y + h - arm_px, thickness, arm_px, color_hex)
        # Bottom-right
        self.fill_rect(x + w - arm_px, y + h - thickness, arm_px, thickness, color_hex)
        self.fill_rect(x + w - thickness, y + h - arm_px, thickness, arm_px, color_hex)

    def draw_guilloche_frame(
        self,
        x: int,
        y: int,
        w: int,
        h: int,
        outer_hex: str = "#181614",
        band_bg_hex: str = "#EAE3D2",
        weave_hex: str = "#6E4B11",
        inner_hex: str = "#1B1917",
        interior_hex: str = "#FAF7F0",
    ) -> None:
        """Draw a crisp geometric guilloche diamond-wave security border for Screen 4."""
        band = 8
        self.fill_rect(x, y, w, h, band_bg_hex)
        self.stroke_rect(x, y, w, h, outer_hex, thickness=1)
        weave_rgb = hex_to_rgb(weave_hex)
        alt_rgb = hex_to_rgb("#8A8170")

        # Horizontal top & bottom diamond-chevron wave bands
        for dx in range(2, w - 2):
            phase = dx % 8
            wave_y = abs(phase - 4)  # 0..4 zigzag chevron
            for top_base in (y + 2, y + h - band + 1):
                py = top_base + min(4, wave_y)
                self._set_pixel_rgb(x + dx, py, weave_rgb)
                mirror_py = top_base + (4 - min(4, wave_y))
                if (dx & 1) == 0:
                    self._set_pixel_rgb(x + dx, mirror_py, alt_rgb)

        # Vertical left & right diamond-chevron wave bands
        for dy in range(2, h - 2):
            phase = dy % 8
            wave_x = abs(phase - 4)
            for left_base in (x + 2, x + w - band + 1):
                px = left_base + min(4, wave_x)
                self._set_pixel_rgb(px, y + dy, weave_rgb)
                mirror_px = left_base + (4 - min(4, wave_x))
                if (dy & 1) == 0:
                    self._set_pixel_rgb(mirror_px, y + dy, alt_rgb)

        self.stroke_rect(x + band, y + band, w - 2 * band, h - 2 * band, inner_hex, thickness=1)
        self.fill_rect(x + band + 1, y + band + 1, w - 2 * (band + 1), h - 2 * (band + 1), interior_hex)
        # Corner security rosettes (6x6 brass squares)
        for rx, ry in (
            (x + 1, y + 1),
            (x + w - band, y + 1),
            (x + 1, y + h - band),
            (x + w - band, y + h - band),
        ):
            self.fill_rect(rx, ry, band - 1, band - 1, weave_hex)
            self.fill_rect(rx + 2, ry + 2, band - 5, band - 5, interior_hex)

    def _set_pixel_rgb(self, x: int, y: int, rgb: Tuple[int, int, int]) -> None:
        if 0 <= x < self.width and 0 <= y < self.height:
            off = y * self.stride + x * 3
            self.buf[off] = rgb[0]
            self.buf[off + 1] = rgb[1]
            self.buf[off + 2] = rgb[2]

    def _blend_pixel_rgb(self, x: int, y: int, rgb: Tuple[int, int, int], alpha: float) -> None:
        if alpha <= 0.0:
            return
        if alpha >= 1.0:
            self._set_pixel_rgb(x, y, rgb)
            return
        if 0 <= x < self.width and 0 <= y < self.height:
            off = y * self.stride + x * 3
            inv = 1.0 - alpha
            self.buf[off] = int(self.buf[off] * inv + rgb[0] * alpha + 0.5)
            self.buf[off + 1] = int(self.buf[off + 1] * inv + rgb[1] * alpha + 0.5)
            self.buf[off + 2] = int(self.buf[off + 2] * inv + rgb[2] * alpha + 0.5)

    @staticmethod
    def measure_text(text: str, scale: int = 1, font: str = "mono", tracking_px: int = 0) -> Tuple[int, int]:
        if not text:
            return 0, 0
        gw = 7 if font == "serif" else 5
        gh = 9 if font == "serif" else 7
        gap = max(1, scale) + tracking_px
        total_w = len(text) * (gw * scale) + (len(text) - 1) * gap
        total_h = gh * scale
        return total_w, total_h

    def draw_text(
        self,
        x: int,
        y: int,
        text: str,
        color_hex: str,
        *,
        scale: int = 1,
        font: str = "mono",
        tracking_px: int = 0,
        align: str = "left",
        screen_id: str = "sheet",
        record_box: bool = True,
    ) -> Tuple[int, int, int, int]:
        """Draw crisp bitmap typography (`font='serif'` or `'mono'`) and record bounding box."""
        upper = text.upper()
        tw, th = self.measure_text(upper, scale=scale, font=font, tracking_px=tracking_px)
        draw_x = x
        if align == "center":
            draw_x = x - tw // 2
        elif align == "right":
            draw_x = x - tw

        glyph_map = _FONT_SERIF_7X9 if font == "serif" else _FONT_MONO_5X7
        fallback = glyph_map[" "]
        gw = 7 if font == "serif" else 5
        gap = max(1, scale) + tracking_px
        rgb = bytes(hex_to_rgb(color_hex))
        px_span = rgb * scale

        cursor_x = draw_x
        for ch in upper:
            rows = glyph_map.get(ch, _FONT_MONO_5X7.get(ch, fallback))
            ch_w = len(rows[0])
            for ry, row_bits in enumerate(rows):
                py0 = y + ry * scale
                if py0 >= self.height or py0 + scale <= 0:
                    continue
                for rx, bit in enumerate(row_bits):
                    if bit == "1":
                        px0 = cursor_x + rx * scale
                        if 0 <= px0 and px0 + scale <= self.width:
                            for sy in range(scale):
                                yy = py0 + sy
                                if 0 <= yy < self.height:
                                    off = yy * self.stride + px0 * 3
                                    self.buf[off : off + 3 * scale] = px_span
            cursor_x += (ch_w if font != "serif" or ch in _FONT_SERIF_7X9 else gw) * scale + gap

        bbox = (draw_x, y, draw_x + tw, y + th)
        if record_box and tw > 0:
            self.text_boxes.append(
                {
                    "text": upper,
                    "screen": screen_id,
                    "font": font,
                    "scale": scale,
                    "x0": bbox[0],
                    "y0": bbox[1],
                    "x1": bbox[2],
                    "y1": bbox[3],
                }
            )
        return bbox

    def draw_action_plate(
        self,
        *,
        plate_id: str,
        screen_id: str,
        x: int,
        y: int,
        w: int,
        h: int,
        fill_hex: str,
        ink_hex: str,
        label: str,
        sublabel: Optional[str] = None,
        border_hex: str = "#161513",
        border_px: int = 1,
        label_scale: int = 2,
    ) -> None:
        """Draw a `2px` chamfered tactile action plate (`>= 48dp`) with hard `2px, 2px, 0px` shadow."""
        # Hard 2px, 2px, 0px letterpress ink drop-shadow
        self.fill_chamfer_rect_2px(x + 2, y + 2, w, h, "#161513")
        self.stroke_chamfer_rect_2px(x, y, w, h, border_hex=border_hex, fill_hex=fill_hex, thickness=border_px)

        cx = x + w // 2
        if sublabel:
            _, lh = self.measure_text(label, scale=label_scale, font="mono")
            _, sh = self.measure_text(sublabel, scale=1, font="mono")
            total_h = lh + 6 + sh
            top_y = y + (h - total_h) // 2
            self.draw_text(cx, top_y, label, ink_hex, scale=label_scale, font="mono", align="center", screen_id=screen_id)
            self.draw_text(cx, top_y + lh + 6, sublabel, ink_hex, scale=1, font="mono", align="center", screen_id=screen_id)
        else:
            _, lh = self.measure_text(label, scale=label_scale, font="mono")
            top_y = y + (h - lh) // 2
            self.draw_text(cx, top_y, label, ink_hex, scale=label_scale, font="mono", align="center", screen_id=screen_id)

        self.tap_plates.append(
            {
                "id": plate_id,
                "screen": screen_id,
                "x0": x,
                "y0": y,
                "w": w,
                "h": h,
                "corner_radius_px": 2,
                "shadow_offset_px": [2, 2],
                "shadow_blur_px": 0,
            }
        )

    def draw_stamp_badge(
        self,
        x: int,
        y: int,
        w: int,
        h: int,
        fill_hex: str,
        ink_hex: str,
        label: str,
        *,
        screen_id: str,
        double_inset: bool = True,
    ) -> None:
        """Draw a sharp `0px` mineral woodblock/letterpress verification stamp."""
        self.fill_rect(x, y, w, h, fill_hex)
        self.stroke_rect(x, y, w, h, "#161513", thickness=1)
        if double_inset and w > 10 and h > 10:
            self.stroke_rect(x + 2, y + 2, w - 4, h - 4, ink_hex, thickness=1)
        _, th = self.measure_text(label, scale=1, font="mono")
        self.draw_text(
            x + w // 2,
            y + (h - th) // 2,
            label,
            ink_hex,
            scale=1,
            font="mono",
            align="center",
            screen_id=screen_id,
        )

    def draw_fox_wax_seal_2x(self, center_x: int, center_y: int, size_px: int) -> None:
        """Render a 2x2-supersampled Cinnabar Wax octagonal/scalloped Selfware Fox Wax Seal."""
        contour = _wax_contour_points(sample_count=96, lobes=12)
        cinnabar = hex_to_rgb("#A62B22")
        wax_deep = hex_to_rgb("#6E1913")
        wax_mid = hex_to_rgb("#8B221A")
        brass_rim = hex_to_rgb("#D8C39E")
        fox_white = hex_to_rgb("#FFFFFF")
        fox_cheek = hex_to_rgb("#E8D8D2")
        ink_dark = hex_to_rgb("#161513")

        half = size_px // 2
        x_start = center_x - half
        y_start = center_y - half
        sub_offsets = (0.25, 0.75)

        for py in range(size_px):
            iy = y_start + py
            if iy < 0 or iy >= self.height:
                continue
            for px in range(size_px):
                ix = x_start + px
                if ix < 0 or ix >= self.width:
                    continue

                off = iy * self.stride + ix * 3
                bg_r = self.buf[off]
                bg_g = self.buf[off + 1]
                bg_b = self.buf[off + 2]

                acc_r = 0.0
                acc_g = 0.0
                acc_b = 0.0

                for sy_off in sub_offsets:
                    ny = (py + sy_off) / float(size_px)
                    for sx_off in sub_offsets:
                        nx = (px + sx_off) / float(size_px)
                        dx = nx - 0.5
                        dy = ny - 0.5
                        dist = math.hypot(dx, dy)
                        # Octagonal L_inf + L_1 metric for outer engraved brass die border
                        oct_norm = max(abs(dx), abs(dy), (abs(dx) + abs(dy)) * 0.70710678)

                        sr, sg, sb = float(bg_r), float(bg_g), float(bg_b)

                        # Hard offset shadow under wax seal (+1.6% bottom-right)
                        sdx = (nx - 0.016) - 0.5
                        sdy = (ny - 0.016) - 0.5
                        if math.hypot(sdx, sdy) < 0.426:
                            sr, sg, sb = float(ink_dark[0]), float(ink_dark[1]), float(ink_dark[2])

                        # Complete 8-sided outer octagonal architectural ink ring
                        if 0.456 <= oct_norm <= 0.470:
                            sr, sg, sb = float(ink_dark[0]), float(ink_dark[1]), float(ink_dark[2])
                        elif 0.444 <= oct_norm < 0.456:
                            sr, sg, sb = float(brass_rim[0]), float(brass_rim[1]), float(brass_rim[2])

                        if dist < 0.444 and _point_in_poly(nx, ny, contour):
                            # Subtle pressed letterpress wax bevel shading (zero neon)
                            bevel = min(1.0, math.hypot(nx - 0.44, ny - 0.42) / 0.50)
                            sr = cinnabar[0] * (1.0 - 0.28 * bevel) + wax_deep[0] * (0.28 * bevel)
                            sg = cinnabar[1] * (1.0 - 0.28 * bevel) + wax_deep[1] * (0.28 * bevel)
                            sb = cinnabar[2] * (1.0 - 0.28 * bevel) + wax_deep[2] * (0.28 * bevel)

                            # Embossed outer wax lip ring
                            if 0.372 <= dist <= 0.394:
                                sr, sg, sb = float(wax_deep[0]), float(wax_deep[1]), float(wax_deep[2])
                            # Inner engraved brass stamp ring
                            if abs(dist - 0.336) < 0.012:
                                sr, sg, sb = float(brass_rim[0]), float(brass_rim[1]), float(brass_rim[2])
                            elif abs(dist - 0.312) < 0.007:
                                sr, sg, sb = float(wax_mid[0]), float(wax_mid[1]), float(wax_mid[2])

                            # Geometric Selfware Fox relief head (#FFFFFF -> 7.02:1 WCAG AAA on #A62B22)
                            if _point_in_poly(nx, ny, FOX_HEAD_OUTLINE):
                                sr, sg, sb = float(fox_white[0]), float(fox_white[1]), float(fox_white[2])
                                if _point_in_poly(nx, ny, FOX_LEFT_CHEEK_FACET) or _point_in_poly(
                                    nx, ny, FOX_RIGHT_CHEEK_FACET
                                ):
                                    sr, sg, sb = float(fox_cheek[0]), float(fox_cheek[1]), float(fox_cheek[2])
                                if _point_in_poly(nx, ny, FOX_FOREHEAD_CREST):
                                    sr = fox_white[0] * 0.92 + brass_rim[0] * 0.08
                                    sg = fox_white[1] * 0.92 + brass_rim[1] * 0.08
                                    sb = fox_white[2] * 0.92 + brass_rim[2] * 0.08
                                if (
                                    math.hypot(nx - FOX_LEFT_EYE[0], ny - FOX_LEFT_EYE[1]) < 0.026
                                    or math.hypot(nx - FOX_RIGHT_EYE[0], ny - FOX_RIGHT_EYE[1]) < 0.026
                                    or math.hypot(nx - FOX_NOSE_TIP[0], ny - FOX_NOSE_TIP[1]) < 0.030
                                ):
                                    sr, sg, sb = float(wax_deep[0]), float(wax_deep[1]), float(wax_deep[2])

                        acc_r += sr
                        acc_g += sg
                        acc_b += sb

                self.buf[off] = int(acc_r * 0.25 + 0.5)
                self.buf[off + 1] = int(acc_g * 0.25 + 0.5)
                self.buf[off + 2] = int(acc_b * 0.25 + 0.5)

    def draw_horological_chronometer_dial(self, center_x: int, center_y: int, radius: int) -> None:
        """Render an analytical-SDF 60-tick Swiss horological chronometer dial."""
        ink = hex_to_rgb("#161513")
        hairline = hex_to_rgb("#756D5E")
        cobalt = hex_to_rgb("#19445C")
        cinnabar = hex_to_rgb("#A62B22")
        brass = hex_to_rgb("#6E4B11")
        vellum_alt = hex_to_rgb("#EAE3D2")
        plate = hex_to_rgb("#FAF7F0")

        r_outer = float(radius)
        r_track_hi = r_outer - 5.0
        r_track_lo = r_outer - 11.0
        r_inner_ring = r_outer - 27.0

        box = radius + 4
        for dy in range(-box, box + 1):
            py = center_y + dy
            if py < 0 or py >= self.height:
                continue
            for dx in range(-box, box + 1):
                px = center_x + dx
                if px < 0 or px >= self.width:
                    continue
                dist = math.hypot(dx, dy)
                if dist > r_outer + 1.5:
                    continue

                # Base dial face
                if dist <= r_outer:
                    alpha_face = max(0.0, min(1.0, r_outer + 0.5 - dist))
                    face_col = vellum_alt if r_inner_ring < dist < r_outer else plate
                    self._blend_pixel_rgb(px, py, face_col, alpha_face)

                # Elapsed progress sector (12 o'clock clockwise 260 degrees in Prussian Cobalt / Brass)
                if r_track_lo <= dist <= r_track_hi:
                    ang = (math.degrees(math.atan2(dy, dx)) + 90.0) % 360.0
                    if ang <= 264.0:
                        prog_col = cobalt if ang <= 210.0 else brass
                        edge_aa = min(dist - r_track_lo + 0.5, r_track_hi - dist + 0.5, 1.0)
                        self._blend_pixel_rgb(px, py, prog_col, max(0.0, edge_aa))

                # Concentric iron-gall bezel rings
                for ring_r, ring_w, ring_col in (
                    (r_outer, 1.6, ink),
                    (r_track_lo, 1.0, hairline),
                    (r_inner_ring, 1.1, hairline),
                    (22.0, 1.0, hairline),
                ):
                    ring_sdf = abs(dist - ring_r) - (ring_w * 0.5)
                    if ring_sdf < 0.75:
                        self._blend_pixel_rgb(px, py, ring_col, max(0.0, min(1.0, 0.75 - ring_sdf)))

        # 60 precision radial minute & 5-minute ticks
        for tick in range(60):
            theta = math.radians(tick * 6.0 - 90.0)
            ux = math.cos(theta)
            uy = math.sin(theta)
            if tick % 15 == 0:
                r0, r1, half_w, col = r_inner_ring + 2.0, r_track_lo - 2.0, 1.4, cinnabar
            elif tick % 5 == 0:
                r0, r1, half_w, col = r_inner_ring + 5.0, r_track_lo - 2.0, 1.0, ink
            else:
                r0, r1, half_w, col = r_inner_ring + 10.0, r_track_lo - 2.0, 0.55, hairline
            self._draw_aa_segment(
                center_x + ux * r0,
                center_y + uy * r0,
                center_x + ux * r1,
                center_y + uy * r1,
                half_w,
                col,
            )

        # Blued-steel minute hand pointing to ~10 o'clock (-58 deg from 12, upper left sector)
        ang_min = math.radians(-148.0)
        self._draw_aa_segment(
            center_x - math.cos(ang_min) * 12.0,
            center_y - math.sin(ang_min) * 12.0,
            center_x + math.cos(ang_min) * (r_inner_ring - 6.0),
            center_y + math.sin(ang_min) * (r_inner_ring - 6.0),
            2.1,
            cobalt,
        )
        # Cinnabar sweep index hand pointing to ~2 o'clock (-36 deg, upper right sector)
        ang_sec = math.radians(-34.0)
        self._draw_aa_segment(
            center_x - math.cos(ang_sec) * 14.0,
            center_y - math.sin(ang_sec) * 14.0,
            center_x + math.cos(ang_sec) * (r_track_lo - 6.0),
            center_y + math.sin(ang_sec) * (r_track_lo - 6.0),
            1.2,
            cinnabar,
        )

        # Center brass collet boss + iron-gall arbor pin
        for dy in range(-8, 9):
            for dx in range(-8, 9):
                d = math.hypot(dx, dy)
                if d <= 6.8:
                    self._blend_pixel_rgb(center_x + dx, center_y + dy, brass, min(1.0, 7.2 - d))
                if d <= 2.6:
                    self._blend_pixel_rgb(center_x + dx, center_y + dy, plate, min(1.0, 3.0 - d))

    def _draw_aa_segment(
        self,
        ax: float,
        ay: float,
        bx: float,
        by: float,
        half_width: float,
        rgb: Tuple[int, int, int],
    ) -> None:
        pad = int(math.ceil(half_width + 2.0))
        x0 = max(0, int(math.floor(min(ax, bx))) - pad)
        x1 = min(self.width - 1, int(math.ceil(max(ax, bx))) + pad)
        y0 = max(0, int(math.floor(min(ay, by))) - pad)
        y1 = min(self.height - 1, int(math.ceil(max(ay, by))) + pad)
        for py in range(y0, y1 + 1):
            for px in range(x0, x1 + 1):
                d = _dist_point_to_segment(px + 0.5, py + 0.5, ax, ay, bx, by)
                alpha = max(0.0, min(1.0, (half_width + 0.6) - d))
                if alpha > 0.0:
                    self._blend_pixel_rgb(px, py, rgb, alpha)


# ---------------------------------------------------------------------------
# 6. Four-Screen Showcase Renderer (`1800 x 1160`) & Layout Audit
# ---------------------------------------------------------------------------

def _draw_device_shell(
    canvas: ArchivalCanvas,
    frame_x: int,
    frame_y: int,
    frame_w: int,
    frame_h: int,
    screen_id: str,
    active_tab_index: int,
    fig_caption: str,
) -> Tuple[int, int, int, int]:
    """Draw sharp machined reader hardware bezel, double-hairline inner frame, status bar & bottom tabs."""
    # Hard archival folio shadow on cotton-rag desk sheet (4px, 4px, 0px)
    canvas.fill_chamfer_rect_2px(frame_x + 4, frame_y + 4, frame_w, frame_h, "#D5CCB8")
    # Machined graphite reader chassis (2px chamfered corners, zero rounded pills)
    canvas.stroke_chamfer_rect_2px(
        frame_x,
        frame_y,
        frame_w,
        frame_h,
        border_hex="#161513",
        fill_hex="#26231F",
        thickness=2,
    )
    # Top speaker slit in bezel
    canvas.fill_rect(frame_x + (frame_w - 48) // 2, frame_y + 8, 48, 3, "#161513")

    # Logical E-Ink viewport: 390 x 908
    sx = frame_x + 10
    sy = frame_y + 18
    sw = frame_w - 20
    sh = frame_h - 36
    canvas.fill_rect(sx, sy, sw, sh, "#F4EFE4")

    # Signature Double-Hairline Architectural Border (1px #181614 + 2px #F4EFE4 + 1px #8A8170)
    fx = sx + 6
    fy = sy + 6
    fw = sw - 12
    fh = sh - 12
    canvas.draw_double_hairline_frame(
        fx,
        fy,
        fw,
        fh,
        outer_hex="#181614",
        gap_hex="#F4EFE4",
        inner_hex="#8A8170",
        interior_hex="#FAF7F0",
    )
    canvas.draw_mitered_brackets(fx, fy, fw, fh, arm_px=10, thickness=2, color_hex="#1B1917")

    # Inner safe coordinate box
    ix = fx + 11  # sx + 17
    iy = fy + 10  # sy + 16
    iw = fw - 22  # 356
    ih = fh - 20  # 876
    canvas.screen_viewports[screen_id] = (fx + 4, fy + 4, fx + fw - 4, fy + fh - 4)

    # E-Ink Hardware Status Register
    canvas.draw_text(ix, iy + 3, "SELFWARE V0.9.17", "#3D3932", scale=1, font="mono", screen_id=screen_id)
    canvas.draw_text(
        ix + iw - 24,
        iy + 3,
        "AIR-GAP 98%",
        "#161513",
        scale=1,
        font="mono",
        align="right",
        screen_id=screen_id,
    )
    # Sharp 0px battery gauge icon
    bx = ix + iw - 20
    by = iy + 2
    canvas.stroke_rect(bx, by, 17, 9, "#1B1917", thickness=1)
    canvas.fill_rect(bx + 17, by + 2, 2, 5, "#1B1917")
    canvas.fill_rect(bx + 2, by + 2, 13, 5, "#1E5647")

    canvas.fill_rect(ix, iy + 16, iw, 1, "#1B1917")
    canvas.fill_rect(ix, iy + 19, iw, 1, "#756D5E")

    # Bottom 4-cell sharp 0px Folio Navigation Register (height = 48px >= 48dp!)
    nav_y = sy + sh - 62
    nav_h = 48
    tabs = ("I.HOME", "II.STACK", "III.CHRONO", "IV.CERT")
    cell_w = iw // 4
    canvas.stroke_rect(ix, nav_y, iw, nav_h, "#1B1917", thickness=1)
    for tidx, tlabel in enumerate(tabs):
        cx0 = ix + tidx * cell_w
        cw = cell_w if tidx < 3 else (iw - 3 * cell_w)
        is_active = tidx == active_tab_index
        bg = "#161513" if is_active else "#EAE3D2"
        fg = "#FAF7F0" if is_active else "#161513"
        canvas.fill_rect(cx0 + 1, nav_y + 1, cw - 2, nav_h - 2, bg)
        if tidx > 0:
            canvas.fill_rect(cx0, nav_y, 1, nav_h, "#1B1917")
        if is_active:
            canvas.fill_rect(cx0 + 1, nav_y + 1, cw - 2, 3, "#A62B22")
        canvas.draw_text(
            cx0 + cw // 2,
            nav_y + (nav_h - 7) // 2,
            tlabel,
            fg,
            scale=1,
            font="mono",
            align="center",
            screen_id=screen_id,
        )

    # Architectural figure caption plate below hardware bezel
    cap_y = frame_y + frame_h + 14
    canvas.fill_rect(frame_x, cap_y, frame_w, 1, "#8A8170")
    canvas.draw_text(
        frame_x + frame_w // 2,
        cap_y + 8,
        fig_caption,
        "#3D3932",
        scale=1,
        font="mono",
        tracking_px=1,
        align="center",
        screen_id="sheet",
    )

    return ix, iy, iw, ih


def _render_screen_1_home_folio(canvas: ArchivalCanvas, frame_x: int, frame_y: int) -> None:
    sid = "screen_1_home_folio"
    ix, iy, iw, _ = _draw_device_shell(
        canvas,
        frame_x,
        frame_y,
        410,
        944,
        sid,
        active_tab_index=0,
        fig_caption="FIG. 01 // ARCHIVAL FOX WAX-SEAL HOME FOLIO",
    )
    cx = ix + iw // 2

    # Kicker row + Verdigris 0 B CLOUD stamp
    ky = iy + 28
    canvas.draw_text(ix, ky + 7, "FOLIO I // SOVEREIGN HOME", "#3D3932", scale=1, font="mono", screen_id=sid)
    canvas.draw_stamp_badge(
        ix + iw - 104,
        ky,
        104,
        22,
        "#1E5647",
        "#FAF7F0",
        "0 B CLOUD",
        screen_id=sid,
    )

    # Architectural seal framing box + 2x-supersampled Cinnabar Fox Wax Seal
    seal_box_y = ky + 32
    seal_box_h = 202
    canvas.fill_rect(ix, seal_box_y, iw, seal_box_h, "#F4EFE4")
    canvas.stroke_rect(ix, seal_box_y, iw, seal_box_h, "#756D5E", thickness=1)
    canvas.draw_mitered_brackets(ix + 4, seal_box_y + 4, iw - 8, seal_box_h - 8, arm_px=8, thickness=1, color_hex="#6E4B11")
    # Subtle horizontal brass crosshairs flanking seal
    mid_sy = seal_box_y + 92
    canvas.fill_rect(ix + 16, mid_sy, 54, 1, "#8A8170")
    canvas.fill_rect(ix + iw - 70, mid_sy, 54, 1, "#8A8170")

    canvas.draw_fox_wax_seal_2x(cx, mid_sy, 162)
    canvas.draw_text(
        cx,
        seal_box_y + seal_box_h - 16,
        "SELFWARE CHANCERY // LOCAL SILICON",
        "#6E4B11",
        scale=1,
        font="mono",
        tracking_px=1,
        align="center",
        screen_id=sid,
    )

    # Engraved Roman Serif Hero Statement
    hy = seal_box_y + seal_box_h + 18
    canvas.draw_text(cx, hy, "SPEAK TO BECOME", "#161513", scale=2, font="serif", tracking_px=1, align="center", screen_id=sid)
    canvas.draw_text(cx, hy + 24, "ANY INSTRUMENT", "#161513", scale=2, font="serif", tracking_px=1, align="center", screen_id=sid)

    # Ornamental centered brass divider rule
    ry = hy + 50
    canvas.fill_rect(cx - 88, ry + 3, 72, 1, "#6E4B11")
    canvas.stroke_rect(cx - 4, ry, 8, 7, "#A62B22", thickness=1)
    canvas.fill_rect(cx + 16, ry + 3, 72, 1, "#6E4B11")

    canvas.draw_text(
        cx,
        ry + 14,
        "VOICE-FIRST FIELD FOLIO // QWEN-3.5 INT4",
        "#3D3932",
        scale=1,
        font="mono",
        align="center",
        screen_id=sid,
    )

    # 2x2 Sharp 0px Quick-Instrument Ledger Grid
    gy = ry + 32
    gh = 124
    col_w = iw // 2
    row_h = gh // 2
    canvas.fill_rect(ix, gy, iw, gh, "#FAF7F0")
    canvas.stroke_rect(ix, gy, iw, gh, "#1B1917", thickness=1)
    canvas.fill_rect(ix + col_w, gy, 1, gh, "#1B1917")
    canvas.fill_rect(ix, gy + row_h, iw, 1, "#1B1917")

    quads = (
        (0, 0, "01 VOICE STUDIO", "WHISPER 14MS", "#19445C"),
        (1, 0, "02 LOCAL STACK", "127.0.0.1 UP", "#1E5647"),
        (0, 1, "03 CHRONOMETER", "25:00 FOCUS", "#6E4B11"),
        (1, 1, "04 PQ NOTARY", "ML-DSA-65 OK", "#A62B22"),
    )
    for qx, qy, qhead, qsub, qbar in quads:
        cell_x = ix + qx * col_w
        cell_y = gy + qy * row_h
        canvas.fill_rect(cell_x + 1, cell_y + 1, col_w - 2, 20, "#EAE3D2")
        canvas.fill_rect(cell_x + 1, cell_y + 21, col_w - 2, 1, "#756D5E")
        canvas.fill_rect(cell_x + 6, cell_y + 6, 4, 10, qbar)
        canvas.draw_text(cell_x + 15, cell_y + 7, qhead, "#161513", scale=1, font="mono", screen_id=sid)
        canvas.draw_text(cell_x + 15, cell_y + 34, qsub, "#3D3932", scale=1, font="mono", screen_id=sid)

    # Engraved Acoustic Ready Strip (0px corners)
    wy = gy + gh + 12
    wh = 58
    canvas.fill_rect(ix, wy, iw, wh, "#EAE3D2")
    canvas.stroke_rect(ix, wy, iw, wh, "#1B1917", thickness=1)
    # Crisp vertical letterpress waveform ticks on left
    heights = (8, 16, 24, 14, 28, 20, 10, 22, 26, 12, 18, 8)
    for b_idx, bh in enumerate(heights):
        bx = ix + 12 + b_idx * 6
        by = wy + (wh - bh) // 2
        bcol = "#A62B22" if b_idx in (4, 8) else "#161513"
        canvas.fill_rect(bx, by, 3, bh, bcol)
    canvas.draw_text(ix + 96, wy + 14, "MIC ARMED // ON-DEVICE NPU", "#161513", scale=1, font="mono", screen_id=sid)
    canvas.draw_text(ix + 96, wy + 34, "LATENCY 18MS | EGRESS 0.0 KB", "#1E5647", scale=1, font="mono", screen_id=sid)

    # Primary Prussian Cobalt Chamfered Action Plate (>= 48dp, hard 2px,2px,0px shadow)
    py1 = wy + wh + 14
    canvas.draw_action_plate(
        plate_id="home_invoke_voice_cta",
        screen_id=sid,
        x=ix,
        y=py1,
        w=iw,
        h=62,
        fill_hex="#19445C",
        ink_hex="#FAF7F0",
        label="INVOKE INSTRUMENT",
        sublabel="HOLD OR TAP // OFFLINE VOICE",
        border_hex="#161513",
        border_px=1,
        label_scale=2,
    )

    # Secondary Vellum Framed Plate (height = 50px >= 48dp, gap = 12px >= 8px)
    py2 = py1 + 62 + 12
    canvas.draw_action_plate(
        plate_id="home_open_ledger_cta",
        screen_id=sid,
        x=ix,
        y=py2,
        w=iw,
        h=50,
        fill_hex="#FAF7F0",
        ink_hex="#161513",
        label="OPEN ENDPOINT LEDGER ->",
        border_hex="#1B1917",
        border_px=2,
        label_scale=1,
    )

    # Sovereign Colophon Register balancing bottom margin above Folio Tabs
    col_y = py2 + 50 + 14
    canvas.fill_rect(ix, col_y, iw, 44, "#F4EFE4")
    canvas.stroke_rect(ix, col_y, iw, 44, "#756D5E", thickness=1)
    canvas.draw_text(ix + 10, col_y + 10, "SUBSTRATE: KALEIDO-3 300PPI", "#161513", scale=1, font="mono", screen_id=sid)
    canvas.draw_text(ix + iw - 10, col_y + 10, "AAA 17.06:1", "#6E4B11", scale=1, font="mono", align="right", screen_id=sid)
    canvas.draw_text(ix + 10, col_y + 26, "ENCLAVE: ML-DSA-65 ARMED", "#3D3932", scale=1, font="mono", screen_id=sid)
    canvas.draw_text(ix + iw - 10, col_y + 26, "WAN: 0.0 KB", "#1E5647", scale=1, font="mono", align="right", screen_id=sid)


def _render_screen_2_endpoint_ledger(canvas: ArchivalCanvas, frame_x: int, frame_y: int) -> None:
    sid = "screen_2_endpoint_ledger"
    ix, iy, iw, _ = _draw_device_shell(
        canvas,
        frame_x,
        frame_y,
        410,
        944,
        sid,
        active_tab_index=1,
        fig_caption="FIG. 02 // ENDPOINT & LOCAL-STACK LEDGER",
    )
    cx = ix + iw // 2

    # Kicker + Loopback Stamp
    ky = iy + 28
    canvas.draw_text(ix, ky + 7, "FOLIO II // STACK REGISTER", "#3D3932", scale=1, font="mono", screen_id=sid)
    canvas.draw_stamp_badge(
        ix + iw - 110,
        ky,
        110,
        22,
        "#1E5647",
        "#FAF7F0",
        "LOOPBACK LOCK",
        screen_id=sid,
    )

    # Engraved Serif Title
    ty = ky + 32
    canvas.draw_text(cx, ty, "LOCAL STACK LEDGER", "#161513", scale=2, font="serif", tracking_px=1, align="center", screen_id=sid)
    canvas.draw_text(
        cx,
        ty + 24,
        "STRICT ZDR FIREWALL // 0 B CLOUD EGRESS",
        "#3D3932",
        scale=1,
        font="mono",
        align="center",
        screen_id=sid,
    )

    # Sharp 0px Tabular Endpoint Register
    tbl_y = ty + 42
    hdr_h = 26
    row_h = 68
    rows = (
        ("127.0.0.1:8787  RUST", "SELFWARE-CORE | TLS | 1.4MS", "[ACTIVE]", "#1E5647", "#FAF7F0"),
        ("127.0.0.1:11434 OLLAMA", "QWEN3.5-9B-Q4 | 42.8 TOK/S", "[BOUND]", "#19445C", "#FAF7F0"),
        ("OPENROUTER ZDR", "CLOUD GATEWAY | RULE #04", "[DENY]", "#A62B22", "#FFFFFF"),
        ("192.168.1.44:9443 LAN", "MAC-STUDIO | MTLS PINNED", "[STANDBY]", "#6E4B11", "#FAF7F0"),
    )
    tbl_h = hdr_h + len(rows) * row_h
    split_x = ix + iw - 92

    canvas.fill_rect(ix, tbl_y, iw, tbl_h, "#FAF7F0")
    canvas.fill_rect(ix, tbl_y, iw, hdr_h, "#EAE3D2")
    canvas.stroke_rect(ix, tbl_y, iw, tbl_h, "#1B1917", thickness=1)
    canvas.fill_rect(ix, tbl_y + hdr_h, iw, 1, "#1B1917")
    canvas.fill_rect(split_x, tbl_y, 1, tbl_h, "#1B1917")

    canvas.draw_text(ix + 10, tbl_y + 9, "ENDPOINT / LOCAL DAEMON", "#161513", scale=1, font="mono", screen_id=sid)
    canvas.draw_text(
        split_x + 46,
        tbl_y + 9,
        "STATE",
        "#161513",
        scale=1,
        font="mono",
        align="center",
        screen_id=sid,
    )

    for ridx, (ep_title, ep_sub, badge_txt, badge_bg, badge_fg) in enumerate(rows):
        ry = tbl_y + hdr_h + ridx * row_h
        if ridx > 0:
            canvas.fill_rect(ix, ry, iw, 1, "#756D5E")
        if ridx % 2 == 1:
            canvas.fill_rect(ix + 1, ry + 1, split_x - ix - 1, row_h - 2, "#F4EFE4")
        canvas.draw_text(ix + 10, ry + 16, ep_title, "#161513", scale=1, font="mono", tracking_px=1, screen_id=sid)
        canvas.draw_text(ix + 10, ry + 38, ep_sub, "#3D3932", scale=1, font="mono", screen_id=sid)
        canvas.draw_stamp_badge(
            split_x + 8,
            ry + (row_h - 26) // 2,
            76,
            26,
            badge_bg,
            badge_fg,
            badge_txt,
            screen_id=sid,
            double_inset=False,
        )

    # Unified RAM & 4-Bit KV-Cache Brass Bar Gauge Panel (0px sharp frame)
    gy = tbl_y + tbl_h + 14
    gh = 170
    canvas.fill_rect(ix, gy, iw, gh, "#FAF7F0")
    canvas.fill_rect(ix, gy, iw, 24, "#EAE3D2")
    canvas.stroke_rect(ix, gy, iw, gh, "#1B1917", thickness=1)
    canvas.fill_rect(ix, gy + 24, iw, 1, "#1B1917")
    canvas.draw_text(ix + 10, gy + 8, "UNIFIED RAM & 4-BIT KV BRASS GAUGE", "#161513", scale=1, font="mono", screen_id=sid)

    gauges = (
        ("WEIGHTS INT4", "4.6 / 8.0 GB", 6, "#19445C"),
        ("4-BIT KV CACHE", "1.2 / 2.0 GB", 6, "#6E4B11"),
        ("THERMAL DIE", "34.2 C NOMINAL", 4, "#1E5647"),
    )
    for g_idx, (g_name, g_val, filled_segs, seg_hex) in enumerate(gauges):
        by = gy + 34 + g_idx * 44
        canvas.draw_text(ix + 10, by, g_name, "#161513", scale=1, font="mono", screen_id=sid)
        canvas.draw_text(ix + iw - 10, by, g_val, "#3D3932", scale=1, font="mono", align="right", screen_id=sid)
        bar_y = by + 13
        bar_w = iw - 20
        canvas.fill_rect(ix + 10, bar_y, bar_w, 16, "#EAE3D2")
        canvas.stroke_rect(ix + 10, bar_y, bar_w, 16, "#1B1917", thickness=1)
        seg_w = (bar_w - 4) // 10
        for s in range(10):
            sx0 = ix + 12 + s * seg_w
            if s < filled_segs:
                canvas.fill_rect(sx0, bar_y + 2, seg_w - 2, 12, seg_hex)
            else:
                canvas.fill_rect(sx0 + seg_w - 2, bar_y + 4, 1, 8, "#756D5E")

    # Routing Policy Proof Line
    ply = gy + gh + 10
    canvas.fill_rect(ix, ply, iw, 28, "#EAE3D2")
    canvas.stroke_rect(ix, ply, iw, 28, "#756D5E", thickness=1)
    canvas.draw_text(
        cx,
        ply + 10,
        "EGRESS=0B | DNS=DISABLED | ZDR=HARD-LOCK",
        "#161513",
        scale=1,
        font="mono",
        align="center",
        screen_id=sid,
    )

    # Primary 1-TAP SPAWN STACK Plate (60px >= 48dp)
    py1 = ply + 28 + 12
    canvas.draw_action_plate(
        plate_id="stack_spawn_primary_cta",
        screen_id=sid,
        x=ix,
        y=py1,
        w=iw,
        h=60,
        fill_hex="#19445C",
        ink_hex="#FAF7F0",
        label="1-TAP SPAWN STACK",
        sublabel="BOOT RUST :8787 + OLLAMA :11434",
        border_hex="#161513",
        border_px=1,
        label_scale=2,
    )

    # Secondary Socket Audit Plate (48px >= 48dp, gap = 10px >= 8px)
    py2 = py1 + 60 + 10
    canvas.draw_action_plate(
        plate_id="stack_audit_sockets_cta",
        screen_id=sid,
        x=ix,
        y=py2,
        w=iw,
        h=48,
        fill_hex="#FAF7F0",
        ink_hex="#161513",
        label="AUDIT LOOPBACK SOCKETS",
        border_hex="#1B1917",
        border_px=2,
        label_scale=1,
    )

    # Loopback Throughput Register balancing bottom margin
    net_y = py2 + 48 + 12
    canvas.fill_rect(ix, net_y, iw, 34, "#F4EFE4")
    canvas.stroke_rect(ix, net_y, iw, 34, "#756D5E", thickness=1)
    canvas.draw_text(
        cx,
        net_y + 13,
        "WAN RX/TX: 0.0 KB  |  LO0 IPC: 14.8 MB/S",
        "#1E5647",
        scale=1,
        font="mono",
        align="center",
        screen_id=sid,
    )


def _render_screen_3_horological_chronicle(canvas: ArchivalCanvas, frame_x: int, frame_y: int) -> None:
    sid = "screen_3_horological_chronicle"
    ix, iy, iw, _ = _draw_device_shell(
        canvas,
        frame_x,
        frame_y,
        410,
        944,
        sid,
        active_tab_index=2,
        fig_caption="FIG. 03 // HOROLOGICAL POMODORO & CHRONICLE",
    )
    cx = ix + iw // 2

    # Kicker + Escapement Brass Stamp
    ky = iy + 28
    canvas.draw_text(ix, ky + 7, "FOLIO III // HOROLOGY", "#3D3932", scale=1, font="mono", screen_id=sid)
    canvas.draw_stamp_badge(
        ix + iw - 116,
        ky,
        116,
        22,
        "#6E4B11",
        "#FAF7F0",
        "ESCAPEMENT 1HZ",
        screen_id=sid,
    )

    # Engraved Serif Title
    ty = ky + 32
    canvas.draw_text(cx, ty, "FIELD CHRONOMETER", "#161513", scale=2, font="serif", tracking_px=1, align="center", screen_id=sid)

    # Framed Horological Dial Chamber with Mitered Corner L-Brackets
    dy = ty + 28
    dh = 266
    canvas.fill_rect(ix, dy, iw, dh, "#F4EFE4")
    canvas.stroke_rect(ix, dy, iw, dh, "#756D5E", thickness=1)
    canvas.draw_mitered_brackets(ix, dy, iw, dh, arm_px=12, thickness=2, color_hex="#1B1917")

    # Corner Telemetry Annotations inside chamber
    canvas.draw_text(ix + 12, dy + 10, "CAL. SW-60", "#3D3932", scale=1, font="mono", screen_id=sid)
    canvas.draw_text(ix + iw - 12, dy + 10, "CYCLE 03/04", "#6E4B11", scale=1, font="mono", align="right", screen_id=sid)

    dial_cy = dy + 128
    dial_r = 104
    canvas.draw_horological_chronometer_dial(cx, dial_cy, dial_r)

    # Cardinal Engraved Dial Indices (60, 15, 30, 45) placed cleanly inside inner ring
    canvas.draw_text(cx, dial_cy - 66, "60", "#A62B22", scale=1, font="mono", align="center", screen_id=sid)
    canvas.draw_text(cx + 58, dial_cy - 3, "15", "#161513", scale=1, font="mono", align="center", screen_id=sid)
    canvas.draw_text(cx - 58, dial_cy - 3, "45", "#161513", scale=1, font="mono", align="center", screen_id=sid)

    # Horological Digital Escapement Aperture Window at 6 o'clock (hands sit in upper sector -> zero overlap!)
    ap_w = 108
    ap_h = 30
    ap_x = cx - ap_w // 2
    ap_y = dial_cy + 24
    canvas.fill_rect(ap_x, ap_y, ap_w, ap_h, "#FAF7F0")
    canvas.stroke_rect(ap_x, ap_y, ap_w, ap_h, "#1B1917", thickness=1)
    canvas.draw_text(cx, ap_y + 7, "18:42", "#161513", scale=2, font="serif", tracking_px=1, align="center", screen_id=sid)

    canvas.draw_text(
        cx,
        dy + dh - 16,
        "DEEP ARCHITECTURE FOCUS // ZERO INTERRUPT",
        "#3D3932",
        scale=1,
        font="mono",
        align="center",
        screen_id=sid,
    )

    # Numbered Daily Field Chronicle Checklist Ledger (0px sharp grid)
    ly = dy + dh + 14
    hdr_h = 26
    item_h = 52
    items = (
        ("01", True, "AUDIT KALEIDO WCAG AAA", "17.06:1 VERIFIED", "DONE", "#1E5647"),
        ("02", True, "SEAL ML-DSA-65 BUNDLE", "FIPS-204 SILICON", "DONE", "#1E5647"),
        ("03", False, "SPAWN 127.0.0.1:8787", "RUST CORE ACTIVE", "NOW", "#19445C"),
        ("04", False, "DICTATE EVENING FOLIO", "WHISPER OFFLINE", "17:00", "#6E4B11"),
    )
    lh = hdr_h + len(items) * item_h
    canvas.fill_rect(ix, ly, iw, lh, "#FAF7F0")
    canvas.fill_rect(ix, ly, iw, hdr_h, "#EAE3D2")
    canvas.stroke_rect(ix, ly, iw, lh, "#1B1917", thickness=1)
    canvas.fill_rect(ix, ly + hdr_h, iw, 1, "#1B1917")
    canvas.draw_text(ix + 10, ly + 9, "DAILY FIELD CHRONICLE // 15 DEC", "#161513", scale=1, font="mono", screen_id=sid)
    canvas.draw_text(ix + iw - 10, ly + 9, "2/4 SEALED", "#1E5647", scale=1, font="mono", align="right", screen_id=sid)

    for idx_item, (num_s, is_done, title_s, sub_s, tag_s, tag_col) in enumerate(items):
        ry = ly + hdr_h + idx_item * item_h
        if idx_item > 0:
            canvas.fill_rect(ix, ry, iw, 1, "#756D5E")
        canvas.draw_text(ix + 10, ry + 12, num_s, "#6E4B11", scale=1, font="mono", screen_id=sid)
        # Sharp 0px checkbox (16x16)
        cbx = ix + 30
        cby = ry + 10
        if is_done:
            canvas.fill_rect(cbx, cby, 16, 16, "#1E5647")
            canvas.stroke_rect(cbx, cby, 16, 16, "#161513", thickness=1)
            canvas.draw_text(cbx + 8, cby + 4, "X", "#FAF7F0", scale=1, font="mono", align="center", screen_id=sid)
        else:
            canvas.fill_rect(cbx, cby, 16, 16, "#FAF7F0")
            canvas.stroke_rect(cbx, cby, 16, 16, "#1B1917", thickness=2)

        canvas.draw_text(ix + 54, ry + 10, title_s, "#161513", scale=1, font="mono", screen_id=sid)
        canvas.draw_text(ix + 54, ry + 28, sub_s, "#3D3932", scale=1, font="mono", screen_id=sid)
        canvas.draw_stamp_badge(
            ix + iw - 62,
            ry + (item_h - 22) // 2,
            52,
            22,
            tag_col,
            "#FAF7F0",
            tag_s,
            screen_id=sid,
            double_inset=False,
        )

    # Dual Horological Tactile Push-Plates (height = 56px >= 48dp, gap = 12px >= 8px)
    py = ly + lh + 14
    btn_w = (iw - 12) // 2
    canvas.draw_action_plate(
        plate_id="chrono_engage_cta",
        screen_id=sid,
        x=ix,
        y=py,
        w=btn_w,
        h=56,
        fill_hex="#19445C",
        ink_hex="#FAF7F0",
        label="ENGAGE 25:00",
        sublabel="START ESCAPEMENT",
        border_hex="#161513",
        border_px=1,
        label_scale=1,
    )
    canvas.draw_action_plate(
        plate_id="chrono_log_entry_cta",
        screen_id=sid,
        x=ix + btn_w + 12,
        y=py,
        w=iw - btn_w - 12,
        h=56,
        fill_hex="#FAF7F0",
        ink_hex="#161513",
        label="LOG FIELD NOTE",
        sublabel="APPEND LEDGER",
        border_hex="#1B1917",
        border_px=2,
        label_scale=1,
    )

    # Sovereign Cadence Summary & 4-Cycle Escapement Ledger
    sy_bar = py + 56 + 12
    canvas.fill_rect(ix, sy_bar, iw, 62, "#EAE3D2")
    canvas.stroke_rect(ix, sy_bar, iw, 62, "#756D5E", thickness=1)
    canvas.draw_text(
        cx,
        sy_bar + 10,
        "STREAK: 14 DAYS // 3H 40M DEEP WORK TODAY",
        "#161513",
        scale=1,
        font="mono",
        align="center",
        screen_id=sid,
    )
    cyc_w = (iw - 26) // 4
    cycles = (
        ("I:25M", "#1E5647", "#FAF7F0"),
        ("II:25M", "#1E5647", "#FAF7F0"),
        ("III:RUN", "#19445C", "#FAF7F0"),
        ("IV:NEXT", "#FAF7F0", "#161513"),
    )
    for c_i, (c_lbl, c_bg, c_fg) in enumerate(cycles):
        bx0 = ix + 10 + c_i * (cyc_w + 2)
        canvas.fill_rect(bx0, sy_bar + 28, cyc_w, 24, c_bg)
        canvas.stroke_rect(bx0, sy_bar + 28, cyc_w, 24, "#1B1917", thickness=1)
        canvas.draw_text(bx0 + cyc_w // 2, sy_bar + 37, c_lbl, c_fg, scale=1, font="mono", align="center", screen_id=sid)


def _render_screen_4_pq_certificate(canvas: ArchivalCanvas, frame_x: int, frame_y: int) -> None:
    sid = "screen_4_pq_certificate"
    ix, iy, iw, _ = _draw_device_shell(
        canvas,
        frame_x,
        frame_y,
        410,
        944,
        sid,
        active_tab_index=3,
        fig_caption="FIG. 04 // POST-QUANTUM ML-DSA-65 CERTIFICATE",
    )
    cx = ix + iw // 2

    # Kicker + FIPS-204 Cinnabar Wax Stamp
    ky = iy + 28
    canvas.draw_text(ix, ky + 7, "FOLIO IV // PQ NOTARY", "#3D3932", scale=1, font="mono", screen_id=sid)
    canvas.draw_stamp_badge(
        ix + iw - 104,
        ky,
        104,
        22,
        "#A62B22",
        "#FFFFFF",
        "FIPS-204 L3",
        screen_id=sid,
    )

    # Engraved Roman Serif Title
    ty = ky + 32
    canvas.draw_text(cx, ty, "SOVEREIGN NOTARY", "#161513", scale=2, font="serif", tracking_px=1, align="center", screen_id=sid)
    canvas.draw_text(
        cx,
        ty + 24,
        "POST-QUANTUM ML-DSA-65 SILICON INDENTURE",
        "#3D3932",
        scale=1,
        font="mono",
        align="center",
        screen_id=sid,
    )

    # Guilloche Engraved Security Border Indenture
    gy = ty + 42
    gh = 406
    canvas.draw_guilloche_frame(ix, gy, iw, gh)
    gx = ix + 18
    gw = iw - 36

    canvas.draw_text(
        cx,
        gy + 18,
        "CERTIFICATE OF HARDWARE SOVEREIGNTY",
        "#6E4B11",
        scale=1,
        font="mono",
        tracking_px=1,
        align="center",
        screen_id=sid,
    )
    canvas.fill_rect(gx, gy + 32, gw, 1, "#8A8170")
    canvas.draw_text(
        cx,
        gy + 42,
        "SCHEME: CRYSTALS-DILITHIUM // ML-DSA-65",
        "#161513",
        scale=1,
        font="mono",
        align="center",
        screen_id=sid,
    )

    # Recessed Verifying Key Fingerprint Block (0px sharp frame)
    fpy = gy + 60
    fph = 128
    canvas.fill_rect(gx, fpy, gw, fph, "#EAE3D2")
    canvas.stroke_rect(gx, fpy, gw, fph, "#1B1917", thickness=1)
    canvas.fill_rect(gx + 1, fpy + 1, gw - 2, 22, "#161513")
    canvas.draw_text(
        cx,
        fpy + 8,
        "VERIFYING KEY FINGERPRINT (SHA3-256)",
        "#FAF7F0",
        scale=1,
        font="mono",
        align="center",
        screen_id=sid,
    )
    fp_lines = (
        "7F4A:9C12:E80B:3D51:A2C9:44F0",
        "19B8:6E33:D07A:55C1:8E2F:91A4",
        "C305:4B7E:22D9:F618:0A73:5E8C",
        "E1D4:882A:7C0F:39B6:D412:6FA9",
    )
    for l_idx, fp_str in enumerate(fp_lines):
        canvas.draw_text(
            cx,
            fpy + 32 + l_idx * 22,
            fp_str,
            "#161513",
            scale=1,
            font="mono",
            tracking_px=1,
            align="center",
            screen_id=sid,
        )

    # Attestation Claims Ledger inside Certificate
    cy_tbl = fpy + fph + 12
    claims = (
        ("ENCLAVE", "SECURE SILICON + AVF LOCK"),
        ("KEY / SIG", "PK 1952 B  |  SIG 3309 B"),
        ("CLOUD BYTES", "0 B EGRESS (AIR-GAP)"),
        ("ISSUED UTC", "2026-12-15T21:09:39Z"),
        ("TRUST STATE", "STRUCTURAL + PQ-VERIFIED"),
    )
    row_ch = 34
    canvas.stroke_rect(gx, cy_tbl, gw, len(claims) * row_ch, "#756D5E", thickness=1)
    for c_idx, (ckey, cval) in enumerate(claims):
        ry = cy_tbl + c_idx * row_ch
        if c_idx > 0:
            canvas.fill_rect(gx, ry, gw, 1, "#756D5E")
        if c_idx % 2 == 1:
            canvas.fill_rect(gx + 1, ry + 1, gw - 2, row_ch - 2, "#F4EFE4")
        canvas.draw_text(gx + 8, ry + 13, ckey, "#6E4B11", scale=1, font="mono", screen_id=sid)
        canvas.draw_text(gx + gw - 8, ry + 13, cval, "#161513", scale=1, font="mono", align="right", screen_id=sid)

    # Prominent SEALED ON SILICON Verdigris Notary Stamp + Miniature Fox Wax Seal
    sy_stamp = gy + gh + 14
    sh_stamp = 76
    canvas.fill_rect(ix, sy_stamp, iw, sh_stamp, "#1E5647")
    canvas.stroke_rect(ix, sy_stamp, iw, sh_stamp, "#161513", thickness=2)
    canvas.stroke_rect(ix + 4, sy_stamp + 4, iw - 8, sh_stamp - 8, "#FAF7F0", thickness=1)

    # Miniature 2x-supersampled Cinnabar Fox Wax Seal on left of notary banner
    canvas.draw_fox_wax_seal_2x(ix + 44, sy_stamp + sh_stamp // 2, 56)
    stamp_cx = ix + 78 + (iw - 86) // 2
    canvas.draw_text(
        stamp_cx,
        sy_stamp + 18,
        "SEALED ON SILICON",
        "#FAF7F0",
        scale=2,
        font="mono",
        align="center",
        screen_id=sid,
    )
    canvas.draw_text(
        stamp_cx,
        sy_stamp + 46,
        "NON-EXPORTABLE PRIVATE KEY",
        "#FAF7F0",
        scale=1,
        font="mono",
        align="center",
        screen_id=sid,
    )

    # Action Plates (>= 48dp, hard 2px,2px,0px shadow)
    py1 = sy_stamp + sh_stamp + 12
    canvas.draw_action_plate(
        plate_id="cert_verify_offline_cta",
        screen_id=sid,
        x=ix,
        y=py1,
        w=iw,
        h=54,
        fill_hex="#19445C",
        ink_hex="#FAF7F0",
        label="VERIFY SIGNATURE",
        sublabel="OFFLINE FIPS-204 CHECK",
        border_hex="#161513",
        border_px=1,
        label_scale=2,
    )

    py2 = py1 + 54 + 10
    canvas.draw_action_plate(
        plate_id="cert_export_proof_cta",
        screen_id=sid,
        x=ix,
        y=py2,
        w=iw,
        h=48,
        fill_hex="#FAF7F0",
        ink_hex="#161513",
        label="EXPORT SELECTIVE PROOF (.CBOR)",
        border_hex="#1B1917",
        border_px=2,
        label_scale=1,
    )


def _render_folio_masthead(canvas: ArchivalCanvas) -> None:
    """Render the outer `1800x1160` archival specimen masthead & mineral pigment swatches."""
    mx = 38
    my = 20
    mw = SHOWCASE_WIDTH - 76
    mh = 94
    canvas.draw_double_hairline_frame(
        mx,
        my,
        mw,
        mh,
        outer_hex="#181614",
        gap_hex="#F4EFE4",
        inner_hex="#8A8170",
        interior_hex="#FAF7F0",
    )
    canvas.draw_mitered_brackets(mx, my, mw, mh, arm_px=12, thickness=2, color_hex="#1B1917")

    canvas.draw_text(
        mx + 22,
        my + 18,
        "KALEIDO ARCHIVAL DAY // NEO-ARCHIVAL COLOR E-INK",
        "#161513",
        scale=2,
        font="serif",
        tracking_px=1,
        screen_id="sheet",
    )
    canvas.draw_text(
        mx + 22,
        my + 52,
        "SELFWARE V0.9.17 MOBILE DESIGN SPECIMEN  |  300-PPI GALLERY-3 & KALEIDO-3  |  0-2PX SHARP GEOMETRY  |  WCAG AAA 17.06:1",
        "#3D3932",
        scale=1,
        font="mono",
        screen_id="sheet",
    )
    canvas.draw_text(
        mx + 22,
        my + 70,
        "PAIRED NIGHT SYSTEM: NOCTURNE_INTAGLIO_NIGHT  |  DOUBLE-HAIRLINE BORDERS  |  2PX HARD LETTERPRESS SHADOWS",
        "#6E4B11",
        scale=1,
        font="mono",
        screen_id="sheet",
    )

    # 4 Mineral Pigment Swatch Stamps on right side of masthead
    swatches = (
        ("CINNABAR", "#A62B22", "#FFFFFF", "7.02:1"),
        ("COBALT", "#19445C", "#FAF7F0", "9.70:1"),
        ("VERDIGRIS", "#1E5647", "#FAF7F0", "7.92:1"),
        ("BRASS", "#6E4B11", "#FAF7F0", "7.33:1"),
    )
    sw_w = 132
    sw_h = 62
    sw_gap = 10
    start_x = mx + mw - 20 - (4 * sw_w + 3 * sw_gap)
    sy = my + (mh - sw_h) // 2
    for idx, (sname, shex, sink, scr) in enumerate(swatches):
        sx = start_x + idx * (sw_w + sw_gap)
        canvas.fill_rect(sx + 2, sy + 2, sw_w, sw_h, "#161513")
        canvas.fill_rect(sx, sy, sw_w, sw_h, shex)
        canvas.stroke_rect(sx, sy, sw_w, sw_h, "#161513", thickness=1)
        canvas.stroke_rect(sx + 3, sy + 3, sw_w - 6, sw_h - 6, sink, thickness=1)
        canvas.draw_text(sx + sw_w // 2, sy + 12, sname, sink, scale=1, font="mono", align="center", screen_id="sheet")
        canvas.draw_text(sx + sw_w // 2, sy + 27, shex, sink, scale=1, font="mono", align="center", screen_id="sheet")
        canvas.draw_text(sx + sw_w // 2, sy + 42, f"AAA {scr}", sink, scale=1, font="mono", align="center", screen_id="sheet")


def verify_rendered_layout(
    text_boxes: Sequence[Dict[str, Any]],
    tap_plates: Sequence[Dict[str, Any]],
    screen_viewports: Dict[str, Tuple[int, int, int, int]],
    canvas_width: int = SHOWCASE_WIDTH,
    canvas_height: int = SHOWCASE_HEIGHT,
) -> Dict[str, Any]:
    """Mathematically prove zero text clipping, zero text overlap, and `>= 48dp` tap plates."""
    clip_errors: List[str] = []
    overlap_errors: List[str] = []
    plate_errors: List[str] = []

    for tb in text_boxes:
        x0, y0, x1, y1 = tb["x0"], tb["y0"], tb["x1"], tb["y1"]
        if x0 < 0 or y0 < 0 or x1 > canvas_width or y1 > canvas_height:
            clip_errors.append(f"Canvas clip: {tb['text']!r} at {(x0, y0, x1, y1)}")
        scr = tb["screen"]
        if scr in screen_viewports:
            vx0, vy0, vx1, vy1 = screen_viewports[scr]
            if x0 < vx0 or y0 < vy0 or x1 > vx1 or y1 > vy1:
                clip_errors.append(
                    f"Viewport clip on {scr}: {tb['text']!r} {(x0, y0, x1, y1)} outside {(vx0, vy0, vx1, vy1)}"
                )

    n_boxes = len(text_boxes)
    for i in range(n_boxes):
        a = text_boxes[i]
        for j in range(i + 1, n_boxes):
            b = text_boxes[j]
            if a["screen"] != b["screen"]:
                continue
            ix0 = max(a["x0"], b["x0"])
            iy0 = max(a["y0"], b["y0"])
            ix1 = min(a["x1"], b["x1"])
            iy1 = min(a["y1"], b["y1"])
            if ix1 > ix0 and iy1 > iy0:
                overlap_errors.append(
                    f"Text overlap on {a['screen']}: {a['text']!r} {(a['x0'], a['y0'], a['x1'], a['y1'])} "
                    f"intersects {b['text']!r} {(b['x0'], b['y0'], b['x1'], b['y1'])}"
                )

    for idx_p, plate in enumerate(tap_plates):
        if plate["w"] < 48 or plate["h"] < 48:
            plate_errors.append(f"Tap plate {plate['id']} smaller than 48dp: {plate['w']}x{plate['h']}")
        if plate["corner_radius_px"] not in (0, 2):
            plate_errors.append(f"Tap plate {plate['id']} invalid radius {plate['corner_radius_px']}")
        if plate["shadow_blur_px"] != 0:
            plate_errors.append(f"Tap plate {plate['id']} non-zero shadow blur {plate['shadow_blur_px']}")
        for idx_q in range(idx_p + 1, len(tap_plates)):
            other = tap_plates[idx_q]
            if plate["screen"] != other["screen"]:
                continue
            dx = max(0, max(plate["x0"] - (other["x0"] + other["w"]), other["x0"] - (plate["x0"] + plate["w"])))
            dy = max(0, max(plate["y0"] - (other["y0"] + other["h"]), other["y0"] - (plate["y0"] + plate["h"])))
            clearance = max(dx, dy)
            if clearance < 8:
                plate_errors.append(
                    f"Insufficient clearance ({clearance}px < 8px) between {plate['id']} and {other['id']}"
                )

    passed = not clip_errors and not overlap_errors and not plate_errors
    return {
        "passed": passed,
        "text_box_count": len(text_boxes),
        "tap_plate_count": len(tap_plates),
        "clip_errors": clip_errors,
        "overlap_errors": overlap_errors,
        "plate_errors": plate_errors,
    }


def render_kaleido_day_4screen_png(out_path: Path) -> Dict[str, Any]:
    """Render the `1800x1160` 4-screen Kaleido Archival Day showcase PNG and verify layout."""
    canvas = ArchivalCanvas(SHOWCASE_WIDTH, SHOWCASE_HEIGHT, base_hex="#F4EFE4")
    _render_folio_masthead(canvas)

    # 4 side-by-side 410x944 hardware frames: 38 + 4*410 + 3*28 + 38 = 1800px exact
    margin_x = 38
    frame_w = 410
    gap_x = 28
    frame_y = 134

    _render_screen_1_home_folio(canvas, margin_x + 0 * (frame_w + gap_x), frame_y)
    _render_screen_2_endpoint_ledger(canvas, margin_x + 1 * (frame_w + gap_x), frame_y)
    _render_screen_3_horological_chronicle(canvas, margin_x + 2 * (frame_w + gap_x), frame_y)
    _render_screen_4_pq_certificate(canvas, margin_x + 3 * (frame_w + gap_x), frame_y)

    layout_audit = verify_rendered_layout(
        canvas.text_boxes,
        canvas.tap_plates,
        canvas.screen_viewports,
        canvas_width=SHOWCASE_WIDTH,
        canvas_height=SHOWCASE_HEIGHT,
    )
    if not layout_audit["passed"]:
        raise RuntimeError(f"Layout verification failed: {layout_audit}")

    png_bytes = encode_png_rgb(SHOWCASE_WIDTH, SHOWCASE_HEIGHT, bytes(canvas.buf))
    png_info = inspect_png_bytes(png_bytes)
    out_path.parent.mkdir(parents=True, exist_ok=True)
    out_path.write_bytes(png_bytes)

    return {
        "path": str(out_path),
        "width": png_info["width"],
        "height": png_info["height"],
        "byte_length": png_info["byte_length"],
        "screens_rendered": [
            "screen_1_home_folio",
            "screen_2_endpoint_ledger",
            "screen_3_horological_chronicle",
            "screen_4_pq_certificate",
        ],
        "layout_audit": layout_audit,
    }


# ---------------------------------------------------------------------------
# 7. Self-Contained Strict-CSP HTML/SVG Folio Preview Builder
# ---------------------------------------------------------------------------

def _svg_poly_points(pts: Sequence[Tuple[float, float]], scale: float = 100.0) -> str:
    return " ".join(f"{x * scale:.2f},{y * scale:.2f}" for x, y in pts)


def build_fox_wax_seal_svg(*, size_px: int = 136, svg_id: str = "kaleido-fox-seal") -> str:
    """Build a crisp inline vector SVG of the Cinnabar Wax Selfware Fox Seal (zero external refs)."""
    wax_pts = _svg_poly_points(_wax_contour_points(sample_count=96, lobes=12))
    fox_pts = _svg_poly_points(FOX_HEAD_OUTLINE)
    cheek_l = _svg_poly_points(FOX_LEFT_CHEEK_FACET)
    cheek_r = _svg_poly_points(FOX_RIGHT_CHEEK_FACET)
    crest = _svg_poly_points(FOX_FOREHEAD_CREST)
    oct_pts = "29,3 71,3 97,29 97,71 71,97 29,97 3,71 3,29"
    return (
        f'<svg id="{svg_id}" viewBox="0 0 100 100" width="{size_px}" height="{size_px}" '
        f'role="img" aria-label="Selfware Cinnabar Fox Wax Seal">'
        f'<polygon points="{oct_pts}" fill="none" stroke="#181614" stroke-width="1.4"/>'
        f'<g transform="translate(1.8,1.8)"><polygon points="{wax_pts}" fill="#161513"/></g>'
        f'<polygon points="{wax_pts}" fill="#A62B22" stroke="#6E1913" stroke-width="1.5"/>'
        f'<circle cx="50" cy="50" r="35.5" fill="none" stroke="#D8C39E" stroke-width="1.8"/>'
        f'<circle cx="50" cy="50" r="32.5" fill="none" stroke="#6E1913" stroke-width="0.9"/>'
        f'<polygon points="{fox_pts}" fill="#FFFFFF"/>'
        f'<polygon points="{cheek_l}" fill="#E8D8D2"/>'
        f'<polygon points="{cheek_r}" fill="#E8D8D2"/>'
        f'<polygon points="{crest}" fill="#F4EFE4"/>'
        f'<circle cx="{FOX_LEFT_EYE[0] * 100:.1f}" cy="{FOX_LEFT_EYE[1] * 100:.1f}" r="2.6" fill="#6E1913"/>'
        f'<circle cx="{FOX_RIGHT_EYE[0] * 100:.1f}" cy="{FOX_RIGHT_EYE[1] * 100:.1f}" r="2.6" fill="#6E1913"/>'
        f'<circle cx="{FOX_NOSE_TIP[0] * 100:.1f}" cy="{FOX_NOSE_TIP[1] * 100:.1f}" r="3.0" fill="#6E1913"/>'
        f"</svg>"
    )


def _build_chronometer_svg() -> str:
    ticks: List[str] = []
    for t in range(60):
        ang = math.radians(t * 6.0 - 90.0)
        ux = math.cos(ang)
        uy = math.sin(ang)
        if t % 15 == 0:
            r0, r1, sw, col = 68.0, 84.0, "2.4", "#A62B22"
        elif t % 5 == 0:
            r0, r1, sw, col = 71.0, 84.0, "1.8", "#161513"
        else:
            r0, r1, sw, col = 76.0, 84.0, "1.0", "#756D5E"
        x0 = 100.0 + ux * r0
        y0 = 100.0 + uy * r0
        x1 = 100.0 + ux * r1
        y1 = 100.0 + uy * r1
        ticks.append(
            f'<line x1="{x0:.2f}" y1="{y0:.2f}" x2="{x1:.2f}" y2="{y1:.2f}" stroke="{col}" stroke-width="{sw}"/>'
        )
    tick_markup = "".join(ticks)
    return (
        '<svg viewBox="0 0 200 200" width="188" height="188" role="img" '
        'aria-label="60-tick Swiss Horological Pomodoro Chronometer">'
        '<circle cx="100" cy="100" r="95" fill="#EAE3D2" stroke="#161513" stroke-width="2"/>'
        '<circle cx="100" cy="100" r="89" fill="none" stroke="#19445C" stroke-width="5" stroke-dasharray="395 170" transform="rotate(-90 100 100)"/>'
        '<circle cx="100" cy="100" r="67" fill="#FAF7F0" stroke="#756D5E" stroke-width="1.2"/>'
        f"{tick_markup}"
        '<text x="100" y="48" text-anchor="middle" font-family="ui-monospace,monospace" font-size="10" font-weight="700" fill="#A62B22">60</text>'
        '<text x="154" y="104" text-anchor="middle" font-family="ui-monospace,monospace" font-size="10" font-weight="700" fill="#161513">15</text>'
        '<text x="46" y="104" text-anchor="middle" font-family="ui-monospace,monospace" font-size="10" font-weight="700" fill="#161513">45</text>'
        '<line x1="109" y1="106" x2="48" y2="68" stroke="#19445C" stroke-width="3.6"/>'
        '<line x1="89" y1="108" x2="162" y2="58" stroke="#A62B22" stroke-width="2.0"/>'
        '<rect x="64" y="122" width="72" height="26" fill="#FAF7F0" stroke="#1B1917" stroke-width="1.4"/>'
        '<text x="100" y="140" text-anchor="middle" font-family="Georgia,serif" font-size="15" font-weight="700" fill="#161513">18:42</text>'
        '<circle cx="100" cy="100" r="6.5" fill="#6E4B11" stroke="#161513" stroke-width="1"/>'
        '<circle cx="100" cy="100" r="2.4" fill="#FAF7F0"/>'
        "</svg>"
    )


def build_kaleido_day_preview_html() -> str:
    """Emit a self-contained, zero-external-URL, strict-CSP HTML preview of all 4 screens."""
    hero_seal_svg = build_fox_wax_seal_svg(size_px=138, svg_id="fox-seal-screen1")
    mini_seal_svg = build_fox_wax_seal_svg(size_px=46, svg_id="fox-seal-screen4")
    chrono_svg = _build_chronometer_svg()

    html = f"""<!doctype html>
<html lang="en">
<head>
  <meta charset="utf-8">
  <meta name="viewport" content="width=device-width,initial-scale=1">
  <meta http-equiv="Content-Security-Policy" content="default-src 'none'; style-src 'unsafe-inline'; img-src 'self' data:;">
  <title>Kaleido Archival Day — Selfware Neo-Archival Color E-Ink Folio</title>
  <style>
    :root {{
      --canvas-vellum: #F4EFE4;
      --plate-surface: #FAF7F0;
      --plate-alt: #EAE3D2;
      --ink-primary: #161513;
      --ink-secondary: #3D3932;
      --rule-sharp: #1B1917;
      --rule-hairline: #756D5E;
      --arch-outer: #181614;
      --arch-inner: #8A8170;
      --cinnabar-wax: #A62B22;
      --prussian-cobalt: #19445C;
      --verdigris-patina: #1E5647;
      --ochre-brass: #6E4B11;
      --font-serif: "Iowan Old Style", "Palatino Linotype", "Book Antiqua", Georgia, serif;
      --font-mono: "SF Mono", "JetBrains Mono", ui-monospace, Menlo, Consolas, monospace;
    }}
    * {{ box-sizing: border-box; }}
    body {{
      margin: 0;
      padding: 24px;
      background: var(--canvas-vellum);
      color: var(--ink-primary);
      font-family: var(--font-mono);
      font-variant-numeric: tabular-nums lining-nums;
      line-height: 1.35;
    }}
    .arch-double-frame {{
      border: 1px solid var(--arch-outer);
      padding: 2px;
      background: var(--canvas-vellum);
      border-radius: 0px;
    }}
    .arch-double-inner {{
      border: 1px solid var(--arch-inner);
      background: var(--plate-surface);
      border-radius: 0px;
    }}
    .masthead {{
      max-width: 1720px;
      margin: 0 auto 24px;
    }}
    .masthead-body {{
      display: flex;
      flex-wrap: wrap;
      justify-content: space-between;
      align-items: center;
      gap: 16px;
      padding: 16px 20px;
    }}
    .masthead h1 {{
      margin: 0 0 6px;
      font-family: var(--font-serif);
      font-size: 1.45rem;
      letter-spacing: 0.08em;
      text-transform: uppercase;
      color: var(--ink-primary);
    }}
    .masthead p {{
      margin: 2px 0;
      font-size: 0.76rem;
      color: var(--ink-secondary);
      letter-spacing: 0.04em;
    }}
    .swatches {{
      display: flex;
      flex-wrap: wrap;
      gap: 10px;
    }}
    .swatch {{
      min-width: 124px;
      padding: 8px 10px;
      border: 1px solid var(--ink-primary);
      border-radius: 0px;
      box-shadow: 2px 2px 0px var(--ink-primary);
      text-align: center;
      font-size: 0.72rem;
      font-weight: 700;
    }}
    .swatch.cinnabar {{ background: var(--cinnabar-wax); color: #FFFFFF; }}
    .swatch.cobalt {{ background: var(--prussian-cobalt); color: var(--plate-surface); }}
    .swatch.verdigris {{ background: var(--verdigris-patina); color: var(--plate-surface); }}
    .swatch.brass {{ background: var(--ochre-brass); color: var(--plate-surface); }}
    .showcase-grid {{
      max-width: 1720px;
      margin: 0 auto;
      display: grid;
      grid-template-columns: repeat(auto-fit, minmax(360px, 1fr));
      gap: 24px;
    }}
    .device-bezel {{
      background: #26231F;
      border: 2px solid var(--ink-primary);
      border-radius: 2px;
      padding: 16px 10px;
      box-shadow: 4px 4px 0px #D5CCB8;
    }}
    .screen-body {{
      padding: 12px;
      display: flex;
      flex-direction: column;
      gap: 10px;
      min-height: 830px;
    }}
    .status-bar {{
      display: flex;
      justify-content: space-between;
      font-size: 0.70rem;
      color: var(--ink-secondary);
      padding-bottom: 6px;
      border-bottom: 1px solid var(--rule-sharp);
    }}
    .kicker-row {{
      display: flex;
      justify-content: space-between;
      align-items: center;
      font-size: 0.72rem;
      color: var(--ink-secondary);
    }}
    .stamp {{
      display: inline-block;
      padding: 3px 8px;
      border: 1px solid var(--ink-primary);
      border-radius: 0px;
      font-size: 0.68rem;
      font-weight: 700;
      letter-spacing: 0.05em;
    }}
    .stamp-verdigris {{ background: var(--verdigris-patina); color: var(--plate-surface); }}
    .stamp-cobalt {{ background: var(--prussian-cobalt); color: var(--plate-surface); }}
    .stamp-cinnabar {{ background: var(--cinnabar-wax); color: #FFFFFF; }}
    .stamp-brass {{ background: var(--ochre-brass); color: var(--plate-surface); }}
    .serif-title {{
      margin: 2px 0;
      text-align: center;
      font-family: var(--font-serif);
      font-size: 1.22rem;
      font-weight: 700;
      letter-spacing: 0.09em;
      text-transform: uppercase;
      line-height: 1.18;
    }}
    .sub-caption {{
      margin: 0;
      text-align: center;
      font-size: 0.70rem;
      color: var(--ink-secondary);
    }}
    .seal-chamber {{
      position: relative;
      background: var(--canvas-vellum);
      border: 1px solid var(--rule-hairline);
      border-radius: 0px;
      padding: 14px 10px 10px;
      text-align: center;
    }}
    .ledger-table {{
      width: 100%;
      border-collapse: collapse;
      border: 1px solid var(--rule-sharp);
      font-size: 0.72rem;
    }}
    .ledger-table th, .ledger-table td {{
      border: 1px solid var(--rule-hairline);
      padding: 7px 8px;
      text-align: left;
      vertical-align: middle;
    }}
    .ledger-table th {{
      background: var(--plate-alt);
      border-bottom: 1px solid var(--rule-sharp);
      font-weight: 700;
    }}
    .quad-grid {{
      display: grid;
      grid-template-columns: 1fr 1fr;
      border: 1px solid var(--rule-sharp);
      border-radius: 0px;
    }}
    .quad-cell {{
      border: 1px solid var(--rule-hairline);
      padding: 6px 8px;
      font-size: 0.70rem;
    }}
    .quad-head {{
      font-weight: 700;
      background: var(--plate-alt);
      padding: 3px 5px;
      margin-bottom: 4px;
      border-bottom: 1px solid var(--rule-hairline);
    }}
    .gauge-box {{
      border: 1px solid var(--rule-sharp);
      border-radius: 0px;
      background: var(--plate-surface);
    }}
    .gauge-head {{
      background: var(--plate-alt);
      border-bottom: 1px solid var(--rule-sharp);
      padding: 5px 8px;
      font-size: 0.70rem;
      font-weight: 700;
    }}
    .gauge-row {{
      padding: 6px 8px;
      font-size: 0.68rem;
    }}
    .gauge-track {{
      display: grid;
      grid-template-columns: repeat(10, 1fr);
      gap: 2px;
      padding: 2px;
      border: 1px solid var(--rule-sharp);
      background: var(--plate-alt);
      margin-top: 3px;
      height: 14px;
    }}
    .seg-on-cobalt {{ background: var(--prussian-cobalt); }}
    .seg-on-brass {{ background: var(--ochre-brass); }}
    .seg-on-verdigris {{ background: var(--verdigris-patina); }}
    .seg-off {{ background: transparent; border-right: 1px solid var(--rule-hairline); }}
    .guilloche-indenture {{
      border: 2px solid var(--arch-outer);
      outline: 1px solid var(--ochre-brass);
      outline-offset: -5px;
      background: var(--plate-surface);
      padding: 14px 12px;
      border-radius: 0px;
    }}
    .fp-block {{
      background: var(--plate-alt);
      border: 1px solid var(--rule-sharp);
      border-radius: 0px;
      margin: 8px 0;
      text-align: center;
      font-size: 0.72rem;
    }}
    .fp-head {{
      background: var(--ink-primary);
      color: var(--plate-surface);
      padding: 4px;
      font-size: 0.66rem;
      font-weight: 700;
    }}
    .fp-lines {{
      padding: 6px;
      letter-spacing: 0.06em;
      font-weight: 700;
    }}
    .silicon-banner {{
      display: flex;
      align-items: center;
      gap: 10px;
      background: var(--verdigris-patina);
      color: var(--plate-surface);
      border: 2px solid var(--ink-primary);
      padding: 8px 10px;
      border-radius: 0px;
    }}
    .plate-btn {{
      display: flex;
      flex-direction: column;
      justify-content: center;
      align-items: center;
      width: 100%;
      min-height: 48px;
      padding: 8px 12px;
      border-radius: 2px;
      font-family: var(--font-mono);
      font-weight: 700;
      font-size: 0.80rem;
      letter-spacing: 0.05em;
      text-transform: uppercase;
      box-shadow: 2px 2px 0px var(--ink-primary);
      cursor: pointer;
    }}
    .plate-btn:active {{
      transform: translate(2px, 2px);
      box-shadow: 0px 0px 0px var(--ink-primary);
    }}
    .plate-primary {{
      background: var(--prussian-cobalt);
      color: var(--plate-surface);
      border: 1px solid var(--ink-primary);
    }}
    .plate-secondary {{
      background: var(--plate-surface);
      color: var(--ink-primary);
      border: 2px solid var(--rule-sharp);
    }}
    .plate-sub {{
      font-size: 0.64rem;
      font-weight: 400;
      opacity: 0.94;
      margin-top: 2px;
    }}
    .btn-pair {{
      display: grid;
      grid-template-columns: 1fr 1fr;
      gap: 10px;
    }}
    .tab-bar {{
      margin-top: auto;
      display: grid;
      grid-template-columns: repeat(4, 1fr);
      border: 1px solid var(--rule-sharp);
      min-height: 48px;
      border-radius: 0px;
    }}
    .tab-cell {{
      display: flex;
      align-items: center;
      justify-content: center;
      font-size: 0.68rem;
      font-weight: 700;
      background: var(--plate-alt);
      color: var(--ink-primary);
      border-right: 1px solid var(--rule-sharp);
    }}
    .tab-cell:last-child {{ border-right: 0; }}
    .tab-cell.active {{
      background: var(--ink-primary);
      color: var(--plate-surface);
      border-top: 3px solid var(--cinnabar-wax);
    }}
    .fig-caption {{
      text-align: center;
      font-size: 0.72rem;
      color: var(--ink-secondary);
      margin-top: 8px;
      padding-top: 6px;
      border-top: 1px solid var(--arch-inner);
      letter-spacing: 0.06em;
    }}
  </style>
</head>
<body>
  <header class="masthead arch-double-frame">
    <div class="arch-double-inner masthead-body">
      <div>
        <h1>Kaleido Archival Day // Neo-Archival Color E-Ink</h1>
        <p>SELFWARE V0.9.17 MOBILE DESIGN SPECIMEN &middot; 300-PPI GALLERY-3 &amp; KALEIDO-3 &middot; 0-2PX SHARP GEOMETRY &middot; WCAG AAA 17.06:1</p>
        <p>PAIRED NIGHT SYSTEM: NOCTURNE_INTAGLIO_NIGHT &middot; ZERO GLASSMORPHIC BLUR &middot; 2PX HARD LETTERPRESS SHADOWS</p>
      </div>
      <div class="swatches">
        <div class="swatch cinnabar">CINNABAR<br>#A62B22 &middot; AAA 7.02:1</div>
        <div class="swatch cobalt">PRUSSIAN COBALT<br>#19445C &middot; AAA 9.70:1</div>
        <div class="swatch verdigris">VERDIGRIS PATINA<br>#1E5647 &middot; AAA 7.92:1</div>
        <div class="swatch brass">OCHRE BRASS<br>#6E4B11 &middot; AAA 7.33:1</div>
      </div>
    </div>
  </header>

  <main class="showcase-grid">
    <!-- SCREEN 1: ARCHIVAL FOX WAX-SEAL HOME FOLIO -->
    <section aria-label="Screen 1 Archival Fox Wax-Seal Home Folio">
      <div class="device-bezel">
        <div class="arch-double-frame">
          <div class="arch-double-inner screen-body">
            <div class="status-bar"><span>SELFWARE V0.9.17</span><span>AIR-GAP &middot; 98%</span></div>
            <div class="kicker-row">
              <span>FOLIO I // SOVEREIGN HOME</span>
              <span class="stamp stamp-verdigris">0 B CLOUD</span>
            </div>
            <div class="seal-chamber">
              {hero_seal_svg}
              <div class="sub-caption">SELFWARE CHANCERY // LOCAL SILICON</div>
            </div>
            <h2 class="serif-title">SPEAK TO BECOME<br>ANY INSTRUMENT</h2>
            <p class="sub-caption">VOICE-FIRST FIELD FOLIO // QWEN-3.5 INT4</p>
            <div class="quad-grid">
              <div class="quad-cell"><div class="quad-head">01 VOICE STUDIO</div>WHISPER-CPP 14MS</div>
              <div class="quad-cell"><div class="quad-head">02 LOCAL STACK</div>127.0.0.1 READY</div>
              <div class="quad-cell"><div class="quad-head">03 CHRONOMETER</div>25:00 FIELD FOCUS</div>
              <div class="quad-cell"><div class="quad-head">04 PQ NOTARY</div>ML-DSA-65 SEALED</div>
            </div>
            <div class="gauge-box" style="padding:8px;background:var(--plate-alt);">
              <strong>MIC ARMED // ON-DEVICE NPU</strong><br>
              <span style="font-size:0.68rem;color:var(--verdigris-patina);font-weight:700;">LATENCY 18MS | EGRESS 0.0 KB</span>
            </div>
            <button type="button" class="plate-btn plate-primary">
              <span>[ INVOKE VOICE INSTRUMENT ]</span>
              <span class="plate-sub">HOLD OR TAP // OFFLINE VOICE</span>
            </button>
            <button type="button" class="plate-btn plate-secondary">
              <span>OPEN ENDPOINT LEDGER -&gt;</span>
            </button>
            <nav class="tab-bar" aria-label="Folio Navigation 1">
              <div class="tab-cell active">I.HOME</div>
              <div class="tab-cell">II.STACK</div>
              <div class="tab-cell">III.CHRONO</div>
              <div class="tab-cell">IV.CERT</div>
            </nav>
          </div>
        </div>
      </div>
      <div class="fig-caption">FIG. 01 // ARCHIVAL FOX WAX-SEAL HOME FOLIO</div>
    </section>

    <!-- SCREEN 2: ENDPOINT & LOCAL-STACK ENABLEMENT LEDGER -->
    <section aria-label="Screen 2 Endpoint and Local-Stack Enablement Ledger">
      <div class="device-bezel">
        <div class="arch-double-frame">
          <div class="arch-double-inner screen-body">
            <div class="status-bar"><span>SELFWARE V0.9.17</span><span>AIR-GAP &middot; 98%</span></div>
            <div class="kicker-row">
              <span>FOLIO II // STACK REGISTER</span>
              <span class="stamp stamp-verdigris">LOOPBACK LOCK</span>
            </div>
            <h2 class="serif-title">LOCAL STACK LEDGER</h2>
            <p class="sub-caption">STRICT ZDR FIREWALL // 0 B CLOUD EGRESS</p>
            <table class="ledger-table">
              <thead>
                <tr><th>ENDPOINT / DAEMON</th><th>STATE</th></tr>
              </thead>
              <tbody>
                <tr>
                  <td><strong>127.0.0.1:8787 RUST</strong><br>SELFWARE-CORE | 1.4MS</td>
                  <td><span class="stamp stamp-verdigris">[ACTIVE]</span></td>
                </tr>
                <tr>
                  <td><strong>127.0.0.1:11434 OLLAMA</strong><br>QWEN3.5-9B-Q4 | 42.8 T/S</td>
                  <td><span class="stamp stamp-cobalt">[BOUND]</span></td>
                </tr>
                <tr>
                  <td><strong>OPENROUTER ZDR</strong><br>CLOUD GATEWAY | RULE #04</td>
                  <td><span class="stamp stamp-cinnabar">[DENY]</span></td>
                </tr>
                <tr>
                  <td><strong>192.168.1.44:9443 LAN</strong><br>MAC-STUDIO | MTLS PINNED</td>
                  <td><span class="stamp stamp-brass">[STANDBY]</span></td>
                </tr>
              </tbody>
            </table>
            <div class="gauge-box">
              <div class="gauge-head">UNIFIED RAM &amp; 4-BIT KV BRASS GAUGE</div>
              <div class="gauge-row">
                <div>WEIGHTS INT4 &middot; 4.6 / 8.0 GB (58%)</div>
                <div class="gauge-track">
                  <span class="seg-on-cobalt"></span><span class="seg-on-cobalt"></span><span class="seg-on-cobalt"></span><span class="seg-on-cobalt"></span><span class="seg-on-cobalt"></span><span class="seg-on-cobalt"></span><span class="seg-off"></span><span class="seg-off"></span><span class="seg-off"></span><span class="seg-off"></span>
                </div>
              </div>
              <div class="gauge-row">
                <div>4-BIT KV CACHE &middot; 1.2 / 2.0 GB (60%)</div>
                <div class="gauge-track">
                  <span class="seg-on-brass"></span><span class="seg-on-brass"></span><span class="seg-on-brass"></span><span class="seg-on-brass"></span><span class="seg-on-brass"></span><span class="seg-on-brass"></span><span class="seg-off"></span><span class="seg-off"></span><span class="seg-off"></span><span class="seg-off"></span>
                </div>
              </div>
            </div>
            <button type="button" class="plate-btn plate-primary">
              <span>[ 1-TAP SPAWN STACK ]</span>
              <span class="plate-sub">BOOT RUST :8787 + OLLAMA :11434</span>
            </button>
            <button type="button" class="plate-btn plate-secondary">
              <span>AUDIT LOOPBACK SOCKETS</span>
            </button>
            <nav class="tab-bar" aria-label="Folio Navigation 2">
              <div class="tab-cell">I.HOME</div>
              <div class="tab-cell active">II.STACK</div>
              <div class="tab-cell">III.CHRONO</div>
              <div class="tab-cell">IV.CERT</div>
            </nav>
          </div>
        </div>
      </div>
      <div class="fig-caption">FIG. 02 // ENDPOINT &amp; LOCAL-STACK LEDGER</div>
    </section>

    <!-- SCREEN 3: HOROLOGICAL POMODORO & DAILY FIELD CHRONICLE -->
    <section aria-label="Screen 3 Horological Pomodoro and Daily Field Chronicle">
      <div class="device-bezel">
        <div class="arch-double-frame">
          <div class="arch-double-inner screen-body">
            <div class="status-bar"><span>SELFWARE V0.9.17</span><span>AIR-GAP &middot; 98%</span></div>
            <div class="kicker-row">
              <span>FOLIO III // HOROLOGY</span>
              <span class="stamp stamp-brass">ESCAPEMENT 1HZ</span>
            </div>
            <h2 class="serif-title">FIELD CHRONOMETER</h2>
            <div class="seal-chamber">
              {chrono_svg}
              <div class="sub-caption">CAL. SW-60 &middot; CYCLE 03/04 &middot; DEEP FOCUS</div>
            </div>
            <table class="ledger-table">
              <thead>
                <tr><th>#</th><th>DAILY FIELD CHRONICLE</th><th>STATUS</th></tr>
              </thead>
              <tbody>
                <tr><td>01</td><td>[X] AUDIT KALEIDO WCAG AAA</td><td><span class="stamp stamp-verdigris">DONE</span></td></tr>
                <tr><td>02</td><td>[X] SEAL ML-DSA-65 BUNDLE</td><td><span class="stamp stamp-verdigris">DONE</span></td></tr>
                <tr><td>03</td><td>[&gt;] SPAWN 127.0.0.1:8787</td><td><span class="stamp stamp-cobalt">NOW</span></td></tr>
                <tr><td>04</td><td>[ ] DICTATE EVENING FOLIO</td><td><span class="stamp stamp-brass">17:00</span></td></tr>
              </tbody>
            </table>
            <div class="btn-pair">
              <button type="button" class="plate-btn plate-primary">
                <span>ENGAGE 25:00</span>
                <span class="plate-sub">ESCAPEMENT</span>
              </button>
              <button type="button" class="plate-btn plate-secondary">
                <span>LOG ENTRY</span>
                <span class="plate-sub">CHRONICLE</span>
              </button>
            </div>
            <nav class="tab-bar" aria-label="Folio Navigation 3">
              <div class="tab-cell">I.HOME</div>
              <div class="tab-cell">II.STACK</div>
              <div class="tab-cell active">III.CHRONO</div>
              <div class="tab-cell">IV.CERT</div>
            </nav>
          </div>
        </div>
      </div>
      <div class="fig-caption">FIG. 03 // HOROLOGICAL POMODORO &amp; CHRONICLE</div>
    </section>

    <!-- SCREEN 4: POST-QUANTUM ML-DSA-65 SOVEREIGN CERTIFICATE -->
    <section aria-label="Screen 4 Post-Quantum ML-DSA-65 Sovereign Certificate">
      <div class="device-bezel">
        <div class="arch-double-frame">
          <div class="arch-double-inner screen-body">
            <div class="status-bar"><span>SELFWARE V0.9.17</span><span>AIR-GAP &middot; 98%</span></div>
            <div class="kicker-row">
              <span>FOLIO IV // PQ NOTARY</span>
              <span class="stamp stamp-cinnabar">FIPS-204 L3</span>
            </div>
            <h2 class="serif-title">SOVEREIGN NOTARY</h2>
            <p class="sub-caption">POST-QUANTUM ML-DSA-65 SILICON INDENTURE</p>
            <div class="guilloche-indenture">
              <div class="sub-caption" style="color:var(--ochre-brass);font-weight:700;">CERTIFICATE OF HARDWARE SOVEREIGNTY</div>
              <div class="fp-block">
                <div class="fp-head">VERIFYING KEY FINGERPRINT (SHA3-256)</div>
                <div class="fp-lines">
                  7F4A:9C12:E80B:3D51:A2C9:44F0<br>
                  19B8:6E33:D07A:55C1:8E2F:91A4<br>
                  C305:4B7E:22D9:F618:0A73:5E8C<br>
                  E1D4:882A:7C0F:39B6:D412:6FA9
                </div>
              </div>
              <table class="ledger-table">
                <tbody>
                  <tr><td>ENCLAVE</td><td>SECURE SILICON + AVF</td></tr>
                  <tr><td>KEY / SIG</td><td>PK 1952 B | SIG 3309 B</td></tr>
                  <tr><td>CLOUD BYTES</td><td>0 B EGRESS (AIR-GAP)</td></tr>
                  <tr><td>ISSUED UTC</td><td>2026-12-15T21:09:39Z</td></tr>
                </tbody>
              </table>
            </div>
            <div class="silicon-banner">
              {mini_seal_svg}
              <div>
                <div style="font-size:0.92rem;font-weight:700;letter-spacing:0.06em;">SEALED ON SILICON</div>
                <div style="font-size:0.66rem;">NON-EXPORTABLE HARDWARE PRIVATE KEY</div>
              </div>
            </div>
            <button type="button" class="plate-btn plate-primary">
              <span>[ VERIFY SIGNATURE OFFLINE ]</span>
              <span class="plate-sub">FIPS-204 ML-DSA-65 DETERMINISTIC CHECK</span>
            </button>
            <button type="button" class="plate-btn plate-secondary">
              <span>EXPORT SELECTIVE PROOF (.CBOR)</span>
            </button>
            <nav class="tab-bar" aria-label="Folio Navigation 4">
              <div class="tab-cell">I.HOME</div>
              <div class="tab-cell">II.STACK</div>
              <div class="tab-cell">III.CHRONO</div>
              <div class="tab-cell active">IV.CERT</div>
            </nav>
          </div>
        </div>
      </div>
      <div class="fig-caption">FIG. 04 // POST-QUANTUM ML-DSA-65 CERTIFICATE</div>
    </section>
  </main>
</body>
</html>
"""
    lint_res = lint_kaleido_archival_css(html)
    if not lint_res["passed"]:
        raise RuntimeError(f"Generated HTML failed anti-slop linter: {lint_res}")
    return html


def generate_kaleido_day_bundle(out_dir: Path = DEFAULT_ARTIFACT_DIR) -> Dict[str, Any]:
    """Run token verification, render 4-screen PNG + HTML folio, and return structured summary."""
    out_dir.mkdir(parents=True, exist_ok=True)
    token_report = verify_kaleido_day_tokens()
    if not token_report["passed"]:
        raise RuntimeError(f"Token WCAG/Kaleido verification failed: {token_report['violations']}")

    png_path = out_dir / "kaleido_archival_day_4screen_showcase.png"
    html_path = out_dir / "kaleido_day_preview.html"
    summary_path = out_dir / "summary.json"

    png_report = render_kaleido_day_4screen_png(png_path)
    html_text = build_kaleido_day_preview_html()
    html_lint = lint_kaleido_archival_css(html_text)
    html_path.write_text(html_text, encoding="utf-8")

    summary: Dict[str, Any] = {
        "theme_id": THEME_ID,
        "display_name": THEME_DISPLAY_NAME,
        "paired_night_theme_id": PAIRED_NIGHT_THEME_ID,
        "spec_doc": "docs/mobile/DESIGN_SPEC_KALEIDO_EINK_DAY_NIGHT.md",
        "tokens": KALEIDO_ARCHIVAL_DAY_TOKENS,
        "token_verification": token_report,
        "showcase_png": png_report,
        "preview_html": {
            "path": str(html_path),
            "byte_length": html_path.stat().st_size,
            "csp_locked": "default-src 'none'" in html_text,
            "lint_report": html_lint,
        },
        "all_gates_passed": bool(
            token_report["passed"]
            and png_report["layout_audit"]["passed"]
            and html_lint["passed"]
        ),
    }
    summary_path.write_text(json.dumps(summary, indent=2) + "\n", encoding="utf-8")
    return summary


def main(argv: Optional[Sequence[str]] = None) -> int:
    parser = argparse.ArgumentParser(
        description="Kaleido Archival Day Color E-Ink Design System Validator & 4-Screen Renderer"
    )
    parser.add_argument(
        "--out-dir",
        type=Path,
        default=DEFAULT_ARTIFACT_DIR,
        help="Output artifact directory for showcase PNG, HTML preview, and summary.json",
    )
    parser.add_argument(
        "--verify-only",
        action="store_true",
        help="Run WCAG 2.1 + Kaleido mineral gamut + CSS linter checks without writing files",
    )
    args = parser.parse_args(argv)

    if args.verify_only:
        token_report = verify_kaleido_day_tokens()
        html_text = build_kaleido_day_preview_html()
        lint_report = lint_kaleido_archival_css(html_text)
        ok = token_report["passed"] and lint_report["passed"]
        print(
            json.dumps(
                {
                    "theme_id": THEME_ID,
                    "verify_only": True,
                    "token_verification_passed": token_report["passed"],
                    "html_lint_passed": lint_report["passed"],
                    "contrast_checks": len(token_report["contrast_checks"]),
                },
                indent=2,
            )
        )
        return 0 if ok else 1

    summary = generate_kaleido_day_bundle(args.out_dir)
    print(
        json.dumps(
            {
                "theme_id": summary["theme_id"],
                "all_gates_passed": summary["all_gates_passed"],
                "showcase_png": summary["showcase_png"]["path"],
                "dimensions": f"{summary['showcase_png']['width']}x{summary['showcase_png']['height']}",
                "preview_html": summary["preview_html"]["path"],
                "text_boxes_verified": summary["showcase_png"]["layout_audit"]["text_box_count"],
                "tap_plates_verified": summary["showcase_png"]["layout_audit"]["tap_plate_count"],
            },
            indent=2,
        )
    )
    return 0 if summary["all_gates_passed"] else 1


if __name__ == "__main__":
    sys.exit(main())
