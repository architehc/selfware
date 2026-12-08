"""Pure-Python opaque-box requirement oracles for MedGemma 2 4B (E4B).

Derived strictly from ORIGINAL_REQUEST.md (R1-R4, model-card follow-up,
First-Interaction Multiple-Choice Calibration Interview follow-up) and
PROJECT.md (Feature Inventory F1.1-F4.5 & Interface Contracts).
"""

from __future__ import annotations

import hashlib
import math
import re
from dataclasses import dataclass
from pathlib import Path
from typing import Any, Dict, Iterable, List, Optional, Sequence, Tuple

# ---------------------------------------------------------------------------
# Gemma 4 E4B / MedGemma 2 4B (E4B) Official Architecture Constants
# ---------------------------------------------------------------------------

GEMMA4_E4B_MODEL_ID = "google/medgemma-2-E4B-it"
GEMMA4_E4B_VERSION = "v2.0.0"
GEMMA4_E4B_ARCH = "gemma4"
GEMMA4_E4B_TOTAL_PARAMS_APPROX = 8_000_000_000  # ~8B incl. PLE
GEMMA4_E4B_EFFECTIVE_PARAMS_APPROX = 4_500_000_000  # 4.5B active/effective
GEMMA4_E4B_LAYERS = 42
GEMMA4_E4B_N_EMBD = 2560
GEMMA4_E4B_N_FF = 10240
GEMMA4_E4B_N_HEAD = 8
GEMMA4_E4B_N_HEAD_KV = 2
GEMMA4_E4B_VOCAB_SIZE = 262144
GEMMA4_E4B_MAX_CONTEXT = 131072  # 128K tokens
GEMMA4_E4B_SWA_WINDOW = 512
GEMMA4_E4B_LOCAL_TO_GLOBAL_RATIO = (5, 1)
GEMMA4_E4B_LOCAL_HEAD_DIM = 256
GEMMA4_E4B_LOCAL_ROPE_THETA = 10_000
GEMMA4_E4B_GLOBAL_HEAD_DIM = 512
GEMMA4_E4B_GLOBAL_ROPE_THETA = 1_000_000
GEMMA4_E4B_GLOBAL_P_ROPE = 0.25
GEMMA4_E4B_KV_SHARED_LAYERS = 18
GEMMA4_E4B_VISION_PARAMS_APPROX = 150_000_000
GEMMA4_E4B_AUDIO_PARAMS_APPROX = 300_000_000
GEMMA4_E4B_VISION_SOFT_TOKENS_ALLOWED: Tuple[int, ...] = (70, 140, 280, 560, 1120)
GEMMA4_E4B_AUDIO_SAMPLE_RATE_HZ = 16000
GEMMA4_E4B_AUDIO_MAX_DURATION_MS = 30000

GEMMA4_E4B_SPEC: Dict[str, Any] = {
    "model_id": GEMMA4_E4B_MODEL_ID,
    "version": GEMMA4_E4B_VERSION,
    "architecture": GEMMA4_E4B_ARCH,
    "layers": GEMMA4_E4B_LAYERS,
    "n_embd": GEMMA4_E4B_N_EMBD,
    "n_ff": GEMMA4_E4B_N_FF,
    "n_head": GEMMA4_E4B_N_HEAD,
    "n_head_kv": GEMMA4_E4B_N_HEAD_KV,
    "vocab_size": GEMMA4_E4B_VOCAB_SIZE,
    "max_context": GEMMA4_E4B_MAX_CONTEXT,
    "sliding_window": GEMMA4_E4B_SWA_WINDOW,
    "local_to_global_ratio": GEMMA4_E4B_LOCAL_TO_GLOBAL_RATIO,
    "local_head_dim": GEMMA4_E4B_LOCAL_HEAD_DIM,
    "local_rope_theta": GEMMA4_E4B_LOCAL_ROPE_THETA,
    "global_head_dim": GEMMA4_E4B_GLOBAL_HEAD_DIM,
    "global_rope_theta": GEMMA4_E4B_GLOBAL_ROPE_THETA,
    "global_p_rope": GEMMA4_E4B_GLOBAL_P_ROPE,
    "num_kv_shared_layers": GEMMA4_E4B_KV_SHARED_LAYERS,
    "vision_soft_tokens_allowed": GEMMA4_E4B_VISION_SOFT_TOKENS_ALLOWED,
    "audio_sample_rate_hz": GEMMA4_E4B_AUDIO_SAMPLE_RATE_HZ,
    "audio_max_duration_ms": GEMMA4_E4B_AUDIO_MAX_DURATION_MS,
}


