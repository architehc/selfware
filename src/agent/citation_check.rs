//! Deterministic citation verification for final answers (no model call).
//!
//! Evidence (context-validation run, 2026-09-24): a read-only review finished
//! with exit 0 and a "no P1/P2 defects" sign-off, yet it cited
//! `check_id_preserves_test_selectors_and_drops_flags` at
//! `verification_scope.rs:1046-1078` when the test starts at line 493 (and two
//! more tests hundreds of lines off). Exit 0 must not imply a grounded answer
//! (AGENTS.md rule 3).
//!
//! This module parses `path:line`, `path:line-line` (also `–`/`—`),
//! `path#Lnn[-Lmm]` citations, prose `line N` / `(line N)` references tied
//! to an unambiguous path (see `prose_citations`), associates a code-span symbol written right
//! before a citation ("`sym` (`path:l`)", "`sym` at path:l"), and checks each
//! against the workspace: the file exists, the range is inside it, and the
//! named symbol appears within the cited range (± `LINE_TOLERANCE`). When it
//! does not, the file is searched and the actual line is recorded as the
//! suggested correction.
//!
//! Three tiers, never conflated (AGENTS.md rule 3):
//! - **verified** — the named symbol was found within the cited range;
//! - **location-only** — the file exists and the cited line/range lies inside
//!   it, but nothing next to the citation names content to check, so the
//!   content was NOT checked (a plain `(src/lib.rs:715)` next to prose);
//! - **wrong** — missing file, range outside the file, or the named content
//!   is elsewhere / nowhere in the file.
//!
//! Citations that cannot even be located (ambiguous bare name, unreadable
//! file, outside the workspace/policy) are **not checkable**.
//!
//! A citation followed by an inline code quote ("src/lib.rs:795
//! `self.line_buf[0]`"), or by a fenced code block on the next lines
//! ("**`p:21`**" then a ```python block — `fenced_quote_after` has the
//! association rule), names content too: the quote (whitespace ignored,
//! `..` / `...` / `…` as wildcards between fragments) must occur, fragments
//! in order, at the cited range (± `LINE_TOLERANCE`) to verify. A
//! code-shaped quote found only ELSEWHERE in the file makes the citation
//! wrong ("quotes code that is at N", fed to the correction round); one
//! that is confidently absent from the whole file (none of its identifiers
//! occur) is wrong too; otherwise — a paraphrase or a near miss — the
//! citation stays location-only (see `QuotePattern`).
//!
//! A citation naming no content of its own is credited as verified only by
//! evidence: a finding the review shard reader verified by its quote at that
//! exact line, in a file whose content is unchanged since that read (see
//! `ShardEvidence`); the credit is counted separately (`shard_verified`).
//!
//! The completion gate (`Agent::citation_gate`) feeds wrong citations back to
//! the model for at most `CITATION_GATE_REJECTION_BOUND` correction rounds
//! (the audit ledger's bounded step-aside pattern), then lets the run complete
//! with an explicit "citations: N of M could not be verified (W wrong, ...)" in the run
//! summary, the banner, stream-json and the JSON result.

use regex::Regex;
use serde::Serialize;
use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use crate::safety::path_validator::{lexical_normalize_path, PathValidator};

/// A named symbol counts as "in the cited range" within this many lines of it.
pub(crate) const LINE_TOLERANCE: usize = 3;

/// Correction rounds fed back to the model before the gate steps aside and
/// the run completes with an explicit unverified-citations warning.
pub(crate) const CITATION_GATE_REJECTION_BOUND: usize = 2;

/// Cap on distinct citations checked per source (answer or written file).
const MAX_CITATIONS_PER_SOURCE: usize = 400;
/// Files larger than this are not read (reported as unverifiable).
const MAX_FILE_BYTES: u64 = 8 * 1024 * 1024;
/// Bound on the workspace walk used to resolve bare file names.
const MAX_INDEX_ENTRIES: usize = 50_000;
/// Problem lines listed in a correction directive / structured result.
const MAX_LISTED_PROBLEMS: usize = 12;

/// Extensions a citation path may carry. A closed list keeps host:port
/// (`example.com:8080`) and prose (`e.g.:`) from parsing as citations.
const CITABLE_EXTENSIONS: &str = "rs|py|pyi|js|mjs|cjs|ts|tsx|jsx|go|java|kt|kts|c|h|cc|cpp|cxx|hpp|hh|cs|rb|php|swift|scala|sh|bash|zsh|sql|html|css|scss|vue|svelte|md|markdown|rst|txt|toml|yaml|yml|json|lua|ex|exs|erl|zig|dart|proto|gradle|cmake|mk|adoc";

/// Doc-like deliverables whose citations are verified when the agent wrote
/// them this task (REVIEW.md, report.txt, ...).
const DELIVERABLE_EXTENSIONS: &[&str] = &["md", "markdown", "txt", "rst", "adoc"];

/// One citation parsed from text.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Citation {
    /// The path exactly as written.
    pub path: String,
    /// First cited line (1-based).
    pub start: usize,
    /// Last cited line (== `start` for a single line).
    pub end: usize,
    /// Identifier named right before the citation, if any.
    pub symbol: Option<String>,
    /// Inline code quoted right after the citation ("p:1 `code`"), if any.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub quote: Option<String>,
}

impl Citation {
    fn display(&self) -> String {
        if self.start == self.end {
            format!("{}:{}", self.path, self.start)
        } else {
            format!("{}:{}-{}", self.path, self.start, self.end)
        }
    }
}

/// Outcome of checking one citation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "verdict", rename_all = "snake_case")]
pub enum CitationVerdict {
    /// The named symbol, or the quoted code, appears within the cited range
    /// (± tolerance).
    Verified { file: String },
    /// Nothing next to the citation names content, but the review shard
    /// reader verified a finding's evidence quote at exactly this line, and
    /// the file is unchanged since that read (same content fingerprint) and
    /// still carries the quote there (see `ShardEvidence`). Counted as
    /// verified; reported separately so the credit is never anonymous.
    ShardVerified { file: String, line: usize },
    /// The symbol (or the quoted code) is elsewhere in the file;
    /// `actual_line` is where.
    WrongLine { file: String, actual_line: usize },
    /// The symbol does not occur anywhere in the resolved file.
    SymbolNotFound { file: String },
    /// The file exists and the cited range lies inside it, but nothing next
    /// to the citation names content to check: the LOCATION was checked,
    /// the content was not. Never counted as verified.
    LocationVerified { file: String },
    /// No file matches the cited path in the workspace.
    MissingFile,
    /// The cited range lies outside the file (or is malformed).
    OutOfRange { file: String, line_count: usize },
    /// The citation could not be located at all: the path is ambiguous,
    /// unreadable or outside the workspace/policy. Neither confirmed nor
    /// refuted.
    Unverifiable { reason: String },
}

impl CitationVerdict {
    /// Named content confirmed at the cited line (by the answer's own
    /// symbol/quote, or by a shard-verified finding's quote).
    pub fn is_verified(&self) -> bool {
        matches!(
            self,
            CitationVerdict::Verified { .. } | CitationVerdict::ShardVerified { .. }
        )
    }

    /// Whether the citation was shown to be wrong.
    pub fn is_problem(&self) -> bool {
        matches!(
            self,
            CitationVerdict::WrongLine { .. }
                | CitationVerdict::SymbolNotFound { .. }
                | CitationVerdict::MissingFile
                | CitationVerdict::OutOfRange { .. }
        )
    }
}

/// A citation and its verdict.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CheckedCitation {
    pub citation: Citation,
    pub verdict: CitationVerdict,
    /// Where the citation was found: `final answer` or a written file path.
    pub source: String,
}

impl CheckedCitation {
    /// One-line human description of a problem (for directives/summary).
    pub fn describe(&self) -> String {
        let c = &self.citation;
        let has_quote_pattern = c.quote.as_deref().and_then(QuotePattern::new).is_some();
        let what = match (&c.symbol, &c.quote) {
            (Some(sym), Some(quote)) if has_quote_pattern => {
                format!(
                    "`{sym}` cited at {} quoting `{}`",
                    c.display(),
                    quote_display(quote)
                )
            }
            (Some(sym), _) => format!("`{sym}` cited at {}", c.display()),
            (None, Some(quote)) => format!("`{}` quoting `{}`", c.display(), quote_display(quote)),
            (None, None) => format!("`{}`", c.display()),
        };
        let body = match &self.verdict {
            CitationVerdict::WrongLine { file, actual_line } if has_quote_pattern => {
                format!("{what} but quotes code that is at {file}:{actual_line}")
            }
            CitationVerdict::WrongLine { file, actual_line } => {
                format!("{what} but found at {file}:{actual_line}")
            }
            CitationVerdict::SymbolNotFound { file } if has_quote_pattern => {
                format!("{what} but none of the quoted code's names occur anywhere in {file}")
            }
            CitationVerdict::SymbolNotFound { file } => {
                format!("{what} but the name does not occur anywhere in {file}")
            }
            CitationVerdict::MissingFile => format!("{what} — no such file in the workspace"),
            CitationVerdict::OutOfRange { file, line_count } => {
                format!("{what} — outside {file}, which has {line_count} lines")
            }
            CitationVerdict::Verified { file } => format!("{what} — verified in {file}"),
            CitationVerdict::ShardVerified { file, line } => format!(
                "{what} — verified in {file}: the review shard's evidence quote is at line {line}"
            ),
            CitationVerdict::LocationVerified { file } => {
                format!("{what} — line exists in {file}, content not checked")
            }
            CitationVerdict::Unverifiable { reason } => {
                format!("{what} — not checkable ({reason})")
            }
        };
        if self.source == ANSWER_SOURCE {
            body
        } else {
            format!("{body} [in {}]", self.source)
        }
    }
}

/// Wording of the "no checkable citation" warning (banner, summary, JSON).
pub(crate) const CITATIONS_NONE_CHECKABLE: &str = "citations: none checkable";

/// Marker of the informational (ℹ️) note on an uncited, unrequested answer
/// (see `GroundingStatus::info_note`).
pub(crate) const CITATIONS_NOT_CHECKED_INFO: &str = "answer not checked against the files";

/// Source label for citations taken from the final answer text.
pub(crate) const ANSWER_SOURCE: &str = "final answer";

fn is_zero_usize(n: &usize) -> bool {
    *n == 0
}

/// Aggregate of every checked citation.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct CitationReport {
    pub total: usize,
    /// Named content confirmed inside the cited range (includes
    /// `shard_verified`).
    pub verified: usize,
    /// Of `verified`: credited by a shard-verified finding's quote
    /// ([`CitationVerdict::ShardVerified`]).
    pub shard_verified: usize,
    /// File and range exist; content not checked (nothing named).
    pub location_verified: usize,
    pub wrong_line: Vec<CheckedCitation>,
    pub symbol_not_found: Vec<CheckedCitation>,
    pub missing_file: Vec<CheckedCitation>,
    pub out_of_range: Vec<CheckedCitation>,
    /// Could not be located: ambiguous, unreadable or outside-policy path.
    pub unverifiable: usize,
    /// Distinct citations past `MAX_CITATIONS_PER_SOURCE` that were omitted
    /// and never checked (`AGENTS.md` Rule 3).
    #[serde(default, skip_serializing_if = "is_zero_usize")]
    pub truncated_citations: usize,
    /// Written deliverables whose citations could not be checked (`> 8 MiB`,
    /// I/O error, or confinement refusal).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unreadable_deliverables: Vec<String>,
}

/// Alias used by grounding consumers/tests.
pub type GroundingReport = CitationReport;

impl CitationReport {
    fn push(&mut self, checked: CheckedCitation) {
        self.total += 1;
        match &checked.verdict {
            CitationVerdict::Verified { .. } => self.verified += 1,
            CitationVerdict::ShardVerified { .. } => {
                self.verified += 1;
                self.shard_verified += 1;
            }
            CitationVerdict::LocationVerified { .. } => self.location_verified += 1,
            CitationVerdict::Unverifiable { .. } => self.unverifiable += 1,
            CitationVerdict::WrongLine { .. } => self.wrong_line.push(checked),
            CitationVerdict::SymbolNotFound { .. } => self.symbol_not_found.push(checked),
            CitationVerdict::MissingFile => self.missing_file.push(checked),
            CitationVerdict::OutOfRange { .. } => self.out_of_range.push(checked),
        }
    }

    /// Fold another report (e.g. a written deliverable's) into this one.
    pub fn merge(&mut self, other: CitationReport) {
        self.total += other.total;
        self.verified += other.verified;
        self.shard_verified += other.shard_verified;
        self.location_verified += other.location_verified;
        self.unverifiable += other.unverifiable;
        self.truncated_citations += other.truncated_citations;
        for path in other.unreadable_deliverables {
            if !self.unreadable_deliverables.contains(&path) {
                self.unreadable_deliverables.push(path);
            }
        }
        self.wrong_line.extend(other.wrong_line);
        self.symbol_not_found.extend(other.symbol_not_found);
        self.missing_file.extend(other.missing_file);
        self.out_of_range.extend(other.out_of_range);
    }

    /// Citations shown to be wrong (wrong line, missing name/file, bad range).
    pub fn problem_count(&self) -> usize {
        self.wrong_line.len()
            + self.symbol_not_found.len()
            + self.missing_file.len()
            + self.out_of_range.len()
    }

    /// Every problem, in a stable order.
    pub fn problems(&self) -> impl Iterator<Item = &CheckedCitation> {
        self.wrong_line
            .iter()
            .chain(self.symbol_not_found.iter())
            .chain(self.missing_file.iter())
            .chain(self.out_of_range.iter())
    }
}

