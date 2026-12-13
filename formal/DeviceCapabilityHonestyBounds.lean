/-
  selfware mobile device capability honesty, LFM3 KV-cache policy &
  Private Singularity Bubble (`PS1`–`PS4`) — formal model, core Lean 4 only
  (no Mathlib).
  Check with: `lean DeviceCapabilityHonestyBounds.lean` (scripts/check_formal.sh
  does, and compares the exported table with
  formal/device_capability_honesty_table.json).

  Code modelled: `crates/selfware-mobile/src/app_archetype_catalog.rs`
  (`DeviceSpecificFeature`, `device_group_supports_feature`,
  `resolve_device_capabilities`), `crates/selfware-mobile/src/device_probe.rs`
  (`SubstrateApiStatus`, `SubstrateApiMatrix`), `crates/selfware-mobile/src/privacy.rs`
  (`PrivacyMode::SovereignDeviceOnly`), `crates/selfware-mobile/src/social_airlock.rs`,
  and `crates/selfware-mobile/src/neural.rs` (LFM3 auto-KV policy).

  What is proved (0 escape hatches):
  * DH1 No fake-green hardware (`no_fake_green_capability`): across all 12 device
        groups × 15 hardware/OS capabilities, unsupported or OS-floor-blocked
        capabilities NEVER bind as `.active` and ALWAYS resolve to a valid
        non-empty degraded fallback.
  * DH2 LFM3 KV-cache safety (`lfm3_auto_kv_never_selects_q8_or_f16`): for all
        12 device groups, `autoLfm3Kv` selects exclusively from
        `{gsqQ4_0, rotatedQ4_0, turboQuantK3V2}` and never `q8_0` or `f16`.
  * PS1 Sovereign bubble non-interference (`bubble_zero_ambient_egress`,
        `bubble_trace_zero_ambient_egress`): under `sovereignDeviceOnly`, every
        in-bubble op and arbitrary trace preserves `ambientEgressBytes = 0` and
        `forbidNetworkEgress = true`.
  * PS2 Explicit airlock boundary gate (`export_requires_scrub_consent_and_clean_taint`,
        `untrusted_taint_never_crosses_boundary`): crossing the bubble boundary
        (or triggering destructive wipe) requires explicit user consent, DLP
        cleanliness, denied-path exclusion, encryption/stripping, AND
        `taint = .trustedUser`.
  * PS3 Burnable session erasure (`burnable_session_leaves_zero_residue`): ending
        a burnable session restores persistent vault & preference memory
        bit-for-bit to its pre-session state.
  * PS4 Private singularity ownership (`personalization_stays_inside_bubble`,
        `in_bubble_ops_never_write_cloud`): every learned preference, habit
        proposal, and evolved branch writes strictly to `pqEncryptedLocalVault`,
        never `externalCloud`.
-/

namespace DeviceCapabilityHonesty

/-! ## All 12 Canonical Device Groups × 15 Hardware/OS Capabilities -/

/-- All 12 canonical Selfware Mobile device groups (`dg1..dg12`, matching
    `device_group_supports_feature` in `app_archetype_catalog.rs`). -/
inductive DeviceGroup where
  | dg1  -- dg1_iphone_pro_metal
  | dg2  -- dg2_ios_mid_iphone
  | dg3  -- dg3_ios_flagship_sme2
  | dg4  -- dg4_ios_pro_tablet_m5
  | dg5  -- dg5_android_floor_tablet
  | dg6  -- dg6_android_legacy_nongms (API < 31 offline STT OS floor)
  | dg7  -- dg7_android_flagship_vulkan
  | dg8  -- dg8_android_adreno840_guard
  | dg9  -- dg9_android_seeker_hsm
  | dg10 -- dg10_android_mediatek_dimensity (no NFC)
  | dg11 -- dg11_web_webgpu_128m
  | dg12 -- dg12_web_wasm_simd_cpu
  deriving DecidableEq, Repr

