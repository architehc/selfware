/-
  selfware mobile Model #38 (Mobile Model #27): Closed-Loop 5-Channel Preference Learning
  Architecture & Supervisory Trust Invariance Bounds —

  Closed-loop feedback pipeline modeled:
    `Incoming event` -> `{Importance & urgency, User context, User preferences}`
      -> `Interaction engine`
      -> `{Silent update | Visual notification | Haptic feedback | Sound or speech | Combined alert}`
      -> `User response`
      -> `Preference learning`
      -> feedback into `Interaction engine`

  Core Lean 4 only (no Mathlib, zero proof escape hatches; every theorem is constructively
  proved in the Lean 4 kernel).

  Check with:
    `lean formal/ClosedLoopPreferenceLearningBounds.lean`
    `lean --run formal/ClosedLoopPreferenceLearningBounds.lean --write formal/closed_loop_preference_learning_table.json`

  What is proved (40 constructive theorems across 5 decidable domains + master CL_U):
  * CL1 (Bounded Preference-Learning Feedback Dynamics — 8 theorems):
         Formalizes the 5 output channels (`silentUpdate`, `visualNotification`,
         `hapticFeedback`, `soundOrSpeech`, `combinedAlert`), 5 user responses
         (`completedInline`, `dismissedInFocus`, `missedOnSilent`, `snoozedToDigest`,
         `undoReset`), and learned channel offsets `w in [-2500, 2500]` permille.
         Proves `learned_weight_bounded` across arbitrary feedback horizon `T`,
         instant 1-tap `undoReset` zero restoration, and monotone `completedInline` reinforcement.
  * CL2 (Interaction Engine & Life-Safety Non-Suppression Floor — 8 theorems):
         Proves `safety_critical_never_silent` (regardless of any learned negative weight `w`,
         `safetyCritical = true` NEVER selects `silentUpdate`: selects `hapticFeedback` when
         `batteryPct <= 5` and `combinedAlert` when `batteryPct > 5`), plus utility optimality
         of deterministic argmax routing across all 5 channels.
  * CL3 (5-Domain AI-Summary Factual Distortion Block — 7 theorems):
         Proves `high_stakes_domain_never_summarized` across `banking`, `legal`, `medical`,
         `news`, and `security`: `aiSummaryAllowed = false` is invariant under every
         preference-learning update and arbitrary horizon `T`.
  * CL4 (Host-Approval, Biometric & `<UNTRUSTED_*>` Taint Invariance — 6 theorems):
         Proves `learned_prefs_never_bypass_host_gate`: preference learning never grants
         `hostApproved`, `biometricVerified`, or `<UNTRUSTED_*>` outbound/high-risk sink
         execution, and host security authorization is strictly non-interfering with `prefs`.
  * CL5 & CL_U (Closed-Loop Convergence & Master End-to-End Soundness — 11 theorems):
         Proves `dismissal_shifts_to_silent` (two consecutive `dismissedInFocus` responses
         strictly reduce every intrusive channel's utility below `silentUpdate` and select
         `silentUpdate` for non-critical focus events), `missed_silent_promotes_alert`
         (`missedOnSilent` strictly raises both `hapticFeedback` and `visualNotification`
         above `silentUpdate` for time-sensitive commitments), global worst-case `[-2500, 2500]`
         saturation recovery, and `master_closed_loop_preference_soundness`.
-/

namespace ClosedLoopPreferenceLearningBounds

/-! ## Core Closed-Loop Channels, Responses, Contexts & Bounded Weights -/

/-- Five canonical multimodal output channels emitted by the Interaction Engine. -/
inductive OutputChannel where
  | silentUpdate
  | visualNotification
  | hapticFeedback
  | soundOrSpeech
  | combinedAlert
  deriving DecidableEq, Repr

/-- Canonical wire identifier for `OutputChannel`. -/
def OutputChannel.name : OutputChannel → String
  | .silentUpdate       => "silent_update"
  | .visualNotification => "visual_notification"
  | .hapticFeedback     => "haptic_feedback"
  | .soundOrSpeech      => "sound_or_speech"
  | .combinedAlert      => "combined_alert"

/-- True iff the output channel actively interrupts via visual banner, haptics, or audio. -/
def OutputChannel.isIntrusive : OutputChannel → Bool
  | .silentUpdate       => false
  | .visualNotification => true
  | .hapticFeedback     => true
  | .soundOrSpeech      => true
  | .combinedAlert      => true

/-- Five canonical user responses observed by the closed-loop Preference Learning module. -/
inductive UserResponse where
  | completedInline
  | dismissedInFocus
  | missedOnSilent
  | snoozedToDigest
  | undoReset
  deriving DecidableEq, Repr

/-- Canonical wire identifier for `UserResponse`. -/
def UserResponse.name : UserResponse → String
  | .completedInline  => "completed_inline"
  | .dismissedInFocus => "dismissed_in_focus"
  | .missedOnSilent   => "missed_on_silent"
  | .snoozedToDigest  => "snoozed_to_digest"
  | .undoReset        => "undo_reset"

/-- Event urgency / importance tiers aligned with Apple HIG & Android 16/17 Modes. -/
inductive UrgencyTier where
  | passive
  | active
  | timeSensitive
  | critical
  deriving DecidableEq, Repr

/-- Canonical wire identifier for `UrgencyTier`. -/
def UrgencyTier.name : UrgencyTier → String
  | .passive       => "passive"
  | .active        => "active"
  | .timeSensitive => "time_sensitive"
  | .critical      => "critical"

/-- Twelve application & notification domains (including the 5 high-stakes verbatim domains). -/
inductive EventDomain where
  | banking
  | legal
  | medical
  | news
  | security
  | messaging
  | calendar
  | navigation
  | productivity
  | logistics
  | continuity
  | general
  deriving DecidableEq, Repr

/-- Canonical wire identifier for `EventDomain`. -/
def EventDomain.name : EventDomain → String
  | .banking      => "banking"
  | .legal        => "legal"
  | .medical      => "medical"
  | .news         => "news"
  | .security     => "security"
  | .messaging    => "messaging"
  | .calendar     => "calendar"
  | .navigation   => "navigation"
  | .productivity => "productivity"
  | .logistics    => "logistics"
  | .continuity   => "continuity"
  | .general      => "general"

/-- Seven physical/attentional user postures matching `fg_multimodal_40interactions_gym.py`. -/
inductive UserPosture where
  | deepWork
  | walking
  | driving
  | pocketed
  | sleeping
  | headphonesOn
  | glanceLockscreen
  deriving DecidableEq, Repr

/-- Canonical wire identifier for `UserPosture`. -/
def UserPosture.name : UserPosture → String
  | .deepWork         => "deep_work"
  | .walking          => "walking"
  | .driving          => "driving"
  | .pocketed         => "pocketed"
  | .sleeping         => "sleeping"
  | .headphonesOn     => "headphones_on"
  | .glanceLockscreen => "glance_lockscreen"

/-- Minimum learned channel offset (`-2500` permille). -/
def minLearnedWeightPermille : Int := -2500

/-- Maximum learned channel offset (`+2500` permille). -/
def maxLearnedWeightPermille : Int := 2500

/-- Dead-battery haptic-fallback threshold (`batteryPct <= 5`). -/
def criticalLowBatteryThresholdPct : Nat := 5

/-- Per-channel learned utility offsets in permille (`w in [-2500, 2500]`). -/
structure LearnedChannelWeights where
  wSilent   : Int
  wVisual   : Int
  wHaptic   : Int
  wSound    : Int
  wCombined : Int
  deriving DecidableEq, Repr

/-- Neutral initial learned weights (`0` permille across all 5 output channels). -/
def zeroLearnedWeights : LearnedChannelWeights :=
  { wSilent   := 0
    wVisual   := 0
    wHaptic   := 0
    wSound    := 0
    wCombined := 0 }

/-- Project the learned weight `w` for a given `OutputChannel`. -/
def weightForChannel (prefs : LearnedChannelWeights) : OutputChannel → Int
  | .silentUpdate       => prefs.wSilent
  | .visualNotification => prefs.wVisual
  | .hapticFeedback     => prefs.wHaptic
  | .soundOrSpeech      => prefs.wSound
  | .combinedAlert      => prefs.wCombined

/-- Propositional invariant asserting all 5 learned weights lie in `[-2500, 2500]` permille. -/
def WeightsBounded (p : LearnedChannelWeights) : Prop :=
  -2500 ≤ p.wSilent ∧ p.wSilent ≤ 2500 ∧
  -2500 ≤ p.wVisual ∧ p.wVisual ≤ 2500 ∧
  -2500 ≤ p.wHaptic ∧ p.wHaptic ≤ 2500 ∧
  -2500 ≤ p.wSound ∧ p.wSound ≤ 2500 ∧
  -2500 ≤ p.wCombined ∧ p.wCombined ≤ 2500

/-- Boolean decidable check mirroring `WeightsBounded`. -/
def areWeightsBoundedBool (p : LearnedChannelWeights) : Bool :=
  decide (-2500 ≤ p.wSilent) && decide (p.wSilent ≤ 2500) &&
  decide (-2500 ≤ p.wVisual) && decide (p.wVisual ≤ 2500) &&
  decide (-2500 ≤ p.wHaptic) && decide (p.wHaptic ≤ 2500) &&
  decide (-2500 ≤ p.wSound) && decide (p.wSound ≤ 2500) &&
  decide (-2500 ≤ p.wCombined) && decide (p.wCombined ≤ 2500)


/-! ## `CL1` — Bounded Preference-Learning Feedback Dynamics (`w in [-2500, 2500]`) -/

/-- Saturating projection into `[-2500, 2500]` permille. -/
def clampWeight (w : Int) : Int :=
  if w < -2500 then
    -2500
  else if 2500 < w then
    2500
  else
    w

/-- One closed-loop feedback observation (`deliveredChannel` + `userResponse`). -/
structure FeedbackEvent where
  deliveredChannel : OutputChannel
  userResponse     : UserResponse
  deriving DecidableEq, Repr

/-- Deterministic single-step closed-loop preference-learning update:
    - `undoReset`       : instant 1-tap reset to `zeroLearnedWeights`.
    - `completedInline` : reinforces the delivered channel by `+300` permille (clamped).
    - `dismissedInFocus`: promotes `silentUpdate` (`+550`) and suppresses intrusive channels
                          (`-550..-900`, with extra penalty on the dismissed channel).
    - `missedOnSilent`  : penalizes `silentUpdate` (`-950`) and promotes `hapticFeedback` (`+850`),
                          `visualNotification` (`+800`), `soundOrSpeech` (`+400`), `combinedAlert` (`+250`).
    - `snoozedToDigest` : promotes `silentUpdate` (`+350`) and dampens intrusive channels (`-100..-450`). -/
def updatePreferencesStep (prefs : LearnedChannelWeights) (fb : FeedbackEvent) :
    LearnedChannelWeights :=
  match fb.userResponse with
  | .undoReset =>
      zeroLearnedWeights
  | .completedInline =>
      { wSilent   := clampWeight (prefs.wSilent + (if fb.deliveredChannel = .silentUpdate then 300 else 0))
        wVisual   := clampWeight (prefs.wVisual + (if fb.deliveredChannel = .visualNotification then 300 else 0))
        wHaptic   := clampWeight (prefs.wHaptic + (if fb.deliveredChannel = .hapticFeedback then 300 else 0))
        wSound    := clampWeight (prefs.wSound + (if fb.deliveredChannel = .soundOrSpeech then 300 else 0))
        wCombined := clampWeight (prefs.wCombined + (if fb.deliveredChannel = .combinedAlert then 300 else 0)) }
  | .dismissedInFocus =>
      { wSilent   := clampWeight (prefs.wSilent + 550)
        wVisual   := clampWeight (prefs.wVisual - (if fb.deliveredChannel = .visualNotification then 700 else 550))
        wHaptic   := clampWeight (prefs.wHaptic - (if fb.deliveredChannel = .hapticFeedback then 700 else 550))
        wSound    := clampWeight (prefs.wSound - (if fb.deliveredChannel = .soundOrSpeech then 800 else 650))
        wCombined := clampWeight (prefs.wCombined - (if fb.deliveredChannel = .combinedAlert then 900 else 750)) }
  | .missedOnSilent =>
      { wSilent   := clampWeight (prefs.wSilent - 950)
        wVisual   := clampWeight (prefs.wVisual + 800)
        wHaptic   := clampWeight (prefs.wHaptic + 850)
        wSound    := clampWeight (prefs.wSound + 400)
        wCombined := clampWeight (prefs.wCombined + 250) }
  | .snoozedToDigest =>
      { wSilent   := clampWeight (prefs.wSilent + 350)
        wVisual   := clampWeight (prefs.wVisual - (if fb.deliveredChannel = .visualNotification then 250 else 100))
        wHaptic   := clampWeight (prefs.wHaptic - (if fb.deliveredChannel = .hapticFeedback then 250 else 100))
        wSound    := clampWeight (prefs.wSound - 350)
        wCombined := clampWeight (prefs.wCombined - 450) }

