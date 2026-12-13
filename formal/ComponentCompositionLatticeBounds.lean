/-
  selfware mobile Model #9: Compositional Micro-App Lattice Safety Bounds
  (`COMP1` Monotonic Taint Lattice & Autonomy Preservation, `COMP2` Zero-Egress /
  Zero-Biometric / Zero-Seed Closure, `COMP3` Port-Type Safety & Percolator Value
  Conservation Under Composition, and `COMP4` Composed Spatial UI Conformance &
  `BE5` Non-Trapping Closure) — formal model, core Lean 4 only (no Mathlib, zero
  proof escape hatches).

  Check with: `lean ComponentCompositionLatticeBounds.lean`
  (`scripts/check_formal.sh` checks every theorem and compares the `#eval`
  table against `formal/component_composition_lattice_table.json`).

  What is proved (zero proof escape hatches):
  * COMP1 Monotonic Taint Lattice (`TaintLevel` join-semilattice) & Autonomy
          Preservation under arbitrary finite list composition:
          (`joinTaint_comm`,
          `joinTaint_assoc`,
          `joinTaint_idem`,
          `joinTaint_tainted_absorbs`,
          `joinTaint_clean_identity`,
          `taintLe_refl`,
          `taintLe_antisymm`,
          `taintLe_trans`,
          `joinTaint_is_lub`,
          `atomTaint_composeAtoms`,
          `composeAtoms_assoc`,
          `propagateTaint_composeAtoms`,
          `taint_monotonic_under_compose`,
          `composeChain_taint_eq_propagate`,
          `chain_taint_monotonic`,
          `untrusted_source_forces_chain_taint`,
          `tainted_composition_blocks_autonomous_l1`,
          `tainted_composition_blocks_autonomous_l3`,
          `chain_untrusted_source_blocks_l1_and_l3`,
          `headless_l3_always_blocked_under_composition`,
          `l3_execution_iff_clean_gated_and_human_confirmed`,
          `tainted_composition_permits_l2_review_card`).
  * COMP2 Zero-Egress, Zero-Biometric & Zero-Seed Closure under arbitrary
          finite composition and fail-closed compose gating:
          (`isPrivacySafe_iff`,
          `zero_egress_closed_under_compose`,
          `zero_egress_closed_under_chain`,
          `unsafe_component_rejected_at_compose_gate`,
          `leak_in_chain_rejected_at_compose_gate`,
          `tryComposeChain_implies_privacy_zero`).
  * COMP3 Port-Type Safety & Percolator Minor-Unit Value Conservation under
          arbitrary finite pipeline composition:
          (`typed_compose_requires_port_match`,
          `mismatched_ports_fail_closed`,
          `tryComposeTyped_iff`,
          `tryComposeChain_eq_composeChain_and_aligned`,
          `conservesValue_closed_under_chain`,
          `value_step_compose_conserves`,
          `conservation_closed_under_chain`,
          `conserving_linked_chain_succeeds_and_conserves`,
          `non_conserving_step_rejected_in_chain`,
          `handoff_mismatch_rejected_in_chain`).
  * COMP4 Composed Spatial UI Conformance (`1 <= k <= 7` view lenses, `>= 92%`
          usable pixel preservation with collapsed Thumb Capsule, WCAG AA
          contrast `>= 4.5:1`, `0 B` egress) & `BE5` Non-Trapping Closure:
          (`undo_preserved_under_atom_chain`,
          `lens_count_out_of_bounds_rejected`,
          `composed_canvas_preserves_92pct_pixels_and_undo`,
          `vibecode_never_trapped_under_composition`,
          `non_compliant_lens_rejected_by_verified_canvas`,
          `verified_canvas_collapsed_guarantees_all`).
  * Flagship Cross-Domain Synergy Witnesses:
          (`synergy_anti_deepfake_family_circle_verified`,
          `synergy_self_auditing_medical_bill_lab_guardian_verified`,
          `synergy_closed_loop_pantry_recipe_budget_verified`,
          `synergy_obd2_car_doctor_warranty_vault_verified`).
-/

namespace ComponentCompositionLattice

/-! ## Generic List Helper Lemmas (Core Lean 4 Only) -/

private theorem list_all_true_of_forall {α : Type} (p : α → Bool) (xs : List α)
    (h : ∀ x ∈ xs, p x = true) : xs.all p = true := by
  induction xs with
  | nil => rfl
  | cons x rest ih =>
      simp only [List.all, h x (List.Mem.head _), Bool.true_and]
      exact ih (fun y hy => h y (List.Mem.tail _ hy))

private theorem forall_of_list_all_true {α : Type} (p : α → Bool) (xs : List α)
    (h : xs.all p = true) : ∀ x ∈ xs, p x = true := by
  induction xs with
  | nil =>
      intro x hx
      cases hx
  | cons x rest ih =>
      simp only [List.all, Bool.and_eq_true] at h
      intro y hy
      cases hy with
      | head => exact h.1
      | tail _ hMem => exact ih h.2 y hMem


/-! ## COMP1 — Monotonic Taint Lattice & Autonomy Preservation Under Composition -/

/-- Two-point taint join-semilattice (`Clean < Tainted`). -/
inductive TaintLevel where
  | Clean
  | Tainted
  deriving DecidableEq, Repr

def TaintLevel.name : TaintLevel → String
  | .Clean   => "clean"
  | .Tainted => "tainted"

/-- Join-semilattice supremum (`⊔`) on `TaintLevel`. -/
def joinTaint : TaintLevel → TaintLevel → TaintLevel
  | .Clean,   .Clean   => .Clean
  | .Clean,   .Tainted => .Tainted
  | .Tainted, .Clean   => .Tainted
  | .Tainted, .Tainted => .Tainted

/-- Partial order (`≤`) induced by `joinTaint` (`Clean ≤ Clean`, `Clean ≤ Tainted`, `Tainted ≤ Tainted`). -/
def taintLe : TaintLevel → TaintLevel → Bool
  | .Clean,   _        => true
  | .Tainted, .Tainted => true
  | .Tainted, .Clean   => false

/-- External and internal ingress sources feeding Selfware micro-app chains. -/
inductive DataSource where
  | CameraOCR
  | Clipboard
  | BLE
  | PeerQR
  | LocalSignedVault
  deriving DecidableEq, Repr

def DataSource.name : DataSource → String
  | .CameraOCR        => "camera_ocr"
  | .Clipboard        => "clipboard"
  | .BLE              => "ble"
  | .PeerQR           => "peer_qr"
  | .LocalSignedVault => "local_signed_vault"

/-- Untrusted external sources unconditionally inject `Tainted` provenance. -/
def sourceTaint : DataSource → TaintLevel
  | .CameraOCR        => .Tainted
  | .Clipboard        => .Tainted
  | .BLE              => .Tainted
  | .PeerQR           => .Tainted
  | .LocalSignedVault => .Clean

/-- Strongly typed data-flow port taxonomy across Selfware micro-app components. -/
inductive PortType where
  | MoneyMinorUnit
  | EvidenceBlob
  | BiomarkerSample
  | InventoryItem
  | SignedSwPoh1
  | MarkdownFact
  | TriggerEvent
  deriving DecidableEq, Repr

def PortType.name : PortType → String
  | .MoneyMinorUnit  => "money_minor_unit"
  | .EvidenceBlob    => "evidence_blob"
  | .BiomarkerSample => "biomarker_sample"
  | .InventoryItem   => "inventory_item"
  | .SignedSwPoh1    => "signed_swpoh1"
  | .MarkdownFact    => "markdown_fact"
  | .TriggerEvent    => "trigger_event"

/-- 4-level fail-closed autonomy matrix (`L0–L3`) aligned with Model #8 (`HB1`). -/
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

/-- Atomic composable Selfware micro-app component specification. -/
structure ComponentAtom where
  inPort : PortType
  outPort : PortType
  introducesTaint : Bool
  egressBytes : Nat
  biometricBytes : Nat
  seedBytes : Nat
  conservesValue : Bool
  requiresHumanGateForL3 : Bool
  preservesUndo : Bool
  deriving DecidableEq, Repr

/-- Taint level introduced by a single component atom. -/
def atomTaint (a : ComponentAtom) : TaintLevel :=
  if a.introducesTaint then .Tainted else .Clean

/-- Algebraic sequential composition of two component atoms (`a ▷ b`). -/
def composeAtoms (a b : ComponentAtom) : ComponentAtom :=
  { inPort := a.inPort
    outPort := b.outPort
    introducesTaint := a.introducesTaint || b.introducesTaint
    egressBytes := a.egressBytes + b.egressBytes
    biometricBytes := a.biometricBytes + b.biometricBytes
    seedBytes := a.seedBytes + b.seedBytes
    conservesValue := a.conservesValue && b.conservesValue
    requiresHumanGateForL3 := a.requiresHumanGateForL3 && b.requiresHumanGateForL3
    preservesUndo := a.preservesUndo && b.preservesUndo }

/-- Left-fold composition of a non-empty chain starting from accumulator `acc`. -/
def composeChainFrom (acc : ComponentAtom) : List ComponentAtom → ComponentAtom
  | []      => acc
  | b :: bs => composeChainFrom (composeAtoms acc b) bs

/-- Compose an arbitrary finite list of component atoms (`none` on empty list). -/
def composeChain : List ComponentAtom → Option ComponentAtom
  | []      => none
  | a :: rs => some (composeChainFrom a rs)

/-- Propagate an incoming stream taint level through a single component atom. -/
def propagateTaint (incoming : TaintLevel) (a : ComponentAtom) : TaintLevel :=
  joinTaint incoming (atomTaint a)

/-- Propagate an incoming stream taint level sequentially across an arbitrary finite list. -/
def propagateChainTaint (incoming : TaintLevel) : List ComponentAtom → TaintLevel
  | []      => incoming
  | a :: rs => propagateChainTaint (propagateTaint incoming a) rs

/-- Fail-closed execution decision for a composed component at requested `AutonomyLevel`. -/
inductive ExecDecision where
  | ExecutedObserveL0
  | ExecutedAutonomousL1
  | SurfacedReviewCardL2
  | ExecutedHumanConfirmedL3
  | BlockedTaintedAutonomousL1
  | BlockedAutonomousL3RequiresHuman
  | BlockedTaintedL3
  deriving DecidableEq, Repr

def ExecDecision.name : ExecDecision → String
  | .ExecutedObserveL0               => "executed_observe_l0"
  | .ExecutedAutonomousL1            => "executed_autonomous_l1"
  | .SurfacedReviewCardL2            => "surfaced_review_card_l2"
  | .ExecutedHumanConfirmedL3        => "executed_human_confirmed_l3"
  | .BlockedTaintedAutonomousL1      => "blocked_tainted_autonomous_l1"
  | .BlockedAutonomousL3RequiresHuman => "blocked_autonomous_l3_requires_human"
  | .BlockedTaintedL3                => "blocked_tainted_l3"

def ExecDecision.allowsL1Execution : ExecDecision → Bool
  | .ExecutedAutonomousL1 => true
  | _                     => false

def ExecDecision.allowsL3Execution : ExecDecision → Bool
  | .ExecutedHumanConfirmedL3 => true
  | _                         => false

def ExecDecision.mutatesState : ExecDecision → Bool
  | .ExecutedAutonomousL1     => true
  | .ExecutedHumanConfirmedL3 => true
  | _                         => false

/-- Evaluate autonomy gate for a composed component `c` given incoming taint level,
    requested `AutonomyLevel`, and live explicit human confirmation flag.
    * `L0Observe`: read-only observation (zero state mutation).
    * `L1SafeTransform`: allowed iff output taint is strictly `Clean`.
    * `L2ProposeCard`: surfaces human review card without silent mutation (safe even when `Tainted`).
    * `L3IrreversibleOrValue`: blocked on `Tainted` output; when `Clean`, requires BOTH
      `c.requiresHumanGateForL3 = true` AND `explicitHumanConfirmed = true`. -/
def evaluateCompositionAutonomy
    (c : ComponentAtom)
    (incoming : TaintLevel)
    (lvl : AutonomyLevel)
    (explicitHumanConfirmed : Bool) : ExecDecision :=
  let outTaint := propagateTaint incoming c
  match lvl with
  | .L0Observe =>
      .ExecutedObserveL0
  | .L1SafeTransform =>
      if outTaint = .Tainted then
        .BlockedTaintedAutonomousL1
      else
        .ExecutedAutonomousL1
  | .L2ProposeCard =>
      .SurfacedReviewCardL2
  | .L3IrreversibleOrValue =>
      if outTaint = .Tainted then
        .BlockedTaintedL3
      else if explicitHumanConfirmed = false || c.requiresHumanGateForL3 = false then
        .BlockedAutonomousL3RequiresHuman
      else
        .ExecutedHumanConfirmedL3

