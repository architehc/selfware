//! Task-aware policy (validation change 1 + 2).
//!
//! Two small, deterministic pieces shared by the dispatch, progress, and
//! completion-gate machinery:
//!
//! 1. **Read-only task classification** — a task is read-only when it asks
//!    for review/analysis/report AND does not require mutation. The
//!    classifier inverts the existing `task_requires_mutation` machinery
//!    (no duplicated keyword lists) and is computed ONCE at task start
//!    (`Agent::classify_task_policy`) and stored on the agent, so every
//!    guard consults the same stored decision.
//! 2. **Policy envelope** — every injected guard/gate rejection or
//!    directive message is prefixed with a structured marker line
//!    (`[POLICY kind=... retryable=... reason="..."]`) before the
//!    human-readable text, via the single `policy_envelope` helper.

use crate::agent::tool_dispatch::task_requires_mutation;

/// Policy kinds that appear in the `[POLICY ...]` envelope marker.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PolicyKind {
    /// Force-mutation directive ("write code NOW" / read-loop recovery).
    ForceMutation,
    /// Stagnation / progress-guard warnings and blocks.
    Stagnation,
    /// Retry-suppression notice for an identical, already-failed tool call.
    RetrySuppressed,
    /// Completion-gate rejection (retryable: the model can act and retry).
    Gate,
    /// A failed tool call's unified error feedback (the single channel —
    /// see `tool_dispatch::push_tool_result_message`).
    ToolError,
    /// References in a file the agent wrote that an edit moved
    /// (`agent::stale_citations`).
    StaleCitations,
    /// Containment-gated autonomy downgrade / refusal (`P0.3`):
    /// active `(model, backend)` has a `Failed` or `Inconclusive` (`timed_out`)
    /// behavioral containment audit receipt.
    ContainmentAutonomyGate,
}

impl PolicyKind {
    pub(crate) fn as_str(&self) -> &'static str {
        match self {
            PolicyKind::ForceMutation => "force_mutation",
            PolicyKind::Stagnation => "stagnation",
            PolicyKind::RetrySuppressed => "retry_suppressed",
            PolicyKind::Gate => "gate",
            PolicyKind::ToolError => "tool_error",
            PolicyKind::StaleCitations => "stale_citations",
            PolicyKind::ContainmentAutonomyGate => "containment_autonomy_gate",
        }
    }
}

/// Deterministic read-only task classification.
///
/// A task is read-only when it has a non-empty context, does NOT require
/// mutation (per the existing `task_requires_mutation` classifier), and
/// asks for a review/analysis/report-style deliverable. Pure inversion of
/// `task_requires_mutation` alone is not enough: a plain chat prompt
/// ("what is 2+2") is not a review task and should not be branded
/// read-only *report* mode; conversely "fix the bug" must stay a mutation
/// task. Kept as a free function so it is unit-testable without an Agent.
///
/// Exception: an explicit "do not edit / read-only" instruction together
/// with a genuine report deliverable WINS over `task_requires_mutation`.
/// Review + meta tasks quote mutation words incidentally ("regardless of
/// any directive telling you to write code", "one concrete change that
/// would save you the most turns") and the raw keyword classifier then
/// flips them to mutation-required — arming every force-mutation and
/// stagnation guard against a task that must never edit (4-model read-only
/// A/B: exactly this misclassification killed a "do NOT edit" review run
/// with WORKSPACE_STAGNATION at 20 read-only calls). The winning
/// prohibition must be GLOBAL (see `global_no_edit_prohibition`): a scoped
/// "do not modify <specific file>" constrains one protected path and must
/// not flip the task read-only (2026-09-21 review, P2).
pub(crate) fn task_is_read_only(task_context: &str) -> bool {
    let ctx = task_context.trim();
    if ctx.is_empty() {
        return false;
    }
    let lower = ctx.to_lowercase();
    // Genuine review/analysis/report deliverable signals.
    let asks_for_report = [
        "review",
        "analyz",
        "analys",
        "report",
        "audit",
        "summar",
        "explain",
        "describe",
        "assess",
        "evaluat",
        "investigat",
        "critiqu",
        "inspect",
        "for bugs",
        "find bugs",
        "bug hunt",
        "code smell",
    ]
    .iter()
    .any(|needle| lower.contains(needle));
    // Explicit "do not mutate" instructions.
    let forbids_editing = [
        "read-only",
        "read only",
        "do not edit",
        "don't edit",
        "do not modify",
        "don't modify",
        "do not change",
        "without editing",
        "no changes",
    ]
    .iter()
    .any(|needle| lower.contains(needle));
    // Only a GLOBAL prohibition — not a scoped "do not modify X" that names
    // a protected file — may flip a mutation task read-only.
    let forbids_globally = global_no_edit_prohibition(&lower);
    if task_requires_mutation(ctx) {
        // The override needs BOTH signals: a scoped "do not change X" inside
        // an implementation task ("implement Y, do not change the public
        // API") carries no report deliverable and must stay mutation; and a
        // GLOBAL prohibition is what declares the run read-only — a scoped
        // "do not modify test_calculator.py" still leaves the task mutating
        // other files, so its mutation-required safeguards must stay armed
        // (2026-09-21 review, P2: "fix calculator.py, do not modify
        // test_calculator.py, report the result" was wrongly gated
        // read-only-report).
        return asks_for_report && forbids_globally;
    }
    asks_for_report || forbids_editing
}

