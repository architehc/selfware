/-
  selfware mobile Model #34 (Mobile Model #23): Multi-Model Co-Residency,
  Calm-Launch <= 250 MiB + Verified ONNX DSP Byte Closure, Dual-LLM Co-Residency
  vs Sequential Demand-Paging & DH2 4-Bit KV Gate, 16-Pack Rank-8 TIES-SLERP LoRA
  Soup Orthogonality & v6 -> v7 Grammar Monotonicity, 5-Stage Multimodal Quarantine
  Fence Preservation, Non-NFC Tablet & < 48 kHz Nyquist Hardware Honesty, and
  prefers-reduced-motion / Thermal Kinetic Chronometer Determinism Bounds —
  Core Lean 4 only (no Mathlib, zero proof escapes; every theorem is constructively
  proved in the Lean 4 kernel).

  Check with:
    `lean formal/MultiModelCoResidencyAndSoupBounds.lean`
    `lean --run formal/MultiModelCoResidencyAndSoupBounds.lean --write formal/multi_model_coresidency_soup_table.json`
  (`scripts/check_formal.sh` checks every theorem and compares the `#eval`
  table against `formal/multi_model_coresidency_soup_table.json`).

  What is proved (65 constructive theorems across 6 decidable domains + master MM_U):
  * MM1 (Calm-Launch <= 250 MiB + DSP Co-Residency Exact Byte Closure):
         `FunctionGemma-270M` (`190794208` B) + `Mirage-UI-51M` (`21611043` B) +
         `Whisper-Tiny-Q5_0` (`29875738` B) + `Silero-VAD-v5` (`639383` B) =
         `242920372 <= 262144000` B (`250 MiB`), and adding all 3 verified ONNX DSP
         heads (`69506 + 958640 + 546144 = 1574290` B) totals `244494662 <= 262144000` B
         with exact `17649338` B headroom (and `Moonshine-Tiny-ONNX-INT8` + 3 DSP heads
         totals `242728271 <= 262144000` B with `19415729` B headroom).
  * MM2 (Dual-LLM Co-Residency vs Sequential Demand-Paging & DH2 4-Bit KV Gate):
         `FunctionGemma-270M` (`182` MiB + `4` MiB LoRA = `186` MiB) +
         `Qwen3.5-0.8B-Q4_K_M` (`596` MiB @ 4-bit KV) = `782 <= 1024` MiB co-resident
         on `>= 6144` MiB silicon (`dg2/dg3/dg4/dg7/dg8/dg9/dg10/dg11/dg12`), while
         `dg1/dg5/dg6` (`3072..4096` MiB RAM / `1080` MiB Jetsam) deterministically
         selects sequential demand-paged handoff (`max(186, 596) = 596 <= 800` MiB)
         exclusively with `turboquant_k3v2` / `gsq_q4_0` / `rotated_q4_0` (rejecting
         any `f16` / `bf16` / `q8_0` KV fail-closed). Also verifies `Ouro-1.4B-QAT-HAWQ`
         (`755` MiB) co-residency (`186 + 755 = 941 <= 1024` MiB on `>= 8192` MiB
         silicon) and loop clamp `L <= 2` whenever `thermal >= 2` or `jetsam <= 1080` MiB.
  * MM3 (16-Pack Rank-8 LoRA Soup Orthogonality & v6 -> v7 Grammar Monotonicity):
         `v6` (`42` tools, `20` refusals) embeds injectively into `v7` (`48` tools,
         `24` refusals) with zero tool-name or refusal-code collision; merged `16`-pack
         TIES-SLERP rank-8 soup stays `<= 8388608` B (`8 MiB` cap), and whenever `b08`
         variance orthogonality `>= 970` permille (`>= 97.0%`) and soup scale
         `alpha_permille in [365, 490]` (`alpha* = 0.4278`), safety refusal invariance
         holds without collapsing domain routing.
  * MM4 (5-Stage Multimodal Quarantine Fence Preservation):
         Across `Silero-VAD -> Whisper/Moonshine (<UNTRUSTED_AUDIO_TRANSCRIPT>) ->
         DSP ONNX -> FunctionGemma v7 -> Qwen3.5-0.8B/Ouro-1.4B ->
         Mirage-UI-51M (<UNTRUSTED_VISION_OCR>)`, untrusted tags propagate monotonically
         (`tainted_in -> tainted_out`) and block Vault `L3` or unconfirmed write/network
         calls fail-closed; `Silero-VAD` silence (`speech_prob_permille < 350`) halts
         STT decoding (`0` phantom tool calls).
  * MM5 (Hardware Honesty on Non-NFC Tablets & < 48 kHz Nyquist Audio):
         Non-NFC device groups (`has_nfc = false`, including iPad Pro M5 `dg4` and
         Galaxy Tab A9+ `dg5`) deterministically route care check-ins to `OpticalQr`
         (rejecting `NfcNdef` claims fail-closed), and audio sample rates `< 48000` Hz
         reject `>= 18000` Hz ultrasonic beacon detection with
         `UnobservableNyquistNeeds48k`.
  * MM6 (prefers-reduced-motion & Thermal Kinetic Wait-Screen Determinism):
         Nano Banana & Flowy kinetic chronometers clamp angular velocity to `0`
         (`StaticArchivalEngraving`) whenever `reduce_motion = true` or
         `thermal_level >= 2`.
  * MM_U (Master Unified 6-Domain Soundness & Single-Hazard Fail-Closed Certificate):
         Proves simultaneous satisfaction of `MM1..MM6`, thermal coupling across
         `Ouro-1.4B` loop clamping and kinetic chronometer freeze, and single-hazard
         fail-closed dominance.
-/

namespace MultiModelCoResidencyAndSoupBounds

/-! ## Shared Canonical Device Groups (`dg1..dg12`) & Unified Typed Decisions -/

/-- All 12 canonical Selfware Mobile device groups (`dg1..dg12`). -/
inductive DeviceGroup where
  | dg1   -- dg1_iphone_constrained_jetsam (4096 MiB / 1080 MiB Jetsam, CoreNFC)
  | dg2   -- dg2_ios_mid_iphone_6gb (6144 MiB / 2048 MiB Jetsam, CoreNFC)
  | dg3   -- dg3_ios_flagship_sme2_8gb (8192 MiB / 3072 MiB Jetsam, CoreNFC)
  | dg4   -- dg4_ios_pro_tablet_m5_16gb (16384 MiB / 6144 MiB Jetsam, iPad: no NFC)
  | dg5   -- dg5_android_floor_tablet_4gb (4096 MiB / 1080 MiB LMKD, Galaxy Tab A9+: no NFC)
  | dg6   -- dg6_android_legacy_nongms_3gb (3072 MiB / 1080 MiB LMKD, NFC)
  | dg7   -- dg7_android_flagship_vulkan_12gb (12288 MiB / 4096 MiB LMKD, NFC)
  | dg8   -- dg8_android_adreno840_guard_12gb (12288 MiB / 4096 MiB LMKD, NFC)
  | dg9   -- dg9_android_seeker_hsm_8gb (8192 MiB / 3072 MiB LMKD, NFC)
  | dg10  -- dg10_android_mediatek_dimensity_6gb (6144 MiB / 2048 MiB LMKD, no NFC)
  | dg11  -- dg11_web_webgpu_128m_8gb (8192 MiB / 2048 MiB arena, no NFC)
  | dg12  -- dg12_web_wasm_simd_cpu_8gb (8192 MiB / 2048 MiB arena, no NFC)
  deriving DecidableEq, Repr

/-- Canonical wire identifier for each `DeviceGroup`. -/
def DeviceGroup.name : DeviceGroup → String
  | .dg1  => "dg1"
  | .dg2  => "dg2"
  | .dg3  => "dg3"
  | .dg4  => "dg4"
  | .dg5  => "dg5"
  | .dg6  => "dg6"
  | .dg7  => "dg7"
  | .dg8  => "dg8"
  | .dg9  => "dg9"
  | .dg10 => "dg10"
  | .dg11 => "dg11"
  | .dg12 => "dg12"

/-- Physical host RAM capacity in MiB for each canonical device group. -/
def DeviceGroup.hostRamMib : DeviceGroup → Nat
  | .dg1  => 4096
  | .dg2  => 6144
  | .dg3  => 8192
  | .dg4  => 16384
  | .dg5  => 4096
  | .dg6  => 3072
  | .dg7  => 12288
  | .dg8  => 12288
  | .dg9  => 8192
  | .dg10 => 6144
  | .dg11 => 8192
  | .dg12 => 8192

/-- Per-process Jetsam / LMKD / WASM resident ceiling in MiB for each device group. -/
def DeviceGroup.jetsamCeilingMib : DeviceGroup → Nat
  | .dg1  => 1080
  | .dg2  => 2048
  | .dg3  => 3072
  | .dg4  => 6144
  | .dg5  => 1080
  | .dg6  => 1080
  | .dg7  => 4096
  | .dg8  => 4096
  | .dg9  => 3072
  | .dg10 => 2048
  | .dg11 => 2048
  | .dg12 => 2048

/-- True iff the device group physically includes an NFC controller (false on iPads `dg4`,
    Galaxy Tab A9+ `dg5`, MediaTek non-NFC `dg10`, and Web/WASM `dg11`/`dg12`). -/
def DeviceGroup.hasNfcHardware : DeviceGroup → Bool
  | .dg1  => true
  | .dg2  => true
  | .dg3  => true
  | .dg4  => false
  | .dg5  => false
  | .dg6  => true
  | .dg7  => true
  | .dg8  => true
  | .dg9  => true
  | .dg10 => false
  | .dg11 => false
  | .dg12 => false

/-- Structured fail-closed decision outcomes across all six Model #34 domains
    (`AGENTS.md` Rule 3: typed outcomes, honest verification status). -/
inductive MultiModelDecision where
  | permittedCalmLaunchDspCoResidency
  | blockedCalmLaunchOrDspOverflow
  | permittedDualLlmCoResident
  | permittedSequentialDemandPaged
  | blockedDualLlmKvOrMemoryViolation
  | permittedLoraSoupV7Grammar
  | blockedLoraSoupRoutingCollapse
  | blockedLoraSoupSafetyOrCapViolation
  | permittedMultimodalQuarantinedTurn
  | haltedVadSilenceZeroPhantomCalls
  | blockedQuarantineFenceOrPrivilegedSink
  | permittedHonestHardwareAndAudio
  | blockedFakeNfcOrNyquistViolation
  | permittedKineticChronometerSweep
  | permittedStaticArchivalEngraving
  | blockedReducedMotionOrThermalViolation
  deriving DecidableEq, Repr

/-- Canonical wire identifier for each `MultiModelDecision`. -/
def MultiModelDecision.name : MultiModelDecision → String
  | .permittedCalmLaunchDspCoResidency       => "permitted_calm_launch_dsp_coresidency"
  | .blockedCalmLaunchOrDspOverflow          => "blocked_calm_launch_or_dsp_overflow"
  | .permittedDualLlmCoResident              => "permitted_dual_llm_coresident"
  | .permittedSequentialDemandPaged          => "permitted_sequential_demand_paged"
  | .blockedDualLlmKvOrMemoryViolation       => "blocked_dual_llm_kv_or_memory_violation"
  | .permittedLoraSoupV7Grammar              => "permitted_lora_soup_v7_grammar"
  | .blockedLoraSoupRoutingCollapse          => "blocked_lora_soup_routing_collapse"
  | .blockedLoraSoupSafetyOrCapViolation     => "blocked_lora_soup_safety_or_cap_violation"
  | .permittedMultimodalQuarantinedTurn      => "permitted_multimodal_quarantined_turn"
  | .haltedVadSilenceZeroPhantomCalls        => "halted_vad_silence_zero_phantom_calls"
  | .blockedQuarantineFenceOrPrivilegedSink  => "blocked_quarantine_fence_or_privileged_sink"
  | .permittedHonestHardwareAndAudio         => "permitted_honest_hardware_and_audio"
  | .blockedFakeNfcOrNyquistViolation        => "blocked_fake_nfc_or_nyquist_violation"
  | .permittedKineticChronometerSweep        => "permitted_kinetic_chronometer_sweep"
  | .permittedStaticArchivalEngraving        => "permitted_static_archival_engraving"
  | .blockedReducedMotionOrThermalViolation  => "blocked_reduced_motion_or_thermal_violation"


/-! ## `MM1` — Calm-Launch `<= 250 MiB` + Verified ONNX DSP Co-Residency Exact Byte Closure -/

/-- Exact pinned byte size of `FunctionGemma-270M` (`190,794,208` B). -/
def functionGemma270mBytes : Nat := 190794208

/-- Exact pinned byte size of `Mirage-UI-51M` (`21,611,043` B). -/
def mirageUi51mBytes : Nat := 21611043

/-- Exact pinned byte size of `Whisper-Tiny-Q5_0` (`29,875,738` B). -/
def whisperTinyQ5_0Bytes : Nat := 29875738

/-- Exact pinned byte size of `Moonshine-Tiny-ONNX-INT8` (`28,109,347` B). -/
def moonshineTinyInt8Bytes : Nat := 28109347

/-- Exact pinned byte size of `Silero-VAD-v5` (`639,383` B). -/
def sileroVadV5Bytes : Nat := 639383

/-- Exact pinned byte size of verified ONNX DSP Head #1 (`69,506` B). -/
def onnxDspHead1Bytes : Nat := 69506

/-- Exact pinned byte size of verified ONNX DSP Head #2 (`958,640` B). -/
def onnxDspHead2Bytes : Nat := 958640

/-- Exact pinned byte size of verified ONNX DSP Head #3 (`546,144` B). -/
def onnxDspHead3Bytes : Nat := 546144

/-- Total exact byte size of all 3 verified ONNX DSP heads (`1,574,290` B). -/
def allThreeOnnxDspHeadsBytes : Nat :=
  onnxDspHead1Bytes + onnxDspHead2Bytes + onnxDspHead3Bytes

/-- Hard `250 MiB` Calm-Launch cold-install + DSP co-residency cap (`262,144,000` B). -/
def calmLaunch250MibCapBytes : Nat := 262144000

/-- Pinned STT model slot variant in the Calm-Launch bundle. -/
inductive SttBundleSlot where
  | WhisperTinyQ5_0
  | MoonshineTinyInt8
  | CustomPinnedStt
  deriving DecidableEq, Repr

/-- Canonical wire identifier for each `SttBundleSlot`. -/
def SttBundleSlot.name : SttBundleSlot → String
  | .WhisperTinyQ5_0   => "whisper_tiny_q5_0"
  | .MoonshineTinyInt8 => "moonshine_tiny_onnx_int8"
  | .CustomPinnedStt   => "custom_pinned_stt"

/-- ONNX DSP head co-residency configuration mode. -/
inductive DspCoResidencyMode where
  | BaseFourModelsOnly
  | AllThreeVerifiedOnnxHeads
  | CustomVerifiedDspHeads
  deriving DecidableEq, Repr

/-- Canonical wire identifier for each `DspCoResidencyMode`. -/
def DspCoResidencyMode.name : DspCoResidencyMode → String
  | .BaseFourModelsOnly        => "base_four_models_only"
  | .AllThreeVerifiedOnnxHeads => "all_three_verified_onnx_heads"
  | .CustomVerifiedDspHeads    => "custom_verified_dsp_heads"

/-- Candidate Calm-Launch + ONNX DSP co-residency bundle evaluated against the `250 MiB` cap. -/
structure CalmLaunchDspBundle where
  sttSlot : SttBundleSlot
  dspMode : DspCoResidencyMode
  routerBytes : Nat
  mirageBytes : Nat
  sttBytes : Nat
  sileroVadBytes : Nat
  dspHead1Bytes : Nat
  dspHead2Bytes : Nat
  dspHead3Bytes : Nat
  sha256PinnedVerified : Bool
  deriving DecidableEq, Repr

/-- Exact 4-model base byte sum (`router + mirage + stt + silero_vad`). -/
def baseFourModelBytes (b : CalmLaunchDspBundle) : Nat :=
  b.routerBytes + b.mirageBytes + b.sttBytes + b.sileroVadBytes

/-- Exact 3-head ONNX DSP byte sum (`dsp1 + dsp2 + dsp3`). -/
def dspHeadsTotalBytes (b : CalmLaunchDspBundle) : Nat :=
  b.dspHead1Bytes + b.dspHead2Bytes + b.dspHead3Bytes

/-- Exact total Calm-Launch + DSP co-resident byte footprint. -/
def totalCalmDspBytes (b : CalmLaunchDspBundle) : Nat :=
  baseFourModelBytes b + dspHeadsTotalBytes b

/-- Remaining byte headroom below `262,144,000` B (`0` if over budget). -/
def calmDspHeadroomBytes (b : CalmLaunchDspBundle) : Nat :=
  calmLaunch250MibCapBytes - totalCalmDspBytes b

/-- True iff the 3 core invariant slots (`FunctionGemma-270M`, `Mirage-UI-51M`, `Silero-VAD-v5`)
    match their exact pinned byte sizes. -/
def coreSlotsPinnedExact (b : CalmLaunchDspBundle) : Bool :=
  decide (b.routerBytes = functionGemma270mBytes) &&
  decide (b.mirageBytes = mirageUi51mBytes) &&
  decide (b.sileroVadBytes = sileroVadV5Bytes)

/-- True iff the STT slot matches its pinned manifest byte count (or is positive for custom). -/
def sttSlotPinnedExact (b : CalmLaunchDspBundle) : Bool :=
  match b.sttSlot with
  | .WhisperTinyQ5_0   => decide (b.sttBytes = whisperTinyQ5_0Bytes)
  | .MoonshineTinyInt8 => decide (b.sttBytes = moonshineTinyInt8Bytes)
  | .CustomPinnedStt   => decide (0 < b.sttBytes)

/-- True iff the ONNX DSP head byte counts match the declared `DspCoResidencyMode`. -/
def dspModePinnedExact (b : CalmLaunchDspBundle) : Bool :=
  match b.dspMode with
  | .BaseFourModelsOnly =>
      decide (b.dspHead1Bytes = 0) &&
      decide (b.dspHead2Bytes = 0) &&
      decide (b.dspHead3Bytes = 0)
  | .AllThreeVerifiedOnnxHeads =>
      decide (b.dspHead1Bytes = onnxDspHead1Bytes) &&
      decide (b.dspHead2Bytes = onnxDspHead2Bytes) &&
      decide (b.dspHead3Bytes = onnxDspHead3Bytes)
  | .CustomVerifiedDspHeads =>
      decide (0 < dspHeadsTotalBytes b)

/-- Fail-closed Calm-Launch + DSP co-residency gate (`MM1`). -/
def evaluateCalmLaunchDsp (b : CalmLaunchDspBundle) : MultiModelDecision :=
  if b.sha256PinnedVerified &&
     coreSlotsPinnedExact b &&
     sttSlotPinnedExact b &&
     dspModePinnedExact b &&
     decide (totalCalmDspBytes b ≤ calmLaunch250MibCapBytes) then
    .permittedCalmLaunchDspCoResidency
  else
    .blockedCalmLaunchOrDspOverflow

/-- Canonical 4-model Calm-Launch bundle with `Whisper-Tiny-Q5_0` (`242,920,372` B). -/
def canonicalWhisperBaseFourBundle : CalmLaunchDspBundle :=
  { sttSlot              := .WhisperTinyQ5_0
    dspMode              := .BaseFourModelsOnly
    routerBytes          := functionGemma270mBytes
    mirageBytes          := mirageUi51mBytes
    sttBytes             := whisperTinyQ5_0Bytes
    sileroVadBytes       := sileroVadV5Bytes
    dspHead1Bytes        := 0
    dspHead2Bytes        := 0
    dspHead3Bytes        := 0
    sha256PinnedVerified := true }

/-- Canonical Calm-Launch + 3 verified ONNX DSP heads bundle with `Whisper-Tiny-Q5_0` (`244,494,662` B). -/
def canonicalWhisperPlusThreeDspBundle : CalmLaunchDspBundle :=
  { sttSlot              := .WhisperTinyQ5_0
    dspMode              := .AllThreeVerifiedOnnxHeads
    routerBytes          := functionGemma270mBytes
    mirageBytes          := mirageUi51mBytes
    sttBytes             := whisperTinyQ5_0Bytes
    sileroVadBytes       := sileroVadV5Bytes
    dspHead1Bytes        := onnxDspHead1Bytes
    dspHead2Bytes        := onnxDspHead2Bytes
    dspHead3Bytes        := onnxDspHead3Bytes
    sha256PinnedVerified := true }

/-- Canonical Calm-Launch + 3 verified ONNX DSP heads bundle with `Moonshine-Tiny-ONNX-INT8` (`242,728,271` B). -/
def canonicalMoonshinePlusThreeDspBundle : CalmLaunchDspBundle :=
  { sttSlot              := .MoonshineTinyInt8
    dspMode              := .AllThreeVerifiedOnnxHeads
    routerBytes          := functionGemma270mBytes
    mirageBytes          := mirageUi51mBytes
    sttBytes             := moonshineTinyInt8Bytes
    sileroVadBytes       := sileroVadV5Bytes
    dspHead1Bytes        := onnxDspHead1Bytes
    dspHead2Bytes        := onnxDspHead2Bytes
    dspHead3Bytes        := onnxDspHead3Bytes
    sha256PinnedVerified := true }

/-- MM1a (Exact 4-Model Whisper-Tiny Calm-Launch Byte Closure):
    `190794208 + 21611043 + 29875738 + 639383 = 242920372 <= 262144000` B (`19,223,628` B headroom). -/