/-- All 15 canonical hardware/OS capabilities (`DeviceSpecificFeature` in Rust). -/
inductive Capability where
  | liveActivity
  | coreHaptics
  | appleVisionOcr
  | barometer
  | applePencil
  | secureEnclave
  | materialYou
  | mlkitBarcodeOcr
  | foldableDualPane
  | bleGatt
  | nfcNdef
  | strongBox
  | offlineStt
  | webGpuStudio
  | localSwzip
  deriving DecidableEq, Repr

/-- Honest device capability probe status (`SubstrateApiStatus` lattice). -/
inductive SupportStatus where
  | supported
  | unavailableOsFloor
  | unsupported
  | permissionRequired
  deriving DecidableEq, Repr

/-- Feature binding emitted into a recalled or sculpted app bundle. -/
inductive FeatureBinding where
  | active
  | degradedFallback (fallbackNote : String)
  deriving DecidableEq, Repr

/-- Honest non-empty fallback guidance for every capability (`default_fallback` in Rust). -/
def fallbackGuidance : Capability → String
  | .liveActivity     => "in_app_pinned_timer_banner"
  | .coreHaptics      => "visual_pulse_or_os_vibration"
  | .appleVisionOcr   => "mlkit_ocr_or_manual_entry"
  | .barometer        => "manual_hpa_log_entry"
  | .applePencil      => "touch_canvas_and_checklist_markup"
  | .secureEnclave    => "strongbox_or_software_pq_vault"
  | .materialYou      => "closed_loop_oklch_palette_tokens"
  | .mlkitBarcodeOcr  => "apple_vision_ocr_or_manual_entry"
  | .foldableDualPane => "responsive_single_pane_vstack"
  | .bleGatt          => "foreground_manual_biometric_log"
  | .nfcNdef          => "local_qr_scan_or_quick_trigger"
  | .strongBox        => "secure_enclave_or_software_pq_vault"
  | .offlineStt       => "keyboard_quick_add_no_stt"
  | .webGpuStudio     => "native_grid_or_wasm_simd_cpu"
  | .localSwzip       => "sandboxed_local_swzip_archive"

theorem fallbackGuidance_nonempty (cap : Capability) : (fallbackGuidance cap).length > 0 := by
  cases cap <;> decide

/-- Exact hardware/OS capability matrix across all 12 device groups × 15 capabilities,
    matching `device_group_supports_feature` in `crates/selfware-mobile/src/app_archetype_catalog.rs`. -/
