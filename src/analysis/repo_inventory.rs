//! Deterministic repository inventory for reviews (no model call).
//!
//! A review that reads two files and answers is not a review (live, 0.9.3:
//! "can you review the selfware core" ended after `directory_tree` + one
//! more call, accepted as done). Before a review can claim anything, the run
//! has to know what the repository contains and what "all relevant files"
//! means. This module answers that from the files alone:
//!
//! - totals and a per-language breakdown (files, lines, bytes);
//! - the largest code files;
//! - the most central files, by **import in-degree**: the number of distinct
//!   files whose import statements resolve to the file (Rust `use` paths via
//!   the evolve graph's parser, Python `import`/`from`, relative JS/TS
//!   specifiers, Go package imports inside the module);
//! - entry points (`src/main.rs`, `src/lib.rs`, `src/bin/*`, `__main__.py`,
//!   `package.json` `main`/`bin`, `cmd/*/main.go`, …);
//! - a review scope mapped from the task text, and a reading plan over it:
//!   entry points → most central hubs → every remaining relevant file.
//!
//! Discovery reuses the evolve graph's walker policy
//! ([`crate::evolve::graph`]: build output, dependency, cache and VCS
//! directories pruned, credential files skipped, the same test/example
//! partition) and is gitignore-aware through `git ls-files` when the root is
//! inside a git work tree. Binary files are counted by size only.

use crate::safety::git_exec::{GitScope, SanitizedGitExt};
use anyhow::Result;
use regex::Regex;
use serde::Serialize;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Component, Path};
use std::sync::LazyLock;

use crate::evolve::graph::{
    classify_repository_paths, is_tooling_module_path, repository_file_census_walk, rust_use_paths,
    RepositoryFileClass, MAX_SOURCE_BYTES,
};

/// What "most central" means, verbatim in every rendering.
pub const CENTRALITY_METRIC: &str =
    "import in-degree = distinct production files whose imports resolve to this file";

/// Entries shown in the "largest" and "most central" lists.
pub const TOP_N: usize = 10;

/// Files above this size are counted by bytes only (never opened in full,
/// never code for the review): generated dumps and data blobs. The evolve
/// graph's test partition, which re-reads the Rust files by path, keeps to
/// the same limit.
const MAX_TEXT_BYTES: u64 = MAX_SOURCE_BYTES;

/// Bytes sniffed for a NUL to call a file binary.
const BINARY_SNIFF_BYTES: usize = 8 * 1024;

/// Maximum stdout/stderr bytes captured per `git ls-files` subprocess invocation
/// before failing closed and marking discovery incomplete/truncated.
const MAX_GIT_LS_FILES_OUTPUT_BYTES: usize = crate::tools::process_guard::MAX_GROUPED_OUTPUT_BYTES;

/// How a file takes part in a review.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum FileRole {
    Production,
    Test,
    Example,
    /// Machine-generated (`@generated`, `DO NOT EDIT`, `*.pb.go`, `*.min.js`, …).
    Generated,
}

/// Whether `.gitignore` rules were applied to the walk.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum GitignoreStatus {
    /// `git ls-files --cached --others --exclude-standard` filtered the walk.
    Applied,
    /// `.gitignore` was not probed because discovery refused a private root.
    NotProbed,
    /// The root is not inside a git work tree: only the built-in pruning ran.
    NotAGitRepository,
    /// Running `git ls-files` failed (missing `git`, `safe.directory` refusal,
    /// corrupt index, etc.): `.gitignore` could not be applied.
    GitCommandFailed(String),
}

fn is_false(v: &bool) -> bool {
    !*v
}

/// One text or binary file of the inventory.
#[derive(Debug, Clone, Serialize)]
pub struct InventoryFile {
    /// Repository-relative, `/`-separated.
    pub path: String,
    pub language: &'static str,
    /// Source code in a programming language (not docs, config or data).
    pub code: bool,
    pub role: FileRole,
    /// `str::lines().count()` of valid UTF-8 content — the same count
    /// `file_read` reports as `total_lines`. 0 for binary / invalid-UTF-8 / oversized files.
    pub lines: usize,
    pub bytes: u64,
    pub binary: bool,
    /// True when the file lacked a NUL binary header in the sniff window but
    /// contained invalid UTF-8 bytes (never lossy-decoded or fed to imports).
    #[serde(default, skip_serializing_if = "is_false")]
    pub invalid_utf8: bool,
    /// Distinct files importing this one (see [`CENTRALITY_METRIC`]).
    pub in_degree: usize,
    pub entry_point: bool,
    /// A code file whose text could not be read (why: "read failed: …",
    /// "invalid UTF-8", "over 4 MB"). It is not counted as code — its lines are
    /// unknown — but it is never silently dropped: the inventory, the review
    /// plan and the coverage line name it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unreadable: Option<String>,
}

/// Non-file or non-code completeness counters and omitted/refused discovery
/// lists attached to an inventory without altering `RepoInventory` struct
/// literals used by external callers.
#[derive(Debug, Clone, Default)]
pub(crate) struct InventoryCompleteness {
    pub walk_errors: usize,
    pub skipped_symlinks: usize,
    pub private_root_refused: bool,
    pub invalid_utf8_paths: Vec<String>,
    pub refused_files: Vec<String>,
}

/// Files / lines / bytes.
#[derive(Debug, Clone, Default, Serialize)]
pub struct Totals {
    pub files: usize,
    pub lines: usize,
    pub bytes: u64,
    #[serde(skip)]
    pub(crate) completeness: InventoryCompleteness,
}

impl PartialEq for Totals {
    fn eq(&self, other: &Self) -> bool {
        self.files == other.files && self.lines == other.lines && self.bytes == other.bytes
    }
}

impl Eq for Totals {}

impl Totals {
    fn add(&mut self, file: &InventoryFile) {
        self.files += 1;
        self.lines += file.lines;
        self.bytes += file.bytes;
    }
}

/// Per-language totals.
#[derive(Debug, Clone, Serialize)]
pub struct LanguageStats {
    pub language: String,
    pub code: bool,
    pub files: usize,
    pub lines: usize,
    pub bytes: u64,
}

/// A file named in a top-N list.
#[derive(Debug, Clone, Serialize)]
pub struct FileRef {
    pub path: String,
    pub lines: usize,
    pub bytes: u64,
    pub in_degree: usize,
    pub role: FileRole,
}

/// The deterministic inventory of one repository.
#[derive(Debug, Clone)]
pub struct RepoInventory {
    pub root: String,
    pub gitignore: GitignoreStatus,
    pub totals: Totals,
    /// Of `totals`: binary files (counted by bytes, never read).
    pub binary_files: usize,
    /// Code files that could not be read, as `path (why)`: excluded from
    /// every count of code, and named.
    pub unreadable: Vec<String>,
    /// Code files of every role (production, tests, examples, generated).
    pub code: Totals,
    pub languages: Vec<LanguageStats>,
    pub largest_code_files: Vec<FileRef>,
    pub centrality_metric: &'static str,
    /// Distinct (importer, imported) file pairs the graph resolved.
    pub import_edges: usize,
    pub most_central: Vec<FileRef>,
    pub entry_points: Vec<String>,
    pub files: Vec<InventoryFile>,
}

impl Serialize for RepoInventory {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;

        let invalid_utf8 = self.invalid_utf8();
        let invalid_utf8_paths = self.invalid_utf8_paths();
        let refused_files = self.refused_files();
        let skipped_symlinks = self.skipped_symlinks();
        let field_count = 18
            + usize::from(!self.unreadable.is_empty())
            + usize::from(!invalid_utf8.is_empty())
            + usize::from(!invalid_utf8_paths.is_empty())
            + usize::from(!refused_files.is_empty())
            + usize::from(skipped_symlinks > 0);
        let mut state = serializer.serialize_struct("RepoInventory", field_count)?;
        state.serialize_field("root", &self.root)?;
        state.serialize_field("gitignore", &self.gitignore)?;
        state.serialize_field("walk_errors", &self.walk_errors())?;
        if skipped_symlinks > 0 {
            state.serialize_field("skipped_symlinks", &skipped_symlinks)?;
        }
        state.serialize_field("private_root_refused", &self.private_root_refused())?;
        state.serialize_field("totals", &self.totals)?;
        state.serialize_field("binary_files", &self.binary_files)?;
        if !self.unreadable.is_empty() {
            state.serialize_field("unreadable", &self.unreadable)?;
        }
        if !refused_files.is_empty() {
            state.serialize_field("refused_files", refused_files)?;
        }
        if !invalid_utf8.is_empty() {
            state.serialize_field("invalid_utf8", &invalid_utf8)?;
        }
        if !invalid_utf8_paths.is_empty() {
            state.serialize_field("invalid_utf8_paths", invalid_utf8_paths)?;
        }
        state.serialize_field("code", &self.code)?;
        state.serialize_field("languages", &self.languages)?;
        state.serialize_field("largest_code_files", &self.largest_code_files)?;
        state.serialize_field("largest_code_files_total", &self.largest_code_files_total())?;
        state.serialize_field(
            "largest_code_files_truncated",
            &self.largest_code_files_truncated(),
        )?;
        state.serialize_field("centrality_metric", &self.centrality_metric)?;
        state.serialize_field("import_edges", &self.import_edges)?;
        state.serialize_field("most_central", &self.most_central)?;
        state.serialize_field("most_central_total", &self.most_central_total())?;
        state.serialize_field("most_central_truncated", &self.most_central_truncated())?;
        state.serialize_field("entry_points", &self.entry_points)?;
        state.serialize_field("truncated", &self.truncated())?;
        state.end()
    }
}

/// What a review covers, mapped from the task text.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ReviewScope {
    /// Human label ("whole repository", "src/agent", "core: …").
    pub label: String,
    /// Path prefixes (repository-relative) the scope is limited to; empty
    /// means the whole repository.
    pub prefixes: Vec<String>,
    /// The "core" mapping: production code under `src/` minus selfware's
    /// tooling modules (the evolve graph's Code layer).
    pub core: bool,
    pub include_tests: bool,
    pub include_examples: bool,
    /// Paths / named parts the task gave that match nothing in the
    /// inventory. Never silently dropped: the label names them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unresolved: Vec<String>,
}

impl ReviewScope {
    /// The whole repository, production code only.
    pub fn whole_repository() -> Self {
        Self {
            label: "whole repository".to_string(),
            prefixes: Vec::new(),
            core: false,
            include_tests: false,
            include_examples: false,
            unresolved: Vec::new(),
        }
    }

    fn contains(&self, file: &InventoryFile) -> bool {
        file.code && !file.binary && self.covers(file)
    }

    /// Whether `file` falls in this scope by role and path, whether or not
    /// it could be read.
    fn covers(&self, file: &InventoryFile) -> bool {
        let role_ok = match file.role {
            FileRole::Production => true,
            FileRole::Test => self.include_tests,
            FileRole::Example => self.include_examples,
            FileRole::Generated => false,
        };
        if file.binary || !role_ok {
            return false;
        }
        if self.core && !is_core_path(&file.path) {
            return false;
        }
        self.prefixes.is_empty()
            || self
                .prefixes
                .iter()
                .any(|p| file.path == *p || file.path.starts_with(&format!("{p}/")))
    }
}

/// Why a file sits where it does in the reading plan.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PlanReason {
    EntryPoint,
    Hub,
    Remaining,
}

/// One file of the reading plan.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PlanEntry {
    pub path: String,
    pub lines: usize,
    pub in_degree: usize,
    pub reason: PlanReason,
}

/// Scope + ordered plan over the relevant files.
#[derive(Debug, Clone, Serialize)]
pub struct ReviewPlan {
    pub scope: ReviewScope,
    pub relevant: Totals,
    pub plan: Vec<PlanEntry>,
    /// In-scope code files that could not be read (`path (why)`): not in
    /// the plan or its line count, and reported as such.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub unreadable: Vec<String>,
}

impl ReviewPlan {
    /// Discovery omissions (dropped symlinks, pruned private directories, walk
    /// errors, refused private root, hard links, gitlinks, invalid UTF-8 paths,
    /// git failures, and non-code discovery refusals) carried on this plan,
    /// excluding display-only top-N list cuts (`largest_code_files_truncated`).
    pub fn discovery_omissions(&self) -> &[String] {
        &self.relevant.completeness.refused_files
    }

    /// True when repository discovery dropped or refused paths so coverage
    /// over `self.plan` cannot represent complete repository coverage.
    pub fn discovery_incomplete(&self) -> bool {
        !self.discovery_omissions().is_empty()
    }
}

// ---------------------------------------------------------------------------
// Scan
// ---------------------------------------------------------------------------

impl RepoInventory {
    /// Total non-generated code files eligible for `largest_code_files` before the `TOP_N` cap.
    pub fn largest_code_files_total(&self) -> usize {
        self.files
            .iter()
            .filter(|f| f.code && f.role != FileRole::Generated)
            .count()
            .max(self.largest_code_files.len())
    }

    /// True when `largest_code_files` omitted additional eligible code files past `TOP_N`.
    pub fn largest_code_files_truncated(&self) -> bool {
        self.largest_code_files_total() > self.largest_code_files.len()
    }

    /// Total production code files with `in_degree > 0` eligible for `most_central` before `TOP_N`.
    pub fn most_central_total(&self) -> usize {
        self.files
            .iter()
            .filter(|f| f.code && f.role == FileRole::Production && f.in_degree > 0)
            .count()
            .max(self.most_central.len())
    }

    /// True when `most_central` omitted additional central production files past `TOP_N`.
    pub fn most_central_truncated(&self) -> bool {
        self.most_central_total() > self.most_central.len()
    }

    /// Relative paths of non-binary files whose bytes were not valid UTF-8.
    pub fn invalid_utf8(&self) -> Vec<String> {
        self.files
            .iter()
            .filter(|f| f.invalid_utf8)
            .map(|f| f.path.clone())
            .collect()
    }

    /// Number of directory-walk errors encountered during census discovery.
    pub fn walk_errors(&self) -> usize {
        self.totals.completeness.walk_errors
    }

    /// Number of symlink files or unfollowed symlink directories skipped during census discovery.
    pub fn skipped_symlinks(&self) -> usize {
        self.totals.completeness.skipped_symlinks
    }

    /// True when the scan root itself was refused as private discovery state.
    pub fn private_root_refused(&self) -> bool {
        self.totals.completeness.private_root_refused
    }

    /// Escaped representations of non-UTF-8 paths encountered in `git ls-files -z`
    /// or during filesystem traversal (never published as `U+FFFD` paths).
    pub fn invalid_utf8_paths(&self) -> &[String] {
        &self.totals.completeness.invalid_utf8_paths
    }

    /// Every broad-discovery file refusal or read/oversize/UTF-8 error across
    /// both code and non-code files (`Cargo.toml`, `Makefile`, manifests, etc.).
    pub fn refused_files(&self) -> &[String] {
        &self.totals.completeness.refused_files
    }

    /// Discovery-level omissions that prevent claiming complete repository
    /// discovery (refused private root, directory walk errors, git command
    /// failure, invalid UTF-8 paths, skipped symlinks, pruned private dirs,
    /// hard links, gitlinks, and non-code file refusals not already tracked in
    /// `plan_unreadable`), excluding display-only top-N list cuts
    /// (`largest_code_files_truncated`, `most_central_truncated`).
    pub fn discovery_omissions_for_plan(&self, plan_unreadable: &[String]) -> Vec<String> {
        let mut omissions = Vec::new();
        if self.private_root_refused() || matches!(self.gitignore, GitignoreStatus::NotProbed) {
            omissions.push("private discovery root refused".to_string());
        }
        if self.walk_errors() > 0 {
            omissions.push(format!("{} directory walk error(s)", self.walk_errors()));
        }
        if let GitignoreStatus::GitCommandFailed(reason) = &self.gitignore {
            omissions.push(format!("git ls-files failed ({reason})"));
        }
        for bad in self.invalid_utf8_paths() {
            omissions.push(format!("{bad} (invalid UTF-8 path)"));
        }
        let mut saw_symlink_refusal = false;
        for item in self.refused_files() {
            if item.ends_with(" (symlink refused)") {
                saw_symlink_refusal = true;
            }
            let is_discovery_structural_refusal = item.ends_with(" (symlink refused)")
                || item.ends_with(" (private discovery directory pruned)")
                || item.ends_with(" (nested git repository / gitlink omitted)")
                || item.ends_with(" (hard link refused)")
                || item.ends_with(" (hard link refused))");
            if is_discovery_structural_refusal || !plan_unreadable.contains(item) {
                omissions.push(item.clone());
            }
        }
        if self.skipped_symlinks() > 0 && !saw_symlink_refusal {
            omissions.push(format!("{} symlink(s) skipped", self.skipped_symlinks()));
        }
        omissions
    }

    /// Repository-wide discovery omissions (see [`Self::discovery_omissions_for_plan`]).
    pub fn discovery_omissions(&self) -> Vec<String> {
        self.discovery_omissions_for_plan(&self.unreadable)
    }

    /// True when a top-N ranked list was cut or any walk/root/path/file/git
    /// failure made the inventory incomplete.
    pub fn truncated(&self) -> bool {
        self.largest_code_files_truncated()
            || self.most_central_truncated()
            || !self.unreadable.is_empty()
            || !self.refused_files().is_empty()
            || !self.invalid_utf8_paths().is_empty()
            || self.walk_errors() > 0
            || self.skipped_symlinks() > 0
            || self.private_root_refused()
            || self.files.iter().any(|f| f.invalid_utf8)
            || matches!(
                self.gitignore,
                GitignoreStatus::GitCommandFailed(_) | GitignoreStatus::NotProbed
            )
    }

    /// Walk `root` and build the inventory. Deterministic: same tree, same
    /// output (paths sorted, ties broken by path).
    pub fn scan(root: &Path) -> Result<Self> {
        Self::scan_with_git_output_cap(root, MAX_GIT_LS_FILES_OUTPUT_BYTES)
    }

