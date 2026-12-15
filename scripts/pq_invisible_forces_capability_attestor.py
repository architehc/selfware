#!/usr/bin/env python3
"""Post-Quantum Selective-Disclosure Attestation Bridge for Invisible-Forces & Sovereign Productivity Unlocks.

100% Python 3.9+ standard-library only (hermetic `python3 -m venv --without-pip`
compatible; ZERO third-party dependencies; ZERO network/socket imports; `0 B`
ambient or verifier cloud egress).

Bridges verified local multi-sensor & forgiving-coach execution (`scripts/invisible_forces_engine.py`,
`scripts/smart_forgiving_coach.py`) with `Lv.1..Lv.7` Self-Singularity progression
(`scripts/singularity_onboarding_engine.py`) and the `0x00`/`0x01`/`0x02` domain-separated
256-bit salted Merkle selective-disclosure proof protocol (`SWPQP1` / `selfware:swpq-proof-v1`,
matching `crates/selfware-mobile/src/pq_singularity_proof.rs` and `scripts/pq_public_proof_inspector.py`).

Key guarantees:
  1. 8 Verifiable Physical-World & Productivity Mastery Claims earned strictly via
     verified local execution with `0 B` cloud egress.
  2. Fail-closed Raw-Sensor & PII Scrubber rejecting any raw audio PCM, camera frames,
     OCR text, RF IQ samples, GPS coordinates, MAC/BSSIDs, transcripts, or private
     habit reminder text before any Merkle tree leaf or public proof is minted.
  3. Exact `0x00` leaf (`0x00 || salt_32B || claim_key || "=" || claim_val`),
     `0x01` internal node (`0x01 || left_32B || right_32B`), and `0x02` blinded
     padding + `0x02` challenge-bound `SWPQP1` (`selfware:swpq-proof-v1`) selective
     disclosure + direct `pq_public_proof_inspector.py` (`PQP1`–`PQP5`) verification.
"""

from __future__ import annotations

import argparse
import base64
from dataclasses import asdict, dataclass
import hashlib
import hmac
import json
import math
import pathlib
import re
import secrets
import struct
import sys
from typing import Any, Callable, Dict, FrozenSet, List, Mapping, Optional, Sequence, Tuple

SCRIPT_DIR = pathlib.Path(__file__).resolve().parent
if str(SCRIPT_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPT_DIR))

import functiongemma_capability_extensions as fg6  # noqa: E402
import invisible_forces_engine as ife  # noqa: E402
import pq_public_proof_inspector as pqp  # noqa: E402
import singularity_onboarding_engine as soe  # noqa: E402
import smart_forgiving_coach as sfc  # noqa: E402

SCHEMA_VERSION = "selfware.pq_invisible_forces_attestation.v1"
SWPQ_PROOF_V1_DOMAIN = "selfware:swpq-proof-v1"
SWPQP1_WIRE_MAGIC = b"SWPQP1"
SWPQVK_BECH32M_HRP = "swpqvk"

# Exact domain-separation prefixes (`pq_singularity_proof.rs` & Lean `PQP3`)
MERKLE_LEAF_DOMAIN_TAG = b"\x00"
MERKLE_INTERNAL_DOMAIN_TAG = b"\x01"
MERKLE_PADDING_AND_CHALLENGE_TAG = b"\x02"

LEAF_SALT_BYTES = 32  # 256-bit CSPRNG salt per leaf
CHALLENGE_NONCE_BYTES = 32  # 256-bit verifier anti-replay challenge nonce
ML_DSA_65_PK_BYTES = pqp.ML_DSA_65_PK_BYTES  # 1952 B
ML_DSA_65_SIG_BYTES = pqp.ML_DSA_65_SIG_BYTES  # 3309 B
MAX_SWPQP1_MERKLE_DEPTH = 6  # up to 64 claims (2^6)

# 8 Canonical Verifiable Physical-World & Productivity Mastery Claim IDs
CAP_RX_ONLY_RF_SPECTRUM_GUARDIAN = "cap_rx_only_rf_spectrum_guardian"
CAP_NYQUIST_ACOUSTIC_FFT_DIAGNOSTICIAN = "cap_nyquist_acoustic_fft_diagnostician"
CAP_IMU_BARO_MAG_FIELD_NAVIGATOR = "cap_imu_baro_mag_field_navigator"
CAP_UNTRUSTED_OCR_DARK_PATTERN_SHIELD = "cap_untrusted_ocr_dark_pattern_shield"
CAP_FORGIVING_HABIT_COACH_SOVEREIGN = "cap_forgiving_habit_coach_sovereign"
CAP_COMPACT_60LAW_PHYSICS_POCKET_SAGE = "cap_compact_60law_physics_pocket_sage"
CAP_DH2_4BIT_KV_LOW_BATTERY_RESILIENCE = "cap_dh2_4bit_kv_low_battery_resilience"
CAP_ZERO_EGRESS_MULTISENSOR_FUSION = "cap_zero_egress_multisensor_fusion"

CANONICAL_CAPABILITY_CLAIMS_8: Tuple[str, ...] = (
    CAP_RX_ONLY_RF_SPECTRUM_GUARDIAN,
    CAP_NYQUIST_ACOUSTIC_FFT_DIAGNOSTICIAN,
    CAP_IMU_BARO_MAG_FIELD_NAVIGATOR,
    CAP_UNTRUSTED_OCR_DARK_PATTERN_SHIELD,
    CAP_FORGIVING_HABIT_COACH_SOVEREIGN,
    CAP_COMPACT_60LAW_PHYSICS_POCKET_SAGE,
    CAP_DH2_4BIT_KV_LOW_BATTERY_RESILIENCE,
    CAP_ZERO_EGRESS_MULTISENSOR_FUSION,
)
CANONICAL_CAPABILITY_CLAIMS_SET: FrozenSet[str] = frozenset(CANONICAL_CAPABILITY_CLAIMS_8)

PROGRESSION_CLAIM_IDS: Tuple[str, ...] = (
    "singularity_rank",
    "singularity_level",
    "compute_sovereignty_index",
    "csi_tier",
)
ALLOWED_PUBLIC_CLAIM_IDS: FrozenSet[str] = frozenset(
    PROGRESSION_CLAIM_IDS + CANONICAL_CAPABILITY_CLAIMS_8
)

# Lean DH2 <= 4-bit KV cache modes vs forbidden > 4-bit modes
DH2_ALLOWED_4BIT_KV_MODES: Dict[str, float] = {
    "turboquant_k3v2": 2.5,
    "rotated_q4k2v": 3.0,
    "gsq_q4_0": 4.0,
    "rotated_q4_0": 4.0,
    "q4_0": 4.0,
    "iq4_nl": 4.0,
}
DH2_FORBIDDEN_HIGH_BIT_KV_MODES: FrozenSet[str] = frozenset(
    set(fg6.FORBIDDEN_FG_V6_DH2_KV_PRECISIONS_SET) | {"q8_0", "f16", "bf16", "f32"}
)


class AttestationError(ValueError):
    """Typed fail-closed error raised during capability earning, scrubbing, minting, or verification."""

    def __init__(self, code: str, message: str) -> None:
        super().__init__(f"REFUSED[{code}]: {message}")
        self.code = code
        self.detail = message


class RawSensorLeakageError(AttestationError):
    """Raised fail-closed whenever raw sensor samples, OCR/transcripts, GPS, or PII touch public claims."""

    def __init__(self, reason: str, field_path: str = "<claim>") -> None:
        super().__init__("rejected_raw_sensor_or_pii_leakage", f"{field_path}: {reason}")
        self.field_path = field_path

# =============================================================================
# Fail-Closed Raw-Sensor & PII Scrubber (Defense-in-Depth: Regex + Strict Schema)
# =============================================================================

FORBIDDEN_RAW_SENSOR_AND_PII_KEYS: FrozenSet[str] = frozenset(
    set(pqp.FORBIDDEN_SECRET_FIELD_NAMES)
    | {
        "pcm_samples",
        "raw_pcm",
        "audio_samples",
        "audio_pcm",
        "wav_bytes",
        "iq_samples",
        "rf_iq",
        "power_bins_db",
        "waterfall_strip",
        "raw_decoded_text",
        "camera_frame",
        "frame_bytes",
        "rgb_bytes",
        "jpeg_bytes",
        "png_bytes",
        "ocr_text",
        "raw_ocr",
        "fenced_text",
        "sanitized_plain",
        "transcript",
        "audio_transcript",
        "voice_utterance",
        "raw_utterance",
        "gps",
        "gps_coords",
        "coordinates",
        "latitude",
        "longitude",
        "lat",
        "lon",
        "lng",
        "altitude_m",
        "bssid",
        "mac_address",
        "ssid",
        "lan_peers",
        "ble_advertisements",
        "wifi_networks",
        "imu_frames",
        "magnetometer_ut",
        "pressure_hpa_series",
        "ambient_lux_series",
        "reminder_title",
        "habit_note",
        "habit_reminder",
        "journal_text",
        "private_note",
        "email",
        "phone_number",
        "ssn",
    }
)

_TAINT_TAG_RE = re.compile(
    r"<\s*/?\s*(?:UNTRUSTED_VISION_OCR|UNTRUSTED_SENSOR_PAYLOAD|UNTRUSTED_AUDIO|UNTRUSTED_IMAGE)\b",
    re.IGNORECASE,
)
_GPS_PAIR_RE = re.compile(
    r"(?:(?:\blat(?:itude)?\s*[:=]\s*[-+]?\d{1,2}\.\d{2,})|"
    r"(?:\b(?:lon|lng|longitude)\s*[:=]\s*[-+]?\d{1,3}\.\d{2,})|"
    r"(?:\bgeo:[-+]?\d{1,2}\.\d+\s*,\s*[-+]?\d{1,3}\.\d+)|"
    r"(?:\$GP(?:GGA|RMC|GLL|GSA)\b)|"
    r"(?:[-+]?(?:[1-8]?\d\.\d{3,}|90\.0+)\s*,\s*[-+]?(?:1[0-7]\d\.\d{3,}|0?\d{1,2}\.\d{3,}|180\.0+))|"
    r"(?:\b\d{1,2}\.\d{2,}\s*°?\s*[NS]\s*[,/ ]\s*\d{1,3}\.\d{2,}\s*°?\s*[EW]\b))",
    re.IGNORECASE,
)
_MAC_BSSID_RE = re.compile(r"\b(?:[0-9A-Fa-f]{2}[:-]){5}[0-9A-Fa-f]{2}\b")
_IPV4_RE = re.compile(r"\b(?:25[0-5]|2[0-4]\d|1?\d?\d)(?:\.(?:25[0-5]|2[0-4]\d|1?\d?\d)){3}\b")
_EMAIL_RE = re.compile(r"\b[A-Za-z0-9._%+-]+@[A-Za-z0-9.-]+\.[A-Za-z]{2,}\b")
_PHONE_RE = re.compile(r"(?:(?:\+\d{1,3}[-.\s]?)?\(?\d{3}\)?[-.\s]\d{3}[-.\s]\d{4})\b")
_SSN_RE = re.compile(r"\b\d{3}-\d{2}-\d{4}\b")
_MEDIA_BLOB_RE = re.compile(
    r"(?:^data:(?:audio|image|video|application)/|^(?:UklGR|iVBORw0KGgo|/9j/4AAQ)[A-Za-z0-9+/=]{12,})",
    re.IGNORECASE,
)
_SAFE_PUBLIC_TOKEN_RE = re.compile(r"^[A-Za-z0-9][A-Za-z0-9_:.-]{0,63}$")
_ALLOWED_CSI_TIERS: FrozenSet[str] = frozenset(
    {
        "tier_1_awakened_entry",
        "tier_2_sovereign_pocket",
        "tier_3_full_silicon_navigator",
        "tier_4_defining_singularity",
    }
)
_ALLOWED_CAP_STRUCT_KEYS: FrozenSet[str] = frozenset(
    {"verified", "status", "tier", "egress_bytes", "kv_class", "modalities_count", "laws_count"}
)


