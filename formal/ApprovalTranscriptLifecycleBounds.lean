/-
  selfware remote-approval canonical transcript + lifecycle — formal model.
  Core Lean 4 only (no Mathlib). Check with `lean ApprovalTranscriptLifecycleBounds.lean`.

  Models the shared Desktop/Rust/Swift/Kotlin v2 approval protocol
  (`src/evolve/server/device_mesh.rs`, `crates/selfware-mobile/src/ed25519_mesh.rs`):

  * Canonical card transcript binds 12 fields in a fixed order:
    hub id, approval id, tool name, risk label, summary digest, preview digest,
    payload digest, challenge nonce, TOCTOU mode, creation time, expiry time,
    and preview_sandbox isolation flag.
  * Canonical `/decide` ack transcript binds 8 fields: hub id, approval id,
    device id, canonical decision, payload digest, challenge nonce, server commit
    timestamp, and preview_sandbox isolation flag.
  * The TOCTOU companion transcript binds mode, all five verification booleans,
    and preview_sandbox so a signer or MITM cannot strip or flip sandbox status
    or claim a different verification scope after signing.
  * The approval evaluator transitions Pending input to ApprovedOnce/Denied or a
    typed fail-closed rejection. Approval-once requires a valid signature,
    unexpired card, non-sandbox card, enrolled hardware attestation, verified
    biometric assertion, and verified TOCTOU revalidation. A consumed approval
    can never become approved again.

  What is proved:
  * A1 card transcript binds all 12 security fields (incl. preview_sandbox) and
    is injective on field tuples (abstracting each encoded field as a Nat;
    field-count = 12, no duplicate tags);
  * A2 ack transcript binds all 8 fields (incl. preview_sandbox) and is injective;
  * A3 TOCTOU transcript binds mode, all five verification booleans, and
    preview_sandbox (7 companion fields);
  * A4 ApprovedOnce implies every required binding/attestation predicate;
  * A5 expired and preview-sandbox cards are never approved;
  * A6 deny decisions are never approved (and still require signature/expiry);
  * A7 consuming ApprovedOnce yields Consumed, which is terminal/non-approving.

  `exportTable` emits field-binding rows, transcript prefix constants, and all
  128 evaluator combinations (158 rows total); `formal/approval_transcript_lifecycle_table.json`
  is that export.
-/

namespace ApprovalTranscriptLifecycle

def boolToken (b : Bool) : Nat := if b then 1 else 0

theorem boolToken_injective (a b : Bool) (h : boolToken a = boolToken b) : a = b := by
  cases a <;> cases b <;> simp_all [boolToken]

/-! ## Canonical approval-card transcript fields -/

inductive CardField where
  | hubId
  | approvalId
  | toolName
  | riskLabel
  | summarySha
  | previewSha
  | payloadDigest
  | nonce
  | toctouMode
  | createdAtMs
  | expiresAtMs
  | previewSandbox
  deriving DecidableEq, Repr

def CardField.name : CardField → String
  | .hubId => "hub_id"
  | .approvalId => "approval_id"
  | .toolName => "tool_name"
  | .riskLabel => "risk_label"
  | .summarySha => "summary_sha"
  | .previewSha => "preview_sha"
  | .payloadDigest => "payload_digest"
  | .nonce => "challenge_nonce"
  | .toctouMode => "toctou_mode"
  | .createdAtMs => "created_at_ms"
  | .expiresAtMs => "expires_at_ms"
  | .previewSandbox => "preview_sandbox"

def allCardFields : List CardField :=
  [.hubId, .approvalId, .toolName, .riskLabel, .summarySha, .previewSha,
   .payloadDigest, .nonce, .toctouMode, .createdAtMs, .expiresAtMs, .previewSandbox]

theorem card_field_count : allCardFields.length = 12 := by decide

theorem card_fields_nodup : allCardFields.Nodup := by decide