    pub(crate) fn scan_with_git_output_cap(
        root: &Path,
        max_git_output_bytes: usize,
    ) -> Result<Self> {
        let caller_private =
            crate::safety::source_context::path_contains_private_discovery_state(root);
        let root = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
        let census = repository_file_census_walk(&root)?;
        let private_root_refused = caller_private || census.private_root_refused;
        let walk_errors = census.walk_errors;
        let mut skipped_symlinks = census.skipped_symlinks;
        let mut symlink_paths = census.symlink_paths;
        let mut unsafe_private_paths = census.unsafe_private_paths;
        let pruned_private_dirs = census.pruned_private_dirs;
        let mut omitted_nested_trees: std::collections::BTreeSet<String> =
            census.omitted_nested_git_roots.into_iter().collect();
        let mut paths = census.paths;
        let mut invalid_utf8_paths_set = std::collections::BTreeSet::new();

        let mut gitignored_refusals: Vec<String> = Vec::new();
        let gitignore = if private_root_refused {
            paths.clear();
            symlink_paths.clear();
            unsafe_private_paths.clear();
            omitted_nested_trees.clear();
            skipped_symlinks = 0;
            GitignoreStatus::NotProbed
        } else {
            match probe_git_visible_files_detailed_with_program_capped(
                &root,
                "git",
                max_git_output_bytes,
            ) {
                GitVisibleDetailedProbe::Visible {
                    files: visible,
                    invalid_utf8_paths: git_invalid,
                    omitted_nested_roots,
                } => {
                    for bad in git_invalid {
                        invalid_utf8_paths_set.insert(bad);
                    }
                    omitted_nested_trees.extend(omitted_nested_roots);
                    paths.retain(|p| match p.strip_prefix(&root) {
                        Ok(rel) => match strict_slash_path(rel) {
                            Ok(slashed) => {
                                if visible.contains(&slashed) {
                                    true
                                } else {
                                    if let Err(error) =
                                        crate::safety::source_context::open_broad_discovery_regular(
                                            p,
                                        )
                                    {
                                        let msg = error.to_string();
                                        #[cfg(unix)]
                                        let multi_link = {
                                            use std::os::unix::fs::MetadataExt;
                                            std::fs::symlink_metadata(p)
                                                .is_ok_and(|m| m.is_file() && m.nlink() != 1)
                                        };
                                        #[cfg(not(unix))]
                                        let multi_link = false;
                                        if msg.contains("multiple hard links")
                                            || multi_link
                                            || (error.kind()
                                                == std::io::ErrorKind::PermissionDenied
                                                && error.raw_os_error().is_none())
                                        {
                                            let why = if msg.contains("multiple hard links")
                                                || multi_link
                                            {
                                                format!(
                                                    "read failed: {} (hard link refused)",
                                                    error.kind()
                                                )
                                            } else {
                                                format!("read failed: {}", error.kind())
                                            };
                                            gitignored_refusals.push(format!("{slashed} ({why})"));
                                        }
                                    }
                                    false
                                }
                            }
                            Err(escaped) => {
                                invalid_utf8_paths_set.insert(escaped);
                                false
                            }
                        },
                        Err(_) => false,
                    });
                    skipped_symlinks = symlink_paths.len();
                    GitignoreStatus::Applied
                }
                GitVisibleDetailedProbe::NotAGitRepository => GitignoreStatus::NotAGitRepository,
                GitVisibleDetailedProbe::GitCommandFailed(reason) => {
                    GitignoreStatus::GitCommandFailed(reason)
                }
            }
        };

        // Contents of text files, kept only for the import pass.
        let mut valid_paths: Vec<std::path::PathBuf> = Vec::with_capacity(paths.len());
        let mut contents: Vec<Option<String>> = Vec::with_capacity(paths.len());
        let mut files: Vec<InventoryFile> = Vec::with_capacity(paths.len());
        let mut refused_files: Vec<String> = gitignored_refusals;
        if !private_root_refused {
            for pruned_rel in &pruned_private_dirs {
                refused_files.push(format!("{pruned_rel} (private discovery directory pruned)"));
            }
            for nested_rel in &omitted_nested_trees {
                refused_files.push(format!(
                    "{nested_rel} (nested git repository / gitlink omitted)"
                ));
            }
            for priv_path in &unsafe_private_paths {
                match strict_slash_path(priv_path.strip_prefix(&root).unwrap_or(priv_path)) {
                    Ok(rel) => {
                        let in_omitted_nested = omitted_nested_trees.iter().any(|prefix| {
                            rel == *prefix
                                || rel
                                    .strip_prefix(prefix.as_str())
                                    .is_some_and(|rest| rest.starts_with('/'))
                        });
                        if in_omitted_nested {
                            continue;
                        }
                        #[cfg(unix)]
                        let multi_link = {
                            use std::os::unix::fs::MetadataExt;
                            std::fs::symlink_metadata(priv_path)
                                .is_ok_and(|m| m.is_file() && m.nlink() != 1)
                        };
                        #[cfg(not(unix))]
                        let multi_link = false;
                        let why = match crate::safety::source_context::open_broad_discovery_regular(
                            priv_path,
                        ) {
                            Err(error) => {
                                let msg = error.to_string();
                                if msg.contains("multiple hard links") || multi_link {
                                    format!("read failed: {} (hard link refused)", error.kind())
                                } else {
                                    format!("read failed: {}", error.kind())
                                }
                            }
                            Ok(_) if multi_link => {
                                "read failed: permission denied (hard link refused)".to_string()
                            }
                            Ok(_) => "read failed: permission denied".to_string(),
                        };
                        refused_files.push(format!("{rel} ({why})"));
                    }
                    Err(escaped) => {
                        invalid_utf8_paths_set.insert(escaped);
                    }
                }
            }
        }
        for sym_path in &symlink_paths {
            match strict_slash_path(sym_path.strip_prefix(&root).unwrap_or(sym_path)) {
                Ok(rel) => refused_files.push(format!("{rel} (symlink refused)")),
                Err(escaped) => {
                    invalid_utf8_paths_set.insert(escaped);
                }
            }
        }
        for path in &paths {
            let rel = match strict_slash_path(path.strip_prefix(&root).unwrap_or(path)) {
                Ok(valid) => valid,
                Err(escaped) => {
                    invalid_utf8_paths_set.insert(escaped);
                    continue;
                }
            };
            valid_paths.push(path.clone());
            let language = language_of(&rel);
            let mut unreadable: Option<String> = None;
            let mut file_invalid_utf8 = false;
            let opened = crate::safety::source_context::open_broad_discovery_regular(path);
            let bytes = opened
                .as_ref()
                .ok()
                .and_then(|file| file.metadata().ok())
                .map(|metadata| metadata.len())
                .or_else(|| {
                    std::fs::symlink_metadata(path)
                        .ok()
                        .map(|metadata| metadata.len())
                })
                .unwrap_or(0);
            let (text, binary) = match opened {
                Err(error) => {
                    let msg = error.to_string();
                    let why = if msg.contains("multiple hard links") {
                        format!("read failed: {} (hard link refused)", error.kind())
                    } else {
                        format!("read failed: {}", error.kind())
                    };
                    unreadable = Some(why);
                    (None, false)
                }
                Ok(mut file) => {
                    use std::io::Read;

                    if bytes > MAX_TEXT_BYTES {
                        unreadable = Some(format!("over {}", human_bytes(MAX_TEXT_BYTES)));
                        (None, false)
                    } else {
                        let mut raw = Vec::with_capacity((bytes as usize).min(64 * 1024));
                        match (&mut file)
                            .take(MAX_TEXT_BYTES.saturating_add(1))
                            .read_to_end(&mut raw)
                        {
                            Ok(_) if raw.len() as u64 > MAX_TEXT_BYTES => {
                                unreadable = Some(format!("over {}", human_bytes(MAX_TEXT_BYTES)));
                                (None, false)
                            }
                            Ok(_) => {
                                let sniff = &raw[..raw.len().min(BINARY_SNIFF_BYTES)];
                                if sniff.contains(&0) {
                                    (None, true)
                                } else {
                                    match String::from_utf8(raw) {
                                        Ok(valid) => (Some(valid), false),
                                        Err(_) => {
                                            file_invalid_utf8 = true;
                                            unreadable = Some("invalid UTF-8".to_string());
                                            (None, false)
                                        }
                                    }
                                }
                            }
                            Err(error) => {
                                unreadable = Some(format!("read failed: {}", error.kind()));
                                (None, false)
                            }
                        }
                    }
                }
            };
            if !binary {
                if let Some(ref why) = unreadable {
                    refused_files.push(format!("{rel} ({why})"));
                }
            }
            // Only code matters to the review denominator (Review 2026-09-27,
            // F3: a read failure silently became `code: false` and left
            // the scope).
            let unreadable = unreadable.filter(|_| is_code_language(language) && !binary);
            let lines = text.as_deref().map(|t| t.lines().count()).unwrap_or(0);
            let generated = text.as_deref().is_some_and(|t| is_generated(&rel, t));
            files.push(InventoryFile {
                code: is_code_language(language) && text.is_some(),
                path: rel,
                language: if binary { "Binary" } else { language },
                role: if generated {
                    FileRole::Generated
                } else {
                    FileRole::Production
                },
                lines,
                bytes,
                binary,
                invalid_utf8: file_invalid_utf8,
                in_degree: 0,
                entry_point: false,
                unreadable,
            });
            contents.push(text);
        }

        // Test / example partition — the evolve graph's.
        let classes = classify_repository_paths(&root, &valid_paths)?;
        for (file, class) in files.iter_mut().zip(classes) {
            if file.role == FileRole::Generated {
                continue;
            }
            file.role = match class {
                RepositoryFileClass::Production => FileRole::Production,
                RepositoryFileClass::Test => FileRole::Test,
                RepositoryFileClass::Example => FileRole::Example,
            };
        }

        let importers = import_graph(&files, &contents);
        let mut import_edges = 0;
        for (target, from) in importers.iter().enumerate() {
            files[target].in_degree = from.len();
            import_edges += from.len();
        }

        let entry_points = detect_entry_points(&files, &contents);
        for file in &mut files {
            file.entry_point = entry_points.contains(&file.path);
        }

        let mut totals = Totals::default();
        let mut code = Totals::default();
        let mut binary_files = 0;
        let mut by_language: BTreeMap<&'static str, LanguageStats> = BTreeMap::new();
        for file in &files {
            totals.add(file);
            if file.binary {
                binary_files += 1;
            }
            if file.code {
                code.add(file);
            }
            let entry = by_language
                .entry(file.language)
                .or_insert_with(|| LanguageStats {
                    language: file.language.to_string(),
                    code: file.code,
                    files: 0,
                    lines: 0,
                    bytes: 0,
                });
            entry.files += 1;
            entry.lines += file.lines;
            entry.bytes += file.bytes;
            entry.code |= file.code;
        }
        let mut languages: Vec<LanguageStats> = by_language.into_values().collect();
        languages.sort_by(|a, b| {
            b.lines
                .cmp(&a.lines)
                .then(b.bytes.cmp(&a.bytes))
                .then(a.language.cmp(&b.language))
        });

        let file_ref = |f: &InventoryFile| FileRef {
            path: f.path.clone(),
            lines: f.lines,
            bytes: f.bytes,
            in_degree: f.in_degree,
            role: f.role,
        };
        let mut largest: Vec<&InventoryFile> = files
            .iter()
            .filter(|f| f.code && f.role != FileRole::Generated)
            .collect();
        largest.sort_by(|a, b| {
            b.lines
                .cmp(&a.lines)
                .then(b.bytes.cmp(&a.bytes))
                .then(a.path.cmp(&b.path))
        });
        let largest_code_files = largest.into_iter().take(TOP_N).map(file_ref).collect();

        let mut central: Vec<&InventoryFile> = files
            .iter()
            .filter(|f| f.code && f.role == FileRole::Production && f.in_degree > 0)
            .collect();
        central.sort_by(|a, b| {
            b.in_degree
                .cmp(&a.in_degree)
                .then(b.lines.cmp(&a.lines))
                .then(a.path.cmp(&b.path))
        });
        let most_central = central.into_iter().take(TOP_N).map(file_ref).collect();

        let mut entry_points: Vec<String> = entry_points.into_iter().collect();
        // Library/binary roots first, then shallow before deep.
        entry_points.sort_by_key(|p| (entry_rank(p), p.matches('/').count(), p.clone()));

        let unreadable: Vec<String> = files
            .iter()
            .filter_map(|f| {
                f.unreadable
                    .as_ref()
                    .map(|why| format!("{} ({why})", f.path))
            })
            .collect();
        refused_files.sort();
        totals.completeness = InventoryCompleteness {
            walk_errors,
            skipped_symlinks,
            private_root_refused,
            invalid_utf8_paths: invalid_utf8_paths_set.into_iter().collect(),
            refused_files,
        };
        Ok(Self {
            root: root.display().to_string(),
            gitignore,
            totals,
            binary_files,
            unreadable,
            code,
            languages,
            largest_code_files,
            centrality_metric: CENTRALITY_METRIC,
            import_edges,
            most_central,
            entry_points,
            files,
        })
    }

    /// The reading plan over `scope`: entry points, then the most central
    /// hubs (up to [`TOP_N`], by in-degree), then every remaining relevant
    /// file by path (keeps a module's files together).
    pub fn review_plan(&self, scope: ReviewScope) -> ReviewPlan {
        let relevant: Vec<&InventoryFile> =
            self.files.iter().filter(|f| scope.contains(f)).collect();
        let mut totals = Totals::default();
        for f in &relevant {
            totals.add(f);
        }
        let entry = |f: &InventoryFile, reason| PlanEntry {
            path: f.path.clone(),
            lines: f.lines,
            in_degree: f.in_degree,
            reason,
        };
        let mut plan: Vec<PlanEntry> = Vec::with_capacity(relevant.len());
        let mut placed: HashSet<&str> = HashSet::new();
        // Entry points: library roots first (lib.rs / __init__), then the rest.
        let mut entries: Vec<&InventoryFile> =
            relevant.iter().copied().filter(|f| f.entry_point).collect();
        entries.sort_by_key(|f| (entry_rank(&f.path), f.path.clone()));
        for f in entries {
            placed.insert(f.path.as_str());
            plan.push(entry(f, PlanReason::EntryPoint));
        }
        let mut hubs: Vec<&InventoryFile> = relevant
            .iter()
            .copied()
            .filter(|f| f.in_degree > 0 && !placed.contains(f.path.as_str()))
            .collect();
        hubs.sort_by(|a, b| {
            b.in_degree
                .cmp(&a.in_degree)
                .then(b.lines.cmp(&a.lines))
                .then(a.path.cmp(&b.path))
        });
        for f in hubs.into_iter().take(TOP_N) {
            placed.insert(f.path.as_str());
            plan.push(entry(f, PlanReason::Hub));
        }
        for f in &relevant {
            if !placed.contains(f.path.as_str()) {
                plan.push(entry(f, PlanReason::Remaining));
            }
        }
        let unreadable: Vec<String> = self
            .files
            .iter()
            .filter(|f| scope.covers(f))
            .filter_map(|f| {
                f.unreadable
                    .as_ref()
                    .map(|why| format!("{} ({why})", f.path))
            })
            .collect();
        let discovery_omissions = self.discovery_omissions_for_plan(&unreadable);
        totals.completeness = InventoryCompleteness {
            walk_errors: self.walk_errors(),
            skipped_symlinks: self.skipped_symlinks(),
            private_root_refused: self.private_root_refused(),
            invalid_utf8_paths: self.invalid_utf8_paths().to_vec(),
            refused_files: discovery_omissions,
        };
        ReviewPlan {
            scope,
            relevant: totals,
            plan,
            unreadable,
        }
    }

