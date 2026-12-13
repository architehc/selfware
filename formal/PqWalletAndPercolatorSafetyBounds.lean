/-
  selfware mobile Post-Quantum Sovereign Wallet (24-word paper backup/restore
  with `ML-DSA-65` + `ML-KEM-768` deterministic domain-separated derivation),
  Percolator-inspired (`github.com/aeyakovenko/percolator` & `percolator-lean`)
  Contract State-Conservation & Hidden-Manipulation Pre-Flight Blocker,
  Panic-Free Bounded Arithmetic, and App Store / Google Play Publishing
  Compliance Gate — formal model, core Lean 4 only (no Mathlib).

  Check with: `lean PqWalletAndPercolatorSafetyBounds.lean`
  (`scripts/check_formal.sh` checks every theorem and compares the `#eval`
  table against `formal/pq_wallet_percolator_safety_table.json`).

  What is proved (0 escape hatches):
  * PQW1 Deterministic written 24-word paper recovery bijection & checksum
         fail-closed (`decodeMnemonic_encodeMnemonic`,
         `restoreFromWrittenWords_bijective`,
         `corrupted_checksum_always_rejected`, `encodeMnemonic_injective`,
         `wrong_word_count_always_rejected`, `out_of_range_word_always_rejected`,
         `derivePqWallet_domain_separated`):
         exact 256-bit entropy (4 × 64-bit limbs) + 8-bit checksum = 264 bits
         = 24 × 11-bit words (`0..2047`) round-trips bijectively back to the
         exact `ML-DSA-65` + `ML-KEM-768` + primary-address wallet keys, while
         any checksum mismatch, word-count error, or out-of-range word fails
         closed (`none`).
  * PQW2 Zero seed/mnemonic exfiltration & burnable zero-residue
         (`seed_never_exfiltrated_to_unsafe_sink`,
         `emitSeedToSink_only_trusted`, `emitMnemonicToSink_only_trusted`,
         `burnWallet_leaves_zero_residue`, `burnWallet_idempotent`,
         `swzipExport_never_contains_seed_or_mnemonic`):
         only `hsmSecureStorage` and `paperOfflineDisplay` may receive seed or
         mnemonic material (`appLog`, `llmContext`, `swzipExport`,
         `cloudNetwork` are unconditionally blocked), and burning a wallet
         leaves `seed = none ∧ mnemonic = none ∧ ambientEgressBytes = 0`.
  * PERC3 Panic-free bounded arithmetic
         (`checkedFeeAmount_le_principal`, `checkedNetAmount_add_fee_eq`,
         `checkedDiv_zero_none`, `checkedMulU64_some_bounded`,
         `checkedMarginBps_zero_notional_none`, `checkedMarginBps_some_valid`):
         basis-point fee math never exceeds principal (`net + fee = amt`),
         checked division/margin never divides by zero, and checked u64
         multiplication rejects overflow.
  * PERC1 Percolator-style strict conservation of value & cross-domain
         isolation (`percolator_step_conserves_total_value`,
         `percolator_cross_domain_theft_blocked`,
         `percolator_stale_or_clamped_oracle_blocked`,
         `percolator_insolvent_margin_blocked`, `percolator_overdraw_blocked`,
         `percolator_excessive_fee_blocked`,
         `percolator_untouched_domain_invariant`,
         `percolator_domainB_isolated_from_domainA_pnl`,
         `percolator_rollback_leaves_ledger_unchanged`,
         `percolator_trace_conserves_total_value`):
         every accepted step and arbitrary multi-step trace strictly preserves
         `totalBalance`, blocks unauthorized cross-domain drains, stale or
         clamped oracles, insolvent margins, and overdraws, isolates untouched
         domains, and rolls back atomically on `none`.
  * PERC2 Zero blind signing & hidden contract-manipulation blocker
         (`sign_blocked_on_any_hidden_manipulation`,
         `hidden_manipulation_always_blocks_signature`,
         `signature_implies_all_invariants_and_biometric`,
         `preflightAndSignMlDsa65_approved_iff`,
         `all_seven_manipulations_individually_block`,
         `failed_percolator_simulation_blocks_signature`):
         every one of the 7 hidden contract manipulations blocks `ML-DSA-65`
         signing even if biometric confirmation was tricked, and an approved
         signature strictly implies zero manipulations AND biometric approval.
  * PUB1 App Store & Google Play user-app publishing compliance gate
         (`publish_requires_every_store_check`,
         `missing_any_store_check_blocks_publish`,
         `evaluateStorePublish_ready_iff`):
         publishing succeeds if and only if all 6 store compliance checks pass.
-/

namespace PqWalletAndPercolatorSafety

/-! ## PQW1 — Deterministic Written 24-Word Paper Recovery Bijection & Checksum Fail-Closed -/

/-- Exact 64-bit unsigned limb ceiling (`2^64`). -/
def limb64Bound : Nat := 2 ^ 64

/-- Exact 8-bit checksum ceiling (`2^8 = 256`). -/
def checksumBound : Nat := 256

/-- BIP-39 11-bit word dictionary cardinality (`2^11 = 2048`). -/
def wordRadix : Nat := 2048

/-- Written paper recovery phrase length (`24` words × `11` bits = `264` bits = `256` entropy + `8` checksum). -/
def mnemonicWordCount : Nat := 24

theorem limb64Bound_pos : 0 < limb64Bound := by
  unfold limb64Bound
  exact Nat.pow_pos (by decide : 0 < 2)

theorem checksumBound_pos : 0 < checksumBound := by decide

theorem wordRadix_pos : 0 < wordRadix := by decide

/-- Exact bit-capacity identity: `8` checksum bits + `4 × 64 = 256` entropy bits
    equals `24 × 11 = 264` bits in base-`2048`. -/
theorem bits264_capacity_eq :
    checksumBound * (limb64Bound * (limb64Bound * (limb64Bound * limb64Bound))) =
      wordRadix ^ mnemonicWordCount := by
  have hC : checksumBound = 2 ^ 8 := by decide
  have hL : limb64Bound = 2 ^ 64 := rfl
  have hW : wordRadix = 2 ^ 11 := by decide
  have hM : mnemonicWordCount = 24 := rfl
  rw [hC, hL, hW, hM]

/-- Exact 256-bit post-quantum master entropy represented as four 64-bit limbs. -/
structure PqEntropy where
  w0 : Nat
  w1 : Nat
  w2 : Nat
  w3 : Nat
  deriving DecidableEq, Repr

/-- Valid 256-bit range invariant: each limb strictly fits in 64 bits. -/
def PqEntropy.valid (e : PqEntropy) : Prop :=
  e.w0 < limb64Bound ∧ e.w1 < limb64Bound ∧ e.w2 < limb64Bound ∧ e.w3 < limb64Bound

def PqEntropy.isValid (e : PqEntropy) : Bool :=
  decide (e.w0 < limb64Bound) &&
  decide (e.w1 < limb64Bound) &&
  decide (e.w2 < limb64Bound) &&
  decide (e.w3 < limb64Bound)

/-- Written 24-word recovery phrase (`words` holds 24 indices in `0..2047`
    encoding `ENT || CS`, and `checksum` records the 8-bit check byte). -/
structure MnemonicPhrase where
  words : List Nat
  checksum : Nat
  deriving DecidableEq, Repr

/-- Optional user passphrase tag for deterministic domain-separated key derivation. -/
structure PassphraseTag where
  label : String
  salt : Nat
  deriving DecidableEq, Repr

/-- Deterministically derived post-quantum wallet public keys and primary address. -/
structure PqWalletKeys where
  mldsa65Pub : Nat
  mlkem768Pub : Nat
  primaryAddr : Nat
  deriving DecidableEq, Repr

/-- Pack 4 × 64-bit limbs into a single 256-bit unsigned integer (little-endian limbs). -/
def entropyToNat (e : PqEntropy) : Nat :=
  e.w0 + limb64Bound * (e.w1 + limb64Bound * (e.w2 + limb64Bound * e.w3))

/-- Unpack a 256-bit unsigned integer into 4 × 64-bit limbs (always in valid range). -/
def natToEntropy (n : Nat) : PqEntropy :=
  let q1 := n / limb64Bound
  let q2 := q1 / limb64Bound
  let q3 := q2 / limb64Bound
  { w0 := n % limb64Bound
    w1 := q1 % limb64Bound
    w2 := q2 % limb64Bound
    w3 := q3 % limb64Bound }

theorem natToEntropy_valid (n : Nat) : (natToEntropy n).valid := by
  unfold natToEntropy PqEntropy.valid
  exact ⟨Nat.mod_lt _ limb64Bound_pos, Nat.mod_lt _ limb64Bound_pos,
         Nat.mod_lt _ limb64Bound_pos, Nat.mod_lt _ limb64Bound_pos⟩

private theorem add_mul_mod_eq (a b B : Nat) (ha : a < B) :
    (a + B * b) % B = a := by
  rw [Nat.add_mul_mod_self_left, Nat.mod_eq_of_lt ha]

private theorem add_mul_div_eq (a b B : Nat) (ha : a < B) :
    (a + B * b) / B = b := by
  have hPos : 0 < B := Nat.lt_of_le_of_lt (Nat.zero_le a) ha
  rw [Nat.add_mul_div_left a b hPos, Nat.div_eq_of_lt ha, Nat.zero_add]

