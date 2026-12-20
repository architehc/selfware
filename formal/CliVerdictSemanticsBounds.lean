/-
  selfware CLI verdict semantics — formal model of the exit-code
  classification in `src/errors.rs` (the `RunEnd` → exit-code mapping,
  including the 2026-12-18 correction that a wall-clock timeout exits
  `EXIT_ERROR` (1), not the user-interrupt code 130) and the config
  precedence + provenance in `src/config/loader.rs` / `src/config/
  provenance.rs` (env overrides file overrides default; the recorded
  source must name the layer that actually supplied the value — the
  property violated by the early "run header named a config file that
  env vars overrode" live-run finding).

  Core Lean 4 only (no Mathlib). Check with: `lean CliVerdictSemanticsBounds.lean`.

  What is proved here:
  * C1 exit codes are classified: exit 0 happens for exactly one
    outcome (Completed) — no failure mode can report success.
  * C2 timeout is not an interrupt: the wall-clock timeout and a
    user interrupt map to distinct exit codes (1 vs 130), pinning the
    CT-9 fix.
  * C3 the typed-failure family is distinct from success: budget and
    config errors never exit 0 or 130.
  * C4 precedence: an environment value always wins over file and
    default; a file value always wins over the default.
  * C5 provenance accuracy: the source recorded by resolution is the
    layer that supplied the value — for every input.
  * C6 resolution is total and deterministic: exactly one source is
    named on every path.
-/

namespace CliVerdictSemantics

/-! ### Exit-code classification -/

inductive RunEnd where
  | completed
  | failed
  | interrupted
  | timedOut
  | budgetError
  | configError
  deriving DecidableEq, Repr

/-- The `errors.rs` mapping (the documented contract). -/
def exitCode : RunEnd → Nat
  | RunEnd.completed => 0
  | RunEnd.failed => 1
  | RunEnd.interrupted => 130
  | RunEnd.timedOut => 1
  | RunEnd.budgetError => 2
  | RunEnd.configError => 2

/-- C1: only Completed exits 0. -/
theorem exit_zero_iff_completed (e : RunEnd) :
    exitCode e = 0 ↔ e = RunEnd.completed := by
  cases e <;> decide

/-- C2: a timeout is not reported as a user interrupt. -/
theorem timeout_ne_interrupt :
    exitCode RunEnd.timedOut ≠ exitCode RunEnd.interrupted := by decide

/-- C3: typed failures never report success or user-interrupt. -/
theorem typed_failure_codes (e : RunEnd)
    (he : e = RunEnd.budgetError ∨ e = RunEnd.configError) :
    exitCode e ≠ 0 ∧ exitCode e ≠ 130 := by
  rcases he with he | he <;> subst he <;> decide

/-! ### Config precedence and provenance -/

inductive Source where
  | default
  | file
  | env
  deriving DecidableEq, Repr

/-- Resolution as in the loader: env, then file, then default — with the
winning layer recorded as provenance. -/
def resolveConfig (envVal fileVal : Option Nat) (dflt : Nat) : Nat × Source :=
  match envVal with
  | some v => (v, Source.env)
  | none =>
      match fileVal with
      | some v => (v, Source.file)
      | none => (dflt, Source.default)

/-- C4a: an env value always wins. -/
theorem env_wins (envVal : Option Nat) (fileVal : Option Nat) (dflt : Nat) :
    envVal = some v → resolveConfig envVal fileVal dflt = (v, Source.env) := by
  intro h
  subst h
  rfl

/-- C4b: a file value wins over the default. -/
theorem file_wins_over_default (fileVal : Option Nat) (dflt : Nat) :
    fileVal = some v → resolveConfig none fileVal dflt = (v, Source.file) := by
  intro h
  subst h
  rfl

/-- C5: the recorded provenance names the layer that supplied the value. -/
theorem provenance_names_supplier (envVal fileVal : Option Nat) (dflt v : Nat)
    (s : Source) (h : resolveConfig envVal fileVal dflt = (v, s)) :
    (s = Source.env → envVal = some v)
    ∧ (s = Source.file → fileVal = some v)
    ∧ (s = Source.default → v = dflt ∧ fileVal = none ∧ envVal = none) := by
  cases envVal with
  | some ve =>
      simp only [resolveConfig] at h
      injection h with h1 h2
      subst h2
      refine ⟨?_, ?_, ?_⟩
      · intro _; rw [h1]
      · intro hs; simp at hs
      · intro hs; simp at hs
  | none =>
      cases fileVal with
      | some vf =>
          simp only [resolveConfig] at h
          injection h with h1 h2
          subst h2
          refine ⟨?_, ?_, ?_⟩
          · intro hs; simp at hs
          · intro _; rw [h1]
          · intro hs; simp at hs
      | none =>
          simp only [resolveConfig] at h
          injection h with h1 h2
          subst h2
          refine ⟨?_, ?_, ?_⟩
          · intro hs; simp at hs
          · intro hs; simp at hs
          · intro _; exact ⟨h1.symm, rfl, rfl⟩

/-- C6: exactly one source is named on every resolution path. -/
theorem resolution_total (envVal fileVal : Option Nat) (dflt : Nat) :
    ∃ v s, resolveConfig envVal fileVal dflt = (v, s) :=
  ⟨(resolveConfig envVal fileVal dflt).1, (resolveConfig envVal fileVal dflt).2, rfl⟩

/-! ### Table export (conformance-table convention) -/

/-- Exit-code and precedence rows for the Rust conformance test. -/
def exportTable : String :=
  let exitRow (e : RunEnd) : String :=
    "{\"outcome\":\"" ++ toString (repr e) ++ "\",\"exit\":" ++ toString (exitCode e) ++ "}"
  let rows := [exitRow RunEnd.completed, exitRow RunEnd.failed, exitRow RunEnd.interrupted,
               exitRow RunEnd.timedOut, exitRow RunEnd.budgetError, exitRow RunEnd.configError]
  "[" ++ String.join (rows.intersperse ",") ++ "]"

#eval CliVerdictSemantics.exportTable

end CliVerdictSemantics
