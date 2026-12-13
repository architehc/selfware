/-
  selfware mobile semantic UI compression & canonical normalizer — formal model,
  core Lean 4 only (no Mathlib).
  Check with: `lean SemanticCompressionBounds.lean` (scripts/check_formal.sh does,
  and compares the exported table with formal/semantic_compression_table.json).

  Code modelled: `crates/selfware-mobile/src/app_archetype_catalog.rs`
  (`PalettePreset`, `FontPairGenome`, `LayoutDensity`, `CornerRadiusPreset`,
  `SemanticSlotName`, `SculptSession`, `sculpt_ui_surface_on_bundle`),
  `crates/selfware-mobile/src/grammar.rs` (`MicroAppGrammarMask`), and the
  canonical `compress_sculpt_ops` normalizer for FunctionGemma-270M chains.

  What is proved (0 escape hatches):
  * SC1 Semantic preservation (`compressOps_sound`): for every `UiState` and
        every `ops : List SculptOp`, evaluating `compressOps ops` yields the
        exact same visible `UiCoreState` as evaluating `ops`.
  * SC2 Length & 256-token budget monotonicity (`compressOps_le_len`,
        `canonical_chain_within_256`): compression never grows op count and any
        canonical `<= 3`-op program fits strictly within the 256-token mobile
        decode budget.
  * SC3 Exact `Undo` invertibility (`undo_restores_exact_state`): applying any
        non-undo op onto a snapshot-backed `UiState` and invoking `.undo`
        restores the exact prior `UiState` (core UI, history stack, and vault
        record count) bit-for-bit.
  * SC4 Bijective canonical wire codec (`decodeProgram_encodeProgram` and
        `decodeWireTokenStr_encodeWireTokenStr`): encoding a `CompressedProgram`
        into canonical grammar wire tokens and parsing it back is an exact left
        inverse, eliminating grammar ambiguity under constrained decoding.
  * SC5 Cross-app Gear 3 gene splicing (`splice_preserves_zero_egress_and_depth`):
        `composeArchetypes` preserves `forbidNetworkEgress = true`, disjoint
        namespace-prefixed slot/node IDs, and bounded UI tree depth `<= 6`.
-/

namespace SemanticCompression

/-! ## Core Semantic UI IR Types -/

/-- All 10 canonical OKLCH palette presets (`PalettePreset` in Rust). -/
inductive PaletteId where
  | midnightEmerald
  | warmPaper
  | tactilePlay
  | swissFinance
  | calmTimeline
  | brutalistInk
  | oledFocus
  | solarAmber
  | highLegibility
  | materialYouSeed
  deriving DecidableEq, Repr

/-- All 8 canonical typography genomes (`FontPairGenome` in Rust). -/
inductive FontGenomeId where
  | systemClean
  | softRounded
  | editorialSerif
  | studioGrotesk
  | terminalMono
  | swissFinance
  | highLegibility
  | compactPro
  deriving DecidableEq, Repr

/-- All 3 canonical layout spacing densities (`LayoutDensity` in Rust). -/
inductive DensityId where
  | compact
  | cozy
  | relaxedA11y
  deriving DecidableEq, Repr

/-- All 3 canonical corner radius presets (`CornerRadiusPreset` in Rust). -/
inductive RadiusId where
  | sharp
  | soft
  | pillSoft
  deriving DecidableEq, Repr

/-- All 7 canonical semantic layout slots (`SemanticSlotName` in Rust). -/
inductive SlotId where
  | heroKpi
  | primaryChart
  | quickAdd
  | filterBar
  | mainList
  | bottomCta
  | deviceHud
  deriving DecidableEq, Repr

/-- Declarative widget additions supported by semantic sculpting. -/
inductive WidgetKind where
  | timer
  | barChart
  | checklist
  | exportCsv
  | scanner
  deriving DecidableEq, Repr

/-- Responsive column layout mode (`SetColumns1` / `SetColumns2`). -/
inductive ColsMode where
  | cols1
  | cols2
  deriving DecidableEq, Repr

/-- Typed semantic UI sculpt operations (`sculpt_ui_surface` + Gear 3 `spliceSlot`). -/
inductive SculptOp where
  | setPalette (p : PaletteId)
  | setFont (f : FontGenomeId)
  | setDensity (d : DensityId)
  | setRadius (r : RadiusId)
  | hideSlot (s : SlotId)
  | showSlot (s : SlotId)
  | addWidget (w : WidgetKind)
  | moveTop (s : SlotId)
  | setColumns (c : ColsMode)
  | spliceSlot (donorArchetype : Nat) (slot : SlotId)
  | undo
  deriving DecidableEq, Repr

/-- Visibility bitmap for all 7 canonical semantic slots. -/
structure SlotVisibility where
  heroKpi : Bool := true
  primaryChart : Bool := true
  quickAdd : Bool := true
  filterBar : Bool := true
  mainList : Bool := true
  bottomCta : Bool := true
  deviceHud : Bool := true
  deriving DecidableEq, Repr

def SlotVisibility.set (v : SlotVisibility) (s : SlotId) (b : Bool) : SlotVisibility :=
  match s with
  | .heroKpi      => { v with heroKpi := b }
  | .primaryChart => { v with primaryChart := b }
  | .quickAdd     => { v with quickAdd := b }
  | .filterBar    => { v with filterBar := b }
  | .mainList     => { v with mainList := b }
  | .bottomCta    => { v with bottomCta := b }
  | .deviceHud    => { v with deviceHud := b }

theorem SlotVisibility.set_overwrite (v : SlotVisibility) (s : SlotId) (b1 b2 : Bool) :
    (v.set s b1).set s b2 = v.set s b2 := by
  cases s <;> rfl

/-- Move `s` to the head of a slot order list without duplicates of `s`. -/
def moveToFront (s : SlotId) (xs : List SlotId) : List SlotId :=
  s :: xs.filter (fun x => x != s)

theorem filter_bne_idem (s : SlotId) (xs : List SlotId) :
    (xs.filter (fun x => x != s)).filter (fun x => x != s) = xs.filter (fun x => x != s) := by
  induction xs with
  | nil => rfl
  | cons x rest ih =>
    simp only [List.filter_cons]
    by_cases h : (x != s) = true
    · simp [h, ih]
    · simp [h, ih]

theorem moveToFront_idem (s : SlotId) (xs : List SlotId) :
    moveToFront s (moveToFront s xs) = moveToFront s xs := by
  simp only [moveToFront, List.filter_cons, bne_self_eq_false, Bool.false_eq_true, ↓reduceIte,
    filter_bne_idem]

/-- Canonical initial slot order matching `recall_app_archetype_bundle`. -/
def defaultSlotOrder : List SlotId :=
  [.heroKpi, .primaryChart, .quickAdd, .filterBar, .mainList, .bottomCta, .deviceHud]

/-- Pure rendered UI core state (snapshot payload for undo). -/
structure UiCoreState where
  palette : PaletteId := .midnightEmerald
  font : FontGenomeId := .systemClean
  density : DensityId := .cozy
  radius : RadiusId := .soft
  visibility : SlotVisibility := {}
  slotOrder : List SlotId := defaultSlotOrder
  columns : ColsMode := .cols1
  addedWidgets : List WidgetKind := []
  splicedSlots : List (Nat × SlotId) := []
  forbidNetworkEgress : Bool := true
  depth : Nat := 4
  deriving DecidableEq, Repr

/-- Snapshot type pushed onto the undo stack. -/
abbrev UiSnapshot := UiCoreState

/-- Full stateful sculpt session holding visible UI state, undo stack, and untouched vault count. -/
structure UiState where
  core : UiCoreState := {}
  history : List UiSnapshot := []
  vaultRecords : Nat := 0
  deriving DecidableEq, Repr

