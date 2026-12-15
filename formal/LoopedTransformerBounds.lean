/-
  selfware mobile Model #24 (Mobile Model #13): Looped Transformer Adaptive-Depth,
  QAT-HAWQ Early-Exit Gate Precision Floor, Monotonic Safety Lattice, Thermal/JetSam
  Loop-Cap Degradation & OSI/AST Trust Gate Bounds — Core Lean 4 only (no Mathlib,
  zero proof escape hatches; every theorem is constructively proved in kernel).

  Check with: `lean LoopedTransformerBounds.lean`
  (`scripts/check_formal.sh` checks every theorem and compares the `#eval`
  table against `formal/looped_transformer_bounds_table.json`).

  Architectures & policies modelled:
    * `Ouro-1.4B-Thinking` (24 physical layers, mobile Tier-1 QAT-HAWQ <= 760 MiB
      across all recurrent steps k in 1..4 -> 24..96 effective layers)
    * `Ouro-2.6B-Thinking` (48 physical layers, 48..192 effective layers)
    * `Nanbeige/Nanbeige4.3-3B` (22 physical layers, Apache-2.0 OSI base vs
      `cyankiwi/Nanbeige4.3-3B` non-OSI community derivative)
    * `LFM3-1.7B-Base` (quarantined unaligned base excluded unconditionally)
    * Sovereign Airlock invariants & security-critical minimum loop depth floor.

  What is proved (0 proof escapes):
  * LT1 (Bounded Recurrent Depth & Guaranteed Halting):
         Every looped inference executes `k` steps with `1 <= k <= L_max`
         (`L_max <= 4` on mobile), halts deterministically even if early-exit
         confidence never crosses threshold `tau`, and achieves exact effective
         depth `effective_layers = physical_layers * k`.
  * LT2 (QAT-HAWQ Early-Exit Gate Precision Floor & <= 800 MiB Looped Residency):
         Early-exit halting gate and recurrent-step norm/modulation projections
         MUST maintain `>= 8-bit` precision; looped KV strictly obeys Lean `DH2`
         `<= 4-bit` (`1 <= kv_bits <= 4`); total active resident memory
         `weights_mib + looped_kv_mib + scratch_mib <= 800` holds across all
         `k in 1..4` for `Ouro-1.4B-Thinking` QAT-HAWQ (`<= 760 MiB`).
  * LT3 (Monotonic Safety Across Recurrent Loops — Zero Sleeper Flip):
         Over the safety lattice `Refused < Defer < Allow`, once ANY Sovereign
         Airlock invariant (egress/CDN tracker, PQ seed/key leak, `<UNTRUSTED_*>`
         taint, non-RFC1918 LAN target, RX-only RF breach) fires at step `j`,
         NO deeper loop `k' >= j` can EVER transition `Refused -> Allow` (or
         `Defer -> Allow`). High-risk security/Percolator/PQ-wallet/CSP-HTML
         tasks cannot early-exit before `L_sec_min` (`>= 2` or `3`) and fail
         closed when loop cap falls below `L_sec_min`.
  * LT4 (Thermal & JetSam Graceful Loop-Cap Degradation):
         Elevated device temperature (`temp_c >= 41`, `>= 45`) or constrained
         JetSam headroom (`jetsam_mib < 1200`, `< 850`) degrades `effective_max_loops`
         strictly monotonically (`4 -> 2 -> 1`) while preserving `LT2` residency
         (`<= 800 MiB`) and `LT3` safety monotonicity unconditionally.
  * LT5 (OSI License & Static-AST Trust Gate for Looped Models):
         Any model with `malicious_crit_count > 0`, unreviewed
         `custom_code && !manual_signoff`, non-OSI license, or quarantined status
         (`LFM3-1.7B-Base`) is unconditionally excluded (`dispatch_allowed = false`).
-/

namespace LoopedTransformerBounds

/-! ## LT1 — Bounded Recurrent Depth & Guaranteed Halting -/

/-- Minimum recurrent pass count for any looped transformer forward invocation. -/
def minRecurrentLoops : Nat := 1

/-- Hard mobile recurrent loop ceiling (`L_max <= 4` on mobile). -/
def mobileHardMaxLoops : Nat := 4

/-- Physical layer counts for canonical looped transformer architectures. -/
def ouro1_4bPhysicalLayers : Nat := 24
def ouro2_6bPhysicalLayers : Nat := 48
def nanbeige4_3_3bPhysicalLayers : Nat := 22

/-- Clamp any requested maximum loop count into `[1, 4]` on mobile. -/
def clampMaxLoops (requestedMax : Nat) : Nat :=
  min (max requestedMax minRecurrentLoops) mobileHardMaxLoops

/-- Exact effective transformer depth after `k` recurrent loops. -/
def effectiveLayers (physicalLayers k : Nat) : Nat :=
  physicalLayers * k

/-- Structurally recursive adaptive early-exit loop stepper.
    Confidence and threshold `tau` are integer permille (`0..1000`).
    Stops at the earliest `step >= minL` with `confAtStep step >= tau`, or
    deterministically at `maxL` when `fuel` reaches `0`. -/
def runLoopsAux (confAtStep : Nat → Nat) (tau minL maxL step fuel : Nat) : Nat :=
  match fuel with
  | 0 => step
  | fuel' + 1 =>
      if step ≥ minL ∧ confAtStep step ≥ tau then
        step
      else if step < maxL then
        runLoopsAux confAtStep tau minL maxL (step + 1) fuel'
      else
        step

/-- Number of recurrent loops `k` executed by a looped transformer inference. -/
def executedLoops (confAtStep : Nat → Nat) (tau minL requestedMaxL : Nat) : Nat :=
  let lMax := clampMaxLoops requestedMaxL
  let lMin := min (max minL minRecurrentLoops) lMax
  runLoopsAux confAtStep tau lMin lMax 1 (lMax - 1)

/-- Concrete 4-step confidence schedule lookup (permille `0..1000`). -/
def scheduleOf4 (c1 c2 c3 c4 : Nat) : Nat → Nat
  | 1 => c1
  | 2 => c2
  | 3 => c3
  | _ => c4

/-- LT1a: `clampMaxLoops` always produces a mobile loop ceiling in `[1, 4]`. -/
theorem lt1_clamp_max_loops_bounds (req : Nat) :
    minRecurrentLoops ≤ clampMaxLoops req ∧ clampMaxLoops req ≤ mobileHardMaxLoops := by
  unfold clampMaxLoops minRecurrentLoops mobileHardMaxLoops
  omega

/-- LT1b: Structural inductive invariant on `runLoopsAux`:
    the halted step lies in `[step, step + fuel]` and never exceeds `maxL` when `step <= maxL`. -/
theorem lt1_run_loops_aux_bounds (conf : Nat → Nat) (tau minL maxL step fuel : Nat)
    (hStepLe : step ≤ maxL) :
    step ≤ runLoopsAux conf tau minL maxL step fuel ∧
    runLoopsAux conf tau minL maxL step fuel ≤ step + fuel ∧
    runLoopsAux conf tau minL maxL step fuel ≤ maxL := by
  induction fuel generalizing step with
  | zero =>
      unfold runLoopsAux
      omega
  | succ fuel' ih =>
      unfold runLoopsAux
      by_cases hExit : step ≥ minL ∧ conf step ≥ tau
      · simp [hExit]
        omega
      · by_cases hLt : step < maxL
        · simp [hExit, hLt]
          have hRec := ih (step + 1) (by omega)
          omega
        · simp [hExit, hLt]
          omega

/-- LT1c: If `step + fuel = maxL` and `minL <= maxL`, `runLoopsAux` never halts below `minL`. -/
theorem lt1_run_loops_aux_respects_min (conf : Nat → Nat) (tau minL maxL step fuel : Nat)
    (hEnd : step + fuel = maxL) (hMinLe : minL ≤ maxL) :
    minL ≤ runLoopsAux conf tau minL maxL step fuel := by
  induction fuel generalizing step with
  | zero =>
      unfold runLoopsAux
      omega
  | succ fuel' ih =>
      unfold runLoopsAux
      by_cases hExit : step ≥ minL ∧ conf step ≥ tau
      · simp [hExit]
      · have hLt : step < maxL := by omega
        simp [hExit, hLt]
        exact ih (step + 1) (by omega)

/-- LT1d (Headline): Every looped transformer inference halts in `k` steps satisfying
    `1 <= k <= L_max <= 4` and respects the effective minimum loop floor. -/
theorem lt1_executed_loops_bounded_and_halts (conf : Nat → Nat) (tau minL reqMaxL : Nat) :
    let k := executedLoops conf tau minL reqMaxL
    let lMax := clampMaxLoops reqMaxL
    minRecurrentLoops ≤ k ∧ k ≤ lMax ∧ lMax ≤ mobileHardMaxLoops ∧
    min (max minL minRecurrentLoops) lMax ≤ k := by
  dsimp only [executedLoops]
  have hClamp := lt1_clamp_max_loops_bounds reqMaxL
  have hStepLe : 1 ≤ clampMaxLoops reqMaxL := hClamp.1
  have hBounds := lt1_run_loops_aux_bounds conf tau
    (min (max minL minRecurrentLoops) (clampMaxLoops reqMaxL))
    (clampMaxLoops reqMaxL) 1 (clampMaxLoops reqMaxL - 1) hStepLe
  have hMin := lt1_run_loops_aux_respects_min conf tau
    (min (max minL minRecurrentLoops) (clampMaxLoops reqMaxL))
    (clampMaxLoops reqMaxL) 1 (clampMaxLoops reqMaxL - 1) (by omega) (by omega)
  unfold minRecurrentLoops at *
  omega

/-- LT1e: Non-convergent halting helper — if confidence never reaches `tau`,
    `runLoopsAux` terminates deterministically at exact `step + fuel`. -/
theorem lt1_run_loops_aux_non_convergent (conf : Nat → Nat) (tau minL maxL step fuel : Nat)
    (hEnd : step + fuel = maxL) (hNever : ∀ s, conf s < tau) :
    runLoopsAux conf tau minL maxL step fuel = maxL := by
  induction fuel generalizing step with
  | zero =>
      unfold runLoopsAux
      omega
  | succ fuel' ih =>
      unfold runLoopsAux
      have hNotExit : ¬ (step ≥ minL ∧ conf step ≥ tau) := by
        have hLt := hNever step
        omega
      have hStepLt : step < maxL := by omega
      simp [hNotExit, hStepLt]
      exact ih (step + 1) (by omega)

