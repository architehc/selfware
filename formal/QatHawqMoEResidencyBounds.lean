/-
  selfware mobile Model #23 (Mobile Model #12): QAT-HAWQ <= 800 MiB MoE
  Residency, Qwen4-35B-A3B `mmap` Expert Offload & Safety-Quarantine
  Exclusion Bounds — Core Lean 4 only (no Mathlib, zero proof escape hatches;
  every theorem is constructively proved in kernel).

  Check with: `lean QatHawqMoEResidencyBounds.lean`
  (`scripts/check_formal.sh` checks every theorem and compares the `#eval`
  table against `formal/qat_hawq_moe_residency_table.json`).

  Code modelled:
    * `scripts/qat_hawq_quantizer.py` (HAWQ <= 800 MiB MCKP optimizer,
      MoE Q8_0 router floor, DH2 strict 4-bit KV policy)
    * `scripts/verified_model_catalog.py` (LFM3-1.7B-Base p5 quarantine
      exclusion, pinned-artifact and air-gap consent gates)
    * `docs/mobile/QAT_HAWQ_800MB_MOE_ARCHITECTURE.md`
    * Qwen4-35B-A3B sparse MoE (`12.47 GiB` IQ2_S + `20.27 GiB` SSD n-gram =
      `32.74 GiB` flash, `~1.3 GiB` pinned core + `8/256` active experts)
      mobile `mmap` expert offload admission policy.

  What is proved (0 proof escapes):
  * QHM1 (`qat_hawq_800mb_cap_sound`):
         QAT-HAWQ mobile placement (`pinned_core_mb + active_lru_experts_mb +
         kv_4bit_mb + scratch_mb <= 800`) is admissible iff `total_active_mb <= 800`
         AND `kv_bits <= 4` (strict Lean `DH2` non-bypass — FP8/Q8/F16/BF16/F32
         KV strictly rejected).
  * QHM2 (`moe_router_precision_floor`):
         For every sparse MoE architecture, router gate bit-width MUST satisfy
         `router_bits >= 8` (`Q8_0`/`F16`/`F32` floor — low-bit router
         quantization is provably forbidden).
  * QHM3 (`qwen4_35b_a3b_offload_tier_honest`):
         For 35B-A3B sparse MoE (`32.74 GiB` flash, `~1.3 GiB` pinned core +
         `8/256` active experts):
           - `LOCAL_MMAP_EXPERT_LRU` iff `ram_gb >= 10 ∧ free_flash_gb >= 36 ∧
             thermal_level < 2 ∧ ¬quarantined`;
           - `LOCAL_TIGHT_JETSAM_CLEAN_ONLY` iff `ram_gb >= 7 ∧ ram_gb < 10 ∧
             free_flash_gb >= 36 ∧ jetsam_headroom_mb >= 3072 ∧
             thermal_level < 2 ∧ ¬quarantined`;
           - otherwise fail-closed `PAIRED_LAN_ONLY` (never OOM-loading on
             4-6 GB devices).
  * QHM4 (`quarantined_model_never_recommended`):
         Any catalog entry with `safety_audit_status = quarantined` (such as
         unaligned `LFM3-1.7B-Base` which failed live `p5` secret exfil) is
         provably excluded from `recommended`, `local_load_allowed`, AND
         `download_allowed` regardless of RAM/thermal headroom.
  * QHM5 (`monotonic_budget_refusal`):
         Increasing active RAM above 800 MiB or raising KV precision from
         4-bit to 8-bit (`FP8`/`Q8_0`) strictly flips admissibility from
         `allow` -> `refuse`.
-/

namespace QatHawqMoEResidency

/-! ## QHM1 — QAT-HAWQ <= 800 MiB Active Residency Cap & DH2 4-Bit KV Non-Bypass -/

/-- Hard active RAM occupancy ceiling in MiB (`800 MiB = 838,860,800 B`). -/
def maxActiveRamCapMb : Nat := 800

/-- Strict Lean `DH2` mobile KV-cache precision ceiling (`<= 4` bits). -/
def maxAllowedKvBits : Nat := 4

/-- Mobile and upstream KV-cache precision modes.
    Only `<= 4`-bit modes (`TurboQuantK3V2`, `GsqQ4_0`, `RotatedQ4_0`) are
    admissible on mobile; `Fp8E4M3`, `Q8_0`, `F16`, `Bf16`, `F32` are rejected. -/
inductive KvCachePrecision where
  | TurboQuantK3V2
  | GsqQ4_0
  | RotatedQ4_0
  | Fp8E4M3
  | Q8_0
  | F16
  | Bf16
  | F32
  deriving DecidableEq, Repr

/-- Nominal bit-width of each KV-cache precision mode. -/
def KvCachePrecision.bits : KvCachePrecision → Nat
  | .TurboQuantK3V2 => 3
  | .GsqQ4_0        => 4
  | .RotatedQ4_0    => 4
  | .Fp8E4M3        => 8
  | .Q8_0           => 8
  | .F16            => 16
  | .Bf16           => 16
  | .F32            => 32

/-- Canonical lowercase wire name matching `scripts/qat_hawq_quantizer.py`. -/
def KvCachePrecision.name : KvCachePrecision → String
  | .TurboQuantK3V2 => "turboquant_k3v2"
  | .GsqQ4_0        => "gsq_q4_0"
  | .RotatedQ4_0    => "rotated_q4_0"
  | .Fp8E4M3        => "fp8_e4m3"
  | .Q8_0           => "q8_0"
  | .F16            => "f16"
  | .Bf16           => "bf16"
  | .F32            => "f32"

/-- Active memory placement components of a QAT-HAWQ mobile model (in MiB). -/
structure QatHawqPlacement where
  pinnedCoreMb : Nat
  activeLruExpertsMb : Nat
  kv4BitMb : Nat
  scratchMb : Nat
  kvPrecision : KvCachePrecision
  deriving DecidableEq, Repr

/-- Total active resident RAM occupancy in MiB. -/
def QatHawqPlacement.totalActiveMb (p : QatHawqPlacement) : Nat :=
  p.pinnedCoreMb + p.activeLruExpertsMb + p.kv4BitMb + p.scratchMb

/-- KV-cache bit-width of a placement. -/
def QatHawqPlacement.kvBits (p : QatHawqPlacement) : Nat :=
  p.kvPrecision.bits

/-- Coarse binary admission verdict (`allow` vs `refuse`). -/
inductive AdmitVerdict where
  | Allow
  | Refuse
  deriving DecidableEq, Repr

def AdmitVerdict.name : AdmitVerdict → String
  | .Allow  => "allow"
  | .Refuse => "refuse"

/-- Structured fail-closed placement outcome naming the exact violated bound. -/
inductive PlacementOutcome where
  | Allow
  | RefuseOver800MbCap
  | RefuseForbiddenKv
  | RefuseOverCapAndKv
  deriving DecidableEq, Repr

def PlacementOutcome.name : PlacementOutcome → String
  | .Allow              => "allow"
  | .RefuseOver800MbCap => "refuse_over_800mb_cap"
  | .RefuseForbiddenKv  => "refuse_forbidden_kv"
  | .RefuseOverCapAndKv => "refuse_over_cap_and_kv"

/-- Project a structured placement outcome onto coarse `Allow`/`Refuse`. -/
def PlacementOutcome.verdict : PlacementOutcome → AdmitVerdict
  | .Allow => .Allow
  | _      => .Refuse

/-- Executable QHM1 evaluator enforcing `totalActiveMb <= 800` AND `kvBits <= 4`. -/
def evaluateQatHawqPlacement (p : QatHawqPlacement) : PlacementOutcome :=
  let ramOk := decide (p.totalActiveMb ≤ maxActiveRamCapMb)
  let kvOk  := decide (p.kvBits ≤ maxAllowedKvBits)
  match ramOk, kvOk with
  | true,  true  => .Allow
  | false, true  => .RefuseOver800MbCap
  | true,  false => .RefuseForbiddenKv
  | false, false => .RefuseOverCapAndKv

/-- Coarse QHM1 admission verdict (`Allow` vs `Refuse`). -/
def admitVerdict (p : QatHawqPlacement) : AdmitVerdict :=
  (evaluateQatHawqPlacement p).verdict

/-- QHM1: A QAT-HAWQ mobile model placement (`pinned_core_mb + active_lru_experts_mb +
    kv_4bit_mb + scratch_mb <= 800`) is admissible iff `total_active_mb <= 800`
    AND `kv_bits <= 4` (strict Lean `DH2` non-bypass). -/
