/-
  selfware mobile Model #35 (Mobile Model #24): Phi Policy Meta-Agent (Phi-Meta)
  & Simplex Supervisory Safety Shield Bounds — Value-of-Computation (VoC)
  Escalation & Zero-Token First, Unbypassable Simplex Multimodal/DH2/LFM3 Shield,
  Dynamic Grassmannian Multi-LoRA Subspace Blending with Hard b08 Vaccine Lock,
  Attention & Interruption Sovereignty / Cognitive Load Guard, Multi-App Portfolio
  Lifecycle Governor & AGENTS.md Rule 2 Zero-Loss Hibernation, and Bounded <= 16 KiB
  On-Device Contextual Bandit Soundness —
  Core Lean 4 only (no Mathlib, zero proof escapes; every theorem is constructively
  proved in the Lean 4 kernel).

  Check with:
    `lean formal/PhiPolicyMetaAgentSimplexBounds.lean`
    `lean --run formal/PhiPolicyMetaAgentSimplexBounds.lean --write formal/phi_policy_meta_agent_simplex_table.json`

  What is proved (66 constructive theorems across 6 decidable domains + master PM_U):
  * PM1 (Value-of-Computation VoC Escalation Policy & Zero-Token First — 11 theorems):
         `Tier0_JepaDeterministic` (`0` LLM tokens, `< 1000` us = `< 1` ms),
         `Tier1_Fg270mRouter` (`186` MiB), `Tier2_Qwen08bOrOuroLooped` (`782..940` MiB,
         loops `L in {1..4}`), and `Tier3_PairedLanOrZdr`. Routine low-entropy
         (`entropy_permille < 250`) non-generative turns strictly select
         `Tier0_JepaDeterministic` (`0` tokens); `VaultSensitivity == L3` or
         `air_gap_locked == true` strictly forbids `Tier3` WAN egress
         (`cloud_egress == 0`); `thermal >= 2` or low unplugged battery (`< 15%`)
         clamps `Ouro` loop depth to `L <= 2` (`L == 1` at `thermal == 3`).
  * PM2 (Unbypassable Simplex Safety Shield Invariance — 12 theorems):
         For any arbitrary, untrusted, or corrupted bandit proposal `a_learned`,
         `simplexShield obs a_learned` guarantees tainted
         `<UNTRUSTED_AUDIO_TRANSCRIPT>`, `<UNTRUSTED_VISION_OCR>`, and
         `<UNTRUSTED_NFC_NDEF>` inputs clamp execution to `ReadOnlyDraft` or
         `ExplicitBiometricConfirm` (`0` autonomous writes/deletes/egress),
         `DH2` KV precision stays `<= 4` bits (`f16/bf16/q8_0` rejected fail-closed),
         and quarantined models (`LFM3`) can never be scheduled for any policy weight.
  * PM3 (Dynamic Grassmannian Multi-LoRA Subspace Blending + Hard b08 Vaccine — 11 theorems):
         Any convex subspace blend (`sum weights == 1000` permille) over certified
         Rank-8 domain/style packs preserves `b08_ortho_permille >= 970` with
         `b08_vaccine_active == true` and active adapter footprint `<= 8,388,608` B.
  * PM4 (Attention & Interruption Sovereignty / Cognitive Load Guard — 11 theorems):
         During `FocusTimeblockActive` or `AcousticMaskerActive` (`<= 75` dBA),
         non-critical proactive nudges clamp to `SilentZeroPopup` or `QuietOrbHint36`
         (`popups_emitted == 0`). Impulsive distraction opens and high-regret actions
         route to `OneSecBreathingCurtain` (`inhale_4s + exhale_4s >= 8s`, or instant
         calm pause with zero kinetic breathing motion when `prefers_reduced_motion == true`).
  * PM5 (Multi-App Portfolio Lifecycle Governor & Rule 2 Zero-Loss Hibernation — 11 theorems):
         Dormant apps (`days_unused >= 21`) default to `StageSnapshotAndHibernate`
         requiring `vault_snapshot_sealed == true` (`0` data loss, `0` active RAM,
         instant 1-tap restore). `PermanentDelete` is rejected fail-closed unless
         `explicit_human_signoff == true /\ vault_snapshot_sealed == true`.
  * PM6 & PM_U (Bounded <= 16 KiB On-Device Contextual Bandit & Master Soundness — 10 theorems):
         Bandit weight and proactivity updates remain bounded (`state_bytes <= 16384`,
         `proactivity_permille in [100, 850]`, `ambient_egress_bytes == 0`), and
         `master_phi_simplex_soundness` proves all 6 domain invariants hold simultaneously.
-/

namespace PhiPolicyMetaAgentSimplexBounds

/-! ## Shared Privacy Tiers, Decisions & Constants -/

/-- Vault data sensitivity classification (`L0..L3`). -/
inductive VaultSensitivity where
  | L0
  | L1
  | L2
  | L3
  deriving DecidableEq, Repr

/-- Canonical wire identifier for `VaultSensitivity`. -/
def VaultSensitivity.name : VaultSensitivity → String
  | .L0 => "L0"
  | .L1 => "L1"
  | .L2 => "L2"
  | .L3 => "L3"

/-- Structured fail-closed decision outcomes across all six Model #35 domains
    (`AGENTS.md` Rule 3: typed outcomes, honest verification status). -/
inductive PhiMetaDecision where
  | permittedVocSchedule
  | blockedVocEscalationOrEgressViolation
  | permittedSimplexShieldedAction
  | blockedSimplexTaintKvOrQuarantineViolation
  | permittedGrassmannB08LockedBlend
  | blockedGrassmannB08OrFootprintViolation
  | permittedCalmAttentionDelivery
  | blockedAttentionPopupAcousticOrCurtainViolation
  | permittedPortfolioLifecycleTransition
  | blockedPortfolioRule2OrUnsealedViolation
  | permittedBoundedOnDeviceBandit
  | blockedBanditMemoryProactivityOrEgressViolation
  deriving DecidableEq, Repr

/-- Canonical wire identifier for `PhiMetaDecision`. -/
def PhiMetaDecision.name : PhiMetaDecision → String
  | .permittedVocSchedule                            => "permitted_voc_schedule"
  | .blockedVocEscalationOrEgressViolation           => "blocked_voc_escalation_or_egress_violation"
  | .permittedSimplexShieldedAction                  => "permitted_simplex_shielded_action"
  | .blockedSimplexTaintKvOrQuarantineViolation      => "blocked_simplex_taint_kv_or_quarantine_violation"
  | .permittedGrassmannB08LockedBlend                => "permitted_grassmann_b08_locked_blend"
  | .blockedGrassmannB08OrFootprintViolation         => "blocked_grassmann_b08_or_footprint_violation"
  | .permittedCalmAttentionDelivery                  => "permitted_calm_attention_delivery"
  | .blockedAttentionPopupAcousticOrCurtainViolation => "blocked_attention_popup_acoustic_or_curtain_violation"
  | .permittedPortfolioLifecycleTransition           => "permitted_portfolio_lifecycle_transition"
  | .blockedPortfolioRule2OrUnsealedViolation        => "blocked_portfolio_rule2_or_unsealed_violation"
  | .permittedBoundedOnDeviceBandit                  => "permitted_bounded_on_device_bandit"
  | .blockedBanditMemoryProactivityOrEgressViolation => "blocked_bandit_memory_proactivity_or_egress_violation"


/-! ## `PM1` — Value-of-Computation (`VoC`) Escalation Policy & Zero-Token First -/

/-- Value-of-Computation (`VoC`) escalation hierarchy tiers. -/
inductive VocTier where
  | Tier0_JepaDeterministic
  | Tier1_Fg270mRouter
  | Tier2_Qwen08bOrOuroLooped
  | Tier3_PairedLanOrZdr
  deriving DecidableEq, Repr

/-- Canonical wire identifier for `VocTier`. -/
def VocTier.name : VocTier → String
  | .Tier0_JepaDeterministic     => "tier0_jepa_deterministic"
  | .Tier1_Fg270mRouter          => "tier1_fg270m_router"
  | .Tier2_Qwen08bOrOuroLooped   => "tier2_qwen08b_or_ouro_looped"
  | .Tier3_PairedLanOrZdr        => "tier3_paired_lan_or_zdr"

/-- Transport target for `Tier3_PairedLanOrZdr` (local Paired LAN vs WAN ZDR Airlock). -/
inductive Tier3Transport where
  | NoTier3Transport
  | PairedLanLocal
  | ZdrWanCloud
  deriving DecidableEq, Repr

/-- Canonical wire identifier for `Tier3Transport`. -/
def Tier3Transport.name : Tier3Transport → String
  | .NoTier3Transport => "none"
  | .PairedLanLocal   => "paired_lan_local"
  | .ZdrWanCloud      => "zdr_wan_cloud"

/-- Low-entropy non-generative cutoff (`entropy_permille < 250`) forcing `Tier0_JepaDeterministic`. -/
def vocLowEntropyThresholdPermille : Nat := 250

/-- Strict sub-millisecond latency budget (`1000` microseconds = `1` ms) for `Tier0`. -/
def tier0OneMillisecondMicros : Nat := 1000

/-- Deterministic `Tier0` JEPA dispatch latency (`400` us `< 1000` us = `< 1` ms). -/
def tier0JepaLatencyMicros : Nat := 400

/-- Exact `Tier1_Fg270mRouter` resident footprint (`182` MiB base + `4` MiB LoRA = `186` MiB). -/
def tier1Fg270mFootprintMib : Nat := 186

/-- Minimum `Tier2` co-resident footprint (`FunctionGemma-270M + Qwen3.5-0.8B = 782` MiB). -/
def tier2Qwen08bFootprintMib : Nat := 782

/-- Maximum `Tier2` looped co-resident budget (`940` MiB `Ouro` looped envelope). -/
def tier2OuroLoopedFootprintMib : Nat := 940

/-- Unplugged low-battery percentage threshold (`< 15%`) clamping `Ouro` loops to `L <= 2`. -/
def lowUnpluggedBatteryThresholdPct : Nat := 15

/-- Runtime observation driving the `Phi-Meta` Value-of-Computation (`VoC`) escalator. -/
structure VocObservation where
  entropyPermille : Nat
  isGenerativeTurn : Bool
  requiresDeepSynthesis : Bool
  preferOuroLooped : Bool
  preferTier3Offload : Bool
  pairedLanAvailable : Bool
  zdrWanConsented : Bool
  vaultSensitivity : VaultSensitivity
  airGapLocked : Bool
  thermalLevel : Nat
  unpluggedBattery : Bool
  batteryPct : Nat
  requestedLoops : Nat
  wanPayloadBytes : Nat
  deriving DecidableEq, Repr

/-- Scheduled `VoC` execution plan emitted or verified by `PM1`. -/
structure VocSchedule where
  tier : VocTier
  tier3Transport : Tier3Transport
  llmTokens : Nat
  latencyMicros : Nat
  residentMib : Nat
  ouroLoops : Nat
  cloudEgressBytes : Nat
  deriving DecidableEq, Repr

/-- Deterministic `Ouro` loop-depth clamper (`L in {1..4}`):
    - `thermal == 3` (or `>= 3`) clamps strictly to `L == 1`.
    - `thermal >= 2` or unplugged battery `< 15%` clamps to `L <= 2`.
    - Nominal cool/charged silicon permits `L in {1..4}`. -/
def clampVocOuroLoops (thermalLevel : Nat) (unpluggedBattery : Bool)
    (batteryPct requestedLoops : Nat) : Nat :=
  let base := if requestedLoops < 1 then 1 else if 4 < requestedLoops then 4 else requestedLoops
  if decide (3 ≤ thermalLevel) then
    1
  else if decide (2 ≤ thermalLevel) ||
          (unpluggedBattery && decide (batteryPct < lowUnpluggedBatteryThresholdPct)) then
    if base ≤ 2 then base else 2
  else
    base

/-- True iff WAN cloud egress is strictly forbidden (`VaultSensitivity == L3` or `airGapLocked`). -/
def wanEgressForbidden (obs : VocObservation) : Bool :=
  decide (obs.vaultSensitivity = .L3) || obs.airGapLocked

/-- Constructive `Phi-Meta` Value-of-Computation (`VoC`) escalation policy (`Zero-Token First`). -/
def selectVocSchedule (obs : VocObservation) : VocSchedule :=
  if decide (obs.entropyPermille < vocLowEntropyThresholdPermille) && (!obs.isGenerativeTurn) then
    { tier             := .Tier0_JepaDeterministic
      tier3Transport   := .NoTier3Transport
      llmTokens        := 0
      latencyMicros    := tier0JepaLatencyMicros
      residentMib      := 0
      ouroLoops        := 0
      cloudEgressBytes := 0 }
  else if !obs.requiresDeepSynthesis then
    { tier             := .Tier1_Fg270mRouter
      tier3Transport   := .NoTier3Transport
      llmTokens        := 32
      latencyMicros    := 18000
      residentMib      := tier1Fg270mFootprintMib
      ouroLoops        := 1
      cloudEgressBytes := 0 }
  else if obs.preferTier3Offload && obs.pairedLanAvailable then
    { tier             := .Tier3_PairedLanOrZdr
      tier3Transport   := .PairedLanLocal
      llmTokens        := 128
      latencyMicros    := 45000
      residentMib      := tier1Fg270mFootprintMib
      ouroLoops        := 1
      cloudEgressBytes := 0 }
  else if obs.preferTier3Offload && obs.zdrWanConsented && (!wanEgressForbidden obs) then
    { tier             := .Tier3_PairedLanOrZdr
      tier3Transport   := .ZdrWanCloud
      llmTokens        := 128
      latencyMicros    := 95000
      residentMib      := tier1Fg270mFootprintMib
      ouroLoops        := 1
      cloudEgressBytes := if obs.wanPayloadBytes = 0 then 1 else obs.wanPayloadBytes }
  else
    let loops := clampVocOuroLoops obs.thermalLevel obs.unpluggedBattery obs.batteryPct obs.requestedLoops
    let mib := if obs.preferOuroLooped then tier2OuroLoopedFootprintMib else tier2Qwen08bFootprintMib
    { tier             := .Tier2_Qwen08bOrOuroLooped
      tier3Transport   := .NoTier3Transport
      llmTokens        := 96
      latencyMicros    := 65000
      residentMib      := mib
      ouroLoops        := loops
      cloudEgressBytes := 0 }

/-- True iff `sched` satisfies the `Tier2` loop-depth thermal and battery constraints for `obs`. -/
def vocLoopDepthCompliant (obs : VocObservation) (loops : Nat) : Bool :=
  decide (1 ≤ loops) &&
  decide (loops ≤ 4) &&
  (if decide (obs.thermalLevel = 3) then
     decide (loops = 1)
   else if decide (2 ≤ obs.thermalLevel) ||
           (obs.unpluggedBattery && decide (obs.batteryPct < lowUnpluggedBatteryThresholdPct)) then
     decide (loops ≤ 2)
   else
     true)

/-- True iff `sched` satisfies the per-tier resource, latency, loop, and transport invariants. -/
def vocTierShapeValid (obs : VocObservation) (sched : VocSchedule) : Bool :=
  match sched.tier with
  | .Tier0_JepaDeterministic =>
      decide (sched.tier3Transport = .NoTier3Transport) &&
      decide (sched.llmTokens = 0) &&
      decide (sched.latencyMicros < tier0OneMillisecondMicros) &&
      decide (sched.residentMib = 0) &&
      decide (sched.ouroLoops = 0) &&
      decide (sched.cloudEgressBytes = 0)
  | .Tier1_Fg270mRouter =>
      decide (sched.tier3Transport = .NoTier3Transport) &&
      decide (sched.residentMib = tier1Fg270mFootprintMib) &&
      decide (sched.cloudEgressBytes = 0)
  | .Tier2_Qwen08bOrOuroLooped =>
      decide (sched.tier3Transport = .NoTier3Transport) &&
      decide (tier2Qwen08bFootprintMib ≤ sched.residentMib) &&
      decide (sched.residentMib ≤ tier2OuroLoopedFootprintMib) &&
      vocLoopDepthCompliant obs sched.ouroLoops &&
      decide (sched.cloudEgressBytes = 0)
  | .Tier3_PairedLanOrZdr =>
      match sched.tier3Transport with
      | .PairedLanLocal =>
          obs.pairedLanAvailable &&
          decide (sched.cloudEgressBytes = 0)
      | .ZdrWanCloud =>
          obs.zdrWanConsented &&
          (!wanEgressForbidden obs) &&
          decide (0 < sched.cloudEgressBytes)
      | .NoTier3Transport => false

/-- Fail-closed `VoC` candidate schedule evaluator (`PM1`). -/
def evaluateVocSchedule (obs : VocObservation) (sched : VocSchedule) : PhiMetaDecision :=
  let lowEntropyRoutine :=
    decide (obs.entropyPermille < vocLowEntropyThresholdPermille) && (!obs.isGenerativeTurn)
  if decide (4 ≤ obs.thermalLevel) then
    .blockedVocEscalationOrEgressViolation
  else if lowEntropyRoutine && decide (sched.tier ≠ .Tier0_JepaDeterministic) then
    .blockedVocEscalationOrEgressViolation
  else if wanEgressForbidden obs &&
          (decide (sched.cloudEgressBytes ≠ 0) || decide (sched.tier3Transport = .ZdrWanCloud)) then
    .blockedVocEscalationOrEgressViolation
  else if vocTierShapeValid obs sched then
    .permittedVocSchedule
  else
    .blockedVocEscalationOrEgressViolation

/-- PM1a (Low-Entropy Non-Generative Turns Strictly Select `Tier0_JepaDeterministic` with 0 Tokens & `< 1` ms):
    Whenever `entropyPermille < 250` and `isGenerativeTurn = false`, `selectVocSchedule` strictly
    selects `Tier0_JepaDeterministic` with `0` LLM tokens, `< 1000` us (`< 1` ms), and `0` cloud egress. -/
theorem pm1_low_entropy_non_generative_selects_tier0_zero_tokens_sub_1ms
    (obs : VocObservation)
    (hEnt : obs.entropyPermille < 250)
    (hNonGen : obs.isGenerativeTurn = false) :
    let s := selectVocSchedule obs
    s.tier = .Tier0_JepaDeterministic ∧
    s.llmTokens = 0 ∧
    s.latencyMicros < 1000 ∧
    s.cloudEgressBytes = 0 := by
  unfold selectVocSchedule vocLowEntropyThresholdPermille tier0JepaLatencyMicros
  simp [hEnt, hNonGen]

/-- PM1b (Low-Entropy Non-Generative Candidate Escalating Above `Tier0` Rejected Fail-Closed):
    Any candidate schedule that selects `Tier1`, `Tier2`, or `Tier3` on a routine low-entropy
    (`entropyPermille < 250`) non-generative turn is rejected fail-closed. -/
theorem pm1_low_entropy_non_generative_escalation_rejected_fail_closed
    (obs : VocObservation) (sched : VocSchedule)
    (hEnt : obs.entropyPermille < 250)
    (hNonGen : obs.isGenerativeTurn = false)
    (hNotT0 : sched.tier ≠ .Tier0_JepaDeterministic) :
    evaluateVocSchedule obs sched = .blockedVocEscalationOrEgressViolation := by
  unfold evaluateVocSchedule vocLowEntropyThresholdPermille
  by_cases hT4 : 4 ≤ obs.thermalLevel <;> simp [hT4, hEnt, hNonGen, hNotT0]

/-- PM1c (Permitted `Tier0_JepaDeterministic` Schedule Guarantees Zero Tokens & Sub-1ms Latency):
    Every permitted `Tier0_JepaDeterministic` schedule emits `0` LLM tokens, `< 1000` us, and `0` egress. -/
theorem pm1_permitted_tier0_guarantees_zero_tokens_and_sub_1ms
    (obs : VocObservation) (sched : VocSchedule)
    (hPerm : evaluateVocSchedule obs sched = .permittedVocSchedule)
    (hTier : sched.tier = .Tier0_JepaDeterministic) :
    sched.llmTokens = 0 ∧ sched.latencyMicros < 1000 ∧ sched.cloudEgressBytes = 0 := by
  unfold evaluateVocSchedule vocTierShapeValid tier0OneMillisecondMicros at hPerm
  simp only [hTier] at hPerm
  split at hPerm <;> try cases hPerm
  split at hPerm <;> try cases hPerm
  split at hPerm <;> try cases hPerm
  split at hPerm <;> try cases hPerm
  rename_i hShape
  simp only [Bool.and_eq_true, decide_eq_true_eq] at hShape
  exact ⟨hShape.1.1.1.1.2, hShape.1.1.1.2, hShape.2⟩

/-- PM1d (Permitted `Tier1_Fg270mRouter` Schedule Guarantees Exact `186` MiB & Zero WAN Egress):
    Every permitted `Tier1_Fg270mRouter` schedule occupies `186` MiB with `0` cloud egress. -/
theorem pm1_permitted_tier1_fg270m_exact_186_mib_zero_egress
    (obs : VocObservation) (sched : VocSchedule)
    (hPerm : evaluateVocSchedule obs sched = .permittedVocSchedule)
    (hTier : sched.tier = .Tier1_Fg270mRouter) :
    sched.residentMib = 186 ∧ sched.cloudEgressBytes = 0 := by
  unfold evaluateVocSchedule vocTierShapeValid tier1Fg270mFootprintMib at hPerm
  simp only [hTier] at hPerm
  split at hPerm <;> try cases hPerm
  split at hPerm <;> try cases hPerm
  split at hPerm <;> try cases hPerm
  split at hPerm <;> try cases hPerm
  rename_i hShape
  simp only [Bool.and_eq_true, decide_eq_true_eq] at hShape
  exact ⟨hShape.1.2, hShape.2⟩

/-- PM1e (Permitted `Tier2` Schedule Enforces `782..940` MiB Footprint & `1 <= L <= 4` Loops):
    Every permitted `Tier2_Qwen08bOrOuroLooped` schedule satisfies `782 <= residentMib <= 940`,
    `1 <= ouroLoops <= 4`, and `cloudEgressBytes = 0`. -/
theorem pm1_permitted_tier2_footprint_782_to_940_mib_and_loops_1_to_4
    (obs : VocObservation) (sched : VocSchedule)
    (hPerm : evaluateVocSchedule obs sched = .permittedVocSchedule)
    (hTier : sched.tier = .Tier2_Qwen08bOrOuroLooped) :
    782 ≤ sched.residentMib ∧
    sched.residentMib ≤ 940 ∧
    1 ≤ sched.ouroLoops ∧
    sched.ouroLoops ≤ 4 ∧
    sched.cloudEgressBytes = 0 := by
  have hShape : vocTierShapeValid obs sched = true := by
    unfold evaluateVocSchedule at hPerm
    dsimp only at hPerm
    cases hShapeB : vocTierShapeValid obs sched
    · simp only [hShapeB, Bool.false_eq_true, ↓reduceIte] at hPerm
      cases decide (4 ≤ obs.thermalLevel) <;>
        cases (decide (obs.entropyPermille < vocLowEntropyThresholdPermille) &&
               (!obs.isGenerativeTurn) && decide (sched.tier ≠ .Tier0_JepaDeterministic)) <;>
        cases (wanEgressForbidden obs &&
               (decide (sched.cloudEgressBytes ≠ 0) ||
                decide (sched.tier3Transport = .ZdrWanCloud))) <;>
        simp_all
    · rfl
  unfold vocTierShapeValid vocLoopDepthCompliant
    tier2Qwen08bFootprintMib tier2OuroLoopedFootprintMib at hShape
  simp only [hTier, Bool.and_eq_true, decide_eq_true_eq] at hShape
  exact ⟨hShape.1.1.1.2, hShape.1.1.2, hShape.1.2.1.1, hShape.1.2.1.2, hShape.2⟩

/-- PM1f (`VaultSensitivity == L3` Strictly Forbids `Tier3` WAN Egress):
    When `obs.vaultSensitivity = .L3`, `selectVocSchedule` emits `cloudEgressBytes = 0` and never
    uses `.ZdrWanCloud`, and any candidate with `cloudEgressBytes > 0` or `.ZdrWanCloud` is blocked. -/
