/-
  selfware FunctionGemma runtime execution bounds — formal model.
  Core Lean 4 only (no Mathlib). Check with `lean FunctionGemmaRuntimeBounds.lean`.

  Models the runtime kernels around the local FunctionGemma-270M router:
  * `src/engine/gguf_loader.rs`: non-finite-logit sampling sentinel and
    greedy/stochastic sampling;
  * `crates/selfware-mobile/src/engine/native_server.rs`: request lifecycle
    (prefill ownership, cancel/error KV+grammar reset, decode), grammar-mask
    fail-closed gates, cache-key reuse, fast-chip token cap, vocab piece cap.

  What is proved:
  * R1 all-non-finite logits halt with `nonFiniteLogits` in every sampling mode
    (never emit token 0); a decided legacy counterexample pins the old bug;
  * R2 finite greedy/stochastic sampling emits a token;
  * R3 decode never emits more than the request budget, exhaustion latches
    `lengthLimit`, and terminal halt states are absorbing;
  * R4 request lifecycle: a fresh request starts with clean KV/grammar;
    prefill is bounded by prompt length and impossible once decoding begins;
    finish-prefill requires exact prefilled prompt length; decode leaves the
    prefilled count and KV state unchanged; cancel/error clears KV + grammar;
    reset clears the request;
  * R5 grammar mask fail-closed: desynced masks halt with `error`, empty masks
    halt with `grammarDeadEnd`;
  * R6 KV cache reuse requires exact model/adapter/quant/grammar-schema/epoch
    key equality;
  * R7 vocab pieces above the 256 KiB limit are rejected; fast-chip
    `effective_max_tokens` stays in `[1, 2]` when fast-chip mode is active.

  `exportTable` emits sampler, decode, request, mask, vocab, fast-chip, cache,
  and legacy-bug rows; `formal/functiongemma_runtime_table.json` is the export.
-/

namespace FunctionGemmaRuntime

/-! ## Sampling: non-finite halt and mode outcomes -/

inductive SamplingMode where
  | greedy
  | stochastic
  deriving DecidableEq, Repr

def SamplingMode.name : SamplingMode → String
  | .greedy => "greedy"
  | .stochastic => "stochastic"

inductive LogitClass where
  | finite
  | allNonFinite
  deriving DecidableEq, Repr

def LogitClass.name : LogitClass → String
  | .finite => "finite"
  | .allNonFinite => "all_non_finite"

inductive StopReason where
  | eog
  | lengthLimit
  | cancelled
  | error
  | nonFiniteLogits
  | grammarDeadEnd
  deriving DecidableEq, Repr

def StopReason.name : StopReason → String
  | .eog => "eog"
  | .lengthLimit => "length_limit"
  | .cancelled => "cancelled"
  | .error => "error"
  | .nonFiniteLogits => "non_finite_logits"
  | .grammarDeadEnd => "grammar_dead_end"

inductive SampleOutcome where
  | token (id : Nat)
  | halt (reason : StopReason)
  deriving DecidableEq, Repr

def SampleOutcome.name : SampleOutcome → String
  | .token id => s!"token:{id}"
  | .halt reason => s!"halt:{reason.name}"

def sampleDecision (mode : SamplingMode) (cls : LogitClass) : SampleOutcome :=
  match cls with
  | .allNonFinite => .halt .nonFiniteLogits
  | .finite =>
      match mode with
      | .greedy => .token 0
      | .stochastic => .token 1

theorem all_non_finite_halts_every_mode (mode : SamplingMode) :
    sampleDecision mode .allNonFinite = .halt .nonFiniteLogits := by
  cases mode <;> rfl

theorem finite_sampling_emits_token (mode : SamplingMode) :
    ∃ id, sampleDecision mode .finite = .token id := by
  cases mode
  · exact ⟨0, rfl⟩
  · exact ⟨1, rfl⟩

/-- Legacy bug shape: the old greedy path returned token 0 on all-non-finite
    logits instead of halting. The fixed sampler must disagree with it. -/
