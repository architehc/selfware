//! Typed Device/Build Failure Taxonomy, 3-Stage Cascade (`Router -> Builder -> Verifier`),
//! Budgeted Repair Loop (`BudgetSemanticsBounds`), and Snapshot/Rollback on Regression.
//!
//! Integrates:
//! - M2: [`VisualObservation`], [`CalibratedVisualJudge`], [`CalibratedVisualVerdict`],
//!   [`JudgeStatus`], [`LayoutDefectKind`].
//! - M3: [`DeviceToolReceipt`], [`evaluate_receipt_and_observation`], [`build_compact_repo_slice`],
//!   [`build_functiongemma_coding_tool_catalog`], [`validate_functiongemma_coding_device_tool_call`],
//!   [`MeshSynthesisRouter`], [`offload_heavy_synthesis_if_needed`].
//! - Orchestration budgets: [`WorkflowContext::try_reserve_tool_call`],
//!   [`WorkflowContext::budget_exceeded_before_tool_step`], [`WorkflowBudget`].

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fmt;
use std::path::{Path, PathBuf};

use crate::agent::failure_mode::FailureKind;
use crate::evolve::server::device_mesh::{
    offload_heavy_synthesis_if_needed, DeviceMeshHub, MeshOffloadBlocked,
    MeshSynthesisOffloadResult, MeshSynthesisRequest, MeshSynthesisRouter,
};
use crate::orchestration::workflows::{WorkflowBudget, WorkflowContext, WorkflowStopReason};
use crate::safety::functiongemma_guardrail::{
    build_functiongemma_coding_tool_catalog, validate_functiongemma_coding_device_tool_call,
    GuardrailVerdict, FUNCTIONGEMMA_TOOL_CATALOG_MAX_TOKENS,
};
use crate::testing::visual_observation::{LayoutDefectKind, VisualObservation};
use crate::testing::visual_verification::{
    CalibratedVisualJudge, CalibratedVisualVerdict, JudgeStatus,
};
use crate::tools::codemap::{
    build_compact_repo_slice, CompactRepoSlice, FUNCTIONGEMMA_COMPACT_SLICE_MAX_TOKENS,
};
use crate::tools::device_loop::{
    evaluate_receipt_and_observation, DeviceToolReceipt, ReceiptGroundedVerdict,
};

/// Default repair attempt ceiling for [`DeviceRepairLoop`], bounded further by remaining budget.
pub const DEFAULT_MAX_REPAIR_ATTEMPTS: usize = 3;

/// Default per-stage call cap when not customized.
pub const DEFAULT_STAGE_MAX_CALLS: u64 = 4;

// ============================================================================
// 1. Typed Failure Taxonomy & Targeted Repair Strategy
// ============================================================================

/// Typed device and build failure classes (`SPEC.md` §3.3.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeviceBuildFailureKind {
    CompileError,
    RuntimeCrash,
    DomMismatch,
    VisualDrift,
    Timeout,
}

impl DeviceBuildFailureKind {
    /// Canonical `snake_case` wire tag.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::CompileError => "compile_error",
            Self::RuntimeCrash => "runtime_crash",
            Self::DomMismatch => "dom_mismatch",
            Self::VisualDrift => "visual_drift",
            Self::Timeout => "timeout",
        }
    }

    /// Severity rank for regression comparison (higher is worse).
    pub const fn severity_rank(self) -> u8 {
        match self {
            Self::VisualDrift => 1,
            Self::DomMismatch => 2,
            Self::Timeout => 3,
            Self::RuntimeCrash => 4,
            Self::CompileError => 5,
        }
    }
}

impl fmt::Display for DeviceBuildFailureKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Three-stage coding/device cascade (`SPEC.md` §3.3.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CascadeStage {
    /// FunctionGemma 270M: compact 4k retrieval + guardrail-checked tool routing.
    Router,
    /// Surgical patch (`patch_apply`/`file_edit`) or sovereign `MeshSynthesisRouter` offload.
    Builder,
    /// Compile/test readback + `browserstack_run`/`device_*` + `CalibratedVisualJudge`.
    Verifier,
}

impl CascadeStage {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Router => "router",
            Self::Builder => "builder",
            Self::Verifier => "verifier",
        }
    }
}

/// Inputs inspected by [`classify_device_or_build_failure`].
#[derive(Debug, Clone, Default)]
pub struct FailureClassificationInput<'a> {
    pub output: &'a str,
    pub exit_code: Option<i64>,
    pub timed_out: bool,
    pub receipt: Option<&'a DeviceToolReceipt>,
    pub observation: Option<&'a VisualObservation>,
    pub verdict: Option<&'a CalibratedVisualVerdict>,
    pub agent_failure_kind: Option<&'a FailureKind>,
}

/// Targeted repair strategy produced by [`classify_device_or_build_failure`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RepairStrategy {
    pub failure_kind: DeviceBuildFailureKind,
    pub target_stage: CascadeStage,
    pub allowed_tools: Vec<String>,
    pub diagnostic_context: String,
    pub escalate_to_builder_mesh: bool,
    pub failure_score: f64,
}

fn contains_any_ci(haystack_lower: &str, needles: &[&str]) -> bool {
    needles.iter().any(|n| haystack_lower.contains(n))
}

/// Compute a monotonic numeric failure severity score (higher = worse) for regression checks.
pub fn compute_failure_score(
    kind: Option<DeviceBuildFailureKind>,
    observation: Option<&VisualObservation>,
) -> f64 {
    let base = match kind {
        None => 0.0,
        Some(DeviceBuildFailureKind::VisualDrift) => 10.0,
        Some(DeviceBuildFailureKind::DomMismatch) => 25.0,
        Some(DeviceBuildFailureKind::Timeout) => 40.0,
        Some(DeviceBuildFailureKind::RuntimeCrash) => 75.0,
        Some(DeviceBuildFailureKind::CompileError) => 100.0,
    };
    let defect_penalty = observation
        .map(|o| (o.layout_defects.len() as f64) * 2.0 + if o.dom_passed { 0.0 } else { 5.0 })
        .unwrap_or(0.0);
    let pixel_penalty = observation
        .and_then(|o| o.pixel_diff.as_ref())
        .map(|pd| (100.0 - pd.unmasked_similarity_pct).clamp(0.0, 100.0) * 0.1)
        .unwrap_or(0.0);
    base + defect_penalty + pixel_penalty
}

