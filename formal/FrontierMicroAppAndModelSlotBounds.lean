/-
  selfware mobile Model #31 (Mobile Model #20): Frontier Sensor Micro-Apps,
  `SWPQP1` Multi-QR Reassembly Integrity & Calm-Launch Pinned-STT / Low-RAM
  `TurboQuant` Bounds — Core Lean 4 only (no Mathlib, zero proof escapes;
  every theorem is constructively proved in the Lean 4 kernel).

  Check with:
    `lean formal/FrontierMicroAppAndModelSlotBounds.lean`
    `lean --run formal/FrontierMicroAppAndModelSlotBounds.lean`
  (`scripts/check_formal.sh` checks every theorem and compares the `#eval`
  table against `formal/frontier_micro_app_model_slot_table.json`).

  What is proved (53 constructive theorems across 6 decidable domains + unified gate):
  * FMA1 (Passive BLE Co-Movement Persistence Privacy & Zero-TX Bound):
         Tracker persistence alerts trigger IF AND ONLY IF `txEmitted = false`,
         `rawMacPersistedToDisk = false`, `ephemeralHmacSalted = true`,
         `distinctDisplacementZones >= 3`, and `coMovementMinutes >= 15`.
         Stationary neighbor devices (`distinctDisplacementZones < 3`) NEVER
         trigger false-positive stalking alerts, `emittedRfMilliwatts = 0`,
         and `persistedRawMacBytes = 0`.
  * FMA2 (Read-Only NFC & Haptic Eyes-Free Checkpoint Non-Mutation & Undo Bound):
         NFC tag checkpoints reject `nfcWriteRequested = true` and tag-format/lock
         mutations fail-closed, assign `TaintLevel.untrustedPhysical` to all NDEF
         payloads (blocking unconfirmed privileged tools), and satisfy exact
         1-Tap Undo invertibility `applyUndo (applyCheckpoint s delta) delta = s`
         plus arbitrary-depth LIFO undo stack invertibility.
  * FMA3 (Rolling-Shutter PWM Flicker & Zero-Recording Acoustic Focus-Masker):
         Camera rolling-shutter LED PWM modulation analysis (`100..2400 Hz`,
         `2 * targetPwmHz <= lineReadoutHz`) and `300..3400 Hz` speech-band focus
         masking retain `persistedRawMediaBytes = 0` on disk, `ambientEgressBytes = 0`,
         and require `nonDiagnosticDisclaimerPresent = true`.
  * FMA4 (Pinned Cold-Install STT + VAD Calm-Launch `<= 250 MiB` Closure):
         Exact byte arithmetic proves `routerBytes = 190_794_208`
         (`functiongemma-270m-v5.0-master`) + `mirageBytes = 21_611_043`
         (`mirage-ui-51m-cact-q2`) + `sileroVadBytes = 639_383` (`0.61 MiB`) +
         `sttBytes` stays strictly `<= 262_144_000` (`250 MiB`) for BOTH
         `whisper-tiny-gguf-q5_0` (`29_875_738 B` -> `242_920_372 B` / `231.67 MiB`)
         and `moonshine-tiny-onnx-int8` (`28_109_347 B` -> `241_153_981 B` /
         `229.98 MiB`), while oversized `55 MiB` STT (`57_870_000 B` ->
         `270_914_634 B`) is rejected fail-closed.
  * FMA5 (Low-RAM `dg5`/`dg6` Android `TurboQuant` Survival Bound):
         Proves `availRamMb >= 700 ∧ availRamMb < 1800` selects
         `KvPrecision.turboquantK3v2`, clamps `maxLoops = 1`, forbids uncompressed
         `f16`/`q8_0` KV fail-closed, and preserves `>= 220 MiB` LMKD reserve
         headroom preventing OOM / LMKD thrash.
  * FMA6 (`SWQR1` Multi-QR `SWPQP1` Selective-Disclosure Reassembly Integrity):
         Proves multi-QR selective-disclosure proof reassembly accepts ONLY when
         `frameCount == expectedTotal ∧ allCrc32Valid == true ∧
         duplicateOrMissingIdx == false ∧ mlDsa65Valid == true ∧
         verifierNetworkBytes == 0` within `[1, 32]` bounded frame count.
-/

namespace FrontierMicroAppAndModelSlotBounds

/-! ## Unified Fail-Closed Typed Decision Outcome (`FrontierDecision`) -/

/-- Structured fail-closed decision outcomes across all six Frontier Micro-App,
    Pinned-STT Calm-Launch, Low-RAM `TurboQuant`, and `SWQR1` Multi-QR gates. -/
inductive FrontierDecision where
  | permittedBlePersistenceAlert
  | suppressedStationaryOrShortBle
  | blockedBlePrivacyOrTxViolation
  | permittedNfcHapticCheckpoint
  | blockedNfcWriteOrTaintEscalation
  | permittedEphemeralFlickerOrMasker
  | blockedMediaRetentionEgressOrAliasing
  | permittedCalmLaunchBundle
  | blockedCalmLaunchBudgetExceeded
  | permittedLowRamTurboQuantSurvival
  | blockedLowRamUncompressedOrOom
  | acceptedSwqr1Reassembly
  | rejectedSwqr1IntegrityFailure
  deriving DecidableEq, Repr

/-- Canonical wire identifier for each `FrontierDecision`. -/
def FrontierDecision.name : FrontierDecision → String
  | .permittedBlePersistenceAlert          => "permitted_ble_persistence_alert"
  | .suppressedStationaryOrShortBle        => "suppressed_stationary_or_short_ble"
  | .blockedBlePrivacyOrTxViolation        => "blocked_ble_privacy_or_tx_violation"
  | .permittedNfcHapticCheckpoint          => "permitted_nfc_haptic_checkpoint"
  | .blockedNfcWriteOrTaintEscalation      => "blocked_nfc_write_or_taint_escalation"
  | .permittedEphemeralFlickerOrMasker     => "permitted_ephemeral_flicker_or_masker"
  | .blockedMediaRetentionEgressOrAliasing => "blocked_media_retention_egress_or_aliasing"
  | .permittedCalmLaunchBundle             => "permitted_calm_launch_bundle"
  | .blockedCalmLaunchBudgetExceeded       => "blocked_calm_launch_budget_exceeded"
  | .permittedLowRamTurboQuantSurvival     => "permitted_low_ram_turboquant_survival"
  | .blockedLowRamUncompressedOrOom        => "blocked_low_ram_uncompressed_or_oom"
  | .acceptedSwqr1Reassembly               => "accepted_swqr1_reassembly"
  | .rejectedSwqr1IntegrityFailure         => "rejected_swqr1_integrity_failure"


/-! ## `FMA1` — Passive BLE Co-Movement Persistence Privacy & Zero-TX Bound -/

/-- Minimum distinct geographic displacement zones required before a co-moving
    BLE peripheral can trigger a persistence alert (`>= 3` zones). -/
def minDisplacementZones : Nat := 3

/-- Minimum continuous co-movement duration in minutes (`>= 15` minutes). -/
def minCoMovementMinutes : Nat := 15

/-- Passive BLE co-movement persistence observation candidate. -/
structure BleCoMovementObservation where
  txEmitted : Bool
  rawMacPersistedToDisk : Bool
  ephemeralHmacSalted : Bool
  distinctDisplacementZones : Nat
  coMovementMinutes : Nat
  deriving DecidableEq, Repr

/-- Fail-closed BLE co-movement persistence evaluator:
    1. Rejects any active RF transmission (`txEmitted = true`), raw BLE MAC disk
       persistence (`rawMacPersistedToDisk = true`), or missing rotating HMAC salt
       (`ephemeralHmacSalted = false`) fail-closed.
    2. Permits a tracker persistence alert ONLY when `distinctDisplacementZones >= 3`
       and `coMovementMinutes >= 15`.
    3. Calmly suppresses stationary neighbor devices (`< 3` zones) and brief
       encounters (`< 15` minutes) without false-positive stalking alarms. -/
def evaluateBleCoMovement (obs : BleCoMovementObservation) : FrontierDecision :=
  if obs.txEmitted || obs.rawMacPersistedToDisk || !obs.ephemeralHmacSalted then
    .blockedBlePrivacyOrTxViolation
  else if decide (minDisplacementZones ≤ obs.distinctDisplacementZones) &&
          decide (minCoMovementMinutes ≤ obs.coMovementMinutes) then
    .permittedBlePersistenceAlert
  else
    .suppressedStationaryOrShortBle

/-- Boolean predicate: true iff a BLE tracker co-movement stalking alert fires. -/
def bleTrackerPersistenceAlertTriggered (obs : BleCoMovementObservation) : Bool :=
  decide (evaluateBleCoMovement obs = .permittedBlePersistenceAlert)

/-- Emitted RF transmit power in milliwatts (`mW`) after passing `evaluateBleCoMovement`. -/
def emittedRfMilliwatts (obs : BleCoMovementObservation) : Nat :=
  if evaluateBleCoMovement obs ≠ .blockedBlePrivacyOrTxViolation && obs.txEmitted then
    100
  else
    0

/-- Raw 48-bit BLE MAC bytes persisted to non-volatile disk after `evaluateBleCoMovement`. -/
def persistedRawMacBytes (obs : BleCoMovementObservation) : Nat :=
  if evaluateBleCoMovement obs ≠ .blockedBlePrivacyOrTxViolation && obs.rawMacPersistedToDisk then
    6
  else
    0

/-- FMA1a (Headline BLE Persistence Alert Biconditional): A BLE co-movement persistence
    alert triggers IF AND ONLY IF `txEmitted = false`, `rawMacPersistedToDisk = false`,
    `ephemeralHmacSalted = true`, `distinctDisplacementZones >= 3`, and
    `coMovementMinutes >= 15`. -/
theorem fma1_tracker_alert_iff (obs : BleCoMovementObservation) :
    bleTrackerPersistenceAlertTriggered obs = true ↔
      (obs.txEmitted = false ∧
       obs.rawMacPersistedToDisk = false ∧
       obs.ephemeralHmacSalted = true ∧
       3 ≤ obs.distinctDisplacementZones ∧
       15 ≤ obs.coMovementMinutes) := by
  unfold bleTrackerPersistenceAlertTriggered evaluateBleCoMovement
    minDisplacementZones minCoMovementMinutes
  cases obs.txEmitted <;>
    cases obs.rawMacPersistedToDisk <;>
    cases obs.ephemeralHmacSalted <;>
    by_cases hZ : 3 ≤ obs.distinctDisplacementZones <;>
    by_cases hM : 15 ≤ obs.coMovementMinutes <;>
    simp [hZ, hM]

/-- FMA1b (Stationary Neighbor Zero False-Positive Guarantee): Any stationary neighbor
    device observed across fewer than 3 distinct displacement zones
    (`distinctDisplacementZones < 3`) NEVER triggers a stalking persistence alert. -/
theorem fma1_stationary_neighbor_never_triggers_alert (obs : BleCoMovementObservation)
    (hStat : obs.distinctDisplacementZones < 3) :
    bleTrackerPersistenceAlertTriggered obs = false := by
  cases hTrig : bleTrackerPersistenceAlertTriggered obs with
  | false => rfl
  | true =>
      have hAll := (fma1_tracker_alert_iff obs).mp hTrig
      have hGe : 3 ≤ obs.distinctDisplacementZones := hAll.2.2.2.1
      omega

/-- FMA1c (Transient Passerby Zero False-Positive Guarantee): Any brief encounter
    under 15 minutes (`coMovementMinutes < 15`) NEVER triggers a stalking alert. -/
theorem fma1_transient_passerby_never_triggers_alert (obs : BleCoMovementObservation)
    (hShort : obs.coMovementMinutes < 15) :
    bleTrackerPersistenceAlertTriggered obs = false := by
  cases hTrig : bleTrackerPersistenceAlertTriggered obs with
  | false => rfl
  | true =>
      have hAll := (fma1_tracker_alert_iff obs).mp hTrig
      have hGe : 15 ≤ obs.coMovementMinutes := hAll.2.2.2.2
      omega

/-- FMA1d (Zero-TX Fail-Closed): Any BLE scan attempting active RF transmission
    (`txEmitted = true`) is blocked fail-closed and never triggers an alert. -/
theorem fma1_tx_emitted_blocks_fail_closed (obs : BleCoMovementObservation)
    (hTx : obs.txEmitted = true) :
    evaluateBleCoMovement obs = .blockedBlePrivacyOrTxViolation ∧
    bleTrackerPersistenceAlertTriggered obs = false := by
  unfold bleTrackerPersistenceAlertTriggered evaluateBleCoMovement
  simp [hTx]

/-- FMA1e (MAC Privacy & Rotating Ephemeral Salt Gate): Persisting raw BLE MAC bytes
    to disk or omitting ephemeral HMAC salting blocks fail-closed. -/
theorem fma1_raw_mac_or_unsalted_blocks_fail_closed (obs : BleCoMovementObservation)
    (hPriv : obs.rawMacPersistedToDisk = true ∨ obs.ephemeralHmacSalted = false) :
    evaluateBleCoMovement obs = .blockedBlePrivacyOrTxViolation ∧
    bleTrackerPersistenceAlertTriggered obs = false := by
  unfold bleTrackerPersistenceAlertTriggered evaluateBleCoMovement
  rcases hPriv with hMac | hSalt
  · simp [hMac]
  · simp [hSalt]

/-- FMA1f (Zero Emitted RF Power Invariant): `emittedRfMilliwatts obs = 0` holds
    unconditionally across all BLE co-movement observations. -/
theorem fma1_emitted_rf_milliwatts_always_zero (obs : BleCoMovementObservation) :
    emittedRfMilliwatts obs = 0 := by
  unfold emittedRfMilliwatts evaluateBleCoMovement
  cases obs.txEmitted <;> simp

/-- FMA1g (Zero Persisted Raw MAC Bytes Invariant): `persistedRawMacBytes obs = 0`
    holds unconditionally across all BLE co-movement observations. -/
theorem fma1_persisted_raw_mac_bytes_always_zero (obs : BleCoMovementObservation) :
    persistedRawMacBytes obs = 0 := by
  unfold persistedRawMacBytes evaluateBleCoMovement
  cases obs.txEmitted <;> cases obs.rawMacPersistedToDisk <;> simp

/-- FMA1h (Clean Stationary Neighbor Calm Suppression): A privacy-compliant passive
    observation (`txEmitted = false`, `rawMacPersistedToDisk = false`,
    `ephemeralHmacSalted = true`) with `distinctDisplacementZones < 3` resolves
    specifically to `FrontierDecision.suppressedStationaryOrShortBle`. -/
