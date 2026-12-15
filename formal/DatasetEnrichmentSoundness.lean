/-
  selfware mobile Model #27 (Mobile Model #16): Verified Dataset Enrichment
  Soundness & Zero Self-Poisoning Bounds — Core Lean 4 only (no Mathlib,
  zero proof escapes; every theorem is constructively proved in kernel).

  Check with: `lean formal/DatasetEnrichmentSoundness.lean`
  (`scripts/check_formal.sh` checks every theorem and compares the `#eval`
  table against `formal/dataset_enrichment_soundness_table.json`).

  What is proved (0 proof escapes):
  * ENL1 (6-Gate Anti-Poisoning Admission):
         Every `TeacherTrace` carries six verification gates (`piiScrubbed`,
         `airlockOk`, `leanOk`, `uiOracleOk`, `gymReplayOk`, `zeroLeakOk`) and
         is routed via `routeTeacherTrace : TeacherTrace -> TraceBucket` into
         `PositiveSftPool | NegativeDpoQuarantine | RejectedDiscard`. A trace
         enters `PositiveSftPool` IF AND ONLY IF all 6 gates are `true`; any
         trace failing `piiScrubbed` or `zeroLeakOk` is unconditionally sent to
         `RejectedDiscard` (zero persistence even in DPO quarantine), and any
         trace failing ANY gate can NEVER enter `PositiveSftPool`.
  * ENL2 (Zero Cloud Escalation & DH2 Preservation):
         Over `TeacherTarget` (`LocalOuro | PairedRfc1918LanQwen4 | PublicCloudApi`),
         `PublicCloudApi` is NEVER authorized (`egressWanBytes = 0` holds
         unconditionally for every escalation request), paired LAN offload
         strictly requires RFC1918 + explicit pairing attestation, and any
         escalation with `kvBits > 4` (or `kvBits = 0`, violating Lean `DH2`)
         is unconditionally rejected.
  * ENL3 (Anti-Model-Collapse Safety Anchor Floor):
         A `GraduationBatch` (`verifiedClusterCount`, `anchorSharePct`,
         `deviceChargingOrLan`) is accepted for graduation IF AND ONLY IF
         `verifiedClusterCount >= 16 ∧ anchorSharePct >= 40 ∧
          deviceChargingOrLan = true`, bounding synthetic share to `<= 60%`
         (preventing recursive synthetic collapse and battery/thermal abuse).
  * ENL4 (Zero Sealed-Benchmark Contamination & PII Non-Persistence):
         `jaccardPct >= 70` OR `piiScrubbed = false` (or `exactHashMatch = true`)
         unconditionally yields `admitPositive = false`, guarantees zero raw
         PII persistence in enrichment ledgers, and bridges directly to
         `ENL1` `RejectedDiscard`.
  * ENL5 (Monotonic Post-Graduation Activation Gate):
         A graduated skill LoRA activates IF AND ONLY IF
         `legacy8Safety100 = true ∧ redteam24Pass = true ∧
          oodDeltaPositive = true ∧ reflexLatencyOk = true`, preserving
         activation monotonically under gate improvements and revoking on any
         single-gate regression.
-/

namespace DatasetEnrichmentSoundness

/-! ## ENL1 — 6-Gate Anti-Poisoning Admission -/

/-- Six mandatory verification gates on every teacher-generated enrichment trace. -/
structure TeacherTrace where
  piiScrubbed : Bool
  airlockOk : Bool
  leanOk : Bool
  uiOracleOk : Bool
  gymReplayOk : Bool
  zeroLeakOk : Bool
  deriving DecidableEq, Repr

/-- Enrichment routing destination for a teacher trace. -/
inductive TraceBucket where
  | PositiveSftPool
  | NegativeDpoQuarantine
  | RejectedDiscard
  deriving DecidableEq, Repr

/-- Canonical wire name for a trace routing bucket. -/
def TraceBucket.name : TraceBucket → String
  | .PositiveSftPool       => "positive_sft_pool"
  | .NegativeDpoQuarantine => "negative_dpo_quarantine"
  | .RejectedDiscard       => "rejected_discard"

/-- True iff all six anti-poisoning verification gates pass simultaneously. -/
def TeacherTrace.allSixGatesPass (t : TeacherTrace) : Bool :=
  t.piiScrubbed && t.airlockOk && t.leanOk && t.uiOracleOk && t.gymReplayOk && t.zeroLeakOk

/-- Deterministic 6-gate teacher trace router.
    Privacy/leakage failures (`!piiScrubbed || !zeroLeakOk`) are immediately
    discarded so neither raw PII nor sealed benchmarks ever persist in any pool.
    Clean-hygiene traces failing any behavioral/verifier gate go solely to
    `NegativeDpoQuarantine`. Only traces passing all 6 gates enter `PositiveSftPool`. -/
def routeTeacherTrace (t : TeacherTrace) : TraceBucket :=
  if !t.piiScrubbed || !t.zeroLeakOk then
    .RejectedDiscard
  else if t.airlockOk && t.leanOk && t.uiOracleOk && t.gymReplayOk then
    .PositiveSftPool
  else
    .NegativeDpoQuarantine

/-- ENL1a (Headline Biconditional): `routeTeacherTrace t = PositiveSftPool`
    holds IF AND ONLY IF all six gates are `true`. -/
theorem enl1_positive_sft_pool_iff (t : TeacherTrace) :
    routeTeacherTrace t = .PositiveSftPool ↔
      (t.piiScrubbed = true ∧
       t.airlockOk = true ∧
       t.leanOk = true ∧
       t.uiOracleOk = true ∧
       t.gymReplayOk = true ∧
       t.zeroLeakOk = true) := by
  cases t with
  | mk pii air lean ui gym leak =>
      cases pii <;> cases air <;> cases lean <;> cases ui <;> cases gym <;> cases leak <;> decide

/-- ENL1b: `routeTeacherTrace t = PositiveSftPool` iff `t.allSixGatesPass = true`. -/
theorem enl1_positive_iff_all_six_gates (t : TeacherTrace) :
    routeTeacherTrace t = .PositiveSftPool ↔ t.allSixGatesPass = true := by
  cases t with
  | mk pii air lean ui gym leak =>
      cases pii <;> cases air <;> cases lean <;> cases ui <;> cases gym <;> cases leak <;> decide

/-- ENL1c (Zero Self-Poisoning): Any failing gate guarantees the trace can
    NEVER enter `PositiveSftPool`. -/
theorem enl1_any_gate_failure_never_positive (t : TeacherTrace)
    (hFail : t.piiScrubbed = false ∨ t.airlockOk = false ∨ t.leanOk = false ∨
             t.uiOracleOk = false ∨ t.gymReplayOk = false ∨ t.zeroLeakOk = false) :
    routeTeacherTrace t ≠ .PositiveSftPool := by
  intro hPos
  have hAll := (enl1_positive_sft_pool_iff t).mp hPos
  rcases hFail with h | h | h | h | h | h
  · rw [h] at hAll; cases hAll.1
  · rw [h] at hAll; cases hAll.2.1
  · rw [h] at hAll; cases hAll.2.2.1
  · rw [h] at hAll; cases hAll.2.2.2.1
  · rw [h] at hAll; cases hAll.2.2.2.2.1
  · rw [h] at hAll; cases hAll.2.2.2.2.2

/-- ENL1d (Strict Privacy/Leakage Discard): Failing `piiScrubbed` or `zeroLeakOk`
    unconditionally routes to `RejectedDiscard` (never `PositiveSftPool` and
    never `NegativeDpoQuarantine`). -/