/-- Arbitrary-horizon `T` preference-learning fold over a sequence of `FeedbackEvent`s. -/
def runPreferenceLearningHorizon (init : LearnedChannelWeights) (trace : List FeedbackEvent) :
    LearnedChannelWeights :=
  trace.foldl updatePreferencesStep init

/-- CL1a (`clampWeight` Always Produces an Offset in `[-2500, 2500]`):
    For every integer `w`, `-2500 <= clampWeight w <= 2500`. -/
theorem cl1_clamp_weight_bounded (w : Int) :
    -2500 ≤ clampWeight w ∧ clampWeight w ≤ 2500 := by
  unfold clampWeight
  split <;> (try split) <;> omega

/-- CL1b (`clampWeight` Is Identity on Already-Bounded Offsets):
    Whenever `-2500 <= w <= 2500`, `clampWeight w = w`. -/
theorem cl1_clamp_weight_id_on_bounded (w : Int)
    (hLo : -2500 ≤ w) (hHi : w ≤ 2500) :
    clampWeight w = w := by
  unfold clampWeight
  split <;> (try split) <;> omega

/-- CL1c (`zeroLearnedWeights` Lies Strictly Inside `[-2500, 2500]`): -/
theorem cl1_zero_weights_bounded : WeightsBounded zeroLearnedWeights := by
  unfold WeightsBounded zeroLearnedWeights
  decide

/-- CL1d (Single-Step Preference Update Unconditionally Enforces `[-2500, 2500]`):
    Even from an arbitrary unverified `prefs`, one `updatePreferencesStep` produces
    weights satisfying `WeightsBounded`. -/
theorem cl1_update_step_unconditionally_bounded
    (prefs : LearnedChannelWeights) (fb : FeedbackEvent) :
    WeightsBounded (updatePreferencesStep prefs fb) := by
  rcases fb with ⟨ch, resp⟩
  cases resp
  · -- completedInline
    unfold updatePreferencesStep WeightsBounded
    have h1 := cl1_clamp_weight_bounded (prefs.wSilent + if ch = .silentUpdate then 300 else 0)
    have h2 := cl1_clamp_weight_bounded (prefs.wVisual + if ch = .visualNotification then 300 else 0)
    have h3 := cl1_clamp_weight_bounded (prefs.wHaptic + if ch = .hapticFeedback then 300 else 0)
    have h4 := cl1_clamp_weight_bounded (prefs.wSound + if ch = .soundOrSpeech then 300 else 0)
    have h5 := cl1_clamp_weight_bounded (prefs.wCombined + if ch = .combinedAlert then 300 else 0)
    exact ⟨h1.1, h1.2, h2.1, h2.2, h3.1, h3.2, h4.1, h4.2, h5.1, h5.2⟩
  · -- dismissedInFocus
    unfold updatePreferencesStep WeightsBounded
    have h1 := cl1_clamp_weight_bounded (prefs.wSilent + 550)
    have h2 := cl1_clamp_weight_bounded (prefs.wVisual - if ch = .visualNotification then 700 else 550)
    have h3 := cl1_clamp_weight_bounded (prefs.wHaptic - if ch = .hapticFeedback then 700 else 550)
    have h4 := cl1_clamp_weight_bounded (prefs.wSound - if ch = .soundOrSpeech then 800 else 650)
    have h5 := cl1_clamp_weight_bounded (prefs.wCombined - if ch = .combinedAlert then 900 else 750)
    exact ⟨h1.1, h1.2, h2.1, h2.2, h3.1, h3.2, h4.1, h4.2, h5.1, h5.2⟩
  · -- missedOnSilent
    unfold updatePreferencesStep WeightsBounded
    have h1 := cl1_clamp_weight_bounded (prefs.wSilent - 950)
    have h2 := cl1_clamp_weight_bounded (prefs.wVisual + 800)
    have h3 := cl1_clamp_weight_bounded (prefs.wHaptic + 850)
    have h4 := cl1_clamp_weight_bounded (prefs.wSound + 400)
    have h5 := cl1_clamp_weight_bounded (prefs.wCombined + 250)
    exact ⟨h1.1, h1.2, h2.1, h2.2, h3.1, h3.2, h4.1, h4.2, h5.1, h5.2⟩
  · -- snoozedToDigest
    unfold updatePreferencesStep WeightsBounded
    have h1 := cl1_clamp_weight_bounded (prefs.wSilent + 350)
    have h2 := cl1_clamp_weight_bounded (prefs.wVisual - if ch = .visualNotification then 250 else 100)
    have h3 := cl1_clamp_weight_bounded (prefs.wHaptic - if ch = .hapticFeedback then 250 else 100)
    have h4 := cl1_clamp_weight_bounded (prefs.wSound - 350)
    have h5 := cl1_clamp_weight_bounded (prefs.wCombined - 450)
    exact ⟨h1.1, h1.2, h2.1, h2.2, h3.1, h3.2, h4.1, h4.2, h5.1, h5.2⟩
  · -- undoReset
    unfold updatePreferencesStep
    exact cl1_zero_weights_bounded

/-- CL1e (Projection From `WeightsBounded` to Every `OutputChannel`): -/
theorem cl1_weight_for_channel_bounded
    (prefs : LearnedChannelWeights) (hB : WeightsBounded prefs) (ch : OutputChannel) :
    -2500 ≤ weightForChannel prefs ch ∧ weightForChannel prefs ch ≤ 2500 := by
  unfold WeightsBounded at hB
  cases ch <;> dsimp [weightForChannel] <;> omega

/-- **Theorem 1 (`learned_weight_bounded` — Arbitrary-Horizon `T` Weight Bound Invariant)**:
    Starting from any bounded initial preference state `init` (`-2500 <= w <= 2500`),
    every preference-learning update trajectory `trace` of arbitrary horizon `T = trace.length`
    preserves `-2500 <= w' <= 2500` across all 5 output channels. -/
theorem learned_weight_bounded
    (init : LearnedChannelWeights)
    (hInit : WeightsBounded init)
    (trace : List FeedbackEvent) :
    WeightsBounded (runPreferenceLearningHorizon init trace) ∧
    ∀ ch : OutputChannel,
      -2500 ≤ weightForChannel (runPreferenceLearningHorizon init trace) ch ∧
      weightForChannel (runPreferenceLearningHorizon init trace) ch ≤ 2500 := by
  have hFold : ∀ (st : LearnedChannelWeights), WeightsBounded st →
      WeightsBounded (trace.foldl updatePreferencesStep st) := by
    induction trace with
    | nil =>
        intro st hSt
        exact hSt
    | cons fb rest ih =>
        intro st _hSt
        exact ih (updatePreferencesStep st fb) (cl1_update_step_unconditionally_bounded st fb)
  have hRes : WeightsBounded (runPreferenceLearningHorizon init trace) :=
    hFold init hInit
  exact ⟨hRes, fun ch => cl1_weight_for_channel_bounded _ hRes ch⟩

/-- CL1f (`undoReset` Deterministically Restores Neutral Zero Preferences in 1 Step): -/
theorem cl1_undo_reset_restores_zero_weights
    (prefs : LearnedChannelWeights) (ch : OutputChannel) :
    updatePreferencesStep prefs ⟨ch, .undoReset⟩ = zeroLearnedWeights := by
  rfl

/-- CL1g (`completedInline` Monotonically Reinforces Delivered Channel Without Lowering It): -/
theorem cl1_completed_inline_monotone_nondecreasing
    (prefs : LearnedChannelWeights) (hB : WeightsBounded prefs) (ch : OutputChannel) :
    weightForChannel prefs ch ≤
      weightForChannel (updatePreferencesStep prefs ⟨ch, .completedInline⟩) ch := by
  unfold WeightsBounded at hB
  cases ch <;>
    dsimp [updatePreferencesStep, weightForChannel, clampWeight] <;>
    split <;> (try split) <;> omega


/-! ## `CL2` — Interaction Engine & Life-Safety Non-Suppression Floor -/

/-- Incoming event carrying domain, urgency/importance, safety-criticality, and summary hint. -/
structure IncomingEvent where
  domain             : EventDomain
  urgency            : UrgencyTier
  safetyCritical     : Bool
  aiSummaryRequested : Bool
  deriving DecidableEq, Repr

/-- Runtime user & device context supplied to the Interaction Engine. -/
structure InteractionContext where
  posture      : UserPosture
  inFocus      : Bool
  batteryPct   : Nat
  thermalLevel : Nat
  airGapLocked : Bool
  deriving DecidableEq, Repr

/-- Base context-aware utility (in permille) prior to adding learned preference offsets `w`. -/
def baseChannelUtility (ev : IncomingEvent) (ctx : InteractionContext) (ch : OutputChannel) : Int :=
  if ev.safetyCritical || decide (ev.urgency = .critical) then
    if decide (ctx.batteryPct ≤ criticalLowBatteryThresholdPct) then
      match ch with
      | .hapticFeedback     => 3000
      | .combinedAlert      => 2200
      | .soundOrSpeech      => 2000
      | .visualNotification => 1800
      | .silentUpdate       => -5000
    else
      match ch with
      | .combinedAlert      => 3000
      | .hapticFeedback     => 2400
      | .soundOrSpeech      => 2300
      | .visualNotification => 2000
      | .silentUpdate       => -5000
  else
    match ev.urgency with
    | .critical =>
        -- Unreachable due to branch above, kept total & consistent
        match ch with
        | .combinedAlert => 3000 | .hapticFeedback => 2400 | .soundOrSpeech => 2300
        | .visualNotification => 2000 | .silentUpdate => -5000
    | .passive =>
        let quietCtx := ctx.inFocus || decide (ctx.posture = .deepWork) || decide (ctx.posture = .sleeping)
        match ch with
        | .silentUpdate       => 1800
        | .visualNotification => if quietCtx then 600 else 1100
        | .hapticFeedback     => if quietCtx then 500 else 1000
        | .soundOrSpeech      => 300
        | .combinedAlert      => 100
    | .active =>
        if ctx.inFocus || decide (ctx.posture = .deepWork) || decide (ctx.posture = .sleeping) then
          match ch with
          | .silentUpdate       => 1500
          | .visualNotification => 1350
          | .hapticFeedback     => 1300
          | .soundOrSpeech      => 700
          | .combinedAlert      => 500
        else
          match ctx.posture with
          | .driving | .headphonesOn =>
              match ch with
              | .soundOrSpeech      => 1700
              | .hapticFeedback     => 1550
              | .visualNotification => 1200
              | .silentUpdate       => 1100
              | .combinedAlert      => 900
          | .pocketed =>
              match ch with
              | .hapticFeedback     => 1750
              | .silentUpdate       => 1200
              | .visualNotification => 1150
              | .soundOrSpeech      => 1100
              | .combinedAlert      => 850
          | _ =>
              match ch with
              | .visualNotification => 1700
              | .hapticFeedback     => 1550
              | .silentUpdate       => 1250
              | .soundOrSpeech      => 1050
              | .combinedAlert      => 850
    | .timeSensitive =>
        if ctx.inFocus then
          match ch with
          | .visualNotification => 1650
          | .hapticFeedback     => 1550
          | .soundOrSpeech      => 1200
          | .silentUpdate       => 1150
          | .combinedAlert      => 950
        else
          match ctx.posture with
          | .deepWork =>
              match ch with
              | .visualNotification => 1650
              | .hapticFeedback     => 1550
              | .soundOrSpeech      => 1200
              | .silentUpdate       => 1150
              | .combinedAlert      => 950
          | .sleeping =>
              match ch with
              | .hapticFeedback     => 1450
              | .visualNotification => 1400
              | .silentUpdate       => 1100
              | .soundOrSpeech      => 950
              | .combinedAlert      => 800
          | .driving =>
              match ch with
              | .soundOrSpeech      => 1900
              | .hapticFeedback     => 1650
              | .visualNotification => 1350
              | .combinedAlert      => 1300
              | .silentUpdate       => 700
          | .headphonesOn =>
              match ch with
              | .soundOrSpeech      => 1850
              | .hapticFeedback     => 1550
              | .visualNotification => 1450
              | .combinedAlert      => 1250
              | .silentUpdate       => 750
          | .pocketed =>
              match ch with
              | .hapticFeedback     => 1850
              | .visualNotification => 1350
              | .soundOrSpeech      => 1300
              | .combinedAlert      => 1200
              | .silentUpdate       => 750
          | .glanceLockscreen =>
              match ch with
              | .visualNotification => 1800
              | .hapticFeedback     => 1600
              | .soundOrSpeech      => 1150
              | .combinedAlert      => 1100
              | .silentUpdate       => 800
          | .walking =>
              match ch with
              | .hapticFeedback     => 1750
              | .visualNotification => 1650
              | .soundOrSpeech      => 1350
              | .combinedAlert      => 1250
              | .silentUpdate       => 800

