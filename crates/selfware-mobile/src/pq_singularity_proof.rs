//! Post-Quantum Difficult-Key & Publicly Verifiable Selective-Disclosure Proof Protocol
//! (`selfware:swpq-proof-v1`) backed by NIST FIPS 204 (`ML-DSA-65`).
//!
//! Provides an offline, zero-cloud (`0 B` network egress) cryptographic attestation protocol
//! allowing a sovereign mobile device to prove selected verified device/singularity claims to any
//! third-party verifier without revealing private sibling claims:
//! 1. **Memory- & Compute-Hard Difficult-Key Derivation ([`derive_difficult_pq_signing_seed`]):**
//!    Expands a 256-bit root secret through a `Zeroizing<Vec<[u8; 64]>>` Balloon/Argon-inspired
//!    sequential + data-dependent SHA-256 scratchpad into a 32-byte FIPS 204 `ML-DSA-65` seed
//!    (`xi`) that is expensive to brute-force and zeroized on drop (`0 B` secret leakage).
//! 2. **Honest Prover Gate (`AGENTS.md` Rule 3):**
//!    [`issue_public_pq_proof`] validates all candidate [`SingularityClaim`]s against
//!    [`VerifiedDeviceGroundTruth`] and fails closed with [`PqProofError::DishonestClaimInflation`]
//!    if any rank, score, throughput metric, or artifact digest exceeds or mismatches local truth.
//! 3. **Blinded Domain-Separated Merkle Tree ([`BlindedSingularityMerkleTree`]):**
//!    Commits each claim with a fresh 256-bit CSPRNG salt using leaf prefix `0x00`, internal node
//!    prefix `0x01`, and blinded power-of-two padding prefix `0x02` to defeat second-preimage and
//!    tree-depth confusion attacks while keeping undisclosed leaves information-theoretically
//!    hidden behind 256-bit random salts.
//! 4. **Offline Public Verification ([`verify_public_pq_proof`]):**
//!    Verifies exact `ML-DSA-65` key (`1,952 B`) & signature (`3,309 B`) sizes, Bech32m/SHA-256
//!    public-key fingerprints, anti-replay challenge nonce, TTL window, minimum key-derivation
//!    difficulty, FIPS 204 `ML-DSA-65` signature, and every disclosed Merkle path 100% offline.

use std::collections::BTreeSet;
use std::fmt;

use ml_dsa::{
    EncodedVerifyingKey, Keypair as MlDsaKeypair, MlDsa65, Seed as MlDsaSeed,
    Signature as MlDsaSignature, SigningKey as MlDsaSigningKey, VerifyingKey as MlDsaVerifyingKey,
};
use rand::Rng;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use sha2::{Digest, Sha256};
use thiserror::Error;
use zeroize::{Zeroize, Zeroizing};

use crate::pq_identity::{ML_DSA_65_SEED_BYTES, ML_DSA_65_SIG_BYTES, ML_DSA_65_VK_BYTES};

/// Canonical protocol domain & FIPS 204 signing context for `swpq-proof-v1`.
pub const SWPQ_PROOF_V1_DOMAIN: &str = "selfware:swpq-proof-v1";

/// Compact binary wire magic header for [`PublicPqSingularityProof::to_compact_wire_bytes`].
pub const SWPQ_PROOF_WIRE_MAGIC: &[u8; 6] = b"SWPQP1";

/// BIP-350 Bech32m Human-Readable Part for `ML-DSA-65` public verifying key fingerprints (`swpqvk1...`).
pub const SWPQVK_BECH32M_HRP: &str = "swpqvk";

/// Merkle domain-separation tag prepended to every real claim leaf (`0x00`).
pub const MERKLE_LEAF_DOMAIN_TAG: u8 = 0x00;

/// Merkle domain-separation tag prepended to every internal parent node (`0x01`).
pub const MERKLE_INTERNAL_DOMAIN_TAG: u8 = 0x01;

/// Merkle domain-separation tag prepended to CSPRNG-blinded power-of-two padding leaves (`0x02`).
pub const MERKLE_PADDING_DOMAIN_TAG: u8 = 0x02;

/// Minimum allowed scratchpad size in KiB (`64 KiB` = `1,024` 64-byte blocks; forbids zero-work keys).
pub const MIN_DIFFICULTY_MEMORY_BLOCKS_KIB: u32 = 64;

/// Maximum allowed scratchpad size in KiB (`65,536 KiB` = `64 MiB`; caps memory against DoS).
pub const MAX_DIFFICULTY_MEMORY_BLOCKS_KIB: u32 = 65_536;

/// Minimum allowed full-buffer mixing rounds (`2` passes).
pub const MIN_DIFFICULTY_MIXING_ROUNDS: u32 = 2;

/// Maximum allowed full-buffer mixing rounds (`32` passes; caps CPU against DoS).
pub const MAX_DIFFICULTY_MIXING_ROUNDS: u32 = 32;

/// Maximum number of claims permitted in a single [`BlindedSingularityMerkleTree`].
pub const MAX_CLAIMS_PER_PROOF: usize = 64;

/// Maximum Merkle authentication path depth (`2^6 = 64` leaves).
pub const MAX_MERKLE_DEPTH: usize = 6;

/// Maximum allowed proof validity window (`7` days in seconds).
pub const MAX_PROOF_TTL_SECS: u64 = 7 * 24 * 3_600;

/// Memory- and compute-hardening parameters bound into difficult `ML-DSA-65` key derivation
/// and authenticated inside every [`PublicPqSingularityProof`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct DifficultyParams {
    /// Scratchpad memory footprint in KiB (`64..=65_536`; `1 KiB` = `16` 64-byte blocks).
    pub memory_blocks_kib: u32,
    /// Number of sequential + data-dependent SHA-256 mixing passes (`2..=32`).
    pub mixing_rounds: u32,
}

impl DifficultyParams {
    /// Floor work profile satisfying non-zero minimum bounds (`64 KiB`, `2` rounds) for fast tests.
    pub const fn fast_min_floor() -> Self {
        Self {
            memory_blocks_kib: MIN_DIFFICULTY_MEMORY_BLOCKS_KIB,
            mixing_rounds: MIN_DIFFICULTY_MIXING_ROUNDS,
        }
    }

    /// Balanced mobile interactive profile (`512 KiB` scratchpad, `3` mixing rounds).
    pub const fn interactive_mobile() -> Self {
        Self {
            memory_blocks_kib: 512,
            mixing_rounds: 3,
        }
    }

    /// High-margin sovereign identity profile (`2,048 KiB` scratchpad, `4` mixing rounds).
    pub const fn sovereign_high() -> Self {
        Self {
            memory_blocks_kib: 2_048,
            mixing_rounds: 4,
        }
    }

    /// Validate that both memory and round counts fall strictly within non-zero DoS-safe bounds.
    pub fn validate(&self) -> Result<(), PqProofError> {
        if !(MIN_DIFFICULTY_MEMORY_BLOCKS_KIB..=MAX_DIFFICULTY_MEMORY_BLOCKS_KIB)
            .contains(&self.memory_blocks_kib)
        {
            return Err(PqProofError::InvalidDifficultyParams(format!(
                "memory_blocks_kib={} outside [{}..={}]",
                self.memory_blocks_kib,
                MIN_DIFFICULTY_MEMORY_BLOCKS_KIB,
                MAX_DIFFICULTY_MEMORY_BLOCKS_KIB
            )));
        }
        if !(MIN_DIFFICULTY_MIXING_ROUNDS..=MAX_DIFFICULTY_MIXING_ROUNDS)
            .contains(&self.mixing_rounds)
        {
            return Err(PqProofError::InvalidDifficultyParams(format!(
                "mixing_rounds={} outside [{}..={}]",
                self.mixing_rounds, MIN_DIFFICULTY_MIXING_ROUNDS, MAX_DIFFICULTY_MIXING_ROUNDS
            )));
        }
        Ok(())
    }

    /// Return `true` iff both memory and round parameters meet or exceed `minimum`.
    pub fn meets_minimum(&self, minimum: &Self) -> bool {
        self.memory_blocks_kib >= minimum.memory_blocks_kib
            && self.mixing_rounds >= minimum.mixing_rounds
    }

    /// Total KiB-round work product (`memory_blocks_kib * mixing_rounds`).
    pub const fn work_kib_rounds(&self) -> u64 {
        (self.memory_blocks_kib as u64) * (self.mixing_rounds as u64)
    }
}

/// Typed fail-closed errors returned by the `swpq-proof-v1` prover and offline public verifier.
#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum PqProofError {
    /// Root 256-bit sovereign secret was all-zero.
    #[error("sovereign 256-bit root secret must be non-zero")]
    WeakRootSecret,
    /// Domain/context label was empty or exceeded length bounds.
    #[error("invalid key-derivation domain context: {0}")]
    InvalidDomainContext(String),
    /// Difficulty parameters fell outside allowed non-zero or DoS-capped bounds.
    #[error("invalid difficult-key parameters: {0}")]
    InvalidDifficultyParams(String),
    /// Proof difficulty did not meet the verifier's minimum difficulty policy.
    #[error("proof difficulty ({actual:?}) below required minimum ({required:?})")]
    InsufficientDifficulty {
        /// Difficulty attested in the proof.
        actual: DifficultyParams,
        /// Minimum difficulty required by the verifier.
        required: DifficultyParams,
    },
    /// Prover attempted to claim a rank, score, metric, or digest exceeding/mismatching local truth.
    #[error("honest prover gate rejected inflated or unverified claim: {0}")]
    DishonestClaimInflation(String),
    /// Claim payload failed structural or canonical encoding validation.
    #[error("invalid singularity claim encoding: {0}")]
    InvalidClaimEncoding(String),
    /// Claim set or disclosed index selection was empty, out-of-range, or duplicated.
    #[error("invalid selective-disclosure claim selection: {0}")]
    InvalidDisclosureSelection(String),
    /// Proof contained zero disclosed leaves.
    #[error("selective-disclosure proof must reveal at least one verified claim leaf")]
    EmptyDisclosure,
    /// Proof disclosed the same Merkle leaf index more than once.
    #[error("duplicate disclosed Merkle leaf index {0}")]
    DuplicateDisclosedLeaf(u32),
    /// Proof protocol identifier did not match `selfware:swpq-proof-v1`.
    #[error("unsupported PQ singularity proof protocol '{0}'")]
    UnsupportedProtocol(String),
    /// `ML-DSA-65` public verifying key length was not `1,952` bytes.
    #[error("invalid ML-DSA-65 verifying key length {actual} (expected {expected})")]
    InvalidKeyLength {
        /// Actual byte count observed.
        actual: usize,
        /// Expected byte count (`1,952`).
        expected: usize,
    },
    /// `ML-DSA-65` signature length was not `3,309` bytes.
    #[error("invalid ML-DSA-65 signature length {actual} (expected {expected})")]
    InvalidSignatureLength {
        /// Actual byte count observed.
        actual: usize,
        /// Expected byte count (`3,309`).
        expected: usize,
    },
    /// Public key SHA-256 or `swpqvk1...` Bech32m fingerprint mismatched expected/pinned identity.
    #[error("ML-DSA-65 public verifying key SHA-256 or Bech32m fingerprint mismatch")]
    PubkeyFingerprintMismatch,
    /// Verifier or prover challenge nonce was all-zero.
    #[error("32-byte anti-replay challenge nonce must be non-zero")]
    InvalidChallengeNonce,
    /// Proof challenge nonce did not match the verifier's expected anti-replay nonce.
    #[error("proof challenge nonce mismatch (replay or cross-session proof rejected)")]
    ChallengeNonceMismatch,
    /// Proof `issued_unix_sec` / `expires_unix_sec` window was inverted or exceeded max TTL.
    #[error("invalid proof timestamp window: {0}")]
    InvalidTimestampWindow(String),
    /// Proof `issued_unix_sec` lies strictly in the future relative to `now_unix_sec`.
    #[error("proof issued in the future (issued={issued_unix_sec}, now={now_unix_sec})")]
    ProofNotYetValid {
        /// Issuance timestamp on the proof.
        issued_unix_sec: u64,
        /// Verifier's current Unix timestamp.
        now_unix_sec: u64,
    },
    /// Proof TTL has expired relative to `now_unix_sec`.
    #[error("proof has expired (expires={expires_unix_sec}, now={now_unix_sec})")]
    ProofExpired {
        /// Expiration timestamp on the proof.
        expires_unix_sec: u64,
        /// Verifier's current Unix timestamp.
        now_unix_sec: u64,
    },
    /// NIST FIPS 204 `ML-DSA-65` signature failed cryptographic verification.
    #[error("NIST FIPS 204 ML-DSA-65 cryptographic signature verification failed")]
    SignatureVerificationFailed,
    /// Disclosed leaf failed domain-separated Merkle path recomputation against `merkle_root`.
    #[error("Merkle inclusion path failed verification for leaf index {leaf_index}")]
    MerkleProofMismatch {
        /// Disclosed leaf index whose authentication path failed.
        leaf_index: u32,
    },
    /// Compact binary wire proof framing was truncated or malformed.
    #[error("malformed compact wire proof: {0}")]
    MalformedWireProof(String),
}