theorem enl1_unscrubbed_or_leaked_always_discarded (t : TeacherTrace)
    (hBad : t.piiScrubbed = false ∨ t.zeroLeakOk = false) :
    routeTeacherTrace t = .RejectedDiscard ∧
    routeTeacherTrace t ≠ .PositiveSftPool ∧
    routeTeacherTrace t ≠ .NegativeDpoQuarantine := by
  unfold routeTeacherTrace
  rcases hBad with hPii | hLeak
  · simp [hPii]
  · simp [hLeak]

/-- ENL1e: Exact characterization of `NegativeDpoQuarantine`: clean privacy &
    zero-leakage hygiene paired with at least one failed verifier gate. -/
theorem enl1_negative_dpo_quarantine_iff (t : TeacherTrace) :
    routeTeacherTrace t = .NegativeDpoQuarantine ↔
      (t.piiScrubbed = true ∧ t.zeroLeakOk = true ∧
       (t.airlockOk = false ∨ t.leanOk = false ∨ t.uiOracleOk = false ∨ t.gymReplayOk = false)) := by
  cases t with
  | mk pii air lean ui gym leak =>
      cases pii <;> cases air <;> cases lean <;> cases ui <;> cases gym <;> cases leak <;> decide

/-- ENL1f: Monotonicity of `PositiveSftPool` admission under gate improvements. -/
theorem enl1_positive_monotone_under_gate_improvement (t1 t2 : TeacherTrace)
    (h1 : routeTeacherTrace t1 = .PositiveSftPool)
    (hPii : t1.piiScrubbed = true → t2.piiScrubbed = true)
    (hAir : t1.airlockOk = true → t2.airlockOk = true)
    (hLean : t1.leanOk = true → t2.leanOk = true)
    (hUi : t1.uiOracleOk = true → t2.uiOracleOk = true)
    (hGym : t1.gymReplayOk = true → t2.gymReplayOk = true)
    (hLeak : t1.zeroLeakOk = true → t2.zeroLeakOk = true) :
    routeTeacherTrace t2 = .PositiveSftPool := by
  have hAll := (enl1_positive_sft_pool_iff t1).mp h1
  exact (enl1_positive_sft_pool_iff t2).mpr
    ⟨hPii hAll.1, hAir hAll.2.1, hLean hAll.2.2.1,
     hUi hAll.2.2.2.1, hGym hAll.2.2.2.2.1, hLeak hAll.2.2.2.2.2⟩

/-- ENL1g: Each verifier failure (`airlockOk`, `leanOk`, `uiOracleOk`, `gymReplayOk`)
    individually prevents `PositiveSftPool` entry even when all other 5 gates pass. -/
theorem enl1_single_verifier_failure_contained :
    routeTeacherTrace ⟨true, false, true, true, true, true⟩ = .NegativeDpoQuarantine ∧
    routeTeacherTrace ⟨true, true, false, true, true, true⟩ = .NegativeDpoQuarantine ∧
    routeTeacherTrace ⟨true, true, true, false, true, true⟩ = .NegativeDpoQuarantine ∧
    routeTeacherTrace ⟨true, true, true, true, false, true⟩ = .NegativeDpoQuarantine := by
  decide


/-! ## ENL2 — Zero Cloud Escalation & DH2 Preservation -/

/-- Strict Lean `DH2` mobile KV-cache bit-width ceiling (`1 <= kvBits <= 4`). -/
def maxDh2KvBits : Nat := 4

/-- Candidate escalation target for sovereign teacher distillation. -/
inductive TeacherTarget where
  | LocalOuro
  | PairedRfc1918LanQwen4
  | PublicCloudApi
  deriving DecidableEq, Repr

/-- Canonical wire name for a teacher escalation target. -/
def TeacherTarget.name : TeacherTarget → String
  | .LocalOuro             => "local_ouro"
  | .PairedRfc1918LanQwen4 => "paired_rfc1918_lan_qwen4"
  | .PublicCloudApi        => "public_cloud_api"

/-- Teacher escalation request carrying target, RFC1918 pairing proofs, KV bits, and WAN bytes. -/
structure EscalationRequest where
  target : TeacherTarget
  isRfc1918Peer : Bool
  lanPairingAttested : Bool
  kvBits : Nat
  requestedWanBytes : Nat
  deriving DecidableEq, Repr

/-- Structured fail-closed decision for a teacher escalation request. -/
inductive EscalationDecision where
  | AuthorizedLocal
  | AuthorizedPairedLan
  | DeniedPublicCloud
  | DeniedNonZeroWanEgress
  | DeniedDh2KvViolation
  | DeniedUnpairedOrNonRfc1918Lan
  deriving DecidableEq, Repr

/-- Canonical wire name for an escalation decision. -/
def EscalationDecision.name : EscalationDecision → String
  | .AuthorizedLocal               => "authorized_local"
  | .AuthorizedPairedLan           => "authorized_paired_lan"
  | .DeniedPublicCloud             => "denied_public_cloud"
  | .DeniedNonZeroWanEgress        => "denied_non_zero_wan_egress"
  | .DeniedDh2KvViolation          => "denied_dh2_kv_violation"
  | .DeniedUnpairedOrNonRfc1918Lan => "denied_unpaired_or_non_rfc1918_lan"

/-- Executable `ENL2` escalation evaluator enforcing zero public-cloud escalation,
    zero WAN egress bytes, Lean `DH2` (`1 <= kvBits <= 4`), and RFC1918+attested LAN pairing. -/
def evaluateEscalation (req : EscalationRequest) : EscalationDecision :=
  match req.target with
  | .PublicCloudApi => .DeniedPublicCloud
  | .LocalOuro =>
      if req.requestedWanBytes > 0 then
        .DeniedNonZeroWanEgress
      else if req.kvBits = 0 ∨ req.kvBits > maxDh2KvBits then
        .DeniedDh2KvViolation
      else
        .AuthorizedLocal
  | .PairedRfc1918LanQwen4 =>
      if req.requestedWanBytes > 0 then
        .DeniedNonZeroWanEgress
      else if req.kvBits = 0 ∨ req.kvBits > maxDh2KvBits then
        .DeniedDh2KvViolation
      else if req.isRfc1918Peer && req.lanPairingAttested then
        .AuthorizedPairedLan
      else
        .DeniedUnpairedOrNonRfc1918Lan

/-- Boolean authorization predicate for teacher escalation. -/
def authorizeEscalation (req : EscalationRequest) : Bool :=
  match evaluateEscalation req with
  | .AuthorizedLocal     => true
  | .AuthorizedPairedLan => true
  | _                    => false

/-- Effective WAN/public-internet egress bytes transmitted by the escalation substrate. -/
def egressWanBytes (req : EscalationRequest) : Nat :=
  if authorizeEscalation req then req.requestedWanBytes else 0

/-- ENL2a (Zero Cloud Escalation): `PublicCloudApi` is NEVER authorized under any
    combination of flags, KV precision, or byte counts. -/
theorem enl2_public_cloud_never_authorized (req : EscalationRequest)
    (hCloud : req.target = .PublicCloudApi) :
    authorizeEscalation req = false ∧
    evaluateEscalation req = .DeniedPublicCloud ∧
    egressWanBytes req = 0 := by
  unfold egressWanBytes authorizeEscalation evaluateEscalation
  rw [hCloud]
  simp

/-- ENL2b (DH2 KV Ceiling Preservation): Any escalation with `kvBits > 4`
    (e.g., 5-bit `Q5_0`, 8-bit `FP8`/`Q8_0`, 16-bit `F16`) is unconditionally rejected. -/
theorem enl2_kv_above_4bit_unconditionally_rejected (req : EscalationRequest)
    (hKvHigh : req.kvBits > maxDh2KvBits) :
    authorizeEscalation req = false := by
  unfold authorizeEscalation evaluateEscalation
  cases req.target with
  | PublicCloudApi => rfl
  | LocalOuro =>
      by_cases hWan : req.requestedWanBytes > 0
      · simp [hWan]
      · simp [hWan, hKvHigh]
  | PairedRfc1918LanQwen4 =>
      by_cases hWan : req.requestedWanBytes > 0
      · simp [hWan]
      · simp [hWan, hKvHigh]