theorem card_binds_hub_id : CardField.hubId ∈ allCardFields := by decide
theorem card_binds_approval_id : CardField.approvalId ∈ allCardFields := by decide
theorem card_binds_risk_and_preview :
    CardField.riskLabel ∈ allCardFields ∧ CardField.summarySha ∈ allCardFields ∧
      CardField.previewSha ∈ allCardFields := by decide
theorem card_binds_payload_nonce_and_expiry :
    CardField.payloadDigest ∈ allCardFields ∧ CardField.nonce ∈ allCardFields ∧
      CardField.toctouMode ∈ allCardFields ∧ CardField.expiresAtMs ∈ allCardFields := by decide
theorem card_binds_preview_sandbox : CardField.previewSandbox ∈ allCardFields := by decide

/-- Abstract card fields (each encoded field is represented by a Nat token; the real
    formatter serialises the canonical string). -/
structure CardInput where
  hubId : Nat
  approvalId : Nat
  toolName : Nat
  riskLabel : Nat
  summarySha : Nat
  previewSha : Nat
  payloadDigest : Nat
  nonce : Nat
  toctouMode : Nat
  createdAtMs : Nat
  expiresAtMs : Nat
  previewSandbox : Bool
  deriving DecidableEq, Repr

def cardTokens (c : CardInput) : List (CardField × Nat) :=
  [ (CardField.hubId, c.hubId),
    (CardField.approvalId, c.approvalId),
    (CardField.toolName, c.toolName),
    (CardField.riskLabel, c.riskLabel),
    (CardField.summarySha, c.summarySha),
    (CardField.previewSha, c.previewSha),
    (CardField.payloadDigest, c.payloadDigest),
    (CardField.nonce, c.nonce),
    (CardField.toctouMode, c.toctouMode),
    (CardField.createdAtMs, c.createdAtMs),
    (CardField.expiresAtMs, c.expiresAtMs),
    (CardField.previewSandbox, boolToken c.previewSandbox) ]

theorem card_tokens_length (c : CardInput) : (cardTokens c).length = 12 := by
  simp [cardTokens]

theorem card_tokens_injective (a b : CardInput)
    (h : cardTokens a = cardTokens b) : a = b := by
  cases a; cases b
  simp [cardTokens] at h
  rcases h with ⟨h1, h2, h3, h4, h5, h6, h7, h8, h9, h10, h11, h12⟩
  have hb12 := boolToken_injective _ _ h12
  simp only [h1, h2, h3, h4, h5, h6, h7, h8, h9, h10, h11, hb12]

/-! ## Canonical `/decide` acknowledgment transcript fields -/

inductive AckField where
  | hubId
  | approvalId
  | deviceId
  | decision
  | payloadDigest
  | nonce
  | serverCommitTimestampMs
  | previewSandbox
  deriving DecidableEq, Repr

def AckField.name : AckField → String
  | .hubId => "hub_id"
  | .approvalId => "approval_id"
  | .deviceId => "device_id"
  | .decision => "decision"
  | .payloadDigest => "payload_digest"
  | .nonce => "challenge_nonce"
  | .serverCommitTimestampMs => "server_commit_timestamp_ms"
  | .previewSandbox => "preview_sandbox"

def allAckFields : List AckField :=
  [.hubId, .approvalId, .deviceId, .decision, .payloadDigest, .nonce,
   .serverCommitTimestampMs, .previewSandbox]

theorem ack_field_count : allAckFields.length = 8 := by decide

theorem ack_fields_nodup : allAckFields.Nodup := by decide

theorem ack_binds_all_security_fields :
    AckField.hubId ∈ allAckFields ∧ AckField.approvalId ∈ allAckFields ∧
      AckField.deviceId ∈ allAckFields ∧ AckField.decision ∈ allAckFields ∧
      AckField.payloadDigest ∈ allAckFields ∧ AckField.nonce ∈ allAckFields ∧
      AckField.serverCommitTimestampMs ∈ allAckFields ∧
      AckField.previewSandbox ∈ allAckFields := by decide

