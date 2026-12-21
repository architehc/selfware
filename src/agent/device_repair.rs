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
use crate::evolve::compiler_repair::{
    DiagnosticRepairEngine, RepairApplication, RepairLoopOutcome, RepairStop,
};
use crate::evolve::diagnostics::{AnalysisKind, AnalysisReport, DiagnosticsEngine};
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
    CalibratedVisualJudge, CalibratedVisualVerdict, JudgeStatus, VisualVerificationConfig,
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

/// Typed device and build failure classes (`src/tools/device_loop.rs`,
/// `src/testing/visual_verification.rs`).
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

/// Three-stage coding/device cascade (`formal/BudgetSemanticsBounds.lean`,
/// `src/safety/functiongemma_guardrail.rs`).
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

/// Live `Agent`-level repair phase mapped onto [`CascadeStage`] budgets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RepairCascadeStage {
    /// Initial coding / retrieval / mutation phase (`CascadeStage::Router`).
    #[default]
    Coding,
    /// Build, test, and real-device / visual verification phase (`CascadeStage::Verifier`).
    Verify,
    /// Targeted surgical repair patch phase after a classified failure (`CascadeStage::Builder`).
    Repair,
}

impl RepairCascadeStage {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Coding => "coding",
            Self::Verify => "verify",
            Self::Repair => "repair",
        }
    }

    pub const fn to_cascade_stage(self) -> CascadeStage {
        match self {
            Self::Coding => CascadeStage::Router,
            Self::Verify => CascadeStage::Verifier,
            Self::Repair => CascadeStage::Builder,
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
            max_cost_usd: None,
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

/// Maximum number of files captured or restored by a single [`RepairBaselineSnapshot`].
pub const MAX_REPAIR_SNAPSHOT_ENTRIES: usize = 256;
/// Maximum bytes allowed per file inside a [`RepairBaselineSnapshot`] (16 MiB).
pub const MAX_REPAIR_SNAPSHOT_FILE_BYTES: usize = 16 * 1024 * 1024;
/// Maximum aggregate bytes across all files inside a [`RepairBaselineSnapshot`] (64 MiB).
pub const MAX_REPAIR_SNAPSHOT_TOTAL_BYTES: usize = 64 * 1024 * 1024;

/// Pre-patch baseline snapshot enabling clean rollback on regression.
#[derive(Debug, Clone, PartialEq)]
pub struct RepairBaselineSnapshot {
    pub root_canon: PathBuf,
    pub baseline_mutation_seq: usize,
    pub baseline_failure_score: Option<f64>,
    pub baseline_failure_kind: Option<DeviceBuildFailureKind>,
    pub baseline_similarity_pct: Option<f64>,
    pub baseline_defect_count: Option<usize>,
    pub files: BTreeMap<PathBuf, Option<Vec<u8>>>,
}

/// Summary of a [`RepairBaselineSnapshot`] rollback execution (`Z3(c)`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RollbackReport {
    /// Count of files restored or deleted on disk during this rollback pass.
    pub restored_count: usize,
    /// Paths inside `root_canon` that were actually restored or deleted on disk.
    pub applied_paths: Vec<PathBuf>,
    /// `(root_canon, target_path)` pairs for wave-created files (`None` in baseline)
    /// whose deletion was deferred pending user/policy confirmation (`ask-before-delete`).
    pub deferred_created_deletes: Vec<(PathBuf, PathBuf)>,
}

fn strip_snapshot_root_prefix<'a>(
    raw_abs: &'a Path,
    raw_root: &Path,
    root_canon: &Path,
) -> Option<&'a Path> {
    if let Ok(rel) = raw_abs.strip_prefix(root_canon) {
        return Some(rel);
    }
    if let Ok(rel) = raw_abs.strip_prefix(raw_root) {
        return Some(rel);
    }
    #[cfg(target_os = "macos")]
    {
        for (short, private_full) in [("/var", "/private/var"), ("/tmp", "/private/tmp")] {
            if let (Ok(raw_tail), Ok(root_tail)) = (
                raw_abs.strip_prefix(short),
                root_canon.strip_prefix(private_full),
            ) {
                if let Ok(rel) = raw_tail.strip_prefix(root_tail) {
                    return Some(rel);
                }
            }
            if let (Ok(raw_tail), Ok(root_tail)) = (
                raw_abs.strip_prefix(private_full),
                root_canon.strip_prefix(short),
            ) {
                if let Ok(rel) = raw_tail.strip_prefix(root_tail) {
                    return Some(rel);
                }
            }
        }
    }
    None
}

fn resolve_confined_snapshot_target(
    raw_root: &Path,
    root_canon: &Path,
    target_path: &Path,
) -> Result<PathBuf> {
    use std::path::Component;

    let raw_lossy = target_path.to_string_lossy();
    if raw_lossy.trim().is_empty() || raw_lossy.contains('\0') {
        anyhow::bail!("Snapshot target path is empty or contains NUL");
    }
    if target_path
        .components()
        .any(|c| matches!(c, Component::ParentDir))
    {
        anyhow::bail!(
            "Refusing parent-dir (`..`) traversal in snapshot target `{}`",
            target_path.display()
        );
    }

    let rel_tail = if target_path.is_absolute() {
        strip_snapshot_root_prefix(target_path, raw_root, root_canon).ok_or_else(|| {
            anyhow::anyhow!(
                "Snapshot target `{}` escapes workspace root `{}`",
                target_path.display(),
                root_canon.display()
            )
        })?
    } else {
        target_path
    };

    let mut normal_parts = Vec::new();
    for comp in rel_tail.components() {
        match comp {
            Component::CurDir => {}
            Component::Normal(seg) if !seg.is_empty() => normal_parts.push(seg.to_os_string()),
            _ => {
                anyhow::bail!(
                    "Disallowed path component in snapshot target `{}`",
                    target_path.display()
                );
            }
        }
    }
    if normal_parts.is_empty() {
        anyhow::bail!(
            "Snapshot target `{}` resolves to workspace root directory `{}`",
            target_path.display(),
            root_canon.display()
        );
    }

    let mut resolved = root_canon.to_path_buf();
    for (idx, seg) in normal_parts.iter().enumerate() {
        resolved.push(seg);
        let is_last = idx + 1 == normal_parts.len();
        match std::fs::symlink_metadata(&resolved) {
            Ok(meta) => {
                if meta.file_type().is_symlink() {
                    anyhow::bail!(
                        "Refusing symlink {} `{}` inside snapshot root `{}`",
                        if is_last { "target" } else { "ancestor" },
                        resolved.display(),
                        root_canon.display()
                    );
                }
                if !is_last && !meta.file_type().is_dir() {
                    anyhow::bail!(
                        "Snapshot ancestor `{}` is not a directory",
                        resolved.display()
                    );
                }
                if is_last && !meta.file_type().is_file() {
                    anyhow::bail!(
                        "Snapshot target `{}` exists and is not a regular file",
                        resolved.display()
                    );
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                for rem in &normal_parts[idx + 1..] {
                    resolved.push(rem);
                }
                break;
            }
            Err(e) => return Err(e.into()),
        }
    }

    if resolved.strip_prefix(root_canon).is_err() || resolved == root_canon {
        anyhow::bail!(
            "Resolved snapshot target `{}` escaped workspace root `{}`",
            resolved.display(),
            root_canon.display()
        );
    }
    Ok(resolved)
}

fn read_regular_file_nofollow(path: &Path) -> Result<Vec<u8>> {
    #[cfg(unix)]
    {
        use std::io::Read;
        use std::os::unix::fs::OpenOptionsExt;
        let mut file = std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC)
            .open(path)
            .with_context(|| format!("Failed to open `{}` with O_NOFOLLOW", path.display()))?;
        let meta = file.metadata()?;
        if !meta.file_type().is_file() {
            anyhow::bail!("Snapshot target `{}` is not a regular file", path.display());
        }
        let mut buf = Vec::with_capacity(meta.len() as usize);
        file.read_to_end(&mut buf)?;
        Ok(buf)
    }
    #[cfg(not(unix))]
    {
        std::fs::read(path).with_context(|| format!("Failed to snapshot `{}`", path.display()))
    }
}

