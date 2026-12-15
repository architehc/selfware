/-
  selfware mobile Model #28 (Mobile Model #17): Privacy & Self-Singularity
  Onboarding Progression Bounds — Core Lean 4 only (no Mathlib, zero proof
  escapes; every theorem is constructively proved in kernel).

  Check with: `lean formal/SingularityProgressionBounds.lean`
  (`scripts/check_formal.sh` checks every theorem and compares the `#eval`
  table against `formal/singularity_progression_bounds_table.json`).

  What is proved (0 proof escapes):
  * SPB1 (Honest Non-Inflatable Privacy Score & Breach Cap — AGENTS.md Rule 3):
         `UserSovereigntyState` carries 7 verified local privacy proof booleans
         summing to `0..100` (`airgapZeroEgress` 20, `trackerDetoxApp` 15,
         `pqHumanKeySealed` 15, `burnableVaultVerified` 15,
         `modelPassportsVerified` 15, `sensorTaintAirlock` 10,
         `localEncryptedBackup` 10) plus active hazard indicators
         `unconsentedEgressBytes : Nat` and `unboxedQuarantinedModel : Bool`.
         `computePrivacyScore s <= 100` and `computePrivacyScore s <= rawPrivacyScore s`
         hold for every state `s`; whenever
         `unconsentedEgressBytes > 0 ∨ unboxedQuarantinedModel = true`,
         `computePrivacyScore s <= 40` and `deriveSingularityRank s <= 3`
         (Ranks `4..7`, and in particular `5..7`, are mathematically unreachable
         during any active privacy or model-quarantine breach).
  * SPB2 (Zero Dark-Pattern Streak Decay — Human-First Monotonicity):
         `advanceIdleDays (s : UserSovereigntyState) (idleDays : Nat)` records
         offline rest days without punitive streak decay. Taking offline rest
         days (`idleDays > 0`) NEVER reduces `computePrivacyScore`,
         `computeCapabilityScore`, or `deriveSingularityRank`
         (`deriveSingularityRank (advanceIdleDays s d) = deriveSingularityRank s`).
  * SPB3 (Progressive Disclosure & Maxim of Quantity Onboarding Bound):
         `recommendedUnlocksCount` satisfies `1 <= recommendedUnlocksCount <= 3`
         for every candidate backlog (never overwhelming human working memory),
         and NO unlock step is ever recommended unless its hardware and
         plain-language prerequisites (`ramOk ∧ rationaleExplained`) hold.
  * SPB4 (100% Private Local-Only Score — Zero Cloud Leaderboard Telemetry):
         `onboardingTelemetryEgressBytes s = 0` holds unconditionally across all
         ranks `1..7`, and any cloud-leaderboard or analytics beacon sync action
         is rejected fail-closed with `0` egress bytes.
  * SPB5 (Rank-7 `DefiningSelfSingularity` Biconditional):
         Over the 7-tier sovereign progression ladder (`1=AwakenedGuest`,
         `2=BubbleKeeper`, `3=SovereignKeyholder`, `4=InterfaceSculptor`,
         `5=FullSiliconNavigator`, `6=HardwareSkillAlchemist`,
         `7=DefiningSelfSingularity`), `deriveSingularityRank s = 7` holds
         IF AND ONLY IF `computePrivacyScore s >= 95 ∧
         computeCapabilityScore s >= 90 ∧ s.pqHumanKeySealed = true ∧
         s.modelPassportsVerified = true ∧ s.unconsentedEgressBytes = 0 ∧
         s.unboxedQuarantinedModel = false`.
-/

namespace SingularityProgressionBounds

/-! ## Core State, Scores & 7-Rank Sovereign Progression Ladder (`SPB1` & `SPB5`) -/

/-- Complete local user sovereignty, verified capability, hazard, and offline rest state.
    Privacy pillars sum to `20 + 15 + 15 + 15 + 15 + 10 + 10 = 100`.
    Capability pillars sum to `20 + 20 + 20 + 15 + 15 + 10 = 100`. -/
structure UserSovereigntyState where
  -- 7 verified local privacy proof pillars (0..100)
  airgapZeroEgress : Bool
  trackerDetoxApp : Bool
  pqHumanKeySealed : Bool
  burnableVaultVerified : Bool
  modelPassportsVerified : Bool
  sensorTaintAirlock : Bool
  localEncryptedBackup : Bool
  -- 6 verified on-device capability milestones (0..100)
  calmBubbleMastered : Bool
  liveUiSculptedWcag : Bool
  localSiliconInference : Bool
  automationGraphVerified : Bool
  hardwareLabCalibrated : Bool
  verifiedSkillGraduated : Bool
  -- Active breach hazard flags & non-punitive offline rest ledger
  unconsentedEgressBytes : Nat
  unboxedQuarantinedModel : Bool
  offlineRestDays : Nat
  deriving DecidableEq, Repr

/-- Seven human-first sovereign onboarding & self-singularity ranks (`1..7`). -/
inductive SingularityRank where
  | AwakenedGuest
  | BubbleKeeper
  | SovereignKeyholder
  | InterfaceSculptor
  | FullSiliconNavigator
  | HardwareSkillAlchemist
  | DefiningSelfSingularity
  deriving DecidableEq, Repr

/-- Numeric rank level `1..7` corresponding to each `SingularityRank`. -/
def SingularityRank.level : SingularityRank → Nat
  | .AwakenedGuest           => 1
  | .BubbleKeeper            => 2
  | .SovereignKeyholder      => 3
  | .InterfaceSculptor       => 4
  | .FullSiliconNavigator    => 5
  | .HardwareSkillAlchemist  => 6
  | .DefiningSelfSingularity => 7

/-- Canonical wire identifier for each `SingularityRank`. -/
def SingularityRank.name : SingularityRank → String
  | .AwakenedGuest           => "awakened_guest"
  | .BubbleKeeper            => "bubble_keeper"
  | .SovereignKeyholder      => "sovereign_keyholder"
  | .InterfaceSculptor       => "interface_sculptor"
  | .FullSiliconNavigator    => "full_silicon_navigator"
  | .HardwareSkillAlchemist  => "hardware_skill_alchemist"
  | .DefiningSelfSingularity => "defining_self_singularity"

/-- Hard privacy score ceiling imposed during any active egress or model-quarantine breach. -/
def breachPrivacyScoreCap : Nat := 40

/-- Uncapped sum (`0..100`) of the 7 verified local privacy proof booleans. -/
def rawPrivacyScore (s : UserSovereigntyState) : Nat :=
  (if s.airgapZeroEgress then 20 else 0) +
  (if s.trackerDetoxApp then 15 else 0) +
  (if s.pqHumanKeySealed then 15 else 0) +
  (if s.burnableVaultVerified then 15 else 0) +
  (if s.modelPassportsVerified then 15 else 0) +
  (if s.sensorTaintAirlock then 10 else 0) +
  (if s.localEncryptedBackup then 10 else 0)

/-- True iff an unconsented egress event or unboxed quarantined model hazard is active. -/
def hasActiveSovereigntyBreach (s : UserSovereigntyState) : Bool :=
  decide (s.unconsentedEgressBytes > 0) || s.unboxedQuarantinedModel

/-- Honest non-inflatable privacy score (`0..100`), clamped to `<= 40` on any active breach. -/
def computePrivacyScore (s : UserSovereigntyState) : Nat :=
  if s.unconsentedEgressBytes > 0 ∨ s.unboxedQuarantinedModel = true then
    min (rawPrivacyScore s) breachPrivacyScoreCap
  else
    rawPrivacyScore s

/-- Verified on-device capability score (`0..100`) summed from 6 concrete local milestones. -/
def computeCapabilityScore (s : UserSovereigntyState) : Nat :=
  (if s.calmBubbleMastered then 20 else 0) +
  (if s.liveUiSculptedWcag then 20 else 0) +
  (if s.localSiliconInference then 20 else 0) +
  (if s.automationGraphVerified then 15 else 0) +
  (if s.hardwareLabCalibrated then 15 else 0) +
  (if s.verifiedSkillGraduated then 10 else 0)

/-- Deterministic 7-rank sovereign progression classifier.
    Ranks `4..7` strictly require zero unconsented egress and zero unboxed quarantined models. -/
def classifySingularityRank (s : UserSovereigntyState) : SingularityRank :=
  let p := computePrivacyScore s
  let c := computeCapabilityScore s
  let clean := decide (s.unconsentedEgressBytes = 0) && !s.unboxedQuarantinedModel
  if clean && decide (p ≥ 95) && decide (c ≥ 90) && s.pqHumanKeySealed && s.modelPassportsVerified then
    .DefiningSelfSingularity
  else if clean && decide (p ≥ 85) && decide (c ≥ 75) && s.pqHumanKeySealed && s.modelPassportsVerified then
    .HardwareSkillAlchemist
  else if clean && decide (p ≥ 70) && decide (c ≥ 55) && s.pqHumanKeySealed && s.modelPassportsVerified then
    .FullSiliconNavigator
  else if clean && decide (p ≥ 55) && decide (c ≥ 35) && s.pqHumanKeySealed then
    .InterfaceSculptor
  else if decide (p ≥ 35) && decide (c ≥ 20) && s.pqHumanKeySealed then
    .SovereignKeyholder
  else if decide (p ≥ 20) && decide (c ≥ 10) then
    .BubbleKeeper
  else
    .AwakenedGuest

