/-
  selfware workflow (SWL/YAML executor), token-cap latch, shell CWD vetter,
  and schedule/retry bounds — formal model, core Lean 4 (no Mathlib).
  Check with: `lean WorkflowBounds.lean` (or `./scripts/check_formal.sh`).

  W1 `until` with a required cap stops within `maxIter` passes.
  W2 clamped exponential backoff: each wait ≤ cap, the total retry wait of a
     step ≤ attempts × cap (no overflow, no unbounded sleep).
  W3 a workflow budget checked between steps overruns by at most one step:
     if every step is bounded by its timeout `T`, the run ends by `budget + T`.
     The executor checks before every step it starts — top-level steps and
     each body step of a `loop` iteration, `until` pass and condition branch —
     so the steps here are the flattened leaf steps (a sub-workflow call is one
     leaf) and a 1000-item loop overruns by at most one body step.
  W4 a resumed run skips a completed step iff its definition, effective workflow/step
     input & referenced-variable SHA-256 digest, and transitive upstream `depends_on`
     dependencies remain unchanged (`step_effective_resume_fingerprint`), while
     preserving cumulative token, tool-call, and wall-clock budgets monotonically.
  W5 provider token-cap completeness & anti-0-token-stall latch (`TokenBudgetLatch`):
     all three wire fields must be reported with `prompt > 0`, `rawTotal > 0`,
     `rawTotal ≥ prompt + completion`, and `floorVerified = true`; incomplete or
     zero-total/zero-prompt reports latch `unmetered = true` monotonically and
     halt capped continuation, while complete reports book exact `rawTotal`
     (never inflating `0`-completion calls with `localEst`).
  W6 workflow step outcome, DAG wave progress & headless anti-hang
     (`StepPauseAndDagLiveness`): required/persistence failures never evaluate
     to `Completed`; headless pause without `--yolo` fails closed immediately
     without waiting on stdin; `--yolo` auto-confirms `pauseStep` only (never
     `safetyGate` or `budgetGate`); DAG waves with `pendingCount > 0` either
     strictly decrease pending count or terminate immediately.
  W7 shell vetter CWD over-approximation lattice (`ShellCwdLattice`): sequential
     `cd`, subshell `( body )` CWD restoration, conditional branch `if/or cd`
     unioning, `OLDPWD` assignment + `cd -`, and function call-site replay
     soundly over-approximate concrete runtime shell CWD traces.
  W8 schedule daemon & unconfirmed retry termination (`DaemonAndRetryBounds`):
     any due task left `queued_for_agent` prevents daemon `Ok`, and unconfirmed
     primary retries never reset `attempt` and terminate within `maxAttempts`.

  `exportTable` emits a deterministic 3-column JSON table
  (`formal/workflow_table.json`) verified against the Rust implementations by
  differential conformance tests in `src/orchestration/workflows/test_budget.rs`.
-/

namespace Workflow

/-! ## W1 — `until` terminates within its cap -/

/-- Run `body` until `done` holds or `fuel` passes are used; returns the
    number of passes made. -/
def untilLoop (done : Nat → Bool) : Nat → Nat → Nat
  | 0,        passes => passes
  | fuel + 1, passes =>
    if done (passes + 1) then passes + 1 else untilLoop done fuel (passes + 1)

theorem until_bounded (done : Nat → Bool) :
    ∀ maxIter passes, untilLoop done maxIter passes ≤ passes + maxIter := by
  intro maxIter
  induction maxIter with
  | zero => intro passes; simp [untilLoop]
  | succ n ih =>
    intro passes
    simp only [untilLoop]
    split
    · omega
    · have := ih (passes + 1); omega

/-- If the condition first holds on pass `k ≤ maxIter`, the loop stops there. -/
theorem until_stops_at_first_success (done : Nat → Bool) (k : Nat)
    (hk : done k = true) (hfirst : ∀ j, j < k → done j = false) :
    ∀ maxIter passes, passes < k → k ≤ passes + maxIter →
      untilLoop done maxIter passes = k := by
  intro maxIter
  induction maxIter with
  | zero => intro passes h1 h2; omega
  | succ n ih =>
    intro passes h1 h2
    simp only [untilLoop]
    by_cases hk' : passes + 1 = k
    · subst hk'; simp [hk]
    · have : done (passes + 1) = false := hfirst _ (by omega)
      simp [this]
      exact ih (passes + 1) (by omega) (by omega)

/-! ## W2 — clamped backoff -/

/-- `delay · 2^n`, saturating, then clamped to `cap`. `Nat` does not
    overflow, so this models the saturating Rust arithmetic; the clamp is
    what bounds it. -/
def backoff (delay cap n : Nat) : Nat := min (delay * 2 ^ n) cap

theorem backoff_le_cap (delay cap n : Nat) : backoff delay cap n ≤ cap :=
  Nat.min_le_right _ _

def totalWait (delay cap : Nat) : Nat → Nat
  | 0 => 0
  | n + 1 => totalWait delay cap n + backoff delay cap n

theorem total_wait_bounded (delay cap : Nat) :
    ∀ attempts, totalWait delay cap attempts ≤ attempts * cap := by
  intro attempts
  induction attempts with
  | zero => simp [totalWait]
  | succ n ih =>
    simp only [totalWait]
    have := backoff_le_cap delay cap n
    rw [Nat.succ_mul]; omega

/-! ## W3 — budget checked between steps -/

/-- Run (flattened, leaf) steps with durations `dur i` (each ≤ `T`),
    starting at time `t`, checking the budget before each step: a step starts only while
    `t < budget`. Returns the end time. -/
def runSteps (dur : Nat → Nat) (budget : Nat) : Nat → Nat → Nat → Nat
  | 0,     _, t => t
  | n + 1, i, t => if t < budget then runSteps dur budget n (i + 1) (t + dur i) else t

theorem budget_overrun_at_most_one_step (dur : Nat → Nat) (budget T : Nat)
    (hT : ∀ i, dur i ≤ T) :
    ∀ n i t, t ≤ budget + T → runSteps dur budget n i t ≤ budget + T := by
  intro n
  induction n with
  | zero => intro i t h; simpa [runSteps] using h
  | succ n ih =>
    intro i t h
    simp only [runSteps]
    split
    · apply ih
      have := hT i; omega
    · exact h

/-! ## W4 — resume skips valid completed steps, invalidates changed inputs/upstream, and preserves cumulative budgets -/

/-- Steps to execute on resume: those not recorded as valid-completed. -/
def toRun (steps : List Nat) (completed : Nat → Bool) : List Nat :=
  steps.filter (fun s => !completed s)

theorem resume_skips_completed (steps : List Nat) (completed : Nat → Bool) :
    ∀ s ∈ toRun steps completed, completed s = false := by
  intro s hs
  simp [toRun, List.mem_filter] at hs
  simpa using hs.2

theorem resume_keeps_pending (steps : List Nat) (completed : Nat → Bool) (s : Nat)
    (hs : s ∈ steps) (hp : completed s = false) : s ∈ toRun steps completed := by
  simp [toRun, List.mem_filter, hs, hp]

/-- Per-step effective resume validity (`try_skip_resumed_step` +
    `step_effective_resume_fingerprint` in `src/orchestration/workflows/checkpoint.rs`):
    a completed checkpoint step remains valid on `--resume` iff its step definition
    hash matches, its effective workflow/step input & referenced-variable SHA-256
    digest matches, and no transitive upstream dependency was invalidated. -/
def stepValidOnResume
    (completed defMatches inputHashMatches upstreamInvalidated : Bool) : Bool :=
  completed && defMatches && inputHashMatches && !upstreamInvalidated

/-- Cumulative budget ledger preserved across `--resume` segments
    (`WorkflowCheckpoint` in `src/orchestration/workflows/checkpoint.rs`). -/
structure ResumeBudgetLedger where
  tokens : Nat
  estimatedTokens : Nat
  toolCalls : Nat
  elapsedWallMs : Nat
  unmeteredLatched : Bool
  deriving DecidableEq, Repr

def settleResumedSegmentBudget
    (saved segment : ResumeBudgetLedger) : ResumeBudgetLedger :=
  { tokens := saved.tokens + segment.tokens
    estimatedTokens := saved.estimatedTokens + segment.estimatedTokens
    toolCalls := saved.toolCalls + segment.toolCalls
    elapsedWallMs := saved.elapsedWallMs + segment.elapsedWallMs
    unmeteredLatched := saved.unmeteredLatched || segment.unmeteredLatched }

