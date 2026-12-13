/-
  selfware mobile Model #7: Sovereign Hardware Introspection (`HWI1`),
  Privacy-Preserving Proof-of-Human Behind Post-Quantum Key (`swpoh1` / `POH1`,
  `ML-DSA-65` + Hardware Enclave + Local Biometric Presence), and Monotonic
  Guided Setup & Introspection Loop FSM (`SETUP1`) — formal model, core Lean 4
  only (no Mathlib, zero escape hatches).

  Check with: `lean HardwareSetupAndHumanPqAttestationBounds.lean`
  (`scripts/check_formal.sh` checks every theorem and compares the `#eval`
  table against `formal/hardware_setup_human_pq_table.json`).

  What is proved (zero escape hatches):
  * HWI1 Honest hardware introspection, model/KV selection & thermal/RAM safety
         (`insufficient_ram_blocks_all_tiers`,
         `tier1_always_runnable_at_or_above_700mb`,
         `tier2_requires_ram_thermal_and_power`,
         `tier3_requires_ram_thermal_and_power`,
         `tier3_selected_iff`,
         `thermal_or_low_battery_blocks_heavy_tiers`,
         `thermal_or_low_battery_downshifts_to_router`,
         `lfm3_never_selects_uncompressed_kv`,
         `lfm3_kv_strictly_compressed_4bit_or_turboquant`,
         `lfm3_under_pressure_selects_turboquant`,
         `mobile_never_selects_uncompressed_kv`,
         `avf_pkvm_available_iff`,
         `paired_lan_microvm_available_iff`,
         `selected_substrate_always_available`,
         `ios_never_claims_local_dockerd`,
         `mobile_never_claims_local_dockerd`,
         `ios_never_claims_avf_pkvm`,
         `legacy_android_never_claims_avf_pkvm`,
         `mobile_paired_lan_selected_iff`,
         `unpaired_android_avf_selected_iff`):
         pure hardware-tier, compressed KV-precision, and 4-tier OS-honest
         sandbox selection with provable thermal/battery downshift, zero
         uncompressed KV on LFM3/mobile, and zero fake-green Docker/AVF claims.
  * POH1 Privacy-preserving Proof-of-Human behind Post-Quantum key (`swpoh1`)
         (`poh_attestation_valid_iff`,
         `bot_without_biometric_always_rejected`,
         `replay_nonce_always_rejected`,
         `expired_challenge_always_rejected`,
         `excessive_ttl_always_rejected`,
         `future_issued_challenge_always_rejected`,
         `revoked_device_enclave_always_rejected`,
         `software_emulated_enclave_always_rejected`,
         `invalid_pq_root_always_rejected`,
         `biometric_template_zero_egress`,
         `enclave_capture_zero_biometric_leak`,
         `recovery_rebind_preserves_pq_did_and_invalidates_old_enclave`,
         `recovery_rebind_succeeds_after_fresh_biometric`):
         `swpoh1` is accepted if and only if all 7 cryptographic, hardware
         enclave, biometric, liveness, anti-replay, and freshness (`<= 120s`)
         conditions hold; every emitted attestation has 0 biometric, seed, and
         cloud egress bytes; 24-word recovery preserves `pqDid`, revokes the
         lost device enclave, and mandates fresh local biometric presence.
  * SETUP1 Monotonic guided setup & introspection loop FSM (`Step0..Step6`)
         (`initialSetupState_wellFormed`,
         `stepSetup_preserves_wellFormed`,
         `runSetupTrace_preserves_wellFormed`,
         `setup_progress_monotonic`,
         `setup_strict_advance_on_non_shift`,
         `setup_trace_monotonic_and_offline`,
         `signing_blocked_before_pq_and_human_bind`,
         `signing_enabled_only_at_step5_or_step6`,
         `setup_never_deadlocks`,
         `hardware_change_reintrospect_preserves_identity`,
         `runtime_thermal_spike_downshifts_preserving_identity`,
         `runtime_lan_pair_upgrades_substrate_preserving_identity`):
         stage progression never regresses, never deadlocks from any stage 0..5
         with 0 B cloud egress, unconditionally blocks high-risk PQ/PoH signing
         before Step 5, and supports live hardware re-introspection without
         losing PQ identity or human enclave binding.
-/

namespace HardwareSetupAndHumanPqAttestation

/-! ## HWI1 — Honest Hardware Introspection, Model/KV Selection & Thermal/RAM Safety -/

/-- Host operating system class. -/
inductive OsKind where
  | ios
  | android
  | desktop
  deriving DecidableEq, Repr

def OsKind.name : OsKind → String
  | .ios     => "ios"
  | .android => "android"
  | .desktop => "desktop"

/-- Coarse GPU/accelerator hardware class. -/
inductive GpuClass where
  | cpuOnly
  | mobileEntry
  | mobileMid
  | mobileFlagship
  | appleSilicon
  | desktopDiscrete
  deriving DecidableEq, Repr

def GpuClass.name : GpuClass → String
  | .cpuOnly         => "cpu_only"
  | .mobileEntry     => "mobile_entry"
  | .mobileMid       => "mobile_mid"
  | .mobileFlagship  => "mobile_flagship"
  | .appleSilicon    => "apple_silicon"
  | .desktopDiscrete => "desktop_discrete"

/-- Probed hardware & power snapshot reported by the device introspector.
    * `thermalState` : `0` Nominal, `1` Fair, `2` Warm/Moderate, `3` Serious, `4` Critical
    * `batteryPct`   : `0..100`
    * `osApiLevel`   : Android API level (e.g., `34`, `35`, `36`) or iOS/Desktop major version
    * `avfPkvm`      : true iff Android Virtualization Framework protected KVM is available
    * `lanPairedRamGb` : paired trusted LAN companion node RAM in GiB (`0` when unpaired) -/
structure HardwareProfile where
  ramMb : Nat
  availRamMb : Nat
  jetsamMb : Nat
  pCores : Nat
  eCores : Nat
  gpuClass : GpuClass
  npuTops : Nat
  thermalState : Nat
  batteryPct : Nat
  pluggedIn : Bool
  osKind : OsKind
  osApiLevel : Nat
  avfPkvm : Bool
  lanPairedRamGb : Nat
  deriving DecidableEq, Repr

/-- Runnable on-device model tier selected from the hardware snapshot. -/
inductive ModelTier where
  | blockedInsufficientRam
  | tier1Router270M
  | tier2CoderLfm3Gsq
  | tier3VisionSidecar
  deriving DecidableEq, Repr

def ModelTier.name : ModelTier → String
  | .blockedInsufficientRam => "blocked_insufficient_ram"
  | .tier1Router270M        => "tier1_router_270m"
  | .tier2CoderLfm3Gsq      => "tier2_coder_lfm3_gsq"
  | .tier3VisionSidecar     => "tier3_vision_sidecar"

/-- KV-cache precision / quantization mode. -/
inductive KvPrecision where
  | f16
  | q8_0
  | gsqQ4_0
  | rotatedQ4_0
  | turboQuantK3V2
  | noneBlocked
  deriving DecidableEq, Repr

def KvPrecision.name : KvPrecision → String
  | .f16            => "f16"
  | .q8_0           => "q8_0"
  | .gsqQ4_0        => "gsq_q4_0"
  | .rotatedQ4_0    => "rotated_q4_0"
  | .turboQuantK3V2 => "turboquant_k3v2"
  | .noneBlocked    => "none_blocked"

/-- Four-tier OS-honest execution sandbox substrate. -/
inductive ExecutionSubstrate where
  | inProcessWasi
  | androidAvfPkvmPodman
  | pairedLanMicroVm
  | desktopLocalDockerd
  deriving DecidableEq, Repr

def ExecutionSubstrate.name : ExecutionSubstrate → String
  | .inProcessWasi        => "in_process_wasi"
  | .androidAvfPkvmPodman => "android_avf_pkvm_podman"
  | .pairedLanMicroVm     => "paired_lan_micro_vm"
  | .desktopLocalDockerd  => "desktop_local_dockerd"

/-- Deterministic hardware-honest model tier selector:
    * `< 700 MiB` available RAM -> `blockedInsufficientRam`
    * `>= 4200 MiB`, `thermalState <= 1`, and (`pluggedIn` or `batteryPct >= 25`)
      -> `tier3VisionSidecar`
    * `>= 1800 MiB`, `thermalState <= 2`, and (`pluggedIn` or `batteryPct >= 15`)
      -> `tier2CoderLfm3Gsq`
    * otherwise (`>= 700 MiB`) -> `tier1Router270M` (safe automatic downshift). -/
def selectRunnableModelTier (p : HardwareProfile) : ModelTier :=
  if p.availRamMb < 700 then
    .blockedInsufficientRam
  else if p.availRamMb ≥ 4200 ∧ p.thermalState ≤ 1 ∧ (p.pluggedIn = true ∨ p.batteryPct ≥ 25) then
    .tier3VisionSidecar
  else if p.availRamMb ≥ 1800 ∧ p.thermalState ≤ 2 ∧ (p.pluggedIn = true ∨ p.batteryPct ≥ 15) then
    .tier2CoderLfm3Gsq
  else
    .tier1Router270M

/-- Memory, Jetsam, thermal, or unplugged-battery pressure predicate for Tier-2 LFM3 KV. -/
def isLfm3UnderPressure (p : HardwareProfile) : Bool :=
  decide (p.availRamMb < 3200) ||
  decide (p.thermalState ≥ 2) ||
  (p.osKind == .ios && decide (p.jetsamMb ≤ 3600)) ||
  (!p.pluggedIn && decide (p.batteryPct < 30))

/-- Deterministic KV-cache precision selector:
    * For Tier-2 LFM3 (`tier2CoderLfm3Gsq`): strictly chooses from
      `{gsqQ4_0, rotatedQ4_0, turboQuantK3V2}` — NEVER `f16` or `q8_0`.
    * On mobile (`ios` / `android`): NEVER chooses `f16` or `q8_0` for any tier. -/
def selectOptimalKvPrecision (p : HardwareProfile) (tier : ModelTier) : KvPrecision :=
  match tier with
  | .blockedInsufficientRam => .noneBlocked
  | .tier1Router270M =>
      if p.availRamMb < 1800 ∨ p.thermalState ≥ 2 ∨ (p.osKind = .ios ∧ p.jetsamMb < 2500) then
        .turboQuantK3V2
      else if p.osKind = .desktop ∧ p.availRamMb ≥ 8192 then
        .q8_0
      else
        .gsqQ4_0
  | .tier2CoderLfm3Gsq =>
      if isLfm3UnderPressure p then
        .turboQuantK3V2
      else if p.availRamMb ≥ 5600 ∧ p.thermalState = 0 then
        .rotatedQ4_0
      else
        .gsqQ4_0
  | .tier3VisionSidecar =>
      if p.osKind = .desktop ∧ p.availRamMb ≥ 16384 ∧ p.thermalState = 0 then
        .q8_0
      else if p.availRamMb < 6144 ∨ p.thermalState ≥ 1 ∨ (p.osKind = .ios ∧ p.jetsamMb ≤ 5500) then
        .turboQuantK3V2
      else
        .rotatedQ4_0

/-- Exact per-tier availability predicate for the 4-tier execution sandbox matrix. -/
def substrateAvailable (p : HardwareProfile) (s : ExecutionSubstrate) : Bool :=
  match s with
  | .inProcessWasi => true
  | .androidAvfPkvmPodman =>
      (p.osKind == .android) && decide (p.osApiLevel ≥ 35) && p.avfPkvm
  | .pairedLanMicroVm =>
      decide (p.lanPairedRamGb ≥ 8)
  | .desktopLocalDockerd =>
      p.osKind == .desktop

/-- Deterministic highest-capability OS-honest execution sandbox selector. -/
def selectExecutionSubstrate (p : HardwareProfile) : ExecutionSubstrate :=
  if p.osKind = .desktop then
    .desktopLocalDockerd
  else if p.lanPairedRamGb ≥ 8 then
    .pairedLanMicroVm
  else if p.osKind = .android ∧ p.osApiLevel ≥ 35 ∧ p.avfPkvm = true then
    .androidAvfPkvmPodman
  else
    .inProcessWasi

/-! ### HWI1 Theorems -/