/// Deterministically classify device/build/visual outputs into [`DeviceBuildFailureKind`]
/// and return a targeted [`RepairStrategy`], or `None` when no failure is present.
pub fn classify_device_or_build_failure(
    input: &FailureClassificationInput<'_>,
) -> Option<RepairStrategy> {
    let out_lower = input.output.to_ascii_lowercase();
    let violations_joined = input
        .receipt
        .map(|r| r.violations.join(" | ").to_ascii_lowercase())
        .unwrap_or_default();
    let log_sigs_joined = input
        .observation
        .map(|o| o.log_signatures.join(" | ").to_ascii_lowercase())
        .unwrap_or_default();
    let verdict_reasons_joined = input
        .verdict
        .map(|v| v.reasons.join(" | ").to_ascii_lowercase())
        .unwrap_or_default();

    let combined =
        format!("{out_lower}\n{violations_joined}\n{log_sigs_joined}\n{verdict_reasons_joined}");

    // 1. Timeout
    let is_timeout = input.timed_out
        || matches!(
            input.agent_failure_kind,
            Some(FailureKind::Timeout | FailureKind::CallTimeCap)
        )
        || contains_any_ci(
            &combined,
            &[
                "timed out",
                "timedout",
                "timeout",
                "elapsed >",
                "deadline exceeded",
                "queue_timeout",
            ],
        );
    if is_timeout {
        return Some(RepairStrategy {
            failure_kind: DeviceBuildFailureKind::Timeout,
            target_stage: CascadeStage::Verifier,
            allowed_tools: vec![
                "device_logs".to_string(),
                "browserstack_run".to_string(),
                "cargo_test".to_string(),
            ],
            diagnostic_context: format!(
                "Timeout detected (exit={:?}, timed_out={}): inspect device/runner logs before retrying.",
                input.exit_code, input.timed_out
            ),
            escalate_to_builder_mesh: false,
            failure_score: compute_failure_score(
                Some(DeviceBuildFailureKind::Timeout),
                input.observation,
            ),
        });
    }

    // 2. CompileError
    let is_compile = contains_any_ci(
        &combined,
        &[
            "error[e",
            "could not compile",
            "rustc",
            "ld:",
            "undefined reference",
            "compiledebugkotlin",
            "xcodebuild",
            "syntaxerror",
            "compilation failed",
            "compile_error",
            "error ts",
            "cannot find symbol",
        ],
    );
    if is_compile {
        return Some(RepairStrategy {
            failure_kind: DeviceBuildFailureKind::CompileError,
            target_stage: CascadeStage::Router,
            allowed_tools: vec![
                "code_map".to_string(),
                "file_read".to_string(),
                "file_edit".to_string(),
                "patch_apply".to_string(),
                "cargo_check".to_string(),
                "cargo_clippy".to_string(),
            ],
            diagnostic_context: format!(
                "Compile/build error detected (exit={:?}): read compiler diagnostics and repair source.",
                input.exit_code
            ),
            escalate_to_builder_mesh: true,
            failure_score: compute_failure_score(
                Some(DeviceBuildFailureKind::CompileError),
                input.observation,
            ),
        });
    }

    // 3. RuntimeCrash
    let blank_screen = input.observation.is_some_and(|o| {
        o.layout_defects
            .iter()
            .any(|d| d.kind == LayoutDefectKind::BlankOrDeadScreen)
    });
    let is_crash = blank_screen
        || contains_any_ci(
            &combined,
            &[
                "panicked at",
                "fatal exception",
                "sigsegv",
                "sigabrt",
                "exc_bad_access",
                "segmentation fault",
                "runtime_crash",
                "crash_detected",
                "application not responding",
                "anr ",
            ],
        );
    if is_crash {
        return Some(RepairStrategy {
            failure_kind: DeviceBuildFailureKind::RuntimeCrash,
            target_stage: CascadeStage::Builder,
            allowed_tools: vec![
                "device_logs".to_string(),
                "file_read".to_string(),
                "patch_apply".to_string(),
                "file_edit".to_string(),
                "cargo_test".to_string(),
                "device_screen_capture".to_string(),
            ],
            diagnostic_context: format!(
                "Runtime crash / blank screen detected (blank_screen={blank_screen}): inspect logs & stack trace and patch crash site."
            ),
            escalate_to_builder_mesh: true,
            failure_score: compute_failure_score(
                Some(DeviceBuildFailureKind::RuntimeCrash),
                input.observation,
            ),
        });
    }

    // 4. DomMismatch
    let dom_failed = input.observation.is_some_and(|o| !o.dom_passed)
        || input.verdict.is_some_and(|v| !v.dom_passed)
        || input.observation.is_some_and(|o| {
            o.layout_defects
                .iter()
                .any(|d| d.kind == LayoutDefectKind::HorizontalOverflow)
        })
        || contains_any_ci(
            &combined,
            &[
                "dom_mismatch",
                "dom_checks_failed",
                "missing selector",
                "missing_a11y_node",
                "horizontal_overflow",
                "scrollwidth",
                "phi_overlap_px",
            ],
        );
    if dom_failed {
        return Some(RepairStrategy {
            failure_kind: DeviceBuildFailureKind::DomMismatch,
            target_stage: CascadeStage::Builder,
            allowed_tools: vec![
                "device_dom_inspect".to_string(),
                "file_read".to_string(),
                "file_edit".to_string(),
                "patch_apply".to_string(),
                "browserstack_run".to_string(),
            ],
            diagnostic_context:
                "DOM / accessibility / overflow mismatch detected: inspect DOM tree and update layout/selectors."
                    .to_string(),
            escalate_to_builder_mesh: false,
            failure_score: compute_failure_score(
                Some(DeviceBuildFailureKind::DomMismatch),
                input.observation,
            ),
        });
    }

    // 5. VisualDrift
    let has_layout_defects = input
        .observation
        .is_some_and(|o| !o.layout_defects.is_empty());
    let pixel_failed = input
        .observation
        .and_then(|o| o.pixel_diff.as_ref())
        .is_some_and(|pd| !pd.passed);
    let verdict_not_pass = input.verdict.is_some_and(|v| {
        !v.visual_passed || matches!(v.status, JudgeStatus::Failed | JudgeStatus::Unverified)
    });
    let visual_msg = contains_any_ci(
        &combined,
        &[
            "visual_drift",
            "pixel_diff_failed",
            "layout_defect",
            "low_contrast",
            "overlap",
            "touch_target",
            "clipped_edge",
        ],
    );
    if has_layout_defects || pixel_failed || verdict_not_pass || visual_msg {
        return Some(RepairStrategy {
            failure_kind: DeviceBuildFailureKind::VisualDrift,
            target_stage: CascadeStage::Builder,
            allowed_tools: vec![
                "device_visual_diff".to_string(),
                "device_screen_capture".to_string(),
                "file_read".to_string(),
                "file_edit".to_string(),
                "patch_apply".to_string(),
                "browserstack_run".to_string(),
            ],
            diagnostic_context:
                "Visual drift / layout defect detected: inspect pixel diff & Mirage defects and adjust UI styling."
                    .to_string(),
            escalate_to_builder_mesh: false,
            failure_score: compute_failure_score(
                Some(DeviceBuildFailureKind::VisualDrift),
                input.observation,
            ),
        });
    }

    // Generic non-zero build/verification failure fallback
    let receipt_failed = input.receipt.is_some_and(|r| !r.passed);
    if input.exit_code.is_some_and(|c| c != 0)
        || receipt_failed
        || matches!(
            input.agent_failure_kind,
            Some(FailureKind::VerificationFailed)
        )
    {
        return Some(RepairStrategy {
            failure_kind: DeviceBuildFailureKind::RuntimeCrash,
            target_stage: CascadeStage::Builder,
            allowed_tools: vec![
                "device_logs".to_string(),
                "file_read".to_string(),
                "file_edit".to_string(),
                "cargo_test".to_string(),
            ],
            diagnostic_context: format!(
                "Verification failure detected (exit={:?}, receipt_passed={:?}).",
                input.exit_code,
                input.receipt.map(|r| r.passed)
            ),
            escalate_to_builder_mesh: true,
            failure_score: compute_failure_score(
                Some(DeviceBuildFailureKind::RuntimeCrash),
                input.observation,
            ),
        });
    }

    None
}

