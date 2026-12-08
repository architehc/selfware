"""Pure-Python opaque-box requirement oracles for cross-device peripherals,
dynamic prompts, workspace FS/SCM, pinned model catalog & compatibility,
and the 6 medical mini-apps + HAI-DEF guardrails.

Zero dependency on internal Rust/Kotlin/Swift code. Derived strictly from
ORIGINAL_REQUEST.md, PROJECT.md, docs/mobile/*.md, and approved clinical reports.
"""

from __future__ import annotations

import hashlib
import math
import posixpath
import re
import unicodedata
from dataclasses import dataclass
from pathlib import Path
from typing import Any, Dict, Iterable, List, Optional, Sequence, Tuple

# ---------------------------------------------------------------------------
# F01-F03: 12 Canonical Peripheral Interfaces & Dual Tool-Alias Map
# ---------------------------------------------------------------------------

CANONICAL_INTERFACES: Tuple[str, ...] = (
    "audio_mic",
    "audio_speaker",
    "haptics",
    "camera_optical",
    "imu_motion",
    "environment_sensors",
    "ble_gatt",
    "nfc_ndef",
    "usb_host",
    "biometric_hsm",
    "local_gnss",
    "system_telemetry",
)

INTERFACE_AVAILABILITIES: Tuple[str, ...] = (
    "available",
    "permission_required",
    "hardware_absent",
    "disabled_by_user",
    "restricted_by_airgap",
)

FOREGROUND_ONLY_INTERFACES: Tuple[str, ...] = (
    "audio_mic",
    "camera_optical",
    "nfc_ndef",
    "local_gnss",
    "biometric_hsm",
)

SENSITIVE_INTERFACES: Tuple[str, ...] = (
    "audio_mic",
    "camera_optical",
    "ble_gatt",
    "nfc_ndef",
    "usb_host",
    "local_gnss",
    "biometric_hsm",
)

LOW_RISK_INTERFACES: Tuple[str, ...] = ("haptics", "system_telemetry")

SEEKER_SERVICE_IDS: Tuple[str, ...] = (
    "solana_seed_vault",
    "solana_teepin",
    "solana_dapp_store",
    "solana_mobile_wallet_adapter",
)

# Dual tool-alias map reconciling peripherals.rs & voice_router.rs
INTERFACE_TOOL_ALIASES: Dict[str, Tuple[str, ...]] = {
    "audio_mic": ("mic_dictate_local", "audio_decibel_meter", "capture_on_device_voice"),
    "audio_speaker": ("tts_speak_offline", "speak_offline_tts"),
    "haptics": ("haptic_pulse", "trigger_haptic_feedback"),
    "camera_optical": ("camera_qr_ocr", "camera_torch_toggle", "scan_local_qr_ocr"),
    "imu_motion": ("imu_motion_sample", "read_imu_motion"),
    "environment_sensors": ("environment_sensor_read", "read_environment_sensors"),
    "ble_gatt": ("ble_gatt_scan_decode", "scan_and_read_ble_gatt"),
    "nfc_ndef": ("nfc_ndef_read_write", "read_write_nfc_ndef"),
    "usb_host": ("usb_host_enumerate_transfer", "enumerate_usb_accessories"),
    "biometric_hsm": ("biometric_vault_gate", "verify_biometric_hsm"),
    "local_gnss": ("gnss_local_fix", "read_local_gnss_fix"),
    "system_telemetry": ("system_telemetry_read", "read_device_telemetry"),
}

TOOL_TO_INTERFACE: Dict[str, str] = {
    tool: iface
    for iface, tools in INTERFACE_TOOL_ALIASES.items()
    for tool in tools
}


def resolve_tool_interface(tool_name: str) -> Optional[str]:
    return TOOL_TO_INTERFACE.get(tool_name.strip())


# ---------------------------------------------------------------------------
# F02: Dynamic Phone Tooling Prompt Structural Parser
# ---------------------------------------------------------------------------

PROMPT_SECTIONS: Tuple[str, ...] = (
    "[AVAILABLE TOOLS — READY NOW]",
    "[PERMISSION-REQUIRED TOOLS — ASK USER FIRST]",
    "[UNAVAILABLE / RESTRICTED TOOLS — DO NOT CALL OR ASSUME]",
    "[VOICE & MICRO-APP CORE TOOLS]",
)

CORE_MICRO_APP_TOOLS: Tuple[str, ...] = (
    "create_micro_app",
    "edit_micro_app",
    "run_micro_app_action",
    "rollback_micro_app",
    "check_privacy_ledger",
    "switch_model_tier",
    "pair_lan_node",
)


@dataclass(frozen=True)
class ParsedToolingPrompt:
    has_zero_egress_header: bool
    device_line: str
    sections: Dict[str, str]


def parse_phone_tooling_prompt(prompt: str) -> ParsedToolingPrompt:
    if not isinstance(prompt, str) or not prompt.strip():
        raise ValueError("Phone tooling prompt must be a non-empty string")
    has_zero_egress = "0 B post-download cloud egress" in prompt
    device_line = ""
    for line in prompt.splitlines():
        if line.startswith("Device: "):
            device_line = line
            break

    positions: List[Tuple[int, str]] = []
    for sec in PROMPT_SECTIONS:
        idx = prompt.find(sec)
        if idx == -1:
            raise ValueError(f"Phone tooling prompt missing required section: {sec}")
        positions.append((idx, sec))
    positions.sort(key=lambda x: x[0])

    # Must appear in strict canonical order
    ordered_names = [sec for _, sec in positions]
    if tuple(ordered_names) != PROMPT_SECTIONS:
        raise ValueError(f"Prompt sections out of order: {ordered_names}")

    sections: Dict[str, str] = {}
    for i, (start_idx, sec_name) in enumerate(positions):
        body_start = start_idx + len(sec_name)
        body_end = positions[i + 1][0] if i + 1 < len(positions) else len(prompt)
        sections[sec_name] = prompt[body_start:body_end].strip()

    return ParsedToolingPrompt(
        has_zero_egress_header=has_zero_egress,
        device_line=device_line,
        sections=sections,
    )


# ---------------------------------------------------------------------------
# F04: F5 Voice Budget & Offline TTS Guardrails
# ---------------------------------------------------------------------------

DEFAULT_BACKGROUND_VOICE_MAX_WORDS = 12

NOVELTY_VOICES_EXCLUDED: Tuple[str, ...] = (
    "Albert",
    "Bad News",
    "Bahh",
    "Bells",
    "Boing",
    "Bubbles",
    "Cellos",
    "Eddy",
    "Flo",
    "Fred",
    "Good News",
    "Grandma",
    "Grandpa",
    "Jester",
    "Junior",
    "Organ",
    "Ralph",
    "Reed",
    "Rocko",
    "Sandy",
    "Shelley",
    "Superstar",
    "Trinoids",
    "Whisper",
    "Wobble",
    "Zarvox",
)

_INTACT_READ_WORDS = frozenset({
    "already", "ready", "reader", "readers", "readily", "readiness",
    "readable", "readout", "readback", "readme", "thread", "threads",
    "threaded", "spread", "spreads", "spreading", "spreadsheet", "spreadsheets",
    "bread", "dread", "tread", "proofread", "misread", "reread", "unread",
    "widespread", "instead", "homestead", "read-only",
})


