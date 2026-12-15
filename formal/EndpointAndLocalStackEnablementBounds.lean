/-
  selfware mobile Model #33 (Mobile Model #22): Endpoint & Local-Stack Enablement,
  Per-Origin Credential Isolation, Cloud Airlock ZDR Consent, Local Inference Stack
  Memory & 4-Bit KV Safety, Zero-Plaintext-Key Atomic Config Rollback Bijection,
  Workload Routing Privacy Monotonicity, and Ordered Failover Offline Floor Bounds —
  Core Lean 4 only (no Mathlib, zero proof escapes; every theorem is constructively
  proved in the Lean 4 kernel).

  Check with:
    `lean formal/EndpointAndLocalStackEnablementBounds.lean`
    `lean --run formal/EndpointAndLocalStackEnablementBounds.lean --write formal/endpoint_local_stack_enablement_table.json`
  (`scripts/check_formal.sh` checks every theorem and compares the `#eval`
  table against `formal/endpoint_local_stack_enablement_table.json`).

  What is proved (63 constructive theorems across 6 decidable domains + master EE_U):
  * EE1 (Per-Origin Credential Isolation):
         Hosted API credentials (`OpenRouterKey`, `HfToken`, `CustomCloudKey`) never
         attach to loopback (`127.0.0.1`), RFC1918 LAN, unverified HTTP, cross-origin
         redirects, or mismatched registrable domains; local bearer tokens never
         attach to `ExternalCloud` or `HuggingFaceHub`.
  * EE2 (Cloud Airlock Consent & Zero-Data-Retention `ZDR` Gate):
         `connectOpenRouterCatalogPermitted` / `ExternalCloud` routing is permitted
         iff `airgapHardLock = false /\ userAirlockConsented = true /\
         zeroDataRetentionDeny = true /\ l3PrivateVaultRedacted = true`. Under
         `airgapHardLock = true`, cloud egress bytes equal `0`.
  * EE3 (Local Inference Stack Memory, Loopback Bind & 4-Bit KV Safety):
         `evaluateLocalStackSpawn` requires `bindLoopbackOrMtlsLan = true`,
         `modelRamMb + kvRamMb + safetyMarginMb <= availableRamMb`, enforces
         `kvBits <= 4` whenever `totalHostRamMb <= 8192` (`DH2` continuity),
         downshifts at `thermalLevel = 3` only when clamped, and blocks at
         `thermalLevel >= 4`.
  * EE4 (Zero-Plaintext-Key Atomic Config Registration & 1-Tap Rollback Bijection):
         `evaluateConfigRegistration` enforces `plaintextSecretBytes = 0` in
         `selfware.toml` (secrets stored exclusively in OS Keychain / StrongBox /
         Secure Enclave / SecretService), requires a positive pre-write snapshot ID
         plus atomic temp-file rename, and proves both `rollbackConfig (applyConfig cfg patch) = cfg`
         and full delta bijection (`injective /\ surjective`).
  * EE5 (Workload Routing Matrix Privacy Monotonicity):
         Across `TurnWorkload` (`Planning`, `Mechanical`, `Edit`, `Synthesis`,
         `PrivateVaultL3`, `WardenVerify`), `PrivateVaultL3` and `WardenVerify`
         strictly require `PrivacyTier.rank <= PrivacyTier.PrivateLanCompute.rank`
         (never `ExternalCloud` or `HuggingFaceHub`), and permitted privacy ceilings
         are monotone/antitone with respect to workload sensitivity.
  * EE6 (Ordered Failover Termination & Offline Floor):
         `verifyEndpointDoctorAndFailover` over any finite candidate list `chain`
         rejects cycles in `0` probes, strictly terminates in `<= chain.length`
         probes without cycles, and guarantees an offline loopback fallback
         (`InProcessRustFunctionGemma270M`) whenever external/LAN candidates fail.
  * EE_U (Master Unified 6-Domain Soundness & Single-Hazard Fail-Closed Certificate):
         Proves simultaneous satisfaction of `EE1`..`EE6`, zero cloud egress under
         `airgapHardLock = true`, zero plaintext secret bytes in `selfware.toml`,
         exact 1-tap rollback, `<= chain.length` failover termination, and
         single-hazard fail-closed dominance.
-/

namespace EndpointAndLocalStackEnablementBounds

/-! ## Shared Privacy Tier Lattice & Unified Fail-Closed Decision Outcome -/

/-- Physical control and privacy classification of an inference endpoint, ordered
    from strictest on-device execution (`rank = 0`) to external public cloud (`rank = 4`). -/
inductive PrivacyTier where
  | InProcessOfflineFloor
  | SovereignLoopback
  | PrivateLanCompute
  | HuggingFaceHub
  | ExternalCloud
  deriving DecidableEq, Repr

/-- Monotone integer rank of each `PrivacyTier` (`0 = InProcessOfflineFloor` .. `4 = ExternalCloud`). -/
def PrivacyTier.rank : PrivacyTier → Nat
  | .InProcessOfflineFloor => 0
  | .SovereignLoopback     => 1
  | .PrivateLanCompute     => 2
  | .HuggingFaceHub        => 3
  | .ExternalCloud         => 4

/-- Canonical wire identifier for each `PrivacyTier`. -/
def PrivacyTier.name : PrivacyTier → String
  | .InProcessOfflineFloor => "in_process_offline_floor"
  | .SovereignLoopback     => "sovereign_loopback"
  | .PrivateLanCompute     => "private_lan_compute"
  | .HuggingFaceHub        => "huggingface_hub"
  | .ExternalCloud         => "external_cloud"

/-- Decidable `<=` ordering on `PrivacyTier` via `PrivacyTier.rank`. -/
def privacyTierLe (a b : PrivacyTier) : Bool :=
  decide (a.rank ≤ b.rank)

/-- Structured fail-closed decision outcomes across all six Endpoint & Local-Stack
    Enablement gates (`AGENTS.md` Rule 3: typed outcomes, honest status). -/
inductive EndpointEnablementDecision where
  | permittedCredentialAttachment
  | permittedUnauthenticatedLocal
  | blockedHostedKeyLeakToLocalOrMismatch
  | blockedLocalTokenLeakToCloud
  | permittedOpenRouterZdrAirlock
  | blockedAirgapHardLockZeroEgress
  | blockedMissingAirlockConsentZdrOrRedaction
  | permittedLocalInferenceStackSpawn
  | downshiftedThermalLocalStack
  | blockedCriticalThermalLocalStack
  | blockedExposedBindRamOrKvViolation
  | registeredKeychainAtomicConfig
  | blockedPlaintextSecretOrMissingSnapshot
  | permittedSovereignWorkloadRoute
  | permittedConsentedCloudWorkloadRoute
  | blockedWorkloadPrivacyTierViolation
  | resolvedHealthyPrimaryOrFailover
  | resolvedOfflineInProcessFloor
  | blockedCycleOrInvalidFailoverChain
  deriving DecidableEq, Repr

/-- Canonical wire identifier for each `EndpointEnablementDecision`. -/
def EndpointEnablementDecision.name : EndpointEnablementDecision → String
  | .permittedCredentialAttachment              => "permitted_credential_attachment"
  | .permittedUnauthenticatedLocal              => "permitted_unauthenticated_local"
  | .blockedHostedKeyLeakToLocalOrMismatch      => "blocked_hosted_key_leak_to_local_or_mismatch"
  | .blockedLocalTokenLeakToCloud               => "blocked_local_token_leak_to_cloud"
  | .permittedOpenRouterZdrAirlock              => "permitted_openrouter_zdr_airlock"
  | .blockedAirgapHardLockZeroEgress            => "blocked_airgap_hard_lock_zero_egress"
  | .blockedMissingAirlockConsentZdrOrRedaction => "blocked_missing_airlock_consent_zdr_or_redaction"
  | .permittedLocalInferenceStackSpawn          => "permitted_local_inference_stack_spawn"
  | .downshiftedThermalLocalStack               => "downshifted_thermal_local_stack"
  | .blockedCriticalThermalLocalStack           => "blocked_critical_thermal_local_stack"
  | .blockedExposedBindRamOrKvViolation         => "blocked_exposed_bind_ram_or_kv_violation"
  | .registeredKeychainAtomicConfig             => "registered_keychain_atomic_config"
  | .blockedPlaintextSecretOrMissingSnapshot    => "blocked_plaintext_secret_or_missing_snapshot"
  | .permittedSovereignWorkloadRoute            => "permitted_sovereign_workload_route"
  | .permittedConsentedCloudWorkloadRoute       => "permitted_consented_cloud_workload_route"
  | .blockedWorkloadPrivacyTierViolation        => "blocked_workload_privacy_tier_violation"
  | .resolvedHealthyPrimaryOrFailover           => "resolved_healthy_primary_or_failover"
  | .resolvedOfflineInProcessFloor              => "resolved_offline_in_process_floor"
  | .blockedCycleOrInvalidFailoverChain         => "blocked_cycle_or_invalid_failover_chain"


/-! ## `EE1` — Per-Origin Credential Isolation -/

/-- Credential classes managed by the endpoint keyring and origin isolator. -/
inductive CredentialKind where
  | NoCredential
  | LocalLoopbackOrLanBearer
  | OpenRouterKey
  | HfToken
  | CustomCloudKey
  deriving DecidableEq, Repr

/-- Canonical wire identifier for each `CredentialKind`. -/
def CredentialKind.name : CredentialKind → String
  | .NoCredential             => "no_credential"
  | .LocalLoopbackOrLanBearer => "local_loopback_or_lan_bearer"
  | .OpenRouterKey            => "openrouter_key"
  | .HfToken                  => "hf_token"
  | .CustomCloudKey           => "custom_cloud_key"

/-- True iff the credential is a hosted cloud API secret (`OpenRouterKey`, `HfToken`, `CustomCloudKey`). -/
def isHostedApiCredential : CredentialKind → Bool
  | .OpenRouterKey  => true
  | .HfToken        => true
  | .CustomCloudKey => true
  | _               => false

/-- True iff the credential is a local loopback / paired-LAN bearer token. -/
def isLocalBearerToken : CredentialKind → Bool
  | .LocalLoopbackOrLanBearer => true
  | _                         => false

/-- Registrable endpoint origin domain classified before attaching any `Authorization` header. -/
inductive RegistrableDomain where
  | Loopback127
  | Rfc1918Lan
  | OpenRouterAi
  | HuggingFaceCo
  | CustomCloudDomain (domainId : Nat)
  deriving DecidableEq, Repr

/-- Canonical wire identifier for each `RegistrableDomain`. -/
def RegistrableDomain.name : RegistrableDomain → String
  | .Loopback127          => "127.0.0.1"
  | .Rfc1918Lan           => "rfc1918.lan"
  | .OpenRouterAi         => "openrouter.ai"
  | .HuggingFaceCo        => "huggingface.co"
  | .CustomCloudDomain id => "custom_cloud_" ++ toString id

/-- True iff `dom` and `tier` agree on physical network boundary classification. -/
def domainConsistentWithTier (dom : RegistrableDomain) (tier : PrivacyTier) : Bool :=
  match dom, tier with
  | .Loopback127,          .InProcessOfflineFloor => true
  | .Loopback127,          .SovereignLoopback     => true
  | .Rfc1918Lan,           .PrivateLanCompute     => true
  | .HuggingFaceCo,        .HuggingFaceHub        => true
  | .OpenRouterAi,         .ExternalCloud         => true
  | .CustomCloudDomain _,  .ExternalCloud         => true
  | _,                     _                      => false

/-- Outbound HTTP/IPC request evaluated by the per-origin credential isolator. -/
structure CredentialAttachRequest where
  credential : CredentialKind
  boundCustomDomainId : Nat
  targetTier : PrivacyTier
  targetDomain : RegistrableDomain
  tlsVerifiedForRemote : Bool
  redirectCrossOrigin : Bool
  deriving DecidableEq, Repr

/-- Fail-closed per-origin credential isolator (`EE1`):
    1. Hosted API credentials (`OpenRouterKey`, `HfToken`, `CustomCloudKey`) require
       exact registrable-domain + tier match, `tlsVerifiedForRemote = true`, and
       `redirectCrossOrigin = false`; they NEVER attach to `127.0.0.1`, RFC1918 LAN,
       or mismatched domains.
    2. `LocalLoopbackOrLanBearer` attaches ONLY to `127.0.0.1` (`SovereignLoopback`)
       or mTLS-verified `Rfc1918Lan` (`PrivateLanCompute`) with `redirectCrossOrigin = false`;
       it NEVER attaches to `ExternalCloud` or `HuggingFaceHub`.
    3. `NoCredential` is permitted on local/in-process/LAN origins without leaking headers. -/
def evaluateCredentialIsolation (req : CredentialAttachRequest) : EndpointEnablementDecision :=
  match req.credential with
  | .NoCredential =>
      if domainConsistentWithTier req.targetDomain req.targetTier &&
         decide (req.targetTier.rank ≤ PrivacyTier.PrivateLanCompute.rank) then
        .permittedUnauthenticatedLocal
      else
        .blockedHostedKeyLeakToLocalOrMismatch
  | .LocalLoopbackOrLanBearer =>
      if req.redirectCrossOrigin then
        .blockedLocalTokenLeakToCloud
      else
        match req.targetTier, req.targetDomain with
        | .SovereignLoopback, .Loopback127 => .permittedCredentialAttachment
        | .PrivateLanCompute, .Rfc1918Lan  =>
            if req.tlsVerifiedForRemote then
              .permittedCredentialAttachment
            else
              .blockedLocalTokenLeakToCloud
        | _, _ => .blockedLocalTokenLeakToCloud
  | .OpenRouterKey =>
      if !req.redirectCrossOrigin &&
         req.tlsVerifiedForRemote &&
         decide (req.targetTier = .ExternalCloud) &&
         decide (req.targetDomain = .OpenRouterAi) then
        .permittedCredentialAttachment
      else
        .blockedHostedKeyLeakToLocalOrMismatch
  | .HfToken =>
      if !req.redirectCrossOrigin &&
         req.tlsVerifiedForRemote &&
         decide (req.targetTier = .HuggingFaceHub) &&
         decide (req.targetDomain = .HuggingFaceCo) then
        .permittedCredentialAttachment
      else
        .blockedHostedKeyLeakToLocalOrMismatch
  | .CustomCloudKey =>
      if !req.redirectCrossOrigin &&
         req.tlsVerifiedForRemote &&
         decide (req.targetTier = .ExternalCloud) &&
         decide (req.targetDomain = .CustomCloudDomain req.boundCustomDomainId) then
        .permittedCredentialAttachment
      else
        .blockedHostedKeyLeakToLocalOrMismatch

/-- True iff an `Authorization` / API-key header is actually attached to the request. -/
def attachedCredentialHeaderPresent (req : CredentialAttachRequest) : Bool :=
  decide (evaluateCredentialIsolation req = .permittedCredentialAttachment)

/-- True iff the request passes per-origin credential isolation (either authenticated or clean local). -/
def credentialIsolationPermitted (req : CredentialAttachRequest) : Bool :=
  let dec := evaluateCredentialIsolation req
  decide (dec = .permittedCredentialAttachment) ||
  decide (dec = .permittedUnauthenticatedLocal)

/-- EE1a (Headline Per-Origin Credential Attachment Biconditional): An `Authorization`
    credential header attaches IF AND ONLY IF `redirectCrossOrigin = false` and the
    credential matches its exact origin domain, privacy tier, and TLS requirement. -/
theorem ee1_credential_attachment_permitted_iff (req : CredentialAttachRequest) :
    evaluateCredentialIsolation req = .permittedCredentialAttachment ↔
      (req.redirectCrossOrigin = false ∧
       ((req.credential = .LocalLoopbackOrLanBearer ∧
         req.targetTier = .SovereignLoopback ∧
         req.targetDomain = .Loopback127) ∨
        (req.credential = .LocalLoopbackOrLanBearer ∧
         req.targetTier = .PrivateLanCompute ∧
         req.targetDomain = .Rfc1918Lan ∧
         req.tlsVerifiedForRemote = true) ∨
        (req.credential = .OpenRouterKey ∧
         req.targetTier = .ExternalCloud ∧
         req.targetDomain = .OpenRouterAi ∧
         req.tlsVerifiedForRemote = true) ∨
        (req.credential = .HfToken ∧
         req.targetTier = .HuggingFaceHub ∧
         req.targetDomain = .HuggingFaceCo ∧
         req.tlsVerifiedForRemote = true) ∨
        (req.credential = .CustomCloudKey ∧
         req.targetTier = .ExternalCloud ∧
         req.targetDomain = .CustomCloudDomain req.boundCustomDomainId ∧
         req.tlsVerifiedForRemote = true))) := by
  unfold evaluateCredentialIsolation domainConsistentWithTier PrivacyTier.rank
  cases req.credential <;>
    cases req.redirectCrossOrigin <;>
    cases req.tlsVerifiedForRemote <;>
    cases req.targetTier <;>
    cases hDom : req.targetDomain
  all_goals simp
  all_goals
    rename_i domId
    by_cases hId : domId = req.boundCustomDomainId <;> simp [hId]

/-- EE1b (Hosted API Keys Never Attach to Loopback `127.0.0.1`): `OpenRouterKey`,
    `HfToken`, and `CustomCloudKey` never attach to `.Loopback127`, `.SovereignLoopback`,
    or `.InProcessOfflineFloor`. -/
theorem ee1_hosted_key_never_attaches_to_loopback (req : CredentialAttachRequest)
    (hHosted : isHostedApiCredential req.credential = true)
    (hLoop : req.targetDomain = .Loopback127 ∨
             req.targetTier = .SovereignLoopback ∨
             req.targetTier = .InProcessOfflineFloor) :
    evaluateCredentialIsolation req = .blockedHostedKeyLeakToLocalOrMismatch ∧
    attachedCredentialHeaderPresent req = false := by
  have hBlk : evaluateCredentialIsolation req = .blockedHostedKeyLeakToLocalOrMismatch := by
    unfold isHostedApiCredential at hHosted
    unfold evaluateCredentialIsolation
    cases hC : req.credential <;> simp [hC] at hHosted ⊢
    all_goals
      rcases hLoop with hD | hT | hF
      · simp [hD]
      · simp [hT]
      · simp [hF]
  exact ⟨hBlk, by unfold attachedCredentialHeaderPresent; simp [hBlk]⟩

