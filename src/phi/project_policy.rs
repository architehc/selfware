//! Governance policy (`PhiProjectPolicy`) and autonomous tick enforcer
//! (`PhiPolicyEnforcer`) for Phi time & project management.

use std::collections::BTreeSet;
use std::fmt;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use super::policy::{PhiPresence, PresenceChannel, SignalSeverity};
use super::project_tracker::{ProjectTracker, TaskDodState, TaskPriority, TaskProgressState};
use crate::supervision::run_supervisor::{CascadeTier, RunId, RunStatus};

/// Attention cadence mode for Phi notifications and digest summaries.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, Default,
)]
#[serde(rename_all = "snake_case")]
pub enum PhiFocusMode {
    /// Suppress non-critical ambient chatter; only immediate configured interrupts break in.
    DeepWork,
    /// Standard attention-economy cadence via `PhiPresence` quotas.
    #[default]
    Balanced,
    /// Surface checkpoints, caveat verifiers, and tier switches proactively.
    HandsOn,
}

impl PhiFocusMode {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::DeepWork => "deep_work",
            Self::Balanced => "balanced",
            Self::HandsOn => "hands_on",
        }
    }

    pub fn from_str_opt(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().replace('-', "_").as_str() {
            "deep_work" | "deepwork" | "deep" => Some(Self::DeepWork),
            "balanced" => Some(Self::Balanced),
            "hands_on" | "handson" => Some(Self::HandsOn),
            _ => None,
        }
    }
}

impl fmt::Display for PhiFocusMode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Event classes that may trigger an operator interrupt according to `interrupt_on`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PhiInterruptTrigger {
    /// Engine crash (`FROST`) requiring manual intervention — immediate interrupt.
    Frost,
    /// Pending R4 directory/edit permission approval — immediate interrupt.
    Permission,
    /// P0 task/milestone slip at 80% timebox checkpoint — routed through `PhiPresence` quota.
    P0Slip,
}

impl PhiInterruptTrigger {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Frost => "frost",
            Self::Permission => "permission",
            Self::P0Slip => "p0_slip",
        }
    }

    pub fn from_str_opt(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().replace('-', "_").as_str() {
            "frost" => Some(Self::Frost),
            "permission" | "perm" => Some(Self::Permission),
            "p0_slip" | "p0slip" | "slip" => Some(Self::P0Slip),
            _ => None,
        }
    }
}

impl fmt::Display for PhiInterruptTrigger {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

fn default_task_timebox_mins() -> u64 {
    30
}

fn default_checkpoint_pcts() -> [u8; 2] {
    [50, 80]
}

fn default_stall_replan_mins() -> u64 {
    10
}

fn default_true() -> bool {
    true
}

fn default_p0_tier() -> CascadeTier {
    CascadeTier::Deep
}

fn default_normal_tier() -> CascadeTier {
    CascadeTier::Fast
}

fn default_triage_tier() -> CascadeTier {
    CascadeTier::Reflex
}

fn default_max_parallel_agents() -> usize {
    4
}

fn default_battery_max_parallel_agents() -> usize {
    2
}

pub fn default_interrupt_on() -> BTreeSet<PhiInterruptTrigger> {
    let mut set = BTreeSet::new();
    set.insert(PhiInterruptTrigger::Frost);
    set.insert(PhiInterruptTrigger::Permission);
    set.insert(PhiInterruptTrigger::P0Slip);
    set
}

/// Governance policy for Phi project timeboxes, DoD gates, cascade routing, and attention.
///
/// Bound to `[phi.policy]` in `selfware.toml` (`PhiProjectPolicyConfig`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PhiProjectPolicy {
    // --- Timeboxes & Deadlines ---
    #[serde(default = "default_task_timebox_mins")]
    pub default_task_timebox_mins: u64,
    #[serde(default = "default_checkpoint_pcts")]
    pub checkpoint_pcts: [u8; 2],
    #[serde(default = "default_stall_replan_mins")]
    pub stall_replan_mins: u64,
    #[serde(default)]
    pub milestone_deadline_utc: Option<DateTime<Utc>>,

    // --- Definition of Done (DoD) ---
    #[serde(default = "default_true")]
    pub require_clean_success: bool,
    #[serde(default = "default_true")]
    pub require_test_pass: bool,
    #[serde(default = "default_true")]
    pub auto_verify_caveats: bool,
    #[serde(default = "default_true")]
    pub forbid_unmetered_tokens: bool,
    #[serde(default = "default_true")]
    pub block_on_taint: bool,

    // --- Compute & Tier Routing ---
    #[serde(default = "default_p0_tier")]
    pub p0_tier: CascadeTier,
    #[serde(default = "default_normal_tier")]
    pub normal_tier: CascadeTier,
    #[serde(default = "default_triage_tier")]
    pub triage_tier: CascadeTier,
    #[serde(default = "default_max_parallel_agents")]
    pub max_parallel_agents: usize,
    #[serde(default = "default_battery_max_parallel_agents")]
    pub battery_max_parallel_agents: usize,
    #[serde(default = "default_true")]
    pub offline_fallback_fg270m: bool,