    /// The inventory as the user sees it at the start of a review (and from
    /// `selfware review`): header, totals, languages, largest, most central,
    /// entry points, and — with a plan — the scope and reading plan.
    pub fn render_text(&self, plan: Option<&ReviewPlan>) -> String {
        let mut out = Vec::new();
        out.push(format!("Repository inventory — {}", self.root));
        let ignore = match &self.gitignore {
            GitignoreStatus::Applied => "gitignore applied".to_string(),
            GitignoreStatus::NotProbed => {
                "gitignore not probed (private discovery root refused)".to_string()
            }
            GitignoreStatus::NotAGitRepository => {
                "not a git repository: gitignore NOT applied".to_string()
            }
            GitignoreStatus::GitCommandFailed(reason) => {
                format!("git failed ({reason}): gitignore NOT applied, walk unfiltered")
            }
        };
        out.push(format!(
            "  files: {} ({} code, {} binary) · lines: {} · size: {}   [{ignore}; build/dependency/cache dirs skipped]",
            group(self.totals.files),
            group(self.code.files),
            group(self.binary_files),
            group(self.totals.lines),
            human_bytes(self.totals.bytes),
        ));
        if self.private_root_refused() {
            out.push(
                "  private_root_refused: true — discovery refused private root (inventory truncated)"
                    .to_string(),
            );
        }
        if self.walk_errors() > 0 {
            out.push(format!(
                "  walk_errors: {} — unreadable directory entries omitted (inventory truncated)",
                group(self.walk_errors())
            ));
        }
        if !self.invalid_utf8_paths().is_empty() {
            out.push(format!(
                "  invalid_utf8_paths: {} — {}",
                group(self.invalid_utf8_paths().len()),
                list_with_more(self.invalid_utf8_paths(), 8)
            ));
        }
        if !self.refused_files().is_empty() {
            out.push(format!(
                "  refused_files: {} — {}",
                group(self.refused_files().len()),
                list_with_more(self.refused_files(), 8)
            ));
        }
        out.push("  languages (by lines):".to_string());
        for lang in self.languages.iter().take(8) {
            out.push(format!(
                "    {:<12} {:>6} files {:>9} lines {:>10}{}",
                lang.language,
                group(lang.files),
                group(lang.lines),
                human_bytes(lang.bytes),
                if lang.code { "" } else { "  (not code)" }
            ));
        }
        if self.languages.len() > 8 {
            let rest = &self.languages[8..];
            out.push(format!(
                "    +{} more: {} files, {} lines",
                rest.len(),
                group(rest.iter().map(|l| l.files).sum()),
                group(rest.iter().map(|l| l.lines).sum())
            ));
        }
        if !self.largest_code_files.is_empty() {
            out.push("  largest code files:".to_string());
            for (i, f) in self.largest_code_files.iter().enumerate() {
                out.push(format!(
                    "    {:>2}. {} — {} lines, {}{}",
                    i + 1,
                    f.path,
                    group(f.lines),
                    human_bytes(f.bytes),
                    role_suffix(f.role)
                ));
            }
            let largest_more = self
                .largest_code_files_total()
                .saturating_sub(self.largest_code_files.len());
            if largest_more > 0 {
                out.push(format!("    … (+{} more)", group(largest_more)));
            }
        }
        out.push(format!(
            "  most central ({}; {} import edges resolved):",
            self.centrality_metric,
            group(self.import_edges)
        ));
        if self.most_central.is_empty() {
            out.push("    (no resolvable imports between files)".to_string());
        }
        for (i, f) in self.most_central.iter().enumerate() {
            out.push(format!(
                "    {:>2}. {} — imported by {} files ({} lines)",
                i + 1,
                f.path,
                group(f.in_degree),
                group(f.lines)
            ));
        }
        let central_more = self
            .most_central_total()
            .saturating_sub(self.most_central.len());
        if central_more > 0 {
            out.push(format!("    … (+{} more)", group(central_more)));
        }
        out.push(format!(
            "  entry points: {}",
            if self.entry_points.is_empty() {
                "none detected".to_string()
            } else {
                list_with_more(&self.entry_points, 8)
            }
        ));
        if let Some(plan) = plan {
            out.push(format!(
                "  review scope: {} → {} relevant files, {} lines{}",
                plan.scope.label,
                group(plan.relevant.files),
                group(plan.relevant.lines),
                excluded_note(&plan.scope)
            ));
            if !plan.unreadable.is_empty() {
                out.push(format!(
                    "  unreadable, not counted: {} code files — {}",
                    group(plan.unreadable.len()),
                    list_with_more(&plan.unreadable, 8)
                ));
            }
            let shown: Vec<String> = plan
                .plan
                .iter()
                .take(12)
                .enumerate()
                .map(|(i, e)| format!("{}. {}{}", i + 1, e.path, reason_tag(e)))
                .collect();
            let more = plan.plan.len().saturating_sub(shown.len());
            out.push(format!(
                "  reading plan: {}{}",
                shown.join(" · "),
                if more > 0 {
                    format!(" · … (+{more} more)")
                } else {
                    String::new()
                }
            ));
        }
        // File names are repository content and this text goes to the
        // operator's terminal: show their control characters (ESC, BEL, …)
        // as `\u{..}`, the way the approval prompt does, instead of letting
        // a crafted name drive the terminal.
        out.iter()
            .map(|line| crate::safety::confirm_view::sanitize_line(line, usize::MAX))
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// The compact form injected into the model's context at review start,
    /// kept strictly within `max_tokens` (measured with
    /// [`crate::token_count::estimate_content_tokens`]): the header lines,
    /// then as much of the reading plan as fits, the rest counted (or a
    /// measured compact notice / empty string when the full header cannot fit).
    pub fn render_compact(&self, plan: &ReviewPlan, max_tokens: usize) -> String {
        use crate::token_count::estimate_content_tokens;
        if max_tokens == 0 {
            return String::new();
        }
        let totals_qualifier = if matches!(self.gitignore, GitignoreStatus::GitCommandFailed(_)) {
            " (unfiltered — gitignore NOT applied)"
        } else {
            ""
        };
        let summary_line = format!(
            "Repository{totals_qualifier}: {} files ({} code), {} lines, {}; review scope: {} → {} relevant files, {} lines{}.",
            group(self.totals.files),
            group(self.code.files),
            group(self.totals.lines),
            human_bytes(self.totals.bytes),
            plan.scope.label,
            group(plan.relevant.files),
            group(plan.relevant.lines),
            excluded_note(&plan.scope),
        );
        let mut warning_lines = Vec::new();
        if let GitignoreStatus::GitCommandFailed(reason) = &self.gitignore {
            warning_lines.push(format!(
                "Incomplete discovery: git failed ({}): gitignore NOT applied, walk unfiltered (file/line totals are over-inclusive).",
                crate::safety::source_context::quote_untrusted_label(reason),
            ));
        }
        if self.private_root_refused() || matches!(self.gitignore, GitignoreStatus::NotProbed) {
            warning_lines.push(
                "Incomplete discovery: private_root_refused=true (scan root is private discovery state; gitignore not probed (private discovery root refused))."
                    .to_string(),
            );
        }
        if self.walk_errors() > 0 {
            warning_lines.push(format!(
                "Incomplete discovery: walk_errors={} (unreadable directory entries omitted).",
                group(self.walk_errors())
            ));
        }
        if !self.invalid_utf8_paths().is_empty() {
            let quoted: Vec<String> = self
                .invalid_utf8_paths()
                .iter()
                .map(|item| crate::safety::source_context::quote_untrusted_label(item))
                .collect();
            warning_lines.push(format!(
                "Invalid UTF-8 paths ({}): {}.",
                quoted.len(),
                list_with_more(&quoted, 5)
            ));
        }
        if !self.refused_files().is_empty() {
            let quoted: Vec<String> = self
                .refused_files()
                .iter()
                .map(|item| crate::safety::source_context::quote_untrusted_label(item))
                .collect();
            warning_lines.push(format!(
                "Refused / unreadable discovery files ({}): {}.",
                quoted.len(),
                list_with_more(&quoted, 5)
            ));
        }
        if !plan.unreadable.is_empty() {
            let unreadable = plan
                .unreadable
                .iter()
                .map(|item| crate::safety::source_context::quote_untrusted_label(item))
                .collect::<Vec<_>>();
            warning_lines.push(format!(
                "Unreadable, not counted ({} code files in scope): {}.",
                plan.unreadable.len(),
                list_with_more(&unreadable, 5)
            ));
        }
        let total_code_langs = self.languages.iter().filter(|l| l.code).count();
        let langs: Vec<String> = self
            .languages
            .iter()
            .filter(|l| l.code)
            .take(5)
            .map(|l| format!("{} {} files/{} lines", l.language, l.files, l.lines))
            .collect();
        let languages_line = if !langs.is_empty() {
            let lang_more = total_code_langs.saturating_sub(langs.len());
            let lang_suffix = if lang_more > 0 {
                format!(" (+{} more)", group(lang_more))
            } else {
                String::new()
            };
            Some(format!("Languages: {}{}.", langs.join(", "), lang_suffix))
        } else {
            None
        };
        let central_line = if !self.most_central.is_empty() {
            let shown_central: Vec<String> = self
                .most_central
                .iter()
                .take(5)
                .map(|f| {
                    format!(
                        "{} ({})",
                        crate::safety::source_context::quote_untrusted_label(&f.path),
                        f.in_degree
                    )
                })
                .collect();
            let central_more = self
                .most_central_total()
                .saturating_sub(shown_central.len());
            let central_suffix = if central_more > 0 {
                format!(" (+{} more)", group(central_more))
            } else {
                String::new()
            };
            Some(format!(
                "Most central ({}): {}{}.",
                self.centrality_metric,
                shown_central.join(", "),
                central_suffix
            ))
        } else {
            None
        };
        let plan_intro =
            "Reading plan (path, lines) — read every file, in this order, with file_read:";

        let build_head = |include_langs: bool, include_central: bool, include_intro: bool| {
            let mut lines = vec![summary_line.as_str()];
            for w in &warning_lines {
                lines.push(w.as_str());
            }
            if include_langs {
                if let Some(ref l) = languages_line {
                    lines.push(l.as_str());
                }
            }
            if include_central {
                if let Some(ref c) = central_line {
                    lines.push(c.as_str());
                }
            }
            if include_intro {
                lines.push(plan_intro);
            }
            lines.join("\n")
        };

        let full_head = build_head(true, true, true);
        if let Some(fitted) = fit_compact_plan_lines(&full_head, &plan.plan, max_tokens, false) {
            return fitted;
        }
        if !plan.plan.is_empty() {
            if let Some(fitted) = fit_compact_plan_lines(&full_head, &plan.plan, max_tokens, true) {
                return fitted;
            }
        }
        let no_central_head = build_head(true, false, true);
        if let Some(fitted) = fit_compact_plan_lines(&no_central_head, &plan.plan, max_tokens, true)
        {
            return fitted;
        }
        let core_intro_head = build_head(false, false, true);
        if let Some(fitted) = fit_compact_plan_lines(&core_intro_head, &plan.plan, max_tokens, true)
        {
            return fitted;
        }

        // Zero plan lines fit with the reading-plan header: step down through
        // measured compact representations while keeping discovery qualifiers
        // and the omitted reading-plan count truthful.
        let core_head = build_head(false, false, false);
        let fallback_qual = if !totals_qualifier.is_empty() {
            totals_qualifier
        } else if !warning_lines.is_empty() {
            " (incomplete discovery)"
        } else {
            ""
        };
        let summary_with_qual = if !warning_lines.is_empty() && totals_qualifier.is_empty() {
            format!(
                "Repository (incomplete discovery): {} files ({} code), {} lines, {}; review scope: {} → {} relevant files, {} lines{}.",
                group(self.totals.files),
                group(self.code.files),
                group(self.totals.lines),
                human_bytes(self.totals.bytes),
                plan.scope.label,
                group(plan.relevant.files),
                group(plan.relevant.lines),
                excluded_note(&plan.scope),
            )
        } else {
            summary_line
        };

        let n = plan.plan.len();
        let candidates: Vec<String> = if n > 0 {
            let short_tail =
                format!("… +{n} more files omitted to fit {max_tokens}-token inventory budget");
            let mut list = vec![
                format!("{core_head}\n{short_tail}"),
                format!("{summary_with_qual}\n{short_tail}"),
                format!(
                    "[Repository inventory{fallback_qual} truncated: +{n} more files omitted to fit {max_tokens}-token budget]"
                ),
                format!("[Inventory{fallback_qual} omitted: +{n} more files omitted]"),
            ];
            if fallback_qual.is_empty() {
                list.push(format!("… +{n} more files omitted"));
                list.push(format!("+{n} more files omitted"));
                list.push(format!("+{n} files omitted"));
            } else {
                list.push(format!("[Incomplete inventory: +{n} more files omitted]"));
                list.push(format!("[Incomplete inventory: +{n} files omitted]"));
            }
            list
        } else {
            vec![
                core_head,
                summary_with_qual,
                format!(
                    "[Repository inventory{fallback_qual} truncated to fit {max_tokens}-token budget]"
                ),
                if fallback_qual.is_empty() {
                    "[Inventory omitted]".to_string()
                } else {
                    "[Incomplete inventory omitted]".to_string()
                },
            ]
        };

        for cand in candidates {
            if estimate_content_tokens(&cand) <= max_tokens {
                return cand;
            }
        }
        String::new()
    }
}

fn fit_compact_plan_lines(
    head_text: &str,
    plan: &[PlanEntry],
    max_tokens: usize,
    short_footer: bool,
) -> Option<String> {
    use crate::token_count::estimate_content_tokens;
    let footer = |rest: usize| -> String {
        if rest == 0 {
            String::new()
        } else if short_footer {
            format!("\n… +{rest} more files omitted to fit {max_tokens}-token inventory budget")
        } else {
            format!(
                "\n… +{rest} more files omitted to fit {max_tokens}-token inventory budget (the per-turn review status names the next ones)"
            )
        }
    };
    let lines: Vec<String> = plan
        .iter()
        .map(|e| {
            format!(
                "\n- {} ({}){}",
                crate::safety::source_context::quote_untrusted_label(&e.path),
                e.lines,
                reason_tag(e)
            )
        })
        .collect();
    let build_candidate = |count: usize| -> String {
        let tail = footer(plan.len() - count);
        format!("{head_text}{}{tail}", lines[..count].concat())
    };
    let full = build_candidate(plan.len());
    if estimate_content_tokens(&full) <= max_tokens {
        return Some(full);
    }
    if plan.is_empty() {
        return None;
    }
    let zero = build_candidate(0);
    if estimate_content_tokens(&zero) > max_tokens {
        return None;
    }
    let mut lo = 0usize;
    let mut hi = plan.len() - 1;
    while lo < hi {
        let mid = lo + (hi - lo).div_ceil(2);
        if estimate_content_tokens(&build_candidate(mid)) <= max_tokens {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    while lo + 1 < plan.len() && estimate_content_tokens(&build_candidate(lo + 1)) <= max_tokens {
        lo += 1;
    }
    loop {
        let candidate = build_candidate(lo);
        if estimate_content_tokens(&candidate) <= max_tokens {
            return Some(candidate);
        }
        lo = lo.checked_sub(1)?;
    }
}

fn excluded_note(scope: &ReviewScope) -> String {
    let mut excluded = Vec::new();
    if !scope.include_tests {
        excluded.push("tests");
    }
    if !scope.include_examples {
        excluded.push("examples");
    }
    excluded.push("generated");
    format!(" ({} excluded)", excluded.join("/"))
}

fn reason_tag(e: &PlanEntry) -> String {
    match e.reason {
        PlanReason::EntryPoint => " [entry]".to_string(),
        PlanReason::Hub => format!(" [hub, imported by {}]", e.in_degree),
        PlanReason::Remaining => String::new(),
    }
}

fn role_suffix(role: FileRole) -> &'static str {
    match role {
        FileRole::Production => "",
        FileRole::Test => " (test)",
        FileRole::Example => " (example)",
        FileRole::Generated => " (generated)",
    }
}

fn list_with_more(items: &[String], max: usize) -> String {
    let shown = items
        .iter()
        .take(max)
        .cloned()
        .collect::<Vec<_>>()
        .join(", ");
    if items.len() > max {
        format!("{shown} (+{} more)", items.len() - max)
    } else {
        shown
    }
}

/// Library roots before binaries in the plan (`lib.rs`, `__init__.py`,
/// `index.*` first).
fn entry_rank(path: &str) -> u8 {
    let name = path.rsplit('/').next().unwrap_or(path);
    match name {
        "lib.rs" | "__init__.py" => 0,
        "main.rs" | "__main__.py" | "main.go" | "main.py" => 1,
        _ => 2,
    }
}

/// `1234567` → `1,234,567`.
pub fn group(n: usize) -> String {
    let s = n.to_string();
    let mut out = String::with_capacity(s.len() + s.len() / 3);
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// Bytes as B / KB / MB (1024-based, one decimal).
pub fn human_bytes(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    let b = bytes as f64;
    if b < KB {
        format!("{bytes} B")
    } else if b < KB * KB {
        format!("{:.1} KB", b / KB)
    } else {
        format!("{:.1} MB", b / (KB * KB))
    }
}

/// Render raw path bytes without `U+FFFD` replacement: valid UTF-8 runs are
/// preserved while invalid bytes are escaped deterministically as `\xHH`.
pub(crate) fn escape_non_utf8_bytes(mut bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() + 4);
    while !bytes.is_empty() {
        match std::str::from_utf8(bytes) {
            Ok(valid) => {
                out.push_str(valid);
                break;
            }
            Err(err) => {
                let valid_up_to = err.valid_up_to();
                if valid_up_to > 0 {
                    if let Ok(valid) = std::str::from_utf8(&bytes[..valid_up_to]) {
                        out.push_str(valid);
                    }
                }
                let bad_len = err.error_len().unwrap_or(1);
                let end = valid_up_to.saturating_add(bad_len).min(bytes.len());
                for &b in &bytes[valid_up_to..end] {
                    use std::fmt::Write;
                    let _ = write!(out, "\\x{:02x}", b);
                }
                bytes = &bytes[end..];
            }
        }
    }
    out
}

pub(crate) fn escape_os_str(os_str: &std::ffi::OsStr) -> String {
    if let Some(valid) = os_str.to_str() {
        return valid.to_string();
    }
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        escape_non_utf8_bytes(os_str.as_bytes())
    }
    #[cfg(not(unix))]
    {
        format!("{os_str:?}")
    }
}

/// Convert normal path components to a `/`-separated UTF-8 string using strict
/// `OsStr::to_str()`, returning `Err(escaped_path)` (with zero `U+FFFD`) when
/// any component contains non-UTF-8 bytes.
pub(crate) fn strict_slash_path(path: &Path) -> std::result::Result<String, String> {
    let mut parts = Vec::new();
    let mut has_invalid = false;
    for c in path.components() {
        if let Component::Normal(s) = c {
            if let Some(valid) = s.to_str() {
                parts.push(valid);
            } else {
                has_invalid = true;
            }
        }
    }
    if !has_invalid {
        return Ok(parts.join("/"));
    }
    let escaped = path
        .components()
        .filter_map(|c| match c {
            Component::Normal(s) => Some(escape_os_str(s)),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("/");
    Err(escaped)
}

/// Outcome of probing `git ls-files` for `.gitignore` filtering.
#[cfg_attr(not(test), allow(dead_code))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum GitVisibleProbe {
    /// `git ls-files` succeeded in a work tree: valid UTF-8 paths plus any
    /// escaped non-UTF-8 paths emitted by `git ls-files -z`.
    Visible {
        files: HashSet<String>,
        invalid_utf8_paths: Vec<String>,
    },
    /// `root` is outside any git work tree (or inside a bare repo).
    NotAGitRepository,
    /// `git` could not be executed or exited non-zero for a reason other than
    /// not being in a work tree (e.g. `safe.directory`, corrupt index).
    GitCommandFailed(String),
}

/// Detailed git visibility probe that also surfaces mode-`160000` submodule
/// gitlinks and embedded git directory placeholders (`nested/`) omitted from
/// `files`, so callers keep `.gitignore` filtering active while marking the
/// parent corpus/inventory incomplete.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum GitVisibleDetailedProbe {
    Visible {
        files: HashSet<String>,
        invalid_utf8_paths: Vec<String>,
        omitted_nested_roots: Vec<String>,
    },
    NotAGitRepository,
    GitCommandFailed(String),
}

#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn probe_git_visible_files(root: &Path) -> GitVisibleProbe {
    probe_git_visible_files_with_program(root, "git")
}

#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn probe_git_visible_files_detailed(root: &Path) -> GitVisibleDetailedProbe {
    probe_git_visible_files_detailed_with_program(root, "git")
}

pub(crate) fn decode_git_ls_files_nul_stdout(stdout: &[u8]) -> (HashSet<String>, Vec<String>) {
    let mut files = HashSet::new();
    let mut invalid_utf8_paths = Vec::new();
    for chunk in stdout.split(|&b| b == 0).filter(|chunk| !chunk.is_empty()) {
        match std::str::from_utf8(chunk) {
            Ok(valid) => {
                files.insert(valid.to_string());
            }
            Err(_) => {
                invalid_utf8_paths.push(escape_non_utf8_bytes(chunk));
            }
        }
    }
    invalid_utf8_paths.sort();
    invalid_utf8_paths.dedup();
    (files, invalid_utf8_paths)
}

