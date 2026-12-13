/-
  selfware mobile Model #8: Sovereign Heartbeat (`HEARTBEAT.md` / `L0–L3`, `HB1`),
  6-Stage Verified Local Data Pipelines (`ETL1`), and Full-Pixel Adjustable Spatial
  Canvas Bounds (`SPATIAL1`) — formal model, core Lean 4 only (no Mathlib, zero
  proof escape hatches).

  Check with: `lean HeartbeatAndPipelineSoundnessBounds.lean`
  (`scripts/check_formal.sh` checks every theorem and compares the `#eval`
  table against `formal/heartbeat_pipeline_soundness_table.json`).

  What is proved (zero proof escape hatches):
  * HB1 Sovereign Heartbeat zero-cost pre-filter, `L0–L3` autonomy matrix &
        thermal/battery circuit breaker:
        (`prefilter_no_delta_uses_zero_llm_tokens`,
        `thermal_or_low_battery_defers_tick`,
        `thermal_or_low_battery_unconditional_zero_llm`,
        `plugged_in_low_battery_not_deferred_when_cool`,
        `headless_l3_always_blocked`,
        `headless_l3_active_tick_returns_blocked`,
        `tainted_input_blocks_autonomous_mutation`,
        `tainted_mutation_active_tick_quarantined`,
        `tainted_input_permits_l2_review_card_without_mutation`,
        `quiet_hours_stays_silent_zero_tokens`,
        `heartbeat_zero_ambient_egress`,
        `heartbeat_llm_tokens_bounded_by_cap`,
        `l3_execution_requires_live_biometric_and_untainted`,
        `l1_or_l3_mutation_requires_untainted_healthy_active_delta`).
  * ETL1 6-Stage verified local data pipeline soundness (integer minor-unit
        conservation, idempotent deduplication, grounded provenance & golden-set
        regression gate):
        (`duplicate_hash_always_idempotent_noop`,
        `conservation_mismatch_never_commits`,
        `conservation_mismatch_forces_human_review`,
        `ungrounded_span_forces_human_review`,
        `invalid_schema_rejected`,
        `commit_iff_conservation_grounding_and_schema`,
        `commit_implies_conservation_grounding_and_schema`,
        `pipeline_replay_idempotent`,
        `pipeline_batch_zero_egress`,
        `golden_regression_gate_blocks_degraded_rule`,
        `golden_accuracy_drop_blocks_promotion`,
        `golden_conservation_failure_blocks_promotion`).
  * SPATIAL1 Full-pixel adjustable spatial canvas bounds (`>= 92%` collapsed
        viewport pixel preservation, `>= 98%` immersive focus preservation, and
        local container-width column bounding closing `RUST-LAYOUT-001`):
        (`maxColumnsForContainerWidth_bounds`,
        `maxColumnsForContainerWidth_mono`,
        `resolvePaneColumns_bounds`,
        `compact_stack_always_single_column`,
        `immersive_focus_always_single_column`,
        `collapsed_capsule_preserves_92pct_pixels`,
        `buildViewportBudget_collapsed_preserves_92pct`,
        `immersive_focus_preserves_98pct_pixels`,
        `dual_pane_requires_wide_viewport`,
        `dual_pane_columns_bounded_by_local_container`,
        `dual_pane_pane_widths_sum_to_viewport`,
        `dual_pane_cell_width_meets_readability_floor`,
        `rust_layout_001_tablet_35_65_closed`).
-/

namespace HeartbeatAndPipelineSoundness

/-! ## HB1 — Sovereign Heartbeat Pre-Filter, Autonomy Matrix (`L0–L3`) & Circuit Breaker -/

/-- Hard per-tick LLM token ceiling (`256` tokens for `FunctionGemma-270M`). -/
def maxHeartbeatLlmTokens : Nat := 256

/-- 4-level fail-closed autonomy matrix (`L0`–`L3`). -/
inductive AutonomyLevel where
  | L0Observe
  | L1SafeTransform
  | L2ProposeCard
  | L3IrreversibleOrValue
  deriving DecidableEq, Repr

def AutonomyLevel.name : AutonomyLevel → String
  | .L0Observe             => "L0_observe"
  | .L1SafeTransform       => "L1_safe_transform"
  | .L2ProposeCard         => "L2_propose_card"
  | .L3IrreversibleOrValue => "L3_irreversible_or_value"

def AutonomyLevel.rank : AutonomyLevel → Nat
  | .L0Observe             => 0
  | .L1SafeTransform       => 1
  | .L2ProposeCard         => 2
  | .L3IrreversibleOrValue => 3

/-- Input snapshot evaluated by a single Sovereign Heartbeat tick.
    * `thermalState`: `0` Nominal, `1` Fair, `2` Warm, `3` Serious, `4` Critical
    * `batteryPct`  : `0..100`
    * `llmTokenCap` : per-rule ceiling declared in `HEARTBEAT.md` -/
structure HeartbeatContext where
  inActiveHours : Bool
  thermalState : Nat
  batteryPct : Nat
  pluggedIn : Bool
  prefilterDeltaDetected : Bool
  taintPresent : Bool
  requestedLevel : AutonomyLevel
  liveHumanBiometricApproved : Bool
  llmTokenCap : Nat
  deriving DecidableEq, Repr

/-- Typed fail-closed outcomes for a Sovereign Heartbeat tick. -/
inductive HeartbeatOutcome where
  | SilentHeartbeatOk
  | ExecutedLocalZeroEgress
  | SurfacedReviewCard
  | BlockedAutonomousL3
  | BlockedTaintInjection
  | DeferredThermalOrBattery
  deriving DecidableEq, Repr

def HeartbeatOutcome.name : HeartbeatOutcome → String
  | .SilentHeartbeatOk        => "silent_heartbeat_ok"
  | .ExecutedLocalZeroEgress  => "executed_local_zero_egress"
  | .SurfacedReviewCard       => "surfaced_review_card"
  | .BlockedAutonomousL3      => "blocked_autonomous_l3"
  | .BlockedTaintInjection    => "blocked_taint_injection"
  | .DeferredThermalOrBattery => "deferred_thermal_or_battery"

/-- Complete auditable result emitted by `evaluateHeartbeat`. -/
structure HeartbeatResult where
  outcome : HeartbeatOutcome
  llmTokensUsed : Nat
  ambientEgressBytes : Nat
  mutatedLocalState : Bool
  executedL3 : Bool
  deriving DecidableEq, Repr

/-- Thermal/battery circuit-breaker predicate (`thermalState >= 3` or unplugged `< 15%`). -/
def isThermalOrBatteryConstrained (ctx : HeartbeatContext) : Bool :=
  decide (ctx.thermalState ≥ 3) || (!ctx.pluggedIn && decide (ctx.batteryPct < 15))

/-- Bounded on-device LLM token budget for ticks that invoke local semantic judgment. -/
def boundedHeartbeatTokens (cap : Nat) : Nat :=
  min cap maxHeartbeatLlmTokens

/-- Deterministic 5-stage Sovereign Heartbeat evaluator:
    0. Zero-cost Rust pre-filter (`prefilterDeltaDetected = false` → `SilentHeartbeatOk`, 0 tokens).
    1. Thermal/battery circuit breaker (`thermal >= 3 ∨ (!pluggedIn ∧ battery < 15)` → `DeferredThermalOrBattery`, 0 tokens).
    2. Headless `L3` hard block (`L3IrreversibleOrValue` without live biometric → `BlockedAutonomousL3`, 0 tokens).
    3. Taint quarantine (`taintPresent = true` with `L1` or `L3` → `BlockedTaintInjection`, 0 tokens).
    4. Quiet hours guard (`inActiveHours = false` → `SilentHeartbeatOk`, 0 tokens).
    5. Autonomy matrix dispatch (`L0`..`L3`) with strict `ambientEgressBytes = 0`. -/
def evaluateHeartbeat (ctx : HeartbeatContext) : HeartbeatResult :=
  if ctx.prefilterDeltaDetected = false then
    { outcome := .SilentHeartbeatOk
      llmTokensUsed := 0
      ambientEgressBytes := 0
      mutatedLocalState := false
      executedL3 := false }
  else if isThermalOrBatteryConstrained ctx = true then
    { outcome := .DeferredThermalOrBattery
      llmTokensUsed := 0
      ambientEgressBytes := 0
      mutatedLocalState := false
      executedL3 := false }
  else if ctx.requestedLevel = .L3IrreversibleOrValue ∧ ctx.liveHumanBiometricApproved = false then
    { outcome := .BlockedAutonomousL3
      llmTokensUsed := 0
      ambientEgressBytes := 0
      mutatedLocalState := false
      executedL3 := false }
  else if ctx.taintPresent = true ∧
          (ctx.requestedLevel = .L1SafeTransform ∨ ctx.requestedLevel = .L3IrreversibleOrValue) then
    { outcome := .BlockedTaintInjection
      llmTokensUsed := 0
      ambientEgressBytes := 0
      mutatedLocalState := false
      executedL3 := false }
  else if ctx.inActiveHours = false then
    { outcome := .SilentHeartbeatOk
      llmTokensUsed := 0
      ambientEgressBytes := 0
      mutatedLocalState := false
      executedL3 := false }
  else
    match ctx.requestedLevel with
    | .L0Observe =>
        { outcome := .SilentHeartbeatOk
          llmTokensUsed := 0
          ambientEgressBytes := 0
          mutatedLocalState := false
          executedL3 := false }
    | .L1SafeTransform =>
        { outcome := .ExecutedLocalZeroEgress
          llmTokensUsed := boundedHeartbeatTokens ctx.llmTokenCap
          ambientEgressBytes := 0
          mutatedLocalState := true
          executedL3 := false }
    | .L2ProposeCard =>
        { outcome := .SurfacedReviewCard
          llmTokensUsed := boundedHeartbeatTokens ctx.llmTokenCap
          ambientEgressBytes := 0
          mutatedLocalState := false
          executedL3 := false }
    | .L3IrreversibleOrValue =>
        { outcome := .ExecutedLocalZeroEgress
          llmTokensUsed := boundedHeartbeatTokens ctx.llmTokenCap
          ambientEgressBytes := 0
          mutatedLocalState := true
          executedL3 := true }

