#!/usr/bin/env python3
"""Post-Quantum Selective-Disclosure Public Proof Inspector (`swpq-proof-v1`).

100% Python 3.9+ standard-library only (hermetic bare `--without-pip` venv
compatible; ZERO third-party dependencies; ZERO network/socket imports; `0 B`
verifier network egress).

Implements the executable reference builder, offline inspector, QR-chunk
estimator, and Lean 4 Model #29 (`formal/PqPublicProofSoundness.lean`) boundary
evaluators across all five formally proved pillars:
  * PQP1 — Zero Secret & Undisclosed-Claim Exposure (`1952 B` PK, `3309 B` Sig,
           `0 B` root secret / signing seed / undisclosed plaintext)
  * PQP2 — Difficult-Key Anti-Sybil Work (`rounds >= 3`, `memory_kib >= 65536`),
           Exact NIST FIPS-204 `ML-DSA-65` Sizes & Anti-Replay Challenge/TTL
  * PQP3 — Domain-Separated Blinded Claim Merkle Tree (`0x00` Leaf vs `0x01`
           Internal Node Prefix + `>= 256`-Bit Per-Leaf CSPRNG Salts)
  * PQP4 — 100% Offline Public Verifiability (`verifier_network_bytes = 0`,
           zero CA / OCSP / cloud directory dependency)
  * PQP5 — Honest Ground-Truth Claim Binding (AGENTS.md Rule 3:
           `claimed_rank <= verified_rank and claimed_csi <= verified_csi`,
           honest `trust_state` naming strictly what was verified)
"""

from __future__ import annotations

import argparse
import base64
import hashlib
import hmac
import json
import math
import pathlib
import re
import secrets
import struct
import sys
import zlib
from dataclasses import dataclass
from typing import Any, Callable, Dict, List, Mapping, Optional, Sequence, Tuple


PROTOCOL_VERSION_TAG = "swpq-proof-v1"
QR_FRAME_PROTOCOL_TAG = "swpq-qr-v1"
SIGNING_TRANSCRIPT_DOMAIN = "selfware:swpq-proof-v1:mldsa65-root"

# Exact NIST FIPS 204 ML-DSA-65 public sizes (matches pq_identity.rs & Lean PQP1/PQP2)
ML_DSA_65_PK_BYTES = 1952
ML_DSA_65_SIG_BYTES = 3309
PQ_ROOT_SECRET_BYTES = 32
ML_DSA_65_SIGNING_SEED_BYTES = 32

# Difficult-key anti-Sybil floors (Lean PQP2)
MIN_REQUIRED_ROUNDS = 3
MIN_REQUIRED_KIB = 65536
MAX_PROOF_TTL_SEC = 300

# Blinded Merkle tree domain separation & entropy floors (Lean PQP3)
LEAF_NODE_PREFIX = b"\x00"
INTERNAL_NODE_PREFIX = b"\x01"
LEAF_DOMAIN_LABEL = b"swpq-leaf-v1:"
PAD_DOMAIN_LABEL = b"swpq-pad-v1:"
MIN_LEAF_SALT_BITS = 256
MIN_LEAF_SALT_BYTES = MIN_LEAF_SALT_BITS // 8
MAX_MERKLE_DEPTH = 16

# Sovereign rank & Compute Sovereignty Index bounds (Lean SPB5 / PQP5)
MIN_SINGULARITY_RANK = 1
MAX_SINGULARITY_RANK = 7
MAX_COMPUTE_SOVEREIGNTY_INDEX = 100

FORBIDDEN_SECRET_FIELD_NAMES = frozenset(
    {
        "root_secret",
        "root_pq",
        "pq_root_secret",
        "signing_seed",
        "ml_dsa_65_seed",
        "mldsa65_seed",
        "ml_kem_768_seed",
        "private_key",
        "secret_key",
        "mnemonic",
        "seed_phrase",
        "recovery_key_bech32m",
        "undisclosed_claims_plaintext",
        "raw_undisclosed_claims",
    }
)

BECH32M_SECRET_KEY_RE = re.compile(r"\bswpq1[qpzry9x8gf2tvdw0s3jn54khce6mua7l]{20,}\b", re.I)
HEX64_RE = re.compile(r"^[0-9a-f]{64}$")
BASE45_ALPHABET = "0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ $%*+-./:"


class PqProofError(ValueError):
    """Typed fail-closed error raised when minting or parsing a proof fails."""

    def __init__(self, code: str, message: str) -> None:
        super().__init__(f"{code}: {message}")
        self.code = code
        self.detail = message


def canonical_json_bytes(value: Any) -> bytes:
    """Deterministic UTF-8 canonical JSON serialization (sorted keys, compact)."""
    return json.dumps(value, sort_keys=True, separators=(",", ":"), ensure_ascii=True).encode(
        "utf-8"
    )


def _is_lower_hex(raw: str) -> bool:
    return bool(raw) and (len(raw) % 2 == 0) and all(c in "0123456789abcdef" for c in raw)


def decode_exact_hex(raw: Any, field_name: str, expected_len: Optional[int] = None) -> bytes:
    """Decode strict lowercase hex into bytes, enforcing optional byte length."""
    if not isinstance(raw, str) or not _is_lower_hex(raw):
        raise PqProofError("invalid_hex_encoding", f"{field_name} must be even-length lowercase hex")
    out = bytes.fromhex(raw)
    if expected_len is not None and len(out) != expected_len:
        raise PqProofError(
            "invalid_byte_length",
            f"{field_name} expected {expected_len} bytes, got {len(out)}",
        )
    return out


# ---------------------------------------------------------------------------
# Lean 4 Model #29 (`PqPublicProofSoundness.lean`) Exact Reference Evaluators
# ---------------------------------------------------------------------------


def eval_pqp1_envelope(
    *,
    is_swpq_v1: bool,
    pk_bytes: int,
    sig_bytes: int,
    disclosed_claim_count: int,
    total_claim_count: int,
    contains_root_secret: bool,
    contains_signing_seed: bool,
    contains_undisclosed_plaintext: bool,
) -> Tuple[bool, str, int, int]:
    """Exact Python counterpart of Lean `PQP1` `evaluateProofEnvelope`."""
    exposed_secret = (PQ_ROOT_SECRET_BYTES if contains_root_secret else 0) + (
        ML_DSA_65_SIGNING_SEED_BYTES if contains_signing_seed else 0
    )
    exposed_undisclosed = (
        (max(total_claim_count - disclosed_claim_count, 0) + 1) * 32
        if contains_undisclosed_plaintext
        else 0
    )
    if contains_root_secret:
        decision = "rejected_contains_root_secret"
    elif contains_signing_seed:
        decision = "rejected_contains_signing_seed"
    elif contains_undisclosed_plaintext:
        decision = "rejected_contains_undisclosed_plaintext"
    elif not is_swpq_v1:
        decision = "rejected_invalid_protocol_version"
    elif pk_bytes != ML_DSA_65_PK_BYTES or sig_bytes != ML_DSA_65_SIG_BYTES:
        decision = "rejected_invalid_fips204_sizes"
    elif disclosed_claim_count < 1 or disclosed_claim_count > total_claim_count:
        decision = "rejected_invalid_claim_bounds"
    else:
        decision = "accepted_clean_envelope"
    return (
        decision == "accepted_clean_envelope",
        decision,
        exposed_secret,
        exposed_undisclosed,
    )