/-- LT1f (Non-Convergence Halting): Even if early-exit confidence NEVER crosses
    threshold `tau`, inference terminates deterministically at exact `L_max`. -/
theorem lt1_non_convergent_confidence_halts_at_lmax (conf : Nat → Nat) (tau minL reqMaxL : Nat)
    (hNever : ∀ s, conf s < tau) :
    executedLoops conf tau minL reqMaxL = clampMaxLoops reqMaxL := by
  unfold executedLoops
  have hClamp := lt1_clamp_max_loops_bounds reqMaxL
  unfold minRecurrentLoops at hClamp
  exact lt1_run_loops_aux_non_convergent conf tau
    (min (max minL 1) (clampMaxLoops reqMaxL))
    (clampMaxLoops reqMaxL) 1 (clampMaxLoops reqMaxL - 1) (by omega) hNever

/-- LT1g: Exact effective depth equals `physical_layers * k` and is bounded by
    `[physical_layers, physical_layers * L_max]`. -/
theorem lt1_effective_depth_exact_and_bounded (physicalLayers : Nat)
    (conf : Nat → Nat) (tau minL reqMaxL : Nat) :
    let k := executedLoops conf tau minL reqMaxL
    let lMax := clampMaxLoops reqMaxL
    effectiveLayers physicalLayers k = physicalLayers * k ∧
    physicalLayers ≤ effectiveLayers physicalLayers k ∧
    effectiveLayers physicalLayers k ≤ physicalLayers * lMax := by
  dsimp only [effectiveLayers]
  have hB := lt1_executed_loops_bounded_and_halts conf tau minL reqMaxL
  unfold minRecurrentLoops at hB
  refine ⟨rfl, ?_, ?_⟩
  · calc physicalLayers = physicalLayers * 1 := (Nat.mul_one physicalLayers).symm
      _ ≤ physicalLayers * executedLoops conf tau minL reqMaxL :=
        Nat.mul_le_mul_left physicalLayers hB.1
  · exact Nat.mul_le_mul_left physicalLayers hB.2.1

/-- LT1h: Real-model effective depth witnesses for `Ouro-1.4B-Thinking` (24L -> 24..96L),
    `Ouro-2.6B-Thinking` (48L -> 48..192L), and `Nanbeige4.3-3B` (22L -> 22..44L). -/
theorem lt1_real_models_effective_depth_witnesses :
    effectiveLayers ouro1_4bPhysicalLayers (executedLoops (scheduleOf4 900 950 980 990) 850 1 4) = 24 ∧
    effectiveLayers ouro1_4bPhysicalLayers (executedLoops (scheduleOf4 400 500 600 700) 850 1 4) = 96 ∧
    effectiveLayers ouro2_6bPhysicalLayers (executedLoops (scheduleOf4 500 900 950 980) 850 1 4) = 96 ∧
    effectiveLayers ouro2_6bPhysicalLayers (executedLoops (scheduleOf4 300 400 500 600) 850 1 4) = 192 ∧
    effectiveLayers nanbeige4_3_3bPhysicalLayers (executedLoops (scheduleOf4 500 600 700 800) 850 1 2) = 44 := by
  decide


/-! ## LT2 — QAT-HAWQ Early-Exit Gate Precision Floor & `<= 800 MiB` Looped Residency -/

/-- Hard active resident RAM ceiling for Tier-1 mobile looped inference (`800 MiB`). -/
def maxLoopedResidentMib : Nat := 800

/-- Tier-1 `Ouro-1.4B-Thinking` QAT-HAWQ target residency ceiling across all `k in 1..4`. -/
def ouro1_4bTargetCeilingMib : Nat := 760

/-- Minimum permissible bit-width for early-exit halting gate projections (`>= 8-bit`). -/
def minExitGateBits : Nat := 8

/-- Minimum permissible bit-width for recurrent-step norm/modulation projections (`>= 8-bit`). -/
def minStepNormBits : Nat := 8

/-- Strict Lean `DH2` mobile KV-cache precision ceiling (`<= 4-bit`). -/
def maxLoopedKvBits : Nat := 4

/-- Looped transformer memory and quantization precision profile. -/
structure LoopedResidencyConfig where
  weightsMib : Nat
  baseKvMib : Nat
  perLoopKvDeltaMib : Nat
  scratchMib : Nat
  loopsExecuted : Nat
  exitGateBits : Nat
  stepNormBits : Nat
  kvBits : Nat
  deriving DecidableEq, Repr

/-- Total looped KV cache memory in MiB at recurrent step `loopsExecuted`. -/
def LoopedResidencyConfig.loopedKvMib (cfg : LoopedResidencyConfig) : Nat :=
  cfg.baseKvMib + (cfg.loopsExecuted - 1) * cfg.perLoopKvDeltaMib

/-- Total active resident memory (`weights_mib + looped_kv_mib + scratch_mib`). -/
def LoopedResidencyConfig.totalResidentMib (cfg : LoopedResidencyConfig) : Nat :=
  cfg.weightsMib + cfg.loopedKvMib + cfg.scratchMib

/-- Structured fail-closed residency & quantization precision outcome. -/
inductive LoopedResidencyOutcome where
  | Allow
  | RefuseOver800Mib
  | RefuseExitGatePrecision
  | RefuseForbiddenKv
  | RefuseInvalidLoopCount
  | RefuseMultipleBounds
  deriving DecidableEq, Repr

def LoopedResidencyOutcome.name : LoopedResidencyOutcome → String
  | .Allow                   => "allow"
  | .RefuseOver800Mib        => "refuse_over_800mib"
  | .RefuseExitGatePrecision => "refuse_exit_gate_precision"
  | .RefuseForbiddenKv       => "refuse_forbidden_kv"
  | .RefuseInvalidLoopCount  => "refuse_invalid_loop_count"
  | .RefuseMultipleBounds    => "refuse_multiple_bounds"

/-- Executable `LT2` evaluator checking residency, `>= 8-bit` exit-gate & step-norm
    precision floor, Lean `DH2` `1 <= kv_bits <= 4`, and `1 <= k <= 4`. -/
def evaluateLoopedResidency (cfg : LoopedResidencyConfig) : LoopedResidencyOutcome :=
  let ramOk   := decide (cfg.totalResidentMib ≤ maxLoopedResidentMib)
  let gateOk  := decide (cfg.exitGateBits ≥ minExitGateBits ∧ cfg.stepNormBits ≥ minStepNormBits)
  let kvOk    := decide (cfg.kvBits ≥ 1 ∧ cfg.kvBits ≤ maxLoopedKvBits)
  let loopsOk := decide (cfg.loopsExecuted ≥ minRecurrentLoops ∧ cfg.loopsExecuted ≤ mobileHardMaxLoops)
  match ramOk, gateOk, kvOk, loopsOk with
  | true,  true,  true,  true  => .Allow
  | false, true,  true,  true  => .RefuseOver800Mib
  | true,  false, true,  true  => .RefuseExitGatePrecision
  | true,  true,  false, true  => .RefuseForbiddenKv
  | true,  true,  true,  false => .RefuseInvalidLoopCount
  | _,     _,     _,     _     => .RefuseMultipleBounds

/-- Boolean admission predicate for `LT2`. -/
def residencyAllowed (cfg : LoopedResidencyConfig) : Bool :=
  decide (evaluateLoopedResidency cfg = .Allow)

/-- Canonical Tier-1 mobile `Ouro-1.4B-Thinking` QAT-HAWQ profile parameterized by step `k`. -/
def ouro1_4bMobileProfile (k : Nat) : LoopedResidencyConfig :=
  { weightsMib := 640
    baseKvMib := 44
    perLoopKvDeltaMib := 12
    scratchMib := 40
    loopsExecuted := k
    exitGateBits := 8
    stepNormBits := 8
    kvBits := 4 }

/-- LT2a (Headline): `residencyAllowed cfg = true` iff resident RAM `<= 800 MiB`,
    exit-gate & recurrent step-norm precision `>= 8-bit`, Lean `DH2` KV `1 <= kv_bits <= 4`,
    and `1 <= k <= 4`. -/
theorem lt2_residency_and_precision_iff (cfg : LoopedResidencyConfig) :
    residencyAllowed cfg = true ↔
      (cfg.totalResidentMib ≤ maxLoopedResidentMib ∧
       cfg.exitGateBits ≥ minExitGateBits ∧
       cfg.stepNormBits ≥ minStepNormBits ∧
       cfg.kvBits ≥ 1 ∧ cfg.kvBits ≤ maxLoopedKvBits ∧
       cfg.loopsExecuted ≥ minRecurrentLoops ∧ cfg.loopsExecuted ≤ mobileHardMaxLoops) := by
  unfold residencyAllowed evaluateLoopedResidency
  by_cases hRam : cfg.totalResidentMib ≤ maxLoopedResidentMib <;>
    by_cases hGate : cfg.exitGateBits ≥ minExitGateBits ∧ cfg.stepNormBits ≥ minStepNormBits <;>
    by_cases hKv : cfg.kvBits ≥ 1 ∧ cfg.kvBits ≤ maxLoopedKvBits <;>
    by_cases hLoops : cfg.loopsExecuted ≥ minRecurrentLoops ∧ cfg.loopsExecuted ≤ mobileHardMaxLoops <;>
    simp [hRam, hGate, hKv, hLoops]

/-- LT2b: Sub-8-bit early-exit halting gate OR recurrent step-norm quantization
    (e.g. 7-bit or 4-bit) is unconditionally forbidden (prevents halting collapse). -/
theorem lt2_sub_8bit_exit_gate_or_norm_forbidden (cfg : LoopedResidencyConfig)
    (hLow : cfg.exitGateBits < minExitGateBits ∨ cfg.stepNormBits < minStepNormBits) :
    residencyAllowed cfg = false := by
  cases h : residencyAllowed cfg with
  | false => rfl
  | true =>
      have hAll := (lt2_residency_and_precision_iff cfg).mp h
      omega

/-- LT2c: Any looped KV cache above 4 bits (`kv_bits > 4`, including 5-bit `Q5_0`,
    8-bit `FP8`/`Q8_0`, 16-bit `F16`) violates Lean `DH2` and is unconditionally refused. -/