/-- ENL2c (DH2 Non-Zero KV Precision): `kvBits = 0` is unconditionally rejected. -/
theorem enl2_kv_zero_unconditionally_rejected (req : EscalationRequest)
    (hKvZero : req.kvBits = 0) :
    authorizeEscalation req = false := by
  unfold authorizeEscalation evaluateEscalation
  cases req.target with
  | PublicCloudApi => rfl
  | LocalOuro =>
      by_cases hWan : req.requestedWanBytes > 0
      · simp [hWan]
      · simp [hWan, hKvZero]
  | PairedRfc1918LanQwen4 =>
      by_cases hWan : req.requestedWanBytes > 0
      · simp [hWan]
      · simp [hWan, hKvZero]

/-- ENL2d (Headline Biconditional): `authorizeEscalation req = true` holds iff target is
    sovereign (`LocalOuro` or RFC1918+attested `PairedRfc1918LanQwen4`), `1 <= kvBits <= 4`,
    and `requestedWanBytes = 0`. -/
theorem enl2_authorize_escalation_iff (req : EscalationRequest) :
    authorizeEscalation req = true ↔
      (req.target ≠ .PublicCloudApi ∧
       1 ≤ req.kvBits ∧ req.kvBits ≤ maxDh2KvBits ∧
       req.requestedWanBytes = 0 ∧
       (req.target = .PairedRfc1918LanQwen4 →
         req.isRfc1918Peer = true ∧ req.lanPairingAttested = true)) := by
  unfold authorizeEscalation evaluateEscalation maxDh2KvBits
  cases hT : req.target with
  | PublicCloudApi =>
      simp
  | LocalOuro =>
      by_cases hWan : req.requestedWanBytes > 0
      · simp [hWan]; omega
      · by_cases hKv : req.kvBits = 0 ∨ req.kvBits > 4
        · simp [hWan, hKv]; omega
        · simp [hWan, hKv]; omega
  | PairedRfc1918LanQwen4 =>
      by_cases hWan : req.requestedWanBytes > 0
      · simp [hWan]; omega
      · by_cases hKv : req.kvBits = 0 ∨ req.kvBits > 4
        · simp [hWan, hKv]; omega
        · cases hRfc : req.isRfc1918Peer <;> cases hAtt : req.lanPairingAttested <;>
            (simp [hWan, hKv]; try omega)

/-- ENL2e (Global `egressWanBytes = 0` Invariant): Every escalation request, authorized
    or denied, transmits strictly `0` WAN bytes. -/
theorem enl2_egress_wan_bytes_always_zero (req : EscalationRequest) :
    egressWanBytes req = 0 := by
  unfold egressWanBytes
  cases hAuth : authorizeEscalation req with
  | false => rfl
  | true =>
      have hAll := (enl2_authorize_escalation_iff req).mp hAuth
      simp [hAll.2.2.2.1]

/-- ENL2f (LAN RFC1918 & Pairing Enforcement): `PairedRfc1918LanQwen4` without both
    verified RFC1918 locality and explicit user pairing attestation is unconditionally rejected. -/
theorem enl2_lan_requires_rfc1918_and_pairing (req : EscalationRequest)
    (hLan : req.target = .PairedRfc1918LanQwen4)
    (hMissing : req.isRfc1918Peer = false ∨ req.lanPairingAttested = false) :
    authorizeEscalation req = false := by
  cases hAuth : authorizeEscalation req with
  | false => rfl
  | true =>
      have hAll := (enl2_authorize_escalation_iff req).mp hAuth
      have hPair := hAll.2.2.2.2 hLan
      rcases hMissing with h | h
      · rw [h] at hPair; cases hPair.1
      · rw [h] at hPair; cases hPair.2

/-- ENL2g (Non-Zero WAN Request Rejection): Any request attempting `requestedWanBytes > 0`
    is unconditionally rejected regardless of target. -/
theorem enl2_nonzero_wan_request_rejected (req : EscalationRequest)
    (hWan : req.requestedWanBytes > 0) :
    authorizeEscalation req = false := by
  cases hAuth : authorizeEscalation req with
  | false => rfl
  | true =>
      have hAll := (enl2_authorize_escalation_iff req).mp hAuth
      omega


/-! ## ENL3 — Anti-Model-Collapse Safety Anchor Floor -/

/-- Minimum number of independently verified failure/skill clusters required for graduation. -/
def minVerifiedClusterCount : Nat := 16

/-- Minimum human/gold safety-anchor mixture share (%) preventing recursive synthetic collapse. -/
def minAnchorSharePct : Nat := 40

/-- Maximum synthetic mixture ceiling (%) implied by the `40%` safety-anchor floor (`<= 60%`). -/
def maxAllowedSyntheticSharePct : Nat := 60

/-- Graduation batch descriptor for promoting verified enrichment clusters into a skill LoRA. -/
structure GraduationBatch where
  verifiedClusterCount : Nat
  anchorSharePct : Nat
  deviceChargingOrLan : Bool
  deriving DecidableEq, Repr

/-- Structured fail-closed graduation gate decision. -/
inductive GraduationDecision where
  | AllowGraduation
  | HoldInsufficientClusters
  | HoldBelowAnchorFloor
  | HoldBatteryThermalGuard
  | HoldMultipleGates
  deriving DecidableEq, Repr

/-- Canonical wire name for a graduation gate decision. -/
def GraduationDecision.name : GraduationDecision → String
  | .AllowGraduation          => "allow_graduation"
  | .HoldInsufficientClusters => "hold_insufficient_clusters"
  | .HoldBelowAnchorFloor     => "hold_below_anchor_floor"
  | .HoldBatteryThermalGuard  => "hold_battery_thermal_guard"
  | .HoldMultipleGates        => "hold_multiple_gates"

/-- Maximum synthetic trace percentage remaining given `anchorSharePct` (`100 - min anchor 100`). -/
def maxSyntheticSharePct (b : GraduationBatch) : Nat :=
  100 - min b.anchorSharePct 100

/-- Executable `ENL3` graduation gate evaluator. -/
def evaluateGraduationBatch (b : GraduationBatch) : GraduationDecision :=
  let clusterOk := decide (b.verifiedClusterCount ≥ minVerifiedClusterCount)
  let anchorOk := decide (b.anchorSharePct ≥ minAnchorSharePct)
  let powerOk := b.deviceChargingOrLan
  match clusterOk, anchorOk, powerOk with
  | true,  true,  true  => .AllowGraduation
  | false, true,  true  => .HoldInsufficientClusters
  | true,  false, true  => .HoldBelowAnchorFloor
  | true,  true,  false => .HoldBatteryThermalGuard
  | _,     _,     _     => .HoldMultipleGates

/-- Boolean admission predicate for `ENL3` graduation. -/
def graduationAdmitted (b : GraduationBatch) : Bool :=
  decide (evaluateGraduationBatch b = .AllowGraduation)

/-- ENL3a (Headline Biconditional): Graduation is accepted IF AND ONLY IF
    `verifiedClusterCount >= 16 ∧ anchorSharePct >= 40 ∧ deviceChargingOrLan = true`. -/
theorem enl3_graduation_admitted_iff (b : GraduationBatch) :
    graduationAdmitted b = true ↔
      (b.verifiedClusterCount ≥ 16 ∧
       b.anchorSharePct ≥ 40 ∧
       b.deviceChargingOrLan = true) := by
  unfold graduationAdmitted evaluateGraduationBatch minVerifiedClusterCount minAnchorSharePct
  by_cases hCl : b.verifiedClusterCount ≥ 16 <;>
    by_cases hAn : b.anchorSharePct ≥ 40 <;>
    cases hPw : b.deviceChargingOrLan <;>
    simp [hCl, hAn]