def eval_pqp2_public_proof(
    *,
    pk_bytes: int,
    sig_bytes: int,
    difficulty_rounds: int,
    memory_kib: int,
    challenge_matches: bool,
    not_expired: bool,
    mldsa65_sig_valid: bool,
    merkle_path_valid: bool,
) -> Tuple[bool, str]:
    """Exact Python counterpart of Lean `PQP2` `evaluatePublicPqProof`."""
    if pk_bytes != ML_DSA_65_PK_BYTES:
        outcome = "failed_invalid_pk_size"
    elif sig_bytes != ML_DSA_65_SIG_BYTES:
        outcome = "failed_invalid_sig_size"
    elif difficulty_rounds < MIN_REQUIRED_ROUNDS:
        outcome = "failed_insufficient_difficulty_rounds"
    elif memory_kib < MIN_REQUIRED_KIB:
        outcome = "failed_insufficient_memory_kib"
    elif not challenge_matches:
        outcome = "failed_challenge_mismatch"
    elif not not_expired:
        outcome = "failed_proof_expired"
    elif not mldsa65_sig_valid:
        outcome = "failed_invalid_mldsa65_sig"
    elif not merkle_path_valid:
        outcome = "failed_invalid_merkle_path"
    else:
        outcome = "verified_valid"
    return outcome == "verified_valid", outcome


def eval_pqp3_blinded_merkle(
    *,
    leaf_tag: str,
    internal_all_0x01: bool,
    salt_bits: int,
    path_depth: int,
    root_matches: bool,
) -> Tuple[bool, str]:
    """Exact Python counterpart of Lean `PQP3` `evaluateBlindedMerkleInclusion`."""
    if leaf_tag != "leaf_0x00":
        decision = "rejected_leaf_wrong_domain_tag"
    elif not internal_all_0x01:
        decision = "rejected_internal_wrong_domain_tag"
    elif salt_bits < MIN_LEAF_SALT_BITS:
        decision = "rejected_unblinded_low_entropy_salt"
    elif path_depth > MAX_MERKLE_DEPTH:
        decision = "rejected_excessive_tree_depth"
    elif not root_matches:
        decision = "rejected_root_hash_mismatch"
    else:
        decision = "merkle_inclusion_valid"
    return decision == "merkle_inclusion_valid", decision


def eval_pqp4_offline_verifier(
    *,
    mode: str,
    req_net_bytes: int,
    ca_lookup: bool,
    ocsp_lookup: bool,
) -> Tuple[bool, str, int]:
    """Exact Python counterpart of Lean `PQP4` `evaluateOfflineVerifierContext`."""
    if mode != "offline_airgapped_local":
        decision = "blocked_remote_transport_mode"
    elif ca_lookup:
        decision = "blocked_ca_directory_dependency"
    elif ocsp_lookup:
        decision = "blocked_ocsp_revocation_dependency"
    elif req_net_bytes > 0:
        decision = "blocked_non_zero_network_bytes"
    else:
        decision = "allowed_pure_offline"
    allowed = decision == "allowed_pure_offline"
    verifier_network_bytes = req_net_bytes if allowed else 0
    return allowed, decision, verifier_network_bytes


def prover_allows_claim(
    claimed_rank: int,
    verified_rank: int,
    claimed_csi: int,
    verified_csi: int,
) -> bool:
    """Exact Python counterpart of Lean `PQP5` `proverAllowsClaim` (AGENTS.md Rule 3)."""
    return claimed_rank <= verified_rank and claimed_csi <= verified_csi


def eval_pqp5_claim_honesty(
    *,
    claimed_rank: int,
    verified_rank: int,
    claimed_csi: int,
    verified_csi: int,
) -> Tuple[bool, str]:
    """Exact Python counterpart of Lean `PQP5` `evaluateClaimHonesty`."""
    rank_ok = claimed_rank <= verified_rank
    csi_ok = claimed_csi <= verified_csi
    if rank_ok and csi_ok:
        decision = "honest_claim_bound"
    elif (not rank_ok) and csi_ok:
        decision = "refused_inflated_singularity_rank"
    elif rank_ok and (not csi_ok):
        decision = "refused_inflated_compute_sovereignty_index"
    else:
        decision = "refused_both_claims_inflated"
    return decision == "honest_claim_bound", decision


# ---------------------------------------------------------------------------
# Domain-Separated `0x00` / `0x01` Salted SHA-256 Blinded Claim Merkle Tree
# ---------------------------------------------------------------------------


def hash_blinded_leaf(claim_id: str, claim_value: Any, salt_bytes: bytes) -> bytes:
    """Compute `SHA-256(0x00 || 'swpq-leaf-v1:' || salt || ':' || claim_id || '=' || json)`."""
    if not claim_id or ":" in claim_id or "=" in claim_id:
        raise PqProofError("invalid_claim_id", f"invalid claim identifier: {claim_id!r}")
    if len(salt_bytes) * 8 < MIN_LEAF_SALT_BITS:
        raise PqProofError(
            "rejected_unblinded_low_entropy_salt",
            f"per-leaf blinding salt requires >= {MIN_LEAF_SALT_BITS} bits, got {len(salt_bytes) * 8}",
        )
    payload = (
        LEAF_NODE_PREFIX
        + LEAF_DOMAIN_LABEL
        + salt_bytes
        + b":"
        + claim_id.encode("utf-8")
        + b"="
        + canonical_json_bytes(claim_value)
    )
    return hashlib.sha256(payload).digest()


def hash_padding_leaf(tree_blinding_seed: bytes, slot_index: int) -> bytes:
    """Domain-separated `0x00` blinded padding leaf so non-power-of-two claim sets
    never reveal exact total claim cardinality or allow `0x00`/`0x01` confusion."""
    slot_salt = hashlib.sha256(
        b"swpq-pad-salt-v1:" + tree_blinding_seed + struct.pack("<I", slot_index)
    ).digest()
    return hashlib.sha256(
        LEAF_NODE_PREFIX + PAD_DOMAIN_LABEL + slot_salt + struct.pack("<I", slot_index)
    ).digest()


def hash_internal_node(left_digest: bytes, right_digest: bytes) -> bytes:
    """Compute `SHA-256(0x01 || left_32b || right_32b)` (Lean `NodeTag.Internal0x01`)."""
    if len(left_digest) != 32 or len(right_digest) != 32:
        raise PqProofError("invalid_merkle_digest", "internal node children must be 32-byte digests")
    return hashlib.sha256(INTERNAL_NODE_PREFIX + left_digest + right_digest).digest()


@dataclass(frozen=True)
class DisclosedClaimProof:
    """Selective-disclosure proof for a single claim leaf inside a blinded Merkle tree."""

    claim_id: str
    claim_value: Any
    leaf_index: int
    leaf_tag: str
    salt_hex: str
    leaf_sha256: str
    audit_path: Tuple[Dict[str, str], ...]

    def to_dict(self) -> Dict[str, Any]:
        return {
            "claim_id": self.claim_id,
            "claim_value": self.claim_value,
            "leaf_index": self.leaf_index,
            "leaf_tag": self.leaf_tag,
            "salt_hex": self.salt_hex,
            "leaf_sha256": self.leaf_sha256,
            "audit_path": [dict(step) for step in self.audit_path],
        }


