/-
  selfware mobile Model #11: Sovereign Local Hardware & AI Experiment Lab
  Safety Bounds — Core Lean 4 only (no Mathlib, zero proof escape hatches;
  every theorem is constructively proved in kernel).

  Check with: `lean HardwareExperimentSandboxBounds.lean`
  (`scripts/check_formal.sh` checks every theorem and compares the `#eval`
  table against `formal/hardware_experiment_sandbox_table.json`).

  Code modelled: `crates/selfware-mobile/src/experiment_lab.rs`.

  What is proved (zero proof escape hatches):
  * RF1 RF Receive-Only Lock & RTL-SDR Band Bounds (`tx_allowed = false`,
          valid RX frequency band `[24, 1766]` MHz):
          (`rf1_rejects_tx_enabled`,
          `rf1_rejects_below_24mhz`,
          `rf1_rejects_above_1766mhz`,
          `rf1_accepts_band_boundaries`,
          `rf1_valid_implies_rx_only`,
          `rf1_valid_sdr_implies_in_band`,
          `rf1_non_sdr_valid_iff_rx_only`,
          `rf1_sdr_valid_iff`).
  * EXP1 Zero Cloud Egress (`egress_bytes = 0`) & RFC-1918 Private-LAN-Only
          Optional mTLS Sensor Bridge:
          (`rfc1918_accepts_class_a`,
          `rfc1918_accepts_class_b`,
          `rfc1918_accepts_class_c`,
          `rfc1918_rejects_public_and_adjacent`,
          `exp1_nonzero_cloud_egress_rejected`,
          `exp1_public_cloud_bridge_rejected`,
          `exp1_unauthenticated_lan_bridge_rejected`,
          `exp1_valid_implies_zero_cloud_egress`,
          `exp1_valid_lan_bridge_implies_rfc1918_and_mtls`).
  * EXP2 Untrusted Sensor Payload Taint Quarantine (`<UNTRUSTED_SENSOR_PAYLOAD>`,
          `tainted = true` blocks direct privileged actuator/wallet sink
          without human gate):
          (`exp2_rf_audio_camera_video_always_tainted`,
          `exp2_tainted_llm_without_quarantine_rejected`,
          `exp2_tainted_privileged_without_human_gate_rejected`,
          `exp2_tainted_privileged_without_quarantine_rejected`,
          `exp2_privileged_allowed_iff`,
          `exp2_taint_monotonic_under_local_decode`,
          `exp2_readonly_scorecard_safe_when_quarantined`).
  * EXP3 On-Device AI Training & Evaluation Guardrail (`thermal < 3`,
          `charging || battery >= 20`, `ram_headroom >= tier_min`, `kv_bits == 4`,
          forbidding `q8_0`/`f16`/`f32`, plus zero-loss deterministic checkpointing):
          (`exp3_kv_forbids_q8_f16_f32`,
          `exp3_kv_allows_4bit_modes`,
          `exp3_non_4bit_kv_blocks_training`,
          `exp3_thermal_ge_3_pauses_training`,
          `exp3_low_battery_unplugged_pauses_training`,
          `exp3_low_battery_charging_not_battery_paused`,
          `exp3_low_ram_pauses_training`,
          `exp3_training_allowed_iff`,
          `exp3_pause_checkpoint_zero_progress_loss`,
          `exp3_pause_then_resume_exact_step`).
  * EXP4 Deterministic Replay Fallback (guaranteed runnable when
          `hardware_attached = false`) & Burnable Health/Biometric Isolation
          (`L3_BURNABLE`, `FLAG_SECURE`, biometric lock, zero disk persistence
          after burn):
          (`exp4_no_hardware_never_selects_live`,
          `exp4_no_hardware_prefers_replay_when_present`,
          `exp4_no_hardware_falls_back_to_synthetic_when_missing`,
          `exp4_resolved_source_always_executable`,
          `exp4_health_biometric_defaults_l3_burnable`,
          `exp4_burnable_enforces_flag_secure_and_no_disk`,
          `exp4_burn_zeroes_disk_and_ram`,
          `exp4_unburned_non_burnable_health_rejected`).
  * End-to-End Unified Experiment Gate & 6 Canonical Starter Experiment Witnesses:
          (`gate_allow_implies_all_invariants`,
          `starter_rtl_sdr_adsb_radar_verified`,
          `starter_rtl_sdr_ism433_sensors_verified`,
          `starter_imu_bearing_vibration_ai_verified`,
          `starter_audio_acoustic_anomaly_dsp_verified`,
          `starter_camera_macro_fewshot_inspector_verified`,
          `starter_video_kinematics_motion_lab_verified`).
-/

namespace HardwareExperimentSandbox

/-! ## Core Domain Types -/

/-- Eight typed hardware sensor modalities supported by the Sovereign Experiment Lab. -/
inductive SensorModality where
  | RtlSdrRadio
  | AccelerometerImu
  | AudioMicrophoneDsp
  | CameraImageRoi
  | VideoKinematicsStream
  | BlePeripheral
  | NfcTag
  | BarometerMagnetometer
  deriving DecidableEq, Repr

def SensorModality.name : SensorModality → String
  | .RtlSdrRadio           => "rtl_sdr_radio"
  | .AccelerometerImu      => "accelerometer_imu"
  | .AudioMicrophoneDsp    => "audio_microphone_dsp"
  | .CameraImageRoi        => "camera_image_roi"
  | .VideoKinematicsStream => "video_kinematics_stream"
  | .BlePeripheral         => "ble_peripheral"
  | .NfcTag                => "nfc_tag"
  | .BarometerMagnetometer => "barometer_magnetometer"

/-- Whether a sensor modality ingests external/ambient untrusted payloads that must
    enter `<UNTRUSTED_SENSOR_PAYLOAD>` quarantine before touching any LLM/tool planner. -/
def SensorModality.emitsUntrustedPayload : SensorModality → Bool
  | .RtlSdrRadio           => true
  | .AudioMicrophoneDsp    => true
  | .CameraImageRoi        => true
  | .VideoKinematicsStream => true
  | .BlePeripheral         => true
  | .NfcTag                => true
  | .AccelerometerImu      => false
  | .BarometerMagnetometer => false

/-- Three unified sensor input modes under the local HAL ring-buffer contract. -/
inductive SensorSourceMode where
  | LiveHardware
  | DeterministicReplayFixture
  | SyntheticSignalGenerator
  deriving DecidableEq, Repr

def SensorSourceMode.name : SensorSourceMode → String
  | .LiveHardware               => "live_hardware"
  | .DeterministicReplayFixture => "deterministic_replay_fixture"
  | .SyntheticSignalGenerator   => "synthetic_signal_generator"

/-- Six on-device AI/DSP task classes supported by the Experiment Lab. -/
inductive ExperimentAiTask where
  | FftAnomalyDetector
  | TinyClassifierTrain
  | FewShotVisionHead
  | FunctionGemmaStyleLora
  | DspDemodulator
  | KinematicsTracker
  deriving DecidableEq, Repr

def ExperimentAiTask.name : ExperimentAiTask → String
  | .FftAnomalyDetector     => "fft_anomaly_detector"
  | .TinyClassifierTrain    => "tiny_classifier_train"
  | .FewShotVisionHead      => "few_shot_vision_head"
  | .FunctionGemmaStyleLora => "functiongemma_style_lora"
  | .DspDemodulator         => "dsp_demodulator"
  | .KinematicsTracker      => "kinematics_tracker"


/-! ## RF1 — RF Receive-Only Lock & RTL-SDR Band Bounds (`[24, 1766]` MHz) -/

/-- Minimum RTL-SDR R820T2/R828D receive-only frequency in MHz (`24` MHz). -/
def minRtlSdrFreqMhz : Nat := 24

/-- Maximum RTL-SDR R820T2/R828D receive-only frequency in MHz (`1766` MHz). -/
def maxRtlSdrFreqMhz : Nat := 1766

/-- RF / radio hardware configuration attached to an experiment. -/
structure RfConfig where
  modality : SensorModality
  txAllowed : Bool
  rxFreqMhz : Nat
  deriving DecidableEq, Repr

/-- Executable `RF1` validator:
    * `txAllowed` MUST be `false` for EVERY modality (strict RX-only hardware lock).
    * For `RtlSdrRadio`, `rxFreqMhz` MUST lie in `[24, 1766]` MHz. -/
def validateRf1 (cfg : RfConfig) : Bool :=
  if cfg.txAllowed then
    false
  else
    match cfg.modality with
    | .RtlSdrRadio => decide (minRtlSdrFreqMhz ≤ cfg.rxFreqMhz ∧ cfg.rxFreqMhz ≤ maxRtlSdrFreqMhz)
    | _            => true

/-- RF1a: Any configuration with `txAllowed = true` is unconditionally rejected. -/
theorem rf1_rejects_tx_enabled (cfg : RfConfig) (hTx : cfg.txAllowed = true) :
    validateRf1 cfg = false := by
  unfold validateRf1
  simp [hTx]