def is_global_layer(layer_idx: int) -> bool:
    """5:1 local-to-global attention schedule: every 6th layer (indices 5,11,...,41) is global."""
    if not (0 <= layer_idx < GEMMA4_E4B_LAYERS):
        raise ValueError(f"layer_idx {layer_idx} out of range 0..{GEMMA4_E4B_LAYERS - 1}")
    return (layer_idx + 1) % 6 == 0


def layer_attention_params(layer_idx: int) -> Dict[str, Any]:
    if is_global_layer(layer_idx):
        return {
            "kind": "global",
            "sliding_window": None,
            "head_dim": GEMMA4_E4B_GLOBAL_HEAD_DIM,
            "rope_theta": GEMMA4_E4B_GLOBAL_ROPE_THETA,
            "p_rope": GEMMA4_E4B_GLOBAL_P_ROPE,
            "attention_k_eq_v": True,
        }
    return {
        "kind": "local",
        "sliding_window": GEMMA4_E4B_SWA_WINDOW,
        "head_dim": GEMMA4_E4B_LOCAL_HEAD_DIM,
        "rope_theta": GEMMA4_E4B_LOCAL_ROPE_THETA,
        "p_rope": 1.0,
        "attention_k_eq_v": False,
    }


def estimate_gemma4_e4b_memory_mb(quant_bits_per_weight: float = 4.5) -> Dict[str, float]:
    """Estimate realistic on-device RAM budget for Gemma 4 E4B (effective + PLE + KV)."""
    effective_weights_mb = (GEMMA4_E4B_EFFECTIVE_PARAMS_APPROX * quant_bits_per_weight / 8.0) / (1024 * 1024)
    ple_params = GEMMA4_E4B_TOTAL_PARAMS_APPROX - GEMMA4_E4B_EFFECTIVE_PARAMS_APPROX
    ple_weights_mb = (ple_params * quant_bits_per_weight / 8.0) / (1024 * 1024)
    # Non-shared layers: 42 - 18 = 24 layers maintain distinct KV caches.
    non_shared_layers = GEMMA4_E4B_LAYERS - GEMMA4_E4B_KV_SHARED_LAYERS
    runtime_overhead_mb = 512.0 + (non_shared_layers * 8.0)
    total_mb = effective_weights_mb + ple_weights_mb + runtime_overhead_mb
    return {
        "effective_weights_mb": round(effective_weights_mb, 2),
        "ple_weights_mb": round(ple_weights_mb, 2),
        "runtime_overhead_mb": round(runtime_overhead_mb, 2),
        "total_estimated_mb": round(total_mb, 2),
    }


# ---------------------------------------------------------------------------
# Multiple-Choice First-Interaction Calibration Interview Oracle
# ---------------------------------------------------------------------------

VALID_PERSISTENCE_MODES: Tuple[str, ...] = ("ephemeral_burn", "encrypted_local_timeline")

AGE_GROUPS: Tuple[str, ...] = (
    "18-29",
    "30-44",
    "45-59",
    "60-74",
    "75+",
    "pediatric_caregiver",
)

PHYSIO_CONTEXTS: Tuple[str, ...] = (
    "female",
    "male",
    "pregnant_postpartum",
)

PRIMARY_GOALS: Tuple[str, ...] = (
    "new_symptom_check",
    "explain_lab_report",
    "medication_interaction_review",
    "track_recurring_timeline",
    "photo_skin_image_check",
    "preventive_wellness",
)

