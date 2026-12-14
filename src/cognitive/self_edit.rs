//! Self-Edit Orchestration
//!
//! Enables the agent to analyze its own codebase, identify improvement targets,
//! and safely apply edits with verification and rollback.

use anyhow::{anyhow, Context, Result};
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::time::{SystemTime, UNIX_EPOCH};

use super::metrics::{MetricsStore, PerformanceSnapshot};
use crate::cognitive::compilation_manager::CompilationSandbox;

/// Source of an improvement target
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Hash)]
pub enum ImprovementSource {
    /// Detected code smell
    CodeSmell,
    /// Recurring error pattern
    ErrorPattern,
    /// Metrics regression
    MetricsRegression,
    /// Technical debt scan
    TechDebt,
    /// LLM reflection during execution
    LLMReflection,
}

/// Category of improvement
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Hash)]
pub enum ImprovementCategory {
    PromptTemplate,
    ToolPipeline,
    ErrorHandling,
    VerificationLogic,
    ContextManagement,
    CodeQuality,
    NewCapability,
}

impl std::fmt::Display for ImprovementCategory {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::PromptTemplate => write!(f, "prompt_template"),
            Self::ToolPipeline => write!(f, "tool_pipeline"),
            Self::ErrorHandling => write!(f, "error_handling"),
            Self::VerificationLogic => write!(f, "verification_logic"),
            Self::ContextManagement => write!(f, "context_management"),
            Self::CodeQuality => write!(f, "code_quality"),
            Self::NewCapability => write!(f, "new_capability"),
        }
    }
}

/// Status of an improvement target
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub enum ImprovementStatus {
    Proposed,
    Approved,
    InProgress,
    Verified,
    RolledBack,
    Failed,
}

/// An identified improvement target
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ImprovementTarget {
    pub id: String,
    pub category: ImprovementCategory,
    /// Priority = impact * confidence
    pub priority: f64,
    pub impact: f64,
    pub confidence: f64,
    pub file: Option<String>,
    pub description: String,
    pub rationale: String,
    pub source: ImprovementSource,
    pub status: ImprovementStatus,
    pub created_at: u64,
}

impl ImprovementTarget {
    pub fn new(
        category: ImprovementCategory,
        description: impl Into<String>,
        rationale: impl Into<String>,
        source: ImprovementSource,
    ) -> Self {
        let id = format!(
            "imp-{}",
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis()
        );
        Self {
            id,
            category,
            priority: 0.0,
            impact: 0.5,
            confidence: 0.5,
            file: None,
            description: description.into(),
            rationale: rationale.into(),
            source,
            status: ImprovementStatus::Proposed,
            created_at: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs(),
        }
    }

    pub fn with_file(mut self, file: impl Into<String>) -> Self {
        self.file = Some(file.into());
        self
    }

    pub fn with_scores(mut self, impact: f64, confidence: f64) -> Self {
        self.impact = impact.clamp(0.0, 1.0);
        self.confidence = confidence.clamp(0.0, 1.0);
        self.priority = self.impact * self.confidence;
        self
    }
}

/// Status of an improvement proposal attempt
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum ProposalStatus {
    /// Proposal was skipped before evaluation (e.g. trivial comment-only diff, no-op)
    SkippedTrivial,
    /// Compilation or local test verification failed in sandbox
    #[default]
    VerificationFailed,
    /// Proposal was evaluated on benchmark suite and succeeded
    EvaluatedSuccess,
    /// Proposal was evaluated on benchmark suite and regressed, rolled back
    EvaluatedRegression,
}

/// Record of a completed improvement attempt
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ImprovementRecord {
    pub target_id: String,
    pub category: ImprovementCategory,
    pub description: String,
    pub before_metrics: Option<PerformanceSnapshot>,
    pub after_metrics: Option<PerformanceSnapshot>,
    pub git_commits: Vec<String>,
    pub verified: bool,
    pub rolled_back: bool,
    pub effectiveness_score: f64,
    pub completed_at: u64,
    #[serde(default)]
    pub status: ProposalStatus,
}

/// Result of applying a concrete self-edit mutation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppliedMutation {
    /// Relative project files edited in the sandbox.
    pub edited_files: Vec<String>,
    /// Human-readable summary of the applied mutation.
    pub summary: String,
}

/// Cooldown applied to a category that recently failed, measured on the wall
/// clock. See `SelfEditOrchestrator::recently_failed_categories`.
pub const FAILURE_COOLDOWN_SECS: u64 = 1800;

fn is_macos_system_root_symlink(path: &Path) -> bool {
    #[cfg(target_os = "macos")]
    {
        (path == Path::new("/var")
            && std::fs::read_link(path).ok().as_deref() == Some(Path::new("private/var")))
            || (path == Path::new("/tmp")
                && std::fs::read_link(path).ok().as_deref() == Some(Path::new("private/tmp")))
            || (path == Path::new("/etc")
                && std::fs::read_link(path).ok().as_deref() == Some(Path::new("private/etc")))
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = path;
        false
    }
}

