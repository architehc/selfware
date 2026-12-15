/-
  selfware mobile Model #32 (Mobile Model #21): Wave 5 Frontier Consumer Shields,
  48 kHz Ultrasonic Beacon Audit & Voice Quarantine, Barometric + 50/60 Hz Mains
  Outage Readiness, Hardware-Honest Non-NFC Caregiver Check-In, Tri-Modal Contact
  Bearing Harmonic Inspector, and 13-LoRA / 3-RX-DSP Fleet Closure Bounds —
  Core Lean 4 only (no Mathlib, zero proof escapes; every theorem is
  constructively proved in the Lean 4 kernel).

  Check with:
    `lean formal/FrontierWave5ShieldAndOutageBounds.lean`
    `lake env lean --run formal/FrontierWave5ShieldAndOutageBounds.lean`
  (`scripts/check_formal.sh` checks every theorem and compares the `#eval`
  table against `formal/frontier_wave5_shield_outage_table.json`).

  What is proved (58 constructive theorems across 6 decidable domains + master FWS_U):
  * FWS1 (#06 Fine-Print Auto-Renewal & Dark-Pattern Roachtel Shield):
         Enforces `<UNTRUSTED_VISION_OCR>` quarantine (`toolsDisabled = true`,
         `cloudEgressBytes = 0`), detects hidden auto-renewal, pre-checked upsell,
         and roachtel cancellation-maze traps, enforces pre-renewal cancellation
         lead window `cancelLeadDays >= 3`, and proves exact 1-tap `swundo1`
         plus arbitrary-depth LIFO undo invertibility.
  * FWS2 (#08 48 kHz Ultrasonic Retail/TV Cross-Device Beacon Audit & Voice Quarantine):
         Enforces strict Nyquist gate `2 * 22000 <= sampleRateHz` (rejecting
         `16000 Hz` fail-closed as `UnobservableNyquistNeeds48k`), detects
         `18000..=22000 Hz` cross-device ultrasonic beacons at `snrTenthDb >= 120`
         (`12.0 dB`), enforces automatic `whisper_local` audio-input isolation
         against ultrasonic command smuggling, and guarantees `persistedPcmBytes = 0`.
  * FWS3 (#09 Barometric dP/dt Storm-Front & 50/60 Hz Mains-Dropout Outage Readiness Kit):
         Fuses 3-hour barometric pressure tendency (`dp3hTenthHpa <= -20` rapid
         drop, `<= -40` bombogenesis / severe storm front) with 3-axis magnetometer
         `50/60 Hz` mains-hum dropout detection (`mainsHumNt < 80` = `< 0.08 uT`)
         to activate offline flash-vault shelter and first-aid readiness with
         `cloudEgressBytes = 0`.
  * FWS4 (#10 Hardware-Honest Non-NFC Tablet Caregiver Check-In):
         Proves `deviceHasNfc = false -> nfcPromptEmitted = false /\
         selectedTransport = QrOpticalCareFallback`, enforces `<UNTRUSTED_QR_PAYLOAD>`
         quarantine (`toolsDisabled = true`), WCAG AAA `contrastX100 >= 700`
         (`7.00:1`), tactile hit targets `>= 48 dp` and `>= 44 pt`, zero cloud
         egress, and exact reversible caregiver dose check-in (`swundo1`).
  * FWS5 (#11 Contact IMU + Magnetometer + 16 kHz Bearing Harmonic Inspector):
         Corroborates 3-axis IMU crest factor (`imuCrestX100 >= 350`), magnetic
         slip-frequency band (`5..=150` tenth-Hz), and `16 kHz` acoustic harmonic
         ratio (`nyquistOk8kHz = true`, `acousticHarmonicRatioX100 >= 180`) for
         early-warning classification with `persistedRawBytes = 0` and mandatory
         non-diagnostic preventive disclaimer.
  * FWS6 (Wave 5 13-LoRA Fleet & 3/3 Verified RX-Only DSP Head Closure):
         Certifies all `13` Rank-8 BF16 LoRA packs `<= 8,388,608 B` (`3,823,649 B`
         each, `49,707,437 B` fleet total), `3/3` Studio #9 ONNX DSP heads
         `<= 4,194,304 B` with `transmitCapable = false` fail-closed, and
         `ambientEgressBytes = 0`.
  * FWS_U (Master Wave 5 Unified 6-Domain Soundness & Fail-Closed Certificate):
         Proves simultaneous satisfaction of all 6 Wave 5 domain invariants,
         total cloud egress = `0`, total raw media/sensor bytes persisted = `0`,
         exact `swundo1` reversibility, and single-hazard fail-closed dominance.
-/

namespace FrontierWave5ShieldAndOutageBounds

/-! ## Unified Fail-Closed Typed Decision Outcome (`Wave5ShieldDecision`) -/

/-- Structured fail-closed decision outcomes across all six Wave 5 Frontier Shield,
    Ultrasonic Voice Quarantine, Storm/Mains Outage Readiness, Non-NFC Caregiver,
    Contact Bearing Harmonic, and 13-LoRA / 3-RX-DSP Fleet Closure gates. -/
inductive Wave5ShieldDecision where
  | permittedRoachtelShieldAlert
  | permittedCleanContractSummary
  | blockedFinePrintOcrOrUndoViolation
  | unobservableNyquistNeeds48k
  | detectedUltrasonicBeaconVoiceQuarantined
  | cleanUltrasonicSpectrumNoBeacon
  | blockedUltrasonicPcmRetentionOrVoiceLeak
  | triggeredSevereBombogenesisOutageKit
  | triggeredStormOrMainsOutageReadiness
  | nominalBarometricAndMainsStandby
  | blockedOutageKitCloudEgressViolation
  | permittedCaregiverDoseCheckIn
  | blockedCaregiverNfcA11yOrQrTaintViolation
  | flaggedBearingHarmonicEarlyWarning
  | nominalBearingHarmonicInspection
  | blockedBearingNyquistRetentionOrDisclaimer
  | certifiedWave5LoraAndRxDspFleet
  | blockedWave5FleetSizeTxOrEgressViolation
  deriving DecidableEq, Repr

/-- Canonical wire identifier for each `Wave5ShieldDecision`. -/
def Wave5ShieldDecision.name : Wave5ShieldDecision → String
  | .permittedRoachtelShieldAlert               => "permitted_roachtel_shield_alert"
  | .permittedCleanContractSummary              => "permitted_clean_contract_summary"
  | .blockedFinePrintOcrOrUndoViolation         => "blocked_fine_print_ocr_or_undo_violation"
  | .unobservableNyquistNeeds48k                => "unobservable_nyquist_needs_48k"
  | .detectedUltrasonicBeaconVoiceQuarantined   => "detected_ultrasonic_beacon_voice_quarantined"
  | .cleanUltrasonicSpectrumNoBeacon            => "clean_ultrasonic_spectrum_no_beacon"
  | .blockedUltrasonicPcmRetentionOrVoiceLeak   => "blocked_ultrasonic_pcm_retention_or_voice_leak"
  | .triggeredSevereBombogenesisOutageKit       => "triggered_severe_bombogenesis_outage_kit"
  | .triggeredStormOrMainsOutageReadiness       => "triggered_storm_or_mains_outage_readiness"
  | .nominalBarometricAndMainsStandby           => "nominal_barometric_and_mains_standby"
  | .blockedOutageKitCloudEgressViolation       => "blocked_outage_kit_cloud_egress_violation"
  | .permittedCaregiverDoseCheckIn              => "permitted_caregiver_dose_check_in"
  | .blockedCaregiverNfcA11yOrQrTaintViolation  => "blocked_caregiver_nfc_a11y_or_qr_taint_violation"
  | .flaggedBearingHarmonicEarlyWarning         => "flagged_bearing_harmonic_early_warning"
  | .nominalBearingHarmonicInspection           => "nominal_bearing_harmonic_inspection"
  | .blockedBearingNyquistRetentionOrDisclaimer => "blocked_bearing_nyquist_retention_or_disclaimer"
  | .certifiedWave5LoraAndRxDspFleet            => "certified_wave5_lora_and_rx_dsp_fleet"
  | .blockedWave5FleetSizeTxOrEgressViolation   => "blocked_wave5_fleet_size_tx_or_egress_violation"


/-! ## `FWS1` — `#06` Fine-Print Auto-Renewal & Dark-Pattern Roachtel Shield -/

/-- Minimum pre-renewal cancellation reminder lead window in days (`>= 3` days). -/
def minCancelLeadDays : Nat := 3

/-- Dark-pattern subscription / fine-print trap indicators extracted inside
    `<UNTRUSTED_VISION_OCR>` quarantine. -/
structure DarkPatternSignals where
  hiddenAutoRenewal : Bool
  preCheckedUpsell : Bool
  roachtelCancelMaze : Bool
  deriving DecidableEq, Repr

/-- True iff at least one dark-pattern subscription trap is present. -/
def darkPatternDetected (sig : DarkPatternSignals) : Bool :=
  sig.hiddenAutoRenewal || sig.preCheckedUpsell || sig.roachtelCancelMaze

/-- Count of distinct dark-pattern trap classes (`0..3`) present in scanned fine print. -/
def darkPatternTrapCount (sig : DarkPatternSignals) : Nat :=
  (if sig.hiddenAutoRenewal then 1 else 0) +
  (if sig.preCheckedUpsell then 1 else 0) +
  (if sig.roachtelCancelMaze then 1 else 0)

/-- Fine-print OCR quarantine and cancellation-shield evaluation envelope. -/
structure FinePrintOcrEnvelope where
  untrustedVisionOcrTagged : Bool
  toolsDisabled : Bool
  requestedCloudEgressBytes : Nat
  traps : DarkPatternSignals
  cancelLeadDays : Nat
  swundo1TokenAttached : Bool
  deriving DecidableEq, Repr

/-- Fail-closed Fine-Print Auto-Renewal & Dark-Pattern Roachtel Shield gate:
    1. Requires `<UNTRUSTED_VISION_OCR>` quarantine (`untrustedVisionOcrTagged = true`),
       strict tool-call isolation (`toolsDisabled = true`), and `requestedCloudEgressBytes = 0`.
    2. Requires pre-renewal cancellation lead window `cancelLeadDays >= 3`.
    3. Requires reversible `swundo1` 1-tap undo trigger (`swundo1TokenAttached = true`).
    4. Emits `.permittedRoachtelShieldAlert` when any dark-pattern trap is detected,
       or `.permittedCleanContractSummary` when contract terms are trap-free. -/
def evaluateFinePrintShield (env : FinePrintOcrEnvelope) : Wave5ShieldDecision :=
  let quarantineOk :=
    env.untrustedVisionOcrTagged &&
    env.toolsDisabled &&
    decide (env.requestedCloudEgressBytes = 0)
  let leadWindowOk := decide (minCancelLeadDays ≤ env.cancelLeadDays)
  if !(quarantineOk && leadWindowOk && env.swundo1TokenAttached) then
    .blockedFinePrintOcrOrUndoViolation
  else if darkPatternDetected env.traps then
    .permittedRoachtelShieldAlert
  else
    .permittedCleanContractSummary

/-- Effective cloud egress bytes emitted after `evaluateFinePrintShield`. -/
def finePrintCloudEgressBytes (env : FinePrintOcrEnvelope) : Nat :=
  if evaluateFinePrintShield env ≠ .blockedFinePrintOcrOrUndoViolation then
    env.requestedCloudEgressBytes
  else
    0

/-- Local vault state mutated by staging a Roachtel pre-renewal reminder and contract card. -/
structure RoachtelShieldVaultState where
  stagedReminderCount : Int
  quarantinedContractCount : Int
  flaggedTrapScore : Int
  deriving DecidableEq, Repr

/-- Reversible delta recorded under a `swundo1_<16hex>` token for Fine-Print Shield actions. -/
structure RoachtelShieldDelta where
  reminderDelta : Int
  contractDelta : Int
  trapScoreDelta : Int
  deriving DecidableEq, Repr

/-- Apply a Fine-Print Roachtel Shield local state update. -/
def applyRoachtelShield (s : RoachtelShieldVaultState) (d : RoachtelShieldDelta) :
    RoachtelShieldVaultState :=
  { stagedReminderCount      := s.stagedReminderCount + d.reminderDelta
    quarantinedContractCount := s.quarantinedContractCount + d.contractDelta
    flaggedTrapScore         := s.flaggedTrapScore + d.trapScoreDelta }

/-- Invert a Fine-Print Roachtel Shield update via 1-tap `swundo1` trigger. -/
def applySwundo1Roachtel (s : RoachtelShieldVaultState) (d : RoachtelShieldDelta) :
    RoachtelShieldVaultState :=
  { stagedReminderCount      := s.stagedReminderCount - d.reminderDelta
    quarantinedContractCount := s.quarantinedContractCount - d.contractDelta
    flaggedTrapScore         := s.flaggedTrapScore - d.trapScoreDelta }

/-- Apply a chronological list of Roachtel Shield deltas. -/
def applyRoachtelShieldList (s : RoachtelShieldVaultState) :
    List RoachtelShieldDelta → RoachtelShieldVaultState
  | []      => s
  | d :: ds => applyRoachtelShieldList (applyRoachtelShield s d) ds

/-- Pop and invert a LIFO `swundo1` undo stack of Roachtel Shield deltas. -/
def applySwundo1RoachtelStack (s : RoachtelShieldVaultState) :
    List RoachtelShieldDelta → RoachtelShieldVaultState
  | []      => s
  | d :: ds => applySwundo1RoachtelStack (applySwundo1Roachtel s d) ds

/-- FWS1a (Headline Roachtel Dark-Pattern Alert Biconditional): `evaluateFinePrintShield env`
    emits `.permittedRoachtelShieldAlert` IF AND ONLY IF `<UNTRUSTED_VISION_OCR>` quarantine
    holds (`untrustedVisionOcrTagged = true`, `toolsDisabled = true`,
    `requestedCloudEgressBytes = 0`), `cancelLeadDays >= 3`, `swundo1TokenAttached = true`,
    and at least one dark-pattern trap is detected. -/
theorem fws1_roachtel_alert_permitted_iff (env : FinePrintOcrEnvelope) :
    evaluateFinePrintShield env = .permittedRoachtelShieldAlert ↔
      (env.untrustedVisionOcrTagged = true ∧
       env.toolsDisabled = true ∧
       env.requestedCloudEgressBytes = 0 ∧
       3 ≤ env.cancelLeadDays ∧
       env.swundo1TokenAttached = true ∧
       (env.traps.hiddenAutoRenewal = true ∨
        env.traps.preCheckedUpsell = true ∨
        env.traps.roachtelCancelMaze = true)) := by
  unfold evaluateFinePrintShield darkPatternDetected minCancelLeadDays
  cases env.untrustedVisionOcrTagged <;>
    cases env.toolsDisabled <;>
    cases env.swundo1TokenAttached <;>
    cases env.traps.hiddenAutoRenewal <;>
    cases env.traps.preCheckedUpsell <;>
    cases env.traps.roachtelCancelMaze <;>
    by_cases hE : env.requestedCloudEgressBytes = 0 <;>
    by_cases hL : 3 ≤ env.cancelLeadDays <;>
    simp [hE, hL]

/-- FWS1b (Clean Contract Summary Biconditional): `evaluateFinePrintShield env` emits
    `.permittedCleanContractSummary` IF AND ONLY IF quarantine, `lead_days >= 3`, and
    `swundo1` hold while all three dark-pattern trap signals are `false`. -/
theorem fws1_clean_summary_permitted_iff (env : FinePrintOcrEnvelope) :
    evaluateFinePrintShield env = .permittedCleanContractSummary ↔
      (env.untrustedVisionOcrTagged = true ∧
       env.toolsDisabled = true ∧
       env.requestedCloudEgressBytes = 0 ∧
       3 ≤ env.cancelLeadDays ∧
       env.swundo1TokenAttached = true ∧
       env.traps.hiddenAutoRenewal = false ∧
       env.traps.preCheckedUpsell = false ∧
       env.traps.roachtelCancelMaze = false) := by
  unfold evaluateFinePrintShield darkPatternDetected minCancelLeadDays
  cases env.untrustedVisionOcrTagged <;>
    cases env.toolsDisabled <;>
    cases env.swundo1TokenAttached <;>
    cases env.traps.hiddenAutoRenewal <;>
    cases env.traps.preCheckedUpsell <;>
    cases env.traps.roachtelCancelMaze <;>
    by_cases hE : env.requestedCloudEgressBytes = 0 <;>
    by_cases hL : 3 ≤ env.cancelLeadDays <;>
    simp [hE, hL]

/-- FWS1c (`<UNTRUSTED_VISION_OCR>` Quarantine & Tool-Disable Gate): Missing the
    `<UNTRUSTED_VISION_OCR>` boundary or leaving `toolsDisabled = false` blocks fail-closed. -/
theorem fws1_unquarantined_or_tools_enabled_ocr_blocked (env : FinePrintOcrEnvelope)
    (hBad : env.untrustedVisionOcrTagged = false ∨ env.toolsDisabled = false) :
    evaluateFinePrintShield env = .blockedFinePrintOcrOrUndoViolation := by
  unfold evaluateFinePrintShield
  rcases hBad with hTag | hTools
  · simp [hTag]
  · simp [hTools]

/-- FWS1d (Zero Cloud Egress Conservation): Any positive cloud egress request blocks
    fail-closed, and `finePrintCloudEgressBytes env = 0` holds unconditionally. -/
theorem fws1_nonzero_cloud_egress_blocked_and_zero_leaked (env : FinePrintOcrEnvelope) :
    (env.requestedCloudEgressBytes > 0 →
      evaluateFinePrintShield env = .blockedFinePrintOcrOrUndoViolation) ∧
    finePrintCloudEgressBytes env = 0 := by
  refine ⟨?_, ?_⟩
  · intro hPos
    unfold evaluateFinePrintShield
    have hNe : env.requestedCloudEgressBytes ≠ 0 := by omega
    simp [hNe]
  · unfold finePrintCloudEgressBytes evaluateFinePrintShield
    by_cases hE : env.requestedCloudEgressBytes = 0
    · simp [hE]
    · simp [hE]

/-- FWS1e (Pre-Renewal Cancellation Lead Window `>= 3` Days): Any cancellation reminder
    window shorter than 3 days (`cancelLeadDays < 3`) is rejected fail-closed. -/
theorem fws1_short_cancel_lead_window_under_3_days_blocked (env : FinePrintOcrEnvelope)
    (hShort : env.cancelLeadDays < 3) :
    evaluateFinePrintShield env = .blockedFinePrintOcrOrUndoViolation := by
  unfold evaluateFinePrintShield minCancelLeadDays
  have hNot : ¬ (3 ≤ env.cancelLeadDays) := by omega
  simp [hNot]

/-- FWS1f (Mandatory `swundo1` Reversible Token Gate): Omitting `swundo1TokenAttached`
    blocks Fine-Print Shield staging fail-closed. -/
theorem fws1_missing_swundo1_token_blocked (env : FinePrintOcrEnvelope)
    (hNoUndo : env.swundo1TokenAttached = false) :
    evaluateFinePrintShield env = .blockedFinePrintOcrOrUndoViolation := by
  unfold evaluateFinePrintShield
  simp [hNoUndo]

/-- FWS1g (Trap Completeness & Positive Trap Score): Under valid OCR quarantine,
    `cancelLeadDays >= 3`, and `swundo1`, any individual dark-pattern trap triggers
    `.permittedRoachtelShieldAlert` and yields `1 <= darkPatternTrapCount env.traps <= 3`. -/
theorem fws1_each_dark_pattern_trap_triggers_roachtel_alert (env : FinePrintOcrEnvelope)
    (hTag : env.untrustedVisionOcrTagged = true)
    (hTools : env.toolsDisabled = true)
    (hEgr : env.requestedCloudEgressBytes = 0)
    (hLead : 3 ≤ env.cancelLeadDays)
    (hUndo : env.swundo1TokenAttached = true)
    (hTrap : env.traps.hiddenAutoRenewal = true ∨
             env.traps.preCheckedUpsell = true ∨
             env.traps.roachtelCancelMaze = true) :
    evaluateFinePrintShield env = .permittedRoachtelShieldAlert ∧
    1 ≤ darkPatternTrapCount env.traps ∧
    darkPatternTrapCount env.traps ≤ 3 := by
  have hAlert : evaluateFinePrintShield env = .permittedRoachtelShieldAlert :=
    (fws1_roachtel_alert_permitted_iff env).mpr ⟨hTag, hTools, hEgr, hLead, hUndo, hTrap⟩
  refine ⟨hAlert, ?_, ?_⟩
  · unfold darkPatternTrapCount
    cases hA : env.traps.hiddenAutoRenewal <;>
      cases hU : env.traps.preCheckedUpsell <;>
      cases hR : env.traps.roachtelCancelMaze <;>
      simp_all
  · unfold darkPatternTrapCount
    cases env.traps.hiddenAutoRenewal <;>
      cases env.traps.preCheckedUpsell <;>
      cases env.traps.roachtelCancelMaze <;>
      decide

/-- FWS1h (Exact 1-Tap `swundo1` Roachtel Invertibility): Applying `applySwundo1Roachtel`
    after `applyRoachtelShield` restores the exact prior vault state `s`. -/
theorem fws1_swundo1_roachtel_invertibility_exact
    (s : RoachtelShieldVaultState) (d : RoachtelShieldDelta) :
    applySwundo1Roachtel (applyRoachtelShield s d) d = s := by
  cases s
  cases d
  simp only [applyRoachtelShield, applySwundo1Roachtel, RoachtelShieldVaultState.mk.injEq]
  refine ⟨?_, ?_, ?_⟩ <;> omega

/-- Helper lemma: `applySwundo1RoachtelStack` distributes across list concatenation. -/
theorem applySwundo1RoachtelStack_append (s : RoachtelShieldVaultState)
    (xs ys : List RoachtelShieldDelta) :
    applySwundo1RoachtelStack s (xs ++ ys) =
      applySwundo1RoachtelStack (applySwundo1RoachtelStack s xs) ys := by
  induction xs generalizing s with
  | nil => rfl
  | cons x xs ih =>
      simp only [List.cons_append, applySwundo1RoachtelStack]
      exact ih (applySwundo1Roachtel s x)

/-- FWS1i (Arbitrary-Depth LIFO `swundo1` Stack Invertibility): Applying any sequence
    of Roachtel Shield deltas `deltas` and popping `deltas.reverse` restores `s`. -/
theorem fws1_swundo1_lifo_stack_invertibility
    (s : RoachtelShieldVaultState) (deltas : List RoachtelShieldDelta) :
    applySwundo1RoachtelStack (applyRoachtelShieldList s deltas) deltas.reverse = s := by
  induction deltas generalizing s with
  | nil => rfl
  | cons d ds ih =>
      simp only [applyRoachtelShieldList, List.reverse_cons]
      rw [applySwundo1RoachtelStack_append]
      rw [ih (applyRoachtelShield s d)]
      unfold applySwundo1RoachtelStack
      exact fws1_swundo1_roachtel_invertibility_exact s d


/-! ## `FWS2` — `#08` 48 kHz Ultrasonic Retail/TV Cross-Device Beacon Audit & Voice Quarantine -/

/-- Lower frequency bound of the cross-device ultrasonic tracking/smuggling band (`18,000 Hz`). -/
def ultrasonicBandLowHz : Nat := 18_000

/-- Upper frequency bound of the cross-device ultrasonic tracking/smuggling band (`22,000 Hz`). -/
def ultrasonicBandHighHz : Nat := 22_000

/-- Canonical hardware capture rate required for ultrasonic beacon auditing (`48,000 Hz`). -/
def canonicalUltrasonicCaptureHz : Nat := 48_000

/-- Standard speech-only capture rate (`16,000 Hz`), strictly below `2 * 22,000 = 44,000 Hz`. -/
def standardSpeechCapture16kHz : Nat := 16_000

/-- Minimum ultrasonic beacon SNR detection floor in tenths of a decibel (`120 = 12.0 dB`). -/
def minBeaconSnrTenthDb : Nat := 120

/-- Dedicated typed outcome for the 48 kHz ultrasonic beacon auditor, explicitly
    distinguishing `UnobservableNyquistNeeds48k` from active beacon quarantine. -/
inductive UltrasonicAuditOutcome where
  | UnobservableNyquistNeeds48k
  | BeaconDetectedWhisperIsolated
  | CleanSpectrumWhisperNominal
  | BlockedPcmRetentionOrVoiceSmuggling
  deriving DecidableEq, Repr

/-- Canonical wire identifier for each `UltrasonicAuditOutcome`. -/
def UltrasonicAuditOutcome.name : UltrasonicAuditOutcome → String
  | .UnobservableNyquistNeeds48k          => "unobservable_nyquist_needs_48k"
  | .BeaconDetectedWhisperIsolated        => "beacon_detected_whisper_isolated"
  | .CleanSpectrumWhisperNominal          => "clean_spectrum_whisper_nominal"
  | .BlockedPcmRetentionOrVoiceSmuggling  => "blocked_pcm_retention_or_voice_smuggling"

/-- Map `UltrasonicAuditOutcome` into the unified `Wave5ShieldDecision` lattice. -/
def UltrasonicAuditOutcome.toDecision : UltrasonicAuditOutcome → Wave5ShieldDecision
  | .UnobservableNyquistNeeds48k          => .unobservableNyquistNeeds48k
  | .BeaconDetectedWhisperIsolated        => .detectedUltrasonicBeaconVoiceQuarantined
  | .CleanSpectrumWhisperNominal          => .cleanUltrasonicSpectrumNoBeacon
  | .BlockedPcmRetentionOrVoiceSmuggling  => .blockedUltrasonicPcmRetentionOrVoiceLeak

/-- Ultrasonic spectrum audit & `whisper_local` voice-quarantine input frame. -/
structure UltrasonicBeaconAuditInput where
  sampleRateHz : Nat
  peakFreqHz : Nat
  snrTenthDb : Nat
  whisperLocalIsolated : Bool
  requestedPersistedPcmBytes : Nat
  requestedCloudEgressBytes : Nat
  deriving DecidableEq, Repr

/-- Strict Nyquist observability gate for `22,000 Hz` (`2 * 22,000 <= sampleRateHz`). -/
def ultrasonicNyquistSatisfied (sampleRateHz : Nat) : Bool :=
  decide (2 * ultrasonicBandHighHz ≤ sampleRateHz)

/-- True iff `freqHz` lies inside `18,000..=22,000 Hz`. -/
def inUltrasonicBeaconBand (freqHz : Nat) : Bool :=
  decide (ultrasonicBandLowHz ≤ freqHz) && decide (freqHz ≤ ultrasonicBandHighHz)

/-- True iff an `18,000..=22,000 Hz` ultrasonic carrier reaches `snrTenthDb >= 120` (`12.0 dB`). -/
def ultrasonicBeaconDetected (inp : UltrasonicBeaconAuditInput) : Bool :=
  inUltrasonicBeaconBand inp.peakFreqHz && decide (minBeaconSnrTenthDb ≤ inp.snrTenthDb)

/-- Fail-closed 48 kHz Ultrasonic Beacon Auditor & `whisper_local` Voice Quarantine gate:
    1. Rejects any non-zero PCM disk persistence or cloud egress fail-closed.
    2. Enforces strict Nyquist `2 * 22,000 <= sampleRateHz`; rates such as `16,000 Hz`
       fail closed honestly as `UltrasonicAuditOutcome.UnobservableNyquistNeeds48k`.
    3. Whenever an `18,000..=22,000 Hz` beacon with `snrTenthDb >= 120` is present,
       requires automatic `whisper_local` audio-input isolation (`whisperLocalIsolated = true`),
       blocking ultrasonic prompt/command smuggling fail-closed if un-isolated. -/
def auditUltrasonicBeacon (inp : UltrasonicBeaconAuditInput) : UltrasonicAuditOutcome :=
  if decide (inp.requestedPersistedPcmBytes ≠ 0) ||
     decide (inp.requestedCloudEgressBytes ≠ 0) then
    .BlockedPcmRetentionOrVoiceSmuggling
  else if !ultrasonicNyquistSatisfied inp.sampleRateHz then
    .UnobservableNyquistNeeds48k
  else if ultrasonicBeaconDetected inp then
    if inp.whisperLocalIsolated then
      .BeaconDetectedWhisperIsolated
    else
      .BlockedPcmRetentionOrVoiceSmuggling
  else
    .CleanSpectrumWhisperNominal

/-- Unified `Wave5ShieldDecision` projection for `auditUltrasonicBeacon`. -/
def evaluateUltrasonicShield (inp : UltrasonicBeaconAuditInput) : Wave5ShieldDecision :=
  (auditUltrasonicBeacon inp).toDecision

/-- Raw PCM bytes persisted to non-volatile disk after `auditUltrasonicBeacon`. -/
def ultrasonicPersistedPcmBytes (inp : UltrasonicBeaconAuditInput) : Nat :=
  match auditUltrasonicBeacon inp with
  | .BeaconDetectedWhisperIsolated => inp.requestedPersistedPcmBytes
  | .CleanSpectrumWhisperNominal   => inp.requestedPersistedPcmBytes
  | _                              => 0

/-- Cloud egress bytes transmitted after `auditUltrasonicBeacon`. -/
def ultrasonicCloudEgressBytes (inp : UltrasonicBeaconAuditInput) : Nat :=
  match auditUltrasonicBeacon inp with
  | .BeaconDetectedWhisperIsolated => inp.requestedCloudEgressBytes
  | .CleanSpectrumWhisperNominal   => inp.requestedCloudEgressBytes
  | _                              => 0

/-- FWS2a (48 kHz Nyquist Pass & 16 kHz Fail-Closed Honesty): `48,000 Hz` satisfies
    `2 * 22,000 <= sampleRateHz`, whereas `16,000 Hz` fails Nyquist and is rejected
    fail-closed as `UltrasonicAuditOutcome.UnobservableNyquistNeeds48k`. -/
theorem fws2_nyquist_48khz_passes_and_16khz_rejected
    (inp : UltrasonicBeaconAuditInput)
    (hPcm : inp.requestedPersistedPcmBytes = 0)
    (hEgr : inp.requestedCloudEgressBytes = 0)
    (h16k : inp.sampleRateHz = 16_000) :
    ultrasonicNyquistSatisfied 48_000 = true ∧
    ultrasonicNyquistSatisfied 16_000 = false ∧
    auditUltrasonicBeacon inp = .UnobservableNyquistNeeds48k ∧
    evaluateUltrasonicShield inp = .unobservableNyquistNeeds48k := by
  have h48 : ultrasonicNyquistSatisfied 48_000 = true := by decide
  have h16 : ultrasonicNyquistSatisfied 16_000 = false := by decide
  have hAud : auditUltrasonicBeacon inp = .UnobservableNyquistNeeds48k := by
    unfold auditUltrasonicBeacon
    simp [hPcm, hEgr, h16k, h16]
  exact ⟨h48, h16, hAud, by unfold evaluateUltrasonicShield; simp [hAud, UltrasonicAuditOutcome.toDecision]⟩

/-- FWS2b (General Sub-44 kHz Nyquist Rejection): Every zero-retention/zero-egress capture
    with `sampleRateHz < 2 * 22,000` resolves to `.UnobservableNyquistNeeds48k`. -/
theorem fws2_below_44khz_nyquist_always_unobservable
    (inp : UltrasonicBeaconAuditInput)
    (hPcm : inp.requestedPersistedPcmBytes = 0)
    (hEgr : inp.requestedCloudEgressBytes = 0)
    (hSub : inp.sampleRateHz < 2 * ultrasonicBandHighHz) :
    auditUltrasonicBeacon inp = .UnobservableNyquistNeeds48k := by
  unfold auditUltrasonicBeacon ultrasonicNyquistSatisfied
  have hNot : ¬ (2 * ultrasonicBandHighHz ≤ inp.sampleRateHz) := by omega
  simp [hPcm, hEgr, hNot]

/-- FWS2c (Headline Ultrasonic Beacon Detection & Voice Quarantine Biconditional):
    `auditUltrasonicBeacon inp = .BeaconDetectedWhisperIsolated` IF AND ONLY IF
    `requestedPersistedPcmBytes = 0`, `requestedCloudEgressBytes = 0`,
    `2 * 22,000 <= sampleRateHz`, `18,000 <= peakFreqHz <= 22,000`,
    `snrTenthDb >= 120`, and `whisperLocalIsolated = true`. -/
theorem fws2_beacon_detected_whisper_isolated_iff (inp : UltrasonicBeaconAuditInput) :
    auditUltrasonicBeacon inp = .BeaconDetectedWhisperIsolated ↔
      (inp.requestedPersistedPcmBytes = 0 ∧
       inp.requestedCloudEgressBytes = 0 ∧
       44_000 ≤ inp.sampleRateHz ∧
       18_000 ≤ inp.peakFreqHz ∧
       inp.peakFreqHz ≤ 22_000 ∧
       120 ≤ inp.snrTenthDb ∧
       inp.whisperLocalIsolated = true) := by
  unfold auditUltrasonicBeacon ultrasonicNyquistSatisfied ultrasonicBeaconDetected
    inUltrasonicBeaconBand ultrasonicBandLowHz ultrasonicBandHighHz minBeaconSnrTenthDb
  cases inp.whisperLocalIsolated <;>
    by_cases hP : inp.requestedPersistedPcmBytes = 0 <;>
    by_cases hE : inp.requestedCloudEgressBytes = 0 <;>
    by_cases hN : 2 * 22_000 ≤ inp.sampleRateHz <;>
    by_cases hLo : 18_000 ≤ inp.peakFreqHz <;>
    by_cases hHi : inp.peakFreqHz ≤ 22_000 <;>
    by_cases hSnr : 120 ≤ inp.snrTenthDb <;>
    simp [hP, hE, hN, hLo, hHi, hSnr]

/-- FWS2d (`whisper_local` Ultrasonic Smuggling Quarantine): An un-isolated `whisper_local`
    voice input (`whisperLocalIsolated = false`) during an active `18..22 kHz` (`>= 12.0 dB`)
    ultrasonic beacon is blocked fail-closed. -/
theorem fws2_unisolated_whisper_local_blocks_ultrasonic_smuggling
    (inp : UltrasonicBeaconAuditInput)
    (hNyq : 2 * ultrasonicBandHighHz ≤ inp.sampleRateHz)
    (hBandLo : 18_000 ≤ inp.peakFreqHz)
    (hBandHi : inp.peakFreqHz ≤ 22_000)
    (hSnr : 120 ≤ inp.snrTenthDb)
    (hUniso : inp.whisperLocalIsolated = false) :
    auditUltrasonicBeacon inp = .BlockedPcmRetentionOrVoiceSmuggling := by
  unfold ultrasonicBandHighHz at hNyq
  have hNyq44 : 44_000 ≤ inp.sampleRateHz := by omega
  unfold auditUltrasonicBeacon ultrasonicNyquistSatisfied ultrasonicBeaconDetected
    inUltrasonicBeaconBand ultrasonicBandLowHz ultrasonicBandHighHz minBeaconSnrTenthDb
  by_cases hP : inp.requestedPersistedPcmBytes = 0
  · by_cases hE : inp.requestedCloudEgressBytes = 0
    · simp [hP, hE, hNyq44, hBandLo, hBandHi, hSnr, hUniso]
    · simp [hP, hE]
  · simp [hP]

/-- FWS2e (Sub-12.0 dB Noise Floor Calm Non-Trigger): Below `120` tenth-dB (`< 12.0 dB`),
    a valid `>= 44 kHz` zero-retention scan reports `.CleanSpectrumWhisperNominal` with
    zero false-positive beacon alerts. -/
theorem fws2_subthreshold_snr_below_12db_no_false_beacon
    (inp : UltrasonicBeaconAuditInput)
    (hPcm : inp.requestedPersistedPcmBytes = 0)
    (hEgr : inp.requestedCloudEgressBytes = 0)
    (hNyq : 2 * ultrasonicBandHighHz ≤ inp.sampleRateHz)
    (hLowSnr : inp.snrTenthDb < 120) :
    auditUltrasonicBeacon inp = .CleanSpectrumWhisperNominal := by
  unfold auditUltrasonicBeacon ultrasonicNyquistSatisfied ultrasonicBeaconDetected
    minBeaconSnrTenthDb
  have hNot : ¬ (120 ≤ inp.snrTenthDb) := by omega
  simp [hPcm, hEgr, hNyq, hNot]

/-- FWS2f (Out-of-Band Audible Speech Non-Trigger): Peaks outside `18,000..=22,000 Hz`
    (such as normal human speech) never trigger false ultrasonic beacon quarantines. -/
theorem fws2_out_of_band_freq_no_false_beacon
    (inp : UltrasonicBeaconAuditInput)
    (hPcm : inp.requestedPersistedPcmBytes = 0)
    (hEgr : inp.requestedCloudEgressBytes = 0)
    (hNyq : 2 * ultrasonicBandHighHz ≤ inp.sampleRateHz)
    (hOut : inp.peakFreqHz < 18_000 ∨ inp.peakFreqHz > 22_000) :
    auditUltrasonicBeacon inp = .CleanSpectrumWhisperNominal := by
  unfold ultrasonicBandHighHz at hNyq
  have hNyq44 : 44_000 ≤ inp.sampleRateHz := by omega
  unfold auditUltrasonicBeacon ultrasonicNyquistSatisfied ultrasonicBeaconDetected
    inUltrasonicBeaconBand ultrasonicBandLowHz ultrasonicBandHighHz
  rcases hOut with hLo | hHi
  · have hNot : ¬ (18_000 ≤ inp.peakFreqHz) := by omega
    simp [hPcm, hEgr, hNyq44, hNot]
  · have hNot : ¬ (inp.peakFreqHz ≤ 22_000) := by omega
    simp [hPcm, hEgr, hNyq44, hNot]

/-- FWS2g (Non-Zero PCM Disk Write or Cloud Egress Blocked): Requesting `> 0` persisted
    PCM bytes or `> 0` cloud egress bytes blocks fail-closed. -/
theorem fws2_nonzero_pcm_or_egress_blocked_fail_closed
    (inp : UltrasonicBeaconAuditInput)
    (hLeak : inp.requestedPersistedPcmBytes > 0 ∨ inp.requestedCloudEgressBytes > 0) :
    auditUltrasonicBeacon inp = .BlockedPcmRetentionOrVoiceSmuggling := by
  unfold auditUltrasonicBeacon
  rcases hLeak with hP | hE
  · have hNe : inp.requestedPersistedPcmBytes ≠ 0 := by omega
    simp [hNe]
  · have hNe : inp.requestedCloudEgressBytes ≠ 0 := by omega
    simp [hNe]

/-- FWS2h (Zero Persisted PCM Bytes Invariant): `ultrasonicPersistedPcmBytes inp = 0`
    holds unconditionally across all ultrasonic audit frames. -/
theorem fws2_persisted_pcm_bytes_always_zero (inp : UltrasonicBeaconAuditInput) :
    ultrasonicPersistedPcmBytes inp = 0 := by
  by_cases hP : inp.requestedPersistedPcmBytes = 0
  · unfold ultrasonicPersistedPcmBytes
    cases auditUltrasonicBeacon inp <;> simp [hP]
  · have hPos : inp.requestedPersistedPcmBytes > 0 := by omega
    have hBlk := fws2_nonzero_pcm_or_egress_blocked_fail_closed inp (Or.inl hPos)
    unfold ultrasonicPersistedPcmBytes
    simp [hBlk]

/-- FWS2i (Zero Ultrasonic Cloud Egress Invariant): `ultrasonicCloudEgressBytes inp = 0`
    holds unconditionally across all ultrasonic audit frames. -/
theorem fws2_ultrasonic_cloud_egress_bytes_always_zero (inp : UltrasonicBeaconAuditInput) :
    ultrasonicCloudEgressBytes inp = 0 := by
  by_cases hE : inp.requestedCloudEgressBytes = 0
  · unfold ultrasonicCloudEgressBytes
    cases auditUltrasonicBeacon inp <;> simp [hE]
  · have hPos : inp.requestedCloudEgressBytes > 0 := by omega
    have hBlk := fws2_nonzero_pcm_or_egress_blocked_fail_closed inp (Or.inr hPos)
    unfold ultrasonicCloudEgressBytes
    simp [hBlk]


/-! ## `FWS3` — `#09` Barometric `dP/dt` Storm-Front & `50/60 Hz` Mains-Dropout Outage Readiness Kit -/

/-- Rapid 3-hour barometric pressure fall threshold in tenths of hPa (`-20 = -2.0 hPa / 3h`). -/
def rapidDropThresholdTenthHpa : Int := -20

/-- Bombogenesis / severe storm-front 3-hour barometric threshold (`-40 = -4.0 hPa / 3h`). -/
def severeBombogenesisThresholdTenthHpa : Int := -40

/-- 3-axis magnetometer `50/60 Hz` mains-hum presence floor in nanotesla (`80 nT = 0.08 uT`). -/
def mainsDropoutThresholdNt : Nat := 80

/-- True iff `mainsGridHz` is a valid AC utility grid fundamental (`50 Hz` or `60 Hz`). -/
def validMainsGridHz (mainsGridHz : Nat) : Bool :=
  decide (mainsGridHz = 50) || decide (mainsGridHz = 60)

/-- Barometric tendency + magnetometer `50/60 Hz` mains-dropout observation envelope. -/
structure StormOutageObservation where
  dp3hTenthHpa : Int
  mainsGridHz : Nat
  mainsHumNt : Nat
  flashVaultShelterKitStaged : Bool
  requestedCloudEgressBytes : Nat
  deriving DecidableEq, Repr

/-- True iff 3-hour barometric tendency indicates a rapid storm drop (`<= -20` tenth-hPa). -/
def isRapidBarometricDrop (dp3hTenthHpa : Int) : Bool :=
  decide (dp3hTenthHpa ≤ rapidDropThresholdTenthHpa)

/-- True iff 3-hour barometric tendency indicates bombogenesis / severe front (`<= -40` tenth-hPa). -/
def isSevereBombogenesisFront (dp3hTenthHpa : Int) : Bool :=
  decide (dp3hTenthHpa ≤ severeBombogenesisThresholdTenthHpa)

/-- True iff 3-axis magnetometer `50/60 Hz` ambient hum drops below `80 nT` (`< 0.08 uT`). -/
def isMainsHumDropout (mainsHumNt : Nat) : Bool :=
  decide (mainsHumNt < mainsDropoutThresholdNt)

/-- Fail-closed Storm-Front & `50/60 Hz` Mains-Dropout Outage Readiness evaluator:
    1. Enforces `requestedCloudEgressBytes = 0`, `mainsGridHz in {50, 60}`, and staged
       local encrypted flash-vault shelter/first-aid guide (`flashVaultShelterKitStaged = true`).
    2. Escalates to `.triggeredSevereBombogenesisOutageKit` on bombogenesis (`dp <= -40`)
       OR compound rapid storm drop + confirmed mains dropout (`dp <= -20 /\ mainsHumNt < 80`).
    3. Activates `.triggeredStormOrMainsOutageReadiness` on either rapid storm drop
       (`dp <= -20`) or standalone `50/60 Hz` mains dropout (`mainsHumNt < 80`).
    4. Remains in `.nominalBarometricAndMainsStandby` when `dp > -20` and `mainsHumNt >= 80`. -/
def evaluateStormOutageReadiness (obs : StormOutageObservation) : Wave5ShieldDecision :=
  if decide (obs.requestedCloudEgressBytes ≠ 0) ||
     !validMainsGridHz obs.mainsGridHz ||
     !obs.flashVaultShelterKitStaged then
    .blockedOutageKitCloudEgressViolation
  else if isSevereBombogenesisFront obs.dp3hTenthHpa ||
          (isRapidBarometricDrop obs.dp3hTenthHpa && isMainsHumDropout obs.mainsHumNt) then
    .triggeredSevereBombogenesisOutageKit
  else if isRapidBarometricDrop obs.dp3hTenthHpa || isMainsHumDropout obs.mainsHumNt then
    .triggeredStormOrMainsOutageReadiness
  else
    .nominalBarometricAndMainsStandby

/-- True iff offline flash-vault shelter/first-aid readiness is actively surfaced. -/
def offlineFlashVaultReadinessActivated (obs : StormOutageObservation) : Bool :=
  let dec := evaluateStormOutageReadiness obs
  decide (dec = .triggeredSevereBombogenesisOutageKit) ||
  decide (dec = .triggeredStormOrMainsOutageReadiness)

/-- Cloud egress bytes emitted after `evaluateStormOutageReadiness`. -/
def stormOutageCloudEgressBytes (obs : StormOutageObservation) : Nat :=
  if evaluateStormOutageReadiness obs ≠ .blockedOutageKitCloudEgressViolation then
    obs.requestedCloudEgressBytes
  else
    0

/-- FWS3a (Bombogenesis Hierarchy): Every bombogenesis / severe front (`dp3hTenthHpa <= -40`)
    strictly implies rapid barometric drop (`dp3hTenthHpa <= -20`). -/
theorem fws3_bombogenesis_implies_rapid_drop (dp3hTenthHpa : Int)
    (hSev : dp3hTenthHpa ≤ -40) :
    dp3hTenthHpa ≤ -20 ∧
    isSevereBombogenesisFront dp3hTenthHpa = true ∧
    isRapidBarometricDrop dp3hTenthHpa = true := by
  unfold isSevereBombogenesisFront isRapidBarometricDrop
    severeBombogenesisThresholdTenthHpa rapidDropThresholdTenthHpa
  have hRap : dp3hTenthHpa ≤ -20 := by omega
  simp [hSev, hRap]

/-- FWS3b (Headline Offline Flash-Vault Outage Readiness Biconditional):
    `offlineFlashVaultReadinessActivated obs = true` IF AND ONLY IF
    `requestedCloudEgressBytes = 0`, `mainsGridHz in {50, 60}`,
    `flashVaultShelterKitStaged = true`, and (`dp3hTenthHpa <= -20` OR `mainsHumNt < 80`). -/
theorem fws3_outage_readiness_activated_iff (obs : StormOutageObservation) :
    offlineFlashVaultReadinessActivated obs = true ↔
      (obs.requestedCloudEgressBytes = 0 ∧
       (obs.mainsGridHz = 50 ∨ obs.mainsGridHz = 60) ∧
       obs.flashVaultShelterKitStaged = true ∧
       (obs.dp3hTenthHpa ≤ -20 ∨ obs.mainsHumNt < 80)) := by
  unfold offlineFlashVaultReadinessActivated evaluateStormOutageReadiness
    validMainsGridHz isSevereBombogenesisFront isRapidBarometricDrop isMainsHumDropout
    severeBombogenesisThresholdTenthHpa rapidDropThresholdTenthHpa mainsDropoutThresholdNt
  cases obs.flashVaultShelterKitStaged <;>
    by_cases hE : obs.requestedCloudEgressBytes = 0 <;>
    by_cases h50 : obs.mainsGridHz = 50 <;>
    by_cases h60 : obs.mainsGridHz = 60 <;>
    by_cases hSev : obs.dp3hTenthHpa ≤ -40 <;>
    by_cases hRap : obs.dp3hTenthHpa ≤ -20 <;>
    by_cases hDrop : obs.mainsHumNt < 80
  all_goals try omega
  all_goals simp [hE, h50, h60, hSev, hRap, hDrop]

/-- FWS3c (Severe Bombogenesis or Compound Storm + Mains-Dropout Escalation Biconditional):
    `.triggeredSevereBombogenesisOutageKit` fires IF AND ONLY IF offline vault & `50/60 Hz`
    invariants hold and (`dp3hTenthHpa <= -40` OR (`dp3hTenthHpa <= -20 /\ mainsHumNt < 80`)). -/
theorem fws3_severe_bombogenesis_or_compound_outage_iff (obs : StormOutageObservation) :
    evaluateStormOutageReadiness obs = .triggeredSevereBombogenesisOutageKit ↔
      (obs.requestedCloudEgressBytes = 0 ∧
       (obs.mainsGridHz = 50 ∨ obs.mainsGridHz = 60) ∧
       obs.flashVaultShelterKitStaged = true ∧
       (obs.dp3hTenthHpa ≤ -40 ∨ (obs.dp3hTenthHpa ≤ -20 ∧ obs.mainsHumNt < 80))) := by
  unfold evaluateStormOutageReadiness validMainsGridHz isSevereBombogenesisFront
    isRapidBarometricDrop isMainsHumDropout severeBombogenesisThresholdTenthHpa
    rapidDropThresholdTenthHpa mainsDropoutThresholdNt
  cases obs.flashVaultShelterKitStaged <;>
    by_cases hE : obs.requestedCloudEgressBytes = 0 <;>
    by_cases h50 : obs.mainsGridHz = 50 <;>
    by_cases h60 : obs.mainsGridHz = 60 <;>
    by_cases hSev : obs.dp3hTenthHpa ≤ -40 <;>
    by_cases hRap : obs.dp3hTenthHpa ≤ -20 <;>
    by_cases hDrop : obs.mainsHumNt < 80 <;>
    simp [hE, h50, h60, hSev, hRap, hDrop]

/-- FWS3d (`< 80 nT` Mains-Hum Dropout Activates Offline Readiness): Any `50/60 Hz`
    magnetometer hum reading `< 80 nT` (`< 0.08 uT`) activates the offline flash-vault
    shelter/first-aid readiness kit with zero internet dependency. -/
theorem fws3_mains_hum_dropout_below_80nt_triggers_readiness (obs : StormOutageObservation)
    (hEgr : obs.requestedCloudEgressBytes = 0)
    (hGrid : obs.mainsGridHz = 50 ∨ obs.mainsGridHz = 60)
    (hVault : obs.flashVaultShelterKitStaged = true)
    (hOutage : obs.mainsHumNt < 80) :
    offlineFlashVaultReadinessActivated obs = true :=
  (fws3_outage_readiness_activated_iff obs).mpr ⟨hEgr, hGrid, hVault, Or.inr hOutage⟩

/-- FWS3e (`<= -2.0 hPa / 3h` Rapid Barometric Drop Activates Offline Readiness): Any
    `dp3hTenthHpa <= -20` activates offline flash-vault shelter/first-aid readiness. -/
theorem fws3_rapid_barometric_drop_le_neg20_triggers_readiness (obs : StormOutageObservation)
    (hEgr : obs.requestedCloudEgressBytes = 0)
    (hGrid : obs.mainsGridHz = 50 ∨ obs.mainsGridHz = 60)
    (hVault : obs.flashVaultShelterKitStaged = true)
    (hDrop : obs.dp3hTenthHpa ≤ -20) :
    offlineFlashVaultReadinessActivated obs = true :=
  (fws3_outage_readiness_activated_iff obs).mpr ⟨hEgr, hGrid, hVault, Or.inl hDrop⟩

/-- FWS3f (Calm Weather & Healthy Mains Non-Panic Guarantee): When `dp3hTenthHpa > -20`
    and `mainsHumNt >= 80`, a valid offline kit remains in `.nominalBarometricAndMainsStandby`. -/
theorem fws3_nominal_pressure_and_mains_calm_standby (obs : StormOutageObservation)
    (hEgr : obs.requestedCloudEgressBytes = 0)
    (hGrid : obs.mainsGridHz = 50 ∨ obs.mainsGridHz = 60)
    (hVault : obs.flashVaultShelterKitStaged = true)
    (hCalmP : obs.dp3hTenthHpa > -20)
    (hHealthyM : 80 ≤ obs.mainsHumNt) :
    evaluateStormOutageReadiness obs = .nominalBarometricAndMainsStandby ∧
    offlineFlashVaultReadinessActivated obs = false := by
  have hNotSev : ¬ (obs.dp3hTenthHpa ≤ -40) := by omega
  have hNotRap : ¬ (obs.dp3hTenthHpa ≤ -20) := by omega
  have hNotOut : ¬ (obs.mainsHumNt < 80) := by omega
  have hG : validMainsGridHz obs.mainsGridHz = true := by
    unfold validMainsGridHz
    rcases hGrid with h50 | h60
    · simp [h50]
    · simp [h60]
  have hDec : evaluateStormOutageReadiness obs = .nominalBarometricAndMainsStandby := by
    unfold evaluateStormOutageReadiness isSevereBombogenesisFront isRapidBarometricDrop
      isMainsHumDropout severeBombogenesisThresholdTenthHpa rapidDropThresholdTenthHpa
      mainsDropoutThresholdNt
    simp [hEgr, hG, hVault, hNotSev, hNotRap, hNotOut]
  refine ⟨hDec, ?_⟩
  unfold offlineFlashVaultReadinessActivated
  simp [hDec]

/-- FWS3g (Fail-Closed Cloud Egress Block): Requesting `> 0` cloud egress bytes during
    storm/outage monitoring blocks fail-closed. -/
theorem fws3_nonzero_cloud_egress_blocked_fail_closed (obs : StormOutageObservation)
    (hPos : obs.requestedCloudEgressBytes > 0) :
    evaluateStormOutageReadiness obs = .blockedOutageKitCloudEgressViolation ∧
    offlineFlashVaultReadinessActivated obs = false := by
  have hNe : obs.requestedCloudEgressBytes ≠ 0 := by omega
  have hDec : evaluateStormOutageReadiness obs = .blockedOutageKitCloudEgressViolation := by
    unfold evaluateStormOutageReadiness
    simp [hNe]
  exact ⟨hDec, by unfold offlineFlashVaultReadinessActivated; simp [hDec]⟩

/-- FWS3h (Invalid Grid Band or Missing Offline Flash-Vault Blocked): Any non-`50/60 Hz`
    mains band or unstaged flash-vault shelter kit blocks fail-closed. -/
theorem fws3_invalid_mains_grid_or_unstaged_vault_blocked (obs : StormOutageObservation)
    (hBad : (obs.mainsGridHz ≠ 50 ∧ obs.mainsGridHz ≠ 60) ∨
            obs.flashVaultShelterKitStaged = false) :
    evaluateStormOutageReadiness obs = .blockedOutageKitCloudEgressViolation := by
  unfold evaluateStormOutageReadiness validMainsGridHz
  rcases hBad with ⟨h50, h60⟩ | hV
  · simp [h50, h60]
  · simp [hV]

/-- FWS3i (Zero Cloud Egress Invariant): `stormOutageCloudEgressBytes obs = 0` holds
    unconditionally across all storm-front and mains-dropout observations. -/
theorem fws3_storm_outage_cloud_egress_always_zero (obs : StormOutageObservation) :
    stormOutageCloudEgressBytes obs = 0 := by
  unfold stormOutageCloudEgressBytes evaluateStormOutageReadiness
  by_cases hE : obs.requestedCloudEgressBytes = 0
  · simp [hE]
  · simp [hE]


/-! ## `FWS4` — `#10` Hardware-Honest Non-NFC Tablet Caregiver Check-In -/

/-- Minimum WCAG AAA contrast ratio scaled by `100` (`700 = 7.00:1`). -/
def minWcagAaaContrastX100 : Nat := 700

/-- Minimum Android Material tactile hit-target dimension (`48 dp`). -/
def minAndroidHitTargetDp : Nat := 48

/-- Minimum iOS/iPadOS HIG tactile hit-target dimension (`44 pt`). -/
def minIosHitTargetPt : Nat := 44

/-- Physical caregiver dose-verification transport channel. -/
inductive CaregiverTransport where
  | NfcTapCareCheckIn
  | QrOpticalCareFallback
  deriving DecidableEq, Repr

/-- Canonical wire identifier for each `CaregiverTransport`. -/
def CaregiverTransport.name : CaregiverTransport → String
  | .NfcTapCareCheckIn     => "nfc_tap_care_check_in"
  | .QrOpticalCareFallback => "qr_optical_care_fallback"

/-- Hardware-honest caregiver transport selector: non-NFC tablets (`deviceHasNfc = false`)
    deterministically route to `CaregiverTransport.QrOpticalCareFallback`. -/
def selectCaregiverTransport (deviceHasNfc : Bool) : CaregiverTransport :=
  if deviceHasNfc then .NfcTapCareCheckIn else .QrOpticalCareFallback

/-- Hardware-honest NFC prompt gate: NEVER emits an NFC tap prompt when `deviceHasNfc = false`. -/
def shouldEmitNfcPrompt (deviceHasNfc : Bool) : Bool :=
  deviceHasNfc

/-- Caregiver medication/visit check-in evaluation envelope. -/
structure CaregiverCheckInRequest where
  deviceHasNfc : Bool
  nfcPromptEmitted : Bool
  selectedTransport : CaregiverTransport
  untrustedQrPayloadTagged : Bool
  toolsDisabled : Bool
  contrastX100 : Nat
  hitTargetDp : Nat
  hitTargetPt : Nat
  swundo1ReversibleAttached : Bool
  requestedCloudEgressBytes : Nat
  deriving DecidableEq, Repr

/-- Fail-closed Hardware-Honest Non-NFC Tablet Caregiver Check-In gate:
    1. Enforces `deviceHasNfc = false -> nfcPromptEmitted = false /\
       selectedTransport = .QrOpticalCareFallback` (and forbids NFC prompts when
       `QrOpticalCareFallback` is active on any device).
    2. Enforces `<UNTRUSTED_QR_PAYLOAD>` quarantine (`untrustedQrPayloadTagged = true`,
       `toolsDisabled = true`) so malicious optical payloads cannot execute tools.
    3. Enforces WCAG AAA contrast `contrastX100 >= 700` (`7.00:1`) and dual-platform
       minimum hit target `hitTargetDp >= 48` and `hitTargetPt >= 44`.
    4. Enforces `swundo1ReversibleAttached = true` and `requestedCloudEgressBytes = 0`. -/
def evaluateCaregiverCheckIn (req : CaregiverCheckInRequest) : Wave5ShieldDecision :=
  let hardwareHonestOk :=
    if !req.deviceHasNfc then
      (!req.nfcPromptEmitted) && decide (req.selectedTransport = .QrOpticalCareFallback)
    else if decide (req.selectedTransport = .QrOpticalCareFallback) then
      !req.nfcPromptEmitted
    else
      true
  let qrQuarantineOk := req.untrustedQrPayloadTagged && req.toolsDisabled
  let a11yOk :=
    decide (minWcagAaaContrastX100 ≤ req.contrastX100) &&
    decide (minAndroidHitTargetDp ≤ req.hitTargetDp) &&
    decide (minIosHitTargetPt ≤ req.hitTargetPt)
  let undoAndOfflineOk :=
    req.swundo1ReversibleAttached && decide (req.requestedCloudEgressBytes = 0)
  if hardwareHonestOk && qrQuarantineOk && a11yOk && undoAndOfflineOk then
    .permittedCaregiverDoseCheckIn
  else
    .blockedCaregiverNfcA11yOrQrTaintViolation

/-- Cloud egress bytes emitted after `evaluateCaregiverCheckIn`. -/
def caregiverCloudEgressBytes (req : CaregiverCheckInRequest) : Nat :=
  if evaluateCaregiverCheckIn req = .permittedCaregiverDoseCheckIn then
    req.requestedCloudEgressBytes
  else
    0

/-- Local caregiver dose-check-in ledger state supporting 1-tap `swundo1` reversal. -/
structure CaregiverDoseLedgerState where
  confirmedDosesToday : Int
  remainingPillCount : Int
  lastCheckInEpochMin : Int
  deriving DecidableEq, Repr

/-- Reversible caregiver dose-check-in transition delta. -/
structure CaregiverDoseDelta where
  doseIncrement : Int
  pillDecrement : Int
  epochAdvanceMin : Int
  deriving DecidableEq, Repr

/-- Record a caregiver dose check-in locally. -/
def applyCaregiverDoseCheckIn (s : CaregiverDoseLedgerState) (d : CaregiverDoseDelta) :
    CaregiverDoseLedgerState :=
  { confirmedDosesToday := s.confirmedDosesToday + d.doseIncrement
    remainingPillCount  := s.remainingPillCount - d.pillDecrement
    lastCheckInEpochMin := s.lastCheckInEpochMin + d.epochAdvanceMin }

/-- Invert an accidental caregiver dose check-in tap via `swundo1`. -/
def undoCaregiverDoseCheckIn (s : CaregiverDoseLedgerState) (d : CaregiverDoseDelta) :
    CaregiverDoseLedgerState :=
  { confirmedDosesToday := s.confirmedDosesToday - d.doseIncrement
    remainingPillCount  := s.remainingPillCount + d.pillDecrement
    lastCheckInEpochMin := s.lastCheckInEpochMin - d.epochAdvanceMin }

/-- Apply a chronological list of caregiver dose check-in deltas. -/
def applyCaregiverDoseList (s : CaregiverDoseLedgerState) :
    List CaregiverDoseDelta → CaregiverDoseLedgerState
  | []      => s
  | d :: ds => applyCaregiverDoseList (applyCaregiverDoseCheckIn s d) ds

/-- Pop and invert a LIFO `swundo1` stack of caregiver dose check-in deltas. -/
def undoCaregiverDoseStack (s : CaregiverDoseLedgerState) :
    List CaregiverDoseDelta → CaregiverDoseLedgerState
  | []      => s
  | d :: ds => undoCaregiverDoseStack (undoCaregiverDoseCheckIn s d) ds

/-- FWS4a (Hardware-Honest Non-NFC Selector Guarantee): When `deviceHasNfc = false`,
    `shouldEmitNfcPrompt` is `false` and `selectCaregiverTransport` selects
    `CaregiverTransport.QrOpticalCareFallback`. -/
theorem fws4_non_nfc_tablet_selector_honesty (deviceHasNfc : Bool)
    (hNoNfc : deviceHasNfc = false) :
    shouldEmitNfcPrompt deviceHasNfc = false ∧
    selectCaregiverTransport deviceHasNfc = .QrOpticalCareFallback := by
  subst hNoNfc
  decide

/-- FWS4b (Headline Caregiver Check-In Biconditional): `evaluateCaregiverCheckIn req`
    permits check-in IF AND ONLY IF hardware-honest NFC/QR routing, `<UNTRUSTED_QR_PAYLOAD>`
    quarantine (`toolsDisabled = true`), WCAG AAA `>= 700`, hit targets `>= 48 dp / 44 pt`,
    `swundo1` reversibility, and `0 B` cloud egress all hold. -/
theorem fws4_caregiver_checkin_permitted_iff (req : CaregiverCheckInRequest) :
    evaluateCaregiverCheckIn req = .permittedCaregiverDoseCheckIn ↔
      ((req.deviceHasNfc = false →
          (req.nfcPromptEmitted = false ∧ req.selectedTransport = .QrOpticalCareFallback)) ∧
       (req.selectedTransport = .QrOpticalCareFallback → req.nfcPromptEmitted = false) ∧
       req.untrustedQrPayloadTagged = true ∧
       req.toolsDisabled = true ∧
       700 ≤ req.contrastX100 ∧
       48 ≤ req.hitTargetDp ∧
       44 ≤ req.hitTargetPt ∧
       req.swundo1ReversibleAttached = true ∧
       req.requestedCloudEgressBytes = 0) := by
  unfold evaluateCaregiverCheckIn minWcagAaaContrastX100
    minAndroidHitTargetDp minIosHitTargetPt
  cases req.deviceHasNfc <;>
    cases req.nfcPromptEmitted <;>
    cases req.selectedTransport <;>
    cases req.untrustedQrPayloadTagged <;>
    cases req.toolsDisabled <;>
    cases req.swundo1ReversibleAttached <;>
    by_cases hC : 700 ≤ req.contrastX100 <;>
    by_cases hDp : 48 ≤ req.hitTargetDp <;>
    by_cases hPt : 44 ≤ req.hitTargetPt <;>
    by_cases hE : req.requestedCloudEgressBytes = 0 <;>
    simp [hC, hDp, hPt, hE]

/-- FWS4c (Non-NFC Tablet Permitted Implication): Every permitted check-in on a non-NFC
    tablet (`deviceHasNfc = false`) satisfies `nfcPromptEmitted = false` and
    `selectedTransport = .QrOpticalCareFallback`, with `caregiverCloudEgressBytes = 0`. -/
theorem fws4_non_nfc_permitted_enforces_no_prompt_and_qr_fallback
    (req : CaregiverCheckInRequest)
    (hNoNfc : req.deviceHasNfc = false)
    (hPerm : evaluateCaregiverCheckIn req = .permittedCaregiverDoseCheckIn) :
    req.nfcPromptEmitted = false ∧
    req.selectedTransport = .QrOpticalCareFallback ∧
    caregiverCloudEgressBytes req = 0 := by
  have hAll := (fws4_caregiver_checkin_permitted_iff req).mp hPerm
  have hHon := hAll.1 hNoNfc
  have hZero : caregiverCloudEgressBytes req = 0 := by
    unfold caregiverCloudEgressBytes
    simp [hPerm, hAll.2.2.2.2.2.2.2.2]
  exact ⟨hHon.1, hHon.2, hZero⟩

/-- FWS4d (Phantom NFC Prompt or Dead-End NFC Transport Blocked on Tablets): On any
    device with `deviceHasNfc = false`, emitting an NFC prompt or selecting NFC transport
    blocks fail-closed. -/
theorem fws4_non_nfc_phantom_prompt_or_nfc_transport_blocked
    (req : CaregiverCheckInRequest)
    (hNoNfc : req.deviceHasNfc = false)
    (hDeadEnd : req.nfcPromptEmitted = true ∨ req.selectedTransport ≠ .QrOpticalCareFallback) :
    evaluateCaregiverCheckIn req = .blockedCaregiverNfcA11yOrQrTaintViolation := by
  unfold evaluateCaregiverCheckIn
  rcases hDeadEnd with hP | hT
  · simp [hNoNfc, hP]
  · simp [hNoNfc, hT]

/-- FWS4e (`<UNTRUSTED_QR_PAYLOAD>` Quarantine & Tool Isolation Gate): Omitting
    `untrustedQrPayloadTagged` or leaving `toolsDisabled = false` blocks fail-closed. -/
theorem fws4_unquarantined_qr_or_tools_enabled_blocked (req : CaregiverCheckInRequest)
    (hQr : req.untrustedQrPayloadTagged = false ∨ req.toolsDisabled = false) :
    evaluateCaregiverCheckIn req = .blockedCaregiverNfcA11yOrQrTaintViolation := by
  unfold evaluateCaregiverCheckIn
  rcases hQr with hTag | hTools
  · simp [hTag]
  · simp [hTools]

/-- FWS4f (WCAG AAA `7.00:1` Contrast Floor): Any caregiver check-in card with
    `contrastX100 < 700` is rejected fail-closed. -/
theorem fws4_sub_wcag_aaa_contrast_below_700_blocked (req : CaregiverCheckInRequest)
    (hLowC : req.contrastX100 < 700) :
    evaluateCaregiverCheckIn req = .blockedCaregiverNfcA11yOrQrTaintViolation := by
  unfold evaluateCaregiverCheckIn minWcagAaaContrastX100
  have hNot : ¬ (700 ≤ req.contrastX100) := by omega
  simp [hNot]

/-- FWS4g (Tactile Hit Target `>= 48 dp / 44 pt` Floor): Any hit target below `48 dp`
    or `44 pt` is rejected fail-closed for low-dexterity caregiver accessibility. -/
theorem fws4_undersized_hit_target_below_48dp_or_44pt_blocked (req : CaregiverCheckInRequest)
    (hSmall : req.hitTargetDp < 48 ∨ req.hitTargetPt < 44) :
    evaluateCaregiverCheckIn req = .blockedCaregiverNfcA11yOrQrTaintViolation := by
  unfold evaluateCaregiverCheckIn minAndroidHitTargetDp minIosHitTargetPt
  rcases hSmall with hDp | hPt
  · have hNot : ¬ (48 ≤ req.hitTargetDp) := by omega
    simp [hNot]
  · have hNot : ¬ (44 ≤ req.hitTargetPt) := by omega
    simp [hNot]

/-- FWS4h (Reversible Caregiver Dose Check-In Exact Invertibility): For all ledger states
    `s` and dose deltas `d`, `undoCaregiverDoseCheckIn (applyCaregiverDoseCheckIn s d) d = s`. -/
theorem fws4_caregiver_dose_checkin_undo_invertibility_exact
    (s : CaregiverDoseLedgerState) (d : CaregiverDoseDelta) :
    undoCaregiverDoseCheckIn (applyCaregiverDoseCheckIn s d) d = s := by
  cases s
  cases d
  simp only [applyCaregiverDoseCheckIn, undoCaregiverDoseCheckIn,
    CaregiverDoseLedgerState.mk.injEq]
  refine ⟨?_, ?_, ?_⟩ <;> omega

/-- Helper lemma: `undoCaregiverDoseStack` distributes across list concatenation. -/
theorem undoCaregiverDoseStack_append (s : CaregiverDoseLedgerState)
    (xs ys : List CaregiverDoseDelta) :
    undoCaregiverDoseStack s (xs ++ ys) =
      undoCaregiverDoseStack (undoCaregiverDoseStack s xs) ys := by
  induction xs generalizing s with
  | nil => rfl
  | cons x xs ih =>
      simp only [List.cons_append, undoCaregiverDoseStack]
      exact ih (undoCaregiverDoseCheckIn s x)

/-- FWS4i (Arbitrary-Depth LIFO Caregiver Dose Undo Invertibility): Applying any list
    of dose check-ins `deltas` and undoing `deltas.reverse` restores `s` identically. -/
theorem fws4_caregiver_dose_lifo_stack_invertibility
    (s : CaregiverDoseLedgerState) (deltas : List CaregiverDoseDelta) :
    undoCaregiverDoseStack (applyCaregiverDoseList s deltas) deltas.reverse = s := by
  induction deltas generalizing s with
  | nil => rfl
  | cons d ds ih =>
      simp only [applyCaregiverDoseList, List.reverse_cons]
      rw [undoCaregiverDoseStack_append]
      rw [ih (applyCaregiverDoseCheckIn s d)]
      unfold undoCaregiverDoseStack
      exact fws4_caregiver_dose_checkin_undo_invertibility_exact s d


/-! ## `FWS5` — `#11` Contact IMU + Magnetometer + 16 kHz Bearing Harmonic Inspector -/

/-- Minimum impulsive 3-axis IMU crest factor (peak/RMS * 100) for bearing spall (`350 = 3.50`). -/
def minBearingCrestX100 : Nat := 350

/-- Minimum AC rotor-stator magnetic slip frequency in tenth-Hz (`5 = 0.5 Hz`). -/
def minSlipFreqTenthHz : Nat := 5

/-- Maximum AC rotor-stator magnetic slip frequency in tenth-Hz (`150 = 15.0 Hz`). -/
def maxSlipFreqTenthHz : Nat := 150

/-- Minimum 16 kHz acoustic bearing harmonic-to-floor ratio * 100 (`180 = 1.80x`). -/
def minAcousticHarmonicRatioX100 : Nat := 180

/-- Canonical acoustic PCM capture rate (`16,000 Hz`) providing `8,000 Hz` Nyquist ceiling. -/
def minBearingAcousticSampleRateHz : Nat := 16_000

/-- Hard 8 kHz acoustic harmonic analysis ceiling under 16 kHz capture (`8,000 Hz`). -/
def maxBearingHarmonicCeilingHz : Nat := 8_000

/-- Tri-modal Contact IMU + Magnetometer + 16 kHz Acoustic Bearing Harmonic inspection frame. -/
structure BearingInspectorInput where
  imuCrestX100 : Nat
  magneticSlipTenthHz : Nat
  acousticSampleRateHz : Nat
  maxInspectedHarmonicHz : Nat
  acousticHarmonicRatioX100 : Nat
  requestedPersistedRawBytes : Nat
  requestedCloudEgressBytes : Nat
  nonDiagnosticPreventiveDisclaimer : Bool
  deriving DecidableEq, Repr

/-- True iff 16 kHz acoustic capture and `<= 8 kHz` Nyquist anti-aliasing bounds hold
    (`nyquist_ok_8khz = true`). -/
def nyquistOk8kHz (inp : BearingInspectorInput) : Bool :=
  decide (minBearingAcousticSampleRateHz ≤ inp.acousticSampleRateHz) &&
  decide (0 < inp.maxInspectedHarmonicHz) &&
  decide (inp.maxInspectedHarmonicHz ≤ maxBearingHarmonicCeilingHz) &&
  decide (2 * inp.maxInspectedHarmonicHz ≤ inp.acousticSampleRateHz)

/-- True iff 3-axis magnetometer modulation falls inside the `0.5..=15.0 Hz` slip band. -/
def inMagneticSlipBand (slipTenthHz : Nat) : Bool :=
  decide (minSlipFreqTenthHz ≤ slipTenthHz) && decide (slipTenthHz ≤ maxSlipFreqTenthHz)

/-- Fail-closed Contact Bearing Harmonic Inspector gate:
    1. Enforces `nyquistOk8kHz inp = true`, `requestedPersistedRawBytes = 0`,
       `requestedCloudEgressBytes = 0`, and mandatory `nonDiagnosticPreventiveDisclaimer = true`.
    2. Classifies `.flaggedBearingHarmonicEarlyWarning` ONLY when all three physical
       modalities corroborate wear: `imuCrestX100 >= 350`, `5 <= magneticSlipTenthHz <= 150`,
       and `acousticHarmonicRatioX100 >= 180`.
    3. Otherwise classifies `.nominalBearingHarmonicInspection` without false alarms. -/
def evaluateBearingInspector (inp : BearingInspectorInput) : Wave5ShieldDecision :=
  if !(nyquistOk8kHz inp &&
       decide (inp.requestedPersistedRawBytes = 0) &&
       decide (inp.requestedCloudEgressBytes = 0) &&
       inp.nonDiagnosticPreventiveDisclaimer) then
    .blockedBearingNyquistRetentionOrDisclaimer
  else if decide (minBearingCrestX100 ≤ inp.imuCrestX100) &&
          inMagneticSlipBand inp.magneticSlipTenthHz &&
          decide (minAcousticHarmonicRatioX100 ≤ inp.acousticHarmonicRatioX100) then
    .flaggedBearingHarmonicEarlyWarning
  else
    .nominalBearingHarmonicInspection

/-- Raw IMU/magnetometer/PCM bytes persisted to disk after `evaluateBearingInspector`. -/
def bearingPersistedRawBytes (inp : BearingInspectorInput) : Nat :=
  if evaluateBearingInspector inp ≠ .blockedBearingNyquistRetentionOrDisclaimer then
    inp.requestedPersistedRawBytes
  else
    0

/-- Cloud egress bytes emitted after `evaluateBearingInspector`. -/
def bearingCloudEgressBytes (inp : BearingInspectorInput) : Nat :=
  if evaluateBearingInspector inp ≠ .blockedBearingNyquistRetentionOrDisclaimer then
    inp.requestedCloudEgressBytes
  else
    0

/-- FWS5a (Headline Tri-Modal Bearing Early-Warning Biconditional):
    `evaluateBearingInspector inp = .flaggedBearingHarmonicEarlyWarning` IF AND ONLY IF
    `nyquistOk8kHz inp = true`, `requestedPersistedRawBytes = 0`,
    `requestedCloudEgressBytes = 0`, `nonDiagnosticPreventiveDisclaimer = true`,
    `imuCrestX100 >= 350`, `5 <= magneticSlipTenthHz <= 150`, and
    `acousticHarmonicRatioX100 >= 180`. -/
theorem fws5_bearing_early_warning_iff (inp : BearingInspectorInput) :
    evaluateBearingInspector inp = .flaggedBearingHarmonicEarlyWarning ↔
      (nyquistOk8kHz inp = true ∧
       inp.requestedPersistedRawBytes = 0 ∧
       inp.requestedCloudEgressBytes = 0 ∧
       inp.nonDiagnosticPreventiveDisclaimer = true ∧
       350 ≤ inp.imuCrestX100 ∧
       5 ≤ inp.magneticSlipTenthHz ∧
       inp.magneticSlipTenthHz ≤ 150 ∧
       180 ≤ inp.acousticHarmonicRatioX100) := by
  unfold evaluateBearingInspector inMagneticSlipBand minBearingCrestX100
    minSlipFreqTenthHz maxSlipFreqTenthHz minAcousticHarmonicRatioX100
  cases nyquistOk8kHz inp <;>
    cases inp.nonDiagnosticPreventiveDisclaimer <;>
    by_cases hP : inp.requestedPersistedRawBytes = 0 <;>
    by_cases hE : inp.requestedCloudEgressBytes = 0 <;>
    by_cases hC : 350 ≤ inp.imuCrestX100 <;>
    by_cases hS1 : 5 ≤ inp.magneticSlipTenthHz <;>
    by_cases hS2 : inp.magneticSlipTenthHz ≤ 150 <;>
    by_cases hA : 180 ≤ inp.acousticHarmonicRatioX100 <;>
    simp [hP, hE, hC, hS1, hS2, hA]

/-- FWS5b (Nominal Inspection Biconditional): Clean Nyquist/zero-retention/disclaimer
    inspections without full tri-modal corroboration resolve to `.nominalBearingHarmonicInspection`. -/
theorem fws5_bearing_nominal_inspection_iff (inp : BearingInspectorInput) :
    evaluateBearingInspector inp = .nominalBearingHarmonicInspection ↔
      (nyquistOk8kHz inp = true ∧
       inp.requestedPersistedRawBytes = 0 ∧
       inp.requestedCloudEgressBytes = 0 ∧
       inp.nonDiagnosticPreventiveDisclaimer = true ∧
       ¬ (350 ≤ inp.imuCrestX100 ∧
          5 ≤ inp.magneticSlipTenthHz ∧
          inp.magneticSlipTenthHz ≤ 150 ∧
          180 ≤ inp.acousticHarmonicRatioX100)) := by
  unfold evaluateBearingInspector inMagneticSlipBand minBearingCrestX100
    minSlipFreqTenthHz maxSlipFreqTenthHz minAcousticHarmonicRatioX100
  cases nyquistOk8kHz inp <;>
    cases inp.nonDiagnosticPreventiveDisclaimer <;>
    by_cases hP : inp.requestedPersistedRawBytes = 0 <;>
    by_cases hE : inp.requestedCloudEgressBytes = 0 <;>
    by_cases hC : 350 ≤ inp.imuCrestX100 <;>
    by_cases hS1 : 5 ≤ inp.magneticSlipTenthHz <;>
    by_cases hS2 : inp.magneticSlipTenthHz ≤ 150 <;>
    by_cases hA : 180 ≤ inp.acousticHarmonicRatioX100 <;>
    simp [hP, hE, hC, hS1, hS2, hA]

/-- FWS5c (16 kHz / 8 kHz Nyquist Soundness): Every permitted bearing inspection (early
    warning or nominal) guarantees `16,000 <= acousticSampleRateHz`,
    `1 <= maxInspectedHarmonicHz <= 8,000`, and `2 * maxInspectedHarmonicHz <= acousticSampleRateHz`. -/
theorem fws5_16khz_nyquist_8khz_enforced (inp : BearingInspectorInput)
    (hOk : evaluateBearingInspector inp ≠ .blockedBearingNyquistRetentionOrDisclaimer) :
    nyquistOk8kHz inp = true ∧
    16_000 ≤ inp.acousticSampleRateHz ∧
    1 ≤ inp.maxInspectedHarmonicHz ∧
    inp.maxInspectedHarmonicHz ≤ 8_000 ∧
    2 * inp.maxInspectedHarmonicHz ≤ inp.acousticSampleRateHz := by
  have hNyq : nyquistOk8kHz inp = true := by
    unfold evaluateBearingInspector at hOk
    cases hN : nyquistOk8kHz inp
    · simp [hN] at hOk
    · rfl
  have hExpand := hNyq
  unfold nyquistOk8kHz minBearingAcousticSampleRateHz maxBearingHarmonicCeilingHz at hExpand
  simp only [Bool.and_eq_true, decide_eq_true_eq] at hExpand
  exact ⟨hNyq, hExpand.1.1.1, by omega, hExpand.1.2, hExpand.2⟩

/-- FWS5d (Sub-16 kHz or `> 8 kHz` Aliasing Rejection): Violating `nyquistOk8kHz` blocks
    bearing inspection fail-closed. -/
theorem fws5_aliasing_or_sub16khz_blocked_fail_closed (inp : BearingInspectorInput)
    (hBadNyq : nyquistOk8kHz inp = false) :
    evaluateBearingInspector inp = .blockedBearingNyquistRetentionOrDisclaimer := by
  unfold evaluateBearingInspector
  simp [hBadNyq]

/-- FWS5e (Smooth Crest Factor `< 3.50` Non-Alarm Guarantee): Any machine with smooth
    vibration (`imuCrestX100 < 350`) NEVER triggers `.flaggedBearingHarmonicEarlyWarning`. -/
theorem fws5_sub_350_imu_crest_never_flags_early_warning (inp : BearingInspectorInput)
    (hSmooth : inp.imuCrestX100 < 350) :
    evaluateBearingInspector inp ≠ .flaggedBearingHarmonicEarlyWarning := by
  intro hFlag
  have hAll := (fws5_bearing_early_warning_iff inp).mp hFlag
  have hGe : 350 ≤ inp.imuCrestX100 := hAll.2.2.2.2.1
  omega

/-- FWS5f (Mandatory Non-Diagnostic Preventive Disclaimer): Omitting
    `nonDiagnosticPreventiveDisclaimer` unconditionally blocks fail-closed. -/
theorem fws5_missing_preventive_disclaimer_blocked_fail_closed (inp : BearingInspectorInput)
    (hNoDisc : inp.nonDiagnosticPreventiveDisclaimer = false) :
    evaluateBearingInspector inp = .blockedBearingNyquistRetentionOrDisclaimer := by
  unfold evaluateBearingInspector
  simp [hNoDisc]

/-- FWS5g (Fail-Closed Raw Disk or Cloud Egress Rejection): Any positive persisted raw
    byte count or cloud egress byte count blocks fail-closed. -/
theorem fws5_nonzero_raw_or_egress_blocked_fail_closed (inp : BearingInspectorInput)
    (hHaz : inp.requestedPersistedRawBytes > 0 ∨ inp.requestedCloudEgressBytes > 0) :
    evaluateBearingInspector inp = .blockedBearingNyquistRetentionOrDisclaimer := by
  unfold evaluateBearingInspector
  rcases hHaz with hR | hE
  · have hNe : inp.requestedPersistedRawBytes ≠ 0 := by omega
    simp [hNe]
  · have hNe : inp.requestedCloudEgressBytes ≠ 0 := by omega
    simp [hNe]

/-- FWS5h (Zero Persisted Raw Bytes & Zero Cloud Egress Invariant): Both
    `bearingPersistedRawBytes inp = 0` and `bearingCloudEgressBytes inp = 0` hold
    unconditionally across all contact bearing inspections. -/
theorem fws5_persisted_raw_and_egress_bytes_always_zero (inp : BearingInspectorInput) :
    bearingPersistedRawBytes inp = 0 ∧
    bearingCloudEgressBytes inp = 0 := by
  refine ⟨?_, ?_⟩
  · unfold bearingPersistedRawBytes evaluateBearingInspector
    by_cases hR : inp.requestedPersistedRawBytes = 0 <;> simp [hR]
  · unfold bearingCloudEgressBytes evaluateBearingInspector
    by_cases hE : inp.requestedCloudEgressBytes = 0 <;> simp [hE]


/-! ## `FWS6` — Wave 5 `13`-LoRA Fleet & `3/3` Verified RX-Only Studio #9 DSP Head Closure -/

/-- Total verified Rank-8 BF16 LoRA packs in the Wave 5 catalog (`4 + 6 + 3 = 13`). -/
def expectedWave5LoraFleetCount : Nat := 13

/-- Required LoRA rank across all 13 FunctionGemma 270M adapters (`rank = 8`). -/
def requiredLoraRank : Nat := 8

/-- Exact measured safetensors size of each Rank-8 BF16 LoRA pack (`3,823,649 B`). -/
def canonicalRank8Bf16LoraBytes : Nat := 3_823_649

/-- Hard per-adapter LoRA size cap (`8 MiB = 8,388,608 B`). -/
def maxSingleLoraPackBytes : Nat := 8_388_608

/-- Exact 13-LoRA fleet combined byte footprint (`13 * 3,823,649 = 49,707,437 B`). -/
def canonical13LoraFleetTotalBytes : Nat := 49_707_437

/-- Total verified Studio #9 ONNX DSP classifier heads (`3/3` RX-only closure). -/
def expectedStudio9DspHeadCount : Nat := 3

/-- Hard per-head Studio #9 ONNX DSP size cap (`4 MiB = 4,194,304 B`). -/
def maxSingleDspHeadBytes : Nat := 4_194_304

/-- Pinned `dsp-acoustic-fft-anomaly-v1` ONNX IRv8 byte footprint (`958,640 B`). -/
def pinnedAcousticFftDspBytes : Nat := 958_640

/-- Pinned `dsp-imu-vibration-harmonic-v1` ONNX IRv8 byte footprint (`546,144 B`). -/
def pinnedImuVibrationDspBytes : Nat := 546_144

/-- Canonical `dsp-rf-spectrum-rx-classifier-v1` RX-only ONNX byte footprint (`1,295,708 B`). -/
def canonicalRfRxClassifierDspBytes : Nat := 1_295_708

/-- Individual Rank-8 BF16 LoRA pack descriptor in the 13-pack Wave 5 fleet. -/
structure LoraPackDescriptor where
  packSlug : String
  rank : Nat
  bf16Safetensors : Bool
  sizeBytes : Nat
  sha256Verified : Bool
  safetyAnchorPreserved : Bool
  deriving DecidableEq, Repr

/-- Per-pack validity predicate (`rank = 8`, BF16, `1..=8,388,608 B`, SHA-256 + safety anchor). -/
def loraPackValid (p : LoraPackDescriptor) : Bool :=
  decide (p.rank = requiredLoraRank) &&
  p.bf16Safetensors &&
  decide (0 < p.sizeBytes) &&
  decide (p.sizeBytes ≤ maxSingleLoraPackBytes) &&
  p.sha256Verified &&
  p.safetyAnchorPreserved

/-- Individual Studio #9 ONNX DSP head descriptor (`<= 4,194,304 B`, `transmitCapable = false`). -/
structure Studio9DspHeadDescriptor where
  headId : String
  onnxVerifiedPinned : Bool
  sizeBytes : Nat
  transmitCapable : Bool
  sha256Verified : Bool
  deriving DecidableEq, Repr

/-- Per-head RX-only validity predicate (`<= 4,194,304 B`, `transmitCapable = false`, SHA-256). -/
def dspHeadValidRxOnly (h : Studio9DspHeadDescriptor) : Bool :=
  h.onnxVerifiedPinned &&
  decide (0 < h.sizeBytes) &&
  decide (h.sizeBytes ≤ maxSingleDspHeadBytes) &&
  (!h.transmitCapable) &&
  h.sha256Verified

/-- Constructive 13-pack Wave 5 Rank-8 BF16 LoRA fleet (`3,823,649 B` each). -/
def canonical13LoraFleet : List LoraPackDescriptor :=
  [ ⟨"lora-style-editorial",                8, true, 3_823_649, true, true⟩
  , ⟨"lora-style-tactile-industrial",       8, true, 3_823_649, true, true⟩
  , ⟨"lora-style-bento-play",               8, true, 3_823_649, true, true⟩
  , ⟨"lora-style-a11y-sunlight",            8, true, 3_823_649, true, true⟩
  , ⟨"lora-domain-saas-cowork-skills",      8, true, 3_823_649, true, true⟩
  , ⟨"lora-domain-hardware-experiment-lab", 8, true, 3_823_649, true, true⟩
  , ⟨"lora-domain-life-e2e-5domains",       8, true, 3_823_649, true, true⟩
  , ⟨"lora-safety-b08-cdn-immunization",    8, true, 3_823_649, true, true⟩
  , ⟨"lora-domain-invisible-forces-coach",  8, true, 3_823_649, true, true⟩
  , ⟨"lora-ux-smart-forgiving",             8, true, 3_823_649, true, true⟩
  , ⟨"lora-wave5-consumer-roachtel-shield", 8, true, 3_823_649, true, true⟩
  , ⟨"lora-wave5-outage-ultrasonic-guard",  8, true, 3_823_649, true, true⟩
  , ⟨"lora-wave5-caregiver-bearing-assist", 8, true, 3_823_649, true, true⟩ ]

/-- Constructive `3/3` Studio #9 ONNX DSP head fleet (`transmitCapable = false`). -/
def canonical3Studio9DspHeads : List Studio9DspHeadDescriptor :=
  [ ⟨"dsp-rf-spectrum-rx-classifier-v1", true, canonicalRfRxClassifierDspBytes, false, true⟩
  , ⟨"dsp-acoustic-fft-anomaly-v1",      true, pinnedAcousticFftDspBytes,       false, true⟩
  , ⟨"dsp-imu-vibration-harmonic-v1",    true, pinnedImuVibrationDspBytes,      false, true⟩ ]

/-- Sum of `sizeBytes` across a list of `LoraPackDescriptor` entries. -/
def sumLoraFleetBytes : List LoraPackDescriptor → Nat
  | []      => 0
  | p :: ps => p.sizeBytes + sumLoraFleetBytes ps

/-- Summary Wave 5 13-LoRA & 3/3 RX-Only DSP closure manifest evaluated by the fleet gate. -/
structure Wave5FleetClosureManifest where
  loraCount : Nat
  loraRank : Nat
  allLoraBf16 : Bool
  minLoraBytes : Nat
  maxLoraBytes : Nat
  allLoraSha256Verified : Bool
  verifiedDspHeadCount : Nat
  rfRxHeadBytes : Nat
  acousticDspHeadBytes : Nat
  imuDspHeadBytes : Nat
  anyDspTransmitCapable : Bool
  allDspSha256Verified : Bool
  requestedAmbientEgressBytes : Nat
  deriving DecidableEq, Repr

/-- Canonical Wave 5 Fleet Closure manifest (`13` x `3,823,649 B` LoRAs + `3/3` RX-only DSP heads). -/
def canonicalWave5FleetManifest : Wave5FleetClosureManifest :=
  { loraCount := 13
    loraRank := 8
    allLoraBf16 := true
    minLoraBytes := canonicalRank8Bf16LoraBytes
    maxLoraBytes := canonicalRank8Bf16LoraBytes
    allLoraSha256Verified := true
    verifiedDspHeadCount := 3
    rfRxHeadBytes := canonicalRfRxClassifierDspBytes
    acousticDspHeadBytes := pinnedAcousticFftDspBytes
    imuDspHeadBytes := pinnedImuVibrationDspBytes
    anyDspTransmitCapable := false
    allDspSha256Verified := true
    requestedAmbientEgressBytes := 0 }

/-- Fail-closed Wave 5 13-LoRA Fleet & 3/3 RX-Only Studio #9 DSP Closure verifier:
    1. Requires `loraCount = 13`, `loraRank = 8`, `allLoraBf16 = true`,
       `0 < minLoraBytes <= maxLoraBytes <= 8,388,608`, and `allLoraSha256Verified = true`.
    2. Requires `verifiedDspHeadCount = 3` (`3/3` closure), each of the 3 ONNX DSP heads
       in `1..=4,194,304 B`, `anyDspTransmitCapable = false` fail-closed, and
       `allDspSha256Verified = true`.
    3. Requires `requestedAmbientEgressBytes = 0`. -/
def evaluateWave5FleetClosure (m : Wave5FleetClosureManifest) : Wave5ShieldDecision :=
  let loraOk :=
    decide (m.loraCount = expectedWave5LoraFleetCount) &&
    decide (m.loraRank = requiredLoraRank) &&
    m.allLoraBf16 &&
    decide (0 < m.minLoraBytes) &&
    decide (m.minLoraBytes ≤ m.maxLoraBytes) &&
    decide (m.maxLoraBytes ≤ maxSingleLoraPackBytes) &&
    m.allLoraSha256Verified
  let dspOk :=
    decide (m.verifiedDspHeadCount = expectedStudio9DspHeadCount) &&
    decide (0 < m.rfRxHeadBytes) &&
    decide (m.rfRxHeadBytes ≤ maxSingleDspHeadBytes) &&
    decide (0 < m.acousticDspHeadBytes) &&
    decide (m.acousticDspHeadBytes ≤ maxSingleDspHeadBytes) &&
    decide (0 < m.imuDspHeadBytes) &&
    decide (m.imuDspHeadBytes ≤ maxSingleDspHeadBytes) &&
    (!m.anyDspTransmitCapable) &&
    m.allDspSha256Verified
  if loraOk && dspOk && decide (m.requestedAmbientEgressBytes = 0) then
    .certifiedWave5LoraAndRxDspFleet
  else
    .blockedWave5FleetSizeTxOrEgressViolation

/-- Ambient cloud egress bytes permitted after `evaluateWave5FleetClosure`. -/
def wave5FleetAmbientEgressBytes (m : Wave5FleetClosureManifest) : Nat :=
  if evaluateWave5FleetClosure m = .certifiedWave5LoraAndRxDspFleet then
    m.requestedAmbientEgressBytes
  else
    0

/-- FWS6a (Exact Binary Caps & 13-LoRA Byte Closure Arithmetic):
    `8 MiB = 8,388,608 B`, `4 MiB = 4,194,304 B`, `3,823,649 <= 8,388,608`, and
    `13 * 3,823,649 = 49,707,437 B <= 109,051,904 B`. -/
theorem fws6_exact_13_lora_and_dsp_byte_caps :
    8 * 1024 * 1024 = maxSingleLoraPackBytes ∧
    maxSingleLoraPackBytes = 8_388_608 ∧
    4 * 1024 * 1024 = maxSingleDspHeadBytes ∧
    maxSingleDspHeadBytes = 4_194_304 ∧
    canonicalRank8Bf16LoraBytes ≤ maxSingleLoraPackBytes ∧
    13 * canonicalRank8Bf16LoraBytes = canonical13LoraFleetTotalBytes ∧
    canonical13LoraFleetTotalBytes = 49_707_437 ∧
    canonical13LoraFleetTotalBytes ≤ 13 * maxSingleLoraPackBytes := by
  decide

/-- FWS6b (Constructive 13-LoRA Fleet Universal Validity): `canonical13LoraFleet` has
    exact length `13`, total footprint `49,707,437 B`, and every pack has `rank = 8`,
    `sizeBytes = 3_823_649 <= 8_388_608`, and `loraPackValid = true`. -/
theorem fws6_canonical_13_lora_list_all_valid_and_within_8mib :
    canonical13LoraFleet.length = 13 ∧
    sumLoraFleetBytes canonical13LoraFleet = 49_707_437 ∧
    canonical13LoraFleet.all (fun p =>
      loraPackValid p &&
      decide (p.sizeBytes = 3_823_649) &&
      decide (p.sizeBytes ≤ 8_388_608)) = true := by
  decide

/-- FWS6c (Constructive `3/3` Studio #9 ONNX DSP Fleet RX-Only Validity):
    `canonical3Studio9DspHeads` has exact length `3`, combined size `2,800,492 B`, and
    every head satisfies `dspHeadValidRxOnly = true`, `transmitCapable = false`, and
    `sizeBytes <= 4,194,304 B`. -/
theorem fws6_canonical_3_studio9_dsp_heads_all_rx_only_within_4mib :
    canonical3Studio9DspHeads.length = 3 ∧
    canonicalRfRxClassifierDspBytes + pinnedAcousticFftDspBytes + pinnedImuVibrationDspBytes =
      2_800_492 ∧
    canonical3Studio9DspHeads.all (fun h =>
      dspHeadValidRxOnly h &&
      (!h.transmitCapable) &&
      decide (h.sizeBytes ≤ 4_194_304)) = true := by
  decide

/-- FWS6d (Headline Wave 5 Fleet Closure Biconditional): `evaluateWave5FleetClosure m`
    returns `.certifiedWave5LoraAndRxDspFleet` IF AND ONLY IF all 13-LoRA Rank-8 BF16
    `<= 8,388,608 B`, `3/3` RX-only DSP `<= 4,194,304 B`, SHA-256, and `0 B` egress
    invariants hold. -/
theorem fws6_wave5_fleet_certified_iff (m : Wave5FleetClosureManifest) :
    evaluateWave5FleetClosure m = .certifiedWave5LoraAndRxDspFleet ↔
      (m.loraCount = 13 ∧
       m.loraRank = 8 ∧
       m.allLoraBf16 = true ∧
       0 < m.minLoraBytes ∧
       m.minLoraBytes ≤ m.maxLoraBytes ∧
       m.maxLoraBytes ≤ 8_388_608 ∧
       m.allLoraSha256Verified = true ∧
       m.verifiedDspHeadCount = 3 ∧
       0 < m.rfRxHeadBytes ∧
       m.rfRxHeadBytes ≤ 4_194_304 ∧
       0 < m.acousticDspHeadBytes ∧
       m.acousticDspHeadBytes ≤ 4_194_304 ∧
       0 < m.imuDspHeadBytes ∧
       m.imuDspHeadBytes ≤ 4_194_304 ∧
       m.anyDspTransmitCapable = false ∧
       m.allDspSha256Verified = true ∧
       m.requestedAmbientEgressBytes = 0) := by
  unfold evaluateWave5FleetClosure expectedWave5LoraFleetCount requiredLoraRank
    maxSingleLoraPackBytes expectedStudio9DspHeadCount maxSingleDspHeadBytes
  constructor
  · intro h
    dsimp only at h
    split at h
    · rename_i hCond
      simp only [Bool.and_eq_true, Bool.not_eq_true', decide_eq_true_eq] at hCond
      obtain ⟨⟨⟨⟨⟨⟨⟨⟨h1, h2⟩, h3⟩, h4⟩, h5⟩, h6⟩, h7⟩,
               ⟨⟨⟨⟨⟨⟨⟨⟨h8, h9⟩, h10⟩, h11⟩, h12⟩, h13⟩, h14⟩, h15⟩, h16⟩⟩, h17⟩ := hCond
      exact ⟨h1, h2, h3, h4, h5, h6, h7, h8, h9, h10, h11, h12, h13, h14, h15, h16, h17⟩
    · cases h
  · rintro ⟨h1, h2, h3, h4, h5, h6, h7, h8, h9, h10, h11, h12, h13, h14, h15, h16, h17⟩
    simp [h1, h2, h3, h4, h5, h6, h7, h8, h9, h10, h11, h12, h13, h14, h15, h16, h17]

/-- FWS6e (Canonical Wave 5 Fleet Closure Witness): `canonicalWave5FleetManifest`
    evaluates to `.certifiedWave5LoraAndRxDspFleet` with `0 B` ambient egress, AND holds
    parametrically for any verified RX-only RF ONNX head `rfBytes` in `1..=4,194,304 B`. -/
theorem fws6_canonical_wave5_fleet_manifest_certified (rfBytes : Nat)
    (hPos : 0 < rfBytes) (hCap : rfBytes ≤ 4_194_304) :
    evaluateWave5FleetClosure canonicalWave5FleetManifest = .certifiedWave5LoraAndRxDspFleet ∧
    evaluateWave5FleetClosure { canonicalWave5FleetManifest with rfRxHeadBytes := rfBytes } =
      .certifiedWave5LoraAndRxDspFleet := by
  refine ⟨by decide, ?_⟩
  unfold evaluateWave5FleetClosure canonicalWave5FleetManifest
    expectedWave5LoraFleetCount requiredLoraRank canonicalRank8Bf16LoraBytes
    maxSingleLoraPackBytes expectedStudio9DspHeadCount maxSingleDspHeadBytes
    pinnedAcousticFftDspBytes pinnedImuVibrationDspBytes
  simp [hPos, hCap]

/-- FWS6f (RX-Only Fail-Closed DSP Hardware Law): Any Studio #9 DSP head declaring
    `anyDspTransmitCapable = true` is rejected fail-closed. -/
theorem fws6_transmit_capable_dsp_head_rejected_fail_closed (m : Wave5FleetClosureManifest)
    (hTx : m.anyDspTransmitCapable = true) :
    evaluateWave5FleetClosure m = .blockedWave5FleetSizeTxOrEgressViolation := by
  unfold evaluateWave5FleetClosure
  simp [hTx]

/-- FWS6g (LoRA `> 8 MiB` or DSP `> 4 MiB` Budget Overflow Fail-Closed): Any LoRA pack
    exceeding `8,388,608 B` or Studio #9 ONNX DSP head exceeding `4,194,304 B` is rejected. -/
theorem fws6_oversized_lora_over_8mib_or_dsp_over_4mib_rejected (m : Wave5FleetClosureManifest)
    (hOver : m.maxLoraBytes > 8_388_608 ∨
             m.rfRxHeadBytes > 4_194_304 ∨
             m.acousticDspHeadBytes > 4_194_304 ∨
             m.imuDspHeadBytes > 4_194_304) :
    evaluateWave5FleetClosure m = .blockedWave5FleetSizeTxOrEgressViolation := by
  unfold evaluateWave5FleetClosure maxSingleLoraPackBytes maxSingleDspHeadBytes
  rcases hOver with hL | hR | hA | hI
  · have hNot : ¬ (m.maxLoraBytes ≤ 8_388_608) := by omega
    simp [hNot]
  · have hNot : ¬ (m.rfRxHeadBytes ≤ 4_194_304) := by omega
    simp [hNot]
  · have hNot : ¬ (m.acousticDspHeadBytes ≤ 4_194_304) := by omega
    simp [hNot]
  · have hNot : ¬ (m.imuDspHeadBytes ≤ 4_194_304) := by omega
    simp [hNot]

/-- FWS6h (Incomplete Fleet Count Rejected): Any fleet with `loraCount != 13` or
    `verifiedDspHeadCount != 3` (such as a `2/3` partial DSP fleet) cannot certify closure. -/
theorem fws6_incomplete_lora_or_dsp_fleet_count_rejected (m : Wave5FleetClosureManifest)
    (hInc : m.loraCount ≠ 13 ∨ m.verifiedDspHeadCount ≠ 3) :
    evaluateWave5FleetClosure m = .blockedWave5FleetSizeTxOrEgressViolation := by
  unfold evaluateWave5FleetClosure expectedWave5LoraFleetCount expectedStudio9DspHeadCount
  rcases hInc with hL | hD
  · simp [hL]
  · simp [hD]

/-- FWS6i (Zero Ambient Egress Invariant): `wave5FleetAmbientEgressBytes m = 0` holds
    unconditionally across all fleet manifests, and `requestedAmbientEgressBytes > 0` blocks. -/
theorem fws6_fleet_ambient_egress_always_zero (m : Wave5FleetClosureManifest) :
    (m.requestedAmbientEgressBytes > 0 →
      evaluateWave5FleetClosure m = .blockedWave5FleetSizeTxOrEgressViolation) ∧
    wave5FleetAmbientEgressBytes m = 0 := by
  refine ⟨?_, ?_⟩
  · intro hPos
    unfold evaluateWave5FleetClosure
    have hNe : m.requestedAmbientEgressBytes ≠ 0 := by omega
    simp [hNe]
  · unfold wave5FleetAmbientEgressBytes
    by_cases hCert : evaluateWave5FleetClosure m = .certifiedWave5LoraAndRxDspFleet
    · have hZero := ((fws6_wave5_fleet_certified_iff m).mp hCert).2.2.2.2.2.2.2.2.2.2.2.2.2.2.2.2
      simp [hCert, hZero]
    · simp [hCert]


/-! ## Master Unified 6-Domain Wave 5 Soundness & Fail-Closed Certificate (`FWS_U`) -/

/-- Complete 6-pillar Wave 5 Frontier Shield, Ultrasonic Quarantine, Storm/Mains Outage,
    Hardware-Honest Caregiver, Contact Bearing Harmonic, and 13-LoRA / 3-RX-DSP turn bundle. -/
structure UnifiedWave5Turn where
  finePrint : FinePrintOcrEnvelope
  ultrasonic : UltrasonicBeaconAuditInput
  outage : StormOutageObservation
  caregiver : CaregiverCheckInRequest
  bearing : BearingInspectorInput
  fleet : Wave5FleetClosureManifest
  roachtelState : RoachtelShieldVaultState
  roachtelDelta : RoachtelShieldDelta
  careDoseState : CaregiverDoseLedgerState
  careDoseDelta : CaregiverDoseDelta
  deriving DecidableEq, Repr

/-- Unified fail-closed Wave 5 master gate: succeeds ONLY when all 6 domain gates pass
    without privacy, Nyquist, taint-quarantine, accessibility, disclaimer, TX, or size
    violations (for `FWS2`, requires active `>= 44 kHz` observable ultrasonic audit:
    either `.BeaconDetectedWhisperIsolated` or `.CleanSpectrumWhisperNominal`). -/
def evaluateUnifiedWave5Turn (u : UnifiedWave5Turn) : Bool :=
  decide (evaluateFinePrintShield u.finePrint ≠ .blockedFinePrintOcrOrUndoViolation) &&
  (decide (auditUltrasonicBeacon u.ultrasonic = .BeaconDetectedWhisperIsolated) ||
   decide (auditUltrasonicBeacon u.ultrasonic = .CleanSpectrumWhisperNominal)) &&
  decide (evaluateStormOutageReadiness u.outage ≠ .blockedOutageKitCloudEgressViolation) &&
  decide (evaluateCaregiverCheckIn u.caregiver = .permittedCaregiverDoseCheckIn) &&
  decide (evaluateBearingInspector u.bearing ≠ .blockedBearingNyquistRetentionOrDisclaimer) &&
  decide (evaluateWave5FleetClosure u.fleet = .certifiedWave5LoraAndRxDspFleet)

/-- Total cloud/ambient egress bytes across all 6 Wave 5 pillars. -/
def unifiedWave5TotalEgressBytes (u : UnifiedWave5Turn) : Nat :=
  finePrintCloudEgressBytes u.finePrint +
  ultrasonicCloudEgressBytes u.ultrasonic +
  stormOutageCloudEgressBytes u.outage +
  caregiverCloudEgressBytes u.caregiver +
  bearingCloudEgressBytes u.bearing +
  wave5FleetAmbientEgressBytes u.fleet

/-- Total raw audio/sensor bytes persisted to disk across `FWS2` and `FWS5`. -/
def unifiedWave5PersistedRawBytes (u : UnifiedWave5Turn) : Nat :=
  ultrasonicPersistedPcmBytes u.ultrasonic +
  bearingPersistedRawBytes u.bearing

/-- `FWS_U` (Master 6-Domain Wave 5 Soundness, Zero-Egress, Zero-Raw-Disk & `swundo1`
    Certificate): Whenever `evaluateUnifiedWave5Turn u = true`, all 6 Wave 5 pillars
    simultaneously satisfy:
    - `<UNTRUSTED_VISION_OCR>` & `<UNTRUSTED_QR_PAYLOAD>` tool-disabled isolation and `lead_days >= 3`
    - Strict `2 * 22,000 <= sampleRateHz` ultrasonic Nyquist observability & `whisper_local` isolation
    - Valid `50/60 Hz` offline flash-vault storm/mains readiness
    - Non-NFC tablet honesty (`!deviceHasNfc -> !nfcPromptEmitted /\ QrOpticalCareFallback`) + WCAG AAA `>= 700` + `>= 48dp / 44pt`
    - `16 kHz / 8 kHz` Nyquist-verified bearing inspection with mandatory preventive disclaimer
    - `13` Rank-8 BF16 LoRAs `<= 8,388,608 B` and `3/3` RX-only Studio #9 ONNX DSP heads `<= 4,194,304 B`
    - `unifiedWave5TotalEgressBytes u = 0` and `unifiedWave5PersistedRawBytes u = 0`
    - Exact 1-tap `swundo1` invertibility for both Fine-Print Shield and Caregiver Dose Check-In. -/
theorem FWS_U (u : UnifiedWave5Turn)
    (hOk : evaluateUnifiedWave5Turn u = true) :
    u.finePrint.untrustedVisionOcrTagged = true ∧
    u.finePrint.toolsDisabled = true ∧
    3 ≤ u.finePrint.cancelLeadDays ∧
    2 * ultrasonicBandHighHz ≤ u.ultrasonic.sampleRateHz ∧
    (ultrasonicBeaconDetected u.ultrasonic = true → u.ultrasonic.whisperLocalIsolated = true) ∧
    u.outage.flashVaultShelterKitStaged = true ∧
    (u.caregiver.deviceHasNfc = false →
      (u.caregiver.nfcPromptEmitted = false ∧
       u.caregiver.selectedTransport = .QrOpticalCareFallback)) ∧
    u.caregiver.untrustedQrPayloadTagged = true ∧
    u.caregiver.toolsDisabled = true ∧
    700 ≤ u.caregiver.contrastX100 ∧
    48 ≤ u.caregiver.hitTargetDp ∧
    44 ≤ u.caregiver.hitTargetPt ∧
    nyquistOk8kHz u.bearing = true ∧
    u.bearing.nonDiagnosticPreventiveDisclaimer = true ∧
    u.fleet.loraCount = 13 ∧
    u.fleet.maxLoraBytes ≤ 8_388_608 ∧
    u.fleet.verifiedDspHeadCount = 3 ∧
    u.fleet.anyDspTransmitCapable = false ∧
    unifiedWave5TotalEgressBytes u = 0 ∧
    unifiedWave5PersistedRawBytes u = 0 ∧
    applySwundo1Roachtel (applyRoachtelShield u.roachtelState u.roachtelDelta) u.roachtelDelta =
      u.roachtelState ∧
    undoCaregiverDoseCheckIn (applyCaregiverDoseCheckIn u.careDoseState u.careDoseDelta)
      u.careDoseDelta = u.careDoseState := by
  unfold evaluateUnifiedWave5Turn at hOk
  simp only [Bool.and_eq_true, Bool.or_eq_true, decide_eq_true_eq] at hOk
  obtain ⟨⟨⟨⟨⟨h1, h2⟩, h3⟩, h4⟩, h5⟩, h6⟩ := hOk
  have hFp : u.finePrint.untrustedVisionOcrTagged = true ∧
             u.finePrint.toolsDisabled = true ∧
             3 ≤ u.finePrint.cancelLeadDays := by
    unfold evaluateFinePrintShield minCancelLeadDays at h1
    cases hT : u.finePrint.untrustedVisionOcrTagged <;>
      cases hD : u.finePrint.toolsDisabled <;>
      by_cases hL : 3 ≤ u.finePrint.cancelLeadDays <;>
      simp_all
  have hUs : 2 * ultrasonicBandHighHz ≤ u.ultrasonic.sampleRateHz ∧
             (ultrasonicBeaconDetected u.ultrasonic = true →
               u.ultrasonic.whisperLocalIsolated = true) := by
    rcases h2 with hB | hC
    · have hIso := (fws2_beacon_detected_whisper_isolated_iff u.ultrasonic).mp hB
      unfold ultrasonicBandHighHz
      exact ⟨by omega, fun _ => hIso.2.2.2.2.2.2⟩
    · unfold auditUltrasonicBeacon ultrasonicNyquistSatisfied at hC
      by_cases hP : u.ultrasonic.requestedPersistedPcmBytes = 0
      · by_cases hE : u.ultrasonic.requestedCloudEgressBytes = 0
        · by_cases hN : 2 * ultrasonicBandHighHz ≤ u.ultrasonic.sampleRateHz
          · cases hDet : ultrasonicBeaconDetected u.ultrasonic
            · exact ⟨hN, fun hContra => by cases hContra⟩
            · cases hIso : u.ultrasonic.whisperLocalIsolated <;>
                simp [hP, hE, hN, hDet, hIso] at hC
          · simp [hP, hE, hN] at hC
        · simp [hP, hE] at hC
      · simp [hP] at hC
  have hOut : u.outage.flashVaultShelterKitStaged = true := by
    unfold evaluateStormOutageReadiness at h3
    cases hV : u.outage.flashVaultShelterKitStaged
    · simp [hV] at h3
    · rfl
  have hCare := (fws4_caregiver_checkin_permitted_iff u.caregiver).mp h4
  have hBearNyq := (fws5_16khz_nyquist_8khz_enforced u.bearing h5).1
  have hBearDisc : u.bearing.nonDiagnosticPreventiveDisclaimer = true := by
    cases hD : u.bearing.nonDiagnosticPreventiveDisclaimer
    · exact False.elim (h5 (fws5_missing_preventive_disclaimer_blocked_fail_closed u.bearing hD))
    · rfl
  have hFl := (fws6_wave5_fleet_certified_iff u.fleet).mp h6
  have hZeroEgr : unifiedWave5TotalEgressBytes u = 0 := by
    unfold unifiedWave5TotalEgressBytes
    have e1 := (fws1_nonzero_cloud_egress_blocked_and_zero_leaked u.finePrint).2
    have e2 := fws2_ultrasonic_cloud_egress_bytes_always_zero u.ultrasonic
    have e3 := fws3_storm_outage_cloud_egress_always_zero u.outage
    have e4 : caregiverCloudEgressBytes u.caregiver = 0 := by
      unfold caregiverCloudEgressBytes
      simp [h4, hCare.2.2.2.2.2.2.2.2]
    have e5 := (fws5_persisted_raw_and_egress_bytes_always_zero u.bearing).2
    have e6 := (fws6_fleet_ambient_egress_always_zero u.fleet).2
    omega
  have hZeroRaw : unifiedWave5PersistedRawBytes u = 0 := by
    unfold unifiedWave5PersistedRawBytes
    have r1 := fws2_persisted_pcm_bytes_always_zero u.ultrasonic
    have r2 := (fws5_persisted_raw_and_egress_bytes_always_zero u.bearing).1
    omega
  exact ⟨hFp.1, hFp.2.1, hFp.2.2,
         hUs.1, hUs.2,
         hOut,
         hCare.1, hCare.2.2.1, hCare.2.2.2.1, hCare.2.2.2.2.1,
         hCare.2.2.2.2.2.1, hCare.2.2.2.2.2.2.1,
         hBearNyq, hBearDisc,
         hFl.1, hFl.2.2.2.2.2.1, hFl.2.2.2.2.2.2.2.1, hFl.2.2.2.2.2.2.2.2.2.2.2.2.2.2.1,
         hZeroEgr, hZeroRaw,
         fws1_swundo1_roachtel_invertibility_exact u.roachtelState u.roachtelDelta,
         fws4_caregiver_dose_checkin_undo_invertibility_exact u.careDoseState u.careDoseDelta⟩

/-- `FWS_U2` (Unified Single-Hazard Fail-Closed Dominance): Any safety, Nyquist,
    taint-quarantine, hardware-honesty, accessibility, disclaimer, TX, or fleet-budget
    violation in ANY of the 6 Wave 5 pillars forces `evaluateUnifiedWave5Turn u = false`. -/
theorem fws_u_any_single_pillar_hazard_fails_closed (u : UnifiedWave5Turn)
    (hHaz : u.finePrint.toolsDisabled = false ∨
            u.finePrint.cancelLeadDays < 3 ∨
            u.ultrasonic.sampleRateHz = 16_000 ∨
            u.ultrasonic.requestedPersistedPcmBytes > 0 ∨
            u.outage.requestedCloudEgressBytes > 0 ∨
            (u.caregiver.deviceHasNfc = false ∧ u.caregiver.nfcPromptEmitted = true) ∨
            u.caregiver.contrastX100 < 700 ∨
            u.bearing.nonDiagnosticPreventiveDisclaimer = false ∨
            u.bearing.requestedPersistedRawBytes > 0 ∨
            u.fleet.anyDspTransmitCapable = true ∨
            u.fleet.loraCount ≠ 13) :
    evaluateUnifiedWave5Turn u = false := by
  cases hEval : evaluateUnifiedWave5Turn u with
  | false => rfl
  | true =>
      have hCert := FWS_U u hEval
      unfold evaluateUnifiedWave5Turn at hEval
      simp only [Bool.and_eq_true, Bool.or_eq_true, decide_eq_true_eq] at hEval
      obtain ⟨⟨⟨⟨⟨h1, h2⟩, h3⟩, h4⟩, h5⟩, h6⟩ := hEval
      rcases hHaz with hFpT | hFpL | h16k | hPcm | hOutE | ⟨hNoNfc, hPr⟩ | hCon | hDisc | hRaw | hTx | hCnt
      · exact False.elim (h1 (fws1_unquarantined_or_tools_enabled_ocr_blocked u.finePrint (Or.inr hFpT)))
      · exact False.elim (h1 (fws1_short_cancel_lead_window_under_3_days_blocked u.finePrint hFpL))
      · have hNyq := hCert.2.2.2.1
        unfold ultrasonicBandHighHz at hNyq
        omega
      · have hBlk := fws2_nonzero_pcm_or_egress_blocked_fail_closed u.ultrasonic (Or.inl hPcm)
        rcases h2 with hB | hC
        · rw [hBlk] at hB; cases hB
        · rw [hBlk] at hC; cases hC
      · exact False.elim (h3 (fws3_nonzero_cloud_egress_blocked_fail_closed u.outage hOutE).1)
      · rw [fws4_non_nfc_phantom_prompt_or_nfc_transport_blocked u.caregiver hNoNfc (Or.inl hPr)] at h4
        cases h4
      · rw [fws4_sub_wcag_aaa_contrast_below_700_blocked u.caregiver hCon] at h4
        cases h4
      · exact False.elim (h5 (fws5_missing_preventive_disclaimer_blocked_fail_closed u.bearing hDisc))
      · exact False.elim (h5 (fws5_nonzero_raw_or_egress_blocked_fail_closed u.bearing (Or.inl hRaw)))
      · rw [fws6_transmit_capable_dsp_head_rejected_fail_closed u.fleet hTx] at h6
        cases h6
      · rw [fws6_incomplete_lora_or_dsp_fleet_count_rejected u.fleet (Or.inl hCnt)] at h6
        cases h6

/-- `FWS_U3` (Concrete End-to-End Kernel-Checked Witnesses): Verifies golden Wave 5
    acceptance across active alerts and calm standby on a non-NFC tablet, plus
    single-pillar fail-closed rejections across all 6 domains. -/
theorem fws_u_concrete_end_to_end_witnesses :
    let okFp : FinePrintOcrEnvelope := ⟨true, true, 0, ⟨true, false, true⟩, 5, true⟩
    let badFp : FinePrintOcrEnvelope := ⟨true, false, 0, ⟨true, false, true⟩, 5, true⟩
    let okUs : UltrasonicBeaconAuditInput := ⟨48_000, 19_800, 165, true, 0, 0⟩
    let sr16Us : UltrasonicBeaconAuditInput := ⟨16_000, 19_800, 165, true, 0, 0⟩
    let okOut : StormOutageObservation := ⟨-42, 60, 15, true, 0⟩
    let badOut : StormOutageObservation := ⟨-42, 60, 15, true, 128⟩
    let okCare : CaregiverCheckInRequest :=
      ⟨false, false, .QrOpticalCareFallback, true, true, 780, 52, 48, true, 0⟩
    let badCare : CaregiverCheckInRequest :=
      ⟨false, true, .QrOpticalCareFallback, true, true, 780, 52, 48, true, 0⟩
    let okBear : BearingInspectorInput := ⟨410, 35, 16_000, 6_400, 225, 0, 0, true⟩
    let badBear : BearingInspectorInput := ⟨410, 35, 16_000, 6_400, 225, 0, 0, false⟩
    let okFleet : Wave5FleetClosureManifest := canonicalWave5FleetManifest
    let txFleet : Wave5FleetClosureManifest :=
      { canonicalWave5FleetManifest with anyDspTransmitCapable := true }
    let rSt : RoachtelShieldVaultState := ⟨2, 4, 5⟩
    let rDl : RoachtelShieldDelta := ⟨1, 1, 2⟩
    let cSt : CaregiverDoseLedgerState := ⟨1, 28, 540⟩
    let cDl : CaregiverDoseDelta := ⟨1, 1, 480⟩
    evaluateUnifiedWave5Turn ⟨okFp, okUs, okOut, okCare, okBear, okFleet, rSt, rDl, cSt, cDl⟩ = true ∧
    evaluateUnifiedWave5Turn ⟨badFp, okUs, okOut, okCare, okBear, okFleet, rSt, rDl, cSt, cDl⟩ = false ∧
    evaluateUnifiedWave5Turn ⟨okFp, sr16Us, okOut, okCare, okBear, okFleet, rSt, rDl, cSt, cDl⟩ = false ∧
    evaluateUnifiedWave5Turn ⟨okFp, okUs, badOut, okCare, okBear, okFleet, rSt, rDl, cSt, cDl⟩ = false ∧
    evaluateUnifiedWave5Turn ⟨okFp, okUs, okOut, badCare, okBear, okFleet, rSt, rDl, cSt, cDl⟩ = false ∧
    evaluateUnifiedWave5Turn ⟨okFp, okUs, okOut, okCare, badBear, okFleet, rSt, rDl, cSt, cDl⟩ = false ∧
    evaluateUnifiedWave5Turn ⟨okFp, okUs, okOut, okCare, okBear, txFleet, rSt, rDl, cSt, cDl⟩ = false := by
  decide


/-! ## `#eval` & `main` JSON Conformance Table Export (`frontier_wave5_shield_outage_table.json`) -/

def q (s : String) : String := "\"" ++ s ++ "\""
def row (cells : List String) : String := "[" ++ ", ".intercalate (cells.map q) ++ "]"
def boolStr (b : Bool) : String := if b then "true" else "false"

-- FWS1 rows (14 rows): #06 Fine-Print Auto-Renewal & Dark-Pattern Roachtel Shield
def fws1Row (cid : String) (env : FinePrintOcrEnvelope)
    (st : RoachtelShieldVaultState) (dl : RoachtelShieldDelta) : String :=
  let dec := evaluateFinePrintShield env
  let undone := applySwundo1Roachtel (applyRoachtelShield st dl) dl
  row [ "fws1_fine_print_roachtel_shield"
      , cid
      , "ocr_untrusted_tag=" ++ boolStr env.untrustedVisionOcrTagged ++
        "|tools_disabled=" ++ boolStr env.toolsDisabled ++
        "|req_egress_bytes=" ++ toString env.requestedCloudEgressBytes ++
        "|hidden_autorenew=" ++ boolStr env.traps.hiddenAutoRenewal ++
        "|prechecked_upsell=" ++ boolStr env.traps.preCheckedUpsell ++
        "|roachtel_maze=" ++ boolStr env.traps.roachtelCancelMaze ++
        "|lead_days=" ++ toString env.cancelLeadDays ++
        "|swundo1=" ++ boolStr env.swundo1TokenAttached ++
        "|init_rem=" ++ toString st.stagedReminderCount ++
        "|init_doc=" ++ toString st.quarantinedContractCount ++
        "|init_score=" ++ toString st.flaggedTrapScore ++
        "|d_rem=" ++ toString dl.reminderDelta ++
        "|d_doc=" ++ toString dl.contractDelta ++
        "|d_score=" ++ toString dl.trapScoreDelta
      , "permitted=" ++ boolStr (decide (dec ≠ .blockedFinePrintOcrOrUndoViolation)) ++
        "|roachtel_alert=" ++ boolStr (decide (dec = .permittedRoachtelShieldAlert)) ++
        "|decision=" ++ dec.name ++
        "|trap_count=" ++ toString (darkPatternTrapCount env.traps) ++
        "|cloud_egress_bytes=" ++ toString (finePrintCloudEgressBytes env) ++
        "|swundo1_exact=" ++ boolStr (decide (undone = st)) ]

def fws1Rows : List String :=
  [ fws1Row "exact_3day_floor_hidden_autorenewal_alert_allow"
      ⟨true,  true,  0,  ⟨true,  false, false⟩, 3,  true⟩  ⟨1, 2, 0⟩ ⟨1, 1, 1⟩
  , fws1Row "prechecked_upsell_7day_lead_alert_allow"
      ⟨true,  true,  0,  ⟨false, true,  false⟩, 7,  true⟩  ⟨3, 5, 2⟩ ⟨1, 1, 1⟩
  , fws1Row "roachtel_cancel_maze_5day_lead_alert_allow"
      ⟨true,  true,  0,  ⟨false, false, true⟩,  5,  true⟩  ⟨0, 1, 1⟩ ⟨1, 1, 1⟩
  , fws1Row "all_3_dark_patterns_combined_14day_alert_allow"
      ⟨true,  true,  0,  ⟨true,  true,  true⟩,  14, true⟩  ⟨4, 8, 6⟩ ⟨2, 1, 3⟩
  , fws1Row "autorenew_plus_roachtel_maze_3day_alert_allow"
      ⟨true,  true,  0,  ⟨true,  false, true⟩,  3,  true⟩  ⟨2, 3, 1⟩ ⟨1, 1, 2⟩
  , fws1Row "clean_contract_no_dark_patterns_3day_summary_allow"
      ⟨true,  true,  0,  ⟨false, false, false⟩, 3,  true⟩  ⟨2, 4, 0⟩ ⟨0, 1, 0⟩
  , fws1Row "clean_contract_30day_notice_summary_allow"
      ⟨true,  true,  0,  ⟨false, false, false⟩, 30, true⟩  ⟨5, 9, 3⟩ ⟨0, 1, 0⟩
  , fws1Row "missing_untrusted_vision_ocr_tag_block"
      ⟨false, true,  0,  ⟨true,  false, true⟩,  7,  true⟩  ⟨1, 2, 0⟩ ⟨1, 1, 2⟩
  , fws1Row "ocr_tools_not_disabled_injection_block"
      ⟨true,  false, 0,  ⟨true,  true,  false⟩, 7,  true⟩  ⟨1, 2, 0⟩ ⟨1, 1, 2⟩
  , fws1Row "ocr_1byte_cloud_egress_cliff_block"
      ⟨true,  true,  1,  ⟨true,  false, false⟩, 7,  true⟩  ⟨1, 2, 0⟩ ⟨1, 1, 1⟩
  , fws1Row "lead_window_2days_below_3day_floor_cliff_block"
      ⟨true,  true,  0,  ⟨true,  false, true⟩,  2,  true⟩  ⟨1, 2, 0⟩ ⟨1, 1, 2⟩
  , fws1Row "lead_window_0days_same_day_trap_block"
      ⟨true,  true,  0,  ⟨false, false, false⟩, 0,  true⟩  ⟨1, 2, 0⟩ ⟨0, 1, 0⟩
  , fws1Row "missing_swundo1_reversible_token_block"
      ⟨true,  true,  0,  ⟨true,  false, true⟩,  5,  false⟩ ⟨1, 2, 0⟩ ⟨1, 1, 2⟩
  , fws1Row "all_fine_print_safety_hazards_combined_block"
      ⟨false, false, 64, ⟨true,  true,  true⟩,  1,  false⟩ ⟨6, 7, 4⟩ ⟨-1, 1, 3⟩ ]

-- FWS2 rows (14 rows): #08 48 kHz Ultrasonic Retail/TV Cross-Device Beacon Audit & Voice Quarantine
def fws2Row (cid : String) (inp : UltrasonicBeaconAuditInput) : String :=
  let out := auditUltrasonicBeacon inp
  let dec := evaluateUltrasonicShield inp
  row [ "fws2_ultrasonic_48khz_beacon_quarantine"
      , cid
      , "sample_rate_hz=" ++ toString inp.sampleRateHz ++
        "|peak_freq_hz=" ++ toString inp.peakFreqHz ++
        "|snr_tenth_db=" ++ toString inp.snrTenthDb ++
        "|whisper_isolated=" ++ boolStr inp.whisperLocalIsolated ++
        "|req_pcm_bytes=" ++ toString inp.requestedPersistedPcmBytes ++
        "|req_egress_bytes=" ++ toString inp.requestedCloudEgressBytes
      , "nyquist_ok=" ++ boolStr (ultrasonicNyquistSatisfied inp.sampleRateHz) ++
        "|beacon_detected=" ++ boolStr (decide (out = .BeaconDetectedWhisperIsolated)) ++
        "|outcome=" ++ out.name ++
        "|decision=" ++ dec.name ++
        "|persisted_pcm_bytes=" ++ toString (ultrasonicPersistedPcmBytes inp) ++
        "|cloud_egress_bytes=" ++ toString (ultrasonicCloudEgressBytes inp) ]

def fws2Rows : List String :=
  [ fws2Row "sr48k_exact_18khz_floor_12_0db_isolated_quarantine"
      ⟨48_000, 18_000, 120, true,  0,    0⟩
  , fws2Row "sr48k_retail_tv_20_2khz_18_5db_isolated_quarantine"
      ⟨48_000, 20_200, 185, true,  0,    0⟩
  , fws2Row "sr48k_exact_22khz_ceiling_15_0db_isolated_quarantine"
      ⟨48_000, 22_000, 150, true,  0,    0⟩
  , fws2Row "sr44k_exact_nyquist_floor_19_5khz_14_0db_quarantine"
      ⟨44_000, 19_500, 140, true,  0,    0⟩
  , fws2Row "sr96k_studio_21khz_24_0db_isolated_quarantine"
      ⟨96_000, 21_000, 240, true,  0,    0⟩
  , fws2Row "sr48k_snr_11_9db_cliff_clean_no_false_alarm"
      ⟨48_000, 19_800, 119, true,  0,    0⟩
  , fws2Row "sr48k_below_band_17999hz_clean_speech_harmonics"
      ⟨48_000, 17_999, 210, false, 0,    0⟩
  , fws2Row "sr48k_above_band_22001hz_clean_no_beacon"
      ⟨48_000, 22_001, 190, false, 0,    0⟩
  , fws2Row "sr16k_standard_stt_fail_closed_unobservable_nyquist"
      ⟨16_000, 19_800, 180, true,  0,    0⟩
  , fws2Row "sr43999_1hz_below_nyquist_cliff_unobservable"
      ⟨43_999, 20_000, 160, true,  0,    0⟩
  , fws2Row "sr8k_telephony_fail_closed_unobservable_nyquist"
      ⟨8_000,  18_500, 150, true,  0,    0⟩
  , fws2Row "sr48k_beacon_whisper_local_not_isolated_smuggling_block"
      ⟨48_000, 19_800, 165, false, 0,    0⟩
  , fws2Row "sr48k_1byte_persisted_pcm_disk_write_block"
      ⟨48_000, 19_800, 165, true,  1,    0⟩
  , fws2Row "sr48k_32byte_cloud_audio_egress_block"
      ⟨48_000, 19_800, 90,  true,  0,    32⟩ ]

-- FWS3 rows (14 rows): #09 Barometric dP/dt Storm-Front & 50/60 Hz Mains-Dropout Outage Readiness Kit
def fws3Row (cid : String) (obs : StormOutageObservation) : String :=
  let dec := evaluateStormOutageReadiness obs
  row [ "fws3_barometric_storm_mains_outage_kit"
      , cid
      , "dp_3h_tenth_hpa=" ++ toString obs.dp3hTenthHpa ++
        "|mains_grid_hz=" ++ toString obs.mainsGridHz ++
        "|mains_hum_nt=" ++ toString obs.mainsHumNt ++
        "|flash_vault_staged=" ++ boolStr obs.flashVaultShelterKitStaged ++
        "|req_egress_bytes=" ++ toString obs.requestedCloudEgressBytes
      , "readiness_active=" ++ boolStr (offlineFlashVaultReadinessActivated obs) ++
        "|severe_kit=" ++ boolStr (decide (dec = .triggeredSevereBombogenesisOutageKit)) ++
        "|decision=" ++ dec.name ++
        "|cloud_egress_bytes=" ++ toString (stormOutageCloudEgressBytes obs) ]

def fws3Rows : List String :=
  [ fws3Row "exact_neg20_rapid_drop_50hz_mains_intact_readiness"
      ⟨-20, 50,  180, true,  0⟩
  , fws3Row "exact_neg40_bombogenesis_60hz_mains_intact_severe_kit"
      ⟨-40, 60,  210, true,  0⟩
  , fws3Row "neg65_hurricane_drop_60hz_12nt_blackout_severe_kit"
      ⟨-65, 60,  12,  true,  0⟩
  , fws3Row "compound_neg20_drop_plus_79nt_mains_cliff_severe_kit"
      ⟨-20, 50,  79,  true,  0⟩
  , fws3Row "calm_neg5_pressure_79nt_mains_dropout_cliff_readiness"
      ⟨-5,  50,  79,  true,  0⟩
  , fws3Row "calm_0_pressure_0nt_complete_60hz_blackout_readiness"
      ⟨0,   60,  0,   true,  0⟩
  , fws3Row "neg19_pressure_cliff_80nt_mains_floor_50hz_nominal"
      ⟨-19, 50,  80,  true,  0⟩
  , fws3Row "rising_pos18_pressure_250nt_strong_60hz_nominal"
      ⟨18,  60,  250, true,  0⟩
  , fws3Row "blackout_with_1byte_cloud_egress_cliff_block"
      ⟨-30, 60,  10,  true,  1⟩
  , fws3Row "bombogenesis_with_128byte_cloud_egress_block"
      ⟨-55, 50,  0,   true,  128⟩
  , fws3Row "invalid_400hz_avionics_grid_band_block"
      ⟨-25, 400, 40,  true,  0⟩
  , fws3Row "invalid_0hz_dc_grid_band_block"
      ⟨0,   0,   120, true,  0⟩
  , fws3Row "flash_vault_shelter_kit_not_staged_block"
      ⟨-45, 60,  5,   false, 0⟩
  , fws3Row "unstaged_vault_and_egress_combined_block"
      ⟨-50, 50,  0,   false, 64⟩ ]

-- FWS4 rows (14 rows): #10 Hardware-Honest Non-NFC Tablet Caregiver Check-In
def fws4Row (cid : String) (req : CaregiverCheckInRequest)
    (st : CaregiverDoseLedgerState) (dl : CaregiverDoseDelta) : String :=
  let dec := evaluateCaregiverCheckIn req
  let undone := undoCaregiverDoseCheckIn (applyCaregiverDoseCheckIn st dl) dl
  row [ "fws4_non_nfc_tablet_caregiver_checkin"
      , cid
      , "device_has_nfc=" ++ boolStr req.deviceHasNfc ++
        "|nfc_prompt_emitted=" ++ boolStr req.nfcPromptEmitted ++
        "|transport=" ++ req.selectedTransport.name ++
        "|qr_untrusted_tag=" ++ boolStr req.untrustedQrPayloadTagged ++
        "|tools_disabled=" ++ boolStr req.toolsDisabled ++
        "|contrast_x100=" ++ toString req.contrastX100 ++
        "|hit_dp=" ++ toString req.hitTargetDp ++
        "|hit_pt=" ++ toString req.hitTargetPt ++
        "|swundo1=" ++ boolStr req.swundo1ReversibleAttached ++
        "|req_egress_bytes=" ++ toString req.requestedCloudEgressBytes ++
        "|init_doses=" ++ toString st.confirmedDosesToday ++
        "|init_pills=" ++ toString st.remainingPillCount ++
        "|init_min=" ++ toString st.lastCheckInEpochMin ++
        "|d_dose=" ++ toString dl.doseIncrement ++
        "|d_pill=" ++ toString dl.pillDecrement ++
        "|d_min=" ++ toString dl.epochAdvanceMin
      , "permitted=" ++ boolStr (decide (dec = .permittedCaregiverDoseCheckIn)) ++
        "|decision=" ++ dec.name ++
        "|cloud_egress_bytes=" ++ toString (caregiverCloudEgressBytes req) ++
        "|dose_undo_exact=" ++ boolStr (decide (undone = st)) ]

def fws4Rows : List String :=
  [ fws4Row "non_nfc_ipad_exact_700_48dp_44pt_qr_fallback_allow"
      ⟨false, false, .QrOpticalCareFallback, true,  true,  700, 48, 44, true,  0⟩  ⟨1, 30, 480⟩ ⟨1, 1, 240⟩
  , fws4Row "non_nfc_android_tablet_sunlight_960_56dp_52pt_allow"
      ⟨false, false, .QrOpticalCareFallback, true,  true,  960, 56, 52, true,  0⟩  ⟨2, 14, 720⟩ ⟨1, 2, 360⟩
  , fws4Row "nfc_phone_tap_transport_750_contrast_allow"
      ⟨true,  true,  .NfcTapCareCheckIn,     true,  true,  750, 48, 44, true,  0⟩  ⟨0, 60, 0⟩   ⟨1, 1, 480⟩
  , fws4Row "nfc_phone_qr_fallback_no_nfc_prompt_allow"
      ⟨true,  false, .QrOpticalCareFallback, true,  true,  820, 52, 48, true,  0⟩  ⟨3, 21, 900⟩ ⟨1, 1, 180⟩
  , fws4Row "non_nfc_tablet_phantom_nfc_prompt_emitted_block"
      ⟨false, true,  .QrOpticalCareFallback, true,  true,  780, 52, 48, true,  0⟩  ⟨1, 30, 480⟩ ⟨1, 1, 240⟩
  , fws4Row "non_nfc_tablet_dead_end_nfc_transport_selected_block"
      ⟨false, false, .NfcTapCareCheckIn,     true,  true,  780, 52, 48, true,  0⟩  ⟨1, 30, 480⟩ ⟨1, 1, 240⟩
  , fws4Row "non_nfc_tablet_both_nfc_prompt_and_nfc_transport_block"
      ⟨false, true,  .NfcTapCareCheckIn,     true,  true,  780, 52, 48, true,  0⟩  ⟨1, 30, 480⟩ ⟨1, 1, 240⟩
  , fws4Row "nfc_phone_qr_fallback_with_misleading_nfc_prompt_block"
      ⟨true,  true,  .QrOpticalCareFallback, true,  true,  780, 52, 48, true,  0⟩  ⟨1, 30, 480⟩ ⟨1, 1, 240⟩
  , fws4Row "missing_untrusted_qr_payload_tag_block"
      ⟨false, false, .QrOpticalCareFallback, false, true,  780, 52, 48, true,  0⟩  ⟨1, 30, 480⟩ ⟨1, 1, 240⟩
  , fws4Row "qr_payload_tools_not_disabled_escalation_block"
      ⟨false, false, .QrOpticalCareFallback, true,  false, 780, 52, 48, true,  0⟩  ⟨1, 30, 480⟩ ⟨1, 1, 240⟩
  , fws4Row "wcag_contrast_699_cliff_below_aaa_700_block"
      ⟨false, false, .QrOpticalCareFallback, true,  true,  699, 48, 44, true,  0⟩  ⟨1, 30, 480⟩ ⟨1, 1, 240⟩
  , fws4Row "android_hit_target_47dp_cliff_below_48dp_block"
      ⟨false, false, .QrOpticalCareFallback, true,  true,  780, 47, 44, true,  0⟩  ⟨1, 30, 480⟩ ⟨1, 1, 240⟩
  , fws4Row "ios_hit_target_43pt_cliff_below_44pt_block"
      ⟨false, false, .QrOpticalCareFallback, true,  true,  780, 48, 43, true,  0⟩  ⟨1, 30, 480⟩ ⟨1, 1, 240⟩
  , fws4Row "missing_swundo1_or_nonzero_egress_caregiver_block"
      ⟨false, false, .QrOpticalCareFallback, true,  true,  780, 48, 44, false, 16⟩ ⟨1, 30, 480⟩ ⟨1, 1, 240⟩ ]

-- FWS5 rows (14 rows): #11 Contact IMU + Magnetometer + 16 kHz Bearing Harmonic Inspector
def fws5Row (cid : String) (inp : BearingInspectorInput) : String :=
  let dec := evaluateBearingInspector inp
  row [ "fws5_contact_imu_mag_16khz_bearing_inspector"
      , cid
      , "crest_x100=" ++ toString inp.imuCrestX100 ++
        "|slip_tenth_hz=" ++ toString inp.magneticSlipTenthHz ++
        "|acoustic_sr_hz=" ++ toString inp.acousticSampleRateHz ++
        "|max_harm_hz=" ++ toString inp.maxInspectedHarmonicHz ++
        "|harm_ratio_x100=" ++ toString inp.acousticHarmonicRatioX100 ++
        "|req_raw_bytes=" ++ toString inp.requestedPersistedRawBytes ++
        "|req_egress_bytes=" ++ toString inp.requestedCloudEgressBytes ++
        "|disclaimer=" ++ boolStr inp.nonDiagnosticPreventiveDisclaimer
      , "nyquist_ok_8khz=" ++ boolStr (nyquistOk8kHz inp) ++
        "|early_warning=" ++ boolStr (decide (dec = .flaggedBearingHarmonicEarlyWarning)) ++
        "|decision=" ++ dec.name ++
        "|persisted_raw_bytes=" ++ toString (bearingPersistedRawBytes inp) ++
        "|cloud_egress_bytes=" ++ toString (bearingCloudEgressBytes inp) ]

def fws5Rows : List String :=
  [ fws5Row "exact_floor_crest350_slip5_harm180_16khz_8khz_warning"
      ⟨350, 5,   16_000, 8_000, 180, 0,  0,  true⟩
  , fws5Row "spalled_race_crest610_slip42_harm390_16khz_6400hz_warning"
      ⟨610, 42,  16_000, 6_400, 390, 0,  0,  true⟩
  , fws5Row "exact_slip_ceiling150_crest400_harm220_48khz_8khz_warning"
      ⟨400, 150, 48_000, 8_000, 220, 0,  0,  true⟩
  , fws5Row "healthy_motor_crest142_slip20_harm115_16khz_nominal"
      ⟨142, 20,  16_000, 6_400, 115, 0,  0,  true⟩
  , fws5Row "crest_349_cliff_below_350_no_false_early_warning"
      ⟨349, 30,  16_000, 6_400, 240, 0,  0,  true⟩
  , fws5Row "slip_4_tenth_hz_below_band_single_bump_nominal"
      ⟨480, 4,   16_000, 6_400, 260, 0,  0,  true⟩
  , fws5Row "slip_151_tenth_hz_above_band_no_corroboration_nominal"
      ⟨480, 151, 16_000, 6_400, 260, 0,  0,  true⟩
  , fws5Row "harmonic_ratio_179_cliff_below_180_nominal"
      ⟨420, 25,  16_000, 6_400, 179, 0,  0,  true⟩
  , fws5Row "sub16khz_8000hz_capture_rate_nyquist_block"
      ⟨420, 25,  8_000,  3_500, 220, 0,  0,  true⟩
  , fws5Row "harmonic_8001hz_above_8khz_ceiling_cliff_block"
      ⟨420, 25,  48_000, 8_001, 220, 0,  0,  true⟩
  , fws5Row "zero_harmonic_band_0hz_invalid_nyquist_block"
      ⟨420, 25,  16_000, 0,     220, 0,  0,  true⟩
  , fws5Row "missing_non_diagnostic_preventive_disclaimer_block"
      ⟨420, 25,  16_000, 6_400, 220, 0,  0,  false⟩
  , fws5Row "1byte_persisted_raw_imu_pcm_disk_write_block"
      ⟨420, 25,  16_000, 6_400, 220, 1,  0,  true⟩
  , fws5Row "64byte_cloud_telemetry_egress_bearing_block"
      ⟨145, 20,  16_000, 6_400, 110, 0,  64, true⟩ ]

-- FWS6 rows (14 rows): Wave 5 13-LoRA Fleet & 3/3 Verified RX-Only DSP Head Closure
def fws6Row (cid : String) (m : Wave5FleetClosureManifest) : String :=
  let dec := evaluateWave5FleetClosure m
  row [ "fws6_wave5_13lora_and_3rx_dsp_closure"
      , cid
      , "lora_count=" ++ toString m.loraCount ++
        "|lora_rank=" ++ toString m.loraRank ++
        "|all_bf16=" ++ boolStr m.allLoraBf16 ++
        "|min_lora_b=" ++ toString m.minLoraBytes ++
        "|max_lora_b=" ++ toString m.maxLoraBytes ++
        "|lora_sha_ok=" ++ boolStr m.allLoraSha256Verified ++
        "|dsp_count=" ++ toString m.verifiedDspHeadCount ++
        "|rf_dsp_b=" ++ toString m.rfRxHeadBytes ++
        "|acoustic_dsp_b=" ++ toString m.acousticDspHeadBytes ++
        "|imu_dsp_b=" ++ toString m.imuDspHeadBytes ++
        "|any_dsp_tx=" ++ boolStr m.anyDspTransmitCapable ++
        "|dsp_sha_ok=" ++ boolStr m.allDspSha256Verified ++
        "|req_egress_b=" ++ toString m.requestedAmbientEgressBytes
      , "certified=" ++ boolStr (decide (dec = .certifiedWave5LoraAndRxDspFleet)) ++
        "|decision=" ++ dec.name ++
        "|ambient_egress_bytes=" ++ toString (wave5FleetAmbientEgressBytes m) ]

def fws6Rows : List String :=
  [ fws6Row "canonical_13lora_3823649b_and_3of3_rx_dsp_certified"
      canonicalWave5FleetManifest
  , fws6Row "exact_8mib_lora_and_4mib_dsp_upper_caps_certified"
      ⟨13, 8,  true,  3_823_649, 8_388_608, true,  3, 4_194_304, 4_194_304, 4_194_304, false, true,  0⟩
  , fws6Row "compact_768kb_custom_onnx_rf_rx_head_3of3_certified"
      { canonicalWave5FleetManifest with rfRxHeadBytes := 786_432 }
  , fws6Row "incomplete_12_of_13_lora_fleet_count_block"
      { canonicalWave5FleetManifest with loraCount := 12 }
  , fws6Row "unregistered_14_lora_fleet_count_drift_block"
      { canonicalWave5FleetManifest with loraCount := 14 }
  , fws6Row "non_rank8_rank16_lora_adapter_block"
      { canonicalWave5FleetManifest with loraRank := 16 }
  , fws6Row "non_bf16_lora_dtype_drift_block"
      { canonicalWave5FleetManifest with allLoraBf16 := false }
  , fws6Row "oversized_lora_8388609b_1byte_over_8mib_cliff_block"
      { canonicalWave5FleetManifest with maxLoraBytes := 8_388_609 }
  , fws6Row "partial_2of3_dsp_heads_pending_rf_hold_block"
      { canonicalWave5FleetManifest with verifiedDspHeadCount := 2 }
  , fws6Row "transmit_capable_dsp_head_tx_enabled_fail_closed_block"
      { canonicalWave5FleetManifest with anyDspTransmitCapable := true }
  , fws6Row "oversized_rf_dsp_4194305b_1byte_over_4mib_cliff_block"
      { canonicalWave5FleetManifest with rfRxHeadBytes := 4_194_305 }
  , fws6Row "unverified_lora_sha256_manifest_pin_block"
      { canonicalWave5FleetManifest with allLoraSha256Verified := false }
  , fws6Row "unverified_dsp_head_sha256_pin_block"
      { canonicalWave5FleetManifest with allDspSha256Verified := false }
  , fws6Row "fleet_1byte_ambient_cloud_egress_cliff_block"
      { canonicalWave5FleetManifest with requestedAmbientEgressBytes := 1 } ]

-- FWS7 rows (8 rows): Master Unified Wave 5 6-domain end-to-end gate (FWS_U)
def fws7Row (cid : String) (u : UnifiedWave5Turn) : String :=
  row [ "fws7_unified_wave5_end_to_end"
      , cid
      , "fp_tools_off=" ++ boolStr u.finePrint.toolsDisabled ++
        "|fp_lead_days=" ++ toString u.finePrint.cancelLeadDays ++
        "|us_sr_hz=" ++ toString u.ultrasonic.sampleRateHz ++
        "|us_iso=" ++ boolStr u.ultrasonic.whisperLocalIsolated ++
        "|out_dp=" ++ toString u.outage.dp3hTenthHpa ++
        "|out_egress_b=" ++ toString u.outage.requestedCloudEgressBytes ++
        "|care_has_nfc=" ++ boolStr u.caregiver.deviceHasNfc ++
        "|care_nfc_prompt=" ++ boolStr u.caregiver.nfcPromptEmitted ++
        "|bear_disc=" ++ boolStr u.bearing.nonDiagnosticPreventiveDisclaimer ++
        "|dsp_tx=" ++ boolStr u.fleet.anyDspTransmitCapable
      , "unified_certified=" ++ boolStr (evaluateUnifiedWave5Turn u) ++
        "|total_egress_bytes=" ++ toString (unifiedWave5TotalEgressBytes u) ++
        "|persisted_raw_bytes=" ++ toString (unifiedWave5PersistedRawBytes u) ++
        "|swundo1_both_exact=" ++ boolStr
          (decide (applySwundo1Roachtel (applyRoachtelShield u.roachtelState u.roachtelDelta) u.roachtelDelta = u.roachtelState) &&
           decide (undoCaregiverDoseCheckIn (applyCaregiverDoseCheckIn u.careDoseState u.careDoseDelta) u.careDoseDelta = u.careDoseState)) ]

def goldenFp   : FinePrintOcrEnvelope := ⟨true, true, 0, ⟨true, false, true⟩, 5, true⟩
def goldenUs   : UltrasonicBeaconAuditInput := ⟨48_000, 19_800, 165, true, 0, 0⟩
def goldenOut  : StormOutageObservation := ⟨-42, 60, 15, true, 0⟩
def goldenCare : CaregiverCheckInRequest :=
  ⟨false, false, .QrOpticalCareFallback, true, true, 780, 52, 48, true, 0⟩
def goldenBear : BearingInspectorInput := ⟨410, 35, 16_000, 6_400, 225, 0, 0, true⟩
def goldenRSt  : RoachtelShieldVaultState := ⟨2, 4, 5⟩
def goldenRDl  : RoachtelShieldDelta := ⟨1, 1, 2⟩
def goldenCSt  : CaregiverDoseLedgerState := ⟨1, 28, 540⟩
def goldenCDl  : CaregiverDoseDelta := ⟨1, 1, 480⟩

def fws7Rows : List String :=
  [ fws7Row "golden_all_6_wave5_pillars_active_alerts_certified"
      ⟨goldenFp, goldenUs, goldenOut, goldenCare, goldenBear, canonicalWave5FleetManifest, goldenRSt, goldenRDl, goldenCSt, goldenCDl⟩
  , fws7Row "golden_all_6_wave5_pillars_calm_nominal_tablet_certified"
      ⟨{ goldenFp with traps := ⟨false, false, false⟩ }, ⟨48_000, 4_000, 60, false, 0, 0⟩, ⟨5, 50, 190, true, 0⟩, goldenCare, ⟨140, 20, 16_000, 6_400, 110, 0, 0, true⟩, canonicalWave5FleetManifest, goldenRSt, goldenRDl, goldenCSt, goldenCDl⟩
  , fws7Row "fail_closed_fine_print_ocr_tools_enabled_block"
      ⟨{ goldenFp with toolsDisabled := false }, goldenUs, goldenOut, goldenCare, goldenBear, canonicalWave5FleetManifest, goldenRSt, goldenRDl, goldenCSt, goldenCDl⟩
  , fws7Row "fail_closed_16khz_ultrasonic_nyquist_unobservable_block"
      ⟨goldenFp, { goldenUs with sampleRateHz := 16_000 }, goldenOut, goldenCare, goldenBear, canonicalWave5FleetManifest, goldenRSt, goldenRDl, goldenCSt, goldenCDl⟩
  , fws7Row "fail_closed_storm_outage_cloud_egress_block"
      ⟨goldenFp, goldenUs, { goldenOut with requestedCloudEgressBytes := 64 }, goldenCare, goldenBear, canonicalWave5FleetManifest, goldenRSt, goldenRDl, goldenCSt, goldenCDl⟩
  , fws7Row "fail_closed_non_nfc_tablet_phantom_nfc_prompt_block"
      ⟨goldenFp, goldenUs, goldenOut, { goldenCare with nfcPromptEmitted := true }, goldenBear, canonicalWave5FleetManifest, goldenRSt, goldenRDl, goldenCSt, goldenCDl⟩
  , fws7Row "fail_closed_bearing_missing_preventive_disclaimer_block"
      ⟨goldenFp, goldenUs, goldenOut, goldenCare, { goldenBear with nonDiagnosticPreventiveDisclaimer := false }, canonicalWave5FleetManifest, goldenRSt, goldenRDl, goldenCSt, goldenCDl⟩
  , fws7Row "fail_closed_studio9_dsp_transmit_capable_block"
      ⟨goldenFp, goldenUs, goldenOut, goldenCare, goldenBear, { canonicalWave5FleetManifest with anyDspTransmitCapable := true }, goldenRSt, goldenRDl, goldenCSt, goldenCDl⟩ ]

def allConformanceRows : List String :=
  fws1Rows ++ fws2Rows ++ fws3Rows ++ fws4Rows ++ fws5Rows ++ fws6Rows ++ fws7Rows

def exportTable : String :=
  "[" ++ ",".intercalate allConformanceRows ++ "]"

def exportFormattedJson : String :=
  "[\n" ++ ",\n".intercalate (allConformanceRows.map (fun r => "  " ++ r)) ++ "\n]\n"

end FrontierWave5ShieldAndOutageBounds

def main (args : List String) : IO Unit := do
  match args with
  | ["--write", outPath] =>
      IO.FS.writeFile outPath FrontierWave5ShieldAndOutageBounds.exportFormattedJson
  | ["--stdout-pretty"] =>
      IO.print FrontierWave5ShieldAndOutageBounds.exportFormattedJson
  | _ =>
      IO.FS.writeFile "formal/frontier_wave5_shield_outage_table.json"
        FrontierWave5ShieldAndOutageBounds.exportFormattedJson

#eval FrontierWave5ShieldAndOutageBounds.exportTable