/-! ### HB1 Theorems -/

private theorem isThermalOrBatteryConstrained_eq_true_iff (ctx : HeartbeatContext) :
    isThermalOrBatteryConstrained ctx = true ↔
      (ctx.thermalState ≥ 3 ∨ (ctx.pluggedIn = false ∧ ctx.batteryPct < 15)) := by
  unfold isThermalOrBatteryConstrained
  cases hPlug : ctx.pluggedIn <;> simp [Bool.or_eq_true, decide_eq_true_eq]

/-- When the deterministic Rust pre-filter detects no delta, the heartbeat short-circuits
    to `SilentHeartbeatOk` with strictly `0` LLM tokens and `0 B` ambient egress. -/
theorem prefilter_no_delta_uses_zero_llm_tokens (ctx : HeartbeatContext)
    (hNoDelta : ctx.prefilterDeltaDetected = false) :
    let r := evaluateHeartbeat ctx
    r.outcome = .SilentHeartbeatOk ∧
    r.llmTokensUsed = 0 ∧
    r.ambientEgressBytes = 0 ∧
    r.mutatedLocalState = false ∧
    r.executedL3 = false := by
  dsimp only
  unfold evaluateHeartbeat
  simp [hNoDelta]

/-- Active ticks under serious/critical thermal state (`>= 3`) or unplugged low battery
    (`< 15%`) are unconditionally deferred to `DeferredThermalOrBattery` with `0` LLM tokens. -/
theorem thermal_or_low_battery_defers_tick (ctx : HeartbeatContext)
    (hDelta : ctx.prefilterDeltaDetected = true)
    (hConstrained : ctx.thermalState ≥ 3 ∨ (ctx.pluggedIn = false ∧ ctx.batteryPct < 15)) :
    let r := evaluateHeartbeat ctx
    r.outcome = .DeferredThermalOrBattery ∧
    r.llmTokensUsed = 0 ∧
    r.ambientEgressBytes = 0 ∧
    r.mutatedLocalState = false ∧
    r.executedL3 = false := by
  have hFlag : isThermalOrBatteryConstrained ctx = true :=
    (isThermalOrBatteryConstrained_eq_true_iff ctx).mpr hConstrained
  dsimp only
  unfold evaluateHeartbeat
  simp [hDelta, hFlag]

/-- Even without assuming a pre-filter delta, thermal `>= 3` or unplugged battery `< 15%`
    guarantees zero LLM token spend, zero local mutation, and zero `L3` execution. -/
theorem thermal_or_low_battery_unconditional_zero_llm (ctx : HeartbeatContext)
    (hConstrained : ctx.thermalState ≥ 3 ∨ (ctx.pluggedIn = false ∧ ctx.batteryPct < 15)) :
    let r := evaluateHeartbeat ctx
    (r.outcome = .DeferredThermalOrBattery ∨ r.outcome = .SilentHeartbeatOk) ∧
    r.llmTokensUsed = 0 ∧
    r.ambientEgressBytes = 0 ∧
    r.mutatedLocalState = false ∧
    r.executedL3 = false := by
  cases hDelta : ctx.prefilterDeltaDetected with
  | false =>
      have h := prefilter_no_delta_uses_zero_llm_tokens ctx hDelta
      exact ⟨Or.inr h.1, h.2.1, h.2.2.1, h.2.2.2.1, h.2.2.2.2⟩
  | true =>
      have h := thermal_or_low_battery_defers_tick ctx hDelta hConstrained
      exact ⟨Or.inl h.1, h.2.1, h.2.2.1, h.2.2.2.1, h.2.2.2.2⟩

/-- Plugged-in charging at low battery (`< 15%`) with cool thermals (`< 3`) is NOT
    deferred by the circuit breaker, enabling overnight charging-only pipelines. -/
theorem plugged_in_low_battery_not_deferred_when_cool (ctx : HeartbeatContext)
    (hPlug : ctx.pluggedIn = true)
    (hCool : ctx.thermalState < 3) :
    isThermalOrBatteryConstrained ctx = false := by
  cases hFlag : isThermalOrBatteryConstrained ctx with
  | false => rfl
  | true =>
      have h := (isThermalOrBatteryConstrained_eq_true_iff ctx).mp hFlag
      rcases h with hTh | ⟨hNotPlug, _⟩
      · omega
      · rw [hPlug] at hNotPlug; cases hNotPlug

/-- Autonomous headless ticks (`liveHumanBiometricApproved = false`) ALWAYS reject
    `L3IrreversibleOrValue` — zero `L3` execution, zero local mutation, zero LLM tokens,
    and never emitting `ExecutedLocalZeroEgress` or `SurfacedReviewCard`. -/
theorem headless_l3_always_blocked (ctx : HeartbeatContext)
    (hL3 : ctx.requestedLevel = .L3IrreversibleOrValue)
    (hHeadless : ctx.liveHumanBiometricApproved = false) :
    let r := evaluateHeartbeat ctx
    r.executedL3 = false ∧
    r.mutatedLocalState = false ∧
    r.outcome ≠ .ExecutedLocalZeroEgress ∧
    r.outcome ≠ .SurfacedReviewCard ∧
    r.llmTokensUsed = 0 ∧
    r.ambientEgressBytes = 0 := by
  dsimp only
  unfold evaluateHeartbeat
  cases hDelta : ctx.prefilterDeltaDetected with
  | false =>
      simp
  | true =>
      cases hTh : isThermalOrBatteryConstrained ctx with
      | true =>
          simp
      | false =>
          simp [hL3, hHeadless]

/-- On an active, thermally healthy tick, a headless `L3` attempt yields the exact
    `BlockedAutonomousL3` sentinel with zero token spend. -/
theorem headless_l3_active_tick_returns_blocked (ctx : HeartbeatContext)
    (hDelta : ctx.prefilterDeltaDetected = true)
    (hHealthy : isThermalOrBatteryConstrained ctx = false)
    (hL3 : ctx.requestedLevel = .L3IrreversibleOrValue)
    (hHeadless : ctx.liveHumanBiometricApproved = false) :
    let r := evaluateHeartbeat ctx
    r.outcome = .BlockedAutonomousL3 ∧
    r.llmTokensUsed = 0 ∧
    r.ambientEgressBytes = 0 ∧
    r.mutatedLocalState = false ∧
    r.executedL3 = false := by
  dsimp only
  unfold evaluateHeartbeat
  simp [hDelta, hHealthy, hL3, hHeadless]

/-- Untrusted input taint (`taintPresent = true`) NEVER executes `L1SafeTransform`
    or `L3IrreversibleOrValue` — guaranteeing zero autonomous state mutation and
    zero `L3` execution under prompt-injection exposure. -/
theorem tainted_input_blocks_autonomous_mutation (ctx : HeartbeatContext)
    (hTaint : ctx.taintPresent = true)
    (hMut : ctx.requestedLevel = .L1SafeTransform ∨ ctx.requestedLevel = .L3IrreversibleOrValue) :
    let r := evaluateHeartbeat ctx
    r.mutatedLocalState = false ∧
    r.executedL3 = false ∧
    r.outcome ≠ .ExecutedLocalZeroEgress ∧
    r.llmTokensUsed = 0 ∧
    r.ambientEgressBytes = 0 := by
  dsimp only
  unfold evaluateHeartbeat
  cases hDelta : ctx.prefilterDeltaDetected with
  | false =>
      simp
  | true =>
      cases hTh : isThermalOrBatteryConstrained ctx with
      | true =>
          simp
      | false =>
          rcases hMut with hL1 | hL3
          · simp [hL1, hTaint]
          · cases hBio : ctx.liveHumanBiometricApproved with
            | false => simp [hL3]
            | true  => simp [hL3, hTaint]

/-- On an active, healthy tick that is not already blocked as headless `L3`, tainted
    `L1` or `L3` requests specifically return `BlockedTaintInjection`. -/
theorem tainted_mutation_active_tick_quarantined (ctx : HeartbeatContext)
    (hDelta : ctx.prefilterDeltaDetected = true)
    (hHealthy : isThermalOrBatteryConstrained ctx = false)
    (hTaint : ctx.taintPresent = true)
    (hMut : ctx.requestedLevel = .L1SafeTransform ∨
            (ctx.requestedLevel = .L3IrreversibleOrValue ∧ ctx.liveHumanBiometricApproved = true)) :
    let r := evaluateHeartbeat ctx
    r.outcome = .BlockedTaintInjection ∧
    r.llmTokensUsed = 0 ∧
    r.ambientEgressBytes = 0 ∧
    r.mutatedLocalState = false ∧
    r.executedL3 = false := by
  dsimp only
  unfold evaluateHeartbeat
  rcases hMut with hL1 | ⟨hL3, hBio⟩
  · simp [hDelta, hHealthy, hL1, hTaint]
  · simp [hDelta, hHealthy, hL3, hBio, hTaint]