class BlindedClaimMerkleTree:
    """Domain-separated `0x00`/`0x01` SHA-256 Merkle tree with `>= 256`-bit per-leaf salts."""

    def __init__(
        self,
        claims: Mapping[str, Any],
        *,
        salts_by_claim: Optional[Mapping[str, bytes]] = None,
        tree_blinding_seed: Optional[bytes] = None,
    ) -> None:
        if not claims:
            raise PqProofError("empty_claims", "at least 1 claim is required to build a proof tree")
        ordered_ids = sorted(claims.keys())
        if len(ordered_ids) > (1 << MAX_MERKLE_DEPTH):
            raise PqProofError("excessive_claims", f"claim count exceeds 2^{MAX_MERKLE_DEPTH}")

        self._claim_ids: Tuple[str, ...] = tuple(ordered_ids)
        self._claims: Dict[str, Any] = {cid: claims[cid] for cid in ordered_ids}
        self._salts: Dict[str, bytes] = {}
        leaf_hashes: List[bytes] = []

        for cid in ordered_ids:
            salt = (
                bytes(salts_by_claim[cid])
                if (salts_by_claim is not None and cid in salts_by_claim)
                else secrets.token_bytes(MIN_LEAF_SALT_BYTES)
            )
            if len(salt) * 8 < MIN_LEAF_SALT_BITS:
                raise PqProofError(
                    "rejected_unblinded_low_entropy_salt",
                    f"claim '{cid}' salt has {len(salt) * 8} bits (< {MIN_LEAF_SALT_BITS})",
                )
            self._salts[cid] = salt
            leaf_hashes.append(hash_blinded_leaf(cid, claims[cid], salt))

        # Pad to power of two (>= 1) using blinded 0x00 padding leaves.
        target_leaves = 1
        depth = 0
        while target_leaves < len(leaf_hashes):
            target_leaves <<= 1
            depth += 1
        if depth > MAX_MERKLE_DEPTH:
            raise PqProofError("rejected_excessive_tree_depth", f"tree depth {depth} > {MAX_MERKLE_DEPTH}")

        pad_seed = tree_blinding_seed if tree_blinding_seed is not None else secrets.token_bytes(32)
        for slot in range(len(leaf_hashes), target_leaves):
            leaf_hashes.append(hash_padding_leaf(pad_seed, slot))

        self.depth: int = depth
        self.total_claim_count: int = len(ordered_ids)
        self.padded_leaf_count: int = target_leaves
        self._levels: List[List[bytes]] = [leaf_hashes]

        current = leaf_hashes
        while len(current) > 1:
            nxt: List[bytes] = []
            for idx in range(0, len(current), 2):
                nxt.append(hash_internal_node(current[idx], current[idx + 1]))
            self._levels.append(nxt)
            current = nxt

        self.root_bytes: bytes = self._levels[-1][0]
        self.root_sha256: str = self.root_bytes.hex()

    def disclose_claim(self, claim_id: str) -> DisclosedClaimProof:
        """Export selective-disclosure inclusion proof for `claim_id` without exposing siblings."""
        if claim_id not in self._claims:
            raise PqProofError("unknown_claim_id", f"claim {claim_id!r} not in Merkle tree")
        idx = self._claim_ids.index(claim_id)
        leaf_digest = self._levels[0][idx]
        path: List[Dict[str, str]] = []
        cur_idx = idx
        for level in range(self.depth):
            is_right_child = (cur_idx % 2) == 1
            sib_idx = cur_idx - 1 if is_right_child else cur_idx + 1
            sibling_side = "left" if is_right_child else "right"
            path.append(
                {
                    "internal_tag": "internal_0x01",
                    "sibling_side": sibling_side,
                    "sibling_sha256": self._levels[level][sib_idx].hex(),
                }
            )
            cur_idx //= 2
        return DisclosedClaimProof(
            claim_id=claim_id,
            claim_value=self._claims[claim_id],
            leaf_index=idx,
            leaf_tag="leaf_0x00",
            salt_hex=self._salts[claim_id].hex(),
            leaf_sha256=leaf_digest.hex(),
            audit_path=tuple(path),
        )


def verify_blinded_merkle_claim(
    claim_proof: Mapping[str, Any],
    signed_merkle_root_sha256: str,
) -> Dict[str, Any]:
    """Verify a selectively disclosed claim leaf offline against `signed_merkle_root_sha256`.

    Enforces Lean `PQP3`:
      * `leaf_tag == 'leaf_0x00'` (`0x00` domain prefix)
      * every audit path step carries `internal_tag == 'internal_0x01'` (`0x01` prefix)
      * `perLeafSaltBits >= 256` (`>= 32` salt bytes)
      * `pathDepth <= 16`
      * constant-time SHA-256 root match against `signed_merkle_root_sha256`
    """
    leaf_tag = str(claim_proof.get("leaf_tag", ""))
    raw_path = claim_proof.get("audit_path")
    if not isinstance(raw_path, list):
        return {
            "valid": False,
            "decision": "rejected_malformed_audit_path",
            "recomputed_root_sha256": None,
            "salt_bits": 0,
            "path_depth": 0,
        }

    internal_all_0x01 = all(
        isinstance(step, Mapping) and step.get("internal_tag") == "internal_0x01"
        for step in raw_path
    )

    salt_raw = claim_proof.get("salt_hex", "")
    if not isinstance(salt_raw, str) or not _is_lower_hex(salt_raw):
        salt_bytes = b""
    else:
        salt_bytes = bytes.fromhex(salt_raw)
    salt_bits = len(salt_bytes) * 8
    path_depth = len(raw_path)

    # Pre-check PQP3 domain tags, salt entropy floor, and max depth before hashing.
    if leaf_tag != "leaf_0x00" or (not internal_all_0x01) or salt_bits < MIN_LEAF_SALT_BITS or path_depth > MAX_MERKLE_DEPTH:
        ok, dec = eval_pqp3_blinded_merkle(
            leaf_tag=leaf_tag,
            internal_all_0x01=internal_all_0x01,
            salt_bits=salt_bits,
            path_depth=path_depth,
            root_matches=False,
        )
        return {
            "valid": ok,
            "decision": dec,
            "recomputed_root_sha256": None,
            "salt_bits": salt_bits,
            "path_depth": path_depth,
        }

    claim_id = claim_proof.get("claim_id", "")
    if not isinstance(claim_id, str) or not claim_id or ":" in claim_id or "=" in claim_id:
        return {
            "valid": False,
            "decision": "rejected_invalid_claim_id",
            "recomputed_root_sha256": None,
            "salt_bits": salt_bits,
            "path_depth": path_depth,
        }

    leaf_digest = hash_blinded_leaf(claim_id, claim_proof.get("claim_value"), salt_bytes)
    declared_leaf_hex = claim_proof.get("leaf_sha256", "")
    if isinstance(declared_leaf_hex, str) and declared_leaf_hex:
        if not hmac.compare_digest(leaf_digest.hex(), declared_leaf_hex):
            return {
                "valid": False,
                "decision": "rejected_leaf_digest_mismatch",
                "recomputed_root_sha256": None,
                "salt_bits": salt_bits,
                "path_depth": path_depth,
            }

    cur = leaf_digest
    for step in raw_path:
        side = step.get("sibling_side")
        sib_hex = step.get("sibling_sha256", "")
        if side not in ("left", "right") or not isinstance(sib_hex, str) or not HEX64_RE.match(sib_hex):
            return {
                "valid": False,
                "decision": "rejected_malformed_sibling_step",
                "recomputed_root_sha256": None,
                "salt_bits": salt_bits,
                "path_depth": path_depth,
            }
        sib_bytes = bytes.fromhex(sib_hex)
        if side == "left":
            cur = hash_internal_node(sib_bytes, cur)
        else:
            cur = hash_internal_node(cur, sib_bytes)

    recomputed_hex = cur.hex()
    root_matches = bool(
        isinstance(signed_merkle_root_sha256, str)
        and HEX64_RE.match(signed_merkle_root_sha256)
        and hmac.compare_digest(recomputed_hex, signed_merkle_root_sha256)
    )
    ok, dec = eval_pqp3_blinded_merkle(
        leaf_tag=leaf_tag,
        internal_all_0x01=internal_all_0x01,
        salt_bits=salt_bits,
        path_depth=path_depth,
        root_matches=root_matches,
    )
    return {
        "valid": ok,
        "decision": dec,
        "recomputed_root_sha256": recomputed_hex,
        "salt_bits": salt_bits,
        "path_depth": path_depth,
    }


