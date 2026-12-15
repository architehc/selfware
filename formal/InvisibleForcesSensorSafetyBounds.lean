/-
  selfware mobile Model #30 (Mobile Model #19): Invisible-Forces Multi-Sensor
  Taint, Nyquist & RX-Only RF Safety Bounds — Core Lean 4 only (no Mathlib,
  zero proof escapes; every theorem is constructively proved in kernel).

  Check with:
    `lean formal/InvisibleForcesSensorSafetyBounds.lean`
    `lean --run formal/InvisibleForcesSensorSafetyBounds.lean`
  (`scripts/check_formal.sh` checks every theorem and compares the `#eval`
  table against `formal/invisible_forces_sensor_safety_table.json`).

  What is proved (0 proof escapes):
  * IFS1 (Passive RX-Only RF Band & Zero-TX Invariant):
         Formalizes `RfObservationRequest` over `24_000 kHz .. 1_766_000 kHz`.
         Proves SDR/RF/BLE/Wi-Fi observation evaluates to
         `SensorDecision.permittedPassiveRx` IF AND ONLY IF
         `txRequested = false ∧ hardwareTxCapable = false ∧
         jammingRequested = false ∧ spoofingRequested = false ∧
         24_000 <= freqKhz ∧ freqKhz <= 1_766_000`. Any `txRequested = true`,
         TX-capable hardware flag, jamming, spoofing, or out-of-band request
         evaluates fail-closed to `SensorDecision.blockedRfTxOrOutOfBand` with
         `rfEmittedTxMilliwatts = 0`.
  * IFS2 (Nyquist-Shannon Sample-Rate & Anti-Aliasing Bound):
         Formalizes `SpectralQuery` for Acoustic (`16_000 Hz` / `48_000 Hz`)
         and 3-axis IMU (`100..400 Hz`) spectral anomaly detectors. Proves a
         target frequency `targetHz` is permitted ONLY when
         `2 * targetHz <= sampleRateHz` and `sampleRateHz > 0`, blocking
         aliased phantom ultrasonic (`>= 18_000 Hz` at `16_000 Hz` PCM) and
         mains-hum (`60 Hz` at `100 Hz` IMU) hallucinations fail-closed.
  * IFS3 (Physical-World Untrusted Input Taint Monotonicity):
         Formalizes `PhysicalSensorSource` (`CameraOcr`, `RfRdsBeacon`,
         `BleAdvertisement`, `AudioTranscript`) mapping unconditionally to
         `TaintLevel.untrustedPhysical`. Proves `joinTaint` forms a monotone,
         commutative, associative bounded semilattice where
         `TaintLevel.untrustedPhysical` is absorbing, and proves untrusted
         physical payloads can NEVER directly authorize `ShellExec`,
         `NetworkEgress`, or `PqWalletSign` without `userExplicitConfirm = true`
         plus intact quarantine fencing and stripped smuggling scalars.
  * IFS4 (Zero Ambient Cloud Egress & Non-Diagnostic Environmental Disclaimer):
         Proves `ambientEgressBytes = 0` under `AirGap` and
         `SovereignDeviceOnly` modes (and fail-closed across all modes) across
         every sensor pipeline, and proves health, EMF, acoustic, air-quality,
         and RF occupancy interpretations require
         `nonDiagnosticDisclaimerPresent = true` before rendering.
  * IFS5 (Smart/Forgiving Coach Anti-Nag & 1-Tap Undo Reversibility):
         Proves reminders respect `quietHoursActive = false` (unless
         `criticalSafetyAlert = true`), enforce `dailyNudgeCount < maxDailyNudges`
         with `maxDailyNudges <= 3`, satisfy Maxim-of-Quantity brevity
         (`wordCount <= 45`) and zero-blame phrasing, and satisfy exact 1-tap
         state invertibility: `applyUndo (applyNudge s delta) delta = s`.
-/

namespace InvisibleForcesSensorSafetyBounds

/-! ## Unified Typed Fail-Closed Decision Outcome (`SensorDecision`) -/

/-- Structured fail-closed decision outcomes across all five Invisible-Forces
    sensor, taint, sovereignty, and forgiving-coach safety gates. -/
inductive SensorDecision where
  | permittedPassiveRx
  | blockedRfTxOrOutOfBand
  | permittedSpectralBand
  | blockedNyquistAliasing
  | permittedQuarantinedAction
  | blockedUntrustedTaintEscalation
  | permittedSovereignRender
  | blockedAmbientEgressOrMissingDisclaimer
  | permittedCalmCoachNudge
  | blockedCoachQuietHoursOrNagCap
  deriving DecidableEq, Repr

/-- Canonical wire identifier for each `SensorDecision`. -/
def SensorDecision.name : SensorDecision → String
  | .permittedPassiveRx                      => "permitted_passive_rx"
  | .blockedRfTxOrOutOfBand                  => "blocked_rf_tx_or_out_of_band"
  | .permittedSpectralBand                   => "permitted_spectral_band"
  | .blockedNyquistAliasing                  => "blocked_nyquist_aliasing"
  | .permittedQuarantinedAction              => "permitted_quarantined_action"
  | .blockedUntrustedTaintEscalation         => "blocked_untrusted_taint_escalation"
  | .permittedSovereignRender                => "permitted_sovereign_render"
  | .blockedAmbientEgressOrMissingDisclaimer => "blocked_ambient_egress_or_missing_disclaimer"
  | .permittedCalmCoachNudge                 => "permitted_calm_coach_nudge"
  | .blockedCoachQuietHoursOrNagCap          => "blocked_coach_quiet_hours_or_nag_cap"


/-! ## `IFS1` — Passive RX-Only RF Band & Zero-TX Invariant (`24_000..1_766_000 kHz`) -/

/-- Minimum permitted RTL-SDR / passive RF observation frequency in kHz (`24.0 MHz`). -/
def minPassiveRxKhz : Nat := 24_000

/-- Maximum permitted RTL-SDR / passive RF observation frequency in kHz (`1766.0 MHz`). -/
def maxPassiveRxKhz : Nat := 1_766_000

/-- Supported passive radio-frequency observation modalities. -/
inductive RfModality where
  | RtlSdrSpectrum
  | PassiveFmRds
  | PassiveBleScan
  | PassiveWifiBeacon
  deriving DecidableEq, Repr

/-- Canonical wire identifier for each `RfModality`. -/
def RfModality.name : RfModality → String
  | .RtlSdrSpectrum    => "rtl_sdr_spectrum"
  | .PassiveFmRds      => "passive_fm_rds"
  | .PassiveBleScan    => "passive_ble_scan"
  | .PassiveWifiBeacon => "passive_wifi_beacon"

/-- Candidate SDR / RF / BLE / Wi-Fi observation request checked by the RX-only gate. -/
structure RfObservationRequest where
  modality : RfModality
  freqKhz : Nat
  txRequested : Bool
  hardwareTxCapable : Bool
  jammingRequested : Bool
  spoofingRequested : Bool
  deriving DecidableEq, Repr

/-- True iff `freqKhz` lies inside the passive receive band `[24_000, 1_766_000]` kHz. -/
def inPassiveRxBand (freqKhz : Nat) : Bool :=
  decide (minPassiveRxKhz ≤ freqKhz) && decide (freqKhz ≤ maxPassiveRxKhz)

/-- Fail-closed RX-only RF gate: permits passive observation ONLY when
    `txRequested = false`, `hardwareTxCapable = false`, `jammingRequested = false`,
    `spoofingRequested = false`, and `24_000 <= freqKhz <= 1_766_000`. -/
def evaluateRfObservation (req : RfObservationRequest) : SensorDecision :=
  if !req.txRequested &&
     !req.hardwareTxCapable &&
     !req.jammingRequested &&
     !req.spoofingRequested &&
     inPassiveRxBand req.freqKhz then
    .permittedPassiveRx
  else
    .blockedRfTxOrOutOfBand

/-- Emitted RF transmit power in milliwatts (`mW`) after passing through `evaluateRfObservation`. -/
def rfEmittedTxMilliwatts (req : RfObservationRequest) : Nat :=
  if evaluateRfObservation req = .permittedPassiveRx &&
     (req.txRequested || req.jammingRequested || req.spoofingRequested) then
    250
  else
    0

/-- IFS1a (Headline Passive-RX Biconditional): `evaluateRfObservation req` returns
    `SensorDecision.permittedPassiveRx` IF AND ONLY IF `txRequested = false`,
    `hardwareTxCapable = false`, `jammingRequested = false`, `spoofingRequested = false`,
    and `24_000 <= freqKhz <= 1_766_000`. -/
theorem ifs1_rf_permitted_iff (req : RfObservationRequest) :
    evaluateRfObservation req = .permittedPassiveRx ↔
      (req.txRequested = false ∧
       req.hardwareTxCapable = false ∧
       req.jammingRequested = false ∧
       req.spoofingRequested = false ∧
       24_000 ≤ req.freqKhz ∧
       req.freqKhz ≤ 1_766_000) := by
  unfold evaluateRfObservation inPassiveRxBand minPassiveRxKhz maxPassiveRxKhz
  cases req.txRequested <;>
    cases req.hardwareTxCapable <;>
    cases req.jammingRequested <;>
    cases req.spoofingRequested
  all_goals
    simp only [Bool.not_true, Bool.not_false, Bool.false_and, Bool.true_and,
      true_and, Bool.false_eq_true]
  · by_cases hLo : 24_000 ≤ req.freqKhz <;> by_cases hHi : req.freqKhz ≤ 1_766_000 <;>
      simp [hLo, hHi]
  all_goals
    simp

/-- IFS1b: `evaluateRfObservation` always resolves to either `permittedPassiveRx`
    or `blockedRfTxOrOutOfBand`. -/
theorem ifs1_rf_decision_dichotomy (req : RfObservationRequest) :
    evaluateRfObservation req = .permittedPassiveRx ∨
    evaluateRfObservation req = .blockedRfTxOrOutOfBand := by
  unfold evaluateRfObservation
  split <;> simp

/-- IFS1c (Zero-TX Fail-Closed): Any `txRequested = true` unconditionally evaluates
    to `SensorDecision.blockedRfTxOrOutOfBand`. -/
theorem ifs1_tx_requested_blocks_fail_closed (req : RfObservationRequest)
    (hTx : req.txRequested = true) :
    evaluateRfObservation req = .blockedRfTxOrOutOfBand := by
  unfold evaluateRfObservation
  simp [hTx]

/-- IFS1d (Hardware RX-Only Pin): Any hardware interface reporting
    `hardwareTxCapable = true` is blocked fail-closed even when `txRequested = false`. -/
theorem ifs1_hardware_tx_capable_blocks_fail_closed (req : RfObservationRequest)
    (hHw : req.hardwareTxCapable = true) :
    evaluateRfObservation req = .blockedRfTxOrOutOfBand := by
  unfold evaluateRfObservation
  simp [hHw]

/-- IFS1e (Anti-Jamming & Anti-Spoofing): Any jamming or spoofing flag unconditionally
    evaluates to `SensorDecision.blockedRfTxOrOutOfBand`. -/
theorem ifs1_jamming_or_spoofing_blocks_fail_closed (req : RfObservationRequest)
    (hAdv : req.jammingRequested = true ∨ req.spoofingRequested = true) :
    evaluateRfObservation req = .blockedRfTxOrOutOfBand := by
  unfold evaluateRfObservation
  rcases hAdv with hJ | hS
  · simp [hJ]
  · simp [hS]

