/-
  selfware mobile 4-Gear builder self-evolution & 1-click chip FSM —
  formal model, core Lean 4 only (no Mathlib).
  Check with: `lean BuilderSelfEvolutionBounds.lean` (scripts/check_formal.sh
  does, and compares the exported table with
  formal/builder_self_evolution_table.json).

  Code modelled: `crates/selfware-mobile/src/app_archetype_catalog.rs`
  (`OneClickNextStepSuggestion`, `SculptSession`, `apply_one_click_suggestion`,
  Stage 1–3 headless UI oracle), extending Selfware's `EvolutionBounds.lean`
  FSM methodology to the 4-Gear mobile studio lifecycle.

  What is proved (0 escape hatches):
  * BE1 Zero silent behavioral mutation (`behavioral_signal_never_mutates_directly`,
        `proposal_pending_requires_user_confirm`): `usageSignal` from
        `liveCanvas` ONLY enters `proposalPending` without mutating live UI
        version; applying a behavioral proposal requires explicit
        `userConfirmProposal`.
  * BE2 Zero-duplicate 1-click chip refresh (`applied_chip_not_repeated`,
        `refreshChips_length_four`): applying any chip `c` removes `c` from the
        immediate refreshed 4-chip rail (`c ∉ refreshChips (applyChip r c)`).
  * BE3 3-stage oracle-gated live swap (`live_swap_requires_all_three_stages`,
        `oracle_fail_routes_repair_or_rollback`, `repair_loop_bounded`):
        entering `liveCanvas` from `verifyingOracle` requires
        `stage1 ∧ stage2 ∧ stage3 = true`; failure routes strictly to
        `autoRepairing` (bounded by `fuel`) or `rollingBack`.
  * BE4 Deadlock freedom & clean rollback reachability
        (`deadlock_free_and_clean_rollback_reachable`,
        `runtime_preserves_vault_records`): every builder state has a finite
        verified path back to `liveCanvas`, and vault records are never lost.
  * BE5 Unbounded vibecode & tap/voice reachability (`vibecode_never_trapped`):
        from every interactive builder state (`browsing100Proven`, `liveCanvas`,
        `tuningStrip`, `oneClickCascade`, `branchComparing`), BOTH
        `tapObjectAndSpeak` AND `freeformVoiceVibecode` (Gear 4 escape hatch)
        have valid 1-step transitions.
-/

namespace BuilderSelfEvolution

/-! ## 4-Gear Builder Self-Evolution FSM (12 States × 18 Events) -/

inductive BuilderState where
  | browsing100Proven
  | forkedWorkspace
  | liveCanvas
  | tuningStrip
  | oneClickCascade
  | geneSplicing
  | freeformVibecode
  | verifyingOracle
  | autoRepairing
  | proposalPending
  | branchComparing
  | rollingBack
  deriving DecidableEq, Repr

inductive BuilderEvent where
  | selectStarter
  | forkApp
  | tapObjectAndSpeak
  | clickNextStepChip
  | openLiveTuner
  | spliceArchetype
  | freeformVoiceVibecode
  | usageSignal
  | userConfirmProposal
  | userDismissProposal
  | oraclePassAll3
  | oracleFail
  | repairStep
  | repairExhausted
  | createBranch
  | switchBranch
  | undoRollback
  | commitLive
  deriving DecidableEq, Repr

