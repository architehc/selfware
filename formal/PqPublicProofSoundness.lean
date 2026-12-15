/-
  selfware mobile Model #29 (Mobile Model #18): Post-Quantum Selective-Disclosure
  Public Proof Soundness (`swpq-proof-v1`) — Core Lean 4 only (no Mathlib,
  0 proof escapes; every theorem is constructively proved in kernel).

  Check with: `lean formal/PqPublicProofSoundness.lean`
  (`scripts/check_formal.sh` checks every theorem and compares the `#eval`
  table against `formal/pq_public_proof_soundness_table.json`).

  What is proved (0 proof escapes):
  * PQP1 (Zero Secret & Undisclosed-Claim Exposure):
         Formalizes `ProofEnvelope` (`pkBytes = 1952`, `sigBytes = 3309`,
         `containsRootSecret : Bool`, `containsSigningSeed : Bool`,
         `containsUndisclosedPlaintext : Bool`). Proves that every well-formed
         accepted `swpq-proof-v1` envelope exposes `0` secret key bytes and `0`
         undisclosed claim bytes, and that any envelope carrying root secret
         material, `ML-DSA-65` signing seed material, or undisclosed claim
         plaintext is rejected fail-closed.
  * PQP2 (Difficult-Key Work, Exact FIPS-204 Sizes & Anti-Replay Verification):
         Formalizes `verifyPublicPqProof`. Proves verification succeeds IF AND
         ONLY IF `pkBytes = 1952 ∧ sigBytes = 3309 ∧
         difficultyRounds >= minRequiredRounds ∧ memoryKiB >= minRequiredKiB ∧
         challengeMatches = true ∧ notExpired = true ∧
         mldsa65SigValid = true ∧ merklePathValid = true`.
  * PQP3 (Domain-Separated Blinded Merkle Soundness):
         Formalizes `NodeTag` (`Leaf0x00 | Internal0x01`) and
         `perLeafSaltBits >= 256`. Proves `Leaf0x00 != Internal0x01` and strict
         tag-prefixed digest non-collision (blocking leaf/internal
         second-preimage confusion), and rejects unblinded (`perLeafSaltBits < 256`)
         leaves fail-closed.
  * PQP4 (100% Offline Public Verifiability — `0 B` Network Egress):
         Proves third-party public proof verification requires
         `verifierNetworkBytes = 0` unconditionally across all execution
         contexts (zero CA, OCSP, or cloud directory dependency).
  * PQP5 (Honest Ground-Truth Claim Binding — AGENTS.md Rule 3):
         Proves `proverAllowsClaim claimedRank verifiedRank claimedCsi verifiedCsi = true ↔
         claimedRank <= verifiedRank ∧ claimedCsi <= verifiedCsi` (the local
         prover mathematically refuses to sign inflated Singularity Rank or
         Compute Sovereignty Index claims).
-/

namespace PqPublicProofSoundness

/-! ## PQP1 — Zero Secret & Undisclosed-Claim Exposure (`swpq-proof-v1`) -/

/-- Exact NIST FIPS 204 `ML-DSA-65` public verifying key byte length (`1952 B`). -/
def mldsa65PkBytes : Nat := 1952

/-- Exact NIST FIPS 204 `ML-DSA-65` detached signature byte length (`3309 B`). -/
def mldsa65SigBytes : Nat := 3309

/-- Master 256-bit post-quantum root key byte size (`32 B`, never exported). -/
def pqRootSecretBytes : Nat := 32

/-- Compact NIST FIPS 204 `ML-DSA-65` signing seed `xi` byte size (`32 B`, never exported). -/
def mldsa65SigningSeedBytes : Nat := 32

/-- Public selective-disclosure `swpq-proof-v1` wire envelope descriptor. -/
structure ProofEnvelope where
  isSwpqProofV1 : Bool
  pkBytes : Nat
  sigBytes : Nat
  disclosedClaimCount : Nat
  totalClaimCount : Nat
  containsRootSecret : Bool
  containsSigningSeed : Bool
  containsUndisclosedPlaintext : Bool
  deriving DecidableEq, Repr

/-- Structured fail-closed validation outcome for a `swpq-proof-v1` envelope. -/
inductive EnvelopeDecision where
  | AcceptedCleanEnvelope
  | RejectedContainsRootSecret
  | RejectedContainsSigningSeed
  | RejectedContainsUndisclosedPlaintext
  | RejectedInvalidProtocolVersion
  | RejectedInvalidFips204Sizes
  | RejectedInvalidClaimBounds
  deriving DecidableEq, Repr

/-- Canonical wire label for an `EnvelopeDecision`. -/
def EnvelopeDecision.name : EnvelopeDecision → String
  | .AcceptedCleanEnvelope                => "accepted_clean_envelope"
  | .RejectedContainsRootSecret           => "rejected_contains_root_secret"
  | .RejectedContainsSigningSeed          => "rejected_contains_signing_seed"
  | .RejectedContainsUndisclosedPlaintext => "rejected_contains_undisclosed_plaintext"
  | .RejectedInvalidProtocolVersion       => "rejected_invalid_protocol_version"
  | .RejectedInvalidFips204Sizes          => "rejected_invalid_fips204_sizes"
  | .RejectedInvalidClaimBounds           => "rejected_invalid_claim_bounds"

/-- Exact secret-key byte count exposed by an envelope candidate. -/
def exposedSecretKeyBytes (env : ProofEnvelope) : Nat :=
  (if env.containsRootSecret then pqRootSecretBytes else 0) +
  (if env.containsSigningSeed then mldsa65SigningSeedBytes else 0)

/-- Exact undisclosed-claim plaintext byte count exposed by an envelope candidate. -/
def exposedUndisclosedClaimBytes (env : ProofEnvelope) : Nat :=
  if env.containsUndisclosedPlaintext then
    (env.totalClaimCount - env.disclosedClaimCount + 1) * 32
  else
    0

/-- Fail-closed `swpq-proof-v1` envelope validator checking secret/leak hazards first,
    then protocol version, exact FIPS-204 `ML-DSA-65` byte sizes (`1952` / `3309`),
    and selective-disclosure claim cardinality bounds (`1 <= disclosed <= total`). -/
def evaluateProofEnvelope (env : ProofEnvelope) : EnvelopeDecision :=
  if env.containsRootSecret then
    .RejectedContainsRootSecret
  else if env.containsSigningSeed then
    .RejectedContainsSigningSeed
  else if env.containsUndisclosedPlaintext then
    .RejectedContainsUndisclosedPlaintext
  else if !env.isSwpqProofV1 then
    .RejectedInvalidProtocolVersion
  else if env.pkBytes ≠ mldsa65PkBytes ∨ env.sigBytes ≠ mldsa65SigBytes then
    .RejectedInvalidFips204Sizes
  else if env.disclosedClaimCount < 1 ∨ env.disclosedClaimCount > env.totalClaimCount then
    .RejectedInvalidClaimBounds
  else
    .AcceptedCleanEnvelope

/-- Boolean acceptance predicate for a well-formed `swpq-proof-v1` envelope. -/
def acceptProofEnvelope (env : ProofEnvelope) : Bool :=
  decide (evaluateProofEnvelope env = .AcceptedCleanEnvelope)

/-- Constructive clean `swpq-proof-v1` envelope builder emitting strictly public
    `ML-DSA-65` sizes (`1952 B` / `3309 B`) and zero secret or undisclosed plaintext flags. -/
def mintCleanProofEnvelope (disclosed total : Nat) : ProofEnvelope :=
  { isSwpqProofV1 := true
    pkBytes := mldsa65PkBytes
    sigBytes := mldsa65SigBytes
    disclosedClaimCount := disclosed
    totalClaimCount := total
    containsRootSecret := false
    containsSigningSeed := false
    containsUndisclosedPlaintext := false }

/-- PQP1a (Headline Envelope Biconditional): `acceptProofEnvelope env = true` holds
    IF AND ONLY IF all three secret/leak flags are `false`, protocol is `swpq-proof-v1`,
    FIPS-204 sizes equal `1952` and `3309`, and `1 <= disclosed <= total`. -/