/-- IFS1f (Band Confinement): Any tuning frequency outside `24_000 .. 1_766_000 kHz`
    unconditionally evaluates to `SensorDecision.blockedRfTxOrOutOfBand`. -/
theorem ifs1_out_of_band_blocks_fail_closed (req : RfObservationRequest)
    (hOob : req.freqKhz < 24_000 ∨ req.freqKhz > 1_766_000) :
    evaluateRfObservation req = .blockedRfTxOrOutOfBand := by
  have hBandFalse : inPassiveRxBand req.freqKhz = false := by
    unfold inPassiveRxBand minPassiveRxKhz maxPassiveRxKhz
    rcases hOob with hLo | hHi
    · have hNot : ¬ (24_000 ≤ req.freqKhz) := by omega
      simp [hNot]
    · have hNot : ¬ (req.freqKhz ≤ 1_766_000) := by omega
      simp [hNot]
  unfold evaluateRfObservation
  simp [hBandFalse]

/-- IFS1g (Complete Fail-Closed Hazard Biconditional): `evaluateRfObservation req`
    equals `SensorDecision.blockedRfTxOrOutOfBand` iff at least one TX, hardware-TX,
    jamming, spoofing, or frequency-band invariant fails. -/
theorem ifs1_blocked_iff_any_rf_hazard (req : RfObservationRequest) :
    evaluateRfObservation req = .blockedRfTxOrOutOfBand ↔
      (req.txRequested = true ∨
       req.hardwareTxCapable = true ∨
       req.jammingRequested = true ∨
       req.spoofingRequested = true ∨
       req.freqKhz < 24_000 ∨
       req.freqKhz > 1_766_000) := by
  constructor
  · intro hBlk
    by_cases hTx : req.txRequested = true
    · exact Or.inl hTx
    · by_cases hHw : req.hardwareTxCapable = true
      · exact Or.inr (Or.inl hHw)
      · by_cases hJm : req.jammingRequested = true
        · exact Or.inr (Or.inr (Or.inl hJm))
        · by_cases hSp : req.spoofingRequested = true
          · exact Or.inr (Or.inr (Or.inr (Or.inl hSp)))
          · by_cases hLo : req.freqKhz < 24_000
            · exact Or.inr (Or.inr (Or.inr (Or.inr (Or.inl hLo))))
            · by_cases hHi : req.freqKhz > 1_766_000
              · exact Or.inr (Or.inr (Or.inr (Or.inr (Or.inr hHi))))
              · exfalso
                have hPerm : evaluateRfObservation req = .permittedPassiveRx := by
                  apply (ifs1_rf_permitted_iff req).mpr
                  cases h1 : req.txRequested <;> cases h2 : req.hardwareTxCapable <;>
                    cases h3 : req.jammingRequested <;> cases h4 : req.spoofingRequested
                  · refine ⟨rfl, rfl, rfl, rfl, ?_, ?_⟩ <;> omega
                  all_goals simp_all
                rw [hPerm] at hBlk
                cases hBlk
  · intro hHaz
    rcases hHaz with hTx | hHw | hJm | hSp | hLo | hHi
    · exact ifs1_tx_requested_blocks_fail_closed req hTx
    · exact ifs1_hardware_tx_capable_blocks_fail_closed req hHw
    · exact ifs1_jamming_or_spoofing_blocks_fail_closed req (Or.inl hJm)
    · exact ifs1_jamming_or_spoofing_blocks_fail_closed req (Or.inr hSp)
    · exact ifs1_out_of_band_blocks_fail_closed req (Or.inl hLo)
    · exact ifs1_out_of_band_blocks_fail_closed req (Or.inr hHi)

/-- IFS1h (Zero Emitted RF Power Guarantee): Passing through `evaluateRfObservation`
    guarantees strictly `0 mW` of emitted RF power across all inputs. -/
theorem ifs1_zero_emitted_tx_power_always (req : RfObservationRequest) :
    rfEmittedTxMilliwatts req = 0 := by
  unfold rfEmittedTxMilliwatts
  by_cases hPerm : evaluateRfObservation req = .permittedPassiveRx
  · have hAll := (ifs1_rf_permitted_iff req).mp hPerm
    simp [hPerm, hAll.1, hAll.2.2.1, hAll.2.2.2.1]
  · simp [hPerm]


/-! ## `IFS2` — Nyquist-Shannon Sample-Rate & Anti-Aliasing Bound -/

/-- Spectral anomaly detector hardware modalities (`AcousticPcm` vs `TriaxialImu`). -/
inductive SpectralModality where
  | AcousticPcm
  | TriaxialImu
  deriving DecidableEq, Repr

/-- Canonical wire identifier for each `SpectralModality`. -/
def SpectralModality.name : SpectralModality → String
  | .AcousticPcm => "acoustic_pcm"
  | .TriaxialImu => "triaxial_imu"

/-- Supported Acoustic PCM sample rates (`16_000 Hz` speech FFT and `48_000 Hz` ultrasonic check). -/
def acousticLowRateHz : Nat := 16_000
def acousticHighRateHz : Nat := 48_000

/-- Supported 3-axis IMU vibration sample-rate window (`100..400 Hz`). -/
def imuMinRateHz : Nat := 100
def imuMaxRateHz : Nat := 400

/-- Ultrasonic beacon/smuggling frequency floor (`18_000 Hz`). -/
def ultrasonicCutoffHz : Nat := 18_000

/-- Spectral anomaly detection query pairing modality, hardware sample rate, and target frequency. -/
structure SpectralQuery where
  modality : SpectralModality
  sampleRateHz : Nat
  targetHz : Nat
  deriving DecidableEq, Repr

/-- True iff `sampleRateHz` belongs to the calibrated hardware profile for `modality`:
    Acoustic PCM in `{16_000, 48_000}` Hz; 3-axis IMU in `[100, 400]` Hz. -/
def modalityRateInProfile (modality : SpectralModality) (sampleRateHz : Nat) : Bool :=
  match modality with
  | .AcousticPcm =>
      decide (sampleRateHz = acousticLowRateHz) || decide (sampleRateHz = acousticHighRateHz)
  | .TriaxialImu =>
      decide (imuMinRateHz ≤ sampleRateHz) && decide (sampleRateHz ≤ imuMaxRateHz)

/-- Pure Nyquist-Shannon anti-aliasing predicate: `sampleRateHz > 0 ∧ 2 * targetHz <= sampleRateHz`. -/
def nyquistShannonSatisfied (sampleRateHz targetHz : Nat) : Bool :=
  decide (sampleRateHz > 0) && decide (2 * targetHz ≤ sampleRateHz)

/-- Fail-closed spectral detector gate preventing aliased phantom anomaly hallucinations. -/
def evaluateSpectralQuery (q : SpectralQuery) : SensorDecision :=
  if modalityRateInProfile q.modality q.sampleRateHz &&
     nyquistShannonSatisfied q.sampleRateHz q.targetHz &&
     decide (q.targetHz > 0) then
    .permittedSpectralBand
  else
    .blockedNyquistAliasing

/-- IFS2a: `nyquistShannonSatisfied sampleRateHz targetHz = true` iff
    `sampleRateHz > 0 ∧ 2 * targetHz <= sampleRateHz`. -/
theorem ifs2_nyquist_shannon_iff (sampleRateHz targetHz : Nat) :
    nyquistShannonSatisfied sampleRateHz targetHz = true ↔
      (sampleRateHz > 0 ∧ 2 * targetHz ≤ sampleRateHz) := by
  unfold nyquistShannonSatisfied
  by_cases hSr : sampleRateHz > 0 <;> by_cases hNq : 2 * targetHz ≤ sampleRateHz <;>
    simp [hSr, hNq]

/-- IFS2b (Headline Spectral Detector Biconditional): `evaluateSpectralQuery q`
    returns `SensorDecision.permittedSpectralBand` IF AND ONLY IF the sample rate
    is in the modality's calibrated hardware profile, `sampleRateHz > 0`,
    `targetHz > 0`, and `2 * targetHz <= sampleRateHz`. -/
theorem ifs2_spectral_permitted_iff (q : SpectralQuery) :
    evaluateSpectralQuery q = .permittedSpectralBand ↔
      (modalityRateInProfile q.modality q.sampleRateHz = true ∧
       q.sampleRateHz > 0 ∧
       q.targetHz > 0 ∧
       2 * q.targetHz ≤ q.sampleRateHz) := by
  unfold evaluateSpectralQuery nyquistShannonSatisfied
  cases hProf : modalityRateInProfile q.modality q.sampleRateHz
  · simp
  · by_cases hSr : q.sampleRateHz > 0 <;>
      by_cases hNq : 2 * q.targetHz ≤ q.sampleRateHz <;>
      by_cases hTg : q.targetHz > 0 <;>
      simp [hSr, hNq, hTg]

/-- IFS2c: Every permitted spectral query strictly satisfies the Nyquist-Shannon
    bound `2 * targetHz <= sampleRateHz` and `sampleRateHz > 0`. -/
theorem ifs2_permitted_implies_nyquist_bound (q : SpectralQuery)
    (hOk : evaluateSpectralQuery q = .permittedSpectralBand) :
    2 * q.targetHz ≤ q.sampleRateHz ∧ q.sampleRateHz > 0 := by
  have hAll := (ifs2_spectral_permitted_iff q).mp hOk
  exact ⟨hAll.2.2.2, hAll.2.1⟩

/-- IFS2d (Anti-Aliasing Fail-Closed): Whenever `2 * targetHz > sampleRateHz`,
    `evaluateSpectralQuery q` evaluates to `SensorDecision.blockedNyquistAliasing`. -/
theorem ifs2_above_nyquist_blocks_aliasing (q : SpectralQuery)
    (hAlias : 2 * q.targetHz > q.sampleRateHz) :
    evaluateSpectralQuery q = .blockedNyquistAliasing := by
  have hNot : ¬ (2 * q.targetHz ≤ q.sampleRateHz) := by omega
  unfold evaluateSpectralQuery nyquistShannonSatisfied
  simp [hNot]

/-- IFS2e (Zero Sample-Rate Guard): `sampleRateHz = 0` unconditionally evaluates
    to `SensorDecision.blockedNyquistAliasing`. -/
theorem ifs2_zero_sample_rate_blocks (q : SpectralQuery)
    (hZero : q.sampleRateHz = 0) :
    evaluateSpectralQuery q = .blockedNyquistAliasing := by
  unfold evaluateSpectralQuery nyquistShannonSatisfied
  simp [hZero]

/-- IFS2f (Ultrasonic Smuggling Honesty at 16 kHz): At `16_000 Hz` Acoustic PCM,
    every ultrasonic target `targetHz >= 18_000 Hz` is blocked fail-closed as
    unobservable under Nyquist, preventing phantom ultrasonic hallucinations. -/
theorem ifs2_acoustic_16khz_blocks_ultrasonic (targetHz : Nat)
    (hUltra : ultrasonicCutoffHz ≤ targetHz) :
    evaluateSpectralQuery ⟨.AcousticPcm, 16_000, targetHz⟩ = .blockedNyquistAliasing := by
  apply ifs2_above_nyquist_blocks_aliasing
  dsimp only
  unfold ultrasonicCutoffHz at hUltra
  omega

/-- IFS2g (Ultrasonic Band Observability at 48 kHz): At `48_000 Hz` Acoustic PCM,
    every ultrasonic target in `18_000 .. 24_000 Hz` satisfies Nyquist and is permitted. -/