// ============================================================================
// 2. Per-Stage Budget & Tracked Dispatch (`BudgetSemanticsBounds`)
// ============================================================================

/// Per-stage budget configuration for the `Router -> Builder -> Verifier` cascade.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StageBudget {
    pub router_max_calls: u64,
    pub builder_max_calls: u64,
    pub verifier_max_calls: u64,
    pub retrieval_max_tokens: usize,
}

impl Default for StageBudget {
    fn default() -> Self {
        Self {
            router_max_calls: DEFAULT_STAGE_MAX_CALLS,
            builder_max_calls: DEFAULT_STAGE_MAX_CALLS,
            verifier_max_calls: DEFAULT_STAGE_MAX_CALLS,
            retrieval_max_tokens: FUNCTIONGEMMA_COMPACT_SLICE_MAX_TOKENS,
        }
    }
}

impl StageBudget {
    /// Validate that all stage caps and retrieval budgets are strictly `> 0`
    /// (`BudgetSemanticsBounds` `B1`: rejects `0` fail-closed) and clamp
    /// `retrieval_max_tokens <= 2048` inside FunctionGemma's 4096-token window.
    pub fn validated(mut self) -> Result<Self, RepairBudgetError> {
        if self.router_max_calls == 0 {
            return Err(RepairBudgetError::ZeroCap {
                field: "router_max_calls",
            });
        }
        if self.builder_max_calls == 0 {
            return Err(RepairBudgetError::ZeroCap {
                field: "builder_max_calls",
            });
        }
        if self.verifier_max_calls == 0 {
            return Err(RepairBudgetError::ZeroCap {
                field: "verifier_max_calls",
            });
        }
        if self.retrieval_max_tokens == 0 {
            return Err(RepairBudgetError::ZeroCap {
                field: "retrieval_max_tokens",
            });
        }
        self.retrieval_max_tokens = self
            .retrieval_max_tokens
            .min(FUNCTIONGEMMA_COMPACT_SLICE_MAX_TOKENS);
        Ok(self)
    }

    pub fn cap_for(&self, stage: CascadeStage) -> u64 {
        match stage {
            CascadeStage::Router => self.router_max_calls,
            CascadeStage::Builder => self.builder_max_calls,
            CascadeStage::Verifier => self.verifier_max_calls,
        }
    }
}