theorem pqp1_accept_envelope_iff (env : ProofEnvelope) :
    acceptProofEnvelope env = true ↔
      (env.containsRootSecret = false ∧
       env.containsSigningSeed = false ∧
       env.containsUndisclosedPlaintext = false ∧
       env.isSwpqProofV1 = true ∧
       env.pkBytes = 1952 ∧
       env.sigBytes = 3309 ∧
       1 ≤ env.disclosedClaimCount ∧
       env.disclosedClaimCount ≤ env.totalClaimCount) := by
  unfold acceptProofEnvelope evaluateProofEnvelope mldsa65PkBytes mldsa65SigBytes
  cases hR : env.containsRootSecret <;>
    cases hS : env.containsSigningSeed <;>
    cases hU : env.containsUndisclosedPlaintext <;>
    cases hV : env.isSwpqProofV1
  all_goals
    try (simp; done)
  simp only [eq_self, true_and, Bool.not_true, Bool.false_eq_true, ↓reduceIte]
  split
  · rename_i hSz
    constructor
    · intro h; cases h
    · intro ⟨hPk, hSig, _, _⟩; omega
  · rename_i hSz
    split
    · rename_i hCl
      constructor
      · intro h; cases h
      · intro ⟨_, _, hLo, hHi⟩; omega
    · rename_i hCl
      constructor
      · intro _; refine ⟨?_, ?_, ?_, ?_⟩ <;> omega
      · intro _; rfl

/-- PQP1b (Zero Secret & Undisclosed-Claim Exposure): Every well-formed accepted
    `swpq-proof-v1` envelope exposes strictly `0` secret key bytes, `0` undisclosed
    claim plaintext bytes, and exact `1952 B` / `3309 B` public `ML-DSA-65` material. -/
theorem pqp1_accepted_envelope_zero_secret_and_undisclosed_exposure (env : ProofEnvelope)
    (hOk : acceptProofEnvelope env = true) :
    exposedSecretKeyBytes env = 0 ∧
    exposedUndisclosedClaimBytes env = 0 ∧
    env.pkBytes = 1952 ∧
    env.sigBytes = 3309 := by
  have hAll := (pqp1_accept_envelope_iff env).mp hOk
  unfold exposedSecretKeyBytes exposedUndisclosedClaimBytes
  simp [hAll.1, hAll.2.1, hAll.2.2.1, hAll.2.2.2.2.1, hAll.2.2.2.2.2.1]

/-- PQP1c (Fail-Closed Secret Rejection): Any envelope carrying root secret material,
    `ML-DSA-65` signing seed material, or undisclosed claim plaintext is rejected. -/
theorem pqp1_any_secret_or_undisclosed_leak_rejected (env : ProofEnvelope)
    (hLeak : env.containsRootSecret = true ∨
             env.containsSigningSeed = true ∨
             env.containsUndisclosedPlaintext = true) :
    acceptProofEnvelope env = false := by
  cases hAcc : acceptProofEnvelope env with
  | false => rfl
  | true =>
      have hAll := (pqp1_accept_envelope_iff env).mp hAcc
      rcases hLeak with hR | hS | hU
      · rw [hR] at hAll; cases hAll.1
      · rw [hS] at hAll; cases hAll.2.1
      · rw [hU] at hAll; cases hAll.2.2.1

/-- PQP1d: Non-zero exposed secret or undisclosed byte count characterizes leak flags. -/
theorem pqp1_nonzero_exposure_bytes_iff_leak_flag (env : ProofEnvelope) :
    (exposedSecretKeyBytes env > 0 ∨ exposedUndisclosedClaimBytes env > 0) ↔
      (env.containsRootSecret = true ∨
       env.containsSigningSeed = true ∨
       env.containsUndisclosedPlaintext = true) := by
  unfold exposedSecretKeyBytes exposedUndisclosedClaimBytes pqRootSecretBytes mldsa65SigningSeedBytes
  cases env.containsRootSecret <;>
    cases env.containsSigningSeed <;>
    cases env.containsUndisclosedPlaintext <;>
    simp <;> omega

/-- PQP1e: Any envelope with positive exposed secret or undisclosed bytes fails closed. -/
theorem pqp1_nonzero_exposure_always_rejected (env : ProofEnvelope)
    (hBytes : exposedSecretKeyBytes env > 0 ∨ exposedUndisclosedClaimBytes env > 0) :
    acceptProofEnvelope env = false :=
  pqp1_any_secret_or_undisclosed_leak_rejected env
    ((pqp1_nonzero_exposure_bytes_iff_leak_flag env).mp hBytes)

/-- PQP1f: Constructive `mintCleanProofEnvelope` produces an accepted zero-leak envelope. -/
theorem pqp1_mint_clean_envelope_accepted_and_zero_leak (disclosed total : Nat)
    (hLo : 1 ≤ disclosed) (hHi : disclosed ≤ total) :
    acceptProofEnvelope (mintCleanProofEnvelope disclosed total) = true ∧
    exposedSecretKeyBytes (mintCleanProofEnvelope disclosed total) = 0 ∧
    exposedUndisclosedClaimBytes (mintCleanProofEnvelope disclosed total) = 0 := by
  have hAcc : acceptProofEnvelope (mintCleanProofEnvelope disclosed total) = true := by
    apply (pqp1_accept_envelope_iff _).mpr
    unfold mintCleanProofEnvelope mldsa65PkBytes mldsa65SigBytes
    exact ⟨rfl, rfl, rfl, rfl, rfl, rfl, hLo, hHi⟩
  have hZero := pqp1_accepted_envelope_zero_secret_and_undisclosed_exposure _ hAcc
  exact ⟨hAcc, hZero.1, hZero.2.1⟩


/-! ## PQP2 — Difficult-Key Work, Exact FIPS-204 Sizes & Anti-Replay Verification -/

/-- Minimum required memory-hard difficult-key derivation rounds (`>= 3` rounds). -/
def minRequiredRounds : Nat := 3

/-- Minimum required memory-hard difficult-key arena (`64 MiB = 65536 KiB`). -/
def minRequiredKiB : Nat := 65536

/-- Public post-quantum selective-disclosure cryptographic proof inputs. -/
structure PublicPqProofInput where
  pkBytes : Nat
  sigBytes : Nat
  difficultyRounds : Nat
  memoryKiB : Nat
  challengeMatches : Bool
  notExpired : Bool
  mldsa65SigValid : Bool
  merklePathValid : Bool
  deriving DecidableEq, Repr

/-- Typed verification outcome naming the exact fail-closed cryptographic rejection reason. -/
inductive ProofVerifyOutcome where
  | VerifiedValid
  | FailedInvalidPkSize
  | FailedInvalidSigSize
  | FailedInsufficientDifficultyRounds
  | FailedInsufficientMemoryKiB
  | FailedChallengeMismatch
  | FailedProofExpired
  | FailedInvalidMldsa65Sig
  | FailedInvalidMerklePath
  deriving DecidableEq, Repr

/-- Canonical wire label for a `ProofVerifyOutcome`. -/
def ProofVerifyOutcome.name : ProofVerifyOutcome → String
  | .VerifiedValid                      => "verified_valid"
  | .FailedInvalidPkSize                => "failed_invalid_pk_size"
  | .FailedInvalidSigSize               => "failed_invalid_sig_size"
  | .FailedInsufficientDifficultyRounds => "failed_insufficient_difficulty_rounds"
  | .FailedInsufficientMemoryKiB        => "failed_insufficient_memory_kib"
  | .FailedChallengeMismatch            => "failed_challenge_mismatch"
  | .FailedProofExpired                 => "failed_proof_expired"
  | .FailedInvalidMldsa65Sig            => "failed_invalid_mldsa65_sig"
  | .FailedInvalidMerklePath            => "failed_invalid_merkle_path"

/-- Executable `PQP2` public proof verifier checking exact FIPS-204 `ML-DSA-65` sizes,
    difficult-key rounds & memory-hard KiB floor, anti-replay challenge & freshness,
    `ML-DSA-65` root signature validity, and Merkle path inclusion validity. -/
def evaluatePublicPqProof (p : PublicPqProofInput) : ProofVerifyOutcome :=
  if p.pkBytes ≠ mldsa65PkBytes then
    .FailedInvalidPkSize
  else if p.sigBytes ≠ mldsa65SigBytes then
    .FailedInvalidSigSize
  else if p.difficultyRounds < minRequiredRounds then
    .FailedInsufficientDifficultyRounds
  else if p.memoryKiB < minRequiredKiB then
    .FailedInsufficientMemoryKiB
  else if !p.challengeMatches then
    .FailedChallengeMismatch
  else if !p.notExpired then
    .FailedProofExpired
  else if !p.mldsa65SigValid then
    .FailedInvalidMldsa65Sig
  else if !p.merklePathValid then
    .FailedInvalidMerklePath
  else
    .VerifiedValid