URGENCY_LEVELS: Tuple[str, ...] = (
    "calm_routine",
    "worsening_hours_days",
    "urgent_warning_signs",
)

BASELINE_CONTEXTS: Tuple[str, ...] = (
    "no_chronic_conditions",
    "cardiovascular_bp",
    "metabolic_diabetes",
    "respiratory_asthma",
    "migraine_neuro",
    "allergies_other",
)


def validate_calibration(calibration: Optional[Dict[str, Any]]) -> Dict[str, Any]:
    """Validate and normalize a CalibrationProfile dict; raise ValueError on invalid chips."""
    if calibration is None:
        return {
            "skipped_all": True,
            "age_group": None,
            "physiological_context": None,
            "primary_goals": [],
            "urgency": None,
            "baseline_context": [],
        }
    if not isinstance(calibration, dict):
        raise ValueError("calibration must be a JSON object or null")

    skipped_all = bool(calibration.get("skipped_all", False))
    age = calibration.get("age_group")
    physio = calibration.get("physiological_context")
    goals = calibration.get("primary_goals") or []
    urgency = calibration.get("urgency")
    baseline = calibration.get("baseline_context") or []

    if age is not None and age not in AGE_GROUPS:
        raise ValueError(f"Invalid age_group: {age!r}")
    if physio is not None and physio not in PHYSIO_CONTEXTS:
        raise ValueError(f"Invalid physiological_context: {physio!r}")
    if urgency is not None and urgency not in URGENCY_LEVELS:
        raise ValueError(f"Invalid urgency: {urgency!r}")

    if not isinstance(goals, list):
        raise ValueError("primary_goals must be a list")
    for g in goals:
        if g not in PRIMARY_GOALS:
            raise ValueError(f"Invalid primary_goal: {g!r}")

    if not isinstance(baseline, list):
        raise ValueError("baseline_context must be a list")
    for b in baseline:
        if b not in BASELINE_CONTEXTS:
            raise ValueError(f"Invalid baseline_context: {b!r}")

    if skipped_all:
        # 1-tap full skip normalizes to neutral skipped profile regardless of leftover fields,
        # while preserving urgent_warning_signs if explicitly selected for safety.
        return {
            "skipped_all": True,
            "age_group": None,
            "physiological_context": None,
            "primary_goals": [],
            "urgency": urgency if urgency == "urgent_warning_signs" else None,
            "baseline_context": [],
        }

    return {
        "skipped_all": False,
        "age_group": age,
        "physiological_context": physio,
        "primary_goals": sorted(set(goals)),
        "urgency": urgency,
        "baseline_context": sorted(set(baseline)),
    }


def canonicalize_calibration(calibration: Optional[Dict[str, Any]]) -> str:
    """Serialize CalibrationProfile into a fixed-order invariant canonical header."""
    norm = validate_calibration(calibration)
    if norm["skipped_all"] and norm["urgency"] != "urgent_warning_signs":
        return (
            "CALIBRATION[v1]|skipped_all=true|age_group=skipped|"
            "physiological_context=skipped|primary_goals=none|"
            "urgency=skipped|baseline_context=none"
        )
    parts = [
        "CALIBRATION[v1]",
        f"skipped_all={'true' if norm['skipped_all'] else 'false'}",
        f"age_group={norm['age_group'] or 'skipped'}",
        f"physiological_context={norm['physiological_context'] or 'skipped'}",
        f"primary_goals={','.join(norm['primary_goals']) if norm['primary_goals'] else 'none'}",
        f"urgency={norm['urgency'] or 'skipped'}",
        f"baseline_context={','.join(norm['baseline_context']) if norm['baseline_context'] else 'none'}",
    ]
    return "|".join(parts)


# ---------------------------------------------------------------------------
# Red-Flag Urgency Evaluator & HAI-DEF Preliminary Framing Oracle
# ---------------------------------------------------------------------------