fn rel_path_has_non_private_excluded_dir(rel_slash: &str) -> bool {
    Path::new(rel_slash).components().any(|c| match c {
        Component::Normal(name) => {
            !crate::safety::source_context::is_private_discovery_dir_name(name)
                && crate::evolve::graph::is_excluded_repository_directory(name)
        }
        _ => false,
    })
}

#[cfg_attr(not(test), allow(dead_code))]
fn probe_git_visible_files_with_program(root: &Path, git_program: &str) -> GitVisibleProbe {
    match probe_git_visible_files_detailed_with_program(root, git_program) {
        GitVisibleDetailedProbe::Visible {
            files,
            invalid_utf8_paths,
            omitted_nested_roots,
        } => {
            if omitted_nested_roots.is_empty() {
                GitVisibleProbe::Visible {
                    files,
                    invalid_utf8_paths,
                }
            } else {
                GitVisibleProbe::GitCommandFailed(format!(
                    "omitted nested git tree(s): {}",
                    omitted_nested_roots.join(", ")
                ))
            }
        }
        GitVisibleDetailedProbe::NotAGitRepository => GitVisibleProbe::NotAGitRepository,
        GitVisibleDetailedProbe::GitCommandFailed(reason) => {
            GitVisibleProbe::GitCommandFailed(reason)
        }
    }
}

fn probe_git_visible_files_detailed_with_program(
    root: &Path,
    git_program: &str,
) -> GitVisibleDetailedProbe {
    probe_git_visible_files_detailed_with_program_capped(
        root,
        git_program,
        MAX_GIT_LS_FILES_OUTPUT_BYTES,
    )
}

fn probe_git_visible_files_detailed_with_program_capped(
    root: &Path,
    git_program: &str,
    max_output_bytes: usize,
) -> GitVisibleDetailedProbe {
    let mut ls_cmd = std::process::Command::new(git_program);
    ls_cmd
        .sanitized_git(root, GitScope::Internal)
        .env("LC_ALL", "C")
        .env("LANG", "C")
        .args([
            "-c",
            "core.quotepath=off",
            "ls-files",
            "-z",
            "--cached",
            "--others",
            "--exclude-standard",
        ])
        .current_dir(root);
    let output = match crate::tools::process_guard::std_output_retry_etxtbsy_capped(
        &mut ls_cmd,
        max_output_bytes,
    ) {
        Ok(output) => output,
        Err(err) => {
            let msg = err.to_string();
            return if msg.contains("output limit") {
                GitVisibleDetailedProbe::GitCommandFailed(format!(
                    "{git_program} ls-files output exceeded {max_output_bytes}-byte cap: {err}"
                ))
            } else {
                GitVisibleDetailedProbe::GitCommandFailed(format!(
                    "failed to spawn {git_program}: {err}"
                ))
            };
        }
    };

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let lower = stderr.to_ascii_lowercase();
        let has_local_git_marker = std::fs::symlink_metadata(root.join(".git")).is_ok();
        let is_plain_non_repo = !has_local_git_marker
            && ((lower.contains("not a git repository")
                && (lower.contains("parent directories")
                    || lower.contains("filesystem boundary")
                    || lower.ends_with(": .git")
                    || lower.contains(": .git\n")))
                || lower.contains("must be run in a work tree"));
        if is_plain_non_repo {
            return GitVisibleDetailedProbe::NotAGitRepository;
        }
        let summary = stderr
            .lines()
            .map(str::trim)
            .find(|line| !line.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| format!("git ls-files exited with {}", output.status));
        return GitVisibleDetailedProbe::GitCommandFailed(summary);
    }

    let (raw_files, mut invalid_utf8_paths) = decode_git_ls_files_nul_stdout(&output.stdout);
    let mut gitlink_paths = HashSet::new();
    if !raw_files.is_empty() || !invalid_utf8_paths.is_empty() {
        let mut stage_cmd = std::process::Command::new(git_program);
        stage_cmd
            .sanitized_git(root, GitScope::Internal)
            .env("LC_ALL", "C")
            .env("LANG", "C")
            .args(["-c", "core.quotepath=off", "ls-files", "-z", "-s"])
            .current_dir(root);
        let stage_out = match crate::tools::process_guard::std_output_retry_etxtbsy_capped(
            &mut stage_cmd,
            max_output_bytes,
        ) {
            Ok(out) if out.status.success() => out,
            Ok(out) => {
                return GitVisibleDetailedProbe::GitCommandFailed(format!(
                    "git ls-files -s exited with {}",
                    out.status
                ));
            }
            Err(err) => {
                let msg = err.to_string();
                return if msg.contains("output limit") {
                    GitVisibleDetailedProbe::GitCommandFailed(format!(
                        "{git_program} ls-files -s output exceeded {max_output_bytes}-byte cap: {err}"
                    ))
                } else {
                    GitVisibleDetailedProbe::GitCommandFailed(format!(
                        "failed to spawn {git_program} ls-files -s: {err}"
                    ))
                };
            }
        };
        for rec in stage_out
            .stdout
            .split(|&b| b == 0)
            .filter(|r| r.starts_with(b"160000 "))
        {
            if let Some(tab_idx) = rec.iter().position(|&b| b == b'\t') {
                match std::str::from_utf8(&rec[tab_idx + 1..]) {
                    Ok(valid) => {
                        gitlink_paths.insert(valid.trim_end_matches('/').to_string());
                    }
                    Err(_) => {
                        invalid_utf8_paths.push(escape_non_utf8_bytes(&rec[tab_idx + 1..]));
                    }
                }
            }
        }
    }

    let mut files = HashSet::with_capacity(raw_files.len());
    let mut omitted_nested_roots: Vec<String> = gitlink_paths
        .iter()
        .filter(|gl| !gl.is_empty() && !rel_path_has_non_private_excluded_dir(gl))
        .cloned()
        .collect();

    for entry in raw_files {
        let had_trailing_slash = entry.ends_with('/');
        let trimmed = entry.trim_end_matches('/');
        if trimmed.is_empty() {
            continue;
        }
        if gitlink_paths.contains(trimmed) || had_trailing_slash {
            if !rel_path_has_non_private_excluded_dir(trimmed) {
                omitted_nested_roots.push(trimmed.to_string());
            }
        } else if std::fs::symlink_metadata(root.join(trimmed))
            .is_ok_and(|m| m.file_type().is_dir())
        {
            if !rel_path_has_non_private_excluded_dir(trimmed)
                && std::fs::symlink_metadata(root.join(trimmed).join(".git")).is_ok()
            {
                omitted_nested_roots.push(trimmed.to_string());
            }
        } else {
            files.insert(entry);
        }
    }

    invalid_utf8_paths.sort();
    invalid_utf8_paths.dedup();
    omitted_nested_roots.sort();
    omitted_nested_roots.dedup();
    if !omitted_nested_roots.is_empty() {
        files.retain(|p| {
            !omitted_nested_roots.iter().any(|prefix| {
                p == prefix
                    || p.strip_prefix(prefix.as_str())
                        .is_some_and(|rest| rest.starts_with('/'))
            })
        });
    }

    GitVisibleDetailedProbe::Visible {
        files,
        invalid_utf8_paths,
        omitted_nested_roots,
    }
}

// ---------------------------------------------------------------------------
// Languages, generated files
// ---------------------------------------------------------------------------

pub(crate) fn language_of(rel: &str) -> &'static str {
    let name = rel.rsplit('/').next().unwrap_or(rel);
    match name {
        "Makefile" | "makefile" | "GNUmakefile" => return "Makefile",
        "Dockerfile" => return "Dockerfile",
        _ => {}
    }
    let ext = name
        .rsplit_once('.')
        .map(|(stem, ext)| if stem.is_empty() { "" } else { ext })
        .unwrap_or("")
        .to_ascii_lowercase();
    match ext.as_str() {
        "rs" => "Rust",
        "py" | "pyw" | "pyi" => "Python",
        "js" | "mjs" | "cjs" | "jsx" => "JavaScript",
        "ts" | "tsx" | "mts" | "cts" => "TypeScript",
        "go" => "Go",
        "java" => "Java",
        "kt" | "kts" => "Kotlin",
        "scala" => "Scala",
        "c" | "h" => "C",
        "cc" | "cpp" | "cxx" | "hpp" | "hh" | "hxx" => "C++",
        "cs" => "C#",
        "rb" => "Ruby",
        "php" => "PHP",
        "swift" => "Swift",
        "dart" => "Dart",
        "ex" | "exs" => "Elixir",
        "hs" => "Haskell",
        "ml" | "mli" => "OCaml",
        "zig" => "Zig",
        "lua" => "Lua",
        "pl" | "pm" => "Perl",
        "lean" => "Lean",
        "sh" | "bash" | "zsh" => "Shell",
        "ps1" => "PowerShell",
        "sql" => "SQL",
        "vue" => "Vue",
        "svelte" => "Svelte",
        "swl" => "SWL",
        "proto" => "Protobuf",
        "md" | "markdown" | "rst" | "adoc" => "Markdown",
        "txt" => "Text",
        "toml" => "TOML",
        "yaml" | "yml" => "YAML",
        "json" | "jsonc" | "jsonl" | "ndjson" => "JSON",
        "html" | "htm" => "HTML",
        "css" | "scss" | "sass" | "less" => "CSS",
        "xml" => "XML",
        "svg" => "SVG",
        "csv" | "tsv" => "CSV",
        "lock" => "Lockfile",
        _ => "Other",
    }
}

pub(crate) fn is_code_language(language: &str) -> bool {
    !matches!(
        language,
        "Markdown"
            | "Text"
            | "TOML"
            | "YAML"
            | "JSON"
            | "HTML"
            | "CSS"
            | "XML"
            | "SVG"
            | "CSV"
            | "Lockfile"
            | "Other"
            | "Binary"
            | "Makefile"
            | "Dockerfile"
            | "Protobuf"
    )
}

fn is_generated(rel: &str, text: &str) -> bool {
    let name = rel.rsplit('/').next().unwrap_or(rel).to_ascii_lowercase();
    if name.ends_with(".pb.go")
        || name.ends_with("_pb2.py")
        || name.ends_with("_pb2_grpc.py")
        || name.ends_with(".min.js")
        || name.ends_with(".min.css")
        || name.contains(".generated.")
        || name.ends_with(".g.dart")
        || name.ends_with(".designer.cs")
    {
        return true;
    }
    let head: String = text.lines().take(5).collect::<Vec<_>>().join("\n");
    let head = head.to_ascii_lowercase();
    head.contains("@generated")
        || head.contains("do not edit")
        || head.contains("code generated")
        || head.contains("auto-generated")
        || head.contains("autogenerated")
}

/// selfware's "core": production code under `src/` outside the tooling
/// modules (the evolve graph's Code layer).
fn is_core_path(rel: &str) -> bool {
    rel.starts_with("src/") && !is_tooling_module_path(Path::new(rel))
}

// ---------------------------------------------------------------------------
// Scope mapping
// ---------------------------------------------------------------------------

/// Words that never name a directory in a review request.
const SCOPE_STOPWORDS: &[&str] = &[
    "the",
    "this",
    "that",
    "these",
    "those",
    "and",
    "for",
    "with",
    "all",
    "any",
    "can",
    "you",
    "please",
    "review",
    "audit",
    "assess",
    "code",
    "codebase",
    "repo",
    "repository",
    "project",
    "bugs",
    "bug",
    "file",
    "files",
    "line",
    "lines",
    "cite",
    "not",
    "don",
    "dont",
    "our",
    "its",
    "into",
    "from",
    "about",
    "quality",
    "whole",
    "entire",
    "full",
    "issues",
    "problems",
    "look",
    "check",
    "find",
    "report",
    "findings",
    "security",
    "performance",
    "only",
    "just",
    "then",
    "src",
    "test",
    "tests",
    "testing",
    "example",
    "examples",
];

/// Nouns that make the word before them name a part of the repository
/// ("the memory module", "the parser package").
const SCOPE_PART_NOUNS: &[&str] = &[
    "module",
    "modules",
    "dir",
    "directory",
    "folder",
    "package",
    "crate",
    "subsystem",
    "component",
    "layer",
];

/// Map the task text to a review scope over this inventory:
///
/// 1. explicit paths (`src/agent`, `Sources/App`, `/abs/repo/src/x.rs`, a
///    suffix such as `safety/audit.rs`), file names (`MyService.java`) and
///    named parts (`the memory module`, `agent/`) that exist → those
///    prefixes, matched case-insensitively;
/// 2. "core" with no part of that name → selfware's core (production code
///    under `src/` minus the tooling modules);
/// 3. otherwise the whole repository.
///
/// A path or named part that matches nothing is listed in
/// [`ReviewScope::unresolved`] and in the label — never silently widened
/// to the whole repository. A bare word narrows only as a noun phrase:
/// "memory safety issues" is not `src/memory` + `src/safety`.
///
/// Tests are in scope only when the task mentions them; examples likewise.
pub fn resolve_review_scope(task: &str, inventory: &RepoInventory) -> ReviewScope {
    let tokens: Vec<&str> = task
        .split(|c: char| {
            c.is_whitespace()
                || matches!(
                    c,
                    ',' | ';' | ':' | '(' | ')' | '"' | '\'' | '`' | '?' | '!' | '[' | ']'
                )
        })
        .map(|w| w.trim_end_matches(['.', ',', ':']))
        .filter(|w| !w.is_empty())
        .collect();
    let words: Vec<String> = tokens.iter().map(|w| w.to_lowercase()).collect();
    let include_tests = words.iter().any(|w| {
        matches!(
            w.as_str(),
            "test" | "tests" | "testing" | "test-suite" | "specs"
        )
    });
    let include_examples = words
        .iter()
        .any(|w| matches!(w.as_str(), "example" | "examples"));

    // Directory set (every ancestor of every file), lowercased → as stored.
    let mut dirs: Vec<(String, String)> = Vec::new();
    {
        let mut seen: HashSet<String> = HashSet::new();
        for f in &inventory.files {
            let parts: Vec<&str> = f.path.split('/').collect();
            let mut acc = String::new();
            for part in &parts[..parts.len().saturating_sub(1)] {
                if !acc.is_empty() {
                    acc.push('/');
                }
                acc.push_str(part);
                if seen.insert(acc.clone()) {
                    dirs.push((acc.to_lowercase(), acc.clone()));
                }
            }
        }
    }
    let files: Vec<(String, &str)> = inventory
        .files
        .iter()
        .map(|f| (f.path.to_lowercase(), f.path.as_str()))
        .collect();
    let root_lower = inventory.root.to_lowercase();

    let mut prefixes: Vec<String> = Vec::new();
    let mut unresolved: Vec<String> = Vec::new();
    let push = |p: &str, prefixes: &mut Vec<String>| {
        if !prefixes.iter().any(|q| q == p) {
            prefixes.push(p.to_string());
        }
    };
    // Exact (repo-relative) or suffix (`safety/audit.rs` →
    // `src/safety/audit.rs`) matches of a lowercased path.
    let resolve_path = |w: &str, prefixes: &mut Vec<String>| -> bool {
        let suffix = format!("/{w}");
        let mut found = false;
        for (lower, path) in dirs
            .iter()
            .map(|(l, p)| (l.as_str(), p.as_str()))
            .chain(files.iter().map(|(l, p)| (l.as_str(), *p)))
        {
            if lower == w {
                push(path, prefixes);
                found = true;
            }
        }
        if !found {
            for (lower, path) in dirs
                .iter()
                .map(|(l, p)| (l.as_str(), p.as_str()))
                .chain(files.iter().map(|(l, p)| (l.as_str(), *p)))
            {
                if lower.ends_with(&suffix) {
                    push(path, prefixes);
                    found = true;
                }
            }
        }
        found
    };
    for (i, (token, word)) in tokens.iter().zip(&words).enumerate() {
        // An absolute path inside the repository is its relative path.
        let mut w = word.as_str();
        if !root_lower.is_empty() {
            if let Some(rest) = w.strip_prefix(&root_lower) {
                w = rest;
            }
        }
        let names_dir = w.ends_with('/');
        let w = w.trim_start_matches("./").trim_matches('/');
        if w.is_empty() || word.starts_with("//") {
            continue;
        }
        if w.contains('/') {
            if !resolve_path(w, &mut prefixes) {
                unresolved.push(token.to_string());
            }
            continue;
        }
        let is_file_name = w.rsplit_once('.').is_some_and(|(stem, ext)| {
            !stem.is_empty() && !ext.is_empty() && language_of(w) != "Other"
        });
        if is_file_name {
            if !resolve_path(w, &mut prefixes) {
                unresolved.push(token.to_string());
            }
            continue;
        }
        // A bare word names a part only as a noun phrase: "the X module",
        // "module X", or "X/".
        let next_is_noun = words
            .get(i + 1)
            .is_some_and(|n| SCOPE_PART_NOUNS.contains(&n.as_str()));
        let prev_is_noun = i > 0 && SCOPE_PART_NOUNS.contains(&words[i - 1].as_str());
        if !(names_dir || next_is_noun || prev_is_noun)
            || w.len() < 3
            || SCOPE_STOPWORDS.contains(&w)
            || SCOPE_PART_NOUNS.contains(&w)
        {
            continue;
        }
        // Directories with that basename (shallowest first).
        let mut matched: Vec<&(String, String)> = dirs
            .iter()
            .filter(|(lower, _)| lower.rsplit('/').next() == Some(w))
            .collect();
        matched.sort_by_key(|(lower, _)| (lower.matches('/').count(), lower.clone()));
        match matched.first().map(|(l, _)| l.matches('/').count()) {
            Some(depth) => {
                for (_, d) in matched
                    .into_iter()
                    .filter(|(l, _)| l.matches('/').count() == depth)
                {
                    push(d, &mut prefixes);
                }
            }
            None if !matches!(w, "core" | "kernel") => {
                let phrase = if next_is_noun {
                    format!("{token} {}", tokens[i + 1])
                } else {
                    token.to_string()
                };
                unresolved.push(phrase);
            }
            None => {}
        }
    }
    let not_resolved = if unresolved.is_empty() {
        String::new()
    } else {
        format!(" (scope not resolved: {})", unresolved.join(", "))
    };
    if !prefixes.is_empty() {
        prefixes.sort();
        return ReviewScope {
            label: format!("{}{not_resolved}", prefixes.join(", ")),
            prefixes,
            core: false,
            include_tests,
            include_examples,
            unresolved,
        };
    }
    let asks_core = words
        .iter()
        .any(|w| matches!(w.as_str(), "core" | "kernel"));
    if asks_core
        && inventory
            .files
            .iter()
            .any(|f| f.code && is_core_path(&f.path))
    {
        return ReviewScope {
            label: format!(
                "core: production code under src/ minus tooling modules (ui, output, testing, \
                 bin, …){not_resolved}"
            ),
            prefixes: Vec::new(),
            core: true,
            include_tests,
            include_examples,
            unresolved,
        };
    }
    ReviewScope {
        label: if unresolved.is_empty() {
            "whole repository".to_string()
        } else {
            format!(
                "whole repository — scope not resolved: {} (no such path in the inventory)",
                unresolved.join(", ")
            )
        },
        include_tests,
        include_examples,
        unresolved,
        ..ReviewScope::whole_repository()
    }
}