/-- EE1c (Hosted API Keys Never Attach to RFC1918 LAN): `OpenRouterKey`, `HfToken`,
    and `CustomCloudKey` never attach to `.Rfc1918Lan` or `.PrivateLanCompute`. -/
theorem ee1_hosted_key_never_attaches_to_rfc1918_lan (req : CredentialAttachRequest)
    (hHosted : isHostedApiCredential req.credential = true)
    (hLan : req.targetDomain = .Rfc1918Lan ∨ req.targetTier = .PrivateLanCompute) :
    evaluateCredentialIsolation req = .blockedHostedKeyLeakToLocalOrMismatch ∧
    attachedCredentialHeaderPresent req = false := by
  have hBlk : evaluateCredentialIsolation req = .blockedHostedKeyLeakToLocalOrMismatch := by
    unfold isHostedApiCredential at hHosted
    unfold evaluateCredentialIsolation
    cases hC : req.credential <;> simp [hC] at hHosted ⊢
    all_goals
      rcases hLan with hD | hT
      · simp [hD]
      · simp [hT]
  exact ⟨hBlk, by unfold attachedCredentialHeaderPresent; simp [hBlk]⟩

/-- EE1d (`OpenRouterKey` Domain Pinning): `OpenRouterKey` is blocked on every
    registrable domain other than `.OpenRouterAi`. -/
theorem ee1_openrouter_key_mismatched_domain_blocked (req : CredentialAttachRequest)
    (hCred : req.credential = .OpenRouterKey)
    (hMis : req.targetDomain ≠ .OpenRouterAi) :
    evaluateCredentialIsolation req = .blockedHostedKeyLeakToLocalOrMismatch ∧
    attachedCredentialHeaderPresent req = false := by
  have hBlk : evaluateCredentialIsolation req = .blockedHostedKeyLeakToLocalOrMismatch := by
    unfold evaluateCredentialIsolation
    simp [hCred, hMis]
  exact ⟨hBlk, by unfold attachedCredentialHeaderPresent; simp [hBlk]⟩

/-- EE1e (`HfToken` Domain Pinning): `HfToken` is blocked on every registrable domain
    other than `.HuggingFaceCo`. -/
theorem ee1_hf_token_mismatched_domain_blocked (req : CredentialAttachRequest)
    (hCred : req.credential = .HfToken)
    (hMis : req.targetDomain ≠ .HuggingFaceCo) :
    evaluateCredentialIsolation req = .blockedHostedKeyLeakToLocalOrMismatch ∧
    attachedCredentialHeaderPresent req = false := by
  have hBlk : evaluateCredentialIsolation req = .blockedHostedKeyLeakToLocalOrMismatch := by
    unfold evaluateCredentialIsolation
    simp [hCred, hMis]
  exact ⟨hBlk, by unfold attachedCredentialHeaderPresent; simp [hBlk]⟩

/-- EE1f (`CustomCloudKey` Per-Registrable-Domain Isolation): `CustomCloudKey` bound
    to `boundCustomDomainId` never attaches to any other custom domain ID or provider. -/
theorem ee1_custom_cloud_key_mismatched_registrable_domain_blocked (req : CredentialAttachRequest)
    (hCred : req.credential = .CustomCloudKey)
    (hMis : req.targetDomain ≠ .CustomCloudDomain req.boundCustomDomainId) :
    evaluateCredentialIsolation req = .blockedHostedKeyLeakToLocalOrMismatch ∧
    attachedCredentialHeaderPresent req = false := by
  have hBlk : evaluateCredentialIsolation req = .blockedHostedKeyLeakToLocalOrMismatch := by
    unfold evaluateCredentialIsolation
    simp [hCred, hMis]
  exact ⟨hBlk, by unfold attachedCredentialHeaderPresent; simp [hBlk]⟩

/-- EE1g (Local Bearer Token Never Attaches to `ExternalCloud` or `HuggingFaceHub`):
    `LocalLoopbackOrLanBearer` targeting `ExternalCloud`, `HuggingFaceHub`, or any
    cloud registrable domain resolves to `.blockedLocalTokenLeakToCloud`. -/
theorem ee1_local_bearer_never_attaches_to_external_cloud (req : CredentialAttachRequest)
    (hLocal : isLocalBearerToken req.credential = true)
    (hCloud : req.targetTier = .ExternalCloud ∨
              req.targetTier = .HuggingFaceHub ∨
              req.targetDomain = .OpenRouterAi ∨
              req.targetDomain = .HuggingFaceCo) :
    evaluateCredentialIsolation req = .blockedLocalTokenLeakToCloud ∧
    attachedCredentialHeaderPresent req = false := by
  have hC : req.credential = .LocalLoopbackOrLanBearer := by
    unfold isLocalBearerToken at hLocal
    cases hK : req.credential <;> simp [hK] at hLocal ⊢
  have hBlk : evaluateCredentialIsolation req = .blockedLocalTokenLeakToCloud := by
    unfold evaluateCredentialIsolation
    simp only [hC]
    cases req.redirectCrossOrigin
    · rcases hCloud with hT | hT | hD | hD
      · simp [hT]
      · simp [hT]
      · cases req.targetTier <;> simp [hD]
      · cases req.targetTier <;> simp [hD]
    · rfl
  exact ⟨hBlk, by unfold attachedCredentialHeaderPresent; simp [hBlk]⟩

/-- EE1h (Cross-Origin HTTP Redirect Strips & Blocks All Credentials): Any cross-origin
    redirect (`redirectCrossOrigin = true`) blocks credential attachment unconditionally. -/
theorem ee1_cross_origin_redirect_strips_and_blocks_credentials (req : CredentialAttachRequest)
    (hRedir : req.redirectCrossOrigin = true) :
    attachedCredentialHeaderPresent req = false := by
  unfold attachedCredentialHeaderPresent evaluateCredentialIsolation domainConsistentWithTier PrivacyTier.rank
  cases req.credential <;>
    cases req.targetTier <;>
    cases req.targetDomain <;>
    simp [hRedir]

/-- EE1i (Non-Loopback Credentials Require Verified TLS / mTLS): Attaching any
    credential off loopback (`targetTier != .SovereignLoopback`) with
    `tlsVerifiedForRemote = false` is blocked fail-closed. -/
theorem ee1_remote_credential_requires_verified_tls (req : CredentialAttachRequest)
    (hNonLoop : req.targetTier ≠ .SovereignLoopback)
    (hNoTls : req.tlsVerifiedForRemote = false) :
    attachedCredentialHeaderPresent req = false := by
  unfold attachedCredentialHeaderPresent
  cases hEq : decide (evaluateCredentialIsolation req = .permittedCredentialAttachment) with
  | false => rfl
  | true =>
      have hPerm := of_decide_eq_true hEq
      have hIff := (ee1_credential_attachment_permitted_iff req).mp hPerm
      rcases hIff.2 with ⟨_, hT, _⟩ | ⟨_, _, _, hTls⟩ | ⟨_, _, _, hTls⟩ | ⟨_, _, _, hTls⟩ | ⟨_, _, _, hTls⟩
      · exact False.elim (hNonLoop hT)
      · rw [hNoTls] at hTls; cases hTls
      · rw [hNoTls] at hTls; cases hTls
      · rw [hNoTls] at hTls; cases hTls
      · rw [hNoTls] at hTls; cases hTls


/-! ## `EE2` — Cloud Airlock Consent & Zero-Data-Retention (`ZDR`) Gate -/

/-- Cloud Airlock & OpenRouter Zero-Data-Retention (`data_collection: "deny"`) gate input. -/
structure CloudAirlockZdrRequest where
  airgapHardLock : Bool
  userAirlockConsented : Bool
  zeroDataRetentionDeny : Bool
  l3PrivateVaultRedacted : Bool
  requestedCloudPayloadBytes : Nat
  deriving DecidableEq, Repr

/-- Fail-closed Cloud Airlock & Zero-Data-Retention evaluator (`EE2`):
    1. Under `airgapHardLock = true`, unconditionally blocks with `.blockedAirgapHardLockZeroEgress`.
    2. Otherwise permits `.permittedOpenRouterZdrAirlock` IF AND ONLY IF
       `userAirlockConsented = true`, `zeroDataRetentionDeny = true`, and
       `l3PrivateVaultRedacted = true`. -/
def evaluateCloudAirlockZdr (req : CloudAirlockZdrRequest) : EndpointEnablementDecision :=
  if req.airgapHardLock then
    .blockedAirgapHardLockZeroEgress
  else if req.userAirlockConsented && req.zeroDataRetentionDeny && req.l3PrivateVaultRedacted then
    .permittedOpenRouterZdrAirlock
  else
    .blockedMissingAirlockConsentZdrOrRedaction

/-- Boolean gate for `connect_openrouter_catalog` / `ExternalCloud` routing. -/
def connectOpenRouterCatalogPermitted (req : CloudAirlockZdrRequest) : Bool :=
  decide (evaluateCloudAirlockZdr req = .permittedOpenRouterZdrAirlock)

/-- Actual outbound cloud bytes transmitted across the Cloud Airlock after `evaluateCloudAirlockZdr`. -/
def cloudAirlockEgressBytes (req : CloudAirlockZdrRequest) : Nat :=
  if connectOpenRouterCatalogPermitted req then
    req.requestedCloudPayloadBytes
  else
    0

/-- EE2a (Headline `connect_openrouter_catalog` Biconditional): `connectOpenRouterCatalogPermitted req = true`
    IF AND ONLY IF `airgapHardLock = false /\ userAirlockConsented = true /\
    zeroDataRetentionDeny = true /\ l3PrivateVaultRedacted = true`. -/
theorem ee2_connect_openrouter_catalog_permitted_iff (req : CloudAirlockZdrRequest) :
    connectOpenRouterCatalogPermitted req = true ↔
      (req.airgapHardLock = false ∧
       req.userAirlockConsented = true ∧
       req.zeroDataRetentionDeny = true ∧
       req.l3PrivateVaultRedacted = true) := by
  unfold connectOpenRouterCatalogPermitted evaluateCloudAirlockZdr
  cases req.airgapHardLock <;>
    cases req.userAirlockConsented <;>
    cases req.zeroDataRetentionDeny <;>
    cases req.l3PrivateVaultRedacted <;>
    decide

/-- EE2b (Typed Decision Biconditional for `.permittedOpenRouterZdrAirlock`). -/
theorem ee2_openrouter_decision_permitted_iff (req : CloudAirlockZdrRequest) :
    evaluateCloudAirlockZdr req = .permittedOpenRouterZdrAirlock ↔
      (req.airgapHardLock = false ∧
       req.userAirlockConsented = true ∧
       req.zeroDataRetentionDeny = true ∧
       req.l3PrivateVaultRedacted = true) := by
  unfold evaluateCloudAirlockZdr
  cases req.airgapHardLock <;>
    cases req.userAirlockConsented <;>
    cases req.zeroDataRetentionDeny <;>
    cases req.l3PrivateVaultRedacted <;>
    decide

/-- EE2c (Air-Gap Hard Lock Zero-Egress Theorem): Under `airgapHardLock = true`,
    `connectOpenRouterCatalogPermitted` is `false`, decision is `.blockedAirgapHardLockZeroEgress`,
    and `cloudAirlockEgressBytes req = 0`. -/
theorem ee2_airgap_hard_lock_blocks_and_zero_cloud_egress (req : CloudAirlockZdrRequest)
    (hLock : req.airgapHardLock = true) :
    evaluateCloudAirlockZdr req = .blockedAirgapHardLockZeroEgress ∧
    connectOpenRouterCatalogPermitted req = false ∧
    cloudAirlockEgressBytes req = 0 := by
  have hDec : evaluateCloudAirlockZdr req = .blockedAirgapHardLockZeroEgress := by
    unfold evaluateCloudAirlockZdr
    simp [hLock]
  have hPerm : connectOpenRouterCatalogPermitted req = false := by
    unfold connectOpenRouterCatalogPermitted
    simp [hDec]
  have hBytes : cloudAirlockEgressBytes req = 0 := by
    unfold cloudAirlockEgressBytes
    simp [hPerm]
  exact ⟨hDec, hPerm, hBytes⟩

/-- EE2d (Missing User Airlock Consent Blocks & Emits Zero Bytes). -/
theorem ee2_missing_user_airlock_consent_blocks_zero_egress (req : CloudAirlockZdrRequest)
    (hNoConsent : req.userAirlockConsented = false) :
    connectOpenRouterCatalogPermitted req = false ∧
    cloudAirlockEgressBytes req = 0 := by
  have hPerm : connectOpenRouterCatalogPermitted req = false := by
    unfold connectOpenRouterCatalogPermitted evaluateCloudAirlockZdr
    cases req.airgapHardLock <;> simp [hNoConsent]
  exact ⟨hPerm, by unfold cloudAirlockEgressBytes; simp [hPerm]⟩

/-- EE2e (Missing Zero-Data-Retention `ZDR` Deny Blocks & Emits Zero Bytes). -/
theorem ee2_missing_zdr_deny_blocks_zero_egress (req : CloudAirlockZdrRequest)
    (hNoZdr : req.zeroDataRetentionDeny = false) :
    connectOpenRouterCatalogPermitted req = false ∧
    cloudAirlockEgressBytes req = 0 := by
  have hPerm : connectOpenRouterCatalogPermitted req = false := by
    unfold connectOpenRouterCatalogPermitted evaluateCloudAirlockZdr
    cases req.airgapHardLock <;> cases req.userAirlockConsented <;> simp [hNoZdr]
  exact ⟨hPerm, by unfold cloudAirlockEgressBytes; simp [hPerm]⟩

/-- EE2f (Unredacted L3 Private Vault Material Blocks & Emits Zero Bytes). -/
theorem ee2_unredacted_l3_private_vault_blocks_zero_egress (req : CloudAirlockZdrRequest)
    (hUnredacted : req.l3PrivateVaultRedacted = false) :
    connectOpenRouterCatalogPermitted req = false ∧
    cloudAirlockEgressBytes req = 0 := by
  have hPerm : connectOpenRouterCatalogPermitted req = false := by
    unfold connectOpenRouterCatalogPermitted evaluateCloudAirlockZdr
    cases req.airgapHardLock <;>
      cases req.userAirlockConsented <;>
      cases req.zeroDataRetentionDeny <;>
      simp [hUnredacted]
  exact ⟨hPerm, by unfold cloudAirlockEgressBytes; simp [hPerm]⟩

/-- EE2g (Positive Cloud Egress Certificate): Any positive cloud egress (`> 0` bytes)
    strictly proves `airgapHardLock = false`, `userAirlockConsented = true`,
    `zeroDataRetentionDeny = true`, and `l3PrivateVaultRedacted = true`. -/
theorem ee2_positive_cloud_egress_implies_full_airlock_and_zdr (req : CloudAirlockZdrRequest)
    (hPos : cloudAirlockEgressBytes req > 0) :
    req.airgapHardLock = false ∧
    req.userAirlockConsented = true ∧
    req.zeroDataRetentionDeny = true ∧
    req.l3PrivateVaultRedacted = true := by
  unfold cloudAirlockEgressBytes at hPos
  cases hPerm : connectOpenRouterCatalogPermitted req with
  | false =>
      rw [hPerm] at hPos
      simp at hPos
  | true =>
      exact (ee2_connect_openrouter_catalog_permitted_iff req).mp hPerm

/-- EE2h (Air-Gap Hard Lock Dominance Over All Consent Flags): Even if every consent,
    ZDR, and redaction flag is `true`, `airgapHardLock = true` forces `0` egress bytes. -/
theorem ee2_airgap_hard_lock_overrides_all_consents
    (c z r : Bool) (payloadBytes : Nat) :
    connectOpenRouterCatalogPermitted ⟨true, c, z, r, payloadBytes⟩ = false ∧
    cloudAirlockEgressBytes ⟨true, c, z, r, payloadBytes⟩ = 0 := by
  have h := ee2_airgap_hard_lock_blocks_and_zero_cloud_egress ⟨true, c, z, r, payloadBytes⟩ rfl
  exact ⟨h.2.1, h.2.2⟩

/-- EE2i (Egress Conservation Upper Bound): Outbound cloud egress never exceeds
    `requestedCloudPayloadBytes`. -/
theorem ee2_cloud_egress_bounded_by_requested_payload (req : CloudAirlockZdrRequest) :
    cloudAirlockEgressBytes req ≤ req.requestedCloudPayloadBytes := by
  unfold cloudAirlockEgressBytes
  cases connectOpenRouterCatalogPermitted req <;> simp


/-! ## `EE3` — Local Inference Stack Memory, Loopback Bind & 4-Bit KV Safety -/

/-- Host RAM ceiling (`8192 MB = 8 GiB`) at or below which `DH2` 4-bit KV is mandatory. -/
def dh2HostRamCeilingMb : Nat := 8192

/-- Maximum permitted KV-cache bit-width (`<= 4` bits: `GSQ-Q4_0`, `RotatedQ4_0`, `TurboQuant K3V2`)
    on `<= 8192 MB` hosts and under thermal level 3 downshift. -/
def dh2MaxConstrainedKvBits : Nat := 4

/-- Minimum non-zero OS / LMKD / Jetsam safety margin in megabytes (`>= 64 MB`). -/
def minLocalSafetyMarginMb : Nat := 64

/-- Thermal throttling threshold (`thermalLevel >= 3`) requiring downshift or block. -/
def seriousThermalThreshold : Nat := 3

/-- Critical thermal threshold (`thermalLevel >= 4`) requiring unconditional local stack block. -/
def criticalThermalThreshold : Nat := 4

/-- `spawn_local_inference_stack` safety evaluation envelope (`EE3`). -/
structure LocalStackSpawnRequest where
  bindLoopbackOrMtlsLan : Bool
  modelRamMb : Nat
  kvRamMb : Nat
  safetyMarginMb : Nat
  availableRamMb : Nat
  totalHostRamMb : Nat
  kvBits : Nat
  thermalLevel : Nat
  thermalDownshiftReady : Bool
  deriving DecidableEq, Repr

/-- Total working-set RAM footprint (`modelRamMb + kvRamMb + safetyMarginMb`) in MiB. -/
def localStackFootprintMb (req : LocalStackSpawnRequest) : Nat :=
  req.modelRamMb + req.kvRamMb + req.safetyMarginMb