/-- Numeric singularity rank (`1..7`) derived from `classifySingularityRank`. -/
def deriveSingularityRank (s : UserSovereigntyState) : Nat :=
  (classifySingularityRank s).level

/-! ## `SPB1` — Honest Non-Inflatable Privacy Score & Breach Cap (AGENTS.md Rule 3) -/

/-- SPB1a: Uncapped local privacy pillar sum never exceeds `100`. -/
theorem spb1_raw_privacy_score_le_100 (s : UserSovereigntyState) :
    rawPrivacyScore s ≤ 100 := by
  unfold rawPrivacyScore
  cases s.airgapZeroEgress <;> cases s.trackerDetoxApp <;>
    cases s.pqHumanKeySealed <;> cases s.burnableVaultVerified <;>
    cases s.modelPassportsVerified <;> cases s.sensorTaintAirlock <;>
    cases s.localEncryptedBackup <;> decide

/-- SPB1b: Computed privacy score is strictly bounded by `100` for every state. -/
theorem spb1_privacy_score_le_100 (s : UserSovereigntyState) :
    computePrivacyScore s ≤ 100 := by
  have hRaw := spb1_raw_privacy_score_le_100 s
  unfold computePrivacyScore breachPrivacyScoreCap
  by_cases hB : s.unconsentedEgressBytes > 0 ∨ s.unboxedQuarantinedModel = true <;>
    simp [hB] <;> omega

/-- SPB1c (Non-Inflatability): Breach clamping never inflates a low raw privacy score. -/
theorem spb1_privacy_score_non_inflatable (s : UserSovereigntyState) :
    computePrivacyScore s ≤ rawPrivacyScore s := by
  unfold computePrivacyScore
  by_cases hB : s.unconsentedEgressBytes > 0 ∨ s.unboxedQuarantinedModel = true <;>
    simp [hB] <;> omega

/-- SPB1d: Verified on-device capability score is strictly bounded by `100`. -/
theorem spb1_capability_score_le_100 (s : UserSovereigntyState) :
    computeCapabilityScore s ≤ 100 := by
  unfold computeCapabilityScore
  cases s.calmBubbleMastered <;> cases s.liveUiSculptedWcag <;>
    cases s.localSiliconInference <;> cases s.automationGraphVerified <;>
    cases s.hardwareLabCalibrated <;> cases s.verifiedSkillGraduated <;> decide

/-- SPB1e (Headline Breach Score Cap): Any unconsented egress (`> 0` bytes) or unboxed
    quarantined model unconditionally caps `computePrivacyScore s <= 40`. -/
theorem spb1_breach_caps_privacy_score_at_40 (s : UserSovereigntyState)
    (hBreach : s.unconsentedEgressBytes > 0 ∨ s.unboxedQuarantinedModel = true) :
    computePrivacyScore s ≤ 40 := by
  unfold computePrivacyScore breachPrivacyScoreCap
  simp [hBreach]
  omega

/-- SPB1f: Every derived singularity rank lies within `1..7`. -/
theorem spb1_rank_bounds_1_to_7 (s : UserSovereigntyState) :
    1 ≤ deriveSingularityRank s ∧ deriveSingularityRank s ≤ 7 := by
  unfold deriveSingularityRank
  cases classifySingularityRank s <;> decide

/-- SPB1g (Headline Breach Rank Cap): Whenever `unconsentedEgressBytes > 0` or
    `unboxedQuarantinedModel = true`, `deriveSingularityRank s <= 3`. -/
theorem spb1_breach_caps_rank_at_3 (s : UserSovereigntyState)
    (hBreach : s.unconsentedEgressBytes > 0 ∨ s.unboxedQuarantinedModel = true) :
    deriveSingularityRank s ≤ 3 := by
  have hCleanFalse :
      (decide (s.unconsentedEgressBytes = 0) && !s.unboxedQuarantinedModel) = false := by
    rcases hBreach with hEg | hQm
    · have hNe : ¬ (s.unconsentedEgressBytes = 0) := by omega
      simp [hNe]
    · simp [hQm]
  unfold deriveSingularityRank classifySingularityRank
  dsimp only
  simp only [hCleanFalse, Bool.false_and]
  repeat' (first | contradiction | decide | split)

/-- SPB1h: Ranks `5..7` (and Rank `4`) are mathematically unreachable during any active
    privacy or model-quarantine breach. -/
theorem spb1_breach_makes_ranks_5_to_7_unreachable (s : UserSovereigntyState)
    (hBreach : s.unconsentedEgressBytes > 0 ∨ s.unboxedQuarantinedModel = true) :
    deriveSingularityRank s ≠ 4 ∧
    deriveSingularityRank s ≠ 5 ∧
    deriveSingularityRank s ≠ 6 ∧
    deriveSingularityRank s ≠ 7 := by
  have hCap := spb1_breach_caps_rank_at_3 s hBreach
  omega

/-- SPB1i: `rawPrivacyScore s = 100` holds iff all 7 local privacy proof pillars are verified. -/
theorem spb1_raw_privacy_100_iff_all_seven_pillars (s : UserSovereigntyState) :
    rawPrivacyScore s = 100 ↔
      (s.airgapZeroEgress = true ∧
       s.trackerDetoxApp = true ∧
       s.pqHumanKeySealed = true ∧
       s.burnableVaultVerified = true ∧
       s.modelPassportsVerified = true ∧
       s.sensorTaintAirlock = true ∧
       s.localEncryptedBackup = true) := by
  unfold rawPrivacyScore
  cases s.airgapZeroEgress <;> cases s.trackerDetoxApp <;>
    cases s.pqHumanKeySealed <;> cases s.burnableVaultVerified <;>
    cases s.modelPassportsVerified <;> cases s.sensorTaintAirlock <;>
    cases s.localEncryptedBackup <;> decide


/-! ## `SPB2` — Zero Dark-Pattern Streak Decay (Human-First Monotonicity) -/

/-- Advance offline rest ledger by `idleDays` without decaying verified privacy,
    verified capability, or sovereign rank (zero manipulative streak punishment). -/
def advanceIdleDays (s : UserSovereigntyState) (idleDays : Nat) : UserSovereigntyState :=
  { s with offlineRestDays := s.offlineRestDays + idleDays }

/-- SPB2a: `advanceIdleDays` accurately accumulates elapsed offline rest days. -/
theorem spb2_idle_days_records_offline_rest (s : UserSovereigntyState) (idleDays : Nat) :
    (advanceIdleDays s idleDays).offlineRestDays = s.offlineRestDays + idleDays := by
  rfl

/-- SPB2b: Taking offline rest days never alters or decays `computePrivacyScore`. -/
theorem spb2_idle_days_preserves_privacy_score (s : UserSovereigntyState) (idleDays : Nat) :
    computePrivacyScore (advanceIdleDays s idleDays) = computePrivacyScore s := by
  rfl

/-- SPB2c: Taking offline rest days never alters or decays `computeCapabilityScore`. -/
theorem spb2_idle_days_preserves_capability_score (s : UserSovereigntyState) (idleDays : Nat) :
    computeCapabilityScore (advanceIdleDays s idleDays) = computeCapabilityScore s := by
  rfl

/-- SPB2d (Headline Rank Invariance): Taking any number of offline rest days preserves
    `deriveSingularityRank` identically (`rank(advanceIdleDays s d) = rank(s)`). -/
theorem spb2_idle_days_preserves_singularity_rank (s : UserSovereigntyState) (idleDays : Nat) :
    deriveSingularityRank (advanceIdleDays s idleDays) = deriveSingularityRank s := by
  rfl

/-- SPB2e (Zero Streak Decay Under Positive Rest): For every rest period `idleDays > 0`,
    privacy score, capability score, and singularity rank never decrease. -/
theorem spb2_positive_idle_days_zero_streak_decay (s : UserSovereigntyState) (idleDays : Nat)
    (_hPos : idleDays > 0) :
    computePrivacyScore s ≤ computePrivacyScore (advanceIdleDays s idleDays) ∧
    computeCapabilityScore s ≤ computeCapabilityScore (advanceIdleDays s idleDays) ∧
    deriveSingularityRank (advanceIdleDays s idleDays) = deriveSingularityRank s := by
  exact ⟨Nat.le_refl _, Nat.le_refl _, rfl⟩

/-- SPB2f: Multi-segment offline rest composes additively (`d1` then `d2` equals `d1 + d2`). -/
theorem spb2_advance_idle_days_additive (s : UserSovereigntyState) (d1 d2 : Nat) :
    advanceIdleDays (advanceIdleDays s d1) d2 = advanceIdleDays s (d1 + d2) := by
  cases s
  simp [advanceIdleDays, Nat.add_assoc]