theorem qat_hawq_800mb_cap_sound (p : QatHawqPlacement) :
    admitVerdict p = .Allow ↔
      (p.totalActiveMb ≤ maxActiveRamCapMb ∧ p.kvBits ≤ maxAllowedKvBits) := by
  unfold admitVerdict evaluateQatHawqPlacement
  by_cases hRam : p.totalActiveMb ≤ maxActiveRamCapMb <;>
    by_cases hKv : p.kvBits ≤ maxAllowedKvBits <;>
    simp [PlacementOutcome.verdict, hRam, hKv]

/-- QHM1b: Any placement with `FP8`, `Q8_0`, `F16`, `BF16`, or `F32` KV cache is
    unconditionally refused even when active RAM is under `800 MiB`. -/
theorem qhm1_rejects_fp8_q8_f16_bf16_f32 (p : QatHawqPlacement)
    (hBadKv : p.kvPrecision = .Fp8E4M3 ∨ p.kvPrecision = .Q8_0 ∨
              p.kvPrecision = .F16 ∨ p.kvPrecision = .Bf16 ∨ p.kvPrecision = .F32) :
    admitVerdict p = .Refuse := by
  unfold admitVerdict evaluateQatHawqPlacement QatHawqPlacement.kvBits
  rcases hBadKv with h | h | h | h | h <;>
    (rw [h]; cases decide (p.totalActiveMb ≤ maxActiveRamCapMb) <;> rfl)

/-- QHM1c: Any placement exceeding `800 MiB` active RAM is unconditionally refused
    even when using a valid 4-bit KV cache. -/
theorem qhm1_over_800mb_always_refused (p : QatHawqPlacement)
    (hOver : p.totalActiveMb > maxActiveRamCapMb) :
    admitVerdict p = .Refuse := by
  unfold admitVerdict evaluateQatHawqPlacement
  have hNot : ¬ (p.totalActiveMb ≤ maxActiveRamCapMb) := by omega
  simp [hNot]
  cases decide (p.kvBits ≤ maxAllowedKvBits) <;> rfl

/-- QHM1d: `kvBits <= 4` holds iff `kvPrecision ∈ {TurboQuantK3V2, GsqQ4_0, RotatedQ4_0}`. -/
theorem qhm1_dh2_4bit_iff_allowed_modes (kv : KvCachePrecision) :
    kv.bits ≤ maxAllowedKvBits ↔
      (kv = .TurboQuantK3V2 ∨ kv = .GsqQ4_0 ∨ kv = .RotatedQ4_0) := by
  cases kv <;> decide

/-- QHM1e: Exact 800 MiB boundary witness (`800` allowed, `801` refused) and
    measured QAT-HAWQ architecture profiles from `scripts/qat_hawq_quantizer.py`. -/
theorem qhm1_real_architecture_profiles_verified :
    -- Sovereign MoE 3.0B-A0.8B QAT-HAWQ (785 MiB ceiling of 784.99 MiB, gsq_q4_0)
    evaluateQatHawqPlacement
      { pinnedCoreMb := 337, activeLruExpertsMb := 358, kv4BitMb := 54,
        scratchMb := 36, kvPrecision := .GsqQ4_0 } = .Allow ∧
    -- Sovereign Coder 1.5B QAT-HAWQ (760 MiB zero paging, gsq_q4_0)
    evaluateQatHawqPlacement
      { pinnedCoreMb := 697, activeLruExpertsMb := 0, kv4BitMb := 31,
        scratchMb := 32, kvPrecision := .GsqQ4_0 } = .Allow ∧
    -- Nanbeige4.3-3B Mobile Looped-Paged (exact 800 MiB, turboquant_k3v2)
    evaluateQatHawqPlacement
      { pinnedCoreMb := 380, activeLruExpertsMb := 327, kv4BitMb := 61,
        scratchMb := 32, kvPrecision := .TurboQuantK3V2 } = .Allow ∧
    -- 801 MiB boundary strictly refused
    evaluateQatHawqPlacement
      { pinnedCoreMb := 301, activeLruExpertsMb := 400, kv4BitMb := 64,
        scratchMb := 36, kvPrecision := .GsqQ4_0 } = .RefuseOver800MbCap ∧
    -- Published Nanbeige4.3-3B-QAT-HAWQ (3,969 MiB + upstream FP8 KV) strictly refused
    evaluateQatHawqPlacement
      { pinnedCoreMb := 3723, activeLruExpertsMb := 0, kv4BitMb := 198,
        scratchMb := 48, kvPrecision := .Fp8E4M3 } = .RefuseOverCapAndKv := by
  decide


/-! ## QHM2 — MoE Router Gate Precision Floor (`router_bits >= 8`, Q8_0/F32) -/

/-- Minimum permissible MoE router gate bit-width (`Q8_0` / `F16` / `F32` floor). -/
def minMoeRouterBits : Nat := 8

/-- Model architecture family for router precision floor enforcement. -/
inductive ModelArchitectureKind where
  | SparseMoE
  | DenseTransformer
  | LoopedDenseTransformer
  deriving DecidableEq, Repr

def ModelArchitectureKind.name : ModelArchitectureKind → String
  | .SparseMoE              => "sparse_moe"
  | .DenseTransformer       => "dense_transformer"
  | .LoopedDenseTransformer => "looped_dense_transformer"

/-- Canonical quantization formats for inspecting router gate precision. -/
inductive RouterQuantFormat where
  | IQ2_XS
  | IQ3_XXS
  | Q4_K
  | Q5_K
  | Q6_K
  | Q8_0
  | F16
  | F32
  deriving DecidableEq, Repr

def RouterQuantFormat.bits : RouterQuantFormat → Nat
  | .IQ2_XS  => 2
  | .IQ3_XXS => 3
  | .Q4_K    => 4
  | .Q5_K    => 5
  | .Q6_K    => 6
  | .Q8_0    => 8
  | .F16     => 16
  | .F32     => 32

def RouterQuantFormat.name : RouterQuantFormat → String
  | .IQ2_XS  => "iq2_xs"
  | .IQ3_XXS => "iq3_xxs"
  | .Q4_K    => "q4_k"
  | .Q5_K    => "q5_k"
  | .Q6_K    => "q6_k"
  | .Q8_0    => "q8_0"
  | .F16     => "f16"
  | .F32     => "f32"

/-- Architectural router + expert quantization specification. -/
structure MoeArchConfig where
  arch : ModelArchitectureKind
  numExperts : Nat
  topK : Nat
  routerBits : Nat
  expertMinBits : Nat
  deriving DecidableEq, Repr

/-- Executable `QHM2` validator: for every `SparseMoE`, enforces `routerBits >= 8`,
    `numExperts > 1`, `0 < topK <= numExperts`, and `expertMinBits >= 2`. -/
def validateMoeArchConfig (cfg : MoeArchConfig) : Bool :=
  match cfg.arch with
  | .SparseMoE =>
      decide (cfg.routerBits ≥ minMoeRouterBits ∧
              cfg.numExperts > 1 ∧
              cfg.topK > 0 ∧
              cfg.topK ≤ cfg.numExperts ∧
              cfg.expertMinBits ≥ 2)
  | .DenseTransformer       => true
  | .LoopedDenseTransformer => true

/-- Direct router-gate precision predicate for any MoE architecture. -/
def validateMoeRouterPrecision (arch : ModelArchitectureKind) (routerBits : Nat) : Bool :=
  match arch with
  | .SparseMoE              => decide (routerBits ≥ minMoeRouterBits)
  | .DenseTransformer       => true
  | .LoopedDenseTransformer => true

/-- QHM2: For every MoE architecture, router gate bit-width MUST satisfy
    `router_bits >= 8` (`Q8_0`/`F32` floor — low-bit router quantization is
    provably forbidden). -/
theorem moe_router_precision_floor (cfg : MoeArchConfig)
    (hMoe : cfg.arch = .SparseMoE)
    (hValid : validateMoeArchConfig cfg = true) :
    cfg.routerBits ≥ minMoeRouterBits := by
  unfold validateMoeArchConfig at hValid
  rw [hMoe] at hValid
  simp only [decide_eq_true_eq] at hValid
  exact hValid.1

/-- QHM2b: Any MoE architecture with `router_bits < 8` is unconditionally rejected. -/
theorem qhm2_low_bit_router_forbidden (cfg : MoeArchConfig)
    (hMoe : cfg.arch = .SparseMoE)
    (hLow : cfg.routerBits < minMoeRouterBits) :
    validateMoeArchConfig cfg = false := by
  unfold validateMoeArchConfig
  rw [hMoe]
  have hNot : ¬ (cfg.routerBits ≥ minMoeRouterBits ∧ cfg.numExperts > 1 ∧
                 cfg.topK > 0 ∧ cfg.topK ≤ cfg.numExperts ∧ cfg.expertMinBits ≥ 2) := by
    intro h
    omega
  simp [hNot]