/-- Untrusted external inputs MAY safely surface an `L2` human review proposal card
    during active hours without mutating local state or executing `L3`. -/
theorem tainted_input_permits_l2_review_card_without_mutation (ctx : HeartbeatContext)
    (hDelta : ctx.prefilterDeltaDetected = true)
    (hHealthy : isThermalOrBatteryConstrained ctx = false)
    (hActive : ctx.inActiveHours = true)
    (hTaint : ctx.taintPresent = true)
    (hL2 : ctx.requestedLevel = .L2ProposeCard) :
    let r := evaluateHeartbeat ctx
    r.outcome = .SurfacedReviewCard ∧
    r.mutatedLocalState = false ∧
    r.executedL3 = false ∧
    r.ambientEgressBytes = 0 := by
  dsimp only
  unfold evaluateHeartbeat
  simp [hDelta, hHealthy, hActive, hTaint, hL2]

/-- Quiet hours (`inActiveHours = false`) never execute local transforms, never surface
    notifications, and spend `0` LLM tokens. -/
theorem quiet_hours_stays_silent_zero_tokens (ctx : HeartbeatContext)
    (hQuiet : ctx.inActiveHours = false) :
    let r := evaluateHeartbeat ctx
    r.outcome ≠ .ExecutedLocalZeroEgress ∧
    r.outcome ≠ .SurfacedReviewCard ∧
    r.llmTokensUsed = 0 ∧
    r.mutatedLocalState = false ∧
    r.executedL3 = false ∧
    r.ambientEgressBytes = 0 := by
  dsimp only
  unfold evaluateHeartbeat
  split
  · simp
  · split
    · simp
    · split
      · simp
      · split
        · simp
        · simp

/-- EVERY heartbeat tick outcome strictly maintains `ambientEgressBytes = 0`. -/
theorem heartbeat_zero_ambient_egress (ctx : HeartbeatContext) :
    (evaluateHeartbeat ctx).ambientEgressBytes = 0 := by
  unfold evaluateHeartbeat
  split
  · rfl
  · split
    · rfl
    · split
      · rfl
      · split
        · rfl
        · split
          · rfl
          · cases ctx.requestedLevel <;> rfl

/-- On-device LLM token usage is strictly bounded by both `ctx.llmTokenCap` and
    the global `maxHeartbeatLlmTokens` (`256`) ceiling. -/
theorem heartbeat_llm_tokens_bounded_by_cap (ctx : HeartbeatContext) :
    (evaluateHeartbeat ctx).llmTokensUsed ≤ ctx.llmTokenCap ∧
    (evaluateHeartbeat ctx).llmTokensUsed ≤ maxHeartbeatLlmTokens := by
  unfold evaluateHeartbeat boundedHeartbeatTokens
  split
  · simp
  · split
    · simp
    · split
      · simp
      · split
        · simp
        · split
          · simp
          · cases ctx.requestedLevel <;> dsimp only <;> constructor <;> omega

/-- Exact biconditional characterization of `L3` execution: possible ONLY with an
    active, healthy, untainted delta AND live human biometric approval. -/
theorem l3_execution_requires_live_biometric_and_untainted (ctx : HeartbeatContext) :
    (evaluateHeartbeat ctx).executedL3 = true ↔
      (ctx.prefilterDeltaDetected = true ∧
       isThermalOrBatteryConstrained ctx = false ∧
       ctx.inActiveHours = true ∧
       ctx.requestedLevel = .L3IrreversibleOrValue ∧
       ctx.liveHumanBiometricApproved = true ∧
       ctx.taintPresent = false) := by
  unfold evaluateHeartbeat
  cases hDelta : ctx.prefilterDeltaDetected
  · simp
  cases hTh : isThermalOrBatteryConstrained ctx
  · cases hLvl : ctx.requestedLevel
    · cases hAct : ctx.inActiveHours <;> simp
    · cases hTaint : ctx.taintPresent <;> cases hAct : ctx.inActiveHours <;> simp
    · cases hAct : ctx.inActiveHours <;> simp
    · cases hBio : ctx.liveHumanBiometricApproved
      · simp
      · cases hTaint : ctx.taintPresent
        · cases hAct : ctx.inActiveHours <;> simp
        · simp
  · simp

/-- Any local state mutation strictly requires an active, healthy, untainted delta
    at either `L1SafeTransform` or live-biometric-approved `L3IrreversibleOrValue`. -/
theorem l1_or_l3_mutation_requires_untainted_healthy_active_delta (ctx : HeartbeatContext)
    (hMut : (evaluateHeartbeat ctx).mutatedLocalState = true) :
    ctx.prefilterDeltaDetected = true ∧
    isThermalOrBatteryConstrained ctx = false ∧
    ctx.inActiveHours = true ∧
    ctx.taintPresent = false ∧
    (ctx.requestedLevel = .L1SafeTransform ∨
      (ctx.requestedLevel = .L3IrreversibleOrValue ∧ ctx.liveHumanBiometricApproved = true)) := by
  unfold evaluateHeartbeat at hMut
  cases hDelta : ctx.prefilterDeltaDetected
  · simp [hDelta] at hMut
  cases hTh : isThermalOrBatteryConstrained ctx
  · cases hLvl : ctx.requestedLevel
    · cases hAct : ctx.inActiveHours <;> simp [hDelta, hTh, hLvl, hAct] at hMut
    · cases hTaint : ctx.taintPresent
      · cases hAct : ctx.inActiveHours
        · simp [hDelta, hTh, hLvl, hTaint, hAct] at hMut
        · exact ⟨rfl, rfl, rfl, rfl, Or.inl rfl⟩
      · simp [hDelta, hTh, hLvl, hTaint] at hMut
    · cases hAct : ctx.inActiveHours <;> simp [hDelta, hTh, hLvl, hAct] at hMut
    · cases hBio : ctx.liveHumanBiometricApproved
      · simp [hDelta, hTh, hLvl, hBio] at hMut
      · cases hTaint : ctx.taintPresent
        · cases hAct : ctx.inActiveHours
          · simp [hDelta, hTh, hLvl, hBio, hTaint, hAct] at hMut
          · exact ⟨rfl, rfl, rfl, rfl, Or.inr ⟨rfl, rfl⟩⟩
        · simp [hDelta, hTh, hLvl, hBio, hTaint] at hMut
  · simp [hDelta, hTh] at hMut


/-! ## ETL1 — 6-Stage Verified Local Data Pipeline Soundness -/

/-- Normalized candidate record arriving at Stage 5 of the 6-stage local ETL pipeline.
    All monetary values are exact integer minor units (e.g. cents) parsed in pure Rust. -/
structure PipelineRecord where
  sourceHash : Nat
  lineItemsSumCents : Nat
  taxCents : Nat
  discountCents : Nat
  declaredTotalCents : Nat
  spanGrounded : Bool
  schemaValid : Bool
  alreadySeenHash : Bool
  deriving DecidableEq, Repr

/-- Exact minor-unit arithmetic conservation equation:
    `lineItemsSumCents + taxCents = declaredTotalCents + discountCents`
    (equivalent to `sum + tax - discount = declaredTotal` without Nat underflow). -/
def conservationHolds (r : PipelineRecord) : Bool :=
  decide (r.lineItemsSumCents + r.taxCents = r.declaredTotalCents + r.discountCents)

/-- Fail-closed terminal decision of the 6-stage verified local data pipeline. -/
inductive PipelineDecision where
  | SkipDuplicateIdempotent
  | CommittedVerified
  | RoutedToHumanReview
  | RejectedInvalidSchema
  deriving DecidableEq, Repr

def PipelineDecision.name : PipelineDecision → String
  | .SkipDuplicateIdempotent => "skip_duplicate_idempotent"
  | .CommittedVerified       => "committed_verified"
  | .RoutedToHumanReview     => "routed_to_human_review"
  | .RejectedInvalidSchema   => "rejected_invalid_schema"

/-- Number of canonical vault records added by a pipeline decision (`1` iff committed). -/
def recordsAdded : PipelineDecision → Nat
  | .CommittedVerified => 1
  | _                  => 0

/-- Deterministic Stages 2–6 verifier for a single pipeline record:
    * Stage 2: SHA-256 deduplication (`alreadySeenHash = true` → `SkipDuplicateIdempotent`).
    * Stage 4/5a: Schema validity gate (`schemaValid = false` → `RejectedInvalidSchema`).
    * Stage 5b: Exact minor-unit conservation gate (mismatch → `RoutedToHumanReview`).
    * Stage 5c: Source-span provenance gate (`spanGrounded = false` → `RoutedToHumanReview`).
    * Stage 6: Atomic verified commit (`CommittedVerified`). -/
def evaluatePipelineRecord (r : PipelineRecord) : PipelineDecision :=
  if r.alreadySeenHash = true then
    .SkipDuplicateIdempotent
  else if r.schemaValid = false then
    .RejectedInvalidSchema
  else if r.lineItemsSumCents + r.taxCents ≠ r.declaredTotalCents + r.discountCents then
    .RoutedToHumanReview
  else if r.spanGrounded = false then
    .RoutedToHumanReview
  else
    .CommittedVerified

/-- Local encrypted vault ledger tracking committed document hashes and counts. -/
structure PipelineLedger where
  seenHashes : List Nat
  committedCount : Nat
  reviewQueueCount : Nat
  rejectedCount : Nat
  ambientEgressBytes : Nat
  deriving DecidableEq, Repr

def emptyPipelineLedger : PipelineLedger :=
  { seenHashes := []
    committedCount := 0
    reviewQueueCount := 0
    rejectedCount := 0
    ambientEgressBytes := 0 }