    // --- Attention & Cadence ---
    #[serde(default)]
    pub focus_mode: PhiFocusMode,
    #[serde(default)]
    pub digest_cron: Option<String>,
    #[serde(default = "default_interrupt_on")]
    pub interrupt_on: BTreeSet<PhiInterruptTrigger>,
}

impl Default for PhiProjectPolicy {
    fn default() -> Self {
        Self {
            default_task_timebox_mins: default_task_timebox_mins(),
            checkpoint_pcts: default_checkpoint_pcts(),
            stall_replan_mins: default_stall_replan_mins(),
            milestone_deadline_utc: None,
            require_clean_success: true,
            require_test_pass: true,
            auto_verify_caveats: true,
            forbid_unmetered_tokens: true,
            block_on_taint: true,
            p0_tier: default_p0_tier(),
            normal_tier: default_normal_tier(),
            triage_tier: default_triage_tier(),
            max_parallel_agents: default_max_parallel_agents(),
            battery_max_parallel_agents: default_battery_max_parallel_agents(),
            offline_fallback_fg270m: true,
            focus_mode: PhiFocusMode::Balanced,
            digest_cron: None,
            interrupt_on: default_interrupt_on(),
        }
    }
}

impl PhiProjectPolicy {
    /// Validate policy bounds so neither TOML loading nor `/api/phi/policy` accepts broken values.
    pub fn validate(&self) -> Result<(), String> {
        if self.default_task_timebox_mins == 0 {
            return Err("phi.policy.default_task_timebox_mins must be >= 1".to_string());
        }
        if self.stall_replan_mins == 0 {
            return Err("phi.policy.stall_replan_mins must be >= 1".to_string());
        }
        let [c50, c80] = self.checkpoint_pcts;
        if c50 == 0 || c80 == 0 || c50 >= c80 || c80 > 100 {
            return Err(format!(
                "phi.policy.checkpoint_pcts must satisfy 0 < first < second <= 100, got [{c50}, {c80}]"
            ));
        }
        if self.max_parallel_agents == 0 || self.max_parallel_agents > 256 {
            return Err(format!(
                "phi.policy.max_parallel_agents must be in 1..=256, got {}",
                self.max_parallel_agents
            ));
        }
        if self.battery_max_parallel_agents == 0 || self.battery_max_parallel_agents > 256 {
            return Err(format!(
                "phi.policy.battery_max_parallel_agents must be in 1..=256, got {}",
                self.battery_max_parallel_agents
            ));
        }
        if let Some(ref cron) = self.digest_cron {
            if cron.trim().is_empty() {
                return Err("phi.policy.digest_cron must not be empty when set".to_string());
            }
        }
        Ok(())
    }

    /// Priority-to-tier routing (`P0 -> p0_tier`, `Normal -> normal_tier`, `Triage -> triage_tier`).
    pub const fn tier_for_priority(&self, priority: TaskPriority) -> CascadeTier {
        match priority {
            TaskPriority::P0 => self.p0_tier,
            TaskPriority::Normal => self.normal_tier,
            TaskPriority::Triage => self.triage_tier,
        }
    }

    /// Effective parallel subagent cap respecting battery posture.
    pub fn effective_max_parallel_agents(&self, on_battery: bool) -> usize {
        if on_battery {
            self.battery_max_parallel_agents
                .min(self.max_parallel_agents)
                .max(1)
        } else {
            self.max_parallel_agents.max(1)
        }
    }

    /// Check whether a task's DoD evidence satisfies policy before promoting to `Verified`.
    pub fn check_dod_for_verified(
        &self,
        dod: &TaskDodState,
        session_taint_active: bool,
    ) -> Result<(), Vec<String>> {
        let mut unmet = Vec::new();
        if self.require_clean_success && !dod.clean_success {
            unmet.push("clean_success is false".to_string());
        }
        if self.require_test_pass && !dod.test_pass {
            unmet.push("test_pass is false".to_string());
        }
        if dod.unresolved_ledger_obligations > 0 {
            unmet.push(format!(
                "{} unresolved ledger obligation(s)",
                dod.unresolved_ledger_obligations
            ));
        }
        if self.block_on_taint && (session_taint_active || dod.unverified_taint_blockers > 0) {
            unmet.push("session taint blocker active".to_string());
        }
        if self.forbid_unmetered_tokens && dod.unmetered_tokens {
            unmet.push("unmetered token consumption forbidden by policy".to_string());
        }
        if unmet.is_empty() {
            Ok(())
        } else {
            Err(unmet)
        }
    }

    /// Verifier tier selected for auto-verifying `CompletedWithCaveat` tasks.
    pub const fn verifier_tier_for_caveat(&self) -> CascadeTier {
        match self.normal_tier {
            CascadeTier::Reflex => CascadeTier::Fast,
            other => other,
        }
    }