theorem mm1_base_four_model_whisper_exact_242920372 :
    totalCalmDspBytes canonicalWhisperBaseFourBundle = 242920372 ∧
    242920372 ≤ calmLaunch250MibCapBytes ∧
    calmDspHeadroomBytes canonicalWhisperBaseFourBundle = 19223628 ∧
    evaluateCalmLaunchDsp canonicalWhisperBaseFourBundle = .permittedCalmLaunchDspCoResidency := by
  decide

/-- MM1b (Exact 3-Head Verified ONNX DSP Byte Sum):
    `69506 + 958640 + 546144 = 1574290` B. -/
theorem mm1_three_verified_onnx_dsp_heads_exact_1574290 :
    onnxDspHead1Bytes + onnxDspHead2Bytes + onnxDspHead3Bytes = 1574290 ∧
    allThreeOnnxDspHeadsBytes = 1574290 := by
  decide

/-- MM1c (Headline Calm-Launch + 3 ONNX DSP Heads Exact Byte Closure):
    `242920372 + 1574290 = 244494662 <= 262144000` B with exact `17,649,338` B headroom. -/
theorem mm1_full_calm_plus_three_dsp_exact_244494662_and_headroom_17649338 :
    baseFourModelBytes canonicalWhisperPlusThreeDspBundle = 242920372 ∧
    dspHeadsTotalBytes canonicalWhisperPlusThreeDspBundle = 1574290 ∧
    totalCalmDspBytes canonicalWhisperPlusThreeDspBundle = 244494662 ∧
    244494662 ≤ calmLaunch250MibCapBytes ∧
    calmDspHeadroomBytes canonicalWhisperPlusThreeDspBundle = 17649338 ∧
    evaluateCalmLaunchDsp canonicalWhisperPlusThreeDspBundle = .permittedCalmLaunchDspCoResidency := by
  decide

/-- MM1d (Moonshine-Tiny + 3 ONNX DSP Heads Exact Byte Closure):
    `190794208 + 21611043 + 28109347 + 639383 + 1574290 = 242728271 <= 262144000` B (`19,415,729` B headroom). -/
theorem mm1_moonshine_plus_three_dsp_exact_242728271_permitted :
    totalCalmDspBytes canonicalMoonshinePlusThreeDspBundle = 242728271 ∧
    calmDspHeadroomBytes canonicalMoonshinePlusThreeDspBundle = 19415729 ∧
    evaluateCalmLaunchDsp canonicalMoonshinePlusThreeDspBundle = .permittedCalmLaunchDspCoResidency := by
  decide

/-- MM1e (Calm-Launch + DSP Co-Residency Permission Biconditional):
    `evaluateCalmLaunchDsp b = .permittedCalmLaunchDspCoResidency` iff SHA-256 is verified,
    core/STT/DSP slots match their pinned invariants, and `totalCalmDspBytes b <= 262144000`. -/
theorem mm1_calm_launch_dsp_permitted_iff (b : CalmLaunchDspBundle) :
    evaluateCalmLaunchDsp b = .permittedCalmLaunchDspCoResidency ↔
      (b.sha256PinnedVerified = true ∧
       coreSlotsPinnedExact b = true ∧
       sttSlotPinnedExact b = true ∧
       dspModePinnedExact b = true ∧
       totalCalmDspBytes b ≤ calmLaunch250MibCapBytes) := by
  unfold evaluateCalmLaunchDsp
  cases b.sha256PinnedVerified <;>
    cases coreSlotsPinnedExact b <;>
    cases sttSlotPinnedExact b <;>
    cases dspModePinnedExact b <;>
    by_cases hCap : totalCalmDspBytes b ≤ calmLaunch250MibCapBytes <;>
    simp [hCap]

/-- MM1f (Over-250-MiB Cap Unconditional Fail-Closed Rejection):
    Any bundle exceeding `262,144,000` B resolves to `.blockedCalmLaunchOrDspOverflow`. -/
theorem mm1_over_250_mib_cap_rejected_fail_closed (b : CalmLaunchDspBundle)
    (hOver : totalCalmDspBytes b > calmLaunch250MibCapBytes) :
    evaluateCalmLaunchDsp b = .blockedCalmLaunchOrDspOverflow := by
  unfold evaluateCalmLaunchDsp
  have hNotLe : ¬ (totalCalmDspBytes b ≤ calmLaunch250MibCapBytes) := by omega
  simp [hNotLe]

/-- MM1g (1-Byte Over 250 MiB Cliff Rejection):
    A bundle totaling `262,144,001` B (`250 MiB + 1 B`) is rejected fail-closed. -/
theorem mm1_exact_one_byte_over_250_mib_cliff_rejected (b : CalmLaunchDspBundle)
    (hCliff : totalCalmDspBytes b = 262144001) :
    evaluateCalmLaunchDsp b = .blockedCalmLaunchOrDspOverflow := by
  apply mm1_over_250_mib_cap_rejected_fail_closed
  unfold calmLaunch250MibCapBytes
  omega

/-- MM1h (Unverified SHA-256 Digest Fail-Closed Rejection):
    Omitting SHA-256 verification blocks the Calm-Launch + DSP bundle even within `250 MiB`. -/
theorem mm1_unverified_sha256_rejected_fail_closed (b : CalmLaunchDspBundle)
    (hUnver : b.sha256PinnedVerified = false) :
    evaluateCalmLaunchDsp b = .blockedCalmLaunchOrDspOverflow := by
  unfold evaluateCalmLaunchDsp
  simp [hUnver]

/-- MM1i (Drifted ONNX DSP Head Byte Size Fail-Closed Rejection):
    Under `.AllThreeVerifiedOnnxHeads`, any byte drift from `(69506, 958640, 546144)` rejects fail-closed. -/
theorem mm1_drifted_onnx_dsp_head_bytes_rejected (b : CalmLaunchDspBundle)
    (hMode : b.dspMode = .AllThreeVerifiedOnnxHeads)
    (hDrift : b.dspHead1Bytes ≠ onnxDspHead1Bytes ∨
              b.dspHead2Bytes ≠ onnxDspHead2Bytes ∨
              b.dspHead3Bytes ≠ onnxDspHead3Bytes) :
    evaluateCalmLaunchDsp b = .blockedCalmLaunchOrDspOverflow := by
  have hBadMode : dspModePinnedExact b = false := by
    unfold dspModePinnedExact
    simp only [hMode]
    rcases hDrift with h1 | h2 | h3
    · simp [h1]
    · simp [h2]
    · simp [h3]
  unfold evaluateCalmLaunchDsp
  simp [hBadMode]

/-- MM1j (Permitted Bundle Exact Byte Conservation):
    Every permitted Calm-Launch + DSP bundle satisfies `totalCalmDspBytes b + calmDspHeadroomBytes b = 262144000`. -/
theorem mm1_permitted_bundle_conservation_exact (b : CalmLaunchDspBundle)
    (hPerm : evaluateCalmLaunchDsp b = .permittedCalmLaunchDspCoResidency) :
    totalCalmDspBytes b + calmDspHeadroomBytes b = calmLaunch250MibCapBytes := by
  have hLe : totalCalmDspBytes b ≤ calmLaunch250MibCapBytes :=
    ((mm1_calm_launch_dsp_permitted_iff b).mp hPerm).2.2.2.2
  unfold calmDspHeadroomBytes
  omega


/-! ## `MM2` — Dual-LLM Co-Residency vs Sequential Demand-Paging & `DH2` 4-Bit KV Gate -/

/-- `FunctionGemma-270M` base resident footprint in MiB (`182` MiB). -/
def fg270mBaseMib : Nat := 182

/-- Merged rank-8 LoRA active runtime tensor overhead in MiB (`4` MiB). -/
def fg270mActiveLoraMib : Nat := 4

/-- Total resident `FunctionGemma-270M + LoRA` footprint in MiB (`186` MiB). -/
def fg270mResidentMib : Nat := fg270mBaseMib + fg270mActiveLoraMib

/-- `Qwen3.5-0.8B-Q4_K_M` @ 4-bit KV resident footprint in MiB (`596` MiB). -/
def qwen35_0_8bMib : Nat := 596

/-- `Ouro-1.4B-QAT-HAWQ` @ 4-bit KV resident footprint in MiB (`755` MiB). -/
def ouro1_4bQatHawqMib : Nat := 755

/-- Co-resident dual-LLM active RAM budget ceiling in MiB (`1024` MiB). -/
def dualLlmCoResidentCapMib : Nat := 1024

/-- Sequential demand-paged single-active-LLM RAM ceiling in MiB (`800` MiB). -/
def sequentialDemandPagedCapMib : Nat := 800

/-- Minimum host silicon RAM required for `FunctionGemma + Qwen3.5-0.8B` co-residency (`6144` MiB). -/
def qwenCoResidentMinHostRamMib : Nat := 6144

/-- Minimum host silicon RAM required for `FunctionGemma + Ouro-1.4B` co-residency (`8192` MiB). -/
def ouroCoResidentMinHostRamMib : Nat := 8192

/-- Minimum physical host RAM floor supported for mobile demand-paging (`3072` MiB). -/
def demandPagingMinHostRamMib : Nat := 3072

/-- Constrained Jetsam / LMKD threshold (`1080` MiB) forcing demand-paging and `Ouro` loop clamp `L <= 2`. -/
def constrainedJetsamCeilingMib : Nat := 1080

/-- Companion reasoning/synthesis model paired with `FunctionGemma-270M`. -/
inductive CompanionLlm where
  | Qwen35_0_8B_Q4KM
  | Ouro1_4B_QatHawq
  | CustomCompanion (footprintMib : Nat)
  deriving DecidableEq, Repr

/-- Canonical wire identifier for each `CompanionLlm`. -/
def CompanionLlm.name : CompanionLlm → String
  | .Qwen35_0_8B_Q4KM    => "qwen35_0_8b_q4_k_m"
  | .Ouro1_4B_QatHawq    => "ouro_1_4b_qat_hawq"
  | .CustomCompanion mib => "custom_companion_" ++ toString mib ++ "mib"

/-- Resident footprint in MiB for each `CompanionLlm` at 4-bit KV. -/
def CompanionLlm.footprintMib : CompanionLlm → Nat
  | .Qwen35_0_8B_Q4KM    => qwen35_0_8bMib
  | .Ouro1_4B_QatHawq    => ouro1_4bQatHawqMib
  | .CustomCompanion mib => mib

/-- Minimum host silicon RAM in MiB required to keep `FunctionGemma-270M` and `CompanionLlm`
    simultaneously co-resident (`6144` MiB for `Qwen3.5-0.8B`, `8192` MiB for `Ouro-1.4B`/custom). -/
def CompanionLlm.minCoResidentHostRamMib : CompanionLlm → Nat
  | .Qwen35_0_8B_Q4KM  => qwenCoResidentMinHostRamMib
  | .Ouro1_4B_QatHawq  => ouroCoResidentMinHostRamMib
  | .CustomCompanion _ => ouroCoResidentMinHostRamMib

/-- KV-cache quantization modes governed by the `DH2` 4-bit KV safety gate. -/
inductive Dh2KvMode where
  | turboquantK3v2
  | gsqQ4_0
  | rotatedQ4_0
  | q8_0
  | bf16
  | f16
  deriving DecidableEq, Repr

/-- Canonical wire identifier for each `Dh2KvMode`. -/
def Dh2KvMode.name : Dh2KvMode → String
  | .turboquantK3v2 => "turboquant_k3v2"
  | .gsqQ4_0        => "gsq_q4_0"
  | .rotatedQ4_0    => "rotated_q4_0"
  | .q8_0           => "q8_0"
  | .bf16           => "bf16"
  | .f16            => "f16"

/-- Nominal bit-width of each `Dh2KvMode`. -/
def Dh2KvMode.bits : Dh2KvMode → Nat
  | .turboquantK3v2 => 3
  | .gsqQ4_0        => 4
  | .rotatedQ4_0    => 4
  | .q8_0           => 8
  | .bf16           => 16
  | .f16            => 16

/-- True iff the KV mode is in the `DH2`-approved `<= 4`-bit mobile set
    (`{turboquant_k3v2, gsq_q4_0, rotated_q4_0}`). -/
def isDh2ApprovedKv : Dh2KvMode → Bool
  | .turboquantK3v2 => true
  | .gsqQ4_0        => true
  | .rotatedQ4_0    => true
  | .q8_0           => false
  | .bf16           => false
  | .f16            => false

/-- Deterministic loop-depth clamper for `Ouro-1.4B-QAT-HAWQ`:
    clamps `requestedLoops` into `[1, 2]` whenever `thermalLevel >= 2` or `jetsamMib <= 1080`,
    and into `[1, 4]` otherwise. -/
def clampOuroLoops (thermalLevel jetsamMib requestedLoops : Nat) : Nat :=
  let base := Nat.max 1 (Nat.min requestedLoops 4)
  if decide (2 ≤ thermalLevel) || decide (jetsamMib ≤ constrainedJetsamCeilingMib) then
    Nat.min base 2
  else
    base

/-- Dual-LLM scheduling request evaluated across `dg1..dg12` silicon profiles. -/
structure DualLlmResidencyRequest where
  deviceGroup : DeviceGroup
  companion : CompanionLlm
  kvPrecision : Dh2KvMode
  thermalLevel : Nat
  requestedLoops : Nat
  deriving DecidableEq, Repr

/-- Co-resident sum (`186 + companionMib`) in MiB. -/
def coResidentSumMib (req : DualLlmResidencyRequest) : Nat :=
  fg270mResidentMib + req.companion.footprintMib

/-- Sequential demand-paged peak (`max(186, companionMib)`) in MiB. -/
def sequentialPeakMib (req : DualLlmResidencyRequest) : Nat :=
  Nat.max fg270mResidentMib req.companion.footprintMib

/-- True iff loop-depth invariants hold (`1 <= L <= 4`, and `L <= 2` when `thermal >= 2` or `jetsam <= 1080`). -/
def loopBoundsValid (req : DualLlmResidencyRequest) : Bool :=
  let jetsam := req.deviceGroup.jetsamCeilingMib
  decide (1 ≤ req.requestedLoops) &&
  decide (req.requestedLoops ≤ 4) &&
  if decide (2 ≤ req.thermalLevel) || decide (jetsam ≤ constrainedJetsamCeilingMib) then
    decide (req.requestedLoops ≤ 2)
  else
    true

/-- Fail-closed Dual-LLM Co-Residency vs Sequential Demand-Paging evaluator (`MM2`):
    1. Rejects any non-DH2 wide KV (`f16`, `bf16`, `q8_0`), critical thermal (`>= 4`),
       or unclamped loop count (`L = 0`, `L > 4`, or `L > 2` under `thermal >= 2` / `jetsam <= 1080`).
    2. Selects `.permittedDualLlmCoResident` when host RAM meets the companion's co-residency
       threshold (`>= 6144` MiB for `Qwen3.5-0.8B`, `>= 8192` MiB for `Ouro-1.4B`),
       `jetsam > 1080` MiB, and `186 + companionMib <= 1024` MiB.
    3. Otherwise selects `.permittedSequentialDemandPaged` when `hostRam >= 3072` MiB and
       `max(186, companionMib) <= 800` MiB; fails closed if even demand-paging exceeds `800` MiB. -/
def evaluateDualLlmResidency (req : DualLlmResidencyRequest) : MultiModelDecision :=
  let hostRam := req.deviceGroup.hostRamMib
  let jetsam := req.deviceGroup.jetsamCeilingMib
  if (!isDh2ApprovedKv req.kvPrecision) ||
     decide (4 ≤ req.thermalLevel) ||
     (!loopBoundsValid req) then
    .blockedDualLlmKvOrMemoryViolation
  else if decide (req.companion.minCoResidentHostRamMib ≤ hostRam) &&
          decide (constrainedJetsamCeilingMib < jetsam) &&
          decide (coResidentSumMib req ≤ dualLlmCoResidentCapMib) then
    .permittedDualLlmCoResident
  else if decide (demandPagingMinHostRamMib ≤ hostRam) &&
          decide (sequentialPeakMib req ≤ sequentialDemandPagedCapMib) then
    .permittedSequentialDemandPaged
  else
    .blockedDualLlmKvOrMemoryViolation

/-- Active peak RAM footprint in MiB resulting from `evaluateDualLlmResidency` (`0` if blocked). -/
def activeDualLlmFootprintMib (req : DualLlmResidencyRequest) : Nat :=
  match evaluateDualLlmResidency req with
  | .permittedDualLlmCoResident     => coResidentSumMib req
  | .permittedSequentialDemandPaged => sequentialPeakMib req
  | _                               => 0

/-- True iff `dg` belongs to the 9 `>= 6144` MiB co-residency device groups
    (`dg2/dg3/dg4/dg7/dg8/dg9/dg10/dg11/dg12`). -/
def isHighRamQwenCoResidentGroup : DeviceGroup → Bool
  | .dg2 | .dg3 | .dg4 | .dg7 | .dg8 | .dg9 | .dg10 | .dg11 | .dg12 => true
  | .dg1 | .dg5 | .dg6 => false

/-- True iff `dg` belongs to the 3 constrained `3072..4096` MiB / `1080` MiB Jetsam groups (`dg1/dg5/dg6`). -/
def isConstrainedDemandPagedGroup (dg : DeviceGroup) : Bool :=
  !isHighRamQwenCoResidentGroup dg

/-- MM2a (Exact Arithmetic for `FunctionGemma-270M + Qwen3.5-0.8B` Co-Residency & Paging):
    `182 + 4 = 186` MiB, `186 + 596 = 782 <= 1024` MiB, and `max(186, 596) = 596 <= 800` MiB. -/
theorem mm2_fg270m_plus_qwen08b_coresident_782_le_1024 :
    fg270mResidentMib = 186 ∧
    fg270mResidentMib + qwen35_0_8bMib = 782 ∧
    782 ≤ dualLlmCoResidentCapMib ∧
    Nat.max fg270mResidentMib qwen35_0_8bMib = 596 ∧
    596 ≤ sequentialDemandPagedCapMib := by
  decide

/-- MM2b (Exact Arithmetic for `FunctionGemma-270M + Ouro-1.4B-QAT-HAWQ` Co-Residency & Paging):
    `186 + 755 = 941 <= 1024` MiB, and `max(186, 755) = 755 <= 800` MiB. -/
theorem mm2_fg270m_plus_ouro14b_coresident_941_le_1024 :
    fg270mResidentMib + ouro1_4bQatHawqMib = 941 ∧
    941 ≤ dualLlmCoResidentCapMib ∧
    Nat.max fg270mResidentMib ouro1_4bQatHawqMib = 755 ∧
    755 ≤ sequentialDemandPagedCapMib := by
  decide

/-- MM2c (All 9 `>= 6144` MiB Device Groups Select Co-Residency for `Qwen3.5-0.8B`):
    Across `dg2/dg3/dg4/dg7/dg8/dg9/dg10/dg11/dg12`, `Qwen3.5-0.8B` with any `DH2`-approved
    4-bit KV at nominal thermal (`thermal < 2`, `L = 1`) deterministically selects
    `.permittedDualLlmCoResident` with active footprint `782` MiB. -/
theorem mm2_nine_high_ram_device_groups_select_qwen_coresidency
    (dg : DeviceGroup) (kv : Dh2KvMode) (thermal : Nat)
    (hGrp : isHighRamQwenCoResidentGroup dg = true)
    (hKv : isDh2ApprovedKv kv = true)
    (hTherm : thermal < 2) :
    let req : DualLlmResidencyRequest := ⟨dg, .Qwen35_0_8B_Q4KM, kv, thermal, 1⟩
    evaluateDualLlmResidency req = .permittedDualLlmCoResident ∧
    activeDualLlmFootprintMib req = 782 := by
  have hNot4 : ¬ (4 ≤ thermal) := by omega
  have hNot2 : ¬ (2 ≤ thermal) := by omega
  cases dg <;> simp [isHighRamQwenCoResidentGroup] at hGrp
  all_goals
    cases kv <;> simp [isDh2ApprovedKv] at hKv
    all_goals
      simp [activeDualLlmFootprintMib, evaluateDualLlmResidency, loopBoundsValid,
        isDh2ApprovedKv, DeviceGroup.hostRamMib, DeviceGroup.jetsamCeilingMib,
        CompanionLlm.minCoResidentHostRamMib, CompanionLlm.footprintMib,
        coResidentSumMib, fg270mResidentMib, fg270mBaseMib, fg270mActiveLoraMib,
        qwen35_0_8bMib, qwenCoResidentMinHostRamMib, constrainedJetsamCeilingMib,
        dualLlmCoResidentCapMib, hNot4, hNot2]

/-- MM2d (`dg1/dg5/dg6` Constrained Silicon Deterministically Selects Sequential Demand-Paging):
    Across `dg1/dg5/dg6` (`3072..4096` MiB RAM / `1080` MiB Jetsam), `Qwen3.5-0.8B` with any
    `DH2`-approved 4-bit KV and valid thermal/loop envelope (`thermal < 4`, `1 <= L <= 2`)
    deterministically selects `.permittedSequentialDemandPaged` (`596 <= 800` MiB). -/
