/-
  selfware mobile fixed-point UI layout geometry & WCAG 2.1 contrast bounds —
  formal model, core Lean 4 only (no Mathlib).
  Check with: `lean UiLayoutAndContrastBounds.lean` (scripts/check_formal.sh does,
  and compares the exported table with formal/ui_layout_contrast_table.json).

  Code modelled: `crates/selfware-mobile/src/layout_validator.rs`
  (`LayoutAuditTheme`, `ViewportPlatform`, `audit_rendered_viewport_geometry`,
  `contrast_ratio_hex`) and `crates/selfware-mobile/src/app_archetype_catalog.rs`
  (`CanonicalViewportProfile::ALL`, `PalettePreset`, `ColorTuneOp`,
  `LayoutDensity`, `solve_oklch_for_contrast`, headless 5-viewport projector).

  What is proved (0 escape hatches):
  * UL1 Pairwise non-overlap (`projectVStack_pairwise_disjoint`,
        `projectGrid_pairwise_disjoint`): distinct sibling rects projected by
        `projectVStack` or `projectResponsiveGrid` are pairwise `Disjoint`.
  * UL2 Safe-area containment & RTL involution (`projected_inside_safe_area`,
        `mirrorRtl_involution_preserves_invariants`): all projected nodes lie
        inside `[safeLead, width - safeTrail]` across all 5 canonical viewports
        (including `fontScale=2.0` and RTL), and `mirrorRtl` is an exact
        involution preserving `Disjoint`, `InsideSafeArea`, and touch floors.
  * UL3 Platform touch-target floors (`interactive_meets_min_touch_target`):
        every projected interactive control across all 3 densities and all 5
        viewports meets `>= 44pt` (iOS/Web) / `>= 48dp` (Android).
  * UL4 Closed-loop WCAG 2.1 contrast (`all_palettes_themes_tunes_pass_wcag`):
        for ALL 10 palettes × 4 themes × 10 relative color tunes (400 pairs),
        `solvePaletteContrast` satisfies exact fixed-point contrast `>= 450`
        (4.50:1 AA) and `>= 700` (7.00:1 AAA) whenever `hcA11y` or `contrastAaa`.
-/

namespace UiLayoutAndContrast

/-! ## Discrete Viewport Geometry & Platform Floors -/

/-- Exact integer logical-point/dp bounding rectangle (origin top-left). -/
structure Rect where
  x : Nat
  y : Nat
  w : Nat
  h : Nat
  deriving DecidableEq, Repr

/-- Target mobile/web UI platform (`ViewportPlatform` in Rust). -/
inductive Platform where
  | ios
  | android
  | web
  deriving DecidableEq, Repr

/-- Minimum interactive touch target edge in logical pt/dp/px (`44` iOS/Web, `48` Android). -/
def minTouchTarget : Platform → Nat
  | .ios     => 44
  | .android => 48
  | .web     => 44

/-- All 5 canonical headless oracle viewport profiles (`CanonicalViewportProfile::ALL`). -/
inductive ViewportProfile where
  | compactAndroid360
  | compactAndroidFont2x
  | flagshipIos393
  | foldableTablet1024
  | rtlIos393
  deriving DecidableEq, Repr

/-- Concrete discrete viewport metrics (fontScale stored as percentage: `100` = 1.0x, `200` = 2.0x). -/
structure ViewportSpec where
  platform : Platform
  width : Nat
  height : Nat
  safeTop : Nat
  safeBottom : Nat
  safeLead : Nat
  safeTrail : Nat
  fontScalePct : Nat
  rtl : Bool
  deriving DecidableEq, Repr

def ViewportProfile.spec : ViewportProfile → ViewportSpec
  | .compactAndroid360 =>
    { platform := .android, width := 360, height := 800,
      safeTop := 32, safeBottom := 24, safeLead := 0, safeTrail := 0,
      fontScalePct := 100, rtl := false }
  | .compactAndroidFont2x =>
    { platform := .android, width := 360, height := 800,
      safeTop := 32, safeBottom := 24, safeLead := 0, safeTrail := 0,
      fontScalePct := 200, rtl := false }
  | .flagshipIos393 =>
    { platform := .ios, width := 393, height := 852,
      safeTop := 59, safeBottom := 34, safeLead := 0, safeTrail := 0,
      fontScalePct := 100, rtl := false }
  | .foldableTablet1024 =>
    { platform := .android, width := 1024, height := 768,
      safeTop := 28, safeBottom := 20, safeLead := 16, safeTrail := 16,
      fontScalePct := 100, rtl := false }
  | .rtlIos393 =>
    { platform := .ios, width := 393, height := 852,
      safeTop := 59, safeBottom := 34, safeLead := 0, safeTrail := 0,
      fontScalePct := 100, rtl := true }

/-- Canonical layout spacing densities (`LayoutDensity` in Rust). -/
inductive DensityId where
  | compact
  | cozy
  | relaxedA11y
  deriving DecidableEq, Repr

def DensityId.stackSpacing : DensityId → Nat
  | .compact     => 8
  | .cozy        => 12
  | .relaxedA11y => 16

/-- Usable horizontal span inside safe-area insets. -/
def usableWidth (vp : ViewportSpec) : Nat :=
  vp.width - vp.safeLead - vp.safeTrail

/-- Two rectangles are non-overlapping (zero positive-area intersection). -/
def Disjoint (r1 r2 : Rect) : Prop :=
  r1.x + r1.w ≤ r2.x ∨ r2.x + r2.w ≤ r1.x ∨
  r1.y + r1.h ≤ r2.y ∨ r2.y + r2.h ≤ r1.y

/-- Horizontal safe-area containment inside `[safeLead, width - safeTrail]`. -/
def InsideSafeArea (vp : ViewportSpec) (r : Rect) : Prop :=
  vp.safeLead ≤ r.x ∧ r.x + r.w ≤ vp.width - vp.safeTrail