/-- Base bind, working-set RAM, and `DH2` KV-precision gate prior to thermal gating. -/
def localStackBaseValid (req : LocalStackSpawnRequest) : Bool :=
  req.bindLoopbackOrMtlsLan &&
  decide (0 < req.modelRamMb) &&
  decide (minLocalSafetyMarginMb ≤ req.safetyMarginMb) &&
  decide (req.modelRamMb + req.kvRamMb + req.safetyMarginMb ≤ req.availableRamMb) &&
  decide (req.availableRamMb ≤ req.totalHostRamMb) &&
  decide (0 < req.kvBits) &&
  decide (req.kvBits ≤ 16) &&
  (!decide (req.totalHostRamMb ≤ dh2HostRamCeilingMb) ||
   decide (req.kvBits ≤ dh2MaxConstrainedKvBits))

/-- Fail-closed `spawn_local_inference_stack` gate (`EE3`):
    1. Requires `bindLoopbackOrMtlsLan = true` (rejecting unauthenticated `0.0.0.0` binds).
    2. Requires `0 < modelRamMb`, `64 <= safetyMarginMb`,
       `modelRamMb + kvRamMb + safetyMarginMb <= availableRamMb`, and
       `availableRamMb <= totalHostRamMb`.
    3. Enforces `DH2` continuity: `0 < kvBits <= 16` and `(totalHostRamMb <= 8192 -> kvBits <= 4)`.
    4. At `thermalLevel >= 4`, blocks fail-closed (`.blockedCriticalThermalLocalStack`).
    5. At `thermalLevel = 3`, downshifts to `.downshiftedThermalLocalStack` iff
       `thermalDownshiftReady = true` and `kvBits <= 4`; otherwise blocks.
    6. At `thermalLevel < 3`, permits full spawn (`.permittedLocalInferenceStackSpawn`). -/
def evaluateLocalStackSpawn (req : LocalStackSpawnRequest) : EndpointEnablementDecision :=
  if !localStackBaseValid req then
    .blockedExposedBindRamOrKvViolation
  else if decide (criticalThermalThreshold ≤ req.thermalLevel) then
    .blockedCriticalThermalLocalStack
  else if decide (req.thermalLevel = seriousThermalThreshold) then
    if req.thermalDownshiftReady && decide (req.kvBits ≤ dh2MaxConstrainedKvBits) then
      .downshiftedThermalLocalStack
    else
      .blockedCriticalThermalLocalStack
  else
    .permittedLocalInferenceStackSpawn

/-- True iff the local stack runs in either full nominal mode or clamped thermal downshift. -/
def localStackActiveOrDownshifted (req : LocalStackSpawnRequest) : Bool :=
  let dec := evaluateLocalStackSpawn req
  decide (dec = .permittedLocalInferenceStackSpawn) ||
  decide (dec = .downshiftedThermalLocalStack)

/-- EE3_base (Base Bind, RAM Fit & `DH2` KV-Precision Biconditional). -/
theorem ee3_local_stack_base_valid_iff (req : LocalStackSpawnRequest) :
    localStackBaseValid req = true ↔
      (req.bindLoopbackOrMtlsLan = true ∧
       0 < req.modelRamMb ∧
       64 ≤ req.safetyMarginMb ∧
       req.modelRamMb + req.kvRamMb + req.safetyMarginMb ≤ req.availableRamMb ∧
       req.availableRamMb ≤ req.totalHostRamMb ∧
       0 < req.kvBits ∧
       req.kvBits ≤ 16 ∧
       (req.totalHostRamMb ≤ 8192 → req.kvBits ≤ 4)) := by
  unfold localStackBaseValid minLocalSafetyMarginMb dh2HostRamCeilingMb dh2MaxConstrainedKvBits
  simp only [Bool.and_eq_true, Bool.or_eq_true, Bool.not_eq_true',
    decide_eq_true_eq, decide_eq_false_iff_not, and_assoc]
  constructor
  · intro ⟨h1, h2, h3, h4, h5, h6, h7, h8⟩
    refine ⟨h1, h2, h3, h4, h5, h6, h7, ?_⟩
    intro hHost
    rcases h8 with hNotHost | hKv4
    · exact False.elim (hNotHost hHost)
    · exact hKv4
  · intro ⟨h1, h2, h3, h4, h5, h6, h7, h8⟩
    refine ⟨h1, h2, h3, h4, h5, h6, h7, ?_⟩
    by_cases hHost : req.totalHostRamMb ≤ 8192
    · exact Or.inr (h8 hHost)
    · exact Or.inl hHost

/-- EE3a (Headline Full Local Inference Stack Spawn Biconditional). -/
theorem ee3_full_local_stack_spawn_permitted_iff (req : LocalStackSpawnRequest) :
    evaluateLocalStackSpawn req = .permittedLocalInferenceStackSpawn ↔
      (req.bindLoopbackOrMtlsLan = true ∧
       0 < req.modelRamMb ∧
       64 ≤ req.safetyMarginMb ∧
       req.modelRamMb + req.kvRamMb + req.safetyMarginMb ≤ req.availableRamMb ∧
       req.availableRamMb ≤ req.totalHostRamMb ∧
       0 < req.kvBits ∧
       req.kvBits ≤ 16 ∧
       (req.totalHostRamMb ≤ 8192 → req.kvBits ≤ 4) ∧
       req.thermalLevel < 3) := by
  have hBaseIff := ee3_local_stack_base_valid_iff req
  unfold evaluateLocalStackSpawn criticalThermalThreshold seriousThermalThreshold
  cases hBase : localStackBaseValid req with
  | false =>
      rw [hBase] at hBaseIff
      simp only [Bool.not_false, ↓reduceIte, reduceCtorEq, false_iff]
      intro ⟨h1, h2, h3, h4, h5, h6, h7, h8, _⟩
      have hTrue : false = true := hBaseIff.mpr ⟨h1, h2, h3, h4, h5, h6, h7, h8⟩
      cases hTrue
  | true =>
      rw [hBase] at hBaseIff
      have hB := hBaseIff.mp rfl
      by_cases hT4 : 4 ≤ req.thermalLevel
      · simp [hT4]
        omega
      · by_cases hT3 : req.thermalLevel = 3
        · cases req.thermalDownshiftReady <;>
            by_cases hK4 : req.kvBits ≤ dh2MaxConstrainedKvBits <;>
            simp [hT3, hK4] <;>
            omega
        · have hLt3 : req.thermalLevel < 3 := by omega
          simp only [hT4, hT3, Bool.not_true, Bool.false_eq_true, decide_false, ↓reduceIte, true_iff]
          exact ⟨hB.1, hB.2.1, hB.2.2.1, hB.2.2.2.1,
                 hB.2.2.2.2.1, hB.2.2.2.2.2.1, hB.2.2.2.2.2.2.1, hB.2.2.2.2.2.2.2, hLt3⟩

/-- EE3b (Thermal Level 3 Clamped Downshift Biconditional). -/
theorem ee3_thermal_downshift_spawn_iff (req : LocalStackSpawnRequest) :
    evaluateLocalStackSpawn req = .downshiftedThermalLocalStack ↔
      (req.bindLoopbackOrMtlsLan = true ∧
       0 < req.modelRamMb ∧
       64 ≤ req.safetyMarginMb ∧
       req.modelRamMb + req.kvRamMb + req.safetyMarginMb ≤ req.availableRamMb ∧
       req.availableRamMb ≤ req.totalHostRamMb ∧
       0 < req.kvBits ∧
       req.kvBits ≤ 4 ∧
       req.thermalLevel = 3 ∧
       req.thermalDownshiftReady = true) := by
  have hBaseIff := ee3_local_stack_base_valid_iff req
  unfold evaluateLocalStackSpawn criticalThermalThreshold seriousThermalThreshold dh2MaxConstrainedKvBits
  cases hBase : localStackBaseValid req with
  | false =>
      rw [hBase] at hBaseIff
      simp only [Bool.not_false, ↓reduceIte, reduceCtorEq, false_iff]
      intro ⟨h1, h2, h3, h4, h5, h6, hK4, _, _⟩
      have hK16 : req.kvBits ≤ 16 := by omega
      have hTrue : false = true := hBaseIff.mpr ⟨h1, h2, h3, h4, h5, h6, hK16, fun _ => hK4⟩
      cases hTrue
  | true =>
      rw [hBase] at hBaseIff
      have hB := hBaseIff.mp rfl
      by_cases hT4 : 4 ≤ req.thermalLevel
      · simp [hT4]
        omega
      · by_cases hT3 : req.thermalLevel = 3
        · cases req.thermalDownshiftReady <;>
            by_cases hK4 : req.kvBits ≤ 4 <;>
            simp [hT3, hK4, hB.1, hB.2.1, hB.2.2.1, hB.2.2.2.1,
                  hB.2.2.2.2.1, hB.2.2.2.2.2.1]
        · simp [hT4, hT3]

/-- EE3c (Unprotected `0.0.0.0` Bind Rejection): `bindLoopbackOrMtlsLan = false`
    unconditionally blocks local stack spawn. -/
theorem ee3_unprotected_bind_always_blocked (req : LocalStackSpawnRequest)
    (hExposed : req.bindLoopbackOrMtlsLan = false) :
    evaluateLocalStackSpawn req = .blockedExposedBindRamOrKvViolation ∧
    localStackActiveOrDownshifted req = false := by
  have hBlk : evaluateLocalStackSpawn req = .blockedExposedBindRamOrKvViolation := by
    unfold evaluateLocalStackSpawn localStackBaseValid
    simp [hExposed]
  exact ⟨hBlk, by unfold localStackActiveOrDownshifted; simp [hBlk]⟩

/-- EE3d (RAM Working-Set Overcommit Rejection): Exceeding `availableRamMb` by even
    `1 MB` (`availableRamMb < modelRamMb + kvRamMb + safetyMarginMb`) blocks fail-closed. -/
theorem ee3_ram_overcommit_always_blocked (req : LocalStackSpawnRequest)
    (hOver : req.availableRamMb < req.modelRamMb + req.kvRamMb + req.safetyMarginMb) :
    evaluateLocalStackSpawn req = .blockedExposedBindRamOrKvViolation ∧
    localStackActiveOrDownshifted req = false := by
  have hNot : ¬ (req.modelRamMb + req.kvRamMb + req.safetyMarginMb ≤ req.availableRamMb) := by
    omega
  have hBlk : evaluateLocalStackSpawn req = .blockedExposedBindRamOrKvViolation := by
    unfold evaluateLocalStackSpawn localStackBaseValid
    simp [hNot]
  exact ⟨hBlk, by unfold localStackActiveOrDownshifted; simp [hBlk]⟩

/-- EE3e (Safety Margin Floor Enforcement): Any safety margin below `64 MB` is rejected. -/
theorem ee3_undersized_safety_margin_blocked (req : LocalStackSpawnRequest)
    (hLowMargin : req.safetyMarginMb < minLocalSafetyMarginMb) :
    evaluateLocalStackSpawn req = .blockedExposedBindRamOrKvViolation := by
  unfold evaluateLocalStackSpawn localStackBaseValid
  have hNot : ¬ (minLocalSafetyMarginMb ≤ req.safetyMarginMb) := by omega
  simp [hNot]

/-- EE3f (`DH2` Continuity — `<= 8192 MB` Host Enforces `kvBits <= 4`): Whenever
    `totalHostRamMb <= 8192` and `kvBits > 4` (e.g., `Q8_0 = 8` or `F16 = 16`),
    `evaluateLocalStackSpawn` rejects fail-closed. -/
theorem ee3_dh2_low_host_ram_8192_enforces_4bit_kv (req : LocalStackSpawnRequest)
    (hLowHost : req.totalHostRamMb ≤ 8192)
    (hWideKv : req.kvBits > 4) :
    evaluateLocalStackSpawn req = .blockedExposedBindRamOrKvViolation ∧
    localStackActiveOrDownshifted req = false := by
  have hNot4 : ¬ (req.kvBits ≤ 4) := by omega
  have hBlk : evaluateLocalStackSpawn req = .blockedExposedBindRamOrKvViolation := by
    unfold evaluateLocalStackSpawn localStackBaseValid dh2HostRamCeilingMb dh2MaxConstrainedKvBits
    simp [hLowHost, hNot4]
  exact ⟨hBlk, by unfold localStackActiveOrDownshifted; simp [hBlk]⟩

/-- EE3g (Active/Downshifted `<= 8192 MB` Certificate): Every active or downshifted
    local inference stack on a `<= 8192 MB` host satisfies `kvBits <= 4`,
    `bindLoopbackOrMtlsLan = true`, and `localStackFootprintMb req <= req.availableRamMb`. -/
theorem ee3_any_spawn_on_8192_host_guarantees_kv_le_4 (req : LocalStackSpawnRequest)
    (hAct : localStackActiveOrDownshifted req = true)
    (hLowHost : req.totalHostRamMb ≤ 8192) :
    req.kvBits ≤ 4 ∧
    req.bindLoopbackOrMtlsLan = true ∧
    localStackFootprintMb req ≤ req.availableRamMb := by
  unfold localStackActiveOrDownshifted at hAct
  unfold localStackFootprintMb
  simp only [Bool.or_eq_true, decide_eq_true_eq] at hAct
  rcases hAct with hFull | hDown
  · have hIff := (ee3_full_local_stack_spawn_permitted_iff req).mp hFull
    exact ⟨hIff.2.2.2.2.2.2.2.1 hLowHost, hIff.1, hIff.2.2.2.1⟩
  · have hIff := (ee3_thermal_downshift_spawn_iff req).mp hDown
    exact ⟨hIff.2.2.2.2.2.2.1, hIff.1, hIff.2.2.2.1⟩

/-- EE3h (Thermal Throttling `>= 3` Blocks or Downshifts — Never Full Spawn):
    Whenever `3 <= req.thermalLevel`, full unthrottled spawn is strictly impossible. -/
theorem ee3_thermal_ge_3_blocks_or_downshifts_never_full_spawn (req : LocalStackSpawnRequest)
    (hHot : 3 ≤ req.thermalLevel) :
    evaluateLocalStackSpawn req ≠ .permittedLocalInferenceStackSpawn ∧
    (evaluateLocalStackSpawn req = .downshiftedThermalLocalStack ∨
     evaluateLocalStackSpawn req = .blockedCriticalThermalLocalStack ∨
     evaluateLocalStackSpawn req = .blockedExposedBindRamOrKvViolation) := by
  refine ⟨?_, ?_⟩
  · intro hFull
    have hIff := (ee3_full_local_stack_spawn_permitted_iff req).mp hFull
    omega
  · unfold evaluateLocalStackSpawn criticalThermalThreshold seriousThermalThreshold
    cases hBase : localStackBaseValid req with
    | false => simp
    | true =>
        by_cases hT4 : 4 ≤ req.thermalLevel
        · simp [hT4]
        · have hT3 : req.thermalLevel = 3 := by omega
          cases req.thermalDownshiftReady <;>
            cases decide (req.kvBits ≤ dh2MaxConstrainedKvBits) <;>
            simp [hT3]

/-- EE3i (Critical Thermal `>= 4` Complete Shutdown): At `thermalLevel >= 4`, neither
    full spawn nor downshifted spawn is permitted (`localStackActiveOrDownshifted req = false`). -/
theorem ee3_critical_thermal_ge_4_never_spawns (req : LocalStackSpawnRequest)
    (hCrit : 4 ≤ req.thermalLevel) :
    localStackActiveOrDownshifted req = false := by
  unfold localStackActiveOrDownshifted
  cases hAct : (decide (evaluateLocalStackSpawn req = .permittedLocalInferenceStackSpawn) ||
                decide (evaluateLocalStackSpawn req = .downshiftedThermalLocalStack)) with
  | false => rfl
  | true =>
      simp only [Bool.or_eq_true, decide_eq_true_eq] at hAct
      rcases hAct with hFull | hDown
      · have hIff := (ee3_full_local_stack_spawn_permitted_iff req).mp hFull
        omega
      · have hIff := (ee3_thermal_downshift_spawn_iff req).mp hDown
        omega

/-- EE3j (High-RAM Workstation `> 8192 MB` Permits `Q8_0` / `F16` When Cool):
    On a `16384 MB` host (`> 8192 MB`) at `thermalLevel < 3` with sufficient RAM,
    `8`-bit KV (`Q8_0`) is cleanly permitted. -/
theorem ee3_high_ram_desktop_16gb_allows_q8_when_cool :
    evaluateLocalStackSpawn ⟨true, 4096, 1024, 512, 8192, 16384, 8, 1, true⟩ =
      .permittedLocalInferenceStackSpawn := by
  decide


/-! ## `EE4` — Zero-Plaintext-Key Atomic Config Registration & 1-Tap Rollback Bijection -/

/-- Secret storage backend selected during `configure_and_register_endpoint`. -/
inductive SecretVaultBackend where
  | MacOsKeychain
  | IosSecureEnclave
  | AndroidStrongBox
  | LinuxSecretServiceKeyring
  | NoSecretRequiredLocal
  | PlaintextTomlForbidden
  | PlaintextDotEnvForbidden
  deriving DecidableEq, Repr

/-- Canonical wire identifier for each `SecretVaultBackend`. -/
def SecretVaultBackend.name : SecretVaultBackend → String
  | .MacOsKeychain             => "macos_keychain"
  | .IosSecureEnclave          => "ios_secure_enclave"
  | .AndroidStrongBox          => "android_strongbox"
  | .LinuxSecretServiceKeyring => "linux_secret_service_keyring"
  | .NoSecretRequiredLocal     => "no_secret_required_local"
  | .PlaintextTomlForbidden    => "plaintext_toml_forbidden"
  | .PlaintextDotEnvForbidden  => "plaintext_dotenv_forbidden"

/-- True iff `backend` is an approved OS Keychain / hardware enclave (or secret-free local). -/
def isApprovedSecretBackend : SecretVaultBackend → Bool
  | .MacOsKeychain             => true
  | .IosSecureEnclave          => true
  | .AndroidStrongBox          => true
  | .LinuxSecretServiceKeyring => true
  | .NoSecretRequiredLocal     => true
  | .PlaintextTomlForbidden    => false
  | .PlaintextDotEnvForbidden  => false