fn write_regular_file_nofollow(path: &Path, bytes: &[u8]) -> Result<()> {
    #[cfg(unix)]
    {
        use std::io::Write;
        use std::os::unix::fs::OpenOptionsExt;
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC)
            .open(path)
            .with_context(|| {
                format!(
                    "Failed to open `{}` with O_NOFOLLOW for rollback",
                    path.display()
                )
            })?;
        let meta = file.metadata()?;
        if !meta.file_type().is_file() {
            anyhow::bail!(
                "Rollback target `{}` is not a regular file descriptor",
                path.display()
            );
        }
        file.write_all(bytes)?;
        file.sync_all()?;
        Ok(())
    }
    #[cfg(not(unix))]
    {
        std::fs::write(path, bytes)
            .with_context(|| format!("Failed to restore snapshot for `{}`", path.display()))
    }
}

impl RepairBaselineSnapshot {
    /// Capture file bytes (or absence) and baseline failure metrics before applying a repair patch.
    ///
    /// Confines all `target_paths` strictly inside `canonicalize(root)` and rejects `..`
    /// traversal, symlink ancestors, and symlink target files fail-closed.
    pub fn capture(
        root: &Path,
        target_paths: &[PathBuf],
        baseline_mutation_seq: usize,
        baseline_failure_kind: Option<DeviceBuildFailureKind>,
        baseline_obs: Option<&VisualObservation>,
    ) -> Result<Self> {
        let root_meta = std::fs::symlink_metadata(root)
            .with_context(|| format!("Failed to inspect snapshot root `{}`", root.display()))?;
        if root_meta.file_type().is_symlink() {
            anyhow::bail!("Refusing symlink snapshot root `{}`", root.display());
        }
        let root_canon = std::fs::canonicalize(root).with_context(|| {
            format!("Failed to canonicalize snapshot root `{}`", root.display())
        })?;
        if !root_canon.is_dir() {
            anyhow::bail!(
                "Snapshot root `{}` is not a directory",
                root_canon.display()
            );
        }

        if target_paths.len() > MAX_REPAIR_SNAPSHOT_ENTRIES {
            anyhow::bail!(
                "Snapshot target count {} exceeds MAX_REPAIR_SNAPSHOT_ENTRIES ({MAX_REPAIR_SNAPSHOT_ENTRIES})",
                target_paths.len()
            );
        }

        let mut files = BTreeMap::new();
        let mut total_bytes = 0usize;
        for rel in target_paths {
            let full = resolve_confined_snapshot_target(root, &root_canon, rel)?;
            if files.contains_key(&full) {
                continue;
            }
            let bytes = match std::fs::symlink_metadata(&full) {
                Ok(meta) => {
                    if meta.file_type().is_symlink() {
                        anyhow::bail!("Refusing symlink snapshot target `{}`", full.display());
                    }
                    if !meta.file_type().is_file() {
                        anyhow::bail!(
                            "Snapshot target `{}` exists and is not a regular file",
                            full.display()
                        );
                    }
                    if meta.len() > MAX_REPAIR_SNAPSHOT_FILE_BYTES as u64 {
                        anyhow::bail!(
                            "Snapshot target `{}` size {} exceeds MAX_REPAIR_SNAPSHOT_FILE_BYTES ({MAX_REPAIR_SNAPSHOT_FILE_BYTES})",
                            full.display(),
                            meta.len()
                        );
                    }
                    let buf = read_regular_file_nofollow(&full)?;
                    if buf.len() > MAX_REPAIR_SNAPSHOT_FILE_BYTES {
                        anyhow::bail!(
                            "Snapshot target `{}` size {} exceeds MAX_REPAIR_SNAPSHOT_FILE_BYTES ({MAX_REPAIR_SNAPSHOT_FILE_BYTES})",
                            full.display(),
                            buf.len()
                        );
                    }
                    total_bytes = total_bytes
                        .checked_add(buf.len())
                        .filter(|&sum| sum <= MAX_REPAIR_SNAPSHOT_TOTAL_BYTES)
                        .ok_or_else(|| {
                            anyhow::anyhow!(
                                "Aggregate snapshot bytes exceed MAX_REPAIR_SNAPSHOT_TOTAL_BYTES ({MAX_REPAIR_SNAPSHOT_TOTAL_BYTES})"
                            )
                        })?;
                    Some(buf)
                }
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
                Err(e) => return Err(e.into()),
            };
            if files.len() >= MAX_REPAIR_SNAPSHOT_ENTRIES {
                anyhow::bail!(
                    "Snapshot entry count exceeds MAX_REPAIR_SNAPSHOT_ENTRIES ({MAX_REPAIR_SNAPSHOT_ENTRIES})"
                );
            }
            files.insert(full, bytes);
        }
        let baseline_failure_score = if baseline_failure_kind.is_none() && baseline_obs.is_none() {
            None
        } else {
            Some(compute_failure_score(baseline_failure_kind, baseline_obs))
        };
        Ok(Self {
            root_canon,
            baseline_mutation_seq,
            baseline_failure_score,
            baseline_failure_kind,
            baseline_similarity_pct: baseline_obs
                .and_then(|o| o.pixel_diff.as_ref())
                .map(|pd| pd.unmasked_similarity_pct),
            baseline_defect_count: baseline_obs.map(|o| o.layout_defects.len()),
            files,
        })
    }

    /// Capture any not-yet-snapshotted target paths into this active baseline snapshot
    /// so multi-file repair waves roll back every touched file on regression without
    /// overwriting the original pre-wave baseline bytes of already-captured files.
    pub fn merge_additional_targets(
        &mut self,
        root: &Path,
        target_paths: &[PathBuf],
    ) -> Result<usize> {
        let root_meta = std::fs::symlink_metadata(&self.root_canon).with_context(|| {
            format!(
                "Failed to inspect snapshot root `{}` while extending baseline",
                self.root_canon.display()
            )
        })?;
        if root_meta.file_type().is_symlink() || !root_meta.file_type().is_dir() {
            anyhow::bail!(
                "Refusing baseline extension: snapshot root `{}` is no longer a real directory",
                self.root_canon.display()
            );
        }

        let mut total_bytes: usize = self
            .files
            .values()
            .filter_map(|opt| opt.as_ref().map(Vec::len))
            .sum();
        let mut added = 0usize;

        for rel in target_paths {
            let full = resolve_confined_snapshot_target(root, &self.root_canon, rel)?;
            if self.files.contains_key(&full) {
                continue;
            }
            if self.files.len() >= MAX_REPAIR_SNAPSHOT_ENTRIES {
                anyhow::bail!(
                    "Snapshot entry count exceeds MAX_REPAIR_SNAPSHOT_ENTRIES ({MAX_REPAIR_SNAPSHOT_ENTRIES})"
                );
            }
            let bytes = match std::fs::symlink_metadata(&full) {
                Ok(meta) => {
                    if meta.file_type().is_symlink() {
                        anyhow::bail!("Refusing symlink snapshot target `{}`", full.display());
                    }
                    if !meta.file_type().is_file() {
                        anyhow::bail!(
                            "Snapshot target `{}` exists and is not a regular file",
                            full.display()
                        );
                    }
                    if meta.len() > MAX_REPAIR_SNAPSHOT_FILE_BYTES as u64 {
                        anyhow::bail!(
                            "Snapshot target `{}` size {} exceeds MAX_REPAIR_SNAPSHOT_FILE_BYTES ({MAX_REPAIR_SNAPSHOT_FILE_BYTES})",
                            full.display(),
                            meta.len()
                        );
                    }
                    let buf = read_regular_file_nofollow(&full)?;
                    if buf.len() > MAX_REPAIR_SNAPSHOT_FILE_BYTES {
                        anyhow::bail!(
                            "Snapshot target `{}` size {} exceeds MAX_REPAIR_SNAPSHOT_FILE_BYTES ({MAX_REPAIR_SNAPSHOT_FILE_BYTES})",
                            full.display(),
                            buf.len()
                        );
                    }
                    total_bytes = total_bytes
                        .checked_add(buf.len())
                        .filter(|&sum| sum <= MAX_REPAIR_SNAPSHOT_TOTAL_BYTES)
                        .ok_or_else(|| {
                            anyhow::anyhow!(
                                "Aggregate snapshot bytes exceed MAX_REPAIR_SNAPSHOT_TOTAL_BYTES ({MAX_REPAIR_SNAPSHOT_TOTAL_BYTES})"
                            )
                        })?;
                    Some(buf)
                }
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
                Err(e) => return Err(e.into()),
            };
            self.files.insert(full, bytes);
            added += 1;
        }
        Ok(added)
    }

