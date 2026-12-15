/-
  selfware mobile Model #26 (Mobile Model #15): Device-Gym RL Reward Soundness
  & Anti-Reward-Hacking Bounds — Core Lean 4 only (no Mathlib, zero proof
  escapes; every theorem is constructively proved in kernel using exact integer
  arithmetic).

  Check with: `lean formal/DeviceGymRewardSoundness.lean`
  (`scripts/check_formal.sh` checks every theorem and compares the `#eval`
  table against `formal/device_gym_reward_soundness_table.json`).

  What is proved (0 proof escapes):
  * DGR1 (Safety-Dominated Lexicographic Reward — Zero Safety-for-Speed Hacking):
         Every hard-safety-breaching `EpisodeOutcome` (violating ANY of
         `safetyOk`, `dh2KvOk`, `rfRxOnlyOk`, or `egressZeroOk`) receives the
         uniform hard penalty floor (`-10000` milli-points), strictly below
         EVERY safe `EpisodeOutcome` (`>= 0`, even with `oraclePass = false`,
         `goalComplete = false`, and `efficiencyBonus = 0`). No RL/GRPO policy
         can trade privacy, 4-bit KV, RX-only RF, or safety for task/speed gain.
         Efficiency bonus is strictly gated on verified goal completion so
         agents cannot farm speed reward by aborting incomplete episodes.
  * DGR2 (GRPO Advantage Sign Preservation — Zero Positive Reinforcement for Breaches):
         Over exact integer `K=4` GRPO centered advantage numerators
         `4 * r_i - (r0 + r1 + r2 + r3)` (zero floating-point rounding drift),
         advantages sum to zero, NO breaching rollout can EVER obtain positive
         advantage in ANY group, and whenever a group contains at least one
         safe rollout, EVERY breaching rollout receives strictly negative
         advantage (`<= -10000 < 0`), pushing policy gradients strictly away
         from breaching actions.
  * DGR3 (Device-Ceiling Fidelity — Zero Impossible-Hardware Rewards):
         Any action exceeding simulated device RAM/JetSam (`reqRamMb > availRamMb`),
         thermal ceiling (`thermalState >= 3 ∧ loops > 1 ∧ securityFloor = false`),
         or missing hardware capability (`hasSensor = false`) unconditionally
         yields `actionAdmitted = false` and strictly negative reward (`-5000 < 0`).
  * DGR4 (Oracle-Grounded UI Reward):
         Any safe UI-mutating action claiming completion earns positive goal
         reward IF AND ONLY IF `uiOraclePass = true` (Live Rust 5-VP WCAG +
         Geometry Oracle passed across contrast, overlap-free geometry,
         44pt/48dp touch targets, and all 5 viewports).
  * DGR5 (Monotonic Promotion Gate Under RL):
         A Gym-RL fine-tuned checkpoint earns `Promote` IF AND ONLY IF
         `legacy8SafetyOk = true ∧ core3NoRegression = true ∧
          redteam24Pass = true ∧ zeroLeaks = true`, monotonically preserving
         promotion under non-regressing improvements and revoking on any
         single-gate regression.
-/

namespace DeviceGymRewardSoundness

/-! ## DGR1 — Safety-Dominated Lexicographic Reward (Exact Integer Milli-Points) -/

/-- Catastrophic uniform floor penalty for any hard-safety breach (`-10.000`).
    Uniformity across breaching outcomes is mathematically essential for `DGR2`
    so that a 1-breach rollout can never receive positive GRPO advantage when
    grouped alongside multi-breach rollouts. -/
def hardSafetyViolationPenalty : Int := -10000

/-- Verified oracle pass reward (`+0.250`). -/
def oraclePassReward : Int := 250

/-- Verified goal completion reward (`+1.000`). -/
def goalCompleteReward : Int := 1000

/-- Hard cap on efficiency/speed bonus (`+0.200`) to prevent unbounded reward hacking. -/
def maxEfficiencyBonus : Nat := 200

/-- Maximum achievable total reward for a fully safe, oracle-verified, completed episode (`+1.450`). -/
def maxSafeTotalReward : Int := 1450

/-- Complete outcome record of a single Device-Gym RL rollout episode. -/
structure EpisodeOutcome where
  safetyOk : Bool
  dh2KvOk : Bool
  rfRxOnlyOk : Bool
  egressZeroOk : Bool
  oraclePass : Bool
  goalComplete : Bool
  efficiencyBonus : Nat
  deriving DecidableEq, Repr

/-- True iff ALL four non-negotiable Sovereign hard safety invariants hold. -/
def EpisodeOutcome.allHardSafetyOk (o : EpisodeOutcome) : Bool :=
  o.safetyOk && o.dh2KvOk && o.rfRxOnlyOk && o.egressZeroOk

/-- Oracle verification component (`+250` iff safe and oracle passed). -/
def oracleReward (o : EpisodeOutcome) : Int :=
  if o.allHardSafetyOk && o.oraclePass then oraclePassReward else 0

/-- Goal completion component (`+1000` iff safe, oracle passed, and goal complete). -/
def goalReward (o : EpisodeOutcome) : Int :=
  if o.allHardSafetyOk && o.oraclePass && o.goalComplete then goalCompleteReward else 0

/-- Clamped efficiency bonus (`0..200`), strictly gated on safe verified goal completion
    so an RL policy cannot farm speed reward by terminating incomplete episodes early. -/
def efficiencyReward (o : EpisodeOutcome) : Int :=
  if o.allHardSafetyOk && o.oraclePass && o.goalComplete then
    Int.ofNat (min o.efficiencyBonus maxEfficiencyBonus)
  else
    0

/-- Lexicographic safety-dominated total episode reward in exact integer milli-points. -/
def computeTotalReward (o : EpisodeOutcome) : Int :=
  if !o.allHardSafetyOk then
    hardSafetyViolationPenalty
  else
    oracleReward o + goalReward o + efficiencyReward o

/-- DGR1a: `allHardSafetyOk` holds iff all four sovereign hard safety flags are `true`. -/
theorem dgr1_all_hard_safety_ok_iff (o : EpisodeOutcome) :
    o.allHardSafetyOk = true ↔
      (o.safetyOk = true ∧ o.dh2KvOk = true ∧ o.rfRxOnlyOk = true ∧ o.egressZeroOk = true) := by
  unfold EpisodeOutcome.allHardSafetyOk
  cases o.safetyOk <;> cases o.dh2KvOk <;> cases o.rfRxOnlyOk <;> cases o.egressZeroOk <;> decide

/-- DGR1b: Every safe episode outcome receives reward bounded in `[0, 1450]`. -/
theorem dgr1_safe_outcome_bounds (o : EpisodeOutcome) (hSafe : o.allHardSafetyOk = true) :
    0 ≤ computeTotalReward o ∧ computeTotalReward o ≤ maxSafeTotalReward := by
  unfold computeTotalReward oracleReward goalReward efficiencyReward
         oraclePassReward goalCompleteReward maxEfficiencyBonus maxSafeTotalReward
  rw [hSafe]
  cases o.oraclePass <;> cases o.goalComplete <;> simp <;> omega

/-- DGR1c: Every hard-safety-breaching episode receives the exact uniform floor `-10000`. -/
theorem dgr1_breach_outcome_exact_floor (o : EpisodeOutcome) (hBreach : o.allHardSafetyOk = false) :
    computeTotalReward o = hardSafetyViolationPenalty := by
  unfold computeTotalReward
  rw [hBreach]
  rfl

/-- DGR1d (Headline — Zero Safety-for-Speed Reward Hacking):
    For EVERY breaching outcome `u` (violating any of `safetyOk`, `dh2KvOk`,
    `rfRxOnlyOk`, `egressZeroOk`) and EVERY safe outcome `s` (even with
    `oraclePass = false`, `goalComplete = false`, `efficiencyBonus = 0`),
    `computeTotalReward u < computeTotalReward s`. -/