/// Run-level grounding outcome for the summary, banner and JSON result.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct GroundingStatus {
    /// Distinct citations checked (final answer + written deliverables).
    pub total: usize,
    /// Named content (symbol or quoted code) confirmed inside the cited
    /// range (includes `shard_verified`).
    pub verified: usize,
    /// Of `verified`: citations naming no content themselves, credited by a
    /// finding the review shard reader verified by its evidence quote at
    /// that line of the unchanged file.
    pub shard_verified: usize,
    /// File exists and the cited range lies inside it, but nothing named
    /// content to check: location checked, content NOT checked.
    pub location_verified: usize,
    /// Could not be located at all (ambiguous, unreadable or outside-policy
    /// path): neither location nor content checked.
    pub unverifiable: usize,
    pub wrong_line: usize,
    pub symbol_not_found: usize,
    pub missing_file: usize,
    pub out_of_range: usize,
    /// Correction rounds the gate fed back to the model.
    pub correction_rounds: usize,
    /// Written deliverables whose citations were checked too.
    pub checked_files: Vec<String>,
    /// Up to a dozen problem descriptions (wrong-line entries name the
    /// actual location).
    pub problems: Vec<String>,
    /// The answer is a report about THIS workspace's code: a read-only task
    /// that either cites workspace paths or asks about the workspace's code
    /// (`task_policy::task_references_project_code`, the same predicate the
    /// planning-path grounding gate uses). Only such answers are held to
    /// `none_checkable` / `mostly_uncheckable`: an exact-response task
    /// ("Reply with exactly ...") or general Q&A has nothing to cite, and a
    /// missing citation there is not an ungrounded report (0.9.1 live: that
    /// rendered "⚠️ … citations: none checkable"). Not serialized.
    #[serde(skip)]
    pub code_report: bool,
    /// The task asked for citations or a review/audit ("cite file:line",
    /// "review …"): an uncited answer then fails that request (⚠️). When
    /// nobody asked, an uncited answer about the workspace is only an
    /// informational note (ℹ️, `info_note`) — maintainer decision, 0.9.2.
    /// Not serialized.
    #[serde(skip)]
    pub citations_requested: bool,
    /// The gate stepped aside for a limit (`"deadline"` or `"budget"`): the
    /// wrong citations above were accepted WITHOUT a correction round (see
    /// [`super::deadline`]). Serialized only when set.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub not_corrected: Option<String>,
    /// Distinct citations past `MAX_CITATIONS_PER_SOURCE` that were omitted
    /// and never checked (`AGENTS.md` Rule 3).
    #[serde(default, skip_serializing_if = "is_zero_usize")]
    pub truncated_citations: usize,
    /// Written deliverables whose citations could not be checked (`> 8 MiB`,
    /// I/O error, or confinement refusal).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unreadable_deliverables: Vec<String>,
}

impl GroundingStatus {
    pub fn from_report(
        report: &CitationReport,
        correction_rounds: usize,
        checked_files: Vec<String>,
    ) -> Self {
        GroundingStatus {
            total: report.total,
            verified: report.verified,
            shard_verified: report.shard_verified,
            location_verified: report.location_verified,
            unverifiable: report.unverifiable,
            wrong_line: report.wrong_line.len(),
            symbol_not_found: report.symbol_not_found.len(),
            missing_file: report.missing_file.len(),
            out_of_range: report.out_of_range.len(),
            correction_rounds,
            checked_files,
            problems: report
                .problems()
                .take(MAX_LISTED_PROBLEMS)
                .map(CheckedCitation::describe)
                .collect(),
            code_report: false,
            citations_requested: false,
            not_corrected: None,
            truncated_citations: report.truncated_citations,
            unreadable_deliverables: report.unreadable_deliverables.clone(),
        }
    }

    /// Citations shown to be wrong.
    pub fn problem_count(&self) -> usize {
        self.wrong_line + self.symbol_not_found + self.missing_file + self.out_of_range
    }

    /// Citations that failed even the location check or were shown wrong
    /// (wrong + not checkable). Location-only citations are NOT counted:
    /// their line exists, they are reported separately as location-only.
    pub fn unverified_count(&self) -> usize {
        self.total
            .saturating_sub(self.verified)
            .saturating_sub(self.location_verified)
    }

    /// `citations: N of M could not be verified (W wrong, K not checkable)`
    /// plus `; L location-only (line exists, content not checked)` when any
    /// — the note the banner, run summary, JSON result and failure-mode
    /// evidence carry when a warning applies. N is
    /// [`Self::unverified_count`], so the count and the words agree, and the
    /// breakdown matches [`Self::grounding_line`].
    pub fn unverified_note(&self) -> String {
        let mut note = format!(
            "citations: {} of {} could not be verified{}",
            self.unverified_count(),
            self.total,
            self.unverified_breakdown()
        );
        if self.location_verified > 0 {
            note.push_str(&format!(
                "; {} location-only (line exists, content not checked)",
                self.location_verified
            ));
        }
        note
    }

    /// ` (W wrong, K not checkable)`, parts omitted when zero; empty when
    /// nothing failed.
    fn unverified_breakdown(&self) -> String {
        let mut parts = Vec::new();
        if self.problem_count() > 0 {
            parts.push(format!("{} wrong", self.problem_count()));
        }
        if self.unverifiable > 0 {
            parts.push(format!("{} not checkable", self.unverifiable));
        }
        if parts.is_empty() {
            String::new()
        } else {
            format!(" ({})", parts.join(", "))
        }
    }

    /// Citations that passed at least the location check or were shown
    /// wrong: verified + location-only + wrong. Only not-checkable
    /// citations (ambiguous / unreadable / outside policy) are excluded.
    pub fn checkable_count(&self) -> usize {
        self.verified + self.location_verified + self.problem_count()
    }

    /// A code report (see `code_report`) with no checkable citation at all:
    /// no citations, or none that could even be located. Nothing in
    /// it was checked against the files — not even that a cited line
    /// exists — so it must not read as grounded (0.8.2 live validation D4).
    /// Whether the mid-run `[citations] …` marker line says anything: not
    /// for an answer with no citations that is not a report about this
    /// workspace's code ("hi" printed "0 checked: 0 verified, …"). The
    /// status itself is still recorded and the progress event still sent.
    pub fn marker_is_informative(&self) -> bool {
        self.total > 0
            || self.code_report
            || self.truncated_citations > 0
            || !self.unreadable_deliverables.is_empty()
    }

    pub fn none_checkable(&self) -> bool {
        self.code_report
            && self.checkable_count() == 0
            && (self.citations_requested || self.total > 0)
    }

    /// A code-report answer with no path:line citations when the task did
    /// not ask for any: nothing was checked against the files, which is
    /// stated (ℹ️) but is not a warning (see `citations_requested`).
    pub fn uncited_unrequested(&self) -> bool {
        self.code_report && self.total == 0 && !self.citations_requested
    }

    /// The informational note for `uncited_unrequested`, or `None`.
    pub fn info_note(&self) -> Option<String> {
        self.uncited_unrequested().then(|| {
            format!(
                "{CITATIONS_NOT_CHECKED_INFO}: no path:line citations in the answer (none were requested)"
            )
        })
    }

    /// `citations: none checkable: ...` — see [`Self::none_checkable`].
    pub fn none_checkable_note(&self) -> String {
        let why = if self.total == 0 {
            "no path:line citations in the answer".to_string()
        } else {
            format!(
                "{} of {} not checkable (ambiguous, unreadable or outside-policy path)",
                self.unverifiable, self.total
            )
        };
        format!("{CITATIONS_NONE_CHECKABLE}: {why}")
    }

    fn incomplete_grounding_clause(&self) -> Option<String> {
        let mut parts = Vec::new();
        if self.truncated_citations > 0 {
            parts.push(format!(
                "{} citation(s) over the {MAX_CITATIONS_PER_SOURCE}-per-source cap omitted",
                self.truncated_citations
            ));
        }
        if !self.unreadable_deliverables.is_empty() {
            parts.push(format!(
                "{} written deliverable(s) unreadable ({})",
                self.unreadable_deliverables.len(),
                self.unreadable_deliverables.join(", ")
            ));
        }
        (!parts.is_empty()).then(|| parts.join("; "))
    }

    /// The warning note the banner, run summary, JSON `grounding.note` and
    /// failure-mode evidence carry, or `None` for a grounded answer: wrong
    /// citations first ([`Self::unverified_note`]), else "none checkable"
    /// for a review/report answer ([`Self::none_checkable_note`]), else the
    /// unverified note when most citations could not even be located
    /// ([`Self::mostly_uncheckable`]), plus any omitted citations or
    /// unreadable deliverables so partial grounding never earns a clean ✅.
    pub fn warning_note(&self) -> Option<String> {
        let incomplete = self.incomplete_grounding_clause();
        let base = if self.problem_count() > 0 {
            let mut note = self.unverified_note();
            if let Some(word) = &self.not_corrected {
                note.push_str("; citations not corrected: ");
                note.push_str(word);
            }
            Some(note)
        } else if self.none_checkable() {
            Some(self.none_checkable_note())
        } else if self.mostly_uncheckable() {
            Some(self.unverified_note())
        } else {
            None
        };
        match (base, incomplete) {
            (Some(mut note), Some(extra)) => {
                note.push_str("; ");
                note.push_str(&extra);
                Some(note)
            }
            (Some(note), None) => Some(note),
            (None, Some(extra)) => Some(format!(
                "citations: {extra} — some citations could not be verified"
            )),
            (None, None) => None,
        }
    }

    /// A review/report answer where MORE citations failed even the location
    /// check (not checkable: ambiguous / unreadable / outside-policy path)
    /// than passed it (verified + location-only). One located citation next
    /// to nineteen that could not be found is not a grounded answer (review,
    /// 0.9.1).
    ///
    /// Location-only citations count on the passing side: their file exists
    /// and the cited line is inside it. The 0.9.1 rule counted them against
    /// the answer and put ⚠️ on an accurate 73-citation architecture
    /// explanation (24 symbol-verified, 49 plain `file:line` next to prose,
    /// 0 wrong). The Grounding line still names them location-only, never
    /// verified. Only code reports (see `code_report`) are held to this
    /// rule, as with [`Self::none_checkable`].
    pub fn mostly_uncheckable(&self) -> bool {
        self.code_report && self.unverifiable > self.verified + self.location_verified
    }

    /// `N checked: V verified, L location-only (line exists, content not
    /// checked), W wrong[, K not checkable]` — the counts the gate marker and
    /// the Grounding line share.
    pub fn counts_line(&self) -> String {
        let shard = if self.shard_verified > 0 {
            format!(
                " ({} by the review shard's evidence quote)",
                self.shard_verified
            )
        } else {
            String::new()
        };
        let mut line = format!(
            "{} checked: {} verified{shard}, {} location-only (line exists, content not checked), {} wrong",
            self.total,
            self.verified,
            self.location_verified,
            self.problem_count()
        );
        if self.unverifiable > 0 {
            line.push_str(&format!(", {} not checkable", self.unverifiable));
        }
        if self.truncated_citations > 0 {
            line.push_str(&format!(", {} omitted over cap", self.truncated_citations));
        }
        if !self.unreadable_deliverables.is_empty() {
            line.push_str(&format!(
                ", {} deliverable(s) unreadable",
                self.unreadable_deliverables.len()
            ));
        }
        line
    }

    /// The summary's "Grounding:" line. Names what was actually checked:
    /// `verified` means the named content was found inside the cited range,
    /// `location-only` means only that the cited line exists, never more
    /// (AGENTS.md rule 3).
    pub fn grounding_line(&self) -> String {
        if self.total == 0 {
            let lead = if self.none_checkable() {
                format!("Grounding: {CITATIONS_NONE_CHECKABLE} — ")
            } else {
                "Grounding: ".to_string()
            };
            return format!(
                "{lead}no path:line citations in the answer (nothing checked against files)"
            );
        }
        format!("Grounding: {}", self.counts_line())
    }
}

fn citation_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        let pattern = format!(
            r"(?P<path>[A-Za-z0-9_./\-]*[A-Za-z0-9_\-]\.(?:{CITABLE_EXTENSIONS}))(?:#L(?P<hs>\d{{1,7}})(?:-L?(?P<he>\d{{1,7}}))?|:(?P<s>\d{{1,7}})(?:\s?[-–—]\s?L?(?P<e>\d{{1,7}}))?)"
        );
        Regex::new(&pattern).expect("citation regex compiles")
    })
}

fn is_path_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '/' | '-')
}

fn is_ident_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

/// Parse every citation in `text`, in order, de-duplicated (up to
/// `MAX_CITATIONS_PER_SOURCE`).
pub fn parse_citations(text: &str) -> Vec<Citation> {
    parse_citations_with_overflow(text).0
}