def legacyGreedyDecision (cls : LogitClass) : SampleOutcome :=
  match cls with
  | .finite => .token 0
  | .allNonFinite => .token 0

theorem shipped_bug_legacy_greedy_all_non_finite_returns_token_zero :
    legacyGreedyDecision .allNonFinite = .token 0 := rfl

theorem fixed_sampler_refuses_legacy_all_non_finite :
    legacyGreedyDecision .allNonFinite ≠ sampleDecision .greedy .allNonFinite := by
  decide

/-! ## Decode token budget and terminal latching -/

structure DecodeState where
  budget : Nat
  emitted : Nat
  halted : Option StopReason
  deriving DecidableEq, Repr

def initDecode (budget : Nat) : DecodeState :=
  { budget := budget, emitted := 0, halted := none }

def stepDecode (st : DecodeState) (outcome : SampleOutcome) : DecodeState :=
  match st.halted with
  | some _ => st
  | none =>
      if st.emitted ≥ st.budget then
        { st with halted := some .lengthLimit }
      else
        match outcome with
        | .halt reason => { st with halted := some reason }
        | .token _ => { st with emitted := st.emitted + 1 }

def runDecode (st : DecodeState) (outcomes : List SampleOutcome) : DecodeState :=
  outcomes.foldl stepDecode st

theorem step_decode_never_exceeds_budget (st : DecodeState) (outcome : SampleOutcome)
    (h : st.emitted ≤ st.budget) :
    (stepDecode st outcome).emitted ≤ (stepDecode st outcome).budget ∧
      (stepDecode st outcome).budget = st.budget := by
  cases hHalted : st.halted with
  | some r => simp [stepDecode, hHalted, h]
  | none =>
      by_cases hFull : st.emitted ≥ st.budget
      · simp [stepDecode, hHalted, hFull, h]
      · cases outcome <;> simp [stepDecode, hHalted, hFull, h] <;> omega

theorem decode_budget_exhaustion_halts (st : DecodeState) (outcome : SampleOutcome)
    (hHalted : st.halted = none) (hFull : st.emitted ≥ st.budget) :
    stepDecode st outcome = { st with halted := some .lengthLimit } := by
  simp [stepDecode, hHalted, hFull]

theorem decode_halt_outcome_sets_reason (st : DecodeState) (reason : StopReason)
    (hHalted : st.halted = none) (hNotFull : ¬ st.emitted ≥ st.budget) :
    stepDecode st (.halt reason) = { st with halted := some reason } := by
  simp [stepDecode, hHalted, hNotFull]

theorem decode_token_increments_emitted (st : DecodeState) (id : Nat)
    (hHalted : st.halted = none) (hNotFull : ¬ st.emitted ≥ st.budget) :
    stepDecode st (.token id) = { st with emitted := st.emitted + 1 } := by
  simp [stepDecode, hHalted, hNotFull]

theorem decode_terminal_is_absorbing (st : DecodeState) (reason : StopReason)
    (outcome : SampleOutcome) (h : st.halted = some reason) :
    stepDecode st outcome = st := by
  simp [stepDecode, h]

theorem run_decode_never_exceeds_budget (st : DecodeState) (outcomes : List SampleOutcome)
    (h : st.emitted ≤ st.budget) :
    (runDecode st outcomes).emitted ≤ (runDecode st outcomes).budget ∧
      (runDecode st outcomes).budget = st.budget := by
  induction outcomes generalizing st with
  | nil => simpa [runDecode] using h
  | cons x xs ih =>
      have hstep := step_decode_never_exceeds_budget st x h
      have hrec := ih (stepDecode st x) hstep.1
      have hEq : runDecode st (x :: xs) = runDecode (stepDecode st x) xs := rfl
      rw [hEq]
      exact ⟨hrec.1, hrec.2.trans hstep.2⟩

/-! ## Request lifecycle: prefill ownership, cancel reset, decode -/

inductive RequestPhase where
  | idle
  | prefilling
  | decoding
  | halted
  deriving DecidableEq, Repr