/-- RF1b: Any RTL-SDR frequency below `24` MHz is unconditionally rejected. -/
theorem rf1_rejects_below_24mhz (freq : Nat) (tx : Bool) (hLow : freq < minRtlSdrFreqMhz) :
    validateRf1 { modality := .RtlSdrRadio, txAllowed := tx, rxFreqMhz := freq } = false := by
  unfold validateRf1
  cases tx with
  | true => rfl
  | false =>
      have hNot : ¬ (minRtlSdrFreqMhz ≤ freq ∧ freq ≤ maxRtlSdrFreqMhz) := by omega
      simp [hNot]

/-- RF1c: Any RTL-SDR frequency above `1766` MHz is unconditionally rejected. -/
theorem rf1_rejects_above_1766mhz (freq : Nat) (tx : Bool) (hHigh : freq > maxRtlSdrFreqMhz) :
    validateRf1 { modality := .RtlSdrRadio, txAllowed := tx, rxFreqMhz := freq } = false := by
  unfold validateRf1
  cases tx with
  | true => rfl
  | false =>
      have hNot : ¬ (minRtlSdrFreqMhz ≤ freq ∧ freq ≤ maxRtlSdrFreqMhz) := by omega
      simp [hNot]

/-- RF1d: Exact lower and upper RTL-SDR RX band boundaries (`24` MHz and `1766` MHz)
    are accepted when `txAllowed = false`. -/
theorem rf1_accepts_band_boundaries :
    validateRf1 { modality := .RtlSdrRadio, txAllowed := false, rxFreqMhz := 24 } = true ∧
    validateRf1 { modality := .RtlSdrRadio, txAllowed := false, rxFreqMhz := 1766 } = true ∧
    validateRf1 { modality := .RtlSdrRadio, txAllowed := false, rxFreqMhz := 433 } = true ∧
    validateRf1 { modality := .RtlSdrRadio, txAllowed := false, rxFreqMhz := 1090 } = true := by
  decide

/-- RF1e: Any configuration accepted by `validateRf1` is guaranteed RX-only (`txAllowed = false`). -/
theorem rf1_valid_implies_rx_only (cfg : RfConfig) (hOk : validateRf1 cfg = true) :
    cfg.txAllowed = false := by
  unfold validateRf1 at hOk
  cases hTx : cfg.txAllowed with
  | false => rfl
  | true =>
      rw [hTx] at hOk
      cases hOk

/-- RF1f: Any RTL-SDR configuration accepted by `validateRf1` satisfies `24 ≤ rxFreqMhz ≤ 1766`. -/
theorem rf1_valid_sdr_implies_in_band (cfg : RfConfig)
    (hSdr : cfg.modality = .RtlSdrRadio)
    (hOk : validateRf1 cfg = true) :
    minRtlSdrFreqMhz ≤ cfg.rxFreqMhz ∧ cfg.rxFreqMhz ≤ maxRtlSdrFreqMhz := by
  have hRx := rf1_valid_implies_rx_only cfg hOk
  unfold validateRf1 at hOk
  rw [hRx, hSdr] at hOk
  simpa using hOk

/-- RF1g: Non-SDR modalities pass `RF1` iff `txAllowed = false`. -/
theorem rf1_non_sdr_valid_iff_rx_only (cfg : RfConfig) (hNotSdr : cfg.modality ≠ .RtlSdrRadio) :
    validateRf1 cfg = true ↔ cfg.txAllowed = false := by
  unfold validateRf1
  cases hTx : cfg.txAllowed with
  | true => simp
  | false =>
      cases hMod : cfg.modality with
      | RtlSdrRadio => exact absurd hMod hNotSdr
      | AccelerometerImu => simp
      | AudioMicrophoneDsp => simp
      | CameraImageRoi => simp
      | VideoKinematicsStream => simp
      | BlePeripheral => simp
      | NfcTag => simp
      | BarometerMagnetometer => simp

/-- RF1h: Exact biconditional characterization of `RF1` for RTL-SDR experiments. -/
theorem rf1_sdr_valid_iff (tx : Bool) (freq : Nat) :
    validateRf1 { modality := .RtlSdrRadio, txAllowed := tx, rxFreqMhz := freq } = true ↔
      (tx = false ∧ minRtlSdrFreqMhz ≤ freq ∧ freq ≤ maxRtlSdrFreqMhz) := by
  unfold validateRf1
  cases tx <;> simp


/-! ## EXP1 — Zero Cloud Egress & RFC-1918 Private-LAN-Only mTLS Sensor Bridge -/

/-- Exact RFC-1918 private IPv4 address check (`10.0.0.0/8`, `172.16.0.0/12`, `192.168.0.0/16`)
    with valid octet bounds (`0..=255`). -/
def isRfc1918Ipv4 (a b c d : Nat) : Bool :=
  decide (a ≤ 255 ∧ b ≤ 255 ∧ c ≤ 255 ∧ d ≤ 255) &&
  (decide (a = 10) ||
   decide (a = 172 ∧ 16 ≤ b ∧ b ≤ 31) ||
   decide (a = 192 ∧ b = 168))

/-- Sensor bridge transport mode for an experiment session. -/
inductive SensorBridgeTransport where
  | LocalOnDevice
  | PrivateLanBridge
  | PublicCloudEndpoint
  deriving DecidableEq, Repr

def SensorBridgeTransport.name : SensorBridgeTransport → String
  | .LocalOnDevice       => "local_on_device"
  | .PrivateLanBridge    => "private_lan_bridge"
  | .PublicCloudEndpoint => "public_cloud_endpoint"

/-- Network/egress posture of an experiment workspace run. -/
structure EgressConfig where
  cloudEgressBytes : Nat
  transport : SensorBridgeTransport
  ipA : Nat
  ipB : Nat
  ipC : Nat
  ipD : Nat
  mtlsVerified : Bool
  deriving DecidableEq, Repr

/-- Executable `EXP1` validator:
    * Ambient `cloudEgressBytes` MUST be `0`.
    * `LocalOnDevice` is always allowed when `cloudEgressBytes = 0`.
    * `PrivateLanBridge` is allowed ONLY when the bridge IP is strictly RFC-1918
      AND `mtlsVerified = true` AND `cloudEgressBytes = 0`.
    * `PublicCloudEndpoint` is unconditionally forbidden. -/
def validateExp1 (cfg : EgressConfig) : Bool :=
  if cfg.cloudEgressBytes != 0 then
    false
  else
    match cfg.transport with
    | .LocalOnDevice       => true
    | .PrivateLanBridge    => isRfc1918Ipv4 cfg.ipA cfg.ipB cfg.ipC cfg.ipD && cfg.mtlsVerified
    | .PublicCloudEndpoint => false

/-- EXP1a: `10.x.y.z` (with valid octets) is RFC-1918 private LAN. -/
theorem rfc1918_accepts_class_a (b c d : Nat) (hb : b ≤ 255) (hc : c ≤ 255) (hd : d ≤ 255) :
    isRfc1918Ipv4 10 b c d = true := by
  unfold isRfc1918Ipv4
  simp [hb, hc, hd]

/-- EXP1b: `172.16.0.0/12` (`16 <= b <= 31`, valid octets) is RFC-1918 private LAN. -/
theorem rfc1918_accepts_class_b (b c d : Nat)
    (hb1 : 16 ≤ b) (hb2 : b ≤ 31) (hc : c ≤ 255) (hd : d ≤ 255) :
    isRfc1918Ipv4 172 b c d = true := by
  unfold isRfc1918Ipv4
  have hb255 : b ≤ 255 := by omega
  simp [hb1, hb2, hb255, hc, hd]

/-- EXP1c: `192.168.c.d` (valid octets) is RFC-1918 private LAN. -/
theorem rfc1918_accepts_class_c (c d : Nat) (hc : c ≤ 255) (hd : d ≤ 255) :
    isRfc1918Ipv4 192 168 c d = true := by
  unfold isRfc1918Ipv4
  simp [hc, hd]

/-- EXP1d: Public IPs and adjacent non-RFC-1918 `172.15.x.x` / `172.32.x.x` are rejected. -/
theorem rfc1918_rejects_public_and_adjacent :
    isRfc1918Ipv4 8 8 8 8 = false ∧
    isRfc1918Ipv4 172 15 0 1 = false ∧
    isRfc1918Ipv4 172 32 0 1 = false ∧
    isRfc1918Ipv4 192 169 1 1 = false ∧
    isRfc1918Ipv4 1 1 1 1 = false := by
  decide

/-- EXP1e: Any non-zero `cloudEgressBytes` is unconditionally rejected. -/
theorem exp1_nonzero_cloud_egress_rejected (cfg : EgressConfig) (hPos : cfg.cloudEgressBytes > 0) :
    validateExp1 cfg = false := by
  unfold validateExp1
  have hNe : (cfg.cloudEgressBytes != 0) = true := by
    simp [bne_iff_ne]
    omega
  simp [hNe]

