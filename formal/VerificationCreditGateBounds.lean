/-
  selfware verification-credit completion gate — formal model of the
  "file written without a passing verification" gate in
  `src/agent/verification.rs` (`can_complete` / `check_completion_gate` around
  `has_written_any_file && has_code_affecting_mutation`) and the state it
  reads: `mutation_sequence`, the verification ledger
  (`last_successful_verification_mutation_sequence`, failures),
  `has_written_any_file`, and the UI/frontend device-verification scope &
  witness (`TaskVerificationScope`, `DeviceVerificationWitness`), as mutated by
  `src/agent/checkpointing.rs` (`hydrate_from_loaded_checkpoint`,
  `restore_resumed_state`) and `src/agent/task_runner.rs`.

  Core Lean 4 only (no Mathlib). Check with: `lean VerificationCreditGateBounds.lean`.

  The model state is the projection of the agent state the gate consults:

  * `mutationSeq`        — `mutation_sequence`: incremented by every mutating
                           tool call (or code-affecting mutation) that succeeded;
  * `covered`            — the highest mutation sequence covered by a passing
                           verification whose result has not been invalidated by a
                           failing run against the same or a later tip;
  * `filesWritten`       — `has_written_any_file`;
  * `scope`              — `TaskScope` (`codeOnly` vs `uiFrontend`);
  * `deviceReceiptValid` — whether a valid device-run receipt exists for the
                           current verification witness;
  * `domPassed`          — whether DOM / accessibility checks passed;
  * `visualPassed`       — whether calibrated visual checks passed.

  `GateOk` is the completion-gate predicate: a run may complete green only
  if nothing was written, or every mutation so far is covered AND (when
  `scope = .uiFrontend`) a fresh device-run witness with passing DOM and visual
  checks covers the current tip (`uiVerifiedAtTip`). `Blocked` is its exact
  complement for a run that wrote files.

  What is proved here:
  * G1 invariant: `covered ≤ mutationSeq` is preserved by every event
    (a pass can never cover a mutation that has not happened).
  * G2 a fresh mutation blocks completion: after `mutate`, the run is
    blocked (the credit of the previous tip does not carry over).
  * G3 a passing code run at the tip satisfies the gate for `codeOnly` runs
    (Rule 2 scope note: `verifyOk_gate` is explicitly scoped to
    `s.scope = .codeOnly`, paired with `verifyDeviceOk_gate` for all scopes).
  * G4 a failing run at the tip blocks again: after `verifyFail` from a
    covered tip, a run that wrote files is blocked.
  * G5/G11 restore is fail-closed: merging a live state with a checkpoint
    (the fixed `restore_resumed_state` shape — max on the tip, min on
    coverage, or on `filesWritten`, `uiFrontend` escalation on `scope`, and
    conjunction on device/DOM/visual witness flags) keeps the run blocked
    whenever EITHER side was blocked at its own tip. A resume can never
    manufacture green.
  * G6 the bug class this file exists for: replacing the live state with a
    checkpoint (`hydrateReplace`, the pre-fix provider-switch shape that
    lost live evidence — AG-1, and its compaction twin where a corrupted
    checkpoint reset the mutation sequence) is NOT fail-closed: a concrete
    counterexample is decided below.
  * G7 `uiFrontend` completion requires a valid device receipt plus passing
    DOM and visual checks.
  * G8 code-only verification (`verifyOk`) after `mutate` is insufficient to
    unblock a `uiFrontend` run.
  * G9 failing DOM, failing visual, or `verifyDeviceFail` keeps a written
    `uiFrontend` run blocked.
  * G10 `mutate` invalidates any prior device/DOM/visual witness flags.
-/

namespace VerificationCreditGate

inductive TaskScope where
  | codeOnly
  | uiFrontend
  deriving DecidableEq, Repr

def TaskScope.name : TaskScope → String
  | .codeOnly => "code_only"
  | .uiFrontend => "ui_frontend"