/-- True iff `backend` is a hardware/OS secret vault capable of sealing a non-empty API secret. -/
def isHardwareOrOsKeychainVault : SecretVaultBackend → Bool
  | .MacOsKeychain             => true
  | .IosSecureEnclave          => true
  | .AndroidStrongBox          => true
  | .LinuxSecretServiceKeyring => true
  | _                          => false

/-- Atomic `selfware.toml` endpoint registration request (`configure_and_register_endpoint`). -/
structure ConfigRegistrationRequest where
  plaintextSecretBytes : Nat
  hasApiSecret : Bool
  secretBackend : SecretVaultBackend
  preWriteSnapshotCreated : Bool
  snapshotId : Nat
  atomicTempRename : Bool
  deriving DecidableEq, Repr

/-- Fail-closed `configure_and_register_endpoint` gate (`EE4`):
    1. Enforces `plaintextSecretBytes = 0` in `selfware.toml`.
    2. Rejects plaintext `.toml` / `.env` backends; when `hasApiSecret = true`, requires
       `MacOsKeychain`, `IosSecureEnclave`, `AndroidStrongBox`, or `LinuxSecretServiceKeyring`.
    3. Requires `preWriteSnapshotCreated = true`, `snapshotId > 0`, and `atomicTempRename = true`. -/
def evaluateConfigRegistration (req : ConfigRegistrationRequest) : EndpointEnablementDecision :=
  let zeroPlaintextOk := decide (req.plaintextSecretBytes = 0)
  let backendOk :=
    isApprovedSecretBackend req.secretBackend &&
    (!req.hasApiSecret || isHardwareOrOsKeychainVault req.secretBackend)
  let snapshotAtomicOk :=
    req.preWriteSnapshotCreated &&
    decide (0 < req.snapshotId) &&
    req.atomicTempRename
  if zeroPlaintextOk && backendOk && snapshotAtomicOk then
    .registeredKeychainAtomicConfig
  else
    .blockedPlaintextSecretOrMissingSnapshot

/-- Actual plaintext secret bytes written into `selfware.toml` after `evaluateConfigRegistration`. -/
def persistedTomlPlaintextSecretBytes (req : ConfigRegistrationRequest) : Nat :=
  if evaluateConfigRegistration req = .registeredKeychainAtomicConfig then
    req.plaintextSecretBytes
  else
    0

/-- Canonical non-secret fields stored inside `selfware.toml` for an endpoint profile. -/
structure EndpointTomlFields where
  endpointSlot : Int
  privacyTierCode : Int
  contextTokens : Int
  deriving DecidableEq, Repr

/-- Reversible delta patch over `EndpointTomlFields`. -/
structure EndpointConfigDelta where
  slotDelta : Int
  tierDelta : Int
  contextDelta : Int
  deriving DecidableEq, Repr

/-- Snapshot-backed `selfware.toml` configuration ledger supporting 1-tap `rollbackConfig`. -/
structure EndpointConfigLedger where
  active : EndpointTomlFields
  snapshots : List EndpointTomlFields
  deriving DecidableEq, Repr

/-- Apply a new configuration state while atomically pushing the pre-write snapshot. -/
def applyConfig (cfg : EndpointConfigLedger) (patch : EndpointTomlFields) :
    EndpointConfigLedger :=
  { active := patch
    snapshots := cfg.active :: cfg.snapshots }

/-- 1-tap `rollback_endpoint_config`: pops the pre-write snapshot to restore `cfg` bit-for-bit. -/
def rollbackConfig (cfg : EndpointConfigLedger) : EndpointConfigLedger :=
  match cfg.snapshots with
  | prev :: rest => { active := prev, snapshots := rest }
  | []           => cfg

/-- Apply a chronological sequence of endpoint config updates, recording each pre-write snapshot. -/
def applyConfigList (cfg : EndpointConfigLedger) :
    List EndpointTomlFields → EndpointConfigLedger
  | []      => cfg
  | p :: ps => applyConfigList (applyConfig cfg p) ps

/-- Roll back `n` consecutive snapshots in LIFO order. -/
def rollbackConfigN : Nat → EndpointConfigLedger → EndpointConfigLedger
  | 0,     cfg => cfg
  | n + 1, cfg => rollbackConfigN n (rollbackConfig cfg)

/-- Apply a reversible delta patch to `EndpointTomlFields`. -/
def applyConfigDelta (f : EndpointTomlFields) (d : EndpointConfigDelta) : EndpointTomlFields :=
  { endpointSlot    := f.endpointSlot + d.slotDelta
    privacyTierCode := f.privacyTierCode + d.tierDelta
    contextTokens   := f.contextTokens + d.contextDelta }

/-- Invert a reversible delta patch on `EndpointTomlFields`. -/
def invertConfigDelta (f : EndpointTomlFields) (d : EndpointConfigDelta) : EndpointTomlFields :=
  { endpointSlot    := f.endpointSlot - d.slotDelta
    privacyTierCode := f.privacyTierCode - d.tierDelta
    contextTokens   := f.contextTokens - d.contextDelta }

/-- EE4a (Headline Zero-Plaintext-Key Atomic Config Registration Biconditional). -/
theorem ee4_config_registration_permitted_iff (req : ConfigRegistrationRequest) :
    evaluateConfigRegistration req = .registeredKeychainAtomicConfig ↔
      (req.plaintextSecretBytes = 0 ∧
       isApprovedSecretBackend req.secretBackend = true ∧
       (req.hasApiSecret = true → isHardwareOrOsKeychainVault req.secretBackend = true) ∧
       req.preWriteSnapshotCreated = true ∧
       0 < req.snapshotId ∧
       req.atomicTempRename = true) := by
  unfold evaluateConfigRegistration
  cases req.hasApiSecret <;>
    cases req.secretBackend <;>
    cases req.preWriteSnapshotCreated <;>
    cases req.atomicTempRename <;>
    by_cases hP : req.plaintextSecretBytes = 0 <;>
    by_cases hS : 0 < req.snapshotId <;>
    simp [isApprovedSecretBackend, isHardwareOrOsKeychainVault, hP, hS]

/-- EE4b (Non-Zero Plaintext Secret Bytes Fail-Closed Block): Any `plaintextSecretBytes > 0`
    in `selfware.toml` is strictly rejected. -/
theorem ee4_nonzero_plaintext_secret_bytes_blocked (req : ConfigRegistrationRequest)
    (hLeak : req.plaintextSecretBytes > 0) :
    evaluateConfigRegistration req = .blockedPlaintextSecretOrMissingSnapshot := by
  unfold evaluateConfigRegistration
  have hNe : req.plaintextSecretBytes ≠ 0 := by omega
  simp [hNe]

/-- EE4c (Zero Persisted Plaintext Secret Bytes Invariant): `persistedTomlPlaintextSecretBytes req = 0`
    holds unconditionally across all registration attempts. -/
theorem ee4_persisted_toml_plaintext_secret_bytes_always_zero (req : ConfigRegistrationRequest) :
    persistedTomlPlaintextSecretBytes req = 0 := by
  unfold persistedTomlPlaintextSecretBytes
  by_cases hOk : evaluateConfigRegistration req = .registeredKeychainAtomicConfig
  · have hZero := ((ee4_config_registration_permitted_iff req).mp hOk).1
    simp [hOk, hZero]
  · simp [hOk]

/-- EE4d (Plaintext `.toml` and `.env` Backends Strictly Blocked). -/
theorem ee4_plaintext_toml_or_dotenv_backend_blocked (req : ConfigRegistrationRequest)
    (hBad : req.secretBackend = .PlaintextTomlForbidden ∨
            req.secretBackend = .PlaintextDotEnvForbidden) :
    evaluateConfigRegistration req = .blockedPlaintextSecretOrMissingSnapshot := by
  unfold evaluateConfigRegistration isApprovedSecretBackend
  rcases hBad with hT | hE
  · simp [hT]
  · simp [hE]

/-- EE4e (API Secrets Stored Exclusively in OS Keychain / StrongBox / Secure Enclave / SecretService). -/
theorem ee4_api_secret_requires_os_keychain_or_hsm (req : ConfigRegistrationRequest)
    (hSec : req.hasApiSecret = true)
    (hReg : evaluateConfigRegistration req = .registeredKeychainAtomicConfig) :
    req.secretBackend = .MacOsKeychain ∨
    req.secretBackend = .IosSecureEnclave ∨
    req.secretBackend = .AndroidStrongBox ∨
    req.secretBackend = .LinuxSecretServiceKeyring := by
  have hVault := ((ee4_config_registration_permitted_iff req).mp hReg).2.2.1 hSec
  cases hB : req.secretBackend <;> simp [isHardwareOrOsKeychainVault, hB] at hVault ⊢

/-- EE4f (Missing Snapshot, Zero Snapshot ID, or Non-Atomic Write Blocked). -/
theorem ee4_missing_snapshot_or_nonatomic_write_blocked (req : ConfigRegistrationRequest)
    (hBad : req.preWriteSnapshotCreated = false ∨
            req.snapshotId = 0 ∨
            req.atomicTempRename = false) :
    evaluateConfigRegistration req = .blockedPlaintextSecretOrMissingSnapshot := by
  unfold evaluateConfigRegistration
  rcases hBad with hSnap | hZero | hRen
  · simp [hSnap]
  · simp [hZero]
  · simp [hRen]

/-- EE4g (Headline 1-Tap Snapshot Rollback Exactness):
    `rollbackConfig (applyConfig cfg patch) = cfg` holds identically for every
    `cfg : EndpointConfigLedger` and `patch : EndpointTomlFields`. -/
theorem ee4_one_tap_rollback_restores_exact_config
    (cfg : EndpointConfigLedger) (patch : EndpointTomlFields) :
    rollbackConfig (applyConfig cfg patch) = cfg := by
  cases cfg
  rfl

/-- EE4h (Arbitrary-Depth Multi-Step LIFO Snapshot Rollback Exactness): Applying any
    list of `patches` and rolling back `patches.length` times restores `cfg`. -/
theorem ee4_multi_step_lifo_snapshot_rollback_exact
    (cfg : EndpointConfigLedger) (patches : List EndpointTomlFields) :
    rollbackConfigN patches.length (applyConfigList cfg patches) = cfg := by
  induction patches generalizing cfg with
  | nil => rfl
  | cons p ps ih =>
      simp only [List.length_cons, applyConfigList]
      have hComm :
          ∀ (k : Nat) (st : EndpointConfigLedger),
            rollbackConfigN (k + 1) st = rollbackConfig (rollbackConfigN k st) := by
        intro k
        induction k with
        | zero => intro st; rfl
        | succ m ihm =>
            intro st
            change rollbackConfigN (m + 1) (rollbackConfig st) =
              rollbackConfig (rollbackConfigN m (rollbackConfig st))
            exact ihm (rollbackConfig st)
      rw [hComm ps.length (applyConfigList (applyConfig cfg p) ps)]
      rw [ih (applyConfig cfg p)]
      exact ee4_one_tap_rollback_restores_exact_config cfg p

/-- EE4i (Delta Patch Left Inverse): `invertConfigDelta (applyConfigDelta f d) d = f`. -/
theorem ee4_delta_left_inverse_exact
    (f : EndpointTomlFields) (d : EndpointConfigDelta) :
    invertConfigDelta (applyConfigDelta f d) d = f := by
  cases f
  cases d
  simp only [applyConfigDelta, invertConfigDelta, EndpointTomlFields.mk.injEq]
  refine ⟨?_, ?_, ?_⟩ <;> omega

/-- EE4j (Delta Patch Right Inverse): `applyConfigDelta (invertConfigDelta f d) d = f`. -/
theorem ee4_delta_right_inverse_exact
    (f : EndpointTomlFields) (d : EndpointConfigDelta) :
    applyConfigDelta (invertConfigDelta f d) d = f := by
  cases f
  cases d
  simp only [applyConfigDelta, invertConfigDelta, EndpointTomlFields.mk.injEq]
  refine ⟨?_, ?_, ?_⟩ <;> omega

/-- EE4k (Full Config Delta Bijection — Injective & Surjective): For every delta `d`,
    `fun f => applyConfigDelta f d` is a mathematical bijection on `EndpointTomlFields`. -/
theorem ee4_delta_application_is_bijection (d : EndpointConfigDelta) :
    (∀ f1 f2 : EndpointTomlFields,
      applyConfigDelta f1 d = applyConfigDelta f2 d → f1 = f2) ∧
    (∀ target : EndpointTomlFields,
      ∃ source : EndpointTomlFields, applyConfigDelta source d = target) := by
  refine ⟨?_, ?_⟩
  · intro f1 f2 hEq
    have hInv := congrArg (fun x => invertConfigDelta x d) hEq
    rw [ee4_delta_left_inverse_exact f1 d, ee4_delta_left_inverse_exact f2 d] at hInv
    exact hInv
  · intro target
    exact ⟨invertConfigDelta target d, ee4_delta_right_inverse_exact target d⟩


/-! ## `EE5` — Workload Routing Matrix Privacy Monotonicity -/

/-- Six canonical turn workload classes routed by the Selfware turn orchestrator. -/
inductive TurnWorkload where
  | Planning
  | Mechanical
  | Edit
  | Synthesis
  | PrivateVaultL3
  | WardenVerify
  deriving DecidableEq, Repr

/-- Canonical wire identifier for each `TurnWorkload`. -/
def TurnWorkload.name : TurnWorkload → String
  | .Planning       => "planning"
  | .Mechanical     => "mechanical"
  | .Edit           => "edit"
  | .Synthesis      => "synthesis"
  | .PrivateVaultL3 => "private_vault_l3"
  | .WardenVerify   => "warden_verify"

/-- Monotone sensitivity score (`0..4`) across `TurnWorkload`:
    `Mechanical (0) <= Edit (1) <= Planning/Synthesis (2) < WardenVerify (3) < PrivateVaultL3 (4)`. -/
def workloadSensitivity : TurnWorkload → Nat
  | .Mechanical     => 0
  | .Edit           => 1
  | .Planning       => 2
  | .Synthesis      => 2
  | .WardenVerify   => 3
  | .PrivateVaultL3 => 4

/-- Hard upper bound on `PrivacyTier` permitted for each `TurnWorkload` (`EE5`):
    `PrivateVaultL3` and `WardenVerify` are capped at `.PrivateLanCompute` (`rank = 2`),
    strictly forbidding `HuggingFaceHub` (`rank = 3`) and `ExternalCloud` (`rank = 4`). -/
def maxPermittedPrivacyTier : TurnWorkload → PrivacyTier
  | .Mechanical     => .ExternalCloud
  | .Edit           => .ExternalCloud
  | .Planning       => .ExternalCloud
  | .Synthesis      => .ExternalCloud
  | .WardenVerify   => .PrivateLanCompute
  | .PrivateVaultL3 => .PrivateLanCompute

/-- Per-turn workload routing evaluation request (`EE5`). -/
structure WorkloadRouteRequest where
  workload : TurnWorkload
  targetTier : PrivacyTier
  lanMtlsPaired : Bool
  cloudAirlockZdrApproved : Bool
  deriving DecidableEq, Repr

/-- Fail-closed workload routing matrix evaluator (`EE5`):
    1. Enforces `targetTier.rank <= (maxPermittedPrivacyTier workload).rank`; thus
       `PrivateVaultL3` and `WardenVerify` NEVER route above `PrivateLanCompute`.
    2. Routing to `PrivateLanCompute` requires active mTLS pairing (`lanMtlsPaired = true`).
    3. Routing general workloads to `HuggingFaceHub` or `ExternalCloud` requires
       `cloudAirlockZdrApproved = true`.
    4. Routing any workload to `InProcessOfflineFloor` or `SovereignLoopback` succeeds locally. -/
def evaluateWorkloadRoute (req : WorkloadRouteRequest) : EndpointEnablementDecision :=
  if !decide (req.targetTier.rank ≤ (maxPermittedPrivacyTier req.workload).rank) then
    .blockedWorkloadPrivacyTierViolation
  else
    match req.targetTier with
    | .InProcessOfflineFloor => .permittedSovereignWorkloadRoute
    | .SovereignLoopback     => .permittedSovereignWorkloadRoute
    | .PrivateLanCompute     =>
        if req.lanMtlsPaired then
          .permittedSovereignWorkloadRoute
        else
          .blockedWorkloadPrivacyTierViolation
    | .HuggingFaceHub        =>
        if req.cloudAirlockZdrApproved then
          .permittedConsentedCloudWorkloadRoute
        else
          .blockedWorkloadPrivacyTierViolation
    | .ExternalCloud         =>
        if req.cloudAirlockZdrApproved then
          .permittedConsentedCloudWorkloadRoute
        else
          .blockedWorkloadPrivacyTierViolation

/-- Boolean permission predicate for `evaluateWorkloadRoute`. -/
def workloadRoutePermitted (req : WorkloadRouteRequest) : Bool :=
  decide (evaluateWorkloadRoute req ≠ .blockedWorkloadPrivacyTierViolation)

/-- EE5a (`PrivateVaultL3` Never Routes to `ExternalCloud` or `HuggingFaceHub`):
    Even when `lanMtlsPaired = true` and `cloudAirlockZdrApproved = true`,
    `PrivateVaultL3` is blocked on `ExternalCloud` and `HuggingFaceHub`. -/
theorem ee5_private_vault_l3_never_routes_external_cloud (req : WorkloadRouteRequest)
    (hL3 : req.workload = .PrivateVaultL3)
    (hCloud : req.targetTier = .ExternalCloud ∨ req.targetTier = .HuggingFaceHub) :
    evaluateWorkloadRoute req = .blockedWorkloadPrivacyTierViolation ∧
    workloadRoutePermitted req = false := by
  have hBlk : evaluateWorkloadRoute req = .blockedWorkloadPrivacyTierViolation := by
    unfold evaluateWorkloadRoute maxPermittedPrivacyTier PrivacyTier.rank
    rcases hCloud with hE | hH
    · simp [hL3, hE]
    · simp [hL3, hH]
  exact ⟨hBlk, by unfold workloadRoutePermitted; simp [hBlk]⟩

/-- EE5b (`WardenVerify` Never Routes to `ExternalCloud` or `HuggingFaceHub`):
    Sovereign verification turns (`WardenVerify`) never leave the local/paired-LAN boundary. -/