/-- Platform touch-target minimum width and height. -/
def MeetsTouchTarget (vp : ViewportSpec) (r : Rect) : Prop :=
  minTouchTarget vp.platform ≤ r.w ∧ minTouchTarget vp.platform ≤ r.h

def AllDisjointFrom (r : Rect) : List Rect → Prop
  | [] => True
  | r' :: rs => Disjoint r r' ∧ AllDisjointFrom r rs

def PairwiseDisjoint : List Rect → Prop
  | [] => True
  | r :: rs => AllDisjointFrom r rs ∧ PairwiseDisjoint rs

/-! ## Deterministic `projectVStack`, `projectResponsiveGrid`, and `mirrorRtl` -/

/-- Project a vertical stack of sibling children inside `vp`'s horizontal safe area,
    enforcing platform touch-target height floor on every node. -/
def projectVStack (vp : ViewportSpec) (startY spacing : Nat) : List Nat → List Rect
  | [] => []
  | h0 :: rest =>
    let effH := max (minTouchTarget vp.platform) h0
    let rect : Rect := { x := vp.safeLead, y := startY, w := usableWidth vp, h := effH }
    rect :: projectVStack vp (startY + effH + spacing) spacing rest

/-- Responsive maximum grid column ceiling (auto-clamps to 1 column on compact `fontScale=2.0`). -/
def maxGridCols (vp : ViewportSpec) : Nat :=
  if vp.width < 390 then
    if 200 ≤ vp.fontScalePct then 1 else 2
  else if vp.width < 600 then 2
  else if vp.width < 840 then 3
  else 4

def effectiveGridCols (vp : ViewportSpec) (requestedCols : Nat) : Nat :=
  max 1 (min requestedCols (maxGridCols vp))

theorem effectiveGridCols_pos (vp : ViewportSpec) (reqCols : Nat) :
    0 < effectiveGridCols vp reqCols := by
  unfold effectiveGridCols; omega

theorem maxGridCols_pos (vp : ViewportSpec) : 1 ≤ maxGridCols vp := by
  unfold maxGridCols
  split
  · split <;> omega
  · split
    · omega
    · split <;> omega

theorem effectiveGridCols_le_max (vp : ViewportSpec) (reqCols : Nat) :
    effectiveGridCols vp reqCols ≤ maxGridCols vp := by
  have h := maxGridCols_pos vp
  unfold effectiveGridCols
  omega

def gridCellWidth (vp : ViewportSpec) (spacing cols : Nat) : Nat :=
  (usableWidth vp - (cols - 1) * spacing) / cols

def gridRectAt (vp : ViewportSpec) (startY spacing cols rowH idx : Nat) : Rect :=
  let cellW := gridCellWidth vp spacing cols
  let cellH := max (minTouchTarget vp.platform) rowH
  let row := idx / cols
  let col := idx % cols
  { x := vp.safeLead + col * (cellW + spacing)
    y := startY + row * (cellH + spacing)
    w := cellW
    h := cellH }

def projectGridAux (vp : ViewportSpec) (startY spacing cols rowH : Nat) : Nat → Nat → List Rect
  | _, 0 => []
  | startIdx, count + 1 =>
    gridRectAt vp startY spacing cols rowH startIdx ::
      projectGridAux vp startY spacing cols rowH (startIdx + 1) count

/-- Project `count` responsive grid items inside `vp` with column ceiling and spacing. -/
def projectResponsiveGrid (vp : ViewportSpec) (startY spacing requestedCols rowH count : Nat) :
    List Rect :=
  projectGridAux vp startY spacing (effectiveGridCols vp requestedCols) rowH 0 count

/-- Mirror a rectangle horizontally across `vp`'s safe-area span `[safeLead, width - safeTrail]`. -/
def mirrorRtl (vp : ViewportSpec) (r : Rect) : Rect :=
  { r with x := vp.safeLead + (vp.width - vp.safeTrail) - (r.x + r.w) }

/-! ## UL1 — Pairwise Non-Overlap of `projectVStack` and `projectResponsiveGrid` -/

theorem projectVStack_y_ge (vp : ViewportSpec) (startY spacing : Nat) (hs : List Nat) :
    ∀ r ∈ projectVStack vp startY spacing hs, startY ≤ r.y := by
  induction hs generalizing startY with
  | nil => intro r hr; simp [projectVStack] at hr
  | cons h0 rest ih =>
    intro r hr
    simp only [projectVStack, List.mem_cons] at hr
    rcases hr with rfl | hr'
    · exact Nat.le_refl _
    · have hge := ih (startY + max (minTouchTarget vp.platform) h0 + spacing) r hr'
      omega

theorem allDisjointFrom_of_y_sep (r : Rect) (rs : List Rect)
    (h : ∀ r' ∈ rs, r.y + r.h ≤ r'.y) : AllDisjointFrom r rs := by
  induction rs with
  | nil => trivial
  | cons r' rest ih =>
    constructor
    · right; right; left
      exact h r' (List.mem_cons_self ..)
    · exact ih (fun x hx => h x (List.mem_cons_of_mem _ hx))

/-- UL1a: Every pair of distinct sibling rects projected by `projectVStack` is `Disjoint`. -/
theorem projectVStack_pairwise_disjoint (vp : ViewportSpec) (startY spacing : Nat)
    (hs : List Nat) :
    PairwiseDisjoint (projectVStack vp startY spacing hs) := by
  induction hs generalizing startY with
  | nil => trivial
  | cons h0 rest ih =>
    simp only [projectVStack, PairwiseDisjoint]
    constructor
    · apply allDisjointFrom_of_y_sep
      intro r' hr'
      have hge := projectVStack_y_ge vp
        (startY + max (minTouchTarget vp.platform) h0 + spacing) spacing rest r' hr'
      dsimp only
      omega
    · exact ih (startY + max (minTouchTarget vp.platform) h0 + spacing)