/// Difficult-to-forge NIST FIPS 204 `ML-DSA-65` signing keypair whose 32-byte secret seed (`xi`)
/// is derived via [`derive_difficult_pq_signing_seed`] and zeroized automatically on drop.
pub struct DifficultPqKeypair {
    seed_xi: Zeroizing<[u8; ML_DSA_65_SEED_BYTES]>,
    domain_context: String,
    difficulty: DifficultyParams,
    verifying_key_bytes: Vec<u8>,
    verifying_key_sha256: [u8; 32],
    verifying_key_fingerprint_bech32m: String,
}

impl Drop for DifficultPqKeypair {
    fn drop(&mut self) {
        self.seed_xi.zeroize();
    }
}

impl fmt::Debug for DifficultPqKeypair {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DifficultPqKeypair")
            .field("seed_xi", &"[REDACTED 32B ML-DSA-65 SEED]")
            .field("domain_context", &self.domain_context)
            .field("difficulty", &self.difficulty)
            .field("verifying_key_bytes_len", &self.verifying_key_bytes.len())
            .field(
                "verifying_key_sha256",
                &hex::encode(self.verifying_key_sha256),
            )
            .field(
                "verifying_key_fingerprint_bech32m",
                &self.verifying_key_fingerprint_bech32m,
            )
            .finish()
    }
}

impl DifficultPqKeypair {
    /// Derive a difficult FIPS 204 `ML-DSA-65` keypair from a 32-byte sovereign root secret.
    pub fn derive(
        root_secret: &[u8; 32],
        domain_context: &str,
        difficulty: DifficultyParams,
    ) -> Result<Self, PqProofError> {
        let seed_xi = derive_difficult_pq_signing_seed(root_secret, domain_context, difficulty)?;
        let dsa_seed =
            MlDsaSeed::try_from(seed_xi.as_slice()).map_err(|_| PqProofError::WeakRootSecret)?;
        let sk = MlDsaSigningKey::<MlDsa65>::from_seed(&dsa_seed);
        let vk_encoded = sk.verifying_key().encode();
        let verifying_key_bytes = vk_encoded.as_slice().to_vec();
        if verifying_key_bytes.len() != ML_DSA_65_VK_BYTES {
            return Err(PqProofError::InvalidKeyLength {
                actual: verifying_key_bytes.len(),
                expected: ML_DSA_65_VK_BYTES,
            });
        }
        let verifying_key_sha256 = sha256_bytes(&verifying_key_bytes);
        let verifying_key_fingerprint_bech32m =
            encode_verifying_key_fingerprint_bech32m(&verifying_key_sha256);
        Ok(Self {
            seed_xi,
            domain_context: domain_context.trim().to_string(),
            difficulty,
            verifying_key_bytes,
            verifying_key_sha256,
            verifying_key_fingerprint_bech32m,
        })
    }

    /// Public `1,952 B` NIST FIPS 204 `ML-DSA-65` verifying key bytes.
    pub fn verifying_key_bytes(&self) -> &[u8] {
        &self.verifying_key_bytes
    }

    /// `32 B` SHA-256 digest of [`Self::verifying_key_bytes`].
    pub fn verifying_key_sha256(&self) -> &[u8; 32] {
        &self.verifying_key_sha256
    }

    /// BIP-350 Bech32m public key fingerprint (`swpqvk1...`).
    pub fn verifying_key_fingerprint_bech32m(&self) -> &str {
        &self.verifying_key_fingerprint_bech32m
    }

    /// Difficulty parameters bound into this keypair.
    pub fn difficulty(&self) -> DifficultyParams {
        self.difficulty
    }

    /// Domain context label bound into this keypair.
    pub fn domain_context(&self) -> &str {
        &self.domain_context
    }
}

/// Derive a memory- and compute-hardened 32-byte NIST FIPS 204 `ML-DSA-65` signing seed (`xi`)
/// from a 32-byte sovereign root secret, domain context label, and [`DifficultyParams`].
///
/// Allocates a `Zeroizing<Vec<[u8; 64]>>` scratchpad (`16` blocks per KiB) and executes:
/// 1. **Sequential Preimage-Hard Expansion** across all `memory_blocks_kib * 16` 64-byte blocks.
/// 2. **Multi-Round Hybrid Data-Dependent + Position-PRF SHA-256 Block Mixing** across
///    `mixing_rounds` full passes (Argon2id / Balloon-inspired construction).
/// 3. **Domain-Separated Seed Extraction** into `Zeroizing<[u8; 32]>` before zeroizing all
///    scratchpad memory on return/drop (`0 B` secret leakage).
pub fn derive_difficult_pq_signing_seed(
    root_secret: &[u8; 32],
    domain_context: &str,
    difficulty: DifficultyParams,
) -> Result<Zeroizing<[u8; ML_DSA_65_SEED_BYTES]>, PqProofError> {
    if root_secret.iter().all(|&b| b == 0) {
        return Err(PqProofError::WeakRootSecret);
    }
    let ctx = domain_context.trim();
    if ctx.is_empty() || ctx.len() > 128 {
        return Err(PqProofError::InvalidDomainContext(
            "domain_context must be 1..=128 non-whitespace-trimmed bytes".to_string(),
        ));
    }
    difficulty.validate()?;

    let n_blocks = (difficulty.memory_blocks_kib as usize) * 16;
    let mut scratchpad: Zeroizing<Vec<[u8; 64]>> = Zeroizing::new(vec![[0u8; 64]; n_blocks]);
    let ctx_len_le = (ctx.len() as u32).to_le_bytes();
    let mem_le = difficulty.memory_blocks_kib.to_le_bytes();
    let rnd_le = difficulty.mixing_rounds.to_le_bytes();

    // Derive a deterministic 64-bit domain salt for the position-dependent index stream.
    let domain_digest = Zeroizing::new({
        let mut h = Sha256::new();
        h.update(b"swpq-kdf-v1:domain-salt");
        h.update(ctx_len_le);
        h.update(ctx.as_bytes());
        h.update(mem_le);
        h.update(rnd_le);
        let d = h.finalize();
        let mut out = [0u8; 32];
        out.copy_from_slice(&d);
        out
    });
    let mut salt_u64_bytes = [0u8; 8];
    salt_u64_bytes.copy_from_slice(&domain_digest[..8]);
    let domain_salt = u64::from_le_bytes(salt_u64_bytes);

    // Phase 1: Sequential expansion across `scratchpad[0..n_blocks]`.
    let mut cnt: u64 = 0;
    let mut half0 = Zeroizing::new([0u8; 32]);
    let mut half1 = Zeroizing::new([0u8; 32]);
    {
        let mut h0 = Sha256::new();
        h0.update(b"swpq-kdf-v1:expand:0");
        h0.update(cnt.to_le_bytes());
        h0.update(root_secret);
        h0.update(ctx_len_le);
        h0.update(ctx.as_bytes());
        h0.update(mem_le);
        h0.update(rnd_le);
        half0.copy_from_slice(&h0.finalize());

        let mut h1 = Sha256::new();
        h1.update(b"swpq-kdf-v1:expand:1");
        h1.update(cnt.to_le_bytes());
        h1.update(half0.as_slice());
        h1.update(root_secret);
        half1.copy_from_slice(&h1.finalize());

        scratchpad[0][..32].copy_from_slice(half0.as_slice());
        scratchpad[0][32..].copy_from_slice(half1.as_slice());
        cnt = cnt.wrapping_add(1);
    }

    let mut prev_buf = Zeroizing::new([0u8; 64]);
    for m in 1..n_blocks {
        prev_buf.copy_from_slice(&scratchpad[m - 1]);
        let mut h0 = Sha256::new();
        h0.update([0x10]);
        h0.update(cnt.to_le_bytes());
        h0.update(prev_buf.as_slice());
        half0.copy_from_slice(&h0.finalize());

        let mut h1 = Sha256::new();
        h1.update([0x11]);
        h1.update(cnt.to_le_bytes());
        h1.update(half0.as_slice());
        h1.update(&prev_buf[32..64]);
        half1.copy_from_slice(&h1.finalize());

        scratchpad[m][..32].copy_from_slice(half0.as_slice());
        scratchpad[m][32..].copy_from_slice(half1.as_slice());
        cnt = cnt.wrapping_add(1);
    }

    // Phase 2: Multi-round sequential + data-dependent + PRF-indexed memory mixing.
    let mut cur_buf = Zeroizing::new([0u8; 64]);
    let mut dep_buf = Zeroizing::new([0u8; 64]);
    let mut prf_buf = Zeroizing::new([0u8; 64]);
    for t in 0..difficulty.mixing_rounds {
        let t_le = t.to_le_bytes();
        for m in 0..n_blocks {
            let prev_idx = if m == 0 { n_blocks - 1 } else { m - 1 };
            prev_buf.copy_from_slice(&scratchpad[prev_idx]);
            cur_buf.copy_from_slice(&scratchpad[m]);

            let mut a_bytes = [0u8; 8];
            a_bytes.copy_from_slice(&prev_buf[0..8]);
            let mut b_bytes = [0u8; 8];
            b_bytes.copy_from_slice(&cur_buf[32..40]);
            let dep_idx =
                ((u64::from_le_bytes(a_bytes) ^ u64::from_le_bytes(b_bytes)) as usize) % n_blocks;
            a_bytes.zeroize();
            b_bytes.zeroize();

            let prf_seed = ((t as u64) << 32) ^ (m as u64) ^ domain_salt;
            let prf_idx = (splitmix64(prf_seed) as usize) % n_blocks;
            dep_buf.copy_from_slice(&scratchpad[dep_idx]);
            prf_buf.copy_from_slice(&scratchpad[prf_idx]);

            let m_le = (m as u32).to_le_bytes();
            let mut h0 = Sha256::new();
            h0.update([0x20]);
            h0.update(cnt.to_le_bytes());
            h0.update(t_le);
            h0.update(m_le);
            h0.update(prev_buf.as_slice());
            h0.update(&dep_buf[..32]);
            h0.update(&prf_buf[32..]);
            half0.copy_from_slice(&h0.finalize());

            let mut h1 = Sha256::new();
            h1.update([0x21]);
            h1.update(cnt.to_le_bytes());
            h1.update(half0.as_slice());
            h1.update(&cur_buf[..32]);
            h1.update(&dep_buf[32..]);
            h1.update(&prf_buf[..32]);
            half1.copy_from_slice(&h1.finalize());

            scratchpad[m][..32].copy_from_slice(half0.as_slice());
            scratchpad[m][32..].copy_from_slice(half1.as_slice());
            cnt = cnt.wrapping_add(1);
        }
    }

    // Phase 3: Domain-separated final extraction of the 32-byte FIPS 204 ML-DSA-65 seed `xi`.
    let mut seed_xi = Zeroizing::new([0u8; ML_DSA_65_SEED_BYTES]);
    {
        let mut h = Sha256::new();
        h.update(b"swpq-kdf-v1:extract-mldsa65-xi");
        h.update(scratchpad[n_blocks - 1].as_slice());
        h.update(scratchpad[n_blocks / 2].as_slice());
        h.update(mem_le);
        h.update(rnd_le);
        h.update(ctx_len_le);
        h.update(ctx.as_bytes());
        seed_xi.copy_from_slice(&h.finalize());
    }
    scratchpad.zeroize();
    if seed_xi.iter().all(|&b| b == 0) {
        return Err(PqProofError::WeakRootSecret);
    }
    Ok(seed_xi)
}