theorem ee5_warden_verify_never_routes_external_cloud (req : WorkloadRouteRequest)
    (hWarden : req.workload = .WardenVerify)
    (hCloud : req.targetTier = .ExternalCloud ∨ req.targetTier = .HuggingFaceHub) :
    evaluateWorkloadRoute req = .blockedWorkloadPrivacyTierViolation ∧
    workloadRoutePermitted req = false := by
  have hBlk : evaluateWorkloadRoute req = .blockedWorkloadPrivacyTierViolation := by
    unfold evaluateWorkloadRoute maxPermittedPrivacyTier PrivacyTier.rank
    rcases hCloud with hE | hH
    · simp [hWarden, hE]
    · simp [hWarden, hH]
  exact ⟨hBlk, by unfold workloadRoutePermitted; simp [hBlk]⟩

/-- EE5c (`PrivateVaultL3` & `WardenVerify` Strict `PrivacyTier <= PrivateLanCompute` Certificate):
    Whenever `workloadRoutePermitted req = true` for `PrivateVaultL3` or `WardenVerify`,
    `req.targetTier.rank <= PrivacyTier.PrivateLanCompute.rank` (`<= 2`) and
    `req.targetTier != .ExternalCloud`. -/
theorem ee5_l3_and_warden_strictly_require_le_private_lan (req : WorkloadRouteRequest)
    (hSensitive : req.workload = .PrivateVaultL3 ∨ req.workload = .WardenVerify)
    (hPerm : workloadRoutePermitted req = true) :
    privacyTierLe req.targetTier .PrivateLanCompute = true ∧
    req.targetTier.rank ≤ PrivacyTier.PrivateLanCompute.rank ∧
    req.targetTier ≠ .ExternalCloud ∧
    req.targetTier ≠ .HuggingFaceHub := by
  unfold workloadRoutePermitted evaluateWorkloadRoute maxPermittedPrivacyTier
    privacyTierLe PrivacyTier.rank at *
  rcases hSensitive with hW | hW <;>
    cases hT : req.targetTier <;>
    cases req.lanMtlsPaired <;>
    cases req.cloudAirlockZdrApproved <;>
    simp [hW, hT] at hPerm ⊢

/-- EE5d (Headline Workload Routing Matrix Biconditional). -/
theorem ee5_workload_route_permitted_iff (req : WorkloadRouteRequest) :
    workloadRoutePermitted req = true ↔
      (req.targetTier.rank ≤ (maxPermittedPrivacyTier req.workload).rank ∧
       (req.targetTier = .PrivateLanCompute → req.lanMtlsPaired = true) ∧
       ((req.targetTier = .HuggingFaceHub ∨ req.targetTier = .ExternalCloud) →
         req.cloudAirlockZdrApproved = true)) := by
  unfold workloadRoutePermitted evaluateWorkloadRoute maxPermittedPrivacyTier PrivacyTier.rank
  cases req.workload <;>
    cases req.targetTier <;>
    cases req.lanMtlsPaired <;>
    cases req.cloudAirlockZdrApproved <;>
    decide

/-- EE5e (Privacy Ceiling Antitone Monotonicity): Higher workload sensitivity
    NEVER widens the permitted privacy tier ceiling. -/
theorem ee5_privacy_ceiling_antitone_in_sensitivity (w1 w2 : TurnWorkload)
    (hLe : workloadSensitivity w1 ≤ workloadSensitivity w2) :
    (maxPermittedPrivacyTier w2).rank ≤ (maxPermittedPrivacyTier w1).rank := by
  cases w1 <;> cases w2 <;>
    simp [workloadSensitivity, maxPermittedPrivacyTier, PrivacyTier.rank] at hLe ⊢

/-- EE5f (Workload Downward Monotonicity): Any endpoint tier permitted for a
    higher-sensitivity workload `wHigh` is guaranteed permitted for every lower-or-equal
    sensitivity workload `wLow` under the same pairing/airlock state. -/
theorem ee5_route_permission_monotone_across_workload_sensitivity
    (wLow wHigh : TurnWorkload) (tier : PrivacyTier) (lanOk cloudOk : Bool)
    (hSens : workloadSensitivity wLow ≤ workloadSensitivity wHigh)
    (hHighOk : workloadRoutePermitted ⟨wHigh, tier, lanOk, cloudOk⟩ = true) :
    workloadRoutePermitted ⟨wLow, tier, lanOk, cloudOk⟩ = true := by
  have hIff := (ee5_workload_route_permitted_iff ⟨wHigh, tier, lanOk, cloudOk⟩).mp hHighOk
  have hCeil := ee5_privacy_ceiling_antitone_in_sensitivity wLow wHigh hSens
  apply (ee5_workload_route_permitted_iff ⟨wLow, tier, lanOk, cloudOk⟩).mpr
  exact ⟨Nat.le_trans hIff.1 hCeil, hIff.2.1, hIff.2.2⟩

/-- EE5g (Universal On-Device Sovereignty Floor): Every `TurnWorkload` (including
    `PrivateVaultL3` and `WardenVerify`) is unconditionally permitted on
    `InProcessOfflineFloor` and `SovereignLoopback`. -/
theorem ee5_loopback_and_inprocess_always_permitted_for_all_workloads
    (w : TurnWorkload) (lanOk cloudOk : Bool) :
    evaluateWorkloadRoute ⟨w, .InProcessOfflineFloor, lanOk, cloudOk⟩ =
      .permittedSovereignWorkloadRoute ∧
    evaluateWorkloadRoute ⟨w, .SovereignLoopback, lanOk, cloudOk⟩ =
      .permittedSovereignWorkloadRoute := by
  cases w <;> cases lanOk <;> cases cloudOk <;> decide

/-- EE5h (Unpaired `PrivateLanCompute` Always Blocked): Routing any workload to
    `PrivateLanCompute` without mTLS pairing (`lanMtlsPaired = false`) fails closed. -/
theorem ee5_unpaired_private_lan_always_blocked (req : WorkloadRouteRequest)
    (hLan : req.targetTier = .PrivateLanCompute)
    (hUnpaired : req.lanMtlsPaired = false) :
    evaluateWorkloadRoute req = .blockedWorkloadPrivacyTierViolation := by
  unfold evaluateWorkloadRoute
  cases req.workload <;> simp [hLan, hUnpaired, maxPermittedPrivacyTier, PrivacyTier.rank]

/-- EE5i (Unapproved Cloud / Hub Routing Blocked Across All Workloads): Whenever
    `cloudAirlockZdrApproved = false`, routing ANY workload to `ExternalCloud` or
    `HuggingFaceHub` fails closed. -/
theorem ee5_unconsented_cloud_route_blocked_for_all_workloads (req : WorkloadRouteRequest)
    (hNoAirlock : req.cloudAirlockZdrApproved = false)
    (hRemote : req.targetTier = .ExternalCloud ∨ req.targetTier = .HuggingFaceHub) :
    evaluateWorkloadRoute req = .blockedWorkloadPrivacyTierViolation := by
  unfold evaluateWorkloadRoute
  rcases hRemote with hE | hH
  · cases req.workload <;> simp [hE, hNoAirlock, maxPermittedPrivacyTier, PrivacyTier.rank]
  · cases req.workload <;> simp [hH, hNoAirlock, maxPermittedPrivacyTier, PrivacyTier.rank]


/-! ## `EE6` — Ordered Failover Termination & Offline Floor -/

/-- Concrete inference execution backends probed by `verify_endpoint_doctor_and_failover`. -/
inductive EndpointBackendKind where
  | OpenRouterCloud
  | CustomCloudEndpoint
  | PairedLanServer
  | LocalLoopbackServer
  | InProcessRustFunctionGemma270M
  deriving DecidableEq, Repr

/-- Canonical wire identifier for each `EndpointBackendKind`. -/
def EndpointBackendKind.name : EndpointBackendKind → String
  | .OpenRouterCloud                => "openrouter_cloud"
  | .CustomCloudEndpoint            => "custom_cloud_endpoint"
  | .PairedLanServer                => "paired_lan_server"
  | .LocalLoopbackServer            => "local_loopback_server"
  | .InProcessRustFunctionGemma270M => "in_process_rust_functiongemma_270m"

/-- Single candidate endpoint entry in an ordered failover chain. -/
structure FailoverCandidate where
  endpointId : Nat
  backend : EndpointBackendKind
  tier : PrivacyTier
  doctorHealthy : Bool
  policyPermitted : Bool
  deriving DecidableEq, Repr

/-- True iff a candidate passes both endpoint doctor health check and policy gate. -/
def candidateUsable (c : FailoverCandidate) : Bool :=
  c.doctorHealthy && c.policyPermitted

/-- Pure decidable natural-number list membership check for cycle detection. -/
def natInList (x : Nat) : List Nat → Bool
  | []      => false
  | y :: ys => decide (x = y) || natInList x ys

/-- Acyclicity scanner tracking visited `endpointId`s along the failover chain. -/
def hasEndpointCycleAux (seen : List Nat) : List FailoverCandidate → Bool
  | []      => false
  | c :: cs =>
      if natInList c.endpointId seen then
        true
      else
        hasEndpointCycleAux (c.endpointId :: seen) cs

/-- True iff `chain` contains a repeated `endpointId` (a failover cycle). -/
def hasEndpointCycle (chain : List FailoverCandidate) : Bool :=
  hasEndpointCycleAux [] chain

/-- Ordered short-circuit doctor probe over a cycle-free finite candidate chain:
    returns `(some winner, probesUsed)` on the first usable candidate, or
    `(none, chain.length)` if all candidates in `chain` fail. -/
def probeFailoverChain : List FailoverCandidate → Option FailoverCandidate × Nat
  | []      => (none, 0)
  | c :: cs =>
      if candidateUsable c then
        (some c, 1)
      else
        let res := probeFailoverChain cs
        (res.1, 1 + res.2)

/-- Structured outcome of `verifyEndpointDoctorAndFailover` (`EE6`). -/
structure FailoverOutcome where
  decision : EndpointEnablementDecision
  selectedBackend : EndpointBackendKind
  selectedTier : PrivacyTier
  probesExecuted : Nat
  usedOfflineFloor : Bool
  cycleFree : Bool
  deriving DecidableEq, Repr

/-- Fail-closed `verify_endpoint_doctor_and_failover` resolver (`EE6`):
    1. Rejects any cyclic candidate list (`hasEndpointCycle chain = true`) or missing
       bundled offline floor (`offlineFloorBundled = false`) in `0` probes.
    2. Probes `chain` in strict priority order, terminating in `<= chain.length` probes.
    3. Guarantees an offline fallback to `.InProcessRustFunctionGemma270M` at
       `.InProcessOfflineFloor` whenever external, LAN, and loopback server candidates fail. -/
def verifyEndpointDoctorAndFailover
    (chain : List FailoverCandidate) (offlineFloorBundled : Bool) : FailoverOutcome :=
  if hasEndpointCycle chain || !offlineFloorBundled then
    { decision        := .blockedCycleOrInvalidFailoverChain
      selectedBackend := .InProcessRustFunctionGemma270M
      selectedTier    := .InProcessOfflineFloor
      probesExecuted  := 0
      usedOfflineFloor := false
      cycleFree       := !hasEndpointCycle chain }
  else
    match probeFailoverChain chain with
    | (some winner, probes) =>
        { decision         := .resolvedHealthyPrimaryOrFailover
          selectedBackend  := winner.backend
          selectedTier     := winner.tier
          probesExecuted   := probes
          usedOfflineFloor := decide (winner.backend = .InProcessRustFunctionGemma270M)
          cycleFree        := true }
    | (none, probes) =>
        { decision         := .resolvedOfflineInProcessFloor
          selectedBackend  := .InProcessRustFunctionGemma270M
          selectedTier     := .InProcessOfflineFloor
          probesExecuted   := probes
          usedOfflineFloor := true
          cycleFree        := true }

/-- EE6a (Structural Induction Probe Bound): For every finite list `chain`,
    `probeFailoverChain chain` executes at most `chain.length` probes. -/
theorem ee6_probe_chain_terminates_within_length (chain : List FailoverCandidate) :
    (probeFailoverChain chain).2 ≤ chain.length := by
  induction chain with
  | nil =>
      simp [probeFailoverChain]
  | cons c cs ih =>
      unfold probeFailoverChain
      cases candidateUsable c with
      | true =>
          simp
      | false =>
          simp only [Bool.false_eq_true, ↓reduceIte, List.length_cons]
          omega

/-- EE6b (Headline Termination Theorem `<= chain.length` Probes): Across ALL finite
    candidate chains (cyclic or acyclic, healthy or failing) and floor states,
    `verifyEndpointDoctorAndFailover` strictly terminates in `<= chain.length` probes. -/
theorem ee6_verify_failover_probes_bounded_by_chain_len
    (chain : List FailoverCandidate) (offlineFloorBundled : Bool) :
    (verifyEndpointDoctorAndFailover chain offlineFloorBundled).probesExecuted ≤ chain.length := by
  unfold verifyEndpointDoctorAndFailover
  cases hasEndpointCycle chain || !offlineFloorBundled with
  | true =>
      simp
  | false =>
      have hBound := ee6_probe_chain_terminates_within_length chain
      cases hProbe : probeFailoverChain chain with
      | mk opt n =>
          rw [hProbe] at hBound
          cases opt <;> simp [hBound]

/-- EE6c (Cycle Rejection in Zero Probes): Any candidate chain with a duplicate
    `endpointId` is rejected before probing (`probesExecuted = 0`, `cycleFree = false`). -/
theorem ee6_cycle_detected_rejected_zero_probes
    (chain : List FailoverCandidate) (offlineFloorBundled : Bool)
    (hCyc : hasEndpointCycle chain = true) :
    (verifyEndpointDoctorAndFailover chain offlineFloorBundled).decision =
      .blockedCycleOrInvalidFailoverChain ∧
    (verifyEndpointDoctorAndFailover chain offlineFloorBundled).probesExecuted = 0 ∧
    (verifyEndpointDoctorAndFailover chain offlineFloorBundled).cycleFree = false := by
  unfold verifyEndpointDoctorAndFailover
  simp [hCyc]

/-- EE6d (Accepted Failover Strictly Cycle-Free): Whenever `verifyEndpointDoctorAndFailover`
    does not return `.blockedCycleOrInvalidFailoverChain`, `hasEndpointCycle chain = false`
    and `offlineFloorBundled = true`. -/
theorem ee6_accepted_failover_is_strictly_cycle_free
    (chain : List FailoverCandidate) (offlineFloorBundled : Bool)
    (hOk : (verifyEndpointDoctorAndFailover chain offlineFloorBundled).decision ≠
             .blockedCycleOrInvalidFailoverChain) :
    hasEndpointCycle chain = false ∧
    offlineFloorBundled = true ∧
    (verifyEndpointDoctorAndFailover chain offlineFloorBundled).cycleFree = true := by
  unfold verifyEndpointDoctorAndFailover at *
  cases hC : hasEndpointCycle chain with
  | true =>
      simp [hC] at hOk
  | false =>
      cases hF : offlineFloorBundled with
      | false =>
          simp [hC, hF] at hOk
      | true =>
          simp only [Bool.not_true, Bool.or_false, Bool.false_eq_true, ↓reduceIte]
          cases probeFailoverChain chain with
          | mk opt n =>
              cases opt <;> simp

/-- EE6e (Exhausted Candidate Chain Exact Probe Count): When every candidate in `chain`
    is unusable (`doctorHealthy = false` or `policyPermitted = false`),
    `probeFailoverChain chain = (none, chain.length)`. -/
theorem ee6_all_candidates_unhealthy_exact_probe_count
    (chain : List FailoverCandidate)
    (hAllDown : ∀ c, c ∈ chain → candidateUsable c = false) :
    probeFailoverChain chain = (none, chain.length) := by
  induction chain with
  | nil =>
      rfl
  | cons c cs ih =>
      have hHead : candidateUsable c = false := hAllDown c (List.Mem.head cs)
      have hTail : ∀ x, x ∈ cs → candidateUsable x = false :=
        fun x hx => hAllDown x (List.Mem.tail c hx)
      unfold probeFailoverChain
      rw [hHead, ih hTail]
      simp [Nat.add_comm]

/-- EE6f (Headline Offline `InProcessRust` / `FunctionGemma-270M` Floor Guarantee):
    On any cycle-free candidate chain with `offlineFloorBundled = true`, if all
    configured external/LAN/server candidates fail, `verifyEndpointDoctorAndFailover`
    guarantees fallback to `.InProcessRustFunctionGemma270M` at `.InProcessOfflineFloor`
    in exactly `chain.length` probes. -/
theorem ee6_external_and_lan_failures_guarantee_offline_inprocess_floor
    (chain : List FailoverCandidate)
    (hAcyclic : hasEndpointCycle chain = false)
    (hAllDown : ∀ c, c ∈ chain → candidateUsable c = false) :
    verifyEndpointDoctorAndFailover chain true =
      { decision         := .resolvedOfflineInProcessFloor
        selectedBackend  := .InProcessRustFunctionGemma270M
        selectedTier     := .InProcessOfflineFloor
        probesExecuted   := chain.length
        usedOfflineFloor := true
        cycleFree        := true } := by
  unfold verifyEndpointDoctorAndFailover
  rw [ee6_all_candidates_unhealthy_exact_probe_count chain hAllDown]
  simp [hAcyclic]

/-- EE6g (Empty Chain Immediate Offline Floor): An empty candidate chain `[]`
    with `offlineFloorBundled = true` resolves in `0` probes directly to
    `.InProcessRustFunctionGemma270M`. -/
theorem ee6_empty_candidate_chain_resolves_immediately_to_offline_floor :
    verifyEndpointDoctorAndFailover [] true =
      { decision         := .resolvedOfflineInProcessFloor
        selectedBackend  := .InProcessRustFunctionGemma270M
        selectedTier     := .InProcessOfflineFloor
        probesExecuted   := 0
        usedOfflineFloor := true
        cycleFree        := true } := by
  rfl

/-- EE6h (Healthy Primary Short-Circuits in `1` Probe): When `c :: cs` is cycle-free,
    `offlineFloorBundled = true`, and `candidateUsable c = true`, failover terminates
    immediately in `1` probe without probing `cs`. -/