theorem ack_binds_preview_sandbox : AckField.previewSandbox ∈ allAckFields := by decide

structure AckInput where
  hubId : Nat
  approvalId : Nat
  deviceId : Nat
  decision : Nat
  payloadDigest : Nat
  nonce : Nat
  serverCommitTimestampMs : Nat
  previewSandbox : Bool
  deriving DecidableEq, Repr

def ackTokens (a : AckInput) : List (AckField × Nat) :=
  [ (AckField.hubId, a.hubId),
    (AckField.approvalId, a.approvalId),
    (AckField.deviceId, a.deviceId),
    (AckField.decision, a.decision),
    (AckField.payloadDigest, a.payloadDigest),
    (AckField.nonce, a.nonce),
    (AckField.serverCommitTimestampMs, a.serverCommitTimestampMs),
    (AckField.previewSandbox, boolToken a.previewSandbox) ]

theorem ack_tokens_length (a : AckInput) : (ackTokens a).length = 8 := by
  simp [ackTokens]

theorem ack_tokens_injective (a b : AckInput)
    (h : ackTokens a = ackTokens b) : a = b := by
  cases a; cases b
  simp [ackTokens] at h
  rcases h with ⟨h1, h2, h3, h4, h5, h6, h7, h8⟩
  have hb8 := boolToken_injective _ _ h8
  simp only [h1, h2, h3, h4, h5, h6, h7, hb8]

/-! ## TOCTOU companion transcript binding -/

inductive ToctouField where
  | mode
  | toctouVerified
  | workspaceToctouVerified
  | closureToctouVerified
  | biometricVerified
  | hardwareAttestationVerified
  | previewSandbox
  deriving DecidableEq, Repr

def ToctouField.name : ToctouField → String
  | .mode => "toctou_mode"
  | .toctouVerified => "toctou_verified"
  | .workspaceToctouVerified => "workspace_toctou_verified"
  | .closureToctouVerified => "closure_toctou_verified"
  | .biometricVerified => "biometric_verified"
  | .hardwareAttestationVerified => "hardware_attestation_verified"
  | .previewSandbox => "preview_sandbox"

def allToctouFields : List ToctouField :=
  [.mode, .toctouVerified, .workspaceToctouVerified, .closureToctouVerified,
   .biometricVerified, .hardwareAttestationVerified, .previewSandbox]

theorem toctou_field_count : allToctouFields.length = 7 := by decide

theorem toctou_fields_nodup : allToctouFields.Nodup := by decide

theorem toctou_binds_preview_sandbox : ToctouField.previewSandbox ∈ allToctouFields := by decide

structure ToctouInput where
  mode : Nat
  toctouVerified : Bool
  workspaceToctouVerified : Bool
  closureToctouVerified : Bool
  biometricVerified : Bool
  hardwareAttestationVerified : Bool
  previewSandbox : Bool
  deriving DecidableEq, Repr

def toctouTokens (t : ToctouInput) : List (ToctouField × Nat) :=
  [ (ToctouField.mode, t.mode),
    (ToctouField.toctouVerified, boolToken t.toctouVerified),
    (ToctouField.workspaceToctouVerified, boolToken t.workspaceToctouVerified),
    (ToctouField.closureToctouVerified, boolToken t.closureToctouVerified),
    (ToctouField.biometricVerified, boolToken t.biometricVerified),
    (ToctouField.hardwareAttestationVerified, boolToken t.hardwareAttestationVerified),
    (ToctouField.previewSandbox, boolToken t.previewSandbox) ]

theorem toctou_tokens_length (t : ToctouInput) : (toctouTokens t).length = 7 := by
  simp [toctouTokens]