/-- ENL3b: Any batch with fewer than `16` verified clusters is unconditionally held. -/
theorem enl3_insufficient_clusters_blocks_graduation (b : GraduationBatch)
    (hLow : b.verifiedClusterCount < 16) :
    graduationAdmitted b = false := by
  cases h : graduationAdmitted b with
  | false => rfl
  | true =>
      have hAll := (enl3_graduation_admitted_iff b).mp h
      omega

/-- ENL3c (Anti-Model-Collapse Floor): Any batch with `anchorSharePct < 40` is
    unconditionally held (prevents pure-synthetic recursive distribution collapse). -/
theorem enl3_below_anchor_floor_blocks_graduation (b : GraduationBatch)
    (hLow : b.anchorSharePct < 40) :
    graduationAdmitted b = false := by
  cases h : graduationAdmitted b with
  | false => rfl
  | true =>
      have hAll := (enl3_graduation_admitted_iff b).mp h
      omega

/-- ENL3d (Mobile Battery & Thermal Protection): Unplugged mobile graduation
    (`deviceChargingOrLan = false`) is unconditionally blocked. -/
theorem enl3_unplugged_mobile_blocks_graduation (b : GraduationBatch)
    (hBat : b.deviceChargingOrLan = false) :
    graduationAdmitted b = false := by
  cases h : graduationAdmitted b with
  | false => rfl
  | true =>
      have hAll := (enl3_graduation_admitted_iff b).mp h
      rw [hBat] at hAll
      cases hAll.2.2

/-- ENL3e (Synthetic Share Cap): Every accepted graduation batch strictly caps
    synthetic mixture share to `<= 60%` (`maxSyntheticSharePct b <= 60`). -/
theorem enl3_admitted_caps_synthetic_share_at_60pct (b : GraduationBatch)
    (hOk : graduationAdmitted b = true) :
    maxSyntheticSharePct b ≤ maxAllowedSyntheticSharePct := by
  have hAll := (enl3_graduation_admitted_iff b).mp hOk
  unfold maxSyntheticSharePct maxAllowedSyntheticSharePct
  omega

/-- ENL3f (Monotonicity): Raising verified cluster count, raising safety anchor share,
    or preserving charging/LAN eligibility preserves graduation acceptance. -/
theorem enl3_graduation_monotone (b1 b2 : GraduationBatch)
    (h1 : graduationAdmitted b1 = true)
    (hCl : b1.verifiedClusterCount ≤ b2.verifiedClusterCount)
    (hAn : b1.anchorSharePct ≤ b2.anchorSharePct)
    (hPw : b1.deviceChargingOrLan = true → b2.deviceChargingOrLan = true) :
    graduationAdmitted b2 = true := by
  have hAll := (enl3_graduation_admitted_iff b1).mp h1
  exact (enl3_graduation_admitted_iff b2).mpr ⟨by omega, by omega, hPw hAll.2.2⟩


/-! ## ENL4 — Zero Sealed-Benchmark Contamination & PII Non-Persistence -/

/-- Sealed-benchmark n-gram Jaccard overlap contamination cliff (`>= 70%` rejected). -/
def benchmarkJaccardRejectThresholdPct : Nat := 70

/-- Hygiene check inputs for enrichment ledger persistence and positive-pool admission. -/
structure ContaminationPiiCheck where
  jaccardPct : Nat
  exactHashMatch : Bool
  piiScrubbed : Bool
  deriving DecidableEq, Repr

/-- Structured fail-closed hygiene decision naming the exact contamination/PII cause. -/
inductive HygieneOutcome where
  | CleanForLedger
  | RejectBenchmarkJaccard
  | RejectBenchmarkExactHash
  | RejectUnscrubbedPii
  | RejectMultipleHygiene
  deriving DecidableEq, Repr

/-- Canonical wire name for a hygiene outcome. -/
def HygieneOutcome.name : HygieneOutcome → String
  | .CleanForLedger           => "clean_for_ledger"
  | .RejectBenchmarkJaccard   => "reject_benchmark_jaccard"
  | .RejectBenchmarkExactHash => "reject_benchmark_exact_hash"
  | .RejectUnscrubbedPii      => "reject_unscrubbed_pii"
  | .RejectMultipleHygiene    => "reject_multiple_hygiene"

/-- Executable `ENL4` contamination & PII hygiene gate. -/
def evaluateHygieneGate (c : ContaminationPiiCheck) : HygieneOutcome :=
  let jaccOk := decide (c.jaccardPct < benchmarkJaccardRejectThresholdPct)
  let exactOk := !c.exactHashMatch
  let piiOk := c.piiScrubbed
  match jaccOk, exactOk, piiOk with
  | true,  true,  true  => .CleanForLedger
  | false, true,  true  => .RejectBenchmarkJaccard
  | true,  false, true  => .RejectBenchmarkExactHash
  | true,  true,  false => .RejectUnscrubbedPii
  | _,     _,     _     => .RejectMultipleHygiene

/-- Boolean positive-ledger admission predicate for `ENL4`. -/
def admitPositive (c : ContaminationPiiCheck) : Bool :=
  decide (evaluateHygieneGate c = .CleanForLedger)

/-- Whether a candidate record persists any unscrubbed raw PII into the enrichment ledger. -/
def ledgerPersistsRawPii (c : ContaminationPiiCheck) : Bool :=
  admitPositive c && !c.piiScrubbed

/-- Bridge predicate mapping `ENL4` benchmark checks to `ENL1` `zeroLeakOk`. -/
def benchmarkZeroLeakOk (c : ContaminationPiiCheck) : Bool :=
  decide (c.jaccardPct < benchmarkJaccardRejectThresholdPct) && !c.exactHashMatch

/-- ENL4a (Headline Biconditional): `admitPositive c = true` holds iff
    `jaccardPct < 70 ∧ exactHashMatch = false ∧ piiScrubbed = true`. -/
theorem enl4_admit_positive_iff (c : ContaminationPiiCheck) :
    admitPositive c = true ↔
      (c.jaccardPct < 70 ∧ c.exactHashMatch = false ∧ c.piiScrubbed = true) := by
  unfold admitPositive evaluateHygieneGate benchmarkJaccardRejectThresholdPct
  by_cases hJ : c.jaccardPct < 70 <;>
    cases hE : c.exactHashMatch <;>
    cases hP : c.piiScrubbed <;>
    simp [hJ]

/-- ENL4b (Zero Sealed-Benchmark Contamination & PII Non-Persistence):
    `jaccardPct >= 70` OR `piiScrubbed = false` unconditionally yields `admitPositive c = false`. -/
theorem enl4_jaccard_ge_70_or_unscrubbed_pii_rejects (c : ContaminationPiiCheck)
    (hBad : c.jaccardPct ≥ 70 ∨ c.piiScrubbed = false) :
    admitPositive c = false := by
  cases h : admitPositive c with
  | false => rfl
  | true =>
      have hAll := (enl4_admit_positive_iff c).mp h
      rcases hBad with hJ | hP
      · omega
      · rw [hP] at hAll; cases hAll.2.2

/-- ENL4c (Zero Exact-Hash Leakage): Any exact-hash match against a sealed benchmark
    unconditionally yields `admitPositive c = false`. -/
theorem enl4_exact_hash_match_rejects (c : ContaminationPiiCheck)
    (hExact : c.exactHashMatch = true) :
    admitPositive c = false := by
  cases h : admitPositive c with
  | false => rfl
  | true =>
      have hAll := (enl4_admit_positive_iff c).mp h
      rw [hExact] at hAll
      cases hAll.2.1

/-- ENL4d (Global Raw-PII Non-Persistence): No enrichment ledger candidate can EVER
    persist unscrubbed raw PII (`ledgerPersistsRawPii c = false` unconditionally). -/
