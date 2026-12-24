//! Which project a verification result actually concerns.
//!
//! A verification failure used to be a bare string, so the completion gate
//! could not tell a failing test in the task's own project from a compile error
//! in an unrelated crate that happened to enclose it. Both blocked completion,
//! and — the mirror of the same blindness — any passing check cleared any
//! failure, so an unrelated green run erased a relevant red one.
//!
//! Reproduced deterministically: a Python project under a broken Rust parent.
//! `cargo_check` run from the Python directory walks UP to the parent
//! `Cargo.toml`, fails there, and the gate refuses to let a correct, tested
//! Python repair finish.
//!
//! The fix is not to ignore foreign failures. It is to record what each result
//! concerned, and to let the gate ask.

use std::path::{Path, PathBuf};

/// Verification scope governing what evidence satisfies the completion gate
/// (`formal/VerificationCreditGateBounds.lean`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskVerificationScope {
    /// Standard code/CLI task: passing in-scope compile/test verification at the
    /// current mutation tip satisfies the verification credit gate.
    #[default]
    CodeOnly,
    /// UI/frontend task: code-only verification is insufficient; completion credit
    /// requires a fresh [`DeviceVerificationWitness`] covering the current
    /// mutation tip with a valid receipt plus passing DOM and visual checks.
    UiFrontend,
}

impl TaskVerificationScope {
    /// Canonical `snake_case` wire identifier matching `formal/verification_credit_gate_table.json`.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::CodeOnly => "code_only",
            Self::UiFrontend => "ui_frontend",
        }
    }

    /// Escalate scope monotonically (`UiFrontend` always dominates `CodeOnly`).
    #[must_use]
    pub fn escalate(self, other: Self) -> Self {
        if self == Self::UiFrontend || other == Self::UiFrontend {
            Self::UiFrontend
        } else {
            Self::CodeOnly
        }
    }

    /// Classify a task prompt to escalate UI/frontend implementation tasks to
    /// [`Self::UiFrontend`] even when the agent skips calling device tools (`W1(d)`).
    #[must_use]
    pub fn classify_task_prompt(task: &str) -> Self {
        let low = task.trim().to_ascii_lowercase();
        if low.is_empty() {
            return Self::CodeOnly;
        }
        // Terminal/CLI TUI work in Rust (`ratatui`/`crossterm`) is verified via Cargo unit/E2E
        // tests rather than mobile/browser DOM witnesses unless mobile/web UI is also named.
        let is_terminal_tui_only = (low.contains("ratatui") || low.contains("crossterm"))
            && !low.contains("browserstack")
            && !low.contains("swiftui")
            && !low.contains("jetpack compose")
            && !low.contains("playwright");
        if is_terminal_tui_only {
            return Self::CodeOnly;
        }
        const UI_PROMPT_PHRASES: &[&str] = &[
            "swiftui",
            "jetpack compose",
            "react component",
            "vue component",
            "svelte component",
            "browserstack",
            "mobile ui",
            "web ui",
            "web frontend",
            "ui/frontend",
            "ui frontend",
            "frontend component",
            "dom layout",
            "ios screen",
            "android screen",
            "playwright ui",
            "touch target",
            "wcag contrast",
            "responsive layout",
            "css layout",
            ".tsx",
            ".jsx",
            ".svelte",
            ".vue",
        ];
        if UI_PROMPT_PHRASES.iter().any(|needle| low.contains(needle)) {
            Self::UiFrontend
        } else {
            Self::CodeOnly
        }
    }

    /// Classify a mutated file path to escalate web/mobile UI edits to
    /// [`Self::UiFrontend`] even when the agent skips calling device tools (`W1(d)`).
    #[must_use]
    pub fn classify_mutated_path(path: &Path) -> Self {
        use std::path::Component;

        let normalized = path.to_string_lossy().replace('\\', "/");
        let norm_path = Path::new(&normalized);

        let ws_root = crate::tools::workspace_root::current().path();
        let ws_canon = std::fs::canonicalize(&ws_root).ok();
        let stripped_path: &Path = if norm_path.is_absolute() {
            if let Ok(rel) = norm_path.strip_prefix(&ws_root) {
                rel
            } else if let Some(ref canon) = ws_canon {
                if let Ok(rel) = norm_path.strip_prefix(canon) {
                    rel
                } else {
                    norm_path
                }
            } else {
                norm_path
            }
        } else {
            norm_path
        };

        let normal_segments: Vec<String> = stripped_path
            .components()
            .filter_map(|comp| match comp {
                Component::Normal(seg) => {
                    let s = seg.to_string_lossy().to_ascii_lowercase();
                    if s.is_empty() {
                        None
                    } else {
                        Some(s)
                    }
                }
                _ => None,
            })
            .collect();
        if normal_segments.is_empty() {
            return Self::CodeOnly;
        }
        let dir_segments = &normal_segments[..normal_segments.len() - 1];

        // Skip generated build/doc/report directory components (exact component match so
        // directory names like `target_dir` or `reports_ui` are never falsely excluded).
        if dir_segments.iter().any(|seg| {
            matches!(
                seg.as_str(),
                "target" | "docs" | "doc" | "coverage" | "reports"
            )
        }) {
            return Self::CodeOnly;
        }

        let ext = stripped_path
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.to_ascii_lowercase())
            .unwrap_or_default();
        if matches!(
            ext.as_str(),
            "tsx"
                | "jsx"
                | "vue"
                | "svelte"
                | "astro"
                | "css"
                | "scss"
                | "sass"
                | "less"
                | "storyboard"
                | "xib"
                | "html"
                | "htm"
        ) {
            return Self::UiFrontend;
        }
        let file_name = stripped_path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default();
        if ext == "swift"
            && (dir_segments
                .windows(2)
                .any(|w| w[0] == "mobile" && w[1] == "ios")
                || dir_segments.iter().any(|s| s == "selfwaresubstrateui")
                || file_name.ends_with("View.swift")
                || file_name.ends_with("Screen.swift"))
        {
            return Self::UiFrontend;
        }
        if ext == "kt"
            && (dir_segments.iter().any(|s| s == "ui")
                || file_name.ends_with("Screen.kt")
                || (dir_segments
                    .windows(2)
                    .any(|w| w[0] == "mobile" && w[1] == "android")
                    && file_name.ends_with("Activity.kt")))
        {
            return Self::UiFrontend;
        }
        if ext == "xml"
            && dir_segments
                .windows(2)
                .any(|w| w[0] == "res" && w[1] == "layout")
        {
            return Self::UiFrontend;
        }
        if matches!(ext.as_str(), "js" | "mjs" | "ts")
            && (dir_segments
                .windows(3)
                .any(|w| w[0] == "src" && w[1] == "evolve" && w[2] == "web")
                || dir_segments
                    .windows(2)
                    .any(|w| w[0] == "crates" && w[1] == "selfware-web")
                || dir_segments
                    .iter()
                    .any(|s| s == "website" || s == "frontend"))
        {
            return Self::UiFrontend;
        }
        Self::CodeOnly
    }
}

/// Artifact-bound real-device / UI verification witness anchored to a specific
/// `mutation_sequence` and a device-bound [`crate::testing::visual_observation::VerificationPlane`]
/// (`formal/VerificationCreditGateBounds.lean`, `W1(b)`).
#[derive(Debug, Clone, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub struct DeviceVerificationWitness {
    pub receipt_valid: bool,
    pub dom_passed: bool,
    pub visual_passed: bool,
    #[serde(default)]
    pub verification_plane: crate::testing::visual_observation::VerificationPlane,
    pub mutation_sequence: usize,
    pub run_id: String,
    pub session_id: String,
}

impl DeviceVerificationWitness {
    /// Returns `true` iff this witness has a valid receipt, passing DOM and visual
    /// checks, a device-bound `verification_plane` (`BrowserStackCloud`),
    /// non-empty `run_id` and `session_id`, and covers `current_mutation_sequence`.
    pub fn is_valid_at(&self, current_mutation_sequence: usize) -> bool {
        self.receipt_valid
            && self.dom_passed
            && self.visual_passed
            && self.verification_plane.is_device_bound()
            && self.mutation_sequence >= current_mutation_sequence
            && !self.run_id.trim().is_empty()
            && !self.session_id.trim().is_empty()
    }

    /// Fail-closed resume merge matching `formal/VerificationCreditGateBounds.lean` (`G11`).
    pub fn merge_fail_closed(live: Option<&Self>, resumed: Option<&Self>) -> Option<Self> {
        match (live, resumed) {
            (Some(a), Some(b)) => Some(Self {
                receipt_valid: a.receipt_valid && b.receipt_valid,
                dom_passed: a.dom_passed && b.dom_passed,
                visual_passed: a.visual_passed && b.visual_passed,
                verification_plane: if a.verification_plane.is_device_bound()
                    && b.verification_plane.is_device_bound()
                    && a.verification_plane == b.verification_plane
                {
                    a.verification_plane
                } else {
                    crate::testing::visual_observation::VerificationPlane::LocalFixtureDryRun
                },
                mutation_sequence: a.mutation_sequence.min(b.mutation_sequence),
                run_id: if a.run_id.trim().is_empty() || b.run_id.trim().is_empty() {
                    String::new()
                } else {
                    a.run_id.clone()
                },
                session_id: if a.session_id.trim().is_empty() || b.session_id.trim().is_empty() {
                    String::new()
                } else {
                    a.session_id.clone()
                },
            }),
            _ => None,
        }
    }
}

/// How a verification result relates to the task's own work.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Relevance {
    /// The result concerns the task's working root, or something inside it.
    InScope,
    /// The result concerns a project that encloses or sits beside the task.
    /// Reported, never silently blocking.
    OutOfScope,
    /// The command could not run at all here: the project has no such runner
    /// (a cargo command in a directory whose ancestry contains no
    /// `Cargo.toml`). NOT a failure — the suite never executed, so the record
    /// asserts nothing about the tree's correctness. Never blocks, and
    /// [`VerificationLedger::record`] drops it outright (the missing-manifest
    /// case reproduced on Python tasks: `cargo_test` in a directory with no
    /// Cargo.toml failed, was held as an unknown-scope failure, and a later
    /// passing unittest could not discharge it under its own check identity).
    NoRunner,
    /// The scope could not be established. Treated as in-scope: an unknown
    /// failure must not be waved through.
    Unknown,
}

/// Where a verification command was actually pointed.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct VerificationScope {
    /// Directory the command ran in.
    pub working_dir: PathBuf,
    /// The project the runner resolved to — for cargo, the directory holding
    /// the `Cargo.toml` it walked up to. `None` when it cannot be determined.
    pub project_root: Option<PathBuf>,
    /// Whether a runner for this command exists in (or above) the working
    /// directory. `Some(false)` means the command could not have executed at
    /// all (cargo with no manifest anywhere in the ancestry) — the "no test
    /// runner / no project exists" case, distinct from "the suite ran and
    /// failed". `None` (old checkpoints, non-cargo commands) means unknown and
    /// is treated exactly as before.
    #[serde(default)]
    pub runner_exists: Option<bool>,
}

impl VerificationScope {
    /// Relevance to a task rooted at `task_root`.
    ///
    /// In scope when the project root is the task root or lies beneath it.
    /// Out of scope when it strictly encloses the task root — that is the
    /// nested case, and it is the only one that can be established as foreign
    /// with confidence. A command whose runner does not exist anywhere is
    /// `NoRunner` before any task comparison. Everything else stays Unknown,
    /// which blocks.
    pub fn relevance_to(&self, task_root: &Path) -> Relevance {
        if self.runner_exists == Some(false) {
            return Relevance::NoRunner;
        }
        let relevance = self.relevance_by_root(task_root);
        // `runner_exists` is only ever set for cargo-run checks. A cargo
        // result whose project lies outside a task that has no Cargo.toml of
        // its own concerns a Rust project the task is not working on.
        if relevance == Relevance::Unknown
            && self.runner_exists.is_some()
            && !cargo_applies_to_task(task_root)
        {
            return Relevance::OutOfScope;
        }
        relevance
    }

    fn relevance_by_root(&self, task_root: &Path) -> Relevance {
        let Some(project_root) = &self.project_root else {
            return Relevance::Unknown;
        };
        let project_root = normalise(project_root);
        let task_root = normalise(task_root);
        if project_root == task_root || project_root.starts_with(&task_root) {
            return Relevance::InScope;
        }
        if task_root.starts_with(&project_root) {
            // The project encloses the task: a parent workspace the runner
            // discovered by walking up, not something this task is working on.
            return Relevance::OutOfScope;
        }
        Relevance::Unknown
    }
}

fn strip_unexpanded_command_substitutions(raw: &str) -> String {
    let bytes = raw.as_bytes();
    let mut out = String::with_capacity(raw.len());
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'$' && bytes.get(i + 1) == Some(&b'(') {
            i += 2;
            let mut depth = 1usize;
            while i < bytes.len() && depth > 0 {
                match bytes[i] {
                    b'\\' => {
                        i = (i + 2).min(bytes.len());
                        continue;
                    }
                    b'(' => depth += 1,
                    b')' => depth -= 1,
                    _ => {}
                }
                i += 1;
            }
            continue;
        }
        if bytes[i] == b'`' {
            i += 1;
            while i < bytes.len() {
                if bytes[i] == b'\\' {
                    i = (i + 2).min(bytes.len());
                    continue;
                }
                if bytes[i] == b'`' {
                    i += 1;
                    break;
                }
                i += 1;
            }
            continue;
        }
        let ch = raw[i..].chars().next().unwrap_or('\0');
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn normalise(path: &Path) -> PathBuf {
    let raw = path.to_string_lossy();
    let stripped = if raw.contains("$(") || raw.contains('`') {
        strip_unexpanded_command_substitutions(&raw)
    } else {
        raw.into_owned()
    };
    let cleaned: PathBuf = Path::new(&stripped)
        .components()
        .filter(|c| {
            let s = c.as_os_str().to_string_lossy();
            !s.contains("$(") && !s.contains('`')
        })
        .collect();
    let target = if cleaned.as_os_str().is_empty() {
        path
    } else {
        cleaned.as_path()
    };
    if let Ok(canon) = target.canonicalize() {
        return canon;
    }
    let mut cur = Some(target);
    let mut tail = Vec::new();
    while let Some(p) = cur {
        if let Ok(canon) = p.canonicalize() {
            let mut out = canon;
            for part in tail.into_iter().rev() {
                out.push(part);
            }
            return out;
        }
        if let Some(name) = p.file_name() {
            tail.push(name.to_os_string());
        }
        cur = p.parent();
    }
    target.to_path_buf()
}

/// Resolve the project a cargo invocation will actually operate on, by the same
/// upward walk cargo performs.
///
/// Returning the discovered root — rather than assuming the working directory —
/// is what makes the nested case visible instead of silent.
pub fn cargo_project_root(working_dir: &Path) -> Option<PathBuf> {
    let mut current = Some(normalise(working_dir));
    while let Some(dir) = current {
        if dir.join("Cargo.toml").is_file() {
            return Some(dir);
        }
        current = dir.parent().map(Path::to_path_buf);
    }
    None
}

/// Whether a cargo-based check can meaningfully run for a task rooted here.
///
/// False when the nearest manifest lies outside the task root: offering
/// `cargo_check` to a Python task nested in a Rust repository invites exactly
/// the failure this module exists for.
pub fn cargo_applies_to_task(task_root: &Path) -> bool {
    match cargo_project_root(task_root) {
        Some(root) => {
            let root = normalise(&root);
            let task_root = normalise(task_root);
            root == task_root || root.starts_with(&task_root)
        }
        None => false,
    }
}

/// A recorded verification outcome with the scope it concerned.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct VerificationRecord {
    /// Which CHECK this was, normalised: `cargo test`, `cargo check`, `pytest`.
    ///
    /// A single failure slot meant any success cleared any failure, so a green
    /// `cargo check` erased a red `cargo test` — same project, different
    /// question. A check answers only for itself.
    pub check_id: String,
    pub command: String,
    pub scope: VerificationScope,
    pub passed: bool,
    /// Mutation sequence at the time the result was recorded, so a later edit
    /// makes it stale.
    pub mutation_sequence: usize,
    pub summary: String,
    /// Error-shaped lines from the check's FULL output (not the 300-char
    /// `summary`), un-normalised and bounded. What the pre-existing-failure
    /// comparison diffs against the same check on the pre-task tree
    /// ([`super::preexisting_failure`]). Empty on passes and old checkpoints.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub diagnostics: Vec<String>,
    /// How to run this same check again on another tree (the pre-task
    /// baseline). `None` when the check cannot be re-run (old checkpoints,
    /// a verification that could not start).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rerun: Option<super::preexisting_failure::RerunSpec>,
    /// Whether this failure already existed before the task's first edit,
    /// once that has been determined. A failure attributed
    /// [`super::preexisting_failure::Attribution::PreExisting`] does not block
    /// completion (it was not caused by the task's change); every other
    /// attribution, and `None`, leaves the blocking rules unchanged.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attribution: Option<super::preexisting_failure::Attribution>,
}

impl VerificationRecord {
    ///
    /// A cargo check (`cargo_*` tool, `cargo ...` command, or a Rust post-edit
    /// gate) in a task whose root has no `Cargo.toml` can only be about some
    /// other project: when its scope would otherwise be Unknown it is
    /// OutOfScope — reported, never blocking. Rust tasks (manifest at the
    /// task root) keep the strict Unknown-blocks rule, as do non-cargo checks.
    pub fn relevance_to(&self, task_root: &Path) -> Relevance {
        let relevance = self.scope.relevance_to(task_root);
        if relevance == Relevance::Unknown
            && self.is_cargo_check()
            && !cargo_applies_to_task(task_root)
        {
            return Relevance::OutOfScope;
        }
        relevance
    }

    /// Whether this record came from cargo. New records mark this with
    /// `scope.runner_exists` (set only for cargo); records restored from older
    /// checkpoints are recognised by their check identity / command.
    pub fn is_cargo_check(&self) -> bool {
        self.scope.runner_exists.is_some()
            || self.check_id.starts_with("cargo")
            || self.command.trim_start().starts_with("cargo")
    }

    /// Whether this result still describes the current tree.
    pub fn is_stale(&self, current_mutation_sequence: usize) -> bool {
        current_mutation_sequence > self.mutation_sequence
    }

    /// Whether this result should block completion for a task rooted here.
    ///
    /// Only a relevant, current failure blocks. An out-of-scope failure is
    /// reported and does not block; a `NoRunner` result is not a failure at
    /// all; an unknown one does, because it cannot be established as harmless.
    ///
    /// A failure shown to exist, with the same errors, on the tree the task
    /// started from does not block either: the task's change did not cause
    /// it, and no edit the task is allowed to make is required to fix it
    /// (c24 live run: a workspace whose declared `[[test]]` targets were
    /// missing blocked a comments-only edit until MAX_ITERATIONS). It is
    /// still an outstanding failure — reported as pre-existing, never green.
    pub fn blocks_completion(&self, task_root: &Path, current_mutation_sequence: usize) -> bool {
        if self.passed || self.is_stale(current_mutation_sequence) {
            return false;
        }
        if self.is_preexisting() {
            return false;
        }
        !matches!(
            self.relevance_to(task_root),
            Relevance::OutOfScope | Relevance::NoRunner
        )
    }

    /// Whether this is a model-run check that failed BEFORE the latest
    /// mutation and has not passed since.
    ///
    /// A stale failure does not block (`blocks_completion`: it describes a
    /// tree that no longer exists), but nothing says the edits fixed it
    /// either, and a pass of a DIFFERENT check on the new tree does not
    /// answer its question. Such a failure is not known to be resolved until
    /// the same check runs again; the completion gate demands that re-run,
    /// and the stale-verification rescue performs it. Only checks the model
    /// ran itself (`RerunSpec::Tool`) are reported here: a stale post-edit
    /// gate failure is re-run on the final tree by
    /// `Agent::recheck_stale_post_edit_failure`.
    pub fn awaits_rerun(&self, task_root: &Path, current_mutation_sequence: usize) -> bool {
        if self.passed || !self.is_stale(current_mutation_sequence) {
            return false;
        }
        if self.is_preexisting() {
            return false;
        }
        if !matches!(
            self.rerun,
            Some(super::preexisting_failure::RerunSpec::Tool { .. })
        ) {
            return false;
        }
        !matches!(
            self.relevance_to(task_root),
            Relevance::OutOfScope | Relevance::NoRunner
        )
    }

    /// Whether this failure was shown to exist, with the same errors, before
    /// the task's first edit.
    pub fn is_preexisting(&self) -> bool {
        !self.passed
            && self
                .attribution
                .as_ref()
                .is_some_and(super::preexisting_failure::Attribution::is_preexisting)
    }

    /// Whether this record describes a runner that does not exist in (or
    /// above) the working directory — e.g. a cargo command with no manifest
    /// anywhere. Such a command never executed, so its failure asserts
    /// nothing about the tree.
    pub fn runner_is_missing(&self) -> bool {
        self.scope.runner_exists == Some(false)
    }

    /// Whether a passing result may clear `other`.
    ///
    /// A green check clears only the SAME check in the same scope.
    ///
    /// Two earlier versions were both wrong in the same direction. First, any
    /// success wiped the single stored failure, so an unrelated passing command
    /// erased a relevant red one. Then scope was compared but the check was
    /// not — and `cargo check` and `cargo test` resolve to the same project, so
    /// a passing compile still cleared a failing test suite.
    ///
    /// Scope matching also no longer treats two unresolvable roots as equal.
    /// It falls back to the working directory, which is always known, so a pass
    /// can still clear its own failure where no project resolves (the agent is
    /// never permanently blocked) without two unrelated directories clearing
    /// each other.
    pub fn clears(&self, other: &VerificationRecord) -> bool {
        if !self.passed || other.passed {
            return false;
        }
        if !self.same_scope_as(other) {
            return false;
        }
        let (mine, theirs) = (
            comparable_id(&self.check_id),
            comparable_id(&other.check_id),
        );
        if check_id_skips_requested_tests(&self.check_id) {
            return mine == theirs && check_id_skips_requested_tests(&other.check_id);
        }
        if mine == theirs {
            return true;
        }
        // Cargo identities carry their subset selection (`--lib`, `--doc`,
        // `-p x`, filters); coverage is decided structurally so a subset pass
        // never clears a broader failure.
        match (cargo_shape(&self.check_id), cargo_shape(&other.check_id)) {
            (Some(pass), Some(failed)) => return pass.covers(&failed),
            (Some(_), None) | (None, Some(_)) => return false,
            (None, None) => {}
        }
        // A pass that skipped/excluded requested tests can only clear its own
        // exact check identity (handled above), never a broader or different
        // failure.
        if !check_id_skips_requested_tests(&self.check_id)
            && non_cargo_covers_narrowed(&mine, &theirs)
        {
            return true;
        }
        if mine == "go test ./..." && (theirs == "go test" || theirs == "go test .") {
            return true;
        }
        // A full script execution clears a syntax-only failure (`bash -n s.sh`
        // or `node --check app.js`), whereas a syntax-only pass never clears a
        // runtime script failure.
        for shell in ["bash -n ", "sh -n ", "zsh -n ", "dash -n "] {
            if let Some(script) = theirs.strip_prefix(shell) {
                let script = script.strip_prefix("./").unwrap_or(script);
                if mine == script || theirs.starts_with(&format!("{shell}{mine} ")) {
                    return true;
                }
            }
        }
        if let Some(script) = theirs.strip_prefix("node --check ") {
            let script = script.strip_prefix("./").unwrap_or(script);
            if mine == format!("node {script}") {
                return true;
            }
        }
        false
    }

    /// Whether two records operate in the same scope.
    pub fn same_scope_as(&self, other: &VerificationRecord) -> bool {
        match (&self.scope.project_root, &other.scope.project_root) {
            (Some(a), Some(b)) => normalise(a) == normalise(b),
            // Neither root resolved. Unknown is not a match: fall back to the
            // directory the command actually ran in.
            (None, None) => {
                normalise(&self.scope.working_dir) == normalise(&other.scope.working_dir)
            }
            _ => false,
        }
    }

    /// Whether two records answer the same question about the same tree.
    pub fn same_check_as(&self, other: &VerificationRecord) -> bool {
        if comparable_id(&self.check_id) != comparable_id(&other.check_id) {
            return false;
        }
        self.same_scope_as(other)
    }
}