theorem gridRectAt_disjoint (vp : ViewportSpec) (startY spacing cols rowH i j : Nat)
    (hCols : 0 < cols) (hlt : i < j) :
    Disjoint (gridRectAt vp startY spacing cols rowH i)
             (gridRectAt vp startY spacing cols rowH j) := by
  have hi_eq : cols * (i / cols) + i % cols = i := Nat.div_add_mod i cols
  have hj_eq : cols * (j / cols) + j % cols = j := Nat.div_add_mod j cols
  have hi_mod : i % cols < cols := Nat.mod_lt i hCols
  have hj_mod : j % cols < cols := Nat.mod_lt j hCols
  have hRowLe : i / cols ≤ j / cols := by
    by_cases h : i / cols ≤ j / cols
    · exact h
    · have hgt : j / cols + 1 ≤ i / cols := by omega
      have hmul : cols * (j / cols + 1) ≤ cols * (i / cols) := Nat.mul_le_mul_left cols hgt
      rw [Nat.mul_add, Nat.mul_one] at hmul
      omega
  unfold Disjoint gridRectAt
  dsimp only
  by_cases hRowEq : i / cols = j / cols
  · -- Same row: columns satisfy `i % cols < j % cols`
    have hColLt : i % cols < j % cols := by rw [hRowEq] at hi_eq; omega
    have hColSucc : i % cols + 1 ≤ j % cols := by omega
    have hMul := Nat.mul_le_mul_right (gridCellWidth vp spacing cols + spacing) hColSucc
    rw [Nat.add_mul, Nat.one_mul] at hMul
    left; omega
  · -- Strictly earlier row: `i / cols + 1 ≤ j / cols`
    have hRowSucc : i / cols + 1 ≤ j / cols := by omega
    have hMul := Nat.mul_le_mul_right (max (minTouchTarget vp.platform) rowH + spacing) hRowSucc
    rw [Nat.add_mul, Nat.one_mul] at hMul
    right; right; left; omega

theorem projectGridAux_mem_idx (vp : ViewportSpec) (startY spacing cols rowH start count : Nat) :
    ∀ r ∈ projectGridAux vp startY spacing cols rowH start count,
      ∃ idx, start ≤ idx ∧ r = gridRectAt vp startY spacing cols rowH idx := by
  induction count generalizing start with
  | zero => intro r hr; simp [projectGridAux] at hr
  | succ k ih =>
    intro r hr
    simp only [projectGridAux, List.mem_cons] at hr
    rcases hr with rfl | hr'
    · exact ⟨start, Nat.le_refl _, rfl⟩
    · obtain ⟨idx, hle, rfl⟩ := ih (start + 1) r hr'
      exact ⟨idx, by omega, rfl⟩

theorem allDisjointFrom_of_pred (r : Rect) (rs : List Rect) (h : ∀ r' ∈ rs, Disjoint r r') :
    AllDisjointFrom r rs := by
  induction rs with
  | nil => trivial
  | cons r' rest ih =>
    exact ⟨h r' (List.mem_cons_self ..), ih (fun x hx => h x (List.mem_cons_of_mem _ hx))⟩

theorem projectGridAux_pairwise_disjoint (vp : ViewportSpec) (startY spacing cols rowH start count : Nat)
    (hCols : 0 < cols) :
    PairwiseDisjoint (projectGridAux vp startY spacing cols rowH start count) := by
  induction count generalizing start with
  | zero => trivial
  | succ k ih =>
    simp only [projectGridAux, PairwiseDisjoint]
    constructor
    · apply allDisjointFrom_of_pred
      intro r' hr'
      obtain ⟨idx, hge, rfl⟩ := projectGridAux_mem_idx vp startY spacing cols rowH (start + 1) k r' hr'
      exact gridRectAt_disjoint vp startY spacing cols rowH start idx hCols (by omega)
    · exact ih (start + 1)

/-- UL1b: Every pair of distinct sibling rects projected by `projectResponsiveGrid` is `Disjoint`. -/
theorem projectGrid_pairwise_disjoint (vp : ViewportSpec) (startY spacing reqCols rowH count : Nat) :
    PairwiseDisjoint (projectResponsiveGrid vp startY spacing reqCols rowH count) :=
  projectGridAux_pairwise_disjoint vp startY spacing (effectiveGridCols vp reqCols) rowH 0 count
    (effectiveGridCols_pos vp reqCols)

/-! ## UL2 & UL3 — Safe-Area Containment, RTL Involution & Touch-Target Floors -/

/-- UL2 (RTL): `mirrorRtl` is an exact involution on safe-area rects that preserves
    `InsideSafeArea`, `Disjoint`, and `MeetsTouchTarget`. -/
theorem mirrorRtl_involution_preserves_invariants (vp : ViewportSpec) (r r1 r2 : Rect)
    (hSafe : InsideSafeArea vp r)
    (hSafe1 : InsideSafeArea vp r1) (hSafe2 : InsideSafeArea vp r2)
    (hDisj : Disjoint r1 r2) (hTouch : MeetsTouchTarget vp r) :
    mirrorRtl vp (mirrorRtl vp r) = r ∧
    InsideSafeArea vp (mirrorRtl vp r) ∧
    Disjoint (mirrorRtl vp r1) (mirrorRtl vp r2) ∧
    MeetsTouchTarget vp (mirrorRtl vp r) := by
  unfold InsideSafeArea at hSafe hSafe1 hSafe2
  unfold mirrorRtl InsideSafeArea Disjoint MeetsTouchTarget at *
  refine ⟨?_, ?_, ?_, ?_⟩
  · cases r with | mk x y w h =>
      dsimp only at *
      congr 1; omega
  · dsimp only at *; omega
  · dsimp only at *
    rcases hDisj with h1 | h2 | h3 | h4
    · right; left; omega
    · left; omega
    · right; right; left; exact h3
    · right; right; right; exact h4
  · dsimp only at *; exact hTouch