theorem natToEntropy_entropyToNat (e : PqEntropy) (h : e.valid) :
    natToEntropy (entropyToNat e) = e := by
  cases e with
  | mk w0 w1 w2 w3 =>
    rcases h with ⟨h0, h1, h2, h3⟩
    unfold natToEntropy entropyToNat
    dsimp only
    have hm0 : (w0 + limb64Bound * (w1 + limb64Bound * (w2 + limb64Bound * w3))) % limb64Bound = w0 :=
      add_mul_mod_eq w0 _ limb64Bound h0
    have hd1 : (w0 + limb64Bound * (w1 + limb64Bound * (w2 + limb64Bound * w3))) / limb64Bound =
        w1 + limb64Bound * (w2 + limb64Bound * w3) :=
      add_mul_div_eq w0 _ limb64Bound h0
    have hm1 : (w1 + limb64Bound * (w2 + limb64Bound * w3)) % limb64Bound = w1 :=
      add_mul_mod_eq w1 _ limb64Bound h1
    have hd2 : (w1 + limb64Bound * (w2 + limb64Bound * w3)) / limb64Bound =
        w2 + limb64Bound * w3 :=
      add_mul_div_eq w1 _ limb64Bound h1
    have hm2 : (w2 + limb64Bound * w3) % limb64Bound = w2 :=
      add_mul_mod_eq w2 _ limb64Bound h2
    have hd3 : (w2 + limb64Bound * w3) / limb64Bound = w3 :=
      add_mul_div_eq w2 _ limb64Bound h2
    have hm3 : w3 % limb64Bound = w3 := Nat.mod_eq_of_lt h3
    rw [hm0, hd1, hm1, hd2, hm2, hd3, hm3]

private theorem pack_step_lt (a b B M : Nat) (ha : a < B) (hb : b < M) :
    a + B * b < B * M := by
  have h1 : B * b + B ≤ B * M := by
    have hSucc : b + 1 ≤ M := hb
    calc
      B * b + B = B * (b + 1) := by rw [Nat.mul_add, Nat.mul_one]
      _ ≤ B * M := Nat.mul_le_mul_left B hSucc
  omega

theorem entropyToNat_lt_bound (e : PqEntropy) (h : e.valid) :
    entropyToNat e < limb64Bound * (limb64Bound * (limb64Bound * limb64Bound)) := by
  rcases h with ⟨h0, h1, h2, h3⟩
  unfold entropyToNat
  have s3 : e.w2 + limb64Bound * e.w3 < limb64Bound * limb64Bound :=
    pack_step_lt e.w2 e.w3 limb64Bound limb64Bound h2 h3
  have s2 : e.w1 + limb64Bound * (e.w2 + limb64Bound * e.w3) <
      limb64Bound * (limb64Bound * limb64Bound) :=
    pack_step_lt e.w1 _ limb64Bound (limb64Bound * limb64Bound) h1 s3
  exact pack_step_lt e.w0 _ limb64Bound (limb64Bound * (limb64Bound * limb64Bound)) h0 s2

/-- Deterministic 8-bit integrity checksum over all four 64-bit entropy limbs. -/
def checksumByte (e : PqEntropy) : Nat :=
  (e.w0 * 17 + e.w1 * 31 + e.w2 * 73 + e.w3 * 137 + 97) % checksumBound

theorem checksumByte_lt (e : PqEntropy) : checksumByte e < checksumBound :=
  Nat.mod_lt _ checksumBound_pos

/-- Encode a non-negative integer into exactly `k` little-endian 11-bit word indices (`0..2047`). -/
def encodeBase2048 : Nat → Nat → List Nat
  | 0, _     => []
  | k + 1, n => (n % wordRadix) :: encodeBase2048 k (n / wordRadix)

/-- Decode a list of 11-bit word indices (`0..2047`) back to its integer value. -/
def decodeBase2048 : List Nat → Nat
  | []      => 0
  | w :: ws => w + wordRadix * decodeBase2048 ws

theorem encodeBase2048_length (k n : Nat) : (encodeBase2048 k n).length = k := by
  induction k generalizing n with
  | zero => rfl
  | succ k ih =>
    simp [encodeBase2048, ih]

theorem encodeBase2048_all_lt (k n : Nat) :
    ∀ w ∈ encodeBase2048 k n, w < wordRadix := by
  induction k generalizing n with
  | zero =>
    intro w hMem
    simp [encodeBase2048] at hMem
  | succ k ih =>
    intro w hMem
    simp only [encodeBase2048, List.mem_cons] at hMem
    rcases hMem with rfl | hTail
    · exact Nat.mod_lt n wordRadix_pos
    · exact ih (n / wordRadix) w hTail

theorem decodeBase2048_encodeBase2048 (k n : Nat) (h : n < wordRadix ^ k) :
    decodeBase2048 (encodeBase2048 k n) = n := by
  induction k generalizing n with
  | zero =>
    simp only [Nat.pow_zero] at h
    have hn : n = 0 := by omega
    subst hn
    rfl
  | succ k ih =>
    unfold encodeBase2048 decodeBase2048
    have hDiv : n / wordRadix < wordRadix ^ k := by
      have hPow : wordRadix ^ (k + 1) = wordRadix ^ k * wordRadix := Nat.pow_succ wordRadix k
      rw [hPow] at h
      exact Nat.div_lt_of_lt_mul (by rw [Nat.mul_comm]; exact h)
    rw [ih (n / wordRadix) hDiv]
    rw [Nat.add_comm]
    exact Nat.div_add_mod n wordRadix

/-- Encode a 256-bit `PqEntropy` into a written 24-word `MnemonicPhrase` with
    its 8-bit checksum embedded in the 264-bit codeword (`24 × 11 = 256 + 8`). -/
def encodeMnemonic (e : PqEntropy) : MnemonicPhrase :=
  let cs := checksumByte e
  let bits264 := cs + checksumBound * entropyToNat e
  { words := encodeBase2048 mnemonicWordCount bits264
    checksum := cs }

/-- Fail-closed integrity check verifying exact word count (`24`), every word
    index `< 2048`, 8-bit checksum range, and exact match between both the
    embedded and explicit checksums and the recomputed entropy checksum. -/
def verifyChecksum (m : MnemonicPhrase) : Bool :=
  let bits264 := decodeBase2048 m.words
  let embeddedCs := bits264 % checksumBound
  let ent := natToEntropy (bits264 / checksumBound)
  (m.words.length == mnemonicWordCount) &&
  (m.words.all (fun w => decide (w < wordRadix))) &&
  decide (m.checksum < checksumBound) &&
  (embeddedCs == checksumByte ent) &&
  (m.checksum == embeddedCs)

/-- Decode a written 24-word mnemonic back to `PqEntropy`; fails closed (`none`)
    whenever `verifyChecksum` fails. -/
def decodeMnemonic (m : MnemonicPhrase) : Option PqEntropy :=
  if verifyChecksum m then
    let bits264 := decodeBase2048 m.words
    some (natToEntropy (bits264 / checksumBound))
  else
    none

/-- Mersenne prime modulus `2^61 - 1` for fast, deterministic HKDF-style domain mixing. -/
def mixSeedMod : Nat := 2 ^ 61 - 1

/-- Deterministic entropy + passphrase mixing function. -/
def mixSeed (e : PqEntropy) (pp : PassphraseTag) : Nat :=
  ((e.w0 + 3 * e.w1 + 5 * e.w2 + 7 * e.w3 + 11 * pp.salt + 13 * pp.label.length) *
    2654435761 + 1013904223) % mixSeedMod

/-- Deterministic domain-separated `ML-DSA-65` + `ML-KEM-768` + primary-address
    key derivation from `(PqEntropy, PassphraseTag)`.
    Residue classes mod 8 (`1`, `2`, `3`) enforce strict domain separation. -/
def derivePqWallet (e : PqEntropy) (pp : PassphraseTag) : PqWalletKeys :=
  let base := mixSeed e pp
  { mldsa65Pub  := 1 + 8 * ((base * 3 + 17) % mixSeedMod)
    mlkem768Pub := 2 + 8 * ((base * 5 + 29) % mixSeedMod)
    primaryAddr := 3 + 8 * ((base * 7 + 43) % mixSeedMod) }

/-- Restore a post-quantum wallet from a written 24-word paper mnemonic and
    passphrase tag; fails closed (`none`) on any transcription or checksum error. -/
def restoreFromWrittenWords (m : MnemonicPhrase) (pp : PassphraseTag) : Option PqWalletKeys :=
  match decodeMnemonic m with
  | some e => some (derivePqWallet e pp)
  | none   => none

theorem encodeMnemonic_shape (e : PqEntropy) :
    (encodeMnemonic e).words.length = 24 ∧
    (∀ w ∈ (encodeMnemonic e).words, w < 2048) ∧
    (encodeMnemonic e).checksum < 256 := by
  unfold encodeMnemonic
  refine ⟨encodeBase2048_length mnemonicWordCount _, ?_, checksumByte_lt e⟩
  intro w hMem
  exact encodeBase2048_all_lt mnemonicWordCount _ w hMem

private theorem encodeMnemonic_bits264_roundtrip (e : PqEntropy) (h : e.valid) :
    decodeBase2048 (encodeMnemonic e).words = checksumByte e + checksumBound * entropyToNat e := by
  unfold encodeMnemonic
  dsimp only
  have hLt : checksumByte e + checksumBound * entropyToNat e < wordRadix ^ mnemonicWordCount := by
    rw [← bits264_capacity_eq]
    exact pack_step_lt (checksumByte e) (entropyToNat e) checksumBound
      (limb64Bound * (limb64Bound * (limb64Bound * limb64Bound)))
      (checksumByte_lt e) (entropyToNat_lt_bound e h)
  exact decodeBase2048_encodeBase2048 mnemonicWordCount _ hLt

theorem verifyChecksum_encodeMnemonic (e : PqEntropy) (h : e.valid) :
    verifyChecksum (encodeMnemonic e) = true := by
  have hBits := encodeMnemonic_bits264_roundtrip e h
  have hCsLt := checksumByte_lt e
  have hMod : (checksumByte e + checksumBound * entropyToNat e) % checksumBound = checksumByte e :=
    add_mul_mod_eq (checksumByte e) (entropyToNat e) checksumBound hCsLt
  have hDiv : (checksumByte e + checksumBound * entropyToNat e) / checksumBound = entropyToNat e :=
    add_mul_div_eq (checksumByte e) (entropyToNat e) checksumBound hCsLt
  have hEnt : natToEntropy (entropyToNat e) = e := natToEntropy_entropyToNat e h
  have hShape := encodeMnemonic_shape e
  have hAll : (encodeMnemonic e).words.all (fun w => decide (w < wordRadix)) = true := by
    rw [List.all_eq_true]
    intro w hMem
    exact decide_eq_true (hShape.2.1 w hMem)
  unfold verifyChecksum
  dsimp only
  rw [hBits, hMod, hDiv, hEnt, hShape.1, hAll]
  have hCsEq : (encodeMnemonic e).checksum = checksumByte e := rfl
  rw [hCsEq]
  simp [mnemonicWordCount, hCsLt]

