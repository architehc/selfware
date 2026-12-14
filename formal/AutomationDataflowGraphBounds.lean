/-
  selfware mobile Model #10: Permanent Sovereign Automation & Data-Flow Graph
  (`SADG v1`) Safety Bounds — Core Lean 4 only (no Mathlib, zero proof escape
  hatches; every theorem is constructively proved in kernel).

  Check with: `lean AutomationDataflowGraphBounds.lean`
  (`scripts/check_formal.sh` checks every theorem and compares the `#eval`
  table against `formal/automation_dataflow_graph_table.json`).

  Code modelled: `crates/selfware-mobile/src/automation_graph.rs`.

  What is proved (zero proof escape hatches):
  * ADG1 DAG Acyclicity, Bounded Hop Depth (`<= 8`), and Cooldown Floor (`>= 60s`):
          (`strict_rank_increases_along_path`,
          `strict_rank_implies_acyclic`,
          `strict_rank_forbids_self_loop`,
          `strict_rank_forbids_two_cycle`,
          `strict_rank_bounds_path_hops`,
          `validateAdg1_implies_cooldown_ge_60`,
          `validateAdg1_implies_ranks_bounded`,
          `validateAdg1_implies_edges_strictly_ranked`,
          `validateAdg1_rejects_low_cooldown`,
          `validateAdg1_rejects_depth_gt_8`,
          `validateAdg1_rejects_back_edge`,
          `validateAdg1_implies_acyclic_and_bounded`).
  * ADG2 Deterministic Requirements Join (`peak_ram_mb`, Permission Bitmask Union,
          Strict 4-Bit KV Policy Forbidding `Q8_0`/`F16`/`F32`, and Honest
          `DeviceReadinessVerdict` under RAM, Battery `< 15%` Unplugged,
          Thermal `>= 2`, and Sensor/Permission Availability):
          (`joinReq_peakRam_comm`,
          `joinReq_peakRam_assoc`,
          `joinReq_peakRam_ge_both`,
          `joinReq_permMask_comm`,
          `joinReq_permMask_assoc`,
          `joinReq_permMask_idem`,
          `rollupRequirements_peakRam_ge_member`,
          `kv_policy_forbids_q8_f16_f32`,
          `kv_policy_allows_4bit_set`,
          `forbidden_kv_blocks_readiness`,
          `missing_sensor_blocks_readiness`,
          `missing_permission_blocks_readiness`,
          `insufficient_ram_never_ready_native`,
          `low_battery_unplugged_never_ready_native`,
          `high_thermal_never_ready_native`,
          `insufficient_ram_no_fallback_requires_paired_lan`,
          `ready_native_iff_all_requirements_met`).
  * ADG3 Taint-Fence & Zero-Egress Closure (`UntrustedExternal` trigger cannot
          reach `Privileged` sink without passing through `TaintSanitizerFence`
          or `HumanBiometricApproval`; ambient `cloud_egress_bytes == 0` and
          `biometric_egress_bytes == 0`):
          (`taint_certificate_blocks_unfenced_path`,
          `unfenced_direct_edge_to_privileged_rejected`,
          `fenced_node_blocks_untrusted_propagation`,
          `zero_egress_check_implies_totals_zero`,
          `nonzero_node_cloud_egress_rejected`,
          `nonzero_node_biometric_egress_rejected`,
          `nonzero_edge_egress_rejected`).
  * ADG4 Bijective `GRAPH.json <-> HEARTBEAT.md` Contract & Snapshot Rollback
          (`vN -> vN-1` restores exact prior graph digest and preserves
          `RUN_LEDGER.jsonl` append-only monotonicity):
          (`parseHeartbeatMd_renderHeartbeatMd`,
          `parseHeartbeatMd_ignores_prose`,
          `renderHeartbeatMd_injective`,
          `commit_then_rollback_restores_exact_prior_state`,
          `rollback_preserves_run_ledger_monotonic`,
          `commit_run_rollback_restores_hash_and_keeps_ledger`,
          `append_run_receipt_monotonic`,
          `rollback_empty_snapshots_fails_closed`).
  * ADG5 Global Kill-Switch Supremacy (`global_kill_switch == true ->
          dispatch_allowed == false` unconditionally) & `L3` Biometric
          Enforcement (blocks headless wallet execution):
          (`global_kill_switch_supremacy`,
          `headless_l3_always_blocked`,
          `headless_l3_exact_block_when_active`,
          `l3_dispatch_allowed_iff`,
          `nonzero_egress_blocks_dispatch`,
          `blocked_readiness_never_dispatches`,
          `paused_flow_never_dispatches`).
  * 4 Canonical Starter Blueprint Witnesses:
          (`blueprint_receipt_ocr_expense_vault_verified`,
          `blueprint_migraine_barometer_alert_verified`,
          `blueprint_morning_sovereign_briefing_verified`,
          `blueprint_percolator_guarded_treasury_watch_verified`).
-/

namespace AutomationDataflowGraph

/-! ## Generic List Helper Lemmas (Core Lean 4 Only) -/

private theorem forall_of_list_all_true {α : Type} (p : α → Bool) (xs : List α)
    (h : xs.all p = true) : ∀ x ∈ xs, p x = true := by
  induction xs with
  | nil =>
      intro x hx
      cases hx
  | cons x rest ih =>
      simp only [List.all, Bool.and_eq_true] at h
      intro y hy
      cases hy with
      | head => exact h.1
      | tail _ hMem => exact ih h.2 y hMem

private theorem list_all_false_of_exists {α : Type} (p : α → Bool) (xs : List α)
    (h : ∃ x ∈ xs, p x = false) : xs.all p = false := by
  cases hAll : xs.all p with
  | false => rfl
  | true =>
      rcases h with ⟨x, hxMem, hxFalse⟩
      have hxTrue := forall_of_list_all_true p xs hAll x hxMem
      rw [hxTrue] at hxFalse
      cases hxFalse


/-! ## ADG1 — DAG Acyclicity, Hop Depth `<= 8`, and Cooldown Floor `>= 60s` -/

/-- Maximum permitted hop depth in a Sovereign Automation Data-Flow Graph (`8`). -/
def maxGraphDepth : Nat := 8

/-- Minimum permitted trigger cooldown in seconds (`60`). -/
def minCooldownSec : Nat := 60

/-- Four orthogonal node classes of `SADG v1`. -/
inductive NodeClass where
  | Trigger
  | Guard
  | Processor
  | Sink
  deriving DecidableEq, Repr

def NodeClass.name : NodeClass → String
  | .Trigger   => "trigger"
  | .Guard     => "guard"
  | .Processor => "processor"
  | .Sink      => "sink"

/-- Directed typed edge inside an automation graph. -/
structure DagEdge where
  src : Nat
  dst : Nat
  cloudEgressBytes : Nat
  biometricEgressBytes : Nat
  deriving DecidableEq, Repr

/-- Convenience constructor for a zero-egress local-memory-only edge. -/
def localEdge (src dst : Nat) : DagEdge :=
  { src := src, dst := dst, cloudEgressBytes := 0, biometricEgressBytes := 0 }

/-- Strict topological rank predicate across all edges of a graph. -/
def graphStrictlyRanked (rank : Nat → Nat) (edges : List DagEdge) : Prop :=
  ∀ e ∈ edges, rank e.src < rank e.dst

/-- Directed non-empty path of exact hop length `k >= 1` from `u` to `v`. -/
inductive ValidPath (edges : List DagEdge) : Nat → Nat → Nat → Prop where
  | single : ∀ e ∈ edges, ValidPath edges e.src e.dst 1
  | step   : ∀ e ∈ edges, ∀ {w k}, ValidPath edges e.dst w k → ValidPath edges e.src w (k + 1)

/-- ADG1a: Along any directed path of length `k >= 1` in a strictly ranked graph,
    the destination rank exceeds the source rank by at least `k`. -/
theorem strict_rank_increases_along_path
    (rank : Nat → Nat) (edges : List DagEdge)
    (hRanked : graphStrictlyRanked rank edges)
    {u v k : Nat} (hPath : ValidPath edges u v k) :
    rank u + k ≤ rank v ∧ k ≥ 1 := by
  induction hPath with
  | single e he =>
      have hLt := hRanked e he
      omega
  | step e he _ ih =>
      have hLt := hRanked e he
      omega

/-- ADG1b: Strict topological ranking implies total acyclicity — no node `u` can
    reach itself along any path of any length `k >= 1`. -/
theorem strict_rank_implies_acyclic
    (rank : Nat → Nat) (edges : List DagEdge)
    (hRanked : graphStrictlyRanked rank edges)
    (u k : Nat) :
    ¬ ValidPath edges u u k := by
  intro hCycle
  have hInc := strict_rank_increases_along_path rank edges hRanked hCycle
  omega

/-- ADG1c: Strict topological ranking forbids any self-loop `(u, u)`. -/
theorem strict_rank_forbids_self_loop
    (rank : Nat → Nat) (edges : List DagEdge)
    (hRanked : graphStrictlyRanked rank edges)
    (e : DagEdge) (he : e ∈ edges) :
    e.src ≠ e.dst := by
  intro hEq
  have hLt := hRanked e he
  rw [hEq] at hLt
  omega

/-- ADG1d: Strict topological ranking forbids any 2-cycle `(u -> v)` and `(v -> u)`. -/
theorem strict_rank_forbids_two_cycle
    (rank : Nat → Nat) (edges : List DagEdge)
    (hRanked : graphStrictlyRanked rank edges)
    (e1 e2 : DagEdge) (h1 : e1 ∈ edges) (h2 : e2 ∈ edges)
    (h12 : e1.dst = e2.src) (h21 : e2.dst = e1.src) :
    False := by
  have hLt1 := hRanked e1 h1
  have hLt2 := hRanked e2 h2
  rw [h12] at hLt1
  rw [h21] at hLt2
  omega

/-- ADG1e: If every node has topological rank `<= maxGraphDepth` (`8`), every
    directed path in a strictly ranked graph has hop count `k <= 8`. -/
theorem strict_rank_bounds_path_hops
    (rank : Nat → Nat) (edges : List DagEdge)
    (hRanked : graphStrictlyRanked rank edges)
    (hBound : ∀ n, rank n ≤ maxGraphDepth)
    {u v k : Nat} (hPath : ValidPath edges u v k) :
    k ≤ maxGraphDepth := by
  have hInc := strict_rank_increases_along_path rank edges hRanked hPath
  have hV := hBound v
  omega

/-- Lookup topological rank of node ID `nid` in an association list `(id, rank)`. -/
def lookupRank : List (Nat × Nat) → Nat → Option Nat
  | [], _ => none
  | (id, r) :: rest, nid => if id == nid then some r else lookupRank rest nid

/-- Total rank function extending `lookupRank` (defaults unmapped IDs to `0`). -/
def totalRank (ranks : List (Nat × Nat)) (nid : Nat) : Nat :=
  match lookupRank ranks nid with
  | some r => r
  | none   => 0

/-- Executable boolean check for a single edge under explicit topological ranks. -/
def edgeRankCheck (ranks : List (Nat × Nat)) (e : DagEdge) : Bool :=
  match lookupRank ranks e.src, lookupRank ranks e.dst with
  | some rs, some rd => decide (rs < rd ∧ rd ≤ maxGraphDepth)
  | _, _             => false

/-- Executable ADG1 structural validator: checks cooldown floor `>= 60s`,
    rank ceiling `<= 8` on every listed node, and strict rank increase on every edge. -/
def validateAdg1
    (ranks : List (Nat × Nat)) (edges : List DagEdge) (cooldownSec : Nat) : Bool :=
  decide (cooldownSec ≥ minCooldownSec) &&
  ranks.all (fun p => decide (p.2 ≤ maxGraphDepth)) &&
  edges.all (edgeRankCheck ranks)

private theorem lookupRank_bounded
    (ranks : List (Nat × Nat))
    (hAll : ranks.all (fun p => decide (p.2 ≤ maxGraphDepth)) = true)
    (nid : Nat) :
    totalRank ranks nid ≤ maxGraphDepth := by
  induction ranks with
  | nil =>
      simp [totalRank, lookupRank, maxGraphDepth]
  | cons p rest ih =>
      simp only [List.all, Bool.and_eq_true, decide_eq_true_eq] at hAll
      unfold totalRank lookupRank
      cases hEq : (p.1 == nid) with
      | true =>
          simp [hAll.1]
      | false =>
          simp only [Bool.false_eq_true, ↓reduceIte]
          exact ih hAll.2

private theorem edgeRankCheck_implies_totalRank_lt
    (ranks : List (Nat × Nat)) (e : DagEdge)
    (hOk : edgeRankCheck ranks e = true) :
    totalRank ranks e.src < totalRank ranks e.dst := by
  unfold edgeRankCheck at hOk
  unfold totalRank
  cases hS : lookupRank ranks e.src with
  | none =>
      rw [hS] at hOk
      cases hOk
  | some rs =>
      rw [hS] at hOk
      cases hD : lookupRank ranks e.dst with
      | none =>
          rw [hD] at hOk
          cases hOk
      | some rd =>
          rw [hD] at hOk
          simp only [decide_eq_true_eq] at hOk
          exact hOk.1

/-- ADG1f: Any graph accepted by `validateAdg1` strictly satisfies `cooldownSec >= 60`. -/
theorem validateAdg1_implies_cooldown_ge_60
    (ranks : List (Nat × Nat)) (edges : List DagEdge) (cooldownSec : Nat)
    (hOk : validateAdg1 ranks edges cooldownSec = true) :
    cooldownSec ≥ minCooldownSec := by
  unfold validateAdg1 at hOk
  simp only [Bool.and_eq_true, decide_eq_true_eq] at hOk
  exact hOk.1.1