theorem insufficient_ram_blocks_all_tiers (p : HardwareProfile) :
    selectRunnableModelTier p = .blockedInsufficientRam ↔ p.availRamMb < 700 := by
  unfold selectRunnableModelTier
  split
  · rename_i h
    exact ⟨fun _ => h, fun _ => rfl⟩
  · rename_i h
    split
    · exact ⟨fun hc => (by cases hc), fun hlt => absurd hlt h⟩
    · split
      · exact ⟨fun hc => (by cases hc), fun hlt => absurd hlt h⟩
      · exact ⟨fun hc => (by cases hc), fun hlt => absurd hlt h⟩

theorem tier1_always_runnable_at_or_above_700mb (p : HardwareProfile)
    (hRam : p.availRamMb ≥ 700) :
    selectRunnableModelTier p ≠ .blockedInsufficientRam := by
  intro hBlocked
  have hLt := (insufficient_ram_blocks_all_tiers p).mp hBlocked
  omega

theorem tier3_selected_iff (p : HardwareProfile) :
    selectRunnableModelTier p = .tier3VisionSidecar ↔
      (p.availRamMb ≥ 4200 ∧ p.thermalState ≤ 1 ∧ (p.pluggedIn = true ∨ p.batteryPct ≥ 25)) := by
  unfold selectRunnableModelTier
  split
  · rename_i hLow
    constructor
    · intro hc; cases hc
    · intro h3; omega
  · rename_i hNotLow
    split
    · rename_i h3
      exact ⟨fun _ => h3, fun _ => rfl⟩
    · rename_i hNot3
      split
      · exact ⟨fun hc => (by cases hc), fun h3 => absurd h3 hNot3⟩
      · exact ⟨fun hc => (by cases hc), fun h3 => absurd h3 hNot3⟩

theorem tier3_requires_ram_thermal_and_power (p : HardwareProfile)
    (h : selectRunnableModelTier p = .tier3VisionSidecar) :
    p.availRamMb ≥ 4200 ∧ p.thermalState ≤ 1 ∧ (p.pluggedIn = true ∨ p.batteryPct ≥ 25) :=
  (tier3_selected_iff p).mp h

theorem tier2_requires_ram_thermal_and_power (p : HardwareProfile)
    (h : selectRunnableModelTier p = .tier2CoderLfm3Gsq) :
    p.availRamMb ≥ 1800 ∧ p.thermalState ≤ 2 ∧ (p.pluggedIn = true ∨ p.batteryPct ≥ 15) := by
  unfold selectRunnableModelTier at h
  split at h
  · cases h
  · split at h
    · cases h
    · split at h
      · rename_i h2
        exact h2
      · cases h

theorem thermal_or_low_battery_blocks_heavy_tiers (p : HardwareProfile)
    (hStress : p.thermalState ≥ 3 ∨ (p.pluggedIn = false ∧ p.batteryPct < 15)) :
    selectRunnableModelTier p ≠ .tier2CoderLfm3Gsq ∧
    selectRunnableModelTier p ≠ .tier3VisionSidecar := by
  constructor
  · intro h2
    have ⟨_, hTh, hPow⟩ := tier2_requires_ram_thermal_and_power p h2
    rcases hStress with hHot | ⟨hUnplug, hBat⟩
    · omega
    · rcases hPow with hPlug | hPct
      · rw [hUnplug] at hPlug; cases hPlug
      · omega
  · intro h3
    have ⟨_, hTh, hPow⟩ := tier3_requires_ram_thermal_and_power p h3
    rcases hStress with hHot | ⟨hUnplug, hBat⟩
    · omega
    · rcases hPow with hPlug | hPct
      · rw [hUnplug] at hPlug; cases hPlug
      · omega

theorem thermal_or_low_battery_downshifts_to_router (p : HardwareProfile)
    (hRam : p.availRamMb ≥ 700)
    (hStress : p.thermalState ≥ 3 ∨ (p.pluggedIn = false ∧ p.batteryPct < 15)) :
    selectRunnableModelTier p = .tier1Router270M := by
  have hNotBlocked := tier1_always_runnable_at_or_above_700mb p hRam
  have ⟨hNot2, hNot3⟩ := thermal_or_low_battery_blocks_heavy_tiers p hStress
  cases hT : selectRunnableModelTier p
  · exact absurd hT hNotBlocked
  · rfl
  · exact absurd hT hNot2
  · exact absurd hT hNot3

theorem lfm3_never_selects_uncompressed_kv (p : HardwareProfile) :
    selectOptimalKvPrecision p .tier2CoderLfm3Gsq ≠ .f16 ∧
    selectOptimalKvPrecision p .tier2CoderLfm3Gsq ≠ .q8_0 := by
  dsimp only [selectOptimalKvPrecision]
  split
  · exact ⟨by decide, by decide⟩
  · split
    · exact ⟨by decide, by decide⟩
    · exact ⟨by decide, by decide⟩

theorem lfm3_kv_strictly_compressed_4bit_or_turboquant (p : HardwareProfile) :
    selectOptimalKvPrecision p .tier2CoderLfm3Gsq = .gsqQ4_0 ∨
    selectOptimalKvPrecision p .tier2CoderLfm3Gsq = .rotatedQ4_0 ∨
    selectOptimalKvPrecision p .tier2CoderLfm3Gsq = .turboQuantK3V2 := by
  dsimp only [selectOptimalKvPrecision]
  split
  · exact Or.inr (Or.inr rfl)
  · split
    · exact Or.inr (Or.inl rfl)
    · exact Or.inl rfl

theorem lfm3_under_pressure_selects_turboquant (p : HardwareProfile)
    (hPressure :
      p.availRamMb < 3200 ∨
      p.thermalState ≥ 2 ∨
      (p.osKind = .ios ∧ p.jetsamMb ≤ 3600) ∨
      (p.pluggedIn = false ∧ p.batteryPct < 30)) :
    selectOptimalKvPrecision p .tier2CoderLfm3Gsq = .turboQuantK3V2 := by
  have hFlag : isLfm3UnderPressure p = true := by
    unfold isLfm3UnderPressure
    rcases hPressure with hRam | hTh | ⟨hIos, hJet⟩ | ⟨hUnplug, hBat⟩
    · simp [hRam]
    · simp [hTh]
    · simp [hIos, hJet]
    · simp [hUnplug, hBat]
  dsimp only [selectOptimalKvPrecision]
  simp [hFlag]

theorem mobile_never_selects_uncompressed_kv (p : HardwareProfile) (tier : ModelTier)
    (hMobile : p.osKind = .ios ∨ p.osKind = .android) :
    selectOptimalKvPrecision p tier ≠ .f16 ∧
    selectOptimalKvPrecision p tier ≠ .q8_0 := by
  cases tier with
  | blockedInsufficientRam =>
      dsimp only [selectOptimalKvPrecision]
      exact ⟨by decide, by decide⟩
  | tier1Router270M =>
      dsimp only [selectOptimalKvPrecision]
      split
      · exact ⟨by decide, by decide⟩
      · split
        · rename_i hDesk
          rcases hMobile with hIos | hAnd
          · rw [hIos] at hDesk; cases hDesk.1
          · rw [hAnd] at hDesk; cases hDesk.1
        · exact ⟨by decide, by decide⟩
  | tier2CoderLfm3Gsq =>
      exact lfm3_never_selects_uncompressed_kv p
  | tier3VisionSidecar =>
      dsimp only [selectOptimalKvPrecision]
      split
      · rename_i hDesk
        rcases hMobile with hIos | hAnd
        · rw [hIos] at hDesk; cases hDesk.1
        · rw [hAnd] at hDesk; cases hDesk.1
      · split
        · exact ⟨by decide, by decide⟩
        · exact ⟨by decide, by decide⟩

theorem avf_pkvm_available_iff (p : HardwareProfile) :
    substrateAvailable p .androidAvfPkvmPodman = true ↔
      (p.osKind = .android ∧ p.osApiLevel ≥ 35 ∧ p.avfPkvm = true) := by
  unfold substrateAvailable
  cases p.osKind <;> cases p.avfPkvm <;> simp

theorem paired_lan_microvm_available_iff (p : HardwareProfile) :
    substrateAvailable p .pairedLanMicroVm = true ↔ p.lanPairedRamGb ≥ 8 := by
  unfold substrateAvailable
  simp

theorem selected_substrate_always_available (p : HardwareProfile) :
    substrateAvailable p (selectExecutionSubstrate p) = true := by
  unfold selectExecutionSubstrate
  split
  · rename_i hDesk
    unfold substrateAvailable
    simp [hDesk]
  · split
    · rename_i hLan
      exact (paired_lan_microvm_available_iff p).mpr hLan
    · split
      · rename_i hAvf
        exact (avf_pkvm_available_iff p).mpr hAvf
      · rfl

theorem ios_never_claims_local_dockerd (p : HardwareProfile) (hIos : p.osKind = .ios) :
    selectExecutionSubstrate p ≠ .desktopLocalDockerd ∧
    substrateAvailable p .desktopLocalDockerd = false := by
  constructor
  · unfold selectExecutionSubstrate
    rw [hIos]
    split
    · rename_i h; cases h
    · split
      · decide
      · split
        · decide
        · decide
  · unfold substrateAvailable
    simp [hIos]

theorem mobile_never_claims_local_dockerd (p : HardwareProfile)
    (hMobile : p.osKind = .ios ∨ p.osKind = .android) :
    selectExecutionSubstrate p ≠ .desktopLocalDockerd ∧
    substrateAvailable p .desktopLocalDockerd = false := by
  rcases hMobile with hIos | hAnd
  · exact ios_never_claims_local_dockerd p hIos
  · constructor
    · unfold selectExecutionSubstrate
      rw [hAnd]
      split
      · rename_i h; cases h
      · split
        · decide
        · split
          · decide
          · decide
    · unfold substrateAvailable
      simp [hAnd]

theorem ios_never_claims_avf_pkvm (p : HardwareProfile) (hIos : p.osKind = .ios) :
    selectExecutionSubstrate p ≠ .androidAvfPkvmPodman ∧
    substrateAvailable p .androidAvfPkvmPodman = false := by
  constructor
  · intro hEq
    have hAvail := selected_substrate_always_available p
    rw [hEq] at hAvail
    have ⟨hAnd, _, _⟩ := (avf_pkvm_available_iff p).mp hAvail
    rw [hIos] at hAnd
    cases hAnd
  · unfold substrateAvailable
    simp [hIos]

theorem legacy_android_never_claims_avf_pkvm (p : HardwareProfile)
    (hAnd : p.osKind = .android)
    (hNoAvf : p.osApiLevel < 35 ∨ p.avfPkvm = false) :
    selectExecutionSubstrate p ≠ .androidAvfPkvmPodman ∧
    substrateAvailable p .androidAvfPkvmPodman = false := by
  have hFalse : substrateAvailable p .androidAvfPkvmPodman = false := by
    unfold substrateAvailable
    rcases hNoAvf with hApi | hOff
    · have hNotGe : ¬ (p.osApiLevel ≥ 35) := by omega
      simp [hAnd, hNotGe]
    · simp [hAnd, hOff]
  constructor
  · intro hEq
    have hAvail := selected_substrate_always_available p
    rw [hEq, hFalse] at hAvail
    cases hAvail
  · exact hFalse

theorem mobile_paired_lan_selected_iff (p : HardwareProfile)
    (hMobile : p.osKind = .ios ∨ p.osKind = .android) :
    selectExecutionSubstrate p = .pairedLanMicroVm ↔ p.lanPairedRamGb ≥ 8 := by
  have hNotDesk : p.osKind ≠ .desktop := by
    rcases hMobile with hIos | hAnd
    · simp [hIos]
    · simp [hAnd]
  unfold selectExecutionSubstrate
  simp only [hNotDesk, ↓reduceIte]
  split
  · rename_i hLan
    exact ⟨fun _ => hLan, fun _ => rfl⟩
  · rename_i hNotLan
    split
    · exact ⟨fun hc => (by cases hc), fun hLan => absurd hLan hNotLan⟩
    · exact ⟨fun hc => (by cases hc), fun hLan => absurd hLan hNotLan⟩

theorem unpaired_android_avf_selected_iff (p : HardwareProfile)
    (hUnpaired : p.lanPairedRamGb < 8) :
    selectExecutionSubstrate p = .androidAvfPkvmPodman ↔
      (p.osKind = .android ∧ p.osApiLevel ≥ 35 ∧ p.avfPkvm = true) := by
  unfold selectExecutionSubstrate
  split
  · rename_i hDesk
    constructor
    · intro hc; cases hc
    · intro ⟨hAnd, _, _⟩; rw [hDesk] at hAnd; cases hAnd
  · split
    · rename_i hLan
      omega
    · split
      · rename_i hAvf
        exact ⟨fun _ => hAvf, fun _ => rfl⟩
      · rename_i hNotAvf
        exact ⟨fun hc => (by cases hc), fun hAvf => absurd hAvf hNotAvf⟩