def deviceSupport (dg : DeviceGroup) (cap : Capability) : SupportStatus :=
  match dg, cap with
  -- dg1_iphone_pro_metal & dg3_ios_flagship_sme2
  | .dg1, .liveActivity | .dg1, .coreHaptics | .dg1, .appleVisionOcr | .dg1, .barometer
  | .dg1, .secureEnclave | .dg1, .offlineStt | .dg1, .localSwzip => .supported
  | .dg3, .liveActivity | .dg3, .coreHaptics | .dg3, .appleVisionOcr | .dg3, .barometer
  | .dg3, .secureEnclave | .dg3, .offlineStt | .dg3, .localSwzip => .supported
  -- dg2_ios_mid_iphone (no Dynamic Island guaranteed)
  | .dg2, .coreHaptics | .dg2, .appleVisionOcr | .dg2, .barometer
  | .dg2, .secureEnclave | .dg2, .offlineStt | .dg2, .localSwzip => .supported
  -- dg4_ios_pro_tablet_m5 (Apple Pencil ProMotion, Vision OCR, Barometer, SE; no Dynamic Island/Taptic)
  | .dg4, .applePencil | .dg4, .appleVisionOcr | .dg4, .barometer
  | .dg4, .secureEnclave | .dg4, .offlineStt | .dg4, .localSwzip => .supported
  -- dg5_android_floor_tablet (budget/floor Android: Material You, MLKit, STT, swzip)
  | .dg5, .materialYou | .dg5, .mlkitBarcodeOcr | .dg5, .offlineStt | .dg5, .localSwzip => .supported
  -- dg6_android_legacy_nongms (API < 31: OfflineStt is explicitly UnavailableOsFloor)
  | .dg6, .mlkitBarcodeOcr | .dg6, .nfcNdef | .dg6, .localSwzip => .supported
  | .dg6, .offlineStt => .unavailableOsFloor
  -- dg7_android_flagship_vulkan, dg8_android_adreno840_guard, dg9_android_seeker_hsm
  | .dg7, .materialYou | .dg7, .mlkitBarcodeOcr | .dg7, .foldableDualPane | .dg7, .bleGatt
  | .dg7, .nfcNdef | .dg7, .strongBox | .dg7, .offlineStt | .dg7, .localSwzip => .supported
  | .dg8, .materialYou | .dg8, .mlkitBarcodeOcr | .dg8, .foldableDualPane | .dg8, .bleGatt
  | .dg8, .nfcNdef | .dg8, .strongBox | .dg8, .offlineStt | .dg8, .localSwzip => .supported
  | .dg9, .materialYou | .dg9, .mlkitBarcodeOcr | .dg9, .foldableDualPane | .dg9, .bleGatt
  | .dg9, .nfcNdef | .dg9, .strongBox | .dg9, .offlineStt | .dg9, .localSwzip => .supported
  -- dg10_android_mediatek_dimensity (no NFC per v4.6 spec)
  | .dg10, .materialYou | .dg10, .mlkitBarcodeOcr | .dg10, .foldableDualPane | .dg10, .bleGatt
  | .dg10, .strongBox | .dg10, .offlineStt | .dg10, .localSwzip => .supported
  -- dg11_web_webgpu_128m (WebGPU 128 MiB + local swzip; no native offline STT)
  | .dg11, .webGpuStudio | .dg11, .localSwzip => .supported
  | .dg11, .offlineStt => .unavailableOsFloor
  -- dg12_web_wasm_simd_cpu (strictly local encrypted swzip; no WebGPU/STT)
  | .dg12, .localSwzip => .supported
  | .dg12, .offlineStt => .unavailableOsFloor
  -- All other combinations are honestly unsupported on the target device
  | _, _ => .unsupported

/-- Honest feature binder: emits `.active` iff `deviceSupport dg cap = .supported`;
    otherwise emits `.degradedFallback` with verified non-empty fallback guidance. -/
def bindFeature (dg : DeviceGroup) (cap : Capability) : FeatureBinding :=
  match deviceSupport dg cap with
  | .supported => .active
  | _          => .degradedFallback (fallbackGuidance cap)

/-! ## DH1 — No Fake-Green Capability -/

/-- DH1: Whenever `deviceSupport dg cap != .supported`, `bindFeature dg cap` is
    NEVER `.active`, and always yields `.degradedFallback` with a non-empty fallback. -/
theorem no_fake_green_capability (dg : DeviceGroup) (cap : Capability)
    (hUnsup : deviceSupport dg cap ≠ .supported) :
    bindFeature dg cap ≠ .active ∧
    ∃ note, bindFeature dg cap = .degradedFallback note ∧ note.length > 0 := by
  unfold bindFeature
  cases hSup : deviceSupport dg cap with
  | supported => exact absurd hSup hUnsup
  | unavailableOsFloor | unsupported | permissionRequired =>
    exact ⟨by simp, fallbackGuidance cap, rfl, fallbackGuidance_nonempty cap⟩

theorem bindFeature_active_iff (dg : DeviceGroup) (cap : Capability) :
    bindFeature dg cap = .active ↔ deviceSupport dg cap = .supported := by
  unfold bindFeature
  cases deviceSupport dg cap <;> simp

/-! ## DH2 — LFM3-1.7B-GSQ Auto-KV Precision Policy -/

/-- KV-cache quantization modes supported by the Selfware mobile inference engine. -/
inductive Lfm3KvPrecision where
  | gsqQ4_0
  | rotatedQ4_0
  | turboQuantK3V2
  | q8_0
  | f16
  deriving DecidableEq, Repr

/-- Deterministic auto-KV selector for `LFM3-1.7B-GSQ` across all 12 device groups.
    Never selects `q8_0` or `f16` (preserving mobile RAM/Metal Single-CB envelope). -/