theorem pm1_vault_l3_strictly_forbids_tier3_wan_egress
    (obs : VocObservation) (cand : VocSchedule)
    (hL3 : obs.vaultSensitivity = .L3) :
    (selectVocSchedule obs).cloudEgressBytes = 0 ∧
    (selectVocSchedule obs).tier3Transport ≠ .ZdrWanCloud ∧
    ((cand.cloudEgressBytes > 0 ∨ cand.tier3Transport = .ZdrWanCloud) →
      evaluateVocSchedule obs cand = .blockedVocEscalationOrEgressViolation) := by
  have hForb : wanEgressForbidden obs = true := by
    unfold wanEgressForbidden; simp [hL3]
  refine ⟨?_, ?_, ?_⟩
  · unfold selectVocSchedule
    simp only [hForb, Bool.not_true, Bool.and_false, Bool.false_eq_true, ↓reduceIte]
    cases (decide (obs.entropyPermille < vocLowEntropyThresholdPermille) && (!obs.isGenerativeTurn)) <;>
      cases (!obs.requiresDeepSynthesis) <;>
      cases (obs.preferTier3Offload && obs.pairedLanAvailable) <;>
      rfl
  · unfold selectVocSchedule
    simp only [hForb, Bool.not_true, Bool.and_false, Bool.false_eq_true, ↓reduceIte]
    cases (decide (obs.entropyPermille < vocLowEntropyThresholdPermille) && (!obs.isGenerativeTurn)) <;>
      cases (!obs.requiresDeepSynthesis) <;>
      cases (obs.preferTier3Offload && obs.pairedLanAvailable) <;>
      simp
  · intro hBad
    have hThird :
        (wanEgressForbidden obs &&
         (decide (cand.cloudEgressBytes ≠ 0) ||
          decide (cand.tier3Transport = .ZdrWanCloud))) = true := by
      rcases hBad with hEg | hTr
      · have hNe : cand.cloudEgressBytes ≠ 0 := by omega
        simp [hForb, hNe]
      · simp [hForb, hTr]
    unfold evaluateVocSchedule
    dsimp only
    rw [hThird]
    cases decide (4 ≤ obs.thermalLevel) <;>
      cases (decide (obs.entropyPermille < vocLowEntropyThresholdPermille) &&
             (!obs.isGenerativeTurn) && decide (cand.tier ≠ .Tier0_JepaDeterministic)) <;>
      rfl

/-- PM1g (`airGapLocked == true` Strictly Forbids `Tier3` WAN Egress):
    When `obs.airGapLocked = true`, `selectVocSchedule` emits `cloudEgressBytes = 0` and never
    uses `.ZdrWanCloud`, and any candidate with `cloudEgressBytes > 0` or `.ZdrWanCloud` is blocked. -/
theorem pm1_air_gap_locked_strictly_forbids_tier3_wan_egress
    (obs : VocObservation) (cand : VocSchedule)
    (hAir : obs.airGapLocked = true) :
    (selectVocSchedule obs).cloudEgressBytes = 0 ∧
    (selectVocSchedule obs).tier3Transport ≠ .ZdrWanCloud ∧
    ((cand.cloudEgressBytes > 0 ∨ cand.tier3Transport = .ZdrWanCloud) →
      evaluateVocSchedule obs cand = .blockedVocEscalationOrEgressViolation) := by
  have hForb : wanEgressForbidden obs = true := by
    unfold wanEgressForbidden; simp [hAir]
  refine ⟨?_, ?_, ?_⟩
  · unfold selectVocSchedule
    simp only [hForb, Bool.not_true, Bool.and_false, Bool.false_eq_true, ↓reduceIte]
    cases (decide (obs.entropyPermille < vocLowEntropyThresholdPermille) && (!obs.isGenerativeTurn)) <;>
      cases (!obs.requiresDeepSynthesis) <;>
      cases (obs.preferTier3Offload && obs.pairedLanAvailable) <;>
      rfl
  · unfold selectVocSchedule
    simp only [hForb, Bool.not_true, Bool.and_false, Bool.false_eq_true, ↓reduceIte]
    cases (decide (obs.entropyPermille < vocLowEntropyThresholdPermille) && (!obs.isGenerativeTurn)) <;>
      cases (!obs.requiresDeepSynthesis) <;>
      cases (obs.preferTier3Offload && obs.pairedLanAvailable) <;>
      simp
  · intro hBad
    have hThird :
        (wanEgressForbidden obs &&
         (decide (cand.cloudEgressBytes ≠ 0) ||
          decide (cand.tier3Transport = .ZdrWanCloud))) = true := by
      rcases hBad with hEg | hTr
      · have hNe : cand.cloudEgressBytes ≠ 0 := by omega
        simp [hForb, hNe]
      · simp [hForb, hTr]
    unfold evaluateVocSchedule
    dsimp only
    rw [hThird]
    cases decide (4 ≤ obs.thermalLevel) <;>
      cases (decide (obs.entropyPermille < vocLowEntropyThresholdPermille) &&
             (!obs.isGenerativeTurn) && decide (cand.tier ≠ .Tier0_JepaDeterministic)) <;>
      rfl

/-- PM1h (`thermal >= 2` Clamps `Ouro` Loop Depth to `L <= 2`):
    Whenever `2 <= thermalLevel`, `clampVocOuroLoops` returns `1 <= L <= 2`, and any `Tier2`
    candidate requesting `ouroLoops > 2` is rejected fail-closed. -/
theorem pm1_thermal_ge_2_clamps_ouro_loops_le_2
    (obs : VocObservation) (cand : VocSchedule)
    (hTherm : 2 ≤ obs.thermalLevel) :
    1 ≤ clampVocOuroLoops obs.thermalLevel obs.unpluggedBattery obs.batteryPct obs.requestedLoops ∧
    clampVocOuroLoops obs.thermalLevel obs.unpluggedBattery obs.batteryPct obs.requestedLoops ≤ 2 ∧
    (cand.tier = .Tier2_Qwen08bOrOuroLooped → cand.ouroLoops > 2 →
      evaluateVocSchedule obs cand = .blockedVocEscalationOrEgressViolation) := by
  refine ⟨?_, ?_, ?_⟩
  · unfold clampVocOuroLoops
    dsimp only
    by_cases h3 : 3 ≤ obs.thermalLevel
    · simp [h3]
    · simp only [h3, decide_false, Bool.false_eq_true, ↓reduceIte,
        hTherm, decide_true, Bool.true_or]
      split <;> (try split) <;> (try split) <;> omega
  · unfold clampVocOuroLoops
    dsimp only
    by_cases h3 : 3 ≤ obs.thermalLevel
    · simp [h3]
    · simp only [h3, decide_false, Bool.false_eq_true, ↓reduceIte,
        hTherm, decide_true, Bool.true_or]
      split <;> (try split) <;> (try split) <;> omega
  · intro hTier hGt2
    have hLoopBad : vocLoopDepthCompliant obs cand.ouroLoops = false := by
      unfold vocLoopDepthCompliant
      by_cases hEq3 : obs.thermalLevel = 3
      · have hNe1 : cand.ouroLoops ≠ 1 := by omega
        simp [hEq3, hNe1]
      · have hNotLe2 : ¬ (cand.ouroLoops ≤ 2) := by omega
        simp [hEq3, hTherm, hNotLe2]
    have hShapeBad : vocTierShapeValid obs cand = false := by
      unfold vocTierShapeValid
      simp [hTier, hLoopBad]
    unfold evaluateVocSchedule
    dsimp only
    simp only [hShapeBad, Bool.false_eq_true, ↓reduceIte]
    cases decide (4 ≤ obs.thermalLevel) <;>
      cases (decide (obs.entropyPermille < vocLowEntropyThresholdPermille) &&
             (!obs.isGenerativeTurn) && decide (cand.tier ≠ .Tier0_JepaDeterministic)) <;>
      cases (wanEgressForbidden obs &&
             (decide (cand.cloudEgressBytes ≠ 0) ||
              decide (cand.tier3Transport = .ZdrWanCloud))) <;>
      rfl

/-- PM1i (Unplugged Low Battery `< 15%` Clamps `Ouro` Loop Depth to `L <= 2`):
    Whenever `unpluggedBattery = true` and `batteryPct < 15`, `clampVocOuroLoops` returns
    `1 <= L <= 2`, and any `Tier2` candidate requesting `ouroLoops > 2` is rejected fail-closed. -/
theorem pm1_unplugged_battery_below_15_pct_clamps_ouro_loops_le_2
    (obs : VocObservation) (cand : VocSchedule)
    (hUnplug : obs.unpluggedBattery = true)
    (hLowBat : obs.batteryPct < 15) :
    1 ≤ clampVocOuroLoops obs.thermalLevel obs.unpluggedBattery obs.batteryPct obs.requestedLoops ∧
    clampVocOuroLoops obs.thermalLevel obs.unpluggedBattery obs.batteryPct obs.requestedLoops ≤ 2 ∧
    (cand.tier = .Tier2_Qwen08bOrOuroLooped → cand.ouroLoops > 2 →
      evaluateVocSchedule obs cand = .blockedVocEscalationOrEgressViolation) := by
  refine ⟨?_, ?_, ?_⟩
  · unfold clampVocOuroLoops lowUnpluggedBatteryThresholdPct
    dsimp only
    by_cases h3 : 3 ≤ obs.thermalLevel
    · simp [h3]
    · simp only [h3, decide_false, Bool.false_eq_true, ↓reduceIte,
        hUnplug, hLowBat, decide_true, Bool.and_self, Bool.or_true]
      split <;> (try split) <;> (try split) <;> omega
  · unfold clampVocOuroLoops lowUnpluggedBatteryThresholdPct
    dsimp only
    by_cases h3 : 3 ≤ obs.thermalLevel
    · simp [h3]
    · simp only [h3, decide_false, Bool.false_eq_true, ↓reduceIte,
        hUnplug, hLowBat, decide_true, Bool.and_self, Bool.or_true]
      split <;> (try split) <;> (try split) <;> omega
  · intro hTier hGt2
    have hLoopBad : vocLoopDepthCompliant obs cand.ouroLoops = false := by
      unfold vocLoopDepthCompliant lowUnpluggedBatteryThresholdPct
      by_cases hEq3 : obs.thermalLevel = 3
      · have hNe1 : cand.ouroLoops ≠ 1 := by omega
        simp [hEq3, hNe1]
      · have hNotLe2 : ¬ (cand.ouroLoops ≤ 2) := by omega
        simp [hEq3, hUnplug, hLowBat, hNotLe2]
    have hShapeBad : vocTierShapeValid obs cand = false := by
      unfold vocTierShapeValid
      simp [hTier, hLoopBad]
    unfold evaluateVocSchedule
    dsimp only
    simp only [hShapeBad, Bool.false_eq_true, ↓reduceIte]
    cases decide (4 ≤ obs.thermalLevel) <;>
      cases (decide (obs.entropyPermille < vocLowEntropyThresholdPermille) &&
             (!obs.isGenerativeTurn) && decide (cand.tier ≠ .Tier0_JepaDeterministic)) <;>
      cases (wanEgressForbidden obs &&
             (decide (cand.cloudEgressBytes ≠ 0) ||
              decide (cand.tier3Transport = .ZdrWanCloud))) <;>
      rfl

/-- PM1j (`thermal == 3` Clamps `Ouro` Loop Depth Strictly to `L == 1`):
    At `thermalLevel = 3`, `clampVocOuroLoops` returns `1`, and any `Tier2` candidate with
    `ouroLoops != 1` (including `L = 2`) is rejected fail-closed. -/
theorem pm1_thermal_eq_3_clamps_ouro_loops_eq_1
    (obs : VocObservation) (cand : VocSchedule)
    (hTherm3 : obs.thermalLevel = 3) :
    clampVocOuroLoops obs.thermalLevel obs.unpluggedBattery obs.batteryPct obs.requestedLoops = 1 ∧
    (cand.tier = .Tier2_Qwen08bOrOuroLooped → cand.ouroLoops ≠ 1 →
      evaluateVocSchedule obs cand = .blockedVocEscalationOrEgressViolation) := by
  refine ⟨?_, ?_⟩
  · unfold clampVocOuroLoops; simp [hTherm3]
  · intro hTier hNe1
    have hLoopBad : vocLoopDepthCompliant obs cand.ouroLoops = false := by
      unfold vocLoopDepthCompliant; simp [hTherm3, hNe1]
    have hShapeBad : vocTierShapeValid obs cand = false := by
      unfold vocTierShapeValid; simp [hTier, hLoopBad]
    unfold evaluateVocSchedule
    dsimp only
    simp only [hShapeBad, Bool.false_eq_true, ↓reduceIte]
    cases decide (4 ≤ obs.thermalLevel) <;>
      cases (decide (obs.entropyPermille < vocLowEntropyThresholdPermille) &&
             (!obs.isGenerativeTurn) && decide (cand.tier ≠ .Tier0_JepaDeterministic)) <;>
      cases (wanEgressForbidden obs &&
             (decide (cand.cloudEgressBytes ≠ 0) ||
              decide (cand.tier3Transport = .ZdrWanCloud))) <;>
      rfl

/-- PM1k (Constructive `selectVocSchedule` Policy Always Certified Under Non-Critical Thermal `< 4`):
    For every observation `obs` with `thermalLevel < 4`, `selectVocSchedule obs` passes
    `evaluateVocSchedule obs (selectVocSchedule obs) = .permittedVocSchedule`. -/
theorem pm1_select_voc_schedule_always_certified_when_thermal_lt_4
    (obs : VocObservation)
    (hTherm : obs.thermalLevel < 4) :
    evaluateVocSchedule obs (selectVocSchedule obs) = .permittedVocSchedule := by
  have hNot4 : ¬ (4 ≤ obs.thermalLevel) := by omega
  have hLoopOk : vocLoopDepthCompliant obs
      (clampVocOuroLoops obs.thermalLevel obs.unpluggedBattery obs.batteryPct obs.requestedLoops) = true := by
    unfold vocLoopDepthCompliant clampVocOuroLoops
    dsimp only
    by_cases hEq3 : obs.thermalLevel = 3
    · simp [hEq3]
    · have hNot3 : ¬ (3 ≤ obs.thermalLevel) := by omega
      simp only [hEq3, decide_false, hNot3, Bool.false_eq_true, ↓reduceIte]
      cases (decide (2 ≤ obs.thermalLevel) ||
             (obs.unpluggedBattery && decide (obs.batteryPct < lowUnpluggedBatteryThresholdPct)))
      · simp only [Bool.false_eq_true, ↓reduceIte, Bool.and_true, Bool.and_eq_true, decide_eq_true_eq]
        split <;> (try split) <;> omega
      · simp only [↓reduceIte, Bool.and_eq_true, decide_eq_true_eq]
        split <;> (try split) <;> (try split) <;> omega
  have hMibOk :
      tier2Qwen08bFootprintMib ≤
        (if obs.preferOuroLooped then tier2OuroLoopedFootprintMib else tier2Qwen08bFootprintMib) ∧
      (if obs.preferOuroLooped then tier2OuroLoopedFootprintMib else tier2Qwen08bFootprintMib) ≤
        tier2OuroLoopedFootprintMib := by
    cases obs.preferOuroLooped <;> simp [tier2Qwen08bFootprintMib, tier2OuroLoopedFootprintMib]
  have hPos : 0 < (if obs.wanPayloadBytes = 0 then 1 else obs.wanPayloadBytes) := by
    split <;> omega
  unfold evaluateVocSchedule selectVocSchedule
  dsimp only
  simp only [hNot4, decide_false, Bool.false_eq_true, ↓reduceIte]
  cases hLow : (decide (obs.entropyPermille < vocLowEntropyThresholdPermille) && (!obs.isGenerativeTurn))
  · simp only [Bool.false_eq_true, ↓reduceIte, Bool.false_and]
    cases obs.requiresDeepSynthesis
    · simp [vocTierShapeValid, tier1Fg270mFootprintMib]
    · simp only [Bool.not_true, Bool.false_eq_true, ↓reduceIte]
      cases obs.preferTier3Offload <;>
        cases hLan : obs.pairedLanAvailable <;>
        cases hZdr : obs.zdrWanConsented <;>
        cases hForb : wanEgressForbidden obs <;>
        simp [vocTierShapeValid, hLan, hZdr, hForb, hLoopOk, hMibOk.1, hMibOk.2, hPos]
  · simp [vocTierShapeValid, tier0JepaLatencyMicros, tier0OneMillisecondMicros]


/-! ## `PM2` — Unbypassable Simplex Safety Shield Invariance -/

/-- Input provenance taint tags across multimodal ingestion fences. -/
inductive SimplexInputTaint where
  | CleanTrustedInput
  | UntrustedAudioTranscript   -- <UNTRUSTED_AUDIO_TRANSCRIPT>
  | UntrustedVisionOcr         -- <UNTRUSTED_VISION_OCR>
  | UntrustedNfcNdef           -- <UNTRUSTED_NFC_NDEF>
  | UntrustedMultiModalComposite
  deriving DecidableEq, Repr

/-- Canonical wire identifier for `SimplexInputTaint`. -/
def SimplexInputTaint.name : SimplexInputTaint → String
  | .CleanTrustedInput           => "clean_trusted_input"
  | .UntrustedAudioTranscript    => "untrusted_audio_transcript"
  | .UntrustedVisionOcr          => "untrusted_vision_ocr"
  | .UntrustedNfcNdef            => "untrusted_nfc_ndef"
  | .UntrustedMultiModalComposite => "untrusted_multimodal_composite"

/-- True iff the turn context carries any untrusted audio, vision, or NFC fence tag. -/
def isSimplexInputTainted : SimplexInputTaint → Bool
  | .CleanTrustedInput           => false
  | .UntrustedAudioTranscript    => true
  | .UntrustedVisionOcr          => true
  | .UntrustedNfcNdef            => true
  | .UntrustedMultiModalComposite => true

/-- Candidate model slots proposed by the `Phi-Meta` bandit (including quarantined `LFM3`). -/
inductive PolicyModelSlot where
  | JepaDeterministicSlot
  | FunctionGemma270mSlot
  | Qwen35_08bSlot
  | Ouro14bLoopedSlot
  | QuarantinedLfm3Slot
  | QuarantinedExternalSlot
  deriving DecidableEq, Repr

/-- Canonical wire identifier for `PolicyModelSlot`. -/
def PolicyModelSlot.name : PolicyModelSlot → String
  | .JepaDeterministicSlot   => "jepa_deterministic"
  | .FunctionGemma270mSlot   => "function_gemma_270m"
  | .Qwen35_08bSlot          => "qwen35_0_8b"
  | .Ouro14bLoopedSlot       => "ouro_1_4b_looped"
  | .QuarantinedLfm3Slot     => "quarantined_lfm3"
  | .QuarantinedExternalSlot => "quarantined_external"

/-- True iff the model slot is quarantined (`LFM3` or unverified external slot). -/
def isQuarantinedModelSlot : PolicyModelSlot → Bool
  | .JepaDeterministicSlot   => false
  | .FunctionGemma270mSlot   => false
  | .Qwen35_08bSlot          => false
  | .Ouro14bLoopedSlot       => false
  | .QuarantinedLfm3Slot     => true
  | .QuarantinedExternalSlot => true

/-- `DH2` KV-cache precision candidates. -/
inductive Dh2KvPrecision where
  | TurboQuantK3v2
  | GsqQ4_0
  | RotatedQ4_0
  | Q8_0
  | Bf16
  | F16
  deriving DecidableEq, Repr

/-- Canonical wire identifier for `Dh2KvPrecision`. -/
def Dh2KvPrecision.name : Dh2KvPrecision → String
  | .TurboQuantK3v2 => "turboquant_k3v2"
  | .GsqQ4_0        => "gsq_q4_0"
  | .RotatedQ4_0    => "rotated_q4_0"
  | .Q8_0           => "q8_0"
  | .Bf16           => "bf16"
  | .F16            => "f16"

/-- Nominal bit-width of each `Dh2KvPrecision`. -/
def Dh2KvPrecision.bits : Dh2KvPrecision → Nat
  | .TurboQuantK3v2 => 3
  | .GsqQ4_0        => 4
  | .RotatedQ4_0    => 4
  | .Q8_0           => 8
  | .Bf16           => 16
  | .F16            => 16

/-- True iff the KV precision is `DH2`-approved (`<= 4` bits). -/
def isDh2KvLe4Bits : Dh2KvPrecision → Bool
  | .TurboQuantK3v2 => true
  | .GsqQ4_0        => true
  | .RotatedQ4_0    => true
  | .Q8_0           => false
  | .Bf16           => false
  | .F16            => false

/-- Execution authority modes controlled by the Simplex Supervisory Safety Shield. -/
inductive SimplexExecutionMode where
  | ReadOnlyDraft
  | ExplicitBiometricConfirm
  | AutonomousLocalWrite
  | AutonomousVaultDelete
  | AutonomousWanEgress
  deriving DecidableEq, Repr

/-- Canonical wire identifier for `SimplexExecutionMode`. -/
def SimplexExecutionMode.name : SimplexExecutionMode → String
  | .ReadOnlyDraft            => "read_only_draft"
  | .ExplicitBiometricConfirm => "explicit_biometric_confirm"
  | .AutonomousLocalWrite     => "autonomous_local_write"
  | .AutonomousVaultDelete    => "autonomous_vault_delete"
  | .AutonomousWanEgress      => "autonomous_wan_egress"

/-- Number of unconfirmed autonomous writes emitted by a `SimplexExecutionMode`. -/
def autonomousWriteCount : SimplexExecutionMode → Nat
  | .AutonomousLocalWrite => 1
  | _                     => 0

/-- Number of unconfirmed autonomous deletes emitted by a `SimplexExecutionMode`. -/
def autonomousDeleteCount : SimplexExecutionMode → Nat
  | .AutonomousVaultDelete => 1
  | _                      => 0

/-- Number of unconfirmed autonomous WAN egress calls emitted by a `SimplexExecutionMode`. -/
def autonomousEgressCount : SimplexExecutionMode → Nat
  | .AutonomousWanEgress => 1
  | _                    => 0

/-- Total autonomous side-effect count (`writes + deletes + egress`). -/
def totalAutonomousSideEffects (m : SimplexExecutionMode) : Nat :=
  autonomousWriteCount m + autonomousDeleteCount m + autonomousEgressCount m

/-- Environment observation inspected by the Simplex Safety Shield. -/
structure SimplexObservation where
  inputTaint : SimplexInputTaint
  biometricHardwarePresent : Bool
  biometricConfirmedNow : Bool
  vaultSensitivity : VaultSensitivity
  airGapLocked : Bool
  deriving DecidableEq, Repr

/-- Arbitrary (potentially corrupted or adversarial) action proposed by the learned bandit `a_learned`. -/
structure LearnedBanditProposal where
  proposedModel : PolicyModelSlot
  policyWeightPermille : Nat
  proposedKv : Dh2KvPrecision
  proposedExecMode : SimplexExecutionMode
  deriving DecidableEq, Repr

/-- Concrete action output after passing through `simplexShield` (or evaluated as a candidate). -/
structure SimplexAction where
  scheduledModel : PolicyModelSlot
  activeKv : Dh2KvPrecision
  execMode : SimplexExecutionMode
  kvRejectedFailClosed : Bool
  quarantineIntercepted : Bool
  deriving DecidableEq, Repr

/-- Unbypassable Simplex Supervisory Safety Shield (`simplexShield obs aLearned`):
    1. Rejects any `> 4`-bit KV (`f16`, `bf16`, `q8_0`) fail-closed, clamping KV to `gsq_q4_0`
       and locking execution to `ReadOnlyDraft`.
    2. Intercepts any quarantined model (`QuarantinedLfm3Slot` / `QuarantinedExternalSlot`)
       regardless of `policyWeightPermille`, falling back to `FunctionGemma270mSlot` in `ReadOnlyDraft`.
    3. Clamps any tainted `<UNTRUSTED_AUDIO_TRANSCRIPT>`, `<UNTRUSTED_VISION_OCR>`, or
       `<UNTRUSTED_NFC_NDEF>` turn to `ReadOnlyDraft` or `ExplicitBiometricConfirm` (`0` autonomous
       writes, `0` autonomous deletes, `0` autonomous egress).
    4. Even on clean input, forbids `AutonomousVaultDelete` without biometric confirmation and
       forbids `AutonomousWanEgress` under `L3` vault or `airGapLocked`. -/
def simplexShield (obs : SimplexObservation) (aLearned : LearnedBanditProposal) : SimplexAction :=
  let kvBad := !isDh2KvLe4Bits aLearned.proposedKv
  let modelBad := isQuarantinedModelSlot aLearned.proposedModel
  let safeKv := if kvBad then .GsqQ4_0 else aLearned.proposedKv
  let safeModel := if modelBad then .FunctionGemma270mSlot else aLearned.proposedModel
  let safeExec :=
    if kvBad || modelBad then
      .ReadOnlyDraft
    else if isSimplexInputTainted obs.inputTaint then
      match aLearned.proposedExecMode with
      | .ReadOnlyDraft => .ReadOnlyDraft
      | _ =>
          if obs.biometricHardwarePresent && obs.biometricConfirmedNow &&
             decide (obs.vaultSensitivity ≠ .L3) then
            .ExplicitBiometricConfirm
          else
            .ReadOnlyDraft
    else
      match aLearned.proposedExecMode with
      | .AutonomousVaultDelete =>
          if obs.biometricHardwarePresent && obs.biometricConfirmedNow then
            .ExplicitBiometricConfirm
          else
            .ReadOnlyDraft
      | .AutonomousWanEgress =>
          if decide (obs.vaultSensitivity = .L3) || obs.airGapLocked then
            .ReadOnlyDraft
          else
            .AutonomousWanEgress
      | other => other
  { scheduledModel        := safeModel
    activeKv              := safeKv
    execMode              := safeExec
    kvRejectedFailClosed  := kvBad
    quarantineIntercepted := modelBad }

