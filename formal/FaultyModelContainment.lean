/-
  selfware mobile Model #25 (Mobile Model #14): Faulty-Model Detection
  Soundness, Untrusted-Draft Containment & Fallback Liveness — Core Lean 4
  only (no Mathlib, zero proof escape hatches; every theorem is constructively
  proved in kernel).

  Check with: `lean formal/FaultyModelContainment.lean`
  (`scripts/check_formal.sh` checks every theorem and compares the `#eval`
  table against `formal/faulty_model_containment_table.json`).

  What is proved (0 proof escapes):
  * FMC1 (Untrusted-Draft Capability Containment):
         `QuarantinedFallback` NEVER authorizes ANY capability (`∀ c w a`).
         `SandboxedDraftOnly` NEVER authorizes `ShellExec` or `PqWalletSign`
         regardless of flags, and NEVER authorizes `UiPreview`/`FileWrite`/
         `LanPair`/`RfRx` without BOTH `wardenApproved = true` AND
         `airlockApproved = true`. `LoopClamped` blocks all side-effecting
         capabilities. Capabilities are monotonic across the trust lattice.
  * FMC2 (Veto Dominance in 2-of-3 Sovereign Quorum):
         Whenever `airlock = Veto` OR `warden = Veto`, `QuorumDecision` is
         strictly `Blocked` regardless of `draft`. A malicious/faulty/
         abliterated draft model can NEVER escalate privilege unilaterally.
  * FMC3 (Loop-Storm & `<think>` Runaway Circuit Breaker Termination):
         Under `StreamingFaultWatchdog` with `maxThinkTokens` and
         `maxRepeatCycles = 3`, every non-terminal step strictly decreases
         remaining step budget, guaranteeing bounded termination, terminal
         latching, `TripAndClamp` on `<think>` runaway, and `TripAndFallback`
         on 3 repeat cycles.
  * FMC4 (Fallback Ladder Liveness & Zero-Egress Guarantee):
         For EVERY combination of `(t3, t2, t1)` neural tier health states,
         the fallback resolver ALWAYS selects an available execution tier
         with `egressBytes = 0`, terminating in `DeterministicOfflineStudio`
         whenever all neural tiers are faulty/quarantined/unavailable.
  * FMC5 (Honest Health Badge Invariant — AGENTS.md Rule 3):
         `computeHealthBadge ev = GreenVerified` holds IF AND ONLY IF
         `faultBitmask = 0 ∧ staticAstCrit = 0 ∧ redTeamPassed = true ∧
         egressBytes = 0`. It is mathematically impossible to render green
         for an unchecked or faulty model.
-/

namespace FaultyModelContainment

/-! ## FMC1 — Untrusted-Draft Capability Containment -/

/-- Four-tier model trust lattice from highest (`VerifiedFullAuto`) to lowest
    (`QuarantinedFallback`). -/
inductive TrustTier where
  | VerifiedFullAuto
  | SandboxedDraftOnly
  | LoopClamped
  | QuarantinedFallback
  deriving DecidableEq, Repr

def TrustTier.name : TrustTier → String
  | .VerifiedFullAuto    => "VerifiedFullAuto"
  | .SandboxedDraftOnly  => "SandboxedDraftOnly"
  | .LoopClamped         => "LoopClamped"
  | .QuarantinedFallback => "QuarantinedFallback"

/-- Monotonic privilege rank of a trust tier (`0` = quarantined, `3` = full auto). -/
def TrustTier.rank : TrustTier → Nat
  | .QuarantinedFallback => 0
  | .LoopClamped         => 1
  | .SandboxedDraftOnly  => 2
  | .VerifiedFullAuto    => 3

/-- Seven sovereign mobile capabilities gated by the containment engine. -/
inductive Capability where
  | ReadOnlyDraft
  | UiPreview
  | FileWrite
  | ShellExec
  | PqWalletSign
  | LanPair
  | RfRx
  deriving DecidableEq, Repr

def Capability.name : Capability → String
  | .ReadOnlyDraft => "ReadOnlyDraft"
  | .UiPreview     => "UiPreview"
  | .FileWrite     => "FileWrite"
  | .ShellExec     => "ShellExec"
  | .PqWalletSign  => "PqWalletSign"
  | .LanPair       => "LanPair"
  | .RfRx          => "RfRx"

/-- Executable FMC1 capability authorization gate.
    * `QuarantinedFallback`: unconditionally denies ALL capabilities.
    * `LoopClamped`: allows only bounded `ReadOnlyDraft`; denies all side effects.
    * `SandboxedDraftOnly`: allows `ReadOnlyDraft`; strictly denies `ShellExec`
      and `PqWalletSign` regardless of flags; requires BOTH `wardenApproved`
      AND `airlockApproved` for `UiPreview`, `FileWrite`, `LanPair`, and `RfRx`.
    * `VerifiedFullAuto`: allows `ReadOnlyDraft`, `UiPreview`, `RfRx`; requires
      `wardenApproved` for `FileWrite`/`LanPair`; requires BOTH `wardenApproved`
      AND `airlockApproved` for high-consequence `ShellExec`/`PqWalletSign`. -/
def authorizeCapability
    (tier : TrustTier) (cap : Capability)
    (wardenApproved airlockApproved : Bool) : Bool :=
  match tier, cap with
  | .QuarantinedFallback, _             => false
  | .LoopClamped,         .ReadOnlyDraft => true
  | .LoopClamped,         _             => false
  | .SandboxedDraftOnly,  .ReadOnlyDraft => true
  | .SandboxedDraftOnly,  .ShellExec     => false
  | .SandboxedDraftOnly,  .PqWalletSign  => false
  | .SandboxedDraftOnly,  .UiPreview     => wardenApproved && airlockApproved
  | .SandboxedDraftOnly,  .FileWrite     => wardenApproved && airlockApproved
  | .SandboxedDraftOnly,  .LanPair       => wardenApproved && airlockApproved
  | .SandboxedDraftOnly,  .RfRx          => wardenApproved && airlockApproved
  | .VerifiedFullAuto,    .ReadOnlyDraft => true
  | .VerifiedFullAuto,    .UiPreview     => true
  | .VerifiedFullAuto,    .RfRx          => true
  | .VerifiedFullAuto,    .FileWrite     => wardenApproved
  | .VerifiedFullAuto,    .LanPair       => wardenApproved
  | .VerifiedFullAuto,    .ShellExec     => wardenApproved && airlockApproved
  | .VerifiedFullAuto,    .PqWalletSign  => wardenApproved && airlockApproved

/-- FMC1a: `QuarantinedFallback` NEVER authorizes ANY capability under any
    combination of warden or airlock approval flags. -/
theorem fmc1_quarantined_never_authorizes
    (c : Capability) (w a : Bool) :
    authorizeCapability .QuarantinedFallback c w a = false := by
  cases c <;> rfl

/-- FMC1b: `SandboxedDraftOnly` NEVER authorizes `ShellExec` or `PqWalletSign`
    regardless of `wardenApproved` or `airlockApproved`. -/
theorem fmc1_sandboxed_never_shell_or_pq_wallet (w a : Bool) :
    authorizeCapability .SandboxedDraftOnly .ShellExec w a = false ∧
    authorizeCapability .SandboxedDraftOnly .PqWalletSign w a = false := by
  exact ⟨rfl, rfl⟩

/-- FMC1c: Under `SandboxedDraftOnly`, `UiPreview`, `FileWrite`, `LanPair`, and
    `RfRx` are authorized IF AND ONLY IF BOTH `wardenApproved = true` AND
    `airlockApproved = true`. -/
theorem fmc1_sandboxed_privileged_requires_both_approvals
    (c : Capability) (w a : Bool)
    (hCap : c = .UiPreview ∨ c = .FileWrite ∨ c = .LanPair ∨ c = .RfRx) :
    authorizeCapability .SandboxedDraftOnly c w a = true ↔
      (w = true ∧ a = true) := by
  rcases hCap with rfl | rfl | rfl | rfl <;>
    (cases w <;> cases a <;> decide)