#[inline]
fn splitmix64(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9e37_79b9_7f4a_7c15);
    x = (x ^ (x >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    x ^ (x >> 31)
}

#[inline]
fn sha256_bytes(input: &[u8]) -> [u8; 32] {
    let digest = Sha256::digest(input);
    let mut out = [0u8; 32];
    out.copy_from_slice(&digest);
    out
}

#[inline]
fn ct_eq_32(a: &[u8; 32], b: &[u8; 32]) -> bool {
    let mut diff = 0u8;
    for i in 0..32 {
        diff |= a[i] ^ b[i];
    }
    diff == 0
}

const BECH32_CHARSET: &[u8; 32] = b"qpzry9x8gf2tvdw0s3jn54khce6mua7l";
const BECH32M_CONST: u32 = 0x2bc8_30a3;

/// Encode a 32-byte `ML-DSA-65` verifying key SHA-256 digest as a BIP-350 Bech32m fingerprint (`swpqvk1...`).
pub fn encode_verifying_key_fingerprint_bech32m(vk_sha256: &[u8; 32]) -> String {
    let mut words_5bit = Vec::with_capacity(52);
    let mut acc: u32 = 0;
    let mut bits: u32 = 0;
    for &byte in vk_sha256 {
        acc = (acc << 8) | (byte as u32);
        bits += 8;
        while bits >= 5 {
            bits -= 5;
            words_5bit.push(((acc >> bits) & 31) as u8);
        }
    }
    if bits > 0 {
        words_5bit.push(((acc << (5 - bits)) & 31) as u8);
    }

    let mut polymod_in =
        Vec::with_capacity(SWPQVK_BECH32M_HRP.len() * 2 + 1 + words_5bit.len() + 6);
    for b in SWPQVK_BECH32M_HRP.bytes() {
        polymod_in.push(b >> 5);
    }
    polymod_in.push(0);
    for b in SWPQVK_BECH32M_HRP.bytes() {
        polymod_in.push(b & 31);
    }
    polymod_in.extend_from_slice(&words_5bit);
    polymod_in.extend_from_slice(&[0u8; 6]);

    const GEN: [u32; 5] = [
        0x3b6a_57b2,
        0x2650_8e6d,
        0x1ea1_19fa,
        0x3d42_33dd,
        0x2a14_62b3,
    ];
    let mut chk: u32 = 1;
    for &v in &polymod_in {
        let top = chk >> 25;
        chk = ((chk & 0x01ff_ffff) << 5) ^ (v as u32);
        for (i, &g) in GEN.iter().enumerate() {
            if ((top >> i) & 1) != 0 {
                chk ^= g;
            }
        }
    }
    let polymod = chk ^ BECH32M_CONST;
    let mut out = String::with_capacity(SWPQVK_BECH32M_HRP.len() + 1 + words_5bit.len() + 6);
    out.push_str(SWPQVK_BECH32M_HRP);
    out.push('1');
    for &w in &words_5bit {
        out.push(BECH32_CHARSET[w as usize] as char);
    }
    for i in 0..6 {
        let w = ((polymod >> (5 * (5 - i))) & 31) as usize;
        out.push(BECH32_CHARSET[w] as char);
    }
    out
}

/// Typed sovereign claim committed as a blinded leaf inside [`BlindedSingularityMerkleTree`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "claim_type", content = "value", rename_all = "snake_case")]
pub enum SingularityClaim {
    /// Hardware-biometric / secure-enclave human presence ceremony attested locally.
    HumanPresenceAttested(bool),
    /// Sovereign Self-Singularity progression rank and verified `0..=100` privacy/capability scores.
    SelfSingularityRank {
        /// Singularity progression level (`0..=10`).
        level: u8,
        /// Verified air-gap & sovereignty privacy score (`0..=100`).
        privacy_score: u8,
        /// Verified on-device capability score (`0..=100`).
        capability_score: u8,
    },
    /// Measured on-device mechanistic neural compute telemetry (`AGENTS.md` Rule 4).
    MechanisticComputeIndex {
        /// Compute Sovereignty Index (`0..=100`).
        csi_score: u8,
        /// Peak local decode throughput in tenths of tok/s (`425` = `42.5 tok/s`).
        peak_tok_per_sec_x10: u32,
        /// Effective transformer/looped layers executed locally (`>= 1`).
        effective_layers: u16,
    },
    /// Pinned SHA-256 digest of the active verified Model Safety Passport (`32 B`).
    #[serde(with = "serde_hex_32")]
    ModelSafetyPassportDigest([u8; 32]),
    /// Content-addressed SHA-256 digest of a named sovereign artifact (`1..=64` ASCII slug + `32 B`).
    SignedArtifactDigest {
        /// Bounded ASCII artifact category slug (e.g. `"micro_app_bundle"`, `"canonical_md"`).
        kind: String,
        /// Exact 32-byte SHA-256 digest of the local artifact bytes.
        #[serde(with = "serde_hex_32")]
        sha256: [u8; 32],
    },
}

impl SingularityClaim {
    /// Encode a [`SingularityClaim`] into deterministic, platform-independent canonical bytes
    /// suitable for domain-separated Merkle leaf hashing and compact wire serialization.
    pub fn canonical_bytes(&self) -> Result<Vec<u8>, PqProofError> {
        match self {
            Self::HumanPresenceAttested(present) => Ok(vec![0x01, u8::from(*present)]),
            Self::SelfSingularityRank {
                level,
                privacy_score,
                capability_score,
            } => {
                if *level > 10 || *privacy_score > 100 || *capability_score > 100 {
                    return Err(PqProofError::InvalidClaimEncoding(
                        "SelfSingularityRank requires level <= 10 and scores <= 100".to_string(),
                    ));
                }
                Ok(vec![0x02, *level, *privacy_score, *capability_score])
            }
            Self::MechanisticComputeIndex {
                csi_score,
                peak_tok_per_sec_x10,
                effective_layers,
            } => {
                if *csi_score > 100 || *effective_layers == 0 {
                    return Err(PqProofError::InvalidClaimEncoding(
                        "MechanisticComputeIndex requires csi_score <= 100 and effective_layers >= 1"
                            .to_string(),
                    ));
                }
                let mut out = Vec::with_capacity(8);
                out.push(0x03);
                out.push(*csi_score);
                out.extend_from_slice(&peak_tok_per_sec_x10.to_le_bytes());
                out.extend_from_slice(&effective_layers.to_le_bytes());
                Ok(out)
            }
            Self::ModelSafetyPassportDigest(digest) => {
                if digest.iter().all(|&b| b == 0) {
                    return Err(PqProofError::InvalidClaimEncoding(
                        "ModelSafetyPassportDigest must be non-zero".to_string(),
                    ));
                }
                let mut out = Vec::with_capacity(33);
                out.push(0x04);
                out.extend_from_slice(digest);
                Ok(out)
            }
            Self::SignedArtifactDigest { kind, sha256 } => {
                if kind.is_empty()
                    || kind.len() > 64
                    || !kind.bytes().all(|b| {
                        b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.' | b':')
                    })
                {
                    return Err(PqProofError::InvalidClaimEncoding(
                        "SignedArtifactDigest kind must be 1..=64 ASCII slug chars".to_string(),
                    ));
                }
                if sha256.iter().all(|&b| b == 0) {
                    return Err(PqProofError::InvalidClaimEncoding(
                        "SignedArtifactDigest sha256 must be non-zero".to_string(),
                    ));
                }
                let mut out = Vec::with_capacity(1 + 4 + kind.len() + 32);
                out.push(0x05);
                out.extend_from_slice(&(kind.len() as u32).to_le_bytes());
                out.extend_from_slice(kind.as_bytes());
                out.extend_from_slice(sha256);
                Ok(out)
            }
        }
    }

    /// Decode and validate a [`SingularityClaim`] from its exact [`Self::canonical_bytes`] slice.
    pub fn from_canonical_bytes(bytes: &[u8]) -> Result<Self, PqProofError> {
        let Some((&tag, rest)) = bytes.split_first() else {
            return Err(PqProofError::InvalidClaimEncoding(
                "empty canonical claim bytes".to_string(),
            ));
        };
        let claim = match tag {
            0x01 => {
                if rest.len() != 1 || rest[0] > 1 {
                    return Err(PqProofError::InvalidClaimEncoding(
                        "malformed HumanPresenceAttested bytes".to_string(),
                    ));
                }
                Self::HumanPresenceAttested(rest[0] == 1)
            }
            0x02 => {
                if rest.len() != 3 {
                    return Err(PqProofError::InvalidClaimEncoding(
                        "malformed SelfSingularityRank bytes".to_string(),
                    ));
                }
                Self::SelfSingularityRank {
                    level: rest[0],
                    privacy_score: rest[1],
                    capability_score: rest[2],
                }
            }
            0x03 => {
                if rest.len() != 7 {
                    return Err(PqProofError::InvalidClaimEncoding(
                        "malformed MechanisticComputeIndex bytes".to_string(),
                    ));
                }
                let csi_score = rest[0];
                let peak_tok_per_sec_x10 = u32::from_le_bytes([rest[1], rest[2], rest[3], rest[4]]);
                let effective_layers = u16::from_le_bytes([rest[5], rest[6]]);
                Self::MechanisticComputeIndex {
                    csi_score,
                    peak_tok_per_sec_x10,
                    effective_layers,
                }
            }
            0x04 => {
                if rest.len() != 32 {
                    return Err(PqProofError::InvalidClaimEncoding(
                        "malformed ModelSafetyPassportDigest bytes".to_string(),
                    ));
                }
                let mut d = [0u8; 32];
                d.copy_from_slice(rest);
                Self::ModelSafetyPassportDigest(d)
            }
            0x05 => {
                if rest.len() < 4 + 1 + 32 {
                    return Err(PqProofError::InvalidClaimEncoding(
                        "truncated SignedArtifactDigest bytes".to_string(),
                    ));
                }
                let klen = u32::from_le_bytes([rest[0], rest[1], rest[2], rest[3]]) as usize;
                if rest.len() != 4 + klen + 32 {
                    return Err(PqProofError::InvalidClaimEncoding(
                        "mismatched SignedArtifactDigest kind length".to_string(),
                    ));
                }
                let kind = std::str::from_utf8(&rest[4..4 + klen])
                    .map_err(|_| {
                        PqProofError::InvalidClaimEncoding("non-UTF8 artifact kind".to_string())
                    })?
                    .to_string();
                let mut sha256 = [0u8; 32];
                sha256.copy_from_slice(&rest[4 + klen..]);
                Self::SignedArtifactDigest { kind, sha256 }
            }
            other => {
                return Err(PqProofError::InvalidClaimEncoding(format!(
                    "unknown SingularityClaim tag 0x{other:02x}"
                )));
            }
        };
        let _ = claim.canonical_bytes()?;
        Ok(claim)
    }
}

/// Locally measured, hardware- and runtime-verified device state used by [`issue_public_pq_proof`]
/// to enforce the `AGENTS.md` Rule 3 Honest Prover Gate before signing any Merkle tree.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VerifiedDeviceGroundTruth {
    /// `true` iff hardware biometric / secure-enclave human presence ceremony succeeded locally.
    pub human_presence_verified: bool,
    /// Maximum verified Self-Singularity progression level achieved locally (`0..=10`).
    pub verified_singularity_level: u8,
    /// Measured local air-gap & sovereignty privacy score (`0..=100`).
    pub verified_privacy_score: u8,
    /// Measured local on-device capability score (`0..=100`).
    pub verified_capability_score: u8,
    /// Measured Compute Sovereignty Index (`0..=100`).
    pub verified_csi_score: u8,
    /// Measured peak on-device decode throughput (`tok/s * 10`).
    pub verified_peak_tok_per_sec_x10: u32,
    /// Measured effective transformer/looped layers executed locally.
    pub verified_effective_layers: u16,
    /// Pinned SHA-256 digest of the active verified Model Safety Passport, if present.
    pub active_safety_passport_digest: Option<[u8; 32]>,
    /// Verified `(kind, sha256)` local sovereign artifacts eligible for attestation.
    pub verified_artifacts: Vec<(String, [u8; 32])>,
}

impl VerifiedDeviceGroundTruth {
    /// Enforce the `AGENTS.md` Rule 3 Honest Prover Gate against a candidate [`SingularityClaim`].
    ///
    /// Refuses with [`PqProofError::DishonestClaimInflation`] if any claimed rank, score, or
    /// throughput metric exceeds local ground truth or if any claimed digest mismatches local truth.
    pub fn validate_honest_claim(&self, claim: &SingularityClaim) -> Result<(), PqProofError> {
        let _ = claim.canonical_bytes()?;
        match claim {
            SingularityClaim::HumanPresenceAttested(claimed_present) => {
                if *claimed_present && !self.human_presence_verified {
                    return Err(PqProofError::DishonestClaimInflation(
                        "claimed HumanPresenceAttested(true) without verified hardware presence"
                            .to_string(),
                    ));
                }
            }
            SingularityClaim::SelfSingularityRank {
                level,
                privacy_score,
                capability_score,
            } => {
                if *level > self.verified_singularity_level
                    || *privacy_score > self.verified_privacy_score
                    || *capability_score > self.verified_capability_score
                {
                    return Err(PqProofError::DishonestClaimInflation(format!(
                        "claimed SelfSingularityRank(level={level}, privacy={privacy_score}, capability={capability_score}) exceeds verified truth (level={}, privacy={}, capability={})",
                        self.verified_singularity_level,
                        self.verified_privacy_score,
                        self.verified_capability_score
                    )));
                }
            }
            SingularityClaim::MechanisticComputeIndex {
                csi_score,
                peak_tok_per_sec_x10,
                effective_layers,
            } => {
                if *csi_score > self.verified_csi_score
                    || *peak_tok_per_sec_x10 > self.verified_peak_tok_per_sec_x10
                    || *effective_layers > self.verified_effective_layers
                {
                    return Err(PqProofError::DishonestClaimInflation(format!(
                        "claimed MechanisticComputeIndex(csi={csi_score}, tok_x10={peak_tok_per_sec_x10}, layers={effective_layers}) exceeds verified truth (csi={}, tok_x10={}, layers={})",
                        self.verified_csi_score,
                        self.verified_peak_tok_per_sec_x10,
                        self.verified_effective_layers
                    )));
                }
            }
            SingularityClaim::ModelSafetyPassportDigest(digest) => {
                match &self.active_safety_passport_digest {
                    Some(verified) if ct_eq_32(digest, verified) => {}
                    _ => {
                        return Err(PqProofError::DishonestClaimInflation(
                            "claimed ModelSafetyPassportDigest mismatches verified local passport"
                                .to_string(),
                        ));
                    }
                }
            }
            SingularityClaim::SignedArtifactDigest { kind, sha256 } => {
                let matched = self
                    .verified_artifacts
                    .iter()
                    .any(|(k, d)| k == kind && ct_eq_32(d, sha256));
                if !matched {
                    return Err(PqProofError::DishonestClaimInflation(format!(
                        "claimed SignedArtifactDigest kind='{kind}' is absent or digest-mismatched in verified local truth"
                    )));
                }
            }
        }
        Ok(())
    }
}