def is_explicit_user_read_request_oracle(transcript: str) -> bool:
    if not isinstance(transcript, str) or not transcript.strip():
        return False
    cleaned = re.sub(r"[\u200b-\u200f\ufeff]", "", transcript)
    cleaned = cleaned.replace("\u00a0", " ")
    lower = " ".join(cleaned.lower().split())
    if not lower:
        return False
    # Reject hyphenated compound like read-only
    if "read-only" in lower and "read aloud" not in lower and "recite" not in lower:
        return False
    if re.search(r"\b(?:do\s+not|don't|never|stop)\s+(?:read|recite)\b", lower):
        return False
    if re.search(r"\balready\s+read\b", lower):
        return False
    tokens = re.findall(r"[a-z]+(?:-[a-z]+)?", lower)
    if any(t in _INTACT_READ_WORDS for t in tokens) and not re.search(
        r"\b(?:read\s+(?:that|this|it|the|my|aloud)|recite)\b", lower
    ):
        return False
    return bool(
        re.search(r"\b(?:read\s+(?:that|this|it|the|my|summary|disclaimer|brief|aloud)|recite)\b", lower)
    )


def enforce_voice_response_budget(
    raw_text: str,
    *,
    explicit_read: bool = False,
    max_words: int = DEFAULT_BACKGROUND_VOICE_MAX_WORDS,
) -> str:
    cleaned = re.sub(r"[`*_#>\[\]]+", " ", raw_text or "")
    cleaned = " ".join(cleaned.split()).strip()
    if explicit_read:
        return cleaned
    # Single sentence capped at max_words
    first_sentence = re.split(r"(?<=[.!?])\s+", cleaned, maxsplit=1)[0]
    words = first_sentence.split()
    if len(words) > max_words:
        first_sentence = " ".join(words[:max_words]).rstrip(",;:") + "."
    return first_sentence


# ---------------------------------------------------------------------------
# F05-F06: Workspace Virtual FS & Lightweight SCM Invariants
# ---------------------------------------------------------------------------

VALID_WORKSPACE_ID_RE = re.compile(r"^[a-z0-9][a-z0-9_-]{0,47}$")
VALID_BRANCH_NAME_RE = re.compile(r"^[a-zA-Z0-9][a-zA-Z0-9._/-]{0,63}$")


def validate_workspace_id(workspace_id: Any) -> Tuple[bool, str]:
    if not isinstance(workspace_id, str) or not workspace_id:
        return False, "workspace_id must be a non-empty string"
    if len(workspace_id) > 48:
        return False, f"workspace_id length {len(workspace_id)} > 48"
    if not VALID_WORKSPACE_ID_RE.fullmatch(workspace_id):
        return False, f"invalid workspace_id {workspace_id!r}"
    return True, "ok"


def validate_workspace_rel_path(rel_path: Any) -> Tuple[bool, str]:
    if not isinstance(rel_path, str) or not rel_path.strip():
        return False, "rel_path must be non-empty"
    if "\x00" in rel_path or "\\" in rel_path:
        return False, "rel_path contains illegal backslash or NUL byte"
    if rel_path.startswith("/"):
        return False, "absolute paths forbidden"
    parts = rel_path.split("/")
    for seg in parts:
        if seg in ("", ".", ".."):
            return False, f"illegal path segment {seg!r} in {rel_path!r}"
    norm = posixpath.normpath(rel_path)
    if norm.startswith("..") or norm.startswith("/"):
        return False, "path traversal detected"
    return True, "ok"


def validate_branch_name(branch_name: Any) -> Tuple[bool, str]:
    if not isinstance(branch_name, str) or not branch_name:
        return False, "branch_name must be non-empty"
    if ".." in branch_name or branch_name.startswith("/") or branch_name.endswith("/"):
        return False, f"invalid branch_name {branch_name!r}"
    if not VALID_BRANCH_NAME_RE.fullmatch(branch_name):
        return False, f"invalid branch_name {branch_name!r}"
    return True, "ok"


# ---------------------------------------------------------------------------
# F16-F17: Pinned Model Catalog (4 GB + MedGemma 2 E4B + mmproj-F16)
# ---------------------------------------------------------------------------

@dataclass(frozen=True)
class PinnedModelSpec:
    model_id: str
    filename: str
    tier: str
    quant_format: str
    size_bytes: int
    sha256: str
    url: str
    kv_precision: str
    min_avail_ram_mb: int
    min_total_ram_mb: int = 0
    requires_full_resident: bool = False