/-! ## POH1 — Privacy-Preserving Proof-of-Human Behind Post-Quantum Key (`swpoh1`) -/

/-- Maximum challenge freshness window (`120` seconds) for `swpoh1` presence proofs. -/
def maxPohChallengeTtlSec : Nat := 120

/-- Deterministic domain-separated tag mixer (models `ML-DSA-65` / hardware quote tag). -/
def mixTag (dom a b c : Nat) : Nat :=
  (dom * 2654435761 + a * 2246822519 + b * 3266489917 + c * 668265263) % (2 ^ 64)

/-- Freshness + monotonic anti-replay challenge issued to a user's PQ identity. -/
structure HumanPresenceChallenge where
  nonce : Nat
  issuedAtSec : Nat
  ttlSec : Nat
  prevCounter : Nat
  newCounter : Nat
  deriving DecidableEq, Repr

/-- Local hardware enclave (Apple Secure Enclave / Android StrongBox) presence
    evidence tied to a Post-Quantum (`ML-DSA-65`) root DID. -/
structure EnclavePresenceProof where
  pqDid : Nat
  enclaveId : Nat
  pqRootValid : Bool
  enclaveHardwareBacked : Bool
  localBiometricUnlocked : Bool
  livenessGesturePassed : Bool
  enclaveBindingActive : Bool
  biometricBytesLeaked : Nat
  deriving DecidableEq, Repr

/-- Emitted `swpoh1` Proof-of-Human attestation wire payload.
    Contains ONLY cryptographic tags and metadata — zero biometric template bytes,
    zero raw seed bytes, and zero ambient cloud egress. -/
structure SwPoh1Attestation where
  protocolTag : String
  pqDid : Nat
  enclaveId : Nat
  nonce : Nat
  counter : Nat
  attestedAtSec : Nat
  mlDsa65SigTag : Nat
  enclaveQuoteTag : Nat
  biometricBytesInPayload : Nat
  rawSeedBytesInPayload : Nat
  ambientCloudEgressBytes : Nat
  deriving DecidableEq, Repr

/-- Typed fail-closed rejection causes for `swpoh1` verification. -/
inductive PohRejectionReason where
  | invalidPqRoot
  | enclaveNotHardwareBacked
  | enclaveBindingRevoked
  | missingLocalBiometric
  | missingLivenessGesture
  | replayCounterNotAdvancing
  | challengeClockBeforeIssue
  | challengeTtlExceedsCap
  | challengeExpired
  deriving DecidableEq, Repr

def PohRejectionReason.name : PohRejectionReason → String
  | .invalidPqRoot             => "invalid_pq_root"
  | .enclaveNotHardwareBacked  => "enclave_not_hardware_backed"
  | .enclaveBindingRevoked     => "enclave_binding_revoked"
  | .missingLocalBiometric     => "missing_local_biometric"
  | .missingLivenessGesture    => "missing_liveness_gesture"
  | .replayCounterNotAdvancing => "replay_counter_not_advancing"
  | .challengeClockBeforeIssue => "challenge_clock_before_issue"
  | .challengeTtlExceedsCap    => "challenge_ttl_exceeds_cap"
  | .challengeExpired          => "challenge_expired"

/-- Decision produced by `verifyAndEmitSwPoh1`. -/
inductive PohDecision where
  | accepted (att : SwPoh1Attestation)
  | rejected (reason : PohRejectionReason)
  deriving DecidableEq, Repr

def PohDecision.name : PohDecision → String
  | .accepted _      => "accepted_swpoh1"
  | .rejected reason => "rejected:" ++ reason.name

def isPohAccepted : PohDecision → Bool
  | .accepted _ => true
  | .rejected _ => false

/-- Capture an enclave presence proof locally inside Secure Enclave / StrongBox:
    biometric matching executes strictly inside the hardware boundary, so
    `biometricBytesLeaked` is unconditionally `0`. -/
def captureEnclavePresence
    (pqDid enclaveId : Nat)
    (pqRootValid enclaveHardwareBacked enclaveBindingActive : Bool)
    (localBiometricUnlocked livenessGesturePassed : Bool) : EnclavePresenceProof :=
  { pqDid := pqDid
    enclaveId := enclaveId
    pqRootValid := pqRootValid
    enclaveHardwareBacked := enclaveHardwareBacked
    localBiometricUnlocked := localBiometricUnlocked
    livenessGesturePassed := livenessGesturePassed
    enclaveBindingActive := enclaveBindingActive
    biometricBytesLeaked := 0 }

/-- Verify ALL 7 `swpoh1` Proof-of-Human conditions and emit a zero-egress
    attestation payload iff all 7 hold:
    (1) `pqRootValid = true`
    (2) `enclaveHardwareBacked = true`
    (3) `enclaveBindingActive = true`
    (4) `localBiometricUnlocked = true`
    (5) `livenessGesturePassed = true`
    (6) `newCounter > prevCounter` (strictly increasing anti-replay counter)
    (7) `nowSec >= issuedAtSec ∧ nowSec - issuedAtSec <= ttlSec ∧ ttlSec <= 120`. -/
def verifyAndEmitSwPoh1
    (c : HumanPresenceChallenge)
    (p : EnclavePresenceProof)
    (nowSec : Nat) : PohDecision :=
  if p.pqRootValid = false then
    .rejected .invalidPqRoot
  else if p.enclaveHardwareBacked = false then
    .rejected .enclaveNotHardwareBacked
  else if p.enclaveBindingActive = false then
    .rejected .enclaveBindingRevoked
  else if p.localBiometricUnlocked = false then
    .rejected .missingLocalBiometric
  else if p.livenessGesturePassed = false then
    .rejected .missingLivenessGesture
  else if c.newCounter ≤ c.prevCounter then
    .rejected .replayCounterNotAdvancing
  else if nowSec < c.issuedAtSec then
    .rejected .challengeClockBeforeIssue
  else if c.ttlSec > maxPohChallengeTtlSec then
    .rejected .challengeTtlExceedsCap
  else if nowSec - c.issuedAtSec > c.ttlSec then
    .rejected .challengeExpired
  else
    .accepted
      { protocolTag := "swpoh1"
        pqDid := p.pqDid
        enclaveId := p.enclaveId
        nonce := c.nonce
        counter := c.newCounter
        attestedAtSec := nowSec
        mlDsa65SigTag := mixTag 0x504F4831 p.pqDid c.nonce c.newCounter
        enclaveQuoteTag := mixTag 0x454E434C p.enclaveId c.nonce nowSec
        biometricBytesInPayload := 0
        rawSeedBytesInPayload := 0
        ambientCloudEgressBytes := 0 }

/-- Result of recovering a 24-word PQ wallet onto a replacement device enclave. -/
structure DeviceEnclaveRebind where
  pqDid : Nat
  oldEnclave : EnclavePresenceProof
  newEnclave : EnclavePresenceProof
  recoveredVia24Words : Bool
  deriving DecidableEq, Repr

/-- Recover a 24-word PQ wallet onto a new device:
    * preserves the exact `pqDid`,
    * revokes the old device's enclave binding (`enclaveBindingActive := false`),
    * initializes the replacement hardware enclave locked (`localBiometricUnlocked := false`,
      `livenessGesturePassed := false`) so fresh human presence is mandatory before
      any new `swpoh1` attestation can be minted. -/
def rebindWalletToNewDevice
    (oldProof : EnclavePresenceProof)
    (newEnclaveId : Nat)
    (newHardwareBacked : Bool) : DeviceEnclaveRebind :=
  let revokedOld : EnclavePresenceProof :=
    { oldProof with enclaveBindingActive := false }
  let freshNew : EnclavePresenceProof :=
    { pqDid := oldProof.pqDid
      enclaveId := newEnclaveId
      pqRootValid := oldProof.pqRootValid
      enclaveHardwareBacked := newHardwareBacked
      localBiometricUnlocked := false
      livenessGesturePassed := false
      enclaveBindingActive := true
      biometricBytesLeaked := 0 }
  { pqDid := oldProof.pqDid
    oldEnclave := revokedOld
    newEnclave := freshNew
    recoveredVia24Words := true }

/-- Present fresh local biometric + liveness gesture on the newly bound enclave
    without leaking any biometric template bytes. -/
def unlockReboundEnclaveWithBiometric (p : EnclavePresenceProof) : EnclavePresenceProof :=
  { p with
    localBiometricUnlocked := true
    livenessGesturePassed := true
    biometricBytesLeaked := 0 }

/-! ### POH1 Theorems -/

theorem poh_attestation_valid_iff
    (c : HumanPresenceChallenge)
    (p : EnclavePresenceProof)
    (nowSec : Nat) :
    isPohAccepted (verifyAndEmitSwPoh1 c p nowSec) = true ↔
      (p.pqRootValid = true ∧
       p.enclaveHardwareBacked = true ∧
       p.enclaveBindingActive = true ∧
       p.localBiometricUnlocked = true ∧
       p.livenessGesturePassed = true ∧
       c.newCounter > c.prevCounter ∧
       nowSec ≥ c.issuedAtSec ∧
       nowSec - c.issuedAtSec ≤ c.ttlSec ∧
       c.ttlSec ≤ maxPohChallengeTtlSec) := by
  unfold verifyAndEmitSwPoh1
  cases hp1 : p.pqRootValid
  · simp [isPohAccepted]
  cases hp2 : p.enclaveHardwareBacked
  · simp [isPohAccepted]
  cases hp3 : p.enclaveBindingActive
  · simp [isPohAccepted]
  cases hp4 : p.localBiometricUnlocked
  · simp [isPohAccepted]
  cases hp5 : p.livenessGesturePassed
  · simp [isPohAccepted]
  simp only [Bool.true_eq_false, ↓reduceIte, true_and]
  split
  · rename_i hCtr
    simp only [isPohAccepted, Bool.false_eq_true]
    constructor
    · intro h; cases h
    · intro h; omega
  · split
    · rename_i hClock
      simp only [isPohAccepted, Bool.false_eq_true]
      constructor
      · intro h; cases h
      · intro h; omega
    · split
      · rename_i hTtl
        simp only [isPohAccepted, Bool.false_eq_true]
        constructor
        · intro h; cases h
        · intro h; omega
      · split
        · rename_i hExp
          simp only [isPohAccepted, Bool.false_eq_true]
          constructor
          · intro h; cases h
          · intro h; omega
        · rename_i hCtr hClock hTtl hExp
          simp only [isPohAccepted]
          constructor
          · intro _
            refine ⟨?_, ?_, ?_, ?_⟩ <;> omega
          · intro _; trivial

theorem bot_without_biometric_always_rejected
    (c : HumanPresenceChallenge)
    (p : EnclavePresenceProof)
    (nowSec : Nat)
    (hBot : p.localBiometricUnlocked = false ∨ p.livenessGesturePassed = false) :
    isPohAccepted (verifyAndEmitSwPoh1 c p nowSec) = false := by
  cases hAcc : isPohAccepted (verifyAndEmitSwPoh1 c p nowSec)
  · rfl
  · have hAll := (poh_attestation_valid_iff c p nowSec).mp hAcc
    rcases hBot with hBio | hLive
    · rw [hBio] at hAll; cases hAll.2.2.2.1
    · rw [hLive] at hAll; cases hAll.2.2.2.2.1

theorem replay_nonce_always_rejected
    (c : HumanPresenceChallenge)
    (p : EnclavePresenceProof)
    (nowSec : Nat)
    (hReplay : c.newCounter ≤ c.prevCounter) :
    isPohAccepted (verifyAndEmitSwPoh1 c p nowSec) = false := by
  cases hAcc : isPohAccepted (verifyAndEmitSwPoh1 c p nowSec)
  · rfl
  · have hAll := (poh_attestation_valid_iff c p nowSec).mp hAcc
    omega

theorem expired_challenge_always_rejected
    (c : HumanPresenceChallenge)
    (p : EnclavePresenceProof)
    (nowSec : Nat)
    (hExpired : nowSec - c.issuedAtSec > c.ttlSec) :
    isPohAccepted (verifyAndEmitSwPoh1 c p nowSec) = false := by
  cases hAcc : isPohAccepted (verifyAndEmitSwPoh1 c p nowSec)
  · rfl
  · have hAll := (poh_attestation_valid_iff c p nowSec).mp hAcc
    omega