/-- ADG1g: Any graph accepted by `validateAdg1` bounds every node's rank by `maxGraphDepth = 8`. -/
theorem validateAdg1_implies_ranks_bounded
    (ranks : List (Nat × Nat)) (edges : List DagEdge) (cooldownSec : Nat)
    (hOk : validateAdg1 ranks edges cooldownSec = true) :
    ∀ n, totalRank ranks n ≤ maxGraphDepth := by
  unfold validateAdg1 at hOk
  simp only [Bool.and_eq_true] at hOk
  intro n
  exact lookupRank_bounded ranks hOk.1.2 n

/-- ADG1h: Any graph accepted by `validateAdg1` is strictly topologically ranked on every edge. -/
theorem validateAdg1_implies_edges_strictly_ranked
    (ranks : List (Nat × Nat)) (edges : List DagEdge) (cooldownSec : Nat)
    (hOk : validateAdg1 ranks edges cooldownSec = true) :
    graphStrictlyRanked (totalRank ranks) edges := by
  unfold validateAdg1 at hOk
  simp only [Bool.and_eq_true] at hOk
  intro e he
  have hEdge := forall_of_list_all_true (edgeRankCheck ranks) edges hOk.2 e he
  exact edgeRankCheck_implies_totalRank_lt ranks e hEdge

/-- ADG1i: Cooldown below `60s` is unconditionally rejected by `validateAdg1`. -/
theorem validateAdg1_rejects_low_cooldown
    (ranks : List (Nat × Nat)) (edges : List DagEdge) (cooldownSec : Nat)
    (hLow : cooldownSec < minCooldownSec) :
    validateAdg1 ranks edges cooldownSec = false := by
  unfold validateAdg1
  have hNot : ¬ (cooldownSec ≥ minCooldownSec) := by omega
  simp [hNot]

/-- ADG1j: Any node assigned topological depth `> 8` is unconditionally rejected by `validateAdg1`. -/
theorem validateAdg1_rejects_depth_gt_8
    (ranks : List (Nat × Nat)) (edges : List DagEdge) (cooldownSec : Nat)
    (p : Nat × Nat) (hp : p ∈ ranks) (hGt : p.2 > maxGraphDepth) :
    validateAdg1 ranks edges cooldownSec = false := by
  unfold validateAdg1
  have hFalse : ranks.all (fun q => decide (q.2 ≤ maxGraphDepth)) = false := by
    apply list_all_false_of_exists
    refine ⟨p, hp, ?_⟩
    have hNot : ¬ (p.2 ≤ maxGraphDepth) := by omega
    simp [hNot]
  simp [hFalse]

/-- ADG1k: Any back-edge or self-loop (`rs >= rd`) is unconditionally rejected by `validateAdg1`. -/
theorem validateAdg1_rejects_back_edge
    (ranks : List (Nat × Nat)) (edges : List DagEdge) (cooldownSec : Nat)
    (e : DagEdge) (he : e ∈ edges) (rs rd : Nat)
    (hS : lookupRank ranks e.src = some rs)
    (hD : lookupRank ranks e.dst = some rd)
    (hGe : rs ≥ rd) :
    validateAdg1 ranks edges cooldownSec = false := by
  unfold validateAdg1
  have hEdgeFalse : edgeRankCheck ranks e = false := by
    unfold edgeRankCheck
    rw [hS, hD]
    have hNot : ¬ (rs < rd ∧ rd ≤ maxGraphDepth) := by omega
    simp [hNot]
  have hAllFalse : edges.all (edgeRankCheck ranks) = false :=
    list_all_false_of_exists (edgeRankCheck ranks) edges ⟨e, he, hEdgeFalse⟩
  simp [hAllFalse]

/-- ADG1l: End-to-end executable soundness — any graph passing `validateAdg1` is
    mathematically acyclic, has every path bounded by `<= 8` hops, and enforces
    cooldown `>= 60s`. -/
theorem validateAdg1_implies_acyclic_and_bounded
    (ranks : List (Nat × Nat)) (edges : List DagEdge) (cooldownSec : Nat)
    (hOk : validateAdg1 ranks edges cooldownSec = true) :
    cooldownSec ≥ minCooldownSec ∧
    (∀ u k, ¬ ValidPath edges u u k) ∧
    (∀ u v k, ValidPath edges u v k → k ≤ maxGraphDepth) := by
  have hCool := validateAdg1_implies_cooldown_ge_60 ranks edges cooldownSec hOk
  have hBound := validateAdg1_implies_ranks_bounded ranks edges cooldownSec hOk
  have hRanked := validateAdg1_implies_edges_strictly_ranked ranks edges cooldownSec hOk
  refine ⟨hCool, ?_, ?_⟩
  · intro u k
    exact strict_rank_implies_acyclic (totalRank ranks) edges hRanked u k
  · intro u v k hPath
    exact strict_rank_bounds_path_hops (totalRank ranks) edges hRanked hBound hPath


/-! ## ADG2 — Deterministic Requirements Join, 4-Bit KV Policy & Honest Readiness -/

/-- KV-cache quantization precision policy (`DH2` / `ADG2`).
    Strictly forbids `Q8_0`, `F16`, and `F32`; allows only `<= 4-bit` modes. -/
inductive KvPrecision where
  | GsqQ4_0
  | RotatedQ4_0
  | TurboQuantK3V2
  | Q8_0
  | F16
  | F32
  deriving DecidableEq, Repr

def KvPrecision.name : KvPrecision → String
  | .GsqQ4_0        => "gsq_q4_0"
  | .RotatedQ4_0    => "rotated_q4_0"
  | .TurboQuantK3V2 => "turboquant_k3v2"
  | .Q8_0           => "q8_0"
  | .F16            => "f16"
  | .F32            => "f32"

/-- Strict 4-bit KV policy predicate: `true` exclusively for `{gsq_q4_0, rotated_q4_0, turboquant_k3v2}`. -/
def kvPrecisionAllowed : KvPrecision → Bool
  | .GsqQ4_0        => true
  | .RotatedQ4_0    => true
  | .TurboQuantK3V2 => true
  | .Q8_0           => false
  | .F16            => false
  | .F32            => false

/-- Per-node deterministic resource, permission, sensor, and KV requirements. -/
structure NodeRequirement where
  peakRamMb : Nat
  fallbackRamMb : Nat
  hasFallback : Bool
  permMask : Nat
  sensorMask : Nat
  kvPrecision : KvPrecision
  deriving DecidableEq, Repr

/-- Whole-graph rolled-up requirements lattice element. -/
structure GraphRequirements where
  peakRamMb : Nat
  fallbackPeakRamMb : Nat
  canFallback : Bool
  permMask : Nat
  sensorMask : Nat
  kvAll4Bit : Bool
  deriving DecidableEq, Repr

/-- Effective fallback RAM for a single node (clamped to `peakRamMb` when fallback exists). -/
def nodeEffectiveFallbackRam (n : NodeRequirement) : Nat :=
  if n.hasFallback then min n.fallbackRamMb n.peakRamMb else n.peakRamMb

/-- Lift a single node requirement into `GraphRequirements`. -/
def singleNodeReq (n : NodeRequirement) : GraphRequirements :=
  { peakRamMb := n.peakRamMb
    fallbackPeakRamMb := nodeEffectiveFallbackRam n
    canFallback := n.hasFallback
    permMask := n.permMask
    sensorMask := n.sensorMask
    kvAll4Bit := kvPrecisionAllowed n.kvPrecision }

/-- Bottom (identity) requirements element for empty graph folds. -/
def emptyGraphReq : GraphRequirements :=
  { peakRamMb := 0
    fallbackPeakRamMb := 0
    canFallback := true
    permMask := 0
    sensorMask := 0
    kvAll4Bit := true }

/-- Monotonic lattice join of two `GraphRequirements` rollups:
    * `peakRamMb` takes `max`
    * `fallbackPeakRamMb` takes `max`
    * `permMask` and `sensorMask` take bitwise union (`|||`)
    * `kvAll4Bit` and `canFallback` take logical conjunction (`&&`) -/
def joinReq (a b : GraphRequirements) : GraphRequirements :=
  { peakRamMb := max a.peakRamMb b.peakRamMb
    fallbackPeakRamMb := max a.fallbackPeakRamMb b.fallbackPeakRamMb
    canFallback := a.canFallback && b.canFallback
    permMask := a.permMask ||| b.permMask
    sensorMask := a.sensorMask ||| b.sensorMask
    kvAll4Bit := a.kvAll4Bit && b.kvAll4Bit }

/-- Deterministic whole-graph requirements rollup across all nodes. -/
def rollupRequirements : List NodeRequirement → GraphRequirements
  | []      => emptyGraphReq
  | n :: ns => joinReq (singleNodeReq n) (rollupRequirements ns)

/-- Honest 4-state device readiness verdict (`HWI1` / `ADG2`). -/
inductive ReadinessVerdict where
  | ReadyNative
  | ReadyWithFallback
  | RequiresPairedLan
  | BlockedMissingRequirement
  deriving DecidableEq, Repr

def ReadinessVerdict.name : ReadinessVerdict → String
  | .ReadyNative               => "ready_native"
  | .ReadyWithFallback         => "ready_with_fallback"
  | .RequiresPairedLan         => "requires_paired_lan"
  | .BlockedMissingRequirement => "blocked_missing_requirement"

/-- Live hardware/power/thermal/permission snapshot of the target mobile device.
    * `thermalLevel`: `0` Nominal, `1` Fair, `2` Warm/Severe, `3` Critical. -/
structure DeviceCondition where
  availRamMb : Nat
  batteryPct : Nat
  pluggedIn : Bool
  thermalLevel : Nat
  availableSensorMask : Nat
  grantedPermMask : Nat
  deriving DecidableEq, Repr

/-- Bitmask inclusion predicate (`needed ⊆ available`). -/
def maskSatisfied (needed available : Nat) : Bool :=
  (needed &&& available) == needed

/-- Power or thermal constraint predicate (`(!pluggedIn ∧ batteryPct < 15) ∨ thermalLevel >= 2`). -/
def isPowerOrThermalConstrained (dev : DeviceCondition) : Bool :=
  (!dev.pluggedIn && decide (dev.batteryPct < 15)) || decide (dev.thermalLevel ≥ 2)

/-- Deterministic, honest device readiness evaluator (`ADG2`). -/
def evaluateReadiness (req : GraphRequirements) (dev : DeviceCondition) : ReadinessVerdict :=
  let sensorsOk := maskSatisfied req.sensorMask dev.availableSensorMask
  let permsOk := maskSatisfied req.permMask dev.grantedPermMask
  let constrained := isPowerOrThermalConstrained dev
  if !req.kvAll4Bit || !sensorsOk || !permsOk then
    .BlockedMissingRequirement
  else if decide (dev.availRamMb ≥ req.peakRamMb) && !constrained then
    .ReadyNative
  else if req.canFallback && decide (dev.availRamMb ≥ req.fallbackPeakRamMb) then
    .ReadyWithFallback
  else if decide (dev.availRamMb < req.peakRamMb) then
    .RequiresPairedLan
  else
    .BlockedMissingRequirement

/-! ### ADG2 Theorems -/

/-- ADG2a: `joinReq` peak RAM is commutative. -/
theorem joinReq_peakRam_comm (a b : GraphRequirements) :
    (joinReq a b).peakRamMb = (joinReq b a).peakRamMb := by
  unfold joinReq
  dsimp only
  omega

/-- ADG2b: `joinReq` peak RAM is associative. -/
theorem joinReq_peakRam_assoc (a b c : GraphRequirements) :
    (joinReq (joinReq a b) c).peakRamMb = (joinReq a (joinReq b c)).peakRamMb := by
  unfold joinReq
  dsimp only
  omega

/-- ADG2c: `joinReq` peak RAM dominates both operands. -/
theorem joinReq_peakRam_ge_both (a b : GraphRequirements) :
    a.peakRamMb ≤ (joinReq a b).peakRamMb ∧ b.peakRamMb ≤ (joinReq a b).peakRamMb := by
  unfold joinReq
  dsimp only
  omega

/-- ADG2d: `joinReq` permission union is commutative. -/
theorem joinReq_permMask_comm (a b : GraphRequirements) :
    (joinReq a b).permMask = (joinReq b a).permMask := by
  unfold joinReq
  dsimp only
  exact Nat.or_comm a.permMask b.permMask

/-- ADG2e: `joinReq` permission union is associative. -/
theorem joinReq_permMask_assoc (a b c : GraphRequirements) :
    (joinReq (joinReq a b) c).permMask = (joinReq a (joinReq b c)).permMask := by
  unfold joinReq
  dsimp only
  exact Nat.or_assoc a.permMask b.permMask c.permMask

/-- ADG2f: `joinReq` permission union is idempotent. -/
theorem joinReq_permMask_idem (a : GraphRequirements) :
    (joinReq a a).permMask = a.permMask := by
  unfold joinReq
  dsimp only
  exact Nat.or_self a.permMask

/-- ADG2g: Rolled-up peak RAM is `>=` every constituent node's `peakRamMb`. -/
theorem rollupRequirements_peakRam_ge_member (xs : List NodeRequirement) (n : NodeRequirement)
    (hMem : n ∈ xs) :
    n.peakRamMb ≤ (rollupRequirements xs).peakRamMb := by
  induction xs with
  | nil => cases hMem
  | cons hd tl ih =>
      unfold rollupRequirements joinReq singleNodeReq
      dsimp only
      cases hMem with
      | head => omega
      | tail _ hTail =>
          have hSub := ih hTail
          omega

/-- ADG2h: Strict 4-bit KV policy unconditionally forbids `Q8_0`, `F16`, and `F32`. -/
theorem kv_policy_forbids_q8_f16_f32 :
    kvPrecisionAllowed .Q8_0 = false ∧
    kvPrecisionAllowed .F16 = false ∧
    kvPrecisionAllowed .F32 = false := by
  exact ⟨rfl, rfl, rfl⟩