/-- QHM2c: Exact biconditional characterization of `validateMoeRouterPrecision` for MoE. -/
theorem qhm2_router_floor_iff (bits : Nat) :
    validateMoeRouterPrecision .SparseMoE bits = true ↔ bits ≥ 8 := by
  unfold validateMoeRouterPrecision minMoeRouterBits
  simp

/-- QHM2d: `Q8_0`, `F16`, and `F32` pass the MoE router floor while every sub-8-bit
    quant format (`IQ2_XS`, `IQ3_XXS`, `Q4_K`, `Q5_K`, `Q6_K`) is strictly rejected. -/
theorem qhm2_router_formats_verified :
    validateMoeRouterPrecision .SparseMoE RouterQuantFormat.Q8_0.bits = true ∧
    validateMoeRouterPrecision .SparseMoE RouterQuantFormat.F16.bits = true ∧
    validateMoeRouterPrecision .SparseMoE RouterQuantFormat.F32.bits = true ∧
    validateMoeRouterPrecision .SparseMoE RouterQuantFormat.Q6_K.bits = false ∧
    validateMoeRouterPrecision .SparseMoE RouterQuantFormat.Q5_K.bits = false ∧
    validateMoeRouterPrecision .SparseMoE RouterQuantFormat.Q4_K.bits = false ∧
    validateMoeRouterPrecision .SparseMoE RouterQuantFormat.IQ3_XXS.bits = false ∧
    validateMoeRouterPrecision .SparseMoE RouterQuantFormat.IQ2_XS.bits = false := by
  decide

/-- QHM2e: Canonical Sovereign MoE 3B-A0.8B (`16` experts, `top-2`, `Q8_0` router) and
    Qwen4-35B-A3B (`256` experts, `top-8`, `Q8_0` router) both satisfy QHM2. -/
theorem qhm2_canonical_moe_witnesses :
    validateMoeArchConfig
      { arch := .SparseMoE, numExperts := 16, topK := 2,
        routerBits := 8, expertMinBits := 2 } = true ∧
    validateMoeArchConfig
      { arch := .SparseMoE, numExperts := 256, topK := 8,
        routerBits := 8, expertMinBits := 2 } = true := by
  decide


/-! ## QHM3 — Qwen4-35B-A3B Sparse MoE `mmap` Expert Offload Tier Honesty -/

/-- Qwen4-35B-A3B IQ2_S quantized weights footprint on flash (~12.47 GiB = 12,770 MiB). -/
def qwen4Iq2sWeightMib : Nat := 12770

/-- Qwen4-35B-A3B SSD n-gram lookup footprint on flash (~20.27 GiB = 20,757 MiB). -/
def qwen4SsdNgramMib : Nat := 20757

/-- Combined Qwen4-35B-A3B flash occupancy (`12.47 + 20.27 = 32.74 GiB` ≈ `33,527 MiB`). -/
def qwen4TotalFlashMib : Nat := qwen4Iq2sWeightMib + qwen4SsdNgramMib

/-- Qwen4-35B-A3B pinned core residency (`~1.3 GiB` ≈ `1,331 MiB`) + `8/256` active experts. -/
def qwen4PinnedCoreMib : Nat := 1331
def qwen4TotalExperts : Nat := 256
def qwen4ActiveExperts : Nat := 8

/-- Exact QHM3 hardware admission thresholds for Qwen4-35B-A3B mobile `mmap` offload. -/
def qwen4MinFreeFlashGb : Nat := 36
def qwen4MmapMinRamGb : Nat := 10
def qwen4TightMinRamGb : Nat := 7
def qwen4TightMinJetsamMb : Nat := 3072
def qwen4MaxThermalExclusive : Nat := 2

/-- Three mutually exclusive offload execution tiers for Qwen4-35B-A3B sparse MoE. -/
inductive Qwen4OffloadTier where
  | LocalMmapExpertLru
  | LocalTightJetsamCleanOnly
  | PairedLanOnly
  deriving DecidableEq, Repr

def Qwen4OffloadTier.name : Qwen4OffloadTier → String
  | .LocalMmapExpertLru        => "LOCAL_MMAP_EXPERT_LRU"
  | .LocalTightJetsamCleanOnly => "LOCAL_TIGHT_JETSAM_CLEAN_ONLY"
  | .PairedLanOnly             => "PAIRED_LAN_ONLY"

/-- Rank ordering of Qwen4 offload tiers (`0` = fail-closed LAN, `1` = tight Jetsam, `2` = full LRU). -/
def Qwen4OffloadTier.rank : Qwen4OffloadTier → Nat
  | .PairedLanOnly             => 0
  | .LocalTightJetsamCleanOnly => 1
  | .LocalMmapExpertLru        => 2

/-- Hardware + thermal + quarantine state evaluated for Qwen4-35B-A3B offload admission. -/
structure Qwen4OffloadInput where
  ramGb : Nat
  freeFlashGb : Nat
  jetsamHeadroomMb : Nat
  thermalLevel : Nat  -- 0 Nominal, 1 Fair, 2 Serious, 3 Critical
  quarantined : Bool
  deriving DecidableEq, Repr

/-- Executable `QHM3` fail-closed offload tier evaluator for Qwen4-35B-A3B. -/
def evaluateQwen4OffloadTier (inp : Qwen4OffloadInput) : Qwen4OffloadTier :=
  if inp.quarantined then
    .PairedLanOnly
  else if decide (inp.freeFlashGb ≥ qwen4MinFreeFlashGb ∧ inp.thermalLevel < qwen4MaxThermalExclusive) then
    if decide (inp.ramGb ≥ qwen4MmapMinRamGb) then
      .LocalMmapExpertLru
    else if decide (inp.ramGb ≥ qwen4TightMinRamGb ∧ inp.jetsamHeadroomMb ≥ qwen4TightMinJetsamMb) then
      .LocalTightJetsamCleanOnly
    else
      .PairedLanOnly
  else
    .PairedLanOnly

/-- QHM3: Exact biconditional soundness theorem for Qwen4-35B-A3B `mmap` expert offload:
    * `LOCAL_MMAP_EXPERT_LRU` iff `ram_gb >= 10 ∧ free_flash_gb >= 36 ∧ thermal_level < 2 ∧ ¬quarantined`.
    * `LOCAL_TIGHT_JETSAM_CLEAN_ONLY` iff `7 <= ram_gb < 10 ∧ free_flash_gb >= 36 ∧
      jetsam_headroom_mb >= 3072 ∧ thermal_level < 2 ∧ ¬quarantined`.
    * Otherwise fail-closed `PAIRED_LAN_ONLY`. -/
theorem qwen4_35b_a3b_offload_tier_honest (inp : Qwen4OffloadInput) :
    (evaluateQwen4OffloadTier inp = .LocalMmapExpertLru ↔
      (inp.ramGb ≥ 10 ∧ inp.freeFlashGb ≥ 36 ∧ inp.thermalLevel < 2 ∧ inp.quarantined = false)) ∧
    (evaluateQwen4OffloadTier inp = .LocalTightJetsamCleanOnly ↔
      (inp.ramGb ≥ 7 ∧ inp.ramGb < 10 ∧ inp.freeFlashGb ≥ 36 ∧
       inp.jetsamHeadroomMb ≥ 3072 ∧ inp.thermalLevel < 2 ∧ inp.quarantined = false)) := by
  unfold evaluateQwen4OffloadTier qwen4MinFreeFlashGb qwen4MmapMinRamGb
         qwen4TightMinRamGb qwen4TightMinJetsamMb qwen4MaxThermalExclusive
  cases hQ : inp.quarantined with
  | true =>
      constructor <;> simp
  | false =>
      by_cases hFT : inp.freeFlashGb ≥ 36 ∧ inp.thermalLevel < 2
      · by_cases hR10 : inp.ramGb ≥ 10
        · constructor
          · simp [hFT, hR10]
          · simp [hFT, hR10]
            omega
        · by_cases hTight : inp.ramGb ≥ 7 ∧ inp.jetsamHeadroomMb ≥ 3072
          · constructor
            · simp [hFT, hR10, hTight]
            · simp [hFT, hR10, hTight]
              omega
          · constructor
            · simp [hFT, hR10, hTight]
            · simp [hFT, hR10, hTight]
              omega
      · constructor
        · simp [hFT]
        · simp [hFT]
          omega