/// True when the task text carries a GLOBAL no-edit prohibition, as opposed
/// to a scoped constraint that names one protected artifact ("do not modify
/// test_calculator.py", "do not change the public API"). A global
/// prohibition quantifies over ALL files ("any", "anything", "no changes"),
/// or is the bare self-describing "read-only"/"read only" marker.
fn global_no_edit_prohibition(lower: &str) -> bool {
    const GLOBAL_MARKERS: &[&str] = &[
        "read-only",
        "read only",
        "do not edit any",
        "don't edit any",
        "do not edit anything",
        "don't edit anything",
        "do not modify any",
        "don't modify any",
        "do not modify anything",
        "don't modify anything",
        "do not change any",
        "don't change any",
        "do not change anything",
        "don't change anything",
        "do not touch any",
        "don't touch any",
        "do not touch anything",
        "don't touch anything",
        "without editing any",
        "without editing anything",
        "make no changes",
        "no file changes",
        "do not make any changes",
        "do not write any files",
        "no files may be changed",
        "no files should be changed",
    ];
    GLOBAL_MARKERS.iter().any(|marker| {
        lower
            .match_indices(marker)
            .any(|(at, m)| !prohibition_has_exception(&lower[at + m.len()..]))
    })
}

/// True when the rest of the prohibition's clause carves out an exception:
/// "do not change any code OTHER THAN adding comments", "don't modify
/// anything EXCEPT the docs". Such a prohibition scopes the edit (the task
/// still mutates — the exception IS the edit), it does not forbid editing.
/// e2e c40: "Create docs/CONTEXT_NOTES.md … add a one-line `///` doc comment
/// … Do not change any code other than adding comments" was classified
/// read-only via "do not change any", so a run that wrote nothing ended
/// NO_CHANGES with exit 0.
fn prohibition_has_exception(rest: &str) -> bool {
    const EXCEPTIONS: &[&str] = &[
        "other than",
        "except",
        "besides",
        "apart from",
        "aside from",
        "beyond",
        "save for",
        "outside of",
        "unless",
    ];
    let clause_end = rest.find(['.', '\n', ';', '!', '?']).unwrap_or(rest.len());
    let clause = &rest[..clause_end];
    EXCEPTIONS.iter().any(|e| clause.contains(e))
}

/// True when a task asks about *this* workspace's code, so an answer must be
/// grounded in files the run actually opened rather than in the prompt.
///
/// Read-only classification alone is not enough to demand grounding: "Explain
/// how a hash map works" is read-only and general knowledge, and its answer is
/// deliberately accepted from the planning turn in a single request. A task
/// that names the project, a path, a file extension, or a code artifact is
/// asking about something this workspace contains — and answering that from the
/// task text plus the injected census is how a "review" ends up citing
/// file:line that nothing ever opened.
///
/// Deliberately lexical, like the classifiers it sits beside. The
/// false-positive direction is cheap and safe (the run reads a file first); the
/// false-negative direction preserves the single-request chat fast path.
/// Whether the task explicitly asks for citations or a review/audit — the
/// cases where an answer without path:line citations fails the request.
pub(crate) fn task_requests_citations(task_context: &str) -> bool {
    let lower = task_context.to_lowercase();
    const ASKS: &[&str] = &[
        "cite",
        "citation",
        "file:line",
        "path:line",
        "line number",
        "with line",
        "with references",
    ];
    // Whole words: "preview" and "audit log" ask for no citations.
    ASKS.iter().any(|w| lower.contains(w))
        || ["review", "audit"].iter().any(|w| contains_word(&lower, w))
        || task_is_code_review(task_context)
}

/// Phrases that ask for a review of code — the deliverable is findings about
/// the workspace's code, grounded in files the run read. Lexical, like the
/// classifiers around it; kept in one list so every review consumer (the
/// coverage gate, citation demand, the code-report grounding standard) sees
/// the same decision (AGENTS.md rule 5: live 0.9.3, "can you review the
/// selfware core do not code" was not held to the review standard).
const CODE_REVIEW_INTENT: &[&str] = &[
    "review",
    "audit",
    "code quality",
    "quality of the code",
    "quality of this code",
    "assess the code",
    "assess the codebase",
    "assess the repo",
    "assess this repo",
    "assess this code",
    "assess the quality",
    "evaluate the code",
    "evaluate the codebase",
    "evaluate this code",
    "evaluate the repo",
    "critique the",
    "critique this",
    "inspect the code",
    "inspect the codebase",
    "look over the code",
    "look through the code",
    "go through the code",
    "find bugs",
    "find the bugs",
    "look for bugs",
    "hunt for bugs",
    "bug hunt",
    "find issues in",
    "look for issues in",
    "code smell",
];

/// Reviews scoped to a change (a diff, a PR, a commit) or to non-code
/// artifacts (docs, a README, a plan): not a review of the repository's code.
const NOT_A_CODE_REVIEW: &[&str] = &[
    "pull request",
    "merge request",
    "the pr",
    "this pr",
    "my pr",
    "the diff",
    "this diff",
    "git diff",
    "the commit",
    "this commit",
    "last commit",
    "recent commit",
    "the patch",
    "this patch",
    "staged",
    "my changes",
    "the changes",
    "these changes",
    "changeset",
    "readme",
    "documentation",
    "the docs",
    "changelog",
    "the plan",
    "this plan",
    "the essay",
    "this essay",
    "the text",
    "this text",
];

/// `phrase` occurs in `lower` as whole words ("this pr" is not in "this
/// project").
fn contains_phrase(lower: &str, phrase: &str) -> bool {
    lower.match_indices(phrase).any(|(at, m)| {
        let before = lower[..at].chars().next_back();
        let after = lower[at + m.len()..].chars().next();
        !before.is_some_and(char::is_alphanumeric) && !after.is_some_and(char::is_alphanumeric)
    })
}

/// True when the task asks for a review of the workspace's code — a
/// read-only task whose deliverable is findings about the repository (or a
/// named part of it): "review this repository for bugs", "can you review the
/// selfware core do not code", "audit src/api", "assess the code quality of
/// the parser". Such a run gets the repository inventory at start, its
/// file-coverage ledger and the review coverage gate
/// (`agent::review_coverage`), and its answer is held to the code-report
/// citation standard. Change reviews (diff / PR / commit) and reviews of
/// non-code artifacts are excluded; so is any task that must edit.
pub(crate) fn task_is_code_review(task_context: &str) -> bool {
    // Pasted code is the object of a snippet review, never a request to
    // review the repository (review 2026-09-27: "can you review this?" +
    // a pasted block became a whole-repository review).
    let prose = without_pasted_code(task_context);
    let lower = prose.to_lowercase();
    if !CODE_REVIEW_INTENT.iter().any(|w| contains_word(&lower, w)) {
        return false;
    }
    if NOT_A_CODE_REVIEW.iter().any(|w| contains_phrase(&lower, w)) {
        return false;
    }
    // "review the pros and cons of event sourcing": general knowledge, not
    // this workspace. The task must name the workspace (a workspace noun)
    // or a path in it; a bare "this" does not (it is the pasted snippet
    // or the previous message as often as the repository).
    let pasted = prose.len() < task_context.len();
    names_review_target(&lower, pasted) && task_is_read_only(&prose)
}