theorem cellW_ge_of_max2 (uw sp minT reqCols : Nat)
    (h1 : minT ≤ uw) (h2 : sp ≤ uw) (h3 : minT ≤ (uw - sp) / 2) :
    let c := max 1 (min reqCols 2)
    (c - 1) * sp ≤ uw ∧ minT ≤ (uw - (c - 1) * sp) / c := by
  dsimp only
  have hc : max 1 (min reqCols 2) = 1 ∨ max 1 (min reqCols 2) = 2 := by omega
  rcases hc with h | h <;> rw [h]
  · simp; omega
  · simp; exact ⟨h2, h3⟩

theorem cellW_ge_of_max4 (uw sp minT reqCols : Nat)
    (h1 : minT ≤ uw)
    (h2s : sp ≤ uw) (h2 : minT ≤ (uw - sp) / 2)
    (h3s : 2 * sp ≤ uw) (h3 : minT ≤ (uw - 2 * sp) / 3)
    (h4s : 3 * sp ≤ uw) (h4 : minT ≤ (uw - 3 * sp) / 4) :
    let c := max 1 (min reqCols 4)
    (c - 1) * sp ≤ uw ∧ minT ≤ (uw - (c - 1) * sp) / c := by
  dsimp only
  have hc : max 1 (min reqCols 4) = 1 ∨ max 1 (min reqCols 4) = 2 ∨
            max 1 (min reqCols 4) = 3 ∨ max 1 (min reqCols 4) = 4 := by omega
  rcases hc with h | h | h | h <;> rw [h]
  · simp; omega
  · simp; exact ⟨h2s, h2⟩
  · exact ⟨h3s, h3⟩
  · exact ⟨h4s, h4⟩

/-- Canonical viewport sanity helper: safe-area insets fit strictly inside viewport width,
    and usable width exceeds the platform touch floor. -/
theorem profile_geometry_bounds (p : ViewportProfile) (d : DensityId) (reqCols : Nat) :
    let vp := p.spec
    let c := effectiveGridCols vp reqCols
    let sp := d.stackSpacing
    vp.safeLead + vp.safeTrail ≤ vp.width ∧
    (c - 1) * sp ≤ usableWidth vp ∧
    minTouchTarget vp.platform ≤ usableWidth vp ∧
    minTouchTarget vp.platform ≤ gridCellWidth vp sp c := by
  cases p <;> cases d <;>
    simp only [ViewportProfile.spec, DensityId.stackSpacing, usableWidth, minTouchTarget,
      gridCellWidth, effectiveGridCols, maxGridCols]
  · have ⟨a, b⟩ := cellW_ge_of_max2 360 8 48 reqCols (by omega) (by omega) (by omega)
    exact ⟨by omega, a, by omega, b⟩
  · have ⟨a, b⟩ := cellW_ge_of_max2 360 12 48 reqCols (by omega) (by omega) (by omega)
    exact ⟨by omega, a, by omega, b⟩
  · have ⟨a, b⟩ := cellW_ge_of_max2 360 16 48 reqCols (by omega) (by omega) (by omega)
    exact ⟨by omega, a, by omega, b⟩
  · have hc : max 1 (min reqCols 1) = 1 := by omega
    simp [hc]
  · have hc : max 1 (min reqCols 1) = 1 := by omega
    simp [hc]
  · have hc : max 1 (min reqCols 1) = 1 := by omega
    simp [hc]
  · have ⟨a, b⟩ := cellW_ge_of_max2 393 8 44 reqCols (by omega) (by omega) (by omega)
    exact ⟨by omega, a, by omega, b⟩
  · have ⟨a, b⟩ := cellW_ge_of_max2 393 12 44 reqCols (by omega) (by omega) (by omega)
    exact ⟨by omega, a, by omega, b⟩
  · have ⟨a, b⟩ := cellW_ge_of_max2 393 16 44 reqCols (by omega) (by omega) (by omega)
    exact ⟨by omega, a, by omega, b⟩
  · have ⟨a, b⟩ := cellW_ge_of_max4 992 8 48 reqCols
      (by omega) (by omega) (by omega) (by omega) (by omega) (by omega) (by omega)
    exact ⟨by omega, a, by omega, b⟩
  · have ⟨a, b⟩ := cellW_ge_of_max4 992 12 48 reqCols
      (by omega) (by omega) (by omega) (by omega) (by omega) (by omega) (by omega)
    exact ⟨by omega, a, by omega, b⟩
  · have ⟨a, b⟩ := cellW_ge_of_max4 992 16 48 reqCols
      (by omega) (by omega) (by omega) (by omega) (by omega) (by omega) (by omega)
    exact ⟨by omega, a, by omega, b⟩
  · have ⟨a, b⟩ := cellW_ge_of_max2 393 8 44 reqCols (by omega) (by omega) (by omega)
    exact ⟨by omega, a, by omega, b⟩
  · have ⟨a, b⟩ := cellW_ge_of_max2 393 12 44 reqCols (by omega) (by omega) (by omega)
    exact ⟨by omega, a, by omega, b⟩
  · have ⟨a, b⟩ := cellW_ge_of_max2 393 16 44 reqCols (by omega) (by omega) (by omega)
    exact ⟨by omega, a, by omega, b⟩