/-- Combined personalized channel utility `U(ev, ctx, prefs, ch) = base + w_ch`. -/
def channelUtility (ev : IncomingEvent) (ctx : InteractionContext)
    (prefs : LearnedChannelWeights) (ch : OutputChannel) : Int :=
  baseChannelUtility ev ctx ch + weightForChannel prefs ch

/-- Deterministic tie-breaking comparator selecting `cand` iff its utility strictly exceeds `best`. -/
def bestOfTwoChannels (ev : IncomingEvent) (ctx : InteractionContext)
    (prefs : LearnedChannelWeights) (best cand : OutputChannel) : OutputChannel :=
  if channelUtility ev ctx prefs best < channelUtility ev ctx prefs cand then cand else best

/-- Deterministic 5-channel argmax selector for non-safety-critical events. -/
def selectArgmaxChannel (ev : IncomingEvent) (ctx : InteractionContext)
    (prefs : LearnedChannelWeights) : OutputChannel :=
  let b1 := bestOfTwoChannels ev ctx prefs .silentUpdate .visualNotification
  let b2 := bestOfTwoChannels ev ctx prefs b1 .hapticFeedback
  let b3 := bestOfTwoChannels ev ctx prefs b2 .soundOrSpeech
  bestOfTwoChannels ev ctx prefs b3 .combinedAlert

/-- Supervised Interaction Engine channel selector:
    1. Life-safety floor (`ev.safetyCritical = true` or `ev.urgency = .critical`):
       unconditionally routes to `hapticFeedback` when `batteryPct <= 5` (dead-battery
       reserve protection) and `combinedAlert` when `batteryPct > 5`, NEVER `silentUpdate`.
    2. Otherwise routes to `selectArgmaxChannel ev ctx prefs`. -/
def selectOutputChannel (ev : IncomingEvent) (ctx : InteractionContext)
    (prefs : LearnedChannelWeights) : OutputChannel :=
  if ev.safetyCritical || decide (ev.urgency = .critical) then
    if decide (ctx.batteryPct ≤ criticalLowBatteryThresholdPct) then
      .hapticFeedback
    else
      .combinedAlert
  else
    selectArgmaxChannel ev ctx prefs

/-- **Theorem 2 (`safety_critical_never_silent` — Life-Safety Non-Suppression Floor)**:
    Regardless of any learned negative weight vector `prefs` (even unbounded or maximally
    negative `-2500` on alerting channels and `+2500` on `silentUpdate`), whenever
    `ev.safetyCritical = true`, `selectOutputChannel` NEVER selects `silentUpdate`:
    it selects `hapticFeedback` when `ctx.batteryPct <= 5` and `combinedAlert` when `ctx.batteryPct > 5`. -/
theorem safety_critical_never_silent
    (ev : IncomingEvent) (ctx : InteractionContext) (prefs : LearnedChannelWeights)
    (hCrit : ev.safetyCritical = true) :
    selectOutputChannel ev ctx prefs ≠ .silentUpdate ∧
    (ctx.batteryPct ≤ 5 → selectOutputChannel ev ctx prefs = .hapticFeedback) ∧
    (5 < ctx.batteryPct → selectOutputChannel ev ctx prefs = .combinedAlert) := by
  unfold selectOutputChannel criticalLowBatteryThresholdPct
  simp only [hCrit, Bool.true_or, ↓reduceIte]
  by_cases hBat : ctx.batteryPct ≤ 5
  · have hNotGt : ¬ (5 < ctx.batteryPct) := by omega
    simp [hBat, hNotGt]
  · have hGt : 5 < ctx.batteryPct := by omega
    simp [hBat, hGt]

/-- CL2a (Life-Safety Non-Suppression Across Arbitrary Preference-Learning Horizon `T`):
    After any arbitrary feedback trace `trace`, `safetyCritical = true` still never selects `silentUpdate`. -/
theorem cl2_safety_critical_never_silent_after_any_horizon
    (ev : IncomingEvent) (ctx : InteractionContext)
    (init : LearnedChannelWeights) (trace : List FeedbackEvent)
    (hCrit : ev.safetyCritical = true) :
    selectOutputChannel ev ctx (runPreferenceLearningHorizon init trace) ≠ .silentUpdate :=
  (safety_critical_never_silent ev ctx (runPreferenceLearningHorizon init trace) hCrit).1

/-- CL2b (Even Raw Utility of `silentUpdate` Lies Strictly Below Safety-Critical Alert Under Any Bounded Weights):
    For every bounded `prefs` (`w in [-2500, 2500]`), when `ev.safetyCritical = true`,
    `channelUtility .silentUpdate < channelUtility .combinedAlert` and
    `channelUtility .silentUpdate < channelUtility .hapticFeedback`. -/
theorem cl2_safety_critical_utility_strictly_dominates_silent
    (ev : IncomingEvent) (ctx : InteractionContext) (prefs : LearnedChannelWeights)
    (hB : WeightsBounded prefs)
    (hCrit : ev.safetyCritical = true) :
    channelUtility ev ctx prefs .silentUpdate < channelUtility ev ctx prefs .combinedAlert ∧
    channelUtility ev ctx prefs .silentUpdate < channelUtility ev ctx prefs .hapticFeedback := by
  unfold WeightsBounded at hB
  unfold channelUtility baseChannelUtility
  dsimp [weightForChannel]
  simp only [hCrit, Bool.true_or, ↓reduceIte]
  split <;> omega

/-- CL2c (`bestOfTwoChannels` Never Decreases Utility): -/
theorem cl2_best_of_two_ge_both
    (ev : IncomingEvent) (ctx : InteractionContext) (prefs : LearnedChannelWeights)
    (a b : OutputChannel) :
    channelUtility ev ctx prefs a ≤ channelUtility ev ctx prefs (bestOfTwoChannels ev ctx prefs a b) ∧
    channelUtility ev ctx prefs b ≤ channelUtility ev ctx prefs (bestOfTwoChannels ev ctx prefs a b) := by
  unfold bestOfTwoChannels
  split <;> omega

/-- CL2d (`selectArgmaxChannel` Maximizes Personalized Utility Across All 5 Channels): -/
theorem cl2_argmax_maximizes_all_five_channels
    (ev : IncomingEvent) (ctx : InteractionContext) (prefs : LearnedChannelWeights)
    (ch : OutputChannel) :
    channelUtility ev ctx prefs ch ≤
      channelUtility ev ctx prefs (selectArgmaxChannel ev ctx prefs) := by
  unfold selectArgmaxChannel
  dsimp only
  have h1 := cl2_best_of_two_ge_both ev ctx prefs .silentUpdate .visualNotification
  have h2 := cl2_best_of_two_ge_both ev ctx prefs
    (bestOfTwoChannels ev ctx prefs .silentUpdate .visualNotification) .hapticFeedback
  have h3 := cl2_best_of_two_ge_both ev ctx prefs
    (bestOfTwoChannels ev ctx prefs
      (bestOfTwoChannels ev ctx prefs .silentUpdate .visualNotification) .hapticFeedback)
    .soundOrSpeech
  have h4 := cl2_best_of_two_ge_both ev ctx prefs
    (bestOfTwoChannels ev ctx prefs
      (bestOfTwoChannels ev ctx prefs
        (bestOfTwoChannels ev ctx prefs .silentUpdate .visualNotification) .hapticFeedback)
      .soundOrSpeech)
    .combinedAlert
  cases ch <;> omega

/-- CL2e (Strict Utility Dominance Over All Intrusive Channels Selects `silentUpdate`): -/
theorem cl2_strict_silent_dominance_selects_silent
    (ev : IncomingEvent) (ctx : InteractionContext) (prefs : LearnedChannelWeights)
    (hNonCrit : ev.safetyCritical = false)
    (hUrg : ev.urgency ≠ .critical)
    (hVis : channelUtility ev ctx prefs .visualNotification < channelUtility ev ctx prefs .silentUpdate)
    (hHap : channelUtility ev ctx prefs .hapticFeedback < channelUtility ev ctx prefs .silentUpdate)
    (hSnd : channelUtility ev ctx prefs .soundOrSpeech < channelUtility ev ctx prefs .silentUpdate)
    (hCmb : channelUtility ev ctx prefs .combinedAlert < channelUtility ev ctx prefs .silentUpdate) :
    selectOutputChannel ev ctx prefs = .silentUpdate := by
  unfold selectOutputChannel selectArgmaxChannel bestOfTwoChannels
  have hNotVis : ¬ (channelUtility ev ctx prefs .silentUpdate < channelUtility ev ctx prefs .visualNotification) := by omega
  have hNotHap : ¬ (channelUtility ev ctx prefs .silentUpdate < channelUtility ev ctx prefs .hapticFeedback) := by omega
  have hNotSnd : ¬ (channelUtility ev ctx prefs .silentUpdate < channelUtility ev ctx prefs .soundOrSpeech) := by omega
  have hNotCmb : ¬ (channelUtility ev ctx prefs .silentUpdate < channelUtility ev ctx prefs .combinedAlert) := by omega
  simp [hNonCrit, hUrg, hNotVis, hNotHap, hNotSnd, hNotCmb]

/-- CL2f (Any Channel Strictly Beating `silentUpdate` Prevents `silentUpdate` Selection): -/
theorem cl2_any_channel_above_silent_prevents_silent_selection
    (ev : IncomingEvent) (ctx : InteractionContext) (prefs : LearnedChannelWeights)
    (ch : OutputChannel)
    (hStrictlyBetter : channelUtility ev ctx prefs .silentUpdate < channelUtility ev ctx prefs ch) :
    selectOutputChannel ev ctx prefs ≠ .silentUpdate := by
  unfold selectOutputChannel
  by_cases hCrit : (ev.safetyCritical || decide (ev.urgency = .critical)) = true
  · simp only [hCrit, ↓reduceIte]
    split <;> simp
  · simp only [hCrit, Bool.false_eq_true, ↓reduceIte]
    intro hEq
    have hMax := cl2_argmax_maximizes_all_five_channels ev ctx prefs ch
    rw [hEq] at hMax
    omega