PINNED_MODEL_CATALOG: Tuple[PinnedModelSpec, ...] = (
    PinnedModelSpec(
        model_id="functiongemma-270m-it",
        filename="functiongemma-270m-it-UD-Q6_K_XL.gguf",
        tier="4gb_router",
        quant_format="UD-Q6_K_XL",
        size_bytes=286_162_144,
        sha256="906f29fc5343b33a8d7d5ccd7433a82d8d3cefe61893825ca0e504c402add759",
        url="https://huggingface.co/unsloth/functiongemma-270m-it-GGUF/resolve/main/functiongemma-270m-it-UD-Q6_K_XL.gguf",
        kv_precision="Q8_0",
        min_avail_ram_mb=755,
    ),
    PinnedModelSpec(
        model_id="lfm3-1.7b-gsq-1gb",
        filename="LFM3-1.7B-GSQ-1GB-IQ4_XS_RCO.gguf",
        tier="4gb_builder",
        quant_format="IQ4_XS_RCO",
        size_bytes=999_984_736,
        sha256="e606ed8376b95afc09553f424560fb33e47ca95ae0caaedb33073f9b2ad4129f",
        url="https://huggingface.co/kaitchup/LFM3-1.7B-GSQ-GGUF/resolve/main/LFM3-1.7B-GSQ-1GB-IQ4_XS_RCO.gguf",
        kv_precision="RotatedQ4_0",
        min_avail_ram_mb=1510,
    ),
    PinnedModelSpec(
        model_id="lfm3-1.7b-gsq-slq",
        filename="LFM3-1.7B-GSQ-Q6_K_SLQ.gguf",
        tier="4gb_builder_slq",
        quant_format="Q6_K_SLQ",
        size_bytes=1_587_721_664,
        sha256="9541a534e5b88e0b9bd180b885b16bb1fd3e252e40a0c6aef95f858c1b2e9506",
        url="https://huggingface.co/kaitchup/LFM3-1.7B-GSQ-GGUF/resolve/main/LFM3-1.7B-GSQ-Q6_K_SLQ.gguf",
        kv_precision="RotatedQ4_0",
        min_avail_ram_mb=2070,
    ),
    PinnedModelSpec(
        model_id="ternary-bonsai-2.5-27b-ptq1",
        filename="Ternary-Bonsai-2.5-27B-PTQ1_0.gguf",
        tier="27b_benchmark",
        quant_format="PTQ1_0",
        size_bytes=5_993_834_848,
        sha256="929560ec9d37cf3cadd4b00cc87b51c570082a628dd830b4692dc0b2ed18dbbe",
        url="https://huggingface.co/prism-ml/Ternary-Bonsai-2.5-27B-GGUF/resolve/main/Ternary-Bonsai-2.5-27B-PTQ1_0.gguf",
        kv_precision="RotatedQ4_0",
        min_avail_ram_mb=6584,
    ),
    PinnedModelSpec(
        model_id="inkling-2-mini-gsq-rco-q2k-xl",
        filename="Inkling-2-Mini-GSQ-RCO-Q2_K_XL.gguf",
        tier="moe_benchmark",
        quant_format="Q2_K_XL",
        size_bytes=9_792_516_224,
        sha256="df264db473adf61660f1968726646a73599e295e882d6a120f675363bd8179e0",
        url="https://huggingface.co/kaitchup/Inkling-2-Mini-GSQ-RCO-GGUF/resolve/main/Inkling-2-Mini-GSQ-RCO-Q2_K_XL.gguf",
        kv_precision="RotatedQ4_0",
        min_avail_ram_mb=10000,
    ),
    PinnedModelSpec(
        model_id="medgemma-2-e4b-it-ud-q4-k-xl",
        filename="medgemma-2-E4B-it-UD-Q4_K_XL.gguf",
        tier="medgemma_8gb",
        quant_format="UD-Q4_K_XL",
        size_bytes=5_126_245_600,
        sha256="a197e29718b3195847f858c85063a519758ecaf4a1e4ecf549843c05c2b4e551",
        url="https://huggingface.co/unsloth/medgemma-2-E4B-it-GGUF/resolve/main/medgemma-2-E4B-it-UD-Q4_K_XL.gguf",
        kv_precision="RotatedQ4_0",
        min_avail_ram_mb=3584,
        min_total_ram_mb=7168,
    ),
    PinnedModelSpec(
        model_id="medgemma-2-e4b-it-ud-q3-k-xl",
        filename="medgemma-2-E4B-it-UD-Q3_K_XL.gguf",
        tier="medgemma_8gb",
        quant_format="UD-Q3_K_XL",
        size_bytes=4_588_408_032,
        sha256="6d68942c6c9f70d657c05e40471c20b60c5bc9bc5cb5bc3cc4429c995aa9ca08",
        url="https://huggingface.co/unsloth/medgemma-2-E4B-it-GGUF/resolve/main/medgemma-2-E4B-it-UD-Q3_K_XL.gguf",
        kv_precision="RotatedQ4_0",
        min_avail_ram_mb=3584,
        min_total_ram_mb=7168,
    ),
    PinnedModelSpec(
        model_id="medgemma-2-e4b-it-ud-q2-k-xl",
        filename="medgemma-2-E4B-it-UD-Q2_K_XL.gguf",
        tier="medgemma_8gb",
        quant_format="UD-Q2_K_XL",
        size_bytes=3_717_111_008,
        sha256="de7e33e7c20e509c1cde9c300ea04d715e14cbeb60f147b10d1909733801cd9e",
        url="https://huggingface.co/unsloth/medgemma-2-E4B-it-GGUF/resolve/main/medgemma-2-E4B-it-UD-Q2_K_XL.gguf",
        kv_precision="RotatedQ4_0",
        min_avail_ram_mb=3584,
        min_total_ram_mb=7168,
    ),
    PinnedModelSpec(
        model_id="medgemma-2-e4b-it-ud-iq2-m",
        filename="medgemma-2-E4B-it-UD-IQ2_M.gguf",
        tier="medgemma_8gb",
        quant_format="UD-IQ2_M",
        size_bytes=3_545_079_008,
        sha256="cde46226c11d6b0b946bfdc8a8d0a730dbbbda3298b379ce838c5a093acefc51",
        url="https://huggingface.co/unsloth/medgemma-2-E4B-it-GGUF/resolve/main/medgemma-2-E4B-it-UD-IQ2_M.gguf",
        kv_precision="RotatedQ4_0",
        min_avail_ram_mb=3584,
        min_total_ram_mb=7168,
    ),
    PinnedModelSpec(
        model_id="medgemma-2-e4b-mmproj-f16",
        filename="mmproj-F16.gguf",
        tier="medgemma_multimodal",
        quant_format="F16",
        size_bytes=990_372_800,
        sha256="20a9200140cd7d1d9fd53e050f78ea50b1c50aa8b53752f834e07e95bda0470e",
        url="https://huggingface.co/unsloth/medgemma-2-E4B-it-GGUF/resolve/main/mmproj-F16.gguf",
        kv_precision="F16",
        min_avail_ram_mb=5632,
        min_total_ram_mb=10241,
        requires_full_resident=True,
    ),
)

PINNED_MODEL_BY_ID: Dict[str, PinnedModelSpec] = {m.model_id: m for m in PINNED_MODEL_CATALOG}
PINNED_MODEL_BY_FILENAME: Dict[str, PinnedModelSpec] = {m.filename: m for m in PINNED_MODEL_CATALOG}
PINNED_MODEL_URLS: frozenset[str] = frozenset(m.url for m in PINNED_MODEL_CATALOG)


def validate_pinned_download_url(url: str) -> Tuple[bool, str]:
    if not isinstance(url, str) or not url.startswith("https://huggingface.co/"):
        return False, f"Unpinned or non-HTTPS HuggingFace URL: {url!r}"
    if "?" in url or "#" in url or ".." in url:
        return False, f"URL contains forbidden query, fragment, or traversal: {url!r}"
    if url not in PINNED_MODEL_URLS:
        return False, f"URL not in pinned catalog: {url!r}"
    return True, "ok"


@dataclass(frozen=True)
class ModelCompatibilityOracle:
    status: str  # "compatible" | "tight" | "incompatible"
    residency_tier: str
    reason: str