theorem excessive_ttl_always_rejected
    (c : HumanPresenceChallenge)
    (p : EnclavePresenceProof)
    (nowSec : Nat)
    (hTtl : c.ttlSec > maxPohChallengeTtlSec) :
    isPohAccepted (verifyAndEmitSwPoh1 c p nowSec) = false := by
  cases hAcc : isPohAccepted (verifyAndEmitSwPoh1 c p nowSec)
  · rfl
  · have hAll := (poh_attestation_valid_iff c p nowSec).mp hAcc
    omega

theorem future_issued_challenge_always_rejected
    (c : HumanPresenceChallenge)
    (p : EnclavePresenceProof)
    (nowSec : Nat)
    (hFuture : nowSec < c.issuedAtSec) :
    isPohAccepted (verifyAndEmitSwPoh1 c p nowSec) = false := by
  cases hAcc : isPohAccepted (verifyAndEmitSwPoh1 c p nowSec)
  · rfl
  · have hAll := (poh_attestation_valid_iff c p nowSec).mp hAcc
    omega

theorem revoked_device_enclave_always_rejected
    (c : HumanPresenceChallenge)
    (p : EnclavePresenceProof)
    (nowSec : Nat)
    (hRevoked : p.enclaveBindingActive = false) :
    isPohAccepted (verifyAndEmitSwPoh1 c p nowSec) = false := by
  cases hAcc : isPohAccepted (verifyAndEmitSwPoh1 c p nowSec)
  · rfl
  · have hAll := (poh_attestation_valid_iff c p nowSec).mp hAcc
    rw [hRevoked] at hAll
    cases hAll.2.2.1

theorem software_emulated_enclave_always_rejected
    (c : HumanPresenceChallenge)
    (p : EnclavePresenceProof)
    (nowSec : Nat)
    (hSw : p.enclaveHardwareBacked = false) :
    isPohAccepted (verifyAndEmitSwPoh1 c p nowSec) = false := by
  cases hAcc : isPohAccepted (verifyAndEmitSwPoh1 c p nowSec)
  · rfl
  · have hAll := (poh_attestation_valid_iff c p nowSec).mp hAcc
    rw [hSw] at hAll
    cases hAll.2.1

theorem invalid_pq_root_always_rejected
    (c : HumanPresenceChallenge)
    (p : EnclavePresenceProof)
    (nowSec : Nat)
    (hBadPq : p.pqRootValid = false) :
    isPohAccepted (verifyAndEmitSwPoh1 c p nowSec) = false := by
  cases hAcc : isPohAccepted (verifyAndEmitSwPoh1 c p nowSec)
  · rfl
  · have hAll := (poh_attestation_valid_iff c p nowSec).mp hAcc
    rw [hBadPq] at hAll
    cases hAll.1

theorem biometric_template_zero_egress
    (c : HumanPresenceChallenge)
    (p : EnclavePresenceProof)
    (nowSec : Nat)
    (att : SwPoh1Attestation)
    (hAcc : verifyAndEmitSwPoh1 c p nowSec = .accepted att) :
    att.biometricBytesInPayload = 0 ∧
    att.rawSeedBytesInPayload = 0 ∧
    att.ambientCloudEgressBytes = 0 := by
  unfold verifyAndEmitSwPoh1 at hAcc
  split at hAcc
  · cases hAcc
  · split at hAcc
    · cases hAcc
    · split at hAcc
      · cases hAcc
      · split at hAcc
        · cases hAcc
        · split at hAcc
          · cases hAcc
          · split at hAcc
            · cases hAcc
            · split at hAcc
              · cases hAcc
              · split at hAcc
                · cases hAcc
                · split at hAcc
                  · cases hAcc
                  · injection hAcc with hEq
                    subst hEq
                    exact ⟨rfl, rfl, rfl⟩

theorem enclave_capture_zero_biometric_leak
    (pqDid enclaveId : Nat)
    (pqRootValid enclaveHardwareBacked enclaveBindingActive : Bool)
    (localBiometricUnlocked livenessGesturePassed : Bool) :
    (captureEnclavePresence pqDid enclaveId pqRootValid enclaveHardwareBacked
      enclaveBindingActive localBiometricUnlocked livenessGesturePassed).biometricBytesLeaked = 0 :=
  rfl

theorem recovery_rebind_preserves_pq_did_and_invalidates_old_enclave
    (oldProof : EnclavePresenceProof)
    (newEnclaveId : Nat)
    (newHardwareBacked : Bool)
    (c : HumanPresenceChallenge)
    (nowSec : Nat) :
    let rb := rebindWalletToNewDevice oldProof newEnclaveId newHardwareBacked
    rb.pqDid = oldProof.pqDid ∧
    rb.newEnclave.pqDid = oldProof.pqDid ∧
    rb.oldEnclave.enclaveBindingActive = false ∧
    isPohAccepted (verifyAndEmitSwPoh1 c rb.oldEnclave nowSec) = false ∧
    isPohAccepted (verifyAndEmitSwPoh1 c rb.newEnclave nowSec) = false := by
  dsimp only [rebindWalletToNewDevice]
  refine ⟨rfl, rfl, rfl, ?_, ?_⟩
  · exact revoked_device_enclave_always_rejected c
      { oldProof with enclaveBindingActive := false } nowSec rfl
  · exact bot_without_biometric_always_rejected c
      { pqDid := oldProof.pqDid
        enclaveId := newEnclaveId
        pqRootValid := oldProof.pqRootValid
        enclaveHardwareBacked := newHardwareBacked
        localBiometricUnlocked := false
        livenessGesturePassed := false
        enclaveBindingActive := true
        biometricBytesLeaked := 0 }
      nowSec (Or.inl rfl)

theorem recovery_rebind_succeeds_after_fresh_biometric
    (oldProof : EnclavePresenceProof)
    (newEnclaveId : Nat)
    (c : HumanPresenceChallenge)
    (nowSec : Nat)
    (hPq : oldProof.pqRootValid = true)
    (hCtr : c.newCounter > c.prevCounter)
    (hGe : nowSec ≥ c.issuedAtSec)
    (hFresh : nowSec - c.issuedAtSec ≤ c.ttlSec)
    (hTtl : c.ttlSec ≤ maxPohChallengeTtlSec) :
    let rb := rebindWalletToNewDevice oldProof newEnclaveId true
    let unlocked := unlockReboundEnclaveWithBiometric rb.newEnclave
    ∃ att,
      verifyAndEmitSwPoh1 c unlocked nowSec = .accepted att ∧
      att.pqDid = oldProof.pqDid ∧
      att.enclaveId = newEnclaveId ∧
      att.biometricBytesInPayload = 0 ∧
      att.rawSeedBytesInPayload = 0 ∧
      att.ambientCloudEgressBytes = 0 := by
  dsimp only [rebindWalletToNewDevice, unlockReboundEnclaveWithBiometric]
  have hAcc :
      isPohAccepted
        (verifyAndEmitSwPoh1 c
          { pqDid := oldProof.pqDid
            enclaveId := newEnclaveId
            pqRootValid := oldProof.pqRootValid
            enclaveHardwareBacked := true
            localBiometricUnlocked := true
            livenessGesturePassed := true
            enclaveBindingActive := true
            biometricBytesLeaked := 0 }
          nowSec) = true := by
    exact (poh_attestation_valid_iff c _ nowSec).mpr
      ⟨hPq, rfl, rfl, rfl, rfl, hCtr, hGe, hFresh, hTtl⟩
  cases hDec :
      verifyAndEmitSwPoh1 c
        { pqDid := oldProof.pqDid
          enclaveId := newEnclaveId
          pqRootValid := oldProof.pqRootValid
          enclaveHardwareBacked := true
          localBiometricUnlocked := true
          livenessGesturePassed := true
          enclaveBindingActive := true
          biometricBytesLeaked := 0 }
        nowSec with
  | rejected r =>
      rw [hDec] at hAcc
      cases hAcc
  | accepted att =>
      have hZero := biometric_template_zero_egress c _ nowSec att hDec
      have hIds : att.pqDid = oldProof.pqDid ∧ att.enclaveId = newEnclaveId := by
        unfold verifyAndEmitSwPoh1 at hDec
        simp only [hPq, Bool.true_eq_false, ↓reduceIte] at hDec
        split at hDec
        · cases hDec
        · split at hDec
          · cases hDec
          · split at hDec
            · cases hDec
            · split at hDec
              · cases hDec
              · injection hDec with hEq
                subst hEq
                exact ⟨rfl, rfl⟩
      exact ⟨att, rfl, hIds.1, hIds.2, hZero.1, hZero.2.1, hZero.2.2⟩


/-! ## SETUP1 — Monotonic Guided Setup & Introspection Loop FSM -/

/-- Six-stage monotonic guided setup lifecycle (`0..6`). -/
inductive SetupStage where
  | step0Uninitialized
  | step1HardwareProbed
  | step2ModelsAndKvPlanned
  | step3PrivacyBubbleLocked
  | step4PqWalletSecured
  | step5HumanEnclaveBound
  | step6SovereignReady
  deriving DecidableEq, Repr

def SetupStage.rank : SetupStage → Nat
  | .step0Uninitialized       => 0
  | .step1HardwareProbed      => 1
  | .step2ModelsAndKvPlanned  => 2
  | .step3PrivacyBubbleLocked => 3
  | .step4PqWalletSecured     => 4
  | .step5HumanEnclaveBound   => 5
  | .step6SovereignReady      => 6

def SetupStage.name : SetupStage → String
  | .step0Uninitialized       => "step0_uninitialized"
  | .step1HardwareProbed      => "step1_hardware_probed"
  | .step2ModelsAndKvPlanned  => "step2_models_and_kv_planned"
  | .step3PrivacyBubbleLocked => "step3_privacy_bubble_locked"
  | .step4PqWalletSecured     => "step4_pq_wallet_secured"
  | .step5HumanEnclaveBound   => "step5_human_enclave_bound"
  | .step6SovereignReady      => "step6_sovereign_ready"

/-- Complete guided setup session state. -/
structure SetupSessionState where
  stage : SetupStage
  hardware : Option HardwareProfile
  plannedTier : Option ModelTier
  plannedKv : Option KvPrecision
  plannedSubstrate : Option ExecutionSubstrate
  privacyBubbleLocked : Bool
  pqDid : Option Nat
  enclaveId : Option Nat
  humanEnclaveBound : Bool
  cloudEgressBytes : Nat
  deriving DecidableEq, Repr

/-- Fresh zero-egress uninitialized setup state (`Step0Uninitialized`). -/
def initialSetupState : SetupSessionState :=
  { stage := .step0Uninitialized
    hardware := none
    plannedTier := none
    plannedKv := none
    plannedSubstrate := none
    privacyBubbleLocked := false
    pqDid := none
    enclaveId := none
    humanEnclaveBound := false
    cloudEgressBytes := 0 }

/-- Offline events driving the guided setup & runtime re-introspection FSM. -/
inductive SetupEvent where
  | probeHardware (profile : HardwareProfile)
  | planModelsAndKv
  | lockPrivacyBubble
  | securePqWallet (pqDid : Nat)
  | bindHumanEnclave (enclaveId : Nat) (biometricPassed livenessPassed hardwareBacked : Bool)
  | finalizeSovereignReady
  | runtimeHardwareShift (newProfile : HardwareProfile)
  deriving DecidableEq, Repr

def SetupEvent.name : SetupEvent → String
  | .probeHardware _          => "probe_hardware"
  | .planModelsAndKv          => "plan_models_and_kv"
  | .lockPrivacyBubble        => "lock_privacy_bubble"
  | .securePqWallet _         => "secure_pq_wallet"
  | .bindHumanEnclave _ _ _ _ => "bind_human_enclave"
  | .finalizeSovereignReady   => "finalize_sovereign_ready"
  | .runtimeHardwareShift _   => "runtime_hardware_shift"

def SetupEvent.isRuntimeShift : SetupEvent → Bool
  | .runtimeHardwareShift _ => true
  | _                       => false

/-- High-risk PQ / `swpoh1` signing authorization gate:
    unconditionally blocked in stages `0..4`, enabled ONLY at
    `Step5HumanEnclaveBound` or `Step6SovereignReady` with locked bubble,
    secured PQ DID, and bound human enclave. -/