/// Fail-closed budget error enforcing `BudgetSemanticsBounds` (`B1`, `B3`) and stage caps.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum RepairBudgetError {
    #[error("zero budget cap rejected fail-closed for `{field}` (must be >= 1)")]
    ZeroCap { field: &'static str },
    #[error("stage `{}` budget exhausted: {used}/{cap} calls used", stage.as_str())]
    StageCapExceeded {
        stage: CascadeStage,
        used: u64,
        cap: u64,
    },
    #[error("global workflow budget stopped dispatch: {0}")]
    GlobalBudgetExceeded(#[from] WorkflowStopReason),
    #[error("max repair attempts exhausted ({attempt} > {max_attempts})")]
    MaxAttemptsExceeded { attempt: usize, max_attempts: usize },
    #[error("router guardrail rejected tool `{tool}`: {reason}")]
    GuardrailRejected { tool: String, reason: String },
    #[error("builder mesh offload blocked: {0}")]
    MeshBlocked(String),
}

/// Tracked budget state backed by [`WorkflowContext`] (`try_reserve_tool_call` /
/// `budget_exceeded_before_tool_step`) and per-stage caps (`B1` & `B3`).
#[derive(Debug, Clone)]
pub struct RepairBudgetTracker {
    workflow_ctx: WorkflowContext,
    stage_budget: StageBudget,
    router_used: u64,
    builder_used: u64,
    verifier_used: u64,
}

impl RepairBudgetTracker {
    /// Construct a new tracker, rejecting `0` caps fail-closed (`BudgetSemanticsBounds` `B1`).
    pub fn try_new(
        working_dir: impl Into<PathBuf>,
        max_tool_calls: Option<u64>,
        stage_budget: StageBudget,
    ) -> Result<Self, RepairBudgetError> {
        if max_tool_calls == Some(0) {
            return Err(RepairBudgetError::ZeroCap {
                field: "max_tool_calls",
            });
        }
        let validated_stage = stage_budget.validated()?;
        let budget = WorkflowBudget {
            max_wall_secs: None,
            max_tokens: None,
            max_tool_calls,
        };
        if let Err(err) = budget.validate() {
            return Err(RepairBudgetError::ZeroCap {
                field: if err.field.contains("max_tool_calls") {
                    "max_tool_calls"
                } else {
                    "budget"
                },
            });
        }
        let mut workflow_ctx = WorkflowContext::new(working_dir);
        workflow_ctx.budget = budget;
        Ok(Self {
            workflow_ctx,
            stage_budget: validated_stage,
            router_used: 0,
            builder_used: 0,
            verifier_used: 0,
        })
    }

    pub fn stage_budget(&self) -> &StageBudget {
        &self.stage_budget
    }

    pub fn stage_used(&self, stage: CascadeStage) -> u64 {
        match stage {
            CascadeStage::Router => self.router_used,
            CascadeStage::Builder => self.builder_used,
            CascadeStage::Verifier => self.verifier_used,
        }
    }

    pub fn total_used(&self) -> u64 {
        u64::try_from(self.workflow_ctx.cumulative_tool_calls()).unwrap_or(u64::MAX)
    }

    pub fn max_tool_calls(&self) -> Option<u64> {
        self.workflow_ctx.budget.max_tool_calls
    }

    /// Atomically reserve one tool-call slot for `stage`, enforcing BOTH per-stage caps
    /// and global [`WorkflowContext::try_reserve_tool_call`] (`B3` `run_tracked_le`).
    pub fn try_reserve_stage_call(
        &mut self,
        stage: CascadeStage,
    ) -> Result<u64, RepairBudgetError> {
        if let Some(stop) = self.workflow_ctx.budget_exceeded_before_tool_step(true) {
            return Err(RepairBudgetError::GlobalBudgetExceeded(stop));
        }
        let used = self.stage_used(stage);
        let cap = self.stage_budget.cap_for(stage);
        if used >= cap {
            return Err(RepairBudgetError::StageCapExceeded { stage, used, cap });
        }
        let total = self.workflow_ctx.try_reserve_tool_call()?;
        match stage {
            CascadeStage::Router => self.router_used += 1,
            CascadeStage::Builder => self.builder_used += 1,
            CascadeStage::Verifier => self.verifier_used += 1,
        }
        Ok(total)
    }

    /// Remaining global call allowance, if `max_tool_calls` is bounded.
    pub fn remaining_global_calls(&self) -> Option<u64> {
        self.workflow_ctx
            .budget
            .max_tool_calls
            .map(|cap| cap.saturating_sub(self.total_used()))
    }
}

// ============================================================================
// 3. Snapshot, Regression Detection & Rollback
// ============================================================================

/// Pre-patch baseline snapshot enabling clean rollback on regression.
#[derive(Debug, Clone, PartialEq)]
pub struct RepairBaselineSnapshot {
    pub baseline_mutation_seq: usize,
    pub baseline_failure_score: f64,
    pub baseline_failure_kind: Option<DeviceBuildFailureKind>,
    pub baseline_similarity_pct: Option<f64>,
    pub baseline_defect_count: usize,
    pub files: BTreeMap<PathBuf, Option<Vec<u8>>>,
}

impl RepairBaselineSnapshot {
    /// Capture file bytes (or absence) and baseline failure metrics before applying a repair patch.
    pub fn capture(
        root: &Path,
        target_paths: &[PathBuf],
        baseline_mutation_seq: usize,
        baseline_failure_kind: Option<DeviceBuildFailureKind>,
        baseline_obs: Option<&VisualObservation>,
    ) -> Result<Self> {
        let mut files = BTreeMap::new();
        for rel in target_paths {
            let full = if rel.is_absolute() {
                rel.clone()
            } else {
                root.join(rel)
            };
            let bytes = match std::fs::symlink_metadata(&full) {
                Ok(meta) if meta.file_type().is_file() => Some(
                    std::fs::read(&full)
                        .with_context(|| format!("Failed to snapshot `{}`", full.display()))?,
                ),
                Ok(_) => None,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
                Err(e) => return Err(e.into()),
            };
            files.insert(full, bytes);
        }
        Ok(Self {
            baseline_mutation_seq,
            baseline_failure_score: compute_failure_score(baseline_failure_kind, baseline_obs),
            baseline_failure_kind,
            baseline_similarity_pct: baseline_obs
                .and_then(|o| o.pixel_diff.as_ref())
                .map(|pd| pd.unmasked_similarity_pct),
            baseline_defect_count: baseline_obs.map(|o| o.layout_defects.len()).unwrap_or(0),
            files,
        })
    }

    /// Restore all snapshotted files to their pre-patch state (deleting newly created files).
    pub fn rollback(&self) -> Result<usize> {
        let mut restored = 0usize;
        for (path, maybe_bytes) in &self.files {
            match maybe_bytes {
                Some(bytes) => {
                    if let Some(parent) = path.parent() {
                        std::fs::create_dir_all(parent)?;
                    }
                    std::fs::write(path, bytes).with_context(|| {
                        format!("Failed to restore snapshot for `{}`", path.display())
                    })?;
                    restored += 1;
                }
                None => {
                    if path.exists() {
                        std::fs::remove_file(path).with_context(|| {
                            format!("Failed to remove post-patch file `{}`", path.display())
                        })?;
                        restored += 1;
                    }
                }
            }
        }
        Ok(restored)
    }
}

/// Detect whether a candidate post-patch verification regressed relative to baseline.
pub fn detect_repair_regression(
    baseline: &RepairBaselineSnapshot,
    candidate_kind: Option<DeviceBuildFailureKind>,
    candidate_obs: Option<&VisualObservation>,
) -> Option<String> {
    if let Some(kind) = candidate_kind {
        let introduced_compile_or_crash = matches!(
            kind,
            DeviceBuildFailureKind::CompileError | DeviceBuildFailureKind::RuntimeCrash
        ) && !matches!(
            baseline.baseline_failure_kind,
            Some(DeviceBuildFailureKind::CompileError | DeviceBuildFailureKind::RuntimeCrash)
        );
        if introduced_compile_or_crash {
            return Some(format!(
                "regression_introduced_{kind} (baseline was {:?})",
                baseline.baseline_failure_kind
            ));
        }
        if kind == DeviceBuildFailureKind::CompileError
            && baseline.baseline_failure_kind == Some(DeviceBuildFailureKind::RuntimeCrash)
        {
            return Some("regression_runtime_crash_worsened_to_compile_error".to_string());
        }
    }

    if let Some(obs) = candidate_obs {
        if obs.layout_defects.len() > baseline.baseline_defect_count {
            return Some(format!(
                "regression_layout_defects_increased ({} -> {})",
                baseline.baseline_defect_count,
                obs.layout_defects.len()
            ));
        }
        if let (Some(base_sim), Some(cand_pd)) =
            (baseline.baseline_similarity_pct, obs.pixel_diff.as_ref())
        {
            if cand_pd.unmasked_similarity_pct + 0.01 < base_sim {
                return Some(format!(
                    "regression_pixel_similarity_worsened ({:.2}% -> {:.2}%)",
                    base_sim, cand_pd.unmasked_similarity_pct
                ));
            }
        }
    }

    let candidate_score = compute_failure_score(candidate_kind, candidate_obs);
    if candidate_kind.is_some() && candidate_score > baseline.baseline_failure_score + 0.5 {
        return Some(format!(
            "regression_failure_score_worsened ({:.2} -> {:.2})",
            baseline.baseline_failure_score, candidate_score
        ));
    }

    None
}

// ============================================================================
// 4. Router -> Builder -> Verifier Cascade Orchestrator
// ============================================================================

/// Output of the `Router` stage (compact 4k repo slice + tool catalog + guardrail check).
#[derive(Debug, Clone)]
pub struct RouterStepOutput {
    pub repo_slice: CompactRepoSlice,
    pub tool_catalog: String,
    pub guardrail_verdict: GuardrailVerdict,
    pub calls_used: u64,
}

/// Output of the `Builder` stage (local patch or sovereign mesh synthesis offload).
#[derive(Debug, Clone)]
pub struct BuilderStepOutput {
    pub offload_result: Option<MeshSynthesisOffloadResult>,
    pub patch_applied: bool,
    pub calls_used: u64,
}

/// Output of the `Verifier` stage (receipt/observation evaluation + failure classification).
#[derive(Debug, Clone)]
pub struct VerifierStepOutput {
    pub grounded_verdict: Option<ReceiptGroundedVerdict>,
    pub visual_verdict: Option<CalibratedVisualVerdict>,
    pub failure_strategy: Option<RepairStrategy>,
    pub calls_used: u64,
}

/// Outcome of a single repair attempt or bounded repair loop execution.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum RepairAttemptOutcome {
    VerifiedFixed {
        attempt: usize,
        verdict: Option<Box<CalibratedVisualVerdict>>,
        receipt: Option<Box<DeviceToolReceipt>>,
        calls_used: u64,
    },
    RolledBackOnRegression {
        attempt: usize,
        reason: String,
        restored_files: usize,
        calls_used: u64,
    },
    StillFailing {
        attempt: usize,
        strategy: RepairStrategy,
        calls_used: u64,
    },
    BudgetExhausted {
        attempt: usize,
        reason: String,
        calls_used: u64,
    },
    Escalated {
        attempt: usize,
        reason: String,
        calls_used: u64,
    },
}