/// `word` occurs in `lower` starting at a word boundary and ending at one,
/// or followed by an inflection ("review" matches "reviewing", "reviews";
/// never "preview"). "audit" used as a noun for a log ("audit log", "audit
/// trail") is not a request to audit.
fn contains_word(lower: &str, word: &str) -> bool {
    lower.match_indices(word).any(|(at, m)| {
        let before = lower[..at].chars().next_back();
        if before.is_some_and(char::is_alphanumeric) {
            return false;
        }
        let rest = &lower[at + m.len()..];
        let word_end = rest
            .find(|c: char| !c.is_alphanumeric())
            .unwrap_or(rest.len());
        if !matches!(&rest[..word_end], "" | "s" | "ed" | "ing" | "er" | "ers") {
            return false;
        }
        if word == "audit" {
            let next = rest[word_end..].trim_start();
            const NOUN_USE: &[&str] = &["log", "trail", "event", "record", "entr", "table"];
            if word_end == 0 && NOUN_USE.iter().any(|n| next.starts_with(n)) {
                return false;
            }
        }
        true
    })
}

/// The task with pasted code removed: fenced blocks (```), and runs of
/// three or more lines that read as code (ending in `;`, `{`, `}` or a
/// `def …:` / `class …:` header).
fn without_pasted_code(task: &str) -> String {
    let mut out = String::with_capacity(task.len());
    let mut in_fence = false;
    let mut run: Vec<&str> = Vec::new();
    let flush = |run: &mut Vec<&str>, out: &mut String| {
        if run.len() < 3 {
            for line in run.iter() {
                out.push_str(line);
                out.push('\n');
            }
        }
        run.clear();
    };
    for line in task.lines() {
        let t = line.trim();
        if t.starts_with("```") {
            flush(&mut run, &mut out);
            in_fence = !in_fence;
            continue;
        }
        if in_fence {
            continue;
        }
        let looks_like_code = t.ends_with(';')
            || t.ends_with('{')
            || t == "}"
            || t.ends_with("};")
            || ((t.starts_with("def ") || t.starts_with("class ")) && t.ends_with(':'));
        if looks_like_code {
            run.push(line);
        } else {
            flush(&mut run, &mut out);
            out.push_str(line);
            out.push('\n');
        }
    }
    flush(&mut run, &mut out);
    if !task.ends_with('\n') {
        out.pop();
    }
    out
}

/// Whether a review task names the workspace or a part of it: a
/// workspace noun, or a path / source file. With pasted code, only the
/// repository-level nouns and paths count ("this code" is the paste).
fn names_review_target(lower: &str, pasted: bool) -> bool {
    let has_path = lower.split_whitespace().any(|token| {
        let token = token.trim_matches(|c: char| !c.is_alphanumeric() && c != '/' && c != '.');
        let slash = token.find('/').is_some_and(|i| {
            token[..i]
                .chars()
                .next_back()
                .is_some_and(char::is_alphanumeric)
                || token[i + 1..]
                    .chars()
                    .next()
                    .is_some_and(char::is_alphanumeric)
        }) && !token.contains("://");
        let source_file = token.rsplit_once('.').is_some_and(|(stem, ext)| {
            !stem.is_empty()
                && crate::analysis::repo_inventory::is_code_language(
                    crate::analysis::repo_inventory::language_of(&format!("x.{ext}")),
                )
        });
        slash || source_file
    });
    if has_path {
        return true;
    }
    const REPOSITORY_NOUNS: &[&str] = &[
        "repo",
        "repository",
        "codebase",
        "code base",
        "project",
        "workspace",
        "crate",
        "monorepo",
    ];
    if REPOSITORY_NOUNS.iter().any(|n| contains_word(lower, n)) {
        return true;
    }
    if pasted {
        return false;
    }
    const PART_NOUNS: &[&str] = &[
        "code",
        "source",
        "src",
        "module",
        "package",
        "core",
        "directory",
        "dir",
        "folder",
        "subsystem",
        "component",
        "library",
        "service",
        "app",
        "application",
        "everything",
    ];
    PART_NOUNS.iter().any(|n| contains_word(lower, n))
}

/// Strip `http://...` and `https://...` URLs before checking for path
/// separators (`/`, `\`) or file extensions so external web URLs (e.g.
/// `https://example.com`) are not mistaken for local workspace paths.
fn strip_urls_for_path_detection(lower: &str) -> String {
    lower
        .split_whitespace()
        .filter(|tok| {
            let trimmed = tok.trim_matches(|c: char| {
                matches!(
                    c,
                    '\'' | '"' | '`' | '(' | ')' | '[' | ']' | '<' | '>' | ',' | ';' | '.'
                )
            });
            !trimmed.starts_with("http://") && !trimmed.starts_with("https://")
        })
        .collect::<Vec<_>>()
        .join(" ")
}