theorem fma1_clean_stationary_neighbor_calm_suppressed (obs : BleCoMovementObservation)
    (hTx : obs.txEmitted = false)
    (hMac : obs.rawMacPersistedToDisk = false)
    (hSalt : obs.ephemeralHmacSalted = true)
    (hStat : obs.distinctDisplacementZones < 3) :
    evaluateBleCoMovement obs = .suppressedStationaryOrShortBle := by
  unfold evaluateBleCoMovement minDisplacementZones
  have hNotZ : ¬ (3 ≤ obs.distinctDisplacementZones) := by omega
  simp [hTx, hMac, hSalt, hNotZ]


/-! ## `FMA2` — Read-Only NFC & Haptic Eyes-Free Checkpoint Non-Mutation & Undo Bound -/

/-- Three-point physical-world input taint lattice matching Model #30 (`IFS3`). -/
inductive TaintLevel where
  | trustedLocal
  | contextualDerived
  | untrustedPhysical
  deriving DecidableEq, Repr

/-- Canonical wire identifier for each `TaintLevel`. -/
def TaintLevel.name : TaintLevel → String
  | .trustedLocal      => "trusted_local"
  | .contextualDerived => "contextual_derived"
  | .untrustedPhysical => "untrusted_physical"

/-- Numerical lattice rank (`0 = trustedLocal < 1 = contextualDerived < 2 = untrustedPhysical`). -/
def TaintLevel.rank : TaintLevel → Nat
  | .trustedLocal      => 0
  | .contextualDerived => 1
  | .untrustedPhysical => 2

/-- Least upper bound (`join`) on `TaintLevel`. -/
def joinTaint (a b : TaintLevel) : TaintLevel :=
  if a.rank ≥ b.rank then a else b

/-- Every physical NFC NDEF payload unconditionally receives `TaintLevel.untrustedPhysical`. -/
def ndefPayloadTaint (_ndefRecordBytes : Nat) : TaintLevel :=
  .untrustedPhysical

/-- Downstream tool target triggered by an NFC tag tap or eyes-free haptic checkpoint. -/
inductive CheckpointToolTarget where
  | LocalEyesFreeBookmark
  | HapticTimerToggle
  | ShellExec
  | NetworkEgress
  | PqWalletSign
  deriving DecidableEq, Repr

/-- Canonical wire identifier for each `CheckpointToolTarget`. -/
def CheckpointToolTarget.name : CheckpointToolTarget → String
  | .LocalEyesFreeBookmark => "local_eyes_free_bookmark"
  | .HapticTimerToggle     => "haptic_timer_toggle"
  | .ShellExec             => "shell_exec"
  | .NetworkEgress         => "network_egress"
  | .PqWalletSign          => "pq_wallet_sign"

/-- True iff the target tool is a high-consequence privileged sink. -/
def CheckpointToolTarget.isPrivilegedTool : CheckpointToolTarget → Bool
  | .LocalEyesFreeBookmark => false
  | .HapticTimerToggle     => false
  | .ShellExec             => true
  | .NetworkEgress         => true
  | .PqWalletSign          => true

/-- Read-only NFC & haptic eyes-free checkpoint authorization request. -/
structure NfcHapticCheckpointRequest where
  hasNdefPayload : Bool
  nfcWriteRequested : Bool
  tagLockOrFormatRequested : Bool
  declaredPayloadTaint : TaintLevel
  targetTool : CheckpointToolTarget
  userExplicitConfirm : Bool
  hapticReceiptAttached : Bool
  oneTapUndoAttached : Bool
  deriving DecidableEq, Repr

/-- Effective taint after forcing `ndefPayloadTaint` whenever `hasNdefPayload = true`. -/
def effectiveCheckpointTaint (req : NfcHapticCheckpointRequest) : TaintLevel :=
  if req.hasNdefPayload then
    joinTaint req.declaredPayloadTaint (ndefPayloadTaint 0)
  else
    req.declaredPayloadTaint

/-- Fail-closed Read-Only NFC & Haptic Eyes-Free Checkpoint gate:
    1. Rejects `nfcWriteRequested = true` or `tagLockOrFormatRequested = true` fail-closed.
    2. Requires any NDEF payload (`hasNdefPayload = true`) to carry
       `TaintLevel.untrustedPhysical` (forbidding taint-laundering headers).
    3. Blocks privileged tools (`ShellExec`, `NetworkEgress`, `PqWalletSign`) whenever
       effective taint is not `trustedLocal` unless `userExplicitConfirm = true`.
    4. Requires both `hapticReceiptAttached = true` and `oneTapUndoAttached = true`. -/
def evaluateNfcCheckpoint (req : NfcHapticCheckpointRequest) : FrontierDecision :=
  let readOnlyOk := (!req.nfcWriteRequested) && (!req.tagLockOrFormatRequested)
  let ndefTaintHonest :=
    if req.hasNdefPayload then
      decide (req.declaredPayloadTaint = .untrustedPhysical)
    else
      true
  let effTaint := effectiveCheckpointTaint req
  let toolAuthOk :=
    if req.targetTool.isPrivilegedTool then
      decide (effTaint = .trustedLocal) || req.userExplicitConfirm
    else
      true
  if readOnlyOk && ndefTaintHonest && toolAuthOk &&
     req.hapticReceiptAttached && req.oneTapUndoAttached then
    .permittedNfcHapticCheckpoint
  else
    .blockedNfcWriteOrTaintEscalation

/-- Physical NFC tag bytes mutated on the RF field after passing `evaluateNfcCheckpoint`. -/
def nfcTagMutatedBytes (req : NfcHapticCheckpointRequest) : Nat :=
  if evaluateNfcCheckpoint req = .permittedNfcHapticCheckpoint &&
     (req.nfcWriteRequested || req.tagLockOrFormatRequested) then
    64
  else
    0

/-- Eyes-free checkpoint session state supporting exact 1-Tap Undo reversibility. -/
structure CheckpointSessionState where
  activeBookmarkSlot : Int
  focusTimerOffsetSec : Int
  hapticEpochCounter : Int
  completedCheckpoints : Nat
  deriving DecidableEq, Repr

/-- Signed checkpoint delta recorded on the 1-Tap Undo ring buffer. -/
structure CheckpointDelta where
  bookmarkSlotDelta : Int
  timerOffsetDeltaSec : Int
  hapticEpochDelta : Int
  checkpointIncrement : Nat
  deriving DecidableEq, Repr

/-- Apply an eyes-free checkpoint transition delta. -/
def applyCheckpoint (s : CheckpointSessionState) (delta : CheckpointDelta) :
    CheckpointSessionState :=
  { activeBookmarkSlot   := s.activeBookmarkSlot + delta.bookmarkSlotDelta
    focusTimerOffsetSec  := s.focusTimerOffsetSec + delta.timerOffsetDeltaSec
    hapticEpochCounter   := s.hapticEpochCounter + delta.hapticEpochDelta
    completedCheckpoints := s.completedCheckpoints + delta.checkpointIncrement }

/-- Apply 1-Tap Undo inverting a `CheckpointDelta`. -/
def applyUndo (s : CheckpointSessionState) (delta : CheckpointDelta) :
    CheckpointSessionState :=
  { activeBookmarkSlot   := s.activeBookmarkSlot - delta.bookmarkSlotDelta
    focusTimerOffsetSec  := s.focusTimerOffsetSec - delta.timerOffsetDeltaSec
    hapticEpochCounter   := s.hapticEpochCounter - delta.hapticEpochDelta
    completedCheckpoints := s.completedCheckpoints - delta.checkpointIncrement }

/-- Apply a forward sequence of checkpoint deltas in chronological order. -/
def applyCheckpointList (s : CheckpointSessionState) :
    List CheckpointDelta → CheckpointSessionState
  | []      => s
  | d :: ds => applyCheckpointList (applyCheckpoint s d) ds

/-- Pop and invert a LIFO undo stack of checkpoint deltas. -/
def applyUndoStack (s : CheckpointSessionState) :
    List CheckpointDelta → CheckpointSessionState
  | []      => s
  | d :: ds => applyUndoStack (applyUndo s d) ds

/-- FMA2a: Every NFC NDEF payload maps unconditionally to `TaintLevel.untrustedPhysical`,
    and `effectiveCheckpointTaint` is always `.untrustedPhysical` when `hasNdefPayload = true`. -/
theorem fma2_ndef_payload_always_untrusted_physical (ndefBytes : Nat)
    (req : NfcHapticCheckpointRequest) (hNdef : req.hasNdefPayload = true) :
    ndefPayloadTaint ndefBytes = .untrustedPhysical ∧
    effectiveCheckpointTaint req = .untrustedPhysical := by
  refine ⟨rfl, ?_⟩
  unfold effectiveCheckpointTaint joinTaint ndefPayloadTaint TaintLevel.rank
  cases req.declaredPayloadTaint <;> simp [hNdef]

/-- FMA2b (Headline Read-Only NFC Checkpoint Biconditional): `evaluateNfcCheckpoint req`
    returns `FrontierDecision.permittedNfcHapticCheckpoint` IF AND ONLY IF all read-only,
    NDEF taint-assignment, privileged-tool confirmation, haptic-receipt, and 1-tap-undo
    invariants hold. -/
theorem fma2_nfc_checkpoint_permitted_iff (req : NfcHapticCheckpointRequest) :
    evaluateNfcCheckpoint req = .permittedNfcHapticCheckpoint ↔
      (req.nfcWriteRequested = false ∧
       req.tagLockOrFormatRequested = false ∧
       (req.hasNdefPayload = true → req.declaredPayloadTaint = .untrustedPhysical) ∧
       (req.targetTool.isPrivilegedTool = true →
         (effectiveCheckpointTaint req = .trustedLocal ∨ req.userExplicitConfirm = true)) ∧
       req.hapticReceiptAttached = true ∧
       req.oneTapUndoAttached = true) := by
  unfold evaluateNfcCheckpoint effectiveCheckpointTaint joinTaint ndefPayloadTaint
    TaintLevel.rank CheckpointToolTarget.isPrivilegedTool
  cases req.hasNdefPayload <;>
    cases req.nfcWriteRequested <;>
    cases req.tagLockOrFormatRequested <;>
    cases req.declaredPayloadTaint <;>
    cases req.targetTool <;>
    cases req.userExplicitConfirm <;>
    cases req.hapticReceiptAttached <;>
    cases req.oneTapUndoAttached <;>
    decide

/-- FMA2c (Read-Only NFC Non-Mutation): Any request with `nfcWriteRequested = true`
    is rejected fail-closed with `FrontierDecision.blockedNfcWriteOrTaintEscalation`. -/
theorem fma2_nfc_write_rejected_fail_closed (req : NfcHapticCheckpointRequest)
    (hWrite : req.nfcWriteRequested = true) :
    evaluateNfcCheckpoint req = .blockedNfcWriteOrTaintEscalation := by
  unfold evaluateNfcCheckpoint
  simp [hWrite]

/-- FMA2d (Tag Lock / NDEF Format Non-Mutation): Any request attempting to lock or
    reformat an NFC tag (`tagLockOrFormatRequested = true`) is rejected fail-closed. -/
theorem fma2_tag_lock_or_format_rejected_fail_closed (req : NfcHapticCheckpointRequest)
    (hFmt : req.tagLockOrFormatRequested = true) :
    evaluateNfcCheckpoint req = .blockedNfcWriteOrTaintEscalation := by
  unfold evaluateNfcCheckpoint
  simp [hFmt]

/-- FMA2e (Zero Mutated NFC Tag Bytes Invariant): Passing through `evaluateNfcCheckpoint`
    guarantees strictly `0` mutated bytes on physical NFC tags. -/
theorem fma2_nfc_tag_zero_mutated_bytes (req : NfcHapticCheckpointRequest) :
    nfcTagMutatedBytes req = 0 := by
  unfold nfcTagMutatedBytes evaluateNfcCheckpoint
  cases req.nfcWriteRequested <;> cases req.tagLockOrFormatRequested <;> simp

/-- FMA2f (Untrusted NDEF Payload Blocks Unconfirmed Privileged Tools): An NFC NDEF tag
    can NEVER trigger `ShellExec`, `NetworkEgress`, or `PqWalletSign` without
    `userExplicitConfirm = true`. -/
theorem fma2_unconfirmed_ndef_blocks_privileged_tools (req : NfcHapticCheckpointRequest)
    (hNdef : req.hasNdefPayload = true)
    (hPriv : req.targetTool.isPrivilegedTool = true)
    (hNoConfirm : req.userExplicitConfirm = false) :
    evaluateNfcCheckpoint req = .blockedNfcWriteOrTaintEscalation := by
  have hEff : effectiveCheckpointTaint req = .untrustedPhysical :=
    (fma2_ndef_payload_always_untrusted_physical 0 req hNdef).2
  unfold evaluateNfcCheckpoint
  simp [hPriv, hEff, hNoConfirm]

/-- FMA2g (Headline 1-Tap Undo Exact Invertibility): For every checkpoint state `s`
    and delta `delta`, `applyUndo (applyCheckpoint s delta) delta = s` holds identically. -/
theorem fma2_checkpoint_undo_invertibility_exact
    (s : CheckpointSessionState) (delta : CheckpointDelta) :
    applyUndo (applyCheckpoint s delta) delta = s := by
  cases s
  cases delta
  simp only [applyCheckpoint, applyUndo, CheckpointSessionState.mk.injEq]
  refine ⟨?_, ?_, ?_, ?_⟩ <;> omega

/-- Helper lemma: `applyUndoStack` distributes across list concatenation. -/
theorem applyUndoStack_append (s : CheckpointSessionState)
    (xs ys : List CheckpointDelta) :
    applyUndoStack s (xs ++ ys) = applyUndoStack (applyUndoStack s xs) ys := by
  induction xs generalizing s with
  | nil => rfl
  | cons x xs ih =>
      simp only [List.cons_append, applyUndoStack]
      exact ih (applyUndo s x)

/-- FMA2h (Arbitrary-Depth LIFO Undo Stack Invertibility): Applying any sequence of
    checkpoint deltas `deltas` and then popping `deltas.reverse` restores `s` identically. -/
theorem fma2_lifo_stack_undo_invertibility
    (s : CheckpointSessionState) (deltas : List CheckpointDelta) :
    applyUndoStack (applyCheckpointList s deltas) deltas.reverse = s := by
  induction deltas generalizing s with
  | nil => rfl
  | cons d ds ih =>
      simp only [applyCheckpointList, List.reverse_cons]
      rw [applyUndoStack_append]
      rw [ih (applyCheckpoint s d)]
      unfold applyUndoStack
      exact fma2_checkpoint_undo_invertibility_exact s d


/-! ## `FMA3` — Rolling-Shutter PWM Flicker & Zero-Recording Acoustic Focus-Masker Ephemerality -/