def canPerformHighRiskPqPohSigning (s : SetupSessionState) : Bool :=
  match s.stage with
  | .step5HumanEnclaveBound | .step6SovereignReady =>
      s.pqDid.isSome && s.enclaveId.isSome && s.humanEnclaveBound && s.privacyBubbleLocked
  | _ => false

/-- Single deterministic offline transition of the guided setup FSM.
    Note: `securePqWallet` and `bindHumanEnclave` also refuse to overwrite an
    already-secured PQ identity or already-bound human enclave. -/
def stepSetup (s : SetupSessionState) (ev : SetupEvent) : Option SetupSessionState :=
  match ev with
  | .probeHardware profile =>
      match s.stage with
      | .step0Uninitialized =>
          some { s with
            stage := .step1HardwareProbed
            hardware := some profile }
      | _ => none
  | .planModelsAndKv =>
      match s.stage, s.hardware with
      | .step1HardwareProbed, some profile =>
          let tier := selectRunnableModelTier profile
          let kv := selectOptimalKvPrecision profile tier
          let sub := selectExecutionSubstrate profile
          some { s with
            stage := .step2ModelsAndKvPlanned
            plannedTier := some tier
            plannedKv := some kv
            plannedSubstrate := some sub }
      | _, _ => none
  | .lockPrivacyBubble =>
      match s.stage with
      | .step2ModelsAndKvPlanned =>
          some { s with
            stage := .step3PrivacyBubbleLocked
            privacyBubbleLocked := true }
      | _ => none
  | .securePqWallet did =>
      match s.stage, s.pqDid with
      | .step3PrivacyBubbleLocked, none =>
          some { s with
            stage := .step4PqWalletSecured
            pqDid := some did }
      | _, _ => none
  | .bindHumanEnclave eid bio liveness hwBacked =>
      match s.stage, s.enclaveId, s.humanEnclaveBound with
      | .step4PqWalletSecured, none, false =>
          if bio = true ∧ liveness = true ∧ hwBacked = true then
            some { s with
              stage := .step5HumanEnclaveBound
              enclaveId := some eid
              humanEnclaveBound := true }
          else
            none
      | _, _, _ => none
  | .finalizeSovereignReady =>
      match s.stage with
      | .step5HumanEnclaveBound =>
          some { s with stage := .step6SovereignReady }
      | _ => none
  | .runtimeHardwareShift newProfile =>
      match s.stage with
      | .step0Uninitialized => none
      | .step1HardwareProbed =>
          some { s with hardware := some newProfile }
      | _ =>
          let tier := selectRunnableModelTier newProfile
          let kv := selectOptimalKvPrecision newProfile tier
          let sub := selectExecutionSubstrate newProfile
          some { s with
            hardware := some newProfile
            plannedTier := some tier
            plannedKv := some kv
            plannedSubstrate := some sub }

/-- Execute a finite sequence of guided setup events (fails closed on first `none`). -/
def runSetupTrace (s : SetupSessionState) : List SetupEvent → Option SetupSessionState
  | []        => some s
  | ev :: evs =>
      match stepSetup s ev with
      | none    => none
      | some s' => runSetupTrace s' evs

/-- Reachability invariant characterizing well-formed setup states at every stage. -/
def SetupSessionState.wellFormed (s : SetupSessionState) : Prop :=
  (s.stage.rank ≥ 1 → s.hardware.isSome = true) ∧
  (s.stage.rank ≥ 2 →
    s.plannedTier.isSome = true ∧
    s.plannedKv.isSome = true ∧
    s.plannedSubstrate.isSome = true) ∧
  (s.stage.rank ≥ 3 → s.privacyBubbleLocked = true) ∧
  (s.stage.rank ≥ 4 → s.pqDid.isSome = true) ∧
  (s.stage.rank < 4 → s.pqDid = none) ∧
  (s.stage.rank ≥ 5 → s.enclaveId.isSome = true ∧ s.humanEnclaveBound = true) ∧
  (s.stage.rank < 5 → s.enclaveId = none ∧ s.humanEnclaveBound = false)

/-! ### SETUP1 Theorems -/

theorem initialSetupState_wellFormed : initialSetupState.wellFormed := by
  refine ⟨?_, ?_, ?_, ?_, ?_, ?_, ?_⟩
  · intro h; simp [initialSetupState, SetupStage.rank] at h
  · intro h; simp [initialSetupState, SetupStage.rank] at h
  · intro h; simp [initialSetupState, SetupStage.rank] at h
  · intro h; simp [initialSetupState, SetupStage.rank] at h
  · intro _; rfl
  · intro h; simp [initialSetupState, SetupStage.rank] at h
  · intro _; exact ⟨rfl, rfl⟩