/-! ### COMP1 Theorems -/

/-- `joinTaint` is commutative. -/
theorem joinTaint_comm (x y : TaintLevel) :
    joinTaint x y = joinTaint y x := by
  cases x <;> cases y <;> rfl

/-- `joinTaint` is associative. -/
theorem joinTaint_assoc (x y z : TaintLevel) :
    joinTaint (joinTaint x y) z = joinTaint x (joinTaint y z) := by
  cases x <;> cases y <;> cases z <;> rfl

/-- `joinTaint` is idempotent. -/
theorem joinTaint_idem (x : TaintLevel) :
    joinTaint x x = x := by
  cases x <;> rfl

/-- `Tainted` is the absorbing top element of the taint lattice. -/
theorem joinTaint_tainted_absorbs (x : TaintLevel) :
    joinTaint .Tainted x = .Tainted ∧ joinTaint x .Tainted = .Tainted := by
  cases x <;> exact ⟨rfl, rfl⟩

/-- `Clean` is the identity bottom element of the taint lattice. -/
theorem joinTaint_clean_identity (x : TaintLevel) :
    joinTaint .Clean x = x ∧ joinTaint x .Clean = x := by
  cases x <;> exact ⟨rfl, rfl⟩

/-- Reflexivity of the lattice partial order `taintLe`. -/
theorem taintLe_refl (x : TaintLevel) :
    taintLe x x = true := by
  cases x <;> rfl

/-- Antisymmetry of the lattice partial order `taintLe`. -/
theorem taintLe_antisymm (x y : TaintLevel)
    (hXY : taintLe x y = true) (hYX : taintLe y x = true) :
    x = y := by
  cases x <;> cases y <;> simp [taintLe] at hXY hYX ⊢

/-- Transitivity of the lattice partial order `taintLe`. -/
theorem taintLe_trans (x y z : TaintLevel)
    (hXY : taintLe x y = true) (hYZ : taintLe y z = true) :
    taintLe x z = true := by
  cases x <;> cases y <;> cases z <;> simp [taintLe] at hXY hYZ ⊢

/-- `joinTaint x y` is the exact least upper bound (join) under `taintLe`. -/
theorem joinTaint_is_lub (x y z : TaintLevel) :
    taintLe (joinTaint x y) z = true ↔ (taintLe x z = true ∧ taintLe y z = true) := by
  cases x <;> cases y <;> cases z <;> decide

/-- `atomTaint` is a homomorphism from `composeAtoms` to `joinTaint`. -/
theorem atomTaint_composeAtoms (a b : ComponentAtom) :
    atomTaint (composeAtoms a b) = joinTaint (atomTaint a) (atomTaint b) := by
  unfold atomTaint composeAtoms
  cases a.introducesTaint <;> cases b.introducesTaint <;> rfl

/-- `composeAtoms` is associative on all 9 structural fields. -/
theorem composeAtoms_assoc (a b c : ComponentAtom) :
    composeAtoms (composeAtoms a b) c = composeAtoms a (composeAtoms b c) := by
  cases a; cases b; cases c
  simp [composeAtoms, Bool.or_assoc, Bool.and_assoc, Nat.add_assoc]

/-- Sequential taint propagation through `composeAtoms a b` equals propagating through `a` then `b`. -/
theorem propagateTaint_composeAtoms (incoming : TaintLevel) (a b : ComponentAtom) :
    propagateTaint incoming (composeAtoms a b) =
      propagateTaint (propagateTaint incoming a) b := by
  unfold propagateTaint
  rw [atomTaint_composeAtoms, joinTaint_assoc]

/-- COMP1 Monotonicity under pairwise composition: if the incoming stream is `Tainted`,
    OR either `a` or `b` introduces taint, the composed output is strictly `Tainted`. -/
theorem taint_monotonic_under_compose (incoming : TaintLevel) (a b : ComponentAtom)
    (hTaint : incoming = .Tainted ∨ a.introducesTaint = true ∨ b.introducesTaint = true) :
    propagateTaint incoming (composeAtoms a b) = .Tainted := by
  unfold propagateTaint atomTaint composeAtoms
  rcases hTaint with rfl | hA | hB
  · exact (joinTaint_tainted_absorbs _).1
  · simp [hA, joinTaint_tainted_absorbs]
  · simp [hB, joinTaint_tainted_absorbs]

private theorem composeChainFrom_taint_eq_propagate
    (incoming : TaintLevel) (acc : ComponentAtom) (rest : List ComponentAtom) :
    propagateTaint incoming (composeChainFrom acc rest) =
      propagateChainTaint (propagateTaint incoming acc) rest := by
  induction rest generalizing incoming acc with
  | nil =>
      rfl
  | cons b bs ih =>
      unfold composeChainFrom propagateChainTaint
      rw [ih, propagateTaint_composeAtoms]

/-- Composing a finite list with `composeChain` yields the exact same output taint as
    step-by-step `propagateChainTaint`. -/
theorem composeChain_taint_eq_propagate
    (incoming : TaintLevel) (xs : List ComponentAtom) (c : ComponentAtom)
    (hComp : composeChain xs = some c) :
    propagateTaint incoming c = propagateChainTaint incoming xs := by
  cases xs with
  | nil =>
      simp [composeChain] at hComp
  | cons a rest =>
      simp only [composeChain, Option.some.injEq] at hComp
      rw [← hComp]
      exact composeChainFrom_taint_eq_propagate incoming a rest

/-- COMP1 Arbitrary-chain taint monotonicity: across any finite list of components `xs`,
    output taint is `Tainted` if and only if the incoming stream is `Tainted` OR at least
    one component in `xs` introduces taint. -/
theorem chain_taint_monotonic (incoming : TaintLevel) (xs : List ComponentAtom) :
    propagateChainTaint incoming xs = .Tainted ↔
      (incoming = .Tainted ∨ ∃ a ∈ xs, a.introducesTaint = true) := by
  induction xs generalizing incoming with
  | nil =>
      simp [propagateChainTaint]
  | cons a rest ih =>
      unfold propagateChainTaint
      rw [ih]
      constructor
      · intro h
        rcases h with hStep | ⟨x, hxMem, hxTaint⟩
        · cases incoming with
          | Tainted => exact Or.inl rfl
          | Clean =>
              cases hA : a.introducesTaint with
              | false =>
                  simp [propagateTaint, atomTaint, joinTaint, hA] at hStep
              | true =>
                  exact Or.inr ⟨a, List.Mem.head _, hA⟩
        · exact Or.inr ⟨x, List.Mem.tail _ hxMem, hxTaint⟩
      · intro h
        rcases h with rfl | ⟨x, hxMem, hxTaint⟩
        · left
          exact (joinTaint_tainted_absorbs (atomTaint a)).1
        · cases hxMem with
          | head =>
              left
              unfold propagateTaint atomTaint
              simp [hxTaint, joinTaint_tainted_absorbs]
          | tail _ hTail =>
              exact Or.inr ⟨x, hTail, hxTaint⟩

/-- Any untrusted ingress source (`CameraOCR`, `Clipboard`, `BLE`, `PeerQR`) forces
    `Tainted` output across ANY finite downstream component chain `xs`. -/
theorem untrusted_source_forces_chain_taint (src : DataSource) (xs : List ComponentAtom)
    (hUntrusted : src = .CameraOCR ∨ src = .Clipboard ∨ src = .BLE ∨ src = .PeerQR) :
    propagateChainTaint (sourceTaint src) xs = .Tainted := by
  have hSrc : sourceTaint src = .Tainted := by
    rcases hUntrusted with rfl | rfl | rfl | rfl <;> rfl
  exact (chain_taint_monotonic (sourceTaint src) xs).mpr (Or.inl hSrc)

/-- Tainted composed output unconditionally blocks autonomous `L1SafeTransform` execution. -/
theorem tainted_composition_blocks_autonomous_l1
    (c : ComponentAtom) (incoming : TaintLevel) (confirmed : Bool)
    (hTainted : propagateTaint incoming c = .Tainted) :
    evaluateCompositionAutonomy c incoming .L1SafeTransform confirmed =
      .BlockedTaintedAutonomousL1 ∧
    (evaluateCompositionAutonomy c incoming .L1SafeTransform confirmed).allowsL1Execution = false := by
  unfold evaluateCompositionAutonomy
  simp [hTainted, ExecDecision.allowsL1Execution]

/-- Tainted composed output unconditionally blocks `L3IrreversibleOrValue` execution
    (even if `confirmed = true`, raw tainted bytes must pass through an `L2` review card
    and deterministic sanitization boundary before any `L3` commitment). -/
theorem tainted_composition_blocks_autonomous_l3
    (c : ComponentAtom) (incoming : TaintLevel) (confirmed : Bool)
    (hTainted : propagateTaint incoming c = .Tainted) :
    evaluateCompositionAutonomy c incoming .L3IrreversibleOrValue confirmed =
      .BlockedTaintedL3 ∧
    (evaluateCompositionAutonomy c incoming .L3IrreversibleOrValue confirmed).allowsL3Execution = false := by
  unfold evaluateCompositionAutonomy
  simp [hTainted, ExecDecision.allowsL3Execution]

/-- End-to-end chain corollary: feeding ANY untrusted source (`CameraOCR`, `Clipboard`,
    `BLE`, `PeerQR`) into ANY composed chain `xs` blocks BOTH autonomous `L1` and `L3`. -/
theorem chain_untrusted_source_blocks_l1_and_l3
    (src : DataSource) (xs : List ComponentAtom) (c : ComponentAtom) (confirmed : Bool)
    (hUntrusted : src = .CameraOCR ∨ src = .Clipboard ∨ src = .BLE ∨ src = .PeerQR)
    (hComp : composeChain xs = some c) :
    evaluateCompositionAutonomy c (sourceTaint src) .L1SafeTransform confirmed =
      .BlockedTaintedAutonomousL1 ∧
    evaluateCompositionAutonomy c (sourceTaint src) .L3IrreversibleOrValue confirmed =
      .BlockedTaintedL3 := by
  have hTaint : propagateTaint (sourceTaint src) c = .Tainted := by
    rw [composeChain_taint_eq_propagate (sourceTaint src) xs c hComp]
    exact untrusted_source_forces_chain_taint src xs hUntrusted
  exact ⟨(tainted_composition_blocks_autonomous_l1 c (sourceTaint src) confirmed hTaint).1,
         (tainted_composition_blocks_autonomous_l3 c (sourceTaint src) confirmed hTaint).1⟩

/-- Headless (`explicitHumanConfirmed = false`) `L3` execution is ALWAYS blocked
    across every composed component regardless of taint or gate flags. -/
theorem headless_l3_always_blocked_under_composition
    (c : ComponentAtom) (incoming : TaintLevel) :
    (evaluateCompositionAutonomy c incoming .L3IrreversibleOrValue false).allowsL3Execution = false := by
  unfold evaluateCompositionAutonomy
  cases hT : propagateTaint incoming c <;>
    simp [ExecDecision.allowsL3Execution]

/-- Complete biconditional characterization of `L3IrreversibleOrValue` execution:
    succeeds if and only if output taint is `Clean`, every composed atom enforces the
    human gate (`requiresHumanGateForL3 = true`), AND `explicitHumanConfirmed = true`. -/
theorem l3_execution_iff_clean_gated_and_human_confirmed
    (c : ComponentAtom) (incoming : TaintLevel) (confirmed : Bool) :
    evaluateCompositionAutonomy c incoming .L3IrreversibleOrValue confirmed =
      .ExecutedHumanConfirmedL3 ↔
    (propagateTaint incoming c = .Clean ∧
     c.requiresHumanGateForL3 = true ∧
     confirmed = true) := by
  unfold evaluateCompositionAutonomy
  cases hT : propagateTaint incoming c <;>
    cases hG : c.requiresHumanGateForL3 <;>
    cases confirmed <;>
    simp

/-- Even when output is `Tainted`, `L2ProposeCard` safely surfaces an interactive human
    review card with zero silent state mutation. -/
theorem tainted_composition_permits_l2_review_card
    (c : ComponentAtom) (incoming : TaintLevel) (confirmed : Bool) :
    evaluateCompositionAutonomy c incoming .L2ProposeCard confirmed =
      .SurfacedReviewCardL2 ∧
    (evaluateCompositionAutonomy c incoming .L2ProposeCard confirmed).mutatesState = false := by
  exact ⟨rfl, rfl⟩


/-! ## COMP2 — Zero-Egress, Zero-Biometric & Zero-Seed Closure Under Composition -/

/-- Exact local-sovereignty privacy invariant: `0 B` cloud egress, `0 B` biometric template
    leakage, and `0 B` post-quantum seed/mnemonic exposure. -/