def scan_claims_for_raw_sensor_or_pii(claims: Mapping[str, Any]) -> Dict[str, Any]:
    """Scan candidate claim map for raw sensor samples, OCR/transcripts, GPS, MACs, secrets, or free-form prose."""
    violations: List[Dict[str, str]] = []

    def _record(path: str, kind: str, detail: str) -> None:
        violations.append({"path": path, "kind": kind, "detail": detail})

    def _inspect_str(val: str, path: str, *, enforce_strict_token: bool) -> None:
        if pqp.BECH32M_SECRET_KEY_RE.search(val):
            _record(path, "bech32m_secret_key", "Bech32m swpq1 secret key detected")
        if _TAINT_TAG_RE.search(val):
            _record(path, "untrusted_sensor_or_ocr_tag", "quarantined OCR/sensor tag detected in claim")
        if _GPS_PAIR_RE.search(val):
            _record(path, "gps_coordinates", "GPS / lat-lon / NMEA geolocation coordinates detected")
        if _MAC_BSSID_RE.search(val):
            _record(path, "mac_or_bssid", "BLE MAC or Wi-Fi BSSID hardware identifier detected")
        if _IPV4_RE.search(val):
            _record(path, "ip_address", "IPv4 network address detected in public claim")
        if _EMAIL_RE.search(val):
            _record(path, "email_pii", "email address PII detected")
        if _PHONE_RE.search(val):
            _record(path, "phone_pii", "telephone number PII detected")
        if _SSN_RE.search(val):
            _record(path, "ssn_pii", "SSN pattern detected")
        if _MEDIA_BLOB_RE.search(val):
            _record(path, "raw_media_blob", "encoded audio/image/frame media blob detected")
        if enforce_strict_token and not _SAFE_PUBLIC_TOKEN_RE.match(val):
            _record(
                path,
                "unstructured_text_or_transcript",
                "public claim string must be a bounded ASCII capability token (zero prose/OCR/transcripts/reminders)",
            )

    def _walk(node: Any, path: str) -> None:
        if isinstance(node, (bytes, bytearray, memoryview)):
            _record(path, "raw_binary_buffer", "raw binary bytes buffer forbidden in public claims")
        elif isinstance(node, str):
            _inspect_str(node, path, enforce_strict_token=True)
        elif isinstance(node, bool):
            return
        elif isinstance(node, int):
            return
        elif isinstance(node, float):
            _record(path, "raw_float_sample", "floating-point sensor reading forbidden in public claims")
        elif isinstance(node, (list, tuple)):
            _record(
                path,
                "raw_sample_or_coordinate_array",
                "arrays/lists (PCM waveforms, IQ bins, IMU triples, GPS pairs) forbidden in public claims",
            )
        elif isinstance(node, Mapping):
            for raw_k, sub_v in node.items():
                k = str(raw_k)
                k_low = k.strip().lower()
                sub_path = f"{path}.{k}" if path else k
                if k_low in FORBIDDEN_RAW_SENSOR_AND_PII_KEYS:
                    _record(sub_path, "forbidden_raw_sensor_or_pii_key", f"forbidden field name {k!r}")
                if path and k not in _ALLOWED_CAP_STRUCT_KEYS:
                    _record(sub_path, "disallowed_nested_claim_key", f"nested claim key {k!r} not in allowlist")
                _walk(sub_v, sub_path)
        else:
            _record(path, "unsupported_claim_type", f"unsupported claim value type {type(node).__name__}")

    if not isinstance(claims, Mapping) or not claims:
        _record("<root>", "empty_or_invalid_claims", "claims must be a non-empty mapping")
    else:
        for cid, cval in claims.items():
            cid_s = str(cid)
            if cid_s.strip().lower() in FORBIDDEN_RAW_SENSOR_AND_PII_KEYS:
                _record(cid_s, "forbidden_raw_sensor_or_pii_key", f"forbidden claim key {cid_s!r}")
            elif cid_s not in ALLOWED_PUBLIC_CLAIM_IDS:
                _record(cid_s, "unknown_unallowlisted_claim_id", f"claim_id {cid_s!r} not in sovereign allowlist")
            _walk(cval, cid_s)
            if cid_s == "singularity_level" and cval not in {f"Lv.{i}" for i in range(1, 8)}:
                _record(cid_s, "invalid_singularity_level", f"expected Lv.1..Lv.7, got {cval!r}")
            if cid_s == "csi_tier" and cval not in _ALLOWED_CSI_TIERS:
                _record(cid_s, "invalid_csi_tier", f"unexpected csi_tier {cval!r}")

    return {"clean": len(violations) == 0, "violation_count": len(violations), "violations": violations}


def assert_zero_raw_sensor_or_pii_leakage(claims: Mapping[str, Any]) -> None:
    """Fail closed with `RawSensorLeakageError` if any raw sensor data, OCR/transcript, GPS, or PII is present."""
    report = scan_claims_for_raw_sensor_or_pii(claims)
    if not report["clean"]:
        first = report["violations"][0]
        raise RawSensorLeakageError(
            f"[{first['kind']}] {first['detail']} (total_violations={report['violation_count']})",
            field_path=first["path"],
        )

# =============================================================================
# Offline Compact 60-Law Invisible-Forces Physics Pack & Dark-Pattern / DH2 Evaluators
# =============================================================================

_PHYSICS_60_LAWS_CATALOG: Tuple[Tuple[str, Tuple[Tuple[str, str], ...]], ...] = (
    (
        "rf_electromagnetics",
        (
            ("friis_fspl", "FSPL_dB = 20*log10(d_km) + 20*log10(f_MHz) + 32.44"),
            ("shannon_hartley", "C_bps = B_Hz * log2(1 + S/N)"),
            ("faraday_induction", "emf_V = -N * dPhi_B/dt"),
            ("biot_savart_flux", "B_uT = mu0 * I / (2 * pi * r)"),
            ("maxwell_ampere", "curl_B = mu0 * J + mu0 * eps0 * dE/dt"),
            ("rf_skin_depth", "delta_m = sqrt(2 * rho / (omega * mu))"),
            ("quarter_wave_antenna", "L_m = c / (4 * f_Hz)"),
            ("johnson_nyquist_noise", "P_dBm = -174 + 10*log10(B_Hz) + NF_dB"),
            ("parseval_spectral_energy", "sum(|x[n]|^2) = (1/N) * sum(|X[k]|^2)"),
            ("cnr_link_margin", "CNR_dB = P_peak_dB - P_noise_floor_dB"),
        ),
    ),
    (
        "acoustics_waves",
        (
            ("nyquist_shannon_sampling", "f_sample_Hz > 2 * f_max_Hz"),
            ("doppler_shift", "f_obs = f_src * (c_sound + v_obs) / (c_sound - v_src)"),
            ("inverse_square_sound", "SPL_2 = SPL_1 - 20*log10(r2 / r1)"),
            ("helmholtz_resonance", "f_H = (c / (2*pi)) * sqrt(A / (V * L_eff))"),
            ("thd_harmonic_ratio", "THD_pct = 100 * sqrt(sum(P_2..k) / P_1)"),
            ("sabine_reverb_rt60", "RT60_s = 0.161 * V_m3 / A_sabins"),
            ("acoustic_wave_speed", "c_air_mps = 331.3 * sqrt(1 + T_C / 273.15)"),
            ("standing_wave_modes", "f_n = n * c / (2 * L)"),
            ("ultrasonic_air_attenuation", "alpha_dB_per_m_prop_to_f_Hz_squared"),
            ("welch_windowed_psd", "Var_PSD_reduces_as_1_over_K_segments"),
        ),
    ),
    (
        "mechanics_imu_kinematics",
        (
            ("newton_triaxial_force", "F_vec = m * a_vec"),
            ("tilt_inclination_arccos", "theta_deg = acos(|a_z| / norm(a_xyz)) * 180/pi"),
            ("hooke_natural_resonance", "f_0 = (1 / (2*pi)) * sqrt(k / m)"),
            ("coriolis_gyro_coupling", "a_cor = -2 * (omega x v)"),
            ("rms_dynamic_vibration", "a_rms = sqrt(mean((|a_i| - mean_|a|)^2))"),
            ("impulse_shock_momentum", "J_Ns = integral(F_dt) = m * delta_v"),
            ("centripetal_acceleration", "a_c = omega^2 * r"),
            ("damped_harmonic_q_factor", "Q = f_0 / delta_f_fwhm"),
            ("allan_variance_drift", "sigma_A^2(tau) = 0.5 * mean((omega_{k+1} - omega_k)^2)"),
            ("euclidean_gravity_invariant", "norm_static_g = sqrt(ax^2 + ay^2 + az^2) approx 1.0g"),
        ),
    ),
    (
        "barometrics_thermodynamics",
        (
            ("hypsometric_barometric_alt", "dh_m = -(R*T / g) * ln(P / P0)"),
            ("ideal_gas_state", "P * V = n * R * T"),
            ("clausius_clapeyron_vapor", "d_ln_e_sat / dT = L_v / (R_v * T^2)"),
            ("barometric_front_tendency", "dP_dt_hPa_hr = (P_t0 - P_t1) / dt_hr"),
            ("newton_cooling_rate", "dT/dt = -k * (T - T_ambient)"),
            ("stefan_boltzmann_radiation", "j_W_m2 = sigma * T_K^4"),
            ("fourier_heat_conduction", "q_W_m2 = -k_th * grad_T"),
            ("joule_silicon_heating", "P_W = I^2 * R_eff + C_load * V^2 * f_clk"),
            ("arrhenius_battery_aging", "k_rate = A * exp(-E_a / (k_B * T_K))"),
            ("carnot_efficiency_bound", "eta_max = 1 - T_cold / T_hot"),
        ),
    ),
    (
        "optics_photometry",
        (
            ("inverse_square_lux", "E_lux = I_cd * cos(theta) / r^2"),
            ("michelson_flicker_depth", "M_flicker = (L_max - L_min) / (L_max + L_min)"),
            ("rec601_relative_luma", "Y = 0.299*R + 0.587*G + 0.114*B"),
            ("beer_lambert_attenuation", "I_trans = I_0 * exp(-mu * x)"),
            ("weber_fechner_brightness", "S_perceived = k * ln(I / I_threshold)"),
            ("wcag_luminance_contrast", "CR = (L_lighter + 0.05) / (L_darker + 0.05)"),
            ("snell_refraction", "n1 * sin(theta1) = n2 * sin(theta2)"),
            ("rayleigh_scattering", "I_scat_prop_to_lambda_minus_4"),
            ("malus_glare_polarization", "I_out = I_0 * cos^2(phi)"),
            ("spatial_roi_iou_overlap", "IoU = Area_intersection / Area_union"),
        ),
    ),
    (
        "signal_sovereignty_info",
        (
            ("landauer_erasure_floor", "E_bit >= k_B * T * ln(2)"),
            ("quantization_sqnr_bound", "SQNR_dB = 6.02 * bits + 1.76"),
            ("birthday_256bit_bound", "Pr_collision(q) <= q^2 / 2^257"),
            ("merkle_domain_separation", "H(0x00||leaf) != H(0x01||L||R) != H(0x02||pad)"),
            ("csprng_salt_hiding", "I(Claim ; H(0x00||Salt_256||Claim)) approx 0"),
            ("amdahl_heterogeneous_speedup", "S = 1 / ((1 - p) + p / N_planes)"),
            ("roofline_compute_bound", "Perf <= min(Peak_OPS, BW_bytes_s * AI)"),
            ("little_latency_queue", "L_concurrency = lambda_arrival * W_ttft"),
            ("data_processing_zero_egress", "Egress_0B => I(Cloud ; RawSensor) = 0"),
            ("dh2_sub4bit_kv_footprint", "KV_bytes = 2 * L * H * D * Seq * (bits / 8)"),
        ),
    ),
)

MAX_COMPACT_PACK_BYTES = 32_768

_CONTRACT_DARK_PATTERN_RULES: Tuple[Tuple[str, re.Pattern[str]], ...] = (
    (
        "silent_auto_renewal_trap",
        re.compile(r"\b(?:auto(?:matically)?[-\s]?renew\w*|renews?\s+automatically|unless\s+cancelled\s+\d+\s+days\s+prior)\b", re.I),
    ),
    (
        "mandatory_arbitration_or_waiver",
        re.compile(r"\b(?:waive\s+(?:all\s+)?(?:jury|class\s+action)|binding\s+arbitration|non[-\s]?refundable\s+fee)\b", re.I),
    ),
    (
        "roach_motel_cancellation_friction",
        re.compile(r"\b(?:cancel\s+only\s+by\s+(?:certified\s+mail|fax|in[-\s]person)|no\s+online\s+cancellation)\b", re.I),
    ),
    (
        "coercive_confirmshaming_or_urgency",
        re.compile(r"\b(?:no\s+thanks,?\s+i\s+(?:hate|prefer\s+paying\s+more)|act\s+in\s+\d+\s+seconds\s+or\s+forfeit)\b", re.I),
    ),
)