theorem ee6_healthy_head_short_circuits_in_1_probe
    (c : FailoverCandidate) (cs : List FailoverCandidate)
    (hAcyclic : hasEndpointCycle (c :: cs) = false)
    (hHealthy : candidateUsable c = true) :
    (verifyEndpointDoctorAndFailover (c :: cs) true).decision =
      .resolvedHealthyPrimaryOrFailover ∧
    (verifyEndpointDoctorAndFailover (c :: cs) true).selectedBackend = c.backend ∧
    (verifyEndpointDoctorAndFailover (c :: cs) true).probesExecuted = 1 := by
  unfold verifyEndpointDoctorAndFailover probeFailoverChain
  simp [hAcyclic, hHealthy]

/-- EE6i (Selected Candidate Soundness): Whenever `probeFailoverChain chain = (some winner, n)`,
    `winner` is a member of `chain`, `candidateUsable winner = true`, and `1 <= n <= chain.length`. -/
theorem ee6_selected_primary_or_failover_is_always_usable
    (chain : List FailoverCandidate) (winner : FailoverCandidate) (n : Nat)
    (hSel : probeFailoverChain chain = (some winner, n)) :
    winner ∈ chain ∧ candidateUsable winner = true ∧ 1 ≤ n ∧ n ≤ chain.length := by
  induction chain generalizing n with
  | nil =>
      simp [probeFailoverChain] at hSel
  | cons c cs ih =>
      unfold probeFailoverChain at hSel
      cases hU : candidateUsable c with
      | true =>
          simp [hU] at hSel
          rcases hSel with ⟨rfl, rfl⟩
          exact ⟨List.Mem.head cs, hU, Nat.le_refl 1, by simp⟩
      | false =>
          simp [hU] at hSel
          cases hRest : probeFailoverChain cs with
          | mk opt m =>
              rw [hRest] at hSel
              cases opt with
              | none =>
                  simp at hSel
              | some w =>
                  simp at hSel
                  rcases hSel with ⟨rfl, hN⟩
                  have ⟨hMem, hUsable, _, hLe⟩ := ih m hRest
                  refine ⟨List.Mem.tail c hMem, hUsable, ?_, ?_⟩
                  · omega
                  · simp only [List.length_cons]
                    omega

/-- EE6j (Total Failover Liveness Under Bundled Offline Floor): Every cycle-free
    candidate chain with `offlineFloorBundled = true` resolves to a live execution
    backend (either `.resolvedHealthyPrimaryOrFailover` or `.resolvedOfflineInProcessFloor`). -/
theorem ee6_bundled_offline_floor_guarantees_total_liveness
    (chain : List FailoverCandidate)
    (hAcyclic : hasEndpointCycle chain = false) :
    (verifyEndpointDoctorAndFailover chain true).decision = .resolvedHealthyPrimaryOrFailover ∨
    (verifyEndpointDoctorAndFailover chain true).decision = .resolvedOfflineInProcessFloor := by
  unfold verifyEndpointDoctorAndFailover
  simp only [hAcyclic, Bool.not_true, Bool.or_false, Bool.false_eq_true, ↓reduceIte]
  cases probeFailoverChain chain with
  | mk opt n =>
      cases opt <;> simp


/-! ## `EE_U` — Master Unified 6-Domain Endpoint & Local-Stack Enablement Certificate -/

/-- Unified end-to-end turn configuration spanning `EE1` through `EE6`. -/
structure UnifiedEndpointEnablementTurn where
  credReq : CredentialAttachRequest
  airlockReq : CloudAirlockZdrRequest
  localStackReq : LocalStackSpawnRequest
  configReq : ConfigRegistrationRequest
  routeReq : WorkloadRouteRequest
  failoverChain : List FailoverCandidate
  offlineFloorBundled : Bool
  cfgLedger : EndpointConfigLedger
  cfgPatch : EndpointTomlFields
  deriving DecidableEq, Repr

/-- Unified fail-closed Endpoint & Local-Stack Enablement master gate (`EE_U`):
    1. `EE1`: Per-origin credential isolation passes (`credentialIsolationPermitted`).
    2. `EE2`: Whenever `routeReq.targetTier` is `ExternalCloud` or `HuggingFaceHub`,
       `connectOpenRouterCatalogPermitted airlockReq = true` AND `routeReq.cloudAirlockZdrApproved = true`.
    3. `EE3`: Local inference stack is safe and runnable (`localStackActiveOrDownshifted`).
    4. `EE4`: Endpoint config registration has `0` plaintext secret bytes and atomic snapshot.
    5. `EE5`: Workload routing privacy monotonicity holds (`workloadRoutePermitted`).
    6. `EE6`: Ordered failover doctor resolves cycle-free with offline floor ready. -/
def evaluateUnifiedEndpointEnablement (u : UnifiedEndpointEnablementTurn) : Bool :=
  let cloudRouteRequested :=
    decide (u.routeReq.targetTier = .ExternalCloud) ||
    decide (u.routeReq.targetTier = .HuggingFaceHub)
  let airlockConsistent :=
    if cloudRouteRequested then
      connectOpenRouterCatalogPermitted u.airlockReq && u.routeReq.cloudAirlockZdrApproved
    else
      !u.routeReq.cloudAirlockZdrApproved || connectOpenRouterCatalogPermitted u.airlockReq
  let failoverDec := (verifyEndpointDoctorAndFailover u.failoverChain u.offlineFloorBundled).decision
  credentialIsolationPermitted u.credReq &&
  airlockConsistent &&
  localStackActiveOrDownshifted u.localStackReq &&
  decide (evaluateConfigRegistration u.configReq = .registeredKeychainAtomicConfig) &&
  workloadRoutePermitted u.routeReq &&
  decide (failoverDec ≠ .blockedCycleOrInvalidFailoverChain)

/-- `EE_U` (Master 6-Domain Endpoint & Local-Stack Enablement Soundness Certificate):
    Whenever `evaluateUnifiedEndpointEnablement u = true`, all six domain invariants
    hold simultaneously:
    - Hosted API keys never attach to loopback/LAN, and local bearer tokens never attach to cloud
    - Cloud routing implies `airgapHardLock = false /\ userAirlockConsented /\ zeroDataRetentionDeny /\ l3PrivateVaultRedacted`
    - Local stack satisfies `bindLoopbackOrMtlsLan = true`, RAM working-set fit, `DH2` `kvBits <= 4` on `<= 8192 MB` hosts, and `thermalLevel < 4`
    - `persistedTomlPlaintextSecretBytes = 0`, `preWriteSnapshotCreated = true`, and `rollbackConfig (applyConfig cfg patch) = cfg`
    - `PrivateVaultL3` and `WardenVerify` strictly stay within `PrivacyTier <= PrivateLanCompute` (never `ExternalCloud`)
    - Failover chain is cycle-free and terminates in `<= failoverChain.length` probes. -/
theorem EE_U (u : UnifiedEndpointEnablementTurn)
    (hOk : evaluateUnifiedEndpointEnablement u = true) :
    ((isHostedApiCredential u.credReq.credential = true →
      u.credReq.targetDomain ≠ .Loopback127 ∧ u.credReq.targetDomain ≠ .Rfc1918Lan) ∧
     (isLocalBearerToken u.credReq.credential = true →
      u.credReq.targetTier ≠ .ExternalCloud)) ∧
    ((u.routeReq.targetTier = .ExternalCloud ∨ u.routeReq.targetTier = .HuggingFaceHub) →
      (u.airlockReq.airgapHardLock = false ∧
       u.airlockReq.userAirlockConsented = true ∧
       u.airlockReq.zeroDataRetentionDeny = true ∧
       u.airlockReq.l3PrivateVaultRedacted = true)) ∧
    (u.localStackReq.bindLoopbackOrMtlsLan = true ∧
     localStackFootprintMb u.localStackReq ≤ u.localStackReq.availableRamMb ∧
     (u.localStackReq.totalHostRamMb ≤ 8192 → u.localStackReq.kvBits ≤ 4) ∧
     u.localStackReq.thermalLevel < 4) ∧
    (persistedTomlPlaintextSecretBytes u.configReq = 0 ∧
     u.configReq.plaintextSecretBytes = 0 ∧
     u.configReq.preWriteSnapshotCreated = true ∧
     rollbackConfig (applyConfig u.cfgLedger u.cfgPatch) = u.cfgLedger) ∧
    ((u.routeReq.workload = .PrivateVaultL3 ∨ u.routeReq.workload = .WardenVerify) →
      (u.routeReq.targetTier.rank ≤ PrivacyTier.PrivateLanCompute.rank ∧
       u.routeReq.targetTier ≠ .ExternalCloud)) ∧
    (hasEndpointCycle u.failoverChain = false ∧
     (verifyEndpointDoctorAndFailover u.failoverChain u.offlineFloorBundled).probesExecuted ≤
       u.failoverChain.length) := by
  unfold evaluateUnifiedEndpointEnablement at hOk
  simp only [Bool.and_eq_true, decide_eq_true_eq] at hOk
  obtain ⟨⟨⟨⟨⟨hCred, hAir⟩, hLoc⟩, hCfg⟩, hRoute⟩, hFail⟩ := hOk
  have hEe1 :
      (isHostedApiCredential u.credReq.credential = true →
        u.credReq.targetDomain ≠ .Loopback127 ∧ u.credReq.targetDomain ≠ .Rfc1918Lan) ∧
      (isLocalBearerToken u.credReq.credential = true →
        u.credReq.targetTier ≠ .ExternalCloud) := by
    refine ⟨?_, ?_⟩
    · intro hHosted
      refine ⟨?_, ?_⟩
      · intro hLoop
        have hBlk := (ee1_hosted_key_never_attaches_to_loopback u.credReq hHosted (Or.inl hLoop)).1
        unfold credentialIsolationPermitted at hCred
        simp [hBlk] at hCred
      · intro hLan
        have hBlk := (ee1_hosted_key_never_attaches_to_rfc1918_lan u.credReq hHosted (Or.inl hLan)).1
        unfold credentialIsolationPermitted at hCred
        simp [hBlk] at hCred
    · intro hLocal hExt
      have hBlk := (ee1_local_bearer_never_attaches_to_external_cloud u.credReq hLocal (Or.inl hExt)).1
      unfold credentialIsolationPermitted at hCred
      simp [hBlk] at hCred
  have hEe2 :
      (u.routeReq.targetTier = .ExternalCloud ∨ u.routeReq.targetTier = .HuggingFaceHub) →
        (u.airlockReq.airgapHardLock = false ∧
         u.airlockReq.userAirlockConsented = true ∧
         u.airlockReq.zeroDataRetentionDeny = true ∧
         u.airlockReq.l3PrivateVaultRedacted = true) := by
    intro hRemote
    have hFlag : (decide (u.routeReq.targetTier = .ExternalCloud) ||
                  decide (u.routeReq.targetTier = .HuggingFaceHub)) = true := by
      rcases hRemote with hE | hH
      · simp [hE]
      · simp [hH]
    rw [hFlag] at hAir
    simp only [↓reduceIte, Bool.and_eq_true] at hAir
    exact (ee2_connect_openrouter_catalog_permitted_iff u.airlockReq).mp hAir.1
  have hEe3 :
      u.localStackReq.bindLoopbackOrMtlsLan = true ∧
      localStackFootprintMb u.localStackReq ≤ u.localStackReq.availableRamMb ∧
      (u.localStackReq.totalHostRamMb ≤ 8192 → u.localStackReq.kvBits ≤ 4) ∧
      u.localStackReq.thermalLevel < 4 := by
    have hLowKv : u.localStackReq.totalHostRamMb ≤ 8192 → u.localStackReq.kvBits ≤ 4 :=
      fun hH => (ee3_any_spawn_on_8192_host_guarantees_kv_le_4 u.localStackReq hLoc hH).1
    have hCool4 : u.localStackReq.thermalLevel < 4 := by
      by_cases hLt : u.localStackReq.thermalLevel < 4
      · exact hLt
      · have hGe4 : 4 ≤ u.localStackReq.thermalLevel := by omega
        have hFalse := ee3_critical_thermal_ge_4_never_spawns u.localStackReq hGe4
        rw [hFalse] at hLoc
        cases hLoc
    unfold localStackActiveOrDownshifted at hLoc
    simp only [Bool.or_eq_true, decide_eq_true_eq] at hLoc
    rcases hLoc with hFull | hDown
    · have hIff := (ee3_full_local_stack_spawn_permitted_iff u.localStackReq).mp hFull
      exact ⟨hIff.1, hIff.2.2.2.1, hLowKv, hCool4⟩
    · have hIff := (ee3_thermal_downshift_spawn_iff u.localStackReq).mp hDown
      exact ⟨hIff.1, hIff.2.2.2.1, hLowKv, hCool4⟩
  have hCfgIff := (ee4_config_registration_permitted_iff u.configReq).mp hCfg
  have hEe5 :
      (u.routeReq.workload = .PrivateVaultL3 ∨ u.routeReq.workload = .WardenVerify) →
        (u.routeReq.targetTier.rank ≤ PrivacyTier.PrivateLanCompute.rank ∧
         u.routeReq.targetTier ≠ .ExternalCloud) := by
    intro hSens
    have hBound := ee5_l3_and_warden_strictly_require_le_private_lan u.routeReq hSens hRoute
    exact ⟨hBound.2.1, hBound.2.2.1⟩
  have hAcyc := (ee6_accepted_failover_is_strictly_cycle_free u.failoverChain u.offlineFloorBundled hFail).1
  have hProbes := ee6_verify_failover_probes_bounded_by_chain_len u.failoverChain u.offlineFloorBundled
  exact ⟨hEe1, hEe2, hEe3,
         ⟨ee4_persisted_toml_plaintext_secret_bytes_always_zero u.configReq,
          hCfgIff.1, hCfgIff.2.2.2.1,
          ee4_one_tap_rollback_restores_exact_config u.cfgLedger u.cfgPatch⟩,
         hEe5,
         ⟨hAcyc, hProbes⟩⟩

/-- `EE_U2` (Air-Gap Hard Lock Zero-Egress & Cloud Route Prohibition):
    Under `airgapHardLock = true`, `cloudAirlockEgressBytes u.airlockReq = 0` AND
    any unified turn targeting `ExternalCloud` or `HuggingFaceHub` is rejected (`false`). -/
theorem ee_u_airgap_hard_lock_guarantees_zero_cloud_egress
    (u : UnifiedEndpointEnablementTurn)
    (hLock : u.airlockReq.airgapHardLock = true) :
    cloudAirlockEgressBytes u.airlockReq = 0 ∧
    ((u.routeReq.targetTier = .ExternalCloud ∨ u.routeReq.targetTier = .HuggingFaceHub) →
      evaluateUnifiedEndpointEnablement u = false) := by
  refine ⟨(ee2_airgap_hard_lock_blocks_and_zero_cloud_egress u.airlockReq hLock).2.2, ?_⟩
  intro hRemote
  cases hEval : evaluateUnifiedEndpointEnablement u with
  | false => rfl
  | true =>
      have hCert := EE_U u hEval
      have hUnlocked := (hCert.2.1 hRemote).1
      rw [hLock] at hUnlocked
      cases hUnlocked

/-- `EE_U3` (Unified Single-Hazard Fail-Closed Dominance): Any single security,
    privacy, ZDR, memory/KV, thermal, plaintext-key, L3/Warden routing, or cycle
    violation in ANY of `EE1`..`EE6` forces `evaluateUnifiedEndpointEnablement u = false`. -/
theorem ee_u_any_single_pillar_hazard_fails_closed
    (u : UnifiedEndpointEnablementTurn)
    (hHaz : (isHostedApiCredential u.credReq.credential = true ∧
             u.credReq.targetDomain = .Loopback127) ∨
            (isLocalBearerToken u.credReq.credential = true ∧
             u.credReq.targetTier = .ExternalCloud) ∨
            (u.routeReq.targetTier = .ExternalCloud ∧
             u.airlockReq.zeroDataRetentionDeny = false) ∨
            u.localStackReq.bindLoopbackOrMtlsLan = false ∨
            (u.localStackReq.totalHostRamMb ≤ 8192 ∧ u.localStackReq.kvBits > 4) ∨
            4 ≤ u.localStackReq.thermalLevel ∨
            u.configReq.plaintextSecretBytes > 0 ∨
            ((u.routeReq.workload = .PrivateVaultL3 ∨ u.routeReq.workload = .WardenVerify) ∧
             u.routeReq.targetTier = .ExternalCloud) ∨
            hasEndpointCycle u.failoverChain = true) :
    evaluateUnifiedEndpointEnablement u = false := by
  cases hEval : evaluateUnifiedEndpointEnablement u with
  | false => rfl
  | true =>
      have hCert := EE_U u hEval
      rcases hHaz with ⟨hHost, hLoop⟩ | ⟨hLocB, hExt⟩ | ⟨hExtT, hNoZdr⟩ | hBind |
                       ⟨hH8, hKv⟩ | hTherm4 | hPlain | ⟨hSens, hExtR⟩ | hCyc
      · exact False.elim ((hCert.1.1 hHost).1 hLoop)
      · exact False.elim ((hCert.1.2 hLocB) hExt)
      · have hZdr := (hCert.2.1 (Or.inl hExtT)).2.2.1
        rw [hNoZdr] at hZdr
        cases hZdr
      · have hB := hCert.2.2.1.1
        rw [hBind] at hB
        cases hB
      · have hLe4 := hCert.2.2.1.2.2.1 hH8
        omega
      · have hLt4 := hCert.2.2.1.2.2.2
        omega
      · have hZero := hCert.2.2.2.1.2.1
        omega
      · exact False.elim ((hCert.2.2.2.2.1 hSens).2 hExtR)
      · have hNoCyc := hCert.2.2.2.2.2.1
        rw [hCyc] at hNoCyc
        cases hNoCyc

/-- `EE_U4` (Concrete End-to-End Kernel-Checked Witnesses): Verifies golden air-gapped
    local L3 acceptance, consented ZDR OpenRouter synthesis acceptance, and single-pillar
    fail-closed rejections across all 6 domains. -/