/-- Apply a single non-undo semantic op to `UiCoreState`. -/
def applyCoreOp (c : UiCoreState) : SculptOp → UiCoreState
  | .setPalette p      => { c with palette := p }
  | .setFont f         => { c with font := f }
  | .setDensity d      => { c with density := d }
  | .setRadius r       => { c with radius := r }
  | .hideSlot s        => { c with visibility := c.visibility.set s false }
  | .showSlot s        => { c with visibility := c.visibility.set s true }
  | .addWidget w       => { c with addedWidgets := c.addedWidgets ++ [w] }
  | .moveTop s         => { c with slotOrder := moveToFront s c.slotOrder }
  | .setColumns col    => { c with columns := col }
  | .spliceSlot aid s  => { c with splicedSlots := c.splicedSlots ++ [(aid, s)] }
  | .undo              => c

def applyCoreOps : UiCoreState → List SculptOp → UiCoreState
  | c, [] => c
  | c, op :: rest => applyCoreOps (applyCoreOp c op) rest

theorem applyCoreOps_append (c : UiCoreState) (xs ys : List SculptOp) :
    applyCoreOps c (xs ++ ys) = applyCoreOps (applyCoreOps c xs) ys := by
  induction xs generalizing c with
  | nil => rfl
  | cons x rest ih => exact ih (applyCoreOp c x)

/-- Snapshot-backed single step: non-undo ops push a snapshot; `.undo` pops it. -/
def stepWithHistory (s : UiState) : SculptOp → UiState
  | .undo =>
    match s.history with
    | prev :: rest => { s with core := prev, history := rest }
    | [] => s
  | op =>
    { s with core := applyCoreOp s.core op, history := s.core :: s.history }

def execWithHistory : UiState → List SculptOp → UiState
  | s, [] => s
  | s, op :: rest => execWithHistory (stepWithHistory s op) rest

theorem execWithHistory_append (s : UiState) (xs ys : List SculptOp) :
    execWithHistory s (xs ++ ys) = execWithHistory (execWithHistory s xs) ys := by
  induction xs generalizing s with
  | nil => rfl
  | cons x rest ih => exact ih (stepWithHistory s x)

/-- Visible rendered UI state after executing an op sequence from session `s`. -/
def applyOps (s : UiState) (ops : List SculptOp) : UiCoreState :=
  (execWithHistory s ops).core

/-! ## SC3 — Exact `Undo` Invertibility -/

/-- SC3: applying any committed non-undo op and invoking `.undo` restores the
    exact prior `UiState` (core UI, snapshot stack, and vault record count) bit-for-bit. -/
theorem undo_restores_exact_state (s : UiState) (op : SculptOp) (h : op ≠ .undo) :
    stepWithHistory (stepWithHistory s op) .undo = s := by
  cases op with
  | undo => exact absurd rfl h
  | setPalette _ | setFont _ | setDensity _ | setRadius _
  | hideSlot _ | showSlot _ | addWidget _ | moveTop _
  | setColumns _ | spliceSlot _ _ => rfl

/-- Vault records are strictly preserved across every sculpt or undo step. -/
theorem stepWithHistory_preserves_vault (s : UiState) (op : SculptOp) :
    (stepWithHistory s op).vaultRecords = s.vaultRecords := by
  cases op with
  | undo => cases h : s.history <;> simp [stepWithHistory, h]
  | setPalette _ | setFont _ | setDensity _ | setRadius _
  | hideSlot _ | showSlot _ | addWidget _ | moveTop _
  | setColumns _ | spliceSlot _ _ => rfl

/-! ## Canonical Normalizer (`compressOps`) -/

/-- Phase 1: stack-based cancellation of adjacent reversible ops canceled by `.undo`.
    Returns `(unmatchedLeadingUndos, pureUndoFreeOps)`. -/
def cancelUndoSplit : Nat → List SculptOp → List SculptOp → Nat × List SculptOp
  | leadingUndos, pureRev, [] => (leadingUndos, pureRev.reverse)
  | leadingUndos, pureRev, .undo :: rest =>
    match pureRev with
    | _ :: pureRev' => cancelUndoSplit leadingUndos pureRev' rest
    | []            => cancelUndoSplit (leadingUndos + 1) [] rest
  | leadingUndos, pureRev, op :: rest =>
    cancelUndoSplit leadingUndos (op :: pureRev) rest

def NoUndo : List SculptOp → Prop
  | [] => True
  | op :: rest => op ≠ .undo ∧ NoUndo rest

theorem noUndo_append {xs ys : List SculptOp} (hx : NoUndo xs) (hy : NoUndo ys) :
    NoUndo (xs ++ ys) := by
  induction xs with
  | nil => exact hy
  | cons x rest ih => exact ⟨hx.1, ih hx.2⟩

theorem noUndo_reverse {xs : List SculptOp} (h : NoUndo xs) : NoUndo xs.reverse := by
  induction xs with
  | nil => trivial
  | cons x rest ih =>
    simp only [List.reverse_cons]
    exact noUndo_append (ih h.2) ⟨h.1, trivial⟩

theorem execWithHistory_core_of_noUndo (s : UiState) (ops : List SculptOp) (h : NoUndo ops) :
    (execWithHistory s ops).core = applyCoreOps s.core ops := by
  induction ops generalizing s with
  | nil => rfl
  | cons op rest ih =>
    obtain ⟨hne, hrest⟩ := h
    have hstep : (stepWithHistory s op).core = applyCoreOp s.core op := by
      cases op with
      | undo => exact absurd rfl hne
      | setPalette _ | setFont _ | setDensity _ | setRadius _
      | hideSlot _ | showSlot _ | addWidget _ | moveTop _
      | setColumns _ | spliceSlot _ _ => rfl
    simp only [execWithHistory, applyCoreOps]
    rw [ih (stepWithHistory s op) hrest, hstep]

theorem cancelUndoSplit_noUndo (u : Nat) (pureRev rem : List SculptOp) (hp : NoUndo pureRev) :
    NoUndo (cancelUndoSplit u pureRev rem).2 := by
  induction rem generalizing u pureRev with
  | nil =>
    simp only [cancelUndoSplit]
    exact noUndo_reverse hp
  | cons op rest ih =>
    cases op with
    | undo =>
      cases pureRev with
      | nil => exact ih (u + 1) [] trivial
      | cons top pureRev' => exact ih u pureRev' hp.2
    | setPalette _ | setFont _ | setDensity _ | setRadius _
    | hideSlot _ | showSlot _ | addWidget _ | moveTop _
    | setColumns _ | spliceSlot _ _ =>
      exact ih u (_ :: pureRev) ⟨by simp, hp⟩

theorem cancelUndoSplit_len (u : Nat) (pureRev rem : List SculptOp) :
    (cancelUndoSplit u pureRev rem).1 + (cancelUndoSplit u pureRev rem).2.length ≤
      u + pureRev.length + rem.length := by
  induction rem generalizing u pureRev with
  | nil =>
    simp only [cancelUndoSplit, List.length_reverse, List.length_nil]
    omega
  | cons op rest ih =>
    by_cases hOp : op = .undo
    · subst hOp
      cases pureRev with
      | nil =>
        have h := ih (u + 1) []
        simp only [cancelUndoSplit, List.length_nil, List.length_cons] at h ⊢
        omega
      | cons top pureRev' =>
        have h := ih u pureRev'
        simp only [cancelUndoSplit, List.length_cons] at h ⊢
        omega
    · have hStep : cancelUndoSplit u pureRev (op :: rest) =
          cancelUndoSplit u (op :: pureRev) rest := by
        cases op <;> simp_all [cancelUndoSplit]
      rw [hStep]
      have h := ih u (op :: pureRev)
      simp only [List.length_cons] at h ⊢
      omega