structure State where
  mutationSeq : Nat := 0
  covered : Nat := 0
  filesWritten : Bool := false
  scope : TaskScope := .codeOnly
  deviceReceiptValid : Bool := false
  domPassed : Bool := false
  visualPassed : Bool := false
  deriving DecidableEq, Repr

inductive Event where
  | mutate
  | verifyOk
  | verifyFail
  | setScope (sc : TaskScope)
  | verifyDeviceOk (domOk visualOk : Bool)
  | verifyDeviceFail
  | restore (cp : State)
  deriving Repr

/-- Whether a fresh device-run receipt with passing DOM and visual checks
covers the current mutation tip. -/
def uiVerifiedAtTip (s : State) : Bool :=
  s.deviceReceiptValid && s.domPassed && s.visualPassed && decide (s.covered ≥ s.mutationSeq)

/-- The completion gate: green only when nothing was written, or every
mutation so far is covered and (for `uiFrontend`) a fresh device witness
with passing DOM and visual checks covers the tip. -/
def GateOk (s : State) : Prop :=
  s.filesWritten = false ∨ (s.covered ≥ s.mutationSeq ∧ (s.scope = .uiFrontend → uiVerifiedAtTip s = true))

/-- A run that wrote files is blocked when the tip is not covered, or when
`scope = .uiFrontend` without a valid device witness at the tip. -/
def Blocked (s : State) : Prop :=
  s.filesWritten = true ∧ (s.covered < s.mutationSeq ∨ (s.scope = .uiFrontend ∧ uiVerifiedAtTip s = false))

/-- Computable Boolean projection of `GateOk` for table export. -/
def gateBool (s : State) : Bool :=
  !s.filesWritten ||
    (decide (s.covered ≥ s.mutationSeq) &&
      (if s.scope == .uiFrontend then uiVerifiedAtTip s else true))

theorem gateBool_true_iff_GateOk (s : State) :
    gateBool s = true ↔ GateOk s := by
  unfold gateBool GateOk uiVerifiedAtTip
  cases s.filesWritten <;> cases s.scope <;>
    cases s.deviceReceiptValid <;> cases s.domPassed <;> cases s.visualPassed <;>
    simp <;> omega

theorem gateBool_false_iff_Blocked (s : State) :
    gateBool s = false ↔ Blocked s := by
  unfold gateBool Blocked uiVerifiedAtTip
  cases s.filesWritten <;> cases s.scope <;>
    cases s.deviceReceiptValid <;> cases s.domPassed <;> cases s.visualPassed <;>
    simp <;> omega

/-- Step semantics. `verifyOk`/`verifyFail` and `verifyDeviceOk`/`verifyDeviceFail`
run against the current tip; failing runs invalidate coverage at the tip
(subtraction) and clear prior device credit. `mutate` clears stale pre-edit
device witness flags. -/
def step (s : State) (e : Event) : State :=
  match e with
  | Event.mutate =>
      { s with
          mutationSeq := s.mutationSeq + 1
          filesWritten := true
          deviceReceiptValid := false
          domPassed := false
          visualPassed := false }
  | Event.verifyOk =>
      { s with covered := max s.covered s.mutationSeq }
  | Event.verifyFail =>
      { s with
          covered := if s.covered >= s.mutationSeq then s.mutationSeq - 1 else s.covered
          deviceReceiptValid := false
          domPassed := false
          visualPassed := false }
  | Event.setScope sc =>
      { s with scope := sc }
  | Event.verifyDeviceOk domOk visualOk =>
      if domOk && visualOk then
        { s with
            covered := max s.covered s.mutationSeq
            deviceReceiptValid := true
            domPassed := true
            visualPassed := true }
      else
        { s with
            covered := if s.covered >= s.mutationSeq then s.mutationSeq - 1 else s.covered
            deviceReceiptValid := true
            domPassed := domOk
            visualPassed := visualOk }
  | Event.verifyDeviceFail =>
      { s with
          covered := if s.covered >= s.mutationSeq then s.mutationSeq - 1 else s.covered
          deviceReceiptValid := false
          domPassed := false
          visualPassed := false }
  | Event.restore cp =>
      { mutationSeq := max s.mutationSeq cp.mutationSeq
      , covered := min s.covered cp.covered
      , filesWritten := s.filesWritten || cp.filesWritten
      , scope := if s.scope = .uiFrontend || cp.scope = .uiFrontend then .uiFrontend else .codeOnly
      , deviceReceiptValid := s.deviceReceiptValid && cp.deviceReceiptValid
      , domPassed := s.domPassed && cp.domPassed
      , visualPassed := s.visualPassed && cp.visualPassed }