theorem resume_invalidates_changed_input_or_upstream_and_preserves_cumulative_budget
    (completed defMatch inputMatch upstreamInv : Bool)
    (saved segment : ResumeBudgetLedger) :
    (stepValidOnResume completed defMatch inputMatch upstreamInv = true ↔
      (completed = true ∧ defMatch = true ∧ inputMatch = true ∧ upstreamInv = false)) ∧
    stepValidOnResume completed defMatch false upstreamInv = false ∧
    stepValidOnResume completed defMatch inputMatch true = false ∧
    (settleResumedSegmentBudget saved segment).tokens ≥ saved.tokens ∧
    (settleResumedSegmentBudget saved segment).toolCalls ≥ saved.toolCalls ∧
    (settleResumedSegmentBudget saved segment).elapsedWallMs ≥ saved.elapsedWallMs ∧
    (saved.unmeteredLatched = true →
      (settleResumedSegmentBudget saved segment).unmeteredLatched = true) := by
  refine ⟨?_, ?_, ?_, ?_, ?_, ?_, ?_⟩
  · cases completed <;> cases defMatch <;> cases inputMatch <;> cases upstreamInv <;> decide
  · cases completed <;> cases defMatch <;> cases upstreamInv <;> decide
  · cases completed <;> cases defMatch <;> cases inputMatch <;> decide
  · simp [settleResumedSegmentBudget]
  · simp [settleResumedSegmentBudget]
  · simp [settleResumedSegmentBudget]
  · intro h; simp [settleResumedSegmentBudget, h]

/-- Digest pair for a transitively referenced `Condition` (`then_steps`/`else_steps`),
    `Loop` (`do_steps`), or `Until` (`do_steps`) child step folded into
    `step_effective_resume_fingerprint` (`src/orchestration/workflows/checkpoint.rs`). -/
structure ChildStepDigestPair where
  savedFp : Nat
  currentFp : Nat
  savedInputHash : Nat
  currentInputHash : Nat
  deriving DecidableEq, Repr

def childStepDigestMatches (c : ChildStepDigestPair) : Bool :=
  (c.savedFp == c.currentFp) && (c.savedInputHash == c.currentInputHash)

def compositeChildrenMatch (children : List ChildStepDigestPair) : Bool :=
  children.all childStepDigestMatches

/-- Effective per-step `--resume` skip predicate refining `stepValidOnResume` with
    checkpoint presence, workflow-level input digest equality, composite child-step
    digest equality, and transitive DAG upstream invalidation. -/
def shouldResumeSkipStepEffective
    (hasCheckpoint workflowInputsMatch selfDefMatches selfInputMatches : Bool)
    (children : List ChildStepDigestPair)
    (upstreamInvalidated savedCompleted : Bool) : Bool :=
  hasCheckpoint &&
    stepValidOnResume
      savedCompleted
      (selfDefMatches && compositeChildrenMatch children)
      (workflowInputsMatch && selfInputMatches)
      upstreamInvalidated

theorem compositeChildrenMatch_false_of_mem
    (children : List ChildStepDigestPair) (c : ChildStepDigestPair)
    (hmem : c ∈ children) (hbad : childStepDigestMatches c = false) :
    compositeChildrenMatch children = false := by
  unfold compositeChildrenMatch
  induction children with
  | nil => cases hmem
  | cons hd tl ih =>
    simp only [List.mem_cons] at hmem
    rcases hmem with rfl | htl
    · simp [List.all, hbad]
    · simp [List.all, ih htl]

/-- Modifying the definition or effective resolved inputs of ANY transitively
    referenced composite child step (`Condition`/`Loop`/`Until`) invalidates
    the parent step on `--resume`. -/
theorem composite_child_modification_invalidates_resume
    (hasCp wfIn selfDef selfIn upInv savedComp : Bool)
    (children : List ChildStepDigestPair) (c : ChildStepDigestPair)
    (hmem : c ∈ children) (hbad : childStepDigestMatches c = false) :
    shouldResumeSkipStepEffective hasCp wfIn selfDef selfIn children upInv savedComp = false := by
  have hcm : compositeChildrenMatch children = false :=
    compositeChildrenMatch_false_of_mem children c hmem hbad
  unfold shouldResumeSkipStepEffective stepValidOnResume
  simp [hcm]

/-- Topological DAG node for transitive upstream invalidation in `try_skip_resumed_step`
    (`src/orchestration/workflows.rs`). Note that any step absent from
    `checkpoint.completed_steps` (`inCheckpointCompleted = false`) is inserted into
    `progress.invalidated_steps` so downstream dependents re-run. -/
structure DagResumeNode where
  stepId : Nat
  inCheckpointCompleted : Bool
  localDigestMatches : Bool
  dependsOn : List Nat
  deriving DecidableEq, Repr

def dagNodeUpstreamHit (inv : List Nat) (deps : List Nat) : Bool :=
  deps.any (fun dep => inv.contains dep)

def stepDagInvalidation (inv : List Nat) (node : DagResumeNode) : List Nat :=
  let upstreamHit := dagNodeUpstreamHit inv node.dependsOn
  if !node.inCheckpointCompleted || !node.localDigestMatches || upstreamHit then
    if inv.contains node.stepId then inv else inv ++ [node.stepId]
  else
    inv

def settleDagInvalidated (nodes : List DagResumeNode) : List Nat :=
  nodes.foldl stepDagInvalidation []

/-- An uncompleted or newly-inserted step (`inCheckpointCompleted = false`) is always
    recorded in `invalidated_steps`, ensuring downstream DAG steps see `upstream_invalidated`. -/
theorem uncompleted_step_enters_invalidated_set
    (inv : List Nat) (node : DagResumeNode)
    (huncomp : node.inCheckpointCompleted = false) :
    (stepDagInvalidation inv node).contains node.stepId = true := by
  unfold stepDagInvalidation
  simp [huncomp]
  split
  · assumption
  · simp

theorem dagNodeUpstreamHit_true_of_mem
    (inv : List Nat) (deps : List Nat) (dep : Nat)
    (hdep : dep ∈ deps) (hinv : inv.contains dep = true) :
    dagNodeUpstreamHit inv deps = true := by
  unfold dagNodeUpstreamHit
  exact List.any_eq_true.mpr ⟨dep, hdep, hinv⟩

/-- Transitive DAG propagation: if any dependency `dep ∈ node.dependsOn` is in
    `invalidated_steps`, `node.stepId` enters `invalidated_steps` and `node` cannot
    be skipped on `--resume`. -/
theorem dag_invalidated_step_propagates_to_dependent
    (hasCp wfIn selfDef selfIn savedComp : Bool)
    (children : List ChildStepDigestPair)
    (inv : List Nat) (node : DagResumeNode) (dep : Nat)
    (hdep : dep ∈ node.dependsOn) (hinv : inv.contains dep = true) :
    (stepDagInvalidation inv node).contains node.stepId = true ∧
    shouldResumeSkipStepEffective
      hasCp wfIn selfDef selfIn children
      (dagNodeUpstreamHit inv node.dependsOn) savedComp = false := by
  have hhit : dagNodeUpstreamHit inv node.dependsOn = true :=
    dagNodeUpstreamHit_true_of_mem inv node.dependsOn dep hdep hinv
  constructor
  · unfold stepDagInvalidation
    simp [hhit]
    split
    · assumption
    · simp
  · unfold shouldResumeSkipStepEffective stepValidOnResume
    simp [hhit]

/-! ## W5 — Provider Token-Cap Completeness & Anti-0-Token-Stall Latch (`TokenBudgetLatch`) -/

/-- Raw wire usage reported by an LLM provider for one call/round. -/
structure WireUsage where
  prompt : Option Nat
  completion : Option Nat
  rawTotal : Option Nat
  floorVerified : Bool
  deriving DecidableEq, Repr

/-- Cap-completeness predicate matching `UsageCoverage::from_json`,
    `ChatMetadata::has_complete_provider_token_usage`,
    `shard_incomplete_provider_usage_reason`, and `SwlRuntime`:
    all three fields must be explicitly present, `prompt > 0`, `rawTotal > 0`,
    `rawTotal ≥ prompt + completion`, and `floorVerified = true`. -/
def isCapComplete (u : WireUsage) : Bool :=
  match u.prompt, u.completion, u.rawTotal with
  | some p, some c, some t =>
    decide (p > 0) && decide (t > 0) && decide (t ≥ p + c) && u.floorVerified
  | _, _, _ => false

/-- Token-capped workflow budget state (`max_tokens: Some(maxTokens)`). -/
structure CappedBudgetState where
  used : Nat
  maxTokens : Nat
  unmetered : Bool
  deriving DecidableEq, Repr

/-- Settle one LLM call against a `max_tokens` cap:
    - When `isCapComplete u = true`, books exact provider `rawTotal` (never `localEst`)
      and preserves `s.unmetered`.
    - Otherwise latches `unmetered = true` and books any known partial wire sum
      (or `localEst` fallback).
    - `canContinue` holds iff `!next.unmetered` and `next.used < s.maxTokens`. -/