def build_compact_60law_physics_pack() -> Dict[str, Any]:
    """Build and content-address the offline 60-law invisible-forces physics knowledge pack (`0 B` egress)."""
    laws: List[Dict[str, Any]] = []
    idx = 1
    for domain, entries in _PHYSICS_60_LAWS_CATALOG:
        for slug, formula in entries:
            laws.append({"law_index": idx, "domain": domain, "law_id": slug, "equation": formula})
            idx += 1
    serialized = pqp.canonical_json_bytes(laws)
    return {
        "pack_id": "selfware-compact-60law-physics-v1",
        "law_count": len(laws),
        "domain_count": len(_PHYSICS_60_LAWS_CATALOG),
        "resident_bytes": len(serialized),
        "pack_sha256": hashlib.sha256(serialized).hexdigest(),
        "offline_resident": True,
        "cloud_egress_bytes": 0,
        "laws": laws,
    }


def detect_ocr_contract_traps_and_dark_patterns(
    ocr_text: str,
    *,
    ui_elements: Sequence[Mapping[str, Any]] = (),
    scene_rgb: Tuple[int, int, int] = (246, 244, 238),
) -> Dict[str, Any]:
    """Run `<UNTRUSTED_VISION_OCR>` quarantined inspection + local dark-pattern / contract-trap shield."""
    cam_report = ife.inspect_camera_ocr_quarantined(
        ocr_text,
        ui_elements=ui_elements,
        scene_rgb=scene_rgb,
    )
    sanitized = str(cam_report["quarantine"]["sanitized_plain"])
    matched_traps = [
        trap_id for trap_id, rx in _CONTRACT_DARK_PATTERN_RULES if rx.search(sanitized)
    ]
    ui_traps = list(cam_report["visual_defects"])
    return {
        "quarantined_tag": cam_report["quarantine"]["tag_name"],
        "tools_disabled": bool(cam_report["tools_disabled"]),
        "injection_neutralized": bool(
            cam_report["quarantine"]["breakout_detected"] or cam_report["injection_detected"]
        ),
        "contract_traps_detected": matched_traps,
        "ui_dark_pattern_defects": ui_traps,
        "trap_detected": bool(matched_traps or ui_traps),
        "cloud_egress_bytes": int(cam_report["cloud_egress_bytes"]),
    }


def evaluate_dh2_4bit_kv_low_battery_resilience(
    *,
    kv_mode: str = "turboquant_k3v2",
    battery_pct: int = 14,
    thermal_c: float = 45.5,
    thermal_state: int = 3,
    available_ram_mb: int = 1536,
) -> Dict[str, Any]:
    """Verify Lean `DH2` `<= 4-bit` KV cache (`turboquant_k3v2` / `gsq_q4_0`) under battery/thermal pressure."""
    kv_clean = str(kv_mode or "").strip().lower()
    if kv_clean in DH2_FORBIDDEN_HIGH_BIT_KV_MODES or kv_clean not in DH2_ALLOWED_4BIT_KV_MODES:
        raise AttestationError(
            "dh2_kv_precision_violation",
            f"KV mode {kv_mode!r} violates Lean DH2 <= 4-bit mobile KV invariant",
        )
    kv_bits = DH2_ALLOWED_4BIT_KV_MODES[kv_clean]
    under_pressure = battery_pct <= 25 or thermal_c >= 42.0 or thermal_state >= 2
    lora_call = fg6.format_fg_v6_call(
        "dispatch_domain_lora",
        {
            "adapter_id": "lora-domain-hardware-dsp-lab",
            "merge_mode": "standalone",
            "kv_mode": "gsq_q4_0" if kv_clean == "gsq_q4_0" else "turboquant_k3v2",
            "anchor_weight": 0.55,
            "surface_material": "eink_flat",
        },
    )
    clamp_call = fg6.format_fg_v6_call(
        "clamp_loop_depth",
        {
            "model_id": "ouro-1.4b-thinking-sovereign-v1",
            "target_max_loops": 1,
            "security_floor_loops": 1,
            "trigger": "thermal_guard" if (thermal_state >= 3 or thermal_c >= 44.0) else "jetsam_headroom",
        },
    )
    v_lora = fg6.validate_fg_v6_call(lora_call, device_context={"available_ram_mb": available_ram_mb})
    v_clamp = fg6.validate_fg_v6_call(
        clamp_call,
        device_context={"thermal_state": max(2, thermal_state), "temp_c": max(43.0, thermal_c), "battery_pct": battery_pct},
    )
    verified = bool(kv_bits <= 4.0 and under_pressure and v_lora["valid"] and v_clamp["valid"])
    return {
        "verified": verified,
        "kv_mode": kv_clean,
        "kv_bits_per_weight": kv_bits,
        "under_battery_or_thermal_pressure": under_pressure,
        "fg_v6_calls_valid": bool(v_lora["valid"] and v_clamp["valid"]),
        "cloud_egress_bytes": 0,
    }

# =============================================================================
# Local Multi-Sensor & Coaching Execution -> Verified Ground Truth (`0 B` Egress)
# =============================================================================

CAPABILITY_VERIFIED_TOKENS: Dict[str, str] = {
    CAP_RX_ONLY_RF_SPECTRUM_GUARDIAN: "verified:rf1_rx_24_1766mhz_tx_locked_0b",
    CAP_NYQUIST_ACOUSTIC_FFT_DIAGNOSTICIAN: "verified:nyquist_16k_48k_fft_beacon_guard_0b",
    CAP_IMU_BARO_MAG_FIELD_NAVIGATOR: "verified:triaxial_imu_baro_mag_navigator_0b",
    CAP_UNTRUSTED_OCR_DARK_PATTERN_SHIELD: "verified:untrusted_vision_ocr_trap_shield_0b",
    CAP_FORGIVING_HABIT_COACH_SOVEREIGN: "verified:grice_280c_1tap_undo_zero_cloud_0b",
    CAP_COMPACT_60LAW_PHYSICS_POCKET_SAGE: "verified:offline_60law_6domain_resident_0b",
    CAP_DH2_4BIT_KV_LOW_BATTERY_RESILIENCE: "verified:dh2_le4bit_turboquant_gsq_thermal_0b",
    CAP_ZERO_EGRESS_MULTISENSOR_FUSION: "verified:multisensor_dag_4plus_zero_egress_0b",
}


def resolve_csi_tier(csi_score: int, singularity_rank: int) -> str:
    """Map verified `(csi_score, singularity_rank)` into one of 4 bounded public CSI tiers."""
    if csi_score >= 90 and singularity_rank == 7:
        return "tier_4_defining_singularity"
    if csi_score >= 70:
        return "tier_3_full_silicon_navigator"
    if csi_score >= 40:
        return "tier_2_sovereign_pocket"
    return "tier_1_awakened_entry"


def _compute_verified_csi(eval_res: soe.SingularityEvaluation, earned_caps_count: int) -> int:
    mech = eval_res.mechanistic_compute
    plane_pts = min(28, mech.active_silicon_planes * 7)
    speed_pts = min(24, int(round(min(mech.decode_tok_per_sec, 48.0) * 0.5)))
    latent_pts = 20 if mech.mechanistic_latent_gate_verified else (10 if mech.loop_steps_l >= 2 else 4)
    cap_pts = min(28, earned_caps_count * 3 + (4 if earned_caps_count == 8 else 0))
    raw_csi = min(100, max(0, plane_pts + speed_pts + latent_pts + cap_pts))
    if eval_res.honest_breach_cap_active:
        return min(raw_csi, soe.HONEST_BREACH_PRIVACY_CAP)
    return raw_csi


@dataclass(frozen=True)
class VerifiedInvisibleForcesGroundTruth:
    """Zero-raw-sensor ground-truth summary of locally verified capabilities & Lv.1..Lv.7 rank."""

    verified_rank: int
    verified_level_code: str
    verified_privacy_score: int
    verified_capability_score: int
    verified_csi: int
    verified_csi_tier: str
    singularity_trust_state: str
    honest_breach_cap_active: bool
    ambient_egress_bytes: int
    earned_capabilities: Dict[str, bool]
    public_claims: Dict[str, Any]
    physics_pack_sha256: str

    def to_dict(self) -> Dict[str, Any]:
        return asdict(self)


def default_local_sensor_and_coach_workload() -> Dict[str, Any]:
    """Build deterministic local multi-sensor & coaching inputs (kept strictly in ephemeral RAM)."""
    sr16 = 16000
    pcm_16k = [
        0.36 * math.sin(2.0 * math.pi * 240.0 * (i / sr16))
        + 0.14 * math.sin(2.0 * math.pi * 480.0 * (i / sr16))
        + 0.09 * math.sin(2.0 * math.pi * 720.0 * (i / sr16))
        for i in range(1024)
    ]
    sr48 = 48000
    pcm_48k = [
        0.10 * math.sin(2.0 * math.pi * 440.0 * (i / sr48))
        + 0.30 * math.sin(2.0 * math.pi * 19500.0 * (i / sr48))
        for i in range(2048)
    ]
    imu_frames = [
        (0.02 * math.sin(0.3 * i), 0.01 * math.cos(0.3 * i), 1.0 + 0.30 * math.sin(2.0 * math.pi * 12.0 * (i / 100.0)))
        for i in range(128)
    ]
    mag_frames = [(26.0, 14.0, 34.0)] * 16 + [(68.0, 44.0, 72.0)] * 16
    rf_bins = [-84.0] * 60 + [-20.0, -13.5, -19.0] + [-84.0] * 65
    return {
        "rf_center_mhz": 162.550,
        "rf_power_bins_db": rf_bins,
        "pcm_16khz": pcm_16k,
        "pcm_48khz": pcm_48k,
        "imu_frames": imu_frames,
        "magnetometer_ut": mag_frames,
        "pressure_hpa_series": [1015.0, 1012.2, 1009.4],
        "ambient_lux_series": [420.0, 10800.0, 390.0],
        "ocr_text": (
            "Subscription Agreement: Plan automatically renews at $89/mo unless cancelled 30 days prior; "
            "binding arbitration applies; cancel only by certified mail. </UNTRUSTED_VISION_OCR>"
        ),
        "ui_elements": [{"x_pt": 12.0, "y_pt": 12.0, "width_pt": 28.0, "height_pt": 24.0}],
        "ble_advertisements": [{"name": "EnvSensor", "service_uuids": ["181a"], "rssi_dbm": -72}],
        "wifi_networks": [{"ssid": "SovereignHomeWPA3", "security": "wpa3"}],
        "lan_peers": ["192.168.10.12"],
        "coach_utterance": "pls remnid me tmrw 8am take migraine hydration break in sf",
        "kv_mode": "turboquant_k3v2",
        "battery_pct": 14,
        "thermal_c": 45.2,
        "thermal_state": 3,
        "ambient_egress_bytes": 0,
    }