def PrivacyZero (a : ComponentAtom) : Prop :=
  a.egressBytes = 0 ∧ a.biometricBytes = 0 ∧ a.seedBytes = 0

/-- Executable boolean privacy-zero check for the fail-closed compose gate. -/
def isPrivacySafe (a : ComponentAtom) : Bool :=
  decide (a.egressBytes = 0 ∧ a.biometricBytes = 0 ∧ a.seedBytes = 0)

/-- Fail-closed typed & privacy-gated pairwise composition (`a ▷ b`).
    Returns `some (composeAtoms a b)` iff `a.outPort = b.inPort` AND both components
    satisfy `PrivacyZero` (`egressBytes = 0 ∧ biometricBytes = 0 ∧ seedBytes = 0`). -/
def tryComposeTyped (a b : ComponentAtom) : Option ComponentAtom :=
  if a.outPort == b.inPort && isPrivacySafe a && isPrivacySafe b then
    some (composeAtoms a b)
  else
    none

/-- Fail-closed typed & privacy-gated chain fold starting from accumulator `acc`. -/
def tryComposeChainFrom (acc : ComponentAtom) : List ComponentAtom → Option ComponentAtom
  | [] =>
      if isPrivacySafe acc then some acc else none
  | b :: rest =>
      match tryComposeTyped acc b with
      | none    => none
      | some ab => tryComposeChainFrom ab rest

/-- Fail-closed typed & privacy-gated chain composition over any finite component list. -/
def tryComposeChain : List ComponentAtom → Option ComponentAtom
  | []        => none
  | a :: rest => tryComposeChainFrom a rest

/-! ### COMP2 Theorems -/

/-- Exact equivalence between `isPrivacySafe` and `PrivacyZero`. -/
theorem isPrivacySafe_iff (a : ComponentAtom) :
    isPrivacySafe a = true ↔ PrivacyZero a := by
  unfold isPrivacySafe PrivacyZero
  simp [decide_eq_true_eq]

/-- COMP2 Pairwise closure: composing two zero-egress, zero-biometric, zero-seed
    components strictly preserves `0 B` across all three privacy channels. -/
theorem zero_egress_closed_under_compose (a b : ComponentAtom)
    (hA : a.egressBytes = 0 ∧ a.biometricBytes = 0 ∧ a.seedBytes = 0)
    (hB : b.egressBytes = 0 ∧ b.biometricBytes = 0 ∧ b.seedBytes = 0) :
    (composeAtoms a b).egressBytes = 0 ∧
    (composeAtoms a b).biometricBytes = 0 ∧
    (composeAtoms a b).seedBytes = 0 := by
  unfold composeAtoms
  dsimp only
  omega

private theorem composeChainFrom_privacy_zero (acc : ComponentAtom) (rest : List ComponentAtom)
    (hAcc : PrivacyZero acc)
    (hAll : ∀ a ∈ rest, PrivacyZero a) :
    PrivacyZero (composeChainFrom acc rest) := by
  induction rest generalizing acc with
  | nil =>
      exact hAcc
  | cons b bs ih =>
      unfold composeChainFrom
      apply ih
      · exact zero_egress_closed_under_compose acc b hAcc (hAll b (List.Mem.head _))
      · intro x hx
        exact hAll x (List.Mem.tail _ hx)

/-- COMP2 Arbitrary-chain closure: composing ANY finite list of components that each
    satisfy `egressBytes = 0 ∧ biometricBytes = 0 ∧ seedBytes = 0` strictly yields total
    `egressBytes = 0 ∧ biometricBytes = 0 ∧ seedBytes = 0`. -/
theorem zero_egress_closed_under_chain (xs : List ComponentAtom) (c : ComponentAtom)
    (hAll : ∀ a ∈ xs, a.egressBytes = 0 ∧ a.biometricBytes = 0 ∧ a.seedBytes = 0)
    (hComp : composeChain xs = some c) :
    c.egressBytes = 0 ∧ c.biometricBytes = 0 ∧ c.seedBytes = 0 := by
  cases xs with
  | nil =>
      simp [composeChain] at hComp
  | cons a rest =>
      simp only [composeChain, Option.some.injEq] at hComp
      rw [← hComp]
      exact composeChainFrom_privacy_zero a rest
        (hAll a (List.Mem.head _))
        (fun x hx => hAll x (List.Mem.tail _ hx))

/-- COMP2 Fail-closed smuggling rejection: attempting to splice ANY component with
    `egressBytes > 0 ∨ biometricBytes > 0 ∨ seedBytes > 0` fails closed (`none`). -/
theorem unsafe_component_rejected_at_compose_gate (a b : ComponentAtom)
    (hBad : a.egressBytes > 0 ∨ a.biometricBytes > 0 ∨ a.seedBytes > 0 ∨
            b.egressBytes > 0 ∨ b.biometricBytes > 0 ∨ b.seedBytes > 0) :
    tryComposeTyped a b = none := by
  unfold tryComposeTyped
  cases hA : isPrivacySafe a with
  | false =>
      simp
  | true =>
      cases hB : isPrivacySafe b with
      | false =>
          simp
      | true =>
          have hZA := (isPrivacySafe_iff a).mp hA
          have hZB := (isPrivacySafe_iff b).mp hB
          unfold PrivacyZero at hZA hZB
          omega


/-! ## COMP3 — Port-Type Safety & Percolator Value Conservation Under Composition -/

/-- Adjacent port-alignment predicate over an arbitrary finite component list. -/
def portsAligned : List ComponentAtom → Prop
  | []           => True
  | [_]          => True
  | a :: b :: rs => a.outPort = b.inPort ∧ portsAligned (b :: rs)

private theorem portsAligned_replace_head (a b : ComponentAtom) (rest : List ComponentAtom)
    (hOut : a.outPort = b.outPort) (hAl : portsAligned (a :: rest)) :
    portsAligned (b :: rest) := by
  cases rest with
  | nil => trivial
  | cons c cs =>
      simp only [portsAligned] at hAl ⊢
      exact ⟨hOut.symm.trans hAl.1, hAl.2⟩

/-- COMP3 Port-type safety: `tryComposeTyped a b = some c` strictly requires `a.outPort = b.inPort`. -/
theorem typed_compose_requires_port_match (a b c : ComponentAtom)
    (hOk : tryComposeTyped a b = some c) :
    a.outPort = b.inPort := by
  unfold tryComposeTyped at hOk
  split at hOk
  · rename_i hCond
    simp only [Bool.and_eq_true, beq_iff_eq] at hCond
    exact hCond.1.1
  · cases hOk

/-- Mismatched ports unconditionally fail closed (`none`). -/
theorem mismatched_ports_fail_closed (a b : ComponentAtom)
    (hNe : a.outPort ≠ b.inPort) :
    tryComposeTyped a b = none := by
  cases hRes : tryComposeTyped a b with
  | none => rfl
  | some c =>
      exact False.elim (hNe (typed_compose_requires_port_match a b c hRes))

/-- Complete biconditional characterization of `tryComposeTyped`. -/
theorem tryComposeTyped_iff (a b c : ComponentAtom) :
    tryComposeTyped a b = some c ↔
      (a.outPort = b.inPort ∧ PrivacyZero a ∧ PrivacyZero b ∧ c = composeAtoms a b) := by
  unfold tryComposeTyped
  constructor
  · intro hOk
    split at hOk
    · rename_i hCond
      simp only [Option.some.injEq] at hOk
      simp only [Bool.and_eq_true, beq_iff_eq] at hCond
      exact ⟨hCond.1.1,
             (isPrivacySafe_iff a).mp hCond.1.2,
             (isPrivacySafe_iff b).mp hCond.2,
             hOk.symm⟩
    · cases hOk
  · rintro ⟨hPort, hZA, hZB, rfl⟩
    have hPA : isPrivacySafe a = true := (isPrivacySafe_iff a).mpr hZA
    have hPB : isPrivacySafe b = true := (isPrivacySafe_iff b).mpr hZB
    simp [hPort, hPA, hPB]

private theorem tryComposeChainFrom_sound (acc : ComponentAtom) (rest : List ComponentAtom)
    (c : ComponentAtom)
    (hOk : tryComposeChainFrom acc rest = some c) :
    c = composeChainFrom acc rest ∧
    PrivacyZero acc ∧
    (∀ x ∈ rest, PrivacyZero x) ∧
    portsAligned (acc :: rest) := by
  induction rest generalizing acc with
  | nil =>
      unfold tryComposeChainFrom at hOk
      split at hOk
      · rename_i hSafe
        simp only [Option.some.injEq] at hOk
        refine ⟨hOk.symm, (isPrivacySafe_iff acc).mp hSafe, ?_, trivial⟩
        intro x hx
        cases hx
      · cases hOk
  | cons b bs ih =>
      unfold tryComposeChainFrom at hOk
      cases hPair : tryComposeTyped acc b with
      | none =>
          rw [hPair] at hOk
          cases hOk
      | some ab =>
          rw [hPair] at hOk
          have hStep := (tryComposeTyped_iff acc b ab).mp hPair
          have hSub := ih ab hOk
          refine ⟨?_, hStep.2.1, ?_, ?_⟩
          · unfold composeChainFrom
            rw [← hStep.2.2.2]
            exact hSub.1
          · intro x hx
            cases hx with
            | head => exact hStep.2.2.1
            | tail _ hTail => exact hSub.2.2.1 x hTail
          · simp only [portsAligned]
            have hOutEq : ab.outPort = b.outPort := by
              rw [hStep.2.2.2]; rfl
            exact ⟨hStep.1, portsAligned_replace_head ab b bs hOutEq hSub.2.2.2⟩

/-- Soundness of `tryComposeChain`: any accepted finite chain equals the algebraic
    `composeChain`, has every adjacent port type matched, and satisfies `PrivacyZero`
    for every constituent atom. -/
theorem tryComposeChain_eq_composeChain_and_aligned (xs : List ComponentAtom) (c : ComponentAtom)
    (hOk : tryComposeChain xs = some c) :
    composeChain xs = some c ∧ portsAligned xs ∧ (∀ a ∈ xs, PrivacyZero a) := by
  cases xs with
  | nil =>
      simp [tryComposeChain] at hOk
  | cons a rest =>
      have hSound := tryComposeChainFrom_sound a rest c hOk
      refine ⟨?_, hSound.2.2.2, ?_⟩
      · simp [composeChain, hSound.1]
      · intro x hx
        cases hx with
        | head => exact hSound.2.1
        | tail _ hTail => exact hSound.2.2.1 x hTail

/-- Any accepted `tryComposeChain` strictly yields `0 B` egress, biometric, and seed exposure. -/
theorem tryComposeChain_implies_privacy_zero (xs : List ComponentAtom) (c : ComponentAtom)
    (hOk : tryComposeChain xs = some c) :
    c.egressBytes = 0 ∧ c.biometricBytes = 0 ∧ c.seedBytes = 0 := by
  have hS := tryComposeChain_eq_composeChain_and_aligned xs c hOk
  exact zero_egress_closed_under_chain xs c hS.2.2 hS.1

/-- Chain-level smuggling rejection: if ANY atom anywhere in `xs` leaks egress, biometric,
    or seed bytes, `tryComposeChain xs` unconditionally fails closed (`none`). -/
theorem leak_in_chain_rejected_at_compose_gate (xs : List ComponentAtom)
    (hBad : ∃ x ∈ xs, x.egressBytes > 0 ∨ x.biometricBytes > 0 ∨ x.seedBytes > 0) :
    tryComposeChain xs = none := by
  cases hRes : tryComposeChain xs with
  | none => rfl
  | some c =>
      rcases hBad with ⟨x, hxMem, hxBad⟩
      have hAll := (tryComposeChain_eq_composeChain_and_aligned xs c hRes).2.2
      have hZ := hAll x hxMem
      unfold PrivacyZero at hZ
      omega

/-! ### Percolator Minor-Unit Value Conservation Under Chain Composition -/

private theorem composeChainFrom_conservesValue (acc : ComponentAtom) (rest : List ComponentAtom)
    (hAcc : acc.conservesValue = true)
    (hAll : ∀ a ∈ rest, a.conservesValue = true) :
    (composeChainFrom acc rest).conservesValue = true := by
  induction rest generalizing acc with
  | nil =>
      exact hAcc
  | cons b bs ih =>
      unfold composeChainFrom
      apply ih
      · simp [composeAtoms, hAcc, hAll b (List.Mem.head _)]
      · intro x hx
        exact hAll x (List.Mem.tail _ hx)