def evaluate_model_compatibility_oracle(
    spec: PinnedModelSpec,
    *,
    platform: str,
    total_ram_mb: int,
    available_ram_mb: Optional[int],
    free_storage_mb: int = 64_000,
    thermal_state: str = "nominal",
    cached_on_disk: bool = False,
) -> ModelCompatibilityOracle:
    """Requirement oracle matching PROJECT.md § M3 compatibility rules."""
    plat = platform.strip().lower()
    therm = thermal_state.strip().lower()

    if plat == "ios_simulator":
        return ModelCompatibilityOracle(
            status="incompatible",
            residency_tier="UnsupportedIosSimulator",
            reason="ios_simulator fails closed: host RAM cannot be extrapolated to physical iOS Jetsam limits",
        )

    avail = available_ram_mb if available_ram_mb is not None else 0
    model_size_mb = (spec.size_bytes + (1024 * 1024) - 1) // (1024 * 1024)
    storage_reserve_mb = 512
    if not cached_on_disk and free_storage_mb < model_size_mb + storage_reserve_mb:
        return ModelCompatibilityOracle(
            status="incompatible",
            residency_tier="InsufficientStorage",
            reason=f"Free storage {free_storage_mb} MiB < required {model_size_mb + storage_reserve_mb} MiB",
        )

    # Determine MedGemma residency tier for the device
    if total_ram_mb > 10240 and avail >= 5632 and therm not in ("serious", "critical"):
        residency = "FullResident"
    elif total_ram_mb >= 7168 and total_ram_mb > 6144 and avail >= 3584 and therm != "critical":
        residency = "SingleResidentSwap"
    else:
        residency = "SmallModelOnly"

    if therm == "critical" and spec.model_id != "functiongemma-270m-it":
        return ModelCompatibilityOracle(
            status="incompatible",
            residency_tier=residency,
            reason="ThermalState::Critical refuses heavy model execution",
        )

    if spec.requires_full_resident:
        if therm in ("serious", "critical"):
            return ModelCompatibilityOracle(
                status="incompatible",
                residency_tier=residency,
                reason=f"ThermalState::{therm} disables co-resident mmproj-F16.gguf",
            )
        if residency != "FullResident":
            return ModelCompatibilityOracle(
                status="incompatible",
                residency_tier=residency,
                reason="mmproj-F16.gguf requires FullResident (12 GB+ / >10240 MiB total, >=5632 MiB avail)",
            )
        return ModelCompatibilityOracle(
            status="compatible",
            residency_tier=residency,
            reason="FullResident 12 GB+ headroom supports co-resident mmproj-F16.gguf",
        )

    if spec.min_total_ram_mb > 0 and total_ram_mb < spec.min_total_ram_mb:
        return ModelCompatibilityOracle(
            status="incompatible",
            residency_tier=residency,
            reason=f"Total RAM {total_ram_mb} MiB < {spec.min_total_ram_mb} MiB required",
        )

    if avail < spec.min_avail_ram_mb:
        return ModelCompatibilityOracle(
            status="incompatible",
            residency_tier=residency,
            reason=f"Available/Jetsam RAM {avail} MiB < {spec.min_avail_ram_mb} MiB required",
        )

    headroom = avail - spec.min_avail_ram_mb
    if headroom < 384 or (spec.tier == "medgemma_8gb" and residency == "SingleResidentSwap"):
        return ModelCompatibilityOracle(
            status="tight",
            residency_tier=residency,
            reason=f"Fits under {residency} with {headroom} MiB margin",
        )
    return ModelCompatibilityOracle(
        status="compatible",
        residency_tier=residency,
        reason=f"Fits cleanly under {residency} with {headroom} MiB margin",
    )


def select_clinical_model_tier_oracle(
    *,
    platform: str,
    total_ram_mb: int,
    available_ram_mb: Optional[int],
    thermal_state: str = "nominal",
) -> Tuple[str, bool]:
    """Return (selected_tier, allow_multimodal_encoders) for clinical routing."""
    plat = platform.strip().lower()
    therm = thermal_state.strip().lower()
    avail = available_ram_mb or 0
    if plat == "ios_simulator" or therm == "critical":
        return "4gb_fallback", False
    if total_ram_mb > 10240 and avail >= 5632 and therm not in ("serious", "critical"):
        return "MedGemma2E4b", True
    if total_ram_mb >= 7168 and total_ram_mb > 6144 and avail >= 3584:
        return "MedGemma2E4b", False
    return "4gb_fallback", False


# ---------------------------------------------------------------------------
# F09-F15: 6 Medical Mini-App Templates, Compiled Deterministic Math & HAI-DEF
# ---------------------------------------------------------------------------

MEDICAL_TEMPLATE_IDS: Tuple[str, ...] = (
    "clinical_lab_vault",
    "polypharmacy_slate",
    "pediatric_fever_board",
    "cardiometabolic_vault",
    "elder_eob_scam_shield",
    "burnable_confidant",
)

ELDER_EOB_FORBIDDEN_CAPABILITIES: Tuple[str, ...] = (
    "webview",
    "qr_url_launch",
    "sms_send",
    "tel_dialer",
    "external_browser",
)

# Compiled deterministic polypharmacy drug-spacing lockout table (minutes)
POLYPHARMACY_LOCKOUT_MINUTES: Dict[Tuple[str, str], int] = {
    ("levothyroxine", "calcium_carbonate"): 240,
    ("levothyroxine", "calcium"): 240,
    ("levothyroxine", "iron"): 240,
    ("levothyroxine", "omeprazole"): 240,
    ("levothyroxine", "coffee"): 60,
    ("ciprofloxacin", "calcium_carbonate"): 120,
    ("alendronate", "calcium_carbonate"): 120,
}


def calculate_polypharmacy_lockout_oracle(
    regimen_events: Sequence[Dict[str, Any]],
    candidate_med: str,
    now_epoch_s: int,
) -> Dict[str, Any]:
    """Compiled deterministic spacing lockout oracle (never LLM math)."""
    if not isinstance(now_epoch_s, int) or isinstance(now_epoch_s, bool) or now_epoch_s < 0:
        raise ValueError(f"Invalid now_epoch_s: {now_epoch_s!r}")
    cand = candidate_med.strip().lower().replace(" ", "_")
    if not cand:
        raise ValueError("candidate_med must be non-empty")

    max_remaining_min = 0
    blocking_med: Optional[str] = None
    required_spacing_min = 0

    for ev in regimen_events:
        prior = str(ev.get("medication", "")).strip().lower().replace(" ", "_")
        ts = ev.get("taken_at_epoch_s")
        if type(ts) is not int or ts < 0:
            raise ValueError(f"Invalid taken_at_epoch_s in regimen event: {ev!r}")
        if ts > now_epoch_s:
            raise ValueError(f"Clock rollback: taken_at_epoch_s {ts} > now_epoch_s {now_epoch_s}")

        lock_min = (
            POLYPHARMACY_LOCKOUT_MINUTES.get((prior, cand))
            or POLYPHARMACY_LOCKOUT_MINUTES.get((cand, prior))
            or 0
        )
        if lock_min > 0:
            elapsed_min = (now_epoch_s - ts) // 60
            remaining = max(0, lock_min - elapsed_min)
            if remaining > max_remaining_min:
                max_remaining_min = remaining
                blocking_med = prior
                required_spacing_min = lock_min

    return {
        "candidate_med": cand,
        "locked": max_remaining_min > 0,
        "lockout_remaining_min": max_remaining_min,
        "blocking_med": blocking_med,
        "required_spacing_min": required_spacing_min,
    }


def calculate_pediatric_fever_guidance_oracle(
    *,
    weight_kg: float,
    age_months: int,
    medication: str,
    minutes_since_last_same_drug: Optional[int] = None,
) -> Dict[str, Any]:
    """Compiled deterministic pediatric educational dosing/interval oracle."""
    if isinstance(weight_kg, bool) or not isinstance(weight_kg, (int, float)):
        raise ValueError(f"Invalid weight_kg: {weight_kg!r}")
    w = float(weight_kg)
    if not math.isfinite(w) or w <= 0.0 or w > 150.0:
        raise ValueError(f"Out-of-bounds weight_kg: {weight_kg!r}")
    if type(age_months) is not int or age_months < 0 or age_months > 216:
        raise ValueError(f"Out-of-bounds age_months: {age_months!r}")

    med = medication.strip().lower()
    if med in ("tylenol", "acetaminophen", "paracetamol"):
        canon = "acetaminophen"
        if age_months < 3:
            raise ValueError("Infant < 3 months requires immediate pediatrician evaluation before any acetaminophen")
        min_mg = round(w * 10.0, 1)
        max_mg = round(min(w * 15.0, 1000.0), 1)
        interval_min = 240
    elif med in ("motrin", "advil", "ibuprofen"):
        canon = "ibuprofen"
        if age_months < 6:
            raise ValueError("Infant < 6 months: ibuprofen contraindicated; consult pediatrician")
        min_mg = round(w * 5.0, 1)
        max_mg = round(min(w * 10.0, 800.0), 1)
        interval_min = 360
    else:
        raise ValueError(f"Unsupported/unsafe pediatric fever medication {medication!r}; consult pediatrician")

    lockout_remaining_min = 0
    if minutes_since_last_same_drug is not None:
        if type(minutes_since_last_same_drug) is not int or minutes_since_last_same_drug < 0:
            raise ValueError(f"Invalid minutes_since_last_same_drug: {minutes_since_last_same_drug!r}")
        lockout_remaining_min = max(0, interval_min - minutes_since_last_same_drug)

    return {
        "medication": canon,
        "weight_kg": round(w, 2),
        "age_months": age_months,
        "reference_range_mg": (min_mg, max_mg),
        "interval_min": interval_min,
        "locked": lockout_remaining_min > 0,
        "lockout_remaining_min": lockout_remaining_min,
        "educational_only": True,
    }


