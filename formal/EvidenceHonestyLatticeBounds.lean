/-
  selfware evidence/honesty lattice — formal model.
  Core Lean 4 only (no Mathlib). Check with `lean EvidenceHonestyLatticeBounds.lean`.

  Models the evidence discipline behind AGENTS.md Rules 3 and 4, shared by the
  CLI readiness ladder, mobile zero-egress badges, onboarding quests, Model
  Doctor receipts, and release evidence:

  * `EvidenceLevel` is the ordered lattice Unmeasured < Declared < Measured <
    Verified; `levelJoin` is the least upper bound.
  * `Witness` records the independent facts available: a declaration, a live
    probe, a measured counter, an actually-zero measured value, an OS-level
    socket measurement, and a signed receipt.
  * `deriveLevel` grants Measured only with counter + zero + OS-socket
    witnesses, and Verified only with those plus a live probe and signed
    receipt. A declaration alone never yields Measured/Verified.
  * `ReadinessStage` mirrors `boot::state_machine::ReadinessEvidenceLevel`
    (6 stages, rank `none`/`0..4`, badge strings, and coding-ready only at
    `firstTaskVerified`).

  What is proved:
  * E1 lattice join is idempotent, commutative, associative, and rank-maximal;
  * E2 Verified implies all five witness facts; Measured/Verified imply the
    measured-zero witness;
  * E3 a declaration alone can never become Measured or Verified;
  * E4 only FirstTaskVerified is coding-ready (all five earlier stages are not);
  * E5 Unmeasured has no rank while every configured/verified stage has one.

  `exportTable` emits 16 lattice rows, 9 witness scenarios, and 6 readiness
  rows; `formal/evidence_honesty_lattice_table.json` is that export.
-/

namespace EvidenceHonestyLattice

inductive EvidenceLevel where
  | unmeasured
  | declared
  | measured
  | verified
  deriving DecidableEq, Repr

def EvidenceLevel.name : EvidenceLevel → String
  | .unmeasured => "unmeasured"
  | .declared => "declared"
  | .measured => "measured"
  | .verified => "verified"

def EvidenceLevel.rank : EvidenceLevel → Nat
  | .unmeasured => 0
  | .declared => 1
  | .measured => 2
  | .verified => 3

/-- Least upper bound of two evidence levels. -/
def levelJoin (a b : EvidenceLevel) : EvidenceLevel :=
  if a.rank ≥ b.rank then a else b

theorem levelJoin_rank (a b : EvidenceLevel) :
    (levelJoin a b).rank = max a.rank b.rank := by
  cases a <;> cases b <;> decide

theorem levelJoin_idempotent (a : EvidenceLevel) : levelJoin a a = a := by
  cases a <;> decide

theorem levelJoin_comm (a b : EvidenceLevel) : levelJoin a b = levelJoin b a := by
  cases a <;> cases b <;> decide

theorem levelJoin_assoc (a b c : EvidenceLevel) :
    levelJoin (levelJoin a b) c = levelJoin a (levelJoin b c) := by
  cases a <;> cases b <;> cases c <;> decide

theorem levelJoin_monotone_left (a b : EvidenceLevel) :
    a.rank ≤ (levelJoin a b).rank := by
  cases a <;> cases b <;> decide

theorem levelJoin_monotone_right (a b : EvidenceLevel) :
    b.rank ≤ (levelJoin a b).rank := by
  cases a <;> cases b <;> decide

/-- Independent witness facts. A missing measurement is `false`, never assumed. -/
structure Witness where
  declarationPresent : Bool
  liveProbePassed : Bool
  counterMeasured : Bool
  measuredZero : Bool
  osSocketMeasured : Bool
  signedReceiptValid : Bool
  deriving DecidableEq, Repr

def hasMeasuredZeroWitness (w : Witness) : Bool :=
  w.counterMeasured && w.measuredZero && w.osSocketMeasured

def hasVerifiedWitness (w : Witness) : Bool :=
  w.signedReceiptValid && w.liveProbePassed && hasMeasuredZeroWitness w

/-- Derive the strongest honest claim supported by the available witnesses. -/
def deriveLevel (w : Witness) : EvidenceLevel :=
  if hasVerifiedWitness w then .verified
  else if hasMeasuredZeroWitness w then .measured
  else if w.declarationPresent then .declared
  else .unmeasured