theorem projectVStack_safe_and_touch (vp : ViewportSpec) (startY spacing : Nat) (hs : List Nat)
    (hFit : vp.safeLead + vp.safeTrail ≤ vp.width)
    (hTouchW : minTouchTarget vp.platform ≤ usableWidth vp) :
    ∀ r ∈ projectVStack vp startY spacing hs, InsideSafeArea vp r ∧ MeetsTouchTarget vp r := by
  induction hs generalizing startY with
  | nil => intro r hr; simp [projectVStack] at hr
  | cons h0 rest ih =>
    intro r hr
    simp only [projectVStack, List.mem_cons] at hr
    rcases hr with rfl | hr'
    · refine ⟨⟨Nat.le_refl _, ?_⟩, ⟨hTouchW, ?_⟩⟩
      · dsimp only; unfold usableWidth; omega
      · dsimp only; omega
    · exact ih (startY + max (minTouchTarget vp.platform) h0 + spacing) r hr'

theorem gridRectAt_safe_and_touch (vp : ViewportSpec) (startY spacing cols rowH idx : Nat)
    (hCols : 0 < cols)
    (hFit : vp.safeLead + vp.safeTrail ≤ vp.width)
    (hSp : (cols - 1) * spacing ≤ usableWidth vp)
    (hTouchW : minTouchTarget vp.platform ≤ gridCellWidth vp spacing cols) :
    InsideSafeArea vp (gridRectAt vp startY spacing cols rowH idx) ∧
    MeetsTouchTarget vp (gridRectAt vp startY spacing cols rowH idx) := by
  unfold InsideSafeArea MeetsTouchTarget gridRectAt
  dsimp only
  have hMod : idx % cols < cols := Nat.mod_lt idx hCols
  have hColLe : idx % cols ≤ cols - 1 := by omega
  have hColSuccLe : idx % cols + 1 ≤ cols := by omega
  have hSpMul : (idx % cols) * spacing ≤ (cols - 1) * spacing := Nat.mul_le_mul_right spacing hColLe
  have hWMul : (idx % cols + 1) * gridCellWidth vp spacing cols ≤
      cols * gridCellWidth vp spacing cols := Nat.mul_le_mul_right _ hColSuccLe
  have hDiv : cols * gridCellWidth vp spacing cols ≤ usableWidth vp - (cols - 1) * spacing := by
    unfold gridCellWidth
    exact Nat.mul_div_le (usableWidth vp - (cols - 1) * spacing) cols
  have hExpand :
      (idx % cols) * (gridCellWidth vp spacing cols + spacing) + gridCellWidth vp spacing cols =
      (idx % cols + 1) * gridCellWidth vp spacing cols + (idx % cols) * spacing := by
    rw [Nat.mul_add, Nat.add_mul, Nat.one_mul]
    omega
  refine ⟨⟨by omega, ?_⟩, ⟨hTouchW, by omega⟩⟩
  unfold usableWidth at hSp hDiv
  omega

/-- UL2: Every rect projected by `projectVStack` or `projectResponsiveGrid` across all 5
    canonical viewports and all 3 densities lies strictly inside `[safeLead, width - safeTrail]`. -/
theorem projected_inside_safe_area (p : ViewportProfile) (d : DensityId)
    (startY reqCols rowH count : Nat) (hs : List Nat) :
    (∀ r ∈ projectVStack p.spec startY d.stackSpacing hs, InsideSafeArea p.spec r) ∧
    (∀ r ∈ projectResponsiveGrid p.spec startY d.stackSpacing reqCols rowH count,
      InsideSafeArea p.spec r) := by
  have ⟨hFit, hSp, hTouchV, hTouchG⟩ := profile_geometry_bounds p d reqCols
  constructor
  · intro r hr
    exact (projectVStack_safe_and_touch p.spec startY d.stackSpacing hs hFit hTouchV r hr).1
  · intro r hr
    unfold projectResponsiveGrid at hr
    obtain ⟨idx, _, rfl⟩ := projectGridAux_mem_idx p.spec startY d.stackSpacing
      (effectiveGridCols p.spec reqCols) rowH 0 count r hr
    exact (gridRectAt_safe_and_touch p.spec startY d.stackSpacing
      (effectiveGridCols p.spec reqCols) rowH idx
      (effectiveGridCols_pos p.spec reqCols) hFit hSp hTouchG).1

/-- UL3: Every projected interactive control across all densities and all 5 viewports
    satisfies `w >= minTouchTarget platform` and `h >= minTouchTarget platform`. -/
theorem interactive_meets_min_touch_target (p : ViewportProfile) (d : DensityId)
    (startY reqCols rowH count : Nat) (hs : List Nat) :
    (∀ r ∈ projectVStack p.spec startY d.stackSpacing hs, MeetsTouchTarget p.spec r) ∧
    (∀ r ∈ projectResponsiveGrid p.spec startY d.stackSpacing reqCols rowH count,
      MeetsTouchTarget p.spec r) := by
  have ⟨hFit, hSp, hTouchV, hTouchG⟩ := profile_geometry_bounds p d reqCols
  constructor
  · intro r hr
    exact (projectVStack_safe_and_touch p.spec startY d.stackSpacing hs hFit hTouchV r hr).2
  · intro r hr
    unfold projectResponsiveGrid at hr
    obtain ⟨idx, _, rfl⟩ := projectGridAux_mem_idx p.spec startY d.stackSpacing
      (effectiveGridCols p.spec reqCols) rowH 0 count r hr
    exact (gridRectAt_safe_and_touch p.spec startY d.stackSpacing
      (effectiveGridCols p.spec reqCols) rowH idx
      (effectiveGridCols_pos p.spec reqCols) hFit hSp hTouchG).2

/-! ## UL4 — Fixed-Point WCAG 2.1 Contrast Solver (10 Palettes × 4 Themes × 10 Tunes) -/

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

/-- All 4 canonical audit themes (`LayoutAuditTheme` in Rust). -/
inductive AuditTheme where
  | light
  | dark
  | nightRecovery
  | hcA11y
  deriving DecidableEq, Repr