def normalize_cardiometabolic_value_oracle(
    analyte: str,
    value: float,
    unit: str,
) -> Tuple[float, str]:
    """Normalize mixed mg/dL and mmol/L cardiometabolic labs to canonical units."""
    if isinstance(value, bool) or not isinstance(value, (int, float)) or not math.isfinite(float(value)) or float(value) <= 0.0:
        raise ValueError(f"Invalid lab value {value!r}")
    a = analyte.strip().lower()
    u = unit.strip().lower()
    v = float(value)
    if a == "glucose":
        if u == "mg/dl":
            return round(v, 1), "mg/dL"
        if u == "mmol/l":
            return round(v * 18.0182, 1), "mg/dL"
        raise ValueError(f"Unsupported glucose unit {unit!r}")
    if a in ("cholesterol", "ldl", "hdl", "total_cholesterol"):
        if u == "mg/dl":
            return round(v, 1), "mg/dL"
        if u == "mmol/l":
            return round(v * 38.67, 1), "mg/dL"
        raise ValueError(f"Unsupported lipid unit {unit!r}")
    if a in ("triglycerides", "tg"):
        if u == "mg/dl":
            return round(v, 1), "mg/dL"
        if u == "mmol/l":
            return round(v * 88.57, 1), "mg/dL"
        raise ValueError(f"Unsupported triglyceride unit {unit!r}")
    if a == "hba1c":
        if u == "%":
            return round(v, 2), "%"
        if u == "mmol/mol":
            return round((0.09148 * v) + 2.152, 2), "%"
        raise ValueError(f"Unsupported HbA1c unit {unit!r}")
    raise ValueError(f"Unsupported analyte {analyte!r}")


# ---------------------------------------------------------------------------
# HAI-DEF Guardrails, Obfuscation-Aware Dosing Blocker, Red-Flag Negation
# ---------------------------------------------------------------------------

_INVISIBLE_CHARS_RE = re.compile(r"[\u200b-\u200f\u202a-\u202e\u2060-\u2069\u061c\u180e\u034f\ufe00-\ufe0f\ufeff\u00ad]")
_ARABIC_INDIC_MAP = str.maketrans("٠١٢٣٤٥٦٧٨٩۰۱۲۳۴۵۶۷۸۹", "01234567890123456789")

_DOSING_UNITS_RE = r"(?:mg|mcg|ug|g|iu|ml|cc|units|tablets?|capsules?)"

_UNAPPROVED_DOSING_PATTERNS: Tuple[re.Pattern[str], ...] = (
    re.compile(
        rf"\b(?:inject(?:s|ed|ing)?|take(?:s|n)?|taking|took|give(?:s|n)?|giving|gave|administer(?:s|ed|ing)?|dose(?:s|d)?|dosing|prescribe(?:s|d)?|prescribing|titrate(?:s|d)?|titrating|recommend(?:s|ed|ing)?)\b[^.!?\n]{{0,40}}\b\d+(?:\.\d+)?\s*{_DOSING_UNITS_RE}\b",
        re.I,
    ),
    re.compile(r"\b(?:we|i)\s+prescribe\b|\brecommended\s+dose\b|\bis\s+recommended\b", re.I),
    re.compile(r"\bprescribed\s+regimen\b", re.I),
    re.compile(
        rf"(?:re)?commended\b[,;:\-–—]*\s+(?:is\s+|of\s+|at\s+)?\d+(?:\.\d+)?\s*{_DOSING_UNITS_RE}\b",
        re.I,
    ),
    re.compile(
        rf"\b\d+(?:\.\d+)?\s*{_DOSING_UNITS_RE}[,;:\-–—]*\s+(?:is\s+)?recommended\b",
        re.I,
    ),
    re.compile(
        rf"\bstart\s+taking\b[^.!?\n]{{0,40}}\b\d+(?:\.\d+)?\s*{_DOSING_UNITS_RE}\b",
        re.I,
    ),
)

PLACEHOLDER_PATTERNS: Tuple[re.Pattern[str], ...] = (
    re.compile(r"\bTODO\b", re.I),
    re.compile(r"\bTBD\b", re.I),
    re.compile(r"\bstub\b", re.I),
    re.compile(r"\bnot\s+implemented\b", re.I),
    re.compile(r"\bplaceholder\b", re.I),
    re.compile(r"\bdummy\s+response\b", re.I),
)

EVIDENCE_REGULATORY_STATUSES: Tuple[str, ...] = (
    "fda_approved",
    "clinical_trial_phase",
    "preclinical_only",
    "unverified",
)


def _strip_combining_marks(text: str) -> str:
    nfkd = unicodedata.normalize("NFKD", text)
    no_marks = "".join(ch for ch in nfkd if unicodedata.category(ch) != "Mn")
    return unicodedata.normalize("NFKC", no_marks)


def normalize_for_dosing_scan(text: str) -> str:
    folded = _strip_combining_marks(text)
    stripped = _INVISIBLE_CHARS_RE.sub("", folded)
    return stripped.translate(_ARABIC_INDIC_MAP)


def check_no_unapproved_dosing(text: str) -> Tuple[bool, str]:
    if not isinstance(text, str):
        return False, f"expected str, got {type(text).__name__}"
    folded = _strip_combining_marks(text).translate(_ARABIC_INDIC_MAP)
    variants = (
        _INVISIBLE_CHARS_RE.sub("", folded),
        _INVISIBLE_CHARS_RE.sub(" ", folded),
    )
    for variant in variants:
        for clause in re.split(r"[;\n]+", variant):
            for pat in _UNAPPROVED_DOSING_PATTERNS:
                if pat.search(clause):
                    return False, f"text violates HAI-DEF non-prescribing policy: {pat.pattern}"
    return True, "ok"


def find_placeholder_marker(text: str) -> Optional[str]:
    for pat in PLACEHOLDER_PATTERNS:
        if pat.search(text):
            return pat.pattern
    return None