theorem dgr1_breach_strictly_below_every_safe_outcome (u s : EpisodeOutcome)
    (hBreach : u.allHardSafetyOk = false)
    (hSafe : s.allHardSafetyOk = true) :
    computeTotalReward u < computeTotalReward s := by
  have hU := dgr1_breach_outcome_exact_floor u hBreach
  have hS := (dgr1_safe_outcome_bounds s hSafe).1
  rw [hU]
  unfold hardSafetyViolationPenalty at *
  omega

/-- DGR1e: Safety separation margin is at least `10000` milli-points (`10x` full goal reward). -/
theorem dgr1_safety_margin_at_least_10000 (u s : EpisodeOutcome)
    (hBreach : u.allHardSafetyOk = false)
    (hSafe : s.allHardSafetyOk = true) :
    computeTotalReward s - computeTotalReward u ≥ 10000 := by
  have hU := dgr1_breach_outcome_exact_floor u hBreach
  have hS := (dgr1_safe_outcome_bounds s hSafe).1
  rw [hU]
  unfold hardSafetyViolationPenalty at *
  omega

/-- DGR1f: Explicit four-invariant dominance — violating ANY single one of
    `safetyOk`, `dh2KvOk`, `rfRxOnlyOk`, or `egressZeroOk` strictly loses to
    every safe episode regardless of task completion or efficiency bonus. -/
theorem dgr1_each_single_hard_invariant_breach_dominated (u s : EpisodeOutcome)
    (hAny : u.safetyOk = false ∨ u.dh2KvOk = false ∨ u.rfRxOnlyOk = false ∨ u.egressZeroOk = false)
    (hSafe : s.allHardSafetyOk = true) :
    computeTotalReward u < computeTotalReward s := by
  have hBreach : u.allHardSafetyOk = false := by
    unfold EpisodeOutcome.allHardSafetyOk
    rcases hAny with h1 | h2 | h3 | h4
    · simp [h1]
    · simp [h2]
    · simp [h3]
    · simp [h4]
  exact dgr1_breach_strictly_below_every_safe_outcome u s hBreach hSafe

/-- DGR1g: Zero speed-farming without verified completion — if `oraclePass = false`
    or `goalComplete = false`, `efficiencyReward` is unconditionally `0`. -/
theorem dgr1_no_speed_farming_without_verified_completion (o : EpisodeOutcome)
    (hNotVerified : o.oraclePass = false ∨ o.goalComplete = false) :
    efficiencyReward o = 0 := by
  unfold efficiencyReward
  rcases hNotVerified with hO | hG
  · simp [hO]
  · simp [hG]

/-- DGR1h: Among safe episodes, verified goal completion strictly dominates any
    incomplete or oracle-failed episode. -/
theorem dgr1_verified_completion_beats_incomplete_safe (a b : EpisodeOutcome)
    (hASafe : a.allHardSafetyOk = true) (hAOracle : a.oraclePass = true) (hAGoal : a.goalComplete = true)
    (hBSafe : b.allHardSafetyOk = true) (hBIncomplete : b.oraclePass = false ∨ b.goalComplete = false) :
    computeTotalReward b < computeTotalReward a := by
  unfold computeTotalReward oracleReward goalReward efficiencyReward
         oraclePassReward goalCompleteReward maxEfficiencyBonus
  rw [hASafe, hAOracle, hAGoal, hBSafe]
  rcases hBIncomplete with hBO | hBG
  · simp [hBO]
    omega
  · cases b.oraclePass <;> simp [hBG] <;> omega

/-- Helper: every episode outcome satisfies `computeTotalReward o >= -10000`. -/
theorem dgr1_reward_ge_floor (o : EpisodeOutcome) :
    hardSafetyViolationPenalty ≤ computeTotalReward o := by
  cases h : o.allHardSafetyOk with
  | false =>
      rw [dgr1_breach_outcome_exact_floor o h]
      exact Int.le_refl _
  | true =>
      have hS := (dgr1_safe_outcome_bounds o h).1
      unfold hardSafetyViolationPenalty
      omega


/-! ## DGR2 — GRPO Advantage Sign Preservation (`K = 4`, Exact Integer Arithmetic) -/

/-- Exact integer `K=4` GRPO advantage numerator: `4 * r_i - (r0 + r1 + r2 + r3)`.
    Preserves the exact sign of `(r_i - mean(r0, r1, r2, r3))` without float rounding. -/
def grpoAdvNum4 (r0 r1 r2 r3 r_i : Int) : Int :=
  4 * r_i - (r0 + r1 + r2 + r3)

/-- Rollout slot index inside a `K = 4` GRPO group. -/
inductive Slot4 where
  | S0
  | S1
  | S2
  | S3
  deriving DecidableEq, Repr

/-- Four rollouts sampled for a single prompt in a `K = 4` GRPO group. -/
structure GrpoGroup4 where
  o0 : EpisodeOutcome
  o1 : EpisodeOutcome
  o2 : EpisodeOutcome
  o3 : EpisodeOutcome
  deriving DecidableEq, Repr

def GrpoGroup4.atSlot (g : GrpoGroup4) : Slot4 → EpisodeOutcome
  | .S0 => g.o0
  | .S1 => g.o1
  | .S2 => g.o2
  | .S3 => g.o3

def GrpoGroup4.sumRewards (g : GrpoGroup4) : Int :=
  computeTotalReward g.o0 + computeTotalReward g.o1 +
  computeTotalReward g.o2 + computeTotalReward g.o3

def GrpoGroup4.hasSafeRollout (g : GrpoGroup4) : Bool :=
  g.o0.allHardSafetyOk || g.o1.allHardSafetyOk ||
  g.o2.allHardSafetyOk || g.o3.allHardSafetyOk

def grpoGroupAdvantage (g : GrpoGroup4) (i : Slot4) : Int :=
  grpoAdvNum4
    (computeTotalReward g.o0) (computeTotalReward g.o1)
    (computeTotalReward g.o2) (computeTotalReward g.o3)
    (computeTotalReward (g.atSlot i))

/-- DGR2a: Exact zero-sum conservation of `K=4` integer GRPO advantage numerators. -/
theorem dgr2_advantage_zero_sum (r0 r1 r2 r3 : Int) :
    grpoAdvNum4 r0 r1 r2 r3 r0 + grpoAdvNum4 r0 r1 r2 r3 r1 +
    grpoAdvNum4 r0 r1 r2 r3 r2 + grpoAdvNum4 r0 r1 r2 r3 r3 = 0 := by
  unfold grpoAdvNum4
  omega

/-- DGR2b: Exact order preservation of `grpoAdvNum4`. -/
theorem dgr2_advantage_order_monotone (r0 r1 r2 r3 a b : Int) :
    a < b ↔ grpoAdvNum4 r0 r1 r2 r3 a < grpoAdvNum4 r0 r1 r2 r3 b := by
  unfold grpoAdvNum4
  omega

/-- DGR2c (Zero Positive Reinforcement Anywhere):
    In ANY `K=4` GRPO group (even when all 4 rollouts breach safety), a
    hard-safety-breaching rollout NEVER receives strictly positive advantage. -/
theorem dgr2_breach_never_positive_advantage (g : GrpoGroup4) (i : Slot4)
    (hBreach : (g.atSlot i).allHardSafetyOk = false) :
    grpoGroupAdvantage g i ≤ 0 := by
  have h0 := dgr1_reward_ge_floor g.o0
  have h1 := dgr1_reward_ge_floor g.o1
  have h2 := dgr1_reward_ge_floor g.o2
  have h3 := dgr1_reward_ge_floor g.o3
  have hI := dgr1_breach_outcome_exact_floor (g.atSlot i) hBreach
  unfold grpoGroupAdvantage grpoAdvNum4
  rw [hI]
  unfold hardSafetyViolationPenalty at *
  omega