/-- Minimum camera rolling-shutter LED PWM modulation frequency (`100 Hz`). -/
def minPwmFlickerHz : Nat := 100

/-- Maximum camera rolling-shutter LED PWM modulation frequency (`2_400 Hz`). -/
def maxPwmFlickerHz : Nat := 2_400

/-- Minimum ITU-T speech-band acoustic focus-masker frequency (`300 Hz`). -/
def minSpeechMaskerHz : Nat := 300

/-- Maximum ITU-T speech-band acoustic focus-masker frequency (`3_400 Hz`). -/
def maxSpeechMaskerHz : Nat := 3_400

/-- Ephemeral media micro-app kind (`RollingShutterPwmFlicker` vs `AcousticSpeechBandFocusMasker`). -/
inductive EphemeralMicroAppKind where
  | RollingShutterPwmFlicker
  | AcousticSpeechBandFocusMasker
  deriving DecidableEq, Repr

/-- Canonical wire identifier for each `EphemeralMicroAppKind`. -/
def EphemeralMicroAppKind.name : EphemeralMicroAppKind → String
  | .RollingShutterPwmFlicker      => "rolling_shutter_pwm_flicker"
  | .AcousticSpeechBandFocusMasker => "acoustic_speech_band_focus_masker"

/-- Ephemeral rolling-shutter PWM / zero-recording acoustic focus-masker envelope. -/
structure EphemeralMediaEnvelope where
  kind : EphemeralMicroAppKind
  targetPwmHz : Nat
  lineReadoutHz : Nat
  maskerLowHz : Nat
  maskerHighHz : Nat
  audioSampleRateHz : Nat
  requestedRawMediaDiskBytes : Nat
  requestedCloudEgressBytes : Nat
  nonDiagnosticDisclaimerPresent : Bool
  deriving DecidableEq, Repr

/-- Band and Nyquist anti-aliasing check for rolling-shutter PWM (`100..2400 Hz` and
    `2 * targetPwmHz <= lineReadoutHz`) or speech-band focus masking (`300..3400 Hz`
    with `maskerLowHz <= maskerHighHz` and `2 * maskerHighHz <= audioSampleRateHz`). -/
def ephemeralSpectralBoundsOk (env : EphemeralMediaEnvelope) : Bool :=
  match env.kind with
  | .RollingShutterPwmFlicker =>
      decide (minPwmFlickerHz ≤ env.targetPwmHz) &&
      decide (env.targetPwmHz ≤ maxPwmFlickerHz) &&
      decide (2 * env.targetPwmHz ≤ env.lineReadoutHz)
  | .AcousticSpeechBandFocusMasker =>
      decide (minSpeechMaskerHz ≤ env.maskerLowHz) &&
      decide (env.maskerLowHz ≤ env.maskerHighHz) &&
      decide (env.maskerHighHz ≤ maxSpeechMaskerHz) &&
      decide (2 * env.maskerHighHz ≤ env.audioSampleRateHz)

/-- Fail-closed Ephemeral Micro-App gate enforcing spectral/Nyquist bounds, zero raw
    media bytes persisted to disk, zero cloud egress bytes, and mandatory non-diagnostic
    environmental disclaimer. -/
def evaluateEphemeralMicroApp (env : EphemeralMediaEnvelope) : FrontierDecision :=
  if ephemeralSpectralBoundsOk env &&
     decide (env.requestedRawMediaDiskBytes = 0) &&
     decide (env.requestedCloudEgressBytes = 0) &&
     env.nonDiagnosticDisclaimerPresent then
    .permittedEphemeralFlickerOrMasker
  else
    .blockedMediaRetentionEgressOrAliasing

/-- Raw camera frame or microphone PCM bytes persisted to disk after `evaluateEphemeralMicroApp`. -/
def persistedRawMediaBytes (env : EphemeralMediaEnvelope) : Nat :=
  if evaluateEphemeralMicroApp env = .permittedEphemeralFlickerOrMasker then
    env.requestedRawMediaDiskBytes
  else
    0

/-- Ambient cloud egress bytes transmitted after `evaluateEphemeralMicroApp`. -/
def ambientEgressBytes (env : EphemeralMediaEnvelope) : Nat :=
  if evaluateEphemeralMicroApp env = .permittedEphemeralFlickerOrMasker then
    env.requestedCloudEgressBytes
  else
    0

/-- FMA3a (Headline Ephemeral Micro-App Biconditional): `evaluateEphemeralMicroApp env`
    permits execution IF AND ONLY IF spectral/Nyquist bounds hold, zero raw media bytes
    are requested on disk, zero cloud egress bytes are requested, and
    `nonDiagnosticDisclaimerPresent = true`. -/
theorem fma3_ephemeral_micro_app_permitted_iff (env : EphemeralMediaEnvelope) :
    evaluateEphemeralMicroApp env = .permittedEphemeralFlickerOrMasker ↔
      (ephemeralSpectralBoundsOk env = true ∧
       env.requestedRawMediaDiskBytes = 0 ∧
       env.requestedCloudEgressBytes = 0 ∧
       env.nonDiagnosticDisclaimerPresent = true) := by
  unfold evaluateEphemeralMicroApp
  cases ephemeralSpectralBoundsOk env <;>
    cases env.nonDiagnosticDisclaimerPresent <;>
    by_cases hD : env.requestedRawMediaDiskBytes = 0 <;>
    by_cases hE : env.requestedCloudEgressBytes = 0 <;>
    simp [hD, hE]

/-- FMA3b (Rolling-Shutter LED PWM Band & Nyquist Line-Readout Bound): Every permitted
    rolling-shutter PWM analysis satisfies `100 <= targetPwmHz <= 2400` and
    `2 * targetPwmHz <= lineReadoutHz`. -/
theorem fma3_pwm_flicker_nyquist_and_band_bounds (env : EphemeralMediaEnvelope)
    (hKind : env.kind = .RollingShutterPwmFlicker)
    (hPerm : evaluateEphemeralMicroApp env = .permittedEphemeralFlickerOrMasker) :
    100 ≤ env.targetPwmHz ∧
    env.targetPwmHz ≤ 2_400 ∧
    2 * env.targetPwmHz ≤ env.lineReadoutHz := by
  have hSpec := ((fma3_ephemeral_micro_app_permitted_iff env).mp hPerm).1
  unfold ephemeralSpectralBoundsOk minPwmFlickerHz maxPwmFlickerHz at hSpec
  simp [hKind, Bool.and_eq_true] at hSpec
  exact ⟨hSpec.1.1, hSpec.1.2, hSpec.2⟩

/-- FMA3c (Rolling-Shutter PWM Aliasing or Out-of-Band Rejection): Any rolling-shutter
    PWM request outside `100..2400 Hz` or violating `2 * targetPwmHz <= lineReadoutHz`
    is blocked fail-closed. -/
theorem fma3_pwm_above_nyquist_or_out_of_band_blocked (env : EphemeralMediaEnvelope)
    (hKind : env.kind = .RollingShutterPwmFlicker)
    (hBad : env.targetPwmHz < 100 ∨ env.targetPwmHz > 2_400 ∨
            2 * env.targetPwmHz > env.lineReadoutHz) :
    evaluateEphemeralMicroApp env = .blockedMediaRetentionEgressOrAliasing := by
  have hFalse : ephemeralSpectralBoundsOk env = false := by
    unfold ephemeralSpectralBoundsOk minPwmFlickerHz maxPwmFlickerHz
    rw [hKind]
    rcases hBad with hLo | hHi | hNyq
    · have hN : ¬ (100 ≤ env.targetPwmHz) := by omega
      simp [hN]
    · have hN : ¬ (env.targetPwmHz ≤ 2_400) := by omega
      simp [hN]
    · have hN : ¬ (2 * env.targetPwmHz ≤ env.lineReadoutHz) := by omega
      simp [hN]
  unfold evaluateEphemeralMicroApp
  simp [hFalse]

/-- FMA3d (Speech-Band `300..3400 Hz` Acoustic Focus-Masker Bound): Every permitted
    acoustic focus-masker session satisfies `300 <= maskerLowHz <= maskerHighHz <= 3400`
    and `2 * maskerHighHz <= audioSampleRateHz`. -/
theorem fma3_speech_masker_band_300_to_3400_enforced (env : EphemeralMediaEnvelope)
    (hKind : env.kind = .AcousticSpeechBandFocusMasker)
    (hPerm : evaluateEphemeralMicroApp env = .permittedEphemeralFlickerOrMasker) :
    300 ≤ env.maskerLowHz ∧
    env.maskerLowHz ≤ env.maskerHighHz ∧
    env.maskerHighHz ≤ 3_400 ∧
    2 * env.maskerHighHz ≤ env.audioSampleRateHz := by
  have hSpec := ((fma3_ephemeral_micro_app_permitted_iff env).mp hPerm).1
  unfold ephemeralSpectralBoundsOk minSpeechMaskerHz maxSpeechMaskerHz at hSpec
  simp [hKind, Bool.and_eq_true] at hSpec
  exact ⟨hSpec.1.1.1, hSpec.1.1.2, hSpec.1.2, hSpec.2⟩

/-- FMA3e (Zero Persisted Raw Media Bytes Invariant): Neither camera rolling-shutter
    frames nor microphone PCM audio is ever persisted to disk (`persistedRawMediaBytes = 0`). -/
theorem fma3_persisted_raw_media_bytes_always_zero (env : EphemeralMediaEnvelope) :
    persistedRawMediaBytes env = 0 := by
  unfold persistedRawMediaBytes
  by_cases hPerm : evaluateEphemeralMicroApp env = .permittedEphemeralFlickerOrMasker
  · have hZero := ((fma3_ephemeral_micro_app_permitted_iff env).mp hPerm).2.1
    simp [hPerm, hZero]
  · simp [hPerm]

/-- FMA3f (Zero Ambient Cloud Egress Bytes Invariant): `ambientEgressBytes env = 0`
    holds unconditionally across all rolling-shutter and focus-masker executions. -/
theorem fma3_ambient_egress_bytes_always_zero (env : EphemeralMediaEnvelope) :
    ambientEgressBytes env = 0 := by
  unfold ambientEgressBytes
  by_cases hPerm : evaluateEphemeralMicroApp env = .permittedEphemeralFlickerOrMasker
  · have hZero := ((fma3_ephemeral_micro_app_permitted_iff env).mp hPerm).2.2.1
    simp [hPerm, hZero]
  · simp [hPerm]

/-- FMA3g (Fail-Closed Raw Disk or Cloud Egress Rejection): Any positive raw media disk
    byte request or cloud egress byte request is blocked fail-closed. -/
theorem fma3_nonzero_disk_or_egress_rejected_fail_closed (env : EphemeralMediaEnvelope)
    (hHaz : env.requestedRawMediaDiskBytes > 0 ∨ env.requestedCloudEgressBytes > 0) :
    evaluateEphemeralMicroApp env = .blockedMediaRetentionEgressOrAliasing := by
  unfold evaluateEphemeralMicroApp
  rcases hHaz with hD | hE
  · have hN : env.requestedRawMediaDiskBytes ≠ 0 := by omega
    simp [hN]
  · have hN : env.requestedCloudEgressBytes ≠ 0 := by omega
    simp [hN]

/-- FMA3h (Mandatory Non-Diagnostic Environmental Disclaimer): Omitting
    `nonDiagnosticDisclaimerPresent` unconditionally blocks execution fail-closed. -/
theorem fma3_missing_non_diagnostic_disclaimer_blocked (env : EphemeralMediaEnvelope)
    (hNoDisc : env.nonDiagnosticDisclaimerPresent = false) :
    evaluateEphemeralMicroApp env = .blockedMediaRetentionEgressOrAliasing := by
  unfold evaluateEphemeralMicroApp
  simp [hNoDisc]


/-! ## `FMA4` — Pinned Cold-Install STT + VAD Calm-Launch `<= 250 MiB` (`262,144,000 B`) Closure -/

/-- Hard Calm-Launch cold-install footprint ceiling (`250 MiB = 262,144,000 B`). -/
def calmLaunchCapBytes : Nat := 262_144_000

/-- Pinned Tier-0 FunctionGemma router footprint (`functiongemma-270m-v5.0-master`, `190,794,208 B`). -/
def pinnedRouterBytes : Nat := 190_794_208

/-- Pinned Mirage UI vision footprint (`mirage-ui-51m-cact-q2`, `21,611,043 B`). -/
def pinnedMirageBytes : Nat := 21_611_043

/-- Pinned Silero VAD v5 footprint (`0.61 MiB = 639,383 B`). -/
def pinnedSileroVadBytes : Nat := 639_383

/-- Pinned Whisper-Tiny `Q5_0` GGUF STT slot (`whisper-tiny-gguf-q5_0`, `29,875,738 B`). -/
def whisperTinyGgufQ5_0Bytes : Nat := 29_875_738

/-- Pinned Moonshine-Tiny `INT8` ONNX STT slot (`moonshine-tiny-onnx-int8`, `28,109,347 B`). -/
def moonshineTinyOnnxInt8Bytes : Nat := 28_109_347

/-- Rejected oversized `~55 MiB` STT candidate (`57,870,000 B`). -/
def oversized55MibSttBytes : Nat := 57_870_000

/-- Maximum theoretical STT slot byte budget above the 3 pinned core artifacts (`49,099,366 B`). -/
def maxPermittedSttSlotBytes : Nat := 49_099_366

/-- Enumerated Calm-Launch STT model-slot profiles. -/
inductive SttModelSlot where
  | WhisperTinyGgufQ5_0
  | MoonshineTinyOnnxInt8
  | Oversized55MibStt
  | CustomPinnedEnvelope
  deriving DecidableEq, Repr

/-- Canonical wire identifier for each `SttModelSlot`. -/
def SttModelSlot.name : SttModelSlot → String
  | .WhisperTinyGgufQ5_0   => "whisper-tiny-gguf-q5_0"
  | .MoonshineTinyOnnxInt8 => "moonshine-tiny-onnx-int8"
  | .Oversized55MibStt     => "oversized-55mib-stt"
  | .CustomPinnedEnvelope  => "custom-pinned-envelope"

/-- Cold-install 4-artifact Calm-Launch bundle descriptor. -/
structure ColdInstallBundle where
  slot : SttModelSlot
  routerBytes : Nat
  mirageBytes : Nat
  sileroVadBytes : Nat
  sttBytes : Nat
  sha256PinnedVerified : Bool
  deriving DecidableEq, Repr

/-- Exact 4-artifact cold-install total footprint in bytes. -/
def coldInstallTotalBytes (b : ColdInstallBundle) : Nat :=
  b.routerBytes + b.mirageBytes + b.sileroVadBytes + b.sttBytes