/// Resolve the scope a verification command will operate on.
///
/// Cargo tools resolve to the manifest cargo would discover by walking up —
/// which is the whole point, since that walk is what reaches outside the task.
/// Everything else is attributed to the working directory.
pub fn scope_for_command(tool: &str, command: &str, working_dir: &Path) -> VerificationScope {
    let is_cargo = tool.starts_with("cargo_")
        || command.trim_start().starts_with("cargo ")
        || (!command.trim().is_empty() && check_id_for(tool, command).starts_with("cargo "));
    let project_root = if is_cargo {
        cargo_project_root(working_dir)
    } else {
        Some(working_dir.to_path_buf())
    };
    VerificationScope {
        working_dir: working_dir.to_path_buf(),
        // `runner_exists`: a cargo command in a directory whose ancestry
        // contains no Cargo.toml could never have executed — the missing
        // runner case, which is not a failed test. Distinguishing the two is
        // what lets a Python-only workspace discharge a meaningless cargo
        // failure. Non-cargo commands leave it `None` (unknown, as before).
        runner_exists: if is_cargo {
            Some(project_root.is_some())
        } else {
            None
        },
        project_root,
    }
}

/// Is `word` a bare redirection operator whose TARGET is the next word
/// (`>`, `>>`, `2>`, `&>`, `<`)? Its target is not a test selector.
fn is_bare_redirect_operator(word: &str) -> bool {
    (word.ends_with('>') || word.ends_with('<'))
        && word
            .chars()
            .all(|c| c.is_ascii_digit() || matches!(c, '&' | '>' | '<'))
}

fn trim_unescaped_check_segment(s: &str) -> &str {
    let s = s.trim_start();
    let mut end = s.len();
    while end > 0 {
        let Some(ch) = s[..end].chars().next_back() else {
            break;
        };
        if !ch.is_whitespace() {
            break;
        }
        let ch_start = end - ch.len_utf8();
        let backslashes = s[..ch_start]
            .bytes()
            .rev()
            .take_while(|&b| b == b'\\')
            .count();
        if !backslashes.is_multiple_of(2) {
            break;
        }
        end = ch_start;
    }
    &s[..end]
}

/// Split a shell command into top-level segments separated by unquoted
/// `&&`, `||`, `;`, `|`, background `&`, or newline (even when attached to a
/// word, as in `bash -n verify_guide.sh; echo done` or `bash -n s.sh\n./s.sh`).
/// Quoted newlines and redirections (`2>&1`, `1>&2`, `>&2`, `<&0`, `&>file`,
/// `&>>file`) stay inside their segment.
fn split_unquoted_check_segments(text: &str) -> Vec<&str> {
    let bytes = text.as_bytes();
    let mut segments = Vec::new();
    let mut start = 0usize;
    let mut i = 0usize;
    let mut in_single = false;
    let mut in_double = false;
    while i < bytes.len() {
        let b = bytes[i];
        match b {
            b'\\' if !in_single => {
                // Only `\` + `\n` continues a line in POSIX sh / bash.
                // `\` + `\r\n` escapes only `\r`, leaving `\n` to split below.
                let step = text
                    .get(i + 1..)
                    .and_then(|rest| rest.chars().next())
                    .map_or(0, char::len_utf8);
                i = (i + 1 + step).min(bytes.len());
                continue;
            }
            b'\'' if !in_double => {
                in_single = !in_single;
                i += 1;
            }
            b'"' if !in_single => {
                in_double = !in_double;
                i += 1;
            }
            b';' | b'\n' if !in_single && !in_double => {
                let seg = trim_unescaped_check_segment(&text[start..i]);
                if !seg.is_empty() {
                    segments.push(seg);
                }
                i += 1;
                start = i;
            }
            b'|' if !in_single && !in_double => {
                let seg = trim_unescaped_check_segment(&text[start..i]);
                if !seg.is_empty() {
                    segments.push(seg);
                }
                if matches!(bytes.get(i + 1), Some(&b'|' | &b'&')) {
                    i += 2;
                } else {
                    i += 1;
                }
                start = i;
            }
            b'&' if !in_single && !in_double => {
                if bytes.get(i + 1) == Some(&b'&') {
                    let seg = trim_unescaped_check_segment(&text[start..i]);
                    if !seg.is_empty() {
                        segments.push(seg);
                    }
                    i += 2;
                    start = i;
                } else {
                    let preceded_by_unescaped_redir =
                        if i > start && matches!(bytes[i - 1], b'>' | b'<') {
                            let mut backslashes = 0usize;
                            while i >= 2 + backslashes && bytes[i - 2 - backslashes] == b'\\' {
                                backslashes += 1;
                            }
                            backslashes.is_multiple_of(2)
                        } else {
                            false
                        };
                    if preceded_by_unescaped_redir || bytes.get(i + 1) == Some(&b'>') {
                        i += 1;
                    } else {
                        let seg = trim_unescaped_check_segment(&text[start..i]);
                        if !seg.is_empty() {
                            segments.push(seg);
                        }
                        i += 1;
                        start = i;
                    }
                }
            }
            _ => {
                i += 1;
            }
        }
    }
    let tail = trim_unescaped_check_segment(&text[start..]);
    if !tail.is_empty() {
        segments.push(tail);
    }
    segments
}

const NON_CARGO_FOLDED_ENV_VARS: &[&str] = &[
    "GOFLAGS",
    "PYTEST_ADDOPTS",
    "MAVEN_OPTS",
    "JAVA_TOOL_OPTIONS",
    "GRADLE_OPTS",
    "NODE_OPTIONS",
    "RUSTFLAGS",
];

fn is_valid_env_name(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with(|c: char| c.is_ascii_digit())
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

fn format_env_assignment(name: &str, val: &str) -> String {
    if val
        .chars()
        .any(|c| c.is_whitespace() || matches!(c, '"' | '\'' | '\\' | ';' | '|' | '&'))
    {
        let escaped = val.replace('\\', "\\\\").replace('"', "\\\"");
        format!("{name}=\"{escaped}\"")
    } else {
        format!("{name}={val}")
    }
}

fn unquote_assignment_val(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.len() >= 2 && trimmed.starts_with('"') && trimmed.ends_with('"') {
        let inner = &trimmed[1..trimmed.len() - 1];
        let mut out = String::with_capacity(inner.len());
        let mut chars = inner.chars();
        while let Some(c) = chars.next() {
            if c == '\\' {
                if let Some(next_c) = chars.next() {
                    out.push(next_c);
                }
            } else {
                out.push(c);
            }
        }
        out
    } else if trimmed.len() >= 2 && trimmed.starts_with('\'') && trimmed.ends_with('\'') {
        trimmed[1..trimmed.len() - 1].to_string()
    } else {
        trimmed.to_string()
    }
}

fn split_shell_words(seg: &str) -> Vec<(String, bool)> {
    let mut words = Vec::new();
    let mut cur = String::new();
    let mut in_word = false;
    let mut was_quoted = false;
    let mut in_single = false;
    let mut in_double = false;
    let mut chars = seg.chars().peekable();
    while let Some(c) = chars.next() {
        if in_single {
            if c == '\'' {
                in_single = false;
            } else {
                cur.push(c);
            }
            continue;
        }
        if in_double {
            if c == '"' {
                in_double = false;
            } else if c == '\\' {
                if let Some(&next_c) = chars.peek() {
                    if next_c == '\n' {
                        chars.next();
                    } else if matches!(next_c, '"' | '\\' | '$' | '`') {
                        cur.push(chars.next().unwrap());
                    } else {
                        cur.push('\\');
                    }
                } else {
                    cur.push('\\');
                }
            } else {
                cur.push(c);
            }
            continue;
        }
        match c {
            '\'' => {
                in_single = true;
                in_word = true;
                was_quoted = true;
            }
            '"' => {
                in_double = true;
                in_word = true;
                was_quoted = true;
            }
            '\\' => {
                if chars.peek() == Some(&'\n') {
                    chars.next();
                    continue;
                }
                if let Some(next_c) = chars.next() {
                    in_word = true;
                    was_quoted = true;
                    cur.push(next_c);
                } else {
                    in_word = true;
                    was_quoted = true;
                }
            }
            w if w.is_whitespace() => {
                if in_word {
                    words.push((std::mem::take(&mut cur), was_quoted));
                    in_word = false;
                    was_quoted = false;
                }
            }
            other => {
                in_word = true;
                cur.push(other);
            }
        }
    }
    if in_word {
        words.push((cur, was_quoted));
    }
    words
}

fn split_shell_words_unquoted(seg: &str) -> Vec<String> {
    split_shell_words(seg).into_iter().map(|(w, _)| w).collect()
}

fn upsert_env_assignment(assignments: &mut Vec<String>, name: &str, val: &str) {
    let formatted = format_env_assignment(name, val);
    if let Some(existing) = assignments
        .iter_mut()
        .find(|entry| entry.split('=').next() == Some(name))
    {
        *existing = formatted;
    } else {
        assignments.push(formatted);
    }
}

fn remove_env_assignment(assignments: &mut Vec<String>, name: &str) {
    assignments.retain(|entry| entry.split('=').next() != Some(name));
}

fn folded_non_cargo_env_flags(assignments: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    for entry in assignments {
        if let Some((name, val)) = entry.split_once('=') {
            if NON_CARGO_FOLDED_ENV_VARS.contains(&name) {
                let unquoted = unquote_assignment_val(val);
                let trimmed = unquoted.trim();
                if !trimmed.is_empty() {
                    out.push(format_env_assignment(name, trimmed));
                }
            }
        }
    }
    out
}

fn is_folded_env_token(tok: &str) -> bool {
    tok.split_once('=')
        .is_some_and(|(name, _)| NON_CARGO_FOLDED_ENV_VARS.contains(&name))
}

/// The words of the segment that actually runs the check: leading setup
/// segments (`cd sub && …`, `export X=1; …`, `chmod +x …`, banner `echo …`)
/// are skipped (while `export`/`unset` environment mutations are harvested),
/// as are leading `sudo`/`env` wrappers, and a path prefix on the program is
/// removed. When a compound command pairs a shell syntax pre-check
/// (`bash -n s.sh`) with an actual run (`./s.sh`), the actual run segment is
/// selected. Effective `NAME=value` assignments are returned separately.
/// Redirections and their targets are removed (`2>&1`, `> out.log`).
/// Scan Bourne-shell (`bash`, `sh`, `zsh`, `dash`) options before the script
/// positional. Returns `(has_noexec_n, script_pos)` where `script_pos` is the
/// index in `rest` of the first positional script argument (or `rest.len()`).
fn parse_bourne_shell_options(rest: &[&str]) -> (bool, usize) {
    let mut syntax_only = false;
    let mut idx = 0usize;
    while idx < rest.len() {
        let w = rest[idx];
        if w == "--" {
            return (syntax_only, (idx + 1).min(rest.len()));
        }
        if matches!(w, "-o" | "+o" | "-O" | "+O" | "--rcfile" | "--init-file") {
            idx = (idx + 2).min(rest.len());
            continue;
        }
        if w.starts_with("--") {
            idx += 1;
            continue;
        }
        if w.starts_with('-') && w.len() > 1 {
            let flags = &w[1..];
            if flags.chars().all(|c| c.is_ascii_alphabetic()) {
                let prefix = match flags.find(['o', 'O']) {
                    Some(pos) => &flags[..=pos],
                    None => flags,
                };
                if prefix.contains('n') {
                    syntax_only = true;
                }
                if flags.ends_with('o') || flags.ends_with('O') {
                    idx = (idx + 2).min(rest.len());
                    continue;
                }
            }
            idx += 1;
            continue;
        }
        if w.starts_with('+') && w.len() > 1 {
            let flags = &w[1..];
            if flags.chars().all(|c| c.is_ascii_alphabetic())
                && (flags.ends_with('o') || flags.ends_with('O'))
            {
                idx = (idx + 2).min(rest.len());
                continue;
            }
            idx += 1;
            continue;
        }
        break;
    }
    (syntax_only, idx)
}

/// Scan `node` CLI options before the script positional. Returns
/// `(is_syntax_check, script_pos)` where `is_syntax_check` is true for
/// `node --check <file>` / `node -c <file>`.
fn parse_node_syntax_check_options(rest: &[&str]) -> (bool, usize) {
    if rest.contains(&"--test") {
        return (false, 0);
    }
    let mut syntax_check = false;
    let mut idx = 0usize;
    while idx < rest.len() {
        let w = rest[idx];
        if w == "--" {
            return (syntax_check, (idx + 1).min(rest.len()));
        }
        if matches!(w, "--check" | "-c") {
            syntax_check = true;
            idx += 1;
            continue;
        }
        if matches!(
            w,
            "-e" | "--eval" | "-p" | "--print" | "-i" | "--interactive"
        ) {
            return (false, idx);
        }
        if matches!(
            w,
            "-r" | "--require"
                | "--import"
                | "--loader"
                | "--experimental-loader"
                | "-C"
                | "--conditions"
                | "--input-type"
                | "--env-file"
                | "--env-file-if-exists"
        ) {
            idx = (idx + 2).min(rest.len());
            continue;
        }
        if w.starts_with('-') {
            idx += 1;
            continue;
        }
        break;
    }
    (syntax_check, idx)
}

/// Strip leading `sudo`/`env` wrappers (and their flags), `NAME=value`
/// environment assignments, path prefix on the program name, and unquoted
/// redirections from a single shell segment.
fn strip_segment_wrappers_and_redirects(
    segment: &[(String, bool)],
    assignments: &mut Vec<String>,
) -> Vec<String> {
    let mut words = Vec::new();
    let mut skip_next = false;
    let mut skip_unset_name = false;
    let mut in_env = false;
    let mut in_sudo = false;
    for (i, (word, was_quoted)) in segment.iter().enumerate() {
        if skip_next {
            skip_next = false;
            continue;
        }
        if skip_unset_name {
            skip_unset_name = false;
            remove_env_assignment(assignments, word);
            continue;
        }
        if words.is_empty() {
            let basename = word.rsplit('/').next().unwrap_or(word.as_str());
            if basename == "env" {
                in_env = true;
                in_sudo = false;
                continue;
            }
            if basename == "sudo" {
                in_sudo = true;
                in_env = false;
                continue;
            }
            if word == "-u" && in_sudo {
                // `sudo -u <user>` takes a username argument (whereas `env -u <VAR>` unsets VAR).
                skip_next = i + 1 < segment.len();
                continue;
            }
            if word == "-u" || word == "--unset" {
                skip_unset_name = i + 1 < segment.len();
                continue;
            }
            if let Some(unset_var) = word.strip_prefix("--unset=") {
                remove_env_assignment(assignments, unset_var);
                continue;
            }
            if in_env && word.starts_with('-') {
                if word == "--" {
                    in_env = false;
                } else if matches!(word.as_str(), "-C" | "--chdir" | "-S" | "--split-string") {
                    skip_next = i + 1 < segment.len();
                }
                continue;
            }
            if in_sudo && word.starts_with('-') {
                if word == "--" {
                    in_sudo = false;
                } else if matches!(
                    word.as_str(),
                    "-g" | "--group"
                        | "-C"
                        | "-D"
                        | "--chdir"
                        | "-R"
                        | "-T"
                        | "-h"
                        | "-p"
                        | "-r"
                        | "-t"
                ) {
                    skip_next = i + 1 < segment.len();
                }
                continue;
            }
            if let Some((name, val)) = word.split_once('=') {
                if is_valid_env_name(name) {
                    upsert_env_assignment(assignments, name, val);
                    continue;
                }
            }
            let program = word
                .rsplit('/')
                .next()
                .filter(|p| !p.is_empty())
                .unwrap_or(word.as_str());
            words.push(program.to_string());
            continue;
        }
        if !*was_quoted && is_bare_redirect_operator(word) {
            skip_next = i + 1 < segment.len();
            continue;
        }
        if !*was_quoted && (word.contains('>') || word.contains('<')) {
            continue;
        }
        words.push(word.clone());
    }
    words
}

fn apply_export_or_unset_segment(seg: &[(String, bool)], assignments: &mut Vec<String>) {
    let first = seg.first().map(|(w, _)| w.as_str()).unwrap_or("");
    if first == "export" {
        let unexport = seg.get(1).map(|(w, _)| w.as_str()) == Some("-n");
        for (word, _) in &seg[1..] {
            if word.starts_with('-') {
                continue;
            }
            if unexport {
                let name = word.split('=').next().unwrap_or(word.as_str());
                remove_env_assignment(assignments, name);
            } else if let Some((name, val)) = word.split_once('=') {
                if is_valid_env_name(name) {
                    upsert_env_assignment(assignments, name, val);
                }
            }
        }
    } else if first == "unset" {
        for (word, _) in &seg[1..] {
            if !word.starts_with('-') {
                remove_env_assignment(assignments, word);
            }
        }
    }
}

fn is_info_only_segment(words: &[&str]) -> bool {
    let Some(&prog) = words.first() else {
        return false;
    };
    let rest = &words[1..];
    if rest
        .first()
        .is_some_and(|&sub| matches!(sub, "version" | "help"))
    {
        return true;
    }
    let dash_v_is_version = !matches!(prog, "mvn" | "mvnw");
    let dash_h_is_help = !matches!(prog, "javac" | "bash" | "sh" | "zsh" | "dash");
    rest.iter().any(|&tok| match tok {
        "--version" | "--help" | "--markers" | "--fixtures" => true,
        "-V" => dash_v_is_version,
        "-h" => dash_h_is_help,
        _ => false,
    })
}

fn is_non_runner_filter_or_utility(words: &[&str]) -> bool {
    let Some(&prog) = words.first() else {
        return true;
    };
    matches!(
        prog,
        "tee"
            | "cat"
            | "head"
            | "tail"
            | "less"
            | "more"
            | "nl"
            | "tac"
            | "wc"
            | "sort"
            | "uniq"
            | "cut"
            | "tr"
            | "sed"
            | "awk"
            | "jq"
            | "xargs"
            | "sleep"
            | "date"
            | "pwd"
            | "ls"
            | "stat"
            | "file"
            | "which"
            | "type"
            | "env"
            | "printenv"
            | "false"
            | "exit"
            | "grep"
            | "egrep"
            | "fgrep"
            | "rg"
            | "diff"
            | "cmp"
            | "comm"
            | "test"
            | "["
            | "[["
    )
}

fn is_syntax_or_compile_precheck_words(words: &[&str], assignments: &[&str]) -> bool {
    match words {
        [shell, rest @ ..] if matches!(*shell, "bash" | "sh" | "zsh" | "dash") => {
            let (syntax_only, _) = parse_bourne_shell_options(rest);
            syntax_only
                || (rest.get(1) == Some(&"echo") && words.iter().any(|w| w.contains("syntax")))
        }
        ["node", rest @ ..] => {
            let (syntax_check, _) = parse_node_syntax_check_options(rest);
            syntax_check
        }
        [interp, rest @ ..] if interp.starts_with("python") => rest
            .iter()
            .position(|w| *w == "-m")
            .filter(|&pos| rest[..pos].iter().all(|w| w.starts_with('-')))
            .and_then(|pos| rest.get(pos + 1))
            .is_some_and(|m| {
                matches!(
                    *m,
                    "py_compile"
                        | "compileall"
                        | "mypy"
                        | "pyright"
                        | "basedpyright"
                        | "ruff"
                        | "flake8"
                        | "pylint"
                )
            }),
        ["cargo", rest @ ..] => CargoCheckShape::parse(rest, assignments)
            .is_some_and(|shape| !matches!(shape.sub.as_str(), "test" | "nextest" | "bench")),
        ["npx", sub, ..] => {
            matches!(
                *sub,
                "tsc" | "eslint" | "prettier" | "pyright" | "basedpyright"
            )
        }
        ["go" | "dotnet" | "swift" | "lake", sub, ..] => matches!(*sub, "build" | "vet"),
        ["mvn" | "mvnw", rest @ ..] => {
            rest.iter()
                .any(|w| matches!(*w, "compile" | "test-compile"))
                && !rest
                    .iter()
                    .any(|w| matches!(*w, "test" | "verify" | "integration-test"))
        }
        ["gradle" | "gradlew", rest @ ..] => {
            rest.iter()
                .any(|w| matches!(*w, "assemble" | "compileJava" | "compileTestJava"))
                && !rest.iter().any(|w| matches!(*w, "test" | "check"))
        }
        [prog, ..] => matches!(
            *prog,
            "mypy"
                | "pyright"
                | "basedpyright"
                | "ruff"
                | "flake8"
                | "pylint"
                | "eslint"
                | "prettier"
                | "sqlfluff"
                | "tsc"
                | "rustc"
                | "javac"
                | "coqc"
                | "cmake"
        ),
        [] => false,
    }
}

fn is_recognized_non_cargo_test_suite_runner(words: &[&str]) -> bool {
    match words {
        [prog, ..]
            if matches!(
                *prog,
                "pytest" | "jest" | "mocha" | "vitest" | "ava" | "ctest"
            ) =>
        {
            true
        }
        ["npx", sub, ..] => matches!(*sub, "jest" | "mocha" | "vitest" | "ava" | "playwright"),
        [interp, rest @ ..] if interp.starts_with("python") => rest
            .iter()
            .position(|w| *w == "-m")
            .filter(|&pos| rest[..pos].iter().all(|w| w.starts_with('-')))
            .and_then(|pos| rest.get(pos + 1))
            .is_some_and(|m| m.starts_with("pytest") || m.starts_with("unittest") || *m == "test"),
        ["node", rest @ ..] => rest.contains(&"--test"),
        ["lake", rest @ ..] => rest.first().copied() != Some("exe") && rest.contains(&"test"),
        ["npm" | "pnpm" | "yarn" | "bun" | "deno" | "go" | "dotnet" | "swift", rest @ ..] => {
            rest.contains(&"test")
        }
        ["mvn" | "mvnw", rest @ ..] => rest
            .iter()
            .any(|w| matches!(*w, "test" | "verify" | "integration-test")),
        ["gradle" | "gradlew" | "make" | "gmake", rest @ ..] => {
            rest.iter().any(|w| matches!(*w, "test" | "check"))
        }
        _ => false,
    }
}

fn segment_has_noop_or_dry_run_flag(words: &[&str]) -> bool {
    if matches!(words, ["cargo", "nextest", "list", ..]) {
        return true;
    }
    let is_ctest = words.first().is_some_and(|&p| {
        p.rsplit('/')
            .next()
            .unwrap_or(p)
            .eq_ignore_ascii_case("ctest")
    });
    for (idx, &raw) in words.iter().enumerate() {
        if raw == "--" {
            break;
        }
        if is_ctest
            && idx > 0
            && (raw == "-N"
                || (raw.starts_with('-')
                    && !raw.starts_with("--")
                    && raw.len() > 1
                    && raw[1..].chars().all(|c| matches!(c, 'N' | 'V' | 'Q'))
                    && raw[1..].contains('N')))
            && !matches!(
                words.get(idx - 1).copied(),
                Some(
                    "-C" | "-R"
                        | "-E"
                        | "-L"
                        | "-LE"
                        | "-I"
                        | "-D"
                        | "-M"
                        | "-T"
                        | "-S"
                        | "-SP"
                        | "-O"
                        | "-A"
                        | "-j"
                )
            )
        {
            return true;
        }
        let lower = raw.to_ascii_lowercase();
        let w = lower.as_str();
        if matches!(
            w,
            "--no-run"
                | "--collect-only"
                | "--collectonly"
                | "--co"
                | "--dry-run"
                | "--show-only"
                | "-run=^$"
        ) || w.starts_with("--show-only=")
            || w.ends_with("=--co")
            || w.ends_with("=--collect-only")
            || w.ends_with("=--collectonly")
            || w.ends_with("=--dry-run")
            || w.ends_with("=--no-run")
        {
            return true;
        }
        if w == "-run"
            && words
                .get(idx + 1)
                .is_some_and(|next| next.trim_matches(['\'', '"']) == "^$")
        {
            return true;
        }
    }
    false
}

/// Rank a single candidate segment so compound commands book on their most
/// authoritative check rather than a leading banner, info probe, skip/noop
/// dry-run, or compile precheck:
/// - `0`: empty, `--version` / `--help` info probe, or non-runner filter/utility
/// - `1`: skip- or noop-flagged runner (`--collect-only`, `--co`, `--no-run`,
///   `--dry-run`, `-DskipTests`, `go test -c`, `--ignore=…`, …)
/// - `2`: real syntax / compile / typecheck / lint runner (`cargo check`,
///   `cargo clippy`, `rustc`, `py_compile`, `mypy`, `pyright`, `tsc`,
///   `go vet`, `bash -n`, `node --check`, …)
/// - `3`: general executable / deliverable script runner (`./s.sh`, `node app.js`, …)
/// - `4`: narrowed test-suite runner (`cargo test --lib`, `pytest -k …`, …)
/// - `5`: unrestricted test-suite runner (`cargo test`, `pytest`, `npm test`, …)
fn single_segment_authority_rank(words: &[String], assignments: &[String]) -> u8 {
    let word_refs: Vec<&str> = words.iter().map(String::as_str).collect();
    let assign_refs: Vec<&str> = assignments.iter().map(String::as_str).collect();
    if word_refs.is_empty()
        || is_info_only_segment(&word_refs)
        || is_non_runner_filter_or_utility(&word_refs)
    {
        return 0;
    }
    if let Some((&"cargo", rest)) = word_refs.split_first() {
        let Some(shape) = CargoCheckShape::parse(rest, &assign_refs) else {
            return 0;
        };
        let rendered = shape.render();
        if check_id_skips_requested_tests(&rendered) || segment_has_noop_or_dry_run_flag(&word_refs)
        {
            return 1;
        }
        if is_syntax_or_compile_precheck_words(&word_refs, &assign_refs) {
            return 2;
        }
        return if shape.narrowing.is_empty() && shape.filters.is_empty() {
            5
        } else {
            4
        };
    }
    let seg_id = render_non_cargo_segment_check_id("shell_exec", words, assignments);
    if check_id_skips_requested_tests(&seg_id) || segment_has_noop_or_dry_run_flag(&word_refs) {
        return 1;
    }
    if is_syntax_or_compile_precheck_words(&word_refs, &assign_refs) {
        return 2;
    }
    if is_recognized_non_cargo_test_suite_runner(&word_refs) {
        let (_, flags) = split_non_cargo_id(&seg_id);
        return if flags.iter().any(|tok| is_known_narrowing_token(tok)) {
            4
        } else {
            5
        };
    }
    3
}

fn check_segment_words(text: &str) -> (Vec<String>, Vec<String>) {
    let raw_segments: Vec<Vec<(String, bool)>> = split_unquoted_check_segments(text)
        .into_iter()
        .map(split_shell_words)
        .filter(|seg| !seg.is_empty())
        .collect();
    if raw_segments.is_empty() {
        return (Vec::new(), Vec::new());
    }
    let is_setup_or_banner = |segment: &[(String, bool)]| -> bool {
        let first = segment.first().map(|(w, _)| w.as_str()).unwrap_or("");
        matches!(
            first,
            "cd" | "pushd"
                | "popd"
                | "export"
                | "source"
                | "."
                | "set"
                | "unset"
                | "true"
                | ":"
                | "chmod"
                | "mkdir"
                | "rm"
                | "echo"
                | "printf"
        )
    };

    let mut running_assignments = Vec::new();
    let mut ranked_candidates: Vec<(usize, u8)> = Vec::new();
    for (idx, seg) in raw_segments.iter().enumerate() {
        if is_setup_or_banner(seg) {
            apply_export_or_unset_segment(seg, &mut running_assignments);
            continue;
        }
        let mut seg_assignments = running_assignments.clone();
        let seg_words = strip_segment_wrappers_and_redirects(seg, &mut seg_assignments);
        let rank = single_segment_authority_rank(&seg_words, &seg_assignments);
        ranked_candidates.push((idx, rank));
    }

    let max_rank = ranked_candidates
        .iter()
        .map(|&(_, rank)| rank)
        .max()
        .unwrap_or(0);
    let chosen_idx = if max_rank == 0 {
        ranked_candidates.first().map(|&(idx, _)| idx).unwrap_or(0)
    } else {
        ranked_candidates
            .iter()
            .rev()
            .find(|&&(_, rank)| rank == max_rank)
            .map(|&(idx, _)| idx)
            .unwrap_or(0)
    };

    let mut assignments = Vec::new();
    for seg in &raw_segments[..chosen_idx] {
        apply_export_or_unset_segment(seg, &mut assignments);
    }

    let words = strip_segment_wrappers_and_redirects(&raw_segments[chosen_idx], &mut assignments);
    (words, assignments)
}

/// The value of a flag: attached (`--flag=v`, `-pv`) or the next word.
fn flag_value<'a>(inline: Option<&'a str>, rest: &mut impl Iterator<Item = &'a str>) -> &'a str {
    inline.or_else(|| rest.next()).unwrap_or("")
}

/// The selection a cargo invocation makes, parsed into the parts that decide
/// whether one run covers another.
#[derive(Debug, Default, PartialEq, Eq)]
struct CargoCheckShape {
    /// `test`, `check`, `clippy`, `build`, …
    sub: String,
    /// Flags that change WHAT is built or run in a way that is not a plain
    /// narrowing of the default run: `--package=x`, `--features=f`,
    /// `--release`, `--workspace`, `--ignored`, toolchain `+nightly`, build
    /// env such as `RUSTFLAGS=…`, and any unrecognized flag (fail-closed).
    scope: std::collections::BTreeSet<String>,
    /// Target selections that narrow the default run: `--lib`, `--bins`,
    /// `--bin=x`, `--doc`, `--tests`, `--test=x` (test only), plus libtest's
    /// `--exact` / `--skip=x`.
    narrowing: std::collections::BTreeSet<String>,
    /// Test-name filters (`cargo test foo`, `cargo test -- foo bar`).
    filters: std::collections::BTreeSet<String>,
}

impl CargoCheckShape {
    /// Parse the words after `cargo` (wrappers/assignments already split off).
    fn parse(args: &[&str], assignments: &[&str]) -> Option<Self> {
        const DROP_ENV: &[&str] = &[
            "RUST_BACKTRACE",
            "RUST_LOG",
            "CARGO_TERM_COLOR",
            "NO_COLOR",
            "TERM",
            "CARGO_INCREMENTAL",
        ];
        let mut shape = CargoCheckShape::default();
        for a in assignments {
            if let Some((name, val)) = a.split_once('=') {
                if !DROP_ENV.contains(&name) {
                    shape
                        .scope
                        .insert(format_env_assignment(name, &unquote_assignment_val(val)));
                }
            }
        }
        let mut iter = args.iter().copied().peekable();
        // Toolchain selector and global flags before the subcommand.
        while let Some(word) = iter.peek().copied() {
            if word.starts_with('+') {
                shape.scope.insert(word.to_string());
                iter.next();
            } else if matches!(word, "-q" | "--quiet" | "-v" | "-vv" | "--verbose") {
                iter.next();
            } else {
                break;
            }
        }
        shape.sub = iter.next()?.to_string();
        if shape.sub.starts_with('-') {
            return None;
        }
        let is_test = shape.sub == "test";
        let mut after_dashdash = false;
        while let Some(word) = iter.next() {
            if word == "--" && !after_dashdash {
                after_dashdash = true;
                continue;
            }
            if after_dashdash && !is_test {
                // `cargo clippy -- -D warnings`: lint configuration is part of
                // what the check asserts, kept verbatim.
                shape.scope.insert(format!("-- {word}"));
                continue;
            }
            if !word.starts_with('-') || word == "-" {
                if let Some((name, val)) = (!after_dashdash)
                    .then(|| word.split_once('='))
                    .flatten()
                    .filter(|(name, _)| {
                        is_valid_env_name(name)
                            && name
                                .chars()
                                .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
                    })
                {
                    if !DROP_ENV.contains(&name) {
                        shape
                            .scope
                            .insert(format_env_assignment(name, &unquote_assignment_val(val)));
                    }
                    continue;
                }
                if is_test {
                    shape.filters.insert(word.to_string());
                } else {
                    shape.scope.insert(word.to_string());
                }
                continue;
            }
            let (flag, inline_value) = match word.split_once('=') {
                Some((f, v)) => (f, Some(v)),
                None => (word, None),
            };
            if after_dashdash {
                // libtest arguments.
                match flag {
                    "--exact" => {
                        shape.narrowing.insert("--exact".into());
                    }
                    "--skip" => {
                        let v = flag_value(inline_value, &mut iter);
                        shape.narrowing.insert(format!("--skip={v}"));
                    }
                    "--nocapture" | "--show-output" | "-q" | "--quiet" | "--report-time" => {}
                    "--test-threads" | "--color" | "--format" | "-Z" => {
                        let _ = flag_value(inline_value, &mut iter);
                    }
                    other => {
                        // `--ignored` / `--include-ignored` / unknown: a
                        // different selection, never a narrowing.
                        shape.scope.insert(format!("-- {other}"));
                    }
                }
                continue;
            }
            // Short-flag spellings with the value attached: `-pfoo`, `-j4`.
            let (flag, inline_value) = if flag.len() > 2
                && !flag.starts_with("--")
                && inline_value.is_none()
                && flag.is_char_boundary(2)
                && matches!(&flag[..2], "-p" | "-j" | "-F" | "-Z")
            {
                (&flag[..2], Some(&flag[2..]))
            } else {
                (flag, inline_value)
            };
            let take_value = |iter: &mut _| flag_value(inline_value, iter);
            match flag {
                // Output / parallelism only.
                "-q" | "--quiet" | "-v" | "-vv" | "--verbose" | "--no-fail-fast" | "--locked"
                | "--offline" | "--frozen" | "--timings" | "--keep-going" => {}
                "-j" | "--jobs" | "--color" | "--message-format" | "--target-dir" => {
                    let _ = take_value(&mut iter);
                }
                "--lib" | "--bins" => {
                    shape.narrowing.insert(flag.to_string());
                }
                "--doc" | "--tests" | "--no-run" if is_test => {
                    shape.narrowing.insert(flag.to_string());
                }
                "--bin" => {
                    let v = take_value(&mut iter);
                    shape.narrowing.insert(format!("--bin={v}"));
                }
                "--test" if is_test => {
                    let v = take_value(&mut iter);
                    shape.narrowing.insert(format!("--test={v}"));
                }
                "-p" | "--package" | "-F" | "--features" | "--test" | "--example" | "--bench"
                | "--exclude" | "--manifest-path" | "--target" | "--profile" | "--config" => {
                    let canonical = match flag {
                        "-p" => "--package",
                        "-F" => "--features",
                        other => other,
                    };
                    let v = take_value(&mut iter);
                    shape.scope.insert(format!("{canonical}={v}"));
                }
                "--all" => {
                    shape.scope.insert("--workspace".into());
                }
                other => {
                    // --release, --all-features, --no-default-features,
                    // --workspace, --all-targets, --examples, --benches, and
                    // anything unrecognized: a different selection.
                    shape.scope.insert(other.to_string());
                }
            }
        }
        Some(shape)
    }

    /// Canonical, runnable rendering — the check identity.
    fn render(&self) -> String {
        let mut out = format!("cargo {}", self.sub);
        let (cargo_scope, libtest_scope): (Vec<&String>, Vec<&String>) =
            self.scope.iter().partition(|s| !s.starts_with("-- "));
        let (cargo_narrow, libtest_narrow): (Vec<&String>, Vec<&String>) = self
            .narrowing
            .iter()
            .partition(|s| !(s.as_str() == "--exact" || s.starts_with("--skip=")));
        for token in cargo_scope.iter().chain(cargo_narrow.iter()) {
            out.push(' ');
            out.push_str(token);
        }
        let mut filters = self.filters.iter();
        let tail_needed =
            !libtest_scope.is_empty() || !libtest_narrow.is_empty() || self.filters.len() > 1;
        if !tail_needed {
            if let Some(f) = filters.next() {
                out.push(' ');
                out.push_str(f);
            }
            return out;
        }
        out.push_str(" --");
        for token in &libtest_scope {
            out.push(' ');
            out.push_str(token.trim_start_matches("-- "));
        }
        for token in libtest_narrow
            .iter()
            .map(|s| s.as_str())
            .chain(filters.map(String::as_str))
        {
            out.push(' ');
            out.push_str(token);
        }
        out
    }

    /// Flags a pass may carry beyond the failure's and still cover it: the
    /// whole workspace covers the default members, and for non-test
    /// subcommands `--all-targets` covers the default lib+bins selection
    /// (NOT for `cargo test`, where `--all-targets` skips doc tests).
    fn is_broadening(&self, token: &str) -> bool {
        match token {
            "--workspace" => true,
            "--all-targets" => self.sub != "test",
            "-- --include-ignored" => self.sub == "test",
            _ => false,
        }
    }

    /// Does a PASSING run of `self` cover everything `failed` ran?
    ///
    /// Only when both run the same subcommand, the pass's selection scope
    /// equals the failure's (or broadens it by workspace/all-targets), and
    /// either the selections are identical or the pass is UNRESTRICTED (no
    /// target narrowing, no filters). A narrowed pass (`--lib`, `--doc`,
    /// `-- foo`) covers only its identical failure: target flags and filters
    /// combine as unions, so no narrowed run provably covers another.
    fn covers(&self, failed: &CargoCheckShape) -> bool {
        if self.sub != failed.sub {
            return false;
        }
        if !failed.scope.is_subset(&self.scope) {
            return false;
        }
        if !self
            .scope
            .difference(&failed.scope)
            .all(|token| self.is_broadening(token))
        {
            return false;
        }
        let unrestricted = self.narrowing.is_empty() && self.filters.is_empty();
        unrestricted || (self.narrowing == failed.narrowing && self.filters == failed.filters)
    }
}

/// Parse a check identity (or command) as a cargo invocation.
fn cargo_shape(check: &str) -> Option<CargoCheckShape> {
    let (words, assignments) = check_segment_words(trim_unescaped_check_segment(check));
    let word_refs: Vec<&str> = words.iter().map(String::as_str).collect();
    let assign_refs: Vec<&str> = assignments.iter().map(String::as_str).collect();
    match word_refs.split_first() {
        Some((&"cargo", rest)) => CargoCheckShape::parse(rest, &assign_refs),
        _ => None,
    }
}

/// A check identity as compared: `python3 -m pytest` and the pre-0.9.4
/// rendering `python3 pytest` (restored from an older checkpoint) are the same
/// check. The rendered id keeps `-m` because it is shown to the model as a
/// command, and `python3 pytest` is not one (it runs a FILE named `pytest`).
fn comparable_id(id: &str) -> std::borrow::Cow<'_, str> {
    if id.contains([';', '|', '&', '\n']) {
        let normalized = check_id_for("shell_exec", id);
        if !normalized.is_empty() && normalized != id {
            return std::borrow::Cow::Owned(comparable_id(&normalized).into_owned());
        }
    }
    let mut words = id.split_whitespace();
    let interp = words.next().unwrap_or("");
    if (interp.starts_with("python") || interp == "node") && id.contains(" -m ") {
        std::borrow::Cow::Owned(id.replacen(" -m ", " ", 1))
    } else if interp.starts_with("python") || interp == "node" {
        let rest: Vec<&str> = words.map(|w| w.strip_prefix("./").unwrap_or(w)).collect();
        if rest.is_empty() {
            std::borrow::Cow::Borrowed(id)
        } else {
            std::borrow::Cow::Owned(format!("{interp} {}", rest.join(" ")))
        }
    } else if matches!(interp, "bash" | "sh" | "zsh" | "dash") {
        let rest: Vec<&str> = words.map(|w| w.strip_prefix("./").unwrap_or(w)).collect();
        if let Some(first) = rest.first() {
            if !first.starts_with('-') && (first.ends_with(".sh") || first.ends_with(".bash")) {
                return std::borrow::Cow::Owned(rest.join(" "));
            }
        }
        if rest.is_empty() {
            std::borrow::Cow::Borrowed(id)
        } else {
            std::borrow::Cow::Owned(format!("{interp} {}", rest.join(" ")))
        }
    } else {
        std::borrow::Cow::Borrowed(id)
    }
}