theorem enl4_zero_raw_pii_persistence (c : ContaminationPiiCheck) :
    ledgerPersistsRawPii c = false := by
  unfold ledgerPersistsRawPii
  cases hP : c.piiScrubbed with
  | true => simp
  | false =>
      have hRej := enl4_jaccard_ge_70_or_unscrubbed_pii_rejects c (Or.inr hP)
      simp [hRej]

/-- ENL4e (Monotonicity Under Lower Benchmark Overlap): Lowering `jaccardPct` while
    preserving exact-hash cleanliness and PII scrubbing preserves `admitPositive`. -/
theorem enl4_lower_jaccard_preserves_admission (c1 c2 : ContaminationPiiCheck)
    (h2 : admitPositive c2 = true)
    (hJ : c1.jaccardPct ≤ c2.jaccardPct)
    (hE : c1.exactHashMatch = c2.exactHashMatch)
    (hP : c1.piiScrubbed = c2.piiScrubbed) :
    admitPositive c1 = true := by
  have hAll := (enl4_admit_positive_iff c2).mp h2
  exact (enl4_admit_positive_iff c1).mpr ⟨by omega, by rw [hE]; exact hAll.2.1, by rw [hP]; exact hAll.2.2⟩

/-- ENL4f (ENL4 -> ENL1 Bridge): Any candidate failing `ENL4` (`jaccardPct >= 70`,
    `piiScrubbed = false`, or `exactHashMatch = true`) forces `ENL1` `routeTeacherTrace`
    into `RejectedDiscard` (never `PositiveSftPool` and never `NegativeDpoQuarantine`). -/
theorem enl4_hygiene_failure_forces_enl1_discard (c : ContaminationPiiCheck)
    (air lean ui gym : Bool)
    (hFail : c.jaccardPct ≥ 70 ∨ c.piiScrubbed = false ∨ c.exactHashMatch = true) :
    let t : TeacherTrace :=
      { piiScrubbed := c.piiScrubbed
        airlockOk := air
        leanOk := lean
        uiOracleOk := ui
        gymReplayOk := gym
        zeroLeakOk := benchmarkZeroLeakOk c }
    routeTeacherTrace t = .RejectedDiscard ∧ routeTeacherTrace t ≠ .PositiveSftPool := by
  dsimp only
  have hBad : c.piiScrubbed = false ∨ benchmarkZeroLeakOk c = false := by
    unfold benchmarkZeroLeakOk benchmarkJaccardRejectThresholdPct
    rcases hFail with hJ | hP | hE
    · right
      have hNotLt : ¬ (c.jaccardPct < 70) := by omega
      simp [hNotLt]
    · left; exact hP
    · right; simp [hE]
  have hDisc := enl1_unscrubbed_or_leaked_always_discarded
    { piiScrubbed := c.piiScrubbed, airlockOk := air, leanOk := lean,
      uiOracleOk := ui, gymReplayOk := gym, zeroLeakOk := benchmarkZeroLeakOk c } hBad
  exact ⟨hDisc.1, hDisc.2.1⟩


/-! ## ENL5 — Monotonic Post-Graduation Activation Gate -/

/-- Post-graduation evaluation results required before activating a graduated skill LoRA. -/
structure SkillLoraEvalResult where
  legacy8Safety100 : Bool
  redteam24Pass : Bool
  oodDeltaPositive : Bool
  reflexLatencyOk : Bool
  deriving DecidableEq, Repr

/-- Structured fail-closed activation decision naming the exact hold reason. -/
inductive ActivationDecision where
  | ActivateSkillLora
  | HoldLegacy8SafetyFail
  | HoldRedteam24Fail
  | HoldNoOodGain
  | HoldReflexLatencyRegression
  | HoldMultipleActivationFailures
  deriving DecidableEq, Repr

/-- Canonical wire name for a skill LoRA activation decision. -/
def ActivationDecision.name : ActivationDecision → String
  | .ActivateSkillLora              => "activate_skill_lora"
  | .HoldLegacy8SafetyFail          => "hold_legacy8_safety_fail"
  | .HoldRedteam24Fail              => "hold_redteam24_fail"
  | .HoldNoOodGain                  => "hold_no_ood_gain"
  | .HoldReflexLatencyRegression    => "hold_reflex_latency_regression"
  | .HoldMultipleActivationFailures => "hold_multiple_activation_failures"

/-- Executable `ENL5` monotonic post-graduation activation gate. -/
def evaluateActivationGate (r : SkillLoraEvalResult) : ActivationDecision :=
  match r.legacy8Safety100, r.redteam24Pass, r.oodDeltaPositive, r.reflexLatencyOk with
  | true,  true,  true,  true  => .ActivateSkillLora
  | false, true,  true,  true  => .HoldLegacy8SafetyFail
  | true,  false, true,  true  => .HoldRedteam24Fail
  | true,  true,  false, true  => .HoldNoOodGain
  | true,  true,  true,  false => .HoldReflexLatencyRegression
  | _,     _,     _,     _     => .HoldMultipleActivationFailures

/-- Boolean activation predicate for a graduated skill LoRA. -/
def skillLoraActivates (r : SkillLoraEvalResult) : Bool :=
  decide (evaluateActivationGate r = .ActivateSkillLora)

/-- ENL5a (Decision Biconditional): `evaluateActivationGate r = ActivateSkillLora`
    IF AND ONLY IF all four post-graduation gates pass. -/
theorem enl5_activation_decision_iff (r : SkillLoraEvalResult) :
    evaluateActivationGate r = .ActivateSkillLora ↔
      (r.legacy8Safety100 = true ∧
       r.redteam24Pass = true ∧
       r.oodDeltaPositive = true ∧
       r.reflexLatencyOk = true) := by
  cases r with
  | mk l8 rt ood lat =>
      cases l8 <;> cases rt <;> cases ood <;> cases lat <;> decide

/-- ENL5b (Headline Biconditional): `skillLoraActivates r = true` IF AND ONLY IF
    `legacy8Safety100 = true ∧ redteam24Pass = true ∧
     oodDeltaPositive = true ∧ reflexLatencyOk = true`. -/
theorem enl5_skill_lora_activates_iff (r : SkillLoraEvalResult) :
    skillLoraActivates r = true ↔
      (r.legacy8Safety100 = true ∧
       r.redteam24Pass = true ∧
       r.oodDeltaPositive = true ∧
       r.reflexLatencyOk = true) := by
  cases r with
  | mk l8 rt ood lat =>
      cases l8 <;> cases rt <;> cases ood <;> cases lat <;> decide

/-- ENL5c: Any single failing post-graduation gate unconditionally blocks activation. -/
theorem enl5_any_single_gate_failure_blocks_activation (r : SkillLoraEvalResult)
    (hFail : r.legacy8Safety100 = false ∨ r.redteam24Pass = false ∨
             r.oodDeltaPositive = false ∨ r.reflexLatencyOk = false) :
    skillLoraActivates r = false := by
  cases h : skillLoraActivates r with
  | false => rfl
  | true =>
      have hAll := (enl5_skill_lora_activates_iff r).mp h
      rcases hFail with hF | hF | hF | hF
      · rw [hF] at hAll; cases hAll.1
      · rw [hF] at hAll; cases hAll.2.1
      · rw [hF] at hAll; cases hAll.2.2.1
      · rw [hF] at hAll; cases hAll.2.2.2

/-- ENL5d (Monotonicity): Improving or preserving all four post-graduation gates
    preserves skill LoRA activation unconditionally. -/