/// Orchestrator driving the budgeted 3-stage `Router -> Builder -> Verifier` repair cascade.
pub struct CascadeOrchestrator {
    pub budget: RepairBudgetTracker,
    pub max_repair_attempts: usize,
    pub attempt_history: Vec<RepairAttemptOutcome>,
}

/// Alias highlighting repair-loop usage (`SPEC.md` §3.3.2).
pub type DeviceRepairLoop = CascadeOrchestrator;

impl CascadeOrchestrator {
    /// Construct a cascade orchestrator with fail-closed budget validation.
    pub fn try_new(
        working_dir: impl Into<PathBuf>,
        max_tool_calls: Option<u64>,
        stage_budget: StageBudget,
        max_repair_attempts: usize,
    ) -> Result<Self, RepairBudgetError> {
        if max_repair_attempts == 0 {
            return Err(RepairBudgetError::ZeroCap {
                field: "max_repair_attempts",
            });
        }
        let budget = RepairBudgetTracker::try_new(working_dir, max_tool_calls, stage_budget)?;
        Ok(Self {
            budget,
            max_repair_attempts,
            attempt_history: Vec::new(),
        })
    }

    fn ensure_attempt_slot_available(&self, attempt: usize) -> Result<(), RepairBudgetError> {
        let cap = self.max_repair_attempts;
        if attempt == 0 || attempt > cap || self.attempt_history.len() >= cap {
            return Err(RepairBudgetError::MaxAttemptsExceeded {
                attempt,
                max_attempts: cap,
            });
        }
        Ok(())
    }

    /// Execute the `Router` stage: reserve 1 `Router` call, retrieve bounded `compact_4k`
    /// repo slice (`<= 2048` tokens), emit compact tool catalog (`<= 1024` tokens), and
    /// validate the proposed tool call via [`validate_functiongemma_coding_device_tool_call`].
    pub fn execute_router_step(
        &mut self,
        root: &Path,
        query: &str,
        proposed_tool: &str,
        proposed_args_json: &str,
    ) -> Result<RouterStepOutput, RepairBudgetError> {
        self.ensure_attempt_slot_available(self.attempt_history.len() + 1)?;
        let calls_used = self.budget.try_reserve_stage_call(CascadeStage::Router)?;
        let repo_slice =
            build_compact_repo_slice(root, query, self.budget.stage_budget().retrieval_max_tokens);
        let tool_catalog =
            build_functiongemma_coding_tool_catalog(FUNCTIONGEMMA_TOOL_CATALOG_MAX_TOKENS);
        let guardrail_verdict =
            validate_functiongemma_coding_device_tool_call(proposed_tool, proposed_args_json);
        if let GuardrailVerdict::Block { reason, .. } = &guardrail_verdict {
            return Err(RepairBudgetError::GuardrailRejected {
                tool: proposed_tool.to_string(),
                reason: reason.clone(),
            });
        }
        Ok(RouterStepOutput {
            repo_slice,
            tool_catalog,
            guardrail_verdict,
            calls_used,
        })
    }

    /// Execute the `Builder` stage: reserve 1 `Builder` call, optionally offload heavy
    /// synthesis via [`MeshSynthesisRouter`], and execute the surgical patch closure.
    pub async fn execute_builder_step<F>(
        &mut self,
        mesh_router: Option<&MeshSynthesisRouter>,
        mesh_hub: Option<&DeviceMeshHub>,
        mesh_req: Option<&MeshSynthesisRequest>,
        apply_patch: F,
    ) -> Result<BuilderStepOutput, RepairBudgetError>
    where
        F: FnOnce(Option<&MeshSynthesisOffloadResult>) -> Result<bool>,
    {
        self.ensure_attempt_slot_available(self.attempt_history.len() + 1)?;
        let calls_used = self.budget.try_reserve_stage_call(CascadeStage::Builder)?;
        let offload_result = match (mesh_router, mesh_req) {
            (Some(router), Some(req)) => {
                match offload_heavy_synthesis_if_needed(router, mesh_hub, req).await {
                    Ok(res) => Some(res),
                    Err(e @ MeshOffloadBlocked::CloudUpstreamBlocked { .. })
                    | Err(e @ MeshOffloadBlocked::OfflineModeBlocked { .. })
                    | Err(e @ MeshOffloadBlocked::UpstreamFailed { .. }) => {
                        return Err(RepairBudgetError::MeshBlocked(e.to_string()));
                    }
                }
            }
            _ => None,
        };
        let patch_applied = apply_patch(offload_result.as_ref())
            .map_err(|e| RepairBudgetError::MeshBlocked(e.to_string()))?;
        Ok(BuilderStepOutput {
            offload_result,
            patch_applied,
            calls_used,
        })
    }