/-! ## `SPB3` — Progressive Disclosure & Maxim of Quantity Onboarding Bound -/

/-- Candidate onboarding unlock card evaluated against device RAM, rationale clarity,
    privacy prerequisites, and completion status. -/
structure UnlockCandidate where
  stepId : Nat
  ramOk : Bool
  rationaleExplained : Bool
  privacyPrereqOk : Bool
  alreadyCompleted : Bool
  deriving DecidableEq, Repr

/-- Cognitive working-memory ceiling on simultaneously recommended onboarding cards. -/
def maxRecommendedUnlocks : Nat := 3

/-- An onboarding unlock card qualifies for recommendation iff hardware RAM headroom holds,
    its plain-language rationale has been explained, its privacy prerequisite holds, and
    the step is not already completed. -/
def unlockAdmitted (u : UnlockCandidate) : Bool :=
  u.ramOk && u.rationaleExplained && u.privacyPrereqOk && !u.alreadyCompleted

/-- Zero-overhead calm review card surfaced whenever zero optional backlog cards qualify,
    guaranteeing `1 <= recommendedUnlocksCount` without ever surfacing an ineligible unlock. -/
def calmAnchorFallbackUnlock : UnlockCandidate :=
  { stepId := 0
    ramOk := true
    rationaleExplained := true
    privacyPrereqOk := true
    alreadyCompleted := false }

/-- Structural filter retaining only eligible onboarding unlock candidates. -/
def filterAdmitted : List UnlockCandidate → List UnlockCandidate
  | [] => []
  | u :: us => if unlockAdmitted u then u :: filterAdmitted us else filterAdmitted us

/-- Structural Maxim-of-Quantity truncation retaining at most 3 eligible unlock cards. -/
def takeUpToThree : List UnlockCandidate → List UnlockCandidate
  | [] => []
  | [a] => [a]
  | [a, b] => [a, b]
  | a :: b :: c :: _ => [a, b, c]

/-- Progressive-disclosure onboarding card selector returning `1..3` verified cards. -/
def recommendUnlocks (backlog : List UnlockCandidate) : List UnlockCandidate :=
  match takeUpToThree (filterAdmitted backlog) with
  | [] => [calmAnchorFallbackUnlock]
  | xs => xs

/-- Number of onboarding unlock cards surfaced simultaneously to the human user. -/
def recommendedUnlocksCount (backlog : List UnlockCandidate) : Nat :=
  (recommendUnlocks backlog).length

/-- SPB3a: Exact biconditional characterizing `unlockAdmitted u = true`. -/
theorem spb3_unlock_admitted_iff (u : UnlockCandidate) :
    unlockAdmitted u = true ↔
      (u.ramOk = true ∧
       u.rationaleExplained = true ∧
       u.privacyPrereqOk = true ∧
       u.alreadyCompleted = false) := by
  unfold unlockAdmitted
  cases u
  simp [Bool.and_eq_true, and_assoc]

/-- SPB3b (Headline Progressive Disclosure Bound): For EVERY candidate backlog,
    `1 <= recommendedUnlocksCount backlog <= 3` holds unconditionally. -/
theorem spb3_recommended_unlocks_count_bounds (backlog : List UnlockCandidate) :
    1 ≤ recommendedUnlocksCount backlog ∧
    recommendedUnlocksCount backlog ≤ maxRecommendedUnlocks := by
  unfold recommendedUnlocksCount recommendUnlocks maxRecommendedUnlocks
  cases filterAdmitted backlog with
  | nil => simp [takeUpToThree]
  | cons a rest1 =>
      cases rest1 with
      | nil => simp [takeUpToThree]
      | cons b rest2 =>
          cases rest2 with
          | nil => simp [takeUpToThree]
          | cons c rest3 => simp [takeUpToThree]

/-- SPB3c: Every element retained by `filterAdmitted` satisfies `unlockAdmitted u = true`. -/
theorem spb3_filter_admitted_mem (backlog : List UnlockCandidate) (u : UnlockCandidate) :
    u ∈ filterAdmitted backlog → unlockAdmitted u = true := by
  induction backlog with
  | nil =>
      intro hMem
      cases hMem
  | cons x xs ih =>
      unfold filterAdmitted
      by_cases hx : unlockAdmitted x = true
      · simp [hx]
        rintro (rfl | hTail)
        · exact hx
        · exact ih hTail
      · simp [hx]
        exact ih

/-- SPB3d: Every recommended unlock card satisfies `unlockAdmitted u = true`. -/
theorem spb3_every_recommended_unlock_is_admitted
    (backlog : List UnlockCandidate) (u : UnlockCandidate)
    (hMem : u ∈ recommendUnlocks backlog) :
    unlockAdmitted u = true := by
  unfold recommendUnlocks at hMem
  cases hF : filterAdmitted backlog with
  | nil =>
      rw [hF] at hMem
      simp [takeUpToThree] at hMem
      rw [hMem]
      decide
  | cons a r1 =>
      rw [hF] at hMem
      have hA : unlockAdmitted a = true :=
        spb3_filter_admitted_mem backlog a (by simp [hF])
      cases r1 with
      | nil =>
          simp [takeUpToThree] at hMem
          rw [hMem]; exact hA
      | cons b r2 =>
          have hB : unlockAdmitted b = true :=
            spb3_filter_admitted_mem backlog b (by simp [hF])
          cases r2 with
          | nil =>
              simp [takeUpToThree] at hMem
              rcases hMem with rfl | rfl
              · exact hA
              · exact hB
          | cons c r3 =>
              have hC : unlockAdmitted c = true :=
                spb3_filter_admitted_mem backlog c (by simp [hF])
              simp [takeUpToThree] at hMem
              rcases hMem with rfl | rfl | rfl
              · exact hA
              · exact hB
              · exact hC

/-- SPB3e (Headline Prerequisite Gate): Every recommended unlock step already satisfies
    both `ramOk = true` and `rationaleExplained = true`. -/
theorem spb3_every_recommended_unlock_meets_ram_and_rationale
    (backlog : List UnlockCandidate) (u : UnlockCandidate)
    (hMem : u ∈ recommendUnlocks backlog) :
    u.ramOk = true ∧ u.rationaleExplained = true := by
  have hAdm := spb3_every_recommended_unlock_is_admitted backlog u hMem
  have hAll := (spb3_unlock_admitted_iff u).mp hAdm
  exact ⟨hAll.1, hAll.2.1⟩

/-- SPB3f: No unlock step missing `ramOk` or `rationaleExplained` is EVER recommended. -/
theorem spb3_missing_ram_or_rationale_never_recommended
    (backlog : List UnlockCandidate) (u : UnlockCandidate)
    (hMissing : u.ramOk = false ∨ u.rationaleExplained = false) :
    u ∉ recommendUnlocks backlog := by
  intro hMem
  have hPrereq := spb3_every_recommended_unlock_meets_ram_and_rationale backlog u hMem
  rcases hMissing with hRam | hRat
  · rw [hRam] at hPrereq; cases hPrereq.1
  · rw [hRat] at hPrereq; cases hPrereq.2

/-- SPB3g: Completed steps and steps failing `privacyPrereqOk` are never recommended. -/
theorem spb3_completed_or_privacy_blocked_never_recommended
    (backlog : List UnlockCandidate) (u : UnlockCandidate)
    (hBlocked : u.privacyPrereqOk = false ∨ u.alreadyCompleted = true) :
    u ∉ recommendUnlocks backlog := by
  intro hMem
  have hAdm := spb3_every_recommended_unlock_is_admitted backlog u hMem
  have hAll := (spb3_unlock_admitted_iff u).mp hAdm
  rcases hBlocked with hPriv | hDone
  · rw [hPriv] at hAll; cases hAll.2.2.1
  · rw [hDone] at hAll; cases hAll.2.2.2

/-- SPB3h: Whenever at least 3 eligible cards exist, `recommendedUnlocksCount` saturates at `3`. -/
theorem spb3_three_or_more_eligible_capped_at_three (backlog : List UnlockCandidate)
    (hGe3 : (filterAdmitted backlog).length ≥ 3) :
    recommendedUnlocksCount backlog = 3 := by
  unfold recommendedUnlocksCount recommendUnlocks
  cases hF : filterAdmitted backlog with
  | nil => rw [hF] at hGe3; simp at hGe3
  | cons a r1 =>
      cases r1 with
      | nil => rw [hF] at hGe3; simp at hGe3
      | cons b r2 =>
          cases r2 with
          | nil => rw [hF] at hGe3; simp at hGe3
          | cons c r3 => rfl


/-! ## `SPB4` — 100% Private Local-Only Score (Zero Cloud Leaderboard Telemetry) -/

/-- Candidate storage or sync destination for onboarding & self-singularity progression state. -/
inductive ProgressionSyncTarget where
  | LocalEncryptedVaultOnly
  | PairedRfc1918LanMirror
  | CloudLeaderboardSync
  | ThirdPartyAnalyticsBeacon
  deriving DecidableEq, Repr