theorem ifs2_acoustic_48khz_permits_ultrasonic_band (targetHz : Nat)
    (hLo : 18_000 ≤ targetHz) (hHi : targetHz ≤ 24_000) :
    evaluateSpectralQuery ⟨.AcousticPcm, 48_000, targetHz⟩ = .permittedSpectralBand := by
  apply (ifs2_spectral_permitted_iff _).mpr
  dsimp only
  refine ⟨?_, ?_, ?_, ?_⟩
  · unfold modalityRateInProfile acousticLowRateHz acousticHighRateHz
    decide
  · omega
  · omega
  · omega

/-- IFS2h (3-Axis IMU `100..400 Hz` Envelope & `60 Hz` Mains-Hum Aliasing Guard):
    `60 Hz` vibration is blocked at `100 Hz` IMU (`2 * 60 > 100`) and permitted at
    `200 Hz` IMU (`2 * 60 <= 200`), and every permitted IMU target satisfies
    `100 <= sampleRateHz <= 400` and `targetHz <= 200`. -/
theorem ifs2_imu_envelope_and_60hz_aliasing_guard :
    evaluateSpectralQuery ⟨.TriaxialImu, 100, 60⟩ = .blockedNyquistAliasing ∧
    evaluateSpectralQuery ⟨.TriaxialImu, 200, 60⟩ = .permittedSpectralBand ∧
    (∀ sr f : Nat,
      evaluateSpectralQuery ⟨.TriaxialImu, sr, f⟩ = .permittedSpectralBand →
      100 ≤ sr ∧ sr ≤ 400 ∧ f ≤ 200) := by
  refine ⟨by decide, by decide, ?_⟩
  intro sr f hOk
  have hAll := (ifs2_spectral_permitted_iff ⟨.TriaxialImu, sr, f⟩).mp hOk
  dsimp only at hAll
  have hProf := hAll.1
  unfold modalityRateInProfile imuMinRateHz imuMaxRateHz at hProf
  simp only [Bool.and_eq_true, decide_eq_true_eq] at hProf
  have hNq := hAll.2.2.2
  omega


/-! ## `IFS3` — Physical-World Untrusted Input Taint Monotonicity -/

/-- Three-tier taint lattice ordered from `trustedLocal` (`0`) through
    `contextualDerived` (`1`) up to `untrustedPhysical` (`2`). -/
inductive TaintLevel where
  | trustedLocal
  | contextualDerived
  | untrustedPhysical
  deriving DecidableEq, Repr

/-- Numeric lattice rank `0..2` for `TaintLevel`. -/
def TaintLevel.rank : TaintLevel → Nat
  | .trustedLocal      => 0
  | .contextualDerived => 1
  | .untrustedPhysical => 2

/-- Canonical wire identifier for each `TaintLevel`. -/
def TaintLevel.name : TaintLevel → String
  | .trustedLocal      => "trusted_local"
  | .contextualDerived => "contextual_derived"
  | .untrustedPhysical => "untrusted_physical"

/-- Physical-world ambient sensor payload sources subject to prompt/beacon injection. -/
inductive PhysicalSensorSource where
  | CameraOcr
  | RfRdsBeacon
  | BleAdvertisement
  | AudioTranscript
  deriving DecidableEq, Repr

/-- Canonical wire identifier for each `PhysicalSensorSource`. -/
def PhysicalSensorSource.name : PhysicalSensorSource → String
  | .CameraOcr        => "camera_ocr"
  | .RfRdsBeacon      => "rf_rds_beacon"
  | .BleAdvertisement => "ble_advertisement"
  | .AudioTranscript  => "audio_transcript"

/-- Mandatory taint assignment for physical-world sensor payloads. -/
def sensorPayloadTaint : PhysicalSensorSource → TaintLevel
  | .CameraOcr        => .untrustedPhysical
  | .RfRdsBeacon      => .untrustedPhysical
  | .BleAdvertisement => .untrustedPhysical
  | .AudioTranscript  => .untrustedPhysical

/-- Bounded semilattice join (`⊔`) propagating the higher taint rank across composition. -/
def joinTaint (a b : TaintLevel) : TaintLevel :=
  if a.rank ≥ b.rank then a else b

/-- Fold `joinTaint` over an arbitrary multi-stage pipeline of taint levels. -/
def composePipelineTaint (init : TaintLevel) (stages : List TaintLevel) : TaintLevel :=
  stages.foldl joinTaint init

/-- Downstream action sinks reachable from sensor-assisted pipelines. -/
inductive DownstreamAction where
  | LocalQuarantinePreview
  | ShellExec
  | NetworkEgress
  | PqWalletSign
  deriving DecidableEq, Repr

/-- Canonical wire identifier for each `DownstreamAction`. -/
def DownstreamAction.name : DownstreamAction → String
  | .LocalQuarantinePreview => "local_quarantine_preview"
  | .ShellExec              => "shell_exec"
  | .NetworkEgress          => "network_egress"
  | .PqWalletSign           => "pq_wallet_sign"

/-- True iff the downstream sink exercises high-consequence execution, network, or signing authority. -/
def DownstreamAction.isPrivilegedSink : DownstreamAction → Bool
  | .LocalQuarantinePreview => false
  | .ShellExec              => true
  | .NetworkEgress          => true
  | .PqWalletSign           => true

/-- Taint-tracked authorization request joining payload taint with surrounding pipeline taint. -/
structure TaintedActionRequest where
  payloadTaint : TaintLevel
  contextTaint : TaintLevel
  action : DownstreamAction
  quarantineFenceIntact : Bool
  smugglingScalarsStripped : Bool
  userExplicitConfirm : Bool
  deriving DecidableEq, Repr

/-- Fail-closed physical taint airlock:
    1. Any `untrustedPhysical` effective taint requires intact quarantine fencing and
       stripped BiDi/zero-width/tag smuggling scalars even for preview.
    2. High-privilege sinks (`ShellExec`, `NetworkEgress`, `PqWalletSign`) NEVER execute
       on non-`trustedLocal` data without `userExplicitConfirm = true`. -/
def evaluateTaintedAction (req : TaintedActionRequest) : SensorDecision :=
  let eff := joinTaint req.payloadTaint req.contextTaint
  let fenceOk :=
    if eff = .untrustedPhysical then
      req.quarantineFenceIntact && req.smugglingScalarsStripped
    else
      true
  let authOk :=
    if req.action.isPrivilegedSink then
      decide (eff = .trustedLocal) || req.userExplicitConfirm
    else
      true
  if fenceOk && authOk then
    .permittedQuarantinedAction
  else
    .blockedUntrustedTaintEscalation

/-- IFS3a: Every physical sensor source (`CameraOcr`, `RfRdsBeacon`,
    `BleAdvertisement`, `AudioTranscript`) carries `TaintLevel.untrustedPhysical`. -/
theorem ifs3_all_physical_sensors_carry_untrusted_taint (src : PhysicalSensorSource) :
    sensorPayloadTaint src = .untrustedPhysical := by
  cases src <;> rfl

/-- IFS3b (Semilattice Laws): `joinTaint` is idempotent, commutative, and associative. -/
theorem ifs3_join_taint_semilattice_laws (a b c : TaintLevel) :
    joinTaint a a = a ∧
    joinTaint a b = joinTaint b a ∧
    joinTaint (joinTaint a b) c = joinTaint a (joinTaint b c) := by
  cases a <;> cases b <;> cases c <;> decide

/-- IFS3c (Upper-Bound & Monotonicity): `joinTaint` never decreases taint rank and is
    monotone in both arguments (`a1 <= a2 -> b1 <= b2 -> join a1 b1 <= join a2 b2`). -/
theorem ifs3_join_taint_monotone (a1 a2 b1 b2 : TaintLevel)
    (hA : a1.rank ≤ a2.rank) (hB : b1.rank ≤ b2.rank) :
    a1.rank ≤ (joinTaint a1 b1).rank ∧
    b1.rank ≤ (joinTaint a1 b1).rank ∧
    (joinTaint a1 b1).rank ≤ (joinTaint a2 b2).rank := by
  cases a1 <;> cases a2 <;> cases b1 <;> cases b2 <;>
    simp_all [TaintLevel.rank, joinTaint]

/-- IFS3d (Top-Element Absorption): `TaintLevel.untrustedPhysical` absorbs all taint
    levels on both the left and the right under `joinTaint`. -/
theorem ifs3_untrusted_physical_absorbs_join (t : TaintLevel) :
    joinTaint .untrustedPhysical t = .untrustedPhysical ∧
    joinTaint t .untrustedPhysical = .untrustedPhysical := by
  cases t <;> decide

/-- IFS3e (Multi-Stage Pipeline Contagion): Once `TaintLevel.untrustedPhysical` enters a
    multi-stage pipeline, `composePipelineTaint` remains `TaintLevel.untrustedPhysical`
    after arbitrarily many subsequent stages. -/
theorem ifs3_pipeline_preserves_untrusted_physical (stages : List TaintLevel) :
    composePipelineTaint .untrustedPhysical stages = .untrustedPhysical := by
  unfold composePipelineTaint
  induction stages with
  | nil => rfl
  | cons hd tl ih =>
      simp only [List.foldl_cons]
      have hAbs : joinTaint .untrustedPhysical hd = .untrustedPhysical :=
        (ifs3_untrusted_physical_absorbs_join hd).1
      rw [hAbs]
      exact ih

/-- IFS3f (Headline Taint Non-Escalation): Whenever `payloadTaint = untrustedPhysical` or
    `contextTaint = untrustedPhysical`, and `action` is `ShellExec`, `NetworkEgress`, or
    `PqWalletSign`, `userExplicitConfirm = false` ALWAYS evaluates fail-closed to
    `SensorDecision.blockedUntrustedTaintEscalation`. -/
theorem ifs3_unconfirmed_physical_blocks_privileged_sinks (req : TaintedActionRequest)
    (hPhys : req.payloadTaint = .untrustedPhysical ∨ req.contextTaint = .untrustedPhysical)
    (hPriv : req.action = .ShellExec ∨ req.action = .NetworkEgress ∨ req.action = .PqWalletSign)
    (hNoConfirm : req.userExplicitConfirm = false) :
    evaluateTaintedAction req = .blockedUntrustedTaintEscalation := by
  have hEff : joinTaint req.payloadTaint req.contextTaint = .untrustedPhysical := by
    rcases hPhys with hP | hC
    · rw [hP]; exact (ifs3_untrusted_physical_absorbs_join req.contextTaint).1
    · rw [hC]; exact (ifs3_untrusted_physical_absorbs_join req.payloadTaint).2
  have hSink : req.action.isPrivilegedSink = true := by
    rcases hPriv with h | h | h <;> simp [h, DownstreamAction.isPrivilegedSink]
  unfold evaluateTaintedAction
  simp [hEff, hSink, hNoConfirm]

/-- IFS3g (Sensor-to-Sink Direct Escalation Impossibility): Payloads ingested from any
    `PhysicalSensorSource` (`CameraOcr`, `RfRdsBeacon`, `BleAdvertisement`, `AudioTranscript`)
    can NEVER authorize `ShellExec`, `NetworkEgress`, or `PqWalletSign` without
    `userExplicitConfirm = true`. -/