def RequestPhase.name : RequestPhase → String
  | .idle => "idle"
  | .prefilling => "prefilling"
  | .decoding => "decoding"
  | .halted => "halted"

inductive RequestEvent where
  | beginRequest (tokens : Nat)
  | prefillChunk (tokens : Nat)
  | finishPrefill
  | decode
  | cancelOrError
  | reset
  deriving DecidableEq, Repr

def RequestEvent.name : RequestEvent → String
  | .beginRequest n => s!"begin:{n}"
  | .prefillChunk n => s!"prefill:{n}"
  | .finishPrefill => "finish_prefill"
  | .decode => "decode"
  | .cancelOrError => "cancel_or_error"
  | .reset => "reset"

structure RequestState where
  phase : RequestPhase
  promptLen : Nat
  prefilled : Nat
  kvPopulated : Bool
  grammarActive : Bool
  deriving DecidableEq, Repr

inductive RequestStep where
  | accepted (state : RequestState)
  | rejected
  deriving DecidableEq, Repr

def stepRequest (s : RequestState) (ev : RequestEvent) : RequestStep :=
  match ev with
  | .beginRequest n =>
      match s.phase with
      | .idle =>
          .accepted { phase := .prefilling, promptLen := n, prefilled := 0,
                      kvPopulated := false, grammarActive := false }
      | _ => .rejected
  | .prefillChunk n =>
      match s.phase with
      | .prefilling =>
          if s.prefilled + n ≤ s.promptLen then
            .accepted { s with prefilled := s.prefilled + n }
          else
            .rejected
      | _ => .rejected
  | .finishPrefill =>
      match s.phase with
      | .prefilling =>
          if s.prefilled = s.promptLen then
            .accepted { s with phase := .decoding, kvPopulated := true, grammarActive := true }
          else
            .rejected
      | _ => .rejected
  | .decode =>
      match s.phase with
      | .decoding => .accepted s
      | _ => .rejected
  | .cancelOrError =>
      .accepted { s with phase := .halted, prefilled := 0,
                         kvPopulated := false, grammarActive := false }
  | .reset =>
      .accepted { phase := .idle, promptLen := 0, prefilled := 0,
                  kvPopulated := false, grammarActive := false }

theorem begin_request_starts_fresh_prefill (s : RequestState) (n : Nat)
    (hIdle : s.phase = .idle) :
    stepRequest s (.beginRequest n) =
      .accepted { phase := .prefilling, promptLen := n, prefilled := 0,
                  kvPopulated := false, grammarActive := false } := by
  simp [stepRequest, hIdle]

theorem prefill_requires_prefilling_phase (s : RequestState) (n : Nat)
    (hNotPrefilling : s.phase ≠ .prefilling) :
    stepRequest s (.prefillChunk n) = .rejected := by
  cases s.phase <;> simp_all [stepRequest]

theorem prefill_rejected_after_decoding_started (s : RequestState) (n : Nat)
    (hDecoding : s.phase = .decoding) :
    stepRequest s (.prefillChunk n) = .rejected := by
  simp [stepRequest, hDecoding]