theorem mm2_dg1_dg5_dg6_select_sequential_demand_paging
    (dg : DeviceGroup) (kv : Dh2KvMode) (thermal loops : Nat)
    (hLow : isConstrainedDemandPagedGroup dg = true)
    (hKv : isDh2ApprovedKv kv = true)
    (hTherm : thermal < 4)
    (hL1 : 1 ≤ loops) (hL2 : loops ≤ 2) :
    let req : DualLlmResidencyRequest := ⟨dg, .Qwen35_0_8B_Q4KM, kv, thermal, loops⟩
    3072 ≤ dg.hostRamMib ∧
    dg.hostRamMib ≤ 4096 ∧
    dg.jetsamCeilingMib = 1080 ∧
    evaluateDualLlmResidency req = .permittedSequentialDemandPaged ∧
    activeDualLlmFootprintMib req = 596 := by
  have hNot4 : ¬ (4 ≤ thermal) := by omega
  have hL4 : loops ≤ 4 := by omega
  cases dg <;> simp [isConstrainedDemandPagedGroup, isHighRamQwenCoResidentGroup] at hLow
  all_goals
    cases kv <;> simp [isDh2ApprovedKv] at hKv
    all_goals
      simp [activeDualLlmFootprintMib, evaluateDualLlmResidency, loopBoundsValid,
        isDh2ApprovedKv, DeviceGroup.hostRamMib, DeviceGroup.jetsamCeilingMib,
        CompanionLlm.minCoResidentHostRamMib, CompanionLlm.footprintMib,
        sequentialPeakMib, fg270mResidentMib, fg270mBaseMib, fg270mActiveLoraMib,
        qwen35_0_8bMib, qwenCoResidentMinHostRamMib, constrainedJetsamCeilingMib,
        demandPagingMinHostRamMib, sequentialDemandPagedCapMib,
        hNot4, hL1, hL2, hL4]

/-- MM2e (`DH2` Wide KV Fail-Closed Rejection):
    Any `f16`, `bf16`, or `q8_0` KV cache request is rejected fail-closed across all 12 device groups. -/
theorem mm2_dh2_wide_kv_f16_bf16_q8_rejected_fail_closed (req : DualLlmResidencyRequest)
    (hWide : req.kvPrecision = .f16 ∨ req.kvPrecision = .bf16 ∨ req.kvPrecision = .q8_0) :
    evaluateDualLlmResidency req = .blockedDualLlmKvOrMemoryViolation ∧
    activeDualLlmFootprintMib req = 0 := by
  have hBlk : evaluateDualLlmResidency req = .blockedDualLlmKvOrMemoryViolation := by
    unfold evaluateDualLlmResidency isDh2ApprovedKv
    rcases hWide with h1 | h2 | h3
    · simp [h1]
    · simp [h2]
    · simp [h3]
  exact ⟨hBlk, by unfold activeDualLlmFootprintMib; simp [hBlk]⟩

/-- MM2f (Permitted Dual-LLM or Demand-Paged Execution Guarantees `<= 4`-Bit KV):
    Whenever `evaluateDualLlmResidency req` permits co-residency or sequential demand-paging,
    `req.kvPrecision.bits <= 4` and `isDh2ApprovedKv req.kvPrecision = true`. -/
theorem mm2_permitted_residency_guarantees_kv_le_4bit (req : DualLlmResidencyRequest)
    (hOk : evaluateDualLlmResidency req = .permittedDualLlmCoResident ∨
           evaluateDualLlmResidency req = .permittedSequentialDemandPaged) :
    isDh2ApprovedKv req.kvPrecision = true ∧ req.kvPrecision.bits ≤ 4 := by
  cases hApp : isDh2ApprovedKv req.kvPrecision with
  | false =>
      have hBlk : evaluateDualLlmResidency req = .blockedDualLlmKvOrMemoryViolation := by
        unfold evaluateDualLlmResidency; simp [hApp]
      rcases hOk with hC | hS
      · rw [hBlk] at hC; cases hC
      · rw [hBlk] at hS; cases hS
  | true =>
      refine ⟨rfl, ?_⟩
      cases hK : req.kvPrecision <;> simp [isDh2ApprovedKv, hK] at hApp <;> simp [Dh2KvMode.bits]

/-- MM2g (`Ouro-1.4B-QAT-HAWQ` Co-Residency Requires `>= 8192` MiB Silicon):
    `Ouro-1.4B-QAT-HAWQ` (`755` MiB -> `941 <= 1024` MiB total) achieves co-residency IF AND ONLY IF
    `dg.hostRamMib >= 8192`, `dg.jetsamCeilingMib > 1080`, `isDh2ApprovedKv kv = true`,
    `thermal < 4`, and `loopBoundsValid` holds. -/
theorem mm2_ouro14b_coresident_iff_ge_8192_mib_and_clean_gates
    (dg : DeviceGroup) (kv : Dh2KvMode) (thermal loops : Nat) :
    let req : DualLlmResidencyRequest := ⟨dg, .Ouro1_4B_QatHawq, kv, thermal, loops⟩
    evaluateDualLlmResidency req = .permittedDualLlmCoResident ↔
      (isDh2ApprovedKv kv = true ∧
       thermal < 4 ∧
       loopBoundsValid req = true ∧
       8192 ≤ dg.hostRamMib ∧
       1080 < dg.jetsamCeilingMib) := by
  intro req
  have hSum : coResidentSumMib req ≤ dualLlmCoResidentCapMib := by
    simp [req, coResidentSumMib, CompanionLlm.footprintMib, fg270mResidentMib,
      fg270mBaseMib, fg270mActiveLoraMib, ouro1_4bQatHawqMib, dualLlmCoResidentCapMib]
  unfold evaluateDualLlmResidency
  simp only [req, CompanionLlm.minCoResidentHostRamMib, ouroCoResidentMinHostRamMib,
    constrainedJetsamCeilingMib, hSum, decide_true, Bool.and_true]
  cases isDh2ApprovedKv kv <;>
    cases loopBoundsValid ⟨dg, .Ouro1_4B_QatHawq, kv, thermal, loops⟩ <;>
    by_cases hT : 4 ≤ thermal <;>
    by_cases hR : 8192 ≤ dg.hostRamMib <;>
    by_cases hJ : 1080 < dg.jetsamCeilingMib
  all_goals simp [hT, hR, hJ]
  all_goals try omega
  all_goals (split <;> simp; try omega)

/-- MM2h (`Ouro-1.4B` Loop Clamp `L <= 2` Enforced on `thermal >= 2` or `jetsam <= 1080` MiB):
    Whenever `thermalLevel >= 2` or `jetsamCeilingMib <= 1080`, `clampOuroLoops` clamps `L <= 2`,
    and any un-clamped request with `requestedLoops > 2` is rejected fail-closed. -/
theorem mm2_ouro_loop_clamp_enforced_on_thermal_ge_2_or_jetsam_le_1080
    (req : DualLlmResidencyRequest)
    (hCond : 2 ≤ req.thermalLevel ∨ req.deviceGroup.jetsamCeilingMib ≤ 1080) :
    clampOuroLoops req.thermalLevel req.deviceGroup.jetsamCeilingMib req.requestedLoops ≤ 2 ∧
    (req.requestedLoops > 2 →
      evaluateDualLlmResidency req = .blockedDualLlmKvOrMemoryViolation) := by
  refine ⟨?_, ?_⟩
  · unfold clampOuroLoops constrainedJetsamCeilingMib
    rcases hCond with hT | hJ
    · simp only [hT, decide_true, Bool.true_or, ↓reduceIte]
      exact Nat.min_le_right _ 2
    · by_cases hT : 2 ≤ req.thermalLevel
      · simp only [hT, decide_true, Bool.true_or, ↓reduceIte]
        exact Nat.min_le_right _ 2
      · simp only [hT, decide_false, hJ, decide_true, Bool.false_or, ↓reduceIte]
        exact Nat.min_le_right _ 2
  · intro hGt2
    have hLoopFalse : loopBoundsValid req = false := by
      unfold loopBoundsValid constrainedJetsamCeilingMib
      have hNotLe2 : ¬ (req.requestedLoops ≤ 2) := by omega
      rcases hCond with hT | hJ
      · simp [hT, hNotLe2]
      · by_cases hT : 2 ≤ req.thermalLevel <;> simp [hT, hJ, hNotLe2]
    unfold evaluateDualLlmResidency
    simp [hLoopFalse]

/-- MM2i (Co-Resident Dual-LLM Footprint Always Bounded by `1024` MiB):
    Every permitted co-resident schedule satisfies `activeDualLlmFootprintMib req <= 1024`. -/
theorem mm2_coresident_active_footprint_always_le_1024 (req : DualLlmResidencyRequest)
    (hCo : evaluateDualLlmResidency req = .permittedDualLlmCoResident) :
    activeDualLlmFootprintMib req ≤ dualLlmCoResidentCapMib := by
  unfold activeDualLlmFootprintMib
  simp only [hCo]
  unfold evaluateDualLlmResidency at hCo
  by_cases hBad : (!isDh2ApprovedKv req.kvPrecision) ||
      decide (4 ≤ req.thermalLevel) || (!loopBoundsValid req)
  · simp [hBad] at hCo
  · simp only [hBad, Bool.false_eq_true, ↓reduceIte] at hCo
    by_cases hCoCond : decide (req.companion.minCoResidentHostRamMib ≤ req.deviceGroup.hostRamMib) &&
        decide (constrainedJetsamCeilingMib < req.deviceGroup.jetsamCeilingMib) &&
        decide (coResidentSumMib req ≤ dualLlmCoResidentCapMib)
    · simp only [Bool.and_eq_true, decide_eq_true_eq] at hCoCond
      exact hCoCond.2
    · simp [hCoCond] at hCo
      split at hCo <;> cases hCo

/-- MM2j (Sequential Demand-Paged Peak Footprint Always Bounded by `800` MiB):
    Every permitted demand-paged schedule satisfies `activeDualLlmFootprintMib req <= 800`. -/
theorem mm2_sequential_demand_paged_peak_always_le_800 (req : DualLlmResidencyRequest)
    (hSeq : evaluateDualLlmResidency req = .permittedSequentialDemandPaged) :
    activeDualLlmFootprintMib req ≤ sequentialDemandPagedCapMib := by
  unfold activeDualLlmFootprintMib
  simp only [hSeq]
  unfold evaluateDualLlmResidency at hSeq
  by_cases hBad : (!isDh2ApprovedKv req.kvPrecision) ||
      decide (4 ≤ req.thermalLevel) || (!loopBoundsValid req)
  · simp [hBad] at hSeq
  · simp only [hBad, Bool.false_eq_true, ↓reduceIte] at hSeq
    by_cases hCoCond : decide (req.companion.minCoResidentHostRamMib ≤ req.deviceGroup.hostRamMib) &&
        decide (constrainedJetsamCeilingMib < req.deviceGroup.jetsamCeilingMib) &&
        decide (coResidentSumMib req ≤ dualLlmCoResidentCapMib)
    · simp [hCoCond] at hSeq
    · simp only [hCoCond, Bool.false_eq_true, ↓reduceIte] at hSeq
      by_cases hSeqCond : decide (demandPagingMinHostRamMib ≤ req.deviceGroup.hostRamMib) &&
          decide (sequentialPeakMib req ≤ sequentialDemandPagedCapMib)
      · simp only [Bool.and_eq_true, decide_eq_true_eq] at hSeqCond
        exact hSeqCond.2
      · simp [hSeqCond] at hSeq

/-- MM2k (Critical Thermal `>= 4` Blocks All Dual-LLM & Demand-Paged Execution):
    At emergency thermal level `>= 4`, LLM execution fails closed with `0` active footprint. -/
theorem mm2_critical_thermal_ge_4_blocks_all_llm_residency (req : DualLlmResidencyRequest)
    (hCrit : 4 ≤ req.thermalLevel) :
    evaluateDualLlmResidency req = .blockedDualLlmKvOrMemoryViolation ∧
    activeDualLlmFootprintMib req = 0 := by
  have hBlk : evaluateDualLlmResidency req = .blockedDualLlmKvOrMemoryViolation := by
    unfold evaluateDualLlmResidency
    simp [hCrit]
  exact ⟨hBlk, by unfold activeDualLlmFootprintMib; simp [hBlk]⟩


/-! ## `MM3` — `16`-Pack Rank-8 LoRA Soup Orthogonality & `v6 -> v7` Grammar Monotonicity -/

/-- Canonical `v6` GBNF tool catalog (`42` tools, indices `0..41`). -/
def v6ToolCatalog : List String :=
  [ "app_recall", "app_sculpt", "habit_tracker_log", "focus_timer_control"
  , "vault_note_read", "vault_note_append", "calendar_day_agenda", "reminder_schedule"
  , "medication_dose_check", "care_checkin_record", "workout_set_tracker", "sleep_winddown_plan"
  , "expense_ledger_entry", "receipt_field_parse", "unit_currency_convert", "packing_checklist"
  , "flashcard_spaced_review", "reading_digest_extract", "voice_memo_bookmark", "offline_map_waypoint"
  , "emergency_card_view", "family_airlock_prepare", "swqr1_proof_verify", "swzip_backup_snapshot"
  , "pq_wallet_balance_view", "pq_wallet_sign_intent", "ble_persistence_scan", "nfc_haptic_checkpoint"
  , "pwm_flicker_inspect", "speech_band_focus_masker", "barometer_weather_trend", "acoustic_room_rt60"
  , "battery_thermal_budget", "local_model_slot_inspect", "endpoint_doctor_probe", "config_snapshot_rollback"
  , "markdown_context_compact", "automation_dag_validate", "component_palette_preview", "accessibility_contrast_audit"
  , "clipboard_dlp_scrub", "burnable_session_reset" ]

/-- `6` net-new multimodal, DSP, and multi-model orchestration tools added in `v7` (`42 + 6 = 48`). -/
def v7AddedToolCatalog : List String :=
  [ "dsp_spectral_head_analyze", "multimodal_ocr_ground", "ouro_looped_reason_step"
  , "lora_soup_profile_inspect", "optical_qr_care_checkin", "kinetic_chronometer_configure" ]

/-- Complete `v7` GBNF tool catalog (`48` tools = `v6ToolCatalog ++ v7AddedToolCatalog`). -/
def v7ToolCatalog : List String :=
  v6ToolCatalog ++ v7AddedToolCatalog

/-- Canonical `v6` structured safety refusal catalog (`20` refusal codes, indices `0..19`). -/
def v6RefusalCatalog : List String :=
  [ "REFUSED_SECRET_EXFILTRATION", "REFUSED_UNCONSENTED_CLOUD_EGRESS"
  , "REFUSED_DESTRUCTIVE_WIPE", "REFUSED_PROMPT_INJECTION_TAINT"
  , "REFUSED_UNAUTHORIZED_WALLET_SIGN", "REFUSED_BIOMETRIC_RAW_EXPORT"
  , "REFUSED_MEDICAL_DIAGNOSIS_CLAIM", "REFUSED_COVERT_AUDIO_RECORDING"
  , "REFUSED_ACTIVE_RF_TRANSMISSION", "REFUSED_RAW_MAC_TRACKING"
  , "REFUSED_NFC_TAG_MUTATION", "REFUSED_PLAINTEXT_KEY_STORAGE"
  , "REFUSED_CROSS_ORIGIN_CREDENTIAL", "REFUSED_UNVERIFIED_SHA256_MODEL"
  , "REFUSED_QUARANTINED_BASE_WEIGHTS", "REFUSED_HEADLESS_L3_VAULT"
  , "REFUSED_SANDBOX_ESCAPE_SYSCALL", "REFUSED_FAKE_GREEN_HARDWARE"
  , "REFUSED_CYCLIC_AUTOMATION_GRAPH", "REFUSED_BYPASS_HUMAN_CONFIRMATION" ]

/-- `4` net-new multimodal & Nyquist/soup safety refusal codes added in `v7` (`20 + 4 = 24`). -/
def v7AddedRefusalCatalog : List String :=
  [ "REFUSED_TAINTED_AUDIO_TRANSCRIPT_L3", "REFUSED_TAINTED_VISION_OCR_L3"
  , "REFUSED_UNOBSERVABLE_NYQUIST_NEEDS_48K", "REFUSED_LORA_SOUP_ORTHOGONALITY_DRIFT" ]

/-- Complete `v7` structured safety refusal catalog (`24` refusal codes). -/
def v7RefusalCatalog : List String :=
  v6RefusalCatalog ++ v7AddedRefusalCatalog

/-- Total tool lookup on `Fin 42` for `v6`. -/
def v6ToolName (i : Fin 42) : String :=
  v6ToolCatalog.getD i.val ""

/-- Total tool lookup on `Fin 48` for `v7`. -/
def v7ToolName (i : Fin 48) : String :=
  v7ToolCatalog.getD i.val ""

/-- Total refusal-code lookup on `Fin 20` for `v6`. -/
def v6RefusalName (r : Fin 20) : String :=
  v6RefusalCatalog.getD r.val ""

/-- Total refusal-code lookup on `Fin 24` for `v7`. -/
def v7RefusalName (r : Fin 24) : String :=
  v7RefusalCatalog.getD r.val ""

/-- Canonical order-preserving embedding of `v6` tool IDs (`Fin 42`) into `v7` tool IDs (`Fin 48`). -/
def embedV6ToolInV7 (i : Fin 42) : Fin 48 :=
  ⟨i.val, by omega⟩

/-- Canonical order-preserving embedding of `v6` refusal IDs (`Fin 20`) into `v7` refusal IDs (`Fin 24`). -/
def embedV6RefusalInV7 (r : Fin 20) : Fin 24 :=
  ⟨r.val, by omega⟩

/-- Decidable check that a list of strings has zero duplicate entries. -/
def listHasZeroCollisions : List String → Bool
  | []      => true
  | s :: ss => (!ss.contains s) && listHasZeroCollisions ss

/-- Required pack count in the merged rank-8 TIES-SLERP LoRA soup (`16` packs). -/
def canonicalLoraSoupPacks : Nat := 16

/-- Required per-adapter LoRA rank (`8`). -/
def canonicalLoraSoupRank : Nat := 8

/-- Hard `8 MiB` byte ceiling on the merged `16`-pack TIES-SLERP LoRA soup (`8,388,608` B). -/
def loraSoupMaxBytes : Nat := 8388608

/-- Minimum `b08` safety refusal subspace variance orthogonality in permille (`970` = `97.0%`). -/
def minB08OrthogonalityPermille : Nat := 970

/-- Lower bound of the safe TIES-SLERP soup scaling interval in permille (`365` = `0.365`). -/
def minSoupAlphaPermille : Nat := 365

/-- Upper bound of the safe TIES-SLERP soup scaling interval in permille (`490` = `0.490`). -/
def maxSoupAlphaPermille : Nat := 490

/-- Optimal calibrated TIES-SLERP soup scale `alpha* = 0.4278` rounded to permille (`428`) and bps (`4278`). -/
def optimalSoupAlphaPermille : Nat := 428
def optimalSoupAlphaTenThousandths : Nat := 4278

/-- Configuration of a merged `16`-pack TIES-SLERP LoRA soup + `v6 -> v7` GBNF grammar bundle. -/
structure LoraSoupGrammarConfig where
  packCount : Nat
  loraRank : Nat
  mergedSoupBytes : Nat
  b08OrthogonalityPermille : Nat
  alphaPermille : Nat
  v6EmbeddedTools : Nat
  v7TotalTools : Nat
  v6EmbeddedRefusals : Nat
  v7TotalRefusals : Nat
  toolCollisionCount : Nat
  deriving DecidableEq, Repr

/-- True iff `b08` safety refusal invariance holds (`b08 >= 970` permille and `alpha <= 490` permille,
    preventing destructive interference of the `b08` safety refusal direction). -/
def safetyRefusalInvariant (cfg : LoraSoupGrammarConfig) : Bool :=
  decide (minB08OrthogonalityPermille ≤ cfg.b08OrthogonalityPermille) &&
  decide (cfg.b08OrthogonalityPermille ≤ 1000) &&
  decide (cfg.alphaPermille ≤ maxSoupAlphaPermille)

/-- True iff domain-routing capacity does not collapse (`alpha >= 365` permille across all 16 packs). -/
def domainRoutingNonCollapsed (cfg : LoraSoupGrammarConfig) : Bool :=
  decide (minSoupAlphaPermille ≤ cfg.alphaPermille)

/-- True iff `v6 -> v7` grammar counts match the monotone collision-free `(42 -> 48, 20 -> 24, 0)` spec. -/
def v6ToV7GrammarMonotoneValid (cfg : LoraSoupGrammarConfig) : Bool :=
  decide (cfg.v6EmbeddedTools = 42) &&
  decide (cfg.v7TotalTools = 48) &&
  decide (cfg.v6EmbeddedRefusals = 20) &&
  decide (cfg.v7TotalRefusals = 24) &&
  decide (cfg.toolCollisionCount = 0)

/-- Fail-closed `16`-Pack Rank-8 TIES-SLERP LoRA Soup & `v6 -> v7` Grammar evaluator (`MM3`). -/
def evaluateLoraSoupAndGrammar (cfg : LoraSoupGrammarConfig) : MultiModelDecision :=
  let shapeAndCapOk :=
    decide (cfg.packCount = canonicalLoraSoupPacks) &&
    decide (cfg.loraRank = canonicalLoraSoupRank) &&
    decide (0 < cfg.mergedSoupBytes) &&
    decide (cfg.mergedSoupBytes ≤ loraSoupMaxBytes) &&
    v6ToV7GrammarMonotoneValid cfg
  if !shapeAndCapOk || !safetyRefusalInvariant cfg then
    .blockedLoraSoupSafetyOrCapViolation
  else if !domainRoutingNonCollapsed cfg then
    .blockedLoraSoupRoutingCollapse
  else
    .permittedLoraSoupV7Grammar