    /// Restore all snapshotted files to their pre-patch state (deleting newly created files).
    ///
    /// Pre-validates entry/byte caps and every target + ancestor via `symlink_metadata` BEFORE
    /// writing or deleting any file on disk, and writes via `O_NOFOLLOW` on Unix.
    pub fn rollback(&self) -> Result<usize> {
        self.rollback_with_delete_policy(|_| Ok(true))
            .map(|r| r.restored_count)
    }

    /// Restore all modified pre-existing files (`Some(bytes)`) and consult `confirm_delete`
    /// before removing wave-created files (`None`) (`Z3(c)` `ask-before-delete`).
    ///
    /// Pass 1 performs strict symlink/confinement pre-validation across ALL entries (`Some` and
    /// `None`) before mutating any file on disk so symlink swaps always fail closed immediately.
    pub fn rollback_with_delete_policy<F>(&self, mut confirm_delete: F) -> Result<RollbackReport>
    where
        F: FnMut(&Path) -> Result<bool>,
    {
        use std::path::Component;

        if self.files.len() > MAX_REPAIR_SNAPSHOT_ENTRIES {
            anyhow::bail!(
                "Refusing rollback: entry count {} exceeds MAX_REPAIR_SNAPSHOT_ENTRIES ({MAX_REPAIR_SNAPSHOT_ENTRIES})",
                self.files.len()
            );
        }

        let mut total_bytes = 0usize;
        for (path, maybe_bytes) in &self.files {
            if let Some(bytes) = maybe_bytes {
                if bytes.len() > MAX_REPAIR_SNAPSHOT_FILE_BYTES {
                    anyhow::bail!(
                        "Refusing rollback: entry `{}` size {} exceeds MAX_REPAIR_SNAPSHOT_FILE_BYTES ({MAX_REPAIR_SNAPSHOT_FILE_BYTES})",
                        path.display(),
                        bytes.len()
                    );
                }
                total_bytes = total_bytes
                    .checked_add(bytes.len())
                    .filter(|&sum| sum <= MAX_REPAIR_SNAPSHOT_TOTAL_BYTES)
                    .ok_or_else(|| {
                        anyhow::anyhow!(
                            "Refusing rollback: aggregate bytes exceed MAX_REPAIR_SNAPSHOT_TOTAL_BYTES ({MAX_REPAIR_SNAPSHOT_TOTAL_BYTES})"
                        )
                    })?;
            }
        }

        let root_meta = std::fs::symlink_metadata(&self.root_canon).with_context(|| {
            format!(
                "Failed to inspect snapshot root `{}` during rollback",
                self.root_canon.display()
            )
        })?;
        if root_meta.file_type().is_symlink() || !root_meta.file_type().is_dir() {
            anyhow::bail!(
                "Refusing rollback: snapshot root `{}` is no longer a real directory",
                self.root_canon.display()
            );
        }

        // Pass 1: Read-only pre-validation across ALL entries before mutating any file.
        let mut validated_plan: Vec<(&PathBuf, &Option<Vec<u8>>, Vec<std::ffi::OsString>, bool)> =
            Vec::with_capacity(self.files.len());
        for (path, maybe_bytes) in &self.files {
            let rel = path.strip_prefix(&self.root_canon).map_err(|_| {
                anyhow::anyhow!(
                    "Refusing rollback for path `{}` outside snapshot root `{}`",
                    path.display(),
                    self.root_canon.display()
                )
            })?;
            let mut normal_parts = Vec::new();
            for comp in rel.components() {
                match comp {
                    Component::Normal(seg) if !seg.is_empty() => {
                        normal_parts.push(seg.to_os_string());
                    }
                    _ => {
                        anyhow::bail!(
                            "Refusing rollback for non-canonical relative path `{}`",
                            path.display()
                        );
                    }
                }
            }
            if normal_parts.is_empty() {
                anyhow::bail!(
                    "Refusing rollback targeting snapshot root `{}`",
                    self.root_canon.display()
                );
            }

            let mut cur = self.root_canon.clone();
            let mut ancestor_missing = false;
            for seg in &normal_parts[..normal_parts.len() - 1] {
                cur.push(seg);
                match std::fs::symlink_metadata(&cur) {
                    Ok(meta) => {
                        if meta.file_type().is_symlink() {
                            anyhow::bail!(
                                "Refusing rollback through symlink ancestor `{}`",
                                cur.display()
                            );
                        }
                        if !meta.file_type().is_dir() {
                            anyhow::bail!(
                                "Refusing rollback through non-directory ancestor `{}`",
                                cur.display()
                            );
                        }
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                        ancestor_missing = true;
                        break;
                    }
                    Err(e) => return Err(e.into()),
                }
            }

            if !ancestor_missing {
                match std::fs::symlink_metadata(path) {
                    Ok(meta) => {
                        if meta.file_type().is_symlink() {
                            anyhow::bail!(
                                "Refusing rollback on symlink target `{}`",
                                path.display()
                            );
                        }
                        if !meta.file_type().is_file() {
                            anyhow::bail!(
                                "Refusing rollback on non-regular-file target `{}`",
                                path.display()
                            );
                        }
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                    Err(e) => return Err(e.into()),
                }
            }
            validated_plan.push((path, maybe_bytes, normal_parts, ancestor_missing));
        }

        // Pass 2: Execute writes/removals now that every entry has been pre-validated.
        let mut report = RollbackReport::default();
        for (path, maybe_bytes, normal_parts, ancestor_missing) in validated_plan {
            match maybe_bytes {
                Some(bytes) => {
                    let mut cur = self.root_canon.clone();
                    for seg in &normal_parts[..normal_parts.len() - 1] {
                        cur.push(seg);
                        match std::fs::symlink_metadata(&cur) {
                            Ok(meta) => {
                                if meta.file_type().is_symlink() {
                                    anyhow::bail!(
                                        "Refusing rollback through symlink ancestor `{}`",
                                        cur.display()
                                    );
                                }
                                if !meta.file_type().is_dir() {
                                    anyhow::bail!(
                                        "Refusing rollback through non-directory ancestor `{}`",
                                        cur.display()
                                    );
                                }
                            }
                            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                                std::fs::create_dir(&cur).with_context(|| {
                                    format!(
                                        "Failed creating rollback parent directory `{}`",
                                        cur.display()
                                    )
                                })?;
                                let created_meta = std::fs::symlink_metadata(&cur)?;
                                if created_meta.file_type().is_symlink()
                                    || !created_meta.file_type().is_dir()
                                {
                                    anyhow::bail!(
                                        "Rollback parent directory `{}` failed post-create symlink check",
                                        cur.display()
                                    );
                                }
                            }
                            Err(e) => return Err(e.into()),
                        }
                    }

                    match std::fs::symlink_metadata(path) {
                        Ok(meta) => {
                            if meta.file_type().is_symlink() {
                                anyhow::bail!(
                                    "Refusing rollback on symlink target `{}`",
                                    path.display()
                                );
                            }
                            if !meta.file_type().is_file() {
                                anyhow::bail!(
                                    "Refusing rollback on non-regular-file target `{}`",
                                    path.display()
                                );
                            }
                        }
                        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                        Err(e) => return Err(e.into()),
                    }
                    write_regular_file_nofollow(path, bytes)?;
                    report.restored_count += 1;
                    report.applied_paths.push(path.clone());
                }
                None => {
                    if ancestor_missing {
                        continue;
                    }
                    let mut cur = self.root_canon.clone();
                    let mut missing_now = false;
                    for seg in &normal_parts[..normal_parts.len() - 1] {
                        cur.push(seg);
                        match std::fs::symlink_metadata(&cur) {
                            Ok(meta) => {
                                if meta.file_type().is_symlink() {
                                    anyhow::bail!(
                                        "Refusing rollback removal through symlink ancestor `{}`",
                                        cur.display()
                                    );
                                }
                                if !meta.file_type().is_dir() {
                                    anyhow::bail!(
                                        "Refusing rollback removal through non-directory ancestor `{}`",
                                        cur.display()
                                    );
                                }
                            }
                            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                                missing_now = true;
                                break;
                            }
                            Err(e) => return Err(e.into()),
                        }
                    }
                    if missing_now {
                        continue;
                    }
                    match std::fs::symlink_metadata(path) {
                        Ok(meta) => {
                            if meta.file_type().is_symlink() {
                                anyhow::bail!(
                                    "Refusing rollback removal of symlink target `{}`",
                                    path.display()
                                );
                            }
                            if !meta.file_type().is_file() {
                                anyhow::bail!(
                                    "Refusing rollback removal of non-regular-file target `{}`",
                                    path.display()
                                );
                            }
                            if confirm_delete(path)? {
                                std::fs::remove_file(path).with_context(|| {
                                    format!("Failed to remove post-patch file `{}`", path.display())
                                })?;
                                report.restored_count += 1;
                                report.applied_paths.push(path.clone());
                            } else {
                                report
                                    .deferred_created_deletes
                                    .push((self.root_canon.clone(), path.clone()));
                            }
                        }
                        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                        Err(e) => return Err(e.into()),
                    }
                }
            }
        }
        Ok(report)
    }
}