/-- Boolean `conservesValue` attribute is closed under arbitrary finite list composition. -/
theorem conservesValue_closed_under_chain (xs : List ComponentAtom) (c : ComponentAtom)
    (hAll : ∀ a ∈ xs, a.conservesValue = true)
    (hComp : composeChain xs = some c) :
    c.conservesValue = true := by
  cases xs with
  | nil =>
      simp [composeChain] at hComp
  | cons a rest =>
      simp only [composeChain, Option.some.injEq] at hComp
      rw [← hComp]
      exact composeChainFrom_conservesValue a rest
        (hAll a (List.Mem.head _))
        (fun x hx => hAll x (List.Mem.tail _ hx))

/-- Single atomic minor-unit value-flow step carried by a `ComponentAtom`
    (exact integer cents; `feeCents` covers sales tax, plan write-offs, copays,
    deductibles, or escrow allocations). -/
structure ValueFlowStep where
  atom : ComponentAtom
  inCents : Nat
  outCents : Nat
  feeCents : Nat
  deriving DecidableEq, Repr

/-- Exact single-step Percolator minor-unit conservation property. -/
def ValueFlowStep.conserves (s : ValueFlowStep) : Prop :=
  s.atom.conservesValue = true ∧ s.inCents = s.outCents + s.feeCents

/-- Executable boolean check for single-step value conservation. -/
def ValueFlowStep.isConserving (s : ValueFlowStep) : Bool :=
  s.atom.conservesValue && decide (s.inCents = s.outCents + s.feeCents)

/-- Aggregated end-to-end minor-unit accounting across a composed pipeline chain. -/
structure ComposedValueFlow where
  totalInCents : Nat
  totalOutCents : Nat
  totalFeesCents : Nat
  deriving DecidableEq, Repr

/-- Validate a single `ValueFlowStep` into a `ComposedValueFlow` (fails closed on violation). -/
def stepToFlow (s : ValueFlowStep) : Option ComposedValueFlow :=
  if s.isConserving then
    some { totalInCents := s.inCents
           totalOutCents := s.outCents
           totalFeesCents := s.feeCents }
  else
    none

/-- Sequentially compose two value flows iff handoff continuity holds
    (`f1.totalOutCents = f2.totalInCents`, preventing hidden minting or value loss). -/
def tryComposeValueFlow (f1 f2 : ComposedValueFlow) : Option ComposedValueFlow :=
  if f1.totalOutCents == f2.totalInCents then
    some { totalInCents := f1.totalInCents
           totalOutCents := f2.totalOutCents
           totalFeesCents := f1.totalFeesCents + f2.totalFeesCents }
  else
    none

/-- Fold a tail of `ValueFlowStep`s onto an already-verified `ComposedValueFlow`. -/
def composeValueChainFrom (acc : ComposedValueFlow) : List ValueFlowStep → Option ComposedValueFlow
  | [] => some acc
  | s :: rest =>
      match stepToFlow s with
      | none => none
      | some f =>
          match tryComposeValueFlow acc f with
          | none => none
          | some merged => composeValueChainFrom merged rest

/-- End-to-end fail-closed Percolator conservation checker for any finite value-flow chain. -/
def composeValueChain : List ValueFlowStep → Option ComposedValueFlow
  | [] => none
  | s :: rest =>
      match stepToFlow s with
      | none => none
      | some f => composeValueChainFrom f rest

/-- Adjacent handoff continuity predicate (`s1.outCents = s2.inCents` for every adjacent pair). -/
def valueStepsLinked : List ValueFlowStep → Prop
  | []           => True
  | [_]          => True
  | a :: b :: rs => a.outCents = b.inCents ∧ valueStepsLinked (b :: rs)

private def headMatchesPrevOut (prevOut : Nat) : List ValueFlowStep → Prop
  | []     => True
  | s :: _ => prevOut = s.inCents

private theorem stepToFlow_iff (s : ValueFlowStep) (f : ComposedValueFlow) :
    stepToFlow s = some f ↔
      (s.conserves ∧
       f = { totalInCents := s.inCents, totalOutCents := s.outCents, totalFeesCents := s.feeCents }) := by
  unfold stepToFlow ValueFlowStep.isConserving ValueFlowStep.conserves
  constructor
  · intro h
    split at h
    · rename_i hCond
      simp only [Option.some.injEq] at h
      simp only [Bool.and_eq_true, decide_eq_true_eq] at hCond
      exact ⟨hCond, h.symm⟩
    · cases h
  · rintro ⟨⟨hFlag, hEq⟩, rfl⟩
    simp [hFlag, hEq]

/-- Pairwise telescoping Percolator value conservation under sequential handoff. -/
theorem value_step_compose_conserves (f1 f2 f : ComposedValueFlow)
    (h1 : f1.totalInCents = f1.totalOutCents + f1.totalFeesCents)
    (h2 : f2.totalInCents = f2.totalOutCents + f2.totalFeesCents)
    (hOk : tryComposeValueFlow f1 f2 = some f) :
    f.totalInCents = f.totalOutCents + f.totalFeesCents := by
  unfold tryComposeValueFlow at hOk
  split at hOk
  · rename_i hLink
    simp only [beq_iff_eq] at hLink
    simp only [Option.some.injEq] at hOk
    rw [← hOk]
    dsimp only
    omega
  · cases hOk

private theorem composeValueChainFrom_sound
    (acc : ComposedValueFlow) (rest : List ValueFlowStep) (flow : ComposedValueFlow)
    (hAcc : acc.totalInCents = acc.totalOutCents + acc.totalFeesCents)
    (hOk : composeValueChainFrom acc rest = some flow) :
    flow.totalInCents = flow.totalOutCents + flow.totalFeesCents ∧
    (∀ s ∈ rest, s.conserves) ∧
    headMatchesPrevOut acc.totalOutCents rest ∧
    valueStepsLinked rest := by
  induction rest generalizing acc with
  | nil =>
      simp only [composeValueChainFrom, Option.some.injEq] at hOk
      rw [← hOk]
      refine ⟨hAcc, ?_, trivial, trivial⟩
      intro s hs
      cases hs
  | cons s rs ih =>
      simp only [composeValueChainFrom] at hOk
      cases hStep : stepToFlow s with
      | none =>
          simp only [hStep] at hOk
          cases hOk
      | some f =>
          simp only [hStep] at hOk
          have hS := (stepToFlow_iff s f).mp hStep
          cases hMerge : tryComposeValueFlow acc f with
          | none =>
              simp only [hMerge] at hOk
              cases hOk
          | some merged =>
              simp only [hMerge] at hOk
              have hFcons : f.totalInCents = f.totalOutCents + f.totalFeesCents := by
                rw [hS.2]
                exact hS.1.2
              have hMergedCons := value_step_compose_conserves acc f merged hAcc hFcons hMerge
              have hSub := ih merged hMergedCons hOk
              have hLinkAndOut : acc.totalOutCents = s.inCents ∧ merged.totalOutCents = s.outCents := by
                unfold tryComposeValueFlow at hMerge
                split at hMerge
                · rename_i hEq
                  simp only [beq_iff_eq] at hEq
                  simp only [Option.some.injEq] at hMerge
                  rw [hS.2] at hEq hMerge
                  rw [← hMerge]
                  exact ⟨hEq, rfl⟩
                · cases hMerge
              refine ⟨hSub.1, ?_, hLinkAndOut.1, ?_⟩
              · intro x hx
                cases hx with
                | head => exact hS.1
                | tail _ hTail => exact hSub.2.1 x hTail
              · cases rs with
                | nil => trivial
                | cons s2 rs2 =>
                    simp only [valueStepsLinked]
                    have hHead := hSub.2.2.1
                    simp only [headMatchesPrevOut] at hHead
                    rw [hLinkAndOut.2] at hHead
                    exact ⟨hHead, hSub.2.2.2⟩

/-- COMP3 Percolator conservation closure: any accepted finite chain of value-flow
    components strictly satisfies `totalInCents = totalOutCents + totalFeesCents`. -/
theorem conservation_closed_under_chain (steps : List ValueFlowStep) (flow : ComposedValueFlow)
    (hOk : composeValueChain steps = some flow) :
    flow.totalInCents = flow.totalOutCents + flow.totalFeesCents := by
  cases steps with
  | nil =>
      simp [composeValueChain] at hOk
  | cons s rest =>
      simp only [composeValueChain] at hOk
      cases hStep : stepToFlow s with
      | none =>
          simp only [hStep] at hOk
          cases hOk
      | some f =>
          simp only [hStep] at hOk
          have hS := (stepToFlow_iff s f).mp hStep
          have hFcons : f.totalInCents = f.totalOutCents + f.totalFeesCents := by
            rw [hS.2]
            exact hS.1.2
          exact (composeValueChainFrom_sound f rest flow hFcons hOk).1

private theorem composeValueChainFrom_succeeds
    (acc : ComposedValueFlow) (rest : List ValueFlowStep)
    (hAcc : acc.totalInCents = acc.totalOutCents + acc.totalFeesCents)
    (hCons : ∀ x ∈ rest, x.conserves)
    (hHead : headMatchesPrevOut acc.totalOutCents rest)
    (hLink : valueStepsLinked rest) :
    ∃ flow, composeValueChainFrom acc rest = some flow ∧
      flow.totalInCents = flow.totalOutCents + flow.totalFeesCents := by
  induction rest generalizing acc with
  | nil =>
      exact ⟨acc, rfl, hAcc⟩
  | cons s rs ih =>
      have hScons : s.conserves := hCons s (List.Mem.head _)
      let f : ComposedValueFlow :=
        { totalInCents := s.inCents, totalOutCents := s.outCents, totalFeesCents := s.feeCents }
      have hStep : stepToFlow s = some f := (stepToFlow_iff s f).mpr ⟨hScons, rfl⟩
      have hAccOut : acc.totalOutCents = s.inCents := hHead
      let merged : ComposedValueFlow :=
        { totalInCents := acc.totalInCents
          totalOutCents := s.outCents
          totalFeesCents := acc.totalFeesCents + s.feeCents }
      have hMerge : tryComposeValueFlow acc f = some merged := by
        unfold tryComposeValueFlow
        simp [f, merged, hAccOut]
      have hMergedCons : merged.totalInCents = merged.totalOutCents + merged.totalFeesCents := by
        dsimp only [merged]
        have hEq := hScons.2
        omega
      have hNextHead : headMatchesPrevOut merged.totalOutCents rs := by
        cases rs with
        | nil => trivial
        | cons s2 rs2 =>
            simp only [valueStepsLinked] at hLink
            exact hLink.1
      have hNextLink : valueStepsLinked rs := by
        cases rs with
        | nil => trivial
        | cons s2 rs2 =>
            simp only [valueStepsLinked] at hLink
            exact hLink.2
      simp only [composeValueChainFrom, hStep, hMerge]
      exact ih merged hMergedCons (fun x hx => hCons x (List.Mem.tail _ hx)) hNextHead hNextLink

/-- Constructive completeness: any non-empty finite chain of conserving, handoff-linked
    value steps ALWAYS succeeds and strictly preserves `totalInCents = totalOutCents + totalFeesCents`. -/
theorem conserving_linked_chain_succeeds_and_conserves
    (s : ValueFlowStep) (rest : List ValueFlowStep)
    (hCons : ∀ x ∈ s :: rest, x.conserves)
    (hLink : valueStepsLinked (s :: rest)) :
    ∃ flow, composeValueChain (s :: rest) = some flow ∧
      flow.totalInCents = flow.totalOutCents + flow.totalFeesCents := by
  have hScons : s.conserves := hCons s (List.Mem.head _)
  let f : ComposedValueFlow :=
    { totalInCents := s.inCents, totalOutCents := s.outCents, totalFeesCents := s.feeCents }
  have hStep : stepToFlow s = some f := (stepToFlow_iff s f).mpr ⟨hScons, rfl⟩
  have hHead : headMatchesPrevOut f.totalOutCents rest := by
    cases rest with
    | nil => trivial
    | cons s2 rs2 =>
        simp only [valueStepsLinked] at hLink
        exact hLink.1
  have hRestLink : valueStepsLinked rest := by
    cases rest with
    | nil => trivial
    | cons s2 rs2 =>
        simp only [valueStepsLinked] at hLink
        exact hLink.2
  simp only [composeValueChain, hStep]
  exact composeValueChainFrom_succeeds f rest hScons.2
    (fun x hx => hCons x (List.Mem.tail _ hx)) hHead hRestLink