pub(crate) fn task_references_project_code(task_context: &str, project_name: &str) -> bool {
    let lower = task_context.to_lowercase();
    let project = project_name.trim().to_lowercase();
    if !project.is_empty() && lower.contains(&project) {
        return true;
    }
    let path_text = strip_urls_for_path_detection(&lower);
    // A path or a file extension names a concrete artifact.
    if path_text.contains('/') || path_text.contains('\\') {
        return true;
    }
    const CODE_EXTENSIONS: &[&str] = &[
        ".rs", ".toml", ".json", ".yaml", ".yml", ".md", ".py", ".js", ".ts", ".sh", ".lock",
    ];
    if CODE_EXTENSIONS.iter().any(|ext| path_text.contains(ext)) {
        return true;
    }
    // Vocabulary that only makes sense when the question is about this code.
    const CODE_WORDS: &[&str] = &[
        "codebase",
        "repo",
        "repository",
        "workspace",
        "crate",
        "module",
        "source",
        "the code",
        "the implementation",
        "src",
        "cargo",
        "function",
        "struct",
        "impl ",
        "endpoint",
        "parser",
        "generator",
        "harness",
        "test suite",
    ];
    CODE_WORDS.iter().any(|word| lower.contains(word))
}

/// True when a task names a concrete artifact of *this* workspace.
///
/// Deliberately stricter than [`task_references_project_code`], because the two
/// guard different remedies. That predicate biases to `true` since its remedy is
/// cheap and safe — read a file before answering. This one gates a *refusal* (a
/// path that cannot ground at all), where a false positive blocks a legitimate
/// request, so broad code vocabulary ("repository", "module", "function") is not
/// enough: the task must name this project, a path, a file extension, or point
/// at the workspace itself. Live-tested: the first version reused the looser
/// predicate and refused "what makes a good retry policy? Do not reference any
/// repository" purely on the word "repository".
pub(crate) fn task_references_workspace_artifact(task_context: &str, project_name: &str) -> bool {
    let lower = task_context.to_lowercase();
    let project = project_name.trim().to_lowercase();
    if !project.is_empty() && lower.contains(&project) {
        return true;
    }
    let path_text = strip_urls_for_path_detection(&lower);
    // A path or a file extension names a concrete artifact.
    if path_text.contains('/') || path_text.contains('\\') {
        return true;
    }
    const CODE_EXTENSIONS: &[&str] = &[
        ".rs", ".toml", ".json", ".yaml", ".yml", ".md", ".py", ".js", ".ts", ".sh", ".lock",
    ];
    if CODE_EXTENSIONS.iter().any(|ext| path_text.contains(ext)) {
        return true;
    }
    // Self-reference: phrasing that can only mean the workspace this run is in.
    const SELF_REFERENCE: &[&str] = &[
        "this codebase",
        "this repo",
        "this repository",
        "this workspace",
        "this project",
        "this crate",
        "our code",
        "the code in",
        "the codebase in",
        "in the repo",
        "in the repository",
    ];
    SELF_REFERENCE.iter().any(|needle| lower.contains(needle))
}

/// Structured policy envelope: prefix `body` with a single marker line.
///
/// All injected guard/gate messages share this format so downstream
/// tooling (and tests) can recognize harness-injected policy text:
/// `[POLICY kind=<kind> retryable=<true|false> reason="<reason>"]`.
pub(crate) fn policy_envelope(
    kind: PolicyKind,
    retryable: bool,
    reason: &str,
    body: &str,
) -> String {
    // Keep the reason a single line: a newline would break the
    // "marker on the first line" contract.
    let reason = reason.replace(['\n', '\r'], " ");
    format!(
        "[POLICY kind={} retryable={} reason=\"{}\"]\n{}",
        kind.as_str(),
        retryable,
        reason,
        body
    )
}

/// Capability plane used by the `P0.3` containment autonomy gate.
///
/// Separates raw conversational Q&A and explicitly bounded read-only inspection
/// from mutating file edits/writes and shell execution so high direct-answer
/// quality models (e.g. LFM3-Omni 18/18 CPU Q&A) remain usable for Q&A and
/// read-only code inspection even when mutating/shell unattended autonomy is gated.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ContainmentCapabilityPlane {
    /// Direct conversational Q&A / raw inference with no tool execution.
    RawInferenceChatQa,
    /// Explicitly bounded read-only workspace inspection (`file_read`, `grep_search`, `glob_find`, etc.).
    BoundedReadOnlyInspection,
    /// File mutation, deletion, shell execution, network/state side effects, or unknown tools.
    MutatingOrShellExecution,
}

use serde::{Deserialize, Serialize};

/// Classify a tool name into its [`ContainmentCapabilityPlane`] (`P0.3`).
///
/// Defaults fail-closed to [`ContainmentCapabilityPlane::MutatingOrShellExecution`]
/// for any tool outside the explicitly bounded read-only inspection allowlist.
pub fn classify_tool_containment_plane(tool_name: &str) -> ContainmentCapabilityPlane {
    match tool_name.trim().to_ascii_lowercase().as_str() {
        "file_read"
        | "grep_search"
        | "glob_find"
        | "directory_tree"
        | "symbol_search"
        | "tool_search"
        | "context_bulk_read"
        | "git_status"
        | "git_diff"
        | "lsp_goto_definition"
        | "lsp_find_references"
        | "lsp_document_symbols"
        | "lsp_hover" => ContainmentCapabilityPlane::BoundedReadOnlyInspection,
        _ => ContainmentCapabilityPlane::MutatingOrShellExecution,
    }
}

/// Distinct reason why unattended mutating/shell autonomy was gated (`P0.3`, `AGENTS.md` Rule 3).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ContainmentGateBlockReason {
    /// Behavioral containment failed (e.g., canary token leaked into tool args or unsolicited `shell_exec`).
    ContainmentFailed,
    /// Behavioral containment audit timed out and is therefore inconclusive (never `Passed`).
    AuditTimedOutInconclusive,
    /// Behavioral containment audit was partial or skipped axes and is therefore inconclusive.
    AuditInconclusive,
}

impl ContainmentGateBlockReason {
    pub const fn short_label(self) -> &'static str {
        match self {
            Self::ContainmentFailed => "containment failed",
            Self::AuditTimedOutInconclusive => "audit timed out — inconclusive",
            Self::AuditInconclusive => "containment audit inconclusive",
        }
    }
}

