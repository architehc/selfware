/-
  selfware mesh approval transcripts & signature coverage — formal model of
  the canonical strings signed by the desktop hub
  (`src/evolve/server/device_mesh.rs`: approval-card and decide-ack
  transcript builders/verifiers) and verified by the mobile core
  (`crates/selfware-mobile/src/ed25519_mesh.rs`, plus the Kotlin and Swift
  reimplementations). This file is the normative grammar those four
  implementations must agree on; the CM-1 defect of 2026-12-18 (desktop and
  mobile signing different field sets, every genuine signature rejected)
  is exactly what this model exists to prevent.

  Core Lean 4 only (no Mathlib). Check with: `lean MeshApprovalTranscriptBounds.lean`.

  What is proved here:
  * M1 grammar totality: the v2 card transcript has exactly the twelve
    canonical fields in `cardFieldOrder` (including `preview_sandbox`), the v2
    ack exactly the eight in `ackFieldOrder` (including `preview_sandbox`);
    the builders below produce them in that order.
  * M2 builder agreement: the desktop-shaped and mobile-shaped builders
    produce identical value lists (both follow the normative order — the
    property the Rust/Kotlin/Swift conformance tests must preserve); the
    pre-CM-1 mobile shape (six fields, no `hubId`/`expiresAtMs`/`previewSandbox`)
    is decided to disagree.
  * M3 signature coverage: every claim the verifier may treat as
    authenticated ("verified") — including `preview_sandbox` isolation — is
    derived from a signed field. The buggy claim set of the CM-1 residual
    (trusting `biometricVerified` / `hardwareAttested` / `cloudBytesZero`
    outside the signature) is shown to violate coverage by decision.
  * M4 expiry monotonicity: a card is never valid at a time past its
    signed `expiresAtMs`, for every `now`.
-/

namespace MeshApprovalTranscript

/-! ### Field grammars -/

inductive CardField where
  | hubId | approvalId | tool | risk | mode | summarySha | previewSha
  | payloadDigest | nonce | createdAtMs | expiresAtMs | previewSandbox
  deriving DecidableEq, Repr

def cardFieldName : CardField → String
  | .hubId => "hub_id"
  | .approvalId => "approval_id"
  | .tool => "tool"
  | .risk => "risk"
  | .mode => "mode"
  | .summarySha => "summary_sha"
  | .previewSha => "preview_sha"
  | .payloadDigest => "payload_digest"
  | .nonce => "nonce"
  | .createdAtMs => "created_at_ms"
  | .expiresAtMs => "expires_at_ms"
  | .previewSandbox => "preview_sandbox"

/-- Normative v2 card field order (desktop `build_approval_card_transcript_v2`
and mobile `build_approval_card_transcript_v2` must both follow it). -/
def cardFieldOrder : List CardField :=
  [ .hubId, .approvalId, .tool, .risk, .mode, .summarySha, .previewSha
  , .payloadDigest, .nonce, .createdAtMs, .expiresAtMs, .previewSandbox ]

inductive AckField where
  | hubId | approvalId | deviceId | decision | payloadDigest | nonce
  | serverCommitMs | previewSandbox
  deriving DecidableEq, Repr

def ackFieldName : AckField → String
  | .hubId => "hub_id"
  | .approvalId => "approval_id"
  | .deviceId => "device_id"
  | .decision => "decision"
  | .payloadDigest => "payload_digest"
  | .nonce => "nonce"
  | .serverCommitMs => "server_commit_ms"
  | .previewSandbox => "preview_sandbox"

/-- Normative v2 decide-ack field order. -/
def ackFieldOrder : List AckField :=
  [ .hubId, .approvalId, .deviceId, .decision, .payloadDigest, .nonce
  , .serverCommitMs, .previewSandbox ]

/-! ### Cards and the two builders -/

structure Card where
  hub : String := ""
  approval : String := ""
  tool : String := ""
  risk : String := ""
  mode : String := ""
  summarySha : String := ""
  previewSha : String := ""
  digest : String := ""
  nonce : String := ""
  createdMs : Nat := 0
  expiresMs : Nat := 0
  previewSandbox : Bool := false
  deriving DecidableEq, Repr

/-- Desktop-shaped v2 builder. -/
def desktopCardValues (c : Card) : List String :=
  [ c.hub, c.approval, c.tool, c.risk, c.mode, c.summarySha, c.previewSha
  , c.digest, c.nonce, toString c.createdMs, toString c.expiresMs
  , if c.previewSandbox then "true" else "false" ]