/-- All 10 named relative color tune operations (`ColorTuneOp` in Rust). -/
inductive ColorTune where
  | warmer
  | cooler
  | darker
  | lighter
  | calmer
  | vivid
  | oledBlack
  | warmPaper
  | contrastAa
  | contrastAaa
  deriving DecidableEq, Repr

/-- Exact integer WCAG 2.1 contrast check over scaled luminances `0..=10000`
    (`floorScaled = 450` => 4.50:1 AA, `700` => 7.00:1 AAA):
    `100 * (max l1 l2 + 500) >= floorScaled * (min l1 l2 + 500)`. -/
def contrastOkScaled (l1 l2 floorScaled : Nat) : Bool :=
  decide (100 * (max l1 l2 + 500) ≥ floorScaled * (min l1 l2 + 500))

/-- Worst-case scaled surface luminance (`0..=10000`) for each `AuditTheme`
    matching `LayoutAuditTheme::palette` in `layout_validator.rs`. -/
def effectiveBgLum (theme : AuditTheme) (tune : ColorTune) : Nat :=
  match theme with
  | .light         => if tune = .warmPaper then 9350 else 9085
  | .dark          => if tune = .oledBlack then 0 else 110
  | .nightRecovery => if tune = .oledBlack then 0 else 91
  | .hcA11y        => 61

/-- Required contrast floor (`700` = 7.0:1 AAA for `hcA11y` or `contrastAaa`, else `450` = 4.5:1 AA). -/
def requiredContrastFloor (theme : AuditTheme) (tune : ColorTune) : Nat :=
  if theme = .hcA11y || tune = .contrastAaa then 700 else 450

/-- Quantized seed foreground luminance (`0..=10000`) for each palette preset. -/
def paletteSeedLum : PaletteId → Nat
  | .midnightEmerald => 3400
  | .warmPaper       => 1400
  | .tactilePlay     => 2800
  | .swissFinance    => 1600
  | .calmTimeline    => 3100
  | .brutalistInk    => 2500
  | .oledFocus       => 3800
  | .solarAmber      => 3600
  | .highLegibility  => 5800
  | .materialYouSeed => 3000

/-- Apply relative voice color-tune luminance delta (`0..=10000`). -/
def applyTuneDelta (seedLum : Nat) : ColorTune → Nat
  | .warmer      => min 10000 (seedLum + 150)
  | .cooler      => if seedLum ≥ 120 then seedLum - 120 else 0
  | .darker      => if seedLum ≥ 700 then seedLum - 700 else 0
  | .lighter     => min 10000 (seedLum + 700)
  | .calmer      => if seedLum ≥ 200 then seedLum - 200 else 0
  | .vivid       => min 10000 (seedLum + 350)
  | .oledBlack   => min 10000 (seedLum + 400)
  | .warmPaper   => if seedLum ≥ 500 then seedLum - 500 else 0
  | .contrastAa  => seedLum
  | .contrastAaa => seedLum

/-- Closed-loop fixed-point luminance clamp guaranteeing exact WCAG `floorScaled`
    contrast against `bgLum` while staying inside `[0, 10000]`. -/
def clampFgForContrast (bgLum seedFg floorScaled : Nat) : Nat :=
  if 5000 ≤ bgLum then
    -- Light surface: clamp foreground darker so `floorScaled * (fg + 500) <= 100 * (bgLum + 500)`
    let maxAllowed := (100 * (bgLum + 500)) / floorScaled - 500
    min seedFg maxAllowed
  else
    -- Dark surface: clamp foreground lighter so `100 * (fg + 500) >= floorScaled * (bgLum + 500)`
    let minRequired := (floorScaled * (bgLum + 500) + 99) / 100 - 500
    min 10000 (max seedFg minRequired)

/-- Complete quantized palette × theme × tune contrast solver returning `(bgLum, fgLum)`. -/
def solvePaletteContrast (p : PaletteId) (t : AuditTheme) (u : ColorTune) : Nat × Nat :=
  let bg := effectiveBgLum t u
  let floor := requiredContrastFloor t u
  let seedFg := applyTuneDelta (paletteSeedLum p) u
  let fg := clampFgForContrast bg seedFg floor
  (bg, fg)

theorem contrastOkScaled_mono_floor (l1 l2 f1 f2 : Nat)
    (hle : f1 ≤ f2) (hOk : contrastOkScaled l1 l2 f2 = true) :
    contrastOkScaled l1 l2 f1 = true := by
  simp only [contrastOkScaled, decide_eq_true_eq] at hOk ⊢
  have hmul : f1 * (min l1 l2 + 500) ≤ f2 * (min l1 l2 + 500) :=
    Nat.mul_le_mul_right (min l1 l2 + 500) hle
  exact Nat.le_trans hmul hOk