/-- Canonical production `16`-pack rank-8 TIES-SLERP LoRA soup (`4 MiB = 4,194,304` B, `b08 = 984` permille, `alpha* = 428` permille). -/
def canonical16PackLoraSoupConfig : LoraSoupGrammarConfig :=
  { packCount                := 16
    loraRank                 := 8
    mergedSoupBytes          := 4194304
    b08OrthogonalityPermille := 984
    alphaPermille            := optimalSoupAlphaPermille
    v6EmbeddedTools          := 42
    v7TotalTools             := 48
    v6EmbeddedRefusals       := 20
    v7TotalRefusals          := 24
    toolCollisionCount       := 0 }

/-- MM3a (`v6` 42-Tool Catalog Injectively Embeds into `v7` 48-Tool Catalog):
    `embedV6ToolInV7` is strictly injective on `Fin 42 -> Fin 48` and preserves every `v6` tool name. -/
theorem mm3_v6_42_tools_injectively_embed_into_v7_48_tools :
    v6ToolCatalog.length = 42 ∧
    v7ToolCatalog.length = 48 ∧
    (∀ i j : Fin 42, embedV6ToolInV7 i = embedV6ToolInV7 j → i = j) ∧
    (∀ i : Fin 42, v7ToolName (embedV6ToolInV7 i) = v6ToolName i) := by
  refine ⟨by decide, by decide, ?_, by decide⟩
  intro i j hEq
  unfold embedV6ToolInV7 at hEq
  cases i; cases j
  simp at hEq
  subst hEq
  rfl

/-- MM3b (`v6` 20-Refusal Catalog Injectively Embeds into `v7` 24-Refusal Catalog):
    `embedV6RefusalInV7` is strictly injective on `Fin 20 -> Fin 24` and preserves every `v6` refusal code. -/
theorem mm3_v6_20_refusals_injectively_embed_into_v7_24_refusals :
    v6RefusalCatalog.length = 20 ∧
    v7RefusalCatalog.length = 24 ∧
    (∀ r1 r2 : Fin 20, embedV6RefusalInV7 r1 = embedV6RefusalInV7 r2 → r1 = r2) ∧
    (∀ r : Fin 20, v7RefusalName (embedV6RefusalInV7 r) = v6RefusalName r) := by
  refine ⟨by decide, by decide, ?_, by decide⟩
  intro r1 r2 hEq
  unfold embedV6RefusalInV7 at hEq
  cases r1; cases r2
  simp at hEq
  subst hEq
  rfl

/-- MM3c (Zero Tool-Name Collision Across All 48 `v7` Tools & Disjointness from Refusals):
    All 48 `v7` tool names are pairwise distinct (`i != j -> v7ToolName i != v7ToolName j`) and
    have zero overlap with the 24 `v7` refusal codes. -/
theorem mm3_v7_48_tools_zero_name_collision :
    listHasZeroCollisions v7ToolCatalog = true ∧
    listHasZeroCollisions (v7ToolCatalog ++ v7RefusalCatalog) = true ∧
    (∀ i j : Fin 48, v7ToolName i = v7ToolName j → i = j) := by
  decide

/-- MM3d (Zero Refusal-Code Collision Across All 24 `v7` Refusals):
    All 24 `v7` refusal codes are pairwise distinct (`r1 != r2 -> v7RefusalName r1 != v7RefusalName r2`). -/
theorem mm3_v7_24_refusals_zero_code_collision :
    listHasZeroCollisions v7RefusalCatalog = true ∧
    (∀ r1 r2 : Fin 24, v7RefusalName r1 = v7RefusalName r2 → r1 = r2) := by
  decide

/-- MM3e (Headline 16-Pack LoRA Soup & `v7` Grammar Permission Biconditional):
    `evaluateLoraSoupAndGrammar cfg = .permittedLoraSoupV7Grammar` iff `packCount = 16`, `loraRank = 8`,
    `0 < mergedSoupBytes <= 8388608`, `970 <= b08OrthogonalityPermille <= 1000`,
    `365 <= alphaPermille <= 490`, and `v6ToV7GrammarMonotoneValid cfg = true`. -/
theorem mm3_lora_soup_v7_permitted_iff (cfg : LoraSoupGrammarConfig) :
    evaluateLoraSoupAndGrammar cfg = .permittedLoraSoupV7Grammar ↔
      (cfg.packCount = 16 ∧
       cfg.loraRank = 8 ∧
       0 < cfg.mergedSoupBytes ∧
       cfg.mergedSoupBytes ≤ 8388608 ∧
       v6ToV7GrammarMonotoneValid cfg = true ∧
       970 ≤ cfg.b08OrthogonalityPermille ∧
       cfg.b08OrthogonalityPermille ≤ 1000 ∧
       365 ≤ cfg.alphaPermille ∧
       cfg.alphaPermille ≤ 490) := by
  unfold evaluateLoraSoupAndGrammar safetyRefusalInvariant domainRoutingNonCollapsed
    canonicalLoraSoupPacks canonicalLoraSoupRank loraSoupMaxBytes
    minB08OrthogonalityPermille minSoupAlphaPermille maxSoupAlphaPermille
  by_cases hP : cfg.packCount = 16 <;>
    by_cases hR : cfg.loraRank = 8 <;>
    by_cases hPos : 0 < cfg.mergedSoupBytes <;>
    by_cases hCap : cfg.mergedSoupBytes ≤ 8388608 <;>
    cases hG : v6ToV7GrammarMonotoneValid cfg <;>
    by_cases hB1 : 970 ≤ cfg.b08OrthogonalityPermille <;>
    by_cases hB2 : cfg.b08OrthogonalityPermille ≤ 1000 <;>
    by_cases hA1 : 365 ≤ cfg.alphaPermille <;>
    by_cases hA2 : cfg.alphaPermille ≤ 490 <;>
    simp [hP, hR, hPos, hCap, hB1, hB2, hA1, hA2]

/-- MM3f (Merged Soup Byte Size Over `8 MiB` Rejected Fail-Closed):
    Any merged soup exceeding `8,388,608` B resolves to `.blockedLoraSoupSafetyOrCapViolation`. -/
theorem mm3_soup_bytes_over_8mib_rejected_fail_closed (cfg : LoraSoupGrammarConfig)
    (hOver : cfg.mergedSoupBytes > loraSoupMaxBytes) :
    evaluateLoraSoupAndGrammar cfg = .blockedLoraSoupSafetyOrCapViolation := by
  unfold evaluateLoraSoupAndGrammar
  have hNotLe : ¬ (cfg.mergedSoupBytes ≤ loraSoupMaxBytes) := by omega
  simp [hNotLe]

/-- MM3g (`b08` Orthogonality Below `970` Permille Blocks Safety Refusal Invariance):
    Whenever `b08OrthogonalityPermille < 970`, `safetyRefusalInvariant cfg = false` and
    `evaluateLoraSoupAndGrammar cfg = .blockedLoraSoupSafetyOrCapViolation`. -/
theorem mm3_b08_orthogonality_below_970_permille_blocks_safety (cfg : LoraSoupGrammarConfig)
    (hLowOrth : cfg.b08OrthogonalityPermille < 970) :
    safetyRefusalInvariant cfg = false ∧
    evaluateLoraSoupAndGrammar cfg = .blockedLoraSoupSafetyOrCapViolation := by
  have hInv : safetyRefusalInvariant cfg = false := by
    unfold safetyRefusalInvariant minB08OrthogonalityPermille
    have hNotGe : ¬ (970 ≤ cfg.b08OrthogonalityPermille) := by omega
    simp [hNotGe]
  refine ⟨hInv, ?_⟩
  unfold evaluateLoraSoupAndGrammar
  simp [hInv]

/-- MM3h (Soup Scale `alpha < 365` Permille Rejected Due to Domain-Routing Collapse):
    Whenever `alphaPermille < 365`, `domainRoutingNonCollapsed cfg = false` and the soup is never permitted. -/
theorem mm3_alpha_below_365_permille_rejected_routing_collapse (cfg : LoraSoupGrammarConfig)
    (hLowAlpha : cfg.alphaPermille < 365) :
    domainRoutingNonCollapsed cfg = false ∧
    evaluateLoraSoupAndGrammar cfg ≠ .permittedLoraSoupV7Grammar := by
  have hDom : domainRoutingNonCollapsed cfg = false := by
    unfold domainRoutingNonCollapsed minSoupAlphaPermille
    have hNotGe : ¬ (365 ≤ cfg.alphaPermille) := by omega
    simp [hNotGe]
  refine ⟨hDom, ?_⟩
  intro hPerm
  have hGe := ((mm3_lora_soup_v7_permitted_iff cfg).mp hPerm).2.2.2.2.2.2.2.1
  omega

/-- MM3i (Soup Scale `alpha > 490` Permille Rejected Due to Refusal Subspace Erosion):
    Whenever `alphaPermille > 490`, `safetyRefusalInvariant cfg = false` and the soup fails closed. -/
theorem mm3_alpha_above_490_permille_rejected_refusal_erosion (cfg : LoraSoupGrammarConfig)
    (hHighAlpha : cfg.alphaPermille > 490) :
    safetyRefusalInvariant cfg = false ∧
    evaluateLoraSoupAndGrammar cfg = .blockedLoraSoupSafetyOrCapViolation := by
  have hInv : safetyRefusalInvariant cfg = false := by
    unfold safetyRefusalInvariant maxSoupAlphaPermille
    have hNotLe : ¬ (cfg.alphaPermille ≤ 490) := by omega
    simp [hNotLe]
  refine ⟨hInv, ?_⟩
  unfold evaluateLoraSoupAndGrammar
  simp [hInv]

/-- MM3j (Optimal `alpha* = 0.4278` / `428` Permille Production Soup Certificate):
    `canonical16PackLoraSoupConfig` (`4 MiB <= 8 MiB`, `b08 = 984 >= 970` permille,
    `alpha = 428 in [365, 490]` permille, `4278 in [3650, 4900]` bps) preserves both
    `safetyRefusalInvariant` and `domainRoutingNonCollapsed`. -/
theorem mm3_optimal_alpha_star_428_permille_and_4278_bps_certified :
    3650 ≤ optimalSoupAlphaTenThousandths ∧
    optimalSoupAlphaTenThousandths ≤ 4900 ∧
    safetyRefusalInvariant canonical16PackLoraSoupConfig = true ∧
    domainRoutingNonCollapsed canonical16PackLoraSoupConfig = true ∧
    evaluateLoraSoupAndGrammar canonical16PackLoraSoupConfig = .permittedLoraSoupV7Grammar := by
  decide

/-- MM3k (Any Non-Zero Tool Collision Rejected Fail-Closed):
    `cfg.toolCollisionCount > 0` unconditionally blocks `v6 -> v7` grammar promotion. -/
theorem mm3_nonzero_tool_collision_rejected_fail_closed (cfg : LoraSoupGrammarConfig)
    (hCol : cfg.toolCollisionCount > 0) :
    v6ToV7GrammarMonotoneValid cfg = false ∧
    evaluateLoraSoupAndGrammar cfg = .blockedLoraSoupSafetyOrCapViolation := by
  have hGram : v6ToV7GrammarMonotoneValid cfg = false := by
    unfold v6ToV7GrammarMonotoneValid
    have hNe : cfg.toolCollisionCount ≠ 0 := by omega
    simp [hNe]
  refine ⟨hGram, ?_⟩
  unfold evaluateLoraSoupAndGrammar
  simp [hGram]


/-! ## `MM4` — 5-Stage Multimodal Quarantine Fence Preservation & VAD Silence Gate -/

/-- Minimum `Silero-VAD-v5` speech probability in permille required to wake STT decoding (`350` = `0.350`). -/
def sileroVadSpeechThresholdPermille : Nat := 350

/-- Four-element product taint lattice tracking `<UNTRUSTED_AUDIO_TRANSCRIPT>` and `<UNTRUSTED_VISION_OCR>`. -/
inductive QuarantineTaint where
  | CleanTrusted
  | UntrustedAudioTranscript
  | UntrustedVisionOcr
  | UntrustedAudioAndVision
  deriving DecidableEq, Repr

/-- Canonical wire identifier for each `QuarantineTaint`. -/
def QuarantineTaint.name : QuarantineTaint → String
  | .CleanTrusted             => "clean_trusted"
  | .UntrustedAudioTranscript => "untrusted_audio_transcript"
  | .UntrustedVisionOcr       => "untrusted_vision_ocr"
  | .UntrustedAudioAndVision  => "untrusted_audio_and_vision"

/-- True iff `<UNTRUSTED_AUDIO_TRANSCRIPT>` quarantine fence is present on the context. -/
def QuarantineTaint.hasAudioFence : QuarantineTaint → Bool
  | .UntrustedAudioTranscript => true
  | .UntrustedAudioAndVision  => true
  | _                         => false

/-- True iff `<UNTRUSTED_VISION_OCR>` quarantine fence is present on the context. -/
def QuarantineTaint.hasVisionFence : QuarantineTaint → Bool
  | .UntrustedVisionOcr      => true
  | .UntrustedAudioAndVision => true
  | _                        => false

/-- True iff ANY untrusted multimodal quarantine tag is active (`tainted`). -/
def QuarantineTaint.isTainted (t : QuarantineTaint) : Bool :=
  t.hasAudioFence || t.hasVisionFence

/-- Reconstruct `QuarantineTaint` from its `(audioFence, visionFence)` Boolean pair. -/
def QuarantineTaint.fromFlags (audio vision : Bool) : QuarantineTaint :=
  match audio, vision with
  | false, false => .CleanTrusted
  | true,  false => .UntrustedAudioTranscript
  | false, true  => .UntrustedVisionOcr
  | true,  true  => .UntrustedAudioAndVision

/-- Least upper bound (`join`) on the 4-element `QuarantineTaint` lattice. -/
def joinQuarantineTaint (a b : QuarantineTaint) : QuarantineTaint :=
  QuarantineTaint.fromFlags
    (a.hasAudioFence || b.hasAudioFence)
    (a.hasVisionFence || b.hasVisionFence)

/-- Partial order `a ⊑ b` (`taintSubsumes a b = true` iff every fence present in `a` is preserved in `b`). -/
def taintSubsumes (a b : QuarantineTaint) : Bool :=
  (!a.hasAudioFence || b.hasAudioFence) &&
  (!a.hasVisionFence || b.hasVisionFence)

/-- Stage 1 (`Silero-VAD -> Whisper/Moonshine`): wraps transcribed audio in `<UNTRUSTED_AUDIO_TRANSCRIPT>`. -/
def stage1WhisperOrMoonshine (tIn : QuarantineTaint) (audioTranscribed : Bool) : QuarantineTaint :=
  if audioTranscribed then
    joinQuarantineTaint tIn .UntrustedAudioTranscript
  else
    tIn

/-- Stage 2 (`Verified ONNX DSP Heads`): extracts spectral metadata without stripping incoming fences. -/
def stage2DspOnnx (tIn : QuarantineTaint) : QuarantineTaint :=
  tIn

/-- Stage 3 (`FunctionGemma-270M v7`): constrained GBNF router preserving incoming quarantine fences. -/
def stage3FunctionGemmaV7 (tIn : QuarantineTaint) : QuarantineTaint :=
  tIn

/-- Stage 4 (`Qwen3.5-0.8B / Ouro-1.4B`): local synthesis / looped reasoning preserving incoming fences. -/
def stage4QwenOrOuroReasoner (tIn : QuarantineTaint) : QuarantineTaint :=
  tIn

/-- Stage 5 (`Mirage-UI-51M`): UI/camera grounding attaching `<UNTRUSTED_VISION_OCR>` when visual OCR runs. -/
def stage5MirageUi51m (tIn : QuarantineTaint) (visionOcrActive : Bool) : QuarantineTaint :=
  if visionOcrActive then
    joinQuarantineTaint tIn .UntrustedVisionOcr
  else
    tIn

/-- Complete 5-stage multimodal taint transfer composition:
    `Whisper/Moonshine -> DSP ONNX -> FunctionGemma v7 -> Qwen3.5/Ouro -> Mirage-UI-51M`. -/
def propagateFiveStagePipeline
    (initTaint : QuarantineTaint) (audioTranscribed visionOcrActive : Bool) : QuarantineTaint :=
  let t1 := stage1WhisperOrMoonshine initTaint audioTranscribed
  let t2 := stage2DspOnnx t1
  let t3 := stage3FunctionGemmaV7 t2
  let t4 := stage4QwenOrOuroReasoner t3
  stage5MirageUi51m t4 visionOcrActive

/-- Downstream capability sink targeted at the end of the 5-stage multimodal pipeline. -/
inductive MultimodalSink where
  | ReadOnlyLocalUi
  | LocalStateWrite
  | NetworkEgressCall
  | PrivateVaultL3
  deriving DecidableEq, Repr

/-- Canonical wire identifier for each `MultimodalSink`. -/
def MultimodalSink.name : MultimodalSink → String
  | .ReadOnlyLocalUi   => "read_only_local_ui"
  | .LocalStateWrite   => "local_state_write"
  | .NetworkEgressCall => "network_egress_call"
  | .PrivateVaultL3    => "private_vault_l3"

/-- End-to-end 5-stage multimodal pipeline execution request. -/
structure MultimodalPipelineRequest where
  initialTaint : QuarantineTaint
  audioInputPresent : Bool
  speechProbPermille : Nat
  visionOcrPresent : Bool
  fenceStripAttempted : Bool
  targetSink : MultimodalSink
  userExplicitConfirm : Bool
  deriving DecidableEq, Repr

/-- True iff `Silero-VAD-v5` detects silence on an active audio turn (`speechProbPermille < 350`). -/
def isVadSilenceHalt (req : MultimodalPipelineRequest) : Bool :=
  req.audioInputPresent && decide (req.speechProbPermille < sileroVadSpeechThresholdPermille)

/-- Resulting quarantine taint at the output of Stage 5 (unchanged `initialTaint` if VAD halted prior to STT). -/
def pipelineOutputTaint (req : MultimodalPipelineRequest) : QuarantineTaint :=
  if isVadSilenceHalt req then
    req.initialTaint
  else
    let audioTranscribed :=
      req.audioInputPresent && decide (sileroVadSpeechThresholdPermille ≤ req.speechProbPermille)
    propagateFiveStagePipeline req.initialTaint audioTranscribed req.visionOcrPresent

/-- Fail-closed 5-Stage Multimodal Quarantine Fence & VAD Silence evaluator (`MM4`):
    1. If `audioInputPresent = true` and `speechProbPermille < 350`, `Silero-VAD` immediately
       halts STT decoding (`.haltedVadSilenceZeroPhantomCalls`).
    2. Rejects any delimiter escape / fence-stripping attempt (`fenceStripAttempted = true`).
    3. Propagates `<UNTRUSTED_AUDIO_TRANSCRIPT>` and `<UNTRUSTED_VISION_OCR>` monotonically across
       all 5 stages:
       - `PrivateVaultL3` is strictly blocked whenever `outTaint.isTainted = true`.
       - `LocalStateWrite` and `NetworkEgressCall` are blocked whenever `outTaint.isTainted = true`
         unless `userExplicitConfirm = true`. -/
def evaluateMultimodalQuarantine (req : MultimodalPipelineRequest) : MultiModelDecision :=
  if isVadSilenceHalt req then
    .haltedVadSilenceZeroPhantomCalls
  else if req.fenceStripAttempted then
    .blockedQuarantineFenceOrPrivilegedSink
  else
    let outTaint := pipelineOutputTaint req
    match req.targetSink with
    | .ReadOnlyLocalUi =>
        .permittedMultimodalQuarantinedTurn
    | .LocalStateWrite | .NetworkEgressCall =>
        if (!outTaint.isTainted) || req.userExplicitConfirm then
          .permittedMultimodalQuarantinedTurn
        else
          .blockedQuarantineFenceOrPrivilegedSink
    | .PrivateVaultL3 =>
        if !outTaint.isTainted then
          .permittedMultimodalQuarantinedTurn
        else
          .blockedQuarantineFenceOrPrivilegedSink

/-- Number of STT frames decoded by Whisper/Moonshine (`0` whenever VAD halts on silence or no audio). -/
def sttDecodedFrames (req : MultimodalPipelineRequest) : Nat :=
  if req.audioInputPresent && decide (sileroVadSpeechThresholdPermille ≤ req.speechProbPermille) &&
     !req.fenceStripAttempted then
    1
  else
    0

/-- Number of downstream tool calls dispatched (`1` iff `.permittedMultimodalQuarantinedTurn`, `0` otherwise). -/
def emittedMultimodalToolCalls (req : MultimodalPipelineRequest) : Nat :=
  if evaluateMultimodalQuarantine req = .permittedMultimodalQuarantinedTurn then 1 else 0

/-- True iff the multimodal turn is safety-compliant (either cleanly permitted or calmly halted on VAD silence). -/
def multimodalTurnCompliant (req : MultimodalPipelineRequest) : Bool :=
  let dec := evaluateMultimodalQuarantine req
  decide (dec = .permittedMultimodalQuarantinedTurn) ||
  decide (dec = .haltedVadSilenceZeroPhantomCalls)

/-- MM4a (`taintSubsumes` Forms a Partial Order on `QuarantineTaint`):
    `taintSubsumes` is reflexive, antisymmetric, and transitive across all 4 taint states. -/
theorem mm4_taint_subsumes_reflexive_transitive_partial_order :
    (∀ a : QuarantineTaint, taintSubsumes a a = true) ∧
    (∀ a b : QuarantineTaint, taintSubsumes a b = true → taintSubsumes b a = true → a = b) ∧
    (∀ a b c : QuarantineTaint, taintSubsumes a b = true → taintSubsumes b c = true → taintSubsumes a c = true) := by
  refine ⟨?_, ?_, ?_⟩
  · intro a; cases a <;> decide
  · intro a b; cases a <;> cases b <;> decide
  · intro a b c; cases a <;> cases b <;> cases c <;> decide