theorem stepSetup_preserves_wellFormed
    (s s' : SetupSessionState) (ev : SetupEvent)
    (hWf : s.wellFormed)
    (hStep : stepSetup s ev = some s') :
    s'.wellFormed := by
  rcases hWf with ⟨h1, h2, h3, h4, h4lt, h5, h5lt⟩
  cases ev with
  | probeHardware profile =>
      unfold stepSetup at hStep
      cases hs : s.stage <;> simp [hs] at hStep
      subst hStep
      have hLt4 : s.stage.rank < 4 := by simp [hs, SetupStage.rank]
      have hLt5 : s.stage.rank < 5 := by simp [hs, SetupStage.rank]
      refine ⟨?_, ?_, ?_, ?_, ?_, ?_, ?_⟩
      · intro _; rfl
      · intro h; simp [SetupStage.rank] at h
      · intro h; simp [SetupStage.rank] at h
      · intro h; simp [SetupStage.rank] at h
      · intro _; exact h4lt hLt4
      · intro h; simp [SetupStage.rank] at h
      · intro _; exact h5lt hLt5
  | planModelsAndKv =>
      unfold stepSetup at hStep
      cases hs : s.stage <;> cases hh : s.hardware <;> simp [hs, hh] at hStep
      subst hStep
      have hLt4 : s.stage.rank < 4 := by simp [hs, SetupStage.rank]
      have hLt5 : s.stage.rank < 5 := by simp [hs, SetupStage.rank]
      refine ⟨?_, ?_, ?_, ?_, ?_, ?_, ?_⟩
      · intro _; simp
      · intro _; exact ⟨rfl, rfl, rfl⟩
      · intro h; simp [SetupStage.rank] at h
      · intro h; simp [SetupStage.rank] at h
      · intro _; exact h4lt hLt4
      · intro h; simp [SetupStage.rank] at h
      · intro _; exact h5lt hLt5
  | lockPrivacyBubble =>
      unfold stepSetup at hStep
      cases hs : s.stage <;> simp [hs] at hStep
      subst hStep
      have hRank2 : s.stage.rank ≥ 2 := by simp [hs, SetupStage.rank]
      have hRank1 : s.stage.rank ≥ 1 := by simp [hs, SetupStage.rank]
      have hLt4 : s.stage.rank < 4 := by simp [hs, SetupStage.rank]
      have hLt5 : s.stage.rank < 5 := by simp [hs, SetupStage.rank]
      refine ⟨?_, ?_, ?_, ?_, ?_, ?_, ?_⟩
      · intro _; exact h1 hRank1
      · intro _; exact h2 hRank2
      · intro _; rfl
      · intro h; simp [SetupStage.rank] at h
      · intro _; exact h4lt hLt4
      · intro h; simp [SetupStage.rank] at h
      · intro _; exact h5lt hLt5
  | securePqWallet did =>
      unfold stepSetup at hStep
      cases hs : s.stage <;> cases hd : s.pqDid <;> simp [hs, hd] at hStep
      subst hStep
      have hRank3 : s.stage.rank ≥ 3 := by simp [hs, SetupStage.rank]
      have hRank2 : s.stage.rank ≥ 2 := by simp [hs, SetupStage.rank]
      have hRank1 : s.stage.rank ≥ 1 := by simp [hs, SetupStage.rank]
      have hLt5 : s.stage.rank < 5 := by simp [hs, SetupStage.rank]
      refine ⟨?_, ?_, ?_, ?_, ?_, ?_, ?_⟩
      · intro _; exact h1 hRank1
      · intro _; exact h2 hRank2
      · intro _; exact h3 hRank3
      · intro _; rfl
      · intro h; simp [SetupStage.rank] at h
      · intro h; simp [SetupStage.rank] at h
      · intro _; exact h5lt hLt5
  | bindHumanEnclave eid bio liveness hwBacked =>
      unfold stepSetup at hStep
      cases hs : s.stage <;> cases he : s.enclaveId <;> cases hb : s.humanEnclaveBound <;>
        simp [hs, he, hb] at hStep
      rcases hStep with ⟨⟨_, _, _⟩, hEq⟩
      subst hEq
      have hRank4 : s.stage.rank ≥ 4 := by simp [hs, SetupStage.rank]
      have hRank3 : s.stage.rank ≥ 3 := by simp [hs, SetupStage.rank]
      have hRank2 : s.stage.rank ≥ 2 := by simp [hs, SetupStage.rank]
      have hRank1 : s.stage.rank ≥ 1 := by simp [hs, SetupStage.rank]
      refine ⟨?_, ?_, ?_, ?_, ?_, ?_, ?_⟩
      · intro _; exact h1 hRank1
      · intro _; exact h2 hRank2
      · intro _; exact h3 hRank3
      · intro _; exact h4 hRank4
      · intro h; simp [SetupStage.rank] at h
      · intro _; exact ⟨rfl, rfl⟩
      · intro h; simp [SetupStage.rank] at h
  | finalizeSovereignReady =>
      unfold stepSetup at hStep
      cases hs : s.stage <;> simp [hs] at hStep
      subst hStep
      have hRank5 : s.stage.rank ≥ 5 := by simp [hs, SetupStage.rank]
      have hRank4 : s.stage.rank ≥ 4 := by simp [hs, SetupStage.rank]
      have hRank3 : s.stage.rank ≥ 3 := by simp [hs, SetupStage.rank]
      have hRank2 : s.stage.rank ≥ 2 := by simp [hs, SetupStage.rank]
      have hRank1 : s.stage.rank ≥ 1 := by simp [hs, SetupStage.rank]
      refine ⟨?_, ?_, ?_, ?_, ?_, ?_, ?_⟩
      · intro _; exact h1 hRank1
      · intro _; exact h2 hRank2
      · intro _; exact h3 hRank3
      · intro _; exact h4 hRank4
      · intro h; simp [SetupStage.rank] at h
      · intro _; exact h5 hRank5
      · intro h; simp [SetupStage.rank] at h
  | runtimeHardwareShift newProfile =>
      unfold stepSetup at hStep
      cases hs : s.stage <;> simp [hs] at hStep <;> subst hStep
      · refine ⟨fun _ => rfl,
                fun h => by simp [SetupStage.rank] at h,
                fun h => by simp [SetupStage.rank] at h,
                fun h => by simp [SetupStage.rank] at h,
                fun h => h4lt (by simpa [hs] using h),
                fun h => by simp [SetupStage.rank] at h,
                fun h => h5lt (by simpa [hs] using h)⟩
      · refine ⟨fun _ => rfl, fun _ => ⟨rfl, rfl, rfl⟩,
                fun h => h3 (by simpa [hs] using h),
                fun h => h4 (by simpa [hs] using h),
                fun h => h4lt (by simpa [hs] using h),
                fun h => h5 (by simpa [hs] using h),
                fun h => h5lt (by simpa [hs] using h)⟩
      · refine ⟨fun _ => rfl, fun _ => ⟨rfl, rfl, rfl⟩,
                fun h => h3 (by simpa [hs] using h),
                fun h => h4 (by simpa [hs] using h),
                fun h => h4lt (by simpa [hs] using h),
                fun h => h5 (by simpa [hs] using h),
                fun h => h5lt (by simpa [hs] using h)⟩
      · refine ⟨fun _ => rfl, fun _ => ⟨rfl, rfl, rfl⟩,
                fun h => h3 (by simpa [hs] using h),
                fun h => h4 (by simpa [hs] using h),
                fun h => h4lt (by simpa [hs] using h),
                fun h => h5 (by simpa [hs] using h),
                fun h => h5lt (by simpa [hs] using h)⟩
      · refine ⟨fun _ => rfl, fun _ => ⟨rfl, rfl, rfl⟩,
                fun h => h3 (by simpa [hs] using h),
                fun h => h4 (by simpa [hs] using h),
                fun h => h4lt (by simpa [hs] using h),
                fun h => h5 (by simpa [hs] using h),
                fun h => h5lt (by simpa [hs] using h)⟩
      · refine ⟨fun _ => rfl, fun _ => ⟨rfl, rfl, rfl⟩,
                fun h => h3 (by simpa [hs] using h),
                fun h => h4 (by simpa [hs] using h),
                fun h => h4lt (by simpa [hs] using h),
                fun h => h5 (by simpa [hs] using h),
                fun h => h5lt (by simpa [hs] using h)⟩

theorem runSetupTrace_preserves_wellFormed
    (evs : List SetupEvent) (s s' : SetupSessionState)
    (hWf : s.wellFormed)
    (hTrace : runSetupTrace s evs = some s') :
    s'.wellFormed := by
  induction evs generalizing s with
  | nil =>
      simp [runSetupTrace] at hTrace
      subst hTrace
      exact hWf
  | cons ev rest ih =>
      unfold runSetupTrace at hTrace
      cases hStep : stepSetup s ev with
      | none => rw [hStep] at hTrace; cases hTrace
      | some sm =>
          rw [hStep] at hTrace
          exact ih sm (stepSetup_preserves_wellFormed s sm ev hWf hStep) hTrace

theorem setup_progress_monotonic
    (s s' : SetupSessionState) (ev : SetupEvent)
    (hStep : stepSetup s ev = some s') :
    s'.stage.rank ≥ s.stage.rank ∧
    s'.cloudEgressBytes = s.cloudEgressBytes ∧
    (s.pqDid.isSome = true → s'.pqDid = s.pqDid) ∧
    (s.humanEnclaveBound = true → s'.humanEnclaveBound = true ∧ s'.enclaveId = s.enclaveId) ∧
    (ev.isRuntimeShift = false → s'.stage.rank = s.stage.rank + 1) ∧
    (ev.isRuntimeShift = true →
      s'.stage = s.stage ∧
      s'.pqDid = s.pqDid ∧
      s'.enclaveId = s.enclaveId ∧
      s'.humanEnclaveBound = s.humanEnclaveBound) := by
  cases ev with
  | probeHardware profile =>
      unfold stepSetup at hStep
      cases hs : s.stage <;> simp [hs] at hStep
      subst hStep
      simp [SetupStage.rank, SetupEvent.isRuntimeShift]
  | planModelsAndKv =>
      unfold stepSetup at hStep
      cases hs : s.stage <;> cases hh : s.hardware <;> simp [hs, hh] at hStep
      subst hStep
      simp [SetupStage.rank, SetupEvent.isRuntimeShift]
  | lockPrivacyBubble =>
      unfold stepSetup at hStep
      cases hs : s.stage <;> simp [hs] at hStep
      subst hStep
      simp [SetupStage.rank, SetupEvent.isRuntimeShift]
  | securePqWallet did =>
      unfold stepSetup at hStep
      cases hs : s.stage <;> cases hd : s.pqDid <;> simp [hs, hd] at hStep
      subst hStep
      simp [SetupStage.rank, SetupEvent.isRuntimeShift]
  | bindHumanEnclave eid bio liveness hwBacked =>
      unfold stepSetup at hStep
      cases hs : s.stage <;> cases he : s.enclaveId <;> cases hb : s.humanEnclaveBound <;>
        simp [hs, he, hb] at hStep
      rcases hStep with ⟨_, hEq⟩
      subst hEq
      simp [SetupStage.rank, SetupEvent.isRuntimeShift]
  | finalizeSovereignReady =>
      unfold stepSetup at hStep
      cases hs : s.stage <;> simp [hs] at hStep
      subst hStep
      simp [SetupStage.rank, SetupEvent.isRuntimeShift]
  | runtimeHardwareShift newProfile =>
      unfold stepSetup at hStep
      cases hs : s.stage <;> simp [hs] at hStep <;> subst hStep <;>
        simp [SetupStage.rank, SetupEvent.isRuntimeShift]

theorem setup_strict_advance_on_non_shift
    (s s' : SetupSessionState) (ev : SetupEvent)
    (hNotShift : ev.isRuntimeShift = false)
    (hStep : stepSetup s ev = some s') :
    s'.stage.rank = s.stage.rank + 1 :=
  (setup_progress_monotonic s s' ev hStep).2.2.2.2.1 hNotShift

theorem setup_trace_monotonic_and_offline
    (evs : List SetupEvent) (s s' : SetupSessionState)
    (hTrace : runSetupTrace s evs = some s') :
    s'.stage.rank ≥ s.stage.rank ∧
    s'.cloudEgressBytes = s.cloudEgressBytes ∧
    (s.pqDid.isSome = true → s'.pqDid = s.pqDid) ∧
    (s.humanEnclaveBound = true → s'.humanEnclaveBound = true ∧ s'.enclaveId = s.enclaveId) := by
  induction evs generalizing s with
  | nil =>
      simp [runSetupTrace] at hTrace
      subst hTrace
      exact ⟨Nat.le_refl _, rfl, fun _ => rfl, fun h => ⟨h, rfl⟩⟩
  | cons ev rest ih =>
      unfold runSetupTrace at hTrace
      cases hStep : stepSetup s ev with
      | none => rw [hStep] at hTrace; cases hTrace
      | some sm =>
          rw [hStep] at hTrace
          have h1 := setup_progress_monotonic s sm ev hStep
          have h2 := ih sm hTrace
          refine ⟨Nat.le_trans h1.1 h2.1, by rw [h2.2.1, h1.2.1], ?_, ?_⟩
          · intro hPq
            have hEq1 := h1.2.2.1 hPq
            have hSmPq : sm.pqDid.isSome = true := by rw [hEq1]; exact hPq
            rw [h2.2.2.1 hSmPq, hEq1]
          · intro hBound
            have ⟨hB1, hE1⟩ := h1.2.2.2.1 hBound
            have ⟨hB2, hE2⟩ := h2.2.2.2 hB1
            exact ⟨hB2, by rw [hE2, hE1]⟩

theorem signing_blocked_before_pq_and_human_bind
    (s : SetupSessionState)
    (hStage : s.stage.rank ≤ 4) :
    canPerformHighRiskPqPohSigning s = false := by
  unfold canPerformHighRiskPqPohSigning
  cases hs : s.stage <;> simp [hs, SetupStage.rank] at hStage ⊢

theorem signing_enabled_only_at_step5_or_step6
    (s : SetupSessionState)
    (hSign : canPerformHighRiskPqPohSigning s = true) :
    (s.stage = .step5HumanEnclaveBound ∨ s.stage = .step6SovereignReady) ∧
    s.pqDid.isSome = true ∧
    s.enclaveId.isSome = true ∧
    s.humanEnclaveBound = true ∧
    s.privacyBubbleLocked = true := by
  unfold canPerformHighRiskPqPohSigning at hSign
  cases hs : s.stage <;> simp [hs] at hSign
  · exact ⟨Or.inl rfl, hSign.1.1.1, hSign.1.1.2, hSign.1.2, hSign.2⟩
  · exact ⟨Or.inr rfl, hSign.1.1.1, hSign.1.1.2, hSign.1.2, hSign.2⟩

theorem setup_never_deadlocks
    (s : SetupSessionState)
    (hWf : s.wellFormed)
    (hNotDone : s.stage.rank ≤ 5)
    (p : HardwareProfile)
    (did enclaveId : Nat) :
    ∃ (evs : List SetupEvent) (sFinal : SetupSessionState),
      runSetupTrace s evs = some sFinal ∧
      sFinal.stage = .step6SovereignReady ∧
      sFinal.cloudEgressBytes = s.cloudEgressBytes ∧
      canPerformHighRiskPqPohSigning sFinal = true := by
  rcases hWf with ⟨h1, _, h3, h4, h4lt, h5, h5lt⟩
  cases hs : s.stage
  · -- Step 0
    have hPqNone : s.pqDid = none := h4lt (by simp [hs, SetupStage.rank])
    have ⟨hEncNone, hBoundFalse⟩ := h5lt (by simp [hs, SetupStage.rank])
    let sFinal : SetupSessionState :=
      { s with
        stage := .step6SovereignReady
        hardware := some p
        plannedTier := some (selectRunnableModelTier p)
        plannedKv := some (selectOptimalKvPrecision p (selectRunnableModelTier p))
        plannedSubstrate := some (selectExecutionSubstrate p)
        privacyBubbleLocked := true
        pqDid := some did
        enclaveId := some enclaveId
        humanEnclaveBound := true }
    refine ⟨[ .probeHardware p
            , .planModelsAndKv
            , .lockPrivacyBubble
            , .securePqWallet did
            , .bindHumanEnclave enclaveId true true true
            , .finalizeSovereignReady ], sFinal, ?_, rfl, rfl, rfl⟩
    simp [sFinal, runSetupTrace, stepSetup, hs, hPqNone, hEncNone, hBoundFalse]
  · -- Step 1
    have hHwSome : s.hardware.isSome = true := h1 (by simp [hs, SetupStage.rank])
    cases hh : s.hardware with
    | none => rw [hh] at hHwSome; cases hHwSome
    | some hw =>
        have hPqNone : s.pqDid = none := h4lt (by simp [hs, SetupStage.rank])
        have ⟨hEncNone, hBoundFalse⟩ := h5lt (by simp [hs, SetupStage.rank])
        let sFinal : SetupSessionState :=
          { s with
            stage := .step6SovereignReady
            plannedTier := some (selectRunnableModelTier hw)
            plannedKv := some (selectOptimalKvPrecision hw (selectRunnableModelTier hw))
            plannedSubstrate := some (selectExecutionSubstrate hw)
            privacyBubbleLocked := true
            pqDid := some did
            enclaveId := some enclaveId
            humanEnclaveBound := true }
        refine ⟨[ .planModelsAndKv
                , .lockPrivacyBubble
                , .securePqWallet did
                , .bindHumanEnclave enclaveId true true true
                , .finalizeSovereignReady ], sFinal, ?_, rfl, rfl, rfl⟩
        simp [sFinal, runSetupTrace, stepSetup, hs, hh, hPqNone, hEncNone, hBoundFalse]
  · -- Step 2
    have hPqNone : s.pqDid = none := h4lt (by simp [hs, SetupStage.rank])
    have ⟨hEncNone, hBoundFalse⟩ := h5lt (by simp [hs, SetupStage.rank])
    let sFinal : SetupSessionState :=
      { s with
        stage := .step6SovereignReady
        privacyBubbleLocked := true
        pqDid := some did
        enclaveId := some enclaveId
        humanEnclaveBound := true }
    refine ⟨[ .lockPrivacyBubble
            , .securePqWallet did
            , .bindHumanEnclave enclaveId true true true
            , .finalizeSovereignReady ], sFinal, ?_, rfl, rfl, rfl⟩
    simp [sFinal, runSetupTrace, stepSetup, hs, hPqNone, hEncNone, hBoundFalse]
  · -- Step 3
    have hPriv : s.privacyBubbleLocked = true := h3 (by simp [hs, SetupStage.rank])
    have hPqNone : s.pqDid = none := h4lt (by simp [hs, SetupStage.rank])
    have ⟨hEncNone, hBoundFalse⟩ := h5lt (by simp [hs, SetupStage.rank])
    let sFinal : SetupSessionState :=
      { s with
        stage := .step6SovereignReady
        pqDid := some did
        enclaveId := some enclaveId
        humanEnclaveBound := true }
    refine ⟨[ .securePqWallet did
            , .bindHumanEnclave enclaveId true true true
            , .finalizeSovereignReady ], sFinal, ?_, rfl, rfl, ?_⟩
    · simp [sFinal, runSetupTrace, stepSetup, hs, hPqNone, hEncNone, hBoundFalse]
    · simp [sFinal, canPerformHighRiskPqPohSigning, hPriv]
  · -- Step 4
    have hPriv : s.privacyBubbleLocked = true := h3 (by simp [hs, SetupStage.rank])
    have hPqSome : s.pqDid.isSome = true := h4 (by simp [hs, SetupStage.rank])
    have ⟨hEncNone, hBoundFalse⟩ := h5lt (by simp [hs, SetupStage.rank])
    let sFinal : SetupSessionState :=
      { s with
        stage := .step6SovereignReady
        enclaveId := some enclaveId
        humanEnclaveBound := true }
    refine ⟨[ .bindHumanEnclave enclaveId true true true
            , .finalizeSovereignReady ], sFinal, ?_, rfl, rfl, ?_⟩
    · simp [sFinal, runSetupTrace, stepSetup, hs, hEncNone, hBoundFalse]
    · simp [sFinal, canPerformHighRiskPqPohSigning, hPqSome, hPriv]
  · -- Step 5
    have hPriv : s.privacyBubbleLocked = true := h3 (by simp [hs, SetupStage.rank])
    have hPqSome : s.pqDid.isSome = true := h4 (by simp [hs, SetupStage.rank])
    have ⟨hEncSome, hBound⟩ := h5 (by simp [hs, SetupStage.rank])
    let sFinal : SetupSessionState :=
      { s with stage := .step6SovereignReady }
    refine ⟨[.finalizeSovereignReady], sFinal, ?_, rfl, rfl, ?_⟩
    · simp [sFinal, runSetupTrace, stepSetup, hs]
    · simp [sFinal, canPerformHighRiskPqPohSigning, hPqSome, hEncSome, hBound, hPriv]
  · -- Step 6 (excluded by `hNotDone`)
    simp [hs, SetupStage.rank] at hNotDone

theorem hardware_change_reintrospect_preserves_identity
    (s : SetupSessionState)
    (newProfile : HardwareProfile)
    (hStage : s.stage = .step4PqWalletSecured ∨
              s.stage = .step5HumanEnclaveBound ∨
              s.stage = .step6SovereignReady) :
    ∃ s',
      stepSetup s (.runtimeHardwareShift newProfile) = some s' ∧
      s'.stage = s.stage ∧
      s'.hardware = some newProfile ∧
      s'.plannedTier = some (selectRunnableModelTier newProfile) ∧
      s'.plannedKv = some (selectOptimalKvPrecision newProfile (selectRunnableModelTier newProfile)) ∧
      s'.plannedSubstrate = some (selectExecutionSubstrate newProfile) ∧
      s'.pqDid = s.pqDid ∧
      s'.enclaveId = s.enclaveId ∧
      s'.humanEnclaveBound = s.humanEnclaveBound ∧
      s'.privacyBubbleLocked = s.privacyBubbleLocked ∧
      s'.cloudEgressBytes = s.cloudEgressBytes := by
  let s' : SetupSessionState :=
    { s with
      hardware := some newProfile
      plannedTier := some (selectRunnableModelTier newProfile)
      plannedKv := some (selectOptimalKvPrecision newProfile (selectRunnableModelTier newProfile))
      plannedSubstrate := some (selectExecutionSubstrate newProfile) }
  rcases hStage with h4 | h5 | h6
  · refine ⟨s', ?_, rfl, rfl, rfl, rfl, rfl, rfl, rfl, rfl, rfl, rfl⟩
    simp [s', stepSetup, h4]
  · refine ⟨s', ?_, rfl, rfl, rfl, rfl, rfl, rfl, rfl, rfl, rfl, rfl⟩
    simp [s', stepSetup, h5]
  · refine ⟨s', ?_, rfl, rfl, rfl, rfl, rfl, rfl, rfl, rfl, rfl, rfl⟩
    simp [s', stepSetup, h6]

theorem runtime_thermal_spike_downshifts_preserving_identity
    (s : SetupSessionState)
    (hotProfile : HardwareProfile)
    (hReady : s.stage = .step6SovereignReady)
    (hRam : hotProfile.availRamMb ≥ 700)
    (hHot : hotProfile.thermalState ≥ 3) :
    ∃ s',
      stepSetup s (.runtimeHardwareShift hotProfile) = some s' ∧
      s'.stage = .step6SovereignReady ∧
      s'.plannedTier = some .tier1Router270M ∧
      s'.plannedKv = some .turboQuantK3V2 ∧
      s'.pqDid = s.pqDid ∧
      s'.enclaveId = s.enclaveId ∧
      s'.humanEnclaveBound = s.humanEnclaveBound ∧
      canPerformHighRiskPqPohSigning s' = canPerformHighRiskPqPohSigning s ∧
      s'.cloudEgressBytes = s.cloudEgressBytes := by
  have ⟨s', hStep, hSt, _, hTier, hKv, _, hPq, hEnc, hB, hPriv, hEg⟩ :=
    hardware_change_reintrospect_preserves_identity s hotProfile (Or.inr (Or.inr hReady))
  have hDown : selectRunnableModelTier hotProfile = .tier1Router270M :=
    thermal_or_low_battery_downshifts_to_router hotProfile hRam (Or.inl hHot)
  have hKvTq : selectOptimalKvPrecision hotProfile .tier1Router270M = .turboQuantK3V2 := by
    unfold selectOptimalKvPrecision
    have hGe2 : hotProfile.thermalState ≥ 2 := by omega
    simp [hGe2]
  refine ⟨s', hStep, by rw [hSt, hReady], by rw [hTier, hDown], by rw [hKv, hDown, hKvTq],
          hPq, hEnc, hB, ?_, hEg⟩
  unfold canPerformHighRiskPqPohSigning
  rw [hSt, hPq, hEnc, hB, hPriv]

theorem runtime_lan_pair_upgrades_substrate_preserving_identity
    (s : SetupSessionState)
    (pairedProfile : HardwareProfile)
    (hStage : s.stage = .step5HumanEnclaveBound ∨ s.stage = .step6SovereignReady)
    (hMobile : pairedProfile.osKind = .ios ∨ pairedProfile.osKind = .android)
    (hLan : pairedProfile.lanPairedRamGb ≥ 8) :
    ∃ s',
      stepSetup s (.runtimeHardwareShift pairedProfile) = some s' ∧
      s'.stage = s.stage ∧
      s'.plannedSubstrate = some .pairedLanMicroVm ∧
      s'.pqDid = s.pqDid ∧
      s'.enclaveId = s.enclaveId ∧
      s'.humanEnclaveBound = s.humanEnclaveBound ∧
      canPerformHighRiskPqPohSigning s' = canPerformHighRiskPqPohSigning s ∧
      s'.cloudEgressBytes = s.cloudEgressBytes := by
  have hSt3 : s.stage = .step4PqWalletSecured ∨ s.stage = .step5HumanEnclaveBound ∨ s.stage = .step6SovereignReady :=
    Or.inr hStage
  have ⟨s', hStep, hSt, _, _, _, hSub, hPq, hEnc, hB, hPriv, hEg⟩ :=
    hardware_change_reintrospect_preserves_identity s pairedProfile hSt3
  have hLanSub : selectExecutionSubstrate pairedProfile = .pairedLanMicroVm :=
    (mobile_paired_lan_selected_iff pairedProfile hMobile).mpr hLan
  refine ⟨s', hStep, hSt, by rw [hSub, hLanSub], hPq, hEnc, hB, ?_, hEg⟩
  unfold canPerformHighRiskPqPohSigning
  rw [hSt, hPq, hEnc, hB, hPriv]


/-! ## `#eval` JSON Conformance Table Export (`hardware_setup_human_pq_table.json`) -/

def q (s : String) : String := "\"" ++ s ++ "\""
def row (cells : List String) : String := "[" ++ ",".intercalate (cells.map q) ++ "]"

-- Canonical real-device hardware fixtures (HWI1)
def hwAndroidGo2GbBlocked : HardwareProfile :=
  { ramMb := 2048, availRamMb := 520, jetsamMb := 0, pCores := 0, eCores := 4,
    gpuClass := .cpuOnly, npuTops := 0, thermalState := 0, batteryPct := 70,
    pluggedIn := false, osKind := .android, osApiLevel := 33, avfPkvm := false,
    lanPairedRamGb := 0 }

def hwAndroidGo2GbRouterFloor : HardwareProfile :=
  { hwAndroidGo2GbBlocked with availRamMb := 780 }

def hwIphoneSe4Gb : HardwareProfile :=
  { ramMb := 4096, availRamMb := 2100, jetsamMb := 2400, pCores := 2, eCores := 4,
    gpuClass := .mobileMid, npuTops := 15, thermalState := 0, batteryPct := 80,
    pluggedIn := false, osKind := .ios, osApiLevel := 18, avfPkvm := false,
    lanPairedRamGb := 0 }

def hwIphone13_6Gb : HardwareProfile :=
  { ramMb := 6144, availRamMb := 3400, jetsamMb := 3400, pCores := 2, eCores := 4,
    gpuClass := .mobileMid, npuTops := 15, thermalState := 1, batteryPct := 55,
    pluggedIn := false, osKind := .ios, osApiLevel := 18, avfPkvm := false,
    lanPairedRamGb := 0 }

def hwIphone16Pro8Gb : HardwareProfile :=
  { ramMb := 8192, availRamMb := 3900, jetsamMb := 4600, pCores := 2, eCores := 4,
    gpuClass := .mobileFlagship, npuTops := 35, thermalState := 0, batteryPct := 90,
    pluggedIn := false, osKind := .ios, osApiLevel := 18, avfPkvm := false,
    lanPairedRamGb := 0 }

def hwGalaxyS25S26Ultra12Gb : HardwareProfile :=
  { ramMb := 12288, availRamMb := 6400, jetsamMb := 0, pCores := 2, eCores := 6,
    gpuClass := .mobileFlagship, npuTops := 45, thermalState := 0, batteryPct := 85,
    pluggedIn := false, osKind := .android, osApiLevel := 35, avfPkvm := true,
    lanPairedRamGb := 0 }

def hwPixel10ProAndroid16Avf : HardwareProfile :=
  { ramMb := 16384, availRamMb := 7200, jetsamMb := 0, pCores := 2, eCores := 6,
    gpuClass := .mobileFlagship, npuTops := 50, thermalState := 0, batteryPct := 78,
    pluggedIn := false, osKind := .android, osApiLevel := 36, avfPkvm := true,
    lanPairedRamGb := 0 }

def hwIpadPro13_16Gb : HardwareProfile :=
  { ramMb := 16384, availRamMb := 8400, jetsamMb := 10240, pCores := 4, eCores := 6,
    gpuClass := .appleSilicon, npuTops := 38, thermalState := 0, batteryPct := 92,
    pluggedIn := false, osKind := .ios, osApiLevel := 18, avfPkvm := false,
    lanPairedRamGb := 0 }

def hwIpadPro13PairedLan : HardwareProfile :=
  { hwIpadPro13_16Gb with lanPairedRamGb := 32 }

def hwIphone13PairedLan : HardwareProfile :=
  { hwIphone13_6Gb with lanPairedRamGb := 16 }

def hwLegacyAndroidApi34 : HardwareProfile :=
  { ramMb := 8192, availRamMb := 3600, jetsamMb := 0, pCores := 2, eCores := 6,
    gpuClass := .mobileMid, npuTops := 20, thermalState := 0, batteryPct := 75,
    pluggedIn := false, osKind := .android, osApiLevel := 34, avfPkvm := true,
    lanPairedRamGb := 0 }

def hwAndroid15NoPkvm : HardwareProfile :=
  { hwLegacyAndroidApi34 with osApiLevel := 35, avfPkvm := false }

def hwThermalSerious3 : HardwareProfile :=
  { hwGalaxyS25S26Ultra12Gb with thermalState := 3 }

def hwThermalWarm2 : HardwareProfile :=
  { hwPixel10ProAndroid16Avf with thermalState := 2 }

def hwLowBatteryUnplugged : HardwareProfile :=
  { hwPixel10ProAndroid16Avf with pluggedIn := false, batteryPct := 10 }

def hwLowBatteryPluggedIn : HardwareProfile :=
  { hwPixel10ProAndroid16Avf with pluggedIn := true, batteryPct := 10 }

def hwDesktopWorkstation : HardwareProfile :=
  { ramMb := 65536, availRamMb := 32768, jetsamMb := 0, pCores := 12, eCores := 4,
    gpuClass := .appleSilicon, npuTops := 38, thermalState := 0, batteryPct := 100,
    pluggedIn := true, osKind := .desktop, osApiLevel := 15, avfPkvm := false,
    lanPairedRamGb := 0 }

def hwiCases : List (String × HardwareProfile) :=
  [ ("android_go_2gb_blocked_ram", hwAndroidGo2GbBlocked)
  , ("android_go_2gb_router_floor", hwAndroidGo2GbRouterFloor)
  , ("iphone_se_4gb_lfm3_gsq", hwIphoneSe4Gb)
  , ("iphone_13_6gb_lfm3_gsq", hwIphone13_6Gb)
  , ("iphone_16_pro_8gb_lfm3_gsq", hwIphone16Pro8Gb)
  , ("galaxy_s25_s26_ultra_12gb_vision", hwGalaxyS25S26Ultra12Gb)
  , ("pixel_10_pro_android16_avf", hwPixel10ProAndroid16Avf)
  , ("ipad_pro_13_16gb_m4_vision", hwIpadPro13_16Gb)
  , ("ipad_pro_13_paired_lan_microvm", hwIpadPro13PairedLan)
  , ("iphone_13_paired_lan_microvm", hwIphone13PairedLan)
  , ("legacy_android_api34_no_avf", hwLegacyAndroidApi34)
  , ("android15_avf_disabled_no_pkvm", hwAndroid15NoPkvm)
  , ("thermal_serious_3_downshift", hwThermalSerious3)
  , ("thermal_warm_2_caps_vision_to_lfm3", hwThermalWarm2)
  , ("low_battery_10pct_unplugged_downshift", hwLowBatteryUnplugged)
  , ("low_battery_10pct_plugged_in_allowed", hwLowBatteryPluggedIn)
  , ("desktop_workstation_local_dockerd", hwDesktopWorkstation) ]

def hwiRows : List String :=
  hwiCases.map fun (cid, p) =>
    let tier := selectRunnableModelTier p
    let kv := selectOptimalKvPrecision p tier
    let lfm3Kv := selectOptimalKvPrecision p .tier2CoderLfm3Gsq
    let sub := selectExecutionSubstrate p
    let dockerAvail := substrateAvailable p .desktopLocalDockerd
    let avfAvail := substrateAvailable p .androidAvfPkvmPodman
    row [ "hwi_hardware_introspection"
        , cid
        , "os=" ++ p.osKind.name ++
          "|api=" ++ toString p.osApiLevel ++
          "|avail_mb=" ++ toString p.availRamMb ++
          "|th=" ++ toString p.thermalState ++
          "|bat=" ++ toString p.batteryPct ++
          "|plug=" ++ toString p.pluggedIn ++
          "|avf=" ++ toString p.avfPkvm ++
          "|lan_gb=" ++ toString p.lanPairedRamGb
        , "tier=" ++ tier.name ++
          "|kv=" ++ kv.name ++
          "|lfm3_kv=" ++ lfm3Kv.name ++
          "|substrate=" ++ sub.name ++
          "|dockerd_avail=" ++ toString dockerAvail ++
          "|avf_avail=" ++ toString avfAvail ]

-- Proof-of-Human `swpoh1` fixtures (POH1)
def baseChallenge : HumanPresenceChallenge :=
  { nonce := 0x9F12A401
    issuedAtSec := 1770000000
    ttlSec := 120
    prevCounter := 41
    newCounter := 42 }

def validEnclaveProof : EnclavePresenceProof :=
  captureEnclavePresence 0x51A09C01 101 true true true true true

def pohCases : List (String × HumanPresenceChallenge × EnclavePresenceProof × Nat) :=
  [ ("valid_swpoh1_human_presence_fresh", baseChallenge, validEnclaveProof, 1770000045)
  , ("valid_swpoh1_ttl_boundary_120s", baseChallenge, validEnclaveProof, 1770000120)
  , ("bot_attack_no_biometric_rejected", baseChallenge,
      { validEnclaveProof with localBiometricUnlocked := false }, 1770000045)
  , ("bot_attack_no_liveness_rejected", baseChallenge,
      { validEnclaveProof with livenessGesturePassed := false }, 1770000045)
  , ("replay_attack_equal_counter_rejected",
      { baseChallenge with prevCounter := 42, newCounter := 42 }, validEnclaveProof, 1770000045)
  , ("replay_attack_rollback_counter_rejected",
      { baseChallenge with prevCounter := 42, newCounter := 41 }, validEnclaveProof, 1770000045)
  , ("expired_challenge_121s_rejected", baseChallenge, validEnclaveProof, 1770000121)
  , ("excessive_ttl_121s_rejected",
      { baseChallenge with ttlSec := 121 }, validEnclaveProof, 1770000000)
  , ("clock_skew_before_issue_rejected", baseChallenge, validEnclaveProof, 1769999999)
  , ("revoked_lost_phone_enclave_rejected", baseChallenge,
      { validEnclaveProof with enclaveBindingActive := false }, 1770000045)
  , ("software_emulated_enclave_rejected", baseChallenge,
      { validEnclaveProof with enclaveHardwareBacked := false }, 1770000045)
  , ("invalid_pq_root_sig_rejected", baseChallenge,
      { validEnclaveProof with pqRootValid := false }, 1770000045) ]

def pohRows : List String :=
  let singleRows := pohCases.map fun (cid, c, p, nowSec) =>
    let dec := verifyAndEmitSwPoh1 c p nowSec
    let acc := isPohAccepted dec
    let payloadStr :=
      match dec with
      | .accepted att =>
          "|bio_bytes=" ++ toString att.biometricBytesInPayload ++
          "|seed_bytes=" ++ toString att.rawSeedBytesInPayload ++
          "|egress=" ++ toString att.ambientCloudEgressBytes
      | .rejected _ =>
          "|bio_bytes=0|seed_bytes=0|egress=0"
    row [ "poh_swpoh1_attestation"
        , cid
        , "pq=" ++ toString p.pqRootValid ++
          "|hw=" ++ toString p.enclaveHardwareBacked ++
          "|act=" ++ toString p.enclaveBindingActive ++
          "|bio=" ++ toString p.localBiometricUnlocked ++
          "|live=" ++ toString p.livenessGesturePassed ++
          "|ctr=" ++ toString c.prevCounter ++ "->" ++ toString c.newCounter ++
          "|skew=" ++ toString (decide (nowSec < c.issuedAtSec)) ++
          "|age=" ++ toString (nowSec - c.issuedAtSec) ++
          "|ttl=" ++ toString c.ttlSec
        , "accepted=" ++ toString acc ++
          "|decision=" ++ dec.name ++
          payloadStr ]
  let rb := rebindWalletToNewDevice validEnclaveProof 202 true
  let oldAfter := verifyAndEmitSwPoh1 baseChallenge rb.oldEnclave 1770000045
  let newLocked := verifyAndEmitSwPoh1 baseChallenge rb.newEnclave 1770000045
  let newUnlocked := unlockReboundEnclaveWithBiometric rb.newEnclave
  let newAfterBio := verifyAndEmitSwPoh1 baseChallenge newUnlocked 1770000045
  let zeroEgressPostBio :=
    match newAfterBio with
    | .accepted att =>
        decide (att.biometricBytesInPayload = 0 ∧
                att.rawSeedBytesInPayload = 0 ∧
                att.ambientCloudEgressBytes = 0 ∧
                att.pqDid = validEnclaveProof.pqDid ∧
                att.enclaveId = 202)
    | .rejected _ => false
  let rebindRow :=
    row [ "poh_swpoh1_attestation"
        , "recovery_24word_rebind_and_fresh_unlock"
        , "old_enclave=101|new_enclave=202|recovered_24w=" ++ toString rb.recoveredVia24Words
        , "pq_did_preserved=" ++ toString (decide (rb.pqDid = validEnclaveProof.pqDid)) ++
          "|old_revoked=" ++ toString (!rb.oldEnclave.enclaveBindingActive) ++
          "|old_rejected=" ++ toString (!isPohAccepted oldAfter) ++
          "|new_pre_bio_rejected=" ++ toString (!isPohAccepted newLocked) ++
          "|new_post_bio_accepted=" ++ toString (isPohAccepted newAfterBio) ++
          "|zero_egress_and_did_match=" ++ toString zeroEgressPostBio ]
  singleRows ++ [rebindRow]

-- Monotonic guided setup FSM fixtures (SETUP1)
def setupAtStage (profile : HardwareProfile) (did eid : Nat) : Nat → SetupSessionState
  | 0 => initialSetupState
  | 1 => (runSetupTrace initialSetupState [.probeHardware profile]).getD initialSetupState
  | 2 => (runSetupTrace initialSetupState [.probeHardware profile, .planModelsAndKv]).getD initialSetupState
  | 3 => (runSetupTrace initialSetupState
            [.probeHardware profile, .planModelsAndKv, .lockPrivacyBubble]).getD initialSetupState
  | 4 => (runSetupTrace initialSetupState
            [.probeHardware profile, .planModelsAndKv, .lockPrivacyBubble,
             .securePqWallet did]).getD initialSetupState
  | 5 => (runSetupTrace initialSetupState
            [.probeHardware profile, .planModelsAndKv, .lockPrivacyBubble,
             .securePqWallet did, .bindHumanEnclave eid true true true]).getD initialSetupState
  | _ => (runSetupTrace initialSetupState
            [.probeHardware profile, .planModelsAndKv, .lockPrivacyBubble,
             .securePqWallet did, .bindHumanEnclave eid true true true,
             .finalizeSovereignReady]).getD initialSetupState

def optName {α : Type} (f : α → String) : Option α → String
  | none   => "none"
  | some x => f x

def setupRow (cid : String) (s : SetupSessionState) (ev : SetupEvent) : String :=
  match stepSetup s ev with
  | none =>
      row [ "setup_monotonic_fsm"
          , cid
          , "from=" ++ s.stage.name ++ "|ev=" ++ ev.name
          , "accepted=false|to=" ++ s.stage.name ++
            "|signing=" ++ toString (canPerformHighRiskPqPohSigning s) ++
            "|egress=" ++ toString s.cloudEgressBytes ]
  | some s' =>
      row [ "setup_monotonic_fsm"
          , cid
          , "from=" ++ s.stage.name ++ "|ev=" ++ ev.name
          , "accepted=true|to=" ++ s'.stage.name ++
            "|tier=" ++ optName ModelTier.name s'.plannedTier ++
            "|kv=" ++ optName KvPrecision.name s'.plannedKv ++
            "|substrate=" ++ optName ExecutionSubstrate.name s'.plannedSubstrate ++
            "|pq_kept=" ++ toString (decide (s.pqDid.isSome = false ∨ s'.pqDid = s.pqDid)) ++
            "|human_bound=" ++ toString s'.humanEnclaveBound ++
            "|signing=" ++ toString (canPerformHighRiskPqPohSigning s') ++
            "|egress=" ++ toString s'.cloudEgressBytes ]

def setupRows : List String :=
  let did := 0x51A09C01
  let eid := 101
  let s0 := setupAtStage hwIphone13_6Gb did eid 0
  let s1 := setupAtStage hwIphone13_6Gb did eid 1
  let s2 := setupAtStage hwIphone13_6Gb did eid 2
  let s3 := setupAtStage hwIphone13_6Gb did eid 3
  let s4 := setupAtStage hwIphone13_6Gb did eid 4
  let s5 := setupAtStage hwIphone13_6Gb did eid 5
  let s6 := setupAtStage hwIphone13_6Gb did eid 6
  let s4Ultra := setupAtStage hwGalaxyS25S26Ultra12Gb did eid 4
  let s5Pixel := setupAtStage hwPixel10ProAndroid16Avf did eid 5
  let s6Ultra := setupAtStage hwGalaxyS25S26Ultra12Gb did eid 6
  [ setupRow "step0_to_step1_probe_hardware" s0 (.probeHardware hwIphone13_6Gb)
  , setupRow "step1_to_step2_plan_models_kv" s1 .planModelsAndKv
  , setupRow "step2_to_step3_lock_privacy_bubble" s2 .lockPrivacyBubble
  , setupRow "step3_to_step4_secure_pq_wallet" s3 (.securePqWallet did)
  , setupRow "step4_bind_bot_without_biometric_blocked" s4 (.bindHumanEnclave eid false true true)
  , setupRow "step4_to_step5_bind_human_enclave" s4 (.bindHumanEnclave eid true true true)
  , setupRow "step5_to_step6_finalize_ready" s5 .finalizeSovereignReady
  , setupRow "skip_step_step0_to_step4_rejected" s0 (.securePqWallet did)
  , setupRow "runtime_shift_thermal3_step4_preserves_pq" s4Ultra (.runtimeHardwareShift hwThermalSerious3)
  , setupRow "runtime_shift_thermal3_step6_preserves_identity" s6Ultra (.runtimeHardwareShift hwThermalSerious3)
  , setupRow "runtime_shift_unplug_low_battery_step5" s5Pixel (.runtimeHardwareShift hwLowBatteryUnplugged)
  , setupRow "runtime_shift_pair_lan_node_step6_upgrades_substrate" s6 (.runtimeHardwareShift hwIphone13PairedLan) ]

def exportTable : String :=
  "[" ++
    ",".intercalate (hwiRows ++ pohRows ++ setupRows) ++
  "]"

end HardwareSetupAndHumanPqAttestation

#eval HardwareSetupAndHumanPqAttestation.exportTable