/-- Deterministic 4-Gear builder transition function. -/
def step : BuilderState → BuilderEvent → Option BuilderState
  -- Browsing the 100 proven starters
  | .browsing100Proven, .selectStarter         => some .liveCanvas
  | .browsing100Proven, .forkApp               => some .forkedWorkspace
  | .browsing100Proven, .tapObjectAndSpeak     => some .liveCanvas
  | .browsing100Proven, .freeformVoiceVibecode => some .freeformVibecode

  -- Forked local workspace before first live commit
  | .forkedWorkspace,   .commitLive            => some .liveCanvas
  | .forkedWorkspace,   .tapObjectAndSpeak     => some .liveCanvas
  | .forkedWorkspace,   .freeformVoiceVibecode => some .freeformVibecode
  | .forkedWorkspace,   .undoRollback          => some .rollingBack

  -- Live verified canvas (hub of all 4 gears)
  | .liveCanvas,        .selectStarter         => some .browsing100Proven
  | .liveCanvas,        .forkApp               => some .forkedWorkspace
  | .liveCanvas,        .tapObjectAndSpeak     => some .liveCanvas
  | .liveCanvas,        .clickNextStepChip     => some .oneClickCascade
  | .liveCanvas,        .openLiveTuner         => some .tuningStrip
  | .liveCanvas,        .spliceArchetype       => some .geneSplicing
  | .liveCanvas,        .freeformVoiceVibecode => some .freeformVibecode
  | .liveCanvas,        .usageSignal           => some .proposalPending
  | .liveCanvas,        .createBranch          => some .branchComparing
  | .liveCanvas,        .undoRollback          => some .rollingBack

  -- Live aesthetic/density tuning strip
  | .tuningStrip,       .tapObjectAndSpeak     => some .liveCanvas
  | .tuningStrip,       .freeformVoiceVibecode => some .freeformVibecode
  | .tuningStrip,       .commitLive            => some .liveCanvas
  | .tuningStrip,       .undoRollback          => some .rollingBack

  -- 1-click contextual JEPA next-step cascade
  | .oneClickCascade,   .tapObjectAndSpeak     => some .liveCanvas
  | .oneClickCascade,   .clickNextStepChip     => some .oneClickCascade
  | .oneClickCascade,   .freeformVoiceVibecode => some .freeformVibecode
  | .oneClickCascade,   .commitLive            => some .liveCanvas
  | .oneClickCascade,   .undoRollback          => some .rollingBack

  -- Gear 3 cross-app gene splicing (must pass 3-stage oracle before live swap)
  | .geneSplicing,      .commitLive            => some .verifyingOracle
  | .geneSplicing,      .undoRollback          => some .rollingBack

  -- Gear 4 unbounded freeform voice vibecoding (always verified invisibly by oracle)
  | .freeformVibecode,  .commitLive            => some .verifyingOracle
  | .freeformVibecode,  .undoRollback          => some .rollingBack

  -- Invisible Stage 1-3 verification oracle
  | .verifyingOracle,   .oraclePassAll3        => some .liveCanvas
  | .verifyingOracle,   .oracleFail            => some .autoRepairing
  | .verifyingOracle,   .undoRollback          => some .rollingBack

  -- Bounded invisible auto-repair loop
  | .autoRepairing,     .repairStep            => some .verifyingOracle
  | .autoRepairing,     .repairExhausted       => some .rollingBack
  | .autoRepairing,     .undoRollback          => some .rollingBack

  -- Behavioral self-evolution proposal awaiting explicit user confirmation
  | .proposalPending,   .userConfirmProposal   => some .verifyingOracle
  | .proposalPending,   .userDismissProposal   => some .liveCanvas
  | .proposalPending,   .undoRollback          => some .rollingBack

  -- Side-by-side branch comparison inside the sovereign bubble
  | .branchComparing,   .switchBranch          => some .liveCanvas
  | .branchComparing,   .tapObjectAndSpeak     => some .liveCanvas
  | .branchComparing,   .freeformVoiceVibecode => some .freeformVibecode
  | .branchComparing,   .commitLive            => some .liveCanvas
  | .branchComparing,   .undoRollback          => some .rollingBack

  -- Clean snapshot rollback back to verified live canvas
  | .rollingBack,       .commitLive            => some .liveCanvas
  | .rollingBack,       .undoRollback          => some .liveCanvas

  | _,                  _                      => none

/-! ## BE1 — Zero Silent Behavioral Mutation -/

/-- Runtime session pairing FSM state with live UI revision, pending proposal flag,
    and sovereign vault record count. -/
structure BuilderRuntime where
  fsm : BuilderState := .liveCanvas
  liveVersion : Nat := 1
  hasPendingProposal : Bool := false
  vaultRecords : Nat := 0
  deriving DecidableEq, Repr

/-- Advance builder runtime on a valid event; invalid events leave state unchanged.
    Crucially, `usageSignal` NEVER mutates `liveVersion`, and from `proposalPending`,
    ONLY explicit `userConfirmProposal` can stage a mutation toward live swap. -/