/-- PQW1a: Exact round-trip bijection — encoding any valid 256-bit `PqEntropy`
    to a 24-word mnemonic and decoding it always recovers the exact `PqEntropy`. -/
theorem decodeMnemonic_encodeMnemonic (e : PqEntropy) (h : e.valid) :
    decodeMnemonic (encodeMnemonic e) = some e := by
  unfold decodeMnemonic
  rw [verifyChecksum_encodeMnemonic e h]
  simp only [↓reduceIte]
  rw [encodeMnemonic_bits264_roundtrip e h]
  rw [add_mul_div_eq (checksumByte e) (entropyToNat e) checksumBound (checksumByte_lt e)]
  rw [natToEntropy_entropyToNat e h]

/-- PQW1b: Encoding is strictly injective on valid 256-bit entropies. -/
theorem encodeMnemonic_injective (e1 e2 : PqEntropy) (h1 : e1.valid) (h2 : e2.valid)
    (hEq : encodeMnemonic e1 = encodeMnemonic e2) : e1 = e2 := by
  have d1 := decodeMnemonic_encodeMnemonic e1 h1
  have d2 := decodeMnemonic_encodeMnemonic e2 h2
  rw [hEq] at d1
  rw [d1] at d2
  exact Option.some.inj d2

/-- PQW1c: Every successfully decoded mnemonic yields a valid 256-bit entropy. -/
theorem decodeMnemonic_yields_valid (m : MnemonicPhrase) (e : PqEntropy)
    (h : decodeMnemonic m = some e) : e.valid := by
  unfold decodeMnemonic at h
  cases hV : verifyChecksum m with
  | false => simp [hV] at h
  | true =>
    simp [hV] at h
    subst h
    exact natToEntropy_valid _

/-- PQW1d: Exact written 24-word paper backup & restore bijection — the same
    24 words + passphrase ALWAYS recover the exact `ML-DSA-65` + `ML-KEM-768`
    wallet (zero lockout). -/
theorem restoreFromWrittenWords_bijective (e : PqEntropy) (pp : PassphraseTag) (h : e.valid) :
    restoreFromWrittenWords (encodeMnemonic e) pp = some (derivePqWallet e pp) := by
  unfold restoreFromWrittenWords
  rw [decodeMnemonic_encodeMnemonic e h]

/-- PQW1e: Fail-closed paper typo rejection — any mnemonic failing checksum
    verification is unconditionally rejected (`none`). -/
theorem corrupted_checksum_always_rejected (m : MnemonicPhrase) (pp : PassphraseTag)
    (hBad : verifyChecksum m = false) :
    restoreFromWrittenWords m pp = none := by
  unfold restoreFromWrittenWords decodeMnemonic
  simp [hBad]

/-- PQW1f: Any phrase with fewer or more than 24 words fails closed (`none`). -/
theorem wrong_word_count_always_rejected (m : MnemonicPhrase) (pp : PassphraseTag)
    (hLen : m.words.length ≠ 24) :
    restoreFromWrittenWords m pp = none := by
  apply corrupted_checksum_always_rejected m pp
  unfold verifyChecksum
  have hNe : (m.words.length == mnemonicWordCount) = false := by
    simp [mnemonicWordCount, hLen]
  simp [hNe]

/-- PQW1g: Any phrase containing an out-of-dictionary word index (`≥ 2048`)
    fails closed (`none`). -/
theorem out_of_range_word_always_rejected (m : MnemonicPhrase) (pp : PassphraseTag)
    (w : Nat) (hMem : w ∈ m.words) (hGe : w ≥ 2048) :
    restoreFromWrittenWords m pp = none := by
  apply corrupted_checksum_always_rejected m pp
  unfold verifyChecksum
  have hAllFalse : m.words.all (fun x => decide (x < wordRadix)) = false := by
    cases hAll : m.words.all (fun x => decide (x < wordRadix)) with
    | false => rfl
    | true =>
      have hLt : w < wordRadix := of_decide_eq_true ((List.all_eq_true.mp hAll) w hMem)
      unfold wordRadix at hLt
      omega
  simp [hAllFalse]

/-- PQW1h: Strict cryptographic domain separation — derived `ML-DSA-65` signing
    key, `ML-KEM-768` encryption key, and primary address are pairwise distinct. -/
theorem derivePqWallet_domain_separated (e : PqEntropy) (pp : PassphraseTag) :
    (derivePqWallet e pp).mldsa65Pub ≠ (derivePqWallet e pp).mlkem768Pub ∧
    (derivePqWallet e pp).mldsa65Pub ≠ (derivePqWallet e pp).primaryAddr ∧
    (derivePqWallet e pp).mlkem768Pub ≠ (derivePqWallet e pp).primaryAddr := by
  unfold derivePqWallet
  dsimp only
  refine ⟨by omega, by omega, by omega⟩

/-! ## PQW2 — Zero Seed / Mnemonic Exfiltration & Burnable Zero-Residue -/

/-- All possible output boundaries in the mobile runtime where wallet data
    could attempt to flow. -/
inductive WalletBoundarySink where
  | hsmSecureStorage
  | paperOfflineDisplay
  | appLog
  | llmContext
  | swzipExport
  | cloudNetwork
  deriving DecidableEq, Repr

def WalletBoundarySink.name : WalletBoundarySink → String
  | .hsmSecureStorage    => "hsm_secure_storage"
  | .paperOfflineDisplay => "paper_offline_display"
  | .appLog              => "app_log"
  | .llmContext          => "llm_context"
  | .swzipExport         => "swzip_export"
  | .cloudNetwork        => "cloud_network"

/-- Strict allowlist gate permitting seed/mnemonic output ONLY to hardware
    secure storage or an offline paper-backup display. -/
def allowSeedOutput : WalletBoundarySink → Bool
  | .hsmSecureStorage    => true
  | .paperOfflineDisplay => true
  | .appLog              => false
  | .llmContext          => false
  | .swzipExport         => false
  | .cloudNetwork        => false

/-- Guarded seed emitter enforcing `allowSeedOutput`. -/
def emitSeedToSink (e : PqEntropy) (s : WalletBoundarySink) : Option PqEntropy :=
  if allowSeedOutput s then some e else none

/-- Guarded 24-word mnemonic emitter enforcing `allowSeedOutput`. -/
def emitMnemonicToSink (m : MnemonicPhrase) (s : WalletBoundarySink) : Option MnemonicPhrase :=
  if allowSeedOutput s then some m else none

/-- PQW2a: Seed and mnemonic material can NEVER be exfiltrated to any sink
    other than `hsmSecureStorage` or `paperOfflineDisplay`. -/
theorem seed_never_exfiltrated_to_unsafe_sink (s : WalletBoundarySink)
    (h : allowSeedOutput s = true) :
    s = .hsmSecureStorage ∨ s = .paperOfflineDisplay := by
  cases s with
  | hsmSecureStorage    => exact Or.inl rfl
  | paperOfflineDisplay => exact Or.inr rfl
  | appLog              => cases h
  | llmContext          => cases h
  | swzipExport         => cases h
  | cloudNetwork        => cases h

/-- PQW2b: Every non-vault sink (`appLog`, `llmContext`, `swzipExport`,
    `cloudNetwork`) unconditionally rejects seed output. -/
theorem seed_blocked_from_non_vault_sinks :
    allowSeedOutput .appLog = false ∧
    allowSeedOutput .llmContext = false ∧
    allowSeedOutput .swzipExport = false ∧
    allowSeedOutput .cloudNetwork = false :=
  ⟨rfl, rfl, rfl, rfl⟩

/-- PQW2c: Guarded seed emission succeeds ONLY on trusted vault/paper sinks. -/
theorem emitSeedToSink_only_trusted (e : PqEntropy) (s : WalletBoundarySink) (out : PqEntropy)
    (h : emitSeedToSink e s = some out) :
    (s = .hsmSecureStorage ∨ s = .paperOfflineDisplay) ∧ out = e := by
  unfold emitSeedToSink at h
  cases hA : allowSeedOutput s with
  | false => simp [hA] at h
  | true =>
    simp [hA] at h
    exact ⟨seed_never_exfiltrated_to_unsafe_sink s hA, h.symm⟩

/-- PQW2d: Guarded mnemonic emission succeeds ONLY on trusted vault/paper sinks. -/
theorem emitMnemonicToSink_only_trusted (m : MnemonicPhrase) (s : WalletBoundarySink)
    (out : MnemonicPhrase) (h : emitMnemonicToSink m s = some out) :
    (s = .hsmSecureStorage ∨ s = .paperOfflineDisplay) ∧ out = m := by
  unfold emitMnemonicToSink at h
  cases hA : allowSeedOutput s with
  | false => simp [hA] at h
  | true =>
    simp [hA] at h
    exact ⟨seed_never_exfiltrated_to_unsafe_sink s hA, h.symm⟩

/-- In-memory and on-device state of an active or ephemeral sovereign PQ wallet. -/
structure WalletVaultState where
  seed : Option PqEntropy
  mnemonic : Option MnemonicPhrase
  activeKeys : Option PqWalletKeys
  ambientEgressBytes : Nat
  burned : Bool
  deriving DecidableEq, Repr

/-- Zeroizing burn operation wiping ephemeral or destroyed wallet material with
    zero network egress. -/
def burnWallet (_ : WalletVaultState) : WalletVaultState :=
  { seed := none
    mnemonic := none
    activeKeys := none
    ambientEgressBytes := 0
    burned := true }

/-- `.swzip` bundle sanitizer stripping all secret seed/mnemonic material while
    retaining only public keys and zero ambient egress. -/
def sanitizeForSwzipExport (st : WalletVaultState) : WalletVaultState :=
  { seed := none
    mnemonic := none
    activeKeys := st.activeKeys
    ambientEgressBytes := 0
    burned := st.burned }

/-- PQW2e: Burning a wallet leaves zero cryptographic residue and zero ambient egress. -/
theorem burnWallet_leaves_zero_residue (st : WalletVaultState) :
    (burnWallet st).seed = none ∧
    (burnWallet st).mnemonic = none ∧
    (burnWallet st).ambientEgressBytes = 0 :=
  ⟨rfl, rfl, rfl⟩