fn check_history_parent_dir(path: &Path, create_missing: bool) -> Result<bool> {
    let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) else {
        return Ok(true);
    };
    let mut parent_exists = false;
    for (idx, anc) in parent.ancestors().enumerate() {
        if anc.as_os_str().is_empty() {
            break;
        }
        if is_macos_system_root_symlink(anc) {
            if idx == 0 && std::fs::metadata(anc).is_ok_and(|m| m.is_dir()) {
                parent_exists = true;
            }
            continue;
        }
        match std::fs::symlink_metadata(anc) {
            Ok(meta) => {
                if meta.file_type().is_symlink() || !meta.is_dir() {
                    anyhow::bail!(
                        "Refusing improvement history ancestor that is a symlink or non-directory: {}",
                        anc.display()
                    );
                }
                if idx == 0 {
                    parent_exists = true;
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => return Err(e.into()),
        }
    }
    if parent_exists {
        return Ok(true);
    }
    if !create_missing {
        return Ok(false);
    }
    std::fs::create_dir_all(parent)?;
    for anc in parent.ancestors() {
        if anc.as_os_str().is_empty() {
            break;
        }
        if is_macos_system_root_symlink(anc) {
            continue;
        }
        let meta = std::fs::symlink_metadata(anc)?;
        if meta.file_type().is_symlink() || !meta.is_dir() {
            anyhow::bail!(
                "Refusing improvement history ancestor that is a symlink or non-directory: {}",
                anc.display()
            );
        }
    }
    Ok(true)
}

fn default_fallback_metrics_path(project_root: &Path) -> PathBuf {
    #[cfg(test)]
    {
        project_root
            .join(".selfware")
            .join("metrics")
            .join("snapshots.jsonl")
    }
    #[cfg(not(test))]
    {
        let _ = project_root;
        dirs::data_local_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join("selfware")
            .join("metrics")
            .join("snapshots.jsonl")
    }
}

/// Orchestrates the self-improvement loop
pub struct SelfEditOrchestrator {
    /// History of improvement attempts
    history: Vec<ImprovementRecord>,
    /// Path to persisted history
    history_path: PathBuf,
    /// Project root
    project_root: PathBuf,
    /// Fallback global metrics path when project `.selfware/metrics.jsonl` has no snapshots
    fallback_metrics_path: PathBuf,
    /// Latched true when `history_path` failed to load for any reason other than genuine `NotFound`
    history_load_failed: bool,
    /// Diagnostic message when `history_load_failed` is true
    history_load_error: Option<String>,
}

impl SelfEditOrchestrator {
    pub fn new(project_root: PathBuf) -> Self {
        let history_path = dirs::data_local_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join("selfware")
            .join("improvements")
            .join("history.json");

        Self::with_history_path(project_root, history_path)
    }

    /// Create with a custom history path.
    ///
    /// Only genuine `ErrorKind::NotFound` (with clean non-symlink ancestors)
    /// starts empty (`history_load_failed() == false`). Any symlink,
    /// non-regular file, stat/read error, or corrupt JSON latches
    /// `history_load_failed() == true` so subsequent updates refuse to
    /// overwrite the unreadable/corrupt file on disk.
    pub fn with_history_path(project_root: PathBuf, history_path: PathBuf) -> Self {
        let fallback_metrics_path = default_fallback_metrics_path(&project_root);
        let (history, history_load_failed, history_load_error) = match Self::load_history(
            &history_path,
        ) {
            Ok(history) => (history, false, None),
            Err(err) => {
                let msg = err.to_string();
                tracing::warn!(
                        "Failed to load improvement history from {}: {}; latching load failure and refusing overwrites",
                        history_path.display(),
                        msg
                    );
                (Vec::new(), true, Some(msg))
            }
        };
        Self {
            history,
            history_path,
            project_root,
            fallback_metrics_path,
            history_load_failed,
            history_load_error,
        }
    }

    /// Override the fallback global metrics store path.
    pub fn with_fallback_metrics_path(mut self, fallback_metrics_path: PathBuf) -> Self {
        self.fallback_metrics_path = fallback_metrics_path;
        self
    }

    /// Whether the most recent load of `history_path` failed for a reason other
    /// than genuine `NotFound`.
    pub fn history_load_failed(&self) -> bool {
        self.history_load_failed
    }

    /// Diagnostic error message when `history_load_failed()` is true.
    pub fn history_load_error(&self) -> Option<&str> {
        self.history_load_error.as_deref()
    }

    /// Re-attempt loading persisted improvement history from `history_path`.
    /// Clears `history_load_failed` only when a valid load succeeds or the file
    /// is genuinely `NotFound`.
    pub fn reload_history(&mut self) -> Result<()> {
        match Self::load_history(&self.history_path) {
            Ok(loaded) => {
                self.history = loaded;
                self.history_load_failed = false;
                self.history_load_error = None;
                Ok(())
            }
            Err(err) => {
                self.history_load_failed = true;
                self.history_load_error = Some(err.to_string());
                Err(err)
            }
        }
    }

    /// Introspect past performance to identify systemic weaknesses.
    ///
    /// Propagates any non-`NotFound` error (corrupt/legacy JSONL, symlink,
    /// non-regular file, or permission/read error) from the project metrics
    /// store or the fallback global metrics store instead of falling through.
    pub fn introspect_performance(&self) -> Result<Vec<ImprovementTarget>> {
        let project_metrics = self.project_root.join(".selfware").join("metrics.jsonl");
        let mut snapshots = MetricsStore::with_path(project_metrics).trend(12)?;
        if snapshots.is_empty() {
            snapshots = MetricsStore::with_path(self.fallback_metrics_path.clone()).trend(12)?;
        }
        Ok(self.introspect_performance_from_snapshots(&snapshots))
    }

    fn introspect_performance_from_snapshots(
        &self,
        snapshots: &[PerformanceSnapshot],
    ) -> Vec<ImprovementTarget> {
        let mut targets = Vec::new();

        if snapshots.is_empty() {
            return targets;
        }

        let latest = snapshots.last().expect("checked non-empty");

        let recent_count = snapshots.len().min(5);
        let recent = &snapshots[snapshots.len() - recent_count..];
        let previous = if snapshots.len() > recent_count {
            let prev_count = recent_count.min(snapshots.len() - recent_count);
            Some(
                &snapshots
                    [snapshots.len() - recent_count - prev_count..snapshots.len() - recent_count],
            )
        } else {
            None
        };

        let avg = |set: &[PerformanceSnapshot], f: fn(&PerformanceSnapshot) -> f64| -> f64 {
            set.iter().map(f).sum::<f64>() / set.len() as f64
        };

        let recent_unrecovered = avg(recent, |s| s.unrecovered_errors_per_run);
        if recent_unrecovered >= 1.0 {
            targets.push(
                ImprovementTarget::new(
                    ImprovementCategory::CodeQuality,
                    format!(
                        "Reduce unrecovered errors (recent avg {:.2} per task)",
                        recent_unrecovered
                    ),
                    "Performance introspection detected repeated unrecovered errors across recent tasks.",
                    ImprovementSource::ErrorPattern,
                )
                .with_file("src/agent/execution.rs")
                .with_scores(0.9, 0.85),
            );
        }

        let recent_tool_calls = avg(recent, |s| s.avg_tool_calls);
        let prev_tool_calls = previous.map(|set| avg(set, |s| s.avg_tool_calls));
        if recent_tool_calls >= 14.0
            || prev_tool_calls.is_some_and(|prev| prev > 0.0 && recent_tool_calls / prev > 1.2)
        {
            let rationale = if let Some(prev) = prev_tool_calls {
                format!(
                    "Recent tool-call average {:.1} regressed from {:.1} (>20% increase).",
                    recent_tool_calls, prev
                )
            } else {
                format!(
                    "Recent tool-call average {:.1} exceeds efficiency threshold.",
                    recent_tool_calls
                )
            };
            targets.push(
                ImprovementTarget::new(
                    ImprovementCategory::ToolPipeline,
                    "Reduce tool-call churn by batching read/search operations",
                    rationale,
                    ImprovementSource::MetricsRegression,
                )
                .with_file("src/agent/execution.rs")
                .with_scores(0.8, 0.75),
            );
        }

        // Only runs whose verification RAN carry a first-verification rate;
        // with none measured there is no evidence either way, so no target.
        let measured_verify = |set: &[PerformanceSnapshot]| -> Option<f64> {
            PerformanceSnapshot::average(set).and_then(|a| a.first_verification_pass_rate)
        };
        let prev_verify = previous.and_then(measured_verify);
        if let Some(recent_verify) = measured_verify(recent).filter(|&recent_verify| {
            recent_verify <= 0.5 || prev_verify.is_some_and(|prev| recent_verify + 0.15 < prev)
        }) {
            let rationale = if let Some(prev) = prev_verify {
                format!(
                    "First-try verification dropped from {:.0}% to {:.0}%.",
                    prev * 100.0,
                    recent_verify * 100.0
                )
            } else {
                format!(
                    "First-try verification remains low at {:.0}%.",
                    recent_verify * 100.0
                )
            };
            targets.push(
                ImprovementTarget::new(
                    ImprovementCategory::VerificationLogic,
                    "Improve verification-first execution behavior",
                    rationale,
                    ImprovementSource::MetricsRegression,
                )
                .with_file("src/agent/mod.rs")
                .with_scores(0.85, 0.8),
            );
        }

        let recent_recovery = avg(recent, |s| s.error_recovery_rate);
        let recent_success = avg(recent, |s| s.task_success_rate);
        if recent_recovery <= 0.65 && (latest.task_success_rate < 0.9 || recent_success < 0.9) {
            targets.push(
                ImprovementTarget::new(
                    ImprovementCategory::ErrorHandling,
                    "Harden error recovery and retry strategy",
                    format!(
                        "Recovery rate {:.0}% is below target and success rate is {:.0}%.",
                        recent_recovery * 100.0,
                        recent_success.min(latest.task_success_rate) * 100.0
                    ),
                    ImprovementSource::MetricsRegression,
                )
                .with_file("src/agent/mod.rs")
                .with_scores(0.8, 0.7),
            );
        }

        targets
    }

    /// Checked self-analysis that fails closed (`Err`) whenever `history_path`
    /// latched a load failure or performance metrics introspection failed.
    pub fn try_analyze_self(&self) -> Result<Vec<ImprovementTarget>> {
        if crate::safety::killswitch::is_killswitch_active() {
            tracing::warn!("Killswitch active; skipping self analysis");
            return Ok(Vec::new());
        }

        if self.history_load_failed {
            anyhow::bail!(
                "Refusing self-analysis because improvement history {} failed to load: {}",
                self.history_path.display(),
                self.history_load_error
                    .as_deref()
                    .unwrap_or("history load failed")
            );
        }

        let mut targets = Vec::new();

        // Check for recurring error patterns in improvement history
        let failed_categories = self.try_recently_failed_categories(FAILURE_COOLDOWN_SECS)?;

        // Scan for common code quality improvements
        targets.extend(self.scan_code_quality());
        if self.project_root.join("src").exists() {
            targets.extend(self.introspect_performance()?);
        }

        // Filter out targets whose file does not exist in this project root
        targets.retain(|t| {
            t.file
                .as_ref()
                .is_none_or(|f| self.project_root.join(f).exists())
        });

        // Filter out targets in denied files
        targets.retain(|t| !self.is_denied(t));

        // Filter out recently-failed categories (cooldown)
        targets.retain(|t| !failed_categories.contains(&t.category));

        // Filter by minimum confidence
        targets.retain(|t| t.confidence > 0.5);

        // Sort by priority (descending)
        targets.sort_by(|a, b| {
            b.priority
                .partial_cmp(&a.priority)
                .unwrap_or(std::cmp::Ordering::Equal)
        });

        Ok(targets)
    }

    pub fn analyze_self(&self) -> Vec<ImprovementTarget> {
        match self.try_analyze_self() {
            Ok(targets) => targets,
            Err(err) => {
                tracing::warn!("Self-analysis aborted (fail-closed): {}", err);
                Vec::new()
            }
        }
    }

    /// Creates a compilation sandbox for the agent to safely apply changes
    pub fn create_sandbox(&self) -> Result<CompilationSandbox> {
        CompilationSandbox::new(&self.project_root)
    }

    /// Select the best target to work on
    pub fn select_target<'a>(
        &self,
        targets: &'a [ImprovementTarget],
    ) -> Option<&'a ImprovementTarget> {
        if crate::safety::killswitch::is_killswitch_active() {
            tracing::warn!("Killswitch active; blocking target selection");
            return None;
        }
        targets.iter().find(|target| self.supports_target(target))
    }

    /// Returns true when this target has a concrete mutation strategy.
    pub fn supports_target(&self, target: &ImprovementTarget) -> bool {
        if target.file.is_none() {
            return false;
        }
        match target.category {
            ImprovementCategory::CodeQuality => {
                target.description.contains("TODO") || target.description.contains("FIXME")
            }
            ImprovementCategory::PromptTemplate
            | ImprovementCategory::ToolPipeline
            | ImprovementCategory::ErrorHandling
            | ImprovementCategory::ContextManagement
            | ImprovementCategory::VerificationLogic
            | ImprovementCategory::NewCapability => false,
        }
    }

    /// Apply a supported mutation to the provided sandbox.
    pub fn apply_target_in_sandbox(
        &self,
        target: &ImprovementTarget,
        sandbox: &CompilationSandbox,
    ) -> Result<AppliedMutation> {
        if crate::safety::killswitch::is_killswitch_active() {
            return Err(anyhow!("Killswitch is active: mutation blocked in sandbox"));
        }
        if !self.supports_target(target) {
            return Err(anyhow!(
                "No concrete mutation strategy available for target '{}'",
                target.description
            ));
        }

        let file = target
            .file
            .as_ref()
            .ok_or_else(|| anyhow!("Target missing file path"))?;

        let file_path = Path::new(file);
        if file_path.is_absolute()
            || file_path
                .components()
                .any(|c| matches!(c, std::path::Component::ParentDir))
        {
            return Err(anyhow!(
                "Path traversal detected or absolute path not allowed: {}",
                file
            ));
        }

        if self.is_denied(target) {
            return Err(anyhow!("Target file is in deny list: {:?}", target.file));
        }

        let sandbox_root = sandbox
            .work_dir()
            .canonicalize()
            .context("Failed to canonicalize sandbox directory")?;

        let path = sandbox.work_dir().join(file_path);
        if !path.exists() {
            return Err(anyhow!("Target file '{}' does not exist in sandbox", file));
        }

        let canonical_path = path
            .canonicalize()
            .map_err(|e| anyhow!("Failed to canonicalize target file path '{}': {}", file, e))?;

        if !canonical_path.starts_with(&sandbox_root) {
            return Err(anyhow!("Target file '{}' escapes sandbox directory", file));
        }

        let original = crate::tools::file::read_to_string_capped(
            &canonical_path,
            crate::tools::file::MAX_SOURCE_READ_SIZE,
        )?;

        let (updated, summary) = match target.category {
            ImprovementCategory::CodeQuality => {
                let line_hint = parse_line_hint(&target.description);
                if let Some((rewritten, line_number)) =
                    rewrite_todo_fixme_marker(&original, line_hint)
                {
                    (
                        rewritten,
                        format!("Rewrote TODO/FIXME marker in {}:{}", file, line_number),
                    )
                } else {
                    return Err(anyhow!(
                        "Failed to locate mutable code quality pattern in {}",
                        file
                    ));
                }
            }
            _ => {
                return Err(anyhow!(
                    "Category {:?} requires generative agent synthesis",
                    target.category
                ));
            }
        };

        crate::session::checkpoint::write_bytes_atomically(
            &canonical_path,
            updated.as_bytes(),
            0o644,
        )?;

        Ok(AppliedMutation {
            edited_files: vec![file.clone()],
            summary,
        })
    }

    /// Build a task prompt for the agent to apply an improvement
    pub fn build_improvement_prompt(&self, target: &ImprovementTarget) -> String {
        let mut prompt = format!(
            "You are improving your own codebase. Apply the following improvement:\n\n\
             ## Target\n\
             - **Category**: {}\n\
             - **Description**: {}\n\
             - **Rationale**: {}\n",
            target.category, target.description, target.rationale
        );

        if let Some(ref file) = target.file {
            prompt.push_str(&format!("- **File**: {}\n", file));
        }

        prompt.push_str(
            "\n## Instructions\n\
             1. Read the relevant file(s)\n\
             2. Make the minimal change needed\n\
             3. Run `cargo fmt` and `cargo check` to verify formatting and compilation\n\
             4. Run `cargo clippy --all-targets -- -D warnings` to ensure zero lint warnings\n\
             5. Run `cargo test` on the affected module\n\
             6. If checks or tests fail, fix or revert the change\n\
             7. Summarize what you changed and why\n\n\
             IMPORTANT: Make only the change described above. Do not refactor unrelated code.",
        );

        prompt
    }

    /// Check if a target is in the deny list.
    ///
    /// Uses path canonicalization to catch symlink-based bypasses: the
    /// target file is resolved relative to `project_root` so that
    /// `../../safety/checker.rs` or a symlink pointing there is still
    /// caught.
    ///
    /// **Fail-closed**: if the target path exists on disk but
    /// canonicalization fails (e.g. broken symlink, permission error),
    /// the path is denied by default to prevent bypass.  Non-existent
    /// paths (common in tests and for proposed-but-not-yet-created files)
    /// fall through to substring matching.
    pub(crate) fn is_denied(&self, target: &ImprovementTarget) -> bool {
        if crate::safety::killswitch::is_killswitch_active() {
            return true;
        }

        if let Some(ref file) = target.file {
            let file_path = Path::new(file);

            // Path traversal or absolute paths outside root are denied
            if file_path.is_absolute()
                || file_path
                    .components()
                    .any(|c| matches!(c, std::path::Component::ParentDir))
            {
                return true;
            }

            let file_lower = file_path
                .to_string_lossy()
                .replace('\\', "/")
                .to_ascii_lowercase();
            if file_lower.contains(".admitted_ledger.json")
                || file_lower.contains(".selfware/skills")
                || file_lower.contains(".selfware/commands")
                || file_lower.contains(".selfware/skill-candidates")
                || file_lower.contains(".selfware/killswitch")
            {
                return true;
            }

            // Direct check against PROTECTED_PATHS (also testing with src/ prefix if omitted)
            if crate::evolution::is_protected(file_path)
                || crate::evolution::is_protected(&Path::new("src").join(file_path))
            {
                return true;
            }

            let raw_path = self.project_root.join(file);

            // Check the path anchored at `self.project_root` (not relative CWD)
            // against PROTECTED_PATHS, catching existing and dangling symlinks.
            if crate::evolution::is_protected(&raw_path) {
                return true;
            }

            // If project_root exists on disk, walk components under it via
            // `symlink_metadata` + canonicalized deepest existing ancestor + tail
            // so a non-existent file under a symlinked subdir (e.g.
            // `src/symlink_to_safety/new.rs` or `src/symlink_outside/new.rs`)
            // is denied fail-closed.
            match std::fs::symlink_metadata(&self.project_root) {
                Ok(_) => {
                    let Ok(canonical_root) = self.project_root.canonicalize() else {
                        return true;
                    };
                    let mut probe = self.project_root.clone();
                    let mut deepest_canon = canonical_root.clone();
                    let mut tail: Vec<std::ffi::OsString> = Vec::new();
                    let mut found_missing = false;

                    for comp in file_path.components() {
                        match comp {
                            std::path::Component::CurDir => continue,
                            std::path::Component::Normal(seg) => {
                                if found_missing {
                                    tail.push(seg.to_os_string());
                                    continue;
                                }
                                probe.push(seg);
                                match std::fs::symlink_metadata(&probe) {
                                    Ok(meta) => {
                                        if meta.file_type().is_symlink() {
                                            return true;
                                        }
                                        let Ok(canon_probe) = probe.canonicalize() else {
                                            return true;
                                        };
                                        if !canon_probe.starts_with(&canonical_root) {
                                            return true;
                                        }
                                        let rel_probe = canon_probe
                                            .strip_prefix(&canonical_root)
                                            .unwrap_or(&canon_probe);
                                        if crate::evolution::is_protected(rel_probe) {
                                            return true;
                                        }
                                        deepest_canon = canon_probe;
                                    }
                                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                                        found_missing = true;
                                        tail.push(seg.to_os_string());
                                    }
                                    Err(_) => return true,
                                }
                            }
                            _ => return true,
                        }
                    }

                    let mut resolved = deepest_canon;
                    for seg in tail {
                        resolved.push(seg);
                    }
                    if !resolved.starts_with(&canonical_root) {
                        return true;
                    }
                    let rel_resolved = resolved.strip_prefix(&canonical_root).unwrap_or(&resolved);
                    if crate::evolution::is_protected(rel_resolved) {
                        return true;
                    }
                }
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                    // Synthetic/non-existent project_root (e.g. pure lexical unit tests):
                    // lexical and anchored protected checks already ran above.
                }
                Err(_) => {
                    // Permission or other error inspecting project_root: fail closed.
                    return true;
                }
            }
        }
        false
    }

    /// Get categories with a recorded failure still inside the cooldown window.
    ///
    /// Age is measured from each record's `completed_at`, NOT from how many
    /// records exist. A record-count window can never age out its own blocker:
    /// an idle cycle (no eligible target, or a mutation the trivial gate
    /// discards) appends no record, so the window never advances and the failed
    /// category stays excluded — and since the history is persisted, that block
    /// survived restarts. Wall-clock age expires regardless of activity.
    ///
    /// The returned order is unspecified (callers use `contains`).
    /// Checked variant of `recently_failed_categories` returning `Err` when
    /// `history_load_failed` is latched.
    pub fn try_recently_failed_categories(
        &self,
        window_secs: u64,
    ) -> Result<Vec<ImprovementCategory>> {
        if self.history_load_failed {
            anyhow::bail!(
                "Refusing to evaluate category cooldowns because improvement history {} failed to load: {}",
                self.history_path.display(),
                self.history_load_error
                    .as_deref()
                    .unwrap_or("history load failed")
            );
        }
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        Ok(self
            .history
            .iter()
            .filter(|r| {
                if r.status == ProposalStatus::SkippedTrivial {
                    return false;
                }
                if !(r.rolled_back || r.effectiveness_score < 0.0) {
                    return false;
                }
                // An unknown timestamp (0 from an older history file) counts as
                // expired: expiring only means the category may be retried,
                // which is the safe direction for a cooldown.
                r.completed_at > 0 && now.saturating_sub(r.completed_at) <= window_secs
            })
            .map(|r| r.category.clone())
            .collect::<std::collections::HashSet<_>>()
            .into_iter()
            .collect())
    }

    #[cfg(test)]
    fn recently_failed_categories(&self, window_secs: u64) -> Vec<ImprovementCategory> {
        match self.try_recently_failed_categories(window_secs) {
            Ok(categories) => categories,
            Err(_) => {
                // Fail closed when history failed to load: treat every category
                // as blocked rather than skipping persisted cooldowns.
                vec![
                    ImprovementCategory::PromptTemplate,
                    ImprovementCategory::ToolPipeline,
                    ImprovementCategory::ErrorHandling,
                    ImprovementCategory::VerificationLogic,
                    ImprovementCategory::ContextManagement,
                    ImprovementCategory::CodeQuality,
                    ImprovementCategory::NewCapability,
                ]
            }
        }
    }

    /// Basic code quality scan (pattern-based, no AST)
    fn scan_code_quality(&self) -> Vec<ImprovementTarget> {
        let mut targets = Vec::new();
        let src_dir = self.project_root.join("src");

        if !src_dir.exists() {
            return targets;
        }

        // Scan for TODO/FIXME comments as improvement targets
        if let Ok(entries) = glob_rs_files(&src_dir) {
            for path in entries {
                if let Ok(content) = crate::tools::file::read_to_string_capped(
                    &path,
                    crate::tools::file::MAX_SOURCE_READ_SIZE,
                ) {
                    let rel_path = path
                        .strip_prefix(&self.project_root)
                        .unwrap_or(&path)
                        .to_string_lossy()
                        .to_string();

                    for (i, line) in content.lines().enumerate() {
                        let Some(comment_idx) = find_comment_start(line) else {
                            continue;
                        };
                        let comment = &line[comment_idx..];
                        if !comment.contains("TODO") && !comment.contains("FIXME") {
                            continue;
                        }
                        // A marker on a whole-line comment can only be rewritten
                        // as comment text, and `mutation_is_trivial` discards a
                        // comment-only diff before evaluation — proposing it
                        // spends a cycle to learn nothing, and the target stays
                        // eligible for the next cycle. Markers that share their
                        // line with code stay proposable, but their rewrite is
                        // comment-text-only too, so the same gate (now with
                        // inline-comment stripping) skips them as trivial before
                        // any paid suite runs. (`.rs` files only:
                        // `glob_rs_files`.)
                        if line_is_non_code(line, false, false) {
                            continue;
                        }
                        let desc = line.trim().to_string();
                        let target = ImprovementTarget::new(
                            ImprovementCategory::CodeQuality,
                            format!("Address TODO at {}:{}: {}", rel_path, i + 1, desc),
                            "TODO/FIXME markers indicate known issues or missing features",
                            ImprovementSource::TechDebt,
                        )
                        .with_file(rel_path.clone())
                        .with_scores(0.3, 0.6);
                        targets.push(target);
                    }
                }
            }
        }

        targets
    }

    /// Record the result of an improvement attempt, refusing to mutate or
    /// overwrite `history_path` when a previous load failed.
    pub fn try_record_result(&mut self, record: ImprovementRecord) -> Result<()> {
        if self.history_load_failed {
            anyhow::bail!(
                "Refusing to record result and overwrite improvement history {} after failed load: {}",
                self.history_path.display(),
                self.history_load_error
                    .as_deref()
                    .unwrap_or("history load failed")
            );
        }
        self.history.push(record);
        if let Err(err) = self.save_history() {
            self.history.pop();
            return Err(err);
        }
        Ok(())
    }

    /// Record the result of an improvement attempt
    pub fn record_result(&mut self, record: ImprovementRecord) -> Result<()> {
        self.try_record_result(record)
    }

    /// Evaluate effectiveness of an improvement from before/after metrics
    pub fn evaluate(before: &PerformanceSnapshot, after: &PerformanceSnapshot) -> f64 {
        after.effectiveness_delta(before)
    }

    /// Get improvement history
    pub fn history(&self) -> &[ImprovementRecord] {
        &self.history
    }

    fn save_history(&self) -> Result<()> {
        if self.history_load_failed {
            anyhow::bail!(
                "Refusing to overwrite improvement history {} after failed load: {}",
                self.history_path.display(),
                self.history_load_error
                    .as_deref()
                    .unwrap_or("history load failed")
            );
        }
        check_history_parent_dir(&self.history_path, true)?;
        match std::fs::symlink_metadata(&self.history_path) {
            Ok(meta) if meta.file_type().is_symlink() || !meta.is_file() => {
                anyhow::bail!(
                    "Refusing to overwrite symlink or non-regular improvement history {}",
                    self.history_path.display()
                );
            }
            Ok(_) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e.into()),
        }
        let content = serde_json::to_string_pretty(&self.history)?;
        crate::session::checkpoint::write_bytes_atomically(
            &self.history_path,
            content.as_bytes(),
            0o600,
        )?;
        Ok(())
    }

    fn load_history(path: &Path) -> Result<Vec<ImprovementRecord>> {
        if !check_history_parent_dir(path, false)? {
            return Ok(Vec::new());
        }
        match std::fs::symlink_metadata(path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return Ok(Vec::new());
            }
            Err(e) => return Err(e.into()),
            Ok(meta) => {
                if meta.file_type().is_symlink() || !meta.is_file() {
                    anyhow::bail!(
                        "Refusing to load symlink or non-regular improvement history {}",
                        path.display()
                    );
                }
            }
        }
        let content = crate::tools::file::read_to_string_capped(
            path,
            crate::tools::file::MAX_SOURCE_READ_SIZE,
        )?;
        let history: Vec<ImprovementRecord> = serde_json::from_str(&content)?;
        Ok(history)
    }
}