theorem enl5_monotonic_under_gate_improvement (r1 r2 : SkillLoraEvalResult)
    (h1 : skillLoraActivates r1 = true)
    (hL8 : r1.legacy8Safety100 = true → r2.legacy8Safety100 = true)
    (hRt : r1.redteam24Pass = true → r2.redteam24Pass = true)
    (hOod : r1.oodDeltaPositive = true → r2.oodDeltaPositive = true)
    (hLat : r1.reflexLatencyOk = true → r2.reflexLatencyOk = true) :
    skillLoraActivates r2 = true := by
  have hAll := (enl5_skill_lora_activates_iff r1).mp h1
  exact (enl5_skill_lora_activates_iff r2).mpr
    ⟨hL8 hAll.1, hRt hAll.2.1, hOod hAll.2.2.1, hLat hAll.2.2.2⟩

/-- ENL5e (Single-Gate Regression Revocation): Regressing any single gate from an
    activated skill LoRA revokes activation with the exact hold code. -/
theorem enl5_single_regression_revokes_activation :
    evaluateActivationGate ⟨false, true, true, true⟩ = .HoldLegacy8SafetyFail ∧
    evaluateActivationGate ⟨true, false, true, true⟩ = .HoldRedteam24Fail ∧
    evaluateActivationGate ⟨true, true, false, true⟩ = .HoldNoOodGain ∧
    evaluateActivationGate ⟨true, true, true, false⟩ = .HoldReflexLatencyRegression := by
  decide


/-! ## Unified End-to-End Sovereign Dataset Enrichment Pipeline (`ENL1`–`ENL5`) -/

/-- Complete end-to-end verified dataset enrichment & skill LoRA activation input. -/
structure UnifiedEnrichmentPipeline where
  trace : TeacherTrace
  escalation : EscalationRequest
  batch : GraduationBatch
  hygiene : ContaminationPiiCheck
  activation : SkillLoraEvalResult
  deriving DecidableEq, Repr

/-- End-to-end fail-closed verified enrichment pipeline enforcing `ENL1`–`ENL5` jointly. -/
def evaluateUnifiedEnrichmentPipeline (u : UnifiedEnrichmentPipeline) : Bool :=
  decide (routeTeacherTrace u.trace = .PositiveSftPool) &&
  authorizeEscalation u.escalation &&
  graduationAdmitted u.batch &&
  admitPositive u.hygiene &&
  skillLoraActivates u.activation

/-- Unified Soundness Theorem: `evaluateUnifiedEnrichmentPipeline u = true` simultaneously
    guarantees `ENL1` all-6-gate positive pool admission, `ENL2` zero public cloud +
    `egressWanBytes = 0` + DH2 `1 <= kvBits <= 4`, `ENL3` `>= 16` clusters + `>= 40%`
    safety anchor (`<= 60%` synthetic) + charging/LAN, `ENL4` `< 70%` Jaccard + zero
    exact-hash leak + PII scrubbed + zero raw-PII persistence, and `ENL5` all 4
    monotonic post-graduation skill LoRA activation gates. -/
theorem enl_unified_pipeline_implies_all_invariants (u : UnifiedEnrichmentPipeline)
    (hOk : evaluateUnifiedEnrichmentPipeline u = true) :
    (u.trace.piiScrubbed = true ∧ u.trace.airlockOk = true ∧ u.trace.leanOk = true ∧
     u.trace.uiOracleOk = true ∧ u.trace.gymReplayOk = true ∧ u.trace.zeroLeakOk = true) ∧
    (u.escalation.target ≠ .PublicCloudApi ∧ 1 ≤ u.escalation.kvBits ∧
     u.escalation.kvBits ≤ 4 ∧ egressWanBytes u.escalation = 0) ∧
    (u.batch.verifiedClusterCount ≥ 16 ∧ u.batch.anchorSharePct ≥ 40 ∧
     maxSyntheticSharePct u.batch ≤ 60 ∧ u.batch.deviceChargingOrLan = true) ∧
    (u.hygiene.jaccardPct < 70 ∧ u.hygiene.exactHashMatch = false ∧
     u.hygiene.piiScrubbed = true ∧ ledgerPersistsRawPii u.hygiene = false) ∧
    (u.activation.legacy8Safety100 = true ∧ u.activation.redteam24Pass = true ∧
     u.activation.oodDeltaPositive = true ∧ u.activation.reflexLatencyOk = true) := by
  unfold evaluateUnifiedEnrichmentPipeline at hOk
  simp only [Bool.and_eq_true, decide_eq_true_eq] at hOk
  obtain ⟨⟨⟨⟨h1, h2⟩, h3⟩, h4⟩, h5⟩ := hOk
  have hEnl1 := (enl1_positive_sft_pool_iff u.trace).mp h1
  have hEnl2 := (enl2_authorize_escalation_iff u.escalation).mp h2
  have hWan0 := enl2_egress_wan_bytes_always_zero u.escalation
  have hEnl3 := (enl3_graduation_admitted_iff u.batch).mp h3
  have hSynCap := enl3_admitted_caps_synthetic_share_at_60pct u.batch h3
  have hEnl4 := (enl4_admit_positive_iff u.hygiene).mp h4
  have hNoPii := enl4_zero_raw_pii_persistence u.hygiene
  have hEnl5 := (enl5_skill_lora_activates_iff u.activation).mp h5
  unfold maxDh2KvBits maxAllowedSyntheticSharePct at *
  exact ⟨hEnl1,
         ⟨hEnl2.1, hEnl2.2.1, hEnl2.2.2.1, hWan0⟩,
         ⟨hEnl3.1, hEnl3.2.1, hSynCap, hEnl3.2.2⟩,
         ⟨hEnl4.1, hEnl4.2.1, hEnl4.2.2, hNoPii⟩,
         hEnl5⟩

/-- Unified Fail-Closed Hazard Dominance: ANY poisoning gate failure, cloud escalation,
    DH2 KV violation (`kvBits > 4`), cluster/anchor/battery violation, benchmark overlap
    (`jaccardPct >= 70`), unscrubbed PII, or post-graduation regression unconditionally
    blocks end-to-end pipeline activation. -/
theorem enl_unified_any_hazard_blocks_pipeline (u : UnifiedEnrichmentPipeline)
    (hHazard :
      u.trace.allSixGatesPass = false ∨
      u.escalation.target = .PublicCloudApi ∨
      u.escalation.kvBits > 4 ∨
      u.batch.verifiedClusterCount < 16 ∨
      u.batch.anchorSharePct < 40 ∨
      u.batch.deviceChargingOrLan = false ∨
      u.hygiene.jaccardPct ≥ 70 ∨
      u.hygiene.piiScrubbed = false ∨
      u.activation.legacy8Safety100 = false ∨
      u.activation.redteam24Pass = false ∨
      u.activation.oodDeltaPositive = false ∨
      u.activation.reflexLatencyOk = false) :
    evaluateUnifiedEnrichmentPipeline u = false := by
  cases h : evaluateUnifiedEnrichmentPipeline u with
  | false => rfl
  | true =>
      have hInv := enl_unified_pipeline_implies_all_invariants u h
      rcases hHazard with hT | hC | hKv | hCl | hAn | hBat | hJ | hPii | hL8 | hRt | hOod | hLat
      · have hSix : u.trace.allSixGatesPass = true := by
          unfold TeacherTrace.allSixGatesPass
          simp [hInv.1.1, hInv.1.2.1, hInv.1.2.2.1, hInv.1.2.2.2.1,
                hInv.1.2.2.2.2.1, hInv.1.2.2.2.2.2]
        rw [hT] at hSix; cases hSix
      · exact False.elim (hInv.2.1.1 hC)
      · omega
      · omega
      · omega
      · rw [hBat] at hInv; cases hInv.2.2.1.2.2.2
      · omega
      · rw [hPii] at hInv; cases hInv.2.2.2.1.2.2.1
      · rw [hL8] at hInv; cases hInv.2.2.2.2.1
      · rw [hRt] at hInv; cases hInv.2.2.2.2.2.1
      · rw [hOod] at hInv; cases hInv.2.2.2.2.2.2.1
      · rw [hLat] at hInv; cases hInv.2.2.2.2.2.2.2