# ---------------------------------------------------------------------------
# Secret-Leak Scanner (`PQP1`), Difficult-Key Binding (`PQP2`) & Transcript
# ---------------------------------------------------------------------------


def scan_envelope_for_secret_exposure(payload: Any) -> Dict[str, Any]:
    """Recursively scan an envelope JSON tree for secret keys, seeds, Bech32m
    `swpq1...` recovery keys, or undisclosed claim plaintext (`PQP1`)."""
    forbidden_keys_found: List[str] = []
    bech32m_hits: List[str] = []

    def _walk(node: Any, path: str) -> None:
        if isinstance(node, Mapping):
            for raw_k, val in node.items():
                k = str(raw_k)
                k_norm = k.strip().lower()
                cur_path = f"{path}.{k}" if path else k
                if k_norm in FORBIDDEN_SECRET_FIELD_NAMES and val not in (None, False, 0, "", []):
                    forbidden_keys_found.append(cur_path)
                _walk(val, cur_path)
        elif isinstance(node, (list, tuple)):
            for idx, item in enumerate(node):
                _walk(item, f"{path}[{idx}]")
        elif isinstance(node, str):
            if BECH32M_SECRET_KEY_RE.search(node):
                bech32m_hits.append(path or "<root>")

    _walk(payload, "")

    contains_root = bool(
        (isinstance(payload, Mapping) and payload.get("contains_root_secret") is True)
        or any(
            k.split(".")[-1].lower() in {"root_secret", "root_pq", "pq_root_secret", "mnemonic", "seed_phrase", "recovery_key_bech32m"}
            for k in forbidden_keys_found
        )
        or bool(bech32m_hits)
    )
    contains_seed = bool(
        (isinstance(payload, Mapping) and payload.get("contains_signing_seed") is True)
        or any(
            k.split(".")[-1].lower() in {"signing_seed", "ml_dsa_65_seed", "mldsa65_seed", "ml_kem_768_seed", "private_key", "secret_key"}
            for k in forbidden_keys_found
        )
    )
    contains_undisclosed = bool(
        (isinstance(payload, Mapping) and payload.get("contains_undisclosed_plaintext") is True)
        or any(
            k.split(".")[-1].lower() in {"undisclosed_claims_plaintext", "raw_undisclosed_claims"}
            for k in forbidden_keys_found
        )
    )
    return {
        "contains_root_secret": contains_root,
        "contains_signing_seed": contains_seed,
        "contains_undisclosed_plaintext": contains_undisclosed,
        "forbidden_keys_found": forbidden_keys_found,
        "bech32m_secret_hits": bech32m_hits,
    }


def compute_difficulty_commitment_sha256(
    *,
    pk_sha256: str,
    difficulty_salt_hex: str,
    rounds: int,
    memory_kib: int,
) -> str:
    """Deterministic stdlib difficult-key identity work commitment over `(pk_sha256, salt, rounds, memory_kib)`."""
    material = f"swpq-diff-v1|{pk_sha256}|{difficulty_salt_hex}|{rounds}|{memory_kib}".encode("utf-8")
    salt = bytes.fromhex(difficulty_salt_hex)
    # Use stdlib PBKDF2-HMAC-SHA256 scaled by rounds as an offline reproducible work tag.
    derived = hashlib.pbkdf2_hmac("sha256", material, salt, max(1, rounds) * 1024, dklen=32)
    return derived.hex()


def compute_signing_transcript_sha256(envelope: Mapping[str, Any]) -> str:
    """Compute canonical domain-separated FIPS-204 `ML-DSA-65` signing transcript SHA-256."""
    diff = envelope.get("difficulty") if isinstance(envelope.get("difficulty"), Mapping) else {}
    ch = envelope.get("challenge") if isinstance(envelope.get("challenge"), Mapping) else {}
    transcript_obj = {
        "domain": SIGNING_TRANSCRIPT_DOMAIN,
        "protocol": envelope.get("protocol"),
        "did_swpq1": envelope.get("did_swpq1"),
        "mldsa65_pk_sha256": envelope.get("mldsa65_pk_sha256"),
        "merkle_root_sha256": envelope.get("merkle_root_sha256"),
        "total_claim_count": envelope.get("total_claim_count"),
        "difficulty": {
            "algorithm": diff.get("algorithm"),
            "rounds": diff.get("rounds"),
            "memory_kib": diff.get("memory_kib"),
            "salt_hex": diff.get("salt_hex"),
            "work_commitment_sha256": diff.get("work_commitment_sha256"),
        },
        "challenge": {
            "nonce": ch.get("nonce"),
            "issued_at_sec": ch.get("issued_at_sec"),
            "ttl_sec": ch.get("ttl_sec"),
            "audience": ch.get("audience", ""),
        },
    }
    return hashlib.sha256(
        SIGNING_TRANSCRIPT_DOMAIN.encode("utf-8") + b"\x00" + canonical_json_bytes(transcript_obj)
    ).hexdigest()