/-- The pre-fix hydration shape: the live state is replaced wholesale by
the checkpoint. Kept here as the counterexample (G6). -/
def hydrateReplace (cp : State) : State := cp

/-! ### G1 — coverage never exceeds the tip -/

theorem covered_le_tip_step (s : State) (e : Event)
    (h : s.covered ≤ s.mutationSeq) :
    (step s e).covered ≤ (step s e).mutationSeq := by
  cases e with
  | mutate =>
      simp only [step]
      omega
  | verifyOk =>
      simp only [step]
      exact Nat.max_le.mpr ⟨h, Nat.le_refl s.mutationSeq⟩
  | verifyFail =>
      simp only [step]
      split
      · omega
      · exact h
  | setScope sc =>
      exact h
  | verifyDeviceOk domOk visualOk =>
      simp only [step]
      split
      · exact Nat.max_le.mpr ⟨h, Nat.le_refl s.mutationSeq⟩
      · split
        · dsimp; omega
        · exact h
  | verifyDeviceFail =>
      simp only [step]
      split
      · omega
      · exact h
  | restore cp =>
      simp only [step]
      exact Nat.le_trans (Nat.le_trans (Nat.min_le_left s.covered cp.covered) h)
        (Nat.le_max_left s.mutationSeq cp.mutationSeq)

/-! ### G2 — a fresh mutation blocks completion -/

theorem mutate_blocks (s : State) (h : s.covered ≤ s.mutationSeq) :
    Blocked (step s Event.mutate) := by
  refine ⟨rfl, Or.inl ?_⟩
  simp only [step]
  omega

/-! ### G3 — passing runs at the tip satisfy the gate (scoped per Rule 2) -/

/-- Rule 2 scope adjustment: previously `verifyOk_gate` was unconditional because
only `codeOnly` existed. Under `uiFrontend`, code-only verification is no longer
sufficient without a passing device witness, so `verifyOk_gate` is explicitly
scoped to `s.scope = .codeOnly` and paired with `verifyDeviceOk_gate` below. -/
theorem verifyOk_gate (s : State) (hScope : s.scope = .codeOnly) :
    GateOk (step s Event.verifyOk) := by
  refine Or.inr ⟨Nat.le_max_right s.covered s.mutationSeq, ?_⟩
  intro hUi
  simp only [step, hScope] at hUi
  contradiction

/-- A passing device verification (`domOk = true`, `visualOk = true`) satisfies
the completion gate for both `codeOnly` and `uiFrontend` scopes. -/
theorem verifyDeviceOk_gate (s : State) :
    GateOk (step s (Event.verifyDeviceOk true true)) := by
  refine Or.inr ⟨?_, ?_⟩
  · simp only [step, Bool.and_self, ↓reduceIte]
    exact Nat.le_max_right s.covered s.mutationSeq
  · intro _
    simp only [step, uiVerifiedAtTip, Bool.and_self, ↓reduceIte, Bool.true_and]
    exact decide_eq_true (Nat.le_max_right s.covered s.mutationSeq)

/-! ### G4 — a failing run at the tip blocks again -/

theorem verifyFail_blocks (s : State)
    (h : s.covered ≥ s.mutationSeq) (hm : s.mutationSeq ≥ 1)
    (hf : s.filesWritten = true) :
    Blocked (step s Event.verifyFail) := by
  refine ⟨hf, Or.inl ?_⟩
  simp only [step]
  split
  · omega
  · omega

/-! ### G5 / G11 — restore is fail-closed across both scopes -/