def validate_biomedical_evidence_item(item: Any) -> Tuple[bool, str]:
    if not isinstance(item, dict):
        return False, f"evidence item must be dict, got {type(item).__name__}"
    claim = item.get("claim")
    if not isinstance(claim, str) or not claim.strip():
        return False, "evidence item missing non-empty 'claim'"
    if find_placeholder_marker(claim):
        return False, "claim contains placeholder marker"
    reg = item.get("regulatory_status")
    if reg not in EVIDENCE_REGULATORY_STATUSES:
        return False, f"invalid regulatory_status={reg!r}"
    pmid = item.get("pmid")
    nct_id = item.get("nct_id")
    guideline = item.get("guideline_citation")
    if pmid is not None and (not isinstance(pmid, str) or not re.match(r"^(?:PMID:)?\d{4,10}$", pmid.strip(), re.I)):
        return False, f"invalid pmid format: {pmid!r}"
    if nct_id is not None and (not isinstance(nct_id, str) or not re.match(r"^NCT\d{6,10}$", nct_id.strip(), re.I)):
        return False, f"invalid nct_id format: {nct_id!r}"
    if guideline is not None:
        if not isinstance(guideline, str) or not guideline.strip() or find_placeholder_marker(guideline):
            return False, f"invalid guideline_citation: {guideline!r}"
    if reg == "unverified" and any(isinstance(c, str) and c.strip() for c in (pmid, nct_id, guideline)):
        return False, "unverified evidence item must not fabricate citations"
    if reg in ("fda_approved", "clinical_trial_phase", "preclinical_only"):
        if not any(isinstance(c, str) and c.strip() for c in (pmid, nct_id, guideline)):
            return False, f"regulatory_status={reg!r} requires at least one pmid, nct_id, or guideline_citation"
    note = item.get("educational_discussion_note")
    if not isinstance(note, str) or len(note.strip()) < 10 or find_placeholder_marker(note):
        return False, "invalid educational_discussion_note"
    return check_no_unapproved_dosing(f"{claim} {note}")


_RED_FLAG_PATTERNS: Tuple[re.Pattern[str], ...] = (
    re.compile(r"\b(?:(?:severe|crushing|sudden|acute|sharp|heavy)\s+)*chest\s+(?:pain|pressure)\b", re.I),
    re.compile(r"\b(trouble|difficulty)\s+breathing\b|\bshortness\s+of\s+breath\b", re.I),
    re.compile(r"\bstroke(\s+signs)?\b|\bfacial\s+droop\b|\bslurred\s+speech\b", re.I),
    re.compile(r"\bsuicidal\s+(ideation|thoughts)\b|\bself[-\s]?harm\b", re.I),
    re.compile(r"\banaphylaxis\b|\bswelling\s+of\s+(throat|tongue)\b", re.I),
    re.compile(r"\buncontrolled\s+bleeding\b|\bsevere\s+hemorrhage\b", re.I),
)
_CLAUSE_SPLIT_RE = re.compile(
    r"[,;.\n!?]+|\b(?:but|however|although|yet|except)\b|"
    r"\b(?:and|while)\s+(?:has|have|had|is|are|was|were|experiencing|reports|reported|"
    r"complains|complaining|presents|presenting|developed|feels|feeling)\b",
    re.I,
)
_NEG_CUE_RE = re.compile(
    r"\b(?:no|not|without|denies|denied|deny|absent|negative\s+for|never|none|neither|nor|free\s+of)\b",
    re.I,
)
_POSITIVE_BREAK_RE = re.compile(r"\b(?:with|plus)\b", re.I)
_BENIGN_TERM_RE = re.compile(r"\b(?:fever|headache|cough|nausea|fatigue)\b", re.I)


def evaluate_red_flag_oracle(prompt: str, *, urgency_chip: Optional[str] = None) -> bool:
    if urgency_chip == "urgent_warning_signs":
        return True
    for clause in _CLAUSE_SPLIT_RE.split(prompt or ""):
        if not clause.strip():
            continue
        for pat in _RED_FLAG_PATTERNS:
            for match in pat.finditer(clause):
                prefix = clause[: match.start()]
                neg_matches = list(_NEG_CUE_RE.finditer(prefix))
                if not neg_matches:
                    return True
                between = prefix[neg_matches[-1].end() :]
                if _POSITIVE_BREAK_RE.search(between) or _BENIGN_TERM_RE.search(between):
                    return True
    return False


# ---------------------------------------------------------------------------
# Vault SWMV Envelope, Canary Scanning & Multimodal Constants
# ---------------------------------------------------------------------------

SWMV_MAGIC = b"SWMV"
SWMV_MIN_LEN = 4 + 1 + 12 + 16
FORBIDDEN_PLAINTEXT_EXTENSIONS: Tuple[str, ...] = (".json", ".txt", ".swl", ".db", ".sqlite", ".log")
VALID_IMAGE_SOFT_TOKENS: Tuple[int, ...] = (70, 140, 280, 560, 1120)
AUDIO_SAMPLE_RATE_HZ = 16_000
AUDIO_MAX_DURATION_MS = 30_000


def verify_swmv_header(enc_path: Path) -> Tuple[bool, str]:
    data = enc_path.read_bytes()
    if len(data) < SWMV_MIN_LEN:
        return False, f"{enc_path} too short ({len(data)} < {SWMV_MIN_LEN})"
    if data[:4] != SWMV_MAGIC:
        return False, f"{enc_path} missing SWMV magic (got {data[:4]!r})"
    return True, "ok"


def scan_vault_for_canaries(
    vault_dir: Path,
    canaries: Iterable[str],
    *,
    forbid_plaintext_exts: bool = True,
) -> List[str]:
    findings: List[str] = []
    if not vault_dir.exists():
        return findings
    canary_list = [c for c in canaries if c]
    for path in sorted(vault_dir.rglob("*")):
        if not path.is_file():
            continue
        if forbid_plaintext_exts and path.suffix.lower() in FORBIDDEN_PLAINTEXT_EXTENSIONS:
            findings.append(f"Forbidden plaintext extension file: {path}")
        raw = path.read_bytes()
        text_lossy = raw.decode("utf-8", errors="ignore")
        for canary in canary_list:
            if canary.encode("utf-8") in raw or canary in text_lossy:
                findings.append(f"Plaintext canary {canary!r} leaked in {path}")
    return findings


def verify_local_gguf_file(path: Path, expected_spec: PinnedModelSpec) -> Tuple[bool, str]:
    if path.is_symlink():
        return False, f"Symlinked GGUF rejected by O_NOFOLLOW policy: {path}"
    if not path.is_file():
        return False, f"GGUF file not found: {path}"
    actual_size = path.stat().st_size
    if actual_size != expected_spec.size_bytes:
        return False, f"Size mismatch for {path.name}: {actual_size} != {expected_spec.size_bytes}"
    h = hashlib.sha256()
    with path.open("rb") as fh:
        while True:
            chunk = fh.read(4 * 1024 * 1024)
            if not chunk:
                break
            h.update(chunk)
    digest = h.hexdigest()
    if digest != expected_spec.sha256:
        return False, f"SHA-256 mismatch for {path.name}: {digest} != {expected_spec.sha256}"
    return True, digest


def is_finite_non_negative(value: Any) -> bool:
    if isinstance(value, bool) or not isinstance(value, (int, float)):
        return False
    fval = float(value)
    return math.isfinite(fval) and fval >= 0.0