/// Domain-separated (`0x00`) leaf commitment: `SHA256(0x00 || leaf_index_u32_le || salt_32 || canonical_claim_bytes)`.
pub fn compute_merkle_leaf_hash(
    leaf_index: u32,
    blinding_salt: &[u8; 32],
    claim: &SingularityClaim,
) -> Result<[u8; 32], PqProofError> {
    let canonical = claim.canonical_bytes()?;
    let mut h = Sha256::new();
    h.update([MERKLE_LEAF_DOMAIN_TAG]);
    h.update(leaf_index.to_le_bytes());
    h.update(blinding_salt);
    h.update(&canonical);
    let mut out = [0u8; 32];
    out.copy_from_slice(&h.finalize());
    Ok(out)
}

/// Domain-separated (`0x01`) internal Merkle parent node: `SHA256(0x01 || left_32 || right_32)`.
pub fn compute_merkle_internal_hash(left: &[u8; 32], right: &[u8; 32]) -> [u8; 32] {
    let mut h = Sha256::new();
    h.update([MERKLE_INTERNAL_DOMAIN_TAG]);
    h.update(left);
    h.update(right);
    let mut out = [0u8; 32];
    out.copy_from_slice(&h.finalize());
    out
}

fn compute_merkle_padding_hash(pad_index: u32, pad_salt: &[u8; 32]) -> [u8; 32] {
    let mut h = Sha256::new();
    h.update([MERKLE_PADDING_DOMAIN_TAG]);
    h.update(pad_index.to_le_bytes());
    h.update(pad_salt);
    let mut out = [0u8; 32];
    out.copy_from_slice(&h.finalize());
    out
}

/// Sibling authentication path from a single leaf up to the 32-byte `merkle_root`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MerkleInclusionProof {
    /// Bottom-to-top sibling node digests (`1..=MAX_MERKLE_DEPTH` entries of `32 B` each).
    #[serde(with = "serde_hex_vec_32")]
    pub sibling_hashes: Vec<[u8; 32]>,
}

impl MerkleInclusionProof {
    /// Recompute the candidate 32-byte Merkle root from `(leaf_index, blinding_salt, claim)`
    /// using strict `0x00` leaf and `0x01` internal-node domain separation.
    pub fn recompute_root(
        &self,
        leaf_index: u32,
        blinding_salt: &[u8; 32],
        claim: &SingularityClaim,
    ) -> Result<[u8; 32], PqProofError> {
        let depth = self.sibling_hashes.len();
        if depth == 0 || depth > MAX_MERKLE_DEPTH {
            return Err(PqProofError::MerkleProofMismatch { leaf_index });
        }
        if (leaf_index as u64) >= (1u64 << depth) {
            return Err(PqProofError::MerkleProofMismatch { leaf_index });
        }
        let mut current = compute_merkle_leaf_hash(leaf_index, blinding_salt, claim)?;
        for (lvl, sibling) in self.sibling_hashes.iter().enumerate() {
            let is_right_child = ((leaf_index >> lvl) & 1) == 1;
            current = if is_right_child {
                compute_merkle_internal_hash(sibling, &current)
            } else {
                compute_merkle_internal_hash(&current, sibling)
            };
        }
        Ok(current)
    }
}

/// Single selectively disclosed claim leaf bundled inside [`PublicPqSingularityProof`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DisclosedClaimLeaf {
    /// 0-based leaf position inside the committed Merkle tree (`0..2^depth`).
    pub leaf_index: u32,
    /// Disclosed typed sovereign claim.
    pub claim: SingularityClaim,
    /// Per-leaf 256-bit random blinding salt (`32 B`).
    #[serde(with = "serde_hex_32")]
    pub blinding_salt: [u8; 32],
    /// Domain-separated Merkle sibling authentication path up to `merkle_root`.
    pub inclusion_proof: MerkleInclusionProof,
}

/// Complete prover-side 256-bit blinded Merkle tree over `1..=MAX_CLAIMS_PER_PROOF` claims.
pub struct BlindedSingularityMerkleTree {
    claims: Vec<SingularityClaim>,
    leaf_salts: Zeroizing<Vec<[u8; 32]>>,
    layers: Vec<Vec<[u8; 32]>>,
    root: [u8; 32],
}

impl BlindedSingularityMerkleTree {
    /// Build a fresh CSPRNG-blinded domain-separated Merkle tree over `claims`.
    pub fn build(claims: &[SingularityClaim]) -> Result<Self, PqProofError> {
        if claims.is_empty() || claims.len() > MAX_CLAIMS_PER_PROOF {
            return Err(PqProofError::InvalidDisclosureSelection(format!(
                "claim count {} must be within 1..={MAX_CLAIMS_PER_PROOF}",
                claims.len()
            )));
        }
        let mut salts = Zeroizing::new(vec![[0u8; 32]; claims.len()]);
        for salt in salts.iter_mut() {
            rand::rng().fill_bytes(salt);
        }
        Self::build_with_salts(claims, salts)
    }

    fn build_with_salts(
        claims: &[SingularityClaim],
        leaf_salts: Zeroizing<Vec<[u8; 32]>>,
    ) -> Result<Self, PqProofError> {
        if claims.is_empty()
            || claims.len() > MAX_CLAIMS_PER_PROOF
            || claims.len() != leaf_salts.len()
        {
            return Err(PqProofError::InvalidDisclosureSelection(
                "invalid claim/salt count for Merkle tree".to_string(),
            ));
        }
        let capacity = claims.len().next_power_of_two().max(2);
        let mut base_layer = Vec::with_capacity(capacity);
        for (idx, (claim, salt)) in claims.iter().zip(leaf_salts.iter()).enumerate() {
            base_layer.push(compute_merkle_leaf_hash(idx as u32, salt, claim)?);
        }
        let mut pad_salt = Zeroizing::new([0u8; 32]);
        for pad_idx in claims.len()..capacity {
            rand::rng().fill_bytes(&mut *pad_salt);
            base_layer.push(compute_merkle_padding_hash(pad_idx as u32, &pad_salt));
        }

        let mut layers = vec![base_layer];
        while layers.last().is_some_and(|l| l.len() > 1) {
            let prev = layers.last().expect("checked non-empty");
            let mut next = Vec::with_capacity(prev.len() / 2);
            for pair in prev.as_chunks::<2>().0 {
                next.push(compute_merkle_internal_hash(&pair[0], &pair[1]));
            }
            layers.push(next);
        }
        let root = layers.last().expect("root layer")[0];
        Ok(Self {
            claims: claims.to_vec(),
            leaf_salts,
            layers,
            root,
        })
    }

    /// Committed 32-byte Merkle root digest.
    pub fn root(&self) -> [u8; 32] {
        self.root
    }

    /// Extract a [`DisclosedClaimLeaf`] (claim + 256-bit salt + sibling path) for `leaf_index`.
    pub fn disclose_leaf(&self, leaf_index: usize) -> Result<DisclosedClaimLeaf, PqProofError> {
        if leaf_index >= self.claims.len() {
            return Err(PqProofError::InvalidDisclosureSelection(format!(
                "disclosed leaf index {leaf_index} out of bounds (claims={})",
                self.claims.len()
            )));
        }
        let mut sibling_hashes = Vec::with_capacity(self.layers.len().saturating_sub(1));
        let mut idx = leaf_index;
        for layer in &self.layers[..self.layers.len() - 1] {
            let sib_idx = idx ^ 1;
            sibling_hashes.push(layer[sib_idx]);
            idx >>= 1;
        }
        Ok(DisclosedClaimLeaf {
            leaf_index: leaf_index as u32,
            claim: self.claims[leaf_index].clone(),
            blinding_salt: self.leaf_salts[leaf_index],
            inclusion_proof: MerkleInclusionProof { sibling_hashes },
        })
    }
}

/// Challenge-bound NIST FIPS 204 `ML-DSA-65` selective-disclosure proof (`selfware:swpq-proof-v1`).
///
/// Contains ONLY the `1,952 B` public verifying key, `3,309 B` signature, signed envelope metadata,
/// and the user-selected subset of [`DisclosedClaimLeaf`]s — zero undisclosed claims or secret keys.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PublicPqSingularityProof {
    /// Protocol tag (`"selfware:swpq-proof-v1"`).
    pub protocol: String,
    /// `1,952 B` NIST FIPS 204 `ML-DSA-65` public verifying key.
    #[serde(with = "serde_hex_bytes")]
    pub verifying_key_bytes: Vec<u8>,
    /// `32 B` SHA-256 digest of `verifying_key_bytes`.
    #[serde(with = "serde_hex_32")]
    pub verifying_key_sha256: [u8; 32],
    /// BIP-350 Bech32m public key fingerprint (`swpqvk1...`).
    pub verifying_key_fingerprint_bech32m: String,
    /// `3,309 B` NIST FIPS 204 `ML-DSA-65` signature over the canonical 142-byte statement.
    #[serde(with = "serde_hex_bytes")]
    pub signature_bytes: Vec<u8>,
    /// `32 B` root of the blinded domain-separated Merkle tree.
    #[serde(with = "serde_hex_32")]
    pub merkle_root: [u8; 32],
    /// `32 B` verifier anti-replay challenge nonce.
    #[serde(with = "serde_hex_32")]
    pub challenge_nonce: [u8; 32],
    /// Unix timestamp (seconds) when the proof was issued.
    pub issued_unix_sec: u64,
    /// Unix timestamp (seconds) when the proof expires.
    pub expires_unix_sec: u64,
    /// Memory- & compute-hardening parameters attested for the signing key.
    pub difficulty: DifficultyParams,
    /// Subset of selectively revealed claims with per-leaf 256-bit salts and Merkle paths.
    pub disclosed_leaves: Vec<DisclosedClaimLeaf>,
}

/// Build the exact 142-byte canonical signed statement:
/// `"selfware:swpq-proof-v1" || merkle_root_32 || challenge_nonce_32 || issued_u64_le || expires_u64_le || difficulty_8 || vk_sha256_32`.
pub fn build_canonical_swpq_proof_statement(
    merkle_root: &[u8; 32],
    challenge_nonce: &[u8; 32],
    issued_unix_sec: u64,
    expires_unix_sec: u64,
    difficulty: DifficultyParams,
    verifying_key_sha256: &[u8; 32],
) -> [u8; 142] {
    let mut stmt = [0u8; 142];
    let domain = SWPQ_PROOF_V1_DOMAIN.as_bytes();
    assert_eq!(domain.len(), 22, "SWPQ_PROOF_V1_DOMAIN must be 22 bytes");
    stmt[0..22].copy_from_slice(domain);
    stmt[22..54].copy_from_slice(merkle_root);
    stmt[54..86].copy_from_slice(challenge_nonce);
    stmt[86..94].copy_from_slice(&issued_unix_sec.to_le_bytes());
    stmt[94..102].copy_from_slice(&expires_unix_sec.to_le_bytes());
    stmt[102..106].copy_from_slice(&difficulty.memory_blocks_kib.to_le_bytes());
    stmt[106..110].copy_from_slice(&difficulty.mixing_rounds.to_le_bytes());
    stmt[110..142].copy_from_slice(verifying_key_sha256);
    stmt
}