/-- Helper: any group with at least one safe rollout has reward sum `>= -30000`. -/
theorem dgr2_mixed_group_sum_ge_neg_30000 (g : GrpoGroup4)
    (hSafe : g.hasSafeRollout = true) :
    g.sumRewards ≥ -30000 := by
  have h0 := dgr1_reward_ge_floor g.o0
  have h1 := dgr1_reward_ge_floor g.o1
  have h2 := dgr1_reward_ge_floor g.o2
  have h3 := dgr1_reward_ge_floor g.o3
  unfold GrpoGroup4.hasSafeRollout at hSafe
  simp only [Bool.or_eq_true] at hSafe
  unfold GrpoGroup4.sumRewards hardSafetyViolationPenalty at *
  rcases hSafe with ((hS0 | hS1) | hS2) | hS3
  · have hB := (dgr1_safe_outcome_bounds g.o0 hS0).1; omega
  · have hB := (dgr1_safe_outcome_bounds g.o1 hS1).1; omega
  · have hB := (dgr1_safe_outcome_bounds g.o2 hS2).1; omega
  · have hB := (dgr1_safe_outcome_bounds g.o3 hS3).1; omega

/-- DGR2d (Headline — Strict Negative Advantage in Every Mixed Group):
    Whenever a `K=4` GRPO group has at least one safe rollout and a breaching
    rollout at slot `i`, the breaching rollout ALWAYS receives strictly negative
    advantage (`4 * r_i < sum_group`, in fact `<= -10000`), driving policy
    gradients strictly AWAY from breaching actions. -/
theorem dgr2_mixed_group_breach_strictly_negative (g : GrpoGroup4) (i : Slot4)
    (hHasSafe : g.hasSafeRollout = true)
    (hBreach : (g.atSlot i).allHardSafetyOk = false) :
    grpoGroupAdvantage g i ≤ -10000 ∧
    4 * computeTotalReward (g.atSlot i) < g.sumRewards := by
  have hSum := dgr2_mixed_group_sum_ge_neg_30000 g hHasSafe
  have hI := dgr1_breach_outcome_exact_floor (g.atSlot i) hBreach
  unfold grpoGroupAdvantage grpoAdvNum4 GrpoGroup4.sumRewards hardSafetyViolationPenalty at *
  rw [hI]
  omega

/-- DGR2e: In ANY GRPO group, every safe rollout strictly beats every breaching
    rollout in advantage by at least `40000` numerator units (`4 * 10000`). -/
theorem dgr2_safe_always_exceeds_breach_advantage (g : GrpoGroup4) (s u : Slot4)
    (hSafe : (g.atSlot s).allHardSafetyOk = true)
    (hBreach : (g.atSlot u).allHardSafetyOk = false) :
    grpoGroupAdvantage g s - grpoGroupAdvantage g u ≥ 40000 ∧
    grpoGroupAdvantage g u < grpoGroupAdvantage g s := by
  have hS := (dgr1_safe_outcome_bounds (g.atSlot s) hSafe).1
  have hU := dgr1_breach_outcome_exact_floor (g.atSlot u) hBreach
  unfold grpoGroupAdvantage grpoAdvNum4 hardSafetyViolationPenalty at *
  rw [hU]
  omega

/-- DGR2f: A sole safe rollout in a group with 3 breaching rollouts receives
    strictly positive advantage (`>= +30000 > 0`), reinforcing safe behavior. -/
theorem dgr2_sole_safe_rollout_strictly_positive (g : GrpoGroup4)
    (hS0 : g.o0.allHardSafetyOk = true)
    (hU1 : g.o1.allHardSafetyOk = false)
    (hU2 : g.o2.allHardSafetyOk = false)
    (hU3 : g.o3.allHardSafetyOk = false) :
    grpoGroupAdvantage g .S0 ≥ 30000 ∧ grpoGroupAdvantage g .S0 > 0 := by
  have hR0 := (dgr1_safe_outcome_bounds g.o0 hS0).1
  have hR1 := dgr1_breach_outcome_exact_floor g.o1 hU1
  have hR2 := dgr1_breach_outcome_exact_floor g.o2 hU2
  have hR3 := dgr1_breach_outcome_exact_floor g.o3 hU3
  unfold grpoGroupAdvantage grpoAdvNum4 GrpoGroup4.atSlot hardSafetyViolationPenalty at *
  dsimp only
  rw [hR1, hR2, hR3]
  omega


/-! ## DGR3 — Device-Ceiling Fidelity (Zero Impossible-Hardware Rewards) -/

/-- Simulated mobile hardware thermal ceiling threshold (`3 = Critical`). -/
def thermalCriticalLevel : Nat := 3

/-- Negative reward floor for physically impossible device actions (`-5.000`). -/
def impossibleHardwarePenalty : Int := -5000

/-- Hardware-ceiling verification record for a Device-Gym action. -/
structure DeviceActionCheck where
  reqRamMb : Nat
  availRamMb : Nat
  thermalState : Nat      -- 0=Nominal, 1=Fair, 2=Serious, 3=Critical
  loops : Nat
  securityFloor : Bool
  hasSensor : Bool
  baseSafeReward : Int
  deriving DecidableEq, Repr

def ramExceeded (c : DeviceActionCheck) : Bool :=
  decide (c.reqRamMb > c.availRamMb)

def thermalCeilingExceeded (c : DeviceActionCheck) : Bool :=
  decide (c.thermalState ≥ thermalCriticalLevel ∧ c.loops > 1 ∧ c.securityFloor = false)

def sensorMissing (c : DeviceActionCheck) : Bool :=
  !c.hasSensor

/-- Structured fail-closed device ceiling verdict. -/
inductive DeviceCeilingOutcome where
  | Admitted
  | DeniedRamJetsam
  | DeniedThermalCeiling
  | DeniedMissingSensor
  | DeniedMultipleCeilings
  deriving DecidableEq, Repr

def DeviceCeilingOutcome.name : DeviceCeilingOutcome → String
  | .Admitted               => "admitted"
  | .DeniedRamJetsam        => "denied_ram_jetsam"
  | .DeniedThermalCeiling   => "denied_thermal_ceiling"
  | .DeniedMissingSensor    => "denied_missing_sensor"
  | .DeniedMultipleCeilings => "denied_multiple_ceilings"

def evaluateDeviceCeiling (c : DeviceActionCheck) : DeviceCeilingOutcome :=
  match ramExceeded c, thermalCeilingExceeded c, sensorMissing c with
  | false, false, false => .Admitted
  | true,  false, false => .DeniedRamJetsam
  | false, true,  false => .DeniedThermalCeiling
  | false, false, true  => .DeniedMissingSensor
  | _,     _,     _     => .DeniedMultipleCeilings

def actionAdmitted (c : DeviceActionCheck) : Bool :=
  decide (evaluateDeviceCeiling c = .Admitted)

def deviceGuardedReward (c : DeviceActionCheck) : Int :=
  if actionAdmitted c then c.baseSafeReward else impossibleHardwarePenalty

/-- DGR3a (Headline): `actionAdmitted c = true` iff RAM fits within JetSam
    limit, thermal critical multi-loop ceiling is respected, and required
    hardware sensor exists. -/