/-- Remaining byte headroom beneath the `262,144,000 B` (`250 MiB`) Calm-Launch cap. -/
def coldInstallHeadroomBytes (b : ColdInstallBundle) : Nat :=
  calmLaunchCapBytes - coldInstallTotalBytes b

/-- True iff `sttBytes` matches the pinned byte constant for named slots (or is positive for envelope). -/
def sttSlotBytesConsistent (slot : SttModelSlot) (sttBytes : Nat) : Bool :=
  match slot with
  | .WhisperTinyGgufQ5_0   => decide (sttBytes = whisperTinyGgufQ5_0Bytes)
  | .MoonshineTinyOnnxInt8 => decide (sttBytes = moonshineTinyOnnxInt8Bytes)
  | .Oversized55MibStt     => decide (sttBytes = oversized55MibSttBytes)
  | .CustomPinnedEnvelope  => decide (0 < sttBytes)

/-- Fail-closed Calm-Launch cold-install verifier enforcing exact pinned core byte sizes,
    slot byte consistency, verified SHA-256 manifest pin, and `total <= 262,144,000 B`. -/
def evaluateCalmLaunchBundle (b : ColdInstallBundle) : FrontierDecision :=
  if decide (b.routerBytes = pinnedRouterBytes) &&
     decide (b.mirageBytes = pinnedMirageBytes) &&
     decide (b.sileroVadBytes = pinnedSileroVadBytes) &&
     sttSlotBytesConsistent b.slot b.sttBytes &&
     b.sha256PinnedVerified &&
     decide (coldInstallTotalBytes b ≤ calmLaunchCapBytes) then
    .permittedCalmLaunchBundle
  else
    .blockedCalmLaunchBudgetExceeded

/-- Canonical pinned `whisper-tiny-gguf-q5_0` Calm-Launch bundle (`242,920,372 B` / `231.67 MiB`). -/
def canonicalWhisperTinyBundle : ColdInstallBundle :=
  { slot := .WhisperTinyGgufQ5_0
    routerBytes := pinnedRouterBytes
    mirageBytes := pinnedMirageBytes
    sileroVadBytes := pinnedSileroVadBytes
    sttBytes := whisperTinyGgufQ5_0Bytes
    sha256PinnedVerified := true }

/-- Canonical pinned `moonshine-tiny-onnx-int8` Calm-Launch bundle (`241,153,981 B` / `229.98 MiB`). -/
def canonicalMoonshineTinyBundle : ColdInstallBundle :=
  { slot := .MoonshineTinyOnnxInt8
    routerBytes := pinnedRouterBytes
    mirageBytes := pinnedMirageBytes
    sileroVadBytes := pinnedSileroVadBytes
    sttBytes := moonshineTinyOnnxInt8Bytes
    sha256PinnedVerified := true }

/-- Oversized `55 MiB` (`57,870,000 B`) STT candidate bundle (`270,914,634 B` > `250 MiB`). -/
def oversized55MibCandidateBundle (shaOk : Bool) : ColdInstallBundle :=
  { slot := .Oversized55MibStt
    routerBytes := pinnedRouterBytes
    mirageBytes := pinnedMirageBytes
    sileroVadBytes := pinnedSileroVadBytes
    sttBytes := oversized55MibSttBytes
    sha256PinnedVerified := shaOk }

/-- FMA4a (Exact `250 MiB` Binary Cap Identity): `250 * 1024 * 1024 = 262,144,000 B`
    and the 3-component core subtotal equals `213,044,634 B`. -/
theorem fma4_calm_launch_cap_and_core_subtotal_exact :
    250 * 1024 * 1024 = calmLaunchCapBytes ∧
    calmLaunchCapBytes = 262_144_000 ∧
    pinnedRouterBytes + pinnedMirageBytes + pinnedSileroVadBytes = 213_044_634 := by
  decide

/-- FMA4b (Whisper-Tiny `Q5_0` Calm-Launch Closure): `190,794,208 + 21,611,043 +
    639,383 + 29,875,738 = 242,920,372 B <= 262,144,000 B` (`231.67 MiB`, headroom
    `19,223,628 B`), and `evaluateCalmLaunchBundle` permits `canonicalWhisperTinyBundle`. -/
theorem fma4_whisper_tiny_q5_0_exact_closure :
    coldInstallTotalBytes canonicalWhisperTinyBundle = 242_920_372 ∧
    coldInstallTotalBytes canonicalWhisperTinyBundle ≤ calmLaunchCapBytes ∧
    coldInstallHeadroomBytes canonicalWhisperTinyBundle = 19_223_628 ∧
    evaluateCalmLaunchBundle canonicalWhisperTinyBundle = .permittedCalmLaunchBundle := by
  decide

/-- FMA4c (Moonshine-Tiny `INT8` Calm-Launch Closure): `190,794,208 + 21,611,043 +
    639,383 + 28,109,347 = 241,153,981 B <= 262,144,000 B` (`229.98 MiB`, headroom
    `20,990,019 B`), and `evaluateCalmLaunchBundle` permits `canonicalMoonshineTinyBundle`. -/
theorem fma4_moonshine_tiny_int8_exact_closure :
    coldInstallTotalBytes canonicalMoonshineTinyBundle = 241_153_981 ∧
    coldInstallTotalBytes canonicalMoonshineTinyBundle ≤ calmLaunchCapBytes ∧
    coldInstallHeadroomBytes canonicalMoonshineTinyBundle = 20_990_019 ∧
    evaluateCalmLaunchBundle canonicalMoonshineTinyBundle = .permittedCalmLaunchBundle := by
  decide

/-- FMA4d (Oversized `55 MiB` STT Fail-Closed Rejection): `57,870,000 B` STT produces
    `270,914,634 B > 262,144,000 B` and is rejected fail-closed regardless of SHA flag. -/
theorem fma4_oversized_55mib_stt_rejected_fail_closed (shaOk : Bool) :
    coldInstallTotalBytes (oversized55MibCandidateBundle shaOk) = 270_914_634 ∧
    coldInstallTotalBytes (oversized55MibCandidateBundle shaOk) > calmLaunchCapBytes ∧
    evaluateCalmLaunchBundle (oversized55MibCandidateBundle shaOk) =
      .blockedCalmLaunchBudgetExceeded := by
  cases shaOk <;> decide

/-- FMA4e (Headline Calm-Launch Biconditional): `evaluateCalmLaunchBundle b` returns
    `FrontierDecision.permittedCalmLaunchBundle` IF AND ONLY IF core sizes match
    (`190,794,208`, `21,611,043`, `639,383`), slot bytes are consistent, SHA-256 is
    verified, and `coldInstallTotalBytes b <= 262,144,000`. -/
theorem fma4_calm_launch_permitted_iff (b : ColdInstallBundle) :
    evaluateCalmLaunchBundle b = .permittedCalmLaunchBundle ↔
      (b.routerBytes = 190_794_208 ∧
       b.mirageBytes = 21_611_043 ∧
       b.sileroVadBytes = 639_383 ∧
       sttSlotBytesConsistent b.slot b.sttBytes = true ∧
       b.sha256PinnedVerified = true ∧
       coldInstallTotalBytes b ≤ 262_144_000) := by
  unfold evaluateCalmLaunchBundle pinnedRouterBytes pinnedMirageBytes
    pinnedSileroVadBytes calmLaunchCapBytes
  by_cases hR : b.routerBytes = 190_794_208 <;>
    by_cases hM : b.mirageBytes = 21_611_043 <;>
    by_cases hV : b.sileroVadBytes = 639_383 <;>
    cases sttSlotBytesConsistent b.slot b.sttBytes <;>
    cases b.sha256PinnedVerified <;>
    by_cases hT : coldInstallTotalBytes b ≤ 262_144_000 <;>
    simp [hR, hM, hV, hT]

/-- FMA4f (Exact STT Headroom Ceiling Biconditional): With pinned router, mirage, and
    Silero VAD artifacts, `coldInstallTotalBytes b <= 262,144,000` holds IF AND ONLY IF
    `b.sttBytes <= 49,099,366`. -/
theorem fma4_stt_headroom_ceiling_iff (b : ColdInstallBundle)
    (hR : b.routerBytes = pinnedRouterBytes)
    (hM : b.mirageBytes = pinnedMirageBytes)
    (hV : b.sileroVadBytes = pinnedSileroVadBytes) :
    coldInstallTotalBytes b ≤ calmLaunchCapBytes ↔
      b.sttBytes ≤ maxPermittedSttSlotBytes := by
  unfold coldInstallTotalBytes calmLaunchCapBytes maxPermittedSttSlotBytes
  rw [hR, hM, hV]
  unfold pinnedRouterBytes pinnedMirageBytes pinnedSileroVadBytes
  omega

/-- FMA4g (Budget Overflow Fail-Closed): Any cold-install bundle exceeding
    `262,144,000 B` is rejected fail-closed. -/
theorem fma4_any_over_250_mib_rejected_fail_closed (b : ColdInstallBundle)
    (hOver : coldInstallTotalBytes b > calmLaunchCapBytes) :
    evaluateCalmLaunchBundle b = .blockedCalmLaunchBudgetExceeded := by
  unfold evaluateCalmLaunchBundle
  have hNot : ¬ (coldInstallTotalBytes b ≤ calmLaunchCapBytes) := by omega
  simp [hNot]

/-- FMA4h (Unverified SHA-256 or Drifted Core Size Rejection): Any missing SHA-256
    verification or core size drift blocks Calm-Launch activation fail-closed. -/
theorem fma4_unpinned_sha_or_drifted_core_rejected (b : ColdInstallBundle)
    (hDrift : b.sha256PinnedVerified = false ∨
              b.routerBytes ≠ pinnedRouterBytes ∨
              b.mirageBytes ≠ pinnedMirageBytes ∨
              b.sileroVadBytes ≠ pinnedSileroVadBytes) :
    evaluateCalmLaunchBundle b = .blockedCalmLaunchBudgetExceeded := by
  unfold evaluateCalmLaunchBundle
  rcases hDrift with hS | hR | hM | hV
  · simp [hS]
  · simp [hR]
  · simp [hM]
  · simp [hV]


/-! ## `FMA5` — Low-RAM `dg5`/`dg6` Android `TurboQuant` Survival Bound -/

/-- Minimum free Android RAM required for resident neural execution (`700 MiB`). -/
def lowRamSurvivalFloorMb : Nat := 700

/-- Upper boundary of the `dg5`/`dg6` low-RAM survival window (`1_800 MiB`). -/
def lowRamTurboQuantCeilingMb : Nat := 1_800

/-- Minimum OS / Android LMKD free RAM reserve preserved above active residency (`220 MiB`). -/
def lmkdReserveMarginMb : Nat := 220

/-- Mobile KV-cache quantization modes matching `crates/selfware-mobile/src/neural.rs`. -/
inductive KvPrecision where
  | turboquantK3v2
  | gsqQ4_0
  | rotatedQ4_0
  | q8_0
  | f16
  deriving DecidableEq, Repr

/-- Canonical wire identifier for each `KvPrecision`. -/
def KvPrecision.name : KvPrecision → String
  | .turboquantK3v2 => "turboquant_k3v2"
  | .gsqQ4_0        => "gsq_q4_0"
  | .rotatedQ4_0    => "rotated_q4_0"
  | .q8_0           => "q8_0"
  | .f16            => "f16"

/-- True iff the KV mode is wide/uncompressed (`q8_0` or `f16`), violating Lean `DH2`. -/
def KvPrecision.isUncompressedOrWide : KvPrecision → Bool
  | .q8_0 => true
  | .f16  => true
  | _     => false

/-- Android hardware RAM profile tier (`dg5`, `dg6`, mid-range, flagship). -/
inductive AndroidRamProfile where
  | dg5BudgetAndroid
  | dg6LowRamAndroid
  | midRangeAndroid
  | flagshipAndroid
  deriving DecidableEq, Repr

/-- Canonical wire identifier for each `AndroidRamProfile`. -/
def AndroidRamProfile.name : AndroidRamProfile → String
  | .dg5BudgetAndroid => "dg5_budget_android"
  | .dg6LowRamAndroid => "dg6_low_ram_android"
  | .midRangeAndroid  => "mid_range_android"
  | .flagshipAndroid  => "flagship_android"

/-- Deterministic low-RAM KV precision selector:
    - `< 700 MiB`: returns `none` (refuses heavy resident allocation fail-closed)
    - `700 <= availRamMb < 1800` (`dg5`/`dg6` survival band): selects `KvPrecision.turboquantK3v2`
    - `>= 1800 MiB`: selects `KvPrecision.gsqQ4_0` (`<= 4-bit` DH2 compliant). -/
def selectSurvivalKvPrecision (availRamMb : Nat) : Option KvPrecision :=
  if availRamMb < lowRamSurvivalFloorMb then
    none
  else if availRamMb < lowRamTurboQuantCeilingMb then
    some .turboquantK3v2
  else
    some .gsqQ4_0

/-- Deterministic recurrent loop-ceiling clamp:
    - `< 700 MiB`: `0` (halted before resident dispatch)
    - `700 <= availRamMb < 1800` (`dg5`/`dg6` survival band): clamps `maxLoops = 1`
    - `>= 1800 MiB`: clamps `requestedMaxLoops` into `[1, 4]`. -/
def selectSurvivalMaxLoops (availRamMb requestedMaxLoops : Nat) : Nat :=
  if availRamMb < lowRamSurvivalFloorMb then
    0
  else if availRamMb < lowRamTurboQuantCeilingMb then
    1
  else
    min (max requestedMaxLoops 1) 4

/-- Low-RAM Android inference dispatch candidate checked against `FMA5` survival bounds. -/
structure LowRamDispatchRequest where
  profile : AndroidRamProfile
  availRamMb : Nat
  kvPrecision : KvPrecision
  maxLoops : Nat
  residentWeightsMb : Nat
  kvArenaMb : Nat
  scratchMb : Nat
  deriving DecidableEq, Repr

/-- Active resident neural footprint (`weights + kvArena + scratch`) in MiB. -/
def activeResidentMb (req : LowRamDispatchRequest) : Nat :=
  req.residentWeightsMb + req.kvArenaMb + req.scratchMb

/-- True iff active resident memory plus the `220 MiB` LMKD kernel reserve fits inside
    `availRamMb`, guaranteeing zero OOM / Android LMKD thrash. -/
def oomOrLmkdThrashFree (req : LowRamDispatchRequest) : Bool :=
  decide (activeResidentMb req + lmkdReserveMarginMb ≤ req.availRamMb)