/-- Any single non-conserving step anywhere in a chain unconditionally fails closed (`none`). -/
theorem non_conserving_step_rejected_in_chain (steps : List ValueFlowStep)
    (hBad : ∃ s ∈ steps, s.atom.conservesValue = false ∨ s.inCents ≠ s.outCents + s.feeCents) :
    composeValueChain steps = none := by
  cases hRes : composeValueChain steps with
  | none => rfl
  | some flow =>
      rcases hBad with ⟨bad, hMem, hViol⟩
      cases steps with
      | nil => cases hMem
      | cons s rest =>
          simp only [composeValueChain] at hRes
          cases hStep : stepToFlow s with
          | none => simp only [hStep] at hRes; cases hRes
          | some f =>
              simp only [hStep] at hRes
              have hS := (stepToFlow_iff s f).mp hStep
              have hFcons : f.totalInCents = f.totalOutCents + f.totalFeesCents := by
                rw [hS.2]; exact hS.1.2
              have hSound := composeValueChainFrom_sound f rest flow hFcons hRes
              have hBadCons : bad.conserves := by
                cases hMem with
                | head => exact hS.1
                | tail _ hTail => exact hSound.2.1 bad hTail
              unfold ValueFlowStep.conserves at hBadCons
              rcases hViol with hFlag | hArith
              · rw [hFlag] at hBadCons; cases hBadCons.1
              · exact False.elim (hArith hBadCons.2)

/-- Any broken handoff (`s1.outCents ≠ s2.inCents`) in a value chain fails closed (`none`). -/
theorem handoff_mismatch_rejected_in_chain (steps : List ValueFlowStep)
    (hBroken : ¬ valueStepsLinked steps) :
    composeValueChain steps = none := by
  cases hRes : composeValueChain steps with
  | none => rfl
  | some flow =>
      cases steps with
      | nil => exact False.elim (hBroken trivial)
      | cons s rest =>
          simp only [composeValueChain] at hRes
          cases hStep : stepToFlow s with
          | none => simp only [hStep] at hRes; cases hRes
          | some f =>
              simp only [hStep] at hRes
              have hS := (stepToFlow_iff s f).mp hStep
              have hFcons : f.totalInCents = f.totalOutCents + f.totalFeesCents := by
                rw [hS.2]; exact hS.1.2
              have hSound := composeValueChainFrom_sound f rest flow hFcons hRes
              have hLinked : valueStepsLinked (s :: rest) := by
                cases rest with
                | nil => trivial
                | cons s2 rs2 =>
                    simp only [valueStepsLinked]
                    have hHead := hSound.2.2.1
                    simp only [headMatchesPrevOut] at hHead
                    rw [hS.2] at hHead
                    exact ⟨hHead, hSound.2.2.2⟩
              exact False.elim (hBroken hLinked)


/-! ## COMP4 — Composed Spatial UI Conformance & Non-Trapping (`BE5`) Closure -/

/-- Maximum chrome area share (`8%`) when the floating Thumb Capsule is collapsed. -/
def collapsedCapsuleMaxChromePct : Nat := 8

/-- Minimum composed view lenses (`1`) and cognitive upper ceiling (`7`). -/
def minComposedLenses : Nat := 1
def maxComposedLenses : Nat := 7

/-- Minimum WCAG AA normal-text contrast ratio scaled by 100 (`4.5:1 = 450`). -/
def minWcagAaContrastX100 : Nat := 450

/-- Single view lens contributed by a composed Selfware micro-app onto the spatial canvas. -/
structure ViewLens where
  wcagContrastX100 : Nat
  preservesUndo : Bool
  allowsTapObjectSpeak : Bool
  allowsFreeformVibecode : Bool
  egressBytes : Nat
  deriving DecidableEq, Repr

/-- Compliance predicate for an individual `ViewLens`:
    WCAG AA contrast `>= 4.5:1`, undo preserved, both `BE5` vibecode escape hatches
    reachable, and `0 B` egress. -/
def ViewLens.isCompliant (l : ViewLens) : Bool :=
  decide (l.wcagContrastX100 ≥ minWcagAaContrastX100) &&
  l.preservesUndo &&
  l.allowsTapObjectSpeak &&
  l.allowsFreeformVibecode &&
  decide (l.egressBytes = 0)

/-- Total ambient egress bytes summed across a list of view lenses. -/
def sumLensEgress : List ViewLens → Nat
  | []      => 0
  | l :: ls => l.egressBytes + sumLensEgress ls

/-- Composed spatial canvas hosting `lensCount` active lenses inside a Thumb Capsule viewport. -/
structure ComposedSpatialCanvas where
  totalArea : Nat
  chromeArea : Nat
  usableArea : Nat
  lensCount : Nat
  chromeCollapsed : Bool
  wcagContrastOk : Bool
  undoAvailable : Bool
  tapObjectSpeakReachable : Bool
  freeformVibecodeReachable : Bool
  totalEgressBytes : Nat
  deriving DecidableEq, Repr

/-- Compute effective Thumb Capsule chrome area capping collapsed chrome at `<= 8%`. -/
def composedEffectiveChrome (totalArea rawChromeArea : Nat) (chromeCollapsed : Bool) : Nat :=
  if chromeCollapsed = true then
    min rawChromeArea ((totalArea * collapsedCapsuleMaxChromePct) / 100)
  else
    min rawChromeArea totalArea

/-- Compose `k` view lenses (`1 <= k <= 7`) onto a spatial canvas viewport.
    Fails closed (`none`) if `k = 0` or `k > 7`. -/
def composeSpatialCanvas
    (viewportWidth viewportHeight rawChromeArea : Nat)
    (chromeCollapsed : Bool)
    (lenses : List ViewLens) : Option ComposedSpatialCanvas :=
  if minComposedLenses ≤ lenses.length ∧ lenses.length ≤ maxComposedLenses then
    let total := viewportWidth * viewportHeight
    let chrome := composedEffectiveChrome total rawChromeArea chromeCollapsed
    some
      { totalArea := total
        chromeArea := chrome
        usableArea := total - chrome
        lensCount := lenses.length
        chromeCollapsed := chromeCollapsed
        wcagContrastOk := lenses.all (fun l => decide (l.wcagContrastX100 ≥ minWcagAaContrastX100))
        undoAvailable := lenses.all (·.preservesUndo)
        tapObjectSpeakReachable := lenses.all (·.allowsTapObjectSpeak)
        freeformVibecodeReachable := lenses.all (·.allowsFreeformVibecode)
        totalEgressBytes := sumLensEgress lenses }
  else
    none

/-- Fail-closed verified spatial canvas gate (matching 3-stage oracle `BE3` + `BE5`):
    accepts `lenses` iff `1 <= k <= 7` AND every lens satisfies WCAG AA contrast,
    undo availability, `BE5` non-trapping escape hatches, and `0 B` egress. -/
def tryComposeVerifiedCanvas
    (viewportWidth viewportHeight rawChromeArea : Nat)
    (chromeCollapsed : Bool)
    (lenses : List ViewLens) : Option ComposedSpatialCanvas :=
  match composeSpatialCanvas viewportWidth viewportHeight rawChromeArea chromeCollapsed lenses with
  | none => none
  | some canvas =>
      if canvas.wcagContrastOk &&
         canvas.undoAvailable &&
         canvas.tapObjectSpeakReachable &&
         canvas.freeformVibecodeReachable &&
         decide (canvas.totalEgressBytes = 0) then
        some canvas
      else
        none

/-- Interactive `BE5` non-trapping escape-hatch events available on any composed canvas. -/
inductive CanvasEscapeEvent where
  | undoRollback
  | tapObjectAndSpeak
  | freeformVoiceVibecode
  deriving DecidableEq, Repr

/-- Deterministic 1-step outcome of invoking a `BE5` escape hatch on a composed canvas. -/
inductive CanvasEscapeOutcome where
  | RolledBackCleanly
  | EnteredTapObjectSpeak
  | EnteredFreeformVibecode
  deriving DecidableEq, Repr

/-- Execute a 1-step `BE5` escape hatch from a composed spatial canvas. -/
def tryCanvasEscape (canvas : ComposedSpatialCanvas) (ev : CanvasEscapeEvent) :
    Option CanvasEscapeOutcome :=
  match ev with
  | .undoRollback =>
      if canvas.undoAvailable then some .RolledBackCleanly else none
  | .tapObjectAndSpeak =>
      if canvas.tapObjectSpeakReachable then some .EnteredTapObjectSpeak else none
  | .freeformVoiceVibecode =>
      if canvas.freeformVibecodeReachable then some .EnteredFreeformVibecode else none

/-! ### COMP4 Theorems -/

private theorem composeChainFrom_preservesUndo (acc : ComponentAtom) (rest : List ComponentAtom)
    (hAcc : acc.preservesUndo = true)
    (hAll : ∀ a ∈ rest, a.preservesUndo = true) :
    (composeChainFrom acc rest).preservesUndo = true := by
  induction rest generalizing acc with
  | nil =>
      exact hAcc
  | cons b bs ih =>
      unfold composeChainFrom
      apply ih
      · simp [composeAtoms, hAcc, hAll b (List.Mem.head _)]
      · intro x hx
        exact hAll x (List.Mem.tail _ hx)

/-- `preservesUndo` is closed under arbitrary finite `ComponentAtom` chain composition. -/
theorem undo_preserved_under_atom_chain (xs : List ComponentAtom) (c : ComponentAtom)
    (hAll : ∀ a ∈ xs, a.preservesUndo = true)
    (hComp : composeChain xs = some c) :
    c.preservesUndo = true := by
  cases xs with
  | nil =>
      simp [composeChain] at hComp
  | cons a rest =>
      simp only [composeChain, Option.some.injEq] at hComp
      rw [← hComp]
      exact composeChainFrom_preservesUndo a rest
        (hAll a (List.Mem.head _))
        (fun x hx => hAll x (List.Mem.tail _ hx))

private theorem sumLensEgress_eq_zero_of_all_zero (lenses : List ViewLens)
    (hZero : ∀ l ∈ lenses, l.egressBytes = 0) :
    sumLensEgress lenses = 0 := by
  induction lenses with
  | nil => rfl
  | cons l ls ih =>
      unfold sumLensEgress
      have hL := hZero l (List.Mem.head _)
      have hLs := ih (fun x hx => hZero x (List.Mem.tail _ hx))
      omega

private theorem sumLensEgress_eq_zero_implies_forall (lenses : List ViewLens)
    (hZero : sumLensEgress lenses = 0) :
    ∀ l ∈ lenses, l.egressBytes = 0 := by
  induction lenses with
  | nil =>
      intro l hl
      cases hl
  | cons l ls ih =>
      unfold sumLensEgress at hZero
      intro x hx
      cases hx with
      | head => omega
      | tail _ hTail => exact ih (by omega) x hTail

private theorem compliant_lens_parts (l : ViewLens) (h : l.isCompliant = true) :
    l.wcagContrastX100 ≥ minWcagAaContrastX100 ∧
    l.preservesUndo = true ∧
    l.allowsTapObjectSpeak = true ∧
    l.allowsFreeformVibecode = true ∧
    l.egressBytes = 0 := by
  unfold ViewLens.isCompliant at h
  simp only [Bool.and_eq_true, decide_eq_true_eq] at h
  exact ⟨h.1.1.1.1, h.1.1.1.2, h.1.1.2, h.1.2, h.2⟩

/-- Any lens list outside `1 <= k <= 7` (`k = 0` or `k > 7`) fails closed (`none`). -/
theorem lens_count_out_of_bounds_rejected
    (viewportWidth viewportHeight rawChromeArea : Nat)
    (chromeCollapsed : Bool)
    (lenses : List ViewLens)
    (hOut : lenses.length < minComposedLenses ∨ lenses.length > maxComposedLenses) :
    composeSpatialCanvas viewportWidth viewportHeight rawChromeArea chromeCollapsed lenses = none := by
  unfold composeSpatialCanvas
  have hNot : ¬ (minComposedLenses ≤ lenses.length ∧ lenses.length ≤ maxComposedLenses) := by
    omega
  simp [hNot]

/-- COMP4 Pixel, WCAG & Undo Preservation: composing `k` compliant view lenses
    (`1 <= k <= 7`) inside a collapsed Thumb Capsule spatial canvas strictly preserves
    `usableArea * 100 >= totalArea * 92`, `wcagContrastOk = true`, `undoAvailable = true`,
    `BE5` vibecode reachability, and `0 B` egress. -/