/// Normalise a command to the CHECK it performs.
///
/// `cargo test -- --nocapture` and `cargo test 2>&1` are the same check as
/// `cargo test`; `cargo check` is a different one. Output-only flags and
/// redirections are dropped, the subcommand is kept — that is the
/// distinction a single failure slot lost.
///
/// Subset selection IS the check: `cargo test --lib`, `--doc`, `--test x`,
/// `-p x`, `cargo test foo` and `cargo test -- foo` each keep their
/// selectors (review finding: `cargo test --lib` normalised to `cargo test`
/// and a passing lib-only run cleared a failing full-suite result). Whether
/// one identity's pass covers another's failure is decided by
/// [`VerificationRecord::clears`].
pub fn check_id_for(tool: &str, command: &str) -> String {
    let text = trim_unescaped_check_segment(command);
    if text.is_empty() {
        return match tool {
            "cargo_test" => "cargo test".to_string(),
            "cargo_check" => "cargo check".to_string(),
            "cargo_clippy" => "cargo clippy".to_string(),
            "cargo_fmt" => "cargo fmt".to_string(),
            other => other.to_string(),
        };
    }
    let (segment_words_owned, assignments) = check_segment_words(text);
    let word_refs: Vec<&str> = segment_words_owned.iter().map(String::as_str).collect();
    let assign_refs: Vec<&str> = assignments.iter().map(String::as_str).collect();
    if let Some((&"cargo", rest)) = word_refs.split_first() {
        if let Some(shape) = CargoCheckShape::parse(rest, &assign_refs) {
            return shape.render();
        }
    }
    render_non_cargo_segment_check_id(tool, &segment_words_owned, &assignments)
}

fn render_non_cargo_segment_check_id(
    tool: &str,
    segment_words_owned: &[String],
    assignments: &[String],
) -> String {
    let segment_words: Vec<&str> = segment_words_owned.iter().map(String::as_str).collect();
    let mut env_flags = folded_non_cargo_env_flags(assignments);
    env_flags.sort();
    env_flags.dedup();
    match segment_words.as_slice() {
        [] => match tool {
            "cargo_test" => "cargo test".to_string(),
            "cargo_check" => "cargo check".to_string(),
            "cargo_clippy" => "cargo clippy".to_string(),
            "cargo_fmt" => "cargo fmt".to_string(),
            other => other.to_string(),
        },
        // Shell syntax checks (`bash -n s.sh`) keep `-n` in place before the
        // script path so `VerificationRecord::clears` matches `bash -n <script>`.
        // All other script flags (`--ignore=…`, `-k=…`, `--skip=…`, etc.) run
        // through fail-closed `collect_non_cargo_tokens` retention (`S3-1`).
        [shell, rest @ ..] if matches!(*shell, "bash" | "sh" | "zsh" | "dash") => {
            let (syntax_only, script_pos) = parse_bourne_shell_options(rest);
            let mut stripped_clusters: Vec<String> = Vec::new();
            let mut raw_filtered: Vec<Option<&str>> = Vec::with_capacity(rest.len());
            for (idx, &w) in rest.iter().enumerate() {
                if idx < script_pos {
                    if matches!(w, "-n" | "-x" | "-v" | "+x" | "+v") {
                        continue;
                    }
                    if w.starts_with('-')
                        && !w.starts_with("--")
                        && w.len() > 2
                        && w[1..].chars().all(|c| c.is_ascii_alphabetic())
                        && !w[1..w.len() - 1].contains(['o', 'O'])
                        && w[1..].chars().any(|c| matches!(c, 'n' | 'x' | 'v'))
                    {
                        let rem: String = w[1..]
                            .chars()
                            .filter(|c| !matches!(c, 'n' | 'x' | 'v'))
                            .collect();
                        if !rem.is_empty() {
                            stripped_clusters.push(format!("-{rem}"));
                            raw_filtered.push(None);
                        }
                        continue;
                    }
                }
                raw_filtered.push(Some(w));
            }
            let mut cluster_iter = stripped_clusters.iter().map(String::as_str);
            let filtered: Vec<&str> = raw_filtered
                .into_iter()
                .filter_map(|opt| opt.or_else(|| cluster_iter.next()))
                .collect();
            let (positionals, mut kept_flags) = collect_non_cargo_tokens(shell, &filtered);
            kept_flags.extend(env_flags);
            kept_flags.sort();
            kept_flags.dedup();
            let mut out = if syntax_only {
                format!("{shell} -n")
            } else {
                (*shell).to_string()
            };
            for tok in positionals.into_iter().chain(kept_flags) {
                out.push(' ');
                out.push_str(&tok);
            }
            out
        }
        // `python3 -m pytest` / `python3 -m unittest` / `node --test` / `node --check app.js` /
        // direct script invocations (`python3 test_app.py --ignore=e2e`, `node app.js --testPathPattern=auth`).
        [interp, rest @ ..] if interp.starts_with("python") || *interp == "node" => {
            if let Some(m_pos) = rest.iter().position(|w| *w == "-m").filter(|&pos| {
                interp.starts_with("python") && rest[..pos].iter().all(|w| w.starts_with('-'))
            }) {
                let module = rest.get(m_pos + 1).copied().unwrap_or("script");
                let mut remaining: Vec<&str> = Vec::with_capacity(rest.len());
                for (idx, &w) in rest.iter().enumerate() {
                    if idx == m_pos || idx == m_pos + 1 {
                        continue;
                    }
                    // Drop cosmetic Python interpreter flags before `-m`
                    // (e.g. `python3 -u -B -m pytest`), while keeping flags
                    // like `-O` that alter test execution semantics.
                    if idx < m_pos && matches!(w, "-u" | "-B" | "-E" | "-s" | "-q") {
                        continue;
                    }
                    remaining.push(w);
                }
                let (positionals, mut kept_flags) = collect_non_cargo_tokens(module, &remaining);
                kept_flags.extend(env_flags);
                kept_flags.sort();
                kept_flags.dedup();
                let mut out = format!("{interp} -m {module}");
                for tok in positionals.into_iter().chain(kept_flags) {
                    out.push(' ');
                    out.push_str(&tok);
                }
                return out;
            }
            if *interp == "node" && rest.contains(&"--test") {
                let (positionals, mut kept_flags) = collect_non_cargo_tokens("node", rest);
                kept_flags.extend(env_flags);
                kept_flags.sort();
                kept_flags.dedup();
                let mut out = (*interp).to_string();
                for tok in positionals.into_iter().chain(kept_flags) {
                    out.push(' ');
                    out.push_str(&tok);
                }
                return out;
            }
            let (node_syntax_check, script_pos) = if *interp == "node" {
                parse_node_syntax_check_options(rest)
            } else {
                (
                    false,
                    rest.iter()
                        .position(|w| !w.starts_with('-'))
                        .unwrap_or(rest.len()),
                )
            };
            let mut filtered: Vec<&str> = Vec::with_capacity(rest.len());
            for (idx, &w) in rest.iter().enumerate() {
                if idx < script_pos {
                    if node_syntax_check && matches!(w, "--check" | "-c") {
                        continue;
                    }
                    if interp.starts_with("python") && matches!(w, "-u" | "-B" | "-E") {
                        continue;
                    }
                }
                filtered.push(w);
            }
            let (positionals, mut kept_flags) = collect_non_cargo_tokens(interp, &filtered);
            kept_flags.extend(env_flags);
            kept_flags.sort();
            kept_flags.dedup();
            let mut out = if node_syntax_check {
                format!("{interp} --check")
            } else {
                (*interp).to_string()
            };
            for tok in positionals.into_iter().chain(kept_flags) {
                out.push(' ');
                out.push_str(&tok);
            }
            out
        }
        [first, rest @ ..] => {
            let (positionals, mut kept_flags) = collect_non_cargo_tokens(first, rest);
            kept_flags.extend(env_flags);
            kept_flags.sort();
            kept_flags.dedup();
            let mut out = (*first).to_string();
            for tok in positionals.into_iter().chain(kept_flags) {
                out.push(' ');
                out.push_str(&tok);
            }
            out
        }
    }
}