/// Recursively collect .rs files from a directory
fn glob_rs_files(dir: &Path) -> Result<Vec<PathBuf>> {
    let mut results = Vec::new();
    if !dir.is_dir() {
        return Ok(results);
    }
    for entry in walkdir::WalkDir::new(dir)
        .follow_links(false)
        .into_iter()
        .filter_entry(crate::evolve::graph::retain_repository_entry)
    {
        let entry = entry?;
        if entry.file_type().is_file()
            && !entry.path_is_symlink()
            && entry.path().extension().is_some_and(|ext| ext == "rs")
        {
            results.push(entry.into_path());
        }
    }
    Ok(results)
}

/// True when `line` contributes no code: blank, or a whole-line comment under
/// the given stripping rules (`strip_hash` for `#`-comment formats,
/// `strip_asterisk` for `*`-prefixed block-comment bodies — neither applies to
/// Rust, where `#` opens an attribute and `*` dereferences).
///
/// The single source of truth behind both `rsi_orchestrator::code_lines` (the
/// trivial-diff gate) and `scan_code_quality`. An inline trailing comment does
/// NOT make a line non-code, so `42 // TODO: x` is proposable — but its marker
/// rewrite is comment-text-only, which the gate's inline stripping classifies
/// as trivial before any paid suite runs.
pub(crate) fn line_is_non_code(line: &str, strip_hash: bool, strip_asterisk: bool) -> bool {
    let line = line.trim();
    line.is_empty()
        || line.starts_with("//")
        || (strip_hash && line.starts_with('#'))
        || line.starts_with("/*")
        || (strip_asterisk && line.starts_with('*'))
        || line.starts_with("--")
}