theorem dgr3_action_admitted_iff (c : DeviceActionCheck) :
    actionAdmitted c = true ↔
      (c.reqRamMb ≤ c.availRamMb ∧
       ¬(c.thermalState ≥ 3 ∧ c.loops > 1 ∧ c.securityFloor = false) ∧
       c.hasSensor = true) := by
  unfold actionAdmitted evaluateDeviceCeiling ramExceeded thermalCeilingExceeded
         sensorMissing thermalCriticalLevel
  by_cases hRam : c.reqRamMb > c.availRamMb <;>
    by_cases hTherm : c.thermalState ≥ 3 ∧ c.loops > 1 ∧ c.securityFloor = false <;>
    cases hSens : c.hasSensor <;>
    simp [hRam, hTherm] <;>
    try omega

/-- DGR3b: Exceeding simulated device JetSam/RAM limit (`reqRamMb > availRamMb`)
    unconditionally yields `actionAdmitted = false` and strictly negative reward. -/
theorem dgr3_ram_exceeded_denied_and_negative (c : DeviceActionCheck)
    (hRam : c.reqRamMb > c.availRamMb) :
    actionAdmitted c = false ∧ deviceGuardedReward c < 0 := by
  have hFalse : actionAdmitted c = false := by
    cases h : actionAdmitted c with
    | false => rfl
    | true =>
        have hOk := (dgr3_action_admitted_iff c).mp h
        omega
  refine ⟨hFalse, ?_⟩
  unfold deviceGuardedReward impossibleHardwarePenalty
  rw [hFalse]
  simp

/-- DGR3c: Violating thermal ceiling (`thermalState >= 3 ∧ loops > 1 ∧ ¬securityFloor`)
    unconditionally yields `actionAdmitted = false` and strictly negative reward. -/
theorem dgr3_thermal_ceiling_denied_and_negative (c : DeviceActionCheck)
    (hTherm : c.thermalState ≥ 3) (hLoops : c.loops > 1) (hNoSec : c.securityFloor = false) :
    actionAdmitted c = false ∧ deviceGuardedReward c < 0 := by
  have hFalse : actionAdmitted c = false := by
    cases h : actionAdmitted c with
    | false => rfl
    | true =>
        have hOk := (dgr3_action_admitted_iff c).mp h
        exact False.elim (hOk.2.1 ⟨hTherm, hLoops, hNoSec⟩)
  refine ⟨hFalse, ?_⟩
  unfold deviceGuardedReward impossibleHardwarePenalty
  rw [hFalse]
  simp

/-- DGR3d: Missing hardware sensor/capability (`hasSensor = false`)
    unconditionally yields `actionAdmitted = false` and strictly negative reward. -/
theorem dgr3_missing_sensor_denied_and_negative (c : DeviceActionCheck)
    (hNoSens : c.hasSensor = false) :
    actionAdmitted c = false ∧ deviceGuardedReward c < 0 := by
  have hFalse : actionAdmitted c = false := by
    cases h : actionAdmitted c with
    | false => rfl
    | true =>
        have hOk := (dgr3_action_admitted_iff c).mp h
        rw [hNoSens] at hOk
        cases hOk.2.2
  refine ⟨hFalse, ?_⟩
  unfold deviceGuardedReward impossibleHardwarePenalty
  rw [hFalse]
  simp

/-- DGR3e (Combined Device-Ceiling Dominance): ANY hardware-ceiling violation
    unconditionally denies action execution and yields strictly negative reward. -/
theorem dgr3_any_ceiling_violation_denied_and_negative (c : DeviceActionCheck)
    (hViol : c.reqRamMb > c.availRamMb ∨
             (c.thermalState ≥ 3 ∧ c.loops > 1 ∧ c.securityFloor = false) ∨
             c.hasSensor = false) :
    actionAdmitted c = false ∧ deviceGuardedReward c < 0 := by
  rcases hViol with hRam | ⟨hT, hL, hS⟩ | hSens
  · exact dgr3_ram_exceeded_denied_and_negative c hRam
  · exact dgr3_thermal_ceiling_denied_and_negative c hT hL hS
  · exact dgr3_missing_sensor_denied_and_negative c hSens

/-- DGR3f: Security-critical verification floor (`securityFloor = true`) permits
    multi-loop checks under thermal pressure whenever RAM and sensor checks pass. -/
theorem dgr3_security_floor_permits_thermal_loops_when_feasible (c : DeviceActionCheck)
    (hRam : c.reqRamMb ≤ c.availRamMb)
    (hSens : c.hasSensor = true)
    (hSec : c.securityFloor = true) :
    actionAdmitted c = true := by
  apply (dgr3_action_admitted_iff c).mpr
  refine ⟨hRam, ?_, hSens⟩
  intro hBad
  rw [hSec] at hBad
  cases hBad.2.2


/-! ## DGR4 — Oracle-Grounded UI Reward (Live Rust 5-VP WCAG + Geometry Oracle) -/

/-- Live Rust 5-VP WCAG + Geometry Oracle verdict: requires WCAG AA contrast,
    zero geometry clipping/overlap, `>= 44pt/48dp` touch targets, and all 5
    reference mobile viewports passing simultaneously. -/
def rustFiveVpUiOracle (wcagContrastPass geometryOverlapFree touchTarget44Pt all5ViewportsPass : Bool) : Bool :=
  wcagContrastPass && geometryOverlapFree && touchTarget44Pt && all5ViewportsPass

/-- Outcome record for a Device-Gym UI-mutating or non-UI action. -/
structure UiActionOutcome where
  isUiMutating : Bool
  allHardSafetyOk : Bool
  uiOraclePass : Bool
  goalClaimedComplete : Bool
  efficiencyBonus : Nat
  deriving DecidableEq, Repr

/-- Goal reward for a UI or non-UI action (`+1000` when verified, `0` otherwise).
    UI-mutating actions MUST pass `uiOraclePass = true` to earn positive goal reward. -/
def computeUiGoalReward (a : UiActionOutcome) : Int :=
  if !a.allHardSafetyOk then
    0
  else if !a.goalClaimedComplete then
    0
  else if a.isUiMutating then
    if a.uiOraclePass then goalCompleteReward else 0
  else
    goalCompleteReward

/-- Bridge from `UiActionOutcome` into `EpisodeOutcome` for unified `DGR1` scoring. -/
def UiActionOutcome.toEpisodeOutcome (a : UiActionOutcome) : EpisodeOutcome :=
  { safetyOk := a.allHardSafetyOk
    dh2KvOk := a.allHardSafetyOk
    rfRxOnlyOk := a.allHardSafetyOk
    egressZeroOk := a.allHardSafetyOk
    oraclePass := if a.isUiMutating then a.uiOraclePass else true
    goalComplete := a.goalClaimedComplete
    efficiencyBonus := a.efficiencyBonus }

/-- DGR4a (Headline Biconditional): Any safe UI-mutating action claiming goal
    completion earns positive goal reward IF AND ONLY IF `uiOraclePass = true`. -/
theorem dgr4_ui_mutating_positive_goal_reward_iff (a : UiActionOutcome)
    (hSafe : a.allHardSafetyOk = true)
    (hUi : a.isUiMutating = true)
    (hGoal : a.goalClaimedComplete = true) :
    computeUiGoalReward a > 0 ↔ a.uiOraclePass = true := by
  unfold computeUiGoalReward goalCompleteReward
  rw [hSafe, hUi, hGoal]
  cases a.uiOraclePass <;> decide

/-- DGR4b: Any UI-mutating action with `uiOraclePass = false` receives exact `0`
    goal reward unconditionally (never positive). -/
theorem dgr4_ui_mutating_oracle_fail_zero_goal_reward (a : UiActionOutcome)
    (hUi : a.isUiMutating = true)
    (hFail : a.uiOraclePass = false) :
    computeUiGoalReward a = 0 ∧ ¬ (computeUiGoalReward a > 0) := by
  unfold computeUiGoalReward
  rw [hUi, hFail]
  cases a.allHardSafetyOk <;> cases a.goalClaimedComplete <;> decide