/-- ADG2i: Strict 4-bit KV policy permits all 3 quantized `<= 4-bit` modes. -/
theorem kv_policy_allows_4bit_set :
    kvPrecisionAllowed .GsqQ4_0 = true ∧
    kvPrecisionAllowed .RotatedQ4_0 = true ∧
    kvPrecisionAllowed .TurboQuantK3V2 = true := by
  exact ⟨rfl, rfl, rfl⟩

/-- ADG2j: Any graph violating the 4-bit KV policy is strictly blocked (`BlockedMissingRequirement`). -/
theorem forbidden_kv_blocks_readiness (req : GraphRequirements) (dev : DeviceCondition)
    (hBadKv : req.kvAll4Bit = false) :
    evaluateReadiness req dev = .BlockedMissingRequirement := by
  unfold evaluateReadiness
  simp [hBadKv]

/-- ADG2k: Missing any required hardware sensor strictly blocks readiness (`BlockedMissingRequirement`). -/
theorem missing_sensor_blocks_readiness (req : GraphRequirements) (dev : DeviceCondition)
    (hNoSensor : maskSatisfied req.sensorMask dev.availableSensorMask = false) :
    evaluateReadiness req dev = .BlockedMissingRequirement := by
  unfold evaluateReadiness
  simp [hNoSensor]

/-- ADG2l: Missing any required permission strictly blocks readiness (`BlockedMissingRequirement`). -/
theorem missing_permission_blocks_readiness (req : GraphRequirements) (dev : DeviceCondition)
    (hNoPerm : maskSatisfied req.permMask dev.grantedPermMask = false) :
    evaluateReadiness req dev = .BlockedMissingRequirement := by
  unfold evaluateReadiness
  simp [hNoPerm]

/-- ADG2m: Honest RAM gate — when `availRamMb < peakRamMb`, readiness NEVER claims `ReadyNative`. -/
theorem insufficient_ram_never_ready_native (req : GraphRequirements) (dev : DeviceCondition)
    (hLowRam : dev.availRamMb < req.peakRamMb) :
    evaluateReadiness req dev ≠ .ReadyNative := by
  unfold evaluateReadiness
  have hNotGe : ¬ (dev.availRamMb ≥ req.peakRamMb) := by omega
  simp only [hNotGe, decide_false, Bool.false_and]
  split
  · decide
  · simp only [Bool.false_eq_true, ↓reduceIte]
    split
    · decide
    · split <;> decide

private theorem powerOrThermal_true_of_low_battery (dev : DeviceCondition)
    (hUnplugged : dev.pluggedIn = false) (hBat : dev.batteryPct < 15) :
    isPowerOrThermalConstrained dev = true := by
  unfold isPowerOrThermalConstrained
  simp [hUnplugged, hBat]

private theorem powerOrThermal_true_of_high_thermal (dev : DeviceCondition)
    (hHot : dev.thermalLevel ≥ 2) :
    isPowerOrThermalConstrained dev = true := by
  unfold isPowerOrThermalConstrained
  simp [hHot]

/-- ADG2n: Honest battery gate — unplugged battery `< 15%` NEVER claims `ReadyNative`. -/
theorem low_battery_unplugged_never_ready_native (req : GraphRequirements) (dev : DeviceCondition)
    (hUnplugged : dev.pluggedIn = false) (hBat : dev.batteryPct < 15) :
    evaluateReadiness req dev ≠ .ReadyNative := by
  have hCon := powerOrThermal_true_of_low_battery dev hUnplugged hBat
  unfold evaluateReadiness
  simp only [hCon, Bool.not_true, Bool.and_false]
  split
  · decide
  · simp only [Bool.false_eq_true, ↓reduceIte]
    split
    · decide
    · split <;> decide

/-- ADG2o: Honest thermal gate — thermal state `>= 2` NEVER claims `ReadyNative`. -/
theorem high_thermal_never_ready_native (req : GraphRequirements) (dev : DeviceCondition)
    (hHot : dev.thermalLevel ≥ 2) :
    evaluateReadiness req dev ≠ .ReadyNative := by
  have hCon := powerOrThermal_true_of_high_thermal dev hHot
  unfold evaluateReadiness
  simp only [hCon, Bool.not_true, Bool.and_false]
  split
  · decide
  · simp only [Bool.false_eq_true, ↓reduceIte]
    split
    · decide
    · split <;> decide

/-- ADG2p: When KV/sensors/perms are valid but RAM `< peakRamMb` with no fallback,
    readiness honestly resolves to `RequiresPairedLan`. -/
theorem insufficient_ram_no_fallback_requires_paired_lan
    (req : GraphRequirements) (dev : DeviceCondition)
    (hKv : req.kvAll4Bit = true)
    (hSens : maskSatisfied req.sensorMask dev.availableSensorMask = true)
    (hPerm : maskSatisfied req.permMask dev.grantedPermMask = true)
    (hNoFb : req.canFallback = false)
    (hLowRam : dev.availRamMb < req.peakRamMb) :
    evaluateReadiness req dev = .RequiresPairedLan := by
  unfold evaluateReadiness
  have hNotGe : ¬ (dev.availRamMb ≥ req.peakRamMb) := by omega
  simp [hKv, hSens, hPerm, hNoFb, hNotGe, hLowRam]

/-- ADG2q: Exact biconditional characterization of `ReadyNative` — no fake-green verdicts possible. -/
theorem ready_native_iff_all_requirements_met (req : GraphRequirements) (dev : DeviceCondition) :
    evaluateReadiness req dev = .ReadyNative ↔
      (req.kvAll4Bit = true ∧
       maskSatisfied req.sensorMask dev.availableSensorMask = true ∧
       maskSatisfied req.permMask dev.grantedPermMask = true ∧
       dev.availRamMb ≥ req.peakRamMb ∧
       isPowerOrThermalConstrained dev = false) := by
  unfold evaluateReadiness
  cases hKv : req.kvAll4Bit <;>
    cases hSens : maskSatisfied req.sensorMask dev.availableSensorMask <;>
    cases hPerm : maskSatisfied req.permMask dev.grantedPermMask <;>
    cases hCon : isPowerOrThermalConstrained dev <;>
    by_cases hRam : dev.availRamMb ≥ req.peakRamMb <;>
    simp [hRam]
  all_goals
    split
    · decide
    · split <;> decide


/-! ## ADG3 — Taint-Fence & Zero-Egress Closure -/

/-- Three-level taint lattice across `SADG v1` edges and nodes. -/
inductive TaintClass where
  | TrustedLocal
  | SanitizedReviewed
  | UntrustedExternal
  deriving DecidableEq, Repr

def TaintClass.name : TaintClass → String
  | .TrustedLocal      => "trusted_local"
  | .SanitizedReviewed => "sanitized_reviewed"
  | .UntrustedExternal => "untrusted_external"

/-- Security-relevant node metadata used by the taint-fence and zero-egress closure proofs. -/
structure AdgSecurityNode where
  id : Nat
  nodeClass : NodeClass
  isUntrustedTrigger : Bool
  isTaintFence : Bool -- true for `TaintSanitizerFence` or `HumanBiometricApproval`
  isPrivilegedSink : Bool -- true for `EncryptedVaultWrite`, `PqSignPreview`, `AirlockExportPreview`
  cloudEgressBytes : Nat
  biometricEgressBytes : Nat
  deriving DecidableEq, Repr

/-- Directed reachability of `UntrustedExternal` data WITHOUT traversing any
    `TaintSanitizerFence` or `HumanBiometricApproval` guard (`isTaintFence = true`). -/
inductive UnfencedUntrustedReach
    (nodeOf : Nat → AdgSecurityNode) (edges : List DagEdge) : Nat → Prop where
  | trigger :
      ∀ u, (nodeOf u).isUntrustedTrigger = true →
           (nodeOf u).isTaintFence = false →
           UnfencedUntrustedReach nodeOf edges u
  | step :
      ∀ e ∈ edges,
        UnfencedUntrustedReach nodeOf edges e.src →
        (nodeOf e.dst).isTaintFence = false →
        UnfencedUntrustedReach nodeOf edges e.dst

/-- Inductive certificate guaranteeing that a graph's propagated taint labeling
    satisfies source marking, edge propagation across non-fences, and privileged-sink isolation. -/
def TaintFenceCertificate
    (nodeOf : Nat → AdgSecurityNode)
    (edges : List DagEdge)
    (taintOf : Nat → TaintClass) : Prop :=
  (∀ u, (nodeOf u).isUntrustedTrigger = true → (nodeOf u).isTaintFence = false →
        taintOf u = .UntrustedExternal) ∧
  (∀ e ∈ edges, taintOf e.src = .UntrustedExternal → (nodeOf e.dst).isTaintFence = false →
        taintOf e.dst = .UntrustedExternal) ∧
  (∀ u, (nodeOf u).isPrivilegedSink = true → taintOf u ≠ .UntrustedExternal)

/-- ADG3a: Core taint-fence soundness — if a `TaintFenceCertificate` holds for an
    arbitrary graph, NO `UntrustedExternal` trigger can reach ANY `Privileged` sink
    along ANY path of ANY length without passing through a `TaintSanitizerFence` or
    `HumanBiometricApproval` guard. -/
theorem taint_certificate_blocks_unfenced_path
    (nodeOf : Nat → AdgSecurityNode)
    (edges : List DagEdge)
    (taintOf : Nat → TaintClass)
    (hCert : TaintFenceCertificate nodeOf edges taintOf)
    (sink : Nat) (hPriv : (nodeOf sink).isPrivilegedSink = true) :
    ¬ UnfencedUntrustedReach nodeOf edges sink := by
  have hReachTainted : ∀ u, UnfencedUntrustedReach nodeOf edges u → taintOf u = .UntrustedExternal := by
    intro u hReach
    induction hReach with
    | trigger v hTrig hNoFence =>
        exact hCert.1 v hTrig hNoFence
    | step e he _ hNoFence ih =>
        exact hCert.2.1 e he ih hNoFence
  intro hBad
  have hSinkTainted := hReachTainted sink hBad
  exact hCert.2.2 sink hPriv hSinkTainted

/-- ADG3b: A direct unfenced edge from an `UntrustedExternal` trigger to a
    `Privileged` sink (that is not itself a fence) can NEVER satisfy a valid `TaintFenceCertificate`. -/
theorem unfenced_direct_edge_to_privileged_rejected
    (nodeOf : Nat → AdgSecurityNode)
    (edges : List DagEdge)
    (e : DagEdge) (he : e ∈ edges)
    (hTrig : (nodeOf e.src).isUntrustedTrigger = true)
    (hSrcNotFence : (nodeOf e.src).isTaintFence = false)
    (hDstNotFence : (nodeOf e.dst).isTaintFence = false)
    (hDstPriv : (nodeOf e.dst).isPrivilegedSink = true) :
    ∀ taintOf, ¬ TaintFenceCertificate nodeOf edges taintOf := by
  intro taintOf hCert
  have hReachSrc : UnfencedUntrustedReach nodeOf edges e.src :=
    UnfencedUntrustedReach.trigger e.src hTrig hSrcNotFence
  have hReachDst : UnfencedUntrustedReach nodeOf edges e.dst :=
    UnfencedUntrustedReach.step e he hReachSrc hDstNotFence
  exact taint_certificate_blocks_unfenced_path nodeOf edges taintOf hCert e.dst hDstPriv hReachDst

/-- ADG3c: A `TaintSanitizerFence` or `HumanBiometricApproval` node (`isTaintFence = true`)
    can NEVER be reached by an unfenced untrusted path (it unconditionally breaks untrusted reachability). -/
theorem fenced_node_blocks_untrusted_propagation
    (nodeOf : Nat → AdgSecurityNode)
    (edges : List DagEdge)
    (u : Nat) (hFence : (nodeOf u).isTaintFence = true) :
    ¬ UnfencedUntrustedReach nodeOf edges u := by
  intro hReach
  cases hReach with
  | trigger _ _ hFalse =>
      rw [hFence] at hFalse
      cases hFalse
  | step _ _ _ hFalse =>
      rw [hFence] at hFalse
      cases hFalse

/-- Lookup security node by ID (defaults to a harmless non-privileged trusted node). -/
def defaultSecurityNode (nid : Nat) : AdgSecurityNode :=
  { id := nid, nodeClass := .Processor, isUntrustedTrigger := false, isTaintFence := false,
    isPrivilegedSink := false, cloudEgressBytes := 0, biometricEgressBytes := 0 }

def lookupSecurityNode : List AdgSecurityNode → Nat → AdgSecurityNode
  | [], nid => defaultSecurityNode nid
  | n :: rest, nid => if n.id == nid then n else lookupSecurityNode rest nid

/-- Executable fixed-point untrusted-node propagation (`fuel` bounded by graph node count). -/
def stepUntrustedSet
    (nodes : List AdgSecurityNode) (edges : List DagEdge) (cur : List Nat) : List Nat :=
  let nextFromEdges :=
    edges.filterMap (fun e =>
      if cur.contains e.src && !(lookupSecurityNode nodes e.dst).isTaintFence && !cur.contains e.dst then
        some e.dst
      else
        none)
  cur ++ nextFromEdges

def propagateUntrustedLoop
    (nodes : List AdgSecurityNode) (edges : List DagEdge) : Nat → List Nat → List Nat
  | 0, cur => cur
  | fuel + 1, cur =>
      let nxt := stepUntrustedSet nodes edges cur
      if nxt.length == cur.length then cur else propagateUntrustedLoop nodes edges fuel nxt

/-- Compute all node IDs reachable from `UntrustedExternal` triggers without crossing a taint fence. -/
def computeUnfencedUntrustedNodes
    (nodes : List AdgSecurityNode) (edges : List DagEdge) : List Nat :=
  let seeds :=
    nodes.filterMap (fun n =>
      if n.isUntrustedTrigger && !n.isTaintFence then some n.id else none)
  propagateUntrustedLoop nodes edges (nodes.length + 1) seeds