theorem toctou_tokens_injective (a b : ToctouInput)
    (h : toctouTokens a = toctouTokens b) : a = b := by
  cases a; cases b
  simp [toctouTokens] at h
  rcases h with ⟨h1, h2, h3, h4, h5, h6, h7⟩
  have hb2 := boolToken_injective _ _ h2
  have hb3 := boolToken_injective _ _ h3
  have hb4 := boolToken_injective _ _ h4
  have hb5 := boolToken_injective _ _ h5
  have hb6 := boolToken_injective _ _ h6
  have hb7 := boolToken_injective _ _ h7
  simp only [h1, hb2, hb3, hb4, hb5, hb6, hb7]

theorem toctou_flags_bound (a b : ToctouInput)
    (h : toctouTokens a = toctouTokens b) :
    a.mode = b.mode ∧ a.toctouVerified = b.toctouVerified ∧
      a.workspaceToctouVerified = b.workspaceToctouVerified ∧
      a.closureToctouVerified = b.closureToctouVerified ∧
      a.biometricVerified = b.biometricVerified ∧
      a.hardwareAttestationVerified = b.hardwareAttestationVerified ∧
      a.previewSandbox = b.previewSandbox := by
  have hab := toctou_tokens_injective a b h
  subst hab
  exact ⟨rfl, rfl, rfl, rfl, rfl, rfl, rfl⟩

/-! ## Approval lifecycle evaluator -/

inductive DecisionKind where
  | once
  | deny
  deriving DecidableEq, Repr

def DecisionKind.name : DecisionKind → String
  | .once => "once"
  | .deny => "deny"

inductive Outcome where
  | rejectedSignature
  | expired
  | rejectedSandbox
  | denied
  | rejectedAttestation
  | rejectedBiometric
  | rejectedToctou
  | approvedOnce
  | consumed
  deriving DecidableEq, Repr

def Outcome.name : Outcome → String
  | .rejectedSignature => "rejected_signature"
  | .expired => "expired"
  | .rejectedSandbox => "rejected_sandbox"
  | .denied => "denied"
  | .rejectedAttestation => "rejected_attestation"
  | .rejectedBiometric => "rejected_biometric"
  | .rejectedToctou => "rejected_toctou"
  | .approvedOnce => "approved_once"
  | .consumed => "consumed"

structure ApprovalEvidence where
  signatureValid : Bool
  notExpired : Bool
  previewSandbox : Bool
  hardwareAttested : Bool
  biometricValid : Bool
  toctouValid : Bool
  decision : DecisionKind
  deriving DecidableEq, Repr

def evaluate (e : ApprovalEvidence) : Outcome :=
  if !e.signatureValid then .rejectedSignature
  else if !e.notExpired then .expired
  else if e.previewSandbox then .rejectedSandbox
  else match e.decision with
    | .deny => .denied
    | .once =>
        if !e.hardwareAttested then .rejectedAttestation
        else if !e.biometricValid then .rejectedBiometric
        else if !e.toctouValid then .rejectedToctou
        else .approvedOnce

/-- Consume an approved-once decision once executed; all other outcomes are unchanged. -/
def consume (o : Outcome) : Outcome :=
  match o with
  | .approvedOnce => .consumed
  | other => other

theorem approved_once_requires_all_bindings (e : ApprovalEvidence)
    (h : evaluate e = .approvedOnce) :
    e.signatureValid = true ∧ e.notExpired = true ∧
      e.previewSandbox = false ∧ e.hardwareAttested = true ∧
      e.biometricValid = true ∧ e.toctouValid = true ∧
      e.decision = .once := by
  rcases e with ⟨sig, unexpired, sandbox, hw, bio, toctou, decision⟩
  cases sig <;> cases unexpired <;> cases sandbox <;> cases hw <;>
    cases bio <;> cases toctou <;> cases decision <;> simp_all [evaluate]

theorem approval_requires_valid_signature (e : ApprovalEvidence)
    (h : e.signatureValid = false) :
    evaluate e = .rejectedSignature := by
  simp [evaluate, h]