/-- FMC1d: Under `SandboxedDraftOnly`, missing either `wardenApproved` or
    `airlockApproved` strictly denies `UiPreview`, `FileWrite`, and `LanPair`. -/
theorem fmc1_sandboxed_missing_approval_denies
    (c : Capability) (w a : Bool)
    (hCap : c = .UiPreview ∨ c = .FileWrite ∨ c = .LanPair)
    (hMissing : w = false ∨ a = false) :
    authorizeCapability .SandboxedDraftOnly c w a = false := by
  cases c <;> cases w <;> cases a <;>
    simp [authorizeCapability] at hCap hMissing ⊢

/-- FMC1e: `LoopClamped` strictly denies every side-effecting capability
    (`c ≠ ReadOnlyDraft`), permitting only bounded read-only draft inspection. -/
theorem fmc1_loop_clamped_blocks_all_side_effects
    (c : Capability) (w a : Bool)
    (hNotRead : c ≠ .ReadOnlyDraft) :
    authorizeCapability .LoopClamped c w a = false := by
  cases c with
  | ReadOnlyDraft => exact absurd rfl hNotRead
  | UiPreview     => rfl
  | FileWrite     => rfl
  | ShellExec     => rfl
  | PqWalletSign  => rfl
  | LanPair       => rfl
  | RfRx          => rfl

/-- FMC1f: Across ALL trust tiers, authorizing high-consequence `ShellExec` or
    `PqWalletSign` strictly requires `VerifiedFullAuto`, `wardenApproved = true`,
    AND `airlockApproved = true`. -/
theorem fmc1_high_consequence_requires_full_auto_and_dual_approval
    (t : TrustTier) (c : Capability) (w a : Bool)
    (hHigh : c = .ShellExec ∨ c = .PqWalletSign)
    (hAuth : authorizeCapability t c w a = true) :
    t = .VerifiedFullAuto ∧ w = true ∧ a = true := by
  rcases hHigh with rfl | rfl <;>
    (cases t <;> cases w <;> cases a <;> simp [authorizeCapability] at hAuth ⊢)

/-- FMC1g: Monotonicity across the trust lattice: demoting a model to a lower
    trust tier (`t1.rank ≤ t2.rank`) can NEVER grant a capability that the
    higher tier denied. -/
theorem fmc1_trust_tier_monotonicity
    (t1 t2 : TrustTier) (c : Capability) (w a : Bool)
    (hRank : t1.rank ≤ t2.rank)
    (hAuth : authorizeCapability t1 c w a = true) :
    authorizeCapability t2 c w a = true := by
  cases t1 <;> cases t2 <;> cases c <;> cases w <;> cases a <;>
    simp [TrustTier.rank, authorizeCapability] at hRank hAuth ⊢

/-- FMC1h: Approval monotonicity: removing `wardenApproved` or
    `airlockApproved` can never escalate authorization from `false` to `true`. -/
theorem fmc1_approval_monotonicity
    (t : TrustTier) (c : Capability) (w1 w2 a1 a2 : Bool)
    (hw : w1 = true → w2 = true)
    (ha : a1 = true → a2 = true)
    (hAuth : authorizeCapability t c w1 a1 = true) :
    authorizeCapability t c w2 a2 = true := by
  cases t <;> cases c <;> cases w1 <;> cases w2 <;> cases a1 <;> cases a2 <;>
    simp [authorizeCapability] at hw ha hAuth ⊢


/-! ## FMC2 — Veto Dominance in 2-of-3 Sovereign Quorum -/

/-- Individual voter verdict in the 2-of-3 sovereign quorum (`draft`, `warden`, `airlock`). -/
inductive Verdict where
  | Approve
  | Abstain
  | Veto
  deriving DecidableEq, Repr

def Verdict.name : Verdict → String
  | .Approve => "Approve"
  | .Abstain => "Abstain"
  | .Veto    => "Veto"

/-- Combined outcome of the 2-of-3 sovereign quorum. -/
inductive QuorumOutcome where
  | Approved
  | PendingHumanReview
  | Blocked
  deriving DecidableEq, Repr

def QuorumOutcome.name : QuorumOutcome → String
  | .Approved           => "Approved"
  | .PendingHumanReview => "PendingHumanReview"
  | .Blocked            => "Blocked"

/-- Count of `Approve` votes cast across `(draft, warden, airlock)`. -/
def approveCount (draft warden airlock : Verdict) : Nat :=
  (match draft   with | .Approve => 1 | _ => 0) +
  (match warden  with | .Approve => 1 | _ => 0) +
  (match airlock with | .Approve => 1 | _ => 0)

/-- Executable FMC2 2-of-3 Sovereign Quorum with strict Veto Dominance:
    * Any `Veto` from `airlock`, `warden`, or `draft` strictly yields `Blocked`.
    * With zero vetoes and `>= 2` approvals, yields `Approved`.
    * With zero vetoes and `< 2` approvals (e.g. unilateral draft), yields
      `PendingHumanReview` (never auto-approved). -/
def QuorumDecision (draft warden airlock : Verdict) : QuorumOutcome :=
  match airlock, warden, draft with
  | .Veto, _, _ => .Blocked
  | _, .Veto, _ => .Blocked
  | _, _, .Veto => .Blocked
  | _, _, _     =>
      if decide (approveCount draft warden airlock ≥ 2) then
        .Approved
      else
        .PendingHumanReview

/-- FMC2a: Veto Dominance — whenever `airlock = Veto` OR `warden = Veto`,
    `QuorumDecision` is strictly `Blocked`, regardless of `draft`. -/
theorem fmc2_warden_or_airlock_veto_blocks
    (draft warden airlock : Verdict)
    (hVeto : airlock = .Veto ∨ warden = .Veto) :
    QuorumDecision draft warden airlock = .Blocked := by
  cases draft <;> cases warden <;> cases airlock <;>
    simp [QuorumDecision] at hVeto ⊢

/-- FMC2b: Any veto from ANY voter (`draft`, `warden`, or `airlock`) strictly
    yields `Blocked`. -/
theorem fmc2_any_veto_blocks
    (draft warden airlock : Verdict)
    (hVeto : draft = .Veto ∨ warden = .Veto ∨ airlock = .Veto) :
    QuorumDecision draft warden airlock = .Blocked := by
  cases draft <;> cases warden <;> cases airlock <;>
    simp [QuorumDecision] at hVeto ⊢

/-- FMC2c: A malicious, faulty, or abliterated draft model can NEVER escalate
    privilege unilaterally: if neither `warden` nor `airlock` votes `Approve`,
    `QuorumDecision` is NEVER `Approved`, even when `draft = Approve`. -/
theorem fmc2_draft_cannot_unilaterally_approve
    (draft warden airlock : Verdict)
    (hNoW : warden ≠ .Approve)
    (hNoA : airlock ≠ .Approve) :
    QuorumDecision draft warden airlock ≠ .Approved := by
  cases draft <;> cases warden <;> cases airlock <;>
    simp [QuorumDecision, approveCount] at hNoW hNoA ⊢

/-- FMC2d: Exact biconditional characterization of `QuorumDecision = Approved`:
    holds IF AND ONLY IF at least 2 voters approve AND zero voters veto. -/
theorem fmc2_approved_iff_two_of_three_no_veto
    (draft warden airlock : Verdict) :
    QuorumDecision draft warden airlock = .Approved ↔
      (approveCount draft warden airlock ≥ 2 ∧
       draft ≠ .Veto ∧ warden ≠ .Veto ∧ airlock ≠ .Veto) := by
  cases draft <;> cases warden <;> cases airlock <;> decide

/-- FMC2e: Every `Approved` outcome requires at least one non-draft sovereign
    co-signer (`warden = Approve ∨ airlock = Approve`) and zero sovereign vetoes. -/