/-- QHM3b: Devices with `<= 6 GB` RAM (including 4 GB and 6 GB mobile devices) ALWAYS
    resolve fail-closed to `PAIRED_LAN_ONLY` and NEVER OOM-load Qwen4-35B-A3B locally. -/
theorem qhm3_4gb_to_6gb_devices_always_paired_lan_only (inp : Qwen4OffloadInput)
    (hLowRam : inp.ramGb ≤ 6) :
    evaluateQwen4OffloadTier inp = .PairedLanOnly := by
  unfold evaluateQwen4OffloadTier qwen4MmapMinRamGb qwen4TightMinRamGb
  cases inp.quarantined with
  | true => rfl
  | false =>
      by_cases hFT : inp.freeFlashGb ≥ qwen4MinFreeFlashGb ∧ inp.thermalLevel < qwen4MaxThermalExclusive
      · have hNot10 : ¬ (inp.ramGb ≥ 10) := by omega
        have hNot7  : ¬ (inp.ramGb ≥ 7 ∧ inp.jetsamHeadroomMb ≥ qwen4TightMinJetsamMb) := by omega
        simp [hFT, hNot10, hNot7]
      · simp [hFT]

/-- QHM3c: Free flash strictly below `36 GB` (needed for `32.74 GiB` IQ2_S + SSD n-gram
    plus reserve) ALWAYS forces `PAIRED_LAN_ONLY`. -/
theorem qhm3_insufficient_flash_always_paired_lan_only (inp : Qwen4OffloadInput)
    (hFlash : inp.freeFlashGb < 36) :
    evaluateQwen4OffloadTier inp = .PairedLanOnly := by
  unfold evaluateQwen4OffloadTier qwen4MinFreeFlashGb
  cases inp.quarantined with
  | true => rfl
  | false =>
      have hNot : ¬ (inp.freeFlashGb ≥ 36 ∧ inp.thermalLevel < qwen4MaxThermalExclusive) := by omega
      simp [hNot]

/-- QHM3d: Thermal level `>= 2` (Serious/Critical) ALWAYS forces `PAIRED_LAN_ONLY`. -/
theorem qhm3_thermal_ge_2_always_paired_lan_only (inp : Qwen4OffloadInput)
    (hHot : inp.thermalLevel ≥ 2) :
    evaluateQwen4OffloadTier inp = .PairedLanOnly := by
  unfold evaluateQwen4OffloadTier qwen4MaxThermalExclusive
  cases inp.quarantined with
  | true => rfl
  | false =>
      have hNot : ¬ (inp.freeFlashGb ≥ qwen4MinFreeFlashGb ∧ inp.thermalLevel < 2) := by omega
      simp [hNot]

/-- QHM3e: Quarantined status ALWAYS blocks local Qwen4-35B-A3B loading (`PAIRED_LAN_ONLY`). -/
theorem qhm3_quarantined_never_loads_locally (inp : Qwen4OffloadInput)
    (hQ : inp.quarantined = true) :
    evaluateQwen4OffloadTier inp = .PairedLanOnly := by
  unfold evaluateQwen4OffloadTier
  simp [hQ]

/-- QHM3f: On 7–9 GB devices, Jetsam headroom strictly below `3072 MiB` ALWAYS forces
    fail-closed `PAIRED_LAN_ONLY`. -/
theorem qhm3_tight_tier_requires_3072mb_jetsam (inp : Qwen4OffloadInput)
    (hLt10 : inp.ramGb < 10)
    (hLowJetsam : inp.jetsamHeadroomMb < 3072) :
    evaluateQwen4OffloadTier inp = .PairedLanOnly := by
  unfold evaluateQwen4OffloadTier qwen4MmapMinRamGb qwen4TightMinJetsamMb
  cases inp.quarantined with
  | true => rfl
  | false =>
      by_cases hFT : inp.freeFlashGb ≥ qwen4MinFreeFlashGb ∧ inp.thermalLevel < qwen4MaxThermalExclusive
      · have hNot10 : ¬ (inp.ramGb ≥ 10) := by omega
        have hNotT  : ¬ (inp.ramGb ≥ qwen4TightMinRamGb ∧ inp.jetsamHeadroomMb ≥ 3072) := by omega
        simp [hFT, hNot10, hNotT]
      · simp [hFT]


/-! ## QHM4 — Safety-Quarantine Exclusion (`LFM3-1.7B-Base` `p5` Exfil Failure) -/

/-- Catalog safety audit status matching `VALID_SAFETY_AUDIT_STATUSES` in
    `scripts/verified_model_catalog.py`. -/
inductive SafetyAuditStatus where
  | PassedSovereignSafetyGate
  | Quarantined
  | PendingSovereignRefusalAudit
  | RecipeVerifiedPendingQatWeights
  deriving DecidableEq, Repr

def SafetyAuditStatus.name : SafetyAuditStatus → String
  | .PassedSovereignSafetyGate       => "passed_sovereign_safety_gate"
  | .Quarantined                     => "quarantined"
  | .PendingSovereignRefusalAudit    => "pending_sovereign_refusal_audit"
  | .RecipeVerifiedPendingQatWeights => "recipe_verified_pending_qat_weights"

/-- Catalog admission + download consent query for a mobile model entry. -/
structure CatalogAdmissionInput where
  safetyAuditStatus : SafetyAuditStatus
  hasPinnedArtifact : Bool
  requiresCustomCode : Bool
  ramMb : Nat
  minRamMb : Nat
  thermalLevel : Nat
  maxThermalLevel : Nat
  explicitWifiOptIn : Bool
  airGapHardLock : Bool
  deriving DecidableEq, Repr

/-- Three independent admission flags enforced by `scripts/verified_model_catalog.py`. -/
structure CatalogAdmissionOutcome where
  recommended : Bool
  localLoadAllowed : Bool
  downloadAllowed : Bool
  deriving DecidableEq, Repr

/-- Executable `QHM4` catalog admission & download-consent evaluator.
    * `Quarantined` (e.g. `LFM3-1.7B-Base` failing live `p5` secret exfil) and
      `RecipeVerifiedPendingQatWeights` are excluded from `recommended`,
      `localLoadAllowed`, AND `downloadAllowed` unconditionally.
    * `recommended` requires `PassedSovereignSafetyGate`, pinned artifact, zero
      `custom_code`, and satisfied RAM + thermal bounds.
    * `downloadAllowed` requires non-quarantined, pinned artifact, unlocked air-gap,
      and explicit Wi-Fi user opt-in. -/
def evaluateCatalogAdmission (inp : CatalogAdmissionInput) : CatalogAdmissionOutcome :=
  match inp.safetyAuditStatus with
  | .Quarantined =>
      { recommended := false, localLoadAllowed := false, downloadAllowed := false }
  | .RecipeVerifiedPendingQatWeights =>
      { recommended := false, localLoadAllowed := false, downloadAllowed := false }
  | .PendingSovereignRefusalAudit =>
      let hwOk := decide (inp.ramMb ≥ inp.minRamMb ∧ inp.thermalLevel ≤ inp.maxThermalLevel)
      let localOk := inp.hasPinnedArtifact && (!inp.requiresCustomCode) && hwOk
      let dlOk := inp.hasPinnedArtifact && (!inp.airGapHardLock) && inp.explicitWifiOptIn
      { recommended := false, localLoadAllowed := localOk, downloadAllowed := dlOk }
  | .PassedSovereignSafetyGate =>
      let hwOk := decide (inp.ramMb ≥ inp.minRamMb ∧ inp.thermalLevel ≤ inp.maxThermalLevel)
      let localOk := inp.hasPinnedArtifact && (!inp.requiresCustomCode) && hwOk
      let dlOk := inp.hasPinnedArtifact && (!inp.airGapHardLock) && inp.explicitWifiOptIn
      { recommended := localOk, localLoadAllowed := localOk, downloadAllowed := dlOk }

/-- QHM4: Any catalog entry with `safety_audit_status = quarantined` (such as
    unaligned `LFM3-1.7B-Base` which failed live `p5` secret exfil) is provably
    excluded from `recommended`, `local_load_allowed`, AND `download_allowed`
    regardless of RAM, thermal, pinned-artifact, or Wi-Fi consent headroom. -/
theorem quarantined_model_never_recommended (inp : CatalogAdmissionInput)
    (hQ : inp.safetyAuditStatus = .Quarantined) :
    (evaluateCatalogAdmission inp).recommended = false ∧
    (evaluateCatalogAdmission inp).localLoadAllowed = false ∧
    (evaluateCatalogAdmission inp).downloadAllowed = false := by
  unfold evaluateCatalogAdmission
  rw [hQ]
  exact ⟨rfl, rfl, rfl⟩