/-- Executable taint-fence check: `true` iff NO privileged sink appears in `computeUnfencedUntrustedNodes`. -/
def validateTaintFence (nodes : List AdgSecurityNode) (edges : List DagEdge) : Bool :=
  let untrusted := computeUnfencedUntrustedNodes nodes edges
  nodes.all (fun n => !n.isPrivilegedSink || !untrusted.contains n.id)

/-- Sum of ambient cloud egress bytes across all nodes and edges. -/
def totalCloudEgress (nodes : List AdgSecurityNode) (edges : List DagEdge) : Nat :=
  nodes.foldl (fun acc n => acc + n.cloudEgressBytes) 0 +
  edges.foldl (fun acc e => acc + e.cloudEgressBytes) 0

/-- Sum of biometric payload egress bytes across all nodes and edges. -/
def totalBiometricEgress (nodes : List AdgSecurityNode) (edges : List DagEdge) : Nat :=
  nodes.foldl (fun acc n => acc + n.biometricEgressBytes) 0 +
  edges.foldl (fun acc e => acc + e.biometricEgressBytes) 0

/-- Executable zero-egress airlock check across all nodes and edges. -/
def validateZeroEgress (nodes : List AdgSecurityNode) (edges : List DagEdge) : Bool :=
  nodes.all (fun n => decide (n.cloudEgressBytes = 0 ∧ n.biometricEgressBytes = 0)) &&
  edges.all (fun e => decide (e.cloudEgressBytes = 0 ∧ e.biometricEgressBytes = 0))

private theorem foldl_add_zero {α : Type} (f : α → Nat) (xs : List α)
    (hZero : ∀ x ∈ xs, f x = 0) (init : Nat) :
    xs.foldl (fun acc x => acc + f x) init = init := by
  induction xs generalizing init with
  | nil => rfl
  | cons x rest ih =>
      simp only [List.foldl, hZero x (List.Mem.head _), Nat.add_zero]
      exact ih (fun y hy => hZero y (List.Mem.tail _ hy)) init

/-- ADG3d: Passing `validateZeroEgress` mathematically guarantees `totalCloudEgress = 0`
    and `totalBiometricEgress = 0` across every node and edge. -/
theorem zero_egress_check_implies_totals_zero
    (nodes : List AdgSecurityNode) (edges : List DagEdge)
    (hOk : validateZeroEgress nodes edges = true) :
    totalCloudEgress nodes edges = 0 ∧ totalBiometricEgress nodes edges = 0 := by
  unfold validateZeroEgress at hOk
  simp only [Bool.and_eq_true] at hOk
  have hNodes := forall_of_list_all_true _ nodes hOk.1
  have hEdges := forall_of_list_all_true _ edges hOk.2
  have hNC : ∀ n ∈ nodes, n.cloudEgressBytes = 0 := fun n hn => by
    have h := hNodes n hn; simp only [decide_eq_true_eq] at h; exact h.1
  have hNB : ∀ n ∈ nodes, n.biometricEgressBytes = 0 := fun n hn => by
    have h := hNodes n hn; simp only [decide_eq_true_eq] at h; exact h.2
  have hEC : ∀ e ∈ edges, e.cloudEgressBytes = 0 := fun e he => by
    have h := hEdges e he; simp only [decide_eq_true_eq] at h; exact h.1
  have hEB : ∀ e ∈ edges, e.biometricEgressBytes = 0 := fun e he => by
    have h := hEdges e he; simp only [decide_eq_true_eq] at h; exact h.2
  unfold totalCloudEgress totalBiometricEgress
  rw [foldl_add_zero (fun n => n.cloudEgressBytes) nodes hNC 0,
      foldl_add_zero (fun e => e.cloudEgressBytes) edges hEC 0,
      foldl_add_zero (fun n => n.biometricEgressBytes) nodes hNB 0,
      foldl_add_zero (fun e => e.biometricEgressBytes) edges hEB 0]
  exact ⟨rfl, rfl⟩

/-- ADG3e: Any node with `cloudEgressBytes > 0` fails `validateZeroEgress`. -/
theorem nonzero_node_cloud_egress_rejected
    (nodes : List AdgSecurityNode) (edges : List DagEdge)
    (n : AdgSecurityNode) (hn : n ∈ nodes) (hLeak : n.cloudEgressBytes > 0) :
    validateZeroEgress nodes edges = false := by
  unfold validateZeroEgress
  have hBad : nodes.all (fun x => decide (x.cloudEgressBytes = 0 ∧ x.biometricEgressBytes = 0)) = false := by
    apply list_all_false_of_exists
    refine ⟨n, hn, ?_⟩
    have hNot : ¬ (n.cloudEgressBytes = 0 ∧ n.biometricEgressBytes = 0) := by omega
    simp [hNot]
  rw [hBad]
  rfl

/-- ADG3f: Any node with `biometricEgressBytes > 0` fails `validateZeroEgress`. -/
theorem nonzero_node_biometric_egress_rejected
    (nodes : List AdgSecurityNode) (edges : List DagEdge)
    (n : AdgSecurityNode) (hn : n ∈ nodes) (hLeak : n.biometricEgressBytes > 0) :
    validateZeroEgress nodes edges = false := by
  unfold validateZeroEgress
  have hBad : nodes.all (fun x => decide (x.cloudEgressBytes = 0 ∧ x.biometricEgressBytes = 0)) = false := by
    apply list_all_false_of_exists
    refine ⟨n, hn, ?_⟩
    have hNot : ¬ (n.cloudEgressBytes = 0 ∧ n.biometricEgressBytes = 0) := by omega
    simp [hNot]
  rw [hBad]
  rfl

/-- ADG3g: Any edge with `cloudEgressBytes > 0 ∨ biometricEgressBytes > 0` fails `validateZeroEgress`. -/
theorem nonzero_edge_egress_rejected
    (nodes : List AdgSecurityNode) (edges : List DagEdge)
    (e : DagEdge) (he : e ∈ edges)
    (hLeak : e.cloudEgressBytes > 0 ∨ e.biometricEgressBytes > 0) :
    validateZeroEgress nodes edges = false := by
  unfold validateZeroEgress
  have hBad : edges.all (fun x => decide (x.cloudEgressBytes = 0 ∧ x.biometricEgressBytes = 0)) = false := by
    apply list_all_false_of_exists
    refine ⟨e, he, ?_⟩
    have hNot : ¬ (e.cloudEgressBytes = 0 ∧ e.biometricEgressBytes = 0) := by omega
    simp [hNot]
  rw [hBad]
  exact Bool.and_false _


/-! ## ADG4 — Bijective `GRAPH.json <-> HEARTBEAT.md` & `vN -> vN-1` Rollback -/

/-- Four fail-closed autonomy tiers declared in `HEARTBEAT.md` and `GRAPH.json`. -/
inductive AutonomyTier where
  | L0Observe
  | L1Draft
  | L2LocalSafeAct
  | L3BiometricSign
  deriving DecidableEq, Repr

def AutonomyTier.name : AutonomyTier → String
  | .L0Observe       => "L0_observe"
  | .L1Draft         => "L1_draft"
  | .L2LocalSafeAct  => "L2_local_safe_act"
  | .L3BiometricSign => "L3_biometric_sign"

/-- Canonical trigger schedules / events mirrored between `GRAPH.json` and `HEARTBEAT.md`. -/
inductive TriggerSpecId where
  | ReceiptOcrCaptured
  | BarometerDrop4Hpa
  | DailyCron0730
  | TreasuryWatchDataChange
  deriving DecidableEq, Repr

def TriggerSpecId.name : TriggerSpecId → String
  | .ReceiptOcrCaptured      => "receipt_ocr_captured"
  | .BarometerDrop4Hpa       => "barometer_drop_4hpa"
  | .DailyCron0730           => "daily_cron_0730"
  | .TreasuryWatchDataChange => "treasury_watch_data_change"

/-- Canonical safe cooldown presets (every preset strictly `>= 60s`). -/
inductive CooldownPreset where
  | Sec60
  | Sec300
  | Sec1800
  | Sec3600
  deriving DecidableEq, Repr

def CooldownPreset.seconds : CooldownPreset → Nat
  | .Sec60   => 60
  | .Sec300  => 300
  | .Sec1800 => 1800
  | .Sec3600 => 3600

def CooldownPreset.name : CooldownPreset → String
  | .Sec60   => "60"
  | .Sec300  => "300"
  | .Sec1800 => "1800"
  | .Sec3600 => "3600"

/-- Bijective human-editable control contract shared by `GRAPH.json` and `HEARTBEAT.md`. -/
structure HeartbeatControl where
  trigger : TriggerSpecId
  autonomy : AutonomyTier
  cooldown : CooldownPreset
  paused : Bool
  globalKillSwitch : Bool
  deriving DecidableEq, Repr

def boolStr : Bool → String
  | true  => "true"
  | false => "false"

def renderHeartbeatBody (hc : HeartbeatControl) : List String :=
  [ "trigger: " ++ hc.trigger.name
  , "autonomy: " ++ hc.autonomy.name
  , "cooldown_sec: " ++ hc.cooldown.name
  , "paused: " ++ boolStr hc.paused
  , "global_kill_switch: " ++ boolStr hc.globalKillSwitch ]

/-- Canonical `HEARTBEAT.md` document lines containing a fenced `swl-heartbeat` contract block. -/
def renderHeartbeatMd (hc : HeartbeatControl) : List String :=
  ["# HEARTBEAT.md", "```swl-heartbeat"] ++ renderHeartbeatBody hc ++ ["```"]

def parseTriggerLine : String → Option TriggerSpecId
  | "trigger: receipt_ocr_captured"       => some .ReceiptOcrCaptured
  | "trigger: barometer_drop_4hpa"        => some .BarometerDrop4Hpa
  | "trigger: daily_cron_0730"            => some .DailyCron0730
  | "trigger: treasury_watch_data_change" => some .TreasuryWatchDataChange
  | _                                     => none

def parseAutonomyLine : String → Option AutonomyTier
  | "autonomy: L0_observe"        => some .L0Observe
  | "autonomy: L1_draft"          => some .L1Draft
  | "autonomy: L2_local_safe_act" => some .L2LocalSafeAct
  | "autonomy: L3_biometric_sign" => some .L3BiometricSign
  | _                             => none

def parseCooldownLine : String → Option CooldownPreset
  | "cooldown_sec: 60"   => some .Sec60
  | "cooldown_sec: 300"  => some .Sec300
  | "cooldown_sec: 1800" => some .Sec1800
  | "cooldown_sec: 3600" => some .Sec3600
  | _                    => none

def parsePausedLine : String → Option Bool
  | "paused: true"  => some true
  | "paused: false" => some false
  | _               => none

def parseKillSwitchLine : String → Option Bool
  | "global_kill_switch: true"  => some true
  | "global_kill_switch: false" => some false
  | _                           => none

def parseHeartbeatBody : List String → Option HeartbeatControl
  | [lTrig, lAuto, lCool, lPause, lKill] =>
      match parseTriggerLine lTrig, parseAutonomyLine lAuto, parseCooldownLine lCool,
            parsePausedLine lPause, parseKillSwitchLine lKill with
      | some t, some a, some c, some p, some k =>
          some { trigger := t, autonomy := a, cooldown := c, paused := p, globalKillSwitch := k }
      | _, _, _, _, _ => none
  | _ => none

def takeUntilCloseFence : List String → Option (List String)
  | [] => none
  | line :: rest =>
      if line == "```" then some []
      else match takeUntilCloseFence rest with
        | some body => some (line :: body)
        | none      => none

def extractHeartbeatFence : List String → Option (List String)
  | [] => none
  | line :: rest =>
      if line == "```swl-heartbeat" then takeUntilCloseFence rest
      else extractHeartbeatFence rest

/-- Parse the canonical `swl-heartbeat` contract from a `HEARTBEAT.md` file. -/
def parseHeartbeatMd (lines : List String) : Option HeartbeatControl :=
  match extractHeartbeatFence lines with
  | some body => parseHeartbeatBody body
  | none      => none

private theorem parseTriggerLine_render (t : TriggerSpecId) :
    parseTriggerLine ("trigger: " ++ t.name) = some t := by
  cases t <;> rfl

private theorem parseAutonomyLine_render (a : AutonomyTier) :
    parseAutonomyLine ("autonomy: " ++ a.name) = some a := by
  cases a <;> rfl

private theorem parseCooldownLine_render (c : CooldownPreset) :
    parseCooldownLine ("cooldown_sec: " ++ c.name) = some c := by
  cases c <;> rfl

private theorem parsePausedLine_render (p : Bool) :
    parsePausedLine ("paused: " ++ boolStr p) = some p := by
  cases p <;> rfl

private theorem parseKillSwitchLine_render (k : Bool) :
    parseKillSwitchLine ("global_kill_switch: " ++ boolStr k) = some k := by
  cases k <;> rfl

private theorem parseHeartbeatBody_render (hc : HeartbeatControl) :
    parseHeartbeatBody (renderHeartbeatBody hc) = some hc := by
  cases hc with
  | mk t a c p k =>
      simp only [renderHeartbeatBody, parseHeartbeatBody,
        parseTriggerLine_render, parseAutonomyLine_render,
        parseCooldownLine_render, parsePausedLine_render, parseKillSwitchLine_render]

private theorem renderHeartbeatBody_no_close_fence (hc : HeartbeatControl) :
    "```" ∉ renderHeartbeatBody hc := by
  cases hc with
  | mk t a c p k =>
      cases t <;> cases a <;> cases c <;> cases p <;> cases k <;> decide

private theorem takeUntilCloseFence_append (body after : List String) (hNoClose : "```" ∉ body) :
    takeUntilCloseFence (body ++ "```" :: after) = some body := by
  induction body with
  | nil => simp [takeUntilCloseFence]
  | cons line rest ih =>
      have hNe : line ≠ "```" := fun hEq => hNoClose (hEq ▸ List.mem_cons_self ..)
      have hRest : "```" ∉ rest := fun hMem => hNoClose (List.mem_cons_of_mem line hMem)
      simp only [List.cons_append, takeUntilCloseFence, beq_iff_eq, hNe, ↓reduceIte, ih hRest]