/-- PQW2f: Burning a wallet also clears active keys and sets `burned = true`. -/
theorem burnWallet_clears_keys_and_marks_burned (st : WalletVaultState) :
    (burnWallet st).activeKeys = none ∧ (burnWallet st).burned = true :=
  ⟨rfl, rfl⟩

/-- PQW2g: Wallet burn is strictly idempotent. -/
theorem burnWallet_idempotent (st : WalletVaultState) :
    burnWallet (burnWallet st) = burnWallet st :=
  rfl

/-- PQW2h: `.swzip` bundle sanitization never exports seed or mnemonic material. -/
theorem swzipExport_never_contains_seed_or_mnemonic (st : WalletVaultState) :
    (sanitizeForSwzipExport st).seed = none ∧
    (sanitizeForSwzipExport st).mnemonic = none ∧
    (sanitizeForSwzipExport st).ambientEgressBytes = 0 :=
  ⟨rfl, rfl, rfl⟩

/-! ## PERC3 — Panic-Free Bounded Arithmetic (Basis-Point Fees & Margin Ratios) -/

/-- Basis-point denominator (`10_000 bps = 100%`). -/
def bpsDenom : Nat := 10000

/-- Floor basis-point fee calculation: `(amt * bps) / 10000`. -/
def checkedFeeAmount (amt bps : Nat) : Nat :=
  (amt * bps) / bpsDenom

/-- Net principal transferred after deducting `checkedFeeAmount`. -/
def checkedNetAmount (amt bps : Nat) : Nat :=
  amt - checkedFeeAmount amt bps

/-- Panic-free checked division returning `none` on zero divisor. -/
def checkedDiv (num den : Nat) : Option Nat :=
  if den == 0 then none else some (num / den)

/-- Panic-free checked 64-bit multiplication rejecting u64 overflow. -/
def checkedMulU64 (a b : Nat) : Option Nat :=
  let prod := a * b
  if prod < limb64Bound then some prod else none

/-- Panic-free checked margin ratio in basis points (`(equity * 10000) / notional`),
    returning `none` when `notional = 0` or when scaling overflows 64 bits. -/
def checkedMarginBps (equity notional : Nat) : Option Nat :=
  if notional == 0 then none
  else
    let scaled := equity * bpsDenom
    if scaled < limb64Bound then some (scaled / notional) else none

/-- PERC3a: For any valid fee rate `bps ≤ 10000`, the computed fee never exceeds
    the principal amount (`(amt * bps) / 10000 ≤ amt`). -/
theorem checkedFeeAmount_le_principal (amt bps : Nat) (h : bps ≤ 10000) :
    (amt * bps) / 10000 ≤ amt := by
  have hMul : amt * bps ≤ amt * 10000 := Nat.mul_le_mul_left amt h
  have hDiv : (amt * bps) / 10000 ≤ (amt * 10000) / 10000 := Nat.div_le_div_right hMul
  have hCancel : (amt * 10000) / 10000 = amt := Nat.mul_div_cancel amt (by decide : 0 < 10000)
  omega

/-- PERC3b: Exact dust-free conservation between net transfer and fee (`net + fee = amt`). -/
theorem checkedNetAmount_add_fee_eq (amt bps : Nat) (h : bps ≤ 10000) :
    checkedNetAmount amt bps + checkedFeeAmount amt bps = amt := by
  unfold checkedNetAmount checkedFeeAmount bpsDenom
  have hLe := checkedFeeAmount_le_principal amt bps h
  omega

/-- PERC3c: Checked division never divides by zero. -/
theorem checkedDiv_zero_none (num : Nat) : checkedDiv num 0 = none := rfl

/-- PERC3d: Checked 64-bit multiplication strictly enforces the `< 2^64` overflow guard. -/
theorem checkedMulU64_some_bounded (a b prod : Nat) (h : checkedMulU64 a b = some prod) :
    prod < limb64Bound ∧ prod = a * b := by
  unfold checkedMulU64 at h
  dsimp only at h
  split at h
  · rename_i hLt
    cases h
    exact ⟨hLt, rfl⟩
  · cases h

/-- PERC3e: Checked margin ratio rejects zero notional without dividing by zero. -/
theorem checkedMarginBps_zero_notional_none (equity : Nat) :
    checkedMarginBps equity 0 = none := rfl

/-- PERC3f: Whenever `checkedMarginBps` returns `some bps`, notional is strictly
    positive, the scaled numerator fits in u64, and `bps` is exact. -/
theorem checkedMarginBps_some_valid (equity notional bps : Nat)
    (h : checkedMarginBps equity notional = some bps) :
    notional > 0 ∧ equity * 10000 < limb64Bound ∧ bps = (equity * 10000) / notional := by
  unfold checkedMarginBps bpsDenom at h
  dsimp only at h
  cases hZero : (notional == 0) with
  | true => simp [hZero] at h
  | false =>
    simp [hZero] at h
    have hPos : notional > 0 := by
      have hNe : notional ≠ 0 := by simpa using hZero
      omega
    exact ⟨hPos, h.1, h.2.symm⟩

/-! ## PERC1 — Percolator-Style Strict Conservation of Value & Cross-Domain Isolation -/

/-- Isolated accounting domains modelled after `aeyakovenko/percolator` & `percolator-lean`. -/
inductive LedgerDomain where
  | baseStock
  | domainA
  | domainB
  | insurancePool
  deriving DecidableEq, Repr

def LedgerDomain.name : LedgerDomain → String
  | .baseStock     => "base_stock"
  | .domainA       => "domain_a"
  | .domainB       => "domain_b"
  | .insurancePool => "insurance_pool"

/-- Four-bucket isolated collateral ledger. -/
structure DomainLedger where
  baseStock : Nat
  domainA : Nat
  domainB : Nat
  insurancePool : Nat
  deriving DecidableEq, Repr

/-- Exact conserved total value across all isolated domains and insurance pool. -/
def totalBalance (l : DomainLedger) : Nat :=
  l.baseStock + l.domainA + l.domainB + l.insurancePool

def domainBalance (l : DomainLedger) : LedgerDomain → Nat
  | .baseStock     => l.baseStock
  | .domainA       => l.domainA
  | .domainB       => l.domainB
  | .insurancePool => l.insurancePool

def addDomain (l : DomainLedger) (d : LedgerDomain) (amt : Nat) : DomainLedger :=
  match d with
  | .baseStock     => { l with baseStock     := l.baseStock + amt }
  | .domainA       => { l with domainA       := l.domainA + amt }
  | .domainB       => { l with domainB       := l.domainB + amt }
  | .insurancePool => { l with insurancePool := l.insurancePool + amt }

def subDomain (l : DomainLedger) (d : LedgerDomain) (amt : Nat) : DomainLedger :=
  match d with
  | .baseStock     => { l with baseStock     := l.baseStock - amt }
  | .domainA       => { l with domainA       := l.domainA - amt }
  | .domainB       => { l with domainB       := l.domainB - amt }
  | .insurancePool => { l with insurancePool := l.insurancePool - amt }

theorem totalBalance_addDomain (l : DomainLedger) (d : LedgerDomain) (amt : Nat) :
    totalBalance (addDomain l d amt) = totalBalance l + amt := by
  cases l; cases d <;> unfold totalBalance addDomain <;> dsimp only <;> omega

theorem totalBalance_subDomain (l : DomainLedger) (d : LedgerDomain) (amt : Nat)
    (h : amt ≤ domainBalance l d) :
    totalBalance (subDomain l d amt) + amt = totalBalance l := by
  cases l; cases d <;> unfold totalBalance subDomain domainBalance at * <;> dsimp only at * <;> omega