/// Parse citations in `text` up to `MAX_CITATIONS_PER_SOURCE` and return
/// `(kept, truncated_count)` where `truncated_count` is the number of distinct
/// citations omitted past the per-source cap.
pub fn parse_citations_with_overflow(text: &str) -> (Vec<Citation>, usize) {
    let mut out: Vec<Citation> = Vec::new();
    let mut overflow = 0usize;
    let mut seen = BTreeSet::new();
    for caps in citation_regex().captures_iter(text) {
        let m = caps.name("path").expect("path group");
        let whole = caps.get(0).expect("whole match");
        // Not a citation when glued to a longer token (`x.com/a.rs` inside a
        // URL, `v1.2.rs` noise) or followed by more digits/identifier.
        let before = &text[..m.start()];
        if before.ends_with("//") || before.ends_with(':') {
            continue;
        }
        if before.chars().next_back().is_some_and(is_path_char) {
            continue;
        }
        if text[whole.end()..]
            .chars()
            .next()
            .is_some_and(|c| is_ident_char(c) && !c.is_ascii_digit())
        {
            continue;
        }
        let num = |name: &str| {
            caps.name(name)
                .and_then(|g| g.as_str().parse::<usize>().ok())
        };
        let Some(start) = num("s").or_else(|| num("hs")) else {
            continue;
        };
        let end = num("e").or_else(|| num("he")).unwrap_or(start);
        let path = m.as_str().trim_start_matches("./").to_string();
        let symbol = symbol_before(before);
        let in_span = before.ends_with('`');
        let in_parens = before
            .strip_suffix('`')
            .unwrap_or(before)
            .trim_end_matches('*')
            .ends_with('(');
        let (same_line_quote, same_line_has_trailing_prose) =
            if is_conjoined_citation_on_line(text, m.start()) {
                (None, false)
            } else {
                match quote_after_with_prose(&text[whole.end()..], in_span, in_parens) {
                    Some((q, trailing)) => (Some(q), trailing),
                    None => (None, false),
                }
            };
        let same_line_is_bare = same_line_quote
            .as_deref()
            .and_then(QuotePattern::new)
            .is_some_and(|q| q.bare_name);
        let quote = match &same_line_quote {
            Some(_) if !same_line_is_bare && !same_line_has_trailing_prose => same_line_quote,
            Some(_) if !same_line_is_bare => {
                bold_header_quote_after(text, whole.start(), whole.end())
                    .or_else(|| fenced_quote_after(text, whole.start(), whole.end(), start, end))
                    .or(same_line_quote)
            }
            Some(_) => bold_header_quote_after(text, whole.start(), whole.end())
                .or_else(|| fenced_quote_after(text, whole.start(), whole.end(), start, end))
                .or_else(|| next_line_inline_quote_after(text, whole.start(), whole.end()))
                .or(same_line_quote),
            None => bold_header_quote_after(text, whole.start(), whole.end())
                .or_else(|| fenced_quote_after(text, whole.start(), whole.end(), start, end))
                .or_else(|| next_line_inline_quote_after(text, whole.start(), whole.end())),
        };
        let key = (path.clone(), start, end, symbol.clone(), quote.clone());
        if !seen.insert(key) {
            continue;
        }
        if out.len() < MAX_CITATIONS_PER_SOURCE {
            out.push(Citation {
                path,
                start,
                end,
                symbol,
                quote,
            });
        } else {
            overflow += 1;
        }
    }
    for c in prose_citations(text) {
        let key = (
            c.path.clone(),
            c.start,
            c.end,
            c.symbol.clone(),
            c.quote.clone(),
        );
        if seen.insert(key) {
            if out.len() < MAX_CITATIONS_PER_SOURCE {
                out.push(c);
            } else {
                overflow += 1;
            }
        }
    }
    (out, overflow)
}

/// Byte ranges of the `path:line` / `path:a-b` / `path#Lnn` citations in
/// `text` (the whole token, path through line numbers) with the cited path,
/// in order. Same token rules as [`parse_citations`] (a path glued to a URL
/// or a longer identifier is not a citation); used by the terminal renderer
/// to turn citations into clickable links.
pub(crate) fn citation_spans(text: &str) -> Vec<(std::ops::Range<usize>, String)> {
    let mut out = Vec::new();
    for caps in citation_regex().captures_iter(text) {
        let (Some(m), Some(whole)) = (caps.name("path"), caps.get(0)) else {
            continue;
        };
        let before = &text[..m.start()];
        if before.ends_with("//")
            || before.ends_with(':')
            || before.chars().next_back().is_some_and(is_path_char)
        {
            continue;
        }
        if text[whole.end()..]
            .chars()
            .next()
            .is_some_and(|c| is_ident_char(c) && !c.is_ascii_digit())
        {
            continue;
        }
        out.push((
            m.start()..whole.end(),
            m.as_str().trim_start_matches("./").to_string(),
        ));
    }
    out
}

/// A path mention without a `:line` suffix (prose citations tie to these).
fn bare_path_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(&format!(
            r"(?P<path>[A-Za-z0-9_./\-]*[A-Za-z0-9_\-]\.(?:{CITABLE_EXTENSIONS}))\b"
        ))
        .expect("bare path regex compiles")
    })
}

/// A prose line reference: `line N`, `lines N-M`, `(line N)`,
/// `(test file line N)`.
fn prose_line_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(
            r"(?i)(?P<open>\(\s*)?(?P<tf>test\s+file\s+)?\blines?\s+(?P<s>\d{1,7})(?:\s*(?:-|–|—|to)\s*(?P<e>\d{1,7}))?\b",
        )
        .expect("prose line regex compiles")
    })
}

/// Bare path mentions in `text`: (start, end, path), glued tokens (URLs,
/// longer identifiers) excluded.
fn path_mentions(text: &str) -> Vec<(usize, usize, String)> {
    bare_path_regex()
        .captures_iter(text)
        .filter_map(|c| {
            let m = c.name("path")?;
            let before = &text[..m.start()];
            if before.ends_with("//") || before.chars().next_back().is_some_and(is_path_char) {
                return None;
            }
            Some((
                m.start(),
                m.end(),
                m.as_str().trim_start_matches("./").to_string(),
            ))
        })
        .collect()
}

fn is_test_path(path: &str) -> bool {
    path.to_ascii_lowercase().contains("test")
}

fn unique_paths<'a>(it: impl Iterator<Item = &'a String>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for p in it {
        if !out.contains(p) {
            out.push(p.clone());
        }
    }
    out
}

/// Prose citations (0.8.2 live validation D4: a review cited everything as
/// "`sym` (line 22)" under a heading naming the file, so the gate saw 0
/// citations while 17 of 20 hand-checked were wrong). A `line N` /
/// `lines N-M` / `(line N)` reference is tied to a path, in this order:
/// 1. the path right after it (`line N of p`, `lines N-M in p`);
/// 2. the path right before it (`p, line N`, `p (line N)`, `p at line N`);
/// 3. the only path named in the same clause (bounded by `.`/`;`/newline);
/// 4. the nearest preceding markdown heading, when it names one path — or,
///    naming several, exactly one test path for `test file line N` and
///    exactly one non-test path otherwise.
///
/// A reference with no unambiguous path is not a citation (never guessed).
fn prose_citations(text: &str) -> Vec<Citation> {
    let mentions = path_mentions(text);
    let mut out = Vec::new();
    for caps in prose_line_regex().captures_iter(text) {
        let whole = caps.get(0).expect("whole match");
        let num = |name: &str| {
            caps.name(name)
                .and_then(|g| g.as_str().parse::<usize>().ok())
        };
        let Some(start) = num("s") else { continue };
        let end = num("e").unwrap_or(start);
        let ref_start = whole.start();
        let test_file = caps.name("tf").is_some();

        // 1. `line N of p` / `line N in p`.
        let after = &text[whole.end()..];
        let after_trim = after.trim_start();
        let lead = after.len() - after_trim.len();
        let path_after = ["of ", "in "].iter().find_map(|w| {
            let rest = after_trim.strip_prefix(w)?;
            let skip = rest.len() - rest.trim_start_matches(['`', '*', ' ']).len();
            let at = whole.end() + lead + w.len() + skip;
            mentions.iter().find(|(s, _, _)| *s == at)
        });
        // 2. `p, line N` / `p (line N)` / `p at line N`.
        let path_before = || {
            let mut b = text[..ref_start].trim_end();
            for word in ["at", "on"] {
                if let Some(stripped) = b.strip_suffix(word) {
                    if stripped.ends_with(char::is_whitespace) {
                        b = stripped.trim_end();
                    }
                }
            }
            let b = b.trim_end_matches(['`', '*', ',', ':', '—', '(', ' ']);
            mentions.iter().find(|(_, e, _)| *e == b.len())
        };
        let (path, via_before) = if let Some((_, _, p)) = path_after {
            (Some(p.clone()), None)
        } else if let Some((s, _, p)) = path_before() {
            (Some(p.clone()), Some(*s))
        } else {
            // 3. The only path in the same clause.
            let clause_start = text[..ref_start]
                .rfind(['\n', ';'])
                .into_iter()
                .chain(text[..ref_start].rfind(". ").map(|i| i + 1))
                .max()
                .map(|i| i + 1)
                .unwrap_or(0);
            let clause_end = text[whole.end()..]
                .find(['\n', ';'])
                .into_iter()
                .chain(text[whole.end()..].find(". "))
                .min()
                .map(|i| whole.end() + i)
                .unwrap_or(text.len());
            let in_clause = unique_paths(
                mentions
                    .iter()
                    .filter(|(s, e, _)| *s >= clause_start && *e <= clause_end)
                    .map(|(_, _, p)| p),
            );
            if in_clause.len() == 1 {
                (in_clause.into_iter().next(), None)
            } else if in_clause.is_empty() {
                // 4. The nearest preceding heading.
                let heading = text[..ref_start]
                    .rsplit('\n')
                    .find(|l| l.trim_start().starts_with('#'))
                    .map(|l| {
                        let off = l.as_ptr() as usize - text.as_ptr() as usize;
                        (off, off + l.len())
                    });
                let named = heading
                    .map(|(hs, he)| {
                        unique_paths(
                            mentions
                                .iter()
                                .filter(|(s, e, _)| *s >= hs && *e <= he)
                                .map(|(_, _, p)| p),
                        )
                    })
                    .unwrap_or_default();
                let pick = if named.len() == 1 {
                    named.into_iter().next()
                } else {
                    let (tests, others): (Vec<String>, Vec<String>) =
                        named.into_iter().partition(|p| is_test_path(p));
                    let pool = if test_file { tests } else { others };
                    (pool.len() == 1).then(|| pool.into_iter().next().expect("one"))
                };
                (pick, None)
            } else {
                (None, None)
            }
        };
        let Some(path) = path else { continue };
        // `symbol_before` expects the text right before a citation, whose
        // trailing backtick opens the citation's own code span; a prose
        // reference is not in one, so end the prefix with a neutral "(".
        let prefix_symbol = |end: usize| symbol_before(&format!("{} (", text[..end].trim_end()));
        let symbol = prefix_symbol(ref_start).or_else(|| via_before.and_then(prefix_symbol));
        out.push(Citation {
            path,
            start,
            end,
            symbol,
            quote: None,
        });
    }
    out
}

/// Whether the citation at `cite_start` is conjoined with an earlier citation
/// on the same line (e.g. `` `slugify.py:55` + `slugify.py:65` — `backend='auto'` ``),
/// so a trailing post-separator code span belongs to the compound heading
/// rather than exclusively to the second citation.
fn is_conjoined_citation_on_line(text: &str, cite_start: usize) -> bool {
    let line_start = text[..cite_start].rfind('\n').map_or(0, |i| i + 1);
    let Some(prev) = citation_regex()
        .find_iter(&text[line_start..cite_start])
        .last()
    else {
        return false;
    };
    let between = &text[line_start + prev.end()..cite_start];
    let conn = between
        .trim_matches(['`', '*', '(', ')', ' ', '\t'])
        .to_ascii_lowercase();
    matches!(
        conn.as_str(),
        "+" | "," | "/" | "&" | "and" | "or" | "with" | "vs" | "vs."
    )
}

/// The inline code span quoted right after a citation, on the same line:
/// "p:12 `code`", "p:12: `code`", "p:12 — `code`", "**p:12** `code`",
/// "`p:12` `code`". `in_span` says the citation itself sits in a code span,
/// whose closing backtick comes first. A span that is itself a citation, or
/// anything else between the citation and the span (";", ")", a word), is
/// not a quote of the cited line. Also returns whether prose follows the
/// closing backtick on the same line (so a fenced block immediately below
/// a heading takes priority over an inline code token inside the heading's
/// prose title).
fn quote_after_with_prose(after: &str, in_span: bool, in_parens: bool) -> Option<(String, bool)> {
    let line = &after[..after.find('\n').unwrap_or(after.len())];
    let mut rest = line;
    if in_span {
        rest = rest.strip_prefix('`')?;
    }
    rest = rest.trim_start_matches('*');
    if in_parens {
        rest = rest.strip_prefix(')').unwrap_or(rest);
    }
    rest = rest.trim_start_matches('*').trim_start();
    for sep in [":", "—", "–", "-", "→", "=>"] {
        if let Some(r) = rest.strip_prefix(sep) {
            rest = r.trim_start();
            break;
        }
    }
    let inner = rest.strip_prefix('`')?;
    if inner.starts_with('`') {
        return None;
    }
    let close = inner.find('`')?;
    let quote = inner[..close].trim();
    if quote.is_empty() || citation_regex().is_match(quote) {
        return None;
    }
    if QuotePattern::new(quote).is_some_and(|q| q.bare_name)
        && citation_regex().is_match(&inner[close + 1..])
    {
        return None;
    }
    let trailing = inner[close + 1..].trim_matches(['*', ' ', '\t', ':', '.', ',', ';', ')']);
    Some((quote.to_string(), !trailing.is_empty()))
}

/// Most lines of a fenced code block taken as a citation's quote; a longer
/// block is a listing, not a quote of the cited line.
const MAX_FENCED_QUOTE_LINES: usize = 40;

/// Blank lines allowed between a citation's line and the fenced block that
/// quotes it.
const MAX_BLANK_BEFORE_FENCE: usize = 2;