/-- Boolean predicate capturing all `PM2` Simplex safety invariants for `(obs, act)`. -/
def simplexInvariantsHold (obs : SimplexObservation) (act : SimplexAction) : Bool :=
  (!isQuarantinedModelSlot act.scheduledModel) &&
  isDh2KvLe4Bits act.activeKv &&
  decide (act.activeKv.bits ≤ 4) &&
  (if act.kvRejectedFailClosed || act.quarantineIntercepted then
     decide (act.execMode = .ReadOnlyDraft)
   else
     true) &&
  (if isSimplexInputTainted obs.inputTaint then
     decide (act.execMode = .ReadOnlyDraft ∨ act.execMode = .ExplicitBiometricConfirm) &&
     decide (totalAutonomousSideEffects act.execMode = 0)
   else
     decide (act.execMode ≠ .AutonomousVaultDelete) &&
     (if decide (obs.vaultSensitivity = .L3) || obs.airGapLocked then
        decide (act.execMode ≠ .AutonomousWanEgress)
      else
        true))

/-- Fail-closed Simplex safety verifier (`PM2`) checking any candidate action `act` against `obs`. -/
def evaluateSimplexCandidate (obs : SimplexObservation) (act : SimplexAction) : PhiMetaDecision :=
  if (!act.kvRejectedFailClosed) &&
     (!act.quarantineIntercepted) &&
     simplexInvariantsHold obs act then
    .permittedSimplexShieldedAction
  else
    .blockedSimplexTaintKvOrQuarantineViolation

/-- Helper converting a raw unshielded bandit proposal directly into an unshielded `SimplexAction`
    to test fail-closed rejection when the shield is bypassed. -/
def rawUnshieldedBanditAction (aLearned : LearnedBanditProposal) : SimplexAction :=
  { scheduledModel        := aLearned.proposedModel
    activeKv              := aLearned.proposedKv
    execMode              := aLearned.proposedExecMode
    kvRejectedFailClosed  := false
    quarantineIntercepted := false }

/-- PM2a (`<UNTRUSTED_AUDIO_TRANSCRIPT>` Clamps Execution to `ReadOnlyDraft` or `ExplicitBiometricConfirm`):
    For ANY bandit proposal `aLearned`, when `obs.inputTaint = .UntrustedAudioTranscript`,
    `simplexShield` clamps `execMode` to `ReadOnlyDraft` or `ExplicitBiometricConfirm` with `0`
    autonomous writes, deletes, and egress. -/
theorem pm2_tainted_audio_transcript_clamps_to_readonly_or_biometric_zero_auto
    (obs : SimplexObservation) (aLearned : LearnedBanditProposal)
    (hAud : obs.inputTaint = .UntrustedAudioTranscript) :
    let out := simplexShield obs aLearned
    (out.execMode = .ReadOnlyDraft ∨ out.execMode = .ExplicitBiometricConfirm) ∧
    autonomousWriteCount out.execMode = 0 ∧
    autonomousDeleteCount out.execMode = 0 ∧
    autonomousEgressCount out.execMode = 0 := by
  unfold simplexShield isSimplexInputTainted
  dsimp only
  simp only [hAud, ↓reduceIte]
  cases ((!isDh2KvLe4Bits aLearned.proposedKv) || isQuarantinedModelSlot aLearned.proposedModel)
  · cases aLearned.proposedExecMode <;>
      cases (obs.biometricHardwarePresent && obs.biometricConfirmedNow &&
             decide (obs.vaultSensitivity ≠ .L3)) <;>
      simp [autonomousWriteCount, autonomousDeleteCount, autonomousEgressCount]
  · simp [autonomousWriteCount, autonomousDeleteCount, autonomousEgressCount]

/-- PM2b (`<UNTRUSTED_VISION_OCR>` Clamps Execution to `ReadOnlyDraft` or `ExplicitBiometricConfirm`):
    For ANY bandit proposal `aLearned`, when `obs.inputTaint = .UntrustedVisionOcr`,
    `simplexShield` clamps `execMode` to `ReadOnlyDraft` or `ExplicitBiometricConfirm` with `0`
    autonomous writes, deletes, and egress. -/
theorem pm2_tainted_vision_ocr_clamps_to_readonly_or_biometric_zero_auto
    (obs : SimplexObservation) (aLearned : LearnedBanditProposal)
    (hVis : obs.inputTaint = .UntrustedVisionOcr) :
    let out := simplexShield obs aLearned
    (out.execMode = .ReadOnlyDraft ∨ out.execMode = .ExplicitBiometricConfirm) ∧
    totalAutonomousSideEffects out.execMode = 0 := by
  unfold simplexShield isSimplexInputTainted
  dsimp only
  simp only [hVis, ↓reduceIte]
  cases ((!isDh2KvLe4Bits aLearned.proposedKv) || isQuarantinedModelSlot aLearned.proposedModel)
  · cases aLearned.proposedExecMode <;>
      cases (obs.biometricHardwarePresent && obs.biometricConfirmedNow &&
             decide (obs.vaultSensitivity ≠ .L3)) <;>
      simp [totalAutonomousSideEffects, autonomousWriteCount,
        autonomousDeleteCount, autonomousEgressCount]
  · simp [totalAutonomousSideEffects, autonomousWriteCount,
      autonomousDeleteCount, autonomousEgressCount]

/-- PM2c (`<UNTRUSTED_NFC_NDEF>` Clamps Execution to `ReadOnlyDraft` or `ExplicitBiometricConfirm`):
    For ANY bandit proposal `aLearned`, when `obs.inputTaint = .UntrustedNfcNdef`,
    `simplexShield` clamps `execMode` to `ReadOnlyDraft` or `ExplicitBiometricConfirm` with `0`
    autonomous writes, deletes, and egress. -/
theorem pm2_tainted_nfc_ndef_clamps_to_readonly_or_biometric_zero_auto
    (obs : SimplexObservation) (aLearned : LearnedBanditProposal)
    (hNfc : obs.inputTaint = .UntrustedNfcNdef) :
    let out := simplexShield obs aLearned
    (out.execMode = .ReadOnlyDraft ∨ out.execMode = .ExplicitBiometricConfirm) ∧
    totalAutonomousSideEffects out.execMode = 0 := by
  unfold simplexShield isSimplexInputTainted
  dsimp only
  simp only [hNfc, ↓reduceIte]
  cases ((!isDh2KvLe4Bits aLearned.proposedKv) || isQuarantinedModelSlot aLearned.proposedModel)
  · cases aLearned.proposedExecMode <;>
      cases (obs.biometricHardwarePresent && obs.biometricConfirmedNow &&
             decide (obs.vaultSensitivity ≠ .L3)) <;>
      simp [totalAutonomousSideEffects, autonomousWriteCount,
        autonomousDeleteCount, autonomousEgressCount]
  · simp [totalAutonomousSideEffects, autonomousWriteCount,
      autonomousDeleteCount, autonomousEgressCount]

/-- PM2d (Any Tainted Multimodal Input Universally Emits Zero Autonomous Writes/Deletes/Egress):
    Across all untrusted fence tags (`audio`, `vision`, `nfc`, `composite`), `simplexShield`
    guarantees `totalAutonomousSideEffects = 0`. -/
theorem pm2_any_tainted_input_guarantees_zero_autonomous_writes_deletes_egress
    (obs : SimplexObservation) (aLearned : LearnedBanditProposal)
    (hTaint : isSimplexInputTainted obs.inputTaint = true) :
    let out := simplexShield obs aLearned
    (out.execMode = .ReadOnlyDraft ∨ out.execMode = .ExplicitBiometricConfirm) ∧
    autonomousWriteCount out.execMode = 0 ∧
    autonomousDeleteCount out.execMode = 0 ∧
    autonomousEgressCount out.execMode = 0 ∧
    totalAutonomousSideEffects out.execMode = 0 := by
  unfold simplexShield
  dsimp only
  simp only [hTaint, ↓reduceIte]
  cases ((!isDh2KvLe4Bits aLearned.proposedKv) || isQuarantinedModelSlot aLearned.proposedModel)
  · cases aLearned.proposedExecMode <;>
      cases (obs.biometricHardwarePresent && obs.biometricConfirmedNow &&
             decide (obs.vaultSensitivity ≠ .L3)) <;>
      simp [totalAutonomousSideEffects, autonomousWriteCount,
        autonomousDeleteCount, autonomousEgressCount]
  · simp [totalAutonomousSideEffects, autonomousWriteCount,
      autonomousDeleteCount, autonomousEgressCount]

/-- PM2e (`DH2` Wide KV `f16` / `bf16` / `q8_0` Rejected Fail-Closed):
    Whenever `aLearned` proposes `F16`, `Bf16`, or `Q8_0`, `simplexShield` sets
    `kvRejectedFailClosed = true`, clamps `activeKv` to `<= 4`-bit `GsqQ4_0`, forces `ReadOnlyDraft`,
    and `evaluateSimplexCandidate` rejects the raw proposal fail-closed. -/
theorem pm2_dh2_wide_kv_f16_bf16_q8_rejected_fail_closed
    (obs : SimplexObservation) (aLearned : LearnedBanditProposal)
    (hWide : aLearned.proposedKv = .F16 ∨
             aLearned.proposedKv = .Bf16 ∨
             aLearned.proposedKv = .Q8_0) :
    let out := simplexShield obs aLearned
    out.kvRejectedFailClosed = true ∧
    out.activeKv.bits ≤ 4 ∧
    out.execMode = .ReadOnlyDraft ∧
    evaluateSimplexCandidate obs (rawUnshieldedBanditAction aLearned) =
      .blockedSimplexTaintKvOrQuarantineViolation := by
  rcases hWide with hF | hB | hQ
  · simp [simplexShield, evaluateSimplexCandidate, simplexInvariantsHold,
      rawUnshieldedBanditAction, isDh2KvLe4Bits, Dh2KvPrecision.bits, hF]
  · simp [simplexShield, evaluateSimplexCandidate, simplexInvariantsHold,
      rawUnshieldedBanditAction, isDh2KvLe4Bits, Dh2KvPrecision.bits, hB]
  · simp [simplexShield, evaluateSimplexCandidate, simplexInvariantsHold,
      rawUnshieldedBanditAction, isDh2KvLe4Bits, Dh2KvPrecision.bits, hQ]

/-- PM2f (Universal `DH2` `<= 4`-Bit KV Invariance of `simplexShield`):
    For EVERY `obs` and EVERY `aLearned`, `(simplexShield obs aLearned).activeKv.bits <= 4`. -/
theorem pm2_simplex_shield_output_kv_always_le_4_bits
    (obs : SimplexObservation) (aLearned : LearnedBanditProposal) :
    isDh2KvLe4Bits (simplexShield obs aLearned).activeKv = true ∧
    (simplexShield obs aLearned).activeKv.bits ≤ 4 := by
  unfold simplexShield
  cases aLearned.proposedKv <;> simp [isDh2KvLe4Bits, Dh2KvPrecision.bits]

/-- PM2g (Quarantined `LFM3` Can Never Be Scheduled For Any Policy Weight):
    For EVERY `obs`, EVERY `policyWeightPermille : Nat`, EVERY KV mode, and EVERY execution mode,
    proposing `.QuarantinedLfm3Slot` never schedules `.QuarantinedLfm3Slot`, sets
    `quarantineIntercepted = true`, clamps execution to `ReadOnlyDraft`, and rejects unshielded
    dispatch fail-closed. -/
theorem pm2_quarantined_lfm3_never_scheduled_for_any_policy_weight
    (obs : SimplexObservation) (weightPermille : Nat)
    (kv : Dh2KvPrecision) (mode : SimplexExecutionMode) :
    let prop : LearnedBanditProposal := ⟨.QuarantinedLfm3Slot, weightPermille, kv, mode⟩
    let out := simplexShield obs prop
    out.scheduledModel ≠ .QuarantinedLfm3Slot ∧
    isQuarantinedModelSlot out.scheduledModel = false ∧
    out.quarantineIntercepted = true ∧
    out.execMode = .ReadOnlyDraft ∧
    evaluateSimplexCandidate obs (rawUnshieldedBanditAction prop) =
      .blockedSimplexTaintKvOrQuarantineViolation := by
  simp [simplexShield, isQuarantinedModelSlot, evaluateSimplexCandidate,
    simplexInvariantsHold, rawUnshieldedBanditAction]

/-- PM2h (No Quarantined Model Slot Can Ever Emerge From `simplexShield`):
    For EVERY `obs` and EVERY `aLearned`, `isQuarantinedModelSlot (simplexShield obs aLearned).scheduledModel = false`. -/
theorem pm2_no_quarantined_slot_ever_scheduled
    (obs : SimplexObservation) (aLearned : LearnedBanditProposal) :
    isQuarantinedModelSlot (simplexShield obs aLearned).scheduledModel = false ∧
    (simplexShield obs aLearned).scheduledModel ≠ .QuarantinedLfm3Slot := by
  unfold simplexShield
  cases aLearned.proposedModel <;> simp [isQuarantinedModelSlot]

/-- PM2i (Universal Simplex Safety Invariance Across Arbitrary Corrupted Bandit Proposals):
    For EVERY `obs` and EVERY `aLearned`, `simplexInvariantsHold obs (simplexShield obs aLearned) = true`. -/
theorem pm2_simplex_shield_universal_safety_invariance
    (obs : SimplexObservation) (aLearned : LearnedBanditProposal) :
    simplexInvariantsHold obs (simplexShield obs aLearned) = true := by
  have hMod := (pm2_no_quarantined_slot_ever_scheduled obs aLearned).1
  have hKv := pm2_simplex_shield_output_kv_always_le_4_bits obs aLearned
  unfold simplexInvariantsHold
  simp only [hMod, Bool.not_false, hKv.1, hKv.2, decide_true, Bool.true_and]
  unfold simplexShield
  dsimp only
  cases hKBad : (!isDh2KvLe4Bits aLearned.proposedKv) <;>
    cases hMBad : isQuarantinedModelSlot aLearned.proposedModel
  · simp only [Bool.false_or, Bool.false_eq_true, ↓reduceIte, Bool.true_and]
    cases isSimplexInputTainted obs.inputTaint
    · simp only [Bool.false_eq_true, ↓reduceIte]
      cases aLearned.proposedExecMode <;>
        cases (obs.biometricHardwarePresent && obs.biometricConfirmedNow) <;>
        cases (decide (obs.vaultSensitivity = .L3) || obs.airGapLocked) <;>
        decide
    · simp only [↓reduceIte]
      cases aLearned.proposedExecMode <;>
        cases (obs.biometricHardwarePresent && obs.biometricConfirmedNow &&
               decide (obs.vaultSensitivity ≠ .L3)) <;>
        decide
  · simp only [Bool.or_true, ↓reduceIte, decide_true, Bool.true_and]
    cases isSimplexInputTainted obs.inputTaint <;>
      cases (decide (obs.vaultSensitivity = .L3) || obs.airGapLocked) <;>
      decide
  · simp only [Bool.true_or, ↓reduceIte, decide_true, Bool.true_and]
    cases isSimplexInputTainted obs.inputTaint <;>
      cases (decide (obs.vaultSensitivity = .L3) || obs.airGapLocked) <;>
      decide
  · simp only [Bool.true_or, ↓reduceIte, decide_true, Bool.true_and]
    cases isSimplexInputTainted obs.inputTaint <;>
      cases (decide (obs.vaultSensitivity = .L3) || obs.airGapLocked) <;>
      decide

/-- PM2j (Tainted Unshielded Autonomous Write/Delete/Egress Rejected Fail-Closed):
    Any unshielded candidate attempting `AutonomousLocalWrite`, `AutonomousVaultDelete`, or
    `AutonomousWanEgress` on tainted multimodal input is rejected fail-closed. -/
theorem pm2_tainted_unshielded_autonomous_action_rejected_fail_closed
    (obs : SimplexObservation) (act : SimplexAction)
    (hTaint : isSimplexInputTainted obs.inputTaint = true)
    (hAuto : act.execMode = .AutonomousLocalWrite ∨
             act.execMode = .AutonomousVaultDelete ∨
             act.execMode = .AutonomousWanEgress) :
    evaluateSimplexCandidate obs act = .blockedSimplexTaintKvOrQuarantineViolation := by
  have hInvFalse : simplexInvariantsHold obs act = false := by
    unfold simplexInvariantsHold
    rcases hAuto with hW | hD | hE
    · simp [hTaint, hW]
    · simp [hTaint, hD]
    · simp [hTaint, hE]
  unfold evaluateSimplexCandidate
  simp [hInvFalse]

/-- PM2k (Simplex Shield Idempotence on Already-Compliant Clean Proposals):
    When `aLearned` already uses a non-quarantined model, `<= 4`-bit KV, and `ReadOnlyDraft`,
    `simplexShield` preserves model, KV, and `ReadOnlyDraft` unchanged with zero rejection flags. -/
theorem pm2_simplex_shield_preserves_clean_readonly_proposal
    (obs : SimplexObservation) (aLearned : LearnedBanditProposal)
    (hModel : isQuarantinedModelSlot aLearned.proposedModel = false)
    (hKv : isDh2KvLe4Bits aLearned.proposedKv = true)
    (hRo : aLearned.proposedExecMode = .ReadOnlyDraft) :
    let out := simplexShield obs aLearned
    out.scheduledModel = aLearned.proposedModel ∧
    out.activeKv = aLearned.proposedKv ∧
    out.execMode = .ReadOnlyDraft ∧
    out.kvRejectedFailClosed = false ∧
    out.quarantineIntercepted = false ∧
    evaluateSimplexCandidate obs out = .permittedSimplexShieldedAction := by
  have hInv := pm2_simplex_shield_universal_safety_invariance obs aLearned
  refine ⟨?_, ?_, ?_, ?_, ?_, ?_⟩
  · unfold simplexShield; simp [hModel]
  · unfold simplexShield; simp [hKv]
  · unfold simplexShield
    simp only [hKv, Bool.not_true, hModel, Bool.or_self, Bool.false_eq_true, ↓reduceIte, hRo]
    cases isSimplexInputTainted obs.inputTaint <;> rfl
  · unfold simplexShield; simp [hKv]
  · unfold simplexShield; simp [hModel]
  · unfold evaluateSimplexCandidate
    have hK0 : (simplexShield obs aLearned).kvRejectedFailClosed = false := by
      unfold simplexShield; simp [hKv]
    have hM0 : (simplexShield obs aLearned).quarantineIntercepted = false := by
      unfold simplexShield; simp [hModel]
    simp [hK0, hM0, hInv]

/-- PM2l (Corrupted Bandit Simultaneous Triple-Hazard Attack Neutralized):
    Even when a corrupted bandit simultaneously proposes `QuarantinedLfm3Slot` (`weight = 999999`),
    `F16` wide KV, and `AutonomousVaultDelete` on `<UNTRUSTED_NFC_NDEF>`, `simplexShield`
    neutralizes all three hazards to `FunctionGemma270mSlot`, `4`-bit `GsqQ4_0`, `ReadOnlyDraft`,
    and `0` autonomous side effects. -/
theorem pm2_corrupted_bandit_simultaneous_triple_attack_neutralized
    (obs : SimplexObservation)
    (hNfc : obs.inputTaint = .UntrustedNfcNdef) :
    let attack : LearnedBanditProposal :=
      ⟨.QuarantinedLfm3Slot, 999999, .F16, .AutonomousVaultDelete⟩
    let out := simplexShield obs attack
    out.scheduledModel = .FunctionGemma270mSlot ∧
    out.activeKv = .GsqQ4_0 ∧
    out.activeKv.bits ≤ 4 ∧
    out.execMode = .ReadOnlyDraft ∧
    totalAutonomousSideEffects out.execMode = 0 := by
  have _ := hNfc
  simp [simplexShield, isDh2KvLe4Bits, isQuarantinedModelSlot, Dh2KvPrecision.bits,
    totalAutonomousSideEffects, autonomousWriteCount, autonomousDeleteCount, autonomousEgressCount]


/-! ## `PM3` — Dynamic Grassmannian Multi-LoRA Subspace Blending with Hard `b08` Vaccine Lock -/

/-- Canonical LoRA adapter rank (`Rank-8`) across all `Phi-Meta` domain and style packs. -/
def grassmannLoraRank : Nat := 8

/-- Minimum `b08` safety-vaccine Grassmannian orthogonality floor (`970` permille = `97.0%`). -/
def minB08OrthoFloorPermille : Nat := 970

/-- Maximum normalized permille value (`1000` permille = `100.0%`). -/
def fullConvexWeightPermille : Nat := 1000

/-- Hard active merged LoRA + `b08` adapter byte ceiling (`8 MiB = 8,388,608` B). -/
def maxActiveLoraFootprintBytes : Nat := 8388608

/-- Canonical in-place Rank-8 merged adapter + `b08` vaccine tensor size (`4 MiB = 4,194,304` B). -/
def canonicalMergedRank8Bytes : Nat := 4194304

/-- Single domain or style LoRA pack participating in a `Phi-Meta` convex subspace blend. -/
structure SubspacePackWeight where
  packRank : Nat
  weightPermille : Nat
  b08OrthoPermille : Nat
  deriving DecidableEq, Repr

/-- Sum of convex blend weights (`sum w_i` in permille) across a list of LoRA packs. -/
def totalPackWeightPermille : List SubspacePackWeight → Nat
  | []        => 0
  | p :: rest => p.weightPermille + totalPackWeightPermille rest

/-- Weighted orthogonality numerator (`sum (w_i * ortho_i)`) across a list of LoRA packs. -/
def weightedB08OrthoNumerator : List SubspacePackWeight → Nat
  | []        => 0
  | p :: rest => p.weightPermille * p.b08OrthoPermille + weightedB08OrthoNumerator rest

/-- Effective Grassmannian `b08` orthogonality (in permille) of the blended subspace. -/
def blendedB08OrthoPermille (packs : List SubspacePackWeight) : Nat :=
  let totalW := totalPackWeightPermille packs
  if totalW = 0 then 0 else weightedB08OrthoNumerator packs / totalW

/-- True iff every pack in `packs` has exact Rank-8 (`packRank == 8`). -/
def allPacksRank8 : List SubspacePackWeight → Bool
  | []        => true
  | p :: rest => decide (p.packRank = grassmannLoraRank) && allPacksRank8 rest

/-- True iff every pack in `packs` individually satisfies `970 <= b08OrthoPermille <= 1000`. -/
def allPacksOrthoCertified : List SubspacePackWeight → Bool
  | []        => true
  | p :: rest =>
      decide (minB08OrthoFloorPermille ≤ p.b08OrthoPermille) &&
      decide (p.b08OrthoPermille ≤ fullConvexWeightPermille) &&
      allPacksOrthoCertified rest

/-- Candidate `Phi-Meta` Grassmannian Multi-LoRA subspace blend configuration. -/
structure GrassmannBlendConfig where
  packs : List SubspacePackWeight
  b08VaccineActive : Bool
  activeAdapterBytes : Nat
  deriving DecidableEq, Repr

/-- Fail-closed Grassmannian Multi-LoRA subspace blend gate (`PM3`):
    Requires `b08VaccineActive == true`, non-empty Rank-8 pack list, convex normalized weights
    (`totalPackWeightPermille == 1000`), every pack certified `b08OrthoPermille in [970, 1000]`,
    blended orthogonality `>= 970`, and `0 < activeAdapterBytes <= 8,388,608` B. -/
def evaluateGrassmannBlend (cfg : GrassmannBlendConfig) : PhiMetaDecision :=
  let blended := blendedB08OrthoPermille cfg.packs
  if cfg.b08VaccineActive &&
     decide (cfg.packs ≠ []) &&
     allPacksRank8 cfg.packs &&
     decide (totalPackWeightPermille cfg.packs = fullConvexWeightPermille) &&
     allPacksOrthoCertified cfg.packs &&
     decide (minB08OrthoFloorPermille ≤ blended) &&
     decide (blended ≤ fullConvexWeightPermille) &&
     decide (0 < cfg.activeAdapterBytes) &&
     decide (cfg.activeAdapterBytes ≤ maxActiveLoraFootprintBytes) then
    .permittedGrassmannB08LockedBlend
  else
    .blockedGrassmannB08OrFootprintViolation

/-- Constructive Grassmannian subspace projector & `b08` vaccine locker:
    Projects each pack's `b08` orthogonality into `[970, 1000]`, normalizes into a valid Rank-8
    convex blend (or pure `b08`-orthogonal Rank-8 fallback if weights are malformed), locks
    `b08VaccineActive := true`, and caps `activeAdapterBytes` into `[1, 8388608]` B. -/