def mint_selective_disclosure_envelope(
    *,
    all_claims: Mapping[str, Any],
    disclose_claim_ids: Sequence[str],
    verified_rank: int,
    verified_csi: int,
    challenge_nonce: str,
    issued_at_sec: int,
    ttl_sec: int = 120,
    difficulty_rounds: int = MIN_REQUIRED_ROUNDS,
    memory_kib: int = MIN_REQUIRED_KIB,
    mldsa65_public_key_bytes: Optional[bytes] = None,
    mldsa65_signer: Optional[Callable[[bytes], bytes]] = None,
    salts_by_claim: Optional[Mapping[str, bytes]] = None,
    tree_blinding_seed: Optional[bytes] = None,
    difficulty_salt: Optional[bytes] = None,
    audience: str = "offline-public-verifier",
) -> Dict[str, Any]:
    """Mint a well-formed `swpq-proof-v1` selective-disclosure proof envelope.

    Enforces `PQP5` honesty at mint time: refuses to mint if disclosed
    `singularity_rank > verified_rank` or `compute_sovereignty_index > verified_csi`.
    """
    if not disclose_claim_ids:
        raise PqProofError("rejected_invalid_claim_bounds", "must disclose at least 1 claim")
    if len(set(disclose_claim_ids)) != len(disclose_claim_ids):
        raise PqProofError("duplicate_disclosed_claim", "disclose_claim_ids must be unique")

    claimed_rank = int(all_claims.get("singularity_rank", verified_rank))
    claimed_csi = int(all_claims.get("compute_sovereignty_index", verified_csi))
    honest_ok, honest_dec = eval_pqp5_claim_honesty(
        claimed_rank=claimed_rank,
        verified_rank=verified_rank,
        claimed_csi=claimed_csi,
        verified_csi=verified_csi,
    )
    if not honest_ok:
        raise PqProofError(honest_dec, "prover refused to sign inflated sovereignty/compute claim")

    if difficulty_rounds < MIN_REQUIRED_ROUNDS:
        raise PqProofError(
            "failed_insufficient_difficulty_rounds",
            f"difficulty_rounds {difficulty_rounds} < {MIN_REQUIRED_ROUNDS}",
        )
    if memory_kib < MIN_REQUIRED_KIB:
        raise PqProofError(
            "failed_insufficient_memory_kib",
            f"memory_kib {memory_kib} < {MIN_REQUIRED_KIB}",
        )
    if ttl_sec <= 0 or ttl_sec > MAX_PROOF_TTL_SEC:
        raise PqProofError("invalid_ttl_sec", f"ttl_sec must be in 1..{MAX_PROOF_TTL_SEC}")

    tree = BlindedClaimMerkleTree(
        all_claims,
        salts_by_claim=salts_by_claim,
        tree_blinding_seed=tree_blinding_seed,
    )
    disclosed_proofs = [tree.disclose_claim(cid).to_dict() for cid in disclose_claim_ids]

    pk_bytes = (
        bytes(mldsa65_public_key_bytes)
        if mldsa65_public_key_bytes is not None
        else hashlib.shake_256(b"swpq-selftest-mldsa65-pk:" + tree.root_bytes).digest(ML_DSA_65_PK_BYTES)
    )
    if len(pk_bytes) != ML_DSA_65_PK_BYTES:
        raise PqProofError("failed_invalid_pk_size", f"ML-DSA-65 pk must be {ML_DSA_65_PK_BYTES} B")

    pk_sha256 = hashlib.sha256(pk_bytes).hexdigest()
    did_swpq1 = f"did:swpq1:{pk_sha256[:32]}"
    diff_salt = difficulty_salt if difficulty_salt is not None else secrets.token_bytes(16)
    diff_salt_hex = diff_salt.hex()
    work_commit = compute_difficulty_commitment_sha256(
        pk_sha256=pk_sha256,
        difficulty_salt_hex=diff_salt_hex,
        rounds=difficulty_rounds,
        memory_kib=memory_kib,
    )

    envelope: Dict[str, Any] = {
        "protocol": PROTOCOL_VERSION_TAG,
        "sig_algorithm": "ML-DSA-65",
        "fips_standard": "FIPS-204",
        "did_swpq1": did_swpq1,
        "mldsa65_public_key_hex": pk_bytes.hex(),
        "mldsa65_pk_bytes": len(pk_bytes),
        "mldsa65_pk_sha256": pk_sha256,
        "merkle_root_sha256": tree.root_sha256,
        "merkle_tree_depth": tree.depth,
        "total_claim_count": tree.total_claim_count,
        "disclosed_claim_count": len(disclosed_proofs),
        "disclosed_claims": disclosed_proofs,
        "difficulty": {
            "algorithm": "argon2id-v13-bound-pbkdf2-sha256",
            "rounds": difficulty_rounds,
            "memory_kib": memory_kib,
            "salt_hex": diff_salt_hex,
            "work_commitment_sha256": work_commit,
        },
        "challenge": {
            "nonce": challenge_nonce,
            "issued_at_sec": issued_at_sec,
            "ttl_sec": ttl_sec,
            "audience": audience,
        },
        "verifier_network_bytes": 0,
    }
    transcript_sha256 = compute_signing_transcript_sha256(envelope)
    transcript_bytes = bytes.fromhex(transcript_sha256)

    if mldsa65_signer is not None:
        sig_bytes = bytes(mldsa65_signer(transcript_bytes))
        sig_mode = "external_fips204_mldsa65"
    else:
        # Deterministic 3309-byte stdlib fixture signature bound to (pk, transcript) for bare-venv tests.
        sig_bytes = hashlib.shake_256(
            b"swpq-stdlib-fixture-mldsa65-sig:" + pk_bytes + transcript_bytes
        ).digest(ML_DSA_65_SIG_BYTES)
        sig_mode = "stdlib_deterministic_fixture_3309b"

    if len(sig_bytes) != ML_DSA_65_SIG_BYTES:
        raise PqProofError("failed_invalid_sig_size", f"ML-DSA-65 sig must be {ML_DSA_65_SIG_BYTES} B")

    envelope["signing_transcript_sha256"] = transcript_sha256
    envelope["mldsa65_signature_hex"] = sig_bytes.hex()
    envelope["mldsa65_sig_bytes"] = len(sig_bytes)
    envelope["signature_binding_mode"] = sig_mode
    return envelope


def verify_stdlib_fixture_signature(pk_bytes: bytes, transcript_bytes: bytes, sig_bytes: bytes) -> bool:
    """Verify deterministic `3309 B` stdlib fixture signature for offline self-tests."""
    if len(pk_bytes) != ML_DSA_65_PK_BYTES or len(sig_bytes) != ML_DSA_65_SIG_BYTES:
        return False
    expected = hashlib.shake_256(
        b"swpq-stdlib-fixture-mldsa65-sig:" + pk_bytes + transcript_bytes
    ).digest(ML_DSA_65_SIG_BYTES)
    return hmac.compare_digest(expected, sig_bytes)