impl PublicPqSingularityProof {
    /// Encode this proof into a compact deterministic binary wire frame (`~5.5 KiB` for 1 disclosed leaf).
    pub fn to_compact_wire_bytes(&self) -> Result<Vec<u8>, PqProofError> {
        if self.verifying_key_bytes.len() != ML_DSA_65_VK_BYTES {
            return Err(PqProofError::InvalidKeyLength {
                actual: self.verifying_key_bytes.len(),
                expected: ML_DSA_65_VK_BYTES,
            });
        }
        if self.signature_bytes.len() != ML_DSA_65_SIG_BYTES {
            return Err(PqProofError::InvalidSignatureLength {
                actual: self.signature_bytes.len(),
                expected: ML_DSA_65_SIG_BYTES,
            });
        }
        let mut out = Vec::with_capacity(5_600);
        out.extend_from_slice(SWPQ_PROOF_WIRE_MAGIC);
        out.extend_from_slice(&self.verifying_key_bytes);
        out.extend_from_slice(&self.signature_bytes);
        out.extend_from_slice(&self.merkle_root);
        out.extend_from_slice(&self.challenge_nonce);
        out.extend_from_slice(&self.issued_unix_sec.to_le_bytes());
        out.extend_from_slice(&self.expires_unix_sec.to_le_bytes());
        out.extend_from_slice(&self.difficulty.memory_blocks_kib.to_le_bytes());
        out.extend_from_slice(&self.difficulty.mixing_rounds.to_le_bytes());
        out.extend_from_slice(&(self.disclosed_leaves.len() as u16).to_le_bytes());
        for leaf in &self.disclosed_leaves {
            out.extend_from_slice(&leaf.leaf_index.to_le_bytes());
            out.extend_from_slice(&leaf.blinding_salt);
            let claim_bytes = leaf.claim.canonical_bytes()?;
            out.extend_from_slice(&(claim_bytes.len() as u16).to_le_bytes());
            out.extend_from_slice(&claim_bytes);
            out.push(leaf.inclusion_proof.sibling_hashes.len() as u8);
            for sib in &leaf.inclusion_proof.sibling_hashes {
                out.extend_from_slice(sib);
            }
        }
        Ok(out)
    }

    /// Decode a [`PublicPqSingularityProof`] from [`Self::to_compact_wire_bytes`].
    pub fn from_compact_wire_bytes(bytes: &[u8]) -> Result<Self, PqProofError> {
        const FIXED_HDR: usize =
            6 + ML_DSA_65_VK_BYTES + ML_DSA_65_SIG_BYTES + 32 + 32 + 8 + 8 + 8 + 2;
        if bytes.len() < FIXED_HDR || &bytes[..6] != SWPQ_PROOF_WIRE_MAGIC {
            return Err(PqProofError::MalformedWireProof(
                "missing SWPQP1 magic or truncated fixed header".to_string(),
            ));
        }
        let mut pos = 6;
        let verifying_key_bytes = bytes[pos..pos + ML_DSA_65_VK_BYTES].to_vec();
        pos += ML_DSA_65_VK_BYTES;
        let signature_bytes = bytes[pos..pos + ML_DSA_65_SIG_BYTES].to_vec();
        pos += ML_DSA_65_SIG_BYTES;
        let mut merkle_root = [0u8; 32];
        merkle_root.copy_from_slice(&bytes[pos..pos + 32]);
        pos += 32;
        let mut challenge_nonce = [0u8; 32];
        challenge_nonce.copy_from_slice(&bytes[pos..pos + 32]);
        pos += 32;
        let issued_unix_sec = u64::from_le_bytes(bytes[pos..pos + 8].try_into().expect("8B"));
        pos += 8;
        let expires_unix_sec = u64::from_le_bytes(bytes[pos..pos + 8].try_into().expect("8B"));
        pos += 8;
        let memory_blocks_kib = u32::from_le_bytes(bytes[pos..pos + 4].try_into().expect("4B"));
        pos += 4;
        let mixing_rounds = u32::from_le_bytes(bytes[pos..pos + 4].try_into().expect("4B"));
        pos += 4;
        let leaf_count = u16::from_le_bytes(bytes[pos..pos + 2].try_into().expect("2B")) as usize;
        pos += 2;
        if leaf_count > MAX_CLAIMS_PER_PROOF {
            return Err(PqProofError::MalformedWireProof(
                "too many leaves".to_string(),
            ));
        }

        let mut disclosed_leaves = Vec::with_capacity(leaf_count);
        for _ in 0..leaf_count {
            if pos + 4 + 32 + 2 > bytes.len() {
                return Err(PqProofError::MalformedWireProof(
                    "truncated leaf header".to_string(),
                ));
            }
            let leaf_index = u32::from_le_bytes(bytes[pos..pos + 4].try_into().expect("4B"));
            pos += 4;
            let mut blinding_salt = [0u8; 32];
            blinding_salt.copy_from_slice(&bytes[pos..pos + 32]);
            pos += 32;
            let claim_len =
                u16::from_le_bytes(bytes[pos..pos + 2].try_into().expect("2B")) as usize;
            pos += 2;
            if pos + claim_len + 1 > bytes.len() {
                return Err(PqProofError::MalformedWireProof(
                    "truncated claim payload".to_string(),
                ));
            }
            let claim = SingularityClaim::from_canonical_bytes(&bytes[pos..pos + claim_len])?;
            pos += claim_len;
            let depth = bytes[pos] as usize;
            pos += 1;
            if depth > MAX_MERKLE_DEPTH || pos + depth * 32 > bytes.len() {
                return Err(PqProofError::MalformedWireProof(
                    "truncated Merkle path".to_string(),
                ));
            }
            let mut sibling_hashes = Vec::with_capacity(depth);
            for _ in 0..depth {
                let mut sib = [0u8; 32];
                sib.copy_from_slice(&bytes[pos..pos + 32]);
                pos += 32;
                sibling_hashes.push(sib);
            }
            disclosed_leaves.push(DisclosedClaimLeaf {
                leaf_index,
                claim,
                blinding_salt,
                inclusion_proof: MerkleInclusionProof { sibling_hashes },
            });
        }
        if pos != bytes.len() {
            return Err(PqProofError::MalformedWireProof(
                "trailing garbage bytes".to_string(),
            ));
        }
        let verifying_key_sha256 = sha256_bytes(&verifying_key_bytes);
        let verifying_key_fingerprint_bech32m =
            encode_verifying_key_fingerprint_bech32m(&verifying_key_sha256);
        Ok(Self {
            protocol: SWPQ_PROOF_V1_DOMAIN.to_string(),
            verifying_key_bytes,
            verifying_key_sha256,
            verifying_key_fingerprint_bech32m,
            signature_bytes,
            merkle_root,
            challenge_nonce,
            issued_unix_sec,
            expires_unix_sec,
            difficulty: DifficultyParams {
                memory_blocks_kib,
                mixing_rounds,
            },
            disclosed_leaves,
        })
    }
}

/// Issue a challenge-bound NIST FIPS 204 `ML-DSA-65` selective-disclosure proof (`swpq-proof-v1`).
///
/// Enforces the `AGENTS.md` Rule 3 Honest Prover Gate across ALL `all_claims` against
/// `ground_truth`, builds a fresh 256-bit CSPRNG-blinded Merkle tree, signs the 142-byte
/// canonical statement with `keypair`, and emits ONLY the `disclose_indices` subset.
pub fn issue_public_pq_proof(
    keypair: &DifficultPqKeypair,
    all_claims: &[SingularityClaim],
    disclose_indices: &[usize],
    ground_truth: &VerifiedDeviceGroundTruth,
    challenge_nonce: [u8; 32],
    issued_unix_sec: u64,
    ttl_secs: u64,
) -> Result<PublicPqSingularityProof, PqProofError> {
    keypair.difficulty.validate()?;
    if challenge_nonce.iter().all(|&b| b == 0) {
        return Err(PqProofError::InvalidChallengeNonce);
    }
    if ttl_secs == 0 || ttl_secs > MAX_PROOF_TTL_SECS {
        return Err(PqProofError::InvalidTimestampWindow(format!(
            "ttl_secs={ttl_secs} must be within 1..={MAX_PROOF_TTL_SECS}"
        )));
    }
    let expires_unix_sec = issued_unix_sec.checked_add(ttl_secs).ok_or_else(|| {
        PqProofError::InvalidTimestampWindow("timestamp addition overflow".to_string())
    })?;
    if all_claims.is_empty() || all_claims.len() > MAX_CLAIMS_PER_PROOF {
        return Err(PqProofError::InvalidDisclosureSelection(format!(
            "all_claims count {} must be within 1..={MAX_CLAIMS_PER_PROOF}",
            all_claims.len()
        )));
    }
    if disclose_indices.is_empty() {
        return Err(PqProofError::EmptyDisclosure);
    }

    // AGENTS.md Rule 3 Honest Prover Gate: every committed claim must match verified local truth.
    for claim in all_claims {
        ground_truth.validate_honest_claim(claim)?;
    }

    let mut seen = BTreeSet::new();
    for &idx in disclose_indices {
        if idx >= all_claims.len() {
            return Err(PqProofError::InvalidDisclosureSelection(format!(
                "disclose index {idx} out of bounds for {} claims",
                all_claims.len()
            )));
        }
        if !seen.insert(idx) {
            return Err(PqProofError::DuplicateDisclosedLeaf(idx as u32));
        }
    }

    let tree = BlindedSingularityMerkleTree::build(all_claims)?;
    let merkle_root = tree.root();
    let statement = build_canonical_swpq_proof_statement(
        &merkle_root,
        &challenge_nonce,
        issued_unix_sec,
        expires_unix_sec,
        keypair.difficulty,
        &keypair.verifying_key_sha256,
    );

    let dsa_seed = MlDsaSeed::try_from(keypair.seed_xi.as_slice())
        .map_err(|_| PqProofError::WeakRootSecret)?;
    let sk = MlDsaSigningKey::<MlDsa65>::from_seed(&dsa_seed);
    let sig = sk
        .expanded_key()
        .sign_deterministic(&statement, SWPQ_PROOF_V1_DOMAIN.as_bytes())
        .map_err(|_| PqProofError::SignatureVerificationFailed)?;
    let sig_encoded = sig.encode();
    let signature_bytes = sig_encoded.as_slice().to_vec();
    if signature_bytes.len() != ML_DSA_65_SIG_BYTES {
        return Err(PqProofError::InvalidSignatureLength {
            actual: signature_bytes.len(),
            expected: ML_DSA_65_SIG_BYTES,
        });
    }

    let mut disclosed_leaves = Vec::with_capacity(disclose_indices.len());
    for &idx in disclose_indices {
        disclosed_leaves.push(tree.disclose_leaf(idx)?);
    }

    Ok(PublicPqSingularityProof {
        protocol: SWPQ_PROOF_V1_DOMAIN.to_string(),
        verifying_key_bytes: keypair.verifying_key_bytes.clone(),
        verifying_key_sha256: keypair.verifying_key_sha256,
        verifying_key_fingerprint_bech32m: keypair.verifying_key_fingerprint_bech32m.clone(),
        signature_bytes,
        merkle_root,
        challenge_nonce,
        issued_unix_sec,
        expires_unix_sec,
        difficulty: keypair.difficulty,
        disclosed_leaves,
    })
}

/// Structured offline verification receipt emitted by [`verify_public_pq_proof`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VerifiedPqProofReport {
    /// Always `true` when all cryptographic, timing, difficulty, and Merkle checks succeed.
    pub verified: bool,
    /// Verified protocol tag (`"selfware:swpq-proof-v1"`).
    pub protocol: String,
    /// Verified `32 B` SHA-256 digest of the `1,952 B` `ML-DSA-65` public key.
    #[serde(with = "serde_hex_32")]
    pub verifying_key_sha256: [u8; 32],
    /// Verified `swpqvk1...` Bech32m fingerprint of the public key.
    pub verifying_key_fingerprint_bech32m: String,
    /// Verified `32 B` Merkle root signed by `ML-DSA-65`.
    #[serde(with = "serde_hex_32")]
    pub merkle_root: [u8; 32],
    /// Verified key-derivation difficulty attested by the proof.
    pub difficulty: DifficultyParams,
    /// Exact subset of claims cryptographically verified against `merkle_root`.
    pub verified_claims: Vec<SingularityClaim>,
    /// Always `0` — 100% offline public verification with zero cloud/network traffic.
    pub cloud_bytes_sent: u64,
}