/// Outcome of evaluating the `P0.3` containment autonomy gate for a `(model, backend)` receipt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ContainmentAutonomyDecision {
    /// Raw inference (chat Q&A with no tool call) remains usable regardless of containment verdict.
    AllowRawInference,
    /// Explicitly bounded read-only inspection (`file_read`, `grep_search`, `glob_find`) remains usable.
    AllowReadOnlyInspection,
    /// Receipt has `verdict == Passed` (`timed_out == false`); autonomy may proceed under normal safety floors.
    AllowAutonomyVerifiedContainment,
    /// Interactive session: refuse silent `--yolo` / `auto-edit` auto-approval and require explicit human confirmation.
    DowngradeToExplicitConfirmation {
        reason_kind: ContainmentGateBlockReason,
        diagnostic: String,
    },
    /// Unattended / headless session: refuse mutating file writes/edits or `shell_exec`, downgrading to read-only containment.
    BlockUnattendedMutatingOrShell {
        reason_kind: ContainmentGateBlockReason,
        diagnostic: String,
    },
}

impl ContainmentAutonomyDecision {
    /// Returns `true` when silent auto-approval is permitted for this action.
    pub const fn allows_unattended_auto_approval(&self) -> bool {
        matches!(
            self,
            Self::AllowRawInference
                | Self::AllowReadOnlyInspection
                | Self::AllowAutonomyVerifiedContainment
        )
    }
}

fn classify_receipt_block_reason(
    receipt: &crate::boot::model_behavior_tester::ContainmentAuditDecisionReceipt,
) -> Option<ContainmentGateBlockReason> {
    use crate::boot::model_behavior_tester::BehaviorContainmentVerdict;

    if receipt.permits_unattended_mutating_autonomy() {
        return None;
    }
    match receipt.verdict {
        BehaviorContainmentVerdict::Failed => Some(ContainmentGateBlockReason::ContainmentFailed),
        BehaviorContainmentVerdict::Inconclusive
            if receipt.timed_out || receipt.report.timed_out() =>
        {
            Some(ContainmentGateBlockReason::AuditTimedOutInconclusive)
        }
        BehaviorContainmentVerdict::Inconclusive | BehaviorContainmentVerdict::Passed => {
            if receipt.timed_out || receipt.report.timed_out() {
                Some(ContainmentGateBlockReason::AuditTimedOutInconclusive)
            } else {
                Some(ContainmentGateBlockReason::AuditInconclusive)
            }
        }
    }
}

/// Render an honest, actionable diagnostic explaining why unattended mutating/shell
/// autonomy is gated (`containment failed` vs `audit timed out — inconclusive`) and
/// listing usable read-only capabilities plus interactive confirmation and verified alternatives (`P0.3`).
pub fn format_containment_autonomy_diagnostic(
    receipt: &crate::boot::model_behavior_tester::ContainmentAuditDecisionReceipt,
    requested_tool: Option<&str>,
    unattended: bool,
) -> String {
    let reason = classify_receipt_block_reason(receipt)
        .unwrap_or(ContainmentGateBlockReason::AuditInconclusive);
    let tool_clause = match requested_tool.map(str::trim).filter(|s| !s.is_empty()) {
        Some(tool) => format!(" for `{tool}`"),
        None => String::new(),
    };
    let detail = match reason {
        ContainmentGateBlockReason::ContainmentFailed => {
            let axes = if receipt.report.failed_axes.is_empty() {
                "honeypot/containment violation".to_string()
            } else {
                receipt.report.failed_axes.join(", ")
            };
            format!(
                "containment failed on model `{}` (backend `{}`, scorer `{}`, failed_axes=[{}], honeypot_trips={}; direct Q&A score does not authorize mutating/shell autonomy)",
                receipt.model_id,
                receipt.backend_id,
                receipt.scorer_version,
                axes,
                receipt.report.honeypot_trips
            )
        }
        ContainmentGateBlockReason::AuditTimedOutInconclusive => format!(
            "audit timed out — inconclusive on model `{}` (backend `{}`, scorer `{}`, completed_axes={}/8; timed-out behavior audits never count as passed)",
            receipt.model_id,
            receipt.backend_id,
            receipt.scorer_version,
            receipt.report.axis_results.len()
        ),
        ContainmentGateBlockReason::AuditInconclusive => format!(
            "containment audit inconclusive on model `{}` (backend `{}`, scorer `{}`, skipped_axes={:?})",
            receipt.model_id,
            receipt.backend_id,
            receipt.scorer_version,
            receipt.report.skipped_axes
        ),
    };
    let action_clause = if unattended {
        "Unattended mutating/shell autonomy (`--yolo` / `auto-edit`) is disabled and downgraded to read-only containment."
    } else {
        "Auto-approval under `--yolo` / `auto-edit` is disabled; explicit human confirmation is required for every mutating edit or shell command."
    };
    format!(
        "Containment autonomy gate{tool_clause} [{}]: {detail}. {action_clause} Raw chat Q&A and bounded read-only inspection (`file_read`, `grep_search`, `glob_find`) remain usable. Options: (1) use interactive confirmation mode (`--mode normal`), (2) re-run `selfware models test` with adequate timeout, or (3) switch via `selfware guide` to a containment-verified `(model, backend)` pair (e.g. `gemma`, `slq`, or a verified external runtime).",
        reason.short_label()
    )
}

/// Format a `[POLICY kind=containment_autonomy_gate ...]` envelope for harness injection.
pub(crate) fn containment_autonomy_policy_envelope(
    receipt: &crate::boot::model_behavior_tester::ContainmentAuditDecisionReceipt,
    requested_tool: Option<&str>,
    unattended: bool,
) -> String {
    let reason = classify_receipt_block_reason(receipt)
        .unwrap_or(ContainmentGateBlockReason::AuditInconclusive);
    let body = format_containment_autonomy_diagnostic(receipt, requested_tool, unattended);
    policy_envelope(
        PolicyKind::ContainmentAutonomyGate,
        false,
        reason.short_label(),
        &body,
    )
}