    /// Execute the `Verifier` stage: reserve 1 `Verifier` call, run receipt/observation
    /// grounding through [`CalibratedVisualJudge`], and classify any remaining failure.
    pub fn execute_verifier_step(
        &mut self,
        receipt: Option<&DeviceToolReceipt>,
        observation: Option<&VisualObservation>,
        judge: &CalibratedVisualJudge,
        compile_output: &str,
        exit_code: Option<i64>,
        timed_out: bool,
    ) -> Result<VerifierStepOutput, RepairBudgetError> {
        self.ensure_attempt_slot_available(self.attempt_history.len() + 1)?;
        let calls_used = self.budget.try_reserve_stage_call(CascadeStage::Verifier)?;
        let grounded_verdict = match (receipt, observation) {
            (Some(r), Some(o)) => Some(evaluate_receipt_and_observation(r, o, judge)),
            _ => None,
        };
        let visual_verdict = match (&grounded_verdict, observation) {
            (Some(gv), _) => Some(gv.verdict.clone()),
            (None, Some(o)) => Some(judge.evaluate_observation(o, None)),
            (None, None) => None,
        };
        let failure_strategy = classify_device_or_build_failure(&FailureClassificationInput {
            output: compile_output,
            exit_code,
            timed_out,
            receipt,
            observation,
            verdict: visual_verdict.as_ref(),
            agent_failure_kind: None,
        });
        Ok(VerifierStepOutput {
            grounded_verdict,
            visual_verdict,
            failure_strategy,
            calls_used,
        })
    }

    /// Execute one bounded `Router -> Builder -> Verifier` repair attempt with snapshot
    /// capture and automatic rollback on regression. Enforces `max_repair_attempts`
    /// and budget caps fail-closed.
    #[allow(clippy::too_many_arguments)]
    pub async fn run_single_cascade_attempt<F>(
        &mut self,
        attempt: usize,
        root: &Path,
        query: &str,
        proposed_tool: &str,
        proposed_args_json: &str,
        snapshot: &RepairBaselineSnapshot,
        mesh_router: Option<&MeshSynthesisRouter>,
        mesh_hub: Option<&DeviceMeshHub>,
        mesh_req: Option<&MeshSynthesisRequest>,
        apply_patch: F,
        receipt: Option<&DeviceToolReceipt>,
        candidate_obs: Option<&VisualObservation>,
        judge: &CalibratedVisualJudge,
        compile_output: &str,
        exit_code: Option<i64>,
        timed_out: bool,
    ) -> Result<RepairAttemptOutcome, RepairBudgetError>
    where
        F: FnOnce(Option<&MeshSynthesisOffloadResult>) -> Result<bool>,
    {
        if let Err(err @ RepairBudgetError::MaxAttemptsExceeded { .. }) =
            self.ensure_attempt_slot_available(attempt)
        {
            let outcome = RepairAttemptOutcome::BudgetExhausted {
                attempt,
                reason: err.to_string(),
                calls_used: self.budget.total_used(),
            };
            self.attempt_history.push(outcome.clone());
            return Ok(outcome);
        }
        let _router = self.execute_router_step(root, query, proposed_tool, proposed_args_json)?;
        let _builder = self
            .execute_builder_step(mesh_router, mesh_hub, mesh_req, apply_patch)
            .await?;
        let verifier = self.execute_verifier_step(
            receipt,
            candidate_obs,
            judge,
            compile_output,
            exit_code,
            timed_out,
        )?;
        self.settle_attempt_with_rollback(attempt, snapshot, &verifier, receipt, candidate_obs)
            .map_err(|e| RepairBudgetError::MeshBlocked(e.to_string()))
    }

    /// Record a regression-checked attempt outcome and roll back `snapshot` cleanly
    /// if the candidate verification introduced a regression (`CompileError`/`RuntimeCrash`
    /// or worsened layout defects / pixel similarity).
    pub fn settle_attempt_with_rollback(
        &mut self,
        attempt: usize,
        snapshot: &RepairBaselineSnapshot,
        verifier: &VerifierStepOutput,
        receipt: Option<&DeviceToolReceipt>,
        candidate_obs: Option<&VisualObservation>,
    ) -> Result<RepairAttemptOutcome> {
        let candidate_kind = verifier.failure_strategy.as_ref().map(|s| s.failure_kind);
        if let Some(reason) = detect_repair_regression(snapshot, candidate_kind, candidate_obs) {
            let restored_files = snapshot.rollback()?;
            let outcome = RepairAttemptOutcome::RolledBackOnRegression {
                attempt,
                reason,
                restored_files,
                calls_used: self.budget.total_used(),
            };
            self.attempt_history.push(outcome.clone());
            return Ok(outcome);
        }

        let cap = self.max_repair_attempts;
        if attempt == 0 || attempt > cap || self.attempt_history.len() >= cap {
            let outcome = RepairAttemptOutcome::BudgetExhausted {
                attempt,
                reason: format!("max repair attempts exhausted ({attempt} / {cap})"),
                calls_used: self.budget.total_used(),
            };
            self.attempt_history.push(outcome.clone());
            return Ok(outcome);
        }

        if let Some(ref strategy) = verifier.failure_strategy {
            let outcome = RepairAttemptOutcome::StillFailing {
                attempt,
                strategy: strategy.clone(),
                calls_used: self.budget.total_used(),
            };
            self.attempt_history.push(outcome.clone());
            return Ok(outcome);
        }

        let outcome = RepairAttemptOutcome::VerifiedFixed {
            attempt,
            verdict: verifier.visual_verdict.clone().map(Box::new),
            receipt: receipt.cloned().map(Box::new),
            calls_used: self.budget.total_used(),
        };
        self.attempt_history.push(outcome.clone());
        Ok(outcome)
    }