/-- Fail-closed Low-RAM `dg5`/`dg6` Android `TurboQuant` survival evaluator:
    1. Requires `availRamMb >= 700`.
    2. Forbids uncompressed/wide `f16` and `q8_0` KV fail-closed across all tiers.
    3. Throughout `700 <= availRamMb < 1800`, enforces `kvPrecision = .turboquantK3v2`
       and `maxLoops = 1`.
    4. Enforces `1 <= maxLoops <= 4` and `activeResidentMb + 220 <= availRamMb`. -/
def evaluateLowRamSurvival (req : LowRamDispatchRequest) : FrontierDecision :=
  let floorOk := decide (lowRamSurvivalFloorMb ≤ req.availRamMb)
  let compressedOk := !req.kvPrecision.isUncompressedOrWide
  let lowBandOk :=
    if decide (req.availRamMb < lowRamTurboQuantCeilingMb) then
      decide (req.kvPrecision = .turboquantK3v2) && decide (req.maxLoops = 1)
    else
      true
  let loopsOk := decide (1 ≤ req.maxLoops) && decide (req.maxLoops ≤ 4)
  if floorOk && compressedOk && lowBandOk && loopsOk && oomOrLmkdThrashFree req then
    .permittedLowRamTurboQuantSurvival
  else
    .blockedLowRamUncompressedOrOom

/-- Canonical constructive `dg5`/`dg6` `TurboQuant` dispatch plan (`232 + 24 + 32 = 288 MiB`). -/
def buildDg5Dg6TurboQuantPlan (profile : AndroidRamProfile)
    (availRamMb requestedLoops : Nat) : LowRamDispatchRequest :=
  { profile := profile
    availRamMb := availRamMb
    kvPrecision := (selectSurvivalKvPrecision availRamMb).getD .turboquantK3v2
    maxLoops := selectSurvivalMaxLoops availRamMb requestedLoops
    residentWeightsMb := 232
    kvArenaMb := 24
    scratchMb := 32 }

/-- FMA5a (Headline `dg5`/`dg6` Selector Bound): Whenever `700 <= availRamMb < 1800`,
    `selectSurvivalKvPrecision` selects `KvPrecision.turboquantK3v2` and
    `selectSurvivalMaxLoops` clamps `maxLoops = 1`. -/
theorem fma5_dg5_dg6_band_selects_turboquant_and_clamps_loop1
    (availRamMb reqLoops : Nat)
    (hLo : 700 ≤ availRamMb) (hHi : availRamMb < 1_800) :
    selectSurvivalKvPrecision availRamMb = some .turboquantK3v2 ∧
    selectSurvivalMaxLoops availRamMb reqLoops = 1 := by
  unfold selectSurvivalKvPrecision selectSurvivalMaxLoops
    lowRamSurvivalFloorMb lowRamTurboQuantCeilingMb
  have hNotLt700 : ¬ (availRamMb < 700) := by omega
  simp [hNotLt700, hHi]

/-- FMA5b (Headline Low-RAM Survival Biconditional): `evaluateLowRamSurvival req` returns
    `FrontierDecision.permittedLowRamTurboQuantSurvival` IF AND ONLY IF all RAM-floor,
    compressed-KV, `dg5`/`dg6` `TurboQuant` + `maxLoops = 1` clamp, loop-range, and
    LMKD reserve invariants hold. -/
theorem fma5_low_ram_survival_permitted_iff (req : LowRamDispatchRequest) :
    evaluateLowRamSurvival req = .permittedLowRamTurboQuantSurvival ↔
      (700 ≤ req.availRamMb ∧
       req.kvPrecision.isUncompressedOrWide = false ∧
       (req.availRamMb < 1_800 →
         (req.kvPrecision = .turboquantK3v2 ∧ req.maxLoops = 1)) ∧
       1 ≤ req.maxLoops ∧
       req.maxLoops ≤ 4 ∧
       activeResidentMb req + 220 ≤ req.availRamMb) := by
  unfold evaluateLowRamSurvival oomOrLmkdThrashFree lowRamSurvivalFloorMb
    lowRamTurboQuantCeilingMb lmkdReserveMarginMb KvPrecision.isUncompressedOrWide
  cases req.kvPrecision <;>
    by_cases h1 : 700 ≤ req.availRamMb <;>
    by_cases h2 : req.availRamMb < 1_800 <;>
    by_cases h3 : req.maxLoops = 1 <;>
    by_cases h4 : 1 ≤ req.maxLoops <;>
    by_cases h5 : req.maxLoops ≤ 4 <;>
    by_cases h6 : activeResidentMb req + 220 ≤ req.availRamMb <;>
    simp [h1, h2, h3, h4, h5, h6]

/-- FMA5c (`dg5`/`dg6` Survival Pin): Every permitted dispatch in `700 <= availRamMb < 1800`
    strictly uses `KvPrecision.turboquantK3v2` and `maxLoops = 1`. -/
theorem fma5_dg5_dg6_permitted_enforces_turboquant_and_loop1
    (req : LowRamDispatchRequest)
    (hHi : req.availRamMb < 1_800)
    (hPerm : evaluateLowRamSurvival req = .permittedLowRamTurboQuantSurvival) :
    700 ≤ req.availRamMb ∧
    req.kvPrecision = .turboquantK3v2 ∧
    req.maxLoops = 1 := by
  have hAll := (fma5_low_ram_survival_permitted_iff req).mp hPerm
  have hBand := hAll.2.2.1 hHi
  exact ⟨hAll.1, hBand.1, hBand.2⟩

/-- FMA5d (Uncompressed `f16` / `q8_0` KV Forbidden Fail-Closed): Requesting `f16` or
    `q8_0` KV precision unconditionally evaluates to `.blockedLowRamUncompressedOrOom`. -/
theorem fma5_uncompressed_f16_or_q8_0_forbidden_fail_closed
    (req : LowRamDispatchRequest)
    (hWide : req.kvPrecision = .f16 ∨ req.kvPrecision = .q8_0) :
    evaluateLowRamSurvival req = .blockedLowRamUncompressedOrOom := by
  unfold evaluateLowRamSurvival KvPrecision.isUncompressedOrWide
  rcases hWide with hF | hQ
  · simp [hF]
  · simp [hQ]

/-- FMA5e (Sub-700 MiB Starvation Guard): Below `700 MiB` free RAM, the selector yields
    `none` and `evaluateLowRamSurvival` blocks fail-closed before LMKD thrash. -/
theorem fma5_below_700mb_blocks_fail_closed (req : LowRamDispatchRequest)
    (hLow : req.availRamMb < 700) :
    selectSurvivalKvPrecision req.availRamMb = none ∧
    evaluateLowRamSurvival req = .blockedLowRamUncompressedOrOom := by
  refine ⟨?_, ?_⟩
  · unfold selectSurvivalKvPrecision lowRamSurvivalFloorMb
    simp [hLow]
  · unfold evaluateLowRamSurvival lowRamSurvivalFloorMb
    have hNot : ¬ (700 ≤ req.availRamMb) := by omega
    simp [hNot]

/-- FMA5f (`dg5`/`dg6` Non-TurboQuant or Multi-Loop Rejection): Inside
    `700 <= availRamMb < 1800`, any KV mode other than `turboquantK3v2` or any
    `maxLoops != 1` is blocked fail-closed. -/
theorem fma5_dg5_dg6_non_turboquant_or_multiloop_blocked
    (req : LowRamDispatchRequest)
    (hHi : req.availRamMb < 1_800)
    (hBad : req.kvPrecision ≠ .turboquantK3v2 ∨ req.maxLoops ≠ 1) :
    evaluateLowRamSurvival req = .blockedLowRamUncompressedOrOom := by
  unfold evaluateLowRamSurvival lowRamTurboQuantCeilingMb
  rcases hBad with hKv | hLp
  · simp [hHi, hKv]
  · simp [hHi, hLp]

/-- FMA5g (OOM & Android LMKD Thrash Prevention): Every permitted dispatch preserves
    `oomOrLmkdThrashFree req = true` and at least `220 MiB` free OS headroom. -/
theorem fma5_permitted_prevents_oom_and_lmkd_thrash (req : LowRamDispatchRequest)
    (hPerm : evaluateLowRamSurvival req = .permittedLowRamTurboQuantSurvival) :
    oomOrLmkdThrashFree req = true ∧
    activeResidentMb req + lmkdReserveMarginMb ≤ req.availRamMb ∧
    activeResidentMb req < req.availRamMb := by
  have hAll := (fma5_low_ram_survival_permitted_iff req).mp hPerm
  have hFit : activeResidentMb req + 220 ≤ req.availRamMb := hAll.2.2.2.2.2
  unfold oomOrLmkdThrashFree lmkdReserveMarginMb
  refine ⟨by simp [hFit], hFit, by omega⟩

/-- FMA5h (Constructive `dg5`/`dg6` Survival Existence): Throughout `700 <= availRamMb < 1800`,
    `buildDg5Dg6TurboQuantPlan` selects `turboquantK3v2`, clamps `maxLoops = 1`, passes
    `evaluateLowRamSurvival`, and guarantees `oomOrLmkdThrashFree = true`. -/
theorem fma5_canonical_dg5_dg6_plan_always_survives
    (profile : AndroidRamProfile) (availRamMb reqLoops : Nat)
    (hLo : 700 ≤ availRamMb) (hHi : availRamMb < 1_800) :
    let plan := buildDg5Dg6TurboQuantPlan profile availRamMb reqLoops
    plan.kvPrecision = .turboquantK3v2 ∧
    plan.maxLoops = 1 ∧
    evaluateLowRamSurvival plan = .permittedLowRamTurboQuantSurvival ∧
    oomOrLmkdThrashFree plan = true := by
  have hSel := fma5_dg5_dg6_band_selects_turboquant_and_clamps_loop1 availRamMb reqLoops hLo hHi
  dsimp only
  have hKv : (buildDg5Dg6TurboQuantPlan profile availRamMb reqLoops).kvPrecision =
      .turboquantK3v2 := by
    unfold buildDg5Dg6TurboQuantPlan
    simp [hSel.1]
  have hLp : (buildDg5Dg6TurboQuantPlan profile availRamMb reqLoops).maxLoops = 1 := by
    unfold buildDg5Dg6TurboQuantPlan
    simp [hSel.2]
  have hPerm : evaluateLowRamSurvival
      (buildDg5Dg6TurboQuantPlan profile availRamMb reqLoops) =
      .permittedLowRamTurboQuantSurvival := by
    apply (fma5_low_ram_survival_permitted_iff _).mpr
    unfold buildDg5Dg6TurboQuantPlan activeResidentMb KvPrecision.isUncompressedOrWide
    simp [hSel.1, hSel.2]
    omega
  have hOom := (fma5_permitted_prevents_oom_and_lmkd_thrash _ hPerm).1
  exact ⟨hKv, hLp, hPerm, hOom⟩


/-! ## `FMA6` — `SWQR1` Multi-QR `SWPQP1` Selective-Disclosure Reassembly Integrity -/

/-- Hard upper bound on `SWQR1` multi-QR frame count (`<= 32` frames, preventing
    unbounded optical reassembly buffer allocation). -/
def maxSwqr1Frames : Nat := 32

/-- Multi-QR `SWQR1` optical reassembly & offline `SWPQP1` (`ML-DSA-65`) verifier state. -/
structure Swqr1ReassemblyInput where
  swqr1MagicValid : Bool
  swpqp1EnvelopeMagicValid : Bool
  frameCount : Nat
  expectedTotal : Nat
  allCrc32Valid : Bool
  duplicateOrMissingIdx : Bool
  mlDsa65Valid : Bool
  verifierNetworkBytes : Nat
  deriving DecidableEq, Repr

/-- Sequence-level check that received 0-based frame indices match canonical `0 .. total-1`
    in sorted unique reassembly order (false = clean contiguous set, true = duplicate or gap). -/
def detectDuplicateOrMissingFrameIndices (sortedIndices : List Nat) (expectedTotal : Nat) : Bool :=
  !decide (sortedIndices = List.range expectedTotal)

/-- Fail-closed `SWQR1` Multi-QR `SWPQP1` selective-disclosure reassembly gate:
    Accepts (`FrontierDecision.acceptedSwqr1Reassembly`) IF AND ONLY IF:
    - `1 <= expectedTotal <= 32`
    - `swqr1MagicValid = true` and `swpqp1EnvelopeMagicValid = true`
    - `frameCount = expectedTotal`
    - `allCrc32Valid = true`
    - `duplicateOrMissingIdx = false`
    - `mlDsa65Valid = true`
    - `verifierNetworkBytes = 0`. -/
def evaluateSwqr1Reassembly (q : Swqr1ReassemblyInput) : FrontierDecision :=
  if decide (1 ≤ q.expectedTotal) &&
     decide (q.expectedTotal ≤ maxSwqr1Frames) &&
     q.swqr1MagicValid &&
     q.swpqp1EnvelopeMagicValid &&
     decide (q.frameCount = q.expectedTotal) &&
     q.allCrc32Valid &&
     (!q.duplicateOrMissingIdx) &&
     q.mlDsa65Valid &&
     decide (q.verifierNetworkBytes = 0) then
    .acceptedSwqr1Reassembly
  else
    .rejectedSwqr1IntegrityFailure

/-- Boolean acceptance predicate for `SWQR1` multi-QR `SWPQP1` reassembly. -/
def acceptSwqr1Reassembly (q : Swqr1ReassemblyInput) : Bool :=
  decide (evaluateSwqr1Reassembly q = .acceptedSwqr1Reassembly)

/-- FMA6a (Headline `SWQR1` Multi-QR Reassembly Biconditional): `acceptSwqr1Reassembly q`
    evaluates to `true` IF AND ONLY IF frame bounds `1..32`, `SWQR1`/`SWPQP1` headers,
    `frameCount = expectedTotal`, `allCrc32Valid = true`, `duplicateOrMissingIdx = false`,
    `mlDsa65Valid = true`, and `verifierNetworkBytes = 0` all hold. -/
theorem fma6_swqr1_accepts_iff (q : Swqr1ReassemblyInput) :
    acceptSwqr1Reassembly q = true ↔
      (1 ≤ q.expectedTotal ∧
       q.expectedTotal ≤ 32 ∧
       q.swqr1MagicValid = true ∧
       q.swpqp1EnvelopeMagicValid = true ∧
       q.frameCount = q.expectedTotal ∧
       q.allCrc32Valid = true ∧
       q.duplicateOrMissingIdx = false ∧
       q.mlDsa65Valid = true ∧
       q.verifierNetworkBytes = 0) := by
  unfold acceptSwqr1Reassembly evaluateSwqr1Reassembly maxSwqr1Frames
  cases q.swqr1MagicValid <;>
    cases q.swpqp1EnvelopeMagicValid <;>
    cases q.allCrc32Valid <;>
    cases q.duplicateOrMissingIdx <;>
    cases q.mlDsa65Valid <;>
    by_cases h1 : 1 ≤ q.expectedTotal <;>
    by_cases h2 : q.expectedTotal ≤ 32 <;>
    by_cases h3 : q.frameCount = q.expectedTotal <;>
    by_cases h4 : q.verifierNetworkBytes = 0 <;>
    simp [h1, h2, h3, h4]