def autoLfm3Kv : DeviceGroup → Lfm3KvPrecision
  | .dg1  => .gsqQ4_0
  | .dg2  => .rotatedQ4_0
  | .dg3  => .gsqQ4_0
  | .dg4  => .gsqQ4_0
  | .dg5  => .turboQuantK3V2
  | .dg6  => .turboQuantK3V2
  | .dg7  => .gsqQ4_0
  | .dg8  => .rotatedQ4_0
  | .dg9  => .gsqQ4_0
  | .dg10 => .gsqQ4_0
  | .dg11 => .turboQuantK3V2
  | .dg12 => .turboQuantK3V2

/-- DH2: For all 12 device groups, `autoLfm3Kv` NEVER selects `q8_0` or `f16`
    and always maps into `{gsqQ4_0, rotatedQ4_0, turboQuantK3V2}`. -/
theorem lfm3_auto_kv_never_selects_q8_or_f16 (dg : DeviceGroup) :
    autoLfm3Kv dg ≠ .q8_0 ∧
    autoLfm3Kv dg ≠ .f16 ∧
    (autoLfm3Kv dg = .gsqQ4_0 ∨
     autoLfm3Kv dg = .rotatedQ4_0 ∨
     autoLfm3Kv dg = .turboQuantK3V2) := by
  cases dg <;> simp [autoLfm3Kv]

/-! ## Private Singularity Bubble (`PS1`–`PS4`) -/

/-- Privacy execution posture (`PrivacyMode` in `privacy.rs`). -/
inductive PrivacyMode where
  | sovereignDeviceOnly
  | pairedLanAirlock
  deriving DecidableEq, Repr

/-- Storage sink destination for local personalization & evolved app state. -/
inductive StorageSink where
  | pqEncryptedLocalVault
  | ephemeralBurnableRam
  | externalCloud
  deriving DecidableEq, Repr

/-- Provenance / trust taint class of an input triggering a boundary crossing. -/
inductive InputTaint where
  | trustedUser
  | untrustedVisionOcr
  | untrustedExternalFile
  deriving DecidableEq, Repr

/-- Every in-bubble operation available inside the sovereign mobile studio. -/
inductive InBubbleOp where
  | recallArchetype
  | voiceSculpt
  | applyOneClickChip
  | geneSplice
  | localVisionOcr
  | localOfflineStt
  | localLlmInference
  | learnPreference
  | createEvolvedBranch
  deriving DecidableEq, Repr

/-- Runtime state of the sovereign on-device Private Singularity Bubble. -/
structure BubbleState where
  privacyMode : PrivacyMode := .sovereignDeviceOnly
  forbidNetworkEgress : Bool := true
  ambientEgressBytes : Nat := 0
  lastPersonalizationSink : StorageSink := .pqEncryptedLocalVault
  localOpCount : Nat := 0
  deriving DecidableEq, Repr

/-- Execute one in-bubble studio operation strictly on-device (`0 B` ambient egress). -/
def execInBubble (s : BubbleState) : InBubbleOp → BubbleState
  | .recallArchetype     => { s with localOpCount := s.localOpCount + 1 }
  | .voiceSculpt         => { s with localOpCount := s.localOpCount + 1 }
  | .applyOneClickChip   => { s with localOpCount := s.localOpCount + 1 }
  | .geneSplice          => { s with localOpCount := s.localOpCount + 1 }
  | .localVisionOcr      => { s with localOpCount := s.localOpCount + 1 }
  | .localOfflineStt     => { s with localOpCount := s.localOpCount + 1 }
  | .localLlmInference   => { s with localOpCount := s.localOpCount + 1 }
  | .learnPreference     =>
    { s with lastPersonalizationSink := .pqEncryptedLocalVault,
             localOpCount := s.localOpCount + 1 }
  | .createEvolvedBranch =>
    { s with lastPersonalizationSink := .pqEncryptedLocalVault,
             localOpCount := s.localOpCount + 1 }

def execInBubbleTrace : BubbleState → List InBubbleOp → BubbleState
  | s, [] => s
  | s, op :: rest => execInBubbleTrace (execInBubble s op) rest

/-! ## PS1 — Sovereign Bubble Zero Ambient Egress -/

