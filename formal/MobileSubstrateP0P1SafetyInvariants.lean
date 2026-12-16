/-
  selfware mobile Model #37 (Mobile Model #26): Mobile Substrate P0/P1 Security &
  Lifecycle Invariants —
  `MS1` (`P0 #1`: FFI Callback Lock-Release & `Arc`-Handle Deferred-Drop Safety),
  `MS2` (`P0 #2`: Authoritative Air-Gap Policy, Hard-Lock Quiescence & Honest Zero-Egress Badge),
  `MS3` (`P0 #3`: Transactional, Nonce-Bound, Hardware-Attested Remote Approval),
  `MS4` (`P0 #4`: Resolved-IP Pinned & Authenticated LAN / Tailscale Control Channel),
  `MS5` (`P1 #5` & `P1 #6`: Lock-Free Lifecycle Preemption, JNI Cancel Propagation & Thermal Bounds),
  `MS6` (`P1 #7`: FD-Bound `O_NOFOLLOW` Verify-and-Load & Multi-Snapshot Vault CAS Recovery),
  `MS7` (`P1 #8`: Fail-Closed Security Decoders, `NeuralLiveReady` FD Gate & Triple State Fencing),
  `MS8` (`P1 #9`: Artifact-Hash-Bound `.apk` / `androidTest.apk` / `.ipa` / `.xcframework` Release Evidence),
  and `MS_U` (Master Unified 8-Family Soundness & Single-Pillar Fail-Closed Dominance) —
  Core Lean 4 only (no Mathlib, zero proof escape hatches; every theorem is constructively
  proved in the Lean 4 kernel).

  Check with:
    `lean formal/MobileSubstrateP0P1SafetyInvariants.lean`
    `lean --run formal/MobileSubstrateP0P1SafetyInvariants.lean --write formal/mobile_substrate_p0p1_safety_table.json`

  What is proved (76 constructive theorems across 8 decidable security families + master MS_U):
  * MS1 (P0 #1 — FFI Callback & `Arc`-Handle Deferred-Drop Safety — 9 theorems):
         Foreign callback dispatch requires `stateMutexHeld = false`, live allocation,
         `destroying = false`, and `activeOps > 0`; `activeOps > 0 -> isHandleMemoryLive = true`
         (use-after-free impossible); re-entrant self-destroy (`callerInActiveCallback = true`)
         sets `destroying = true` and skips self-join (`waitForDrain = false`), guaranteeing
         zero self-deadlock and deterministic cleanup when `activeOps` drops to `0`.
  * MS2 (P0 #2 — Authoritative Air-Gap Policy & Transfer Quiescence — 9 theorems):
         When `privacyMode = .SovereignDeviceOnly` and `downloadWindowUnlocked = false`,
         `authorizeEgress` returns `.Denied` for every `EgressPurpose` including
         `VerifiedModelDownload`; engaging Air-Gap Hard Lock signals cancellation to all `k`
         active transfers and reaches `QuiescentLocked` iff `activeTransfers = 0`; whole-app
         zero-egress badge is `VerifiedZero` iff `coreCloudBytes = 0 /\ osSocketState = .MeasuredZero`.
  * MS3 (P0 #3 — Transactional, Nonce-Bound, Hardware-Attested Remote Approval — 9 theorems):
         `Pending -> Approved` holds iff `isPreviewSandbox = false /\ serverNonceValid = true /\
         hardwareEnclaveSigned = true /\ softwareSeedInjected = false /\
         payloadSha256Matches = true /\ serverHttp2xxAuthenticated = true`;
         `signatureOpt = none -> approvalRemoved = false /\ status != .Approved`
         (eliminating the nil-signature "Approved once" queue-pop bug).
  * MS4 (P0 #4 — Resolved-IP Pinned & Authenticated LAN Control Channel — 9 theorems):
         Hostname suffix (`.local`, `.lan`, `.ts.net`) alone is insufficient: authorization
         requires `redirectsFollowed = 0`, `resolvedIps.length > 0`, every `ip in resolvedIps`
         in `RFC1918 U Loopback U (TailscaleCGNAT \ {100.100.100.200})`, pinned dialer socket,
         verified mutual session transcript MAC, and staged `payloadSha256` equality.
  * MS5 (P1 #5 & P1 #6 — Lock-Free Lifecycle Preemption, JNI Cancel & Thermal Bounds — 9 theorems):
         Urgent lifecycle (`Background` / `Terminating`) or JNI callback returning `false`
         (`jniKeepGoing = false \/ jniExceptionPending = true`) sets `cancelFlagAfter = true`
         without acquiring `state_mutex` (`acquiredStateMutexToSignal = false`), halts decode
         within `<= 1` token step (`0` steps on JNI cancel), never commits partial vault state,
         and monotonically tightens `effectiveMaxContext` and `effectiveLoopDepth` across
         `Nominal -> Fair -> Serious -> Critical`.
  * MS6 (P1 #7 — FD-Bound `O_NOFOLLOW` Verify-and-Load & Vault CAS / Snapshot Recovery — 9 theorems):
         Binding loader `(dev, ino, fdGeneration)` to verifier `(dev, ino, fdGeneration)` with
         `O_NOFOLLOW` makes post-verify path swap unobservable (`loadedDigest = verifiedDigest`);
         vault CAS (`expectedRev = currentRev`) eliminates concurrent lost updates; descending
         multi-snapshot recovery `vN..v1` constructively selects `max { k | intact(v_k) }`.
  * MS7 (P1 #8 — Fail-Closed Security Decoders & `(opGen, appId, baseVersion)` Fencing — 9 theorems):
         Missing security, egress, or preflight fields map to `UnknownBlocked` (never `Safe`
         or `0 B`); `NeuralLiveReady` requires `routerFdVerified = true`; async completion
         commits iff `(c.opGen = activeGen /\ c.appId = activeApp /\ c.baseVersion = activeVersion)`.
  * MS8 (P1 #9 — Artifact-Hash-Bound Release & CI Evidence — 9 theorems):
         Release sign-off requires non-zero matching SHA-256 bindings between executed test
         receipts and staged `.apk`, `androidTest.apk`, `.ipa`, and `.xcframework` artifacts.
  * MS_U (Master Unified 8-Family Soundness & Fail-Closed Dominance — 4 theorems):
         Simultaneous satisfaction of all 9 invariants across `MS1..MS8`, lifecycle + re-entrant
         callback resilience, and single-pillar fail-closed dominance.
-/

namespace MobileSubstrateP0P1SafetyInvariants

/-! ## `MS1` (`P0 #1`) — FFI Callback & `Arc`-Handle Deferred-Drop Safety -/

/-- Runtime `Arc`-backed FFI substrate handle lifecycle state (`MS1`). -/
structure FfiArcHandleState where
  handleAllocated : Bool
  handleRefHeld : Bool
  destroying : Bool
  activeOps : Nat
  stateMutexHeld : Bool
  deriving DecidableEq, Repr

/-- Strong `Arc` reference count: `1` live owner ref while held and not destroying, plus `activeOps`. -/
def arcStrongCount (s : FfiArcHandleState) : Nat :=
  (if s.handleRefHeld && !s.destroying then 1 else 0) + s.activeOps

/-- Backing substrate memory is live iff allocated and `arcStrongCount s > 0`. -/
def isHandleMemoryLive (s : FfiArcHandleState) : Bool :=
  s.handleAllocated && decide (0 < arcStrongCount s)

/-- True iff the allocated handle has finished deferred drop (`destroying` and `0` strong refs). -/
def isHandleDeterministicallyReclaimed (s : FfiArcHandleState) : Bool :=
  s.handleAllocated && s.destroying && decide (s.activeOps = 0) && !isHandleMemoryLive s

/-- Typed precondition verdict before invoking any foreign Swift/Kotlin/JNI callback (`MS1`). -/
inductive ForeignCallbackDecision where
  | CallbackDispatchedLockFree
  | BlockedMutexHeldDeadlockHazard
  | BlockedHandleDestroyingOrInactive
  deriving DecidableEq, Repr

/-- Canonical wire identifier for `ForeignCallbackDecision`. -/
def ForeignCallbackDecision.name : ForeignCallbackDecision → String
  | .CallbackDispatchedLockFree        => "callback_dispatched_lock_free"
  | .BlockedMutexHeldDeadlockHazard    => "blocked_mutex_held_deadlock_hazard"
  | .BlockedHandleDestroyingOrInactive => "blocked_handle_destroying_or_inactive"

/-- Foreign callback precondition evaluator (`MS1`):
    Requires `stateMutexHeld = false` (mutex released before crossing FFI boundary),
    live allocation, `destroying = false`, and an acquired `Arc` operation guard (`0 < activeOps`). -/
def evaluateForeignCallbackPrecondition (s : FfiArcHandleState) : ForeignCallbackDecision :=
  if s.stateMutexHeld then
    .BlockedMutexHeldDeadlockHazard
  else if s.handleAllocated && !s.destroying && decide (0 < s.activeOps) then
    .CallbackDispatchedLockFree
  else
    .BlockedHandleDestroyingOrInactive

/-- Deferred-drop destroy plan computed when FFI caller invokes `destroy_handle` (`MS1`). -/
structure DestroyPlan where
  nextState : FfiArcHandleState
  waitForDrain : Bool
  selfDeadlockPossible : Bool
  memoryLiveNow : Bool
  reclaimedImmediately : Bool
  deriving DecidableEq, Repr

/-- Plan FFI handle destruction (`MS1`):
    Marks `destroying = true` and drops external `handleRefHeld := false`.
    When `callerInActiveCallback = true` (re-entrant self-destroy from inside an active callback)
    or `stateMutexHeld = true`, skips synchronous join (`waitForDrain = false`), eliminating
    self-deadlock while keeping `Arc` memory live until `activeOps` drains to `0`. -/
def planHandleDestroy (s : FfiArcHandleState) (callerInActiveCallback : Bool) : DestroyPlan :=
  let next : FfiArcHandleState :=
    { s with handleRefHeld := false, destroying := true }
  let waitDrain : Bool :=
    !callerInActiveCallback && !s.stateMutexHeld && decide (0 < next.activeOps)
  let deadlock : Bool := callerInActiveCallback && waitDrain
  { nextState            := next
    waitForDrain         := waitDrain
    selfDeadlockPossible := deadlock
    memoryLiveNow        := isHandleMemoryLive next
    reclaimedImmediately := isHandleDeterministicallyReclaimed next }

/-- Drop one in-flight `Arc` operation guard upon callback/worker completion. -/
def completeActiveOp (s : FfiArcHandleState) : FfiArcHandleState :=
  { s with activeOps := s.activeOps - 1 }

/-- Drain all remaining in-flight `Arc` operation guards to `0`. -/
def drainAllActiveOps (s : FfiArcHandleState) : FfiArcHandleState :=
  { s with activeOps := 0 }

/-- MS1a (Exact Foreign Callback Dispatch Biconditional):
    `evaluateForeignCallbackPrecondition s = .CallbackDispatchedLockFree` iff
    `stateMutexHeld = false`, `handleAllocated = true`, `destroying = false`, and `0 < activeOps`. -/
theorem ms1_foreign_callback_dispatched_iff (s : FfiArcHandleState) :
    evaluateForeignCallbackPrecondition s = .CallbackDispatchedLockFree ↔
      (s.stateMutexHeld = false ∧
       s.handleAllocated = true ∧
       s.destroying = false ∧
       0 < s.activeOps) := by
  rcases s with ⟨alloc, refH, dest, ops, mtx⟩
  unfold evaluateForeignCallbackPrecondition
  cases mtx <;> cases alloc <;> cases dest <;> by_cases hO : 0 < ops <;> simp [hO]

/-- MS1b (Foreign Callback Invocation Strictly Forbids Holding `state_mutex`):
    Holding `stateMutexHeld = true` unconditionally blocks foreign callback dispatch. -/
theorem ms1_foreign_callback_requires_state_mutex_unheld
    (s : FfiArcHandleState)
    (hHeld : s.stateMutexHeld = true) :
    evaluateForeignCallbackPrecondition s = .BlockedMutexHeldDeadlockHazard := by
  unfold evaluateForeignCallbackPrecondition
  simp [hHeld]

/-- MS1c (`Arc` Active-Operation Reference Count Liveness Invariant — No Use-After-Free):
    Whenever `handleAllocated = true` and `activeOps > 0`, `isHandleMemoryLive s = true`
    regardless of `destroying` or `handleRefHeld`. -/
theorem ms1_active_ops_positive_guarantees_memory_live
    (s : FfiArcHandleState)
    (hAlloc : s.handleAllocated = true)
    (hOps : 0 < s.activeOps) :
    isHandleMemoryLive s = true := by
  unfold isHandleMemoryLive arcStrongCount
  cases (s.handleRefHeld && !s.destroying) <;> simp [hAlloc] <;> omega

/-- MS1d (Re-Entrant Self-Destroy Keeps Memory Live While Callback Guard In-Flight):
    Calling `planHandleDestroy s true` from inside an active callback (`0 < s.activeOps`)
    keeps `memoryLiveNow = true`, preventing callback use-after-free. -/
theorem ms1_reentrant_destroy_preserves_memory_live_while_callback_inflight
    (s : FfiArcHandleState)
    (hAlloc : s.handleAllocated = true)
    (hOps : 0 < s.activeOps) :
    (planHandleDestroy s true).memoryLiveNow = true := by
  unfold planHandleDestroy
  simp only
  exact ms1_active_ops_positive_guarantees_memory_live
    { s with handleRefHeld := false, destroying := true } hAlloc hOps

/-- MS1e (Re-Entrant Self-Destroy Sets `destroying`, Skips Self-Join & Eliminates Self-Deadlock):
    When `callerInActiveCallback = true`, `planHandleDestroy` sets `destroying = true`,
    `waitForDrain = false`, and `selfDeadlockPossible = false`. -/
theorem ms1_reentrant_self_destroy_sets_destroying_skips_join_zero_deadlock
    (s : FfiArcHandleState) :
    let p := planHandleDestroy s true
    p.nextState.destroying = true ∧
    p.waitForDrain = false ∧
    p.selfDeadlockPossible = false := by
  unfold planHandleDestroy
  simp

/-- MS1f (Universal Zero Self-Deadlock Across Re-Entrant and External Callers):
    `selfDeadlockPossible` is `false` for every handle state and every caller context. -/
theorem ms1_destroy_never_self_deadlocks_for_any_caller
    (s : FfiArcHandleState) (callerInCb : Bool) :
    (planHandleDestroy s callerInCb).selfDeadlockPossible = false := by
  unfold planHandleDestroy
  cases callerInCb <;> simp

/-- MS1g (Final Active-Callback `Arc` Guard Drop Triggers Deterministic Memory Cleanup):
    When a single active callback (`activeOps = 1`) performs re-entrant self-destroy and
    then exits (`completeActiveOp`), `activeOps` reaches `0`, `arcStrongCount` reaches `0`,
    `isHandleMemoryLive` becomes `false`, and deterministic reclamation completes. -/
theorem ms1_last_active_op_drop_triggers_deterministic_cleanup
    (s : FfiArcHandleState)
    (hAlloc : s.handleAllocated = true)
    (hOne : s.activeOps = 1) :
    let p := planHandleDestroy s true
    let after := completeActiveOp p.nextState
    after.destroying = true ∧
    after.activeOps = 0 ∧
    arcStrongCount after = 0 ∧
    isHandleMemoryLive after = false ∧
    isHandleDeterministicallyReclaimed after = true := by
  unfold planHandleDestroy completeActiveOp isHandleDeterministicallyReclaimed
    isHandleMemoryLive arcStrongCount
  simp [hAlloc, hOne]

/-- MS1h (Arbitrary `k` In-Flight Operations Deterministically Reclaim Upon Drain to Zero):
    For any `s` with `handleAllocated = true`, draining all `activeOps` after `planHandleDestroy`
    deterministically drops `arcStrongCount` to `0` and marks the handle reclaimed. -/
theorem ms1_arbitrary_inflight_ops_drain_to_zero_deterministic_cleanup
    (s : FfiArcHandleState) (callerInCb : Bool)
    (hAlloc : s.handleAllocated = true) :
    let drained := drainAllActiveOps (planHandleDestroy s callerInCb).nextState
    drained.destroying = true ∧
    drained.activeOps = 0 ∧
    arcStrongCount drained = 0 ∧
    isHandleMemoryLive drained = false ∧
    isHandleDeterministicallyReclaimed drained = true := by
  unfold drainAllActiveOps planHandleDestroy isHandleDeterministicallyReclaimed
    isHandleMemoryLive arcStrongCount
  simp [hAlloc]

/-- MS1i (Tombstoned `destroying = true` Handle Blocks All Subsequent Callback Dispatches):
    Once `destroying = true`, no new foreign callback can be dispatched on the handle. -/
theorem ms1_destroying_handle_rejects_new_callbacks
    (s : FfiArcHandleState)
    (hDest : s.destroying = true) :
    evaluateForeignCallbackPrecondition s ≠ .CallbackDispatchedLockFree := by
  intro hDisp
  have hAll := (ms1_foreign_callback_dispatched_iff s).mp hDisp
  rw [hDest] at hAll
  cases hAll.2.2.1


/-! ## `MS2` (`P0 #2`) — Authoritative Air-Gap Policy & Transfer Quiescence -/

/-- Substrate privacy posture governing outbound network egress (`MS2`). -/
inductive PrivacyMode where
  | SovereignDeviceOnly
  | GuidedModelWindowMode
  deriving DecidableEq, Repr

/-- Canonical wire identifier for `PrivacyMode`. -/
def PrivacyMode.name : PrivacyMode → String
  | .SovereignDeviceOnly   => "sovereign_device_only"
  | .GuidedModelWindowMode => "guided_model_window_mode"

/-- Exhaustive enumeration of candidate outbound egress purposes (`MS2`). -/
inductive EgressPurpose where
  | VerifiedModelDownload
  | CloudTelemetryUpload
  | ExternalWebhookPost
  | ThirdPartyCrashReport
  | RemoteCloudInference
  | UnpinnedHttpFetch
  deriving DecidableEq, Repr

/-- Canonical wire identifier for `EgressPurpose`. -/
def EgressPurpose.name : EgressPurpose → String
  | .VerifiedModelDownload => "verified_model_download"
  | .CloudTelemetryUpload  => "cloud_telemetry_upload"
  | .ExternalWebhookPost   => "external_webhook_post"
  | .ThirdPartyCrashReport => "third_party_crash_report"
  | .RemoteCloudInference  => "remote_cloud_inference"
  | .UnpinnedHttpFetch     => "unpinned_http_fetch"

/-- Typed outbound egress policy verdict (`MS2`). -/
inductive EgressAuthDecision where
  | PermittedPinnedDownload
  | Denied
  deriving DecidableEq, Repr

/-- Canonical wire identifier for `EgressAuthDecision`. -/
def EgressAuthDecision.name : EgressAuthDecision → String
  | .PermittedPinnedDownload => "permitted_pinned_download"
  | .Denied                  => "denied"

/-- Authoritative air-gap policy state (`MS2`). -/
structure AirGapPolicyContext where
  privacyMode : PrivacyMode
  downloadWindowUnlocked : Bool
  airGapHardLock : Bool
  pinnedSha256Verified : Bool
  deriving DecidableEq, Repr

/-- Authoritative fail-closed egress gate (`MS2`):
    Permits outbound bytes ONLY for `VerifiedModelDownload` when `airGapHardLock = false`,
    `downloadWindowUnlocked = true`, and `pinnedSha256Verified = true`.
    Whenever `privacyMode = .SovereignDeviceOnly` and `downloadWindowUnlocked = false`,
    EVERY `EgressPurpose` (including `VerifiedModelDownload`) is `Denied`. -/
def authorizeEgress (ctx : AirGapPolicyContext) (purpose : EgressPurpose) : EgressAuthDecision :=
  if !ctx.airGapHardLock &&
     ctx.downloadWindowUnlocked &&
     ctx.pinnedSha256Verified &&
     decide (purpose = .VerifiedModelDownload) then
    .PermittedPinnedDownload
  else
    .Denied

/-- Air-Gap Hard-Lock transfer drain lifecycle state (`MS2`). -/
inductive HardLockQuiescenceState where
  | UnlockedOrActive
  | CancellingDraining
  | QuiescentLocked
  deriving DecidableEq, Repr

/-- Canonical wire identifier for `HardLockQuiescenceState`. -/
def HardLockQuiescenceState.name : HardLockQuiescenceState → String
  | .UnlockedOrActive   => "unlocked_or_active"
  | .CancellingDraining => "cancelling_draining"
  | .QuiescentLocked    => "quiescent_locked"

/-- Evaluate hard-lock quiescence status given `hardLockEngaged` and remaining `activeTransfers`. -/
def evaluateHardLockQuiescence (hardLockEngaged : Bool) (activeTransfers : Nat) :
    HardLockQuiescenceState :=
  if !hardLockEngaged then
    .UnlockedOrActive
  else if decide (activeTransfers = 0) then
    .QuiescentLocked
  else
    .CancellingDraining

/-- Result of engaging Air-Gap Hard Lock across `k` active transfers (`MS2`). -/
structure HardLockEngagement where
  hardLockEngaged : Bool
  downloadWindowUnlocked : Bool
  cancelledTransferSignals : Nat
  remainingActiveTransfers : Nat
  quiescenceState : HardLockQuiescenceState
  deriving DecidableEq, Repr

/-- Engage Air-Gap Hard Lock: revokes download window, signals cancel to all `k` active transfers,
    and enters `QuiescentLocked` iff `remainingActiveTransfers = 0`. -/
def engageAirGapHardLock (activeTransfersAtLock completedDrains : Nat) : HardLockEngagement :=
  let rem := activeTransfersAtLock - completedDrains
  { hardLockEngaged          := true
    downloadWindowUnlocked   := false
    cancelledTransferSignals := activeTransfersAtLock
    remainingActiveTransfers := rem
    quiescenceState          := evaluateHardLockQuiescence true rem }

/-- OS-level whole-process socket egress measurement state (`AGENTS.md` Rule 3 & Rule 4). -/
inductive OsSocketMeasurementState where
  | MeasuredZero
  | NonZeroObserved
  | UnmeasuredOrUnavailable
  deriving DecidableEq, Repr

/-- Canonical wire identifier for `OsSocketMeasurementState`. -/
def OsSocketMeasurementState.name : OsSocketMeasurementState → String
  | .MeasuredZero            => "measured_zero"
  | .NonZeroObserved         => "nonzero_observed"
  | .UnmeasuredOrUnavailable => "unmeasured_or_unavailable"

/-- Honest whole-app zero-egress UI badge state (`AGENTS.md` Rule 3). -/
inductive ZeroEgressBadge where
  | VerifiedZero
  | EgressObservedNonZero
  | UnverifiedSocketTelemetry
  deriving DecidableEq, Repr

/-- Canonical wire identifier for `ZeroEgressBadge`. -/
def ZeroEgressBadge.name : ZeroEgressBadge → String
  | .VerifiedZero              => "verified_zero"
  | .EgressObservedNonZero     => "egress_observed_nonzero"
  | .UnverifiedSocketTelemetry => "unverified_socket_telemetry"

/-- Compute whole-app zero-egress badge (`MS2`):
    Renders `VerifiedZero` iff `coreCloudBytes = 0` AND `osSocketState = .MeasuredZero`. -/
def computeZeroEgressBadge (coreCloudBytes : Nat) (osSocketState : OsSocketMeasurementState) :
    ZeroEgressBadge :=
  if decide (coreCloudBytes = 0) && decide (osSocketState = .MeasuredZero) then
    .VerifiedZero
  else if decide (0 < coreCloudBytes) || decide (osSocketState = .NonZeroObserved) then
    .EgressObservedNonZero
  else
    .UnverifiedSocketTelemetry

/-- MS2a (`SovereignDeviceOnly` With Locked Download Window Denies Every `EgressPurpose`):
    When `privacyMode = .SovereignDeviceOnly` and `downloadWindowUnlocked = false`,
    `authorizeEgress ctx p = .Denied` for EVERY `p : EgressPurpose`. -/
theorem ms2_sovereign_locked_window_denies_every_egress_purpose
    (ctx : AirGapPolicyContext)
    (_hMode : ctx.privacyMode = .SovereignDeviceOnly)
    (hLocked : ctx.downloadWindowUnlocked = false) :
    ∀ p : EgressPurpose, authorizeEgress ctx p = .Denied := by
  intro p
  unfold authorizeEgress
  simp [hLocked]

/-- MS2b (`SovereignDeviceOnly` With Locked Window Specifically Denies `VerifiedModelDownload`):
    Even `VerifiedModelDownload` with a valid SHA-256 pin is denied when the download window is locked. -/
theorem ms2_sovereign_locked_window_denies_verified_model_download
    (hardLock pinned : Bool) :
    authorizeEgress ⟨.SovereignDeviceOnly, false, hardLock, pinned⟩ .VerifiedModelDownload = .Denied := by
  exact ms2_sovereign_locked_window_denies_every_egress_purpose
    ⟨.SovereignDeviceOnly, false, hardLock, pinned⟩ rfl rfl .VerifiedModelDownload

/-- MS2c (Exact Outbound Egress Authorization Biconditional):
    `authorizeEgress ctx p = .PermittedPinnedDownload` iff hard lock is off, download window is
    explicitly unlocked, manifest SHA-256 is pinned/verified, and `p = .VerifiedModelDownload`. -/
theorem ms2_authorize_egress_permitted_iff
    (ctx : AirGapPolicyContext) (p : EgressPurpose) :
    authorizeEgress ctx p = .PermittedPinnedDownload ↔
      (ctx.airGapHardLock = false ∧
       ctx.downloadWindowUnlocked = true ∧
       ctx.pinnedSha256Verified = true ∧
       p = .VerifiedModelDownload) := by
  unfold authorizeEgress
  cases ctx.airGapHardLock <;>
    cases ctx.downloadWindowUnlocked <;>
    cases ctx.pinnedSha256Verified <;>
    cases p <;>
    simp

/-- MS2d (Non-Download Telemetry, Crash, Webhook & Cloud Inference Unconditionally Denied):
    Every `EgressPurpose` other than `VerifiedModelDownload` is denied in all modes. -/
theorem ms2_non_download_telemetry_cloud_egress_always_denied
    (ctx : AirGapPolicyContext) (p : EgressPurpose)
    (hNonDl : p ≠ .VerifiedModelDownload) :
    authorizeEgress ctx p = .Denied := by
  unfold authorizeEgress
  simp [hNonDl]

/-- MS2e (Engaged Air-Gap Hard Lock Overrides Stale Download Window Flag):
    Whenever `airGapHardLock = true`, `authorizeEgress ctx p = .Denied` for every `p`. -/
theorem ms2_hard_lock_denies_all_egress_even_if_window_flag_stale
    (ctx : AirGapPolicyContext)
    (hHard : ctx.airGapHardLock = true) :
    ∀ p : EgressPurpose, authorizeEgress ctx p = .Denied := by
  intro p
  unfold authorizeEgress
  simp [hHard]

/-- MS2f (Engaging Air-Gap Hard Lock Signals Cancellation to All `k` Active Transfers):
    `engageAirGapHardLock k drained` revokes `downloadWindowUnlocked` and emits `k` cancel signals. -/
theorem ms2_engage_hard_lock_signals_cancel_to_all_k_transfers
    (k drained : Nat) :
    let e := engageAirGapHardLock k drained
    e.hardLockEngaged = true ∧
    e.downloadWindowUnlocked = false ∧
    e.cancelledTransferSignals = k := by
  unfold engageAirGapHardLock
  simp

/-- MS2g (Engaged Hard Lock Reaches `QuiescentLocked` Iff `activeTransfers = 0`):
    While hard lock is engaged, `QuiescentLocked` holds iff zero active transfers remain. -/
theorem ms2_hard_lock_reaches_quiescent_locked_iff_active_transfers_zero
    (activeTransfers : Nat) :
    evaluateHardLockQuiescence true activeTransfers = .QuiescentLocked ↔
      activeTransfers = 0 := by
  unfold evaluateHardLockQuiescence
  by_cases hZ : activeTransfers = 0 <;> simp [hZ]

/-- MS2h (Whole-App Zero-Egress Badge `VerifiedZero` Exact Biconditional):
    `computeZeroEgressBadge coreCloudBytes osSocketState = .VerifiedZero` iff
    `coreCloudBytes = 0 ∧ osSocketState = .MeasuredZero`. -/
theorem ms2_zero_egress_badge_verified_zero_iff
    (coreCloudBytes : Nat) (osSocketState : OsSocketMeasurementState) :
    computeZeroEgressBadge coreCloudBytes osSocketState = .VerifiedZero ↔
      (coreCloudBytes = 0 ∧ osSocketState = .MeasuredZero) := by
  unfold computeZeroEgressBadge
  by_cases hC : coreCloudBytes = 0
  · cases osSocketState <;> simp [hC]
  · have hPos : 0 < coreCloudBytes := by omega
    cases osSocketState <;> simp [hC, hPos]

/-- MS2i (Unmeasured OS Socket State Never Claims `VerifiedZero` Even With `0` Core Bytes):
    When `osSocketState = .UnmeasuredOrUnavailable`, the badge fails closed away from `VerifiedZero`. -/
theorem ms2_unmeasured_os_socket_never_claims_verified_zero
    (coreCloudBytes : Nat) :
    computeZeroEgressBadge coreCloudBytes .UnmeasuredOrUnavailable ≠ .VerifiedZero := by
  intro hV
  have hIff := (ms2_zero_egress_badge_verified_zero_iff coreCloudBytes .UnmeasuredOrUnavailable).mp hV
  cases hIff.2


/-! ## `MS3` (`P0 #3`) — Transactional, Nonce-Bound, Hardware-Attested Remote Approval -/

/-- Lifecycle states of a staged remote tool/wallet approval item (`MS3`). -/
inductive RemoteApprovalStatus where
  | Pending
  | Approved
  | RejectedSecurityViolation
  deriving DecidableEq, Repr

/-- Canonical wire identifier for `RemoteApprovalStatus`. -/
def RemoteApprovalStatus.name : RemoteApprovalStatus → String
  | .Pending                   => "pending"
  | .Approved                  => "approved"
  | .RejectedSecurityViolation => "rejected_security_violation"

/-- Candidate `Pending -> ?` remote approval submission (`MS3`). -/
structure RemoteApprovalAttempt where
  isPreviewSandbox : Bool
  serverNonceValid : Bool
  signatureOpt : Option Nat
  enclaveKeyAttested : Bool
  softwareSeedInjected : Bool
  payloadSha256Matches : Bool
  serverHttp2xxAuthenticated : Bool
  deriving DecidableEq, Repr

/-- Hardware enclave signature predicate: requires non-`none` signature bytes backed by an attested
    hardware enclave key (`Secure Enclave` / `StrongBox`). -/
def RemoteApprovalAttempt.hardwareEnclaveSigned (a : RemoteApprovalAttempt) : Bool :=
  a.signatureOpt.isSome && a.enclaveKeyAttested

/-- Transactional remote approval outcome (`MS3`). -/
structure RemoteApprovalOutcome where
  status : RemoteApprovalStatus
  approvalRemoved : Bool
  deriving DecidableEq, Repr

/-- Fail-closed transactional evaluator for a `Pending` remote approval (`MS3`):
    1. Transitions `Pending -> Approved` (and pops `approvalRemoved = true`) ONLY when
       `isPreviewSandbox = false`, `serverNonceValid = true`, `hardwareEnclaveSigned = true`,
       `softwareSeedInjected = false`, `payloadSha256Matches = true`, and
       `serverHttp2xxAuthenticated = true`.
    2. When `signatureOpt = none` (user cancelled biometric prompt or signing returned `nil`) or
       `serverHttp2xxAuthenticated = false` (transient HTTP failure) without sandbox/seed/tamper
       spoofing, retains item as `Pending` with `approvalRemoved = false` (never `"Approved once"`!).
    3. On preview sandbox, software seed injection, bad nonce, unattested key, or SHA-256 tamper,
       flags `RejectedSecurityViolation` with `approvalRemoved = false`. -/
def evaluatePendingRemoteApproval (a : RemoteApprovalAttempt) : RemoteApprovalOutcome :=
  if !a.isPreviewSandbox &&
     a.serverNonceValid &&
     a.hardwareEnclaveSigned &&
     !a.softwareSeedInjected &&
     a.payloadSha256Matches &&
     a.serverHttp2xxAuthenticated then
    { status := .Approved, approvalRemoved := true }
  else if a.isPreviewSandbox ||
          a.softwareSeedInjected ||
          !a.serverNonceValid ||
          !a.payloadSha256Matches ||
          (a.signatureOpt.isSome && !a.enclaveKeyAttested) then
    { status := .RejectedSecurityViolation, approvalRemoved := false }
  else
    { status := .Pending, approvalRemoved := false }

/-- MS3a (Exact `Pending -> Approved` Remote Approval Biconditional):
    `(evaluatePendingRemoteApproval a).status = .Approved` iff all 6 hardware-attestation,
    anti-sandbox, nonce, zero-software-seed, payload-hash, and authenticated-2xx gates hold. -/
theorem ms3_pending_to_approved_iff (a : RemoteApprovalAttempt) :
    (evaluatePendingRemoteApproval a).status = .Approved ↔
      (a.isPreviewSandbox = false ∧
       a.serverNonceValid = true ∧
       a.hardwareEnclaveSigned = true ∧
       a.softwareSeedInjected = false ∧
       a.payloadSha256Matches = true ∧
       a.serverHttp2xxAuthenticated = true) := by
  unfold evaluatePendingRemoteApproval
  constructor
  · intro hEq
    split at hEq
    · rename_i hCond
      simp only [Bool.and_eq_true, Bool.not_eq_true'] at hCond
      exact ⟨hCond.1.1.1.1.1, hCond.1.1.1.1.2, hCond.1.1.1.2, hCond.1.1.2, hCond.1.2, hCond.2⟩
    · split at hEq <;> cases hEq
  · rintro ⟨h1, h2, h3, h4, h5, h6⟩
    simp [h1, h2, h3, h4, h5, h6]

/-- MS3b (Elimination of the `nil`-Signature `"Approved once"` Bug):
    Whenever `a.signatureOpt = none`, `approvalRemoved = false` AND `status ≠ .Approved`. -/
theorem ms3_nil_signature_never_approves_or_removes_from_queue
    (a : RemoteApprovalAttempt)
    (hNil : a.signatureOpt = none) :
    (evaluatePendingRemoteApproval a).approvalRemoved = false ∧
    (evaluatePendingRemoteApproval a).status ≠ .Approved := by
  have hNoHw : a.hardwareEnclaveSigned = false := by
    unfold RemoteApprovalAttempt.hardwareEnclaveSigned
    simp [hNil]
  have hNotApp : (evaluatePendingRemoteApproval a).status ≠ .Approved := by
    intro hApp
    have h6 := (ms3_pending_to_approved_iff a).mp hApp
    rw [hNoHw] at h6
    cases h6.2.2.1
  have hNotRem : (evaluatePendingRemoteApproval a).approvalRemoved = false := by
    unfold evaluatePendingRemoteApproval
    by_cases hC1 : (!a.isPreviewSandbox && a.serverNonceValid && a.hardwareEnclaveSigned &&
        !a.softwareSeedInjected && a.payloadSha256Matches && a.serverHttp2xxAuthenticated) = true
    · simp [hNoHw] at hC1
    · simp only [hC1, Bool.false_eq_true, ↓reduceIte]
      split <;> rfl
  exact ⟨hNotRem, hNotApp⟩

/-- MS3c (UI Preview Sandbox Unconditionally Blocked From Remote Approval):
    `isPreviewSandbox = true` never transitions to `Approved` and never pops the approval queue. -/
theorem ms3_preview_sandbox_never_approves
    (a : RemoteApprovalAttempt)
    (hPrev : a.isPreviewSandbox = true) :
    (evaluatePendingRemoteApproval a).status = .RejectedSecurityViolation ∧
    (evaluatePendingRemoteApproval a).approvalRemoved = false := by
  unfold evaluatePendingRemoteApproval
  simp [hPrev]

/-- MS3d (Deterministic / Debug Software Seed Injection Unconditionally Blocked):
    `softwareSeedInjected = true` transitions to `RejectedSecurityViolation` with `approvalRemoved = false`. -/
theorem ms3_injected_software_seed_never_approves
    (a : RemoteApprovalAttempt)
    (hSeed : a.softwareSeedInjected = true) :
    (evaluatePendingRemoteApproval a).status = .RejectedSecurityViolation ∧
    (evaluatePendingRemoteApproval a).approvalRemoved = false := by
  unfold evaluatePendingRemoteApproval
  simp [hSeed]

/-- MS3e (Missing or Stale Server Challenge Nonce Blocks Remote Approval):
    `serverNonceValid = false` rejects fail-closed with `status ≠ .Approved`. -/
theorem ms3_missing_or_stale_server_nonce_never_approves
    (a : RemoteApprovalAttempt)
    (hNonce : a.serverNonceValid = false) :
    (evaluatePendingRemoteApproval a).status = .RejectedSecurityViolation ∧
    (evaluatePendingRemoteApproval a).approvalRemoved = false := by
  unfold evaluatePendingRemoteApproval
  simp [hNonce]

/-- MS3f (Staged Payload SHA-256 Mismatch Blocks Remote Approval):
    `payloadSha256Matches = false` rejects fail-closed with `status ≠ .Approved`. -/
theorem ms3_payload_sha256_mismatch_blocks_approval
    (a : RemoteApprovalAttempt)
    (hHash : a.payloadSha256Matches = false) :
    (evaluatePendingRemoteApproval a).status = .RejectedSecurityViolation ∧
    (evaluatePendingRemoteApproval a).approvalRemoved = false := by
  unfold evaluatePendingRemoteApproval
  simp [hHash]

/-- MS3g (Non-2xx or Unauthenticated Server Response Retains Queue Item Transactionally):
    `serverHttp2xxAuthenticated = false` guarantees `approvalRemoved = false` and `status ≠ .Approved`. -/
theorem ms3_non_2xx_or_unauthenticated_http_preserves_pending_queue_item
    (a : RemoteApprovalAttempt)
    (hHttp : a.serverHttp2xxAuthenticated = false) :
    (evaluatePendingRemoteApproval a).approvalRemoved = false ∧
    (evaluatePendingRemoteApproval a).status ≠ .Approved := by
  have hNotApp : (evaluatePendingRemoteApproval a).status ≠ .Approved := by
    intro hApp
    have h6 := (ms3_pending_to_approved_iff a).mp hApp
    rw [hHttp] at h6
    cases h6.2.2.2.2.2
  have hNotRem : (evaluatePendingRemoteApproval a).approvalRemoved = false := by
    unfold evaluatePendingRemoteApproval
    by_cases hC1 : (!a.isPreviewSandbox && a.serverNonceValid && a.hardwareEnclaveSigned &&
        !a.softwareSeedInjected && a.payloadSha256Matches && a.serverHttp2xxAuthenticated) = true
    · simp [hHttp] at hC1
    · simp only [hC1, Bool.false_eq_true, ↓reduceIte]
      split <;> rfl
  exact ⟨hNotRem, hNotApp⟩

/-- MS3h (Unattested Software Key Rejected Even With Non-Empty Signature Bytes):
    `enclaveKeyAttested = false` blocks `Approved` even when `signatureOpt = some sig`. -/
theorem ms3_unattested_software_key_with_nonempty_signature_still_rejected
    (a : RemoteApprovalAttempt)
    (hUnatt : a.enclaveKeyAttested = false) :
    (evaluatePendingRemoteApproval a).status ≠ .Approved ∧
    (evaluatePendingRemoteApproval a).approvalRemoved = false := by
  have hNoHw : a.hardwareEnclaveSigned = false := by
    unfold RemoteApprovalAttempt.hardwareEnclaveSigned
    simp [hUnatt]
  have hNotApp : (evaluatePendingRemoteApproval a).status ≠ .Approved := by
    intro hApp
    have h6 := (ms3_pending_to_approved_iff a).mp hApp
    rw [hNoHw] at h6
    cases h6.2.2.1
  have hNotRem : (evaluatePendingRemoteApproval a).approvalRemoved = false := by
    unfold evaluatePendingRemoteApproval
    by_cases hC1 : (!a.isPreviewSandbox && a.serverNonceValid && a.hardwareEnclaveSigned &&
        !a.softwareSeedInjected && a.payloadSha256Matches && a.serverHttp2xxAuthenticated) = true
    · simp [hNoHw] at hC1
    · simp only [hC1, Bool.false_eq_true, ↓reduceIte]
      split <;> rfl
  exact ⟨hNotApp, hNotRem⟩

/-- MS3i (Transactional Queue-Removal Biconditional):
    An approval item is removed from the pending queue iff its evaluated status is `Approved`. -/
theorem ms3_approval_removed_from_queue_iff_approved (a : RemoteApprovalAttempt) :
    (evaluatePendingRemoteApproval a).approvalRemoved = true ↔
      (evaluatePendingRemoteApproval a).status = .Approved := by
  unfold evaluatePendingRemoteApproval
  split <;> (try split) <;> simp


/-! ## `MS4` (`P0 #4`) — Resolved-IP Pinned & Authenticated LAN Control Channel -/

/-- Hostname syntactic suffix class observed before DNS/mDNS resolution (`MS4`). -/
inductive ControlHostnameSuffix where
  | DotLocal
  | DotLan
  | DotTsNet
  | RawIpLiteral
  | PublicDomain
  deriving DecidableEq, Repr

/-- Canonical wire identifier for `ControlHostnameSuffix`. -/
def ControlHostnameSuffix.name : ControlHostnameSuffix → String
  | .DotLocal     => "dot_local"
  | .DotLan       => "dot_lan"
  | .DotTsNet     => "dot_ts_net"
  | .RawIpLiteral => "raw_ip_literal"
  | .PublicDomain => "public_domain"

/-- Resolved socket address returned by system resolver prior to pinned dialing (`MS4`). -/
inductive ResolvedControlIp where
  | ipv4 (o1 o2 o3 o4 : Nat)
  | ipv6Loopback
  | ipv6PublicOrUnpinned
  deriving DecidableEq, Repr

/-- Canonical wire encoding for `ResolvedControlIp`. -/
def ResolvedControlIp.wire : ResolvedControlIp → String
  | .ipv4 o1 o2 o3 o4     => toString o1 ++ "." ++ toString o2 ++ "." ++ toString o3 ++ "." ++ toString o4
  | .ipv6Loopback         => "v6_loopback"
  | .ipv6PublicOrUnpinned => "v6_public"

/-- Exact subnet membership predicate for `RFC1918 ∪ Loopback ∪ (TailscaleCGNAT \ {100.100.100.200})`:
    - IPv4 Loopback: `127.0.0.0/8`
    - IPv4 RFC1918: `10.0.0.0/8`, `172.16.0.0/12`, `192.168.0.0/16`
    - IPv4 Tailscale CGNAT: `100.64.0.0/10` (`100.64..127.x.y`) EXCLUDING `100.100.100.200` (quad100 DNS/metadata)
    - IPv6 Loopback: `::1` -/
def isAllowedLanOrTailscaleControlIp : ResolvedControlIp → Bool
  | .ipv4 o1 o2 o3 o4 =>
      if decide (255 < o1) || decide (255 < o2) || decide (255 < o3) || decide (255 < o4) then
        false
      else if decide (o1 = 127) then
        true
      else if decide (o1 = 10) then
        true
      else if decide (o1 = 172) && decide (16 ≤ o2) && decide (o2 ≤ 31) then
        true
      else if decide (o1 = 192) && decide (o2 = 168) then
        true
      else if decide (o1 = 100) && decide (64 ≤ o2) && decide (o2 ≤ 127) then
        !(decide (o2 = 100) && decide (o3 = 100) && decide (o4 = 200))
      else
        false
  | .ipv6Loopback => true
  | .ipv6PublicOrUnpinned => false

/-- Candidate LAN / Tailscale remote control channel request (`MS4`). -/
structure LanControlChannelRequest where
  hostnameSuffix : ControlHostnameSuffix
  redirectsFollowed : Nat
  resolvedIps : List ResolvedControlIp
  dialerPinnedToResolvedIps : Bool
  mutualTranscriptMacVerified : Bool
  stagedPayloadSha256 : Nat
  wirePayloadSha256 : Nat
  deriving DecidableEq, Repr

/-- Typed authorization decision for `MS4`. -/
inductive LanControlDecision where
  | AuthorizedPinnedControlChannel
  | DeniedControlChannel
  deriving DecidableEq, Repr

/-- Canonical wire identifier for `LanControlDecision`. -/
def LanControlDecision.name : LanControlDecision → String
  | .AuthorizedPinnedControlChannel => "authorized_pinned_control_channel"
  | .DeniedControlChannel           => "denied_control_channel"

/-- Fail-closed LAN / Tailscale control channel evaluator (`MS4`):
    Ignores syntactic hostname suffixes (`.local`, `.lan`, `.ts.net`) and authorizes ONLY when
    `redirectsFollowed = 0`, `resolvedIps` is non-empty, EVERY `ip ∈ resolvedIps` satisfies
    `isAllowedLanOrTailscaleControlIp`, the socket dialer is pinned to those verified IPs,
    mutual session transcript MAC verifies, and staged/wire `payload_sha256` digests match. -/
def authorizeLanControlChannel (req : LanControlChannelRequest) : LanControlDecision :=
  if decide (req.redirectsFollowed = 0) &&
     decide (0 < req.resolvedIps.length) &&
     req.resolvedIps.all isAllowedLanOrTailscaleControlIp &&
     req.dialerPinnedToResolvedIps &&
     req.mutualTranscriptMacVerified &&
     decide (req.stagedPayloadSha256 = req.wirePayloadSha256) then
    .AuthorizedPinnedControlChannel
  else
    .DeniedControlChannel

/-- MS4a (Exact Resolved-IP Pinned LAN Control Channel Authorization Biconditional):
    `authorizeLanControlChannel req = .AuthorizedPinnedControlChannel` iff zero redirects,
    non-empty `resolvedIps`, every `ip ∈ resolvedIps` in `RFC1918 ∪ Loopback ∪ (TailscaleCGNAT \ {100.100.100.200})`,
    pinned dialer, mutual transcript MAC verified, and matching `payload_sha256`. -/
theorem ms4_lan_control_authorized_iff (req : LanControlChannelRequest) :
    authorizeLanControlChannel req = .AuthorizedPinnedControlChannel ↔
      (req.redirectsFollowed = 0 ∧
       0 < req.resolvedIps.length ∧
       (∀ ip ∈ req.resolvedIps, isAllowedLanOrTailscaleControlIp ip = true) ∧
       req.dialerPinnedToResolvedIps = true ∧
       req.mutualTranscriptMacVerified = true ∧
       req.stagedPayloadSha256 = req.wirePayloadSha256) := by
  unfold authorizeLanControlChannel
  constructor
  · intro hEq
    split at hEq
    · rename_i hCond
      simp only [Bool.and_eq_true, decide_eq_true_eq, List.all_eq_true] at hCond
      exact ⟨hCond.1.1.1.1.1, hCond.1.1.1.1.2, hCond.1.1.1.2, hCond.1.1.2, hCond.1.2, hCond.2⟩
    · cases hEq
  · rintro ⟨hRed, hLen, hIps, hPin, hMac, hSha⟩
    have hAll : req.resolvedIps.all isAllowedLanOrTailscaleControlIp = true :=
      List.all_eq_true.mpr hIps
    simp [hRed, hLen, hAll, hPin, hMac, hSha]

/-- MS4b (Hostname Suffix `.local`, `.lan`, `.ts.net` Alone Is Insufficient):
    For EVERY hostname suffix (including `.local`, `.lan`, and `.ts.net`), resolving to a public
    WAN IP (`203.0.113.42`) is denied fail-closed even when MAC, SHA-256, pinning, and `0` redirects hold. -/
theorem ms4_hostname_suffix_dot_local_lan_tsnet_alone_insufficient
    (suffix : ControlHostnameSuffix) (sha : Nat) :
    authorizeLanControlChannel
      ⟨suffix, 0, [.ipv4 203 0 113 42], true, true, sha, sha⟩ = .DeniedControlChannel := by
  unfold authorizeLanControlChannel isAllowedLanOrTailscaleControlIp
  simp

/-- MS4c (Any HTTP Redirect `redirectsFollowed > 0` Fails Closed):
    Following even 1 HTTP redirect unconditionally denies the control channel. -/
theorem ms4_any_http_redirect_followed_denied
    (req : LanControlChannelRequest)
    (hRed : 0 < req.redirectsFollowed) :
    authorizeLanControlChannel req = .DeniedControlChannel := by
  unfold authorizeLanControlChannel
  have hNe : req.redirectsFollowed ≠ 0 := by omega
  simp [hNe]

/-- MS4d (Empty `resolvedIps` List Fails Closed):
    Unresolved hostnames (`resolvedIps = []`) are unconditionally denied. -/
theorem ms4_empty_resolved_ips_denied
    (req : LanControlChannelRequest)
    (hEmpty : req.resolvedIps = []) :
    authorizeLanControlChannel req = .DeniedControlChannel := by
  unfold authorizeLanControlChannel
  simp [hEmpty]

/-- MS4e (Multi-Record DNS Rebinding — Any Single Disallowed IP Poisoning `resolvedIps` Denies All):
    If ANY `badIp ∈ req.resolvedIps` falls outside `RFC1918 ∪ Loopback ∪ (TailscaleCGNAT \ {100.100.100.200})`,
    `authorizeLanControlChannel req = .DeniedControlChannel` even if other IPs in the list are valid. -/
theorem ms4_multi_record_dns_rebinding_single_poisoned_ip_denies_all
    (req : LanControlChannelRequest) (badIp : ResolvedControlIp)
    (hMem : badIp ∈ req.resolvedIps)
    (hBad : isAllowedLanOrTailscaleControlIp badIp = false) :
    authorizeLanControlChannel req = .DeniedControlChannel := by
  cases hDec : authorizeLanControlChannel req
  · exfalso
    have hAll := (ms4_lan_control_authorized_iff req).mp hDec
    have hOk := hAll.2.2.1 badIp hMem
    rw [hBad] at hOk
    cases hOk
  · rfl

/-- MS4f (Tailscale MagicDNS / Metadata `100.100.100.200` Explicitly Excluded and Denied):
    Any resolution containing `100.100.100.200` fails closed to `DeniedControlChannel`. -/
theorem ms4_tailscale_magicdns_100_100_100_200_excluded_and_denied
    (req : LanControlChannelRequest)
    (hQuad100 : ResolvedControlIp.ipv4 100 100 100 200 ∈ req.resolvedIps) :
    authorizeLanControlChannel req = .DeniedControlChannel := by
  apply ms4_multi_record_dns_rebinding_single_poisoned_ip_denies_all req
    (.ipv4 100 100 100 200) hQuad100
  decide

/-- MS4g (Tailscale CGNAT `100.64.0.0/10` Boundary Cliffs & Quad100 Hole Certified):
    `100.63.255.254`, `100.128.0.1`, and `100.100.100.200` evaluate to `false`, while
    `100.64.0.1`, `100.100.100.199`, `100.100.100.201`, and `100.127.255.254` evaluate to `true`. -/
theorem ms4_tailscale_cgnat_100_64_slash10_non_quad100_permitted_boundary :
    isAllowedLanOrTailscaleControlIp (.ipv4 100 63 255 254) = false ∧
    isAllowedLanOrTailscaleControlIp (.ipv4 100 128 0 1) = false ∧
    isAllowedLanOrTailscaleControlIp (.ipv4 100 100 100 200) = false ∧
    isAllowedLanOrTailscaleControlIp (.ipv4 100 64 0 1) = true ∧
    isAllowedLanOrTailscaleControlIp (.ipv4 100 100 100 199) = true ∧
    isAllowedLanOrTailscaleControlIp (.ipv4 100 100 100 201) = true ∧
    isAllowedLanOrTailscaleControlIp (.ipv4 100 127 255 254) = true := by
  decide

/-- MS4h (Missing Mutual Session Transcript MAC Fails Closed):
    `mutualTranscriptMacVerified = false` unconditionally denies the control channel. -/
theorem ms4_missing_mutual_transcript_mac_denied
    (req : LanControlChannelRequest)
    (hNoMac : req.mutualTranscriptMacVerified = false) :
    authorizeLanControlChannel req = .DeniedControlChannel := by
  unfold authorizeLanControlChannel
  simp [hNoMac]

/-- MS4i (Staged `payload_sha256` Mismatch or Unpinned Socket Dialer Fails Closed):
    Mismatched `stagedPayloadSha256 ≠ wirePayloadSha256` or `dialerPinnedToResolvedIps = false`
    unconditionally denies the control channel. -/
theorem ms4_staged_payload_sha256_mismatch_or_unpinned_dialer_denied
    (req : LanControlChannelRequest)
    (hFail : req.stagedPayloadSha256 ≠ req.wirePayloadSha256 ∨ req.dialerPinnedToResolvedIps = false) :
    authorizeLanControlChannel req = .DeniedControlChannel := by
  unfold authorizeLanControlChannel
  rcases hFail with hSha | hPin
  · simp [hSha]
  · simp [hPin]


/-! ## `MS5` (`P1 #5` & `P1 #6`) — Lock-Free Lifecycle Preemption, Prefill/Decode Cancellation & JNI Callback Cancel Propagation -/

/-- Mobile OS application lifecycle phases (`MS5`). -/
inductive AppLifecyclePhase where
  | ForegroundActive
  | InactiveTransient
  | Background
  | Terminating
  deriving DecidableEq, Repr

/-- Canonical wire identifier for `AppLifecyclePhase`. -/
def AppLifecyclePhase.name : AppLifecyclePhase → String
  | .ForegroundActive  => "foreground_active"
  | .InactiveTransient => "inactive_transient"
  | .Background        => "background"
  | .Terminating       => "terminating"

/-- True iff OS lifecycle demands immediate lock-free GPU/CPU inference preemption (`Background`/`Terminating`). -/
def isUrgentPreemptionLifecycle : AppLifecyclePhase → Bool
  | .ForegroundActive  => false
  | .InactiveTransient => false
  | .Background        => true
  | .Terminating       => true

/-- Input observation for a prefill/decode token step with JNI callback & vault staging (`MS5`). -/
structure DecodePreemptionInput where
  lifecycle : AppLifecyclePhase
  priorCancelFlag : Bool
  jniKeepGoing : Bool
  jniExceptionPending : Bool
  midKernelStepInFlight : Bool
  decodeCompletedCleanly : Bool
  committedVaultRev : Nat
  deriving DecidableEq, Repr

/-- Resulting lock-free cancellation & transactional vault state (`MS5`). -/
structure DecodePreemptionOutcome where
  cancelFlagAfter : Bool
  acquiredStateMutexToSignal : Bool
  tokenStepsBeforeHalt : Nat
  partialVaultCommitted : Bool
  nextCommittedVaultRev : Nat
  deriving DecidableEq, Repr

/-- Lock-free prefill/decode preemption & JNI cancel propagation evaluator (`MS5`):
    - Urgent lifecycle (`Background` / `Terminating`) or JNI cancel (`!jniKeepGoing` / `jniExceptionPending`)
      stores `cancelFlagAfter = true` via lock-free `AtomicBool` (`acquiredStateMutexToSignal = false`).
    - JNI cancel halts immediately at the callback boundary (`0` additional token steps);
      async lifecycle preemption during an in-flight kernel step halts within `<= 1` token step.
    - Partial decode output NEVER commits to the vault when `cancelFlagAfter = true`. -/
def evaluateDecodePreemption (inp : DecodePreemptionInput) : DecodePreemptionOutcome :=
  let jniCancel := !inp.jniKeepGoing || inp.jniExceptionPending
  let urgentLc := isUrgentPreemptionLifecycle inp.lifecycle
  let cancelNow := inp.priorCancelFlag || urgentLc || jniCancel
  let stepsToHalt :=
    if !cancelNow then 0
    else if jniCancel then 0
    else if inp.midKernelStepInFlight then 1
    else 0
  let commitOk := !cancelNow && inp.decodeCompletedCleanly
  { cancelFlagAfter            := cancelNow
    acquiredStateMutexToSignal := false
    tokenStepsBeforeHalt       := stepsToHalt
    partialVaultCommitted      := commitOk
    nextCommittedVaultRev      := if commitOk then inp.committedVaultRev + 1 else inp.committedVaultRev }

/-- OS-measured thermal pressure states (`MS5`, `AGENTS.md` Rule 4). -/
inductive MeasuredThermalState where
  | Nominal
  | Fair
  | Serious
  | Critical
  deriving DecidableEq, Repr

/-- Canonical wire identifier for `MeasuredThermalState`. -/
def MeasuredThermalState.name : MeasuredThermalState → String
  | .Nominal  => "nominal"
  | .Fair     => "fair"
  | .Serious  => "serious"
  | .Critical => "critical"

/-- Measured thermal governor clamping `effectiveMaxContext` (`Nominal -> Fair -> Serious -> Critical`). -/
def effectiveMaxContext (th : MeasuredThermalState) (requestedMaxContext : Nat) : Nat :=
  match th with
  | .Nominal  => min requestedMaxContext 8192
  | .Fair     => min requestedMaxContext 4096
  | .Serious  => min (requestedMaxContext / 2) 2048
  | .Critical => min (requestedMaxContext / 4) 1024

/-- Measured thermal governor clamping looped-transformer `effectiveLoopDepth` (`Ouro` `L in 1..4`). -/
def effectiveLoopDepth (th : MeasuredThermalState) (requestedLoopDepth : Nat) : Nat :=
  match th with
  | .Nominal  => min requestedLoopDepth 4
  | .Fair     => min requestedLoopDepth 3
  | .Serious  => min requestedLoopDepth 2
  | .Critical => min requestedLoopDepth 1

/-- MS5a (Urgent `Background` / `Terminating` Lifecycle Sets Lock-Free Cancel & Halts Within `<= 1` Step):
    Urgent lifecycle transitions set `cancelFlagAfter = true` without acquiring `state_mutex`,
    halt decode within `<= 1` token step, and never commit partial vault state. -/
theorem ms5_urgent_lifecycle_sets_cancel_lock_free_and_halts_le_1_step
    (inp : DecodePreemptionInput)
    (hUrg : inp.lifecycle = .Background ∨ inp.lifecycle = .Terminating) :
    let out := evaluateDecodePreemption inp
    out.cancelFlagAfter = true ∧
    out.acquiredStateMutexToSignal = false ∧
    out.tokenStepsBeforeHalt ≤ 1 ∧
    out.partialVaultCommitted = false ∧
    out.nextCommittedVaultRev = inp.committedVaultRev := by
  unfold evaluateDecodePreemption
  have hLc : isUrgentPreemptionLifecycle inp.lifecycle = true := by
    rcases hUrg with hB | hT
    · simp [hB, isUrgentPreemptionLifecycle]
    · simp [hT, isUrgentPreemptionLifecycle]
  cases inp.priorCancelFlag <;>
    cases inp.jniKeepGoing <;>
    cases inp.jniExceptionPending <;>
    cases inp.midKernelStepInFlight <;>
    simp [hLc]

/-- MS5b (JNI Callback Returning `false` or Pending JNI Exception Halts Immediately in `0` Extra Steps):
    `jniKeepGoing = false ∨ jniExceptionPending = true` sets `cancelFlagAfter = true` lock-free,
    executes `0` extra token steps, and rolls back partial vault state. -/
theorem ms5_jni_callback_false_or_exception_propagates_cancel_zero_extra_tokens
    (inp : DecodePreemptionInput)
    (hJni : inp.jniKeepGoing = false ∨ inp.jniExceptionPending = true) :
    let out := evaluateDecodePreemption inp
    out.cancelFlagAfter = true ∧
    out.acquiredStateMutexToSignal = false ∧
    out.tokenStepsBeforeHalt = 0 ∧
    out.partialVaultCommitted = false ∧
    out.nextCommittedVaultRev = inp.committedVaultRev := by
  unfold evaluateDecodePreemption
  rcases hJni with hFalse | hExc
  · simp [hFalse]
  · simp [hExc]

/-- MS5c (Lock-Free Cancellation Signal Never Acquires `state_mutex`):
    `acquiredStateMutexToSignal = false` across every possible lifecycle/JNI state. -/
theorem ms5_cancel_signal_always_lock_free (inp : DecodePreemptionInput) :
    (evaluateDecodePreemption inp).acquiredStateMutexToSignal = false := by
  rfl

/-- MS5d (Cancelled Prefill/Decode Never Commits Partial Vault State):
    Whenever `cancelFlagAfter = true`, `partialVaultCommitted = false` and `committedVaultRev` is unchanged. -/
theorem ms5_cancelled_decode_never_commits_partial_vault_state
    (inp : DecodePreemptionInput)
    (hCanc : (evaluateDecodePreemption inp).cancelFlagAfter = true) :
    (evaluateDecodePreemption inp).partialVaultCommitted = false ∧
    (evaluateDecodePreemption inp).nextCommittedVaultRev = inp.committedVaultRev := by
  unfold evaluateDecodePreemption at hCanc ⊢
  simp only at hCanc ⊢
  simp [hCanc]

/-- MS5e (Monotone Atomic Cancel Latch):
    Once `priorCancelFlag = true`, `cancelFlagAfter` remains `true` and halts within `<= 1` step. -/
theorem ms5_cancel_flag_monotone_latch
    (inp : DecodePreemptionInput)
    (hPrior : inp.priorCancelFlag = true) :
    (evaluateDecodePreemption inp).cancelFlagAfter = true ∧
    (evaluateDecodePreemption inp).tokenStepsBeforeHalt ≤ 1 := by
  unfold evaluateDecodePreemption
  cases inp.jniKeepGoing <;>
    cases inp.jniExceptionPending <;>
    cases inp.midKernelStepInFlight <;>
    simp [hPrior]

/-- MS5f (Transactional Vault Commit Exact Biconditional):
    `partialVaultCommitted = true` iff `cancelFlagAfter = false` and `decodeCompletedCleanly = true`. -/
theorem ms5_vault_commit_iff_no_cancel_and_clean_completion (inp : DecodePreemptionInput) :
    (evaluateDecodePreemption inp).partialVaultCommitted = true ↔
      ((evaluateDecodePreemption inp).cancelFlagAfter = false ∧
       inp.decodeCompletedCleanly = true) := by
  unfold evaluateDecodePreemption
  cases (inp.priorCancelFlag || isUrgentPreemptionLifecycle inp.lifecycle || (!inp.jniKeepGoing || inp.jniExceptionPending)) <;>
    cases inp.decodeCompletedCleanly <;>
    simp

/-- MS5g (Thermal `effectiveMaxContext` Monotone Tightening Across `Nominal -> Fair -> Serious -> Critical`):
    Elevated thermal states monotonically tighten `effectiveMaxContext` for every requested window. -/
theorem ms5_thermal_max_context_monotone_tightening (reqCtx : Nat) :
    effectiveMaxContext .Critical reqCtx ≤ effectiveMaxContext .Serious reqCtx ∧
    effectiveMaxContext .Serious reqCtx ≤ effectiveMaxContext .Fair reqCtx ∧
    effectiveMaxContext .Fair reqCtx ≤ effectiveMaxContext .Nominal reqCtx := by
  simp only [effectiveMaxContext]
  omega

/-- MS5h (Thermal `effectiveLoopDepth` Monotone Tightening Across `Nominal -> Fair -> Serious -> Critical`):
    Elevated thermal states monotonically tighten `effectiveLoopDepth` for every requested loop count. -/
theorem ms5_thermal_loop_depth_monotone_tightening (reqLoops : Nat) :
    effectiveLoopDepth .Critical reqLoops ≤ effectiveLoopDepth .Serious reqLoops ∧
    effectiveLoopDepth .Serious reqLoops ≤ effectiveLoopDepth .Fair reqLoops ∧
    effectiveLoopDepth .Fair reqLoops ≤ effectiveLoopDepth .Nominal reqLoops := by
  simp only [effectiveLoopDepth]
  omega

/-- MS5i (`Serious` & `Critical` Strictly Tighten Context and Loop Depth on Standard Mobile Envelopes):
    For any standard `>= 4096`-token, `>= 4`-loop request, `Critical < Serious < Nominal` holds strictly
    for both `effectiveMaxContext` (`1024 < 2048 < 4096..8192`) and `effectiveLoopDepth` (`1 < 2 < 4`). -/
theorem ms5_serious_and_critical_strict_tightening_on_standard_mobile_envelope
    (reqCtx reqLoops : Nat)
    (hCtx : 4096 ≤ reqCtx)
    (hLoops : 4 ≤ reqLoops) :
    effectiveMaxContext .Critical reqCtx < effectiveMaxContext .Serious reqCtx ∧
    effectiveMaxContext .Serious reqCtx < effectiveMaxContext .Nominal reqCtx ∧
    effectiveLoopDepth .Critical reqLoops < effectiveLoopDepth .Serious reqLoops ∧
    effectiveLoopDepth .Serious reqLoops < effectiveLoopDepth .Nominal reqLoops := by
  simp only [effectiveMaxContext, effectiveLoopDepth]
  omega


/-! ## `MS6` (`P1 #7`) — FD-Bound `O_NOFOLLOW` Verify-and-Load & Multi-Snapshot Vault CAS Recovery -/

/-- Kernel file-descriptor / inode identity `(dev, ino, fdGeneration)` (`MS6`). -/
structure FdIdentity where
  dev : Nat
  ino : Nat
  fdGeneration : Nat
  deriving DecidableEq, Repr

/-- Canonical wire encoding for `FdIdentity`. -/
def FdIdentity.wire (fd : FdIdentity) : String :=
  toString fd.dev ++ ":" ++ toString fd.ino ++ ":" ++ toString fd.fdGeneration

/-- FD-bound `O_NOFOLLOW` model/router verify-and-load request (`MS6`). -/
structure FdBoundVerifyLoadRequest where
  oNofollowEnforced : Bool
  openedIsSymlink : Bool
  verifierFd : FdIdentity
  loaderFd : FdIdentity
  verifiedDigest : Nat
  expectedManifestDigest : Nat
  deriving DecidableEq, Repr

/-- Typed decision for FD-bound model verify-and-load (`MS6`). -/
inductive FdBoundLoadDecision where
  | PermittedVerifiedFdLoad
  | BlockedFdMismatchOrSymlink
  deriving DecidableEq, Repr

/-- Canonical wire identifier for `FdBoundLoadDecision`. -/
def FdBoundLoadDecision.name : FdBoundLoadDecision → String
  | .PermittedVerifiedFdLoad    => "permitted_verified_fd_load"
  | .BlockedFdMismatchOrSymlink => "blocked_fd_mismatch_or_symlink"

/-- Fail-closed `O_NOFOLLOW` FD-bound loader gate (`MS6`):
    Permits loading ONLY when opened with `O_NOFOLLOW`, target is not a symlink,
    loader `(dev, ino, fdGeneration)` equals verifier `(dev, ino, fdGeneration)`,
    and `verifiedDigest = expectedManifestDigest` (non-zero). -/
def evaluateFdBoundLoad (req : FdBoundVerifyLoadRequest) : FdBoundLoadDecision :=
  if req.oNofollowEnforced &&
     !req.openedIsSymlink &&
     decide (req.loaderFd = req.verifierFd) &&
     decide (0 < req.expectedManifestDigest) &&
     decide (req.verifiedDigest = req.expectedManifestDigest) then
    .PermittedVerifiedFdLoad
  else
    .BlockedFdMismatchOrSymlink

/-- Compare-and-swap (`CAS`) revisioned vault state (`MS6`). -/
structure VaultCasState where
  currentRev : Nat
  payloadDigest : Nat
  deriving DecidableEq, Repr

/-- Typed outcome of a vault CAS write (`MS6`). -/
inductive VaultCasOutcome where
  | Committed (nextState : VaultCasState)
  | ConflictStaleRevision (preservedState : VaultCasState)
  deriving DecidableEq, Repr

/-- Atomic vault compare-and-swap (`expectedRev = currentRev`) mutation (`MS6`). -/
def applyVaultCasWrite (st : VaultCasState) (expectedRev newDigest : Nat) : VaultCasOutcome :=
  if decide (expectedRev = st.currentRev) then
    .Committed { currentRev := st.currentRev + 1, payloadDigest := newDigest }
  else
    .ConflictStaleRevision st

/-- Single versioned vault snapshot `v_k` candidate during crash recovery (`MS6`). -/
structure VaultSnapshot where
  version : Nat
  hmacValid : Bool
  headerMagicValid : Bool
  payloadDigest : Nat
  deriving DecidableEq, Repr

/-- Snapshot integrity check: positive version, valid AEAD/HMAC tag, and valid header magic. -/
def snapshotIntact (s : VaultSnapshot) : Bool :=
  decide (0 < s.version) && s.hmacValid && s.headerMagicValid

/-- Multi-snapshot recovery across `vN..v1` selecting `max { k | intact(v_k) }` (`MS6`). -/
def recoverVaultSnapshot : List VaultSnapshot → Option VaultSnapshot
  | [] => none
  | s :: rest =>
      match recoverVaultSnapshot rest with
      | none => if snapshotIntact s then some s else none
      | some bestRest =>
          if snapshotIntact s && decide (bestRest.version ≤ s.version) then
            some s
          else
            some bestRest

/-- MS6a (Exact FD-Bound `O_NOFOLLOW` Verify-and-Load Biconditional):
    `evaluateFdBoundLoad req = .PermittedVerifiedFdLoad` iff `O_NOFOLLOW` is enforced,
    not a symlink, `loaderFd = verifierFd`, and non-zero `verifiedDigest = expectedManifestDigest`. -/
theorem ms6_fd_bound_load_permitted_iff (req : FdBoundVerifyLoadRequest) :
    evaluateFdBoundLoad req = .PermittedVerifiedFdLoad ↔
      (req.oNofollowEnforced = true ∧
       req.openedIsSymlink = false ∧
       req.loaderFd = req.verifierFd ∧
       0 < req.expectedManifestDigest ∧
       req.verifiedDigest = req.expectedManifestDigest) := by
  unfold evaluateFdBoundLoad
  cases req.oNofollowEnforced <;>
    cases req.openedIsSymlink <;>
    by_cases hFd : req.loaderFd = req.verifierFd <;>
    by_cases hPos : 0 < req.expectedManifestDigest <;>
    by_cases hDig : req.verifiedDigest = req.expectedManifestDigest <;>
    simp [hFd, hPos, hDig]

/-- MS6b (FD Binding Makes Post-Verify Path Swap Unobservable — `loadedDigest = verifiedDigest`):
    For ANY kernel inode-to-bytes mapping `inodeDigest : FdIdentity → Nat` and ANY concurrent
    attacker path swap replacing the directory path with `swappedPathFd`, permitting the load
    guarantees `inodeDigest req.loaderFd = inodeDigest req.verifierFd = req.expectedManifestDigest`. -/
theorem ms6_fd_binding_makes_post_verify_path_swap_unobservable
    (req : FdBoundVerifyLoadRequest)
    (inodeDigest : FdIdentity → Nat)
    (_swappedPathFd : FdIdentity)
    (hVer : req.verifiedDigest = inodeDigest req.verifierFd)
    (hPerm : evaluateFdBoundLoad req = .PermittedVerifiedFdLoad) :
    inodeDigest req.loaderFd = inodeDigest req.verifierFd ∧
    inodeDigest req.loaderFd = req.verifiedDigest ∧
    inodeDigest req.loaderFd = req.expectedManifestDigest := by
  have hAll := (ms6_fd_bound_load_permitted_iff req).mp hPerm
  have hEqFd : req.loaderFd = req.verifierFd := hAll.2.2.1
  have hLoadedEq : inodeDigest req.loaderFd = inodeDigest req.verifierFd :=
    congrArg inodeDigest hEqFd
  refine ⟨hLoadedEq, ?_, ?_⟩
  · rw [hLoadedEq, hVer]
  · rw [hLoadedEq, ← hVer, hAll.2.2.2.2]

/-- MS6c (Symlink Target or Missing `O_NOFOLLOW` Fails Closed):
    `oNofollowEnforced = false ∨ openedIsSymlink = true` unconditionally blocks loading. -/
theorem ms6_symlink_or_missing_onofollow_rejected_fail_closed
    (req : FdBoundVerifyLoadRequest)
    (hSym : req.oNofollowEnforced = false ∨ req.openedIsSymlink = true) :
    evaluateFdBoundLoad req = .BlockedFdMismatchOrSymlink := by
  unfold evaluateFdBoundLoad
  rcases hSym with hNo | hLink
  · simp [hNo]
  · simp [hLink]

/-- MS6d (`dev`, `ino`, or `fdGeneration` Mismatch Unconditionally Blocks Loading):
    Any discrepancy in `(dev, ino, fdGeneration)` between verifier and loader fails closed. -/
theorem ms6_fd_dev_ino_or_generation_mismatch_blocks_load
    (req : FdBoundVerifyLoadRequest)
    (hMis :
      req.loaderFd.dev ≠ req.verifierFd.dev ∨
      req.loaderFd.ino ≠ req.verifierFd.ino ∨
      req.loaderFd.fdGeneration ≠ req.verifierFd.fdGeneration) :
    evaluateFdBoundLoad req = .BlockedFdMismatchOrSymlink := by
  have hNe : req.loaderFd ≠ req.verifierFd := by
    intro hEq
    rcases hMis with hD | hI | hG
    · exact hD (congrArg FdIdentity.dev hEq)
    · exact hI (congrArg FdIdentity.ino hEq)
    · exact hG (congrArg FdIdentity.fdGeneration hEq)
  unfold evaluateFdBoundLoad
  simp [hNe]

/-- MS6e (Vault Compare-and-Swap Succeeds Iff `expectedRev = currentRev`):
    `applyVaultCasWrite st expectedRev newDigest` commits iff `expectedRev = st.currentRev`. -/
theorem ms6_vault_cas_succeeds_iff_expected_eq_current_rev
    (st : VaultCasState) (expectedRev newDigest : Nat) :
    (∃ next, applyVaultCasWrite st expectedRev newDigest = .Committed next) ↔
      expectedRev = st.currentRev := by
  unfold applyVaultCasWrite
  by_cases hEq : expectedRev = st.currentRev <;> simp [hEq]

/-- MS6f (Vault Compare-and-Swap Eliminates Concurrent Handle Lost Updates):
    When two concurrent handles both read `r = st.currentRev` and handle 1 commits `digest1`
    producing `st1`, handle 2's stale write at `expectedRev = r` conflicts without mutating `st1`. -/
theorem ms6_vault_cas_prevents_concurrent_lost_update
    (st : VaultCasState) (digest1 digest2 : Nat) :
    let st1 : VaultCasState := { currentRev := st.currentRev + 1, payloadDigest := digest1 }
    applyVaultCasWrite st st.currentRev digest1 = .Committed st1 ∧
    applyVaultCasWrite st1 st.currentRev digest2 = .ConflictStaleRevision st1 ∧
    st1.payloadDigest = digest1 := by
  unfold applyVaultCasWrite
  simp

/-- MS6g (Snapshot Recovery Soundness — Selected Snapshot Is Always an Intact Member):
    Whenever `recoverVaultSnapshot snaps = some chosen`, `chosen ∈ snaps` and `snapshotIntact chosen = true`. -/
theorem ms6_snapshot_recovery_sound_intact_member
    (snaps : List VaultSnapshot) (chosen : VaultSnapshot)
    (hRec : recoverVaultSnapshot snaps = some chosen) :
    chosen ∈ snaps ∧ snapshotIntact chosen = true := by
  induction snaps generalizing chosen with
  | nil =>
      simp [recoverVaultSnapshot] at hRec
  | cons s rest ih =>
      unfold recoverVaultSnapshot at hRec
      cases hRest : recoverVaultSnapshot rest with
      | none =>
          rw [hRest] at hRec
          by_cases hInt : snapshotIntact s = true
          · simp [hInt] at hRec
            subst hRec
            exact ⟨List.Mem.head rest, hInt⟩
          · simp [hInt] at hRec
      | some bestRest =>
          rw [hRest] at hRec
          by_cases hTake : (snapshotIntact s && decide (bestRest.version ≤ s.version)) = true
          · simp [hTake] at hRec
            subst hRec
            simp only [Bool.and_eq_true] at hTake
            exact ⟨List.Mem.head rest, hTake.1⟩
          · simp [hTake] at hRec
            subst hRec
            have hSub := ih bestRest hRest
            exact ⟨List.Mem.tail s hSub.1, hSub.2⟩

/-- MS6h (Multi-Snapshot Recovery Selects `max { k | intact(v_k) }` Whenever Any Intact Snapshot Exists):
    For every intact snapshot `x ∈ snaps`, `recoverVaultSnapshot snaps` returns `some chosen`
    where `chosen ∈ snaps`, `snapshotIntact chosen = true`, and `x.version ≤ chosen.version`. -/
theorem ms6_snapshot_recovery_selects_maximum_intact_version
    (snaps : List VaultSnapshot) (x : VaultSnapshot)
    (hMem : x ∈ snaps)
    (hIntX : snapshotIntact x = true) :
    ∃ chosen,
      recoverVaultSnapshot snaps = some chosen ∧
      chosen ∈ snaps ∧
      snapshotIntact chosen = true ∧
      x.version ≤ chosen.version := by
  induction snaps with
  | nil =>
      cases hMem
  | cons s rest ih =>
      cases hMem with
      | head _ =>
          -- x is s
          cases hRest : recoverVaultSnapshot rest with
          | none =>
              refine ⟨x, ?_, List.Mem.head rest, hIntX, Nat.le_refl _⟩
              unfold recoverVaultSnapshot
              simp [hRest, hIntX]
          | some bestRest =>
              have hBestSound := ms6_snapshot_recovery_sound_intact_member rest bestRest hRest
              by_cases hLe : bestRest.version ≤ x.version
              · refine ⟨x, ?_, List.Mem.head rest, hIntX, Nat.le_refl _⟩
                unfold recoverVaultSnapshot
                simp [hRest, hIntX, hLe]
              · have hLt : x.version ≤ bestRest.version := by omega
                refine ⟨bestRest, ?_, List.Mem.tail x hBestSound.1, hBestSound.2, hLt⟩
                unfold recoverVaultSnapshot
                simp [hRest, hIntX, hLe]
      | tail _ hInRest =>
          rcases ih hInRest with ⟨bestRest, hRest, hBestMem, hBestInt, hVerLe⟩
          by_cases hTake : (snapshotIntact s && decide (bestRest.version ≤ s.version)) = true
          · have hTakeAnd := hTake
            simp only [Bool.and_eq_true, decide_eq_true_eq] at hTakeAnd
            have hTrans : x.version ≤ s.version := Nat.le_trans hVerLe hTakeAnd.2
            refine ⟨s, ?_, List.Mem.head rest, hTakeAnd.1, hTrans⟩
            unfold recoverVaultSnapshot
            rw [hRest]
            simp [hTakeAnd.1, hTakeAnd.2]
          · refine ⟨bestRest, ?_, List.Mem.tail s hBestMem, hBestInt, hVerLe⟩
            unfold recoverVaultSnapshot
            rw [hRest]
            simp [hTake]

/-- MS6i (Snapshot Recovery Fails Closed to `none` Iff Every Candidate Snapshot Is Corrupt):
    `recoverVaultSnapshot snaps = none` iff `snapshotIntact x = false` for every `x ∈ snaps`. -/
theorem ms6_snapshot_recovery_none_iff_zero_intact_snapshots
    (snaps : List VaultSnapshot) :
    recoverVaultSnapshot snaps = none ↔
      (∀ x ∈ snaps, snapshotIntact x = false) := by
  constructor
  · intro hNone x hMem
    cases hInt : snapshotIntact x
    · rfl
    · exfalso
      rcases ms6_snapshot_recovery_selects_maximum_intact_version snaps x hMem hInt with
        ⟨chosen, hSome, _⟩
      rw [hNone] at hSome
      cases hSome
  · intro hAllCorrupt
    induction snaps with
    | nil => rfl
    | cons s rest ih =>
        have hS : snapshotIntact s = false := hAllCorrupt s (List.Mem.head rest)
        have hRestNone : recoverVaultSnapshot rest = none :=
          ih (fun x hx => hAllCorrupt x (List.Mem.tail s hx))
        unfold recoverVaultSnapshot
        simp [hRestNone, hS]


/-! ## `MS7` (`P1 #8`) — Fail-Closed Security Decoders & `(op_gen, app_id, version)` State Fencing -/

/-- Optional wire fields arriving across FFI/JSON security, egress & preflight decoders (`MS7`). -/
structure RawSecurityTelemetryPayload where
  securityVerdictOpt : Option Bool
  egressBytesOpt : Option Nat
  preflightPassedOpt : Option Bool
  deriving DecidableEq, Repr

/-- Typed fail-closed decoded security posture (`MS7`, `AGENTS.md` Rule 3). -/
inductive DecodedSecurityPosture where
  | VerifiedSafeZeroEgress
  | KnownViolationBlocked
  | UnknownBlocked
  deriving DecidableEq, Repr

/-- Canonical wire identifier for `DecodedSecurityPosture`. -/
def DecodedSecurityPosture.name : DecodedSecurityPosture → String
  | .VerifiedSafeZeroEgress => "verified_safe_zero_egress"
  | .KnownViolationBlocked  => "known_violation_blocked"
  | .UnknownBlocked         => "unknown_blocked"

/-- Fail-closed decoder (`MS7`):
    Any missing (`none`) security, egress, or preflight field maps to `UnknownBlocked`
    (NEVER defaulting missing egress to `0 B` or missing verdict/preflight to `Safe`). -/
def decodeSecurityPostureFailClosed (raw : RawSecurityTelemetryPayload) : DecodedSecurityPosture :=
  match raw.securityVerdictOpt, raw.egressBytesOpt, raw.preflightPassedOpt with
  | some secOk, some egressB, some preflightOk =>
      if secOk && decide (egressB = 0) && preflightOk then
        .VerifiedSafeZeroEgress
      else
        .KnownViolationBlocked
  | _, _, _ => .UnknownBlocked

/-- Substrate neural runtime readiness states (`MS7`). -/
inductive SubstrateEngineReadiness where
  | NeuralLiveReady
  | DegradedQuarantinedFallback
  | BlockedNotReady
  deriving DecidableEq, Repr

/-- Canonical wire identifier for `SubstrateEngineReadiness`. -/
def SubstrateEngineReadiness.name : SubstrateEngineReadiness → String
  | .NeuralLiveReady             => "neural_live_ready"
  | .DegradedQuarantinedFallback => "degraded_quarantined_fallback"
  | .BlockedNotReady             => "blocked_not_ready"

/-- Engine readiness evaluation inputs (`MS7`). -/
structure EngineReadinessInputs where
  runtimeInitialized : Bool
  routerFdVerified : Bool
  routerPassportVerified : Bool
  decodedPosture : DecodedSecurityPosture
  deriving DecidableEq, Repr

/-- Fail-closed engine readiness gate (`MS7`):
    Enters `NeuralLiveReady` ONLY when runtime is initialized, `decodedPosture = .VerifiedSafeZeroEgress`,
    `routerFdVerified = true`, and `routerPassportVerified = true`. -/
def evaluateEngineReadiness (inp : EngineReadinessInputs) : SubstrateEngineReadiness :=
  if !inp.runtimeInitialized || decide (inp.decodedPosture ≠ .VerifiedSafeZeroEgress) then
    .BlockedNotReady
  else if inp.routerFdVerified && inp.routerPassportVerified then
    .NeuralLiveReady
  else
    .DegradedQuarantinedFallback

/-- Active UI / ViewModel state fence `(activeGen, activeApp, activeVersion)` (`MS7`). -/
structure ActiveWorkspaceFence where
  activeGen : Nat
  activeApp : Nat
  activeVersion : Nat
  stateDigest : Nat
  deriving DecidableEq, Repr

/-- Arriving asynchronous worker/tool completion candidate (`MS7`). -/
structure AsyncActionCompletion where
  opGen : Nat
  appId : Nat
  baseVersion : Nat
  proposedStateDigest : Nat
  deriving DecidableEq, Repr

/-- Typed fenced commit outcome for async completions (`MS7`). -/
inductive AsyncCommitDecision where
  | CommittedFencedUpdate (nextFence : ActiveWorkspaceFence)
  | DroppedStaleCompletion (preservedFence : ActiveWorkspaceFence)
  deriving DecidableEq, Repr

/-- Fence async completion commits by `(opGen, appId, baseVersion)` equality (`MS7`). -/
def commitAsyncCompletion (active : ActiveWorkspaceFence) (c : AsyncActionCompletion) :
    AsyncCommitDecision :=
  if decide (c.opGen = active.activeGen) &&
     decide (c.appId = active.activeApp) &&
     decide (c.baseVersion = active.activeVersion) then
    .CommittedFencedUpdate
      { active with
          activeVersion := active.activeVersion + 1
          stateDigest   := c.proposedStateDigest }
  else
    .DroppedStaleCompletion active

/-- MS7a (Missing Security, Egress, or Preflight Field Maps to `UnknownBlocked`):
    If ANY of `securityVerdictOpt`, `egressBytesOpt`, or `preflightPassedOpt` is `none`,
    `decodeSecurityPostureFailClosed raw = .UnknownBlocked`. -/
theorem ms7_missing_security_egress_or_preflight_maps_to_unknown_blocked
    (raw : RawSecurityTelemetryPayload)
    (hMiss :
      raw.securityVerdictOpt = none ∨
      raw.egressBytesOpt = none ∨
      raw.preflightPassedOpt = none) :
    decodeSecurityPostureFailClosed raw = .UnknownBlocked := by
  unfold decodeSecurityPostureFailClosed
  rcases hMiss with hS | hE | hP
  · simp [hS]
  · cases raw.securityVerdictOpt <;> simp [hE]
  · cases raw.securityVerdictOpt <;> cases raw.egressBytesOpt <;> simp [hP]

/-- MS7b (Exact `VerifiedSafeZeroEgress` Decoder Biconditional):
    `decodeSecurityPostureFailClosed raw = .VerifiedSafeZeroEgress` iff all three fields are
    present (`some`) with `securityVerdict = true`, `egressBytes = 0`, and `preflightPassed = true`. -/
theorem ms7_decoded_verified_safe_zero_egress_iff (raw : RawSecurityTelemetryPayload) :
    decodeSecurityPostureFailClosed raw = .VerifiedSafeZeroEgress ↔
      (raw.securityVerdictOpt = some true ∧
       raw.egressBytesOpt = some 0 ∧
       raw.preflightPassedOpt = some true) := by
  unfold decodeSecurityPostureFailClosed
  cases hS : raw.securityVerdictOpt with
  | none => simp
  | some s =>
      cases hE : raw.egressBytesOpt with
      | none => simp
      | some e =>
          cases hP : raw.preflightPassedOpt with
          | none => simp
          | some p =>
              cases s <;> cases p <;> by_cases hZ : e = 0 <;> simp [hZ]

/-- MS7c (Missing Egress Field Never Treated as `0 B` Safe):
    `raw.egressBytesOpt = none` never decodes to `VerifiedSafeZeroEgress`. -/
theorem ms7_missing_egress_field_never_treated_as_zero_bytes_safe
    (raw : RawSecurityTelemetryPayload)
    (hNoEg : raw.egressBytesOpt = none) :
    decodeSecurityPostureFailClosed raw ≠ .VerifiedSafeZeroEgress := by
  rw [ms7_missing_security_egress_or_preflight_maps_to_unknown_blocked raw (Or.inr (Or.inl hNoEg))]
  decide

/-- MS7d (`NeuralLiveReady` Strictly Requires `routerFdVerified = true`):
    No engine state can report `NeuralLiveReady` unless `routerFdVerified = true`. -/
theorem ms7_neural_live_ready_requires_router_fd_verified
    (inp : EngineReadinessInputs)
    (hReady : evaluateEngineReadiness inp = .NeuralLiveReady) :
    inp.routerFdVerified = true := by
  rcases inp with ⟨rt, fd, pass, post⟩
  unfold evaluateEngineReadiness at hReady
  cases rt <;> cases post <;> cases fd <;> cases pass <;> simp at hReady ⊢

/-- MS7e (Exact `NeuralLiveReady` Engine Readiness Biconditional):
    `evaluateEngineReadiness inp = .NeuralLiveReady` iff `runtimeInitialized = true`,
    `decodedPosture = .VerifiedSafeZeroEgress`, `routerFdVerified = true`, and `routerPassportVerified = true`. -/
theorem ms7_neural_live_ready_iff (inp : EngineReadinessInputs) :
    evaluateEngineReadiness inp = .NeuralLiveReady ↔
      (inp.runtimeInitialized = true ∧
       inp.decodedPosture = .VerifiedSafeZeroEgress ∧
       inp.routerFdVerified = true ∧
       inp.routerPassportVerified = true) := by
  rcases inp with ⟨rt, fd, pass, post⟩
  unfold evaluateEngineReadiness
  cases rt <;> cases post <;> cases fd <;> cases pass <;> simp

/-- MS7f (`UnknownBlocked` Decoder Output Blocks `NeuralLiveReady`):
    Any missing decoder field (`UnknownBlocked`) prevents `NeuralLiveReady`. -/
theorem ms7_unknown_blocked_decoder_prevents_neural_live_ready
    (inp : EngineReadinessInputs)
    (hUnk : inp.decodedPosture = .UnknownBlocked) :
    evaluateEngineReadiness inp ≠ .NeuralLiveReady := by
  intro hReady
  have hAll := (ms7_neural_live_ready_iff inp).mp hReady
  rw [hUnk] at hAll
  cases hAll.2.1

/-- MS7g (Async Action Completion Commits Iff `(opGen, appId, baseVersion)` Triple Matches):
    `commitAsyncCompletion active c` commits iff `c.opGen = active.activeGen`,
    `c.appId = active.activeApp`, and `c.baseVersion = active.activeVersion`. -/
theorem ms7_async_completion_commits_iff_triple_fence_matches
    (active : ActiveWorkspaceFence) (c : AsyncActionCompletion) :
    (∃ next, commitAsyncCompletion active c = .CommittedFencedUpdate next) ↔
      (c.opGen = active.activeGen ∧
       c.appId = active.activeApp ∧
       c.baseVersion = active.activeVersion) := by
  unfold commitAsyncCompletion
  by_cases hG : c.opGen = active.activeGen <;>
    by_cases hA : c.appId = active.activeApp <;>
    by_cases hV : c.baseVersion = active.activeVersion <;>
    simp [hG, hA, hV]

/-- MS7h (Stale `opGen`, Cross-App `appId`, or Stale `baseVersion` Dropped With Zero State Mutation):
    Mismatched generation, app ID, or base version drops the completion and preserves `active` intact. -/
theorem ms7_stale_gen_wrong_app_or_stale_version_dropped_without_mutation
    (active : ActiveWorkspaceFence) (c : AsyncActionCompletion)
    (hStale :
      c.opGen ≠ active.activeGen ∨
      c.appId ≠ active.activeApp ∨
      c.baseVersion ≠ active.activeVersion) :
    commitAsyncCompletion active c = .DroppedStaleCompletion active := by
  unfold commitAsyncCompletion
  rcases hStale with hG | hA | hV
  · simp [hG]
  · simp [hA]
  · simp [hV]

/-- MS7i (Committed Async Action Advances `activeVersion` and Fences Out Duplicate Callback Replay):
    Once `c` commits against `active` producing `next`, replaying `c` against `next` is dropped. -/
theorem ms7_committed_completion_bumps_version_fencing_out_duplicate_replay
    (active : ActiveWorkspaceFence) (c : AsyncActionCompletion) (next : ActiveWorkspaceFence)
    (hCom : commitAsyncCompletion active c = .CommittedFencedUpdate next) :
    commitAsyncCompletion next c = .DroppedStaleCompletion next := by
  have hMatch := (ms7_async_completion_commits_iff_triple_fence_matches active c).mp ⟨next, hCom⟩
  unfold commitAsyncCompletion at hCom
  simp only [hMatch.1, hMatch.2.1, hMatch.2.2, decide_true, Bool.and_self, ↓reduceIte,
    AsyncCommitDecision.CommittedFencedUpdate.injEq] at hCom
  subst hCom
  apply ms7_stale_gen_wrong_app_or_stale_version_dropped_without_mutation
  right; right
  simp only
  omega


/-! ## `MS8` (`P1 #9`) — Artifact-Hash-Bound Release & CI Evidence -/

/-- Staged mobile release artifacts and executed CI/device receipt bindings (`MS8`). -/
structure ReleaseEvidenceBundle where
  stagedApkSha256 : Nat
  stagedAndroidTestApkSha256 : Nat
  stagedIpaSha256 : Nat
  stagedXcframeworkSha256 : Nat
  receiptApkSha256 : Nat
  receiptAndroidTestApkSha256 : Nat
  receiptIpaSha256 : Nat
  receiptXcframeworkSha256 : Nat
  androidTestsPassed : Bool
  iosTestsPassed : Bool
  ciParitySuitePassed : Bool
  deriving DecidableEq, Repr

/-- Typed release sign-off verdict (`MS8`, `AGENTS.md` Rule 3). -/
inductive ReleaseSignOffDecision where
  | CertifiedArtifactBoundRelease
  | BlockedMissingOrEmptyDigest
  | BlockedArtifactHashMismatch
  | BlockedFailedVerificationSuite
  deriving DecidableEq, Repr

/-- Canonical wire identifier for `ReleaseSignOffDecision`. -/
def ReleaseSignOffDecision.name : ReleaseSignOffDecision → String
  | .CertifiedArtifactBoundRelease  => "certified_artifact_bound_release"
  | .BlockedMissingOrEmptyDigest    => "blocked_missing_or_empty_digest"
  | .BlockedArtifactHashMismatch    => "blocked_artifact_hash_mismatch"
  | .BlockedFailedVerificationSuite => "blocked_failed_verification_suite"

/-- True iff all 4 staged mobile artifacts carry non-zero SHA-256 digests. -/
def allStagedArtifactDigestsPresent (b : ReleaseEvidenceBundle) : Bool :=
  decide (0 < b.stagedApkSha256) &&
  decide (0 < b.stagedAndroidTestApkSha256) &&
  decide (0 < b.stagedIpaSha256) &&
  decide (0 < b.stagedXcframeworkSha256)

/-- True iff executed test receipts match all 4 staged `.apk`, `androidTest.apk`, `.ipa`, and `.xcframework` digests. -/
def allReceiptHashesMatchStaged (b : ReleaseEvidenceBundle) : Bool :=
  decide (b.receiptApkSha256 = b.stagedApkSha256) &&
  decide (b.receiptAndroidTestApkSha256 = b.stagedAndroidTestApkSha256) &&
  decide (b.receiptIpaSha256 = b.stagedIpaSha256) &&
  decide (b.receiptXcframeworkSha256 = b.stagedXcframeworkSha256)

/-- Fail-closed artifact-hash-bound release sign-off evaluator (`MS8`). -/
def evaluateReleaseSignOff (b : ReleaseEvidenceBundle) : ReleaseSignOffDecision :=
  if !allStagedArtifactDigestsPresent b then
    .BlockedMissingOrEmptyDigest
  else if !allReceiptHashesMatchStaged b then
    .BlockedArtifactHashMismatch
  else if !(b.androidTestsPassed && b.iosTestsPassed && b.ciParitySuitePassed) then
    .BlockedFailedVerificationSuite
  else
    .CertifiedArtifactBoundRelease

/-- MS8a (Exact Artifact-Hash-Bound Release Sign-Off Biconditional):
    `evaluateReleaseSignOff b = .CertifiedArtifactBoundRelease` iff all 4 staged artifact digests
    are positive, all 4 executed receipt SHA-256 bindings match `.apk`, `androidTest.apk`, `.ipa`,
    and `.xcframework`, and Android, iOS, and CI parity suites all passed. -/
theorem ms8_release_signoff_certified_iff (b : ReleaseEvidenceBundle) :
    evaluateReleaseSignOff b = .CertifiedArtifactBoundRelease ↔
      (0 < b.stagedApkSha256 ∧
       0 < b.stagedAndroidTestApkSha256 ∧
       0 < b.stagedIpaSha256 ∧
       0 < b.stagedXcframeworkSha256 ∧
       b.receiptApkSha256 = b.stagedApkSha256 ∧
       b.receiptAndroidTestApkSha256 = b.stagedAndroidTestApkSha256 ∧
       b.receiptIpaSha256 = b.stagedIpaSha256 ∧
       b.receiptXcframeworkSha256 = b.stagedXcframeworkSha256 ∧
       b.androidTestsPassed = true ∧
       b.iosTestsPassed = true ∧
       b.ciParitySuitePassed = true) := by
  constructor
  · intro hEq
    cases hA : allStagedArtifactDigestsPresent b
    · unfold evaluateReleaseSignOff at hEq; simp [hA] at hEq
    · cases hR : allReceiptHashesMatchStaged b
      · unfold evaluateReleaseSignOff at hEq; simp [hA, hR] at hEq
      · cases hT : (b.androidTestsPassed && b.iosTestsPassed && b.ciParitySuitePassed)
        · unfold evaluateReleaseSignOff at hEq; simp [hA, hR, hT] at hEq
        · unfold allStagedArtifactDigestsPresent at hA
          unfold allReceiptHashesMatchStaged at hR
          simp only [Bool.and_eq_true, decide_eq_true_eq] at hA hR hT
          exact ⟨hA.1.1.1, hA.1.1.2, hA.1.2, hA.2,
                 hR.1.1.1, hR.1.1.2, hR.1.2, hR.2,
                 hT.1.1, hT.1.2, hT.2⟩
  · rintro ⟨h1, h2, h3, h4, h5, h6, h7, h8, h9, h10, h11⟩
    unfold evaluateReleaseSignOff allStagedArtifactDigestsPresent allReceiptHashesMatchStaged
    simp [h1, h2, h3, h4, h5, h6, h7, h8, h9, h10, h11]

/-- MS8b (Staged `.apk` SHA-256 Drift From Executed Receipt Blocks Release):
    `receiptApkSha256 ≠ stagedApkSha256` unconditionally blocks `CertifiedArtifactBoundRelease`. -/
theorem ms8_apk_sha256_rebuild_drift_blocks_release
    (b : ReleaseEvidenceBundle)
    (hMis : b.receiptApkSha256 ≠ b.stagedApkSha256) :
    evaluateReleaseSignOff b ≠ .CertifiedArtifactBoundRelease := by
  intro hCert
  exact hMis ((ms8_release_signoff_certified_iff b).mp hCert).2.2.2.2.1

/-- MS8c (Staged `androidTest.apk` SHA-256 Drift From Executed Receipt Blocks Release):
    `receiptAndroidTestApkSha256 ≠ stagedAndroidTestApkSha256` blocks release sign-off. -/
theorem ms8_android_test_apk_sha256_mismatch_blocks_release
    (b : ReleaseEvidenceBundle)
    (hMis : b.receiptAndroidTestApkSha256 ≠ b.stagedAndroidTestApkSha256) :
    evaluateReleaseSignOff b ≠ .CertifiedArtifactBoundRelease := by
  intro hCert
  exact hMis ((ms8_release_signoff_certified_iff b).mp hCert).2.2.2.2.2.1

/-- MS8d (Staged `.ipa` SHA-256 Drift From Executed Receipt Blocks Release):
    `receiptIpaSha256 ≠ stagedIpaSha256` blocks release sign-off. -/
theorem ms8_ipa_sha256_mismatch_blocks_release
    (b : ReleaseEvidenceBundle)
    (hMis : b.receiptIpaSha256 ≠ b.stagedIpaSha256) :
    evaluateReleaseSignOff b ≠ .CertifiedArtifactBoundRelease := by
  intro hCert
  exact hMis ((ms8_release_signoff_certified_iff b).mp hCert).2.2.2.2.2.2.1

/-- MS8e (Staged `.xcframework` SHA-256 Drift From Executed Receipt Blocks Release):
    `receiptXcframeworkSha256 ≠ stagedXcframeworkSha256` blocks release sign-off. -/
theorem ms8_xcframework_sha256_mismatch_blocks_release
    (b : ReleaseEvidenceBundle)
    (hMis : b.receiptXcframeworkSha256 ≠ b.stagedXcframeworkSha256) :
    evaluateReleaseSignOff b ≠ .CertifiedArtifactBoundRelease := by
  intro hCert
  exact hMis ((ms8_release_signoff_certified_iff b).mp hCert).2.2.2.2.2.2.2.1

/-- MS8f (Empty / Zero Placeholder Artifact SHA-256 Fails Closed Even If Receipt Also Zero):
    Any zero digest in `.apk`, `androidTest.apk`, `.ipa`, or `.xcframework` fails closed to
    `BlockedMissingOrEmptyDigest`. -/
theorem ms8_zero_placeholder_artifact_digest_blocks_release
    (b : ReleaseEvidenceBundle)
    (hZero :
      b.stagedApkSha256 = 0 ∨
      b.stagedAndroidTestApkSha256 = 0 ∨
      b.stagedIpaSha256 = 0 ∨
      b.stagedXcframeworkSha256 = 0) :
    evaluateReleaseSignOff b = .BlockedMissingOrEmptyDigest := by
  unfold evaluateReleaseSignOff allStagedArtifactDigestsPresent
  rcases hZero with z1 | z2 | z3 | z4
  · simp [z1]
  · simp [z2]
  · simp [z3]
  · simp [z4]

/-- MS8g (Failed Android, iOS, or CI Parity Receipt Blocks Release Even With Matching Hashes):
    Any failing test receipt prevents `CertifiedArtifactBoundRelease`. -/
theorem ms8_failed_test_receipt_even_with_matching_hashes_blocks_release
    (b : ReleaseEvidenceBundle)
    (hFail :
      b.androidTestsPassed = false ∨
      b.iosTestsPassed = false ∨
      b.ciParitySuitePassed = false) :
    evaluateReleaseSignOff b ≠ .CertifiedArtifactBoundRelease := by
  intro hCert
  have hAll := (ms8_release_signoff_certified_iff b).mp hCert
  rcases hFail with fA | fI | fC
  · rw [fA] at hAll; cases hAll.2.2.2.2.2.2.2.2.1
  · rw [fI] at hAll; cases hAll.2.2.2.2.2.2.2.2.2.1
  · rw [fC] at hAll; cases hAll.2.2.2.2.2.2.2.2.2.2

/-- MS8h (Post-Receipt Repackaging of Any Single Mobile Artifact Invalidates Release Sign-Off):
    Mutating any one of `.apk`, `androidTest.apk`, `.ipa`, or `.xcframework` after test execution
    without re-running receipts invalidates release sign-off. -/
theorem ms8_post_test_repackaging_any_single_artifact_invalidates_signoff
    (b : ReleaseEvidenceBundle) (tamperedDigest : Nat)
    (hCert : evaluateReleaseSignOff b = .CertifiedArtifactBoundRelease) :
    (tamperedDigest ≠ b.stagedApkSha256 →
      evaluateReleaseSignOff { b with stagedApkSha256 := tamperedDigest } ≠ .CertifiedArtifactBoundRelease) ∧
    (tamperedDigest ≠ b.stagedAndroidTestApkSha256 →
      evaluateReleaseSignOff { b with stagedAndroidTestApkSha256 := tamperedDigest } ≠ .CertifiedArtifactBoundRelease) ∧
    (tamperedDigest ≠ b.stagedIpaSha256 →
      evaluateReleaseSignOff { b with stagedIpaSha256 := tamperedDigest } ≠ .CertifiedArtifactBoundRelease) ∧
    (tamperedDigest ≠ b.stagedXcframeworkSha256 →
      evaluateReleaseSignOff { b with stagedXcframeworkSha256 := tamperedDigest } ≠ .CertifiedArtifactBoundRelease) := by
  have hAll := (ms8_release_signoff_certified_iff b).mp hCert
  refine ⟨?_, ?_, ?_, ?_⟩
  · intro hNe
    apply ms8_apk_sha256_rebuild_drift_blocks_release
    simp only
    rw [hAll.2.2.2.2.1]
    exact Ne.symm hNe
  · intro hNe
    apply ms8_android_test_apk_sha256_mismatch_blocks_release
    simp only
    rw [hAll.2.2.2.2.2.1]
    exact Ne.symm hNe
  · intro hNe
    apply ms8_ipa_sha256_mismatch_blocks_release
    simp only
    rw [hAll.2.2.2.2.2.2.1]
    exact Ne.symm hNe
  · intro hNe
    apply ms8_xcframework_sha256_mismatch_blocks_release
    simp only
    rw [hAll.2.2.2.2.2.2.2.1]
    exact Ne.symm hNe

/-- MS8i (Certified Release Sign-Off Guarantees All Four Artifact Hash Bindings):
    Any bundle passing `evaluateReleaseSignOff` carries verified positive matching digests
    across `.apk`, `androidTest.apk`, `.ipa`, and `.xcframework`. -/
theorem ms8_certified_release_guarantees_all_four_artifact_bindings
    (b : ReleaseEvidenceBundle)
    (hCert : evaluateReleaseSignOff b = .CertifiedArtifactBoundRelease) :
    allStagedArtifactDigestsPresent b = true ∧
    allReceiptHashesMatchStaged b = true := by
  unfold evaluateReleaseSignOff at hCert
  cases hA : allStagedArtifactDigestsPresent b <;>
    cases hR : allReceiptHashesMatchStaged b <;>
    simp [hA, hR] at hCert ⊢


/-! ## `MS_U` — Master Unified 8-Family Mobile Substrate P0/P1 Safety Soundness -/

/-- Unified end-to-end mobile substrate turn spanning all 8 P0/P1 safety families (`MS1..MS8`). -/
structure UnifiedMobileSubstrateSafetyTurn where
  ffiHandle : FfiArcHandleState
  airGapCtx : AirGapPolicyContext
  coreCloudBytes : Nat
  osSocketState : OsSocketMeasurementState
  remoteApproval : RemoteApprovalAttempt
  lanControlReq : LanControlChannelRequest
  decodePreempt : DecodePreemptionInput
  fdLoadReq : FdBoundVerifyLoadRequest
  vaultCasState : VaultCasState
  vaultSnapshots : List VaultSnapshot
  rawTelemetry : RawSecurityTelemetryPayload
  engineInputs : EngineReadinessInputs
  activeFence : ActiveWorkspaceFence
  asyncCompletion : AsyncActionCompletion
  releaseBundle : ReleaseEvidenceBundle
  deriving DecidableEq, Repr

/-- Master unified 8-family P0/P1 safety certification predicate (`MS_U`). -/
def evaluateUnifiedMobileSubstrateSafety (u : UnifiedMobileSubstrateSafetyTurn) : Bool :=
  let ms1Ok :=
    decide (evaluateForeignCallbackPrecondition u.ffiHandle = .CallbackDispatchedLockFree) &&
    isHandleMemoryLive u.ffiHandle
  let ms2Ok :=
    decide (u.airGapCtx.privacyMode = .SovereignDeviceOnly) &&
    decide (u.airGapCtx.downloadWindowUnlocked = false) &&
    decide (authorizeEgress u.airGapCtx .VerifiedModelDownload = .Denied) &&
    decide (computeZeroEgressBadge u.coreCloudBytes u.osSocketState = .VerifiedZero)
  let ms3Ok :=
    decide ((evaluatePendingRemoteApproval u.remoteApproval).status = .Approved)
  let ms4Ok :=
    decide (authorizeLanControlChannel u.lanControlReq = .AuthorizedPinnedControlChannel)
  let d5 := evaluateDecodePreemption u.decodePreempt
  let ms5Ok :=
    !d5.acquiredStateMutexToSignal &&
    decide (d5.tokenStepsBeforeHalt ≤ 1) &&
    (!d5.cancelFlagAfter || !d5.partialVaultCommitted)
  let ms6Ok :=
    decide (evaluateFdBoundLoad u.fdLoadReq = .PermittedVerifiedFdLoad) &&
    (recoverVaultSnapshot u.vaultSnapshots).isSome
  let decoded := decodeSecurityPostureFailClosed u.rawTelemetry
  let ms7Ok :=
    decide (u.engineInputs.decodedPosture = decoded) &&
    decide (evaluateEngineReadiness u.engineInputs = .NeuralLiveReady) &&
    decide (commitAsyncCompletion u.activeFence u.asyncCompletion =
      .CommittedFencedUpdate
        { u.activeFence with
            activeVersion := u.activeFence.activeVersion + 1
            stateDigest   := u.asyncCompletion.proposedStateDigest })
  let ms8Ok :=
    decide (evaluateReleaseSignOff u.releaseBundle = .CertifiedArtifactBoundRelease)
  ms1Ok && ms2Ok && ms3Ok && ms4Ok && ms5Ok && ms6Ok && ms7Ok && ms8Ok

/-- MS_U1 (Master Mobile Substrate P0/P1 8-Family Safety Soundness):
    Whenever `evaluateUnifiedMobileSubstrateSafety u = true`, all 9 P0/P1 safety & lifecycle
    invariants hold simultaneously across `MS1..MS8`. -/
theorem master_mobile_substrate_p0p1_safety_soundness
    (u : UnifiedMobileSubstrateSafetyTurn)
    (hCert : evaluateUnifiedMobileSubstrateSafety u = true) :
    -- MS1: callback mutex unheld, memory live, zero re-entrant self-deadlock
    (u.ffiHandle.stateMutexHeld = false ∧
     isHandleMemoryLive u.ffiHandle = true ∧
     (planHandleDestroy u.ffiHandle true).selfDeadlockPossible = false) ∧
    -- MS2: all egress denied in locked SovereignDeviceOnly + measured zero-egress badge
    ((∀ p : EgressPurpose, authorizeEgress u.airGapCtx p = .Denied) ∧
     u.coreCloudBytes = 0 ∧
     u.osSocketState = .MeasuredZero) ∧
    -- MS3: hardware-attested non-sandbox nonce-bound remote approval
    (u.remoteApproval.isPreviewSandbox = false ∧
     u.remoteApproval.serverNonceValid = true ∧
     u.remoteApproval.hardwareEnclaveSigned = true ∧
     u.remoteApproval.softwareSeedInjected = false ∧
     u.remoteApproval.payloadSha256Matches = true ∧
     u.remoteApproval.serverHttp2xxAuthenticated = true) ∧
    -- MS4: 0-redirect, non-empty, all-pinned-IP, MAC + SHA-256 LAN control channel
    (u.lanControlReq.redirectsFollowed = 0 ∧
     0 < u.lanControlReq.resolvedIps.length ∧
     (∀ ip ∈ u.lanControlReq.resolvedIps, isAllowedLanOrTailscaleControlIp ip = true) ∧
     u.lanControlReq.mutualTranscriptMacVerified = true ∧
     u.lanControlReq.stagedPayloadSha256 = u.lanControlReq.wirePayloadSha256) ∧
    -- MS5 & MS6: lock-free preemption <= 1 step, O_NOFOLLOW FD binding, intact snapshot recovery
    ((evaluateDecodePreemption u.decodePreempt).acquiredStateMutexToSignal = false ∧
     (evaluateDecodePreemption u.decodePreempt).tokenStepsBeforeHalt ≤ 1 ∧
     u.fdLoadReq.oNofollowEnforced = true ∧
     u.fdLoadReq.openedIsSymlink = false ∧
     u.fdLoadReq.loaderFd = u.fdLoadReq.verifierFd ∧
     (recoverVaultSnapshot u.vaultSnapshots).isSome = true) ∧
    -- MS7 & MS8: fail-closed VerifiedSafeZeroEgress, routerFdVerified, triple fence, 4-artifact hashes
    (decodeSecurityPostureFailClosed u.rawTelemetry = .VerifiedSafeZeroEgress ∧
     u.engineInputs.routerFdVerified = true ∧
     u.asyncCompletion.opGen = u.activeFence.activeGen ∧
     u.asyncCompletion.appId = u.activeFence.activeApp ∧
     u.asyncCompletion.baseVersion = u.activeFence.activeVersion ∧
     allReceiptHashesMatchStaged u.releaseBundle = true) := by
  unfold evaluateUnifiedMobileSubstrateSafety at hCert
  simp only [Bool.and_eq_true, Bool.or_eq_true, Bool.not_eq_true', decide_eq_true_eq] at hCert
  rcases hCert with ⟨⟨⟨⟨⟨⟨⟨h1, h2⟩, h3⟩, h4⟩, h5⟩, h6⟩, h7⟩, h8⟩
  have p1 := (ms1_foreign_callback_dispatched_iff u.ffiHandle).mp h1.1
  have p2Badge := (ms2_zero_egress_badge_verified_zero_iff u.coreCloudBytes u.osSocketState).mp h2.2
  have p3 := (ms3_pending_to_approved_iff u.remoteApproval).mp h3
  have p4 := (ms4_lan_control_authorized_iff u.lanControlReq).mp h4
  have p6 := (ms6_fd_bound_load_permitted_iff u.fdLoadReq).mp h6.1
  have p7Ready := (ms7_neural_live_ready_iff u.engineInputs).mp h7.1.2
  have p7Fence := (ms7_async_completion_commits_iff_triple_fence_matches u.activeFence u.asyncCompletion).mp
    ⟨_, h7.2⟩
  have p8 := ms8_certified_release_guarantees_all_four_artifact_bindings u.releaseBundle h8
  refine ⟨⟨p1.1, h1.2, ms1_destroy_never_self_deadlocks_for_any_caller u.ffiHandle true⟩,
          ⟨ms2_sovereign_locked_window_denies_every_egress_purpose u.airGapCtx h2.1.1.1 h2.1.1.2,
           p2Badge.1, p2Badge.2⟩,
          p3,
          ⟨p4.1, p4.2.1, p4.2.2.1, p4.2.2.2.2.1, p4.2.2.2.2.2⟩,
          ⟨h5.1.1, h5.1.2, p6.1, p6.2.1, p6.2.2.1, h6.2⟩,
          ⟨h7.1.1.symm.trans p7Ready.2.1, p7Ready.2.2.1,
           p7Fence.1, p7Fence.2.1, p7Fence.2.2, p8.2⟩⟩

/-- MS_U2 (Single-Pillar Fail-Closed Dominance Across `MS1..MS8`):
    Any single safety violation across `MS1`, `MS2`, `MS3`, `MS4`, `MS6`, `MS7`, or `MS8`
    forces `evaluateUnifiedMobileSubstrateSafety u = false`. -/
theorem ms_u_any_single_family_violation_fails_closed
    (u : UnifiedMobileSubstrateSafetyTurn)
    (hViolation :
      evaluateForeignCallbackPrecondition u.ffiHandle ≠ .CallbackDispatchedLockFree ∨
      computeZeroEgressBadge u.coreCloudBytes u.osSocketState ≠ .VerifiedZero ∨
      (evaluatePendingRemoteApproval u.remoteApproval).status ≠ .Approved ∨
      authorizeLanControlChannel u.lanControlReq ≠ .AuthorizedPinnedControlChannel ∨
      evaluateFdBoundLoad u.fdLoadReq ≠ .PermittedVerifiedFdLoad ∨
      evaluateEngineReadiness u.engineInputs ≠ .NeuralLiveReady ∨
      evaluateReleaseSignOff u.releaseBundle ≠ .CertifiedArtifactBoundRelease) :
    evaluateUnifiedMobileSubstrateSafety u = false := by
  unfold evaluateUnifiedMobileSubstrateSafety
  rcases hViolation with v1 | v2 | v3 | v4 | v6 | v7 | v8
  · simp [v1]
  · simp [v2]
  · simp [v3]
  · simp [v4]
  · simp [v6]
  · simp [v7]
  · simp [v8]

/-- MS_U3 (Certified Turn Resilient Under Simultaneous Urgent Background & Re-Entrant Self-Destroy):
    Transitioning a certified turn simultaneously into `.Background` lifecycle and re-entrant
    callback self-destroy (`callerInActiveCallback = true`) preserves `Arc` memory liveness during
    the callback, avoids self-deadlock, halts decode lock-free in `<= 1` step, and prevents partial
    vault commit. -/
theorem ms_u_reentrant_callback_destroy_and_urgent_background_safe
    (u : UnifiedMobileSubstrateSafetyTurn)
    (hCert : evaluateUnifiedMobileSubstrateSafety u = true) :
    let pDestroy := planHandleDestroy u.ffiHandle true
    let dBg := evaluateDecodePreemption { u.decodePreempt with lifecycle := .Background }
    pDestroy.memoryLiveNow = true ∧
    pDestroy.waitForDrain = false ∧
    pDestroy.selfDeadlockPossible = false ∧
    dBg.cancelFlagAfter = true ∧
    dBg.acquiredStateMutexToSignal = false ∧
    dBg.tokenStepsBeforeHalt ≤ 1 ∧
    dBg.partialVaultCommitted = false := by
  unfold evaluateUnifiedMobileSubstrateSafety at hCert
  simp only [Bool.and_eq_true, decide_eq_true_eq] at hCert
  have h1 := (ms1_foreign_callback_dispatched_iff u.ffiHandle).mp hCert.1.1.1.1.1.1.1.1
  have hLive := ms1_reentrant_destroy_preserves_memory_live_while_callback_inflight
    u.ffiHandle h1.2.1 h1.2.2.2
  have hDest := ms1_reentrant_self_destroy_sets_destroying_skips_join_zero_deadlock u.ffiHandle
  have hBg := ms5_urgent_lifecycle_sets_cancel_lock_free_and_halts_le_1_step
    { u.decodePreempt with lifecycle := .Background } (Or.inl rfl)
  exact ⟨hLive, hDest.2.1, hDest.2.2, hBg.1, hBg.2.1, hBg.2.2.1, hBg.2.2.2.1⟩

/-- Canonical golden 8-family P0/P1 certified witness (`MS_U`). -/
def goldenMobileSubstrateTurn : UnifiedMobileSubstrateSafetyTurn :=
  { ffiHandle       := ⟨true, true, false, 2, false⟩
    airGapCtx       := ⟨.SovereignDeviceOnly, false, false, true⟩
    coreCloudBytes  := 0
    osSocketState   := .MeasuredZero
    remoteApproval  := ⟨false, true, some 99401, true, false, true, true⟩
    lanControlReq   := ⟨.DotLocal, 0, [.ipv4 192 168 1 42, .ipv4 100 88 12 4], true, true, 77001, 77001⟩
    decodePreempt   := ⟨.ForegroundActive, false, true, false, false, true, 10⟩
    fdLoadReq       := ⟨true, false, ⟨16, 84210, 3⟩, ⟨16, 84210, 3⟩, 550011, 550011⟩
    vaultCasState   := ⟨10, 44010⟩
    vaultSnapshots  := [ ⟨4, false, true, 44014⟩
                       , ⟨3, true, true, 44013⟩
                       , ⟨2, false, false, 44012⟩
                       , ⟨1, true, true, 44011⟩ ]
    rawTelemetry    := ⟨some true, some 0, some true⟩
    engineInputs    := ⟨true, true, true, .VerifiedSafeZeroEgress⟩
    activeFence     := ⟨7, 104, 12, 8801⟩
    asyncCompletion := ⟨7, 104, 12, 8802⟩
    releaseBundle   := ⟨91001, 91002, 91003, 91004, 91001, 91002, 91003, 91004, true, true, true⟩ }

/-- MS_U4 (Concrete Kernel-Checked Golden & 8-Family Adversarial Fail-Closed Witnesses):
    Kernel `decide` verification of `goldenMobileSubstrateTurn` (`true`), snapshot recovery picking `v3`,
    and single-family rejections across `MS1`, `MS2`, `MS3`, `MS4`, `MS6`, `MS7`, and `MS8`. -/
theorem ms_u_concrete_golden_and_adversarial_p0p1_witnesses :
    evaluateUnifiedMobileSubstrateSafety goldenMobileSubstrateTurn = true ∧
    recoverVaultSnapshot goldenMobileSubstrateTurn.vaultSnapshots =
      some ⟨3, true, true, 44013⟩ ∧
    -- MS1 mutex held during callback
    evaluateUnifiedMobileSubstrateSafety
      { goldenMobileSubstrateTurn with
          ffiHandle := { goldenMobileSubstrateTurn.ffiHandle with stateMutexHeld := true } } = false ∧
    -- MS2 unmeasured OS socket telemetry
    evaluateUnifiedMobileSubstrateSafety
      { goldenMobileSubstrateTurn with
          osSocketState := .UnmeasuredOrUnavailable } = false ∧
    -- MS3 nil-signature remote approval attempt
    evaluateUnifiedMobileSubstrateSafety
      { goldenMobileSubstrateTurn with
          remoteApproval := { goldenMobileSubstrateTurn.remoteApproval with signatureOpt := none } } = false ∧
    -- MS4 Tailscale quad100 100.100.100.200 metadata endpoint
    evaluateUnifiedMobileSubstrateSafety
      { goldenMobileSubstrateTurn with
          lanControlReq := { goldenMobileSubstrateTurn.lanControlReq with
                               resolvedIps := [.ipv4 100 100 100 200] } } = false ∧
    -- MS6 post-verify FD inode mismatch
    evaluateUnifiedMobileSubstrateSafety
      { goldenMobileSubstrateTurn with
          fdLoadReq := { goldenMobileSubstrateTurn.fdLoadReq with
                           loaderFd := ⟨16, 99999, 3⟩ } } = false ∧
    -- MS7 unverified router FD blocks NeuralLiveReady
    evaluateUnifiedMobileSubstrateSafety
      { goldenMobileSubstrateTurn with
          engineInputs := { goldenMobileSubstrateTurn.engineInputs with routerFdVerified := false } } = false ∧
    -- MS8 post-test repackaged .xcframework hash drift
    evaluateUnifiedMobileSubstrateSafety
      { goldenMobileSubstrateTurn with
          releaseBundle := { goldenMobileSubstrateTurn.releaseBundle with
                               stagedXcframeworkSha256 := 99999 } } = false := by
  decide


/-! ## `#eval` & `main` JSON Conformance Table Export (`mobile_substrate_p0p1_safety_table.json`) -/

def q (s : String) : String := "\"" ++ s ++ "\""
def row (cells : List String) : String := "[" ++ ", ".intercalate (cells.map q) ++ "]"
def boolStr (b : Bool) : String := if b then "true" else "false"

def optNatStr : Option Nat → String
  | none   => "none"
  | some n => toString n

def optBoolStr : Option Bool → String
  | none   => "none"
  | some b => boolStr b

-- MS1 rows (13 rows): FFI Callback & Arc-Handle Deferred-Drop Safety
def ms1Row (cid : String) (s : FfiArcHandleState) (callerInCb drainAfter : Bool) : String :=
  let cbDec := evaluateForeignCallbackPrecondition s
  let plan := planHandleDestroy s callerInCb
  let postState := if drainAfter then drainAllActiveOps plan.nextState else plan.nextState
  row [ "ms1_ffi_callback_and_arc_deferred_drop"
      , cid
      , "allocated=" ++ boolStr s.handleAllocated ++
        "|ref_held=" ++ boolStr s.handleRefHeld ++
        "|destroying=" ++ boolStr s.destroying ++
        "|active_ops=" ++ toString s.activeOps ++
        "|mutex_held=" ++ boolStr s.stateMutexHeld ++
        "|caller_in_cb=" ++ boolStr callerInCb ++
        "|drain_after=" ++ boolStr drainAfter
      , "cb_decision=" ++ cbDec.name ++
        "|pre_live=" ++ boolStr (isHandleMemoryLive s) ++
        "|wait_for_drain=" ++ boolStr plan.waitForDrain ++
        "|self_deadlock=" ++ boolStr plan.selfDeadlockPossible ++
        "|post_destroying=" ++ boolStr postState.destroying ++
        "|post_live=" ++ boolStr (isHandleMemoryLive postState) ++
        "|post_reclaimed=" ++ boolStr (isHandleDeterministicallyReclaimed postState) ]

def ms1Rows : List String :=
  [ ms1Row "active_op1_mutex_unheld_callback_dispatched_external_destroy_waits"
      ⟨true, true, false, 1, false⟩ false false
  , ms1Row "active_op3_mutex_unheld_callback_dispatched_live"
      ⟨true, true, false, 3, false⟩ false false
  , ms1Row "reentrant_self_destroy_in_callback_skips_join_stays_live_0deadlock"
      ⟨true, true, false, 1, false⟩ true false
  , ms1Row "reentrant_self_destroy_then_last_op_drains_deterministic_cleanup"
      ⟨true, true, false, 1, false⟩ true true
  , ms1Row "reentrant_self_destroy_3ops_then_all_drain_deterministic_cleanup"
      ⟨true, true, false, 3, false⟩ true true
  , ms1Row "idle_handle_0ops_external_destroy_reclaims_immediately_no_wait"
      ⟨true, true, false, 0, false⟩ false false
  , ms1Row "state_mutex_held_blocks_foreign_callback_deadlock_hazard"
      ⟨true, true, false, 2, true⟩ false false
  , ms1Row "state_mutex_held_during_reentrant_destroy_skips_join_0deadlock"
      ⟨true, true, false, 1, true⟩ true false
  , ms1Row "destroying_tombstoned_handle_rejects_new_callback_keeps_inflight_live"
      ⟨true, false, true, 2, false⟩ false false
  , ms1Row "destroying_tombstoned_handle_after_drain_reclaimed_not_live"
      ⟨true, false, true, 2, false⟩ false true
  , ms1Row "zero_active_ops_without_guard_blocks_callback_dispatch"
      ⟨true, true, false, 0, false⟩ true false
  , ms1Row "unallocated_null_handle_blocks_callback_and_not_live"
      ⟨false, false, false, 0, false⟩ false false
  , ms1Row "already_reclaimed_tombstone_0ops_stays_reclaimed"
      ⟨true, false, true, 0, false⟩ false false ]

-- MS2 rows (13 rows): Authoritative Air-Gap Policy & Transfer Quiescence
def ms2Row (cid : String) (ctx : AirGapPolicyContext) (purpose : EgressPurpose)
    (engageLock : Bool) (activeK drained : Nat)
    (coreCloudB : Nat) (sockState : OsSocketMeasurementState) : String :=
  let egDec := authorizeEgress ctx purpose
  let rem := if engageLock then activeK - drained else activeK
  let cancelled := if engageLock then activeK else 0
  let qState := evaluateHardLockQuiescence (ctx.airGapHardLock || engageLock) rem
  let badge := computeZeroEgressBadge coreCloudB sockState
  row [ "ms2_airgap_policy_and_transfer_quiescence"
      , cid
      , "mode=" ++ ctx.privacyMode.name ++
        "|window_unlocked=" ++ boolStr ctx.downloadWindowUnlocked ++
        "|hard_lock=" ++ boolStr ctx.airGapHardLock ++
        "|sha_pinned=" ++ boolStr ctx.pinnedSha256Verified ++
        "|purpose=" ++ purpose.name ++
        "|engage_lock=" ++ boolStr engageLock ++
        "|active_k=" ++ toString activeK ++
        "|drained=" ++ toString drained ++
        "|core_cloud_b=" ++ toString coreCloudB ++
        "|os_socket=" ++ sockState.name
      , "egress_decision=" ++ egDec.name ++
        "|cancelled_signals=" ++ toString cancelled ++
        "|remaining_transfers=" ++ toString rem ++
        "|quiescence=" ++ qState.name ++
        "|badge=" ++ badge.name ]

def ms2Rows : List String :=
  [ ms2Row "sovereign_locked_window_denies_verified_model_download_measured_zero"
      ⟨.SovereignDeviceOnly, false, false, true⟩ .VerifiedModelDownload false 0 0 0 .MeasuredZero
  , ms2Row "sovereign_locked_window_denies_cloud_telemetry_upload"
      ⟨.SovereignDeviceOnly, false, false, true⟩ .CloudTelemetryUpload false 0 0 0 .MeasuredZero
  , ms2Row "sovereign_locked_window_denies_external_webhook_post"
      ⟨.SovereignDeviceOnly, false, false, true⟩ .ExternalWebhookPost false 0 0 0 .MeasuredZero
  , ms2Row "sovereign_locked_window_denies_third_party_crash_report"
      ⟨.SovereignDeviceOnly, false, false, true⟩ .ThirdPartyCrashReport false 0 0 0 .MeasuredZero
  , ms2Row "sovereign_locked_window_denies_remote_cloud_inference"
      ⟨.SovereignDeviceOnly, false, false, true⟩ .RemoteCloudInference false 0 0 0 .MeasuredZero
  , ms2Row "sovereign_locked_window_denies_unpinned_http_fetch"
      ⟨.SovereignDeviceOnly, false, false, true⟩ .UnpinnedHttpFetch false 0 0 0 .MeasuredZero
  , ms2Row "unlocked_window_pinned_sha256_permits_only_verified_model_download"
      ⟨.GuidedModelWindowMode, true, false, true⟩ .VerifiedModelDownload false 1 0 0 .MeasuredZero
  , ms2Row "unlocked_window_still_denies_cloud_telemetry_upload"
      ⟨.GuidedModelWindowMode, true, false, true⟩ .CloudTelemetryUpload false 0 0 0 .MeasuredZero
  , ms2Row "unlocked_window_without_sha256_pin_denies_model_download"
      ⟨.GuidedModelWindowMode, true, false, false⟩ .VerifiedModelDownload false 0 0 0 .MeasuredZero
  , ms2Row "hard_lock_engaged_cancels_4_transfers_2_remaining_cancelling_draining"
      ⟨.SovereignDeviceOnly, true, true, true⟩ .VerifiedModelDownload true 4 2 0 .MeasuredZero
  , ms2Row "hard_lock_engaged_cancels_4_transfers_all_4_drained_quiescent_locked"
      ⟨.SovereignDeviceOnly, false, true, true⟩ .VerifiedModelDownload true 4 4 0 .MeasuredZero
  , ms2Row "unmeasured_os_socket_with_0_core_bytes_refuses_verified_zero_badge"
      ⟨.SovereignDeviceOnly, false, false, true⟩ .VerifiedModelDownload false 0 0 0 .UnmeasuredOrUnavailable
  , ms2Row "nonzero_os_socket_or_core_egress_reports_egress_observed_nonzero"
      ⟨.SovereignDeviceOnly, false, false, true⟩ .VerifiedModelDownload false 0 0 64 .NonZeroObserved ]

-- MS3 rows (13 rows): Transactional, Nonce-Bound, Hardware-Attested Remote Approval
def ms3Row (cid : String) (a : RemoteApprovalAttempt) : String :=
  let out := evaluatePendingRemoteApproval a
  row [ "ms3_transactional_hardware_remote_approval"
      , cid
      , "preview_sandbox=" ++ boolStr a.isPreviewSandbox ++
        "|nonce_valid=" ++ boolStr a.serverNonceValid ++
        "|sig_opt=" ++ optNatStr a.signatureOpt ++
        "|enclave_attested=" ++ boolStr a.enclaveKeyAttested ++
        "|seed_injected=" ++ boolStr a.softwareSeedInjected ++
        "|sha256_matches=" ++ boolStr a.payloadSha256Matches ++
        "|http_2xx_auth=" ++ boolStr a.serverHttp2xxAuthenticated
      , "status=" ++ out.status.name ++
        "|approved=" ++ boolStr (decide (out.status = .Approved)) ++
        "|approval_removed=" ++ boolStr out.approvalRemoved ++
        "|hw_signed=" ++ boolStr a.hardwareEnclaveSigned ]

def ms3Rows : List String :=
  [ ms3Row "hardware_enclave_nonce_sha256_2xx_non_sandbox_approved_and_popped"
      ⟨false, true, some 881001, true, false, true, true⟩
  , ms3Row "strongbox_enclave_second_witness_approved_and_popped"
      ⟨false, true, some 994512, true, false, true, true⟩
  , ms3Row "nil_signature_biometric_cancel_stays_pending_not_removed_no_approved_once"
      ⟨false, true, none, true, false, true, true⟩
  , ms3Row "nil_signature_with_http_failure_stays_pending_not_removed"
      ⟨false, true, none, false, false, true, false⟩
  , ms3Row "transient_http_503_after_valid_hw_sig_retains_pending_queue_item"
      ⟨false, true, some 881001, true, false, true, false⟩
  , ms3Row "swiftui_preview_sandbox_blocked_security_violation_not_removed"
      ⟨true, true, some 881001, true, false, true, true⟩
  , ms3Row "injected_deterministic_software_seed_blocked_not_removed"
      ⟨false, true, some 881001, true, true, true, true⟩
  , ms3Row "preview_sandbox_plus_software_seed_double_violation_blocked"
      ⟨true, true, some 12345, false, true, true, true⟩
  , ms3Row "missing_or_expired_server_challenge_nonce_blocked_not_removed"
      ⟨false, false, some 881001, true, false, true, true⟩
  , ms3Row "staged_payload_sha256_tamper_after_display_blocked_not_removed"
      ⟨false, true, some 881001, true, false, false, true⟩
  , ms3Row "unattested_software_key_with_non_nil_sig_blocked_not_removed"
      ⟨false, true, some 777777, false, false, true, true⟩
  , ms3Row "replayed_nonce_and_non_2xx_http_rejected_not_removed"
      ⟨false, false, some 881001, true, false, true, false⟩
  , ms3Row "nil_signature_inside_preview_sandbox_rejected_not_removed"
      ⟨true, true, none, false, false, true, false⟩ ]

-- MS4 rows (14 rows): Resolved-IP Pinned & Authenticated LAN Control Channel
def encodeIpList (ips : List ResolvedControlIp) : String :=
  if ips.isEmpty then "empty" else ";".intercalate (ips.map ResolvedControlIp.wire)

def ms4Row (cid : String) (req : LanControlChannelRequest) : String :=
  let dec := authorizeLanControlChannel req
  row [ "ms4_resolved_ip_pinned_lan_control_channel"
      , cid
      , "suffix=" ++ req.hostnameSuffix.name ++
        "|redirects=" ++ toString req.redirectsFollowed ++
        "|resolved_ips=" ++ encodeIpList req.resolvedIps ++
        "|pinned_dialer=" ++ boolStr req.dialerPinnedToResolvedIps ++
        "|mac_verified=" ++ boolStr req.mutualTranscriptMacVerified ++
        "|staged_sha=" ++ toString req.stagedPayloadSha256 ++
        "|wire_sha=" ++ toString req.wirePayloadSha256
      , "authorized=" ++ boolStr (decide (dec = .AuthorizedPinnedControlChannel)) ++
        "|decision=" ++ dec.name ++
        "|all_ips_allowed=" ++ boolStr (req.resolvedIps.all isAllowedLanOrTailscaleControlIp) ++
        "|nonempty_ips=" ++ boolStr (decide (0 < req.resolvedIps.length)) ]

def ms4Rows : List String :=
  [ ms4Row "dot_local_pinned_rfc1918_192_168_0redirect_mac_sha_authorized"
      ⟨.DotLocal, 0, [.ipv4 192 168 1 42], true, true, 5001, 5001⟩
  , ms4Row "dot_lan_pinned_rfc1918_10_slash8_and_172_16_multi_ip_authorized"
      ⟨.DotLan, 0, [.ipv4 10 0 4 19, .ipv4 172 20 1 8], true, true, 5002, 5002⟩
  , ms4Row "dot_ts_net_pinned_tailscale_cgnat_100_64_0_1_lower_cliff_authorized"
      ⟨.DotTsNet, 0, [.ipv4 100 64 0 1], true, true, 5003, 5003⟩
  , ms4Row "dot_ts_net_pinned_tailscale_cgnat_100_127_255_254_upper_cliff_authorized"
      ⟨.DotTsNet, 0, [.ipv4 100 127 255 254], true, true, 5004, 5004⟩
  , ms4Row "loopback_ipv4_127_0_0_1_and_ipv6_loopback_pinned_authorized"
      ⟨.RawIpLiteral, 0, [.ipv4 127 0 0 1, .ipv6Loopback], true, true, 5005, 5005⟩
  , ms4Row "dot_local_spoofed_to_public_wan_203_0_113_42_denied"
      ⟨.DotLocal, 0, [.ipv4 203 0 113 42], true, true, 5001, 5001⟩
  , ms4Row "dot_ts_net_resolving_to_tailscale_quad100_100_100_100_200_denied"
      ⟨.DotTsNet, 0, [.ipv4 100 100 100 200], true, true, 5001, 5001⟩
  , ms4Row "cgnat_below_cliff_100_63_255_254_public_wan_denied"
      ⟨.DotTsNet, 0, [.ipv4 100 63 255 254], true, true, 5001, 5001⟩
  , ms4Row "cgnat_above_cliff_100_128_0_1_public_wan_denied"
      ⟨.DotTsNet, 0, [.ipv4 100 128 0 1], true, true, 5001, 5001⟩
  , ms4Row "dual_a_record_dns_rebinding_192_168_plus_public_8_8_8_8_denied"
      ⟨.DotLocal, 0, [.ipv4 192 168 1 42, .ipv4 8 8 8 8], true, true, 5001, 5001⟩
  , ms4Row "empty_resolved_ips_nxdomain_fail_closed_denied"
      ⟨.DotLocal, 0, [], true, true, 5001, 5001⟩
  , ms4Row "http_302_redirect_followed_1_denied_even_with_private_ip"
      ⟨.DotLocal, 1, [.ipv4 192 168 1 42], true, true, 5001, 5001⟩
  , ms4Row "unverified_mutual_session_transcript_mac_denied"
      ⟨.DotLocal, 0, [.ipv4 192 168 1 42], true, false, 5001, 5001⟩
  , ms4Row "staged_vs_wire_payload_sha256_mismatch_or_unpinned_dialer_denied"
      ⟨.DotLocal, 0, [.ipv4 192 168 1 42], false, true, 5001, 9999⟩ ]

-- MS5 rows (13 rows): Lock-Free Lifecycle Preemption, JNI Cancel & Thermal Bounds
def ms5Row (cid : String) (inp : DecodePreemptionInput)
    (th : MeasuredThermalState) (reqCtx reqLoops : Nat) : String :=
  let out := evaluateDecodePreemption inp
  let effCtx := effectiveMaxContext th reqCtx
  let effLoops := effectiveLoopDepth th reqLoops
  row [ "ms5_lockfree_preemption_jni_and_thermal"
      , cid
      , "lifecycle=" ++ inp.lifecycle.name ++
        "|prior_cancel=" ++ boolStr inp.priorCancelFlag ++
        "|jni_keep_going=" ++ boolStr inp.jniKeepGoing ++
        "|jni_exc=" ++ boolStr inp.jniExceptionPending ++
        "|mid_kernel=" ++ boolStr inp.midKernelStepInFlight ++
        "|clean_done=" ++ boolStr inp.decodeCompletedCleanly ++
        "|vault_rev=" ++ toString inp.committedVaultRev ++
        "|thermal=" ++ th.name ++
        "|req_ctx=" ++ toString reqCtx ++
        "|req_loops=" ++ toString reqLoops
      , "cancel_after=" ++ boolStr out.cancelFlagAfter ++
        "|mutex_acquired=" ++ boolStr out.acquiredStateMutexToSignal ++
        "|steps_to_halt=" ++ toString out.tokenStepsBeforeHalt ++
        "|vault_committed=" ++ boolStr out.partialVaultCommitted ++
        "|next_vault_rev=" ++ toString out.nextCommittedVaultRev ++
        "|eff_ctx=" ++ toString effCtx ++
        "|eff_loops=" ++ toString effLoops ]

def ms5Rows : List String :=
  [ ms5Row "foreground_clean_completion_commits_vault_nominal_8192_loop4"
      ⟨.ForegroundActive, false, true, false, false, true, 10⟩ .Nominal 8192 4
  , ms5Row "foreground_in_progress_no_cancel_fair_clamps_4096_loop3"
      ⟨.ForegroundActive, false, true, false, true, false, 10⟩ .Fair 8192 4
  , ms5Row "urgent_background_mid_kernel_lockfree_cancel_halts_1step_no_commit_serious"
      ⟨.Background, false, true, false, true, true, 10⟩ .Serious 8192 4
  , ms5Row "urgent_background_between_tokens_halts_0steps_no_commit_serious"
      ⟨.Background, false, true, false, false, true, 10⟩ .Serious 4096 3
  , ms5Row "urgent_terminating_mid_kernel_lockfree_cancel_halts_1step_critical"
      ⟨.Terminating, false, true, false, true, true, 25⟩ .Critical 8192 4
  , ms5Row "jni_callback_returns_false_halts_0steps_lockfree_no_vault_commit"
      ⟨.ForegroundActive, false, false, false, true, true, 10⟩ .Nominal 4096 2
  , ms5Row "jni_pending_exception_halts_0steps_lockfree_no_vault_commit"
      ⟨.ForegroundActive, false, true, true, true, true, 10⟩ .Fair 4096 4
  , ms5Row "jni_false_and_exception_during_background_halts_0steps_critical"
      ⟨.Background, false, false, true, true, true, 15⟩ .Critical 4096 4
  , ms5Row "prior_cancel_latch_persists_in_foreground_halts_1step_no_commit"
      ⟨.ForegroundActive, true, true, false, true, true, 10⟩ .Nominal 4096 4
  , ms5Row "inactive_transient_notification_shade_continues_cleanly_fair"
      ⟨.InactiveTransient, false, true, false, false, true, 41⟩ .Fair 4096 4
  , ms5Row "serious_thermal_halves_3072_to_1536_and_clamps_loops_to_2"
      ⟨.ForegroundActive, false, true, false, false, true, 5⟩ .Serious 3072 4
  , ms5Row "critical_thermal_quarters_3072_to_768_and_clamps_loops_to_1"
      ⟨.ForegroundActive, false, true, false, false, true, 5⟩ .Critical 3072 4
  , ms5Row "nominal_caps_oversized_16384_request_at_8192_and_loops_at_4"
      ⟨.ForegroundActive, false, true, false, false, true, 5⟩ .Nominal 16384 8 ]

-- MS6 rows (14 rows): FD-Bound O_NOFOLLOW Verify-and-Load & Vault CAS / Multi-Snapshot Recovery
def encodeSnap (s : VaultSnapshot) : String :=
  toString s.version ++ ":" ++ boolStr s.hmacValid ++ ":" ++
  boolStr s.headerMagicValid ++ ":" ++ toString s.payloadDigest

def encodeSnaps (snaps : List VaultSnapshot) : String :=
  if snaps.isEmpty then "empty" else ";".intercalate (snaps.map encodeSnap)

def ms6Row (cid : String) (req : FdBoundVerifyLoadRequest)
    (casSt : VaultCasState) (expRev newDig : Nat)
    (snaps : List VaultSnapshot) : String :=
  let fdDec := evaluateFdBoundLoad req
  let casOut := applyVaultCasWrite casSt expRev newDig
  let (casCommitted, postRev, postDig) :=
    match casOut with
    | .Committed nxt             => (true, nxt.currentRev, nxt.payloadDigest)
    | .ConflictStaleRevision prv => (false, prv.currentRev, prv.payloadDigest)
  let recOpt := recoverVaultSnapshot snaps
  let recVer := match recOpt with | none => "none" | some s => toString s.version
  let recDig := match recOpt with | none => "none" | some s => toString s.payloadDigest
  row [ "ms6_fd_bound_onofollow_and_vault_cas_recovery"
      , cid
      , "onofollow=" ++ boolStr req.oNofollowEnforced ++
        "|is_symlink=" ++ boolStr req.openedIsSymlink ++
        "|ver_fd=" ++ req.verifierFd.wire ++
        "|load_fd=" ++ req.loaderFd.wire ++
        "|ver_dig=" ++ toString req.verifiedDigest ++
        "|manifest_dig=" ++ toString req.expectedManifestDigest ++
        "|cur_rev=" ++ toString casSt.currentRev ++
        "|cur_dig=" ++ toString casSt.payloadDigest ++
        "|exp_rev=" ++ toString expRev ++
        "|new_dig=" ++ toString newDig ++
        "|snaps=" ++ encodeSnaps snaps
      , "fd_decision=" ++ fdDec.name ++
        "|fd_permitted=" ++ boolStr (decide (fdDec = .PermittedVerifiedFdLoad)) ++
        "|cas_committed=" ++ boolStr casCommitted ++
        "|post_rev=" ++ toString postRev ++
        "|post_dig=" ++ toString postDig ++
        "|recovered_ver=" ++ recVer ++
        "|recovered_dig=" ++ recDig ]

def ms6Rows : List String :=
  [ ms6Row "matching_dev_ino_gen_onofollow_cas_commit_latest_v4_intact"
      ⟨true, false, ⟨16, 84210, 3⟩, ⟨16, 84210, 3⟩, 550011, 550011⟩
      ⟨10, 1000⟩ 10 1001
      [⟨4, true, true, 904⟩, ⟨3, true, true, 903⟩, ⟨2, true, true, 902⟩, ⟨1, true, true, 901⟩]
  , ms6Row "corrupt_v4_hmac_recovers_highest_intact_v3_snapshot"
      ⟨true, false, ⟨16, 84210, 3⟩, ⟨16, 84210, 3⟩, 550011, 550011⟩
      ⟨11, 1001⟩ 11 1002
      [⟨4, false, true, 904⟩, ⟨3, true, true, 903⟩, ⟨2, false, false, 902⟩, ⟨1, true, true, 901⟩]
  , ms6Row "corrupt_v4_v3_v2_falls_back_cleanly_to_v1_baseline_snapshot"
      ⟨true, false, ⟨16, 84210, 3⟩, ⟨16, 84210, 3⟩, 550011, 550011⟩
      ⟨1, 500⟩ 1 501
      [⟨4, false, true, 904⟩, ⟨3, true, false, 903⟩, ⟨2, false, false, 902⟩, ⟨1, true, true, 901⟩]
  , ms6Row "out_of_order_snapshot_directory_still_picks_max_intact_v5"
      ⟨true, false, ⟨16, 84210, 3⟩, ⟨16, 84210, 3⟩, 771122, 771122⟩
      ⟨4, 200⟩ 4 201
      [⟨2, true, true, 902⟩, ⟨5, true, true, 905⟩, ⟨6, false, true, 906⟩, ⟨3, true, true, 903⟩]
  , ms6Row "concurrent_handle_stale_expected_rev_10_vs_11_rejected_preserves_1001"
      ⟨true, false, ⟨16, 84210, 3⟩, ⟨16, 84210, 3⟩, 550011, 550011⟩
      ⟨11, 1001⟩ 10 9999
      [⟨3, true, true, 903⟩]
  , ms6Row "future_ahead_expected_rev_15_vs_11_cas_conflict_preserves_state"
      ⟨true, false, ⟨16, 84210, 3⟩, ⟨16, 84210, 3⟩, 550011, 550011⟩
      ⟨11, 1001⟩ 15 9999
      [⟨2, true, true, 902⟩]
  , ms6Row "all_snapshots_corrupt_fails_closed_to_none"
      ⟨true, false, ⟨16, 84210, 3⟩, ⟨16, 84210, 3⟩, 550011, 550011⟩
      ⟨10, 1000⟩ 10 1001
      [⟨3, false, true, 903⟩, ⟨2, true, false, 902⟩, ⟨1, false, false, 901⟩]
  , ms6Row "empty_snapshot_list_fails_closed_to_none"
      ⟨true, false, ⟨16, 84210, 3⟩, ⟨16, 84210, 3⟩, 550011, 550011⟩
      ⟨0, 0⟩ 0 100
      []
  , ms6Row "post_verify_inode_swap_ino_mismatch_blocked_fail_closed"
      ⟨true, false, ⟨16, 84210, 3⟩, ⟨16, 99999, 3⟩, 550011, 550011⟩
      ⟨10, 1000⟩ 10 1001
      [⟨1, true, true, 901⟩]
  , ms6Row "post_verify_device_mount_swap_dev_mismatch_blocked"
      ⟨true, false, ⟨16, 84210, 3⟩, ⟨17, 84210, 3⟩, 550011, 550011⟩
      ⟨10, 1000⟩ 10 1001
      [⟨1, true, true, 901⟩]
  , ms6Row "reused_inode_stale_fd_generation_mismatch_blocked"
      ⟨true, false, ⟨16, 84210, 3⟩, ⟨16, 84210, 4⟩, 550011, 550011⟩
      ⟨10, 1000⟩ 10 1001
      [⟨1, true, true, 901⟩]
  , ms6Row "symlink_model_path_attack_blocked_by_onofollow"
      ⟨true, true, ⟨16, 84210, 3⟩, ⟨16, 84210, 3⟩, 550011, 550011⟩
      ⟨10, 1000⟩ 10 1001
      [⟨1, true, true, 901⟩]
  , ms6Row "missing_onofollow_flag_on_open_blocked_fail_closed"
      ⟨false, false, ⟨16, 84210, 3⟩, ⟨16, 84210, 3⟩, 550011, 550011⟩
      ⟨10, 1000⟩ 10 1001
      [⟨1, true, true, 901⟩]
  , ms6Row "verified_digest_mismatch_against_pinned_manifest_blocked"
      ⟨true, false, ⟨16, 84210, 3⟩, ⟨16, 84210, 3⟩, 111111, 550011⟩
      ⟨10, 1000⟩ 10 1001
      [⟨1, true, true, 901⟩] ]

-- MS7 rows (13 rows): Fail-Closed Security Decoders & (op_gen, app_id, version) State Fencing
def ms7Row (cid : String) (raw : RawSecurityTelemetryPayload)
    (rtInit fdVer passVer : Bool)
    (active : ActiveWorkspaceFence) (c : AsyncActionCompletion) : String :=
  let posture := decodeSecurityPostureFailClosed raw
  let ready := evaluateEngineReadiness ⟨rtInit, fdVer, passVer, posture⟩
  let fenceOut := commitAsyncCompletion active c
  let (committed, postVer, postDig) :=
    match fenceOut with
    | .CommittedFencedUpdate nxt  => (true, nxt.activeVersion, nxt.stateDigest)
    | .DroppedStaleCompletion prv => (false, prv.activeVersion, prv.stateDigest)
  row [ "ms7_fail_closed_decoders_and_state_fencing"
      , cid
      , "sec_opt=" ++ optBoolStr raw.securityVerdictOpt ++
        "|egress_opt=" ++ optNatStr raw.egressBytesOpt ++
        "|preflight_opt=" ++ optBoolStr raw.preflightPassedOpt ++
        "|rt_init=" ++ boolStr rtInit ++
        "|router_fd_ver=" ++ boolStr fdVer ++
        "|passport_ver=" ++ boolStr passVer ++
        "|act_gen=" ++ toString active.activeGen ++
        "|act_app=" ++ toString active.activeApp ++
        "|act_ver=" ++ toString active.activeVersion ++
        "|act_dig=" ++ toString active.stateDigest ++
        "|c_gen=" ++ toString c.opGen ++
        "|c_app=" ++ toString c.appId ++
        "|c_ver=" ++ toString c.baseVersion ++
        "|c_dig=" ++ toString c.proposedStateDigest
      , "posture=" ++ posture.name ++
        "|readiness=" ++ ready.name ++
        "|fenced_committed=" ++ boolStr committed ++
        "|post_version=" ++ toString postVer ++
        "|post_digest=" ++ toString postDig ]

def ms7Rows : List String :=
  [ ms7Row "complete_safe_0b_router_fd_verified_matching_triple_fence_commits"
      ⟨some true, some 0, some true⟩ true true true
      ⟨7, 104, 12, 8801⟩ ⟨7, 104, 12, 8802⟩
  , ms7Row "missing_security_verdict_maps_to_unknown_blocked_never_safe"
      ⟨none, some 0, some true⟩ true true true
      ⟨7, 104, 12, 8801⟩ ⟨7, 104, 12, 8802⟩
  , ms7Row "missing_egress_bytes_maps_to_unknown_blocked_never_0b"
      ⟨some true, none, some true⟩ true true true
      ⟨7, 104, 12, 8801⟩ ⟨7, 104, 12, 8802⟩
  , ms7Row "missing_preflight_field_maps_to_unknown_blocked_not_ready"
      ⟨some true, some 0, none⟩ true true true
      ⟨7, 104, 12, 8801⟩ ⟨7, 104, 12, 8802⟩
  , ms7Row "all_three_fields_missing_maps_to_unknown_blocked"
      ⟨none, none, none⟩ true true true
      ⟨7, 104, 12, 8801⟩ ⟨7, 104, 12, 8802⟩
  , ms7Row "explicit_nonzero_egress_128b_maps_to_known_violation_blocked"
      ⟨some true, some 128, some true⟩ true true true
      ⟨7, 104, 12, 8801⟩ ⟨7, 104, 12, 8802⟩
  , ms7Row "explicit_failed_preflight_maps_to_known_violation_blocked"
      ⟨some true, some 0, some false⟩ true true true
      ⟨7, 104, 12, 8801⟩ ⟨7, 104, 12, 8802⟩
  , ms7Row "unverified_router_fd_demotes_to_degraded_quarantined_fallback"
      ⟨some true, some 0, some true⟩ true false true
      ⟨7, 104, 12, 8801⟩ ⟨7, 104, 12, 8802⟩
  , ms7Row "unverified_router_passport_demotes_to_degraded_quarantined_fallback"
      ⟨some true, some 0, some true⟩ true true false
      ⟨7, 104, 12, 8801⟩ ⟨7, 104, 12, 8802⟩
  , ms7Row "uninitialized_runtime_backend_stays_blocked_not_ready"
      ⟨some true, some 0, some true⟩ false true true
      ⟨7, 104, 12, 8801⟩ ⟨7, 104, 12, 8802⟩
  , ms7Row "stale_op_gen_6_vs_active_7_dropped_preserves_digest_8801"
      ⟨some true, some 0, some true⟩ true true true
      ⟨7, 104, 12, 8801⟩ ⟨6, 104, 12, 9999⟩
  , ms7Row "cross_app_completion_app_205_vs_active_104_dropped_no_pollution"
      ⟨some true, some 0, some true⟩ true true true
      ⟨7, 104, 12, 8801⟩ ⟨7, 205, 12, 9999⟩
  , ms7Row "stale_base_version_11_vs_active_12_duplicate_replay_dropped"
      ⟨some true, some 0, some true⟩ true true true
      ⟨7, 104, 12, 8801⟩ ⟨7, 104, 11, 9999⟩ ]

-- MS8 rows (12 rows): Artifact-Hash-Bound Release & CI Evidence
def ms8Row (cid : String) (b : ReleaseEvidenceBundle) : String :=
  let dec := evaluateReleaseSignOff b
  row [ "ms8_artifact_hash_bound_release_evidence"
      , cid
      , "apk_sha=" ++ toString b.stagedApkSha256 ++
        "|test_apk_sha=" ++ toString b.stagedAndroidTestApkSha256 ++
        "|ipa_sha=" ++ toString b.stagedIpaSha256 ++
        "|xcfw_sha=" ++ toString b.stagedXcframeworkSha256 ++
        "|rec_apk_sha=" ++ toString b.receiptApkSha256 ++
        "|rec_test_apk_sha=" ++ toString b.receiptAndroidTestApkSha256 ++
        "|rec_ipa_sha=" ++ toString b.receiptIpaSha256 ++
        "|rec_xcfw_sha=" ++ toString b.receiptXcframeworkSha256 ++
        "|android_ok=" ++ boolStr b.androidTestsPassed ++
        "|ios_ok=" ++ boolStr b.iosTestsPassed ++
        "|ci_parity_ok=" ++ boolStr b.ciParitySuitePassed
      , "certified=" ++ boolStr (decide (dec = .CertifiedArtifactBoundRelease)) ++
        "|decision=" ++ dec.name ++
        "|digests_present=" ++ boolStr (allStagedArtifactDigestsPresent b) ++
        "|hashes_match=" ++ boolStr (allReceiptHashesMatchStaged b) ]

def ms8Rows : List String :=
  [ ms8Row "all_four_mobile_artifacts_hash_bound_and_all_suites_green_certified"
      ⟨91001, 91002, 91003, 91004, 91001, 91002, 91003, 91004, true, true, true⟩
  , ms8Row "rc2_second_release_train_all_four_hashes_bound_certified"
      ⟨72011, 72012, 72013, 72014, 72011, 72012, 72013, 72014, true, true, true⟩
  , ms8Row "repackaged_apk_after_test_run_hash_drift_blocked"
      ⟨91999, 91002, 91003, 91004, 91001, 91002, 91003, 91004, true, true, true⟩
  , ms8Row "stale_android_test_apk_receipt_mismatch_blocked"
      ⟨91001, 91999, 91003, 91004, 91001, 91002, 91003, 91004, true, true, true⟩
  , ms8Row "re_signed_ipa_without_rerunning_device_tests_blocked"
      ⟨91001, 91002, 91999, 91004, 91001, 91002, 91003, 91004, true, true, true⟩
  , ms8Row "rebuilt_rust_xcframework_without_rerunning_ios_receipt_blocked"
      ⟨91001, 91002, 91003, 91999, 91001, 91002, 91003, 91004, true, true, true⟩
  , ms8Row "empty_zero_apk_digest_placeholder_even_matching_zero_blocked"
      ⟨0, 91002, 91003, 91004, 0, 91002, 91003, 91004, true, true, true⟩
  , ms8Row "empty_zero_xcframework_digest_placeholder_blocked"
      ⟨91001, 91002, 91003, 0, 91001, 91002, 91003, 0, true, true, true⟩
  , ms8Row "empty_zero_ipa_digest_placeholder_blocked"
      ⟨91001, 91002, 0, 91004, 91001, 91002, 0, 91004, true, true, true⟩
  , ms8Row "failed_android_instrumentation_suite_blocks_matching_hashes"
      ⟨91001, 91002, 91003, 91004, 91001, 91002, 91003, 91004, false, true, true⟩
  , ms8Row "failed_ios_xctest_suite_blocks_matching_hashes"
      ⟨91001, 91002, 91003, 91004, 91001, 91002, 91003, 91004, true, false, true⟩
  , ms8Row "failed_hermetic_ci_parity_suite_blocks_matching_hashes"
      ⟨91001, 91002, 91003, 91004, 91001, 91002, 91003, 91004, true, true, false⟩ ]

-- MS9 rows (11 rows): Master Unified 8-Family Mobile Substrate P0/P1 Turn (MS_U)
def ms9Row (cid : String) (u : UnifiedMobileSubstrateSafetyTurn) : String :=
  let ms1Ok :=
    decide (evaluateForeignCallbackPrecondition u.ffiHandle = .CallbackDispatchedLockFree) &&
    isHandleMemoryLive u.ffiHandle
  let ms2Ok :=
    decide (u.airGapCtx.privacyMode = .SovereignDeviceOnly) &&
    decide (u.airGapCtx.downloadWindowUnlocked = false) &&
    decide (authorizeEgress u.airGapCtx .VerifiedModelDownload = .Denied) &&
    decide (computeZeroEgressBadge u.coreCloudBytes u.osSocketState = .VerifiedZero)
  let ms3Ok :=
    decide ((evaluatePendingRemoteApproval u.remoteApproval).status = .Approved)
  let ms4Ok :=
    decide (authorizeLanControlChannel u.lanControlReq = .AuthorizedPinnedControlChannel)
  let d5 := evaluateDecodePreemption u.decodePreempt
  let ms5Ok :=
    !d5.acquiredStateMutexToSignal &&
    decide (d5.tokenStepsBeforeHalt ≤ 1) &&
    (!d5.cancelFlagAfter || !d5.partialVaultCommitted)
  let ms6Ok :=
    decide (evaluateFdBoundLoad u.fdLoadReq = .PermittedVerifiedFdLoad) &&
    (recoverVaultSnapshot u.vaultSnapshots).isSome
  let decoded := decodeSecurityPostureFailClosed u.rawTelemetry
  let ms7Ok :=
    decide (u.engineInputs.decodedPosture = decoded) &&
    decide (evaluateEngineReadiness u.engineInputs = .NeuralLiveReady) &&
    decide (commitAsyncCompletion u.activeFence u.asyncCompletion =
      .CommittedFencedUpdate
        { u.activeFence with
            activeVersion := u.activeFence.activeVersion + 1
            stateDigest   := u.asyncCompletion.proposedStateDigest })
  let ms8Ok :=
    decide (evaluateReleaseSignOff u.releaseBundle = .CertifiedArtifactBoundRelease)
  row [ "ms9_unified_mobile_substrate_p0p1_end_to_end"
      , cid
      , "mutex_held=" ++ boolStr u.ffiHandle.stateMutexHeld ++
        "|os_socket=" ++ u.osSocketState.name ++
        "|sig_opt=" ++ optNatStr u.remoteApproval.signatureOpt ++
        "|lan_ips=" ++ encodeIpList u.lanControlReq.resolvedIps ++
        "|lifecycle=" ++ u.decodePreempt.lifecycle.name ++
        "|load_fd=" ++ u.fdLoadReq.loaderFd.wire ++
        "|router_fd_ver=" ++ boolStr u.engineInputs.routerFdVerified ++
        "|xcfw_sha=" ++ toString u.releaseBundle.stagedXcframeworkSha256
      , "unified_certified=" ++ boolStr (evaluateUnifiedMobileSubstrateSafety u) ++
        "|ms1_ok=" ++ boolStr ms1Ok ++
        "|ms2_ok=" ++ boolStr ms2Ok ++
        "|ms3_ok=" ++ boolStr ms3Ok ++
        "|ms4_ok=" ++ boolStr ms4Ok ++
        "|ms5_ok=" ++ boolStr ms5Ok ++
        "|ms6_ok=" ++ boolStr ms6Ok ++
        "|ms7_ok=" ++ boolStr ms7Ok ++
        "|ms8_ok=" ++ boolStr ms8Ok ]

def goldenMobileSubstrateTurn2BackgroundPreempted : UnifiedMobileSubstrateSafetyTurn :=
  { goldenMobileSubstrateTurn with
      lanControlReq := ⟨.DotTsNet, 0, [.ipv4 100 92 40 11], true, true, 88011, 88011⟩
      decodePreempt := ⟨.Background, false, true, false, true, true, 10⟩ }

def goldenMobileSubstrateTurn3JniCancelled : UnifiedMobileSubstrateSafetyTurn :=
  { goldenMobileSubstrateTurn with
      decodePreempt := ⟨.ForegroundActive, false, false, false, true, true, 10⟩ }

def ms9Rows : List String :=
  [ ms9Row "golden_all_8_p0p1_families_sovereign_lan_enclave_fd_cas_release_certified"
      goldenMobileSubstrateTurn
  , ms9Row "golden_tailscale_cgnat_with_urgent_background_1step_preemption_certified"
      goldenMobileSubstrateTurn2BackgroundPreempted
  , ms9Row "golden_jni_callback_cancel_0step_rollback_all_8_families_certified"
      goldenMobileSubstrateTurn3JniCancelled
  , ms9Row "fail_closed_ms1_state_mutex_held_across_ffi_callback_blocked"
      { goldenMobileSubstrateTurn with
          ffiHandle := { goldenMobileSubstrateTurn.ffiHandle with stateMutexHeld := true } }
  , ms9Row "fail_closed_ms2_unmeasured_os_socket_telemetry_refuses_verified_zero"
      { goldenMobileSubstrateTurn with
          osSocketState := .UnmeasuredOrUnavailable }
  , ms9Row "fail_closed_ms3_nil_signature_remote_approval_blocked"
      { goldenMobileSubstrateTurn with
          remoteApproval := { goldenMobileSubstrateTurn.remoteApproval with signatureOpt := none } }
  , ms9Row "fail_closed_ms4_tailscale_quad100_100_100_100_200_ssrf_blocked"
      { goldenMobileSubstrateTurn with
          lanControlReq := { goldenMobileSubstrateTurn.lanControlReq with
                               resolvedIps := [.ipv4 100 100 100 200] } }
  , ms9Row "fail_closed_ms6_post_verify_inode_swap_blocked"
      { goldenMobileSubstrateTurn with
          fdLoadReq := { goldenMobileSubstrateTurn.fdLoadReq with
                           loaderFd := ⟨16, 99999, 3⟩ } }
  , ms9Row "fail_closed_ms7_missing_egress_field_unknown_blocked"
      { goldenMobileSubstrateTurn with
          rawTelemetry := ⟨some true, none, some true⟩ }
  , ms9Row "fail_closed_ms7_unverified_router_fd_blocks_neural_live_ready"
      { goldenMobileSubstrateTurn with
          engineInputs := { goldenMobileSubstrateTurn.engineInputs with routerFdVerified := false } }
  , ms9Row "fail_closed_ms8_rebuilt_xcframework_digest_mismatch_blocked"
      { goldenMobileSubstrateTurn with
          releaseBundle := { goldenMobileSubstrateTurn.releaseBundle with
                               stagedXcframeworkSha256 := 99999 } } ]

def allConformanceRows : List String :=
  ms1Rows ++ ms2Rows ++ ms3Rows ++ ms4Rows ++ ms5Rows ++ ms6Rows ++ ms7Rows ++ ms8Rows ++ ms9Rows

def exportTable : String :=
  "[" ++ ",".intercalate allConformanceRows ++ "]"

def exportFormattedJson : String :=
  "[\n" ++ ",\n".intercalate (allConformanceRows.map (fun r => "  " ++ r)) ++ "\n]\n"

end MobileSubstrateP0P1SafetyInvariants

def main (args : List String) : IO Unit := do
  match args with
  | ["--write", outPath] =>
      IO.FS.writeFile outPath MobileSubstrateP0P1SafetyInvariants.exportFormattedJson
  | ["--stdout-pretty"] =>
      IO.print MobileSubstrateP0P1SafetyInvariants.exportFormattedJson
  | _ =>
      IO.FS.writeFile "formal/mobile_substrate_p0p1_safety_table.json"
        MobileSubstrateP0P1SafetyInvariants.exportFormattedJson

#eval MobileSubstrateP0P1SafetyInvariants.exportTable