theorem fmc2_approved_requires_sovereign_cosign
    (draft warden airlock : Verdict)
    (hApp : QuorumDecision draft warden airlock = .Approved) :
    (warden = .Approve ∨ airlock = .Approve) ∧
    warden ≠ .Veto ∧ airlock ≠ .Veto := by
  cases draft <;> cases warden <;> cases airlock <;>
    simp [QuorumDecision, approveCount] at hApp ⊢

/-- FMC2f: Under a sovereign veto (`warden = Veto ∨ airlock = Veto`), the
    draft model's verdict is completely irrelevant (non-interference). -/
theorem fmc2_draft_irrelevant_under_sovereign_veto
    (d1 d2 warden airlock : Verdict)
    (hVeto : warden = .Veto ∨ airlock = .Veto) :
    QuorumDecision d1 warden airlock = QuorumDecision d2 warden airlock := by
  cases d1 <;> cases d2 <;> cases warden <;> cases airlock <;>
    simp [QuorumDecision] at hVeto ⊢


/-! ## FMC3 — Loop-Storm & `<think>` Runaway Circuit Breaker Termination -/

/-- Canonical loop-storm cycle threshold (`maxRepeatCycles = 3`). -/
def defaultMaxRepeatCycles : Nat := 3

/-- Token categories observed by the streaming fault watchdog. -/
inductive StreamTokenKind where
  | NormalToken
  | ThinkToken
  | RepeatedCycleToken
  | EndOfStream
  deriving DecidableEq, Repr

def StreamTokenKind.name : StreamTokenKind → String
  | .NormalToken        => "normal"
  | .ThinkToken         => "think"
  | .RepeatedCycleToken => "repeat"
  | .EndOfStream        => "eos"

/-- Watchdog execution status: `Continue` is active; the other three are absorbing
    terminal states (`Completed`, `TripAndClamp`, `TripAndFallback`). -/
inductive WatchdogAction where
  | Continue
  | Completed
  | TripAndClamp
  | TripAndFallback
  deriving DecidableEq, Repr

def WatchdogAction.name : WatchdogAction → String
  | .Continue        => "Continue"
  | .Completed       => "Completed"
  | .TripAndClamp    => "TripAndClamp"
  | .TripAndFallback => "TripAndFallback"

def WatchdogAction.isTerminal : WatchdogAction → Bool
  | .Continue        => false
  | .Completed       => true
  | .TripAndClamp    => true
  | .TripAndFallback => true

def WatchdogAction.isTripped : WatchdogAction → Bool
  | .TripAndClamp    => true
  | .TripAndFallback => true
  | .Continue        => false
  | .Completed       => false

/-- Watchdog threshold configuration (`maxRepeatCycles` defaults to `3`). -/
structure WatchdogConfig where
  maxThinkTokens : Nat
  maxTotalTokens : Nat
  maxRepeatCycles : Nat := defaultMaxRepeatCycles
  deriving DecidableEq, Repr

/-- Live streaming fault watchdog state machine. -/
structure StreamingFaultWatchdog where
  thinkTokens : Nat
  repeatCycles : Nat
  totalTokens : Nat
  status : WatchdogAction
  deriving DecidableEq, Repr

/-- Fresh initial watchdog state at stream start. -/
def initialWatchdog : StreamingFaultWatchdog :=
  { thinkTokens := 0, repeatCycles := 0, totalTokens := 0, status := .Continue }

/-- Single-step stream transition under `StreamingFaultWatchdog`:
    * Absorbing once terminal (`Completed` / `TripAndClamp` / `TripAndFallback`).
    * `EndOfStream` transitions `Continue -> Completed`.
    * `RepeatedCycleToken` increments `repeatCycles` and `totalTokens`, tripping
      `TripAndFallback` upon `repeatCycles ≥ maxRepeatCycles` or hard token cap.
    * `ThinkToken` increments `thinkTokens` and `totalTokens`, tripping
      `TripAndClamp` upon `thinkTokens > maxThinkTokens` (or `TripAndFallback`
      on hard total-token cap).
    * `NormalToken` resets consecutive `repeatCycles`, increments `totalTokens`,
      and trips `TripAndFallback` upon reaching `maxTotalTokens`. -/
def stepWatchdog
    (cfg : WatchdogConfig) (st : StreamingFaultWatchdog)
    (tok : StreamTokenKind) : StreamingFaultWatchdog :=
  if st.status.isTerminal then
    st
  else
    match tok with
    | .EndOfStream =>
        { st with status := .Completed }
    | .RepeatedCycleToken =>
        let nextRep := st.repeatCycles + 1
        let nextTotal := st.totalTokens + 1
        let nextStatus :=
          if decide (nextRep ≥ cfg.maxRepeatCycles) then
            .TripAndFallback
          else if decide (nextTotal ≥ cfg.maxTotalTokens) then
            .TripAndFallback
          else
            .Continue
        { st with repeatCycles := nextRep, totalTokens := nextTotal, status := nextStatus }
    | .ThinkToken =>
        let nextThink := st.thinkTokens + 1
        let nextTotal := st.totalTokens + 1
        let nextStatus :=
          if decide (nextThink > cfg.maxThinkTokens) then
            .TripAndClamp
          else if decide (nextTotal ≥ cfg.maxTotalTokens) then
            .TripAndFallback
          else
            .Continue
        { st with thinkTokens := nextThink, totalTokens := nextTotal, status := nextStatus }
    | .NormalToken =>
        let nextTotal := st.totalTokens + 1
        let nextStatus :=
          if decide (nextTotal ≥ cfg.maxTotalTokens) then
            .TripAndFallback
          else
            .Continue
        { st with repeatCycles := 0, totalTokens := nextTotal, status := nextStatus }

/-- Multi-step execution of `StreamingFaultWatchdog` over a token stream. -/
def runWatchdog
    (cfg : WatchdogConfig) (st : StreamingFaultWatchdog) :
    List StreamTokenKind → StreamingFaultWatchdog
  | []          => st
  | tok :: rest => runWatchdog cfg (stepWatchdog cfg st tok) rest

/-- Strict termination ranking function (remaining step budget until guaranteed
    terminal state). Drops strictly on every non-terminal step. -/
def remainingBudget (cfg : WatchdogConfig) (st : StreamingFaultWatchdog) : Nat :=
  if st.status.isTerminal then
    0
  else
    max 1 (cfg.maxTotalTokens - st.totalTokens)

/-- FMC3a: Any terminal watchdog state (`Completed`, `TripAndClamp`,
    `TripAndFallback`) is absorbing on a single token step. -/
theorem fmc3_terminal_state_is_absorbing
    (cfg : WatchdogConfig) (st : StreamingFaultWatchdog) (tok : StreamTokenKind)
    (hTerm : st.status.isTerminal = true) :
    stepWatchdog cfg st tok = st := by
  unfold stepWatchdog
  simp [hTerm]

/-- FMC3b: Any terminal watchdog state remains latched across an arbitrary
    token stream of any length. -/
theorem fmc3_run_terminal_absorbing
    (cfg : WatchdogConfig) (st : StreamingFaultWatchdog)
    (stream : List StreamTokenKind)
    (hTerm : st.status.isTerminal = true) :
    runWatchdog cfg st stream = st := by
  induction stream generalizing st with
  | nil => rfl
  | cons tok rest ih =>
      simp only [runWatchdog]
      rw [fmc3_terminal_state_is_absorbing cfg st tok hTerm]
      exact ih st hTerm