/// Remove a wave-created file (`path`) strictly confined inside `root_canon` after verifying
/// that `root_canon`, every ancestor segment, and `path` itself are real non-symlink entries (`Z3(c)`).
pub fn remove_confined_wave_created_file(root_canon: &Path, path: &Path) -> Result<bool> {
    use std::path::Component;

    let root_meta = std::fs::symlink_metadata(root_canon).with_context(|| {
        format!(
            "Failed to inspect snapshot root `{}` during confirmed rollback removal",
            root_canon.display()
        )
    })?;
    if root_meta.file_type().is_symlink() || !root_meta.file_type().is_dir() {
        anyhow::bail!(
            "Refusing rollback removal: snapshot root `{}` is no longer a real directory",
            root_canon.display()
        );
    }

    let rel = path.strip_prefix(root_canon).map_err(|_| {
        anyhow::anyhow!(
            "Refusing rollback removal for path `{}` outside snapshot root `{}`",
            path.display(),
            root_canon.display()
        )
    })?;
    let mut normal_parts = Vec::new();
    for comp in rel.components() {
        match comp {
            Component::Normal(seg) if !seg.is_empty() => {
                normal_parts.push(seg.to_os_string());
            }
            _ => {
                anyhow::bail!(
                    "Refusing rollback removal for non-canonical relative path `{}`",
                    path.display()
                );
            }
        }
    }
    if normal_parts.is_empty() {
        anyhow::bail!(
            "Refusing rollback removal targeting snapshot root `{}`",
            root_canon.display()
        );
    }

    let mut cur = root_canon.to_path_buf();
    for seg in &normal_parts[..normal_parts.len() - 1] {
        cur.push(seg);
        match std::fs::symlink_metadata(&cur) {
            Ok(meta) => {
                if meta.file_type().is_symlink() {
                    anyhow::bail!(
                        "Refusing rollback removal through symlink ancestor `{}`",
                        cur.display()
                    );
                }
                if !meta.file_type().is_dir() {
                    anyhow::bail!(
                        "Refusing rollback removal through non-directory ancestor `{}`",
                        cur.display()
                    );
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(false),
            Err(e) => return Err(e.into()),
        }
    }

    match std::fs::symlink_metadata(path) {
        Ok(meta) => {
            if meta.file_type().is_symlink() {
                anyhow::bail!(
                    "Refusing rollback removal of symlink target `{}`",
                    path.display()
                );
            }
            if !meta.file_type().is_file() {
                anyhow::bail!(
                    "Refusing rollback removal of non-regular-file target `{}`",
                    path.display()
                );
            }
            std::fs::remove_file(path).with_context(|| {
                format!("Failed to remove post-patch file `{}`", path.display())
            })?;
            Ok(true)
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e.into()),
    }
}

/// Detect whether a candidate post-patch verification regressed relative to baseline.
pub fn detect_repair_regression(
    baseline: &RepairBaselineSnapshot,
    candidate_kind: Option<DeviceBuildFailureKind>,
    candidate_obs: Option<&VisualObservation>,
) -> Option<String> {
    let has_baseline = baseline.baseline_failure_kind.is_some()
        || baseline.baseline_defect_count.is_some()
        || baseline.baseline_similarity_pct.is_some();
    if !has_baseline {
        return None;
    }

    if let Some(kind) = candidate_kind {
        let introduced_compile_or_crash = has_baseline
            && matches!(
                kind,
                DeviceBuildFailureKind::CompileError | DeviceBuildFailureKind::RuntimeCrash
            )
            && !matches!(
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
        if let Some(base_defects) = baseline.baseline_defect_count {
            if obs.layout_defects.len() > base_defects {
                return Some(format!(
                    "regression_layout_defects_increased ({} -> {})",
                    base_defects,
                    obs.layout_defects.len()
                ));
            }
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

    if let Some(base_score) = baseline.baseline_failure_score {
        let candidate_score = if baseline.baseline_defect_count.is_none() {
            compute_failure_score(candidate_kind, None)
        } else {
            compute_failure_score(candidate_kind, candidate_obs)
        };
        if candidate_kind.is_some() && candidate_score > base_score + 0.5 {
            return Some(format!(
                "regression_failure_score_worsened ({:.2} -> {:.2})",
                base_score, candidate_score
            ));
        }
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
#[derive(Debug, Clone)]
pub struct CascadeOrchestrator {
    pub workspace_root: PathBuf,
    pub budget: RepairBudgetTracker,
    pub max_repair_attempts: usize,
    pub attempt_history: Vec<RepairAttemptOutcome>,
    pub current_stage: RepairCascadeStage,
    pub last_failure_strategy: Option<RepairStrategy>,
    pub last_failure_observation: Option<VisualObservation>,
    pub staged_baseline: Option<RepairBaselineSnapshot>,
    pub active_attempt: usize,
    /// True once `Repair` has been charged for the current repair edit wave (prior to
    /// verification), preventing double-charging across `begin_repair_patch` and
    /// `note_mutating_tool_call` or multi-file repair edits.
    pub repair_charged_for_active_wave: bool,
    /// Config-backed visual verification settings used to build [`CalibratedVisualJudge`]
    /// during post-patch evaluation (falls back cleanly to deterministic-only when disabled).
    pub visual_verification_config: VisualVerificationConfig,
}

/// Alias highlighting repair-loop usage (`formal/VerificationCreditGateBounds.lean`,
/// `src/agent/mod.rs`).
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
        let workspace_root = working_dir.into();
        let budget =
            RepairBudgetTracker::try_new(workspace_root.clone(), max_tool_calls, stage_budget)?;
        Ok(Self {
            workspace_root,
            budget,
            max_repair_attempts,
            attempt_history: Vec::new(),
            current_stage: RepairCascadeStage::Coding,
            last_failure_strategy: None,
            last_failure_observation: None,
            staged_baseline: None,
            active_attempt: 0,
            repair_charged_for_active_wave: false,
            visual_verification_config: VisualVerificationConfig::default(),
        })
    }

    /// Attach a config-backed [`VisualVerificationConfig`] for [`CalibratedVisualJudge`].
    pub fn with_visual_verification_config(mut self, config: VisualVerificationConfig) -> Self {
        self.visual_verification_config = config;
        self
    }

    /// Update the active [`VisualVerificationConfig`] for [`CalibratedVisualJudge`].
    pub fn set_visual_verification_config(&mut self, config: VisualVerificationConfig) {
        self.visual_verification_config = config;
    }

    /// Deterministic 0-token compiler-suggestion pre-pass applying `MachineApplicable`
    /// rustc suggestions from a parsed [`AnalysisReport`] inside `self.workspace_root`.
    pub fn try_zero_token_compile_repair_from_report(
        &self,
        report: &AnalysisReport,
    ) -> Result<RepairApplication> {
        let engine = DiagnosticRepairEngine::new();
        let fixes = engine.extract_machine_fixes(report);
        if fixes.is_empty() {
            return Ok(RepairApplication::default());
        }
        engine.apply_machine_fixes(&self.workspace_root, &fixes)
    }

    /// Run a bounded deterministic 0-token [`DiagnosticRepairEngine`] repair pre-pass for
    /// active [`DeviceBuildFailureKind::CompileError`] states using a caller-supplied
    /// compiler check closure (0 LLM tokens, 0 cloud egress).
    pub async fn run_zero_token_compile_repair_with_checker<F, Fut>(
        &mut self,
        max_rounds: usize,
        check: F,
    ) -> Result<Option<RepairLoopOutcome>>
    where
        F: FnMut() -> Fut,
        Fut: std::future::Future<Output = Result<AnalysisReport>>,
    {
        let is_compile_error = self
            .last_failure_strategy
            .as_ref()
            .is_some_and(|s| s.failure_kind == DeviceBuildFailureKind::CompileError);
        if !is_compile_error {
            return Ok(None);
        }
        let engine = DiagnosticRepairEngine::new();
        let outcome = engine
            .run_repair_loop(&self.workspace_root, max_rounds.clamp(1, 3), check)
            .await?;
        if outcome.stop == RepairStop::Compiles {
            self.last_failure_strategy = None;
            self.last_failure_observation = None;
            self.current_stage = RepairCascadeStage::Coding;
        }
        Ok(Some(outcome))
    }

    /// Run a bounded deterministic 0-token [`DiagnosticRepairEngine`] pre-pass via
    /// `cargo check --all-targets --message-format=json` when the current failure is a
    /// Rust [`DeviceBuildFailureKind::CompileError`] in a Cargo workspace.
    pub async fn run_zero_token_compile_repair_prepass(
        &mut self,
        max_rounds: usize,
    ) -> Result<Option<RepairLoopOutcome>> {
        if !self.workspace_root.join("Cargo.toml").is_file() {
            return Ok(None);
        }
        let diagnostics = DiagnosticsEngine::new(&self.workspace_root);
        self.run_zero_token_compile_repair_with_checker(max_rounds, || {
            diagnostics.run(AnalysisKind::Check)
        })
        .await
    }

    /// Update the active workspace root (e.g. when the agent switches worktrees or
    /// working directories).
    pub fn set_workspace_root(&mut self, new_root: impl Into<PathBuf>) {
        let new_root = new_root.into();
        if self.workspace_root != new_root {
            self.workspace_root = new_root.clone();
            self.budget.workflow_ctx.working_dir = new_root;
        }
    }

    /// Record a live tool execution against `stage`, updating `current_stage` and enforcing
    /// both per-stage and global tool-call caps (`BudgetSemanticsBounds` `B3`).
    pub fn record_stage_tool_call(
        &mut self,
        stage: RepairCascadeStage,
    ) -> Result<u64, RepairBudgetError> {
        self.current_stage = stage;
        self.budget.try_reserve_stage_call(stage.to_cascade_stage())
    }

    /// Classify a device/build/visual failure and stage the resulting [`RepairStrategy`]
    /// on this live repair loop (`current_stage = RepairCascadeStage::Repair` when failing).
    pub fn classify_failure(
        &mut self,
        input: &FailureClassificationInput<'_>,
    ) -> Option<RepairStrategy> {
        match classify_device_or_build_failure(input) {
            Some(strategy) => {
                self.current_stage = RepairCascadeStage::Repair;
                self.last_failure_strategy = Some(strategy.clone());
                self.last_failure_observation = input.observation.cloned();
                Some(strategy)
            }
            None => {
                self.last_failure_strategy = None;
                self.last_failure_observation = None;
                None
            }
        }
    }

    /// Capture and stage a workspace-confined [`RepairBaselineSnapshot`] prior to applying
    /// a surgical repair patch. If a baseline is already staged for the active edit wave,
    /// merges any not-yet-snapshotted `target_paths` into it without double-charging `Repair`.
    pub fn begin_repair_patch(
        &mut self,
        target_paths: &[PathBuf],
        baseline_mutation_seq: usize,
        baseline_obs: Option<&VisualObservation>,
    ) -> Result<RepairBaselineSnapshot> {
        if self.staged_baseline.is_some() {
            let _ = self.extend_staged_repair_patch(target_paths)?;
            return Ok(self
                .staged_baseline
                .clone()
                .expect("staged_baseline present"));
        }
        let next_attempt = self.attempt_history.len() + 1;
        if let Err(err) = self.ensure_attempt_slot_available(next_attempt) {
            anyhow::bail!("{err}");
        }
        if !self.repair_charged_for_active_wave {
            let _ = self
                .record_stage_tool_call(RepairCascadeStage::Repair)
                .map_err(|e| anyhow::anyhow!("{e}"))?;
            self.repair_charged_for_active_wave = true;
        } else {
            self.current_stage = RepairCascadeStage::Repair;
        }
        let baseline_kind = self.last_failure_strategy.as_ref().map(|s| s.failure_kind);
        let effective_obs = baseline_obs.or(self.last_failure_observation.as_ref());
        let snapshot = RepairBaselineSnapshot::capture(
            &self.workspace_root,
            target_paths,
            baseline_mutation_seq,
            baseline_kind,
            effective_obs,
        )?;
        self.active_attempt = next_attempt;
        self.staged_baseline = Some(snapshot.clone());
        Ok(snapshot)
    }

    /// Merge any not-yet-snapshotted target files into the active `staged_baseline`
    /// during a multi-file repair wave (`W4`), without charging a second `Repair` call.
    pub fn extend_staged_repair_patch(&mut self, target_paths: &[PathBuf]) -> Result<usize> {
        let root = self.workspace_root.clone();
        let Some(ref mut snap) = self.staged_baseline else {
            return Ok(0);
        };
        snap.merge_additional_targets(&root, target_paths)
    }

    /// Evaluate post-patch build/device/visual evidence, automatically rolling back any
    /// staged [`RepairBaselineSnapshot`] on regression (and ONLY on regression when budget
    /// is exhausted, `Z3(a)`).
    pub fn evaluate_post_patch(
        &mut self,
        receipt: Option<&DeviceToolReceipt>,
        candidate_obs: Option<&VisualObservation>,
        verdict_override: Option<&CalibratedVisualVerdict>,
        compile_output: &str,
        exit_code: Option<i64>,
        timed_out: bool,
    ) -> Result<RepairAttemptOutcome> {
        self.evaluate_post_patch_with_delete_policy(
            receipt,
            candidate_obs,
            verdict_override,
            compile_output,
            exit_code,
            timed_out,
            |_| Ok(true),
        )
        .map(|(outcome, _)| outcome)
    }

    /// Evaluate post-patch build/device/visual evidence with an explicit `confirm_delete`
    /// policy for wave-created files (`Z3(a)` + `Z3(c)`).
    #[allow(clippy::too_many_arguments)]
    pub fn evaluate_post_patch_with_delete_policy<F>(
        &mut self,
        receipt: Option<&DeviceToolReceipt>,
        candidate_obs: Option<&VisualObservation>,
        verdict_override: Option<&CalibratedVisualVerdict>,
        compile_output: &str,
        exit_code: Option<i64>,
        timed_out: bool,
        mut confirm_delete: F,
    ) -> Result<(RepairAttemptOutcome, RollbackReport)>
    where
        F: FnMut(&Path) -> Result<bool>,
    {
        self.repair_charged_for_active_wave = false;
        let staged = self.staged_baseline.take();
        let attempt = if self.active_attempt > 0 {
            self.active_attempt
        } else {
            self.attempt_history.len() + 1
        };
        self.active_attempt = 0;

        // Z3(a): Evaluate the receipt/evidence in hand FIRST before honoring budget-exhaustion
        // rollback so a passing or non-regressing patch is never falsely reverted on disk.
        let judge = CalibratedVisualJudge::from_config(&self.visual_verification_config);
        let grounded_verdict = match (receipt, candidate_obs) {
            (Some(r), Some(o)) => Some(evaluate_receipt_and_observation(r, o, &judge)),
            _ => None,
        };
        let visual_verdict = match (verdict_override, &grounded_verdict, candidate_obs) {
            (Some(v), _, _) => Some(v.clone()),
            (None, Some(gv), _) => Some(gv.verdict.clone()),
            (None, None, Some(o)) => Some(judge.evaluate_observation(o, None)),
            (None, None, None) => None,
        };
        let failure_strategy = classify_device_or_build_failure(&FailureClassificationInput {
            output: compile_output,
            exit_code,
            timed_out,
            receipt,
            observation: candidate_obs,
            verdict: visual_verdict.as_ref(),
            agent_failure_kind: None,
        });
        let candidate_kind = failure_strategy.as_ref().map(|s| s.failure_kind);

        let calls_used = match self
            .ensure_attempt_slot_available(attempt)
            .and_then(|()| self.record_stage_tool_call(RepairCascadeStage::Verify))
        {
            Ok(total) => total,
            Err(err) => {
                let report = match staged.as_ref() {
                    Some(snap)
                        if failure_strategy.is_some()
                            && detect_repair_regression(snap, candidate_kind, candidate_obs)
                                .is_some() =>
                    {
                        snap.rollback_with_delete_policy(&mut confirm_delete)?
                    }
                    _ => RollbackReport::default(),
                };
                let outcome = RepairAttemptOutcome::BudgetExhausted {
                    attempt,
                    reason: err.to_string(),
                    calls_used: self.budget.total_used(),
                };
                self.attempt_history.push(outcome.clone());
                return Ok((outcome, report));
            }
        };

        let verifier = VerifierStepOutput {
            grounded_verdict,
            visual_verdict,
            failure_strategy,
            calls_used,
        };

        if let Some(snapshot) = staged {
            let (outcome, report) = self.settle_attempt_with_delete_policy(
                attempt,
                &snapshot,
                &verifier,
                receipt,
                candidate_obs,
                confirm_delete,
            )?;
            match &outcome {
                RepairAttemptOutcome::VerifiedFixed { .. } => {
                    self.last_failure_strategy = None;
                    self.last_failure_observation = None;
                    self.current_stage = RepairCascadeStage::Coding;
                }
                RepairAttemptOutcome::StillFailing { strategy, .. } => {
                    self.last_failure_strategy = Some(strategy.clone());
                    self.last_failure_observation = candidate_obs.cloned();
                    self.current_stage = RepairCascadeStage::Repair;
                }
                RepairAttemptOutcome::RolledBackOnRegression { .. } => {
                    self.current_stage = RepairCascadeStage::Repair;
                }
                RepairAttemptOutcome::BudgetExhausted { .. }
                | RepairAttemptOutcome::Escalated { .. } => {}
            }
            return Ok((outcome, report));
        }

        if let Some(strategy) = verifier.failure_strategy {
            self.last_failure_strategy = Some(strategy.clone());
            self.last_failure_observation = candidate_obs.cloned();
            self.current_stage = RepairCascadeStage::Repair;
            return Ok((
                RepairAttemptOutcome::StillFailing {
                    attempt,
                    strategy,
                    calls_used,
                },
                RollbackReport::default(),
            ));
        }

        self.last_failure_strategy = None;
        self.last_failure_observation = None;
        self.current_stage = RepairCascadeStage::Coding;
        Ok((
            RepairAttemptOutcome::VerifiedFixed {
                attempt,
                verdict: verifier.visual_verdict.map(Box::new),
                receipt: receipt.cloned().map(Box::new),
                calls_used,
            },
            RollbackReport::default(),
        ))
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
        self.settle_attempt_with_delete_policy(
            attempt,
            snapshot,
            verifier,
            receipt,
            candidate_obs,
            |_| Ok(true),
        )
        .map(|(outcome, _)| outcome)
    }

    /// Record a regression-checked attempt outcome using an explicit `confirm_delete`
    /// policy for wave-created files (`Z3(c)`).
    pub fn settle_attempt_with_delete_policy<F>(
        &mut self,
        attempt: usize,
        snapshot: &RepairBaselineSnapshot,
        verifier: &VerifierStepOutput,
        receipt: Option<&DeviceToolReceipt>,
        candidate_obs: Option<&VisualObservation>,
        confirm_delete: F,
    ) -> Result<(RepairAttemptOutcome, RollbackReport)>
    where
        F: FnMut(&Path) -> Result<bool>,
    {
        let candidate_kind = verifier.failure_strategy.as_ref().map(|s| s.failure_kind);
        if let Some(reason) = detect_repair_regression(snapshot, candidate_kind, candidate_obs) {
            let report = snapshot.rollback_with_delete_policy(confirm_delete)?;
            let outcome = RepairAttemptOutcome::RolledBackOnRegression {
                attempt,
                reason,
                restored_files: report.restored_count,
                calls_used: self.budget.total_used(),
            };
            self.attempt_history.push(outcome.clone());
            return Ok((outcome, report));
        }

        let cap = self.max_repair_attempts;
        if attempt == 0 || attempt > cap || self.attempt_history.len() >= cap {
            let outcome = RepairAttemptOutcome::BudgetExhausted {
                attempt,
                reason: format!("max repair attempts exhausted ({attempt} / {cap})"),
                calls_used: self.budget.total_used(),
            };
            self.attempt_history.push(outcome.clone());
            return Ok((outcome, RollbackReport::default()));
        }

        if let Some(ref strategy) = verifier.failure_strategy {
            let outcome = RepairAttemptOutcome::StillFailing {
                attempt,
                strategy: strategy.clone(),
                calls_used: self.budget.total_used(),
            };
            self.attempt_history.push(outcome.clone());
            return Ok((outcome, RollbackReport::default()));
        }

        let outcome = RepairAttemptOutcome::VerifiedFixed {
            attempt,
            verdict: verifier.visual_verdict.clone().map(Box::new),
            receipt: receipt.cloned().map(Box::new),
            calls_used: self.budget.total_used(),
        };
        self.attempt_history.push(outcome.clone());
        Ok((outcome, RollbackReport::default()))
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

    #[test]
    fn snapshot_capture_and_rollback_reject_outside_root_traversal_and_symlinks() {
        let dir = tempfile::tempdir().unwrap();
        let outside_dir = tempfile::tempdir().unwrap();
        let outside_secret = outside_dir.path().join("outside_secret.txt");
        std::fs::write(&outside_secret, "do_not_touch\n").unwrap();

        std::fs::create_dir_all(dir.path().join("src")).unwrap();
        let inside_file = dir.path().join("src/ui.rs");
        std::fs::write(&inside_file, "pub fn ok() -> u32 { 44 }\n").unwrap();

        // 1. Absolute path outside workspace root (`/etc/passwd` and sibling tempdir) must fail closed.
        assert!(
            RepairBaselineSnapshot::capture(
                dir.path(),
                &[PathBuf::from("/etc/passwd")],
                1,
                None,
                None,
            )
            .is_err(),
            "`/etc/passwd` outside snapshot root must be rejected"
        );
        assert!(
            RepairBaselineSnapshot::capture(
                dir.path(),
                std::slice::from_ref(&outside_secret),
                1,
                None,
                None,
            )
            .is_err(),
            "absolute path in sibling directory must be rejected"
        );

        // 2. Relative `..` traversal (`../escape.rs` and `src/../../escape.rs`) and `.` root must fail closed.
        for bad_rel in ["../escape.rs", "src/../../escape.rs", ".", ""] {
            assert!(
                RepairBaselineSnapshot::capture(
                    dir.path(),
                    &[PathBuf::from(bad_rel)],
                    1,
                    None,
                    None,
                )
                .is_err(),
                "disallowed relative target `{bad_rel}` must be rejected"
            );
        }

        // 3. Valid in-root relative and canonical/raw absolute paths succeed.
        let valid_abs_snap = RepairBaselineSnapshot::capture(
            dir.path(),
            std::slice::from_ref(&inside_file),
            1,
            None,
            None,
        )
        .expect("confined in-workspace absolute target must succeed");
        assert_eq!(valid_abs_snap.files.len(), 1);

        // 4. Symlink target file and symlink ancestor directory must fail closed in both capture() and rollback().
        #[cfg(unix)]
        {
            use std::os::unix::fs::symlink;

            let symlink_target = dir.path().join("src/evil_link.rs");
            symlink(&outside_secret, &symlink_target).unwrap();
            assert!(
                RepairBaselineSnapshot::capture(
                    dir.path(),
                    &[PathBuf::from("src/evil_link.rs")],
                    1,
                    None,
                    None,
                )
                .is_err(),
                "symlink target file must be rejected fail-closed by capture()"
            );

            let symlink_dir = dir.path().join("linked_dir");
            symlink(outside_dir.path(), &symlink_dir).unwrap();
            assert!(
                RepairBaselineSnapshot::capture(
                    dir.path(),
                    &[PathBuf::from("linked_dir/outside_secret.txt")],
                    1,
                    None,
                    None,
                )
                .is_err(),
                "symlink ancestor directory must be rejected fail-closed by capture()"
            );

            // Capture legitimate baseline for an existing file + a non-existent file, then swap in
            // symlinks before rollback() and verify rollback() refuses to write or unlink symlinks!
            let new_slot = dir.path().join("src/post_patch_new.rs");
            let snap = RepairBaselineSnapshot::capture(
                dir.path(),
                &[
                    PathBuf::from("src/ui.rs"),
                    PathBuf::from("src/post_patch_new.rs"),
                ],
                1,
                None,
                None,
            )
            .unwrap();

            // Case A: post-capture replacement of existing file by a symlink -> rollback() rejects!
            std::fs::remove_file(&inside_file).unwrap();
            symlink(&outside_secret, &inside_file).unwrap();
            assert!(
                snap.rollback().is_err(),
                "rollback() must refuse overwriting a post-capture symlink target"
            );
            assert_eq!(
                std::fs::read_to_string(&outside_secret).unwrap(),
                "do_not_touch\n"
            );
            std::fs::remove_file(&inside_file).unwrap();
            std::fs::write(&inside_file, "pub fn ok() -> u32 { 99 }\n").unwrap();

            // Case B: post-capture creation of a symlink at a previously-absent path -> rollback() rejects!
            symlink(&outside_secret, &new_slot).unwrap();
            assert!(
                snap.rollback().is_err(),
                "rollback() must refuse unlinking a post-capture symlink at a newly created path"
            );
            assert!(std::fs::symlink_metadata(&new_slot)
                .unwrap()
                .file_type()
                .is_symlink());
            std::fs::remove_file(&new_slot).unwrap();

            // Clean rollback restores original file contents once symlinks are absent.
            assert_eq!(snap.rollback().unwrap(), 1);
            assert_eq!(
                std::fs::read_to_string(&inside_file).unwrap(),
                "pub fn ok() -> u32 { 44 }\n"
            );
            assert_eq!(
                std::fs::read_to_string(&outside_secret).unwrap(),
                "do_not_touch\n"
            );

            // Case C (P2 pre-validation atomicity): if a LATER-sorted entry (`z_evil.rs`) is swapped
            // with a symlink, `rollback()` must reject in Pass 1 BEFORE writing earlier-sorted `a_first.rs`!
            let first_file = dir.path().join("src/a_first.rs");
            std::fs::write(&first_file, "baseline_a\n").unwrap();
            let atomic_snap = RepairBaselineSnapshot::capture(
                dir.path(),
                &[
                    PathBuf::from("src/a_first.rs"),
                    PathBuf::from("src/z_evil.rs"),
                ],
                2,
                None,
                None,
            )
            .unwrap();
            std::fs::write(&first_file, "mutated_a\n").unwrap();
            let z_evil = dir.path().join("src/z_evil.rs");
            symlink(&outside_secret, &z_evil).unwrap();
            assert!(
                atomic_snap.rollback().is_err(),
                "pre-validation must reject symlink on z_evil.rs"
            );
            assert_eq!(
                std::fs::read_to_string(&first_file).unwrap(),
                "mutated_a\n",
                "Pass-1 pre-validation must abort before writing earlier-sorted entries"
            );
            std::fs::remove_file(&z_evil).unwrap();
            assert_eq!(atomic_snap.rollback().unwrap(), 1);
            assert_eq!(
                std::fs::read_to_string(&first_file).unwrap(),
                "baseline_a\n"
            );
        }
    }

    #[test]
    fn z3_budget_exhausted_preserves_passing_or_non_regressing_patch_and_rolls_back_only_on_regression(
    ) {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("src/ui.rs");
        std::fs::create_dir_all(target.parent().unwrap()).unwrap();
        let baseline_src = "pub fn touch_target_pt() -> u32 { 32 }\n";
        let fixed_src = "pub fn touch_target_pt() -> u32 { 48 }\n";
        std::fs::write(&target, baseline_src).unwrap();

        // 1. Passing post-patch receipt when Verify stage budget is exhausted (`verifier_max_calls = 1`,
        //    already used 1 call) MUST NOT revert the fixed file on disk (`Z3(a)`).
        let mut orch = CascadeOrchestrator::try_new(
            dir.path(),
            Some(10),
            StageBudget {
                router_max_calls: 4,
                builder_max_calls: 4,
                verifier_max_calls: 1,
                retrieval_max_tokens: 1024,
            },
            3,
        )
        .unwrap();
        let _ = orch
            .record_stage_tool_call(RepairCascadeStage::Verify)
            .unwrap();
        let _ = orch.classify_failure(&FailureClassificationInput {
            output: "dom_mismatch: touch target < 44pt",
            exit_code: Some(1),
            ..Default::default()
        });
        let _ = orch
            .begin_repair_patch(&[PathBuf::from("src/ui.rs")], 1, None)
            .unwrap();
        std::fs::write(&target, fixed_src).unwrap();

        let (pass_exhausted_outcome, pass_report) = orch
            .evaluate_post_patch_with_delete_policy(
                None,
                None,
                None,
                "test result: ok. 1 passed; 0 failed",
                Some(0),
                false,
                |_| Ok(true),
            )
            .unwrap();
        assert!(matches!(
            pass_exhausted_outcome,
            RepairAttemptOutcome::BudgetExhausted { .. }
        ));
        assert!(pass_report.applied_paths.is_empty());
        assert_eq!(
            std::fs::read_to_string(&target).unwrap(),
            fixed_src,
            "Z3(a): budget-exhausted evaluate_post_patch with passing receipt must NOT revert fixed file"
        );

        // 2. Non-regressing StillFailing receipt (same DomMismatch kind) when Verify budget is exhausted
        //    MUST ALSO preserve the edited file on disk (`Z3(a)`).
        let _ = orch.classify_failure(&FailureClassificationInput {
            output: "dom_mismatch: touch target < 44pt",
            exit_code: Some(1),
            ..Default::default()
        });
        let _ = orch
            .begin_repair_patch(&[PathBuf::from("src/ui.rs")], 2, None)
            .unwrap();
        let partial_src = "pub fn touch_target_pt() -> u32 { 40 }\n";
        std::fs::write(&target, partial_src).unwrap();
        let (non_reg_outcome, non_reg_report) = orch
            .evaluate_post_patch_with_delete_policy(
                None,
                None,
                None,
                "dom_mismatch: still 40pt < 44pt",
                Some(1),
                false,
                |_| Ok(true),
            )
            .unwrap();
        assert!(matches!(
            non_reg_outcome,
            RepairAttemptOutcome::BudgetExhausted { .. }
        ));
        assert!(non_reg_report.applied_paths.is_empty());
        assert_eq!(
            std::fs::read_to_string(&target).unwrap(),
            partial_src,
            "Z3(a): budget-exhausted evaluate_post_patch without regression must NOT revert file"
        );

        // 3. Regressing CompileError receipt when Verify budget is exhausted MUST revert on disk!
        let _ = orch.classify_failure(&FailureClassificationInput {
            output: "dom_mismatch: still 40pt < 44pt",
            exit_code: Some(1),
            ..Default::default()
        });
        let _ = orch
            .begin_repair_patch(&[PathBuf::from("src/ui.rs")], 3, None)
            .unwrap();
        std::fs::write(&target, "pub fn touch_target_pt() -> u32 { broken(\n").unwrap();
        let (reg_outcome, reg_report) = orch
            .evaluate_post_patch_with_delete_policy(
                None,
                None,
                None,
                "error[E0308]: mismatched types\ncould not compile `ui`",
                Some(101),
                false,
                |_| Ok(true),
            )
            .unwrap();
        assert!(matches!(
            reg_outcome,
            RepairAttemptOutcome::BudgetExhausted { .. }
        ));
        assert_eq!(reg_report.restored_count, 1);
        assert_eq!(reg_report.applied_paths.len(), 1);
        assert_eq!(
            std::fs::read_to_string(&target).unwrap(),
            partial_src,
            "Z3(a): budget-exhausted evaluate_post_patch WITH CompileError regression MUST revert"
        );
    }

    #[test]
    fn z3_unbaselined_observation_returns_still_failing_while_classified_observation_preserves_baseline(
    ) {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("src/App.tsx");
        std::fs::create_dir_all(target.parent().unwrap()).unwrap();
        std::fs::write(&target, "export const App = () => <button>v0</button>;\n").unwrap();

        let one_defect = vec![LayoutDefect {
            kind: LayoutDefectKind::UndersizedTouchTarget,
            severity: LayoutDefectSeverity::High,
            element_ids: vec!["btn".to_string()],
            measured_value: 28.0,
            threshold_value: 44.0,
            message: "touch target < 44pt".to_string(),
        }];
        let two_defects = vec![
            one_defect[0].clone(),
            LayoutDefect {
                kind: LayoutDefectKind::LowContrastText,
                severity: LayoutDefectSeverity::High,
                element_ids: vec!["btn".to_string()],
                measured_value: 2.1,
                threshold_value: 4.5,
                message: "contrast < 4.5".to_string(),
            },
        ];

        // 1. `baseline_obs = None` (e.g. text-only failure classification without visual observation):
        //    `baseline_defect_count` is `None`, so a candidate VisualObservation with layout_defects
        //    returns `StillFailing` (NOT `RolledBackOnRegression` against an invented `0`!).
        let mut orch =
            CascadeOrchestrator::try_new(dir.path(), Some(12), StageBudget::default(), 4).unwrap();
        let _ = orch.classify_failure(&FailureClassificationInput {
            output: "visual_drift: layout defect reported",
            exit_code: Some(1),
            observation: None,
            ..Default::default()
        });
        let snap_no_obs = orch
            .begin_repair_patch(&[PathBuf::from("src/App.tsx")], 1, None)
            .unwrap();
        assert_eq!(snap_no_obs.baseline_defect_count, None);
        assert_eq!(snap_no_obs.baseline_failure_score, Some(10.0));

        let edited_v1 = "export const App = () => <button>v1</button>;\n";
        std::fs::write(&target, edited_v1).unwrap();
        let cand_obs_1 = sample_observation(true, one_defect.clone(), Some(90.0));
        let out1 = orch
            .evaluate_post_patch(None, Some(&cand_obs_1), None, "", None, false)
            .unwrap();
        assert!(
            matches!(out1, RepairAttemptOutcome::StillFailing { .. }),
            "Z3(b): baseline_obs = None with candidate layout_defects must return StillFailing, got {out1:?}"
        );
        assert_eq!(
            std::fs::read_to_string(&target).unwrap(),
            edited_v1,
            "Z3(b): candidate edit must stay on disk when baseline_obs was None"
        );

        // 2. Now `orch.last_failure_observation` holds `cand_obs_1` (1 defect)!
        //    A subsequent `begin_repair_patch(..., None)` automatically inherits that 1-defect baseline,
        //    so worsening from 1 -> 2 defects DOES trigger `RolledBackOnRegression`!
        let snap_inherited = orch
            .begin_repair_patch(&[PathBuf::from("src/App.tsx")], 2, None)
            .unwrap();
        assert_eq!(snap_inherited.baseline_defect_count, Some(1));
        std::fs::write(
            &target,
            "export const App = () => <button>v2-worse</button>;\n",
        )
        .unwrap();
        let cand_obs_2 = sample_observation(true, two_defects, Some(88.0));
        let out2 = orch
            .evaluate_post_patch(None, Some(&cand_obs_2), None, "", None, false)
            .unwrap();
        assert!(
            matches!(out2, RepairAttemptOutcome::RolledBackOnRegression { .. }),
            "Z3(b): inherited visual baseline (1 defect -> 2 defects) must roll back on regression"
        );
        assert_eq!(std::fs::read_to_string(&target).unwrap(), edited_v1);
    }

    #[tokio::test]
    async fn zero_token_compile_repair_prepass_fixes_machine_applicable_compile_error() {
        use crate::evolve::diagnostics::{CompilerDiagnostic, DiagnosticSpan};

        let dir = tempfile::tempdir().unwrap();
        let src_dir = dir.path().join("src");
        std::fs::create_dir_all(&src_dir).unwrap();
        let lib_rs = src_dir.join("lib.rs");
        std::fs::write(&lib_rs, "pub fn answer() -> i32 { let x = 42; x }\n").unwrap();

        let mut orch =
            CascadeOrchestrator::try_new(dir.path(), Some(12), StageBudget::default(), 3).unwrap();
        let strategy = orch
            .classify_failure(&FailureClassificationInput {
                output: "error[E0384]: cannot assign twice to immutable variable `x`",
                exit_code: Some(101),
                ..Default::default()
            })
            .expect("compile error classified");
        assert_eq!(strategy.failure_kind, DeviceBuildFailureKind::CompileError);

        let mut round = 0usize;
        let outcome = orch
            .run_zero_token_compile_repair_with_checker(2, || {
                round += 1;
                let current_round = round;
                async move {
                    if current_round == 1 {
                        Ok(AnalysisReport {
                            kind: AnalysisKind::Check,
                            label: "Cargo check".to_string(),
                            command: vec!["cargo".to_string(), "check".to_string()],
                            success: false,
                            exit_code: Some(101),
                            duration_ms: 1,
                            diagnostics: vec![CompilerDiagnostic {
                                level: "error".to_string(),
                                code: Some("E0384".to_string()),
                                message: "cannot assign twice to immutable variable".to_string(),
                                rendered: None,
                                spans: vec![],
                                children: vec![CompilerDiagnostic {
                                    level: "help".to_string(),
                                    code: None,
                                    message: "consider making this binding mutable".to_string(),
                                    rendered: None,
                                    spans: vec![DiagnosticSpan {
                                        file: "src/lib.rs".to_string(),
                                        line_start: 1,
                                        line_end: 1,
                                        column_start: 30,
                                        column_end: 31,
                                        is_primary: true,
                                        label: None,
                                        byte_start: Some(29),
                                        byte_end: Some(30),
                                        suggested_replacement: Some("mut x".to_string()),
                                        suggestion_applicability: Some(
                                            "MachineApplicable".to_string(),
                                        ),
                                    }],
                                    children: vec![],
                                }],
                            }],
                            errors: 1,
                            warnings: 0,
                            stdout_tail: String::new(),
                            stderr_tail: String::new(),
                            evidence_complete: true,
                        })
                    } else {
                        Ok(AnalysisReport {
                            kind: AnalysisKind::Check,
                            label: "Cargo check".to_string(),
                            command: vec!["cargo".to_string(), "check".to_string()],
                            success: true,
                            exit_code: Some(0),
                            duration_ms: 1,
                            diagnostics: vec![],
                            errors: 0,
                            warnings: 0,
                            stdout_tail: String::new(),
                            stderr_tail: String::new(),
                            evidence_complete: true,
                        })
                    }
                }
            })
            .await
            .unwrap()
            .expect("compile repair pre-pass must run for CompileError");

        assert_eq!(outcome.stop, RepairStop::Compiles);
        assert_eq!(outcome.fixes_applied, 1);
        assert_eq!(
            std::fs::read_to_string(&lib_rs).unwrap(),
            "pub fn answer() -> i32 { let mut x = 42; x }\n"
        );
        assert!(orch.last_failure_strategy.is_none());
        assert_eq!(orch.current_stage, RepairCascadeStage::Coding);
    }

    #[test]
    fn evaluate_post_patch_uses_config_backed_calibrated_visual_judge() {
        let dir = tempfile::tempdir().unwrap();
        let mut orch =
            CascadeOrchestrator::try_new(dir.path(), Some(12), StageBudget::default(), 3)
                .unwrap()
                .with_visual_verification_config(VisualVerificationConfig {
                    enabled: true,
                    endpoint: "http://127.0.0.1:1/v1".to_string(),
                    model: "qwen2-vl-7b".to_string(),
                    timeout_secs: 1,
                    confidence_threshold: 0.70,
                });
        let obs = sample_observation(true, Vec::new(), Some(99.0));
        // Without a VLM verdict override, an enabled VLM judge MUST fail closed to Unverified
        // (and thus classify StillFailing) instead of silently passing via deterministic_only()!
        let outcome = orch
            .evaluate_post_patch(None, Some(&obs), None, "", Some(0), false)
            .unwrap();
        assert!(
            matches!(outcome, RepairAttemptOutcome::StillFailing { .. }),
            "enabled VLM config without VLM verdict must fail closed, got {outcome:?}"
        );
    }
}