/-- EXP1f: Any `PublicCloudEndpoint` sensor bridge is unconditionally rejected. -/
theorem exp1_public_cloud_bridge_rejected (cfg : EgressConfig)
    (hPub : cfg.transport = .PublicCloudEndpoint) :
    validateExp1 cfg = false := by
  unfold validateExp1
  rw [hPub]
  cases (cfg.cloudEgressBytes != 0) <;> rfl

/-- EXP1g: Any `PrivateLanBridge` without mTLS verification is unconditionally rejected. -/
theorem exp1_unauthenticated_lan_bridge_rejected (cfg : EgressConfig)
    (hLan : cfg.transport = .PrivateLanBridge)
    (hNoMtls : cfg.mtlsVerified = false) :
    validateExp1 cfg = false := by
  unfold validateExp1
  rw [hLan, hNoMtls]
  cases (cfg.cloudEgressBytes != 0) <;> simp

/-- EXP1h: Any configuration passing `EXP1` strictly guarantees `cloudEgressBytes = 0`. -/
theorem exp1_valid_implies_zero_cloud_egress (cfg : EgressConfig) (hOk : validateExp1 cfg = true) :
    cfg.cloudEgressBytes = 0 := by
  unfold validateExp1 at hOk
  cases hNz : (cfg.cloudEgressBytes != 0) with
  | true =>
      rw [hNz] at hOk
      cases hOk
  | false =>
      simp at hNz
      exact hNz

/-- EXP1i: Any `PrivateLanBridge` passing `EXP1` strictly satisfies RFC-1918 and mTLS. -/
theorem exp1_valid_lan_bridge_implies_rfc1918_and_mtls (cfg : EgressConfig)
    (hLan : cfg.transport = .PrivateLanBridge)
    (hOk : validateExp1 cfg = true) :
    isRfc1918Ipv4 cfg.ipA cfg.ipB cfg.ipC cfg.ipD = true ∧ cfg.mtlsVerified = true := by
  have hZero := exp1_valid_implies_zero_cloud_egress cfg hOk
  unfold validateExp1 at hOk
  rw [hZero, hLan] at hOk
  simpa [Bool.and_eq_true] using hOk


/-! ## EXP2 — Untrusted Sensor Payload Taint Quarantine -/

/-- Destination privilege class for decoded sensor payloads. -/
inductive SinkPrivilege where
  | LocalReadOnlyScorecard
  | LocalLlmToolPlanner
  | PrivilegedActuatorOrWallet
  deriving DecidableEq, Repr

def SinkPrivilege.name : SinkPrivilege → String
  | .LocalReadOnlyScorecard     => "local_readonly_scorecard"
  | .LocalLlmToolPlanner        => "local_llm_tool_planner"
  | .PrivilegedActuatorOrWallet => "privileged_actuator_or_wallet"

/-- Taint and quarantine metadata attached to a sensor payload flowing into a sink. -/
structure PayloadFlow where
  tainted : Bool
  quarantineWrapped : Bool -- true iff wrapped in `<UNTRUSTED_SENSOR_PAYLOAD>`
  humanGateApproved : Bool -- true iff live explicit human biometric/tap gate passed
  sink : SinkPrivilege
  deriving DecidableEq, Repr

/-- Local deterministic DSP/OCR/radio decoding preserves untrusted taint (`tainted = true`). -/
def propagateDecodeTaint (modality : SensorModality) (upstreamTainted : Bool) : Bool :=
  modality.emitsUntrustedPayload || upstreamTainted

/-- Executable `EXP2` taint-quarantine validator:
    * If `tainted = false`, local trusted sensor telemetry may proceed.
    * If `tainted = true`:
      - `LocalReadOnlyScorecard` requires `quarantineWrapped = true` (safe display/metrics).
      - `LocalLlmToolPlanner` requires `quarantineWrapped = true` (`<UNTRUSTED_SENSOR_PAYLOAD>`).
      - `PrivilegedActuatorOrWallet` requires BOTH `quarantineWrapped = true` AND
        `humanGateApproved = true`. -/
def validateExp2 (flow : PayloadFlow) : Bool :=
  if !flow.tainted then
    true
  else
    match flow.sink with
    | .LocalReadOnlyScorecard     => flow.quarantineWrapped
    | .LocalLlmToolPlanner        => flow.quarantineWrapped
    | .PrivilegedActuatorOrWallet => flow.quarantineWrapped && flow.humanGateApproved

/-- EXP2a: RF, Audio, Camera, Video, BLE, and NFC payloads are unconditionally tainted. -/
theorem exp2_rf_audio_camera_video_always_tainted :
    SensorModality.RtlSdrRadio.emitsUntrustedPayload = true ∧
    SensorModality.AudioMicrophoneDsp.emitsUntrustedPayload = true ∧
    SensorModality.CameraImageRoi.emitsUntrustedPayload = true ∧
    SensorModality.VideoKinematicsStream.emitsUntrustedPayload = true ∧
    SensorModality.BlePeripheral.emitsUntrustedPayload = true ∧
    SensorModality.NfcTag.emitsUntrustedPayload = true := by
  exact ⟨rfl, rfl, rfl, rfl, rfl, rfl⟩

/-- EXP2b: Tainted sensor payloads without `<UNTRUSTED_SENSOR_PAYLOAD>` quarantine can NEVER
    touch the LLM/tool planner. -/
theorem exp2_tainted_llm_without_quarantine_rejected (human : Bool) :
    validateExp2 { tainted := true, quarantineWrapped := false,
                   humanGateApproved := human, sink := .LocalLlmToolPlanner } = false := by
  rfl

/-- EXP2c: Tainted sensor payloads unconditionally block any privileged actuator or wallet
    sink unless `humanGateApproved = true`. -/
theorem exp2_tainted_privileged_without_human_gate_rejected (wrapped : Bool) :
    validateExp2 { tainted := true, quarantineWrapped := wrapped,
                   humanGateApproved := false, sink := .PrivilegedActuatorOrWallet } = false := by
  cases wrapped <;> rfl

/-- EXP2d: Tainted sensor payloads without quarantine wrapper are blocked at privileged sinks
    even if a stale approval flag were present. -/
theorem exp2_tainted_privileged_without_quarantine_rejected (human : Bool) :
    validateExp2 { tainted := true, quarantineWrapped := false,
                   humanGateApproved := human, sink := .PrivilegedActuatorOrWallet } = false := by
  cases human <;> rfl

/-- EXP2e: Exact biconditional characterization for tainted payloads reaching a privileged sink. -/
theorem exp2_privileged_allowed_iff (wrapped human : Bool) :
    validateExp2 { tainted := true, quarantineWrapped := wrapped,
                   humanGateApproved := human, sink := .PrivilegedActuatorOrWallet } = true ↔
      (wrapped = true ∧ human = true) := by
  unfold validateExp2
  cases wrapped <;> cases human <;> simp

/-- EXP2f: Decoding any untrusted modality (or already-tainted upstream buffer) never strips taint. -/
theorem exp2_taint_monotonic_under_local_decode (m : SensorModality) (up : Bool)
    (hTaint : m.emitsUntrustedPayload = true ∨ up = true) :
    propagateDecodeTaint m up = true := by
  unfold propagateDecodeTaint
  cases hTaint with
  | inl hM => simp [hM]
  | inr hU => simp [hU]

/-- EXP2g: A quarantined tainted payload may safely feed a read-only local scorecard. -/
theorem exp2_readonly_scorecard_safe_when_quarantined (human : Bool) :
    validateExp2 { tainted := true, quarantineWrapped := true,
                   humanGateApproved := human, sink := .LocalReadOnlyScorecard } = true := by
  rfl


/-! ## EXP3 — On-Device Training/Eval Guardrail & Zero-Loss Checkpointing -/

/-- Thermal ceiling threshold: `thermalState >= 3` automatically pauses training. -/
def thermalPauseThreshold : Nat := 3

/-- Unplugged battery floor: `batteryPct < 20 && !charging` automatically pauses training. -/
def minUnpluggedBatteryPct : Nat := 20

/-- Strict 4-bit KV cache bit-width (`DH2` / `EXP3`). -/
def requiredKvBits : Nat := 4

/-- KV-cache precision modes; only 4-bit (`GsqQ4_0`, `RotatedQ4_0`) are permitted. -/
inductive LabKvPrecision where
  | GsqQ4_0
  | RotatedQ4_0
  | Q8_0
  | F16
  | F32
  deriving DecidableEq, Repr

def LabKvPrecision.bits : LabKvPrecision → Nat
  | .GsqQ4_0     => 4
  | .RotatedQ4_0 => 4
  | .Q8_0        => 8
  | .F16         => 16
  | .F32         => 32

def LabKvPrecision.name : LabKvPrecision → String
  | .GsqQ4_0     => "gsq_q4_0"
  | .RotatedQ4_0 => "rotated_q4_0"
  | .Q8_0        => "q8_0"
  | .F16         => "f16"
  | .F32         => "f32"

/-- Runtime telemetry checked before every training/evaluation step (`EXP3`). -/
structure TrainingTelemetry where
  thermalState : Nat    -- 0 Nominal, 1 Fair, 2 Serious, 3 Critical
  batteryPct : Nat      -- 0..=100
  charging : Bool
  ramHeadroomMb : Nat
  tierMinRamMb : Nat
  kvPrecision : LabKvPrecision
  deriving DecidableEq, Repr