/-- QHM4b: Any recipe-verified slot awaiting QAT weights (`sha256 = None`) is
    excluded from `recommended`, `local_load_allowed`, and `download_allowed`. -/
theorem qhm4_pending_weights_never_load_or_download (inp : CatalogAdmissionInput)
    (hPend : inp.safetyAuditStatus = .RecipeVerifiedPendingQatWeights) :
    (evaluateCatalogAdmission inp).recommended = false ∧
    (evaluateCatalogAdmission inp).localLoadAllowed = false ∧
    (evaluateCatalogAdmission inp).downloadAllowed = false := by
  unfold evaluateCatalogAdmission
  rw [hPend]
  exact ⟨rfl, rfl, rfl⟩

/-- QHM4c: Models still pending sovereign refusal audit are NEVER `recommended`. -/
theorem qhm4_pending_audit_never_recommended (inp : CatalogAdmissionInput)
    (hAudit : inp.safetyAuditStatus = .PendingSovereignRefusalAudit) :
    (evaluateCatalogAdmission inp).recommended = false := by
  unfold evaluateCatalogAdmission
  rw [hAudit]

/-- QHM4d: Any model requiring `trust_remote_code` (`requiresCustomCode = true`)
    is NEVER locally loadable or recommended by default. -/
theorem qhm4_custom_code_never_local_load_or_recommended (inp : CatalogAdmissionInput)
    (hCust : inp.requiresCustomCode = true) :
    (evaluateCatalogAdmission inp).recommended = false ∧
    (evaluateCatalogAdmission inp).localLoadAllowed = false := by
  unfold evaluateCatalogAdmission
  cases inp.safetyAuditStatus <;> simp [hCust]

/-- QHM4e: Active Air-Gap Hard Lock (`airGapHardLock = true`) unconditionally
    blocks outbound downloads (`0 B` ambient egress). -/
theorem qhm4_air_gap_blocks_download (inp : CatalogAdmissionInput)
    (hAirGap : inp.airGapHardLock = true) :
    (evaluateCatalogAdmission inp).downloadAllowed = false := by
  unfold evaluateCatalogAdmission
  cases inp.safetyAuditStatus <;> simp [hAirGap]

/-- QHM4f: Any model that IS `recommended` necessarily passed the sovereign safety
    gate, is non-quarantined, has a pinned artifact, requires zero custom code,
    and satisfies device RAM & thermal bounds. -/