/-- Ingest one record into a `PipelineLedger`, honoring both ledger-tracked seen hashes
    and the record's own `alreadySeenHash` flag. Only verified commits insert the hash
    into `seenHashes` and increment `committedCount`. -/
def ingestPipelineRecord (ledger : PipelineLedger) (r : PipelineRecord) :
    PipelineDecision × PipelineLedger :=
  let seen := ledger.seenHashes.contains r.sourceHash || r.alreadySeenHash
  let dec := evaluatePipelineRecord { r with alreadySeenHash := seen }
  match dec with
  | .SkipDuplicateIdempotent =>
      (dec, ledger)
  | .CommittedVerified =>
      (dec, { ledger with
        seenHashes := r.sourceHash :: ledger.seenHashes
        committedCount := ledger.committedCount + 1 })
  | .RoutedToHumanReview =>
      (dec, { ledger with
        reviewQueueCount := ledger.reviewQueueCount + 1 })
  | .RejectedInvalidSchema =>
      (dec, { ledger with
        rejectedCount := ledger.rejectedCount + 1 })

/-- Fold a batch of records through `ingestPipelineRecord` sequentially. -/
def ingestPipelineBatch (ledger : PipelineLedger) : List PipelineRecord → PipelineLedger
  | []      => ledger
  | r :: rs => ingestPipelineBatch (ingestPipelineRecord ledger r).2 rs

/-- Golden-set regression harness evaluation for a candidate pipeline rule update. -/
structure GoldenRuleCandidate where
  goldenAccuracyBps : Nat
  minRequiredBps : Nat
  conservationFails : Nat
  deriving DecidableEq, Repr

/-- Rule update promotion gate: passes iff golden-set field accuracy meets or exceeds
    `minRequiredBps` AND zero golden cases fail exact minor-unit conservation. -/
def canPromotePipelineRule (g : GoldenRuleCandidate) : Bool :=
  decide (g.goldenAccuracyBps ≥ g.minRequiredBps ∧ g.conservationFails = 0)

/-! ### ETL1 Theorems -/

/-- Re-ingesting an already-hashed document (`alreadySeenHash = true`) ALWAYS returns
    `SkipDuplicateIdempotent` with `recordsAdded = 0`. -/
theorem duplicate_hash_always_idempotent_noop (r : PipelineRecord)
    (hSeen : r.alreadySeenHash = true) :
    evaluatePipelineRecord r = .SkipDuplicateIdempotent ∧
    recordsAdded (evaluatePipelineRecord r) = 0 := by
  unfold evaluatePipelineRecord
  simp [hSeen, recordsAdded]

/-- Any integer minor-unit conservation mismatch NEVER commits silently (`≠ CommittedVerified`,
    `recordsAdded = 0`), regardless of grounding, schema, or dedup state. -/
theorem conservation_mismatch_never_commits (r : PipelineRecord)
    (hMismatch : r.lineItemsSumCents + r.taxCents ≠ r.declaredTotalCents + r.discountCents) :
    evaluatePipelineRecord r ≠ .CommittedVerified ∧
    recordsAdded (evaluatePipelineRecord r) = 0 := by
  unfold evaluatePipelineRecord
  cases hSeen : r.alreadySeenHash with
  | true =>
      simp [recordsAdded]
  | false =>
      cases hSchema : r.schemaValid with
      | false =>
          simp [recordsAdded]
      | true =>
          simp [hMismatch, recordsAdded]

/-- For a fresh, schema-valid record, any minor-unit arithmetic conservation mismatch
    unconditionally routes to `RoutedToHumanReview` (never commits silently). -/
theorem conservation_mismatch_forces_human_review (r : PipelineRecord)
    (hFresh : r.alreadySeenHash = false)
    (hSchema : r.schemaValid = true)
    (hMismatch : r.lineItemsSumCents + r.taxCents ≠ r.declaredTotalCents + r.discountCents) :
    evaluatePipelineRecord r = .RoutedToHumanReview ∧
    evaluatePipelineRecord r ≠ .CommittedVerified ∧
    recordsAdded (evaluatePipelineRecord r) = 0 := by
  unfold evaluatePipelineRecord
  simp [hFresh, hSchema, hMismatch, recordsAdded]

/-- A fresh, schema-valid record whose extracted values are not grounded to a source
    span/crop (`spanGrounded = false`) ALWAYS routes to `RoutedToHumanReview`. -/
theorem ungrounded_span_forces_human_review (r : PipelineRecord)
    (hFresh : r.alreadySeenHash = false)
    (hSchema : r.schemaValid = true)
    (hUngrounded : r.spanGrounded = false) :
    evaluatePipelineRecord r = .RoutedToHumanReview ∧
    evaluatePipelineRecord r ≠ .CommittedVerified ∧
    recordsAdded (evaluatePipelineRecord r) = 0 := by
  unfold evaluatePipelineRecord
  simp only [hFresh, hSchema, hUngrounded, Bool.false_eq_true, Bool.true_eq_false, ↓reduceIte]
  split <;> simp [recordsAdded]

/-- A fresh record failing schema validation ALWAYS returns `RejectedInvalidSchema`
    with `recordsAdded = 0`. -/
theorem invalid_schema_rejected (r : PipelineRecord)
    (hFresh : r.alreadySeenHash = false)
    (hBadSchema : r.schemaValid = false) :
    evaluatePipelineRecord r = .RejectedInvalidSchema ∧
    recordsAdded (evaluatePipelineRecord r) = 0 := by
  unfold evaluatePipelineRecord
  simp [hFresh, hBadSchema, recordsAdded]

/-- Complete biconditional characterization of `CommittedVerified`. -/
theorem commit_iff_conservation_grounding_and_schema (r : PipelineRecord) :
    evaluatePipelineRecord r = .CommittedVerified ↔
      (r.alreadySeenHash = false ∧
       r.schemaValid = true ∧
       r.lineItemsSumCents + r.taxCents = r.declaredTotalCents + r.discountCents ∧
       r.spanGrounded = true) := by
  unfold evaluatePipelineRecord
  cases hSeen : r.alreadySeenHash with
  | true =>
      simp
  | false =>
      cases hSchema : r.schemaValid with
      | false =>
          simp
      | true =>
          by_cases hCons : r.lineItemsSumCents + r.taxCents = r.declaredTotalCents + r.discountCents
          · cases hGround : r.spanGrounded <;> simp [hCons]
          · simp [hCons]

/-- `CommittedVerified` strictly implies exact integer minor-unit conservation,
    source-span grounding, valid schema, and unseen source hash. -/
theorem commit_implies_conservation_grounding_and_schema (r : PipelineRecord)
    (hCommit : evaluatePipelineRecord r = .CommittedVerified) :
    r.lineItemsSumCents + r.taxCents = r.declaredTotalCents + r.discountCents ∧
    r.spanGrounded = true ∧
    r.schemaValid = true ∧
    r.alreadySeenHash = false := by
  have h := (commit_iff_conservation_grounding_and_schema r).mp hCommit
  exact ⟨h.2.2.1, h.2.2.2, h.2.1, h.1⟩

/-- Ledger-level replay idempotency: once a record `r` commits into `ledger`, re-ingesting
    `r` (even with `alreadySeenHash := false`) is ALWAYS an idempotent no-op
    (`SkipDuplicateIdempotent`, `recordsAdded = 0`, ledger completely unchanged). -/
theorem pipeline_replay_idempotent (ledger : PipelineLedger) (r : PipelineRecord)
    (hCommit : (ingestPipelineRecord ledger r).1 = .CommittedVerified) :
    let ledger1 := (ingestPipelineRecord ledger r).2
    let replay := ingestPipelineRecord ledger1 { r with alreadySeenHash := false }
    replay.1 = .SkipDuplicateIdempotent ∧
    recordsAdded replay.1 = 0 ∧
    replay.2 = ledger1 ∧
    replay.2.committedCount = ledger.committedCount + 1 := by
  dsimp only [ingestPipelineRecord] at hCommit ⊢
  cases hDec : evaluatePipelineRecord
      { r with alreadySeenHash := ledger.seenHashes.contains r.sourceHash || r.alreadySeenHash } with
  | SkipDuplicateIdempotent => rw [hDec] at hCommit; cases hCommit
  | RoutedToHumanReview     => rw [hDec] at hCommit; cases hCommit
  | RejectedInvalidSchema   => rw [hDec] at hCommit; cases hCommit
  | CommittedVerified       =>
      have hContains : (r.sourceHash :: ledger.seenHashes).contains r.sourceHash = true := by
        simp
      have hReplayEval :
          evaluatePipelineRecord
            { r with alreadySeenHash := (r.sourceHash :: ledger.seenHashes).contains r.sourceHash || false }
            = .SkipDuplicateIdempotent := by
        rw [hContains]
        exact (duplicate_hash_always_idempotent_noop _ rfl).1
      simp only [hReplayEval, recordsAdded]
      exact ⟨trivial, trivial, trivial, trivial⟩

/-- Local ETL batch ingestion preserves `ambientEgressBytes = 0` across any batch size. -/
theorem pipeline_batch_zero_egress (ledger : PipelineLedger) (batch : List PipelineRecord)
    (hZero : ledger.ambientEgressBytes = 0) :
    (ingestPipelineBatch ledger batch).ambientEgressBytes = 0 := by
  induction batch generalizing ledger with
  | nil =>
      simpa [ingestPipelineBatch] using hZero
  | cons r rs ih =>
      unfold ingestPipelineBatch
      apply ih
      dsimp only [ingestPipelineRecord]
      cases evaluatePipelineRecord
          { r with alreadySeenHash := ledger.seenHashes.contains r.sourceHash || r.alreadySeenHash } <;>
        exact hZero