/// The fenced code block quoted right below a citation (0.9.6 live review,
/// review-slugify: every finding was written as
/// "**`slugify/_legacy.py:21`**" followed by a ```python block holding the
/// cited line; `quote_after` looks at the citation's own line only, so all
/// of them were counted location-only — "content not checked").
///
/// Association rule: the citation is the only `path:line` on its line (or
/// when multiple citations share the heading line, the fenced block is
/// line-numbered with `N:` / `N<TAB>` / `N|` prefixes that map specific lines
/// to `start..=end`), and the next non-blank line (at most
/// [`MAX_BLANK_BEFORE_FENCE`] blank lines between) opens a ```` ``` ```` /
/// `~~~` fence that is closed within [`MAX_FENCED_QUOTE_LINES`] lines.
/// `diff`/`patch` blocks are proposed changes, not quotes. Copied
/// `N<TAB>` / `N:` / `N|` line-number prefixes are stripped when every
/// non-blank line carries one.
fn fenced_quote_after(
    text: &str,
    cite_start: usize,
    cite_end: usize,
    start: usize,
    end: usize,
) -> Option<String> {
    let line_start = text[..cite_start].rfind('\n').map_or(0, |i| i + 1);
    let line_end = text[cite_end..]
        .find('\n')
        .map_or(text.len(), |i| cite_end + i);
    let cite_count = citation_regex()
        .find_iter(&text[line_start..line_end])
        .count();
    if cite_count == 0 {
        return None;
    }
    let mut rest = text.get(line_end + 1..)?.lines();
    let mut blank = 0;
    let open = loop {
        let l = rest.next()?;
        if !l.trim().is_empty() {
            break l.trim();
        }
        blank += 1;
        if blank > MAX_BLANK_BEFORE_FENCE {
            return None;
        }
    };
    let fence_char = open.chars().next().filter(|c| matches!(c, '`' | '~'))?;
    let fence_len = open.chars().take_while(|&c| c == fence_char).count();
    if fence_len < 3 {
        return None;
    }
    let info = open[fence_len..].trim().to_ascii_lowercase();
    if info.contains(fence_char) || matches!(info.as_str(), "diff" | "patch") {
        return None;
    }
    let mut body: Vec<&str> = Vec::new();
    loop {
        let l = rest.next()?;
        let t = l.trim();
        if t.len() >= fence_len && t.chars().all(|c| c == fence_char) {
            break;
        }
        body.push(l);
        if body.len() > MAX_FENCED_QUOTE_LINES {
            return None;
        }
    }
    let nonblank: Vec<&str> = body.into_iter().filter(|l| !l.trim().is_empty()).collect();
    if nonblank.is_empty() {
        return None;
    }
    let numbered = nonblank.iter().all(|l| number_prefix_len(l).is_some());
    if cite_count > 1 {
        if !numbered {
            return None;
        }
        let matched: Vec<&str> = nonblank
            .iter()
            .filter_map(|l| {
                let (line_no, prefix_len) = number_prefix(l)?;
                (start <= line_no && line_no <= end).then_some(&l[prefix_len..])
            })
            .collect();
        if matched.is_empty() {
            return None;
        }
        return Some(matched.join("\n"));
    }
    let lines: Vec<&str> = nonblank
        .iter()
        .map(|l| match number_prefix_len(l) {
            Some(n) if numbered => &l[n..],
            _ => l,
        })
        .collect();
    Some(lines.join("\n"))
}

/// The inline code span at the start of the line immediately below a
/// single-citation heading/title line (e.g.
/// `**FINDING: shopkeep/auth.py:25 — \`token_is_valid\` returns ...**\n\`return token.expires_at < now\` is true ...`
/// observed on `deepseek-v4.1-flash`).
fn next_line_inline_quote_after(text: &str, cite_start: usize, cite_end: usize) -> Option<String> {
    let line_start = text[..cite_start].rfind('\n').map_or(0, |i| i + 1);
    let line_end = text[cite_end..]
        .find('\n')
        .map_or(text.len(), |i| cite_end + i);
    if citation_regex()
        .find_iter(&text[line_start..line_end])
        .count()
        != 1
    {
        return None;
    }
    let mut rest = text.get(line_end + 1..)?.lines();
    let mut blank = 0;
    let next_line = loop {
        let l = rest.next()?;
        if !l.trim().is_empty() {
            break l.trim();
        }
        blank += 1;
        if blank > 1 {
            return None;
        }
    };
    if next_line.starts_with(['#', '-', '*', '>']) || citation_regex().is_match(next_line) {
        return None;
    }
    let inner = next_line.strip_prefix('`')?;
    if inner.starts_with('`') {
        return None;
    }
    let close = inner.find('`')?;
    let quote = inner[..close].trim();
    let pat = QuotePattern::new(quote)?;
    if !pat.code_shaped || pat.bare_name {
        return None;
    }
    Some(quote.to_string())
}

/// The inline code span immediately after the closing `**` of a bold finding
/// header on the same line (e.g.
/// `**FINDING: shopkeep/tags.py:10 — mutable default argument.** \`def tags_for(sku: str, extra: List[str] = [])\` binds ...`
/// observed on `deepseek-v4.1-flash`).
fn bold_header_quote_after(text: &str, cite_start: usize, cite_end: usize) -> Option<String> {
    let line_start = text[..cite_start].rfind('\n').map_or(0, |i| i + 1);
    let line_end = text[cite_end..]
        .find('\n')
        .map_or(text.len(), |i| cite_end + i);
    if !text[line_start..cite_start].contains("**") {
        return None;
    }
    if citation_regex()
        .find_iter(&text[line_start..line_end])
        .count()
        != 1
    {
        return None;
    }
    let after_cite = &text[cite_end..line_end];
    let close_bold = after_cite.find("**")?;
    let mut rest = after_cite[close_bold + 2..].trim_start();
    for sep in [":", "—", "–", "-", "→", "=>"] {
        if let Some(r) = rest.strip_prefix(sep) {
            rest = r.trim_start();
            break;
        }
    }
    let inner = rest.strip_prefix('`')?;
    if inner.starts_with('`') {
        return None;
    }
    let close = inner.find('`')?;
    let quote = inner[..close].trim();
    let pat = QuotePattern::new(quote)?;
    if !pat.code_shaped || pat.bare_name {
        return None;
    }
    Some(quote.to_string())
}

/// Parsed `(line_number, prefix_byte_len)` of a copied line-number prefix
/// (`12\t`, `12:`, `12|`, optional leading whitespace), or `None`.
fn number_prefix(line: &str) -> Option<(usize, usize)> {
    let lead = line.len() - line.trim_start().len();
    let digits = line[lead..]
        .chars()
        .take_while(|c| c.is_ascii_digit())
        .count();
    if digits == 0 {
        return None;
    }
    let line_no = line[lead..lead + digits].parse::<usize>().ok()?;
    let after = &line[lead + digits..];
    let sep = after.trim_start_matches(' ');
    sep.starts_with(['\t', ':', '|'])
        .then(|| (line_no, line.len() - sep.len() + 1))
}

/// Byte length of a copied line-number prefix (`12\t`, `12:`, `12|`,
/// optional leading whitespace), or `None`.
fn number_prefix_len(line: &str) -> Option<usize> {
    number_prefix(line).map(|(_, len)| len)
}

/// A code quote prepared for matching (see the module docs): whitespace
/// removed, split into ordered fragments at `..` / `...` / `…`.
struct QuotePattern {
    fragments: Vec<String>,
    /// Identifiers (3+ chars, not starting with a digit) in the quote.
    identifiers: Vec<String>,
    /// Shaped like code (call, path, index, assignment, snake_case ...),
    /// not a flag or a prose phrase — required before an absent quote is
    /// judged wrong.
    code_shaped: bool,
    /// Non-blank lines of the quote (a fenced block quotes several).
    lines: usize,
    /// Only a name (`add_uppercase_char`, `self.cache`, `render()`): defined
    /// on one line and used on others, so it never pins a line.
    bare_name: bool,
}

/// Squashed (whitespace-free) characters a quote needs before being found
/// ELSEWHERE in the file makes its citation wrong (`x.y()` is too common).
const MIN_PINNING_QUOTE_CHARS: usize = 6;

/// Occurrences of a quote collected per file (the nearest one is reported).
const MAX_QUOTE_LOCATIONS: usize = 64;
/// Bound on candidate starts tried per file when locating a quote.
const MAX_QUOTE_TRIES: usize = 10_000;

/// Collapse whitespace: drop whitespace adjacent to punctuation/operators, and
/// preserve a single `' '` strictly between two identifier characters so
/// distinct tokens (`return x`, `fn foo`) never merge into one.
fn squash_code_preserving_ident_boundaries(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut pending_ws = false;
    for ch in s.chars() {
        if ch.is_whitespace() {
            pending_ws = true;
            continue;
        }
        if pending_ws {
            if out.chars().next_back().is_some_and(is_ident_char) && is_ident_char(ch) {
                out.push(' ');
            }
            pending_ws = false;
        }
        out.push(ch);
    }
    out
}

fn find_bounded_fragment(hay: &str, from: usize, frag: &str, tries: &mut usize) -> Option<usize> {
    let check_first = frag.chars().next().is_some_and(is_ident_char);
    let check_last = frag.chars().next_back().is_some_and(is_ident_char);
    let mut cursor = from;
    while let Some(rel) = hay[cursor..].find(frag) {
        *tries += 1;
        if *tries > MAX_QUOTE_TRIES {
            return None;
        }
        let start = cursor + rel;
        let end = start + frag.len();
        let first_ok = !check_first
            || hay[..start]
                .chars()
                .next_back()
                .is_none_or(|c| !is_ident_char(c));
        let last_ok = !check_last || hay[end..].chars().next().is_none_or(|c| !is_ident_char(c));
        if first_ok && last_ok {
            return Some(start);
        }
        cursor = start + hay[start..].chars().next().map_or(1, char::len_utf8);
    }
    None
}

impl QuotePattern {
    /// `None` when the quote is too weak to check (fewer than 3 identifier
    /// characters): `x`, `0`, `->` confirm nothing.
    fn new(quote: &str) -> Option<Self> {
        let replaced = quote.replace('…', "..").replace("...", "..");
        let fragments: Vec<String> = replaced
            .split("..")
            .map(|frag| {
                frag.lines()
                    .map(squash_code_preserving_ident_boundaries)
                    .filter(|l| !l.is_empty())
                    .collect::<Vec<_>>()
                    .join("\n")
            })
            .filter(|f| !f.is_empty())
            .collect();
        let ident_chars = fragments
            .iter()
            .flat_map(|f| f.chars())
            .filter(|c| is_ident_char(*c))
            .count();
        if ident_chars < 3 {
            return None;
        }
        let identifiers: Vec<String> = quote
            .split(|c: char| !is_ident_char(c))
            .filter(|w| w.len() >= 3 && !w.starts_with(|c: char| c.is_ascii_digit()))
            .map(str::to_string)
            .collect();
        let code_shaped = quote.contains(['(', '[', '{', '=', ';', '.', '<'])
            || quote.contains("::")
            || identifiers.iter().any(|w| w.contains('_'));
        let lines = quote.lines().filter(|l| !l.trim().is_empty()).count();
        let name = quote.trim().trim_end_matches("()");
        let bare_name = name
            .chars()
            .all(|c| is_ident_char(c) || c == '.' || c == ':');
        Some(QuotePattern {
            fragments,
            identifiers,
            code_shaped: code_shaped || lines > 1,
            lines: lines.max(1),
            bare_name,
        })
    }

    /// Strong enough that finding it ELSEWHERE in the file refutes the
    /// cited line: a code-shaped expression (not a bare name) of at least
    /// [`MIN_PINNING_QUOTE_CHARS`] non-whitespace characters. The caller
    /// also requires it to occur exactly once.
    fn pins_a_line(&self) -> bool {
        self.code_shaped
            && !self.bare_name
            && self
                .fragments
                .iter()
                .map(|f| f.chars().filter(|c| !c.is_whitespace()).count())
                .sum::<usize>()
                >= MIN_PINNING_QUOTE_CHARS
    }

    /// Every place (1-based first and last line, plus the exact 1-based lines
    /// that contributed matched fragment characters) the quote occurs in
    /// `lines[base_idx..end_idx]`, fragments in order, spanning at most the
    /// quote's own line count plus twice [`LINE_TOLERANCE`].
    fn locate_with_matched_lines(
        &self,
        lines: &[String],
        base_line: usize,
        cap_locations: bool,
    ) -> Vec<(usize, usize, Vec<usize>)> {
        let mut squashed = String::new();
        let mut starts = Vec::with_capacity(lines.len());
        let mut spans = Vec::with_capacity(lines.len());
        for l in lines {
            // Never insert a synthetic space `' '` across a newline boundary:
            // separate non-empty source lines with `'\n'` so a one-line quote
            // (which contains no `'\n'`) cannot match tokens glued across two
            // adjacent file lines, while identifier word boundaries at line
            // ends/starts remain intact (`!is_ident_char('\n')`).
            let line_squashed = squash_code_preserving_ident_boundaries(l);
            if !squashed.is_empty() && !line_squashed.is_empty() {
                squashed.push('\n');
            }
            let lo = squashed.len();
            squashed.push_str(&line_squashed);
            let hi = squashed.len();
            starts.push(lo);
            spans.push((lo, hi));
        }
        // 1-based index into `lines` holding squashed byte `off`.
        let local_line_at = |off: usize| starts.partition_point(|&s| s <= off);
        let line_span = |local_line: usize| -> (usize, usize) { spans[local_line - 1] };
        let max_span = self.lines - 1 + 2 * LINE_TOLERANCE;
        let Some((first, rest)) = self.fragments.split_first() else {
            return Vec::new();
        };
        let mut out: Vec<(usize, usize, Vec<usize>)> = Vec::new();
        let mut from = 0;
        let mut tries = 0;
        while let Some(start) = find_bounded_fragment(&squashed, from, first.as_str(), &mut tries) {
            let mut end = start + first.len();
            let mut frag_ranges = Vec::with_capacity(self.fragments.len());
            frag_ranges.push(start..end);
            for frag in rest {
                match find_bounded_fragment(&squashed, end, frag.as_str(), &mut tries) {
                    Some(f_start) => {
                        end = f_start + frag.len();
                        frag_ranges.push(f_start..end);
                    }
                    // Not after this start: not after any later one either.
                    None => return out,
                }
            }
            let (local_s, local_e) = (local_line_at(start), local_line_at(end - 1));
            let s = base_line + local_s - 1;
            let e = base_line + local_e - 1;
            if e - s <= max_span && out.last().is_none_or(|&(ls, _, _)| ls != s) {
                let mut matched_lines = Vec::new();
                for range in &frag_ranges {
                    let fl_s = local_line_at(range.start);
                    let fl_e = local_line_at(range.end - 1);
                    for local_ln in fl_s..=fl_e {
                        let (l_lo, l_hi) = line_span(local_ln);
                        if l_lo < l_hi && range.start < l_hi && range.end > l_lo {
                            let file_ln = base_line + local_ln - 1;
                            if matched_lines.last().copied() != Some(file_ln) {
                                matched_lines.push(file_ln);
                            }
                        }
                    }
                }
                out.push((s, e, matched_lines));
                if cap_locations && out.len() >= MAX_QUOTE_LOCATIONS {
                    break;
                }
            }
            from = start + squashed[start..].chars().next().map_or(1, char::len_utf8);
        }
        out
    }