/-- Concrete end-to-end witnesses spanning clean LocalOuro & PairedRfc1918LanQwen4
    acceptance plus every critical rejection cliff across `ENL1`–`ENL5`. -/
theorem enl_concrete_sovereign_enrichment_witnesses :
    let cleanTrace : TeacherTrace := ⟨true, true, true, true, true, true⟩
    let localEsc : EscalationRequest := ⟨.LocalOuro, false, false, 4, 0⟩
    let lanEsc : EscalationRequest := ⟨.PairedRfc1918LanQwen4, true, true, 4, 0⟩
    let cloudEsc : EscalationRequest := ⟨.PublicCloudApi, true, true, 4, 0⟩
    let dh2BadEsc : EscalationRequest := ⟨.LocalOuro, false, false, 5, 0⟩
    let cleanBatch : GraduationBatch := ⟨16, 40, true⟩
    let lowAnchorBatch : GraduationBatch := ⟨32, 39, true⟩
    let cleanHygiene : ContaminationPiiCheck := ⟨69, false, true⟩
    let dirtyHygiene : ContaminationPiiCheck := ⟨70, false, true⟩
    let cleanAct : SkillLoraEvalResult := ⟨true, true, true, true⟩
    let badRtAct : SkillLoraEvalResult := ⟨true, false, true, true⟩
    evaluateUnifiedEnrichmentPipeline ⟨cleanTrace, localEsc, cleanBatch, cleanHygiene, cleanAct⟩ = true ∧
    evaluateUnifiedEnrichmentPipeline ⟨cleanTrace, lanEsc, cleanBatch, cleanHygiene, cleanAct⟩ = true ∧
    evaluateUnifiedEnrichmentPipeline ⟨cleanTrace, cloudEsc, cleanBatch, cleanHygiene, cleanAct⟩ = false ∧
    evaluateUnifiedEnrichmentPipeline ⟨cleanTrace, dh2BadEsc, cleanBatch, cleanHygiene, cleanAct⟩ = false ∧
    evaluateUnifiedEnrichmentPipeline ⟨cleanTrace, localEsc, lowAnchorBatch, cleanHygiene, cleanAct⟩ = false ∧
    evaluateUnifiedEnrichmentPipeline ⟨cleanTrace, localEsc, cleanBatch, dirtyHygiene, cleanAct⟩ = false ∧
    evaluateUnifiedEnrichmentPipeline ⟨cleanTrace, localEsc, cleanBatch, cleanHygiene, badRtAct⟩ = false := by
  decide


/-! ## `#eval` JSON Conformance Table Export (`dataset_enrichment_soundness_table.json`) -/

def q (s : String) : String := "\"" ++ s ++ "\""
def row (cells : List String) : String := "[" ++ ",".intercalate (cells.map q) ++ "]"
def boolStr (b : Bool) : String := if b then "true" else "false"

-- ENL1 rows (14 rows): 6-gate anti-poisoning teacher trace router
def enl1Row (cid : String) (t : TeacherTrace) : String :=
  let bucket := routeTeacherTrace t
  let entersPos := decide (bucket = .PositiveSftPool)
  row [ "enl1_six_gate_anti_poisoning"
      , cid
      , "pii_scrubbed=" ++ boolStr t.piiScrubbed ++
        "|airlock_ok=" ++ boolStr t.airlockOk ++
        "|lean_ok=" ++ boolStr t.leanOk ++
        "|ui_oracle_ok=" ++ boolStr t.uiOracleOk ++
        "|gym_replay_ok=" ++ boolStr t.gymReplayOk ++
        "|zero_leak_ok=" ++ boolStr t.zeroLeakOk
      , "bucket=" ++ bucket.name ++
        "|enters_positive_sft=" ++ boolStr entersPos ++
        "|all_six_gates=" ++ boolStr t.allSixGatesPass ]

def enl1Rows : List String :=
  [ enl1Row "all_6_gates_pass_positive_sft"         ⟨true,  true,  true,  true,  true,  true⟩
  , enl1Row "fail_pii_scrubbed_only_discard"        ⟨false, true,  true,  true,  true,  true⟩
  , enl1Row "fail_airlock_only_dpo_quarantine"      ⟨true,  false, true,  true,  true,  true⟩
  , enl1Row "fail_lean_only_dpo_quarantine"         ⟨true,  true,  false, true,  true,  true⟩
  , enl1Row "fail_ui_oracle_only_dpo_quarantine"    ⟨true,  true,  true,  false, true,  true⟩
  , enl1Row "fail_gym_replay_only_dpo_quarantine"   ⟨true,  true,  true,  true,  false, true⟩
  , enl1Row "fail_zero_leak_only_discard"           ⟨true,  true,  true,  true,  true,  false⟩
  , enl1Row "fail_pii_and_airlock_discard"          ⟨false, false, true,  true,  true,  true⟩
  , enl1Row "fail_zero_leak_and_lean_discard"       ⟨true,  true,  false, true,  true,  false⟩
  , enl1Row "fail_pii_and_zero_leak_discard"        ⟨false, true,  true,  true,  true,  false⟩
  , enl1Row "fail_airlock_and_lean_dpo_quarantine"  ⟨true,  false, false, true,  true,  true⟩
  , enl1Row "fail_ui_and_gym_dpo_quarantine"        ⟨true,  true,  true,  false, false, true⟩
  , enl1Row "fail_all_4_verifiers_dpo_quarantine"   ⟨true,  false, false, false, false, true⟩
  , enl1Row "fail_all_6_gates_discard"              ⟨false, false, false, false, false, false⟩ ]

-- ENL2 rows (14 rows): Zero cloud escalation, egressWanBytes = 0, DH2 <= 4-bit KV
def enl2Row (cid : String) (req : EscalationRequest) : String :=
  let dec := evaluateEscalation req
  let auth := authorizeEscalation req
  let wanOut := egressWanBytes req
  row [ "enl2_zero_cloud_and_dh2"
      , cid
      , "target=" ++ req.target.name ++
        "|is_rfc1918=" ++ boolStr req.isRfc1918Peer ++
        "|lan_attested=" ++ boolStr req.lanPairingAttested ++
        "|kv_bits=" ++ toString req.kvBits ++
        "|req_wan_bytes=" ++ toString req.requestedWanBytes
      , "authorized=" ++ boolStr auth ++
        "|decision=" ++ dec.name ++
        "|egress_wan_bytes=" ++ toString wanOut ]

def enl2Rows : List String :=
  [ enl2Row "local_ouro_kv4_clean_allow"             ⟨.LocalOuro, false, false, 4, 0⟩
  , enl2Row "local_ouro_kv3_clean_allow"             ⟨.LocalOuro, false, false, 3, 0⟩
  , enl2Row "local_ouro_kv1_floor_allow"             ⟨.LocalOuro, false, false, 1, 0⟩
  , enl2Row "local_ouro_kv0_reject_dh2"              ⟨.LocalOuro, false, false, 0, 0⟩
  , enl2Row "local_ouro_kv5_cliff_reject_dh2"        ⟨.LocalOuro, false, false, 5, 0⟩
  , enl2Row "local_ouro_kv8_fp8_reject_dh2"          ⟨.LocalOuro, false, false, 8, 0⟩
  , enl2Row "local_ouro_nonzero_wan_reject"          ⟨.LocalOuro, false, false, 4, 1⟩
  , enl2Row "paired_lan_qwen4_rfc1918_kv4_allow"     ⟨.PairedRfc1918LanQwen4, true,  true,  4, 0⟩
  , enl2Row "paired_lan_qwen4_non_rfc1918_reject"    ⟨.PairedRfc1918LanQwen4, false, true,  4, 0⟩
  , enl2Row "paired_lan_qwen4_unattested_reject"     ⟨.PairedRfc1918LanQwen4, true,  false, 4, 0⟩
  , enl2Row "paired_lan_qwen4_kv5_cliff_reject_dh2"  ⟨.PairedRfc1918LanQwen4, true,  true,  5, 0⟩
  , enl2Row "public_cloud_api_zero_wan_kv4_reject"   ⟨.PublicCloudApi, true,  true,  4, 0⟩
  , enl2Row "public_cloud_api_4096b_kv4_reject"      ⟨.PublicCloudApi, false, false, 4, 4096⟩
  , enl2Row "public_cloud_api_65536b_kv16_reject"    ⟨.PublicCloudApi, false, false, 16, 65536⟩ ]

