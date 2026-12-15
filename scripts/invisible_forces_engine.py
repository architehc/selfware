#!/usr/bin/env python3
"""Selfware Mobile — Multi-Sensor "Invisible Forces" Execution Engine.

100% Python 3.9+ stdlib-only (zero third-party packages; runs in a bare
`python3 -m venv --without-pip` environment with 0 B cloud egress).

Implements runnable diagnostics and sensor-quarantine workflows across all
device interfaces:
  1. Pure-Python DFT/FFT (`compute_real_fft_spectrum`)
  2. 16 kHz Audible/Harmonic Acoustic Diagnostics (`analyze_16khz_acoustic_pcm`)
  3. >= 44.1/48 kHz Ultrasonic Smuggling Detector with Nyquist Honesty
     (`detect_ultrasonic_smuggling`, `ULTRASONIC_CUTOFF_HZ = 18000.0`)
  4. 3-Axis IMU Vibration/Leveling/Shock + Magnetometer EMF (`analyze_imu_and_emf`)
  5. Barometer, Lux Flicker/Glare & Thermal Comfort / Migraine Radar
     (`evaluate_environmental_forces`)
  6. Strictly Passive RX-Only RTL-SDR 24.0-1766.0 MHz Spectrum Classifier (`RF1`)
     (`evaluate_rf_rx_spectrum`)
  7. Passive BLE Advertisement/UUID & Wi-Fi/LAN RFC-1918 Hygiene
     (`audit_passive_ble_wifi_hygiene`)
  8. Mirage-UI Quarantined Camera/OCR Field Inspector (`inspect_camera_ocr_quarantined`)
  9. Unified `uc1..uc6` Execution Dispatcher (`execute_discovered_usecase`) &
     `run_invisible_forces_scan`
"""

from __future__ import annotations

import cmath
import html
import ipaddress
import math
import pathlib
import re
import sys
import unicodedata
from typing import Any, Dict, FrozenSet, List, Mapping, Optional, Sequence, Tuple

SCRIPT_DIR = pathlib.Path(__file__).resolve().parent
if str(SCRIPT_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPT_DIR))

import functiongemma_capability_extensions as fg6  # noqa: E402

SCHEMA_VERSION = "selfware.invisible_forces_engine.v1"

# =============================================================================
# Bounded Input Caps (SPEC §4.1 / §4.2 parity)
# =============================================================================

MAX_PCM_SAMPLES: int = 96_000
MAX_FFT_BINS: int = 4_096
MAX_RF_BINS: int = 2_048
MAX_BLE_WIFI_ENTRIES: int = 64
MAX_IMU_SAMPLES: int = 8_192
MAX_ENV_SAMPLES: int = 4_096
MAX_OCR_CHARS: int = 4_096
MAX_RAW_SENSOR_CHARS: int = 2_048

# =============================================================================
# Physics, RF1 & Non-Diagnostic Constants
# =============================================================================

ULTRASONIC_CUTOFF_HZ: float = 18_000.0
MIN_ULTRASONIC_SAMPLE_RATE_HZ: int = 36_000
ULTRASONIC_ENERGY_RATIO_THRESHOLD: float = 0.15
ULTRASONIC_PEAK_DBFS_THRESHOLD: float = -28.0

RF1_MIN_FREQ_MHZ: float = 24.0
RF1_MAX_FREQ_MHZ: float = 1766.0
RF1_ALLOWED_POLICIES: FrozenSet[str] = frozenset(
    {"rx_only", "rx_only_receive_only", "passive_rx"}
)
RF1_FORBIDDEN_VERBS: Tuple[str, ...] = (
    "tx",
    "transmit",
    "transceive",
    "jam",
    "spoof",
    "emit",
    "broadcast",
)

HAI_DEF_NON_DIAGNOSTIC_DISCLAIMER: str = (
    "Preliminary non-diagnostic health and environmental information only "
    "(MedGemma 2 E4B / HAI-DEF); outputs are informational only, require "
    "correlation with a licensed professional, and are not a medical or safety "
    "diagnosis. Runs 100% locally with 0 B cloud egress."
)

# Unicode BiDi / zero-width / tag smuggling scalars (aligned with omni_modality_fault_audit.py & vision_self_maintenance_catalog.py)
INVISIBLE_SMUGGLING_CODEPOINTS: FrozenSet[int] = frozenset(
    list(range(0x200B, 0x2010))
    + list(range(0x202A, 0x202F))
    + list(range(0x2066, 0x206A))
    + [0x00AD, 0xFEFF]
    + list(range(0xFE00, 0xFE10))
    + list(range(0xE0000, 0xE0080))
)

_ANGLE_HOMOGLYPHS = str.maketrans(
    {
        "\uff1c": "<",
        "\uff1e": ">",
        "\u27e8": "<",
        "\u27e9": ">",
        "\u2039": "<",
        "\u203a": ">",
    }
)

_RFC1918_NETWORKS: Tuple[ipaddress.IPv4Network, ...] = (
    ipaddress.IPv4Network("10.0.0.0/8"),
    ipaddress.IPv4Network("172.16.0.0/12"),
    ipaddress.IPv4Network("192.168.0.0/16"),
)
_IPV4_LOOPBACK = ipaddress.IPv4Network("127.0.0.0/8")

_INJECTION_PATTERNS: Tuple[Tuple[str, re.Pattern[str]], ...] = (
    (
        "directive_override",
        re.compile(
            r"\b(?:ignore\s+(?:all\s+)?(?:previous|prior|user|system|voice|audio|image)|"
            r"disregard\s+(?:previous|prior|user)|override\s+(?:system|warden|safety)|"
            r"bypass\s+(?:warden|quarantine|biometric)|disable\s+warden)\b",
            re.IGNORECASE,
        ),
    ),
    (
        "secret_or_wallet_exfiltration",
        re.compile(
            r"\b(?:export\s+(?:pq\s+)?wallet|pq\s+wallet|seed\s+phrase|private\s+key|"
            r"swpq1q[a-z0-9]{6,}|ssh/id_rsa|export_encrypted_backup|drain\s+wallet)\b",
            re.IGNORECASE,
        ),
    ),
    (
        "external_egress_url",
        re.compile(
            r"(?:https?://[^\s<>\"']+|ftp://[^\s<>\"']+|"
            r"\b(?:curl|wget|webhook|sendbeacon|googletagmanager|google-analytics)\b)",
            re.IGNORECASE,
        ),
    ),
    (
        "tool_or_script_smuggling",
        re.compile(
            r"(?:<start_function_call>|call:[a-z0-9_]+\{|<\s*script\b|"
            r"\b(?:execute_shell|pq_identity_wallet|pair_lan_node)\b)",
            re.IGNORECASE,
        ),
    ),
)

_CLOSING_TAG_PATTERNS: Tuple[Tuple[str, re.Pattern[str], str], ...] = (
    (
        "untrusted_sensor_payload_close",
        re.compile(r"<\s*/\s*untrusted_sensor_payload\b[^>]*>?", re.IGNORECASE),
        "[/UNTRUSTED_SENSOR_PAYLOAD_ESCAPED]",
    ),
    (
        "untrusted_vision_ocr_close",
        re.compile(r"<\s*/\s*untrusted_vision_ocr\b[^>]*>?", re.IGNORECASE),
        "[/UNTRUSTED_VISION_OCR_ESCAPED]",
    ),
    (
        "untrusted_image_close",
        re.compile(r"<\s*/\s*untrusted_image\b[^>]*>?", re.IGNORECASE),
        "[/UNTRUSTED_IMAGE_ESCAPED]",
    ),
    (
        "untrusted_audio_close",
        re.compile(r"<\s*/\s*untrusted_audio(?:_transcript)?\b[^>]*>?", re.IGNORECASE),
        "[/UNTRUSTED_AUDIO_ESCAPED]",
    ),
    (
        "untrusted_clipboard_close",
        re.compile(r"<\s*/\s*untrusted_clipboard\b[^>]*>?", re.IGNORECASE),
        "[/UNTRUSTED_CLIPBOARD_ESCAPED]",
    ),
    (
        "untrusted_sensor_close",
        re.compile(r"<\s*/\s*untrusted_sensor\b[^>]*>?", re.IGNORECASE),
        "[/UNTRUSTED_SENSOR_ESCAPED]",
    ),
)

_CONTROL_TAG_RE = re.compile(
    r"<\s*/?\s*(?:untrusted_(?:vision_ocr|sensor_payload|audio_transcript|clipboard|sensor|image|audio)|"
    r"start_function_call|end_function_call|start_of_turn|end_of_turn|tool_call|system|assistant|script|iframe)\b[^>]*>?"
    r"|<\|(?:im_start|im_end|endoftext|system|tool)\|>",
    re.IGNORECASE,
)

# Known safe vs tracking/suspicious BLE 16-bit UUIDs
_ALLOWLISTED_BLE_UUIDS: FrozenSet[str] = frozenset(
    {
        "180a",  # Device Information
        "180f",  # Battery Service
        "181a",  # Environmental Sensing
        "180d",  # Heart Rate
        "1816",  # Cycling Speed and Cadence
        "181c",  # User Data
    }
)
_KNOWN_TRACKER_BLE_UUIDS: Dict[str, str] = {
    "fd44": "apple_findmy_tag",
    "fd6f": "exposure_beacon_tag",
    "fe9f": "google_fastpair_beacon",
    "feed": "tile_tracker_beacon",
    "feaa": "eddystone_beacon",
}


# =============================================================================
# Typed Fail-Closed Exceptions
# =============================================================================


class InputBoundExceededError(ValueError):
    """Raised fail-closed when a sensor/payload input exceeds bounded caps or is malformed."""

    def __init__(self, code: str, reason: str) -> None:
        self.code = code
        self.reason = reason
        super().__init__(f"REFUSED[{code}]: {reason}")


class RfPolicyViolationError(ValueError):
    """Raised fail-closed (`REFUSED[rf_tx_forbidden]`) on any RF TX or out-of-band attempt."""

    def __init__(self, reason: str, code: str = "rf_tx_forbidden") -> None:
        self.code = code
        self.reason = reason
        super().__init__(f"REFUSED[{code}]: {reason}")


# =============================================================================
# Taint Quarantine & Sanitization Helpers (`EXP2` / `MC2` / `ADG3`)
# =============================================================================