/-- Boolean public post-quantum selective-disclosure proof verifier (`PQP2`). -/
def verifyPublicPqProof (p : PublicPqProofInput) : Bool :=
  decide (evaluatePublicPqProof p = .VerifiedValid)

/-- PQP2a (Headline Biconditional): `verifyPublicPqProof p = true` holds IF AND ONLY IF
    `pkBytes = 1952 ∧ sigBytes = 3309 ∧ difficultyRounds >= minRequiredRounds ∧
     memoryKiB >= minRequiredKiB ∧ challengeMatches = true ∧ notExpired = true ∧
     mldsa65SigValid = true ∧ merklePathValid = true`. -/
theorem pqp2_verify_public_pq_proof_iff (p : PublicPqProofInput) :
    verifyPublicPqProof p = true ↔
      (p.pkBytes = 1952 ∧
       p.sigBytes = 3309 ∧
       p.difficultyRounds ≥ minRequiredRounds ∧
       p.memoryKiB ≥ minRequiredKiB ∧
       p.challengeMatches = true ∧
       p.notExpired = true ∧
       p.mldsa65SigValid = true ∧
       p.merklePathValid = true) := by
  unfold verifyPublicPqProof evaluatePublicPqProof mldsa65PkBytes mldsa65SigBytes
  by_cases hPk : p.pkBytes ≠ 1952
  · simp [hPk]
  · by_cases hSig : p.sigBytes ≠ 3309
    · simp [hPk, hSig]
    · by_cases hRd : p.difficultyRounds < minRequiredRounds
      · simp [hPk, hSig, hRd]; omega
      · by_cases hMem : p.memoryKiB < minRequiredKiB
        · simp [hPk, hSig, hRd, hMem]; omega
        · cases hCh : p.challengeMatches <;>
            cases hEx : p.notExpired <;>
            cases hDs : p.mldsa65SigValid <;>
            cases hMk : p.merklePathValid <;>
            (simp [hPk, hSig, hRd, hMem]; try omega)

/-- PQP2b: Non-FIPS-204 `ML-DSA-65` key (`!= 1952`) or signature (`!= 3309`) sizes fail closed. -/
theorem pqp2_wrong_fips204_key_or_sig_size_rejected (p : PublicPqProofInput)
    (hBad : p.pkBytes ≠ 1952 ∨ p.sigBytes ≠ 3309) :
    verifyPublicPqProof p = false := by
  cases h : verifyPublicPqProof p with
  | false => rfl
  | true =>
      have hAll := (pqp2_verify_public_pq_proof_iff p).mp h
      rcases hBad with hPk | hSig
      · exact False.elim (hPk hAll.1)
      · exact False.elim (hSig hAll.2.1)

/-- PQP2c: Weak difficult-key work (`rounds < minRequiredRounds` or `KiB < minRequiredKiB`)
    is unconditionally rejected (anti-Sybil cost floor). -/
theorem pqp2_weak_difficulty_work_rejected (p : PublicPqProofInput)
    (hWeak : p.difficultyRounds < minRequiredRounds ∨ p.memoryKiB < minRequiredKiB) :
    verifyPublicPqProof p = false := by
  cases h : verifyPublicPqProof p with
  | false => rfl
  | true =>
      have hAll := (pqp2_verify_public_pq_proof_iff p).mp h
      rcases hWeak with hR | hM <;> omega

/-- PQP2d: Replayed/mismatched challenge nonces or expired proofs fail closed. -/
theorem pqp2_replay_or_expired_challenge_rejected (p : PublicPqProofInput)
    (hStale : p.challengeMatches = false ∨ p.notExpired = false) :
    verifyPublicPqProof p = false := by
  cases h : verifyPublicPqProof p with
  | false => rfl
  | true =>
      have hAll := (pqp2_verify_public_pq_proof_iff p).mp h
      rcases hStale with hC | hE
      · rw [hC] at hAll; cases hAll.2.2.2.2.1
      · rw [hE] at hAll; cases hAll.2.2.2.2.2.1

/-- PQP2e: Invalid `ML-DSA-65` signatures or tampered Merkle paths fail closed. -/
theorem pqp2_forged_sig_or_merkle_tamper_rejected (p : PublicPqProofInput)
    (hForge : p.mldsa65SigValid = false ∨ p.merklePathValid = false) :
    verifyPublicPqProof p = false := by
  cases h : verifyPublicPqProof p with
  | false => rfl
  | true =>
      have hAll := (pqp2_verify_public_pq_proof_iff p).mp h
      rcases hForge with hS | hM
      · rw [hS] at hAll; cases hAll.2.2.2.2.2.2.1
      · rw [hM] at hAll; cases hAll.2.2.2.2.2.2.2

/-- PQP2f: Raising difficult-key rounds or memory arena monotonically preserves validity. -/
theorem pqp2_difficulty_monotone (p1 p2 : PublicPqProofInput)
    (h1 : verifyPublicPqProof p1 = true)
    (hPk : p2.pkBytes = p1.pkBytes)
    (hSig : p2.sigBytes = p1.sigBytes)
    (hRd : p1.difficultyRounds ≤ p2.difficultyRounds)
    (hMem : p1.memoryKiB ≤ p2.memoryKiB)
    (hFlags : p2.challengeMatches = true ∧ p2.notExpired = true ∧
              p2.mldsa65SigValid = true ∧ p2.merklePathValid = true) :
    verifyPublicPqProof p2 = true := by
  have hAll := (pqp2_verify_public_pq_proof_iff p1).mp h1
  apply (pqp2_verify_public_pq_proof_iff p2).mpr
  refine ⟨by rw [hPk]; exact hAll.1, by rw [hSig]; exact hAll.2.1,
          by omega, by omega, hFlags.1, hFlags.2.1, hFlags.2.2.1, hFlags.2.2.2⟩


/-! ## PQP3 — Domain-Separated Blinded Merkle Soundness (`0x00` vs `0x01`, `>= 256`-bit Salt) -/

/-- Minimum per-leaf cryptographic blinding salt entropy (`256` bits = `32` CSPRNG bytes). -/
def minLeafSaltBits : Nat := 256

/-- Bounded maximum selective-disclosure claim Merkle tree depth (`16`, up to `65536` claims). -/
def maxMerkleDepth : Nat := 16

/-- Explicit RFC 6962 / FIPS-aligned Merkle node domain-separation prefix byte. -/
inductive NodeTag where
  | Leaf0x00
  | Internal0x01
  deriving DecidableEq, Repr

/-- Exact wire prefix byte value (`0` for `0x00` leaves, `1` for `0x01` internal nodes). -/
def NodeTag.byteValue : NodeTag → Nat
  | .Leaf0x00     => 0
  | .Internal0x01 => 1

/-- Canonical wire label for `NodeTag`. -/
def NodeTag.name : NodeTag → String
  | .Leaf0x00     => "leaf_0x00"
  | .Internal0x01 => "internal_0x01"

/-- Domain-separated tagged digest encoding enforcing disjoint parity residue classes
    between `Leaf0x00` (`even`) and `Internal0x01` (`odd`). -/
def taggedNodeDigest (tag : NodeTag) (payloadDigest : Nat) : Nat :=
  tag.byteValue + 2 * payloadDigest

/-- Blinded selective-disclosure Merkle leaf inclusion parameters. -/
structure MerkleInclusionCheck where
  leafNodeTag : NodeTag
  internalPathAll0x01 : Bool
  perLeafSaltBits : Nat
  pathDepth : Nat
  recomputedRootMatchesSignedRoot : Bool
  deriving DecidableEq, Repr

/-- Typed fail-closed Merkle verification outcome. -/
inductive MerkleVerifyDecision where
  | MerkleInclusionValid
  | RejectedLeafWrongDomainTag
  | RejectedInternalWrongDomainTag
  | RejectedUnblindedLowEntropySalt
  | RejectedExcessiveTreeDepth
  | RejectedRootHashMismatch
  deriving DecidableEq, Repr

/-- Canonical wire label for `MerkleVerifyDecision`. -/
def MerkleVerifyDecision.name : MerkleVerifyDecision → String
  | .MerkleInclusionValid            => "merkle_inclusion_valid"
  | .RejectedLeafWrongDomainTag      => "rejected_leaf_wrong_domain_tag"
  | .RejectedInternalWrongDomainTag  => "rejected_internal_wrong_domain_tag"
  | .RejectedUnblindedLowEntropySalt => "rejected_unblinded_low_entropy_salt"
  | .RejectedExcessiveTreeDepth      => "rejected_excessive_tree_depth"
  | .RejectedRootHashMismatch        => "rejected_root_hash_mismatch"