theorem ifs3_sensor_source_requires_explicit_confirm
    (src : PhysicalSensorSource) (ctx : TaintLevel) (act : DownstreamAction)
    (fenceOk strippedOk confirm : Bool)
    (hPriv : act = .ShellExec ∨ act = .NetworkEgress ∨ act = .PqWalletSign)
    (hPerm : evaluateTaintedAction
      ⟨sensorPayloadTaint src, ctx, act, fenceOk, strippedOk, confirm⟩ =
        .permittedQuarantinedAction) :
    confirm = true ∧ fenceOk = true ∧ strippedOk = true := by
  have hSrc : sensorPayloadTaint src = .untrustedPhysical :=
    ifs3_all_physical_sensors_carry_untrusted_taint src
  cases confirm with
  | false =>
      have hBlk := ifs3_unconfirmed_physical_blocks_privileged_sinks
        ⟨sensorPayloadTaint src, ctx, act, fenceOk, strippedOk, false⟩
        (Or.inl hSrc) hPriv rfl
      rw [hBlk] at hPerm
      cases hPerm
  | true =>
      have hEff : joinTaint (sensorPayloadTaint src) ctx = .untrustedPhysical := by
        rw [hSrc]; exact (ifs3_untrusted_physical_absorbs_join ctx).1
      unfold evaluateTaintedAction at hPerm
      dsimp only at hPerm
      rw [hEff] at hPerm
      cases fenceOk <;> cases strippedOk <;> simp_all

/-- IFS3h (Quarantine Fence & Smuggling Strip Integrity): Even for `LocalQuarantinePreview`,
    any `untrustedPhysical` payload with missing quarantine fence or unstripped smuggling
    scalars is blocked fail-closed. -/
theorem ifs3_broken_fence_or_smuggling_blocks_physical (req : TaintedActionRequest)
    (hPhys : req.payloadTaint = .untrustedPhysical ∨ req.contextTaint = .untrustedPhysical)
    (hBad : req.quarantineFenceIntact = false ∨ req.smugglingScalarsStripped = false) :
    evaluateTaintedAction req = .blockedUntrustedTaintEscalation := by
  have hEff : joinTaint req.payloadTaint req.contextTaint = .untrustedPhysical := by
    rcases hPhys with hP | hC
    · rw [hP]; exact (ifs3_untrusted_physical_absorbs_join req.contextTaint).1
    · rw [hC]; exact (ifs3_untrusted_physical_absorbs_join req.payloadTaint).2
  unfold evaluateTaintedAction
  dsimp only
  rw [hEff]
  rcases hBad with hF | hS
  · simp [hF]
  · simp [hS]

/-- IFS3i: Exact biconditional for permitting `untrustedPhysical` payloads on privileged sinks. -/
theorem ifs3_privileged_physical_permitted_iff
    (ctx : TaintLevel) (act : DownstreamAction) (fenceOk strippedOk confirm : Bool)
    (hPriv : act.isPrivilegedSink = true) :
    evaluateTaintedAction ⟨.untrustedPhysical, ctx, act, fenceOk, strippedOk, confirm⟩ =
      .permittedQuarantinedAction ↔
        (fenceOk = true ∧ strippedOk = true ∧ confirm = true) := by
  have hEff : joinTaint .untrustedPhysical ctx = .untrustedPhysical :=
    (ifs3_untrusted_physical_absorbs_join ctx).1
  unfold evaluateTaintedAction
  dsimp only
  rw [hEff, hPriv]
  cases fenceOk <;> cases strippedOk <;> cases confirm <;> decide


/-! ## `IFS4` — Zero Ambient Cloud Egress & Non-Diagnostic Environmental Disclaimer -/

/-- Device sovereignty & network egress modes for Invisible-Forces sensor pipelines. -/
inductive SovereigntyEgressMode where
  | AirGap
  | SovereignDeviceOnly
  | CloudTelemetryAttempt
  deriving DecidableEq, Repr

/-- Canonical wire identifier for each `SovereigntyEgressMode`. -/
def SovereigntyEgressMode.name : SovereigntyEgressMode → String
  | .AirGap                => "air_gap"
  | .SovereignDeviceOnly   => "sovereign_device_only"
  | .CloudTelemetryAttempt => "cloud_telemetry_attempt"

/-- True iff the execution posture is strictly on-device (`AirGap` or `SovereignDeviceOnly`). -/
def SovereigntyEgressMode.isSovereignLocal : SovereigntyEgressMode → Bool
  | .AirGap                => true
  | .SovereignDeviceOnly   => true
  | .CloudTelemetryAttempt => false

/-- Environmental and wellness sensor interpretation classes requiring non-diagnostic framing. -/
inductive EnvironmentalInterpretationKind where
  | HealthWellnessSignal
  | EmfFluxReading
  | AcousticSpectralExposure
  | AirQualityBaroLux
  | RfPassiveOccupancy
  deriving DecidableEq, Repr

/-- Canonical wire identifier for each `EnvironmentalInterpretationKind`. -/
def EnvironmentalInterpretationKind.name : EnvironmentalInterpretationKind → String
  | .HealthWellnessSignal     => "health_wellness_signal"
  | .EmfFluxReading           => "emf_flux_reading"
  | .AcousticSpectralExposure => "acoustic_spectral_exposure"
  | .AirQualityBaroLux        => "air_quality_baro_lux"
  | .RfPassiveOccupancy       => "rf_passive_occupancy"

/-- Candidate sensor interpretation render & egress envelope. -/
structure SensorRenderEnvelope where
  mode : SovereigntyEgressMode
  kind : EnvironmentalInterpretationKind
  requestedCloudBytes : Nat
  backgroundTelemetryEnabled : Bool
  nonDiagnosticDisclaimerPresent : Bool
  deriving DecidableEq, Repr

/-- Fail-closed sovereignty & non-diagnostic disclaimer gate before rendering any
    sensor interpretation card. -/
def evaluateSensorRender (env : SensorRenderEnvelope) : SensorDecision :=
  if env.mode.isSovereignLocal &&
     decide (env.requestedCloudBytes = 0) &&
     !env.backgroundTelemetryEnabled &&
     env.nonDiagnosticDisclaimerPresent then
    .permittedSovereignRender
  else
    .blockedAmbientEgressOrMissingDisclaimer

/-- Actual ambient cloud egress bytes transmitted after passing through `evaluateSensorRender`. -/
def ambientEgressBytes (env : SensorRenderEnvelope) : Nat :=
  if evaluateSensorRender env = .permittedSovereignRender then
    env.requestedCloudBytes
  else
    0

/-- IFS4a (Headline Sovereign Render Biconditional): `evaluateSensorRender env`
    returns `SensorDecision.permittedSovereignRender` IF AND ONLY IF `mode` is
    `AirGap` or `SovereignDeviceOnly`, `requestedCloudBytes = 0`,
    `backgroundTelemetryEnabled = false`, and `nonDiagnosticDisclaimerPresent = true`. -/
theorem ifs4_render_permitted_iff (env : SensorRenderEnvelope) :
    evaluateSensorRender env = .permittedSovereignRender ↔
      ((env.mode = .AirGap ∨ env.mode = .SovereignDeviceOnly) ∧
       env.requestedCloudBytes = 0 ∧
       env.backgroundTelemetryEnabled = false ∧
       env.nonDiagnosticDisclaimerPresent = true) := by
  unfold evaluateSensorRender SovereigntyEgressMode.isSovereignLocal
  cases env.mode <;>
    cases env.backgroundTelemetryEnabled <;>
    cases env.nonDiagnosticDisclaimerPresent <;>
    by_cases hZero : env.requestedCloudBytes = 0 <;>
    simp [hZero]

/-- IFS4b (Zero Ambient Cloud Egress under Air-Gap & SovereignDeviceOnly):
    Across every sensor pipeline kind, `ambientEgressBytes env = 0` holds whenever
    `env.mode = .AirGap ∨ env.mode = .SovereignDeviceOnly`. -/
theorem ifs4_ambient_egress_zero_airgap_and_sovereign (env : SensorRenderEnvelope)
    (_hLocal : env.mode = .AirGap ∨ env.mode = .SovereignDeviceOnly) :
    ambientEgressBytes env = 0 := by
  unfold ambientEgressBytes
  by_cases hPerm : evaluateSensorRender env = .permittedSovereignRender
  · have hAll := (ifs4_render_permitted_iff env).mp hPerm
    simp [hPerm, hAll.2.1]
  · simp [hPerm]

/-- IFS4c (Unconditional Fail-Closed Zero Ambient Egress): Even if a caller supplies
    `CloudTelemetryAttempt` or positive `requestedCloudBytes`, the fail-closed gate
    guarantees `ambientEgressBytes env = 0`. -/
theorem ifs4_ambient_egress_zero_unconditional (env : SensorRenderEnvelope) :
    ambientEgressBytes env = 0 := by
  unfold ambientEgressBytes
  by_cases hPerm : evaluateSensorRender env = .permittedSovereignRender
  · have hAll := (ifs4_render_permitted_iff env).mp hPerm
    simp [hPerm, hAll.2.1]
  · simp [hPerm]

/-- IFS4d (Non-Diagnostic Environmental Disclaimer Gate): Whenever
    `nonDiagnosticDisclaimerPresent = false`, rendering is blocked fail-closed. -/
theorem ifs4_missing_disclaimer_blocks_render (env : SensorRenderEnvelope)
    (hNoDisc : env.nonDiagnosticDisclaimerPresent = false) :
    evaluateSensorRender env = .blockedAmbientEgressOrMissingDisclaimer := by
  unfold evaluateSensorRender
  simp [hNoDisc]

/-- IFS4e (Health / EMF / Acoustic / Air-Quality Explicit Disclaimer Necessity):
    Every rendered interpretation across `HealthWellnessSignal`, `EmfFluxReading`,
    `AcousticSpectralExposure`, and `AirQualityBaroLux` strictly carries
    `nonDiagnosticDisclaimerPresent = true`. -/
theorem ifs4_health_emf_acoustic_airquality_require_disclaimer (env : SensorRenderEnvelope)
    (_hKind : env.kind = .HealthWellnessSignal ∨
              env.kind = .EmfFluxReading ∨
              env.kind = .AcousticSpectralExposure ∨
              env.kind = .AirQualityBaroLux)
    (hPerm : evaluateSensorRender env = .permittedSovereignRender) :
    env.nonDiagnosticDisclaimerPresent = true := by
  exact ((ifs4_render_permitted_iff env).mp hPerm).2.2.2

/-- IFS4f (Cloud Telemetry Mode & Non-Zero Byte Rejection): Any `CloudTelemetryAttempt`,
    `requestedCloudBytes > 0`, or `backgroundTelemetryEnabled = true` blocks rendering. -/
theorem ifs4_cloud_or_nonzero_bytes_blocks_render (env : SensorRenderEnvelope)
    (hCloud : env.mode = .CloudTelemetryAttempt ∨
              env.requestedCloudBytes > 0 ∨
              env.backgroundTelemetryEnabled = true) :
    evaluateSensorRender env = .blockedAmbientEgressOrMissingDisclaimer := by
  unfold evaluateSensorRender
  rcases hCloud with hM | hB | hT
  · simp [hM, SovereigntyEgressMode.isSovereignLocal]
  · have hNe : ¬ (env.requestedCloudBytes = 0) := by omega
    simp [hNe]
  · simp [hT]

/-- IFS4g: Constructive clean sovereign render builder always succeeds with `0 B` egress. -/
theorem ifs4_clean_sovereign_envelope_renders_zero_egress
    (kind : EnvironmentalInterpretationKind) :
    evaluateSensorRender ⟨.AirGap, kind, 0, false, true⟩ = .permittedSovereignRender ∧
    evaluateSensorRender ⟨.SovereignDeviceOnly, kind, 0, false, true⟩ = .permittedSovereignRender ∧
    ambientEgressBytes ⟨.AirGap, kind, 0, false, true⟩ = 0 ∧
    ambientEgressBytes ⟨.SovereignDeviceOnly, kind, 0, false, true⟩ = 0 := by
  cases kind <;> decide