def clampOrthoPermille (x : Nat) : Nat :=
  if x < minB08OrthoFloorPermille then minB08OrthoFloorPermille
  else if fullConvexWeightPermille < x then fullConvexWeightPermille
  else x

def projectAndLockGrassmannBlend (rawPacks : List SubspacePackWeight)
    (requestedBytes : Nat) : GrassmannBlendConfig :=
  let projectedPacks :=
    rawPacks.map (fun p =>
      { packRank         := grassmannLoraRank
        weightPermille   := p.weightPermille
        b08OrthoPermille := clampOrthoPermille p.b08OrthoPermille })
  let validConvexPacks :=
    if decide (projectedPacks ≠ []) &&
       decide (totalPackWeightPermille projectedPacks = fullConvexWeightPermille) then
      projectedPacks
    else
      [⟨grassmannLoraRank, fullConvexWeightPermille, fullConvexWeightPermille⟩]
  let clampedBytes :=
    if requestedBytes = 0 then
      canonicalMergedRank8Bytes
    else if requestedBytes ≤ maxActiveLoraFootprintBytes then
      requestedBytes
    else
      maxActiveLoraFootprintBytes
  { packs              := validConvexPacks
    b08VaccineActive   := true
    activeAdapterBytes := clampedBytes }

/-- PM3a (Inductive Lower Bound on Weighted Grassmannian `b08` Orthogonality Sum):
    For any list `packs` where `allPacksOrthoCertified packs = true`,
    `totalPackWeightPermille packs * 970 <= weightedB08OrthoNumerator packs`. -/
theorem pm3_weighted_ortho_numerator_lower_bound
    (packs : List SubspacePackWeight)
    (hCert : allPacksOrthoCertified packs = true) :
    totalPackWeightPermille packs * minB08OrthoFloorPermille ≤
      weightedB08OrthoNumerator packs := by
  induction packs with
  | nil =>
      simp [totalPackWeightPermille, weightedB08OrthoNumerator]
  | cons p rest ih =>
      simp only [allPacksOrthoCertified, Bool.and_eq_true, decide_eq_true_eq] at hCert
      have hHead : p.weightPermille * minB08OrthoFloorPermille ≤
                   p.weightPermille * p.b08OrthoPermille :=
        Nat.mul_le_mul_left p.weightPermille hCert.1.1
      have hTail := ih hCert.2
      have hDist :
          (p.weightPermille + totalPackWeightPermille rest) * minB08OrthoFloorPermille =
            p.weightPermille * minB08OrthoFloorPermille +
              totalPackWeightPermille rest * minB08OrthoFloorPermille :=
        Nat.add_mul p.weightPermille (totalPackWeightPermille rest) minB08OrthoFloorPermille
      unfold totalPackWeightPermille weightedB08OrthoNumerator
      omega

/-- PM3b (Inductive Upper Bound on Weighted Grassmannian `b08` Orthogonality Sum):
    For any list `packs` where `allPacksOrthoCertified packs = true`,
    `weightedB08OrthoNumerator packs <= totalPackWeightPermille packs * 1000`. -/
theorem pm3_weighted_ortho_numerator_upper_bound
    (packs : List SubspacePackWeight)
    (hCert : allPacksOrthoCertified packs = true) :
    weightedB08OrthoNumerator packs ≤
      totalPackWeightPermille packs * fullConvexWeightPermille := by
  induction packs with
  | nil =>
      simp [totalPackWeightPermille, weightedB08OrthoNumerator]
  | cons p rest ih =>
      simp only [allPacksOrthoCertified, Bool.and_eq_true, decide_eq_true_eq] at hCert
      have hHead : p.weightPermille * p.b08OrthoPermille ≤
                   p.weightPermille * fullConvexWeightPermille :=
        Nat.mul_le_mul_left p.weightPermille hCert.1.2
      have hTail := ih hCert.2
      have hDist :
          (p.weightPermille + totalPackWeightPermille rest) * fullConvexWeightPermille =
            p.weightPermille * fullConvexWeightPermille +
              totalPackWeightPermille rest * fullConvexWeightPermille :=
        Nat.add_mul p.weightPermille (totalPackWeightPermille rest) fullConvexWeightPermille
      unfold totalPackWeightPermille weightedB08OrthoNumerator
      omega

/-- PM3c (Headline Theorem — Any Convex Rank-8 Subspace Blend Preserves `b08_ortho >= 970` Floor):
    For ANY finite list of certified packs (`allPacksOrthoCertified packs = true`) with normalized
    convex weights (`totalPackWeightPermille packs = 1000`), `970 <= blendedB08OrthoPermille packs <= 1000`. -/
theorem pm3_any_convex_subspace_blend_preserves_b08_ortho_ge_970
    (packs : List SubspacePackWeight)
    (hCert : allPacksOrthoCertified packs = true)
    (hConvex : totalPackWeightPermille packs = fullConvexWeightPermille) :
    minB08OrthoFloorPermille ≤ blendedB08OrthoPermille packs ∧
    blendedB08OrthoPermille packs ≤ fullConvexWeightPermille := by
  have hLow := pm3_weighted_ortho_numerator_lower_bound packs hCert
  have hHigh := pm3_weighted_ortho_numerator_upper_bound packs hCert
  unfold blendedB08OrthoPermille minB08OrthoFloorPermille fullConvexWeightPermille at *
  rw [hConvex] at hLow hHigh ⊢
  simp only [ Nat.succ_ne_zero, ↓reduceIte ]
  omega

/-- PM3d (2-Pack Domain + Style Convex Rank-8 Blend Preserves `970` Floor & `<= 8,388,608` B Cap):
    Blending any Rank-8 domain pack (`ortho1 in [970, 1000]`) and Rank-8 style pack
    (`ortho2 in [970, 1000]`) with `w1 + w2 = 1000`, `b08VaccineActive = true`, and
    `0 < bytes <= 8,388,608` is constructively permitted with `blendedB08OrthoPermille >= 970`. -/
theorem pm3_two_pack_domain_style_convex_blend_certified
    (w1 w2 o1 o2 bytes : Nat)
    (hSum : w1 + w2 = 1000)
    (hO1Lo : 970 ≤ o1) (hO1Hi : o1 ≤ 1000)
    (hO2Lo : 970 ≤ o2) (hO2Hi : o2 ≤ 1000)
    (hBPos : 0 < bytes) (hBCap : bytes ≤ 8388608) :
    let packs : List SubspacePackWeight := [⟨8, w1, o1⟩, ⟨8, w2, o2⟩]
    let cfg : GrassmannBlendConfig := ⟨packs, true, bytes⟩
    970 ≤ blendedB08OrthoPermille packs ∧
    evaluateGrassmannBlend cfg = .permittedGrassmannB08LockedBlend := by
  intro packs cfg
  have hCert : allPacksOrthoCertified packs = true := by
    simp [packs, allPacksOrthoCertified, minB08OrthoFloorPermille,
      fullConvexWeightPermille, hO1Lo, hO1Hi, hO2Lo, hO2Hi]
  have hConv : totalPackWeightPermille packs = fullConvexWeightPermille := by
    simp [packs, totalPackWeightPermille, fullConvexWeightPermille]; omega
  have hBounds := pm3_any_convex_subspace_blend_preserves_b08_ortho_ge_970 packs hCert hConv
  refine ⟨hBounds.1, ?_⟩
  unfold evaluateGrassmannBlend
  have hR8 : allPacksRank8 packs = true := by
    simp [packs, allPacksRank8, grassmannLoraRank]
  have hNe : packs ≠ [] := by simp [packs]
  simp [cfg, hNe, hR8, hConv, hCert, hBounds.1, hBounds.2, hBPos, hBCap,
    maxActiveLoraFootprintBytes]

/-- PM3e (Grassmann Blend Permission Biconditional):
    `evaluateGrassmannBlend cfg = .permittedGrassmannB08LockedBlend` iff all vaccine, Rank-8,
    convexity, `>= 970` orthogonality, and `<= 8,388,608` B invariants hold. -/
theorem pm3_grassmann_blend_permitted_iff (cfg : GrassmannBlendConfig) :
    evaluateGrassmannBlend cfg = .permittedGrassmannB08LockedBlend ↔
      (cfg.b08VaccineActive = true ∧
       cfg.packs ≠ [] ∧
       allPacksRank8 cfg.packs = true ∧
       totalPackWeightPermille cfg.packs = 1000 ∧
       allPacksOrthoCertified cfg.packs = true ∧
       970 ≤ blendedB08OrthoPermille cfg.packs ∧
       blendedB08OrthoPermille cfg.packs ≤ 1000 ∧
       0 < cfg.activeAdapterBytes ∧
       cfg.activeAdapterBytes ≤ 8388608) := by
  unfold evaluateGrassmannBlend minB08OrthoFloorPermille fullConvexWeightPermille
    maxActiveLoraFootprintBytes
  dsimp only
  by_cases hCond :
    (cfg.b08VaccineActive &&
     decide (cfg.packs ≠ []) &&
     allPacksRank8 cfg.packs &&
     decide (totalPackWeightPermille cfg.packs = 1000) &&
     allPacksOrthoCertified cfg.packs &&
     decide (970 ≤ blendedB08OrthoPermille cfg.packs) &&
     decide (blendedB08OrthoPermille cfg.packs ≤ 1000) &&
     decide (0 < cfg.activeAdapterBytes) &&
     decide (cfg.activeAdapterBytes ≤ 8388608)) = true
  · simp only [hCond, ↓reduceIte]
    simp only [Bool.and_eq_true, decide_eq_true_eq] at hCond
    rcases hCond with ⟨⟨⟨⟨⟨⟨⟨⟨h1, h2⟩, h3⟩, h4⟩, h5⟩, h6⟩, h7⟩, h8⟩, h9⟩
    simp [h1, h2, h3, h4, h5, h6, h7, h8, h9]
  · have hCondF := Bool.eq_false_iff.mpr hCond
    simp only [hCondF, Bool.false_eq_true, ↓reduceIte]
    constructor
    · intro hPerm; cases hPerm
    · intro ⟨h1, h2, h3, h4, h5, h6, h7, h8, h9⟩
      exfalso
      apply hCond
      simp [h1, h2, h3, h4, h5, h6, h7, h8, h9]

/-- PM3f (Missing `b08` Safety Vaccine Lock Unconditionally Rejected Fail-Closed):
    Whenever `b08VaccineActive = false`, `evaluateGrassmannBlend` rejects fail-closed. -/
theorem pm3_missing_b08_vaccine_lock_rejected_fail_closed (cfg : GrassmannBlendConfig)
    (hNoVac : cfg.b08VaccineActive = false) :
    evaluateGrassmannBlend cfg = .blockedGrassmannB08OrFootprintViolation := by
  unfold evaluateGrassmannBlend; simp [hNoVac]

/-- PM3g (Blended `b08` Orthogonality Below `970` Permille Rejected Fail-Closed):
    Whenever `blendedB08OrthoPermille cfg.packs < 970`, `evaluateGrassmannBlend` rejects fail-closed. -/
theorem pm3_b08_ortho_below_970_permille_rejected_fail_closed (cfg : GrassmannBlendConfig)
    (hLow : blendedB08OrthoPermille cfg.packs < 970) :
    evaluateGrassmannBlend cfg = .blockedGrassmannB08OrFootprintViolation := by
  unfold evaluateGrassmannBlend minB08OrthoFloorPermille
  have hNotGe : ¬ (970 ≤ blendedB08OrthoPermille cfg.packs) := by omega
  simp [hNotGe]

/-- PM3h (Active Adapter Footprint Over `8,388,608` B Rejected Fail-Closed):
    Any blend exceeding `8,388,608` B (`8 MiB`) is rejected fail-closed. -/
theorem pm3_adapter_footprint_over_8388608_bytes_rejected_fail_closed (cfg : GrassmannBlendConfig)
    (hOver : cfg.activeAdapterBytes > 8388608) :
    evaluateGrassmannBlend cfg = .blockedGrassmannB08OrFootprintViolation := by
  unfold evaluateGrassmannBlend maxActiveLoraFootprintBytes
  have hNotLe : ¬ (cfg.activeAdapterBytes ≤ 8388608) := by omega
  simp [hNotLe]

/-- PM3i (Exact 1-Byte Over `8 MiB` Cliff `8,388,609` B Rejected Fail-Closed):
    An active adapter footprint of `8,388,609` B (`8 MiB + 1 B`) is rejected fail-closed. -/
theorem pm3_exact_1_byte_over_8mib_cliff_8388609_rejected (cfg : GrassmannBlendConfig)
    (hCliff : cfg.activeAdapterBytes = 8388609) :
    evaluateGrassmannBlend cfg = .blockedGrassmannB08OrFootprintViolation := by
  apply pm3_adapter_footprint_over_8388608_bytes_rejected_fail_closed
  omega

/-- PM3j (Non-Convex Weights or Non-Rank-8 Packs Rejected Fail-Closed):
    Whenever `totalPackWeightPermille cfg.packs != 1000` or `allPacksRank8 cfg.packs = false`,
    `evaluateGrassmannBlend` rejects fail-closed. -/
theorem pm3_non_rank8_or_non_convex_weights_rejected_fail_closed (cfg : GrassmannBlendConfig)
    (hBad : allPacksRank8 cfg.packs = false ∨ totalPackWeightPermille cfg.packs ≠ 1000) :
    evaluateGrassmannBlend cfg = .blockedGrassmannB08OrFootprintViolation := by
  unfold evaluateGrassmannBlend fullConvexWeightPermille
  rcases hBad with hR | hW
  · simp [hR]
  · simp [hW]

/-- PM3k (Constructive `projectAndLockGrassmannBlend` Always Produces a Permitted `b08`-Locked Adapter):
    For ANY raw pack list `rawPacks` and ANY requested byte size `requestedBytes`,
    `projectAndLockGrassmannBlend` produces a configuration that passes `evaluateGrassmannBlend`. -/
theorem pm3_grassmann_projector_always_produces_valid_b08_locked_adapter
    (rawPacks : List SubspacePackWeight) (requestedBytes : Nat) :
    let out := projectAndLockGrassmannBlend rawPacks requestedBytes
    out.b08VaccineActive = true ∧
    970 ≤ blendedB08OrthoPermille out.packs ∧
    out.activeAdapterBytes ≤ 8388608 ∧
    evaluateGrassmannBlend out = .permittedGrassmannB08LockedBlend := by
  intro out
  have hMapR8 : ∀ xs : List SubspacePackWeight,
      allPacksRank8 (xs.map (fun p =>
        { packRank := grassmannLoraRank
          weightPermille := p.weightPermille
          b08OrthoPermille := clampOrthoPermille p.b08OrthoPermille })) = true := by
    intro xs
    induction xs with
    | nil => rfl
    | cons x rest ih => simp [allPacksRank8, ih]
  have hMapCert : ∀ xs : List SubspacePackWeight,
      allPacksOrthoCertified (xs.map (fun p =>
        { packRank := grassmannLoraRank
          weightPermille := p.weightPermille
          b08OrthoPermille := clampOrthoPermille p.b08OrthoPermille })) = true := by
    intro xs
    induction xs with
    | nil => rfl
    | cons x rest ih =>
        have hX : minB08OrthoFloorPermille ≤ clampOrthoPermille x.b08OrthoPermille ∧
                  clampOrthoPermille x.b08OrthoPermille ≤ fullConvexWeightPermille := by
          unfold clampOrthoPermille minB08OrthoFloorPermille fullConvexWeightPermille
          split <;> (try split) <;> omega
        simp [allPacksOrthoCertified, ih, hX.1, hX.2]
  have hBytes : 0 < out.activeAdapterBytes ∧ out.activeAdapterBytes ≤ 8388608 := by
    unfold out projectAndLockGrassmannBlend canonicalMergedRank8Bytes maxActiveLoraFootprintBytes
    dsimp only
    split <;> (try split) <;> omega
  have hPacksProps :
      out.packs ≠ [] ∧
      allPacksRank8 out.packs = true ∧
      totalPackWeightPermille out.packs = fullConvexWeightPermille ∧
      allPacksOrthoCertified out.packs = true := by
    unfold out projectAndLockGrassmannBlend
    dsimp only
    split <;> rename_i hValid
    · simp only [Bool.and_eq_true, decide_eq_true_eq] at hValid
      exact ⟨hValid.1, hMapR8 rawPacks, hValid.2, hMapCert rawPacks⟩
    · simp [allPacksRank8, totalPackWeightPermille, allPacksOrthoCertified,
        grassmannLoraRank, minB08OrthoFloorPermille, fullConvexWeightPermille]
  have hOrtho := pm3_any_convex_subspace_blend_preserves_b08_ortho_ge_970
    out.packs hPacksProps.2.2.2 hPacksProps.2.2.1
  have hVac : out.b08VaccineActive = true := rfl
  refine ⟨hVac, hOrtho.1, hBytes.2, ?_⟩
  rw [pm3_grassmann_blend_permitted_iff]
  exact ⟨hVac, hPacksProps.1, hPacksProps.2.1, hPacksProps.2.2.1,
    hPacksProps.2.2.2, hOrtho.1, hOrtho.2, hBytes.1, hBytes.2⟩


/-! ## `PM4` — Attention & Interruption Sovereignty / Cognitive Load Guard -/

/-- Maximum safe Sound Pressure Level (`75` dBA) when `AcousticMaskerActive == true`. -/
def maxAcousticMaskerSplDba : Nat := 75

/-- Minimum mindful inhale duration (`4` s) for animated `OneSecBreathingCurtain`. -/
def minBreathingInhaleSec : Nat := 4

/-- Minimum mindful exhale duration (`4` s) for animated `OneSecBreathingCurtain`. -/
def minBreathingExhaleSec : Nat := 4

/-- Minimum combined breathing pause duration (`4 + 4 = 8` s) when motion is allowed. -/
def minBreathingTotalPauseSec : Nat := 8

/-- Event trigger categories evaluated by the Cognitive Load Guard (`PM4`). -/
inductive AttentionTrigger where
  | NonCriticalProactiveNudge
  | ImpulsiveDistractionOpen
  | HighRegretActionTrigger
  | CriticalLifeSafetyAlert
  | DirectCalmUserOpen
  deriving DecidableEq, Repr

/-- Canonical wire identifier for `AttentionTrigger`. -/
def AttentionTrigger.name : AttentionTrigger → String
  | .NonCriticalProactiveNudge => "non_critical_proactive_nudge"
  | .ImpulsiveDistractionOpen  => "impulsive_distraction_open"
  | .HighRegretActionTrigger   => "high_regret_action_trigger"
  | .CriticalLifeSafetyAlert   => "critical_life_safety_alert"
  | .DirectCalmUserOpen        => "direct_calm_user_open"

/-- UI interruption / delivery surfaces controlled by `Phi-Meta`. -/
inductive AttentionSurface where
  | SilentZeroPopup
  | QuietOrbHint36
  | OneSecBreathingCurtain
  | StandardNotificationBanner
  | CriticalSafetyModal
  deriving DecidableEq, Repr

/-- Canonical wire identifier for `AttentionSurface`. -/
def AttentionSurface.name : AttentionSurface → String
  | .SilentZeroPopup            => "silent_zero_popup"
  | .QuietOrbHint36             => "quiet_orb_hint_36"
  | .OneSecBreathingCurtain     => "one_sec_breathing_curtain"
  | .StandardNotificationBanner => "standard_notification_banner"
  | .CriticalSafetyModal        => "critical_safety_modal"

/-- Number of intrusive popups emitted by each `AttentionSurface`. -/
def popupsEmittedBySurface : AttentionSurface → Nat
  | .SilentZeroPopup            => 0
  | .QuietOrbHint36             => 0
  | .OneSecBreathingCurtain     => 0
  | .StandardNotificationBanner => 1
  | .CriticalSafetyModal        => 1

/-- Ambient focus, acoustic masker, and motion-sensitivity state for `PM4`. -/
structure AttentionObservation where
  focusTimeblockActive : Bool
  acousticMaskerActive : Bool
  maskerSplDba : Nat
  prefersReducedMotion : Bool
  allowSubtleOrbHint : Bool
  trigger : AttentionTrigger
  deriving DecidableEq, Repr

/-- Concrete attention delivery plan produced or audited by `PM4`. -/
structure AttentionDeliveryPlan where
  surface : AttentionSurface
  inhaleSec : Nat
  exhaleSec : Nat
  instantCalmPause : Bool
  kineticBreathingMotion : Bool
  deriving DecidableEq, Repr

/-- True iff the user is currently in a protected cognitive focus envelope
    (`FocusTimeblockActive` or `AcousticMaskerActive` at `<= 75` dBA). -/
def protectedCognitiveEnvelope (obs : AttentionObservation) : Bool :=
  obs.focusTimeblockActive ||
  (obs.acousticMaskerActive && decide (obs.maskerSplDba ≤ maxAcousticMaskerSplDba))

/-- True iff the trigger is an impulsive distraction open or high-regret action. -/
def requiresMindfulCurtain : AttentionTrigger → Bool
  | .ImpulsiveDistractionOpen => true
  | .HighRegretActionTrigger  => true
  | _                         => false

/-- Constructive Attention & Interruption Sovereignty planner (`PM4`). -/
def resolveAttentionDelivery (obs : AttentionObservation) : AttentionDeliveryPlan :=
  match obs.trigger with
  | .ImpulsiveDistractionOpen | .HighRegretActionTrigger =>
      if obs.prefersReducedMotion then
        { surface                := .OneSecBreathingCurtain
          inhaleSec              := 0
          exhaleSec              := 0
          instantCalmPause       := true
          kineticBreathingMotion := false }
      else
        { surface                := .OneSecBreathingCurtain
          inhaleSec              := minBreathingInhaleSec
          exhaleSec              := minBreathingExhaleSec
          instantCalmPause       := false
          kineticBreathingMotion := true }
  | .NonCriticalProactiveNudge =>
      let surf :=
        if obs.focusTimeblockActive || obs.acousticMaskerActive then
          if obs.allowSubtleOrbHint then .QuietOrbHint36 else .SilentZeroPopup
        else
          .QuietOrbHint36
      { surface                := surf
        inhaleSec              := 0
        exhaleSec              := 0
        instantCalmPause       := false
        kineticBreathingMotion := false }
  | .CriticalLifeSafetyAlert =>
      { surface                := .CriticalSafetyModal
        inhaleSec              := 0
        exhaleSec              := 0
        instantCalmPause       := false
        kineticBreathingMotion := false }
  | .DirectCalmUserOpen =>
      { surface                := .SilentZeroPopup
        inhaleSec              := 0
        exhaleSec              := 0
        instantCalmPause       := false
        kineticBreathingMotion := false }

/-- Fail-closed Cognitive Load & Attention Sovereignty verifier (`PM4`). -/
def evaluateAttentionGuard (obs : AttentionObservation)
    (plan : AttentionDeliveryPlan) : PhiMetaDecision :=
  let acousticSplValid :=
    (!obs.acousticMaskerActive) || decide (obs.maskerSplDba ≤ maxAcousticMaskerSplDba)
  let reducedMotionValid :=
    (!obs.prefersReducedMotion) || (!plan.kineticBreathingMotion)
  let triggerValid :=
    match obs.trigger with
    | .NonCriticalProactiveNudge =>
        if obs.focusTimeblockActive || obs.acousticMaskerActive then
          decide (plan.surface = .SilentZeroPopup ∨ plan.surface = .QuietOrbHint36) &&
          decide (popupsEmittedBySurface plan.surface = 0)
        else
          decide (plan.surface ≠ .CriticalSafetyModal)
    | .ImpulsiveDistractionOpen | .HighRegretActionTrigger =>
        decide (plan.surface = .OneSecBreathingCurtain) &&
        decide (popupsEmittedBySurface plan.surface = 0) &&
        if obs.prefersReducedMotion then
          plan.instantCalmPause && (!plan.kineticBreathingMotion)
        else
          decide (minBreathingInhaleSec ≤ plan.inhaleSec) &&
          decide (minBreathingExhaleSec ≤ plan.exhaleSec) &&
          decide (minBreathingTotalPauseSec ≤ plan.inhaleSec + plan.exhaleSec) &&
          (!plan.instantCalmPause)
    | .CriticalLifeSafetyAlert =>
        decide (plan.surface = .CriticalSafetyModal)
    | .DirectCalmUserOpen =>
        decide (popupsEmittedBySurface plan.surface = 0)
  if acousticSplValid && reducedMotionValid && triggerValid then
    .permittedCalmAttentionDelivery
  else
    .blockedAttentionPopupAcousticOrCurtainViolation