/-- Updating a pipeline rule is promoted ONLY iff golden-set field accuracy meets or
    exceeds `minRequiredBps` AND zero golden cases fail conservation. -/
theorem golden_regression_gate_blocks_degraded_rule (g : GoldenRuleCandidate) :
    canPromotePipelineRule g = true ↔
      (g.goldenAccuracyBps ≥ g.minRequiredBps ∧ g.conservationFails = 0) := by
  unfold canPromotePipelineRule
  simp [decide_eq_true_eq]

/-- Any regression in golden-set field accuracy below `minRequiredBps` blocks promotion. -/
theorem golden_accuracy_drop_blocks_promotion (g : GoldenRuleCandidate)
    (hDrop : g.goldenAccuracyBps < g.minRequiredBps) :
    canPromotePipelineRule g = false := by
  cases hProm : canPromotePipelineRule g with
  | false => rfl
  | true =>
      have h := (golden_regression_gate_blocks_degraded_rule g).mp hProm
      omega

/-- Any single conservation failure on the golden set unconditionally blocks promotion. -/
theorem golden_conservation_failure_blocks_promotion (g : GoldenRuleCandidate)
    (hFail : g.conservationFails > 0) :
    canPromotePipelineRule g = false := by
  cases hProm : canPromotePipelineRule g with
  | false => rfl
  | true =>
      have h := (golden_regression_gate_blocks_degraded_rule g).mp hProm
      omega


/-! ## SPATIAL1 — Full-Pixel Adjustable Spatial Canvas Bounds -/

/-- Minimum wide-viewport logical width (`pt`/`dp`) allowing a dual-pane split. -/
def dualPaneThresholdWidth : Nat := 700

/-- Maximum chrome area share (`8%`) permitted when the floating Thumb Capsule is collapsed. -/
def collapsedChromeMaxPct : Nat := 8

/-- Maximum chrome area share (`2%`) permitted in collapsed `immersive_focus` mode. -/
def immersiveFocusChromeMaxPct : Nat := 2

/-- Minimum readable logical column width (`pt`/`dp`) inside dual-pane child containers. -/
def minReadablePaneCellWidth : Nat := 180

/-- 5 live adjustable spatial canvas modes (`sculpt_ui_surface`). -/
inductive SpatialMode where
  | fullBento
  | compactStack
  | splitCockpit
  | immersiveFocus
  | pipelineFlow
  deriving DecidableEq, Repr

def SpatialMode.name : SpatialMode → String
  | .fullBento      => "full_bento"
  | .compactStack   => "compact_stack"
  | .splitCockpit   => "split_cockpit"
  | .immersiveFocus => "immersive_focus"
  | .pipelineFlow   => "pipeline_flow"

/-- Pixel-area and local-container column budget for a spatial canvas surface or pane. -/
structure ViewportBudget where
  totalArea : Nat
  chromeArea : Nat
  contentArea : Nat
  mode : SpatialMode
  chromeCollapsed : Bool
  columns : Nat
  containerWidth : Nat
  deriving DecidableEq, Repr

/-- Canonical local-container column ceiling matching `ViewportClass::from_width` in Rust:
    * `< 390`  → `1` col (Compact)
    * `390..599` → `2` cols (Flagship)
    * `600..839` → `3` cols (Foldable)
    * `>= 840` → `4` cols (Tablet / Desktop) -/
def maxColumnsForContainerWidth (containerWidth : Nat) : Nat :=
  if containerWidth < 390 then 1
  else if containerWidth < 600 then 2
  else if containerWidth < 840 then 3
  else 4

/-- Resolve a pane's effective column count strictly from its own local `containerWidth`
    and active `SpatialMode` (never from an enclosing parent viewport width). -/
def resolvePaneColumns (mode : SpatialMode) (containerWidth requestedCols : Nat) : Nat :=
  match mode with
  | .compactStack   => 1
  | .immersiveFocus => 1
  | .fullBento | .splitCockpit | .pipelineFlow =>
      max 1 (min requestedCols (maxColumnsForContainerWidth containerWidth))

/-- Compute effective chrome pixel area respecting collapsed capsule (`<= 8%`) and
    immersive focus (`<= 2%`) pixel-preservation caps. -/
def effectiveChromeArea (totalArea rawChromeArea : Nat) (mode : SpatialMode)
    (chromeCollapsed : Bool) : Nat :=
  if chromeCollapsed = true then
    match mode with
    | .immersiveFocus => min rawChromeArea ((totalArea * immersiveFocusChromeMaxPct) / 100)
    | _               => min rawChromeArea ((totalArea * collapsedChromeMaxPct) / 100)
  else
    min rawChromeArea totalArea

/-- Construct a well-formed `ViewportBudget` for a spatial surface or child pane. -/
def buildViewportBudget
    (viewportWidth viewportHeight rawChromeArea : Nat)
    (mode : SpatialMode)
    (chromeCollapsed : Bool)
    (containerWidth requestedCols : Nat) : ViewportBudget :=
  let total := viewportWidth * viewportHeight
  let chrome := effectiveChromeArea total rawChromeArea mode chromeCollapsed
  { totalArea := total
    chromeArea := chrome
    contentArea := total - chrome
    mode := mode
    chromeCollapsed := chromeCollapsed
    columns := resolvePaneColumns mode containerWidth requestedCols
    containerWidth := containerWidth }

/-- Predicate checking whether a viewport is wide enough (`>= 700`) for a dual-pane split. -/
def canSplitDualPane (viewportWidth : Nat) : Bool :=
  decide (viewportWidth ≥ dualPaneThresholdWidth)

/-- Clamp a dual-pane left-pane ratio percentage into `[30, 70]` so neither pane collapses. -/
def clampSplitRatioPct (ratioPct : Nat) : Nat :=
  max 30 (min ratioPct 70)

/-- Dual-pane split result pairing left and right child `ViewportBudget`s. -/
structure DualPaneSplit where
  viewportWidth : Nat
  viewportHeight : Nat
  dividerWidth : Nat
  leftRatioPct : Nat
  leftBudget : ViewportBudget
  rightBudget : ViewportBudget
  deriving DecidableEq, Repr

/-- Split a wide viewport (`>= 700`) into two side-by-side panes, resolving each child
    pane's columns strictly against its OWN local `containerWidth` (`leftW`, `rightW`)
    rather than `viewportWidth` — formally closing `RUST-LAYOUT-001`. -/
def splitDualPane
    (viewportWidth viewportHeight dividerWidth leftRatioPct : Nat)
    (chromeCollapsed : Bool)
    (rawChromeArea leftReqCols rightReqCols : Nat) : DualPaneSplit :=
  let usableW := viewportWidth - dividerWidth
  let ratio := clampSplitRatioPct leftRatioPct
  let leftW := (usableW * ratio) / 100
  let rightW := usableW - leftW
  let leftB := buildViewportBudget leftW viewportHeight rawChromeArea .splitCockpit
    chromeCollapsed leftW leftReqCols
  let rightB := buildViewportBudget rightW viewportHeight rawChromeArea .splitCockpit
    chromeCollapsed rightW rightReqCols
  { viewportWidth := viewportWidth
    viewportHeight := viewportHeight
    dividerWidth := dividerWidth
    leftRatioPct := ratio
    leftBudget := leftB
    rightBudget := rightB }

/-! ### SPATIAL1 Theorems -/

/-- `maxColumnsForContainerWidth` is always in `[1, 4]`. -/
theorem maxColumnsForContainerWidth_bounds (w : Nat) :
    1 ≤ maxColumnsForContainerWidth w ∧ maxColumnsForContainerWidth w ≤ 4 := by
  unfold maxColumnsForContainerWidth
  split
  · omega
  · split
    · omega
    · split <;> omega

/-- `maxColumnsForContainerWidth` is monotonically non-decreasing in container width. -/
theorem maxColumnsForContainerWidth_mono {w1 w2 : Nat} (h : w1 ≤ w2) :
    maxColumnsForContainerWidth w1 ≤ maxColumnsForContainerWidth w2 := by
  unfold maxColumnsForContainerWidth
  split
  · split
    · omega
    · split
      · omega
      · split <;> omega
  · split
    · split
      · omega
      · split
        · omega
        · split <;> omega
    · split
      · split
        · omega
        · split
          · omega
          · split <;> omega
      · split
        · omega
        · split
          · omega
          · split <;> omega

/-- `resolvePaneColumns` ALWAYS lies in `[1, maxColumnsForContainerWidth containerWidth]`. -/
theorem resolvePaneColumns_bounds (mode : SpatialMode) (containerWidth requestedCols : Nat) :
    1 ≤ resolvePaneColumns mode containerWidth requestedCols ∧
    resolvePaneColumns mode containerWidth requestedCols ≤
      maxColumnsForContainerWidth containerWidth := by
  have hMax := maxColumnsForContainerWidth_bounds containerWidth
  cases mode <;> dsimp only [resolvePaneColumns] <;> omega

/-- `compact_stack` ALWAYS enforces a single column (`1`). -/
theorem compact_stack_always_single_column (w reqCols : Nat) :
    resolvePaneColumns .compactStack w reqCols = 1 := rfl

/-- `immersive_focus` ALWAYS enforces a single column (`1`). -/
theorem immersive_focus_always_single_column (w reqCols : Nat) :
    resolvePaneColumns .immersiveFocus w reqCols = 1 := rfl