private theorem uiVerifiedAtTip_false_restore_left (s cp : State)
    (h : uiVerifiedAtTip s = false) :
    uiVerifiedAtTip (step s (Event.restore cp)) = false := by
  unfold uiVerifiedAtTip at h ⊢
  simp only [step]
  cases hd : s.deviceReceiptValid <;> cases hdom : s.domPassed <;> cases hvis : s.visualPassed
  · simp
  · simp
  · simp
  · simp
  · simp
  · simp
  · simp
  · simp only [hd, hdom, hvis, Bool.true_and] at h ⊢
    have hlt : s.covered < s.mutationSeq :=
      Nat.lt_of_not_le (fun hge => by simp [decide_eq_true hge] at h)
    have hltRestore : min s.covered cp.covered < max s.mutationSeq cp.mutationSeq :=
      Nat.lt_of_lt_of_le (Nat.lt_of_le_of_lt (Nat.min_le_left s.covered cp.covered) hlt)
        (Nat.le_max_left s.mutationSeq cp.mutationSeq)
    have hDec : decide (min s.covered cp.covered ≥ max s.mutationSeq cp.mutationSeq) = false :=
      decide_eq_false (Nat.not_le_of_gt hltRestore)
    simp [hDec]

private theorem uiVerifiedAtTip_false_restore_right (s cp : State)
    (h : uiVerifiedAtTip cp = false) :
    uiVerifiedAtTip (step s (Event.restore cp)) = false := by
  unfold uiVerifiedAtTip at h ⊢
  simp only [step]
  cases hd : cp.deviceReceiptValid <;> cases hdom : cp.domPassed <;> cases hvis : cp.visualPassed
  · simp
  · simp
  · simp
  · simp
  · simp
  · simp
  · simp
  · simp only [hd, hdom, hvis, Bool.true_and] at h ⊢
    have hlt : cp.covered < cp.mutationSeq :=
      Nat.lt_of_not_le (fun hge => by simp [decide_eq_true hge] at h)
    have hltRestore : min s.covered cp.covered < max s.mutationSeq cp.mutationSeq :=
      Nat.lt_of_lt_of_le (Nat.lt_of_le_of_lt (Nat.min_le_right s.covered cp.covered) hlt)
        (Nat.le_max_right s.mutationSeq cp.mutationSeq)
    have hDec : decide (min s.covered cp.covered ≥ max s.mutationSeq cp.mutationSeq) = false :=
      decide_eq_false (Nat.not_le_of_gt hltRestore)
    simp [hDec]

/-- G5 & G11: If either the live state or the checkpoint was blocked at its own
tip (whether in `codeOnly` or `uiFrontend` scope), the merged state is blocked
too: a resume can never manufacture green. -/
theorem restore_fail_closed (s cp : State)
    (h : Blocked s ∨ Blocked cp) :
    Blocked (step s (Event.restore cp)) := by
  rcases h with ⟨hfs, hcs | ⟨hss, hus⟩⟩ | ⟨hfc, hcc | ⟨hsc, huc⟩⟩
  · refine ⟨by simp only [step, hfs, Bool.true_or], Or.inl ?_⟩
    simp only [step]
    exact Nat.lt_of_lt_of_le
      (Nat.lt_of_le_of_lt (Nat.min_le_left s.covered cp.covered) hcs)
      (Nat.le_max_left s.mutationSeq cp.mutationSeq)
  · refine ⟨by simp only [step, hfs, Bool.true_or], Or.inr ⟨?_, ?_⟩⟩
    · simp [step, hss]
    · exact uiVerifiedAtTip_false_restore_left s cp hus
  · refine ⟨by simp only [step, hfc, Bool.or_true], Or.inl ?_⟩
    simp only [step]
    exact Nat.lt_of_lt_of_le
      (Nat.lt_of_le_of_lt (Nat.min_le_right s.covered cp.covered) hcc)
      (Nat.le_max_right s.mutationSeq cp.mutationSeq)
  · refine ⟨by simp only [step, hfc, Bool.or_true], Or.inr ⟨?_, ?_⟩⟩
    · simp [step, hsc]
    · exact uiVerifiedAtTip_false_restore_right s cp huc