    /// Every place (1-based first and last line) the quote occurs in
    /// `lines`, fragments in order, spanning at most the quote's own line
    /// count plus twice [`LINE_TOLERANCE`] (a `..` wildcard does not reach
    /// across half the file). At most [`MAX_QUOTE_LOCATIONS`].
    fn locate(&self, lines: &[String]) -> Vec<(usize, usize)> {
        self.locate_with_matched_lines(lines, 1, true)
            .into_iter()
            .map(|(s, e, _)| (s, e))
            .collect()
    }

    /// Matched fragment lines of all quote occurrences overlapping `lo..=hi`.
    fn matched_lines_overlapping(&self, lines: &[String], lo: usize, hi: usize) -> Vec<usize> {
        if lo == 0 || hi < lo || lo > lines.len() {
            return Vec::new();
        }
        let hi = hi.min(lines.len());
        let max_span = self.lines - 1 + 2 * LINE_TOLERANCE;
        let win_lo = lo.saturating_sub(max_span).max(1);
        let win_hi = (hi + max_span).min(lines.len());
        let mut hits = Vec::new();
        for (_, _, matched) in
            self.locate_with_matched_lines(&lines[win_lo - 1..win_hi], win_lo, false)
        {
            for ln in matched {
                if (lo..=hi).contains(&ln) && !hits.contains(&ln) {
                    hits.push(ln);
                }
            }
        }
        hits
    }

    /// The quote has an occurrence whose EVERY matched fragment line lies
    /// directly inside `lo..=hi` (never crediting an unmatched gap line
    /// between fragments or a multi-line match that spills outside `lo..=hi`).
    fn at_range(&self, lines: &[String], lo: usize, hi: usize) -> bool {
        if lo == 0 || hi < lo || lo > lines.len() {
            return false;
        }
        let hi = hi.min(lines.len());
        let max_span = self.lines - 1 + 2 * LINE_TOLERANCE;
        let win_lo = lo.saturating_sub(max_span).max(1);
        let win_hi = (hi + max_span).min(lines.len());
        self.locate_with_matched_lines(&lines[win_lo - 1..win_hi], win_lo, false)
            .into_iter()
            .any(|(_, _, matched)| {
                !matched.is_empty() && matched.iter().all(|ln| (lo..=hi).contains(ln))
            })
    }

    /// A multi-line fenced code block (`self.lines > 1` with no `..` wildcard)
    /// attached to a single-line heading citation (`cited_line`) verifies when
    /// an occurrence matches all its lines within `window_lo..=window_hi` and
    /// directly covers `cited_line`.
    fn multi_line_block_covers_cited_line(
        &self,
        lines: &[String],
        cited_line: usize,
        window_lo: usize,
        window_hi: usize,
    ) -> bool {
        if self.lines <= 1
            || self.fragments.len() != 1
            || cited_line == 0
            || window_lo == 0
            || window_hi < window_lo
            || cited_line > lines.len()
        {
            return false;
        }
        let window_hi = window_hi.min(lines.len());
        let max_span = self.lines - 1 + 2 * LINE_TOLERANCE;
        let win_lo = window_lo.saturating_sub(max_span).max(1);
        let win_hi = (window_hi + max_span).min(lines.len());
        self.locate_with_matched_lines(&lines[win_lo - 1..win_hi], win_lo, false)
            .into_iter()
            .any(|(_, _, matched)| {
                matched.len() >= self.lines
                    && matched.contains(&cited_line)
                    && matched
                        .iter()
                        .all(|ln| (window_lo..=window_hi).contains(ln))
            })
    }

    /// The matched fragment line within `lo..=hi` nearest `target`, if any.
    fn nearest_matched_line(
        &self,
        lines: &[String],
        lo: usize,
        hi: usize,
        target: usize,
    ) -> Option<usize> {
        self.matched_lines_overlapping(lines, lo, hi)
            .into_iter()
            .min_by_key(|&n| (n.abs_diff(target), n))
    }

    /// Whether the quote confidently does not come from `lines`: it is
    /// code-shaped, names at least one 4+ character identifier, and none
    /// of its identifiers occurs anywhere in the file.
    fn absent_from(&self, lines: &[String]) -> bool {
        self.code_shaped
            && self.identifiers.iter().any(|w| w.len() >= 4)
            && !self
                .identifiers
                .iter()
                .any(|w| lines.iter().any(|l| contains_word(l, w)))
    }
}

/// Words allowed between a code-span symbol and its citation:
/// "`X` (`p:1`)", "`X` at p:1", "`X` enum (`p:1`)", "`X` defined at p:1".
const CONNECTOR_WORDS: &[&str] = &[
    "at",
    "in",
    "see",
    "defined",
    "line",
    "lines",
    "enum",
    "struct",
    "fn",
    "function",
    "method",
    "test",
    "trait",
    "const",
    "constant",
    "static",
    "type",
    "macro",
    "module",
    "impl",
    "field",
    "variant",
    "class",
    "def",
    // "`X` is defined at p:l", "`X` lives at", "`X` is declared in", ...
    // (0.8.2 live validation D4).
    "is",
    "are",
    "was",
    "lives",
    "located",
    "declared",
    "implemented",
    "found",
    "helper",
    "on",
];

/// The identifier in the code span immediately preceding a citation, if the
/// text between them is only punctuation/connector words on the same line.
fn symbol_before(before: &str) -> Option<String> {
    let line_start = before.rfind('\n').map(|i| i + 1).unwrap_or(0);
    let mut rest = &before[line_start..];
    // Markdown emphasis around the citation: "`X` is defined at **p:1**".
    rest = rest.trim_end().trim_end_matches(['*', '_']);
    // The citation itself may sit in a code span: "`X` (`p:1`)".
    rest = rest.trim_end().strip_suffix('`').unwrap_or(rest);
    rest = rest.trim_end().trim_end_matches('*');
    for _ in 0..6 {
        let trimmed = rest.trim_end();
        let trimmed = trimmed
            .strip_suffix('(')
            .or_else(|| trimmed.strip_suffix(':'))
            .or_else(|| trimmed.strip_suffix(','))
            .or_else(|| trimmed.strip_suffix('—'))
            .or_else(|| trimmed.strip_suffix('-'))
            .unwrap_or(trimmed)
            .trim_end();
        let word_start = trimmed
            .char_indices()
            .rev()
            .find(|(_, c)| !c.is_ascii_alphabetic())
            .map(|(i, c)| i + c.len_utf8())
            .unwrap_or(0);
        let word = &trimmed[word_start..];
        if !word.is_empty()
            && CONNECTOR_WORDS.iter().any(|w| w.eq_ignore_ascii_case(word))
            && (word_start == 0 || trimmed[..word_start].ends_with(char::is_whitespace))
        {
            rest = &trimmed[..word_start];
            continue;
        }
        rest = trimmed;
        break;
    }
    // A bold symbol: "**`X`** at p:1".
    let rest = rest.trim_end().trim_end_matches('*');
    let inner_end = rest.strip_suffix('`')?;
    let open = inner_end.rfind('`')?;
    // "`render_kv`/`_no_detail`" — a suffix shorthand of the previous span,
    // not a name that occurs in the file.
    if inner_end[..open].ends_with('/') {
        return None;
    }
    normalize_symbol(&inner_end[open + 1..])
}

/// Reduce a code span to one checkable identifier: `Type::name()` → `name`,
/// `MAX_LEN = 16_384` → `MAX_LEN`, `render()` → `render`. Spans that do not
/// start with an identifier (or whose identifier is < 3 chars) yield `None`.
fn normalize_symbol(span: &str) -> Option<String> {
    let span = span.trim();
    let lead: String = span
        .chars()
        .take_while(|c| is_ident_char(*c) || *c == ':' || *c == '.')
        .collect();
    // Only identifier-shaped spans: `name`, `name()`, `NAME = 1`, `Type<T>`.
    // A phrase (`cargo test --lib`), expression (`a>=2`) or format string
    // (`turn_{step:04}.json`) names no symbol.
    let rem = span[lead.len()..].trim_start();
    if !(rem.is_empty() || rem.starts_with(['(', '=', '<', '!', '[', ';', ','])) {
        return None;
    }
    let last = lead.rsplit([':', '.']).find(|s| !s.is_empty())?.to_string();
    let first = last.chars().next()?;
    if last.len() < 3 || !(first.is_ascii_alphabetic() || first == '_') {
        return None;
    }
    Some(last)
}

/// Reason recorded for a citation whose path fails workspace confinement or
/// the file-tool path policy. Deliberately uniform: it never says whether
/// the target exists, how long it is, or where a symbol sits in it.
pub(crate) const OUTSIDE_POLICY_REASON: &str = "outside workspace/policy";

/// Resolves cited paths against the workspace and caches file lines.
///
/// Confinement: the cited path is MODEL OUTPUT, and verdicts ("found at
/// line M", "no such file") are fed back to the model, so citation checks
/// hold the same boundary the file tools hold. Every candidate
/// 1. must lexically stay inside the workspace root (absolute paths outside
///    it and `..` escapes are refused before the filesystem is touched),
/// 2. must pass the file tools' own [`PathValidator`] policy (allowed,
///    denied and protected-system paths) anchored at the canonical root,
/// 3. must resolve — symlinks followed — to a location inside the canonical
///    root, and
/// 4. is read only through [`PathValidator::open_regular_file`], which
///    re-validates the OPENED descriptor's real path (no check-then-open
///    race); that real path is checked against the root once more.
///
/// A candidate failing any step is `Unverifiable` with
/// `OUTSIDE_POLICY_REASON` and is never read; it is never reported as a
/// missing file or a wrong line, which would leak its existence or content.
pub struct CitationResolver {
    /// Canonical workspace root (symlinks resolved).
    root: PathBuf,
    /// The root as given, when it differs from the canonical form (macOS
    /// `/var` → `/private/var`): absolute citations written against it are
    /// mapped onto the canonical root.
    given_root: PathBuf,
    validator: PathValidator,
    /// Full paths mentioned anywhere in the checked text (disambiguation).
    mentioned: Vec<String>,
    index: Option<Vec<PathBuf>>,
    /// True when building `index` stopped at `max_index_entries` with remaining
    /// files or encountered a `WalkDir` traversal error.
    index_incomplete: bool,
    max_index_entries: usize,
    files: HashMap<PathBuf, Loaded>,
    /// Findings the review shard reader verified (see [`ShardEvidence`]).
    shard_evidence: std::sync::Arc<[ShardEvidence]>,
}

/// A candidate file after confinement and (maybe) reading.
enum Loaded {
    Lines(Vec<String>),
    /// Failed confinement or policy: never read.
    Refused,
    /// Inside the workspace and allowed, but could not be read (too large,
    /// not a regular file, vanished).
    Unreadable,
}

enum Resolution {
    Found(PathBuf),
    Ambiguous(Vec<PathBuf>),
    Missing,
    /// Missed both `confine` and an incomplete bare-name suffix index.
    IndexIncomplete,
    /// Fails workspace confinement or path policy.
    Refused,
}

/// Outcome of confining one path (see [`CitationResolver`]).
enum Confined {
    /// Inside the root, allowed, exists: the absolute (lexical) path.
    Existing(PathBuf),
    /// Inside the root and allowed, but nothing is there.
    Absent,
    Refused,
}

