//! Micro Evolution Mode — For 0.8B-3B Parameter Models
//!
//! Small models struggle with:
//! - Large context windows (>4K tokens)
//! - Complex multi-file reasoning
//! - Precise JSON array formatting
//! - Multi-step search-and-replace
//!
//! This module provides simplified mutation strategies that trade
//! sophistication for reliability on resource-constrained hardware.

use super::tournament::Hypothesis;
use std::path::{Path, PathBuf};

/// Detect if we should use micro mode based on model name.
/// Matches small parameter counts as word-bounded tokens to avoid
/// false positives (e.g. "32b" matching "2b", "13b" matching "3b").
pub fn is_micro_model(model_name: &str) -> bool {
    let name_lower = model_name.to_lowercase();
    if name_lower.contains("tiny") || name_lower.contains("small") {
        return true;
    }
    let micro_sizes = ["0.8b", "1.5b", "1b", "2b", "3b", "4b"];
    for size in &micro_sizes {
        let mut search_from = 0;
        while search_from < name_lower.len() {
            if let Some(pos) = name_lower[search_from..].find(size) {
                let abs_pos = search_from + pos;
                let end_pos = abs_pos + size.len();
                // Check word boundaries: preceding char must not be alphanumeric
                let prev_ok =
                    abs_pos == 0 || !name_lower.as_bytes()[abs_pos - 1].is_ascii_alphanumeric();
                // Following char must not be alphanumeric
                let next_ok = end_pos >= name_lower.len()
                    || !name_lower.as_bytes()[end_pos].is_ascii_alphanumeric();
                if prev_ok && next_ok {
                    return true;
                }
                search_from = abs_pos + 1;
            } else {
                break;
            }
        }
    }
    false
}

/// Maximum context size for micro mode (in characters)
/// ~4K tokens ≈ 16K chars for code
pub const MICRO_MAX_CONTEXT_CHARS: usize = 12_000;

/// Maximum measured token budget for micro mode (`AGENTS.md` Rule 4).
pub const MICRO_MAX_CONTEXT_TOKENS: usize = 3_000;

/// Maximum files to include in micro mode context
pub const MICRO_MAX_FILES: usize = 3;

/// Maximum edits per hypothesis in micro mode
/// Small models do better with single, focused changes
pub const MICRO_MAX_EDITS: usize = 2;

/// Simplified system prompt for micro models
/// - Shorter instructions
/// - More examples
/// - Explicit JSON schema
pub fn build_micro_system_prompt(population_size: usize) -> String {
    // Clamp population for micro mode - sequential evaluation
    let n = population_size.min(3);

    format!(
        r#"You are a code improvement engine. Generate {n} code mutations.

FORMAT:
Return a JSON array like this:
[{{"description": "fix off-by-one error", "edits": [{{"file": "src/foo.rs", "search": "for i in 0..n", "replace": "for i in 0..=n"}}], "target_files": ["src/foo.rs"]}}]

RULES:
1. "search" must be EXACT text from the file (copy-paste)
2. Only modify files shown in the context
3. Never modify src/evolution/, src/safety/, or benches/
4. Keep edits small - change only what's needed

/no_think"#
    )
}

fn format_micro_target_block(path: &Path, content: &str) -> String {
    let numbered: String = content
        .lines()
        .enumerate()
        .map(|(i, line)| format!("{:3}| {}\n", i + 1, line))
        .collect();
    format!("\n=== {} ===\n{}", path.display(), numbered)
}

/// Detailed outcome of packing configured `mutation_targets` into a micro-mode
/// context budget. Surfaces any configured targets omitted due to token/file
/// caps or unreadable/protected paths so callers never silently treat a partial
/// pack as a full-target context.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MicroTargetSelection {
    pub targets: Vec<(PathBuf, String)>,
    pub omitted_targets: Vec<PathBuf>,
    pub total_tokens: usize,
}

/// Test-only helper using `MICRO_MAX_CONTEXT_TOKENS` directly; production code
/// must size the micro pack from the configured window via
/// [`select_micro_targets_detailed`] / [`select_micro_targets_with_budget`].
#[cfg(test)]
pub fn select_micro_targets(all_targets: &[PathBuf], repo_root: &Path) -> Vec<(PathBuf, String)> {
    select_micro_targets_with_budget(all_targets, repo_root, MICRO_MAX_CONTEXT_TOKENS)
}

pub fn select_micro_targets_with_budget(
    all_targets: &[PathBuf],
    repo_root: &Path,
    token_budget: usize,
) -> Vec<(PathBuf, String)> {
    select_micro_targets_detailed(all_targets, repo_root, token_budget).targets
}