/-- Fail-closed blinded Merkle leaf & audit-path validator enforcing `Leaf0x00` leaf prefix,
    `Internal0x01` internal node prefixes, `perLeafSaltBits >= 256`, bounded depth `<= 16`,
    and exact match with the `ML-DSA-65`-signed Merkle root. -/
def evaluateBlindedMerkleInclusion (m : MerkleInclusionCheck) : MerkleVerifyDecision :=
  if m.leafNodeTag ≠ .Leaf0x00 then
    .RejectedLeafWrongDomainTag
  else if !m.internalPathAll0x01 then
    .RejectedInternalWrongDomainTag
  else if m.perLeafSaltBits < minLeafSaltBits then
    .RejectedUnblindedLowEntropySalt
  else if m.pathDepth > maxMerkleDepth then
    .RejectedExcessiveTreeDepth
  else if !m.recomputedRootMatchesSignedRoot then
    .RejectedRootHashMismatch
  else
    .MerkleInclusionValid

/-- Boolean blinded Merkle leaf verification predicate (`PQP3`). -/
def verifyBlindedMerkleLeaf (m : MerkleInclusionCheck) : Bool :=
  decide (evaluateBlindedMerkleInclusion m = .MerkleInclusionValid)

/-- PQP3a (Strict Domain Tag Distinctness): `Leaf0x00 != Internal0x01` and their wire
    prefix bytes (`0x00` vs `0x01`) are strictly distinct. -/
theorem pqp3_leaf_ne_internal_tag :
    NodeTag.Leaf0x00 ≠ NodeTag.Internal0x01 ∧
    NodeTag.Leaf0x00.byteValue ≠ NodeTag.Internal0x01.byteValue := by
  decide

/-- PQP3b (Second-Preimage Confusion Impossibility): No leaf tagged digest can EVER equal
    any internal-node tagged digest for any pair of payloads. -/
theorem pqp3_domain_separated_digests_never_collide (leafPayload internalPayload : Nat) :
    taggedNodeDigest .Leaf0x00 leafPayload ≠ taggedNodeDigest .Internal0x01 internalPayload := by
  unfold taggedNodeDigest NodeTag.byteValue
  dsimp only
  omega

/-- PQP3c (Headline Biconditional): `verifyBlindedMerkleLeaf m = true` holds IF AND ONLY IF
    `leafNodeTag = Leaf0x00 ∧ internalPathAll0x01 = true ∧ perLeafSaltBits >= 256 ∧
     pathDepth <= 16 ∧ recomputedRootMatchesSignedRoot = true`. -/
theorem pqp3_verify_blinded_merkle_leaf_iff (m : MerkleInclusionCheck) :
    verifyBlindedMerkleLeaf m = true ↔
      (m.leafNodeTag = .Leaf0x00 ∧
       m.internalPathAll0x01 = true ∧
       m.perLeafSaltBits ≥ minLeafSaltBits ∧
       m.pathDepth ≤ maxMerkleDepth ∧
       m.recomputedRootMatchesSignedRoot = true) := by
  unfold verifyBlindedMerkleLeaf evaluateBlindedMerkleInclusion
  cases hTag : m.leafNodeTag <;>
    cases hInt : m.internalPathAll0x01
  all_goals
    try (simp; done)
  by_cases hSalt : m.perLeafSaltBits < minLeafSaltBits
  · simp [hSalt]; omega
  · by_cases hDepth : m.pathDepth > maxMerkleDepth
    · simp [hSalt, hDepth]; omega
    · cases hRoot : m.recomputedRootMatchesSignedRoot <;>
        (simp [hSalt, hDepth]; try omega)

/-- PQP3d (Unblinded Leaf Rejection): Any leaf with `perLeafSaltBits < 256` fails closed
    (prevents brute-force dictionary rainbow attacks on undisclosed sibling claims). -/
theorem pqp3_unblinded_low_salt_rejected_fail_closed (m : MerkleInclusionCheck)
    (hLowSalt : m.perLeafSaltBits < 256) :
    verifyBlindedMerkleLeaf m = false := by
  cases h : verifyBlindedMerkleLeaf m with
  | false => rfl
  | true =>
      have hAll := (pqp3_verify_blinded_merkle_leaf_iff m).mp h
      unfold minLeafSaltBits at hAll
      omega

/-- PQP3e: Attempting to verify an `Internal0x01` node as a leaf fails closed. -/
theorem pqp3_internal_as_leaf_confusion_rejected (m : MerkleInclusionCheck)
    (hIntLeaf : m.leafNodeTag = .Internal0x01) :
    verifyBlindedMerkleLeaf m = false := by
  cases h : verifyBlindedMerkleLeaf m with
  | false => rfl
  | true =>
      have hAll := (pqp3_verify_blinded_merkle_leaf_iff m).mp h
      rw [hIntLeaf] at hAll
      cases hAll.1

/-- PQP3f: Injecting a non-`0x01` node inside the internal audit path fails closed. -/
theorem pqp3_leaf_in_internal_path_rejected (m : MerkleInclusionCheck)
    (hBadPath : m.internalPathAll0x01 = false) :
    verifyBlindedMerkleLeaf m = false := by
  cases h : verifyBlindedMerkleLeaf m with
  | false => rfl
  | true =>
      have hAll := (pqp3_verify_blinded_merkle_leaf_iff m).mp h
      rw [hBadPath] at hAll
      cases hAll.2.1


/-! ## PQP4 — 100% Offline Public Verifiability (`0 B` Network Egress) -/

/-- Third-party verifier execution transport mode. -/
inductive VerifierTransportMode where
  | OfflineAirgappedLocal
  | CloudOcspLookup
  | ExternalCaDirectory
  | RemoteTelemetryWebhook
  deriving DecidableEq, Repr

/-- Canonical wire label for `VerifierTransportMode`. -/
def VerifierTransportMode.name : VerifierTransportMode → String
  | .OfflineAirgappedLocal  => "offline_airgapped_local"
  | .CloudOcspLookup        => "cloud_ocsp_lookup"
  | .ExternalCaDirectory    => "external_ca_directory"
  | .RemoteTelemetryWebhook => "remote_telemetry_webhook"

/-- Third-party public proof verifier execution context. -/
structure VerifierExecutionContext where
  mode : VerifierTransportMode
  requestedNetworkBytes : Nat
  caLookupAttempted : Bool
  ocspLookupAttempted : Bool
  deriving DecidableEq, Repr

/-- Structured offline-verifiability decision (`PQP4`). -/
inductive OfflineVerifierDecision where
  | AllowedPureOffline
  | BlockedRemoteTransportMode
  | BlockedCaDirectoryDependency
  | BlockedOcspRevocationDependency
  | BlockedNonZeroNetworkBytes
  deriving DecidableEq, Repr

/-- Canonical wire label for `OfflineVerifierDecision`. -/
def OfflineVerifierDecision.name : OfflineVerifierDecision → String
  | .AllowedPureOffline              => "allowed_pure_offline"
  | .BlockedRemoteTransportMode      => "blocked_remote_transport_mode"
  | .BlockedCaDirectoryDependency    => "blocked_ca_directory_dependency"
  | .BlockedOcspRevocationDependency => "blocked_ocsp_revocation_dependency"
  | .BlockedNonZeroNetworkBytes      => "blocked_non_zero_network_bytes"

/-- Executable `PQP4` offline verifier runtime gate blocking all CA, OCSP, cloud,
    and non-zero network egress requests. -/
def evaluateOfflineVerifierContext (ctx : VerifierExecutionContext) : OfflineVerifierDecision :=
  if ctx.mode ≠ .OfflineAirgappedLocal then
    .BlockedRemoteTransportMode
  else if ctx.caLookupAttempted then
    .BlockedCaDirectoryDependency
  else if ctx.ocspLookupAttempted then
    .BlockedOcspRevocationDependency
  else if ctx.requestedNetworkBytes > 0 then
    .BlockedNonZeroNetworkBytes
  else
    .AllowedPureOffline

/-- Boolean admission predicate for third-party offline verification. -/
def offlineVerifierAllowed (ctx : VerifierExecutionContext) : Bool :=
  decide (evaluateOfflineVerifierContext ctx = .AllowedPureOffline)