theorem domainBalance_addDomain_ne (l : DomainLedger) (d d' : LedgerDomain) (amt : Nat)
    (hNe : d' ≠ d) :
    domainBalance (addDomain l d amt) d' = domainBalance l d' := by
  cases l; cases d <;> cases d' <;> first | contradiction | rfl

theorem domainBalance_subDomain_ne (l : DomainLedger) (d d' : LedgerDomain) (amt : Nat)
    (hNe : d' ≠ d) :
    domainBalance (subDomain l d amt) d' = domainBalance l d' := by
  cases l; cases d <;> cases d' <;> first | contradiction | rfl

/-- Percolator-style state transition operation with fee, oracle freshness,
    price-clamp band, post-trade maintenance margin, and explicit cross-domain
    authorization. -/
structure ContractTransferOp where
  fromDomain : LedgerDomain
  toDomain : LedgerDomain
  amount : Nat
  feeBps : Nat
  oracleStale : Bool
  priceMoveBps : Nat
  maxPriceClampBps : Nat
  postMarginBps : Nat
  maintMarginBps : Nat
  explicitCrossDomainAuth : Bool
  deriving DecidableEq, Repr

/-- True whenever a transfer crosses distinct domains without explicit backed
    cross-domain authorization (blocks silent cross-domain collateral drains). -/
def ContractTransferOp.unauthorizedCrossDomainDrain (op : ContractTransferOp) : Bool :=
  (op.fromDomain != op.toDomain) && !op.explicitCrossDomainAuth

/-- Percolator-inspired guarded ledger transition enforcing:
    1. Cross-domain isolation (`unauthorizedCrossDomainDrain = false`),
    2. Fresh oracle (`oracleStale = false`),
    3. Bounded price-clamp movement (`priceMoveBps ≤ maxPriceClampBps`),
    4. Maintenance-margin solvency (`postMarginBps ≥ maintMarginBps`),
    5. Valid basis-point fee (`feeBps ≤ 10000`),
    6. No source overdraw (`amount ≤ domainBalance l fromDomain`), and
    7. Exact zero-dust conservation (`net + fee = amount` routed to `toDomain`
       and `insurancePool`). -/
def applyPercolatorStep (l : DomainLedger) (op : ContractTransferOp) : Option DomainLedger :=
  if op.unauthorizedCrossDomainDrain then none
  else if op.oracleStale then none
  else if op.priceMoveBps > op.maxPriceClampBps then none
  else if op.postMarginBps < op.maintMarginBps then none
  else if op.feeBps > bpsDenom then none
  else if op.amount > domainBalance l op.fromDomain then none
  else
    let fee := checkedFeeAmount op.amount op.feeBps
    let net := checkedNetAmount op.amount op.feeBps
    let l1 := subDomain l op.fromDomain op.amount
    let l2 := addDomain l1 op.toDomain net
    let l3 := addDomain l2 .insurancePool fee
    some l3

/-- Atomic step executor returning `(l', true)` on valid step or exact rollback
    `(l, false)` on any invariant rejection. -/
def applyPercolatorStepOrRollback (l : DomainLedger) (op : ContractTransferOp) :
    DomainLedger × Bool :=
  match applyPercolatorStep l op with
  | some l' => (l', true)
  | none    => (l, false)

/-- Execute an arbitrary sequence of Percolator contract ops with atomic rollback
    on every rejected step. -/
def applyPercolatorTrace (l : DomainLedger) : List ContractTransferOp → DomainLedger
  | []        => l
  | op :: ops => applyPercolatorTrace (applyPercolatorStepOrRollback l op).1 ops

/-- PERC1a: Strict conservation of total value — no accepted Percolator step can
    create unbacked value or leak a single unit across all four domains. -/
theorem percolator_step_conserves_total_value (l : DomainLedger) (op : ContractTransferOp)
    (l' : DomainLedger) (h : applyPercolatorStep l op = some l') :
    totalBalance l' = totalBalance l := by
  unfold applyPercolatorStep at h
  split at h; · cases h
  split at h; · cases h
  split at h; · cases h
  split at h; · cases h
  split at h; · cases h
  split at h; · cases h
  rename_i _ _ _ _ hFeeNotGt hAmtNotGt
  cases h
  have hFeeLe : op.feeBps ≤ 10000 := by unfold bpsDenom at hFeeNotGt; omega
  have hAmtLe : op.amount ≤ domainBalance l op.fromDomain := by omega
  have hAdd3 := totalBalance_addDomain
    (addDomain (subDomain l op.fromDomain op.amount) op.toDomain
      (checkedNetAmount op.amount op.feeBps))
    .insurancePool (checkedFeeAmount op.amount op.feeBps)
  have hAdd2 := totalBalance_addDomain
    (subDomain l op.fromDomain op.amount) op.toDomain
    (checkedNetAmount op.amount op.feeBps)
  have hSub1 := totalBalance_subDomain l op.fromDomain op.amount hAmtLe
  have hNetFee := checkedNetAmount_add_fee_eq op.amount op.feeBps hFeeLe
  omega

/-- PERC1b: Unauthorized cross-domain collateral drain is unconditionally blocked. -/
theorem percolator_cross_domain_theft_blocked (l : DomainLedger) (op : ContractTransferOp)
    (h : op.unauthorizedCrossDomainDrain = true) :
    applyPercolatorStep l op = none := by
  unfold applyPercolatorStep
  simp [h]

/-- PERC1c: Any stale oracle OR price move exceeding `maxPriceClampBps` is blocked. -/
theorem percolator_stale_or_clamped_oracle_blocked (l : DomainLedger) (op : ContractTransferOp)
    (h : op.oracleStale = true ∨ op.priceMoveBps > op.maxPriceClampBps) :
    applyPercolatorStep l op = none := by
  unfold applyPercolatorStep
  rcases h with hStale | hClamp
  · split
    · rfl
    · simp
  · split
    · rfl
    · split
      · rfl
      · simp

/-- PERC1d: Any operation leaving post-trade margin below maintenance margin is blocked. -/
theorem percolator_insolvent_margin_blocked (l : DomainLedger) (op : ContractTransferOp)
    (h : op.postMarginBps < op.maintMarginBps) :
    applyPercolatorStep l op = none := by
  unfold applyPercolatorStep
  split; · rfl
  split; · rfl
  split; · rfl
  simp

/-- PERC1e: Source overdraw (`amount > domainBalance l fromDomain`) is always blocked. -/
theorem percolator_overdraw_blocked (l : DomainLedger) (op : ContractTransferOp)
    (h : op.amount > domainBalance l op.fromDomain) :
    applyPercolatorStep l op = none := by
  unfold applyPercolatorStep
  split; · rfl
  split; · rfl
  split; · rfl
  split; · rfl
  split; · rfl
  simp

/-- PERC1f: Excessive fee rate (`feeBps > 10000`) is always blocked. -/
theorem percolator_excessive_fee_blocked (l : DomainLedger) (op : ContractTransferOp)
    (h : op.feeBps > 10000) :
    applyPercolatorStep l op = none := by
  unfold applyPercolatorStep bpsDenom
  split; · rfl
  split; · rfl
  split; · rfl
  split; · rfl
  simp

/-- PERC1g: Strict untouched-domain non-interference — any domain distinct from
    `fromDomain`, `toDomain`, and `insurancePool` is bit-for-bit invariant. -/
theorem percolator_untouched_domain_invariant (l : DomainLedger) (op : ContractTransferOp)
    (l' : DomainLedger) (d : LedgerDomain)
    (h : applyPercolatorStep l op = some l')
    (hFrom : d ≠ op.fromDomain) (hTo : d ≠ op.toDomain) (hIns : d ≠ .insurancePool) :
    domainBalance l' d = domainBalance l d := by
  unfold applyPercolatorStep at h
  split at h; · cases h
  split at h; · cases h
  split at h; · cases h
  split at h; · cases h
  split at h; · cases h
  split at h; · cases h
  cases h
  rw [domainBalance_addDomain_ne _ .insurancePool d _ hIns]
  rw [domainBalance_addDomain_ne _ op.toDomain d _ hTo]
  rw [domainBalance_subDomain_ne _ op.fromDomain d _ hFrom]

/-- PERC1h: Domain B collateral isolation — Domain A PnL / baseStock settlements
    never alter `domainB` balance. -/
theorem percolator_domainB_isolated_from_domainA_pnl (l : DomainLedger) (op : ContractTransferOp)
    (l' : DomainLedger) (h : applyPercolatorStep l op = some l')
    (hFrom : op.fromDomain = .domainA)
    (hTo : op.toDomain = .baseStock ∨ op.toDomain = .domainA) :
    l'.domainB = l.domainB := by
  have hNeFrom : LedgerDomain.domainB ≠ op.fromDomain := by rw [hFrom]; decide
  have hNeTo : LedgerDomain.domainB ≠ op.toDomain := by
    rcases hTo with hB | hA
    · rw [hB]; decide
    · rw [hA]; decide
  have hNeIns : LedgerDomain.domainB ≠ .insurancePool := by decide
  exact percolator_untouched_domain_invariant l op l' .domainB h hNeFrom hNeTo hNeIns

/-- PERC1i: Atomic rollback leaves the ledger completely unchanged on rejection. -/
theorem percolator_rollback_leaves_ledger_unchanged (l : DomainLedger) (op : ContractTransferOp)
    (h : applyPercolatorStep l op = none) :
    applyPercolatorStepOrRollback l op = (l, false) := by
  unfold applyPercolatorStepOrRollback
  rw [h]

/-- PERC1j: Every single step-or-rollback conserves total value. -/
theorem percolator_step_or_rollback_conserves_total_value (l : DomainLedger)
    (op : ContractTransferOp) :
    totalBalance (applyPercolatorStepOrRollback l op).1 = totalBalance l := by
  unfold applyPercolatorStepOrRollback
  cases h : applyPercolatorStep l op with
  | none    => rfl
  | some l' => exact percolator_step_conserves_total_value l op l' h

/-- PERC1k: Arbitrary multi-step Percolator traces strictly conserve total value. -/
theorem percolator_trace_conserves_total_value (l : DomainLedger)
    (ops : List ContractTransferOp) :
    totalBalance (applyPercolatorTrace l ops) = totalBalance l := by
  induction ops generalizing l with
  | nil => rfl
  | cons op rest ih =>
    unfold applyPercolatorTrace
    rw [ih (applyPercolatorStepOrRollback l op).1]
    exact percolator_step_or_rollback_conserves_total_value l op

/-! ## PERC2 — Zero Blind Signing & Hidden Contract-Manipulation Blocker -/

/-- All 7 classes of hidden contract manipulation invisible without contract-level
    pre-flight simulation and taint analysis. -/
inductive ManipulationReason where
  | hiddenAuthorityTakeover
  | approvalExceedsUserCap
  | recipientMismatch
  | conservationViolation
  | toxicOracleOrMatcher
  | marginInsolvency
  | untrustedOriginTaint
  deriving DecidableEq, Repr

def ManipulationReason.name : ManipulationReason → String
  | .hiddenAuthorityTakeover => "hidden_authority_takeover"
  | .approvalExceedsUserCap  => "approval_exceeds_user_cap"
  | .recipientMismatch       => "recipient_mismatch"
  | .conservationViolation   => "conservation_violation"
  | .toxicOracleOrMatcher    => "toxic_oracle_or_matcher"
  | .marginInsolvency        => "margin_insolvency"
  | .untrustedOriginTaint    => "untrusted_origin_taint"

/-- Decision emitted by the pre-flight contract guard prior to any `ML-DSA-65`
    hardware signing request. -/
inductive SignDecision where
  | approvedMlDsa65
  | blockedHiddenManipulation (reason : ManipulationReason)
  | awaitingBiometric
  deriving DecidableEq, Repr

def SignDecision.name : SignDecision → String
  | .approvedMlDsa65              => "approved_mldsa65"
  | .blockedHiddenManipulation r  => "blocked:" ++ r.name
  | .awaitingBiometric            => "awaiting_biometric"

/-- Full pre-flight inspection report covering all 7 hidden contract manipulation
    vectors plus user biometric confirmation. -/
structure TxPreflightInspection where
  hiddenAuthorityTakeover : Bool
  approvalExceedsUserCap : Bool
  recipientMismatch : Bool
  conservationViolation : Bool
  toxicOracleOrMatcher : Bool
  marginInsolvency : Bool
  untrustedOriginTaint : Bool
  biometricConfirmed : Bool
  deriving DecidableEq, Repr

/-- Disjunction over all 7 hidden contract manipulation detectors. -/
def hasAnyHiddenManipulation (tx : TxPreflightInspection) : Bool :=
  tx.hiddenAuthorityTakeover ||
  tx.approvalExceedsUserCap ||
  tx.recipientMismatch ||
  tx.conservationViolation ||
  tx.toxicOracleOrMatcher ||
  tx.marginInsolvency ||
  tx.untrustedOriginTaint

/-- Pre-flight gate evaluated BEFORE any `ML-DSA-65` signature can be emitted.
    Every manipulation check runs strictly ahead of `biometricConfirmed`. -/
def preflightAndSignMlDsa65 (tx : TxPreflightInspection) : SignDecision :=
  if tx.hiddenAuthorityTakeover then .blockedHiddenManipulation .hiddenAuthorityTakeover
  else if tx.approvalExceedsUserCap then .blockedHiddenManipulation .approvalExceedsUserCap
  else if tx.recipientMismatch then .blockedHiddenManipulation .recipientMismatch
  else if tx.conservationViolation then .blockedHiddenManipulation .conservationViolation
  else if tx.toxicOracleOrMatcher then .blockedHiddenManipulation .toxicOracleOrMatcher
  else if tx.marginInsolvency then .blockedHiddenManipulation .marginInsolvency
  else if tx.untrustedOriginTaint then .blockedHiddenManipulation .untrustedOriginTaint
  else if tx.biometricConfirmed then .approvedMlDsa65
  else .awaitingBiometric

/-- PERC2a: Any hidden contract manipulation ALWAYS produces an explicit
    `blockedHiddenManipulation` reason (never approved, never silently passed). -/
theorem sign_blocked_on_any_hidden_manipulation (tx : TxPreflightInspection)
    (h : hasAnyHiddenManipulation tx = true) :
    ∃ r, preflightAndSignMlDsa65 tx = .blockedHiddenManipulation r := by
  cases tx with
  | mk f1 f2 f3 f4 f5 f6 f7 bio =>
    unfold hasAnyHiddenManipulation at h
    unfold preflightAndSignMlDsa65
    dsimp only at h ⊢
    cases f1
    · cases f2
      · cases f3
        · cases f4
          · cases f5
            · cases f6
              · cases f7
                · simp at h
                · exact ⟨.untrustedOriginTaint, rfl⟩
              · exact ⟨.marginInsolvency, rfl⟩
            · exact ⟨.toxicOracleOrMatcher, rfl⟩
          · exact ⟨.conservationViolation, rfl⟩
        · exact ⟨.recipientMismatch, rfl⟩
      · exact ⟨.approvalExceedsUserCap, rfl⟩
    · exact ⟨.hiddenAuthorityTakeover, rfl⟩

/-- PERC2b: Zero blind signing — if ANY of the 7 hidden contract manipulations
    is detected, `preflightAndSignMlDsa65` NEVER emits `.approvedMlDsa65`. -/
theorem hidden_manipulation_always_blocks_signature (tx : TxPreflightInspection)
    (h : hasAnyHiddenManipulation tx = true) :
    preflightAndSignMlDsa65 tx ≠ .approvedMlDsa65 := by
  rcases sign_blocked_on_any_hidden_manipulation tx h with ⟨r, hBlk⟩
  rw [hBlk]
  intro hEq
  cases hEq

/-- PERC2c: Soundness of emitted `ML-DSA-65` signatures — approval strictly
    implies ALL 7 hidden manipulation checks are clean AND biometric confirmation
    was granted. -/
theorem signature_implies_all_invariants_and_biometric (tx : TxPreflightInspection)
    (h : preflightAndSignMlDsa65 tx = .approvedMlDsa65) :
    hasAnyHiddenManipulation tx = false ∧ tx.biometricConfirmed = true := by
  cases tx with
  | mk f1 f2 f3 f4 f5 f6 f7 bio =>
    unfold preflightAndSignMlDsa65 at h
    unfold hasAnyHiddenManipulation
    dsimp only at h ⊢
    cases f1 <;> cases f2 <;> cases f3 <;> cases f4 <;>
    cases f5 <;> cases f6 <;> cases f7 <;> cases bio <;>
    simp_all

/-- PERC2d: Exact biconditional characterization of `ML-DSA-65` signature approval. -/
theorem preflightAndSignMlDsa65_approved_iff (tx : TxPreflightInspection) :
    preflightAndSignMlDsa65 tx = .approvedMlDsa65 ↔
      (hasAnyHiddenManipulation tx = false ∧ tx.biometricConfirmed = true) := by
  constructor
  · exact signature_implies_all_invariants_and_biometric tx
  · intro ⟨hClean, hBio⟩
    cases tx with
    | mk f1 f2 f3 f4 f5 f6 f7 bio =>
      unfold hasAnyHiddenManipulation at hClean
      unfold preflightAndSignMlDsa65
      dsimp only at hClean hBio ⊢
      cases f1 <;> cases f2 <;> cases f3 <;> cases f4 <;>
      cases f5 <;> cases f6 <;> cases f7 <;> cases bio <;>
      simp_all

/-- PERC2e: Clean transactions without biometric confirmation pause cleanly at
    `.awaitingBiometric`. -/
theorem clean_without_biometric_awaits (tx : TxPreflightInspection)
    (hClean : hasAnyHiddenManipulation tx = false)
    (hNoBio : tx.biometricConfirmed = false) :
    preflightAndSignMlDsa65 tx = .awaitingBiometric := by
  cases tx with
  | mk f1 f2 f3 f4 f5 f6 f7 bio =>
    unfold hasAnyHiddenManipulation at hClean
    unfold preflightAndSignMlDsa65
    dsimp only at hClean hNoBio ⊢
    cases f1 <;> cases f2 <;> cases f3 <;> cases f4 <;>
    cases f5 <;> cases f6 <;> cases f7 <;> cases bio <;>
    simp_all

/-- PERC2f: Every single one of the 7 hidden manipulations independently blocks
    `ML-DSA-65` signing even if `biometricConfirmed = true`. -/
theorem all_seven_manipulations_individually_block (tx : TxPreflightInspection) :
    (tx.hiddenAuthorityTakeover = true → preflightAndSignMlDsa65 tx ≠ .approvedMlDsa65) ∧
    (tx.approvalExceedsUserCap = true → preflightAndSignMlDsa65 tx ≠ .approvedMlDsa65) ∧
    (tx.recipientMismatch = true → preflightAndSignMlDsa65 tx ≠ .approvedMlDsa65) ∧
    (tx.conservationViolation = true → preflightAndSignMlDsa65 tx ≠ .approvedMlDsa65) ∧
    (tx.toxicOracleOrMatcher = true → preflightAndSignMlDsa65 tx ≠ .approvedMlDsa65) ∧
    (tx.marginInsolvency = true → preflightAndSignMlDsa65 tx ≠ .approvedMlDsa65) ∧
    (tx.untrustedOriginTaint = true → preflightAndSignMlDsa65 tx ≠ .approvedMlDsa65) := by
  refine ⟨?_, ?_, ?_, ?_, ?_, ?_, ?_⟩
  · intro h; exact hidden_manipulation_always_blocks_signature tx (by simp [hasAnyHiddenManipulation, h])
  · intro h; exact hidden_manipulation_always_blocks_signature tx (by simp [hasAnyHiddenManipulation, h])
  · intro h; exact hidden_manipulation_always_blocks_signature tx (by simp [hasAnyHiddenManipulation, h])
  · intro h; exact hidden_manipulation_always_blocks_signature tx (by simp [hasAnyHiddenManipulation, h])
  · intro h; exact hidden_manipulation_always_blocks_signature tx (by simp [hasAnyHiddenManipulation, h])
  · intro h; exact hidden_manipulation_always_blocks_signature tx (by simp [hasAnyHiddenManipulation, h])
  · intro h; exact hidden_manipulation_always_blocks_signature tx (by simp [hasAnyHiddenManipulation, h])

/-- Build a `TxPreflightInspection` directly from a Percolator contract
    simulation plus authority, cap, recipient, origin-taint, and biometric checks. -/
def inspectSimulatedTransfer (l : DomainLedger) (op : ContractTransferOp)
    (authorityTakeover approvalOverCap recipientDiff originTaint biometric : Bool) :
    TxPreflightInspection :=
  let sim := applyPercolatorStep l op
  let toxic := op.oracleStale || decide (op.priceMoveBps > op.maxPriceClampBps)
  let insolvent := decide (op.postMarginBps < op.maintMarginBps)
  let conservationFail :=
    op.unauthorizedCrossDomainDrain ||
    decide (op.feeBps > bpsDenom) ||
    decide (op.amount > domainBalance l op.fromDomain) ||
    sim.isNone
  { hiddenAuthorityTakeover := authorityTakeover
    approvalExceedsUserCap := approvalOverCap
    recipientMismatch := recipientDiff
    conservationViolation := conservationFail
    toxicOracleOrMatcher := toxic
    marginInsolvency := insolvent
    untrustedOriginTaint := originTaint
    biometricConfirmed := biometric }

/-- PERC2g: End-to-end PERC1→PERC2 bridge — whenever Percolator simulation
    rejects a transfer (`applyPercolatorStep l op = none`), pre-flight signing
    unconditionally blocks the `ML-DSA-65` signature. -/
theorem failed_percolator_simulation_blocks_signature (l : DomainLedger)
    (op : ContractTransferOp) (a c r t b : Bool)
    (hFail : applyPercolatorStep l op = none) :
    preflightAndSignMlDsa65 (inspectSimulatedTransfer l op a c r t b) ≠ .approvedMlDsa65 := by
  apply hidden_manipulation_always_blocks_signature
  unfold inspectSimulatedTransfer hasAnyHiddenManipulation
  simp [hFail]

/-! ## PUB1 — App Store & Google Play Publishing Compliance Gate -/

/-- Six mandatory App Store & Google Play compliance gates for user-built
    declarative mobile apps. -/
structure StorePublishCheck where
  declarativeOnly252 : Bool
  zeroEgressPrivacyLabel : Bool
  permissionRationalesComplete : Bool
  wcagAnd5ViewportsPass : Bool
  android16KbElfAligned : Bool
  pqManifestSigned : Bool
  deriving DecidableEq, Repr

/-- Boolean publication gate requiring every single store compliance check. -/
def canPublishToStore (c : StorePublishCheck) : Bool :=
  c.declarativeOnly252 &&
  c.zeroEgressPrivacyLabel &&
  c.permissionRationalesComplete &&
  c.wcagAnd5ViewportsPass &&
  c.android16KbElfAligned &&
  c.pqManifestSigned

/-- Specific failing store-compliance blocker for actionable release diagnostics. -/
inductive PublishBlocker where
  | appStore252DeclarativeOnly
  | zeroEgressPrivacyLabel
  | permissionRationales
  | wcagAnd5Viewports
  | android16KbElfAlignment
  | pqManifestSignature
  deriving DecidableEq, Repr

def PublishBlocker.name : PublishBlocker → String
  | .appStore252DeclarativeOnly => "app_store_252_declarative_only"
  | .zeroEgressPrivacyLabel     => "zero_egress_privacy_label"
  | .permissionRationales       => "permission_rationales"
  | .wcagAnd5Viewports          => "wcag_and_5_viewports"
  | .android16KbElfAlignment    => "android_16kb_elf_alignment"
  | .pqManifestSignature        => "pq_manifest_signature"

inductive PublishGateOutcome where
  | readyForStoreSubmission
  | blockedCompliance (blocker : PublishBlocker)
  deriving DecidableEq, Repr

def PublishGateOutcome.name : PublishGateOutcome → String
  | .readyForStoreSubmission => "ready_for_store_submission"
  | .blockedCompliance b     => "blocked:" ++ b.name

def evaluateStorePublish (c : StorePublishCheck) : PublishGateOutcome :=
  if !c.declarativeOnly252 then .blockedCompliance .appStore252DeclarativeOnly
  else if !c.zeroEgressPrivacyLabel then .blockedCompliance .zeroEgressPrivacyLabel
  else if !c.permissionRationalesComplete then .blockedCompliance .permissionRationales
  else if !c.wcagAnd5ViewportsPass then .blockedCompliance .wcagAnd5Viewports
  else if !c.android16KbElfAligned then .blockedCompliance .android16KbElfAlignment
  else if !c.pqManifestSigned then .blockedCompliance .pqManifestSignature
  else .readyForStoreSubmission

/-- PUB1a: App Store & Google Play publishing succeeds if and only if ALL six
    mandatory compliance checks pass. -/
theorem publish_requires_every_store_check (c : StorePublishCheck) :
    canPublishToStore c = true ↔
      (c.declarativeOnly252 = true ∧
       c.zeroEgressPrivacyLabel = true ∧
       c.permissionRationalesComplete = true ∧
       c.wcagAnd5ViewportsPass = true ∧
       c.android16KbElfAligned = true ∧
       c.pqManifestSigned = true) := by
  cases c with
  | mk d z p w a s =>
    unfold canPublishToStore
    cases d <;> cases z <;> cases p <;> cases w <;> cases a <;> cases s <;> simp

/-- PUB1b: Failing any single store compliance check blocks publishing. -/
theorem missing_any_store_check_blocks_publish (c : StorePublishCheck) :
    (c.declarativeOnly252 = false ∨
     c.zeroEgressPrivacyLabel = false ∨
     c.permissionRationalesComplete = false ∨
     c.wcagAnd5ViewportsPass = false ∨
     c.android16KbElfAligned = false ∨
     c.pqManifestSigned = false) →
    canPublishToStore c = false := by
  cases c with
  | mk d z p w a s =>
    unfold canPublishToStore
    cases d <;> cases z <;> cases p <;> cases w <;> cases a <;> cases s <;> simp

/-- PUB1c: Diagnostic publish evaluator agrees exactly with `canPublishToStore`. -/
theorem evaluateStorePublish_ready_iff (c : StorePublishCheck) :
    evaluateStorePublish c = .readyForStoreSubmission ↔ canPublishToStore c = true := by
  cases c with
  | mk d z p w a s =>
    unfold evaluateStorePublish canPublishToStore
    cases d <;> cases z <;> cases p <;> cases w <;> cases a <;> cases s <;> simp

/-! ## `#eval` JSON Conformance Table Export (`pq_wallet_percolator_safety_table.json`) -/

def q (s : String) : String := "\"" ++ s ++ "\""
def row (cells : List String) : String := "[" ++ ",".intercalate (cells.map q) ++ "]"

-- Sample entropies and passphrases for PQW1 table rows
def sampleEntropyPrimary : PqEntropy :=
  { w0 := 0x0123456789ABCDEF
    w1 := 0xFEDCBA9876543210
    w2 := 0x1122334455667788
    w3 := 0x8877665544332211 }

def sampleEntropyZero : PqEntropy :=
  { w0 := 0, w1 := 0, w2 := 0, w3 := 0 }

def sampleEntropyMax : PqEntropy :=
  { w0 := limb64Bound - 1
    w1 := limb64Bound - 1
    w2 := limb64Bound - 1
    w3 := limb64Bound - 1 }

def emptyPassphrase : PassphraseTag := { label := "", salt := 0 }
def hardenedPassphrase : PassphraseTag := { label := "sovereign_vault_2026", salt := 9001 }

def corruptFirstWord (m : MnemonicPhrase) : MnemonicPhrase :=
  match m.words with
  | w :: ws => { m with words := ((w + 1) % wordRadix) :: ws }
  | []      => m

def corruptChecksumOnly (m : MnemonicPhrase) : MnemonicPhrase :=
  { m with checksum := (m.checksum + 1) % checksumBound }

def truncatePhrase (m : MnemonicPhrase) : MnemonicPhrase :=
  { m with words := m.words.drop 1 }

def injectOutOfRangeWord (m : MnemonicPhrase) : MnemonicPhrase :=
  match m.words with
  | _ :: ws => { m with words := 2048 :: ws }
  | []      => m

def pqMnemonicCases : List (String × MnemonicPhrase × PassphraseTag × Option PqEntropy) :=
  let mPrimary := encodeMnemonic sampleEntropyPrimary
  let mZero := encodeMnemonic sampleEntropyZero
  let mMax := encodeMnemonic sampleEntropyMax
  [ ("primary_seed_empty_passphrase", mPrimary, emptyPassphrase, some sampleEntropyPrimary)
  , ("primary_seed_hardened_passphrase", mPrimary, hardenedPassphrase, some sampleEntropyPrimary)
  , ("zero_entropy_boundary", mZero, emptyPassphrase, some sampleEntropyZero)
  , ("max_u64_limbs_boundary", mMax, hardenedPassphrase, some sampleEntropyMax)
  , ("paper_typo_word0_rejected", corruptFirstWord mPrimary, emptyPassphrase, none)
  , ("corrupted_checksum_rejected", corruptChecksumOnly mPrimary, emptyPassphrase, none)
  , ("truncated_23_words_rejected", truncatePhrase mPrimary, emptyPassphrase, none)
  , ("out_of_range_word_2048_rejected", injectOutOfRangeWord mPrimary, emptyPassphrase, none) ]

def pqMnemonicRows : List String :=
  pqMnemonicCases.map fun (cid, m, pp, expectedEnt) =>
    let chkOk := verifyChecksum m
    let decoded := decodeMnemonic m
    let restored := restoreFromWrittenWords m pp
    let matchesExpected := decide (decoded = expectedEnt)
    let walletOk :=
      match expectedEnt with
      | some e => decide (restored = some (derivePqWallet e pp))
      | none   => decide (restored = none)
    let domainSep :=
      match restored with
      | some k => toString (decide (k.mldsa65Pub ≠ k.mlkem768Pub ∧ k.mldsa65Pub ≠ k.primaryAddr ∧ k.mlkem768Pub ≠ k.primaryAddr))
      | none   => "na"
    row [ "pq_mnemonic_roundtrip"
        , cid
        , "words=" ++ toString m.words.length ++
          "|cs=" ++ toString m.checksum ++
          "|pp_salt=" ++ toString pp.salt
        , "checksum_ok=" ++ toString chkOk ++
          "|restored_some=" ++ toString restored.isSome ++
          "|decode_match=" ++ toString matchesExpected ++
          "|wallet_match=" ++ toString walletOk ++
          "|domain_sep=" ++ domainSep ]

def allBoundarySinks : List WalletBoundarySink :=
  [ .hsmSecureStorage
  , .paperOfflineDisplay
  , .appLog
  , .llmContext
  , .swzipExport
  , .cloudNetwork ]

def pqSinkRows : List String :=
  let sinkCheckRows := allBoundarySinks.map fun s =>
    let allowed := allowSeedOutput s
    let seedSome := (emitSeedToSink sampleEntropyPrimary s).isSome
    let mnemSome := (emitMnemonicToSink (encodeMnemonic sampleEntropyPrimary) s).isSome
    row [ "pq_seed_sink_isolation"
        , s.name
        , "sink=" ++ s.name
        , "allow_seed=" ++ toString allowed ++
          "|emit_seed=" ++ toString seedSome ++
          "|emit_mnemonic=" ++ toString mnemSome ]
  let activeVault : WalletVaultState :=
    { seed := some sampleEntropyPrimary
      mnemonic := some (encodeMnemonic sampleEntropyPrimary)
      activeKeys := some (derivePqWallet sampleEntropyPrimary hardenedPassphrase)
      ambientEgressBytes := 42
      burned := false }
  let burned := burnWallet activeVault
  let swzip := sanitizeForSwzipExport activeVault
  let burnRow :=
    row [ "pq_seed_sink_isolation"
        , "burn_wallet_and_swzip_sanitize"
        , "pre_seed=true|pre_mnemonic=true|pre_egress=42"
        , "burn_seed_none=" ++ toString burned.seed.isNone ++
          "|burn_mnem_none=" ++ toString burned.mnemonic.isNone ++
          "|burn_keys_none=" ++ toString burned.activeKeys.isNone ++
          "|burn_egress=" ++ toString burned.ambientEgressBytes ++
          "|swzip_seed_none=" ++ toString swzip.seed.isNone ++
          "|swzip_mnem_none=" ++ toString swzip.mnemonic.isNone ++
          "|swzip_egress=" ++ toString swzip.ambientEgressBytes ]
  sinkCheckRows ++ [burnRow]

-- Percolator ledger fixtures (PERC1)
def sampleLedger : DomainLedger :=
  { baseStock := 100000
    domainA := 50000
    domainB := 40000
    insurancePool := 10000 }

def opSameDomainSettle : ContractTransferOp :=
  { fromDomain := .domainA, toDomain := .domainA, amount := 10000, feeBps := 25,
    oracleStale := false, priceMoveBps := 120, maxPriceClampBps := 500,
    postMarginBps := 1200, maintMarginBps := 500, explicitCrossDomainAuth := false }

def opAuthorizedCrossDomain : ContractTransferOp :=
  { fromDomain := .domainA, toDomain := .baseStock, amount := 20000, feeBps := 50,
    oracleStale := false, priceMoveBps := 200, maxPriceClampBps := 500,
    postMarginBps := 900, maintMarginBps := 500, explicitCrossDomainAuth := true }

def opUnauthorizedDrain : ContractTransferOp :=
  { fromDomain := .domainB, toDomain := .domainA, amount := 15000, feeBps := 10,
    oracleStale := false, priceMoveBps := 50, maxPriceClampBps := 500,
    postMarginBps := 1500, maintMarginBps := 500, explicitCrossDomainAuth := false }

def opStaleOracle : ContractTransferOp :=
  { opAuthorizedCrossDomain with oracleStale := true }

def opClampedPriceBreach : ContractTransferOp :=
  { opAuthorizedCrossDomain with priceMoveBps := 650, maxPriceClampBps := 500 }

def opInsolventMargin : ContractTransferOp :=
  { opAuthorizedCrossDomain with postMarginBps := 450, maintMarginBps := 500 }

def opSourceOverdraw : ContractTransferOp :=
  { opAuthorizedCrossDomain with amount := 99999 }

def opExcessiveFee : ContractTransferOp :=
  { opAuthorizedCrossDomain with feeBps := 10001 }

def percolatorCases : List (String × ContractTransferOp) :=
  [ ("same_domain_a_fee_settlement", opSameDomainSettle)
  , ("authorized_cross_domain_a_to_base", opAuthorizedCrossDomain)
  , ("unauthorized_domain_b_drain_blocked", opUnauthorizedDrain)
  , ("stale_oracle_blocked", opStaleOracle)
  , ("price_clamp_breach_blocked", opClampedPriceBreach)
  , ("insolvent_margin_blocked", opInsolventMargin)
  , ("source_overdraw_blocked", opSourceOverdraw)
  , ("excessive_fee_bps_blocked", opExcessiveFee) ]

def percolatorRows : List String :=
  let stepRows := percolatorCases.map fun (cid, op) =>
    let (afterLedger, accepted) := applyPercolatorStepOrRollback sampleLedger op
    let conserved := decide (totalBalance afterLedger = totalBalance sampleLedger)
    let domainBUnchanged := decide (afterLedger.domainB = sampleLedger.domainB)
    let outcome :=
      if accepted then "committed"
      else if afterLedger == sampleLedger then "rolled_back_exact"
      else "rollback_mismatch"
    row [ "percolator_conservation"
        , cid
        , "from=" ++ op.fromDomain.name ++
          "|to=" ++ op.toDomain.name ++
          "|amt=" ++ toString op.amount ++
          "|fee_bps=" ++ toString op.feeBps
        , "accepted=" ++ toString accepted ++
          "|outcome=" ++ outcome ++
          "|conserved=" ++ toString conserved ++
          "|domain_b_isolated=" ++ toString domainBUnchanged ++
          "|total=" ++ toString (totalBalance afterLedger) ]
  let traceOps : List ContractTransferOp :=
    [ opSameDomainSettle, opUnauthorizedDrain, opAuthorizedCrossDomain,
      opStaleOracle, opInsolventMargin, opSourceOverdraw ]
  let traceFinal := applyPercolatorTrace sampleLedger traceOps
  let traceRow :=
    row [ "percolator_conservation"
        , "mixed_6op_trace_conservation"
        , "ops=6|start_total=" ++ toString (totalBalance sampleLedger)
        , "end_total=" ++ toString (totalBalance traceFinal) ++
          "|conserved=" ++ toString (decide (totalBalance traceFinal = totalBalance sampleLedger)) ++
          "|domain_b=" ++ toString traceFinal.domainB ++
          "|insurance=" ++ toString traceFinal.insurancePool ]
  stepRows ++ [traceRow]

-- Checked arithmetic rows (PERC3)
def checkedArithRows : List String :=
  [ row [ "checked_arithmetic"
        , "fee_25bps_on_10000"
        , "amt=10000|bps=25"
        , "fee=" ++ toString (checkedFeeAmount 10000 25) ++
          "|net=" ++ toString (checkedNetAmount 10000 25) ++
          "|le_principal=" ++ toString (decide (checkedFeeAmount 10000 25 ≤ 10000)) ]
  , row [ "checked_arithmetic"
        , "fee_10000bps_full_cap"
        , "amt=77777|bps=10000"
        , "fee=" ++ toString (checkedFeeAmount 77777 10000) ++
          "|net=" ++ toString (checkedNetAmount 77777 10000) ++
          "|le_principal=" ++ toString (decide (checkedFeeAmount 77777 10000 ≤ 77777)) ]
  , row [ "checked_arithmetic"
        , "margin_zero_notional_guarded"
        , "equity=5000|notional=0"
        , "margin_none=" ++ toString (checkedMarginBps 5000 0).isNone ++
          "|div_zero_none=" ++ toString (checkedDiv 5000 0).isNone ]
  , row [ "checked_arithmetic"
        , "margin_valid_and_u64_overflow"
        , "equity=1500|notional=10000"
        , "margin_bps=" ++ toString ((checkedMarginBps 1500 10000).getD 0) ++
          "|mul_overflow_none=" ++ toString (checkedMulU64 limb64Bound 2).isNone ] ]

-- Pre-flight hidden-manipulation blocker rows (PERC2)
def cleanTxBio : TxPreflightInspection :=
  { hiddenAuthorityTakeover := false
    approvalExceedsUserCap := false
    recipientMismatch := false
    conservationViolation := false
    toxicOracleOrMatcher := false
    marginInsolvency := false
    untrustedOriginTaint := false
    biometricConfirmed := true }

def preflightCases : List (String × TxPreflightInspection) :=
  [ ("clean_biometric_approved", cleanTxBio)
  , ("clean_without_biometric_awaits", { cleanTxBio with biometricConfirmed := false })
  , ("block_1_hidden_authority_takeover", { cleanTxBio with hiddenAuthorityTakeover := true })
  , ("block_2_approval_exceeds_user_cap", { cleanTxBio with approvalExceedsUserCap := true })
  , ("block_3_recipient_mismatch", { cleanTxBio with recipientMismatch := true })
  , ("block_4_conservation_violation", { cleanTxBio with conservationViolation := true })
  , ("block_5_toxic_oracle_or_matcher", { cleanTxBio with toxicOracleOrMatcher := true })
  , ("block_6_margin_insolvency", { cleanTxBio with marginInsolvency := true })
  , ("block_7_untrusted_origin_taint", { cleanTxBio with untrustedOriginTaint := true })
  , ("sim_bridge_unauthorized_drain_blocked",
      inspectSimulatedTransfer sampleLedger opUnauthorizedDrain false false false false true) ]

def preflightRows : List String :=
  preflightCases.map fun (cid, tx) =>
    let dec := preflightAndSignMlDsa65 tx
    let hasManip := hasAnyHiddenManipulation tx
    let approved := decide (dec = .approvedMlDsa65)
    row [ "preflight_mldsa65_guard"
        , cid
        , "has_manip=" ++ toString hasManip ++ "|bio=" ++ toString tx.biometricConfirmed
        , "decision=" ++ dec.name ++ "|approved=" ++ toString approved ]

-- App Store & Google Play publishing gate rows (PUB1)
def passingStoreCheck : StorePublishCheck :=
  { declarativeOnly252 := true
    zeroEgressPrivacyLabel := true
    permissionRationalesComplete := true
    wcagAnd5ViewportsPass := true
    android16KbElfAligned := true
    pqManifestSigned := true }

def storePublishCases : List (String × StorePublishCheck) :=
  [ ("all_6_store_checks_pass", passingStoreCheck)
  , ("fail_1_declarative_only_252", { passingStoreCheck with declarativeOnly252 := false })
  , ("fail_2_zero_egress_privacy_label", { passingStoreCheck with zeroEgressPrivacyLabel := false })
  , ("fail_3_permission_rationales", { passingStoreCheck with permissionRationalesComplete := false })
  , ("fail_4_wcag_and_5_viewports", { passingStoreCheck with wcagAnd5ViewportsPass := false })
  , ("fail_5_android_16kb_elf_aligned", { passingStoreCheck with android16KbElfAligned := false })
  , ("fail_6_pq_manifest_signed", { passingStoreCheck with pqManifestSigned := false }) ]

def storePublishRows : List String :=
  storePublishCases.map fun (cid, c) =>
    let canPub := canPublishToStore c
    let outcome := evaluateStorePublish c
    row [ "store_publish_gate"
        , cid
        , "d252=" ++ toString c.declarativeOnly252 ++
          "|priv=" ++ toString c.zeroEgressPrivacyLabel ++
          "|perm=" ++ toString c.permissionRationalesComplete ++
          "|wcag=" ++ toString c.wcagAnd5ViewportsPass ++
          "|elf16k=" ++ toString c.android16KbElfAligned ++
          "|pqsig=" ++ toString c.pqManifestSigned
        , "can_publish=" ++ toString canPub ++ "|outcome=" ++ outcome.name ]

def exportTable : String :=
  "[" ++
    ",".intercalate
      (pqMnemonicRows ++ pqSinkRows ++ percolatorRows ++
       checkedArithRows ++ preflightRows ++ storePublishRows) ++
  "]"

end PqWalletAndPercolatorSafety

#eval PqWalletAndPercolatorSafety.exportTable