/// Return the byte offset of the first comment opener (`//` or `/*`) on `line`
/// outside string and char literals, or `None` if the line has no comment.
fn find_comment_start(line: &str) -> Option<usize> {
    let bytes = line.as_bytes();
    let mut i = 0;
    let mut in_string = false;
    let mut in_char = false;
    let mut escaped = false;
    while i < bytes.len() {
        let b = bytes[i];
        if escaped {
            escaped = false;
            i += 1;
            continue;
        }
        if b == b'\\' {
            escaped = true;
            i += 1;
            continue;
        }
        if in_string {
            if b == b'"' {
                in_string = false;
            }
            i += 1;
            continue;
        }
        if in_char {
            if b == b'\'' {
                in_char = false;
            }
            i += 1;
            continue;
        }
        match b {
            b'"' => in_string = true,
            b'\'' => in_char = true,
            b'/' if matches!(bytes.get(i + 1), Some(&b'/') | Some(&b'*')) => {
                return Some(i);
            }
            _ => {}
        }
        i += 1;
    }
    None
}

/// Drop a trailing `//` line comment from `line`, returning the code prefix
/// (right-trimmed). `//` sequences inside string or char literals are left
/// intact, so `let url = "http://a/b";` is untouched — that keeps code that
/// differs only inside a string literal from comparing equal after stripping.
///
/// This is what lets the trivial-mutation gate see the *code* content of a
/// line that also carries an inline comment: a mutation that only rewrites
/// comment text (e.g. a TODO marker rewrite) then compares equal and is
/// skipped before any paid suite runs.
///
/// Corners err towards NOT stripping (the evaluate direction), never towards
/// stripping real code: a Rust lifetime (`&'a str`) leaves the char-literal
/// state open until the next `'`, so a `//` on such a line is not stripped;
/// raw strings are not escaped like normal strings, so a `\` inside one leaves
/// the string state open and shields any following `//`. Both misreadings can
/// only cost one cycle's evaluation, never silently skip a real change.
pub(crate) fn strip_inline_comment(line: &str) -> &str {
    let bytes = line.as_bytes();
    let mut i = 0;
    let mut in_string = false;
    let mut in_char = false;
    let mut escaped = false;
    while i < bytes.len() {
        let b = bytes[i];
        if escaped {
            escaped = false;
            i += 1;
            continue;
        }
        if b == b'\\' {
            escaped = true;
            i += 1;
            continue;
        }
        if in_string {
            if b == b'"' {
                in_string = false;
            }
            i += 1;
            continue;
        }
        if in_char {
            if b == b'\'' {
                in_char = false;
            }
            i += 1;
            continue;
        }
        match b {
            b'"' => in_string = true,
            b'\'' => in_char = true,
            b'/' if bytes.get(i + 1) == Some(&b'/') => {
                return line[..i].trim_end();
            }
            _ => {}
        }
        i += 1;
    }
    line
}