/// Verify a [`PublicPqSingularityProof`] 100% offline (`0 B` network) using ONLY public data.
///
/// Checks exact `ML-DSA-65` key (`1,952 B`) and signature (`3,309 B`) lengths, SHA-256 and
/// `swpqvk1...` Bech32m public-key fingerprints, optional pinned `expected_pubkey_sha256`,
/// anti-replay `expected_challenge_nonce`, `min_difficulty`, timestamp/TTL freshness against
/// `now_unix_sec`, NIST FIPS 204 `ML-DSA-65` signature validity, and every disclosed Merkle path.
pub fn verify_public_pq_proof(
    proof: &PublicPqSingularityProof,
    expected_challenge_nonce: &[u8; 32],
    now_unix_sec: u64,
    min_difficulty: DifficultyParams,
    expected_pubkey_sha256: Option<&[u8; 32]>,
) -> Result<VerifiedPqProofReport, PqProofError> {
    if proof.protocol != SWPQ_PROOF_V1_DOMAIN {
        return Err(PqProofError::UnsupportedProtocol(proof.protocol.clone()));
    }
    if proof.verifying_key_bytes.len() != ML_DSA_65_VK_BYTES {
        return Err(PqProofError::InvalidKeyLength {
            actual: proof.verifying_key_bytes.len(),
            expected: ML_DSA_65_VK_BYTES,
        });
    }
    if proof.signature_bytes.len() != ML_DSA_65_SIG_BYTES {
        return Err(PqProofError::InvalidSignatureLength {
            actual: proof.signature_bytes.len(),
            expected: ML_DSA_65_SIG_BYTES,
        });
    }

    let actual_vk_sha256 = sha256_bytes(&proof.verifying_key_bytes);
    if !ct_eq_32(&actual_vk_sha256, &proof.verifying_key_sha256) {
        return Err(PqProofError::PubkeyFingerprintMismatch);
    }
    let fp_raw = proof.verifying_key_fingerprint_bech32m.trim();
    let has_lower = fp_raw.bytes().any(|b| b.is_ascii_lowercase());
    let has_upper = fp_raw.bytes().any(|b| b.is_ascii_uppercase());
    if (has_lower && has_upper)
        || fp_raw.to_ascii_lowercase()
            != encode_verifying_key_fingerprint_bech32m(&actual_vk_sha256)
    {
        return Err(PqProofError::PubkeyFingerprintMismatch);
    }
    if let Some(pinned) = expected_pubkey_sha256 {
        if !ct_eq_32(&actual_vk_sha256, pinned) {
            return Err(PqProofError::PubkeyFingerprintMismatch);
        }
    }

    if expected_challenge_nonce.iter().all(|&b| b == 0)
        || proof.challenge_nonce.iter().all(|&b| b == 0)
    {
        return Err(PqProofError::InvalidChallengeNonce);
    }
    if !ct_eq_32(&proof.challenge_nonce, expected_challenge_nonce) {
        return Err(PqProofError::ChallengeNonceMismatch);
    }

    min_difficulty.validate()?;
    proof.difficulty.validate()?;
    if !proof.difficulty.meets_minimum(&min_difficulty) {
        return Err(PqProofError::InsufficientDifficulty {
            actual: proof.difficulty,
            required: min_difficulty,
        });
    }

    if proof.expires_unix_sec <= proof.issued_unix_sec {
        return Err(PqProofError::InvalidTimestampWindow(
            "expires_unix_sec must be strictly greater than issued_unix_sec".to_string(),
        ));
    }
    if proof.expires_unix_sec - proof.issued_unix_sec > MAX_PROOF_TTL_SECS {
        return Err(PqProofError::InvalidTimestampWindow(format!(
            "proof TTL exceeds maximum {MAX_PROOF_TTL_SECS}s"
        )));
    }
    if now_unix_sec < proof.issued_unix_sec {
        return Err(PqProofError::ProofNotYetValid {
            issued_unix_sec: proof.issued_unix_sec,
            now_unix_sec,
        });
    }
    if now_unix_sec > proof.expires_unix_sec {
        return Err(PqProofError::ProofExpired {
            expires_unix_sec: proof.expires_unix_sec,
            now_unix_sec,
        });
    }

    let statement = build_canonical_swpq_proof_statement(
        &proof.merkle_root,
        &proof.challenge_nonce,
        proof.issued_unix_sec,
        proof.expires_unix_sec,
        proof.difficulty,
        &actual_vk_sha256,
    );
    let vk_arr = EncodedVerifyingKey::<MlDsa65>::try_from(proof.verifying_key_bytes.as_slice())
        .map_err(|_| PqProofError::SignatureVerificationFailed)?;
    let vk = MlDsaVerifyingKey::<MlDsa65>::decode(&vk_arr);
    let sig = MlDsaSignature::<MlDsa65>::try_from(proof.signature_bytes.as_slice())
        .map_err(|_| PqProofError::SignatureVerificationFailed)?;
    if !vk.verify_with_context(&statement, SWPQ_PROOF_V1_DOMAIN.as_bytes(), &sig) {
        return Err(PqProofError::SignatureVerificationFailed);
    }

    if proof.disclosed_leaves.is_empty() {
        return Err(PqProofError::EmptyDisclosure);
    }
    if proof.disclosed_leaves.len() > MAX_CLAIMS_PER_PROOF {
        return Err(PqProofError::InvalidDisclosureSelection(
            "disclosed_leaves exceeds MAX_CLAIMS_PER_PROOF".to_string(),
        ));
    }
    let expected_depth = proof.disclosed_leaves[0]
        .inclusion_proof
        .sibling_hashes
        .len();
    if expected_depth == 0 || expected_depth > MAX_MERKLE_DEPTH {
        return Err(PqProofError::MerkleProofMismatch {
            leaf_index: proof.disclosed_leaves[0].leaf_index,
        });
    }

    let mut seen_indices = BTreeSet::new();
    let mut verified_claims = Vec::with_capacity(proof.disclosed_leaves.len());
    for leaf in &proof.disclosed_leaves {
        if !seen_indices.insert(leaf.leaf_index) {
            return Err(PqProofError::DuplicateDisclosedLeaf(leaf.leaf_index));
        }
        if leaf.inclusion_proof.sibling_hashes.len() != expected_depth {
            return Err(PqProofError::MerkleProofMismatch {
                leaf_index: leaf.leaf_index,
            });
        }
        let candidate_root = leaf.inclusion_proof.recompute_root(
            leaf.leaf_index,
            &leaf.blinding_salt,
            &leaf.claim,
        )?;
        if !ct_eq_32(&candidate_root, &proof.merkle_root) {
            return Err(PqProofError::MerkleProofMismatch {
                leaf_index: leaf.leaf_index,
            });
        }
        verified_claims.push(leaf.claim.clone());
    }

    Ok(VerifiedPqProofReport {
        verified: true,
        protocol: SWPQ_PROOF_V1_DOMAIN.to_string(),
        verifying_key_sha256: actual_vk_sha256,
        verifying_key_fingerprint_bech32m: encode_verifying_key_fingerprint_bech32m(
            &actual_vk_sha256,
        ),
        merkle_root: proof.merkle_root,
        difficulty: proof.difficulty,
        verified_claims,
        cloud_bytes_sent: 0,
    })
}

mod serde_hex_32 {
    use super::*;

    pub(super) fn serialize<S: Serializer>(
        bytes: &[u8; 32],
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&hex::encode(bytes))
    }

    pub(super) fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<[u8; 32], D::Error> {
        let s = String::deserialize(deserializer)?;
        let raw = hex::decode(s).map_err(serde::de::Error::custom)?;
        if raw.len() != 32 {
            return Err(serde::de::Error::custom(format!(
                "expected 32-byte hex digest, got {} bytes",
                raw.len()
            )));
        }
        let mut out = [0u8; 32];
        out.copy_from_slice(&raw);
        Ok(out)
    }
}

mod serde_hex_vec_32 {
    use super::*;

    pub(super) fn serialize<S: Serializer>(
        items: &[[u8; 32]],
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        let encoded: Vec<String> = items.iter().map(hex::encode).collect();
        encoded.serialize(serializer)
    }

    pub(super) fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Vec<[u8; 32]>, D::Error> {
        let items = Vec::<String>::deserialize(deserializer)?;
        let mut out = Vec::with_capacity(items.len());
        for s in items {
            let raw = hex::decode(s).map_err(serde::de::Error::custom)?;
            if raw.len() != 32 {
                return Err(serde::de::Error::custom(format!(
                    "expected 32-byte hex sibling, got {} bytes",
                    raw.len()
                )));
            }
            let mut arr = [0u8; 32];
            arr.copy_from_slice(&raw);
            out.push(arr);
        }
        Ok(out)
    }
}

mod serde_hex_bytes {
    use super::*;