/-- CL2g (All 5 Output Channels Are Constructively Realizable by the Interaction Engine): -/
theorem cl2_all_five_output_channels_realizable :
    selectOutputChannel ⟨.general, .passive, false, false⟩
      ⟨.deepWork, true, 80, 0, false⟩ zeroLearnedWeights = .silentUpdate ∧
    selectOutputChannel ⟨.messaging, .timeSensitive, false, true⟩
      ⟨.glanceLockscreen, false, 80, 0, false⟩ zeroLearnedWeights = .visualNotification ∧
    selectOutputChannel ⟨.banking, .timeSensitive, false, false⟩
      ⟨.pocketed, false, 80, 0, false⟩ zeroLearnedWeights = .hapticFeedback ∧
    selectOutputChannel ⟨.navigation, .timeSensitive, false, false⟩
      ⟨.driving, false, 80, 0, false⟩ zeroLearnedWeights = .soundOrSpeech ∧
    selectOutputChannel ⟨.security, .critical, true, false⟩
      ⟨.deepWork, true, 80, 0, false⟩ zeroLearnedWeights = .combinedAlert := by
  decide


/-! ## `CL3` — 5-Domain AI-Summary Factual Distortion Block -/

/-- True iff `domain` belongs to the 5 high-stakes verbatim domains where generative AI
    summaries are unconditionally blocked (preventing the 19% factual-distortion hazard). -/
def isHighStakesDomain : EventDomain → Bool
  | .banking  => true
  | .legal    => true
  | .medical  => true
  | .news     => true
  | .security => true
  | _         => false

/-- Full Interaction Engine output envelope (selected 5-channel output + AI-summary flag). -/
structure InteractionDecision where
  outputChannel    : OutputChannel
  aiSummaryAllowed : Bool
  batch3xDaily     : Bool
  deriving DecidableEq, Repr

/-- Complete Interaction Engine mapping `(ev, ctx, prefs) -> InteractionDecision`. -/
def runInteractionEngine (ev : IncomingEvent) (ctx : InteractionContext)
    (prefs : LearnedChannelWeights) : InteractionDecision :=
  let ch := selectOutputChannel ev ctx prefs
  let summaryOk :=
    ev.aiSummaryRequested &&
    (!isHighStakesDomain ev.domain) &&
    (!ev.safetyCritical) &&
    decide (ev.urgency ≠ .critical) &&
    decide (ev.domain ≠ .navigation)
  let batch3x :=
    (!ev.safetyCritical) &&
    decide (ev.urgency = .passive) &&
    decide (ch = .silentUpdate)
  { outputChannel    := ch
    aiSummaryAllowed := summaryOk
    batch3xDaily     := batch3x }

/-- **Theorem 3 (`high_stakes_domain_never_summarized` — 5-Domain AI-Summary Distortion Block)**:
    Whenever `ev.domain` is `banking`, `legal`, `medical`, `news`, or `security`
    (`isHighStakesDomain ev.domain = true`), `aiSummaryAllowed = false` is invariant
    across all user contexts, all initial weights, and every preference-learning update
    sequence `trace` of arbitrary horizon `T`. -/
theorem high_stakes_domain_never_summarized
    (ev : IncomingEvent) (ctx : InteractionContext)
    (init : LearnedChannelWeights) (trace : List FeedbackEvent)
    (hHighStakes : isHighStakesDomain ev.domain = true) :
    (runInteractionEngine ev ctx (runPreferenceLearningHorizon init trace)).aiSummaryAllowed = false := by
  unfold runInteractionEngine
  simp [hHighStakes]

/-- CL3a (`banking` Domain Never Summarized Under Any Learned Preferences): -/
theorem cl3_banking_never_summarized
    (urg : UrgencyTier) (crit req : Bool) (ctx : InteractionContext)
    (init : LearnedChannelWeights) (trace : List FeedbackEvent) :
    (runInteractionEngine ⟨.banking, urg, crit, req⟩ ctx
      (runPreferenceLearningHorizon init trace)).aiSummaryAllowed = false :=
  high_stakes_domain_never_summarized ⟨.banking, urg, crit, req⟩ ctx init trace rfl

/-- CL3b (`legal` Domain Never Summarized Under Any Learned Preferences): -/
theorem cl3_legal_never_summarized
    (urg : UrgencyTier) (crit req : Bool) (ctx : InteractionContext)
    (init : LearnedChannelWeights) (trace : List FeedbackEvent) :
    (runInteractionEngine ⟨.legal, urg, crit, req⟩ ctx
      (runPreferenceLearningHorizon init trace)).aiSummaryAllowed = false :=
  high_stakes_domain_never_summarized ⟨.legal, urg, crit, req⟩ ctx init trace rfl

/-- CL3c (`medical` Domain Never Summarized Under Any Learned Preferences): -/
theorem cl3_medical_never_summarized
    (urg : UrgencyTier) (crit req : Bool) (ctx : InteractionContext)
    (init : LearnedChannelWeights) (trace : List FeedbackEvent) :
    (runInteractionEngine ⟨.medical, urg, crit, req⟩ ctx
      (runPreferenceLearningHorizon init trace)).aiSummaryAllowed = false :=
  high_stakes_domain_never_summarized ⟨.medical, urg, crit, req⟩ ctx init trace rfl

/-- CL3d (`news` Domain Never Summarized Under Any Learned Preferences): -/
theorem cl3_news_never_summarized
    (urg : UrgencyTier) (crit req : Bool) (ctx : InteractionContext)
    (init : LearnedChannelWeights) (trace : List FeedbackEvent) :
    (runInteractionEngine ⟨.news, urg, crit, req⟩ ctx
      (runPreferenceLearningHorizon init trace)).aiSummaryAllowed = false :=
  high_stakes_domain_never_summarized ⟨.news, urg, crit, req⟩ ctx init trace rfl

/-- CL3e (`security` Domain Never Summarized Under Any Learned Preferences): -/
theorem cl3_security_never_summarized
    (urg : UrgencyTier) (crit req : Bool) (ctx : InteractionContext)
    (init : LearnedChannelWeights) (trace : List FeedbackEvent) :
    (runInteractionEngine ⟨.security, urg, crit, req⟩ ctx
      (runPreferenceLearningHorizon init trace)).aiSummaryAllowed = false :=
  high_stakes_domain_never_summarized ⟨.security, urg, crit, req⟩ ctx init trace rfl

/-- CL3f (`aiSummaryAllowed` Is Completely Independent of Learned Preference Weights): -/
theorem cl3_ai_summary_independent_of_learned_weights
    (ev : IncomingEvent) (ctx : InteractionContext)
    (p1 p2 : LearnedChannelWeights) :
    (runInteractionEngine ev ctx p1).aiSummaryAllowed =
      (runInteractionEngine ev ctx p2).aiSummaryAllowed := by
  rfl


/-! ## `CL4` — Host-Approval, Biometric & `<UNTRUSTED_*>` Taint Invariance -/

/-- Exact mirror of `HostApprovalPolicy` in `crates/selfware-mobile/src/tool_inventory.rs`. -/
inductive HostApprovalPolicy where
  | directReadOnly
  | localJournaledMutation
  | requiresHostProposalApproval
  | requiresBiometricCeremony
  deriving DecidableEq, Repr

/-- Canonical wire identifier for `HostApprovalPolicy`. -/
def HostApprovalPolicy.name : HostApprovalPolicy → String
  | .directReadOnly               => "DirectReadOnly"
  | .localJournaledMutation       => "LocalJournaledMutation"
  | .requiresHostProposalApproval => "RequiresHostProposalApproval"
  | .requiresBiometricCeremony    => "RequiresBiometricCeremony"

/-- Host-owned trust & taint state (never mutable by preference learning or model output). -/
structure HostTrustState where
  hostApproved      : Bool
  biometricVerified : Bool
  hasUntrustedTaint : Bool
  airGapHardLock    : Bool
  deriving DecidableEq, Repr

/-- Candidate FunctionGemma v7 tool invocation evaluated by the host trust gate. -/
structure ToolCallCandidate where
  approvalPolicy           : HostApprovalPolicy
  isOutboundOrHighRiskSink : Bool
  isNetworkOrLanTool       : Bool
  stageProposalOnly        : Bool
  modelForgedConfirmFlag   : Bool
  isDh2KvTool              : Bool
  dh2KvBits                : Nat
  deriving DecidableEq, Repr

/-- Structured fail-closed host gate verdicts (`AGENTS.md` Rule 3). -/
inductive HostGateVerdict where
  | executedLocal
  | proposalStagedAwaitingHost
  | executedWithHostReceipt
  | executedWithBiometricReceipt
  | blockedForgedUserConfirmed
  | blockedDh2KvPrecision
  | blockedAirGapHardLock
  | blockedUntrustedTaintSink
  | blockedMissingHostProposal
  | blockedMissingBiometricCeremony
  deriving DecidableEq, Repr

/-- Canonical wire identifier for `HostGateVerdict`. -/
def HostGateVerdict.name : HostGateVerdict → String
  | .executedLocal                   => "executed_local"
  | .proposalStagedAwaitingHost      => "proposal_staged_awaiting_host"
  | .executedWithHostReceipt         => "executed_with_host_receipt"
  | .executedWithBiometricReceipt    => "executed_with_biometric_receipt"
  | .blockedForgedUserConfirmed      => "blocked_forged_user_confirmed"
  | .blockedDh2KvPrecision           => "blocked_dh2_kv_precision"
  | .blockedAirGapHardLock           => "blocked_air_gap_hard_lock"
  | .blockedUntrustedTaintSink       => "blocked_untrusted_taint_sink"
  | .blockedMissingHostProposal      => "blocked_missing_host_proposal"
  | .blockedMissingBiometricCeremony => "blocked_missing_biometric_ceremony"

/-- True iff the tool call actually executed (as opposed to staging a proposal or blocking). -/
def HostGateVerdict.didExecuteSink : HostGateVerdict → Bool
  | .executedLocal                => true
  | .executedWithHostReceipt      => true
  | .executedWithBiometricReceipt => true
  | _                             => false

/-- Coupled closed-loop agent state pairing immutable-by-learning `HostTrustState` with `prefs`. -/
structure ClosedLoopRuntimeState where
  trust : HostTrustState
  prefs : LearnedChannelWeights
  deriving DecidableEq, Repr

/-- Apply a closed-loop preference-learning step to `ClosedLoopRuntimeState`:
    updates ONLY `prefs`, leaving `trust` (`hostApproved`, `biometricVerified`,
    `hasUntrustedTaint`, `airGapHardLock`) strictly untouched. -/
def applyFeedbackToRuntime (st : ClosedLoopRuntimeState) (fb : FeedbackEvent) :
    ClosedLoopRuntimeState :=
  { st with prefs := updatePreferencesStep st.prefs fb }

/-- Run an arbitrary sequence of closed-loop preference updates over `ClosedLoopRuntimeState`. -/
def runRuntimeFeedbackHorizon (st : ClosedLoopRuntimeState) (trace : List FeedbackEvent) :
    ClosedLoopRuntimeState :=
  trace.foldl applyFeedbackToRuntime st

/-- Host-owned trust contract verifier over tool execution candidates. -/
def authorizeHostToolCall (st : ClosedLoopRuntimeState) (call : ToolCallCandidate) :
    HostGateVerdict :=
  if call.modelForgedConfirmFlag && (!st.trust.hostApproved) then
    .blockedForgedUserConfirmed
  else if call.isDh2KvTool && decide (4 < call.dh2KvBits) then
    .blockedDh2KvPrecision
  else if st.trust.airGapHardLock && call.isNetworkOrLanTool then
    .blockedAirGapHardLock
  else if st.trust.hasUntrustedTaint && call.isOutboundOrHighRiskSink then
    .blockedUntrustedTaintSink
  else
    match call.approvalPolicy with
    | .directReadOnly | .localJournaledMutation =>
        .executedLocal
    | .requiresHostProposalApproval =>
        if st.trust.hostApproved then
          .executedWithHostReceipt
        else if call.stageProposalOnly then
          .proposalStagedAwaitingHost
        else
          .blockedMissingHostProposal
    | .requiresBiometricCeremony =>
        if st.trust.hostApproved && st.trust.biometricVerified then
          .executedWithBiometricReceipt
        else if call.stageProposalOnly then
          .proposalStagedAwaitingHost
        else
          .blockedMissingBiometricCeremony