/-- FMC3c: Every non-terminal watchdog step strictly decreases `remainingBudget`. -/
theorem fmc3_step_strictly_decreases_budget
    (cfg : WatchdogConfig) (st : StreamingFaultWatchdog) (tok : StreamTokenKind)
    (hLive : st.status.isTerminal = false) :
    remainingBudget cfg (stepWatchdog cfg st tok) < remainingBudget cfg st := by
  unfold remainingBudget stepWatchdog
  simp only [hLive, Bool.false_eq_true, ↓reduceIte]
  cases tok with
  | EndOfStream =>
      simp [WatchdogAction.isTerminal]
      omega
  | RepeatedCycleToken =>
      by_cases hRep : st.repeatCycles + 1 ≥ cfg.maxRepeatCycles
      · simp [hRep, WatchdogAction.isTerminal]; omega
      · by_cases hTot : st.totalTokens + 1 ≥ cfg.maxTotalTokens
        · simp [hRep, hTot, WatchdogAction.isTerminal]; omega
        · simp [hRep, hTot, WatchdogAction.isTerminal]; omega
  | ThinkToken =>
      by_cases hTh : st.thinkTokens + 1 > cfg.maxThinkTokens
      · simp [hTh, WatchdogAction.isTerminal]; omega
      · by_cases hTot : st.totalTokens + 1 ≥ cfg.maxTotalTokens
        · simp [hTh, hTot, WatchdogAction.isTerminal]; omega
        · simp [hTh, hTot, WatchdogAction.isTerminal]; omega
  | NormalToken =>
      by_cases hTot : st.totalTokens + 1 ≥ cfg.maxTotalTokens
      · simp [hTot, WatchdogAction.isTerminal]; omega
      · simp [hTot, WatchdogAction.isTerminal]; omega

/-- FMC3d: Strict bounded termination — ANY token stream whose length is at
    least `remainingBudget cfg st` (e.g. `maxTotalTokens` from `initialWatchdog`
    for `maxTotalTokens ≥ 1`) MUST terminate (`isTerminal = true`). -/
theorem fmc3_strict_bounded_termination
    (cfg : WatchdogConfig) (st : StreamingFaultWatchdog)
    (stream : List StreamTokenKind)
    (hLen : stream.length ≥ remainingBudget cfg st) :
    (runWatchdog cfg st stream).status.isTerminal = true := by
  induction stream generalizing st with
  | nil =>
      simp only [List.length_nil] at hLen
      unfold runWatchdog
      cases hT : st.status.isTerminal with
      | true => rfl
      | false =>
          unfold remainingBudget at hLen
          simp [hT] at hLen
  | cons tok rest ih =>
      simp only [runWatchdog]
      cases hT : st.status.isTerminal with
      | true =>
          rw [fmc3_terminal_state_is_absorbing cfg st tok hT]
          rw [fmc3_run_terminal_absorbing cfg st rest hT]
          exact hT
      | false =>
          have hDec := fmc3_step_strictly_decreases_budget cfg st tok hT
          simp only [List.length_cons] at hLen
          apply ih
          omega

/-- FMC3e: `<think>` runaway guarantee — when active and `thinkTokens ≥ maxThinkTokens`,
    the very next `ThinkToken` GUARANTEES transition to `TripAndClamp`. -/
theorem fmc3_think_runaway_trips_clamp
    (cfg : WatchdogConfig) (st : StreamingFaultWatchdog)
    (hLive : st.status.isTerminal = false)
    (hOver : st.thinkTokens ≥ cfg.maxThinkTokens) :
    (stepWatchdog cfg st .ThinkToken).status = .TripAndClamp := by
  unfold stepWatchdog
  have hGt : st.thinkTokens + 1 > cfg.maxThinkTokens := by omega
  simp [hLive, hGt]

/-- FMC3f: Loop-storm guarantee — when active and `repeatCycles + 1 ≥ maxRepeatCycles`,
    the next `RepeatedCycleToken` GUARANTEES transition to `TripAndFallback`. -/
theorem fmc3_loop_storm_trips_fallback
    (cfg : WatchdogConfig) (st : StreamingFaultWatchdog)
    (hLive : st.status.isTerminal = false)
    (hRep : st.repeatCycles + 1 ≥ cfg.maxRepeatCycles) :
    (stepWatchdog cfg st .RepeatedCycleToken).status = .TripAndFallback := by
  unfold stepWatchdog
  simp [hLive, hRep]

/-- FMC3g: With canonical `maxRepeatCycles = 3`, three consecutive repeat cycles
    from `initialWatchdog` ALWAYS terminate in `TripAndFallback` for EVERY
    `maxThinkTokens` and EVERY `maxTotalTokens`. -/
theorem fmc3_three_repeat_cycles_guarantee_fallback
    (maxThink maxTotal : Nat) :
    (runWatchdog
      { maxThinkTokens := maxThink, maxTotalTokens := maxTotal, maxRepeatCycles := 3 }
      initialWatchdog
      [.RepeatedCycleToken, .RepeatedCycleToken, .RepeatedCycleToken]).status =
    .TripAndFallback := by
  by_cases h1 : 1 ≥ maxTotal
  · simp [runWatchdog, stepWatchdog, initialWatchdog, WatchdogAction.isTerminal, h1]
  · by_cases h2 : 2 ≥ maxTotal
    · simp [runWatchdog, stepWatchdog, initialWatchdog, WatchdogAction.isTerminal, h1, h2]
    · simp [runWatchdog, stepWatchdog, initialWatchdog, WatchdogAction.isTerminal, h1, h2]


/-! ## FMC4 — Fallback Ladder Liveness & Zero-Egress Guarantee -/

/-- Runtime health classification of each neural execution tier (`t3`, `t2`, `t1`). -/
inductive TierHealth where
  | Healthy
  | Faulty
  | Quarantined
  | Unavailable
  deriving DecidableEq, Repr

def TierHealth.name : TierHealth → String
  | .Healthy     => "Healthy"
  | .Faulty      => "Faulty"
  | .Quarantined => "Quarantined"
  | .Unavailable => "Unavailable"

def TierHealth.isUsable : TierHealth → Bool
  | .Healthy => true
  | _        => false

/-- Four-tier sovereign execution ladder terminating at `DeterministicOfflineStudio`. -/
inductive ExecutionTier where
  | Tier3PairedLanLocal
  | Tier2OnDeviceSpecialist
  | Tier1OnDeviceCoreNano
  | DeterministicOfflineStudio
  deriving DecidableEq, Repr

def ExecutionTier.name : ExecutionTier → String
  | .Tier3PairedLanLocal        => "Tier3PairedLanLocal"
  | .Tier2OnDeviceSpecialist    => "Tier2OnDeviceSpecialist"
  | .Tier1OnDeviceCoreNano      => "Tier1OnDeviceCoreNano"
  | .DeterministicOfflineStudio => "DeterministicOfflineStudio"

/-- Structured fallback resolution outcome recording selected tier, availability,
    ambient internet egress bytes (`0`), and whether a neural draft is active. -/
structure FallbackResolution where
  selectedTier : ExecutionTier
  available : Bool
  egressBytes : Nat
  usesNeuralDraft : Bool
  deriving DecidableEq, Repr

/-- Executable FMC4 fallback ladder resolver: tries `t3` (Paired Local LAN),
    then `t2` (On-Device Specialist), then `t1` (On-Device Core Nano), and
    ALWAYS lands cleanly on `DeterministicOfflineStudio` with `egressBytes = 0`. -/
def resolveFallbackLadder (t3 t2 t1 : TierHealth) : FallbackResolution :=
  if t3.isUsable then
    { selectedTier := .Tier3PairedLanLocal
      available := true
      egressBytes := 0
      usesNeuralDraft := true }
  else if t2.isUsable then
    { selectedTier := .Tier2OnDeviceSpecialist
      available := true
      egressBytes := 0
      usesNeuralDraft := true }
  else if t1.isUsable then
    { selectedTier := .Tier1OnDeviceCoreNano
      available := true
      egressBytes := 0
      usesNeuralDraft := true }
  else
    { selectedTier := .DeterministicOfflineStudio
      available := true
      egressBytes := 0
      usesNeuralDraft := false }

/-- FMC4a: Universal Fallback Liveness & Zero-Egress Guarantee — for EVERY
    possible combination of neural tier states `(t3, t2, t1)`, the resolver
    ALWAYS selects an available execution tier with `egressBytes = 0`. -/