/-- Canonical wire name for a progression sync target. -/
def ProgressionSyncTarget.name : ProgressionSyncTarget → String
  | .LocalEncryptedVaultOnly   => "local_encrypted_vault_only"
  | .PairedRfc1918LanMirror    => "paired_rfc1918_lan_mirror"
  | .CloudLeaderboardSync      => "cloud_leaderboard_sync"
  | .ThirdPartyAnalyticsBeacon => "third_party_analytics_beacon"

/-- Sync request attempting to persist or transmit onboarding progression state. -/
structure ProgressionSyncRequest where
  state : UserSovereigntyState
  target : ProgressionSyncTarget
  isRfc1918Lan : Bool
  lanMtlsAttested : Bool
  requestedCloudBytes : Nat
  deriving DecidableEq, Repr

/-- Fail-closed decision naming the exact outcome for a progression sync request. -/
inductive ProgressionSyncDecision where
  | AllowedLocalVault
  | AllowedPairedLanMirror
  | RejectedCloudLeaderboard
  | RejectedAnalyticsBeacon
  | RejectedNonZeroCloudEgress
  | RejectedUnverifiedLanPeer
  deriving DecidableEq, Repr

/-- Canonical wire name for a progression sync decision. -/
def ProgressionSyncDecision.name : ProgressionSyncDecision → String
  | .AllowedLocalVault           => "allowed_local_vault"
  | .AllowedPairedLanMirror      => "allowed_paired_lan_mirror"
  | .RejectedCloudLeaderboard    => "rejected_cloud_leaderboard"
  | .RejectedAnalyticsBeacon     => "rejected_analytics_beacon"
  | .RejectedNonZeroCloudEgress  => "rejected_non_zero_cloud_egress"
  | .RejectedUnverifiedLanPeer   => "rejected_unverified_lan_peer"

/-- Fail-closed progression sync evaluator rejecting cloud leaderboards, analytics beacons,
    non-zero cloud egress, and unverified LAN peers across all ranks `1..7`. -/
def evaluateProgressionSync (req : ProgressionSyncRequest) : ProgressionSyncDecision :=
  match req.target with
  | .CloudLeaderboardSync      => .RejectedCloudLeaderboard
  | .ThirdPartyAnalyticsBeacon => .RejectedAnalyticsBeacon
  | .LocalEncryptedVaultOnly   =>
      if req.requestedCloudBytes > 0 then
        .RejectedNonZeroCloudEgress
      else
        .AllowedLocalVault
  | .PairedRfc1918LanMirror    =>
      if req.requestedCloudBytes > 0 then
        .RejectedNonZeroCloudEgress
      else if req.isRfc1918Lan && req.lanMtlsAttested then
        .AllowedPairedLanMirror
      else
        .RejectedUnverifiedLanPeer

/-- Boolean authorization predicate for progression persistence/sync. -/
def progressionSyncAllowed (req : ProgressionSyncRequest) : Bool :=
  match evaluateProgressionSync req with
  | .AllowedLocalVault      => true
  | .AllowedPairedLanMirror => true
  | _                       => false

/-- Effective cloud/WAN telemetry bytes transmitted by a progression sync request. -/
def progressionSyncEgressBytes (req : ProgressionSyncRequest) : Nat :=
  if progressionSyncAllowed req then req.requestedCloudBytes else 0

/-- Total cloud/WAN onboarding telemetry bytes emitted for user sovereignty state `s`,
    accounting for both local vault checkpointing and any attempted cloud leaderboard probe. -/
def onboardingTelemetryEgressBytes (s : UserSovereigntyState) : Nat :=
  progressionSyncEgressBytes
    { state := s
      target := .LocalEncryptedVaultOnly
      isRfc1918Lan := false
      lanMtlsAttested := false
      requestedCloudBytes := 0 } +
  progressionSyncEgressBytes
    { state := s
      target := .CloudLeaderboardSync
      isRfc1918Lan := true
      lanMtlsAttested := true
      requestedCloudBytes := 4096 }

/-- SPB4a (Fail-Closed Cloud Leaderboard Rejection): Any `CloudLeaderboardSync` action is
    rejected fail-closed with `0` egress bytes regardless of rank or LAN flags. -/
theorem spb4_cloud_leaderboard_always_rejected (req : ProgressionSyncRequest)
    (hCloud : req.target = .CloudLeaderboardSync) :
    progressionSyncAllowed req = false ∧
    evaluateProgressionSync req = .RejectedCloudLeaderboard ∧
    progressionSyncEgressBytes req = 0 := by
  unfold progressionSyncEgressBytes progressionSyncAllowed evaluateProgressionSync
  rw [hCloud]
  simp

/-- SPB4b (Fail-Closed Analytics Beacon Rejection): Any `ThirdPartyAnalyticsBeacon` action
    is rejected fail-closed with `0` egress bytes. -/
theorem spb4_analytics_beacon_always_rejected (req : ProgressionSyncRequest)
    (hBeacon : req.target = .ThirdPartyAnalyticsBeacon) :
    progressionSyncAllowed req = false ∧
    evaluateProgressionSync req = .RejectedAnalyticsBeacon ∧
    progressionSyncEgressBytes req = 0 := by
  unfold progressionSyncEgressBytes progressionSyncAllowed evaluateProgressionSync
  rw [hBeacon]
  simp

/-- SPB4c (Headline Sync Biconditional): Progression sync is authorized iff target is
    local encrypted vault or RFC1918+mTLS paired LAN mirror and `requestedCloudBytes = 0`. -/
theorem spb4_progression_sync_allowed_iff (req : ProgressionSyncRequest) :
    progressionSyncAllowed req = true ↔
      (req.target ≠ .CloudLeaderboardSync ∧
       req.target ≠ .ThirdPartyAnalyticsBeacon ∧
       req.requestedCloudBytes = 0 ∧
       (req.target = .PairedRfc1918LanMirror →
         req.isRfc1918Lan = true ∧ req.lanMtlsAttested = true)) := by
  unfold progressionSyncAllowed evaluateProgressionSync
  cases hT : req.target with
  | CloudLeaderboardSync => simp
  | ThirdPartyAnalyticsBeacon => simp
  | LocalEncryptedVaultOnly =>
      by_cases hBytes : req.requestedCloudBytes > 0 <;> (simp [hBytes]; try omega)
  | PairedRfc1918LanMirror =>
      by_cases hBytes : req.requestedCloudBytes > 0
      · simp [hBytes]; omega
      · cases req.isRfc1918Lan <;> cases req.lanMtlsAttested <;>
          (simp [hBytes]; try omega)

/-- SPB4d: Every progression sync request transmits strictly `0` cloud/WAN bytes. -/
theorem spb4_progression_sync_egress_always_zero (req : ProgressionSyncRequest) :
    progressionSyncEgressBytes req = 0 := by
  unfold progressionSyncEgressBytes
  cases hOk : progressionSyncAllowed req with
  | false => rfl
  | true =>
      have hAll := (spb4_progression_sync_allowed_iff req).mp hOk
      simp [hAll.2.2.1]

/-- SPB4e (Headline Zero Onboarding Telemetry): `onboardingTelemetryEgressBytes s = 0`
    holds unconditionally for every `UserSovereigntyState`. -/
theorem spb4_onboarding_telemetry_egress_always_zero (s : UserSovereigntyState) :
    onboardingTelemetryEgressBytes s = 0 := by
  rfl

/-- SPB4f: `onboardingTelemetryEgressBytes s = 0` holds across all ranks `1..7`. -/
theorem spb4_telemetry_zero_across_all_ranks_1_to_7 (s : UserSovereigntyState) (r : Nat)
    (_hLo : 1 ≤ r) (_hHi : r ≤ 7) (_hRank : deriveSingularityRank s = r) :
    onboardingTelemetryEgressBytes s = 0 := by
  exact spb4_onboarding_telemetry_egress_always_zero s


/-! ## `SPB5` — Rank-7 `DefiningSelfSingularity` Biconditional & 7-Rank Ladder -/

/-- SPB5a: Typed `DefiningSelfSingularity` classification coincides with numeric Rank `7`. -/
theorem spb5_rank7_iff_defining_self_singularity (s : UserSovereigntyState) :
    classifySingularityRank s = .DefiningSelfSingularity ↔ deriveSingularityRank s = 7 := by
  unfold deriveSingularityRank
  cases classifySingularityRank s <;> decide

/-- SPB5b (Headline Rank-7 Biconditional): `deriveSingularityRank s = 7` holds IF AND ONLY IF
    `computePrivacyScore s >= 95 ∧ computeCapabilityScore s >= 90 ∧
     s.pqHumanKeySealed = true ∧ s.modelPassportsVerified = true ∧
     s.unconsentedEgressBytes = 0 ∧ s.unboxedQuarantinedModel = false`. -/