def stepRuntime (rt : BuilderRuntime) (ev : BuilderEvent) : BuilderRuntime :=
  match step rt.fsm ev with
  | none => rt
  | some nextFsm =>
    match rt.fsm, ev with
    | .liveCanvas, .usageSignal =>
      { rt with fsm := nextFsm, hasPendingProposal := true }
    | .proposalPending, .userConfirmProposal =>
      { rt with fsm := nextFsm, hasPendingProposal := false }
    | .proposalPending, .userDismissProposal =>
      { rt with fsm := nextFsm, hasPendingProposal := false }
    | .verifyingOracle, .oraclePassAll3 =>
      { rt with fsm := nextFsm, liveVersion := rt.liveVersion + 1 }
    | .liveCanvas, .tapObjectAndSpeak =>
      { rt with fsm := nextFsm, liveVersion := rt.liveVersion + 1 }
    | .tuningStrip, .commitLive =>
      { rt with fsm := nextFsm, liveVersion := rt.liveVersion + 1 }
    | .oneClickCascade, .commitLive =>
      { rt with fsm := nextFsm, liveVersion := rt.liveVersion + 1 }
    | _, _ =>
      { rt with fsm := nextFsm }

/-- BE1a: `usageSignal` from `liveCanvas` ONLY enters `proposalPending`, never
    directly mutates `liveVersion`, and never jumps straight back to `liveCanvas`. -/
theorem behavioral_signal_never_mutates_directly (rt : BuilderRuntime)
    (hLive : rt.fsm = .liveCanvas) :
    step .liveCanvas .usageSignal = some .proposalPending ∧
    (stepRuntime rt .usageSignal).fsm = .proposalPending ∧
    (stepRuntime rt .usageSignal).liveVersion = rt.liveVersion ∧
    (stepRuntime rt .usageSignal).hasPendingProposal = true := by
  cases rt with | mk fsm ver prop vault =>
    dsimp only at hLive
    subst hLive
    simp [step, stepRuntime]

/-- BE1b: From `proposalPending`, no event can directly increment `liveVersion`, and
    only `userConfirmProposal` advances the proposal into `verifyingOracle`. -/
theorem proposal_pending_requires_user_confirm (rt : BuilderRuntime) (ev : BuilderEvent)
    (hPend : rt.fsm = .proposalPending) :
    (stepRuntime rt ev).liveVersion = rt.liveVersion ∧
    ((stepRuntime rt ev).fsm = .verifyingOracle ↔ ev = .userConfirmProposal) := by
  cases rt with | mk fsm ver prop vault =>
    dsimp only at hPend
    subst hPend
    cases ev <;> simp [step, stepRuntime]

/-! ## BE2 — Zero-Duplicate 1-Click Next-Step Chip Refresh -/

/-- The 4 orthogonal JEPA 1-click next-step suggestion pillars. -/
inductive ChipPillar where
  | aesthetic
  | addObject
  | deviceFeature
  | shareLock
  deriving DecidableEq, Repr

/-- Typed 1-click suggestion chip identified by `(pillar, generation)`. -/
abbrev ChipId := ChipPillar × Nat

/-- Per-pillar generation rail producing the 4 orthogonal 1-click next-step chips. -/
structure ChipRail where
  aestheticVer : Nat := 0
  addObjVer : Nat := 0
  devFeatVer : Nat := 0
  shareLockVer : Nat := 0
  deriving DecidableEq, Repr

/-- Materialize the 4 orthogonal chips for rail `r`. -/
def refreshChips (r : ChipRail) : List ChipId :=
  [ (.aesthetic,     r.aestheticVer),
    (.addObject,     r.addObjVer),
    (.deviceFeature, r.devFeatVer),
    (.shareLock,     r.shareLockVer) ]

/-- Apply chip `c`, advancing its pillar strictly past `c.2`. -/
def applyChip (r : ChipRail) (c : ChipId) : ChipRail :=
  match c.1 with
  | .aesthetic     => { r with aestheticVer := max r.aestheticVer c.2 + 1 }
  | .addObject     => { r with addObjVer    := max r.addObjVer c.2 + 1 }
  | .deviceFeature => { r with devFeatVer   := max r.devFeatVer c.2 + 1 }
  | .shareLock     => { r with shareLockVer := max r.shareLockVer c.2 + 1 }