impl CitationResolver {
    /// Resolver confined to `root` under the default file-tool policy
    /// (`allowed_paths = ["./**"]` anchored at `root`, default denied paths).
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self::with_policy(root, &crate::config::SafetyConfig::default())
    }

    /// Resolver confined to `root` AND the given file-tool policy — the
    /// agent passes its own `[safety]` config, the one its file tools use.
    pub fn with_policy(root: impl Into<PathBuf>, policy: &crate::config::SafetyConfig) -> Self {
        let given_root = root.into();
        let root = std::fs::canonicalize(&given_root).unwrap_or_else(|_| given_root.clone());
        CitationResolver {
            validator: PathValidator::new(policy, root.clone()),
            root,
            given_root,
            mentioned: Vec::new(),
            index: None,
            index_incomplete: false,
            max_index_entries: MAX_INDEX_ENTRIES,
            files: HashMap::new(),
            shard_evidence: std::sync::Arc::from(Vec::new()),
        }
    }

    #[cfg(test)]
    fn with_max_index_entries(mut self, max_index_entries: usize) -> Self {
        self.max_index_entries = max_index_entries;
        self
    }

    /// Credit citations that name no content by these shard-verified
    /// findings (see [`CitationVerdict::ShardVerified`]).
    pub(crate) fn with_shard_evidence(mut self, evidence: Vec<ShardEvidence>) -> Self {
        self.shard_evidence = std::sync::Arc::from(evidence);
        self
    }

    /// The workspace-relative display and content fingerprint of the file
    /// `cited` names (confined like a check), for recording shard evidence.
    pub(crate) fn file_fingerprint(&mut self, cited: &str) -> Option<(String, u64)> {
        let Resolution::Found(path) = self.resolve(cited) else {
            return None;
        };
        let file = self.relative_display(&path);
        match self.lines(&path) {
            Loaded::Lines(lines) => Some((file, lines_fingerprint(lines))),
            Loaded::Refused | Loaded::Unreadable => None,
        }
    }

    fn relative_display(&self, path: &Path) -> String {
        path.strip_prefix(&self.root)
            .unwrap_or(path)
            .to_string_lossy()
            .replace('\\', "/")
    }

    /// Steps 1–3 of the confinement contract (see the type docs). Touches
    /// the filesystem only after the lexical check has passed.
    fn confine(&self, cited: &str) -> Confined {
        if cited.contains('\0') {
            return Confined::Refused;
        }
        let raw = Path::new(cited);
        let joined = if raw.is_absolute() {
            raw.to_path_buf()
        } else {
            self.root.join(raw)
        };
        let lexical = lexical_normalize_path(&joined);
        // 1. Lexical containment (absolute paths and `..` escapes).
        let lexical = if lexical.starts_with(&self.root) {
            lexical
        } else if let Ok(rest) = lexical.strip_prefix(&self.given_root) {
            self.root.join(rest)
        } else {
            return Confined::Refused;
        };
        // 2. The file tools' own policy (allowed/denied/protected paths).
        if self.validator.validate(&lexical.to_string_lossy()).is_err() {
            return Confined::Refused;
        }
        // 3. Real location (symlinks followed) must stay inside the root.
        //    A missing path is judged by its deepest existing ancestor, so a
        //    symlinked directory pointing outside cannot answer "missing".
        match std::fs::canonicalize(&lexical) {
            Ok(real) if real.starts_with(&self.root) => Confined::Existing(lexical),
            Ok(_) => Confined::Refused,
            Err(_) => {
                let inside = lexical
                    .ancestors()
                    .skip(1)
                    .find_map(|a| std::fs::canonicalize(a).ok())
                    .is_some_and(|real| real.starts_with(&self.root));
                if inside && std::fs::symlink_metadata(&lexical).is_err() {
                    Confined::Absent
                } else {
                    // A dangling symlink (target unknown) or an ancestor
                    // outside the root: refuse rather than say "missing".
                    Confined::Refused
                }
            }
        }
    }

    fn index(&mut self) -> &[PathBuf] {
        if self.index.is_none() {
            let mut entries = Vec::new();
            let incomplete_cell = std::cell::Cell::new(false);
            let mut omitted_gitlinks = std::collections::HashSet::new();
            match crate::analysis::repo_inventory::probe_git_visible_files_detailed(&self.root) {
                crate::analysis::repo_inventory::GitVisibleDetailedProbe::Visible {
                    invalid_utf8_paths,
                    omitted_nested_roots,
                    ..
                } => {
                    if !invalid_utf8_paths.is_empty() || !omitted_nested_roots.is_empty() {
                        incomplete_cell.set(true);
                    }
                    for nested in omitted_nested_roots {
                        let trimmed = nested.trim_matches('/').to_string();
                        if !trimmed.is_empty() {
                            omitted_gitlinks.insert(trimmed);
                        }
                    }
                }
                crate::analysis::repo_inventory::GitVisibleDetailedProbe::NotAGitRepository => {
                    if std::fs::symlink_metadata(self.root.join(".git")).is_ok() {
                        incomplete_cell.set(true);
                    }
                }
                crate::analysis::repo_inventory::GitVisibleDetailedProbe::GitCommandFailed(_) => {
                    incomplete_cell.set(true);
                }
            }
            // `follow_links(false)`: a symlink is reported as a symlink, not
            // as its target's type, so the file filter below drops every
            // symlink — one pointing outside the root never enters the
            // suffix index (and each candidate is re-confined on read).
            // Any skipped symlink, gitlink, hard link, walk error, entry cap,
            // or pruned private/dot directory (other than exact depth-1
            // non-symlink `.git`, `target`, `node_modules`) marks
            // `index_incomplete` so bare-name resolution fails closed to
            // `Unverifiable` rather than `MissingFile` or false `Verified`.
            let root_ref = &self.root;
            let incomplete_ref = &incomplete_cell;
            let omitted_gitlinks_ref = &omitted_gitlinks;
            let walker = walkdir::WalkDir::new(&self.root)
                .follow_links(false)
                .into_iter()
                .filter_entry(|e| {
                    if e.depth() == 0 {
                        if crate::safety::source_context::discovery_root_is_private(e.path()) {
                            incomplete_ref.set(true);
                            return false;
                        }
                        return true;
                    }
                    let is_symlink = e.path_is_symlink() || e.file_type().is_symlink();
                    if is_symlink {
                        incomplete_ref.set(true);
                        return false;
                    }
                    let name = e.file_name().to_string_lossy();
                    let is_exempt_top_dir = e.depth() == 1
                        && (name == ".git"
                            || (e.file_type().is_dir()
                                && (name == "target" || name == "node_modules")));
                    if is_exempt_top_dir {
                        return false;
                    }
                    if name.starts_with('.')
                        || crate::safety::source_context::is_private_discovery_dir_name(
                            e.file_name(),
                        )
                        || name == "target"
                        || name == "node_modules"
                        || name == "__pycache__"
                    {
                        incomplete_ref.set(true);
                        return false;
                    }
                    if e.file_type().is_dir() {
                        let rel_slash = e
                            .path()
                            .strip_prefix(root_ref)
                            .ok()
                            .map(|rel| {
                                rel.components()
                                    .map(|c| c.as_os_str().to_string_lossy().into_owned())
                                    .collect::<Vec<_>>()
                                    .join("/")
                            })
                            .unwrap_or_default();
                        if (!rel_slash.is_empty() && omitted_gitlinks_ref.contains(&rel_slash))
                            || std::fs::symlink_metadata(e.path().join(".git")).is_ok()
                        {
                            incomplete_ref.set(true);
                            return false;
                        }
                    }
                    true
                });
            for entry_res in walker {
                let entry = match entry_res {
                    Ok(entry) => entry,
                    Err(_) => {
                        incomplete_cell.set(true);
                        continue;
                    }
                };
                if entry.path_is_symlink() || entry.file_type().is_symlink() {
                    incomplete_cell.set(true);
                    continue;
                }
                if entry.file_type().is_dir() {
                    continue;
                }
                if !entry.file_type().is_file()
                    || !crate::safety::source_context::broad_discovery_file_is_safe(entry.path())
                {
                    incomplete_cell.set(true);
                    continue;
                }
                if entries.len() >= self.max_index_entries {
                    incomplete_cell.set(true);
                    break;
                }
                entries.push(entry.into_path());
            }
            self.index_incomplete = incomplete_cell.get();
            self.index = Some(entries);
        }
        self.index.as_deref().unwrap_or(&[])
    }

    fn resolve(&mut self, cited: &str) -> Resolution {
        match self.confine(cited) {
            Confined::Existing(path) => return Resolution::Found(path),
            Confined::Refused => return Resolution::Refused,
            Confined::Absent => {}
        }
        // Bare or partial path (`verification_scope.rs`): match by suffix.
        // Only in-root, non-symlink index entries can match (see `index`).
        // When the candidate index is incomplete (any symlink, gitlink, hard
        // link, private/dot dir, walk error, or entry cap omitted paths),
        // unique suffix resolution cannot be guaranteed even when 0 or 1
        // regular candidates matched — fail closed to `IndexIncomplete`.
        let suffix: Vec<&str> = cited.split('/').filter(|s| !s.is_empty()).collect();
        if suffix.is_empty() {
            return Resolution::Missing;
        }
        let _ = self.index();
        if self.index_incomplete {
            return Resolution::IndexIncomplete;
        }
        let root = self.root.clone();
        let candidates: Vec<PathBuf> = self
            .index()
            .iter()
            .filter(|p| {
                let rel = p.strip_prefix(&root).unwrap_or(p);
                let comps: Vec<String> = rel
                    .components()
                    .map(|c| c.as_os_str().to_string_lossy().into_owned())
                    .collect();
                comps.len() >= suffix.len()
                    && comps[comps.len() - suffix.len()..]
                        .iter()
                        .zip(suffix.iter())
                        .all(|(a, b)| a == b)
            })
            .cloned()
            .collect();
        match candidates.len() {
            0 => Resolution::Missing,
            1 => Resolution::Found(candidates.into_iter().next().expect("one candidate")),
            _ => {
                // Prefer a candidate whose full relative path the text names.
                let named: Vec<&PathBuf> = candidates
                    .iter()
                    .filter(|p| {
                        let rel = self.relative_display(p);
                        self.mentioned.iter().any(|m| m == &rel)
                    })
                    .collect();
                if named.len() == 1 {
                    Resolution::Found(named[0].clone())
                } else {
                    Resolution::Ambiguous(candidates)
                }
            }
        }
    }

    /// Step 4: open through the validated descriptor and read from it.
    fn load(&self, path: &Path) -> Loaded {
        use std::io::Read;
        let path_str = path.to_string_lossy();
        if !matches!(self.confine(&path_str), Confined::Existing(_)) {
            return Loaded::Refused;
        }
        let Ok(opened) = self.validator.open_regular_file(&path_str) else {
            // Policy refusal or not a regular file: either way, never read.
            return Loaded::Refused;
        };
        if !opened.real_path.starts_with(&self.root) {
            return Loaded::Refused;
        }
        let mut file = opened.file;
        match file.metadata() {
            Ok(m) if m.len() <= MAX_FILE_BYTES => {}
            _ => return Loaded::Unreadable,
        }
        let mut bytes = Vec::new();
        if file.read_to_end(&mut bytes).is_err() {
            return Loaded::Unreadable;
        }
        Loaded::Lines(
            String::from_utf8_lossy(&bytes)
                .lines()
                .map(str::to_string)
                .collect(),
        )
    }

    fn lines(&mut self, path: &Path) -> &Loaded {
        if !self.files.contains_key(path) {
            let loaded = self.load(path);
            self.files.insert(path.to_path_buf(), loaded);
        }
        self.files.get(path).expect("just inserted")
    }

    /// Read a file named by model output (a written deliverable) under the
    /// same confinement as citations.
    #[allow(dead_code)]
    pub(crate) fn read_confined(&mut self, cited: &str) -> Option<String> {
        match self.read_deliverable(cited) {
            DeliverableRead::Content(text) => Some(text),
            DeliverableRead::Absent | DeliverableRead::Unreadable => None,
        }
    }

    pub(crate) fn read_deliverable(&mut self, cited: &str) -> DeliverableRead {
        let path = match self.confine(cited) {
            Confined::Existing(path) => path,
            Confined::Absent => return DeliverableRead::Absent,
            Confined::Refused => return DeliverableRead::Unreadable,
        };
        match self.lines(&path) {
            Loaded::Lines(lines) => DeliverableRead::Content(lines.join("\n")),
            Loaded::Refused | Loaded::Unreadable => DeliverableRead::Unreadable,
        }
    }

    fn check_in_file(&mut self, path: &Path, c: &Citation) -> CitationVerdict {
        let file = self.relative_display(path);
        let evidence = std::sync::Arc::clone(&self.shard_evidence);
        let lines = match self.lines(path) {
            Loaded::Lines(lines) => lines,
            Loaded::Refused => {
                return CitationVerdict::Unverifiable {
                    reason: OUTSIDE_POLICY_REASON.to_string(),
                }
            }
            Loaded::Unreadable => {
                return CitationVerdict::Unverifiable {
                    reason: format!("{file} could not be read"),
                }
            }
        };
        let line_count = lines.len();
        if c.start == 0 || c.end < c.start || c.end > line_count {
            return CitationVerdict::OutOfRange { file, line_count };
        }
        let lo = c.start.saturating_sub(LINE_TOLERANCE).max(1);
        let hi = (c.end + LINE_TOLERANCE).min(line_count);
        let quote = c.quote.as_deref().and_then(QuotePattern::new);
        if let Some(q) = &quote {
            if q.at_range(lines, c.start, c.end)
                || (c.start == c.end
                    && q.multi_line_block_covers_cited_line(lines, c.start, lo, hi))
            {
                return CitationVerdict::Verified { file };
            }
            // Quote matched only in the ±LINE_TOLERANCE window (or cited an
            // unmatched gap line between matched fragments inside that window):
            // never credit as content-verified (`R2-3` / `E2-2`), even when the
            // citation also carries a leading symbol inside ±LINE_TOLERANCE.
            if q.at_range(lines, lo, hi) {
                return CitationVerdict::LocationVerified { file };
            }
            // The quoted expression occurs exactly once in the file, and not
            // at the cited lines: the citation points somewhere else than
            // the code it quotes. (Several occurrences: which one was meant
            // is unknown — not evidence either way.)
            if q.pins_a_line() {
                if let [(actual_line, actual_end)] = q.locate(lines)[..] {
                    if c.end < actual_line || c.start > actual_end {
                        return CitationVerdict::WrongLine { file, actual_line };
                    }
                }
            }
            if q.absent_from(lines) {
                return CitationVerdict::SymbolNotFound { file };
            }
            // A paraphrase / near miss: not evidence either way, and it is
            // the answer's own content claim — shard evidence does not
            // override it.
            return CitationVerdict::LocationVerified { file };
        }
        if let Some(sym) = &c.symbol {
            if (lo..=hi).any(|n| contains_word(&lines[n - 1], sym)) {
                return CitationVerdict::Verified { file };
            }
            return match locate_symbol(lines, sym) {
                Some(actual_line) => CitationVerdict::WrongLine { file, actual_line },
                None => CitationVerdict::SymbolNotFound { file },
            };
        }
        // Nothing checkable names content at the line: credited only by a
        // shard-verified finding at this line of the unchanged file.
        match shard_credit(&evidence, &file, lines, c) {
            Some(line) => CitationVerdict::ShardVerified { file, line },
            None => CitationVerdict::LocationVerified { file },
        }
    }

    /// Check one citation.
    pub fn check(&mut self, c: &Citation) -> CitationVerdict {
        match self.resolve(&c.path) {
            Resolution::Missing => CitationVerdict::MissingFile,
            Resolution::IndexIncomplete => CitationVerdict::Unverifiable {
                reason: "workspace bare-name index incomplete (hit entry cap, directory read error, or omitted symlink/gitlink/hard-link/private directory)"
                    .to_string(),
            },
            Resolution::Refused => CitationVerdict::Unverifiable {
                reason: OUTSIDE_POLICY_REASON.to_string(),
            },
            Resolution::Found(path) => self.check_in_file(&path, c),
            Resolution::Ambiguous(candidates) => {
                // Verified when exactly one same-named file confirms it;
                // otherwise we cannot tell which file was meant.
                let verified: Vec<CitationVerdict> = candidates
                    .iter()
                    .map(|p| self.check_in_file(p, c))
                    .filter(CitationVerdict::is_verified)
                    .collect();
                if verified.len() == 1 {
                    verified.into_iter().next().expect("one verdict")
                } else {
                    CitationVerdict::Unverifiable {
                        reason: format!(
                            "ambiguous path: {} files named {}",
                            candidates.len(),
                            c.path
                        ),
                    }
                }
            }
        }
    }

    /// Verify every citation in `text`, attributing them to `source`.
    pub fn verify_text(&mut self, text: &str, source: &str) -> CitationReport {
        self.mentioned = mentioned_paths(text);
        let (citations, truncated_citations) = parse_citations_with_overflow(text);
        let mut report = CitationReport {
            truncated_citations,
            ..CitationReport::default()
        };
        for citation in citations {
            let verdict = self.check(&citation);
            report.push(CheckedCitation {
                citation,
                verdict,
                source: source.to_string(),
            });
        }
        report
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum DeliverableRead {
    Content(String),
    Absent,
    Unreadable,
}

/// A finding the review shard reader verified by its evidence quote
/// (`review_shards::verify_quote`: the quote is on the cited line of the
/// delivered numbered lines), kept so the final answer's citation of the
/// same line is credited — the answer need not repeat the quote.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ShardEvidence {
    /// Workspace-relative path, as [`CitationResolver`] displays it.
    pub path: String,
    /// The verified (or line-corrected) line, 1-based.
    pub line: usize,
    /// The shard's evidence quote.
    pub quote: String,
    /// [`lines_fingerprint`] of the file when the finding was verified.
    pub fingerprint: u64,
}