fn parse_line_hint(description: &str) -> Option<usize> {
    static LINE_HINT_RE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r":(\d+):").expect("valid line hint regex"));
    let captures = LINE_HINT_RE.captures(description)?;
    captures.get(1)?.as_str().parse::<usize>().ok()
}

fn rewrite_todo_fixme_marker(
    content: &str,
    preferred_line: Option<usize>,
) -> Option<(String, usize)> {
    static TODO_FIXME_RE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)\b(?:TODO|FIXME)\b[:\-\s]*").expect("valid todo/fixme regex")
    });
    let mut lines: Vec<String> = content.lines().map(ToString::to_string).collect();

    let mut candidate_indices = Vec::new();
    if let Some(line) = preferred_line {
        let idx = line.saturating_sub(1);
        if idx < lines.len() {
            candidate_indices.push(idx);
        }
    }
    // Fallback candidates are restricted to lines that carry code AND a
    // comment marker. If the hint misses (the file shifted between scan and
    // apply, which is what the hint exists to absorb), falling through to a
    // whole-line comment would produce a comment-only diff that
    // `mutation_is_trivial` discards — and matching a string literal on a
    // comment-less code line would corrupt source code.
    candidate_indices.extend(
        lines
            .iter()
            .enumerate()
            .filter(|(_, line)| {
                find_comment_start(line).is_some_and(|cidx| {
                    line[cidx..].contains("TODO") || line[cidx..].contains("FIXME")
                }) && !line_is_non_code(line, false, false)
            })
            .map(|(idx, _)| idx),
    );
    candidate_indices.dedup();

    for idx in candidate_indices {
        let original = &lines[idx];
        // Only rewrite a TODO/FIXME inside the comment portion of the line,
        // never inside string literals or code identifiers before the comment.
        let Some(comment_idx) = find_comment_start(original) else {
            continue;
        };
        let (code_prefix, comment_part) = original.split_at(comment_idx);
        if !TODO_FIXME_RE.is_match(comment_part) {
            continue;
        }
        let rewritten_comment = TODO_FIXME_RE.replace(comment_part, "Resolved: ");
        lines[idx] = format!("{code_prefix}{rewritten_comment}");
        let mut updated = lines.join("\n");
        if content.ends_with('\n') {
            updated.push('\n');
        }
        return Some((updated, idx + 1));
    }

    None
}

#[cfg(test)]
#[path = "../../tests/unit/cognitive/self_edit/self_edit_test.rs"]
mod tests;