/// Split a non-cargo comparable check identity into leading non-flag tokens
/// (program, subcommand, positional targets) and trailing flag/env tokens.
fn split_non_cargo_id(id: &str) -> (Vec<String>, std::collections::BTreeSet<String>) {
    let mut positionals = Vec::new();
    let mut flags = std::collections::BTreeSet::new();
    let mut in_flags = false;
    for tok in split_shell_words_unquoted(id) {
        if !in_flags
            && ((tok.starts_with('-') && tok != "-")
                || (tok.starts_with('+') && tok.len() > 1)
                || is_folded_env_token(&tok))
        {
            in_flags = true;
        }
        if in_flags || is_folded_env_token(&tok) {
            flags.insert(tok);
        } else {
            positionals.push(tok);
        }
    }
    (positionals, flags)
}

/// Whether a passing non-cargo check `mine` covers a narrower failing check
/// `theirs`: same program/subcommand/positionals, every flag on `mine` is also
/// present on `theirs`, and every extra flag on `theirs` is a known narrowing
/// or test-skipping token.
fn non_cargo_covers_narrowed(mine: &str, theirs: &str) -> bool {
    let (mine_pos, mine_flags) = split_non_cargo_id(mine);
    let (their_pos, their_flags) = split_non_cargo_id(theirs);
    if mine_pos.is_empty() || mine_pos != their_pos {
        return false;
    }
    if !mine_flags.is_subset(&their_flags) {
        return false;
    }
    let mut extra = their_flags.difference(&mine_flags).peekable();
    extra.peek().is_some() && extra.all(|tok| is_known_narrowing_token(tok))
}

fn maven_prop_enabled(lower_tok: &str, prop: &str) -> bool {
    let Some(rest) = lower_tok.strip_prefix("-d") else {
        return false;
    };
    rest == prop
        || rest
            .strip_prefix(prop)
            .and_then(|s| s.strip_prefix('='))
            .is_some_and(|val| !val.eq_ignore_ascii_case("false") && val != "0")
}

fn maven_skip_or_ignore_prop(lower_tok: &str) -> bool {
    const SKIP_PROPS: &[&str] = &[
        "skiptests",
        "skipits",
        "skiputs",
        "skip.tests",
        "skip.its",
        "skip.integration.tests",
        "skip.unit.tests",
        "maven.test.skip",
        "maven.test.skip.exec",
        "surefire.skip",
        "surefire.skipexec",
        "failsafe.skip",
        "failsafe.skipexec",
        "failsafe.skipits",
        "maven.test.failure.ignore",
        "testfailureignore",
    ];
    if SKIP_PROPS
        .iter()
        .any(|prop| maven_prop_enabled(lower_tok, prop))
        || lower_tok
            .strip_prefix("-dexcludedgroups=")
            .is_some_and(|v| !v.is_empty())
    {
        return true;
    }
    if let Some(rest) = lower_tok.strip_prefix("-d") {
        let (key, val) = match rest.split_once('=') {
            Some((k, v)) => (k, Some(v)),
            None => (rest, None),
        };
        if (key.starts_with("surefire.skip") || key.starts_with("failsafe.skip"))
            && key != "surefire.skipafterfailurecount"
            && key != "failsafe.skipafterfailurecount"
            && val.is_none_or(|v| !v.eq_ignore_ascii_case("false") && v != "0")
        {
            return true;
        }
    }
    false
}

fn gradle_excluded_task_skips_tests(raw_task: &str) -> bool {
    let trimmed = raw_task.trim();
    if trimmed.is_empty() {
        return false;
    }
    let leaf = trimmed
        .rsplit(':')
        .find(|s| !s.is_empty())
        .unwrap_or(trimmed);
    let lower = leaf.to_ascii_lowercase();
    let stripped = lower.trim_matches('*');
    matches!(stripped, "test" | "tests" | "check" | "integrationtest")
        || lower.ends_with("test")
        || lower.ends_with("tests")
        || lower.ends_with("check")
        || stripped.ends_with("test")
        || stripped.ends_with("tests")
        || stripped.ends_with("check")
}

fn unpack_embedded_runner_flags(token: &str) -> Option<(&'static str, String)> {
    if let Some((name, raw_val)) = token.split_once('=') {
        let runner = match name {
            "GOFLAGS" => Some("go"),
            "PYTEST_ADDOPTS" => Some("pytest"),
            "MAVEN_OPTS" | "JAVA_TOOL_OPTIONS" => Some("mvn"),
            "GRADLE_OPTS" => Some("gradle"),
            "NODE_OPTIONS" => Some("node"),
            _ => None,
        };
        if let Some(runner) = runner {
            return Some((runner, unquote_assignment_val(raw_val)));
        }
    }
    let opt_raw = token
        .strip_prefix("-o=")
        .or_else(|| token.strip_prefix("--override-ini="))
        .or_else(|| {
            token
                .strip_prefix("-o")
                .filter(|rest| rest.trim_start_matches(['"', '\'']).starts_with("addopts"))
        })?;
    let inner = unquote_assignment_val(opt_raw);
    let after_addopts = inner
        .trim_start()
        .strip_prefix("addopts")?
        .trim_start()
        .strip_prefix('=')?;
    Some(("pytest", unquote_assignment_val(after_addopts)))
}

/// Whether `token` strictly narrows a non-cargo test suite (so a passing
/// unrestricted run covers a failure carrying only narrowing tokens, while a
/// narrowed pass never clears the unrestricted suite). Positional package /
/// directory selectors (`./...`, `./pkg`), config flags (`-c=…`), and
/// workspace flags (`--workspaces`, `--recursive`, `--filter=…`,
/// `--projects=…`) are NOT narrowers.
fn is_known_narrowing_token(token: &str) -> bool {
    is_known_narrowing_token_at_depth(token, 0)
}

fn is_known_narrowing_token_at_depth(token: &str, depth: usize) -> bool {
    if let Some((sub_runner, raw_flags)) = (depth < 4)
        .then(|| unpack_embedded_runner_flags(token))
        .flatten()
    {
        let raw_words = split_shell_words_unquoted(&raw_flags);
        if raw_words.is_empty() {
            return false;
        }
        let inner_words: Vec<String> = raw_words
            .into_iter()
            .filter(|w| {
                !matches!(sub_runner, "mvn" | "gradle")
                    || !(w.starts_with("-Xmx")
                        || w.starts_with("-Xms")
                        || w.starts_with("-Xss")
                        || w.starts_with("-XX:")
                        || matches!(w.as_str(), "-ea" | "-da" | "-server" | "-client"))
            })
            .collect();
        if inner_words.is_empty() {
            return true;
        }
        let inner_refs: Vec<&str> = inner_words.iter().map(String::as_str).collect();
        let (inner_pos, inner_kept) = collect_non_cargo_tokens(sub_runner, &inner_refs);
        if !inner_pos.is_empty() {
            return false;
        }
        if inner_kept.is_empty() {
            // Only cosmetic runner flags were inside the env/addopts value;
            // if gradle/java carried JVM `-D` flags, verify those too.
            if sub_runner == "gradle" {
                return inner_words.iter().all(|w| {
                    let lower = w.to_ascii_lowercase();
                    !w.starts_with("-D")
                        || lower.starts_with("-dtest=")
                        || lower.starts_with("-dtest.single=")
                        || lower.starts_with("-dit.test=")
                        || maven_skip_or_ignore_prop(&lower)
                });
            }
            return true;
        }
        return inner_kept
            .iter()
            .all(|f| is_known_narrowing_token_at_depth(f, depth + 1));
    }
    if matches!(
        token,
        "-c" | "--lf"
            | "--last-failed"
            | "--ff"
            | "--failed-first"
            | "--sw"
            | "--stepwise"
            | "--stepwise-skip"
            | "-short"
            | "--onlychanged"
            | "--only-changed"
            | "--onlyChanged"
            | "--changed"
            | "--onlyFailures"
            | "--findRelatedTests"
            | "--runTestsByPath"
            | "--only"
            | "--test-only"
            | "-i"
            | "--invert"
            | "-x"
            | "--exitfirst"
            | "-b"
            | "--bail"
            | "--passWithNoTests"
            | "--collect-only"
            | "--collectonly"
            | "--co"
            | "--listTests"
            | "--list-tests"
            | "--list"
            | "--no-run"
            | "--dry-run"
    ) {
        return true;
    }
    if token.starts_with("-k=")
        || token.starts_with("-m=")
        || token.starts_with("--ignore=")
        || token.starts_with("--ignore-glob=")
        || token.starts_with("--deselect=")
        || token.starts_with("--maxfail=")
        || token.starts_with("-run=")
        || token.starts_with("--run=")
        || token.starts_with("-skip=")
        || token.starts_with("--skip=")
        || token.starts_with("-list=")
        || token.starts_with("--tests=")
        || token.starts_with("-x=")
        || token.starts_with("--exclude-task=")
        || token.starts_with("-t=")
        || token.starts_with("--testNamePattern=")
        || token.starts_with("--test-name-pattern=")
        || token.starts_with("--test-skip-pattern=")
        || token.starts_with("--testPathPattern=")
        || token.starts_with("--testPathPatterns=")
        || token.starts_with("--testPathIgnorePatterns=")
        || token.starts_with("--grep=")
        || token.starts_with("--fgrep=")
        || token.starts_with("--exclude=")
        || token.starts_with("--spec=")
        || token.starts_with("--changedSince=")
        || token.starts_with("--shard=")
        || token.starts_with("--test-shard=")
        || token.starts_with("--testMatch=")
        || token.starts_with("--testRegex=")
        || token.starts_with("--bail=")
    {
        return true;
    }
    let lower = token.to_ascii_lowercase();
    lower.starts_with("-dtest=")
        || lower.starts_with("-dtest.single=")
        || lower.starts_with("-dit.test=")
        || lower.starts_with("-dgroups=")
        || lower.starts_with("-dexcludedgroups=")
        || maven_skip_or_ignore_prop(&lower)
}

fn token_skips_requested_tests(runner: &str, tok: &str, depth: usize) -> bool {
    if let Some((sub_runner, raw_flags)) = (depth < 4)
        .then(|| unpack_embedded_runner_flags(tok))
        .flatten()
    {
        let inner_words = split_shell_words_unquoted(&raw_flags);
        let inner_refs: Vec<&str> = inner_words.iter().map(String::as_str).collect();
        let (_inner_pos, inner_kept) = collect_non_cargo_tokens(sub_runner, &inner_refs);
        if inner_words
            .iter()
            .any(|w| token_skips_requested_tests(sub_runner, w, depth + 1))
            || inner_kept
                .iter()
                .any(|f| token_skips_requested_tests(sub_runner, f, depth + 1))
        {
            return true;
        }
    }
    let is_go = runner == "go";
    let is_make = matches!(runner, "make" | "gmake");
    let is_dotnet = runner == "dotnet";
    if is_go
        && (tok == "-c"
            || (tok.starts_with("-c=") && !tok.eq_ignore_ascii_case("-c=false"))
            || tok == "-n"
            || tok == "-run=^$"
            || tok.starts_with("-list="))
    {
        return true;
    }
    if is_make && matches!(tok, "-n" | "--just-print" | "--recon") {
        return true;
    }
    if is_dotnet && tok == "-t" {
        return true;
    }
    if runner.eq_ignore_ascii_case("ctest")
        && (tok == "-N"
            || (tok.starts_with('-')
                && !tok.starts_with("--")
                && tok.len() > 1
                && tok[1..].chars().all(|c| matches!(c, 'N' | 'V' | 'Q'))
                && tok[1..].contains('N')))
    {
        return true;
    }
    if matches!(
        tok,
        "--no-run"
            | "--collect-only"
            | "--collectonly"
            | "--co"
            | "--dry-run"
            | "--show-only"
            | "--listTests"
            | "--list-tests"
            | "--list"
            | "--clearCache"
    ) || tok.to_ascii_lowercase().starts_with("--show-only=")
    {
        return true;
    }
    if tok
        .strip_prefix("-x=")
        .or_else(|| tok.strip_prefix("--exclude-task="))
        .is_some_and(gradle_excluded_task_skips_tests)
    {
        return true;
    }
    if matches!(
        tok,
        "--ignore"
            | "--ignore-glob"
            | "--deselect"
            | "--testPathIgnorePatterns"
            | "--skip"
            | "-skip"
            | "--exclude"
            | "--test-skip-pattern"
    ) || tok.starts_with("--ignore=")
        || tok.starts_with("--ignore-glob=")
        || tok.starts_with("--deselect=")
        || tok.starts_with("--testPathIgnorePatterns=")
        || tok.starts_with("--exclude=")
        || tok.starts_with("--test-skip-pattern=")
        || tok.starts_with("-skip=")
        || tok.starts_with("--skip=")
    {
        return true;
    }
    let lower = tok.to_ascii_lowercase();
    maven_skip_or_ignore_prop(&lower)
}

/// Whether `check_id` carries compile-only / skipped-test / test-exclusion /
/// dry-run flags that prevented requested tests from running (`go test -c`,
/// `GOFLAGS=-c go test`, `mvn test -DskipTests`, `mvn verify -DskipITs`,
/// `mvn test -Dsurefire.skip=true`, `gradle test -x=:test`,
/// `pytest --ignore=e2e`, `PYTEST_ADDOPTS=--ignore=e2e pytest`,
/// `pytest -o addopts=--ignore=e2e`, `jest --testPathIgnorePatterns=e2e`,
/// `pytest --collect-only`, `--no-run`, `--dry-run`).
pub fn check_id_skips_requested_tests(check_id: &str) -> bool {
    let tokens = split_shell_words_unquoted(check_id);
    let Some(first) = tokens.first() else {
        return false;
    };
    let runner = first.as_str();
    let is_ctest = runner
        .rsplit('/')
        .next()
        .unwrap_or(runner)
        .eq_ignore_ascii_case("ctest");
    let mut idx = 1usize;
    while let Some(tok) = tokens.get(idx).map(String::as_str) {
        if is_ctest && tok == "--" {
            break;
        }
        if is_ctest {
            let lower = tok.to_ascii_lowercase();
            if matches!(
                tok,
                "-C" | "-R"
                    | "-E"
                    | "-L"
                    | "-LE"
                    | "-I"
                    | "-D"
                    | "-M"
                    | "-T"
                    | "-S"
                    | "-SP"
                    | "-O"
                    | "-A"
                    | "-j"
            ) || matches!(
                lower.as_str(),
                "--build-config"
                    | "--tests-regex"
                    | "--exclude-regex"
                    | "--label-regex"
                    | "--label-exclude"
                    | "--output-log"
                    | "--parallel"
                    | "--timeout"
                    | "--test-dir"
            ) {
                idx += 2;
                continue;
            }
        }
        if token_skips_requested_tests(runner, tok, 0) {
            return true;
        }
        idx += 1;
    }
    false
}

/// Partition non-cargo runner arguments into positional targets/subcommands and
/// canonicalized scope / narrowing / exclusion / skip-test flags. Only known
/// cosmetic output and parallelism flags (`-q`, `-v`, `-count=1`,
/// `--runInBand`, …) are dropped; every selection, exclusion, skip, config, or
/// unrecognized flag is retained (fail-closed) so narrower or test-skipping
/// invocations can never collapse onto the unrestricted check identity.
fn collect_non_cargo_tokens(runner: &str, args: &[&str]) -> (Vec<String>, Vec<String>) {
    let effective_runner = if matches!(
        runner,
        "npx" | "pnpx" | "bunx" | "uv" | "poetry" | "pipenv" | "hatch" | "pdm" | "bundle"
    ) {
        args.iter()
            .copied()
            .find(|w| {
                matches!(
                    *w,
                    "pytest" | "unittest" | "jest" | "vitest" | "mocha" | "rspec" | "phpunit"
                )
            })
            .unwrap_or(runner)
    } else {
        runner
    };
    let is_js_runner = matches!(
        effective_runner,
        "jest" | "vitest" | "mocha" | "npm" | "pnpm" | "yarn" | "npx" | "bun" | "bunx" | "pnpx"
    );
    let is_bourne_shell = matches!(effective_runner, "bash" | "sh" | "zsh" | "dash");
    let is_pytest_or_script =
        effective_runner == "pytest" || effective_runner.starts_with("python") || is_bourne_shell;

    let mut positionals = Vec::new();
    let mut kept_flags = Vec::new();
    let mut iter = args.iter().copied().peekable();
    while let Some(word) = iter.next() {
        if word == "--" {
            continue;
        }
        if !word.starts_with('-') || word == "-" {
            if is_bourne_shell
                && word.len() > 1
                && word.starts_with('+')
                && word[1..].chars().all(|c| c.is_ascii_alphabetic())
            {
                if matches!(word, "+o" | "+O") || word.ends_with('o') || word.ends_with('O') {
                    let v = flag_value(None, &mut iter);
                    kept_flags.push(format_env_assignment(word, v));
                } else {
                    kept_flags.push(word.to_string());
                }
                continue;
            }
            positionals.push(word.to_string());
            continue;
        }
        if matches!(effective_runner, "mvn" | "mvnw") {
            if let Some(prop) = word.strip_prefix("-D") {
                let lower = prop.to_ascii_lowercase();
                if matches!(
                    lower.as_str(),
                    "skiptests=false"
                        | "skipits=false"
                        | "skiputs=false"
                        | "skip.tests=false"
                        | "skip.its=false"
                        | "skip.integration.tests=false"
                        | "skip.unit.tests=false"
                        | "maven.test.skip=false"
                        | "maven.test.skip.exec=false"
                        | "surefire.skip=false"
                        | "surefire.skipexec=false"
                        | "failsafe.skip=false"
                        | "failsafe.skipexec=false"
                        | "failsafe.skipits=false"
                        | "maven.test.failure.ignore=false"
                        | "testfailureignore=false"
                ) || ((lower.starts_with("surefire.skip") || lower.starts_with("failsafe.skip"))
                    && lower.ends_with("=false"))
                {
                    continue;
                }
                if maven_skip_or_ignore_prop(&format!("-d{lower}"))
                    || lower.starts_with("test=")
                    || lower.starts_with("it.test=")
                    || lower.starts_with("groups=")
                    || lower.starts_with("excludedgroups=")
                    || lower.starts_with("surefire.")
                    || lower.starts_with("failsafe.")
                    || lower.starts_with("failifnotests=")
                {
                    kept_flags.push(word.to_string());
                }
                continue;
            }
            if word.len() > 2 && word.starts_with("-P") && !word.starts_with("-P=") {
                kept_flags.push(format!("-P={}", &word[2..]));
                continue;
            }
        }

        // Pytest combined short output-only flags (`-sv`, `-vv`, `-qv`, `-ra`,
        // `-rfE`, …) are cosmetic and dropped before short-flag splitting.
        if effective_runner == "pytest"
            && !word.contains('=')
            && word.starts_with('-')
            && !word.starts_with("--")
            && word.len() > 1
        {
            let tail = &word[1..];
            if tail.chars().all(|c| matches!(c, 'v' | 'q' | 's')) {
                continue;
            }
            if tail.starts_with('r') && tail.len() > 1 {
                continue;
            }
        }
        // Attached short options (`-klogin`, `-oaddopts=--ignore=e2e`,
        // `-oaddopts=--co`, `-mslow`, `-cpytest.ini`, `-pcore`, …) must split
        // BEFORE `word.split_once('=')`, because values like `addopts=--ignore=e2e`
        // contain `=` after the 2-char flag (`S3-2`).
        let word_head = word.split('=').next().unwrap_or(word);
        let (flag, inline_value) = if effective_runner != "go"
            && word.len() > 2
            && word.starts_with('-')
            && !word.starts_with("--")
            && word.is_char_boundary(2)
            && !word[2..].starts_with('=')
            && !matches!(
                word_head,
                "-short"
                    | "-race"
                    | "-ws"
                    | "-pl"
                    | "-am"
                    | "-amd"
                    | "-ntp"
                    | "-nsu"
                    | "-run"
                    | "-skip"
                    | "-list"
                    | "-bench"
                    | "-tags"
                    | "-fuzz"
                    | "-count"
                    | "-timeout"
                    | "-parallel"
                    | "-cpu"
                    | "-covermode"
                    | "-coverprofile"
                    | "-coverpkg"
                    | "-memprofile"
                    | "-cpuprofile"
                    | "-blockprofile"
                    | "-mutexprofile"
                    | "-trace"
                    | "-outputdir"
                    | "-json"
                    | "-cover"
            )
            && (matches!(&word[..2], "-w" | "-F" | "-k" | "-x" | "-p" | "-P" | "-C")
                || (&word[..2] == "-c"
                    && matches!(
                        effective_runner,
                        "pytest" | "jest" | "vitest" | "mocha" | "gradle" | "gradlew"
                    ))
                || (&word[..2] == "-m" && is_pytest_or_script)
                || (&word[..2] == "-o" && is_pytest_or_script)
                || (&word[..2] == "-O" && is_bourne_shell))
        {
            (&word[..2], Some(&word[2..]))
        } else {
            match word.split_once('=') {
                Some((f, v)) => (f, Some(v)),
                None => (word, None),
            }
        };

        match flag {
            "-c" if effective_runner == "go" => {
                if inline_value.is_some_and(|v| v.eq_ignore_ascii_case("false")) {
                    continue;
                }
                match inline_value {
                    Some(v) => kept_flags.push(format!("-c={v}")),
                    None => kept_flags.push("-c".to_string()),
                }
            }
            "-c" | "--config" | "--config-file"
                if effective_runner == "pytest"
                    || is_js_runner
                    || matches!(effective_runner, "gradle" | "gradlew") =>
            {
                let v = flag_value(inline_value, &mut iter);
                kept_flags.push(format!("-c={v}"));
            }
            "--settings-file" if matches!(effective_runner, "gradle" | "gradlew") => {
                let v = flag_value(inline_value, &mut iter);
                kept_flags.push(format!("-c={v}"));
            }
            "-c" | "--lax-checksums" | "-C" | "--strict-checksums"
                if matches!(effective_runner, "mvn" | "mvnw") => {}
            "-list" | "--list" if effective_runner == "go" => {
                let v = flag_value(inline_value, &mut iter);
                kept_flags.push(format!("-list={v}"));
            }
            "-C" | "-R" | "-E" | "-L" | "-LE" | "-I" | "-D" | "-M" | "-T" | "-S" | "-SP" | "-O"
            | "-A" | "-j" | "--build-config" | "--tests-regex" | "--exclude-regex"
            | "--label-regex" | "--label-exclude" | "--output-log" | "--parallel" | "--timeout"
            | "--test-dir"
                if effective_runner.eq_ignore_ascii_case("ctest") =>
            {
                let v = flag_value(inline_value, &mut iter);
                kept_flags.push(format!("{flag}={v}"));
            }
            "--lf" | "--last-failed" | "--ff" | "--failed-first" | "--sw" | "--stepwise"
            | "--stepwise-skip" | "-short" | "--onlychanged" | "--only-changed"
            | "--onlyChanged" | "--changed" | "--onlyFailures" | "--findRelatedTests"
            | "--runTestsByPath" | "--only" | "--test-only" | "--invert" | "--check"
            | "--no-run" | "--collect-only" | "--collectonly" | "--co" | "--dry-run"
            | "--listTests" | "--list-tests" | "--list" | "--clearCache" | "--passWithNoTests"
            | "--bail" | "--exitfirst" | "-race" | "--test" => match inline_value {
                Some(v) => kept_flags.push(format!("{flag}={v}")),
                None => kept_flags.push(flag.to_string()),
            },
            "-o" if is_js_runner => {
                kept_flags.push("--onlyChanged".to_string());
            }
            "-i" if is_js_runner => {
                kept_flags.push("-i".to_string());
            }
            "-i" | "--info" if matches!(effective_runner, "gradle" | "gradlew") => {}
            "-b" if is_js_runner => match inline_value {
                Some(v) => kept_flags.push(format!("-b={v}")),
                None => kept_flags.push("-b".to_string()),
            },
            "-b" | "--build-file" if matches!(effective_runner, "gradle" | "gradlew") => {
                let v = flag_value(inline_value, &mut iter);
                kept_flags.push(format!("-b={v}"));
            }
            "-f" if matches!(
                effective_runner,
                "jest" | "npm" | "pnpm" | "yarn" | "npx" | "bun"
            ) =>
            {
                kept_flags.push("-f".to_string());
            }
            "-f" | "--fgrep" if effective_runner == "mocha" => {
                let v = flag_value(inline_value, &mut iter);
                kept_flags.push(format!("--fgrep={v}"));
            }
            "-f" | "--file" if matches!(effective_runner, "mvn" | "mvnw" | "make" | "gmake") => {
                let v = flag_value(inline_value, &mut iter);
                kept_flags.push(format!("-f={v}"));
            }
            "-n" if matches!(
                effective_runner,
                "make" | "gmake" | "go" | "bash" | "sh" | "zsh" | "dash"
            ) =>
            {
                kept_flags.push("-n".to_string());
            }
            "-n" if effective_runner == "pytest" => {
                let _ = flag_value(inline_value, &mut iter);
            }
            "--workspaces" | "-ws" => {
                kept_flags.push("--workspaces".to_string());
            }
            "-r" | "--recursive" if matches!(effective_runner, "pnpm" | "npm" | "yarn" | "bun") => {
                kept_flags.push("--recursive".to_string());
            }
            "-r" if effective_runner == "pytest" => {
                let _ = flag_value(inline_value, &mut iter);
            }
            "-am" | "--also-make" | "-amd" | "--also-make-dependents"
                if matches!(effective_runner, "mvn" | "mvnw") =>
            {
                kept_flags.push(flag.to_string());
            }
            "-w" | "--workspace" => {
                let v = flag_value(inline_value, &mut iter);
                kept_flags.push(format!("--workspace={v}"));
            }
            "-F" | "--filter" => {
                let v = flag_value(inline_value, &mut iter);
                kept_flags.push(format!("--filter={v}"));
            }
            "-pl" | "--projects" => {
                let v = flag_value(inline_value, &mut iter);
                kept_flags.push(format!("--projects={v}"));
            }
            "-P" | "--activate-profiles" if matches!(effective_runner, "mvn" | "mvnw") => {
                let v = flag_value(inline_value, &mut iter);
                kept_flags.push(format!("-P={v}"));
            }
            "-P" | "--project-prop" if matches!(effective_runner, "gradle" | "gradlew") => {
                let v = flag_value(inline_value, &mut iter);
                kept_flags.push(format!("-P={v}"));
            }
            "-p" | "--project" | "--project-dir" => {
                let v = flag_value(inline_value, &mut iter);
                if !matches!(effective_runner, "pytest" | "go") {
                    kept_flags.push(format!("-p={v}"));
                }
            }
            "-x" | "--exclude-task" if matches!(effective_runner, "gradle" | "gradlew") => {
                let v = flag_value(inline_value, &mut iter);
                kept_flags.push(format!("-x={v}"));
            }
            "-x" if effective_runner == "pytest" => {
                kept_flags.push("-x".to_string());
            }
            "-x" if effective_runner == "go" => {}
            "--tests" => {
                let v = flag_value(inline_value, &mut iter);
                kept_flags.push(format!("--tests={v}"));
            }
            "-k" if matches!(effective_runner, "make" | "gmake") => {}
            "-k" => {
                let v = flag_value(inline_value, &mut iter);
                kept_flags.push(format!("-k={v}"));
            }
            "-m" if is_pytest_or_script => {
                let v = flag_value(inline_value, &mut iter);
                kept_flags.push(format!("-m={v}"));
            }
            "--ignore" | "--ignore-glob" | "--deselect" | "--maxfail" | "--rootdir"
            | "--confcutdir" => {
                let v = flag_value(inline_value, &mut iter);
                kept_flags.push(format!("{flag}={v}"));
            }
            "-run" | "--run" if effective_runner == "go" => {
                let v = flag_value(inline_value, &mut iter);
                kept_flags.push(format!("-run={v}"));
            }
            "--run" if is_js_runner && inline_value.is_none() => {}
            "-skip" | "--skip" if effective_runner == "go" => {
                let v = flag_value(inline_value, &mut iter);
                kept_flags.push(format!("-skip={v}"));
            }
            "--skip" => {
                let v = flag_value(inline_value, &mut iter);
                kept_flags.push(format!("--skip={v}"));
            }
            "-bench" | "--bench" | "-tags" | "--tags" | "-fuzz" | "--fuzz"
                if effective_runner == "go" =>
            {
                let v = flag_value(inline_value, &mut iter);
                let canon = flag.trim_start_matches('-');
                kept_flags.push(format!("-{canon}={v}"));
            }
            "-t" if is_js_runner => {
                let v = flag_value(inline_value, &mut iter);
                kept_flags.push(format!("-t={v}"));
            }
            "--testNamePattern"
            | "--test-name-pattern"
            | "--test-skip-pattern"
            | "--testPathPattern"
            | "--testPathPatterns"
            | "--testPathIgnorePatterns"
            | "--grep"
            | "--fgrep"
            | "--exclude"
            | "--spec"
            | "--changedSince"
            | "--selectProjects"
            | "--shard"
            | "--test-shard"
            | "--testMatch"
            | "--testRegex" => {
                let v = flag_value(inline_value, &mut iter);
                kept_flags.push(format!("{flag}={v}"));
            }
            "-g" if is_js_runner => {
                let v = flag_value(inline_value, &mut iter);
                kept_flags.push(format!("--grep={v}"));
            }
            "--cwd" | "-C" => {
                let v = flag_value(inline_value, &mut iter);
                kept_flags.push(format!("{flag}={v}"));
            }
            "-count" | "--count" | "-timeout" | "--timeout" | "-parallel" | "--parallel"
            | "-cpu" | "--cpu" | "-covermode" | "-coverprofile" | "-coverpkg" | "-memprofile"
            | "-cpuprofile" | "-blockprofile" | "-mutexprofile" | "-trace" | "-outputdir"
                if effective_runner == "go" =>
            {
                let _ = flag_value(inline_value, &mut iter);
            }
            "-o" | "--override-ini" if is_pytest_or_script => {
                let v = flag_value(inline_value, &mut iter);
                kept_flags.push(format_env_assignment("-o", v));
            }
            "-O" | "--rcfile" | "--init-file" if is_bourne_shell => {
                let v = flag_value(inline_value, &mut iter);
                kept_flags.push(format_env_assignment(flag, v));
            }
            _ if is_bourne_shell
                && !flag.starts_with("--")
                && flag.len() > 2
                && flag[1..].chars().all(|c| c.is_ascii_alphabetic())
                && (flag.ends_with('o') || flag.ends_with('O')) =>
            {
                let v = flag_value(inline_value, &mut iter);
                kept_flags.push(format_env_assignment(flag, v));
            }
            "--color" | "--tb" | "--capture" | "--show-capture" | "--verbosity" | "--junitxml"
            | "--junit-xml" | "--html" | "--basetemp" | "--log-level" | "--log-cli-level"
            | "--durations" | "--durations-min" | "--dist"
                if effective_runner == "pytest" =>
            {
                let _ = flag_value(inline_value, &mut iter);
            }
            "--maxWorkers" | "--maxConcurrency" | "--reporters" | "--reporter" | "--outputFile"
            | "--cacheDirectory" | "--testTimeout" | "--loglevel"
                if is_js_runner =>
            {
                let _ = flag_value(inline_value, &mut iter);
            }
            "--console" | "--warning-mode" | "--max-workers" | "-g" | "--gradle-user-home"
                if matches!(effective_runner, "gradle" | "gradlew") =>
            {
                let _ = flag_value(inline_value, &mut iter);
            }
            "-T" | "--threads" | "-l" | "--log-file"
                if matches!(effective_runner, "mvn" | "mvnw") =>
            {
                let _ = flag_value(inline_value, &mut iter);
            }
            // Cosmetic output, verbosity, caching, and daemon flags.
            "-q"
            | "--quiet"
            | "--silent"
            | "-v"
            | "-vv"
            | "-vvv"
            | "--verbose"
            | "--no-color"
            | "--no-colors"
            | "--colors"
            | "--color"
            | "--runInBand"
            | "--no-cache"
            | "--ci"
            | "--no-header"
            | "--no-summary"
            | "--showlocals"
            | "--full-trace"
            | "--disable-warnings"
            | "--json"
            | "--cover"
            | "--no-daemon"
            | "--daemon"
            | "--stacktrace"
            | "--full-stacktrace"
            | "--parallel"
            | "--no-parallel"
            | "--build-cache"
            | "--no-build-cache"
            | "--configuration-cache"
            | "--no-configuration-cache"
            | "--rerun-tasks"
            | "--offline"
            | "--scan"
            | "--no-scan"
            | "--refresh-dependencies"
            | "--batch-mode"
            | "--errors"
            | "--debug"
            | "--no-transfer-progress"
            | "--update-snapshots"
            | "--no-snapshot-updates"
            | "--show-version"
            | "--no-coverage"
            | "--coverage"
            | "--expand"
            | "--no-stack-trace"
            | "--forceExit"
            | "--detectOpenHandles" => {}
            "-B" | "-X" | "-e" | "-V" | "-ntp" | "-o" | "-U" | "-nsu"
                if matches!(effective_runner, "mvn" | "mvnw") => {}
            "-d" | "-s" | "-S" if matches!(effective_runner, "gradle" | "gradlew") => {}
            "-s" | "-l" if effective_runner == "pytest" => {}
            "-json" | "-cover" | "-a" if effective_runner == "go" => {}
            // Fail-closed: retain any unrecognized flag so new selection or
            // exclusion flags can never silently collapse onto the base check.
            other => match inline_value {
                Some(v) => kept_flags.push(format!("{other}={v}")),
                None => kept_flags.push(other.to_string()),
            },
        }
    }
    (positionals, kept_flags)
}