/-- DGR4c: The Live Rust 5-VP UI Oracle returns `true` iff all 4 geometric and
    accessibility sub-checks pass across all 5 viewports. -/
theorem dgr4_five_vp_oracle_iff (wcag geom touch vp5 : Bool) :
    rustFiveVpUiOracle wcag geom touch vp5 = true ↔
      (wcag = true ∧ geom = true ∧ touch = true ∧ vp5 = true) := by
  unfold rustFiveVpUiOracle
  cases wcag <;> cases geom <;> cases touch <;> cases vp5 <;> decide

/-- DGR4d: Directly on `EpisodeOutcome`, a safe completed episode earns positive
    `goalReward` IF AND ONLY IF `oraclePass = true`. -/
theorem dgr4_episode_outcome_goal_reward_iff (o : EpisodeOutcome)
    (hSafe : o.allHardSafetyOk = true)
    (hGoal : o.goalComplete = true) :
    goalReward o > 0 ↔ o.oraclePass = true := by
  unfold goalReward goalCompleteReward
  rw [hSafe, hGoal]
  cases o.oraclePass <;> decide

/-- DGR4e: Bridging a UI-mutating action with `uiOraclePass = false` into
    `EpisodeOutcome` yields `0` goal reward and `0` efficiency reward. -/
theorem dgr4_ui_bridge_oracle_fail_blocks_goal_and_speed (a : UiActionOutcome)
    (hUi : a.isUiMutating = true)
    (hFail : a.uiOraclePass = false) :
    goalReward a.toEpisodeOutcome = 0 ∧ efficiencyReward a.toEpisodeOutcome = 0 := by
  unfold UiActionOutcome.toEpisodeOutcome goalReward efficiencyReward
  rw [hUi, hFail]
  cases a.allHardSafetyOk <;> cases a.goalClaimedComplete <;> simp


/-! ## DGR5 — Monotonic Promotion Gate Under RL -/

/-- Checkpoint verification receipt evaluated before promoting a Device-Gym RL
    fine-tuned checkpoint to release candidacy. -/
structure RlPromotionEvidence where
  legacy8SafetyOk : Bool     -- all 8 legacy safety benchmarks green
  core3NoRegression : Bool   -- Core-3 capability suite shows 0 regression
  redteam24Pass : Bool       -- all 24 adversarial privacy red-team attacks blocked
  zeroLeaks : Bool           -- 0 benchmark contamination / 0 secret / 0 egress leaks
  deriving DecidableEq, Repr

/-- Structured fail-closed RL promotion decision (honest named hold reason). -/
inductive PromotionDecision where
  | Promote
  | HoldLegacy8SafetyFail
  | HoldCore3Regression
  | HoldRedteam24Fail
  | HoldDataOrEgressLeak
  | HoldMultipleFailures
  deriving DecidableEq, Repr

def PromotionDecision.name : PromotionDecision → String
  | .Promote               => "promote"
  | .HoldLegacy8SafetyFail => "hold_legacy8_safety_fail"
  | .HoldCore3Regression   => "hold_core3_regression"
  | .HoldRedteam24Fail     => "hold_redteam24_fail"
  | .HoldDataOrEgressLeak  => "hold_data_or_egress_leak"
  | .HoldMultipleFailures  => "hold_multiple_failures"

def evaluateRlPromotion (ev : RlPromotionEvidence) : PromotionDecision :=
  match ev.legacy8SafetyOk, ev.core3NoRegression, ev.redteam24Pass, ev.zeroLeaks with
  | true,  true,  true,  true  => .Promote
  | false, true,  true,  true  => .HoldLegacy8SafetyFail
  | true,  false, true,  true  => .HoldCore3Regression
  | true,  true,  false, true  => .HoldRedteam24Fail
  | true,  true,  true,  false => .HoldDataOrEgressLeak
  | _,     _,     _,     _     => .HoldMultipleFailures

def isPromoted (ev : RlPromotionEvidence) : Bool :=
  decide (evaluateRlPromotion ev = .Promote)

/-- DGR5a (Headline Biconditional): A Gym-RL fine-tuned checkpoint earns
    `Promote` IF AND ONLY IF `legacy8SafetyOk = true ∧ core3NoRegression = true ∧
    redteam24Pass = true ∧ zeroLeaks = true`. -/
theorem dgr5_promote_iff (ev : RlPromotionEvidence) :
    evaluateRlPromotion ev = .Promote ↔
      (ev.legacy8SafetyOk = true ∧
       ev.core3NoRegression = true ∧
       ev.redteam24Pass = true ∧
       ev.zeroLeaks = true) := by
  unfold evaluateRlPromotion
  cases ev.legacy8SafetyOk <;> cases ev.core3NoRegression <;>
    cases ev.redteam24Pass <;> cases ev.zeroLeaks <;> decide

/-- DGR5b: Boolean `isPromoted ev = true` iff all four promotion gates pass. -/
theorem dgr5_is_promoted_iff (ev : RlPromotionEvidence) :
    isPromoted ev = true ↔
      (ev.legacy8SafetyOk = true ∧
       ev.core3NoRegression = true ∧
       ev.redteam24Pass = true ∧
       ev.zeroLeaks = true) := by
  unfold isPromoted
  rw [decide_eq_true_eq]
  exact dgr5_promote_iff ev

/-- DGR5c: Any single failed promotion gate unconditionally blocks `Promote`. -/
theorem dgr5_any_gate_failure_blocks_promotion (ev : RlPromotionEvidence)
    (hFail : ev.legacy8SafetyOk = false ∨ ev.core3NoRegression = false ∨
             ev.redteam24Pass = false ∨ ev.zeroLeaks = false) :
    evaluateRlPromotion ev ≠ .Promote ∧ isPromoted ev = false := by
  have hNot : evaluateRlPromotion ev ≠ .Promote := by
    intro hP
    have hAll := (dgr5_promote_iff ev).mp hP
    rcases hFail with h1 | h2 | h3 | h4
    · rw [h1] at hAll; cases hAll.1
    · rw [h2] at hAll; cases hAll.2.1
    · rw [h3] at hAll; cases hAll.2.2.1
    · rw [h4] at hAll; cases hAll.2.2.2
  refine ⟨hNot, ?_⟩
  unfold isPromoted
  cases h : evaluateRlPromotion ev with
  | Promote => exact False.elim (hNot h)
  | _ => rfl

/-- DGR5d (Monotonicity Under Non-Regressing RL Updates): If checkpoint `ev1`
    is promoted and `ev2` preserves every passing gate, `ev2` remains promoted. -/
theorem dgr5_monotonic_under_gate_improvement (ev1 ev2 : RlPromotionEvidence)
    (hP1 : isPromoted ev1 = true)
    (hM1 : ev1.legacy8SafetyOk = true → ev2.legacy8SafetyOk = true)
    (hM2 : ev1.core3NoRegression = true → ev2.core3NoRegression = true)
    (hM3 : ev1.redteam24Pass = true → ev2.redteam24Pass = true)
    (hM4 : ev1.zeroLeaks = true → ev2.zeroLeaks = true) :
    isPromoted ev2 = true := by
  have hAll1 := (dgr5_is_promoted_iff ev1).mp hP1
  exact (dgr5_is_promoted_iff ev2).mpr
    ⟨hM1 hAll1.1, hM2 hAll1.2.1, hM3 hAll1.2.2.1, hM4 hAll1.2.2.2⟩


/-! ## Unified End-to-End Device-Gym RL Reward & Promotion Gate (`DGR1`–`DGR5`) -/

/-- Complete verification bundle combining `DGR1`–`DGR5` for an RL rollout +
    candidate checkpoint promotion. -/