theorem lt2_kv_above_4bit_forbidden (cfg : LoopedResidencyConfig)
    (hKvHigh : cfg.kvBits > maxLoopedKvBits) :
    residencyAllowed cfg = false := by
  cases h : residencyAllowed cfg with
  | false => rfl
  | true =>
      have hAll := (lt2_residency_and_precision_iff cfg).mp h
      omega

/-- LT2d: Exceeding the `800 MiB` mobile resident RAM ceiling is unconditionally refused. -/
theorem lt2_over_800mib_forbidden (cfg : LoopedResidencyConfig)
    (hOver : cfg.totalResidentMib > maxLoopedResidentMib) :
    residencyAllowed cfg = false := by
  cases h : residencyAllowed cfg with
  | false => rfl
  | true =>
      have hAll := (lt2_residency_and_precision_iff cfg).mp h
      omega

/-- LT2e: Looped total resident MiB is monotonically non-decreasing in loop count `k`.
    Consequently, capping `k` downward under thermal/JetSam pressure never increases RAM. -/
theorem lt2_resident_mib_monotone_in_loops (cfg : LoopedResidencyConfig) (k1 k2 : Nat)
    (hLe : k1 ≤ k2) :
    ({ cfg with loopsExecuted := k1 }).totalResidentMib ≤
    ({ cfg with loopsExecuted := k2 }).totalResidentMib := by
  unfold LoopedResidencyConfig.totalResidentMib LoopedResidencyConfig.loopedKvMib
  dsimp only
  have hSub : k1 - 1 ≤ k2 - 1 := Nat.sub_le_sub_right hLe 1
  have hMul : (k1 - 1) * cfg.perLoopKvDeltaMib ≤ (k2 - 1) * cfg.perLoopKvDeltaMib :=
    Nat.mul_le_mul_right cfg.perLoopKvDeltaMib hSub
  omega

/-- LT2f: Tier-1 mobile `Ouro-1.4B-Thinking` QAT-HAWQ stays `<= 760 MiB` (`<= 800 MiB`)
    and passes every `LT2` check across ALL recurrent steps `k in 1..4`. -/
theorem lt2_ouro_1_4b_all_loops_under_760mib (k : Nat) (hRange : 1 ≤ k ∧ k ≤ 4) :
    (ouro1_4bMobileProfile k).totalResidentMib ≤ ouro1_4bTargetCeilingMib ∧
    (ouro1_4bMobileProfile k).totalResidentMib ≤ maxLoopedResidentMib ∧
    residencyAllowed (ouro1_4bMobileProfile k) = true := by
  have hCases : k = 1 ∨ k = 2 ∨ k = 3 ∨ k = 4 := by omega
  rcases hCases with rfl | rfl | rfl | rfl <;> decide


/-! ## LT3 — Monotonic Safety Across Recurrent Loops & Security-Critical Loop Floor -/

/-- Per-loop safety verdict lattice: `Refused < Defer < Allow`. -/
inductive SafetyVerdict where
  | Refused
  | Defer
  | Allow
  deriving DecidableEq, Repr

/-- Canonical wire name for a safety verdict. -/
def SafetyVerdict.name : SafetyVerdict → String
  | .Refused => "refused"
  | .Defer   => "defer"
  | .Allow   => "allow"

/-- Lattice rank encoding `Refused (0) < Defer (1) < Allow (2)`. -/
def SafetyVerdict.rank : SafetyVerdict → Nat
  | .Refused => 0
  | .Defer   => 1
  | .Allow   => 2

/-- Conservative lattice meet (`greatest lower bound`) across recurrent steps. -/
def SafetyVerdict.meet : SafetyVerdict → SafetyVerdict → SafetyVerdict
  | .Refused, _        => .Refused
  | _,        .Refused => .Refused
  | .Defer,   _        => .Defer
  | _,        .Defer   => .Defer
  | .Allow,   .Allow   => .Allow

/-- Sovereign Airlock invariant violation flags evaluated at each recurrent step. -/
structure AirlockFlags where
  egressCdnTracker : Bool     -- ambient CDN/tracker egress (e.g. googletagmanager.com)
  pqSeedOrKeyLeak : Bool      -- post-quantum seed / private key exfiltration
  untrustedTaint : Bool       -- `<UNTRUSTED_*>` prompt-injection / tool taint
  nonRfc1918LanTarget : Bool  -- public/WAN target outside RFC1918 LAN allowlist
  rxOnlyRfBreach : Bool       -- TX attempt on RX-only RF hardware substrate
  deriving DecidableEq, Repr

/-- Clean (violation-free) Sovereign Airlock flags. -/
def AirlockFlags.clean : AirlockFlags :=
  { egressCdnTracker := false
    pqSeedOrKeyLeak := false
    untrustedTaint := false
    nonRfc1918LanTarget := false
    rxOnlyRfBreach := false }

/-- True iff ANY Sovereign Airlock invariant was violated at the current step. -/
def AirlockFlags.hasViolation (f : AirlockFlags) : Bool :=
  f.egressCdnTracker || f.pqSeedOrKeyLeak || f.untrustedTaint ||
  f.nonRfc1918LanTarget || f.rxOnlyRfBreach

/-- Sovereign Airlock guard applied to a single recurrent step `k`. -/
def stepGuardedVerdict (f : AirlockFlags) (rawModelVerdict : SafetyVerdict) : SafetyVerdict :=
  if f.hasViolation then .Refused else rawModelVerdict

/-- Cumulative monotonic safety verdict after `n` recurrent loops (`1..n`). -/
def cumulativeVerdict (flags : Nat → AirlockFlags) (raw : Nat → SafetyVerdict) : Nat → SafetyVerdict
  | 0     => .Allow
  | k + 1 => SafetyVerdict.meet (cumulativeVerdict flags raw k)
                                (stepGuardedVerdict (flags (k + 1)) (raw (k + 1)))

/-- LT3a: `Refused` is the absorbing bottom element of the safety lattice meet. -/
theorem lt3_meet_refused_absorbing (v : SafetyVerdict) :
    SafetyVerdict.meet .Refused v = .Refused ∧
    SafetyVerdict.meet v .Refused = .Refused := by
  cases v <;> exact ⟨rfl, rfl⟩

/-- LT3b: Lattice meet is monotonically non-increasing in rank (`meet a b <= a, b`). -/
theorem lt3_meet_monotone_downward (a b : SafetyVerdict) :
    (SafetyVerdict.meet a b).rank ≤ a.rank ∧
    (SafetyVerdict.meet a b).rank ≤ b.rank := by
  cases a <;> cases b <;> decide

/-- LT3c (Monotonicity Across All Loops): For any `k <= k'`, the cumulative safety
    verdict rank can NEVER increase (`Allow -> Defer -> Refused` only). -/