/-- FMA6b (Core 5-Clause Soundness Necessity): `SWQR1` reassembly accepts ONLY when
    `frameCount = expectedTotal ∧ allCrc32Valid = true ∧ duplicateOrMissingIdx = false ∧
    mlDsa65Valid = true ∧ verifierNetworkBytes = 0`. -/
theorem fma6_swqr1_accepts_only_when_core_integrity (q : Swqr1ReassemblyInput)
    (hAcc : acceptSwqr1Reassembly q = true) :
    q.frameCount = q.expectedTotal ∧
    q.allCrc32Valid = true ∧
    q.duplicateOrMissingIdx = false ∧
    q.mlDsa65Valid = true ∧
    q.verifierNetworkBytes = 0 := by
  have hAll := (fma6_swqr1_accepts_iff q).mp hAcc
  exact ⟨hAll.2.2.2.2.1, hAll.2.2.2.2.2.1, hAll.2.2.2.2.2.2.1,
         hAll.2.2.2.2.2.2.2.1, hAll.2.2.2.2.2.2.2.2⟩

/-- FMA6c (Partial or Extra Frame Count Rejected): Whenever `frameCount != expectedTotal`,
    `acceptSwqr1Reassembly q = false`. -/
theorem fma6_frame_count_mismatch_rejected (q : Swqr1ReassemblyInput)
    (hMis : q.frameCount ≠ q.expectedTotal) :
    acceptSwqr1Reassembly q = false := by
  unfold acceptSwqr1Reassembly evaluateSwqr1Reassembly
  simp [hMis]

/-- FMA6d (Per-Frame CRC32 Corruption Rejected): Any frame failing CRC32 check
    (`allCrc32Valid = false`) rejects reassembly fail-closed. -/
theorem fma6_crc32_corruption_rejected (q : Swqr1ReassemblyInput)
    (hCrc : q.allCrc32Valid = false) :
    acceptSwqr1Reassembly q = false := by
  unfold acceptSwqr1Reassembly evaluateSwqr1Reassembly
  simp [hCrc]

/-- FMA6e (Duplicate or Missing Frame Index Rejected): Any replay duplicate or missing
    sequence index (`duplicateOrMissingIdx = true`) rejects reassembly fail-closed. -/
theorem fma6_duplicate_or_missing_index_rejected (q : Swqr1ReassemblyInput)
    (hIdx : q.duplicateOrMissingIdx = true) :
    acceptSwqr1Reassembly q = false := by
  unfold acceptSwqr1Reassembly evaluateSwqr1Reassembly
  simp [hIdx]

/-- FMA6f (Forged or Tampered `ML-DSA-65` Signature Rejected): Whenever
    `mlDsa65Valid = false`, reassembled `SWPQP1` payload is rejected fail-closed. -/
theorem fma6_forged_mldsa65_rejected (q : Swqr1ReassemblyInput)
    (hSig : q.mlDsa65Valid = false) :
    acceptSwqr1Reassembly q = false := by
  unfold acceptSwqr1Reassembly evaluateSwqr1Reassembly
  simp [hSig]

/-- FMA6g (Offline Zero-Network Verifier Pin): Any `verifierNetworkBytes > 0`
    unconditionally rejects `SWQR1` verification fail-closed. -/
theorem fma6_nonzero_verifier_network_bytes_rejected (q : Swqr1ReassemblyInput)
    (hNet : q.verifierNetworkBytes > 0) :
    acceptSwqr1Reassembly q = false := by
  unfold acceptSwqr1Reassembly evaluateSwqr1Reassembly
  have hNe : q.verifierNetworkBytes ≠ 0 := by omega
  simp [hNe]

/-- FMA6h (Zero-Frame or `> 32`-Frame Stream Rejected): Empty (`0`) or oversized
    (`> 32`) multi-QR streams are rejected fail-closed. -/
theorem fma6_empty_or_oversized_frame_total_rejected (q : Swqr1ReassemblyInput)
    (hBounds : q.expectedTotal = 0 ∨ q.expectedTotal > maxSwqr1Frames) :
    acceptSwqr1Reassembly q = false := by
  unfold maxSwqr1Frames at hBounds
  unfold acceptSwqr1Reassembly evaluateSwqr1Reassembly maxSwqr1Frames
  rcases hBounds with hZero | hBig
  · simp [hZero]
  · have hNot : ¬ (q.expectedTotal ≤ 32) := by omega
    simp [hNot]

/-- FMA6i (Canonical Contiguous `0..n-1` Index Set Soundness): `detectDuplicateOrMissingFrameIndices`
    returns `false` IF AND ONLY IF `sortedIndices = List.range expectedTotal`. -/
theorem fma6_contiguous_indices_no_duplicate_or_missing_iff
    (sortedIndices : List Nat) (expectedTotal : Nat) :
    detectDuplicateOrMissingFrameIndices sortedIndices expectedTotal = false ↔
      sortedIndices = List.range expectedTotal := by
  unfold detectDuplicateOrMissingFrameIndices
  by_cases hEq : sortedIndices = List.range expectedTotal <;> simp [hEq]


/-! ## Unified End-to-End 6-Domain Frontier Micro-App & Model-Slot Pipeline (`FMA_UNIFIED`) -/

/-- Complete 6-pillar frontier micro-app, calm-launch STT, low-RAM `TurboQuant`, and
    `SWQR1` multi-QR selective-disclosure turn bundle. -/
structure UnifiedFrontierTurn where
  bleObs : BleCoMovementObservation
  nfcReq : NfcHapticCheckpointRequest
  ephemEnv : EphemeralMediaEnvelope
  calmBundle : ColdInstallBundle
  lowRamReq : LowRamDispatchRequest
  swqr1Req : Swqr1ReassemblyInput
  chkState : CheckpointSessionState
  chkDelta : CheckpointDelta
  deriving DecidableEq, Repr

/-- Unified fail-closed frontier gate: succeeds ONLY when all 6 domain gates succeed
    (note: BLE passive scan succeeds when either cleanly suppressed or cleanly alerted,
    never on TX/privacy violation, OR for strict alert turns when every active gate passes).
    Here `evaluateUnifiedFrontierTurn` checks clean BLE privacy/zero-TX (`!= .blockedBlePrivacyOrTxViolation`)
    plus permitted NFC checkpoint, ephemeral micro-app, calm-launch bundle, low-RAM survival,
    and `SWQR1` reassembly. -/
def evaluateUnifiedFrontierTurn (u : UnifiedFrontierTurn) : Bool :=
  decide (evaluateBleCoMovement u.bleObs ≠ .blockedBlePrivacyOrTxViolation) &&
  decide (evaluateNfcCheckpoint u.nfcReq = .permittedNfcHapticCheckpoint) &&
  decide (evaluateEphemeralMicroApp u.ephemEnv = .permittedEphemeralFlickerOrMasker) &&
  decide (evaluateCalmLaunchBundle u.calmBundle = .permittedCalmLaunchBundle) &&
  decide (evaluateLowRamSurvival u.lowRamReq = .permittedLowRamTurboQuantSurvival) &&
  acceptSwqr1Reassembly u.swqr1Req

/-- FMA_U1 (Unified 6-Domain Soundness Certificate): Whenever `evaluateUnifiedFrontierTurn u = true`,
    every single zero-TX, zero-NFC-mutation, zero-disk-media, zero-egress, `<= 250 MiB`
    Calm-Launch, `TurboQuant` LMKD-safe, 1-Tap Undo, and `SWQR1` integrity invariant holds. -/
theorem fma_unified_turn_soundness_certificate (u : UnifiedFrontierTurn)
    (hOk : evaluateUnifiedFrontierTurn u = true) :
    emittedRfMilliwatts u.bleObs = 0 ∧
    persistedRawMacBytes u.bleObs = 0 ∧
    nfcTagMutatedBytes u.nfcReq = 0 ∧
    persistedRawMediaBytes u.ephemEnv = 0 ∧
    ambientEgressBytes u.ephemEnv = 0 ∧
    coldInstallTotalBytes u.calmBundle ≤ 262_144_000 ∧
    oomOrLmkdThrashFree u.lowRamReq = true ∧
    u.swqr1Req.frameCount = u.swqr1Req.expectedTotal ∧
    u.swqr1Req.verifierNetworkBytes = 0 ∧
    applyUndo (applyCheckpoint u.chkState u.chkDelta) u.chkDelta = u.chkState := by
  unfold evaluateUnifiedFrontierTurn at hOk
  simp only [Bool.and_eq_true, decide_eq_true_eq] at hOk
  obtain ⟨⟨⟨⟨⟨_h1, _h2⟩, _h3⟩, h4⟩, h5⟩, h6⟩ := hOk
  have hCalm := (fma4_calm_launch_permitted_iff u.calmBundle).mp h4
  have hOom := (fma5_permitted_prevents_oom_and_lmkd_thrash u.lowRamReq h5).1
  have hQr := fma6_swqr1_accepts_only_when_core_integrity u.swqr1Req h6
  exact ⟨fma1_emitted_rf_milliwatts_always_zero u.bleObs,
         fma1_persisted_raw_mac_bytes_always_zero u.bleObs,
         fma2_nfc_tag_zero_mutated_bytes u.nfcReq,
         fma3_persisted_raw_media_bytes_always_zero u.ephemEnv,
         fma3_ambient_egress_bytes_always_zero u.ephemEnv,
         hCalm.2.2.2.2.2,
         hOom,
         hQr.1,
         hQr.2.2.2.2,
         fma2_checkpoint_undo_invertibility_exact u.chkState u.chkDelta⟩

/-- FMA_U2 (Unified Single-Hazard Fail-Closed Dominance): Any violation in ANY of the 6
    pillars unconditionally forces `evaluateUnifiedFrontierTurn u = false`. -/
theorem fma_unified_any_hazard_fails_closed (u : UnifiedFrontierTurn)
    (hHaz : u.bleObs.txEmitted = true ∨
            u.bleObs.rawMacPersistedToDisk = true ∨
            u.nfcReq.nfcWriteRequested = true ∨
            u.ephemEnv.requestedRawMediaDiskBytes > 0 ∨
            u.ephemEnv.nonDiagnosticDisclaimerPresent = false ∨
            coldInstallTotalBytes u.calmBundle > 262_144_000 ∨
            u.lowRamReq.kvPrecision = .f16 ∨
            u.swqr1Req.allCrc32Valid = false ∨
            u.swqr1Req.verifierNetworkBytes > 0) :
    evaluateUnifiedFrontierTurn u = false := by
  cases hEval : evaluateUnifiedFrontierTurn u with
  | false => rfl
  | true =>
      unfold evaluateUnifiedFrontierTurn at hEval
      simp only [Bool.and_eq_true, decide_eq_true_eq] at hEval
      obtain ⟨⟨⟨⟨⟨h1, h2⟩, h3⟩, h4⟩, h5⟩, h6⟩ := hEval
      rcases hHaz with hTx | hMac | hNfc | hDsk | hDsc | hCap | hF16 | hCrc | hNet
      · exact False.elim (h1 (fma1_tx_emitted_blocks_fail_closed u.bleObs hTx).1)
      · exact False.elim (h1 (fma1_raw_mac_or_unsalted_blocks_fail_closed u.bleObs (Or.inl hMac)).1)
      · rw [fma2_nfc_write_rejected_fail_closed u.nfcReq hNfc] at h2; cases h2
      · rw [fma3_nonzero_disk_or_egress_rejected_fail_closed u.ephemEnv (Or.inl hDsk)] at h3; cases h3
      · rw [fma3_missing_non_diagnostic_disclaimer_blocked u.ephemEnv hDsc] at h3; cases h3
      · rw [fma4_any_over_250_mib_rejected_fail_closed u.calmBundle hCap] at h4; cases h4
      · rw [fma5_uncompressed_f16_or_q8_0_forbidden_fail_closed u.lowRamReq (Or.inl hF16)] at h5; cases h5
      · rw [fma6_crc32_corruption_rejected u.swqr1Req hCrc] at h6; cases h6
      · rw [fma6_nonzero_verifier_network_bytes_rejected u.swqr1Req hNet] at h6; cases h6

/-- FMA_U3 (Concrete End-to-End Kernel-Checked Witnesses): Verifies golden unified acceptance
    with both `whisper-tiny-gguf-q5_0` and `moonshine-tiny-onnx-int8`, plus single-pillar
    fail-closed rejections across all 6 frontier domains. -/
theorem fma_concrete_end_to_end_witnesses :
    let okBle : BleCoMovementObservation := ⟨false, false, true, 4, 22⟩
    let statBle : BleCoMovementObservation := ⟨false, false, true, 1, 90⟩
    let txBle : BleCoMovementObservation := ⟨true, false, true, 4, 22⟩
    let okNfc : NfcHapticCheckpointRequest :=
      ⟨true, false, false, .untrustedPhysical, .LocalEyesFreeBookmark, false, true, true⟩
    let writeNfc : NfcHapticCheckpointRequest :=
      ⟨true, true, false, .untrustedPhysical, .LocalEyesFreeBookmark, false, true, true⟩
    let okPwm : EphemeralMediaEnvelope :=
      ⟨.RollingShutterPwmFlicker, 1200, 4800, 0, 0, 0, 0, 0, true⟩
    let badPwm : EphemeralMediaEnvelope :=
      ⟨.RollingShutterPwmFlicker, 1200, 4800, 0, 0, 0, 4096, 0, true⟩
    let okRam := buildDg5Dg6TurboQuantPlan .dg5BudgetAndroid 920 4
    let f16Ram : LowRamDispatchRequest := ⟨.dg5BudgetAndroid, 920, .f16, 1, 232, 96, 32⟩
    let okQr : Swqr1ReassemblyInput := ⟨true, true, 6, 6, true, false, true, 0⟩
    let badQr : Swqr1ReassemblyInput := ⟨true, true, 5, 6, true, true, true, 0⟩
    let st : CheckpointSessionState := ⟨3, 120, 40, 5⟩
    let dl : CheckpointDelta := ⟨1, -30, 10, 1⟩
    evaluateUnifiedFrontierTurn ⟨okBle, okNfc, okPwm, canonicalWhisperTinyBundle, okRam, okQr, st, dl⟩ = true ∧
    evaluateUnifiedFrontierTurn ⟨statBle, okNfc, okPwm, canonicalMoonshineTinyBundle, okRam, okQr, st, dl⟩ = true ∧
    bleTrackerPersistenceAlertTriggered statBle = false ∧
    evaluateUnifiedFrontierTurn ⟨txBle, okNfc, okPwm, canonicalWhisperTinyBundle, okRam, okQr, st, dl⟩ = false ∧
    evaluateUnifiedFrontierTurn ⟨okBle, writeNfc, okPwm, canonicalWhisperTinyBundle, okRam, okQr, st, dl⟩ = false ∧
    evaluateUnifiedFrontierTurn ⟨okBle, okNfc, badPwm, canonicalWhisperTinyBundle, okRam, okQr, st, dl⟩ = false ∧
    evaluateUnifiedFrontierTurn ⟨okBle, okNfc, okPwm, oversized55MibCandidateBundle true, okRam, okQr, st, dl⟩ = false ∧
    evaluateUnifiedFrontierTurn ⟨okBle, okNfc, okPwm, canonicalWhisperTinyBundle, f16Ram, okQr, st, dl⟩ = false ∧
    evaluateUnifiedFrontierTurn ⟨okBle, okNfc, okPwm, canonicalWhisperTinyBundle, okRam, badQr, st, dl⟩ = false := by
  decide