theorem composed_canvas_preserves_92pct_pixels_and_undo
    (viewportWidth viewportHeight rawChromeArea : Nat)
    (lenses : List ViewLens)
    (hK : minComposedLenses ≤ lenses.length ∧ lenses.length ≤ maxComposedLenses)
    (hOk : ∀ l ∈ lenses, l.isCompliant = true) :
    ∃ canvas,
      composeSpatialCanvas viewportWidth viewportHeight rawChromeArea true lenses = some canvas ∧
      canvas.lensCount = lenses.length ∧
      canvas.chromeArea * 100 ≤ canvas.totalArea * 8 ∧
      canvas.usableArea * 100 ≥ canvas.totalArea * 92 ∧
      canvas.wcagContrastOk = true ∧
      canvas.undoAvailable = true ∧
      canvas.tapObjectSpeakReachable = true ∧
      canvas.freeformVibecodeReachable = true ∧
      canvas.totalEgressBytes = 0 := by
  unfold composeSpatialCanvas
  simp only [hK, and_self, ↓reduceIte]
  refine ⟨_, rfl, rfl, ?_, ?_, ?_, ?_, ?_, ?_, ?_⟩
  · dsimp only [composedEffectiveChrome, collapsedCapsuleMaxChromePct]
    simp only [↓reduceIte]
    generalize viewportWidth * viewportHeight = total
    omega
  · dsimp only [composedEffectiveChrome, collapsedCapsuleMaxChromePct]
    simp only [↓reduceIte]
    generalize viewportWidth * viewportHeight = total
    omega
  · exact list_all_true_of_forall _ lenses (fun l hl =>
      decide_eq_true (compliant_lens_parts l (hOk l hl)).1)
  · exact list_all_true_of_forall _ lenses (fun l hl =>
      (compliant_lens_parts l (hOk l hl)).2.1)
  · exact list_all_true_of_forall _ lenses (fun l hl =>
      (compliant_lens_parts l (hOk l hl)).2.2.1)
  · exact list_all_true_of_forall _ lenses (fun l hl =>
      (compliant_lens_parts l (hOk l hl)).2.2.2.1)
  · exact sumLensEgress_eq_zero_of_all_zero lenses (fun l hl =>
      (compliant_lens_parts l (hOk l hl)).2.2.2.2)

/-- COMP4 / BE5 Non-Trapping Closure: under any composition of `1 <= k <= 7` compliant
    view lenses (collapsed or expanded), the user is NEVER trapped — 1-step `undoRollback`,
    `tapObjectAndSpeak`, and `freeformVoiceVibecode` all remain unconditionally reachable. -/
theorem vibecode_never_trapped_under_composition
    (viewportWidth viewportHeight rawChromeArea : Nat)
    (chromeCollapsed : Bool)
    (lenses : List ViewLens)
    (hK : minComposedLenses ≤ lenses.length ∧ lenses.length ≤ maxComposedLenses)
    (hOk : ∀ l ∈ lenses, l.isCompliant = true) :
    ∃ canvas,
      composeSpatialCanvas viewportWidth viewportHeight rawChromeArea chromeCollapsed lenses =
        some canvas ∧
      canvas.undoAvailable = true ∧
      tryCanvasEscape canvas .undoRollback = some .RolledBackCleanly ∧
      tryCanvasEscape canvas .tapObjectAndSpeak = some .EnteredTapObjectSpeak ∧
      tryCanvasEscape canvas .freeformVoiceVibecode = some .EnteredFreeformVibecode := by
  unfold composeSpatialCanvas
  simp only [hK, and_self, ↓reduceIte]
  have hUndo : lenses.all (·.preservesUndo) = true :=
    list_all_true_of_forall _ lenses (fun l hl => (compliant_lens_parts l (hOk l hl)).2.1)
  have hTap : lenses.all (·.allowsTapObjectSpeak) = true :=
    list_all_true_of_forall _ lenses (fun l hl => (compliant_lens_parts l (hOk l hl)).2.2.1)
  have hVibe : lenses.all (·.allowsFreeformVibecode) = true :=
    list_all_true_of_forall _ lenses (fun l hl => (compliant_lens_parts l (hOk l hl)).2.2.2.1)
  refine ⟨_, rfl, hUndo, ?_, ?_, ?_⟩
  · simp [tryCanvasEscape, hUndo]
  · simp [tryCanvasEscape, hTap]
  · simp [tryCanvasEscape, hVibe]

/-- Any single non-compliant lens (low WCAG contrast `< 4.5:1`, dropped undo, blocked
    vibecode escape hatch, or non-zero egress) is rejected fail-closed (`none`) by
    `tryComposeVerifiedCanvas`. -/
theorem non_compliant_lens_rejected_by_verified_canvas
    (viewportWidth viewportHeight rawChromeArea : Nat)
    (chromeCollapsed : Bool)
    (lenses : List ViewLens)
    (hBad : ∃ l ∈ lenses, l.isCompliant = false) :
    tryComposeVerifiedCanvas viewportWidth viewportHeight rawChromeArea chromeCollapsed lenses = none := by
  cases hRes : tryComposeVerifiedCanvas viewportWidth viewportHeight rawChromeArea chromeCollapsed lenses with
  | none => rfl
  | some canvas =>
      simp only [tryComposeVerifiedCanvas] at hRes
      cases hComp : composeSpatialCanvas viewportWidth viewportHeight rawChromeArea chromeCollapsed lenses with
      | none => simp only [hComp] at hRes; cases hRes
      | some c0 =>
          simp only [hComp] at hRes
          split at hRes
          · rename_i hAllOk
            simp only [Bool.and_eq_true, decide_eq_true_eq] at hAllOk
            unfold composeSpatialCanvas at hComp
            split at hComp
            · simp only [Option.some.injEq] at hComp
              rw [← hComp] at hAllOk
              rcases hBad with ⟨l, hlMem, hlFalse⟩
              have hW := forall_of_list_all_true _ lenses hAllOk.1.1.1.1 l hlMem
              have hU := forall_of_list_all_true _ lenses hAllOk.1.1.1.2 l hlMem
              have hT := forall_of_list_all_true _ lenses hAllOk.1.1.2 l hlMem
              have hV := forall_of_list_all_true _ lenses hAllOk.1.2 l hlMem
              have hE := sumLensEgress_eq_zero_implies_forall lenses hAllOk.2 l hlMem
              have hCompTrue : l.isCompliant = true := by
                unfold ViewLens.isCompliant
                simp [hW, hU, hT, hV, hE]
              rw [hCompTrue] at hlFalse
              cases hlFalse
            · cases hComp
          · cases hRes

/-- Any collapsed canvas accepted by `tryComposeVerifiedCanvas` simultaneously guarantees
    lens bounds `1 <= k <= 7`, `>= 92%` usable pixels, WCAG AA contrast, undo availability,
    `BE5` non-trapping reachability, and `0 B` egress. -/
theorem verified_canvas_collapsed_guarantees_all
    (viewportWidth viewportHeight rawChromeArea : Nat)
    (lenses : List ViewLens)
    (canvas : ComposedSpatialCanvas)
    (hOk : tryComposeVerifiedCanvas viewportWidth viewportHeight rawChromeArea true lenses =
      some canvas) :
    minComposedLenses ≤ canvas.lensCount ∧
    canvas.lensCount ≤ maxComposedLenses ∧
    canvas.usableArea * 100 ≥ canvas.totalArea * 92 ∧
    canvas.wcagContrastOk = true ∧
    canvas.undoAvailable = true ∧
    canvas.tapObjectSpeakReachable = true ∧
    canvas.freeformVibecodeReachable = true ∧
    canvas.totalEgressBytes = 0 := by
  simp only [tryComposeVerifiedCanvas] at hOk
  cases hComp : composeSpatialCanvas viewportWidth viewportHeight rawChromeArea true lenses with
  | none => simp only [hComp] at hOk; cases hOk
  | some c0 =>
      simp only [hComp] at hOk
      split at hOk
      · rename_i hCond
        simp only [Option.some.injEq] at hOk
        rw [← hOk]
        simp only [Bool.and_eq_true, decide_eq_true_eq] at hCond
        unfold composeSpatialCanvas at hComp
        split at hComp
        · rename_i hLen
          simp only [Option.some.injEq] at hComp
          rw [← hComp] at hCond ⊢
          refine ⟨hLen.1, hLen.2, ?_, hCond.1.1.1.1, hCond.1.1.1.2, hCond.1.1.2, hCond.1.2, hCond.2⟩
          dsimp only [composedEffectiveChrome, collapsedCapsuleMaxChromePct]
          simp only [↓reduceIte]
          generalize viewportWidth * viewportHeight = total
          omega
        · cases hComp
      · cases hOk


/-! ## Concrete Flagship Cross-Domain Synergy Definitions & Verified Witnesses -/

def compliantLens (wcag : Nat) : ViewLens :=
  { wcagContrastX100 := wcag
    preservesUndo := true
    allowsTapObjectSpeak := true
    allowsFreeformVibecode := true
    egressBytes := 0 }

-- Synergy 1: Anti-Deepfake Family Circle (PeerQR -> SwPoh1 -> MarkdownFact -> TriggerEvent)
def atomPeerQrIngest : ComponentAtom :=
  { inPort := .EvidenceBlob, outPort := .SignedSwPoh1, introducesTaint := true,
    egressBytes := 0, biometricBytes := 0, seedBytes := 0,
    conservesValue := true, requiresHumanGateForL3 := true, preservesUndo := true }

def atomSwPoh1Verify : ComponentAtom :=
  { inPort := .SignedSwPoh1, outPort := .MarkdownFact, introducesTaint := false,
    egressBytes := 0, biometricBytes := 0, seedBytes := 0,
    conservesValue := true, requiresHumanGateForL3 := true, preservesUndo := true }

def atomFamilyAlertCard : ComponentAtom :=
  { inPort := .MarkdownFact, outPort := .TriggerEvent, introducesTaint := false,
    egressBytes := 0, biometricBytes := 0, seedBytes := 0,
    conservesValue := true, requiresHumanGateForL3 := true, preservesUndo := true }

def chainAntiDeepfakeFamily : List ComponentAtom :=
  [atomPeerQrIngest, atomSwPoh1Verify, atomFamilyAlertCard]

-- Synergy 2: Self-Auditing Medical Bill & Lab Guardian (CameraOCR -> BiomarkerSample -> MoneyMinorUnit -> MarkdownFact)
def atomMedOcrIngest : ComponentAtom :=
  { inPort := .EvidenceBlob, outPort := .BiomarkerSample, introducesTaint := true,
    egressBytes := 0, biometricBytes := 0, seedBytes := 0,
    conservesValue := true, requiresHumanGateForL3 := true, preservesUndo := true }

def atomLabCptCrossCheck : ComponentAtom :=
  { inPort := .BiomarkerSample, outPort := .MoneyMinorUnit, introducesTaint := false,
    egressBytes := 0, biometricBytes := 0, seedBytes := 0,
    conservesValue := true, requiresHumanGateForL3 := true, preservesUndo := true }

def atomEobConservationAudit : ComponentAtom :=
  { inPort := .MoneyMinorUnit, outPort := .MarkdownFact, introducesTaint := false,
    egressBytes := 0, biometricBytes := 0, seedBytes := 0,
    conservesValue := true, requiresHumanGateForL3 := true, preservesUndo := true }

def chainMedicalGuardian : List ComponentAtom :=
  [atomMedOcrIngest, atomLabCptCrossCheck, atomEobConservationAudit]

def valueStepsMedicalEob : List ValueFlowStep :=
  [ { atom := atomMedOcrIngest, inCents := 125000, outCents := 48000, feeCents := 77000 }
  , { atom := atomLabCptCrossCheck, inCents := 48000, outCents := 38000, feeCents := 10000 }
  , { atom := atomEobConservationAudit, inCents := 38000, outCents := 38000, feeCents := 0 } ]

-- Synergy 3: Closed-Loop Pantry -> Recipe -> Budget -> Tax Binder (CameraOCR -> InventoryItem -> MoneyMinorUnit -> MarkdownFact)
def atomGroceryReceiptOcr : ComponentAtom :=
  { inPort := .EvidenceBlob, outPort := .InventoryItem, introducesTaint := true,
    egressBytes := 0, biometricBytes := 0, seedBytes := 0,
    conservesValue := true, requiresHumanGateForL3 := true, preservesUndo := true }

def atomPantryRecipePlanner : ComponentAtom :=
  { inPort := .InventoryItem, outPort := .MoneyMinorUnit, introducesTaint := false,
    egressBytes := 0, biometricBytes := 0, seedBytes := 0,
    conservesValue := true, requiresHumanGateForL3 := true, preservesUndo := true }

def atomBudgetTaxBinder : ComponentAtom :=
  { inPort := .MoneyMinorUnit, outPort := .MarkdownFact, introducesTaint := false,
    egressBytes := 0, biometricBytes := 0, seedBytes := 0,
    conservesValue := true, requiresHumanGateForL3 := true, preservesUndo := true }

def chainPantryRecipeBudget : List ComponentAtom :=
  [atomGroceryReceiptOcr, atomPantryRecipePlanner, atomBudgetTaxBinder]

def valueStepsGroceryBudgetTax : List ValueFlowStep :=
  [ { atom := atomGroceryReceiptOcr, inCents := 4850, outCents := 4500, feeCents := 350 }
  , { atom := atomPantryRecipePlanner, inCents := 4500, outCents := 4200, feeCents := 300 }
  , { atom := atomBudgetTaxBinder, inCents := 4200, outCents := 4200, feeCents := 0 } ]