theorem expired_card_never_approved (e : ApprovalEvidence)
    (h : e.notExpired = false) :
    evaluate e ≠ .approvedOnce ∧ evaluate e ≠ .consumed := by
  rcases e with ⟨sig, unexpired, sandbox, hw, bio, toctou, decision⟩
  cases sig <;> cases sandbox <;> cases decision <;> simp_all [evaluate]

theorem sandbox_card_never_approved (e : ApprovalEvidence)
    (h : e.previewSandbox = true) :
    evaluate e ≠ .approvedOnce ∧ evaluate e ≠ .consumed := by
  rcases e with ⟨sig, unexpired, sandbox, hw, bio, toctou, decision⟩
  cases sig <;> cases unexpired <;> cases decision <;> simp_all [evaluate]

theorem deny_decision_never_approved (e : ApprovalEvidence)
    (h : e.decision = .deny) :
    evaluate e ≠ .approvedOnce ∧ evaluate e ≠ .consumed := by
  rcases e with ⟨sig, unexpired, sandbox, hw, bio, toctou, decision⟩
  cases sig <;> cases unexpired <;> cases sandbox <;> simp_all [evaluate]

theorem approved_once_consumes_to_terminal (e : ApprovalEvidence)
    (h : evaluate e = .approvedOnce) :
    consume (evaluate e) = .consumed ∧ consume .consumed = .consumed := by
  simp [h, consume]

/-! ## Exports -/

def boolName (b : Bool) : String := if b then "true" else "false"

def bindingRowsFor (domain : String) (names : List String) : List String :=
  names.map (fun n => s!"[\"{domain}\",\"{n}\",\"bound\"]")

def cardFieldNames : List String := allCardFields.map CardField.name
def ackFieldNames : List String := allAckFields.map AckField.name
def toctouFieldNames : List String := allToctouFields.map ToctouField.name

def prefixRows : List String :=
  [ "[\"prefix\",\"card\",\"selfware-mesh-approval-card:v2\"]",
    "[\"prefix\",\"ack\",\"selfware-mesh-approval-decide-ack:v2\"]",
    "[\"prefix\",\"toctou\",\"selfware-mesh-approval-decide-ack-toctou:v2\"]" ]

def allBools : List Bool := [true, false]
def allDecisions : List DecisionKind := [.once, .deny]

def evidenceSpec (e : ApprovalEvidence) : String :=
  s!"sig={boolName e.signatureValid};not_expired={boolName e.notExpired};sandbox={boolName e.previewSandbox};hardware={boolName e.hardwareAttested};biometric={boolName e.biometricValid};toctou={boolName e.toctouValid};decision={e.decision.name}"

def lifecycleRow (e : ApprovalEvidence) : String :=
  s!"[\"lifecycle\",\"{evidenceSpec e}\",\"{(evaluate e).name}\"]"

def lifecycleRows : List String :=
  allBools.foldr (fun sig acc1 =>
    allBools.foldr (fun unexpired acc2 =>
      allBools.foldr (fun sandbox acc3 =>
        allBools.foldr (fun hw acc4 =>
          allBools.foldr (fun bio acc5 =>
            allBools.foldr (fun toctou acc6 =>
              allDecisions.foldr (fun decision acc7 =>
                let e : ApprovalEvidence := {
                  signatureValid := sig
                  notExpired := unexpired
                  previewSandbox := sandbox
                  hardwareAttested := hw
                  biometricValid := bio
                  toctouValid := toctou
                  decision := decision }
                lifecycleRow e :: acc7) acc6) acc5) acc4) acc3) acc2) acc1) []

def exportTable : String :=
  let rows := bindingRowsFor "card_field" cardFieldNames
    ++ bindingRowsFor "ack_field" ackFieldNames
    ++ bindingRowsFor "toctou_field" toctouFieldNames
    ++ prefixRows
    ++ lifecycleRows
  "[" ++ ",".intercalate rows ++ "]"

end ApprovalTranscriptLifecycle

#eval ApprovalTranscriptLifecycle.exportTable