def stepCappedCall (s : CappedBudgetState) (u : WireUsage) (localEst : Nat) :
    CappedBudgetState × Bool :=
  let complete := isCapComplete u
  let booked :=
    match complete, u.rawTotal with
    | true, some t => t
    | _, _ =>
      let wireKnown := Nat.max (u.rawTotal.getD 0) (u.prompt.getD 0 + u.completion.getD 0)
      Nat.max wireKnown localEst
  let next : CappedBudgetState :=
    { used := s.used + booked
      maxTokens := s.maxTokens
      unmetered := s.unmetered || !complete }
  let canContinue := !next.unmetered && decide (next.used < s.maxTokens)
  (next, canContinue)

/-- Even with non-zero `prompt`/`completion` (such as `30/20/0`), an explicit
    `rawTotal = some 0` is NOT cap-complete, latches `unmetered = true`, and halts. -/
theorem zero_raw_total_not_complete (s : CappedBudgetState)
    (p c localEst : Nat) (fv : Bool) :
    let u : WireUsage :=
      { prompt := some p, completion := some c, rawTotal := some 0, floorVerified := fv }
    isCapComplete u = false ∧
    (stepCappedCall s u localEst).1.unmetered = true ∧
    (stepCappedCall s u localEst).2 = false := by
  simp [isCapComplete, stepCappedCall]

/-- Explicit `30/20/0` corollary of `zero_raw_total_not_complete`. -/
theorem zero_raw_total_30_20_halts (s : CappedBudgetState) (localEst : Nat) :
    let u : WireUsage :=
      { prompt := some 30, completion := some 20, rawTotal := some 0, floorVerified := true }
    isCapComplete u = false ∧
    (stepCappedCall s u localEst).1.unmetered = true ∧
    (stepCappedCall s u localEst).2 = false :=
  zero_raw_total_not_complete s 30 20 localEst true

/-- `prompt = some 0` (such as `0/20/20` or `0/0/0`) is NOT cap-complete,
    latches `unmetered = true`, and halts continuation. -/
theorem zero_prompt_not_complete (s : CappedBudgetState)
    (comp tot : Option Nat) (fv : Bool) (localEst : Nat) :
    let u : WireUsage :=
      { prompt := some 0, completion := comp, rawTotal := tot, floorVerified := fv }
    isCapComplete u = false ∧
    (stepCappedCall s u localEst).1.unmetered = true ∧
    (stepCappedCall s u localEst).2 = false := by
  cases comp <;> cases tot <;> simp [isCapComplete, stepCappedCall]

/-- Once `unmetered = true`, `unmetered` stays `true` and `canContinue = false`
    on every subsequent step (preventing 0-token streaming stall loops). -/
theorem unmetered_latch_monotone_and_halts (s : CappedBudgetState)
    (u : WireUsage) (localEst : Nat) (h : s.unmetered = true) :
    (stepCappedCall s u localEst).1.unmetered = true ∧
    (stepCappedCall s u localEst).2 = false := by
  simp [stepCappedCall, h]

/-- Across any finite sequence of calls, a latched `unmetered = true` remains `true` forever. -/
theorem unmetered_latch_sticky_foldl (s : CappedBudgetState)
    (calls : List (WireUsage × Nat)) (h : s.unmetered = true) :
    (calls.foldl (fun st (u, est) => (stepCappedCall st u est).1) s).unmetered = true := by
  induction calls generalizing s with
  | nil => exact h
  | cons hd tl ih =>
    rcases hd with ⟨u, est⟩
    have hnext := (unmetered_latch_monotone_and_halts s u est h).1
    exact ih (stepCappedCall s u est).1 hnext

/-- When `isCapComplete u = true` with `rawTotal = some t` (including `20/0/20`
    with arbitrary `localEst = 240`), `used` advances by exact `t` (`s.used + t`),
    never by `localEst`. -/
theorem complete_call_books_exact_provider_total (s : CappedBudgetState)
    (u : WireUsage) (t localEst : Nat)
    (hcomp : isCapComplete u = true) (htot : u.rawTotal = some t) :
    (stepCappedCall s u localEst).1.used = s.used + t ∧
    (stepCappedCall s u localEst).1.unmetered = s.unmetered := by
  simp [stepCappedCall, hcomp, htot]

/-- Concrete `20/0/20` witness with `localEst = 240`: books `20`, never `240`. -/
theorem zero_completion_20_0_20_ignores_local_est (s : CappedBudgetState) :
    let u : WireUsage :=
      { prompt := some 20, completion := some 0, rawTotal := some 20, floorVerified := true }
    (stepCappedCall s u 240).1.used = s.used + 20 := by
  have hc : isCapComplete { prompt := some 20, completion := some 0, rawTotal := some 20, floorVerified := true } = true := by
    decide
  exact (complete_call_books_exact_provider_total s _ 20 240 hc rfl).1

/-- Whenever post-call `used ≥ maxTokens`, continuation halts (`canContinue = false`). -/
theorem post_body_cap_halts_at_or_above_limit (s : CappedBudgetState)
    (u : WireUsage) (localEst : Nat)
    (hcap : (stepCappedCall s u localEst).1.used ≥ s.maxTokens) :
    (stepCappedCall s u localEst).2 = false := by
  have hnotlt : ¬ ((stepCappedCall s u localEst).1.used < s.maxTokens) := by omega
  have hdec : decide ((stepCappedCall s u localEst).1.used < s.maxTokens) = false :=
    decide_eq_false hnotlt
  change (!(stepCappedCall s u localEst).1.unmetered &&
    decide ((stepCappedCall s u localEst).1.used < s.maxTokens)) = false
  rw [hdec, Bool.and_false]

/-! ## W6 — Workflow Step Outcome, DAG Wave Progress & Headless Anti-Hang (`StepPauseAndDagLiveness`) -/

inductive StepOutcomeStatus where
  | pending
  | completed
  | failedRequired
  | failedOptional
  | persistFailed
  deriving DecidableEq, Repr

def StepOutcomeStatus.name : StepOutcomeStatus → String
  | .pending => "pending"
  | .completed => "completed"
  | .failedRequired => "failed_required"
  | .failedOptional => "failed_optional"
  | .persistFailed => "persist_failed"

inductive WorkflowRunVerdict where
  | completed
  | failed
  | running
  deriving DecidableEq, Repr

def WorkflowRunVerdict.name : WorkflowRunVerdict → String
  | .completed => "completed"
  | .failed => "failed"
  | .running => "running"

def isHardStepFailure (s : StepOutcomeStatus) : Bool :=
  s == .failedRequired || s == .persistFailed

/-- Workflow completion verdict from step outcomes and budget stop flag. -/
def evaluateWorkflowOutcome (steps : List StepOutcomeStatus) (budgetStopped : Bool := false) :
    WorkflowRunVerdict :=
  if budgetStopped || steps.any isHardStepFailure then
    .failed
  else if steps.any (fun s => s == .pending) then
    .running
  else
    .completed

theorem any_hard_failure_of_mem (steps : List StepOutcomeStatus)
    (h : .failedRequired ∈ steps ∨ .persistFailed ∈ steps) :
    steps.any isHardStepFailure = true := by
  rw [List.any_eq_true]
  rcases h with hr | hp
  · exact ⟨.failedRequired, hr, rfl⟩
  · exact ⟨.persistFailed, hp, rfl⟩

/-- Any run containing `failedRequired` or `persistFailed` evaluates to `failed`
    and never to `completed`. -/
theorem required_or_persist_failure_never_completes
    (steps : List StepOutcomeStatus) (budgetStopped : Bool)
    (h : .failedRequired ∈ steps ∨ .persistFailed ∈ steps) :
    evaluateWorkflowOutcome steps budgetStopped = .failed ∧
    evaluateWorkflowOutcome steps budgetStopped ≠ .completed := by
  have hany := any_hard_failure_of_mem steps h
  simp [evaluateWorkflowOutcome, hany]

inductive PauseGateKind where
  | pauseStep
  | safetyGate
  | budgetGate
  deriving DecidableEq, Repr

def PauseGateKind.name : PauseGateKind → String
  | .pauseStep => "pause_step"
  | .safetyGate => "safety_gate"
  | .budgetGate => "budget_gate"

inductive PauseGateDecision where
  | autoConfirmed
  | waitingOnStdin
  | refusedNonInteractive
  | enforcedGate
  deriving DecidableEq, Repr

def PauseGateDecision.name : PauseGateDecision → String
  | .autoConfirmed => "auto_confirmed"
  | .waitingOnStdin => "waiting_on_stdin"
  | .refusedNonInteractive => "refused_non_interactive"
  | .enforcedGate => "enforced_gate"

/-- Pause/gate resolution (`attach_cli_workflow_pause_handler_with_tty` +
    safety/budget guardrails): `--yolo` auto-confirms `pauseStep` only;
    headless runs without `--yolo` fail closed (`refusedNonInteractive`),
    never blocking on stdin. -/
def evalPauseGate (interactive yolo : Bool) (stepKind : PauseGateKind) : PauseGateDecision :=
  match stepKind with
  | .pauseStep =>
    if yolo then .autoConfirmed
    else if interactive then .waitingOnStdin
    else .refusedNonInteractive
  | .safetyGate | .budgetGate =>
    .enforcedGate