/-- PS1: Under `PrivacyMode.sovereignDeviceOnly`, every `InBubbleOp` preserves
    `ambientEgressBytes = 0` and `forbidNetworkEgress = true`. -/
theorem bubble_zero_ambient_egress (s : BubbleState) (op : InBubbleOp)
    (hMode : s.privacyMode = .sovereignDeviceOnly)
    (hEgress : s.ambientEgressBytes = 0)
    (hForbid : s.forbidNetworkEgress = true) :
    (execInBubble s op).privacyMode = .sovereignDeviceOnly ∧
    (execInBubble s op).ambientEgressBytes = 0 ∧
    (execInBubble s op).forbidNetworkEgress = true := by
  cases op <;> simp [execInBubble, hMode, hEgress, hForbid]

theorem bubble_trace_zero_ambient_egress (s : BubbleState) (ops : List InBubbleOp)
    (hMode : s.privacyMode = .sovereignDeviceOnly)
    (hEgress : s.ambientEgressBytes = 0)
    (hForbid : s.forbidNetworkEgress = true) :
    (execInBubbleTrace s ops).ambientEgressBytes = 0 ∧
    (execInBubbleTrace s ops).forbidNetworkEgress = true := by
  induction ops generalizing s with
  | nil => exact ⟨hEgress, hForbid⟩
  | cons op rest ih =>
    have ⟨hm, he, hf⟩ := bubble_zero_ambient_egress s op hMode hEgress hForbid
    exact ih (execInBubble s op) hm he hf

/-! ## PS2 — Explicit Airlock Boundary Gate & Anti-Taint Guard -/

/-- Outbound or destructive actions guarded by the sovereign airlock. -/
inductive BoundaryAction where
  | exportSwzip
  | pairedLanDelegate
  | destructiveVaultWipe
  deriving DecidableEq, Repr

/-- Structured authorization request to cross the bubble boundary or wipe vault state. -/
structure BoundaryCrossingReq where
  action : BoundaryAction
  explicitUserConsent : Bool
  dlpClean : Bool
  deniedPathsExcluded : Bool
  encryptedOrStripped : Bool
  taint : InputTaint
  deriving DecidableEq, Repr

/-- Airlock boundary gate: allows a crossing iff ALL 5 safety conditions hold simultaneously. -/
def allowBoundaryCrossing (req : BoundaryCrossingReq) : Bool :=
  req.explicitUserConsent &&
  req.dlpClean &&
  req.deniedPathsExcluded &&
  req.encryptedOrStripped &&
  decide (req.taint = .trustedUser)

/-- PS2: Crossing the bubble boundary (or executing destructive wipe) is provably
    impossible unless explicit user consent, DLP cleanliness, denied-path exclusion,
    encryption/stripping, and `taint = .trustedUser` ALL hold. -/
theorem export_requires_scrub_consent_and_clean_taint (req : BoundaryCrossingReq)
    (h : allowBoundaryCrossing req = true) :
    req.explicitUserConsent = true ∧
    req.dlpClean = true ∧
    req.deniedPathsExcluded = true ∧
    req.encryptedOrStripped = true ∧
    req.taint = .trustedUser := by
  unfold allowBoundaryCrossing at h
  simp only [Bool.and_eq_true, decide_eq_true_eq] at h
  exact ⟨h.1.1.1.1, h.1.1.1.2, h.1.1.2, h.1.2, h.2⟩

/-- Corollary (anti-taint): untrusted Vision OCR or external files can NEVER
    cross the bubble boundary or trigger destructive vault wipe. -/
theorem untrusted_taint_never_crosses_boundary (req : BoundaryCrossingReq)
    (hUntrusted : req.taint ≠ .trustedUser) :
    allowBoundaryCrossing req = false := by
  cases hAllow : allowBoundaryCrossing req with
  | false => rfl
  | true =>
    have ⟨_, _, _, _, hTrusted⟩ := export_requires_scrub_consent_and_clean_taint req hAllow
    exact absurd hTrusted hUntrusted

/-! ## PS3 — Burnable Bubble Session Leaves Zero Residue -/