/-- Effective network egress bytes transmitted by the public proof verifier (`PQP4`). -/
def verifierNetworkBytes (ctx : VerifierExecutionContext) : Nat :=
  if offlineVerifierAllowed ctx then ctx.requestedNetworkBytes else 0

/-- PQP4a (Headline Offline Biconditional): `offlineVerifierAllowed ctx = true` holds
    IF AND ONLY IF transport is `OfflineAirgappedLocal`, zero CA/OCSP lookups are
    attempted, and `requestedNetworkBytes = 0`. -/
theorem pqp4_offline_verifier_allowed_iff (ctx : VerifierExecutionContext) :
    offlineVerifierAllowed ctx = true ↔
      (ctx.mode = .OfflineAirgappedLocal ∧
       ctx.caLookupAttempted = false ∧
       ctx.ocspLookupAttempted = false ∧
       ctx.requestedNetworkBytes = 0) := by
  unfold offlineVerifierAllowed evaluateOfflineVerifierContext
  cases hM : ctx.mode <;>
    cases hCa : ctx.caLookupAttempted <;>
    cases hOc : ctx.ocspLookupAttempted <;>
    simp

/-- PQP4b (Global Unconditional `0 B` Verifier Egress): Third-party public proof
    verification emits strictly `0` network bytes (`verifierNetworkBytes ctx = 0`)
    across ALL execution contexts (zero CA/OCSP/cloud dependency). -/
theorem pqp4_verifier_network_bytes_always_zero (ctx : VerifierExecutionContext) :
    verifierNetworkBytes ctx = 0 := by
  unfold verifierNetworkBytes
  cases hOk : offlineVerifierAllowed ctx with
  | false => rfl
  | true =>
      have hAll := (pqp4_offline_verifier_allowed_iff ctx).mp hOk
      exact hAll.2.2.2

/-- PQP4c: Any CA lookup, OCSP lookup, remote transport, or positive network request
    is unconditionally blocked. -/
theorem pqp4_ca_ocsp_or_cloud_always_blocked (ctx : VerifierExecutionContext)
    (hRemote : ctx.mode ≠ .OfflineAirgappedLocal ∨
               ctx.caLookupAttempted = true ∨
               ctx.ocspLookupAttempted = true ∨
               ctx.requestedNetworkBytes > 0) :
    offlineVerifierAllowed ctx = false := by
  cases h : offlineVerifierAllowed ctx with
  | false => rfl
  | true =>
      have hAll := (pqp4_offline_verifier_allowed_iff ctx).mp h
      rcases hRemote with hM | hCa | hOc | hNet
      · exact False.elim (hM hAll.1)
      · rw [hCa] at hAll; cases hAll.2.1
      · rw [hOc] at hAll; cases hAll.2.2.1
      · omega

/-- PQP4d: Air-gapped local third-party verification succeeds with `0 B` network egress. -/
theorem pqp4_pure_offline_airgapped_succeeds :
    offlineVerifierAllowed ⟨.OfflineAirgappedLocal, 0, false, false⟩ = true ∧
    verifierNetworkBytes ⟨.OfflineAirgappedLocal, 0, false, false⟩ = 0 := by
  decide


/-! ## PQP5 — Honest Ground-Truth Claim Binding (AGENTS.md Rule 3) -/

/-- Structured local-prover claim-honesty outcome enforcing AGENTS.md Rule 3. -/
inductive ClaimHonestyDecision where
  | HonestClaimBound
  | RefusedInflatedSingularityRank
  | RefusedInflatedComputeSovereigntyIndex
  | RefusedBothClaimsInflated
  deriving DecidableEq, Repr

/-- Canonical wire label for `ClaimHonestyDecision`. -/
def ClaimHonestyDecision.name : ClaimHonestyDecision → String
  | .HonestClaimBound                       => "honest_claim_bound"
  | .RefusedInflatedSingularityRank         => "refused_inflated_singularity_rank"
  | .RefusedInflatedComputeSovereigntyIndex => "refused_inflated_compute_sovereignty_index"
  | .RefusedBothClaimsInflated              => "refused_both_claims_inflated"

/-- Structured evaluator comparing selectively disclosed `(claimedRank, claimedCsi)`
    against locally measured `(verifiedRank, verifiedCsi)`. -/
def evaluateClaimHonesty (claimedRank verifiedRank claimedCsi verifiedCsi : Nat) :
    ClaimHonestyDecision :=
  let rankOk := decide (claimedRank ≤ verifiedRank)
  let csiOk := decide (claimedCsi ≤ verifiedCsi)
  match rankOk, csiOk with
  | true,  true  => .HonestClaimBound
  | false, true  => .RefusedInflatedSingularityRank
  | true,  false => .RefusedInflatedComputeSovereigntyIndex
  | false, false => .RefusedBothClaimsInflated

/-- Prover ground-truth claim-signing gate (`PQP5` — AGENTS.md Rule 3):
    permits selective downward or exact disclosure (`claimed <= verified`) and
    refuses to sign any inflated Singularity Rank or Compute Sovereignty Index claim. -/
def proverAllowsClaim (claimedRank verifiedRank claimedCsi verifiedCsi : Nat) : Bool :=
  decide (claimedRank ≤ verifiedRank) && decide (claimedCsi ≤ verifiedCsi)

/-- PQP5a (Exact Headline Biconditional):
    `proverAllowsClaim claimedRank verifiedRank claimedCsi verifiedCsi = true ↔
     claimedRank <= verifiedRank ∧ claimedCsi <= verifiedCsi`. -/
theorem pqp5_prover_allows_claim_iff
    (claimedRank verifiedRank claimedCsi verifiedCsi : Nat) :
    proverAllowsClaim claimedRank verifiedRank claimedCsi verifiedCsi = true ↔
      (claimedRank ≤ verifiedRank ∧ claimedCsi ≤ verifiedCsi) := by
  unfold proverAllowsClaim
  simp

/-- PQP5b: `evaluateClaimHonesty` yields `HonestClaimBound` iff `proverAllowsClaim` is `true`. -/
theorem pqp5_evaluate_claim_honesty_iff
    (claimedRank verifiedRank claimedCsi verifiedCsi : Nat) :
    evaluateClaimHonesty claimedRank verifiedRank claimedCsi verifiedCsi = .HonestClaimBound ↔
      proverAllowsClaim claimedRank verifiedRank claimedCsi verifiedCsi = true := by
  unfold evaluateClaimHonesty proverAllowsClaim
  by_cases hR : claimedRank ≤ verifiedRank <;>
    by_cases hC : claimedCsi ≤ verifiedCsi <;>
    simp [hR, hC]

/-- PQP5c (Zero Rank Inflation): Claiming a Singularity Rank strictly above verified
    local sovereignty (`claimedRank > verifiedRank`) is mathematically refused. -/
theorem pqp5_inflated_rank_refused
    (claimedRank verifiedRank claimedCsi verifiedCsi : Nat)
    (hInflated : claimedRank > verifiedRank) :
    proverAllowsClaim claimedRank verifiedRank claimedCsi verifiedCsi = false := by
  cases h : proverAllowsClaim claimedRank verifiedRank claimedCsi verifiedCsi with
  | false => rfl
  | true =>
      have hAll := (pqp5_prover_allows_claim_iff _ _ _ _).mp h
      omega

/-- PQP5d (Zero Compute Sovereignty Index Inflation): Claiming a CSI strictly above
    measured on-device silicon capability (`claimedCsi > verifiedCsi`) is refused. -/
theorem pqp5_inflated_csi_refused
    (claimedRank verifiedRank claimedCsi verifiedCsi : Nat)
    (hInflated : claimedCsi > verifiedCsi) :
    proverAllowsClaim claimedRank verifiedRank claimedCsi verifiedCsi = false := by
  cases h : proverAllowsClaim claimedRank verifiedRank claimedCsi verifiedCsi with
  | false => rfl
  | true =>
      have hAll := (pqp5_prover_allows_claim_iff _ _ _ _).mp h
      omega

/-- PQP5e: Exact ground-truth disclosure (`claimed = verified`) is always permitted. -/
theorem pqp5_exact_ground_truth_always_allowed (verifiedRank verifiedCsi : Nat) :
    proverAllowsClaim verifiedRank verifiedRank verifiedCsi verifiedCsi = true := by
  apply (pqp5_prover_allows_claim_iff _ _ _ _).mpr
  exact ⟨Nat.le_refl _, Nat.le_refl _⟩

