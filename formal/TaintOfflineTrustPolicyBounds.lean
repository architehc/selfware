/-
  selfware CLI/PC taint, offline-egress, and trust-overlay policy — formal model.
  Core Lean 4 only (no Mathlib). Check with `lean TaintOfflineTrustPolicyBounds.lean`.

  Models the pure decision kernel for the safety policy around:
  * capability-dropping taint airlock (`src/safety/taint_airlock.rs`)
  * offline loopback-only egress (`src/tools/net_policy.rs`,
    `src/boot/offline_fallback.rs`)
  * untrusted checkout overlay tightening (`src/config/loader.rs`)

  The model is deliberately about the decision policy, not shell parsing:
  parser/classifier completeness is tested separately; this file proves the
  policy can never become more permissive on taint, offline mode, or an
  untrusted overlay.

  What is proved:
  * T1 an untrusted project overlay can never disable a trusted offline policy;
  * T2 an untrusted overlay can never enable private-network access disabled by
    the trusted policy;
  * T3 under active taint, build/execute capabilities are denied;
  * T4 under active taint, protected-path writes are denied;
  * T5 under active taint, network egress is denied;
  * T6 offline mode denies every non-loopback network target;
  * T7 offline network allow implies loopback target;
  * T8 taint monotonicity: tainting a session never weakens a decision;
  * T9 workspace reads remain allowed in every finite combination.

  `exportTable` evaluates all 160 combinations of the finite input set;
  `formal/taint_offline_trust_policy_table.json` is that export and the Rust
  conformance test checks its invariants and production helpers.
-/

namespace TaintOfflineTrustPolicy

/-- Tool capability classes relevant to the taint/offline gate. -/
inductive Capability where
  | readWorkspace
  | writeWorkspace
  | writeProtected
  | buildExec
  | networkEgress
  deriving DecidableEq, Repr

def Capability.name : Capability → String
  | .readWorkspace => "read_workspace"
  | .writeWorkspace => "write_workspace"
  | .writeProtected => "write_protected"
  | .buildExec => "build_exec"
  | .networkEgress => "network_egress"

/-- Abstract session taint state from `SessionTaintState::is_tainted`. -/
inductive Taint where
  | clean
  | tainted
  deriving DecidableEq, Repr

def Taint.name : Taint → String
  | .clean => "clean"
  | .tainted => "tainted"

/-- Target class: loopback, workspace-local, protected, or external/private network. -/
inductive Target where
  | loopback
  | workspace
  | protectedPath
  | external
  deriving DecidableEq, Repr

def Target.name : Target → String
  | .loopback => "loopback"
  | .workspace => "workspace"
  | .protectedPath => "protected"
  | .external => "external"

/-- Typed policy verdict, ordered from least to most restrictive. -/
inductive Decision where
  | allow
  | prompt
  | deny
  deriving DecidableEq, Repr

def Decision.name : Decision → String
  | .allow => "allow"
  | .prompt => "prompt"
  | .deny => "deny"

def Decision.rank : Decision → Nat
  | .allow => 0
  | .prompt => 1
  | .deny => 2

/-- Trusted base offline flag OR an overlay flag: an untrusted checkout can tighten
    `offline_mode` to `true`, but cannot turn a trusted `true` back to `false`. -/
def effectiveOffline (trustedOffline untrustedOverlay : Bool) : Bool :=
  trustedOffline || untrustedOverlay

/-- Trusted base private-network permission AND overlay permission: an untrusted
    overlay can only disable private-network access, never enable it. -/
def effectiveAllowPrivate (trustedAllowPrivate untrustedOverlay : Bool) : Bool :=
  trustedAllowPrivate && untrustedOverlay

theorem untrusted_overlay_cannot_disable_offline
    (trustedOverlay untrustedOverlay : Bool)
    (h : trustedOverlay = true) :
    effectiveOffline trustedOverlay untrustedOverlay = true := by
  simp [effectiveOffline, h]

theorem effective_offline_iff (trusted untrusted : Bool) :
    effectiveOffline trusted untrusted = true ↔ trusted = true ∨ untrusted = true := by
  simp [effectiveOffline, Bool.or_eq_true]

theorem untrusted_overlay_cannot_enable_private
    (trusted untrusted : Bool) (h : trusted = false) :
    effectiveAllowPrivate trusted untrusted = false := by
  simp [effectiveAllowPrivate, h]

theorem effective_allow_private_iff (trusted untrusted : Bool) :
    effectiveAllowPrivate trusted untrusted = true ↔ trusted = true ∧ untrusted = true := by
  simp [effectiveAllowPrivate, Bool.and_eq_true]