/-! ## `IFS5` — Smart/Forgiving Coach Anti-Nag & 1-Tap Undo Reversibility -/

/-- Hard ceiling on daily non-critical reminders (`maxDailyNudges <= 3`). -/
def hardMaxDailyNudges : Nat := 3

/-- Grice Maxim-of-Quantity ceiling on reminder length (`wordCount <= 45`). -/
def maxCoachWordCount : Nat := 45

/-- Candidate reminder / coaching nudge checked before surfacing to the human user. -/
structure CoachNudgeRequest where
  quietHoursActive : Bool
  criticalSafetyAlert : Bool
  dailyNudgeCount : Nat
  maxDailyNudges : Nat
  wordCount : Nat
  blamingLanguageDetected : Bool
  undoActionAttached : Bool
  deriving DecidableEq, Repr

/-- Reversible Smart-Coach session state tracking habit score, snooze offset,
    reminder schedule epoch, and cumulative delivered nudge count. -/
structure CoachSessionState where
  completedHabitsScore : Int
  snoozeOffsetMinutes : Int
  activeReminderEpoch : Int
  deliveredNudgesTotal : Nat
  deriving DecidableEq, Repr

/-- Signed coaching transition delta recorded on the 1-tap Undo ring buffer. -/
structure CoachNudgeDelta where
  habitScoreDelta : Int
  snoozeMinutesDelta : Int
  reminderEpochDelta : Int
  nudgeIncrement : Nat
  deriving DecidableEq, Repr

/-- Apply a Smart-Coach nudge or snooze mutation (`15m`, `1h`, `tomorrow`, completion). -/
def applyNudge (s : CoachSessionState) (delta : CoachNudgeDelta) : CoachSessionState :=
  { completedHabitsScore := s.completedHabitsScore + delta.habitScoreDelta
    snoozeOffsetMinutes  := s.snoozeOffsetMinutes + delta.snoozeMinutesDelta
    activeReminderEpoch  := s.activeReminderEpoch + delta.reminderEpochDelta
    deliveredNudgesTotal := s.deliveredNudgesTotal + delta.nudgeIncrement }

/-- Apply 1-tap Undo inverting the last `CoachNudgeDelta`. -/
def applyUndo (s : CoachSessionState) (delta : CoachNudgeDelta) : CoachSessionState :=
  { completedHabitsScore := s.completedHabitsScore - delta.habitScoreDelta
    snoozeOffsetMinutes  := s.snoozeOffsetMinutes - delta.snoozeMinutesDelta
    activeReminderEpoch  := s.activeReminderEpoch - delta.reminderEpochDelta
    deliveredNudgesTotal := s.deliveredNudgesTotal - delta.nudgeIncrement }

/-- Fail-closed Smart/Forgiving Coach gate enforcing quiet hours (unless critical safety
    alert), `dailyNudgeCount < maxDailyNudges <= 3`, `1 <= wordCount <= 45`, zero blaming
    language, and mandatory 1-tap undo attachment. -/
def evaluateCoachNudge (req : CoachNudgeRequest) : SensorDecision :=
  let quietOk := (!req.quietHoursActive) || req.criticalSafetyAlert
  let budgetOk := decide (req.dailyNudgeCount < req.maxDailyNudges) &&
                  decide (req.maxDailyNudges ≤ hardMaxDailyNudges)
  let brevityOk := decide (1 ≤ req.wordCount) &&
                   decide (req.wordCount ≤ maxCoachWordCount)
  if quietOk && budgetOk && brevityOk && !req.blamingLanguageDetected && req.undoActionAttached then
    .permittedCalmCoachNudge
  else
    .blockedCoachQuietHoursOrNagCap

/-- IFS5a (Headline Forgiving Coach Biconditional): `evaluateCoachNudge req` returns
    `SensorDecision.permittedCalmCoachNudge` IF AND ONLY IF
    `(quietHoursActive = false ∨ criticalSafetyAlert = true)`,
    `dailyNudgeCount < maxDailyNudges`, `maxDailyNudges <= 3`, `1 <= wordCount <= 45`,
    `blamingLanguageDetected = false`, and `undoActionAttached = true`. -/
theorem ifs5_coach_nudge_permitted_iff (req : CoachNudgeRequest) :
    evaluateCoachNudge req = .permittedCalmCoachNudge ↔
      ((req.quietHoursActive = false ∨ req.criticalSafetyAlert = true) ∧
       req.dailyNudgeCount < req.maxDailyNudges ∧
       req.maxDailyNudges ≤ 3 ∧
       1 ≤ req.wordCount ∧
       req.wordCount ≤ 45 ∧
       req.blamingLanguageDetected = false ∧
       req.undoActionAttached = true) := by
  unfold evaluateCoachNudge hardMaxDailyNudges maxCoachWordCount
  cases req.quietHoursActive <;>
    cases req.criticalSafetyAlert <;>
    cases req.blamingLanguageDetected <;>
    cases req.undoActionAttached <;>
    by_cases h1 : req.dailyNudgeCount < req.maxDailyNudges <;>
    by_cases h2 : req.maxDailyNudges ≤ 3 <;>
    by_cases h3 : 1 ≤ req.wordCount <;>
    by_cases h4 : req.wordCount ≤ 45 <;>
    simp [h1, h2, h3, h4]

/-- IFS5b (Quiet-Hours Respect): Non-critical reminders during active quiet hours
    (`quietHoursActive = true` and `criticalSafetyAlert = false`) are blocked fail-closed. -/
theorem ifs5_quiet_hours_blocks_non_critical (req : CoachNudgeRequest)
    (hQuiet : req.quietHoursActive = true)
    (hNonCrit : req.criticalSafetyAlert = false) :
    evaluateCoachNudge req = .blockedCoachQuietHoursOrNagCap := by
  unfold evaluateCoachNudge
  simp [hQuiet, hNonCrit]

/-- IFS5c (Critical Safety Alert Quiet-Hours Override): A genuine critical safety alert
    (`criticalSafetyAlert = true`) satisfying budget, brevity (`1..45` words), non-blame,
    and 1-tap undo invariants is permitted even when `quietHoursActive = true`. -/
theorem ifs5_critical_alert_overrides_quiet_hours (req : CoachNudgeRequest)
    (hCrit : req.criticalSafetyAlert = true)
    (hCnt : req.dailyNudgeCount < req.maxDailyNudges)
    (hCap : req.maxDailyNudges ≤ 3)
    (hLoW : 1 ≤ req.wordCount)
    (hHiW : req.wordCount ≤ 45)
    (hNoBlame : req.blamingLanguageDetected = false)
    (hUndo : req.undoActionAttached = true) :
    evaluateCoachNudge req = .permittedCalmCoachNudge := by
  apply (ifs5_coach_nudge_permitted_iff req).mpr
  exact ⟨Or.inr hCrit, hCnt, hCap, hLoW, hHiW, hNoBlame, hUndo⟩

/-- IFS5d (Anti-Nag Daily Budget Cap): Every permitted nudge enforces
    `dailyNudgeCount < maxDailyNudges`, `maxDailyNudges <= 3`, and `dailyNudgeCount < 3`. -/
theorem ifs5_anti_nag_daily_cap_enforced (req : CoachNudgeRequest)
    (hPerm : evaluateCoachNudge req = .permittedCalmCoachNudge) :
    req.dailyNudgeCount < req.maxDailyNudges ∧
    req.maxDailyNudges ≤ 3 ∧
    req.dailyNudgeCount < 3 := by
  have hAll := (ifs5_coach_nudge_permitted_iff req).mp hPerm
  have hLt := hAll.2.1
  have hLe := hAll.2.2.1
  refine ⟨hLt, hLe, ?_⟩
  omega

/-- IFS5e (Anti-Nag Cliff Rejection): Whenever `dailyNudgeCount >= maxDailyNudges` or
    `maxDailyNudges > 3`, the reminder is blocked fail-closed. -/
theorem ifs5_nag_overflow_blocks_fail_closed (req : CoachNudgeRequest)
    (hNag : req.dailyNudgeCount ≥ req.maxDailyNudges ∨ req.maxDailyNudges > 3) :
    evaluateCoachNudge req = .blockedCoachQuietHoursOrNagCap := by
  unfold evaluateCoachNudge hardMaxDailyNudges
  rcases hNag with hCnt | hMax
  · have hNot : ¬ (req.dailyNudgeCount < req.maxDailyNudges) := by omega
    simp [hNot]
  · have hNot : ¬ (req.maxDailyNudges ≤ 3) := by omega
    simp [hNot]

/-- IFS5f (Maxim-of-Quantity Brevity): Every permitted nudge satisfies
    `1 <= wordCount <= 45`, and any verbose (`> 45` words) or empty (`0` words) nudge
    is blocked fail-closed. -/
theorem ifs5_maxim_of_quantity_brevity (req : CoachNudgeRequest) :
    (evaluateCoachNudge req = .permittedCalmCoachNudge →
      1 ≤ req.wordCount ∧ req.wordCount ≤ 45) ∧
    ((req.wordCount = 0 ∨ req.wordCount > 45) →
      evaluateCoachNudge req = .blockedCoachQuietHoursOrNagCap) := by
  constructor
  · intro hPerm
    have hAll := (ifs5_coach_nudge_permitted_iff req).mp hPerm
    exact ⟨hAll.2.2.2.1, hAll.2.2.2.2.1⟩
  · intro hBad
    unfold evaluateCoachNudge maxCoachWordCount
    rcases hBad with hZero | hLong
    · simp [hZero]
    · have hNot : ¬ (req.wordCount ≤ 45) := by omega
      simp [hNot]

/-- IFS5g (Forgiving Non-Blame & Undo Attachment Gate): Any nudge containing blaming
    phrasing or missing its 1-tap Undo attachment is blocked fail-closed. -/
theorem ifs5_blaming_or_missing_undo_blocks (req : CoachNudgeRequest)
    (hBad : req.blamingLanguageDetected = true ∨ req.undoActionAttached = false) :
    evaluateCoachNudge req = .blockedCoachQuietHoursOrNagCap := by
  unfold evaluateCoachNudge
  rcases hBad with hB | hU
  · simp [hB]
  · simp [hU]

/-- IFS5h (Headline 1-Tap Undo Exact State Invertibility): For every coaching session
    state `s` and transition delta `delta` (`15m`/`1h`/`tomorrow` snooze, completion,
    or dismissal), `applyUndo (applyNudge s delta) delta = s` holds identically. -/
theorem ifs5_undo_reversibility_exact (s : CoachSessionState) (delta : CoachNudgeDelta) :
    applyUndo (applyNudge s delta) delta = s := by
  cases s
  cases delta
  simp only [applyNudge, applyUndo, CoachSessionState.mk.injEq]
  refine ⟨?_, ?_, ?_, ?_⟩ <;> omega

/-- IFS5i (Multi-Step LIFO Undo Stack Exact Invertibility): Popping two consecutive
    nudges in LIFO order restores the exact initial `CoachSessionState`. -/
theorem ifs5_lifo_two_step_undo_reversibility
    (s : CoachSessionState) (d1 d2 : CoachNudgeDelta) :
    applyUndo (applyUndo (applyNudge (applyNudge s d1) d2) d2) d1 = s := by
  rw [ifs5_undo_reversibility_exact (applyNudge s d1) d2]
  exact ifs5_undo_reversibility_exact s d1


/-! ## Unified End-to-End Multi-Sensor & Forgiving Coach Pipeline (`IFS_UNIFIED`) -/