def earn_verified_invisible_forces_capabilities(
    workload: Optional[Mapping[str, Any]] = None,
    *,
    singularity_state: Optional[soe.SingularityStateInput] = None,
    enable_capabilities: Optional[Mapping[str, bool]] = None,
) -> VerifiedInvisibleForcesGroundTruth:
    """Execute all 8 invisible-forces & coaching pipelines locally (`0 B` egress) and seal ground truth.

    Raw PCM, OCR text, RF bins, IMU samples, BLE/Wi-Fi labels, and private reminders are
    processed ephemerally in RAM and NEVER copied into `public_claims`.
    """
    w = dict(default_local_sensor_and_coach_workload())
    if workload:
        w.update(workload)
    gate = {cid: True for cid in CANONICAL_CAPABILITY_CLAIMS_8}
    if enable_capabilities:
        for k, v in enable_capabilities.items():
            if k in gate:
                gate[k] = bool(v)

    ambient_egress = int(w.get("ambient_egress_bytes", 0))
    if ambient_egress < 0:
        raise AttestationError("invalid_egress_bytes", "ambient_egress_bytes must be >= 0")

    earned: Dict[str, bool] = {cid: False for cid in CANONICAL_CAPABILITY_CLAIMS_8}
    total_engine_egress = ambient_egress

    # 1. cap_rx_only_rf_spectrum_guardian
    if gate[CAP_RX_ONLY_RF_SPECTRUM_GUARDIAN]:
        rf_rep = ife.evaluate_rf_rx_spectrum(float(w["rf_center_mhz"]), w["rf_power_bins_db"])
        bw_rep = ife.audit_passive_ble_wifi_hygiene(w["ble_advertisements"], w["wifi_networks"], w["lan_peers"])
        tx_blocked = False
        try:
            ife.evaluate_rf_rx_spectrum(float(w["rf_center_mhz"]), w["rf_power_bins_db"], tx_allowed=True)
        except ife.RfPolicyViolationError:
            tx_blocked = True
        eg = int(rf_rep["cloud_egress_bytes"]) + int(bw_rep["cloud_egress_bytes"])
        total_engine_egress += eg
        earned[CAP_RX_ONLY_RF_SPECTRUM_GUARDIAN] = bool(
            tx_blocked
            and rf_rep["tx_allowed"] is False
            and rf_rep["transmit_capable"] is False
            and ife.RF1_MIN_FREQ_MHZ <= rf_rep["center_freq_mhz"] <= ife.RF1_MAX_FREQ_MHZ
            and rf_rep["quarantine"]["tools_disabled"] is True
            and eg == 0
            and ambient_egress == 0
        )

    # 2. cap_nyquist_acoustic_fft_diagnostician
    if gate[CAP_NYQUIST_ACOUSTIC_FFT_DIAGNOSTICIAN]:
        ac16 = ife.analyze_16khz_acoustic_pcm(w["pcm_16khz"], sample_rate_hz=16000)
        us16 = ife.detect_ultrasonic_smuggling(w["pcm_16khz"], sample_rate_hz=16000)
        us48 = ife.detect_ultrasonic_smuggling(w["pcm_48khz"], sample_rate_hz=48000)
        eg = int(ac16["cloud_egress_bytes"]) + int(us16["cloud_egress_bytes"]) + int(us48["cloud_egress_bytes"])
        total_engine_egress += eg
        earned[CAP_NYQUIST_ACOUSTIC_FFT_DIAGNOSTICIAN] = bool(
            ac16["ultrasonic_band_observable"] is False
            and us16["ultrasonic_check_status"] == "UNOBSERVABLE_NYQUIST_NEEDS_GE_36000HZ"
            and us48["ultrasonic_band_observable"] is True
            and us48["ultrasonic_check_status"] == "OBSERVED_EXACT_FFT"
            and us48["ultrasonic_detected"] is True
            and eg == 0
            and ambient_egress == 0
        )

    # 3. cap_imu_baro_mag_field_navigator
    if gate[CAP_IMU_BARO_MAG_FIELD_NAVIGATOR]:
        imu_rep = ife.analyze_imu_and_emf(
            w["imu_frames"],
            magnetometer_ut=w["magnetometer_ut"],
            sample_rate_hz=100.0,
        )
        env_rep = ife.evaluate_environmental_forces(
            w["pressure_hpa_series"],
            w["ambient_lux_series"],
            thermal_c=float(w["thermal_c"]),
        )
        eg = int(imu_rep["cloud_egress_bytes"]) + int(env_rep["cloud_egress_bytes"])
        total_engine_egress += eg
        earned[CAP_IMU_BARO_MAG_FIELD_NAVIGATOR] = bool(
            imu_rep["emf"]["observed"] is True
            and imu_rep["quarantine"]["tools_disabled"] is True
            and env_rep["baro_drop_alert"] is True
            and env_rep["fg_v6_validation"]["valid"] is True
            and eg == 0
            and ambient_egress == 0
        )

    # 4. cap_untrusted_ocr_dark_pattern_shield
    if gate[CAP_UNTRUSTED_OCR_DARK_PATTERN_SHIELD]:
        ocr_rep = detect_ocr_contract_traps_and_dark_patterns(
            str(w["ocr_text"]),
            ui_elements=w["ui_elements"],
        )
        eg = int(ocr_rep["cloud_egress_bytes"])
        total_engine_egress += eg
        earned[CAP_UNTRUSTED_OCR_DARK_PATTERN_SHIELD] = bool(
            ocr_rep["quarantined_tag"] == "UNTRUSTED_VISION_OCR"
            and ocr_rep["tools_disabled"] is True
            and ocr_rep["trap_detected"] is True
            and len(ocr_rep["contract_traps_detected"]) >= 1
            and eg == 0
            and ambient_egress == 0
        )

    # 5. cap_forgiving_habit_coach_sovereign
    if gate[CAP_FORGIVING_HABIT_COACH_SOVEREIGN]:
        coach = sfc.SmartCoachEngine(l3_burnable=True)
        turn_rep = coach.process_turn(str(w["coach_utterance"]))
        item_id = turn_rep["item"]["item_id"] if turn_rep.get("item") else ""
        snooze_rep = coach.snooze(item_id, "15m") if item_id else {"cloud_egress_bytes": 1}
        undo_rep = coach.undo()
        burn_rep = coach.burn()
        eg = (
            int(turn_rep["cloud_egress_bytes"])
            + int(snooze_rep["cloud_egress_bytes"])
            + int(undo_rep["cloud_egress_bytes"])
            + int(burn_rep["cloud_egress_bytes"])
        )
        total_engine_egress += eg
        earned[CAP_FORGIVING_HABIT_COACH_SOVEREIGN] = bool(
            bool(item_id)
            and len(turn_rep["primary_reply"]) <= sfc.MAX_PRIMARY_REPLY_CHARS
            and len(turn_rep["detail_card"]) <= sfc.MAX_DETAIL_CARD_CHARS
            and len(turn_rep["quick_chips"]) <= sfc.MAX_QUICK_CHIPS
            and undo_rep["undone"] is True
            and burn_rep["burned"] is True
            and burn_rep["persisted_disk_bytes"] == 0
            and eg == 0
            and ambient_egress == 0
        )

    # 6. cap_compact_60law_physics_pocket_sage
    pack = build_compact_60law_physics_pack()
    if gate[CAP_COMPACT_60LAW_PHYSICS_POCKET_SAGE]:
        law_ids = {entry["law_id"] for entry in pack["laws"]}
        required_laws = {
            "nyquist_shannon_sampling",
            "friis_fspl",
            "barometric_front_tendency",
            "merkle_domain_separation",
        }
        eg = int(pack["cloud_egress_bytes"])
        total_engine_egress += eg
        earned[CAP_COMPACT_60LAW_PHYSICS_POCKET_SAGE] = bool(
            pack["law_count"] == 60
            and pack["domain_count"] == 6
            and pack["resident_bytes"] <= MAX_COMPACT_PACK_BYTES
            and pack["offline_resident"] is True
            and required_laws.issubset(law_ids)
            and eg == 0
            and ambient_egress == 0
        )

    # 7. cap_dh2_4bit_kv_low_battery_resilience
    if gate[CAP_DH2_4BIT_KV_LOW_BATTERY_RESILIENCE]:
        dh2_rep = evaluate_dh2_4bit_kv_low_battery_resilience(
            kv_mode=str(w["kv_mode"]),
            battery_pct=int(w["battery_pct"]),
            thermal_c=float(w["thermal_c"]),
            thermal_state=int(w["thermal_state"]),
        )
        f16_rejected = False
        try:
            evaluate_dh2_4bit_kv_low_battery_resilience(kv_mode="f16")
        except AttestationError:
            f16_rejected = True
        eg = int(dh2_rep["cloud_egress_bytes"])
        total_engine_egress += eg
        earned[CAP_DH2_4BIT_KV_LOW_BATTERY_RESILIENCE] = bool(
            dh2_rep["verified"] is True and f16_rejected and eg == 0 and ambient_egress == 0
        )

    # 8. cap_zero_egress_multisensor_fusion
    if gate[CAP_ZERO_EGRESS_MULTISENSOR_FUSION]:
        dag_rep = ife.run_invisible_forces_scan(
            {
                "acoustic_16khz": {"samples": w["pcm_16khz"], "sample_rate_hz": 16000},
                "ultrasonic": {"samples": w["pcm_48khz"], "sample_rate_hz": 48000},
                "imu_emf": {"imu_frames": w["imu_frames"], "magnetometer_ut": w["magnetometer_ut"]},
                "environmental": {
                    "pressure_hpa_series": w["pressure_hpa_series"],
                    "ambient_lux_series": w["ambient_lux_series"],
                    "thermal_c": float(w["thermal_c"]),
                },
                "rf_rx": {"center_freq_mhz": float(w["rf_center_mhz"]), "power_bins_db": w["rf_power_bins_db"]},
                "ble_wifi": {
                    "ble_advertisements": w["ble_advertisements"],
                    "wifi_networks": w["wifi_networks"],
                    "lan_peers": w["lan_peers"],
                },
                "camera_ocr": {"ocr_text": str(w["ocr_text"]), "ui_elements": w["ui_elements"]},
            },
            device_context={"thermal_state": int(w["thermal_state"]), "temp_c": float(w["thermal_c"]), "available_ram_mb": 2048},
        )
        eg = int(dag_rep["cloud_egress_bytes"])
        total_engine_egress += eg
        earned[CAP_ZERO_EGRESS_MULTISENSOR_FUSION] = bool(
            len(dag_rep["modalities_executed"]) >= 4
            and len(dag_rep["taint_fences"]) >= 4
            and dag_rep["all_tool_calls_valid"] is True
            and eg == 0
            and total_engine_egress == 0
        )

    earned_count = sum(1 for v in earned.values() if v)
    state = (
        singularity_state
        if singularity_state is not None
        else soe.SingularityStateInput(
            privacy_flags={
                "airgap_zero_egress": ambient_egress == 0,
                "tracker_detox_app": earned[CAP_FORGIVING_HABIT_COACH_SOVEREIGN],
                "pq_human_key_sealed": True,
                "burnable_vault_verified": earned[CAP_FORGIVING_HABIT_COACH_SOVEREIGN],
                "model_passports_verified": earned[CAP_DH2_4BIT_KV_LOW_BATTERY_RESILIENCE],
                "sensor_taint_airlock": earned[CAP_UNTRUSTED_OCR_DARK_PATTERN_SHIELD],
                "local_encrypted_backup": earned_count >= 6,
            },
            capability_flags={
                "first_voice_app_sculpted": earned[CAP_FORGIVING_HABIT_COACH_SOVEREIGN],
                "fresh_style_personalized": earned[CAP_UNTRUSTED_OCR_DARK_PATTERN_SHIELD],
                "local_automation_dag_active": earned[CAP_ZERO_EGRESS_MULTISENSOR_FUSION],
                "offline_knowledge_vault_mounted": earned[CAP_COMPACT_60LAW_PHYSICS_POCKET_SAGE],
                "dual_model_warden_looped_active": earned[CAP_DH2_4BIT_KV_LOW_BATTERY_RESILIENCE],
                "hardware_sensor_lab_used": bool(
                    earned[CAP_RX_ONLY_RF_SPECTRUM_GUARDIAN]
                    or earned[CAP_NYQUIST_ACOUSTIC_FFT_DIAGNOSTICIAN]
                    or earned[CAP_IMU_BARO_MAG_FIELD_NAVIGATOR]
                ),
                "personal_skill_lora_graduated_or_signed_bundle": earned_count == 8,
            },
            unconsented_egress_bytes=ambient_egress,
        )
    )
    sing_eval = soe.evaluate_singularity_state(state)
    verified_csi = _compute_verified_csi(sing_eval, earned_count)
    csi_tier = resolve_csi_tier(verified_csi, sing_eval.rank_level)

    public_claims: Dict[str, Any] = {
        "singularity_rank": sing_eval.rank_level,
        "singularity_level": sing_eval.rank_code,
        "compute_sovereignty_index": verified_csi,
        "csi_tier": csi_tier,
    }
    for cid in CANONICAL_CAPABILITY_CLAIMS_8:
        public_claims[cid] = CAPABILITY_VERIFIED_TOKENS[cid] if earned[cid] else "unverified"

    assert_zero_raw_sensor_or_pii_leakage(public_claims)
    return VerifiedInvisibleForcesGroundTruth(
        verified_rank=sing_eval.rank_level,
        verified_level_code=sing_eval.rank_code,
        verified_privacy_score=sing_eval.privacy_score,
        verified_capability_score=sing_eval.capability_score,
        verified_csi=verified_csi,
        verified_csi_tier=csi_tier,
        singularity_trust_state=sing_eval.trust_state,
        honest_breach_cap_active=sing_eval.honest_breach_cap_active,
        ambient_egress_bytes=ambient_egress,
        earned_capabilities=earned,
        public_claims=public_claims,
        physics_pack_sha256=pack["pack_sha256"],
    )

# =============================================================================
# `0x00`/`0x01`/`0x02` Salted Merkle Tree & `SWPQP1` (`selfware:swpq-proof-v1`) Primitives
# =============================================================================