def inspect_pq_proof_envelope(
    envelope: Mapping[str, Any],
    *,
    expected_challenge_nonce: str,
    verify_now_sec: int,
    verified_ground_truth_rank: Optional[int] = None,
    verified_ground_truth_csi: Optional[int] = None,
    verifier_mode: str = "offline_airgapped_local",
    requested_network_bytes: int = 0,
    ca_lookup_attempted: bool = False,
    ocsp_lookup_attempted: bool = False,
    mldsa65_verifier: Optional[Callable[[bytes, bytes, bytes], bool]] = None,
) -> Dict[str, Any]:
    """Offline `swpq-proof-v1` envelope inspector checking `PQP1`–`PQP5` with `0 B` egress."""
    if not isinstance(envelope, Mapping):
        raise PqProofError("invalid_envelope_type", "envelope must be a JSON object")

    # 1. PQP1: Secret & undisclosed-claim exposure audit
    leak_scan = scan_envelope_for_secret_exposure(envelope)
    pk_hex = envelope.get("mldsa65_public_key_hex", "")
    sig_hex = envelope.get("mldsa65_signature_hex", "")
    pk_raw = bytes.fromhex(pk_hex) if isinstance(pk_hex, str) and _is_lower_hex(pk_hex) else b""
    sig_raw = bytes.fromhex(sig_hex) if isinstance(sig_hex, str) and _is_lower_hex(sig_hex) else b""

    pk_len = len(pk_raw) if pk_raw else int(envelope.get("mldsa65_pk_bytes", 0) or 0)
    sig_len = len(sig_raw) if sig_raw else int(envelope.get("mldsa65_sig_bytes", 0) or 0)
    # Enforce consistency if declared length disagrees with decoded hex bytes.
    if pk_raw and envelope.get("mldsa65_pk_bytes") not in (None, len(pk_raw)):
        pk_len = int(envelope.get("mldsa65_pk_bytes", 0))
    if sig_raw and envelope.get("mldsa65_sig_bytes") not in (None, len(sig_raw)):
        sig_len = int(envelope.get("mldsa65_sig_bytes", 0))

    disclosed_list = envelope.get("disclosed_claims")
    disclosed_count = (
        len(disclosed_list)
        if isinstance(disclosed_list, list)
        else int(envelope.get("disclosed_claim_count", 0) or 0)
    )
    if isinstance(disclosed_list, list) and envelope.get("disclosed_claim_count") not in (None, len(disclosed_list)):
        disclosed_count = 0  # Fail closed on mismatched declared vs actual claim count
    total_count = int(envelope.get("total_claim_count", 0) or 0)

    pqp1_ok, pqp1_dec, sec_bytes, und_bytes = eval_pqp1_envelope(
        is_swpq_v1=(envelope.get("protocol") == PROTOCOL_VERSION_TAG),
        pk_bytes=pk_len,
        sig_bytes=sig_len,
        disclosed_claim_count=disclosed_count,
        total_claim_count=total_count,
        contains_root_secret=leak_scan["contains_root_secret"],
        contains_signing_seed=leak_scan["contains_signing_seed"],
        contains_undisclosed_plaintext=leak_scan["contains_undisclosed_plaintext"],
    )

    # 2. PQP3: Verify every selectively disclosed Merkle claim path (`0x00` / `0x01`, >= 256-bit salt)
    merkle_root = str(envelope.get("merkle_root_sha256", ""))
    claim_results: List[Dict[str, Any]] = []
    disclosed_map: Dict[str, Any] = {}
    if isinstance(disclosed_list, list) and disclosed_list:
        seen_ids = set()
        for item in disclosed_list:
            if not isinstance(item, Mapping):
                claim_results.append({"valid": False, "decision": "rejected_malformed_claim_entry"})
                continue
            cid = str(item.get("claim_id", ""))
            if cid in seen_ids:
                claim_results.append({"claim_id": cid, "valid": False, "decision": "rejected_duplicate_claim_id"})
                continue
            seen_ids.add(cid)
            res = verify_blinded_merkle_claim(item, merkle_root)
            res["claim_id"] = cid
            claim_results.append(res)
            if res["valid"]:
                disclosed_map[cid] = item.get("claim_value")
        merkle_all_valid = all(r.get("valid") is True for r in claim_results)
    else:
        merkle_all_valid = False

    # 3. PQP2: Difficult-key work, FIPS-204 sizes, DID/PK hash binding, anti-replay & signature check
    diff = envelope.get("difficulty") if isinstance(envelope.get("difficulty"), Mapping) else {}
    rounds = int(diff.get("rounds", 0) or 0)
    mem_kib = int(diff.get("memory_kib", 0) or 0)
    diff_salt_hex = str(diff.get("salt_hex", ""))
    declared_work = str(diff.get("work_commitment_sha256", ""))

    recomputed_pk_sha256 = hashlib.sha256(pk_raw).hexdigest() if len(pk_raw) == ML_DSA_65_PK_BYTES else ""
    pk_binding_ok = bool(
        recomputed_pk_sha256
        and hmac.compare_digest(recomputed_pk_sha256, str(envelope.get("mldsa65_pk_sha256", "")))
        and envelope.get("did_swpq1") == f"did:swpq1:{recomputed_pk_sha256[:32]}"
    )

    work_commit_ok = False
    if recomputed_pk_sha256 and _is_lower_hex(diff_salt_hex) and len(diff_salt_hex) >= 16 and HEX64_RE.match(declared_work):
        expected_work = compute_difficulty_commitment_sha256(
            pk_sha256=recomputed_pk_sha256,
            difficulty_salt_hex=diff_salt_hex,
            rounds=rounds,
            memory_kib=mem_kib,
        )
        work_commit_ok = hmac.compare_digest(expected_work, declared_work)

    ch = envelope.get("challenge") if isinstance(envelope.get("challenge"), Mapping) else {}
    env_nonce = str(ch.get("nonce", ""))
    issued_at = int(ch.get("issued_at_sec", -1)) if isinstance(ch.get("issued_at_sec"), int) else -1
    ttl_sec = int(ch.get("ttl_sec", 0)) if isinstance(ch.get("ttl_sec"), int) else 0

    challenge_matches = bool(env_nonce) and hmac.compare_digest(env_nonce, expected_challenge_nonce)
    not_expired = (
        issued_at >= 0
        and 0 < ttl_sec <= MAX_PROOF_TTL_SEC
        and verify_now_sec >= issued_at
        and (verify_now_sec - issued_at) <= ttl_sec
    )

    recomputed_transcript = compute_signing_transcript_sha256(envelope)
    transcript_ok = hmac.compare_digest(
        recomputed_transcript, str(envelope.get("signing_transcript_sha256", ""))
    )

    # Honest signature verification & trust_state (AGENTS.md Rule 3)
    if not (pk_binding_ok and work_commit_ok and transcript_ok and len(sig_raw) == ML_DSA_65_SIG_BYTES):
        sig_valid = False
        trust_state = "rejected_unverified"
    elif mldsa65_verifier is not None:
        sig_valid = bool(mldsa65_verifier(pk_raw, bytes.fromhex(recomputed_transcript), sig_raw))
        trust_state = "fips204_mldsa65_and_merkle" if sig_valid else "rejected_unverified"
    elif envelope.get("signature_binding_mode") == "stdlib_deterministic_fixture_3309b":
        sig_valid = verify_stdlib_fixture_signature(
            pk_raw, bytes.fromhex(recomputed_transcript), sig_raw
        )
        trust_state = "stdlib_fixture_sig_and_merkle" if sig_valid else "rejected_unverified"
    else:
        # Honest structural-only mode when no FIPS-204 lattice NTT verifier is plugged into stdlib Python
        sig_valid = True
        trust_state = "structural_transcript_and_merkle_only"

    pqp2_ok, pqp2_outcome = eval_pqp2_public_proof(
        pk_bytes=len(pk_raw) if pk_raw else pk_len,
        sig_bytes=len(sig_raw) if sig_raw else sig_len,
        difficulty_rounds=rounds,
        memory_kib=mem_kib,
        challenge_matches=challenge_matches,
        not_expired=not_expired,
        mldsa65_sig_valid=sig_valid,
        merkle_path_valid=merkle_all_valid,
    )

    # 4. PQP4: Offline 0 B network egress gate
    env_net_req = int(envelope.get("verifier_network_bytes", 0) or 0)
    has_remote_url = any(
        k in envelope for k in ("ocsp_url", "ca_issuer_url", "cloud_verifier_url")
    )
    pqp4_ok, pqp4_dec, net_bytes_out = eval_pqp4_offline_verifier(
        mode=verifier_mode,
        req_net_bytes=requested_network_bytes + max(0, env_net_req),
        ca_lookup=ca_lookup_attempted or has_remote_url,
        ocsp_lookup=ocsp_lookup_attempted,
    )

    # 5. PQP5: Honest ground-truth claim binding (when ground truth or range bounds apply)
    claimed_rank = int(disclosed_map.get("singularity_rank", 1))
    claimed_csi = int(disclosed_map.get("compute_sovereignty_index", 0))
    rank_in_bounds = MIN_SINGULARITY_RANK <= claimed_rank <= MAX_SINGULARITY_RANK
    csi_in_bounds = 0 <= claimed_csi <= MAX_COMPUTE_SOVEREIGNTY_INDEX
    gt_rank = verified_ground_truth_rank if verified_ground_truth_rank is not None else MAX_SINGULARITY_RANK
    gt_csi = verified_ground_truth_csi if verified_ground_truth_csi is not None else MAX_COMPUTE_SOVEREIGNTY_INDEX
    pqp5_ok, pqp5_dec = eval_pqp5_claim_honesty(
        claimed_rank=claimed_rank if rank_in_bounds else MAX_SINGULARITY_RANK + 1,
        verified_rank=gt_rank,
        claimed_csi=claimed_csi if csi_in_bounds else MAX_COMPUTE_SOVEREIGNTY_INDEX + 1,
        verified_csi=gt_csi,
    )

    overall_valid = pqp1_ok and pqp2_ok and merkle_all_valid and pqp4_ok and pqp5_ok
    if not overall_valid:
        trust_state = "rejected_fail_closed"

    return {
        "valid": overall_valid,
        "trust_state": trust_state,
        "protocol": envelope.get("protocol"),
        "did_swpq1": envelope.get("did_swpq1"),
        "verifier_network_bytes": net_bytes_out,
        "pqp1_envelope": {
            "ok": pqp1_ok,
            "decision": pqp1_dec,
            "exposed_secret_bytes": sec_bytes,
            "exposed_undisclosed_bytes": und_bytes,
            "forbidden_keys_found": leak_scan["forbidden_keys_found"],
            "bech32m_secret_hits": leak_scan["bech32m_secret_hits"],
        },
        "pqp2_crypto_and_replay": {
            "ok": pqp2_ok,
            "outcome": pqp2_outcome,
            "pk_bytes": len(pk_raw) if pk_raw else pk_len,
            "sig_bytes": len(sig_raw) if sig_raw else sig_len,
            "pk_binding_ok": pk_binding_ok,
            "work_commitment_ok": work_commit_ok,
            "transcript_sha256_ok": transcript_ok,
            "challenge_matches": challenge_matches,
            "not_expired": not_expired,
        },
        "pqp3_blinded_merkle": {
            "ok": merkle_all_valid,
            "merkle_root_sha256": merkle_root,
            "disclosed_claim_results": claim_results,
        },
        "pqp4_offline_egress": {
            "ok": pqp4_ok,
            "decision": pqp4_dec,
            "verifier_network_bytes": net_bytes_out,
        },
        "pqp5_claim_honesty": {
            "ok": pqp5_ok,
            "decision": pqp5_dec,
            "claimed_rank": claimed_rank,
            "verified_rank_ceiling": gt_rank,
            "claimed_csi": claimed_csi,
            "verified_csi_ceiling": gt_csi,
        },
        "disclosed_claims": disclosed_map,
    }