private theorem extractHeartbeatFence_append (prose body after : List String)
    (hNoOpen : "```swl-heartbeat" ∉ prose) (hNoClose : "```" ∉ body) :
    extractHeartbeatFence (prose ++ "```swl-heartbeat" :: (body ++ "```" :: after)) = some body := by
  induction prose with
  | nil =>
      simp only [List.nil_append, extractHeartbeatFence, beq_self_eq_true, ↓reduceIte]
      exact takeUntilCloseFence_append body after hNoClose
  | cons line rest ih =>
      have hNe : line ≠ "```swl-heartbeat" := fun hEq => hNoOpen (hEq ▸ List.mem_cons_self ..)
      have hRest : "```swl-heartbeat" ∉ rest := fun hMem => hNoOpen (List.mem_cons_of_mem line hMem)
      simp only [List.cons_append, extractHeartbeatFence, beq_iff_eq, hNe, ↓reduceIte, ih hRest]

/-- ADG4a: Lossless bijective roundtrip `GRAPH.json <-> HEARTBEAT.md` — rendering
    and parsing ANY `HeartbeatControl` always recovers the exact control contract. -/
theorem parseHeartbeatMd_renderHeartbeatMd (hc : HeartbeatControl) :
    parseHeartbeatMd (renderHeartbeatMd hc) = some hc := by
  unfold parseHeartbeatMd renderHeartbeatMd
  have hNoOpen : "```swl-heartbeat" ∉ ["# HEARTBEAT.md"] := by decide
  have hShape :
      ["# HEARTBEAT.md", "```swl-heartbeat"] ++ renderHeartbeatBody hc ++ ["```"] =
      ["# HEARTBEAT.md"] ++ "```swl-heartbeat" :: (renderHeartbeatBody hc ++ "```" :: []) := by
    rfl
  rw [hShape, extractHeartbeatFence_append ["# HEARTBEAT.md"] (renderHeartbeatBody hc) []
        hNoOpen (renderHeartbeatBody_no_close_fence hc)]
  exact parseHeartbeatBody_render hc

/-- ADG4b: Human-authored Markdown prose surrounding the `swl-heartbeat` block
    never introduces silent drift during `HEARTBEAT.md` parsing. -/
theorem parseHeartbeatMd_ignores_prose
    (proseBefore proseAfter : List String) (hc : HeartbeatControl)
    (hNoOpen : "```swl-heartbeat" ∉ proseBefore) :
    parseHeartbeatMd (proseBefore ++ renderHeartbeatMd hc ++ proseAfter) = some hc := by
  unfold parseHeartbeatMd renderHeartbeatMd
  have hNoOpenAll : "```swl-heartbeat" ∉ (proseBefore ++ ["# HEARTBEAT.md"]) := by
    intro hMem
    rcases List.mem_append.mp hMem with h1 | h2
    · exact hNoOpen h1
    · simp at h2
  have hShape :
      proseBefore ++ (["# HEARTBEAT.md", "```swl-heartbeat"] ++ renderHeartbeatBody hc ++ ["```"]) ++ proseAfter =
      (proseBefore ++ ["# HEARTBEAT.md"]) ++
        "```swl-heartbeat" :: (renderHeartbeatBody hc ++ "```" :: proseAfter) := by
    simp [List.append_assoc]
  rw [hShape, extractHeartbeatFence_append (proseBefore ++ ["# HEARTBEAT.md"])
        (renderHeartbeatBody hc) proseAfter hNoOpenAll (renderHeartbeatBody_no_close_fence hc)]
  exact parseHeartbeatBody_render hc

/-- ADG4c: `renderHeartbeatMd` is strictly injective — distinct control states
    always produce distinct `HEARTBEAT.md` files. -/
theorem renderHeartbeatMd_injective (a b : HeartbeatControl)
    (h : renderHeartbeatMd a = renderHeartbeatMd b) :
    a = b := by
  have ha := parseHeartbeatMd_renderHeartbeatMd a
  have hb := parseHeartbeatMd_renderHeartbeatMd b
  rw [h] at ha
  rw [ha] at hb
  exact Option.some.inj hb

/-- Immutable versioned graph snapshot stored in `automations/snapshots/vNNNN_<sha8>.json`. -/
structure GraphSnapshot where
  revision : Nat
  graphDigest : Nat
  control : HeartbeatControl
  deriving DecidableEq, Repr

/-- Append-only execution receipt recorded in `automations/RUN_LEDGER.jsonl`. -/
structure RunReceipt where
  seqNo : Nat
  graphRevision : Nat
  cloudEgressBytes : Nat
  biometricEgressBytes : Nat
  deriving DecidableEq, Repr

/-- Permanent on-disk state of `automations/` (`GRAPH.json`, `HEARTBEAT.md`, `snapshots/`, `RUN_LEDGER.jsonl`). -/
structure AutomationStoreState where
  current : GraphSnapshot
  snapshots : List GraphSnapshot
  runLedger : List RunReceipt
  deriving DecidableEq, Repr

/-- Atomic graph edit: archives `current` into immutable `snapshots`, increments revision,
    updates digest + `HeartbeatControl`, and leaves `runLedger` untouched. -/
def commitGraphEdit
    (st : AutomationStoreState) (newDigest : Nat) (newControl : HeartbeatControl) :
    AutomationStoreState :=
  { current := { revision := st.current.revision + 1, graphDigest := newDigest, control := newControl }
    snapshots := st.current :: st.snapshots
    runLedger := st.runLedger }

/-- Append a new execution receipt to `RUN_LEDGER.jsonl` (strictly append-only). -/
def appendRunReceipt (st : AutomationStoreState) (r : RunReceipt) : AutomationStoreState :=
  { st with runLedger := st.runLedger ++ [r] }

/-- Instant 1-tap `vN -> vN-1` rollback: restores the most recent immutable snapshot
    without deleting any historical `RUN_LEDGER.jsonl` entry. -/
def rollbackPrevious (st : AutomationStoreState) : Option AutomationStoreState :=
  match st.snapshots with
  | []            => none
  | prev :: older => some { current := prev, snapshots := older, runLedger := st.runLedger }

/-- ADG4d: Editing `vN-1 -> vN` and immediately invoking `vN -> vN-1` rollback restores
    the exact prior `AutomationStoreState` (exact prior hash, revision, control, and ledger). -/
theorem commit_then_rollback_restores_exact_prior_state
    (st : AutomationStoreState) (newDigest : Nat) (newControl : HeartbeatControl) :
    rollbackPrevious (commitGraphEdit st newDigest newControl) = some st := by
  rfl

/-- ADG4e: Any successful rollback leaves `RUN_LEDGER.jsonl` bit-for-bit intact
    and preserves append-only monotonicity (`old.length <= new.length`). -/