theorem deriveLevel_verified_iff (w : Witness) :
    deriveLevel w = .verified ↔ hasVerifiedWitness w = true := by
  rcases w with ⟨decl, live, measured, zero, os, receipt⟩
  cases decl <;> cases live <;> cases measured <;> cases zero <;> cases os <;> cases receipt <;>
    simp [deriveLevel, hasVerifiedWitness, hasMeasuredZeroWitness]

theorem verified_implies_full_witness (w : Witness)
    (h : deriveLevel w = .verified) :
    w.signedReceiptValid = true ∧ w.liveProbePassed = true ∧
      w.counterMeasured = true ∧ w.measuredZero = true ∧
      w.osSocketMeasured = true := by
  rcases w with ⟨decl, live, measured, zero, os, receipt⟩
  cases decl <;> cases live <;> cases measured <;> cases zero <;> cases os <;> cases receipt <;>
    simp_all [deriveLevel, hasVerifiedWitness, hasMeasuredZeroWitness]

theorem measured_or_verified_implies_counter (w : Witness)
    (h : deriveLevel w = .measured ∨ deriveLevel w = .verified) :
    w.counterMeasured = true ∧ w.measuredZero = true ∧ w.osSocketMeasured = true := by
  rcases w with ⟨decl, live, measured, zero, os, receipt⟩
  cases decl <;> cases live <;> cases measured <;> cases zero <;> cases os <;> cases receipt <;>
    simp_all [deriveLevel, hasVerifiedWitness, hasMeasuredZeroWitness]

theorem declaration_alone_never_measured_or_verified
    (w : Witness) (hDecl : w.declarationPresent = true)
    (hNoLive : w.liveProbePassed = false)
    (hNoReceipt : w.signedReceiptValid = false)
    (hNoCounter : w.counterMeasured = false) :
    deriveLevel w = .declared := by
  rcases w with ⟨decl, live, measured, zero, os, receipt⟩
  cases decl <;> cases live <;> cases measured <;> cases zero <;> cases os <;> cases receipt <;>
    simp_all [deriveLevel, hasVerifiedWitness, hasMeasuredZeroWitness]

theorem unmeasured_has_no_measured_witness (w : Witness)
    (h : deriveLevel w = .unmeasured) :
    hasMeasuredZeroWitness w = false := by
  rcases w with ⟨decl, live, measured, zero, os, receipt⟩
  cases decl <;> cases live <;> cases measured <;> cases zero <;> cases os <;> cases receipt <;>
    simp_all [deriveLevel, hasVerifiedWitness, hasMeasuredZeroWitness]

/-! ## Readiness ladder matching `ReadinessEvidenceLevel` -/

inductive ReadinessStage where
  | unmeasured
  | unconfigured
  | configWrittenUnverified
  | endpointVerified
  | toolUseVerified
  | firstTaskVerified
  deriving DecidableEq, Repr

def ReadinessStage.name : ReadinessStage → String
  | .unmeasured => "unmeasured"
  | .unconfigured => "unconfigured"
  | .configWrittenUnverified => "config_written_unverified"
  | .endpointVerified => "endpoint_verified"
  | .toolUseVerified => "tool_use_verified"
  | .firstTaskVerified => "first_task_verified"

def ReadinessStage.badge : ReadinessStage → String
  | .unmeasured => "UNMEASURED"
  | .unconfigured => "UNCONFIGURED"
  | .configWrittenUnverified => "CONFIG_WRITTEN_UNVERIFIED"
  | .endpointVerified => "ENDPOINT_VERIFIED"
  | .toolUseVerified => "TOOL_USE_VERIFIED"
  | .firstTaskVerified => "FIRST_TASK_VERIFIED"

def ReadinessStage.rank : ReadinessStage → Option Nat
  | .unmeasured => none
  | .unconfigured => some 0
  | .configWrittenUnverified => some 1
  | .endpointVerified => some 2
  | .toolUseVerified => some 3
  | .firstTaskVerified => some 4

def ReadinessStage.codingReady : ReadinessStage → Bool
  | .firstTaskVerified => true
  | _ => false

theorem only_first_task_stage_is_coding_ready (s : ReadinessStage) :
    s.codingReady = true ↔ s = .firstTaskVerified := by
  cases s <;> decide