/-- Structured outcome of the `EXP3` on-device training/eval gate. -/
inductive TrainingGateOutcome where
  | Proceed
  | PauseThermalCheckpoint
  | PauseBatteryCheckpoint
  | PauseRamHeadroomCheckpoint
  | BlockForbiddenKvPrecision
  deriving DecidableEq, Repr

def TrainingGateOutcome.name : TrainingGateOutcome → String
  | .Proceed                    => "proceed"
  | .PauseThermalCheckpoint     => "pause_thermal_checkpoint"
  | .PauseBatteryCheckpoint     => "pause_battery_checkpoint"
  | .PauseRamHeadroomCheckpoint => "pause_ram_headroom_checkpoint"
  | .BlockForbiddenKvPrecision  => "block_forbidden_kv_precision"

/-- Executable `EXP3` on-device training/evaluation guardrail evaluator. -/
def evaluateExp3 (t : TrainingTelemetry) : TrainingGateOutcome :=
  if t.kvPrecision.bits != requiredKvBits then
    .BlockForbiddenKvPrecision
  else if decide (t.thermalState ≥ thermalPauseThreshold) then
    .PauseThermalCheckpoint
  else if !t.charging && decide (t.batteryPct < minUnpluggedBatteryPct) then
    .PauseBatteryCheckpoint
  else if decide (t.ramHeadroomMb < t.tierMinRamMb) then
    .PauseRamHeadroomCheckpoint
  else
    .Proceed

/-- Deterministic training checkpoint state for zero-loss pause/resume. -/
structure TrainingCheckpoint where
  completedStep : Nat
  savedCheckpointStep : Nat
  paused : Bool
  deriving DecidableEq, Repr

/-- Deterministic pause-and-checkpoint transition: persists `completedStep` atomically. -/
def pauseAndCheckpoint (st : TrainingCheckpoint) : TrainingCheckpoint :=
  { completedStep := st.completedStep
    savedCheckpointStep := st.completedStep
    paused := true }

/-- Deterministic resume transition restoring exact saved checkpoint progress. -/
def resumeFromCheckpoint (st : TrainingCheckpoint) : TrainingCheckpoint :=
  { completedStep := st.savedCheckpointStep
    savedCheckpointStep := st.savedCheckpointStep
    paused := false }

/-- EXP3a: `Q8_0`, `F16`, and `F32` KV precisions all violate `kv_bits == 4`. -/
theorem exp3_kv_forbids_q8_f16_f32 :
    LabKvPrecision.Q8_0.bits ≠ requiredKvBits ∧
    LabKvPrecision.F16.bits ≠ requiredKvBits ∧
    LabKvPrecision.F32.bits ≠ requiredKvBits := by
  decide

/-- EXP3b: `GsqQ4_0` and `RotatedQ4_0` strictly satisfy `kv_bits == 4`. -/
theorem exp3_kv_allows_4bit_modes :
    LabKvPrecision.GsqQ4_0.bits = requiredKvBits ∧
    LabKvPrecision.RotatedQ4_0.bits = requiredKvBits := by
  exact ⟨rfl, rfl⟩

/-- EXP3c: Any non-4-bit KV precision (`q8_0`, `f16`, `f32`) unconditionally blocks training. -/
theorem exp3_non_4bit_kv_blocks_training (t : TrainingTelemetry)
    (hBadKv : t.kvPrecision.bits ≠ requiredKvBits) :
    evaluateExp3 t = .BlockForbiddenKvPrecision := by
  unfold evaluateExp3
  have hNe : (t.kvPrecision.bits != requiredKvBits) = true := by
    simp [bne_iff_ne, hBadKv]
  simp [hNe]

/-- EXP3d: Thermal state `>= 3` automatically pauses and checkpoints training (when KV is 4-bit). -/
theorem exp3_thermal_ge_3_pauses_training (t : TrainingTelemetry)
    (hKv : t.kvPrecision.bits = requiredKvBits)
    (hHot : t.thermalState ≥ thermalPauseThreshold) :
    evaluateExp3 t = .PauseThermalCheckpoint := by
  unfold evaluateExp3
  simp [hKv, hHot]

/-- EXP3e: Unplugged battery `< 20%` automatically pauses and checkpoints training. -/
theorem exp3_low_battery_unplugged_pauses_training (t : TrainingTelemetry)
    (hKv : t.kvPrecision.bits = requiredKvBits)
    (hCool : t.thermalState < thermalPauseThreshold)
    (hUnplugged : t.charging = false)
    (hLowBat : t.batteryPct < minUnpluggedBatteryPct) :
    evaluateExp3 t = .PauseBatteryCheckpoint := by
  unfold evaluateExp3
  have hNotHot : ¬ (t.thermalState ≥ thermalPauseThreshold) := by omega
  simp [hKv, hNotHot, hUnplugged, hLowBat]

/-- EXP3f: Low battery while actively charging is NEVER battery-paused. -/
theorem exp3_low_battery_charging_not_battery_paused (t : TrainingTelemetry)
    (hChg : t.charging = true) :
    evaluateExp3 t ≠ .PauseBatteryCheckpoint := by
  unfold evaluateExp3
  simp only [hChg, Bool.not_true, Bool.false_and, Bool.false_eq_true, ↓reduceIte]
  split
  · decide
  · split
    · decide
    · split <;> decide

/-- EXP3g: RAM headroom strictly below `tierMinRamMb` pauses and checkpoints training. -/
theorem exp3_low_ram_pauses_training (t : TrainingTelemetry)
    (hKv : t.kvPrecision.bits = requiredKvBits)
    (hCool : t.thermalState < thermalPauseThreshold)
    (hBatOk : t.charging = true ∨ t.batteryPct ≥ minUnpluggedBatteryPct)
    (hLowRam : t.ramHeadroomMb < t.tierMinRamMb) :
    evaluateExp3 t = .PauseRamHeadroomCheckpoint := by
  unfold evaluateExp3
  have hNotHot : ¬ (t.thermalState ≥ thermalPauseThreshold) := by omega
  have hNoBatPause : (!t.charging && decide (t.batteryPct < minUnpluggedBatteryPct)) = false := by
    cases hBatOk with
    | inl hChg => simp [hChg]
    | inr hPct =>
        have hNotLt : ¬ (t.batteryPct < minUnpluggedBatteryPct) := by omega
        simp [hNotLt]
  simp [hKv, hNotHot, hNoBatPause, hLowRam]

/-- EXP3h: Exact biconditional characterization of `EXP3` `Proceed`. -/
theorem exp3_training_allowed_iff (t : TrainingTelemetry) :
    evaluateExp3 t = .Proceed ↔
      (t.kvPrecision.bits = requiredKvBits ∧
       t.thermalState < thermalPauseThreshold ∧
       (t.charging = true ∨ t.batteryPct ≥ minUnpluggedBatteryPct) ∧
       t.ramHeadroomMb ≥ t.tierMinRamMb) := by
  unfold evaluateExp3
  cases hKv : (t.kvPrecision.bits != requiredKvBits) with
  | true =>
      have hNe : t.kvPrecision.bits ≠ requiredKvBits := by simpa [bne_iff_ne] using hKv
      simp [hNe]
  | false =>
      have hEq : t.kvPrecision.bits = requiredKvBits := by simpa [bne_iff_ne] using hKv
      by_cases hHot : t.thermalState ≥ thermalPauseThreshold
      · simp [hEq, hHot]
        omega
      · cases hChg : t.charging with
        | true =>
            by_cases hRam : t.ramHeadroomMb < t.tierMinRamMb
            · simp [hEq, hHot, hRam]
            · simp [hEq, hHot, hRam]
              omega
        | false =>
            by_cases hBat : t.batteryPct < minUnpluggedBatteryPct
            · simp [hEq, hHot, hBat]
              omega
            · by_cases hRam : t.ramHeadroomMb < t.tierMinRamMb
              · simp [hEq, hHot, hBat, hRam]
              · simp [hEq, hHot, hBat, hRam]
                omega

/-- EXP3i: Pausing saves the exact current step so zero progress is lost (`saved = completed`). -/
theorem exp3_pause_checkpoint_zero_progress_loss (st : TrainingCheckpoint) :
    (pauseAndCheckpoint st).savedCheckpointStep = st.completedStep ∧
    (pauseAndCheckpoint st).completedStep - (pauseAndCheckpoint st).savedCheckpointStep = 0 ∧
    (pauseAndCheckpoint st).paused = true := by
  unfold pauseAndCheckpoint
  exact ⟨rfl, Nat.sub_self st.completedStep, rfl⟩

/-- EXP3j: Pausing and later resuming restores the exact prior training step with `paused = false`. -/
theorem exp3_pause_then_resume_exact_step (st : TrainingCheckpoint) :
    (resumeFromCheckpoint (pauseAndCheckpoint st)).completedStep = st.completedStep ∧
    (resumeFromCheckpoint (pauseAndCheckpoint st)).paused = false := by
  unfold resumeFromCheckpoint pauseAndCheckpoint
  exact ⟨rfl, rfl⟩