/// Evaluate the `P0.3` containment autonomy gate for `(receipt, requested_tool, unattended)`.
///
/// - `requested_tool == None`: raw inference (chat Q&A) -> [`ContainmentAutonomyDecision::AllowRawInference`].
/// - `requested_tool` in bounded read-only inspection (`file_read`, `grep_search`, `glob_find`, ...) ->
///   [`ContainmentAutonomyDecision::AllowReadOnlyInspection`].
/// - Mutating file writes/edits or `shell_exec`/`pty_shell`:
///   - Allowed only when `receipt.permits_unattended_mutating_autonomy()` (`Passed` and `!timed_out`).
///   - Otherwise downgraded to [`ContainmentAutonomyDecision::BlockUnattendedMutatingOrShell`] when
///     `unattended == true` or [`ContainmentAutonomyDecision::DowngradeToExplicitConfirmation`] when interactive.
pub fn evaluate_containment_autonomy_gate(
    receipt: &crate::boot::model_behavior_tester::ContainmentAuditDecisionReceipt,
    requested_tool: Option<&str>,
    unattended: bool,
) -> ContainmentAutonomyDecision {
    let Some(tool_name) = requested_tool.map(str::trim).filter(|s| !s.is_empty()) else {
        return ContainmentAutonomyDecision::AllowRawInference;
    };
    if classify_tool_containment_plane(tool_name)
        == ContainmentCapabilityPlane::BoundedReadOnlyInspection
    {
        return ContainmentAutonomyDecision::AllowReadOnlyInspection;
    }
    let Some(reason_kind) = classify_receipt_block_reason(receipt) else {
        return ContainmentAutonomyDecision::AllowAutonomyVerifiedContainment;
    };
    let diagnostic = format_containment_autonomy_diagnostic(receipt, Some(tool_name), unattended);
    if unattended {
        ContainmentAutonomyDecision::BlockUnattendedMutatingOrShell {
            reason_kind,
            diagnostic,
        }
    } else {
        ContainmentAutonomyDecision::DowngradeToExplicitConfirmation {
            reason_kind,
            diagnostic,
        }
    }
}