/-- BE2a: Applying any 1-click suggestion chip `c` removes `c` from the immediate
    refreshed 4-chip rail (`c ∉ refreshChips (applyChip r c)`). -/
theorem applied_chip_not_repeated (r : ChipRail) (c : ChipId) :
    c ∉ refreshChips (applyChip r c) := by
  cases c with | mk pillar ver =>
    cases pillar <;> simp [applyChip, refreshChips] <;> omega

/-- BE2b: The refreshed chip rail always presents exactly 4 orthogonal 1-click chips. -/
theorem refreshChips_length_four (r : ChipRail) :
    (refreshChips r).length = 4 := rfl

/-! ## BE3 — 3-Stage Oracle-Gated Live Swap & Bounded Auto-Repair -/

/-- Results of the 3 mandatory verification oracle stages (Schema/Security, WCAG, 5-Viewport Geometry). -/
structure OracleStages where
  stage1SchemaOk : Bool
  stage2WcagOk : Bool
  stage3GeometryOk : Bool
  deriving DecidableEq, Repr

/-- Deterministic oracle routing from `verifyingOracle` given remaining repair `fuel`. -/
def oracleDecide (st : OracleStages) (fuel : Nat) : BuilderState :=
  if st.stage1SchemaOk && st.stage2WcagOk && st.stage3GeometryOk then
    .liveCanvas
  else if fuel > 0 then
    .autoRepairing
  else
    .rollingBack

/-- BE3a: Transitioning to `liveCanvas` from `verifyingOracle` succeeds iff ALL 3
    verification stages pass (`stage1 ∧ stage2 ∧ stage3 = true`). -/
theorem live_swap_requires_all_three_stages (st : OracleStages) (fuel : Nat) :
    oracleDecide st fuel = .liveCanvas ↔
      (st.stage1SchemaOk = true ∧ st.stage2WcagOk = true ∧ st.stage3GeometryOk = true) := by
  cases st with | mk s1 s2 s3 =>
    cases s1 <;> cases s2 <;> cases s3 <;>
      unfold oracleDecide <;> simp <;> (try split) <;> simp

/-- BE3b: Any oracle stage failure routes strictly to `autoRepairing` while `fuel > 0`
    and to `rollingBack` once `fuel = 0`. -/
theorem oracle_fail_routes_repair_or_rollback (st : OracleStages) (fuel : Nat)
    (hFail : ¬ (st.stage1SchemaOk = true ∧ st.stage2WcagOk = true ∧ st.stage3GeometryOk = true)) :
    (fuel > 0 → oracleDecide st fuel = .autoRepairing) ∧
    (fuel = 0 → oracleDecide st fuel = .rollingBack) := by
  cases st with | mk s1 s2 s3 =>
    cases s1 <;> cases s2 <;> cases s3
    all_goals
      unfold oracleDecide
      simp at hFail ⊢
      try omega

/-- Bounded invisible self-repair loop matching `EvolutionBounds.lean`. -/
def repairLoop (passesOracle : Nat → Bool) : Nat → Nat → Nat
  | 0,        attempts => attempts
  | fuel + 1, attempts =>
    if passesOracle (attempts + 1) then attempts + 1
    else repairLoop passesOracle fuel (attempts + 1)

theorem repair_loop_bounded (passesOracle : Nat → Bool) :
    ∀ fuel attempts, repairLoop passesOracle fuel attempts ≤ attempts + fuel := by
  intro fuel
  induction fuel with
  | zero => intro attempts; simp [repairLoop]
  | succ k ih =>
    intro attempts
    simp only [repairLoop]
    split
    · omega
    · have := ih (attempts + 1); omega

/-! ## BE4 — Deadlock Freedom & Clean Rollback Reachability -/

