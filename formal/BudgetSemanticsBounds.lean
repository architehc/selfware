/-
  selfware budget semantics — formal model of the run-budget caps in
  `src/config/agent.rs` (`max_wall_secs`, `max_budget_tokens`,
  `max_cost_usd` and the CT-3 zero-cap rule), their enforcement in
  `src/api/client.rs` (`set_budget_limits`, `budget_stop`) and
  `src/agent/task_runner.rs`, the workflow tool-call budget in
  `src/orchestration/workflows.rs` (`max_tool_calls`), and the
  usage-merge rule of `src/agent/interactive/mod.rs`
  (`restore_resumed_state`: cumulative usage after an in-process resume).

  Core Lean 4 only (no Mathlib). Check with: `lean BudgetSemanticsBounds.lean`.

  What is proved here:
  * B1 zero-cap rule (CT-3): parsing accepts only `none` (uncapped) or a
    positive cap; an explicit `0` is rejected, and accepted caps are
    positive. The semantic reversal of 2026-12-18 ("0 meant uncapped",
    later rejected fail-closed) is pinned here in one place.
  * B2 cap monotonicity: passing the cap check at a larger usage implies
    passing it at any smaller usage.
  * B3 sequential dispatch bound: a runner that consults the cap before
    every tracked dispatch (as `budget_exceeded_before_tool_step` does)
    never exceeds the cap, whatever the number of steps. The llm-step
    loophole of 2026-12-18 (tool loops inside `llm` steps not counted) is
    exhibited as the counterexample: untracked dispatches break the bound.
  * B4 no double counting on resume: merging cumulative usage as
    `max live cp` never exceeds the larger part and is strictly below the
    sum whenever both parts are positive — the invariant the
    double-count defect of 2026-12-18 (`/cost` reporting the interrupted
    segment twice) violated.
-/

namespace BudgetSemantics

/-! ### Caps -/

inductive Cap where
  | uncapped
  | capped (n : Nat)
  deriving DecidableEq, Repr

/-- Config parsing (`parse_nonzero_*` / `validate_*_cap`): `none` is
uncapped, an explicit `0` is rejected, a positive value is the cap. -/
def parseCap : Option Nat → Except String Cap
  | none => Except.ok Cap.uncapped
  | some 0 => Except.error "explicit zero cap is rejected; omit the field for uncapped"
  | some (n + 1) => Except.ok (Cap.capped (n + 1))

/-! ### B1 — zero-cap rule -/

theorem parseCap_rejects_zero :
    parseCap (some 0) = Except.error "explicit zero cap is rejected; omit the field for uncapped" := rfl

theorem parseCap_none_is_uncapped :
    parseCap none = Except.ok Cap.uncapped := rfl

theorem parseCap_accepted_is_none_or_positive (v : Option Nat) (r : Cap)
    (h : parseCap v = Except.ok r) :
    r = Cap.uncapped ∨ ∃ n, r = Cap.capped n ∧ n ≥ 1 := by
  cases v with
  | none =>
      injection h with h'
      exact Or.inl h'.symm
  | some n =>
      cases n with
      | zero =>
          simp only [parseCap] at h
          cases h
      | succ m =>
          injection h with h'
          exact Or.inr ⟨m + 1, h'.symm, Nat.succ_le_succ (Nat.zero_le m)⟩

/-! ### B2 — cap monotonicity -/

def Cap.within (c : Cap) (u : Nat) : Bool :=
  match c with
  | Cap.uncapped => true
  | Cap.capped n => decide (u ≤ n)