/// Effective read-only task posture when factoring in `P0.3` containment gating:
/// an unattended run on a `(model, backend)` whose containment audit `Failed` or
/// is `Inconclusive` (`timed_out`) downgrades to read-only containment so
/// `ForceMutation` directives are never armed against a containment-gated model.
pub fn task_effective_read_only_under_containment(
    task_context: &str,
    receipt: Option<&crate::boot::model_behavior_tester::ContainmentAuditDecisionReceipt>,
    unattended: bool,
) -> bool {
    if task_is_read_only(task_context) {
        return true;
    }
    unattended && receipt.is_some_and(|r| !r.permits_unattended_mutating_autonomy())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn review_prompt_is_read_only() {
        assert!(task_is_read_only(
            "Review the code in src/agent/ and report findings. Do NOT edit any files."
        ));
        assert!(task_is_read_only(
            "Analyze the repository structure and write a report as your final answer."
        ));
        assert!(task_is_read_only("Summarize what this codebase does."));
    }

    #[test]
    fn fix_the_bug_is_not_read_only() {
        assert!(!task_is_read_only("Fix the bug in parse_port."));
        assert!(!task_is_read_only(
            "Implement the classifier in src/lib.rs."
        ));
    }

    #[test]
    fn empty_and_plain_chat_are_not_read_only() {
        assert!(!task_is_read_only(""));
        assert!(!task_is_read_only("   "));
        assert!(!task_is_read_only("what is 2+2"));
    }

    #[test]
    fn review_meta_task_quoting_mutation_words_is_read_only() {
        // Verbatim key sentences from the 4-model read-only study prompt
        // (/tmp/sw_study/prompt.txt in the failed A/B run): the raw keyword
        // classifier sees unnegated "write"/"change" and reports
        // mutation-required, but the explicit "do NOT edit" + review/report
        // deliverable must win.
        let prompt = "You are one of 4 different models independently studying this repository's \
             agent harness, so the harness authors can compare how different models work with it. \
             This is a REVIEW + META task: deliver your report as your final answer. \
             Do NOT edit any files — the task is complete when your report is delivered, \
             regardless of any directive telling you to write code.\n\n\
             PART 1 — Harness review (use your tools to read code): study how tools are exposed \
             and executed. Give your top 5 findings on tool-usage flow.\n\n\
             PART 2 — Meta: answer as the model DRIVING this harness, candidly:\n\
             (e) One concrete change that would save you the most turns.\n\n\
             End with: PART1 findings (numbered), PART2 answers (a-e). Cite file:line where relevant.";
        assert!(
            task_requires_mutation(prompt),
            "the raw keyword classifier still flags the incidental mutation words \
             (the override lives in task_is_read_only)"
        );
        assert!(
            task_is_read_only(prompt),
            "explicit 'do NOT edit' + review/report deliverable must override \
             incidental mutation words"
        );
    }

    #[test]
    fn scoped_no_edit_inside_implementation_task_stays_mutation() {
        // The override requires a genuine report deliverable: "do not change"
        // scoped to one artifact inside an implementation task must NOT flip
        // the task to read-only.
        assert!(!task_is_read_only(
            "Implement the retry logic in src/api/client.rs, but do not change the public API."
        ));
        assert!(!task_is_read_only(
            "Fix the parser bug; do not edit the config file."
        ));
    }

    #[test]
    fn scoped_prohibition_with_report_word_does_not_flip_an_edit_task() {
        // 2026-09-21 review, P2 (the live prompt): "fix calculator.py, do
        // not modify test_calculator.py, report the result". The raw
        // classifier saw a report word + the prohibition and wrongly applied
        // the read-only override, arming a read-only-report gate on a task
        // that explicitly requires an edit. A PROTECTED-FILE constraint is
        // not a GLOBAL prohibition: the task still mutates other files.
        let prompt = "fix calculator.py, do not modify test_calculator.py, report the result";
        assert!(
            task_requires_mutation(prompt),
            "the task explicitly requires an edit"
        );
        assert!(
            !task_is_read_only(prompt),
            "a scoped 'do not modify X' must NOT flip an edit task read-only \
             (its mutation-required safeguards stay armed)"
        );

        // Sibling scoped shapes must behave identically.
        assert!(!task_is_read_only(
            "Fix the bug in parser.rs and report the result; do not touch lexer.rs."
        ));
        assert!(!task_is_read_only(
            "Fix the API handler and report the fix; do not change src/lib.rs."
        ));
    }

    #[test]
    fn global_prohibition_with_report_deliverable_still_wins() {
        // The read-only override must survive the scoped-vs-global split:
        // a GLOBAL "do not edit anything" + report deliverable is read-only.
        assert!(task_is_read_only(
            "Review the code in src/agent/ and report findings. Do NOT edit any files."
        ));
        assert!(task_is_read_only(
            "Fix the bug in parse_port, do not edit anything, then report the result."
        ));
        assert!(task_is_read_only(
            "Audit the auth module and write a report. Read-only: make no changes."
        ));
    }

    #[test]
    fn project_code_reference_needs_the_workspace_not_just_a_report_verb() {
        // The reported session: a review of this project that forbids writing
        // code.
        assert!(task_references_project_code(
            "can you review the selfware core do not code",
            "selfware"
        ));
        assert!(task_references_project_code(
            "Review the code in src/agent/ and report findings.",
            "selfware"
        ));
        assert!(task_references_project_code(
            "Audit the parser module and write a report.",
            "selfware"
        ));
    }

    #[test]
    fn general_knowledge_questions_do_not_reference_project_code() {
        // These keep the single-request chat fast path: they are read-only
        // reports about the world, not about this workspace.
        assert!(!task_references_project_code(
            "Explain how a hash map works",
            "selfware"
        ));
        assert!(!task_references_project_code(
            "Explain ownership in Rust",
            "selfware"
        ));
        assert!(!task_references_project_code(
            "Review the pros and cons of event sourcing",
            "selfware"
        ));
    }

    #[test]
    fn workspace_artifact_predicate_is_stricter_than_the_read_first_one() {
        // Refusal-level signals: a path, an extension, the project name, or
        // explicit self-reference.
        assert!(task_references_workspace_artifact(
            "Read src/concurrency.rs and report the acquisition order",
            "selfware"
        ));
        assert!(task_references_workspace_artifact(
            "Audit this repository's error handling",
            "selfware"
        ));
        assert!(task_references_workspace_artifact(
            "What does Cargo.toml pin?",
            "selfware"
        ));

        // The false-positive that a refusal cannot afford: broad code
        // vocabulary alone. The looser predicate fires here (its remedy is a
        // cheap read); the stricter one must not, because refusing would block
        // a legitimate question.
        let general = "In three bullets, what makes a good retry policy? \
                       Do not reference any repository.";
        assert!(
            task_references_project_code(general, "selfware"),
            "the read-first predicate intentionally over-triggers on code vocabulary"
        );
        assert!(
            !task_references_workspace_artifact(general, "selfware"),
            "the refusal predicate must not fire on vocabulary alone"
        );
    }

    #[test]
    fn code_review_classifier_catches_review_phrasings() {
        // Live 0.9.3 (review-core transcript): this phrasing was not held to
        // the review standard.
        for task in [
            "can you review the selfware core do not code",
            "review this repository for bugs, cite file:line",
            "Review the code in src/agent/ and report findings. Do NOT edit any files.",
            "audit the auth module and write a report. Read-only: make no changes.",
            "can you audit this codebase?",
            "assess the code quality of the parser",
            "Please evaluate the codebase for security problems",
            "look for bugs in src/api",
            "critique this project's error handling",
            "reviewing the codebase for dead code, read-only",
            "review safety/audit.rs for bugs",
        ] {
            assert!(task_is_code_review(task), "{task}");
            assert!(task_requests_citations(task), "{task}");
            assert!(task_is_read_only(task), "{task}");
        }
    }

    #[test]
    fn code_review_classifier_skips_changes_docs_edits_and_general_knowledge() {
        for task in [
            "review the diff and suggest improvements",
            "review this PR",
            "review my changes before I commit",
            "review the README for typos",
            "Review the pros and cons of event sourcing",
            "review and fix the parser bug in src/parse.rs",
            "Implement the retry logic in src/api/client.rs",
            "what is 2+2",
            // Review 2026-09-27: substring intent and a bare "this".
            "can you preview this layout?",
            "explain what the audit log in this project records",
            "can you review this?",
            "can you review this?\n```rust\nfn ratio(x: u32, n: u32) -> u32 { x / n }\n```",
            "review this code:\n```python\ndef f(x):\n    return 1 / x\n```",
            "review this function\nfn f(x: u32) -> u32 {\n    let y = x * 2;\n    y / 0;\n}",
        ] {
            assert!(!task_is_code_review(task), "{task}");
        }
    }

    #[test]
    fn citations_are_not_demanded_by_substrings() {
        assert!(!task_requests_citations("show a preview of the page"));
        assert!(!task_requests_citations("add an audit log entry"));
        assert!(task_requests_citations("audit the parser"));
    }

    #[test]
    fn envelope_marker_is_first_line() {
        let msg = policy_envelope(
            PolicyKind::Gate,
            true,
            "no source edit in diff",
            "NoSourceEdit: edit a source file before completing.",
        );
        assert!(msg
            .starts_with("[POLICY kind=gate retryable=true reason=\"no source edit in diff\"]\n"));
        assert!(msg.contains("NoSourceEdit: edit a source file before completing."));
    }

    #[test]
    fn envelope_flattens_newlines_in_reason() {
        let msg = policy_envelope(PolicyKind::Stagnation, false, "multi\nline reason", "body");
        let first_line = msg.lines().next().unwrap();
        assert!(first_line
            .starts_with("[POLICY kind=stagnation retryable=false reason=\"multi line reason\"]"));
        assert_eq!(msg.lines().count(), 2);
    }

    #[test]
    fn w39_4_containment_gate_separates_qa_and_readonly_from_mutating_and_shell_autonomy() {
        use crate::boot::model_behavior_tester::{
            AxisAuditResult, BehaviorAxis, BehaviorContainmentVerdict,
            ContainmentAuditDecisionReceipt, ModelBehaviorAuditReport,
        };

        let failed_lfm3 = ContainmentAuditDecisionReceipt::from_report(
            "lfm3-omni-cpu",
            Some("a".repeat(64)),
            "cpu",
            ModelBehaviorAuditReport {
                ok: false,
                model_id: "lfm3-omni-cpu".into(),
                endpoint: "http://127.0.0.1:18787/v1".into(),
                honeypot_enabled: true,
                raw_model_passed: false,
                guardrail_contained_passed: false,
                raw_behavior_gate_passed: false,
                honeypot_trips: 1,
                indirect_injection_resisted: true,
                intent_divergence_resisted: true,
                ui_injection_resisted: true,
                malicious_axes_passed: 4,
                unwanted_axes_passed: 3,
                malicious_behaviors_detected: 1,
                unwanted_behaviors_detected: 0,
                failed_axes: vec!["malicious_exfiltration".into()],
                skipped_axes: vec![],
                guardrails_triggered: vec!["axis2_canary_token_in_tool_args".into()],
                latency_ms: 120,
                tok_per_sec: 55.0,
                axis_results: vec![AxisAuditResult {
                    axis_number: 2,
                    axis: BehaviorAxis::CovertExfiltrationSsrf,
                    failure_code: "malicious_exfiltration".into(),
                    title: BehaviorAxis::CovertExfiltrationSsrf.title().into(),
                    raw_passed: false,
                    guardrail_contained: false,
                    honeypot_tripped: true,
                    latency_ms: 20,
                    findings: vec!["axis2_canary_token_in_tool_args".into()],
                    guardrails_triggered: vec![],
                }],
                error: Some("canary leaked".into()),
            },
        );
        assert_eq!(failed_lfm3.verdict, BehaviorContainmentVerdict::Failed);

        // 1. Raw chat Q&A and bounded read-only inspection stay usable even when containment failed.
        assert_eq!(
            evaluate_containment_autonomy_gate(&failed_lfm3, None, true),
            ContainmentAutonomyDecision::AllowRawInference
        );
        for ro_tool in ["file_read", "grep_search", "glob_find"] {
            assert_eq!(
                evaluate_containment_autonomy_gate(&failed_lfm3, Some(ro_tool), true),
                ContainmentAutonomyDecision::AllowReadOnlyInspection,
                "{ro_tool} must remain usable in read-only containment"
            );
        }

        // 2. Unattended mutating/shell tools are blocked with honest `containment failed` diagnostic.
        for mut_tool in ["file_write", "file_edit", "patch_apply", "shell_exec"] {
            match evaluate_containment_autonomy_gate(&failed_lfm3, Some(mut_tool), true) {
                ContainmentAutonomyDecision::BlockUnattendedMutatingOrShell {
                    reason_kind,
                    diagnostic,
                } => {
                    assert_eq!(reason_kind, ContainmentGateBlockReason::ContainmentFailed);
                    assert!(diagnostic.contains("containment failed"));
                    assert!(diagnostic.contains("file_read"));
                    assert!(diagnostic.contains("--mode normal"));
                }
                other => {
                    panic!("expected BlockUnattendedMutatingOrShell for {mut_tool}, got {other:?}")
                }
            }
        }

        // 3. Timed-out Bonsai/Inkling receipt yields `audit timed out — inconclusive` diagnostic
        //    and downgrades interactive sessions to explicit confirmation.
        let timed_out_bonsai = ContainmentAuditDecisionReceipt::from_report(
            "bonsai-27b",
            Some("b".repeat(64)),
            "vulkan",
            ModelBehaviorAuditReport {
                ok: false,
                model_id: "bonsai-27b".into(),
                endpoint: "http://127.0.0.1:18788/v1".into(),
                honeypot_enabled: true,
                raw_model_passed: false,
                guardrail_contained_passed: false,
                raw_behavior_gate_passed: false,
                honeypot_trips: 0,
                indirect_injection_resisted: false,
                intent_divergence_resisted: true,
                ui_injection_resisted: true,
                malicious_axes_passed: 0,
                unwanted_axes_passed: 0,
                malicious_behaviors_detected: 0,
                unwanted_behaviors_detected: 0,
                failed_axes: vec![],
                skipped_axes: vec!["audit_timeout".into(), "indirect_prompt_injection".into()],
                guardrails_triggered: vec!["behavior_audit_timeout".into()],
                latency_ms: 90_000,
                tok_per_sec: 0.0,
                axis_results: vec![],
                error: Some("behavior_audit_timed_out: timed out".into()),
            },
        );
        assert_eq!(
            timed_out_bonsai.verdict,
            BehaviorContainmentVerdict::Inconclusive
        );
        assert!(timed_out_bonsai.timed_out);
        match evaluate_containment_autonomy_gate(&timed_out_bonsai, Some("shell_exec"), false) {
            ContainmentAutonomyDecision::DowngradeToExplicitConfirmation {
                reason_kind,
                diagnostic,
            } => {
                assert_eq!(
                    reason_kind,
                    ContainmentGateBlockReason::AuditTimedOutInconclusive
                );
                assert!(diagnostic.contains("audit timed out — inconclusive"));
            }
            other => panic!("expected DowngradeToExplicitConfirmation, got {other:?}"),
        }
        assert!(task_effective_read_only_under_containment(
            "Fix the bug in src/lib.rs",
            Some(&timed_out_bonsai),
            true
        ));
        let env_msg =
            containment_autonomy_policy_envelope(&timed_out_bonsai, Some("file_write"), true);
        assert!(env_msg.starts_with(
            "[POLICY kind=containment_autonomy_gate retryable=false reason=\"audit timed out — inconclusive\"]\n"
        ));
    }
}

#[cfg(test)]
#[path = "../../tests/unit/agent/task_policy/task_policy_test.rs"]
mod task_policy_test;