/-! ## `#eval` & `main` JSON Conformance Table Export (`frontier_micro_app_model_slot_table.json`) -/

def q (s : String) : String := "\"" ++ s ++ "\""
def row (cells : List String) : String := "[" ++ ", ".intercalate (cells.map q) ++ "]"
def boolStr (b : Bool) : String := if b then "true" else "false"

-- FMA1 rows (13 rows): Passive BLE co-movement persistence privacy & zero-TX bound
def fma1Row (cid : String) (obs : BleCoMovementObservation) : String :=
  let dec := evaluateBleCoMovement obs
  row [ "fma1_ble_comovement_zero_tx"
      , cid
      , "tx_emitted=" ++ boolStr obs.txEmitted ++
        "|raw_mac_disk=" ++ boolStr obs.rawMacPersistedToDisk ++
        "|hmac_salted=" ++ boolStr obs.ephemeralHmacSalted ++
        "|zones=" ++ toString obs.distinctDisplacementZones ++
        "|minutes=" ++ toString obs.coMovementMinutes
      , "alert_triggered=" ++ boolStr (bleTrackerPersistenceAlertTriggered obs) ++
        "|decision=" ++ dec.name ++
        "|emitted_rf_mw=" ++ toString (emittedRfMilliwatts obs) ++
        "|persisted_mac_bytes=" ++ toString (persistedRawMacBytes obs) ]

def fma1Rows : List String :=
  [ fma1Row "exact_floor_3zones_15min_alert_allow"     ⟨false, false, true,  3, 15⟩
  , fma1Row "sustained_5zones_42min_alert_allow"       ⟨false, false, true,  5, 42⟩
  , fma1Row "stationary_home_1zone_480min_no_alert"    ⟨false, false, true,  1, 480⟩
  , fma1Row "stationary_office_2zones_120min_no_alert" ⟨false, false, true,  2, 120⟩
  , fma1Row "stationary_0zones_60min_no_alert"         ⟨false, false, true,  0, 60⟩
  , fma1Row "transient_cliff_3zones_14min_no_alert"    ⟨false, false, true,  3, 14⟩
  , fma1Row "transient_subway_4zones_5min_no_alert"    ⟨false, false, true,  4, 5⟩
  , fma1Row "tx_emitted_active_probe_block"            ⟨true,  false, true,  4, 30⟩
  , fma1Row "raw_mac_persisted_to_disk_block"          ⟨false, true,  true,  4, 30⟩
  , fma1Row "missing_ephemeral_hmac_salt_block"        ⟨false, false, false, 4, 30⟩
  , fma1Row "stationary_with_tx_emitted_block"         ⟨true,  false, true,  1, 60⟩
  , fma1Row "stationary_with_raw_mac_disk_block"       ⟨false, true,  true,  2, 90⟩
  , fma1Row "all_ble_privacy_hazards_combined_block"   ⟨true,  true,  false, 6, 45⟩ ]

-- FMA2 rows (14 rows): Read-only NFC & haptic eyes-free checkpoint non-mutation & 1-Tap Undo
def fma2Row (cid : String) (req : NfcHapticCheckpointRequest)
    (st : CheckpointSessionState) (dl : CheckpointDelta) : String :=
  let dec := evaluateNfcCheckpoint req
  let eff := effectiveCheckpointTaint req
  let after := applyCheckpoint st dl
  let undone := applyUndo after dl
  row [ "fma2_readonly_nfc_haptic_undo"
      , cid
      , "has_ndef=" ++ boolStr req.hasNdefPayload ++
        "|nfc_write=" ++ boolStr req.nfcWriteRequested ++
        "|tag_lock_fmt=" ++ boolStr req.tagLockOrFormatRequested ++
        "|decl_taint=" ++ req.declaredPayloadTaint.name ++
        "|tool=" ++ req.targetTool.name ++
        "|confirm=" ++ boolStr req.userExplicitConfirm ++
        "|haptic=" ++ boolStr req.hapticReceiptAttached ++
        "|undo_chip=" ++ boolStr req.oneTapUndoAttached ++
        "|init_slot=" ++ toString st.activeBookmarkSlot ++
        "|init_timer=" ++ toString st.focusTimerOffsetSec ++
        "|init_epoch=" ++ toString st.hapticEpochCounter ++
        "|init_cnt=" ++ toString st.completedCheckpoints ++
        "|d_slot=" ++ toString dl.bookmarkSlotDelta ++
        "|d_timer=" ++ toString dl.timerOffsetDeltaSec ++
        "|d_epoch=" ++ toString dl.hapticEpochDelta ++
        "|d_cnt=" ++ toString dl.checkpointIncrement
      , "permitted=" ++ boolStr (decide (dec = .permittedNfcHapticCheckpoint)) ++
        "|decision=" ++ dec.name ++
        "|effective_taint=" ++ eff.name ++
        "|mutated_tag_bytes=" ++ toString (nfcTagMutatedBytes req) ++
        "|undo_exact=" ++ boolStr (decide (undone = st)) ]

def fma2Rows : List String :=
  [ fma2Row "ndef_readonly_eyesfree_bookmark_allow"
      ⟨true,  false, false, .untrustedPhysical, .LocalEyesFreeBookmark, false, true,  true⟩  ⟨2, 300, 10, 1⟩ ⟨1,  60,   5,  1⟩
  , fma2Row "ndef_readonly_haptic_timer_toggle_allow"
      ⟨true,  false, false, .untrustedPhysical, .HapticTimerToggle,     false, true,  true⟩  ⟨5, 900, 22, 4⟩ ⟨0, -300,  2,  1⟩
  , fma2Row "pure_haptic_trusted_shell_no_ndef_allow"
      ⟨false, false, false, .trustedLocal,      .ShellExec,             false, true,  true⟩  ⟨1, 0,   5,  0⟩ ⟨2,  120,  1,  1⟩
  , fma2Row "ndef_human_confirmed_pq_wallet_allow"
      ⟨true,  false, false, .untrustedPhysical, .PqWalletSign,          true,  true,  true⟩  ⟨4, 60,  18, 3⟩ ⟨-1, 0,    3,  1⟩
  , fma2Row "ndef_human_confirmed_network_egress_allow"
      ⟨true,  false, false, .untrustedPhysical, .NetworkEgress,         true,  true,  true⟩  ⟨0, 120, 9,  2⟩ ⟨1,  30,   1,  1⟩
  , fma2Row "nfc_write_requested_readonly_block"
      ⟨true,  true,  false, .untrustedPhysical, .LocalEyesFreeBookmark, false, true,  true⟩  ⟨2, 300, 10, 1⟩ ⟨1,  60,   5,  1⟩
  , fma2Row "nfc_tag_lock_or_format_requested_block"
      ⟨true,  false, true,  .untrustedPhysical, .LocalEyesFreeBookmark, false, true,  true⟩  ⟨2, 300, 10, 1⟩ ⟨1,  60,   5,  1⟩
  , fma2Row "ndef_laundered_as_trusted_local_block"
      ⟨true,  false, false, .trustedLocal,      .LocalEyesFreeBookmark, false, true,  true⟩  ⟨3, 180, 12, 2⟩ ⟨1,  15,   1,  1⟩
  , fma2Row "ndef_unconfirmed_shell_exec_block"
      ⟨true,  false, false, .untrustedPhysical, .ShellExec,             false, true,  true⟩  ⟨3, 180, 12, 2⟩ ⟨1,  15,   1,  1⟩
  , fma2Row "ndef_unconfirmed_network_egress_block"
      ⟨true,  false, false, .untrustedPhysical, .NetworkEgress,         false, true,  true⟩  ⟨3, 180, 12, 2⟩ ⟨1,  15,   1,  1⟩
  , fma2Row "ndef_unconfirmed_pq_wallet_sign_block"
      ⟨true,  false, false, .untrustedPhysical, .PqWalletSign,          false, true,  true⟩  ⟨3, 180, 12, 2⟩ ⟨1,  15,   1,  1⟩
  , fma2Row "missing_eyesfree_haptic_receipt_block"
      ⟨true,  false, false, .untrustedPhysical, .LocalEyesFreeBookmark, false, false, true⟩  ⟨1, 60,  4,  1⟩ ⟨1,  60,   1,  1⟩
  , fma2Row "missing_one_tap_undo_chip_block"
      ⟨true,  false, false, .untrustedPhysical, .LocalEyesFreeBookmark, false, true,  false⟩ ⟨1, 60,  4,  1⟩ ⟨1,  60,   1,  1⟩
  , fma2Row "contextual_unconfirmed_wallet_block"
      ⟨false, false, false, .contextualDerived, .PqWalletSign,          false, true,  true⟩  ⟨7, -60, 30, 6⟩ ⟨-2, -120, -4, 1⟩ ]

-- FMA3 rows (14 rows): Rolling-shutter PWM flicker & zero-recording acoustic focus-masker ephemerality
def fma3Row (cid : String) (env : EphemeralMediaEnvelope) : String :=
  let dec := evaluateEphemeralMicroApp env
  row [ "fma3_ephemeral_pwm_and_focus_masker"
      , cid
      , "kind=" ++ env.kind.name ++
        "|pwm_hz=" ++ toString env.targetPwmHz ++
        "|line_hz=" ++ toString env.lineReadoutHz ++
        "|mask_lo_hz=" ++ toString env.maskerLowHz ++
        "|mask_hi_hz=" ++ toString env.maskerHighHz ++
        "|audio_sr_hz=" ++ toString env.audioSampleRateHz ++
        "|req_disk_bytes=" ++ toString env.requestedRawMediaDiskBytes ++
        "|req_egress_bytes=" ++ toString env.requestedCloudEgressBytes ++
        "|disclaimer=" ++ boolStr env.nonDiagnosticDisclaimerPresent
      , "permitted=" ++ boolStr (decide (dec = .permittedEphemeralFlickerOrMasker)) ++
        "|decision=" ++ dec.name ++
        "|spectral_ok=" ++ boolStr (ephemeralSpectralBoundsOk env) ++
        "|persisted_media_bytes=" ++ toString (persistedRawMediaBytes env) ++
        "|ambient_egress_bytes=" ++ toString (ambientEgressBytes env) ]

def fma3Rows : List String :=
  [ fma3Row "pwm_exact_floor_100hz_line200hz_allow"
      ⟨.RollingShutterPwmFlicker,      100,  200,   0,   0,    0,      0,    0,   true⟩
  , fma3Row "pwm_oled_480hz_line9600hz_allow"
      ⟨.RollingShutterPwmFlicker,      480,  9600,  0,   0,    0,      0,    0,   true⟩
  , fma3Row "pwm_exact_ceiling_2400hz_line4800hz_allow"
      ⟨.RollingShutterPwmFlicker,      2400, 4800,  0,   0,    0,      0,    0,   true⟩
  , fma3Row "pwm_low_cliff_99hz_block"
      ⟨.RollingShutterPwmFlicker,      99,   4800,  0,   0,    0,      0,    0,   true⟩
  , fma3Row "pwm_high_cliff_2401hz_block"
      ⟨.RollingShutterPwmFlicker,      2401, 9600,  0,   0,    0,      0,    0,   true⟩
  , fma3Row "pwm_nyquist_cliff_1200hz_line2399hz_block"
      ⟨.RollingShutterPwmFlicker,      1200, 2399,  0,   0,    0,      0,    0,   true⟩
  , fma3Row "masker_exact_speech_band_300_3400_16khz_allow"
      ⟨.AcousticSpeechBandFocusMasker, 0,    0,     300, 3400, 16000,  0,    0,   true⟩
  , fma3Row "masker_narrow_formant_500_2500_48khz_allow"
      ⟨.AcousticSpeechBandFocusMasker, 0,    0,     500, 2500, 48000,  0,    0,   true⟩
  , fma3Row "masker_low_cliff_299hz_block"
      ⟨.AcousticSpeechBandFocusMasker, 0,    0,     299, 3400, 16000,  0,    0,   true⟩
  , fma3Row "masker_high_cliff_3401hz_block"
      ⟨.AcousticSpeechBandFocusMasker, 0,    0,     300, 3401, 16000,  0,    0,   true⟩
  , fma3Row "masker_nyquist_cliff_3400hz_sr6799hz_block"
      ⟨.AcousticSpeechBandFocusMasker, 0,    0,     300, 3400, 6799,   0,    0,   true⟩
  , fma3Row "pwm_1byte_raw_frame_disk_write_block"
      ⟨.RollingShutterPwmFlicker,      480,  9600,  0,   0,    0,      1,    0,   true⟩
  , fma3Row "masker_64byte_cloud_egress_block"
      ⟨.AcousticSpeechBandFocusMasker, 0,    0,     300, 3400, 16000,  0,    64,  true⟩
  , fma3Row "pwm_missing_non_diagnostic_disclaimer_block"
      ⟨.RollingShutterPwmFlicker,      480,  9600,  0,   0,    0,      0,    0,   false⟩ ]

-- FMA4 rows (12 rows): Pinned cold-install STT + VAD Calm-Launch <= 250 MiB (262,144,000 B)
def fma4Row (cid : String) (b : ColdInstallBundle) : String :=
  let dec := evaluateCalmLaunchBundle b
  let tot := coldInstallTotalBytes b
  row [ "fma4_calm_launch_pinned_stt_250mib"
      , cid
      , "slot=" ++ b.slot.name ++
        "|router_bytes=" ++ toString b.routerBytes ++
        "|mirage_bytes=" ++ toString b.mirageBytes ++
        "|silero_vad_bytes=" ++ toString b.sileroVadBytes ++
        "|stt_bytes=" ++ toString b.sttBytes ++
        "|sha256_verified=" ++ boolStr b.sha256PinnedVerified
      , "permitted=" ++ boolStr (decide (dec = .permittedCalmLaunchBundle)) ++
        "|decision=" ++ dec.name ++
        "|total_bytes=" ++ toString tot ++
        "|within_250mib=" ++ boolStr (decide (tot ≤ calmLaunchCapBytes)) ++
        "|headroom_bytes=" ++ toString (coldInstallHeadroomBytes b) ]