    /// Render a concise human-readable summary of the active policy.
    pub fn format_summary(&self) -> String {
        let triggers: Vec<&str> = self.interrupt_on.iter().map(|t| t.as_str()).collect();
        let deadline = self
            .milestone_deadline_utc
            .map(|d| d.to_rfc3339())
            .unwrap_or_else(|| "none".to_string());
        let cron = self.digest_cron.as_deref().unwrap_or("none");
        [
            "Phi Project Policy:".to_string(),
            format!(
                "  Timeboxes & Checkpoints : default={}m · checkpoints=[{}%, {}%] · stall_replan={}m · deadline={}",
                self.default_task_timebox_mins,
                self.checkpoint_pcts[0],
                self.checkpoint_pcts[1],
                self.stall_replan_mins,
                deadline
            ),
            format!(
                "  Definition of Done (DoD): clean_success={} · test_pass={} · auto_verify_caveats={} · forbid_unmetered_tokens={} · block_on_taint={}",
                self.require_clean_success,
                self.require_test_pass,
                self.auto_verify_caveats,
                self.forbid_unmetered_tokens,
                self.block_on_taint
            ),
            format!(
                "  Cascade Tier Routing    : P0={} · Normal={} · Triage={} · max_parallel={} (battery={}) · offline_fg270m={}",
                self.p0_tier,
                self.normal_tier,
                self.triage_tier,
                self.max_parallel_agents,
                self.battery_max_parallel_agents,
                self.offline_fallback_fg270m
            ),
            format!(
                "  Attention & Interrupts  : focus_mode={} · digest_cron={} · interrupt_on=[{}]",
                self.focus_mode,
                cron,
                triggers.join(", ")
            ),
        ]
        .join("\n")
    }
}

/// Information about a recently settled `CompletedWithCaveat` run evaluated by [`PhiPolicyEnforcer`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CaveatRunNotice {
    pub task_id: String,
    pub run_id: Option<RunId>,
    pub role: Option<String>,
    pub caveat: String,
}

/// Runtime inputs for one [`PhiPolicyEnforcer::evaluate_tick`] evaluation cycle.
#[derive(Debug, Clone)]
pub struct TickContext {
    pub now_ms: u64,
    pub now_utc: DateTime<Utc>,
    pub on_battery: bool,
    pub active_frost_incidents: Vec<String>,
    pub pending_permissions: Vec<String>,
    pub session_taint_active: bool,
    pub recent_caveated_runs: Vec<CaveatRunNotice>,
}

impl Default for TickContext {
    fn default() -> Self {
        Self {
            now_ms: 0,
            now_utc: Utc::now(),
            on_battery: false,
            active_frost_incidents: Vec::new(),
            pending_permissions: Vec::new(),
            session_taint_active: false,
            recent_caveated_runs: Vec::new(),
        }
    }
}

/// Concrete autonomous action emitted by [`PhiPolicyEnforcer::evaluate_tick`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PolicyDirective {
    /// Emit `Steer` / `NarrowScope` at the 50% timebox checkpoint when zero progress occurred.
    Steer {
        task_id: String,
        action: String,
        reason: String,
    },
    /// Freeze spawning new non-P0 tasks when an 80% checkpoint hits `< 50%` verified.
    FreezeNonP0Spawns {
        milestone_id: String,
        verified_pct: f64,
        reason: String,
    },
    /// Propose a scope cut or model-tier upgrade at the 80% checkpoint.
    ProposeScopeOrTierChange {
        task_id: String,
        milestone_id: String,
        suggested_tier: CascadeTier,
        reason: String,
    },
    /// Refuse to promote a `CompletedWithCaveat` task to `Verified`.
    RefuseVerifiedPromotion { task_id: String, reason: String },
    /// Spawn a targeted `Verifier` subagent (`Fast`/`Deep`) for a caveated task.
    SpawnVerifier {
        task_id: String,
        parent_run_id: Option<RunId>,
        tier: CascadeTier,
        reason: String,
    },
    /// Immediate operator interrupt (`Frost` / `Permission`) bypassing `PhiPresence` deferral.
    ImmediateInterrupt {
        trigger: PhiInterruptTrigger,
        target_id: String,
        reason: String,
    },
    /// Signal routed through `PhiPresence` (respecting `High=2`, `Medium=3` evidence quotas).
    PresenceSignal {
        signal_id: String,
        severity: SignalSeverity,
        channel: PresenceChannel,
        reason: String,
    },
}

/// Result of a single [`PhiPolicyEnforcer::evaluate_tick`] pass.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TickEvaluation {
    pub directives: Vec<PolicyDirective>,
    pub effective_max_parallel_agents: usize,
    pub non_p0_spawns_frozen: bool,
    pub presence_channels: Vec<(String, PresenceChannel)>,
    pub immediate_interrupts: Vec<PhiInterruptTrigger>,
}

/// Stateful enforcer evaluating [`ProjectTracker`] state against [`PhiProjectPolicy`].
#[derive(Debug, Clone, Default)]
pub struct PhiPolicyEnforcer {
    pub policy: PhiProjectPolicy,
}