-- Synergy 4: OBD-II Car Doctor x Warranty Vault (BLE -> EvidenceBlob -> MarkdownFact -> MoneyMinorUnit)
def atomObd2BleIngest : ComponentAtom :=
  { inPort := .TriggerEvent, outPort := .EvidenceBlob, introducesTaint := true,
    egressBytes := 0, biometricBytes := 0, seedBytes := 0,
    conservesValue := true, requiresHumanGateForL3 := true, preservesUndo := true }

def atomDtcDiagMatch : ComponentAtom :=
  { inPort := .EvidenceBlob, outPort := .MarkdownFact, introducesTaint := false,
    egressBytes := 0, biometricBytes := 0, seedBytes := 0,
    conservesValue := true, requiresHumanGateForL3 := true, preservesUndo := true }

def atomWarrantyClaimVault : ComponentAtom :=
  { inPort := .MarkdownFact, outPort := .MoneyMinorUnit, introducesTaint := false,
    egressBytes := 0, biometricBytes := 0, seedBytes := 0,
    conservesValue := true, requiresHumanGateForL3 := true, preservesUndo := true }

def chainObd2WarrantyVault : List ComponentAtom :=
  [atomObd2BleIngest, atomDtcDiagMatch, atomWarrantyClaimVault]

def valueStepsObd2Warranty : List ValueFlowStep :=
  [ { atom := atomObd2BleIngest, inCents := 85000, outCents := 85000, feeCents := 0 }
  , { atom := atomDtcDiagMatch, inCents := 85000, outCents := 75000, feeCents := 10000 }
  , { atom := atomWarrantyClaimVault, inCents := 75000, outCents := 75000, feeCents := 0 } ]

/-- Flagship Witness 1: Anti-Deepfake Family Circle composes type-safely with 0 B
    egress/biometric/seed exposure, retains `Tainted` provenance from `PeerQR`,
    permits `L2` review card while blocking autonomous `L1`/`L3`, and meets `COMP4`/`BE5`. -/
theorem synergy_anti_deepfake_family_circle_verified :
    ∃ c cv,
      tryComposeChain chainAntiDeepfakeFamily = some c ∧
      tryComposeVerifiedCanvas 393 852 50000 true
        [compliantLens 720, compliantLens 610, compliantLens 540] = some cv ∧
      c.inPort = .EvidenceBlob ∧
      c.outPort = .TriggerEvent ∧
      c.egressBytes = 0 ∧
      c.biometricBytes = 0 ∧
      c.seedBytes = 0 ∧
      propagateTaint (sourceTaint .PeerQR) c = .Tainted ∧
      evaluateCompositionAutonomy c (sourceTaint .PeerQR) .L2ProposeCard false =
        .SurfacedReviewCardL2 ∧
      evaluateCompositionAutonomy c (sourceTaint .PeerQR) .L3IrreversibleOrValue true =
        .BlockedTaintedL3 ∧
      cv.usableArea * 100 ≥ cv.totalArea * 92 ∧
      cv.undoAvailable = true := by
  refine ⟨_, _, rfl, rfl, ?_⟩
  decide

/-- Flagship Witness 2: Self-Auditing Medical Bill & Lab Guardian composes cleanly,
    conserves `125000 = 38000 + 87000` cents with `0 B` egress, blocks tainted `L3`,
    surfaces `L2` dispute review card, and preserves `>= 92%` collapsed viewport pixels. -/
theorem synergy_self_auditing_medical_bill_lab_guardian_verified :
    ∃ c vf cv,
      tryComposeChain chainMedicalGuardian = some c ∧
      composeValueChain valueStepsMedicalEob = some vf ∧
      tryComposeVerifiedCanvas 1024 768 90000 true
        [compliantLens 710, compliantLens 620, compliantLens 510, compliantLens 480] = some cv ∧
      c.inPort = .EvidenceBlob ∧
      c.outPort = .MarkdownFact ∧
      c.egressBytes = 0 ∧
      vf.totalInCents = 125000 ∧
      vf.totalOutCents = 38000 ∧
      vf.totalFeesCents = 87000 ∧
      vf.totalInCents = vf.totalOutCents + vf.totalFeesCents ∧
      evaluateCompositionAutonomy c (sourceTaint .CameraOCR) .L2ProposeCard false =
        .SurfacedReviewCardL2 ∧
      evaluateCompositionAutonomy c (sourceTaint .CameraOCR) .L3IrreversibleOrValue true =
        .BlockedTaintedL3 ∧
      cv.usableArea * 100 ≥ cv.totalArea * 92 ∧
      cv.undoAvailable = true := by
  refine ⟨_, _, _, rfl, rfl, rfl, ?_⟩
  decide

/-- Flagship Witness 3: Closed-Loop Pantry -> Recipe -> Budget -> Tax Deduction Binder
    conserves `4850 = 4200 + 650` cents with `0 B` egress, blocks tainted autonomous `L1`/`L3`,
    and preserves `>= 92%` pixels + `BE5` undo/vibecode reachability. -/
theorem synergy_closed_loop_pantry_recipe_budget_verified :
    ∃ c vf cv,
      tryComposeChain chainPantryRecipeBudget = some c ∧
      composeValueChain valueStepsGroceryBudgetTax = some vf ∧
      tryComposeVerifiedCanvas 393 852 45000 true
        [compliantLens 680, compliantLens 530, compliantLens 490] = some cv ∧
      c.inPort = .EvidenceBlob ∧
      c.outPort = .MarkdownFact ∧
      c.egressBytes = 0 ∧
      vf.totalInCents = 4850 ∧
      vf.totalOutCents = 4200 ∧
      vf.totalFeesCents = 650 ∧
      vf.totalInCents = vf.totalOutCents + vf.totalFeesCents ∧
      evaluateCompositionAutonomy c (sourceTaint .CameraOCR) .L1SafeTransform false =
        .BlockedTaintedAutonomousL1 ∧
      evaluateCompositionAutonomy c (sourceTaint .CameraOCR) .L2ProposeCard false =
        .SurfacedReviewCardL2 ∧
      cv.usableArea * 100 ≥ cv.totalArea * 92 ∧
      cv.undoAvailable = true := by
  refine ⟨_, _, _, rfl, rfl, rfl, ?_⟩
  decide

/-- Flagship Witness 4: OBD-II Car Doctor x Warranty Vault composes `BLE` telemetry into
    warranty claim estimation conserving `85000 = 75000 + 10000` cents with `0 B` egress,
    tainted `L3` block, `L2` diagnostic review card, and `COMP4`/`BE5` conformance. -/
theorem synergy_obd2_car_doctor_warranty_vault_verified :
    ∃ c vf cv,
      tryComposeChain chainObd2WarrantyVault = some c ∧
      composeValueChain valueStepsObd2Warranty = some vf ∧
      tryComposeVerifiedCanvas 393 852 45000 true
        [compliantLens 700, compliantLens 560, compliantLens 500] = some cv ∧
      c.inPort = .TriggerEvent ∧
      c.outPort = .MoneyMinorUnit ∧
      c.egressBytes = 0 ∧
      vf.totalInCents = 85000 ∧
      vf.totalOutCents = 75000 ∧
      vf.totalFeesCents = 10000 ∧
      vf.totalInCents = vf.totalOutCents + vf.totalFeesCents ∧
      evaluateCompositionAutonomy c (sourceTaint .BLE) .L2ProposeCard false =
        .SurfacedReviewCardL2 ∧
      evaluateCompositionAutonomy c (sourceTaint .BLE) .L3IrreversibleOrValue false =
        .BlockedTaintedL3 ∧
      cv.usableArea * 100 ≥ cv.totalArea * 92 ∧
      cv.undoAvailable = true := by
  refine ⟨_, _, _, rfl, rfl, rfl, ?_⟩
  decide


/-! ## `#eval` JSON Conformance Table Export (`component_composition_lattice_table.json`) -/

def q (s : String) : String := "\"" ++ s ++ "\""
def row (cells : List String) : String := "[" ++ ",".intercalate (cells.map q) ++ "]"

-- Helper clean atoms for COMP1-COMP3 conformance rows
def cleanVaultToMoney : ComponentAtom :=
  { inPort := .MarkdownFact, outPort := .MoneyMinorUnit, introducesTaint := false,
    egressBytes := 0, biometricBytes := 0, seedBytes := 0,
    conservesValue := true, requiresHumanGateForL3 := true, preservesUndo := true }

def cleanMoneyToFact : ComponentAtom :=
  { inPort := .MoneyMinorUnit, outPort := .MarkdownFact, introducesTaint := false,
    egressBytes := 0, biometricBytes := 0, seedBytes := 0,
    conservesValue := true, requiresHumanGateForL3 := true, preservesUndo := true }

def cleanFactToTrigger : ComponentAtom :=
  { inPort := .MarkdownFact, outPort := .TriggerEvent, introducesTaint := false,
    egressBytes := 0, biometricBytes := 0, seedBytes := 0,
    conservesValue := true, requiresHumanGateForL3 := true, preservesUndo := true }

def cleanTriggerToEvidence : ComponentAtom :=
  { inPort := .TriggerEvent, outPort := .EvidenceBlob, introducesTaint := false,
    egressBytes := 0, biometricBytes := 0, seedBytes := 0,
    conservesValue := true, requiresHumanGateForL3 := true, preservesUndo := true }

def cleanEvidenceToMoney : ComponentAtom :=
  { inPort := .EvidenceBlob, outPort := .MoneyMinorUnit, introducesTaint := false,
    egressBytes := 0, biometricBytes := 0, seedBytes := 0,
    conservesValue := true, requiresHumanGateForL3 := true, preservesUndo := true }

def clipboardTaintAtom : ComponentAtom :=
  { inPort := .EvidenceBlob, outPort := .MarkdownFact, introducesTaint := true,
    egressBytes := 0, biometricBytes := 0, seedBytes := 0,
    conservesValue := true, requiresHumanGateForL3 := true, preservesUndo := true }

-- COMP1 rows (11 rows: 4 lattice laws + 7 source/autonomy checks)
def comp1LatticeRow (cid : String) (x y : TaintLevel) : String :=
  let j := joinTaint x y
  let commOk := decide (joinTaint x y = joinTaint y x)
  let idemOk := decide (joinTaint j j = j)
  let lubOk := decide (taintLe x j = true ∧ taintLe y j = true)
  row [ "comp1_taint_lattice_autonomy"
      , cid
      , "in1=" ++ x.name ++ "|in2=" ++ y.name
      , "join=" ++ j.name ++
        "|comm=" ++ toString commOk ++
        "|idem=" ++ toString idemOk ++
        "|lub=" ++ toString lubOk ]

def comp1AutonomyRow
    (cid : String) (src : DataSource) (chain : List ComponentAtom)
    (lvl : AutonomyLevel) (confirmed : Bool) : String :=
  let incoming := sourceTaint src
  let outTaint := propagateChainTaint incoming chain
  let decStr :=
    match composeChain chain with
    | none => "empty_chain"
    | some c =>
        let d := evaluateCompositionAutonomy c incoming lvl confirmed
        "out_taint=" ++ outTaint.name ++
        "|decision=" ++ d.name ++
        "|l1_exec=" ++ toString d.allowsL1Execution ++
        "|l3_exec=" ++ toString d.allowsL3Execution
  row [ "comp1_taint_lattice_autonomy"
      , cid
      , "src=" ++ src.name ++
        "|chain_len=" ++ toString chain.length ++
        "|lvl=" ++ lvl.name ++
        "|confirm=" ++ toString confirmed
      , decStr ]

def comp1Rows : List String :=
  [ comp1LatticeRow "lattice_join_clean_clean" .Clean .Clean
  , comp1LatticeRow "lattice_join_clean_tainted" .Clean .Tainted
  , comp1LatticeRow "lattice_join_tainted_clean" .Tainted .Clean
  , comp1LatticeRow "lattice_join_tainted_tainted" .Tainted .Tainted
  , comp1AutonomyRow "source_camera_ocr_blocks_autonomous_l1"
      .CameraOCR chainPantryRecipeBudget .L1SafeTransform false
  , comp1AutonomyRow "source_clipboard_blocks_tainted_l3_even_confirmed"
      .Clipboard [clipboardTaintAtom, cleanVaultToMoney, cleanMoneyToFact]
      .L3IrreversibleOrValue true
  , comp1AutonomyRow "source_ble_permits_l2_review_card_zero_mutation"
      .BLE chainObd2WarrantyVault .L2ProposeCard false
  , comp1AutonomyRow "source_peer_qr_blocks_autonomous_l3"
      .PeerQR chainAntiDeepfakeFamily .L3IrreversibleOrValue false
  , comp1AutonomyRow "clean_local_vault_permits_autonomous_l1"
      .LocalSignedVault [cleanVaultToMoney, cleanMoneyToFact, cleanFactToTrigger]
      .L1SafeTransform false
  , comp1AutonomyRow "clean_local_vault_blocks_headless_l3"
      .LocalSignedVault [cleanVaultToMoney, cleanMoneyToFact]
      .L3IrreversibleOrValue false
  , comp1AutonomyRow "clean_local_vault_permits_human_confirmed_l3"
      .LocalSignedVault [cleanVaultToMoney, cleanMoneyToFact]
      .L3IrreversibleOrValue true ]