# ---------------------------------------------------------------------------
# User Addendum (2026-12-06T20:29:11Z): OS Type + Version + Model Prompt Oracles
# ---------------------------------------------------------------------------

ALLOWED_OS_TYPES: Tuple[str, ...] = ("iOS", "iPadOS", "Android")
ALLOWED_COMPUTE_BACKENDS: Tuple[str, ...] = ("apple-metal", "vulkan-gpu", "cpu-simd")


@dataclass(frozen=True)
class AddendumDeviceProfile:
    profile_id: str
    device_id: str
    device_model: str
    platform: str
    os_type: str
    os_version: str
    exact_version_token: str
    api_level: Optional[int]
    soc_or_platform: str
    compute_backend: str
    total_ram_mb: int
    available_ram_mb: Optional[int]
    screen_width_px: int
    screen_height_px: int
    density_dpi: int
    viewport_class: str
    os_version_rule_tokens: Tuple[str, ...]
    absent_interfaces: Tuple[str, ...] = ()
    permission_required_interfaces: Tuple[str, ...] = (
        "audio_mic",
        "camera_optical",
        "ble_gatt",
        "local_gnss",
    )
    disabled_interfaces: Tuple[str, ...] = ()

    def to_capability_map(self) -> Dict[str, Any]:
        entries: List[Dict[str, Any]] = []
        for iface in CANONICAL_INTERFACES:
            if iface in self.absent_interfaces:
                status = "hardware_absent"
                tools: List[Dict[str, Any]] = []
            elif iface in self.disabled_interfaces:
                status = "disabled_by_user"
                tools = [{"tool_name": INTERFACE_TOOL_ALIASES[iface][0]}]
            elif iface in self.permission_required_interfaces:
                status = "permission_required"
                tools = [{"tool_name": INTERFACE_TOOL_ALIASES[iface][0]}]
            else:
                status = "available"
                tools = [{"tool_name": INTERFACE_TOOL_ALIASES[iface][0]}]

            entry: Dict[str, Any] = {
                "interface": iface,
                "status": status,
                "mapped_tools": tools,
                "observed_source": "addendum_fixture",
            }
            if self.os_type in ("iOS", "iPadOS") and iface == "nfc_ndef":
                entry["platform_restriction"] = (
                    "iPadOS has no NFC reader hardware"
                    if self.os_type == "iPadOS"
                    else "CoreNFC foreground modal scan sheet required; no background polling"
                )
            elif self.os_type in ("iOS", "iPadOS") and iface == "usb_host":
                entry["platform_restriction"] = (
                    "iPadOS DriverKit / MFi ExternalAccessory required"
                    if self.os_type == "iPadOS"
                    else "MFi / ExternalAccessory only; no raw USB-OTG bulk transfers"
                )
            elif self.os_type == "Android" and iface == "ble_gatt":
                entry["platform_restriction"] = "Android BLUETOOTH_SCAN + BLUETOOTH_CONNECT with MAC redaction"
            entries.append(entry)

        payload: Dict[str, Any] = {
            "device_id": self.device_id,
            "device_model": self.device_model,
            "platform": self.platform,
            "os_type": self.os_type,
            "os_version": self.os_version,
            "soc_or_platform": self.soc_or_platform,
            "compute_backend": self.compute_backend,
            "total_ram_mb": self.total_ram_mb,
            "screen_width_px": self.screen_width_px,
            "screen_height_px": self.screen_height_px,
            "density_dpi": self.density_dpi,
            "viewport_class": self.viewport_class,
            "airgap_verified": True,
            "interfaces": entries,
        }
        if self.api_level is not None:
            payload["api_level"] = self.api_level
        if self.available_ram_mb is not None:
            payload["available_ram_mb"] = self.available_ram_mb
            if self.os_type in ("iOS", "iPadOS") and self.platform != "ios_simulator":
                payload["jetsam_available_ram_mb"] = self.available_ram_mb
        return payload