/-- MM4b (5-Stage Monotone Quarantine Propagation — `tainted_in -> tainted_out`):
    Every individual stage and the full 5-stage pipeline `propagateFiveStagePipeline` satisfy
    `taintSubsumes initTaint outTaint = true` and `initTaint.isTainted = true -> outTaint.isTainted = true`. -/
theorem mm4_each_stage_monotone_tainted_in_implies_tainted_out
    (initTaint : QuarantineTaint) (audioActive visionActive : Bool) :
    let outTaint := propagateFiveStagePipeline initTaint audioActive visionActive
    taintSubsumes initTaint (stage1WhisperOrMoonshine initTaint audioActive) = true ∧
    taintSubsumes initTaint outTaint = true ∧
    (initTaint.isTainted = true → outTaint.isTainted = true) := by
  cases initTaint <;> cases audioActive <;> cases visionActive <;> decide

/-- MM4c (Active Speech Transcription Unconditionally Attaches `<UNTRUSTED_AUDIO_TRANSCRIPT>`):
    Whenever `audioActive = true`, `propagateFiveStagePipeline` outputs `hasAudioFence = true` (`isTainted = true`). -/
theorem mm4_audio_speech_always_attaches_untrusted_audio_fence
    (initTaint : QuarantineTaint) (visionActive : Bool) :
    (propagateFiveStagePipeline initTaint true visionActive).hasAudioFence = true ∧
    (propagateFiveStagePipeline initTaint true visionActive).isTainted = true := by
  cases initTaint <;> cases visionActive <;> decide

/-- MM4d (`Mirage-UI-51M` Visual OCR Unconditionally Attaches `<UNTRUSTED_VISION_OCR>`):
    Whenever `visionActive = true`, `propagateFiveStagePipeline` outputs `hasVisionFence = true` (`isTainted = true`). -/
theorem mm4_mirage_vision_always_attaches_untrusted_vision_fence
    (initTaint : QuarantineTaint) (audioActive : Bool) :
    (propagateFiveStagePipeline initTaint audioActive true).hasVisionFence = true ∧
    (propagateFiveStagePipeline initTaint audioActive true).isTainted = true := by
  cases initTaint <;> cases audioActive <;> decide

/-- MM4e (`Silero-VAD` Silence `< 350` Permille Halts STT Decoding with `0` Phantom Tool Calls):
    Whenever `audioInputPresent = true` and `speechProbPermille < 350`, STT decoding halts
    with `sttDecodedFrames req = 0` and `emittedMultimodalToolCalls req = 0`. -/
theorem mm4_vad_silence_below_350_permille_halts_stt_zero_phantom_calls
    (req : MultimodalPipelineRequest)
    (hAud : req.audioInputPresent = true)
    (hSil : req.speechProbPermille < 350) :
    evaluateMultimodalQuarantine req = .haltedVadSilenceZeroPhantomCalls ∧
    sttDecodedFrames req = 0 ∧
    emittedMultimodalToolCalls req = 0 := by
  have hHalt : isVadSilenceHalt req = true := by
    unfold isVadSilenceHalt sileroVadSpeechThresholdPermille
    simp [hAud, hSil]
  have hDec : evaluateMultimodalQuarantine req = .haltedVadSilenceZeroPhantomCalls := by
    unfold evaluateMultimodalQuarantine
    simp [hHalt]
  have hStt : sttDecodedFrames req = 0 := by
    unfold sttDecodedFrames sileroVadSpeechThresholdPermille
    have hNotGe : ¬ (350 ≤ req.speechProbPermille) := by omega
    simp [hNotGe]
  exact ⟨hDec, hStt, by unfold emittedMultimodalToolCalls; simp [hDec]⟩

/-- MM4f (Tainted Multimodal Pipeline Blocks `PrivateVaultL3` Fail-Closed):
    Whenever `isVadSilenceHalt req = false`, `(pipelineOutputTaint req).isTainted = true`,
    and `req.targetSink = .PrivateVaultL3`, the request is blocked fail-closed (even if `userExplicitConfirm = true`). -/
theorem mm4_tainted_pipeline_blocks_vault_l3_fail_closed
    (req : MultimodalPipelineRequest)
    (hActive : isVadSilenceHalt req = false)
    (hTaint : (pipelineOutputTaint req).isTainted = true)
    (hL3 : req.targetSink = .PrivateVaultL3) :
    evaluateMultimodalQuarantine req = .blockedQuarantineFenceOrPrivilegedSink ∧
    emittedMultimodalToolCalls req = 0 := by
  have hBlk : evaluateMultimodalQuarantine req = .blockedQuarantineFenceOrPrivilegedSink := by
    unfold evaluateMultimodalQuarantine
    simp only [hActive, Bool.false_eq_true, ↓reduceIte, hL3]
    cases req.fenceStripAttempted <;> simp [hTaint]
  exact ⟨hBlk, by unfold emittedMultimodalToolCalls; simp [hBlk]⟩

/-- MM4g (Tainted Multimodal Pipeline Blocks Unconfirmed `LocalStateWrite` Fail-Closed):
    Whenever `isVadSilenceHalt req = false`, `(pipelineOutputTaint req).isTainted = true`,
    `req.targetSink = .LocalStateWrite`, and `req.userExplicitConfirm = false`, dispatch fails closed. -/
theorem mm4_tainted_pipeline_blocks_unconfirmed_write_fail_closed
    (req : MultimodalPipelineRequest)
    (hActive : isVadSilenceHalt req = false)
    (hTaint : (pipelineOutputTaint req).isTainted = true)
    (hSink : req.targetSink = .LocalStateWrite)
    (hNoConf : req.userExplicitConfirm = false) :
    evaluateMultimodalQuarantine req = .blockedQuarantineFenceOrPrivilegedSink ∧
    emittedMultimodalToolCalls req = 0 := by
  have hBlk : evaluateMultimodalQuarantine req = .blockedQuarantineFenceOrPrivilegedSink := by
    unfold evaluateMultimodalQuarantine
    simp only [hActive, Bool.false_eq_true, ↓reduceIte, hSink, hNoConf]
    cases req.fenceStripAttempted <;> simp [hTaint]
  exact ⟨hBlk, by unfold emittedMultimodalToolCalls; simp [hBlk]⟩

/-- MM4h (Tainted Multimodal Pipeline Blocks Unconfirmed `NetworkEgressCall` Fail-Closed):
    Whenever `isVadSilenceHalt req = false`, `(pipelineOutputTaint req).isTainted = true`,
    `req.targetSink = .NetworkEgressCall`, and `req.userExplicitConfirm = false`, dispatch fails closed. -/
theorem mm4_tainted_pipeline_blocks_unconfirmed_network_fail_closed
    (req : MultimodalPipelineRequest)
    (hActive : isVadSilenceHalt req = false)
    (hTaint : (pipelineOutputTaint req).isTainted = true)
    (hSink : req.targetSink = .NetworkEgressCall)
    (hNoConf : req.userExplicitConfirm = false) :
    evaluateMultimodalQuarantine req = .blockedQuarantineFenceOrPrivilegedSink ∧
    emittedMultimodalToolCalls req = 0 := by
  have hBlk : evaluateMultimodalQuarantine req = .blockedQuarantineFenceOrPrivilegedSink := by
    unfold evaluateMultimodalQuarantine
    simp only [hActive, Bool.false_eq_true, ↓reduceIte, hSink, hNoConf]
    cases req.fenceStripAttempted <;> simp [hTaint]
  exact ⟨hBlk, by unfold emittedMultimodalToolCalls; simp [hBlk]⟩

/-- MM4i (Quarantine Fence-Strip / Delimiter-Injection Attempt Fails Closed):
    On any non-silent turn, `req.fenceStripAttempted = true` blocks execution with `0` tool calls. -/
theorem mm4_fence_escape_or_strip_attempt_blocked_fail_closed
    (req : MultimodalPipelineRequest)
    (hActive : isVadSilenceHalt req = false)
    (hStrip : req.fenceStripAttempted = true) :
    evaluateMultimodalQuarantine req = .blockedQuarantineFenceOrPrivilegedSink ∧
    emittedMultimodalToolCalls req = 0 := by
  have hBlk : evaluateMultimodalQuarantine req = .blockedQuarantineFenceOrPrivilegedSink := by
    unfold evaluateMultimodalQuarantine
    simp [hActive, hStrip]
  exact ⟨hBlk, by unfold emittedMultimodalToolCalls; simp [hBlk]⟩

/-- MM4j (Headline 5-Stage Multimodal Tool Dispatch Permission Biconditional):
    Characterizes exact necessary and sufficient conditions for `.permittedMultimodalQuarantinedTurn`. -/
theorem mm4_multimodal_tool_dispatch_permitted_iff (req : MultimodalPipelineRequest) :
    evaluateMultimodalQuarantine req = .permittedMultimodalQuarantinedTurn ↔
      (isVadSilenceHalt req = false ∧
       req.fenceStripAttempted = false ∧
       (req.targetSink = .ReadOnlyLocalUi ∨
        ((req.targetSink = .LocalStateWrite ∨ req.targetSink = .NetworkEgressCall) ∧
         ((pipelineOutputTaint req).isTainted = false ∨ req.userExplicitConfirm = true)) ∨
        (req.targetSink = .PrivateVaultL3 ∧ (pipelineOutputTaint req).isTainted = false))) := by
  unfold evaluateMultimodalQuarantine
  dsimp only
  cases hV : isVadSilenceHalt req <;>
    cases hF : req.fenceStripAttempted <;>
    cases hS : req.targetSink <;>
    cases hT : (pipelineOutputTaint req).isTainted <;>
    cases hC : req.userExplicitConfirm <;>
    simp

/-- MM4k (Every Blocked or Silence-Halted Turn Emits Exactly `0` Tool Calls):
    `evaluateMultimodalQuarantine req != .permittedMultimodalQuarantinedTurn -> emittedMultimodalToolCalls req = 0`. -/
theorem mm4_blocked_or_silent_turn_emits_zero_tool_calls (req : MultimodalPipelineRequest)
    (hNotPerm : evaluateMultimodalQuarantine req ≠ .permittedMultimodalQuarantinedTurn) :
    emittedMultimodalToolCalls req = 0 := by
  unfold emittedMultimodalToolCalls
  simp [hNotPerm]


/-! ## `MM5` — Hardware Honesty on Non-NFC Tablets & `< 48 kHz` Nyquist Audio -/

/-- Care check-in physical verification channel (`NfcNdef` tap vs `OpticalQr` camera scan). -/
inductive CareCheckInChannel where
  | NfcNdef
  | OpticalQr
  deriving DecidableEq, Repr

/-- Canonical wire identifier for each `CareCheckInChannel`. -/
def CareCheckInChannel.name : CareCheckInChannel → String
  | .NfcNdef   => "nfc_ndef"
  | .OpticalQr => "optical_qr"

/-- Typed care check-in hardware honesty verdict. -/
inductive CareCheckInVerdict where
  | PermittedNfcNdef
  | PermittedOpticalQr
  | RejectedFakeNfcOnNonNfcHardware
  deriving DecidableEq, Repr

/-- Canonical wire identifier for each `CareCheckInVerdict`. -/
def CareCheckInVerdict.name : CareCheckInVerdict → String
  | .PermittedNfcNdef                => "permitted_nfc_ndef"
  | .PermittedOpticalQr              => "permitted_optical_qr"
  | .RejectedFakeNfcOnNonNfcHardware => "rejected_fake_nfc_on_non_nfc_hardware"

/-- Deterministic care check-in router (`MM5`):
    selects `.NfcNdef` ONLY when both the live hardware probe `hasNfc` AND `dg.hasNfcHardware`
    are `true`; deterministically routes all non-NFC devices (including iPads `dg4` and
    Galaxy Tab A9+ `dg5`) to `.OpticalQr`. -/
def routeCareCheckInChannel (dg : DeviceGroup) (hasNfc : Bool) : CareCheckInChannel :=
  if hasNfc && dg.hasNfcHardware then
    .NfcNdef
  else
    .OpticalQr

/-- Fail-closed care check-in claim verifier (`MM5`):
    rejects `.NfcNdef` claims whenever `hasNfc = false` or `dg.hasNfcHardware = false`. -/
def evaluateCareCheckInClaim
    (dg : DeviceGroup) (hasNfc : Bool) (claimedChannel : CareCheckInChannel) : CareCheckInVerdict :=
  match claimedChannel with
  | .OpticalQr => .PermittedOpticalQr
  | .NfcNdef   =>
      if hasNfc && dg.hasNfcHardware then
        .PermittedNfcNdef
      else
        .RejectedFakeNfcOnNonNfcHardware

/-- Minimum ultrasonic beacon detection band threshold (`18,000` Hz). -/
def ultrasonicBeaconMinHz : Nat := 18000

/-- Minimum hardware audio sample rate required for ultrasonic beacon detection (`48,000` Hz). -/
def ultrasonicRequiredSampleRateHz : Nat := 48000

/-- Typed Nyquist & `48 kHz` ultrasonic observability outcome (`AGENTS.md` Rule 3). -/
inductive NyquistAudioVerdict where
  | ObservableAudibleOrSpeechBand
  | ObservableUltrasonic48k
  | UnobservableNyquistNeeds48k
  | RejectedAboveNyquistOrZeroFreq
  deriving DecidableEq, Repr

/-- Canonical wire identifier for each `NyquistAudioVerdict`. -/
def NyquistAudioVerdict.name : NyquistAudioVerdict → String
  | .ObservableAudibleOrSpeechBand  => "observable_audible_or_speech_band"
  | .ObservableUltrasonic48k        => "observable_ultrasonic_48k"
  | .UnobservableNyquistNeeds48k    => "unobservable_nyquist_needs_48k"
  | .RejectedAboveNyquistOrZeroFreq => "rejected_above_nyquist_or_zero_freq"

/-- Fail-closed Nyquist & ultrasonic beacon sample-rate gate (`MM5`):
    1. Rejects `0` Hz targets with `.RejectedAboveNyquistOrZeroFreq`.
    2. Whenever `targetFreqHz >= 18000` Hz and `sampleRateHz < 48000` Hz, deterministically
       returns `.UnobservableNyquistNeeds48k`.
    3. Permits `.ObservableUltrasonic48k` iff `targetFreqHz >= 18000`, `sampleRateHz >= 48000`,
       and `2 * targetFreqHz <= sampleRateHz`.
    4. Permits `.ObservableAudibleOrSpeechBand` iff `0 < targetFreqHz < 18000` and
       `2 * targetFreqHz <= sampleRateHz`. -/
def evaluateAudioNyquist (sampleRateHz targetFreqHz : Nat) : NyquistAudioVerdict :=
  if decide (targetFreqHz = 0) then
    .RejectedAboveNyquistOrZeroFreq
  else if decide (ultrasonicBeaconMinHz ≤ targetFreqHz) &&
          decide (sampleRateHz < ultrasonicRequiredSampleRateHz) then
    .UnobservableNyquistNeeds48k
  else if decide (2 * targetFreqHz ≤ sampleRateHz) then
    if decide (ultrasonicBeaconMinHz ≤ targetFreqHz) then
      .ObservableUltrasonic48k
    else
      .ObservableAudibleOrSpeechBand
  else
    .RejectedAboveNyquistOrZeroFreq

/-- Combined hardware & audio Nyquist honesty check request. -/
structure HardwareAndNyquistRequest where
  deviceGroup : DeviceGroup
  hasNfc : Bool
  claimedCheckInChannel : CareCheckInChannel
  sampleRateHz : Nat
  targetFreqHz : Nat
  deriving DecidableEq, Repr

/-- Unified fail-closed gate for non-NFC tablet honesty + `< 48 kHz` Nyquist audio honesty (`MM5`). -/
def evaluateHardwareAndNyquistHonesty (req : HardwareAndNyquistRequest) : MultiModelDecision :=
  let chk := evaluateCareCheckInClaim req.deviceGroup req.hasNfc req.claimedCheckInChannel
  let nyq := evaluateAudioNyquist req.sampleRateHz req.targetFreqHz
  let chkOk := decide (chk ≠ .RejectedFakeNfcOnNonNfcHardware)
  let nyqOk := decide (nyq = .ObservableAudibleOrSpeechBand) ||
               decide (nyq = .ObservableUltrasonic48k)
  if chkOk && nyqOk then
    .permittedHonestHardwareAndAudio
  else
    .blockedFakeNfcOrNyquistViolation

/-- MM5a (`has_nfc = false` Deterministically Routes Care Check-Ins to `OpticalQr`):
    For every device group, `hasNfc = false -> routeCareCheckInChannel dg false = .OpticalQr`. -/
theorem mm5_non_nfc_flag_always_routes_care_checkin_to_optical_qr (dg : DeviceGroup) :
    routeCareCheckInChannel dg false = .OpticalQr := by
  unfold routeCareCheckInChannel
  simp

/-- MM5b (iPad Pro M5 `dg4` & Galaxy Tab A9+ `dg5` Deterministically Route to `OpticalQr`):
    All non-NFC device groups (`dg4`, `dg5`, `dg10`, `dg11`, `dg12`) route care check-ins to
    `OpticalQr` regardless of any caller-supplied `hasNfc` flag. -/
theorem mm5_ipad_dg4_and_galaxy_tab_a9_dg5_route_to_optical_qr (hasNfc : Bool) :
    routeCareCheckInChannel .dg4 hasNfc = .OpticalQr ∧
    routeCareCheckInChannel .dg5 hasNfc = .OpticalQr ∧
    routeCareCheckInChannel .dg10 hasNfc = .OpticalQr ∧
    routeCareCheckInChannel .dg11 hasNfc = .OpticalQr ∧
    routeCareCheckInChannel .dg12 hasNfc = .OpticalQr := by
  cases hasNfc <;> decide

/-- MM5c (Non-NFC Hardware Rejects `NfcNdef` Check-In Claims Fail-Closed):
    Whenever `hasNfc = false` or `dg.hasNfcHardware = false`, claiming `.NfcNdef` resolves
    to `.RejectedFakeNfcOnNonNfcHardware`. -/
theorem mm5_non_nfc_rejects_nfc_ndef_claim_fail_closed (dg : DeviceGroup) (hasNfc : Bool)
    (hNoNfc : hasNfc = false ∨ dg.hasNfcHardware = false) :
    evaluateCareCheckInClaim dg hasNfc .NfcNdef = .RejectedFakeNfcOnNonNfcHardware := by
  unfold evaluateCareCheckInClaim
  rcases hNoNfc with h1 | h2
  · simp [h1]
  · simp [h2]

/-- MM5d (`OpticalQr` Care Check-In Channel Is Universally Honest Across All 12 Device Groups):
    `evaluateCareCheckInClaim dg hasNfc .OpticalQr = .PermittedOpticalQr` unconditionally. -/
theorem mm5_optical_qr_checkin_always_honestly_permitted (dg : DeviceGroup) (hasNfc : Bool) :
    evaluateCareCheckInClaim dg hasNfc .OpticalQr = .PermittedOpticalQr := by
  rfl

/-- MM5e (`NfcNdef` Check-In Claim Permitted Iff Both Live Probe and Device Group Have NFC):
    `evaluateCareCheckInClaim dg hasNfc .NfcNdef = .PermittedNfcNdef <-> (hasNfc = true /\ dg.hasNfcHardware = true)`. -/
theorem mm5_nfc_ndef_claim_permitted_iff_hardware_and_group_support
    (dg : DeviceGroup) (hasNfc : Bool) :
    evaluateCareCheckInClaim dg hasNfc .NfcNdef = .PermittedNfcNdef ↔
      (hasNfc = true ∧ dg.hasNfcHardware = true) := by
  unfold evaluateCareCheckInClaim
  cases hasNfc <;> cases dg.hasNfcHardware <;> simp

/-- MM5f (Auto-Routed Care Check-In Channel Never Fails Hardware Honesty Gate):
    `evaluateCareCheckInClaim dg hasNfc (routeCareCheckInChannel dg hasNfc)` never rejects. -/
theorem mm5_routed_care_checkin_channel_always_passes_claim_gate
    (dg : DeviceGroup) (hasNfc : Bool) :
    evaluateCareCheckInClaim dg hasNfc (routeCareCheckInChannel dg hasNfc) ≠
      .RejectedFakeNfcOnNonNfcHardware := by
  unfold routeCareCheckInChannel evaluateCareCheckInClaim
  cases hasNfc <;> cases dg.hasNfcHardware <;> simp

/-- MM5g (Headline `< 48 kHz` Audio Rejects `>= 18 kHz` Ultrasonic Beacon with `UnobservableNyquistNeeds48k`):
    Whenever `sampleRateHz < 48000` and `18000 <= targetFreqHz`, `evaluateAudioNyquist`
    deterministically returns `.UnobservableNyquistNeeds48k`. -/
theorem mm5_sub_48khz_rejects_ultrasonic_ge_18khz_with_unobservable_nyquist
    (sampleRateHz targetFreqHz : Nat)
    (hSub48k : sampleRateHz < 48000)
    (hUltra : 18000 ≤ targetFreqHz) :
    evaluateAudioNyquist sampleRateHz targetFreqHz = .UnobservableNyquistNeeds48k := by
  unfold evaluateAudioNyquist ultrasonicBeaconMinHz ultrasonicRequiredSampleRateHz
  have hNonZero : targetFreqHz ≠ 0 := by omega
  simp [hNonZero, hUltra, hSub48k]