pub fn select_micro_targets_detailed(
    all_targets: &[PathBuf],
    repo_root: &Path,
    token_budget: usize,
) -> MicroTargetSelection {
    let mut unique_targets = Vec::new();
    let mut seen = std::collections::BTreeSet::new();
    for p in all_targets {
        let key = p.to_string_lossy().to_string();
        if seen.insert(key) {
            unique_targets.push(p.clone());
        }
    }

    let mut omitted_targets = Vec::new();
    let mut files_with_content: Vec<(PathBuf, usize, usize, String)> = Vec::new();
    for p in &unique_targets {
        let rel = if p.is_absolute() {
            match p.strip_prefix(repo_root) {
                Ok(r) => r,
                Err(_) => {
                    omitted_targets.push(p.clone());
                    continue;
                }
            }
        } else {
            p.as_path()
        };
        if rel.as_os_str().is_empty()
            || !rel
                .components()
                .all(|c| matches!(c, std::path::Component::Normal(_)))
            || crate::evolution::is_protected(rel)
        {
            omitted_targets.push(p.clone());
            continue;
        }
        let full_path = repo_root.join(rel);
        let Ok(content) = crate::evolve::graph::read_broad_discovery_utf8(&full_path) else {
            omitted_targets.push(p.clone());
            continue;
        };
        let rendered = format_micro_target_block(p, &content);
        let tokens = crate::token_count::estimate_content_tokens(&rendered);
        let size = content.len();
        files_with_content.push((p.clone(), tokens, size, content));
    }

    // Sort by measured rendered token count (breaking ties by byte length)
    files_with_content.sort_by_key(|(_, tokens, size, _)| (*tokens, *size));

    let mut selected = Vec::new();
    let mut total_tokens = 0usize;

    for (idx, (path, tokens, _size, content)) in files_with_content.into_iter().enumerate() {
        if idx >= MICRO_MAX_FILES || total_tokens.saturating_add(tokens) > token_budget {
            omitted_targets.push(path);
            continue;
        }
        total_tokens += tokens;
        selected.push((path, content));
    }

    MicroTargetSelection {
        targets: selected,
        omitted_targets,
        total_tokens,
    }
}

/// Build micro-mode context with measured line-numbered formatting.
pub fn build_micro_context(targets: &[(PathBuf, String)]) -> String {
    let mut context = String::new();
    for (path, content) in targets {
        context.push_str(&format_micro_target_block(path, content));
    }
    context
}

/// Validate that a hypothesis is "micro-safe"
/// - No more than MICRO_MAX_EDITS
/// - Each edit is reasonably sized
pub fn validate_micro_hypothesis(hypothesis: &Hypothesis) -> Result<(), String> {
    if hypothesis.target_files.len() > MICRO_MAX_FILES {
        return Err(format!(
            "Micro mode: hypothesis targets {} files, max is {}",
            hypothesis.target_files.len(),
            MICRO_MAX_FILES
        ));
    }
    for target in &hypothesis.target_files {
        if crate::evolution::is_protected(target) {
            return Err(format!(
                "Micro mode: target file {} is protected",
                target.display()
            ));
        }
    }

    // Parse the edits from the patch JSON
    let edits: Vec<serde_json::Value> = match serde_json::from_str(&hypothesis.patch) {
        Ok(v) => v,
        Err(_) => {
            // Unified diff / legacy patch format — still enforce protected paths,
            // file count, and edit-hunk ceiling (AGENTS.md Rule 5).
            let touched = super::investigate::extract_touched_files(&hypothesis.patch);
            if touched.len() > MICRO_MAX_FILES {
                return Err(format!(
                    "Micro mode: diff touches {} files, max is {}",
                    touched.len(),
                    MICRO_MAX_FILES
                ));
            }
            for file in &touched {
                if crate::evolution::is_protected(Path::new(file)) {
                    return Err(format!("Micro mode: diff touches protected path {file}"));
                }
            }
            let hunk_count = hypothesis
                .patch
                .lines()
                .filter(|line| line.starts_with("@@"))
                .count();
            if hunk_count > MICRO_MAX_EDITS {
                return Err(format!(
                    "Micro mode: diff has {} hunks, max is {}",
                    hunk_count, MICRO_MAX_EDITS
                ));
            }
            return Ok(());
        }
    };

    if edits.len() > MICRO_MAX_EDITS {
        return Err(format!(
            "Micro mode: hypothesis has {} edits, max is {}",
            edits.len(),
            MICRO_MAX_EDITS
        ));
    }

    for (i, edit) in edits.iter().enumerate() {
        if let Some(file) = edit
            .get("file")
            .or_else(|| edit.get("path"))
            .and_then(|v| v.as_str())
        {
            if crate::evolution::is_protected(Path::new(file)) {
                return Err(format!(
                    "Micro mode: edit {} targets protected path {}",
                    i, file
                ));
            }
        }
        let search = edit["search"].as_str().unwrap_or("");
        let replace = edit["replace"].as_str().unwrap_or("");

        // Limit search/replace size to prevent ambiguous matches
        if search.len() > 500 {
            return Err(format!(
                "Micro mode: edit {} search too long ({} chars, max 500)",
                i,
                search.len()
            ));
        }

        if replace.len() > 1000 {
            return Err(format!(
                "Micro mode: edit {} replace too long ({} chars, max 1000)",
                i,
                replace.len()
            ));
        }
    }

    Ok(())
}

#[cfg(test)]
#[path = "../../tests/unit/evolution/micro_mode/micro_mode_test.rs"]
mod tests;