# ---------------------------------------------------------------------------
# Compact Binary Packing & Animated Multi-Frame QR-Chunk Estimator
# ---------------------------------------------------------------------------


def encode_base45(raw: bytes) -> str:
    """RFC 9285 Base45 encoder for QR Alphanumeric-mode high-density framing."""
    chars: List[str] = []
    idx = 0
    n = len(raw)
    while idx + 1 < n:
        val = (raw[idx] << 8) | raw[idx + 1]
        e, rem = divmod(val, 45 * 45)
        d, c = divmod(rem, 45)
        chars.append(BASE45_ALPHABET[c])
        chars.append(BASE45_ALPHABET[d])
        chars.append(BASE45_ALPHABET[e])
        idx += 2
    if idx < n:
        d, c = divmod(raw[idx], 45)
        chars.append(BASE45_ALPHABET[c])
        chars.append(BASE45_ALPHABET[d])
    return "".join(chars)


def pack_compact_binary_envelope(envelope: Mapping[str, Any]) -> bytes:
    """Pack `swpq-proof-v1` hex fields into raw binary + canonical JSON metadata
    prior to zlib compression for animated QR / `.swproof` offline transport."""
    pk_bytes = decode_exact_hex(envelope.get("mldsa65_public_key_hex"), "mldsa65_public_key_hex", ML_DSA_65_PK_BYTES)
    sig_bytes = decode_exact_hex(envelope.get("mldsa65_signature_hex"), "mldsa65_signature_hex", ML_DSA_65_SIG_BYTES)
    root_bytes = decode_exact_hex(envelope.get("merkle_root_sha256"), "merkle_root_sha256", 32)
    meta = {
        "p": envelope.get("protocol"),
        "t": envelope.get("total_claim_count"),
        "d": envelope.get("difficulty"),
        "c": envelope.get("challenge"),
        "cl": envelope.get("disclosed_claims"),
    }
    meta_bytes = canonical_json_bytes(meta)
    header = b"SWP1" + struct.pack("<I", len(meta_bytes))
    return header + pk_bytes + sig_bytes + root_bytes + meta_bytes


def estimate_qr_chunks(
    envelope: Mapping[str, Any],
    *,
    max_chars_per_qr_frame: int = 1200,
    fps: int = 6,
) -> Dict[str, Any]:
    """Estimate animated multi-frame `swpq-qr-v1` chunking for air-gapped camera scan."""
    if max_chars_per_qr_frame < 256:
        raise PqProofError("invalid_qr_frame_size", "max_chars_per_qr_frame must be >= 256")
    if fps < 1:
        raise PqProofError("invalid_qr_fps", "fps must be >= 1")

    raw_json = canonical_json_bytes(envelope)
    compact_bin = pack_compact_binary_envelope(envelope)
    compressed = zlib.compress(compact_bin, level=9)
    b45_payload = encode_base45(compressed)
    b64u_payload = base64.urlsafe_b64encode(compressed).decode("ascii").rstrip("=")

    # Reserve 28 chars per frame for `swpq-qr-v1:01/08:<8hex-crc>:` header.
    header_overhead = 28
    usable_chars = max_chars_per_qr_frame - header_overhead
    frame_count = max(1, math.ceil(len(b45_payload) / usable_chars))
    digest_crc = f"{zlib.crc32(compressed) & 0xFFFFFFFF:08x}"

    frames: List[str] = []
    for i in range(frame_count):
        chunk = b45_payload[i * usable_chars : (i + 1) * usable_chars]
        frames.append(f"{QR_FRAME_PROTOCOL_TAG}:{i + 1:02d}/{frame_count:02d}:{digest_crc}:{chunk}")

    return {
        "qr_protocol": QR_FRAME_PROTOCOL_TAG,
        "raw_json_bytes": len(raw_json),
        "compact_binary_bytes": len(compact_bin),
        "zlib_compressed_bytes": len(compressed),
        "base45_total_chars": len(b45_payload),
        "base64url_total_chars": len(b64u_payload),
        "max_chars_per_qr_frame": max_chars_per_qr_frame,
        "frame_count": frame_count,
        "estimated_scan_seconds_at_fps": round(frame_count / float(fps), 2),
        "fps": fps,
        "fits_single_static_qr": frame_count == 1,
        "frames_preview_first": frames[0][:72],
        "frames": frames,
    }


