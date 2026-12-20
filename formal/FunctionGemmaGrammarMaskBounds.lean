/-
  selfware FunctionGemma grammar-mask soundness — formal model of the
  constrained-decoding contract between the logit mask and the wire parser
  in `src/engine/native_server.rs` (`FunctionGemmaCallGrammarMask`:
  fixed-size state, nesting capped at 32, identifier capped at 64,
  fail-closed on desync/empty allowed set) and
  `crates/selfware-mobile/src/grammar.rs` (`MicroAppGrammarMask` v5 cursor
  parser: depth capped at 16, every loop advances the cursor).

  In the Rust code the mask (which logits may be sampled) and the parser
  (which consumed bytes are accepted) are separate implementations. This
  file models both separately and proves they cannot diverge — the
  property that prevents a sampled token from escaping the tool-call
  grammar, the decoding-layer twin of the 2026-12-18 control-token
  escaping defects (EN-3).

  The miniature dialect (a faithful projection of the v5 wire format):

  * `expectIdent n` — reading the tool name (≤ `IDENT_MAX` chars); the
                     argument opener `(` is also admitted here, because
                     the name length is not fixed;
  * `inArgs d`    — inside the JSON arguments at nesting depth `d`
                    (`(` deepens up to `DEPTH_MAX`, `)` closes);
  * `expectClose` — the argument list closed at depth 0; only the
                    grammar's own closing delimiter `>` is admitted;
  * `done` / `error` — terminal states, nothing admitted.

  The turn-delimiter proxy `<` never appears in the grammar, so a sound
  mask can never allow it mid-call.

  What is proved here:
  * F1 mask/parser agreement: `mask s c = true ↔ next s c ≠ error` — the
    mask admits exactly the characters the parser accepts.
  * F2 fail-closed: every denied character drives the parser to `error`.
  * F3 depth cap: from any state within `DEPTH_MAX`, mask-admitted
    characters keep the state within `DEPTH_MAX`.
  * F4 identifier cap: likewise for `IDENT_MAX`.
  * F5 control-token exclusion: `<` (the model-turn delimiter proxy) is
    never admitted by the mask, in any state.
  * F6 the bug class this file exists for, decided: the UNMASKED path
    (plain sampling) admits `<` mid-call — a forged turn — while the
    masked path refuses the identical character.
-/

namespace FunctionGemmaGrammarMask

def IDENT_MAX : Nat := 64
def DEPTH_MAX : Nat := 32

inductive GState where
  | expectIdent (len : Nat)
  | inArgs (depth : Nat)
  | expectClose
  | done
  | error
  deriving DecidableEq, Repr

def isIdentChar (c : Char) : Bool :=
  decide (c.toNat ≥ 48 ∧ c.toNat ≤ 57)      -- digits
  || decide (c.toNat ≥ 65 ∧ c.toNat ≤ 90)   -- uppercase
  || decide (c.toNat ≥ 97 ∧ c.toNat ≤ 122)  -- lowercase
  || decide (c.toNat = 95)                  -- underscore

/-- Characters legal inside the JSON arguments: structural openers,
closers, and payload characters — which exclude the turn delimiter `<`. -/
def isPayloadChar (c : Char) : Bool :=
  decide (c ≠ '(') && decide (c ≠ ')') && decide (c ≠ '<')

/-- The logit mask, written independently of the parser (as in Rust). -/
def mask (s : GState) (c : Char) : Bool :=
  match s with
  | GState.expectIdent n =>
      (isIdentChar c && decide (n < IDENT_MAX)) || decide (c = '(')
  | GState.inArgs d =>
      decide (d < DEPTH_MAX && c = '(') || decide (c = ')') || isPayloadChar c
  | GState.expectClose => decide (c = '>')
  | GState.done => false
  | GState.error => false

/-- The wire parser, written independently of the mask (as in Rust). -/
def next (s : GState) (c : Char) : GState :=
  match s with
  | GState.expectIdent n =>
      if isIdentChar c && decide (n < IDENT_MAX) then GState.expectIdent (n + 1)
      else if c = '(' then GState.inArgs 0
      else GState.error
  | GState.inArgs d =>
      if c = '(' then
        if decide (d < DEPTH_MAX) then GState.inArgs (d + 1) else GState.error
      else if c = ')' then
        if d = 0 then GState.expectClose else GState.inArgs (d - 1)
      else if isPayloadChar c then GState.inArgs d
      else GState.error
  | GState.expectClose =>
      if c = '>' then GState.done else GState.error
  | GState.done => GState.error
  | GState.error => GState.error

/-! ### F1 — mask admits exactly what the parser accepts -/

theorem mask_iff_next_not_error (s : GState) (c : Char) :
    mask s c = true ↔ next s c ≠ GState.error := by
  cases s with
  | expectIdent n =>
      by_cases h1 : isIdentChar c = true
      · by_cases h2 : decide (n < IDENT_MAX) = true
        · simp [mask, next, h1, h2]
        · by_cases hpar : c = '('
          · simp [mask, next, h2, hpar]
          · simp [mask, next, h1, h2, hpar]
      · by_cases hpar : c = '('
        · subst hpar; simp [mask, next, h1]
        · simp [mask, next, h1, hpar]
  | inArgs d =>
      by_cases hpar : c = '('
      · by_cases hd : decide (d < DEPTH_MAX) = true
        · simp [mask, next, hpar, hd]
        · simp [mask, next, hpar, hd, isPayloadChar]
      · by_cases hclose : c = ')'
        · simp [mask, next, hclose]
          split <;> simp
        · by_cases hpay : isPayloadChar c = true
          · simp [mask, next, hpar, hclose, hpay]
          · simp [mask, next, hpar, hclose, hpay]
  | expectClose =>
      by_cases hc : c = '>'
      · simp [mask, next, hc]
      · simp [mask, next, hc]
  | done => simp [mask, next]
  | error => simp [mask, next]