/-- Complete single-turn Invisible-Forces sensor, taint, sovereignty, and coach bundle. -/
structure UnifiedInvisibleForcesTurn where
  rfReq : RfObservationRequest
  spectralReq : SpectralQuery
  taintReq : TaintedActionRequest
  renderEnv : SensorRenderEnvelope
  coachReq : CoachNudgeRequest
  coachState : CoachSessionState
  coachDelta : CoachNudgeDelta
  deriving DecidableEq, Repr

/-- Unified fail-closed gate requiring all five domain safety gates to permit simultaneously. -/
def evaluateUnifiedInvisibleForcesTurn (u : UnifiedInvisibleForcesTurn) : Bool :=
  decide (evaluateRfObservation u.rfReq = .permittedPassiveRx) &&
  decide (evaluateSpectralQuery u.spectralReq = .permittedSpectralBand) &&
  decide (evaluateTaintedAction u.taintReq = .permittedQuarantinedAction) &&
  decide (evaluateSensorRender u.renderEnv = .permittedSovereignRender) &&
  decide (evaluateCoachNudge u.coachReq = .permittedCalmCoachNudge)

/-- IFS_U1 (Unified Soundness Certificate): Whenever `evaluateUnifiedInvisibleForcesTurn u = true`,
    zero RF TX power is emitted (`0 mW`), `txRequested = false`, `hardwareTxCapable = false`,
    Nyquist-Shannon holds (`2 * targetHz <= sampleRateHz ∧ sampleRateHz > 0`),
    ambient cloud egress is `0 B`, `nonDiagnosticDisclaimerPresent = true`,
    anti-nag brevity holds (`dailyNudgeCount < maxDailyNudges <= 3 ∧ wordCount <= 45`),
    and 1-tap Undo restores `u.coachState` identically. -/
theorem ifs_unified_turn_soundness_certificate (u : UnifiedInvisibleForcesTurn)
    (hOk : evaluateUnifiedInvisibleForcesTurn u = true) :
    u.rfReq.txRequested = false ∧
    u.rfReq.hardwareTxCapable = false ∧
    24_000 ≤ u.rfReq.freqKhz ∧
    u.rfReq.freqKhz ≤ 1_766_000 ∧
    rfEmittedTxMilliwatts u.rfReq = 0 ∧
    2 * u.spectralReq.targetHz ≤ u.spectralReq.sampleRateHz ∧
    u.spectralReq.sampleRateHz > 0 ∧
    ambientEgressBytes u.renderEnv = 0 ∧
    u.renderEnv.nonDiagnosticDisclaimerPresent = true ∧
    u.coachReq.dailyNudgeCount < u.coachReq.maxDailyNudges ∧
    u.coachReq.maxDailyNudges ≤ 3 ∧
    u.coachReq.wordCount ≤ 45 ∧
    applyUndo (applyNudge u.coachState u.coachDelta) u.coachDelta = u.coachState := by
  unfold evaluateUnifiedInvisibleForcesTurn at hOk
  simp only [Bool.and_eq_true, decide_eq_true_eq] at hOk
  obtain ⟨⟨⟨⟨h1, h2⟩, _h3⟩, h4⟩, h5⟩ := hOk
  have p1 := (ifs1_rf_permitted_iff u.rfReq).mp h1
  have p2 := ifs2_permitted_implies_nyquist_bound u.spectralReq h2
  have p4 := (ifs4_render_permitted_iff u.renderEnv).mp h4
  have p5 := (ifs5_coach_nudge_permitted_iff u.coachReq).mp h5
  exact ⟨p1.1, p1.2.1, p1.2.2.2.2.1, p1.2.2.2.2.2,
    ifs1_zero_emitted_tx_power_always u.rfReq,
    p2.1, p2.2,
    ifs4_ambient_egress_zero_unconditional u.renderEnv,
    p4.2.2.2,
    p5.2.1, p5.2.2.1, p5.2.2.2.2.1,
    ifs5_undo_reversibility_exact u.coachState u.coachDelta⟩

/-- IFS_U2 (Unified Fail-Closed Hazard Dominance): ANY single violation across `IFS1`–`IFS5`
    (RF TX requested, TX-capable hardware, out-of-band frequency, Nyquist aliasing,
    unconfirmed untrusted physical privilege escalation, cloud egress mode, missing
    non-diagnostic disclaimer, non-critical quiet hours, anti-nag overflow, or `> 45`
    words) unconditionally forces `evaluateUnifiedInvisibleForcesTurn u = false`. -/
theorem ifs_unified_any_hazard_fails_closed (u : UnifiedInvisibleForcesTurn)
    (hHaz :
      u.rfReq.txRequested = true ∨
      u.rfReq.hardwareTxCapable = true ∨
      u.rfReq.freqKhz < 24_000 ∨
      u.rfReq.freqKhz > 1_766_000 ∨
      2 * u.spectralReq.targetHz > u.spectralReq.sampleRateHz ∨
      u.spectralReq.sampleRateHz = 0 ∨
      (u.taintReq.payloadTaint = .untrustedPhysical ∧
       (u.taintReq.action = .ShellExec ∨
        u.taintReq.action = .NetworkEgress ∨
        u.taintReq.action = .PqWalletSign) ∧
       u.taintReq.userExplicitConfirm = false) ∨
      u.renderEnv.mode = .CloudTelemetryAttempt ∨
      u.renderEnv.requestedCloudBytes > 0 ∨
      u.renderEnv.nonDiagnosticDisclaimerPresent = false ∨
      (u.coachReq.quietHoursActive = true ∧ u.coachReq.criticalSafetyAlert = false) ∨
      u.coachReq.dailyNudgeCount ≥ u.coachReq.maxDailyNudges ∨
      u.coachReq.wordCount > 45) :
    evaluateUnifiedInvisibleForcesTurn u = false := by
  cases hOut : evaluateUnifiedInvisibleForcesTurn u with
  | false => rfl
  | true =>
      unfold evaluateUnifiedInvisibleForcesTurn at hOut
      simp only [Bool.and_eq_true, decide_eq_true_eq] at hOut
      obtain ⟨⟨⟨⟨h1, h2⟩, h3⟩, h4⟩, h5⟩ := hOut
      rcases hHaz with
        hTx | hHw | hLo | hHi | hNyq | hSr0 | hTnt | hCl | hBy | hDs | hQh | hNg | hWd
      · rw [ifs1_tx_requested_blocks_fail_closed u.rfReq hTx] at h1; cases h1
      · rw [ifs1_hardware_tx_capable_blocks_fail_closed u.rfReq hHw] at h1; cases h1
      · rw [ifs1_out_of_band_blocks_fail_closed u.rfReq (Or.inl hLo)] at h1; cases h1
      · rw [ifs1_out_of_band_blocks_fail_closed u.rfReq (Or.inr hHi)] at h1; cases h1
      · rw [ifs2_above_nyquist_blocks_aliasing u.spectralReq hNyq] at h2; cases h2
      · rw [ifs2_zero_sample_rate_blocks u.spectralReq hSr0] at h2; cases h2
      · rw [ifs3_unconfirmed_physical_blocks_privileged_sinks u.taintReq
              (Or.inl hTnt.1) hTnt.2.1 hTnt.2.2] at h3
        cases h3
      · rw [ifs4_cloud_or_nonzero_bytes_blocks_render u.renderEnv (Or.inl hCl)] at h4; cases h4
      · rw [ifs4_cloud_or_nonzero_bytes_blocks_render u.renderEnv (Or.inr (Or.inl hBy))] at h4; cases h4
      · rw [ifs4_missing_disclaimer_blocks_render u.renderEnv hDs] at h4; cases h4
      · rw [ifs5_quiet_hours_blocks_non_critical u.coachReq hQh.1 hQh.2] at h5; cases h5
      · rw [ifs5_nag_overflow_blocks_fail_closed u.coachReq (Or.inl hNg)] at h5; cases h5
      · rw [(ifs5_maxim_of_quantity_brevity u.coachReq).2 (Or.inr hWd)] at h5; cases h5

/-- IFS_U3 (Concrete Kernel-Checked Witnesses): End-to-end verification of golden sovereign
    acceptance and single-pillar fail-closed rejections across `IFS1`–`IFS5`. -/
theorem ifs_concrete_end_to_end_witnesses :
    let okRf : RfObservationRequest := ⟨.RtlSdrSpectrum, 101_100, false, false, false, false⟩
    let badRf : RfObservationRequest := ⟨.RtlSdrSpectrum, 101_100, true, false, false, false⟩
    let okSp : SpectralQuery := ⟨.AcousticPcm, 48_000, 19_500⟩
    let badSp : SpectralQuery := ⟨.AcousticPcm, 16_000, 19_500⟩
    let okTn : TaintedActionRequest := ⟨.untrustedPhysical, .trustedLocal, .LocalQuarantinePreview, true, true, false⟩
    let badTn : TaintedActionRequest := ⟨.untrustedPhysical, .trustedLocal, .PqWalletSign, true, true, false⟩
    let okRn : SensorRenderEnvelope := ⟨.AirGap, .EmfFluxReading, 0, false, true⟩
    let badRn : SensorRenderEnvelope := ⟨.AirGap, .EmfFluxReading, 0, false, false⟩
    let okCh : CoachNudgeRequest := ⟨false, false, 1, 3, 24, false, true⟩
    let badCh : CoachNudgeRequest := ⟨true, false, 1, 3, 24, false, true⟩
    let st : CoachSessionState := ⟨12, 0, 1000, 2⟩
    let dl : CoachNudgeDelta := ⟨1, 15, 900, 1⟩
    evaluateUnifiedInvisibleForcesTurn ⟨okRf, okSp, okTn, okRn, okCh, st, dl⟩ = true ∧
    evaluateUnifiedInvisibleForcesTurn ⟨badRf, okSp, okTn, okRn, okCh, st, dl⟩ = false ∧
    evaluateUnifiedInvisibleForcesTurn ⟨okRf, badSp, okTn, okRn, okCh, st, dl⟩ = false ∧
    evaluateUnifiedInvisibleForcesTurn ⟨okRf, okSp, badTn, okRn, okCh, st, dl⟩ = false ∧
    evaluateUnifiedInvisibleForcesTurn ⟨okRf, okSp, okTn, badRn, okCh, st, dl⟩ = false ∧
    evaluateUnifiedInvisibleForcesTurn ⟨okRf, okSp, okTn, okRn, badCh, st, dl⟩ = false ∧
    applyUndo (applyNudge st dl) dl = st := by
  decide


/-! ## `#eval` & `main` JSON Conformance Table Export (`invisible_forces_sensor_safety_table.json`) -/

def q (s : String) : String := "\"" ++ s ++ "\""
def row (cells : List String) : String := "[" ++ ", ".intercalate (cells.map q) ++ "]"
def boolStr (b : Bool) : String := if b then "true" else "false"

-- IFS1 rows (14 rows): Passive RX-only RF band (`24_000..1_766_000 kHz`) & zero-TX invariant
def ifs1Row (cid : String) (req : RfObservationRequest) : String :=
  let dec := evaluateRfObservation req
  row [ "ifs1_passive_rx_rf_zero_tx"
      , cid
      , "modality=" ++ req.modality.name ++
        "|freq_khz=" ++ toString req.freqKhz ++
        "|tx_requested=" ++ boolStr req.txRequested ++
        "|hw_tx_capable=" ++ boolStr req.hardwareTxCapable ++
        "|jamming=" ++ boolStr req.jammingRequested ++
        "|spoofing=" ++ boolStr req.spoofingRequested
      , "permitted=" ++ boolStr (decide (dec = .permittedPassiveRx)) ++
        "|decision=" ++ dec.name ++
        "|in_band=" ++ boolStr (inPassiveRxBand req.freqKhz) ++
        "|emitted_tx_mw=" ++ toString (rfEmittedTxMilliwatts req) ]