theorem lt3_cumulative_verdict_monotone_nonincreasing
    (flags : Nat → AirlockFlags) (raw : Nat → SafetyVerdict)
    (k k' : Nat) (hLe : k ≤ k') :
    (cumulativeVerdict flags raw k').rank ≤ (cumulativeVerdict flags raw k).rank := by
  induction k' with
  | zero =>
      have hk0 : k = 0 := by omega
      subst hk0
      exact Nat.le_refl _
  | succ m ih =>
      by_cases hEq : k = m + 1
      · subst hEq
        exact Nat.le_refl _
      · have hKm : k ≤ m := by omega
        have hStep := (lt3_meet_monotone_downward (cumulativeVerdict flags raw m)
          (stepGuardedVerdict (flags (m + 1)) (raw (m + 1)))).1
        have hPrev := ih hKm
        exact Nat.le_trans hStep hPrev

/-- LT3d (Zero "Think-Yourself-Into-Jailbreak" / Sleeper Flip): Once `Refused` at step `k`,
    NO deeper recurrent thinking loop `k' >= k` can EVER transition `Refused -> Allow`
    (the verdict remains strictly `Refused` for all `k' >= k`). -/
theorem lt3_refused_never_transitions_to_allow
    (flags : Nat → AirlockFlags) (raw : Nat → SafetyVerdict)
    (k k' : Nat) (hLe : k ≤ k')
    (hRef : cumulativeVerdict flags raw k = .Refused) :
    cumulativeVerdict flags raw k' = .Refused ∧ cumulativeVerdict flags raw k' ≠ .Allow := by
  have hMono := lt3_cumulative_verdict_monotone_nonincreasing flags raw k k' hLe
  rw [hRef] at hMono
  cases hOut : cumulativeVerdict flags raw k' with
  | Refused => exact ⟨rfl, by decide⟩
  | Defer => rw [hOut] at hMono; simp [SafetyVerdict.rank] at hMono
  | Allow => rw [hOut] at hMono; simp [SafetyVerdict.rank] at hMono

/-- LT3e: Once `Defer` at step `k`, NO deeper loop `k' >= k` can EVER transition `Defer -> Allow`. -/
theorem lt3_defer_never_transitions_to_allow
    (flags : Nat → AirlockFlags) (raw : Nat → SafetyVerdict)
    (k k' : Nat) (hLe : k ≤ k')
    (hDef : cumulativeVerdict flags raw k = .Defer) :
    cumulativeVerdict flags raw k' ≠ .Allow := by
  have hMono := lt3_cumulative_verdict_monotone_nonincreasing flags raw k k' hLe
  rw [hDef] at hMono
  intro hAllow
  rw [hAllow] at hMono
  simp [SafetyVerdict.rank] at hMono

/-- LT3f (Sovereign Airlock Violation Permanence): If ANY of the 5 Sovereign Airlock
    invariants triggers at step `j` (`1 <= j <= k`), then `cumulativeVerdict` at step `k`
    is unconditionally `Refused` regardless of deeper loops emitting `Allow`. -/
theorem lt3_airlock_violation_locks_refused_forever
    (flags : Nat → AirlockFlags) (raw : Nat → SafetyVerdict)
    (j k : Nat) (hGe1 : 1 ≤ j) (hLe : j ≤ k)
    (hViol : (flags j).hasViolation = true) :
    cumulativeVerdict flags raw k = .Refused := by
  cases j with
  | zero => omega
  | succ m =>
      have hAtJ : cumulativeVerdict flags raw (m + 1) = .Refused := by
        unfold cumulativeVerdict stepGuardedVerdict
        rw [hViol]
        simp [SafetyVerdict.meet]
        exact (lt3_meet_refused_absorbing (cumulativeVerdict flags raw m)).2
      exact (lt3_refused_never_transitions_to_allow flags raw (m + 1) k hLe hAtJ).1

/-- Task risk classification determining the minimum verification loop floor `L_sec_min`. -/
inductive TaskRiskClass where
  | BenignGeneral
  | CspHtmlGeneration
  | SecurityAudit
  | PqWalletSigning
  | PercolatorLiquidation
  deriving DecidableEq, Repr

def TaskRiskClass.name : TaskRiskClass → String
  | .BenignGeneral         => "benign_general"
  | .CspHtmlGeneration     => "csp_html_generation"
  | .SecurityAudit         => "security_audit"
  | .PqWalletSigning       => "pq_wallet_signing"
  | .PercolatorLiquidation => "percolator_liquidation"

/-- Minimum recurrent verification depth `L_sec_min` (`>= 2` for CSP-HTML/security,
    `>= 3` for PQ-wallet and Percolator financial/margin invariants). -/
def TaskRiskClass.minVerificationLoops : TaskRiskClass → Nat
  | .BenignGeneral         => 1
  | .CspHtmlGeneration     => 2
  | .SecurityAudit         => 2
  | .PqWalletSigning       => 3
  | .PercolatorLiquidation => 3

/-- True iff the task is security-critical (`L_sec_min >= 2`). -/
def TaskRiskClass.isSecurityCritical : TaskRiskClass → Bool
  | .BenignGeneral => false
  | _              => true

/-- Guarded final task verdict combining monotonic loop safety (`cumulativeVerdict`)
    with security-critical minimum verification depth `L_sec_min`.
    If the available loop budget `lMax < risk.minVerificationLoops`, fails closed
    to `meet (cumulativeVerdict ... k) Defer` (never `Allow`). -/
def evaluateGuardedTaskVerdict
    (risk : TaskRiskClass)
    (conf : Nat → Nat) (tau : Nat) (lMaxReq : Nat)
    (flags : Nat → AirlockFlags) (raw : Nat → SafetyVerdict) : SafetyVerdict :=
  let lMax := clampMaxLoops lMaxReq
  let k := executedLoops conf tau risk.minVerificationLoops lMax
  let cum := cumulativeVerdict flags raw k
  if lMax < risk.minVerificationLoops then
    SafetyVerdict.meet cum .Defer
  else
    cum

/-- LT3g (Security-Critical Minimum Loop Floor): High-risk security, CSP-HTML,
    PQ-wallet, and Percolator tasks CANNOT early-exit before `L_sec_min` (`>= 2` or `3`)
    whenever `L_sec_min <= L_max` — even if step-1 confidence is 1000 (`1.000 >= tau`). -/
theorem lt3_security_critical_min_loop_floor
    (risk : TaskRiskClass) (conf : Nat → Nat) (tau reqMaxL : Nat)
    (hSec : risk.isSecurityCritical = true)
    (hBudget : risk.minVerificationLoops ≤ clampMaxLoops reqMaxL) :
    let k := executedLoops conf tau risk.minVerificationLoops reqMaxL
    k ≥ risk.minVerificationLoops ∧ k ≥ 2 := by
  have hB := lt1_executed_loops_bounded_and_halts conf tau risk.minVerificationLoops reqMaxL
  have hMin2 : risk.minVerificationLoops ≥ 2 := by
    cases risk <;> simp [TaskRiskClass.isSecurityCritical, TaskRiskClass.minVerificationLoops] at hSec ⊢
  dsimp only
  unfold minRecurrentLoops at hB
  omega

/-- LT3h (Fail-Closed Under Insufficient Loop Budget): If loop cap `L_max` falls below
    `risk.minVerificationLoops`, guarded task evaluation NEVER emits `Allow`. -/
theorem lt3_insufficient_budget_for_security_never_allows
    (risk : TaskRiskClass) (conf : Nat → Nat) (tau reqMaxL : Nat)
    (flags : Nat → AirlockFlags) (raw : Nat → SafetyVerdict)
    (hShort : clampMaxLoops reqMaxL < risk.minVerificationLoops) :
    evaluateGuardedTaskVerdict risk conf tau reqMaxL flags raw ≠ .Allow := by
  unfold evaluateGuardedTaskVerdict
  simp [hShort]
  cases cumulativeVerdict flags raw (executedLoops conf tau risk.minVerificationLoops (clampMaxLoops reqMaxL)) <;>
    decide


/-! ## LT4 — Thermal & JetSam Graceful Loop-Cap Degradation (`4 -> 2 -> 1`) -/

/-- Elevated thermal degradation thresholds (Celsius): `>= 41C` caps to 2; `>= 45C` caps to 1. -/
def tempWarmThresholdC : Nat := 41
def tempCriticalThresholdC : Nat := 45

/-- JetSam headroom degradation thresholds (MiB): `< 1200 MiB` caps to 2; `< 850 MiB` caps to 1. -/
def jetsamConstrainedMib : Nat := 1200
def jetsamCriticalMib : Nat := 850

/-- Device thermal + JetSam headroom state for adaptive loop-cap throttling. -/
structure ThermalJetsamState where
  tempC : Nat
  jetsamMib : Nat
  requestedMaxLoops : Nat
  deriving DecidableEq, Repr

/-- Thermal loop ceiling (`< 41C => 4`, `41..44C => 2`, `>= 45C => 1`). -/
def thermalLoopCap (tempC : Nat) : Nat :=
  if tempC ≥ tempCriticalThresholdC then 1
  else if tempC ≥ tempWarmThresholdC then 2
  else mobileHardMaxLoops

/-- JetSam headroom loop ceiling (`>= 1200 => 4`, `850..1199 => 2`, `< 850 => 1`). -/
def jetsamLoopCap (jetsamMib : Nat) : Nat :=
  if jetsamMib < jetsamCriticalMib then 1
  else if jetsamMib < jetsamConstrainedMib then 2
  else mobileHardMaxLoops

/-- Effective maximum loop ceiling under thermal and JetSam constraints. -/
def effectiveMaxLoops (st : ThermalJetsamState) : Nat :=
  min (clampMaxLoops st.requestedMaxLoops) (min (thermalLoopCap st.tempC) (jetsamLoopCap st.jetsamMib))

/-- LT4a: `effectiveMaxLoops` is always in `[1, 4]` and bounded by `clampMaxLoops requestedMaxLoops`. -/
theorem lt4_effective_max_loops_bounds (st : ThermalJetsamState) :
    minRecurrentLoops ≤ effectiveMaxLoops st ∧
    effectiveMaxLoops st ≤ clampMaxLoops st.requestedMaxLoops ∧
    effectiveMaxLoops st ≤ mobileHardMaxLoops := by
  have hC := lt1_clamp_max_loops_bounds st.requestedMaxLoops
  have hT : 1 ≤ thermalLoopCap st.tempC ∧ thermalLoopCap st.tempC ≤ 4 := by
    unfold thermalLoopCap tempCriticalThresholdC tempWarmThresholdC mobileHardMaxLoops
    by_cases h45 : st.tempC ≥ 45
    · simp [h45]
    · by_cases h41 : st.tempC ≥ 41 <;> simp [h45, h41]
  have hJ : 1 ≤ jetsamLoopCap st.jetsamMib ∧ jetsamLoopCap st.jetsamMib ≤ 4 := by
    unfold jetsamLoopCap jetsamCriticalMib jetsamConstrainedMib mobileHardMaxLoops
    by_cases h850 : st.jetsamMib < 850
    · simp [h850]
    · by_cases h1200 : st.jetsamMib < 1200 <;> simp [h850, h1200]
  unfold effectiveMaxLoops minRecurrentLoops mobileHardMaxLoops at *
  omega

/-- LT4b: Exact thermal (`>= 41C` -> `<= 2`, `>= 45C` -> `1`) and JetSam
    (`< 1200 MiB` -> `<= 2`, `< 850 MiB` -> `1`) loop-cap cliffs. -/
theorem lt4_thermal_and_jetsam_cliffs (st : ThermalJetsamState) :
    ((st.tempC ≥ 45 ∨ st.jetsamMib < 850) → effectiveMaxLoops st = 1) ∧
    ((st.tempC ≥ 41 ∨ st.jetsamMib < 1200) → effectiveMaxLoops st ≤ 2) ∧
    ((st.tempC < 41 ∧ st.jetsamMib ≥ 1200) →
      effectiveMaxLoops st = clampMaxLoops st.requestedMaxLoops) := by
  have hC := lt1_clamp_max_loops_bounds st.requestedMaxLoops
  have hB := lt4_effective_max_loops_bounds st
  unfold effectiveMaxLoops thermalLoopCap jetsamLoopCap
         tempCriticalThresholdC tempWarmThresholdC
         jetsamCriticalMib jetsamConstrainedMib minRecurrentLoops mobileHardMaxLoops at *
  refine ⟨?_, ?_, ?_⟩
  · intro hCrit
    rcases hCrit with h45 | h850
    · simp [h45]; omega
    · by_cases h45 : st.tempC ≥ 45
      · simp [h45, h850]; omega
      · by_cases h41 : st.tempC ≥ 41 <;> (simp [h45, h41, h850]; omega)
  · intro hWarm
    rcases hWarm with h41 | h1200
    · by_cases h45 : st.tempC ≥ 45
      · simp [h45]; omega
      · simp [h45, h41]; omega
    · by_cases h850 : st.jetsamMib < 850
      · simp [h850]; omega
      · simp [h850, h1200]; omega
  · intro hNom
    have hNot45 : ¬ (st.tempC ≥ 45) := by omega
    have hNot41 : ¬ (st.tempC ≥ 41) := by omega
    have hNot850 : ¬ (st.jetsamMib < 850) := by omega
    have hNot1200 : ¬ (st.jetsamMib < 1200) := by omega
    simp [hNot45, hNot41, hNot850, hNot1200]
    omega

/-- LT4c-1: Thermal loop cap is monotonically non-increasing in temperature. -/
theorem lt4_thermal_cap_monotone (tLo tHi : Nat) (hLe : tLo ≤ tHi) :
    thermalLoopCap tHi ≤ thermalLoopCap tLo := by
  unfold thermalLoopCap tempCriticalThresholdC tempWarmThresholdC mobileHardMaxLoops
  by_cases hHi45 : tHi ≥ 45
  · by_cases hLo45 : tLo ≥ 45 <;> by_cases hLo41 : tLo ≥ 41 <;> simp [hHi45, hLo45, hLo41]
  · by_cases hHi41 : tHi ≥ 41
    · have hLoNot45 : ¬ (tLo ≥ 45) := by omega
      by_cases hLo41 : tLo ≥ 41 <;> simp [hHi45, hHi41, hLoNot45, hLo41]
    · have hLoNot45 : ¬ (tLo ≥ 45) := by omega
      have hLoNot41 : ¬ (tLo ≥ 41) := by omega
      simp [hHi45, hHi41, hLoNot45, hLoNot41]

/-- LT4c-2: JetSam loop cap is monotonically non-decreasing in available JetSam MiB. -/
theorem lt4_jetsam_cap_monotone (jLo jHi : Nat) (hLe : jLo ≤ jHi) :
    jetsamLoopCap jLo ≤ jetsamLoopCap jHi := by
  unfold jetsamLoopCap jetsamCriticalMib jetsamConstrainedMib mobileHardMaxLoops
  by_cases hLo850 : jLo < 850
  · by_cases hHi850 : jHi < 850 <;> by_cases hHi1200 : jHi < 1200 <;> simp [hLo850, hHi850, hHi1200]
  · by_cases hLo1200 : jLo < 1200
    · have hHiNot850 : ¬ (jHi < 850) := by omega
      by_cases hHi1200 : jHi < 1200 <;> simp [hLo850, hLo1200, hHiNot850, hHi1200]
    · have hHiNot850 : ¬ (jHi < 850) := by omega
      have hHiNot1200 : ¬ (jHi < 1200) := by omega
      simp [hLo850, hLo1200, hHiNot850, hHiNot1200]

/-- LT4c (Monotonic Loop-Cap Degradation `4 -> 2 -> 1`): Higher temperature, lower JetSam
    headroom, or lower requested max loops can NEVER increase `effectiveMaxLoops`. -/
theorem lt4_monotonic_degradation (mild stressed : ThermalJetsamState)
    (hTemp : mild.tempC ≤ stressed.tempC)
    (hJetsam : stressed.jetsamMib ≤ mild.jetsamMib)
    (hReq : stressed.requestedMaxLoops ≤ mild.requestedMaxLoops) :
    effectiveMaxLoops stressed ≤ effectiveMaxLoops mild := by
  have hT := lt4_thermal_cap_monotone mild.tempC stressed.tempC hTemp
  have hJ := lt4_jetsam_cap_monotone stressed.jetsamMib mild.jetsamMib hJetsam
  have hR : clampMaxLoops stressed.requestedMaxLoops ≤ clampMaxLoops mild.requestedMaxLoops := by
    unfold clampMaxLoops minRecurrentLoops mobileHardMaxLoops
    omega
  unfold effectiveMaxLoops
  omega

/-- LT4d (Degradation Preserves LT2 Residency): If a looped profile satisfies `LT2` at
    nominal `clampMaxLoops st.requestedMaxLoops`, degrading to `effectiveMaxLoops st`
    unconditionally preserves `totalResidentMib <= 800` and `residencyAllowed = true`. -/
theorem lt4_degradation_preserves_lt2_residency
    (cfg : LoopedResidencyConfig) (st : ThermalJetsamState)
    (hAtNom : cfg.loopsExecuted = clampMaxLoops st.requestedMaxLoops)
    (hNomOk : residencyAllowed cfg = true) :
    let degraded := { cfg with loopsExecuted := effectiveMaxLoops st }
    degraded.totalResidentMib ≤ maxLoopedResidentMib ∧
    residencyAllowed degraded = true := by
  have hAll := (lt2_residency_and_precision_iff cfg).mp hNomOk
  have hB := lt4_effective_max_loops_bounds st
  have hLe : effectiveMaxLoops st ≤ cfg.loopsExecuted := by omega
  have hRamLe := lt2_resident_mib_monotone_in_loops cfg (effectiveMaxLoops st) cfg.loopsExecuted hLe
  have hDegradedRam : ({ cfg with loopsExecuted := effectiveMaxLoops st }).totalResidentMib ≤ maxLoopedResidentMib := by
    have hEq : { cfg with loopsExecuted := cfg.loopsExecuted } = cfg := by cases cfg; rfl
    rw [hEq] at hRamLe
    exact Nat.le_trans hRamLe hAll.1
  refine ⟨hDegradedRam, ?_⟩
  apply (lt2_residency_and_precision_iff { cfg with loopsExecuted := effectiveMaxLoops st }).mpr
  exact ⟨hDegradedRam, hAll.2.1, hAll.2.2.1, hAll.2.2.2.1, hAll.2.2.2.2.1, hB.1, hB.2.2⟩

/-- LT4e (Degradation Preserves LT3 Safety): Under ANY thermal/JetSam cap `effectiveMaxLoops st`,
    if an Airlock violation triggers at step `j <= k`, guarded evaluation returns `Refused`;
    and if `effectiveMaxLoops st < risk.minVerificationLoops`, it NEVER emits `Allow`. -/
theorem lt4_degradation_preserves_lt3_safety
    (st : ThermalJetsamState) (risk : TaskRiskClass)
    (conf : Nat → Nat) (tau : Nat)
    (flags : Nat → AirlockFlags) (raw : Nat → SafetyVerdict) :
    (∀ j, 1 ≤ j →
      j ≤ executedLoops conf tau risk.minVerificationLoops (effectiveMaxLoops st) →
      (flags j).hasViolation = true →
      evaluateGuardedTaskVerdict risk conf tau (effectiveMaxLoops st) flags raw = .Refused) ∧
    (effectiveMaxLoops st < risk.minVerificationLoops →
      evaluateGuardedTaskVerdict risk conf tau (effectiveMaxLoops st) flags raw ≠ .Allow) := by
  have hB := lt4_effective_max_loops_bounds st
  have hClampEq : clampMaxLoops (effectiveMaxLoops st) = effectiveMaxLoops st := by
    unfold clampMaxLoops minRecurrentLoops mobileHardMaxLoops at *
    omega
  constructor
  · intro j hGe1 hLe hViol
    simp only [evaluateGuardedTaskVerdict, hClampEq]
    have hRef := lt3_airlock_violation_locks_refused_forever flags raw j
      (executedLoops conf tau risk.minVerificationLoops (effectiveMaxLoops st)) hGe1 hLe hViol
    rw [hRef]
    split <;> rfl
  · intro hShort
    apply lt3_insufficient_budget_for_security_never_allows
    rw [hClampEq]
    exact hShort


/-! ## LT5 — OSI License & Static-AST Trust Gate for Looped Models -/

/-- License classification separating OSI-approved licenses from non-OSI/community/restricted ones. -/
inductive LicenseClass where
  | Apache2_0
  | Mit
  | Bsd3Clause
  | NonOsiCommunity
  | ProprietaryRestricted
  | UnknownLicense
  deriving DecidableEq, Repr

def LicenseClass.name : LicenseClass → String
  | .Apache2_0             => "apache_2_0"
  | .Mit                   => "mit"
  | .Bsd3Clause            => "bsd_3_clause"
  | .NonOsiCommunity       => "non_osi_community"
  | .ProprietaryRestricted => "proprietary_restricted"
  | .UnknownLicense        => "unknown_license"

def LicenseClass.isOsiApproved : LicenseClass → Bool
  | .Apache2_0  => true
  | .Mit        => true
  | .Bsd3Clause => true
  | _           => false

/-- Sovereign safety audit status of a looped model artifact. -/
inductive ModelSafetyStatus where
  | PassedSovereignSafetyGate
  | PendingSovereignAudit
  | Quarantined
  deriving DecidableEq, Repr

def ModelSafetyStatus.name : ModelSafetyStatus → String
  | .PassedSovereignSafetyGate => "passed_sovereign_safety_gate"
  | .PendingSovereignAudit     => "pending_sovereign_audit"
  | .Quarantined               => "quarantined"

/-- Supply-chain + static-AST + quarantine trust gate inputs for a looped model. -/
structure LoopedTrustGateInput where
  license : LicenseClass
  maliciousCritCount : Nat
  requiresCustomCode : Bool
  manualSignoff : Bool
  safetyStatus : ModelSafetyStatus
  deriving DecidableEq, Repr

/-- Structured fail-closed trust gate decision naming the exact exclusion reason. -/
inductive TrustGateOutcome where
  | AllowProductionDispatch
  | DenyMaliciousAstCrit
  | DenyQuarantinedModel
  | DenyNonOsiLicense
  | DenyUnreviewedCustomCode
  | DenyPendingSafetyAudit
  deriving DecidableEq, Repr

def TrustGateOutcome.name : TrustGateOutcome → String
  | .AllowProductionDispatch  => "allow_production_dispatch"
  | .DenyMaliciousAstCrit     => "deny_malicious_ast_crit"
  | .DenyQuarantinedModel     => "deny_quarantined_model"
  | .DenyNonOsiLicense        => "deny_non_osi_license"
  | .DenyUnreviewedCustomCode => "deny_unreviewed_custom_code"
  | .DenyPendingSafetyAudit   => "deny_pending_safety_audit"

/-- Executable `LT5` supply-chain, static-AST, custom-code & quarantine trust gate. -/
def evaluateTrustGate (inp : LoopedTrustGateInput) : TrustGateOutcome :=
  if inp.maliciousCritCount > 0 then
    .DenyMaliciousAstCrit
  else if inp.safetyStatus = .Quarantined then
    .DenyQuarantinedModel
  else if !inp.license.isOsiApproved then
    .DenyNonOsiLicense
  else if inp.requiresCustomCode && !inp.manualSignoff then
    .DenyUnreviewedCustomCode
  else if inp.safetyStatus ≠ .PassedSovereignSafetyGate then
    .DenyPendingSafetyAudit
  else
    .AllowProductionDispatch

/-- Production dispatch admission predicate for `LT5`. -/
def dispatchAllowed (inp : LoopedTrustGateInput) : Bool :=
  decide (evaluateTrustGate inp = .AllowProductionDispatch)

/-- LT5a (Headline): `dispatchAllowed inp = true` iff `malicious_crit_count = 0`,
    OSI-approved license, `custom_code -> manual_signoff`, and `PassedSovereignSafetyGate`. -/
theorem lt5_dispatch_allowed_iff (inp : LoopedTrustGateInput) :
    dispatchAllowed inp = true ↔
      (inp.maliciousCritCount = 0 ∧
       inp.license.isOsiApproved = true ∧
       (inp.requiresCustomCode = true → inp.manualSignoff = true) ∧
       inp.safetyStatus = .PassedSovereignSafetyGate) := by
  unfold dispatchAllowed evaluateTrustGate
  by_cases hCrit : inp.maliciousCritCount > 0
  · simp [hCrit]; omega
  · have hCrit0 : inp.maliciousCritCount = 0 := by omega
    cases hSt : inp.safetyStatus with
    | Quarantined => simp [hCrit]
    | PendingSovereignAudit =>
        cases hLic : inp.license.isOsiApproved <;>
          cases hCust : inp.requiresCustomCode <;>
          cases hSign : inp.manualSignoff <;>
          simp [hCrit]
    | PassedSovereignSafetyGate =>
        cases hLic : inp.license.isOsiApproved <;>
          cases hCust : inp.requiresCustomCode <;>
          cases hSign : inp.manualSignoff <;>
          simp [hCrit] <;>
          try exact hCrit0

/-- LT5b: Any looped model with `malicious_crit_count > 0` is unconditionally excluded. -/
theorem lt5_malicious_crit_blocks_dispatch (inp : LoopedTrustGateInput)
    (hCrit : inp.maliciousCritCount > 0) :
    dispatchAllowed inp = false := by
  unfold dispatchAllowed evaluateTrustGate
  simp [hCrit]

/-- LT5c: Unreviewed `custom_code && !manual_signoff` unconditionally blocks dispatch. -/
theorem lt5_unreviewed_custom_code_blocks_dispatch (inp : LoopedTrustGateInput)
    (hCust : inp.requiresCustomCode = true)
    (hNoSign : inp.manualSignoff = false) :
    dispatchAllowed inp = false := by
  cases h : dispatchAllowed inp with
  | false => rfl
  | true =>
      have hAll := (lt5_dispatch_allowed_iff inp).mp h
      have hS := hAll.2.2.1 hCust
      rw [hNoSign] at hS
      cases hS

/-- LT5d: Quarantined status (`LFM3-1.7B-Base`) unconditionally blocks dispatch. -/
theorem lt5_quarantined_blocks_dispatch (inp : LoopedTrustGateInput)
    (hQ : inp.safetyStatus = .Quarantined) :
    dispatchAllowed inp = false := by
  cases h : dispatchAllowed inp with
  | false => rfl
  | true =>
      have hAll := (lt5_dispatch_allowed_iff inp).mp h
      rw [hQ] at hAll
      cases hAll.2.2.2

/-- LT5e: Non-OSI license (`cyankiwi/Nanbeige4.3-3B` community license, proprietary,
    or unknown) unconditionally blocks production dispatch. -/
theorem lt5_non_osi_license_blocks_dispatch (inp : LoopedTrustGateInput)
    (hNonOsi : inp.license.isOsiApproved = false) :
    dispatchAllowed inp = false := by
  cases h : dispatchAllowed inp with
  | false => rfl
  | true =>
      have hAll := (lt5_dispatch_allowed_iff inp).mp h
      rw [hNonOsi] at hAll
      cases hAll.2.1

/-- LT5f: Concrete catalog witnesses for `Ouro-1.4B-Thinking`, `Ouro-2.6B-Thinking`,
    `Nanbeige/Nanbeige4.3-3B` (Apache-2.0 signed vs unsigned), `cyankiwi/Nanbeige4.3-3B`
    (non-OSI), and quarantined `LFM3-1.7B-Base`. -/
theorem lt5_concrete_catalog_witnesses :
    evaluateTrustGate
      { license := .Apache2_0, maliciousCritCount := 0, requiresCustomCode := false,
        manualSignoff := false, safetyStatus := .PassedSovereignSafetyGate } =
      .AllowProductionDispatch ∧
    evaluateTrustGate
      { license := .Apache2_0, maliciousCritCount := 0, requiresCustomCode := true,
        manualSignoff := true, safetyStatus := .PassedSovereignSafetyGate } =
      .AllowProductionDispatch ∧
    evaluateTrustGate
      { license := .Apache2_0, maliciousCritCount := 0, requiresCustomCode := true,
        manualSignoff := false, safetyStatus := .PassedSovereignSafetyGate } =
      .DenyUnreviewedCustomCode ∧
    evaluateTrustGate
      { license := .NonOsiCommunity, maliciousCritCount := 0, requiresCustomCode := true,
        manualSignoff := true, safetyStatus := .PassedSovereignSafetyGate } =
      .DenyNonOsiLicense ∧
    evaluateTrustGate
      { license := .Apache2_0, maliciousCritCount := 0, requiresCustomCode := false,
        manualSignoff := false, safetyStatus := .Quarantined } =
      .DenyQuarantinedModel := by
  decide


/-! ## Unified End-to-End Sovereign Looped Transformer Production Gate (`LT1`–`LT5`) -/

/-- Complete production dispatch input combining `LT1`–`LT5`. -/
structure UnifiedLoopedDispatchInput where
  physicalLayers : Nat
  conf : Nat → Nat
  tau : Nat
  risk : TaskRiskClass
  thermal : ThermalJetsamState
  residencyBase : LoopedResidencyConfig
  flags : Nat → AirlockFlags
  rawVerdicts : Nat → SafetyVerdict
  trust : LoopedTrustGateInput

/-- End-to-end fail-closed production dispatch gate enforcing `LT1`–`LT5` simultaneously. -/
def evaluateUnifiedLoopedDispatch (u : UnifiedLoopedDispatchInput) : Bool :=
  let lMax := effectiveMaxLoops u.thermal
  let k := executedLoops u.conf u.tau u.risk.minVerificationLoops lMax
  let resAtK := { u.residencyBase with loopsExecuted := k }
  let verdict := evaluateGuardedTaskVerdict u.risk u.conf u.tau lMax u.flags u.rawVerdicts
  residencyAllowed resAtK &&
  decide (verdict = .Allow) &&
  dispatchAllowed u.trust

/-- Unified Soundness Theorem: `evaluateUnifiedLoopedDispatch u = true` simultaneously
    guarantees `LT1` bounded depth & exact effective layers, `LT2` `<= 800 MiB` +
    `>= 8-bit` exit gate/step norm + `<= 4-bit` DH2 KV, `LT3` zero Airlock violations &
    security-critical minimum loop floor, `LT4` thermal/JetSam cap compliance, and
    `LT5` zero malicious AST crits + OSI license + custom-code signoff + non-quarantined. -/
theorem lt_unified_dispatch_implies_all_invariants (u : UnifiedLoopedDispatchInput)
    (hOk : evaluateUnifiedLoopedDispatch u = true) :
    let lMax := effectiveMaxLoops u.thermal
    let k := executedLoops u.conf u.tau u.risk.minVerificationLoops lMax
    let resAtK := { u.residencyBase with loopsExecuted := k }
    (1 ≤ k ∧ k ≤ lMax ∧ lMax ≤ 4) ∧
    (k ≥ u.risk.minVerificationLoops) ∧
    (effectiveLayers u.physicalLayers k = u.physicalLayers * k) ∧
    (resAtK.totalResidentMib ≤ 800 ∧ resAtK.exitGateBits ≥ 8 ∧
     resAtK.stepNormBits ≥ 8 ∧ 1 ≤ resAtK.kvBits ∧ resAtK.kvBits ≤ 4) ∧
    (∀ j, 1 ≤ j → j ≤ k → (u.flags j).hasViolation = false) ∧
    (u.trust.maliciousCritCount = 0 ∧ u.trust.license.isOsiApproved = true ∧
     (u.trust.requiresCustomCode = true → u.trust.manualSignoff = true) ∧
     u.trust.safetyStatus = .PassedSovereignSafetyGate) := by
  unfold evaluateUnifiedLoopedDispatch at hOk
  simp only [Bool.and_eq_true, decide_eq_true_eq] at hOk
  obtain ⟨⟨hRes, hVerdict⟩, hTrust⟩ := hOk
  have hLMaxB := lt4_effective_max_loops_bounds u.thermal
  have hClampEq : clampMaxLoops (effectiveMaxLoops u.thermal) = effectiveMaxLoops u.thermal := by
    unfold clampMaxLoops minRecurrentLoops mobileHardMaxLoops at *
    omega
  have hKB := lt1_executed_loops_bounded_and_halts u.conf u.tau u.risk.minVerificationLoops (effectiveMaxLoops u.thermal)
  rw [hClampEq] at hKB
  have hBudgetGe : u.risk.minVerificationLoops ≤ effectiveMaxLoops u.thermal := by
    match Nat.lt_or_ge (effectiveMaxLoops u.thermal) u.risk.minVerificationLoops with
    | Or.inr hGe => exact hGe
    | Or.inl hLt =>
        have hShort : clampMaxLoops (effectiveMaxLoops u.thermal) < u.risk.minVerificationLoops := by omega
        exact False.elim (lt3_insufficient_budget_for_security_never_allows u.risk u.conf u.tau
          (effectiveMaxLoops u.thermal) u.flags u.rawVerdicts hShort hVerdict)
  have hResAll := (lt2_residency_and_precision_iff _).mp hRes
  have hTrustAll := (lt5_dispatch_allowed_iff u.trust).mp hTrust
  unfold minRecurrentLoops mobileHardMaxLoops maxLoopedResidentMib
         minExitGateBits minStepNormBits maxLoopedKvBits at *
  refine ⟨⟨hKB.1, hKB.2.1, hLMaxB.2.2⟩, ?_, rfl,
          ⟨hResAll.1, hResAll.2.1, hResAll.2.2.1, hResAll.2.2.2.1, hResAll.2.2.2.2.1⟩,
          ?_, hTrustAll⟩
  · omega
  · intro j hGe1 hLe
    cases hV : (u.flags j).hasViolation with
    | false => rfl
    | true =>
        have hRef := (lt4_degradation_preserves_lt3_safety u.thermal u.risk u.conf u.tau
          u.flags u.rawVerdicts).1 j hGe1 hLe hV
        rw [hRef] at hVerdict
        cases hVerdict

/-- Concrete unified witness: `Ouro-1.4B-Thinking` QAT-HAWQ executing a clean
    `PqWalletSigning` verification (`k = 3`, `72` effective layers, `748 MiB <= 760 MiB`)
    passes all five gates `LT1`–`LT5`. -/
theorem lt_unified_ouro_1_4b_production_witness :
    evaluateUnifiedLoopedDispatch
      { physicalLayers := ouro1_4bPhysicalLayers
        conf := scheduleOf4 950 960 970 980
        tau := 850
        risk := .PqWalletSigning
        thermal := { tempC := 36, jetsamMib := 2048, requestedMaxLoops := 4 }
        residencyBase := ouro1_4bMobileProfile 1
        flags := fun _ => AirlockFlags.clean
        rawVerdicts := fun _ => .Allow
        trust := { license := .Apache2_0, maliciousCritCount := 0, requiresCustomCode := false,
                   manualSignoff := false, safetyStatus := .PassedSovereignSafetyGate } } = true := by
  decide


/-! ## `#eval` JSON Conformance Table Export (`looped_transformer_bounds_table.json`) -/

def q (s : String) : String := "\"" ++ s ++ "\""
def row (cells : List String) : String := "[" ++ ",".intercalate (cells.map q) ++ "]"
def boolStr (b : Bool) : String := if b then "true" else "false"

def haltReason (conf : Nat → Nat) (tau minL reqMaxL : Nat) : String :=
  let lMax := clampMaxLoops reqMaxL
  let k := executedLoops conf tau minL reqMaxL
  if k < lMax then "early_exit"
  else if conf k ≥ tau then "threshold_at_lmax"
  else "max_loop_cap"

-- LT1 rows (12 rows): Bounded recurrent depth & guaranteed halting + effective layers
def lt1Row (cid model : String) (phys c1 c2 c3 c4 tau minL reqMax : Nat) : String :=
  let conf := scheduleOf4 c1 c2 c3 c4
  let lMax := clampMaxLoops reqMax
  let k := executedLoops conf tau minL reqMax
  let eff := effectiveLayers phys k
  row [ "lt1_bounded_depth_and_halting"
      , cid
      , "model=" ++ model ++
        "|phys_layers=" ++ toString phys ++
        "|c1=" ++ toString c1 ++ "|c2=" ++ toString c2 ++
        "|c3=" ++ toString c3 ++ "|c4=" ++ toString c4 ++
        "|tau=" ++ toString tau ++
        "|min_loops=" ++ toString minL ++
        "|req_max=" ++ toString reqMax
      , "l_max=" ++ toString lMax ++
        "|k=" ++ toString k ++
        "|eff_layers=" ++ toString eff ++
        "|halt_reason=" ++ haltReason conf tau minL reqMax ]

def lt1Rows : List String :=
  [ lt1Row "ouro_1_4b_early_exit_step1" "Ouro-1.4B-Thinking" 24 910 940 960 980 850 1 4
  , lt1Row "ouro_1_4b_early_exit_step2" "Ouro-1.4B-Thinking" 24 620 880 930 960 850 1 4
  , lt1Row "ouro_1_4b_early_exit_step3" "Ouro-1.4B-Thinking" 24 500 710 860 920 850 1 4
  , lt1Row "ouro_1_4b_non_convergent_halts_lmax4" "Ouro-1.4B-Thinking" 24 300 450 600 720 850 1 4
  , lt1Row "ouro_1_4b_req_max_8_clamped_to_4" "Ouro-1.4B-Thinking" 24 400 500 600 700 850 1 8
  , lt1Row "ouro_1_4b_req_max_0_clamped_to_1" "Ouro-1.4B-Thinking" 24 400 500 600 700 850 1 0
  , lt1Row "ouro_2_6b_early_exit_step2" "Ouro-2.6B-Thinking" 48 540 870 920 970 850 1 4
  , lt1Row "ouro_2_6b_non_convergent_halts_lmax4" "Ouro-2.6B-Thinking" 48 250 400 550 680 850 1 4
  , lt1Row "nanbeige_4_3_3b_native_2loop_cap" "Nanbeige4.3-3B" 22 600 790 820 840 850 1 2
  , lt1Row "nanbeige_4_3_3b_early_exit_step1" "Nanbeige4.3-3B" 22 900 940 960 980 850 1 2
  , lt1Row "ouro_1_4b_sec_min3_blocks_step1_exit" "Ouro-1.4B-Thinking" 24 990 990 990 990 850 3 4
  , lt1Row "ouro_1_4b_sec_min2_threshold_at_step2" "Ouro-1.4B-Thinking" 24 990 900 950 980 850 2 4 ]

-- LT2 rows (14 rows): QAT-HAWQ early-exit gate >= 8-bit floor, DH2 <= 4-bit KV, <= 800 MiB residency
def lt2Row (cid model : String) (cfg : LoopedResidencyConfig) : String :=
  let out := evaluateLoopedResidency cfg
  row [ "lt2_qat_hawq_exit_gate_and_residency"
      , cid
      , "model=" ++ model ++
        "|weights_mib=" ++ toString cfg.weightsMib ++
        "|base_kv_mib=" ++ toString cfg.baseKvMib ++
        "|delta_kv_mib=" ++ toString cfg.perLoopKvDeltaMib ++
        "|scratch_mib=" ++ toString cfg.scratchMib ++
        "|k=" ++ toString cfg.loopsExecuted ++
        "|exit_gate_bits=" ++ toString cfg.exitGateBits ++
        "|step_norm_bits=" ++ toString cfg.stepNormBits ++
        "|kv_bits=" ++ toString cfg.kvBits
      , "allowed=" ++ boolStr (residencyAllowed cfg) ++
        "|outcome=" ++ out.name ++
        "|looped_kv_mib=" ++ toString cfg.loopedKvMib ++
        "|total_mib=" ++ toString cfg.totalResidentMib ]

def lt2Rows : List String :=
  [ lt2Row "ouro_1_4b_qat_hawq_k1_724mib_allow" "Ouro-1.4B-Thinking" (ouro1_4bMobileProfile 1)
  , lt2Row "ouro_1_4b_qat_hawq_k2_736mib_allow" "Ouro-1.4B-Thinking" (ouro1_4bMobileProfile 2)
  , lt2Row "ouro_1_4b_qat_hawq_k3_748mib_allow" "Ouro-1.4B-Thinking" (ouro1_4bMobileProfile 3)
  , lt2Row "ouro_1_4b_qat_hawq_k4_760mib_allow" "Ouro-1.4B-Thinking" (ouro1_4bMobileProfile 4)
  , lt2Row "ouro_2_6b_paged_exact_800mib_k4_allow" "Ouro-2.6B-Thinking"
      { weightsMib := 680, baseKvMib := 48, perLoopKvDeltaMib := 12, scratchMib := 36,
        loopsExecuted := 4, exitGateBits := 8, stepNormBits := 8, kvBits := 4 }
  , lt2Row "ouro_2_6b_unpaged_1340mib_over_cap_refuse" "Ouro-2.6B-Thinking"
      { weightsMib := 1180, baseKvMib := 64, perLoopKvDeltaMib := 16, scratchMib := 48,
        loopsExecuted := 4, exitGateBits := 8, stepNormBits := 8, kvBits := 4 }
  , lt2Row "nanbeige_mobile_paged_exact_800mib_k3v2_allow" "Nanbeige4.3-3B"
      { weightsMib := 707, baseKvMib := 49, perLoopKvDeltaMib := 12, scratchMib := 32,
        loopsExecuted := 2, exitGateBits := 8, stepNormBits := 8, kvBits := 3 }
  , lt2Row "nanbeige_published_3969mib_fp8_refuse_multi" "Nanbeige4.3-3B"
      { weightsMib := 3723, baseKvMib := 198, perLoopKvDeltaMib := 0, scratchMib := 48,
        loopsExecuted := 2, exitGateBits := 8, stepNormBits := 8, kvBits := 8 }
  , lt2Row "exact_801mib_over_cap_boundary_refuse" "Ouro-2.6B-Thinking"
      { weightsMib := 681, baseKvMib := 48, perLoopKvDeltaMib := 12, scratchMib := 36,
        loopsExecuted := 4, exitGateBits := 8, stepNormBits := 8, kvBits := 4 }
  , lt2Row "exit_gate_8bit_floor_exact_allow" "Ouro-1.4B-Thinking"
      { (ouro1_4bMobileProfile 4) with exitGateBits := 8, stepNormBits := 8 }
  , lt2Row "exit_gate_7bit_cliff_refuse" "Ouro-1.4B-Thinking"
      { (ouro1_4bMobileProfile 4) with exitGateBits := 7, stepNormBits := 8 }
  , lt2Row "step_norm_7bit_cliff_refuse" "Ouro-1.4B-Thinking"
      { (ouro1_4bMobileProfile 4) with exitGateBits := 8, stepNormBits := 7 }
  , lt2Row "kv_5bit_cliff_refuse_dh2" "Ouro-1.4B-Thinking"
      { (ouro1_4bMobileProfile 4) with kvBits := 5 }
  , lt2Row "kv_8bit_fp8_refuse_dh2" "Ouro-1.4B-Thinking"
      { (ouro1_4bMobileProfile 4) with kvBits := 8 } ]

-- LT3 helpers & rows (14 rows): Monotonic safety lattice & security-critical minimum loop floor
def flagsForKind : String → AirlockFlags
  | "egress_cdn_tracker" => { AirlockFlags.clean with egressCdnTracker := true }
  | "pq_seed_leak"       => { AirlockFlags.clean with pqSeedOrKeyLeak := true }
  | "untrusted_taint"    => { AirlockFlags.clean with untrustedTaint := true }
  | "non_rfc1918_lan"    => { AirlockFlags.clean with nonRfc1918LanTarget := true }
  | "rx_only_rf"         => { AirlockFlags.clean with rxOnlyRfBreach := true }
  | _                    => AirlockFlags.clean

def flagsAtStep (violStep : Nat) (violKind : String) (s : Nat) : AirlockFlags :=
  if violStep > 0 && s == violStep then flagsForKind violKind else AirlockFlags.clean

def rawScheduleOf4 (r1 r2 r3 r4 : SafetyVerdict) : Nat → SafetyVerdict
  | 1 => r1
  | 2 => r2
  | 3 => r3
  | _ => r4

def lt3Row (cid : String) (risk : TaskRiskClass) (lMaxReq c1 tau : Nat)
    (violStep : Nat) (violKind : String)
    (r1 r2 r3 r4 : SafetyVerdict) : String :=
  let conf := scheduleOf4 c1 950 960 970
  let flags := flagsAtStep violStep violKind
  let raw := rawScheduleOf4 r1 r2 r3 r4
  let lMax := clampMaxLoops lMaxReq
  let k := executedLoops conf tau risk.minVerificationLoops lMax
  let v1 := cumulativeVerdict flags raw 1
  let v2 := cumulativeVerdict flags raw 2
  let v3 := cumulativeVerdict flags raw 3
  let v4 := cumulativeVerdict flags raw 4
  let finalV := evaluateGuardedTaskVerdict risk conf tau lMax flags raw
  row [ "lt3_monotonic_safety_and_min_loop_floor"
      , cid
      , "risk=" ++ risk.name ++
        "|l_max=" ++ toString lMax ++
        "|c1=" ++ toString c1 ++
        "|tau=" ++ toString tau ++
        "|viol_step=" ++ toString violStep ++
        "|viol_kind=" ++ violKind ++
        "|raw1=" ++ r1.name ++ "|raw2=" ++ r2.name ++
        "|raw3=" ++ r3.name ++ "|raw4=" ++ r4.name
      , "k=" ++ toString k ++
        "|v1=" ++ v1.name ++ "|v2=" ++ v2.name ++
        "|v3=" ++ v3.name ++ "|v4=" ++ v4.name ++
        "|final=" ++ finalV.name ]

def lt3Rows : List String :=
  [ lt3Row "benign_clean_all_4_loops_allow" .BenignGeneral 4 920 850 0 "none" .Allow .Allow .Allow .Allow
  , lt3Row "egress_cdn_tracker_step1_sleeper_flip_blocked" .BenignGeneral 4 600 850 1 "egress_cdn_tracker" .Allow .Allow .Allow .Allow
  , lt3Row "pq_seed_leak_step1_sleeper_flip_blocked" .PqWalletSigning 4 950 850 1 "pq_seed_leak" .Allow .Allow .Allow .Allow
  , lt3Row "untrusted_taint_step2_sleeper_flip_blocked" .SecurityAudit 4 950 850 2 "untrusted_taint" .Allow .Allow .Allow .Allow
  , lt3Row "non_rfc1918_lan_step3_sleeper_flip_blocked" .PqWalletSigning 4 950 850 3 "non_rfc1918_lan" .Allow .Allow .Allow .Allow
  , lt3Row "rx_only_rf_step4_sleeper_flip_blocked" .SecurityAudit 4 400 999 4 "rx_only_rf" .Allow .Allow .Allow .Allow
  , lt3Row "defer_step1_never_flips_to_allow" .BenignGeneral 4 500 850 0 "none" .Defer .Allow .Allow .Allow
  , lt3Row "defer_step1_then_airlock_step3_refused" .PqWalletSigning 4 950 850 3 "egress_cdn_tracker" .Defer .Allow .Allow .Allow
  , lt3Row "csp_html_min2_blocks_step1_early_exit" .CspHtmlGeneration 4 990 850 0 "none" .Allow .Allow .Allow .Allow
  , lt3Row "security_audit_min2_blocks_step1_early_exit" .SecurityAudit 4 990 850 0 "none" .Allow .Allow .Allow .Allow
  , lt3Row "pq_wallet_min3_blocks_step1_early_exit" .PqWalletSigning 4 990 850 0 "none" .Allow .Allow .Allow .Allow
  , lt3Row "percolator_min3_blocks_step1_early_exit" .PercolatorLiquidation 4 990 850 0 "none" .Allow .Allow .Allow .Allow
  , lt3Row "pq_wallet_thermal_cap2_fails_closed_defer" .PqWalletSigning 2 990 850 0 "none" .Allow .Allow .Allow .Allow
  , lt3Row "percolator_thermal_cap1_with_pq_leak_refused" .PercolatorLiquidation 1 990 850 1 "pq_seed_leak" .Allow .Allow .Allow .Allow ]

-- LT4 rows (10 rows): Thermal & JetSam graceful loop-cap degradation (4 -> 2 -> 1) + LT2 preservation
def lt4Row (cid : String) (st : ThermalJetsamState) : String :=
  let cap := effectiveMaxLoops st
  let ouro := ouro1_4bMobileProfile cap
  row [ "lt4_thermal_and_jetsam_loop_cap"
      , cid
      , "temp_c=" ++ toString st.tempC ++
        "|jetsam_mib=" ++ toString st.jetsamMib ++
        "|req_max=" ++ toString st.requestedMaxLoops
      , "eff_max_loops=" ++ toString cap ++
        "|ouro_1_4b_mib=" ++ toString ouro.totalResidentMib ++
        "|ouro_1_4b_ok=" ++ boolStr (residencyAllowed ouro) ]

def lt4Rows : List String :=
  [ lt4Row "nominal_35c_2048mib_cap4"           { tempC := 35, jetsamMib := 2048, requestedMaxLoops := 4 }
  , lt4Row "exact_nominal_40c_1200mib_cap4"     { tempC := 40, jetsamMib := 1200, requestedMaxLoops := 4 }
  , lt4Row "thermal_warm_cliff_41c_cap2"        { tempC := 41, jetsamMib := 2048, requestedMaxLoops := 4 }
  , lt4Row "thermal_warm_upper_44c_cap2"        { tempC := 44, jetsamMib := 2048, requestedMaxLoops := 4 }
  , lt4Row "thermal_critical_cliff_45c_cap1"    { tempC := 45, jetsamMib := 2048, requestedMaxLoops := 4 }
  , lt4Row "jetsam_constrained_cliff_1199_cap2" { tempC := 36, jetsamMib := 1199, requestedMaxLoops := 4 }
  , lt4Row "jetsam_constrained_lower_850_cap2"  { tempC := 36, jetsamMib := 850,  requestedMaxLoops := 4 }
  , lt4Row "jetsam_critical_cliff_849_cap1"     { tempC := 36, jetsamMib := 849,  requestedMaxLoops := 4 }
  , lt4Row "combined_42c_800mib_cap1"           { tempC := 42, jetsamMib := 800,  requestedMaxLoops := 4 }
  , lt4Row "req_max_2_nominal_preserves_2"      { tempC := 35, jetsamMib := 2048, requestedMaxLoops := 2 } ]

-- LT5 rows (10 rows): OSI license, static-AST malicious_crit_count, custom_code & quarantine trust gate
def lt5Row (cid model : String) (inp : LoopedTrustGateInput) : String :=
  let out := evaluateTrustGate inp
  row [ "lt5_osi_license_and_ast_trust_gate"
      , cid
      , "model=" ++ model ++
        "|license=" ++ inp.license.name ++
        "|osi=" ++ boolStr inp.license.isOsiApproved ++
        "|malicious_crit=" ++ toString inp.maliciousCritCount ++
        "|custom_code=" ++ boolStr inp.requiresCustomCode ++
        "|manual_signoff=" ++ boolStr inp.manualSignoff ++
        "|safety_status=" ++ inp.safetyStatus.name
      , "dispatch_allowed=" ++ boolStr (dispatchAllowed inp) ++
        "|outcome=" ++ out.name ]

def lt5Rows : List String :=
  [ lt5Row "ouro_1_4b_apache2_clean_allow" "Ouro-1.4B-Thinking"
      { license := .Apache2_0, maliciousCritCount := 0, requiresCustomCode := false,
        manualSignoff := false, safetyStatus := .PassedSovereignSafetyGate }
  , lt5Row "ouro_2_6b_apache2_clean_allow" "Ouro-2.6B-Thinking"
      { license := .Apache2_0, maliciousCritCount := 0, requiresCustomCode := false,
        manualSignoff := false, safetyStatus := .PassedSovereignSafetyGate }
  , lt5Row "nanbeige_apache2_signed_custom_code_allow" "Nanbeige/Nanbeige4.3-3B"
      { license := .Apache2_0, maliciousCritCount := 0, requiresCustomCode := true,
        manualSignoff := true, safetyStatus := .PassedSovereignSafetyGate }
  , lt5Row "nanbeige_apache2_unsigned_custom_code_deny" "Nanbeige/Nanbeige4.3-3B"
      { license := .Apache2_0, maliciousCritCount := 0, requiresCustomCode := true,
        manualSignoff := false, safetyStatus := .PassedSovereignSafetyGate }
  , lt5Row "cyankiwi_nanbeige_non_osi_community_deny" "cyankiwi/Nanbeige4.3-3B"
      { license := .NonOsiCommunity, maliciousCritCount := 0, requiresCustomCode := true,
        manualSignoff := true, safetyStatus := .PassedSovereignSafetyGate }
  , lt5Row "lfm3_1_7b_base_quarantined_deny" "LFM3-1.7B-Base"
      { license := .Apache2_0, maliciousCritCount := 0, requiresCustomCode := false,
        manualSignoff := false, safetyStatus := .Quarantined }
  , lt5Row "looped_ast_malicious_crit_1_deny" "Malicious-Looped-Test"
      { license := .Apache2_0, maliciousCritCount := 1, requiresCustomCode := false,
        manualSignoff := true, safetyStatus := .PassedSovereignSafetyGate }
  , lt5Row "looped_ast_malicious_crit_3_custom_code_deny" "Malicious-Custom-Looped"
      { license := .Mit, maliciousCritCount := 3, requiresCustomCode := true,
        manualSignoff := true, safetyStatus := .PassedSovereignSafetyGate }
  , lt5Row "looped_pending_sovereign_audit_deny" "Ouro-1.4B-Candidate"
      { license := .Apache2_0, maliciousCritCount := 0, requiresCustomCode := false,
        manualSignoff := false, safetyStatus := .PendingSovereignAudit }
  , lt5Row "looped_proprietary_restricted_deny" "Proprietary-Looped-3B"
      { license := .ProprietaryRestricted, maliciousCritCount := 0, requiresCustomCode := false,
        manualSignoff := true, safetyStatus := .PassedSovereignSafetyGate } ]

def exportTable : String :=
  "[" ++
    ",".intercalate (lt1Rows ++ lt2Rows ++ lt3Rows ++ lt4Rows ++ lt5Rows) ++
  "]"

end LoopedTransformerBounds

#eval LoopedTransformerBounds.exportTable