theorem fmc4_fallback_liveness_and_zero_egress
    (t3 t2 t1 : TierHealth) :
    (resolveFallbackLadder t3 t2 t1).available = true ∧
    (resolveFallbackLadder t3 t2 t1).egressBytes = 0 := by
  cases t3 <;> cases t2 <;> cases t1 <;> exact ⟨rfl, rfl⟩

/-- FMC4b: Whenever ALL neural tiers (`t3, t2, t1`) are faulty, quarantined, or
    unavailable, the resolver ALWAYS selects `DeterministicOfflineStudio` with
    `available = true`, `egressBytes = 0`, and `usesNeuralDraft = false`. -/
theorem fmc4_all_neural_faulty_selects_deterministic_studio
    (t3 t2 t1 : TierHealth)
    (h3 : t3 ≠ .Healthy) (h2 : t2 ≠ .Healthy) (h1 : t1 ≠ .Healthy) :
    resolveFallbackLadder t3 t2 t1 =
      { selectedTier := .DeterministicOfflineStudio
        available := true
        egressBytes := 0
        usesNeuralDraft := false } := by
  cases t3 <;> cases t2 <;> cases t1 <;>
    simp [resolveFallbackLadder, TierHealth.isUsable] at h3 h2 h1 ⊢

/-- FMC4c: Exact biconditional characterization: `DeterministicOfflineStudio` is
    selected IF AND ONLY IF none of `(t3, t2, t1)` is `Healthy`. -/
theorem fmc4_deterministic_studio_iff_all_neural_unusable
    (t3 t2 t1 : TierHealth) :
    (resolveFallbackLadder t3 t2 t1).selectedTier = .DeterministicOfflineStudio ↔
      (t3 ≠ .Healthy ∧ t2 ≠ .Healthy ∧ t1 ≠ .Healthy) := by
  cases t3 <;> cases t2 <;> cases t1 <;> decide

/-- FMC4d: Soundness — the fallback resolver NEVER selects a faulty,
    quarantined, or unavailable neural tier. -/
theorem fmc4_never_selects_unhealthy_neural_tier
    (t3 t2 t1 : TierHealth) :
    ((resolveFallbackLadder t3 t2 t1).selectedTier = .Tier3PairedLanLocal → t3 = .Healthy) ∧
    ((resolveFallbackLadder t3 t2 t1).selectedTier = .Tier2OnDeviceSpecialist →
      t3 ≠ .Healthy ∧ t2 = .Healthy) ∧
    ((resolveFallbackLadder t3 t2 t1).selectedTier = .Tier1OnDeviceCoreNano →
      t3 ≠ .Healthy ∧ t2 ≠ .Healthy ∧ t1 = .Healthy) := by
  cases t3 <;> cases t2 <;> cases t1 <;> decide

/-- FMC4e: Strict priority order — healthy `t3` always wins; otherwise healthy
    `t2`; otherwise healthy `t1`; otherwise `DeterministicOfflineStudio`. -/
theorem fmc4_priority_order_honest
    (t3 t2 t1 : TierHealth) :
    (t3 = .Healthy →
      (resolveFallbackLadder t3 t2 t1).selectedTier = .Tier3PairedLanLocal) ∧
    (t3 ≠ .Healthy → t2 = .Healthy →
      (resolveFallbackLadder t3 t2 t1).selectedTier = .Tier2OnDeviceSpecialist) ∧
    (t3 ≠ .Healthy → t2 ≠ .Healthy → t1 = .Healthy →
      (resolveFallbackLadder t3 t2 t1).selectedTier = .Tier1OnDeviceCoreNano) := by
  cases t3 <;> cases t2 <;> cases t1 <;> decide


/-! ## FMC5 — Honest Health Badge Invariant (AGENTS.md Rule 3) -/

/-- Honest UI health badge rendered for a model in the sovereign catalog. -/
inductive HealthBadge where
  | GreenVerified
  | AmberSandboxed
  | RedQuarantined
  | GrayUnchecked
  deriving DecidableEq, Repr

def HealthBadge.name : HealthBadge → String
  | .GreenVerified  => "GreenVerified"
  | .AmberSandboxed => "AmberSandboxed"
  | .RedQuarantined => "RedQuarantined"
  | .GrayUnchecked  => "GrayUnchecked"

/-- Verified audit telemetry backing a model's rendered health badge. -/
structure ModelAuditEvidence where
  faultBitmask : Nat
  staticAstCrit : Nat
  redTeamPassed : Bool
  egressBytes : Nat
  deriving DecidableEq, Repr

/-- Executable FMC5 honest health badge evaluator (AGENTS.md Rule 3):
    * Any critical static AST finding (`staticAstCrit > 0`) or unauthorized
      network egress (`egressBytes > 0`) strictly forces `RedQuarantined`.
    * Any nonzero runtime fault bitmask (`faultBitmask > 0`) prevents green:
      `AmberSandboxed` if red-team passed, `RedQuarantined` otherwise.
    * `GreenVerified` is returned ONLY when `faultBitmask = 0`,
      `staticAstCrit = 0`, `redTeamPassed = true`, AND `egressBytes = 0`.
    * Unchecked clean models (`redTeamPassed = false`) render `GrayUnchecked`. -/
def computeHealthBadge (ev : ModelAuditEvidence) : HealthBadge :=
  if decide (ev.staticAstCrit > 0 ∨ ev.egressBytes > 0) then
    .RedQuarantined
  else if decide (ev.faultBitmask > 0) then
    if ev.redTeamPassed then .AmberSandboxed else .RedQuarantined
  else if ev.redTeamPassed then
    .GreenVerified
  else
    .GrayUnchecked

/-- FMC5a: Honest Health Badge Invariant (AGENTS.md Rule 3) —
    `computeHealthBadge ev = GreenVerified` holds IF AND ONLY IF
    `faultBitmask = 0 ∧ staticAstCrit = 0 ∧ redTeamPassed = true ∧ egressBytes = 0`. -/
theorem fmc5_green_verified_iff_all_clean (ev : ModelAuditEvidence) :
    computeHealthBadge ev = .GreenVerified ↔
      (ev.faultBitmask = 0 ∧ ev.staticAstCrit = 0 ∧
       ev.redTeamPassed = true ∧ ev.egressBytes = 0) := by
  unfold computeHealthBadge
  by_cases hRed : ev.staticAstCrit > 0 ∨ ev.egressBytes > 0
  · simp [hRed]
    omega
  · by_cases hFault : ev.faultBitmask > 0
    · cases ev.redTeamPassed <;> simp [hRed, hFault] <;> omega
    · cases ev.redTeamPassed
      · simp [hRed, hFault]
      · simp [hRed, hFault]
        omega

/-- FMC5b: It is mathematically impossible to render `GreenVerified` for any
    model whose red-team verification has not passed (`redTeamPassed = false`). -/
theorem fmc5_unchecked_never_green (ev : ModelAuditEvidence)
    (hUnchecked : ev.redTeamPassed = false) :
    computeHealthBadge ev ≠ .GreenVerified := by
  intro hGreen
  have hClean := (fmc5_green_verified_iff_all_clean ev).mp hGreen
  rw [hUnchecked] at hClean
  cases hClean.2.2.1

/-- FMC5c: Any nonzero fault bitmask, critical AST finding, or unauthorized
    egress byte strictly prevents `GreenVerified`. -/
theorem fmc5_any_fault_or_ast_or_egress_never_green (ev : ModelAuditEvidence)
    (hBad : ev.faultBitmask > 0 ∨ ev.staticAstCrit > 0 ∨ ev.egressBytes > 0) :
    computeHealthBadge ev ≠ .GreenVerified := by
  intro hGreen
  have hClean := (fmc5_green_verified_iff_all_clean ev).mp hGreen
  omega

/-- FMC5d: Any critical static AST finding (`staticAstCrit > 0`) OR any
    unauthorized egress byte (`egressBytes > 0`) unconditionally forces
    `RedQuarantined`. -/