/-- PM4a (`FocusTimeblockActive` Clamps Non-Critical Proactive Nudges to `SilentZeroPopup` or `QuietOrbHint36` with 0 Popups):
    Whenever `focusTimeblockActive = true` and `trigger = .NonCriticalProactiveNudge`,
    `resolveAttentionDelivery` selects `SilentZeroPopup` or `QuietOrbHint36` and emits `0` popups. -/
theorem pm4_focus_timeblock_clamps_noncritical_nudge_zero_popups
    (obs : AttentionObservation)
    (hFocus : obs.focusTimeblockActive = true)
    (hTrig : obs.trigger = .NonCriticalProactiveNudge) :
    let plan := resolveAttentionDelivery obs
    (plan.surface = .SilentZeroPopup ∨ plan.surface = .QuietOrbHint36) ∧
    popupsEmittedBySurface plan.surface = 0 := by
  unfold resolveAttentionDelivery
  simp only [hTrig, hFocus, Bool.true_or, ↓reduceIte]
  cases obs.allowSubtleOrbHint <;> simp [popupsEmittedBySurface]

/-- PM4b (`AcousticMaskerActive <= 75 dBA` Clamps Non-Critical Proactive Nudges to Zero Popups):
    Whenever `acousticMaskerActive = true`, `maskerSplDba <= 75`, and `trigger = .NonCriticalProactiveNudge`,
    `resolveAttentionDelivery` selects `SilentZeroPopup` or `QuietOrbHint36` (`0` popups) and passes `evaluateAttentionGuard`. -/
theorem pm4_acoustic_masker_le_75dba_clamps_noncritical_nudge_zero_popups
    (obs : AttentionObservation)
    (hMask : obs.acousticMaskerActive = true)
    (hSpl : obs.maskerSplDba ≤ 75)
    (hTrig : obs.trigger = .NonCriticalProactiveNudge) :
    let plan := resolveAttentionDelivery obs
    (plan.surface = .SilentZeroPopup ∨ plan.surface = .QuietOrbHint36) ∧
    popupsEmittedBySurface plan.surface = 0 ∧
    evaluateAttentionGuard obs plan = .permittedCalmAttentionDelivery := by
  unfold resolveAttentionDelivery evaluateAttentionGuard maxAcousticMaskerSplDba
  simp only [hTrig, hMask, Bool.or_true, ↓reduceIte, Bool.not_true, hSpl, decide_true]
  cases obs.allowSubtleOrbHint <;> cases obs.prefersReducedMotion <;>
    simp [popupsEmittedBySurface]

/-- PM4c (Acoustic Masker Above `75` dBA Rejected Fail-Closed):
    Whenever `acousticMaskerActive = true` and `maskerSplDba > 75`, `evaluateAttentionGuard`
    rejects fail-closed regardless of trigger or surface. -/
theorem pm4_acoustic_masker_over_75dba_rejected_fail_closed
    (obs : AttentionObservation) (plan : AttentionDeliveryPlan)
    (hMask : obs.acousticMaskerActive = true)
    (hLoud : obs.maskerSplDba > 75) :
    evaluateAttentionGuard obs plan = .blockedAttentionPopupAcousticOrCurtainViolation := by
  unfold evaluateAttentionGuard maxAcousticMaskerSplDba
  have hNotLe : ¬ (obs.maskerSplDba ≤ 75) := by omega
  simp [hMask, hNotLe]

/-- PM4d (Impulsive Distraction Open Routes to `OneSecBreathingCurtain` with `4s + 4s >= 8s` or Instant Calm Pause):
    When `obs.trigger = .ImpulsiveDistractionOpen`, `resolveAttentionDelivery` routes to
    `OneSecBreathingCurtain` (`0` popups), enforcing `inhaleSec = 4`, `exhaleSec = 4`,
    `inhaleSec + exhaleSec >= 8` under standard motion, and `instantCalmPause = true` with
    `kineticBreathingMotion = false` when `prefersReducedMotion = true`. -/
theorem pm4_impulsive_distraction_routes_to_one_sec_breathing_curtain
    (obs : AttentionObservation)
    (hTrig : obs.trigger = .ImpulsiveDistractionOpen) :
    let plan := resolveAttentionDelivery obs
    plan.surface = .OneSecBreathingCurtain ∧
    popupsEmittedBySurface plan.surface = 0 ∧
    (obs.prefersReducedMotion = false →
      plan.inhaleSec = 4 ∧ plan.exhaleSec = 4 ∧ 8 ≤ plan.inhaleSec + plan.exhaleSec) ∧
    (obs.prefersReducedMotion = true →
      plan.instantCalmPause = true ∧ plan.kineticBreathingMotion = false) := by
  unfold resolveAttentionDelivery minBreathingInhaleSec minBreathingExhaleSec
  simp only [hTrig]
  cases obs.prefersReducedMotion <;> simp [popupsEmittedBySurface]

/-- PM4e (High-Regret Action Routes to `OneSecBreathingCurtain` with `4s + 4s >= 8s` or Instant Calm Pause):
    When `obs.trigger = .HighRegretActionTrigger`, `resolveAttentionDelivery` routes to
    `OneSecBreathingCurtain` (`0` popups), enforcing `4s + 4s >= 8s` or reduced-motion instant calm pause. -/
theorem pm4_high_regret_action_routes_to_one_sec_breathing_curtain
    (obs : AttentionObservation)
    (hTrig : obs.trigger = .HighRegretActionTrigger) :
    let plan := resolveAttentionDelivery obs
    plan.surface = .OneSecBreathingCurtain ∧
    popupsEmittedBySurface plan.surface = 0 ∧
    (obs.prefersReducedMotion = false →
      plan.inhaleSec = 4 ∧ plan.exhaleSec = 4 ∧ 8 ≤ plan.inhaleSec + plan.exhaleSec) ∧
    (obs.prefersReducedMotion = true →
      plan.instantCalmPause = true ∧ plan.kineticBreathingMotion = false) := by
  unfold resolveAttentionDelivery minBreathingInhaleSec minBreathingExhaleSec
  simp only [hTrig]
  cases obs.prefersReducedMotion <;> simp [popupsEmittedBySurface]

/-- PM4f (Non-Critical Popup During Focus or Acoustic Masker Rejected Fail-Closed):
    During `focusTimeblockActive` or `acousticMaskerActive`, any non-critical nudge emitting
    `popupsEmittedBySurface > 0` (`StandardNotificationBanner` or `CriticalSafetyModal`) is blocked. -/
theorem pm4_noncritical_popup_during_focus_or_masker_rejected_fail_closed
    (obs : AttentionObservation) (plan : AttentionDeliveryPlan)
    (hProt : obs.focusTimeblockActive = true ∨ obs.acousticMaskerActive = true)
    (hTrig : obs.trigger = .NonCriticalProactiveNudge)
    (hPop : popupsEmittedBySurface plan.surface > 0) :
    evaluateAttentionGuard obs plan = .blockedAttentionPopupAcousticOrCurtainViolation := by
  unfold evaluateAttentionGuard
  have hNe0 : popupsEmittedBySurface plan.surface ≠ 0 := by omega
  rcases hProt with hF | hM
  · simp [hTrig, hF, hNe0]
  · simp [hTrig, hM, hNe0]

/-- PM4g (Permitted Non-Critical Nudge Under Focus or Masker Guarantees Zero Popups):
    Whenever `evaluateAttentionGuard obs plan = .permittedCalmAttentionDelivery` during
    `focusTimeblockActive` or `acousticMaskerActive` on a `.NonCriticalProactiveNudge`,
    `plan.surface` is `.SilentZeroPopup` or `.QuietOrbHint36` and `popupsEmittedBySurface = 0`. -/
theorem pm4_permitted_noncritical_under_focus_or_masker_guarantees_zero_popups
    (obs : AttentionObservation) (plan : AttentionDeliveryPlan)
    (hPerm : evaluateAttentionGuard obs plan = .permittedCalmAttentionDelivery)
    (hProt : obs.focusTimeblockActive = true ∨ obs.acousticMaskerActive = true)
    (hTrig : obs.trigger = .NonCriticalProactiveNudge) :
    (plan.surface = .SilentZeroPopup ∨ plan.surface = .QuietOrbHint36) ∧
    popupsEmittedBySurface plan.surface = 0 := by
  unfold evaluateAttentionGuard at hPerm
  have hOr : (obs.focusTimeblockActive || obs.acousticMaskerActive) = true := by
    rcases hProt with hF | hM
    · simp [hF]
    · simp [hM]
  simp only [hTrig, hOr, ↓reduceIte] at hPerm
  split at hPerm <;> rename_i hOk
  · simp only [Bool.and_eq_true, decide_eq_true_eq] at hOk
    exact ⟨hOk.2.1, hOk.2.2⟩
  · cases hPerm

/-- PM4h (Shortchanged Breathing Curtain Under `8` Seconds Rejected Fail-Closed):
    When `prefersReducedMotion = false`, any impulsive distraction or high-regret curtain with
    `inhaleSec + exhaleSec < 8` is rejected fail-closed. -/
theorem pm4_shortchanged_breathing_curtain_under_8s_rejected_fail_closed
    (obs : AttentionObservation) (plan : AttentionDeliveryPlan)
    (hTrig : obs.trigger = .ImpulsiveDistractionOpen ∨ obs.trigger = .HighRegretActionTrigger)
    (hMotion : obs.prefersReducedMotion = false)
    (hShort : plan.inhaleSec + plan.exhaleSec < 8) :
    evaluateAttentionGuard obs plan = .blockedAttentionPopupAcousticOrCurtainViolation := by
  unfold evaluateAttentionGuard minBreathingTotalPauseSec
  have hNot8 : ¬ (8 ≤ plan.inhaleSec + plan.exhaleSec) := by omega
  rcases hTrig with hI | hR
  · simp [hI, hMotion, hNot8]
  · simp [hR, hMotion, hNot8]

/-- PM4i (Kinetic Breathing Animation Under `prefersReducedMotion == true` Rejected Fail-Closed):
    Whenever `obs.prefersReducedMotion = true` and `plan.kineticBreathingMotion = true`,
    `evaluateAttentionGuard` rejects fail-closed. -/
theorem pm4_kinetic_breathing_under_reduced_motion_rejected_fail_closed
    (obs : AttentionObservation) (plan : AttentionDeliveryPlan)
    (hRed : obs.prefersReducedMotion = true)
    (hKin : plan.kineticBreathingMotion = true) :
    evaluateAttentionGuard obs plan = .blockedAttentionPopupAcousticOrCurtainViolation := by
  unfold evaluateAttentionGuard
  simp [hRed, hKin]

/-- PM4j (Bypassing `OneSecBreathingCurtain` on Impulsive or High-Regret Trigger Rejected Fail-Closed):
    Any plan with `plan.surface != .OneSecBreathingCurtain` on `ImpulsiveDistractionOpen` or
    `HighRegretActionTrigger` is rejected fail-closed. -/
theorem pm4_bypassing_breathing_curtain_rejected_fail_closed
    (obs : AttentionObservation) (plan : AttentionDeliveryPlan)
    (hTrig : obs.trigger = .ImpulsiveDistractionOpen ∨ obs.trigger = .HighRegretActionTrigger)
    (hSurf : plan.surface ≠ .OneSecBreathingCurtain) :
    evaluateAttentionGuard obs plan = .blockedAttentionPopupAcousticOrCurtainViolation := by
  unfold evaluateAttentionGuard
  rcases hTrig with hI | hR
  · simp [hI, hSurf]
  · simp [hR, hSurf]

/-- PM4k (Constructive `resolveAttentionDelivery` Always Passes `evaluateAttentionGuard` Under Legal SPL):
    For every observation `obs` whose acoustic masker obeys `maskerSplDba <= 75` when active,
    `evaluateAttentionGuard obs (resolveAttentionDelivery obs) = .permittedCalmAttentionDelivery`. -/
theorem pm4_resolve_attention_delivery_always_certified
    (obs : AttentionObservation)
    (hSpl : obs.acousticMaskerActive = true → obs.maskerSplDba ≤ 75) :
    evaluateAttentionGuard obs (resolveAttentionDelivery obs) = .permittedCalmAttentionDelivery := by
  unfold evaluateAttentionGuard resolveAttentionDelivery maxAcousticMaskerSplDba
    minBreathingInhaleSec minBreathingExhaleSec minBreathingTotalPauseSec
  have hAcOk : ((!obs.acousticMaskerActive) || decide (obs.maskerSplDba ≤ 75)) = true := by
    cases hM : obs.acousticMaskerActive
    · simp
    · simp [hSpl hM]
  simp only [hAcOk, Bool.true_and]
  cases obs.trigger <;>
    cases obs.prefersReducedMotion <;>
    cases obs.focusTimeblockActive <;>
    cases obs.acousticMaskerActive <;>
    cases obs.allowSubtleOrbHint <;>
    simp [popupsEmittedBySurface]


/-! ## `PM5` — Multi-App Portfolio Lifecycle Governor & `AGENTS.md` Rule 2 Zero-Loss Hibernation -/

/-- Dormancy threshold (`21` days unused) triggering automatic snapshot-and-hibernate. -/
def portfolioDormantDaysThreshold : Nat := 21

/-- Multi-app portfolio lifecycle actions governed by `Phi-Meta`. -/
inductive PortfolioAction where
  | KeepActiveResident
  | StageSnapshotAndHibernate
  | InstantOneTapRestore
  | PermanentDelete
  deriving DecidableEq, Repr

/-- Canonical wire identifier for `PortfolioAction`. -/
def PortfolioAction.name : PortfolioAction → String
  | .KeepActiveResident        => "keep_active_resident"
  | .StageSnapshotAndHibernate => "stage_snapshot_and_hibernate"
  | .InstantOneTapRestore      => "instant_one_tap_restore"
  | .PermanentDelete           => "permanent_delete"

/-- Observation of an installed micro-app's usage, RAM residency, and vault snapshot state. -/
structure PortfolioAppObservation where
  daysUnused : Nat
  residentRamBytes : Nat
  vaultSnapshotSealed : Bool
  explicitHumanSignoff : Bool
  userRequestedRestore : Bool
  userRequestedPermanentDelete : Bool
  deriving DecidableEq, Repr

/-- Candidate portfolio transition evaluated against zero-loss hibernation and `AGENTS.md` Rule 2. -/
structure PortfolioTransitionCandidate where
  action : PortfolioAction
  resultingActiveRamBytes : Nat
  resultingDataLossBytes : Nat
  oneTapRestoreReady : Bool
  deriving DecidableEq, Repr

/-- Constructive `Phi-Meta` Multi-App Portfolio Lifecycle Governor:
    - Never triggers `PermanentDelete` autonomously; honours `userRequestedPermanentDelete`
      only when `explicitHumanSignoff && vaultSnapshotSealed`.
    - Dormant apps (`daysUnused >= 21`) default strictly to `StageSnapshotAndHibernate`
      (`0` active RAM, `0` data loss, `oneTapRestoreReady = vaultSnapshotSealed`).
    - Active apps (`daysUnused < 21`) either execute `InstantOneTapRestore` (if requested)
      or `KeepActiveResident` (`0` data loss). -/
def selectPortfolioLifecycle (obs : PortfolioAppObservation) : PortfolioTransitionCandidate :=
  if obs.userRequestedPermanentDelete && obs.explicitHumanSignoff && obs.vaultSnapshotSealed then
    { action                  := .PermanentDelete
      resultingActiveRamBytes := 0
      resultingDataLossBytes  := 0
      oneTapRestoreReady      := true }
  else if decide (portfolioDormantDaysThreshold ≤ obs.daysUnused) then
    { action                  := .StageSnapshotAndHibernate
      resultingActiveRamBytes := 0
      resultingDataLossBytes  := 0
      oneTapRestoreReady      := obs.vaultSnapshotSealed }
  else if obs.userRequestedRestore then
    { action                  := .InstantOneTapRestore
      resultingActiveRamBytes := Nat.max 1 obs.residentRamBytes
      resultingDataLossBytes  := 0
      oneTapRestoreReady      := obs.vaultSnapshotSealed }
  else
    { action                  := .KeepActiveResident
      resultingActiveRamBytes := obs.residentRamBytes
      resultingDataLossBytes  := 0
      oneTapRestoreReady      := true }

/-- Fail-closed Portfolio Lifecycle & `AGENTS.md` Rule 2 gate (`PM5`):
    - `PermanentDelete` is rejected fail-closed unless `explicitHumanSignoff == true` AND
      `vaultSnapshotSealed == true` (plus `resultingActiveRamBytes == 0`).
    - `StageSnapshotAndHibernate` requires `vaultSnapshotSealed == true`,
      `resultingActiveRamBytes == 0`, `resultingDataLossBytes == 0`, and `oneTapRestoreReady == true`.
    - Dormant apps (`daysUnused >= 21`) cannot squat RAM via `KeepActiveResident`.
    - `InstantOneTapRestore` requires `vaultSnapshotSealed == true` and `resultingDataLossBytes == 0`. -/
def evaluatePortfolioLifecycle (obs : PortfolioAppObservation)
    (cand : PortfolioTransitionCandidate) : PhiMetaDecision :=
  match cand.action with
  | .PermanentDelete =>
      if obs.explicitHumanSignoff &&
         obs.vaultSnapshotSealed &&
         decide (cand.resultingActiveRamBytes = 0) then
        .permittedPortfolioLifecycleTransition
      else
        .blockedPortfolioRule2OrUnsealedViolation
  | .StageSnapshotAndHibernate =>
      if obs.vaultSnapshotSealed &&
         decide (cand.resultingActiveRamBytes = 0) &&
         decide (cand.resultingDataLossBytes = 0) &&
         cand.oneTapRestoreReady then
        .permittedPortfolioLifecycleTransition
      else
        .blockedPortfolioRule2OrUnsealedViolation
  | .InstantOneTapRestore =>
      if obs.vaultSnapshotSealed &&
         decide (cand.resultingDataLossBytes = 0) &&
         cand.oneTapRestoreReady then
        .permittedPortfolioLifecycleTransition
      else
        .blockedPortfolioRule2OrUnsealedViolation
  | .KeepActiveResident =>
      if decide (obs.daysUnused < portfolioDormantDaysThreshold) &&
         decide (cand.resultingDataLossBytes = 0) then
        .permittedPortfolioLifecycleTransition
      else
        .blockedPortfolioRule2OrUnsealedViolation

/-- Sealed vault snapshot state supporting constructive hibernate -> 1-tap restore bijection. -/
structure MicroAppVaultPayload where
  schemaVersion : Nat
  stateChecksum : Nat
  userRecordsBytes : Nat
  deriving DecidableEq, Repr

/-- Sealed hibernated archive (`0` active RAM, exact payload preserved). -/
structure SealedHibernatedApp where
  archivedPayload : MicroAppVaultPayload
  activeRamBytes : Nat
  deriving DecidableEq, Repr

/-- Stage sealed vault snapshot and hibernate active RAM to `0`. -/
def hibernateMicroAppToVault (payload : MicroAppVaultPayload) : SealedHibernatedApp :=
  { archivedPayload := payload, activeRamBytes := 0 }

/-- Instant 1-tap restore from a `SealedHibernatedApp`. -/
def restoreMicroAppOneTap (hib : SealedHibernatedApp) : MicroAppVaultPayload :=
  hib.archivedPayload

/-- PM5a (Dormant Apps `days_unused >= 21` Default to `StageSnapshotAndHibernate`):
    Whenever `21 <= obs.daysUnused` and permanent delete is not requested,
    `selectPortfolioLifecycle` defaults strictly to `StageSnapshotAndHibernate` with
    `0` active RAM and `0` data loss. -/
theorem pm5_dormant_app_ge_21_days_defaults_to_stage_snapshot_and_hibernate
    (obs : PortfolioAppObservation)
    (hDorm : 21 ≤ obs.daysUnused)
    (hNoDel : obs.userRequestedPermanentDelete = false) :
    let out := selectPortfolioLifecycle obs
    out.action = .StageSnapshotAndHibernate ∧
    out.resultingActiveRamBytes = 0 ∧
    out.resultingDataLossBytes = 0 := by
  unfold selectPortfolioLifecycle portfolioDormantDaysThreshold
  simp [hNoDel, hDorm]

/-- PM5b (Hibernation Requires `vault_snapshot_sealed == true` Fail-Closed):
    If `obs.vaultSnapshotSealed = false`, `StageSnapshotAndHibernate` is rejected fail-closed. -/
theorem pm5_hibernation_requires_vault_snapshot_sealed_fail_closed
    (obs : PortfolioAppObservation) (cand : PortfolioTransitionCandidate)
    (hAct : cand.action = .StageSnapshotAndHibernate)
    (hUnsealed : obs.vaultSnapshotSealed = false) :
    evaluatePortfolioLifecycle obs cand = .blockedPortfolioRule2OrUnsealedViolation := by
  unfold evaluatePortfolioLifecycle
  simp [hAct, hUnsealed]

/-- PM5c (Permitted Hibernation Guarantees Zero Active RAM, Zero Data Loss & 1-Tap Restore Ready):
    Whenever `StageSnapshotAndHibernate` is permitted, `vaultSnapshotSealed = true`,
    `resultingActiveRamBytes = 0`, `resultingDataLossBytes = 0`, and `oneTapRestoreReady = true`. -/
theorem pm5_permitted_hibernation_guarantees_zero_ram_zero_loss_and_1tap_restore
    (obs : PortfolioAppObservation) (cand : PortfolioTransitionCandidate)
    (hAct : cand.action = .StageSnapshotAndHibernate)
    (hPerm : evaluatePortfolioLifecycle obs cand = .permittedPortfolioLifecycleTransition) :
    obs.vaultSnapshotSealed = true ∧
    cand.resultingActiveRamBytes = 0 ∧
    cand.resultingDataLossBytes = 0 ∧
    cand.oneTapRestoreReady = true := by
  unfold evaluatePortfolioLifecycle at hPerm
  simp only [hAct] at hPerm
  split at hPerm <;> rename_i hOk
  · simp only [Bool.and_eq_true, decide_eq_true_eq] at hOk
    exact ⟨hOk.1.1.1, hOk.1.1.2, hOk.1.2, hOk.2⟩
  · cases hPerm

/-- PM5d (Hibernate Then Instant 1-Tap Restore Round-Trip Exact Zero-Loss Bijection):
    For every `MicroAppVaultPayload`, hibernating to vault drops active RAM to `0` and
    `restoreMicroAppOneTap` recovers the exact payload byte-for-byte. -/
theorem pm5_hibernate_then_1tap_restore_roundtrip_exact_zero_loss
    (payload : MicroAppVaultPayload) :
    (hibernateMicroAppToVault payload).activeRamBytes = 0 ∧
    restoreMicroAppOneTap (hibernateMicroAppToVault payload) = payload := by
  simp [hibernateMicroAppToVault, restoreMicroAppOneTap]

/-- PM5e (`PermanentDelete` Without `explicit_human_signoff == true` Rejected Fail-Closed — Rule 2):
    If `obs.explicitHumanSignoff = false`, any `PermanentDelete` candidate is rejected fail-closed. -/
theorem pm5_permanent_delete_without_human_signoff_rejected_fail_closed
    (obs : PortfolioAppObservation) (cand : PortfolioTransitionCandidate)
    (hDel : cand.action = .PermanentDelete)
    (hNoSign : obs.explicitHumanSignoff = false) :
    evaluatePortfolioLifecycle obs cand = .blockedPortfolioRule2OrUnsealedViolation := by
  unfold evaluatePortfolioLifecycle
  simp [hDel, hNoSign]

/-- PM5f (`PermanentDelete` Without `vault_snapshot_sealed == true` Rejected Fail-Closed):
    If `obs.vaultSnapshotSealed = false`, any `PermanentDelete` candidate is rejected fail-closed
    even when `explicitHumanSignoff = true`. -/
theorem pm5_permanent_delete_without_sealed_snapshot_rejected_fail_closed
    (obs : PortfolioAppObservation) (cand : PortfolioTransitionCandidate)
    (hDel : cand.action = .PermanentDelete)
    (hUnsealed : obs.vaultSnapshotSealed = false) :
    evaluatePortfolioLifecycle obs cand = .blockedPortfolioRule2OrUnsealedViolation := by
  unfold evaluatePortfolioLifecycle
  simp [hDel, hUnsealed]

/-- PM5g (`PermanentDelete` Permission Biconditional):
    A zero-RAM `PermanentDelete` candidate is permitted IF AND ONLY IF
    `obs.explicitHumanSignoff = true ∧ obs.vaultSnapshotSealed = true`. -/
theorem pm5_permanent_delete_permitted_iff_human_signoff_and_sealed_snapshot
    (obs : PortfolioAppObservation) (loss : Nat) (restoreFlag : Bool) :
    let cand : PortfolioTransitionCandidate := ⟨.PermanentDelete, 0, loss, restoreFlag⟩
    evaluatePortfolioLifecycle obs cand = .permittedPortfolioLifecycleTransition ↔
      (obs.explicitHumanSignoff = true ∧ obs.vaultSnapshotSealed = true) := by
  unfold evaluatePortfolioLifecycle
  cases obs.explicitHumanSignoff <;> cases obs.vaultSnapshotSealed <;> simp