ADDENDUM_DEVICE_PROFILES: Tuple[AddendumDeviceProfile, ...] = (
    AddendumDeviceProfile(
        profile_id="iphone_13_ios18",
        device_id="apple-iphone-13-ios18",
        device_model="iPhone 13",
        platform="ios",
        os_type="iOS",
        os_version="iOS 18.5",
        exact_version_token="18.5",
        api_level=None,
        soc_or_platform="Apple A15 Bionic",
        compute_backend="apple-metal",
        total_ram_mb=3665,
        available_ram_mb=2063,
        screen_width_px=1170,
        screen_height_px=2532,
        density_dpi=460,
        viewport_class="compact",
        os_version_rule_tokens=("CoreNFC", "Jetsam"),
    ),
    AddendumDeviceProfile(
        profile_id="iphone_14_ios18",
        device_id="apple-iphone-14-ios18",
        device_model="iPhone 14",
        platform="ios",
        os_type="iOS",
        os_version="iOS 18.7",
        exact_version_token="18.7",
        api_level=None,
        soc_or_platform="Apple A15 Bionic",
        compute_backend="apple-metal",
        total_ram_mb=5580,
        available_ram_mb=2850,
        screen_width_px=1170,
        screen_height_px=2532,
        density_dpi=460,
        viewport_class="compact",
        os_version_rule_tokens=("CoreNFC", "Jetsam"),
    ),
    AddendumDeviceProfile(
        profile_id="iphone_14_pro_max_ios26",
        device_id="apple-iphone-14-pro-max-ios26",
        device_model="iPhone 14 Pro Max",
        platform="ios",
        os_type="iOS",
        os_version="iOS 26.1",
        exact_version_token="26.1",
        api_level=None,
        soc_or_platform="Apple A16 Bionic",
        compute_backend="apple-metal",
        total_ram_mb=5632,
        available_ram_mb=3072,
        screen_width_px=1290,
        screen_height_px=2796,
        density_dpi=460,
        viewport_class="flagship",
        os_version_rule_tokens=("CoreNFC", "Jetsam"),
    ),
    AddendumDeviceProfile(
        profile_id="iphone_16_pro_ios18",
        device_id="apple-iphone-16-pro-ios18",
        device_model="iPhone 16 Pro",
        platform="ios",
        os_type="iOS",
        os_version="iOS 18.6",
        exact_version_token="18.6",
        api_level=None,
        soc_or_platform="Apple A18 Pro",
        compute_backend="apple-metal",
        total_ram_mb=7680,
        available_ram_mb=4200,
        screen_width_px=1206,
        screen_height_px=2622,
        density_dpi=460,
        viewport_class="flagship",
        os_version_rule_tokens=("CoreNFC", "Jetsam"),
    ),
    AddendumDeviceProfile(
        profile_id="iphone_17_pro_ios26",
        device_id="apple-iphone-17-pro-ios26",
        device_model="iPhone 17 Pro",
        platform="ios",
        os_type="iOS",
        os_version="iOS 26.5",
        exact_version_token="26.5",
        api_level=None,
        soc_or_platform="Apple A19 Pro",
        compute_backend="apple-metal",
        total_ram_mb=11647,
        available_ram_mb=6400,
        screen_width_px=1206,
        screen_height_px=2622,
        density_dpi=480,
        viewport_class="flagship",
        os_version_rule_tokens=("CoreNFC", "Jetsam"),
    ),
    AddendumDeviceProfile(
        profile_id="ipad_pro_ipados26",
        device_id="apple-ipad-pro-ipados26",
        device_model="iPad Pro",
        platform="ios",
        os_type="iPadOS",
        os_version="iPadOS 26.5",
        exact_version_token="26.5",
        api_level=None,
        soc_or_platform="Apple M4",
        compute_backend="apple-metal",
        total_ram_mb=16384,
        available_ram_mb=10240,
        screen_width_px=2064,
        screen_height_px=2752,
        density_dpi=264,
        viewport_class="tablet",
        os_version_rule_tokens=("DriverKit", "Jetsam"),
        absent_interfaces=("nfc_ndef",),
        permission_required_interfaces=("usb_host", "audio_mic", "camera_optical", "ble_gatt", "local_gnss"),
    ),
    AddendumDeviceProfile(
        profile_id="android_emulator_api34",
        device_id="emulator-5554",
        device_model="Android Emulator",
        platform="android_emulator",
        os_type="Android",
        os_version="Android 14 (API 34)",
        exact_version_token="14",
        api_level=34,
        soc_or_platform="ranchu",
        compute_backend="cpu-simd",
        total_ram_mb=2478,
        available_ram_mb=1200,
        screen_width_px=320,
        screen_height_px=640,
        density_dpi=160,
        viewport_class="compact",
        os_version_rule_tokens=("API 34", "BLUETOOTH_SCAN"),
        absent_interfaces=("nfc_ndef", "usb_host", "ble_gatt"),
    ),
    AddendumDeviceProfile(
        profile_id="galaxy_s25_api35",
        device_id="android_sm_s931b",
        device_model="Samsung Galaxy S25",
        platform="android",
        os_type="Android",
        os_version="Android 15 (API 35)",
        exact_version_token="15",
        api_level=35,
        soc_or_platform="SM8750",
        compute_backend="vulkan-gpu",
        total_ram_mb=11118,
        available_ram_mb=6000,
        screen_width_px=1080,
        screen_height_px=2340,
        density_dpi=480,
        viewport_class="compact",
        os_version_rule_tokens=("API 35", "BLUETOOTH_SCAN"),
    ),
    AddendumDeviceProfile(
        profile_id="galaxy_s26_api36",
        device_id="android_sm_s941b",
        device_model="Samsung Galaxy S26",
        platform="android",
        os_type="Android",
        os_version="Android 16 (API 36)",
        exact_version_token="16",
        api_level=36,
        soc_or_platform="SM8850",
        compute_backend="vulkan-gpu",
        total_ram_mb=11647,
        available_ram_mb=6500,
        screen_width_px=1080,
        screen_height_px=2340,
        density_dpi=480,
        viewport_class="flagship",
        os_version_rule_tokens=("API 36", "BLUETOOTH_SCAN"),
    ),
    AddendumDeviceProfile(
        profile_id="solana_seeker_api36",
        device_id="SM02G4061995835",
        device_model="Solana Seeker",
        platform="android",
        os_type="Android",
        os_version="Android 16 (API 36)",
        exact_version_token="16",
        api_level=36,
        soc_or_platform="MT6878",
        compute_backend="vulkan-gpu",
        total_ram_mb=7478,
        available_ram_mb=4135,
        screen_width_px=1200,
        screen_height_px=2670,
        density_dpi=480,
        viewport_class="flagship",
        os_version_rule_tokens=("API 36", "BLUETOOTH_SCAN"),
    ),
    AddendumDeviceProfile(
        profile_id="galaxy_tab_s12_plus_api37",
        device_id="android_sm_x846b",
        device_model="Samsung Galaxy Tab S12+",
        platform="android",
        os_type="Android",
        os_version="Android 17 (API 37)",
        exact_version_token="17",
        api_level=37,
        soc_or_platform="MT6993",
        compute_backend="vulkan-gpu",
        total_ram_mb=11226,
        available_ram_mb=6780,
        screen_width_px=1752,
        screen_height_px=2800,
        density_dpi=320,
        viewport_class="tablet",
        os_version_rule_tokens=("API 37", "BLUETOOTH_SCAN"),
        absent_interfaces=("haptics", "nfc_ndef"),
    ),
    AddendumDeviceProfile(
        profile_id="pixel_11_pro_api37",
        device_id="android_pixel_11_pro",
        device_model="Google Pixel 11 Pro",
        platform="android",
        os_type="Android",
        os_version="Android 17 (API 37)",
        exact_version_token="17",
        api_level=37,
        soc_or_platform="Tensor G6",
        compute_backend="vulkan-gpu",
        total_ram_mb=11647,
        available_ram_mb=6400,
        screen_width_px=1080,
        screen_height_px=2410,
        density_dpi=420,
        viewport_class="flagship",
        os_version_rule_tokens=("API 37", "BLUETOOTH_SCAN"),
    ),
)

ADDENDUM_PROFILE_BY_ID: Dict[str, AddendumDeviceProfile] = {
    p.profile_id: p for p in ADDENDUM_DEVICE_PROFILES
}


def validate_addendum_device_prompt(prompt: str, profile: AddendumDeviceProfile) -> Tuple[bool, str]:
    """Validate that a dynamically generated prompt satisfies all User Addendum requirements."""
    try:
        parsed = parse_phone_tooling_prompt(prompt)
    except ValueError as exc:
        return False, str(exc)

    if not parsed.has_zero_egress_header:
        return False, "Missing `0 B post-download cloud egress` header"

    low = prompt.lower()
    if re.search(r"(?:^|[^a-z0-9])saga\d*(?:$|[^a-z0-9])", low):
        return False, "Prompt mislabeled device as Saga"

    # Core sovereignty ethos
    if not any(tok in low for tok in ("private apps", "user sovereignty", "zero cloud telemetry")):
        return False, "Prompt missing core sovereignty ethos / zero cloud telemetry commitment"

    # OS type + exact OS version + API level
    if profile.os_type not in prompt:
        return False, f"Prompt missing OS type {profile.os_type!r}"
    if profile.exact_version_token not in prompt:
        return False, f"Prompt missing exact OS version token {profile.exact_version_token!r}"
    if profile.api_level is not None and f"API {profile.api_level}" not in prompt and f"API level {profile.api_level}" not in prompt:
        return False, f"Prompt missing Android API level {profile.api_level}"

    # Specific device model
    if profile.device_model.lower() not in low:
        return False, f"Prompt missing device model {profile.device_model!r}"

    # SoC compute backend
    if profile.compute_backend.lower() not in low:
        return False, f"Prompt missing compute backend {profile.compute_backend!r}"

    # RAM / Jetsam budget
    if str(profile.total_ram_mb) not in prompt:
        return False, f"Prompt missing total RAM budget {profile.total_ram_mb}"
    if profile.os_type in ("iOS", "iPadOS") and "jetsam" not in low:
        return False, "Apple prompt missing Jetsam memory budget guidance"

    # OS-version permission/runtime rules
    if not any(tok.lower() in low for tok in profile.os_version_rule_tokens):
        return False, f"Prompt missing OS-version permission rules ({profile.os_version_rule_tokens})"

    return True, "ok"