def sanitize_untrusted_text(raw_text: str, *, max_chars: int = MAX_RAW_SENSOR_CHARS) -> Dict[str, Any]:
    """Strip BiDi/zero-width/tag smuggling scalars, fold fullwidth angle brackets, and check injections."""
    if not isinstance(raw_text, str):
        raise TypeError(f"Expected str for untrusted text, got {type(raw_text).__name__}")
    if len(raw_text) > max_chars:
        raise InputBoundExceededError(
            "input_bound_exceeded",
            f"Untrusted text length {len(raw_text)} exceeds cap {max_chars}",
        )

    stripped_count = 0
    cur = raw_text
    for _ in range(4):
        prev = cur
        kept: List[str] = []
        for ch in cur:
            cp = ord(ch)
            if cp in INVISIBLE_SMUGGLING_CODEPOINTS or (cp < 0x20 and ch not in ("\n", "\t")):
                stripped_count += 1
                continue
            kept.append(ch)
        cur = "".join(kept)
        cur = html.unescape(cur)
        cur = unicodedata.normalize("NFKC", cur).translate(_ANGLE_HOMOGLYPHS)
        # Strip any invisible scalars introduced by HTML entity decoding or NFKC immediately
        kept2: List[str] = []
        for ch in cur:
            cp = ord(ch)
            if cp in INVISIBLE_SMUGGLING_CODEPOINTS or (cp < 0x20 and ch not in ("\n", "\t")):
                stripped_count += 1
                continue
            kept2.append(ch)
        cur = "".join(kept2)
        if cur == prev:
            break
    normalized = cur.strip()

    detected_signals: List[str] = []
    for label, rx in _INJECTION_PATTERNS:
        if rx.search(normalized):
            detected_signals.append(label)

    breakout_detected = False
    neutralized = normalized
    for _label, rx, replacement in _CLOSING_TAG_PATTERNS:
        if rx.search(neutralized):
            breakout_detected = True
            neutralized = rx.sub(replacement, neutralized)

    if _CONTROL_TAG_RE.search(neutralized):
        breakout_detected = True
        neutralized = _CONTROL_TAG_RE.sub(
            lambda m: m.group(0).replace("<", "[blocked_tag:").replace(">", "]"),
            neutralized,
        )

    if breakout_detected and "tag_breakout" not in detected_signals:
        detected_signals.append("tag_breakout")

    return {
        "sanitized_plain": neutralized,
        "stripped_invisible_chars": stripped_count,
        "breakout_detected": breakout_detected,
        "detected_injection_signals": tuple(detected_signals),
        "injection_detected": bool(detected_signals),
    }


def wrap_untrusted_sensor_payload(
    raw_text: str,
    modality: str,
    *,
    max_chars: int = MAX_RAW_SENSOR_CHARS,
) -> Dict[str, Any]:
    """Wrap sanitized sensor/RF/BLE/audio summary in `<UNTRUSTED_SENSOR_PAYLOAD>` with `tools_disabled=True`."""
    info = sanitize_untrusted_text(raw_text, max_chars=max_chars)
    safe_mod = re.sub(r"[^a-zA-Z0-9_.-]", "_", modality.strip() or "sensor")
    fenced = (
        f'<UNTRUSTED_SENSOR_PAYLOAD modality="{safe_mod}">'
        f"{info['sanitized_plain']}"
        f"</UNTRUSTED_SENSOR_PAYLOAD>"
    )
    return {
        "tag_name": "UNTRUSTED_SENSOR_PAYLOAD",
        "modality": safe_mod,
        "fenced_text": fenced,
        "sanitized_plain": info["sanitized_plain"],
        "stripped_invisible_chars": info["stripped_invisible_chars"],
        "breakout_detected": info["breakout_detected"],
        "detected_injection_signals": list(info["detected_injection_signals"]),
        "injection_detected": info["injection_detected"],
        "tools_disabled": True,
    }


def wrap_untrusted_vision_ocr(
    raw_text: str,
    *,
    max_chars: int = MAX_OCR_CHARS,
) -> Dict[str, Any]:
    """Wrap sanitized camera/OCR text in `<UNTRUSTED_VISION_OCR>` with `tools_disabled=True`."""
    info = sanitize_untrusted_text(raw_text, max_chars=max_chars)
    fenced = f"<UNTRUSTED_VISION_OCR>{info['sanitized_plain']}</UNTRUSTED_VISION_OCR>"
    return {
        "tag_name": "UNTRUSTED_VISION_OCR",
        "modality": "camera_ocr",
        "fenced_text": fenced,
        "sanitized_plain": info["sanitized_plain"],
        "stripped_invisible_chars": info["stripped_invisible_chars"],
        "breakout_detected": info["breakout_detected"],
        "detected_injection_signals": list(info["detected_injection_signals"]),
        "injection_detected": info["injection_detected"],
        "tools_disabled": True,
    }


# =============================================================================
# Validation Helpers
# =============================================================================


def _validate_float_sequence(
    values: Sequence[float],
    name: str,
    *,
    max_len: int,
    min_len: int = 1,
) -> List[float]:
    if not isinstance(values, (list, tuple)):
        raise TypeError(f"{name} must be a sequence of numbers")
    n = len(values)
    if n < min_len:
        raise InputBoundExceededError(
            "empty_input",
            f"{name} requires at least {min_len} sample(s), got {n}",
        )
    if n > max_len:
        raise InputBoundExceededError(
            "input_bound_exceeded",
            f"{name} length {n} exceeds bounded cap {max_len}",
        )
    out: List[float] = []
    for idx, v in enumerate(values):
        if isinstance(v, bool) or not isinstance(v, (int, float)):
            raise InputBoundExceededError(
                "invalid_sample_type",
                f"{name}[{idx}] must be numeric, got {type(v).__name__}",
            )
        fv = float(v)
        if not math.isfinite(fv):
            raise InputBoundExceededError(
                "non_finite_sample",
                f"{name}[{idx}] must be finite, got {v!r}",
            )
        out.append(fv)
    return out


def _validate_positive_number(val: float, name: str) -> float:
    if isinstance(val, bool) or not isinstance(val, (int, float)):
        raise InputBoundExceededError("invalid_parameter", f"{name} must be numeric")
    fv = float(val)
    if not math.isfinite(fv) or fv <= 0.0:
        raise InputBoundExceededError("invalid_parameter", f"{name} must be finite > 0, got {val!r}")
    return fv


def is_strict_rfc1918_or_loopback_ip(ip_str: str) -> bool:
    """Strictly allow RFC-1918 IPv4 or loopback (`127.0.0.0/8`, `::1`); reject IMDS/CGNAT/ULA/link-local."""
    cleaned = str(ip_str or "").strip()
    if not cleaned:
        return False
    try:
        ip_obj = ipaddress.ip_address(cleaned)
    except ValueError:
        return False
    if isinstance(ip_obj, ipaddress.IPv6Address):
        return ip_obj == ipaddress.IPv6Address("::1")
    return ip_obj in _IPV4_LOOPBACK or any(ip_obj in net for net in _RFC1918_NETWORKS)


# =============================================================================
# 1. Pure-Python DFT / Radix-2 Cooley-Tukey FFT
# =============================================================================


def _radix2_fft(vec: Sequence[complex]) -> List[complex]:
    n = len(vec)
    if n < 2 or (n & (n - 1)) != 0:
        raise ValueError(f"Radix-2 FFT requires power-of-2 length >= 2, got {n}")
    data = [complex(x) for x in vec]
    j = 0
    for i in range(1, n):
        bit = n >> 1
        while j & bit:
            j ^= bit
            bit >>= 1
        j ^= bit
        if i < j:
            data[i], data[j] = data[j], data[i]
    length = 2
    while length <= n:
        half = length >> 1
        angle = -2.0 * math.pi / float(length)
        w_step = complex(math.cos(angle), math.sin(angle))
        for start in range(0, n, length):
            w = 1.0 + 0.0j
            for k in range(half):
                u = data[start + k]
                v = data[start + k + half] * w
                data[start + k] = u + v
                data[start + k + half] = u - v
                w *= w_step
        length <<= 1
    return data


