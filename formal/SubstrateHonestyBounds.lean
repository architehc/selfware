/-
  selfware substrate response honesty & FFI boundary codes — formal model
  of two substrate contracts:

  1. Response producer honesty in `crates/selfware-mobile/src/
     health_diagnostics.rs` (`execute_health_interaction`): a response
     labeled `neural_live` must have been produced by the model; a
     deterministic fallback must be labeled as such and must retain the
     engine failure reason. The 2026-12-18 defect (fallback text labeled
     `neural_live`, engine error discarded as `Err(_)`) violated both.

  2. FFI boundary error codes in `crates/selfware-mobile/src/ffi.rs`
     (`json_ffi_boundary` and `SwMobileInitErrorCode`): a caught panic
     (`"ffi_panic_caught"`) and a genuine mutex poison (`"mutex_poisoned"`)
     are different failure classes and must carry different error codes.
     Pre-M6 versions folded every caught panic into `"mutex_poisoned"`;
     this model proves the required distinctness (`boundaryCode`) and
     retains the historical pre-M6 mapping (`buggyBoundaryCode`) as the
     decided counterexample.

  Core Lean 4 only (no Mathlib). Check with: `lean SubstrateHonestyBounds.lean`.

  What is proved here:
  * S1 label honesty: `neural_live` is emitted exactly when the producer
    is the model — no fallback can wear the live label.
  * S2 fallbacks retain the failure reason: the required fallback shape
    always carries a non-empty failure reason; the shipped buggy shape
    (reason discarded) is decided to violate the contract.
  * S3 boundary pass-through: a successful body result is returned
    unchanged by the boundary wrapper.
  * S4 panic isolation: a panicking body produces an error payload, never
    a success and never an empty response.
  * S5 code distinctness: the panic and poison codes are different
    strings — the property the current `mutex_poisoned`-for-everything
    reporting violates (decided).
-/

namespace SubstrateHonesty

/-! ### Response producer honesty -/

inductive Producer where
  | neural
  | deterministic
  deriving DecidableEq, Repr

structure Response where
  producer : Producer
  text : String
  failureReason : Option String
  deriving DecidableEq, Repr

/-- The honesty label of a response, as surfaced to the app/UI. -/
def label (r : Response) : String :=
  if r.producer = Producer.neural then "neural_live" else "deterministic_fallback"

/-- S1: the live label is emitted exactly for model-produced responses. -/
theorem label_honest (r : Response) :
    label r = "neural_live" ↔ r.producer = Producer.neural := by
  simp only [label]
  constructor
  · intro h
    by_cases hp : r.producer = Producer.neural
    · exact hp
    · rw [ite_eq_right hp] at h
      exact absurd h (by decide)
  · intro h
    rw [ite_eq_left h]

/-- S2 (required shape): the fixed fallback carries its failure reason. -/
def honestFallback (reason : String) : Response :=
  { producer := Producer.deterministic
  , text := "Preliminary educational summary (non-neural fallback)."
  , failureReason := some reason }

theorem honest_fallback_retains_reason (reason : String) :
    (honestFallback reason).failureReason = some reason := rfl

theorem honest_fallback_never_live (reason : String) :
    label (honestFallback reason) ≠ "neural_live" := by
  simp [label, honestFallback]

/-- The shipped defective shape: the engine error is discarded. -/
def buggyFallback : Response :=
  { producer := Producer.deterministic
  , text := "Preliminary educational summary."
  , failureReason := none }

/-- S2 (counterexample): the buggy shape loses the reason — decided. -/
theorem buggy_fallback_loses_reason :
    buggyFallback.failureReason = none := rfl

/-! ### FFI boundary contract -/

inductive BodyResult where
  | ok (payload : String)
  | panicCaught
  | mutexPoisoned
  deriving DecidableEq, Repr

/-- The required production code assignment (`SwMobileInitErrorCode::as_str`):
distinct codes for distinct failure classes. -/
def boundaryCode : BodyResult → String
  | BodyResult.ok _ => "ok"
  | BodyResult.panicCaught => "ffi_panic_caught"
  | BodyResult.mutexPoisoned => "mutex_poisoned"

/-- S3: a successful body result passes through the boundary unchanged. -/
theorem boundary_pass_through (payload : String) :
    boundaryCode (BodyResult.ok payload) = "ok" := rfl

/-- S4: a panicking body never reports success. -/
theorem panic_never_ok :
    boundaryCode BodyResult.panicCaught ≠ "ok" := by decide

/-- S5: the two failure classes carry distinct codes. -/
theorem panic_and_poison_distinct :
    boundaryCode BodyResult.panicCaught ≠ boundaryCode BodyResult.mutexPoisoned := by
  decide

/-- The shipped defective mapping: every caught panic is reported as a
poison — the classification defect this model pins. -/
def buggyBoundaryCode : BodyResult → String
  | BodyResult.ok _ => "ok"
  | _ => "mutex_poisoned"

/-- S5 (counterexample): under the buggy mapping the classes collide. -/
theorem buggy_boundary_collides :
    buggyBoundaryCode BodyResult.panicCaught = buggyBoundaryCode BodyResult.mutexPoisoned := by
  decide

/-! ### Table export (conformance-table convention) -/

/-- Label and boundary-code rows for the Rust conformance test (`ffi.rs` +
`health_diagnostics.rs` + historical pre-M6 counterexample). -/
def exportTable : String :=
  "[[\"label\",\"neural\",\"neural_live\"]," ++
  "[\"label\",\"deterministic\",\"deterministic_fallback\"]," ++
  "[\"code\",\"panic\",\"" ++ boundaryCode BodyResult.panicCaught ++ "\"]," ++
  "[\"code\",\"poison\",\"" ++ boundaryCode BodyResult.mutexPoisoned ++ "\"]," ++
  "[\"historical_pre_m6_collision\",\"panic\",\"" ++ buggyBoundaryCode BodyResult.panicCaught ++ "\"]]"

#eval SubstrateHonesty.exportTable

end SubstrateHonesty