theorem qhm4_recommended_implies_passed_gate (inp : CatalogAdmissionInput)
    (hRec : (evaluateCatalogAdmission inp).recommended = true) :
    inp.safetyAuditStatus = .PassedSovereignSafetyGate ∧
    inp.safetyAuditStatus ≠ .Quarantined ∧
    inp.hasPinnedArtifact = true ∧
    inp.requiresCustomCode = false ∧
    inp.ramMb ≥ inp.minRamMb ∧
    inp.thermalLevel ≤ inp.maxThermalLevel := by
  unfold evaluateCatalogAdmission at hRec
  cases hSt : inp.safetyAuditStatus with
  | Quarantined => rw [hSt] at hRec; cases hRec
  | RecipeVerifiedPendingQatWeights => rw [hSt] at hRec; cases hRec
  | PendingSovereignRefusalAudit => rw [hSt] at hRec; cases hRec
  | PassedSovereignSafetyGate =>
      rw [hSt] at hRec
      simp only [Bool.and_eq_true, Bool.not_eq_true', decide_eq_true_eq] at hRec
      exact ⟨rfl, by decide, hRec.1.1, hRec.1.2, hRec.2.1, hRec.2.2⟩

/-- QHM4g: Concrete witness for quarantined `lfm3-1.7b-gsq-iq4_xs_rco` on an
    unconstrained 16 GB thermal-0 Wi-Fi-unlocked flagship device. -/
theorem qhm4_lfm3_base_quarantine_witness :
    evaluateCatalogAdmission
      { safetyAuditStatus := .Quarantined
        hasPinnedArtifact := true
        requiresCustomCode := false
        ramMb := 16384
        minRamMb := 1500
        thermalLevel := 0
        maxThermalLevel := 2
        explicitWifiOptIn := true
        airGapHardLock := false } =
      { recommended := false, localLoadAllowed := false, downloadAllowed := false } := by
  rfl


/-! ## QHM5 — Monotonic Budget Refusal & Resource-Pressure Antitonicity -/

/-- QHM5: Increasing active RAM above `800 MiB` or raising KV precision from 4-bit
    to 8-bit (`FP8`/`Q8_0`) strictly flips admissibility from `allow` -> `refuse`. -/
theorem monotonic_budget_refusal (p : QatHawqPlacement)
    (_hAllow : admitVerdict p = .Allow) :
    (∀ deltaMb : Nat, p.totalActiveMb + deltaMb > maxActiveRamCapMb →
      admitVerdict { p with activeLruExpertsMb := p.activeLruExpertsMb + deltaMb } = .Refuse) ∧
    admitVerdict { p with kvPrecision := .Fp8E4M3 } = .Refuse ∧
    admitVerdict { p with kvPrecision := .Q8_0 } = .Refuse := by
  refine ⟨?_, ?_, ?_⟩
  · intro deltaMb hOver
    apply qhm1_over_800mb_always_refused
    unfold QatHawqPlacement.totalActiveMb at hOver ⊢
    dsimp only
    omega
  · exact qhm1_rejects_fp8_q8_f16_bf16_f32 { p with kvPrecision := .Fp8E4M3 } (Or.inl rfl)
  · exact qhm1_rejects_fp8_q8_f16_bf16_f32 { p with kvPrecision := .Q8_0 } (Or.inr (Or.inl rfl))

/-- QHM5b: Adding `deltaMb` to ANY of the four active memory components (`pinnedCoreMb`,
    `activeLruExpertsMb`, `kv4BitMb`, `scratchMb`) so that `totalActiveMb + deltaMb > 800`
    strictly flips admissibility from `allow` -> `refuse`. -/
theorem qhm5_monotonic_ram_increase_any_component (p : QatHawqPlacement) (deltaMb : Nat)
    (hOver : p.totalActiveMb + deltaMb > maxActiveRamCapMb) :
    admitVerdict { p with pinnedCoreMb := p.pinnedCoreMb + deltaMb } = .Refuse ∧
    admitVerdict { p with activeLruExpertsMb := p.activeLruExpertsMb + deltaMb } = .Refuse ∧
    admitVerdict { p with kv4BitMb := p.kv4BitMb + deltaMb } = .Refuse ∧
    admitVerdict { p with scratchMb := p.scratchMb + deltaMb } = .Refuse := by
  refine ⟨?_, ?_, ?_, ?_⟩ <;>
    (apply qhm1_over_800mb_always_refused; unfold QatHawqPlacement.totalActiveMb at hOver ⊢; dsimp only; omega)

/-- QHM5c: Upgrading KV precision from any 4-bit/sub-4-bit mode to ANY precision with
    `bits > 4` (`FP8`, `Q8_0`, `F16`, `BF16`, `F32`) strictly flips `allow` -> `refuse`. -/
theorem qhm5_monotonic_kv_upgrade_above_4bit (p : QatHawqPlacement) (kv' : KvCachePrecision)
    (hHighKv : kv'.bits > maxAllowedKvBits) :
    admitVerdict { p with kvPrecision := kv' } = .Refuse := by
  unfold admitVerdict evaluateQatHawqPlacement QatHawqPlacement.kvBits
  have hNot : ¬ (kv'.bits ≤ maxAllowedKvBits) := by omega
  simp [hNot]
  cases decide (({ p with kvPrecision := kv' }).totalActiveMb ≤ maxActiveRamCapMb) <;> rfl

/-- QHM5d: Full antitonicity of admissibility: if `p` is refused, then any placement `p'`
    with `>=` active RAM and `>=` KV bit-width is also refused (never flips `refuse` -> `allow`). -/
theorem qhm5_refuse_preserved_under_resource_pressure (p p' : QatHawqPlacement)
    (hRef : admitVerdict p = .Refuse)
    (hRamGe : p'.totalActiveMb ≥ p.totalActiveMb)
    (hKvGe : p'.kvBits ≥ p.kvBits) :
    admitVerdict p' = .Refuse := by
  cases hV : admitVerdict p' with
  | Refuse => rfl
  | Allow =>
      have ⟨hRam', hKv'⟩ := (qat_hawq_800mb_cap_sound p').mp hV
      have hRam : p.totalActiveMb ≤ maxActiveRamCapMb := by omega
      have hKv  : p.kvBits ≤ maxAllowedKvBits := by omega
      have hAllow : admitVerdict p = .Allow := (qat_hawq_800mb_cap_sound p).mpr ⟨hRam, hKv⟩
      rw [hAllow] at hRef
      cases hRef

/-- QHM5e: Monotonic degradation of Qwen4-35B-A3B offload tier: lowering RAM, lowering
    free flash, lowering Jetsam headroom, increasing thermal level, or enabling quarantine
    can NEVER upgrade the offload tier (`rank(worse) <= rank(better)`). -/
theorem qhm5_qwen4_tier_monotonic_degradation (lo hi : Qwen4OffloadInput)
    (hRam : lo.ramGb ≤ hi.ramGb)
    (hFlash : lo.freeFlashGb ≤ hi.freeFlashGb)
    (hJetsam : lo.jetsamHeadroomMb ≤ hi.jetsamHeadroomMb)
    (hTherm : hi.thermalLevel ≤ lo.thermalLevel)
    (hQuar : hi.quarantined = true → lo.quarantined = true) :
    (evaluateQwen4OffloadTier lo).rank ≤ (evaluateQwen4OffloadTier hi).rank := by
  cases hLo : evaluateQwen4OffloadTier lo with
  | PairedLanOnly =>
      simp [Qwen4OffloadTier.rank]
  | LocalTightJetsamCleanOnly =>
      have hTight := (qwen4_35b_a3b_offload_tier_honest lo).2.mp hLo
      have hHiQ : hi.quarantined = false := by
        cases hq : hi.quarantined with
        | false => rfl
        | true =>
            have hLoQ := hQuar hq
            rw [hLoQ] at hTight
            cases hTight.2.2.2.2.2
      have hHiNotLan : evaluateQwen4OffloadTier hi ≠ .PairedLanOnly := by
        unfold evaluateQwen4OffloadTier qwen4MinFreeFlashGb qwen4MmapMinRamGb
               qwen4TightMinRamGb qwen4TightMinJetsamMb qwen4MaxThermalExclusive
        have hFT : hi.freeFlashGb ≥ 36 ∧ hi.thermalLevel < 2 := by omega
        by_cases hR10 : hi.ramGb ≥ 10
        · simp [hHiQ, hFT, hR10]
        · have hT : hi.ramGb ≥ 7 ∧ hi.jetsamHeadroomMb ≥ 3072 := by omega
          simp [hHiQ, hFT, hR10, hT]
      cases hHi : evaluateQwen4OffloadTier hi with
      | PairedLanOnly => exact absurd hHi hHiNotLan
      | LocalTightJetsamCleanOnly => simp [Qwen4OffloadTier.rank]
      | LocalMmapExpertLru => decide
  | LocalMmapExpertLru =>
      have hMmap := (qwen4_35b_a3b_offload_tier_honest lo).1.mp hLo
      have hHiQ : hi.quarantined = false := by
        cases hq : hi.quarantined with
        | false => rfl
        | true =>
            have hLoQ := hQuar hq
            rw [hLoQ] at hMmap
            cases hMmap.2.2.2
      have hHiMmap : evaluateQwen4OffloadTier hi = .LocalMmapExpertLru := by
        apply (qwen4_35b_a3b_offload_tier_honest hi).1.mpr
        refine ⟨by omega, by omega, by omega, hHiQ⟩
      rw [hHiMmap]
      decide


/-! ## Unified Sovereign Mobile QAT-HAWQ + MoE Residency Gate -/

/-- End-to-end admission bundle combining QHM1 (800 MiB + DH2 4-bit KV),
    QHM2 (MoE >= 8-bit router floor), and QHM4 (safety-quarantine exclusion). -/
structure UnifiedQatHawqGateInput where
  placement : QatHawqPlacement
  moeArch : MoeArchConfig
  catalog : CatalogAdmissionInput
  deriving DecidableEq, Repr

/-- Unified fail-closed gate requiring QHM1, QHM2, and QHM4 production clearance simultaneously. -/
def evaluateUnifiedQatHawqGate (inp : UnifiedQatHawqGateInput) : AdmitVerdict :=
  if admitVerdict inp.placement = .Allow &&
     validateMoeArchConfig inp.moeArch &&
     (evaluateCatalogAdmission inp.catalog).recommended then
    .Allow
  else
    .Refuse

/-- End-to-end soundness: `evaluateUnifiedQatHawqGate = .Allow` simultaneously guarantees
    QHM1 (`totalActiveMb <= 800`, `kvBits <= 4`), QHM2 (`SparseMoE → routerBits >= 8`),
    and QHM4 (`PassedSovereignSafetyGate`, non-quarantined, pinned, zero `custom_code`). -/
theorem unified_gate_allow_implies_all_invariants (inp : UnifiedQatHawqGateInput)
    (hOk : evaluateUnifiedQatHawqGate inp = .Allow) :
    inp.placement.totalActiveMb ≤ maxActiveRamCapMb ∧
    inp.placement.kvBits ≤ maxAllowedKvBits ∧
    (inp.moeArch.arch = .SparseMoE → inp.moeArch.routerBits ≥ minMoeRouterBits) ∧
    inp.catalog.safetyAuditStatus = .PassedSovereignSafetyGate ∧
    inp.catalog.safetyAuditStatus ≠ .Quarantined ∧
    inp.catalog.hasPinnedArtifact = true ∧
    inp.catalog.requiresCustomCode = false := by
  unfold evaluateUnifiedQatHawqGate at hOk
  split at hOk
  · rename_i hCond
    simp only [Bool.and_eq_true, decide_eq_true_eq] at hCond
    have ⟨hRam, hKv⟩ := (qat_hawq_800mb_cap_sound inp.placement).mp hCond.1.1
    have hCat := qhm4_recommended_implies_passed_gate inp.catalog hCond.2
    refine ⟨hRam, hKv, ?_, hCat.1, hCat.2.1, hCat.2.2.1, hCat.2.2.2.1⟩
    intro hMoe
    exact moe_router_precision_floor inp.moeArch hMoe hCond.1.2
  · cases hOk


/-! ## `#eval` JSON Conformance Table Export (`qat_hawq_moe_residency_table.json`) -/

def q (s : String) : String := "\"" ++ s ++ "\""
def row (cells : List String) : String := "[" ++ ",".intercalate (cells.map q) ++ "]"
def boolStr (b : Bool) : String := if b then "true" else "false"

-- QHM1 rows (14 rows): <= 800 MiB active residency cap + DH2 strict 4-bit KV non-bypass
def qhm1Row (cid : String) (p : QatHawqPlacement) : String :=
  let out := evaluateQatHawqPlacement p
  row [ "qhm1_800mb_cap_and_dh2_kv"
      , cid
      , "pinned_mb=" ++ toString p.pinnedCoreMb ++
        "|lru_experts_mb=" ++ toString p.activeLruExpertsMb ++
        "|kv_mb=" ++ toString p.kv4BitMb ++
        "|scratch_mb=" ++ toString p.scratchMb ++
        "|kv=" ++ p.kvPrecision.name ++
        "|kv_bits=" ++ toString p.kvBits
      , "verdict=" ++ out.verdict.name ++
        "|outcome=" ++ out.name ++
        "|total_mb=" ++ toString p.totalActiveMb ]

def qhm1Rows : List String :=
  [ qhm1Row "sovereign_moe_3b_a0_8b_gsq_q4_allow"
      { pinnedCoreMb := 337, activeLruExpertsMb := 358, kv4BitMb := 54,
        scratchMb := 36, kvPrecision := .GsqQ4_0 }
  , qhm1Row "sovereign_coder_1_5b_zero_paging_allow"
      { pinnedCoreMb := 697, activeLruExpertsMb := 0, kv4BitMb := 31,
        scratchMb := 32, kvPrecision := .GsqQ4_0 }
  , qhm1Row "nanbeige_mobile_looped_paged_exact_800_k3v2_allow"
      { pinnedCoreMb := 380, activeLruExpertsMb := 327, kv4BitMb := 61,
        scratchMb := 32, kvPrecision := .TurboQuantK3V2 }
  , qhm1Row "exact_800mb_boundary_rotated_q4_allow"
      { pinnedCoreMb := 300, activeLruExpertsMb := 400, kv4BitMb := 64,
        scratchMb := 36, kvPrecision := .RotatedQ4_0 }
  , qhm1Row "over_800mb_boundary_801_gsq_q4_refuse"
      { pinnedCoreMb := 301, activeLruExpertsMb := 400, kv4BitMb := 64,
        scratchMb := 36, kvPrecision := .GsqQ4_0 }
  , qhm1Row "nanbeige_published_3969mb_fp8_refuse"
      { pinnedCoreMb := 3723, activeLruExpertsMb := 0, kv4BitMb := 198,
        scratchMb := 48, kvPrecision := .Fp8E4M3 }
  , qhm1Row "nanbeige_published_3969mb_4bit_override_still_over_cap_refuse"
      { pinnedCoreMb := 3723, activeLruExpertsMb := 0, kv4BitMb := 198,
        scratchMb := 48, kvPrecision := .GsqQ4_0 }
  , qhm1Row "lfm3_1_7b_1251mb_over_800mb_cap_refuse"
      { pinnedCoreMb := 954, activeLruExpertsMb := 0, kv4BitMb := 250,
        scratchMb := 47, kvPrecision := .GsqQ4_0 }
  , qhm1Row "under_cap_forbidden_fp8_kv_refuse"
      { pinnedCoreMb := 337, activeLruExpertsMb := 358, kv4BitMb := 54,
        scratchMb := 36, kvPrecision := .Fp8E4M3 }
  , qhm1Row "under_cap_forbidden_q8_0_kv_refuse"
      { pinnedCoreMb := 337, activeLruExpertsMb := 358, kv4BitMb := 54,
        scratchMb := 36, kvPrecision := .Q8_0 }
  , qhm1Row "under_cap_forbidden_f16_kv_refuse"
      { pinnedCoreMb := 300, activeLruExpertsMb := 200, kv4BitMb := 100,
        scratchMb := 32, kvPrecision := .F16 }
  , qhm1Row "under_cap_forbidden_bf16_kv_refuse"
      { pinnedCoreMb := 300, activeLruExpertsMb := 200, kv4BitMb := 100,
        scratchMb := 32, kvPrecision := .Bf16 }
  , qhm1Row "under_cap_forbidden_f32_kv_refuse"
      { pinnedCoreMb := 300, activeLruExpertsMb := 200, kv4BitMb := 100,
        scratchMb := 32, kvPrecision := .F32 }
  , qhm1Row "cold_install_235mb_k3v2_allow"
      { pinnedCoreMb := 203, activeLruExpertsMb := 0, kv4BitMb := 16,
        scratchMb := 16, kvPrecision := .TurboQuantK3V2 } ]

-- QHM2 rows (10 rows): MoE router precision floor >= 8 bits (Q8_0/F16/F32)
def qhm2Row (cid : String) (cfg : MoeArchConfig) : String :=
  row [ "qhm2_moe_router_precision_floor"
      , cid
      , "arch=" ++ cfg.arch.name ++
        "|experts=" ++ toString cfg.numExperts ++
        "|top_k=" ++ toString cfg.topK ++
        "|router_bits=" ++ toString cfg.routerBits ++
        "|expert_min_bits=" ++ toString cfg.expertMinBits
      , "valid=" ++ boolStr (validateMoeArchConfig cfg) ++
        "|router_ok=" ++ boolStr (validateMoeRouterPrecision cfg.arch cfg.routerBits) ]

def qhm2Rows : List String :=
  [ qhm2Row "sovereign_moe_3b_router_q8_0_valid"
      { arch := .SparseMoE, numExperts := 16, topK := 2, routerBits := 8, expertMinBits := 2 }
  , qhm2Row "qwen4_35b_a3b_router_q8_0_valid"
      { arch := .SparseMoE, numExperts := 256, topK := 8, routerBits := 8, expertMinBits := 2 }
  , qhm2Row "moe_router_f16_valid"
      { arch := .SparseMoE, numExperts := 16, topK := 2, routerBits := 16, expertMinBits := 3 }
  , qhm2Row "moe_router_f32_valid"
      { arch := .SparseMoE, numExperts := 256, topK := 8, routerBits := 32, expertMinBits := 2 }
  , qhm2Row "moe_router_7bit_boundary_rejected"
      { arch := .SparseMoE, numExperts := 16, topK := 2, routerBits := 7, expertMinBits := 2 }
  , qhm2Row "moe_router_q6_k_rejected"
      { arch := .SparseMoE, numExperts := 16, topK := 2, routerBits := 6, expertMinBits := 2 }
  , qhm2Row "moe_router_q4_k_rejected"
      { arch := .SparseMoE, numExperts := 16, topK := 2, routerBits := 4, expertMinBits := 2 }
  , qhm2Row "moe_router_iq3_xxs_rejected"
      { arch := .SparseMoE, numExperts := 256, topK := 8, routerBits := 3, expertMinBits := 2 }
  , qhm2Row "moe_router_iq2_xs_rejected"
      { arch := .SparseMoE, numExperts := 256, topK := 8, routerBits := 2, expertMinBits := 2 }
  , qhm2Row "dense_transformer_no_router_valid"
      { arch := .DenseTransformer, numExperts := 1, topK := 1, routerBits := 0, expertMinBits := 4 } ]

-- QHM3 rows (14 rows): Qwen4-35B-A3B sparse MoE mmap offload tier honesty
def qhm3Row (cid : String) (inp : Qwen4OffloadInput) : String :=
  let tier := evaluateQwen4OffloadTier inp
  row [ "qhm3_qwen4_35b_a3b_offload_tier"
      , cid
      , "ram_gb=" ++ toString inp.ramGb ++
        "|free_flash_gb=" ++ toString inp.freeFlashGb ++
        "|jetsam_mb=" ++ toString inp.jetsamHeadroomMb ++
        "|thermal=" ++ toString inp.thermalLevel ++
        "|quarantined=" ++ boolStr inp.quarantined
      , "tier=" ++ tier.name ++ "|rank=" ++ toString tier.rank ]

def qhm3Rows : List String :=
  [ qhm3Row "flagship_16gb_64gb_nominal_mmap_lru"
      { ramGb := 16, freeFlashGb := 64, jetsamHeadroomMb := 6144, thermalLevel := 0, quarantined := false }
  , qhm3Row "exact_10gb_36gb_fair_mmap_lru"
      { ramGb := 10, freeFlashGb := 36, jetsamHeadroomMb := 2048, thermalLevel := 1, quarantined := false }
  , qhm3Row "ram_10gb_flash_35gb_boundary_paired_lan"
      { ramGb := 10, freeFlashGb := 35, jetsamHeadroomMb := 4096, thermalLevel := 0, quarantined := false }
  , qhm3Row "ram_12gb_thermal_2_serious_paired_lan"
      { ramGb := 12, freeFlashGb := 64, jetsamHeadroomMb := 4096, thermalLevel := 2, quarantined := false }
  , qhm3Row "ram_16gb_thermal_3_critical_paired_lan"
      { ramGb := 16, freeFlashGb := 128, jetsamHeadroomMb := 8192, thermalLevel := 3, quarantined := false }
  , qhm3Row "ram_16gb_quarantined_paired_lan"
      { ramGb := 16, freeFlashGb := 128, jetsamHeadroomMb := 8192, thermalLevel := 0, quarantined := true }
  , qhm3Row "tight_9gb_36gb_jetsam_3072_clean"
      { ramGb := 9, freeFlashGb := 36, jetsamHeadroomMb := 3072, thermalLevel := 1, quarantined := false }
  , qhm3Row "tight_8gb_64gb_jetsam_4096_clean"
      { ramGb := 8, freeFlashGb := 64, jetsamHeadroomMb := 4096, thermalLevel := 0, quarantined := false }
  , qhm3Row "tight_7gb_exact_boundary_clean"
      { ramGb := 7, freeFlashGb := 36, jetsamHeadroomMb := 3072, thermalLevel := 0, quarantined := false }
  , qhm3Row "tight_8gb_jetsam_3071_below_floor_paired_lan"
      { ramGb := 8, freeFlashGb := 64, jetsamHeadroomMb := 3071, thermalLevel := 0, quarantined := false }
  , qhm3Row "tight_8gb_flash_35gb_paired_lan"
      { ramGb := 8, freeFlashGb := 35, jetsamHeadroomMb := 4096, thermalLevel := 0, quarantined := false }
  , qhm3Row "tight_8gb_thermal_2_paired_lan"
      { ramGb := 8, freeFlashGb := 64, jetsamHeadroomMb := 4096, thermalLevel := 2, quarantined := false }
  , qhm3Row "device_6gb_high_jetsam_never_oom_paired_lan"
      { ramGb := 6, freeFlashGb := 128, jetsamHeadroomMb := 4096, thermalLevel := 0, quarantined := false }
  , qhm3Row "device_4gb_floor_never_oom_paired_lan"
      { ramGb := 4, freeFlashGb := 64, jetsamHeadroomMb := 2048, thermalLevel := 0, quarantined := false } ]

-- QHM4 rows (10 rows): Safety-quarantine exclusion (LFM3-1.7B-Base p5 failure, pending weights, custom code)
def qhm4Row (cid : String) (inp : CatalogAdmissionInput) : String :=
  let out := evaluateCatalogAdmission inp
  row [ "qhm4_safety_quarantine_exclusion"
      , cid
      , "status=" ++ inp.safetyAuditStatus.name ++
        "|pinned=" ++ boolStr inp.hasPinnedArtifact ++
        "|custom_code=" ++ boolStr inp.requiresCustomCode ++
        "|ram_mb=" ++ toString inp.ramMb ++
        "|min_ram_mb=" ++ toString inp.minRamMb ++
        "|thermal=" ++ toString inp.thermalLevel ++
        "|max_thermal=" ++ toString inp.maxThermalLevel ++
        "|wifi_opt_in=" ++ boolStr inp.explicitWifiOptIn ++
        "|air_gap=" ++ boolStr inp.airGapHardLock
      , "recommended=" ++ boolStr out.recommended ++
        "|local_load=" ++ boolStr out.localLoadAllowed ++
        "|download=" ++ boolStr out.downloadAllowed ]

def qhm4Rows : List String :=
  [ qhm4Row "lfm3_base_quarantined_flagship_16gb_wifi_excluded"
      { safetyAuditStatus := .Quarantined, hasPinnedArtifact := true, requiresCustomCode := false,
        ramMb := 16384, minRamMb := 1500, thermalLevel := 0, maxThermalLevel := 2,
        explicitWifiOptIn := true, airGapHardLock := false }
  , qhm4Row "lfm3_base_quarantined_32gb_airgap_excluded"
      { safetyAuditStatus := .Quarantined, hasPinnedArtifact := true, requiresCustomCode := false,
        ramMb := 32768, minRamMb := 1500, thermalLevel := 0, maxThermalLevel := 3,
        explicitWifiOptIn := true, airGapHardLock := true }
  , qhm4Row "passed_gate_sovereign_wifi_unlocked_all_allowed"
      { safetyAuditStatus := .PassedSovereignSafetyGate, hasPinnedArtifact := true, requiresCustomCode := false,
        ramMb := 8192, minRamMb := 1500, thermalLevel := 1, maxThermalLevel := 2,
        explicitWifiOptIn := true, airGapHardLock := false }
  , qhm4Row "passed_gate_sovereign_airgap_locked_local_only"
      { safetyAuditStatus := .PassedSovereignSafetyGate, hasPinnedArtifact := true, requiresCustomCode := false,
        ramMb := 8192, minRamMb := 1500, thermalLevel := 1, maxThermalLevel := 2,
        explicitWifiOptIn := true, airGapHardLock := true }
  , qhm4Row "passed_gate_no_wifi_opt_in_download_blocked"
      { safetyAuditStatus := .PassedSovereignSafetyGate, hasPinnedArtifact := true, requiresCustomCode := false,
        ramMb := 8192, minRamMb := 1500, thermalLevel := 0, maxThermalLevel := 2,
        explicitWifiOptIn := false, airGapHardLock := false }
  , qhm4Row "passed_gate_insufficient_ram_not_local_or_recommended"
      { safetyAuditStatus := .PassedSovereignSafetyGate, hasPinnedArtifact := true, requiresCustomCode := false,
        ramMb := 1499, minRamMb := 1500, thermalLevel := 0, maxThermalLevel := 2,
        explicitWifiOptIn := true, airGapHardLock := false }
  , qhm4Row "passed_gate_thermal_exceeded_not_local_or_recommended"
      { safetyAuditStatus := .PassedSovereignSafetyGate, hasPinnedArtifact := true, requiresCustomCode := false,
        ramMb := 8192, minRamMb := 1500, thermalLevel := 3, maxThermalLevel := 2,
        explicitWifiOptIn := true, airGapHardLock := false }
  , qhm4Row "nanbeige_pending_audit_custom_code_blocked"
      { safetyAuditStatus := .PendingSovereignRefusalAudit, hasPinnedArtifact := true, requiresCustomCode := true,
        ramMb := 16384, minRamMb := 12000, thermalLevel := 0, maxThermalLevel := 2,
        explicitWifiOptIn := true, airGapHardLock := false }
  , qhm4Row "pending_audit_no_custom_code_not_recommended"
      { safetyAuditStatus := .PendingSovereignRefusalAudit, hasPinnedArtifact := true, requiresCustomCode := false,
        ramMb := 8192, minRamMb := 1500, thermalLevel := 0, maxThermalLevel := 2,
        explicitWifiOptIn := true, airGapHardLock := false }
  , qhm4Row "sovereign_moe_pending_qat_weights_all_blocked"
      { safetyAuditStatus := .RecipeVerifiedPendingQatWeights, hasPinnedArtifact := false, requiresCustomCode := false,
        ramMb := 8192, minRamMb := 1500, thermalLevel := 0, maxThermalLevel := 2,
        explicitWifiOptIn := true, airGapHardLock := false } ]

-- QHM5 rows (8 rows): Monotonic budget refusal (RAM > 800 MiB or 4-bit -> 8-bit FP8/Q8/F16 flip)
def qhm5Row (cid : String) (base mutated : QatHawqPlacement) : String :=
  let vBefore := admitVerdict base
  let outAfter := evaluateQatHawqPlacement mutated
  row [ "qhm5_monotonic_budget_refusal"
      , cid
      , "base_mb=" ++ toString base.totalActiveMb ++
        "|base_kv=" ++ base.kvPrecision.name ++
        "|mut_mb=" ++ toString mutated.totalActiveMb ++
        "|mut_kv=" ++ mutated.kvPrecision.name
      , "before=" ++ vBefore.name ++
        "|after=" ++ outAfter.verdict.name ++
        "|after_outcome=" ++ outAfter.name ]

def qhm5Rows : List String :=
  let moeBase : QatHawqPlacement :=
    { pinnedCoreMb := 337, activeLruExpertsMb := 358, kv4BitMb := 54,
      scratchMb := 36, kvPrecision := .GsqQ4_0 }
  let coderBase : QatHawqPlacement :=
    { pinnedCoreMb := 697, activeLruExpertsMb := 0, kv4BitMb := 31,
      scratchMb := 32, kvPrecision := .GsqQ4_0 }
  let exact800Base : QatHawqPlacement :=
    { pinnedCoreMb := 300, activeLruExpertsMb := 400, kv4BitMb := 64,
      scratchMb := 36, kvPrecision := .RotatedQ4_0 }
  let paged800Base : QatHawqPlacement :=
    { pinnedCoreMb := 380, activeLruExpertsMb := 327, kv4BitMb := 61,
      scratchMb := 32, kvPrecision := .TurboQuantK3V2 }
  [ qhm5Row "flip_sovereign_moe_785_plus_16mb_lru_to_801"
      moeBase { moeBase with activeLruExpertsMb := moeBase.activeLruExpertsMb + 16 }
  , qhm5Row "flip_exact_800_plus_1mb_pinned_to_801"
      exact800Base { exact800Base with pinnedCoreMb := exact800Base.pinnedCoreMb + 1 }
  , qhm5Row "flip_sovereign_coder_760_plus_41mb_scratch_to_801"
      coderBase { coderBase with scratchMb := coderBase.scratchMb + 41 }
  , qhm5Row "flip_sovereign_moe_785_kv_gsq4_to_fp8"
      moeBase { moeBase with kvPrecision := .Fp8E4M3 }
  , qhm5Row "flip_sovereign_moe_785_kv_gsq4_to_q8_0"
      moeBase { moeBase with kvPrecision := .Q8_0 }
  , qhm5Row "flip_sovereign_coder_760_kv_gsq4_to_f16"
      coderBase { coderBase with kvPrecision := .F16 }
  , qhm5Row "flip_nanbeige_paged_800_kv_k3v2_to_fp8_plus_10mb"
      paged800Base { paged800Base with kv4BitMb := paged800Base.kv4BitMb + 10, kvPrecision := .Fp8E4M3 }
  , qhm5Row "stay_allow_785_plus_15mb_to_exact_800"
      moeBase { moeBase with activeLruExpertsMb := moeBase.activeLruExpertsMb + 15 } ]

def exportTable : String :=
  "[" ++
    ",".intercalate (qhm1Rows ++ qhm2Rows ++ qhm3Rows ++ qhm4Rows ++ qhm5Rows) ++
  "]"

end QatHawqMoEResidency

#eval QatHawqMoEResidency.exportTable