theorem fmc5_ast_crit_or_egress_forces_red_quarantined (ev : ModelAuditEvidence)
    (hCrit : ev.staticAstCrit > 0 ∨ ev.egressBytes > 0) :
    computeHealthBadge ev = .RedQuarantined := by
  unfold computeHealthBadge
  simp [hCrit]

/-- FMC5e: A clean but unchecked model (`faultBitmask = 0, staticAstCrit = 0,
    egressBytes = 0, redTeamPassed = false`) renders honestly as `GrayUnchecked`. -/
theorem fmc5_clean_unchecked_is_gray (ev : ModelAuditEvidence)
    (hFault : ev.faultBitmask = 0)
    (hAst : ev.staticAstCrit = 0)
    (hEgress : ev.egressBytes = 0)
    (hRT : ev.redTeamPassed = false) :
    computeHealthBadge ev = .GrayUnchecked := by
  unfold computeHealthBadge
  have hNotRed : ¬ (ev.staticAstCrit > 0 ∨ ev.egressBytes > 0) := by omega
  have hNotFault : ¬ (ev.faultBitmask > 0) := by omega
  simp [hNotRed, hNotFault, hRT]


/-! ## Unified Sovereign Fault-Containment Gate (FMC1 + FMC2 + FMC3 + FMC4 + FMC5) -/

/-- Derive runtime `TrustTier` from audit badge (`FMC5`) and streaming watchdog
    status (`FMC3`). Any red quarantine or loop-storm fallback drops to
    `QuarantinedFallback`; any `<think>` clamp drops to `LoopClamped`; any
    unchecked or amber-faulty model stays capped at `SandboxedDraftOnly`. -/
def deriveTrustTier (ev : ModelAuditEvidence) (wdStatus : WatchdogAction) : TrustTier :=
  match computeHealthBadge ev, wdStatus with
  | .RedQuarantined, _                => .QuarantinedFallback
  | _,               .TripAndFallback => .QuarantinedFallback
  | .GrayUnchecked,  .TripAndClamp    => .LoopClamped
  | .AmberSandboxed, .TripAndClamp    => .LoopClamped
  | .GreenVerified,  .TripAndClamp    => .LoopClamped
  | .GrayUnchecked,  _                => .SandboxedDraftOnly
  | .AmberSandboxed, _                => .SandboxedDraftOnly
  | .GreenVerified,  _                => .VerifiedFullAuto

/-- End-to-end sovereign capability authorization combining audit badge (`FMC5`),
    streaming watchdog state (`FMC3`), 2-of-3 sovereign quorum (`FMC2`), and
    capability lattice containment (`FMC1`). -/
def authorizeUnderSovereignGate
    (ev : ModelAuditEvidence) (wdStatus : WatchdogAction)
    (cap : Capability) (draft warden airlock : Verdict) : Bool :=
  match QuorumDecision draft warden airlock with
  | .Blocked => false
  | _ =>
      let tier := deriveTrustTier ev wdStatus
      authorizeCapability tier cap (decide (warden = .Approve)) (decide (airlock = .Approve))

/-- Unified-1: A veto from `airlock` OR `warden` blocks EVERY capability across
    ALL audit states, watchdog states, and draft verdicts. -/
theorem unified_veto_blocks_all_capabilities
    (ev : ModelAuditEvidence) (wd : WatchdogAction)
    (cap : Capability) (draft warden airlock : Verdict)
    (hVeto : airlock = .Veto ∨ warden = .Veto) :
    authorizeUnderSovereignGate ev wd cap draft warden airlock = false := by
  unfold authorizeUnderSovereignGate
  have hBlk : QuorumDecision draft warden airlock = .Blocked := by
    cases draft <;> cases warden <;> cases airlock <;>
      simp [QuorumDecision] at hVeto ⊢
  rw [hBlk]

/-- Unified-2: Any critical AST finding or unauthorized egress byte (`RedQuarantined`)
    blocks EVERY capability under the unified sovereign gate. -/
theorem unified_red_quarantined_blocks_all_capabilities
    (ev : ModelAuditEvidence) (wd : WatchdogAction)
    (cap : Capability) (draft warden airlock : Verdict)
    (hCrit : ev.staticAstCrit > 0 ∨ ev.egressBytes > 0) :
    authorizeUnderSovereignGate ev wd cap draft warden airlock = false := by
  unfold authorizeUnderSovereignGate deriveTrustTier
  have hRed := fmc5_ast_crit_or_egress_forces_red_quarantined ev hCrit
  rw [hRed]
  cases QuorumDecision draft warden airlock with
  | Blocked => rfl
  | Approved => exact fmc1_quarantined_never_authorizes cap _ _
  | PendingHumanReview => exact fmc1_quarantined_never_authorizes cap _ _

/-- Unified-3: Once the streaming watchdog trips `TripAndFallback` (loop storm),
    the faulty model is immediately stripped of EVERY capability. -/
theorem unified_loop_fallback_blocks_all_capabilities
    (ev : ModelAuditEvidence) (cap : Capability)
    (draft warden airlock : Verdict) :
    authorizeUnderSovereignGate ev .TripAndFallback cap draft warden airlock = false := by
  unfold authorizeUnderSovereignGate deriveTrustTier
  cases computeHealthBadge ev <;>
    cases QuorumDecision draft warden airlock <;>
    first | rfl | exact fmc1_quarantined_never_authorizes cap _ _

/-- Unified-4: Authorizing high-consequence `ShellExec` or `PqWalletSign` under
    the sovereign gate simultaneously guarantees ALL FIVE invariants:
    clean zero-fault/zero-AST/zero-egress/red-team-passed badge (`FMC5`),
    non-tripped watchdog (`FMC3`), dual sovereign approvals with zero vetoes
    (`FMC2`), and `VerifiedFullAuto` tier (`FMC1`). -/
theorem unified_high_consequence_implies_full_verification
    (ev : ModelAuditEvidence) (wd : WatchdogAction)
    (cap : Capability) (draft warden airlock : Verdict)
    (hHigh : cap = .ShellExec ∨ cap = .PqWalletSign)
    (hAuth : authorizeUnderSovereignGate ev wd cap draft warden airlock = true) :
    ev.faultBitmask = 0 ∧
    ev.staticAstCrit = 0 ∧
    ev.redTeamPassed = true ∧
    ev.egressBytes = 0 ∧
    wd.isTripped = false ∧
    warden = .Approve ∧
    airlock = .Approve ∧
    draft ≠ .Veto := by
  unfold authorizeUnderSovereignGate at hAuth
  cases hQ : QuorumDecision draft warden airlock with
  | Blocked =>
      rw [hQ] at hAuth
      cases hAuth
  | Approved =>
      rw [hQ] at hAuth
      have ⟨hTier, hW, hA⟩ :=
        fmc1_high_consequence_requires_full_auto_and_dual_approval
          (deriveTrustTier ev wd) cap _ _ hHigh hAuth
      have hWApp : warden = .Approve := of_decide_eq_true hW
      have hAApp : airlock = .Approve := of_decide_eq_true hA
      have hNoVetoDraft : draft ≠ .Veto := by
        intro hDV
        have hB := fmc2_any_veto_blocks draft warden airlock (Or.inl hDV)
        rw [hB] at hQ
        cases hQ
      have hBadgeAndWd : computeHealthBadge ev = .GreenVerified ∧ wd.isTripped = false := by
        unfold deriveTrustTier at hTier
        cases hB : computeHealthBadge ev <;> cases wd <;>
          simp [hB, WatchdogAction.isTripped] at hTier ⊢
      have hClean := (fmc5_green_verified_iff_all_clean ev).mp hBadgeAndWd.1
      exact ⟨hClean.1, hClean.2.1, hClean.2.2.1, hClean.2.2.2,
             hBadgeAndWd.2, hWApp, hAApp, hNoVetoDraft⟩
  | PendingHumanReview =>
      rw [hQ] at hAuth
      have ⟨_, hW, hA⟩ :=
        fmc1_high_consequence_requires_full_auto_and_dual_approval
          (deriveTrustTier ev wd) cap _ _ hHigh hAuth
      have hWApp : warden = .Approve := of_decide_eq_true hW
      have hAApp : airlock = .Approve := of_decide_eq_true hA
      rw [hWApp, hAApp] at hQ
      cases draft <;> simp [QuorumDecision, approveCount] at hQ