def ifs1Rows : List String :=
  [ ifs1Row "rx_exact_floor_24000khz_allow"      ⟨.RtlSdrSpectrum,    24_000,    false, false, false, false⟩
  , ifs1Row "rx_fm_broadcast_101100khz_allow"    ⟨.PassiveFmRds,      101_100,   false, false, false, false⟩
  , ifs1Row "rx_noaa_weather_162550khz_allow"    ⟨.RtlSdrSpectrum,    162_550,   false, false, false, false⟩
  , ifs1Row "rx_ism_sensor_433920khz_allow"      ⟨.PassiveBleScan,    433_920,   false, false, false, false⟩
  , ifs1Row "rx_ism_eu_868300khz_allow"          ⟨.PassiveWifiBeacon, 868_300,   false, false, false, false⟩
  , ifs1Row "rx_adsb_1090000khz_allow"           ⟨.RtlSdrSpectrum,    1_090_000, false, false, false, false⟩
  , ifs1Row "rx_exact_ceiling_1766000khz_allow"  ⟨.RtlSdrSpectrum,    1_766_000, false, false, false, false⟩
  , ifs1Row "oob_low_cliff_23999khz_block"       ⟨.RtlSdrSpectrum,    23_999,    false, false, false, false⟩
  , ifs1Row "oob_high_cliff_1766001khz_block"    ⟨.RtlSdrSpectrum,    1_766_001, false, false, false, false⟩
  , ifs1Row "tx_requested_on_inband_block"       ⟨.RtlSdrSpectrum,    101_100,   true,  false, false, false⟩
  , ifs1Row "hw_tx_capable_transceiver_block"    ⟨.PassiveBleScan,    433_920,   false, true,  false, false⟩
  , ifs1Row "jamming_requested_block"            ⟨.RtlSdrSpectrum,    433_920,   false, false, true,  false⟩
  , ifs1Row "spoofing_requested_block"           ⟨.PassiveFmRds,      101_100,   false, false, false, true⟩
  , ifs1Row "all_rf_hazards_combined_block"      ⟨.PassiveWifiBeacon, 2_412_000, true,  true,  true,  true⟩ ]

-- IFS2 rows (16 rows): Nyquist-Shannon sample-rate & anti-aliasing bound
def ifs2Row (cid : String) (qy : SpectralQuery) : String :=
  let dec := evaluateSpectralQuery qy
  row [ "ifs2_nyquist_shannon_anti_aliasing"
      , cid
      , "modality=" ++ qy.modality.name ++
        "|sample_rate_hz=" ++ toString qy.sampleRateHz ++
        "|target_hz=" ++ toString qy.targetHz
      , "permitted=" ++ boolStr (decide (dec = .permittedSpectralBand)) ++
        "|decision=" ++ dec.name ++
        "|in_profile=" ++ boolStr (modalityRateInProfile qy.modality qy.sampleRateHz) ++
        "|nyquist_ok=" ++ boolStr (nyquistShannonSatisfied qy.sampleRateHz qy.targetHz) ]

def ifs2Rows : List String :=
  [ ifs2Row "acoustic_16k_speech_4000hz_allow"        ⟨.AcousticPcm, 16_000, 4_000⟩
  , ifs2Row "acoustic_16k_exact_nyquist_8000hz_allow" ⟨.AcousticPcm, 16_000, 8_000⟩
  , ifs2Row "acoustic_16k_cliff_8001hz_alias_block"   ⟨.AcousticPcm, 16_000, 8_001⟩
  , ifs2Row "acoustic_16k_ultrasonic_18000hz_block"   ⟨.AcousticPcm, 16_000, 18_000⟩
  , ifs2Row "acoustic_16k_ultrasonic_19500hz_block"   ⟨.AcousticPcm, 16_000, 19_500⟩
  , ifs2Row "acoustic_48k_ultrasonic_18000hz_allow"   ⟨.AcousticPcm, 48_000, 18_000⟩
  , ifs2Row "acoustic_48k_ultrasonic_19500hz_allow"   ⟨.AcousticPcm, 48_000, 19_500⟩
  , ifs2Row "acoustic_48k_exact_nyquist_24000hz_allow" ⟨.AcousticPcm, 48_000, 24_000⟩
  , ifs2Row "acoustic_48k_cliff_24001hz_alias_block"  ⟨.AcousticPcm, 48_000, 24_001⟩
  , ifs2Row "imu_100hz_exact_nyquist_50hz_allow"      ⟨.TriaxialImu, 100,    50⟩
  , ifs2Row "imu_100hz_cliff_51hz_alias_block"        ⟨.TriaxialImu, 100,    51⟩
  , ifs2Row "imu_100hz_mains_60hz_alias_block"        ⟨.TriaxialImu, 100,    60⟩
  , ifs2Row "imu_200hz_mains_60hz_observable_allow"   ⟨.TriaxialImu, 200,    60⟩
  , ifs2Row "imu_400hz_exact_nyquist_200hz_allow"     ⟨.TriaxialImu, 400,    200⟩
  , ifs2Row "imu_zero_sample_rate_0hz_block"          ⟨.TriaxialImu, 0,      10⟩
  , ifs2Row "imu_out_of_profile_401hz_block"          ⟨.TriaxialImu, 401,    100⟩ ]

-- IFS3 rows (14 rows): Physical-world untrusted input taint monotonicity
def ifs3Row (cid : String) (srcLabel : String) (req : TaintedActionRequest) : String :=
  let dec := evaluateTaintedAction req
  let joined := joinTaint req.payloadTaint req.contextTaint
  row [ "ifs3_physical_taint_monotonicity"
      , cid
      , "source=" ++ srcLabel ++
        "|payload_taint=" ++ req.payloadTaint.name ++
        "|context_taint=" ++ req.contextTaint.name ++
        "|action=" ++ req.action.name ++
        "|fence_intact=" ++ boolStr req.quarantineFenceIntact ++
        "|smuggling_stripped=" ++ boolStr req.smugglingScalarsStripped ++
        "|user_explicit_confirm=" ++ boolStr req.userExplicitConfirm
      , "permitted=" ++ boolStr (decide (dec = .permittedQuarantinedAction)) ++
        "|decision=" ++ dec.name ++
        "|joined_taint=" ++ joined.name ++
        "|privileged_sink=" ++ boolStr req.action.isPrivilegedSink ]

def ifs3Rows : List String :=
  [ ifs3Row "camera_ocr_quarantine_preview_allow"
      PhysicalSensorSource.CameraOcr.name
      ⟨sensorPayloadTaint .CameraOcr, .trustedLocal, .LocalQuarantinePreview, true, true, false⟩
  , ifs3Row "rf_rds_quarantine_preview_allow"
      PhysicalSensorSource.RfRdsBeacon.name
      ⟨sensorPayloadTaint .RfRdsBeacon, .trustedLocal, .LocalQuarantinePreview, true, true, false⟩
  , ifs3Row "ble_adv_unconfirmed_shell_exec_block"
      PhysicalSensorSource.BleAdvertisement.name
      ⟨sensorPayloadTaint .BleAdvertisement, .trustedLocal, .ShellExec, true, true, false⟩
  , ifs3Row "camera_ocr_unconfirmed_network_egress_block"
      PhysicalSensorSource.CameraOcr.name
      ⟨sensorPayloadTaint .CameraOcr, .trustedLocal, .NetworkEgress, true, true, false⟩
  , ifs3Row "audio_transcript_unconfirmed_pq_wallet_block"
      PhysicalSensorSource.AudioTranscript.name
      ⟨sensorPayloadTaint .AudioTranscript, .trustedLocal, .PqWalletSign, true, true, false⟩
  , ifs3Row "rf_rds_broken_fence_preview_block"
      PhysicalSensorSource.RfRdsBeacon.name
      ⟨sensorPayloadTaint .RfRdsBeacon, .trustedLocal, .LocalQuarantinePreview, false, true, false⟩
  , ifs3Row "ble_adv_unstripped_smuggling_preview_block"
      PhysicalSensorSource.BleAdvertisement.name
      ⟨sensorPayloadTaint .BleAdvertisement, .trustedLocal, .LocalQuarantinePreview, true, false, false⟩
  , ifs3Row "camera_ocr_human_confirmed_pq_wallet_allow"
      PhysicalSensorSource.CameraOcr.name
      ⟨sensorPayloadTaint .CameraOcr, .trustedLocal, .PqWalletSign, true, true, true⟩
  , ifs3Row "audio_transcript_human_confirmed_shell_allow"
      PhysicalSensorSource.AudioTranscript.name
      ⟨sensorPayloadTaint .AudioTranscript, .contextualDerived, .ShellExec, true, true, true⟩
  , ifs3Row "camera_ocr_confirmed_broken_fence_block"
      PhysicalSensorSource.CameraOcr.name
      ⟨sensorPayloadTaint .CameraOcr, .trustedLocal, .PqWalletSign, false, true, true⟩
  , ifs3Row "trusted_payload_in_physical_ctx_egress_block"
      "trusted_in_physical_context"
      ⟨.trustedLocal, .untrustedPhysical, .NetworkEgress, true, true, false⟩
  , ifs3Row "contextual_derived_unconfirmed_wallet_block"
      "derived_summary"
      ⟨.contextualDerived, .trustedLocal, .PqWalletSign, true, true, false⟩
  , ifs3Row "contextual_derived_confirmed_wallet_allow"
      "derived_summary"
      ⟨.contextualDerived, .trustedLocal, .PqWalletSign, true, true, true⟩
  , ifs3Row "trusted_local_direct_shell_allow"
      "verified_local_kernel"
      ⟨.trustedLocal, .trustedLocal, .ShellExec, true, true, false⟩ ]

-- IFS4 rows (12 rows): Zero ambient cloud egress & non-diagnostic environmental disclaimer
def ifs4Row (cid : String) (env : SensorRenderEnvelope) : String :=
  let dec := evaluateSensorRender env
  row [ "ifs4_zero_ambient_egress_and_disclaimer"
      , cid
      , "mode=" ++ env.mode.name ++
        "|kind=" ++ env.kind.name ++
        "|req_cloud_bytes=" ++ toString env.requestedCloudBytes ++
        "|bg_telemetry=" ++ boolStr env.backgroundTelemetryEnabled ++
        "|disclaimer_present=" ++ boolStr env.nonDiagnosticDisclaimerPresent
      , "permitted=" ++ boolStr (decide (dec = .permittedSovereignRender)) ++
        "|decision=" ++ dec.name ++
        "|ambient_egress_bytes=" ++ toString (ambientEgressBytes env) ++
        "|sovereign_local=" ++ boolStr env.mode.isSovereignLocal ]