/// Outstanding verification failures, one per check identity.
///
/// Replaces a single `Option<VerificationRecord>` slot. With one slot a second
/// failure overwrote the first, so a red `cargo test` followed by a red
/// `pytest` left only one of them, and whichever was dropped could never be
/// cleared or reported. Both the automatic post-edit path and the explicit
/// tool-dispatch path write here, so the two cannot drift apart.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct VerificationLedger {
    outstanding: Vec<VerificationRecord>,
}

impl VerificationLedger {
    /// Record an outcome. A failure replaces the prior result for that same
    /// check; a pass clears only what it actually covers. A failure whose
    /// runner does not exist (a cargo command with no manifest anywhere) is
    /// classified as no-runner, NOT as a failure: the suite never executed,
    /// so nothing is recorded. Retaining it reproduced the Python-task wall —
    /// the meaningless cargo failure blocked completion and a later passing
    /// unittest could not discharge it under its different check identity.
    pub fn record(&mut self, record: VerificationRecord) {
        if !record.passed && record.runner_is_missing() {
            tracing::debug!(
                "verification ledger: {:?} could not run (no runner/project exists) — not recorded as a failure",
                record.check_id
            );
            return;
        }
        if record.passed {
            self.outstanding.retain(|failed| !record.clears(failed));
        } else {
            self.outstanding
                .retain(|prior| !prior.same_check_as(&record));
            self.outstanding.push(record);
        }
    }

    /// The first outstanding failure that should block a task rooted here.
    pub fn blocking(
        &self,
        task_root: &Path,
        current_mutation_sequence: usize,
    ) -> Option<&VerificationRecord> {
        self.outstanding
            .iter()
            .find(|record| record.blocks_completion(task_root, current_mutation_sequence))
    }

    /// The first outstanding model-run failure that predates the latest
    /// mutation and has not been run again since
    /// ([`VerificationRecord::awaits_rerun`]). Not known to be fixed, so a
    /// task rooted here is not known to be green.
    pub fn stale_unresolved(
        &self,
        task_root: &Path,
        current_mutation_sequence: usize,
    ) -> Option<&VerificationRecord> {
        self.outstanding
            .iter()
            .find(|record| record.awaits_rerun(task_root, current_mutation_sequence))
    }

    /// Failures that are real but concern a project outside this task — worth
    /// reporting, never worth blocking on.
    pub fn out_of_scope(&self, task_root: &Path) -> Vec<&VerificationRecord> {
        self.outstanding
            .iter()
            .filter(|record| record.relevance_to(task_root) == Relevance::OutOfScope)
            .collect()
    }

    pub fn outstanding(&self) -> &[VerificationRecord] {
        &self.outstanding
    }

    /// Record whether the outstanding failure at `index` pre-existed the
    /// task. Only the attribution changes; the record stays outstanding.
    pub fn set_attribution(
        &mut self,
        index: usize,
        attribution: super::preexisting_failure::Attribution,
    ) {
        if let Some(record) = self.outstanding.get_mut(index) {
            record.attribution = Some(attribution);
        }
    }

    /// Current-revision failures shown to pre-exist the task, in scope for a
    /// task rooted here: not blocking, and never to be reported as a pass.
    pub fn preexisting(
        &self,
        task_root: &Path,
        current_mutation_sequence: usize,
    ) -> Vec<&VerificationRecord> {
        self.outstanding
            .iter()
            .filter(|record| {
                record.is_preexisting()
                    && !record.is_stale(current_mutation_sequence)
                    && !matches!(
                        record.relevance_to(task_root),
                        Relevance::OutOfScope | Relevance::NoRunner
                    )
            })
            .collect()
    }

    pub fn is_empty(&self) -> bool {
        self.outstanding.is_empty()
    }

    pub fn clear(&mut self) {
        self.outstanding.clear();
    }

    /// Normalize pre-0.9.9 compound `check_id`s and false-positive masked
    /// failure records restored from a checkpoint, and discharge any record
    /// that a later passing verification tool call in the checkpoint's tool
    /// log already covered. Returns true if any record was discharged.
    pub fn normalize_restored(
        &mut self,
        tool_calls: &[crate::checkpoint::ToolCallLog],
        last_successful_verification_mutation_sequence: usize,
    ) -> bool {
        let fallback_root = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
        self.normalize_restored_at(
            tool_calls,
            last_successful_verification_mutation_sequence,
            &fallback_root,
        )
    }

    /// Scope-aware variant of [`Self::normalize_restored`] resolving relative
    /// tool-call working directories against `task_root`.
    pub fn normalize_restored_at(
        &mut self,
        tool_calls: &[crate::checkpoint::ToolCallLog],
        last_successful_verification_mutation_sequence: usize,
        task_root: &Path,
    ) -> bool {
        let before_len = self.outstanding.len();
        self.outstanding.retain(|record| {
            if record.summary.contains(
                "(read from runner output; the pipeline/connector masked the exit status):",
            ) {
                super::tool_dispatch::runner_output_proves_failure(&record.summary)
            } else {
                true
            }
        });
        let mut had_compound_id = false;
        for record in &mut self.outstanding {
            if record.check_id.contains([';', '|', '&']) {
                had_compound_id = true;
                let rerun_cmd = match &record.rerun {
                    Some(super::preexisting_failure::RerunSpec::Tool { args, .. }) => {
                        serde_json::from_str::<serde_json::Value>(args)
                            .ok()
                            .and_then(|v| {
                                v.get("command")
                                    .and_then(|c| c.as_str())
                                    .map(str::to_string)
                            })
                    }
                    _ => None,
                };
                let source = if let Some(cmd) = rerun_cmd.as_deref() {
                    cmd
                } else if !record.command.trim().is_empty()
                    && !matches!(record.command.as_str(), "shell_exec" | "pty_shell")
                {
                    &record.command
                } else {
                    &record.check_id
                };
                let normalized = check_id_for("shell_exec", source);
                if !normalized.is_empty() {
                    record.check_id = normalized;
                }
            }
        }
        if !had_compound_id || self.outstanding.is_empty() {
            return self.outstanding.len() < before_len;
        }

        let mut running_sequence = 0usize;
        let mut logged_failures: Vec<(usize, VerificationRecord)> = Vec::new();
        let mut logged_passes: Vec<(usize, usize, VerificationRecord)> = Vec::new();

        for (idx, call) in tool_calls.iter().enumerate() {
            let args = serde_json::from_str::<serde_json::Value>(&call.arguments)
                .unwrap_or(serde_json::Value::Null);
            if call.success && super::tool_dispatch::tool_call_is_mutating(&call.tool_name, &args) {
                running_sequence += 1;
            }
            let cmd_opt = args.get("command").and_then(|v| v.as_str());
            let is_structured_cargo = matches!(
                call.tool_name.as_str(),
                "cargo_test" | "cargo_check" | "cargo_clippy"
            );
            if cmd_opt.is_none() && !is_structured_cargo {
                continue;
            }
            let cmd = cmd_opt.unwrap_or("");
            let working_dir = resolve_logged_working_dir(&args, cmd, task_root);
            let scope = scope_for_command(&call.tool_name, cmd, &working_dir);
            let call_id = check_id_for(&call.tool_name, cmd);
            let parsed_res = call
                .result
                .as_deref()
                .and_then(|r| serde_json::from_str::<serde_json::Value>(r).ok());
            let exit_code_opt = parsed_res
                .as_ref()
                .and_then(|v| v.get("exit_code").and_then(|c| c.as_i64()));
            let structured_success_zero = is_structured_cargo
                && exit_code_opt.is_none()
                && parsed_res
                    .as_ref()
                    .and_then(|v| v.get("success").and_then(|b| b.as_bool()))
                    == Some(true);
            let json_exit_zero = exit_code_opt == Some(0) || structured_success_zero;
            let output_failed = call
                .result
                .as_deref()
                .is_some_and(super::tool_dispatch::runner_output_proves_failure);

            if !call.success || output_failed || exit_code_opt.is_some_and(|c| c != 0) {
                logged_failures.push((
                    idx,
                    VerificationRecord {
                        check_id: call_id,
                        command: cmd.to_string(),
                        scope,
                        passed: false,
                        mutation_sequence: running_sequence,
                        summary: String::new(),
                        diagnostics: Vec::new(),
                        rerun: None,
                        attribution: None,
                    },
                ));
                continue;
            }

            if !super::tool_dispatch::tool_call_is_verification(&call.tool_name, &call.arguments)
                || !json_exit_zero
                || check_id_skips_requested_tests(&call_id)
            {
                continue;
            }

            let ran_zero_tests = call.result.as_deref().is_none_or(|res_str| {
                super::tool_dispatch::verification_call_ran_no_tests(
                    &call.tool_name,
                    &args,
                    res_str,
                ) || super::tool_dispatch::runner_output_proves_no_tests_ran(res_str)
            });
            if ran_zero_tests {
                continue;
            }

            logged_passes.push((
                idx,
                running_sequence,
                VerificationRecord {
                    check_id: call_id,
                    command: cmd.to_string(),
                    scope,
                    passed: true,
                    mutation_sequence: running_sequence,
                    summary: String::new(),
                    diagnostics: Vec::new(),
                    rerun: None,
                    attribution: None,
                },
            ));
        }

        self.outstanding.retain(|failed| {
            if last_successful_verification_mutation_sequence < failed.mutation_sequence {
                return true;
            }
            let last_fail_idx = logged_failures
                .iter()
                .rev()
                .find(|(_, f_rec)| {
                    f_rec.same_scope_as(failed)
                        && comparable_id(&f_rec.check_id) == comparable_id(&failed.check_id)
                })
                .map(|(idx, _)| *idx);

            let covered_by_later_pass =
                logged_passes.iter().any(|(pass_idx, pass_seq, pass_rec)| {
                    if *pass_seq < failed.mutation_sequence {
                        return false;
                    }
                    let post_failure_ordered = match last_fail_idx {
                        Some(f_idx) => *pass_idx > f_idx,
                        None => *pass_seq > failed.mutation_sequence,
                    };
                    post_failure_ordered && pass_rec.clears(failed)
                });
            !covered_by_later_pass
        });
        self.outstanding.len() < before_len
    }
}