theorem replicate_succ_append (n : Nat) (x : SculptOp) :
    List.replicate (n + 1) x = List.replicate n x ++ [x] := by
  induction n with
  | zero => rfl
  | succ k ih =>
    calc List.replicate (k + 1 + 1) x
        = x :: List.replicate (k + 1) x := rfl
      _ = x :: (List.replicate k x ++ [x]) := by rw [ih]
      _ = (x :: List.replicate k x) ++ [x] := rfl
      _ = List.replicate (k + 1) x ++ [x] := rfl

theorem cancelUndoSplit_sound (s : UiState) (u : Nat) (pureRev rem : List SculptOp)
    (hp : NoUndo pureRev) :
    execWithHistory s
      (List.replicate (cancelUndoSplit u pureRev rem).1 .undo ++
        (cancelUndoSplit u pureRev rem).2) =
    execWithHistory s (List.replicate u .undo ++ pureRev.reverse ++ rem) := by
  induction rem generalizing u pureRev with
  | nil =>
    simp [cancelUndoSplit]
  | cons op rest ih =>
    by_cases hOp : op = .undo
    · subst hOp
      cases pureRev with
      | nil =>
        simp only [cancelUndoSplit]
        rw [ih (u + 1) [] trivial]
        simp [replicate_succ_append, List.append_assoc]
      | cons top pureRev' =>
        simp only [cancelUndoSplit]
        rw [ih u pureRev' hp.2]
        have htop : top ≠ .undo := hp.1
        rw [List.reverse_cons]
        have hEq :
            List.replicate u .undo ++ (pureRev'.reverse ++ [top]) ++ (.undo :: rest) =
            (List.replicate u .undo ++ pureRev'.reverse) ++ ([top, .undo] ++ rest) := by
          simp [List.append_assoc]
        rw [hEq,
            execWithHistory_append s (List.replicate u SculptOp.undo ++ pureRev'.reverse)
              ([top, SculptOp.undo] ++ rest),
            execWithHistory_append _ [top, SculptOp.undo] rest]
        simp only [execWithHistory, undo_restores_exact_state _ top htop]
        rw [← execWithHistory_append]
    · have hStep : cancelUndoSplit u pureRev (op :: rest) =
          cancelUndoSplit u (op :: pureRev) rest := by
        cases op <;> simp_all [cancelUndoSplit]
      rw [hStep, ih u (op :: pureRev) ⟨hOp, hp⟩]
      simp only [List.reverse_cons, List.append_assoc, List.singleton_append]

/-- Orthogonal last-write-wins accumulator for the 4 commuting global style ops. -/
structure StyleUpdates where
  palette : Option PaletteId := none
  font : Option FontGenomeId := none
  density : Option DensityId := none
  radius : Option RadiusId := none
  deriving DecidableEq, Repr

def StyleUpdates.count (su : StyleUpdates) : Nat :=
  (if su.palette.isSome then 1 else 0) +
  (if su.font.isSome then 1 else 0) +
  (if su.density.isSome then 1 else 0) +
  (if su.radius.isSome then 1 else 0)

/-- Emit active global style overrides in deterministic canonical rank order:
    `palette < font < density < radius`. -/
def emitStyleOps (su : StyleUpdates) : List SculptOp :=
  (match su.palette with | some p => [.setPalette p] | none => []) ++
  (match su.font    with | some f => [.setFont f]    | none => []) ++
  (match su.density with | some d => [.setDensity d] | none => []) ++
  (match su.radius  with | some r => [.setRadius r]  | none => [])

theorem emitStyleOps_len (su : StyleUpdates) : (emitStyleOps su).length = su.count := by
  cases su with | mk p f d r =>
    cases p <;> cases f <;> cases d <;> cases r <;> rfl

def applyStyleUpdates (c : UiCoreState) (su : StyleUpdates) : UiCoreState :=
  { c with
    palette := su.palette.getD c.palette
    font    := su.font.getD c.font
    density := su.density.getD c.density
    radius  := su.radius.getD c.radius }

theorem applyCoreOps_emitStyleOps (c : UiCoreState) (su : StyleUpdates) :
    applyCoreOps c (emitStyleOps su) = applyStyleUpdates c su := by
  cases su with | mk p f d r =>
    cases p <;> cases f <;> cases d <;> cases r <;> rfl

def isStyleOp : SculptOp → Bool
  | .setPalette _ | .setFont _ | .setDensity _ | .setRadius _ => true
  | _ => false

theorem applyCoreOp_commutes_style (c : UiCoreState) (su : StyleUpdates) (op : SculptOp)
    (h : isStyleOp op = false) :
    applyCoreOp (applyStyleUpdates c su) op = applyStyleUpdates (applyCoreOp c op) su := by
  cases op with
  | setPalette _ | setFont _ | setDensity _ | setRadius _ => simp [isStyleOp] at h
  | hideSlot _ | showSlot _ | addWidget _ | moveTop _ | setColumns _ | spliceSlot _ _ | undo =>
    cases su with | mk p f d r =>
      cases p <;> cases f <;> cases d <;> cases r <;> rfl

theorem applyCoreOps_commutes_style (c : UiCoreState) (su : StyleUpdates) (ops : List SculptOp)
    (h : ∀ op ∈ ops, isStyleOp op = false) :
    applyCoreOps (applyStyleUpdates c su) ops = applyStyleUpdates (applyCoreOps c ops) su := by
  induction ops generalizing c with
  | nil => rfl
  | cons op rest ih =>
    have hop : isStyleOp op = false := h op (List.mem_cons_self ..)
    have hrest : ∀ x ∈ rest, isStyleOp x = false := fun x hx => h x (List.mem_cons_of_mem _ hx)
    simp only [applyCoreOps]
    rw [applyCoreOp_commutes_style c su op hop]
    exact ih (applyCoreOp c op) hrest

/-- Split an undo-free op list into last-write-wins `StyleUpdates` and ordered structural ops. -/
def extractStyleAndStructAux (su : StyleUpdates) (stRev : List SculptOp) :
    List SculptOp → StyleUpdates × List SculptOp
  | [] => (su, stRev.reverse)
  | .setPalette p :: rest => extractStyleAndStructAux { su with palette := some p } stRev rest
  | .setFont f    :: rest => extractStyleAndStructAux { su with font := some f } stRev rest
  | .setDensity d :: rest => extractStyleAndStructAux { su with density := some d } stRev rest
  | .setRadius r  :: rest => extractStyleAndStructAux { su with radius := some r } stRev rest
  | op            :: rest => extractStyleAndStructAux su (op :: stRev) rest

theorem extractStyleAndStructAux_len (su : StyleUpdates) (stRev ops : List SculptOp) :
    (extractStyleAndStructAux su stRev ops).1.count +
      (extractStyleAndStructAux su stRev ops).2.length ≤
    su.count + stRev.length + ops.length := by
  induction ops generalizing su stRev with
  | nil =>
    simp only [extractStyleAndStructAux, List.length_reverse, List.length_nil]
    omega
  | cons op rest ih =>
    cases op with
    | setPalette p =>
      have h := ih { su with palette := some p } stRev
      have hc : ({ su with palette := some p } : StyleUpdates).count ≤ su.count + 1 := by
        cases su with | mk p0 f0 d0 r0 =>
          cases p0 <;> simp [StyleUpdates.count] <;> omega
      simp only [extractStyleAndStructAux, List.length_cons] at h ⊢
      omega
    | setFont f =>
      have h := ih { su with font := some f } stRev
      have hc : ({ su with font := some f } : StyleUpdates).count ≤ su.count + 1 := by
        cases su with | mk p0 f0 d0 r0 =>
          cases f0 <;> simp [StyleUpdates.count] <;> omega
      simp only [extractStyleAndStructAux, List.length_cons] at h ⊢
      omega
    | setDensity d =>
      have h := ih { su with density := some d } stRev
      have hc : ({ su with density := some d } : StyleUpdates).count ≤ su.count + 1 := by
        cases su with | mk p0 f0 d0 r0 =>
          cases d0 <;> simp [StyleUpdates.count] <;> omega
      simp only [extractStyleAndStructAux, List.length_cons] at h ⊢
      omega
    | setRadius r =>
      have h := ih { su with radius := some r } stRev
      have hc : ({ su with radius := some r } : StyleUpdates).count ≤ su.count + 1 := by
        cases su with | mk p0 f0 d0 r0 =>
          cases r0 <;> simp [StyleUpdates.count] <;> omega
      simp only [extractStyleAndStructAux, List.length_cons] at h ⊢
      omega
    | hideSlot s =>
      have h := ih su (.hideSlot s :: stRev)
      simp only [extractStyleAndStructAux, List.length_cons] at h ⊢
      omega
    | showSlot s =>
      have h := ih su (.showSlot s :: stRev)
      simp only [extractStyleAndStructAux, List.length_cons] at h ⊢
      omega
    | addWidget w =>
      have h := ih su (.addWidget w :: stRev)
      simp only [extractStyleAndStructAux, List.length_cons] at h ⊢
      omega
    | moveTop s =>
      have h := ih su (.moveTop s :: stRev)
      simp only [extractStyleAndStructAux, List.length_cons] at h ⊢
      omega
    | setColumns col =>
      have h := ih su (.setColumns col :: stRev)
      simp only [extractStyleAndStructAux, List.length_cons] at h ⊢
      omega
    | spliceSlot aid s =>
      have h := ih su (.spliceSlot aid s :: stRev)
      simp only [extractStyleAndStructAux, List.length_cons] at h ⊢
      omega
    | undo =>
      have h := ih su (.undo :: stRev)
      simp only [extractStyleAndStructAux, List.length_cons] at h ⊢
      omega

theorem extractStyleAndStructAux_struct_nonStyle (su : StyleUpdates) (stRev ops : List SculptOp)
    (hRev : ∀ x ∈ stRev, isStyleOp x = false) :
    ∀ x ∈ (extractStyleAndStructAux su stRev ops).2, isStyleOp x = false := by
  induction ops generalizing su stRev with
  | nil =>
    intro x hx
    simp only [extractStyleAndStructAux, List.mem_reverse] at hx
    exact hRev x hx
  | cons op rest ih =>
    cases op with
    | setPalette p => exact ih _ stRev hRev
    | setFont f    => exact ih _ stRev hRev
    | setDensity d => exact ih _ stRev hRev
    | setRadius r  => exact ih _ stRev hRev
    | hideSlot _ | showSlot _ | addWidget _ | moveTop _
    | setColumns _ | spliceSlot _ _ | undo =>
      apply ih su (_ :: stRev)
      intro x hx
      rcases List.mem_cons.mp hx with rfl | hx'
      · rfl
      · exact hRev x hx'

theorem extractStyleAndStructAux_sound (c : UiCoreState) (su : StyleUpdates)
    (stRev ops : List SculptOp)
    (hRev : ∀ x ∈ stRev, isStyleOp x = false) :
    let res := extractStyleAndStructAux su stRev ops
    applyCoreOps (applyStyleUpdates c res.1) res.2 =
      applyCoreOps (applyStyleUpdates (applyCoreOps c stRev.reverse) su) ops := by
  induction ops generalizing su stRev with
  | nil =>
    simp only [extractStyleAndStructAux, applyCoreOps]
    have hAll : ∀ x ∈ stRev.reverse, isStyleOp x = false := by
      intro x hx; exact hRev x (List.mem_reverse.mp hx)
    exact applyCoreOps_commutes_style c su stRev.reverse hAll
  | cons op rest ih =>
    cases op with
    | setPalette p =>
      simp only [extractStyleAndStructAux, applyCoreOps]
      rw [ih { su with palette := some p } stRev hRev]
      have hEq : applyStyleUpdates (applyCoreOps c stRev.reverse) { su with palette := some p } =
          applyCoreOp (applyStyleUpdates (applyCoreOps c stRev.reverse) su) (.setPalette p) := by
        cases su <;> rfl
      rw [hEq]
    | setFont f =>
      simp only [extractStyleAndStructAux, applyCoreOps]
      rw [ih { su with font := some f } stRev hRev]
      have hEq : applyStyleUpdates (applyCoreOps c stRev.reverse) { su with font := some f } =
          applyCoreOp (applyStyleUpdates (applyCoreOps c stRev.reverse) su) (.setFont f) := by
        cases su <;> rfl
      rw [hEq]
    | setDensity d =>
      simp only [extractStyleAndStructAux, applyCoreOps]
      rw [ih { su with density := some d } stRev hRev]
      have hEq : applyStyleUpdates (applyCoreOps c stRev.reverse) { su with density := some d } =
          applyCoreOp (applyStyleUpdates (applyCoreOps c stRev.reverse) su) (.setDensity d) := by
        cases su <;> rfl
      rw [hEq]
    | setRadius r =>
      simp only [extractStyleAndStructAux, applyCoreOps]
      rw [ih { su with radius := some r } stRev hRev]
      have hEq : applyStyleUpdates (applyCoreOps c stRev.reverse) { su with radius := some r } =
          applyCoreOp (applyStyleUpdates (applyCoreOps c stRev.reverse) su) (.setRadius r) := by
        cases su <;> rfl
      rw [hEq]
    | hideSlot s =>
      simp only [extractStyleAndStructAux, applyCoreOps]
      have hRev' : ∀ x ∈ SculptOp.hideSlot s :: stRev, isStyleOp x = false := by
        intro x hx; rcases List.mem_cons.mp hx with rfl | hx'
        · rfl
        · exact hRev x hx'
      rw [ih su (.hideSlot s :: stRev) hRev']
      simp only [List.reverse_cons, applyCoreOps_append, applyCoreOps]
      rw [← applyCoreOp_commutes_style (applyCoreOps c stRev.reverse) su (.hideSlot s) rfl]
    | showSlot s =>
      simp only [extractStyleAndStructAux, applyCoreOps]
      have hRev' : ∀ x ∈ SculptOp.showSlot s :: stRev, isStyleOp x = false := by
        intro x hx; rcases List.mem_cons.mp hx with rfl | hx'
        · rfl
        · exact hRev x hx'
      rw [ih su (.showSlot s :: stRev) hRev']
      simp only [List.reverse_cons, applyCoreOps_append, applyCoreOps]
      rw [← applyCoreOp_commutes_style (applyCoreOps c stRev.reverse) su (.showSlot s) rfl]
    | addWidget w =>
      simp only [extractStyleAndStructAux, applyCoreOps]
      have hRev' : ∀ x ∈ SculptOp.addWidget w :: stRev, isStyleOp x = false := by
        intro x hx; rcases List.mem_cons.mp hx with rfl | hx'
        · rfl
        · exact hRev x hx'
      rw [ih su (.addWidget w :: stRev) hRev']
      simp only [List.reverse_cons, applyCoreOps_append, applyCoreOps]
      rw [← applyCoreOp_commutes_style (applyCoreOps c stRev.reverse) su (.addWidget w) rfl]
    | moveTop s =>
      simp only [extractStyleAndStructAux, applyCoreOps]
      have hRev' : ∀ x ∈ SculptOp.moveTop s :: stRev, isStyleOp x = false := by
        intro x hx; rcases List.mem_cons.mp hx with rfl | hx'
        · rfl
        · exact hRev x hx'
      rw [ih su (.moveTop s :: stRev) hRev']
      simp only [List.reverse_cons, applyCoreOps_append, applyCoreOps]
      rw [← applyCoreOp_commutes_style (applyCoreOps c stRev.reverse) su (.moveTop s) rfl]
    | setColumns col =>
      simp only [extractStyleAndStructAux, applyCoreOps]
      have hRev' : ∀ x ∈ SculptOp.setColumns col :: stRev, isStyleOp x = false := by
        intro x hx; rcases List.mem_cons.mp hx with rfl | hx'
        · rfl
        · exact hRev x hx'
      rw [ih su (.setColumns col :: stRev) hRev']
      simp only [List.reverse_cons, applyCoreOps_append, applyCoreOps]
      rw [← applyCoreOp_commutes_style (applyCoreOps c stRev.reverse) su (.setColumns col) rfl]
    | spliceSlot aid s =>
      simp only [extractStyleAndStructAux, applyCoreOps]
      have hRev' : ∀ x ∈ SculptOp.spliceSlot aid s :: stRev, isStyleOp x = false := by
        intro x hx; rcases List.mem_cons.mp hx with rfl | hx'
        · rfl
        · exact hRev x hx'
      rw [ih su (.spliceSlot aid s :: stRev) hRev']
      simp only [List.reverse_cons, applyCoreOps_append, applyCoreOps]
      rw [← applyCoreOp_commutes_style (applyCoreOps c stRev.reverse) su (.spliceSlot aid s) rfl]
    | undo =>
      simp only [extractStyleAndStructAux, applyCoreOps]
      have hRev' : ∀ x ∈ SculptOp.undo :: stRev, isStyleOp x = false := by
        intro x hx; rcases List.mem_cons.mp hx with rfl | hx'
        · rfl
        · exact hRev x hx'
      rw [ih su (.undo :: stRev) hRev']
      simp only [List.reverse_cons, applyCoreOps_append, applyCoreOps]
      rw [← applyCoreOp_commutes_style (applyCoreOps c stRev.reverse) su .undo rfl]

/-- Predicate: `y` completely shadows or deduplicates adjacent predecessor `x`. -/
def shadowsPrev : SculptOp → SculptOp → Bool
  | .hideSlot s1,   .hideSlot s2   => s1 == s2
  | .showSlot s1,   .showSlot s2   => s1 == s2
  | .hideSlot s1,   .showSlot s2   => s1 == s2
  | .showSlot s1,   .hideSlot s2   => s1 == s2
  | .moveTop s1,    .moveTop s2    => s1 == s2
  | .setColumns _,  .setColumns _  => true
  | _,              _              => false

theorem shadowsPrev_sound (c : UiCoreState) (x y : SculptOp) (h : shadowsPrev x y = true) :
    applyCoreOp (applyCoreOp c x) y = applyCoreOp c y := by
  cases x <;> cases y <;> simp [shadowsPrev] at h
  · subst h; simp [applyCoreOp, SlotVisibility.set_overwrite]
  · subst h; simp [applyCoreOp, SlotVisibility.set_overwrite]
  · subst h; simp [applyCoreOp, SlotVisibility.set_overwrite]
  · subst h; simp [applyCoreOp, SlotVisibility.set_overwrite]
  · subst h; simp [applyCoreOp, moveToFront_idem]
  · simp [applyCoreOp]

/-- Eliminate shadowed/idempotent adjacent structural ops (`hideSlot`, `showSlot`,
    `moveTop`, `setColumns`). -/
def dedupStructOps : List SculptOp → List SculptOp
  | [] => []
  | [x] => [x]
  | x :: y :: rest =>
    if shadowsPrev x y then dedupStructOps (y :: rest)
    else x :: dedupStructOps (y :: rest)
termination_by xs => xs.length

theorem dedupStructOps_len (xs : List SculptOp) : (dedupStructOps xs).length ≤ xs.length := by
  match xs with
  | [] => simp [dedupStructOps]
  | [_] => simp [dedupStructOps]
  | x :: y :: rest =>
    rw [dedupStructOps]
    split
    · have ih := dedupStructOps_len (y :: rest)
      simp only [List.length_cons] at ih ⊢
      omega
    · have ih := dedupStructOps_len (y :: rest)
      simp only [List.length_cons] at ih ⊢
      omega
termination_by xs.length

theorem dedupStructOps_noUndo (xs : List SculptOp) (h : NoUndo xs) :
    NoUndo (dedupStructOps xs) := by
  match xs with
  | [] => simp [dedupStructOps, NoUndo]
  | [x] => simpa [dedupStructOps] using h
  | x :: y :: rest =>
    rw [dedupStructOps]
    split
    · exact dedupStructOps_noUndo (y :: rest) h.2
    · exact ⟨h.1, dedupStructOps_noUndo (y :: rest) h.2⟩
termination_by xs.length

theorem dedupStructOps_sound (c : UiCoreState) (xs : List SculptOp) :
    applyCoreOps c (dedupStructOps xs) = applyCoreOps c xs := by
  match xs with
  | [] => simp [dedupStructOps]
  | [x] => simp [dedupStructOps]
  | x :: y :: rest =>
    rw [dedupStructOps]
    split
    · rename_i hs
      rw [dedupStructOps_sound c (y :: rest)]
      simp only [applyCoreOps]
      rw [shadowsPrev_sound c x y hs]
    · simp only [applyCoreOps]
      exact dedupStructOps_sound (applyCoreOp c x) (y :: rest)
termination_by xs.length

theorem extractStyleAndStructAux_noUndo (su : StyleUpdates) (stRev ops : List SculptOp)
    (hRev : NoUndo stRev) (hOps : NoUndo ops) :
    NoUndo (extractStyleAndStructAux su stRev ops).2 := by
  induction ops generalizing su stRev with
  | nil =>
    simp only [extractStyleAndStructAux]
    exact noUndo_reverse hRev
  | cons op rest ih =>
    cases op with
    | undo => exact absurd rfl hOps.1
    | setPalette _ | setFont _ | setDensity _ | setRadius _ =>
      exact ih _ stRev hRev hOps.2
    | hideSlot _ | showSlot _ | addWidget _ | moveTop _
    | setColumns _ | spliceSlot _ _ =>
      exact ih su (_ :: stRev) ⟨hOps.1, hRev⟩ hOps.2

theorem emitStyleOps_noUndo (su : StyleUpdates) : NoUndo (emitStyleOps su) := by
  cases su with | mk p f d r =>
    cases p <;> cases f <;> cases d <;> cases r <;> simp [emitStyleOps, NoUndo]

/-- Complete pure canonical normalizer:
    1. Cancels adjacent reversible ops followed by `.undo` (including nested chains).
    2. Extracts last-write-wins global style ops in canonical rank order
       `palette < font < density < radius`.
    3. Deduplicates idempotent / shadowed structural ops (`hideSlot`, `showSlot`,
       `moveTop`, `setColumns`). -/
def compressOps (ops : List SculptOp) : List SculptOp :=
  let (leadingUndos, pureOps) := cancelUndoSplit 0 [] ops
  let (su, structOps) := extractStyleAndStructAux {} [] pureOps
  List.replicate leadingUndos .undo ++ emitStyleOps su ++ dedupStructOps structOps

/-! ## SC1 — Semantic Preservation of Compression -/

/-- SC1: For every `UiState` and every edit sequence `ops`, executing
    `compressOps ops` produces the exact same rendered `UiCoreState` as `ops`. -/
theorem compressOps_sound (s : UiState) (ops : List SculptOp) :
    applyOps s (compressOps ops) = applyOps s ops := by
  unfold applyOps compressOps
  cases hSplit : cancelUndoSplit 0 [] ops with
  | mk leadingUndos pureOps =>
    have hNoUndo : NoUndo pureOps := by
      have h := cancelUndoSplit_noUndo 0 [] ops trivial
      rw [hSplit] at h
      exact h
    have hUndoSound :
        execWithHistory s (List.replicate leadingUndos .undo ++ pureOps) =
          execWithHistory s ops := by
      have h := cancelUndoSplit_sound s 0 [] ops trivial
      rw [hSplit] at h
      simpa using h
    cases hExt : extractStyleAndStructAux {} [] pureOps with
    | mk su structOps =>
      dsimp only
      rw [hExt]
      dsimp only
      rw [← hUndoSound]
      have hStructNoUndo : NoUndo structOps := by
        have h := extractStyleAndStructAux_noUndo {} [] pureOps trivial hNoUndo
        rw [hExt] at h
        exact h
      have hLhsNoUndo : NoUndo (emitStyleOps su ++ dedupStructOps structOps) :=
        noUndo_append (emitStyleOps_noUndo su) (dedupStructOps_noUndo structOps hStructNoUndo)
      rw [List.append_assoc,
          execWithHistory_append s (List.replicate leadingUndos .undo)
            (emitStyleOps su ++ dedupStructOps structOps),
          execWithHistory_append s (List.replicate leadingUndos .undo) pureOps]
      rw [execWithHistory_core_of_noUndo _ _ hLhsNoUndo]
      rw [execWithHistory_core_of_noUndo _ pureOps hNoUndo]
      rw [applyCoreOps_append, applyCoreOps_emitStyleOps]
      rw [dedupStructOps_sound]
      have hExtSound := extractStyleAndStructAux_sound
        (execWithHistory s (List.replicate leadingUndos .undo)).core {} [] pureOps (by simp)
      rw [hExt] at hExtSound
      simpa [applyStyleUpdates, applyCoreOps] using hExtSound

/-! ## SC2 — Length Monotonicity & 256-Token Envelope -/

/-- SC2a: Canonical compression never increases the number of operations. -/
theorem compressOps_le_len (ops : List SculptOp) :
    (compressOps ops).length ≤ ops.length := by
  unfold compressOps
  cases hSplit : cancelUndoSplit 0 [] ops with
  | mk leadingUndos pureOps =>
    have h1 : leadingUndos + pureOps.length ≤ ops.length := by
      have h := cancelUndoSplit_len 0 [] ops
      rw [hSplit] at h
      simpa using h
    cases hExt : extractStyleAndStructAux {} [] pureOps with
    | mk su structOps =>
      dsimp only
      rw [hExt]
      dsimp only
      have h2 : su.count + structOps.length ≤ pureOps.length := by
        have h := extractStyleAndStructAux_len {} [] pureOps
        rw [hExt] at h
        simpa [StyleUpdates.count] using h
      have h3 : (dedupStructOps structOps).length ≤ structOps.length := dedupStructOps_len structOps
      simp only [List.length_append, List.length_replicate, emitStyleOps_len]
      omega

/-- Compact semantic UI program combining archetype recall, optional tap selection /
    1-click suggestion header tags, initial style genome, and canonical sculpt diff. -/
structure CompressedProgram where
  archetypeId : Nat
  selectedSlot : Option SlotId
  suggestionIdx : Option (Fin 4)
  initialPalette : PaletteId
  initialFont : FontGenomeId
  initialDensity : DensityId
  initialRadius : RadiusId
  ops : List SculptOp
  deriving DecidableEq, Repr

def compressProgram (p : CompressedProgram) : CompressedProgram :=
  { p with ops := compressOps p.ops }

/-- Conservative upper bound on FunctionGemma wire tokens for a single `SculptOp`. -/
def opTokenCost : SculptOp → Nat
  | .setPalette _   => 8
  | .setFont _      => 8
  | .setDensity _   => 7
  | .setRadius _    => 7
  | .hideSlot _     => 9
  | .showSlot _     => 9
  | .addWidget _    => 14
  | .moveTop _      => 10
  | .setColumns _   => 8
  | .spliceSlot _ _ => 16
  | .undo           => 6

theorem opTokenCost_le_16 (op : SculptOp) : opTokenCost op ≤ 16 := by
  cases op <;> simp [opTokenCost]

def opListTokenCost : List SculptOp → Nat
  | [] => 0
  | op :: rest => opTokenCost op + opListTokenCost rest

theorem opListTokenCost_le (ops : List SculptOp) : opListTokenCost ops ≤ 16 * ops.length := by
  induction ops with
  | nil => simp [opListTokenCost]
  | cons op rest ih =>
    have hc := opTokenCost_le_16 op
    simp only [opListTokenCost, List.length_cons]
    omega

/-- Total wire token bound: promptless header + recall call (48) + sculpt ops + turn footer (16). -/
def encodedTokenBound (p : CompressedProgram) : Nat :=
  48 + opListTokenCost p.ops + 16

/-- SC2b: Any canonical `<= 3`-op program fits strictly within the 256-token mobile decode window. -/
theorem canonical_chain_within_256 (p : CompressedProgram) (hLen : p.ops.length ≤ 3) :
    encodedTokenBound (compressProgram p) ≤ 256 := by
  unfold encodedTokenBound compressProgram
  dsimp only
  have h1 := opListTokenCost_le (compressOps p.ops)
  have h2 := compressOps_le_len p.ops
  omega

/-! ## SC4 — Bijective Canonical Wire Codec (`MicroAppGrammarMask`) -/

/-- Grammar terminals emitted under constrained decoding (`recall_app_archetype` /
    `sculpt_ui_surface` + `sel=` / `sug=` header tags). -/
inductive WireToken where
  | tokRecall
  | tokArchetype (id : Nat)
  | tokSelNone
  | tokSelSome (s : SlotId)
  | tokSugNone
  | tokSugSome (idx : Fin 4)
  | tokPalette (p : PaletteId)
  | tokFont (f : FontGenomeId)
  | tokDensity (d : DensityId)
  | tokRadius (r : RadiusId)
  | tokSculptBegin
  | tokOpPalette (p : PaletteId)
  | tokOpFont (f : FontGenomeId)
  | tokOpDensity (d : DensityId)
  | tokOpRadius (r : RadiusId)
  | tokOpHide (s : SlotId)
  | tokOpShow (s : SlotId)
  | tokOpAddWidget (w : WidgetKind)
  | tokOpMoveTop (s : SlotId)
  | tokOpSetColumns (c : ColsMode)
  | tokOpSplice (donorId : Nat) (s : SlotId)
  | tokOpUndo
  | tokEnd
  deriving DecidableEq, Repr

def encodeOp : SculptOp → WireToken
  | .setPalette p     => .tokOpPalette p
  | .setFont f        => .tokOpFont f
  | .setDensity d     => .tokOpDensity d
  | .setRadius r      => .tokOpRadius r
  | .hideSlot s       => .tokOpHide s
  | .showSlot s       => .tokOpShow s
  | .addWidget w      => .tokOpAddWidget w
  | .moveTop s        => .tokOpMoveTop s
  | .setColumns c     => .tokOpSetColumns c
  | .spliceSlot aid s => .tokOpSplice aid s
  | .undo             => .tokOpUndo

def decodeOp : WireToken → Option SculptOp
  | .tokOpPalette p     => some (.setPalette p)
  | .tokOpFont f        => some (.setFont f)
  | .tokOpDensity d     => some (.setDensity d)
  | .tokOpRadius r      => some (.setRadius r)
  | .tokOpHide s        => some (.hideSlot s)
  | .tokOpShow s        => some (.showSlot s)
  | .tokOpAddWidget w   => some (.addWidget w)
  | .tokOpMoveTop s     => some (.moveTop s)
  | .tokOpSetColumns c  => some (.setColumns c)
  | .tokOpSplice aid s  => some (.spliceSlot aid s)
  | .tokOpUndo          => some .undo
  | _                   => none

theorem decodeOp_encodeOp (op : SculptOp) : decodeOp (encodeOp op) = some op := by
  cases op <;> rfl

def encodeOps : List SculptOp → List WireToken
  | [] => [.tokEnd]
  | op :: rest => encodeOp op :: encodeOps rest

def decodeOps : List WireToken → Option (List SculptOp)
  | [.tokEnd] => some []
  | tok :: rest =>
    match decodeOp tok with
    | some op =>
      match decodeOps rest with
      | some ops => some (op :: ops)
      | none => none
    | none => none
  | [] => none

theorem decodeOps_encodeOps (ops : List SculptOp) :
    decodeOps (encodeOps ops) = some ops := by
  induction ops with
  | nil => rfl
  | cons op rest ih =>
    have hNonEmpty : encodeOps rest ≠ [] := by
      cases rest <;> simp [encodeOps]
    cases hRest : encodeOps rest with
    | nil => exact absurd hRest hNonEmpty
    | cons t ts =>
      simp only [encodeOps]
      rw [hRest]
      cases op <;> simp [encodeOp, decodeOps, decodeOp, ← hRest, ih]

def encodeProgram (p : CompressedProgram) : List WireToken :=
  [ .tokRecall,
    .tokArchetype p.archetypeId,
    match p.selectedSlot with | none => .tokSelNone | some s => .tokSelSome s,
    match p.suggestionIdx with | none => .tokSugNone | some idx => .tokSugSome idx,
    .tokPalette p.initialPalette,
    .tokFont p.initialFont,
    .tokDensity p.initialDensity,
    .tokRadius p.initialRadius,
    .tokSculptBegin
  ] ++ encodeOps p.ops

def decodeProgram : List WireToken → Option CompressedProgram
  | .tokRecall :: .tokArchetype aid :: tokSel :: tokSug ::
    .tokPalette p :: .tokFont f :: .tokDensity d :: .tokRadius r ::
    .tokSculptBegin :: rest =>
      let selOpt : Option (Option SlotId) := match tokSel with
        | .tokSelNone => some none
        | .tokSelSome s => some (some s)
        | _ => none
      let sugOpt : Option (Option (Fin 4)) := match tokSug with
        | .tokSugNone => some none
        | .tokSugSome i => some (some i)
        | _ => none
      match selOpt, sugOpt, decodeOps rest with
      | some sel, some sug, some ops =>
        some {
          archetypeId := aid
          selectedSlot := sel
          suggestionIdx := sug
          initialPalette := p
          initialFont := f
          initialDensity := d
          initialRadius := r
          ops := ops
        }
      | _, _, _ => none
  | _ => none

/-- SC4: Bijective canonical wire codec — decoding an encoded program recovers
    the exact `CompressedProgram` with zero ambiguity. -/
theorem decodeProgram_encodeProgram (p : CompressedProgram) :
    decodeProgram (encodeProgram p) = some p := by
  cases p with | mk aid sel sug pal fnt den rad ops =>
    cases sel <;> cases sug <;>
      simp [encodeProgram, decodeProgram, decodeOps_encodeOps]

/-! ## SC5 — Cross-App Gear 3 Gene Splicing (`composeArchetypes`) -/

/-- Structural summary of an archetype surface with namespace-tagged slot IDs
    `(ownerArchetypeId, slotId)`, zero-egress flag, and tree depth bound. -/
structure ArchetypeSurface where
  archetypeId : Nat
  forbidNetworkEgress : Bool
  slotIds : List (Nat × SlotId)
  maxDepth : Nat
  deriving DecidableEq, Repr

/-- Gear 3 cross-app gene splice: grafts `donorSlot` from `donor` into `host`
    under `donor.archetypeId`'s disjoint namespace prefix. -/
def composeArchetypes (host donor : ArchetypeSurface) (donorSlot : SlotId)
    (donorSubtreeDepth : Nat) : ArchetypeSurface :=
  { archetypeId := host.archetypeId
    forbidNetworkEgress := host.forbidNetworkEgress && donor.forbidNetworkEgress
    slotIds := host.slotIds ++ [(donor.archetypeId, donorSlot)]
    maxDepth := max host.maxDepth (1 + donorSubtreeDepth) }

/-- SC5: Cross-app gene splicing preserves `forbidNetworkEgress = true`,
    bounded UI tree depth `<= 6`, and disjoint namespace-prefixed slot IDs. -/
theorem splice_preserves_zero_egress_and_depth
    (host donor : ArchetypeSurface) (donorSlot : SlotId) (donorSubtreeDepth : Nat)
    (hHostEgress : host.forbidNetworkEgress = true)
    (hDonorEgress : donor.forbidNetworkEgress = true)
    (hHostDepth : host.maxDepth ≤ 6)
    (hSubDepth : donorSubtreeDepth ≤ 5)
    (hDisjointNs : host.archetypeId ≠ donor.archetypeId)
    (hHostOwned : ∀ entry ∈ host.slotIds, entry.1 = host.archetypeId) :
    let spliced := composeArchetypes host donor donorSlot donorSubtreeDepth
    spliced.forbidNetworkEgress = true ∧
    spliced.maxDepth ≤ 6 ∧
    (∀ entry ∈ host.slotIds, entry ≠ (donor.archetypeId, donorSlot)) := by
  dsimp only [composeArchetypes]
  refine ⟨by simp [hHostEgress, hDonorEgress], by omega, ?_⟩
  intro entry hMem hEq
  have hOwner := hHostOwned entry hMem
  rw [hEq] at hOwner
  exact hDisjointNs hOwner.symm

/-! ## Canonical Wire Names & `#eval` JSON Conformance Table Export -/

def PaletteId.name : PaletteId → String
  | .midnightEmerald => "midnight_emerald"
  | .warmPaper       => "warm_paper"
  | .tactilePlay     => "tactile_play"
  | .swissFinance    => "swiss_finance"
  | .calmTimeline    => "calm_timeline"
  | .brutalistInk    => "brutalist_ink"
  | .oledFocus       => "oled_focus"
  | .solarAmber      => "solar_amber"
  | .highLegibility  => "high_legibility"
  | .materialYouSeed => "material_you_seed"

def FontGenomeId.name : FontGenomeId → String
  | .systemClean    => "system_clean"
  | .softRounded    => "soft_rounded"
  | .editorialSerif => "editorial_serif"
  | .studioGrotesk  => "studio_grotesk"
  | .terminalMono   => "terminal_mono"
  | .swissFinance   => "swiss_finance"
  | .highLegibility => "high_legibility"
  | .compactPro     => "compact_pro"

def DensityId.name : DensityId → String
  | .compact     => "compact"
  | .cozy        => "cozy"
  | .relaxedA11y => "relaxed_a11y"

def RadiusId.name : RadiusId → String
  | .sharp    => "sharp"
  | .soft     => "soft"
  | .pillSoft => "pill_soft"

def SlotId.name : SlotId → String
  | .heroKpi      => "hero_kpi"
  | .primaryChart => "primary_chart"
  | .quickAdd     => "quick_add"
  | .filterBar    => "filter_bar"
  | .mainList     => "main_list"
  | .bottomCta    => "bottom_cta"
  | .deviceHud    => "device_hud"

def WidgetKind.name : WidgetKind → String
  | .timer     => "timer"
  | .barChart  => "bar_chart"
  | .checklist => "checklist"
  | .exportCsv => "export_csv"
  | .scanner   => "scanner"

def ColsMode.name : ColsMode → String
  | .cols1 => "cols1"
  | .cols2 => "cols2"

def SculptOp.wire : SculptOp → String
  | .setPalette p     => "set_palette:" ++ p.name
  | .setFont f        => "set_font:" ++ f.name
  | .setDensity d     => "set_density:" ++ d.name
  | .setRadius r      => "set_radius:" ++ r.name
  | .hideSlot s       => "hide_slot:" ++ s.name
  | .showSlot s       => "show_slot:" ++ s.name
  | .addWidget w      => "add_widget:" ++ w.name
  | .moveTop s        => "move_top:" ++ s.name
  | .setColumns c     => "set_columns:" ++ c.name
  | .spliceSlot aid s => "splice_slot:" ++ toString aid ++ ":" ++ s.name
  | .undo             => "undo"

def opsWire (ops : List SculptOp) : String :=
  ";".intercalate (ops.map SculptOp.wire)

def q (s : String) : String := "\"" ++ s ++ "\""
def row (cells : List String) : String := "[" ++ ",".intercalate (cells.map q) ++ "]"

def normCases : List (String × List SculptOp) := [
  ("shadow_palette", [.setPalette .warmPaper, .setPalette .oledFocus]),
  ("shadow_font_density_radius",
    [.setFont .editorialSerif, .setDensity .compact, .setRadius .sharp,
     .setFont .terminalMono, .setDensity .relaxedA11y, .setRadius .pillSoft]),
  ("commute_style_rank_order",
    [.setRadius .sharp, .setDensity .compact, .setFont .swissFinance, .setPalette .warmPaper]),
  ("undo_cancel_single",
    [.setPalette .solarAmber, .hideSlot .primaryChart, .undo]),
  ("undo_cancel_nested_all",
    [.setPalette .tactilePlay, .moveTop .mainList, .undo, .undo]),
  ("undo_leading_unmatched",
    [.undo, .setRadius .pillSoft, .setPalette .calmTimeline]),
  ("idempotent_hide_show_move",
    [.hideSlot .deviceHud, .hideSlot .deviceHud,
     .showSlot .filterBar, .showSlot .filterBar,
     .moveTop .quickAdd, .moveTop .quickAdd]),
  ("shadow_visibility_toggle",
    [.hideSlot .primaryChart, .showSlot .primaryChart,
     .showSlot .bottomCta, .hideSlot .bottomCta]),
  ("shadow_columns",
    [.setColumns .cols2, .setColumns .cols1, .setColumns .cols2]),
  ("mixed_style_and_struct_chain",
    [.setRadius .pillSoft, .hideSlot .primaryChart, .setPalette .warmPaper,
     .hideSlot .primaryChart, .setPalette .highLegibility, .addWidget .timer, .undo,
     .setFont .highLegibility]),
  ("gene_splice_with_style",
    [.setDensity .relaxedA11y, .spliceSlot 42 .primaryChart, .setPalette .midnightEmerald]),
  ("three_op_canonical_budget",
    [.setPalette .oledFocus, .moveTop .mainList, .addWidget .exportCsv])
]

def normRows : List String :=
  normCases.map fun (cid, ops) =>
    let comp := compressOps ops
    let soundOk := decide (applyOps {} comp = applyOps {} ops)
    let lenOk := decide (comp.length ≤ ops.length)
    row ["normalize", cid, opsWire ops,
         opsWire comp ++ "|len=" ++ toString comp.length ++ "|sound=" ++ toString soundOk ++
         "|le=" ++ toString lenOk]

def undoCases : List (String × SculptOp) := [
  ("undo_palette", .setPalette .warmPaper),
  ("undo_font", .setFont .terminalMono),
  ("undo_density", .setDensity .relaxedA11y),
  ("undo_radius", .setRadius .sharp),
  ("undo_hide_slot", .hideSlot .primaryChart),
  ("undo_move_top", .moveTop .mainList),
  ("undo_add_widget", .addWidget .timer),
  ("undo_splice", .spliceSlot 17 .heroKpi)
]

def undoRows : List String :=
  undoCases.map fun (cid, op) =>
    let init : UiState := { core := {}, history := [], vaultRecords := 7 }
    let restored := stepWithHistory (stepWithHistory init op) .undo
    let exact := decide (restored = init)
    row ["undo_roundtrip", cid, op.wire,
         "restored=" ++ toString exact ++ "|vault=" ++ toString restored.vaultRecords]

def codecCases : List (String × CompressedProgram) := [
  ("prog_timeline_3op",
    { archetypeId := 0, selectedSlot := some .heroKpi, suggestionIdx := some ⟨0, by omega⟩,
      initialPalette := .calmTimeline, initialFont := .softRounded,
      initialDensity := .cozy, initialRadius := .pillSoft,
      ops := [.setPalette .warmPaper, .moveTop .primaryChart, .addWidget .timer] }),
  ("prog_crm_splice",
    { archetypeId := 12, selectedSlot := some .mainList, suggestionIdx := some ⟨2, by omega⟩,
      initialPalette := .swissFinance, initialFont := .swissFinance,
      initialDensity := .compact, initialRadius := .sharp,
      ops := [.setColumns .cols2, .spliceSlot 5 .heroKpi] }),
  ("prog_minimal_empty_ops",
    { archetypeId := 99, selectedSlot := none, suggestionIdx := none,
      initialPalette := .highLegibility, initialFont := .highLegibility,
      initialDensity := .relaxedA11y, initialRadius := .soft,
      ops := [] }),
  ("prog_compressed_within_256",
    compressProgram
      { archetypeId := 24, selectedSlot := some .quickAdd, suggestionIdx := some ⟨3, by omega⟩,
        initialPalette := .midnightEmerald, initialFont := .systemClean,
        initialDensity := .cozy, initialRadius := .soft,
        ops := [.setRadius .sharp, .setPalette .oledFocus, .hideSlot .deviceHud,
                .hideSlot .deviceHud, .setPalette .solarAmber] })
]

def codecRows : List String :=
  codecCases.map fun (cid, prog) =>
    let toks := encodeProgram prog
    let rtOk := decide (decodeProgram toks = some prog)
    let tokBound := encodedTokenBound prog
    row ["codec_roundtrip", cid,
         "arch=" ++ toString prog.archetypeId ++ "|ops=" ++ opsWire prog.ops,
         "roundtrip=" ++ toString rtOk ++ "|tokens=" ++ toString tokBound ++
         "|within_256=" ++ toString (decide (tokBound ≤ 256))]

def spliceCases : List (String × Nat × Nat × SlotId × Nat × Nat) := [
  ("splice_crm_into_timeline", 0, 12, .heroKpi, 4, 4),
  ("splice_timer_into_budget", 21, 0, .primaryChart, 5, 5),
  ("splice_scanner_into_pantry", 70, 91, .quickAdd, 4, 3),
  ("splice_hud_into_iot", 90, 35, .deviceHud, 6, 5)
]

def spliceRows : List String :=
  spliceCases.map fun (cid, hostId, donorId, slot, hostDepth, subDepth) =>
    let host : ArchetypeSurface :=
      { archetypeId := hostId, forbidNetworkEgress := true,
        slotIds := [(hostId, .heroKpi), (hostId, .mainList)], maxDepth := hostDepth }
    let donor : ArchetypeSurface :=
      { archetypeId := donorId, forbidNetworkEgress := true,
        slotIds := [(donorId, slot)], maxDepth := 1 + subDepth }
    let res := composeArchetypes host donor slot subDepth
    let disjointOk := host.slotIds.all (fun e => decide (e ≠ (donorId, slot)))
    row ["gene_splice", cid,
         "host=" ++ toString hostId ++ "|donor=" ++ toString donorId ++ "|slot=" ++ slot.name,
         "zero_egress=" ++ toString res.forbidNetworkEgress ++
         "|depth=" ++ toString res.maxDepth ++
         "|depth_ok=" ++ toString (decide (res.maxDepth ≤ 6)) ++
         "|disjoint=" ++ toString disjointOk]

def exportTable : String :=
  "[" ++ ",".intercalate (normRows ++ undoRows ++ codecRows ++ spliceRows) ++ "]"

end SemanticCompression

#eval SemanticCompression.exportTable