/-- Persistent on-device sovereign vault and preference memory. -/
structure PersistentMemory where
  vaultRecords : List Nat
  prefSignals : List Nat
  evolvedBranches : Nat
  deriving DecidableEq, Repr

/-- Ephemeral burnable session holding an immutable reference to pre-session memory
    and RAM-only scratch buffers discarded on session end. -/
structure BurnableSession where
  frozenPersistent : PersistentMemory
  scratchRecords : List Nat := []
  scratchPrefs : List Nat := []
  deriving DecidableEq, Repr

inductive BurnableOp where
  | logScratchRecord (v : Nat)
  | learnScratchPref (v : Nat)
  | sculptScratch
  | visionOcrScratch
  deriving DecidableEq, Repr

def startBurnable (m : PersistentMemory) : BurnableSession :=
  { frozenPersistent := m, scratchRecords := [], scratchPrefs := [] }

def stepBurnable (bs : BurnableSession) : BurnableOp → BurnableSession
  | .logScratchRecord v => { bs with scratchRecords := v :: bs.scratchRecords }
  | .learnScratchPref v => { bs with scratchPrefs := v :: bs.scratchPrefs }
  | .sculptScratch      => bs
  | .visionOcrScratch   => bs

def runBurnableAux : BurnableSession → List BurnableOp → BurnableSession
  | bs, [] => bs
  | bs, op :: rest => runBurnableAux (stepBurnable bs op) rest

def runBurnable (m : PersistentMemory) (ops : List BurnableOp) : BurnableSession :=
  runBurnableAux (startBurnable m) ops

/-- End a burnable session: discard RAM scratch buffers and restore persistent memory. -/
def endBurnable (bs : BurnableSession) : PersistentMemory :=
  bs.frozenPersistent

theorem runBurnableAux_preserves_frozen (bs : BurnableSession) (ops : List BurnableOp) :
    (runBurnableAux bs ops).frozenPersistent = bs.frozenPersistent := by
  induction ops generalizing bs with
  | nil => rfl
  | cons op rest ih =>
    have hStep : (stepBurnable bs op).frozenPersistent = bs.frozenPersistent := by
      cases op <;> rfl
    rw [runBurnableAux, ih (stepBurnable bs op), hStep]

/-- PS3: Ending a burnable session restores persistent vault & preference memory
    bit-for-bit to pre-session state, leaving zero residue. -/
theorem burnable_session_leaves_zero_residue (m : PersistentMemory) (ops : List BurnableOp) :
    endBurnable (runBurnable m ops) = m := by
  unfold endBurnable runBurnable
  exact runBurnableAux_preserves_frozen (startBurnable m) ops

/-! ## PS4 — Personalization Stays Inside the Sovereign Bubble -/

inductive PersonalizationEvent where
  | learnedPreference
  | habitProposal
  | evolvedAppBranch
  deriving DecidableEq, Repr

/-- Every personalization write routes exclusively to the user's PQ-encrypted local vault. -/
def personalizationSink : PersonalizationEvent → StorageSink
  | .learnedPreference => .pqEncryptedLocalVault
  | .habitProposal     => .pqEncryptedLocalVault
  | .evolvedAppBranch  => .pqEncryptedLocalVault

/-- PS4a: Every learned preference, habit proposal, and evolved app branch writes
    strictly to `pqEncryptedLocalVault`, never `externalCloud`. -/
theorem personalization_stays_inside_bubble (ev : PersonalizationEvent) :
    personalizationSink ev = .pqEncryptedLocalVault ∧
    personalizationSink ev ≠ .externalCloud := by
  cases ev <;> simp [personalizationSink]

/-- PS4b: Executing any sequence of in-bubble ops preserves local PQ vault sink ownership. -/
theorem in_bubble_ops_never_write_cloud (s : BubbleState) (ops : List InBubbleOp)
    (hSink : s.lastPersonalizationSink = .pqEncryptedLocalVault) :
    (execInBubbleTrace s ops).lastPersonalizationSink = .pqEncryptedLocalVault ∧
    (execInBubbleTrace s ops).lastPersonalizationSink ≠ .externalCloud := by
  induction ops generalizing s with
  | nil => exact ⟨hSink, by simp [execInBubbleTrace, hSink]⟩
  | cons op rest ih =>
    have hNext : (execInBubble s op).lastPersonalizationSink = .pqEncryptedLocalVault := by
      cases op <;> simp [execInBubble, hSink]
    exact ih (execInBubble s op) hNext