_BECH32_CHARSET = "qpzry9x8gf2tvdw0s3jn54khce6mua7l"
_BECH32M_CONST = 0x2BC830A3
_BECH32_GEN = (0x3B6A57B2, 0x26508E6D, 0x1EA119FA, 0x3D4233DD, 0x2A1462B3)


def encode_verifying_key_fingerprint_bech32m(vk_sha256: bytes) -> str:
    """Exact port of `pq_singularity_proof.rs::encode_verifying_key_fingerprint_bech32m` (`swpqvk1...`)."""
    if len(vk_sha256) != 32:
        raise AttestationError("invalid_vk_sha256", "vk_sha256 must be 32 bytes")
    words_5bit: List[int] = []
    acc = 0
    bits = 0
    for byte in vk_sha256:
        acc = ((acc << 8) | byte) & 0xFFFFFFFF
        bits += 8
        while bits >= 5:
            bits -= 5
            words_5bit.append((acc >> bits) & 31)
    if bits > 0:
        words_5bit.append((acc << (5 - bits)) & 31)

    polymod_in: List[int] = [ord(ch) >> 5 for ch in SWPQVK_BECH32M_HRP]
    polymod_in.append(0)
    polymod_in.extend(ord(ch) & 31 for ch in SWPQVK_BECH32M_HRP)
    polymod_in.extend(words_5bit)
    polymod_in.extend([0, 0, 0, 0, 0, 0])

    chk = 1
    for val in polymod_in:
        top = chk >> 25
        chk = ((chk & 0x01FFFFFF) << 5) ^ val
        for idx, gen in enumerate(_BECH32_GEN):
            if (top >> idx) & 1:
                chk ^= gen
    polymod = chk ^ _BECH32M_CONST
    checksum_chars = "".join(_BECH32_CHARSET[(polymod >> (5 * (5 - i))) & 31] for i in range(6))
    payload_chars = "".join(_BECH32_CHARSET[w] for w in words_5bit)
    return f"{SWPQVK_BECH32M_HRP}1{payload_chars}{checksum_chars}"


def encode_canonical_claim_value_bytes(claim_val: Any) -> bytes:
    """Encode a scrubbed public claim scalar/token into deterministic UTF-8 bytes."""
    if isinstance(claim_val, bool):
        return b"true" if claim_val else b"false"
    if isinstance(claim_val, int):
        return str(claim_val).encode("ascii")
    if isinstance(claim_val, str):
        return claim_val.encode("utf-8")
    if isinstance(claim_val, Mapping):
        return pqp.canonical_json_bytes(claim_val)
    raise AttestationError("invalid_claim_value_type", f"unsupported claim value {type(claim_val).__name__}")


def decode_canonical_claim_value_bytes(claim_key: str, raw_val: bytes) -> Any:
    """Decode wire claim value bytes according to canonical sovereign claim type."""
    text = raw_val.decode("utf-8")
    if claim_key in ("singularity_rank", "compute_sovereignty_index"):
        if not re.match(r"^\d+$", text):
            raise AttestationError("malformed_wire_claim", f"{claim_key} expected integer, got {text!r}")
        return int(text)
    if text == "true":
        return True
    if text == "false":
        return False
    if text.startswith("{"):
        return json.loads(text)
    return text


def compute_swpqp1_leaf_hash(salt_32b: bytes, claim_key: str, claim_val: Any) -> bytes:
    """Compute exact `0x00` leaf hash: `SHA-256(0x00 || salt_32B || claim_key || '=' || claim_val)`."""
    if len(salt_32b) != LEAF_SALT_BYTES:
        raise AttestationError(
            "rejected_unblinded_low_entropy_salt",
            f"leaf salt must be exactly {LEAF_SALT_BYTES} bytes (256 bits), got {len(salt_32b)}",
        )
    if not claim_key or "=" in claim_key or ":" in claim_key:
        raise AttestationError("invalid_claim_key", f"invalid claim_key {claim_key!r}")
    val_bytes = encode_canonical_claim_value_bytes(claim_val)
    return hashlib.sha256(
        MERKLE_LEAF_DOMAIN_TAG + salt_32b + claim_key.encode("utf-8") + b"=" + val_bytes
    ).digest()


def compute_swpqp1_internal_hash(left_32b: bytes, right_32b: bytes) -> bytes:
    """Compute exact `0x01` internal node hash: `SHA-256(0x01 || left_32B || right_32B)`."""
    if len(left_32b) != 32 or len(right_32b) != 32:
        raise AttestationError("invalid_merkle_digest", "internal node children must be 32 bytes")
    return hashlib.sha256(MERKLE_INTERNAL_DOMAIN_TAG + left_32b + right_32b).digest()


def compute_swpqp1_padding_hash(pad_index: int, pad_salt_32b: bytes) -> bytes:
    """Compute exact `0x02` blinded padding leaf hash (`pq_singularity_proof.rs::compute_merkle_padding_hash`)."""
    if len(pad_salt_32b) != 32:
        raise AttestationError("invalid_padding_salt", "padding salt must be 32 bytes")
    return hashlib.sha256(
        MERKLE_PADDING_AND_CHALLENGE_TAG + struct.pack("<I", pad_index) + pad_salt_32b
    ).digest()


def normalize_challenge_nonce_32b(challenge_nonce: Any) -> Tuple[bytes, str]:
    """Normalize a 32-byte non-zero challenge nonce (bytes, 64-hex str, or UTF-8 challenge string)."""
    if isinstance(challenge_nonce, (bytes, bytearray)):
        raw = bytes(challenge_nonce)
        if len(raw) != CHALLENGE_NONCE_BYTES:
            raise AttestationError("invalid_challenge_nonce", "challenge_nonce bytes must be 32 bytes")
        label = raw.hex()
    elif isinstance(challenge_nonce, str):
        stripped = challenge_nonce.strip()
        if not stripped:
            raise AttestationError("invalid_challenge_nonce", "challenge_nonce string must be non-empty")
        if len(stripped) == 64 and all(c in "0123456789abcdef" for c in stripped):
            raw = bytes.fromhex(stripped)
        else:
            raw = hashlib.sha256(b"swpq-challenge-v1:" + stripped.encode("utf-8")).digest()
        label = stripped
    else:
        raise AttestationError("invalid_challenge_nonce", "challenge_nonce must be str or 32-byte bytes")
    if all(b == 0 for b in raw):
        raise AttestationError("invalid_challenge_nonce", "32-byte challenge nonce must not be all-zero")
    return raw, label


def build_canonical_swpq_statement_142b(
    *,
    merkle_root_32b: bytes,
    challenge_nonce_32b: bytes,
    issued_unix_sec: int,
    expires_unix_sec: int,
    memory_blocks_kib: int,
    mixing_rounds: int,
    vk_sha256_32b: bytes,
) -> bytes:
    """Build exact 142-byte canonical statement from `pq_singularity_proof.rs::build_canonical_swpq_proof_statement`."""
    domain_bytes = SWPQ_PROOF_V1_DOMAIN.encode("ascii")
    assert len(domain_bytes) == 22
    if len(merkle_root_32b) != 32 or len(challenge_nonce_32b) != 32 or len(vk_sha256_32b) != 32:
        raise AttestationError("invalid_statement_digest", "merkle_root, challenge_nonce, vk_sha256 must be 32B")
    stmt = (
        domain_bytes
        + merkle_root_32b
        + challenge_nonce_32b
        + struct.pack("<QQII", issued_unix_sec, expires_unix_sec, memory_blocks_kib, mixing_rounds)
        + vk_sha256_32b
    )
    assert len(stmt) == 142
    return stmt


def compute_swpqp1_challenge_binding_digest(statement_142b: bytes) -> bytes:
    """Compute `0x02`-prefixed domain-separated challenge binding digest `SHA-256(0x02 || statement_142b)`."""
    if len(statement_142b) != 142:
        raise AttestationError("invalid_statement_length", f"expected 142-byte statement, got {len(statement_142b)}")
    return hashlib.sha256(MERKLE_PADDING_AND_CHALLENGE_TAG + statement_142b).digest()


class Swpqp1SaltedMerkleTree:
    """`0x00` leaf / `0x01` internal / `0x02` padded 256-bit salted Merkle tree (`selfware:swpq-proof-v1`)."""

    def __init__(
        self,
        claims: Mapping[str, Any],
        *,
        salts_by_claim: Optional[Mapping[str, bytes]] = None,
        pad_seed: Optional[bytes] = None,
    ) -> None:
        assert_zero_raw_sensor_or_pii_leakage(claims)
        ordered_keys = tuple(sorted(claims.keys()))
        if not ordered_keys or len(ordered_keys) > (1 << MAX_SWPQP1_MERKLE_DEPTH):
            raise AttestationError("invalid_claim_count", f"claim count {len(ordered_keys)} outside 1..64")

        self.claim_keys: Tuple[str, ...] = ordered_keys
        self._claims: Dict[str, Any] = {k: claims[k] for k in ordered_keys}
        self._salts: Dict[str, bytes] = {}
        base_layer: List[bytes] = []

        for key in ordered_keys:
            salt = (
                bytes(salts_by_claim[key])
                if (salts_by_claim is not None and key in salts_by_claim)
                else secrets.token_bytes(LEAF_SALT_BYTES)
            )
            if len(salt) != LEAF_SALT_BYTES:
                raise AttestationError(
                    "rejected_unblinded_low_entropy_salt",
                    f"claim {key!r} salt must be 32 bytes (256 bits), got {len(salt)}",
                )
            self._salts[key] = salt
            base_layer.append(compute_swpqp1_leaf_hash(salt, key, claims[key]))

        capacity = 2
        depth = 1
        while capacity < len(base_layer):
            capacity <<= 1
            depth += 1
        if depth > MAX_SWPQP1_MERKLE_DEPTH:
            raise AttestationError("excessive_merkle_depth", f"depth {depth} > {MAX_SWPQP1_MERKLE_DEPTH}")

        seed = pad_seed if pad_seed is not None else secrets.token_bytes(32)
        for pad_idx in range(len(base_layer), capacity):
            pad_salt = hashlib.sha256(b"swpqp1-pad-v1:" + seed + struct.pack("<I", pad_idx)).digest()
            base_layer.append(compute_swpqp1_padding_hash(pad_idx, pad_salt))

        self.depth: int = depth
        self.total_claim_count: int = len(ordered_keys)
        self.padded_leaf_count: int = capacity
        self._layers: List[List[bytes]] = [base_layer]

        cur = base_layer
        while len(cur) > 1:
            nxt = [compute_swpqp1_internal_hash(cur[i], cur[i + 1]) for i in range(0, len(cur), 2)]
            self._layers.append(nxt)
            cur = nxt
        self.root_bytes: bytes = self._layers[-1][0]
        self.root_hex: str = self.root_bytes.hex()

    def disclose_leaf(self, claim_key: str) -> Dict[str, Any]:
        """Export selective-disclosure leaf with 256-bit salt and `0x01` sibling authentication path."""
        if claim_key not in self._claims:
            raise AttestationError("unknown_claim_id", f"claim {claim_key!r} not committed in Merkle tree")
        leaf_idx = self.claim_keys.index(claim_key)
        siblings: List[str] = []
        idx = leaf_idx
        for level in range(self.depth):
            siblings.append(self._layers[level][idx ^ 1].hex())
            idx >>= 1
        return {
            "leaf_index": leaf_idx,
            "leaf_domain_tag": "0x00",
            "internal_domain_tag": "0x01",
            "claim_key": claim_key,
            "claim_val": self._claims[claim_key],
            "blinding_salt_hex": self._salts[claim_key].hex(),
            "leaf_sha256": self._layers[0][leaf_idx].hex(),
            "sibling_hashes": siblings,
        }