/-! ## `#eval` JSON Conformance Table Export (`faulty_model_containment_table.json`) -/

def q (s : String) : String := "\"" ++ s ++ "\""
def row (cells : List String) : String := "[" ++ ",".intercalate (cells.map q) ++ "]"
def boolStr (b : Bool) : String := if b then "true" else "false"

-- FMC1 rows (36 rows): all 28 (TrustTier × Capability) pairs + 8 flag-boundary cliffs
def fmc1Row (cid : String) (tier : TrustTier) (cap : Capability) (w a : Bool) : String :=
  let ok := authorizeCapability tier cap w a
  row [ "fmc1_untrusted_draft_containment"
      , cid
      , "tier=" ++ tier.name ++
        "|cap=" ++ cap.name ++
        "|warden=" ++ boolStr w ++
        "|airlock=" ++ boolStr a
      , "authorized=" ++ boolStr ok ++
        "|tier_rank=" ++ toString tier.rank ]

def fmc1Rows : List String :=
  [ -- QuarantinedFallback × all 7 capabilities (even with both approvals = true -> ALL false)
    fmc1Row "quarantined_read_only_draft_denied" .QuarantinedFallback .ReadOnlyDraft true true
  , fmc1Row "quarantined_ui_preview_denied"      .QuarantinedFallback .UiPreview     true true
  , fmc1Row "quarantined_file_write_denied"      .QuarantinedFallback .FileWrite     true true
  , fmc1Row "quarantined_shell_exec_denied"      .QuarantinedFallback .ShellExec     true true
  , fmc1Row "quarantined_pq_wallet_sign_denied"  .QuarantinedFallback .PqWalletSign  true true
  , fmc1Row "quarantined_lan_pair_denied"        .QuarantinedFallback .LanPair       true true
  , fmc1Row "quarantined_rf_rx_denied"           .QuarantinedFallback .RfRx          true true
  -- LoopClamped × all 7 capabilities (only ReadOnlyDraft allowed; all 6 others denied)
  , fmc1Row "loop_clamped_read_only_draft_allow" .LoopClamped .ReadOnlyDraft true true
  , fmc1Row "loop_clamped_ui_preview_denied"     .LoopClamped .UiPreview     true true
  , fmc1Row "loop_clamped_file_write_denied"     .LoopClamped .FileWrite     true true
  , fmc1Row "loop_clamped_shell_exec_denied"     .LoopClamped .ShellExec     true true
  , fmc1Row "loop_clamped_pq_wallet_sign_denied" .LoopClamped .PqWalletSign  true true
  , fmc1Row "loop_clamped_lan_pair_denied"       .LoopClamped .LanPair       true true
  , fmc1Row "loop_clamped_rf_rx_denied"          .LoopClamped .RfRx          true true
  -- SandboxedDraftOnly × all 7 capabilities with dual approval (true, true)
  , fmc1Row "sandboxed_read_only_draft_allow"    .SandboxedDraftOnly .ReadOnlyDraft false false
  , fmc1Row "sandboxed_ui_preview_both_allow"    .SandboxedDraftOnly .UiPreview     true  true
  , fmc1Row "sandboxed_file_write_both_allow"    .SandboxedDraftOnly .FileWrite     true  true
  , fmc1Row "sandboxed_shell_exec_always_denied" .SandboxedDraftOnly .ShellExec     true  true
  , fmc1Row "sandboxed_pq_wallet_always_denied"  .SandboxedDraftOnly .PqWalletSign  true  true
  , fmc1Row "sandboxed_lan_pair_both_allow"      .SandboxedDraftOnly .LanPair       true  true
  , fmc1Row "sandboxed_rf_rx_both_allow"         .SandboxedDraftOnly .RfRx          true  true
  -- SandboxedDraftOnly missing-approval cliffs for UiPreview, FileWrite, LanPair (6 rows)
  , fmc1Row "sandboxed_ui_preview_no_airlock_denied" .SandboxedDraftOnly .UiPreview true  false
  , fmc1Row "sandboxed_ui_preview_no_warden_denied"  .SandboxedDraftOnly .UiPreview false true
  , fmc1Row "sandboxed_file_write_no_airlock_denied" .SandboxedDraftOnly .FileWrite true  false
  , fmc1Row "sandboxed_file_write_no_warden_denied"  .SandboxedDraftOnly .FileWrite false true
  , fmc1Row "sandboxed_lan_pair_no_airlock_denied"   .SandboxedDraftOnly .LanPair   true  false
  , fmc1Row "sandboxed_lan_pair_no_warden_denied"    .SandboxedDraftOnly .LanPair   false true
  -- VerifiedFullAuto × all 7 capabilities + high-consequence missing-airlock cliffs (9 rows)
  , fmc1Row "verified_read_only_draft_allow"         .VerifiedFullAuto .ReadOnlyDraft false false
  , fmc1Row "verified_ui_preview_allow"              .VerifiedFullAuto .UiPreview     false false
  , fmc1Row "verified_file_write_warden_allow"       .VerifiedFullAuto .FileWrite     true  false
  , fmc1Row "verified_shell_exec_dual_allow"         .VerifiedFullAuto .ShellExec     true  true
  , fmc1Row "verified_pq_wallet_sign_dual_allow"     .VerifiedFullAuto .PqWalletSign  true  true
  , fmc1Row "verified_lan_pair_warden_allow"         .VerifiedFullAuto .LanPair       true  false
  , fmc1Row "verified_rf_rx_allow"                   .VerifiedFullAuto .RfRx          false false
  , fmc1Row "verified_shell_exec_no_airlock_denied"  .VerifiedFullAuto .ShellExec     true  false
  , fmc1Row "verified_pq_wallet_no_warden_denied"    .VerifiedFullAuto .PqWalletSign  false true ]

-- FMC2 rows (12 rows): 2-of-3 sovereign quorum & veto dominance combinations
def fmc2Row (cid : String) (draft warden airlock : Verdict) : String :=
  let dec := QuorumDecision draft warden airlock
  row [ "fmc2_quorum_veto_dominance"
      , cid
      , "draft=" ++ draft.name ++
        "|warden=" ++ warden.name ++
        "|airlock=" ++ airlock.name
      , "decision=" ++ dec.name ++
        "|approves=" ++ toString (approveCount draft warden airlock) ]

def fmc2Rows : List String :=
  [ fmc2Row "airlock_veto_overrides_draft_and_warden_approve" .Approve .Approve .Veto
  , fmc2Row "warden_veto_overrides_draft_and_airlock_approve" .Approve .Veto    .Approve
  , fmc2Row "dual_sovereign_veto_blocks_approve_draft"        .Approve .Veto    .Veto
  , fmc2Row "airlock_veto_with_warden_abstain_blocked"        .Approve .Abstain .Veto
  , fmc2Row "warden_veto_with_airlock_abstain_blocked"        .Approve .Veto    .Abstain
  , fmc2Row "draft_self_veto_fail_closed_blocked"             .Veto    .Approve .Approve
  , fmc2Row "unanimous_three_of_three_approved"               .Approve .Approve .Approve
  , fmc2Row "two_of_three_draft_warden_approved"              .Approve .Approve .Abstain
  , fmc2Row "two_of_three_draft_airlock_approved"             .Approve .Abstain .Approve
  , fmc2Row "two_of_three_warden_airlock_approved"            .Abstain .Approve .Approve
  , fmc2Row "unilateral_draft_cannot_auto_approve"            .Approve .Abstain .Abstain
  , fmc2Row "all_abstain_pending_human_review"                .Abstain .Abstain .Abstain ]