theorem clampFg_light_passes (bg seedFg floor : Nat)
    (hBgLo : 9085 ≤ bg) (hBgHi : bg ≤ 10000)
    (hFloor : floor = 450 ∨ floor = 700) :
    let fg := clampFgForContrast bg seedFg floor
    fg ≤ 10000 ∧ contrastOkScaled bg fg floor = true := by
  dsimp only [clampFgForContrast]
  have hGe5000 : 5000 ≤ bg := by omega
  simp only [hGe5000, ↓reduceIte, contrastOkScaled, decide_eq_true_eq]
  have hFloorPos : 0 < floor := by rcases hFloor with rfl | rfl <;> omega
  have hQMul : floor * (100 * (bg + 500) / floor) ≤ 100 * (bg + 500) :=
    Nat.mul_div_le (100 * (bg + 500)) floor
  have hQGe500 : 500 ≤ 100 * (bg + 500) / floor := by
    rw [Nat.le_div_iff_mul_le hFloorPos]
    rcases hFloor with rfl | rfl <;> omega
  have hQLe2500 : 100 * (bg + 500) / floor ≤ 2500 := by
    apply Nat.div_le_of_le_mul
    rcases hFloor with rfl | rfl <;> omega
  have hFgLeMax : min seedFg (100 * (bg + 500) / floor - 500) ≤ 100 * (bg + 500) / floor - 500 :=
    Nat.min_le_right _ _
  have hFgLeBg : min seedFg (100 * (bg + 500) / floor - 500) ≤ bg := by omega
  have hMaxEq : max bg (min seedFg (100 * (bg + 500) / floor - 500)) = bg := by omega
  have hMinEq : min bg (min seedFg (100 * (bg + 500) / floor - 500)) =
      min seedFg (100 * (bg + 500) / floor - 500) := by omega
  rw [hMaxEq, hMinEq]
  have hStep : min seedFg (100 * (bg + 500) / floor - 500) + 500 ≤ 100 * (bg + 500) / floor := by
    omega
  have hProd : floor * (min seedFg (100 * (bg + 500) / floor - 500) + 500) ≤
      floor * (100 * (bg + 500) / floor) := Nat.mul_le_mul_left floor hStep
  exact ⟨by omega, by omega⟩

theorem clampFg_dark_passes (bg seedFg floor : Nat)
    (hBgHi : bg ≤ 110)
    (hFloor : floor = 450 ∨ floor = 700) :
    let fg := clampFgForContrast bg seedFg floor
    fg ≤ 10000 ∧ contrastOkScaled bg fg floor = true := by
  dsimp only [clampFgForContrast]
  have hLt5000 : ¬ (5000 ≤ bg) := by omega
  simp only [hLt5000, ↓reduceIte, contrastOkScaled, decide_eq_true_eq]
  have hDivMod : 100 * ((floor * (bg + 500) + 99) / 100) +
      (floor * (bg + 500) + 99) % 100 = floor * (bg + 500) + 99 :=
    Nat.div_add_mod (floor * (bg + 500) + 99) 100
  have hModLt : (floor * (bg + 500) + 99) % 100 < 100 := Nat.mod_lt _ (by omega)
  have hMGe2250 : 2250 ≤ (floor * (bg + 500) + 99) / 100 := by
    rw [Nat.le_div_iff_mul_le (by omega)]
    rcases hFloor with rfl | rfl <;> omega
  have hMLe4300 : (floor * (bg + 500) + 99) / 100 ≤ 4300 := by
    apply Nat.div_le_of_le_mul
    rcases hFloor with rfl | rfl <;> omega
  have hMinReqLe : (floor * (bg + 500) + 99) / 100 - 500 ≤
      min 10000 (max seedFg ((floor * (bg + 500) + 99) / 100 - 500)) := by omega
  have hBgLeFg : bg ≤ min 10000 (max seedFg ((floor * (bg + 500) + 99) / 100 - 500)) := by omega
  have hMaxEq : max bg (min 10000 (max seedFg ((floor * (bg + 500) + 99) / 100 - 500))) =
      min 10000 (max seedFg ((floor * (bg + 500) + 99) / 100 - 500)) := by omega
  have hMinEq : min bg (min 10000 (max seedFg ((floor * (bg + 500) + 99) / 100 - 500))) = bg := by
    omega
  rw [hMaxEq, hMinEq]
  exact ⟨by omega, by omega⟩

/-- UL4: Universally across ALL 10 palettes × 4 themes × 10 relative color tunes,
    `solvePaletteContrast` emits valid scaled luminances (`<= 10000`) satisfying
    WCAG AA (`>= 450`) always and WCAG AAA (`>= 700`) whenever `hcA11y` or `contrastAaa`. -/
theorem all_palettes_themes_tunes_pass_wcag (p : PaletteId) (t : AuditTheme) (u : ColorTune) :
    let res := solvePaletteContrast p t u
    res.1 ≤ 10000 ∧
    res.2 ≤ 10000 ∧
    contrastOkScaled res.1 res.2 450 = true ∧
    ((t = .hcA11y ∨ u = .contrastAaa) → contrastOkScaled res.1 res.2 700 = true) := by
  dsimp only [solvePaletteContrast]
  have hFloorChoice : requiredContrastFloor t u = 450 ∨ requiredContrastFloor t u = 700 := by
    unfold requiredContrastFloor
    split
    · right; rfl
    · left; rfl
  have hReqPass :
      effectiveBgLum t u ≤ 10000 ∧
      clampFgForContrast (effectiveBgLum t u) (applyTuneDelta (paletteSeedLum p) u)
        (requiredContrastFloor t u) ≤ 10000 ∧
      contrastOkScaled (effectiveBgLum t u)
        (clampFgForContrast (effectiveBgLum t u) (applyTuneDelta (paletteSeedLum p) u)
          (requiredContrastFloor t u))
        (requiredContrastFloor t u) = true := by
    cases t with
    | light =>
      have hBg : 9085 ≤ effectiveBgLum .light u ∧ effectiveBgLum .light u ≤ 10000 := by
        cases u <;> simp [effectiveBgLum]
      have ⟨hFgLe, hOk⟩ := clampFg_light_passes (effectiveBgLum .light u)
        (applyTuneDelta (paletteSeedLum p) u) (requiredContrastFloor .light u)
        hBg.1 hBg.2 hFloorChoice
      exact ⟨hBg.2, hFgLe, hOk⟩
    | dark =>
      have hBg : effectiveBgLum .dark u ≤ 110 := by cases u <;> simp [effectiveBgLum]
      have ⟨hFgLe, hOk⟩ := clampFg_dark_passes (effectiveBgLum .dark u)
        (applyTuneDelta (paletteSeedLum p) u) (requiredContrastFloor .dark u)
        hBg hFloorChoice
      exact ⟨by omega, hFgLe, hOk⟩
    | nightRecovery =>
      have hBg : effectiveBgLum .nightRecovery u ≤ 110 := by cases u <;> simp [effectiveBgLum]
      have ⟨hFgLe, hOk⟩ := clampFg_dark_passes (effectiveBgLum .nightRecovery u)
        (applyTuneDelta (paletteSeedLum p) u) (requiredContrastFloor .nightRecovery u)
        hBg hFloorChoice
      exact ⟨by omega, hFgLe, hOk⟩
    | hcA11y =>
      have hBg : effectiveBgLum .hcA11y u ≤ 110 := by simp [effectiveBgLum]
      have ⟨hFgLe, hOk⟩ := clampFg_dark_passes (effectiveBgLum .hcA11y u)
        (applyTuneDelta (paletteSeedLum p) u) (requiredContrastFloor .hcA11y u)
        hBg hFloorChoice
      exact ⟨by omega, hFgLe, hOk⟩
  refine ⟨hReqPass.1, hReqPass.2.1, ?_, ?_⟩
  · have hFloorGe450 : 450 ≤ requiredContrastFloor t u := by
      rcases hFloorChoice with h | h <;> omega
    exact contrastOkScaled_mono_floor _ _ 450 (requiredContrastFloor t u) hFloorGe450 hReqPass.2.2
  · intro hAaa
    have hFloor700 : requiredContrastFloor t u = 700 := by
      unfold requiredContrastFloor
      rcases hAaa with rfl | rfl <;> simp
    have hOk := hReqPass.2.2
    rw [hFloor700] at hOk ⊢
    exact hOk