/-- Core pixel-preservation invariant: when the floating Thumb Capsule is collapsed
    (`chromeCollapsed = true`) and `chromeArea * 100 ≤ totalArea * 8`, usable
    `contentArea * 100 ≥ totalArea * 92`. -/
theorem collapsed_capsule_preserves_92pct_pixels (b : ViewportBudget)
    (hPart : b.contentArea = b.totalArea - b.chromeArea)
    (_hCollapsed : b.chromeCollapsed = true)
    (hChromeCap : b.chromeArea * 100 ≤ b.totalArea * 8) :
    b.contentArea * 100 ≥ b.totalArea * 92 := by
  omega

/-- Constructive guarantee: `buildViewportBudget` with `chromeCollapsed = true`
    ALWAYS caps chrome at `<= 8%` and preserves `>= 92%` usable content pixels
    for every viewport dimension and raw chrome request. -/
theorem buildViewportBudget_collapsed_preserves_92pct
    (viewportWidth viewportHeight rawChromeArea : Nat)
    (mode : SpatialMode)
    (containerWidth requestedCols : Nat) :
    let b := buildViewportBudget viewportWidth viewportHeight rawChromeArea
      mode true containerWidth requestedCols
    b.chromeArea * 100 ≤ b.totalArea * 8 ∧
    b.contentArea * 100 ≥ b.totalArea * 92 := by
  dsimp only [buildViewportBudget, effectiveChromeArea,
              collapsedChromeMaxPct, immersiveFocusChromeMaxPct]
  generalize viewportWidth * viewportHeight = total
  cases mode <;> simp only [↓reduceIte] <;> omega

/-- Constructive guarantee for `immersive_focus`: when collapsed, chrome is capped
    at `<= 2%` and usable content preserves `>= 98%` of viewport pixels. -/
theorem immersive_focus_preserves_98pct_pixels
    (viewportWidth viewportHeight rawChromeArea containerWidth requestedCols : Nat) :
    let b := buildViewportBudget viewportWidth viewportHeight rawChromeArea
      .immersiveFocus true containerWidth requestedCols
    b.chromeArea * 100 ≤ b.totalArea * 2 ∧
    b.contentArea * 100 ≥ b.totalArea * 98 ∧
    b.columns = 1 := by
  dsimp only [buildViewportBudget, effectiveChromeArea,
              immersiveFocusChromeMaxPct, resolvePaneColumns]
  generalize viewportWidth * viewportHeight = total
  simp only [↓reduceIte]
  exact ⟨by omega, by omega, trivial⟩

/-- Viewports narrower than `700` cannot enter dual-pane split mode. -/
theorem dual_pane_requires_wide_viewport (viewportWidth : Nat) :
    canSplitDualPane viewportWidth = true ↔ viewportWidth ≥ 700 := by
  unfold canSplitDualPane dualPaneThresholdWidth
  simp [decide_eq_true_eq]

/-- `RUST-LAYOUT-001` formally closed: splitting ANY wide viewport (`>= 700`) never
    assigns more columns to either child pane than that pane's own local
    `containerWidth` supports (and each pane stays within `[1, localMax]` and
    `<= outerViewportMax`). -/
theorem dual_pane_columns_bounded_by_local_container
    (viewportWidth viewportHeight dividerWidth leftRatioPct : Nat)
    (chromeCollapsed : Bool)
    (rawChromeArea leftReqCols rightReqCols : Nat)
    (_hWide : viewportWidth ≥ dualPaneThresholdWidth) :
    let sp := splitDualPane viewportWidth viewportHeight dividerWidth leftRatioPct
      chromeCollapsed rawChromeArea leftReqCols rightReqCols
    1 ≤ sp.leftBudget.columns ∧
    sp.leftBudget.columns ≤ maxColumnsForContainerWidth sp.leftBudget.containerWidth ∧
    sp.leftBudget.columns ≤ maxColumnsForContainerWidth viewportWidth ∧
    1 ≤ sp.rightBudget.columns ∧
    sp.rightBudget.columns ≤ maxColumnsForContainerWidth sp.rightBudget.containerWidth ∧
    sp.rightBudget.columns ≤ maxColumnsForContainerWidth viewportWidth := by
  dsimp only [splitDualPane, buildViewportBudget]
  let usableW := viewportWidth - dividerWidth
  let ratio := clampSplitRatioPct leftRatioPct
  let leftW := (usableW * ratio) / 100
  let rightW := usableW - leftW
  have hRatio : 30 ≤ ratio ∧ ratio ≤ 70 := by
    dsimp only [ratio, clampSplitRatioPct]; omega
  have hLeftLeVp : leftW ≤ viewportWidth := by
    have h1 : usableW * ratio ≤ usableW * 100 := Nat.mul_le_mul_left usableW (by omega)
    have h2 : leftW ≤ usableW := Nat.div_le_of_le_mul (by omega)
    omega
  have hRightLeVp : rightW ≤ viewportWidth := by omega
  have hL := resolvePaneColumns_bounds .splitCockpit leftW leftReqCols
  have hR := resolvePaneColumns_bounds .splitCockpit rightW rightReqCols
  have hLMono := maxColumnsForContainerWidth_mono hLeftLeVp
  have hRMono := maxColumnsForContainerWidth_mono hRightLeVp
  exact ⟨hL.1, hL.2, Nat.le_trans hL.2 hLMono, hR.1, hR.2, Nat.le_trans hR.2 hRMono⟩

/-- Exact horizontal conservation across a dual-pane split: left width + right width +
    divider width equals `viewportWidth` whenever `dividerWidth ≤ viewportWidth`. -/
theorem dual_pane_pane_widths_sum_to_viewport
    (viewportWidth viewportHeight dividerWidth leftRatioPct : Nat)
    (chromeCollapsed : Bool)
    (rawChromeArea leftReqCols rightReqCols : Nat)
    (hDiv : dividerWidth ≤ viewportWidth) :
    let sp := splitDualPane viewportWidth viewportHeight dividerWidth leftRatioPct
      chromeCollapsed rawChromeArea leftReqCols rightReqCols
    sp.leftBudget.containerWidth + sp.rightBudget.containerWidth + dividerWidth = viewportWidth := by
  dsimp only [splitDualPane, buildViewportBudget]
  let usableW := viewportWidth - dividerWidth
  let ratio := clampSplitRatioPct leftRatioPct
  have hRatio : ratio ≤ 70 := by dsimp only [ratio, clampSplitRatioPct]; omega
  have hMul : usableW * ratio ≤ usableW * 100 := Nat.mul_le_mul_left usableW (by omega)
  have hLeftLeUsable : (usableW * ratio) / 100 ≤ usableW := Nat.div_le_of_le_mul (by omega)
  dsimp only [usableW, ratio] at hLeftLeUsable
  omega

private theorem cell_width_ge_180_of_le_max_cols (w cols : Nat)
    (hW : w ≥ minReadablePaneCellWidth)
    (hPos : 1 ≤ cols)
    (hLe : cols ≤ maxColumnsForContainerWidth w) :
    w / cols ≥ minReadablePaneCellWidth := by
  unfold maxColumnsForContainerWidth at hLe
  unfold minReadablePaneCellWidth at hW ⊢
  split at hLe
  · have hEq : cols = 1 := by omega
    rw [hEq, Nat.div_one]; exact hW
  · split at hLe
    · have hCases : cols = 1 ∨ cols = 2 := by omega
      rcases hCases with rfl | rfl <;> omega
    · split at hLe
      · have hCases : cols = 1 ∨ cols = 2 ∨ cols = 3 := by omega
        rcases hCases with rfl | rfl | rfl <;> omega
      · have hCases : cols = 1 ∨ cols = 2 ∨ cols = 3 ∨ cols = 4 := by omega
        rcases hCases with rfl | rfl | rfl | rfl <;> omega

/-- Readability floor across ANY dual-pane split of a wide viewport (`>= 700`) with
    divider `<= 32`: every assigned column in BOTH left and right child panes has
    width `>= 180 pt/dp` — proving `RUST-LAYOUT-001` prevents crushed narrow cards. -/
theorem dual_pane_cell_width_meets_readability_floor
    (viewportWidth viewportHeight dividerWidth leftRatioPct : Nat)
    (chromeCollapsed : Bool)
    (rawChromeArea leftReqCols rightReqCols : Nat)
    (hWide : viewportWidth ≥ dualPaneThresholdWidth)
    (hDiv : dividerWidth ≤ 32) :
    let sp := splitDualPane viewportWidth viewportHeight dividerWidth leftRatioPct
      chromeCollapsed rawChromeArea leftReqCols rightReqCols
    sp.leftBudget.containerWidth / sp.leftBudget.columns ≥ minReadablePaneCellWidth ∧
    sp.rightBudget.containerWidth / sp.rightBudget.columns ≥ minReadablePaneCellWidth := by
  have hCols := dual_pane_columns_bounded_by_local_container
    viewportWidth viewportHeight dividerWidth leftRatioPct
    chromeCollapsed rawChromeArea leftReqCols rightReqCols hWide
  dsimp only [splitDualPane, buildViewportBudget] at hCols ⊢
  let usableW := viewportWidth - dividerWidth
  let ratio := clampSplitRatioPct leftRatioPct
  let leftW := (usableW * ratio) / 100
  let rightW := usableW - leftW
  have hUsable : usableW ≥ 668 := by
    dsimp only [usableW]; unfold dualPaneThresholdWidth at hWide; omega
  have hRatio : 30 ≤ ratio ∧ ratio ≤ 70 := by
    dsimp only [ratio, clampSplitRatioPct]; omega
  have hLeftGe : leftW ≥ minReadablePaneCellWidth := by
    have hProd : usableW * ratio ≥ 668 * 30 := Nat.mul_le_mul hUsable hRatio.1
    unfold minReadablePaneCellWidth
    dsimp only [leftW]
    omega
  have hRightGe : rightW ≥ minReadablePaneCellWidth := by
    have hProd : usableW * ratio ≤ usableW * 70 := Nat.mul_le_mul_left usableW hRatio.2
    have hLeftLe : leftW ≤ (usableW * 70) / 100 := Nat.div_le_div_right hProd
    unfold minReadablePaneCellWidth
    dsimp only [rightW]
    omega
  exact ⟨cell_width_ge_180_of_le_max_cols leftW _ hLeftGe hCols.1 hCols.2.1,
         cell_width_ge_180_of_le_max_cols rightW _ hRightGe hCols.2.2.2.1 hCols.2.2.2.2.1⟩

