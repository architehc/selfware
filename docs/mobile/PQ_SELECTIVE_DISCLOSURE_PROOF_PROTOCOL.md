# Post-Quantum Selective-Disclosure Public Proof Protocol (`swpq-proof-v1`)

**Formal Kernel Model:** `formal/PqPublicProofSoundness.lean` (Model #29 / Mobile Model #18, `31` kernel-proved theorems, `0` proof escapes)  
**Conformance Table:** `formal/pq_public_proof_soundness_table.json` (`64` width-4 boundary rows)  
**Stdlib Reference Verifier & QR Estimator:** `scripts/pq_public_proof_inspector.py` (`100%` Python 3.9+ stdlib, `0 B` network egress)

---

## 1. Executive Summary & Design Goals

Selfware Sovereign Mobile users build verifiable on-device capabilities — including their **Singularity Rank** (`1..7`, Model #28 `SingularityProgressionBounds.lean`), **Compute Sovereignty Index** (`0..100`), zero-egress privacy posture, and verified local hardware benchmarks — without ever registering an account, uploading telemetry, or trusting a central Certificate Authority (CA).

The **`swpq-proof-v1` Post-Quantum Selective-Disclosure Public Proof Protocol** lets a user prove any chosen subset of verified device/sovereignty claims to a third party (peer device, offline QR scanner, air-gapped auditor, or local LAN verifier) while mathematically guaranteeing five properties:

1. **Zero Secret & Undisclosed-Claim Exposure (`PQP1`):** The wire envelope carries strictly public NIST FIPS 204 `ML-DSA-65` material (`1,952 B` public verifying key + `3,309 B` detached signature) and `0 B` of master root secret (`R_pq`), `ML-DSA-65` signing seed (`xi`), Bech32m `swpq1...` recovery phrase, or undisclosed sibling claim plaintext. Any envelope carrying secret material is rejected fail-closed.
2. **Difficult-Key Anti-Sybil Work, Exact FIPS-204 Sizes & Anti-Replay (`PQP2`):** Verification succeeds **if and only if** `pkBytes = 1952 ∧ sigBytes = 3309 ∧ difficultyRounds >= 3 ∧ memoryKiB >= 65536 ∧ challengeMatches = true ∧ notExpired = true ∧ mldsa65SigValid = true ∧ merklePathValid = true`.
3. **Domain-Separated Blinded Claim Merkle Tree (`PQP3`):** Every claim leaf is blinded with an independent `>= 256`-bit (`32 B`) CSPRNG salt and prefixed with `0x00` (`Leaf0x00`), while every internal Merkle node is prefixed with `0x01` (`Internal0x01`). `Leaf0x00 != Internal0x01` eliminates leaf/internal second-preimage confusion, and `< 256`-bit salts fail closed to defeat rainbow/dictionary attacks on low-entropy sibling claims (such as integer ranks or boolean flags).
4. **100% Offline Public Verifiability — `0 B` Network Egress (`PQP4`):** Third-party verification is completely self-contained and air-gapped (`verifierNetworkBytes = 0` unconditionally). No X.509 CA chain, OCSP responder, CRL endpoint, DNS lookup, or cloud directory is ever consulted.
5. **Honest Ground-Truth Claim Binding (`PQP5` — `AGENTS.md` Rule 3):** The local prover enforces `proverAllowsClaim claimedRank verifiedRank claimedCsi verifiedCsi = true ↔ claimedRank <= verifiedRank ∧ claimedCsi <= verifiedCsi`. Users may selectively disclose exact ground truth or conservative floor claims (e.g., proving `Rank >= 5` when verified at `Rank 7`), and the prover mathematically refuses to sign inflated rank or compute claims.

---

## 2. Cryptographic Parameters & Wire Constants

| Parameter | Wire Constant | Value | Purpose & Formal Anchor |
| :--- | :--- | :--- | :--- |
| Protocol Tag | `PROTOCOL_VERSION_TAG` | `"swpq-proof-v1"` | Canonical envelope version (`PQP1`) |
| PQ Signature Scheme | `sig_algorithm` | `"ML-DSA-65"` (NIST FIPS 204) | Module-Lattice Digital Signature Standard (`pq_identity.rs`) |
| Verifying Key Size | `ML_DSA_65_PK_BYTES` | `1,952 B` (`3,904` hex chars) | Exact FIPS 204 `ML-DSA-65` public key size (`PQP1`, `PQP2`) |
| Signature Size | `ML_DSA_65_SIG_BYTES` | `3,309 B` (`6,618` hex chars) | Exact FIPS 204 `ML-DSA-65` detached signature size (`PQP1`, `PQP2`) |
| DID Binding | `did_swpq1` | `did:swpq1:<first-32-hex-of-sha256(pk)>` | Self-authenticating PQ decentralized identifier (`PQP2`) |
| Difficult-Key Rounds | `MIN_REQUIRED_ROUNDS` | `>= 3` rounds | Anti-Sybil identity minting time-cost floor (`PQP2`) |
| Difficult-Key Arena | `MIN_REQUIRED_KIB` | `>= 65,536 KiB` (`64 MiB`) | Memory-hard ASIC/bot resistance floor (`PQP2`) |
| Challenge TTL Cap | `MAX_PROOF_TTL_SEC` | `<= 300 s` (default `120 s`) | Bounded anti-replay freshness window (`PQP2`) |
| Leaf Domain Prefix | `NodeTag.Leaf0x00` | `0x00` + `"swpq-leaf-v1:"` | Leaf hash domain separation (`PQP3`) |
| Padding Leaf Prefix | `PAD_DOMAIN_LABEL` | `0x00` + `"swpq-pad-v1:"` | Power-of-two blinded padding leaves (`PQP3`) |
| Internal Node Prefix | `NodeTag.Internal0x01` | `0x01` | Internal node hash domain separation (`PQP3`) |
| Per-Leaf Salt Floor | `MIN_LEAF_SALT_BITS` | `>= 256 bits` (`32 B` CSPRNG) | Information-theoretic hiding against dictionary guesses (`PQP3`) |
| Max Merkle Depth | `MAX_MERKLE_DEPTH` | `<= 16` levels (`<= 65,536` claims) | Verifier DoS bound (`PQP3`) |
| Verifier Egress | `verifier_network_bytes` | `0 B` | Air-gapped third-party verification (`PQP4`) |

---

## 3. Domain-Separated Blinded Claim Merkle Construction (`PQP3`)

Given an ordered dictionary of locally verified claims $\{(k_0, v_0), \dots, (k_{n-1}, v_{n-1})\}$ sorted lexicographically by ASCII claim identifier $k_i$:

1. **Per-Leaf `256`-Bit Blinding:** For each claim $i$, sample an independent `32 B` (`256`-bit) CSPRNG salt $s_i \leftarrow \{0,1\}^{256}$ and compute:
   $$L_i = \text{SHA-256}\!\left(\texttt{0x00} \parallel \texttt{"swpq-leaf-v1:"} \parallel s_i \parallel \texttt{":"} \parallel \text{UTF8}(k_i) \parallel \texttt{"="} \parallel \text{CanonicalJSON}(v_i)\right)$$
2. **Power-of-Two Blinded Padding:** Let $M = 2^d$ be the smallest power of two $\ge \max(1, n)$ with $d \le 16$. Any padding slots $j \in [n, M)$ receive blinded `0x00` padding leaves derived from a random `32 B` tree blinding seed so sibling hashes reveal zero information about undisclosed claim values or exact non-power-of-two claim counts.
3. **Internal Node Hashing (`0x01`):** Every parent node at level $\ell$ is computed strictly with the `0x01` prefix:
   $$H_{\text{parent}} = \text{SHA-256}\!\left(\texttt{0x01} \parallel H_{\text{left}} \parallel H_{\text{right}}\right)$$
   Because every leaf preimage begins with `0x00` (`72+` bytes) and every internal preimage begins with `0x01` (`65` bytes exact), a valid `64 B` internal concatenation `H_left || H_right` can **never** collide with a leaf preimage (`pqp3_leaf_ne_internal_tag`, `pqp3_domain_separated_digests_never_collide`).


---

## 4. Canonical Signing Transcript & `swpq-proof-v1` Envelope Schema

Rather than signing each disclosed claim separately (which would require $k \times 3,309\text{ B}$ post-quantum signatures), the prover signs **one** `3,309 B` NIST FIPS 204 `ML-DSA-65` signature over the canonical root transcript binding the Merkle root, DID, difficult-key commitment, and verifier challenge:

$$\text{TranscriptDigest} = \text{SHA-256}\!\left(\texttt{"selfware:swpq-proof-v1:mldsa65-root"} \parallel \texttt{0x00} \parallel \text{CanonicalJSON}(\mathcal{T})\right)$$

where $\mathcal{T}$ binds:
- `protocol`: `"swpq-proof-v1"`
- `did_swpq1`: `"did:swpq1:<32-hex-pk-fingerprint>"`
- `mldsa65_pk_sha256`: `"<64-hex-sha256-of-1952B-pk>"`
- `merkle_root_sha256`: `"<64-hex-merkle-root>"`
- `total_claim_count`: integer total claim count committed into the tree
- `difficulty`: `{algorithm, rounds, memory_kib, salt_hex, work_commitment_sha256}`
- `challenge`: `{nonce, issued_at_sec, ttl_sec, audience}`

### Wire Envelope Structure

```json
{
  "protocol": "swpq-proof-v1",
  "sig_algorithm": "ML-DSA-65",
  "fips_standard": "FIPS-204",
  "did_swpq1": "did:swpq1:53f81e6c4e893d39315d38610679e69e",
  "mldsa65_public_key_hex": "<3904 lowercase hex chars = 1952 B>",
  "mldsa65_pk_bytes": 1952,
  "mldsa65_pk_sha256": "<64-hex>",
  "merkle_root_sha256": "<64-hex>",
  "merkle_tree_depth": 3,
  "total_claim_count": 6,
  "disclosed_claim_count": 2,
  "disclosed_claims": [
    {
      "claim_id": "singularity_rank",
      "claim_value": 5,
      "leaf_index": 5,
      "leaf_tag": "leaf_0x00",
      "salt_hex": "<64+ lowercase hex chars >= 256 bits>",
      "leaf_sha256": "<64-hex>",
      "audit_path": [
        {
          "internal_tag": "internal_0x01",
          "sibling_side": "left",
          "sibling_sha256": "<64-hex>"
        }
      ]
    }
  ],
  "difficulty": {
    "algorithm": "argon2id-v13-bound-pbkdf2-sha256",
    "rounds": 3,
    "memory_kib": 65536,
    "salt_hex": "<32-hex>",
    "work_commitment_sha256": "<64-hex>"
  },
  "challenge": {
    "nonce": "swpq-challenge-2026-offline-0001",
    "issued_at_sec": 1765000000,
    "ttl_sec": 120,
    "audience": "offline-public-verifier"
  },
  "signing_transcript_sha256": "<64-hex>",
  "mldsa65_signature_hex": "<6618 lowercase hex chars = 3309 B>",
  "mldsa65_sig_bytes": 3309,
  "verifier_network_bytes": 0
}
```

---

## 5. Honest Verification `trust_state` Taxonomy (`AGENTS.md` Rule 3)

In strict compliance with `AGENTS.md` Rule 3 (*Honest status over optimistic success*), `scripts/pq_public_proof_inspector.py` never renders an unqualified green badge for cryptographic checks that were not actually executed:

| `trust_state` | Meaning & Exact Verified Scope |
| :--- | :--- |
| `fips204_mldsa65_and_merkle` | Full NIST FIPS 204 `ML-DSA-65` lattice signature verified via plugged FIPS-204 kernel verifier + `PQP1`–`PQP5` Merkle/difficulty/anti-replay/zero-egress/honesty checks passed. |
| `stdlib_fixture_sig_and_merkle` | Deterministic `3,309 B` stdlib self-test fixture signature commitment + all `PQP1`–`PQP5` checks verified in bare `--without-pip` Python stdlib. |
| `structural_transcript_and_merkle_only` | Exact `1,952 B` / `3,309 B` FIPS-204 sizes, DID/PK SHA-256 binding, canonical transcript digest, `0x00`/`0x01` `256`-bit salted Merkle inclusion, difficulty, anti-replay, `0 B` egress, and claim honesty verified in pure stdlib (awaiting Rust `ml-dsa` lattice NTT verification). |
| `rejected_fail_closed` | Rejected fail-closed due to one or more `PQP1`–`PQP5` invariant violations (`valid = false`). |

---

## 6. Compact Binary Packing & Animated QR Transport (`swpq-qr-v1`)

Because a single NIST FIPS 204 `ML-DSA-65` public key (`1,952 B`) + signature (`3,309 B`) totals `5,261 B` of high-entropy lattice bytes — exceeding the `2,331 B` capacity of a single QR Version 40-M symbol — air-gapped optical verification uses compact binary packing (`SWP1` binary header + raw `1,952 B` PK + raw `3,309 B` Sig + `32 B` Merkle root + canonical metadata) compressed with `zlib` level-9 and encoded in RFC 9285 **Base45** across animated `swpq-qr-v1:<idx>/<total>:<crc32>:<payload>` frames:

- Typical 2-of-6 selective-disclosure envelope: `~7.05 KiB` compact binary $\rightarrow$ `~6.46 KiB` zlib $\rightarrow$ **`9` QR frames** at `1,200` Base45 chars/frame (`~1.5 s` camera scan at `6 fps`, `0 B` radio/network egress).
- Direct local file / AirDrop / NFC-handover / paired-LAN `.swproof` transfer transmits the single compact envelope directly in one `~6.5 KiB` payload.

---

## 7. Formal Verification & CLI Usage

| Pillar | Headline Lean 4 Theorem (`formal/PqPublicProofSoundness.lean`) | Boundary Rows |
| :--- | :--- | :---: |
| `PQP1` | `pqp1_accept_envelope_iff`, `pqp1_accepted_envelope_zero_secret_and_undisclosed_exposure`, `pqp1_any_secret_or_undisclosed_leak_rejected` | `13` |
| `PQP2` | `pqp2_verify_public_pq_proof_iff`, `pqp2_wrong_fips204_key_or_sig_size_rejected`, `pqp2_weak_difficulty_work_rejected` | `15` |
| `PQP3` | `pqp3_leaf_ne_internal_tag`, `pqp3_domain_separated_digests_never_collide`, `pqp3_verify_blinded_merkle_leaf_iff`, `pqp3_unblinded_low_salt_rejected_fail_closed` | `12` |
| `PQP4` | `pqp4_offline_verifier_allowed_iff`, `pqp4_verifier_network_bytes_always_zero`, `pqp4_ca_ocsp_or_cloud_always_blocked` | `12` |
| `PQP5` | `pqp5_prover_allows_claim_iff`, `pqp5_inflated_rank_refused`, `pqp5_inflated_csi_refused` | `12` |
| Unified | `pqp_unified_soundness_implies_all_five_pillars`, `pqp_unified_any_pillar_violation_fails_closed` | `64` total |

```bash
# 1. Kernel-check all 31 theorems in Lean 4 (0 proof escapes)
PATH="$HOME/.elan/bin:$PATH" lean formal/PqPublicProofSoundness.lean

# 2. Run offline stdlib self-test & QR chunk estimator
python3 scripts/pq_public_proof_inspector.py --self-test --json

# 3. Run full unit + Lean conformance test suite in a bare --without-pip venv
python3 -m unittest scripts/tests/test_pq_public_proof_inspector.py -v
```