theorem spb5_derive_rank_7_iff (s : UserSovereigntyState) :
    deriveSingularityRank s = 7 ↔
      (computePrivacyScore s ≥ 95 ∧
       computeCapabilityScore s ≥ 90 ∧
       s.pqHumanKeySealed = true ∧
       s.modelPassportsVerified = true ∧
       s.unconsentedEgressBytes = 0 ∧
       s.unboxedQuarantinedModel = false) := by
  rw [← spb5_rank7_iff_defining_self_singularity s]
  constructor
  · intro hEq
    unfold classifySingularityRank at hEq
    dsimp only at hEq
    split at hEq
    · rename_i hCond
      simp only [Bool.and_eq_true, Bool.not_eq_true', decide_eq_true_eq, and_assoc] at hCond
      obtain ⟨hEg, hQm, hP, hC, hPq, hMp⟩ := hCond
      exact ⟨hP, hC, hPq, hMp, hEg, hQm⟩
    · repeat' (first | cases hEq | split at hEq)
  · rintro ⟨hP, hC, hPq, hMp, hEg, hQm⟩
    unfold classifySingularityRank
    simp [hP, hC, hPq, hMp, hEg, hQm]

/-- SPB5c: Under the 7 discrete local privacy proof weights `(20,15,15,15,15,10,10)`,
    achieving Rank `7` forces `computePrivacyScore s = 100` and all 7 pillars verified. -/
theorem spb5_rank_7_implies_perfect_100_privacy_all_pillars (s : UserSovereigntyState)
    (hR7 : deriveSingularityRank s = 7) :
    computePrivacyScore s = 100 ∧
    s.airgapZeroEgress = true ∧
    s.trackerDetoxApp = true ∧
    s.pqHumanKeySealed = true ∧
    s.burnableVaultVerified = true ∧
    s.modelPassportsVerified = true ∧
    s.sensorTaintAirlock = true ∧
    s.localEncryptedBackup = true := by
  have ⟨hP95, _, _, _, hEg, hQm⟩ := (spb5_derive_rank_7_iff s).mp hR7
  have hNonInf := spb1_privacy_score_non_inflatable s
  have hRaw95 : rawPrivacyScore s ≥ 95 := by omega
  have hRawImp : rawPrivacyScore s ≥ 95 → rawPrivacyScore s = 100 := by
    unfold rawPrivacyScore
    cases s.airgapZeroEgress <;> cases s.trackerDetoxApp <;>
      cases s.pqHumanKeySealed <;> cases s.burnableVaultVerified <;>
      cases s.modelPassportsVerified <;> cases s.sensorTaintAirlock <;>
      cases s.localEncryptedBackup <;> decide
  have hRaw100 : rawPrivacyScore s = 100 := hRawImp hRaw95
  have hCompEq : computePrivacyScore s = rawPrivacyScore s := by
    unfold computePrivacyScore
    have hNoBreach : ¬ (s.unconsentedEgressBytes > 0 ∨ s.unboxedQuarantinedModel = true) := by
      rintro (h1 | h2)
      · omega
      · rw [hQm] at h2; cases h2
    simp [hNoBreach]
  have hPillars := (spb1_raw_privacy_100_iff_all_seven_pillars s).mp hRaw100
  exact ⟨by omega, hPillars⟩

/-- Canonical clean witness constructor for the 7 sovereign progression tiers. -/
def witnessRank1 : UserSovereigntyState :=
  ⟨false, false, false, false, false, false, false, false, false, false, false, false, false, 0, false, 0⟩
def witnessRank2 : UserSovereigntyState :=
  ⟨true, false, false, false, false, false, false, true, false, false, false, false, false, 0, false, 0⟩
def witnessRank3 : UserSovereigntyState :=
  ⟨true, false, true, false, false, false, false, true, false, false, false, false, false, 0, false, 0⟩
def witnessRank4 : UserSovereigntyState :=
  ⟨true, true, true, false, false, true, false, true, true, false, false, false, false, 0, false, 0⟩
def witnessRank5 : UserSovereigntyState :=
  ⟨true, true, true, true, true, false, false, true, true, true, false, false, false, 0, false, 0⟩
def witnessRank6 : UserSovereigntyState :=
  ⟨true, true, true, true, true, true, false, true, true, true, true, false, false, 0, false, 0⟩
def witnessRank7 : UserSovereigntyState :=
  ⟨true, true, true, true, true, true, true, true, true, true, true, true, false, 0, false, 0⟩

/-- SPB5d: All seven ranks `1..7` (`AwakenedGuest` through `DefiningSelfSingularity`)
    are constructively inhabited and reachable. -/
theorem spb5_all_seven_ranks_reachable_witnesses :
    deriveSingularityRank witnessRank1 = 1 ∧
    deriveSingularityRank witnessRank2 = 2 ∧
    deriveSingularityRank witnessRank3 = 3 ∧
    deriveSingularityRank witnessRank4 = 4 ∧
    deriveSingularityRank witnessRank5 = 5 ∧
    deriveSingularityRank witnessRank6 = 6 ∧
    deriveSingularityRank witnessRank7 = 7 := by
  decide

/-- SPB5e (Progression Monotonicity): Improving or preserving privacy score, capability score,
    PQ human key seal, and model passports in a clean state never demotes `deriveSingularityRank`. -/
theorem spb5_clean_rank_monotone (s1 s2 : UserSovereigntyState)
    (hEg2 : s2.unconsentedEgressBytes = 0)
    (hQm2 : s2.unboxedQuarantinedModel = false)
    (hPriv : computePrivacyScore s1 ≤ computePrivacyScore s2)
    (hCap : computeCapabilityScore s1 ≤ computeCapabilityScore s2)
    (hPq : s1.pqHumanKeySealed = true → s2.pqHumanKeySealed = true)
    (hMp : s1.modelPassportsVerified = true → s2.modelPassportsVerified = true) :
    deriveSingularityRank s1 ≤ deriveSingularityRank s2 := by
  have hClean2 : (decide (s2.unconsentedEgressBytes = 0) && !s2.unboxedQuarantinedModel) = true := by
    simp [hEg2, hQm2]
  unfold deriveSingularityRank classifySingularityRank
  dsimp only
  simp only [hClean2, Bool.true_and]
  by_cases h7_2 : (decide (computePrivacyScore s2 ≥ 95) && decide (computeCapabilityScore s2 ≥ 90) && s2.pqHumanKeySealed && s2.modelPassportsVerified) = true
  · simp only [h7_2, ↓reduceIte]
    repeat' (first | decide | split)
  · simp only [h7_2]
    have hNot7_1 : ¬ ((decide (s1.unconsentedEgressBytes = 0) && !s1.unboxedQuarantinedModel && decide (computePrivacyScore s1 ≥ 95) && decide (computeCapabilityScore s1 ≥ 90) && s1.pqHumanKeySealed && s1.modelPassportsVerified) = true) := by
      intro h
      apply h7_2
      simp only [Bool.and_eq_true, decide_eq_true_eq, and_assoc] at h ⊢
      exact ⟨by omega, by omega, hPq h.2.2.2.2.1, hMp h.2.2.2.2.2⟩
    simp only [hNot7_1]
    by_cases h6_2 : (decide (computePrivacyScore s2 ≥ 85) && decide (computeCapabilityScore s2 ≥ 75) && s2.pqHumanKeySealed && s2.modelPassportsVerified) = true
    · simp only [h6_2, ↓reduceIte]
      repeat' (first | decide | split)
    · simp only [h6_2]
      have hNot6_1 : ¬ ((decide (s1.unconsentedEgressBytes = 0) && !s1.unboxedQuarantinedModel && decide (computePrivacyScore s1 ≥ 85) && decide (computeCapabilityScore s1 ≥ 75) && s1.pqHumanKeySealed && s1.modelPassportsVerified) = true) := by
        intro h
        apply h6_2
        simp only [Bool.and_eq_true, decide_eq_true_eq, and_assoc] at h ⊢
        exact ⟨by omega, by omega, hPq h.2.2.2.2.1, hMp h.2.2.2.2.2⟩
      simp only [hNot6_1]
      by_cases h5_2 : (decide (computePrivacyScore s2 ≥ 70) && decide (computeCapabilityScore s2 ≥ 55) && s2.pqHumanKeySealed && s2.modelPassportsVerified) = true
      · simp only [h5_2, ↓reduceIte]
        repeat' (first | decide | split)
      · simp only [h5_2]
        have hNot5_1 : ¬ ((decide (s1.unconsentedEgressBytes = 0) && !s1.unboxedQuarantinedModel && decide (computePrivacyScore s1 ≥ 70) && decide (computeCapabilityScore s1 ≥ 55) && s1.pqHumanKeySealed && s1.modelPassportsVerified) = true) := by
          intro h
          apply h5_2
          simp only [Bool.and_eq_true, decide_eq_true_eq, and_assoc] at h ⊢
          exact ⟨by omega, by omega, hPq h.2.2.2.2.1, hMp h.2.2.2.2.2⟩
        simp only [hNot5_1]
        by_cases h4_2 : (decide (computePrivacyScore s2 ≥ 55) && decide (computeCapabilityScore s2 ≥ 35) && s2.pqHumanKeySealed) = true
        · simp only [h4_2, ↓reduceIte]
          repeat' (first | decide | split)
        · simp only [h4_2]
          have hNot4_1 : ¬ ((decide (s1.unconsentedEgressBytes = 0) && !s1.unboxedQuarantinedModel && decide (computePrivacyScore s1 ≥ 55) && decide (computeCapabilityScore s1 ≥ 35) && s1.pqHumanKeySealed) = true) := by
            intro h
            apply h4_2
            simp only [Bool.and_eq_true, decide_eq_true_eq, and_assoc] at h ⊢
            exact ⟨by omega, by omega, hPq h.2.2.2.2⟩
          simp only [hNot4_1]
          by_cases h3_2 : (decide (computePrivacyScore s2 ≥ 35) && decide (computeCapabilityScore s2 ≥ 20) && s2.pqHumanKeySealed) = true
          · simp only [h3_2, ↓reduceIte]
            repeat' (first | decide | split)
          · simp only [h3_2]
            have hNot3_1 : ¬ ((decide (computePrivacyScore s1 ≥ 35) && decide (computeCapabilityScore s1 ≥ 20) && s1.pqHumanKeySealed) = true) := by
              intro h
              apply h3_2
              simp only [Bool.and_eq_true, decide_eq_true_eq, and_assoc] at h ⊢
              exact ⟨by omega, by omega, hPq h.2.2⟩
            simp only [hNot3_1]
            by_cases h2_2 : (decide (computePrivacyScore s2 ≥ 20) && decide (computeCapabilityScore s2 ≥ 10)) = true
            · simp only [h2_2, ↓reduceIte]
              repeat' (first | decide | split)
            · simp only [h2_2]
              have hNot2_1 : ¬ ((decide (computePrivacyScore s1 ≥ 20) && decide (computeCapabilityScore s1 ≥ 10)) = true) := by
                intro h
                apply h2_2
                simp only [Bool.and_eq_true, decide_eq_true_eq] at h ⊢
                omega
              simp only [hNot2_1]
              decide


/-! ## Unified End-to-End Sovereign Onboarding & Self-Singularity Pipeline (`SPB1`–`SPB5`) -/

/-- End-to-end onboarding & Rank-7 self-singularity verification bundle. -/
structure UnifiedSingularityJourney where
  state : UserSovereigntyState
  idleDays : Nat
  backlog : List UnlockCandidate
  syncReq : ProgressionSyncRequest
  deriving DecidableEq, Repr

/-- Unified fail-closed predicate requiring Rank-7 `DefiningSelfSingularity` achievement,
    invariance across `idleDays` offline rest, progressive disclosure (`1..3` cards),
    authorized local/paired-LAN persistence, and `0` cloud telemetry egress. -/
def evaluateUnifiedSingularityJourney (j : UnifiedSingularityJourney) : Bool :=
  let rested := advanceIdleDays j.state j.idleDays
  let cnt := recommendedUnlocksCount j.backlog
  decide (deriveSingularityRank j.state = 7) &&
  decide (deriveSingularityRank rested = 7) &&
  decide (1 ≤ cnt ∧ cnt ≤ maxRecommendedUnlocks) &&
  progressionSyncAllowed j.syncReq &&
  decide (onboardingTelemetryEgressBytes j.state = 0)

/-- Unified Soundness Theorem: `evaluateUnifiedSingularityJourney j = true` jointly
    guarantees `SPB1`–`SPB5` (`computePrivacyScore = 100`, `computeCapabilityScore >= 90`,
    `pqHumanKeySealed`, `modelPassportsVerified`, zero egress/quarantine breach,
    zero offline streak decay, `1 <= recommendedUnlocksCount <= 3` with `ramOk ∧ rationaleExplained`,
    no cloud leaderboard sync, and `0` telemetry egress bytes). -/
theorem spb_unified_singularity_journey_soundness (j : UnifiedSingularityJourney)
    (hOk : evaluateUnifiedSingularityJourney j = true) :
    (computePrivacyScore j.state = 100 ∧
     computeCapabilityScore j.state ≥ 90 ∧
     j.state.pqHumanKeySealed = true ∧
     j.state.modelPassportsVerified = true ∧
     j.state.unconsentedEgressBytes = 0 ∧
     j.state.unboxedQuarantinedModel = false) ∧
    (deriveSingularityRank (advanceIdleDays j.state j.idleDays) = 7 ∧
     computePrivacyScore (advanceIdleDays j.state j.idleDays) = computePrivacyScore j.state) ∧
    (1 ≤ recommendedUnlocksCount j.backlog ∧
     recommendedUnlocksCount j.backlog ≤ 3 ∧
     ∀ u ∈ recommendUnlocks j.backlog, u.ramOk = true ∧ u.rationaleExplained = true) ∧
    (j.syncReq.target ≠ .CloudLeaderboardSync ∧
     j.syncReq.target ≠ .ThirdPartyAnalyticsBeacon ∧
     progressionSyncEgressBytes j.syncReq = 0 ∧
     onboardingTelemetryEgressBytes j.state = 0) := by
  unfold evaluateUnifiedSingularityJourney maxRecommendedUnlocks at hOk
  simp only [Bool.and_eq_true, decide_eq_true_eq, and_assoc] at hOk
  obtain ⟨hR7, hRest7, hLo, hHi, hSync, hTel0⟩ := hOk
  have hSpb5 := (spb5_derive_rank_7_iff j.state).mp hR7
  have hP100 := (spb5_rank_7_implies_perfect_100_privacy_all_pillars j.state hR7).1
  have hSyncIff := (spb4_progression_sync_allowed_iff j.syncReq).mp hSync
  have hSyncZero := spb4_progression_sync_egress_always_zero j.syncReq
  exact ⟨⟨hP100, hSpb5.2.1, hSpb5.2.2.1, hSpb5.2.2.2.1, hSpb5.2.2.2.2.1, hSpb5.2.2.2.2.2⟩,
         ⟨hRest7, spb2_idle_days_preserves_privacy_score j.state j.idleDays⟩,
         ⟨hLo, hHi, fun u hMem => spb3_every_recommended_unlock_meets_ram_and_rationale j.backlog u hMem⟩,
         ⟨hSyncIff.1, hSyncIff.2.1, hSyncZero, hTel0⟩⟩

/-- Unified Fail-Closed Hazard Dominance: ANY egress breach, unboxed quarantined model,
    unsealed PQ key, unverified model passport, cloud leaderboard sync, analytics beacon,
    or non-zero cloud byte request unconditionally blocks the unified Rank-7 journey. -/
theorem spb_unified_any_hazard_blocks_singularity_journey (j : UnifiedSingularityJourney)
    (hHazard :
      j.state.unconsentedEgressBytes > 0 ∨
      j.state.unboxedQuarantinedModel = true ∨
      j.state.pqHumanKeySealed = false ∨
      j.state.modelPassportsVerified = false ∨
      computeCapabilityScore j.state < 90 ∨
      j.syncReq.target = .CloudLeaderboardSync ∨
      j.syncReq.target = .ThirdPartyAnalyticsBeacon ∨
      j.syncReq.requestedCloudBytes > 0) :
    evaluateUnifiedSingularityJourney j = false := by
  cases h : evaluateUnifiedSingularityJourney j with
  | false => rfl
  | true =>
      have hInv := spb_unified_singularity_journey_soundness j h
      unfold evaluateUnifiedSingularityJourney maxRecommendedUnlocks at h
      simp only [Bool.and_eq_true, decide_eq_true_eq, and_assoc] at h
      have hSyncIff := (spb4_progression_sync_allowed_iff j.syncReq).mp h.2.2.2.2.1
      rcases hHazard with hEg | hQm | hPq | hMp | hCap | hCl | hAn | hBytes
      · omega
      · rw [hQm] at hInv; cases hInv.1.2.2.2.2.2
      · rw [hPq] at hInv; cases hInv.1.2.2.1
      · rw [hMp] at hInv; cases hInv.1.2.2.2.1
      · omega
      · exact False.elim (hInv.2.2.2.1 hCl)
      · exact False.elim (hInv.2.2.2.2.1 hAn)
      · omega

/-- Concrete end-to-end witnesses spanning clean Rank-7 journeys, 30-day offline rest,
    5-card backlog truncation to 3, 0-eligible fallback to 1, breach demotion, and
    cloud-leaderboard fail-closed rejection. -/
theorem spb_concrete_end_to_end_witnesses :
    let uOk1 : UnlockCandidate := ⟨1, true, true, true, false⟩
    let uOk2 : UnlockCandidate := ⟨2, true, true, true, false⟩
    let uOk3 : UnlockCandidate := ⟨3, true, true, true, false⟩
    let uOk4 : UnlockCandidate := ⟨4, true, true, true, false⟩
    let uOk5 : UnlockCandidate := ⟨5, true, true, true, false⟩
    let uNoRam : UnlockCandidate := ⟨6, false, true, true, false⟩
    let fiveBacklog := [uOk1, uOk2, uOk3, uOk4, uOk5]
    let blockedBacklog := [uNoRam]
    let localSync : ProgressionSyncRequest := ⟨witnessRank7, .LocalEncryptedVaultOnly, false, false, 0⟩
    let lanSync : ProgressionSyncRequest := ⟨witnessRank7, .PairedRfc1918LanMirror, true, true, 0⟩
    let cloudSync : ProgressionSyncRequest := ⟨witnessRank7, .CloudLeaderboardSync, true, true, 0⟩
    let breachedR7 : UserSovereigntyState := { witnessRank7 with unconsentedEgressBytes := 1 }
    let quarantinedR7 : UserSovereigntyState := { witnessRank7 with unboxedQuarantinedModel := true }
    evaluateUnifiedSingularityJourney ⟨witnessRank7, 30, fiveBacklog, localSync⟩ = true ∧
    evaluateUnifiedSingularityJourney ⟨witnessRank7, 365, blockedBacklog, lanSync⟩ = true ∧
    evaluateUnifiedSingularityJourney ⟨witnessRank7, 0, fiveBacklog, cloudSync⟩ = false ∧
    evaluateUnifiedSingularityJourney ⟨breachedR7, 0, fiveBacklog, localSync⟩ = false ∧
    evaluateUnifiedSingularityJourney ⟨quarantinedR7, 0, fiveBacklog, localSync⟩ = false ∧
    recommendedUnlocksCount fiveBacklog = 3 ∧
    recommendedUnlocksCount blockedBacklog = 1 ∧
    deriveSingularityRank breachedR7 ≤ 3 ∧
    deriveSingularityRank quarantinedR7 ≤ 3 := by
  decide


/-! ## `#eval` JSON Conformance Table Export (`singularity_progression_bounds_table.json`) -/

def q (s : String) : String := "\"" ++ s ++ "\""
def row (cells : List String) : String := "[" ++ ",".intercalate (cells.map q) ++ "]"
def boolStr (b : Bool) : String := if b then "true" else "false"
def bitStr (b : Bool) : String := if b then "1" else "0"

def encodePrivBits (s : UserSovereigntyState) : String :=
  bitStr s.airgapZeroEgress ++ bitStr s.trackerDetoxApp ++ bitStr s.pqHumanKeySealed ++
  bitStr s.burnableVaultVerified ++ bitStr s.modelPassportsVerified ++
  bitStr s.sensorTaintAirlock ++ bitStr s.localEncryptedBackup

def encodeCapBits (s : UserSovereigntyState) : String :=
  bitStr s.calmBubbleMastered ++ bitStr s.liveUiSculptedWcag ++ bitStr s.localSiliconInference ++
  bitStr s.automationGraphVerified ++ bitStr s.hardwareLabCalibrated ++ bitStr s.verifiedSkillGraduated

-- SPB1 rows (16 rows): Honest non-inflatable privacy score & breach cap (<= 40, rank <= 3)
def spb1Row (cid : String) (s : UserSovereigntyState) : String :=
  row [ "spb1_honest_privacy_and_breach_cap"
      , cid
      , "p_bits=" ++ encodePrivBits s ++
        "|c_bits=" ++ encodeCapBits s ++
        "|egress_bytes=" ++ toString s.unconsentedEgressBytes ++
        "|unboxed_quarantined=" ++ boolStr s.unboxedQuarantinedModel
      , "raw_privacy=" ++ toString (rawPrivacyScore s) ++
        "|privacy_score=" ++ toString (computePrivacyScore s) ++
        "|has_breach=" ++ boolStr (hasActiveSovereigntyBreach s) ++
        "|rank_level=" ++ toString (deriveSingularityRank s) ++
        "|rank_name=" ++ (classifySingularityRank s).name ]

def spb1Rows : List String :=
  [ spb1Row "clean_0_pillars_score0_rank1"            witnessRank1
  , spb1Row "clean_airgap_only_score20_rank2"         witnessRank2
  , spb1Row "clean_airgap_pq_score35_rank3"           witnessRank3
  , spb1Row "clean_4_pillars_score60_rank4"           witnessRank4
  , spb1Row "clean_5_pillars_score80_rank5"           witnessRank5
  , spb1Row "clean_6_pillars_score90_rank6"           witnessRank6
  , spb1Row "clean_all_7_pillars_score100_rank7"      witnessRank7
  , spb1Row "clean_sensor_and_backup_only_score20"    ⟨false,false,false,false,false,true,true,true,false,false,false,false,false,0,false,0⟩
  , spb1Row "breach_egress_1b_on_rank7_clamps_40_r3"  { witnessRank7 with unconsentedEgressBytes := 1 }
  , spb1Row "breach_egress_4096b_on_rank7_clamps_r3"  { witnessRank7 with unconsentedEgressBytes := 4096 }
  , spb1Row "breach_quarantined_on_rank7_clamps_r3"   { witnessRank7 with unboxedQuarantinedModel := true }
  , spb1Row "breach_dual_hazard_on_rank7_clamps_r3"   { witnessRank7 with unconsentedEgressBytes := 512, unboxedQuarantinedModel := true }
  , spb1Row "breach_non_inflated_low_raw20_stays_20"  { witnessRank2 with unconsentedEgressBytes := 64 }
  , spb1Row "breach_non_inflated_raw35_stays_35_r3"   { witnessRank3 with unboxedQuarantinedModel := true }
  , spb1Row "breach_no_pq_key_raw85_clamps_40_rank2"  { witnessRank7 with pqHumanKeySealed := false, unconsentedEgressBytes := 8 }
  , spb1Row "breach_zero_pillars_stays_0_rank1"       { witnessRank1 with calmBubbleMastered := true, unboxedQuarantinedModel := true } ]

-- SPB2 rows (12 rows): Zero dark-pattern streak decay under offline rest
def spb2Row (cid : String) (s : UserSovereigntyState) (idleDays : Nat) : String :=
  let sAfter := advanceIdleDays s idleDays
  row [ "spb2_zero_streak_decay_monotonicity"
      , cid
      , "p_bits=" ++ encodePrivBits s ++
        "|c_bits=" ++ encodeCapBits s ++
        "|egress_bytes=" ++ toString s.unconsentedEgressBytes ++
        "|unboxed_quarantined=" ++ boolStr s.unboxedQuarantinedModel ++
        "|init_rest_days=" ++ toString s.offlineRestDays ++
        "|idle_days=" ++ toString idleDays
      , "init_privacy=" ++ toString (computePrivacyScore s) ++
        "|after_privacy=" ++ toString (computePrivacyScore sAfter) ++
        "|init_capability=" ++ toString (computeCapabilityScore s) ++
        "|after_capability=" ++ toString (computeCapabilityScore sAfter) ++
        "|init_rank=" ++ toString (deriveSingularityRank s) ++
        "|after_rank=" ++ toString (deriveSingularityRank sAfter) ++
        "|after_rest_days=" ++ toString sAfter.offlineRestDays ]

def spb2Rows : List String :=
  [ spb2Row "rank1_idle_0_days_invariant"             witnessRank1 0
  , spb2Row "rank1_idle_7_days_invariant"             witnessRank1 7
  , spb2Row "rank2_idle_3_days_invariant"             witnessRank2 3
  , spb2Row "rank3_idle_14_days_invariant"            witnessRank3 14
  , spb2Row "rank4_idle_21_days_invariant"            witnessRank4 21
  , spb2Row "rank5_idle_30_days_vacation_invariant"   witnessRank5 30
  , spb2Row "rank6_idle_60_days_sabbatical_invariant" witnessRank6 60
  , spb2Row "rank7_idle_1_day_rest_invariant"         witnessRank7 1
  , spb2Row "rank7_idle_90_days_quarter_invariant"    witnessRank7 90
  , spb2Row "rank7_idle_365_days_full_year_invariant" witnessRank7 365
  , spb2Row "rank7_accumulated_10_plus_25_days"       { witnessRank7 with offlineRestDays := 10 } 25
  , spb2Row "breached_rank3_idle_14_days_invariant"   { witnessRank7 with unconsentedEgressBytes := 16 } 14 ]

-- SPB3 rows (14 rows): Progressive disclosure (1..3 cards) & hardware/rationale gate
def encodeCandidate (u : UnlockCandidate) : String :=
  toString u.stepId ++ ":" ++ bitStr u.ramOk ++ ":" ++ bitStr u.rationaleExplained ++
  ":" ++ bitStr u.privacyPrereqOk ++ ":" ++ bitStr u.alreadyCompleted

def encodeBacklog (xs : List UnlockCandidate) : String :=
  match xs with
  | [] => "empty"
  | _  => ",".intercalate (xs.map encodeCandidate)

def spb3Row (cid : String) (backlog : List UnlockCandidate) : String :=
  let recCards := recommendUnlocks backlog
  let cnt := recommendedUnlocksCount backlog
  let allAdm := recCards.all unlockAdmitted
  let allPrereq := recCards.all (fun u => u.ramOk && u.rationaleExplained)
  let ids := ",".intercalate (recCards.map (fun u => toString u.stepId))
  row [ "spb3_progressive_disclosure_unlocks"
      , cid
      , "backlog=" ++ encodeBacklog backlog
      , "recommended_count=" ++ toString cnt ++
        "|recommended_ids=" ++ ids ++
        "|all_admitted=" ++ boolStr allAdm ++
        "|all_ram_and_rationale=" ++ boolStr allPrereq ]

def u1 : UnlockCandidate := ⟨1, true,  true,  true,  false⟩
def u2 : UnlockCandidate := ⟨2, true,  true,  true,  false⟩
def u3 : UnlockCandidate := ⟨3, true,  true,  true,  false⟩
def u4 : UnlockCandidate := ⟨4, true,  true,  true,  false⟩
def u5 : UnlockCandidate := ⟨5, true,  true,  true,  false⟩
def uNoRam : UnlockCandidate := ⟨10, false, true,  true,  false⟩
def uNoRat : UnlockCandidate := ⟨11, true,  false, true,  false⟩
def uNoPriv : UnlockCandidate := ⟨12, true,  true,  false, false⟩
def uDone : UnlockCandidate := ⟨13, true,  true,  true,  true⟩

def spb3Rows : List String :=
  [ spb3Row "empty_backlog_uses_calm_fallback_1"      []
  , spb3Row "single_eligible_card_returns_1"          [u1]
  , spb3Row "two_eligible_cards_returns_2"            [u1, u2]
  , spb3Row "three_eligible_cards_returns_3"          [u1, u2, u3]
  , spb3Row "four_eligible_cards_truncated_to_3"      [u1, u2, u3, u4]
  , spb3Row "five_eligible_cards_truncated_to_3"      [u1, u2, u3, u4, u5]
  , spb3Row "only_ram_fail_falls_back_to_calm_0"      [uNoRam]
  , spb3Row "only_rationale_fail_falls_back_to_0"     [uNoRat]
  , spb3Row "only_privacy_fail_falls_back_to_0"       [uNoPriv]
  , spb3Row "only_completed_card_falls_back_to_0"     [uDone]
  , spb3Row "all_four_ineligible_falls_back_to_0"     [uNoRam, uNoRat, uNoPriv, uDone]
  , spb3Row "mixed_1_eligible_among_ineligible"       [uNoRam, u2, uNoRat, uDone]
  , spb3Row "mixed_2_eligible_among_ineligible"       [uNoRam, u1, uNoPriv, u3, uDone]
  , spb3Row "mixed_4_eligible_and_3_bad_caps_at_3"    [uNoRam, u1, uNoRat, u2, u3, uDone, u4] ]

-- SPB4 rows (12 rows): 100% private local-only score & zero cloud leaderboard telemetry
def spb4Row (cid : String) (req : ProgressionSyncRequest) : String :=
  let dec := evaluateProgressionSync req
  let ok := progressionSyncAllowed req
  let syncOut := progressionSyncEgressBytes req
  let telOut := onboardingTelemetryEgressBytes req.state
  row [ "spb4_zero_cloud_leaderboard_telemetry"
      , cid
      , "rank_level=" ++ toString (deriveSingularityRank req.state) ++
        "|target=" ++ req.target.name ++
        "|is_rfc1918=" ++ boolStr req.isRfc1918Lan ++
        "|mtls_attested=" ++ boolStr req.lanMtlsAttested ++
        "|req_cloud_bytes=" ++ toString req.requestedCloudBytes
      , "allowed=" ++ boolStr ok ++
        "|decision=" ++ dec.name ++
        "|sync_egress_bytes=" ++ toString syncOut ++
        "|onboarding_telemetry_bytes=" ++ toString telOut ]

def spb4Rows : List String :=
  [ spb4Row "local_vault_rank1_zero_bytes_allow"      ⟨witnessRank1, .LocalEncryptedVaultOnly,   false, false, 0⟩
  , spb4Row "local_vault_rank4_zero_bytes_allow"      ⟨witnessRank4, .LocalEncryptedVaultOnly,   false, false, 0⟩
  , spb4Row "local_vault_rank7_zero_bytes_allow"      ⟨witnessRank7, .LocalEncryptedVaultOnly,   false, false, 0⟩
  , spb4Row "local_vault_nonzero_1b_cloud_reject"     ⟨witnessRank7, .LocalEncryptedVaultOnly,   false, false, 1⟩
  , spb4Row "paired_lan_rfc1918_mtls_rank7_allow"     ⟨witnessRank7, .PairedRfc1918LanMirror,    true,  true,  0⟩
  , spb4Row "paired_lan_non_rfc1918_reject"           ⟨witnessRank7, .PairedRfc1918LanMirror,    false, true,  0⟩
  , spb4Row "paired_lan_unattested_mtls_reject"       ⟨witnessRank7, .PairedRfc1918LanMirror,    true,  false, 0⟩
  , spb4Row "paired_lan_nonzero_cloud_bytes_reject"   ⟨witnessRank7, .PairedRfc1918LanMirror,    true,  true,  256⟩
  , spb4Row "cloud_leaderboard_rank1_0b_reject"       ⟨witnessRank1, .CloudLeaderboardSync,      true,  true,  0⟩
  , spb4Row "cloud_leaderboard_rank7_2048b_reject"    ⟨witnessRank7, .CloudLeaderboardSync,      true,  true,  2048⟩
  , spb4Row "analytics_beacon_rank3_0b_reject"        ⟨witnessRank3, .ThirdPartyAnalyticsBeacon, false, false, 0⟩
  , spb4Row "analytics_beacon_rank7_512b_reject"      ⟨witnessRank7, .ThirdPartyAnalyticsBeacon, true,  true,  512⟩ ]

-- SPB5 rows (16 rows): 7-rank ladder & Rank-7 `DefiningSelfSingularity` biconditional cliffs
def spb5Row (cid : String) (s : UserSovereigntyState) : String :=
  let rk := classifySingularityRank s
  let lvl := deriveSingularityRank s
  row [ "spb5_seven_rank_singularity_ladder"
      , cid
      , "p_bits=" ++ encodePrivBits s ++
        "|c_bits=" ++ encodeCapBits s ++
        "|egress_bytes=" ++ toString s.unconsentedEgressBytes ++
        "|unboxed_quarantined=" ++ boolStr s.unboxedQuarantinedModel
      , "privacy_score=" ++ toString (computePrivacyScore s) ++
        "|capability_score=" ++ toString (computeCapabilityScore s) ++
        "|rank_level=" ++ toString lvl ++
        "|rank_name=" ++ rk.name ++
        "|is_defining_singularity=" ++ boolStr (decide (lvl = 7)) ]

def spb5Rows : List String :=
  [ spb5Row "ladder_rank1_awakened_guest"             witnessRank1
  , spb5Row "ladder_rank2_bubble_keeper"              witnessRank2
  , spb5Row "ladder_rank3_sovereign_keyholder"        witnessRank3
  , spb5Row "ladder_rank4_interface_sculptor"         witnessRank4
  , spb5Row "ladder_rank5_full_silicon_navigator"     witnessRank5
  , spb5Row "ladder_rank6_hardware_skill_alchemist"   witnessRank6
  , spb5Row "ladder_rank7_defining_singularity_c90"   witnessRank7
  , spb5Row "ladder_rank7_defining_singularity_c100"  { witnessRank7 with verifiedSkillGraduated := true }
  , spb5Row "cliff_cap85_below_90_stays_rank6"        ⟨true,true,true,true,true,true,true, true,true,true,true,false,true, 0,false,0⟩
  , spb5Row "cliff_cap75_floor_hits_rank6"            ⟨true,true,true,true,true,true,true, true,true,true,true,false,false, 0,false,0⟩
  , spb5Row "cliff_priv90_missing_backup_stays_rank6" { witnessRank7 with localEncryptedBackup := false, verifiedSkillGraduated := true }
  , spb5Row "cliff_priv85_missing_burnable_rank6"     { witnessRank7 with burnableVaultVerified := false, verifiedSkillGraduated := true }
  , spb5Row "cliff_missing_model_passport_rank4"      { witnessRank7 with modelPassportsVerified := false, verifiedSkillGraduated := true }
  , spb5Row "cliff_missing_pq_human_key_rank2"        { witnessRank7 with pqHumanKeySealed := false, verifiedSkillGraduated := true }
  , spb5Row "cliff_rank7_hit_by_1b_egress_rank3"      { witnessRank7 with verifiedSkillGraduated := true, unconsentedEgressBytes := 1 }
  , spb5Row "cliff_rank7_hit_by_quarantined_rank3"    { witnessRank7 with verifiedSkillGraduated := true, unboxedQuarantinedModel := true } ]

def exportTable : String :=
  "[" ++
    ",".intercalate (spb1Rows ++ spb2Rows ++ spb3Rows ++ spb4Rows ++ spb5Rows) ++
  "]"

end SingularityProgressionBounds

#eval SingularityProgressionBounds.exportTable