// ---------------------------------------------------------------------------
// Import graph
// ---------------------------------------------------------------------------

/// `importers[i]` = distinct indices of files whose imports resolve to file
/// `i` (self-imports excluded).
fn import_graph(files: &[InventoryFile], contents: &[Option<String>]) -> Vec<HashSet<usize>> {
    let mut importers: Vec<HashSet<usize>> = vec![HashSet::new(); files.len()];
    let by_path: HashMap<&str, usize> = files
        .iter()
        .enumerate()
        .map(|(i, f)| (f.path.as_str(), i))
        .collect();
    // Tests and examples import everything through the public API; only
    // production importers say how central a file is to the code itself.
    let mut add = |from: usize, to: usize| {
        if from != to && files[from].role == FileRole::Production {
            importers[to].insert(from);
        }
    };
    for (from, to) in rust_edges(files, contents, &by_path) {
        add(from, to);
    }
    for (from, to) in python_edges(files, contents) {
        add(from, to);
    }
    for (from, to) in js_edges(files, contents, &by_path) {
        add(from, to);
    }
    for (from, to) in go_edges(files, contents) {
        add(from, to);
    }
    importers
}

/// Lexically normalize `a/b/../c` → `a/c`; `None` when it escapes the root.
fn normalize_rel(path: &str) -> Option<String> {
    let mut out: Vec<&str> = Vec::new();
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                out.pop()?;
            }
            p => out.push(p),
        }
    }
    Some(out.join("/"))
}

fn parent_dir(rel: &str) -> &str {
    rel.rsplit_once('/').map(|(d, _)| d).unwrap_or("")
}

fn join_rel(dir: &str, rest: &str) -> String {
    if dir.is_empty() {
        rest.to_string()
    } else {
        format!("{dir}/{rest}")
    }
}

// --- Rust -------------------------------------------------------------------

struct RustCrate {
    dir: String,
    name: Option<String>,
    /// Module path (`a::b`, "" = crate root) → file index.
    modules: HashMap<String, usize>,
}

// Scan text only: a second open by path can see a hard link the safe open refused.
fn captured_manifest_text<'a>(
    file: &InventoryFile,
    contents: &'a [Option<String>],
    index: usize,
) -> Option<&'a str> {
    if file.unreadable.is_some() {
        return None;
    }
    contents.get(index).and_then(|text| text.as_deref())
}

fn package_name(text: &str) -> Option<String> {
    text.parse::<toml::Table>().ok().and_then(|table| {
        table
            .get("package")?
            .get("name")?
            .as_str()
            .map(|name| name.replace('-', "_"))
    })
}

/// The crate owning `rel` (`crates` sorted deepest first).
fn crate_index(crates: &[RustCrate], rel: &str) -> Option<usize> {
    crates
        .iter()
        .position(|c| c.dir.is_empty() || rel == c.dir || rel.starts_with(&format!("{}/", c.dir)))
}

fn rust_edges(
    files: &[InventoryFile],
    contents: &[Option<String>],
    by_path: &HashMap<&str, usize>,
) -> Vec<(usize, usize)> {
    // Crates: every directory holding a Cargo.toml with a [package].
    let mut crates: Vec<RustCrate> = Vec::new();
    for (i, f) in files.iter().enumerate() {
        if f.path == "Cargo.toml" || f.path.ends_with("/Cargo.toml") {
            let dir = parent_dir(&f.path).to_string();
            let name = captured_manifest_text(f, contents, i).and_then(package_name);
            if name.is_some() || by_path.contains_key(join_rel(&dir, "src/lib.rs").as_str()) {
                crates.push(RustCrate {
                    dir,
                    name,
                    modules: HashMap::new(),
                });
            }
        }
    }
    if crates.is_empty() {
        return Vec::new();
    }
    // Deepest crate dir first, so a nested crate wins over the workspace root.
    crates.sort_by_key(|c| {
        std::cmp::Reverse(c.dir.matches('/').count() + usize::from(!c.dir.is_empty()))
    });

    // Module ids of every library-side file (`<crate>/src/**`, not src/bin).
    let mut file_module: HashMap<usize, (usize, Vec<String>)> = HashMap::new();
    for (i, f) in files.iter().enumerate() {
        if f.language != "Rust" {
            continue;
        }
        let Some(ci) = crate_index(&crates, &f.path) else {
            continue;
        };
        let within = if crates[ci].dir.is_empty() {
            f.path.as_str()
        } else {
            &f.path[crates[ci].dir.len() + 1..]
        };
        let Some(src_rel) = within.strip_prefix("src/") else {
            continue;
        };
        if src_rel.starts_with("bin/") {
            continue;
        }
        let mut parts: Vec<String> = src_rel
            .trim_end_matches(".rs")
            .split('/')
            .map(str::to_string)
            .collect();
        if parts.last().is_some_and(|p| p == "mod") {
            parts.pop();
        }
        if parts.as_slice() == ["lib"] || parts.as_slice() == ["main"] {
            parts.clear();
        }
        let key = parts.join("::");
        // lib.rs owns the crate root over main.rs.
        let is_main = src_rel == "main.rs";
        let slot = crates[ci].modules.entry(key).or_insert(i);
        if !is_main && files[*slot].path.ends_with("src/main.rs") {
            *slot = i;
        }
        file_module.insert(i, (ci, parts));
    }
    let names: HashMap<String, usize> = crates
        .iter()
        .enumerate()
        .filter_map(|(i, c)| c.name.clone().map(|n| (n, i)))
        .collect();

    // Longest known prefix of a use path (the empty key is the crate root).
    // Built left to right and cut off at the crate's longest module id, so
    // a megabyte-long `use` line from the fallback line scanner costs one
    // pass, not a re-join per segment. Segments may be empty (`::std`), so
    // the separator goes in after every segment, not only non-empty ones.
    let longest_module: Vec<usize> = crates
        .iter()
        .map(|c| c.modules.keys().map(String::len).max().unwrap_or(0))
        .collect();
    let resolve = |ci: usize, parts: &[String]| -> Option<usize> {
        let mut prefix = String::new();
        let mut longest_match = crates[ci].modules.get("").copied();
        for (n, part) in parts.iter().enumerate() {
            if n > 0 {
                prefix.push_str("::");
            }
            prefix.push_str(part);
            if prefix.len() > longest_module[ci] {
                break;
            }
            if let Some(&idx) = crates[ci].modules.get(&prefix) {
                longest_match = Some(idx);
            }
        }
        longest_match
    };

    let mut edges = Vec::new();
    for (i, f) in files.iter().enumerate() {
        if f.language != "Rust" {
            continue;
        }
        let Some(content) = contents[i].as_deref() else {
            continue;
        };
        let own = file_module.get(&i).cloned();
        let own_crate = own
            .as_ref()
            .map(|(c, _)| *c)
            .or_else(|| crate_index(&crates, &f.path));
        for path in rust_use_paths(content) {
            let Some(first) = path.first().map(String::as_str) else {
                continue;
            };
            let target = match first {
                "crate" => own_crate.and_then(|c| resolve(c, &path[1..])),
                "self" | "super" => own.as_ref().and_then(|(c, module)| {
                    let mut base = module.clone();
                    let mut rest = &path[..];
                    if rest.first().is_some_and(|p| p == "self") {
                        rest = &rest[1..];
                    }
                    while rest.first().is_some_and(|p| p == "super") {
                        base.pop()?;
                        rest = &rest[1..];
                    }
                    base.extend(rest.iter().cloned());
                    resolve(*c, &base)
                }),
                name => match names.get(name) {
                    Some(&c) => resolve(c, &path[1..]),
                    // 2018 uniform paths: a child module in scope.
                    None => own.as_ref().and_then(|(c, module)| {
                        let mut child = module.clone();
                        child.push(name.to_string());
                        crates[*c]
                            .modules
                            .contains_key(&child.join("::"))
                            .then(|| {
                                let mut full = module.clone();
                                full.extend(path.iter().cloned());
                                resolve(*c, &full)
                            })
                            .flatten()
                    }),
                },
            };
            if let Some(t) = target {
                edges.push((i, t));
            }
        }
    }
    edges
}

// --- Python -----------------------------------------------------------------

static PY_IMPORT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^\s*import\s+([\w\.]+(?:\s+as\s+\w+)?(?:\s*,\s*[\w\.]+(?:\s+as\s+\w+)?)*)")
        .expect("valid regex")
});
static PY_FROM: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^\s*from\s+(\.*)([\w\.]*)\s+import\s+\(?\s*([\w\s,\*]+)").expect("valid regex")
});

/// Dotted module name of a Python file under `base` ("" = repo root):
/// `pkg/mod.py` → `pkg.mod`, `pkg/__init__.py` → `pkg`.
fn python_module_name(rel: &str) -> Option<String> {
    let stem = rel
        .strip_suffix(".py")
        .or_else(|| rel.strip_suffix(".pyi"))?;
    let mut parts: Vec<&str> = stem.split('/').collect();
    if parts.last() == Some(&"__init__") {
        parts.pop();
    }
    (!parts.is_empty()).then(|| parts.join("."))
}

fn python_edges(files: &[InventoryFile], contents: &[Option<String>]) -> Vec<(usize, usize)> {
    // Module name → file, rooted at the repository and at src/, lib/.
    let mut modules: HashMap<String, usize> = HashMap::new();
    for (i, f) in files.iter().enumerate() {
        if f.language != "Python" {
            continue;
        }
        for base in ["", "src/", "lib/", "python/"] {
            if let Some(rel) = f.path.strip_prefix(base) {
                if let Some(name) = python_module_name(rel) {
                    modules.entry(name).or_insert(i);
                }
            }
        }
    }
    if modules.is_empty() {
        return Vec::new();
    }
    // Longest known prefix of a dotted import. Built left to right in one
    // pass and cut off at the longest module name: an import line is
    // untrusted and may be megabytes long, so the work must be bounded by
    // the repository's own names, not by the line (re-joining the remaining
    // path for every component was quadratic in the line).
    let longest_module = modules.keys().map(String::len).max().unwrap_or(0);
    let resolve_longest = |dotted: &str| -> Option<usize> {
        let mut prefix = String::new();
        let mut longest_match = None;
        for part in dotted.split('.').filter(|p| !p.is_empty()) {
            if !prefix.is_empty() {
                prefix.push('.');
            }
            prefix.push_str(part);
            if prefix.len() > longest_module {
                break;
            }
            if let Some(&i) = modules.get(&prefix) {
                longest_match = Some(i);
            }
        }
        longest_match
    };
    let mut edges = Vec::new();
    for (i, f) in files.iter().enumerate() {
        if f.language != "Python" {
            continue;
        }
        let Some(content) = contents[i].as_deref() else {
            continue;
        };
        let own = python_module_name(&f.path).unwrap_or_default();
        let is_package = f.path.ends_with("__init__.py");
        for line in content.lines() {
            if let Some(c) = PY_IMPORT.captures(line) {
                for item in c[1].split(',') {
                    let module = item.split_whitespace().next().unwrap_or_default();
                    if let Some(t) = resolve_longest(module) {
                        edges.push((i, t));
                    }
                }
            } else if let Some(c) = PY_FROM.captures(line) {
                let level = c[1].len();
                let module = &c[2];
                let base = if level == 0 {
                    String::new()
                } else {
                    let mut pkg: Vec<&str> = own.split('.').filter(|p| !p.is_empty()).collect();
                    if !is_package {
                        pkg.pop();
                    }
                    for _ in 1..level {
                        pkg.pop();
                    }
                    pkg.join(".")
                };
                let target_module = [base.as_str(), module]
                    .iter()
                    .filter(|p| !p.is_empty())
                    .copied()
                    .collect::<Vec<_>>()
                    .join(".");
                let mut resolved = false;
                if target_module.len() <= longest_module {
                    for name in c[3].split(',') {
                        let name = name.split_whitespace().next().unwrap_or_default();
                        if name.is_empty() || name == "*" {
                            continue;
                        }
                        let sub_len = if target_module.is_empty() {
                            name.len()
                        } else {
                            target_module.len() + 1 + name.len()
                        };
                        if sub_len > longest_module {
                            continue;
                        }
                        let sub = if target_module.is_empty() {
                            name.to_string()
                        } else {
                            format!("{target_module}.{name}")
                        };
                        if let Some(&t) = modules.get(&sub) {
                            edges.push((i, t));
                            resolved = true;
                        }
                    }
                }
                if !resolved && !target_module.is_empty() {
                    if let Some(t) = resolve_longest(&target_module) {
                        edges.push((i, t));
                    }
                }
            }
        }
    }
    edges
}

// --- JavaScript / TypeScript ------------------------------------------------

static JS_SPECIFIER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r#"(?:\bfrom\s*|\bimport\s*\(?\s*|\brequire\s*\(\s*|\bexport\s*\*\s*from\s*)['"](\.{1,2}/[^'"]*)['"]"#,
    )
    .expect("valid regex")
});

const JS_EXTENSIONS: &[&str] = &[
    "ts", "tsx", "js", "jsx", "mjs", "cjs", "mts", "cts", "vue", "svelte",
];

fn js_edges(
    files: &[InventoryFile],
    contents: &[Option<String>],
    by_path: &HashMap<&str, usize>,
) -> Vec<(usize, usize)> {
    let mut edges = Vec::new();
    for (i, f) in files.iter().enumerate() {
        if !matches!(f.language, "JavaScript" | "TypeScript" | "Vue" | "Svelte") {
            continue;
        }
        let Some(content) = contents[i].as_deref() else {
            continue;
        };
        let dir = parent_dir(&f.path);
        for c in JS_SPECIFIER.captures_iter(content) {
            let Some(base) = normalize_rel(&join_rel(dir, &c[1])) else {
                continue;
            };
            let mut candidates = vec![base.clone()];
            let stem = base
                .strip_suffix(".js")
                .or_else(|| base.strip_suffix(".jsx"))
                .or_else(|| base.strip_suffix(".mjs"));
            for ext in JS_EXTENSIONS {
                candidates.push(format!("{base}.{ext}"));
                if let Some(stem) = stem {
                    candidates.push(format!("{stem}.{ext}"));
                }
                candidates.push(join_rel(&base, &format!("index.{ext}")));
            }
            if let Some(&t) = candidates.iter().find_map(|c| by_path.get(c.as_str())) {
                edges.push((i, t));
            }
        }
    }
    edges
}

// --- Go ---------------------------------------------------------------------

static GO_IMPORT_SINGLE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?m)^\s*import\s+(?:[\w\.]+\s+)?"([^"]+)""#).expect("valid regex")
});
static GO_IMPORT_BLOCK: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"(?s)\bimport\s*\((.*?)\)"#).expect("valid regex"));
static GO_QUOTED: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#""([^"]+)""#).expect("valid regex"));

fn go_edges(files: &[InventoryFile], contents: &[Option<String>]) -> Vec<(usize, usize)> {
    // go.mod dir → module path.
    let mut modules: Vec<(String, String)> = files
        .iter()
        .enumerate()
        .filter(|(_, f)| f.path == "go.mod" || f.path.ends_with("/go.mod"))
        .filter_map(|(i, f)| {
            let module = captured_manifest_text(f, contents, i)?
                .lines()
                .find_map(|l| l.trim().strip_prefix("module "))?
                .trim()
                .trim_matches('"')
                .to_string();
            Some((parent_dir(&f.path).to_string(), module))
        })
        .collect();
    if modules.is_empty() {
        return Vec::new();
    }
    modules.sort_by_key(|(dir, _)| std::cmp::Reverse(dir.len()));
    // Package dir → non-test Go files.
    let mut packages: HashMap<&str, Vec<usize>> = HashMap::new();
    for (i, f) in files.iter().enumerate() {
        if f.language == "Go" && !f.path.ends_with("_test.go") {
            packages.entry(parent_dir(&f.path)).or_default().push(i);
        }
    }
    let mut edges = Vec::new();
    for (i, f) in files.iter().enumerate() {
        if f.language != "Go" {
            continue;
        }
        let Some(content) = contents[i].as_deref() else {
            continue;
        };
        let mut imports: Vec<String> = GO_IMPORT_SINGLE
            .captures_iter(content)
            .map(|c| c[1].to_string())
            .collect();
        for block in GO_IMPORT_BLOCK.captures_iter(content) {
            imports.extend(GO_QUOTED.captures_iter(&block[1]).map(|c| c[1].to_string()));
        }
        for import in imports {
            for (dir, module) in &modules {
                let rest = if import == *module {
                    Some("")
                } else {
                    import.strip_prefix(&format!("{module}/"))
                };
                if let Some(rest) = rest {
                    let pkg_dir = if rest.is_empty() {
                        dir.clone()
                    } else {
                        join_rel(dir, rest)
                    };
                    for &t in packages.get(pkg_dir.as_str()).into_iter().flatten() {
                        edges.push((i, t));
                    }
                    break;
                }
            }
        }
    }
    edges
}

// ---------------------------------------------------------------------------
// Entry points
// ---------------------------------------------------------------------------