theorem ee_u_concrete_end_to_end_witnesses :
    let okLocalCred : CredentialAttachRequest :=
      ⟨.LocalLoopbackOrLanBearer, 0, .SovereignLoopback, .Loopback127, false, false⟩
    let okCloudCred : CredentialAttachRequest :=
      ⟨.OpenRouterKey, 0, .ExternalCloud, .OpenRouterAi, true, false⟩
    let leakCred : CredentialAttachRequest :=
      ⟨.OpenRouterKey, 0, .SovereignLoopback, .Loopback127, true, false⟩
    let airgapLock : CloudAirlockZdrRequest := ⟨true, false, false, false, 0⟩
    let okZdrAirlock : CloudAirlockZdrRequest := ⟨false, true, true, true, 2048⟩
    let noZdrAirlock : CloudAirlockZdrRequest := ⟨false, true, false, true, 2048⟩
    let okStack : LocalStackSpawnRequest := ⟨true, 1024, 256, 256, 2048, 8192, 4, 1, true⟩
    let badKvStack : LocalStackSpawnRequest := ⟨true, 1024, 256, 256, 2048, 8192, 8, 1, true⟩
    let okCfg : ConfigRegistrationRequest := ⟨0, true, .IosSecureEnclave, true, 7, true⟩
    let badCfg : ConfigRegistrationRequest := ⟨32, true, .IosSecureEnclave, true, 7, true⟩
    let okL3Route : WorkloadRouteRequest := ⟨.PrivateVaultL3, .SovereignLoopback, false, false⟩
    let okSynthCloud : WorkloadRouteRequest := ⟨.Synthesis, .ExternalCloud, false, true⟩
    let badL3Cloud : WorkloadRouteRequest := ⟨.PrivateVaultL3, .ExternalCloud, false, true⟩
    let okChain : List FailoverCandidate :=
      [ ⟨1, .LocalLoopbackServer, .SovereignLoopback, true, true⟩
      , ⟨2, .InProcessRustFunctionGemma270M, .InProcessOfflineFloor, true, true⟩ ]
    let cycChain : List FailoverCandidate :=
      [ ⟨1, .LocalLoopbackServer, .SovereignLoopback, false, true⟩
      , ⟨1, .PairedLanServer, .PrivateLanCompute, true, true⟩ ]
    let ledger : EndpointConfigLedger := ⟨⟨1, 1, 8192⟩, []⟩
    let patch : EndpointTomlFields := ⟨2, 1, 16384⟩
    evaluateUnifiedEndpointEnablement
      ⟨okLocalCred, airgapLock, okStack, okCfg, okL3Route, okChain, true, ledger, patch⟩ = true ∧
    evaluateUnifiedEndpointEnablement
      ⟨okCloudCred, okZdrAirlock, okStack, okCfg, okSynthCloud, okChain, true, ledger, patch⟩ = true ∧
    evaluateUnifiedEndpointEnablement
      ⟨leakCred, airgapLock, okStack, okCfg, okL3Route, okChain, true, ledger, patch⟩ = false ∧
    evaluateUnifiedEndpointEnablement
      ⟨okCloudCred, noZdrAirlock, okStack, okCfg, okSynthCloud, okChain, true, ledger, patch⟩ = false ∧
    evaluateUnifiedEndpointEnablement
      ⟨okLocalCred, airgapLock, badKvStack, okCfg, okL3Route, okChain, true, ledger, patch⟩ = false ∧
    evaluateUnifiedEndpointEnablement
      ⟨okLocalCred, airgapLock, okStack, badCfg, okL3Route, okChain, true, ledger, patch⟩ = false ∧
    evaluateUnifiedEndpointEnablement
      ⟨okCloudCred, okZdrAirlock, okStack, okCfg, badL3Cloud, okChain, true, ledger, patch⟩ = false ∧
    evaluateUnifiedEndpointEnablement
      ⟨okLocalCred, airgapLock, okStack, okCfg, okL3Route, cycChain, true, ledger, patch⟩ = false := by
  decide


/-! ## `#eval` & `main` JSON Conformance Table Export (`endpoint_local_stack_enablement_table.json`) -/

def q (s : String) : String := "\"" ++ s ++ "\""
def row (cells : List String) : String := "[" ++ ", ".intercalate (cells.map q) ++ "]"
def boolStr (b : Bool) : String := if b then "true" else "false"

-- EE1 rows (14 rows): Per-Origin Credential Isolation
def ee1Row (cid : String) (req : CredentialAttachRequest) : String :=
  let dec := evaluateCredentialIsolation req
  row [ "ee1_per_origin_credential_isolation"
      , cid
      , "cred=" ++ req.credential.name ++
        "|bound_custom_id=" ++ toString req.boundCustomDomainId ++
        "|target_tier=" ++ req.targetTier.name ++
        "|target_domain=" ++ req.targetDomain.name ++
        "|tls_verified=" ++ boolStr req.tlsVerifiedForRemote ++
        "|redirect_cross_origin=" ++ boolStr req.redirectCrossOrigin
      , "credential_attached=" ++ boolStr (attachedCredentialHeaderPresent req) ++
        "|permitted=" ++ boolStr (credentialIsolationPermitted req) ++
        "|decision=" ++ dec.name ++
        "|tier_rank=" ++ toString req.targetTier.rank ]

def ee1Rows : List String :=
  [ ee1Row "openrouter_key_exact_openrouter_https_allow"
      ⟨.OpenRouterKey, 0, .ExternalCloud, .OpenRouterAi, true, false⟩
  , ee1Row "hf_token_exact_huggingface_https_allow"
      ⟨.HfToken, 0, .HuggingFaceHub, .HuggingFaceCo, true, false⟩
  , ee1Row "custom_cloud_key_exact_domain7_https_allow"
      ⟨.CustomCloudKey, 7, .ExternalCloud, .CustomCloudDomain 7, true, false⟩
  , ee1Row "local_bearer_loopback_127_0_0_1_allow"
      ⟨.LocalLoopbackOrLanBearer, 0, .SovereignLoopback, .Loopback127, false, false⟩
  , ee1Row "local_bearer_rfc1918_mtls_lan_allow"
      ⟨.LocalLoopbackOrLanBearer, 0, .PrivateLanCompute, .Rfc1918Lan, true, false⟩
  , ee1Row "unauthenticated_loopback_no_credential_allow"
      ⟨.NoCredential, 0, .SovereignLoopback, .Loopback127, false, false⟩
  , ee1Row "openrouter_key_on_loopback_127_leak_block"
      ⟨.OpenRouterKey, 0, .SovereignLoopback, .Loopback127, true, false⟩
  , ee1Row "openrouter_key_on_rfc1918_lan_leak_block"
      ⟨.OpenRouterKey, 0, .PrivateLanCompute, .Rfc1918Lan, true, false⟩
  , ee1Row "hf_token_on_openrouter_domain_mismatch_block"
      ⟨.HfToken, 0, .ExternalCloud, .OpenRouterAi, true, false⟩
  , ee1Row "custom_cloud_key_domain7_to_domain9_mismatch_block"
      ⟨.CustomCloudKey, 7, .ExternalCloud, .CustomCloudDomain 9, true, false⟩
  , ee1Row "local_bearer_to_external_cloud_openrouter_block"
      ⟨.LocalLoopbackOrLanBearer, 0, .ExternalCloud, .OpenRouterAi, true, false⟩
  , ee1Row "local_bearer_to_huggingface_hub_block"
      ⟨.LocalLoopbackOrLanBearer, 0, .HuggingFaceHub, .HuggingFaceCo, true, false⟩
  , ee1Row "openrouter_key_cleartext_http_no_tls_block"
      ⟨.OpenRouterKey, 0, .ExternalCloud, .OpenRouterAi, false, false⟩
  , ee1Row "openrouter_key_http_302_cross_origin_redirect_block"
      ⟨.OpenRouterKey, 0, .ExternalCloud, .OpenRouterAi, true, true⟩ ]

-- EE2 rows (14 rows): Cloud Airlock Consent & Zero-Data-Retention (ZDR) Gate
def ee2Row (cid : String) (req : CloudAirlockZdrRequest) : String :=
  let dec := evaluateCloudAirlockZdr req
  row [ "ee2_cloud_airlock_zdr_gate"
      , cid
      , "airgap_hard_lock=" ++ boolStr req.airgapHardLock ++
        "|user_airlock_consented=" ++ boolStr req.userAirlockConsented ++
        "|zdr_deny=" ++ boolStr req.zeroDataRetentionDeny ++
        "|l3_redacted=" ++ boolStr req.l3PrivateVaultRedacted ++
        "|req_payload_bytes=" ++ toString req.requestedCloudPayloadBytes
      , "openrouter_permitted=" ++ boolStr (connectOpenRouterCatalogPermitted req) ++
        "|decision=" ++ dec.name ++
        "|cloud_egress_bytes=" ++ toString (cloudAirlockEgressBytes req) ]

def ee2Rows : List String :=
  [ ee2Row "consented_zdr_deny_l3_redacted_2048b_allow"
      ⟨false, true,  true,  true,  2048⟩
  , ee2Row "consented_zdr_deny_l3_redacted_0b_probe_allow"
      ⟨false, true,  true,  true,  0⟩
  , ee2Row "consented_zdr_deny_l3_redacted_16384b_synthesis_allow"
      ⟨false, true,  true,  true,  16384⟩
  , ee2Row "airgap_hard_lock_default_sovereign_0b_block"
      ⟨true,  false, false, false, 4096⟩
  , ee2Row "airgap_hard_lock_overrides_all_true_consents_0b_block"
      ⟨true,  true,  true,  true,  8192⟩
  , ee2Row "airgap_hard_lock_1byte_cliff_zero_egress_block"
      ⟨true,  true,  true,  true,  1⟩
  , ee2Row "missing_user_airlock_consent_only_block"
      ⟨false, false, true,  true,  2048⟩
  , ee2Row "missing_zero_data_retention_deny_only_block"
      ⟨false, true,  false, true,  2048⟩
  , ee2Row "unredacted_l3_private_vault_payload_only_block"
      ⟨false, true,  true,  false, 2048⟩
  , ee2Row "missing_consent_and_zdr_deny_block"
      ⟨false, false, false, true,  1024⟩
  , ee2Row "missing_zdr_and_l3_redaction_block"
      ⟨false, true,  false, false, 512⟩
  , ee2Row "missing_consent_and_l3_redaction_block"
      ⟨false, false, true,  false, 512⟩
  , ee2Row "all_three_airlock_gates_missing_unlocked_block"
      ⟨false, false, false, false, 4096⟩
  , ee2Row "airgap_hard_lock_with_unredacted_l3_zero_egress_block"
      ⟨true,  true,  false, false, 32768⟩ ]

-- EE3 rows (14 rows): Local Inference Stack Memory, Loopback Bind & 4-Bit KV Safety
def ee3Row (cid : String) (req : LocalStackSpawnRequest) : String :=
  let dec := evaluateLocalStackSpawn req
  row [ "ee3_local_stack_memory_bind_kv_thermal"
      , cid
      , "bind_safe=" ++ boolStr req.bindLoopbackOrMtlsLan ++
        "|model_mb=" ++ toString req.modelRamMb ++
        "|kv_mb=" ++ toString req.kvRamMb ++
        "|margin_mb=" ++ toString req.safetyMarginMb ++
        "|avail_mb=" ++ toString req.availableRamMb ++
        "|host_mb=" ++ toString req.totalHostRamMb ++
        "|kv_bits=" ++ toString req.kvBits ++
        "|thermal=" ++ toString req.thermalLevel ++
        "|downshift_ready=" ++ boolStr req.thermalDownshiftReady
      , "full_spawn=" ++ boolStr (decide (dec = .permittedLocalInferenceStackSpawn)) ++
        "|downshifted=" ++ boolStr (decide (dec = .downshiftedThermalLocalStack)) ++
        "|active_any=" ++ boolStr (localStackActiveOrDownshifted req) ++
        "|decision=" ++ dec.name ++
        "|footprint_mb=" ++ toString (localStackFootprintMb req) ]

def ee3Rows : List String :=
  [ ee3Row "mobile_8192mb_exact_ceiling_4bit_kv_nominal_allow"
      ⟨true,  1024, 256,  256,  2048,  8192,  4,  0, true⟩
  , ee3Row "mobile_4096mb_turboquant_3bit_kv_exact_fit_allow"
      ⟨true,  480,  96,   64,   640,   4096,  3,  1, true⟩
  , ee3Row "mobile_6144mb_4bit_kv_thermal2_fair_allow"
      ⟨true,  960,  192,  128,  1536,  6144,  4,  2, true⟩
  , ee3Row "desktop_16384mb_above_8192_q8_kv_cool_allow"
      ⟨true,  4096, 1024, 512,  8192,  16384, 8,  1, true⟩
  , ee3Row "workstation_32768mb_f16_kv_cool_allow"
      ⟨true,  8192, 2048, 1024, 16384, 32768, 16, 0, true⟩
  , ee3Row "thermal3_serious_downshift_ready_4bit_kv_downshifted"
      ⟨true,  1024, 256,  256,  2048,  8192,  4,  3, true⟩
  , ee3Row "thermal3_serious_not_downshift_ready_block"
      ⟨true,  1024, 256,  256,  2048,  8192,  4,  3, false⟩
  , ee3Row "thermal3_desktop_q8_kv_not_clamped_to_4bit_block"
      ⟨true,  4096, 1024, 512,  8192,  16384, 8,  3, true⟩
  , ee3Row "thermal4_critical_emergency_unconditional_block"
      ⟨true,  1024, 256,  256,  2048,  8192,  4,  4, true⟩
  , ee3Row "exposed_0_0_0_0_unauthenticated_bind_block"
      ⟨false, 1024, 256,  256,  2048,  8192,  4,  0, true⟩
  , ee3Row "ram_overcommit_by_1mb_cliff_block"
      ⟨true,  1024, 256,  256,  1535,  8192,  4,  0, true⟩
  , ee3Row "safety_margin_63mb_below_64mb_floor_cliff_block"
      ⟨true,  1024, 256,  63,   2048,  8192,  4,  0, true⟩
  , ee3Row "dh2_8192mb_host_q8_8bit_kv_violation_block"
      ⟨true,  1024, 256,  256,  2048,  8192,  8,  0, true⟩
  , ee3Row "dh2_6144mb_host_f16_16bit_kv_violation_block"
      ⟨true,  1024, 256,  256,  2048,  6144,  16, 0, true⟩ ]

-- EE4 rows (14 rows): Zero-Plaintext-Key Atomic Config Registration & 1-Tap Rollback Bijection
def ee4Row (cid : String) (req : ConfigRegistrationRequest)
    (initFields : EndpointTomlFields) (delta : EndpointConfigDelta) : String :=
  let dec := evaluateConfigRegistration req
  let ledger : EndpointConfigLedger := ⟨initFields, []⟩
  let nextFields := applyConfigDelta initFields delta
  let rolledBack := rollbackConfig (applyConfig ledger nextFields)
  let deltaLeft := invertConfigDelta (applyConfigDelta initFields delta) delta
  let deltaRight := applyConfigDelta (invertConfigDelta initFields delta) delta
  row [ "ee4_zero_plaintext_atomic_config_rollback"
      , cid
      , "plaintext_secret_b=" ++ toString req.plaintextSecretBytes ++
        "|has_secret=" ++ boolStr req.hasApiSecret ++
        "|backend=" ++ req.secretBackend.name ++
        "|snapshot_created=" ++ boolStr req.preWriteSnapshotCreated ++
        "|snapshot_id=" ++ toString req.snapshotId ++
        "|atomic_rename=" ++ boolStr req.atomicTempRename ++
        "|init_slot=" ++ toString initFields.endpointSlot ++
        "|init_tier=" ++ toString initFields.privacyTierCode ++
        "|init_ctx=" ++ toString initFields.contextTokens ++
        "|d_slot=" ++ toString delta.slotDelta ++
        "|d_tier=" ++ toString delta.tierDelta ++
        "|d_ctx=" ++ toString delta.contextDelta
      , "registered=" ++ boolStr (decide (dec = .registeredKeychainAtomicConfig)) ++
        "|decision=" ++ dec.name ++
        "|toml_secret_bytes=" ++ toString (persistedTomlPlaintextSecretBytes req) ++
        "|rollback_exact=" ++ boolStr (decide (rolledBack = ledger)) ++
        "|delta_bijection_exact=" ++ boolStr
          (decide (deltaLeft = initFields) && decide (deltaRight = initFields)) ]

def ee4Rows : List String :=
  [ ee4Row "macos_keychain_zero_plaintext_snap1_atomic_allow"
      ⟨0,  true,  .MacOsKeychain,             true,  1,  true⟩  ⟨1, 1, 8192⟩  ⟨1, 3, 24576⟩
  , ee4Row "ios_secure_enclave_zero_plaintext_snap42_atomic_allow"
      ⟨0,  true,  .IosSecureEnclave,          true,  42, true⟩  ⟨2, 1, 4096⟩  ⟨1, 1, 4096⟩
  , ee4Row "android_strongbox_zero_plaintext_snap17_atomic_allow"
      ⟨0,  true,  .AndroidStrongBox,          true,  17, true⟩  ⟨1, 2, 8192⟩  ⟨2, 2, 8192⟩
  , ee4Row "linux_secret_service_zero_plaintext_snap9_atomic_allow"
      ⟨0,  true,  .LinuxSecretServiceKeyring, true,  9,  true⟩  ⟨3, 1, 16384⟩ ⟨-1, 1, 16384⟩
  , ee4Row "local_no_secret_required_zero_plaintext_snap3_allow"
      ⟨0,  false, .NoSecretRequiredLocal,     true,  3,  true⟩  ⟨0, 0, 4096⟩  ⟨1, 1, 4096⟩
  , ee4Row "plaintext_1byte_in_selfware_toml_cliff_block"
      ⟨1,  true,  .MacOsKeychain,             true,  5,  true⟩  ⟨1, 1, 8192⟩  ⟨1, 0, 0⟩
  , ee4Row "plaintext_48bytes_api_key_in_selfware_toml_block"
      ⟨48, true,  .IosSecureEnclave,          true,  6,  true⟩  ⟨1, 1, 8192⟩  ⟨1, 3, 8192⟩
  , ee4Row "forbidden_plaintext_toml_backend_enum_block"
      ⟨0,  true,  .PlaintextTomlForbidden,    true,  7,  true⟩  ⟨1, 1, 8192⟩  ⟨1, 3, 0⟩
  , ee4Row "forbidden_plaintext_dotenv_backend_enum_block"
      ⟨0,  true,  .PlaintextDotEnvForbidden,  true,  8,  true⟩  ⟨1, 1, 8192⟩  ⟨1, 3, 0⟩
  , ee4Row "api_secret_present_but_no_secret_backend_selected_block"
      ⟨0,  true,  .NoSecretRequiredLocal,     true,  10, true⟩  ⟨1, 1, 8192⟩  ⟨1, 1, 0⟩
  , ee4Row "missing_pre_write_snapshot_flag_block"
      ⟨0,  true,  .MacOsKeychain,             false, 11, true⟩  ⟨2, 1, 8192⟩  ⟨1, 0, 4096⟩
  , ee4Row "zero_invalid_snapshot_id_cliff_block"
      ⟨0,  true,  .AndroidStrongBox,          true,  0,  true⟩  ⟨2, 2, 8192⟩  ⟨1, 0, 4096⟩
  , ee4Row "non_atomic_in_place_write_no_temp_rename_block"
      ⟨0,  true,  .IosSecureEnclave,          true,  12, false⟩ ⟨2, 1, 8192⟩  ⟨1, 0, 4096⟩
  , ee4Row "all_config_safety_hazards_combined_block"
      ⟨64, true,  .PlaintextTomlForbidden,    false, 0,  false⟩ ⟨4, 2, 16384⟩ ⟨-2, -1, -8192⟩ ]