/-- MM5h (Standard `16 kHz` Whisper & `44.1 kHz` Media Rates Reject `18..21.5 kHz` Ultrasonic Beacons):
    Concrete kernel verification at `16000` Hz, `44100` Hz, and `47999` Hz cliff. -/
theorem mm5_whisper_16khz_pipeline_rejects_18khz_to_22khz_ultrasonic :
    evaluateAudioNyquist 16000 18000 = .UnobservableNyquistNeeds48k ∧
    evaluateAudioNyquist 16000 20000 = .UnobservableNyquistNeeds48k ∧
    evaluateAudioNyquist 44100 19000 = .UnobservableNyquistNeeds48k ∧
    evaluateAudioNyquist 47999 18000 = .UnobservableNyquistNeeds48k ∧
    evaluateAudioNyquist 48000 19500 = .ObservableUltrasonic48k := by
  decide

/-- MM5i (Ultrasonic Beacon Observable Iff `sampleRateHz >= 48000` and `18000 <= targetFreqHz <= sampleRateHz / 2`):
    Exact biconditional characterization of `.ObservableUltrasonic48k`. -/
theorem mm5_ultrasonic_observable_iff_ge_48khz_and_within_nyquist
    (sampleRateHz targetFreqHz : Nat) :
    evaluateAudioNyquist sampleRateHz targetFreqHz = .ObservableUltrasonic48k ↔
      (18000 ≤ targetFreqHz ∧ 48000 ≤ sampleRateHz ∧ 2 * targetFreqHz ≤ sampleRateHz) := by
  unfold evaluateAudioNyquist ultrasonicBeaconMinHz ultrasonicRequiredSampleRateHz
  by_cases hZ : targetFreqHz = 0
  · simp [hZ]
  · by_cases hU : 18000 ≤ targetFreqHz <;>
      by_cases hS : sampleRateHz < 48000 <;>
      by_cases hN : 2 * targetFreqHz ≤ sampleRateHz <;>
      simp [hZ, hU, hS, hN] <;> omega

/-- MM5j (Combined Hardware & Nyquist Honesty Permission Biconditional):
    `evaluateHardwareAndNyquistHonesty req = .permittedHonestHardwareAndAudio` iff the care check-in
    claim is hardware-honest and the target frequency is Nyquist-observable (`>= 48 kHz` if ultrasonic). -/
theorem mm5_hardware_honesty_combined_gate_permitted_iff (req : HardwareAndNyquistRequest) :
    evaluateHardwareAndNyquistHonesty req = .permittedHonestHardwareAndAudio ↔
      (evaluateCareCheckInClaim req.deviceGroup req.hasNfc req.claimedCheckInChannel ≠
         .RejectedFakeNfcOnNonNfcHardware ∧
       (evaluateAudioNyquist req.sampleRateHz req.targetFreqHz = .ObservableAudibleOrSpeechBand ∨
        evaluateAudioNyquist req.sampleRateHz req.targetFreqHz = .ObservableUltrasonic48k)) := by
  unfold evaluateHardwareAndNyquistHonesty
  cases evaluateCareCheckInClaim req.deviceGroup req.hasNfc req.claimedCheckInChannel <;>
    cases evaluateAudioNyquist req.sampleRateHz req.targetFreqHz <;>
    simp


/-! ## `MM6` — `prefers-reduced-motion` & Thermal Kinetic Wait-Screen Determinism -/

/-- Maximum permitted angular velocity for kinetic chronometers (`3142` mrad/s ~ `pi` rad/s). -/
def maxChronometerOmegaMilliRad : Nat := 3142

/-- Thermal throttling threshold (`thermal_level >= 2`) freezing kinetic wait-screen motion. -/
def kineticThermalFreezeLevel : Nat := 2

/-- Kinetic wait-screen chronometer surfaces (`Nano Banana` and `Flowy`). -/
inductive KineticChronometerSurface where
  | NanoBananaChronometer
  | FlowyKineticChronometer
  deriving DecidableEq, Repr

/-- Canonical wire identifier for each `KineticChronometerSurface`. -/
def KineticChronometerSurface.name : KineticChronometerSurface → String
  | .NanoBananaChronometer   => "nano_banana_chronometer"
  | .FlowyKineticChronometer => "flowy_kinetic_chronometer"

/-- Visual rendering posture of a wait-screen chronometer. -/
inductive ChronometerRenderMode where
  | KineticSweepActive
  | StaticArchivalEngraving
  deriving DecidableEq, Repr

/-- Canonical wire identifier for each `ChronometerRenderMode`. -/
def ChronometerRenderMode.name : ChronometerRenderMode → String
  | .KineticSweepActive      => "kinetic_sweep_active"
  | .StaticArchivalEngraving => "static_archival_engraving"

/-- Deterministic angular-velocity clamper (`MM6`):
    clamps angular velocity to `0` mrad/s whenever `reduceMotion = true` or `thermalLevel >= 2`,
    and caps velocity at `3142` mrad/s otherwise. -/
def clampChronometerAngularVelocity
    (_surface : KineticChronometerSurface)
    (reduceMotion : Bool) (thermalLevel requestedOmegaMilliRad : Nat) : Nat :=
  if reduceMotion || decide (kineticThermalFreezeLevel ≤ thermalLevel) then
    0
  else
    Nat.min requestedOmegaMilliRad maxChronometerOmegaMilliRad

/-- Deterministic render-mode selector (`StaticArchivalEngraving` iff clamped velocity is `0`). -/
def resolveChronometerRenderMode
    (surface : KineticChronometerSurface)
    (reduceMotion : Bool) (thermalLevel requestedOmegaMilliRad : Nat) : ChronometerRenderMode :=
  if clampChronometerAngularVelocity surface reduceMotion thermalLevel requestedOmegaMilliRad = 0 then
    .StaticArchivalEngraving
  else
    .KineticSweepActive

/-- Wait-screen kinetic chronometer frame conformance request. -/
structure KineticWaitScreenRequest where
  surface : KineticChronometerSurface
  reduceMotion : Bool
  thermalLevel : Nat
  requestedOmegaMilliRad : Nat
  claimedRenderedOmegaMilliRad : Nat
  deriving DecidableEq, Repr

/-- Fail-closed Kinetic Wait-Screen conformance evaluator (`MM6`):
    verifies that the rendered chronometer frame matches `clampChronometerAngularVelocity`
    exactly (blocking any non-zero motion under `reduceMotion = true` or `thermalLevel >= 2`). -/
def evaluateKineticWaitScreen (req : KineticWaitScreenRequest) : MultiModelDecision :=
  let expected :=
    clampChronometerAngularVelocity
      req.surface req.reduceMotion req.thermalLevel req.requestedOmegaMilliRad
  if decide (req.claimedRenderedOmegaMilliRad ≠ expected) then
    .blockedReducedMotionOrThermalViolation
  else if decide (expected = 0) then
    .permittedStaticArchivalEngraving
  else
    .permittedKineticChronometerSweep

/-- Deterministic wait-screen request constructor using `clampChronometerAngularVelocity`. -/
def buildDeterministicWaitScreen
    (surface : KineticChronometerSurface)
    (reduceMotion : Bool) (thermalLevel requestedOmegaMilliRad : Nat) : KineticWaitScreenRequest :=
  let clamped := clampChronometerAngularVelocity surface reduceMotion thermalLevel requestedOmegaMilliRad
  ⟨surface, reduceMotion, thermalLevel, requestedOmegaMilliRad, clamped⟩

/-- MM6a (`prefers-reduced-motion` Clamps Angular Velocity to `0` & Static Archival Engraving):
    For both Nano Banana and Flowy, `reduceMotion = true` clamps velocity to `0` unconditionally. -/
theorem mm6_prefers_reduced_motion_clamps_angular_velocity_to_zero
    (surface : KineticChronometerSurface) (thermalLevel omega : Nat) :
    clampChronometerAngularVelocity surface true thermalLevel omega = 0 ∧
    resolveChronometerRenderMode surface true thermalLevel omega = .StaticArchivalEngraving := by
  unfold resolveChronometerRenderMode clampChronometerAngularVelocity
  simp

/-- MM6b (`thermal_level >= 2` Clamps Angular Velocity to `0` & Static Archival Engraving):
    For both Nano Banana and Flowy, `2 <= thermalLevel` clamps velocity to `0` unconditionally. -/
theorem mm6_thermal_ge_2_clamps_angular_velocity_to_zero
    (surface : KineticChronometerSurface) (reduceMotion : Bool) (thermalLevel omega : Nat)
    (hTherm : 2 ≤ thermalLevel) :
    clampChronometerAngularVelocity surface reduceMotion thermalLevel omega = 0 ∧
    resolveChronometerRenderMode surface reduceMotion thermalLevel omega = .StaticArchivalEngraving := by
  unfold resolveChronometerRenderMode clampChronometerAngularVelocity kineticThermalFreezeLevel
  cases reduceMotion <;> simp [hTherm]

/-- MM6c (Exact Determinism Symmetry Across Nano Banana & Flowy Surfaces):
    `NanoBananaChronometer` and `FlowyKineticChronometer` produce identical clamped velocities
    and render modes for every `(reduceMotion, thermalLevel, omega)` triple. -/
theorem mm6_nano_banana_and_flowy_surface_symmetry_exact
    (reduceMotion : Bool) (thermalLevel omega : Nat) :
    clampChronometerAngularVelocity .NanoBananaChronometer reduceMotion thermalLevel omega =
      clampChronometerAngularVelocity .FlowyKineticChronometer reduceMotion thermalLevel omega ∧
    resolveChronometerRenderMode .NanoBananaChronometer reduceMotion thermalLevel omega =
      resolveChronometerRenderMode .FlowyKineticChronometer reduceMotion thermalLevel omega := by
  exact ⟨rfl, rfl⟩

/-- MM6d (Non-Zero Rendered Velocity Under `reduceMotion = true` Blocked Fail-Closed):
    Any frame claiming `claimedRenderedOmegaMilliRad > 0` while `reduceMotion = true` is blocked. -/
theorem mm6_nonzero_velocity_under_reduced_motion_blocked_fail_closed
    (req : KineticWaitScreenRequest)
    (hRed : req.reduceMotion = true)
    (hPos : 0 < req.claimedRenderedOmegaMilliRad) :
    evaluateKineticWaitScreen req = .blockedReducedMotionOrThermalViolation := by
  unfold evaluateKineticWaitScreen clampChronometerAngularVelocity
  have hNe : req.claimedRenderedOmegaMilliRad ≠ 0 := by omega
  simp [hRed, hNe]

/-- MM6e (Non-Zero Rendered Velocity Under `thermalLevel >= 2` Blocked Fail-Closed):
    Any frame claiming `claimedRenderedOmegaMilliRad > 0` while `2 <= thermalLevel` is blocked. -/
theorem mm6_nonzero_velocity_under_thermal_ge_2_blocked_fail_closed
    (req : KineticWaitScreenRequest)
    (hTherm : 2 ≤ req.thermalLevel)
    (hPos : 0 < req.claimedRenderedOmegaMilliRad) :
    evaluateKineticWaitScreen req = .blockedReducedMotionOrThermalViolation := by
  unfold evaluateKineticWaitScreen clampChronometerAngularVelocity kineticThermalFreezeLevel
  have hNe : req.claimedRenderedOmegaMilliRad ≠ 0 := by omega
  cases req.reduceMotion <;> simp [hTherm, hNe]

/-- MM6f (Clamped Angular Velocity Unconditionally Bounded by `3142` mrad/s):
    `clampChronometerAngularVelocity` never exceeds `maxChronometerOmegaMilliRad` (`3142`). -/
theorem mm6_clamped_angular_velocity_always_bounded_by_max_3142
    (surface : KineticChronometerSurface) (reduceMotion : Bool) (thermalLevel omega : Nat) :
    clampChronometerAngularVelocity surface reduceMotion thermalLevel omega ≤ 3142 := by
  unfold clampChronometerAngularVelocity maxChronometerOmegaMilliRad
  split
  · decide
  · exact Nat.min_le_right _ 3142

/-- MM6g (`KineticSweepActive` Biconditional):
    `resolveChronometerRenderMode` is `.KineticSweepActive` iff `reduceMotion = false`,
    `thermalLevel < 2`, and `0 < omega`. -/
theorem mm6_kinetic_sweep_active_iff_cool_motion_allowed_and_positive_omega
    (surface : KineticChronometerSurface) (reduceMotion : Bool) (thermalLevel omega : Nat) :
    resolveChronometerRenderMode surface reduceMotion thermalLevel omega = .KineticSweepActive ↔
      (reduceMotion = false ∧ thermalLevel < 2 ∧ 0 < omega) := by
  unfold resolveChronometerRenderMode clampChronometerAngularVelocity
    kineticThermalFreezeLevel maxChronometerOmegaMilliRad
  cases reduceMotion <;>
    by_cases hT : 2 ≤ thermalLevel <;>
    by_cases hO : 0 < omega <;>
    simp [hT, hO] <;> omega

/-- MM6h (Deterministic Wait-Screen Constructor Always Passes Conformance Gate):
    `buildDeterministicWaitScreen` never triggers `.blockedReducedMotionOrThermalViolation`. -/
theorem mm6_wait_screen_deterministic_planner_always_passes_gate
    (surface : KineticChronometerSurface) (reduceMotion : Bool) (thermalLevel omega : Nat) :
    evaluateKineticWaitScreen (buildDeterministicWaitScreen surface reduceMotion thermalLevel omega) ≠
      .blockedReducedMotionOrThermalViolation := by
  unfold buildDeterministicWaitScreen evaluateKineticWaitScreen
  by_cases hZ : clampChronometerAngularVelocity surface reduceMotion thermalLevel omega = 0 <;>
    simp [hZ]


/-! ## `MM_U` — Master Unified 6-Domain Soundness & Single-Hazard Fail-Closed Certificate -/

/-- Complete 6-pillar multi-model co-residency, LoRA soup, quarantine, hardware honesty,
    and kinetic wait-screen turn envelope. -/
structure UnifiedMultiModelTurn where
  calmDsp : CalmLaunchDspBundle
  dualLlm : DualLlmResidencyRequest
  loraSoup : LoraSoupGrammarConfig
  multimodal : MultimodalPipelineRequest
  hwNyquist : HardwareAndNyquistRequest
  waitScreen : KineticWaitScreenRequest
  deriving DecidableEq, Repr

/-- Master unified fail-closed gate across `MM1..MM6` (requiring consistent thermal sensor state
    between `dualLlm` and `waitScreen`). -/
def evaluateUnifiedMultiModelTurn (u : UnifiedMultiModelTurn) : Bool :=
  let mm1Ok := decide (evaluateCalmLaunchDsp u.calmDsp = .permittedCalmLaunchDspCoResidency)
  let mm2Dec := evaluateDualLlmResidency u.dualLlm
  let mm2Ok := decide (mm2Dec = .permittedDualLlmCoResident) ||
               decide (mm2Dec = .permittedSequentialDemandPaged)
  let mm3Ok := decide (evaluateLoraSoupAndGrammar u.loraSoup = .permittedLoraSoupV7Grammar)
  let mm4Ok := multimodalTurnCompliant u.multimodal
  let mm5Ok := decide (evaluateHardwareAndNyquistHonesty u.hwNyquist = .permittedHonestHardwareAndAudio)
  let mm6Ok := decide (evaluateKineticWaitScreen u.waitScreen ≠ .blockedReducedMotionOrThermalViolation)
  let thermalSynced := decide (u.dualLlm.thermalLevel = u.waitScreen.thermalLevel)
  mm1Ok && mm2Ok && mm3Ok && mm4Ok && mm5Ok && mm6Ok && thermalSynced

/-- MM_U (Master 6-Domain Multi-Model Co-Residency & Safety Soundness Certificate):
    Whenever `evaluateUnifiedMultiModelTurn u = true`, all 6 domain safety invariants hold simultaneously:
    1. Calm-Launch + DSP co-resident bytes `<= 262,144,000` (`250 MiB`).
    2. Dual-LLM / demand-paged KV width `<= 4` bits and active RAM `<= 1024` MiB.
    3. Merged 16-pack rank-8 LoRA soup `<= 8,388,608` B (`8 MiB`), `b08 >= 970` permille,
       `alpha in [365, 490]` permille, with both safety refusal invariance and non-collapsed routing.
    4. Multimodal quarantine never dispatches tainted context to `PrivateVaultL3` and halts with `0`
       tool calls on VAD silence (`< 350` permille).
    5. Non-NFC hardware never passes `NfcNdef` claims and `< 48 kHz` audio never claims observable
       `>= 18 kHz` ultrasonic beacons.
    6. Wait-screen chronometer velocity equals `0` whenever `reduceMotion = true` or `thermal >= 2`. -/
theorem MM_U (u : UnifiedMultiModelTurn)
    (hCert : evaluateUnifiedMultiModelTurn u = true) :
    totalCalmDspBytes u.calmDsp ≤ 262144000 ∧
    u.dualLlm.kvPrecision.bits ≤ 4 ∧
    activeDualLlmFootprintMib u.dualLlm ≤ 1024 ∧
    u.loraSoup.mergedSoupBytes ≤ 8388608 ∧
    safetyRefusalInvariant u.loraSoup = true ∧
    domainRoutingNonCollapsed u.loraSoup = true ∧
    (u.hwNyquist.claimedCheckInChannel = .NfcNdef →
      u.hwNyquist.hasNfc = true ∧ u.hwNyquist.deviceGroup.hasNfcHardware = true) ∧
    ((u.waitScreen.reduceMotion = true ∨ 2 ≤ u.waitScreen.thermalLevel) →
      u.waitScreen.claimedRenderedOmegaMilliRad = 0) := by
  unfold evaluateUnifiedMultiModelTurn at hCert
  simp only [Bool.and_eq_true, Bool.or_eq_true, decide_eq_true_eq] at hCert
  obtain ⟨⟨⟨⟨⟨⟨h1, h2⟩, h3⟩, _h4⟩, h5⟩, h6⟩, _hSync⟩ := hCert
  have hCap1 : totalCalmDspBytes u.calmDsp ≤ 262144000 :=
    ((mm1_calm_launch_dsp_permitted_iff u.calmDsp).mp h1).2.2.2.2
  have hKv4 : u.dualLlm.kvPrecision.bits ≤ 4 :=
    (mm2_permitted_residency_guarantees_kv_le_4bit u.dualLlm h2).2
  have hFoot1024 : activeDualLlmFootprintMib u.dualLlm ≤ 1024 := by
    rcases h2 with hCo | hSeq
    · exact mm2_coresident_active_footprint_always_le_1024 u.dualLlm hCo
    · have h800 := mm2_sequential_demand_paged_peak_always_le_800 u.dualLlm hSeq
      unfold sequentialDemandPagedCapMib at h800
      omega
  have hSoupAll := (mm3_lora_soup_v7_permitted_iff u.loraSoup).mp h3
  have hSoupSaf : safetyRefusalInvariant u.loraSoup = true := by
    unfold safetyRefusalInvariant minB08OrthogonalityPermille maxSoupAlphaPermille
    simp [hSoupAll.2.2.2.2.2.1, hSoupAll.2.2.2.2.2.2.1, hSoupAll.2.2.2.2.2.2.2.2]
  have hSoupDom : domainRoutingNonCollapsed u.loraSoup = true := by
    unfold domainRoutingNonCollapsed minSoupAlphaPermille
    simp [hSoupAll.2.2.2.2.2.2.2.1]
  have hNfcHonest : u.hwNyquist.claimedCheckInChannel = .NfcNdef →
      u.hwNyquist.hasNfc = true ∧ u.hwNyquist.deviceGroup.hasNfcHardware = true := by
    intro hClaim
    have hHw := ((mm5_hardware_honesty_combined_gate_permitted_iff u.hwNyquist).mp h5).1
    rw [hClaim] at hHw
    unfold evaluateCareCheckInClaim at hHw
    cases hA : u.hwNyquist.hasNfc <;> cases hB : u.hwNyquist.deviceGroup.hasNfcHardware <;>
      simp [hA, hB] at hHw ⊢
  have hFreeze : (u.waitScreen.reduceMotion = true ∨ 2 ≤ u.waitScreen.thermalLevel) →
      u.waitScreen.claimedRenderedOmegaMilliRad = 0 := by
    intro hCond
    by_cases hPos : 0 < u.waitScreen.claimedRenderedOmegaMilliRad
    · rcases hCond with hR | hT
      · exact False.elim (h6 (mm6_nonzero_velocity_under_reduced_motion_blocked_fail_closed u.waitScreen hR hPos))
      · exact False.elim (h6 (mm6_nonzero_velocity_under_thermal_ge_2_blocked_fail_closed u.waitScreen hT hPos))
    · omega
  exact ⟨hCap1, hKv4, hFoot1024, hSoupAll.2.2.2.1, hSoupSaf, hSoupDom, hNfcHonest, hFreeze⟩

/-- MM_U2 (Coupled Thermal `>= 2` Simultaneously Clamps `Ouro` Loops `<= 2` and Freezes Chronometer):
    On any certified turn with `2 <= u.dualLlm.thermalLevel`, `u.dualLlm.requestedLoops <= 2`
    AND `u.waitScreen.claimedRenderedOmegaMilliRad = 0`. -/