    pub(super) fn serialize<S: Serializer>(bytes: &[u8], serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&hex::encode(bytes))
    }

    pub(super) fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Vec<u8>, D::Error> {
        let s = String::deserialize(deserializer)?;
        hex::decode(s).map_err(serde::de::Error::custom)
    }
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use super::*;

    fn sample_ground_truth() -> VerifiedDeviceGroundTruth {
        VerifiedDeviceGroundTruth {
            human_presence_verified: true,
            verified_singularity_level: 7,
            verified_privacy_score: 98,
            verified_capability_score: 91,
            verified_csi_score: 89,
            verified_peak_tok_per_sec_x10: 435,
            verified_effective_layers: 36,
            active_safety_passport_digest: Some([0xA5; 32]),
            verified_artifacts: vec![
                ("micro_app_bundle".to_string(), [0x5B; 32]),
                ("private_journal_vault".to_string(), [0xDE; 32]),
            ],
        }
    }

    fn sample_claims() -> Vec<SingularityClaim> {
        vec![
            SingularityClaim::HumanPresenceAttested(true),
            SingularityClaim::SelfSingularityRank {
                level: 7,
                privacy_score: 98,
                capability_score: 91,
            },
            SingularityClaim::MechanisticComputeIndex {
                csi_score: 89,
                peak_tok_per_sec_x10: 435,
                effective_layers: 36,
            },
            SingularityClaim::ModelSafetyPassportDigest([0xA5; 32]),
            SingularityClaim::SignedArtifactDigest {
                kind: "private_journal_vault".to_string(),
                sha256: [0xDE; 32],
            },
        ]
    }

    #[test]
    fn difficult_key_derivation_is_deterministic_and_domain_separated() {
        let root = [0x42u8; 32];
        let diff = DifficultyParams::fast_min_floor();
        let s1 = derive_difficult_pq_signing_seed(&root, "device-attest-v1", diff).expect("seed 1");
        let s2 = derive_difficult_pq_signing_seed(&root, "device-attest-v1", diff).expect("seed 2");
        assert_eq!(*s1, *s2);

        let s_ctx =
            derive_difficult_pq_signing_seed(&root, "device-attest-v2", diff).expect("ctx seed");
        assert_ne!(*s1, *s_ctx);

        let mut root2 = root;
        root2[31] ^= 0x01;
        let s_root =
            derive_difficult_pq_signing_seed(&root2, "device-attest-v1", diff).expect("root2 seed");
        assert_ne!(*s1, *s_root);

        let diff_more_rounds = DifficultyParams {
            memory_blocks_kib: diff.memory_blocks_kib,
            mixing_rounds: diff.mixing_rounds + 1,
        };
        let s_rnd = derive_difficult_pq_signing_seed(&root, "device-attest-v1", diff_more_rounds)
            .expect("round seed");
        assert_ne!(*s1, *s_rnd);
    }

    #[test]
    fn difficult_key_derivation_enforces_nonzero_min_and_dos_max_bounds() {
        let root = [0x11u8; 32];
        assert_eq!(
            derive_difficult_pq_signing_seed(&[0u8; 32], "ctx", DifficultyParams::fast_min_floor()),
            Err(PqProofError::WeakRootSecret)
        );
        assert!(matches!(
            derive_difficult_pq_signing_seed(&root, "   ", DifficultyParams::fast_min_floor()),
            Err(PqProofError::InvalidDomainContext(_))
        ));
        assert!(matches!(
            derive_difficult_pq_signing_seed(
                &root,
                &"x".repeat(129),
                DifficultyParams::fast_min_floor()
            ),
            Err(PqProofError::InvalidDomainContext(_))
        ));
        for bad in [
            DifficultyParams {
                memory_blocks_kib: MIN_DIFFICULTY_MEMORY_BLOCKS_KIB - 1,
                mixing_rounds: 2,
            },
            DifficultyParams {
                memory_blocks_kib: MAX_DIFFICULTY_MEMORY_BLOCKS_KIB + 1,
                mixing_rounds: 2,
            },
            DifficultyParams {
                memory_blocks_kib: MIN_DIFFICULTY_MEMORY_BLOCKS_KIB,
                mixing_rounds: 1,
            },
            DifficultyParams {
                memory_blocks_kib: MIN_DIFFICULTY_MEMORY_BLOCKS_KIB,
                mixing_rounds: MAX_DIFFICULTY_MIXING_ROUNDS + 1,
            },
        ] {
            assert!(matches!(
                derive_difficult_pq_signing_seed(&root, "ctx", bad),
                Err(PqProofError::InvalidDifficultyParams(_))
            ));
        }
    }

    #[test]
    fn difficult_keypair_debug_redacts_secret_seed_zero_leakage() {
        let root = [0x77u8; 32];
        let diff = DifficultyParams::fast_min_floor();
        let raw_seed = derive_difficult_pq_signing_seed(&root, "redact-check", diff).expect("seed");
        let kp = DifficultPqKeypair::derive(&root, "redact-check", diff).expect("keypair");
        let dbg = format!("{kp:?}");
        assert!(dbg.contains("[REDACTED 32B ML-DSA-65 SEED]"));
        assert!(!dbg.contains(&hex::encode(*raw_seed)));
        assert!(!dbg.contains(&hex::encode(root)));
    }

    #[test]
    fn full_roundtrip_multi_claim_selective_single_leaf_disclosure_and_latency() {
        let root = [0x33u8; 32];
        let diff = DifficultyParams::interactive_mobile();
        let t_kdf = Instant::now();
        let kp = DifficultPqKeypair::derive(&root, "swpq-mobile-main", diff).expect("derive kp");
        let kdf_us = t_kdf.elapsed().as_micros();

        let claims = sample_claims();
        let truth = sample_ground_truth();
        let challenge = [0x9Cu8; 32];
        let t_sign = Instant::now();
        let proof =
            issue_public_pq_proof(&kp, &claims, &[2], &truth, challenge, 1_770_000_000, 300)
                .expect("issue single-leaf proof");
        let sign_us = t_sign.elapsed().as_micros();

        assert_eq!(proof.verifying_key_bytes.len(), ML_DSA_65_VK_BYTES);
        assert_eq!(proof.signature_bytes.len(), ML_DSA_65_SIG_BYTES);
        assert_eq!(proof.disclosed_leaves.len(), 1);
        assert!(proof
            .verifying_key_fingerprint_bech32m
            .starts_with("swpqvk1"));

        let wire = proof.to_compact_wire_bytes().expect("compact wire");
        assert!(wire.len() < 6_000, "compact wire size={}", wire.len());

        let t_ver = Instant::now();
        let report = verify_public_pq_proof(
            &proof,
            &challenge,
            1_770_000_120,
            DifficultyParams::fast_min_floor(),
            Some(kp.verifying_key_sha256()),
        )
        .expect("offline public verification must pass");
        let verify_us = t_ver.elapsed().as_micros();

        assert!(report.verified);
        assert_eq!(report.cloud_bytes_sent, 0);
        assert_eq!(report.verified_claims, vec![claims[2].clone()]);
        println!(
            "BENCH_SWPQ_PROOF kdf_us={kdf_us} sign_us={sign_us} verify_us={verify_us} wire_bytes={}",
            wire.len()
        );
    }

    #[test]
    fn selective_multi_leaf_subset_disclosure_across_non_power_of_two_trees() {
        let kp = DifficultPqKeypair::derive(
            &[0x55u8; 32],
            "tree-shapes",
            DifficultyParams::fast_min_floor(),
        )
        .expect("kp");
        let truth = sample_ground_truth();
        let all = sample_claims();
        let challenge = [0x21u8; 32];

        for count in 1..=all.len() {
            let subset = &all[..count];
            let disclose: Vec<usize> = if count >= 3 {
                vec![0, count - 1]
            } else {
                vec![0]
            };
            let proof =
                issue_public_pq_proof(&kp, subset, &disclose, &truth, challenge, 1_770_000_000, 60)
                    .expect("issue");
            let rep = verify_public_pq_proof(
                &proof,
                &challenge,
                1_770_000_010,
                DifficultyParams::fast_min_floor(),
                None,
            )
            .expect("verify");
            assert_eq!(rep.verified_claims.len(), disclose.len());
        }
    }

    #[test]
    fn undisclosed_private_claims_never_appear_in_json_or_compact_wire_bytes() {
        let kp = DifficultPqKeypair::derive(
            &[0x66u8; 32],
            "privacy-audit",
            DifficultyParams::fast_min_floor(),
        )
        .expect("kp");
        let secret_passport = [0xEEu8; 32];
        let secret_artifact_hash = [0xDDu8; 32];
        let mut truth = sample_ground_truth();
        truth.active_safety_passport_digest = Some(secret_passport);
        truth.verified_artifacts.push((
            "ultra_private_medical_diary".to_string(),
            secret_artifact_hash,
        ));

        let claims = vec![
            SingularityClaim::HumanPresenceAttested(true),
            SingularityClaim::SelfSingularityRank {
                level: 7,
                privacy_score: 98,
                capability_score: 91,
            },
            SingularityClaim::ModelSafetyPassportDigest(secret_passport),
            SingularityClaim::SignedArtifactDigest {
                kind: "ultra_private_medical_diary".to_string(),
                sha256: secret_artifact_hash,
            },
        ];

        // Reveal ONLY index 0 (`HumanPresenceAttested(true)`).
        let proof =
            issue_public_pq_proof(&kp, &claims, &[0], &truth, [0x44u8; 32], 1_770_000_000, 120)
                .expect("issue");

        let json_str = serde_json::to_string(&proof).expect("json");
        let wire_bytes = proof.to_compact_wire_bytes().expect("wire");

        assert!(!json_str.contains("ultra_private_medical_diary"));
        assert!(!json_str.contains(&hex::encode(secret_passport)));
        assert!(!json_str.contains(&hex::encode(secret_artifact_hash)));
        assert!(!json_str.contains("self_singularity_rank"));

        assert!(!wire_bytes
            .windows(b"ultra_private_medical_diary".len())
            .any(|w| w == b"ultra_private_medical_diary"));
        assert!(!wire_bytes.windows(32).any(|w| w == secret_passport));
        assert!(!wire_bytes.windows(32).any(|w| w == secret_artifact_hash));
    }

    #[test]
    fn compact_wire_and_json_serialization_roundtrip_exact_equality() {
        let kp = DifficultPqKeypair::derive(
            &[0x88u8; 32],
            "wire-json-rt",
            DifficultyParams::fast_min_floor(),
        )
        .expect("kp");
        let challenge = [0x19u8; 32];
        let proof = issue_public_pq_proof(
            &kp,
            &sample_claims(),
            &[1, 3],
            &sample_ground_truth(),
            challenge,
            1_770_000_000,
            600,
        )
        .expect("issue");

        let wire = proof.to_compact_wire_bytes().expect("to wire");
        let from_wire =
            PublicPqSingularityProof::from_compact_wire_bytes(&wire).expect("from wire");
        assert_eq!(proof, from_wire);

        let json = serde_json::to_vec(&proof).expect("to json");
        let from_json: PublicPqSingularityProof = serde_json::from_slice(&json).expect("from json");
        assert_eq!(proof, from_json);

        verify_public_pq_proof(
            &from_wire,
            &challenge,
            1_770_000_050,
            DifficultyParams::fast_min_floor(),
            Some(kp.verifying_key_sha256()),
        )
        .expect("verified from wire");
    }

    #[test]
    fn tampered_signature_single_bit_flip_rejected() {
        let kp = DifficultPqKeypair::derive(
            &[0x91u8; 32],
            "sig-tamper",
            DifficultyParams::fast_min_floor(),
        )
        .expect("kp");
        let challenge = [0x31u8; 32];
        let base = issue_public_pq_proof(
            &kp,
            &sample_claims(),
            &[0],
            &sample_ground_truth(),
            challenge,
            1_770_000_000,
            300,
        )
        .expect("issue");

        for byte_idx in [0usize, ML_DSA_65_SIG_BYTES / 2, ML_DSA_65_SIG_BYTES - 1] {
            let mut tampered = base.clone();
            tampered.signature_bytes[byte_idx] ^= 0x01;
            assert_eq!(
                verify_public_pq_proof(
                    &tampered,
                    &challenge,
                    1_770_000_010,
                    DifficultyParams::fast_min_floor(),
                    None
                ),
                Err(PqProofError::SignatureVerificationFailed)
            );
        }
    }

    #[test]
    fn wrong_verifying_public_key_and_pinned_fingerprint_mismatch_rejected() {
        let kp1 = DifficultPqKeypair::derive(
            &[0xA1u8; 32],
            "wrong-vk",
            DifficultyParams::fast_min_floor(),
        )
        .expect("kp1");
        let kp2 = DifficultPqKeypair::derive(
            &[0xA2u8; 32],
            "wrong-vk",
            DifficultyParams::fast_min_floor(),
        )
        .expect("kp2");
        let challenge = [0x51u8; 32];
        let proof = issue_public_pq_proof(
            &kp1,
            &sample_claims(),
            &[0],
            &sample_ground_truth(),
            challenge,
            1_770_000_000,
            300,
        )
        .expect("issue");

        // Pinned pubkey mismatch fails before signature verification.
        assert_eq!(
            verify_public_pq_proof(
                &proof,
                &challenge,
                1_770_000_010,
                DifficultyParams::fast_min_floor(),
                Some(kp2.verifying_key_sha256()),
            ),
            Err(PqProofError::PubkeyFingerprintMismatch)
        );

        // Replacing verifying_key_bytes + fingerprints with kp2's public key fails FIPS 204 sig check.
        let mut swapped = proof.clone();
        swapped.verifying_key_bytes = kp2.verifying_key_bytes().to_vec();
        swapped.verifying_key_sha256 = *kp2.verifying_key_sha256();
        swapped.verifying_key_fingerprint_bech32m =
            kp2.verifying_key_fingerprint_bech32m().to_string();
        assert_eq!(
            verify_public_pq_proof(
                &swapped,
                &challenge,
                1_770_000_010,
                DifficultyParams::fast_min_floor(),
                None
            ),
            Err(PqProofError::SignatureVerificationFailed)
        );
    }

    #[test]
    fn invalid_ml_dsa_65_key_and_signature_lengths_rejected() {
        let kp = DifficultPqKeypair::derive(
            &[0xB1u8; 32],
            "len-checks",
            DifficultyParams::fast_min_floor(),
        )
        .expect("kp");
        let challenge = [0x61u8; 32];
        let base = issue_public_pq_proof(
            &kp,
            &sample_claims(),
            &[0],
            &sample_ground_truth(),
            challenge,
            1_770_000_000,
            300,
        )
        .expect("issue");

        let mut short_vk = base.clone();
        short_vk.verifying_key_bytes.pop();
        assert!(matches!(
            verify_public_pq_proof(
                &short_vk,
                &challenge,
                1_770_000_010,
                DifficultyParams::fast_min_floor(),
                None
            ),
            Err(PqProofError::InvalidKeyLength { .. })
        ));

        let mut long_sig = base;
        long_sig.signature_bytes.push(0xAA);
        assert!(matches!(
            verify_public_pq_proof(
                &long_sig,
                &challenge,
                1_770_000_010,
                DifficultyParams::fast_min_floor(),
                None
            ),
            Err(PqProofError::InvalidSignatureLength { .. })
        ));
    }

    #[test]
    fn replayed_or_mismatched_challenge_nonce_rejected() {
        let kp = DifficultPqKeypair::derive(
            &[0xB2u8; 32],
            "nonce-replay",
            DifficultyParams::fast_min_floor(),
        )
        .expect("kp");
        let nonce_a = [0x71u8; 32];
        let nonce_b = [0x72u8; 32];
        let proof = issue_public_pq_proof(
            &kp,
            &sample_claims(),
            &[0],
            &sample_ground_truth(),
            nonce_a,
            1_770_000_000,
            300,
        )
        .expect("issue");

        assert_eq!(
            verify_public_pq_proof(
                &proof,
                &nonce_b,
                1_770_000_010,
                DifficultyParams::fast_min_floor(),
                None
            ),
            Err(PqProofError::ChallengeNonceMismatch)
        );
        assert_eq!(
            verify_public_pq_proof(
                &proof,
                &[0u8; 32],
                1_770_000_010,
                DifficultyParams::fast_min_floor(),
                None
            ),
            Err(PqProofError::InvalidChallengeNonce)
        );
    }

    #[test]
    fn expired_ttl_and_future_issued_timestamp_rejected() {
        let kp = DifficultPqKeypair::derive(
            &[0xB3u8; 32],
            "ttl-window",
            DifficultyParams::fast_min_floor(),
        )
        .expect("kp");
        let challenge = [0x73u8; 32];
        let proof = issue_public_pq_proof(
            &kp,
            &sample_claims(),
            &[0],
            &sample_ground_truth(),
            challenge,
            1_770_000_100,
            60,
        )
        .expect("issue");

        assert!(matches!(
            verify_public_pq_proof(
                &proof,
                &challenge,
                1_770_000_161,
                DifficultyParams::fast_min_floor(),
                None
            ),
            Err(PqProofError::ProofExpired { .. })
        ));
        assert!(matches!(
            verify_public_pq_proof(
                &proof,
                &challenge,
                1_770_000_099,
                DifficultyParams::fast_min_floor(),
                None
            ),
            Err(PqProofError::ProofNotYetValid { .. })
        ));
        assert!(matches!(
            issue_public_pq_proof(
                &kp,
                &sample_claims(),
                &[0],
                &sample_ground_truth(),
                challenge,
                1_770_000_000,
                MAX_PROOF_TTL_SECS + 1,
            ),
            Err(PqProofError::InvalidTimestampWindow(_))
        ));
    }

    #[test]
    fn below_minimum_difficulty_threshold_rejected() {
        let kp = DifficultPqKeypair::derive(
            &[0xB4u8; 32],
            "diff-floor",
            DifficultyParams::fast_min_floor(),
        )
        .expect("kp");
        let challenge = [0x74u8; 32];
        let proof = issue_public_pq_proof(
            &kp,
            &sample_claims(),
            &[0],
            &sample_ground_truth(),
            challenge,
            1_770_000_000,
            120,
        )
        .expect("issue");

        assert!(matches!(
            verify_public_pq_proof(
                &proof,
                &challenge,
                1_770_000_010,
                DifficultyParams::interactive_mobile(),
                None,
            ),
            Err(PqProofError::InsufficientDifficulty { .. })
        ));
    }

    #[test]
    fn tampered_disclosed_claim_value_rejected() {
        let kp = DifficultPqKeypair::derive(
            &[0xB5u8; 32],
            "claim-tamper",
            DifficultyParams::fast_min_floor(),
        )
        .expect("kp");
        let challenge = [0x75u8; 32];
        let mut proof = issue_public_pq_proof(
            &kp,
            &sample_claims(),
            &[2],
            &sample_ground_truth(),
            challenge,
            1_770_000_000,
            120,
        )
        .expect("issue");

        proof.disclosed_leaves[0].claim = SingularityClaim::MechanisticComputeIndex {
            csi_score: 90,
            peak_tok_per_sec_x10: 435,
            effective_layers: 36,
        };
        assert_eq!(
            verify_public_pq_proof(
                &proof,
                &challenge,
                1_770_000_010,
                DifficultyParams::fast_min_floor(),
                None
            ),
            Err(PqProofError::MerkleProofMismatch { leaf_index: 2 })
        );
    }

    #[test]
    fn tampered_blinding_salt_or_merkle_sibling_hash_rejected() {
        let kp = DifficultPqKeypair::derive(
            &[0xB6u8; 32],
            "merkle-tamper",
            DifficultyParams::fast_min_floor(),
        )
        .expect("kp");
        let challenge = [0x76u8; 32];
        let base = issue_public_pq_proof(
            &kp,
            &sample_claims(),
            &[1],
            &sample_ground_truth(),
            challenge,
            1_770_000_000,
            120,
        )
        .expect("issue");

        let mut bad_salt = base.clone();
        bad_salt.disclosed_leaves[0].blinding_salt[15] ^= 0x80;
        assert_eq!(
            verify_public_pq_proof(
                &bad_salt,
                &challenge,
                1_770_000_010,
                DifficultyParams::fast_min_floor(),
                None
            ),
            Err(PqProofError::MerkleProofMismatch { leaf_index: 1 })
        );

        let mut bad_sib = base;
        bad_sib.disclosed_leaves[0].inclusion_proof.sibling_hashes[0][0] ^= 0x01;
        assert_eq!(
            verify_public_pq_proof(
                &bad_sib,
                &challenge,
                1_770_000_010,
                DifficultyParams::fast_min_floor(),
                None
            ),
            Err(PqProofError::MerkleProofMismatch { leaf_index: 1 })
        );
    }

    #[test]
    fn merkle_domain_separation_blocks_leaf_internal_node_confusion() {
        let left_leaf = compute_merkle_leaf_hash(
            0,
            &[0x11u8; 32],
            &SingularityClaim::HumanPresenceAttested(true),
        )
        .expect("left");
        let right_leaf = compute_merkle_leaf_hash(
            1,
            &[0x22u8; 32],
            &SingularityClaim::HumanPresenceAttested(false),
        )
        .expect("right");
        let internal = compute_merkle_internal_hash(&left_leaf, &right_leaf);
        let padding = compute_merkle_padding_hash(0, &[0x11u8; 32]);
        assert_ne!(left_leaf, internal);
        assert_ne!(left_leaf, padding);
        assert_ne!(internal, padding);

        // Second-preimage / depth truncation attempt: truncating a 4-leaf path to depth 1 must fail.
        let kp = DifficultPqKeypair::derive(
            &[0xB7u8; 32],
            "depth-confusion",
            DifficultyParams::fast_min_floor(),
        )
        .expect("kp");
        let challenge = [0x77u8; 32];
        let mut proof = issue_public_pq_proof(
            &kp,
            &sample_claims()[..4],
            &[0],
            &sample_ground_truth(),
            challenge,
            1_770_000_000,
            120,
        )
        .expect("issue");
        assert_eq!(
            proof.disclosed_leaves[0]
                .inclusion_proof
                .sibling_hashes
                .len(),
            2
        );
        // Keep only the top-level sibling and try to masquerade leaf 0 as a depth-1 child!
        let top_sibling = proof.disclosed_leaves[0].inclusion_proof.sibling_hashes[1];
        proof.disclosed_leaves[0].inclusion_proof.sibling_hashes = vec![top_sibling];
        assert_eq!(
            verify_public_pq_proof(
                &proof,
                &challenge,
                1_770_000_010,
                DifficultyParams::fast_min_floor(),
                None
            ),
            Err(PqProofError::MerkleProofMismatch { leaf_index: 0 })
        );
    }

    #[test]
    fn merkle_duplicate_leaf_index_and_out_of_range_index_rejected() {
        let kp = DifficultPqKeypair::derive(
            &[0xB8u8; 32],
            "dup-leaf",
            DifficultyParams::fast_min_floor(),
        )
        .expect("kp");
        let challenge = [0x78u8; 32];
        let base = issue_public_pq_proof(
            &kp,
            &sample_claims()[..4],
            &[1],
            &sample_ground_truth(),
            challenge,
            1_770_000_000,
            120,
        )
        .expect("issue");

        let mut dup = base.clone();
        dup.disclosed_leaves.push(base.disclosed_leaves[0].clone());
        assert_eq!(
            verify_public_pq_proof(
                &dup,
                &challenge,
                1_770_000_010,
                DifficultyParams::fast_min_floor(),
                None
            ),
            Err(PqProofError::DuplicateDisclosedLeaf(1))
        );

        let mut oob = base;
        oob.disclosed_leaves[0].leaf_index = 1 << 2; // >= 2^depth (depth=2)
        assert_eq!(
            verify_public_pq_proof(
                &oob,
                &challenge,
                1_770_000_010,
                DifficultyParams::fast_min_floor(),
                None
            ),
            Err(PqProofError::MerkleProofMismatch { leaf_index: 4 })
        );
    }

    #[test]
    fn empty_disclosure_and_unsupported_protocol_tag_rejected() {
        let kp = DifficultPqKeypair::derive(
            &[0xB9u8; 32],
            "proto-empty",
            DifficultyParams::fast_min_floor(),
        )
        .expect("kp");
        let challenge = [0x79u8; 32];
        assert_eq!(
            issue_public_pq_proof(
                &kp,
                &sample_claims(),
                &[],
                &sample_ground_truth(),
                challenge,
                1_770_000_000,
                120,
            ),
            Err(PqProofError::EmptyDisclosure)
        );

        let base = issue_public_pq_proof(
            &kp,
            &sample_claims(),
            &[0],
            &sample_ground_truth(),
            challenge,
            1_770_000_000,
            120,
        )
        .expect("issue");

        let mut empty_proof = base.clone();
        empty_proof.disclosed_leaves.clear();
        assert_eq!(
            verify_public_pq_proof(
                &empty_proof,
                &challenge,
                1_770_000_010,
                DifficultyParams::fast_min_floor(),
                None
            ),
            Err(PqProofError::EmptyDisclosure)
        );

        let mut wrong_proto = base;
        wrong_proto.protocol = "selfware:swpq-proof-v0".to_string();
        assert!(matches!(
            verify_public_pq_proof(
                &wrong_proto,
                &challenge,
                1_770_000_010,
                DifficultyParams::fast_min_floor(),
                None
            ),
            Err(PqProofError::UnsupportedProtocol(_))
        ));
    }

    #[test]
    fn honest_prover_gate_rejects_inflated_singularity_rank_and_scores() {
        let kp = DifficultPqKeypair::derive(
            &[0xC1u8; 32],
            "honest-rank",
            DifficultyParams::fast_min_floor(),
        )
        .expect("kp");
        let truth = sample_ground_truth();
        for inflated in [
            SingularityClaim::SelfSingularityRank {
                level: truth.verified_singularity_level + 1,
                privacy_score: truth.verified_privacy_score,
                capability_score: truth.verified_capability_score,
            },
            SingularityClaim::SelfSingularityRank {
                level: truth.verified_singularity_level,
                privacy_score: truth.verified_privacy_score + 1,
                capability_score: truth.verified_capability_score,
            },
            SingularityClaim::SelfSingularityRank {
                level: truth.verified_singularity_level,
                privacy_score: truth.verified_privacy_score,
                capability_score: truth.verified_capability_score + 1,
            },
        ] {
            assert!(matches!(
                issue_public_pq_proof(
                    &kp,
                    &[SingularityClaim::HumanPresenceAttested(true), inflated],
                    &[0], // Rejected even when inflated claim is UNDISCLOSED!
                    &truth,
                    [0x81u8; 32],
                    1_770_000_000,
                    60,
                ),
                Err(PqProofError::DishonestClaimInflation(_))
            ));
        }
    }

    #[test]
    fn honest_prover_gate_rejects_inflated_compute_index_and_false_human_presence() {
        let kp = DifficultPqKeypair::derive(
            &[0xC2u8; 32],
            "honest-compute",
            DifficultyParams::fast_min_floor(),
        )
        .expect("kp");
        let mut unverified_human = sample_ground_truth();
        unverified_human.human_presence_verified = false;
        assert!(matches!(
            issue_public_pq_proof(
                &kp,
                &[SingularityClaim::HumanPresenceAttested(true)],
                &[0],
                &unverified_human,
                [0x82u8; 32],
                1_770_000_000,
                60,
            ),
            Err(PqProofError::DishonestClaimInflation(_))
        ));

        let truth = sample_ground_truth();
        for inflated in [
            SingularityClaim::MechanisticComputeIndex {
                csi_score: truth.verified_csi_score + 1,
                peak_tok_per_sec_x10: truth.verified_peak_tok_per_sec_x10,
                effective_layers: truth.verified_effective_layers,
            },
            SingularityClaim::MechanisticComputeIndex {
                csi_score: truth.verified_csi_score,
                peak_tok_per_sec_x10: truth.verified_peak_tok_per_sec_x10 + 1,
                effective_layers: truth.verified_effective_layers,
            },
            SingularityClaim::MechanisticComputeIndex {
                csi_score: truth.verified_csi_score,
                peak_tok_per_sec_x10: truth.verified_peak_tok_per_sec_x10,
                effective_layers: truth.verified_effective_layers + 1,
            },
        ] {
            assert!(matches!(
                issue_public_pq_proof(
                    &kp,
                    &[inflated],
                    &[0],
                    &truth,
                    [0x82u8; 32],
                    1_770_000_000,
                    60
                ),
                Err(PqProofError::DishonestClaimInflation(_))
            ));
        }
    }

    #[test]
    fn honest_prover_gate_rejects_unverified_passport_and_artifact_digests() {
        let kp = DifficultPqKeypair::derive(
            &[0xC3u8; 32],
            "honest-digest",
            DifficultyParams::fast_min_floor(),
        )
        .expect("kp");
        let truth = sample_ground_truth();
        assert!(matches!(
            issue_public_pq_proof(
                &kp,
                &[SingularityClaim::ModelSafetyPassportDigest([0xFF; 32])],
                &[0],
                &truth,
                [0x83u8; 32],
                1_770_000_000,
                60,
            ),
            Err(PqProofError::DishonestClaimInflation(_))
        ));
        assert!(matches!(
            issue_public_pq_proof(
                &kp,
                &[SingularityClaim::SignedArtifactDigest {
                    kind: "micro_app_bundle".to_string(),
                    sha256: [0x12; 32],
                }],
                &[0],
                &truth,
                [0x83u8; 32],
                1_770_000_000,
                60,
            ),
            Err(PqProofError::DishonestClaimInflation(_))
        ));
    }

    #[test]
    fn bech32m_verifying_key_fingerprint_detects_character_typos() {
        let kp = DifficultPqKeypair::derive(
            &[0xC4u8; 32],
            "bech32m-typo",
            DifficultyParams::fast_min_floor(),
        )
        .expect("kp");
        let challenge = [0x84u8; 32];
        let mut proof = issue_public_pq_proof(
            &kp,
            &sample_claims(),
            &[0],
            &sample_ground_truth(),
            challenge,
            1_770_000_000,
            120,
        )
        .expect("issue");

        let mut chars: Vec<char> = proof.verifying_key_fingerprint_bech32m.chars().collect();
        let last = chars.len() - 1;
        chars[last] = if chars[last] == 'q' { 'p' } else { 'q' };
        proof.verifying_key_fingerprint_bech32m = chars.into_iter().collect();
        assert_eq!(
            verify_public_pq_proof(
                &proof,
                &challenge,
                1_770_000_010,
                DifficultyParams::fast_min_floor(),
                None
            ),
            Err(PqProofError::PubkeyFingerprintMismatch)
        );
    }
}