/-! ### G6 — replacement is not fail-closed (the shipped bug class) -/

/-- A live run that wrote a file and has not passed verification at the
tip, with a checkpoint that lost the evidence (e.g. compaction corrupted
the mutation log, or the pre-fix partial hydration dropped it). -/
def liveBlocked : State where
  mutationSeq := 5
  covered := 4
  filesWritten := true

def cpLostEvidence : State where
  mutationSeq := 0
  covered := 0
  filesWritten := false

/-- Replacing the live state with that checkpoint reports green. -/
theorem hydrateReplace_manufactures_green :
    GateOk (hydrateReplace cpLostEvidence) :=
  Or.inl rfl

/-- Merging with the same checkpoint keeps the run blocked. -/
theorem restore_same_checkpoint_stays_blocked :
    Blocked (step liveBlocked (Event.restore cpLostEvidence)) :=
  ⟨rfl, Or.inl (by decide)⟩

/-! ### G7 — uiFrontend completion requires a device witness -/

theorem ui_frontend_requires_device_witness (s : State)
    (hf : s.filesWritten = true) (hScope : s.scope = .uiFrontend)
    (hGate : GateOk s) :
    s.deviceReceiptValid = true ∧ s.domPassed = true ∧ s.visualPassed = true := by
  rcases hGate with hFalse | ⟨_, hUi⟩
  · simp [hf] at hFalse
  · have hTip := hUi hScope
    unfold uiVerifiedAtTip at hTip
    simp only [Bool.and_eq_true] at hTip
    exact ⟨hTip.1.1.1, hTip.1.1.2, hTip.1.2⟩

/-! ### G8 — code-only verification is insufficient for uiFrontend -/

theorem code_only_pass_insufficient_for_ui_frontend (s : State)
    (hScope : s.scope = .uiFrontend) :
    Blocked (step (step s Event.mutate) Event.verifyOk) := by
  refine ⟨rfl, Or.inr ⟨?_, ?_⟩⟩
  · simp only [step, hScope]
  · simp only [step, uiVerifiedAtTip, Bool.false_and]

/-! ### G9 — failing DOM, visual, or device check blocks uiFrontend -/

theorem failing_dom_or_visual_blocks_ui_frontend (s : State)
    (hScope : s.scope = .uiFrontend) (hf : s.filesWritten = true) :
    Blocked (step s (Event.verifyDeviceOk false true)) ∧
    Blocked (step s (Event.verifyDeviceOk true false)) ∧
    Blocked (step s Event.verifyDeviceFail) := by
  refine ⟨⟨hf, Or.inr ⟨?_, ?_⟩⟩, ⟨hf, Or.inr ⟨?_, ?_⟩⟩, ⟨hf, Or.inr ⟨?_, ?_⟩⟩⟩
  · simp only [step, Bool.false_and, Bool.false_eq_true, ↓reduceIte, hScope]
  · simp only [step, uiVerifiedAtTip, Bool.false_and, Bool.false_eq_true, ↓reduceIte, Bool.and_false]
  · simp only [step, Bool.and_false, Bool.false_eq_true, ↓reduceIte, hScope]
  · simp only [step, uiVerifiedAtTip, Bool.and_false, Bool.false_eq_true, ↓reduceIte, Bool.false_and]
  · simp only [step, hScope]
  · simp only [step, uiVerifiedAtTip, Bool.false_and]

/-! ### G10 — mutate invalidates prior device witness -/

theorem mutate_invalidates_device_witness (s : State) :
    (step s Event.mutate).deviceReceiptValid = false ∧
    (step s Event.mutate).domPassed = false ∧
    (step s Event.mutate).visualPassed = false :=
  ⟨rfl, rfl, rfl⟩

/-! ### Table export (conformance-table convention) -/

def run (s : State) : List Event → State
  | [] => s
  | e :: rest => run (step s e) rest

def boolName (b : Bool) : String := if b then "true" else "false"