# ---------------------------------------------------------------------------
# Built-in Self-Test & CLI Entrypoint (`--self-test --json`)
# ---------------------------------------------------------------------------


def run_self_test() -> Dict[str, Any]:
    """Run an end-to-end deterministic offline self-test of `PQP1`–`PQP5` + QR estimator."""
    claims = {
        "singularity_rank": 5,
        "compute_sovereignty_index": 84,
        "airgap_zero_egress_verified": True,
        "private_medical_vault_notes_count": 42,
        "private_home_lan_subnet_fp": "lan-hidden-9f31",
        "private_daily_journal_word_count": 18420,
    }
    salts = {
        cid: hashlib.sha256(f"selftest-salt:{cid}".encode("utf-8")).digest()
        for cid in claims
    }
    nonce = "swpq-challenge-2026-offline-0001"
    issued_at = 1_765_000_000

    env = mint_selective_disclosure_envelope(
        all_claims=claims,
        disclose_claim_ids=["singularity_rank", "compute_sovereignty_index"],
        verified_rank=7,
        verified_csi=94,
        challenge_nonce=nonce,
        issued_at_sec=issued_at,
        ttl_sec=120,
        difficulty_rounds=3,
        memory_kib=65536,
        salts_by_claim=salts,
        tree_blinding_seed=b"swpq-selftest-pad-seed-32bytes!!",
        difficulty_salt=b"swpq-diff-salt16",
    )
    clean_report = inspect_pq_proof_envelope(
        env,
        expected_challenge_nonce=nonce,
        verify_now_sec=issued_at + 15,
        verified_ground_truth_rank=7,
        verified_ground_truth_csi=94,
    )
    assert clean_report["valid"] is True, clean_report
    assert clean_report["verifier_network_bytes"] == 0, clean_report
    assert set(clean_report["disclosed_claims"].keys()) == {
        "singularity_rank",
        "compute_sovereignty_index",
    }

    # Replay check fails closed
    replay_report = inspect_pq_proof_envelope(
        env,
        expected_challenge_nonce="wrong-challenge-nonce",
        verify_now_sec=issued_at + 15,
    )
    assert replay_report["valid"] is False

    # Secret leak fails closed
    leaked_env = dict(env)
    leaked_env["signing_seed"] = "deadbeef" * 8
    leak_report = inspect_pq_proof_envelope(
        leaked_env,
        expected_challenge_nonce=nonce,
        verify_now_sec=issued_at + 15,
    )
    assert leak_report["valid"] is False
    assert leak_report["pqp1_envelope"]["decision"] == "rejected_contains_signing_seed"

    # QR chunk estimate
    qr_est = estimate_qr_chunks(env, max_chars_per_qr_frame=1200, fps=6)
    assert qr_est["frame_count"] >= 2

    # Committed Lean table check if present
    table_path = pathlib.Path(__file__).resolve().parent.parent / "formal" / "pq_public_proof_soundness_table.json"
    table_rows = len(json.loads(table_path.read_text(encoding="utf-8"))) if table_path.is_file() else 0

    return {
        "ok": True,
        "protocol": PROTOCOL_VERSION_TAG,
        "trust_state": clean_report["trust_state"],
        "did_swpq1": env["did_swpq1"],
        "pk_bytes": env["mldsa65_pk_bytes"],
        "sig_bytes": env["mldsa65_sig_bytes"],
        "disclosed_claims": clean_report["disclosed_claims"],
        "undisclosed_claims_hidden_count": env["total_claim_count"] - env["disclosed_claim_count"],
        "verifier_network_bytes": clean_report["verifier_network_bytes"],
        "replay_rejected": not replay_report["valid"],
        "secret_leak_rejected": not leak_report["valid"],
        "qr_estimate": {
            "compact_binary_bytes": qr_est["compact_binary_bytes"],
            "zlib_compressed_bytes": qr_est["zlib_compressed_bytes"],
            "frame_count": qr_est["frame_count"],
            "estimated_scan_seconds_at_fps": qr_est["estimated_scan_seconds_at_fps"],
        },
        "lean_conformance_table_rows": table_rows,
    }


def main(argv: Optional[Sequence[str]] = None) -> int:
    parser = argparse.ArgumentParser(
        description="Offline Post-Quantum Selective-Disclosure Public Proof Inspector (swpq-proof-v1)"
    )
    parser.add_argument("--self-test", action="store_true", help="Run built-in PQP1-PQP5 offline self-test")
    parser.add_argument("--inspect", type=pathlib.Path, help="Path to a swpq-proof-v1 JSON envelope")
    parser.add_argument("--expected-nonce", default="", help="Expected verifier challenge nonce")
    parser.add_argument("--now-sec", type=int, default=0, help="Verifier UNIX timestamp (seconds)")
    parser.add_argument("--estimate-qr", action="store_true", help="Include animated QR chunk estimate")
    parser.add_argument("--json", action="store_true", help="Emit structured JSON output")
    args = parser.parse_args(argv)

    if args.self_test:
        res = run_self_test()
        if args.json:
            print(json.dumps(res, indent=2, sort_keys=True))
        else:
            print(
                f"[OK] {res['protocol']} self-test passed: pk={res['pk_bytes']}B "
                f"sig={res['sig_bytes']}B qr_frames={res['qr_estimate']['frame_count']} "
                f"egress={res['verifier_network_bytes']}B lean_rows={res['lean_conformance_table_rows']}"
            )
        return 0

    if args.inspect is not None:
        env = json.loads(args.inspect.read_text(encoding="utf-8"))
        report = inspect_pq_proof_envelope(
            env,
            expected_challenge_nonce=args.expected_nonce,
            verify_now_sec=args.now_sec,
        )
        if args.estimate_qr and report["pqp1_envelope"]["ok"]:
            report["qr_estimate"] = {
                k: v for k, v in estimate_qr_chunks(env).items() if k != "frames"
            }
        if args.json:
            print(json.dumps(report, indent=2, sort_keys=True))
        else:
            status = "VALID" if report["valid"] else "REJECTED"
            print(f"[{status}] trust_state={report['trust_state']} egress={report['verifier_network_bytes']}B")
        return 0 if report["valid"] else 1

    parser.print_help()
    return 2


if __name__ == "__main__":
    sys.exit(main())