theorem headless_pause_without_yolo_fails_closed
    (interactive yolo : Bool) (stepKind : PauseGateKind)
    (h : interactive = false ∧ yolo = false ∧ stepKind = .pauseStep) :
    evalPauseGate interactive yolo stepKind = .refusedNonInteractive ∧
    evalPauseGate interactive yolo stepKind ≠ .waitingOnStdin := by
  rcases h with ⟨rfl, rfl, rfl⟩
  decide

theorem yolo_auto_confirms_pause_only
    (interactive yolo : Bool) (stepKind : PauseGateKind) :
    (evalPauseGate interactive yolo stepKind = .autoConfirmed ↔
      (yolo = true ∧ stepKind = .pauseStep)) ∧
    evalPauseGate interactive true .safetyGate ≠ .autoConfirmed ∧
    evalPauseGate interactive true .budgetGate ≠ .autoConfirmed := by
  cases interactive <;> cases yolo <;> cases stepKind <;> decide

structure DagWaveState where
  pendingCount : Nat
  readyCount : Nat
  hasFailedRequiredDep : Bool
  deriving DecidableEq, Repr

inductive DagWaveAction where
  | allDone
  | scheduleReady (dispatched : Nat)
  | abortFailedDep
  | failClosedCycleOrUnsatisfied
  deriving DecidableEq, Repr

/-- One iteration of the DAG ready-wave scheduler: returns the wave action and
    `some nextPendingCount` when execution continues, or `none` when the run
    terminates immediately. -/
def stepDagWave (w : DagWaveState) : DagWaveAction × Option Nat :=
  if w.pendingCount == 0 then
    (.allDone, some 0)
  else if w.hasFailedRequiredDep then
    (.abortFailedDep, none)
  else if w.readyCount > 0 then
    let dispatched := min w.readyCount w.pendingCount
    (.scheduleReady dispatched, some (w.pendingCount - dispatched))
  else
    (.failClosedCycleOrUnsatisfied, none)

/-- For any wave with `pendingCount > 0`, the wave transition is exhaustive over
    `abortFailedDep`, `scheduleReady` (with strictly decreasing `pendingCount`),
    and `failClosedCycleOrUnsatisfied` — proving zero silent zero-progress stalls. -/
theorem dag_wave_no_silent_stall (w : DagWaveState) (hp : w.pendingCount > 0) :
    ((w.hasFailedRequiredDep = true ∧
      stepDagWave w = (.abortFailedDep, none)) ∨
     (w.hasFailedRequiredDep = false ∧ w.readyCount > 0 ∧
      ∃ d nextP, d > 0 ∧ nextP < w.pendingCount ∧
        stepDagWave w = (.scheduleReady d, some nextP)) ∨
     (w.hasFailedRequiredDep = false ∧ w.readyCount = 0 ∧
      stepDagWave w = (.failClosedCycleOrUnsatisfied, none))) ∧
    ((stepDagWave w).2 = none ∨
      ∃ nextP, (stepDagWave w).2 = some nextP ∧ nextP < w.pendingCount) := by
  rcases w with ⟨p, r, f⟩
  dsimp at hp ⊢
  cases p with
  | zero => omega
  | succ n =>
    cases f
    · cases r with
      | zero =>
        simp [stepDagWave]
      | succ m =>
        have hrpos : m + 1 > 0 := by omega
        have hdpos : min (m + 1) (n + 1) > 0 := by omega
        have hlt : (n + 1) - min (m + 1) (n + 1) < n + 1 := by omega
        refine ⟨Or.inr (Or.inl ⟨rfl, hrpos, min (m + 1) (n + 1), (n + 1) - min (m + 1) (n + 1), hdpos, hlt, ?_⟩),
                Or.inr ⟨(n + 1) - min (m + 1) (n + 1), ?_, hlt⟩⟩
        · simp [stepDagWave]
        · simp [stepDagWave]
    · simp [stepDagWave]

/-! ## W7 — Shell Vetter CWD Over-Approximation Lattice (`ShellCwdLattice`) -/

inductive DirTarget where
  | toDir (d : Nat)
  | relChild (offset : Nat)
  deriving DecidableEq, Repr

def resolveTarget (cwd : Nat) : DirTarget → Nat
  | .toDir d => d
  | .relChild offset => cwd + offset

structure ShellState where
  cwd : Nat
  oldpwd : Option Nat
  deriving DecidableEq, Repr

inductive ShellConstruct where
  | noop
  | cd (target : DirTarget)
  | assignOldpwd (dir : Nat)
  | cdDash
  | seq (first second : ShellConstruct)
  | subshell (body : ShellConstruct)
  | condBranch (body : ShellConstruct)
  | callFunc (body : ShellConstruct)
  deriving DecidableEq, Repr

/-- Step `cd -` across every candidate state; fails closed (`none`) if any
    candidate state lacks an initialized `oldpwd`. -/
def stepCdDashAll : List ShellState → Option (List ShellState)
  | [] => some []
  | s :: rest =>
    match s.oldpwd, stepCdDashAll rest with
    | some prev, some outRest =>
      some ({ cwd := prev, oldpwd := some s.cwd } :: outRest)
    | _, _ => none

/-- Abstract CWD lattice transformer modelling `vet_shell_items_with_full_state`. -/
def vetShellConstruct : ShellConstruct → List ShellState → Option (List ShellState)
  | .noop, states => some states
  | .cd target, states =>
    some (states.map (fun s => { cwd := resolveTarget s.cwd target, oldpwd := some s.cwd }))
  | .assignOldpwd d, states =>
    some (states.map (fun s => { s with oldpwd := some d }))
  | .cdDash, states =>
    stepCdDashAll states
  | .seq a b, states =>
    match vetShellConstruct a states with
    | none => none
    | some mid => vetShellConstruct b mid
  | .subshell body, states =>
    match vetShellConstruct body states with
    | none => none
    | some _ => some states
  | .condBranch body, states =>
    match vetShellConstruct body states with
    | none => none
    | some taken => some (states ++ taken)
  | .callFunc body, states =>
    -- Replays `body` from the call-site state set `states`, never definition-site CWD!
    vetShellConstruct body states

def vettedCwdSet (states : List ShellState) : List Nat :=
  states.map (·.cwd)