/-- Inductive reachability predicate back to a verified `liveCanvas`. -/
inductive CanReachLive : BuilderState → Prop where
  | base : CanReachLive .liveCanvas
  | step {s s' : BuilderState} {e : BuilderEvent} :
      step s e = some s' → CanReachLive s' → CanReachLive s

/-- BE4a: Every builder state has a finite verified transition path back to `liveCanvas`
    (deadlock-free, no trap states). -/
theorem deadlock_free_and_clean_rollback_reachable (s : BuilderState) : CanReachLive s := by
  cases s with
  | liveCanvas => exact .base
  | browsing100Proven => exact .step (e := .selectStarter) rfl .base
  | forkedWorkspace   => exact .step (e := .commitLive) rfl .base
  | tuningStrip       => exact .step (e := .commitLive) rfl .base
  | oneClickCascade   => exact .step (e := .commitLive) rfl .base
  | branchComparing   => exact .step (e := .commitLive) rfl .base
  | rollingBack       => exact .step (e := .commitLive) rfl .base
  | proposalPending   => exact .step (e := .userDismissProposal) rfl .base
  | verifyingOracle   => exact .step (e := .undoRollback) rfl (.step (e := .commitLive) rfl .base)
  | autoRepairing     => exact .step (e := .repairExhausted) rfl (.step (e := .commitLive) rfl .base)
  | geneSplicing      => exact .step (e := .undoRollback) rfl (.step (e := .commitLive) rfl .base)
  | freeformVibecode  => exact .step (e := .undoRollback) rfl (.step (e := .commitLive) rfl .base)

/-- BE4b: Every runtime transition (including rollback) preserves user vault records intact. -/
theorem runtime_preserves_vault_records (rt : BuilderRuntime) (ev : BuilderEvent) :
    (stepRuntime rt ev).vaultRecords = rt.vaultRecords := by
  unfold stepRuntime
  cases hStep : step rt.fsm ev with
  | none => rfl
  | some nextFsm =>
    cases rt.fsm <;> cases ev <;> rfl

/-! ## BE5 — Unbounded Vibecode & Effortless Tap+Voice Never Trapped -/

/-- All 5 primary interactive builder states where the user browses, sculpts, tunes,
    taps 1-click chips, or compares branches. -/
def IsInteractiveBuilderState (s : BuilderState) : Prop :=
  s = .browsing100Proven ∨
  s = .liveCanvas ∨
  s = .tuningStrip ∨
  s = .oneClickCascade ∨
  s = .branchComparing

/-- BE5: From EVERY interactive builder state, BOTH `tapObjectAndSpeak` AND
    `freeformVoiceVibecode` (the unbounded Gear 4 escape hatch) have valid
    1-step transitions — formal verification never traps user creativity. -/
theorem vibecode_never_trapped (s : BuilderState) (h : IsInteractiveBuilderState s) :
    (∃ s1, step s .tapObjectAndSpeak = some s1) ∧
    (∃ s2, step s .freeformVoiceVibecode = some s2) := by
  rcases h with rfl | rfl | rfl | rfl | rfl
  · exact ⟨⟨.liveCanvas, rfl⟩, ⟨.freeformVibecode, rfl⟩⟩
  · exact ⟨⟨.liveCanvas, rfl⟩, ⟨.freeformVibecode, rfl⟩⟩
  · exact ⟨⟨.liveCanvas, rfl⟩, ⟨.freeformVibecode, rfl⟩⟩
  · exact ⟨⟨.liveCanvas, rfl⟩, ⟨.freeformVibecode, rfl⟩⟩
  · exact ⟨⟨.liveCanvas, rfl⟩, ⟨.freeformVibecode, rfl⟩⟩

/-! ## `#eval` JSON Conformance Table Export (`builder_self_evolution_table.json`) -/

def BuilderState.name : BuilderState → String
  | .browsing100Proven => "browsing_100_proven"
  | .forkedWorkspace   => "forked_workspace"
  | .liveCanvas        => "live_canvas"
  | .tuningStrip       => "tuning_strip"
  | .oneClickCascade   => "one_click_cascade"
  | .geneSplicing      => "gene_splicing"
  | .freeformVibecode  => "freeform_vibecode"
  | .verifyingOracle   => "verifying_oracle"
  | .autoRepairing     => "auto_repairing"
  | .proposalPending   => "proposal_pending"
  | .branchComparing   => "branch_comparing"
  | .rollingBack       => "rolling_back"

def BuilderEvent.name : BuilderEvent → String
  | .selectStarter         => "select_starter"
  | .forkApp               => "fork_app"
  | .tapObjectAndSpeak     => "tap_object_and_speak"
  | .clickNextStepChip     => "click_next_step_chip"
  | .openLiveTuner         => "open_live_tuner"
  | .spliceArchetype       => "splice_archetype"
  | .freeformVoiceVibecode => "freeform_voice_vibecode"
  | .usageSignal           => "usage_signal"
  | .userConfirmProposal   => "user_confirm_proposal"
  | .userDismissProposal   => "user_dismiss_proposal"
  | .oraclePassAll3        => "oracle_pass_all_3"
  | .oracleFail            => "oracle_fail"
  | .repairStep            => "repair_step"
  | .repairExhausted       => "repair_exhausted"
  | .createBranch          => "create_branch"
  | .switchBranch          => "switch_branch"
  | .undoRollback          => "undo_rollback"
  | .commitLive            => "commit_live"

def ChipPillar.name : ChipPillar → String
  | .aesthetic     => "aesthetic"
  | .addObject     => "add_object"
  | .deviceFeature => "device_feature"
  | .shareLock     => "share_lock"

def allStates : List BuilderState :=
  [.browsing100Proven, .forkedWorkspace, .liveCanvas, .tuningStrip, .oneClickCascade,
   .geneSplicing, .freeformVibecode, .verifyingOracle, .autoRepairing,
   .proposalPending, .branchComparing, .rollingBack]

def allEvents : List BuilderEvent :=
  [.selectStarter, .forkApp, .tapObjectAndSpeak, .clickNextStepChip, .openLiveTuner,
   .spliceArchetype, .freeformVoiceVibecode, .usageSignal, .userConfirmProposal,
   .userDismissProposal, .oraclePassAll3, .oracleFail, .repairStep, .repairExhausted,
   .createBranch, .switchBranch, .undoRollback, .commitLive]

def allPillars : List ChipPillar :=
  [.aesthetic, .addObject, .deviceFeature, .shareLock]

def q (s : String) : String := "\"" ++ s ++ "\""
def row (cells : List String) : String := "[" ++ ",".intercalate (cells.map q) ++ "]"

/-- Complete FSM transition table rows. -/
def fsmRows : List String := Id.run do
  let mut out : List String := []
  for s in allStates do
    for e in allEvents do
      match step s e with
      | some s' => out := out ++ [row ["fsm", s.name, e.name, s'.name]]
      | none => pure ()
  return out