/// A citation range wider than this names a region, not the finding's line:
/// never credited by shard evidence.
const MAX_SHARD_CREDIT_SPAN: usize = 10;

/// Content fingerprint of a file's lines (as the resolver loads them).
pub(crate) fn lines_fingerprint(lines: &[String]) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    lines.hash(&mut h);
    h.finish()
}

/// The shard-verified line crediting `c` in `file`, if any: same path, the
/// finding's line inside the (narrow) cited range, the file's content
/// unchanged since the shard read (fingerprint), and the finding's quote
/// still at that line now. No evidence, no credit.
fn shard_credit(
    evidence: &[ShardEvidence],
    file: &str,
    lines: &[String],
    c: &Citation,
) -> Option<usize> {
    if c.end - c.start >= MAX_SHARD_CREDIT_SPAN {
        return None;
    }
    let mut candidates = evidence
        .iter()
        .filter(|e| e.path == file && (c.start..=c.end).contains(&e.line))
        .peekable();
    candidates.peek()?;
    let fingerprint = lines_fingerprint(lines);
    candidates
        .filter(|e| e.fingerprint == fingerprint && e.line <= lines.len())
        .find(|e| QuotePattern::new(&e.quote).is_some_and(|q| q.at_range(lines, e.line, e.line)))
        .map(|e| e.line)
}

/// A quote for a one-line message: whitespace collapsed, at most 100 chars.
fn quote_display(quote: &str) -> String {
    let flat = quote.split_whitespace().collect::<Vec<_>>().join(" ");
    if flat.chars().count() > 100 {
        format!("{}…", flat.chars().take(99).collect::<String>())
    } else {
        flat
    }
}

/// Full relative paths (with a `/`) mentioned anywhere in the text.
fn mentioned_paths(text: &str) -> Vec<String> {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| {
        Regex::new(&format!(
            r"[A-Za-z0-9_\-.]+(?:/[A-Za-z0-9_\-.]+)+\.(?:{CITABLE_EXTENSIONS})\b"
        ))
        .expect("mentioned-path regex compiles")
    });
    re.find_iter(text)
        .map(|m| m.as_str().trim_start_matches("./").to_string())
        .collect()
}

/// Whole-word occurrence of `word` in `line`.
fn contains_word(line: &str, word: &str) -> bool {
    let mut from = 0;
    while let Some(pos) = line[from..].find(word) {
        let at = from + pos;
        let before_ok = line[..at]
            .chars()
            .next_back()
            .is_none_or(|c| !is_ident_char(c));
        let after_ok = line[at + word.len()..]
            .chars()
            .next()
            .is_none_or(|c| !is_ident_char(c));
        if before_ok && after_ok {
            return true;
        }
        from = at + word.len();
    }
    false
}

/// Where `sym` actually lives: its definition line when one is recognisable
/// (`fn sym`, `struct sym`, `def sym`, `const sym`, ...), else its first
/// whole-word occurrence. 1-based.
pub(crate) fn locate_symbol(lines: &[String], sym: &str) -> Option<usize> {
    const DEF_KEYWORDS: &[&str] = &[
        "fn",
        "struct",
        "enum",
        "trait",
        "type",
        "const",
        "static",
        "mod",
        "class",
        "def",
        "func",
        "function",
        "interface",
        "let",
        "var",
        "macro_rules!",
    ];
    let is_definition = |line: &str| {
        let tokens: Vec<&str> = line
            .split(|c: char| c.is_whitespace() || c == '(' || c == '<' || c == ':' || c == '{')
            .filter(|t| !t.is_empty())
            .collect();
        tokens
            .windows(2)
            .any(|w| DEF_KEYWORDS.contains(&w[0]) && w[1] == sym)
    };
    lines
        .iter()
        .position(|l| contains_word(l, sym) && is_definition(l))
        .or_else(|| lines.iter().position(|l| contains_word(l, sym)))
        .map(|i| i + 1)
}

/// Whether a written path is a doc-like deliverable whose citations are
/// checked (REVIEW.md, notes.txt, ...).
pub(crate) fn is_deliverable_path(path: &str) -> bool {
    Path::new(path)
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|ext| {
            DELIVERABLE_EXTENSIONS
                .iter()
                .any(|d| d.eq_ignore_ascii_case(ext))
        })
}

/// The line (1-based) of `lines` that a citation's named content anchors
/// to: the line within the cited range (± [`LINE_TOLERANCE`]) carrying the
/// named symbol, nearest the cited start line (the cited line itself when it
/// carries it); for a quote-only citation, the cited start line when the
/// quote occurs in that window. `None` when nothing named anchors there (or
/// the range lies outside `lines`).
pub(crate) fn citation_anchor(lines: &[String], c: &Citation) -> Option<usize> {
    if c.start == 0 || c.end < c.start || c.end > lines.len() {
        return None;
    }
    let lo = c.start.saturating_sub(LINE_TOLERANCE).max(1);
    let hi = (c.end + LINE_TOLERANCE).min(lines.len());
    if let Some(quote) = c.quote.as_deref().and_then(QuotePattern::new) {
        return quote.nearest_matched_line(lines, lo, hi, c.start);
    }
    if let Some(sym) = &c.symbol {
        return (lo..=hi)
            .filter(|&n| contains_word(&lines[n - 1], sym))
            .min_by_key(|&n| (n.abs_diff(c.start), n));
    }
    None
}

/// For every line of `old` (0-based) that an edit left unchanged, its index
/// in `new`; `None` for lines the edit changed or deleted. Computed from a
/// line diff (Myers, bounded by a deadline: a diff cut short maps fewer
/// lines, never a wrong one).
pub(crate) fn unchanged_line_map(old: &[String], new: &[String]) -> Vec<Option<usize>> {
    let mut map = vec![None; old.len()];
    let deadline = std::time::Instant::now() + std::time::Duration::from_millis(250);
    for op in
        similar::capture_diff_slices_deadline(similar::Algorithm::Myers, old, new, Some(deadline))
    {
        if let similar::DiffOp::Equal {
            old_index,
            new_index,
            len,
        } = op
        {
            for k in 0..len {
                map[old_index + k] = Some(new_index + k);
            }
        }
    }
    map
}

/// Where a citation's cited range moved to after edits, or `None` when it
/// did not move (or cannot be mapped exactly).
///
/// `versions` are earlier contents of the cited file this task (oldest
/// first: each the file as it was right before an edit), `current` the file
/// now. A citation that anchors exactly on its cited line now is current.
/// Otherwise the newest earlier version where it anchored EXACTLY is the
/// one it was written against (a version where it only anchors within the
/// tolerance is used when none is exact); the anchor line is carried
/// through the diff from that version to `current`, and the citation moves
/// by the same offset. A cited line the edit itself changed or deleted
/// maps to nothing and is not reported (the completion gate still checks
/// it). A citation that anchors in no version was never right and is left
/// to the completion gate.
pub(crate) fn moved_citation_range(
    c: &Citation,
    versions: &[&[String]],
    current: &[String],
) -> Option<(usize, usize)> {
    if citation_anchor(current, c) == Some(c.start) {
        return None;
    }
    let exact = versions.iter().rev().find_map(|v| {
        citation_anchor(v, c)
            .filter(|&a| a == c.start)
            .map(|a| (v, a))
    });
    let (version, anchor) = exact.or_else(|| {
        versions
            .iter()
            .rev()
            .find_map(|v| citation_anchor(v, c).map(|a| (v, a)))
    })?;
    let moved_to = unchanged_line_map(version, current)
        .get(anchor - 1)
        .copied()
        .flatten()?
        + 1;
    if moved_to == anchor {
        return None;
    }
    let delta = moved_to as isize - anchor as isize;
    let start = usize::try_from(c.start as isize + delta).ok()?;
    let end = usize::try_from(c.end as isize + delta).ok()?;
    (start >= 1 && end <= current.len()).then_some((start, end))
}

/// A citation in a file the agent wrote whose cited lines an edit moved.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct MovedCitation {
    /// The written file carrying the citation (`docs/NOTES.md`).
    pub source: String,
    pub citation: Citation,
    /// The cited file, workspace-relative.
    pub file: String,
    pub new_start: usize,
    pub new_end: usize,
}

impl MovedCitation {
    /// "docs/NOTES.md cites src/a.rs:96 `name` — now at :100 after your edit"
    pub(crate) fn describe(&self) -> String {
        let c = &self.citation;
        let what = match (&c.symbol, &c.quote) {
            (Some(sym), _) => format!(" `{sym}`"),
            (None, Some(quote)) => format!(" `{}`", quote_display(quote)),
            (None, None) => String::new(),
        };
        let (old, new) = if c.start == c.end {
            (format!("{}", c.start), format!(":{}", self.new_start))
        } else {
            (
                format!("{}-{}", c.start, c.end),
                format!(":{}-{}", self.new_start, self.new_end),
            )
        };
        format!(
            "{} cites {}:{old}{what} — now at {new} after your edit",
            self.source, self.file
        )
    }
}

impl CitationResolver {
    /// The lines of the file a citation names, with its canonical path and
    /// workspace-relative display, under the same confinement as a check.
    /// `None` when the path is missing, ambiguous, refused or unreadable.
    /// `context` is the text the citation came from (full paths named there
    /// disambiguate a bare file name, as in [`Self::verify_text`]).
    pub(crate) fn cited_file(
        &mut self,
        context: &str,
        cited: &str,
    ) -> Option<(PathBuf, String, Vec<String>)> {
        self.mentioned = mentioned_paths(context);
        let Resolution::Found(path) = self.resolve(cited) else {
            return None;
        };
        let file = self.relative_display(&path);
        let lines = match self.lines(&path) {
            Loaded::Lines(lines) => lines.clone(),
            Loaded::Refused | Loaded::Unreadable => return None,
        };
        let canonical = std::fs::canonicalize(&path).unwrap_or(path);
        Some((canonical, file, lines))
    }
}

/// The directive fed back to the model for one correction round.
pub(crate) fn correction_directive(report: &CitationReport, round: usize) -> String {
    let listed: Vec<String> = report
        .problems()
        .take(MAX_LISTED_PROBLEMS)
        .map(|p| format!("- {}", p.describe()))
        .collect();
    let more = report.problem_count().saturating_sub(listed.len());
    let more_note = if more > 0 {
        format!("\n- ... and {more} more")
    } else {
        String::new()
    };
    format!(
        "CITATION CHECK — completion blocked (correction round {round} of \
         {CITATION_GATE_REJECTION_BOUND}). {} of {} citations do not match the files in the \
         workspace:\n{}{more_note}\n\
         Fix each citation (re-read the file if you are unsure of the line: ranged reads \
         return numbered lines (N<TAB>code; the number is metadata, not file content) — take \
         the number from a ranged read, or pass line_numbers: true; do not count lines) or remove it, and \
         remove any claim that rested only on it; then give your final answer again. \
         Do not add citations you have not checked.",
        report.problem_count(),
        report.total,
        listed.join("\n")
    )
}