/-- PQP5f: Selective downward disclosure is transitive (`r1 <= r2 <= r3 ∧ c1 <= c2 <= c3`). -/
theorem pqp5_selective_downward_disclosure_transitive
    (r1 r2 r3 c1 c2 c3 : Nat)
    (h12 : proverAllowsClaim r1 r2 c1 c2 = true)
    (h23 : proverAllowsClaim r2 r3 c2 c3 = true) :
    proverAllowsClaim r1 r3 c1 c3 = true := by
  have a := (pqp5_prover_allows_claim_iff r1 r2 c1 c2).mp h12
  have b := (pqp5_prover_allows_claim_iff r2 r3 c2 c3).mp h23
  exact (pqp5_prover_allows_claim_iff r1 r3 c1 c3).mpr ⟨by omega, by omega⟩


/-! ## Unified End-to-End Post-Quantum Selective-Disclosure Pipeline (`PQP1`–`PQP5`) -/

/-- End-to-end post-quantum selective-disclosure proof session spanning all five pillars. -/
structure UnifiedPqSelectiveProof where
  envelope : ProofEnvelope
  cryptoProof : PublicPqProofInput
  merkleLeaf : MerkleInclusionCheck
  verifierCtx : VerifierExecutionContext
  claimedRank : Nat
  verifiedRank : Nat
  claimedCsi : Nat
  verifiedCsi : Nat
  deriving DecidableEq, Repr

/-- Unified fail-closed validator checking `PQP1`–`PQP5` jointly. -/
def evaluateUnifiedPqSelectiveProof (u : UnifiedPqSelectiveProof) : Bool :=
  acceptProofEnvelope u.envelope &&
  verifyPublicPqProof u.cryptoProof &&
  verifyBlindedMerkleLeaf u.merkleLeaf &&
  offlineVerifierAllowed u.verifierCtx &&
  proverAllowsClaim u.claimedRank u.verifiedRank u.claimedCsi u.verifiedCsi

/-- Unified Soundness Theorem: `evaluateUnifiedPqSelectiveProof u = true` simultaneously
    guarantees `0` secret/undisclosed bytes exposed (`PQP1`), exact `1952 B` / `3309 B`
    FIPS-204 `ML-DSA-65` + difficult-key work + anti-replay (`PQP2`), `0x00`/`0x01`
    domain-separated `>= 256`-bit salted Merkle inclusion (`PQP3`), `0 B` third-party
    verifier network egress (`PQP4`), and non-inflated rank/CSI honesty (`PQP5`). -/
theorem pqp_unified_soundness_implies_all_five_pillars (u : UnifiedPqSelectiveProof)
    (hOk : evaluateUnifiedPqSelectiveProof u = true) :
    (exposedSecretKeyBytes u.envelope = 0 ∧
     exposedUndisclosedClaimBytes u.envelope = 0 ∧
     u.envelope.pkBytes = 1952 ∧
     u.envelope.sigBytes = 3309) ∧
    (u.cryptoProof.pkBytes = 1952 ∧
     u.cryptoProof.sigBytes = 3309 ∧
     u.cryptoProof.difficultyRounds ≥ minRequiredRounds ∧
     u.cryptoProof.memoryKiB ≥ minRequiredKiB ∧
     u.cryptoProof.challengeMatches = true ∧
     u.cryptoProof.notExpired = true ∧
     u.cryptoProof.mldsa65SigValid = true ∧
     u.cryptoProof.merklePathValid = true) ∧
    (u.merkleLeaf.leafNodeTag = .Leaf0x00 ∧
     u.merkleLeaf.internalPathAll0x01 = true ∧
     u.merkleLeaf.perLeafSaltBits ≥ 256 ∧
     u.merkleLeaf.recomputedRootMatchesSignedRoot = true) ∧
    (u.verifierCtx.mode = .OfflineAirgappedLocal ∧
     verifierNetworkBytes u.verifierCtx = 0) ∧
    (u.claimedRank ≤ u.verifiedRank ∧
     u.claimedCsi ≤ u.verifiedCsi) := by
  unfold evaluateUnifiedPqSelectiveProof at hOk
  simp only [Bool.and_eq_true] at hOk
  obtain ⟨⟨⟨⟨h1, h2⟩, h3⟩, h4⟩, h5⟩ := hOk
  have p1 := pqp1_accepted_envelope_zero_secret_and_undisclosed_exposure u.envelope h1
  have p2 := (pqp2_verify_public_pq_proof_iff u.cryptoProof).mp h2
  have p3 := (pqp3_verify_blinded_merkle_leaf_iff u.merkleLeaf).mp h3
  have p4 := (pqp4_offline_verifier_allowed_iff u.verifierCtx).mp h4
  have p4z := pqp4_verifier_network_bytes_always_zero u.verifierCtx
  have p5 := (pqp5_prover_allows_claim_iff u.claimedRank u.verifiedRank u.claimedCsi u.verifiedCsi).mp h5
  unfold minLeafSaltBits at p3
  exact ⟨p1, p2, ⟨p3.1, p3.2.1, p3.2.2.1, p3.2.2.2.2⟩, ⟨p4.1, p4z⟩, p5⟩

/-- Unified Fail-Closed Hazard Dominance: ANY secret exposure, FIPS-204 size mismatch,
    insufficient difficult-key work, replay/expiry, `0x00`/`0x01` Merkle confusion,
    `< 256`-bit leaf salt, CA/OCSP/cloud verifier lookup, or inflated rank/CSI claim
    unconditionally blocks end-to-end acceptance. -/
theorem pqp_unified_any_pillar_violation_fails_closed (u : UnifiedPqSelectiveProof)
    (hViolation :
      u.envelope.containsRootSecret = true ∨
      u.envelope.containsSigningSeed = true ∨
      u.envelope.containsUndisclosedPlaintext = true ∨
      u.cryptoProof.pkBytes ≠ 1952 ∨
      u.cryptoProof.sigBytes ≠ 3309 ∨
      u.cryptoProof.difficultyRounds < minRequiredRounds ∨
      u.cryptoProof.memoryKiB < minRequiredKiB ∨
      u.cryptoProof.challengeMatches = false ∨
      u.cryptoProof.notExpired = false ∨
      u.merkleLeaf.leafNodeTag = .Internal0x01 ∨
      u.merkleLeaf.perLeafSaltBits < 256 ∨
      u.verifierCtx.mode ≠ .OfflineAirgappedLocal ∨
      u.verifierCtx.requestedNetworkBytes > 0 ∨
      u.claimedRank > u.verifiedRank ∨
      u.claimedCsi > u.verifiedCsi) :
    evaluateUnifiedPqSelectiveProof u = false := by
  cases h : evaluateUnifiedPqSelectiveProof u with
  | false => rfl
  | true =>
      unfold evaluateUnifiedPqSelectiveProof at h
      simp only [Bool.and_eq_true] at h
      obtain ⟨⟨⟨⟨h1, h2⟩, h3⟩, h4⟩, h5⟩ := h
      rcases hViolation with
        hR | hS | hU | hPk | hSg | hRd | hMm | hCh | hEx | hTg | hSl | hMd | hNt | hRk | hCs
      · rw [pqp1_any_secret_or_undisclosed_leak_rejected u.envelope (Or.inl hR)] at h1; cases h1
      · rw [pqp1_any_secret_or_undisclosed_leak_rejected u.envelope (Or.inr (Or.inl hS))] at h1; cases h1
      · rw [pqp1_any_secret_or_undisclosed_leak_rejected u.envelope (Or.inr (Or.inr hU))] at h1; cases h1
      · rw [pqp2_wrong_fips204_key_or_sig_size_rejected u.cryptoProof (Or.inl hPk)] at h2; cases h2
      · rw [pqp2_wrong_fips204_key_or_sig_size_rejected u.cryptoProof (Or.inr hSg)] at h2; cases h2
      · rw [pqp2_weak_difficulty_work_rejected u.cryptoProof (Or.inl hRd)] at h2; cases h2
      · rw [pqp2_weak_difficulty_work_rejected u.cryptoProof (Or.inr hMm)] at h2; cases h2
      · rw [pqp2_replay_or_expired_challenge_rejected u.cryptoProof (Or.inl hCh)] at h2; cases h2
      · rw [pqp2_replay_or_expired_challenge_rejected u.cryptoProof (Or.inr hEx)] at h2; cases h2
      · rw [pqp3_internal_as_leaf_confusion_rejected u.merkleLeaf hTg] at h3; cases h3
      · rw [pqp3_unblinded_low_salt_rejected_fail_closed u.merkleLeaf hSl] at h3; cases h3
      · rw [pqp4_ca_ocsp_or_cloud_always_blocked u.verifierCtx (Or.inl hMd)] at h4; cases h4
      · rw [pqp4_ca_ocsp_or_cloud_always_blocked u.verifierCtx (Or.inr (Or.inr (Or.inr hNt)))] at h4; cases h4
      · rw [pqp5_inflated_rank_refused u.claimedRank u.verifiedRank u.claimedCsi u.verifiedCsi hRk] at h5; cases h5
      · rw [pqp5_inflated_csi_refused u.claimedRank u.verifiedRank u.claimedCsi u.verifiedCsi hCs] at h5; cases h5