fn detect_entry_points(files: &[InventoryFile], contents: &[Option<String>]) -> HashSet<String> {
    let by_path: HashSet<&str> = files.iter().map(|f| f.path.as_str()).collect();
    let mut out: HashSet<String> = HashSet::new();
    let add = |p: String, out: &mut HashSet<String>| {
        if let Some(p) = normalize_rel(&p) {
            if by_path.contains(p.as_str()) {
                out.insert(p);
            }
        }
    };
    for (i, f) in files.iter().enumerate() {
        if f.role != FileRole::Production || f.binary {
            continue;
        }
        let path = f.path.as_str();
        let name = path.rsplit('/').next().unwrap_or(path);
        let dir = parent_dir(path);
        let content = contents[i].as_deref().unwrap_or_default();
        let is_entry = match f.language {
            "Rust" => {
                path.ends_with("src/main.rs")
                    || path.ends_with("src/lib.rs")
                    || dir.ends_with("src/bin")
                    || (dir.contains("src/bin/") && name == "main.rs")
                    || path == "build.rs"
            }
            "Python" => {
                name == "__main__.py"
                    || (dir.is_empty()
                        && matches!(
                            name,
                            "main.py" | "app.py" | "manage.py" | "cli.py" | "wsgi.py" | "asgi.py"
                        ))
                    || content.contains("if __name__ == \"__main__\"")
                    || content.contains("if __name__ == '__main__'")
            }
            "Go" => content.contains("package main") && content.contains("func main("),
            "C" | "C++" => name.starts_with("main."),
            "JavaScript" | "TypeScript" => {
                (dir.is_empty() || dir == "src") && name.starts_with("index.")
            }
            _ => false,
        };
        if is_entry {
            out.insert(path.to_string());
        }
        if name == "package.json" {
            if let Ok(v) = serde_json::from_str::<serde_json::Value>(content) {
                for key in ["main", "module", "browser"] {
                    if let Some(s) = v.get(key).and_then(|m| m.as_str()) {
                        add(join_rel(dir, s), &mut out);
                    }
                }
                match v.get("bin") {
                    Some(serde_json::Value::String(s)) => add(join_rel(dir, s), &mut out),
                    Some(serde_json::Value::Object(map)) => {
                        for s in map.values().filter_map(|v| v.as_str()) {
                            add(join_rel(dir, s), &mut out);
                        }
                    }
                    _ => {}
                }
            }
        }
        if name == "Cargo.toml" {
            if let Ok(t) = content.parse::<toml::Table>() {
                for bin in t
                    .get("bin")
                    .and_then(|b| b.as_array())
                    .into_iter()
                    .flatten()
                {
                    if let Some(p) = bin.get("path").and_then(|p| p.as_str()) {
                        add(join_rel(dir, p), &mut out);
                    }
                }
            }
        }
        if name == "pyproject.toml" {
            if let Ok(t) = content.parse::<toml::Table>() {
                let scripts = t
                    .get("project")
                    .and_then(|p| p.get("scripts"))
                    .and_then(|s| s.as_table());
                for target in scripts.into_iter().flat_map(|s| s.values()) {
                    let Some(module) = target.as_str().and_then(|s| s.split(':').next()) else {
                        continue;
                    };
                    let rel = module.replace('.', "/");
                    for base in ["", "src/"] {
                        add(join_rel(dir, &format!("{base}{rel}.py")), &mut out);
                        add(join_rel(dir, &format!("{base}{rel}/__init__.py")), &mut out);
                    }
                }
            }
        }
    }
    // Configured paths only count when they are production files.
    out.retain(|p| {
        files
            .iter()
            .any(|f| f.path == *p && f.role == FileRole::Production)
    });
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(root: &Path, rel: &str, content: &str) {
        let path = root.join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, content).unwrap();
    }

    /// A small Rust crate with a known import structure:
    /// `util` is imported by lib, a, b (in-degree 3); `a` by b (1).
    fn rust_fixture() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        let r = dir.path();
        write(
            r,
            "Cargo.toml",
            "[package]\nname = \"demo-crate\"\nversion = \"0.1.0\"\n",
        );
        write(
            r,
            "src/lib.rs",
            "pub mod a;\npub mod b;\npub mod util;\nuse crate::util::helper;\n",
        );
        write(
            r,
            "src/main.rs",
            "use demo_crate::a::run;\nfn main() { run(); }\n",
        );
        write(
            r,
            "src/a.rs",
            "use crate::util::helper;\npub fn run() { helper(); }\n",
        );
        write(
            r,
            "src/b/mod.rs",
            "use super::util;\nuse super::a::run;\npub fn go() {\n    util::helper();\n    run();\n}\n",
        );
        write(r, "src/util.rs", "pub fn helper() {}\n");
        write(
            r,
            "tests/it.rs",
            "use demo_crate::util::helper;\n#[test]\nfn t() { helper(); }\n",
        );
        write(r, "README.md", "# demo\n\nline\n");
        write(r, "assets/logo.bin", "\u{0}\u{1}\u{2}binary");
        write(
            r,
            "src/gen.rs",
            "// @generated by a tool\npub const X: u8 = 1;\n",
        );
        dir
    }

    #[test]
    fn inventory_counts_languages_sizes_and_roles() {
        let dir = rust_fixture();
        let inv = RepoInventory::scan(dir.path()).unwrap();
        // Not a git repo: honest status.
        assert_eq!(inv.gitignore, GitignoreStatus::NotAGitRepository);
        assert_eq!(inv.totals.files, 10);
        assert_eq!(inv.binary_files, 1);
        let rust = inv.languages.iter().find(|l| l.language == "Rust").unwrap();
        assert_eq!(rust.files, 7);
        // 4 + 2 + 2 + 6 + 1 + 3 + 2 lines.
        assert_eq!(rust.lines, 20);
        let md = inv
            .languages
            .iter()
            .find(|l| l.language == "Markdown")
            .unwrap();
        assert!(!md.code);
        assert_eq!(md.lines, 3);
        let role = |p: &str| inv.files.iter().find(|f| f.path == p).unwrap().role;
        assert_eq!(role("tests/it.rs"), FileRole::Test);
        assert_eq!(role("src/gen.rs"), FileRole::Generated);
        assert_eq!(role("src/a.rs"), FileRole::Production);
        // Bytes are the real file sizes.
        let util = inv.files.iter().find(|f| f.path == "src/util.rs").unwrap();
        assert_eq!(util.bytes, "pub fn helper() {}\n".len() as u64);
        // Largest code file first: src/b/mod.rs (6 lines); generated excluded.
        assert_eq!(inv.largest_code_files[0].path, "src/b/mod.rs");
        assert!(inv
            .largest_code_files
            .iter()
            .all(|f| f.path != "src/gen.rs"));
    }

    #[test]
    fn centrality_is_import_in_degree_in_order() {
        let dir = rust_fixture();
        let inv = RepoInventory::scan(dir.path()).unwrap();
        let deg = |p: &str| inv.files.iter().find(|f| f.path == p).unwrap().in_degree;
        // util: lib (crate::util), a (crate::util), b (super::util); the
        // test importer (tests/it.rs) does not count.
        assert_eq!(deg("src/util.rs"), 3);
        // a: main (demo_crate::a), b (super::a).
        assert_eq!(deg("src/a.rs"), 2);
        assert_eq!(deg("src/b/mod.rs"), 0);
        // most_central: production only, highest in-degree first.
        assert_eq!(inv.most_central[0].path, "src/util.rs");
        assert_eq!(inv.most_central[1].path, "src/a.rs");
        assert_eq!(inv.centrality_metric, CENTRALITY_METRIC);
        assert_eq!(
            inv.entry_points,
            vec!["src/lib.rs".to_string(), "src/main.rs".to_string()]
        );
    }

    #[test]
    fn reading_plan_orders_entries_then_hubs_then_rest() {
        let dir = rust_fixture();
        let inv = RepoInventory::scan(dir.path()).unwrap();
        let plan = inv.review_plan(ReviewScope::whole_repository());
        let order: Vec<&str> = plan.plan.iter().map(|e| e.path.as_str()).collect();
        assert_eq!(
            order,
            vec![
                "src/lib.rs",
                "src/main.rs",
                "src/util.rs",
                "src/a.rs",
                "src/b/mod.rs"
            ]
        );
        assert_eq!(plan.plan[2].reason, PlanReason::Hub);
        assert_eq!(plan.relevant.files, 5);
        // Tests are in scope only when asked for.
        let with_tests =
            inv.review_plan(resolve_review_scope("review the code and its tests", &inv));
        assert!(with_tests.plan.iter().any(|e| e.path == "tests/it.rs"));
    }

    #[test]
    fn scope_maps_named_directories_files_and_core() {
        let dir = rust_fixture();
        let inv = RepoInventory::scan(dir.path()).unwrap();
        let scope = resolve_review_scope("review src/b for bugs", &inv);
        assert_eq!(scope.prefixes, vec!["src/b".to_string()]);
        let plan = inv.review_plan(scope);
        assert_eq!(plan.plan.len(), 1);
        assert_eq!(
            resolve_review_scope("audit util.rs", &inv).prefixes,
            vec!["src/util.rs".to_string()]
        );
        // A bare directory basename.
        assert_eq!(
            resolve_review_scope("can you review b please", &inv)
                .prefixes
                .len(),
            0,
            "len<3 ignored"
        );
        // Case-insensitive, suffix and absolute paths (review 2026-09-27).
        assert_eq!(
            resolve_review_scope("review SRC/B for bugs", &inv).prefixes,
            vec!["src/b".to_string()]
        );
        assert_eq!(
            resolve_review_scope("audit b/mod.rs", &inv).prefixes,
            vec!["src/b/mod.rs".to_string()]
        );
        let abs = format!("review {}/src/util.rs please", inv.root);
        assert_eq!(
            resolve_review_scope(&abs, &inv).prefixes,
            vec!["src/util.rs".to_string()]
        );
        // A bare word narrows only as a noun phrase.
        write(dir.path(), "src/memory/store.rs", "pub fn s() {}\n");
        write(dir.path(), "src/safety/check.rs", "pub fn c() {}\n");
        let inv = RepoInventory::scan(dir.path()).unwrap();
        assert_eq!(
            resolve_review_scope("review the code for memory safety issues", &inv),
            ReviewScope::whole_repository()
        );
        assert_eq!(
            resolve_review_scope("review the memory module", &inv).prefixes,
            vec!["src/memory".to_string()]
        );
        assert_eq!(
            resolve_review_scope("audit safety/ for panics", &inv).prefixes,
            vec!["src/safety".to_string()]
        );
        let missing = resolve_review_scope("review the ledger module", &inv);
        assert_eq!(missing.unresolved, vec!["ledger module".to_string()]);
        // A named scope that matches nothing is said, not widened silently.
        let missing = resolve_review_scope("review src/nope for bugs", &inv);
        assert!(missing.prefixes.is_empty());
        assert_eq!(missing.unresolved, vec!["src/nope".to_string()]);
        assert!(
            missing.label.contains("scope not resolved: src/nope"),
            "{}",
            missing.label
        );
        let core = resolve_review_scope("can you review the demo core do not code", &inv);
        assert!(core.core);
        assert_eq!(
            resolve_review_scope("review this repository", &inv),
            ReviewScope::whole_repository()
        );
    }

    /// A mixed-case FILE name at the root or deeper scopes the review to that
    /// file (0.9.4: "Review Cargo.toml and report problems" widened to the
    /// whole repository — found while wiring the shard reader, where the
    /// wrong scope would have sent 3.8M tokens of shard reads).
    #[test]
    fn a_mixed_case_file_name_scopes_to_that_file() {
        let dir = tempfile::tempdir().unwrap();
        let r = dir.path();
        write(r, "Cargo.toml", "[package]\nname = \"demo\"\n");
        write(r, "src/lib.rs", "pub mod api;\n");
        write(r, "src/Api/Client.rs", "pub fn g() {}\n");
        let inv = RepoInventory::scan(r).unwrap();
        let scope = resolve_review_scope("Review Cargo.toml and report problems.", &inv);
        assert_eq!(scope.prefixes, vec!["Cargo.toml".to_string()], "{scope:?}");
        assert!(scope.unresolved.is_empty(), "{scope:?}");
        assert_eq!(
            resolve_review_scope("review Client.rs", &inv).prefixes,
            vec!["src/Api/Client.rs".to_string()]
        );
        assert_eq!(
            resolve_review_scope("review src/api for bugs", &inv).prefixes,
            vec!["src/Api".to_string()]
        );
    }

    /// Review 2026-09-27 (F3): a code file that cannot be read left the
    /// scope silently (`code: false`), shrinking the denominator the review
    /// gate measures against. It is named instead.
    #[cfg(unix)]
    #[test]
    fn unreadable_code_files_are_named_not_dropped() {
        use std::os::unix::fs::PermissionsExt;
        let dir = rust_fixture();
        let locked = dir.path().join("src/locked.rs");
        std::fs::write(&locked, "pub fn hidden() {}\n").unwrap();
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o000)).unwrap();
        if std::fs::read(&locked).is_ok() {
            return; // running as root: permissions do not bite
        }
        let inv = RepoInventory::scan(dir.path()).unwrap();
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o644)).unwrap();
        assert!(
            inv.unreadable
                .iter()
                .any(|u| u.starts_with("src/locked.rs (read failed")),
            "{:?}",
            inv.unreadable
        );
        let plan = inv.review_plan(ReviewScope::whole_repository());
        assert!(plan.plan.iter().all(|e| e.path != "src/locked.rs"));
        assert_eq!(plan.unreadable.len(), 1, "{:?}", plan.unreadable);
        assert!(inv
            .render_text(Some(&plan))
            .contains("unreadable, not counted: 1 code files"));
        assert!(inv
            .render_compact(&plan, 2_000)
            .contains("Unreadable, not counted"));
        // Out of scope: not reported for that scope.
        let scoped = inv.review_plan(resolve_review_scope("review src/b", &inv));
        assert!(scoped.unreadable.is_empty());
    }

    /// A code file over `MAX_TEXT_BYTES` is "never opened in full": the test
    /// partition must not read and `syn`-parse it by path behind the size
    /// rule (the tree costs ~130 bytes per byte of source), so the
    /// `#[cfg(test)] mod` it declares contributes no edge.
    #[test]
    fn oversized_code_files_are_not_parsed_for_the_test_partition() {
        let dir = rust_fixture();
        let mut big = String::from("#[cfg(test)]\n#[path = \"a.rs\"]\nmod a;\n");
        while big.len() as u64 <= MAX_TEXT_BYTES {
            big.push_str("// padding so the file is over the limit\n");
        }
        write(dir.path(), "src/big.rs", &big);
        let inv = RepoInventory::scan(dir.path()).unwrap();
        assert!(
            inv.unreadable
                .iter()
                .any(|u| u.starts_with("src/big.rs (over ")),
            "{:?}",
            inv.unreadable
        );
        let role = |p: &str| inv.files.iter().find(|f| f.path == p).unwrap().role;
        assert_eq!(role("src/a.rs"), FileRole::Production);
    }

    #[cfg(any(unix, windows))]
    #[test]
    fn hard_linked_code_files_are_named_unreadable_not_ingested() {
        let dir = rust_fixture();
        let outside = tempfile::tempdir().unwrap();
        let private = outside.path().join("private.rs");
        std::fs::write(&private, "pub fn private_material() {}\n").unwrap();
        let alias = dir.path().join("src/public_looking.rs");
        std::fs::hard_link(&private, &alias).unwrap();

        let inventory = RepoInventory::scan(dir.path()).unwrap();
        assert!(
            inventory
                .unreadable
                .iter()
                .any(|item| item.starts_with("src/public_looking.rs (read failed")),
            "{:?}",
            inventory.unreadable
        );
        let file = inventory
            .files
            .iter()
            .find(|file| file.path == "src/public_looking.rs")
            .expect("hard-link candidate remains visible for honest coverage accounting");
        assert!(!file.code);
        assert!(file.unreadable.is_some());
        assert!(inventory
            .review_plan(ReviewScope::whole_repository())
            .unreadable
            .iter()
            .any(|item| item.starts_with("src/public_looking.rs")));
    }

    #[test]
    fn cargo_package_name_resolves_an_import() {
        let dir = tempfile::tempdir().unwrap();
        let r = dir.path();
        write(r, "Cargo.toml", "[package]\nname = \"demo-crate\"\n");
        write(r, "src/lib.rs", "pub mod api;\n");
        write(r, "src/api.rs", "pub fn run() {}\n");
        write(
            r,
            "src/main.rs",
            "use demo_crate::api::run;\nfn main() { run(); }\n",
        );
        let inv = RepoInventory::scan(r).unwrap();
        let api = inv.files.iter().find(|f| f.path == "src/api.rs").unwrap();
        assert_eq!(api.in_degree, 1);
    }

    #[cfg(any(unix, windows))]
    #[test]
    fn hard_linked_cargo_manifest_is_not_parsed() {
        let dir = tempfile::tempdir().unwrap();
        let r = dir.path();
        write(r, "src/lib.rs", "pub mod api;\n");
        write(r, "src/api.rs", "pub fn run() {}\n");
        write(
            r,
            "src/main.rs",
            "use demo_crate::api::run;\nfn main() { run(); }\n",
        );
        let outside = tempfile::tempdir().unwrap();
        let private_manifest = outside.path().join("Cargo.toml");
        std::fs::write(&private_manifest, "[package]\nname = \"demo-crate\"\n").unwrap();
        std::fs::hard_link(&private_manifest, r.join("Cargo.toml")).unwrap();

        let inv = RepoInventory::scan(r).unwrap();
        let manifest = inv
            .files
            .iter()
            .find(|f| f.path == "Cargo.toml")
            .expect("refused manifest stays in the inventory");
        assert_eq!(manifest.lines, 0);
        let api = inv.files.iter().find(|f| f.path == "src/api.rs").unwrap();
        assert_eq!(api.in_degree, 0);
        assert!(
            inv.truncated(),
            "hard-linked Cargo.toml refusal must mark inventory truncated"
        );
        assert!(
            inv.refused_files()
                .iter()
                .any(|item| item.starts_with("Cargo.toml (read failed")),
            "expected Cargo.toml in refused_files, got {:?}",
            inv.refused_files()
        );
        let json_val = serde_json::to_value(&inv).unwrap();
        assert_eq!(json_val["truncated"], true);
        assert!(json_val["refused_files"]
            .as_array()
            .is_some_and(|arr| arr.iter().any(|v| {
                v.as_str()
                    .is_some_and(|s| s.starts_with("Cargo.toml (read failed"))
            })));
        let text = inv.render_text(None);
        assert!(
            text.contains("refused_files:") && text.contains("Cargo.toml"),
            "expected refused_files line in render_text:\n{text}"
        );
    }

    #[test]
    fn python_js_and_go_imports_resolve() {
        let dir = tempfile::tempdir().unwrap();
        let r = dir.path();
        write(r, "pkg/__init__.py", "from .core import slug\n");
        write(r, "pkg/core.py", "import re\nfrom pkg import special\n");
        write(r, "pkg/special.py", "X = 1\n");
        write(r, "pkg/__main__.py", "from pkg.core import slug\n");
        write(
            r,
            "web/src/index.ts",
            "import { a } from './lib/a';\nconst b = require('./lib/b.js');\n",
        );
        write(r, "web/src/lib/a.ts", "export const a = 1;\n");
        write(r, "web/src/lib/b.ts", "export const b = 2;\n");
        write(r, "go.mod", "module example.com/app\n\ngo 1.21\n");
        write(r, "cmd/app/main.go", "package main\n\nimport (\n\t\"fmt\"\n\t\"example.com/app/internal/store\"\n)\n\nfunc main() { fmt.Println(store.X) }\n");
        write(
            r,
            "internal/store/store.go",
            "package store\n\nconst X = 1\n",
        );
        let inv = RepoInventory::scan(r).unwrap();
        let deg = |p: &str| inv.files.iter().find(|f| f.path == p).unwrap().in_degree;
        assert_eq!(deg("pkg/core.py"), 2, "relative + absolute from-import");
        assert_eq!(deg("pkg/special.py"), 1);
        assert_eq!(deg("web/src/lib/a.ts"), 1);
        assert_eq!(deg("web/src/lib/b.ts"), 1, ".js specifier resolves to .ts");
        assert_eq!(deg("internal/store/store.go"), 1);
        assert!(inv.entry_points.contains(&"pkg/__main__.py".to_string()));
        assert!(inv.entry_points.contains(&"cmd/app/main.go".to_string()));
    }

    /// A dotted import with far more components than any module name
    /// (megabytes of `import a.a.a…` in one line) resolves to its longest
    /// known prefix in one pass; re-joining per component was quadratic.
    #[test]
    fn long_import_paths_resolve_in_linear_time() {
        let dir = tempfile::tempdir().unwrap();
        let r = dir.path();
        write(r, "a.py", "x = 1\n");
        write(r, "a/b.py", "y = 2\n");
        let dotted = vec!["a"; 200_000].join(".");
        write(r, "app.py", &format!("import {dotted}\n"));
        write(r, "cli.py", &format!("from a.b.{dotted} import z\n"));
        write(r, "Cargo.toml", "[package]\nname = \"demo\"\n");
        write(r, "src/lib.rs", "pub mod m;\n");
        write(r, "src/m.rs", "pub fn f() {}\n");
        let segments = vec!["m"; 200_000].join("::");
        // A syntax error sends the file to the line scanner.
        write(r, "src/user.rs", &format!("fn (\nuse crate::{segments};\n"));
        let started = std::time::Instant::now();
        let inv = RepoInventory::scan(r).unwrap();
        let deg = |p: &str| inv.files.iter().find(|f| f.path == p).unwrap().in_degree;
        assert_eq!(deg("a.py"), 1, "import a.a.a… resolves to a");
        assert_eq!(deg("a/b.py"), 1, "from a.b.a.a… import resolves to a.b");
        assert_eq!(deg("src/m.rs"), 1, "crate::m::m… resolves to m");
        assert!(
            started.elapsed() < std::time::Duration::from_secs(20),
            "inventory scan took {:?}",
            started.elapsed()
        );
    }

    #[test]
    fn gitignore_is_applied_inside_a_git_work_tree() {
        let dir = tempfile::tempdir().unwrap();
        let r = dir.path();
        let git = |args: &[&str]| {
            std::process::Command::new("git")
                .args(args)
                .current_dir(r)
                .output()
                .unwrap()
        };
        if !git(&["init", "-q"]).status.success() {
            return; // git unavailable: nothing to assert
        }
        write(r, ".gitignore", "ignored/\n");
        write(r, "keep.py", "x = 1\n");
        write(r, "ignored/skip.py", "y = 2\n");
        let inv = RepoInventory::scan(r).unwrap();
        assert_eq!(inv.gitignore, GitignoreStatus::Applied);
        assert!(inv.files.iter().any(|f| f.path == "keep.py"));
        assert!(inv.files.iter().all(|f| f.path != "ignored/skip.py"));
    }

    /// 0.9.5 review G1: a reviewed repository's `core.fsmonitor=./hook.sh`
    /// (and a clean filter) ran during the inventory's `git ls-files`. The
    /// hardened spawn must run neither.
    #[cfg(unix)]
    #[test]
    fn inventory_git_runs_no_repository_configured_program() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let r = dir.path();
        let git = |args: &[&str]| {
            std::process::Command::new("git")
                .args(args)
                .current_dir(r)
                .output()
                .unwrap()
        };
        if !git(&["init", "-q"]).status.success() {
            return; // git unavailable: nothing to assert
        }
        let marker = r.join("MARKER");
        let hook = r.join("hook.sh");
        std::fs::write(
            &hook,
            format!("#!/bin/sh\necho ran >> '{}'\nexit 0\n", marker.display()),
        )
        .unwrap();
        std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
        write(r, ".gitattributes", "*.py filter=evil\n");
        write(r, "keep.py", "x = 1\n");
        let hook_s = hook.to_str().unwrap();
        assert!(git(&["config", "core.fsmonitor", hook_s]).status.success());
        assert!(git(&["config", "filter.evil.clean", hook_s])
            .status
            .success());

        let inv = RepoInventory::scan(r).unwrap();
        assert_eq!(inv.gitignore, GitignoreStatus::Applied);
        assert!(inv.files.iter().any(|f| f.path == "keep.py"));
        assert!(
            !marker.exists(),
            "inventory git ran a repository-configured program"
        );
    }

    #[test]
    fn compact_rendering_is_token_bounded_and_counts_the_rest() {
        let dir = rust_fixture();
        let inv = RepoInventory::scan(dir.path()).unwrap();
        let plan = inv.review_plan(ReviewScope::whole_repository());
        let full = inv.render_compact(&plan, 10_000);
        assert!(full.contains("- \"src/b/mod.rs\" (6)"));
        let tight = inv.render_compact(&plan, 120);
        assert!(
            crate::token_count::estimate_content_tokens(&tight) <= 120,
            "{tight}"
        );
        assert!(tight.contains("more files"), "{tight}");
        let text = inv.render_text(Some(&plan));
        assert!(text.contains("most central (import in-degree"));
        assert!(text.contains("reading plan: 1. src/lib.rs [entry]"));
    }

    #[test]
    fn compact_rendering_honors_exact_max_tokens_down_to_zero() {
        use crate::token_count::estimate_content_tokens;

        let dir = rust_fixture();
        let inv = RepoInventory::scan(dir.path()).unwrap();
        let plan = inv.review_plan(ReviewScope::whole_repository());

        assert_eq!(inv.render_compact(&plan, 0), "");

        let tiny_five = inv.render_compact(&plan, 5);
        assert!(
            estimate_content_tokens(&tiny_five) <= 5,
            "max_tokens=5 produced {} tokens: {tiny_five:?}",
            estimate_content_tokens(&tiny_five)
        );
        assert!(
            tiny_five.contains("5") && tiny_five.contains("omitted"),
            "max_tokens=5 should preserve omitted file count: {tiny_five:?}"
        );

        // Budgets smaller than the full ~111-token header, plus 120.
        for budget in [1, 2, 3, 5, 10, 25, 45, 75, 100, 120] {
            let rendered = inv.render_compact(&plan, budget);
            let measured = estimate_content_tokens(&rendered);
            assert!(
                measured <= budget,
                "render_compact({budget}) returned {measured} tokens: {rendered:?}"
            );
            if budget >= 10 {
                assert!(
                    rendered.contains("more files"),
                    "sub-header budget={budget} must disclose omitted reading-plan files: {rendered:?}"
                );
            }
        }

        // Empty-plan scope must also strictly obey `max_tokens` instead of
        // returning an unmeasured header.
        let empty_dir = tempfile::tempdir().unwrap();
        write(empty_dir.path(), "README.md", "# docs only\n");
        let empty_inv = RepoInventory::scan(empty_dir.path()).unwrap();
        let empty_plan = empty_inv.review_plan(ReviewScope::whole_repository());
        assert!(empty_plan.plan.is_empty());
        assert_eq!(empty_inv.render_compact(&empty_plan, 0), "");
        for budget in [1, 3, 5, 15, 40, 120] {
            let rendered = empty_inv.render_compact(&empty_plan, budget);
            let measured = estimate_content_tokens(&rendered);
            assert!(
                measured <= budget,
                "empty-plan render_compact({budget}) returned {measured} tokens: {rendered:?}"
            );
        }
    }

    #[test]
    fn render_text_shows_control_characters_in_file_names() {
        let dir = tempfile::tempdir().unwrap();
        // Set window title, erase screen, set a scroll region.
        let hostile = "a\u{1b}]0;PWNED\u{7}\u{1b}[2J\u{1b}[1;2rb.py";
        write(dir.path(), hostile, "x = 1\n");
        let inv = RepoInventory::scan(dir.path()).unwrap();
        let plan = inv.review_plan(ReviewScope::whole_repository());
        assert!(
            plan.plan.iter().any(|e| e.path == hostile),
            "{:?}",
            plan.plan
        );
        let text = inv.render_text(Some(&plan));
        assert!(
            !text.contains('\u{1b}') && !text.contains('\u{7}'),
            "{text:?}"
        );
        assert!(
            text.contains("a\\u{1b}]0;PWNED\\u{7}\\u{1b}[2J\\u{1b}[1;2rb.py"),
            "{text}"
        );
        // The model-facing form and the plan itself keep the name verbatim.
        assert!(inv
            .render_compact(&plan, 10_000)
            .contains("\\u001b]0;PWNED"));
    }

    #[test]
    fn number_formatting() {
        assert_eq!(group(0), "0");
        assert_eq!(group(1234567), "1,234,567");
        assert_eq!(human_bytes(512), "512 B");
        assert_eq!(human_bytes(2048), "2.0 KB");
    }

    #[test]
    fn git_failures_are_distinguished_from_not_a_git_repository() {
        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), "src/lib.rs", "pub fn ok() {}\n");

        // Missing git executable -> GitCommandFailed, never NotAGitRepository.
        let missing =
            probe_git_visible_files_with_program(dir.path(), "selfware-definitely-missing-git-bin");
        assert!(
            matches!(missing, GitVisibleProbe::GitCommandFailed(ref msg) if msg.contains("failed to spawn")),
            "expected GitCommandFailed on spawn error, got {missing:?}"
        );

        // Corrupt `.git` worktree file (`gitdir: /nonexistent/...`) makes `git ls-files`
        // fail with a real git error rather than "not a git repository" (when git is present).
        let broken = tempfile::tempdir().unwrap();
        write(
            broken.path(),
            ".git",
            "gitdir: /definitely/missing/gitdir/path\n",
        );
        write(broken.path(), "src/lib.rs", "pub fn f() {}\n");
        if std::process::Command::new("git")
            .arg("--version")
            .output()
            .is_ok_and(|o| o.status.success())
        {
            let inv = RepoInventory::scan(broken.path()).unwrap();
            assert!(
                matches!(inv.gitignore, GitignoreStatus::GitCommandFailed(_)),
                "corrupt gitdir must report GitCommandFailed, got {:?}",
                inv.gitignore
            );
            let rendered = inv.render_text(None);
            assert!(
                rendered.contains("[git failed") && !rendered.contains("[not a git repository:"),
                "render_text must report git failure honestly: {rendered}"
            );
            let broken_plan = inv.review_plan(ReviewScope::whole_repository());
            let broken_compact = inv.render_compact(&broken_plan, 2_000);
            assert!(
                broken_compact.contains("Repository (unfiltered — gitignore NOT applied):")
                    && broken_compact.contains("Incomplete discovery: git failed (")
                    && broken_compact.contains("gitignore NOT applied, walk unfiltered"),
                "render_compact must surface GitCommandFailed unfiltered-totals notice: {broken_compact}"
            );

            // Plain non-git directory (`NotAGitRepository`) keeps clean `render_compact` header.
            let non_git_inv = RepoInventory::scan(dir.path()).unwrap();
            assert_eq!(non_git_inv.gitignore, GitignoreStatus::NotAGitRepository);
            let non_git_plan = non_git_inv.review_plan(ReviewScope::whole_repository());
            let non_git_compact = non_git_inv.render_compact(&non_git_plan, 2_000);
            assert!(
                non_git_compact.starts_with("Repository: ")
                    && !non_git_compact.contains("Incomplete discovery: git failed"),
                "NotAGitRepository must stay clean in render_compact: {non_git_compact}"
            );
        }
    }

    #[test]
    fn probe_git_visible_files_forces_c_locale_for_non_repo_detection() {
        let _env = crate::test_support::EnvGuard::capture(&["LC_ALL", "LANG"]);
        _env.set("LC_ALL", "fr_FR.UTF-8");
        _env.set("LANG", "fr_FR.UTF-8");

        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), "src/lib.rs", "pub fn ok() {}\n");
        if std::process::Command::new("git")
            .arg("--version")
            .output()
            .is_ok_and(|o| o.status.success())
        {
            assert_eq!(
                probe_git_visible_files(dir.path()),
                GitVisibleProbe::NotAGitRepository
            );
        }
    }

    #[test]
    fn top_n_lists_report_totals_truncation_and_more_markers() {
        let dir = tempfile::tempdir().unwrap();
        let r = dir.path();
        write(r, "Cargo.toml", "[package]\nname = \"many-files\"\n");
        let mut lib_src = String::new();
        for i in 0..11 {
            lib_src.push_str(&format!("pub mod m{i:02};\nuse crate::m{i:02}::f{i:02};\n"));
            let body = (0..=i)
                .map(|k| format!("pub fn f{i:02}_{k}() {{}}"))
                .collect::<Vec<_>>()
                .join("\n")
                + &format!("\npub fn f{i:02}() {{}}\n");
            write(r, &format!("src/m{i:02}.rs"), &body);
        }
        lib_src.push_str("pub fn root_entry() {\n");
        for i in 0..11 {
            lib_src.push_str(&format!("    f{i:02}();\n"));
        }
        lib_src.push_str("}\n");
        write(r, "src/lib.rs", &lib_src);

        let inv = RepoInventory::scan(r).unwrap();
        assert_eq!(inv.largest_code_files.len(), TOP_N);
        assert_eq!(inv.largest_code_files_total(), 12);
        assert!(inv.largest_code_files_truncated());

        assert_eq!(inv.most_central.len(), TOP_N);
        assert_eq!(inv.most_central_total(), 11);
        assert!(inv.most_central_truncated());
        assert!(inv.truncated());

        let plan = inv.review_plan(ReviewScope::whole_repository());
        let text = inv.render_text(Some(&plan));
        assert!(
            text.contains("… (+2 more)"),
            "expected largest_code_files +2 more marker in:\n{text}"
        );
        assert!(
            text.contains("… (+1 more)"),
            "expected most_central +1 more marker in:\n{text}"
        );

        let compact = inv.render_compact(&plan, 10_000);
        assert!(
            compact.contains("(+6 more)"),
            "expected render_compact Most central (+6 more) marker in:\n{compact}"
        );

        let json_val = serde_json::to_value(&inv).unwrap();
        assert_eq!(json_val["largest_code_files_total"], 12);
        assert_eq!(json_val["largest_code_files_truncated"], true);
        assert_eq!(json_val["most_central_total"], 11);
        assert_eq!(json_val["most_central_truncated"], true);
        assert_eq!(json_val["truncated"], true);
    }

    #[test]
    fn invalid_utf8_source_is_marked_unreadable_and_excluded_from_imports_and_sets_truncated() {
        let dir = tempfile::tempdir().unwrap();
        let r = dir.path();
        write(r, "Cargo.toml", "[package]\nname = \"utf8-check\"\n");
        write(r, "src/lib.rs", "pub mod clean;\npub fn entry() {}\n");
        write(r, "src/clean.rs", "pub fn clean_fn() {}\n");

        // Non-NUL invalid UTF-8 bytes embedding a fake `use crate::clean;` line:
        // must NOT be lossy-decoded into `import_graph` or counted as valid code.
        let mut corrupt = b"use crate::clean;\n// invalid byte: ".to_vec();
        corrupt.extend_from_slice(&[0xFF, 0xFE, b'\n']);
        std::fs::write(r.join("src/corrupt.rs"), &corrupt).unwrap();

        let inv = RepoInventory::scan(r).unwrap();
        assert!(
            inv.truncated(),
            "invalid UTF-8 source must mark inventory truncated"
        );
        assert_eq!(inv.invalid_utf8(), vec!["src/corrupt.rs".to_string()]);
        assert!(
            inv.unreadable
                .iter()
                .any(|u| u == "src/corrupt.rs (invalid UTF-8)"),
            "{:?}",
            inv.unreadable
        );

        let corrupt_file = inv
            .files
            .iter()
            .find(|f| f.path == "src/corrupt.rs")
            .expect("corrupt file entry");
        assert!(!corrupt_file.code);
        assert!(corrupt_file.invalid_utf8);
        assert_eq!(corrupt_file.lines, 0);

        // `src/clean.rs` must have in_degree 0 because `src/corrupt.rs` was NOT fed to import_graph
        // (and `src/lib.rs` only has `pub mod clean;`, not `use crate::clean`).
        let clean_file = inv
            .files
            .iter()
            .find(|f| f.path == "src/clean.rs")
            .expect("clean file entry");
        assert_eq!(
            clean_file.in_degree, 0,
            "lossy replacement text from invalid UTF-8 must not feed import_graph"
        );

        let json_val = serde_json::to_value(&inv).unwrap();
        assert_eq!(json_val["truncated"], true);
        assert_eq!(
            json_val["invalid_utf8"],
            serde_json::json!(["src/corrupt.rs"])
        );
    }

    #[test]
    fn all_gitignored_work_tree_retains_zero_files_under_applied_status() {
        let dir = tempfile::tempdir().unwrap();
        let r = dir.path();
        let git = |args: &[&str]| {
            std::process::Command::new("git")
                .args(args)
                .current_dir(r)
                .output()
                .unwrap()
        };
        if !git(&["init", "-q"]).status.success() {
            return; // git unavailable: nothing to assert
        }
        write(r, ".gitignore", "*\n");
        write(r, "src/ignored.rs", "pub fn ignored_only() {}\n");

        let inv = RepoInventory::scan(r).unwrap();
        assert_eq!(inv.gitignore, GitignoreStatus::Applied);
        assert!(
            inv.files.is_empty(),
            "all-ignored git work tree must retain 0 files when GitignoreStatus::Applied, got {:?}",
            inv.files
        );
        assert_eq!(inv.totals.files, 0);
        assert_eq!(inv.code.files, 0);
        assert!(!inv.truncated());
        assert!(inv.render_text(None).contains("[gitignore applied;"));
    }

    #[test]
    fn private_root_refusal_and_child_private_pruning_honesty() {
        let parent = tempfile::tempdir().unwrap();
        let private_root = parent.path().join(".claude/project");
        write(&private_root, "src/lib.rs", "pub fn secret() {}\n");

        let inv = RepoInventory::scan(&private_root).unwrap();
        assert!(inv.files.is_empty());
        assert_eq!(inv.gitignore, GitignoreStatus::NotProbed);
        assert!(inv.private_root_refused());
        assert_eq!(inv.walk_errors(), 0);
        assert!(inv.truncated());
        let json_val = serde_json::to_value(&inv).unwrap();
        assert_eq!(json_val["gitignore"], "not_probed");
        assert_eq!(json_val["private_root_refused"], true);
        assert_eq!(json_val["truncated"], true);
        let plan = inv.review_plan(ReviewScope::whole_repository());
        let rendered_text = inv.render_text(Some(&plan));
        assert!(
            rendered_text.contains("gitignore not probed (private discovery root refused)"),
            "{rendered_text}"
        );
        assert!(
            !rendered_text.contains("not a git repository"),
            "{rendered_text}"
        );
        assert!(rendered_text.contains("private_root_refused: true"));
        let rendered_compact = inv.render_compact(&plan, 2_000);
        assert!(rendered_compact.contains("private_root_refused=true"));
        assert!(
            rendered_compact.contains("gitignore not probed (private discovery root refused)"),
            "{rendered_compact}"
        );

        // Child `.selfware` and `.claude` private discovery directories stay unread,
        // and their omission is disclosed in `refused_files` with `truncated == true`
        // (Rule 2 signed off), while a truly clean tree without pruned private children
        // stays `!truncated()`.
        let with_private_children = tempfile::tempdir().unwrap();
        write(
            with_private_children.path(),
            "src/lib.rs",
            "pub fn clean_entry() {}\n",
        );
        write(with_private_children.path(), ".selfware/state.json", "{}\n");
        write(
            with_private_children.path(),
            ".claude/notes.rs",
            "pub fn note() {}\n",
        );
        let pruned_inv = RepoInventory::scan(with_private_children.path()).unwrap();
        assert!(!pruned_inv.private_root_refused());
        assert_eq!(pruned_inv.walk_errors(), 0);
        assert!(pruned_inv.truncated());
        assert!(pruned_inv
            .refused_files()
            .iter()
            .any(|r| r == ".selfware (private discovery directory pruned)"));
        assert!(pruned_inv
            .refused_files()
            .iter()
            .any(|r| r == ".claude (private discovery directory pruned)"));

        let truly_clean = tempfile::tempdir().unwrap();
        write(
            truly_clean.path(),
            "src/lib.rs",
            "pub fn clean_entry() {}\n",
        );
        let truly_clean_inv = RepoInventory::scan(truly_clean.path()).unwrap();
        assert!(!truly_clean_inv.private_root_refused());
        assert_eq!(truly_clean_inv.walk_errors(), 0);
        assert!(!truly_clean_inv.truncated());
    }

    #[cfg(unix)]
    #[test]
    fn unreadable_directory_and_non_code_refusals_mark_inventory_truncated() {
        use std::os::unix::fs::PermissionsExt;

        let dir = tempfile::tempdir().unwrap();
        let r = dir.path();
        write(r, "src/lib.rs", "pub fn ok() {}\n");
        let locked_dir = r.join("src/locked_sub");
        std::fs::create_dir_all(&locked_dir).unwrap();
        std::fs::write(locked_dir.join("hidden.rs"), "pub fn hidden() {}\n").unwrap();
        std::fs::set_permissions(&locked_dir, std::fs::Permissions::from_mode(0o000)).unwrap();
        if std::fs::read_dir(&locked_dir).is_ok() {
            return; // running as root
        }

        let inv = RepoInventory::scan(r).unwrap();
        std::fs::set_permissions(&locked_dir, std::fs::Permissions::from_mode(0o755)).unwrap();

        assert!(inv.walk_errors() >= 1, "expected walk_errors >= 1");
        assert!(inv.truncated());
        let json_val = serde_json::to_value(&inv).unwrap();
        assert!(json_val["walk_errors"].as_u64().unwrap() >= 1);
        assert_eq!(json_val["truncated"], true);
        let plan = inv.review_plan(ReviewScope::whole_repository());
        assert!(inv.render_text(Some(&plan)).contains("walk_errors:"));
        assert!(inv.render_compact(&plan, 2_000).contains("walk_errors="));

        // Non-code unreadable Makefile also sets `refused_files` and `truncated`.
        let dir2 = tempfile::tempdir().unwrap();
        write(dir2.path(), "src/lib.rs", "pub fn ok() {}\n");
        let makefile = dir2.path().join("Makefile");
        std::fs::write(&makefile, "all:\n\tcargo test\n").unwrap();
        std::fs::set_permissions(&makefile, std::fs::Permissions::from_mode(0o000)).unwrap();
        let inv2 = RepoInventory::scan(dir2.path()).unwrap();
        std::fs::set_permissions(&makefile, std::fs::Permissions::from_mode(0o644)).unwrap();
        assert!(inv2.truncated());
        assert!(inv2
            .refused_files()
            .iter()
            .any(|item| item.starts_with("Makefile (read failed")));
    }

    #[cfg(unix)]
    #[test]
    fn non_utf8_git_and_walk_paths_are_recorded_strictly_without_lossy_replacement() {
        use std::ffi::OsStr;
        use std::io::Write;
        use std::os::unix::ffi::OsStrExt;

        let raw_component = OsStr::from_bytes(b"bad\xffname.rs");
        let bad_rel = Path::new("src").join(raw_component);
        let err_escaped = strict_slash_path(&bad_rel).expect_err("non-UTF-8 path must fail");
        assert_eq!(err_escaped, "src/bad\\xffname.rs");
        assert!(!err_escaped.contains('\u{fffd}'));

        let (visible, invalid) = decode_git_ls_files_nul_stdout(b"src/lib.rs\0src/bad\xff.rs\0\0");
        assert!(visible.contains("src/lib.rs"));
        assert_eq!(visible.len(), 1);
        assert_eq!(invalid, vec!["src/bad\\xff.rs".to_string()]);

        // Real git index entry containing raw 0xFF byte (works on APFS & ext4).
        let dir = tempfile::tempdir().unwrap();
        let r = dir.path();
        let git_ok = std::process::Command::new("git")
            .args(["init", "-q"])
            .current_dir(r)
            .output()
            .is_ok_and(|o| o.status.success());
        if !git_ok {
            return;
        }
        write(r, "src/lib.rs", "pub fn clean() {}\n");
        let hash_out = std::process::Command::new("git")
            .args(["hash-object", "-w", "src/lib.rs"])
            .current_dir(r)
            .output()
            .unwrap();
        if !hash_out.status.success() {
            return;
        }
        let blob = String::from_utf8(hash_out.stdout).unwrap();
        let blob = blob.trim();
        let mut child = std::process::Command::new("git")
            .args(["update-index", "-z", "--index-info"])
            .current_dir(r)
            .stdin(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        {
            let stdin = child.stdin.as_mut().unwrap();
            stdin
                .write_all(format!("100644 {blob} 0\t").as_bytes())
                .unwrap();
            stdin.write_all(b"src/non_utf8_\xff.rs\0").unwrap();
        }
        if !child.wait().unwrap().success() {
            return;
        }

        let inv = RepoInventory::scan(r).unwrap();
        assert!(inv.truncated());
        assert_eq!(
            inv.invalid_utf8_paths(),
            &["src/non_utf8_\\xff.rs".to_string()]
        );
        assert!(inv.files.iter().all(|f| !f.path.contains('\u{fffd}')));
        let json_val = serde_json::to_value(&inv).unwrap();
        assert_eq!(
            json_val["invalid_utf8_paths"],
            serde_json::json!(["src/non_utf8_\\xff.rs"])
        );
        assert!(inv
            .render_text(None)
            .contains("invalid_utf8_paths: 1 — src/non_utf8_\\xff.rs"));
    }

    #[cfg(unix)]
    #[test]
    fn symlink_manifest_and_symlink_sources_mark_inventory_truncated_and_refused() {
        let dir = tempfile::tempdir().unwrap();
        let r = dir.path();
        write(r, "src/lib.rs", "pub fn clean() {}\n");

        let outside = tempfile::tempdir().unwrap();
        let ext_manifest = outside.path().join("Cargo.toml");
        std::fs::write(&ext_manifest, "[package]\nname = \"sym-crate\"\n").unwrap();
        let ext_src = outside.path().join("extra.rs");
        std::fs::write(&ext_src, "pub fn sym_fn() {}\n").unwrap();
        let ext_dir = outside.path().join("sub");
        std::fs::create_dir_all(&ext_dir).unwrap();
        std::fs::write(ext_dir.join("mod.rs"), "pub fn hidden_dir_fn() {}\n").unwrap();

        std::os::unix::fs::symlink(&ext_manifest, r.join("Cargo.toml")).unwrap();
        std::os::unix::fs::symlink(&ext_src, r.join("src/sym.rs")).unwrap();
        std::os::unix::fs::symlink(&ext_dir, r.join("src/linked_dir")).unwrap();

        let inv = RepoInventory::scan(r).unwrap();
        assert!(
            inv.truncated(),
            "symlink entries must mark RepoInventory truncated"
        );
        assert_eq!(inv.skipped_symlinks(), 3);
        assert!(inv.files.iter().all(|f| f.path == "src/lib.rs"));
        for expected in [
            "Cargo.toml (symlink refused)",
            "src/linked_dir (symlink refused)",
            "src/sym.rs (symlink refused)",
        ] {
            assert!(
                inv.refused_files().iter().any(|item| item == expected),
                "missing {expected} in {:?}",
                inv.refused_files()
            );
        }
        let json_val = serde_json::to_value(&inv).unwrap();
        assert_eq!(json_val["truncated"], true);
        assert_eq!(json_val["skipped_symlinks"], 3);
    }

    #[cfg(unix)]
    #[test]
    fn gitignored_symlinks_and_hardlinks_remain_refused_and_mark_inventory_incomplete() {
        let dir = tempfile::tempdir().unwrap();
        let r = dir.path();
        let git_ok = std::process::Command::new("git")
            .args(["init", "-q"])
            .current_dir(r)
            .output()
            .is_ok_and(|o| o.status.success());
        if !git_ok {
            return;
        }
        write(
            r,
            ".gitignore",
            "ignored_sym.rs\nsrc/ignored_hard.rs\nignored_sub/\n",
        );
        write(r, "src/lib.rs", "pub fn clean_entry() {}\n");

        let outside = tempfile::tempdir().unwrap();
        let ext_sym_target = outside.path().join("target.rs");
        std::fs::write(&ext_sym_target, "pub fn external_sym() {}\n").unwrap();
        let ext_hard_target = outside.path().join("hard.rs");
        std::fs::write(&ext_hard_target, "pub fn external_hard() {}\n").unwrap();

        std::os::unix::fs::symlink(&ext_sym_target, r.join("ignored_sym.rs")).unwrap();
        std::fs::hard_link(&ext_hard_target, r.join("src/ignored_hard.rs")).unwrap();
        std::fs::create_dir_all(r.join("ignored_sub")).unwrap();
        std::os::unix::fs::symlink(&ext_sym_target, r.join("ignored_sub/nested_sym.txt")).unwrap();

        let inv = RepoInventory::scan(r).unwrap();
        assert_eq!(inv.gitignore, GitignoreStatus::Applied);
        assert!(inv.truncated(), "{inv:?}");
        assert_eq!(inv.skipped_symlinks(), 2, "{inv:?}");
        assert!(
            inv.files
                .iter()
                .all(|f| f.path == "src/lib.rs" || f.path == ".gitignore"),
            "gitignored entries must not be counted in inventory files: {:?}",
            inv.files
        );
        for expected in [
            "ignored_sym.rs (symlink refused)",
            "ignored_sub/nested_sym.txt (symlink refused)",
            "src/ignored_hard.rs (read failed: permission denied (hard link refused))",
        ] {
            assert!(
                inv.refused_files().iter().any(|item| item == expected),
                "missing '{expected}' in refused_files: {:?}",
                inv.refused_files()
            );
        }

        let plan = inv.review_plan(ReviewScope::whole_repository());
        assert!(
            plan.discovery_incomplete(),
            "ReviewPlan must report discovery_incomplete for gitignored symlinks/hardlinks: {plan:?}"
        );
        for expected in [
            "ignored_sym.rs (symlink refused)",
            "ignored_sub/nested_sym.txt (symlink refused)",
            "src/ignored_hard.rs (read failed: permission denied (hard link refused))",
        ] {
            assert!(
                plan.discovery_omissions()
                    .iter()
                    .any(|item| item == expected),
                "missing '{expected}' in discovery_omissions: {:?}",
                plan.discovery_omissions()
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn gitignored_private_named_hardlinks_mark_inventory_and_review_plan_incomplete() {
        // Normal single-link `.env` / `secrets.json` / `selfware.toml` remain excluded without truncation.
        let clean_dir = tempfile::tempdir().unwrap();
        let cr = clean_dir.path();
        if !std::process::Command::new("git")
            .args(["init", "-q"])
            .current_dir(cr)
            .output()
            .is_ok_and(|o| o.status.success())
        {
            return;
        }
        write(cr, ".gitignore", ".env\nsecrets.json\nselfware.toml\n");
        write(cr, "src/lib.rs", "pub fn clean_entry() {}\n");
        write(cr, ".env", "API_KEY=plain\n");
        write(cr, "secrets.json", "{\"k\":\"v\"}\n");
        write(cr, "selfware.toml", "endpoint = \"x\"\n");

        let clean_inv = RepoInventory::scan(cr).unwrap();
        assert!(!clean_inv.truncated(), "{clean_inv:?}");
        assert!(clean_inv.refused_files().is_empty(), "{clean_inv:?}");
        let clean_plan = clean_inv.review_plan(ReviewScope::whole_repository());
        assert!(!clean_plan.discovery_incomplete(), "{clean_plan:?}");

        // Hard-linked gitignored `.env`, `secrets.json`, and `selfware.toml` must be recorded in
        // `refused_files`, mark `inv.truncated()`, and set `plan.discovery_incomplete()`.
        let dir = tempfile::tempdir().unwrap();
        let r = dir.path();
        assert!(std::process::Command::new("git")
            .args(["init", "-q"])
            .current_dir(r)
            .status()
            .unwrap()
            .success());
        write(r, ".gitignore", ".env\nsecrets.json\nselfware.toml\n");
        write(r, "src/lib.rs", "pub fn clean_entry() {}\n");

        let outside = tempfile::tempdir().unwrap();
        let ext_env = outside.path().join("ext.env");
        let ext_sec = outside.path().join("ext_secrets.json");
        let ext_toml = outside.path().join("ext_selfware.toml");
        std::fs::write(&ext_env, "SECRET=1\n").unwrap();
        std::fs::write(&ext_sec, "{\"secret\":1}\n").unwrap();
        std::fs::write(&ext_toml, "api_key = \"secret\"\n").unwrap();

        std::fs::hard_link(&ext_env, r.join(".env")).unwrap();
        std::fs::hard_link(&ext_sec, r.join("secrets.json")).unwrap();
        std::fs::hard_link(&ext_toml, r.join("selfware.toml")).unwrap();

        let inv = RepoInventory::scan(r).unwrap();
        assert_eq!(inv.gitignore, GitignoreStatus::Applied);
        assert!(inv.truncated(), "{inv:?}");
        assert!(
            inv.files
                .iter()
                .all(|f| f.path == "src/lib.rs" || f.path == ".gitignore"),
            "private hard links must never enter inventory files: {:?}",
            inv.files
        );
        for expected in [
            ".env (read failed: permission denied (hard link refused))",
            "secrets.json (read failed: permission denied (hard link refused))",
            "selfware.toml (read failed: permission denied (hard link refused))",
        ] {
            assert!(
                inv.refused_files().iter().any(|item| item == expected),
                "missing '{expected}' in refused_files: {:?}",
                inv.refused_files()
            );
        }
        let plan = inv.review_plan(ReviewScope::whole_repository());
        assert!(plan.discovery_incomplete(), "{plan:?}");
        for expected in [
            ".env (read failed: permission denied (hard link refused))",
            "secrets.json (read failed: permission denied (hard link refused))",
            "selfware.toml (read failed: permission denied (hard link refused))",
        ] {
            assert!(
                plan.discovery_omissions()
                    .iter()
                    .any(|item| item == expected),
                "missing '{expected}' in discovery_omissions: {:?}",
                plan.discovery_omissions()
            );
        }
    }

    #[test]
    fn git_ls_files_output_cap_overflow_fails_closed_and_marks_inventory_truncated() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        if !std::process::Command::new("git")
            .args(["init", "-q"])
            .current_dir(root)
            .output()
            .is_ok_and(|o| o.status.success())
        {
            return;
        }
        std::fs::create_dir_all(root.join("src")).unwrap();
        for idx in 0..8 {
            std::fs::write(
                root.join("src")
                    .join(format!("module_exceeding_tiny_git_cap_{idx:02}.rs")),
                "pub fn f() -> usize { 1 }\n",
            )
            .unwrap();
        }

        // Enforce a tiny 64-byte cap on `git ls-files` stdout capture: bounded subprocess capture
        // aborts the stream instead of allocating unboundedly, surfaces `GitCommandFailed`, and
        // marks BOTH `RepoInventory::truncated()` and `ReviewPlan::discovery_incomplete()` true.
        let inv = RepoInventory::scan_with_git_output_cap(root, 64).unwrap();
        assert!(
            matches!(
                inv.gitignore,
                GitignoreStatus::GitCommandFailed(ref msg) if msg.contains("exceeded 64-byte cap")
            ),
            "expected bounded GitCommandFailed cap error, got {:?}",
            inv.gitignore
        );
        assert!(
            inv.truncated(),
            "overflowed git ls-files capture must mark inventory truncated"
        );
        let plan = inv.review_plan(ReviewScope::whole_repository());
        assert!(
            plan.discovery_incomplete(),
            "overflowed git ls-files capture must mark review plan discovery incomplete"
        );
    }
}