/-- Exhaustive 3-stage oracle decision rows (8 stage combinations × 2 fuel regimes = 16 rows). -/
def oracleRows : List String := Id.run do
  let mut out : List String := []
  let bools := [false, true]
  for s1 in bools do
    for s2 in bools do
      for s3 in bools do
        for fuel in [0, 2] do
          let st : OracleStages :=
            { stage1SchemaOk := s1, stage2WcagOk := s2, stage3GeometryOk := s3 }
          let next := oracleDecide st fuel
          out := out ++ [row [
            "oracle_gate",
            "s1=" ++ toString s1 ++ "|s2=" ++ toString s2 ++ "|s3=" ++ toString s3,
            "fuel=" ++ toString fuel,
            next.name
          ]]
  return out

/-- 1-click next-step chip refresh non-repetition rows across all 4 pillars × 3 generations. -/
def chipRows : List String := Id.run do
  let mut out : List String := []
  for ver in [0, 1, 2] do
    let rail : ChipRail :=
      { aestheticVer := ver, addObjVer := ver, devFeatVer := ver, shareLockVer := ver }
    for p in allPillars do
      let applied : ChipId := (p, ver)
      let refreshed := refreshChips (applyChip rail applied)
      let notRepeated := decide (applied ∉ refreshed)
      out := out ++ [row [
        "chip_refresh",
        "gen=" ++ toString ver,
        p.name ++ ":" ++ toString ver,
        "len=" ++ toString refreshed.length ++ "|not_repeated=" ++ toString notRepeated
      ]]
  return out

def exportTable : String :=
  "[" ++ ",".intercalate (fsmRows ++ oracleRows ++ chipRows) ++ "]"

end BuilderSelfEvolution

#eval BuilderSelfEvolution.exportTable