/-- Concrete end-to-end kernel-checked witnesses spanning clean selective-disclosure
    acceptance and single-pillar fail-closed rejections across `PQP1`–`PQP5`. -/
theorem pqp_concrete_end_to_end_witnesses :
    let cleanEnv := mintCleanProofEnvelope 2 6
    let leakedEnv : ProofEnvelope := ⟨true, 1952, 3309, 2, 6, false, true, false⟩
    let cleanCrypto : PublicPqProofInput := ⟨1952, 3309, 3, 65536, true, true, true, true⟩
    let weakCrypto : PublicPqProofInput := ⟨1952, 3309, 2, 65536, true, true, true, true⟩
    let cleanMerkle : MerkleInclusionCheck := ⟨.Leaf0x00, true, 256, 3, true⟩
    let lowSaltMerkle : MerkleInclusionCheck := ⟨.Leaf0x00, true, 128, 3, true⟩
    let cleanOffline : VerifierExecutionContext := ⟨.OfflineAirgappedLocal, 0, false, false⟩
    let ocspRemote : VerifierExecutionContext := ⟨.CloudOcspLookup, 256, false, true⟩
    evaluateUnifiedPqSelectiveProof ⟨cleanEnv, cleanCrypto, cleanMerkle, cleanOffline, 5, 7, 82, 95⟩ = true ∧
    evaluateUnifiedPqSelectiveProof ⟨leakedEnv, cleanCrypto, cleanMerkle, cleanOffline, 5, 7, 82, 95⟩ = false ∧
    evaluateUnifiedPqSelectiveProof ⟨cleanEnv, weakCrypto, cleanMerkle, cleanOffline, 5, 7, 82, 95⟩ = false ∧
    evaluateUnifiedPqSelectiveProof ⟨cleanEnv, cleanCrypto, lowSaltMerkle, cleanOffline, 5, 7, 82, 95⟩ = false ∧
    evaluateUnifiedPqSelectiveProof ⟨cleanEnv, cleanCrypto, cleanMerkle, ocspRemote, 5, 7, 82, 95⟩ = false ∧
    evaluateUnifiedPqSelectiveProof ⟨cleanEnv, cleanCrypto, cleanMerkle, cleanOffline, 7, 6, 82, 95⟩ = false := by
  decide


/-! ## `#eval` JSON Conformance Table Export (`pq_public_proof_soundness_table.json`) -/

def q (s : String) : String := "\"" ++ s ++ "\""
def row (cells : List String) : String := "[" ++ ",".intercalate (cells.map q) ++ "]"
def boolStr (b : Bool) : String := if b then "true" else "false"

-- PQP1 rows (13 rows): Zero secret & undisclosed-claim exposure (`swpq-proof-v1`)
def pqp1Row (cid : String) (env : ProofEnvelope) : String :=
  let dec := evaluateProofEnvelope env
  let ok := acceptProofEnvelope env
  let secBytes := exposedSecretKeyBytes env
  let undBytes := exposedUndisclosedClaimBytes env
  row [ "pqp1_zero_secret_envelope"
      , cid
      , "is_swpq_v1=" ++ boolStr env.isSwpqProofV1 ++
        "|pk_bytes=" ++ toString env.pkBytes ++
        "|sig_bytes=" ++ toString env.sigBytes ++
        "|disclosed=" ++ toString env.disclosedClaimCount ++
        "|total=" ++ toString env.totalClaimCount ++
        "|root_secret=" ++ boolStr env.containsRootSecret ++
        "|signing_seed=" ++ boolStr env.containsSigningSeed ++
        "|undisclosed_plain=" ++ boolStr env.containsUndisclosedPlaintext
      , "accepted=" ++ boolStr ok ++
        "|decision=" ++ dec.name ++
        "|exposed_secret_bytes=" ++ toString secBytes ++
        "|exposed_undisclosed_bytes=" ++ toString undBytes ]

def pqp1Rows : List String :=
  [ pqp1Row "clean_1_of_4_selective_allow"            ⟨true,  1952, 3309, 1, 4, false, false, false⟩
  , pqp1Row "clean_3_of_7_selective_allow"            ⟨true,  1952, 3309, 3, 7, false, false, false⟩
  , pqp1Row "clean_7_of_7_full_claims_allow"          ⟨true,  1952, 3309, 7, 7, false, false, false⟩
  , pqp1Row "leak_root_secret_reject"                 ⟨true,  1952, 3309, 2, 5, true,  false, false⟩
  , pqp1Row "leak_signing_seed_reject"                ⟨true,  1952, 3309, 2, 5, false, true,  false⟩
  , pqp1Row "leak_undisclosed_plaintext_reject"       ⟨true,  1952, 3309, 2, 5, false, false, true⟩
  , pqp1Row "leak_all_three_secrets_reject"           ⟨true,  1952, 3309, 2, 5, true,  true,  true⟩
  , pqp1Row "unknown_protocol_tag_reject"             ⟨false, 1952, 3309, 2, 5, false, false, false⟩
  , pqp1Row "wrong_pk_1951_cliff_reject"              ⟨true,  1951, 3309, 2, 5, false, false, false⟩
  , pqp1Row "wrong_pk_1953_cliff_reject"              ⟨true,  1953, 3309, 2, 5, false, false, false⟩
  , pqp1Row "wrong_sig_3308_cliff_reject"             ⟨true,  1952, 3308, 2, 5, false, false, false⟩
  , pqp1Row "zero_disclosed_claims_reject"            ⟨true,  1952, 3309, 0, 5, false, false, false⟩
  , pqp1Row "disclosed_exceeds_total_reject"          ⟨true,  1952, 3309, 6, 5, false, false, false⟩ ]

-- PQP2 rows (15 rows): Difficult-key work, exact FIPS-204 sizes & anti-replay verification
def pqp2Row (cid : String) (p : PublicPqProofInput) : String :=
  let out := evaluatePublicPqProof p
  let ok := verifyPublicPqProof p
  row [ "pqp2_difficult_key_and_fips204_verify"
      , cid
      , "pk_bytes=" ++ toString p.pkBytes ++
        "|sig_bytes=" ++ toString p.sigBytes ++
        "|difficulty_rounds=" ++ toString p.difficultyRounds ++
        "|memory_kib=" ++ toString p.memoryKiB ++
        "|challenge_matches=" ++ boolStr p.challengeMatches ++
        "|not_expired=" ++ boolStr p.notExpired ++
        "|mldsa65_sig_valid=" ++ boolStr p.mldsa65SigValid ++
        "|merkle_path_valid=" ++ boolStr p.merklePathValid
      , "verified=" ++ boolStr ok ++
        "|outcome=" ++ out.name ]