theorem unmeasured_stage_has_no_rank :
    ReadinessStage.unmeasured.rank = none := rfl

theorem configured_stages_have_rank (s : ReadinessStage)
    (h : s ≠ .unmeasured) :
    ∃ n, s.rank = some n := by
  cases s <;> simp_all [ReadinessStage.rank]

theorem readiness_rank_monotone_exact (s : ReadinessStage) :
    (s = .unmeasured → s.rank = none) ∧
      (s = .unconfigured → s.rank = some 0) ∧
      (s = .configWrittenUnverified → s.rank = some 1) ∧
      (s = .endpointVerified → s.rank = some 2) ∧
      (s = .toolUseVerified → s.rank = some 3) ∧
      (s = .firstTaskVerified → s.rank = some 4) := by
  cases s <;> decide

/-! ## Exhaustive exports -/

def boolName (b : Bool) : String := if b then "true" else "false"

def optionNatText : Option Nat → String
  | none => "none"
  | some n => toString n

def allLevels : List EvidenceLevel :=
  [.unmeasured, .declared, .measured, .verified]

def latticeRows : List String :=
  allLevels.foldr (fun a acc1 =>
    allLevels.foldr (fun b acc2 =>
      s!"[\"lattice\",\"{a.name}+{b.name}\",\"{(levelJoin a b).name}\"]" :: acc2) acc1) []

structure WitnessScenario where
  name : String
  witness : Witness
  deriving Repr

def witnessScenarios : List WitnessScenario :=
  [ { name := "fresh_unmeasured", witness := { declarationPresent := false, liveProbePassed := false, counterMeasured := false, measuredZero := false, osSocketMeasured := false, signedReceiptValid := false } },
    { name := "declared_only", witness := { declarationPresent := true, liveProbePassed := false, counterMeasured := false, measuredZero := false, osSocketMeasured := false, signedReceiptValid := false } },
    { name := "measured_without_os_socket", witness := { declarationPresent := true, liveProbePassed := false, counterMeasured := true, measuredZero := true, osSocketMeasured := false, signedReceiptValid := false } },
    { name := "measured_zero_with_os_socket", witness := { declarationPresent := false, liveProbePassed := false, counterMeasured := true, measuredZero := true, osSocketMeasured := true, signedReceiptValid := false } },
    { name := "verified_all_witnesses", witness := { declarationPresent := true, liveProbePassed := true, counterMeasured := true, measuredZero := true, osSocketMeasured := true, signedReceiptValid := true } },
    { name := "receipt_without_live_probe", witness := { declarationPresent := true, liveProbePassed := false, counterMeasured := true, measuredZero := true, osSocketMeasured := true, signedReceiptValid := true } },
    { name := "live_probe_without_receipt", witness := { declarationPresent := true, liveProbePassed := true, counterMeasured := true, measuredZero := true, osSocketMeasured := true, signedReceiptValid := false } },
    { name := "receipt_only", witness := { declarationPresent := true, liveProbePassed := false, counterMeasured := false, measuredZero := false, osSocketMeasured := false, signedReceiptValid := true } },
    { name := "zero_value_without_measurement", witness := { declarationPresent := false, liveProbePassed := false, counterMeasured := false, measuredZero := true, osSocketMeasured := false, signedReceiptValid := false } } ]

def witnessRows : List String :=
  witnessScenarios.map (fun s =>
    s!"[\"witness\",\"{s.name}\",\"{(deriveLevel s.witness).name}\"]")

def allReadinessStages : List ReadinessStage :=
  [.unmeasured, .unconfigured, .configWrittenUnverified, .endpointVerified,
   .toolUseVerified, .firstTaskVerified]

def readinessSpec (s : ReadinessStage) : String :=
  s!"rank={optionNatText s.rank};badge={s.badge};coding_ready={boolName s.codingReady}"

def readinessRows : List String :=
  allReadinessStages.map (fun s =>
    s!"[\"readiness\",\"{s.name}\",\"{readinessSpec s}\"]")

def exportTable : String :=
  "[" ++ ",".intercalate (latticeRows ++ witnessRows ++ readinessRows) ++ "]"

end EvidenceHonestyLattice

#eval EvidenceHonestyLattice.exportTable