fn resolve_logged_working_dir(
    args: &serde_json::Value,
    command: &str,
    default_dir: &Path,
) -> PathBuf {
    let mut dir = if let Some(cwd_str) = args.get("cwd").and_then(|c| c.as_str()) {
        let p = Path::new(cwd_str);
        if p.is_absolute() {
            p.to_path_buf()
        } else {
            default_dir.join(p)
        }
    } else {
        default_dir.to_path_buf()
    };

    let trimmed = command.trim_start();
    if let Some(rest) = trimmed.strip_prefix("cd ") {
        let end = rest
            .find("&&")
            .or_else(|| rest.find(';'))
            .unwrap_or(rest.len());
        let cd_arg = rest[..end].trim().trim_matches(|c| c == '"' || c == '\'');
        let resolved_arg = if let Some(inner) = cd_arg
            .strip_prefix("$(dirname ")
            .and_then(|s| s.strip_suffix(')'))
        {
            let target = inner.trim().trim_matches(|c| c == '"' || c == '\'');
            if !target.contains('$') && !target.contains('`') {
                Path::new(target)
                    .parent()
                    .map(|p| p.to_string_lossy().into_owned())
                    .unwrap_or_default()
            } else {
                String::new()
            }
        } else if cd_arg.contains('$') || cd_arg.contains('`') || cd_arg == "." || cd_arg == "./" {
            String::new()
        } else {
            cd_arg.to_string()
        };
        if !resolved_arg.is_empty() && resolved_arg != "." {
            let p = Path::new(&resolved_arg);
            if p.is_absolute() {
                dir = p.to_path_buf();
            } else {
                dir = dir.join(p);
            }
        }
    }

    dir
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    /// A Python project nested inside a Rust project, as the reproduction has.
    fn nested() -> (tempfile::TempDir, PathBuf, PathBuf) {
        let tmp = tempfile::tempdir().expect("tempdir");
        let parent = tmp.path().to_path_buf();
        fs::write(parent.join("Cargo.toml"), "[package]\nname=\"p\"\n").unwrap();
        let py = parent.join("pyproj");
        fs::create_dir_all(&py).unwrap();
        (tmp, parent, py)
    }

    fn record(
        command: &str,
        root: Option<&Path>,
        cwd: &Path,
        passed: bool,
        seq: usize,
    ) -> VerificationRecord {
        VerificationRecord {
            check_id: check_id_for(command, command),
            command: command.to_string(),
            scope: VerificationScope {
                working_dir: cwd.to_path_buf(),
                project_root: root.map(Path::to_path_buf),
                runner_exists: None,
            },
            passed,
            mutation_sequence: seq,
            diagnostics: Vec::new(),
            rerun: None,
            attribution: None,
            summary: format!("{command} result"),
        }
    }

    #[test]
    fn cargo_resolves_the_enclosing_manifest_not_the_working_directory() {
        // This upward walk is the whole mechanism: run from pyproj, cargo finds
        // the PARENT manifest and reports failures from a project the task is
        // not working on.
        let (_tmp, parent, py) = nested();
        assert_eq!(
            cargo_project_root(&py).map(|p| p.canonicalize().unwrap()),
            Some(parent.canonicalize().unwrap())
        );
        assert!(
            !cargo_applies_to_task(&py),
            "a Python task must not be offered cargo checks belonging to its parent"
        );
        assert!(
            cargo_applies_to_task(&parent),
            "the Rust project itself still qualifies"
        );
    }

    #[test]
    fn python_passes_and_an_unrelated_parent_rust_build_fails() {
        // Acceptance row 1: the task can complete.
        let (_tmp, parent, py) = nested();
        let foreign = record("cargo_check", Some(&parent), &py, false, 1);
        assert_eq!(foreign.relevance_to(&py), Relevance::OutOfScope);
        assert!(
            !foreign.blocks_completion(&py, 1),
            "a failure in the enclosing workspace must not block the nested task"
        );
    }

    #[test]
    fn a_relevant_failing_test_blocks_completion() {
        // Acceptance row 2.
        let (_tmp, _parent, py) = nested();
        let own = record("python3 -m unittest", Some(&py), &py, false, 1);
        assert_eq!(own.relevance_to(&py), Relevance::InScope);
        assert!(own.blocks_completion(&py, 1));
    }

    #[test]
    fn an_unrelated_green_check_does_not_erase_a_relevant_failure() {
        // Acceptance row 3, and the mirror of the blocking bug: the previous
        // code cleared the single stored failure on ANY success.
        let (_tmp, parent, py) = nested();
        let relevant_failure = record("python3 -m unittest", Some(&py), &py, false, 1);
        let foreign_green = record("cargo_check", Some(&parent), &py, true, 1);
        assert!(
            !foreign_green.clears(&relevant_failure),
            "a green check in another project must not clear this task's failure"
        );
        assert!(relevant_failure.blocks_completion(&py, 1), "still blocked");

        let own_green = record("python3 -m unittest", Some(&py), &py, true, 1);
        assert!(
            own_green.clears(&relevant_failure),
            "a green run in the same scope does clear it"
        );
    }

    #[test]
    fn a_result_taken_before_the_latest_edit_is_stale() {
        // Acceptance row 4.
        let (_tmp, _parent, py) = nested();
        let earlier = record("python3 -m unittest", Some(&py), &py, false, 3);
        assert!(!earlier.is_stale(3));
        assert!(earlier.is_stale(4), "an edit after the run makes it stale");
        assert!(
            !earlier.blocks_completion(&py, 4),
            "a stale failure describes a tree that no longer exists"
        );
    }

    #[test]
    fn a_stale_model_run_failure_awaits_a_rerun_until_the_same_check_passes() {
        // Stale is not resolved: the edit that outdated the failure may not
        // have fixed it, and nothing says so until the check runs again.
        let (_tmp, _parent, py) = nested();
        let mut failed = record("python3 -m unittest", Some(&py), &py, false, 1);
        failed.rerun = Some(crate::agent::preexisting_failure::RerunSpec::Tool {
            name: "shell_exec".to_string(),
            args: r#"{"command":"python3 -m unittest"}"#.to_string(),
        });
        assert!(
            !failed.awaits_rerun(&py, 1),
            "at its own revision the failure is current and blocks instead"
        );
        assert!(failed.awaits_rerun(&py, 2));

        let mut ledger = VerificationLedger::default();
        ledger.record(failed.clone());
        ledger.record(record(
            "python3 -m py_compile app.py",
            Some(&py),
            &py,
            true,
            2,
        ));
        assert!(
            ledger.blocking(&py, 2).is_none(),
            "the staleness rule stands: a stale failure does not block"
        );
        assert_eq!(
            ledger.stale_unresolved(&py, 2).map(|r| r.check_id.as_str()),
            Some("python3 -m unittest"),
            "a pass of a different check on the new tree does not resolve it"
        );
        ledger.record(record("python3 -m unittest", Some(&py), &py, true, 2));
        assert!(
            ledger.stale_unresolved(&py, 2).is_none(),
            "the same check passing on the new tree does"
        );

        // A post-edit gate failure is re-run on the final tree by the gate's
        // own recheck, not demanded through this path; a failure that cannot
        // be re-run is not demanded either.
        let mut gate = record("gate:test", Some(&py), &py, false, 1);
        gate.rerun = Some(crate::agent::preexisting_failure::RerunSpec::PostEditGate {
            paths: vec!["app.py".to_string()],
            check_type: "test".to_string(),
        });
        assert!(!gate.awaits_rerun(&py, 2));
        let unrunnable = record("python3 -m unittest", Some(&py), &py, false, 1);
        assert!(!unrunnable.awaits_rerun(&py, 2));
    }

    #[test]
    fn a_task_that_includes_both_projects_keeps_both_checks() {
        // Acceptance row 5: rooted at the parent, the Rust failure is in scope.
        let (_tmp, parent, py) = nested();
        let rust = record("cargo_check", Some(&parent), &parent, false, 1);
        let python = record("python3 -m unittest", Some(&py), &py, false, 1);
        assert_eq!(rust.relevance_to(&parent), Relevance::InScope);
        assert_eq!(python.relevance_to(&parent), Relevance::InScope);
        assert!(rust.blocks_completion(&parent, 1));
        assert!(python.blocks_completion(&parent, 1));
    }

    #[test]
    fn an_unestablished_scope_still_blocks() {
        // Unknown is not permission. A failure whose project cannot be resolved
        // must not be waved through just because it cannot be attributed.
        let (_tmp, _parent, py) = nested();
        let opaque = record("make check", None, &py, false, 1);
        assert_eq!(opaque.relevance_to(&py), Relevance::Unknown);
        assert!(opaque.blocks_completion(&py, 1));
    }

    #[test]
    fn a_pass_clears_its_own_failure_even_when_no_project_can_be_resolved() {
        // Requiring a resolvable root meant an unresolvable scope could never
        // be cleared, so the agent could never finish. Unknown == unknown.
        let (_tmp, _parent, py) = nested();
        let failed = record("make check", None, &py, false, 1);
        let passed = record("make check", None, &py, true, 1);
        assert!(passed.clears(&failed));
    }

    #[test]
    fn a_sibling_project_is_not_silently_dismissed() {
        // Out-of-scope is reserved for projects that ENCLOSE the task, which is
        // the case that can be established. A sibling is Unknown, and blocks.
        // (Uses a non-cargo check: a cargo sibling of a task WITHOUT its own
        // Cargo.toml is out of scope — see the non-Rust tests below.)
        let (_tmp, parent, py) = nested();
        let sibling = parent.join("other");
        fs::create_dir_all(&sibling).unwrap();
        let record = record("make check", Some(&sibling), &py, false, 1);
        assert_eq!(record.relevance_to(&py), Relevance::Unknown);
        assert!(record.blocks_completion(&py, 1));
    }

    #[test]
    fn a_cargo_sibling_of_a_rust_task_still_blocks() {
        // A Rust task (manifest at its root) keeps the strict rule: a cargo
        // failure it cannot attribute is Unknown, and blocks.
        let (_tmp, parent, _py) = nested();
        let task = parent.join("rust_task");
        fs::create_dir_all(&task).unwrap();
        fs::write(task.join("Cargo.toml"), "[package]\nname=\"t\"\n").unwrap();
        let sibling = parent.join("other");
        fs::create_dir_all(&sibling).unwrap();
        let record = record("cargo_check", Some(&sibling), &task, false, 1);
        assert_eq!(record.relevance_to(&task), Relevance::Unknown);
        assert!(record.blocks_completion(&task, 1));
    }

    #[test]
    fn cargo_failures_never_block_a_task_without_a_cargo_manifest() {
        // Non-Rust task root (no Cargo.toml): a cargo_* failure from a sibling
        // or unrelated project is out of scope -- reported, never blocking --
        // whichever way the record was built.
        let (_tmp, parent, py) = nested();
        let sibling = parent.join("other");
        fs::create_dir_all(&sibling).unwrap();
        fs::write(sibling.join("Cargo.toml"), "[package]\nname=\"o\"\n").unwrap();

        // Old-checkpoint shape: runner_exists unknown, identified by check id.
        let legacy = record("cargo_test", Some(&sibling), &py, false, 1);
        assert!(legacy.is_cargo_check());
        assert_eq!(legacy.relevance_to(&py), Relevance::OutOfScope);
        assert!(!legacy.blocks_completion(&py, 1));

        // Live shape: scope_for_command run from the sibling directory.
        let live = VerificationRecord {
            check_id: check_id_for("cargo_test", ""),
            command: "cargo_test".to_string(),
            scope: scope_for_command("cargo_test", "", &sibling),
            passed: false,
            mutation_sequence: 1,
            diagnostics: Vec::new(),
            rerun: None,
            attribution: None,
            summary: "cargo_test failed".to_string(),
        };
        assert_eq!(live.scope.runner_exists, Some(true));
        assert_eq!(live.relevance_to(&py), Relevance::OutOfScope);

        let mut ledger = VerificationLedger::default();
        ledger.record(live);
        ledger.record(legacy);
        assert!(ledger.blocking(&py, 1).is_none(), "nothing cargo blocks");
        assert_eq!(ledger.out_of_scope(&py).len(), 2, "but both are reported");

        // A non-cargo failure in the same place is untouched: still blocks.
        let other = record("make check", Some(&sibling), &py, false, 1);
        assert!(other.blocks_completion(&py, 1));
    }

    /// A Python-only workspace: NO Cargo.toml anywhere in the ancestry.
    fn python_only() -> (tempfile::TempDir, PathBuf) {
        let tmp = tempfile::tempdir().expect("tempdir");
        let py = tmp.path().join("pyproj");
        fs::create_dir_all(&py).unwrap();
        fs::write(py.join("solution.py"), "def f():\n    return 1\n").unwrap();
        (tmp, py)
    }

    #[test]
    fn missing_cargo_manifest_is_no_runner_not_a_failure() {
        // Finding 1(b): a `cargo_test` call in a directory with no Cargo.toml
        // is "no test runner / no project exists", NOT "the suite ran and
        // failed". Two live Python-task runs exited 1 after a correct, tested
        // fix because this failure was held as Unknown-scope and blocked.
        let (_tmp, py) = python_only();
        let scope = scope_for_command("cargo_test", "", &py);
        assert_eq!(scope.runner_exists, Some(false), "cargo cannot run here");
        let record = VerificationRecord {
            check_id: "cargo test".to_string(),
            command: "cargo_test".to_string(),
            scope,
            passed: false,
            mutation_sequence: 2,
            diagnostics: Vec::new(),
            rerun: None,
            attribution: None,
            summary: "cargo_test failed: could not find Cargo.toml".to_string(),
        };
        assert_eq!(record.relevance_to(&py), Relevance::NoRunner);
        assert!(
            !record.blocks_completion(&py, 2),
            "a missing manifest must not block a correct completion"
        );
        // Classified as no-runner, NOT as a failure: the ledger must not
        // retain it -- a later passing unittest (a different check identity,
        // per the reproduction) cannot discharge it.
        let mut ledger = VerificationLedger::default();
        ledger.record(record);
        assert!(ledger.is_empty(), "a no-runner record asserts nothing");
        assert!(ledger.blocking(&py, 2).is_none());
    }

    #[test]
    fn python_unittest_failure_still_blocks_and_a_pass_discharges_it() {
        // Finding 1(c) preserved: a GENUINE in-scope failure blocks and a
        // genuine pass discharges it, in a Python-only workspace through the
        // real `scope_for_command` path.
        let (_tmp, py) = python_only();
        let mut ledger = VerificationLedger::default();
        ledger.record(VerificationRecord {
            check_id: "python3 unittest".to_string(),
            command: "python3 -m unittest".to_string(),
            scope: scope_for_command("shell_exec", "python3 -m unittest", &py),
            passed: false,
            mutation_sequence: 2,
            diagnostics: Vec::new(),
            rerun: None,
            attribution: None,
            summary: "1 test failed".to_string(),
        });
        assert!(
            ledger.blocking(&py, 2).is_some(),
            "a real unittest failure in the task's own project still blocks"
        );
        ledger.record(VerificationRecord {
            check_id: "python3 unittest".to_string(),
            command: "python3 -m unittest".to_string(),
            scope: scope_for_command("shell_exec", "python3 -m unittest", &py),
            passed: true,
            mutation_sequence: 2,
            diagnostics: Vec::new(),
            rerun: None,
            attribution: None,
            summary: "OK".to_string(),
        });
        assert!(
            ledger.blocking(&py, 2).is_none(),
            "the passing unittest discharges the failure it owns"
        );
    }

    #[test]
    fn check_id_preserves_test_selectors_and_drops_flags() {
        assert_eq!(check_id_for("shell_exec", "cargo test"), "cargo test");
        assert_eq!(
            check_id_for("shell_exec", "cargo test passing_test"),
            "cargo test passing_test"
        );
        // Subset selection is part of the identity (review finding: `--lib`
        // was dropped and a lib-only pass cleared a full-suite failure).
        assert_eq!(
            check_id_for("shell_exec", "cargo test --lib passing_test"),
            "cargo test --lib passing_test"
        );
        assert_eq!(
            check_id_for("shell_exec", "cargo test --lib -- --nocapture"),
            "cargo test --lib"
        );
        // Output-only libtest flags are still dropped.
        assert_eq!(
            check_id_for("shell_exec", "cargo test -- --nocapture --test-threads 1"),
            "cargo test"
        );
        assert_eq!(
            check_id_for("shell_exec", "python3 -m unittest test_user"),
            "python3 -m unittest test_user"
        );
        assert_eq!(
            check_id_for("shell_exec", "python3 -m unittest"),
            "python3 -m unittest"
        );
        assert_eq!(check_id_for("cargo_test", ""), "cargo test");
        assert_eq!(check_id_for("cargo_check", ""), "cargo check");
        assert_eq!(check_id_for("shell_exec", "cargo test 2>&1"), "cargo test");
        assert_eq!(
            check_id_for("shell_exec", "cargo test >/dev/null 2>&1"),
            "cargo test"
        );
    }

    #[test]
    fn passing_test_subset_cannot_clear_failing_full_suite() {
        let (_tmp, parent, _py) = nested();
        let full_suite_failure = record("cargo test", Some(&parent), &parent, false, 1);
        let subset_pass = record("cargo test passing_test", Some(&parent), &parent, true, 1);

        assert!(
            !subset_pass.clears(&full_suite_failure),
            "a passing test subset must NOT clear a failing full-suite result"
        );

        let full_suite_pass = record("cargo test", Some(&parent), &parent, true, 1);
        assert!(
            full_suite_pass.clears(&full_suite_failure),
            "a passing full-suite run clears the full-suite failure"
        );

        let subset_failure = record("cargo test failing_test", Some(&parent), &parent, false, 1);
        assert!(
            full_suite_pass.clears(&subset_failure),
            "a passing full-suite run clears narrower subset failures"
        );
    }

    #[test]
    fn check_id_keeps_every_subset_selector_and_strips_redirections() {
        for (command, id) in [
            ("cargo test --lib", "cargo test --lib"),
            ("cargo test --lib 2>&1", "cargo test --lib"),
            ("cargo test 2>&1 > out.log", "cargo test"),
            ("cargo test --bins", "cargo test --bins"),
            ("cargo test --doc", "cargo test --doc"),
            (
                "cargo test --test integration",
                "cargo test --test=integration",
            ),
            (
                "cargo test --test=integration",
                "cargo test --test=integration",
            ),
            ("cargo test -p core", "cargo test --package=core"),
            ("cargo test --package core", "cargo test --package=core"),
            ("cargo test -pcore", "cargo test --package=core"),
            ("cargo test -- parser", "cargo test parser"),
            ("cargo test parser", "cargo test parser"),
            (
                "cargo test -- --exact parser",
                "cargo test -- --exact parser",
            ),
            ("cargo test -- --ignored", "cargo test -- --ignored"),
            ("cargo test -j 4 --no-fail-fast", "cargo test"),
            ("RUST_BACKTRACE=1 cargo test", "cargo test"),
            ("cd sub && cargo test --lib", "cargo test --lib"),
            ("/usr/bin/cargo test --doc", "cargo test --doc"),
            ("cargo clippy -- -D warnings", "cargo clippy -- -D warnings"),
            ("pytest --lf", "pytest --lf"),
            ("pytest -q", "pytest"),
        ] {
            assert_eq!(check_id_for("shell_exec", command), id, "for `{command}`");
        }
        // The cargo_test tool's rendered command keeps package scope apart
        // from a test-name filter.
        assert_eq!(
            check_id_for("cargo_test", "cargo test -p core parser"),
            "cargo test --package=core parser"
        );
    }

    #[test]
    fn subset_selecting_passes_cannot_clear_broader_failures() {
        let (_tmp, parent, _py) = nested();
        let fail = |cmd: &str| record(cmd, Some(&parent), &parent, false, 1);
        let pass = |cmd: &str| record(cmd, Some(&parent), &parent, true, 1);

        // A narrower pass never clears the broader failure.
        for (narrow_pass, broad_failure) in [
            ("cargo test --lib", "cargo test"),
            ("cargo test --bins", "cargo test"),
            ("cargo test --doc", "cargo test"),
            ("cargo test --test integration", "cargo test"),
            ("cargo test -p core", "cargo test"),
            ("cargo test -- parser", "cargo test"),
            ("cargo test parser", "cargo test"),
            ("cargo test --lib", "cargo test --lib --bins"),
            ("cargo test --lib", "cargo test --doc"),
            ("cargo test -- --exact parser", "cargo test parser"),
            ("cargo test", "cargo test -p other"),
            ("cargo test", "cargo test --release"),
            ("cargo test", "cargo test -- --ignored"),
            ("cargo test", "cargo test --features extra"),
            ("cargo check --lib", "cargo check"),
            ("cargo check", "cargo check --tests"),
            ("cargo clippy", "cargo clippy -- -D warnings"),
            ("pytest --lf", "pytest"),
        ] {
            assert!(
                !pass(narrow_pass).clears(&fail(broad_failure)),
                "passing `{narrow_pass}` must NOT clear failing `{broad_failure}`"
            );
        }

        // The unrestricted run (or a workspace-wide one) still clears the
        // narrower failures it covers, and an identical run clears its own.
        for (broad_pass, narrow_failure) in [
            ("cargo test", "cargo test --lib"),
            ("cargo test", "cargo test --doc"),
            ("cargo test", "cargo test --test integration"),
            ("cargo test", "cargo test -- parser"),
            ("cargo test 2>&1", "cargo test --lib -- --exact parser"),
            ("cargo test --workspace", "cargo test --lib"),
            ("cargo test -p core", "cargo test -p core --lib"),
            ("cargo test --lib", "cargo test --lib 2>&1"),
            ("cargo check --all-targets", "cargo check"),
            ("pytest", "pytest --lf"),
        ] {
            assert!(
                pass(broad_pass).clears(&fail(narrow_failure)),
                "passing `{broad_pass}` must clear failing `{narrow_failure}`"
            );
        }
    }

    #[test]
    fn ledger_keeps_full_suite_failure_after_lib_only_pass() {
        let (_tmp, parent, _py) = nested();
        let mut ledger = VerificationLedger::default();
        ledger.record(record("cargo test", Some(&parent), &parent, false, 1));
        ledger.record(record("cargo test --lib", Some(&parent), &parent, true, 1));
        assert!(
            ledger.blocking(&parent, 1).is_some(),
            "a lib-only pass must leave the full-suite failure outstanding"
        );
        ledger.record(record("cargo test", Some(&parent), &parent, true, 1));
        assert!(ledger.is_empty(), "the full-suite pass clears it");
    }

    #[test]
    fn compound_shell_command_splits_attached_semicolons_and_prefers_runner() {
        let (_tmp, parent, _py) = nested();
        let compound = r#"bash -n verify_guide.sh; echo "syntax exit: $?"; echo "=== RUN ==="; ./verify_guide.sh; echo "EXIT CODE: $?""#;
        assert_eq!(check_id_for("shell_exec", compound), "verify_guide.sh");

        let fail_compound = record(compound, Some(&parent), &parent, false, 1);
        let pass_direct = record("./verify_guide.sh", Some(&parent), &parent, true, 1);
        let pass_bash = record("bash verify_guide.sh", Some(&parent), &parent, true, 1);
        assert!(
            pass_direct.clears(&fail_compound),
            "direct script invocation must clear compound script failure"
        );
        assert!(
            pass_bash.clears(&fail_compound),
            "bash <script>.sh must clear ./<script>.sh failure"
        );

        // Pre-0.9.9 checkpointed check_id where `-n` had already been stripped:
        let pre_099_check_id = r#"bash verify_guide.sh echo "syntax exit: $?"; echo "=== RUN ==="; ./verify_guide.sh; echo "EXIT CODE: $?""#;
        assert_eq!(
            check_id_for("shell_exec", pre_099_check_id),
            "verify_guide.sh"
        );
        let mut ledger = VerificationLedger::default();
        let mut stale_fail = record("verify_guide.sh", Some(&parent), &parent, false, 1);
        stale_fail.check_id = pre_099_check_id.to_string();
        stale_fail.command = compound.to_string();
        ledger.record(stale_fail);
        let parent_str = parent.to_string_lossy();
        let tool_calls = vec![
            crate::checkpoint::ToolCallLog {
                timestamp: chrono::Utc::now(),
                tool_name: "file_write".to_string(),
                arguments: serde_json::json!({
                    "path": parent.join("verify_guide.sh").to_string_lossy(),
                    "content": "#!/bin/sh\necho 'passed=14 failed=0'\n"
                })
                .to_string(),
                result: Some(r#"{"success":true}"#.to_string()),
                success: true,
                duration_ms: Some(10),
            },
            crate::checkpoint::ToolCallLog {
                timestamp: chrono::Utc::now(),
                tool_name: "shell_exec".to_string(),
                arguments: serde_json::json!({
                    "command": format!("cd \"{parent_str}\" && {compound}")
                })
                .to_string(),
                result: Some(
                    r#"{"exit_code":1,"stdout":"passed=12 failed=2","stderr":""}"#.to_string(),
                ),
                success: false,
                duration_ms: Some(50),
            },
            crate::checkpoint::ToolCallLog {
                timestamp: chrono::Utc::now(),
                tool_name: "shell_exec".to_string(),
                arguments: serde_json::json!({
                    "command": format!("cd \"{parent_str}\" && ./verify_guide.sh")
                })
                .to_string(),
                result: Some(
                    r#"{"exit_code":0,"stdout":"passed=14 failed=0","stderr":""}"#.to_string(),
                ),
                success: true,
                duration_ms: Some(100),
            },
        ];
        ledger.normalize_restored_at(&tool_calls, 1, &parent);
        assert!(
            ledger.is_empty(),
            "restored pre-0.9.9 garbled check_id must normalize and discharge against later in-scope passing tool call"
        );
    }

    #[test]
    fn unexpanded_dirname_in_scope_and_dot_slash_script_clear_deliverable_failure() {
        let (_tmp, _parent, py) = nested();
        let bogus_dir = py.join("$(dirname hello.py)");
        let fail = record(
            r#"cd "$(dirname hello.py)" && python3 hello.py && cat -A hello.py"#,
            Some(&bogus_dir),
            &bogus_dir,
            false,
            4,
        );
        let pass_bare = record("python3 hello.py", Some(&py), &py, true, 5);
        let pass_dot_slash = record("python3 ./hello.py", Some(&py), &py, true, 5);
        assert!(
            pass_bare.clears(&fail),
            "python3 hello.py in real working dir must clear failure with unexpanded $(dirname hello.py)"
        );
        assert!(
            pass_dot_slash.clears(&fail),
            "python3 ./hello.py must also clear python3 hello.py failure"
        );

        let multi_slash_sub = py.join(r#"$(cd "$(dirname "$0")/.." && pwd)"#);
        let fail_multi = record(
            "python3 hello.py",
            Some(&multi_slash_sub),
            &multi_slash_sub,
            false,
            4,
        );
        assert!(
            pass_bare.clears(&fail_multi),
            "multi-slash $(...) command substitution in scope path must be stripped cleanly"
        );
    }

    #[test]
    fn syntax_only_pass_does_not_clear_runtime_failure_but_full_run_clears_syntax_failure() {
        let (_tmp, parent, _py) = nested();
        let runtime_sh_fail = record("./verify_guide.sh", Some(&parent), &parent, false, 1);
        let syntax_sh_pass = record("bash -n verify_guide.sh", Some(&parent), &parent, true, 2);
        assert!(
            !syntax_sh_pass.clears(&runtime_sh_fail),
            "syntax-only `bash -n` pass must NOT clear a runtime script failure"
        );
        let syntax_sh_fail = record("bash -n verify_guide.sh", Some(&parent), &parent, false, 1);
        let runtime_sh_pass = record("./verify_guide.sh", Some(&parent), &parent, true, 2);
        assert!(
            runtime_sh_pass.clears(&syntax_sh_fail),
            "full script execution must clear a syntax-only `bash -n` failure"
        );

        let runtime_node_fail = record("node app.js", Some(&parent), &parent, false, 1);
        let syntax_node_pass = record("node --check app.js", Some(&parent), &parent, true, 2);
        assert!(
            !syntax_node_pass.clears(&runtime_node_fail),
            "syntax-only `node --check` pass must NOT clear a runtime script failure"
        );
        let syntax_node_fail = record("node --check app.js", Some(&parent), &parent, false, 1);
        let runtime_node_pass = record("node app.js", Some(&parent), &parent, true, 2);
        assert!(
            runtime_node_pass.clears(&syntax_node_fail),
            "full `node app.js` execution must clear a `node --check app.js` failure"
        );
    }

    #[test]
    fn compound_syntax_prechecks_with_dash_env_extra_flags_and_node_check_book_on_runtime_segment()
    {
        let (_tmp, parent, _py) = nested();

        // 1. `dash -n` and `dash -xn` compounds
        for compound in ["dash -n s.sh && ./s.sh", "dash -xn s.sh && ./s.sh"] {
            assert_eq!(check_id_for("shell_exec", compound), "s.sh", "{compound}");
            let mut ledger = VerificationLedger::default();
            ledger.record(record(compound, Some(&parent), &parent, false, 1));
            ledger.record(record("dash -n s.sh", Some(&parent), &parent, true, 1));
            assert!(
                ledger.blocking(&parent, 1).is_some(),
                "`dash -n s.sh` pass must NOT clear failed `{compound}`"
            );
            ledger.record(record("./s.sh", Some(&parent), &parent, true, 1));
            assert!(ledger.is_empty(), "`./s.sh` pass must clear `{compound}`");
        }

        // 2. `env bash -n` and `sudo env VAR=val bash -n` compounds
        for compound in [
            "env bash -n s.sh && ./s.sh",
            "FOO=1 sudo -E env -u BAR /bin/bash -n s.sh && ./s.sh",
        ] {
            assert_eq!(check_id_for("shell_exec", compound), "s.sh", "{compound}");
            let mut ledger = VerificationLedger::default();
            ledger.record(record(compound, Some(&parent), &parent, false, 1));
            ledger.record(record("env bash -n s.sh", Some(&parent), &parent, true, 1));
            assert!(
                ledger.blocking(&parent, 1).is_some(),
                "`env bash -n s.sh` pass must NOT clear failed `{compound}`"
            );
            ledger.record(record("./s.sh", Some(&parent), &parent, true, 1));
            assert!(ledger.is_empty());
        }

        // 3. `bash -x -n`, `bash -xn`, and `bash --posix -n` compounds
        for (compound, syntax_cmd) in [
            ("bash -x -n s.sh && ./s.sh", "bash -x -n s.sh"),
            ("bash -xn s.sh && ./s.sh", "bash -xn s.sh"),
            ("bash --posix -n s.sh && ./s.sh", "bash --posix -n s.sh"),
        ] {
            assert_eq!(check_id_for("shell_exec", compound), "s.sh", "{compound}");
            let mut ledger = VerificationLedger::default();
            ledger.record(record(compound, Some(&parent), &parent, false, 1));
            ledger.record(record(syntax_cmd, Some(&parent), &parent, true, 1));
            assert!(
                ledger.blocking(&parent, 1).is_some(),
                "`{syntax_cmd}` pass must NOT clear failed `{compound}`"
            );
            ledger.record(record("./s.sh", Some(&parent), &parent, true, 1));
            assert!(ledger.is_empty());
        }

        // 4. `node --check` and `node -c` compounds
        for (compound, syntax_cmd, runtime_cmd) in [
            (
                "node --check app.js && node app.js",
                "node --check app.js",
                "node app.js",
            ),
            (
                "node -c app.js && node app.js",
                "node -c app.js",
                "node app.js",
            ),
            (
                "env NODE_ENV=test node --no-warnings --check ./app.js && node ./app.js",
                "node --check ./app.js",
                "node ./app.js",
            ),
        ] {
            assert_eq!(
                check_id_for("shell_exec", compound),
                check_id_for("shell_exec", runtime_cmd),
                "{compound}"
            );
            let mut ledger = VerificationLedger::default();
            ledger.record(record(compound, Some(&parent), &parent, false, 1));
            ledger.record(record(syntax_cmd, Some(&parent), &parent, true, 1));
            assert!(
                ledger.blocking(&parent, 1).is_some(),
                "`{syntax_cmd}` pass must NOT clear failed `{compound}`"
            );
            ledger.record(record(runtime_cmd, Some(&parent), &parent, true, 1));
            assert!(ledger.is_empty());
        }
    }

    #[test]
    fn newline_background_and_bash_shopt_syntax_prechecks_book_on_runtime_segment() {
        let (_tmp, parent, _py) = nested();

        // 1. Unquoted newline (`\n`, `\r\n`) and standalone background `&` split
        //    precheck segments from runtime segments while keeping redirections
        //    (`2>&1`, `1>&2`, `>&2`, `<&0`, `&>out.log`, `&>>out.log`) intact.
        for (compound, syntax_cmd, runtime_cmd, expected_id) in [
            ("bash -n s.sh\n./s.sh", "bash -n s.sh", "./s.sh", "s.sh"),
            ("bash -n s.sh\r\n./s.sh", "bash -n s.sh", "./s.sh", "s.sh"),
            ("dash -n s.sh\n./s.sh", "dash -n s.sh", "./s.sh", "s.sh"),
            ("bash -n s.sh & ./s.sh", "bash -n s.sh", "./s.sh", "s.sh"),
            ("bash -n s.sh&./s.sh", "bash -n s.sh", "./s.sh", "s.sh"),
            (
                "bash -n s.sh 2>&1\n./s.sh 2>&1",
                "bash -n s.sh",
                "./s.sh",
                "s.sh",
            ),
            (
                "bash -n s.sh 1>&2 & ./s.sh <&0 &>out.log &>>err.log",
                "bash -n s.sh",
                "./s.sh",
                "s.sh",
            ),
            (
                "node --check app.js\nnode app.js",
                "node --check app.js",
                "node app.js",
                "node app.js",
            ),
            (
                "node -c app.js & node app.js 2>&1",
                "node -c app.js",
                "node app.js",
                "node app.js",
            ),
        ] {
            assert_eq!(
                check_id_for("shell_exec", compound),
                expected_id,
                "{compound}"
            );
            // Passing compound clears an outstanding runtime failure.
            let mut ledger = VerificationLedger::default();
            ledger.record(record(runtime_cmd, Some(&parent), &parent, false, 1));
            ledger.record(record(compound, Some(&parent), &parent, true, 1));
            assert!(
                ledger.is_empty(),
                "passing `{compound}` must clear `{runtime_cmd}`"
            );
            // Passing runtime command clears a failure recorded from the compound,
            // while a syntax-only pass does NOT clear it.
            ledger.record(record(compound, Some(&parent), &parent, false, 1));
            ledger.record(record(syntax_cmd, Some(&parent), &parent, true, 1));
            assert!(
                ledger.blocking(&parent, 1).is_some(),
                "`{syntax_cmd}` pass must NOT clear failed `{compound}`"
            );
            ledger.record(record(runtime_cmd, Some(&parent), &parent, true, 1));
            assert!(
                ledger.is_empty(),
                "`{runtime_cmd}` pass must clear failed `{compound}`"
            );
        }

        // Quoted newlines stay inside their segment and are NOT treated as command separators.
        let quoted_py_double = "python3 -c \"x = 1\nassert x == 1\"";
        let quoted_py_single = "python3 -c 'x = 1\nassert x == 1'";
        assert_eq!(
            split_unquoted_check_segments(quoted_py_double),
            vec![quoted_py_double]
        );
        assert_eq!(
            split_unquoted_check_segments(quoted_py_single),
            vec![quoted_py_single]
        );

        // 2. Bash `-O` / `+O` (`shopt`) options consume their option-name argument
        //    just like `-o` / `+o`, so `-n` after `-O extglob` marks a syntax precheck.
        for (compound, syntax_cmd) in [
            (
                "bash -O extglob -n script.sh && ./script.sh",
                "bash -O extglob -n script.sh",
            ),
            (
                "bash +O extglob -n script.sh && ./script.sh",
                "bash +O extglob -n script.sh",
            ),
            (
                "bash -xO extglob -n script.sh && ./script.sh",
                "bash -xO extglob -n script.sh",
            ),
            (
                "bash -nO extglob script.sh && ./script.sh",
                "bash -nO extglob script.sh",
            ),
            (
                "bash -O extglob -n script.sh\n./script.sh",
                "bash -O extglob -n script.sh",
            ),
        ] {
            assert_eq!(
                check_id_for("shell_exec", compound),
                "script.sh",
                "{compound}"
            );
            let mut ledger = VerificationLedger::default();
            ledger.record(record("./script.sh", Some(&parent), &parent, false, 1));
            ledger.record(record(compound, Some(&parent), &parent, true, 1));
            assert!(
                ledger.is_empty(),
                "passing `{compound}` must clear `./script.sh`"
            );

            ledger.record(record(compound, Some(&parent), &parent, false, 1));
            ledger.record(record(syntax_cmd, Some(&parent), &parent, true, 1));
            assert!(
                ledger.blocking(&parent, 1).is_some(),
                "`{syntax_cmd}` pass must NOT clear failed `{compound}`"
            );
            ledger.record(record("./script.sh", Some(&parent), &parent, true, 1));
            assert!(
                ledger.is_empty(),
                "`./script.sh` pass must clear failed `{compound}`"
            );
        }
    }

    #[test]
    fn ansi_and_kv_failure_tallies_are_detected_by_runner_output_proves_failure() {
        assert!(
            super::super::tool_dispatch::runner_output_proves_failure(
                "\x1b[32m5 passed\x1b[0m, \x1b[31m2 failed\x1b[0m"
            ),
            "ANSI-colored `2 failed` tally must be recognized as failure"
        );
        assert!(
            super::super::tool_dispatch::runner_output_proves_failure("passed=12 failed=2"),
            "`failed=2` key-value tally must be recognized as failure"
        );
        assert!(
            !super::super::tool_dispatch::runner_output_proves_failure("passed=14 failed=0"),
            "`failed=0` key-value tally must NOT be recognized as failure"
        );
    }

    #[test]
    fn non_cargo_compile_only_skip_and_workspace_flags_stay_in_check_id() {
        for (cmd, expected) in [
            ("go test -c", "go test -c"),
            ("go test -v -count=1 ./...", "go test ./..."),
            ("go test -run TestAuth ./...", "go test ./... -run=TestAuth"),
            ("mvn test -DskipTests", "mvn test -DskipTests"),
            ("mvn test -DskipTests=true", "mvn test -DskipTests=true"),
            ("mvn test -DskipTests=false", "mvn test"),
            (
                "mvn test -Dmaven.test.skip=true",
                "mvn test -Dmaven.test.skip=true",
            ),
            ("mvn test -pl core", "mvn test --projects=core"),
            ("mvn --projects core test", "mvn test --projects=core"),
            ("gradle test -x test", "gradle test -x=test"),
            ("gradle -p sub test", "gradle test -p=sub"),
            ("npm test --workspaces", "npm test --workspaces"),
            ("npm -ws test", "npm test --workspaces"),
            ("npm test -w pkg-a", "npm test --workspace=pkg-a"),
            ("pnpm -r test", "pnpm test --recursive"),
            ("pnpm --recursive test", "pnpm test --recursive"),
            ("pnpm --filter pkg-a test", "pnpm test --filter=pkg-a"),
            ("pnpm -F pkg-a test", "pnpm test --filter=pkg-a"),
            ("pytest -k login -q", "pytest -k=login"),
            (
                "python3 -m pytest -k login -q",
                "python3 -m pytest -k=login",
            ),
        ] {
            assert_eq!(check_id_for("shell_exec", cmd), expected, "for `{cmd}`");
        }

        for skipped in [
            "go test -c",
            "mvn test -DskipTests",
            "mvn test -DskipTests=true",
            "mvn test -Dmaven.test.skip=true",
            "gradle test -x test",
            "pytest --collect-only",
        ] {
            let id = check_id_for("shell_exec", skipped);
            assert!(
                check_id_skips_requested_tests(&id),
                "`{skipped}` (`{id}`) must be flagged as skipping test execution"
            );
        }
        assert!(!check_id_skips_requested_tests(&check_id_for(
            "shell_exec",
            "mvn test -DskipTests=false"
        )));
        assert!(!check_id_skips_requested_tests(&check_id_for(
            "shell_exec",
            "go test ./..."
        )));
    }

    #[test]
    fn bare_or_skipped_runners_never_clear_broader_or_real_suites() {
        let (_tmp, parent, _py) = nested();
        let fail = |cmd: &str| record(cmd, Some(&parent), &parent, false, 1);
        let pass = |cmd: &str| record(cmd, Some(&parent), &parent, true, 1);

        for (bad_pass, real_failure) in [
            ("go test -c", "go test"),
            ("go test -c", "go test ./..."),
            ("go test", "go test ./..."),
            ("go test", "go test ./pkg"),
            ("mvn test -DskipTests", "mvn test"),
            ("mvn test -DskipTests=true", "mvn test"),
            ("mvn test -Dmaven.test.skip=true", "mvn test"),
            ("mvn test -pl core", "mvn test"),
            ("gradle test -x test", "gradle test"),
            ("npm test", "npm test --workspaces"),
            ("npm test --workspaces", "npm test"),
            ("npm test -w pkg-a", "npm test"),
            ("pnpm test", "pnpm -r test"),
            ("pnpm --filter pkg-a test", "pnpm -r test"),
        ] {
            assert!(
                !pass(bad_pass).clears(&fail(real_failure)),
                "passing `{bad_pass}` must NOT clear failing `{real_failure}`"
            );
        }

        for (good_pass, narrow_failure) in [
            ("pytest", "pytest --lf"),
            ("pytest", "pytest --last-failed"),
            ("pytest", "pytest -k login"),
            ("go test ./...", "go test -run TestAuth ./..."),
            ("go test ./...", "go test -short ./..."),
            ("go test ./...", "go test"),
            ("pnpm --recursive test", "pnpm -r test"),
        ] {
            assert!(
                pass(good_pass).clears(&fail(narrow_failure)),
                "passing `{good_pass}` must clear failing `{narrow_failure}`"
            );
        }
    }

    #[test]
    fn non_cargo_selection_exclusion_and_skip_flags_keep_distinct_ids_and_skip_classification() {
        for (cmd, expected) in [
            (
                "npm test -- --testPathPattern=auth",
                "npm test --testPathPattern=auth",
            ),
            (
                "npm test -- --testPathPattern auth",
                "npm test --testPathPattern=auth",
            ),
            (
                "npm test -- --testPathIgnorePatterns=e2e",
                "npm test --testPathIgnorePatterns=e2e",
            ),
            ("npm test -- --exclude=e2e", "npm test --exclude=e2e"),
            ("npm test -- --only", "npm test --only"),
            ("npm test -- -i", "npm test -i"),
            (
                "npm test -- --runTestsByPath auth.test.js",
                "npm test auth.test.js --runTestsByPath",
            ),
            ("npm test -- --grep auth", "npm test --grep=auth"),
            ("npm test -- -t auth", "npm test -t=auth"),
            (
                "npm test -- --customFilter=auth",
                "npm test --customFilter=auth",
            ),
            ("jest --testPathPattern=auth", "jest --testPathPattern=auth"),
            (
                "jest --testPathIgnorePatterns=e2e",
                "jest --testPathIgnorePatterns=e2e",
            ),
            ("vitest --exclude=e2e", "vitest --exclude=e2e"),
            ("pytest --ignore=e2e", "pytest --ignore=e2e"),
            ("pytest --ignore e2e", "pytest --ignore=e2e"),
            ("pytest --ignore-glob=*e2e*", "pytest --ignore-glob=*e2e*"),
            (
                "pytest --deselect=tests/test_a.py::test_slow",
                "pytest --deselect=tests/test_a.py::test_slow",
            ),
            ("pytest --maxfail=1", "pytest --maxfail=1"),
            ("pytest -m slow", "pytest -m=slow"),
            (
                "python3 -m pytest --ignore=e2e",
                "python3 -m pytest --ignore=e2e",
            ),
            ("mvn verify -DskipITs", "mvn verify -DskipITs"),
            ("mvn verify -DskipITs=true", "mvn verify -DskipITs=true"),
            ("mvn verify -DskipITs=false", "mvn verify"),
            ("./mvnw verify -DskipITs", "mvnw verify -DskipITs"),
            (
                "mvn test -Dsurefire.skip=true",
                "mvn test -Dsurefire.skip=true",
            ),
            (
                "mvn verify -Dfailsafe.skip=true",
                "mvn verify -Dfailsafe.skip=true",
            ),
            ("mvn test -Dsurefire.skip=false", "mvn test"),
            ("mvn test -Dtest=AuthTest", "mvn test -Dtest=AuthTest"),
            ("mvn verify -Dit.test=AuthIT", "mvn verify -Dit.test=AuthIT"),
            ("gradle test -x :test", "gradle test -x=:test"),
            ("./gradlew test -x :test", "gradlew test -x=:test"),
            (
                "gradle test -x :subproject:test",
                "gradle test -x=:subproject:test",
            ),
            ("gradle check -x :check", "gradle check -x=:check"),
            (
                "gradle check --exclude-task :integrationTest",
                "gradle check -x=:integrationTest",
            ),
            (
                "gradle test --tests com.example.AuthTest",
                "gradle test --tests=com.example.AuthTest",
            ),
            ("go test -parallel 2 ./...", "go test ./..."),
            (
                "node --test --test-name-pattern=auth",
                "node --test --test-name-pattern=auth",
            ),
            (
                "node --test --test-skip-pattern=e2e",
                "node --test --test-skip-pattern=e2e",
            ),
            (
                "npm test -- --selectProjects unit",
                "npm test --selectProjects=unit",
            ),
            ("npm test -- -o", "npm test --onlyChanged"),
            (
                "npm test -- --changedSince main",
                "npm test --changedSince=main",
            ),
            ("pytest -o testpaths=unit", "pytest -o=testpaths=unit"),
            ("gradle test -x :app:test", "gradle test -x=:app:test"),
            ("gradle test -x *Test*", "gradle test -x=*Test*"),
            ("gradle test -x javadoc", "gradle test -x=javadoc"),
        ] {
            assert_eq!(check_id_for("shell_exec", cmd), expected, "for `{cmd}`");
        }

        for skipped in [
            "pytest --ignore=e2e",
            "pytest --ignore-glob=*e2e*",
            "pytest --deselect=tests/test_a.py::test_slow",
            "pytest --co",
            "python3 -m pytest --ignore=e2e",
            "jest --testPathIgnorePatterns=e2e",
            "npm test -- --testPathIgnorePatterns=e2e",
            "vitest --exclude=e2e",
            "mvn verify -DskipITs",
            "mvn verify -DskipITs=true",
            "./mvnw verify -DskipITs",
            "mvn test -Dsurefire.skip=true",
            "mvn test -Dsurefire.skipTests=true",
            "mvn verify -Dfailsafe.skip=true",
            "gradle test -x :test",
            "./gradlew test -x :test",
            "gradle test -x :subproject:test",
            "gradle test -x :app:test",
            "gradle test -x *Test*",
            "gradle check -x :check",
            "gradle check --exclude-task :integrationTest",
            "node --test --test-skip-pattern=e2e",
        ] {
            let id = check_id_for("shell_exec", skipped);
            assert!(
                check_id_skips_requested_tests(&id),
                "`{skipped}` (`{id}`) must trigger check_id_skips_requested_tests"
            );
        }

        for not_skipped in [
            "npm test -- --testPathPattern=auth",
            "jest --testPathPattern=auth",
            "pytest -k login",
            "pytest -m unit",
            "mvn verify -DskipITs=false",
            "mvn test -Dsurefire.skip=false",
            "mvn test -Dsurefire.skipTests=false",
            "mvn verify -Dfailsafe.skip=false",
            "gradle test --tests com.example.AuthTest",
            "gradle test -x javadoc",
            "node --test --test-name-pattern=auth",
        ] {
            let id = check_id_for("shell_exec", not_skipped);
            assert!(
                !check_id_skips_requested_tests(&id),
                "`{not_skipped}` (`{id}`) executes tests and must NOT be marked skipped"
            );
        }

        let (_tmp, parent, _py) = nested();
        let fail = |cmd: &str| record(cmd, Some(&parent), &parent, false, 1);
        let pass = |cmd: &str| record(cmd, Some(&parent), &parent, true, 1);

        // None of the narrowed or test-skipping passes may clear an unrestricted failure.
        for (bad_pass, unrestricted_fail) in [
            ("npm test -- --testPathPattern=auth", "npm test"),
            ("npm test -- --testPathIgnorePatterns=e2e", "npm test"),
            ("npm test -- --exclude=e2e", "npm test"),
            ("npm test -- --only", "npm test"),
            ("npm test -- -i", "npm test"),
            ("npm test -- --runTestsByPath auth.test.js", "npm test"),
            ("npm test -- --customFilter=auth", "npm test"),
            ("jest --testPathPattern=auth", "jest"),
            ("jest --testPathIgnorePatterns=e2e", "jest"),
            ("vitest --exclude=e2e", "vitest"),
            ("pytest --ignore=e2e", "pytest"),
            ("pytest --ignore-glob=*e2e*", "pytest"),
            ("pytest --deselect=tests/test_a.py::test_slow", "pytest"),
            ("pytest --maxfail=1", "pytest"),
            ("mvn verify -DskipITs", "mvn verify"),
            ("mvn test -Dsurefire.skip=true", "mvn test"),
            ("mvn verify -Dfailsafe.skip=true", "mvn verify"),
            ("gradle test -x :test", "gradle test"),
            ("gradle test -x :subproject:test", "gradle test"),
            ("gradle check -x :check", "gradle check"),
            (
                "gradle check --exclude-task :integrationTest",
                "gradle check",
            ),
            ("node --test --test-name-pattern=auth", "node --test"),
            ("node --test --test-skip-pattern=e2e", "node --test"),
        ] {
            assert!(
                !pass(bad_pass).clears(&fail(unrestricted_fail)),
                "passing `{bad_pass}` must NOT clear failing `{unrestricted_fail}`"
            );
            let mut ledger = VerificationLedger::default();
            ledger.record(fail(unrestricted_fail));
            ledger.record(pass(bad_pass));
            assert!(
                ledger.blocking(&parent, 1).is_some(),
                "ledger must keep `{unrestricted_fail}` blocking after passing `{bad_pass}`"
            );
        }

        // Unrestricted passes still clear narrowed / skipped failures.
        for (full_pass, narrow_fail) in [
            ("npm test", "npm test -- --testPathPattern=auth"),
            ("jest", "jest --testPathPattern=auth"),
            ("pytest", "pytest --ignore=e2e"),
            ("mvn verify", "mvn verify -DskipITs"),
            ("gradle test", "gradle test -x :test"),
            ("node --test", "node --test --test-name-pattern=auth"),
        ] {
            assert!(
                pass(full_pass).clears(&fail(narrow_fail)),
                "passing `{full_pass}` must clear failing `{narrow_fail}`"
            );
        }
    }

    #[test]
    fn dash_c_is_compile_only_for_go_and_config_path_for_pytest_jest_vitest() {
        // Go `-c` remains compile-only (skips test execution).
        let go_id = check_id_for("shell_exec", "go test -c");
        assert_eq!(go_id, "go test -c");
        assert!(
            check_id_skips_requested_tests(&go_id),
            "`go test -c` must still be treated as compile-only / skipping tests"
        );
        let go_pkg_id = check_id_for("shell_exec", "go test -c ./...");
        assert_eq!(go_pkg_id, "go test ./... -c");
        assert!(check_id_skips_requested_tests(&go_pkg_id));

        // Pytest / Jest / Vitest `-c` and `--config` consume the config path
        // into the check id without leaving a stray positional and do NOT set
        // the skip bit.
        for (cmd, expected) in [
            ("pytest -c pytest.ini", "pytest -c=pytest.ini"),
            ("pytest -c=pytest.ini", "pytest -c=pytest.ini"),
            ("pytest -cpytest.ini", "pytest -c=pytest.ini"),
            (
                "python3 -m pytest -c pytest.ini",
                "python3 -m pytest -c=pytest.ini",
            ),
            (
                "pytest -c pytest.ini tests/test_auth.py",
                "pytest tests/test_auth.py -c=pytest.ini",
            ),
            ("jest -c jest.config.js", "jest -c=jest.config.js"),
            ("jest --config jest.config.js", "jest -c=jest.config.js"),
            ("jest --config=jest.config.js", "jest -c=jest.config.js"),
            (
                "npm test -- -c jest.config.js",
                "npm test -c=jest.config.js",
            ),
            ("npx jest -c jest.config.js", "npx jest -c=jest.config.js"),
            ("vitest -c vitest.config.ts", "vitest -c=vitest.config.ts"),
            (
                "vitest --config vitest.config.ts",
                "vitest -c=vitest.config.ts",
            ),
        ] {
            let id = check_id_for("shell_exec", cmd);
            assert_eq!(id, expected, "for `{cmd}`");
            assert!(
                !check_id_skips_requested_tests(&id),
                "`{cmd}` (`{id}`) runs tests with a config file and must NOT skip tests"
            );
        }

        let (_tmp, parent, _py) = nested();
        let fail = |cmd: &str| record(cmd, Some(&parent), &parent, false, 1);
        let pass = |cmd: &str| record(cmd, Some(&parent), &parent, true, 1);

        // Same config clears its own failures and narrowed runs under that
        // config (even when narrowing flags sort before `-c=…`).
        assert!(pass("pytest -c pytest.ini").clears(&fail("pytest -c=pytest.ini")));
        assert!(pass("pytest -c pytest.ini").clears(&fail("pytest -c pytest.ini --lf")));
        assert!(pass("pytest -c pytest.ini").clears(&fail("pytest -c pytest.ini -k auth")));
        assert!(pass("jest -c jest.config.js").clears(&fail("jest --config jest.config.js")));
        assert!(pass("jest -c jest.config.js")
            .clears(&fail("jest -c jest.config.js --testPathPattern=auth")));
        // A custom config file can change testpaths/addopts, so it does not
        // forge clearance for an unrestricted default-config failure.
        assert!(!pass("pytest -c pytest.ini").clears(&fail("pytest")));
        assert!(!pass("jest -c jest.config.js").clears(&fail("jest")));
        assert!(!pass("go test -c").clears(&fail("go test")));
    }

    #[test]
    fn env_and_export_skip_and_narrowing_flags_fold_into_check_id_and_block_clearance() {
        let (_tmp, parent, _py) = nested();
        let fail = |cmd: &str| record(cmd, Some(&parent), &parent, false, 1);
        let pass = |cmd: &str| record(cmd, Some(&parent), &parent, true, 1);

        for (skipped, unrestricted) in [
            ("GOFLAGS=-c go test", "go test"),
            ("export GOFLAGS=-c && go test", "go test"),
            ("export GOFLAGS=\"-c -v\"; go test ./...", "go test ./..."),
            ("PYTEST_ADDOPTS=--ignore=e2e pytest", "pytest"),
            ("PYTEST_ADDOPTS=\"--ignore=e2e -q\" pytest", "pytest"),
            (
                "export PYTEST_ADDOPTS=\"--collect-only\" && pytest",
                "pytest",
            ),
            ("pytest -o addopts=--ignore=e2e", "pytest"),
            ("pytest -o \"addopts=--co -q\"", "pytest"),
            ("pytest -oaddopts=--ignore=e2e", "pytest"),
            ("pytest -oaddopts=--co", "pytest"),
            ("pytest -o=addopts=--ignore=e2e", "pytest"),
            ("pytest --override-ini=addopts=--ignore=e2e", "pytest"),
            ("python3 test_app.py --ignore=e2e", "python3 test_app.py"),
            ("python3 -u test_app.py --ignore=e2e", "python3 test_app.py"),
            ("node app.js --ignore=e2e", "node app.js"),
            ("bash run.sh --ignore=e2e", "bash run.sh"),
            ("sh run.sh --skip=e2e", "sh run.sh"),
            ("MAVEN_OPTS=-DskipTests mvn test", "mvn test"),
            (
                "JAVA_TOOL_OPTIONS=\"-Dsurefire.skip=true -Xmx1g\" mvn test",
                "mvn test",
            ),
            ("GRADLE_OPTS=-DskipTests gradle test", "gradle test"),
            (
                "NODE_OPTIONS=--test-skip-pattern=e2e node --test",
                "node --test",
            ),
            ("cargo test --no-run", "cargo test"),
        ] {
            let id = check_id_for("shell_exec", skipped);
            assert_ne!(
                id,
                check_id_for("shell_exec", unrestricted),
                "`{skipped}` must not collapse onto `{unrestricted}`"
            );
            assert!(
                check_id_skips_requested_tests(&id),
                "`{skipped}` (`{id}`) must be flagged by check_id_skips_requested_tests"
            );
            assert!(
                !pass(skipped).clears(&fail(unrestricted)),
                "skip-flagged `{skipped}` (`{id}`) must NOT clear `{unrestricted}`"
            );
            assert!(
                pass(unrestricted).clears(&fail(skipped)),
                "unrestricted `{unrestricted}` must cover `{skipped}` (`{id}`)"
            );
        }

        // Exported RUSTFLAGS with quoted spaces folds into cargo check identity
        // and round-trips cleanly through `cargo_shape`.
        let rustflags_id = check_id_for(
            "shell_exec",
            "export RUSTFLAGS=\"-D warnings\" && cargo check",
        );
        assert!(
            rustflags_id.contains("RUSTFLAGS=\"-D warnings\""),
            "{rustflags_id}"
        );
        assert!(
            !pass("cargo check").clears(&fail("export RUSTFLAGS=\"-D warnings\" && cargo check"))
        );

        // Narrowing-only env/addopts flags do not skip tests, never clear the
        // unrestricted suite, and ARE cleared by an unrestricted pass.
        for (narrow, unrestricted) in [
            ("PYTEST_ADDOPTS=\"-k login -q\" pytest", "pytest"),
            ("pytest -o \"addopts=-k login\"", "pytest"),
            ("pytest \"-oaddopts=-k login\"", "pytest"),
            ("GOFLAGS=\"-run TestAuth\" go test ./...", "go test ./..."),
            ("python3 test_app.py -k=login", "python3 test_app.py"),
            ("python3 test_app.py -m slow", "python3 test_app.py"),
            ("node app.js --testPathPattern=auth", "node app.js"),
            ("bash run.sh -k=login", "bash run.sh"),
            ("zsh run.sh --grep=auth", "zsh run.sh"),
        ] {
            let id = check_id_for("shell_exec", narrow);
            assert!(
                !check_id_skips_requested_tests(&id),
                "`{narrow}` (`{id}`) runs filtered tests, not a skip flag"
            );
            assert!(!pass(narrow).clears(&fail(unrestricted)));
            assert!(pass(unrestricted).clears(&fail(narrow)));
        }

        // Unrecognized or scope-changing script flags (`--filter=auth`, `--custom-suite=smoke`)
        // must also stay distinct from the unrestricted script check ID (`S3-1`).
        for (scoped, unrestricted) in [
            ("bash run.sh --filter=auth", "bash run.sh"),
            ("dash run.sh --custom-suite=smoke", "dash run.sh"),
            ("python test_app.py --filter=auth", "python test_app.py"),
        ] {
            assert_ne!(
                check_id_for("shell_exec", scoped),
                check_id_for("shell_exec", unrestricted),
                "`{scoped}` must not collapse onto `{unrestricted}`"
            );
            assert!(!pass(scoped).clears(&fail(unrestricted)));
        }

        // `phi::observer::classify` must also withhold `RunFinished` on glued
        // pytest `-oaddopts=…` skip/collection-only forms (`S3-2`).
        for glued_skip in ["pytest -oaddopts=--ignore=e2e", "pytest -oaddopts=--co"] {
            let args = serde_json::json!({"command": glued_skip});
            let events = crate::phi::observer::classify(&crate::phi::observer::ToolCallRecord {
                turn_index: 0,
                tool: "shell_exec",
                arguments: &args,
                succeeded: true,
                output: Some(r#"{"exit_code":0,"stdout":"3 collected","stderr":""}"#),
            });
            assert!(
                !events
                    .iter()
                    .any(|e| matches!(e, crate::phi::observer::ObservedEvent::RunFinished { .. })),
                "`{glued_skip}` must not emit RunFinished in phi::observer: {events:?}"
            );
        }
    }

    #[test]
    fn normalize_restored_rejects_out_of_scope_prefailure_nonzero_exit_zero_test_and_skip_passes() {
        let (_tmp, parent, py) = nested();
        let compound = r#"bash -n verify_guide.sh; echo "syntax exit: $?"; ./verify_guide.sh; echo "EXIT: $?""#;
        let pre_099_check_id =
            r#"bash verify_guide.sh echo "syntax exit: $?"; ./verify_guide.sh; echo "EXIT: $?""#;
        let parent_str = parent.to_string_lossy().into_owned();
        let other_str = py.to_string_lossy().into_owned();

        let make_ledger = |seq: usize| {
            let mut ledger = VerificationLedger::default();
            let mut stale_fail = record("verify_guide.sh", Some(&parent), &parent, false, seq);
            stale_fail.check_id = pre_099_check_id.to_string();
            stale_fail.command = compound.to_string();
            ledger.record(stale_fail);
            ledger
        };
        let write_call = || crate::checkpoint::ToolCallLog {
            timestamp: chrono::Utc::now(),
            tool_name: "file_write".to_string(),
            arguments: serde_json::json!({
                "path": parent.join("verify_guide.sh").to_string_lossy(),
                "content": "#!/bin/sh\n"
            })
            .to_string(),
            result: Some(r#"{"success":true}"#.to_string()),
            success: true,
            duration_ms: Some(5),
        };
        let fail_call = || crate::checkpoint::ToolCallLog {
            timestamp: chrono::Utc::now(),
            tool_name: "shell_exec".to_string(),
            arguments: serde_json::json!({
                "command": format!("cd \"{parent_str}\" && {compound}")
            })
            .to_string(),
            result: Some(
                r#"{"exit_code":1,"stdout":"passed=10 failed=1","stderr":""}"#.to_string(),
            ),
            success: false,
            duration_ms: Some(20),
        };

        // 1. Out-of-scope pass (`py` instead of `parent`) must NOT discharge.
        let mut ledger = make_ledger(1);
        let calls = vec![
            write_call(),
            fail_call(),
            crate::checkpoint::ToolCallLog {
                timestamp: chrono::Utc::now(),
                tool_name: "shell_exec".to_string(),
                arguments: serde_json::json!({
                    "command": format!("cd \"{other_str}\" && ./verify_guide.sh")
                })
                .to_string(),
                result: Some(
                    r#"{"exit_code":0,"stdout":"passed=14 failed=0","stderr":""}"#.to_string(),
                ),
                success: true,
                duration_ms: Some(20),
            },
        ];
        assert!(!ledger.normalize_restored_at(&calls, 1, &parent));
        assert!(
            !ledger.is_empty(),
            "out-of-scope pass must not clear failure"
        );

        // 2. Pre-failure pass (logged BEFORE the failure, with a different check raising global seq).
        let mut ledger = make_ledger(1);
        let calls = vec![
            write_call(),
            crate::checkpoint::ToolCallLog {
                timestamp: chrono::Utc::now(),
                tool_name: "shell_exec".to_string(),
                arguments: serde_json::json!({
                    "command": format!("cd \"{parent_str}\" && ./verify_guide.sh")
                })
                .to_string(),
                result: Some(
                    r#"{"exit_code":0,"stdout":"passed=14 failed=0","stderr":""}"#.to_string(),
                ),
                success: true,
                duration_ms: Some(20),
            },
            fail_call(),
            crate::checkpoint::ToolCallLog {
                timestamp: chrono::Utc::now(),
                tool_name: "shell_exec".to_string(),
                arguments: serde_json::json!({
                    "command": format!("cd \"{parent_str}\" && cargo check")
                })
                .to_string(),
                result: Some(r#"{"exit_code":0,"stdout":"Finished","stderr":""}"#.to_string()),
                success: true,
                duration_ms: Some(20),
            },
        ];
        assert!(!ledger.normalize_restored_at(&calls, 1, &parent));
        assert!(
            !ledger.is_empty(),
            "pre-failure pass must not clear later failure"
        );

        // 3. Earlier-mutation pass (`pass_seq < failed.mutation_sequence`).
        let mut ledger = make_ledger(2);
        let calls = vec![
            write_call(),
            crate::checkpoint::ToolCallLog {
                timestamp: chrono::Utc::now(),
                tool_name: "shell_exec".to_string(),
                arguments: serde_json::json!({
                    "command": format!("cd \"{parent_str}\" && ./verify_guide.sh")
                })
                .to_string(),
                result: Some(
                    r#"{"exit_code":0,"stdout":"passed=14 failed=0","stderr":""}"#.to_string(),
                ),
                success: true,
                duration_ms: Some(20),
            },
            write_call(),
            fail_call(),
        ];
        assert!(!ledger.normalize_restored_at(&calls, 2, &parent));
        assert!(
            !ledger.is_empty(),
            "pass from older mutation sequence must not clear failure"
        );

        // 4. Non-zero JSON exit_code or missing JSON exit_code must NOT discharge.
        for bad_res in [
            r#"{"exit_code":1,"stdout":"passed=14 failed=0","stderr":""}"#,
            "passed=14 failed=0",
        ] {
            let mut ledger = make_ledger(1);
            let calls = vec![
                write_call(),
                fail_call(),
                crate::checkpoint::ToolCallLog {
                    timestamp: chrono::Utc::now(),
                    tool_name: "shell_exec".to_string(),
                    arguments: serde_json::json!({
                        "command": format!("cd \"{parent_str}\" && ./verify_guide.sh")
                    })
                    .to_string(),
                    result: Some(bad_res.to_string()),
                    success: true,
                    duration_ms: Some(20),
                },
            ];
            assert!(!ledger.normalize_restored_at(&calls, 1, &parent));
            assert!(
                !ledger.is_empty(),
                "bad result `{bad_res}` must not clear failure"
            );
        }

        // 5. Zero-test output must NOT discharge.
        for zero_res in [
            r#"{"exit_code":0,"stdout":"passed=0 failed=0","stderr":""}"#,
            r#"{"exit_code":0,"stdout":"no tests ran in 0.01s","stderr":""}"#,
        ] {
            let mut ledger = make_ledger(1);
            let calls = vec![
                write_call(),
                fail_call(),
                crate::checkpoint::ToolCallLog {
                    timestamp: chrono::Utc::now(),
                    tool_name: "shell_exec".to_string(),
                    arguments: serde_json::json!({
                        "command": format!("cd \"{parent_str}\" && ./verify_guide.sh")
                    })
                    .to_string(),
                    result: Some(zero_res.to_string()),
                    success: true,
                    duration_ms: Some(20),
                },
            ];
            assert!(!ledger.normalize_restored_at(&calls, 1, &parent));
            assert!(
                !ledger.is_empty(),
                "zero-test result `{zero_res}` must not clear failure"
            );
        }

        // 6. Skip-flagged pass (`PYTEST_ADDOPTS=--ignore=e2e pytest`) must NOT discharge `pytest`.
        let mut py_ledger = VerificationLedger::default();
        let mut py_fail = record("pytest", Some(&parent), &parent, false, 1);
        py_fail.check_id = "echo run && pytest".to_string();
        py_fail.command = "echo run && pytest".to_string();
        py_ledger.record(py_fail);
        let py_calls = vec![
            write_call(),
            crate::checkpoint::ToolCallLog {
                timestamp: chrono::Utc::now(),
                tool_name: "shell_exec".to_string(),
                arguments: serde_json::json!({
                    "command": format!("cd \"{parent_str}\" && echo run && pytest")
                })
                .to_string(),
                result: Some(r#"{"exit_code":1,"stdout":"1 failed","stderr":""}"#.to_string()),
                success: false,
                duration_ms: Some(20),
            },
            crate::checkpoint::ToolCallLog {
                timestamp: chrono::Utc::now(),
                tool_name: "shell_exec".to_string(),
                arguments: serde_json::json!({
                    "command": format!("cd \"{parent_str}\" && PYTEST_ADDOPTS=--ignore=e2e pytest")
                })
                .to_string(),
                result: Some(r#"{"exit_code":0,"stdout":"3 passed","stderr":""}"#.to_string()),
                success: true,
                duration_ms: Some(20),
            },
        ];
        assert!(!py_ledger.normalize_restored_at(&py_calls, 1, &parent));
        assert!(
            !py_ledger.is_empty(),
            "skip-flagged pass must not clear unrestricted pytest failure"
        );
    }

    #[test]
    fn compound_compile_info_and_skipped_prechecks_book_authoritative_runner_and_block_clearance() {
        let (_tmp, parent, _py) = nested();
        let fail = |cmd: &str| record(cmd, Some(&parent), &parent, false, 1);
        let pass = |cmd: &str| record(cmd, Some(&parent), &parent, true, 1);

        // 1. `cargo check && cargo test`: books `cargo test`; a later `cargo check`
        //    pass never clears the failed compound, while `cargo test` does.
        assert_eq!(
            check_id_for("shell_exec", "cargo check && cargo test"),
            "cargo test"
        );
        assert!(
            !pass("cargo check").clears(&fail("cargo check && cargo test")),
            "`cargo check` pass must NOT clear failed `cargo check && cargo test`"
        );
        assert!(pass("cargo test").clears(&fail("cargo check && cargo test")));
        let mut ledger = VerificationLedger::default();
        ledger.record(fail("cargo check && cargo test"));
        ledger.record(pass("cargo check"));
        assert!(ledger.blocking(&parent, 1).is_some());
        ledger.record(pass("cargo test"));
        assert!(ledger.is_empty());

        // 2. `python3 -m py_compile app.py && pytest` and newline-separated
        //    `python3 -m py_compile app.py\npytest`: book `pytest`; a later
        //    `python3 -m py_compile app.py` pass never clears either failure.
        for compound in [
            "python3 -m py_compile app.py && pytest",
            "python3 -m py_compile app.py\npytest",
        ] {
            assert_eq!(check_id_for("shell_exec", compound), "pytest", "{compound}");
            assert!(
                !pass("python3 -m py_compile app.py").clears(&fail(compound)),
                "`py_compile` pass must NOT clear failed `{compound}`"
            );
            assert!(pass("pytest").clears(&fail(compound)));
            let mut ledger = VerificationLedger::default();
            ledger.record(fail(compound));
            ledger.record(pass("python3 -m py_compile app.py"));
            assert!(ledger.blocking(&parent, 1).is_some(), "{compound}");
            ledger.record(pass("pytest"));
            assert!(ledger.is_empty(), "{compound}");
        }

        // 3. Info-only prechecks (`pytest --version && cargo test`,
        //    `pytest --help && cargo test`, `cargo --version && cargo test`):
        //    book `cargo test`; `pytest --version && cargo check` books
        //    `cargo check` and never clears `pytest --version && cargo test`.
        for compound in [
            "pytest --version && cargo test",
            "pytest --help && cargo test",
            "pytest -V && cargo test",
            "cargo --version && cargo test",
        ] {
            assert_eq!(
                check_id_for("shell_exec", compound),
                "cargo test",
                "{compound}"
            );
            assert!(
                !pass("pytest --version && cargo check").clears(&fail(compound)),
                "`pytest --version && cargo check` must NOT clear `{compound}`"
            );
            assert!(
                !pass("cargo check").clears(&fail(compound)),
                "`cargo check` must NOT clear `{compound}`"
            );
            assert!(pass("cargo test").clears(&fail(compound)));
        }
        assert_eq!(
            check_id_for("shell_exec", "pytest --version && cargo check"),
            "cargo check"
        );
        assert!(!super::super::tool_dispatch::shell_command_is_verification(
            "pytest --version"
        ));
        assert!(!super::super::tool_dispatch::shell_command_is_verification(
            "pytest --help"
        ));

        // 4. Skip/noop prechecks followed by an unrestricted runner
        //    (`pytest --ignore=e2e && pytest`, `pytest --collect-only && cargo test`):
        //    book the unrestricted runner and block skip-flagged clearance.
        assert_eq!(
            check_id_for("shell_exec", "pytest --ignore=e2e && pytest"),
            "pytest"
        );
        assert!(!check_id_skips_requested_tests(&check_id_for(
            "shell_exec",
            "pytest --ignore=e2e && pytest"
        )));
        assert!(
            !pass("pytest --ignore=e2e").clears(&fail("pytest --ignore=e2e && pytest")),
            "`pytest --ignore=e2e` pass must NOT clear failed `pytest --ignore=e2e && pytest`"
        );
        let mut skip_ledger = VerificationLedger::default();
        skip_ledger.record(fail("pytest --ignore=e2e && pytest"));
        skip_ledger.record(pass("pytest --ignore=e2e"));
        assert!(skip_ledger.blocking(&parent, 1).is_some());
        skip_ledger.record(pass("pytest"));
        assert!(skip_ledger.is_empty());

        assert_eq!(
            check_id_for("shell_exec", "pytest --collect-only && cargo test"),
            "cargo test"
        );
        assert_eq!(
            check_id_for("shell_exec", "cargo test 2>&1 | tee log.txt"),
            "cargo test"
        );
    }

    #[test]
    fn escaped_cr_before_lf_is_not_a_line_continuation_and_splits_check_segments() {
        assert_eq!(
            split_unquoted_check_segments("echo hi\\\r\npython3 fix.py"),
            vec!["echo hi\\\r", "python3 fix.py"]
        );
        assert_eq!(
            split_unquoted_check_segments("cargo check\\\r\npytest"),
            vec!["cargo check\\\r", "pytest"]
        );
        assert_eq!(
            split_shell_words("echo hi\\\r\npython3 fix.py"),
            vec![
                ("echo".to_string(), false),
                ("hi\r".to_string(), true),
                ("python3".to_string(), false),
                ("fix.py".to_string(), false),
            ]
        );
        assert_eq!(
            check_id_for("shell_exec", "cargo check\\\r\npytest"),
            "pytest"
        );
        assert_eq!(
            check_id_for("shell_exec", "echo hi\\\r\ncargo check"),
            "cargo check"
        );

        // Genuine POSIX `\` + `\n` line continuation remains a single command.
        assert_eq!(
            split_unquoted_check_segments("cargo \\\ncheck"),
            vec!["cargo \\\ncheck"]
        );
        assert_eq!(check_id_for("shell_exec", "cargo \\\ncheck"), "cargo check");
    }

    #[test]
    fn skip_and_noop_segments_rank_below_real_compile_syntax_and_typecheck_runners() {
        let (_tmp, parent, _py) = nested();
        let fail = |cmd: &str| record(cmd, Some(&parent), &parent, false, 1);
        let pass = |cmd: &str| record(cmd, Some(&parent), &parent, true, 1);

        for (compound, expected_id, skip_cmd) in [
            (
                "pytest --collect-only && cargo check",
                "cargo check",
                "pytest --collect-only",
            ),
            ("pytest --co && cargo check", "cargo check", "pytest --co"),
            (
                "pytest --collect-only && python3 -m py_compile app.py",
                "python3 -m py_compile app.py",
                "pytest --collect-only",
            ),
            (
                "cargo test --no-run && mypy src",
                "mypy src",
                "cargo test --no-run",
            ),
            (
                "npm test -- --dry-run && cargo check",
                "cargo check",
                "npm test -- --dry-run",
            ),
            (
                "pytest --collect-only && npx tsc --noEmit",
                "npx tsc --noEmit",
                "pytest --collect-only",
            ),
            ("go test -c && go vet ./...", "go vet ./...", "go test -c"),
            (
                "mvn test -DskipTests && cargo clippy",
                "cargo clippy",
                "mvn test -DskipTests",
            ),
            (
                "pytest --collect-only && bash -n s.sh",
                "bash -n s.sh",
                "pytest --collect-only",
            ),
            (
                "pytest --collect-only && node --check app.js",
                "node --check app.js",
                "pytest --collect-only",
            ),
            (
                "cargo check && pytest --collect-only",
                "cargo check",
                "pytest --collect-only",
            ),
        ] {
            assert_eq!(
                check_id_for("shell_exec", compound),
                expected_id,
                "`{compound}` must book real runner `{expected_id}`, not skip id"
            );
            assert!(
                !pass(skip_cmd).clears(&fail(compound)),
                "skip pass `{skip_cmd}` must NOT clear failed `{compound}`"
            );
            assert!(
                pass(expected_id).clears(&fail(compound)),
                "real runner pass `{expected_id}` must clear failed `{compound}`"
            );
            let mut ledger = VerificationLedger::default();
            ledger.record(fail(compound));
            ledger.record(pass(skip_cmd));
            assert!(
                ledger.blocking(&parent, 1).is_some(),
                "ledger must remain blocked on `{compound}` after `{skip_cmd}` pass"
            );
            ledger.record(pass(expected_id));
            assert!(
                ledger.is_empty(),
                "ledger must clear `{compound}` once `{expected_id}` passes"
            );
        }

        // Preserve info+compile, skip+suite, compile+suite, and standalone skip check ids.
        assert_eq!(
            check_id_for("shell_exec", "pytest --version && cargo check"),
            "cargo check"
        );
        assert_eq!(
            check_id_for("shell_exec", "pytest --collect-only && cargo test"),
            "cargo test"
        );
        assert_eq!(
            check_id_for("shell_exec", "cargo check && cargo test"),
            "cargo test"
        );
        assert_eq!(
            check_id_for("shell_exec", "pytest --collect-only"),
            "pytest --collect-only"
        );
    }
}