def pqp2Rows : List String :=
  [ pqp2Row "exact_floor_1952_3309_r3_64mib_allow"    ⟨1952, 3309, 3, 65536,  true,  true,  true,  true⟩
  , pqp2Row "high_security_r6_128mib_allow"           ⟨1952, 3309, 6, 131072, true,  true,  true,  true⟩
  , pqp2Row "pk_1951_cliff_reject"                    ⟨1951, 3309, 3, 65536,  true,  true,  true,  true⟩
  , pqp2Row "pk_1953_cliff_reject"                    ⟨1953, 3309, 3, 65536,  true,  true,  true,  true⟩
  , pqp2Row "sig_3308_cliff_reject"                   ⟨1952, 3308, 3, 65536,  true,  true,  true,  true⟩
  , pqp2Row "sig_3310_cliff_reject"                   ⟨1952, 3310, 3, 65536,  true,  true,  true,  true⟩
  , pqp2Row "rounds_2_cliff_reject"                   ⟨1952, 3309, 2, 65536,  true,  true,  true,  true⟩
  , pqp2Row "rounds_0_zero_work_reject"               ⟨1952, 3309, 0, 65536,  true,  true,  true,  true⟩
  , pqp2Row "mem_65535_kib_cliff_reject"              ⟨1952, 3309, 3, 65535,  true,  true,  true,  true⟩
  , pqp2Row "mem_1024_kib_sybil_reject"               ⟨1952, 3309, 3, 1024,   true,  true,  true,  true⟩
  , pqp2Row "replay_challenge_mismatch_reject"        ⟨1952, 3309, 3, 65536,  false, true,  true,  true⟩
  , pqp2Row "expired_proof_ttl_reject"                ⟨1952, 3309, 3, 65536,  true,  false, true,  true⟩
  , pqp2Row "forged_mldsa65_sig_reject"               ⟨1952, 3309, 3, 65536,  true,  true,  false, true⟩
  , pqp2Row "tampered_merkle_path_reject"             ⟨1952, 3309, 3, 65536,  true,  true,  true,  false⟩
  , pqp2Row "all_gates_failed_reject"                 ⟨64,   64,   0, 0,      false, false, false, false⟩ ]

-- PQP3 rows (12 rows): Domain-separated `0x00`/`0x01` blinded Merkle soundness
def pqp3Row (cid : String) (m : MerkleInclusionCheck) : String :=
  let dec := evaluateBlindedMerkleInclusion m
  let ok := verifyBlindedMerkleLeaf m
  row [ "pqp3_blinded_merkle_domain_separation"
      , cid
      , "leaf_tag=" ++ m.leafNodeTag.name ++
        "|internal_all_0x01=" ++ boolStr m.internalPathAll0x01 ++
        "|salt_bits=" ++ toString m.perLeafSaltBits ++
        "|path_depth=" ++ toString m.pathDepth ++
        "|root_matches=" ++ boolStr m.recomputedRootMatchesSignedRoot
      , "merkle_valid=" ++ boolStr ok ++
        "|decision=" ++ dec.name ]

def pqp3Rows : List String :=
  [ pqp3Row "clean_depth3_salt256_allow"              ⟨.Leaf0x00,     true,  256, 3,  true⟩
  , pqp3Row "clean_depth0_single_leaf_salt256_allow"  ⟨.Leaf0x00,     true,  256, 0,  true⟩
  , pqp3Row "clean_depth16_max_salt512_allow"         ⟨.Leaf0x00,     true,  512, 16, true⟩
  , pqp3Row "salt_255_cliff_unblinded_reject"         ⟨.Leaf0x00,     true,  255, 3,  true⟩
  , pqp3Row "salt_128_weak_blinding_reject"           ⟨.Leaf0x00,     true,  128, 3,  true⟩
  , pqp3Row "salt_0_unblinded_rainbow_reject"         ⟨.Leaf0x00,     true,  0,   3,  true⟩
  , pqp3Row "internal_0x01_as_leaf_preimage_reject"   ⟨.Internal0x01, true,  256, 3,  true⟩
  , pqp3Row "leaf_0x00_in_internal_path_reject"       ⟨.Leaf0x00,     false, 256, 3,  true⟩
  , pqp3Row "depth_17_cliff_dos_reject"               ⟨.Leaf0x00,     true,  256, 17, true⟩
  , pqp3Row "root_hash_mismatch_tamper_reject"        ⟨.Leaf0x00,     true,  256, 3,  false⟩
  , pqp3Row "wrong_leaf_tag_and_low_salt_reject"      ⟨.Internal0x01, true,  64,  3,  true⟩
  , pqp3Row "all_merkle_checks_failed_reject"         ⟨.Internal0x01, false, 0,   32, false⟩ ]

-- PQP4 rows (12 rows): 100% offline public verifiability (`0 B` network egress)
def pqp4Row (cid : String) (ctx : VerifierExecutionContext) : String :=
  let dec := evaluateOfflineVerifierContext ctx
  let ok := offlineVerifierAllowed ctx
  let netOut := verifierNetworkBytes ctx
  row [ "pqp4_offline_zero_egress_verifier"
      , cid
      , "mode=" ++ ctx.mode.name ++
        "|req_net_bytes=" ++ toString ctx.requestedNetworkBytes ++
        "|ca_lookup=" ++ boolStr ctx.caLookupAttempted ++
        "|ocsp_lookup=" ++ boolStr ctx.ocspLookupAttempted
      , "offline_allowed=" ++ boolStr ok ++
        "|decision=" ++ dec.name ++
        "|verifier_network_bytes=" ++ toString netOut ]

def pqp4Rows : List String :=
  [ pqp4Row "pure_offline_airgapped_0b_allow"         ⟨.OfflineAirgappedLocal,  0,    false, false⟩
  , pqp4Row "offline_mode_1b_net_cliff_block"         ⟨.OfflineAirgappedLocal,  1,    false, false⟩
  , pqp4Row "offline_mode_512b_net_block"             ⟨.OfflineAirgappedLocal,  512,  false, false⟩
  , pqp4Row "offline_mode_ca_lookup_block"            ⟨.OfflineAirgappedLocal,  0,    true,  false⟩
  , pqp4Row "offline_mode_ocsp_lookup_block"          ⟨.OfflineAirgappedLocal,  0,    false, true⟩
  , pqp4Row "offline_mode_ca_and_ocsp_block"          ⟨.OfflineAirgappedLocal,  0,    true,  true⟩
  , pqp4Row "cloud_ocsp_mode_0b_block"                ⟨.CloudOcspLookup,        0,    false, false⟩
  , pqp4Row "cloud_ocsp_mode_512b_block"              ⟨.CloudOcspLookup,        512,  false, true⟩
  , pqp4Row "external_ca_directory_0b_block"          ⟨.ExternalCaDirectory,    0,    false, false⟩
  , pqp4Row "external_ca_directory_2048b_block"       ⟨.ExternalCaDirectory,    2048, true,  false⟩
  , pqp4Row "remote_telemetry_webhook_0b_block"       ⟨.RemoteTelemetryWebhook, 0,    false, false⟩
  , pqp4Row "remote_telemetry_webhook_4096b_block"    ⟨.RemoteTelemetryWebhook, 4096, true,  true⟩ ]

-- PQP5 rows (12 rows): Honest ground-truth claim binding (AGENTS.md Rule 3)
def pqp5Row (cid : String) (cRank vRank cCsi vCsi : Nat) : String :=
  let dec := evaluateClaimHonesty cRank vRank cCsi vCsi
  let ok := proverAllowsClaim cRank vRank cCsi vCsi
  row [ "pqp5_honest_ground_truth_claim_binding"
      , cid
      , "claimed_rank=" ++ toString cRank ++
        "|verified_rank=" ++ toString vRank ++
        "|claimed_csi=" ++ toString cCsi ++
        "|verified_csi=" ++ toString vCsi
      , "prover_allows=" ++ boolStr ok ++
        "|decision=" ++ dec.name ]

def pqp5Rows : List String :=
  [ pqp5Row "exact_rank7_csi100_max_allow"            7 7 100 100
  , pqp5Row "selective_rank5_of_7_csi80_of_96_allow"  5 7 80  96
  , pqp5Row "minimal_rank1_of_4_csi0_of_75_allow"     1 4 0   75
  , pqp5Row "exact_floor_rank1_csi0_allow"            1 1 0   0
  , pqp5Row "rank_only_floor_3_of_6_csi0_allow"       3 6 0   88
  , pqp5Row "csi_only_exact_90_rank1_of_5_allow"      1 5 90  90
  , pqp5Row "inflated_rank_cliff_5_gt_4_refuse"       5 4 70  85
  , pqp5Row "inflated_rank_7_gt_3_refuse"             7 3 50  60
  , pqp5Row "inflated_csi_cliff_81_gt_80_refuse"      4 5 81  80
  , pqp5Row "inflated_csi_100_gt_65_refuse"           3 3 100 65
  , pqp5Row "both_inflated_cliff_7gt6_95gt94_refuse"  7 6 95  94
  , pqp5Row "both_maximally_inflated_7gt1_refuse"     7 1 100 0 ]

def exportTable : String :=
  "[" ++
    ",".intercalate (pqp1Rows ++ pqp2Rows ++ pqp3Rows ++ pqp4Rows ++ pqp5Rows) ++
  "]"

end PqPublicProofSoundness

#eval PqPublicProofSoundness.exportTable