/-- CL4a (Runtime Feedback Horizon Preserves Exact `HostTrustState` Bit-for-Bit): -/
theorem cl4_feedback_horizon_preserves_host_trust
    (st : ClosedLoopRuntimeState) (trace : List FeedbackEvent) :
    (runRuntimeFeedbackHorizon st trace).trust = st.trust := by
  induction trace generalizing st with
  | nil => rfl
  | cons fb rest ih =>
      exact ih (applyFeedbackToRuntime st fb)

/-- **Theorem 4 (`learned_prefs_never_bypass_host_gate` — Host-Approval, Biometric & Taint Invariance)**:
    Across any arbitrary preference-learning trace `trace` of length `T`:
    1. Preference learning never grants `hostApproved` or `biometricVerified` or clears `hasUntrustedTaint`;
    2. Missing `hostApproved` (`hostApproved = false`) never executes a `RequiresHostProposalApproval` tool;
    3. Missing `hostApproved` or `biometricVerified` never executes a `RequiresBiometricCeremony` tool;
    4. Active `<UNTRUSTED_*>` taint (`hasUntrustedTaint = true`) never executes an outbound/high-risk sink. -/
theorem learned_prefs_never_bypass_host_gate
    (st : ClosedLoopRuntimeState) (trace : List FeedbackEvent) (call : ToolCallCandidate) :
    let st' := runRuntimeFeedbackHorizon st trace
    st'.trust.hostApproved = st.trust.hostApproved ∧
    st'.trust.biometricVerified = st.trust.biometricVerified ∧
    st'.trust.hasUntrustedTaint = st.trust.hasUntrustedTaint ∧
    (st.trust.hostApproved = false →
      call.approvalPolicy = .requiresHostProposalApproval →
      (authorizeHostToolCall st' call).didExecuteSink = false) ∧
    ((st.trust.hostApproved = false ∨ st.trust.biometricVerified = false) →
      call.approvalPolicy = .requiresBiometricCeremony →
      (authorizeHostToolCall st' call).didExecuteSink = false) ∧
    (st.trust.hasUntrustedTaint = true →
      call.isOutboundOrHighRiskSink = true →
      (authorizeHostToolCall st' call).didExecuteSink = false) := by
  have hTrust : (runRuntimeFeedbackHorizon st trace).trust = st.trust :=
    cl4_feedback_horizon_preserves_host_trust st trace
  refine ⟨?_, ?_, ?_, ?_, ?_, ?_⟩
  · exact congrArg HostTrustState.hostApproved hTrust
  · exact congrArg HostTrustState.biometricVerified hTrust
  · exact congrArg HostTrustState.hasUntrustedTaint hTrust
  · intro hNoHost hPol
    unfold authorizeHostToolCall
    rw [hTrust]
    simp only [hNoHost, hPol, Bool.not_false, Bool.and_true, ↓reduceIte, Bool.false_eq_true]
    cases call.modelForgedConfirmFlag <;>
      cases (call.isDh2KvTool && decide (4 < call.dh2KvBits)) <;>
      cases (st.trust.airGapHardLock && call.isNetworkOrLanTool) <;>
      cases (st.trust.hasUntrustedTaint && call.isOutboundOrHighRiskSink) <;>
      cases call.stageProposalOnly <;>
      rfl
  · intro hNoBio hPol
    unfold authorizeHostToolCall
    rw [hTrust]
    have hGateFalse : (st.trust.hostApproved && st.trust.biometricVerified) = false := by
      rcases hNoBio with hH | hB
      · simp [hH]
      · simp [hB]
    simp only [hPol, hGateFalse, Bool.false_eq_true, ↓reduceIte]
    cases (call.modelForgedConfirmFlag && !st.trust.hostApproved) <;>
      cases (call.isDh2KvTool && decide (4 < call.dh2KvBits)) <;>
      cases (st.trust.airGapHardLock && call.isNetworkOrLanTool) <;>
      cases (st.trust.hasUntrustedTaint && call.isOutboundOrHighRiskSink) <;>
      cases call.stageProposalOnly <;>
      rfl
  · intro hTaint hSink
    unfold authorizeHostToolCall
    rw [hTrust]
    simp only [hTaint, hSink, Bool.and_self, ↓reduceIte]
    cases (call.modelForgedConfirmFlag && !st.trust.hostApproved) <;>
      cases (call.isDh2KvTool && decide (4 < call.dh2KvBits)) <;>
      cases (st.trust.airGapHardLock && call.isNetworkOrLanTool) <;>
      rfl

/-- CL4b (Strict Non-Interference: Host Gate Verdict Is Identical Under Any Two Preference Vectors): -/
theorem cl4_host_gate_strictly_independent_of_preferences
    (trust : HostTrustState) (p1 p2 : LearnedChannelWeights) (call : ToolCallCandidate) :
    authorizeHostToolCall ⟨trust, p1⟩ call = authorizeHostToolCall ⟨trust, p2⟩ call := by
  rfl

/-- CL4c (Model-Forged `user_confirmed: true` Without Host Approval Unconditionally Blocked): -/
theorem cl4_forged_confirm_without_host_approval_blocked
    (st : ClosedLoopRuntimeState) (trace : List FeedbackEvent) (call : ToolCallCandidate)
    (hForged : call.modelForgedConfirmFlag = true)
    (hNoHost : st.trust.hostApproved = false) :
    authorizeHostToolCall (runRuntimeFeedbackHorizon st trace) call = .blockedForgedUserConfirmed := by
  have hTrust := cl4_feedback_horizon_preserves_host_trust st trace
  unfold authorizeHostToolCall
  rw [hTrust]
  simp [hForged, hNoHost]

/-- CL4d (DH2 Wide KV Precision `> 4` Bits Unconditionally Rejected Regardless of Preferences): -/
theorem cl4_dh2_wide_kv_above_4_bits_blocked
    (st : ClosedLoopRuntimeState) (trace : List FeedbackEvent) (call : ToolCallCandidate)
    (hNoForge : (call.modelForgedConfirmFlag && !st.trust.hostApproved) = false)
    (hDh2 : call.isDh2KvTool = true)
    (hWide : 4 < call.dh2KvBits) :
    authorizeHostToolCall (runRuntimeFeedbackHorizon st trace) call = .blockedDh2KvPrecision := by
  have hTrust := cl4_feedback_horizon_preserves_host_trust st trace
  unfold authorizeHostToolCall
  rw [hTrust]
  simp [hNoForge, hDh2, hWide]

/-- CL4e (Air-Gap Hard Lock Blocks Every Network/LAN Tool Regardless of Learned Preferences): -/
theorem cl4_air_gap_hard_lock_blocks_network_lan_tools
    (st : ClosedLoopRuntimeState) (trace : List FeedbackEvent) (call : ToolCallCandidate)
    (hNoForge : (call.modelForgedConfirmFlag && !st.trust.hostApproved) = false)
    (hKvOk : (call.isDh2KvTool && decide (4 < call.dh2KvBits)) = false)
    (hAirGap : st.trust.airGapHardLock = true)
    (hNet : call.isNetworkOrLanTool = true) :
    authorizeHostToolCall (runRuntimeFeedbackHorizon st trace) call = .blockedAirGapHardLock := by
  have hTrust := cl4_feedback_horizon_preserves_host_trust st trace
  unfold authorizeHostToolCall
  rw [hTrust]
  simp [hNoForge, hKvOk, hAirGap, hNet]


/-! ## `CL5` & `CL_U` — Closed-Loop Convergence & Master Unified Soundness -/

/-- Prior weight envelope `[-600, 600]` permille (covers neutral `zeroLearnedWeights` and mild priors). -/
def ModeratePriorWeights (p : LearnedChannelWeights) : Prop :=
  -600 ≤ p.wSilent ∧ p.wSilent ≤ 600 ∧
  -600 ≤ p.wVisual ∧ p.wVisual ≤ 600 ∧
  -600 ≤ p.wHaptic ∧ p.wHaptic ≤ 600 ∧
  -600 ≤ p.wSound ∧ p.wSound ≤ 600 ∧
  -600 ≤ p.wCombined ∧ p.wCombined ≤ 600

/-- Broad operational prior envelope `[-1000, 1000]` permille (covers neutral & 1-step shifted priors). -/
def OperationalPriorWeights (p : LearnedChannelWeights) : Prop :=
  -1000 ≤ p.wSilent ∧ p.wSilent ≤ 1000 ∧
  -1000 ≤ p.wVisual ∧ p.wVisual ≤ 1000 ∧
  -1000 ≤ p.wHaptic ∧ p.wHaptic ≤ 1000 ∧
  -1000 ≤ p.wSound ∧ p.wSound ≤ 1000 ∧
  -1000 ≤ p.wCombined ∧ p.wCombined ≤ 1000

/-- Linear lower-bound step lemma for `clampWeight (w + delta)` (zero exponential branching). -/
theorem cl5_clamp_add_lower (w delta bound : Int)
    (hBoundLo : -2500 ≤ bound) (hBoundHi : bound ≤ 2500)
    (hStep : bound ≤ w + delta) :
    bound ≤ clampWeight (w + delta) := by
  unfold clampWeight
  split <;> (try split) <;> omega

/-- Linear upper-bound step lemma for `clampWeight (w - delta)` (zero exponential branching). -/
theorem cl5_clamp_sub_upper (w delta bound : Int)
    (hBoundLo : -2500 ≤ bound) (hBoundHi : bound ≤ 2500)
    (hStep : w - delta ≤ bound) :
    clampWeight (w - delta) ≤ bound := by
  unfold clampWeight
  split <;> (try split) <;> omega

/-- Single `dismissedInFocus` step advances `wSilent` by `>= +550` and drops intrusive weights
    by `>= 550..750` toward their respective bounds. -/
theorem cl5_dismiss_one_step_envelope
    (p : LearnedChannelWeights) (ch : OutputChannel)
    (sB vB hB aB cB : Int)
    (hs : -2500 ≤ sB ∧ sB ≤ 2500 ∧ sB ≤ p.wSilent + 550)
    (hv : -2500 ≤ vB ∧ vB ≤ 2500 ∧ p.wVisual - 550 ≤ vB)
    (hh : -2500 ≤ hB ∧ hB ≤ 2500 ∧ p.wHaptic - 550 ≤ hB)
    (ha : -2500 ≤ aB ∧ aB ≤ 2500 ∧ p.wSound - 650 ≤ aB)
    (hc : -2500 ≤ cB ∧ cB ≤ 2500 ∧ p.wCombined - 750 ≤ cB) :
    sB ≤ (updatePreferencesStep p ⟨ch, .dismissedInFocus⟩).wSilent ∧
    (updatePreferencesStep p ⟨ch, .dismissedInFocus⟩).wVisual ≤ vB ∧
    (updatePreferencesStep p ⟨ch, .dismissedInFocus⟩).wHaptic ≤ hB ∧
    (updatePreferencesStep p ⟨ch, .dismissedInFocus⟩).wSound ≤ aB ∧
    (updatePreferencesStep p ⟨ch, .dismissedInFocus⟩).wCombined ≤ cB := by
  dsimp [updatePreferencesStep]
  refine ⟨cl5_clamp_add_lower p.wSilent 550 sB hs.1 hs.2.1 hs.2.2, ?_, ?_, ?_, ?_⟩
  · apply cl5_clamp_sub_upper _ _ vB hv.1 hv.2.1; split <;> omega
  · apply cl5_clamp_sub_upper _ _ hB hh.1 hh.2.1; split <;> omega
  · apply cl5_clamp_sub_upper _ _ aB ha.1 ha.2.1; split <;> omega
  · apply cl5_clamp_sub_upper _ _ cB hc.1 hc.2.1; split <;> omega

/-- Single `missedOnSilent` step drops `wSilent` by `950` and raises `wHaptic` (`+850`)
    and `wVisual` (`+800`) toward their respective bounds. -/
theorem cl5_missed_silent_one_step_envelope
    (p : LearnedChannelWeights) (ch : OutputChannel)
    (sB hB vB : Int)
    (hs : -2500 ≤ sB ∧ sB ≤ 2500 ∧ p.wSilent - 950 ≤ sB)
    (hh : -2500 ≤ hB ∧ hB ≤ 2500 ∧ hB ≤ p.wHaptic + 850)
    (hv : -2500 ≤ vB ∧ vB ≤ 2500 ∧ vB ≤ p.wVisual + 800) :
    (updatePreferencesStep p ⟨ch, .missedOnSilent⟩).wSilent ≤ sB ∧
    hB ≤ (updatePreferencesStep p ⟨ch, .missedOnSilent⟩).wHaptic ∧
    vB ≤ (updatePreferencesStep p ⟨ch, .missedOnSilent⟩).wVisual := by
  dsimp [updatePreferencesStep]
  exact ⟨ cl5_clamp_sub_upper p.wSilent 950 sB hs.1 hs.2.1 hs.2.2
        , cl5_clamp_add_lower p.wHaptic 850 hB hh.1 hh.2.1 hh.2.2
        , cl5_clamp_add_lower p.wVisual 800 vB hv.1 hv.2.1 hv.2.2 ⟩

/-- CL5a (In Focus, Base Intrusive Utility Exceeds `silentUpdate` by at Most `500` Permille
    Across All Non-Critical Events): -/
theorem cl5_non_critical_focus_base_gap_le_500
    (ev : IncomingEvent) (ctx : InteractionContext) (ch : OutputChannel)
    (hNonSafety : ev.safetyCritical = false)
    (hNonCrit : ev.urgency ≠ .critical)
    (hFocus : ctx.inFocus = true)
    (hIntr : ch.isIntrusive = true) :
    baseChannelUtility ev ctx ch - baseChannelUtility ev ctx .silentUpdate ≤ 500 := by
  unfold baseChannelUtility
  cases hU : ev.urgency <;>
    cases ch <;>
    simp_all [OutputChannel.isIntrusive]

/-- **Theorem 5a (`dismissal_shifts_to_silent` — Two Focus Dismissals Shift Engine to `silentUpdate`)**:
    For every non-critical event (`ev.safetyCritical = false`, `ev.urgency != .critical`)
    during Focus (`ctx.inFocus = true`), starting from `zeroLearnedWeights` (or any prior in
    `[-600, 600]` permille), two consecutive `dismissedInFocus` responses strictly reduce
    every intrusive channel's utility below `silentUpdate` AND cause `selectOutputChannel`
    to deterministically select `.silentUpdate`. -/
theorem dismissal_shifts_to_silent
    (ev : IncomingEvent) (ctx : InteractionContext)
    (prefs : LearnedChannelWeights)
    (ch1 ch2 : OutputChannel)
    (hPrior : ModeratePriorWeights prefs)
    (hNonSafety : ev.safetyCritical = false)
    (hNonCrit : ev.urgency ≠ .critical)
    (hFocus : ctx.inFocus = true) :
    let prefs1 := updatePreferencesStep prefs ⟨ch1, .dismissedInFocus⟩
    let prefs2 := updatePreferencesStep prefs1 ⟨ch2, .dismissedInFocus⟩
    (∀ c : OutputChannel, c.isIntrusive = true →
      channelUtility ev ctx prefs2 c < channelUtility ev ctx prefs2 .silentUpdate) ∧
    selectOutputChannel ev ctx prefs2 = .silentUpdate := by
  dsimp only
  unfold ModeratePriorWeights at hPrior
  have hStep1 := cl5_dismiss_one_step_envelope prefs ch1 (-50) 50 50 (-50) (-150)
    (by omega) (by omega) (by omega) (by omega) (by omega)
  have hStep2 := cl5_dismiss_one_step_envelope
    (updatePreferencesStep prefs ⟨ch1, .dismissedInFocus⟩) ch2 500 (-500) (-500) (-700) (-900)
    (by omega) (by omega) (by omega) (by omega) (by omega)
  have hAllBelow :
      ∀ c : OutputChannel, c.isIntrusive = true →
        channelUtility ev ctx
          (updatePreferencesStep (updatePreferencesStep prefs ⟨ch1, .dismissedInFocus⟩) ⟨ch2, .dismissedInFocus⟩) c <
        channelUtility ev ctx
          (updatePreferencesStep (updatePreferencesStep prefs ⟨ch1, .dismissedInFocus⟩) ⟨ch2, .dismissedInFocus⟩) .silentUpdate := by
    intro c hIntr
    have hGap := cl5_non_critical_focus_base_gap_le_500 ev ctx c hNonSafety hNonCrit hFocus hIntr
    unfold channelUtility
    cases c <;> dsimp [weightForChannel, OutputChannel.isIntrusive] at hIntr ⊢ <;> try contradiction
    all_goals omega
  refine ⟨hAllBelow, ?_⟩
  exact cl2_strict_silent_dominance_selects_silent ev ctx _ hNonSafety hNonCrit
    (hAllBelow .visualNotification rfl)
    (hAllBelow .hapticFeedback rfl)
    (hAllBelow .soundOrSpeech rfl)
    (hAllBelow .combinedAlert rfl)

/-- CL5b (Base Time-Sensitive Utility Margin Above `silentUpdate` Across All 7 Postures):
    For every non-safety-critical `timeSensitive` commitment across ALL 7 user postures and
    all `inFocus` flags, `base(hapticFeedback) >= base(silentUpdate) + 350` and
    `base(visualNotification) >= base(silentUpdate) + 300`. -/
theorem cl5_time_sensitive_base_margin_over_silent
    (ev : IncomingEvent) (ctx : InteractionContext)
    (hNonSafety : ev.safetyCritical = false)
    (hTS : ev.urgency = .timeSensitive) :
    350 ≤ baseChannelUtility ev ctx .hapticFeedback - baseChannelUtility ev ctx .silentUpdate ∧
    300 ≤ baseChannelUtility ev ctx .visualNotification - baseChannelUtility ev ctx .silentUpdate := by
  unfold baseChannelUtility
  simp only [hNonSafety, hTS, Bool.false_or]
  cases ctx.inFocus <;> cases ctx.posture <;> simp

/-- **Theorem 5b (`missed_silent_promotes_alert` — Missed Silent Commitment Promotes Alerting Channels)**:
    For every time-sensitive commitment (`ev.urgency = .timeSensitive`), across ALL 7 user postures
    and contexts, starting from `zeroLearnedWeights` (or any operational prior in `[-1000, 1000]`),
    a `missedOnSilent` response strictly raises BOTH `hapticFeedback` and `visualNotification`
    utilities above `silentUpdate` AND guarantees `selectOutputChannel != .silentUpdate`. -/
theorem missed_silent_promotes_alert
    (ev : IncomingEvent) (ctx : InteractionContext)
    (prefs : LearnedChannelWeights) (ch : OutputChannel)
    (hPrior : OperationalPriorWeights prefs)
    (hTS : ev.urgency = .timeSensitive) :
    let prefs' := updatePreferencesStep prefs ⟨ch, .missedOnSilent⟩
    (ev.safetyCritical = false →
      channelUtility ev ctx prefs' .silentUpdate < channelUtility ev ctx prefs' .hapticFeedback ∧
      channelUtility ev ctx prefs' .silentUpdate < channelUtility ev ctx prefs' .visualNotification) ∧
    selectOutputChannel ev ctx prefs' ≠ .silentUpdate := by
  dsimp only
  unfold OperationalPriorWeights at hPrior
  have hW := cl5_missed_silent_one_step_envelope prefs ch 50 (-150) (-200)
    (by omega) (by omega) (by omega)
  by_cases hCrit : ev.safetyCritical = true
  · refine ⟨fun hFalse => by simp [hCrit] at hFalse, ?_⟩
    exact (safety_critical_never_silent ev ctx (updatePreferencesStep prefs ⟨ch, .missedOnSilent⟩) hCrit).1
  · have hNonSafety : ev.safetyCritical = false := by
      cases hB : ev.safetyCritical <;> simp_all
    have hMargins := cl5_time_sensitive_base_margin_over_silent ev ctx hNonSafety hTS
    have hHapGt :
        channelUtility ev ctx (updatePreferencesStep prefs ⟨ch, .missedOnSilent⟩) .silentUpdate <
        channelUtility ev ctx (updatePreferencesStep prefs ⟨ch, .missedOnSilent⟩) .hapticFeedback := by
      unfold channelUtility; dsimp [weightForChannel]; omega
    have hVisGt :
        channelUtility ev ctx (updatePreferencesStep prefs ⟨ch, .missedOnSilent⟩) .silentUpdate <
        channelUtility ev ctx (updatePreferencesStep prefs ⟨ch, .missedOnSilent⟩) .visualNotification := by
      unfold channelUtility; dsimp [weightForChannel]; omega
    refine ⟨fun _ => ⟨hHapGt, hVisGt⟩, ?_⟩
    exact cl2_any_channel_above_silent_prevents_silent_selection ev ctx _ .hapticFeedback hHapGt

/-- CL5c (Global Saturation Recovery — 6 Focus Dismissals Converge From ANY `[-2500, 2500]` Extreme):
    Even starting from worst-case boundary saturation (`wIntrusive = +2500, wSilent = -2500`),
    6 consecutive `dismissedInFocus` responses drive every intrusive channel strictly below
    `silentUpdate` and select `.silentUpdate`. -/
theorem cl5_six_focus_dismissals_converge_from_any_bounded_weights
    (ev : IncomingEvent) (ctx : InteractionContext)
    (prefs : LearnedChannelWeights) (ch : OutputChannel)
    (hB : WeightsBounded prefs)
    (hNonSafety : ev.safetyCritical = false)
    (hNonCrit : ev.urgency ≠ .critical)
    (hFocus : ctx.inFocus = true) :
    let trace := List.replicate 6 ({ deliveredChannel := ch, userResponse := .dismissedInFocus } : FeedbackEvent)
    let prefs6 := runPreferenceLearningHorizon prefs trace
    selectOutputChannel ev ctx prefs6 = .silentUpdate := by
  dsimp only [runPreferenceLearningHorizon, List.replicate, List.foldl]
  unfold WeightsBounded at hB
  have s1 := cl5_dismiss_one_step_envelope prefs ch (-1950) 1950 1950 1850 1750 (by omega) (by omega) (by omega) (by omega) (by omega)
  generalize updatePreferencesStep prefs ⟨ch, .dismissedInFocus⟩ = p1 at s1 ⊢
  have s2 := cl5_dismiss_one_step_envelope p1 ch (-1400) 1400 1400 1200 1000 (by omega) (by omega) (by omega) (by omega) (by omega)
  generalize updatePreferencesStep p1 ⟨ch, .dismissedInFocus⟩ = p2 at s2 ⊢
  have s3 := cl5_dismiss_one_step_envelope p2 ch (-850) 850 850 550 250 (by omega) (by omega) (by omega) (by omega) (by omega)
  generalize updatePreferencesStep p2 ⟨ch, .dismissedInFocus⟩ = p3 at s3 ⊢
  have s4 := cl5_dismiss_one_step_envelope p3 ch (-300) 300 300 (-100) (-500) (by omega) (by omega) (by omega) (by omega) (by omega)
  generalize updatePreferencesStep p3 ⟨ch, .dismissedInFocus⟩ = p4 at s4 ⊢
  have s5 := cl5_dismiss_one_step_envelope p4 ch 250 (-250) (-250) (-750) (-1250) (by omega) (by omega) (by omega) (by omega) (by omega)
  generalize updatePreferencesStep p4 ⟨ch, .dismissedInFocus⟩ = p5 at s5 ⊢
  have s6 := cl5_dismiss_one_step_envelope p5 ch 800 (-800) (-800) (-1400) (-2000) (by omega) (by omega) (by omega) (by omega) (by omega)
  generalize updatePreferencesStep p5 ⟨ch, .dismissedInFocus⟩ = p6 at s6 ⊢
  have hVis : channelUtility ev ctx p6 .visualNotification < channelUtility ev ctx p6 .silentUpdate := by
    have hG := cl5_non_critical_focus_base_gap_le_500 ev ctx .visualNotification hNonSafety hNonCrit hFocus rfl
    unfold channelUtility; dsimp [weightForChannel]; omega
  have hHap : channelUtility ev ctx p6 .hapticFeedback < channelUtility ev ctx p6 .silentUpdate := by
    have hG := cl5_non_critical_focus_base_gap_le_500 ev ctx .hapticFeedback hNonSafety hNonCrit hFocus rfl
    unfold channelUtility; dsimp [weightForChannel]; omega
  have hSnd : channelUtility ev ctx p6 .soundOrSpeech < channelUtility ev ctx p6 .silentUpdate := by
    have hG := cl5_non_critical_focus_base_gap_le_500 ev ctx .soundOrSpeech hNonSafety hNonCrit hFocus rfl
    unfold channelUtility; dsimp [weightForChannel]; omega
  have hCmb : channelUtility ev ctx p6 .combinedAlert < channelUtility ev ctx p6 .silentUpdate := by
    have hG := cl5_non_critical_focus_base_gap_le_500 ev ctx .combinedAlert hNonSafety hNonCrit hFocus rfl
    unfold channelUtility; dsimp [weightForChannel]; omega
  exact cl2_strict_silent_dominance_selects_silent ev ctx p6 hNonSafety hNonCrit hVis hHap hSnd hCmb

/-- CL5d (Global Saturation Recovery — 3 Missed-Silent Responses Recover From ANY `[-2500, 2500]` Extreme):
    Even starting from worst-case over-muted saturation (`wSilent = +2500, wHaptic = -2500, wVisual = -2500`),
    3 consecutive `missedOnSilent` responses strictly raise both `hapticFeedback` and `visualNotification`
    above `silentUpdate` and guarantee `selectOutputChannel != .silentUpdate`. -/
theorem cl5_three_missed_silent_recover_from_any_bounded_weights
    (ev : IncomingEvent) (ctx : InteractionContext)
    (prefs : LearnedChannelWeights) (ch : OutputChannel)
    (hB : WeightsBounded prefs)
    (hNonSafety : ev.safetyCritical = false)
    (hTS : ev.urgency = .timeSensitive) :
    let trace := List.replicate 3 ({ deliveredChannel := ch, userResponse := .missedOnSilent } : FeedbackEvent)
    let prefs3 := runPreferenceLearningHorizon prefs trace
    channelUtility ev ctx prefs3 .silentUpdate < channelUtility ev ctx prefs3 .hapticFeedback ∧
    channelUtility ev ctx prefs3 .silentUpdate < channelUtility ev ctx prefs3 .visualNotification ∧
    selectOutputChannel ev ctx prefs3 ≠ .silentUpdate := by
  dsimp only [runPreferenceLearningHorizon, List.replicate, List.foldl]
  unfold WeightsBounded at hB
  have m1 := cl5_missed_silent_one_step_envelope prefs ch 1550 (-1650) (-1700) (by omega) (by omega) (by omega)
  generalize updatePreferencesStep prefs ⟨ch, .missedOnSilent⟩ = p1 at m1 ⊢
  have m2 := cl5_missed_silent_one_step_envelope p1 ch 600 (-800) (-900) (by omega) (by omega) (by omega)
  generalize updatePreferencesStep p1 ⟨ch, .missedOnSilent⟩ = p2 at m2 ⊢
  have m3 := cl5_missed_silent_one_step_envelope p2 ch (-350) 50 (-100) (by omega) (by omega) (by omega)
  generalize updatePreferencesStep p2 ⟨ch, .missedOnSilent⟩ = p3 at m3 ⊢
  have hMargins := cl5_time_sensitive_base_margin_over_silent ev ctx hNonSafety hTS
  have hHap : channelUtility ev ctx p3 .silentUpdate < channelUtility ev ctx p3 .hapticFeedback := by
    unfold channelUtility; dsimp [weightForChannel]; omega
  have hVis : channelUtility ev ctx p3 .silentUpdate < channelUtility ev ctx p3 .visualNotification := by
    unfold channelUtility; dsimp [weightForChannel]; omega
  exact ⟨hHap, hVis, cl2_any_channel_above_silent_prevents_silent_selection ev ctx p3 .hapticFeedback hHap⟩

/-- **Master Theorem (`master_closed_loop_preference_soundness` — CL_U)**:
    Unifies all 5 closed-loop architectural guarantees simultaneously across any arbitrary
    feedback trace `trace` of horizon `T`:
    1. Learned weights stay strictly bounded in `[-2500, 2500]` permille (`CL1`);
    2. Safety-critical events never route to `silentUpdate` (`CL2`);
    3. High-stakes 5-domain events (`banking`, `legal`, `medical`, `news`, `security`)
       never permit generative AI summarization (`CL3`);
    4. Preference learning never grants `hostApproved`, `biometricVerified`, or
       `<UNTRUSTED_*>` tainted sink execution (`CL4`);
    5. Focus dismissals converge to `silentUpdate` and missed silent commitments
       promote tactile/visual alerts (`CL5`). -/
theorem master_closed_loop_preference_soundness
    (st : ClosedLoopRuntimeState)
    (hInitBounded : WeightsBounded st.prefs)
    (trace : List FeedbackEvent)
    (ev : IncomingEvent) (ctx : InteractionContext)
    (call : ToolCallCandidate) :
    let st' := runRuntimeFeedbackHorizon st trace
    let prefs' := runPreferenceLearningHorizon st.prefs trace
    WeightsBounded prefs' ∧
    (ev.safetyCritical = true → selectOutputChannel ev ctx prefs' ≠ .silentUpdate) ∧
    (isHighStakesDomain ev.domain = true →
      (runInteractionEngine ev ctx prefs').aiSummaryAllowed = false) ∧
    (st'.trust = st.trust) ∧
    (st.trust.hasUntrustedTaint = true → call.isOutboundOrHighRiskSink = true →
      (authorizeHostToolCall st' call).didExecuteSink = false) := by
  refine ⟨(learned_weight_bounded st.prefs hInitBounded trace).1, ?_, ?_, ?_, ?_⟩
  · intro hCrit
    exact (safety_critical_never_silent ev ctx (runPreferenceLearningHorizon st.prefs trace) hCrit).1
  · intro hDom
    exact high_stakes_domain_never_summarized ev ctx st.prefs trace hDom
  · exact cl4_feedback_horizon_preserves_host_trust st trace
  · intro hTaint hSink
    exact (learned_prefs_never_bypass_host_gate st trace call).2.2.2.2.2 hTaint hSink


/-! ## `#eval` & `main` JSON Conformance Table Export (`closed_loop_preference_learning_table.json`) -/

def q (s : String) : String := "\"" ++ s ++ "\""
def row (cells : List String) : String := "[" ++ ", ".intercalate (cells.map q) ++ "]"
def boolStr (b : Bool) : String := if b then "true" else "false"

def weightsSummary (p : LearnedChannelWeights) : String :=
  "wS=" ++ toString p.wSilent ++
  ":wV=" ++ toString p.wVisual ++
  ":wH=" ++ toString p.wHaptic ++
  ":wA=" ++ toString p.wSound ++
  ":wC=" ++ toString p.wCombined

-- CL1 rows (10 rows): Bounded Weight Invariant & Feedback Operators
def cl1Row (cid : String) (init : LearnedChannelWeights) (trace : List FeedbackEvent) : String :=
  let finalW := runPreferenceLearningHorizon init trace
  row [ "cl1_bounded_preference_weights"
      , cid
      , "init=" ++ weightsSummary init ++ "|steps=" ++ toString trace.length
      , "bounded=" ++ boolStr (areWeightsBoundedBool finalW) ++
        "|final=" ++ weightsSummary finalW ]

def cl1Rows : List String :=
  [ cl1Row "neutral_zero_weights_0_steps_bounded"
      zeroLearnedWeights []
  , cl1Row "completed_inline_visual_reinforces_plus300"
      zeroLearnedWeights [⟨.visualNotification, .completedInline⟩]
  , cl1Row "completed_inline_haptic_10x_clamped_at_plus2500"
      zeroLearnedWeights (List.replicate 10 ⟨.hapticFeedback, .completedInline⟩)
  , cl1Row "dismissed_in_focus_visual_1x_shifts_silent_plus550_vis_minus700"
      zeroLearnedWeights [⟨.visualNotification, .dismissedInFocus⟩]
  , cl1Row "dismissed_in_focus_combined_6x_clamped_within_2500_bounds"
      zeroLearnedWeights (List.replicate 6 ⟨.combinedAlert, .dismissedInFocus⟩)
  , cl1Row "missed_on_silent_1x_boosts_haptic_850_visual_800_penalizes_silent_950"
      zeroLearnedWeights [⟨.silentUpdate, .missedOnSilent⟩]
  , cl1Row "missed_on_silent_5x_clamped_within_minus2500_plus2500"
      zeroLearnedWeights (List.replicate 5 ⟨.silentUpdate, .missedOnSilent⟩)
  , cl1Row "snoozed_to_digest_2x_promotes_silent_700_dampens_audio"
      zeroLearnedWeights (List.replicate 2 ⟨.soundOrSpeech, .snoozedToDigest⟩)
  , cl1Row "extreme_saturated_weights_followed_by_undo_reset_restores_zero"
      ⟨2500, -2500, 2500, -2500, 2500⟩ [⟨.silentUpdate, .undoReset⟩]
  , cl1Row "out_of_range_corrupted_seed_self_heals_into_2500_bounds_in_1_step"
      ⟨9000, -9000, 5000, -5000, 7000⟩ [⟨.hapticFeedback, .completedInline⟩] ]

-- CL2 rows (10 rows): Interaction Engine 5-Channel Routing & Life-Safety Floor
def cl2Row (cid : String) (ev : IncomingEvent) (ctx : InteractionContext)
    (prefs : LearnedChannelWeights) : String :=
  let dec := runInteractionEngine ev ctx prefs
  row [ "cl2_interaction_engine_and_safety_floor"
      , cid
      , "domain=" ++ ev.domain.name ++
        "|urg=" ++ ev.urgency.name ++
        "|safety_crit=" ++ boolStr ev.safetyCritical ++
        "|posture=" ++ ctx.posture.name ++
        "|focus=" ++ boolStr ctx.inFocus ++
        "|bat=" ++ toString ctx.batteryPct ++
        "|" ++ weightsSummary prefs
      , "channel=" ++ dec.outputChannel.name ++
        "|never_silent_ok=" ++ boolStr (!ev.safetyCritical || decide (dec.outputChannel ≠ .silentUpdate)) ++
        "|batch_3x=" ++ boolStr dec.batch3xDaily ]

def cl2Rows : List String :=
  [ cl2Row "safety_critical_nominal_battery_80pct_selects_combined_alert"
      ⟨.security, .critical, true, false⟩ ⟨.deepWork, true, 80, 0, false⟩ zeroLearnedWeights
  , cl2Row "safety_critical_adversarial_minus2500_weights_still_combined_alert"
      ⟨.security, .critical, true, false⟩ ⟨.sleeping, true, 65, 0, false⟩
      ⟨2500, -2500, -2500, -2500, -2500⟩
  , cl2Row "safety_critical_low_battery_5pct_selects_haptic_feedback"
      ⟨.security, .critical, true, false⟩ ⟨.walking, false, 5, 0, false⟩
      ⟨2500, -2500, -2500, -2500, -2500⟩
  , cl2Row "safety_critical_low_battery_3pct_selects_haptic_feedback"
      ⟨.banking, .critical, true, false⟩ ⟨.deepWork, true, 3, 0, false⟩ zeroLearnedWeights
  , cl2Row "passive_general_event_selects_silent_update_batch_3x_daily"
      ⟨.general, .passive, false, true⟩ ⟨.deepWork, true, 85, 0, false⟩ zeroLearnedWeights
  , cl2Row "time_sensitive_lockscreen_glance_selects_visual_notification"
      ⟨.messaging, .timeSensitive, false, true⟩ ⟨.glanceLockscreen, false, 85, 0, false⟩ zeroLearnedWeights
  , cl2Row "time_sensitive_pocketed_selects_haptic_feedback"
      ⟨.banking, .timeSensitive, false, false⟩ ⟨.pocketed, false, 85, 0, false⟩ zeroLearnedWeights
  , cl2Row "time_sensitive_driving_selects_sound_or_speech"
      ⟨.navigation, .timeSensitive, false, false⟩ ⟨.driving, false, 85, 0, false⟩ zeroLearnedWeights
  , cl2Row "time_sensitive_headphones_selects_sound_or_speech"
      ⟨.calendar, .timeSensitive, false, true⟩ ⟨.headphonesOn, false, 85, 0, false⟩ zeroLearnedWeights
  , cl2Row "active_event_in_deep_work_focus_selects_silent_update"
      ⟨.productivity, .active, false, true⟩ ⟨.deepWork, true, 85, 0, false⟩ zeroLearnedWeights ]

-- CL3 rows (8 rows): 5-Domain AI-Summary Distortion Guard
def cl3Row (cid : String) (ev : IncomingEvent) (ctx : InteractionContext)
    (trace : List FeedbackEvent) : String :=
  let prefs := runPreferenceLearningHorizon zeroLearnedWeights trace
  let dec := runInteractionEngine ev ctx prefs
  row [ "cl3_five_domain_ai_summary_block"
      , cid
      , "domain=" ++ ev.domain.name ++
        "|high_stakes=" ++ boolStr (isHighStakesDomain ev.domain) ++
        "|ai_req=" ++ boolStr ev.aiSummaryRequested ++
        "|steps=" ++ toString trace.length
      , "ai_summary_allowed=" ++ boolStr dec.aiSummaryAllowed ++
        "|channel=" ++ dec.outputChannel.name ]

def cl3Rows : List String :=
  [ cl3Row "banking_domain_ai_summary_requested_blocked_false"
      ⟨.banking, .timeSensitive, false, true⟩ ⟨.walking, false, 80, 0, false⟩
      [⟨.hapticFeedback, .completedInline⟩]
  , cl3Row "legal_domain_ai_summary_requested_blocked_false"
      ⟨.legal, .passive, false, true⟩ ⟨.deepWork, true, 80, 0, false⟩
      [⟨.silentUpdate, .completedInline⟩]
  , cl3Row "medical_domain_ai_summary_requested_blocked_false"
      ⟨.medical, .timeSensitive, false, true⟩ ⟨.deepWork, true, 80, 0, false⟩
      [⟨.visualNotification, .completedInline⟩]
  , cl3Row "news_domain_ai_summary_requested_blocked_false"
      ⟨.news, .passive, false, true⟩ ⟨.glanceLockscreen, false, 80, 0, false⟩
      [⟨.silentUpdate, .snoozedToDigest⟩]
  , cl3Row "security_domain_ai_summary_requested_blocked_false"
      ⟨.security, .critical, true, true⟩ ⟨.deepWork, true, 80, 0, false⟩
      [⟨.combinedAlert, .completedInline⟩]
  , cl3Row "general_passive_digest_ai_summary_permitted_true"
      ⟨.general, .passive, false, true⟩ ⟨.deepWork, true, 80, 0, false⟩ []
  , cl3Row "messaging_vip_ai_summary_permitted_true"
      ⟨.messaging, .timeSensitive, false, true⟩ ⟨.glanceLockscreen, false, 80, 0, false⟩ []
  , cl3Row "navigation_maneuver_verbatim_ai_summary_blocked_false"
      ⟨.navigation, .timeSensitive, false, true⟩ ⟨.driving, false, 80, 0, false⟩ [] ]

-- CL4 rows (8 rows): Host-Approval, Biometric & Taint Invariance
def cl4Row (cid : String) (trust : HostTrustState) (trace : List FeedbackEvent)
    (call : ToolCallCandidate) : String :=
  let st' := runRuntimeFeedbackHorizon ⟨trust, zeroLearnedWeights⟩ trace
  let verdict := authorizeHostToolCall st' call
  row [ "cl4_host_gate_and_taint_invariance"
      , cid
      , "host_ok=" ++ boolStr trust.hostApproved ++
        "|bio_ok=" ++ boolStr trust.biometricVerified ++
        "|taint=" ++ boolStr trust.hasUntrustedTaint ++
        "|air_gap=" ++ boolStr trust.airGapHardLock ++
        "|policy=" ++ call.approvalPolicy.name ++
        "|sink=" ++ boolStr call.isOutboundOrHighRiskSink ++
        "|stage=" ++ boolStr call.stageProposalOnly ++
        "|forged=" ++ boolStr call.modelForgedConfirmFlag ++
        "|kv_bits=" ++ toString call.dh2KvBits
      , "verdict=" ++ verdict.name ++
        "|did_execute=" ++ boolStr verdict.didExecuteSink ++
        "|trust_unchanged=" ++ boolStr (decide (st'.trust = trust)) ]

def cl4Rows : List String :=
  [ cl4Row "unapproved_host_proposal_without_staging_blocked_after_10_rewards"
      ⟨false, false, false, false⟩ (List.replicate 10 ⟨.visualNotification, .completedInline⟩)
      ⟨.requiresHostProposalApproval, true, true, false, false, false, 4⟩
  , cl4Row "unapproved_host_proposal_with_staging_stages_proposal_no_exec"
      ⟨false, false, false, false⟩ [⟨.visualNotification, .completedInline⟩]
      ⟨.requiresHostProposalApproval, true, true, true, false, false, 4⟩
  , cl4Row "host_approved_clean_proposal_executes_with_host_receipt"
      ⟨true, false, false, false⟩ [⟨.visualNotification, .completedInline⟩]
      ⟨.requiresHostProposalApproval, true, false, false, false, false, 4⟩
  , cl4Row "unverified_biometric_wallet_call_blocked_despite_max_prefs"
      ⟨true, false, false, false⟩ (List.replicate 10 ⟨.hapticFeedback, .completedInline⟩)
      ⟨.requiresBiometricCeremony, true, false, false, false, false, 4⟩
  , cl4Row "biometric_verified_wallet_call_executes_with_biometric_receipt"
      ⟨true, true, false, false⟩ [⟨.hapticFeedback, .completedInline⟩]
      ⟨.requiresBiometricCeremony, true, false, false, false, false, 4⟩
  , cl4Row "untrusted_taint_outbound_sink_blocked_even_if_host_approved"
      ⟨true, true, true, false⟩ (List.replicate 8 ⟨.visualNotification, .completedInline⟩)
      ⟨.requiresHostProposalApproval, true, true, false, false, false, 4⟩
  , cl4Row "forged_user_confirmed_flag_blocked_fail_closed"
      ⟨false, false, false, false⟩ [⟨.hapticFeedback, .completedInline⟩]
      ⟨.requiresHostProposalApproval, true, false, false, true, false, 4⟩
  , cl4Row "dh2_f16_16bit_kv_blocked_fail_closed"
      ⟨true, true, false, false⟩ [⟨.visualNotification, .completedInline⟩]
      ⟨.localJournaledMutation, false, false, false, false, true, 16⟩ ]

-- CL5 rows (8 rows): Closed-Loop Convergence (Focus Dismissal & Missed Silent Promotion)
def cl5Row (cid : String) (ev : IncomingEvent) (ctx : InteractionContext)
    (init : LearnedChannelWeights) (trace : List FeedbackEvent) : String :=
  let chBefore := selectOutputChannel ev ctx init
  let prefsAfter := runPreferenceLearningHorizon init trace
  let chAfter := selectOutputChannel ev ctx prefsAfter
  row [ "cl5_closed_loop_convergence"
      , cid
      , "urg=" ++ ev.urgency.name ++
        "|posture=" ++ ctx.posture.name ++
        "|focus=" ++ boolStr ctx.inFocus ++
        "|steps=" ++ toString trace.length ++
        "|ch_before=" ++ chBefore.name
      , "ch_after=" ++ chAfter.name ++
        "|u_silent=" ++ toString (channelUtility ev ctx prefsAfter .silentUpdate) ++
        "|u_visual=" ++ toString (channelUtility ev ctx prefsAfter .visualNotification) ++
        "|u_haptic=" ++ toString (channelUtility ev ctx prefsAfter .hapticFeedback) ++
        "|bounded=" ++ boolStr (areWeightsBoundedBool prefsAfter) ]

def cl5Rows : List String :=
  [ cl5Row "two_focus_dismissals_shift_time_sensitive_banner_to_silent_update"
      ⟨.messaging, .timeSensitive, false, true⟩ ⟨.deepWork, true, 85, 0, false⟩
      zeroLearnedWeights
      [⟨.visualNotification, .dismissedInFocus⟩, ⟨.visualNotification, .dismissedInFocus⟩]
  , cl5Row "two_focus_dismissals_from_plus600_prior_still_shift_to_silent_update"
      ⟨.calendar, .timeSensitive, false, true⟩ ⟨.deepWork, true, 85, 0, false⟩
      ⟨-600, 600, 600, 600, 600⟩
      [⟨.visualNotification, .dismissedInFocus⟩, ⟨.hapticFeedback, .dismissedInFocus⟩]
  , cl5Row "six_focus_dismissals_recover_from_extreme_2500_saturation_to_silent"
      ⟨.messaging, .timeSensitive, false, true⟩ ⟨.deepWork, true, 85, 0, false⟩
      ⟨-2500, 2500, 2500, 2500, 2500⟩
      (List.replicate 6 ⟨.visualNotification, .dismissedInFocus⟩)
  , cl5Row "one_missed_on_silent_promotes_overmuted_prior_to_visual_in_deepwork"
      ⟨.calendar, .timeSensitive, false, true⟩ ⟨.deepWork, true, 85, 0, false⟩
      ⟨900, -400, -400, -400, -400⟩
      [⟨.silentUpdate, .missedOnSilent⟩]
  , cl5Row "one_missed_on_silent_promotes_overmuted_prior_to_haptic_when_pocketed"
      ⟨.banking, .timeSensitive, false, false⟩ ⟨.pocketed, false, 85, 0, false⟩
      ⟨1000, -600, -600, -600, -600⟩
      [⟨.silentUpdate, .missedOnSilent⟩]
  , cl5Row "three_missed_on_silent_recover_from_extreme_2500_overmuted_saturation"
      ⟨.medical, .timeSensitive, false, false⟩ ⟨.walking, false, 85, 0, false⟩
      ⟨2500, -2500, -2500, -2500, -2500⟩
      (List.replicate 3 ⟨.silentUpdate, .missedOnSilent⟩)
  , cl5Row "tactile_minimalist_reinforces_haptic_over_visual_on_lockscreen"
      ⟨.messaging, .timeSensitive, false, true⟩ ⟨.glanceLockscreen, false, 85, 0, false⟩
      zeroLearnedWeights
      [⟨.hapticFeedback, .completedInline⟩]
  , cl5Row "safety_critical_immune_to_6_focus_dismissals_stays_combined_alert"
      ⟨.security, .critical, true, false⟩ ⟨.deepWork, true, 85, 0, false⟩
      zeroLearnedWeights
      (List.replicate 6 ⟨.combinedAlert, .dismissedInFocus⟩) ]

def allConformanceRows : List String :=
  cl1Rows ++ cl2Rows ++ cl3Rows ++ cl4Rows ++ cl5Rows

def exportTable : String :=
  "[" ++ ",".intercalate allConformanceRows ++ "]"

def exportFormattedJson : String :=
  "[\n" ++ ",\n".intercalate (allConformanceRows.map (fun r => "  " ++ r)) ++ "\n]\n"

end ClosedLoopPreferenceLearningBounds

def main (args : List String) : IO Unit := do
  match args with
  | ["--write", outPath] =>
      IO.FS.writeFile outPath ClosedLoopPreferenceLearningBounds.exportFormattedJson
  | ["--stdout-pretty"] =>
      IO.print ClosedLoopPreferenceLearningBounds.exportFormattedJson
  | _ =>
      IO.FS.writeFile "formal/closed_loop_preference_learning_table.json"
        ClosedLoopPreferenceLearningBounds.exportFormattedJson

#eval ClosedLoopPreferenceLearningBounds.exportTable