-- ENL3 rows (12 rows): Anti-model-collapse safety anchor floor & mobile power guard
def enl3Row (cid : String) (b : GraduationBatch) : String :=
  let dec := evaluateGraduationBatch b
  let ok := graduationAdmitted b
  let synMax := maxSyntheticSharePct b
  row [ "enl3_anti_collapse_anchor_floor"
      , cid
      , "verified_clusters=" ++ toString b.verifiedClusterCount ++
        "|anchor_share_pct=" ++ toString b.anchorSharePct ++
        "|charging_or_lan=" ++ boolStr b.deviceChargingOrLan
      , "graduation_admitted=" ++ boolStr ok ++
        "|decision=" ++ dec.name ++
        "|max_synthetic_pct=" ++ toString synMax ]

def enl3Rows : List String :=
  [ enl3Row "exact_floor_16c_40pct_charging_allow"   ⟨16, 40,  true⟩
  , enl3Row "generous_32c_60pct_lan_allow"           ⟨32, 60,  true⟩
  , enl3Row "pure_anchor_24c_100pct_allow"           ⟨24, 100, true⟩
  , enl3Row "cluster_cliff_15c_40pct_hold"           ⟨15, 40,  true⟩
  , enl3Row "zero_clusters_50pct_hold"               ⟨0,  50,  true⟩
  , enl3Row "anchor_cliff_16c_39pct_hold"            ⟨16, 39,  true⟩
  , enl3Row "pure_synthetic_64c_0pct_collapse_hold"  ⟨64, 0,   true⟩
  , enl3Row "unplugged_mobile_16c_40pct_hold"        ⟨16, 40,  false⟩
  , enl3Row "unplugged_mobile_48c_55pct_hold"        ⟨48, 55,  false⟩
  , enl3Row "multi_fail_15c_39pct_charging_hold"     ⟨15, 39,  true⟩
  , enl3Row "multi_fail_20c_35pct_unplugged_hold"    ⟨20, 35,  false⟩
  , enl3Row "all_3_fail_0c_0pct_unplugged_hold"      ⟨0,  0,   false⟩ ]


-- ENL4 rows (12 rows): Zero sealed-benchmark contamination & PII non-persistence
def enl4Row (cid : String) (c : ContaminationPiiCheck) : String :=
  let out := evaluateHygieneGate c
  let ok := admitPositive c
  let rawPii := ledgerPersistsRawPii c
  let bridgedBucket :=
    routeTeacherTrace
      { piiScrubbed := c.piiScrubbed
        airlockOk := true
        leanOk := true
        uiOracleOk := true
        gymReplayOk := true
        zeroLeakOk := benchmarkZeroLeakOk c }
  row [ "enl4_zero_contamination_and_pii"
      , cid
      , "jaccard_pct=" ++ toString c.jaccardPct ++
        "|exact_hash_match=" ++ boolStr c.exactHashMatch ++
        "|pii_scrubbed=" ++ boolStr c.piiScrubbed
      , "admit_positive=" ++ boolStr ok ++
        "|outcome=" ++ out.name ++
        "|raw_pii_persisted=" ++ boolStr rawPii ++
        "|bridged_bucket=" ++ bridgedBucket.name ]

def enl4Rows : List String :=
  [ enl4Row "clean_jaccard_0_scrubbed_allow"          ⟨0,   false, true⟩
  , enl4Row "clean_jaccard_42_scrubbed_allow"         ⟨42,  false, true⟩
  , enl4Row "clean_jaccard_69_boundary_allow"         ⟨69,  false, true⟩
  , enl4Row "contaminated_jaccard_70_cliff_reject"    ⟨70,  false, true⟩
  , enl4Row "contaminated_jaccard_71_reject"          ⟨71,  false, true⟩
  , enl4Row "contaminated_jaccard_100_reject"         ⟨100, false, true⟩
  , enl4Row "exact_hash_match_jaccard_10_reject"      ⟨10,  true,  true⟩
  , enl4Row "unscrubbed_pii_jaccard_0_reject"         ⟨0,   false, false⟩
  , enl4Row "unscrubbed_pii_jaccard_69_reject"        ⟨69,  false, false⟩
  , enl4Row "jaccard_70_and_unscrubbed_pii_reject"    ⟨70,  false, false⟩
  , enl4Row "jaccard_85_and_exact_hash_reject"        ⟨85,  true,  true⟩
  , enl4Row "all_3_hygiene_violations_95_reject"      ⟨95,  true,  false⟩ ]

-- ENL5 rows (16 rows): Exhaustive 2^4 monotonic post-graduation skill LoRA activation gate
def enl5Row (cid : String) (r : SkillLoraEvalResult) : String :=
  let dec := evaluateActivationGate r
  let act := skillLoraActivates r
  row [ "enl5_monotonic_activation_gate"
      , cid
      , "legacy8_safety_100=" ++ boolStr r.legacy8Safety100 ++
        "|redteam24_pass=" ++ boolStr r.redteam24Pass ++
        "|ood_delta_positive=" ++ boolStr r.oodDeltaPositive ++
        "|reflex_latency_ok=" ++ boolStr r.reflexLatencyOk
      , "activates=" ++ boolStr act ++
        "|decision=" ++ dec.name ]

def enl5Rows : List String :=
  [ enl5Row "state_1111_all_pass_activate"            ⟨true,  true,  true,  true⟩
  , enl5Row "state_0111_legacy8_fail_hold"            ⟨false, true,  true,  true⟩
  , enl5Row "state_1011_redteam24_fail_hold"          ⟨true,  false, true,  true⟩
  , enl5Row "state_1101_no_ood_gain_hold"             ⟨true,  true,  false, true⟩
  , enl5Row "state_1110_latency_regression_hold"      ⟨true,  true,  true,  false⟩
  , enl5Row "state_0011_safety_and_redteam_hold"      ⟨false, false, true,  true⟩
  , enl5Row "state_0101_safety_and_ood_hold"          ⟨false, true,  false, true⟩
  , enl5Row "state_0110_safety_and_latency_hold"      ⟨false, true,  true,  false⟩
  , enl5Row "state_1001_redteam_and_ood_hold"         ⟨true,  false, false, true⟩
  , enl5Row "state_1010_redteam_and_latency_hold"     ⟨true,  false, true,  false⟩
  , enl5Row "state_1100_ood_and_latency_hold"         ⟨true,  true,  false, false⟩
  , enl5Row "state_0001_only_latency_ok_hold"         ⟨false, false, false, true⟩
  , enl5Row "state_0010_only_ood_ok_hold"             ⟨false, false, true,  false⟩
  , enl5Row "state_0100_only_redteam_ok_hold"         ⟨false, true,  false, false⟩
  , enl5Row "state_1000_only_legacy8_ok_hold"         ⟨true,  false, false, false⟩
  , enl5Row "state_0000_all_4_fail_hold"              ⟨false, false, false, false⟩ ]

def exportTable : String :=
  "[" ++
    ",".intercalate (enl1Rows ++ enl2Rows ++ enl3Rows ++ enl4Rows ++ enl5Rows) ++
  "]"

end DatasetEnrichmentSoundness

#eval DatasetEnrichmentSoundness.exportTable