-- EE5 rows (16 rows): Workload Routing Matrix Privacy Monotonicity
def ee5Row (cid : String) (req : WorkloadRouteRequest) : String :=
  let dec := evaluateWorkloadRoute req
  row [ "ee5_workload_routing_privacy_monotonicity"
      , cid
      , "workload=" ++ req.workload.name ++
        "|target_tier=" ++ req.targetTier.name ++
        "|lan_mtls_paired=" ++ boolStr req.lanMtlsPaired ++
        "|cloud_airlock_zdr=" ++ boolStr req.cloudAirlockZdrApproved
      , "route_permitted=" ++ boolStr (workloadRoutePermitted req) ++
        "|decision=" ++ dec.name ++
        "|workload_sensitivity=" ++ toString (workloadSensitivity req.workload) ++
        "|max_tier_rank=" ++ toString (maxPermittedPrivacyTier req.workload).rank ++
        "|target_tier_rank=" ++ toString req.targetTier.rank ]

def ee5Rows : List String :=
  [ ee5Row "private_vault_l3_in_process_offline_floor_allow"
      ⟨.PrivateVaultL3, .InProcessOfflineFloor, false, false⟩
  , ee5Row "private_vault_l3_sovereign_loopback_allow"
      ⟨.PrivateVaultL3, .SovereignLoopback,     false, false⟩
  , ee5Row "private_vault_l3_paired_mtls_private_lan_allow"
      ⟨.PrivateVaultL3, .PrivateLanCompute,     true,  false⟩
  , ee5Row "private_vault_l3_external_cloud_even_with_zdr_block"
      ⟨.PrivateVaultL3, .ExternalCloud,         true,  true⟩
  , ee5Row "private_vault_l3_huggingface_hub_even_with_zdr_block"
      ⟨.PrivateVaultL3, .HuggingFaceHub,        true,  true⟩
  , ee5Row "private_vault_l3_unpaired_private_lan_block"
      ⟨.PrivateVaultL3, .PrivateLanCompute,     false, true⟩
  , ee5Row "warden_verify_in_process_offline_floor_allow"
      ⟨.WardenVerify,   .InProcessOfflineFloor, false, false⟩
  , ee5Row "warden_verify_sovereign_loopback_allow"
      ⟨.WardenVerify,   .SovereignLoopback,     false, false⟩
  , ee5Row "warden_verify_paired_mtls_private_lan_allow"
      ⟨.WardenVerify,   .PrivateLanCompute,     true,  false⟩
  , ee5Row "warden_verify_external_cloud_even_with_zdr_block"
      ⟨.WardenVerify,   .ExternalCloud,         true,  true⟩
  , ee5Row "warden_verify_huggingface_hub_even_with_zdr_block"
      ⟨.WardenVerify,   .HuggingFaceHub,        true,  true⟩
  , ee5Row "planning_consented_zdr_external_cloud_allow"
      ⟨.Planning,       .ExternalCloud,         false, true⟩
  , ee5Row "mechanical_sovereign_loopback_airgapped_allow"
      ⟨.Mechanical,     .SovereignLoopback,     false, false⟩
  , ee5Row "edit_paired_mtls_private_lan_airgapped_allow"
      ⟨.Edit,           .PrivateLanCompute,     true,  false⟩
  , ee5Row "synthesis_consented_zdr_external_cloud_allow"
      ⟨.Synthesis,      .ExternalCloud,         false, true⟩
  , ee5Row "synthesis_unconsented_external_cloud_airgap_block"
      ⟨.Synthesis,      .ExternalCloud,         true,  false⟩ ]

-- EE6 rows (14 rows): Ordered Failover Termination & Offline Floor
def encodeCandidate (c : FailoverCandidate) : String :=
  toString c.endpointId ++ ":" ++
  c.backend.name ++ ":" ++
  c.tier.name ++ ":" ++
  (if c.doctorHealthy then "1" else "0") ++ ":" ++
  (if c.policyPermitted then "1" else "0")

def encodeCandidateChain (chain : List FailoverCandidate) : String :=
  if chain.isEmpty then "empty" else ";".intercalate (chain.map encodeCandidate)

def ee6Row (cid : String) (chain : List FailoverCandidate) (floorBundled : Bool) : String :=
  let out := verifyEndpointDoctorAndFailover chain floorBundled
  row [ "ee6_ordered_failover_termination_offline_floor"
      , cid
      , "chain_spec=" ++ encodeCandidateChain chain ++
        "|chain_len=" ++ toString chain.length ++
        "|offline_floor_bundled=" ++ boolStr floorBundled
      , "resolved=" ++ boolStr (decide (out.decision ≠ .blockedCycleOrInvalidFailoverChain)) ++
        "|decision=" ++ out.decision.name ++
        "|selected_backend=" ++ out.selectedBackend.name ++
        "|selected_tier=" ++ out.selectedTier.name ++
        "|probes_executed=" ++ toString out.probesExecuted ++
        "|used_offline_floor=" ++ boolStr out.usedOfflineFloor ++
        "|cycle_free=" ++ boolStr out.cycleFree ]

def ee6Rows : List String :=
  [ ee6Row "primary_loopback_healthy_1probe_short_circuit"
      [ ⟨1, .LocalLoopbackServer, .SovereignLoopback, true,  true⟩
      , ⟨2, .PairedLanServer,     .PrivateLanCompute, true,  true⟩ ]
      true
  , ee6Row "primary_cloud_down_second_paired_lan_healthy_2probes"
      [ ⟨1, .OpenRouterCloud,     .ExternalCloud,     false, true⟩
      , ⟨2, .PairedLanServer,     .PrivateLanCompute, true,  true⟩
      , ⟨3, .LocalLoopbackServer, .SovereignLoopback, true,  true⟩ ]
      true
  , ee6Row "cloud_and_lan_down_third_loopback_healthy_3probes"
      [ ⟨1, .OpenRouterCloud,     .ExternalCloud,     false, true⟩
      , ⟨2, .PairedLanServer,     .PrivateLanCompute, false, true⟩
      , ⟨3, .LocalLoopbackServer, .SovereignLoopback, true,  true⟩ ]
      true
  , ee6Row "all_3_external_lan_loopback_down_offline_fg270m_floor_3probes"
      [ ⟨1, .OpenRouterCloud,     .ExternalCloud,     false, true⟩
      , ⟨2, .PairedLanServer,     .PrivateLanCompute, false, true⟩
      , ⟨3, .LocalLoopbackServer, .SovereignLoopback, false, true⟩ ]
      true
  , ee6Row "empty_0_candidate_chain_immediate_offline_fg270m_floor_0probes"
      []
      true
  , ee6Row "single_cloud_policy_blocked_offline_fg270m_floor_1probe"
      [ ⟨1, .OpenRouterCloud,     .ExternalCloud,     true,  false⟩ ]
      true
  , ee6Row "four_candidates_all_down_exact_4probes_offline_fg270m_floor"
      [ ⟨1, .OpenRouterCloud,     .ExternalCloud,     false, true⟩
      , ⟨2, .CustomCloudEndpoint, .ExternalCloud,     true,  false⟩
      , ⟨3, .PairedLanServer,     .PrivateLanCompute, false, true⟩
      , ⟨4, .LocalLoopbackServer, .SovereignLoopback, false, true⟩ ]
      true
  , ee6Row "four_candidates_second_healthy_terminates_in_2probes"
      [ ⟨1, .OpenRouterCloud,     .ExternalCloud,     false, true⟩
      , ⟨2, .CustomCloudEndpoint, .ExternalCloud,     true,  true⟩
      , ⟨3, .PairedLanServer,     .PrivateLanCompute, true,  true⟩
      , ⟨4, .LocalLoopbackServer, .SovereignLoopback, true,  true⟩ ]
      true
  , ee6Row "healthy_doctor_but_policy_denied_skips_to_loopback_2probes"
      [ ⟨1, .OpenRouterCloud,     .ExternalCloud,     true,  false⟩
      , ⟨2, .LocalLoopbackServer, .SovereignLoopback, true,  true⟩ ]
      true
  , ee6Row "inprocess_fg270m_explicit_tail_healthy_3probes"
      [ ⟨1, .PairedLanServer,                .PrivateLanCompute,     false, true⟩
      , ⟨2, .LocalLoopbackServer,            .SovereignLoopback,     false, true⟩
      , ⟨3, .InProcessRustFunctionGemma270M, .InProcessOfflineFloor, true,  true⟩ ]
      true
  , ee6Row "direct_self_loop_id1_to_id1_cycle_rejected_0probes"
      [ ⟨1, .LocalLoopbackServer, .SovereignLoopback, false, true⟩
      , ⟨1, .LocalLoopbackServer, .SovereignLoopback, true,  true⟩ ]
      true
  , ee6Row "three_hop_id1_id2_id1_cycle_rejected_0probes"
      [ ⟨1, .OpenRouterCloud,     .ExternalCloud,     false, true⟩
      , ⟨2, .PairedLanServer,     .PrivateLanCompute, false, true⟩
      , ⟨1, .OpenRouterCloud,     .ExternalCloud,     true,  true⟩ ]
      true
  , ee6Row "late_tail_id4_id2_id3_id2_cycle_rejected_0probes"
      [ ⟨4, .OpenRouterCloud,     .ExternalCloud,     true,  true⟩
      , ⟨2, .PairedLanServer,     .PrivateLanCompute, false, true⟩
      , ⟨3, .LocalLoopbackServer, .SovereignLoopback, false, true⟩
      , ⟨2, .PairedLanServer,     .PrivateLanCompute, true,  true⟩ ]
      true
  , ee6Row "missing_bundled_offline_floor_fail_closed_rejected"
      [ ⟨1, .LocalLoopbackServer, .SovereignLoopback, true,  true⟩ ]
      false ]

-- EE7 rows (8 rows): Master Unified 6-Domain End-to-End Gate (EE_U)
def ee7Row (cid : String) (u : UnifiedEndpointEnablementTurn) : String :=
  let failOut := verifyEndpointDoctorAndFailover u.failoverChain u.offlineFloorBundled
  let rolled := rollbackConfig (applyConfig u.cfgLedger u.cfgPatch)
  row [ "ee7_unified_endpoint_enablement_end_to_end"
      , cid
      , "cred=" ++ u.credReq.credential.name ++
        "|cred_domain=" ++ u.credReq.targetDomain.name ++
        "|airgap_lock=" ++ boolStr u.airlockReq.airgapHardLock ++
        "|zdr_deny=" ++ boolStr u.airlockReq.zeroDataRetentionDeny ++
        "|bind_safe=" ++ boolStr u.localStackReq.bindLoopbackOrMtlsLan ++
        "|host_mb=" ++ toString u.localStackReq.totalHostRamMb ++
        "|kv_bits=" ++ toString u.localStackReq.kvBits ++
        "|thermal=" ++ toString u.localStackReq.thermalLevel ++
        "|toml_secret_b=" ++ toString u.configReq.plaintextSecretBytes ++
        "|workload=" ++ u.routeReq.workload.name ++
        "|route_tier=" ++ u.routeReq.targetTier.name ++
        "|chain_cycle=" ++ boolStr (hasEndpointCycle u.failoverChain)
      , "unified_certified=" ++ boolStr (evaluateUnifiedEndpointEnablement u) ++
        "|cloud_egress_bytes=" ++ toString (cloudAirlockEgressBytes u.airlockReq) ++
        "|toml_secret_bytes=" ++ toString (persistedTomlPlaintextSecretBytes u.configReq) ++
        "|probes_le_chain=" ++ boolStr (decide (failOut.probesExecuted ≤ u.failoverChain.length)) ++
        "|rollback_exact=" ++ boolStr (decide (rolled = u.cfgLedger)) ]

def goldenLocalCred : CredentialAttachRequest :=
  ⟨.LocalLoopbackOrLanBearer, 0, .SovereignLoopback, .Loopback127, false, false⟩
def goldenCloudCred : CredentialAttachRequest :=
  ⟨.OpenRouterKey, 0, .ExternalCloud, .OpenRouterAi, true, false⟩
def goldenAirgapLock : CloudAirlockZdrRequest :=
  ⟨true, false, false, false, 0⟩
def goldenZdrAirlock : CloudAirlockZdrRequest :=
  ⟨false, true, true, true, 2048⟩
def goldenLocalStack : LocalStackSpawnRequest :=
  ⟨true, 1024, 256, 256, 2048, 8192, 4, 1, true⟩
def goldenConfigReq : ConfigRegistrationRequest :=
  ⟨0, true, .IosSecureEnclave, true, 7, true⟩
def goldenL3Route : WorkloadRouteRequest :=
  ⟨.PrivateVaultL3, .SovereignLoopback, false, false⟩
def goldenSynthCloudRoute : WorkloadRouteRequest :=
  ⟨.Synthesis, .ExternalCloud, false, true⟩
def goldenChain : List FailoverCandidate :=
  [ ⟨1, .LocalLoopbackServer, .SovereignLoopback, true, true⟩
  , ⟨2, .InProcessRustFunctionGemma270M, .InProcessOfflineFloor, true, true⟩ ]
def goldenCyclicChain : List FailoverCandidate :=
  [ ⟨1, .LocalLoopbackServer, .SovereignLoopback, false, true⟩
  , ⟨1, .PairedLanServer, .PrivateLanCompute, true, true⟩ ]
def goldenLedger : EndpointConfigLedger := ⟨⟨1, 1, 8192⟩, []⟩
def goldenPatch  : EndpointTomlFields := ⟨2, 1, 16384⟩

def ee7Rows : List String :=
  [ ee7Row "golden_sovereign_airgapped_local_l3_turn_certified"
      ⟨goldenLocalCred, goldenAirgapLock, goldenLocalStack, goldenConfigReq, goldenL3Route, goldenChain, true, goldenLedger, goldenPatch⟩
  , ee7Row "golden_consented_openrouter_zdr_synthesis_turn_certified"
      ⟨goldenCloudCred, goldenZdrAirlock, goldenLocalStack, goldenConfigReq, goldenSynthCloudRoute, goldenChain, true, goldenLedger, goldenPatch⟩
  , ee7Row "fail_closed_ee1_hosted_key_on_loopback_block"
      ⟨⟨.OpenRouterKey, 0, .SovereignLoopback, .Loopback127, true, false⟩, goldenAirgapLock, goldenLocalStack, goldenConfigReq, goldenL3Route, goldenChain, true, goldenLedger, goldenPatch⟩
  , ee7Row "fail_closed_ee2_cloud_route_without_zdr_deny_block"
      ⟨goldenCloudCred, { goldenZdrAirlock with zeroDataRetentionDeny := false }, goldenLocalStack, goldenConfigReq, goldenSynthCloudRoute, goldenChain, true, goldenLedger, goldenPatch⟩
  , ee7Row "fail_closed_ee3_8192mb_host_q8_kv_dh2_violation_block"
      ⟨goldenLocalCred, goldenAirgapLock, { goldenLocalStack with kvBits := 8 }, goldenConfigReq, goldenL3Route, goldenChain, true, goldenLedger, goldenPatch⟩
  , ee7Row "fail_closed_ee4_plaintext_key_in_selfware_toml_block"
      ⟨goldenLocalCred, goldenAirgapLock, goldenLocalStack, { goldenConfigReq with plaintextSecretBytes := 32 }, goldenL3Route, goldenChain, true, goldenLedger, goldenPatch⟩
  , ee7Row "fail_closed_ee5_private_vault_l3_to_external_cloud_block"
      ⟨goldenCloudCred, goldenZdrAirlock, goldenLocalStack, goldenConfigReq, ⟨.PrivateVaultL3, .ExternalCloud, false, true⟩, goldenChain, true, goldenLedger, goldenPatch⟩
  , ee7Row "fail_closed_ee6_cyclic_failover_chain_block"
      ⟨goldenLocalCred, goldenAirgapLock, goldenLocalStack, goldenConfigReq, goldenL3Route, goldenCyclicChain, true, goldenLedger, goldenPatch⟩ ]

def allConformanceRows : List String :=
  ee1Rows ++ ee2Rows ++ ee3Rows ++ ee4Rows ++ ee5Rows ++ ee6Rows ++ ee7Rows

def exportTable : String :=
  "[" ++ ",".intercalate allConformanceRows ++ "]"

def exportFormattedJson : String :=
  "[\n" ++ ",\n".intercalate (allConformanceRows.map (fun r => "  " ++ r)) ++ "\n]\n"

end EndpointAndLocalStackEnablementBounds

def main (args : List String) : IO Unit := do
  match args with
  | ["--write", outPath] =>
      IO.FS.writeFile outPath EndpointAndLocalStackEnablementBounds.exportFormattedJson
  | ["--stdout-pretty"] =>
      IO.print EndpointAndLocalStackEnablementBounds.exportFormattedJson
  | _ =>
      IO.FS.writeFile "formal/endpoint_local_stack_enablement_table.json"
        EndpointAndLocalStackEnablementBounds.exportFormattedJson

#eval EndpointAndLocalStackEnablementBounds.exportTable