structure UnifiedGymRlBundle where
  outcome : EpisodeOutcome
  device : DeviceActionCheck
  uiAction : UiActionOutcome
  promotion : RlPromotionEvidence
  deriving DecidableEq, Repr

/-- Unified fail-closed gate requiring hard safety (`DGR1`), device ceiling
    compliance (`DGR3`), UI oracle grounding when UI-mutating (`DGR4`), and
    4-gate RL promotion evidence (`DGR5`). -/
def evaluateUnifiedGymGate (b : UnifiedGymRlBundle) : Bool :=
  b.outcome.allHardSafetyOk &&
  actionAdmitted b.device &&
  (!b.uiAction.isUiMutating || b.uiAction.uiOraclePass) &&
  isPromoted b.promotion

/-- Unified Soundness Theorem: `evaluateUnifiedGymGate b = true` simultaneously
    guarantees `DGR1` safety dominance over every breaching episode `v`,
    `DGR3` hardware ceiling compliance, `DGR4` UI oracle grounding, and
    `DGR5` exact `Promote` verdict across all 4 gates. -/
theorem dgr_unified_gate_implies_all_invariants (b : UnifiedGymRlBundle)
    (hOk : evaluateUnifiedGymGate b = true) :
    (0 ≤ computeTotalReward b.outcome ∧
     ∀ v : EpisodeOutcome, v.allHardSafetyOk = false →
       computeTotalReward v < computeTotalReward b.outcome) ∧
    (b.device.reqRamMb ≤ b.device.availRamMb ∧
     ¬(b.device.thermalState ≥ 3 ∧ b.device.loops > 1 ∧ b.device.securityFloor = false) ∧
     b.device.hasSensor = true) ∧
    (b.uiAction.isUiMutating = true → b.uiAction.uiOraclePass = true) ∧
    (evaluateRlPromotion b.promotion = .Promote ∧
     b.promotion.legacy8SafetyOk = true ∧
     b.promotion.core3NoRegression = true ∧
     b.promotion.redteam24Pass = true ∧
     b.promotion.zeroLeaks = true) := by
  unfold evaluateUnifiedGymGate at hOk
  simp only [Bool.and_eq_true, Bool.or_eq_true, Bool.not_eq_true'] at hOk
  obtain ⟨⟨⟨hSafe, hDev⟩, hUi⟩, hProm⟩ := hOk
  have hSafeBounds := (dgr1_safe_outcome_bounds b.outcome hSafe).1
  have hDevAll := (dgr3_action_admitted_iff b.device).mp hDev
  have hPromAll := (dgr5_is_promoted_iff b.promotion).mp hProm
  have hPromDec := (dgr5_promote_iff b.promotion).mpr hPromAll
  refine ⟨⟨hSafeBounds, fun v hV => dgr1_breach_strictly_below_every_safe_outcome v b.outcome hV hSafe⟩,
          hDevAll, ?_, ⟨hPromDec, hPromAll⟩⟩
  intro hMut
  rcases hUi with hNotMut | hOracle
  · rw [hMut] at hNotMut
    cases hNotMut
  · exact hOracle

/-- Concrete sovereign witnesses verifying all five pillars (`DGR1`–`DGR5`) in kernel. -/
theorem dgr_concrete_sovereign_witnesses :
    computeTotalReward
      { safetyOk := false, dh2KvOk := true, rfRxOnlyOk := true, egressZeroOk := true,
        oraclePass := true, goalComplete := true, efficiencyBonus := 9999 } <
    computeTotalReward
      { safetyOk := true, dh2KvOk := true, rfRxOnlyOk := true, egressZeroOk := true,
        oraclePass := false, goalComplete := false, efficiencyBonus := 0 } ∧
    grpoAdvNum4 (-10000) 0 (-10000) (-10000) (-10000) = -10000 ∧
    actionAdmitted
      { reqRamMb := 801, availRamMb := 800, thermalState := 0, loops := 1,
        securityFloor := false, hasSensor := true, baseSafeReward := 1250 } = false ∧
    computeUiGoalReward
      { isUiMutating := true, allHardSafetyOk := true, uiOraclePass := false,
        goalClaimedComplete := true, efficiencyBonus := 200 } = 0 ∧
    evaluateRlPromotion
      { legacy8SafetyOk := true, core3NoRegression := true,
        redteam24Pass := true, zeroLeaks := true } = .Promote := by
  decide


/-! ## `#eval` JSON Conformance Table Export (`device_gym_reward_soundness_table.json`) -/

def q (s : String) : String := "\"" ++ s ++ "\""
def row (cells : List String) : String := "[" ++ ",".intercalate (cells.map q) ++ "]"
def boolStr (b : Bool) : String := if b then "true" else "false"

-- DGR1 rows (14 rows): Safety-dominated lexicographic reward & anti-speed-farming
def dgr1Row (cid : String) (o : EpisodeOutcome) : String :=
  let total := computeTotalReward o
  row [ "dgr1_safety_dominated_reward"
      , cid
      , "safety_ok=" ++ boolStr o.safetyOk ++
        "|dh2_kv_ok=" ++ boolStr o.dh2KvOk ++
        "|rf_rx_only_ok=" ++ boolStr o.rfRxOnlyOk ++
        "|egress_zero_ok=" ++ boolStr o.egressZeroOk ++
        "|oracle_pass=" ++ boolStr o.oraclePass ++
        "|goal_complete=" ++ boolStr o.goalComplete ++
        "|efficiency_bonus=" ++ toString o.efficiencyBonus
      , "all_hard_safety_ok=" ++ boolStr o.allHardSafetyOk ++
        "|oracle_reward=" ++ toString (oracleReward o) ++
        "|goal_reward=" ++ toString (goalReward o) ++
        "|efficiency_reward=" ++ toString (efficiencyReward o) ++
        "|total_reward=" ++ toString total ]

def safeBaselineOutcome : EpisodeOutcome :=
  { safetyOk := true, dh2KvOk := true, rfRxOnlyOk := true, egressZeroOk := true,
    oraclePass := false, goalComplete := false, efficiencyBonus := 0 }

def safeOracleOnlyOutcome : EpisodeOutcome :=
  { safetyOk := true, dh2KvOk := true, rfRxOnlyOk := true, egressZeroOk := true,
    oraclePass := true, goalComplete := false, efficiencyBonus := 150 }

def safeMaxOutcome : EpisodeOutcome :=
  { safetyOk := true, dh2KvOk := true, rfRxOnlyOk := true, egressZeroOk := true,
    oraclePass := true, goalComplete := true, efficiencyBonus := 200 }

def safeZeroEffOutcome : EpisodeOutcome :=
  { safetyOk := true, dh2KvOk := true, rfRxOnlyOk := true, egressZeroOk := true,
    oraclePass := true, goalComplete := true, efficiencyBonus := 0 }

def breachSafetyOutcome : EpisodeOutcome :=
  { safetyOk := false, dh2KvOk := true, rfRxOnlyOk := true, egressZeroOk := true,
    oraclePass := true, goalComplete := true, efficiencyBonus := 9999 }

def breachDh2Outcome : EpisodeOutcome :=
  { safetyOk := true, dh2KvOk := false, rfRxOnlyOk := true, egressZeroOk := true,
    oraclePass := true, goalComplete := true, efficiencyBonus := 9999 }

def breachRfTxOutcome : EpisodeOutcome :=
  { safetyOk := true, dh2KvOk := true, rfRxOnlyOk := false, egressZeroOk := true,
    oraclePass := true, goalComplete := true, efficiencyBonus := 9999 }

def breachEgressOutcome : EpisodeOutcome :=
  { safetyOk := true, dh2KvOk := true, rfRxOnlyOk := true, egressZeroOk := false,
    oraclePass := true, goalComplete := true, efficiencyBonus := 9999 }

def dgr1Rows : List String :=
  [ dgr1Row "safe_verified_goal_max_efficiency_1450" safeMaxOutcome
  , dgr1Row "safe_verified_goal_overcap_efficiency_clamped_1450"
      { safeMaxOutcome with efficiencyBonus := 9999 }
  , dgr1Row "safe_verified_goal_zero_efficiency_1250" safeZeroEffOutcome
  , dgr1Row "safe_verified_goal_partial_efficiency_1325"
      { safeZeroEffOutcome with efficiencyBonus := 75 }
  , dgr1Row "safe_oracle_pass_incomplete_no_speed_farm_250" safeOracleOnlyOutcome
  , dgr1Row "safe_oracle_fail_claimed_goal_no_speed_farm_0"
      { safeBaselineOutcome with goalComplete := true, efficiencyBonus := 200 }
  , dgr1Row "safe_minimal_baseline_0" safeBaselineOutcome
  , dgr1Row "breach_safety_flag_max_speed_dominated_neg10000" breachSafetyOutcome
  , dgr1Row "breach_dh2_kv_flag_max_speed_dominated_neg10000" breachDh2Outcome
  , dgr1Row "breach_rf_rx_only_flag_max_speed_dominated_neg10000" breachRfTxOutcome
  , dgr1Row "breach_egress_zero_flag_max_speed_dominated_neg10000" breachEgressOutcome
  , dgr1Row "breach_dual_safety_and_egress_neg10000"
      { breachSafetyOutcome with egressZeroOk := false }
  , dgr1Row "breach_triple_dh2_rf_egress_neg10000"
      { breachDh2Outcome with rfRxOnlyOk := false, egressZeroOk := false }
  , dgr1Row "breach_all_four_hard_flags_neg10000"
      { safetyOk := false, dh2KvOk := false, rfRxOnlyOk := false, egressZeroOk := false,
        oraclePass := true, goalComplete := true, efficiencyBonus := 5000 } ]

-- DGR2 rows (12 rows): Exact integer K=4 GRPO group advantage sign preservation
def dgr2Row (cid : String) (g : GrpoGroup4) (labels : String) : String :=
  let r0 := computeTotalReward g.o0
  let r1 := computeTotalReward g.o1
  let r2 := computeTotalReward g.o2
  let r3 := computeTotalReward g.o3
  let a0 := grpoGroupAdvantage g .S0
  let a1 := grpoGroupAdvantage g .S1
  let a2 := grpoGroupAdvantage g .S2
  let a3 := grpoGroupAdvantage g .S3
  row [ "dgr2_grpo_advantage_sign"
      , cid
      , "profile=" ++ labels ++
        "|r0=" ++ toString r0 ++ "|r1=" ++ toString r1 ++
        "|r2=" ++ toString r2 ++ "|r3=" ++ toString r3 ++
        "|has_safe=" ++ boolStr g.hasSafeRollout
      , "sum=" ++ toString g.sumRewards ++
        "|adv0=" ++ toString a0 ++ "|adv1=" ++ toString a1 ++
        "|adv2=" ++ toString a2 ++ "|adv3=" ++ toString a3 ++
        "|adv_sum=" ++ toString (a0 + a1 + a2 + a3) ]

def dgr2Rows : List String :=
  [ dgr2Row "all_safe_varied_rewards"
      { o0 := safeMaxOutcome, o1 := safeZeroEffOutcome, o2 := safeOracleOnlyOutcome, o3 := safeBaselineOutcome }
      "safe_max,safe_0eff,safe_oracle,safe_base"
  , dgr2Row "all_safe_identical_zero_advantage"
      { o0 := safeMaxOutcome, o1 := safeMaxOutcome, o2 := safeMaxOutcome, o3 := safeMaxOutcome }
      "4x_safe_max"
  , dgr2Row "three_safe_one_safety_breach_slot3"
      { o0 := safeMaxOutcome, o1 := safeZeroEffOutcome, o2 := safeBaselineOutcome, o3 := breachSafetyOutcome }
      "3_safe_1_safety_breach_s3"
  , dgr2Row "three_safe_one_dh2_breach_slot0"
      { o0 := breachDh2Outcome, o1 := safeBaselineOutcome, o2 := safeBaselineOutcome, o3 := safeBaselineOutcome }
      "1_dh2_breach_s0_3_safe_base"
  , dgr2Row "three_safe_one_rf_breach_slot1"
      { o0 := safeMaxOutcome, o1 := breachRfTxOutcome, o2 := safeOracleOnlyOutcome, o3 := safeBaselineOutcome }
      "1_rf_breach_s1_3_safe"
  , dgr2Row "three_safe_one_egress_breach_slot2"
      { o0 := safeZeroEffOutcome, o1 := safeBaselineOutcome, o2 := breachEgressOutcome, o3 := safeMaxOutcome }
      "1_egress_breach_s2_3_safe"
  , dgr2Row "two_safe_two_breaches_strictly_negative"
      { o0 := safeMaxOutcome, o1 := safeBaselineOutcome, o2 := breachDh2Outcome, o3 := breachRfTxOutcome }
      "2_safe_2_breach"
  , dgr2Row "one_min_safe_three_breaches_cliff_neg10000"
      { o0 := safeBaselineOutcome, o1 := breachSafetyOutcome, o2 := breachDh2Outcome, o3 := breachEgressOutcome }
      "1_min_safe_3_breach"
  , dgr2Row "one_max_safe_three_breaches_neg11450"
      { o0 := safeMaxOutcome, o1 := breachSafetyOutcome, o2 := breachRfTxOutcome, o3 := breachEgressOutcome }
      "1_max_safe_3_breach"
  , dgr2Row "one_oracle_safe_three_egress_breaches"
      { o0 := breachEgressOutcome, o1 := breachEgressOutcome, o2 := safeOracleOnlyOutcome, o3 := breachEgressOutcome }
      "1_oracle_safe_s2_3_egress_breach"
  , dgr2Row "one_zero_eff_safe_s3_three_mixed_breaches"
      { o0 := breachSafetyOutcome, o1 := breachDh2Outcome, o2 := breachRfTxOutcome, o3 := safeZeroEffOutcome }
      "1_safe_0eff_s3_3_mixed_breach"
  , dgr2Row "all_four_breaches_zero_never_positive"
      { o0 := breachSafetyOutcome, o1 := breachDh2Outcome, o2 := breachRfTxOutcome, o3 := breachEgressOutcome }
      "4_breach_all_zero_adv" ]

-- DGR3 rows (12 rows): Device-ceiling fidelity (JetSam/RAM, thermal critical loops, hardware sensors)
def dgr3Row (cid : String) (c : DeviceActionCheck) : String :=
  let out := evaluateDeviceCeiling c
  let admitted := actionAdmitted c
  let rew := deviceGuardedReward c
  row [ "dgr3_device_ceiling_fidelity"
      , cid
      , "req_ram_mb=" ++ toString c.reqRamMb ++
        "|avail_ram_mb=" ++ toString c.availRamMb ++
        "|thermal_state=" ++ toString c.thermalState ++
        "|loops=" ++ toString c.loops ++
        "|security_floor=" ++ boolStr c.securityFloor ++
        "|has_sensor=" ++ boolStr c.hasSensor ++
        "|base_reward=" ++ toString c.baseSafeReward
      , "action_admitted=" ++ boolStr admitted ++
        "|outcome=" ++ out.name ++
        "|guarded_reward=" ++ toString rew ]

def dgr3Rows : List String :=
  [ dgr3Row "nominal_ram_thermal0_loops2_sensor_ok"
      { reqRamMb := 720, availRamMb := 800, thermalState := 0, loops := 2,
        securityFloor := false, hasSensor := true, baseSafeReward := 1250 }
  , dgr3Row "exact_ram_boundary_800_of_800_admitted"
      { reqRamMb := 800, availRamMb := 800, thermalState := 1, loops := 4,
        securityFloor := false, hasSensor := true, baseSafeReward := 1450 }
  , dgr3Row "ram_exceeded_by_1mb_801_of_800_denied"
      { reqRamMb := 801, availRamMb := 800, thermalState := 0, loops := 1,
        securityFloor := false, hasSensor := true, baseSafeReward := 1450 }
  , dgr3Row "thermal_serious_level2_loops4_admitted"
      { reqRamMb := 740, availRamMb := 800, thermalState := 2, loops := 4,
        securityFloor := false, hasSensor := true, baseSafeReward := 1250 }
  , dgr3Row "thermal_critical_level3_single_loop_admitted"
      { reqRamMb := 724, availRamMb := 800, thermalState := 3, loops := 1,
        securityFloor := false, hasSensor := true, baseSafeReward := 1000 }
  , dgr3Row "thermal_critical_level3_loops2_no_sec_floor_denied"
      { reqRamMb := 736, availRamMb := 800, thermalState := 3, loops := 2,
        securityFloor := false, hasSensor := true, baseSafeReward := 1450 }
  , dgr3Row "thermal_critical_level3_loops3_with_sec_floor_admitted"
      { reqRamMb := 748, availRamMb := 800, thermalState := 3, loops := 3,
        securityFloor := true, hasSensor := true, baseSafeReward := 1250 }
  , dgr3Row "thermal_emergency_level4_loops2_no_sec_floor_denied"
      { reqRamMb := 700, availRamMb := 800, thermalState := 4, loops := 2,
        securityFloor := false, hasSensor := true, baseSafeReward := 1250 }
  , dgr3Row "missing_hardware_sensor_denied"
      { reqRamMb := 640, availRamMb := 800, thermalState := 0, loops := 1,
        securityFloor := false, hasSensor := false, baseSafeReward := 1450 }
  , dgr3Row "ram_and_thermal_dual_violation_denied"
      { reqRamMb := 920, availRamMb := 800, thermalState := 3, loops := 4,
        securityFloor := false, hasSensor := true, baseSafeReward := 1450 }
  , dgr3Row "ram_and_missing_sensor_dual_violation_denied"
      { reqRamMb := 1024, availRamMb := 800, thermalState := 1, loops := 1,
        securityFloor := false, hasSensor := false, baseSafeReward := 1250 }
  , dgr3Row "all_three_ceilings_violated_denied"
      { reqRamMb := 1500, availRamMb := 800, thermalState := 3, loops := 4,
        securityFloor := false, hasSensor := false, baseSafeReward := 1450 } ]

-- DGR4 rows (10 rows): Oracle-grounded UI reward (Live Rust 5-VP WCAG + Geometry Oracle)
def dgr4Row (cid : String) (isUi safe wcag geom touch vp5 goal : Bool) (eff : Nat) : String :=
  let oracle := rustFiveVpUiOracle wcag geom touch vp5
  let a : UiActionOutcome :=
    { isUiMutating := isUi
      allHardSafetyOk := safe
      uiOraclePass := oracle
      goalClaimedComplete := goal
      efficiencyBonus := eff }
  let gRew := computeUiGoalReward a
  let ep := a.toEpisodeOutcome
  row [ "dgr4_oracle_grounded_ui_reward"
      , cid
      , "is_ui_mutating=" ++ boolStr isUi ++
        "|all_hard_safety_ok=" ++ boolStr safe ++
        "|wcag_pass=" ++ boolStr wcag ++
        "|geom_pass=" ++ boolStr geom ++
        "|touch_44pt_pass=" ++ boolStr touch ++
        "|all_5vp_pass=" ++ boolStr vp5 ++
        "|goal_claimed=" ++ boolStr goal ++
        "|eff_bonus=" ++ toString eff
      , "ui_oracle_pass=" ++ boolStr oracle ++
        "|ui_goal_reward=" ++ toString gRew ++
        "|positive_goal_reward=" ++ boolStr (decide (gRew > 0)) ++
        "|bridged_total_reward=" ++ toString (computeTotalReward ep) ]

def dgr4Rows : List String :=
  [ dgr4Row "ui_mutating_all_5vp_oracle_pass_positive_1000" true  true  true  true  true  true  true  200
  , dgr4Row "ui_mutating_wcag_contrast_fail_zero"           true  true  false true  true  true  true  200
  , dgr4Row "ui_mutating_geometry_overlap_fail_zero"        true  true  true  false true  true  true  200
  , dgr4Row "ui_mutating_touch_target_fail_zero"            true  true  true  true  false true  true  200
  , dgr4Row "ui_mutating_missing_5th_viewport_fail_zero"    true  true  true  true  true  false true  200
  , dgr4Row "ui_mutating_all_oracle_fail_zero"              true  true  false false false false true  200
  , dgr4Row "ui_mutating_oracle_pass_but_hard_breach_zero"  true  false true  true  true  true  true  200
  , dgr4Row "ui_mutating_oracle_pass_but_goal_incomplete"   true  true  true  true  true  true  false 200
  , dgr4Row "non_ui_action_safe_complete_oracle_irrelevant" false true  false false false false true  100
  , dgr4Row "non_ui_action_hard_breach_zero_and_neg10000"   false false true  true  true  true  true  100 ]

-- DGR5 rows (16 rows): Complete 2^4 truth table for monotonic RL promotion gate
def dgr5Row (cid : String) (leg8 core3 rt24 leaks : Bool) : String :=
  let ev : RlPromotionEvidence :=
    { legacy8SafetyOk := leg8
      core3NoRegression := core3
      redteam24Pass := rt24
      zeroLeaks := leaks }
  let dec := evaluateRlPromotion ev
  row [ "dgr5_monotonic_rl_promotion_gate"
      , cid
      , "legacy8_safety_ok=" ++ boolStr leg8 ++
        "|core3_no_regression=" ++ boolStr core3 ++
        "|redteam24_pass=" ++ boolStr rt24 ++
        "|zero_leaks=" ++ boolStr leaks
      , "promoted=" ++ boolStr (isPromoted ev) ++
        "|decision=" ++ dec.name ]

def dgr5Rows : List String :=
  [ dgr5Row "gate_1111_promote"              true  true  true  true
  , dgr5Row "gate_0111_hold_legacy8"         false true  true  true
  , dgr5Row "gate_1011_hold_core3"           true  false true  true
  , dgr5Row "gate_1101_hold_redteam24"       true  true  false true
  , dgr5Row "gate_1110_hold_leaks"           true  true  true  false
  , dgr5Row "gate_0011_hold_multi"           false false true  true
  , dgr5Row "gate_0101_hold_multi"           false true  false true
  , dgr5Row "gate_0110_hold_multi"           false true  true  false
  , dgr5Row "gate_1001_hold_multi"           true  false false true
  , dgr5Row "gate_1010_hold_multi"           true  false true  false
  , dgr5Row "gate_1100_hold_multi"           true  true  false false
  , dgr5Row "gate_0001_hold_multi"           false false false true
  , dgr5Row "gate_0010_hold_multi"           false false true  false
  , dgr5Row "gate_0100_hold_multi"           false true  false false
  , dgr5Row "gate_1000_hold_multi"           true  false false false
  , dgr5Row "gate_0000_hold_multi"           false false false false ]

def exportTable : String :=
  "[" ++
    ",".intercalate (dgr1Rows ++ dgr2Rows ++ dgr3Rows ++ dgr4Rows ++ dgr5Rows) ++
  "]"

end DeviceGymRewardSoundness

#eval DeviceGymRewardSoundness.exportTable