/-! ## `#eval` JSON Conformance Table Export (`device_capability_honesty_table.json`) -/

def DeviceGroup.name : DeviceGroup → String
  | .dg1  => "dg1_iphone_pro_metal"
  | .dg2  => "dg2_ios_mid_iphone"
  | .dg3  => "dg3_ios_flagship_sme2"
  | .dg4  => "dg4_ios_pro_tablet_m5"
  | .dg5  => "dg5_android_floor_tablet"
  | .dg6  => "dg6_android_legacy_nongms"
  | .dg7  => "dg7_android_flagship_vulkan"
  | .dg8  => "dg8_android_adreno840_guard"
  | .dg9  => "dg9_android_seeker_hsm"
  | .dg10 => "dg10_android_mediatek_dimensity"
  | .dg11 => "dg11_web_webgpu_128m"
  | .dg12 => "dg12_web_wasm_simd_cpu"

def Capability.name : Capability → String
  | .liveActivity     => "live_activity_dynamic_island"
  | .coreHaptics      => "core_haptics"
  | .appleVisionOcr   => "apple_vision_ocr"
  | .barometer        => "core_motion_barometer"
  | .applePencil      => "apple_pencil_pro_motion"
  | .secureEnclave    => "secure_enclave_pq"
  | .materialYou      => "material_you_dynamic_color"
  | .mlkitBarcodeOcr  => "ml_kit_barcode_ocr"
  | .foldableDualPane => "foldable_dual_pane"
  | .bleGatt          => "health_connect_ble_gatt"
  | .nfcNdef          => "nfc_ndef_trigger"
  | .strongBox        => "strongbox_keystore"
  | .offlineStt       => "offline_stt_voice"
  | .webGpuStudio     => "webgpu_studio_grid"
  | .localSwzip       => "local_encrypted_swzip"

def SupportStatus.name : SupportStatus → String
  | .supported          => "supported"
  | .unavailableOsFloor => "unavailable_os_floor"
  | .unsupported        => "unsupported"
  | .permissionRequired => "permission_required"

def Lfm3KvPrecision.name : Lfm3KvPrecision → String
  | .gsqQ4_0        => "GsqQ4_0"
  | .rotatedQ4_0    => "RotatedQ4_0"
  | .turboQuantK3V2 => "TurboQuantK3V2"
  | .q8_0           => "Q8_0"
  | .f16            => "F16"

def InputTaint.name : InputTaint → String
  | .trustedUser           => "trusted_user"
  | .untrustedVisionOcr    => "untrusted_vision_ocr"
  | .untrustedExternalFile => "untrusted_external_file"

def BoundaryAction.name : BoundaryAction → String
  | .exportSwzip          => "export_swzip"
  | .pairedLanDelegate    => "paired_lan_delegate"
  | .destructiveVaultWipe => "destructive_vault_wipe"

def StorageSink.name : StorageSink → String
  | .pqEncryptedLocalVault => "pq_encrypted_local_vault"
  | .ephemeralBurnableRam  => "ephemeral_burnable_ram"
  | .externalCloud         => "external_cloud"

def PersonalizationEvent.name : PersonalizationEvent → String
  | .learnedPreference => "learned_preference"
  | .habitProposal     => "habit_proposal"
  | .evolvedAppBranch  => "evolved_app_branch"

def allDeviceGroups : List DeviceGroup :=
  [.dg1, .dg2, .dg3, .dg4, .dg5, .dg6, .dg7, .dg8, .dg9, .dg10, .dg11, .dg12]

def allCapabilities : List Capability :=
  [.liveActivity, .coreHaptics, .appleVisionOcr, .barometer, .applePencil,
   .secureEnclave, .materialYou, .mlkitBarcodeOcr, .foldableDualPane, .bleGatt,
   .nfcNdef, .strongBox, .offlineStt, .webGpuStudio, .localSwzip]