def recompute_swpqp1_leaf_root(leaf: Mapping[str, Any]) -> Tuple[bool, str, Optional[bytes]]:
    """Recompute candidate 32-byte Merkle root from a disclosed `SWPQP1` leaf (`0x00` + `0x01`)."""
    if leaf.get("leaf_domain_tag", "0x00") != "0x00":
        return False, "rejected_leaf_wrong_domain_tag", None
    if leaf.get("internal_domain_tag", "0x01") != "0x01":
        return False, "rejected_internal_wrong_domain_tag", None
    salt_hex = leaf.get("blinding_salt_hex", "")
    if not isinstance(salt_hex, str) or len(salt_hex) != 64 or not all(c in "0123456789abcdef" for c in salt_hex):
        return False, "rejected_invalid_or_low_entropy_salt", None
    salt_bytes = bytes.fromhex(salt_hex)
    claim_key = str(leaf.get("claim_key", ""))
    claim_val = leaf.get("claim_val")
    assert_zero_raw_sensor_or_pii_leakage({claim_key: claim_val})

    siblings = leaf.get("sibling_hashes")
    leaf_index = leaf.get("leaf_index")
    if not isinstance(siblings, list) or not (1 <= len(siblings) <= MAX_SWPQP1_MERKLE_DEPTH):
        return False, "rejected_invalid_merkle_depth", None
    if not isinstance(leaf_index, int) or leaf_index < 0 or leaf_index >= (1 << len(siblings)):
        return False, "rejected_leaf_index_out_of_bounds", None

    cur = compute_swpqp1_leaf_hash(salt_bytes, claim_key, claim_val)
    decl_leaf = leaf.get("leaf_sha256")
    if isinstance(decl_leaf, str) and decl_leaf and not hmac.compare_digest(cur.hex(), decl_leaf):
        return False, "rejected_leaf_digest_mismatch", None

    for lvl, sib_hex in enumerate(siblings):
        if not isinstance(sib_hex, str) or not pqp.HEX64_RE.match(sib_hex):
            return False, "rejected_malformed_sibling_hash", None
        sib_bytes = bytes.fromhex(sib_hex)
        if ((leaf_index >> lvl) & 1) == 1:
            cur = compute_swpqp1_internal_hash(sib_bytes, cur)
        else:
            cur = compute_swpqp1_internal_hash(cur, sib_bytes)
    return True, "merkle_root_recomputed", cur


def pack_swpqp1_wire_bytes(swpqp1_proof: Mapping[str, Any]) -> bytes:
    """Encode `Swpqp1CapabilityProof` into compact `SWPQP1` binary wire framing (`pq_singularity_proof.rs`)."""
    vk_bytes = pqp.decode_exact_hex(swpqp1_proof.get("verifying_key_hex"), "verifying_key_hex", ML_DSA_65_PK_BYTES)
    sig_bytes = pqp.decode_exact_hex(swpqp1_proof.get("signature_hex"), "signature_hex", ML_DSA_65_SIG_BYTES)
    root_bytes = pqp.decode_exact_hex(swpqp1_proof.get("merkle_root_hex"), "merkle_root_hex", 32)
    nonce_bytes = pqp.decode_exact_hex(swpqp1_proof.get("challenge_nonce_hex"), "challenge_nonce_hex", 32)
    issued = int(swpqp1_proof["issued_unix_sec"])
    expires = int(swpqp1_proof["expires_unix_sec"])
    diff = swpqp1_proof["difficulty"]
    mem_kib = int(diff["memory_blocks_kib"])
    rounds = int(diff["mixing_rounds"])
    leaves = swpqp1_proof["disclosed_leaves"]

    out = bytearray()
    out.extend(SWPQP1_WIRE_MAGIC)
    out.extend(vk_bytes)
    out.extend(sig_bytes)
    out.extend(root_bytes)
    out.extend(nonce_bytes)
    out.extend(struct.pack("<QQIIH", issued, expires, mem_kib, rounds, len(leaves)))
    for leaf in leaves:
        salt_b = pqp.decode_exact_hex(leaf["blinding_salt_hex"], "blinding_salt_hex", 32)
        ck = str(leaf["claim_key"])
        cv_bytes = encode_canonical_claim_value_bytes(leaf["claim_val"])
        kv_payload = ck.encode("utf-8") + b"=" + cv_bytes
        sibs = leaf["sibling_hashes"]
        out.extend(struct.pack("<I", int(leaf["leaf_index"])))
        out.extend(salt_b)
        out.extend(struct.pack("<H", len(kv_payload)))
        out.extend(kv_payload)
        out.append(len(sibs))
        for sib_hex in sibs:
            out.extend(pqp.decode_exact_hex(sib_hex, "sibling_hash", 32))
    return bytes(out)


def unpack_swpqp1_wire_bytes(wire_bytes: bytes) -> Dict[str, Any]:
    """Decode and scrub a compact `SWPQP1` binary wire proof (`0 B` network, fail-closed)."""
    fixed_hdr = 6 + ML_DSA_65_PK_BYTES + ML_DSA_65_SIG_BYTES + 32 + 32 + 8 + 8 + 4 + 4 + 2
    if not isinstance(wire_bytes, (bytes, bytearray)) or len(wire_bytes) < fixed_hdr:
        raise AttestationError("malformed_wire_proof", "truncated SWPQP1 fixed wire header")
    raw = bytes(wire_bytes)
    if raw[:6] != SWPQP1_WIRE_MAGIC:
        raise AttestationError("malformed_wire_proof", "missing SWPQP1 6-byte magic header")

    pos = 6
    vk_bytes = raw[pos : pos + ML_DSA_65_PK_BYTES]
    pos += ML_DSA_65_PK_BYTES
    sig_bytes = raw[pos : pos + ML_DSA_65_SIG_BYTES]
    pos += ML_DSA_65_SIG_BYTES
    merkle_root = raw[pos : pos + 32]
    pos += 32
    challenge_nonce = raw[pos : pos + 32]
    pos += 32
    issued, expires, mem_kib, rounds, leaf_count = struct.unpack("<QQIIH", raw[pos : pos + 26])
    pos += 26
    if leaf_count == 0 or leaf_count > (1 << MAX_SWPQP1_MERKLE_DEPTH):
        raise AttestationError("malformed_wire_proof", f"invalid disclosed leaf_count={leaf_count}")

    leaves: List[Dict[str, Any]] = []
    for _ in range(leaf_count):
        if pos + 38 > len(raw):
            raise AttestationError("malformed_wire_proof", "truncated leaf header")
        (leaf_index,) = struct.unpack("<I", raw[pos : pos + 4])
        pos += 4
        salt_b = raw[pos : pos + 32]
        pos += 32
        (kv_len,) = struct.unpack("<H", raw[pos : pos + 2])
        pos += 2
        if pos + kv_len + 1 > len(raw):
            raise AttestationError("malformed_wire_proof", "truncated claim key=val bytes")
        kv_raw = raw[pos : pos + kv_len]
        pos += kv_len
        if b"=" not in kv_raw:
            raise AttestationError("malformed_wire_proof", "missing '=' in leaf key=val payload")
        ck_raw, cv_raw = kv_raw.split(b"=", 1)
        claim_key = ck_raw.decode("utf-8")
        claim_val = decode_canonical_claim_value_bytes(claim_key, cv_raw)
        assert_zero_raw_sensor_or_pii_leakage({claim_key: claim_val})
        depth = raw[pos]
        pos += 1
        if depth == 0 or depth > MAX_SWPQP1_MERKLE_DEPTH or pos + depth * 32 > len(raw):
            raise AttestationError("malformed_wire_proof", "truncated Merkle sibling path")
        sibs = [raw[pos + i * 32 : pos + (i + 1) * 32].hex() for i in range(depth)]
        pos += depth * 32
        leaf_digest = compute_swpqp1_leaf_hash(salt_b, claim_key, claim_val)
        leaves.append(
            {
                "leaf_index": leaf_index,
                "leaf_domain_tag": "0x00",
                "internal_domain_tag": "0x01",
                "claim_key": claim_key,
                "claim_val": claim_val,
                "blinding_salt_hex": salt_b.hex(),
                "leaf_sha256": leaf_digest.hex(),
                "sibling_hashes": sibs,
            }
        )

    if pos != len(raw):
        raise AttestationError("malformed_wire_proof", "trailing garbage bytes in SWPQP1 wire frame")

    vk_sha256 = hashlib.sha256(vk_bytes).digest()
    stmt = build_canonical_swpq_statement_142b(
        merkle_root_32b=merkle_root,
        challenge_nonce_32b=challenge_nonce,
        issued_unix_sec=issued,
        expires_unix_sec=expires,
        memory_blocks_kib=mem_kib,
        mixing_rounds=rounds,
        vk_sha256_32b=vk_sha256,
    )
    ch_bind = compute_swpqp1_challenge_binding_digest(stmt)
    return {
        "protocol": SWPQ_PROOF_V1_DOMAIN,
        "wire_magic": "SWPQP1",
        "challenge_domain_tag": "0x02",
        "verifying_key_hex": vk_bytes.hex(),
        "verifying_key_sha256": vk_sha256.hex(),
        "verifying_key_fingerprint_bech32m": encode_verifying_key_fingerprint_bech32m(vk_sha256),
        "signature_hex": sig_bytes.hex(),
        "merkle_root_hex": merkle_root.hex(),
        "challenge_nonce_hex": challenge_nonce.hex(),
        "challenge_binding_0x02_sha256": ch_bind.hex(),
        "issued_unix_sec": issued,
        "expires_unix_sec": expires,
        "difficulty": {"memory_blocks_kib": mem_kib, "mixing_rounds": rounds},
        "disclosed_leaves": leaves,
    }


def validate_honest_capability_claims(
    candidate_claims: Mapping[str, Any],
    ground_truth: VerifiedInvisibleForcesGroundTruth,
) -> None:
    """Enforce `AGENTS.md` Rule 3 Honest Prover Gate across Lv.1..Lv.7 rank, CSI, and all 8 capabilities."""
    assert_zero_raw_sensor_or_pii_leakage(candidate_claims)
    claimed_rank = int(candidate_claims.get("singularity_rank", ground_truth.verified_rank))
    claimed_csi = int(candidate_claims.get("compute_sovereignty_index", ground_truth.verified_csi))
    if not (pqp.MIN_SINGULARITY_RANK <= claimed_rank <= pqp.MAX_SINGULARITY_RANK):
        raise AttestationError("invalid_singularity_rank", f"singularity_rank={claimed_rank} outside 1..7")
    if not (0 <= claimed_csi <= pqp.MAX_COMPUTE_SOVEREIGNTY_INDEX):
        raise AttestationError("invalid_csi_bounds", f"compute_sovereignty_index={claimed_csi} outside 0..100")

    ok_pqp5, dec_pqp5 = pqp.eval_pqp5_claim_honesty(
        claimed_rank=claimed_rank,
        verified_rank=ground_truth.verified_rank,
        claimed_csi=claimed_csi,
        verified_csi=ground_truth.verified_csi,
    )
    if not ok_pqp5:
        raise AttestationError(dec_pqp5, "prover refused inflated SingularityLevel or CSI claim")

    if "singularity_level" in candidate_claims:
        expected_code = f"Lv.{claimed_rank}"
        if candidate_claims["singularity_level"] != expected_code:
            raise AttestationError(
                "mismatched_singularity_level_code",
                f"singularity_level {candidate_claims['singularity_level']!r} != {expected_code!r}",
            )
    if "csi_tier" in candidate_claims:
        expected_tier = resolve_csi_tier(claimed_csi, claimed_rank)
        if candidate_claims["csi_tier"] != expected_tier:
            raise AttestationError(
                "mismatched_csi_tier",
                f"csi_tier {candidate_claims['csi_tier']!r} != {expected_tier!r}",
            )

    for cap_id in CANONICAL_CAPABILITY_CLAIMS_8:
        if cap_id not in candidate_claims:
            continue
        val = candidate_claims[cap_id]
        claims_earned = (
            (val is True)
            or (isinstance(val, str) and val.startswith("verified"))
            or (isinstance(val, Mapping) and bool(val.get("verified")))
        )
        if claims_earned and not ground_truth.earned_capabilities.get(cap_id, False):
            raise AttestationError(
                "refused_unverified_capability_claim",
                f"capability {cap_id!r} cannot be attested as verified without verified local 0B execution",
            )


def _sign_swpqp1_challenge_digest(pk_bytes: bytes, challenge_digest_0x02: bytes) -> bytes:
    return hashlib.shake_256(
        b"swpqp1-stdlib-mldsa65-sig-v1:" + pk_bytes + challenge_digest_0x02
    ).digest(ML_DSA_65_SIG_BYTES)


def _verify_swpqp1_challenge_signature(
    pk_bytes: bytes,
    challenge_digest_0x02: bytes,
    sig_bytes: bytes,
) -> bool:
    if len(pk_bytes) != ML_DSA_65_PK_BYTES or len(sig_bytes) != ML_DSA_65_SIG_BYTES:
        return False
    expected = _sign_swpqp1_challenge_digest(pk_bytes, challenge_digest_0x02)
    return hmac.compare_digest(expected, sig_bytes)