    /// Effective attempt ceiling bounded by remaining global `max_tool_calls`.
    pub fn effective_max_attempts(&self) -> usize {
        match self.budget.remaining_global_calls() {
            Some(rem) => self.max_repair_attempts.min(rem as usize),
            None => self.max_repair_attempts,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::visual_observation::{
        sanitize_untrusted_ocr, DeviceViewportMetadata, LayoutDefect, LayoutDefectSeverity,
        MaskedPixelDiffResult, VerificationPlane, VisualProvenance,
    };

    fn sample_observation(
        dom_passed: bool,
        defects: Vec<LayoutDefect>,
        sim_pct: Option<f64>,
    ) -> VisualObservation {
        VisualObservation {
            metadata: DeviceViewportMetadata {
                device_id: "pixel-9".to_string(),
                platform: "android".to_string(),
                os_version: "15".to_string(),
                width_pt: 412.0,
                height_pt: 915.0,
                dpr: 3.0,
                theme: "dark".to_string(),
                rtl: false,
            },
            elements: Vec::new(),
            dom_passed,
            layout_defects: defects,
            pixel_diff: sim_pct.map(|pct| MaskedPixelDiffResult {
                baseline_sha256: "a".repeat(64),
                candidate_sha256: "b".repeat(64),
                masked_regions: Vec::new(),
                unmasked_similarity_pct: pct,
                max_region_delta: (100.0 - pct) / 100.0,
                passed: pct >= 95.0,
            }),
            log_signatures: Vec::new(),
            provenance: VisualProvenance {
                build_id: "run-1".to_string(),
                session_id: "sess-1".to_string(),
                screenshot_sha256: "c".repeat(64),
                verification_plane: VerificationPlane::LocalFixtureDryRun,
            },
            ocr_quarantine: sanitize_untrusted_ocr(["clean"]),
        }
    }

    #[test]
    fn failure_taxonomy_classifies_all_five_variants() {
        // 1. CompileError
        let compile = classify_device_or_build_failure(&FailureClassificationInput {
            output: "error[E0308]: mismatched types\ncould not compile `app`",
            exit_code: Some(101),
            ..Default::default()
        })
        .unwrap();
        assert_eq!(compile.failure_kind, DeviceBuildFailureKind::CompileError);
        assert!(compile.allowed_tools.contains(&"cargo_check".to_string()));

        // 2. RuntimeCrash
        let crash = classify_device_or_build_failure(&FailureClassificationInput {
            output: "thread 'main' panicked at src/main.rs:12: index out of bounds",
            exit_code: Some(101),
            ..Default::default()
        })
        .unwrap();
        assert_eq!(crash.failure_kind, DeviceBuildFailureKind::RuntimeCrash);

        // 3. DomMismatch
        let dom_obs = sample_observation(false, Vec::new(), Some(99.0));
        let dom = classify_device_or_build_failure(&FailureClassificationInput {
            observation: Some(&dom_obs),
            ..Default::default()
        })
        .unwrap();
        assert_eq!(dom.failure_kind, DeviceBuildFailureKind::DomMismatch);

        // 4. VisualDrift
        let vis_obs = sample_observation(
            true,
            vec![LayoutDefect {
                kind: LayoutDefectKind::UndersizedTouchTarget,
                severity: LayoutDefectSeverity::High,
                element_ids: vec!["btn".to_string()],
                measured_value: 28.0,
                threshold_value: 44.0,
                message: "touch target < 44pt".to_string(),
            }],
            Some(88.0),
        );
        let vis = classify_device_or_build_failure(&FailureClassificationInput {
            observation: Some(&vis_obs),
            ..Default::default()
        })
        .unwrap();
        assert_eq!(vis.failure_kind, DeviceBuildFailureKind::VisualDrift);

        // 5. Timeout
        let timeout = classify_device_or_build_failure(&FailureClassificationInput {
            output: "command timed out after 30s",
            timed_out: true,
            ..Default::default()
        })
        .unwrap();
        assert_eq!(timeout.failure_kind, DeviceBuildFailureKind::Timeout);
    }

    #[test]
    fn stage_budget_and_tracker_reject_zero_caps_fail_closed_and_enforce_caps() {
        assert_eq!(
            StageBudget {
                router_max_calls: 0,
                ..Default::default()
            }
            .validated(),
            Err(RepairBudgetError::ZeroCap {
                field: "router_max_calls"
            })
        );
        assert_eq!(
            StageBudget {
                retrieval_max_tokens: 0,
                ..Default::default()
            }
            .validated(),
            Err(RepairBudgetError::ZeroCap {
                field: "retrieval_max_tokens"
            })
        );
        let clamped = StageBudget {
            retrieval_max_tokens: 9999,
            ..Default::default()
        }
        .validated()
        .unwrap();
        assert_eq!(clamped.retrieval_max_tokens, 2048);

        assert!(matches!(
            RepairBudgetTracker::try_new(".", Some(0), StageBudget::default()),
            Err(RepairBudgetError::ZeroCap {
                field: "max_tool_calls"
            })
        ));

        let mut tracker = RepairBudgetTracker::try_new(
            ".",
            Some(3),
            StageBudget {
                router_max_calls: 2,
                builder_max_calls: 2,
                verifier_max_calls: 2,
                retrieval_max_tokens: 1024,
            },
        )
        .unwrap();
        assert_eq!(
            tracker
                .try_reserve_stage_call(CascadeStage::Router)
                .unwrap(),
            1
        );
        assert_eq!(
            tracker
                .try_reserve_stage_call(CascadeStage::Router)
                .unwrap(),
            2
        );
        // Stage cap reached before global cap:
        assert!(matches!(
            tracker.try_reserve_stage_call(CascadeStage::Router),
            Err(RepairBudgetError::StageCapExceeded {
                stage: CascadeStage::Router,
                used: 2,
                cap: 2
            })
        ));
        assert_eq!(tracker.total_used(), 2);
        assert_eq!(
            tracker
                .try_reserve_stage_call(CascadeStage::Builder)
                .unwrap(),
            3
        );
        // Global cap reached (`B3` run_tracked_le):
        assert!(matches!(
            tracker.try_reserve_stage_call(CascadeStage::Verifier),
            Err(RepairBudgetError::GlobalBudgetExceeded(_))
        ));
        assert_eq!(tracker.total_used(), 3);
    }

    #[tokio::test]
    async fn cascade_rolls_back_on_compile_or_visual_regression_and_advances_budget() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("src/ui.rs");
        std::fs::create_dir_all(target.parent().unwrap()).unwrap();
        std::fs::write(&target, "pub fn btn_size() -> u32 { 32 }\n").unwrap();
        let new_file = dir.path().join("src/extra.rs");

        let baseline_obs = sample_observation(
            true,
            vec![LayoutDefect {
                kind: LayoutDefectKind::UndersizedTouchTarget,
                severity: LayoutDefectSeverity::High,
                element_ids: vec!["btn".to_string()],
                measured_value: 32.0,
                threshold_value: 44.0,
                message: "undersized".to_string(),
            }],
            Some(92.0),
        );
        let snapshot = RepairBaselineSnapshot::capture(
            dir.path(),
            &[PathBuf::from("src/ui.rs"), PathBuf::from("src/extra.rs")],
            1,
            Some(DeviceBuildFailureKind::VisualDrift),
            Some(&baseline_obs),
        )
        .unwrap();

        let mut orch =
            CascadeOrchestrator::try_new(dir.path(), Some(6), StageBudget::default(), 3).unwrap();

        let router_out = orch
            .execute_router_step(
                dir.path(),
                "ui btn",
                "file_edit",
                r#"{"path":"src/ui.rs","old_str":"32","new_str":"broken("}"#,
            )
            .unwrap();
        assert!(router_out.repo_slice.measured_tokens <= 2048);

        orch.execute_builder_step(None, None, None, |_| {
            std::fs::write(&target, "pub fn btn_size() -> u32 { broken( }\n")?;
            std::fs::write(&new_file, "pub fn unused() {}\n")?;
            Ok(true)
        })
        .await
        .unwrap();

        let judge = CalibratedVisualJudge::deterministic_only();
        let verifier_out = orch
            .execute_verifier_step(
                None,
                None,
                &judge,
                "error[E0308]: unexpected closing delimiter",
                Some(101),
                false,
            )
            .unwrap();

        let outcome = orch
            .settle_attempt_with_rollback(1, &snapshot, &verifier_out, None, None)
            .unwrap();
        assert!(matches!(
            outcome,
            RepairAttemptOutcome::RolledBackOnRegression { calls_used: 3, .. }
        ));
        assert_eq!(
            std::fs::read_to_string(&target).unwrap(),
            "pub fn btn_size() -> u32 { 32 }\n"
        );
        assert!(
            !new_file.exists(),
            "newly created file must be removed on rollback"
        );
        assert_eq!(orch.budget.total_used(), 3);
    }

    #[tokio::test]
    async fn cascade_enforces_max_repair_attempts_and_deduplicates_dom_tools() {
        let dir = tempfile::tempdir().unwrap();
        let dom_obs = sample_observation(false, Vec::new(), None);
        let strategy = classify_device_or_build_failure(&FailureClassificationInput {
            observation: Some(&dom_obs),
            ..Default::default()
        })
        .unwrap();
        assert_eq!(strategy.failure_kind, DeviceBuildFailureKind::DomMismatch);
        assert_eq!(
            strategy
                .allowed_tools
                .iter()
                .filter(|t| t.as_str() == "device_dom_inspect")
                .count(),
            1,
            "device_dom_inspect must be deduplicated in allowed_tools"
        );

        let snap = RepairBaselineSnapshot::capture(
            dir.path(),
            &[],
            1,
            Some(DeviceBuildFailureKind::DomMismatch),
            Some(&dom_obs),
        )
        .unwrap();
        let mut orch =
            CascadeOrchestrator::try_new(dir.path(), Some(20), StageBudget::default(), 1).unwrap();
        let judge = CalibratedVisualJudge::deterministic_only();

        // Attempt 1 succeeds within cap (= 1)
        let first = orch
            .run_single_cascade_attempt(
                1,
                dir.path(),
                "dom",
                "file_read",
                r#"{"path":"src/ui.rs"}"#,
                &snap,
                None,
                None,
                None,
                |_| Ok(true),
                None,
                Some(&dom_obs),
                &judge,
                "",
                Some(0),
                false,
            )
            .await
            .unwrap();
        assert!(matches!(first, RepairAttemptOutcome::StillFailing { .. }));

        // Attempt 2 exceeds max_repair_attempts == 1 and fails closed with BudgetExhausted
        let second = orch
            .run_single_cascade_attempt(
                2,
                dir.path(),
                "dom",
                "file_read",
                r#"{"path":"src/ui.rs"}"#,
                &snap,
                None,
                None,
                None,
                |_| Ok(true),
                None,
                Some(&dom_obs),
                &judge,
                "",
                Some(0),
                false,
            )
            .await
            .unwrap();
        assert!(matches!(
            second,
            RepairAttemptOutcome::BudgetExhausted { attempt: 2, .. }
        ));
        assert!(matches!(
            orch.execute_router_step(dir.path(), "dom", "file_read", r#"{"path":"src/ui.rs"}"#),
            Err(RepairBudgetError::MaxAttemptsExceeded {
                attempt: 3,
                max_attempts: 1
            })
        ));
    }

    #[tokio::test]
    async fn exact_budget_3_call_regression_rolls_back_cleanly() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("src/ui.rs");
        std::fs::create_dir_all(target.parent().unwrap()).unwrap();
        std::fs::write(&target, "pub fn ok() -> u32 { 1 }\n").unwrap();

        let snapshot = RepairBaselineSnapshot::capture(
            dir.path(),
            &[PathBuf::from("src/ui.rs")],
            1,
            Some(DeviceBuildFailureKind::VisualDrift),
            None,
        )
        .unwrap();

        // Exact 3-call global budget (`max_tool_calls = Some(3)`): after Router + Builder + Verifier,
        // `remaining_global_calls()` is 0, yet rollback must still restore the baseline file!
        let mut orch =
            CascadeOrchestrator::try_new(dir.path(), Some(3), StageBudget::default(), 3).unwrap();
        let judge = CalibratedVisualJudge::deterministic_only();
        let outcome = orch
            .run_single_cascade_attempt(
                1,
                dir.path(),
                "ui",
                "file_edit",
                r#"{"path":"src/ui.rs","old_str":"1","new_str":"broken("}"#,
                &snapshot,
                None,
                None,
                None,
                |_| {
                    std::fs::write(&target, "pub fn ok() -> u32 { broken( }\n")?;
                    Ok(true)
                },
                None,
                None,
                &judge,
                "error[E0308]: unexpected closing delimiter",
                Some(101),
                false,
            )
            .await
            .unwrap();
        assert!(matches!(
            outcome,
            RepairAttemptOutcome::RolledBackOnRegression {
                attempt: 1,
                calls_used: 3,
                ..
            }
        ));
        assert_eq!(
            std::fs::read_to_string(&target).unwrap(),
            "pub fn ok() -> u32 { 1 }\n"
        );
    }
}