/-- Concrete runtime small/big-step operational semantics for shell constructs. -/
inductive ConcreteShellExec : ShellConstruct → ShellState → ShellState → Prop where
  | noop (s) :
      ConcreteShellExec .noop s s
  | cd (target s) :
      ConcreteShellExec (.cd target) s { cwd := resolveTarget s.cwd target, oldpwd := some s.cwd }
  | assignOldpwd (d s) :
      ConcreteShellExec (.assignOldpwd d) s { s with oldpwd := some d }
  | cdDash (s prev) (h : s.oldpwd = some prev) :
      ConcreteShellExec .cdDash s { cwd := prev, oldpwd := some s.cwd }
  | seq (a b s1 s2 s3) :
      ConcreteShellExec a s1 s2 →
      ConcreteShellExec b s2 s3 →
      ConcreteShellExec (.seq a b) s1 s3
  | subshell (body s sInner) :
      ConcreteShellExec body s sInner →
      ConcreteShellExec (.subshell body) s s
  | condTaken (body s s') :
      ConcreteShellExec body s s' →
      ConcreteShellExec (.condBranch body) s s'
  | condNotTaken (body s) :
      ConcreteShellExec (.condBranch body) s s
  | callFunc (body s s') :
      ConcreteShellExec body s s' →
      ConcreteShellExec (.callFunc body) s s'

theorem mem_stepCdDashAll :
    ∀ (states out : List ShellState) (s : ShellState) (prev : Nat),
      s ∈ states →
      s.oldpwd = some prev →
      stepCdDashAll states = some out →
      { cwd := prev, oldpwd := some s.cwd } ∈ out := by
  intro states
  induction states with
  | nil =>
    intro out s prev hmem
    cases hmem
  | cons hd tl ih =>
    intro out s prev hmem hold hstep
    unfold stepCdDashAll at hstep
    cases hhd : hd.oldpwd with
    | none => simp [hhd] at hstep
    | some p0 =>
      cases htl : stepCdDashAll tl with
      | none => simp [hhd, htl] at hstep
      | some outTl =>
        simp [hhd, htl] at hstep
        subst hstep
        rcases List.mem_cons.mp hmem with rfl | htail
        · rw [hhd] at hold
          injection hold with hpeq
          subst hpeq
          exact List.Mem.head _
        · exact List.Mem.tail _ (ih outTl s prev htail hold htl)

/-- Master over-approximation theorem: for every shell construct and concrete
    runtime execution trace, if abstract vetting accepts from a state set
    containing the initial state, the post-execution state and CWD belong to
    the vetted output set. -/
theorem shell_cwd_lattice_sound
    {cmd : ShellConstruct} {s s' : ShellState}
    (hexec : ConcreteShellExec cmd s s') :
    ∀ {states out : List ShellState},
      s ∈ states →
      vetShellConstruct cmd states = some out →
      s' ∈ out ∧ s'.cwd ∈ vettedCwdSet out := by
  induction hexec with
  | noop s =>
    intro states out hmem hvet
    simp [vetShellConstruct] at hvet
    subst hvet
    exact ⟨hmem, List.mem_map_of_mem hmem⟩
  | cd target s =>
    intro states out hmem hvet
    simp [vetShellConstruct] at hvet
    subst hvet
    have hm : ({ cwd := resolveTarget s.cwd target, oldpwd := some s.cwd } : ShellState) ∈
        states.map (fun st => { cwd := resolveTarget st.cwd target, oldpwd := some st.cwd }) :=
      List.mem_map_of_mem hmem
    exact ⟨hm, List.mem_map_of_mem hm⟩
  | assignOldpwd d s =>
    intro states out hmem hvet
    simp [vetShellConstruct] at hvet
    subst hvet
    have hm : ({ s with oldpwd := some d } : ShellState) ∈
        states.map (fun st => { st with oldpwd := some d }) :=
      List.mem_map_of_mem hmem
    exact ⟨hm, List.mem_map_of_mem hm⟩
  | cdDash s prev hold =>
    intro states out hmem hvet
    simp [vetShellConstruct] at hvet
    have hm := mem_stepCdDashAll states out s prev hmem hold hvet
    exact ⟨hm, List.mem_map_of_mem hm⟩
  | seq a b s1 s2 s3 ha hb iha ihb =>
    intro states out hmem hvet
    unfold vetShellConstruct at hvet
    cases hmid : vetShellConstruct a states with
    | none => simp [hmid] at hvet
    | some mid =>
      simp [hmid] at hvet
      have hm2 := (iha hmem hmid).1
      exact ihb hm2 hvet
  | subshell body s sInner hbody _ =>
    intro states out hmem hvet
    unfold vetShellConstruct at hvet
    cases hb : vetShellConstruct body states with
    | none => simp [hb] at hvet
    | some innerOut =>
      simp [hb] at hvet
      subst hvet
      exact ⟨hmem, List.mem_map_of_mem hmem⟩
  | condTaken body s s' hbody ih =>
    intro states out hmem hvet
    unfold vetShellConstruct at hvet
    cases hb : vetShellConstruct body states with
    | none => simp [hb] at hvet
    | some taken =>
      simp [hb] at hvet
      subst hvet
      have htaken := (ih hmem hb).1
      have hm : s' ∈ states ++ taken := List.mem_append_right states htaken
      exact ⟨hm, List.mem_map_of_mem hm⟩
  | condNotTaken body s =>
    intro states out hmem hvet
    unfold vetShellConstruct at hvet
    cases hb : vetShellConstruct body states with
    | none => simp [hb] at hvet
    | some taken =>
      simp [hb] at hvet
      subst hvet
      have hm : s ∈ states ++ taken := List.mem_append_left taken hmem
      exact ⟨hm, List.mem_map_of_mem hm⟩
  | callFunc body s s' hbody ih =>
    intro states out hmem hvet
    unfold vetShellConstruct at hvet
    exact ih hmem hvet

/-- Subshell `( body )` checks `body` and restores the outer CWD set unchanged,
    matching concrete subshell execution. -/
theorem subshell_restores_outer_cwd
    (body : ShellConstruct) (states out : List ShellState)
    (hvet : vetShellConstruct (.subshell body) states = some out) :
    out = states ∧
    vettedCwdSet out = vettedCwdSet states ∧
    (∀ s s', s ∈ states → ConcreteShellExec (.subshell body) s s' →
      s'.cwd = s.cwd ∧ s'.cwd ∈ vettedCwdSet out) := by
  unfold vetShellConstruct at hvet
  cases hb : vetShellConstruct body states with
  | none => simp [hb] at hvet
  | some innerOut =>
    simp [hb] at hvet
    subst hvet
    refine ⟨rfl, rfl, ?_⟩
    intro s s' hmem hexec
    cases hexec with
    | subshell _ _ _ _ =>
      exact ⟨rfl, List.mem_map_of_mem hmem⟩

/-- Conditional `if/or cd target` unions the outer not-taken CWD set with the
    taken target CWD instead of overwriting it, containing both branches. -/
theorem conditional_cd_preserves_not_taken_cwd
    (target : DirTarget) (states : List ShellState) (s : ShellState)
    (hmem : s ∈ states) :
    ∃ out,
      vetShellConstruct (.condBranch (.cd target)) states = some out ∧
      s.cwd ∈ vettedCwdSet out ∧
      resolveTarget s.cwd target ∈ vettedCwdSet out ∧
      (∀ s', ConcreteShellExec (.condBranch (.cd target)) s s' →
        s'.cwd ∈ vettedCwdSet out) := by
  let moved := states.map (fun st => ({ cwd := resolveTarget st.cwd target, oldpwd := some st.cwd } : ShellState))
  refine ⟨states ++ moved, rfl, ?_, ?_, ?_⟩
  · have hm : s ∈ states ++ moved := List.mem_append_left moved hmem
    exact List.mem_map_of_mem hm
  · have hm0 : ({ cwd := resolveTarget s.cwd target, oldpwd := some s.cwd } : ShellState) ∈ moved :=
      List.mem_map_of_mem hmem
    have hm : ({ cwd := resolveTarget s.cwd target, oldpwd := some s.cwd } : ShellState) ∈ states ++ moved :=
      List.mem_append_right states hm0
    exact List.mem_map_of_mem hm
  · intro s' hexec
    exact (shell_cwd_lattice_sound hexec hmem rfl).2

/-- `OLDPWD=d; cd -` steers the vetted CWD set to `d` (matching concrete runtime
    `cd -`), while uninitialized `cd -` (`oldpwd = none`) fails closed. -/
theorem oldpwd_assignment_steers_cd_dash
    (d : Nat) (s0 : ShellState) :
    vetShellConstruct (.seq (.assignOldpwd d) .cdDash) [s0] =
      some [{ cwd := d, oldpwd := some s0.cwd }] ∧
    d ∈ vettedCwdSet [{ cwd := d, oldpwd := some s0.cwd }] ∧
    vetShellConstruct .cdDash [{ cwd := s0.cwd, oldpwd := none }] = none ∧
    (∀ s', ConcreteShellExec (.seq (.assignOldpwd d) .cdDash) s0 s' →
      s'.cwd = d ∧ s'.cwd ∈ vettedCwdSet [{ cwd := d, oldpwd := some s0.cwd }]) := by
  refine ⟨rfl, by simp [vettedCwdSet], rfl, ?_⟩
  intro s' hexec
  have hsound :=
    (shell_cwd_lattice_sound hexec (states := [s0]) (out := [{ cwd := d, oldpwd := some s0.cwd }])
      (List.Mem.head []) rfl).2
  simp [vettedCwdSet] at hsound ⊢
  exact hsound

/-- Replaying a shell function `body` from the call-site CWD set (after `preCall`)
    contains the actual runtime CWD after `preCall; f`, and for relative `cd`
    distinguishes call-site CWD (`callDir + offset`) from definition-site CWD (`defDir + offset`). -/
theorem call_site_replay_contains_actual_shell_cwd
    (preCall body : ShellConstruct) (defState sFinal : ShellState)
    (out : List ShellState)
    (hexec : ConcreteShellExec (.seq preCall (.callFunc body)) defState sFinal)
    (hvet : vetShellConstruct (.seq preCall (.callFunc body)) [defState] = some out) :
    sFinal.cwd ∈ vettedCwdSet out :=
  (shell_cwd_lattice_sound hexec (List.Mem.head _) hvet).2

theorem call_site_vs_def_site_relative_cd
    (defDir callDir offset : Nat) (hne : callDir ≠ defDir) :
    let defState : ShellState := { cwd := defDir, oldpwd := none }
    let prog : ShellConstruct := .seq (.cd (.toDir callDir)) (.callFunc (.cd (.relChild offset)))
    ∃ out defOnlyOut,
      vetShellConstruct prog [defState] = some out ∧
      vetShellConstruct (.cd (.relChild offset)) [defState] = some defOnlyOut ∧
      (callDir + offset) ∈ vettedCwdSet out ∧
      (callDir + offset) ∉ vettedCwdSet defOnlyOut := by
  intro defState prog
  refine ⟨[{ cwd := callDir + offset, oldpwd := some callDir }],
          [{ cwd := defDir + offset, oldpwd := some defDir }],
          rfl, rfl, ?_, ?_⟩
  · simp [vettedCwdSet]
  · simp [vettedCwdSet]
    omega

/-! ## W8 — Schedule Daemon & Unconfirmed Retry Termination (`DaemonAndRetryBounds`) -/

structure DaemonTickSummary where
  failedCount : Nat
  unexecutedQueuedTasks : Nat
  tickOk : Bool
  deriving DecidableEq, Repr

inductive DaemonStatus where
  | ok
  | executionFailed
  deriving DecidableEq, Repr

def DaemonStatus.name : DaemonStatus → String
  | .ok => "ok"
  | .executionFailed => "execution_failed"

structure DaemonAcc where
  ticks : Nat
  totalFailed : Nat
  totalUnexecuted : Nat
  anyTickNotOk : Bool
  deriving DecidableEq, Repr

def freshDaemonAcc : DaemonAcc :=
  { ticks := 0, totalFailed := 0, totalUnexecuted := 0, anyTickNotOk := false }

def stepDaemonTick (acc : DaemonAcc) (t : DaemonTickSummary) : DaemonAcc :=
  { ticks := acc.ticks + 1
    totalFailed := acc.totalFailed + t.failedCount
    totalUnexecuted := acc.totalUnexecuted + t.unexecutedQueuedTasks
    anyTickNotOk := acc.anyTickNotOk || !t.tickOk }

def foldDaemonTicks (ticks : List DaemonTickSummary) : DaemonAcc :=
  ticks.foldl stepDaemonTick freshDaemonAcc

def daemonStatusOf (acc : DaemonAcc) : DaemonStatus :=
  if acc.totalFailed == 0 && acc.totalUnexecuted == 0 && !acc.anyTickNotOk then
    .ok
  else
    .executionFailed

/-- Whenever `totalUnexecuted > 0`, `daemonStatus` is never `.ok`. -/
theorem queued_unexecuted_task_prevents_daemon_ok (acc : DaemonAcc)
    (hq : acc.totalUnexecuted > 0) :
    daemonStatusOf acc ≠ .ok := by
  unfold daemonStatusOf
  cases h : acc.totalUnexecuted with
  | zero => omega
  | succ n => simp

theorem foldl_stepDaemonTick_unexecuted_mono (ticks : List DaemonTickSummary) (init : DaemonAcc) :
    init.totalUnexecuted ≤ (ticks.foldl stepDaemonTick init).totalUnexecuted := by
  induction ticks generalizing init with
  | nil => simp
  | cons hd tl ih =>
    simp only [List.foldl]
    have h1 := ih (stepDaemonTick init hd)
    have hstep : (stepDaemonTick init hd).totalUnexecuted = init.totalUnexecuted + hd.unexecutedQueuedTasks := rfl
    omega

theorem foldDaemonTicks_unexecuted_pos_of_mem (ticks : List DaemonTickSummary)
    (t : DaemonTickSummary) (hmem : t ∈ ticks) (hq : t.unexecutedQueuedTasks > 0) :
    (foldDaemonTicks ticks).totalUnexecuted > 0 := by
  unfold foldDaemonTicks
  have haux : ∀ (xs : List DaemonTickSummary) (init : DaemonAcc),
      t ∈ xs → (xs.foldl stepDaemonTick init).totalUnexecuted > 0 := by
    intro xs
    induction xs with
    | nil => intro init hm; cases hm
    | cons hd tl ih =>
      intro init hm
      simp only [List.foldl]
      rcases List.mem_cons.mp hm with rfl | htail
      · have hmono := foldl_stepDaemonTick_unexecuted_mono tl (stepDaemonTick init t)
        have hstep : (stepDaemonTick init t).totalUnexecuted = init.totalUnexecuted + t.unexecutedQueuedTasks := rfl
        omega
      · exact ih (stepDaemonTick init hd) htail
  exact haux ticks freshDaemonAcc hmem

/-- Any tick with an unexecuted `queued_for_agent` task prevents the folded
    schedule daemon run from reporting `.ok`. -/
theorem queued_tick_in_run_prevents_daemon_ok (ticks : List DaemonTickSummary)
    (t : DaemonTickSummary) (hmem : t ∈ ticks) (hq : t.unexecutedQueuedTasks > 0) :
    daemonStatusOf (foldDaemonTicks ticks) ≠ .ok :=
  queued_unexecuted_task_prevents_daemon_ok _ (foldDaemonTicks_unexecuted_pos_of_mem ticks t hmem hq)

structure RetryFuelState where
  attempt : Nat
  maxAttempts : Nat
  deriving DecidableEq, Repr

inductive RetryDecision where
  | retryDispatched (attemptNum : Nat)
  | exhaustedEscalate
  | confirmedReset
  deriving DecidableEq, Repr

def RetryDecision.name : RetryDecision → String
  | .retryDispatched _ => "retry_dispatched"
  | .exhaustedEscalate => "exhausted_escalate"
  | .confirmedReset => "confirmed_reset"

def retryFuel (s : RetryFuelState) : Nat :=
  s.maxAttempts - s.attempt

/-- Primary/deferred retry transition (`SelfHealingEngine` + `RecoveryExecutor::execute_retry`):
    only a caller-confirmed outcome (`confirmedOutcome = true`) resets `attempt` to `0`;
    unconfirmed retries consume `attempt` up to `maxAttempts` and stay armed at exhaustion. -/
def stepDeferredRetry (s : RetryFuelState) (confirmedOutcome : Bool) :
    RetryFuelState × RetryDecision :=
  if confirmedOutcome then
    ({ s with attempt := 0 }, .confirmedReset)
  else if s.attempt < s.maxAttempts then
    let nextAttempt := s.attempt + 1
    ({ s with attempt := nextAttempt }, .retryDispatched nextAttempt)
  else
    (s, .exhaustedEscalate)

/-- An unconfirmed retry (`confirmedOutcome = false`) never resets `attempt`,
    strictly decreases `maxAttempts - attempt` fuel while `< maxAttempts`,
    and stays armed at exhaustion once `attempt ≥ maxAttempts`. -/
theorem unconfirmed_retry_never_resets_attempt (s : RetryFuelState) :
    (stepDeferredRetry s false).1.attempt ≥ s.attempt ∧
    (s.attempt < s.maxAttempts →
      (stepDeferredRetry s false).1.attempt = s.attempt + 1 ∧
      retryFuel (stepDeferredRetry s false).1 < retryFuel s) ∧
    (s.attempt ≥ s.maxAttempts →
      stepDeferredRetry s false = (s, .exhaustedEscalate)) := by
  by_cases hlt : s.attempt < s.maxAttempts
  · refine ⟨?_, ?_, ?_⟩
    · simp [stepDeferredRetry, hlt]
    · intro _
      simp [stepDeferredRetry, hlt, retryFuel]
      omega
    · intro hge
      omega
  · have hnot : ¬ (s.attempt < s.maxAttempts) := hlt
    refine ⟨?_, ?_, ?_⟩
    · simp [stepDeferredRetry, hnot]
    · intro h
      exact absurd h hnot
    · intro _
      simp [stepDeferredRetry, hnot]

def runUnconfirmedRetries : Nat → RetryFuelState → RetryFuelState
  | 0, s => s
  | n + 1, s =>
    match stepDeferredRetry s false with
    | (s', .retryDispatched _) => runUnconfirmedRetries n s'
    | (s', _) => s'

theorem runUnconfirmedRetries_reaches_cap :
    ∀ (n : Nat) (s : RetryFuelState),
      retryFuel s ≤ n →
      (runUnconfirmedRetries n s).attempt ≥ s.maxAttempts ∧
      (stepDeferredRetry (runUnconfirmedRetries n s) false).2 = .exhaustedEscalate := by
  intro n
  induction n with
  | zero =>
    intro s hfuel
    unfold retryFuel at hfuel
    have hge : s.attempt ≥ s.maxAttempts := by omega
    have hnot : ¬ (s.attempt < s.maxAttempts) := by omega
    simp [runUnconfirmedRetries, stepDeferredRetry, hnot, hge]
  | succ k ih =>
    intro s hfuel
    unfold retryFuel at hfuel
    by_cases hlt : s.attempt < s.maxAttempts
    · have hk : retryFuel { s with attempt := s.attempt + 1 } ≤ k := by
        unfold retryFuel
        dsimp
        omega
      simpa [runUnconfirmedRetries, stepDeferredRetry, hlt] using ih { s with attempt := s.attempt + 1 } hk
    · have hge : s.attempt ≥ s.maxAttempts := by omega
      simp [runUnconfirmedRetries, stepDeferredRetry, hlt, hge]

/-- Consecutive unconfirmed retries always terminate and escalate within
    at most `maxAttempts` steps. -/
theorem unconfirmed_retries_terminate_within_max_attempts (s : RetryFuelState) :
    (runUnconfirmedRetries s.maxAttempts s).attempt ≥ s.maxAttempts ∧
    (stepDeferredRetry (runUnconfirmedRetries s.maxAttempts s) false).2 = .exhaustedEscalate :=
  runUnconfirmedRetries_reaches_cap s.maxAttempts s (by unfold retryFuel; omega)

/-! ## Deterministic 3-column JSON export for `scripts/check_formal.sh` & Rust conformance tests -/

private def dirIdName : Nat → String
  | 0 => "root"
  | 1 => "sub1"
  | 2 => "sub2"
  | 11 => "sub1_nested"
  | n => s!"dir_{n}"

private def dedupStrings : List String → List String
  | [] => []
  | x :: xs =>
    let rest := dedupStrings xs
    if rest.contains x then x :: rest.filter (· != x) else x :: rest

def exportTable : String :=
  let mkRow (d i e : String) : String :=
    s!"[\"{d}\",\"{i}\",\"{e}\"]"

  -- W1: until loop cap & early stop (3 rows)
  let w1Cases : List (String × (Nat → Bool) × Nat) :=
    [ ("cap=5,hit=none", (fun _ => false), 5)
    , ("cap=5,hit=3", (fun k => decide (k ≥ 3)), 5)
    , ("cap=4,hit=1", (fun k => decide (k ≥ 1)), 4)
    ]
  let w1Rows := w1Cases.map (fun (lbl, doneFn, cap) =>
    let passes := untilLoop doneFn cap 0
    mkRow "w1_until" lbl s!"passes={passes}")

  -- W2: clamped exponential backoff (3 rows)
  let w2Cases : List (String × Nat × Nat × Nat) :=
    [ ("delay=5,cap=60,attempt=1", 5, 60, 1)
    , ("delay=5,cap=60,attempt=4", 5, 60, 4)
    , ("delay=10,cap=60,attempt=6", 10, 60, 6)
    ]
  let w2Rows := w2Cases.map (fun (lbl, d, c, att) =>
    let w := backoff d c (att - 1)
    let cum := totalWait d c att
    mkRow "w2_backoff" lbl s!"wait={w},cum={cum}")

  -- W3: budget checked between steps, overrun ≤ 1 step (2 rows)
  let w3Cases : List (String × Nat × Nat × Nat) :=
    [ ("budget=100,dur=60,steps=3", 100, 60, 3)
    , ("budget=100,dur=40,steps=2", 100, 40, 2)
    ]
  let w3Rows := w3Cases.map (fun (lbl, b, dur, n) =>
    let used := runSteps (fun _ => dur) b n 0 0
    mkRow "w3_step_budget" lbl s!"used={used}")

  -- W4: checkpoint resume skips completed steps (2 rows)
  let w4Cases : List (String × (Nat → Bool)) :=
    [ ("done=1_2,steps=1_2_3", fun s => s == 1 || s == 2)
    , ("done=none,steps=1_2_3", fun _ => false)
    ]
  let w4Rows := w4Cases.map (fun (lbl, compFn) =>
    let remaining := (toRun [1, 2, 3] compFn).map toString
    mkRow "w4_resume" lbl s!"run={"_".intercalate remaining}")

  -- W4b: per-step resume validity (`stepValidOnResume`, 4 rows)
  let w4ValidityCases : List (String × Bool × Bool × Bool × Bool) :=
    [ ("comp=true,def=true,in=true,up_inv=false",  true, true,  true,  false)
    , ("comp=true,def=false,in=true,up_inv=false", true, false, true,  false)
    , ("comp=true,def=true,in=false,up_inv=false", true, true,  false, false)
    , ("comp=true,def=true,in=true,up_inv=true",   true, true,  true,  true)
    ]
  let w4ValidityRows := w4ValidityCases.map (fun (lbl, comp, defM, inM, upInv) =>
    let v := stepValidOnResume comp defM inM upInv
    mkRow "w4_step_validity" lbl s!"valid={v}")

  -- W4c: cumulative segment budget settlement (`settleResumedSegmentBudget`, 3 rows)
  let w4BudgetCases : List (String × ResumeBudgetLedger × ResumeBudgetLedger) :=
    [ ( "saved=60/50/1/400/false,seg=50/40/2/350/false"
      , { tokens := 60, estimatedTokens := 50, toolCalls := 1, elapsedWallMs := 400, unmeteredLatched := false }
      , { tokens := 50, estimatedTokens := 40, toolCalls := 2, elapsedWallMs := 350, unmeteredLatched := false } )
    , ( "saved=40/40/1/200/true,seg=30/30/0/150/false"
      , { tokens := 40, estimatedTokens := 40, toolCalls := 1, elapsedWallMs := 200, unmeteredLatched := true }
      , { tokens := 30, estimatedTokens := 30, toolCalls := 0, elapsedWallMs := 150, unmeteredLatched := false } )
    , ( "saved=30/30/0/100/false,seg=0/25/1/120/true"
      , { tokens := 30, estimatedTokens := 30, toolCalls := 0, elapsedWallMs := 100, unmeteredLatched := false }
      , { tokens := 0,  estimatedTokens := 25, toolCalls := 1, elapsedWallMs := 120, unmeteredLatched := true } )
    ]
  let w4BudgetRows := w4BudgetCases.map (fun (lbl, saved, seg) =>
    let settled := settleResumedSegmentBudget saved seg
    mkRow "w4_segment_budget" lbl
      s!"tok={settled.tokens}:est={settled.estimatedTokens}:tools={settled.toolCalls}:wall={settled.elapsedWallMs}:unm={settled.unmeteredLatched}")

  -- W4d: composite child-step & DAG transitive upstream resume (`shouldResumeSkipStepEffective`, 5 rows)
  let w4EffectiveCases :
      List (String × Bool × Bool × List ChildStepDigestPair × List DagResumeNode × Nat × List Nat) :=
    [ ( "cp=true,wf_in=true,child=unchanged,dag=clean"
      , true, true
      , [{ savedFp := 10, currentFp := 10, savedInputHash := 20, currentInputHash := 20 }]
      , [ { stepId := 1, inCheckpointCompleted := true, localDigestMatches := true, dependsOn := [] }
        , { stepId := 2, inCheckpointCompleted := true, localDigestMatches := true, dependsOn := [1] } ]
      , 2, [1] )
    , ( "cp=true,wf_in=true,child=edited,dag=downstream"
      , true, true
      , [{ savedFp := 10, currentFp := 99, savedInputHash := 20, currentInputHash := 20 }]
      , [ { stepId := 1, inCheckpointCompleted := true, localDigestMatches := false, dependsOn := [] }
        , { stepId := 2, inCheckpointCompleted := true, localDigestMatches := true,  dependsOn := [1] } ]
      , 2, [1] )
    , ( "cp=true,wf_in=false,child=unchanged,dag=clean"
      , true, false
      , [{ savedFp := 10, currentFp := 10, savedInputHash := 20, currentInputHash := 20 }]
      , [ { stepId := 1, inCheckpointCompleted := true, localDigestMatches := false, dependsOn := [] }
        , { stepId := 2, inCheckpointCompleted := true, localDigestMatches := false, dependsOn := [1] } ]
      , 2, [1] )
    , ( "cp=true,wf_in=true,child=unchanged,dag=upstream_uncompleted"
      , true, true
      , [{ savedFp := 10, currentFp := 10, savedInputHash := 20, currentInputHash := 20 }]
      , [ { stepId := 1, inCheckpointCompleted := false, localDigestMatches := true, dependsOn := [] }
        , { stepId := 2, inCheckpointCompleted := true,  localDigestMatches := true, dependsOn := [1] } ]
      , 2, [1] )
    , ( "cp=true,wf_in=true,child=unchanged,dag=transitive_3hop"
      , true, true
      , [{ savedFp := 10, currentFp := 10, savedInputHash := 20, currentInputHash := 20 }]
      , [ { stepId := 1, inCheckpointCompleted := true, localDigestMatches := false, dependsOn := [] }
        , { stepId := 2, inCheckpointCompleted := true, localDigestMatches := true,  dependsOn := [1] }
        , { stepId := 3, inCheckpointCompleted := true, localDigestMatches := true,  dependsOn := [2] } ]
      , 3, [2] )
    ]
  let w4EffectiveRows := w4EffectiveCases.map (fun (lbl, hasCp, wfIn, children, dagNodes, targetId, targetDeps) =>
    let inv := settleDagInvalidated dagNodes
    let upHit := dagNodeUpstreamHit inv targetDeps
    let targetComp := (dagNodes.find? (fun n => n.stepId == targetId)).map (·.inCheckpointCompleted) |>.getD false
    let skip := shouldResumeSkipStepEffective hasCp wfIn true true children upHit targetComp
    let invStr := "_".intercalate (inv.map toString)
    mkRow "w4_effective_resume" lbl s!"skip={skip}:inv={invStr}")

  -- W5a: provider wire token-cap completeness (8 rows)
  let w5UsageCases : List (String × WireUsage) :=
    [ ("p=30,c=20,t=50,floor=ok", { prompt := some 30, completion := some 20, rawTotal := some 50, floorVerified := true })
    , ("p=20,c=0,t=20,floor=ok", { prompt := some 20, completion := some 0, rawTotal := some 20, floorVerified := true })
    , ("p=30,c=20,t=0,floor=ok", { prompt := some 30, completion := some 20, rawTotal := some 0, floorVerified := true })
    , ("p=0,c=20,t=20,floor=ok", { prompt := some 0, completion := some 20, rawTotal := some 20, floorVerified := true })
    , ("p=0,c=0,t=0,floor=ok", { prompt := some 0, completion := some 0, rawTotal := some 0, floorVerified := true })
    , ("p=15,c=10,t=none,floor=ok", { prompt := some 15, completion := some 10, rawTotal := none, floorVerified := true })
    , ("p=30,c=20,t=50,floor=fail", { prompt := some 30, completion := some 20, rawTotal := some 50, floorVerified := false })
    , ("p=30,c=20,t=40,floor=ok", { prompt := some 30, completion := some 20, rawTotal := some 40, floorVerified := true })
    ]
  let w5UsageRows := w5UsageCases.map (fun (lbl, u) =>
    let verdict := if isCapComplete u then "complete" else "incomplete"
    mkRow "w5_usage_completeness" lbl verdict)

  -- W5b: capped call settlement & anti-stall latch (6 rows, maxTokens = 100)
  let w5StepCases : List (String × CappedBudgetState × WireUsage × Nat) :=
    [ ( "used=0,unm=false,u=30/20/50,est=90"
      , { used := 0, maxTokens := 100, unmetered := false }
      , { prompt := some 30, completion := some 20, rawTotal := some 50, floorVerified := true }
      , 90 )
    , ( "used=0,unm=false,u=20/0/20,est=240"
      , { used := 0, maxTokens := 100, unmetered := false }
      , { prompt := some 20, completion := some 0, rawTotal := some 20, floorVerified := true }
      , 240 )
    , ( "used=60,unm=false,u=30/30/60,est=60"
      , { used := 60, maxTokens := 100, unmetered := false }
      , { prompt := some 30, completion := some 30, rawTotal := some 60, floorVerified := true }
      , 60 )
    , ( "used=0,unm=false,u=30/20/0,est=0"
      , { used := 0, maxTokens := 100, unmetered := false }
      , { prompt := some 30, completion := some 20, rawTotal := some 0, floorVerified := true }
      , 0 )
    , ( "used=0,unm=false,u=0/20/20,est=0"
      , { used := 0, maxTokens := 100, unmetered := false }
      , { prompt := some 0, completion := some 20, rawTotal := some 20, floorVerified := true }
      , 0 )
    , ( "used=20,unm=true,u=10/10/20,est=20"
      , { used := 20, maxTokens := 100, unmetered := true }
      , { prompt := some 10, completion := some 10, rawTotal := some 20, floorVerified := true }
      , 20 )
    ]
  let w5StepRows := w5StepCases.map (fun (lbl, st, u, est) =>
    let (nxt, cont) := stepCappedCall st u est
    mkRow "w5_capped_step" lbl s!"used={nxt.used}:unm={nxt.unmetered}:cont={cont}")

  -- W6a: workflow outcome evaluation (4 rows)
  let w6OutcomeCases : List (String × List StepOutcomeStatus) :=
    [ ("completed,completed", [.completed, .completed])
    , ("completed,failed_optional", [.completed, .failedOptional])
    , ("completed,failed_required", [.completed, .failedRequired])
    , ("completed,persist_failed", [.completed, .persistFailed])
    ]
  let w6OutcomeRows := w6OutcomeCases.map (fun (lbl, sts) =>
    let v := evaluateWorkflowOutcome sts false
    mkRow "w6_workflow_outcome" lbl v.name)

  -- W6b: headless pause vs --yolo vs safety/budget gates (6 rows)
  let w6GateCases : List (Bool × Bool × PauseGateKind) :=
    [ (false, false, .pauseStep)
    , (true,  false, .pauseStep)
    , (false, true,  .pauseStep)
    , (true,  true,  .pauseStep)
    , (true,  true,  .safetyGate)
    , (true,  true,  .budgetGate)
    ]
  let w6GateRows := w6GateCases.map (fun (tty, yolo, kind) =>
    let dec := evalPauseGate tty yolo kind
    mkRow "w6_pause_gate" s!"tty={tty},yolo={yolo},kind={kind.name}" dec.name)

  -- W6c: DAG wave progress & cycle/failed-dep anti-stall (3 rows)
  let w6DagCases : List (String × DagWaveState) :=
    [ ("pending=2,ready=2,failed_req_dep=false", { pendingCount := 2, readyCount := 2, hasFailedRequiredDep := false })
    , ("pending=2,ready=1,failed_req_dep=true",  { pendingCount := 2, readyCount := 1, hasFailedRequiredDep := true })
    , ("pending=2,ready=0,failed_req_dep=false", { pendingCount := 2, readyCount := 0, hasFailedRequiredDep := false })
    ]
  let w6DagRows := w6DagCases.map (fun (lbl, w) =>
    let out := match stepDagWave w with
      | (.allDone, some n) => s!"all_done:next_pending={n}"
      | (.scheduleReady d, some n) => s!"schedule_ready={d}:next_pending={n}"
      | (.abortFailedDep, _) => "abort_failed_dep:terminated"
      | (.failClosedCycleOrUnsatisfied, _) => "fail_closed_cycle:terminated"
      | (_, none) => "terminated"
    mkRow "w6_dag_wave" lbl out)

  -- W7: shell vetter CWD over-approximation lattice (6 rows)
  let rootInit : List ShellState := [{ cwd := 0, oldpwd := none }]
  let w7Cases : List (String × ShellConstruct) :=
    [ ("seq_cd_sub1",           .cd (.toDir 1))
    , ("subshell_cd_sub1",      .subshell (.cd (.toDir 1)))
    , ("cond_or_cd_sub1",       .condBranch (.cd (.toDir 1)))
    , ("oldpwd_sub1_cd_dash",   .seq (.assignOldpwd 1) .cdDash)
    , ("uninit_cd_dash",        .cdDash)
    , ("func_replay_from_sub1", .seq (.cd (.toDir 1)) (.callFunc (.cd (.relChild 10))))
    ]
  let w7Rows := w7Cases.map (fun (lbl, cmd) =>
    let out := match vetShellConstruct cmd rootInit with
      | none => "rejected"
      | some sts =>
        let names := dedupStrings ((vettedCwdSet sts).map dirIdName)
        s!"cwds={",".intercalate names}"
    mkRow "w7_shell_cwd" lbl out)

  -- W8a: schedule daemon queued_for_agent honesty (3 rows)
  let w8DaemonCases : List (String × List DaemonTickSummary) :=
    [ ("tick(fail=0,queued=0,ok=true)",  [{ failedCount := 0, unexecutedQueuedTasks := 0, tickOk := true }])
    , ("tick(fail=0,queued=1,ok=false)", [{ failedCount := 0, unexecutedQueuedTasks := 1, tickOk := false }])
    , ("ticks(ok_then_queued)",
        [ { failedCount := 0, unexecutedQueuedTasks := 0, tickOk := true }
        , { failedCount := 0, unexecutedQueuedTasks := 1, tickOk := false } ])
    ]
  let w8DaemonRows := w8DaemonCases.map (fun (lbl, ticks) =>
    let st := daemonStatusOf (foldDaemonTicks ticks)
    mkRow "w8_daemon_status" lbl st.name)

  -- W8b: deferred/unconfirmed primary retry fuel & non-reset (4 rows)
  let w8RetryCases : List (String × RetryFuelState × Bool) :=
    [ ("attempt=0,max=3,confirmed=false", { attempt := 0, maxAttempts := 3 }, false)
    , ("attempt=2,max=3,confirmed=false", { attempt := 2, maxAttempts := 3 }, false)
    , ("attempt=3,max=3,confirmed=false", { attempt := 3, maxAttempts := 3 }, false)
    , ("attempt=2,max=3,confirmed=true",  { attempt := 2, maxAttempts := 3 }, true)
    ]
  let w8RetryRows := w8RetryCases.map (fun (lbl, st, conf) =>
    let (nxt, dec) := stepDeferredRetry st conf
    mkRow "w8_retry_fuel" lbl s!"attempt={nxt.attempt}:fuel={retryFuel nxt}:{dec.name}")

  let allRows :=
    w1Rows ++ w2Rows ++ w3Rows ++ w4Rows ++
    w4ValidityRows ++ w4BudgetRows ++ w4EffectiveRows ++
    w5UsageRows ++ w5StepRows ++
    w6OutcomeRows ++ w6GateRows ++ w6DagRows ++
    w7Rows ++
    w8DaemonRows ++ w8RetryRows
  "[" ++ ",".intercalate allRows ++ "]"

end Workflow

#eval Workflow.exportTable