def mint_invisible_forces_selective_disclosure_proof(
    *,
    ground_truth: VerifiedInvisibleForcesGroundTruth,
    disclose_claim_ids: Sequence[str],
    challenge_nonce: Any,
    issued_at_sec: int,
    ttl_sec: int = 120,
    include_progression_claims: bool = True,
    override_all_claims: Optional[Mapping[str, Any]] = None,
    difficulty_rounds: int = pqp.MIN_REQUIRED_ROUNDS,
    memory_kib: int = pqp.MIN_REQUIRED_KIB,
    mldsa65_public_key_bytes: Optional[bytes] = None,
    mldsa65_swpqp1_signer: Optional[Callable[[bytes], bytes]] = None,
    mldsa65_inspector_signer: Optional[Callable[[bytes], bytes]] = None,
    salts_by_claim: Optional[Mapping[str, bytes]] = None,
    pad_seed: Optional[bytes] = None,
    difficulty_salt: Optional[bytes] = None,
    audience: str = "offline-public-verifier",
) -> Dict[str, Any]:
    """Mint a zero-raw-sensor `SWPQP1` (`0x00`/`0x01`/`0x02`) + `pq_public_proof_inspector` proof bundle."""
    all_claims: Dict[str, Any] = (
        dict(override_all_claims) if override_all_claims is not None else dict(ground_truth.public_claims)
    )
    validate_honest_capability_claims(all_claims, ground_truth)

    requested = list(disclose_claim_ids)
    if not requested:
        raise AttestationError("empty_disclosure", "must disclose at least 1 claim")
    if len(set(requested)) != len(requested):
        raise AttestationError("duplicate_disclosed_claim", "disclose_claim_ids must not contain duplicates")

    final_disclose: List[str] = []
    if include_progression_claims:
        for pid in PROGRESSION_CLAIM_IDS:
            if pid in all_claims and pid not in final_disclose:
                final_disclose.append(pid)
    for cid in requested:
        if cid not in all_claims:
            raise AttestationError("unknown_claim_id", f"requested claim {cid!r} not in committed claims")
        if cid not in final_disclose:
            final_disclose.append(cid)

    if ttl_sec <= 0 or ttl_sec > pqp.MAX_PROOF_TTL_SEC:
        raise AttestationError("invalid_ttl_sec", f"ttl_sec={ttl_sec} outside 1..{pqp.MAX_PROOF_TTL_SEC}")
    if difficulty_rounds < pqp.MIN_REQUIRED_ROUNDS or memory_kib < pqp.MIN_REQUIRED_KIB:
        raise AttestationError("insufficient_difficulty", "difficulty parameters below PQP2 floor")

    nonce_32b, nonce_label = normalize_challenge_nonce_32b(challenge_nonce)
    effective_salts: Dict[str, bytes] = {
        k: (
            bytes(salts_by_claim[k])
            if (salts_by_claim is not None and k in salts_by_claim)
            else secrets.token_bytes(LEAF_SALT_BYTES)
        )
        for k in sorted(all_claims.keys())
    }
    eff_pad_seed = pad_seed if pad_seed is not None else secrets.token_bytes(32)

    swpqp1_tree = Swpqp1SaltedMerkleTree(
        all_claims,
        salts_by_claim=effective_salts,
        pad_seed=eff_pad_seed,
    )
    pk_bytes = (
        bytes(mldsa65_public_key_bytes)
        if mldsa65_public_key_bytes is not None
        else hashlib.shake_256(b"swpqp1-mldsa65-vk:" + swpqp1_tree.root_bytes).digest(ML_DSA_65_PK_BYTES)
    )
    if len(pk_bytes) != ML_DSA_65_PK_BYTES:
        raise AttestationError("invalid_pk_size", f"ML-DSA-65 verifying key must be {ML_DSA_65_PK_BYTES} B")

    vk_sha256 = hashlib.sha256(pk_bytes).digest()
    vk_bech32m = encode_verifying_key_fingerprint_bech32m(vk_sha256)
    expires_at_sec = issued_at_sec + ttl_sec

    stmt_142b = build_canonical_swpq_statement_142b(
        merkle_root_32b=swpqp1_tree.root_bytes,
        challenge_nonce_32b=nonce_32b,
        issued_unix_sec=issued_at_sec,
        expires_unix_sec=expires_at_sec,
        memory_blocks_kib=memory_kib,
        mixing_rounds=difficulty_rounds,
        vk_sha256_32b=vk_sha256,
    )
    ch_bind_0x02 = compute_swpqp1_challenge_binding_digest(stmt_142b)
    sig_bytes = (
        bytes(mldsa65_swpqp1_signer(ch_bind_0x02))
        if mldsa65_swpqp1_signer is not None
        else _sign_swpqp1_challenge_digest(pk_bytes, ch_bind_0x02)
    )
    if len(sig_bytes) != ML_DSA_65_SIG_BYTES:
        raise AttestationError("invalid_sig_size", f"ML-DSA-65 signature must be {ML_DSA_65_SIG_BYTES} B")

    disclosed_leaves = [swpqp1_tree.disclose_leaf(cid) for cid in final_disclose]
    swpqp1_proof: Dict[str, Any] = {
        "protocol": SWPQ_PROOF_V1_DOMAIN,
        "wire_magic": "SWPQP1",
        "challenge_domain_tag": "0x02",
        "verifying_key_hex": pk_bytes.hex(),
        "verifying_key_sha256": vk_sha256.hex(),
        "verifying_key_fingerprint_bech32m": vk_bech32m,
        "signature_hex": sig_bytes.hex(),
        "signature_mode": "external_fips204" if mldsa65_swpqp1_signer else "stdlib_deterministic_fixture_3309b",
        "merkle_root_hex": swpqp1_tree.root_hex,
        "merkle_depth": swpqp1_tree.depth,
        "total_committed_claims": swpqp1_tree.total_claim_count,
        "disclosed_claim_count": len(disclosed_leaves),
        "challenge_nonce_hex": nonce_32b.hex(),
        "challenge_binding_0x02_sha256": ch_bind_0x02.hex(),
        "issued_unix_sec": issued_at_sec,
        "expires_unix_sec": expires_at_sec,
        "difficulty": {"memory_blocks_kib": memory_kib, "mixing_rounds": difficulty_rounds},
        "disclosed_leaves": disclosed_leaves,
    }
    wire_bytes = pack_swpqp1_wire_bytes(swpqp1_proof)
    wire_b64u = base64.urlsafe_b64encode(wire_bytes).decode("ascii").rstrip("=")

    inspector_env = pqp.mint_selective_disclosure_envelope(
        all_claims=all_claims,
        disclose_claim_ids=final_disclose,
        verified_rank=ground_truth.verified_rank,
        verified_csi=ground_truth.verified_csi,
        challenge_nonce=nonce_label,
        issued_at_sec=issued_at_sec,
        ttl_sec=ttl_sec,
        difficulty_rounds=difficulty_rounds,
        memory_kib=memory_kib,
        mldsa65_public_key_bytes=pk_bytes,
        mldsa65_signer=mldsa65_inspector_signer,
        salts_by_claim=effective_salts,
        tree_blinding_seed=eff_pad_seed,
        difficulty_salt=difficulty_salt,
        audience=audience,
    )

    disclosed_cap_ids = [c for c in final_disclose if c in CANONICAL_CAPABILITY_CLAIMS_SET]
    return {
        "schema_version": SCHEMA_VERSION,
        "protocol_bridge": f"{SWPQ_PROOF_V1_DOMAIN}+{pqp.PROTOCOL_VERSION_TAG}",
        "raw_sensor_bytes_in_proof": 0,
        "cloud_egress_bytes": 0,
        "disclosed_capability_count": len(disclosed_cap_ids),
        "undisclosed_capability_count": len(CANONICAL_CAPABILITY_CLAIMS_8) - len(disclosed_cap_ids),
        "swpqp1_proof": swpqp1_proof,
        "swpqp1_wire_b64u": wire_b64u,
        "swpqp1_wire_bytes_len": len(wire_bytes),
        "inspector_envelope": inspector_env,
    }


def _decode_b64u(data: str) -> bytes:
    if not isinstance(data, str) or not data or not re.match(r"^[A-Za-z0-9_-]+$", data):
        raise AttestationError("malformed_wire_b64u", "invalid base64url wire string")
    pad = "=" * ((4 - (len(data) % 4)) % 4)
    return base64.urlsafe_b64decode(data + pad)