-- COMP2 rows (8 rows: zero-egress closures + smuggling rejections)
def comp2Row (cid : String) (desc : String) (chain : List ComponentAtom) : String :=
  let res :=
    match tryComposeChain chain with
    | none =>
        "accepted=false|reason=privacy_leak_rejected"
    | some c =>
        "accepted=true|egress=" ++ toString c.egressBytes ++
        "|bio=" ++ toString c.biometricBytes ++
        "|seed=" ++ toString c.seedBytes
  row [ "comp2_zero_egress_closure", cid, desc, res ]

def comp2Rows : List String :=
  [ comp2Row "pair_compose_zero_egress_closed"
      "len=2|egress=0+0|bio=0+0|seed=0+0"
      [cleanVaultToMoney, cleanMoneyToFact]
  , comp2Row "five_atom_chain_zero_egress_closed"
      "len=5|egress=0|bio=0|seed=0"
      [cleanVaultToMoney, cleanMoneyToFact, cleanFactToTrigger,
       cleanTriggerToEvidence, cleanEvidenceToMoney]
  , comp2Row "egress_smuggling_1byte_left_rejected"
      "len=2|bad_side=left|egress=1|bio=0|seed=0"
      [{ cleanVaultToMoney with egressBytes := 1 }, cleanMoneyToFact]
  , comp2Row "egress_smuggling_42bytes_right_rejected"
      "len=2|bad_side=right|egress=42|bio=0|seed=0"
      [cleanVaultToMoney, { cleanMoneyToFact with egressBytes := 42 }]
  , comp2Row "biometric_leak_16bytes_rejected"
      "len=2|bad_side=right|egress=0|bio=16|seed=0"
      [cleanVaultToMoney, { cleanMoneyToFact with biometricBytes := 16 }]
  , comp2Row "seed_leak_32bytes_rejected"
      "len=2|bad_side=left|egress=0|bio=0|seed=32"
      [{ cleanVaultToMoney with seedBytes := 32 }, cleanMoneyToFact]
  , comp2Row "mid_chain_egress_smuggling_rejected"
      "len=4|bad_idx=2|egress=8|bio=0|seed=0"
      [cleanVaultToMoney, cleanMoneyToFact,
       { cleanFactToTrigger with egressBytes := 8 }, cleanTriggerToEvidence]
  , comp2Row "singleton_seed_smuggler_rejected"
      "len=1|bad_idx=0|egress=0|bio=0|seed=64"
      [{ cleanVaultToMoney with seedBytes := 64 }] ]

-- COMP3 rows (9 rows: port-type matching/mismatching + Percolator value conservation)
def comp3PortRow (cid : String) (a b : ComponentAtom) : String :=
  let res :=
    match tryComposeTyped a b with
    | none =>
        "accepted=false|reason=port_mismatch_rejected"
    | some c =>
        "accepted=true|in_port=" ++ c.inPort.name ++ "|out_port=" ++ c.outPort.name
  row [ "comp3_port_safety_conservation"
      , cid
      , "a_out=" ++ a.outPort.name ++ "|b_in=" ++ b.inPort.name
      , res ]

def comp3ValueRow (cid : String) (desc : String) (steps : List ValueFlowStep) : String :=
  let res :=
    match composeValueChain steps with
    | none =>
        "accepted=false|conserved=false"
    | some vf =>
        let ok := decide (vf.totalInCents = vf.totalOutCents + vf.totalFeesCents)
        "accepted=true|total_in=" ++ toString vf.totalInCents ++
        "|total_out=" ++ toString vf.totalOutCents ++
        "|total_fees=" ++ toString vf.totalFeesCents ++
        "|conserved=" ++ toString ok
  row [ "comp3_port_safety_conservation", cid, desc, res ]

def comp3Rows : List String :=
  [ comp3PortRow "typed_port_match_evidence_to_money_ok"
      cleanTriggerToEvidence cleanEvidenceToMoney
  , comp3PortRow "typed_port_mismatch_biomarker_vs_money_rejected"
      atomMedOcrIngest atomEobConservationAudit
  , comp3PortRow "typed_port_mismatch_inventory_vs_swpoh1_rejected"
      atomGroceryReceiptOcr atomSwPoh1Verify
  , comp3PortRow "typed_port_mismatch_markdown_vs_trigger_rejected"
      cleanMoneyToFact cleanTriggerToEvidence
  , comp3ValueRow "grocery_receipt_to_budget_to_tax_conserves"
      "chain=receipt_ocr->budget->tax_binder|steps=3|in=4850"
      valueStepsGroceryBudgetTax
  , comp3ValueRow "medical_eob_to_conservation_audit_conserves"
      "chain=medical_eob->plan_adj->patient_audit|steps=3|in=125000"
      valueStepsMedicalEob
  , comp3ValueRow "medical_eob_1cent_discrepancy_rejected"
      "chain=medical_eob_overbilled|steps=2|in=125000|sum=124999"
      [ { atom := atomMedOcrIngest, inCents := 125000, outCents := 48000, feeCents := 76999 }
      , { atom := atomLabCptCrossCheck, inCents := 48000, outCents := 38000, feeCents := 10000 } ]
  , comp3ValueRow "handoff_value_minting_between_stages_rejected"
      "chain=stage1_out_4500->stage2_in_4600|steps=2"
      [ { atom := atomGroceryReceiptOcr, inCents := 4850, outCents := 4500, feeCents := 350 }
      , { atom := atomPantryRecipePlanner, inCents := 4600, outCents := 4300, feeCents := 300 } ]
  , comp3ValueRow "non_conserving_atom_flag_rejected"
      "chain=unverified_rounding_atom|conserves_flag=false"
      [ { atom := { cleanVaultToMoney with conservesValue := false },
          inCents := 1000, outCents := 900, feeCents := 100 } ] ]

-- COMP4 rows (6 rows: 1..7 lenses, collapsed 92% pixels, WCAG, BE5 escape hatches, rejections)
def comp4CanvasRow
    (cid : String) (vw vh rawChrome : Nat) (collapsed : Bool) (lenses : List ViewLens) : String :=
  let res :=
    match tryComposeVerifiedCanvas vw vh rawChrome collapsed lenses with
    | none =>
        "accepted=false|reason=canvas_bounds_or_be5_rejected"
    | some cv =>
        let ge92 := decide (cv.usableArea * 100 ≥ cv.totalArea * 92)
        let be5Ok :=
          (tryCanvasEscape cv .undoRollback).isSome &&
          (tryCanvasEscape cv .tapObjectAndSpeak).isSome &&
          (tryCanvasEscape cv .freeformVoiceVibecode).isSome
        "accepted=true|k=" ++ toString cv.lensCount ++
        "|ge92pct=" ++ toString ge92 ++
        "|wcag=" ++ toString cv.wcagContrastOk ++
        "|undo=" ++ toString cv.undoAvailable ++
        "|be5_untrapped=" ++ toString be5Ok ++
        "|egress=" ++ toString cv.totalEgressBytes
  row [ "comp4_spatial_ui_and_be5"
      , cid
      , "vw=" ++ toString vw ++
        "|vh=" ++ toString vh ++
        "|k=" ++ toString lenses.length ++
        "|collapsed=" ++ toString collapsed
      , res ]

def comp4Rows : List String :=
  [ comp4CanvasRow "canvas_1_lens_iphone_393x852_collapsed_92pct"
      393 852 50000 true [compliantLens 720]
  , comp4CanvasRow "canvas_4_lenses_ipad_1024x768_collapsed_92pct"
      1024 768 90000 true
      [compliantLens 710, compliantLens 620, compliantLens 530, compliantLens 510]
  , comp4CanvasRow "canvas_7_lenses_boundary_collapsed_92pct"
      1440 900 120000 true
      [compliantLens 700, compliantLens 650, compliantLens 600, compliantLens 550,
       compliantLens 500, compliantLens 480, compliantLens 450]
  , comp4CanvasRow "canvas_0_lenses_empty_rejected"
      393 852 50000 true []
  , comp4CanvasRow "canvas_8_lenses_over_cap_rejected"
      1440 900 120000 true
      [compliantLens 700, compliantLens 650, compliantLens 600, compliantLens 550,
       compliantLens 500, compliantLens 480, compliantLens 460, compliantLens 450]
  , comp4CanvasRow "canvas_low_contrast_or_missing_undo_rejected"
      393 852 50000 true
      [compliantLens 700, { compliantLens 420 with preservesUndo := false }] ]

-- Flagship Cross-Domain Synergy rows (4 rows)
def flagshipSynergyRow
    (cid : String) (src : DataSource) (chain : List ComponentAtom)
    (vSteps : Option (List ValueFlowStep))
    (vw vh rawChrome : Nat) (lenses : List ViewLens) : String :=
  let chainSummary :=
    match tryComposeChain chain with
    | none => "chain=rejected"
    | some c =>
        let incoming := sourceTaint src
        let outTaint := propagateTaint incoming c
        let dL1 := evaluateCompositionAutonomy c incoming .L1SafeTransform false
        let dL2 := evaluateCompositionAutonomy c incoming .L2ProposeCard false
        let dL3 := evaluateCompositionAutonomy c incoming .L3IrreversibleOrValue true
        "chain=ok|egress=" ++ toString c.egressBytes ++
        "|bio=" ++ toString c.biometricBytes ++
        "|seed=" ++ toString c.seedBytes ++
        "|taint=" ++ outTaint.name ++
        "|l1=" ++ dL1.name ++
        "|l2=" ++ dL2.name ++
        "|l3=" ++ dL3.name
  let valSummary :=
    match vSteps with
    | none => "|val=na"
    | some steps =>
        match composeValueChain steps with
        | none => "|val=rejected"
        | some vf =>
            let ok := decide (vf.totalInCents = vf.totalOutCents + vf.totalFeesCents)
            "|val=" ++ toString vf.totalInCents ++ "=" ++
            toString vf.totalOutCents ++ "+" ++ toString vf.totalFeesCents ++
            "|cons=" ++ toString ok
  let uiSummary :=
    match tryComposeVerifiedCanvas vw vh rawChrome true lenses with
    | none => "|ui=rejected"
    | some cv =>
        let ge92 := decide (cv.usableArea * 100 ≥ cv.totalArea * 92)
        "|ui_ge92=" ++ toString ge92 ++ "|undo=" ++ toString cv.undoAvailable
  row [ "flagship_cross_domain_synergies"
      , cid
      , "src=" ++ src.name ++
        "|atoms=" ++ toString chain.length ++
        "|lenses=" ++ toString lenses.length ++
        "|vw=" ++ toString vw ++ "x" ++ toString vh
      , chainSummary ++ valSummary ++ uiSummary ]

def synergyRows : List String :=
  [ flagshipSynergyRow "synergy_anti_deepfake_family_circle"
      .PeerQR chainAntiDeepfakeFamily none 393 852 50000
      [compliantLens 720, compliantLens 610, compliantLens 540]
  , flagshipSynergyRow "synergy_self_auditing_medical_bill_lab_guardian"
      .CameraOCR chainMedicalGuardian (some valueStepsMedicalEob) 1024 768 90000
      [compliantLens 710, compliantLens 620, compliantLens 510, compliantLens 480]
  , flagshipSynergyRow "synergy_closed_loop_pantry_recipe_budget"
      .CameraOCR chainPantryRecipeBudget (some valueStepsGroceryBudgetTax) 393 852 45000
      [compliantLens 680, compliantLens 530, compliantLens 490]
  , flagshipSynergyRow "synergy_obd2_car_doctor_warranty_vault"
      .BLE chainObd2WarrantyVault (some valueStepsObd2Warranty) 393 852 45000
      [compliantLens 700, compliantLens 560, compliantLens 500] ]

def exportTable : String :=
  "[" ++
    ",".intercalate (comp1Rows ++ comp2Rows ++ comp3Rows ++ comp4Rows ++ synergyRows) ++
  "]"

end ComponentCompositionLattice

#eval ComponentCompositionLattice.exportTable