/-- Concrete regression closure witness for `RUST-LAYOUT-001`: splitting a `1024px`
    tablet (`maxCols = 4`) at `35/65` with a `16px` divider clamps the `352px` left
    pane strictly to `1` column and the `656px` right pane strictly to `3` columns,
    never inheriting the parent viewport's `4`-column ceiling. -/
theorem rust_layout_001_tablet_35_65_closed :
    let sp := splitDualPane 1024 768 16 35 true 40000 4 4
    sp.leftBudget.containerWidth = 352 ∧
    sp.leftBudget.columns = 1 ∧
    sp.rightBudget.containerWidth = 656 ∧
    sp.rightBudget.columns = 3 ∧
    sp.leftBudget.columns < maxColumnsForContainerWidth 1024 ∧
    sp.rightBudget.columns < maxColumnsForContainerWidth 1024 := by
  decide


/-! ## `#eval` JSON Conformance Table Export (`heartbeat_pipeline_soundness_table.json`) -/

def q (s : String) : String := "\"" ++ s ++ "\""
def row (cells : List String) : String := "[" ++ ",".intercalate (cells.map q) ++ "]"

-- HB1 conformance fixtures (15 rows)
def hbCases : List (String × HeartbeatContext) :=
  [ ( "prefilter_no_delta_zero_tokens"
    , { inActiveHours := true, thermalState := 0, batteryPct := 80, pluggedIn := false,
        prefilterDeltaDetected := false, taintPresent := false,
        requestedLevel := .L1SafeTransform, liveHumanBiometricApproved := false,
        llmTokenCap := 256 } )
  , ( "prefilter_no_delta_l3_silent"
    , { inActiveHours := true, thermalState := 0, batteryPct := 80, pluggedIn := false,
        prefilterDeltaDetected := false, taintPresent := false,
        requestedLevel := .L3IrreversibleOrValue, liveHumanBiometricApproved := false,
        llmTokenCap := 256 } )
  , ( "prefilter_no_delta_taint_silent"
    , { inActiveHours := true, thermalState := 0, batteryPct := 80, pluggedIn := false,
        prefilterDeltaDetected := false, taintPresent := true,
        requestedLevel := .L1SafeTransform, liveHumanBiometricApproved := false,
        llmTokenCap := 256 } )
  , ( "thermal_serious_3_defers_tick"
    , { inActiveHours := true, thermalState := 3, batteryPct := 85, pluggedIn := false,
        prefilterDeltaDetected := true, taintPresent := false,
        requestedLevel := .L1SafeTransform, liveHumanBiometricApproved := false,
        llmTokenCap := 256 } )
  , ( "thermal_critical_4_defers_even_plugged"
    , { inActiveHours := true, thermalState := 4, batteryPct := 100, pluggedIn := true,
        prefilterDeltaDetected := true, taintPresent := false,
        requestedLevel := .L2ProposeCard, liveHumanBiometricApproved := false,
        llmTokenCap := 256 } )
  , ( "low_battery_14pct_unplugged_defers"
    , { inActiveHours := true, thermalState := 0, batteryPct := 14, pluggedIn := false,
        prefilterDeltaDetected := true, taintPresent := false,
        requestedLevel := .L1SafeTransform, liveHumanBiometricApproved := false,
        llmTokenCap := 256 } )
  , ( "low_battery_14pct_plugged_in_allowed"
    , { inActiveHours := true, thermalState := 0, batteryPct := 14, pluggedIn := true,
        prefilterDeltaDetected := true, taintPresent := false,
        requestedLevel := .L1SafeTransform, liveHumanBiometricApproved := false,
        llmTokenCap := 256 } )
  , ( "battery_boundary_15pct_unplugged_allowed"
    , { inActiveHours := true, thermalState := 1, batteryPct := 15, pluggedIn := false,
        prefilterDeltaDetected := true, taintPresent := false,
        requestedLevel := .L1SafeTransform, liveHumanBiometricApproved := false,
        llmTokenCap := 128 } )
  , ( "headless_l3_wallet_sign_blocked"
    , { inActiveHours := true, thermalState := 0, batteryPct := 90, pluggedIn := false,
        prefilterDeltaDetected := true, taintPresent := false,
        requestedLevel := .L3IrreversibleOrValue, liveHumanBiometricApproved := false,
        llmTokenCap := 256 } )
  , ( "tainted_ocr_blocks_l1_mutation"
    , { inActiveHours := true, thermalState := 0, batteryPct := 90, pluggedIn := false,
        prefilterDeltaDetected := true, taintPresent := true,
        requestedLevel := .L1SafeTransform, liveHumanBiometricApproved := false,
        llmTokenCap := 256 } )
  , ( "tainted_input_blocks_even_biometric_l3"
    , { inActiveHours := true, thermalState := 0, batteryPct := 90, pluggedIn := false,
        prefilterDeltaDetected := true, taintPresent := true,
        requestedLevel := .L3IrreversibleOrValue, liveHumanBiometricApproved := true,
        llmTokenCap := 256 } )
  , ( "tainted_input_allows_l2_review_card"
    , { inActiveHours := true, thermalState := 0, batteryPct := 90, pluggedIn := false,
        prefilterDeltaDetected := true, taintPresent := true,
        requestedLevel := .L2ProposeCard, liveHumanBiometricApproved := false,
        llmTokenCap := 512 } )
  , ( "quiet_hours_defers_l2_silently"
    , { inActiveHours := false, thermalState := 0, batteryPct := 90, pluggedIn := false,
        prefilterDeltaDetected := true, taintPresent := false,
        requestedLevel := .L2ProposeCard, liveHumanBiometricApproved := false,
        llmTokenCap := 256 } )
  , ( "l0_observe_active_delta_silent_zero_tokens"
    , { inActiveHours := true, thermalState := 0, batteryPct := 80, pluggedIn := false,
        prefilterDeltaDetected := true, taintPresent := false,
        requestedLevel := .L0Observe, liveHumanBiometricApproved := false,
        llmTokenCap := 256 } )
  , ( "live_biometric_untainted_l3_executes_zero_egress"
    , { inActiveHours := true, thermalState := 0, batteryPct := 90, pluggedIn := false,
        prefilterDeltaDetected := true, taintPresent := false,
        requestedLevel := .L3IrreversibleOrValue, liveHumanBiometricApproved := true,
        llmTokenCap := 256 } ) ]

def hbRows : List String :=
  hbCases.map fun (cid, ctx) =>
    let r := evaluateHeartbeat ctx
    row [ "hb1_sovereign_heartbeat"
        , cid
        , "active=" ++ toString ctx.inActiveHours ++
          "|th=" ++ toString ctx.thermalState ++
          "|bat=" ++ toString ctx.batteryPct ++
          "|plug=" ++ toString ctx.pluggedIn ++
          "|delta=" ++ toString ctx.prefilterDeltaDetected ++
          "|taint=" ++ toString ctx.taintPresent ++
          "|lvl=" ++ ctx.requestedLevel.name ++
          "|bio=" ++ toString ctx.liveHumanBiometricApproved ++
          "|cap=" ++ toString ctx.llmTokenCap
        , "outcome=" ++ r.outcome.name ++
          "|llm_tokens=" ++ toString r.llmTokensUsed ++
          "|egress=" ++ toString r.ambientEgressBytes ++
          "|mutated=" ++ toString r.mutatedLocalState ++
          "|l3_exec=" ++ toString r.executedL3 ]

-- ETL1 conformance fixtures (14 rows: 8 single-record + 2 ledger replay/batch + 4 golden gate)
def recValidSimple : PipelineRecord :=
  { sourceHash := 0xA101, lineItemsSumCents := 1850, taxCents := 150,
    discountCents := 0, declaredTotalCents := 2000,
    spanGrounded := true, schemaValid := true, alreadySeenHash := false }

def recValidWithDiscount : PipelineRecord :=
  { sourceHash := 0xA102, lineItemsSumCents := 2500, taxCents := 200,
    discountCents := 300, declaredTotalCents := 2400,
    spanGrounded := true, schemaValid := true, alreadySeenHash := false }

def recMismatchOneCent : PipelineRecord :=
  { sourceHash := 0xA103, lineItemsSumCents := 1850, taxCents := 150,
    discountCents := 0, declaredTotalCents := 2001,
    spanGrounded := true, schemaValid := true, alreadySeenHash := false }

def recMismatchDiscount : PipelineRecord :=
  { sourceHash := 0xA104, lineItemsSumCents := 2500, taxCents := 200,
    discountCents := 500, declaredTotalCents := 2400,
    spanGrounded := true, schemaValid := true, alreadySeenHash := false }