/-! ## `#eval` JSON Conformance Table Export (`ui_layout_contrast_table.json`) -/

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

def AuditTheme.name : AuditTheme → String
  | .light         => "light"
  | .dark          => "dark"
  | .nightRecovery => "night_recovery"
  | .hcA11y        => "hc_a11y"

def ColorTune.name : ColorTune → String
  | .warmer      => "warmer"
  | .cooler      => "cooler"
  | .darker      => "darker"
  | .lighter     => "lighter"
  | .calmer      => "calmer"
  | .vivid       => "vivid"
  | .oledBlack   => "oled_black"
  | .warmPaper   => "warm_paper"
  | .contrastAa  => "contrast_aa"
  | .contrastAaa => "contrast_aaa"

def ViewportProfile.name : ViewportProfile → String
  | .compactAndroid360    => "compact_android_360x800"
  | .compactAndroidFont2x => "compact_android_a11y_font2x"
  | .flagshipIos393       => "flagship_ios_393x852"
  | .foldableTablet1024   => "foldable_tablet_1024x768"
  | .rtlIos393            => "rtl_ios_393x852"

def DensityId.name : DensityId → String
  | .compact     => "compact"
  | .cozy        => "cozy"
  | .relaxedA11y => "relaxed_a11y"

def allPalettes : List PaletteId :=
  [.midnightEmerald, .warmPaper, .tactilePlay, .swissFinance, .calmTimeline,
   .brutalistInk, .oledFocus, .solarAmber, .highLegibility, .materialYouSeed]

def allThemes : List AuditTheme :=
  [.light, .dark, .nightRecovery, .hcA11y]

def allTunes : List ColorTune :=
  [.warmer, .cooler, .darker, .lighter, .calmer,
   .vivid, .oledBlack, .warmPaper, .contrastAa, .contrastAaa]

def allProfiles : List ViewportProfile :=
  [.compactAndroid360, .compactAndroidFont2x, .flagshipIos393,
   .foldableTablet1024, .rtlIos393]

def allDensities : List DensityId :=
  [.compact, .cozy, .relaxedA11y]

def q (s : String) : String := "\"" ++ s ++ "\""
def row (cells : List String) : String := "[" ++ ",".intercalate (cells.map q) ++ "]"

/-- All 400 palette × theme × tune fixed-point WCAG contrast solver rows. -/
def contrastRows : List String := Id.run do
  let mut out : List String := []
  for p in allPalettes do
    for t in allThemes do
      for u in allTunes do
        let (bg, fg) := solvePaletteContrast p t u
        let floor := requiredContrastFloor t u
        let pass := contrastOkScaled bg fg floor
        out := out ++ [row [
          "contrast", p.name, t.name, u.name,
          "bg=" ++ toString bg ++ "|fg=" ++ toString fg ++ "|floor=" ++ toString floor,
          toString pass
        ]]
  return out

/-- All 15 viewport × density projection invariant rows (5 viewports × 3 densities). -/
def viewportRows : List String := Id.run do
  let mut out : List String := []
  for prof in allProfiles do
    for d in allDensities do
      let vp := prof.spec
      let maxC := maxGridCols vp
      let cellW := gridCellWidth vp d.stackSpacing maxC
      let minT := minTouchTarget vp.platform
      let sampleRect : Rect := { x := vp.safeLead, y := vp.safeTop, w := cellW, h := minT }
      let rtlOk := decide (mirrorRtl vp (mirrorRtl vp sampleRect) = sampleRect)
      let touchOk := decide (minT ≤ cellW ∧ minT ≤ usableWidth vp)
      out := out ++ [row [
        "viewport", prof.name, d.name,
        "cols=" ++ toString maxC ++ "|cell_w=" ++ toString cellW ++ "|min_touch=" ++ toString minT,
        "safe_w=" ++ toString (usableWidth vp) ++ "|rtl_inv=" ++ toString rtlOk,
        toString (touchOk && rtlOk)
      ]]
  return out

def exportTable : String :=
  "[" ++ ",".intercalate (contrastRows ++ viewportRows) ++ "]"

end UiLayoutAndContrast

#eval UiLayoutAndContrast.exportTable