/-! ### F2 — fail-closed: every denied character is a parse error -/

theorem mask_false_is_error (s : GState) (c : Char)
    (h : mask s c = false) :
    next s c = GState.error := by
  by_cases hne : next s c = GState.error
  · exact hne
  · have hm : mask s c = true := (mask_iff_next_not_error s c).mpr hne
    rw [h] at hm
    cases hm

/-! ### F3 — depth cap invariant -/

def depthOf : GState → Nat
  | GState.inArgs d => d
  | _ => 0

theorem depth_cap_preserved (s : GState) (c : Char)
    (hs : depthOf s ≤ DEPTH_MAX) (hm : mask s c = true) :
    depthOf (next s c) ≤ DEPTH_MAX := by
  cases s with
  | expectIdent n =>
      by_cases h1 : isIdentChar c = true
      · by_cases h2 : decide (n < IDENT_MAX) = true
        · simp [next, h1, h2, depthOf]
        · by_cases hpar : c = '('
          · subst hpar; simp [next, h2, depthOf]
          · simp [next, h1, h2, hpar, depthOf]
      · by_cases hpar : c = '('
        · subst hpar; simp [next, h1, depthOf]
        · simp [next, h1, hpar, depthOf]
  | inArgs d =>
      simp only [depthOf] at hs
      by_cases hpar : c = '('
      · subst hpar
        have hd : d < DEPTH_MAX := by
          simp [mask, isPayloadChar] at hm
          exact hm
        simp [next, hd, depthOf]
        omega
      · by_cases hclose : c = ')'
        · subst hclose
          by_cases h0 : d = 0
          · simp [next, h0, depthOf]
          · simp [next, h0, depthOf]
            omega
        · by_cases hpay : isPayloadChar c = true
          · simp [next, hpar, hclose, hpay, depthOf]
            exact hs
          · simp [mask, hpar, hclose, hpay] at hm
  | expectClose =>
      by_cases hc : c = '>' <;> simp [next, hc, depthOf]
  | done => simp [next, depthOf]
  | error => simp [next, depthOf]

/-! ### F4 — identifier cap invariant -/

def identLenOf : GState → Nat
  | GState.expectIdent n => n
  | _ => 0

theorem ident_cap_preserved (s : GState) (c : Char)
    (hs : identLenOf s ≤ IDENT_MAX) (hm : mask s c = true) :
    identLenOf (next s c) ≤ IDENT_MAX := by
  cases s with
  | expectIdent n =>
      simp only [identLenOf] at hs
      by_cases h1 : isIdentChar c = true
      · by_cases h2 : n < IDENT_MAX
        · simp [next, h1, h2, identLenOf]
          omega
        · by_cases hpar : c = '('
          · subst hpar; simp [next, h2, identLenOf]
          · simp [next, h1, h2, hpar, identLenOf]
      · by_cases hpar : c = '('
        · subst hpar; simp [next, h1, identLenOf]
        · simp [next, h1, hpar, identLenOf]
  | inArgs d =>
      by_cases hpar : c = '('
      · by_cases hd : d < DEPTH_MAX <;> simp [next, hpar, hd, identLenOf]
      · by_cases hclose : c = ')'
        · by_cases h0 : d = 0 <;> simp [next, hclose, h0, identLenOf]
        · by_cases hpay : isPayloadChar c = true <;> simp [next, hpar, hclose, hpay, identLenOf]
  | expectClose =>
      by_cases hc : c = '>' <;> simp [next, hc, identLenOf]
  | done => simp [next, identLenOf]
  | error => simp [next, identLenOf]

/-! ### F5 — control-token exclusion -/

/-- The model-turn delimiter proxy `<` is never admitted by the mask. -/
theorem control_never_admitted (s : GState) :
    mask s '<' = false := by
  cases s with
  | expectIdent n =>
      have hi : isIdentChar '<' = false := by decide
      simp [mask, hi]
  | inArgs d =>
      have hp : isPayloadChar '<' = false := by decide
      simp [mask, hp]
  | expectClose => decide
  | done => rfl
  | error => rfl

/-! ### F6 — the unmasked path admits a forged turn (decided) -/

/-- Plain sampling admits every character, including the delimiter. -/
def unmasked (_s : GState) (_c : Char) : Bool := true

theorem unmasked_admits_delimiter :
    unmasked (GState.inArgs 0) '<' = true := rfl

theorem masked_refuses_same :
    mask (GState.inArgs 0) '<' = false := by decide

/-! ### Table export (conformance-table convention) -/

/-- Mask/parser agreement rows for the Rust conformance test: for each
(state, char) pair the mask verdict and the parser outcome must agree. -/
def exportTable : String :=
  let row (s : GState) (c : Char) : String :=
    "{\"state\":\"" ++ toString (repr s) ++ "\",\"char\":\"" ++ String.singleton c ++ "\"" ++
    ",\"mask\":" ++ (if mask s c then "true" else "false") ++
    ",\"parses\":" ++ (if next s c ≠ GState.error then "true" else "false") ++ "}"
  let rows :=
    [ row (GState.expectIdent 0) 'a'
    , row (GState.expectIdent 0) '('
    , row (GState.expectIdent 0) '<'
    , row (GState.inArgs 0) '('
    , row (GState.inArgs 0) ')'
    , row (GState.inArgs 0) '<'
    , row (GState.expectClose) '>'
    , row (GState.done) 'a'
    ]
  "[" ++ String.join (rows.intersperse ",") ++ "]"

#eval FunctionGemmaGrammarMask.exportTable

end FunctionGemmaGrammarMask