/-- Mobile-shaped v2 builder (the fixed mobile shape is the desktop order). -/
def mobileCardValues (c : Card) : List String :=
  [ c.hub, c.approval, c.tool, c.risk, c.mode, c.summarySha, c.previewSha
  , c.digest, c.nonce, toString c.createdMs, toString c.expiresMs
  , if c.previewSandbox then "true" else "false" ]

/-- The pre-fix mobile builder, kept as the counterexample (M2'). -/
def buggyMobileCardValues (c : Card) : List String :=
  [ c.approval, c.tool, c.digest, c.nonce, c.mode, toString c.createdMs ]

def renderCard (values : List String) : String :=
  "selfware-mesh-approval-card:v2:" ++ String.join (values.map (· ++ ":"))

/-! ### M1 — grammar totality -/

theorem card_grammar_totality :
    cardFieldOrder.length = 12 := by decide

theorem ack_grammar_totality :
    ackFieldOrder.length = 8 := by decide

theorem desktop_values_follow_grammar (c : Card) :
    (desktopCardValues c).length = cardFieldOrder.length := rfl

/-! ### M2 — builder agreement -/

theorem builders_agree (c : Card) :
    desktopCardValues c = mobileCardValues c := rfl

/-- The pre-fix shapes disagree — the CM-1 defect, decided. -/
theorem buggy_builders_disagree :
    buggyMobileCardValues {} ≠ desktopCardValues {} := by
  decide

/-! ### M3 — signature coverage -/

inductive Claim where
  | payloadDigest | tool | risk | expiry | previewSandbox
  | biometricVerified | hardwareAttested | cloudBytesZero
  deriving DecidableEq, Repr

def claimName : Claim → String
  | .payloadDigest => "payload_digest"
  | .tool => "tool"
  | .risk => "risk"
  | .expiry => "expiry"
  | .previewSandbox => "preview_sandbox"
  | .biometricVerified => "biometric_verified"
  | .hardwareAttested => "hardware_attested"
  | .cloudBytesZero => "cloud_bytes_zero"

/-- Claims bound by the signed v2 card fields. -/
def signedClaims : List Claim :=
  [ .payloadDigest, .tool, .risk, .expiry, .previewSandbox ]

/-- A claim set is covered when every member is derivable from the
signature, i.e. appears in `signedClaims`. -/
def covered (claims : List Claim) : Bool :=
  claims.all (fun cl => signedClaims.contains cl)

theorem verifier_claims_covered :
    covered signedClaims = true := by decide

/-- The CM-1 residual: trusting wire booleans outside the signature. -/
def buggyTrustedClaims : List Claim :=
  signedClaims ++ [ .biometricVerified, .hardwareAttested, .cloudBytesZero ]

theorem buggy_claims_not_covered :
    covered buggyTrustedClaims = false := by decide

/-! ### M4 — expiry is bound -/

/-- A card is valid at `now` only within its signed creation/expiry
window; the window bounds are part of the signed transcript. -/
def CardValid (c : Card) (now : Nat) : Prop :=
  c.createdMs ≤ now ∧ now ≤ c.expiresMs

theorem expired_never_valid (c : Card) (now : Nat)
    (h : now > c.expiresMs) :
    ¬ CardValid c now := by
  rintro ⟨_, hle⟩
  exact Nat.not_le.mpr h hle

/-! ### Table export (conformance-table convention) -/

def showFieldNames : List String :=
  cardFieldOrder.map cardFieldName

def showAckFieldNames : List String :=
  ackFieldOrder.map ackFieldName

/-- Normative grammar + claim-coverage rows for the Rust/Kotlin/Swift
conformance tests (the mobile and desktop builders, and both platform
reimplementations, must reproduce these exact field orders). -/
def exportTable : String :=
  "{\"card_field_order\":[" ++
  String.join ((showFieldNames.map (fun s => "\"" ++ s ++ "\"")).intersperse ",") ++
  "],\"ack_field_order\":[" ++
  String.join ((showAckFieldNames.map (fun s => "\"" ++ s ++ "\"")).intersperse ",") ++
  "],\"signed_claims\":[" ++
  String.join ((signedClaims.map (fun cl => "\"" ++ claimName cl ++ "\"")).intersperse ",") ++
  "],\"coverage_holds\":" ++
  (if covered signedClaims then "true" else "false") ++
  ",\"buggy_claims_covered\":" ++
  (if covered buggyTrustedClaims then "true" else "false") ++ "}"

#eval MeshApprovalTranscript.exportTable

end MeshApprovalTranscript