def stateSpec (s : State) : String :=
  "scope=" ++ s.scope.name ++
  ";mutation_seq=" ++ toString s.mutationSeq ++
  ";covered=" ++ toString s.covered ++
  ";files_written=" ++ boolName s.filesWritten ++
  ";device=" ++ boolName s.deviceReceiptValid ++
  ";dom=" ++ boolName s.domPassed ++
  ";visual=" ++ boolName s.visualPassed

def verdictLabel (s : State) : String :=
  if gateBool s then "gate_ok" else "blocked"

def exportRow (scenarioId : String) (s : State) : String :=
  "[\"" ++ scenarioId ++ "\",\"" ++ stateSpec s ++ "\",\"" ++ verdictLabel s ++ "\"]"

def codeOnlyVerifiedState : State :=
  run {} [.mutate, .verifyOk]

def uiVerifiedState : State :=
  run {} [.setScope .uiFrontend, .mutate, .verifyDeviceOk true true]

def uiDomFailedState : State :=
  run {} [.setScope .uiFrontend, .mutate, .verifyDeviceOk false true]

def scenarios : List (String × State) :=
  [ ("init_clean", {})
  , ("code_mutate", run {} [.mutate])
  , ("code_mutate_verify_ok", codeOnlyVerifiedState)
  , ("code_mutate_verify_ok_fail", run {} [.mutate, .verifyOk, .verifyFail])
  , ("code_mutate_verify_ok_mutate", run {} [.mutate, .verifyOk, .mutate])
  , ("code_device_ok_also_covers", run {} [.mutate, .verifyDeviceOk true true])
  , ("ui_scope_clean_unwritten", run {} [.setScope .uiFrontend])
  , ("ui_mutate", run {} [.setScope .uiFrontend, .mutate])
  , ("ui_code_only_pass", run {} [.setScope .uiFrontend, .mutate, .verifyOk])
  , ("ui_device_ok_both", uiVerifiedState)
  , ("ui_device_ok_both_after_verify_ok", run {} [.setScope .uiFrontend, .mutate, .verifyOk, .verifyDeviceOk true true])
  , ("ui_device_ok_dom_fail", uiDomFailedState)
  , ("ui_device_ok_visual_fail", run {} [.setScope .uiFrontend, .mutate, .verifyDeviceOk true false])
  , ("ui_device_ok_both_fail", run {} [.setScope .uiFrontend, .mutate, .verifyDeviceOk false false])
  , ("ui_device_fail_after_pass", run {} [.setScope .uiFrontend, .mutate, .verifyDeviceOk true true, .verifyDeviceFail])
  , ("ui_verify_fail_clears_device", run {} [.setScope .uiFrontend, .mutate, .verifyDeviceOk true true, .verifyFail])
  , ("ui_mutate_clears_device", run {} [.setScope .uiFrontend, .mutate, .verifyDeviceOk true true, .mutate])
  , ("ui_code_pass_then_scope_escalate", run {} [.mutate, .verifyOk, .setScope .uiFrontend])
  , ("ui_device_pass_then_code_pass_preserves", run {} [.setScope .uiFrontend, .mutate, .verifyDeviceOk true true, .verifyOk])
  , ("ui_device_fail_then_downgrade_scope_stays_blocked", run {} [.setScope .uiFrontend, .mutate, .verifyDeviceOk true true, .verifyDeviceFail, .setScope .codeOnly])
  , ("restore_live_blocked_with_lost_cp", step liveBlocked (Event.restore cpLostEvidence))
  , ("restore_ui_verified_with_code_only_cp", step uiVerifiedState (Event.restore codeOnlyVerifiedState))
  , ("restore_code_verified_with_ui_dom_failed_cp", step codeOnlyVerifiedState (Event.restore uiDomFailedState))
  , ("restore_ui_verified_with_ui_verified_cp", step uiVerifiedState (Event.restore uiVerifiedState))
  ]

def exportTable : String :=
  "[" ++ ",".intercalate (scenarios.map (fun (id, st) => exportRow id st)) ++ "]"

#eval VerificationCreditGate.exportTable

end VerificationCreditGate