impl PhiPolicyEnforcer {
    pub fn new(policy: PhiProjectPolicy) -> Self {
        Self { policy }
    }

    /// Evaluate timebox checkpoints (`50%`/`80%`), caveats (`CompletedWithCaveat`),
    /// immediate operator interrupts (`Frost`/`Permission`), and `PhiPresence`-routed
    /// `P0Slip` signals across all active projects/milestones/tasks.
    pub fn evaluate_tick(
        &mut self,
        tracker: &mut ProjectTracker,
        presence: &mut PhiPresence,
        ctx: &TickContext,
    ) -> TickEvaluation {
        let mut directives = Vec::new();
        let mut presence_channels = Vec::new();
        let mut immediate_interrupts = Vec::new();

        // 1. Immediate operator-blocking events bypass `PhiPresence` deferral when enabled.
        if self
            .policy
            .interrupt_on
            .contains(&PhiInterruptTrigger::Frost)
        {
            for incident in &ctx.active_frost_incidents {
                immediate_interrupts.push(PhiInterruptTrigger::Frost);
                directives.push(PolicyDirective::ImmediateInterrupt {
                    trigger: PhiInterruptTrigger::Frost,
                    target_id: incident.clone(),
                    reason: format!(
                        "FROST crash incident '{incident}' requires immediate operator attention"
                    ),
                });
            }
        }
        if self
            .policy
            .interrupt_on
            .contains(&PhiInterruptTrigger::Permission)
        {
            for req_id in &ctx.pending_permissions {
                immediate_interrupts.push(PhiInterruptTrigger::Permission);
                directives.push(PolicyDirective::ImmediateInterrupt {
                    trigger: PhiInterruptTrigger::Permission,
                    target_id: req_id.clone(),
                    reason: format!(
                        "Pending directory/edit permission '{req_id}' awaits immediate approval"
                    ),
                });
            }
        }

        // 2. Process explicit recent `CompletedWithCaveat` run notices.
        let mut verifier_spawned_for: BTreeSet<String> = BTreeSet::new();
        for notice in &ctx.recent_caveated_runs {
            if let Some(task) = tracker.find_task_mut(&notice.task_id) {
                task.state = TaskProgressState::Caveated;
                task.caveat_reason = Some(notice.caveat.clone());
                task.updated_at = ctx.now_utc;
            }
            directives.push(PolicyDirective::RefuseVerifiedPromotion {
                task_id: notice.task_id.clone(),
                reason: format!("CompletedWithCaveat: {}", notice.caveat),
            });
            if self.policy.auto_verify_caveats
                && verifier_spawned_for.insert(notice.task_id.clone())
            {
                let tier = self.policy.verifier_tier_for_caveat();
                directives.push(PolicyDirective::SpawnVerifier {
                    task_id: notice.task_id.clone(),
                    parent_run_id: notice.run_id,
                    tier,
                    reason: format!("auto_verify_caveats=true for caveat '{}'", notice.caveat),
                });
            }
        }

        let [pct_50, pct_80] = self.policy.checkpoint_pcts;
        let fallback_tb_secs = Some(self.policy.default_task_timebox_mins.saturating_mul(60));
        let stall_threshold_secs = self.policy.stall_replan_mins.saturating_mul(60);

        for project in &mut tracker.projects {
            for milestone in &mut project.milestones {
                let milestone_id = milestone.id.clone();

                // Pass 1: Run linked-run caveat classification and DoD promotion/demotion
                // BEFORE snapshotting `milestone_verified_pct` so the 80% freeze gate never
                // sees an unverified or inflated percentage.
                for task in &mut milestone.tasks {
                    let has_caveated_run = task
                        .linked_runs
                        .iter()
                        .any(|r| r.status == Some(RunStatus::CompletedWithCaveat));
                    if has_caveated_run && task.state != TaskProgressState::Caveated {
                        task.state = TaskProgressState::Caveated;
                        if task.caveat_reason.is_none() {
                            task.caveat_reason = task
                                .linked_runs
                                .iter()
                                .rev()
                                .find_map(|r| r.caveat.clone())
                                .or_else(|| Some("linked run completed with caveat".to_string()));
                        }
                        directives.push(PolicyDirective::RefuseVerifiedPromotion {
                            task_id: task.id.clone(),
                            reason: task
                                .caveat_reason
                                .clone()
                                .unwrap_or_else(|| "CompletedWithCaveat".to_string()),
                        });
                        if self.policy.auto_verify_caveats
                            && verifier_spawned_for.insert(task.id.clone())
                        {
                            let parent_run_id =
                                task.linked_runs.iter().rev().find_map(|r| r.run_id);
                            let tier = self.policy.verifier_tier_for_caveat();
                            directives.push(PolicyDirective::SpawnVerifier {
                                task_id: task.id.clone(),
                                parent_run_id,
                                tier,
                                reason:
                                    "auto_verify_caveats=true on linked CompletedWithCaveat run"
                                        .to_string(),
                            });
                        }
                    } else if task.state == TaskProgressState::InFlight
                        && !has_caveated_run
                        && task
                            .linked_runs
                            .last()
                            .is_some_and(|r| r.status == Some(RunStatus::Completed))
                    {
                        match self
                            .policy
                            .check_dod_for_verified(&task.dod, ctx.session_taint_active)
                        {
                            Ok(()) => {
                                task.state = TaskProgressState::Verified;
                                task.caveat_reason = None;
                            }
                            Err(unmet) => {
                                task.state = TaskProgressState::Caveated;
                                task.caveat_reason = Some(unmet.join("; "));
                                directives.push(PolicyDirective::RefuseVerifiedPromotion {
                                    task_id: task.id.clone(),
                                    reason: format!("DoD check failed: {}", unmet.join("; ")),
                                });
                            }
                        }
                    } else if task.state == TaskProgressState::Verified {
                        if let Err(unmet) = self
                            .policy
                            .check_dod_for_verified(&task.dod, ctx.session_taint_active)
                        {
                            task.state = TaskProgressState::Caveated;
                            task.caveat_reason = Some(unmet.join("; "));
                            directives.push(PolicyDirective::RefuseVerifiedPromotion {
                                task_id: task.id.clone(),
                                reason: format!("DoD check failed: {}", unmet.join("; ")),
                            });
                        }
                    }
                }

                let milestone_bd = milestone.breakdown();
                let milestone_verified_pct = milestone_bd.verified_pct;
                let mut freeze_triggered_for_milestone = false;

                for task in &mut milestone.tasks {
                    if task.state != TaskProgressState::InFlight {
                        continue;
                    }

                    let tb_secs = task.time_ledger.timebox_secs.or(fallback_tb_secs);
                    let work_secs = task.time_ledger.compute_and_heal_secs();
                    if let Some(tb) = tb_secs {
                        if tb > 0 && work_secs > tb {
                            task.time_ledger.overrun = true;
                        }
                    }

                    let Some(pct) = task.time_ledger.timebox_pct(fallback_tb_secs) else {
                        continue;
                    };

                    // 50% Checkpoint: zero workspace edit/test delta -> Steer / NarrowScope.
                    if !task.time_ledger.checkpoint_50_evaluated && pct >= pct_50 as f64 {
                        task.time_ledger.checkpoint_50_evaluated = true;
                        if !task.has_workspace_progress() {
                            let reason = format!(
                                "Task '{}' reached {:.0}% of timebox with 0 workspace edit/test delta (F_LOOP_OSCILLATION_STALL risk)",
                                task.id, pct
                            );
                            directives.push(PolicyDirective::Steer {
                                task_id: task.id.clone(),
                                action: "NarrowScope".to_string(),
                                reason: reason.clone(),
                            });
                            let sig_id = format!("stall:{}", task.id);
                            let ch = presence.route(&sig_id, SignalSeverity::Medium, ctx.now_ms);
                            presence_channels.push((sig_id.clone(), ch));
                            directives.push(PolicyDirective::PresenceSignal {
                                signal_id: sig_id,
                                severity: SignalSeverity::Medium,
                                channel: ch,
                                reason,
                            });
                        }
                    } else if !task.has_workspace_progress()
                        && stall_threshold_secs > 0
                        && work_secs >= stall_threshold_secs
                    {
                        // Sustained stall tick signals into `PhiPresence` (Medium quota=3)
                        // so repeated zero-progress ticks earn attention organically.
                        let sig_id = format!("stall:{}", task.id);
                        let ch = presence.route(&sig_id, SignalSeverity::Medium, ctx.now_ms);
                        presence_channels.push((sig_id.clone(), ch));
                        directives.push(PolicyDirective::PresenceSignal {
                            signal_id: sig_id,
                            severity: SignalSeverity::Medium,
                            channel: ch,
                            reason: format!(
                                "Task '{}' stalled for {}s with zero edits/tests",
                                task.id, work_secs
                            ),
                        });
                    }

                    // 80% Checkpoint: < 50% milestone verified -> freeze non-P0 spawns,
                    // propose scope/tier change, and record P0Slip into PhiPresence.
                    if !task.time_ledger.checkpoint_80_evaluated && pct >= pct_80 as f64 {
                        task.time_ledger.checkpoint_80_evaluated = true;
                        if milestone_verified_pct < 50.0 {
                            freeze_triggered_for_milestone = true;
                            let suggested_tier = match self.policy.tier_for_priority(task.priority)
                            {
                                CascadeTier::Reflex => CascadeTier::Fast,
                                CascadeTier::Fast => CascadeTier::Deep,
                                CascadeTier::Deep => CascadeTier::Deep,
                            };
                            directives.push(PolicyDirective::ProposeScopeOrTierChange {
                                task_id: task.id.clone(),
                                milestone_id: milestone_id.clone(),
                                suggested_tier,
                                reason: format!(
                                    "Task '{}' hit {:.0}% timebox while milestone '{}' is {:.1}% verified (<50%); propose scope cut or tier switch to {}",
                                    task.id, pct, milestone_id, milestone_verified_pct, suggested_tier
                                ),
                            });
                        }
                    }

                    // Sustained P0 slip signal into `PhiPresence` (respecting High=2 quota)
                    // once 80% checkpoint triggered on `<50%` verified milestone.
                    if (freeze_triggered_for_milestone || tracker.non_p0_spawns_frozen)
                        && task.priority == TaskPriority::P0
                        && self
                            .policy
                            .interrupt_on
                            .contains(&PhiInterruptTrigger::P0Slip)
                        && pct >= pct_80 as f64
                    {
                        let sig_id = format!("p0_slip:{milestone_id}");
                        let ch = presence.route(&sig_id, SignalSeverity::High, ctx.now_ms);
                        presence_channels.push((sig_id.clone(), ch));
                        directives.push(PolicyDirective::PresenceSignal {
                            signal_id: sig_id,
                            severity: SignalSeverity::High,
                            channel: ch,
                            reason: format!(
                                "P0 task '{}' slipped past {}% timebox with milestone '{}' at {:.1}% verified",
                                task.id, pct_80, milestone_id, milestone_verified_pct
                            ),
                        });
                    }
                }

                if freeze_triggered_for_milestone {
                    tracker.non_p0_spawns_frozen = true;
                    directives.push(PolicyDirective::FreezeNonP0Spawns {
                        milestone_id: milestone_id.clone(),
                        verified_pct: milestone_verified_pct,
                        reason: format!(
                            "Milestone '{}' hit {}% timebox with only {:.1}% verified (<50%); non-P0 spawns frozen",
                            milestone_id, pct_80, milestone_verified_pct
                        ),
                    });
                }
            }
        }

        // Check milestone deadline proximity/overrun across all projects.
        for project in &tracker.projects {
            for milestone in &project.milestones {
                let effective_deadline = milestone
                    .deadline_utc
                    .or(self.policy.milestone_deadline_utc);
                if let Some(deadline) = effective_deadline {
                    if ctx.now_utc >= deadline {
                        let mb = milestone.breakdown();
                        if mb.verified_pct < 100.0
                            && self
                                .policy
                                .interrupt_on
                                .contains(&PhiInterruptTrigger::P0Slip)
                        {
                            let sig_id = format!("p0_slip:deadline:{}", milestone.id);
                            let ch = presence.route(&sig_id, SignalSeverity::High, ctx.now_ms);
                            presence_channels.push((sig_id.clone(), ch));
                            directives.push(PolicyDirective::PresenceSignal {
                                signal_id: sig_id,
                                severity: SignalSeverity::High,
                                channel: ch,
                                reason: format!(
                                    "Milestone '{}' passed deadline {} at {:.1}% verified",
                                    milestone.id,
                                    deadline.to_rfc3339(),
                                    mb.verified_pct
                                ),
                            });
                        }
                    }
                }
            }
        }

        TickEvaluation {
            directives,
            effective_max_parallel_agents: self
                .policy
                .effective_max_parallel_agents(ctx.on_battery),
            non_p0_spawns_frozen: tracker.non_p0_spawns_frozen,
            presence_channels,
            immediate_interrupts,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::phi::policy::PhiPolicy;
    use crate::phi::project_tracker::TrackedTask;

    fn make_presence() -> PhiPresence {
        let p = PhiPolicy {
            quiet_after_activity_ms: 1_000,
            glance_cooldown_ms: 5_000,
            ..PhiPolicy::default()
        };
        let mut presence = PhiPresence::new(&p);
        presence.set_busy(false);
        presence
    }

    #[test]
    fn priority_to_tier_routing_and_battery_cap() {
        let policy = PhiProjectPolicy::default();
        assert_eq!(
            policy.tier_for_priority(TaskPriority::P0),
            CascadeTier::Deep
        );
        assert_eq!(
            policy.tier_for_priority(TaskPriority::Normal),
            CascadeTier::Fast
        );
        assert_eq!(
            policy.tier_for_priority(TaskPriority::Triage),
            CascadeTier::Reflex
        );
        assert_eq!(policy.effective_max_parallel_agents(false), 4);
        assert_eq!(policy.effective_max_parallel_agents(true), 2);
    }

    #[test]
    fn checkpoint_50_emits_steer_narrow_scope_on_zero_progress() {
        let mut tracker = ProjectTracker::new();
        tracker.create_project("p1", "Core", None, None).unwrap();
        tracker.add_milestone("p1", "m1", "Alpha", None).unwrap();
        let t = TrackedTask::new("t1", "Stuck task", TaskPriority::Normal).with_timebox_secs(100);
        tracker.add_task("p1", "m1", t).unwrap();
        tracker.record_active_compute("t1", 55).unwrap(); // 55% > 50%, 0 edits/tests

        let mut enforcer = PhiPolicyEnforcer::new(PhiProjectPolicy::default());
        let mut presence = make_presence();
        let ctx = TickContext {
            now_ms: 10_000,
            ..Default::default()
        };

        let eval = enforcer.evaluate_tick(&mut tracker, &mut presence, &ctx);
        assert!(eval.directives.iter().any(|d| matches!(
            d,
            PolicyDirective::Steer { task_id, action, .. }
                if task_id == "t1" && action == "NarrowScope"
        )));
        assert!(
            tracker
                .find_task("t1")
                .unwrap()
                .time_ledger
                .checkpoint_50_evaluated
        );
    }

    #[test]
    fn checkpoint_80_with_low_verified_freezes_non_p0_and_respects_phi_presence_quota() {
        let mut tracker = ProjectTracker::new();
        tracker.create_project("p1", "Core", None, None).unwrap();
        tracker.add_milestone("p1", "m1", "Alpha", None).unwrap();

        let p0 = TrackedTask::new("t_p0", "Critical fix", TaskPriority::P0).with_timebox_secs(100);
        let t2 = TrackedTask::new("t2", "Secondary", TaskPriority::Normal).with_timebox_secs(100);
        let t3 = TrackedTask::new("t3", "Third", TaskPriority::Triage).with_timebox_secs(100);
        tracker.add_task("p1", "m1", p0).unwrap();
        tracker.add_task("p1", "m1", t2).unwrap();
        tracker.add_task("p1", "m1", t3).unwrap();
        tracker.record_workspace_progress("t_p0", 2, 0).unwrap();
        tracker.record_active_compute("t_p0", 85).unwrap(); // 85% > 80%, 0% milestone verified (<50%)

        let mut enforcer = PhiPolicyEnforcer::new(PhiProjectPolicy::default());
        let mut presence = make_presence();

        // Tick 1: High=2 quota means PhiPresence returns Ambient on first observation.
        let eval1 = enforcer.evaluate_tick(
            &mut tracker,
            &mut presence,
            &TickContext {
                now_ms: 10_000,
                ..Default::default()
            },
        );
        assert!(eval1.non_p0_spawns_frozen);
        assert!(tracker.non_p0_spawns_frozen);
        assert!(eval1
            .directives
            .iter()
            .any(|d| matches!(d, PolicyDirective::FreezeNonP0Spawns { .. })));
        assert!(eval1
            .directives
            .iter()
            .any(|d| matches!(d, PolicyDirective::ProposeScopeOrTierChange { .. })));
        assert_eq!(
            eval1.presence_channels,
            vec![("p0_slip:m1".to_string(), PresenceChannel::Ambient)]
        );

        // Tick 2 after glance_cooldown_ms (5000ms): High=2 evidence bar is now met -> Glance!
        let eval2 = enforcer.evaluate_tick(
            &mut tracker,
            &mut presence,
            &TickContext {
                now_ms: 16_000,
                ..Default::default()
            },
        );
        assert_eq!(
            eval2.presence_channels,
            vec![("p0_slip:m1".to_string(), PresenceChannel::Glance)]
        );
    }

    #[test]
    fn frost_and_permission_bypass_presence_quota_immediately() {
        let mut tracker = ProjectTracker::new();
        let mut enforcer = PhiPolicyEnforcer::new(PhiProjectPolicy::default());
        let mut presence = make_presence();
        presence.set_busy(true); // Even while busy, Frost & Permission interrupt immediately!

        let eval = enforcer.evaluate_tick(
            &mut tracker,
            &mut presence,
            &TickContext {
                now_ms: 1_000,
                active_frost_incidents: vec!["run-9".to_string()],
                pending_permissions: vec!["perm-42".to_string()],
                ..Default::default()
            },
        );
        assert_eq!(
            eval.immediate_interrupts,
            vec![PhiInterruptTrigger::Frost, PhiInterruptTrigger::Permission]
        );
    }

    #[test]
    fn completed_with_caveat_refuses_verified_and_spawns_verifier() {
        let mut tracker = ProjectTracker::new();
        tracker.create_project("p1", "Core", None, None).unwrap();
        tracker.add_milestone("p1", "m1", "Alpha", None).unwrap();
        let mut t1 = TrackedTask::new("t1", "Edit", TaskPriority::Normal);
        t1.dod.clean_success = true;
        t1.dod.test_pass = true;
        tracker.add_task("p1", "m1", t1).unwrap();

        let mut enforcer = PhiPolicyEnforcer::new(PhiProjectPolicy::default());
        let mut presence = make_presence();
        let eval = enforcer.evaluate_tick(
            &mut tracker,
            &mut presence,
            &TickContext {
                now_ms: 10_000,
                recent_caveated_runs: vec![CaveatRunNotice {
                    task_id: "t1".to_string(),
                    run_id: Some(RunId(12)),
                    role: Some("coder".to_string()),
                    caveat: "tests not run".to_string(),
                }],
                ..Default::default()
            },
        );

        assert_eq!(
            tracker.find_task("t1").unwrap().state,
            TaskProgressState::Caveated
        );
        assert!(eval
            .directives
            .iter()
            .any(|d| matches!(d, PolicyDirective::RefuseVerifiedPromotion { task_id, .. } if task_id == "t1")));
        assert!(eval.directives.iter().any(|d| matches!(
            d,
            PolicyDirective::SpawnVerifier { task_id, tier: CascadeTier::Fast, .. } if task_id == "t1"
        )));
    }

    #[test]
    fn link_run_with_unmetered_tokens_taint_or_obligations_never_inflates_verified_pct_or_bypasses_freeze_gate(
    ) {
        use crate::phi::project_tracker::LinkedRun;

        let mut tracker = ProjectTracker::new();
        tracker.create_project("p1", "Core", None, None).unwrap();
        tracker.add_milestone("p1", "m1", "Alpha", None).unwrap();

        // 4 tasks in milestone:
        // - t_unmetered: Completed run, clean_success & test_pass, but unmetered_tokens=true
        // - t_oblig: Completed run, clean_success & test_pass, but unresolved_ledger_obligations=1
        // - t_taint: Completed run, clean_success & test_pass, but unverified_taint_blockers=1
        // - t_p0: InFlight P0 task at 85% timebox
        // If `link_run` promoted any of the 3 completed tasks to Verified (or if `evaluate_tick`
        // snapshotted `verified_pct` before DoD demotion), `verified_pct` would be 75% (>=50%)
        // and the 80% freeze gate would NOT fire!
        let mut t_unmetered = TrackedTask::new("t_unmetered", "Unmetered", TaskPriority::Normal)
            .with_timebox_secs(100);
        t_unmetered.dod = TaskDodState {
            clean_success: true,
            test_pass: true,
            unresolved_ledger_obligations: 0,
            unverified_taint_blockers: 0,
            unmetered_tokens: true,
        };
        let mut t_oblig = TrackedTask::new("t_oblig", "Open obligations", TaskPriority::Normal)
            .with_timebox_secs(100);
        t_oblig.dod = TaskDodState {
            clean_success: true,
            test_pass: true,
            unresolved_ledger_obligations: 1,
            unverified_taint_blockers: 0,
            unmetered_tokens: false,
        };
        let mut t_taint =
            TrackedTask::new("t_taint", "Tainted", TaskPriority::Normal).with_timebox_secs(100);
        t_taint.dod = TaskDodState {
            clean_success: true,
            test_pass: true,
            unresolved_ledger_obligations: 0,
            unverified_taint_blockers: 1,
            unmetered_tokens: false,
        };
        let t_p0 = TrackedTask::new("t_p0", "Active P0", TaskPriority::P0).with_timebox_secs(100);

        tracker.add_task("p1", "m1", t_unmetered).unwrap();
        tracker.add_task("p1", "m1", t_oblig).unwrap();
        tracker.add_task("p1", "m1", t_taint).unwrap();
        tracker.add_task("p1", "m1", t_p0).unwrap();

        for (id, rid) in [("t_unmetered", 1), ("t_oblig", 2), ("t_taint", 3)] {
            let mut run = LinkedRun::from_run(RunId(rid));
            run.status = Some(RunStatus::Completed);
            tracker.link_run(id, run).unwrap();
        }
        tracker.record_workspace_progress("t_p0", 1, 0).unwrap();
        tracker.record_active_compute("t_p0", 85).unwrap();

        // Immediately after `link_run` (before `evaluate_tick`), verified_pct MUST be 0.0%.
        assert_eq!(tracker.overall_breakdown().verified_count, 0);
        assert_eq!(tracker.overall_breakdown().verified_pct, 0.0);

        // Even if a task was somehow persisted as `Verified` on disk despite open obligations,
        // `evaluate_tick` demotes it BEFORE snapshotting `milestone_verified_pct`.
        tracker.find_task_mut("t_oblig").unwrap().state = TaskProgressState::Verified;

        let mut enforcer = PhiPolicyEnforcer::new(PhiProjectPolicy::default());
        let mut presence = make_presence();
        let eval = enforcer.evaluate_tick(
            &mut tracker,
            &mut presence,
            &TickContext {
                now_ms: 10_000,
                ..Default::default()
            },
        );

        assert_eq!(
            tracker.find_task("t_unmetered").unwrap().state,
            TaskProgressState::Caveated
        );
        assert_eq!(
            tracker.find_task("t_oblig").unwrap().state,
            TaskProgressState::Caveated
        );
        assert_eq!(
            tracker.find_task("t_taint").unwrap().state,
            TaskProgressState::Caveated
        );
        assert_eq!(tracker.overall_breakdown().verified_count, 0);
        assert_eq!(tracker.overall_breakdown().verified_pct, 0.0);
        assert!(
            eval.non_p0_spawns_frozen && tracker.non_p0_spawns_frozen,
            "80% freeze gate must trigger because post-DoD verified_pct is 0% (<50%): {eval:?}"
        );
        assert!(eval.directives.iter().any(|d| matches!(
            d,
            PolicyDirective::FreezeNonP0Spawns { verified_pct, .. } if *verified_pct == 0.0
        )));
    }
}