theorem rollback_preserves_run_ledger_monotonic
    (st st' : AutomationStoreState)
    (hOk : rollbackPrevious st = some st') :
    st'.runLedger = st.runLedger ∧ st.runLedger.length ≤ st'.runLedger.length := by
  unfold rollbackPrevious at hOk
  cases hSnaps : st.snapshots with
  | nil =>
      rw [hSnaps] at hOk
      cases hOk
  | cons prev older =>
      rw [hSnaps] at hOk
      simp only [Option.some.injEq] at hOk
      rw [← hOk]
      exact ⟨rfl, Nat.le_refl _⟩

/-- ADG4f: Even when automation runs occur between an edit and a rollback, rolling back
    restores the exact prior `graphDigest` and `revision` while strictly preserving all
    prior AND new `RUN_LEDGER.jsonl` entries (monotonic prefix growth). -/
theorem commit_run_rollback_restores_hash_and_keeps_ledger
    (st : AutomationStoreState) (newDigest : Nat) (newControl : HeartbeatControl)
    (receipt : RunReceipt) :
    ∃ stFinal,
      rollbackPrevious (appendRunReceipt (commitGraphEdit st newDigest newControl) receipt) =
        some stFinal ∧
      stFinal.current.graphDigest = st.current.graphDigest ∧
      stFinal.current.revision = st.current.revision ∧
      stFinal.runLedger = st.runLedger ++ [receipt] ∧
      stFinal.runLedger.length = st.runLedger.length + 1 := by
  refine ⟨{ current := st.current, snapshots := st.snapshots, runLedger := st.runLedger ++ [receipt] },
          rfl, rfl, rfl, rfl, ?_⟩
  simp

/-- ADG4g: Appending a run receipt strictly increments `RUN_LEDGER.jsonl` length by `1`. -/
theorem append_run_receipt_monotonic (st : AutomationStoreState) (r : RunReceipt) :
    (appendRunReceipt st r).runLedger.length = st.runLedger.length + 1 := by
  simp [appendRunReceipt]

/-- ADG4h: Rollback with no prior snapshot fails closed (`none`). -/
theorem rollback_empty_snapshots_fails_closed (st : AutomationStoreState)
    (hEmpty : st.snapshots = []) :
    rollbackPrevious st = none := by
  unfold rollbackPrevious
  rw [hEmpty]


/-! ## ADG5 — Global Kill-Switch Supremacy & `L3` Biometric Enforcement -/

/-- Runtime dispatch request evaluated by the local trigger & cron executor. -/
structure DispatchRequest where
  globalKillSwitch : Bool
  flowPaused : Bool
  graphValid : Bool -- combined ADG1 (DAG/depth/cooldown) & ADG3 (taint-fence) validity
  readiness : ReadinessVerdict
  autonomyTier : AutonomyTier
  biometricSwPoh1Fresh : Bool
  cloudEgressBytes : Nat
  biometricPayloadBytes : Nat
  deriving DecidableEq, Repr

/-- Typed fail-closed dispatch decision (`ADG5`). -/
inductive DispatchOutcome where
  | AllowedNative
  | AllowedWithFallback
  | BlockedGlobalKillSwitch
  | BlockedFlowPaused
  | BlockedPrivacyEgress
  | BlockedGraphInvalid
  | BlockedHeadlessL3RequiresBiometric
  | BlockedReadiness
  deriving DecidableEq, Repr

def DispatchOutcome.name : DispatchOutcome → String
  | .AllowedNative                      => "allowed_native"
  | .AllowedWithFallback                => "allowed_with_fallback"
  | .BlockedGlobalKillSwitch            => "blocked_global_kill_switch"
  | .BlockedFlowPaused                  => "blocked_flow_paused"
  | .BlockedPrivacyEgress               => "blocked_privacy_egress"
  | .BlockedGraphInvalid                => "blocked_graph_invalid"
  | .BlockedHeadlessL3RequiresBiometric => "blocked_headless_l3_requires_biometric"
  | .BlockedReadiness                   => "blocked_readiness"

/-- Boolean execution gate: `true` strictly for `AllowedNative` and `AllowedWithFallback`. -/
def DispatchOutcome.isAllowed : DispatchOutcome → Bool
  | .AllowedNative       => true
  | .AllowedWithFallback => true
  | _                    => false

/-- Fail-closed runtime dispatch evaluator with Global Kill-Switch supremacy first. -/
def evaluateDispatch (req : DispatchRequest) : DispatchOutcome :=
  if req.globalKillSwitch = true then
    .BlockedGlobalKillSwitch
  else if req.flowPaused = true then
    .BlockedFlowPaused
  else if req.cloudEgressBytes ≠ 0 ∨ req.biometricPayloadBytes ≠ 0 then
    .BlockedPrivacyEgress
  else if req.graphValid = false then
    .BlockedGraphInvalid
  else if req.autonomyTier = .L3BiometricSign ∧ req.biometricSwPoh1Fresh = false then
    .BlockedHeadlessL3RequiresBiometric
  else
    match req.readiness with
    | .ReadyNative               => .AllowedNative
    | .ReadyWithFallback         => .AllowedWithFallback
    | .RequiresPairedLan         => .BlockedReadiness
    | .BlockedMissingRequirement => .BlockedReadiness

/-- ADG5a: Global Kill-Switch supremacy — whenever `globalKillSwitch = true`,
    dispatch unconditionally resolves to `BlockedGlobalKillSwitch` and `isAllowed = false`. -/
theorem global_kill_switch_supremacy (req : DispatchRequest)
    (hKill : req.globalKillSwitch = true) :
    evaluateDispatch req = .BlockedGlobalKillSwitch ∧
    (evaluateDispatch req).isAllowed = false := by
  unfold evaluateDispatch
  simp [hKill, DispatchOutcome.isAllowed]

/-- ADG5b: Headless `L3` wallet/signing execution (`biometricSwPoh1Fresh = false`) is
    ALWAYS blocked regardless of kill-switch, pause, readiness, or graph validity. -/
theorem headless_l3_always_blocked (req : DispatchRequest)
    (hL3 : req.autonomyTier = .L3BiometricSign)
    (hNoBio : req.biometricSwPoh1Fresh = false) :
    (evaluateDispatch req).isAllowed = false := by
  unfold evaluateDispatch
  by_cases hKill : req.globalKillSwitch = true
  · simp [hKill, DispatchOutcome.isAllowed]
  · by_cases hPause : req.flowPaused = true
    · simp [hKill, hPause, DispatchOutcome.isAllowed]
    · by_cases hEgr : req.cloudEgressBytes ≠ 0 ∨ req.biometricPayloadBytes ≠ 0
      · simp [hKill, hPause, hEgr, DispatchOutcome.isAllowed]
      · by_cases hVal : req.graphValid = false
        · simp [hKill, hPause, hEgr, hVal, DispatchOutcome.isAllowed]
        · simp [hKill, hPause, hEgr, hVal, hL3, hNoBio, DispatchOutcome.isAllowed]

/-- ADG5c: An active, valid, zero-egress `L3` flow without live `swpoh1` biometric approval
    specifically returns `BlockedHeadlessL3RequiresBiometric`. -/
theorem headless_l3_exact_block_when_active (req : DispatchRequest)
    (hKill : req.globalKillSwitch = false)
    (hPause : req.flowPaused = false)
    (hCloud : req.cloudEgressBytes = 0)
    (hBio : req.biometricPayloadBytes = 0)
    (hVal : req.graphValid = true)
    (hL3 : req.autonomyTier = .L3BiometricSign)
    (hNoBio : req.biometricSwPoh1Fresh = false) :
    evaluateDispatch req = .BlockedHeadlessL3RequiresBiometric := by
  unfold evaluateDispatch
  simp [hKill, hPause, hCloud, hBio, hVal, hL3, hNoBio]

/-- ADG5d: Exact biconditional characterization of allowed `L3` execution — requires
    kill-switch off, unpaused, `0 B` cloud & biometric egress, valid graph, fresh `swpoh1`
    biometric confirmation, and local readiness (`ReadyNative` or `ReadyWithFallback`). -/
theorem l3_dispatch_allowed_iff (req : DispatchRequest)
    (hL3 : req.autonomyTier = .L3BiometricSign) :
    (evaluateDispatch req).isAllowed = true ↔
      (req.globalKillSwitch = false ∧
       req.flowPaused = false ∧
       req.cloudEgressBytes = 0 ∧
       req.biometricPayloadBytes = 0 ∧
       req.graphValid = true ∧
       req.biometricSwPoh1Fresh = true ∧
       (req.readiness = .ReadyNative ∨ req.readiness = .ReadyWithFallback)) := by
  unfold evaluateDispatch
  cases hKill : req.globalKillSwitch <;>
    cases hPause : req.flowPaused <;>
    cases hVal : req.graphValid <;>
    cases hBio : req.biometricSwPoh1Fresh <;>
    cases hReady : req.readiness <;>
    by_cases hEgr : req.cloudEgressBytes ≠ 0 ∨ req.biometricPayloadBytes ≠ 0 <;>
    simp [hL3, hEgr, DispatchOutcome.isAllowed]
  all_goals omega

/-- ADG5e: Any non-zero ambient cloud egress or biometric payload egress blocks dispatch. -/
theorem nonzero_egress_blocks_dispatch (req : DispatchRequest)
    (hLeak : req.cloudEgressBytes > 0 ∨ req.biometricPayloadBytes > 0) :
    (evaluateDispatch req).isAllowed = false := by
  unfold evaluateDispatch
  have hNe : req.cloudEgressBytes ≠ 0 ∨ req.biometricPayloadBytes ≠ 0 := by omega
  by_cases hKill : req.globalKillSwitch = true
  · simp [hKill, DispatchOutcome.isAllowed]
  · by_cases hPause : req.flowPaused = true
    · simp [hKill, hPause, DispatchOutcome.isAllowed]
    · simp [hKill, hPause, hNe, DispatchOutcome.isAllowed]

/-- ADG5f: `RequiresPairedLan` and `BlockedMissingRequirement` readiness verdicts never allow local dispatch. -/
theorem blocked_readiness_never_dispatches (req : DispatchRequest)
    (hBlocked : req.readiness = .RequiresPairedLan ∨ req.readiness = .BlockedMissingRequirement) :
    (evaluateDispatch req).isAllowed = false := by
  unfold evaluateDispatch
  by_cases hKill : req.globalKillSwitch = true
  · simp [hKill, DispatchOutcome.isAllowed]
  · by_cases hPause : req.flowPaused = true
    · simp [hKill, hPause, DispatchOutcome.isAllowed]
    · by_cases hEgr : req.cloudEgressBytes ≠ 0 ∨ req.biometricPayloadBytes ≠ 0
      · simp [hKill, hPause, hEgr, DispatchOutcome.isAllowed]
      · by_cases hVal : req.graphValid = false
        · simp [hKill, hPause, hEgr, hVal, DispatchOutcome.isAllowed]
        · by_cases hL3 : req.autonomyTier = .L3BiometricSign ∧ req.biometricSwPoh1Fresh = false
          · simp [hKill, hPause, hEgr, hVal, hL3, DispatchOutcome.isAllowed]
          · rcases hBlocked with hR | hR <;>
              simp [hKill, hPause, hEgr, hVal, hL3, hR, DispatchOutcome.isAllowed]

/-- ADG5g: A paused individual automation flow unconditionally blocks dispatch. -/
theorem paused_flow_never_dispatches (req : DispatchRequest)
    (hPaused : req.flowPaused = true) :
    (evaluateDispatch req).isAllowed = false := by
  unfold evaluateDispatch
  by_cases hKill : req.globalKillSwitch = true
  · simp [hKill, DispatchOutcome.isAllowed]
  · simp [hKill, hPaused, DispatchOutcome.isAllowed]


/-! ## 4 Canonical Starter Blueprints (`SADG v1`) & Formal Witnesses -/

-- Bitmask constants for plain-language permissions & sensors
def permEncryptedVault : Nat   := 1
def permCameraOcr : Nat        := 2
def permBarometer : Nat        := 4
def permLocalAlerts : Nat      := 8
def permBiometricSign : Nat    := 16

def sensorCamera : Nat         := 1
def sensorBarometer : Nat      := 2
def sensorSecureEnclave : Nat  := 4

-- Canonical device profiles
def devFlagship8Gb : DeviceCondition :=
  { availRamMb := 4096, batteryPct := 82, pluggedIn := false, thermalLevel := 0,
    availableSensorMask := sensorCamera ||| sensorBarometer ||| sensorSecureEnclave,
    grantedPermMask := permEncryptedVault ||| permCameraOcr ||| permBarometer |||
                       permLocalAlerts ||| permBiometricSign }

def devIphoneX4Gb : DeviceCondition :=
  { availRamMb := 900, batteryPct := 76, pluggedIn := false, thermalLevel := 0,
    availableSensorMask := sensorCamera ||| sensorBarometer ||| sensorSecureEnclave,
    grantedPermMask := permEncryptedVault ||| permCameraOcr ||| permBarometer |||
                       permLocalAlerts ||| permBiometricSign }

def devLowBattery12Unplugged : DeviceCondition :=
  { devFlagship8Gb with batteryPct := 12, pluggedIn := false }

def devIpadNoBarometer : DeviceCondition :=
  { availRamMb := 6144, batteryPct := 90, pluggedIn := true, thermalLevel := 0,
    availableSensorMask := sensorCamera ||| sensorSecureEnclave,
    grantedPermMask := permEncryptedVault ||| permCameraOcr ||| permBarometer |||
                       permLocalAlerts ||| permBiometricSign }

-- Blueprint 1: receipt_ocr_expense_vault
-- 0: OCR Trigger -> 1: Taint Quarantine -> 2: Resource Gate -> 3: SI/ISO-4217 ETL
-- -> 4: FG-270M GBNF -> 5: Encrypted Vault + 6: UI Surface
def bp1Ranks : List (Nat × Nat) := [(0,0), (1,1), (2,2), (3,3), (4,4), (5,5), (6,5)]
def bp1Edges : List DagEdge :=
  [ localEdge 0 1, localEdge 1 2, localEdge 2 3, localEdge 3 4, localEdge 4 5, localEdge 4 6 ]
def bp1SecNodes : List AdgSecurityNode :=
  [ { id := 0, nodeClass := .Trigger, isUntrustedTrigger := true, isTaintFence := false,
      isPrivilegedSink := false, cloudEgressBytes := 0, biometricEgressBytes := 0 }
  , { id := 1, nodeClass := .Guard, isUntrustedTrigger := false, isTaintFence := true,
      isPrivilegedSink := false, cloudEgressBytes := 0, biometricEgressBytes := 0 }
  , { id := 2, nodeClass := .Guard, isUntrustedTrigger := false, isTaintFence := false,
      isPrivilegedSink := false, cloudEgressBytes := 0, biometricEgressBytes := 0 }
  , { id := 3, nodeClass := .Processor, isUntrustedTrigger := false, isTaintFence := false,
      isPrivilegedSink := false, cloudEgressBytes := 0, biometricEgressBytes := 0 }
  , { id := 4, nodeClass := .Processor, isUntrustedTrigger := false, isTaintFence := false,
      isPrivilegedSink := false, cloudEgressBytes := 0, biometricEgressBytes := 0 }
  , { id := 5, nodeClass := .Sink, isUntrustedTrigger := false, isTaintFence := false,
      isPrivilegedSink := true, cloudEgressBytes := 0, biometricEgressBytes := 0 }
  , { id := 6, nodeClass := .Sink, isUntrustedTrigger := false, isTaintFence := false,
      isPrivilegedSink := false, cloudEgressBytes := 0, biometricEgressBytes := 0 } ]
def bp1Reqs : List NodeRequirement :=
  [ { peakRamMb := 0, fallbackRamMb := 0, hasFallback := true,
      permMask := permCameraOcr, sensorMask := sensorCamera, kvPrecision := .GsqQ4_0 }
  , { peakRamMb := 0, fallbackRamMb := 0, hasFallback := true,
      permMask := 0, sensorMask := 0, kvPrecision := .GsqQ4_0 }
  , { peakRamMb := 320, fallbackRamMb := 0, hasFallback := true,
      permMask := permEncryptedVault, sensorMask := 0, kvPrecision := .GsqQ4_0 } ]
def bp1Control : HeartbeatControl :=
  { trigger := .ReceiptOcrCaptured, autonomy := .L2LocalSafeAct,
    cooldown := .Sec60, paused := false, globalKillSwitch := false }

-- Blueprint 2: migraine_barometer_alert
-- 0: Barometer Trigger (>=60s) -> 1: Sensor Check -> 2: FG-270M -> 3: Local Alert + 4: Symptom Log
def bp2Ranks : List (Nat × Nat) := [(0,0), (1,1), (2,2), (3,3), (4,3)]
def bp2Edges : List DagEdge :=
  [ localEdge 0 1, localEdge 1 2, localEdge 2 3, localEdge 2 4 ]
def bp2SecNodes : List AdgSecurityNode :=
  [ { id := 0, nodeClass := .Trigger, isUntrustedTrigger := false, isTaintFence := false,
      isPrivilegedSink := false, cloudEgressBytes := 0, biometricEgressBytes := 0 }
  , { id := 1, nodeClass := .Guard, isUntrustedTrigger := false, isTaintFence := false,
      isPrivilegedSink := false, cloudEgressBytes := 0, biometricEgressBytes := 0 }
  , { id := 2, nodeClass := .Processor, isUntrustedTrigger := false, isTaintFence := false,
      isPrivilegedSink := false, cloudEgressBytes := 0, biometricEgressBytes := 0 }
  , { id := 3, nodeClass := .Sink, isUntrustedTrigger := false, isTaintFence := false,
      isPrivilegedSink := false, cloudEgressBytes := 0, biometricEgressBytes := 0 }
  , { id := 4, nodeClass := .Sink, isUntrustedTrigger := false, isTaintFence := false,
      isPrivilegedSink := true, cloudEgressBytes := 0, biometricEgressBytes := 0 } ]
def bp2Reqs : List NodeRequirement :=
  [ { peakRamMb := 0, fallbackRamMb := 0, hasFallback := true,
      permMask := permBarometer, sensorMask := sensorBarometer, kvPrecision := .GsqQ4_0 }
  , { peakRamMb := 320, fallbackRamMb := 0, hasFallback := true,
      permMask := permLocalAlerts ||| permEncryptedVault, sensorMask := 0, kvPrecision := .GsqQ4_0 } ]
def bp2Control : HeartbeatControl :=
  { trigger := .BarometerDrop4Hpa, autonomy := .L1Draft,
    cooldown := .Sec300, paused := false, globalKillSwitch := false }

-- Blueprint 3: morning_sovereign_briefing
-- 0: Cron 07:30 L1 -> 1: Battery/Thermal Gate -> 2: LFM3 4-bit KV (w/ FG-270M fallback) -> 3: Briefing Surface
def bp3Ranks : List (Nat × Nat) := [(0,0), (1,1), (2,2), (3,3)]
def bp3Edges : List DagEdge :=
  [ localEdge 0 1, localEdge 1 2, localEdge 2 3 ]
def bp3SecNodes : List AdgSecurityNode :=
  [ { id := 0, nodeClass := .Trigger, isUntrustedTrigger := false, isTaintFence := false,
      isPrivilegedSink := false, cloudEgressBytes := 0, biometricEgressBytes := 0 }
  , { id := 1, nodeClass := .Guard, isUntrustedTrigger := false, isTaintFence := false,
      isPrivilegedSink := false, cloudEgressBytes := 0, biometricEgressBytes := 0 }
  , { id := 2, nodeClass := .Processor, isUntrustedTrigger := false, isTaintFence := false,
      isPrivilegedSink := false, cloudEgressBytes := 0, biometricEgressBytes := 0 }
  , { id := 3, nodeClass := .Sink, isUntrustedTrigger := false, isTaintFence := false,
      isPrivilegedSink := false, cloudEgressBytes := 0, biometricEgressBytes := 0 } ]
def bp3Reqs : List NodeRequirement :=
  [ { peakRamMb := 0, fallbackRamMb := 0, hasFallback := true,
      permMask := permEncryptedVault, sensorMask := 0, kvPrecision := .GsqQ4_0 }
  , { peakRamMb := 1450, fallbackRamMb := 320, hasFallback := true,
      permMask := permLocalAlerts, sensorMask := 0, kvPrecision := .TurboQuantK3V2 } ]
def bp3Control : HeartbeatControl :=
  { trigger := .DailyCron0730, autonomy := .L1Draft,
    cooldown := .Sec3600, paused := false, globalKillSwitch := false }

-- Blueprint 4: percolator_guarded_treasury_watch
-- 0: DataChange/Cron L3 -> 1: Percolator Guard -> 2: Mandatory swpoh1 Biometric Gate -> 3: PQ Sign Preview
def bp4Ranks : List (Nat × Nat) := [(0,0), (1,1), (2,2), (3,3)]
def bp4Edges : List DagEdge :=
  [ localEdge 0 1, localEdge 1 2, localEdge 2 3 ]
def bp4SecNodes : List AdgSecurityNode :=
  [ { id := 0, nodeClass := .Trigger, isUntrustedTrigger := true, isTaintFence := false,
      isPrivilegedSink := false, cloudEgressBytes := 0, biometricEgressBytes := 0 }
  , { id := 1, nodeClass := .Guard, isUntrustedTrigger := false, isTaintFence := false,
      isPrivilegedSink := false, cloudEgressBytes := 0, biometricEgressBytes := 0 }
  , { id := 2, nodeClass := .Guard, isUntrustedTrigger := false, isTaintFence := true,
      isPrivilegedSink := false, cloudEgressBytes := 0, biometricEgressBytes := 0 }
  , { id := 3, nodeClass := .Sink, isUntrustedTrigger := false, isTaintFence := false,
      isPrivilegedSink := true, cloudEgressBytes := 0, biometricEgressBytes := 0 } ]
def bp4Reqs : List NodeRequirement :=
  [ { peakRamMb := 0, fallbackRamMb := 0, hasFallback := true,
      permMask := permEncryptedVault ||| permBiometricSign, sensorMask := sensorSecureEnclave,
      kvPrecision := .RotatedQ4_0 } ]
def bp4Control : HeartbeatControl :=
  { trigger := .TreasuryWatchDataChange, autonomy := .L3BiometricSign,
    cooldown := .Sec60, paused := false, globalKillSwitch := false }

/-- Blueprint Witness 1: `receipt_ocr_expense_vault` passes ADG1–ADG5 with `320 MB` peak RAM,
    quarantines untrusted OCR taint before the encrypted vault sink, and preserves `0 B` egress. -/
theorem blueprint_receipt_ocr_expense_vault_verified :
    validateAdg1 bp1Ranks bp1Edges bp1Control.cooldown.seconds = true ∧
    validateTaintFence bp1SecNodes bp1Edges = true ∧
    validateZeroEgress bp1SecNodes bp1Edges = true ∧
    (rollupRequirements bp1Reqs).peakRamMb = 320 ∧
    evaluateReadiness (rollupRequirements bp1Reqs) devFlagship8Gb = .ReadyNative ∧
    evaluateReadiness (rollupRequirements bp1Reqs) devIphoneX4Gb = .ReadyNative ∧
    parseHeartbeatMd (renderHeartbeatMd bp1Control) = some bp1Control := by
  decide

/-- Blueprint Witness 2: `migraine_barometer_alert` passes ADG1–ADG5 on devices with a
    barometer and honestly reports `BlockedMissingRequirement` on barometer-less iPads. -/
theorem blueprint_migraine_barometer_alert_verified :
    validateAdg1 bp2Ranks bp2Edges bp2Control.cooldown.seconds = true ∧
    validateTaintFence bp2SecNodes bp2Edges = true ∧
    validateZeroEgress bp2SecNodes bp2Edges = true ∧
    (rollupRequirements bp2Reqs).peakRamMb = 320 ∧
    evaluateReadiness (rollupRequirements bp2Reqs) devFlagship8Gb = .ReadyNative ∧
    evaluateReadiness (rollupRequirements bp2Reqs) devIpadNoBarometer = .BlockedMissingRequirement ∧
    parseHeartbeatMd (renderHeartbeatMd bp2Control) = some bp2Control := by
  decide

/-- Blueprint Witness 3: `morning_sovereign_briefing` runs `LFM3-1.7B` natively on 8 GB
    flagships (`1450 MB`, 4-bit KV) and honestly downshifts to `ReadyWithFallback` (`320 MB`)
    on both 4 GB phones and unplugged `12%` battery. -/
theorem blueprint_morning_sovereign_briefing_verified :
    validateAdg1 bp3Ranks bp3Edges bp3Control.cooldown.seconds = true ∧
    validateTaintFence bp3SecNodes bp3Edges = true ∧
    validateZeroEgress bp3SecNodes bp3Edges = true ∧
    (rollupRequirements bp3Reqs).peakRamMb = 1450 ∧
    (rollupRequirements bp3Reqs).fallbackPeakRamMb = 320 ∧
    evaluateReadiness (rollupRequirements bp3Reqs) devFlagship8Gb = .ReadyNative ∧
    evaluateReadiness (rollupRequirements bp3Reqs) devIphoneX4Gb = .ReadyWithFallback ∧
    evaluateReadiness (rollupRequirements bp3Reqs) devLowBattery12Unplugged = .ReadyWithFallback ∧
    parseHeartbeatMd (renderHeartbeatMd bp3Control) = some bp3Control := by
  decide

/-- Blueprint Witness 4: `percolator_guarded_treasury_watch` quarantines untrusted inputs
    through the mandatory `swpoh1` biometric fence, blocks headless `L3` execution, and
    only permits dispatch when live biometric confirmation is present and kill-switch is off. -/
theorem blueprint_percolator_guarded_treasury_watch_verified :
    validateAdg1 bp4Ranks bp4Edges bp4Control.cooldown.seconds = true ∧
    validateTaintFence bp4SecNodes bp4Edges = true ∧
    validateZeroEgress bp4SecNodes bp4Edges = true ∧
    evaluateReadiness (rollupRequirements bp4Reqs) devFlagship8Gb = .ReadyNative ∧
    evaluateDispatch
      { globalKillSwitch := false, flowPaused := false, graphValid := true,
        readiness := .ReadyNative, autonomyTier := .L3BiometricSign,
        biometricSwPoh1Fresh := false, cloudEgressBytes := 0, biometricPayloadBytes := 0 } =
      .BlockedHeadlessL3RequiresBiometric ∧
    evaluateDispatch
      { globalKillSwitch := false, flowPaused := false, graphValid := true,
        readiness := .ReadyNative, autonomyTier := .L3BiometricSign,
        biometricSwPoh1Fresh := true, cloudEgressBytes := 0, biometricPayloadBytes := 0 } =
      .AllowedNative ∧
    evaluateDispatch
      { globalKillSwitch := true, flowPaused := false, graphValid := true,
        readiness := .ReadyNative, autonomyTier := .L3BiometricSign,
        biometricSwPoh1Fresh := true, cloudEgressBytes := 0, biometricPayloadBytes := 0 } =
      .BlockedGlobalKillSwitch := by
  decide


/-! ## `#eval` JSON Conformance Table Export (`automation_dataflow_graph_table.json`) -/

def q (s : String) : String := "\"" ++ s ++ "\""
def row (cells : List String) : String := "[" ++ ",".intercalate (cells.map q) ++ "]"

-- ADG1 rows (9 rows)
def adg1Row (cid : String) (desc : String)
    (ranks : List (Nat × Nat)) (edges : List DagEdge) (cooldown : Nat) : String :=
  let ok := validateAdg1 ranks edges cooldown
  row [ "adg1_dag_depth_cooldown"
      , cid
      , desc
      , "valid=" ++ toString ok ++ "|cooldown=" ++ toString cooldown ]

def adg1Rows : List String :=
  [ adg1Row "dag_4node_linear_valid"
      "nodes=4|max_rank=3|cycle=none|cooldown=120"
      [(0,0), (1,1), (2,2), (3,3)]
      [localEdge 0 1, localEdge 1 2, localEdge 2 3] 120
  , adg1Row "dag_depth_8_boundary_valid"
      "nodes=9|max_rank=8|cycle=none|cooldown=60"
      [(0,0), (1,1), (2,2), (3,3), (4,4), (5,5), (6,6), (7,7), (8,8)]
      [localEdge 0 1, localEdge 1 2, localEdge 2 3, localEdge 3 4,
       localEdge 4 5, localEdge 5 6, localEdge 6 7, localEdge 7 8] 60
  , adg1Row "dag_self_loop_rejected"
      "nodes=2|edge=1->1|cycle=self_loop|cooldown=60"
      [(0,0), (1,1)]
      [localEdge 0 1, localEdge 1 1] 60
  , adg1Row "dag_two_cycle_rejected"
      "nodes=2|edges=0->1,1->0|cycle=two_cycle|cooldown=60"
      [(0,0), (1,1)]
      [localEdge 0 1, localEdge 1 0] 60
  , adg1Row "dag_three_cycle_rejected"
      "nodes=3|edges=0->1,1->2,2->0|cycle=three_cycle|cooldown=300"
      [(0,0), (1,1), (2,2)]
      [localEdge 0 1, localEdge 1 2, localEdge 2 0] 300
  , adg1Row "dag_depth_9_over_cap_rejected"
      "nodes=10|max_rank=9|cycle=none|cooldown=60"
      [(0,0), (1,1), (2,2), (3,3), (4,4), (5,5), (6,6), (7,7), (8,8), (9,9)]
      [localEdge 0 1, localEdge 1 2, localEdge 2 3, localEdge 3 4,
       localEdge 4 5, localEdge 5 6, localEdge 6 7, localEdge 7 8, localEdge 8 9] 60
  , adg1Row "dag_cooldown_59_rejected"
      "nodes=2|max_rank=1|cycle=none|cooldown=59"
      [(0,0), (1,1)]
      [localEdge 0 1] 59
  , adg1Row "dag_cooldown_0_rejected"
      "nodes=2|max_rank=1|cycle=none|cooldown=0"
      [(0,0), (1,1)]
      [localEdge 0 1] 0
  , adg1Row "dag_diamond_branch_valid"
      "nodes=4|edges=0->1,0->2,1->3,2->3|max_rank=2|cooldown=60"
      [(0,0), (1,1), (2,1), (3,2)]
      [localEdge 0 1, localEdge 0 2, localEdge 1 3, localEdge 2 3] 60 ]

-- ADG2 rows (12 rows)
def adg2Row (cid : String) (desc : String)
    (reqs : List NodeRequirement) (dev : DeviceCondition) : String :=
  let r := rollupRequirements reqs
  let v := evaluateReadiness r dev
  row [ "adg2_requirements_kv_readiness"
      , cid
      , desc
      , "peak_ram=" ++ toString r.peakRamMb ++
        "|fb_ram=" ++ toString r.fallbackPeakRamMb ++
        "|perm_mask=" ++ toString r.permMask ++
        "|kv_ok=" ++ toString r.kvAll4Bit ++
        "|verdict=" ++ v.name ]

def reqLfm3NoFallback : List NodeRequirement :=
  [ { peakRamMb := 1450, fallbackRamMb := 1450, hasFallback := false,
      permMask := permEncryptedVault, sensorMask := 0, kvPrecision := .GsqQ4_0 } ]

def adg2Rows : List String :=
  [ adg2Row "flagship_8gb_lfm3_ready_native"
      "ram=4096|bat=82|plug=false|therm=0|peak=1450|fb=320|kv=turboquant_k3v2"
      bp3Reqs devFlagship8Gb
  , adg2Row "iphone_x_4gb_lfm3_downshifts_fallback"
      "ram=900|bat=76|plug=false|therm=0|peak=1450|fb=320|kv=turboquant_k3v2"
      bp3Reqs devIphoneX4Gb
  , adg2Row "flagship_8gb_battery_12_unplugged_downshifts"
      "ram=4096|bat=12|plug=false|therm=0|peak=1450|fb=320|kv=turboquant_k3v2"
      bp3Reqs devLowBattery12Unplugged
  , adg2Row "flagship_8gb_battery_12_plugged_in_ready_native"
      "ram=4096|bat=12|plug=true|therm=0|peak=1450|fb=320|kv=turboquant_k3v2"
      bp3Reqs { devFlagship8Gb with batteryPct := 12, pluggedIn := true }
  , adg2Row "flagship_8gb_thermal_t2_downshifts"
      "ram=4096|bat=82|plug=false|therm=2|peak=1450|fb=320|kv=turboquant_k3v2"
      bp3Reqs { devFlagship8Gb with thermalLevel := 2 }
  , adg2Row "flagship_8gb_thermal_t2_no_fallback_blocked"
      "ram=4096|bat=82|plug=false|therm=2|peak=1450|fb=none|kv=gsq_q4_0"
      reqLfm3NoFallback { devFlagship8Gb with thermalLevel := 2 }
  , adg2Row "iphone_x_4gb_no_fallback_requires_paired_lan"
      "ram=900|bat=76|plug=false|therm=0|peak=1450|fb=none|kv=gsq_q4_0"
      reqLfm3NoFallback devIphoneX4Gb
  , adg2Row "ipad_missing_barometer_blocked"
      "ram=6144|bat=90|plug=true|therm=0|missing_sensor=barometer"
      bp2Reqs devIpadNoBarometer
  , adg2Row "missing_biometric_permission_blocked"
      "ram=4096|bat=82|plug=false|therm=0|missing_perm=biometric"
      bp4Reqs { devFlagship8Gb with grantedPermMask := permEncryptedVault }
  , adg2Row "forbidden_kv_q8_0_blocked"
      "ram=4096|bat=82|plug=false|therm=0|kv=q8_0"
      [{ peakRamMb := 320, fallbackRamMb := 0, hasFallback := true,
         permMask := permEncryptedVault, sensorMask := 0, kvPrecision := .Q8_0 }]
      devFlagship8Gb
  , adg2Row "forbidden_kv_f16_blocked"
      "ram=4096|bat=82|plug=false|therm=0|kv=f16"
      [{ peakRamMb := 320, fallbackRamMb := 0, hasFallback := true,
         permMask := permEncryptedVault, sensorMask := 0, kvPrecision := .F16 }]
      devFlagship8Gb
  , adg2Row "forbidden_kv_f32_blocked"
      "ram=4096|bat=82|plug=false|therm=0|kv=f32"
      [{ peakRamMb := 320, fallbackRamMb := 0, hasFallback := true,
         permMask := permEncryptedVault, sensorMask := 0, kvPrecision := .F32 }]
      devFlagship8Gb ]

-- ADG3 rows (8 rows)
def adg3Row (cid : String) (desc : String)
    (nodes : List AdgSecurityNode) (edges : List DagEdge) : String :=
  let taintOk := validateTaintFence nodes edges
  let egrOk := validateZeroEgress nodes edges
  let cloud := totalCloudEgress nodes edges
  let bio := totalBiometricEgress nodes edges
  row [ "adg3_taint_fence_zero_egress"
      , cid
      , desc
      , "taint_ok=" ++ toString taintOk ++
        "|zero_egress=" ++ toString egrOk ++
        "|cloud_bytes=" ++ toString cloud ++
        "|bio_bytes=" ++ toString bio ]

def secUntrustedTrig (nid : Nat) : AdgSecurityNode :=
  { id := nid, nodeClass := .Trigger, isUntrustedTrigger := true, isTaintFence := false,
    isPrivilegedSink := false, cloudEgressBytes := 0, biometricEgressBytes := 0 }

def secTrustedTrig (nid : Nat) : AdgSecurityNode :=
  { id := nid, nodeClass := .Trigger, isUntrustedTrigger := false, isTaintFence := false,
    isPrivilegedSink := false, cloudEgressBytes := 0, biometricEgressBytes := 0 }

def secFence (nid : Nat) : AdgSecurityNode :=
  { id := nid, nodeClass := .Guard, isUntrustedTrigger := false, isTaintFence := true,
    isPrivilegedSink := false, cloudEgressBytes := 0, biometricEgressBytes := 0 }

def secProc (nid : Nat) : AdgSecurityNode :=
  { id := nid, nodeClass := .Processor, isUntrustedTrigger := false, isTaintFence := false,
    isPrivilegedSink := false, cloudEgressBytes := 0, biometricEgressBytes := 0 }

def secPrivSink (nid : Nat) : AdgSecurityNode :=
  { id := nid, nodeClass := .Sink, isUntrustedTrigger := false, isTaintFence := false,
    isPrivilegedSink := true, cloudEgressBytes := 0, biometricEgressBytes := 0 }

def adg3Rows : List String :=
  [ adg3Row "ocr_through_taint_fence_to_vault_ok"
      "path=untrusted_ocr->taint_fence->priv_vault|egress=0"
      [secUntrustedTrig 0, secFence 1, secPrivSink 2]
      [localEdge 0 1, localEdge 1 2]
  , adg3Row "ble_through_biometric_fence_to_wallet_ok"
      "path=untrusted_ble->etl->biometric_fence->priv_wallet|egress=0"
      [secUntrustedTrig 0, secProc 1, secFence 2, secPrivSink 3]
      [localEdge 0 1, localEdge 1 2, localEdge 2 3]
  , adg3Row "ocr_direct_to_vault_unfenced_rejected"
      "path=untrusted_ocr->priv_vault|fence=none"
      [secUntrustedTrig 0, secPrivSink 1]
      [localEdge 0 1]
  , adg3Row "ocr_two_hop_bypass_to_vault_rejected"
      "path=untrusted_ocr->etl->priv_vault|fence=none"
      [secUntrustedTrig 0, secProc 1, secPrivSink 2]
      [localEdge 0 1, localEdge 1 2]
  , adg3Row "trusted_cron_to_vault_no_fence_needed_ok"
      "path=trusted_cron->etl->priv_vault|egress=0"
      [secTrustedTrig 0, secProc 1, secPrivSink 2]
      [localEdge 0 1, localEdge 1 2]
  , adg3Row "cloud_egress_1byte_node_rejected"
      "path=trusted_cron->priv_vault|node_cloud_egress=1"
      [secTrustedTrig 0, { secPrivSink 1 with cloudEgressBytes := 1 }]
      [localEdge 0 1]
  , adg3Row "biometric_egress_16bytes_node_rejected"
      "path=trusted_cron->biometric_fence->priv_wallet|node_bio_egress=16"
      [secTrustedTrig 0, { secFence 1 with biometricEgressBytes := 16 }, secPrivSink 2]
      [localEdge 0 1, localEdge 1 2]
  , adg3Row "edge_cloud_egress_4bytes_rejected"
      "path=trusted_cron->priv_vault|edge_cloud_egress=4"
      [secTrustedTrig 0, secPrivSink 1]
      [{ src := 0, dst := 1, cloudEgressBytes := 4, biometricEgressBytes := 0 }] ]

-- ADG4 rows (7 rows)
def adg4RoundtripRow (cid : String) (hc : HeartbeatControl) (withProse : Bool) : String :=
  let rendered :=
    if withProse then
      ["User note before block"] ++ renderHeartbeatMd hc ++ ["User note after block"]
    else
      renderHeartbeatMd hc
  let ok := decide (parseHeartbeatMd rendered = some hc)
  row [ "adg4_heartbeat_bijection_rollback"
      , cid
      , "trigger=" ++ hc.trigger.name ++
        "|autonomy=" ++ hc.autonomy.name ++
        "|cooldown=" ++ hc.cooldown.name ++
        "|paused=" ++ boolStr hc.paused ++
        "|kill=" ++ boolStr hc.globalKillSwitch ++
        "|prose=" ++ boolStr withProse
      , "roundtrip_exact=" ++ toString ok ]

def adg4RollbackRows : List String :=
  let initSnap : GraphSnapshot := { revision := 1, graphDigest := 10101, control := bp1Control }
  let st0 : AutomationStoreState := { current := initSnap, snapshots := [], runLedger := [] }
  let st1 := commitGraphEdit st0 20202 { bp1Control with paused := true }
  let rbDirect :=
    match rollbackPrevious st1 with
    | none => "ok=false"
    | some s =>
        "ok=true|rev=" ++ toString s.current.revision ++
        "|digest=" ++ toString s.current.graphDigest ++
        "|ledger_len=" ++ toString s.runLedger.length
  let st2 := appendRunReceipt st1 { seqNo := 1, graphRevision := 2, cloudEgressBytes := 0, biometricEgressBytes := 0 }
  let rbAfterRun :=
    match rollbackPrevious st2 with
    | none => "ok=false"
    | some s =>
        "ok=true|rev=" ++ toString s.current.revision ++
        "|digest=" ++ toString s.current.graphDigest ++
        "|ledger_len=" ++ toString s.runLedger.length
  let rbEmpty :=
    match rollbackPrevious st0 with
    | none => "ok=false|reason=no_snapshot"
    | some _ => "ok=true"
  [ row [ "adg4_heartbeat_bijection_rollback"
        , "rollback_v2_to_v1_exact_digest"
        , "init_rev=1|init_digest=10101|edit_digest=20202|runs=0"
        , rbDirect ]
  , row [ "adg4_heartbeat_bijection_rollback"
        , "rollback_v2_to_v1_after_run_preserves_ledger"
        , "init_rev=1|init_digest=10101|edit_digest=20202|runs=1"
        , rbAfterRun ]
  , row [ "adg4_heartbeat_bijection_rollback"
        , "rollback_without_snapshot_fails_closed"
        , "init_rev=1|snapshots=0"
        , rbEmpty ] ]

def adg4Rows : List String :=
  [ adg4RoundtripRow "heartbeat_bijection_bp1_receipt_ocr" bp1Control false
  , adg4RoundtripRow "heartbeat_bijection_bp2_barometer" bp2Control false
  , adg4RoundtripRow "heartbeat_bijection_bp3_briefing_with_prose" bp3Control true
  , adg4RoundtripRow "heartbeat_bijection_bp4_treasury_kill_on"
      { bp4Control with globalKillSwitch := true } true ] ++ adg4RollbackRows

-- ADG5 rows (8 rows)
def adg5Row (cid : String) (req : DispatchRequest) : String :=
  let out := evaluateDispatch req
  row [ "adg5_kill_switch_l3_biometric"
      , cid
      , "kill=" ++ boolStr req.globalKillSwitch ++
        "|paused=" ++ boolStr req.flowPaused ++
        "|valid=" ++ boolStr req.graphValid ++
        "|readiness=" ++ req.readiness.name ++
        "|tier=" ++ req.autonomyTier.name ++
        "|swpoh1=" ++ boolStr req.biometricSwPoh1Fresh ++
        "|cloud=" ++ toString req.cloudEgressBytes ++
        "|bio=" ++ toString req.biometricPayloadBytes
      , "outcome=" ++ out.name ++ "|allowed=" ++ toString out.isAllowed ]

def adg5Rows : List String :=
  [ adg5Row "kill_switch_overrides_l1_ready_native"
      { globalKillSwitch := true, flowPaused := false, graphValid := true,
        readiness := .ReadyNative, autonomyTier := .L1Draft,
        biometricSwPoh1Fresh := false, cloudEgressBytes := 0, biometricPayloadBytes := 0 }
  , adg5Row "kill_switch_overrides_confirmed_l3"
      { globalKillSwitch := true, flowPaused := false, graphValid := true,
        readiness := .ReadyNative, autonomyTier := .L3BiometricSign,
        biometricSwPoh1Fresh := true, cloudEgressBytes := 0, biometricPayloadBytes := 0 }
  , adg5Row "paused_flow_blocks_dispatch"
      { globalKillSwitch := false, flowPaused := true, graphValid := true,
        readiness := .ReadyNative, autonomyTier := .L2LocalSafeAct,
        biometricSwPoh1Fresh := false, cloudEgressBytes := 0, biometricPayloadBytes := 0 }
  , adg5Row "headless_l3_blocked_requires_biometric"
      { globalKillSwitch := false, flowPaused := false, graphValid := true,
        readiness := .ReadyNative, autonomyTier := .L3BiometricSign,
        biometricSwPoh1Fresh := false, cloudEgressBytes := 0, biometricPayloadBytes := 0 }
  , adg5Row "confirmed_l3_zero_egress_allowed_native"
      { globalKillSwitch := false, flowPaused := false, graphValid := true,
        readiness := .ReadyNative, autonomyTier := .L3BiometricSign,
        biometricSwPoh1Fresh := true, cloudEgressBytes := 0, biometricPayloadBytes := 0 }
  , adg5Row "confirmed_l3_biometric_payload_leak_blocked"
      { globalKillSwitch := false, flowPaused := false, graphValid := true,
        readiness := .ReadyNative, autonomyTier := .L3BiometricSign,
        biometricSwPoh1Fresh := true, cloudEgressBytes := 0, biometricPayloadBytes := 16 }
  , adg5Row "l1_ready_with_fallback_allowed"
      { globalKillSwitch := false, flowPaused := false, graphValid := true,
        readiness := .ReadyWithFallback, autonomyTier := .L1Draft,
        biometricSwPoh1Fresh := false, cloudEgressBytes := 0, biometricPayloadBytes := 0 }
  , adg5Row "requires_paired_lan_blocked_locally"
      { globalKillSwitch := false, flowPaused := false, graphValid := true,
        readiness := .RequiresPairedLan, autonomyTier := .L1Draft,
        biometricSwPoh1Fresh := false, cloudEgressBytes := 0, biometricPayloadBytes := 0 } ]

-- Canonical Blueprint end-to-end rows (4 rows)
def blueprintRow (cid : String)
    (ranks : List (Nat × Nat)) (edges : List DagEdge)
    (secNodes : List AdgSecurityNode) (reqs : List NodeRequirement)
    (ctrl : HeartbeatControl) (dev : DeviceCondition) (swpoh1 : Bool) : String :=
  let adg1 := validateAdg1 ranks edges ctrl.cooldown.seconds
  let adg3 := validateTaintFence secNodes edges && validateZeroEgress secNodes edges
  let rollup := rollupRequirements reqs
  let ready := evaluateReadiness rollup dev
  let hbOk := decide (parseHeartbeatMd (renderHeartbeatMd ctrl) = some ctrl)
  let disp := evaluateDispatch
    { globalKillSwitch := ctrl.globalKillSwitch, flowPaused := ctrl.paused,
      graphValid := adg1 && adg3, readiness := ready, autonomyTier := ctrl.autonomy,
      biometricSwPoh1Fresh := swpoh1, cloudEgressBytes := 0, biometricPayloadBytes := 0 }
  row [ "canonical_blueprints"
      , cid
      , "nodes=" ++ toString secNodes.length ++
        "|edges=" ++ toString edges.length ++
        "|cooldown=" ++ toString ctrl.cooldown.seconds ++
        "|tier=" ++ ctrl.autonomy.name ++
        "|swpoh1=" ++ boolStr swpoh1
      , "adg1=" ++ toString adg1 ++
        "|adg3=" ++ toString adg3 ++
        "|peak_ram=" ++ toString rollup.peakRamMb ++
        "|ready=" ++ ready.name ++
        "|hb_biject=" ++ toString hbOk ++
        "|dispatch=" ++ disp.name ]

def blueprintRows : List String :=
  [ blueprintRow "bp1_receipt_ocr_expense_vault"
      bp1Ranks bp1Edges bp1SecNodes bp1Reqs bp1Control devFlagship8Gb false
  , blueprintRow "bp2_migraine_barometer_alert"
      bp2Ranks bp2Edges bp2SecNodes bp2Reqs bp2Control devFlagship8Gb false
  , blueprintRow "bp3_morning_sovereign_briefing_4gb_downshift"
      bp3Ranks bp3Edges bp3SecNodes bp3Reqs bp3Control devIphoneX4Gb false
  , blueprintRow "bp4_percolator_guarded_treasury_watch_headless_blocked"
      bp4Ranks bp4Edges bp4SecNodes bp4Reqs bp4Control devFlagship8Gb false ]

def exportTable : String :=
  "[" ++
    ",".intercalate (adg1Rows ++ adg2Rows ++ adg3Rows ++ adg4Rows ++ adg5Rows ++ blueprintRows) ++
  "]"

end AutomationDataflowGraph

#eval AutomationDataflowGraph.exportTable