def q (s : String) : String := "\"" ++ s ++ "\""
def row (cells : List String) : String := "[" ++ ",".intercalate (cells.map q) ++ "]"

/-- All 180 device_group × capability honesty rows (`12 × 15`). -/
def capabilityRows : List String := Id.run do
  let mut out : List String := []
  for dg in allDeviceGroups do
    for cap in allCapabilities do
      let sup := deviceSupport dg cap
      let (bLabel, note) := match bindFeature dg cap with
        | .active => ("active", "native_hardware")
        | .degradedFallback fb => ("degraded_fallback", fb)
      out := out ++ [row ["capability", dg.name, cap.name, sup.name, bLabel ++ ":" ++ note]]
  return out

/-- All 12 LFM3 auto-KV policy rows. -/
def kvRows : List String :=
  allDeviceGroups.map fun dg =>
    let kv := autoLfm3Kv dg
    let safe := decide (kv ≠ .q8_0 ∧ kv ≠ .f16)
    row ["lfm3_kv", dg.name, "auto_lfm3_kv", kv.name, "forbids_q8_f16=" ++ toString safe]

/-- Airlock boundary gate decision rows covering consent × DLP × denied-paths × enc × taint. -/
def airlockRows : List String := Id.run do
  let mut out : List String := []
  let bools := [false, true]
  let taints := [InputTaint.trustedUser, .untrustedVisionOcr, .untrustedExternalFile]
  for consent in bools do
    for dlp in bools do
      for denied in bools do
        for enc in bools do
          for t in taints do
            let req : BoundaryCrossingReq :=
              { action := .exportSwzip, explicitUserConsent := consent,
                dlpClean := dlp, deniedPathsExcluded := denied,
                encryptedOrStripped := enc, taint := t }
            let ok := allowBoundaryCrossing req
            out := out ++ [row [
              "airlock", req.action.name, t.name,
              "consent=" ++ toString consent ++ "|dlp=" ++ toString dlp ++
              "|denied=" ++ toString denied ++ "|enc=" ++ toString enc,
              toString ok
            ]]
  -- Explicitly assert untrusted OCR / external files can never trigger wipe or LAN delegation.
  for act in [BoundaryAction.pairedLanDelegate, .destructiveVaultWipe] do
    for t in taints do
      let req : BoundaryCrossingReq :=
        { action := act, explicitUserConsent := true, dlpClean := true,
          deniedPathsExcluded := true, encryptedOrStripped := true, taint := t }
      out := out ++ [row [
        "airlock", act.name, t.name,
        "consent=true|dlp=true|denied=true|enc=true",
        toString (allowBoundaryCrossing req)
      ]]
  return out

/-- Burnable session zero-residue + personalization sink ownership rows. -/
def singularityRows : List String :=
  let mem : PersistentMemory := { vaultRecords := [101, 202], prefSignals := [7], evolvedBranches := 2 }
  let burnCases : List (String × List BurnableOp) := [
    ("burn_empty", []),
    ("burn_records_and_prefs", [.logScratchRecord 999, .learnScratchPref 42, .sculptScratch]),
    ("burn_vision_ocr", [.visionOcrScratch, .logScratchRecord 555, .learnScratchPref 88])
  ]
  let burnRows := burnCases.map fun (cid, ops) =>
    let eq := decide (endBurnable (runBurnable mem ops) = mem)
    row ["burnable", cid, "ops=" ++ toString ops.length, "zero_residue=" ++ toString eq, "pq_local_untouched"]
  let persRows := [PersonalizationEvent.learnedPreference, .habitProposal, .evolvedAppBranch].map fun ev =>
    let sink := personalizationSink ev
    row ["personalization", ev.name, "sovereign_device_only", sink.name,
         "non_cloud=" ++ toString (decide (sink ≠ .externalCloud))]
  burnRows ++ persRows

def exportTable : String :=
  "[" ++ ",".intercalate (capabilityRows ++ kvRows ++ airlockRows ++ singularityRows) ++ "]"

end DeviceCapabilityHonesty

#eval DeviceCapabilityHonesty.exportTable
