"""MedGemma 2 4B (E4B) opaque-box 4-tier E2E test suite for selfware-mobile.

Pure Python 3.9+ standard library (`unittest` + `ctypes`). Isolated from the
parent 118-test `tests/e2e_mobile_suite/*.py` suite so Cargo CI gates and
sibling tests remain unaffected across milestones M1-M5_FINAL.
"""

from __future__ import annotations

from typing import Dict

SUITE_NAME = "medgemma-e4b-e2e-suite"
SCHEMA_VERSION = 1

# 19 user-facing features from PROJECT.md Feature Inventory (F1.1 - F4.5)
FEATURES: Dict[str, str] = {
    "F1.1": "First-Interaction Privacy Mode Selector (ephemeral_burn vs encrypted_local_timeline)",
    "F1.2": "Optional Multiple-Choice Calibration Interview (5 cards, per-card Skip, 1-tap skipped_all)",
    "F1.3": "Urgent Red-Flag Immediate Offline Escalation & HAI-DEF Framing",
    "F1.4": "Canonical Calibration Serialization & Burn/Wipe Integration",
    "F1.5": "1-Action Evidence Destruction UX, 0 B Egress Badge & Honest inference_mode",
    "F2.1": "Pure-Rust Gemma 4 E4B Decoder Execution Contract (42 layers, 4.5B eff., 5:1 SWA/global, 128K ctx)",
    "F2.2": "Per-Layer Embeddings (PLE) Pipeline (~8B total incl. PLE)",
    "F2.3": "Gemma 4 Chat Template (<|turn>, <|think|>) & <|channel>thought...<channel|> History Stripping",
    "F2.4": "Multimodal Ordering (image-before-text max_soft_tokens, supplied 16 kHz <= 30s audio-after-text)",
    "F2.5": "RAM Capability Gating (<= 6 GB fail-closed, 8 GB SingleResidentSwap, 12 GB+ full)",
    "F2.6": "Pinned MedGemma 2 Verification (O_NOFOLLOW/SHA-256) & 0 B Cloud Egress Audit",
    "F3.1": "True Ephemeral Burn & Memory/KV Zeroization (0 vault entries, 0 plaintext substrings)",
    "F3.2": "Selective Record Deletion in EncryptedVault & Non-Resurrection",
    "F3.3": "Single Decisive Cryptographic Panic-Wipe (vault + key zeroize + Keychain/StrongBox delete + PQ key notice)",
    "F4.1": "Deterministic Boring Inference Mode (temp=0.0, seed=42, <|think|> omitted)",
    "F4.2": "Compact Deterministic Timeline Inputs (canonically sorted across cold restarts)",
    "F4.3": "Tractable-Time Deterministic Overview Regeneration (byte-identical, measured tok/s & latency)",
    "F4.4": "Citation-Grounded Biomedical Evidence Schema (regulatory_status, pmid/nct_id/guideline, non-prescribing)",
    "F4.5": "Dual-Custody Quantum-Resistant Recovery vs. Evidence Destruction (PostQuantumRecoveryProvider, 0 cloud escrow)",
}

EXPECTED_TIER_MINS: Dict[int, int] = {
    1: 95,
    2: 95,
    3: 19,
    4: 9,
}

TOTAL_MIN_TESTS = sum(EXPECTED_TIER_MINS.values())  # 218