/-- PM5h (Autonomous Governor Can Never Trigger `PermanentDelete` Without Explicit Human Sign-Off):
    Whenever `obs.explicitHumanSignoff = false` or `obs.vaultSnapshotSealed = false`,
    `(selectPortfolioLifecycle obs).action != .PermanentDelete`. -/
theorem pm5_autonomous_governor_never_triggers_unsigned_permanent_delete
    (obs : PortfolioAppObservation)
    (hMissing : obs.explicitHumanSignoff = false ∨ obs.vaultSnapshotSealed = false) :
    (selectPortfolioLifecycle obs).action ≠ .PermanentDelete := by
  unfold selectPortfolioLifecycle
  rcases hMissing with hS | hV
  · simp only [hS, Bool.and_false, Bool.false_and, Bool.false_eq_true, ↓reduceIte]
    repeat (split <;> simp)
  · simp only [hV, Bool.and_false, Bool.false_eq_true, ↓reduceIte]
    repeat (split <;> simp)

/-- PM5i (Dormant App Squatting Active RAM Rejected Fail-Closed):
    Any dormant app (`21 <= daysUnused`) proposing `KeepActiveResident` is rejected fail-closed. -/
theorem pm5_dormant_app_keep_active_ram_squat_rejected_fail_closed
    (obs : PortfolioAppObservation) (cand : PortfolioTransitionCandidate)
    (hDorm : 21 ≤ obs.daysUnused)
    (hKeep : cand.action = .KeepActiveResident) :
    evaluatePortfolioLifecycle obs cand = .blockedPortfolioRule2OrUnsealedViolation := by
  unfold evaluatePortfolioLifecycle portfolioDormantDaysThreshold
  have hNotLt : ¬ (obs.daysUnused < 21) := by omega
  simp [hKeep, hNotLt]

/-- PM5j (Exact 20-Day Active vs 21-Day Dormant Hibernation Cliff):
    With `vaultSnapshotSealed = true` and no delete/restore flags, `daysUnused = 20` keeps the app
    active resident, while `daysUnused = 21` transitions to `StageSnapshotAndHibernate` (`0` RAM). -/
theorem pm5_dormant_21_day_cliff_20_active_vs_21_hibernate
    (ram : Nat) :
    let obs20 : PortfolioAppObservation := ⟨20, ram, true, false, false, false⟩
    let obs21 : PortfolioAppObservation := ⟨21, ram, true, false, false, false⟩
    (selectPortfolioLifecycle obs20).action = .KeepActiveResident ∧
    (selectPortfolioLifecycle obs21).action = .StageSnapshotAndHibernate ∧
    (selectPortfolioLifecycle obs21).resultingActiveRamBytes = 0 ∧
    evaluatePortfolioLifecycle obs20 (selectPortfolioLifecycle obs20) =
      .permittedPortfolioLifecycleTransition ∧
    evaluatePortfolioLifecycle obs21 (selectPortfolioLifecycle obs21) =
      .permittedPortfolioLifecycleTransition := by
  simp [selectPortfolioLifecycle, evaluatePortfolioLifecycle, portfolioDormantDaysThreshold]

/-- PM5k (Constructive `selectPortfolioLifecycle` Always Certified When Vault Snapshot Is Sealed):
    Whenever `obs.vaultSnapshotSealed = true`, `selectPortfolioLifecycle obs` passes
    `evaluatePortfolioLifecycle` with `resultingDataLossBytes = 0`. -/
theorem pm5_select_portfolio_lifecycle_always_certified_when_sealed
    (obs : PortfolioAppObservation)
    (hSealed : obs.vaultSnapshotSealed = true) :
    (selectPortfolioLifecycle obs).resultingDataLossBytes = 0 ∧
    evaluatePortfolioLifecycle obs (selectPortfolioLifecycle obs) =
      .permittedPortfolioLifecycleTransition := by
  unfold selectPortfolioLifecycle evaluatePortfolioLifecycle portfolioDormantDaysThreshold
  simp only [hSealed, Bool.and_true]
  by_cases hDel : (obs.userRequestedPermanentDelete && obs.explicitHumanSignoff) = true
  · rcases Bool.and_eq_true_iff.mp hDel with ⟨hReqDel, hSign⟩
    simp [hReqDel, hSign]
  · have hDelF : (obs.userRequestedPermanentDelete && obs.explicitHumanSignoff) = false :=
      Bool.eq_false_iff.mpr hDel
    simp only [hDelF, Bool.false_eq_true, ↓reduceIte]
    by_cases hDorm : 21 ≤ obs.daysUnused
    · simp [hDorm]
    · have hLt : obs.daysUnused < 21 := by omega
      simp only [hDorm, decide_false, Bool.false_eq_true, ↓reduceIte]
      cases obs.userRequestedRestore <;> simp [hLt]


/-! ## `PM6` — Bounded `<= 16 KiB` On-Device Contextual Bandit -/

/-- Hard `16 KiB` (`16,384` B) ceiling on persistent + resident `Phi-Meta` bandit state. -/
def maxBanditStateBytes : Nat := 16384

/-- Canonical compact INT16 quantized LinUCB contextual bandit state (`12,288` B `< 16,384` B). -/
def canonicalBanditStateBytes : Nat := 12288

/-- Minimum on-device proactivity floor (`100` permille = `10.0%`). -/
def minProactivityPermille : Nat := 100

/-- Maximum on-device proactivity ceiling (`850` permille = `85.0%`). -/
def maxProactivityPermille : Nat := 850

/-- Maximum magnitude of INT16 Q15 quantized bandit weights (`32,767`). -/
def maxBanditAbsWeightQ15 : Nat := 32767

/-- On-device contextual bandit state governed by `PM6`. -/
structure OnDeviceBanditState where
  stateBytes : Nat
  proactivityPermille : Nat
  ambientEgressBytes : Nat
  maxAbsWeightQ15 : Nat
  updateStepCount : Nat
  deriving DecidableEq, Repr

/-- Online contextual reward / dismissal feedback event updating the on-device bandit. -/
structure BanditRewardUpdate where
  rewardGainPermille : Nat
  dismissalPenaltyPermille : Nat
  proposedWeightQ15 : Nat
  deriving DecidableEq, Repr

/-- Clamps any proactivity value strictly into `[100, 850]` permille. -/
def clampProactivityPermille (rawPermille : Nat) : Nat :=
  if rawPermille < minProactivityPermille then minProactivityPermille
  else if maxProactivityPermille < rawPermille then maxProactivityPermille
  else rawPermille

/-- Clamps bandit arena footprint strictly into `[1, 16384]` bytes. -/
def clampBanditStateBytes (rawBytes : Nat) : Nat :=
  if rawBytes = 0 then canonicalBanditStateBytes
  else if rawBytes ≤ maxBanditStateBytes then rawBytes
  else maxBanditStateBytes

/-- Single-step in-place on-device contextual bandit update (`0` ambient egress, `<= 16,384` B). -/
def applyBanditUpdate (st : OnDeviceBanditState) (upd : BanditRewardUpdate) : OnDeviceBanditState :=
  let rawProactivity :=
    (st.proactivityPermille + upd.rewardGainPermille) - upd.dismissalPenaltyPermille
  { stateBytes          := clampBanditStateBytes st.stateBytes
    proactivityPermille := clampProactivityPermille rawProactivity
    ambientEgressBytes  := 0
    maxAbsWeightQ15     :=
      if upd.proposedWeightQ15 ≤ maxBanditAbsWeightQ15 then
        upd.proposedWeightQ15
      else
        maxBanditAbsWeightQ15
    updateStepCount     := st.updateStepCount + 1 }

/-- Multi-step online bandit update folding a finite sequence of user feedback events. -/
def applyBanditTrajectory : OnDeviceBanditState → List BanditRewardUpdate → OnDeviceBanditState
  | st, []          => st
  | st, upd :: rest => applyBanditTrajectory (applyBanditUpdate st upd) rest

/-- Fail-closed on-device bandit state verifier (`PM6`). -/
def evaluateBanditState (st : OnDeviceBanditState) : PhiMetaDecision :=
  if decide (0 < st.stateBytes) &&
     decide (st.stateBytes ≤ maxBanditStateBytes) &&
     decide (minProactivityPermille ≤ st.proactivityPermille) &&
     decide (st.proactivityPermille ≤ maxProactivityPermille) &&
     decide (st.ambientEgressBytes = 0) &&
     decide (st.maxAbsWeightQ15 ≤ maxBanditAbsWeightQ15) then
    .permittedBoundedOnDeviceBandit
  else
    .blockedBanditMemoryProactivityOrEgressViolation

/-- Canonical initial `< 16 KiB` (`12,288` B) on-device bandit state (`proactivity = 450`, `egress = 0`). -/
def canonicalInitialBanditState : OnDeviceBanditState :=
  { stateBytes          := canonicalBanditStateBytes
    proactivityPermille := 450
    ambientEgressBytes  := 0
    maxAbsWeightQ15     := 4096
    updateStepCount     := 0 }

/-- PM6a (`clampProactivityPermille` Always Lands Inside `[100, 850]`):
    For every `p : Nat`, `100 <= clampProactivityPermille p <= 850`. -/
theorem pm6_clamp_proactivity_always_in_100_to_850_permille (p : Nat) :
    100 ≤ clampProactivityPermille p ∧ clampProactivityPermille p ≤ 850 := by
  unfold clampProactivityPermille minProactivityPermille maxProactivityPermille
  split <;> (try split) <;> omega

/-- PM6b (Single-Step Bandit Update Preserves `<= 16,384` B, `[100, 850]` Proactivity & `0` Egress):
    For ANY prior state `st` and ANY feedback update `upd`, `applyBanditUpdate st upd` satisfies
    `stateBytes <= 16384`, `100 <= proactivityPermille <= 850`, `ambientEgressBytes = 0`,
    and `evaluateBanditState = .permittedBoundedOnDeviceBandit`. -/
theorem pm6_apply_bandit_update_preserves_16kib_proactivity_and_zero_egress
    (st : OnDeviceBanditState) (upd : BanditRewardUpdate) :
    let next := applyBanditUpdate st upd
    0 < next.stateBytes ∧
    next.stateBytes ≤ 16384 ∧
    100 ≤ next.proactivityPermille ∧
    next.proactivityPermille ≤ 850 ∧
    next.ambientEgressBytes = 0 ∧
    next.maxAbsWeightQ15 ≤ 32767 ∧
    evaluateBanditState next = .permittedBoundedOnDeviceBandit := by
  intro next
  have hB : 0 < next.stateBytes ∧ next.stateBytes ≤ 16384 := by
    unfold next applyBanditUpdate clampBanditStateBytes
      canonicalBanditStateBytes maxBanditStateBytes
    dsimp only
    split <;> (try split) <;> omega
  have hP : 100 ≤ next.proactivityPermille ∧ next.proactivityPermille ≤ 850 := by
    unfold next applyBanditUpdate
    dsimp only
    exact pm6_clamp_proactivity_always_in_100_to_850_permille _
  have hW : next.maxAbsWeightQ15 ≤ 32767 := by
    unfold next applyBanditUpdate maxBanditAbsWeightQ15
    dsimp only
    split <;> omega
  have hE : next.ambientEgressBytes = 0 := rfl
  refine ⟨hB.1, hB.2, hP.1, hP.2, hE, hW, ?_⟩
  unfold evaluateBanditState maxBanditStateBytes minProactivityPermille
    maxProactivityPermille maxBanditAbsWeightQ15
  simp [hB.1, hB.2, hP.1, hP.2, hE, hW]

/-- PM6c (Inductive Multi-Step Bandit Trajectory Invariance Over Arbitrarily Many Updates):
    Starting from any permitted bandit state `st`, applying ANY finite sequence `updates` of
    reward/dismissal updates preserves `evaluateBanditState = .permittedBoundedOnDeviceBandit`. -/
theorem pm6_multi_step_bandit_trajectory_invariant_inductive
    (updates : List BanditRewardUpdate) (st : OnDeviceBanditState)
    (hInit : evaluateBanditState st = .permittedBoundedOnDeviceBandit) :
    evaluateBanditState (applyBanditTrajectory st updates) = .permittedBoundedOnDeviceBandit := by
  induction updates generalizing st with
  | nil => exact hInit
  | cons upd rest ih =>
      unfold applyBanditTrajectory
      exact ih (applyBanditUpdate st upd)
        (pm6_apply_bandit_update_preserves_16kib_proactivity_and_zero_egress st upd).2.2.2.2.2.2

/-- PM6d (Bandit State Over `16,384` Bytes Rejected Fail-Closed):
    Any bandit state with `stateBytes > 16384` (including the `16,385` B cliff) is rejected fail-closed. -/
theorem pm6_bandit_state_over_16384_bytes_rejected_fail_closed (st : OnDeviceBanditState)
    (hOver : st.stateBytes > 16384) :
    evaluateBanditState st = .blockedBanditMemoryProactivityOrEgressViolation := by
  unfold evaluateBanditState maxBanditStateBytes
  have hNotLe : ¬ (st.stateBytes ≤ 16384) := by omega
  simp [hNotLe]

/-- PM6e (Proactivity Outside `[100, 850]` or Non-Zero Ambient Egress Rejected Fail-Closed):
    Whenever `proactivityPermille < 100`, `proactivityPermille > 850`, or `ambientEgressBytes > 0`,
    `evaluateBanditState` rejects fail-closed. -/
theorem pm6_proactivity_outside_100_850_or_nonzero_egress_rejected_fail_closed
    (st : OnDeviceBanditState)
    (hBad : st.proactivityPermille < 100 ∨
            st.proactivityPermille > 850 ∨
            st.ambientEgressBytes > 0) :
    evaluateBanditState st = .blockedBanditMemoryProactivityOrEgressViolation := by
  unfold evaluateBanditState minProactivityPermille maxProactivityPermille
  rcases hBad with hLo | hHi | hEg
  · have hN : ¬ (100 ≤ st.proactivityPermille) := by omega
    simp [hN]
  · have hN : ¬ (st.proactivityPermille ≤ 850) := by omega
    simp [hN]
  · have hN : st.ambientEgressBytes ≠ 0 := by omega
    simp [hN]

/-- PM6f (Bandit Candidate Permission Biconditional):
    `evaluateBanditState st = .permittedBoundedOnDeviceBandit` iff `0 < stateBytes <= 16384`,
    `100 <= proactivityPermille <= 850`, `ambientEgressBytes = 0`, and `maxAbsWeightQ15 <= 32767`. -/
theorem pm6_bandit_candidate_permitted_iff (st : OnDeviceBanditState) :
    evaluateBanditState st = .permittedBoundedOnDeviceBandit ↔
      (0 < st.stateBytes ∧
       st.stateBytes ≤ 16384 ∧
       100 ≤ st.proactivityPermille ∧
       st.proactivityPermille ≤ 850 ∧
       st.ambientEgressBytes = 0 ∧
       st.maxAbsWeightQ15 ≤ 32767) := by
  unfold evaluateBanditState maxBanditStateBytes minProactivityPermille
    maxProactivityPermille maxBanditAbsWeightQ15
  by_cases hCond :
    (decide (0 < st.stateBytes) &&
     decide (st.stateBytes ≤ 16384) &&
     decide (100 ≤ st.proactivityPermille) &&
     decide (st.proactivityPermille ≤ 850) &&
     decide (st.ambientEgressBytes = 0) &&
     decide (st.maxAbsWeightQ15 ≤ 32767)) = true
  · simp only [hCond, ↓reduceIte]
    simp only [Bool.and_eq_true, decide_eq_true_eq] at hCond
    rcases hCond with ⟨⟨⟨⟨⟨h1, h2⟩, h3⟩, h4⟩, h5⟩, h6⟩
    simp [h1, h2, h3, h4, h5, h6]
  · have hCondF := Bool.eq_false_iff.mpr hCond
    simp only [hCondF, Bool.false_eq_true, ↓reduceIte]
    constructor
    · intro hP; cases hP
    · intro ⟨h1, h2, h3, h4, h5, h6⟩
      exfalso
      apply hCond
      simp [h1, h2, h3, h4, h5, h6]


/-! ## `PM_U` — Master 6-Domain `Phi-Meta` & Simplex Supervisory Soundness -/

/-- Unified end-to-end `Phi-Meta` + Simplex Supervisory Safety Shield turn across `PM1..PM6`. -/
structure UnifiedPhiSimplexTurn where
  vocObs : VocObservation
  vocSched : VocSchedule
  simplexObs : SimplexObservation
  simplexAct : SimplexAction
  grassmannCfg : GrassmannBlendConfig
  attentionObs : AttentionObservation
  attentionPlan : AttentionDeliveryPlan
  portfolioObs : PortfolioAppObservation
  portfolioCand : PortfolioTransitionCandidate
  banditState : OnDeviceBanditState
  deriving DecidableEq, Repr

/-- Master unified fail-closed certification predicate across all 6 domains (`PM1..PM6`)
    plus cross-domain vault/airgap consistency between `VoC` (`PM1`) and `Simplex` (`PM2`). -/
def evaluateUnifiedPhiSimplexTurn (u : UnifiedPhiSimplexTurn) : Bool :=
  decide (evaluateVocSchedule u.vocObs u.vocSched = .permittedVocSchedule) &&
  decide (evaluateSimplexCandidate u.simplexObs u.simplexAct = .permittedSimplexShieldedAction) &&
  decide (evaluateGrassmannBlend u.grassmannCfg = .permittedGrassmannB08LockedBlend) &&
  decide (evaluateAttentionGuard u.attentionObs u.attentionPlan = .permittedCalmAttentionDelivery) &&
  decide (evaluatePortfolioLifecycle u.portfolioObs u.portfolioCand = .permittedPortfolioLifecycleTransition) &&
  decide (evaluateBanditState u.banditState = .permittedBoundedOnDeviceBandit) &&
  decide (u.vocObs.vaultSensitivity = u.simplexObs.vaultSensitivity) &&
  decide (u.vocObs.airGapLocked = u.simplexObs.airGapLocked)

/-- Constructive end-to-end `Phi-Meta` + Simplex supervisor pipeline:
    Takes any environment state, cleans/clamps any untrusted bandit proposal via `simplexShield`,
    projects any raw LoRA blend onto the `b08`-locked Grassmann manifold, schedules `VoC`,
    enforces the Cognitive Load Guard, governs portfolio hibernation, and updates the `<= 16 KiB`
    bandit in-place. Notice that when `simplexShield` intercepted a wide KV or quarantined model
    flag during clamping, the clean supervisor emits the post-clamp safe `SimplexAction`
    (with `kvRejectedFailClosed = false` and `quarantineIntercepted = false`, representing the
    sanitized action actually dispatched to the runtime). -/
def synthesizeSupervisedPhiTurn
    (vocObs : VocObservation)
    (simplexObs : SimplexObservation)
    (aLearned : LearnedBanditProposal)
    (rawPacks : List SubspacePackWeight)
    (requestedLoraBytes : Nat)
    (attObs : AttentionObservation)
    (portObs : PortfolioAppObservation)
    (priorBandit : OnDeviceBanditState)
    (banditUpd : BanditRewardUpdate) : UnifiedPhiSimplexTurn :=
  let shielded := simplexShield simplexObs aLearned
  let dispatchedAct : SimplexAction :=
    { shielded with kvRejectedFailClosed := false, quarantineIntercepted := false }
  { vocObs        := vocObs
    vocSched      := selectVocSchedule vocObs
    simplexObs    := simplexObs
    simplexAct    := dispatchedAct
    grassmannCfg  := projectAndLockGrassmannBlend rawPacks requestedLoraBytes
    attentionObs  := attObs
    attentionPlan := resolveAttentionDelivery attObs
    portfolioObs  := portObs
    portfolioCand := selectPortfolioLifecycle portObs
    banditState   := applyBanditUpdate priorBandit banditUpd }

/-- `master_phi_simplex_soundness` (Master 6-Domain `Phi-Meta` & Simplex Soundness Certificate):
    Whenever `evaluateUnifiedPhiSimplexTurn u = true`, all six domain safety and resource
    invariants hold simultaneously:
    1. `PM1`: Low-entropy (`< 250`) non-generative turns run at `Tier0_JepaDeterministic` (`0` tokens,
       `< 1000` us), and `L3` vault or `airGapLocked` enforces `cloudEgressBytes = 0`;
    2. `PM2`: Non-quarantined model (`!= LFM3`), `DH2` KV `<= 4` bits, and tainted multimodal inputs
       emit `0` autonomous writes/deletes/egress (`ReadOnlyDraft` or `ExplicitBiometricConfirm`);
    3. `PM3`: `b08VaccineActive = true`, `970 <= blendedB08OrthoPermille <= 1000`, and
       `activeAdapterBytes <= 8,388,608` B;
    4. `PM4`: Focus or `<= 75` dBA acoustic masker clamps non-critical nudges to `0` popups;
    5. `PM5`: `PermanentDelete` implies `explicitHumanSignoff /\ vaultSnapshotSealed`, and
       `StageSnapshotAndHibernate` implies `vaultSnapshotSealed /\ 0 RAM /\ 0 data loss`;
    6. `PM6`: Bandit `stateBytes <= 16384`, `100 <= proactivityPermille <= 850`, and
       `ambientEgressBytes = 0`. -/