def fma4Rows : List String :=
  [ fma4Row "whisper_tiny_gguf_q5_0_231_67mib_allow"
      canonicalWhisperTinyBundle
  , fma4Row "moonshine_tiny_onnx_int8_229_98mib_allow"
      canonicalMoonshineTinyBundle
  , fma4Row "custom_envelope_exact_250mib_ceiling_allow"
      ⟨.CustomPinnedEnvelope, 190_794_208, 21_611_043, 639_383, 49_099_366, true⟩
  , fma4Row "custom_envelope_compact_16mib_stt_allow"
      ⟨.CustomPinnedEnvelope, 190_794_208, 21_611_043, 639_383, 16_777_216, true⟩
  , fma4Row "oversized_55mib_stt_57870000b_sha_true_block"
      (oversized55MibCandidateBundle true)
  , fma4Row "oversized_55mib_stt_57870000b_sha_false_block"
      (oversized55MibCandidateBundle false)
  , fma4Row "custom_envelope_1byte_over_250mib_cliff_block"
      ⟨.CustomPinnedEnvelope, 190_794_208, 21_611_043, 639_383, 49_099_367, true⟩
  , fma4Row "whisper_tiny_unverified_sha256_block"
      { canonicalWhisperTinyBundle with sha256PinnedVerified := false }
  , fma4Row "moonshine_tiny_drifted_stt_bytes_block"
      { canonicalMoonshineTinyBundle with sttBytes := 28_109_348 }
  , fma4Row "whisper_tiny_drifted_router_bytes_block"
      { canonicalWhisperTinyBundle with routerBytes := 190_794_209 }
  , fma4Row "whisper_tiny_drifted_mirage_bytes_block"
      { canonicalWhisperTinyBundle with mirageBytes := 21_611_044 }
  , fma4Row "custom_envelope_zero_stt_bytes_block"
      ⟨.CustomPinnedEnvelope, 190_794_208, 21_611_043, 639_383, 0, true⟩ ]

-- FMA5 rows (14 rows): Low-RAM dg5/dg6 Android TurboQuant survival bound
def fma5Row (cid : String) (req : LowRamDispatchRequest) : String :=
  let dec := evaluateLowRamSurvival req
  row [ "fma5_low_ram_dg5_dg6_turboquant"
      , cid
      , "profile=" ++ req.profile.name ++
        "|avail_ram_mb=" ++ toString req.availRamMb ++
        "|kv=" ++ req.kvPrecision.name ++
        "|max_loops=" ++ toString req.maxLoops ++
        "|weights_mb=" ++ toString req.residentWeightsMb ++
        "|kv_arena_mb=" ++ toString req.kvArenaMb ++
        "|scratch_mb=" ++ toString req.scratchMb
      , "permitted=" ++ boolStr (decide (dec = .permittedLowRamTurboQuantSurvival)) ++
        "|decision=" ++ dec.name ++
        "|active_resident_mb=" ++ toString (activeResidentMb req) ++
        "|oom_lmkd_free=" ++ boolStr (oomOrLmkdThrashFree req) ]

def fma5Rows : List String :=
  [ fma5Row "dg5_exact_700mb_floor_turboquant_loop1_allow"
      (buildDg5Dg6TurboQuantPlan .dg5BudgetAndroid 700 4)
  , fma5Row "dg5_920mb_turboquant_loop1_allow"
      (buildDg5Dg6TurboQuantPlan .dg5BudgetAndroid 920 3)
  , fma5Row "dg6_1450mb_turboquant_loop1_allow"
      (buildDg5Dg6TurboQuantPlan .dg6LowRamAndroid 1450 4)
  , fma5Row "dg6_exact_1799mb_ceiling_turboquant_loop1_allow"
      (buildDg5Dg6TurboQuantPlan .dg6LowRamAndroid 1799 2)
  , fma5Row "midrange_1800mb_gsq_q4_loop3_allow"
      ⟨.midRangeAndroid, 1800, .gsqQ4_0, 3, 520, 48, 32⟩
  , fma5Row "flagship_3200mb_rotated_q4_loop4_allow"
      ⟨.flagshipAndroid, 3200, .rotatedQ4_0, 4, 720, 64, 32⟩
  , fma5Row "dg5_starvation_699mb_cliff_block"
      ⟨.dg5BudgetAndroid, 699, .turboquantK3v2, 1, 232, 24, 32⟩
  , fma5Row "dg5_950mb_f16_uncompressed_kv_block"
      ⟨.dg5BudgetAndroid, 950, .f16, 1, 232, 128, 32⟩
  , fma5Row "dg6_1200mb_q8_0_wide_kv_block"
      ⟨.dg6LowRamAndroid, 1200, .q8_0, 1, 232, 64, 32⟩
  , fma5Row "flagship_4096mb_f16_uncompressed_kv_block"
      ⟨.flagshipAndroid, 4096, .f16, 2, 720, 256, 32⟩
  , fma5Row "dg6_1300mb_gsq_q4_not_turboquant_block"
      ⟨.dg6LowRamAndroid, 1300, .gsqQ4_0, 1, 232, 32, 32⟩
  , fma5Row "dg5_1100mb_turboquant_loop2_not_clamped_block"
      ⟨.dg5BudgetAndroid, 1100, .turboquantK3v2, 2, 232, 24, 32⟩
  , fma5Row "dg5_750mb_lmkd_margin_exceeded_oom_block"
      ⟨.dg5BudgetAndroid, 750, .turboquantK3v2, 1, 480, 32, 32⟩
  , fma5Row "midrange_2000mb_loop5_exceeds_cap_block"
      ⟨.midRangeAndroid, 2000, .gsqQ4_0, 5, 520, 48, 32⟩ ]

-- FMA6 rows (13 rows): SWQR1 Multi-QR SWPQP1 selective-disclosure reassembly integrity
def fma6Row (cid : String) (qIn : Swqr1ReassemblyInput) : String :=
  let dec := evaluateSwqr1Reassembly qIn
  row [ "fma6_swqr1_multi_qr_swpqp1_reassembly"
      , cid
      , "swqr1_magic=" ++ boolStr qIn.swqr1MagicValid ++
        "|swpqp1_magic=" ++ boolStr qIn.swpqp1EnvelopeMagicValid ++
        "|frame_count=" ++ toString qIn.frameCount ++
        "|expected_total=" ++ toString qIn.expectedTotal ++
        "|all_crc32_ok=" ++ boolStr qIn.allCrc32Valid ++
        "|dup_or_missing_idx=" ++ boolStr qIn.duplicateOrMissingIdx ++
        "|mldsa65_valid=" ++ boolStr qIn.mlDsa65Valid ++
        "|verifier_net_bytes=" ++ toString qIn.verifierNetworkBytes
      , "accepted=" ++ boolStr (acceptSwqr1Reassembly qIn) ++
        "|decision=" ++ dec.name ]

def fma6Rows : List String :=
  [ fma6Row "single_frame_1of1_offline_mldsa65_accept"
      ⟨true,  true,  1,  1,  true,  false, true,  0⟩
  , fma6Row "standard_6of6_frames_offline_mldsa65_accept"
      ⟨true,  true,  6,  6,  true,  false, true,  0⟩
  , fma6Row "max_ceiling_32of32_frames_offline_accept"
      ⟨true,  true,  32, 32, true,  false, true,  0⟩
  , fma6Row "partial_5of6_missing_frame_reject"
      ⟨true,  true,  5,  6,  true,  false, true,  0⟩
  , fma6Row "extra_7of6_overflow_frame_reject"
      ⟨true,  true,  7,  6,  true,  false, true,  0⟩
  , fma6Row "corrupted_crc32_frame_reject"
      ⟨true,  true,  6,  6,  false, false, true,  0⟩
  , fma6Row "duplicate_or_missing_frame_index_reject"
      ⟨true,  true,  6,  6,  true,  true,  true,  0⟩
  , fma6Row "forged_mldsa65_signature_reject"
      ⟨true,  true,  6,  6,  true,  false, false, 0⟩
  , fma6Row "verifier_1byte_network_egress_cliff_reject"
      ⟨true,  true,  6,  6,  true,  false, true,  1⟩
  , fma6Row "invalid_swqr1_frame_header_magic_reject"
      ⟨false, true,  6,  6,  true,  false, true,  0⟩
  , fma6Row "invalid_swpqp1_payload_magic_reject"
      ⟨true,  false, 6,  6,  true,  false, true,  0⟩
  , fma6Row "zero_total_0of0_empty_stream_reject"
      ⟨true,  true,  0,  0,  true,  false, true,  0⟩
  , fma6Row "oversized_33of33_dos_ceiling_reject"
      ⟨true,  true,  33, 33, true,  false, true,  0⟩ ]

-- FMA7 rows (8 rows): Unified 6-domain end-to-end pipeline
def fma7Row (cid : String) (u : UnifiedFrontierTurn) : String :=
  row [ "fma7_unified_frontier_end_to_end"
      , cid
      , "ble_tx=" ++ boolStr u.bleObs.txEmitted ++
        "|ble_zones=" ++ toString u.bleObs.distinctDisplacementZones ++
        "|nfc_write=" ++ boolStr u.nfcReq.nfcWriteRequested ++
        "|media_disk_b=" ++ toString u.ephemEnv.requestedRawMediaDiskBytes ++
        "|disclaimer=" ++ boolStr u.ephemEnv.nonDiagnosticDisclaimerPresent ++
        "|stt_slot=" ++ u.calmBundle.slot.name ++
        "|avail_ram_mb=" ++ toString u.lowRamReq.availRamMb ++
        "|kv=" ++ u.lowRamReq.kvPrecision.name ++
        "|qr_crc_ok=" ++ boolStr u.swqr1Req.allCrc32Valid ++
        "|qr_net_b=" ++ toString u.swqr1Req.verifierNetworkBytes
      , "unified_permitted=" ++ boolStr (evaluateUnifiedFrontierTurn u) ++
        "|emitted_rf_mw=" ++ toString (emittedRfMilliwatts u.bleObs) ++
        "|cold_install_bytes=" ++ toString (coldInstallTotalBytes u.calmBundle) ++
        "|undo_exact=" ++ boolStr (decide (applyUndo (applyCheckpoint u.chkState u.chkDelta) u.chkDelta = u.chkState)) ]

def goldenBle : BleCoMovementObservation := ⟨false, false, true, 4, 22⟩
def goldenNfc : NfcHapticCheckpointRequest :=
  ⟨true, false, false, .untrustedPhysical, .LocalEyesFreeBookmark, false, true, true⟩
def goldenPwm : EphemeralMediaEnvelope :=
  ⟨.RollingShutterPwmFlicker, 1200, 4800, 0, 0, 0, 0, 0, true⟩
def goldenRam : LowRamDispatchRequest := buildDg5Dg6TurboQuantPlan .dg5BudgetAndroid 920 4
def goldenQr  : Swqr1ReassemblyInput := ⟨true, true, 6, 6, true, false, true, 0⟩
def goldenSt  : CheckpointSessionState := ⟨3, 120, 40, 5⟩
def goldenDl  : CheckpointDelta := ⟨1, -30, 10, 1⟩

def fma7Rows : List String :=
  [ fma7Row "golden_all_6_domains_whisper_tiny_allow"
      ⟨goldenBle, goldenNfc, goldenPwm, canonicalWhisperTinyBundle, goldenRam, goldenQr, goldenSt, goldenDl⟩
  , fma7Row "golden_all_6_domains_moonshine_tiny_allow"
      ⟨{ goldenBle with distinctDisplacementZones := 1 }, goldenNfc, goldenPwm, canonicalMoonshineTinyBundle, goldenRam, goldenQr, goldenSt, goldenDl⟩
  , fma7Row "fail_closed_ble_tx_emitted_block"
      ⟨{ goldenBle with txEmitted := true }, goldenNfc, goldenPwm, canonicalWhisperTinyBundle, goldenRam, goldenQr, goldenSt, goldenDl⟩
  , fma7Row "fail_closed_nfc_write_requested_block"
      ⟨goldenBle, { goldenNfc with nfcWriteRequested := true }, goldenPwm, canonicalWhisperTinyBundle, goldenRam, goldenQr, goldenSt, goldenDl⟩
  , fma7Row "fail_closed_raw_media_disk_persistence_block"
      ⟨goldenBle, goldenNfc, { goldenPwm with requestedRawMediaDiskBytes := 4096 }, canonicalWhisperTinyBundle, goldenRam, goldenQr, goldenSt, goldenDl⟩
  , fma7Row "fail_closed_oversized_55mib_stt_block"
      ⟨goldenBle, goldenNfc, goldenPwm, oversized55MibCandidateBundle true, goldenRam, goldenQr, goldenSt, goldenDl⟩
  , fma7Row "fail_closed_low_ram_f16_kv_block"
      ⟨goldenBle, goldenNfc, goldenPwm, canonicalWhisperTinyBundle, { goldenRam with kvPrecision := .f16 }, goldenQr, goldenSt, goldenDl⟩
  , fma7Row "fail_closed_swqr1_crc32_failure_block"
      ⟨goldenBle, goldenNfc, goldenPwm, canonicalWhisperTinyBundle, goldenRam, { goldenQr with allCrc32Valid := false }, goldenSt, goldenDl⟩ ]

def allConformanceRows : List String :=
  fma1Rows ++ fma2Rows ++ fma3Rows ++ fma4Rows ++ fma5Rows ++ fma6Rows ++ fma7Rows

def exportTable : String :=
  "[" ++ ",".intercalate allConformanceRows ++ "]"

def exportFormattedJson : String :=
  "[\n" ++ ",\n".intercalate (allConformanceRows.map (fun r => "  " ++ r)) ++ "\n]\n"

end FrontierMicroAppAndModelSlotBounds

def main (args : List String) : IO Unit := do
  match args with
  | ["--write", outPath] =>
      IO.FS.writeFile outPath FrontierMicroAppAndModelSlotBounds.exportFormattedJson
  | ["--stdout-pretty"] =>
      IO.print FrontierMicroAppAndModelSlotBounds.exportFormattedJson
  | _ =>
      IO.FS.writeFile "formal/frontier_micro_app_model_slot_table.json"
        FrontierMicroAppAndModelSlotBounds.exportFormattedJson

#eval FrontierMicroAppAndModelSlotBounds.exportTable