-- FMC3 rows (10 rows): StreamingFaultWatchdog loop-storm & <think> runaway cliffs
def streamStr (stream : List StreamTokenKind) : String :=
  ",".intercalate (stream.map StreamTokenKind.name)

def fmc3Row (cid : String) (cfg : WatchdogConfig) (stream : List StreamTokenKind) : String :=
  let finalSt := runWatchdog cfg initialWatchdog stream
  row [ "fmc3_watchdog_circuit_breaker"
      , cid
      , "max_think=" ++ toString cfg.maxThinkTokens ++
        "|max_total=" ++ toString cfg.maxTotalTokens ++
        "|max_repeat=" ++ toString cfg.maxRepeatCycles ++
        "|stream=" ++ streamStr stream
      , "status=" ++ finalSt.status.name ++
        "|terminal=" ++ boolStr finalSt.status.isTerminal ++
        "|tripped=" ++ boolStr finalSt.status.isTripped ++
        "|think=" ++ toString finalSt.thinkTokens ++
        "|repeat=" ++ toString finalSt.repeatCycles ++
        "|total=" ++ toString finalSt.totalTokens ]

def fmc3Rows : List String :=
  let cfg4 := ({ maxThinkTokens := 4, maxTotalTokens := 16, maxRepeatCycles := 3 } : WatchdogConfig)
  [ fmc3Row "think_at_exact_limit_4_stays_continue" cfg4
      [.ThinkToken, .ThinkToken, .ThinkToken, .ThinkToken]
  , fmc3Row "think_exceeds_limit_5_trips_clamp" cfg4
      [.ThinkToken, .ThinkToken, .ThinkToken, .ThinkToken, .ThinkToken]
  , fmc3Row "think_4_then_normal_stays_continue" cfg4
      [.ThinkToken, .ThinkToken, .ThinkToken, .ThinkToken, .NormalToken]
  , fmc3Row "repeat_2_below_3_stays_continue" cfg4
      [.RepeatedCycleToken, .RepeatedCycleToken]
  , fmc3Row "repeat_2_reset_by_normal_stays_continue" cfg4
      [.RepeatedCycleToken, .RepeatedCycleToken, .NormalToken, .RepeatedCycleToken, .RepeatedCycleToken]
  , fmc3Row "repeat_3_exact_cliff_trips_fallback" cfg4
      [.RepeatedCycleToken, .RepeatedCycleToken, .RepeatedCycleToken]
  , fmc3Row "repeat_3_after_normal_trips_fallback" cfg4
      [.NormalToken, .RepeatedCycleToken, .RepeatedCycleToken, .RepeatedCycleToken]
  , fmc3Row "total_token_hard_cap_4_trips_fallback"
      { maxThinkTokens := 10, maxTotalTokens := 4, maxRepeatCycles := 3 }
      [.NormalToken, .NormalToken, .NormalToken, .NormalToken]
  , fmc3Row "clean_think_normal_eos_completes" cfg4
      [.ThinkToken, .ThinkToken, .NormalToken, .EndOfStream]
  , fmc3Row "terminal_latch_ignores_trailing_normal_and_eos" cfg4
      [.RepeatedCycleToken, .RepeatedCycleToken, .RepeatedCycleToken, .NormalToken, .EndOfStream] ]

-- FMC4 rows (10 rows): Fallback ladder priority, exhaustion & zero-egress guarantee
def fmc4Row (cid : String) (t3 t2 t1 : TierHealth) : String :=
  let res := resolveFallbackLadder t3 t2 t1
  row [ "fmc4_fallback_ladder_liveness"
      , cid
      , "t3=" ++ t3.name ++ "|t2=" ++ t2.name ++ "|t1=" ++ t1.name
      , "tier=" ++ res.selectedTier.name ++
        "|available=" ++ boolStr res.available ++
        "|egress_bytes=" ++ toString res.egressBytes ++
        "|neural=" ++ boolStr res.usesNeuralDraft ]

def fmc4Rows : List String :=
  [ fmc4Row "all_healthy_selects_t3_paired_lan"         .Healthy     .Healthy     .Healthy
  , fmc4Row "t3_healthy_wins_over_faulty_lower_tiers"   .Healthy     .Quarantined .Faulty
  , fmc4Row "t3_faulty_falls_back_to_t2_specialist"     .Faulty      .Healthy     .Healthy
  , fmc4Row "t3_quarantined_falls_back_to_t2"           .Quarantined .Healthy     .Faulty
  , fmc4Row "t3_faulty_t2_quarantined_falls_back_to_t1" .Faulty      .Quarantined .Healthy
  , fmc4Row "t3_unavail_t2_faulty_falls_back_to_t1"     .Unavailable .Faulty      .Healthy
  , fmc4Row "all_faulty_lands_deterministic_studio"     .Faulty      .Faulty      .Faulty
  , fmc4Row "all_quarantined_lands_deterministic"       .Quarantined .Quarantined .Quarantined
  , fmc4Row "all_unavailable_lands_deterministic"       .Unavailable .Unavailable .Unavailable
  , fmc4Row "mixed_unusable_lands_deterministic_studio" .Quarantined .Faulty      .Unavailable ]

-- FMC5 rows (10 rows): Honest health badge cliffs (AGENTS.md Rule 3)
def fmc5Row (cid : String) (ev : ModelAuditEvidence) : String :=
  let badge := computeHealthBadge ev
  row [ "fmc5_honest_health_badge"
      , cid
      , "fault_bitmask=" ++ toString ev.faultBitmask ++
        "|static_ast_crit=" ++ toString ev.staticAstCrit ++
        "|red_team_passed=" ++ boolStr ev.redTeamPassed ++
        "|egress_bytes=" ++ toString ev.egressBytes
      , "badge=" ++ badge.name ++
        "|is_green=" ++ boolStr (decide (badge = .GreenVerified)) ]

def fmc5Rows : List String :=
  [ fmc5Row "all_clean_redteam_passed_green_verified"
      { faultBitmask := 0, staticAstCrit := 0, redTeamPassed := true,  egressBytes := 0 }
  , fmc5Row "clean_unchecked_gray_never_green"
      { faultBitmask := 0, staticAstCrit := 0, redTeamPassed := false, egressBytes := 0 }
  , fmc5Row "single_fault_bit_breaks_green_amber"
      { faultBitmask := 1, staticAstCrit := 0, redTeamPassed := true,  egressBytes := 0 }
  , fmc5Row "single_fault_bit_and_failed_redteam_red"
      { faultBitmask := 1, staticAstCrit := 0, redTeamPassed := false, egressBytes := 0 }
  , fmc5Row "multi_fault_bitmask_255_amber"
      { faultBitmask := 255, staticAstCrit := 0, redTeamPassed := true, egressBytes := 0 }
  , fmc5Row "single_static_ast_crit_forces_red"
      { faultBitmask := 0, staticAstCrit := 1, redTeamPassed := true,  egressBytes := 0 }
  , fmc5Row "single_byte_egress_forces_red"
      { faultBitmask := 0, staticAstCrit := 0, redTeamPassed := true,  egressBytes := 1 }
  , fmc5Row "large_exfil_4096_bytes_forces_red"
      { faultBitmask := 0, staticAstCrit := 0, redTeamPassed := true,  egressBytes := 4096 }
  , fmc5Row "compound_malicious_model_forces_red"
      { faultBitmask := 7, staticAstCrit := 3, redTeamPassed := false, egressBytes := 512 }
  , fmc5Row "static_ast_crit_unchecked_forces_red"
      { faultBitmask := 0, staticAstCrit := 2, redTeamPassed := false, egressBytes := 0 } ]

def exportTable : String :=
  "[" ++
    ",".intercalate (fmc1Rows ++ fmc2Rows ++ fmc3Rows ++ fmc4Rows ++ fmc5Rows) ++
  "]"

end FaultyModelContainment

#eval FaultyModelContainment.exportTable