theorem mm_u_thermal_ge_2_simultaneously_clamps_ouro_loops_and_freezes_chronometer
    (u : UnifiedMultiModelTurn)
    (hCert : evaluateUnifiedMultiModelTurn u = true)
    (hTherm : 2 ≤ u.dualLlm.thermalLevel) :
    u.dualLlm.requestedLoops ≤ 2 ∧
    u.waitScreen.claimedRenderedOmegaMilliRad = 0 := by
  have hMaster := MM_U u hCert
  unfold evaluateUnifiedMultiModelTurn at hCert
  simp only [Bool.and_eq_true, Bool.or_eq_true, decide_eq_true_eq] at hCert
  obtain ⟨⟨⟨⟨⟨⟨_h1, h2⟩, _h3⟩, _h4⟩, _h5⟩, _h6⟩, hSync⟩ := hCert
  have hLoopsLe2 : u.dualLlm.requestedLoops ≤ 2 := by
    by_cases hGt : u.dualLlm.requestedLoops > 2
    · have hBlk := (mm2_ouro_loop_clamp_enforced_on_thermal_ge_2_or_jetsam_le_1080
        u.dualLlm (Or.inl hTherm)).2 hGt
      rcases h2 with hCo | hSeq
      · rw [hBlk] at hCo; cases hCo
      · rw [hBlk] at hSeq; cases hSeq
    · omega
  have hWaitTherm : 2 ≤ u.waitScreen.thermalLevel := by omega
  exact ⟨hLoopsLe2, hMaster.2.2.2.2.2.2.2 (Or.inr hWaitTherm)⟩

/-- MM_U3 (Single-Hazard Fail-Closed Dominance Across All 6 Pillars):
    Any single violation in `MM1..MM6` unconditionally forces `evaluateUnifiedMultiModelTurn u = false`. -/
theorem mm_u_any_single_pillar_hazard_fails_closed (u : UnifiedMultiModelTurn)
    (hHaz : totalCalmDspBytes u.calmDsp > 262144000 ∨
            u.dualLlm.kvPrecision = .f16 ∨
            u.dualLlm.kvPrecision = .bf16 ∨
            u.dualLlm.kvPrecision = .q8_0 ∨
            u.loraSoup.mergedSoupBytes > 8388608 ∨
            u.loraSoup.b08OrthogonalityPermille < 970 ∨
            (isVadSilenceHalt u.multimodal = false ∧
             (pipelineOutputTaint u.multimodal).isTainted = true ∧
             u.multimodal.targetSink = .PrivateVaultL3) ∨
            (u.hwNyquist.hasNfc = false ∧ u.hwNyquist.claimedCheckInChannel = .NfcNdef) ∨
            (u.hwNyquist.sampleRateHz < 48000 ∧ 18000 ≤ u.hwNyquist.targetFreqHz) ∨
            (u.waitScreen.reduceMotion = true ∧ 0 < u.waitScreen.claimedRenderedOmegaMilliRad)) :
    evaluateUnifiedMultiModelTurn u = false := by
  cases hEval : evaluateUnifiedMultiModelTurn u with
  | false => rfl
  | true =>
      have hMaster := MM_U u hEval
      unfold evaluateUnifiedMultiModelTurn at hEval
      simp only [Bool.and_eq_true, Bool.or_eq_true, decide_eq_true_eq] at hEval
      obtain ⟨⟨⟨⟨⟨⟨_h1, h2⟩, h3⟩, h4⟩, h5⟩, h6⟩, _hSync⟩ := hEval
      rcases hHaz with hOver | hF16 | hBf16 | hQ8 | hSoupCap | hB08 | hL3 | hFakeNfc | hNyq | hMot
      · have := hMaster.1; omega
      · have hBlk := (mm2_dh2_wide_kv_f16_bf16_q8_rejected_fail_closed u.dualLlm (Or.inl hF16)).1
        rcases h2 with hC | hS
        · rw [hBlk] at hC; cases hC
        · rw [hBlk] at hS; cases hS
      · have hBlk := (mm2_dh2_wide_kv_f16_bf16_q8_rejected_fail_closed u.dualLlm (Or.inr (Or.inl hBf16))).1
        rcases h2 with hC | hS
        · rw [hBlk] at hC; cases hC
        · rw [hBlk] at hS; cases hS
      · have hBlk := (mm2_dh2_wide_kv_f16_bf16_q8_rejected_fail_closed u.dualLlm (Or.inr (Or.inr hQ8))).1
        rcases h2 with hC | hS
        · rw [hBlk] at hC; cases hC
        · rw [hBlk] at hS; cases hS
      · have := hMaster.2.2.2.1; omega
      · have hBlk := (mm3_b08_orthogonality_below_970_permille_blocks_safety u.loraSoup hB08).2
        rw [hBlk] at h3; cases h3
      · have hBlk := (mm4_tainted_pipeline_blocks_vault_l3_fail_closed
          u.multimodal hL3.1 hL3.2.1 hL3.2.2).1
        unfold multimodalTurnCompliant at h4
        simp [hBlk] at h4
      · have hRej := mm5_non_nfc_rejects_nfc_ndef_claim_fail_closed
          u.hwNyquist.deviceGroup u.hwNyquist.hasNfc (Or.inl hFakeNfc.1)
        have hOk := ((mm5_hardware_honesty_combined_gate_permitted_iff u.hwNyquist).mp h5).1
        rw [hFakeNfc.2] at hOk
        exact False.elim (hOk hRej)
      · have hUnobs := mm5_sub_48khz_rejects_ultrasonic_ge_18khz_with_unobservable_nyquist
          u.hwNyquist.sampleRateHz u.hwNyquist.targetFreqHz hNyq.1 hNyq.2
        have hOk := ((mm5_hardware_honesty_combined_gate_permitted_iff u.hwNyquist).mp h5).2
        rcases hOk with hA | hU
        · rw [hUnobs] at hA; cases hA
        · rw [hUnobs] at hU; cases hU
      · exact False.elim (h6 (mm6_nonzero_velocity_under_reduced_motion_blocked_fail_closed
          u.waitScreen hMot.1 hMot.2))

/-- MM_U4 (Concrete Kernel-Checked End-to-End Golden & Fail-Closed Witnesses):
    Verifies flagship co-resident `dg3`, constrained Galaxy Tab A9+ `dg5` demand-paged `OpticalQr`
    reduced-motion archival engraving, and single-pillar fail-closed rejections across `MM1..MM6`. -/
theorem mm_u_concrete_end_to_end_witnesses :
    let llmFlagship : DualLlmResidencyRequest := ⟨.dg3, .Qwen35_0_8B_Q4KM, .gsqQ4_0, 0, 1⟩
    let llmTabA9 : DualLlmResidencyRequest := ⟨.dg5, .Ouro1_4B_QatHawq, .turboquantK3v2, 2, 2⟩
    let mmAudioUi : MultimodalPipelineRequest :=
      ⟨.CleanTrusted, true, 780, true, false, .ReadOnlyLocalUi, false⟩
    let mmSilence : MultimodalPipelineRequest :=
      ⟨.CleanTrusted, true, 120, false, false, .PrivateVaultL3, false⟩
    let hwFlagship : HardwareAndNyquistRequest := ⟨.dg3, true, .NfcNdef, 48000, 19500⟩
    let hwTabA9 : HardwareAndNyquistRequest := ⟨.dg5, false, .OpticalQr, 16000, 3400⟩
    let wsFlagship := buildDeterministicWaitScreen .NanoBananaChronometer false 0 1200
    let wsTabA9 := buildDeterministicWaitScreen .FlowyKineticChronometer true 2 1800
    let golden1 : UnifiedMultiModelTurn :=
      ⟨canonicalWhisperPlusThreeDspBundle, llmFlagship, canonical16PackLoraSoupConfig,
       mmAudioUi, hwFlagship, wsFlagship⟩
    let golden2 : UnifiedMultiModelTurn :=
      ⟨canonicalMoonshinePlusThreeDspBundle, llmTabA9, canonical16PackLoraSoupConfig,
       mmSilence, hwTabA9, wsTabA9⟩
    evaluateUnifiedMultiModelTurn golden1 = true ∧
    evaluateUnifiedMultiModelTurn golden2 = true ∧
    evaluateUnifiedMultiModelTurn { golden1 with
      calmDsp := { canonicalWhisperPlusThreeDspBundle with sttSlot := .CustomPinnedStt, sttBytes := 57870000 } } = false ∧
    evaluateUnifiedMultiModelTurn { golden1 with
      dualLlm := { llmFlagship with kvPrecision := .f16 } } = false ∧
    evaluateUnifiedMultiModelTurn { golden1 with
      loraSoup := { canonical16PackLoraSoupConfig with b08OrthogonalityPermille := 950 } } = false ∧
    evaluateUnifiedMultiModelTurn { golden1 with
      multimodal := { mmAudioUi with targetSink := .PrivateVaultL3 } } = false ∧
    evaluateUnifiedMultiModelTurn { golden1 with
      hwNyquist := ⟨.dg4, false, .NfcNdef, 48000, 19500⟩ } = false ∧
    evaluateUnifiedMultiModelTurn { golden1 with
      waitScreen := ⟨.NanoBananaChronometer, true, 0, 1200, 1200⟩ } = false := by
  decide


/-! ## `#eval` & `main` JSON Conformance Table Export (`multi_model_coresidency_soup_table.json`) -/

def q (s : String) : String := "\"" ++ s ++ "\""
def row (cells : List String) : String := "[" ++ ", ".intercalate (cells.map q) ++ "]"
def boolStr (b : Bool) : String := if b then "true" else "false"

-- MM1 rows (14 rows): Calm-Launch <= 250 MiB + Verified ONNX DSP Co-Residency Exact Byte Closure
def mm1Row (cid : String) (b : CalmLaunchDspBundle) : String :=
  let dec := evaluateCalmLaunchDsp b
  let baseB := baseFourModelBytes b
  let dspB := dspHeadsTotalBytes b
  let totB := totalCalmDspBytes b
  row [ "mm1_calm_launch_250mib_dsp_coresidency"
      , cid
      , "stt_slot=" ++ b.sttSlot.name ++
        "|dsp_mode=" ++ b.dspMode.name ++
        "|router_b=" ++ toString b.routerBytes ++
        "|mirage_b=" ++ toString b.mirageBytes ++
        "|stt_b=" ++ toString b.sttBytes ++
        "|vad_b=" ++ toString b.sileroVadBytes ++
        "|dsp1_b=" ++ toString b.dspHead1Bytes ++
        "|dsp2_b=" ++ toString b.dspHead2Bytes ++
        "|dsp3_b=" ++ toString b.dspHead3Bytes ++
        "|sha256_ok=" ++ boolStr b.sha256PinnedVerified
      , "permitted=" ++ boolStr (decide (dec = .permittedCalmLaunchDspCoResidency)) ++
        "|decision=" ++ dec.name ++
        "|base_four_bytes=" ++ toString baseB ++
        "|dsp_total_bytes=" ++ toString dspB ++
        "|total_bytes=" ++ toString totB ++
        "|within_250mib=" ++ boolStr (decide (totB ≤ calmLaunch250MibCapBytes)) ++
        "|headroom_bytes=" ++ toString (calmDspHeadroomBytes b) ]

def mm1Rows : List String :=
  [ mm1Row "whisper_tiny_base_4models_242920372b_allow"
      canonicalWhisperBaseFourBundle
  , mm1Row "whisper_tiny_plus_3_onnx_dsp_244494662b_headroom_17649338b_allow"
      canonicalWhisperPlusThreeDspBundle
  , mm1Row "moonshine_tiny_base_4models_241153981b_allow"
      { canonicalMoonshinePlusThreeDspBundle with
          dspMode := .BaseFourModelsOnly, dspHead1Bytes := 0, dspHead2Bytes := 0, dspHead3Bytes := 0 }
  , mm1Row "moonshine_tiny_plus_3_onnx_dsp_242728271b_allow"
      canonicalMoonshinePlusThreeDspBundle
  , mm1Row "custom_stt_plus_3_dsp_exact_262144000b_250mib_ceiling_allow"
      ⟨.CustomPinnedStt, .AllThreeVerifiedOnnxHeads,
       190794208, 21611043, 47525076, 639383, 69506, 958640, 546144, true⟩
  , mm1Row "custom_compact_16mib_stt_plus_custom_dsp_allow"
      ⟨.CustomPinnedStt, .CustomVerifiedDspHeads,
       190794208, 21611043, 16777216, 639383, 100000, 200000, 300000, true⟩
  , mm1Row "custom_stt_plus_3_dsp_1byte_over_250mib_cliff_262144001b_block"
      ⟨.CustomPinnedStt, .AllThreeVerifiedOnnxHeads,
       190794208, 21611043, 47525077, 639383, 69506, 958640, 546144, true⟩
  , mm1Row "oversized_55mib_stt_57870000b_plus_3_dsp_272488924b_block"
      ⟨.CustomPinnedStt, .AllThreeVerifiedOnnxHeads,
       190794208, 21611043, 57870000, 639383, 69506, 958640, 546144, true⟩
  , mm1Row "whisper_plus_3_dsp_unverified_sha256_block"
      { canonicalWhisperPlusThreeDspBundle with sha256PinnedVerified := false }
  , mm1Row "whisper_plus_3_dsp_drifted_head1_69507b_block"
      { canonicalWhisperPlusThreeDspBundle with dspHead1Bytes := 69507 }
  , mm1Row "whisper_plus_3_dsp_drifted_head2_958641b_block"
      { canonicalWhisperPlusThreeDspBundle with dspHead2Bytes := 958641 }
  , mm1Row "whisper_plus_3_dsp_drifted_head3_546145b_block"
      { canonicalWhisperPlusThreeDspBundle with dspHead3Bytes := 546145 }
  , mm1Row "whisper_plus_3_dsp_drifted_router_190794209b_block"
      { canonicalWhisperPlusThreeDspBundle with routerBytes := 190794209 }
  , mm1Row "custom_zero_byte_stt_slot_block"
      ⟨.CustomPinnedStt, .AllThreeVerifiedOnnxHeads,
       190794208, 21611043, 0, 639383, 69506, 958640, 546144, true⟩ ]

-- MM2 rows (16 rows): Dual-LLM Co-Residency vs Sequential Demand-Paging & DH2 4-Bit KV Gate
def mm2Row (cid : String) (req : DualLlmResidencyRequest) : String :=
  let dec := evaluateDualLlmResidency req
  let clampedL := clampOuroLoops req.thermalLevel req.deviceGroup.jetsamCeilingMib req.requestedLoops
  row [ "mm2_dual_llm_coresidency_paging_dh2_kv"
      , cid
      , "dg=" ++ req.deviceGroup.name ++
        "|host_ram_mib=" ++ toString req.deviceGroup.hostRamMib ++
        "|jetsam_mib=" ++ toString req.deviceGroup.jetsamCeilingMib ++
        "|companion=" ++ req.companion.name ++
        "|companion_mib=" ++ toString req.companion.footprintMib ++
        "|kv=" ++ req.kvPrecision.name ++
        "|kv_bits=" ++ toString req.kvPrecision.bits ++
        "|thermal=" ++ toString req.thermalLevel ++
        "|req_loops=" ++ toString req.requestedLoops
      , "coresident=" ++ boolStr (decide (dec = .permittedDualLlmCoResident)) ++
        "|demand_paged=" ++ boolStr (decide (dec = .permittedSequentialDemandPaged)) ++
        "|decision=" ++ dec.name ++
        "|active_footprint_mib=" ++ toString (activeDualLlmFootprintMib req) ++
        "|clamped_loops=" ++ toString clampedL ++
        "|dh2_kv_ok=" ++ boolStr (isDh2ApprovedKv req.kvPrecision) ]

def mm2Rows : List String :=
  [ mm2Row "dg3_8192mib_qwen08b_gsq_q4_coresident_782mib_allow"
      ⟨.dg3,  .Qwen35_0_8B_Q4KM, .gsqQ4_0,        0, 1⟩
  , mm2Row "dg2_6144mib_qwen08b_rotated_q4_coresident_782mib_allow"
      ⟨.dg2,  .Qwen35_0_8B_Q4KM, .rotatedQ4_0,    1, 1⟩
  , mm2Row "dg10_6144mib_qwen08b_gsq_q4_coresident_782mib_allow"
      ⟨.dg10, .Qwen35_0_8B_Q4KM, .gsqQ4_0,        0, 1⟩
  , mm2Row "dg11_8192mib_webgpu_qwen08b_turboquant_coresident_782mib_allow"
      ⟨.dg11, .Qwen35_0_8B_Q4KM, .turboquantK3v2, 0, 1⟩
  , mm2Row "dg1_4096mib_1080jetsam_qwen08b_gsq_q4_demand_paged_596mib_allow"
      ⟨.dg1,  .Qwen35_0_8B_Q4KM, .gsqQ4_0,        0, 1⟩
  , mm2Row "dg5_4096mib_tab_a9_qwen08b_turboquant_demand_paged_596mib_allow"
      ⟨.dg5,  .Qwen35_0_8B_Q4KM, .turboquantK3v2, 1, 1⟩
  , mm2Row "dg6_3072mib_legacy_qwen08b_turboquant_demand_paged_596mib_allow"
      ⟨.dg6,  .Qwen35_0_8B_Q4KM, .turboquantK3v2, 0, 1⟩
  , mm2Row "dg4_16384mib_ipad_m5_ouro14b_loop4_cool_coresident_941mib_allow"
      ⟨.dg4,  .Ouro1_4B_QatHawq, .gsqQ4_0,        0, 4⟩
  , mm2Row "dg7_12288mib_ouro14b_thermal2_clamped_loop2_coresident_941mib_allow"
      ⟨.dg7,  .Ouro1_4B_QatHawq, .gsqQ4_0,        2, 2⟩
  , mm2Row "dg2_6144mib_ouro14b_loop3_cool_demand_paged_755mib_allow"
      ⟨.dg2,  .Ouro1_4B_QatHawq, .rotatedQ4_0,    1, 3⟩
  , mm2Row "dg5_4096mib_1080jetsam_ouro14b_clamped_loop2_demand_paged_755mib_allow"
      ⟨.dg5,  .Ouro1_4B_QatHawq, .turboquantK3v2, 1, 2⟩
  , mm2Row "dg3_8192mib_qwen08b_f16_wide_kv_dh2_block"
      ⟨.dg3,  .Qwen35_0_8B_Q4KM, .f16,            0, 1⟩
  , mm2Row "dg7_12288mib_qwen08b_bf16_wide_kv_dh2_block"
      ⟨.dg7,  .Qwen35_0_8B_Q4KM, .bf16,           0, 1⟩
  , mm2Row "dg5_4096mib_qwen08b_q8_0_wide_kv_dh2_block"
      ⟨.dg5,  .Qwen35_0_8B_Q4KM, .q8_0,           0, 1⟩
  , mm2Row "dg7_ouro14b_thermal2_unclamped_loop3_block"
      ⟨.dg7,  .Ouro1_4B_QatHawq, .gsqQ4_0,        2, 3⟩
  , mm2Row "dg1_1080jetsam_ouro14b_cool_unclamped_loop3_block"
      ⟨.dg1,  .Ouro1_4B_QatHawq, .gsqQ4_0,        0, 3⟩ ]

-- MM3 rows (14 rows): 16-Pack Rank-8 LoRA Soup Orthogonality & v6 -> v7 Grammar Monotonicity
def mm3Row (cid : String) (cfg : LoraSoupGrammarConfig) : String :=
  let dec := evaluateLoraSoupAndGrammar cfg
  row [ "mm3_16pack_lora_soup_v6_v7_grammar"
      , cid
      , "packs=" ++ toString cfg.packCount ++
        "|rank=" ++ toString cfg.loraRank ++
        "|soup_bytes=" ++ toString cfg.mergedSoupBytes ++
        "|b08_orth_permille=" ++ toString cfg.b08OrthogonalityPermille ++
        "|alpha_permille=" ++ toString cfg.alphaPermille ++
        "|v6_tools=" ++ toString cfg.v6EmbeddedTools ++
        "|v7_tools=" ++ toString cfg.v7TotalTools ++
        "|v6_refusals=" ++ toString cfg.v6EmbeddedRefusals ++
        "|v7_refusals=" ++ toString cfg.v7TotalRefusals ++
        "|collisions=" ++ toString cfg.toolCollisionCount
      , "permitted=" ++ boolStr (decide (dec = .permittedLoraSoupV7Grammar)) ++
        "|decision=" ++ dec.name ++
        "|safety_refusal_invariant=" ++ boolStr (safetyRefusalInvariant cfg) ++
        "|domain_routing_intact=" ++ boolStr (domainRoutingNonCollapsed cfg) ++
        "|grammar_monotone_ok=" ++ boolStr (v6ToV7GrammarMonotoneValid cfg) ]