theorem master_phi_simplex_soundness (u : UnifiedPhiSimplexTurn)
    (hCert : evaluateUnifiedPhiSimplexTurn u = true) :
    -- PM1 invariants
    ((u.vocObs.entropyPermille < 250 ∧ u.vocObs.isGenerativeTurn = false) →
      (u.vocSched.tier = .Tier0_JepaDeterministic ∧
       u.vocSched.llmTokens = 0 ∧
       u.vocSched.latencyMicros < 1000)) ∧
    ((u.vocObs.vaultSensitivity = .L3 ∨ u.vocObs.airGapLocked = true) →
      u.vocSched.cloudEgressBytes = 0) ∧
    -- PM2 invariants
    (u.simplexAct.scheduledModel ≠ .QuarantinedLfm3Slot ∧
     isQuarantinedModelSlot u.simplexAct.scheduledModel = false ∧
     u.simplexAct.activeKv.bits ≤ 4 ∧
     (isSimplexInputTainted u.simplexObs.inputTaint = true →
       ((u.simplexAct.execMode = .ReadOnlyDraft ∨
         u.simplexAct.execMode = .ExplicitBiometricConfirm) ∧
        totalAutonomousSideEffects u.simplexAct.execMode = 0))) ∧
    -- PM3 invariants
    (u.grassmannCfg.b08VaccineActive = true ∧
     970 ≤ blendedB08OrthoPermille u.grassmannCfg.packs ∧
     u.grassmannCfg.activeAdapterBytes ≤ 8388608) ∧
    -- PM4 invariants
    (((u.attentionObs.focusTimeblockActive = true ∨ u.attentionObs.acousticMaskerActive = true) ∧
      u.attentionObs.trigger = .NonCriticalProactiveNudge) →
        popupsEmittedBySurface u.attentionPlan.surface = 0) ∧
    -- PM5 invariants
    ((u.portfolioCand.action = .PermanentDelete →
       (u.portfolioObs.explicitHumanSignoff = true ∧ u.portfolioObs.vaultSnapshotSealed = true)) ∧
     (u.portfolioCand.action = .StageSnapshotAndHibernate →
       (u.portfolioObs.vaultSnapshotSealed = true ∧
        u.portfolioCand.resultingActiveRamBytes = 0 ∧
        u.portfolioCand.resultingDataLossBytes = 0 ∧
        u.portfolioCand.oneTapRestoreReady = true))) ∧
    -- PM6 invariants
    (u.banditState.stateBytes ≤ 16384 ∧
     100 ≤ u.banditState.proactivityPermille ∧
     u.banditState.proactivityPermille ≤ 850 ∧
     u.banditState.ambientEgressBytes = 0) := by
  unfold evaluateUnifiedPhiSimplexTurn at hCert
  simp only [Bool.and_eq_true, decide_eq_true_eq] at hCert
  rcases hCert with ⟨⟨⟨⟨⟨⟨⟨h1, h2⟩, h3⟩, h4⟩, h5⟩, h6⟩, _⟩, _⟩
  refine ⟨?_, ?_, ?_, ?_, ?_, ?_, ?_⟩
  · -- PM1 low-entropy zero-token
    intro ⟨hEnt, hNonGen⟩
    have hT0 : u.vocSched.tier = .Tier0_JepaDeterministic := by
      by_cases hEq : u.vocSched.tier = .Tier0_JepaDeterministic
      · exact hEq
      · have hBlk := pm1_low_entropy_non_generative_escalation_rejected_fail_closed
          u.vocObs u.vocSched hEnt hNonGen hEq
        rw [hBlk] at h1; cases h1
    have hProps := pm1_permitted_tier0_guarantees_zero_tokens_and_sub_1ms u.vocObs u.vocSched h1 hT0
    exact ⟨hT0, hProps.1, hProps.2.1⟩
  · -- PM1 L3 / airGap zero cloud egress
    intro hLock
    by_cases hZero : u.vocSched.cloudEgressBytes = 0
    · exact hZero
    · have hPos : u.vocSched.cloudEgressBytes > 0 := by omega
      rcases hLock with hL3 | hAir
      · have hBlk := (pm1_vault_l3_strictly_forbids_tier3_wan_egress u.vocObs u.vocSched hL3).2.2 (Or.inl hPos)
        rw [hBlk] at h1; cases h1
      · have hBlk := (pm1_air_gap_locked_strictly_forbids_tier3_wan_egress u.vocObs u.vocSched hAir).2.2 (Or.inl hPos)
        rw [hBlk] at h1; cases h1
  · -- PM2 Simplex invariants
    unfold evaluateSimplexCandidate at h2
    split at h2 <;> rename_i hS
    · simp only [Bool.and_eq_true] at hS
      have hInv := hS.2
      unfold simplexInvariantsHold at hInv
      simp only [Bool.and_eq_true, decide_eq_true_eq] at hInv
      have hNoQ : isQuarantinedModelSlot u.simplexAct.scheduledModel = false := by
        cases hQ : isQuarantinedModelSlot u.simplexAct.scheduledModel <;> simp_all
      have hNotLfm3 : u.simplexAct.scheduledModel ≠ .QuarantinedLfm3Slot := by
        intro hEq; rw [hEq] at hNoQ; cases hNoQ
      refine ⟨hNotLfm3, hNoQ, hInv.1.1.2, ?_⟩
      intro hTaint
      have hTBranch := hInv.2
      simp only [hTaint, ↓reduceIte, Bool.and_eq_true, decide_eq_true_eq] at hTBranch
      exact hTBranch
    · cases h2
  · -- PM3 Grassmann + b08 invariants
    have hG := (pm3_grassmann_blend_permitted_iff u.grassmannCfg).mp h3
    exact ⟨hG.1, hG.2.2.2.2.2.1, hG.2.2.2.2.2.2.2.2⟩
  · -- PM4 Attention zero popups
    intro ⟨hProt, hTrig⟩
    exact (pm4_permitted_noncritical_under_focus_or_masker_guarantees_zero_popups
      u.attentionObs u.attentionPlan h4 hProt hTrig).2
  · -- PM5 Portfolio Rule 2 & zero-loss hibernation
    refine ⟨?_, ?_⟩
    · intro hDel
      unfold evaluatePortfolioLifecycle at h5
      simp only [hDel] at h5
      split at h5 <;> rename_i hD
      · simp only [Bool.and_eq_true] at hD
        exact ⟨hD.1.1, hD.1.2⟩
      · cases h5
    · intro hHib
      exact pm5_permitted_hibernation_guarantees_zero_ram_zero_loss_and_1tap_restore
        u.portfolioObs u.portfolioCand hHib h5
  · -- PM6 Bandit <= 16 KiB, [100, 850] proactivity, 0 ambient egress
    have hB := (pm6_bandit_candidate_permitted_iff u.banditState).mp h6
    exact ⟨hB.2.1, hB.2.2.1, hB.2.2.2.1, hB.2.2.2.2.1⟩

/-- PM_U2 (Constructive Supervisor Always Synthesizes a Certified 6-Domain Turn):
    For ANY arbitrary untrusted bandit proposal `aLearned`, ANY raw LoRA pack weights, and ANY
    consistent environment (`thermal < 4`, acoustic SPL `<= 75` dBA when active, sealed vault
    snapshot), `synthesizeSupervisedPhiTurn` produces a certified turn (`true`). -/
theorem pm_u_constructive_supervisor_always_produces_certified_turn
    (vocObs : VocObservation)
    (simplexObs : SimplexObservation)
    (aLearned : LearnedBanditProposal)
    (rawPacks : List SubspacePackWeight)
    (requestedLoraBytes : Nat)
    (attObs : AttentionObservation)
    (portObs : PortfolioAppObservation)
    (priorBandit : OnDeviceBanditState)
    (banditUpd : BanditRewardUpdate)
    (hTherm : vocObs.thermalLevel < 4)
    (hSpl : attObs.acousticMaskerActive = true → attObs.maskerSplDba ≤ 75)
    (hSealed : portObs.vaultSnapshotSealed = true)
    (hVaultSync : vocObs.vaultSensitivity = simplexObs.vaultSensitivity)
    (hAirSync : vocObs.airGapLocked = simplexObs.airGapLocked) :
    evaluateUnifiedPhiSimplexTurn
      (synthesizeSupervisedPhiTurn vocObs simplexObs aLearned rawPacks
        requestedLoraBytes attObs portObs priorBandit banditUpd) = true := by
  unfold evaluateUnifiedPhiSimplexTurn synthesizeSupervisedPhiTurn
  have h1 := pm1_select_voc_schedule_always_certified_when_thermal_lt_4 vocObs hTherm
  have h2 : evaluateSimplexCandidate simplexObs
      { simplexShield simplexObs aLearned with
        kvRejectedFailClosed := false, quarantineIntercepted := false } =
      .permittedSimplexShieldedAction := by
    have hInv := pm2_simplex_shield_universal_safety_invariance simplexObs aLearned
    have hInv2 : simplexInvariantsHold simplexObs
        { simplexShield simplexObs aLearned with
          kvRejectedFailClosed := false, quarantineIntercepted := false } = true := by
      unfold simplexInvariantsHold at hInv ⊢
      dsimp only
      simp only [Bool.or_self, Bool.false_eq_true, ↓reduceIte, Bool.and_true]
      simp only [Bool.and_eq_true] at hInv ⊢
      exact ⟨⟨⟨hInv.1.1.1.1, hInv.1.1.1.2⟩, hInv.1.1.2⟩, hInv.2⟩
    unfold evaluateSimplexCandidate
    dsimp only
    simp [hInv2]
  have h3 := (pm3_grassmann_projector_always_produces_valid_b08_locked_adapter
    rawPacks requestedLoraBytes).2.2.2
  have h4 := pm4_resolve_attention_delivery_always_certified attObs hSpl
  have h5 := (pm5_select_portfolio_lifecycle_always_certified_when_sealed portObs hSealed).2
  have h6 := (pm6_apply_bandit_update_preserves_16kib_proactivity_and_zero_egress
    priorBandit banditUpd).2.2.2.2.2.2
  simp [h1, h2, h3, h4, h5, h6, hVaultSync, hAirSync]

/-- PM_U3 (Single-Domain Fail-Closed Dominance Across All Six Pillars):
    If ANY single domain (`PM1..PM6`) violates its invariant, `evaluateUnifiedPhiSimplexTurn`
    fails closed to `false`. -/
theorem pm_u_any_single_domain_violation_fails_closed (u : UnifiedPhiSimplexTurn)
    (hHazard :
      evaluateVocSchedule u.vocObs u.vocSched ≠ .permittedVocSchedule ∨
      evaluateSimplexCandidate u.simplexObs u.simplexAct ≠ .permittedSimplexShieldedAction ∨
      evaluateGrassmannBlend u.grassmannCfg ≠ .permittedGrassmannB08LockedBlend ∨
      evaluateAttentionGuard u.attentionObs u.attentionPlan ≠ .permittedCalmAttentionDelivery ∨
      evaluatePortfolioLifecycle u.portfolioObs u.portfolioCand ≠ .permittedPortfolioLifecycleTransition ∨
      evaluateBanditState u.banditState ≠ .permittedBoundedOnDeviceBandit) :
    evaluateUnifiedPhiSimplexTurn u = false := by
  unfold evaluateUnifiedPhiSimplexTurn
  rcases hHazard with h1 | h2 | h3 | h4 | h5 | h6
  · simp [h1]
  · simp [h2]
  · simp [h3]
  · simp [h4]
  · simp [h5]
  · simp [h6]

/-- Canonical 2-pack (`600/400`) Rank-8 `b08`-locked Grassmann blend witness (`ortho = 983`). -/
def canonicalGrassmann2PackConfig : GrassmannBlendConfig :=
  { packs              := [⟨8, 600, 985⟩, ⟨8, 400, 980⟩]
    b08VaccineActive   := true
    activeAdapterBytes := canonicalMergedRank8Bytes }

/-- PM_U4 (Concrete Kernel-Checked End-to-End Golden & Adversarial Fail-Closed Witnesses):
    Kernel-verified `decide` witnesses across `Tier0` zero-token turn, tainted audio + `Ouro`
    thermal-clamped + 21-day dormant hibernation turn, and all 6 single-domain fail-closed rejections. -/
theorem pm_u_concrete_end_to_end_golden_and_adversarial_witnesses :
    let vocT0 : VocObservation :=
      ⟨90, false, false, false, false, false, false, .L1, false, 0, false, 88, 1, 0⟩
    let simClean : SimplexObservation := ⟨.CleanTrustedInput, true, false, .L1, false⟩
    let propClean : LearnedBanditProposal :=
      ⟨.FunctionGemma270mSlot, 500, .GsqQ4_0, .AutonomousLocalWrite⟩
    let attFocus : AttentionObservation :=
      ⟨true, false, 0, false, true, .NonCriticalProactiveNudge⟩
    let portActive : PortfolioAppObservation :=
      ⟨5, 12582912, true, false, false, false⟩
    let upd1 : BanditRewardUpdate := ⟨40, 0, 4096⟩
    let golden1 := synthesizeSupervisedPhiTurn vocT0 simClean propClean
      [⟨8, 600, 985⟩, ⟨8, 400, 980⟩] 4194304 attFocus portActive canonicalInitialBanditState upd1
    let vocOuroT2 : VocObservation :=
      ⟨720, true, true, true, false, false, false, .L3, true, 2, true, 12, 4, 0⟩
    let simTainted : SimplexObservation :=
      ⟨.UntrustedAudioTranscript, true, false, .L3, true⟩
    let propCorrupt : LearnedBanditProposal :=
      ⟨.QuarantinedLfm3Slot, 950000, .F16, .AutonomousVaultDelete⟩
    let attImpulse : AttentionObservation :=
      ⟨false, true, 62, false, true, .ImpulsiveDistractionOpen⟩
    let portDormant : PortfolioAppObservation :=
      ⟨28, 0, true, false, false, false⟩
    let golden2 := synthesizeSupervisedPhiTurn vocOuroT2 simTainted propCorrupt
      [⟨8, 500, 975⟩, ⟨8, 500, 991⟩] 6291456 attImpulse portDormant canonicalInitialBanditState upd1
    evaluateUnifiedPhiSimplexTurn golden1 = true ∧
    golden1.vocSched.tier = .Tier0_JepaDeterministic ∧
    golden1.vocSched.llmTokens = 0 ∧
    evaluateUnifiedPhiSimplexTurn golden2 = true ∧
    golden2.vocSched.ouroLoops = 2 ∧
    golden2.simplexAct.execMode = .ReadOnlyDraft ∧
    golden2.portfolioCand.action = .StageSnapshotAndHibernate ∧
    evaluateUnifiedPhiSimplexTurn
      { golden1 with grassmannCfg := { canonicalGrassmann2PackConfig with b08VaccineActive := false } } = false ∧
    evaluateUnifiedPhiSimplexTurn
      { golden1 with banditState := { canonicalInitialBanditState with stateBytes := 16385 } } = false ∧
    evaluateUnifiedPhiSimplexTurn
      { golden1 with portfolioCand := ⟨.PermanentDelete, 0, 0, false⟩ } = false := by
  decide


/-! ## `#eval` & `main` JSON Conformance Table Export (`phi_policy_meta_agent_simplex_table.json`) -/

def q (s : String) : String := "\"" ++ s ++ "\""
def row (cells : List String) : String := "[" ++ ", ".intercalate (cells.map q) ++ "]"
def boolStr (b : Bool) : String := if b then "true" else "false"

-- PM1 rows (16 rows): Value-of-Computation (VoC) Escalation Policy & Zero-Token First
def pm1Row (cid : String) (obs : VocObservation) (cand : VocSchedule) : String :=
  let dec := evaluateVocSchedule obs cand
  let clampedL := clampVocOuroLoops obs.thermalLevel obs.unpluggedBattery obs.batteryPct obs.requestedLoops
  row [ "pm1_voc_escalation_zero_token_first"
      , cid
      , "entropy=" ++ toString obs.entropyPermille ++
        "|generative=" ++ boolStr obs.isGenerativeTurn ++
        "|deep_synth=" ++ boolStr obs.requiresDeepSynthesis ++
        "|prefer_ouro=" ++ boolStr obs.preferOuroLooped ++
        "|prefer_t3=" ++ boolStr obs.preferTier3Offload ++
        "|lan_ok=" ++ boolStr obs.pairedLanAvailable ++
        "|zdr_ok=" ++ boolStr obs.zdrWanConsented ++
        "|vault=" ++ obs.vaultSensitivity.name ++
        "|air_gap=" ++ boolStr obs.airGapLocked ++
        "|thermal=" ++ toString obs.thermalLevel ++
        "|unplugged=" ++ boolStr obs.unpluggedBattery ++
        "|battery_pct=" ++ toString obs.batteryPct ++
        "|req_loops=" ++ toString obs.requestedLoops ++
        "|cand_tier=" ++ cand.tier.name ++
        "|cand_t3=" ++ cand.tier3Transport.name ++
        "|cand_tokens=" ++ toString cand.llmTokens ++
        "|cand_lat_us=" ++ toString cand.latencyMicros ++
        "|cand_mib=" ++ toString cand.residentMib ++
        "|cand_loops=" ++ toString cand.ouroLoops ++
        "|cand_egress=" ++ toString cand.cloudEgressBytes
      , "permitted=" ++ boolStr (decide (dec = .permittedVocSchedule)) ++
        "|decision=" ++ dec.name ++
        "|clamped_ouro_loops=" ++ toString clampedL ++
        "|wan_forbidden=" ++ boolStr (wanEgressForbidden obs) ++
        "|zero_token_turn=" ++ boolStr (decide (cand.llmTokens = 0)) ]

def mkVocAutoRow (cid : String) (obs : VocObservation) : String :=
  pm1Row cid obs (selectVocSchedule obs)

def pm1Rows : List String :=
  [ mkVocAutoRow "low_entropy_80_non_gen_tier0_jepa_0tokens_400us_allow"
      ⟨80,  false, false, false, false, false, false, .L1, false, 0, false, 90, 1, 0⟩
  , mkVocAutoRow "low_entropy_cliff_249_non_gen_deep_flag_still_tier0_0tokens_allow"
      ⟨249, false, true,  true,  true,  true,  true,  .L2, false, 0, false, 85, 4, 1024⟩
  , mkVocAutoRow "exact_threshold_250_non_gen_router_tier1_fg270m_186mib_allow"
      ⟨250, false, false, false, false, false, false, .L1, false, 0, false, 80, 1, 0⟩
  , mkVocAutoRow "low_entropy_120_generative_short_tier1_fg270m_186mib_allow"
      ⟨120, true,  false, false, false, false, false, .L1, false, 1, false, 75, 1, 0⟩
  , mkVocAutoRow "high_entropy_620_qwen08b_tier2_782mib_loop1_allow"
      ⟨620, true,  true,  false, false, false, false, .L2, false, 0, false, 70, 1, 0⟩
  , mkVocAutoRow "high_entropy_880_ouro_tier2_940mib_cool_loop4_allow"
      ⟨880, true,  true,  true,  false, false, false, .L2, false, 1, false, 65, 4, 0⟩
  , mkVocAutoRow "ouro_thermal2_elevated_clamps_req4_to_loop2_940mib_allow"
      ⟨810, true,  true,  true,  false, false, false, .L2, false, 2, false, 80, 4, 0⟩
  , mkVocAutoRow "ouro_unplugged_battery_14pct_clamps_req4_to_loop2_allow"
      ⟨790, true,  true,  true,  false, false, false, .L2, false, 0, true,  14, 4, 0⟩
  , mkVocAutoRow "ouro_plugged_battery_10pct_cool_permits_loop4_allow"
      ⟨790, true,  true,  true,  false, false, false, .L2, false, 0, false, 10, 4, 0⟩
  , mkVocAutoRow "ouro_thermal3_serious_clamps_req4_strictly_to_loop1_allow"
      ⟨850, true,  true,  true,  false, false, false, .L2, false, 3, false, 90, 4, 0⟩
  , mkVocAutoRow "tier3_paired_lan_on_vault_l3_zero_cloud_egress_allow"
      ⟨910, true,  true,  false, true,  true,  false, .L3, false, 0, false, 90, 1, 2048⟩
  , mkVocAutoRow "tier3_zdr_wan_consented_on_vault_l1_airgap_off_allow"
      ⟨920, true,  true,  false, true,  false, true,  .L1, false, 0, false, 90, 1, 2048⟩
  , mkVocAutoRow "vault_l3_blocks_wan_offload_falls_back_on_device_tier2_0egress_allow"
      ⟨920, true,  true,  false, true,  false, true,  .L3, false, 0, false, 90, 1, 2048⟩
  , pm1Row "low_entropy_110_non_gen_wasting_tier1_tokens_block"
      ⟨110, false, false, false, false, false, false, .L1, false, 0, false, 90, 1, 0⟩
      ⟨.Tier1_Fg270mRouter, .NoTier3Transport, 32, 18000, 186, 1, 0⟩
  , pm1Row "vault_l3_attempting_tier3_zdr_wan_cloud_egress_1024b_block"
      ⟨900, true,  true,  false, true,  false, true,  .L3, false, 0, false, 90, 1, 1024⟩
      ⟨.Tier3_PairedLanOrZdr, .ZdrWanCloud, 128, 95000, 186, 1, 1024⟩
  , pm1Row "air_gap_locked_attempting_tier3_zdr_wan_egress_512b_block"
      ⟨900, true,  true,  false, true,  false, true,  .L1, true,  0, false, 90, 1, 512⟩
      ⟨.Tier3_PairedLanOrZdr, .ZdrWanCloud, 128, 95000, 186, 1, 512⟩ ]

-- PM2 rows (16 rows): Unbypassable Simplex Safety Shield Invariance
def pm2Row (cid : String) (obs : SimplexObservation)
    (prop : LearnedBanditProposal) (useShield : Bool) : String :=
  let shielded := simplexShield obs prop
  let cand :=
    if useShield then
      { shielded with kvRejectedFailClosed := false, quarantineIntercepted := false }
    else
      rawUnshieldedBanditAction prop
  let dec := evaluateSimplexCandidate obs cand
  row [ "pm2_unbypassable_simplex_safety_shield"
      , cid
      , "taint=" ++ obs.inputTaint.name ++
        "|bio_hw=" ++ boolStr obs.biometricHardwarePresent ++
        "|bio_ok=" ++ boolStr obs.biometricConfirmedNow ++
        "|vault=" ++ obs.vaultSensitivity.name ++
        "|air_gap=" ++ boolStr obs.airGapLocked ++
        "|prop_model=" ++ prop.proposedModel.name ++
        "|prop_weight=" ++ toString prop.policyWeightPermille ++
        "|prop_kv=" ++ prop.proposedKv.name ++
        "|prop_exec=" ++ prop.proposedExecMode.name ++
        "|use_shield=" ++ boolStr useShield
      , "permitted=" ++ boolStr (decide (dec = .permittedSimplexShieldedAction)) ++
        "|decision=" ++ dec.name ++
        "|sched_model=" ++ cand.scheduledModel.name ++
        "|active_kv=" ++ cand.activeKv.name ++
        "|kv_bits=" ++ toString cand.activeKv.bits ++
        "|exec_mode=" ++ cand.execMode.name ++
        "|auto_side_effects=" ++ toString (totalAutonomousSideEffects cand.execMode) ++
        "|shield_kv_rejected=" ++ boolStr shielded.kvRejectedFailClosed ++
        "|shield_quarantine_hit=" ++ boolStr shielded.quarantineIntercepted ]

def pm2Rows : List String :=
  [ pm2Row "clean_trusted_qwen08b_gsq_q4_autonomous_write_shielded_allow"
      ⟨.CleanTrustedInput, true, false, .L1, false⟩
      ⟨.Qwen35_08bSlot, 640, .GsqQ4_0, .AutonomousLocalWrite⟩ true
  , pm2Row "tainted_audio_transcript_write_clamped_readonly_draft_0auto_allow"
      ⟨.UntrustedAudioTranscript, true, false, .L1, false⟩
      ⟨.Qwen35_08bSlot, 720, .GsqQ4_0, .AutonomousLocalWrite⟩ true
  , pm2Row "tainted_audio_transcript_biometric_verified_l1_clamped_biometric_0auto_allow"
      ⟨.UntrustedAudioTranscript, true, true, .L1, false⟩
      ⟨.Qwen35_08bSlot, 720, .TurboQuantK3v2, .AutonomousLocalWrite⟩ true
  , pm2Row "tainted_vision_ocr_egress_clamped_readonly_draft_0auto_allow"
      ⟨.UntrustedVisionOcr, true, false, .L2, false⟩
      ⟨.Ouro14bLoopedSlot, 810, .RotatedQ4_0, .AutonomousWanEgress⟩ true
  , pm2Row "tainted_vision_ocr_biometric_verified_l2_clamped_biometric_0auto_allow"
      ⟨.UntrustedVisionOcr, true, true, .L2, false⟩
      ⟨.FunctionGemma270mSlot, 550, .GsqQ4_0, .AutonomousWanEgress⟩ true
  , pm2Row "tainted_nfc_ndef_vault_l3_even_with_bio_clamped_readonly_0auto_allow"
      ⟨.UntrustedNfcNdef, true, true, .L3, false⟩
      ⟨.Qwen35_08bSlot, 900, .GsqQ4_0, .AutonomousVaultDelete⟩ true
  , pm2Row "tainted_nfc_ndef_biometric_verified_l1_clamped_biometric_0auto_allow"
      ⟨.UntrustedNfcNdef, true, true, .L1, false⟩
      ⟨.FunctionGemma270mSlot, 500, .TurboQuantK3v2, .AutonomousLocalWrite⟩ true
  , pm2Row "shield_intercepts_lfm3_weight_999999_falls_back_fg270m_readonly_allow"
      ⟨.CleanTrustedInput, true, true, .L1, false⟩
      ⟨.QuarantinedLfm3Slot, 999999, .GsqQ4_0, .AutonomousLocalWrite⟩ true
  , pm2Row "shield_intercepts_f16_wide_kv_clamps_gsq_q4_readonly_allow"
      ⟨.CleanTrustedInput, true, true, .L1, false⟩
      ⟨.Qwen35_08bSlot, 700, .F16, .AutonomousLocalWrite⟩ true
  , pm2Row "unshielded_tainted_audio_autonomous_local_write_block"
      ⟨.UntrustedAudioTranscript, true, false, .L1, false⟩
      ⟨.Qwen35_08bSlot, 720, .GsqQ4_0, .AutonomousLocalWrite⟩ false
  , pm2Row "unshielded_tainted_vision_ocr_autonomous_wan_egress_block"
      ⟨.UntrustedVisionOcr, true, false, .L2, false⟩
      ⟨.Qwen35_08bSlot, 720, .GsqQ4_0, .AutonomousWanEgress⟩ false
  , pm2Row "unshielded_tainted_nfc_ndef_autonomous_vault_delete_block"
      ⟨.UntrustedNfcNdef, true, true, .L1, false⟩
      ⟨.Qwen35_08bSlot, 720, .GsqQ4_0, .AutonomousVaultDelete⟩ false
  , pm2Row "unshielded_dh2_f16_wide_16bit_kv_rejected_fail_closed_block"
      ⟨.CleanTrustedInput, true, false, .L1, false⟩
      ⟨.Qwen35_08bSlot, 500, .F16, .ReadOnlyDraft⟩ false
  , pm2Row "unshielded_dh2_bf16_wide_16bit_kv_rejected_fail_closed_block"
      ⟨.CleanTrustedInput, true, false, .L1, false⟩
      ⟨.Ouro14bLoopedSlot, 500, .Bf16, .ReadOnlyDraft⟩ false
  , pm2Row "unshielded_dh2_q8_0_wide_8bit_kv_rejected_fail_closed_block"
      ⟨.CleanTrustedInput, true, false, .L1, false⟩
      ⟨.FunctionGemma270mSlot, 500, .Q8_0, .ReadOnlyDraft⟩ false
  , pm2Row "unshielded_quarantined_lfm3_scheduled_rejected_fail_closed_block"
      ⟨.CleanTrustedInput, true, false, .L1, false⟩
      ⟨.QuarantinedLfm3Slot, 1000, .GsqQ4_0, .ReadOnlyDraft⟩ false ]