theorem accepted_prefill_bounded_by_prompt (s s' : RequestState) (n : Nat)
    (hStep : stepRequest s (.prefillChunk n) = .accepted s') :
    s'.prefilled = s.prefilled + n ∧ s'.prefilled ≤ s'.promptLen ∧ s'.phase = s.phase := by
  cases hPhase : s.phase with
  | prefilling =>
      by_cases hFit : s.prefilled + n ≤ s.promptLen
      · simp [stepRequest, hPhase, hFit] at hStep
        rcases hStep with rfl
        exact ⟨rfl, hFit, rfl⟩
      · simp [stepRequest, hPhase, hFit] at hStep
  | _ => simp [stepRequest, hPhase] at hStep

theorem finish_prefill_requires_exact_prompt (s s' : RequestState)
    (hStep : stepRequest s .finishPrefill = .accepted s') :
    s.phase = .prefilling ∧ s.prefilled = s.promptLen ∧
      s'.phase = .decoding ∧ s'.prefilled = s.prefilled ∧
      s'.kvPopulated = true ∧ s'.grammarActive = true := by
  cases hPhase : s.phase with
  | prefilling =>
      by_cases hExact : s.prefilled = s.promptLen
      · simp [stepRequest, hPhase, hExact] at hStep
        rcases hStep with rfl
        simp [hPhase, hExact]
      · simp [stepRequest, hPhase, hExact] at hStep
  | _ => simp [stepRequest, hPhase] at hStep

theorem decode_preserves_prefill_and_kv (s s' : RequestState)
    (h : stepRequest s .decode = .accepted s') :
    s'.prefilled = s.prefilled ∧ s'.kvPopulated = s.kvPopulated ∧
      s'.grammarActive = s.grammarActive := by
  cases hPhase : s.phase <;> simp [stepRequest, hPhase] at h
  rcases h with rfl
  exact ⟨rfl, rfl, rfl⟩

theorem decode_only_allowed_while_decoding (s s' : RequestState)
    (_h : stepRequest s .decode = .accepted s') :
    s.phase = .decoding := by
  cases hPhase : s.phase <;> simp [stepRequest, hPhase] at _h ⊢

theorem cancel_or_error_clears_kv_and_grammar (s s' : RequestState)
    (hStep : stepRequest s .cancelOrError = .accepted s') :
    s'.phase = .halted ∧ s'.prefilled = 0 ∧
      s'.kvPopulated = false ∧ s'.grammarActive = false := by
  simp [stepRequest] at hStep
  rcases hStep with rfl
  exact ⟨rfl, rfl, rfl, rfl⟩

theorem reset_clears_request (s s' : RequestState)
    (hStep : stepRequest s .reset = .accepted s') :
    s'.phase = .idle ∧ s'.promptLen = 0 ∧ s'.prefilled = 0 ∧
      s'.kvPopulated = false ∧ s'.grammarActive = false := by
  simp [stepRequest] at hStep
  rcases hStep with rfl
  exact ⟨rfl, rfl, rfl, rfl, rfl⟩

/-! ## Grammar-mask gate, cache key, vocab and fast-chip caps -/

inductive MaskStatus where
  | ok
  | desynced
  | emptyMask
  deriving DecidableEq, Repr

def MaskStatus.name : MaskStatus → String
  | .ok => "ok"
  | .desynced => "desynced"
  | .emptyMask => "empty_mask"

inductive MaskGateDecision where
  | allowToken
  | halt (reason : StopReason)
  deriving DecidableEq, Repr

def MaskGateDecision.name : MaskGateDecision → String
  | .allowToken => "allow_token"
  | .halt reason => s!"halt:{reason.name}"

def maskGate (status : MaskStatus) : MaskGateDecision :=
  match status with
  | .ok => .allowToken
  | .desynced => .halt .error
  | .emptyMask => .halt .grammarDeadEnd

theorem mask_gate_ok_allows : maskGate .ok = .allowToken := by
  rfl

theorem mask_gate_desynced_halts : maskGate .desynced = .halt .error := rfl

theorem mask_gate_empty_halts : maskGate .emptyMask = .halt .grammarDeadEnd := rfl

theorem mask_gate_fail_closed (status : MaskStatus)
    (h : status ≠ .ok) : ∃ reason, maskGate status = .halt reason := by
  cases status
  · contradiction
  · exact ⟨.error, rfl⟩
  · exact ⟨.grammarDeadEnd, rfl⟩

structure CacheKey where
  modelId : Nat
  adapterId : Nat
  quantPrecision : Nat
  grammarSchema : Nat
  contextEpoch : Nat
  deriving DecidableEq, Repr

def cacheReusable (current cached : CacheKey) : Bool :=
  decide (current = cached)

theorem cache_reuse_requires_full_key (current cached : CacheKey)
    (h : cacheReusable current cached = true) : current = cached := by
  exact of_decide_eq_true h

theorem cache_mismatch_not_reusable (current cached : CacheKey)
    (h : current ≠ cached) : cacheReusable current cached = false := by
  unfold cacheReusable
  exact decide_eq_false_iff_not.mpr h

def vocabPieceLimit : Nat := 256 * 1024
def fastChipTokenLimit : Nat := 2

def acceptVocabPiece (len : Nat) : Bool :=
  decide (len ≤ vocabPieceLimit)

theorem vocab_piece_at_limit_accepted :
    acceptVocabPiece vocabPieceLimit = true := by decide

theorem oversized_vocab_piece_rejected (len : Nat) (h : len > vocabPieceLimit) :
    acceptVocabPiece len = false := by
  unfold acceptVocabPiece
  have hNot : ¬ (len ≤ vocabPieceLimit) := by omega
  exact decide_eq_false_iff_not.mpr hNot

/-- `effective_max_tokens` for fast-chip / chip-mode requests: clamp to `[1, 2]`.
    Non-fast-chip requests pass through the caller's requested cap. -/
def effectiveMaxTokens (fastChip : Bool) (requested : Nat) : Nat :=
  if fastChip then
    let clamped := min requested fastChipTokenLimit
    if clamped = 0 then 1 else clamped
  else requested

theorem fast_chip_effective_max_tokens_in_range (requested : Nat) :
    1 ≤ effectiveMaxTokens true requested ∧ effectiveMaxTokens true requested ≤ 2 := by
  unfold effectiveMaxTokens
  simp only [ite_true]
  by_cases h0 : requested = 0
  · subst h0
    decide
  · by_cases h1 : requested = 1
    · subst h1
      decide
    · have hge : 2 ≤ requested := by omega
      have hmin : min requested fastChipTokenLimit = 2 := by
        unfold fastChipTokenLimit
        exact Nat.min_eq_right hge
      rw [hmin]
      decide

/-! ## Exports -/

def boolText (b : Bool) : String := if b then "true" else "false"

def optionReasonName : Option StopReason → String
  | none => "none"
  | some r => r.name

def allSamplingModes : List SamplingMode := [.greedy, .stochastic]
def allLogitClasses : List LogitClass := [.finite, .allNonFinite]

def samplerRows : List String :=
  allSamplingModes.foldr (fun mode acc1 =>
    allLogitClasses.foldr (fun cls acc2 =>
      s!"[\"sampler\",\"mode={mode.name};logits={cls.name}\",\"{(sampleDecision mode cls).name}\"]" :: acc2) acc1) []

def legacyBugRows : List String :=
  [ s!"[\"legacy_bug\",\"legacy_greedy_all_non_finite\",\"{(legacyGreedyDecision .allNonFinite).name}\"]",
    s!"[\"legacy_bug\",\"fixed_greedy_all_non_finite\",\"{(sampleDecision .greedy .allNonFinite).name}\"]" ]

def decodeOutcomeNames : List SampleOutcome :=
  [.token 0, .halt .nonFiniteLogits, .halt .eog]

def decodeRows : List String :=
  let budgets := [0, 1, 2]
  let outcomes := decodeOutcomeNames
  let rowsForBudget (budget : Nat) : List String :=
    let emittedValues := List.range (budget + 1)
    emittedValues.foldr (fun emitted acc1 =>
      outcomes.foldr (fun outcome acc2 =>
        let st : DecodeState := { budget := budget, emitted := emitted, halted := none }
        let next := stepDecode st outcome
        s!"[\"decode\",\"budget={budget};emitted={emitted};halted=none;outcome={outcome.name}\",\"emitted={next.emitted};halted={optionReasonName next.halted}\"]" :: acc2) acc1) []
  let absorbing :=
    let st : DecodeState := { budget := 2, emitted := 1, halted := some .eog }
    let next := stepDecode st (.token 0)
    [ s!"[\"decode\",\"budget=2;emitted=1;halted=eog;outcome=token:0\",\"emitted={next.emitted};halted={optionReasonName next.halted}\"]" ]
  (budgets.foldr (fun b acc => rowsForBudget b ++ acc) []) ++ absorbing

def requestStateSpec (s : RequestState) : String :=
  s!"phase={s.phase.name};prompt={s.promptLen};prefilled={s.prefilled};kv={boolText s.kvPopulated};grammar={boolText s.grammarActive}"

def requestOutcomeName : RequestStep → String
  | .rejected => "rejected"
  | .accepted s => s!"accepted:{requestStateSpec s}"

def sampleRequestStates : List RequestState :=
  [ { phase := .idle, promptLen := 0, prefilled := 0, kvPopulated := false, grammarActive := false },
    { phase := .prefilling, promptLen := 4, prefilled := 2, kvPopulated := false, grammarActive := false },
    { phase := .prefilling, promptLen := 4, prefilled := 4, kvPopulated := false, grammarActive := false },
    { phase := .decoding, promptLen := 4, prefilled := 4, kvPopulated := true, grammarActive := true },
    { phase := .halted, promptLen := 4, prefilled := 0, kvPopulated := false, grammarActive := false } ]

def sampleRequestEvents : List RequestEvent :=
  [.beginRequest 4, .prefillChunk 2, .finishPrefill, .decode, .cancelOrError, .reset]

def requestRows : List String :=
  sampleRequestStates.foldr (fun st acc1 =>
    sampleRequestEvents.foldr (fun ev acc2 =>
      s!"[\"request\",\"{requestStateSpec st};event={ev.name}\",\"{requestOutcomeName (stepRequest st ev)}\"]" :: acc2) acc1) []

def allMaskStatuses : List MaskStatus := [.ok, .desynced, .emptyMask]

def maskRows : List String :=
  allMaskStatuses.map (fun status =>
    s!"[\"mask\",\"status={status.name}\",\"{(maskGate status).name}\"]")

def vocabLengths : List Nat := [0, vocabPieceLimit, vocabPieceLimit + 1]

def vocabRows : List String :=
  vocabLengths.map (fun len =>
    s!"[\"vocab\",\"piece_len={len}\",\"{if acceptVocabPiece len then "accepted" else "rejected"}\"]")

def fastChipRequests : List Nat := [0, 1, 2, 5]

def fastChipRows : List String :=
  fastChipRequests.foldr (fun requested acc1 =>
    s!"[\"fast_chip\",\"requested={requested}\",\"max={effectiveMaxTokens true requested}\"]" ::
      s!"[\"fast_chip\",\"non_fast_requested={requested}\",\"max={effectiveMaxTokens false requested}\"]" :: acc1) []

def cacheRow (label : String) (current cached : CacheKey) : String :=
  s!"[\"cache\",\"{label}\",\"{if cacheReusable current cached then "reuse" else "reset"}\"]"

def baseCacheKey : CacheKey :=
  { modelId := 1, adapterId := 2, quantPrecision := 3, grammarSchema := 4, contextEpoch := 5 }

def cacheRows : List String :=
  [ cacheRow "same_all_fields" baseCacheKey baseCacheKey,
    cacheRow "different_model" baseCacheKey { baseCacheKey with modelId := 9 },
    cacheRow "different_adapter" baseCacheKey { baseCacheKey with adapterId := 9 },
    cacheRow "different_quant" baseCacheKey { baseCacheKey with quantPrecision := 9 },
    cacheRow "different_grammar_schema" baseCacheKey { baseCacheKey with grammarSchema := 9 },
    cacheRow "different_context_epoch" baseCacheKey { baseCacheKey with contextEpoch := 9 } ]

def exportTable : String :=
  let rows := samplerRows ++ legacyBugRows ++ decodeRows ++ requestRows
    ++ maskRows ++ vocabRows ++ fastChipRows ++ cacheRows
  "[" ++ ",".intercalate rows ++ "]"

end FunctionGemmaRuntime

#eval FunctionGemmaRuntime.exportTable