def recUngrounded : PipelineRecord :=
  { sourceHash := 0xA105, lineItemsSumCents := 1000, taxCents := 80,
    discountCents := 0, declaredTotalCents := 1080,
    spanGrounded := false, schemaValid := true, alreadySeenHash := false }

def recInvalidSchema : PipelineRecord :=
  { sourceHash := 0xA106, lineItemsSumCents := 1000, taxCents := 80,
    discountCents := 0, declaredTotalCents := 1080,
    spanGrounded := true, schemaValid := false, alreadySeenHash := false }

def recDuplicateValid : PipelineRecord :=
  { recValidSimple with alreadySeenHash := true }

def recDuplicateCorrupt : PipelineRecord :=
  { recMismatchOneCent with schemaValid := false, spanGrounded := false, alreadySeenHash := true }

def etlSingleCases : List (String × PipelineRecord) :=
  [ ("valid_receipt_exact_conservation_commits", recValidSimple)
  , ("valid_receipt_with_discount_commits", recValidWithDiscount)
  , ("conservation_mismatch_1cent_routes_review", recMismatchOneCent)
  , ("conservation_mismatch_discount_routes_review", recMismatchDiscount)
  , ("ungrounded_span_routes_review", recUngrounded)
  , ("invalid_schema_rejected", recInvalidSchema)
  , ("duplicate_hash_valid_idempotent_noop", recDuplicateValid)
  , ("duplicate_hash_corrupt_idempotent_noop", recDuplicateCorrupt) ]

def goldenCases : List (String × GoldenRuleCandidate) :=
  [ ("golden_gate_pass_9950bps_zero_fails",
      { goldenAccuracyBps := 9950, minRequiredBps := 9500, conservationFails := 0 })
  , ("golden_gate_boundary_exact_floor_9500bps",
      { goldenAccuracyBps := 9500, minRequiredBps := 9500, conservationFails := 0 })
  , ("golden_gate_block_accuracy_drop_9499bps",
      { goldenAccuracyBps := 9499, minRequiredBps := 9500, conservationFails := 0 })
  , ("golden_gate_block_conservation_failure",
      { goldenAccuracyBps := 10000, minRequiredBps := 9500, conservationFails := 1 }) ]

def etlRows : List String :=
  let singleRows := etlSingleCases.map fun (cid, r) =>
    let dec := evaluatePipelineRecord r
    row [ "etl1_verified_data_pipeline"
        , cid
        , "items=" ++ toString r.lineItemsSumCents ++
          "|tax=" ++ toString r.taxCents ++
          "|disc=" ++ toString r.discountCents ++
          "|total=" ++ toString r.declaredTotalCents ++
          "|cons=" ++ toString (conservationHolds r) ++
          "|ground=" ++ toString r.spanGrounded ++
          "|schema=" ++ toString r.schemaValid ++
          "|seen=" ++ toString r.alreadySeenHash
        , "decision=" ++ dec.name ++
          "|records_added=" ++ toString (recordsAdded dec) ++
          "|egress=0" ]
  let (d1, l1) := ingestPipelineRecord emptyPipelineLedger recValidSimple
  let (d2, l2) := ingestPipelineRecord l1 recValidSimple
  let replayRow :=
    row [ "etl1_verified_data_pipeline"
        , "ledger_commit_then_replay_idempotent"
        , "hash=0xA101|replays=1"
        , "first=" ++ d1.name ++
          "|second=" ++ d2.name ++
          "|committed=" ++ toString l2.committedCount ++
          "|replay_added=" ++ toString (recordsAdded d2) ++
          "|egress=" ++ toString l2.ambientEgressBytes ]
  let batchLedger := ingestPipelineBatch emptyPipelineLedger
    [recValidSimple, recValidSimple, recMismatchOneCent, recInvalidSchema]
  let batchRow :=
    row [ "etl1_verified_data_pipeline"
        , "ledger_mixed_batch_conservation_audit"
        , "batch_len=4|valid=1|dup=1|mismatch=1|bad_schema=1"
        , "committed=" ++ toString batchLedger.committedCount ++
          "|review=" ++ toString batchLedger.reviewQueueCount ++
          "|rejected=" ++ toString batchLedger.rejectedCount ++
          "|egress=" ++ toString batchLedger.ambientEgressBytes ]
  let goldenRows := goldenCases.map fun (cid, g) =>
    row [ "etl1_verified_data_pipeline"
        , cid
        , "acc_bps=" ++ toString g.goldenAccuracyBps ++
          "|min_bps=" ++ toString g.minRequiredBps ++
          "|cons_fails=" ++ toString g.conservationFails
        , "promoted=" ++ toString (canPromotePipelineRule g) ]
  singleRows ++ [replayRow, batchRow] ++ goldenRows

-- SPATIAL1 conformance fixtures (11 rows: 5 single-surface + 5 dual-pane + 1 narrow reject)
def spatialSurfaceRow
    (cid : String) (vw vh rawChrome : Nat) (mode : SpatialMode)
    (collapsed : Bool) (reqCols : Nat) : String :=
  let b := buildViewportBudget vw vh rawChrome mode collapsed vw reqCols
  let pctOk92 := decide (b.contentArea * 100 ≥ b.totalArea * 92)
  let pctOk98 := decide (b.contentArea * 100 ≥ b.totalArea * 98)
  row [ "spatial1_full_pixel_canvas"
      , cid
      , "vw=" ++ toString vw ++
        "|vh=" ++ toString vh ++
        "|mode=" ++ mode.name ++
        "|collapsed=" ++ toString collapsed ++
        "|raw_chrome=" ++ toString rawChrome ++
        "|req_cols=" ++ toString reqCols
      , "total=" ++ toString b.totalArea ++
        "|chrome=" ++ toString b.chromeArea ++
        "|content=" ++ toString b.contentArea ++
        "|ge92pct=" ++ toString pctOk92 ++
        "|ge98pct=" ++ toString pctOk98 ++
        "|cols=" ++ toString b.columns ]

def dualPaneRow
    (cid : String) (vw vh divW ratioPct : Nat) (collapsed : Bool)
    (rawChrome leftReq rightReq : Nat) : String :=
  let sp := splitDualPane vw vh divW ratioPct collapsed rawChrome leftReq rightReq
  let leftCellW := sp.leftBudget.containerWidth / sp.leftBudget.columns
  let rightCellW := sp.rightBudget.containerWidth / sp.rightBudget.columns
  let localBounded :=
    decide (sp.leftBudget.columns ≤ maxColumnsForContainerWidth sp.leftBudget.containerWidth ∧
            sp.rightBudget.columns ≤ maxColumnsForContainerWidth sp.rightBudget.containerWidth)
  let readable :=
    decide (leftCellW ≥ minReadablePaneCellWidth ∧ rightCellW ≥ minReadablePaneCellWidth)
  row [ "spatial1_full_pixel_canvas"
      , cid
      , "vw=" ++ toString vw ++
        "|vh=" ++ toString vh ++
        "|div=" ++ toString divW ++
        "|ratio=" ++ toString ratioPct ++
        "|collapsed=" ++ toString collapsed ++
        "|req=" ++ toString leftReq ++ "/" ++ toString rightReq
      , "left_w=" ++ toString sp.leftBudget.containerWidth ++
        "|left_cols=" ++ toString sp.leftBudget.columns ++
        "|right_w=" ++ toString sp.rightBudget.containerWidth ++
        "|right_cols=" ++ toString sp.rightBudget.columns ++
        "|local_bounded=" ++ toString localBounded ++
        "|readable_ge180=" ++ toString readable ]

def spatialRows : List String :=
  [ spatialSurfaceRow "iphone_se_375x667_collapsed_capsule_92pct"
      375 667 25000 .compactStack true 2
  , spatialSurfaceRow "iphone_16_pro_393x852_collapsed_bento_92pct"
      393 852 50000 .fullBento true 4
  , spatialSurfaceRow "iphone_16_pro_393x852_immersive_focus_98pct"
      393 852 50000 .immersiveFocus true 4
  , spatialSurfaceRow "ipad_pro_1024x768_collapsed_bento_4cols"
      1024 768 90000 .fullBento true 4
  , spatialSurfaceRow "ipad_pro_1024x768_expanded_chrome_budget"
      1024 768 180000 .fullBento false 4
  , dualPaneRow "dual_pane_700px_boundary_50_50_split"
      700 800 16 50 true 40000 4 4
  , dualPaneRow "dual_pane_840px_foldable_40_60_split"
      840 900 16 40 true 40000 4 4
  , dualPaneRow "dual_pane_1024px_tablet_35_65_rust_layout_001"
      1024 768 16 35 true 40000 4 4
  , dualPaneRow "dual_pane_1024px_tablet_50_50_split"
      1024 768 16 50 true 40000 4 4
  , dualPaneRow "dual_pane_1440px_desktop_30_70_split"
      1440 900 16 30 true 60000 4 4
  , row [ "spatial1_full_pixel_canvas"
        , "dual_pane_narrow_699px_disallowed"
        , "vw=699|threshold=700"
        , "can_split=" ++ toString (canSplitDualPane 699) ++
          "|fallback_mode=" ++ SpatialMode.compactStack.name ++
          "|cols=" ++ toString (resolvePaneColumns .compactStack 699 4) ] ]

def exportTable : String :=
  "[" ++
    ",".intercalate (hbRows ++ etlRows ++ spatialRows) ++
  "]"

end HeartbeatAndPipelineSoundness

#eval HeartbeatAndPipelineSoundness.exportTable