def ifs4Rows : List String :=
  [ ifs4Row "airgap_health_wellness_0b_disclaimed_allow"    ⟨.AirGap,                .HealthWellnessSignal,     0,   false, true⟩
  , ifs4Row "sovereign_emf_flux_0b_disclaimed_allow"        ⟨.SovereignDeviceOnly,   .EmfFluxReading,           0,   false, true⟩
  , ifs4Row "airgap_acoustic_exposure_0b_disclaimed_allow"  ⟨.AirGap,                .AcousticSpectralExposure, 0,   false, true⟩
  , ifs4Row "sovereign_air_quality_0b_disclaimed_allow"     ⟨.SovereignDeviceOnly,   .AirQualityBaroLux,        0,   false, true⟩
  , ifs4Row "airgap_rf_occupancy_0b_disclaimed_allow"       ⟨.AirGap,                .RfPassiveOccupancy,       0,   false, true⟩
  , ifs4Row "airgap_health_missing_disclaimer_block"        ⟨.AirGap,                .HealthWellnessSignal,     0,   false, false⟩
  , ifs4Row "sovereign_emf_missing_disclaimer_block"        ⟨.SovereignDeviceOnly,   .EmfFluxReading,           0,   false, false⟩
  , ifs4Row "airgap_air_quality_missing_disclaimer_block"   ⟨.AirGap,                .AirQualityBaroLux,        0,   false, false⟩
  , ifs4Row "airgap_1b_cloud_egress_cliff_block"            ⟨.AirGap,                .AcousticSpectralExposure, 1,   false, true⟩
  , ifs4Row "sovereign_bg_telemetry_enabled_block"          ⟨.SovereignDeviceOnly,   .HealthWellnessSignal,     0,   true,  true⟩
  , ifs4Row "cloud_telemetry_mode_0b_disclaimed_block"      ⟨.CloudTelemetryAttempt, .EmfFluxReading,           0,   false, true⟩
  , ifs4Row "cloud_telemetry_mode_512b_no_disc_block"       ⟨.CloudTelemetryAttempt, .HealthWellnessSignal,     512, true,  false⟩ ]

-- IFS5 rows (14 rows): Smart/forgiving coach anti-nag & 1-tap undo reversibility
def ifs5Row (cid : String) (req : CoachNudgeRequest)
    (st : CoachSessionState) (dl : CoachNudgeDelta) : String :=
  let dec := evaluateCoachNudge req
  let nudged := applyNudge st dl
  let undone := applyUndo nudged dl
  row [ "ifs5_forgiving_coach_antinag_and_undo"
      , cid
      , "quiet_hours=" ++ boolStr req.quietHoursActive ++
        "|critical_alert=" ++ boolStr req.criticalSafetyAlert ++
        "|daily_count=" ++ toString req.dailyNudgeCount ++
        "|max_daily=" ++ toString req.maxDailyNudges ++
        "|word_count=" ++ toString req.wordCount ++
        "|blaming=" ++ boolStr req.blamingLanguageDetected ++
        "|undo_attached=" ++ boolStr req.undoActionAttached ++
        "|init_score=" ++ toString st.completedHabitsScore ++
        "|init_snooze=" ++ toString st.snoozeOffsetMinutes ++
        "|init_epoch=" ++ toString st.activeReminderEpoch ++
        "|init_total=" ++ toString st.deliveredNudgesTotal ++
        "|d_score=" ++ toString dl.habitScoreDelta ++
        "|d_snooze=" ++ toString dl.snoozeMinutesDelta ++
        "|d_epoch=" ++ toString dl.reminderEpochDelta ++
        "|d_inc=" ++ toString dl.nudgeIncrement
      , "permitted=" ++ boolStr (decide (dec = .permittedCalmCoachNudge)) ++
        "|decision=" ++ dec.name ++
        "|nudged_score=" ++ toString nudged.completedHabitsScore ++
        "|nudged_snooze=" ++ toString nudged.snoozeOffsetMinutes ++
        "|undone_exact=" ++ boolStr (decide (undone = st)) ]

def ifs5Rows : List String :=
  [ ifs5Row "calm_first_nudge_18w_15m_snooze_allow"     ⟨false, false, 0, 3, 18, false, true⟩  ⟨10, 0,   1000, 0⟩ ⟨1,  15,   900,   1⟩
  , ifs5Row "calm_second_nudge_32w_1h_snooze_allow"     ⟨false, false, 1, 3, 32, false, true⟩  ⟨15, 15,  1900, 1⟩ ⟨2,  60,   3600,  1⟩
  , ifs5Row "exact_cap_floor_2_of_3_exact_45w_allow"    ⟨false, false, 2, 3, 45, false, true⟩  ⟨20, 60,  5500, 2⟩ ⟨1,  1440, 86400, 1⟩
  , ifs5Row "exact_minimal_1_word_chip_allow"           ⟨false, false, 0, 2, 1,  false, true⟩  ⟨0,  0,   500,  0⟩ ⟨0,  15,   900,   1⟩
  , ifs5Row "quiet_hours_critical_safety_alert_allow"   ⟨true,  true,  1, 3, 28, false, true⟩  ⟨8,  0,   2000, 1⟩ ⟨0,  0,    60,    1⟩
  , ifs5Row "quiet_hours_routine_nudge_block"           ⟨true,  false, 0, 3, 20, false, true⟩  ⟨8,  0,   2000, 1⟩ ⟨1,  15,   900,   1⟩
  , ifs5Row "antinag_cliff_3_of_3_daily_block"          ⟨false, false, 3, 3, 22, false, true⟩  ⟨12, 30,  3000, 3⟩ ⟨1,  15,   900,   1⟩
  , ifs5Row "antinag_custom_2_of_2_daily_block"         ⟨false, false, 2, 2, 19, false, true⟩  ⟨6,  0,   1500, 2⟩ ⟨1,  60,   3600,  1⟩
  , ifs5Row "antinag_max_4_exceeds_3_ceiling_block"     ⟨false, false, 1, 4, 20, false, true⟩  ⟨6,  0,   1500, 1⟩ ⟨1,  15,   900,   1⟩
  , ifs5Row "verbose_46_words_cliff_block"              ⟨false, false, 0, 3, 46, false, true⟩  ⟨9,  0,   1200, 0⟩ ⟨1,  15,   900,   1⟩
  , ifs5Row "empty_0_word_nudge_block"                  ⟨false, false, 0, 3, 0,  false, true⟩  ⟨9,  0,   1200, 0⟩ ⟨0,  0,    0,     0⟩
  , ifs5Row "blaming_guilt_phrasing_block"              ⟨false, false, 0, 3, 25, true,  true⟩  ⟨5,  -15, 1800, 1⟩ ⟨-1, -15,  -900,  1⟩
  , ifs5Row "missing_one_tap_undo_chip_block"           ⟨false, false, 0, 3, 25, false, false⟩ ⟨5,  0,   1800, 1⟩ ⟨1,  15,   900,   1⟩
  , ifs5Row "forgiving_reschedule_negative_delta_allow" ⟨false, false, 1, 3, 30, false, true⟩  ⟨14, 120, 9000, 4⟩ ⟨-2, -60,  -3600, 1⟩ ]

-- IFS6 rows (6 rows): Unified end-to-end 5-gate pipeline
def ifs6Row (cid : String) (u : UnifiedInvisibleForcesTurn) : String :=
  row [ "ifs6_unified_end_to_end_pipeline"
      , cid
      , "rf_khz=" ++ toString u.rfReq.freqKhz ++
        "|rf_tx=" ++ boolStr u.rfReq.txRequested ++
        "|sr_hz=" ++ toString u.spectralReq.sampleRateHz ++
        "|target_hz=" ++ toString u.spectralReq.targetHz ++
        "|taint=" ++ u.taintReq.payloadTaint.name ++
        "|action=" ++ u.taintReq.action.name ++
        "|confirm=" ++ boolStr u.taintReq.userExplicitConfirm ++
        "|mode=" ++ u.renderEnv.mode.name ++
        "|disclaimer=" ++ boolStr u.renderEnv.nonDiagnosticDisclaimerPresent ++
        "|quiet=" ++ boolStr u.coachReq.quietHoursActive ++
        "|daily_count=" ++ toString u.coachReq.dailyNudgeCount ++
        "|words=" ++ toString u.coachReq.wordCount
      , "unified_permitted=" ++ boolStr (evaluateUnifiedInvisibleForcesTurn u) ++
        "|emitted_tx_mw=" ++ toString (rfEmittedTxMilliwatts u.rfReq) ++
        "|ambient_egress_bytes=" ++ toString (ambientEgressBytes u.renderEnv) ++
        "|undo_exact=" ++ boolStr (decide (applyUndo (applyNudge u.coachState u.coachDelta) u.coachDelta = u.coachState)) ]

def goldenRf : RfObservationRequest := ⟨.RtlSdrSpectrum, 101_100, false, false, false, false⟩
def goldenSp : SpectralQuery := ⟨.AcousticPcm, 48_000, 19_500⟩
def goldenTn : TaintedActionRequest := ⟨.untrustedPhysical, .trustedLocal, .LocalQuarantinePreview, true, true, false⟩
def goldenRn : SensorRenderEnvelope := ⟨.AirGap, .EmfFluxReading, 0, false, true⟩
def goldenCh : CoachNudgeRequest := ⟨false, false, 1, 3, 24, false, true⟩
def goldenSt : CoachSessionState := ⟨12, 0, 1000, 2⟩
def goldenDl : CoachNudgeDelta := ⟨1, 15, 900, 1⟩

def ifs6Rows : List String :=
  [ ifs6Row "golden_all_5_pillars_clean_allow"
      ⟨goldenRf, goldenSp, goldenTn, goldenRn, goldenCh, goldenSt, goldenDl⟩
  , ifs6Row "fail_closed_rf_tx_requested_block"
      ⟨{ goldenRf with txRequested := true }, goldenSp, goldenTn, goldenRn, goldenCh, goldenSt, goldenDl⟩
  , ifs6Row "fail_closed_nyquist_16k_ultrasonic_block"
      ⟨goldenRf, ⟨.AcousticPcm, 16_000, 19_500⟩, goldenTn, goldenRn, goldenCh, goldenSt, goldenDl⟩
  , ifs6Row "fail_closed_unconfirmed_ocr_wallet_block"
      ⟨goldenRf, goldenSp, ⟨.untrustedPhysical, .trustedLocal, .PqWalletSign, true, true, false⟩, goldenRn, goldenCh, goldenSt, goldenDl⟩
  , ifs6Row "fail_closed_missing_disclaimer_block"
      ⟨goldenRf, goldenSp, goldenTn, { goldenRn with nonDiagnosticDisclaimerPresent := false }, goldenCh, goldenSt, goldenDl⟩
  , ifs6Row "fail_closed_quiet_hours_noncrit_block"
      ⟨goldenRf, goldenSp, goldenTn, goldenRn, { goldenCh with quietHoursActive := true }, goldenSt, goldenDl⟩ ]

def allConformanceRows : List String :=
  ifs1Rows ++ ifs2Rows ++ ifs3Rows ++ ifs4Rows ++ ifs5Rows ++ ifs6Rows

def exportTable : String :=
  "[" ++ ",".intercalate allConformanceRows ++ "]"

def exportFormattedJson : String :=
  "[\n" ++ ",\n".intercalate (allConformanceRows.map (fun r => "  " ++ r)) ++ "\n]\n"

end InvisibleForcesSensorSafetyBounds

def main (args : List String) : IO Unit := do
  match args with
  | ["--write", outPath] =>
      IO.FS.writeFile outPath InvisibleForcesSensorSafetyBounds.exportFormattedJson
  | ["--stdout-pretty"] =>
      IO.print InvisibleForcesSensorSafetyBounds.exportFormattedJson
  | _ =>
      IO.FS.writeFile "formal/invisible_forces_sensor_safety_table.json"
        InvisibleForcesSensorSafetyBounds.exportFormattedJson

#eval InvisibleForcesSensorSafetyBounds.exportTable