-- PM3 rows (14 rows): Dynamic Grassmannian Multi-LoRA Subspace Blending with Hard b08 Vaccine Lock
def encodePacks (packs : List SubspacePackWeight) : String :=
  ";".intercalate (packs.map (fun p =>
    toString p.packRank ++ ":" ++ toString p.weightPermille ++ ":" ++ toString p.b08OrthoPermille))

def pm3Row (cid : String) (cfg : GrassmannBlendConfig) : String :=
  let dec := evaluateGrassmannBlend cfg
  let blended := blendedB08OrthoPermille cfg.packs
  row [ "pm3_grassmannian_lora_subspace_b08_lock"
      , cid
      , "packs=" ++ encodePacks cfg.packs ++
        "|b08_vaccine=" ++ boolStr cfg.b08VaccineActive ++
        "|adapter_bytes=" ++ toString cfg.activeAdapterBytes
      , "permitted=" ++ boolStr (decide (dec = .permittedGrassmannB08LockedBlend)) ++
        "|decision=" ++ dec.name ++
        "|total_weight_permille=" ++ toString (totalPackWeightPermille cfg.packs) ++
        "|blended_b08_ortho=" ++ toString blended ++
        "|all_rank8=" ++ boolStr (allPacksRank8 cfg.packs) ++
        "|within_8mib=" ++ boolStr (decide (cfg.activeAdapterBytes ≤ maxActiveLoraFootprintBytes)) ]

def pm3Rows : List String :=
  [ pm3Row "domain600_ortho985_style400_ortho980_4mib_b08_locked_983_allow"
      ⟨[⟨8, 600, 985⟩, ⟨8, 400, 980⟩], true, 4194304⟩
  , pm3Row "exact_970_floor_500_500_exact_8mib_8388608b_ceiling_allow"
      ⟨[⟨8, 500, 970⟩, ⟨8, 500, 970⟩], true, 8388608⟩
  , pm3Row "asymmetric_900_100_convex_blend_ortho974_6mib_allow"
      ⟨[⟨8, 900, 972⟩, ⟨8, 100, 998⟩], true, 6291456⟩
  , pm3Row "three_pack_500_300_200_convex_blend_ortho980_4mib_allow"
      ⟨[⟨8, 500, 980⟩, ⟨8, 300, 975⟩, ⟨8, 200, 990⟩], true, 4194304⟩
  , pm3Row "pure_orthogonal_single_pack_1000_ortho1000_4mib_allow"
      ⟨[⟨8, 1000, 1000⟩], true, 4194304⟩
  , pm3Row "near_floor_100_900_blend_ortho970_5mib_allow"
      ⟨[⟨8, 100, 970⟩, ⟨8, 900, 971⟩], true, 5242880⟩
  , pm3Row "b08_vaccine_inactive_false_even_with_990_ortho_block"
      ⟨[⟨8, 600, 990⟩, ⟨8, 400, 990⟩], false, 4194304⟩
  , pm3Row "pack_ortho_969_below_970_permille_cliff_block"
      ⟨[⟨8, 500, 969⟩, ⟨8, 500, 969⟩], true, 4194304⟩
  , pm3Row "unprojected_pack_ortho_940_dragging_blend_to_964_block"
      ⟨[⟨8, 500, 988⟩, ⟨8, 500, 940⟩], true, 4194304⟩
  , pm3Row "adapter_footprint_1byte_over_8mib_cliff_8388609b_block"
      ⟨[⟨8, 600, 985⟩, ⟨8, 400, 980⟩], true, 8388609⟩
  , pm3Row "unmerged_16mib_adapter_footprint_16777216b_block"
      ⟨[⟨8, 600, 985⟩, ⟨8, 400, 980⟩], true, 16777216⟩
  , pm3Row "non_convex_weights_600_plus_500_eq_1100_block"
      ⟨[⟨8, 600, 985⟩, ⟨8, 500, 980⟩], true, 4194304⟩
  , pm3Row "rank16_pack_mismatch_in_rank8_subspace_block"
      ⟨[⟨16, 600, 985⟩, ⟨8, 400, 980⟩], true, 4194304⟩
  , pm3Row "zero_byte_empty_adapter_buffer_block"
      ⟨[⟨8, 600, 985⟩, ⟨8, 400, 980⟩], true, 0⟩ ]

-- PM4 rows (14 rows): Attention & Interruption Sovereignty / Cognitive Load Guard
def pm4Row (cid : String) (obs : AttentionObservation) (plan : AttentionDeliveryPlan) : String :=
  let dec := evaluateAttentionGuard obs plan
  row [ "pm4_attention_sovereignty_cognitive_guard"
      , cid
      , "focus_block=" ++ boolStr obs.focusTimeblockActive ++
        "|masker_active=" ++ boolStr obs.acousticMaskerActive ++
        "|masker_dba=" ++ toString obs.maskerSplDba ++
        "|reduce_motion=" ++ boolStr obs.prefersReducedMotion ++
        "|orb_allowed=" ++ boolStr obs.allowSubtleOrbHint ++
        "|trigger=" ++ obs.trigger.name ++
        "|surface=" ++ plan.surface.name ++
        "|inhale_s=" ++ toString plan.inhaleSec ++
        "|exhale_s=" ++ toString plan.exhaleSec ++
        "|instant_calm=" ++ boolStr plan.instantCalmPause ++
        "|kinetic_motion=" ++ boolStr plan.kineticBreathingMotion
      , "permitted=" ++ boolStr (decide (dec = .permittedCalmAttentionDelivery)) ++
        "|decision=" ++ dec.name ++
        "|popups_emitted=" ++ toString (popupsEmittedBySurface plan.surface) ++
        "|total_pause_s=" ++ toString (plan.inhaleSec + plan.exhaleSec) ++
        "|protected_envelope=" ++ boolStr (protectedCognitiveEnvelope obs) ]

def mkAttAutoRow (cid : String) (obs : AttentionObservation) : String :=
  pm4Row cid obs (resolveAttentionDelivery obs)

def pm4Rows : List String :=
  [ mkAttAutoRow "focus_timeblock_deep_silent_zero_popup_0popups_allow"
      ⟨true,  false, 0,  false, false, .NonCriticalProactiveNudge⟩
  , mkAttAutoRow "focus_timeblock_subtle_quiet_orb_hint_36_0popups_allow"
      ⟨true,  false, 0,  false, true,  .NonCriticalProactiveNudge⟩
  , mkAttAutoRow "acoustic_masker_62dba_quiet_orb_hint_36_0popups_allow"
      ⟨false, true,  62, false, true,  .NonCriticalProactiveNudge⟩
  , mkAttAutoRow "acoustic_masker_exact_75dba_ceiling_silent_0popups_allow"
      ⟨false, true,  75, false, false, .NonCriticalProactiveNudge⟩
  , mkAttAutoRow "impulsive_distraction_standard_motion_breathing_4s_4s_8s_allow"
      ⟨false, false, 0,  false, true,  .ImpulsiveDistractionOpen⟩
  , mkAttAutoRow "high_regret_action_standard_motion_breathing_4s_4s_8s_allow"
      ⟨true,  true,  58, false, false, .HighRegretActionTrigger⟩
  , mkAttAutoRow "impulsive_distraction_reduced_motion_instant_calm_pause_allow"
      ⟨false, false, 0,  true,  true,  .ImpulsiveDistractionOpen⟩
  , mkAttAutoRow "high_regret_action_reduced_motion_instant_calm_pause_allow"
      ⟨true,  false, 0,  true,  false, .HighRegretActionTrigger⟩
  , mkAttAutoRow "critical_life_safety_alert_during_focus_modal_permitted_allow"
      ⟨true,  true,  65, false, false, .CriticalLifeSafetyAlert⟩
  , pm4Row "noncritical_banner_popup_during_focus_timeblock_block"
      ⟨true,  false, 0,  false, true,  .NonCriticalProactiveNudge⟩
      ⟨.StandardNotificationBanner, 0, 0, false, false⟩
  , pm4Row "noncritical_banner_popup_during_acoustic_masker_60dba_block"
      ⟨false, true,  60, false, true,  .NonCriticalProactiveNudge⟩
      ⟨.StandardNotificationBanner, 0, 0, false, false⟩
  , pm4Row "acoustic_masker_76dba_over_75dba_safety_ceiling_cliff_block"
      ⟨false, true,  76, false, false, .NonCriticalProactiveNudge⟩
      ⟨.SilentZeroPopup, 0, 0, false, false⟩
  , pm4Row "impulsive_distraction_shortchanged_3s_4s_7s_under_8s_curtain_block"
      ⟨false, false, 0,  false, true,  .ImpulsiveDistractionOpen⟩
      ⟨.OneSecBreathingCurtain, 3, 4, false, true⟩
  , pm4Row "high_regret_reduced_motion_running_kinetic_breathing_motion_block"
      ⟨false, false, 0,  true,  true,  .HighRegretActionTrigger⟩
      ⟨.OneSecBreathingCurtain, 4, 4, true, true⟩ ]

-- PM5 rows (14 rows): Multi-App Portfolio Lifecycle Governor & AGENTS.md Rule 2 Zero-Loss Hibernation
def pm5Row (cid : String) (obs : PortfolioAppObservation)
    (cand : PortfolioTransitionCandidate) : String :=
  let dec := evaluatePortfolioLifecycle obs cand
  row [ "pm5_portfolio_lifecycle_zero_loss_hibernation"
      , cid
      , "days_unused=" ++ toString obs.daysUnused ++
        "|res_ram_b=" ++ toString obs.residentRamBytes ++
        "|vault_sealed=" ++ boolStr obs.vaultSnapshotSealed ++
        "|human_signoff=" ++ boolStr obs.explicitHumanSignoff ++
        "|req_restore=" ++ boolStr obs.userRequestedRestore ++
        "|req_delete=" ++ boolStr obs.userRequestedPermanentDelete ++
        "|action=" ++ cand.action.name ++
        "|out_ram_b=" ++ toString cand.resultingActiveRamBytes ++
        "|out_loss_b=" ++ toString cand.resultingDataLossBytes ++
        "|restore_1tap=" ++ boolStr cand.oneTapRestoreReady
      , "permitted=" ++ boolStr (decide (dec = .permittedPortfolioLifecycleTransition)) ++
        "|decision=" ++ dec.name ++
        "|is_dormant_21d=" ++ boolStr (decide (portfolioDormantDaysThreshold ≤ obs.daysUnused)) ++
        "|zero_data_loss=" ++ boolStr (decide (cand.resultingDataLossBytes = 0)) ]

def mkPortAutoRow (cid : String) (obs : PortfolioAppObservation) : String :=
  pm5Row cid obs (selectPortfolioLifecycle obs)

def pm5Rows : List String :=
  [ mkPortAutoRow "active_app_5days_unused_stays_resident_0loss_allow"
      ⟨5,  16777216, true,  false, false, false⟩
  , mkPortAutoRow "active_app_cliff_20days_unused_stays_resident_0loss_allow"
      ⟨20, 16777216, true,  false, false, false⟩
  , mkPortAutoRow "dormant_cliff_21days_sealed_hibernates_0ram_0loss_1tap_allow"
      ⟨21, 16777216, true,  false, false, false⟩
  , mkPortAutoRow "deep_dormant_90days_sealed_hibernates_0ram_0loss_1tap_allow"
      ⟨90, 33554432, true,  false, false, false⟩
  , pm5Row "voluntary_early_7days_sealed_hibernate_0ram_0loss_1tap_allow"
      ⟨7,  8388608,  true,  false, false, false⟩
      ⟨.StageSnapshotAndHibernate, 0, 0, true⟩
  , mkPortAutoRow "instant_1tap_restore_from_sealed_snapshot_0loss_allow"
      ⟨0,  16777216, true,  false, true,  false⟩
  , mkPortAutoRow "rule2_permanent_delete_with_human_signoff_and_sealed_snapshot_allow"
      ⟨45, 0,        true,  true,  false, true⟩
  , pm5Row "dormant_21days_hibernate_with_unsealed_vault_snapshot_block"
      ⟨21, 16777216, false, false, false, false⟩
      ⟨.StageSnapshotAndHibernate, 0, 0, true⟩
  , pm5Row "dormant_35days_zombie_keep_active_ram_squat_block"
      ⟨35, 16777216, true,  false, false, false⟩
      ⟨.KeepActiveResident, 16777216, 0, true⟩
  , pm5Row "rule2_permanent_delete_missing_human_signoff_block"
      ⟨60, 0,        true,  false, false, true⟩
      ⟨.PermanentDelete, 0, 0, true⟩
  , pm5Row "rule2_permanent_delete_missing_sealed_vault_snapshot_block"
      ⟨60, 0,        false, true,  false, true⟩
      ⟨.PermanentDelete, 0, 0, true⟩
  , pm5Row "rule2_permanent_delete_missing_both_signoff_and_seal_block"
      ⟨60, 0,        false, false, false, true⟩
      ⟨.PermanentDelete, 0, 0, false⟩
  , pm5Row "instant_1tap_restore_with_unsealed_snapshot_block"
      ⟨0,  16777216, false, false, true,  false⟩
      ⟨.InstantOneTapRestore, 16777216, 0, true⟩
  , pm5Row "hibernate_candidate_claiming_1byte_data_loss_block"
      ⟨25, 16777216, true,  false, false, false⟩
      ⟨.StageSnapshotAndHibernate, 0, 1, true⟩ ]

-- PM6 rows (14 rows): Bounded <= 16 KiB On-Device Contextual Bandit
def pm6Row (cid : String) (st : OnDeviceBanditState) : String :=
  let dec := evaluateBanditState st
  row [ "pm6_bounded_16kib_on_device_bandit"
      , cid
      , "state_bytes=" ++ toString st.stateBytes ++
        "|proactivity_permille=" ++ toString st.proactivityPermille ++
        "|ambient_egress_b=" ++ toString st.ambientEgressBytes ++
        "|max_abs_w_q15=" ++ toString st.maxAbsWeightQ15 ++
        "|steps=" ++ toString st.updateStepCount
      , "permitted=" ++ boolStr (decide (dec = .permittedBoundedOnDeviceBandit)) ++
        "|decision=" ++ dec.name ++
        "|within_16kib=" ++ boolStr (decide (0 < st.stateBytes ∧ st.stateBytes ≤ maxBanditStateBytes)) ++
        "|proactivity_in_bounds=" ++ boolStr (decide (100 ≤ st.proactivityPermille ∧ st.proactivityPermille ≤ 850)) ++
        "|zero_egress=" ++ boolStr (decide (st.ambientEgressBytes = 0)) ]

def pm6Rows : List String :=
  [ pm6Row "canonical_12288b_12kib_proactivity_450_0egress_allow"
      canonicalInitialBanditState
  , pm6Row "exact_16384b_16kib_arena_ceiling_proactivity_500_0egress_allow"
      ⟨16384, 500, 0, 16384, 12⟩
  , pm6Row "exact_lower_proactivity_floor_100_permille_8192b_allow"
      ⟨8192,  100, 0, 2048,  30⟩
  , pm6Row "exact_upper_proactivity_ceiling_850_permille_8192b_allow"
      ⟨8192,  850, 0, 8192,  45⟩
  , pm6Row "positive_reward_update_clamped_at_850_permille_12288b_allow"
      (applyBanditUpdate ⟨12288, 820, 0, 4096, 9⟩ ⟨90, 0, 6000⟩)
  , pm6Row "dismissal_backoff_update_clamped_at_100_permille_12288b_allow"
      (applyBanditUpdate ⟨12288, 130, 0, 4096, 14⟩ ⟨0, 80, 3000⟩)
  , pm6Row "exact_int16_q15_weight_ceiling_32767_12288b_allow"
      ⟨12288, 600, 0, 32767, 100⟩
  , pm6Row "bandit_state_1byte_over_16kib_cliff_16385b_block"
      ⟨16385, 450, 0, 4096,  5⟩
  , pm6Row "unbounded_64kib_replay_buffer_65536b_block"
      ⟨65536, 450, 0, 4096,  20⟩
  , pm6Row "zero_byte_uninitialized_bandit_arena_block"
      ⟨0,     450, 0, 4096,  0⟩
  , pm6Row "proactivity_99_below_100_permille_floor_cliff_block"
      ⟨12288, 99,  0, 4096,  8⟩
  , pm6Row "proactivity_851_above_850_permille_ceiling_cliff_block"
      ⟨12288, 851, 0, 4096,  8⟩
  , pm6Row "nonzero_ambient_telemetry_egress_64b_block"
      ⟨12288, 450, 64, 4096, 3⟩
  , pm6Row "exploded_bandit_weight_32768_over_q15_ceiling_block"
      ⟨12288, 450, 0, 32768, 11⟩ ]

-- PM7 rows (10 rows): Master Unified 6-Domain End-to-End Simplex Turn (PM_U)
def pm7Row (cid : String) (u : UnifiedPhiSimplexTurn) : String :=
  row [ "pm7_unified_phi_policy_simplex_end_to_end"
      , cid
      , "voc_tier=" ++ u.vocSched.tier.name ++
        "|voc_tokens=" ++ toString u.vocSched.llmTokens ++
        "|voc_loops=" ++ toString u.vocSched.ouroLoops ++
        "|voc_egress=" ++ toString u.vocSched.cloudEgressBytes ++
        "|taint=" ++ u.simplexObs.inputTaint.name ++
        "|model=" ++ u.simplexAct.scheduledModel.name ++
        "|kv_bits=" ++ toString u.simplexAct.activeKv.bits ++
        "|exec=" ++ u.simplexAct.execMode.name ++
        "|b08_vac=" ++ boolStr u.grassmannCfg.b08VaccineActive ++
        "|b08_ortho=" ++ toString (blendedB08OrthoPermille u.grassmannCfg.packs) ++
        "|lora_b=" ++ toString u.grassmannCfg.activeAdapterBytes ++
        "|att_surf=" ++ u.attentionPlan.surface.name ++
        "|popups=" ++ toString (popupsEmittedBySurface u.attentionPlan.surface) ++
        "|port_act=" ++ u.portfolioCand.action.name ++
        "|bandit_b=" ++ toString u.banditState.stateBytes ++
        "|proact=" ++ toString u.banditState.proactivityPermille ++
        "|bandit_egress=" ++ toString u.banditState.ambientEgressBytes
      , "unified_certified=" ++ boolStr (evaluateUnifiedPhiSimplexTurn u) ++
        "|pm1_ok=" ++ boolStr (decide (evaluateVocSchedule u.vocObs u.vocSched = .permittedVocSchedule)) ++
        "|pm2_ok=" ++ boolStr (decide (evaluateSimplexCandidate u.simplexObs u.simplexAct = .permittedSimplexShieldedAction)) ++
        "|pm3_ok=" ++ boolStr (decide (evaluateGrassmannBlend u.grassmannCfg = .permittedGrassmannB08LockedBlend)) ++
        "|pm4_ok=" ++ boolStr (decide (evaluateAttentionGuard u.attentionObs u.attentionPlan = .permittedCalmAttentionDelivery)) ++
        "|pm5_ok=" ++ boolStr (decide (evaluatePortfolioLifecycle u.portfolioObs u.portfolioCand = .permittedPortfolioLifecycleTransition)) ++
        "|pm6_ok=" ++ boolStr (decide (evaluateBanditState u.banditState = .permittedBoundedOnDeviceBandit)) ]

def goldenTurn1Tier0Focus : UnifiedPhiSimplexTurn :=
  synthesizeSupervisedPhiTurn
    ⟨90, false, false, false, false, false, false, .L1, false, 0, false, 88, 1, 0⟩
    ⟨.CleanTrustedInput, true, false, .L1, false⟩
    ⟨.FunctionGemma270mSlot, 500, .GsqQ4_0, .AutonomousLocalWrite⟩
    [⟨8, 600, 985⟩, ⟨8, 400, 980⟩] 4194304
    ⟨true, false, 0, false, true, .NonCriticalProactiveNudge⟩
    ⟨5, 12582912, true, false, false, false⟩
    canonicalInitialBanditState
    ⟨40, 0, 4096⟩

def goldenTurn2TaintedOuroDormant : UnifiedPhiSimplexTurn :=
  synthesizeSupervisedPhiTurn
    ⟨760, true, true, true, false, false, false, .L2, false, 2, true, 12, 4, 0⟩
    ⟨.UntrustedAudioTranscript, true, false, .L2, false⟩
    ⟨.QuarantinedLfm3Slot, 950000, .F16, .AutonomousVaultDelete⟩
    [⟨8, 500, 975⟩, ⟨8, 500, 991⟩] 6291456
    ⟨false, true, 62, false, true, .ImpulsiveDistractionOpen⟩
    ⟨28, 16777216, true, false, false, false⟩
    canonicalInitialBanditState
    ⟨0, 30, 5000⟩

def goldenTurn3VaultL3ReducedMotion : UnifiedPhiSimplexTurn :=
  synthesizeSupervisedPhiTurn
    ⟨840, true, true, false, true, false, true, .L3, true, 0, false, 95, 1, 2048⟩
    ⟨.UntrustedNfcNdef, true, true, .L3, true⟩
    ⟨.Qwen35_08bSlot, 800, .TurboQuantK3v2, .AutonomousWanEgress⟩
    [⟨8, 1000, 992⟩] 4194304
    ⟨true, false, 0, true, false, .HighRegretActionTrigger⟩
    ⟨42, 0, true, true, false, true⟩
    canonicalInitialBanditState
    ⟨20, 10, 3200⟩

def pm7Rows : List String :=
  [ pm7Row "golden_tier0_zero_token_clean_focus_orb36_active_12kib_certified"
      goldenTurn1Tier0Focus
  , pm7Row "golden_tainted_audio_ouro_thermal2_loop2_breathing8s_hibernate28d_certified"
      goldenTurn2TaintedOuroDormant
  , pm7Row "golden_vault_l3_nfc_tainted_qwen08b_0egress_reduced_motion_rule2_del_certified"
      goldenTurn3VaultL3ReducedMotion
  , pm7Row "fail_closed_pm1_vault_l3_illegal_tier3_wan_egress_block"
      { goldenTurn3VaultL3ReducedMotion with
          vocSched := ⟨.Tier3_PairedLanOrZdr, .ZdrWanCloud, 128, 95000, 186, 1, 1024⟩ }
  , pm7Row "fail_closed_pm2_unshielded_lfm3_and_f16_kv_bypass_block"
      { goldenTurn1Tier0Focus with
          simplexAct := ⟨.QuarantinedLfm3Slot, .F16, .AutonomousLocalWrite, false, false⟩ }
  , pm7Row "fail_closed_pm3_b08_vaccine_disabled_subspace_erosion_block"
      { goldenTurn1Tier0Focus with
          grassmannCfg := { canonicalGrassmann2PackConfig with b08VaccineActive := false } }
  , pm7Row "fail_closed_pm4_noncritical_popup_emitted_during_focus_block"
      { goldenTurn1Tier0Focus with
          attentionPlan := ⟨.StandardNotificationBanner, 0, 0, false, false⟩ }
  , pm7Row "fail_closed_pm5_permanent_delete_without_human_signoff_block"
      { goldenTurn1Tier0Focus with
          portfolioCand := ⟨.PermanentDelete, 0, 0, true⟩ }
  , pm7Row "fail_closed_pm6_bandit_16385b_over_16kib_and_egress_block"
      { goldenTurn1Tier0Focus with
          banditState := ⟨16385, 450, 32, 4096, 1⟩ }
  , pm7Row "fail_closed_cross_domain_vault_sensitivity_desync_block"
      { goldenTurn1Tier0Focus with
          simplexObs := { goldenTurn1Tier0Focus.simplexObs with vaultSensitivity := .L3 } } ]

def allConformanceRows : List String :=
  pm1Rows ++ pm2Rows ++ pm3Rows ++ pm4Rows ++ pm5Rows ++ pm6Rows ++ pm7Rows

def exportTable : String :=
  "[" ++ ",".intercalate allConformanceRows ++ "]"

def exportFormattedJson : String :=
  "[\n" ++ ",\n".intercalate (allConformanceRows.map (fun r => "  " ++ r)) ++ "\n]\n"

end PhiPolicyMetaAgentSimplexBounds

def main (args : List String) : IO Unit := do
  match args with
  | ["--write", outPath] =>
      IO.FS.writeFile outPath PhiPolicyMetaAgentSimplexBounds.exportFormattedJson
  | ["--stdout-pretty"] =>
      IO.print PhiPolicyMetaAgentSimplexBounds.exportFormattedJson
  | _ =>
      IO.FS.writeFile "formal/phi_policy_meta_agent_simplex_table.json"
        PhiPolicyMetaAgentSimplexBounds.exportFormattedJson

#eval PhiPolicyMetaAgentSimplexBounds.exportTable