theorem within_mono (c : Cap) (u u' : Nat)
    (h : c.within u' = true) (hle : u ≤ u') :
    c.within u = true := by
  cases c with
  | uncapped => simp only [Cap.within]
  | capped n =>
      simp only [Cap.within, decide_eq_true_iff] at h ⊢
      exact Nat.le_trans hle h

/-! ### B3 — sequential dispatch bound -/

/-- A workflow/tool runner step. `trackedDispatch` passes the pre-check
(`budget_exceeded_before_tool_step`); `untrackedDispatch` is the llm-step
tool loop that never consults the budget (the 2026-12-18 gap). -/
inductive Step where
  | trackedDispatch
  | untrackedDispatch (llmLoopCalls : Nat)
  deriving DecidableEq, Repr

/-- Execution: a tracked dispatch executes only when the call about to be
made still fits the cap (`used < max`), so the count never passes the cap;
untracked (llm-step) calls always land. -/
def run (cap : Cap) : Nat → List Step → Nat
  | count, [] => count
  | count, Step.trackedDispatch :: rest =>
      if cap.within (count + 1) then run cap (count + 1) rest else run cap count rest
  | count, Step.untrackedDispatch k :: rest =>
      run cap (count + k) rest

/-- The bound holds for every starting count and every step list when
every dispatch is tracked: this is the induction the Rust pre-check
(`budget_exceeded_before_tool_step`) implements. -/
theorem run_tracked_le (n : Nat) : ∀ (steps : List Step),
    (∀ s, s ∈ steps → s = Step.trackedDispatch) →
    ∀ c, c ≤ n → run (Cap.capped n) c steps ≤ n := by
  intro steps
  induction steps with
  | nil => intro _ c hc; simp only [run]; exact hc
  | cons s rest ih =>
      intro h c hc
      have hs : s = Step.trackedDispatch := h s (List.mem_cons_self ..)
      subst hs
      simp only [run]
      by_cases hw : (Cap.capped n).within (c + 1) = true
      · rw [ite_eq_left hw]
        have hle : c + 1 ≤ n := by
          simp only [Cap.within, decide_eq_true_iff] at hw
          exact hw
        exact ih (fun s hs => h s (List.mem_cons_of_mem _ hs)) (c + 1) hle
      · rw [ite_eq_right hw]
        exact ih (fun s hs => h s (List.mem_cons_of_mem _ hs)) c hc

/-- From a fresh run, tracked dispatches never exceed the cap. -/
theorem run_tracked_from_zero (n : Nat) (steps : List Step)
    (h : ∀ s, s ∈ steps → s = Step.trackedDispatch) :
    run (Cap.capped n) 0 steps ≤ n :=
  run_tracked_le n steps h 0 (Nat.zero_le n)

/-- The counterexample: a single untracked llm-step loop of `n + 1` calls
blows the cap the runner reports as enforced. -/
theorem untracked_blows_the_cap (n : Nat) :
    run (Cap.capped n) 0 [Step.untrackedDispatch (n + 1)] > n := by
  simp only [run]
  omega

/-! ### B4 — no double counting on resume -/

/-- The restored cumulative-usage rule of `restore_resumed_state`: the
resumed total is the maximum of the live and checkpointed totals, never
their sum. -/
def mergedCumulative (live cp : Nat) : Nat :=
  max live cp

theorem merged_ge_parts (live cp : Nat) :
    mergedCumulative live cp ≥ live ∧ mergedCumulative live cp ≥ cp :=
  ⟨Nat.le_max_left live cp, Nat.le_max_right live cp⟩

theorem merged_lt_sum_when_positive (live cp : Nat)
    (hl : live > 0) (hc : cp > 0) :
    mergedCumulative live cp < live + cp := by
  unfold mergedCumulative
  rcases Nat.lt_or_ge cp live with h | h
  · rw [Nat.max_eq_left (Nat.le_of_lt h)]
    omega
  · rw [Nat.max_eq_right h]
    omega

/-- The double-count defect: folding the interrupted segment into the
session snapshot AND restoring it from the checkpoint counts it twice. -/
def doubleCounted (live cp : Nat) : Nat :=
  live + cp

theorem double_count_exceeds_max (live cp : Nat) (hl : live > 0) (hc : cp > 0) :
    doubleCounted live cp > mergedCumulative live cp := by
  unfold doubleCounted mergedCumulative
  rcases Nat.lt_or_ge cp live with h | h
  · rw [Nat.max_eq_left (Nat.le_of_lt h)]
    omega
  · rw [Nat.max_eq_right h]
    omega

/-! ### Table export (conformance-table convention) -/

def showParse : Option Nat → String
  | none => "uncapped"
  | some 0 => "rejected"
  | some (n + 1) => "capped:" ++ toString (n + 1)

/-- Cap-parse matrix for the Rust conformance test to diff pair by pair. -/
def exportTable : String :=
  "[[\"none\",\"" ++ showParse none ++ "\"]," ++
  "[\"0\",\"" ++ showParse (some 0) ++ "\"]," ++
  "[\"1\",\"" ++ showParse (some 1) ++ "\"]," ++
  "[\"2\",\"" ++ showParse (some 2) ++ "\"]]"

#eval BudgetSemantics.exportTable

end BudgetSemantics