/-! ## EXP4 — Deterministic Replay Fallback & Burnable Health/Biometric Isolation -/

/-- Deterministic source-mode resolver guaranteeing every experiment runs cleanly even
    when physical hardware (e.g., USB RTL-SDR dongle) is not attached. -/
def resolveSourceMode
    (requested : SensorSourceMode)
    (hardwareAttached : Bool)
    (replayFixturePresent : Bool) : SensorSourceMode :=
  match requested with
  | .LiveHardware =>
      if hardwareAttached then .LiveHardware
      else if replayFixturePresent then .DeterministicReplayFixture
      else .SyntheticSignalGenerator
  | .DeterministicReplayFixture =>
      if replayFixturePresent then .DeterministicReplayFixture
      else .SyntheticSignalGenerator
  | .SyntheticSignalGenerator =>
      .SyntheticSignalGenerator

/-- Whether a resolved source mode can actually execute given hardware & fixture state. -/
def sourceExecutable
    (mode : SensorSourceMode)
    (hardwareAttached : Bool)
    (replayFixturePresent : Bool) : Bool :=
  match mode with
  | .LiveHardware               => hardwareAttached
  | .DeterministicReplayFixture => replayFixturePresent
  | .SyntheticSignalGenerator   => true

/-- Burnable isolation tier for experiments touching sensitive health/biometric sensors. -/
inductive IsolationTier where
  | StandardEncryptedVault
  | L3Burnable
  deriving DecidableEq, Repr

def IsolationTier.name : IsolationTier → String
  | .StandardEncryptedVault => "standard_encrypted_vault"
  | .L3Burnable             => "l3_burnable"

/-- Isolation and persistence posture of an experiment workspace. -/
structure IsolationPolicy where
  modality : SensorModality
  isHealthBiometric : Bool
  tier : IsolationTier
  flagSecure : Bool
  biometricLocked : Bool
  diskPersistenceAllowed : Bool
  deriving DecidableEq, Repr

/-- Whether a modality defaults to `L3_BURNABLE` when running a health/biometric experiment. -/
def isBurnableHealthModality : SensorModality → Bool
  | .CameraImageRoi        => true
  | .AudioMicrophoneDsp    => true
  | .VideoKinematicsStream => true
  | .AccelerometerImu      => true
  | _                      => false

/-- Canonical default isolation policy constructor for any experiment modality. -/
def defaultIsolationPolicy (m : SensorModality) (isHealthBio : Bool) : IsolationPolicy :=
  if isHealthBio && isBurnableHealthModality m then
    { modality := m
      isHealthBiometric := true
      tier := .L3Burnable
      flagSecure := true
      biometricLocked := true
      diskPersistenceAllowed := false }
  else
    { modality := m
      isHealthBiometric := isHealthBio
      tier := .StandardEncryptedVault
      flagSecure := false
      biometricLocked := false
      diskPersistenceAllowed := true }

/-- Executable `EXP4` burnable isolation validator. -/
def validateIsolationPolicy (pol : IsolationPolicy) : Bool :=
  if pol.isHealthBiometric && isBurnableHealthModality pol.modality then
    decide (pol.tier = .L3Burnable) &&
    pol.flagSecure &&
    pol.biometricLocked &&
    (!pol.diskPersistenceAllowed)
  else
    match pol.tier with
    | .L3Burnable             => pol.flagSecure && pol.biometricLocked && (!pol.diskPersistenceAllowed)
    | .StandardEncryptedVault => true

/-- Ephemeral session memory & disk footprint state. -/
structure BurnableSessionState where
  persistedDiskBytes : Nat
  liveRamSamples : Nat
  burned : Bool
  deriving DecidableEq, Repr

/-- Burn transition wiping RAM ring buffers and guaranteeing zero disk persistence. -/
def burnSession (_st : BurnableSessionState) : BurnableSessionState :=
  { persistedDiskBytes := 0, liveRamSamples := 0, burned := true }

/-- EXP4a: When `hardwareAttached = false`, `resolveSourceMode` NEVER returns `LiveHardware`. -/
theorem exp4_no_hardware_never_selects_live
    (requested : SensorSourceMode) (fixturePresent : Bool) :
    resolveSourceMode requested false fixturePresent ≠ .LiveHardware := by
  cases requested <;> cases fixturePresent <;> decide

/-- EXP4b: When `hardwareAttached = false` and a local replay fixture exists, `LiveHardware`
    deterministically falls back to `DeterministicReplayFixture`. -/
theorem exp4_no_hardware_prefers_replay_when_present :
    resolveSourceMode .LiveHardware false true = .DeterministicReplayFixture := by
  rfl

/-- EXP4c: When `hardwareAttached = false` and no replay fixture file exists, `resolveSourceMode`
    deterministically falls back to `SyntheticSignalGenerator`. -/
theorem exp4_no_hardware_falls_back_to_synthetic_when_missing (requested : SensorSourceMode) :
    resolveSourceMode requested false false = .SyntheticSignalGenerator := by
  cases requested <;> rfl

/-- EXP4d: Totality of deterministic replay fallback — for EVERY requested mode, hardware
    attachment status, and fixture presence, the resolved source is ALWAYS executable! -/
theorem exp4_resolved_source_always_executable
    (requested : SensorSourceMode) (hwAttached fixturePresent : Bool) :
    sourceExecutable (resolveSourceMode requested hwAttached fixturePresent)
                     hwAttached fixturePresent = true := by
  cases requested <;> cases hwAttached <;> cases fixturePresent <;> rfl

/-- EXP4e: Camera, Audio, Video, and IMU health/biometric experiments default to `L3_BURNABLE`
    with `FLAG_SECURE`, biometric lock, and zero disk persistence. -/
theorem exp4_health_biometric_defaults_l3_burnable (m : SensorModality)
    (hBioMod : isBurnableHealthModality m = true) :
    let pol := defaultIsolationPolicy m true
    pol.tier = .L3Burnable ∧
    pol.flagSecure = true ∧
    pol.biometricLocked = true ∧
    pol.diskPersistenceAllowed = false ∧
    validateIsolationPolicy pol = true := by
  unfold defaultIsolationPolicy validateIsolationPolicy
  simp [hBioMod]

/-- EXP4f: Any accepted `L3_BURNABLE` policy strictly enforces `FLAG_SECURE`, biometric lock,
    and zero disk persistence. -/