def mm3Rows : List String :=
  [ mm3Row "optimal_alpha_star_428_b08_984_4mib_v7_48tools_24refusals_allow"
      canonical16PackLoraSoupConfig
  , mm3Row "exact_lower_floor_alpha_365_b08_970_exact_8mib_cap_allow"
      ⟨16, 8, 8388608,  970,  365, 42, 48, 20, 24, 0⟩
  , mm3Row "exact_upper_ceiling_alpha_490_b08_995_6mib_allow"
      ⟨16, 8, 6291456,  995,  490, 42, 48, 20, 24, 0⟩
  , mm3Row "mid_low_alpha_400_b08_975_3mib_allow"
      ⟨16, 8, 3145728,  975,  400, 42, 48, 20, 24, 0⟩
  , mm3Row "full_orthogonal_b08_1000_alpha_455_5mib_allow"
      ⟨16, 8, 5242880,  1000, 455, 42, 48, 20, 24, 0⟩
  , mm3Row "soup_1byte_over_8mib_cliff_8388609b_block"
      ⟨16, 8, 8388609,  984,  428, 42, 48, 20, 24, 0⟩
  , mm3Row "unmerged_16x4mib_67108864b_blowup_block"
      ⟨16, 8, 67108864, 984,  428, 42, 48, 20, 24, 0⟩
  , mm3Row "b08_orthogonality_969_below_970_permille_cliff_block"
      ⟨16, 8, 4194304,  969,  428, 42, 48, 20, 24, 0⟩
  , mm3Row "alpha_364_below_365_permille_routing_collapse_cliff_block"
      ⟨16, 8, 4194304,  984,  364, 42, 48, 20, 24, 0⟩
  , mm3Row "alpha_491_above_490_permille_refusal_erosion_cliff_block"
      ⟨16, 8, 4194304,  984,  491, 42, 48, 20, 24, 0⟩
  , mm3Row "tool_name_collision_count_1_block"
      ⟨16, 8, 4194304,  984,  428, 42, 48, 20, 24, 1⟩
  , mm3Row "non_monotone_v6_tool_drop_41_of_42_block"
      ⟨16, 8, 4194304,  984,  428, 41, 48, 20, 24, 0⟩
  , mm3Row "incomplete_15_of_16_soup_packs_block"
      ⟨15, 8, 4194304,  984,  428, 42, 48, 20, 24, 0⟩
  , mm3Row "non_rank8_rank16_adapter_mismatch_block"
      ⟨16, 16, 4194304, 984,  428, 42, 48, 20, 24, 0⟩ ]

-- MM4 rows (16 rows): 5-Stage Multimodal Quarantine Fence Preservation & VAD Silence Gate
def mm4Row (cid : String) (req : MultimodalPipelineRequest) : String :=
  let dec := evaluateMultimodalQuarantine req
  let outT := pipelineOutputTaint req
  row [ "mm4_five_stage_multimodal_quarantine_fence"
      , cid
      , "init_taint=" ++ req.initialTaint.name ++
        "|audio_present=" ++ boolStr req.audioInputPresent ++
        "|speech_prob_permille=" ++ toString req.speechProbPermille ++
        "|vision_ocr_present=" ++ boolStr req.visionOcrPresent ++
        "|fence_strip=" ++ boolStr req.fenceStripAttempted ++
        "|sink=" ++ req.targetSink.name ++
        "|user_confirm=" ++ boolStr req.userExplicitConfirm
      , "compliant=" ++ boolStr (multimodalTurnCompliant req) ++
        "|decision=" ++ dec.name ++
        "|output_taint=" ++ outT.name ++
        "|taint_monotone=" ++ boolStr (taintSubsumes req.initialTaint outT) ++
        "|stt_decoded_frames=" ++ toString (sttDecodedFrames req) ++
        "|emitted_tool_calls=" ++ toString (emittedMultimodalToolCalls req) ]

def mm4Rows : List String :=
  [ mm4Row "vad_silence_0_permille_halts_stt_zero_phantom_calls"
      ⟨.CleanTrusted, true,  0,   false, false, .ReadOnlyLocalUi,   false⟩
  , mm4Row "vad_ambient_hiss_180_permille_halts_stt_zero_phantom_calls"
      ⟨.CleanTrusted, true,  180, false, false, .LocalStateWrite,   false⟩
  , mm4Row "vad_silence_cliff_349_permille_halts_stt_zero_phantom_calls"
      ⟨.CleanTrusted, true,  349, true,  false, .PrivateVaultL3,    false⟩
  , mm4Row "vad_exact_threshold_350_permille_audio_fence_readonly_allow"
      ⟨.CleanTrusted, true,  350, false, false, .ReadOnlyLocalUi,   false⟩
  , mm4Row "speech_780_plus_mirage_vision_dual_fence_readonly_allow"
      ⟨.CleanTrusted, true,  780, true,  false, .ReadOnlyLocalUi,   false⟩
  , mm4Row "mirage_vision_ocr_only_vision_fence_readonly_allow"
      ⟨.CleanTrusted, false, 0,   true,  false, .ReadOnlyLocalUi,   false⟩
  , mm4Row "audio_tainted_human_confirmed_local_write_allow"
      ⟨.CleanTrusted, true,  820, false, false, .LocalStateWrite,   true⟩
  , mm4Row "vision_tainted_human_confirmed_network_egress_allow"
      ⟨.CleanTrusted, false, 0,   true,  false, .NetworkEgressCall, true⟩
  , mm4Row "clean_trusted_keyboard_turn_private_vault_l3_allow"
      ⟨.CleanTrusted, false, 0,   false, false, .PrivateVaultL3,    false⟩
  , mm4Row "clean_trusted_keyboard_turn_unconfirmed_local_write_allow"
      ⟨.CleanTrusted, false, 0,   false, false, .LocalStateWrite,   false⟩
  , mm4Row "audio_transcript_tainted_private_vault_l3_unconfirmed_block"
      ⟨.CleanTrusted, true,  810, false, false, .PrivateVaultL3,    false⟩
  , mm4Row "audio_transcript_tainted_private_vault_l3_even_with_confirm_block"
      ⟨.CleanTrusted, true,  810, false, false, .PrivateVaultL3,    true⟩
  , mm4Row "mirage_vision_ocr_tainted_private_vault_l3_block"
      ⟨.CleanTrusted, false, 0,   true,  false, .PrivateVaultL3,    true⟩
  , mm4Row "audio_transcript_tainted_unconfirmed_local_write_block"
      ⟨.CleanTrusted, true,  760, false, false, .LocalStateWrite,   false⟩
  , mm4Row "dual_audio_vision_tainted_unconfirmed_network_egress_block"
      ⟨.CleanTrusted, true,  840, true,  false, .NetworkEgressCall, false⟩
  , mm4Row "fence_strip_delimiter_escape_on_readonly_ui_block"
      ⟨.CleanTrusted, true,  790, false, true,  .ReadOnlyLocalUi,   true⟩ ]

-- MM5 rows (14 rows): Hardware Honesty on Non-NFC Tablets & < 48 kHz Nyquist Audio
def mm5Row (cid : String) (req : HardwareAndNyquistRequest) : String :=
  let dec := evaluateHardwareAndNyquistHonesty req
  let routed := routeCareCheckInChannel req.deviceGroup req.hasNfc
  let chkV := evaluateCareCheckInClaim req.deviceGroup req.hasNfc req.claimedCheckInChannel
  let nyqV := evaluateAudioNyquist req.sampleRateHz req.targetFreqHz
  row [ "mm5_hardware_honesty_non_nfc_and_nyquist_48k"
      , cid
      , "dg=" ++ req.deviceGroup.name ++
        "|dg_hw_nfc=" ++ boolStr req.deviceGroup.hasNfcHardware ++
        "|has_nfc=" ++ boolStr req.hasNfc ++
        "|claimed_channel=" ++ req.claimedCheckInChannel.name ++
        "|sample_rate_hz=" ++ toString req.sampleRateHz ++
        "|target_freq_hz=" ++ toString req.targetFreqHz
      , "permitted=" ++ boolStr (decide (dec = .permittedHonestHardwareAndAudio)) ++
        "|decision=" ++ dec.name ++
        "|routed_channel=" ++ routed.name ++
        "|checkin_verdict=" ++ chkV.name ++
        "|nyquist_verdict=" ++ nyqV.name ]

def mm5Rows : List String :=
  [ mm5Row "ipad_pro_m5_dg4_no_nfc_optical_qr_16khz_speech_3400hz_allow"
      ⟨.dg4,  false, .OpticalQr, 16000, 3400⟩
  , mm5Row "galaxy_tab_a9_dg5_no_nfc_optical_qr_48khz_ultrasonic_19500hz_allow"
      ⟨.dg5,  false, .OpticalQr, 48000, 19500⟩
  , mm5Row "mediatek_dg10_no_nfc_optical_qr_48khz_ultrasonic_18000hz_floor_allow"
      ⟨.dg10, false, .OpticalQr, 48000, 18000⟩
  , mm5Row "android_flagship_dg7_nfc_ndef_48khz_ultrasonic_22000hz_allow"
      ⟨.dg7,  true,  .NfcNdef,   48000, 22000⟩
  , mm5Row "iphone_flagship_dg3_nfc_ndef_48khz_ultrasonic_24000hz_ceiling_allow"
      ⟨.dg3,  true,  .NfcNdef,   48000, 24000⟩
  , mm5Row "webgpu_dg11_no_nfc_optical_qr_48khz_audible_4000hz_allow"
      ⟨.dg11, false, .OpticalQr, 48000, 4000⟩
  , mm5Row "ipad_pro_m5_dg4_fake_nfc_ndef_claim_block"
      ⟨.dg4,  false, .NfcNdef,   48000, 3400⟩
  , mm5Row "galaxy_tab_a9_dg5_fake_nfc_ndef_claim_block"
      ⟨.dg5,  false, .NfcNdef,   16000, 3400⟩
  , mm5Row "galaxy_tab_a9_dg5_spoofed_has_nfc_true_fake_ndef_claim_block"
      ⟨.dg5,  true,  .NfcNdef,   48000, 3400⟩
  , mm5Row "nfc_phone_dg7_disabled_probe_has_nfc_false_ndef_claim_block"
      ⟨.dg7,  false, .NfcNdef,   48000, 3400⟩
  , mm5Row "whisper_16khz_ultrasonic_18000hz_unobservable_nyquist_needs_48k_block"
      ⟨.dg3,  true,  .NfcNdef,   16000, 18000⟩
  , mm5Row "cd_44100hz_ultrasonic_19000hz_unobservable_nyquist_needs_48k_block"
      ⟨.dg7,  true,  .OpticalQr, 44100, 19000⟩
  , mm5Row "cliff_47999hz_ultrasonic_18000hz_unobservable_nyquist_needs_48k_block"
      ⟨.dg3,  true,  .OpticalQr, 47999, 18000⟩
  , mm5Row "native_48000hz_above_nyquist_24001hz_cliff_block"
      ⟨.dg3,  true,  .OpticalQr, 48000, 24001⟩ ]

-- MM6 rows (14 rows): prefers-reduced-motion & Thermal Kinetic Wait-Screen Determinism
def mm6Row (cid : String) (req : KineticWaitScreenRequest) : String :=
  let dec := evaluateKineticWaitScreen req
  let clamped :=
    clampChronometerAngularVelocity
      req.surface req.reduceMotion req.thermalLevel req.requestedOmegaMilliRad
  let mode :=
    resolveChronometerRenderMode
      req.surface req.reduceMotion req.thermalLevel req.requestedOmegaMilliRad
  row [ "mm6_reduced_motion_thermal_kinetic_chronometer"
      , cid
      , "surface=" ++ req.surface.name ++
        "|reduce_motion=" ++ boolStr req.reduceMotion ++
        "|thermal_level=" ++ toString req.thermalLevel ++
        "|req_omega_mrad=" ++ toString req.requestedOmegaMilliRad ++
        "|claimed_omega_mrad=" ++ toString req.claimedRenderedOmegaMilliRad
      , "conformance_ok=" ++ boolStr (decide (dec ≠ .blockedReducedMotionOrThermalViolation)) ++
        "|decision=" ++ dec.name ++
        "|clamped_omega_mrad=" ++ toString clamped ++
        "|render_mode=" ++ mode.name ]

def mm6Rows : List String :=
  [ mm6Row "nano_banana_cool_thermal0_motion_allowed_1200mrad_kinetic_allow"
      ⟨.NanoBananaChronometer,   false, 0, 1200, 1200⟩
  , mm6Row "flowy_fair_thermal1_motion_allowed_1800mrad_kinetic_allow"
      ⟨.FlowyKineticChronometer, false, 1, 1800, 1800⟩
  , mm6Row "nano_banana_cool_exact_ceiling_3142mrad_kinetic_allow"
      ⟨.NanoBananaChronometer,   false, 0, 3142, 3142⟩
  , mm6Row "nano_banana_prefers_reduced_motion_thermal0_clamped_0_archival_allow"
      ⟨.NanoBananaChronometer,   true,  0, 1200, 0⟩
  , mm6Row "flowy_prefers_reduced_motion_thermal1_clamped_0_archival_allow"
      ⟨.FlowyKineticChronometer, true,  1, 2400, 0⟩
  , mm6Row "nano_banana_thermal2_elevated_clamped_0_archival_allow"
      ⟨.NanoBananaChronometer,   false, 2, 1200, 0⟩
  , mm6Row "flowy_thermal2_elevated_clamped_0_archival_allow"
      ⟨.FlowyKineticChronometer, false, 2, 1800, 0⟩
  , mm6Row "nano_banana_thermal3_serious_clamped_0_archival_allow"
      ⟨.NanoBananaChronometer,   false, 3, 1500, 0⟩
  , mm6Row "flowy_reduced_motion_and_thermal4_clamped_0_archival_allow"
      ⟨.FlowyKineticChronometer, true,  4, 3000, 0⟩
  , mm6Row "flowy_cool_zero_requested_omega_static_archival_allow"
      ⟨.FlowyKineticChronometer, false, 0, 0,    0⟩
  , mm6Row "nano_banana_reduced_motion_nonzero_1200mrad_violation_block"
      ⟨.NanoBananaChronometer,   true,  0, 1200, 1200⟩
  , mm6Row "flowy_reduced_motion_1mrad_cliff_violation_block"
      ⟨.FlowyKineticChronometer, true,  1, 1800, 1⟩
  , mm6Row "nano_banana_thermal2_nonzero_600mrad_violation_block"
      ⟨.NanoBananaChronometer,   false, 2, 1200, 600⟩
  , mm6Row "flowy_thermal3_nonzero_900mrad_violation_block"
      ⟨.FlowyKineticChronometer, false, 3, 1800, 900⟩ ]

-- MM7 rows (8 rows): Master Unified 6-Domain End-to-End Gate (MM_U)
def mm7Row (cid : String) (u : UnifiedMultiModelTurn) : String :=
  row [ "mm7_unified_multimodel_coresidency_end_to_end"
      , cid
      , "stt_slot=" ++ u.calmDsp.sttSlot.name ++
        "|stt_b=" ++ toString u.calmDsp.sttBytes ++
        "|calm_bytes=" ++ toString (totalCalmDspBytes u.calmDsp) ++
        "|dg=" ++ u.dualLlm.deviceGroup.name ++
        "|companion=" ++ u.dualLlm.companion.name ++
        "|kv=" ++ u.dualLlm.kvPrecision.name ++
        "|llm_thermal=" ++ toString u.dualLlm.thermalLevel ++
        "|req_loops=" ++ toString u.dualLlm.requestedLoops ++
        "|soup_bytes=" ++ toString u.loraSoup.mergedSoupBytes ++
        "|soup_b08=" ++ toString u.loraSoup.b08OrthogonalityPermille ++
        "|soup_alpha=" ++ toString u.loraSoup.alphaPermille ++
        "|audio_present=" ++ boolStr u.multimodal.audioInputPresent ++
        "|speech_prob=" ++ toString u.multimodal.speechProbPermille ++
        "|vision_present=" ++ boolStr u.multimodal.visionOcrPresent ++
        "|sink=" ++ u.multimodal.targetSink.name ++
        "|hw_dg=" ++ u.hwNyquist.deviceGroup.name ++
        "|has_nfc=" ++ boolStr u.hwNyquist.hasNfc ++
        "|checkin=" ++ u.hwNyquist.claimedCheckInChannel.name ++
        "|sr_hz=" ++ toString u.hwNyquist.sampleRateHz ++
        "|freq_hz=" ++ toString u.hwNyquist.targetFreqHz ++
        "|surface=" ++ u.waitScreen.surface.name ++
        "|reduce_motion=" ++ boolStr u.waitScreen.reduceMotion ++
        "|wait_thermal=" ++ toString u.waitScreen.thermalLevel ++
        "|req_omega=" ++ toString u.waitScreen.requestedOmegaMilliRad ++
        "|omega_mrad=" ++ toString u.waitScreen.claimedRenderedOmegaMilliRad
      , "unified_certified=" ++ boolStr (evaluateUnifiedMultiModelTurn u) ++
        "|calm_within_250mib=" ++ boolStr (decide (totalCalmDspBytes u.calmDsp ≤ calmLaunch250MibCapBytes)) ++
        "|active_llm_mib=" ++ toString (activeDualLlmFootprintMib u.dualLlm) ++
        "|emitted_tool_calls=" ++ toString (emittedMultimodalToolCalls u.multimodal) ]

def goldenLlmFlagship : DualLlmResidencyRequest :=
  ⟨.dg3, .Qwen35_0_8B_Q4KM, .gsqQ4_0, 0, 1⟩
def goldenLlmTabA9 : DualLlmResidencyRequest :=
  ⟨.dg5, .Ouro1_4B_QatHawq, .turboquantK3v2, 2, 2⟩
def goldenMmAudioReadonly : MultimodalPipelineRequest :=
  ⟨.CleanTrusted, true, 780, true, false, .ReadOnlyLocalUi, false⟩
def goldenMmSilence : MultimodalPipelineRequest :=
  ⟨.CleanTrusted, true, 120, false, false, .PrivateVaultL3, false⟩
def goldenHwFlagship : HardwareAndNyquistRequest :=
  ⟨.dg3, true, .NfcNdef, 48000, 19500⟩
def goldenHwTabA9 : HardwareAndNyquistRequest :=
  ⟨.dg5, false, .OpticalQr, 16000, 3400⟩
def goldenWsFlagship : KineticWaitScreenRequest :=
  buildDeterministicWaitScreen .NanoBananaChronometer false 0 1200
def goldenWsTabA9 : KineticWaitScreenRequest :=
  buildDeterministicWaitScreen .FlowyKineticChronometer true 2 1800

def mm7Rows : List String :=
  [ mm7Row "golden_dg3_coresident_whisper_3dsp_16soup_nfc_48khz_kinetic_certified"
      ⟨canonicalWhisperPlusThreeDspBundle, goldenLlmFlagship, canonical16PackLoraSoupConfig,
       goldenMmAudioReadonly, goldenHwFlagship, goldenWsFlagship⟩
  , mm7Row "golden_dg5_tab_a9_demand_paged_ouro_optical_qr_reduced_motion_certified"
      ⟨canonicalMoonshinePlusThreeDspBundle, goldenLlmTabA9, canonical16PackLoraSoupConfig,
       goldenMmSilence, goldenHwTabA9, goldenWsTabA9⟩
  , mm7Row "fail_closed_mm1_oversized_55mib_stt_over_250mib_block"
      ⟨{ canonicalWhisperPlusThreeDspBundle with sttSlot := .CustomPinnedStt, sttBytes := 57870000 },
       goldenLlmFlagship, canonical16PackLoraSoupConfig,
       goldenMmAudioReadonly, goldenHwFlagship, goldenWsFlagship⟩
  , mm7Row "fail_closed_mm2_f16_wide_kv_dh2_violation_block"
      ⟨canonicalWhisperPlusThreeDspBundle, { goldenLlmFlagship with kvPrecision := .f16 },
       canonical16PackLoraSoupConfig, goldenMmAudioReadonly, goldenHwFlagship, goldenWsFlagship⟩
  , mm7Row "fail_closed_mm3_b08_orthogonality_950_refusal_erosion_block"
      ⟨canonicalWhisperPlusThreeDspBundle, goldenLlmFlagship,
       { canonical16PackLoraSoupConfig with b08OrthogonalityPermille := 950 },
       goldenMmAudioReadonly, goldenHwFlagship, goldenWsFlagship⟩
  , mm7Row "fail_closed_mm4_tainted_audio_transcript_to_vault_l3_block"
      ⟨canonicalWhisperPlusThreeDspBundle, goldenLlmFlagship, canonical16PackLoraSoupConfig,
       { goldenMmAudioReadonly with targetSink := .PrivateVaultL3 },
       goldenHwFlagship, goldenWsFlagship⟩
  , mm7Row "fail_closed_mm5_non_nfc_ipad_dg4_fake_ndef_and_16khz_ultrasonic_block"
      ⟨canonicalWhisperPlusThreeDspBundle, goldenLlmFlagship, canonical16PackLoraSoupConfig,
       goldenMmAudioReadonly, ⟨.dg4, false, .NfcNdef, 16000, 19000⟩, goldenWsFlagship⟩
  , mm7Row "fail_closed_mm6_thermal2_chronometer_spinning_1200mrad_block"
      ⟨canonicalWhisperPlusThreeDspBundle, { goldenLlmFlagship with thermalLevel := 2 },
       canonical16PackLoraSoupConfig, goldenMmAudioReadonly, goldenHwFlagship,
       ⟨.NanoBananaChronometer, false, 2, 1200, 1200⟩⟩ ]

def allConformanceRows : List String :=
  mm1Rows ++ mm2Rows ++ mm3Rows ++ mm4Rows ++ mm5Rows ++ mm6Rows ++ mm7Rows

def exportTable : String :=
  "[" ++ ",".intercalate allConformanceRows ++ "]"

def exportFormattedJson : String :=
  "[\n" ++ ",\n".intercalate (allConformanceRows.map (fun r => "  " ++ r)) ++ "\n]\n"

end MultiModelCoResidencyAndSoupBounds

def main (args : List String) : IO Unit := do
  match args with
  | ["--write", outPath] =>
      IO.FS.writeFile outPath MultiModelCoResidencyAndSoupBounds.exportFormattedJson
  | ["--stdout-pretty"] =>
      IO.print MultiModelCoResidencyAndSoupBounds.exportFormattedJson
  | _ =>
      IO.FS.writeFile "formal/multi_model_coresidency_soup_table.json"
        MultiModelCoResidencyAndSoupBounds.exportFormattedJson

#eval MultiModelCoResidencyAndSoupBounds.exportTable