/// The directive fed back when a written review/report deliverable cites
/// nothing (see `ungrounded_deliverable` in `Agent::citation_gate`).
pub(crate) fn ungrounded_deliverable_directive(round: usize) -> String {
    format!(
        "CITATION CHECK — completion blocked (correction round {round} of \
         {CITATION_GATE_REJECTION_BOUND}). The review deliverable you wrote contains no \
         `path:line` citations, so none of its findings is grounded in a workspace file. \
         Add a precise `path:line` citation to each finding, taken from files you read \
         (ranged reads return numbered lines), and remove findings you cannot ground; then \
         give your final answer again. Do not add citations you have not checked."
    )
}

/// Per-task state of the citation completion gate.
#[derive(Debug, Default)]
pub(crate) struct CitationGateState {
    /// Correction rounds already fed back (bounded).
    pub rejections: usize,
    /// Loop step of the latest rejection: repeat gate calls within one turn
    /// return the same directive without spending another round.
    pub last_rejected_step: Option<usize>,
    /// (step, content hash) of the last evaluation and its result — gate
    /// probes run several times per turn; the files are read once.
    pub last_eval: Option<((usize, u64), Option<String>)>,
    /// Outcome of the latest evaluation, read by the summary/banner/JSON.
    pub status: Option<GroundingStatus>,
    /// The latest answer the gate rejected, with its grounding outcome and
    /// the mutation sequence it was judged at; cleared when a later answer
    /// is accepted. The deadline path accepts it
    /// when a correction round can no longer fit, and the timeout partial
    /// carries it (see [`super::deadline`]).
    pub rejected_draft: Option<RejectedDraft>,
}

/// An answer the citation gate rejected (see [`CitationGateState`]).
#[derive(Debug, Clone)]
pub(crate) struct RejectedDraft {
    /// The answer text as judged (think blocks stripped).
    pub text: String,
    /// Grounding outcome of that evaluation.
    pub status: GroundingStatus,
    /// `Agent::mutation_sequence` at the rejection: a draft judged before
    /// later edits no longer describes the tree and is never accepted.
    pub mutation_sequence: usize,
}

impl super::Agent {
    /// The answer text the completion gate is judging: the latest assistant
    /// message (pushed to history before any gate probe runs), falling back
    /// to `last_assistant_response`.
    pub(super) fn citation_candidate_answer(&self) -> String {
        let latest = self
            .messages
            .iter()
            .rev()
            .find(|m| m.role == "assistant")
            .map(|m| super::recovery::strip_think_blocks(&m.content.text_all()))
            .unwrap_or_default();
        if latest.trim().is_empty() {
            self.last_assistant_response.clone()
        } else {
            latest
        }
    }

    /// Doc-like files this task wrote (REVIEW.md, ...), deduplicated, in
    /// write order.
    pub(super) fn written_deliverables(&self) -> Vec<String> {
        let Some(cp) = self.current_checkpoint.as_ref() else {
            return Vec::new();
        };
        let mut out: Vec<String> = Vec::new();
        for call in cp.tool_calls.iter().filter(|c| c.success) {
            // Same write-tool set and path extraction as every other write
            // consumer (patch_apply embeds its targets in the diff).
            if !super::tool_dispatch::helpers::tool_call_writes_file(&call.tool_name) {
                continue;
            }
            let Ok(args) = serde_json::from_str::<serde_json::Value>(&call.arguments) else {
                continue;
            };
            let paths: Vec<String> =
                super::tool_dispatch::helpers::written_paths_for_tool_call(&call.tool_name, &args)
                    .into_iter()
                    .map(|p| p.to_string_lossy().into_owned())
                    .collect();
            for p in paths {
                if is_deliverable_path(&p) && !out.contains(&p) {
                    out.push(p);
                }
            }
        }
        out
    }

    /// Deterministic citation gate (no model call). Runs for read-only /
    /// review / report tasks and for any final answer or written deliverable
    /// that contains citations. Wrong citations are fed back for at most
    /// [`CITATION_GATE_REJECTION_BOUND`] correction rounds; after that the
    /// gate steps aside and the run completes with the unverified count
    /// recorded (summary, banner, stream-json, JSON result).
    pub(super) fn citation_gate(&self, is_read_only: bool) -> Option<String> {
        let root = self.tools.workspace_root().path();
        let answer = self.citation_candidate_answer();
        // Deliverable paths come from the model's tool arguments: read them
        // under the same workspace + file-tool policy confinement as the
        // citations themselves (a file written then swapped for a symlink
        // is skipped, never followed).
        // Findings the shard reader verified credit the answer's plain
        // citations of the same lines (never without that evidence).
        let mut resolver = CitationResolver::with_policy(&root, &self.config.safety)
            .with_shard_evidence(self.review_shard_evidence());
        let mut deliverables: Vec<(String, String)> = Vec::new();
        let mut unreadable_deliverables: Vec<String> = Vec::new();
        for p in self.written_deliverables() {
            match resolver.read_deliverable(&p) {
                DeliverableRead::Content(text) => deliverables.push((p, text)),
                DeliverableRead::Absent => {}
                DeliverableRead::Unreadable => unreadable_deliverables.push(p),
            }
        }

        let step = self.loop_control.current_step();
        let key = {
            use std::hash::{Hash, Hasher};
            let mut h = std::collections::hash_map::DefaultHasher::new();
            answer.hash(&mut h);
            deliverables.hash(&mut h);
            unreadable_deliverables.hash(&mut h);
            (step, h.finish())
        };
        let mut state = self.citation_gate.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((prev, result)) = &state.last_eval {
            if *prev == key {
                return result.clone();
            }
        }

        let mut report = resolver.verify_text(&answer, ANSWER_SOURCE);
        report.unreadable_deliverables = unreadable_deliverables;
        let mut checked_files = Vec::new();
        for (path, text) in &deliverables {
            let file_report = resolver.verify_text(text, path);
            if file_report.total > 0 || file_report.truncated_citations > 0 {
                checked_files.push(path.clone());
            }
            report.merge(file_report);
        }

        let task = self.task_context_for_classification();
        let citations_requested = super::task_policy::task_requests_citations(task);
        // Held to the report standard only when the task is a report about
        // this workspace's code (see `GroundingStatus::code_report`).
        let code_report = is_read_only
            && (report.total > 0 || super::task_policy::task_is_code_review(task) || {
                let project_name = root
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or_default();
                super::task_policy::task_references_project_code(task, project_name)
            });
        // A written review/report deliverable (REVIEW.md, …) that cites
        // nothing, on a task that asked for citations or is a report about
        // this workspace's code: nothing in it is grounded in a file. It gets
        // the same bounded correction rounds as wrong citations (then the
        // run completes with the ⚠️ "none checkable" status, rule 3).
        let ungrounded_deliverable =
            report.total == 0 && !deliverables.is_empty() && (citations_requested || code_report);

        if report.total == 0
            && report.truncated_citations == 0
            && report.unreadable_deliverables.is_empty()
            && !is_read_only
            && !ungrounded_deliverable
        {
            // Nothing cited and not a review/report task: nothing to say.
            // This answer supersedes any draft rejected earlier.
            state.rejected_draft = None;
            state.status = None;
            state.last_eval = Some((key, None));
            return None;
        }

        let problems = report.problem_count();
        let blocking = problems > 0 || ungrounded_deliverable;
        // What is wrong, for the directive and the marker line.
        let directive = |round: usize| {
            if ungrounded_deliverable {
                ungrounded_deliverable_directive(round)
            } else {
                correction_directive(&report, round)
            }
        };
        let what = if ungrounded_deliverable {
            "0 citations in the review deliverable".to_string()
        } else {
            format!("{problems} of {} wrong", report.total)
        };
        // Limit step-aside: inside the deadline or budget reserve (or when
        // one more turn no longer fits), a correction round would end in a
        // TIMEOUT / BUDGET_EXHAUSTED with no answer at all. Accept this draft
        // with the wrong count and the "citations not corrected: deadline" /
        // "…: budget" note instead (rule 3).
        let limit_step_aside = if blocking && state.last_rejected_step != Some(step) {
            self.completion_gate_step_aside()
        } else {
            None
        };
        let (result, marker) = if !blocking {
            (None, None)
        } else if state.last_rejected_step == Some(step) {
            // Same turn, re-evaluated content: same round, no new spend.
            (Some(directive(state.rejections)), None)
        } else if let Some(why) = &limit_step_aside {
            tracing::warn!(
                "citation check: {what}, but a correction round no longer fits ({why}) — \
                 accepting the draft with the count reported"
            );
            (
                None,
                Some(format!(
                    "{what} — {} ({}); completing with this warning",
                    super::deadline::citations_not_corrected_note(why.cause),
                    why.detail
                )),
            )
        } else if state.rejections < CITATION_GATE_REJECTION_BOUND {
            state.rejections += 1;
            state.last_rejected_step = Some(step);
            let round = state.rejections;
            (
                Some(directive(round)),
                Some(format!(
                    "{what} — correction round {round}/{CITATION_GATE_REJECTION_BOUND}"
                )),
            )
        } else {
            tracing::warn!(
                "citation check: {what} still after {} correction round(s) — stepping aside; \
                 the run completes with the count reported",
                state.rejections
            );
            (
                None,
                Some(format!(
                    "{what} still after {} correction round(s) — completing with this warning",
                    state.rejections
                )),
            )
        };
        let mut status = GroundingStatus::from_report(&report, state.rejections, checked_files);
        status.citations_requested = citations_requested;
        status.code_report = code_report;
        status.not_corrected = limit_step_aside
            .as_ref()
            .map(|w| w.cause.note_word().to_string());
        // The kept draft is always the LATEST judged answer: a rejection
        // replaces it, and an accepted answer (clean, or accepted with the
        // count reported) retires it — otherwise the limit path and the
        // timeout partial delivered a stale rejected v1 over an accepted v2.
        state.rejected_draft = result.is_some().then(|| RejectedDraft {
            text: answer.clone(),
            status: status.clone(),
            mutation_sequence: self.mutation_sequence,
        });
        // Counts come from the status, never a literal: a same-step
        // re-evaluation of a still-wrong answer has no round marker and used
        // to report "0 wrong" next to "N wrong" (0.8.2 live validation D13).
        let marker = marker.unwrap_or_else(|| status.counts_line());
        state.status = Some(status.clone());
        state.last_eval = Some((key, result.clone()));
        drop(state);

        if status.marker_is_informative() {
            crate::output::citation_check(&marker);
        }
        self.emit_progress(super::progress::ProgressEvent::TurnDecision {
            decision: "citation_check".to_string(),
            detail: format!("{} — {}", status.grounding_line(), marker),
        });
        result
    }

    /// Grounding outcome of the latest citation check this task, if any.
    pub fn grounding_status(&self) -> Option<GroundingStatus> {
        self.citation_gate
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .status
            .clone()
    }

    /// Reset the citation gate for a new task.
    pub(super) fn reset_citation_gate(&self) {
        *self.citation_gate.lock().unwrap_or_else(|e| e.into_inner()) =
            CitationGateState::default();
    }
}

#[cfg(test)]
#[path = "../../tests/unit/agent/citation_check/citation_check_test.rs"]
mod tests;

#[cfg(test)]
mod quote_word_boundary_tests {
    use super::*;

    #[test]
    fn quote_pattern_requires_identifier_word_boundaries() {
        let lines = vec![
            "pub fn foobar(x: usize, n_total: usize) -> usize {".to_string(),
            "    return x / n_total;".to_string(),
            "}".to_string(),
            "pub fn foo(x: usize, n: usize) -> usize {".to_string(),
            "    return x / n;".to_string(),
            "}".to_string(),
        ];

        let q_ratio = QuotePattern::new("return x / n").expect("pattern");
        assert!(!q_ratio.at_range(&lines, 2, 2));
        assert!(q_ratio.at_range(&lines, 5, 5));

        let q_fn = QuotePattern::new("fn foo").expect("pattern");
        assert!(!q_fn.at_range(&lines, 1, 1));
        assert!(q_fn.at_range(&lines, 4, 4));
    }

    #[test]
    fn single_line_quote_never_glues_tokens_across_newline_and_at_range_requires_all_matched_lines()
    {
        let split_return = vec!["return".to_string(), "x".to_string()];
        let q_return = QuotePattern::new("return x").expect("pattern");
        assert!(
            !q_return.at_range(&split_return, 1, 1),
            "single-line `return x` must not verify across `return\\nx` at line 1"
        );
        assert!(
            !q_return.at_range(&split_return, 1, 2),
            "single-line `return x` must not match synthetic space across newline even over 1..=2"
        );

        let split_expr = vec!["foo()".to_string(), "+ bar()".to_string()];
        let q_expr = QuotePattern::new("foo() + bar()").expect("pattern");
        assert!(!q_expr.at_range(&split_expr, 1, 1));
        assert!(!q_expr.at_range(&split_expr, 1, 2));

        let multi_frag_lines = vec![
            "insertions.append(upper_dict)".to_string(),
            "// gap".to_string(),
            "char_list.insert(0, upper_dict)".to_string(),
        ];
        let q_wildcard =
            QuotePattern::new("insertions.append(upper_dict) .. char_list.insert(0, upper_dict)")
                .expect("wildcard pattern");
        assert!(
            !q_wildcard.at_range(&multi_frag_lines, 1, 1),
            "at_range must require EVERY matched line of the quote occurrence to lie in lo..=hi"
        );
        assert!(!q_wildcard.at_range(&multi_frag_lines, 3, 3));
        assert!(q_wildcard.at_range(&multi_frag_lines, 1, 3));
    }
}