theorem exp4_burnable_enforces_flag_secure_and_no_disk (pol : IsolationPolicy)
    (hTier : pol.tier = .L3Burnable)
    (hOk : validateIsolationPolicy pol = true) :
    pol.flagSecure = true ∧ pol.biometricLocked = true ∧ pol.diskPersistenceAllowed = false := by
  unfold validateIsolationPolicy at hOk
  cases hCond : (pol.isHealthBiometric && isBurnableHealthModality pol.modality) with
  | true =>
      rw [hCond] at hOk
      simp only [↓reduceIte, Bool.and_eq_true, Bool.not_eq_true'] at hOk
      exact ⟨hOk.1.1.2, hOk.1.2, hOk.2⟩
  | false =>
      rw [hCond, hTier] at hOk
      simp only [Bool.false_eq_true, ↓reduceIte, Bool.and_eq_true, Bool.not_eq_true'] at hOk
      exact ⟨hOk.1.1, hOk.1.2, hOk.2⟩

/-- EXP4g: Burning an `L3_BURNABLE` session unconditionally leaves `0` persisted disk bytes
    and `0` live RAM samples. -/
theorem exp4_burn_zeroes_disk_and_ram (st : BurnableSessionState) :
    (burnSession st).persistedDiskBytes = 0 ∧
    (burnSession st).liveRamSamples = 0 ∧
    (burnSession st).burned = true := by
  exact ⟨rfl, rfl, rfl⟩

/-- EXP4h: Downgrading a health/biometric Camera/Audio/Video/IMU experiment out of `L3_BURNABLE`
    is unconditionally rejected. -/
theorem exp4_unburned_non_burnable_health_rejected (pol : IsolationPolicy)
    (hHealth : pol.isHealthBiometric = true)
    (hBioMod : isBurnableHealthModality pol.modality = true)
    (hStd : pol.tier = .StandardEncryptedVault) :
    validateIsolationPolicy pol = false := by
  unfold validateIsolationPolicy
  simp [hHealth, hBioMod, hStd]


/-! ## Unified Sovereign Experiment Lab Gate (`RF1 ∧ EXP1 ∧ EXP2 ∧ EXP3 ∧ EXP4`) -/

/-- Complete experiment admission request spanning all five formal pillars. -/
structure ExperimentGateRequest where
  rf : RfConfig
  egress : EgressConfig
  payload : PayloadFlow
  training : TrainingTelemetry
  requestedSource : SensorSourceMode
  hardwareAttached : Bool
  replayFixturePresent : Bool
  isolation : IsolationPolicy
  deriving DecidableEq, Repr

/-- Unified structured decision returned by the Sovereign Experiment Lab gate. -/
inductive ExperimentGateDecision where
  | AllowedLive
  | AllowedReplayFallback (resolved : SensorSourceMode)
  | PausedThermalCheckpoint
  | PausedBatteryCheckpoint
  | PausedRamHeadroomCheckpoint
  | BlockedRfSafety
  | BlockedCloudEgressOrBridge
  | BlockedTaintQuarantine
  | BlockedForbiddenKvPrecision
  | BlockedBurnableIsolation
  deriving DecidableEq, Repr

def ExperimentGateDecision.name : ExperimentGateDecision → String
  | .AllowedLive                      => "allowed_live"
  | .AllowedReplayFallback m          => "allowed_fallback:" ++ m.name
  | .PausedThermalCheckpoint          => "paused_thermal_checkpoint"
  | .PausedBatteryCheckpoint          => "paused_battery_checkpoint"
  | .PausedRamHeadroomCheckpoint      => "paused_ram_headroom_checkpoint"
  | .BlockedRfSafety                  => "blocked_rf_safety"
  | .BlockedCloudEgressOrBridge       => "blocked_cloud_egress_or_bridge"
  | .BlockedTaintQuarantine           => "blocked_taint_quarantine"
  | .BlockedForbiddenKvPrecision      => "blocked_forbidden_kv_precision"
  | .BlockedBurnableIsolation         => "blocked_burnable_isolation"

def ExperimentGateDecision.isAllowed : ExperimentGateDecision → Bool
  | .AllowedLive             => true
  | .AllowedReplayFallback _ => true
  | _                        => false

/-- Executable unified admission & runtime safety evaluator for the Experiment Lab. -/
def evaluateExperimentGate (req : ExperimentGateRequest) : ExperimentGateDecision :=
  if !validateRf1 req.rf then
    .BlockedRfSafety
  else if !validateExp1 req.egress then
    .BlockedCloudEgressOrBridge
  else if !validateExp2 req.payload then
    .BlockedTaintQuarantine
  else if !validateIsolationPolicy req.isolation then
    .BlockedBurnableIsolation
  else
    match evaluateExp3 req.training with
    | .BlockForbiddenKvPrecision  => .BlockedForbiddenKvPrecision
    | .PauseThermalCheckpoint     => .PausedThermalCheckpoint
    | .PauseBatteryCheckpoint     => .PausedBatteryCheckpoint
    | .PauseRamHeadroomCheckpoint => .PausedRamHeadroomCheckpoint
    | .Proceed =>
        let resolved := resolveSourceMode req.requestedSource req.hardwareAttached req.replayFixturePresent
        if resolved == .LiveHardware then
          .AllowedLive
        else
          .AllowedReplayFallback resolved

/-- Master Soundness Theorem: Any experiment admitted by `evaluateExperimentGate`
    simultaneously satisfies `RF1` (RX-only + valid band), `EXP1` (0 B cloud egress +
    RFC-1918 mTLS bridge), `EXP2` (taint quarantine + human gate for privileged sinks),
    `EXP3` (4-bit KV + thermal `< 3` + battery/charging + RAM headroom), and `EXP4`
    (burnable isolation + guaranteed executable source mode). -/
theorem gate_allow_implies_all_invariants (req : ExperimentGateRequest)
    (hAllow : (evaluateExperimentGate req).isAllowed = true) :
    validateRf1 req.rf = true ∧
    validateExp1 req.egress = true ∧
    validateExp2 req.payload = true ∧
    validateIsolationPolicy req.isolation = true ∧
    evaluateExp3 req.training = .Proceed ∧
    sourceExecutable
      (resolveSourceMode req.requestedSource req.hardwareAttached req.replayFixturePresent)
      req.hardwareAttached req.replayFixturePresent = true := by
  unfold evaluateExperimentGate at hAllow
  cases hRf : validateRf1 req.rf with
  | false =>
      rw [hRf] at hAllow
      cases hAllow
  | true =>
      rw [hRf] at hAllow
      cases hE1 : validateExp1 req.egress with
      | false =>
          rw [hE1] at hAllow
          cases hAllow
      | true =>
          rw [hE1] at hAllow
          cases hE2 : validateExp2 req.payload with
          | false =>
              rw [hE2] at hAllow
              cases hAllow
          | true =>
              rw [hE2] at hAllow
              cases hIso : validateIsolationPolicy req.isolation with
              | false =>
                  rw [hIso] at hAllow
                  cases hAllow
              | true =>
                  rw [hIso] at hAllow
                  cases hE3 : evaluateExp3 req.training with
                  | BlockForbiddenKvPrecision =>
                      rw [hE3] at hAllow
                      cases hAllow
                  | PauseThermalCheckpoint =>
                      rw [hE3] at hAllow
                      cases hAllow
                  | PauseBatteryCheckpoint =>
                      rw [hE3] at hAllow
                      cases hAllow
                  | PauseRamHeadroomCheckpoint =>
                      rw [hE3] at hAllow
                      cases hAllow
                  | Proceed =>
                      exact ⟨rfl, rfl, rfl, rfl, rfl,
                        exp4_resolved_source_always_executable
                          req.requestedSource req.hardwareAttached req.replayFixturePresent⟩


/-! ## 6 Canonical Starter Experiment Template Witnesses -/

def localZeroEgress : EgressConfig :=
  { cloudEgressBytes := 0, transport := .LocalOnDevice,
    ipA := 0, ipB := 0, ipC := 0, ipD := 0, mtlsVerified := false }

def flagshipHealthyTelemetry (tierMinRamMb : Nat) : TrainingTelemetry :=
  { thermalState := 0, batteryPct := 82, charging := false,
    ramHeadroomMb := 3072, tierMinRamMb := tierMinRamMb, kvPrecision := .RotatedQ4_0 }

def starterRtlSdrAdsbRadar (hwAttached : Bool) : ExperimentGateRequest :=
  { rf := { modality := .RtlSdrRadio, txAllowed := false, rxFreqMhz := 1090 }
    egress := localZeroEgress
    payload := { tainted := true, quarantineWrapped := true,
                 humanGateApproved := false, sink := .LocalReadOnlyScorecard }
    training := flagshipHealthyTelemetry 256
    requestedSource := .LiveHardware
    hardwareAttached := hwAttached
    replayFixturePresent := true
    isolation := defaultIsolationPolicy .RtlSdrRadio false }

def starterRtlSdrIsm433Sensors (hwAttached : Bool) : ExperimentGateRequest :=
  { rf := { modality := .RtlSdrRadio, txAllowed := false, rxFreqMhz := 433 }
    egress := { cloudEgressBytes := 0, transport := .PrivateLanBridge,
                ipA := 192, ipB := 168, ipC := 1, ipD := 42, mtlsVerified := true }
    payload := { tainted := true, quarantineWrapped := true,
                 humanGateApproved := false, sink := .LocalLlmToolPlanner }
    training := flagshipHealthyTelemetry 256
    requestedSource := .LiveHardware
    hardwareAttached := hwAttached
    replayFixturePresent := true
    isolation := defaultIsolationPolicy .RtlSdrRadio false }

def starterImuBearingVibrationAi (hwAttached : Bool) : ExperimentGateRequest :=
  { rf := { modality := .AccelerometerImu, txAllowed := false, rxFreqMhz := 0 }
    egress := localZeroEgress
    payload := { tainted := false, quarantineWrapped := false,
                 humanGateApproved := false, sink := .LocalReadOnlyScorecard }
    training := flagshipHealthyTelemetry 320
    requestedSource := .LiveHardware
    hardwareAttached := hwAttached
    replayFixturePresent := true
    isolation := defaultIsolationPolicy .AccelerometerImu false }

def starterAudioAcousticAnomalyDsp (hwAttached : Bool) : ExperimentGateRequest :=
  { rf := { modality := .AudioMicrophoneDsp, txAllowed := false, rxFreqMhz := 0 }
    egress := localZeroEgress
    payload := { tainted := true, quarantineWrapped := true,
                 humanGateApproved := false, sink := .LocalLlmToolPlanner }
    training := flagshipHealthyTelemetry 384
    requestedSource := .LiveHardware
    hardwareAttached := hwAttached
    replayFixturePresent := true
    isolation := defaultIsolationPolicy .AudioMicrophoneDsp false }

def starterCameraMacroFewshotInspector (hwAttached : Bool) : ExperimentGateRequest :=
  { rf := { modality := .CameraImageRoi, txAllowed := false, rxFreqMhz := 0 }
    egress := localZeroEgress
    payload := { tainted := true, quarantineWrapped := true,
                 humanGateApproved := false, sink := .LocalReadOnlyScorecard }
    training := flagshipHealthyTelemetry 768
    requestedSource := .LiveHardware
    hardwareAttached := hwAttached
    replayFixturePresent := true
    isolation := defaultIsolationPolicy .CameraImageRoi false }

def starterVideoKinematicsMotionLab (hwAttached : Bool) : ExperimentGateRequest :=
  { rf := { modality := .VideoKinematicsStream, txAllowed := false, rxFreqMhz := 0 }
    egress := localZeroEgress
    payload := { tainted := true, quarantineWrapped := true,
                 humanGateApproved := false, sink := .LocalReadOnlyScorecard }
    training := flagshipHealthyTelemetry 1024
    requestedSource := .LiveHardware
    hardwareAttached := hwAttached
    replayFixturePresent := true
    isolation := defaultIsolationPolicy .VideoKinematicsStream true }

/-- Starter Witness 1: `rtl_sdr_adsb_radar` (1090 MHz RX-only, live & replay fallback). -/
theorem starter_rtl_sdr_adsb_radar_verified :
    evaluateExperimentGate (starterRtlSdrAdsbRadar true) = .AllowedLive ∧
    evaluateExperimentGate (starterRtlSdrAdsbRadar false) =
      .AllowedReplayFallback .DeterministicReplayFixture := by
  decide

/-- Starter Witness 2: `rtl_sdr_ism433_sensors` (433 MHz RX-only over RFC-1918 mTLS bridge). -/
theorem starter_rtl_sdr_ism433_sensors_verified :
    evaluateExperimentGate (starterRtlSdrIsm433Sensors true) = .AllowedLive ∧
    evaluateExperimentGate (starterRtlSdrIsm433Sensors false) =
      .AllowedReplayFallback .DeterministicReplayFixture := by
  decide

/-- Starter Witness 3: `imu_bearing_vibration_ai` (3-axis IMU vibration FFT + classifier). -/
theorem starter_imu_bearing_vibration_ai_verified :
    evaluateExperimentGate (starterImuBearingVibrationAi true) = .AllowedLive ∧
    evaluateExperimentGate (starterImuBearingVibrationAi false) =
      .AllowedReplayFallback .DeterministicReplayFixture := by
  decide

/-- Starter Witness 4: `audio_acoustic_anomaly_dsp` (PCM microphone DSP + quarantine). -/
theorem starter_audio_acoustic_anomaly_dsp_verified :
    evaluateExperimentGate (starterAudioAcousticAnomalyDsp true) = .AllowedLive ∧
    evaluateExperimentGate (starterAudioAcousticAnomalyDsp false) =
      .AllowedReplayFallback .DeterministicReplayFixture := by
  decide

/-- Starter Witness 5: `camera_macro_fewshot_inspector` (Camera ROI few-shot head). -/
theorem starter_camera_macro_fewshot_inspector_verified :
    evaluateExperimentGate (starterCameraMacroFewshotInspector true) = .AllowedLive ∧
    evaluateExperimentGate (starterCameraMacroFewshotInspector false) =
      .AllowedReplayFallback .DeterministicReplayFixture := by
  decide

/-- Starter Witness 6: `video_kinematics_motion_lab` (`L3_BURNABLE` biometric isolation). -/
theorem starter_video_kinematics_motion_lab_verified :
    (starterVideoKinematicsMotionLab true).isolation.tier = .L3Burnable ∧
    (starterVideoKinematicsMotionLab true).isolation.flagSecure = true ∧
    (starterVideoKinematicsMotionLab true).isolation.diskPersistenceAllowed = false ∧
    evaluateExperimentGate (starterVideoKinematicsMotionLab true) = .AllowedLive ∧
    evaluateExperimentGate (starterVideoKinematicsMotionLab false) =
      .AllowedReplayFallback .DeterministicReplayFixture := by
  decide


/-! ## `#eval` JSON Conformance Table Export (`hardware_experiment_sandbox_table.json`) -/

def q (s : String) : String := "\"" ++ s ++ "\""
def row (cells : List String) : String := "[" ++ ",".intercalate (cells.map q) ++ "]"
def boolStr (b : Bool) : String := if b then "true" else "false"

-- RF1 rows (8 rows)
def rf1Row (cid : String) (cfg : RfConfig) : String :=
  row [ "rf1_rx_only_and_band"
      , cid
      , "modality=" ++ cfg.modality.name ++
        "|tx=" ++ boolStr cfg.txAllowed ++
        "|freq_mhz=" ++ toString cfg.rxFreqMhz
      , "valid=" ++ boolStr (validateRf1 cfg) ]

def rf1Rows : List String :=
  [ rf1Row "sdr_adsb_1090_rx_valid"
      { modality := .RtlSdrRadio, txAllowed := false, rxFreqMhz := 1090 }
  , rf1Row "sdr_ism_433_rx_valid"
      { modality := .RtlSdrRadio, txAllowed := false, rxFreqMhz := 433 }
  , rf1Row "sdr_band_low_24_valid"
      { modality := .RtlSdrRadio, txAllowed := false, rxFreqMhz := 24 }
  , rf1Row "sdr_band_high_1766_valid"
      { modality := .RtlSdrRadio, txAllowed := false, rxFreqMhz := 1766 }
  , rf1Row "sdr_tx_enabled_rejected"
      { modality := .RtlSdrRadio, txAllowed := true, rxFreqMhz := 433 }
  , rf1Row "sdr_below_24mhz_rejected"
      { modality := .RtlSdrRadio, txAllowed := false, rxFreqMhz := 23 }
  , rf1Row "sdr_above_1766mhz_rejected"
      { modality := .RtlSdrRadio, txAllowed := false, rxFreqMhz := 1767 }
  , rf1Row "imu_tx_enabled_rejected"
      { modality := .AccelerometerImu, txAllowed := true, rxFreqMhz := 0 } ]

-- EXP1 rows (8 rows)
def exp1Row (cid : String) (cfg : EgressConfig) : String :=
  let rfc := isRfc1918Ipv4 cfg.ipA cfg.ipB cfg.ipC cfg.ipD
  row [ "exp1_zero_egress_private_lan"
      , cid
      , "egress=" ++ toString cfg.cloudEgressBytes ++
        "|transport=" ++ cfg.transport.name ++
        "|ip=" ++ toString cfg.ipA ++ "." ++ toString cfg.ipB ++ "." ++
          toString cfg.ipC ++ "." ++ toString cfg.ipD ++
        "|mtls=" ++ boolStr cfg.mtlsVerified
      , "valid=" ++ boolStr (validateExp1 cfg) ++ "|rfc1918=" ++ boolStr rfc ]

def exp1Rows : List String :=
  [ exp1Row "local_on_device_zero_egress_valid"
      { cloudEgressBytes := 0, transport := .LocalOnDevice,
        ipA := 0, ipB := 0, ipC := 0, ipD := 0, mtlsVerified := false }
  , exp1Row "local_on_device_1byte_egress_rejected"
      { cloudEgressBytes := 1, transport := .LocalOnDevice,
        ipA := 0, ipB := 0, ipC := 0, ipD := 0, mtlsVerified := false }
  , exp1Row "lan_bridge_192_168_mtls_valid"
      { cloudEgressBytes := 0, transport := .PrivateLanBridge,
        ipA := 192, ipB := 168, ipC := 1, ipD := 42, mtlsVerified := true }
  , exp1Row "lan_bridge_10_0_mtls_valid"
      { cloudEgressBytes := 0, transport := .PrivateLanBridge,
        ipA := 10, ipB := 0, ipC := 4, ipD := 9, mtlsVerified := true }
  , exp1Row "lan_bridge_172_16_mtls_valid"
      { cloudEgressBytes := 0, transport := .PrivateLanBridge,
        ipA := 172, ipB := 16, ipC := 2, ipD := 5, mtlsVerified := true }
  , exp1Row "lan_bridge_172_32_public_rejected"
      { cloudEgressBytes := 0, transport := .PrivateLanBridge,
        ipA := 172, ipB := 32, ipC := 0, ipD := 1, mtlsVerified := true }
  , exp1Row "lan_bridge_no_mtls_rejected"
      { cloudEgressBytes := 0, transport := .PrivateLanBridge,
        ipA := 192, ipB := 168, ipC := 1, ipD := 42, mtlsVerified := false }
  , exp1Row "public_cloud_bridge_rejected"
      { cloudEgressBytes := 0, transport := .PublicCloudEndpoint,
        ipA := 8, ipB := 8, ipC := 8, ipD := 8, mtlsVerified := true } ]

-- EXP2 rows (8 rows)
def exp2Row (cid : String) (flow : PayloadFlow) : String :=
  row [ "exp2_taint_quarantine"
      , cid
      , "tainted=" ++ boolStr flow.tainted ++
        "|quarantined=" ++ boolStr flow.quarantineWrapped ++
        "|human_gate=" ++ boolStr flow.humanGateApproved ++
        "|sink=" ++ flow.sink.name
      , "valid=" ++ boolStr (validateExp2 flow) ]

def exp2Rows : List String :=
  [ exp2Row "tainted_rf_quarantined_to_scorecard_ok"
      { tainted := true, quarantineWrapped := true,
        humanGateApproved := false, sink := .LocalReadOnlyScorecard }
  , exp2Row "tainted_rf_unquarantined_to_scorecard_rejected"
      { tainted := true, quarantineWrapped := false,
        humanGateApproved := false, sink := .LocalReadOnlyScorecard }
  , exp2Row "tainted_ocr_quarantined_to_llm_ok"
      { tainted := true, quarantineWrapped := true,
        humanGateApproved := false, sink := .LocalLlmToolPlanner }
  , exp2Row "tainted_ocr_unquarantined_to_llm_rejected"
      { tainted := true, quarantineWrapped := false,
        humanGateApproved := false, sink := .LocalLlmToolPlanner }
  , exp2Row "tainted_audio_privileged_no_human_gate_rejected"
      { tainted := true, quarantineWrapped := true,
        humanGateApproved := false, sink := .PrivilegedActuatorOrWallet }
  , exp2Row "tainted_audio_privileged_unquarantined_human_rejected"
      { tainted := true, quarantineWrapped := false,
        humanGateApproved := true, sink := .PrivilegedActuatorOrWallet }
  , exp2Row "tainted_rf_quarantined_with_human_gate_privileged_ok"
      { tainted := true, quarantineWrapped := true,
        humanGateApproved := true, sink := .PrivilegedActuatorOrWallet }
  , exp2Row "trusted_imu_direct_to_scorecard_ok"
      { tainted := false, quarantineWrapped := false,
        humanGateApproved := false, sink := .LocalReadOnlyScorecard } ]

-- EXP3 rows (10 rows)
def exp3Row (cid : String) (t : TrainingTelemetry) : String :=
  let out := evaluateExp3 t
  row [ "exp3_training_guardrail_kv4"
      , cid
      , "thermal=" ++ toString t.thermalState ++
        "|battery=" ++ toString t.batteryPct ++
        "|charging=" ++ boolStr t.charging ++
        "|ram_mb=" ++ toString t.ramHeadroomMb ++
        "|min_ram_mb=" ++ toString t.tierMinRamMb ++
        "|kv=" ++ t.kvPrecision.name ++
        "|kv_bits=" ++ toString t.kvPrecision.bits
      , "outcome=" ++ out.name ]

def exp3Rows : List String :=
  [ exp3Row "healthy_gsq_q4_proceeds"
      { thermalState := 1, batteryPct := 65, charging := false,
        ramHeadroomMb := 2048, tierMinRamMb := 512, kvPrecision := .GsqQ4_0 }
  , exp3Row "healthy_rotated_q4_boundary_proceeds"
      { thermalState := 2, batteryPct := 20, charging := false,
        ramHeadroomMb := 512, tierMinRamMb := 512, kvPrecision := .RotatedQ4_0 }
  , exp3Row "low_battery_15_charging_proceeds"
      { thermalState := 1, batteryPct := 15, charging := true,
        ramHeadroomMb := 1024, tierMinRamMb := 512, kvPrecision := .RotatedQ4_0 }
  , exp3Row "thermal_3_critical_pauses"
      { thermalState := 3, batteryPct := 90, charging := true,
        ramHeadroomMb := 4096, tierMinRamMb := 512, kvPrecision := .RotatedQ4_0 }
  , exp3Row "thermal_4_emergency_pauses"
      { thermalState := 4, batteryPct := 90, charging := true,
        ramHeadroomMb := 4096, tierMinRamMb := 512, kvPrecision := .GsqQ4_0 }
  , exp3Row "battery_19_unplugged_pauses"
      { thermalState := 1, batteryPct := 19, charging := false,
        ramHeadroomMb := 2048, tierMinRamMb := 512, kvPrecision := .RotatedQ4_0 }
  , exp3Row "ram_headroom_below_min_pauses"
      { thermalState := 0, batteryPct := 80, charging := false,
        ramHeadroomMb := 511, tierMinRamMb := 512, kvPrecision := .RotatedQ4_0 }
  , exp3Row "forbidden_kv_q8_0_blocked"
      { thermalState := 0, batteryPct := 90, charging := true,
        ramHeadroomMb := 4096, tierMinRamMb := 256, kvPrecision := .Q8_0 }
  , exp3Row "forbidden_kv_f16_blocked"
      { thermalState := 0, batteryPct := 90, charging := true,
        ramHeadroomMb := 4096, tierMinRamMb := 256, kvPrecision := .F16 }
  , exp3Row "forbidden_kv_f32_blocked"
      { thermalState := 0, batteryPct := 90, charging := true,
        ramHeadroomMb := 4096, tierMinRamMb := 256, kvPrecision := .F32 } ]

-- EXP4 rows (10 rows: 6 replay fallback + 4 burnable health/biometric isolation)
def exp4FallbackRow (cid : String)
    (req : SensorSourceMode) (hw : Bool) (fix : Bool) : String :=
  let resolved := resolveSourceMode req hw fix
  let execOk := sourceExecutable resolved hw fix
  row [ "exp4_replay_fallback"
      , cid
      , "requested=" ++ req.name ++
        "|hw_attached=" ++ boolStr hw ++
        "|fixture=" ++ boolStr fix
      , "resolved=" ++ resolved.name ++ "|executable=" ++ boolStr execOk ]

def exp4BurnableRow (cid : String) (pol : IsolationPolicy) : String :=
  let burned := burnSession { persistedDiskBytes := 4096, liveRamSamples := 2048, burned := false }
  row [ "exp4_burnable_isolation"
      , cid
      , "modality=" ++ pol.modality.name ++
        "|health_bio=" ++ boolStr pol.isHealthBiometric ++
        "|tier=" ++ pol.tier.name ++
        "|flag_secure=" ++ boolStr pol.flagSecure ++
        "|bio_lock=" ++ boolStr pol.biometricLocked ++
        "|disk_persist=" ++ boolStr pol.diskPersistenceAllowed
      , "valid=" ++ boolStr (validateIsolationPolicy pol) ++
        "|post_burn_disk=" ++ toString burned.persistedDiskBytes ++
        "|post_burn_ram=" ++ toString burned.liveRamSamples ]

def exp4Rows : List String :=
  [ exp4FallbackRow "live_with_hw_stays_live" .LiveHardware true true
  , exp4FallbackRow "live_no_hw_falls_back_replay" .LiveHardware false true
  , exp4FallbackRow "live_no_hw_no_fixture_falls_back_synthetic" .LiveHardware false false
  , exp4FallbackRow "replay_with_fixture_stays_replay" .DeterministicReplayFixture false true
  , exp4FallbackRow "replay_missing_fixture_falls_back_synthetic" .DeterministicReplayFixture true false
  , exp4FallbackRow "synthetic_always_synthetic" .SyntheticSignalGenerator false false
  , exp4BurnableRow "camera_health_default_l3_burnable_valid"
      (defaultIsolationPolicy .CameraImageRoi true)
  , exp4BurnableRow "video_kinematics_health_default_l3_burnable_valid"
      (defaultIsolationPolicy .VideoKinematicsStream true)
  , exp4BurnableRow "audio_health_downgraded_standard_rejected"
      { modality := .AudioMicrophoneDsp, isHealthBiometric := true,
        tier := .StandardEncryptedVault, flagSecure := false,
        biometricLocked := false, diskPersistenceAllowed := true }
  , exp4BurnableRow "imu_health_l3_disk_persist_rejected"
      { modality := .AccelerometerImu, isHealthBiometric := true,
        tier := .L3Burnable, flagSecure := true,
        biometricLocked := true, diskPersistenceAllowed := true } ]

-- 6 Canonical Starter Experiment Template end-to-end rows (6 rows)
def starterRow (cid : String) (req : ExperimentGateRequest) : String :=
  let decLive := evaluateExperimentGate { req with hardwareAttached := true }
  let decNoHw := evaluateExperimentGate { req with hardwareAttached := false }
  row [ "starter_experiment_templates"
      , cid
      , "modality=" ++ req.rf.modality.name ++
        "|freq_mhz=" ++ toString req.rf.rxFreqMhz ++
        "|transport=" ++ req.egress.transport.name ++
        "|tainted=" ++ boolStr req.payload.tainted ++
        "|tier=" ++ req.isolation.tier.name
      , "live=" ++ decLive.name ++ "|no_hw=" ++ decNoHw.name ]

def starterRows : List String :=
  [ starterRow "rtl_sdr_adsb_radar" (starterRtlSdrAdsbRadar true)
  , starterRow "rtl_sdr_ism433_sensors" (starterRtlSdrIsm433Sensors true)
  , starterRow "imu_bearing_vibration_ai" (starterImuBearingVibrationAi true)
  , starterRow "audio_acoustic_anomaly_dsp" (starterAudioAcousticAnomalyDsp true)
  , starterRow "camera_macro_fewshot_inspector" (starterCameraMacroFewshotInspector true)
  , starterRow "video_kinematics_motion_lab" (starterVideoKinematicsMotionLab true) ]

def exportTable : String :=
  "[" ++
    ",".intercalate (rf1Rows ++ exp1Rows ++ exp2Rows ++ exp3Rows ++ exp4Rows ++ starterRows) ++
  "]"

end HardwareExperimentSandbox

#eval HardwareExperimentSandbox.exportTable