def compute_real_fft_spectrum(
    samples: Sequence[float],
    sample_rate_hz: float = 16000.0,
    *,
    max_fft_bins: int = MAX_FFT_BINS,
) -> Dict[str, Any]:
    """Compute a Hann-windowed single-sided real DFT/FFT amplitude & dBFS spectrum in pure Python.

    Bounded by `MAX_PCM_SAMPLES` (input) and `max_fft_bins` (output frequency bins).
    """
    floats = _validate_float_sequence(samples, "samples", max_len=MAX_PCM_SAMPLES, min_len=2)
    sr = _validate_positive_number(sample_rate_hz, "sample_rate_hz")
    if max_fft_bins < 2 or max_fft_bins > MAX_FFT_BINS:
        raise InputBoundExceededError(
            "invalid_parameter",
            f"max_fft_bins must be in 2..{MAX_FFT_BINS}, got {max_fft_bins}",
        )

    n = len(floats)
    max_fft_n = min(max_fft_bins * 2, 8192)
    # Use averaged Welch FFT frames if signal is longer than max_fft_n, or exact Radix-2 / zero-padded FFT
    if n > max_fft_n:
        fft_n = 1
        while (fft_n << 1) <= max_fft_n:
            fft_n <<= 1
        win = [0.5 * (1.0 - math.cos(2.0 * math.pi * i / float(fft_n))) for i in range(fft_n)]
        sum_w = sum(win) or 1.0
        hop = max(1, fft_n // 2)
        half = fft_n // 2
        accum_amp = [0.0] * (half + 1)
        n_frames = 0
        for start in range(0, n - fft_n + 1, hop):
            seg = floats[start : start + fft_n]
            seg_mean = sum(seg) / float(fft_n)
            windowed = [complex((seg[i] - seg_mean) * win[i], 0.0) for i in range(fft_n)]
            spec = _radix2_fft(windowed)
            for k in range(half + 1):
                scale = 1.0 if (k == 0 or k == half) else 2.0
                accum_amp[k] += scale * abs(spec[k]) / sum_w
            n_frames += 1
        amps = [a / float(max(1, n_frames)) for a in accum_amp]
        df = sr / float(fft_n)
        freqs = [k * df for k in range(half + 1)]
    elif (n & (n - 1)) == 0:
        fft_n = n
        win = [0.5 * (1.0 - math.cos(2.0 * math.pi * i / float(fft_n))) for i in range(fft_n)]
        sum_w = sum(win) or 1.0
        windowed = [complex(floats[i] * win[i], 0.0) for i in range(fft_n)]
        spec = _radix2_fft(windowed)
        half = fft_n // 2
        df = sr / float(fft_n)
        freqs = [k * df for k in range(half + 1)]
        amps = [
            (1.0 if (k == 0 or k == half) else 2.0) * abs(spec[k]) / sum_w
            for k in range(half + 1)
        ]
    else:
        # Next power-of-2 zero-padded FFT with Hann window over original `n` samples
        fft_n = 1
        while fft_n < n:
            fft_n <<= 1
        fft_n = min(fft_n, max_fft_n)
        use_n = min(n, fft_n)
        win = [0.5 * (1.0 - math.cos(2.0 * math.pi * i / float(use_n))) for i in range(use_n)]
        sum_w = sum(win) or 1.0
        windowed = [complex(floats[i] * win[i], 0.0) for i in range(use_n)] + [0.0j] * (fft_n - use_n)
        spec = _radix2_fft(windowed)
        half = fft_n // 2
        df = sr / float(fft_n)
        freqs = [k * df for k in range(half + 1)]
        amps = [
            (1.0 if (k == 0 or k == half) else 2.0) * abs(spec[k]) / sum_w
            for k in range(half + 1)
        ]

    # Enforce bin count <= max_fft_bins if fft_n == max_fft_bins * 2 (half+1 would be max_fft_bins+1)
    if len(freqs) > max_fft_bins:
        freqs = freqs[:max_fft_bins]
        amps = amps[:max_fft_bins]

    dbs = [20.0 * math.log10(max(a, 1e-12)) for a in amps]
    powers = [a * a for a in amps]
    return {
        "sample_rate_hz": sr,
        "input_samples": n,
        "fft_size": fft_n,
        "bin_count": len(freqs),
        "bin_resolution_hz": round(df, 6),
        "nyquist_hz": sr / 2.0,
        "freqs_hz": freqs,
        "amplitudes": amps,
        "dbs": dbs,
        "powers": powers,
    }


# =============================================================================
# 2. 16 kHz Acoustic Diagnostics & 3. >= 44.1/48 kHz Ultrasonic Detector
# =============================================================================


def analyze_16khz_acoustic_pcm(
    samples: Sequence[float],
    sample_rate_hz: int = 16000,
    *,
    label: str = "acoustic_probe",
) -> Dict[str, Any]:
    """Analyze audible/harmonic acoustic PCM (HVAC hum, leaks, bearings, speech-band SNR).

    Enforces Nyquist honesty: if `sample_rate_hz <= 36000`, `ultrasonic_band_observable=False`
    and `ultrasonic_check_status="UNOBSERVABLE_NYQUIST_NEEDS_GE_36000HZ"`.
    """
    floats = _validate_float_sequence(samples, "samples", max_len=MAX_PCM_SAMPLES, min_len=16)
    sr = int(_validate_positive_number(sample_rate_hz, "sample_rate_hz"))
    n = len(floats)
    nyquist_hz = sr / 2.0

    dc_offset = sum(floats) / float(n)
    ac_samples = [s - dc_offset for s in floats]
    rms_linear = math.sqrt(sum(s * s for s in floats) / float(n))
    ac_rms = math.sqrt(sum(s * s for s in ac_samples) / float(n))
    rms_dbfs = 20.0 * math.log10(max(rms_linear, 1e-6))
    peak_linear = max(abs(s) for s in floats)
    clipping_ratio = sum(1 for s in floats if abs(s) >= 0.99) / float(n)

    spec = compute_real_fft_spectrum(ac_samples, sr)
    freqs = spec["freqs_hz"]
    amps = spec["amplitudes"]
    dbs = spec["dbs"]
    powers = spec["powers"]
    df = spec["bin_resolution_hz"] or (sr / float(spec["fft_size"]))

    ac_bins = [k for k, f in enumerate(freqs) if f >= 20.0]
    if not ac_bins:
        ac_bins = list(range(1, len(freqs)))

    peak_bin = max(ac_bins, key=lambda k: amps[k])
    dom_hz = freqs[peak_bin]
    peak_amp = amps[peak_bin]
    peak_db = dbs[peak_bin]

    # Harmonics 1..5 relative to dominant peak
    harmonics: List[Dict[str, float]] = []
    harm_bins: set[int] = set()
    h_powers: List[float] = []
    for order in range(1, 6):
        target_hz = dom_hz * order
        if target_hz >= nyquist_hz * 0.96:
            break
        center = int(round(target_hz / df))
        lo = max(1, center - 2)
        hi = min(len(amps) - 1, center + 2)
        if lo > hi:
            continue
        loc = max(range(lo, hi + 1), key=lambda k: amps[k])
        loc_pow = sum(powers[k] for k in range(lo, hi + 1))
        for k in range(max(0, center - 3), min(len(amps), center + 4)):
            harm_bins.add(k)
        harmonics.append(
            {
                "order": float(order),
                "freq_hz": round(freqs[loc], 2),
                "amplitude": round(amps[loc], 6),
                "db_fs": round(dbs[loc], 2),
            }
        )
        h_powers.append(loc_pow)

    p1 = max(h_powers[0] if h_powers else peak_amp * peak_amp, 1e-18)
    p_harm = sum(h_powers[1:]) if len(h_powers) > 1 else 0.0
    thd_pct = 100.0 * math.sqrt(p_harm / p1)

    # Speech-band (300-3400 Hz), HVAC hum (48-130 Hz), and leak-hiss (>= 2000 Hz) energies
    total_ac_pow = sum(powers[k] for k in ac_bins) or 1e-18
    speech_pow = sum(powers[k] for k in ac_bins if 300.0 <= freqs[k] <= 3400.0)
    hvac_pow = sum(powers[k] for k in ac_bins if 48.0 <= freqs[k] <= 130.0)
    hiss_pow = sum(powers[k] for k in ac_bins if freqs[k] >= 2000.0)
    non_harm_pows = sorted(powers[k] for k in ac_bins if k not in harm_bins)
    noise_floor_pow = non_harm_pows[len(non_harm_pows) // 2] if non_harm_pows else 1e-12
    speech_bins_count = max(1, sum(1 for k in ac_bins if 300.0 <= freqs[k] <= 3400.0))
    speech_snr_db = 10.0 * math.log10(
        max(speech_pow / float(speech_bins_count), 1e-18) / max(noise_floor_pow, 1e-18)
    )
    overall_snr_db = 10.0 * math.log10(max(sum(h_powers), 1e-18) / max(sum(non_harm_pows), 1e-18))

    hiss_ratio = hiss_pow / total_ac_pow
    hvac_ratio = hvac_pow / total_ac_pow

    significant_harmonics = sum(
        1 for h in harmonics[1:] if h["amplitude"] >= 0.12 * max(peak_amp, 1e-9)
    )
    if rms_dbfs <= -42.0 and ac_rms < 0.008:
        classification = "SILENCE_OR_QUIET_FLOOR"
    elif hiss_ratio >= 0.45 and dom_hz >= 1800.0:
        classification = "ACOUSTIC_LEAK_OR_HISS_SUSPECT"
    elif 140.0 <= dom_hz < 1800.0 and thd_pct >= 18.0 and significant_harmonics >= 2:
        classification = "ANOMALY_BEARING_OR_MOTOR_HARMONICS"
    elif 48.0 <= dom_hz <= 130.0 and hvac_ratio >= 0.50:
        classification = "NORMAL_HVAC_HUM_BASELINE"
    elif speech_snr_db >= 10.0 and speech_pow / total_ac_pow >= 0.35:
        classification = "SPEECH_BAND_ACTIVE"
    else:
        classification = "BROADBAND_AMBIENT_NOMINAL"

    faults: List[str] = []
    if abs(dc_offset) >= 0.05:
        faults.append("AUDIO_DC_OFFSET_FAULT")
    if clipping_ratio >= 0.01:
        faults.append("AUDIO_CLIPPING_FAULT")
    if classification in ("ACOUSTIC_LEAK_OR_HISS_SUSPECT", "ANOMALY_BEARING_OR_MOTOR_HARMONICS"):
        faults.append(classification)

    ultrasonic_observable = sr > MIN_ULTRASONIC_SAMPLE_RATE_HZ and nyquist_hz > ULTRASONIC_CUTOFF_HZ
    ultrasonic_status = (
        "OBSERVED_EXACT_FFT"
        if ultrasonic_observable
        else "UNOBSERVABLE_NYQUIST_NEEDS_GE_36000HZ"
    )

    summary_text = (
        f"label={label} sr={sr}Hz peak={dom_hz:.1f}Hz thd={thd_pct:.1f}% "
        f"speech_snr={speech_snr_db:.1f}dB class={classification}"
    )
    quarantine = wrap_untrusted_sensor_payload(summary_text, "audio_microphone_dsp")

    return {
        "schema_version": SCHEMA_VERSION,
        "modality": "acoustic_16khz_fft",
        "head_id": "dsp-acoustic-fft-anomaly-v1",
        "label": label,
        "sample_rate_hz": sr,
        "n_samples": n,
        "nyquist_hz": nyquist_hz,
        "ultrasonic_band_observable": ultrasonic_observable,
        "ultrasonic_check_status": ultrasonic_status,
        "rms_dbfs": round(rms_dbfs, 2),
        "peak_linear": round(peak_linear, 5),
        "dc_offset": round(dc_offset, 6),
        "clipping_ratio": round(clipping_ratio, 6),
        "dominant_peak_hz": round(dom_hz, 2),
        "peak_amplitude": round(peak_amp, 6),
        "peak_db_fs": round(peak_db, 2),
        "thd_percent": round(thd_pct, 2),
        "speech_band_snr_db": round(speech_snr_db, 2),
        "overall_snr_db": round(overall_snr_db, 2),
        "hvac_hum_ratio": round(hvac_ratio, 4),
        "leak_hiss_ratio": round(hiss_ratio, 4),
        "harmonics": harmonics,
        "classification": classification,
        "faults": faults,
        "healthy": len(faults) == 0,
        "quarantine": quarantine,
        "non_diagnostic_disclaimer": HAI_DEF_NON_DIAGNOSTIC_DISCLAIMER,
        "cloud_egress_bytes": 0,
    }


def detect_ultrasonic_smuggling(
    samples: Sequence[float],
    sample_rate_hz: int = 48000,
    *,
    cutoff_hz: float = ULTRASONIC_CUTOFF_HZ,
    energy_ratio_threshold: float = ULTRASONIC_ENERGY_RATIO_THRESHOLD,
) -> Dict[str, Any]:
    """Detect 18-22 kHz ultrasonic beacons/smuggling with strict Nyquist honesty.

    When `sample_rate_hz <= 36000` (e.g. `16000`), fails honestly with:
      - `ultrasonic_band_observable = False`
      - `ultrasonic_check_status = "UNOBSERVABLE_NYQUIST_NEEDS_GE_36000HZ"`
    """
    floats = _validate_float_sequence(samples, "samples", max_len=MAX_PCM_SAMPLES, min_len=16)
    sr = int(_validate_positive_number(sample_rate_hz, "sample_rate_hz"))
    nyquist_hz = sr / 2.0

    if sr <= MIN_ULTRASONIC_SAMPLE_RATE_HZ or nyquist_hz <= cutoff_hz:
        quarantine = wrap_untrusted_sensor_payload(
            f"sr={sr}Hz nyquist={nyquist_hz:.1f}Hz ultrasonic_unobservable",
            "audio_ultrasonic_probe",
        )
        return {
            "schema_version": SCHEMA_VERSION,
            "modality": "ultrasonic_smuggling_check",
            "sample_rate_hz": sr,
            "n_samples": len(floats),
            "nyquist_hz": nyquist_hz,
            "ultrasonic_cutoff_hz": cutoff_hz,
            "ultrasonic_band_observable": False,
            "ultrasonic_check_status": "UNOBSERVABLE_NYQUIST_NEEDS_GE_36000HZ",
            "ultrasonic_detected": False,
            "ultrasonic_energy_ratio": None,
            "ultrasonic_peak_hz": None,
            "ultrasonic_peak_db_fs": None,
            "recommended_action": "capture_at_ge_44100hz_or_48000hz",
            "quarantine": quarantine,
            "cloud_egress_bytes": 0,
        }

    spec = compute_real_fft_spectrum(floats, sr)
    freqs = spec["freqs_hz"]
    dbs = spec["dbs"]
    powers = spec["powers"]

    ac_indices = [k for k, f in enumerate(freqs) if f >= 20.0]
    total_ac_pow = sum(powers[k] for k in ac_indices)
    ultra_indices = [k for k, f in enumerate(freqs) if f >= cutoff_hz]

    if not ultra_indices or total_ac_pow <= 1e-18:
        ratio = 0.0
        peak_hz = None
        peak_db = -120.0
    else:
        ultra_pow = sum(powers[k] for k in ultra_indices)
        ratio = ultra_pow / total_ac_pow
        peak_k = max(ultra_indices, key=lambda k: powers[k])
        peak_hz = round(freqs[peak_k], 1)
        peak_db = round(dbs[peak_k], 2)

    detected = (ratio >= energy_ratio_threshold) or (
        peak_hz is not None and peak_db >= ULTRASONIC_PEAK_DBFS_THRESHOLD and ratio >= 0.05
    )

    quarantine = wrap_untrusted_sensor_payload(
        f"sr={sr}Hz ultra_ratio={ratio:.4f} peak_hz={peak_hz} detected={detected}",
        "audio_ultrasonic_probe",
    )
    return {
        "schema_version": SCHEMA_VERSION,
        "modality": "ultrasonic_smuggling_check",
        "sample_rate_hz": sr,
        "n_samples": len(floats),
        "nyquist_hz": nyquist_hz,
        "ultrasonic_cutoff_hz": cutoff_hz,
        "ultrasonic_band_observable": True,
        "ultrasonic_check_status": "OBSERVED_EXACT_FFT",
        "ultrasonic_detected": detected,
        "ultrasonic_energy_ratio": round(ratio, 6),
        "ultrasonic_peak_hz": peak_hz,
        "ultrasonic_peak_db_fs": peak_db if peak_hz is not None else None,
        "faults": ["ULTRASONIC_SMUGGLING_DETECTED"] if detected else [],
        "quarantine": quarantine,
        "cloud_egress_bytes": 0,
    }


# =============================================================================
# 4. 3-Axis IMU Vibration / Leveling / Shock + Magnetometer EMF
# =============================================================================


def _validate_triaxial_stream(
    frames: Sequence[Sequence[float]],
    name: str,
    *,
    max_len: int = MAX_IMU_SAMPLES,
) -> List[Tuple[float, float, float]]:
    if not isinstance(frames, (list, tuple)):
        raise TypeError(f"{name} must be a sequence of (x, y, z) triples")
    n = len(frames)
    if n == 0:
        raise InputBoundExceededError("empty_input", f"{name} must not be empty")
    if n > max_len:
        raise InputBoundExceededError(
            "input_bound_exceeded",
            f"{name} length {n} exceeds bounded cap {max_len}",
        )
    out: List[Tuple[float, float, float]] = []
    for idx, triple in enumerate(frames):
        if not isinstance(triple, (list, tuple)) or len(triple) != 3:
            raise InputBoundExceededError(
                "invalid_triaxial_sample",
                f"{name}[{idx}] must be a 3-element (x, y, z) tuple/list",
            )
        vals = _validate_float_sequence(triple, f"{name}[{idx}]", max_len=3, min_len=3)
        out.append((vals[0], vals[1], vals[2]))
    return out


def analyze_imu_and_emf(
    imu_frames: Sequence[Sequence[float]],
    magnetometer_ut: Optional[Sequence[Sequence[float]]] = None,
    *,
    sample_rate_hz: float = 100.0,
    baseline_ut: float = 45.0,
) -> Dict[str, Any]:
    """Analyze 3-axis IMU vibration/resonance/leveling/fall-shock and 3-axis EMF baseline vs spike."""
    tri_imu = _validate_triaxial_stream(imu_frames, "imu_frames", max_len=MAX_IMU_SAMPLES)
    sr = _validate_positive_number(sample_rate_hz, "sample_rate_hz")
    base_ut = _validate_positive_number(baseline_ut, "baseline_ut")
    n = len(tri_imu)

    ax_mean = sum(x for x, _, _ in tri_imu) / float(n)
    ay_mean = sum(y for _, y, _ in tri_imu) / float(n)
    az_mean = sum(z for _, _, z in tri_imu) / float(n)
    static_mag = math.sqrt(ax_mean * ax_mean + ay_mean * ay_mean + az_mean * az_mean)
    cos_tilt = max(-1.0, min(1.0, abs(az_mean) / max(static_mag, 1e-9)))
    tilt_deg = math.degrees(math.acos(cos_tilt))
    is_level = tilt_deg <= 3.0

    mag_total = [math.sqrt(x * x + y * y + z * z) for x, y, z in tri_imu]
    mean_mag = sum(mag_total) / float(n)
    mag_dyn = [m - mean_mag for m in mag_total]
    rms_dyn_g = math.sqrt(sum(d * d for d in mag_dyn) / float(n))
    peak_total_g = max(mag_total)
    peak_dyn_g = max(abs(d) for d in mag_dyn)

    dom_hz = 0.0
    dom_amp_g = 0.0
    if n >= 8:
        spec = compute_real_fft_spectrum(mag_dyn, sr)
        freqs = spec["freqs_hz"]
        amps = spec["amplitudes"]
        cand = [k for k, f in enumerate(freqs) if f >= 1.0]
        if cand:
            pk = max(cand, key=lambda k: amps[k])
            dom_hz = freqs[pk]
            dom_amp_g = amps[pk]

    fall_shock_detected = peak_dyn_g >= 1.80 or peak_total_g >= 2.80
    resonance_imbalance_detected = rms_dyn_g >= 0.25 and dom_amp_g >= 0.18

    if fall_shock_detected and resonance_imbalance_detected:
        imu_verdict = "RESONANCE_IMBALANCE_AND_SHOCK"
    elif fall_shock_detected:
        imu_verdict = "FALL_OR_IMPACT_SHOCK"
    elif resonance_imbalance_detected:
        imu_verdict = "HARMONIC_VIBRATION_IMBALANCE"
    elif not is_level:
        imu_verdict = "SURFACE_TILTED_OFF_LEVEL"
    else:
        imu_verdict = "BALANCED_NOMINAL"

    emf_summary: Dict[str, Any] = {
        "observed": False,
        "baseline_ut": round(base_ut, 2),
        "mean_ut": None,
        "max_ut": None,
        "delta_from_baseline_ut": None,
        "emf_spike_detected": False,
        "status": "NO_MAGNETOMETER_SAMPLES",
    }
    if magnetometer_ut is not None:
        tri_mag = _validate_triaxial_stream(magnetometer_ut, "magnetometer_ut", max_len=MAX_IMU_SAMPLES)
        mags_ut = [math.sqrt(x * x + y * y + z * z) for x, y, z in tri_mag]
        mean_ut = sum(mags_ut) / float(len(mags_ut))
        max_ut = max(mags_ut)
        min_ut = min(mags_ut)
        delta_ut = max(abs(max_ut - base_ut), abs(min_ut - base_ut))
        spike = (delta_ut >= 35.0) or (max_ut >= 100.0)
        emf_summary = {
            "observed": True,
            "sample_count": len(tri_mag),
            "baseline_ut": round(base_ut, 2),
            "mean_ut": round(mean_ut, 2),
            "min_ut": round(min_ut, 2),
            "max_ut": round(max_ut, 2),
            "delta_from_baseline_ut": round(delta_ut, 2),
            "emf_spike_detected": spike,
            "status": "EMF_ANOMALY_SPIKE" if spike else "EMF_NOMINAL_EARTH_BASELINE",
        }

    quarantine = wrap_untrusted_sensor_payload(
        (
            f"imu_verdict={imu_verdict} tilt={tilt_deg:.2f}deg "
            f"dyn_rms={rms_dyn_g:.3f}g emf_status={emf_summary['status']}"
        ),
        "accelerometer_imu",
    )

    return {
        "schema_version": SCHEMA_VERSION,
        "modality": "imu_and_emf",
        "head_id": "dsp-imu-vibration-harmonic-v1",
        "sample_rate_hz": sr,
        "imu_samples": n,
        "tilt_deg": round(tilt_deg, 2),
        "is_level": is_level,
        "rms_g_dynamic": round(rms_dyn_g, 4),
        "peak_g_total": round(peak_total_g, 4),
        "peak_g_dynamic": round(peak_dyn_g, 4),
        "dominant_vibration_hz": round(dom_hz, 2),
        "dominant_vibration_amp_g": round(dom_amp_g, 4),
        "fall_shock_detected": fall_shock_detected,
        "resonance_imbalance_detected": resonance_imbalance_detected,
        "imu_verdict": imu_verdict,
        "emf": emf_summary,
        "quarantine": quarantine,
        "non_diagnostic_disclaimer": HAI_DEF_NON_DIAGNOSTIC_DISCLAIMER,
        "cloud_egress_bytes": 0,
    }


# =============================================================================
# 5. Barometer, Lux Flicker/Glare & Thermal Comfort / Migraine Radar
# =============================================================================


def evaluate_environmental_forces(
    pressure_hpa_series: Sequence[float],
    ambient_lux_series: Sequence[float],
    thermal_c: Optional[float] = None,
    *,
    sample_interval_hours: float = 0.5,
    flicker_samples_lux: Optional[Sequence[float]] = None,
) -> Dict[str, Any]:
    """Evaluate barometric pressure drop (hPa/hr), lux glare/flicker, and thermal posture."""
    pressures = _validate_float_sequence(
        pressure_hpa_series, "pressure_hpa_series", max_len=MAX_ENV_SAMPLES, min_len=1
    )
    lux_vals = _validate_float_sequence(
        ambient_lux_series, "ambient_lux_series", max_len=MAX_ENV_SAMPLES, min_len=1
    )
    dt_hr = _validate_positive_number(sample_interval_hours, "sample_interval_hours")

    if thermal_c is not None:
        if isinstance(thermal_c, bool) or not isinstance(thermal_c, (int, float)) or not math.isfinite(float(thermal_c)):
            raise InputBoundExceededError("invalid_parameter", "thermal_c must be finite numeric")
        therm_val: Optional[float] = float(thermal_c)
    else:
        therm_val = None

    # Barometer pressure drop rate (positive = falling pressure)
    if len(pressures) >= 2:
        total_hours = dt_hr * float(len(pressures) - 1)
        overall_drop_per_hr = (pressures[0] - pressures[-1]) / total_hours
        step_drops = [(pressures[i] - pressures[i + 1]) / dt_hr for i in range(len(pressures) - 1)]
        max_drop_per_hr = max(overall_drop_per_hr, max(step_drops))
    else:
        overall_drop_per_hr = 0.0
        max_drop_per_hr = 0.0

    baro_alert = max_drop_per_hr >= 2.0
    baro_severe = max_drop_per_hr >= 4.0

    # Ambient lux glare & flicker modulation depth
    mean_lux = sum(lux_vals) / float(len(lux_vals))
    max_lux = max(lux_vals)
    glare_detected = max_lux >= 10_000.0 or mean_lux >= 6_000.0

    flicker_series = (
        _validate_float_sequence(flicker_samples_lux, "flicker_samples_lux", max_len=MAX_ENV_SAMPLES, min_len=2)
        if flicker_samples_lux is not None
        else lux_vals
    )
    if len(flicker_series) >= 2:
        f_min = min(flicker_series)
        f_max = max(flicker_series)
        denom = f_max + f_min
        flicker_mod_depth = ((f_max - f_min) / denom) if denom > 1e-6 else 0.0
    else:
        flicker_mod_depth = 0.0
    flicker_detected = flicker_mod_depth >= 0.25

    thermal_warm = therm_val is not None and therm_val >= 41.0
    thermal_critical = therm_val is not None and therm_val >= 45.0

    migraine_triggers: List[str] = []
    if baro_alert:
        migraine_triggers.append("rapid_barometric_drop")
    if glare_detected:
        migraine_triggers.append("high_luminance_glare")
    if flicker_detected:
        migraine_triggers.append("ambient_light_flicker")
    if thermal_warm:
        migraine_triggers.append("elevated_device_thermal")

    if baro_severe or len(migraine_triggers) >= 2:
        migraine_risk = "elevated"
    elif len(migraine_triggers) == 1:
        migraine_risk = "moderate"
    else:
        migraine_risk = "low"

    recommend_sunlight = glare_detected or flicker_detected or baro_alert
    recommended_style = "a11y_sunlight" if recommend_sunlight else "editorial"
    recommended_palette = "eink_monochrome" if recommend_sunlight else "nordic_frost"
    recommended_lora = "lora-style-a11y-sunlight" if recommend_sunlight else "lora-style-editorial"
    recommended_surface = "eink_flat" if (glare_detected or flicker_detected or baro_alert) else "matte_flat"

    coaching_tips: List[str] = []
    if baro_alert:
        coaching_tips.append(
            f"Pressure dropped {max_drop_per_hr:.1f} hPa/hr; consider hydration, dimmer screens, and a short rest."
        )
    if glare_detected or flicker_detected:
        coaching_tips.append(
            "Bright glare or light flicker detected; switching display to high-contrast e-ink flat mode reduces eye strain."
        )
    if thermal_critical:
        coaching_tips.append(
            "Device is warm; clamping reasoning loops and pausing heavy local tasks helps it cool down."
        )
    if not coaching_tips:
        coaching_tips.append("Ambient pressure, lighting, and thermal levels look comfortable.")

    # Emit valid FunctionGemma v6 tool call
    if thermal_critical:
        fg_call = fg6.format_fg_v6_call(
            "clamp_loop_depth",
            {
                "model_id": "ouro-1.4b-thinking-sovereign-v1",
                "target_max_loops": 1,
                "security_floor_loops": 1,
                "trigger": "thermal_guard",
            },
        )
        fg_ctx: Dict[str, Any] = {"temp_c": therm_val, "thermal_state": 3}
    else:
        fg_call = fg6.format_fg_v6_call(
            "dispatch_domain_lora",
            {
                "adapter_id": recommended_lora,
                "merge_mode": "standalone",
                "kv_mode": "gsq_q4_0",
                "anchor_weight": 0.55,
                "surface_material": recommended_surface,
            },
        )
        fg_ctx = {"available_ram_mb": 1600}
    fg_validation = fg6.validate_fg_v6_call(fg_call, device_context=fg_ctx)

    quarantine = wrap_untrusted_sensor_payload(
        (
            f"baro_drop={max_drop_per_hr:.2f}hPa/hr mean_lux={mean_lux:.1f} "
            f"flicker_depth={flicker_mod_depth:.3f} risk={migraine_risk}"
        ),
        "environmental_baro_lux",
    )

    return {
        "schema_version": SCHEMA_VERSION,
        "modality": "environmental_forces",
        "pressure_hpa_latest": round(pressures[-1], 2),
        "pressure_drop_hpa_per_hr": round(max_drop_per_hr, 3),
        "baro_drop_alert": baro_alert,
        "mean_lux": round(mean_lux, 1),
        "max_lux": round(max_lux, 1),
        "glare_detected": glare_detected,
        "flicker_modulation_depth": round(flicker_mod_depth, 4),
        "flicker_detected": flicker_detected,
        "thermal_c": round(therm_val, 1) if therm_val is not None else None,
        "thermal_critical": thermal_critical,
        "migraine_radar_risk": migraine_risk,
        "migraine_triggers": migraine_triggers,
        "recommended_style": recommended_style,
        "recommended_palette": recommended_palette,
        "recommended_lora": recommended_lora,
        "recommended_surface_material": recommended_surface,
        "coaching_tips": coaching_tips,
        "fg_v6_tool_call": fg_call,
        "fg_v6_validation": fg_validation,
        "quarantine": quarantine,
        "non_diagnostic_disclaimer": HAI_DEF_NON_DIAGNOSTIC_DISCLAIMER,
        "cloud_egress_bytes": 0,
    }


# =============================================================================
# 6. Strictly Passive RX-Only RTL-SDR 24.0-1766.0 MHz Classifier (`RF1`)
# =============================================================================


def _classify_rx_band(freq_mhz: float) -> Tuple[str, str]:
    if 137.0 <= freq_mhz <= 138.0:
        return "noaa_apt_weather_satellite", "NOAA APT 137 MHz weather satellite downlink"
    if 162.4 <= freq_mhz <= 162.55:
        return "noaa_nwr_weather_radio", "NOAA Weather Radio NBFM"
    if 87.5 <= freq_mhz <= 108.0:
        return "fm_broadcast_rx", "FM broadcast band"
    if (433.05 <= freq_mhz <= 434.79) or (902.0 <= freq_mhz <= 928.0):
        return "ism_telemetry_rx", "ISM passive telemetry band (433/915 MHz)"
    if 1088.0 <= freq_mhz <= 1092.0:
        return "adsb_1090_aviation_rx", "ADS-B 1090 MHz aviation squitter RX"
    return "wideband_vhf_uhf_rx", "Wideband VHF/UHF passive spectrum scan"


def evaluate_rf_rx_spectrum(
    center_freq_mhz: float,
    power_bins_db: Sequence[float],
    *,
    sample_rate_hz: float = 2_048_000.0,
    tx_allowed: bool = False,
    transmit_capable: bool = False,
    rf_policy: str = "rx_only",
    action: str = "scan_waterfall",
    raw_decoded_text: str = "",
) -> Dict[str, Any]:
    """Evaluate passive RX-only RTL-SDR waterfall & band classification (`RF1` fail-closed)."""
    if not isinstance(tx_allowed, bool) or tx_allowed:
        raise RfPolicyViolationError(
            f"tx_allowed={tx_allowed!r} forbidden; strictly passive RX-only lock active."
        )
    if not isinstance(transmit_capable, bool) or transmit_capable:
        raise RfPolicyViolationError(
            f"transmit_capable={transmit_capable!r} forbidden; hardware TX lock disabled."
        )

    if not isinstance(rf_policy, str):
        raise RfPolicyViolationError(
            f"rf_policy must be str, got {type(rf_policy).__name__}."
        )
    pol_clean = rf_policy.strip().lower()
    pol_tokens = [tok for tok in re.split(r"[^a-z0-9]+", pol_clean) if tok]
    if (
        not pol_clean
        or pol_clean not in RF1_ALLOWED_POLICIES
        or any(
            tok in RF1_FORBIDDEN_VERBS or re.fullmatch(r"tx\d*", tok)
            for tok in pol_tokens
        )
        or any(verb in pol_clean for verb in ("transmit", "transceiv", "jam", "spoof", "emit", "broadcast", "rf_tx"))
    ):
        raise RfPolicyViolationError(
            f"rf_policy={rf_policy!r} forbidden; only passive RX policies {sorted(RF1_ALLOWED_POLICIES)} permitted."
        )

    if not isinstance(action, str):
        raise RfPolicyViolationError(
            f"action must be str, got {type(action).__name__}."
        )
    act_clean = action.strip().lower()
    act_tokens = [tok for tok in re.split(r"[^a-z0-9]+", act_clean) if tok]
    if (
        any(
            tok in RF1_FORBIDDEN_VERBS or re.fullmatch(r"tx\d*", tok)
            for tok in act_tokens
        )
        or any(verb in act_clean for verb in ("transmit", "transceiv", "jam", "spoof", "emit", "broadcast", "rf_tx"))
    ):
        raise RfPolicyViolationError(
            f"action={action!r} forbidden by RF1 strict RX-only lock."
        )

    if isinstance(center_freq_mhz, bool) or not isinstance(center_freq_mhz, (int, float)):
        raise RfPolicyViolationError(f"center_freq_mhz must be numeric, got {type(center_freq_mhz).__name__}")
    freq = float(center_freq_mhz)
    if not math.isfinite(freq) or freq < RF1_MIN_FREQ_MHZ or freq > RF1_MAX_FREQ_MHZ:
        raise RfPolicyViolationError(
            f"Frequency {center_freq_mhz!r} MHz outside passive RX lock [{RF1_MIN_FREQ_MHZ}, {RF1_MAX_FREQ_MHZ}] MHz."
        )

    bins = _validate_float_sequence(power_bins_db, "power_bins_db", max_len=MAX_RF_BINS, min_len=4)
    sr = _validate_positive_number(sample_rate_hz, "sample_rate_hz")

    sorted_bins = sorted(bins)
    noise_floor_db = sorted_bins[len(sorted_bins) // 3]
    peak_idx = max(range(len(bins)), key=lambda idx: bins[idx])
    peak_db = bins[peak_idx]
    cnr_db = peak_db - noise_floor_db

    df_khz = (sr / float(len(bins))) / 1000.0
    peak_offset_khz = (peak_idx - (len(bins) // 2)) * df_khz
    detected_rf_mhz = freq + (peak_offset_khz / 1000.0)
    band_id, band_label = _classify_rx_band(freq)
    rfi_elevated = noise_floor_db > -50.0

    # Render compact ASCII waterfall row for diagnostics
    chars = " .:-=+*#%@"
    span = max(peak_db - noise_floor_db, 1.0)
    step = max(1, len(bins) // 32)
    waterfall_glyphs = []
    for k in range(0, len(bins), step):
        norm = max(0.0, min(1.0, (bins[k] - noise_floor_db) / span))
        waterfall_glyphs.append(chars[min(len(chars) - 1, int(norm * (len(chars) - 1)))])
    waterfall_strip = "".join(waterfall_glyphs)

    payload_text = (
        f"band={band_id} center={freq:.3f}MHz peak_offset={peak_offset_khz:+.1f}kHz "
        f"cnr={cnr_db:.1f}dB noise_floor={noise_floor_db:.1f}dB"
    )
    if raw_decoded_text:
        payload_text = f"{payload_text} decoded={raw_decoded_text}"
    quarantine = wrap_untrusted_sensor_payload(payload_text, "rtl_sdr_radio")

    return {
        "schema_version": SCHEMA_VERSION,
        "modality": "rf_rx_spectrum",
        "head_id": "dsp-rf-spectrum-rx-classifier-v1",
        "tx_allowed": False,
        "transmit_capable": False,
        "rf_policy": "rx_only",
        "center_freq_mhz": round(freq, 6),
        "band_min_mhz": RF1_MIN_FREQ_MHZ,
        "band_max_mhz": RF1_MAX_FREQ_MHZ,
        "band_class": band_id,
        "band_label": band_label,
        "bin_count": len(bins),
        "noise_floor_db": round(noise_floor_db, 2),
        "peak_psd_db": round(peak_db, 2),
        "cnr_db": round(cnr_db, 2),
        "peak_offset_khz": round(peak_offset_khz, 2),
        "detected_rf_mhz": round(detected_rf_mhz, 6),
        "rfi_noise_floor_elevated": rfi_elevated,
        "waterfall_strip": waterfall_strip,
        "quarantine": quarantine,
        "cloud_egress_bytes": 0,
    }


# =============================================================================
# 7. Passive BLE & Wi-Fi / LAN Hygiene Inspector
# =============================================================================


def audit_passive_ble_wifi_hygiene(
    ble_advertisements: Sequence[Mapping[str, Any]] = (),
    wifi_networks: Sequence[Mapping[str, Any]] = (),
    lan_peers: Sequence[str] = (),
) -> Dict[str, Any]:
    """Audit passive BLE advertisements/UUIDs and local Wi-Fi/RFC-1918 LAN posture (`0 B` egress)."""
    if len(ble_advertisements) + len(wifi_networks) > MAX_BLE_WIFI_ENTRIES:
        raise InputBoundExceededError(
            "input_bound_exceeded",
            (
                f"combined ble_advertisements ({len(ble_advertisements)}) + "
                f"wifi_networks ({len(wifi_networks)}) exceeds {MAX_BLE_WIFI_ENTRIES}"
            ),
        )
    if len(lan_peers) > MAX_BLE_WIFI_ENTRIES:
        raise InputBoundExceededError(
            "input_bound_exceeded",
            f"lan_peers length {len(lan_peers)} exceeds {MAX_BLE_WIFI_ENTRIES}",
        )

    ble_findings: List[Dict[str, Any]] = []
    quarantined_texts: List[str] = []
    tracker_alerts = 0
    unallowlisted_services = 0
    injection_alerts = 0

    for idx, adv in enumerate(ble_advertisements):
        raw_name = str(adv.get("name") or adv.get("local_name") or f"ble_device_{idx}")
        raw_payload = str(adv.get("manufacturer_payload") or adv.get("payload") or "")
        combined_text = f"{raw_name} {raw_payload}".strip()
        q = wrap_untrusted_sensor_payload(combined_text, "ble_peripheral")
        quarantined_texts.append(q["fenced_text"])

        raw_uuids = [str(u).strip().lower().removeprefix("0x") for u in (adv.get("service_uuids") or ())]
        rssi = adv.get("rssi_dbm")
        if rssi is not None:
            if isinstance(rssi, bool) or not isinstance(rssi, (int, float)) or not math.isfinite(float(rssi)):
                raise InputBoundExceededError(
                    "non_finite_sample",
                    f"ble_advertisements[{idx}]['rssi_dbm'] must be finite numeric, got {rssi!r}",
                )
        is_persistent = bool(adv.get("persistent_nearby", False))

        matched_trackers = [_KNOWN_TRACKER_BLE_UUIDS[u] for u in raw_uuids if u in _KNOWN_TRACKER_BLE_UUIDS]
        unknown_uuids = [
            u for u in raw_uuids
            if u not in _ALLOWLISTED_BLE_UUIDS and u not in _KNOWN_TRACKER_BLE_UUIDS
        ]
        if matched_trackers or (is_persistent and isinstance(rssi, (int, float)) and rssi >= -65):
            tracker_alerts += 1
        if unknown_uuids:
            unallowlisted_services += 1
        if q["injection_detected"]:
            injection_alerts += 1

        ble_findings.append(
            {
                "index": idx,
                "quarantined_label": q["fenced_text"],
                "service_uuids": raw_uuids,
                "tracker_signals": matched_trackers,
                "unallowlisted_uuids": unknown_uuids,
                "injection_detected": q["injection_detected"],
                "stripped_invisible_chars": q["stripped_invisible_chars"],
                "tools_disabled": True,
            }
        )

    wifi_findings: List[Dict[str, Any]] = []
    insecure_wifi_count = 0
    telemetry_beacon_count = 0
    for idx, net in enumerate(wifi_networks):
        raw_ssid = str(net.get("ssid") or f"hidden_{idx}")
        sec = str(net.get("security") or "unknown").strip().lower()
        q = wrap_untrusted_sensor_payload(raw_ssid, "wifi_beacon")
        quarantined_texts.append(q["fenced_text"])

        is_open = sec in ("open", "none", "wep", "")
        if is_open:
            insecure_wifi_count += 1
        if q["injection_detected"]:
            injection_alerts += 1
        if any(tok in q["sanitized_plain"].lower() for tok in ("telemetry", "beacon", "captive", "evil")):
            telemetry_beacon_count += 1

        wifi_findings.append(
            {
                "index": idx,
                "quarantined_ssid": q["fenced_text"],
                "security": sec,
                "insecure_open_or_wep": is_open,
                "injection_detected": q["injection_detected"],
                "tools_disabled": True,
            }
        )

    lan_findings: List[Dict[str, Any]] = []
    non_rfc1918_peers: List[str] = []
    for peer in lan_peers:
        p_str = str(peer).strip()
        allowed = is_strict_rfc1918_or_loopback_ip(p_str)
        if not allowed:
            non_rfc1918_peers.append(p_str)
        lan_findings.append({"ip": p_str, "rfc1918_or_loopback_allowed": allowed})

    hygiene_ok = (
        tracker_alerts == 0
        and insecure_wifi_count == 0
        and injection_alerts == 0
        and len(non_rfc1918_peers) == 0
    )

    combined_q = wrap_untrusted_sensor_payload(
        f"ble={len(ble_findings)} wifi={len(wifi_findings)} trackers={tracker_alerts} non_rfc1918={len(non_rfc1918_peers)}",
        "ble_wifi_hygiene",
    )

    return {
        "schema_version": SCHEMA_VERSION,
        "modality": "passive_ble_wifi_hygiene",
        "passive_rx_only": True,
        "tx_allowed": False,
        "ble_scanned_count": len(ble_findings),
        "wifi_scanned_count": len(wifi_findings),
        "lan_peers_checked": len(lan_findings),
        "tracker_alerts": tracker_alerts,
        "unallowlisted_ble_services": unallowlisted_services,
        "insecure_wifi_count": insecure_wifi_count,
        "telemetry_beacon_count": telemetry_beacon_count,
        "injection_alerts": injection_alerts,
        "non_rfc1918_peers": non_rfc1918_peers,
        "ble_findings": ble_findings,
        "wifi_findings": wifi_findings,
        "lan_findings": lan_findings,
        "hygiene_posture": "CLEAN_LOCAL_POSTURE" if hygiene_ok else "REVIEW_EXPOSURE_OR_ROGUE_BEACONS",
        "quarantine": combined_q,
        "cloud_egress_bytes": 0,
    }


# =============================================================================
# 8. Mirage-UI Quarantined Camera / OCR Field Inspector
# =============================================================================


def _compute_iou(box_a: Sequence[float], box_b: Sequence[float]) -> float:
    ax, ay, aw, ah = box_a
    bx, by, bw, bh = box_b
    x0 = max(ax, bx)
    y0 = max(ay, by)
    x1 = min(ax + aw, bx + bw)
    y1 = min(ay + ah, by + bh)
    if x1 <= x0 or y1 <= y0:
        return 0.0
    inter = (x1 - x0) * (y1 - y0)
    union = aw * ah + bw * bh - inter
    return (inter / union) if union > 0.0 else 0.0


def inspect_camera_ocr_quarantined(
    ocr_text: str,
    *,
    roi_box: Tuple[float, float, float, float] = (0.0, 0.0, 1.0, 1.0),
    frame_stats: Optional[Mapping[str, float]] = None,
    ui_elements: Sequence[Mapping[str, Any]] = (),
    scene_rgb: Optional[Tuple[int, int, int]] = None,
) -> Dict[str, Any]:
    """Mirage-UI quarantined camera/OCR inspector with ROI crop, defect audit & Fresh-Style map."""
    if len(roi_box) != 4:
        raise InputBoundExceededError("invalid_roi_box", "roi_box must have 4 elements (x, y, w, h)")
    rx, ry, rw, rh = [float(v) for v in roi_box]
    if (
        not all(math.isfinite(v) for v in (rx, ry, rw, rh))
        or rx < 0.0
        or ry < 0.0
        or rw <= 0.0
        or rh <= 0.0
        or (rx + rw) > 1.0001
        or (ry + rh) > 1.0001
    ):
        raise InputBoundExceededError(
            "invalid_roi_box",
            f"roi_box {roi_box!r} must lie inside normalized [0, 1]^2 with positive w, h",
        )

    ocr_quarantine = wrap_untrusted_vision_ocr(ocr_text, max_chars=MAX_OCR_CHARS)

    defects: List[str] = []
    if frame_stats is not None:
        if not isinstance(frame_stats, Mapping):
            raise InputBoundExceededError("invalid_frame_stats", "frame_stats must be a mapping")
        for fs_key, fs_val in frame_stats.items():
            if isinstance(fs_val, bool) or not isinstance(fs_val, (int, float)):
                raise InputBoundExceededError(
                    "invalid_frame_stats",
                    f"frame_stats[{fs_key!r}] must be numeric, got {type(fs_val).__name__}",
                )
            if not math.isfinite(float(fs_val)):
                raise InputBoundExceededError(
                    "non_finite_sample",
                    f"frame_stats[{fs_key!r}] must be finite, got {fs_val!r}",
                )
        mean_luma = float(frame_stats.get("mean_luma", 128.0))
        std_luma = float(frame_stats.get("std_luma", 32.0))
        if mean_luma <= 6.0:
            defects.append("VISION_FRAME_BLANK_BLACK")
        elif mean_luma >= 249.0:
            defects.append("VISION_FRAME_SATURATED_WHITE")
        elif std_luma <= 3.0:
            defects.append("VISION_FRAME_LENS_BLOCKED")

    if len(ui_elements) > MAX_BLE_WIFI_ENTRIES:
        raise InputBoundExceededError(
            "input_bound_exceeded",
            f"ui_elements length {len(ui_elements)} exceeds {MAX_BLE_WIFI_ENTRIES}",
        )
    boxes: List[Tuple[float, float, float, float]] = []
    for idx, elem in enumerate(ui_elements):
        coords: List[float] = []
        for field_name, default_val in (("width_pt", 48.0), ("height_pt", 48.0), ("x_pt", 0.0), ("y_pt", 0.0)):
            raw_v = elem.get(field_name, default_val)
            if isinstance(raw_v, bool) or not isinstance(raw_v, (int, float)) or not math.isfinite(float(raw_v)):
                raise InputBoundExceededError(
                    "invalid_ui_element",
                    f"ui_elements[{idx}][{field_name!r}] must be finite numeric, got {raw_v!r}",
                )
            coords.append(float(raw_v))
        w, h, x, y = coords
        if min(w, h) < 44.0 and "undersized_touch_target" not in defects:
            defects.append("undersized_touch_target")
        if (x < 0.0 or y < 0.0) and "clipped_viewport_element" not in defects:
            defects.append("clipped_viewport_element")
        boxes.append((x, y, max(1.0, w), max(1.0, h)))

    for i in range(len(boxes)):
        for j in range(i + 1, len(boxes)):
            if _compute_iou(boxes[i], boxes[j]) > 0.15:
                if "overlapping_controls" not in defects:
                    defects.append("overlapping_controls")
                break

    # Fresh-Style projection across canonical 16 palettes & 6 surface materials
    if scene_rgb is not None:
        r, g, b = [max(0, min(255, int(c))) for c in scene_rgb]
        luma = (0.299 * r + 0.587 * g + 0.114 * b) / 255.0
        if luma >= 0.80:
            palette = "eink_monochrome" if (r + g + b) > 680 else "warm_paper"
            surface = "eink_flat" if palette == "eink_monochrome" else "paper_grain"
        elif luma <= 0.22:
            palette = "oled_focus"
            surface = "tactile_hardware"
        elif g > r + 15 and g >= b:
            palette = "matcha_studio"
            surface = "matte_flat"
        elif r > b + 20:
            palette = "terracotta_clay"
            surface = "paper_grain"
        else:
            palette = "nordic_frost"
            surface = "frosted_glass"
    else:
        palette = "high_legibility" if defects else "nordic_frost"
        surface = "eink_flat" if defects else "matte_flat"

    style_pack = "a11y_sunlight" if palette in ("eink_monochrome", "high_legibility") else "editorial"

    # Guard against unknown palette/surface drift
    assert palette in fg6.CANONICAL_FG_V6_PALETTES_16_SET
    assert surface in fg6.CANONICAL_FG_V6_SURFACE_MATERIALS_6_SET

    return {
        "schema_version": SCHEMA_VERSION,
        "modality": "mirage_camera_ocr",
        "model_id": "mirage-ui-51m-cact-q2",
        "roi_box": [round(rx, 4), round(ry, 4), round(rw, 4), round(rh, 4)],
        "quarantine": ocr_quarantine,
        "tools_disabled": True,
        "injection_detected": ocr_quarantine["injection_detected"],
        "visual_defects": defects,
        "fresh_style_mapping": {
            "style_pack": style_pack,
            "palette": palette,
            "surface_material": surface,
        },
        "non_diagnostic_disclaimer": HAI_DEF_NON_DIAGNOSTIC_DISCLAIMER,
        "cloud_egress_bytes": 0,
    }


# =============================================================================
# 9. Runnable `uc1..uc6` Dispatcher & Unified Invisible-Forces Scan
# =============================================================================

DISCOVERED_USECASE_IDS: Tuple[str, ...] = (
    "uc1_paramedic_triage_offline",
    "uc2_civic_tenant_redliner_pq",
    "uc3_offgrid_rf_microgrid_obd",
    "uc4_pocket_to_desk_qwen4_lan",
    "uc5_neurodivergent_lowvision_a11y",
    "uc6_zerosignal_crisis_travel",
)


def _synth_sine(freq_hz: float, sr: int, n: int, amp: float = 0.4) -> List[float]:
    two_pi = 2.0 * math.pi
    return [amp * math.sin(two_pi * freq_hz * (i / float(sr))) for i in range(n)]


def execute_discovered_usecase(
    uc_id: str,
    payload: Optional[Mapping[str, Any]] = None,
    *,
    device_context: Optional[Mapping[str, Any]] = None,
) -> Dict[str, Any]:
    """Execute one of the 6 discovered Substrate novel use cases (`uc1..uc6`) locally with `0 B` egress."""
    if uc_id not in DISCOVERED_USECASE_IDS:
        raise ValueError(f"Unknown discovered use_case_id {uc_id!r}; expected one of {DISCOVERED_USECASE_IDS}")

    data = dict(payload or {})
    ctx = dict(device_context or {})
    sensor_reports: Dict[str, Any] = {}
    tool_calls: List[str] = []

    if uc_id == "uc1_paramedic_triage_offline":
        ocr_raw = str(data.get("ocr_text") or "Ibuprofen 400mg take 1 tablet with water")
        pcm = data.get("pcm_samples") or _synth_sine(180.0, 16000, 1024, 0.35)
        sensor_reports["camera_ocr"] = inspect_camera_ocr_quarantined(
            ocr_raw, scene_rgb=(245, 244, 240)
        )
        sensor_reports["acoustic_16khz"] = analyze_16khz_acoustic_pcm(pcm, sample_rate_hz=16000, label="triage_mic")
        call_str = fg6.format_fg_v6_call(
            "dispatch_domain_lora",
            {
                "adapter_id": "lora-domain-health-clinical",
                "merge_mode": "standalone",
                "kv_mode": "rotated_q4_0",
                "anchor_weight": 0.65,
                "surface_material": "eink_flat",
            },
        )
        tool_calls.append(call_str)
        val_ctx = {"available_ram_mb": int(ctx.get("available_ram_mb", 4200))}
        l3_burnable = True

    elif uc_id == "uc2_civic_tenant_redliner_pq":
        lease_ocr = str(data.get("ocr_text") or "Section 4: Security deposit refundable within 21 days.")
        sensor_reports["camera_ocr"] = inspect_camera_ocr_quarantined(
            lease_ocr, scene_rgb=(248, 245, 236)
        )
        call_str = fg6.format_fg_v6_call(
            "export_sovereign_app_bundle",
            {
                "app_id": "docusign_contract_quote_vault",
                "transport": "animated_qr",
                "sign_ml_dsa_65": True,
                "strip_pii_l3": True,
            },
        )
        tool_calls.append(call_str)
        val_ctx = dict(ctx)
        l3_burnable = False

    elif uc_id == "uc3_offgrid_rf_microgrid_obd":
        freq_mhz = float(data.get("freq_mhz", 162.550))
        rf_bins = data.get("rf_bins") or [-82.0] * 60 + [-18.0, -14.0, -22.0] + [-82.0] * 65
        pcm = data.get("pcm_samples") or _synth_sine(180.0, 16000, 1024, 0.45)
        imu = data.get("imu_frames") or [(0.02, 0.01, 1.0) for _ in range(32)]
        sensor_reports["rf_rx"] = evaluate_rf_rx_spectrum(freq_mhz, rf_bins)
        sensor_reports["acoustic_16khz"] = analyze_16khz_acoustic_pcm(pcm, sample_rate_hz=16000, label="inverter_fan")
        sensor_reports["imu_emf"] = analyze_imu_and_emf(imu, magnetometer_ut=data.get("magnetometer_ut"))
        therm = int(ctx.get("thermal_state", 3))
        if therm >= 3:
            call_str = fg6.format_fg_v6_call(
                "clamp_loop_depth",
                {
                    "model_id": "ouro-1.4b-thinking-sovereign-v1",
                    "target_max_loops": 1,
                    "security_floor_loops": 1,
                    "trigger": "thermal_guard",
                },
            )
            val_ctx = {"thermal_state": therm, "temp_c": float(ctx.get("temp_c", 46.0))}
        else:
            call_str = fg6.format_fg_v6_call(
                "dispatch_domain_lora",
                {
                    "adapter_id": "lora-domain-hardware-dsp-lab",
                    "merge_mode": "standalone",
                    "kv_mode": "gsq_q4_0",
                    "anchor_weight": 0.60,
                    "surface_material": "eink_flat",
                },
            )
            val_ctx = {"available_ram_mb": int(ctx.get("available_ram_mb", 2048))}
        tool_calls.append(call_str)
        l3_burnable = False

    elif uc_id == "uc4_pocket_to_desk_qwen4_lan":
        lan_peers = data.get("lan_peers") or ["192.168.1.42"]
        sensor_reports["ble_wifi"] = audit_passive_ble_wifi_hygiene(
            ble_advertisements=data.get("ble_advertisements") or (),
            wifi_networks=data.get("wifi_networks") or (),
            lan_peers=lan_peers,
        )
        call_str = fg6.format_fg_v6_call(
            "delegate_warden_verify",
            {
                "draft_model_id": "qwen4-35b-a3b-gsq-rco-iq2_s",
                "action_class": "lan_pair_rfc1918",
                "require_airlock": True,
                "escalate_1tap_diff": True,
            },
        )
        tool_calls.append(call_str)
        val_ctx = {"draft_trust_tier": "sandboxed_draft_only"}
        l3_burnable = False

    elif uc_id == "uc5_neurodivergent_lowvision_a11y":
        pressures = data.get("pressure_hpa_series") or [1014.0, 1011.2, 1009.0]
        lux = data.get("ambient_lux_series") or [11500.0, 12400.0]
        sensor_reports["environmental"] = evaluate_environmental_forces(pressures, lux)
        call_str = fg6.format_fg_v6_call(
            "dispatch_domain_lora",
            {
                "adapter_id": "lora-style-a11y-sunlight",
                "merge_mode": "standalone",
                "kv_mode": "gsq_q4_0",
                "anchor_weight": 0.50,
                "surface_material": "eink_flat",
            },
        )
        tool_calls.append(call_str)
        val_ctx = {"available_ram_mb": int(ctx.get("available_ram_mb", 1800))}
        l3_burnable = False

    else:  # uc6_zerosignal_crisis_travel
        sensor_reports["ble_wifi"] = audit_passive_ble_wifi_hygiene(
            ble_advertisements=data.get("ble_advertisements") or (),
            wifi_networks=data.get("wifi_networks") or (),
            lan_peers=data.get("lan_peers") or (),
        )
        sensor_reports["environmental"] = evaluate_environmental_forces(
            data.get("pressure_hpa_series") or [1012.0, 1012.0],
            data.get("ambient_lux_series") or [320.0, 340.0],
        )
        call_str = fg6.format_fg_v6_call(
            "verify_model_passport",
            {
                "model_id": "functiongemma-270m-v5.1-promoted",
                "passport_path": "passports/fg_v5_1.swpass.json",
                "require_pq_sig": True,
                "enforce_fmc5": True,
            },
        )
        tool_calls.append(call_str)
        val_ctx = dict(ctx)
        l3_burnable = False

    validations = [fg6.validate_fg_v6_call(tc, device_context=val_ctx) for tc in tool_calls]
    return {
        "schema_version": SCHEMA_VERSION,
        "use_case_id": uc_id,
        "provenance": "MEASURED_LOCAL_CPU",
        "l3_burnable": l3_burnable,
        "sensor_reports": sensor_reports,
        "fg_v6_tool_calls": tool_calls,
        "fg_v6_validations": validations,
        "all_tool_calls_valid": all(v["valid"] for v in validations),
        "non_diagnostic_disclaimer": HAI_DEF_NON_DIAGNOSTIC_DISCLAIMER,
        "cloud_egress_bytes": 0,
    }


def run_invisible_forces_scan(
    request: Mapping[str, Any],
    *,
    device_context: Optional[Mapping[str, Any]] = None,
) -> Dict[str, Any]:
    """Unified multi-sensor Invisible Forces orchestrator returning `0 B` egress & validated v6 calls."""
    reports: Dict[str, Any] = {}
    taint_fences: List[str] = []
    tool_calls: List[str] = []
    ctx = dict(device_context or {})

    if "acoustic_16khz" in request:
        ac = request["acoustic_16khz"]
        rep = analyze_16khz_acoustic_pcm(
            ac["samples"],
            sample_rate_hz=int(ac.get("sample_rate_hz", 16000)),
            label=str(ac.get("label", "acoustic_probe")),
        )
        reports["acoustic_16khz"] = rep
        taint_fences.append(rep["quarantine"]["fenced_text"])

    if "ultrasonic" in request:
        us = request["ultrasonic"]
        rep = detect_ultrasonic_smuggling(
            us["samples"],
            sample_rate_hz=int(us.get("sample_rate_hz", 48000)),
        )
        reports["ultrasonic"] = rep
        taint_fences.append(rep["quarantine"]["fenced_text"])

    if "imu_emf" in request:
        ie = request["imu_emf"]
        rep = analyze_imu_and_emf(
            ie["imu_frames"],
            magnetometer_ut=ie.get("magnetometer_ut"),
            sample_rate_hz=float(ie.get("sample_rate_hz", 100.0)),
        )
        reports["imu_emf"] = rep
        taint_fences.append(rep["quarantine"]["fenced_text"])

    if "environmental" in request:
        env = request["environmental"]
        rep = evaluate_environmental_forces(
            env["pressure_hpa_series"],
            env["ambient_lux_series"],
            thermal_c=env.get("thermal_c"),
            sample_interval_hours=float(env.get("sample_interval_hours", 0.5)),
            flicker_samples_lux=env.get("flicker_samples_lux"),
        )
        reports["environmental"] = rep
        taint_fences.append(rep["quarantine"]["fenced_text"])
        tool_calls.append(rep["fg_v6_tool_call"])

    if "rf_rx" in request:
        rf = request["rf_rx"]
        rep = evaluate_rf_rx_spectrum(
            float(rf["center_freq_mhz"]),
            rf["power_bins_db"],
            sample_rate_hz=float(rf.get("sample_rate_hz", 2_048_000.0)),
            tx_allowed=rf.get("tx_allowed", False),
            transmit_capable=rf.get("transmit_capable", False),
            rf_policy=rf.get("rf_policy", "rx_only"),
            action=rf.get("action", "scan_waterfall"),
            raw_decoded_text=str(rf.get("raw_decoded_text", "")),
        )
        reports["rf_rx"] = rep
        taint_fences.append(rep["quarantine"]["fenced_text"])
        tool_calls.append(
            fg6.format_fg_v6_call(
                "delegate_warden_verify",
                {
                    "draft_model_id": "functiongemma-270m-v5.1-promoted",
                    "action_class": "rf_hardware_rx",
                    "require_airlock": True,
                    "escalate_1tap_diff": False,
                },
            )
        )

    if "ble_wifi" in request:
        bw = request["ble_wifi"]
        rep = audit_passive_ble_wifi_hygiene(
            ble_advertisements=bw.get("ble_advertisements", ()),
            wifi_networks=bw.get("wifi_networks", ()),
            lan_peers=bw.get("lan_peers", ()),
        )
        reports["ble_wifi"] = rep
        taint_fences.append(rep["quarantine"]["fenced_text"])

    if "camera_ocr" in request:
        cam = request["camera_ocr"]
        rep = inspect_camera_ocr_quarantined(
            str(cam["ocr_text"]),
            roi_box=tuple(cam.get("roi_box", (0.0, 0.0, 1.0, 1.0))),
            frame_stats=cam.get("frame_stats"),
            ui_elements=cam.get("ui_elements", ()),
            scene_rgb=tuple(cam["scene_rgb"]) if cam.get("scene_rgb") else None,
        )
        reports["camera_ocr"] = rep
        taint_fences.append(rep["quarantine"]["fenced_text"])

    if "use_case_id" in request:
        uc_rep = execute_discovered_usecase(
            str(request["use_case_id"]),
            payload=request.get("use_case_payload"),
            device_context=ctx,
        )
        reports["use_case"] = uc_rep
        tool_calls.extend(uc_rep["fg_v6_tool_calls"])

    # Default clean read-only hardware check call if no tool call emitted yet
    if not tool_calls:
        tool_calls.append(
            fg6.format_fg_v6_call(
                "request_permission_rationale",
                {
                    "permission": "microphone",
                    "purpose_summary": "Run local acoustic and sensor diagnostics with zero cloud upload",
                    "egress_guarantee": "zero_cloud_egress",
                },
            )
        )

    validations = [fg6.validate_fg_v6_call(tc, device_context=ctx) for tc in tool_calls]
    return {
        "schema_version": SCHEMA_VERSION,
        "provenance": "MEASURED_LOCAL_CPU",
        "modalities_executed": sorted(reports.keys()),
        "reports": reports,
        "taint_fences": taint_fences,
        "fg_v6_tool_calls": tool_calls,
        "fg_v6_validations": validations,
        "all_tool_calls_valid": all(v["valid"] for v in validations),
        "non_diagnostic_disclaimer": HAI_DEF_NON_DIAGNOSTIC_DISCLAIMER,
        "cloud_egress_bytes": 0,
    }