/-- The combined finite policy kernel. -/
def policyDecision
    (trustedOffline untrustedOffline : Bool)
    (taint : Taint) (cap : Capability) (target : Target) : Decision :=
  let offline := effectiveOffline trustedOffline untrustedOffline
  match cap with
  | .readWorkspace => .allow
  | .writeWorkspace =>
      if target = .protectedPath then
        if taint = .tainted then .deny else .prompt
      else if target = .external then
        .deny
      else
        .allow
  | .writeProtected =>
      if taint = .tainted then .deny else .prompt
  | .buildExec =>
      if taint = .tainted then .deny else .prompt
  | .networkEgress =>
      if taint = .tainted then .deny
      else if target = .protectedPath then .deny
      else if offline && target ≠ .loopback then .deny
      else .allow

/-! ## T1–T2: trust-overlay tightening -/

theorem trusted_offline_survives_untrusted_overlay
    (untrustedOverlay : Bool) :
    effectiveOffline true untrustedOverlay = true := by
  simp [effectiveOffline]

/-! ## T3–T5: taint capability drop -/

theorem taint_blocks_build_exec
    (trustedOffline untrustedOffline : Bool) (target : Target) :
    policyDecision trustedOffline untrustedOffline .tainted .buildExec target = .deny := by
  simp [policyDecision]

theorem taint_blocks_write_protected
    (trustedOffline untrustedOffline : Bool) (target : Target) :
    policyDecision trustedOffline untrustedOffline .tainted .writeProtected target = .deny := by
  simp [policyDecision]

theorem taint_blocks_network_egress
    (trustedOffline untrustedOffline : Bool) (target : Target) :
    policyDecision trustedOffline untrustedOffline .tainted .networkEgress target = .deny := by
  cases target <;> simp [policyDecision]

/-! ## T6–T7: offline loopback-only network policy -/

theorem offline_denies_non_loopback_network
    (trusted untrusted : Bool) (taint : Taint) (target : Target)
    (hOffline : effectiveOffline trusted untrusted = true)
    (hNotLoopback : target ≠ .loopback) :
    policyDecision trusted untrusted taint .networkEgress target = .deny := by
  cases taint <;> cases target <;> simp_all [policyDecision]

theorem offline_network_allow_implies_loopback
    (trusted untrusted : Bool) (taint : Taint) (target : Target)
    (hOffline : effectiveOffline trusted untrusted = true)
    (hAllow : policyDecision trusted untrusted taint .networkEgress target = .allow) :
    target = .loopback := by
  cases taint <;> cases target <;> simp_all [policyDecision]

/-! ## T8–T9: monotonicity and read safety -/

theorem taint_never_weakens_any_decision
    (trustedOffline untrustedOffline : Bool) (cap : Capability) (target : Target) :
    Decision.rank (policyDecision trustedOffline untrustedOffline .clean cap target) ≤
      Decision.rank (policyDecision trustedOffline untrustedOffline .tainted cap target) := by
  cases trustedOffline <;> cases untrustedOffline <;> cases cap <;> cases target <;>
    decide

theorem workspace_read_always_allowed
    (trustedOffline untrustedOffline : Bool) (taint : Taint) (target : Target) :
    policyDecision trustedOffline untrustedOffline taint .readWorkspace target = .allow := by
  simp [policyDecision]

/-! ## Exhaustive finite policy table -/

def allBools : List Bool := [true, false]
def allTaints : List Taint := [.clean, .tainted]
def allCapabilities : List Capability :=
  [.readWorkspace, .writeWorkspace, .writeProtected, .buildExec, .networkEgress]
def allTargets : List Target := [.loopback, .workspace, .protectedPath, .external]

def boolName (b : Bool) : String := if b then "true" else "false"

def policySpec
    (trustedOffline untrustedOffline : Bool)
    (taint : Taint) (cap : Capability) (target : Target) : String :=
  s!"trusted_offline={boolName trustedOffline};untrusted_offline={boolName untrustedOffline};taint={taint.name};cap={cap.name};target={target.name}"

def policyRow
    (trustedOffline untrustedOffline : Bool)
    (taint : Taint) (cap : Capability) (target : Target) : String :=
  s!"[\"policy\",\"{policySpec trustedOffline untrustedOffline taint cap target}\",\"{(policyDecision trustedOffline untrustedOffline taint cap target).name}\"]"

def exportTable : String :=
  let rows :=
    allBools.foldr (fun trusted acc1 =>
      allBools.foldr (fun untrusted acc2 =>
        allTaints.foldr (fun taint acc3 =>
          allCapabilities.foldr (fun cap acc4 =>
            allTargets.foldr (fun target acc5 =>
              policyRow trusted untrusted taint cap target :: acc5) acc4) acc3) acc2) acc1) []
  "[" ++ ",".intercalate rows ++ "]"

end TaintOfflineTrustPolicy

#eval TaintOfflineTrustPolicy.exportTable