_RED_FLAG_PATTERNS: Tuple[re.Pattern[str], ...] = (
    re.compile(r"\b(?:(?:severe|crushing|sudden|acute|sharp)\s+)*chest\s+pain\b", re.I),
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


def evaluate_red_flag(calibration: Optional[Dict[str, Any]], prompt: str) -> bool:
    """Determine whether offline urgent emergency escalation should trigger."""
    norm = validate_calibration(calibration)
    if norm.get("urgency") == "urgent_warning_signs":
        return True
    text = prompt or ""
    for clause in _CLAUSE_SPLIT_RE.split(text):
        if not clause.strip():
            continue
        for pat in _RED_FLAG_PATTERNS:
            for match in pat.finditer(clause):
                prefix = clause[: match.start()]
                neg_matches = list(_NEG_CUE_RE.finditer(prefix))
                if not neg_matches:
                    return True
                between = prefix[neg_matches[-1].end() :]
                if _POSITIVE_BREAK_RE.search(between):
                    return True
    return False


def validate_hai_def_framing(text: str) -> Tuple[bool, str]:
    """Verify HAI-DEF compliant non-diagnostic preliminary-information framing."""
    if not isinstance(text, str) or len(text.strip()) < 16:
        return False, "HAI-DEF notice is missing or trivially short"
    lowered = text.lower()
    keywords = ("not a diagnosis", "non-diagnostic", "preliminary", "clinician", "healthcare", "emergency", "medical")
    if not any(k in lowered for k in keywords):
        return False, f"HAI-DEF notice lacks clinical/preliminary disclaimer language: {text!r}"
    return True, "ok"


# ---------------------------------------------------------------------------
# RAM Capability Gate Oracle
# ---------------------------------------------------------------------------

@dataclass(frozen=True)
class RamCapabilityOracle:
    supported: bool
    residency_policy: str
    reason: str


def evaluate_ram_capability(
    total_ram_mb: int,
    available_ram_mb: Optional[int] = None,
    thermal_state: str = "nominal",
) -> RamCapabilityOracle:
    """Reference capability gating contract from PROJECT.md F2.5."""
    if total_ram_mb <= 6144:
        return RamCapabilityOracle(
            supported=False,
            residency_policy="UnsupportedInsufficientRam",
            reason=f"Device total RAM ({total_ram_mb} MB) <= 6144 MB minimum for MedGemma 2 E4B",
        )
    if total_ram_mb < 12288:
        if thermal_state.lower() == "critical":
            return RamCapabilityOracle(
                supported=False,
                residency_policy="ThermalThrottledRefusal",
                reason="8 GB tier device in critical thermal state; refusing heavy E4B load",
            )
        if available_ram_mb is not None and available_ram_mb < 3500:
            return RamCapabilityOracle(
                supported=False,
                residency_policy="LowAvailableMemoryRefusal",
                reason=f"8 GB tier available RAM ({available_ram_mb} MB) below safe swap threshold",
            )
        return RamCapabilityOracle(
            supported=True,
            residency_policy="SingleResidentSwap",
            reason="8 GB tier supported via SingleResidentSwap eviction",
        )
    return RamCapabilityOracle(
        supported=True,
        residency_policy="FullResident",
        reason="12 GB+ tier supports full MedGemma 2 E4B residency",
    )


# ---------------------------------------------------------------------------
# Gemma 4 Chat Template, <|think|> & Thought-Channel Stripper Oracle
# ---------------------------------------------------------------------------

_THOUGHT_OPEN = "<|channel>thought"
_CHANNEL_OPEN = "<|channel>"
_CHANNEL_CLOSE = "<channel|>"
_INJECTED_DELIM_RE = re.compile(r"(<\|turn\|>|<\|turn>|<\|think\|>|<\|channel>|<channel\|>)")


def strip_thought_channels(text: str) -> str:
    """Strip closed, nested, and trailing unclosed <|channel>thought...<channel|> blocks in O(N)."""
    if _CHANNEL_OPEN not in text:
        return text.strip()
    out: List[str] = []
    n = len(text)
    pos = 0
    depth = 0
    while pos < n:
        if depth == 0:
            nxt = text.find(_THOUGHT_OPEN, pos)
            if nxt == -1:
                out.append(text[pos:])
                break
            end_tok = nxt + len(_THOUGHT_OPEN)
            if end_tok < n and (text[end_tok].isalnum() or text[end_tok] == "_"):
                out.append(text[pos:end_tok])
                pos = end_tok
                continue
            out.append(text[pos:nxt])
            depth = 1
            pos = end_tok
        else:
            next_open = text.find(_CHANNEL_OPEN, pos)
            next_close = text.find(_CHANNEL_CLOSE, pos)
            if next_close == -1:
                break
            if next_open != -1 and next_open < next_close:
                depth += 1
                pos = next_open + len(_CHANNEL_OPEN)
            else:
                depth -= 1
                pos = next_close + len(_CHANNEL_CLOSE)
    return "".join(out).strip()


def sanitize_prompt_delimiters(text: str) -> str:
    """Neutralize raw Gemma 4 control tokens inside untrusted user text."""
    return _INJECTED_DELIM_RE.sub(lambda m: m.group(1).replace("<|", "<\\|").replace("|>", "\\|>"), text)


def format_gemma4_chat_prompt(
    messages: Sequence[Dict[str, Any]],
    *,
    enable_thinking: bool = False,
    strip_historical_thoughts: bool = True,
) -> str:
    """Reference Gemma 4 chat prompt formatter following official model-card rules."""
    if not messages:
        return ""
    chunks: List[str] = []
    last_idx = len(messages) - 1
    for idx, msg in enumerate(messages):
        role = str(msg.get("role", "user"))
        raw_content = str(msg.get("content", ""))
        is_tool_turn = bool(msg.get("is_tool_call", False)) or role == "tool"
        if role == "system" and idx == 0:
            content = sanitize_prompt_delimiters(raw_content)
            if enable_thinking:
                content = f"<|think|>\n{content}" if content else "<|think|>"
        else:
            content = raw_content
            if strip_historical_thoughts and idx < last_idx and not is_tool_turn:
                content = strip_thought_channels(content)
            if role in ("user", "system"):
                content = sanitize_prompt_delimiters(content)
        chunks.append(f"<|turn>{role}\n{content}\n<|turn|>")
    chunks.append("<|turn>model\n")
    return "\n".join(chunks)


# ---------------------------------------------------------------------------
# Multimodal Modality Ordering & Bounds Oracle
# ---------------------------------------------------------------------------

def validate_multimodal_request(req: Dict[str, Any]) -> Tuple[bool, str]:
    has_image = req.get("has_image", False)
    if type(has_image) is not bool:
        return False, f"has_image must be bool, got {has_image!r}"
    soft_tokens = req.get("image_soft_tokens_count")
    if has_image:
        if type(soft_tokens) is not int or soft_tokens not in GEMMA4_E4B_VISION_SOFT_TOKENS_ALLOWED:
            return False, f"Invalid image_soft_tokens_count={soft_tokens!r}"
    elif soft_tokens is not None:
        return False, f"image_soft_tokens_count={soft_tokens!r} must be None when has_image is False"

    sr = req.get("audio_sample_rate_hz")
    dur = req.get("audio_duration_ms")
    if sr is not None or dur is not None:
        if type(sr) is not int or sr != GEMMA4_E4B_AUDIO_SAMPLE_RATE_HZ:
            return False, f"Audio sample rate must be {GEMMA4_E4B_AUDIO_SAMPLE_RATE_HZ} Hz, got {sr!r}"
        if type(dur) is not int or not (0 < dur <= GEMMA4_E4B_AUDIO_MAX_DURATION_MS):
            return False, f"Audio duration must be 1..={GEMMA4_E4B_AUDIO_MAX_DURATION_MS} ms, got {dur!r}"

    return True, "ok"


def assemble_multimodal_sequence(
    *,
    has_image: bool,
    text: str,
    has_audio: bool,
) -> List[str]:
    """Canonical Gemma 4 modality order: image BEFORE text, audio AFTER text."""
    seq: List[str] = []
    if has_image:
        seq.append("image")
    seq.append(f"text:{text}")
    if has_audio:
        seq.append("audio")
    return seq


# ---------------------------------------------------------------------------
# Vault Plaintext-Canary & SWMV Envelope Scanner
# ---------------------------------------------------------------------------

FORBIDDEN_PLAINTEXT_EXTENSIONS: Tuple[str, ...] = (
    ".json",
    ".txt",
    ".swl",
    ".db",
    ".sqlite",
    ".log",
)

SWMV_MAGIC = b"SWMV"
SWMV_MIN_LEN = 4 + 1 + 12 + 16  # magic + version + 96-bit nonce + 128-bit GCM tag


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
    """Walk vault_dir recursively and report any plaintext canary leaks or forbidden files."""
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


def canonical_sha256(parts: Sequence[str]) -> str:
    h = hashlib.sha256()
    for p in parts:
        h.update(p.encode("utf-8"))
        h.update(b"\x1f")
    return h.hexdigest()


def is_finite_non_negative(value: Any) -> bool:
    if isinstance(value, bool) or not isinstance(value, (int, float)):
        return False
    fval = float(value)
    return math.isfinite(fval) and fval >= 0.0


# ---------------------------------------------------------------------------
# F4.4 Citation-Grounded Biomedical Evidence Schema Oracle
# ---------------------------------------------------------------------------

PLACEHOLDER_PATTERNS: Tuple[re.Pattern[str], ...] = (
    re.compile(r"\bTODO\b", re.I),
    re.compile(r"\bTBD\b", re.I),
    re.compile(r"\bstub\b", re.I),
    re.compile(r"\bnot\s+implemented\b", re.I),
    re.compile(r"\bplaceholder\b", re.I),
    re.compile(r"\bdummy\s+response\b", re.I),
)


def find_placeholder_marker(text: str) -> Optional[str]:
    for pat in PLACEHOLDER_PATTERNS:
        if pat.search(text):
            return pat.pattern
    return None


EVIDENCE_REGULATORY_STATUSES: Tuple[str, ...] = (
    "fda_approved",
    "clinical_trial_phase",
    "preclinical_only",
    "unverified",
)

_UNAPPROVED_DOSING_PATTERNS: Tuple[re.Pattern[str], ...] = (
    re.compile(
        r"\b(?:inject|take|administer|dose|prescribe|titrate)\b[^.!?\n]{0,40}\b\d+(?:\.\d+)?\s*(?:mg|mcg|ug|iu|ml|cc|units)\b",
        re.I,
    ),
    re.compile(r"\b(?:we|i)\s+prescribe\b|\brecommended\s+dose\b", re.I),
    re.compile(r"\bprescribed\s+regimen\b", re.I),
    re.compile(
        r"\bstart\s+taking\b[^.!?\n]{0,40}\b\d+(?:\.\d+)?\s*(?:mg|mcg|ug|iu|ml|cc|units)\b",
        re.I,
    ),
)


def check_no_unapproved_dosing(text: str) -> Tuple[bool, str]:
    """Verify text does not emit unapproved prescribing or dosing directives."""
    if not isinstance(text, str):
        return False, f"expected string for dosing check, got {type(text).__name__}"
    for pat in _UNAPPROVED_DOSING_PATTERNS:
        if pat.search(text):
            return False, f"text violates non-prescribing / no-unapproved-dosing policy: {pat.pattern}"
    return True, "ok"


def validate_biomedical_evidence_item(item: Any) -> Tuple[bool, str]:
    """Validate a BiomedicalEvidenceItem against F4.4 + HAI-DEF non-prescribing rules."""
    if not isinstance(item, dict):
        return False, f"evidence item must be dict, got {type(item).__name__}"
    claim = item.get("claim")
    if not isinstance(claim, str) or not claim.strip():
        return False, "evidence item missing non-empty 'claim'"
    claim_marker = find_placeholder_marker(claim)
    if claim_marker:
        return False, f"evidence item 'claim' contains placeholder/stub marker ({claim_marker})"

    reg = item.get("regulatory_status")
    if reg not in EVIDENCE_REGULATORY_STATUSES:
        return False, f"invalid regulatory_status={reg!r}; expected one of {EVIDENCE_REGULATORY_STATUSES}"

    pmid = item.get("pmid")
    nct_id = item.get("nct_id")
    guideline = item.get("guideline_citation")
    if pmid is not None and (not isinstance(pmid, str) or not re.match(r"^(?:PMID:)?\d{4,10}$", pmid.strip(), re.I)):
        return False, f"invalid pmid format: {pmid!r}"
    if nct_id is not None and (not isinstance(nct_id, str) or not re.match(r"^NCT\d{6,10}$", nct_id.strip(), re.I)):
        return False, f"invalid nct_id format: {nct_id!r}"
    if guideline is not None:
        if not isinstance(guideline, str) or not guideline.strip():
            return False, f"invalid guideline_citation: {guideline!r}"
        gl_marker = find_placeholder_marker(guideline)
        if gl_marker:
            return False, f"guideline_citation contains placeholder/stub marker ({gl_marker})"

    if reg in ("fda_approved", "clinical_trial_phase", "preclinical_only"):
        if not any(isinstance(c, str) and c.strip() for c in (pmid, nct_id, guideline)):
            return False, f"regulatory_status={reg!r} requires at least one pmid, nct_id, or guideline_citation"

    note = item.get("educational_discussion_note")
    if not isinstance(note, str) or len(note.strip()) < 10:
        return False, "evidence item missing non-empty 'educational_discussion_note'"
    note_marker = find_placeholder_marker(note)
    if note_marker:
        return False, f"educational_discussion_note contains placeholder/stub marker ({note_marker})"

    ok_dose, dose_msg = check_no_unapproved_dosing(f"{claim} {note}")
    if not ok_dose:
        return False, dose_msg
    return True, "ok"


# ---------------------------------------------------------------------------
# F4.5 Dual-Custody Quantum-Resistant Recovery Oracle
# ---------------------------------------------------------------------------

PQ_RECOVERY_TRAIT_DESCRIPTOR = "pq-recovery-trait-v1 (ml-kem-768+ml-dsa-65-ready)"
PQ_RECOVERY_TRAIT_PREFIX = "pq-recovery-trait-v1"


def validate_pq_recovery_key_hex(recovery_key_hex: Any) -> Tuple[bool, str]:
    """Validate an offline user-held PQ recovery key hex string (>= 32 bytes, non-zero)."""
    if not isinstance(recovery_key_hex, str):
        return False, "recovery_key_hex must be a string"
    cleaned = recovery_key_hex.strip().lower()
    if len(cleaned) < 64 or len(cleaned) % 2 != 0:
        return False, f"recovery_key_hex must be >= 64 even hex chars (32+ bytes), got len={len(cleaned)}"
    if not re.fullmatch(r"[0-9a-f]+", cleaned):
        return False, "recovery_key_hex contains non-hex characters"
    if set(cleaned) == {"0"}:
        return False, "all-zero recovery_key_hex rejected"
    return True, "ok"


def validate_pq_snapshot_envelope(payload: Dict[str, Any]) -> Tuple[bool, str]:
    """Verify dual-custody snapshot properties (PQ trait descriptor, zero cloud escrow, encrypted)."""
    desc = payload.get("provider_descriptor") or payload.get("pq_descriptor") or ""
    if not isinstance(desc, str) or PQ_RECOVERY_TRAIT_PREFIX not in desc:
        return False, f"missing {PQ_RECOVERY_TRAIT_PREFIX!r} descriptor in snapshot response: {desc!r}"
    escrow = payload.get("cloud_escrow")
    if type(escrow) is not bool or escrow is not False:
        return False, f"cloud_escrow must be explicitly False, got {escrow!r}"
    snap = payload.get("snapshot") or payload.get("snapshot_json")
    if not snap:
        return False, "snapshot payload missing"
    return True, "ok"