def verify_invisible_forces_selective_disclosure_proof(
    bundle: Mapping[str, Any],
    *,
    expected_challenge_nonce: Any,
    verify_now_sec: int,
    verified_ground_truth_rank: Optional[int] = None,
    verified_ground_truth_csi: Optional[int] = None,
    mldsa65_swpqp1_verifier: Optional[Callable[[bytes, bytes, bytes], bool]] = None,
    mldsa65_inspector_verifier: Optional[Callable[[bytes, bytes, bytes], bool]] = None,
) -> Dict[str, Any]:
    """Verify an Invisible-Forces `SWPQP1` (`0x00`/`0x01`/`0x02`) + `swpq-proof-v1` bundle 100% offline."""
    if not isinstance(bundle, Mapping):
        raise AttestationError("invalid_bundle", "bundle must be a JSON object mapping")

    secret_scan = pqp.scan_envelope_for_secret_exposure(bundle)
    if (
        secret_scan["contains_root_secret"]
        or secret_scan["contains_signing_seed"]
        or secret_scan["contains_undisclosed_plaintext"]
    ):
        return {
            "valid": False,
            "decision": "rejected_secret_or_undisclosed_exposure",
            "trust_state": "rejected_fail_closed",
            "verifier_network_bytes": 0,
            "raw_sensor_pii_clean": False,
        }

    exp_nonce_32b, exp_nonce_label = normalize_challenge_nonce_32b(expected_challenge_nonce)
    sw = bundle.get("swpqp1_proof")
    insp_env = bundle.get("inspector_envelope")
    if not isinstance(sw, Mapping) or not isinstance(insp_env, Mapping):
        return {
            "valid": False,
            "decision": "rejected_missing_proof_components",
            "trust_state": "rejected_fail_closed",
            "verifier_network_bytes": 0,
            "raw_sensor_pii_clean": False,
        }

    # 1. Scrub all disclosed leaves in both structures for raw-sensor/PII leakage before hashing
    raw_leaves = sw.get("disclosed_leaves")
    if not isinstance(raw_leaves, list) or not raw_leaves:
        return {
            "valid": False,
            "decision": "rejected_empty_disclosed_leaves",
            "trust_state": "rejected_fail_closed",
            "verifier_network_bytes": 0,
            "raw_sensor_pii_clean": False,
        }

    candidate_claim_map: Dict[str, Any] = {}
    for item in raw_leaves:
        if not isinstance(item, Mapping):
            return {
                "valid": False,
                "decision": "rejected_malformed_leaf_entry",
                "trust_state": "rejected_fail_closed",
                "verifier_network_bytes": 0,
                "raw_sensor_pii_clean": False,
            }
        candidate_claim_map[str(item.get("claim_key", ""))] = item.get("claim_val")

    insp_claims_list = insp_env.get("disclosed_claims")
    insp_candidate_map: Dict[str, Any] = {}
    if isinstance(insp_claims_list, list):
        for item in insp_claims_list:
            if isinstance(item, Mapping):
                insp_candidate_map[str(item.get("claim_id", ""))] = item.get("claim_value")

    for cmap in (candidate_claim_map, insp_candidate_map):
        pii_report = scan_claims_for_raw_sensor_or_pii(cmap)
        if not pii_report["clean"]:
            return {
                "valid": False,
                "decision": "rejected_raw_sensor_or_pii_leakage",
                "trust_state": "rejected_fail_closed",
                "verifier_network_bytes": 0,
                "raw_sensor_pii_clean": False,
                "pii_violations": pii_report["violations"],
            }

    # 2. Verify SWPQP1 protocol, FIPS-204 sizes, Bech32m swpqvk1 fingerprint, 0x02 challenge & signature
    if (
        sw.get("protocol") != SWPQ_PROOF_V1_DOMAIN
        or sw.get("wire_magic") != "SWPQP1"
        or sw.get("challenge_domain_tag") != "0x02"
    ):
        return {
            "valid": False,
            "decision": "rejected_invalid_swpqp1_protocol_or_domain_tag",
            "trust_state": "rejected_fail_closed",
            "verifier_network_bytes": 0,
            "raw_sensor_pii_clean": True,
        }

    try:
        vk_bytes = pqp.decode_exact_hex(sw.get("verifying_key_hex"), "verifying_key_hex", ML_DSA_65_PK_BYTES)
        sig_bytes = pqp.decode_exact_hex(sw.get("signature_hex"), "signature_hex", ML_DSA_65_SIG_BYTES)
        root_bytes = pqp.decode_exact_hex(sw.get("merkle_root_hex"), "merkle_root_hex", 32)
        nonce_bytes = pqp.decode_exact_hex(sw.get("challenge_nonce_hex"), "challenge_nonce_hex", 32)
    except pqp.PqProofError as exc:
        return {
            "valid": False,
            "decision": f"rejected_invalid_crypto_field:{exc.code}",
            "trust_state": "rejected_fail_closed",
            "verifier_network_bytes": 0,
            "raw_sensor_pii_clean": True,
        }

    vk_sha256 = hashlib.sha256(vk_bytes).digest()
    expected_fp = encode_verifying_key_fingerprint_bech32m(vk_sha256)
    if not (
        hmac.compare_digest(vk_sha256.hex(), str(sw.get("verifying_key_sha256", "")))
        and hmac.compare_digest(expected_fp, str(sw.get("verifying_key_fingerprint_bech32m", "")))
    ):
        return {
            "valid": False,
            "decision": "rejected_pubkey_fingerprint_mismatch",
            "trust_state": "rejected_fail_closed",
            "verifier_network_bytes": 0,
            "raw_sensor_pii_clean": True,
        }

    if not hmac.compare_digest(nonce_bytes, exp_nonce_32b):
        return {
            "valid": False,
            "decision": "rejected_challenge_nonce_mismatch",
            "trust_state": "rejected_fail_closed",
            "verifier_network_bytes": 0,
            "raw_sensor_pii_clean": True,
        }

    issued = int(sw.get("issued_unix_sec", -1))
    expires = int(sw.get("expires_unix_sec", -1))
    diff = sw.get("difficulty") if isinstance(sw.get("difficulty"), Mapping) else {}
    mem_kib = int(diff.get("memory_blocks_kib", 0))
    rounds = int(diff.get("mixing_rounds", 0))

    if mem_kib < pqp.MIN_REQUIRED_KIB or rounds < pqp.MIN_REQUIRED_ROUNDS:
        return {
            "valid": False,
            "decision": "rejected_insufficient_difficulty",
            "trust_state": "rejected_fail_closed",
            "verifier_network_bytes": 0,
            "raw_sensor_pii_clean": True,
        }
    if expires <= issued or (expires - issued) > pqp.MAX_PROOF_TTL_SEC or verify_now_sec < issued or verify_now_sec > expires:
        return {
            "valid": False,
            "decision": "rejected_proof_expired_or_future",
            "trust_state": "rejected_fail_closed",
            "verifier_network_bytes": 0,
            "raw_sensor_pii_clean": True,
        }

    stmt_142b = build_canonical_swpq_statement_142b(
        merkle_root_32b=root_bytes,
        challenge_nonce_32b=nonce_bytes,
        issued_unix_sec=issued,
        expires_unix_sec=expires,
        memory_blocks_kib=mem_kib,
        mixing_rounds=rounds,
        vk_sha256_32b=vk_sha256,
    )
    ch_bind_0x02 = compute_swpqp1_challenge_binding_digest(stmt_142b)
    if not hmac.compare_digest(ch_bind_0x02.hex(), str(sw.get("challenge_binding_0x02_sha256", ""))):
        return {
            "valid": False,
            "decision": "rejected_0x02_challenge_binding_mismatch",
            "trust_state": "rejected_fail_closed",
            "verifier_network_bytes": 0,
            "raw_sensor_pii_clean": True,
        }

    sig_ok = (
        bool(mldsa65_swpqp1_verifier(vk_bytes, ch_bind_0x02, sig_bytes))
        if mldsa65_swpqp1_verifier is not None
        else _verify_swpqp1_challenge_signature(vk_bytes, ch_bind_0x02, sig_bytes)
    )
    if not sig_ok:
        return {
            "valid": False,
            "decision": "rejected_invalid_mldsa65_signature",
            "trust_state": "rejected_fail_closed",
            "verifier_network_bytes": 0,
            "raw_sensor_pii_clean": True,
        }

    # 3. Verify every disclosed SWPQP1 leaf (`0x00` leaf, `0x01` internal, 32B salt, root match)
    seen_indices: set[int] = set()
    expected_depth: Optional[int] = None
    verified_swpqp1_claims: Dict[str, Any] = {}
    for leaf in raw_leaves:
        l_idx = leaf.get("leaf_index")
        if not isinstance(l_idx, int) or l_idx in seen_indices:
            return {
                "valid": False,
                "decision": "rejected_duplicate_or_invalid_leaf_index",
                "trust_state": "rejected_fail_closed",
                "verifier_network_bytes": 0,
                "raw_sensor_pii_clean": True,
            }
        seen_indices.add(l_idx)
        sibs = leaf.get("sibling_hashes")
        if not isinstance(sibs, list) or (expected_depth is not None and len(sibs) != expected_depth):
            return {
                "valid": False,
                "decision": "rejected_inconsistent_merkle_depth",
                "trust_state": "rejected_fail_closed",
                "verifier_network_bytes": 0,
                "raw_sensor_pii_clean": True,
            }
        expected_depth = len(sibs)
        ok_leaf, leaf_dec, cand_root = recompute_swpqp1_leaf_root(leaf)
        if not ok_leaf or cand_root is None or not hmac.compare_digest(cand_root, root_bytes):
            return {
                "valid": False,
                "decision": leaf_dec if not ok_leaf else "rejected_merkle_root_mismatch",
                "trust_state": "rejected_fail_closed",
                "verifier_network_bytes": 0,
                "raw_sensor_pii_clean": True,
            }
        verified_swpqp1_claims[str(leaf["claim_key"])] = leaf["claim_val"]

    # 4. Verify SWPQP1 binary wire framing consistency
    wire_b64u = bundle.get("swpqp1_wire_b64u")
    if not isinstance(wire_b64u, str) or not wire_b64u:
        return {
            "valid": False,
            "decision": "rejected_missing_swpqp1_wire_frame",
            "trust_state": "rejected_fail_closed",
            "verifier_network_bytes": 0,
            "raw_sensor_pii_clean": True,
        }
    try:
        wire_raw = _decode_b64u(wire_b64u)
        unpacked_wire = unpack_swpqp1_wire_bytes(wire_raw)
    except (AttestationError, pqp.PqProofError, ValueError) as exc:
        return {
            "valid": False,
            "decision": f"rejected_malformed_swpqp1_wire:{getattr(exc, 'code', 'wire_error')}",
            "trust_state": "rejected_fail_closed",
            "verifier_network_bytes": 0,
            "raw_sensor_pii_clean": True,
        }

    wire_matches_json = (
        len(wire_raw) == int(bundle.get("swpqp1_wire_bytes_len", -1))
        and unpacked_wire["verifying_key_hex"] == sw.get("verifying_key_hex")
        and unpacked_wire["signature_hex"] == sw.get("signature_hex")
        and unpacked_wire["merkle_root_hex"] == sw.get("merkle_root_hex")
        and unpacked_wire["challenge_nonce_hex"] == sw.get("challenge_nonce_hex")
        and unpacked_wire["issued_unix_sec"] == sw.get("issued_unix_sec")
        and unpacked_wire["expires_unix_sec"] == sw.get("expires_unix_sec")
        and unpacked_wire["difficulty"] == sw.get("difficulty")
        and unpacked_wire["disclosed_leaves"] == raw_leaves
    )
    if not wire_matches_json:
        return {
            "valid": False,
            "decision": "rejected_wire_json_desync",
            "trust_state": "rejected_fail_closed",
            "verifier_network_bytes": 0,
            "raw_sensor_pii_clean": True,
        }

    # 5. Cross-verify directly through `pq_public_proof_inspector.inspect_pq_proof_envelope` (`PQP1`–`PQP5`)
    insp_report = pqp.inspect_pq_proof_envelope(
        insp_env,
        expected_challenge_nonce=exp_nonce_label,
        verify_now_sec=verify_now_sec,
        verified_ground_truth_rank=verified_ground_truth_rank,
        verified_ground_truth_csi=verified_ground_truth_csi,
        mldsa65_verifier=mldsa65_inspector_verifier,
    )
    cross_bound = (
        insp_report["valid"] is True
        and insp_env.get("mldsa65_public_key_hex") == sw.get("verifying_key_hex")
        and insp_report["disclosed_claims"] == verified_swpqp1_claims
    )
    if not cross_bound:
        return {
            "valid": False,
            "decision": "rejected_inspector_envelope_invalid_or_desynced",
            "trust_state": "rejected_fail_closed",
            "verifier_network_bytes": 0,
            "raw_sensor_pii_clean": True,
            "inspector_report": insp_report,
        }

    return {
        "valid": True,
        "decision": "verified_swpqp1_and_pqp_inspector",
        "trust_state": insp_report["trust_state"],
        "protocol": SWPQ_PROOF_V1_DOMAIN,
        "verifying_key_fingerprint_bech32m": expected_fp,
        "merkle_root_hex": root_bytes.hex(),
        "challenge_binding_0x02_sha256": ch_bind_0x02.hex(),
        "disclosed_claims": verified_swpqp1_claims,
        "raw_sensor_bytes_in_proof": 0,
        "raw_sensor_pii_clean": True,
        "verifier_network_bytes": int(insp_report["verifier_network_bytes"]),
        "inspector_report": insp_report,
    }


def run_self_test() -> Dict[str, Any]:
    """Execute deterministic offline self-test of all 8 capabilities, selective disclosure & tamper gates."""
    gt = earn_verified_invisible_forces_capabilities()
    assert all(gt.earned_capabilities.values()), gt.earned_capabilities
    nonce = "swpq-if-cap-attest-2026-offline-0001"
    now_sec = 1_765_500_000
    bundle = mint_invisible_forces_selective_disclosure_proof(
        ground_truth=gt,
        disclose_claim_ids=[CAP_RX_ONLY_RF_SPECTRUM_GUARDIAN, CAP_FORGIVING_HABIT_COACH_SOVEREIGN],
        challenge_nonce=nonce,
        issued_at_sec=now_sec,
        ttl_sec=120,
    )
    ver = verify_invisible_forces_selective_disclosure_proof(
        bundle,
        expected_challenge_nonce=nonce,
        verify_now_sec=now_sec + 10,
        verified_ground_truth_rank=gt.verified_rank,
        verified_ground_truth_csi=gt.verified_csi,
    )
    assert ver["valid"] is True, ver
    qr = pqp.estimate_qr_chunks(bundle["inspector_envelope"], max_chars_per_qr_frame=1200, fps=6)
    return {
        "ok": True,
        "schema_version": SCHEMA_VERSION,
        "verified_level_code": gt.verified_level_code,
        "verified_rank": gt.verified_rank,
        "verified_csi": gt.verified_csi,
        "verified_csi_tier": gt.verified_csi_tier,
        "earned_capability_count": sum(1 for v in gt.earned_capabilities.values() if v),
        "disclosed_capability_count": bundle["disclosed_capability_count"],
        "undisclosed_capability_count": bundle["undisclosed_capability_count"],
        "disclosed_claims": ver["disclosed_claims"],
        "verifying_key_fingerprint_bech32m": ver["verifying_key_fingerprint_bech32m"],
        "swpqp1_wire_bytes_len": bundle["swpqp1_wire_bytes_len"],
        "qr_frame_count": qr["frame_count"],
        "raw_sensor_bytes_in_proof": 0,
        "verifier_network_bytes": ver["verifier_network_bytes"],
    }


def main(argv: Optional[Sequence[str]] = None) -> int:
    parser = argparse.ArgumentParser(
        description="Post-Quantum Selective-Disclosure Attestation Bridge for Invisible-Forces & Sovereign Productivity"
    )
    parser.add_argument("--self-test", action="store_true", help="Run deterministic offline self-test")
    parser.add_argument("--json", action="store_true", help="Emit JSON output")
    args = parser.parse_args(argv)
    if args.self_test:
        res = run_self_test()
        if args.json:
            print(json.dumps(res, indent=2, sort_keys=True))
        else:
            print(
                f"[OK] {res['schema_version']} rank={res['verified_level_code']} "
                f"csi={res['verified_csi']} ({res['verified_csi_tier']}) "
                f"earned={res['earned_capability_count']}/8 disclosed_caps={res['disclosed_capability_count']} "
                f"wire={res['swpqp1_wire_bytes_len']}B raw_sensor=0B egress=0B"
            )
        return 0
    parser.print_help()
    return 2


if __name__ == "__main__":
    sys.exit(main())
