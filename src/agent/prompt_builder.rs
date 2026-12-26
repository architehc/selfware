//! Static/Dynamic Prompt Boundary System for Selfware
//!
//! This module implements a boundary-based caching system that separates
//! system prompts into STATIC (cached, shared across conversations) and
//! DYNAMIC (per-session) sections. This provides 60-80% token reduction
//! and 70%+ cache hit rates, critical for local LLM usage.
//!
//! The boundary marker lets us compute a cache key from just the static
//! portion, while still including dynamic content in the final prompt.

use crate::cognitive::self_improvement::RecoverySequenceRecord;
use crate::memory::MemoryPartitionMetadata;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};

/// Marker that separates static (cacheable) from dynamic content
pub const PROMPT_DYNAMIC_BOUNDARY: &str = "__PROMPT_DYNAMIC_BOUNDARY__";

/// Crisp output-format rule added to `<selfware_focus_overlay>` whenever the user
/// prompt explicitly demands exact, verbatim, or raw output with no wrapper.
pub const EXACT_RAW_OUTPUT_CONTRACT_RULE: &str = "OUTPUT CONTRACT: The user requested exact/raw output with no wrapper. Output ONLY the exact raw text/value — NO markdown code fences (```), NO JSON wrapper, and NO introductory or trailing prose.";

/// Returns `true` when `task` explicitly asks for exact, verbatim, or raw output
/// (`"exact contents"`, `"and nothing else"`, `"Return only"`, `"with no prefix"`,
/// `"no explanation"`, `"Reply with exactly"`, etc.).
pub fn task_requests_exact_raw_output(task: &str) -> bool {
    let collapsed = task
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_ascii_lowercase();
    if collapsed.is_empty() {
        return false;
    }
    const EXACT_OUTPUT_PHRASES: &[&str] = &[
        "exact contents",
        "exact content",
        "verbatim contents",
        "verbatim content",
        "and nothing else",
        ", nothing else",
        "nothing else.",
        "return only",
        "output only",
        "print only",
        "reply only with",
        "respond only with",
        "with no prefix",
        "without prefix",
        "without a prefix",
        "without any prefix",
        "no explanation",
        "without explanation",
        "without any explanation",
        "reply with exactly",
        "respond with exactly",
        "answer with exactly",
    ];
    EXACT_OUTPUT_PHRASES
        .iter()
        .any(|phrase| collapsed.contains(phrase))
}

/// Returns `Some(`[`EXACT_RAW_OUTPUT_CONTRACT_RULE`]`)` when `task` explicitly asks
/// for exact/verbatim/raw output with no wrapper.
pub fn exact_raw_output_contract_overlay(task: &str) -> Option<&'static str> {
    task_requests_exact_raw_output(task).then_some(EXACT_RAW_OUTPUT_CONTRACT_RULE)
}

/// Build the read-only `## TASK FOCUS` block stamped inside `<selfware_focus_overlay>`.
///
/// Verified read-only tasks get no `MANDATORY WORKFLOW` mutation/build mandates;
/// when `task` explicitly demands exact/verbatim/raw output, appends
/// [`EXACT_RAW_OUTPUT_CONTRACT_RULE`] so models do not wrap exact answers in
/// markdown fences, JSON objects, or explanatory prose.
pub fn build_readonly_task_focus_block(
    task: &str,
    file_hint: &str,
    explicit_tool_guidance: &str,
) -> String {
    let output_contract = exact_raw_output_contract_overlay(task);
    if file_hint.is_empty() && explicit_tool_guidance.is_empty() && output_contract.is_none() {
        return String::new();
    }
    let contract_block = match output_contract {
        Some(rule) => format!("\n\n{rule}"),
        None => String::new(),
    };
    format!("\n\n## TASK FOCUS\n{file_hint}{explicit_tool_guidance}{contract_block}")
}

/// Prior-session remembered file snippet injected into prompt context (`P1.5`).
///
/// Carries `unverified_stale_memory: true` by default so the prompt explicitly
/// instructs the model to run a fresh `file_read` in the current session before
/// quoting remembered file contents as current fact.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RememberedFileSnippet {
    pub path: String,
    pub content: String,
    pub unverified_stale_memory: bool,
    pub source_partition: Option<MemoryPartitionMetadata>,
}

impl RememberedFileSnippet {
    pub fn from_prior_session(
        path: impl Into<String>,
        content: impl Into<String>,
        source_partition: Option<MemoryPartitionMetadata>,
    ) -> Self {
        Self {
            path: path.into(),
            content: content.into(),
            unverified_stale_memory: true,
            source_partition,
        }
    }
}

/// A dynamic section generator that can be called to produce fresh content
pub trait DynamicSection: Fn() -> String + Send + Sync {}
impl<T> DynamicSection for T where T: Fn() -> String + Send + Sync {}

/// Builder for constructing system prompts with static/dynamic separation
///
/// # Example
/// ```ignore
/// let mut builder = SystemPromptBuilder::new();
///
/// // Static content - cached across conversations
/// builder.add_static("You are an AI assistant.".to_string());
/// builder.add_static("Core tool descriptions...".to_string());
///
/// // Dynamic content - computed fresh per request
/// builder.add_dynamic(|| format!("Current time: {}", chrono::Local::now()));
///
/// // Build the full prompt
/// let prompt = builder.build();
/// ```
pub struct SystemPromptBuilder {
    /// Static sections that can be cached (core identity, tool descriptions)
    static_sections: Vec<String>,
    /// Dynamic section generators that produce fresh content per request
    dynamic_sections: Vec<Box<dyn Fn() -> String + Send + Sync>>,
    /// Active `(workspace_digest, role, model_id, trust_scope)` partition (`P1.5`).
    partition: Option<MemoryPartitionMetadata>,
    /// Whether cross-model memory sharing is opted into (`false` by default, `P1.5`).
    explicit_cross_model_share: bool,
}

impl Default for SystemPromptBuilder {
    fn default() -> Self {
        Self::new()
    }
}

impl SystemPromptBuilder {
    /// Create a new empty prompt builder
    pub fn new() -> Self {
        Self {
            static_sections: Vec::new(),
            dynamic_sections: Vec::new(),
            partition: None,
            explicit_cross_model_share: false,
        }
    }

    /// Bind this prompt builder to an active [`MemoryPartitionMetadata`] (`P1.5`).
    pub fn with_partition(mut self, partition: MemoryPartitionMetadata) -> Self {
        self.partition = Some(partition);
        self
    }

    /// Mutably bind this prompt builder to an active [`MemoryPartitionMetadata`] (`P1.5`).
    pub fn set_partition(&mut self, partition: MemoryPartitionMetadata) {
        self.partition = Some(partition);
    }

    /// Inspect the active [`MemoryPartitionMetadata`] (`P1.5`).
    pub fn partition(&self) -> Option<&MemoryPartitionMetadata> {
        self.partition.as_ref()
    }

    /// Opt in or out of cross-model memory sharing (default `false`, `P1.5`).
    pub fn with_explicit_cross_model_share(mut self, allow: bool) -> Self {
        self.explicit_cross_model_share = allow;
        if let Some(ref mut part) = self.partition {
            part.cross_model_shared = allow;
        }
        self
    }

    /// Inspect whether cross-model memory sharing is allowed (`false` by default).
    pub fn explicit_cross_model_share(&self) -> bool {
        self.explicit_cross_model_share
    }

    /// Add a static section to the prompt
    ///
    /// Static content is cached and shared across conversations.
    /// Examples: core identity, coding guidelines, tool schemas
    pub fn add_static(&mut self, content: String) {
        if !content.is_empty() {
            self.static_sections.push(content);
        }
    }

    /// Add a dynamic section generator to the prompt
    ///
    /// Dynamic content is computed fresh for each request.
    /// Examples: git status, memory files, evolution state
    pub fn add_dynamic<F>(&mut self, generator: F)
    where
        F: Fn() -> String + Send + Sync + 'static,
    {
        self.dynamic_sections.push(Box::new(generator));
    }

    /// Add an optional static section only if the content is non-empty
    pub fn add_static_optional(&mut self, content: Option<String>) {
        if let Some(c) = content {
            if !c.is_empty() {
                self.static_sections.push(c);
            }
        }
    }

    /// Add a partition-tagged dynamic section (`P1.5`).
    ///
    /// When this builder has an active `partition`, `generator` is included ONLY
    /// if `source_partition.allows_access_from(viewer, self.explicit_cross_model_share)`.
    /// Cross-model operational memories are filtered out by default (`explicit_cross_model_share: false`).
    pub fn add_partitioned_dynamic<F>(
        &mut self,
        source_partition: MemoryPartitionMetadata,
        generator: F,
    ) where
        F: Fn() -> String + Send + Sync + 'static,
    {
        if let Some(ref viewer) = self.partition {
            if !source_partition.allows_access_from(viewer, self.explicit_cross_model_share) {
                return;
            }
        }
        self.dynamic_sections.push(Box::new(generator));
    }

    /// Inject a remembered file snippet from a prior session, enforcing partition
    /// isolation and marking `unverified_stale_memory: true` so the model performs
    /// a fresh `file_read` in the current session before quoting remembered file
    /// contents as current fact (`P1.5`).
    pub fn add_remembered_file_snippet(&mut self, snippet: RememberedFileSnippet) {
        if let (Some(ref viewer), Some(ref src)) = (&self.partition, &snippet.source_partition) {
            if !src.allows_access_from(viewer, self.explicit_cross_model_share) {
                return;
            }
        }
        self.add_dynamic(move || {
            let stale_attr = if snippet.unverified_stale_memory {
                "true"
            } else {
                "false"
            };
            let notice = if snippet.unverified_stale_memory {
                "unverified_stale_memory: true — Perform a fresh `file_read` in this session before quoting remembered file contents as current fact.\n"
            } else {
                ""
            };
            format!(
                "{notice}<remembered_file_snippet path=\"{}\" unverified_stale_memory=\"{stale_attr}\">\n{}\n</remembered_file_snippet>",
                snippet.path.replace('"', "&quot;"),
                crate::cognitive::memory_system::neutralize_data_tag(
                    &snippet.content,
                    "remembered_file_snippet"
                )
            )
        });
    }

    /// Inject verified positive recovery trajectories belonging to the active
    /// partition (`P1.5`).
    ///
    /// Accepts ONLY [`RecoverySequenceRecord`]s (never `NegativeEvidence` or raw
    /// rejected tool-call arguments) and filters out foreign-model trajectories
    /// whenever `explicit_cross_model_share` is `false`.
    pub fn add_recovery_sequences(&mut self, sequences: &[RecoverySequenceRecord]) {
        let allowed: Vec<RecoverySequenceRecord> = sequences
            .iter()
            .filter(|seq| match &self.partition {
                Some(viewer) => seq
                    .partition
                    .allows_access_from(viewer, self.explicit_cross_model_share),
                None => true,
            })
            .cloned()
            .collect();
        if allowed.is_empty() {
            return;
        }
        self.add_dynamic(move || {
            let lines: Vec<String> = allowed
                .iter()
                .map(|s| format!("- {}", s.format_positive_guidance()))
                .collect();
            format!("## Verified Recovery Sequences\n{}", lines.join("\n"))
        });
    }

    /// Build the full prompt by combining static and dynamic sections
    ///
    /// The output format is:
    /// ```text
    /// <static sections>
    /// __PROMPT_DYNAMIC_BOUNDARY__
    /// <dynamic sections>
    /// ```
    pub fn build(&self) -> String {
        let static_part = self.build_static();
        let dynamic_part = self.build_dynamic();

        if dynamic_part.is_empty() {
            static_part
        } else if static_part.is_empty() {
            dynamic_part
        } else {
            format!(
                "{}\n{}\n{}",
                static_part, PROMPT_DYNAMIC_BOUNDARY, dynamic_part
            )
        }
    }

    /// Build only the static portion of the prompt
    pub fn build_static(&self) -> String {
        self.static_sections
            .iter()
            .filter(|s| !s.is_empty())
            .cloned()
            .collect::<Vec<_>>()
            .join("\n\n")
    }

    /// Build only the dynamic portion of the prompt
    pub fn build_dynamic(&self) -> String {
        self.dynamic_sections
            .iter()
            .map(|gen| gen())
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join("\n\n")
    }

    /// Build with cache support, returning (cache_key, full_prompt)
    ///
    /// The cache_key is computed from only the static portion, allowing
    /// the LLM cache to hit even when dynamic content changes.
    pub fn build_cached(&self) -> (String, String) {
        let static_part = self.build_static();
        let dynamic_part = self.build_dynamic();

        // Compute cache key from static portion only
        let cache_key = compute_cache_key(&static_part);

        let full_prompt = if dynamic_part.is_empty() {
            static_part
        } else if static_part.is_empty() {
            dynamic_part
        } else {
            format!(
                "{}\n{}\n{}",
                static_part, PROMPT_DYNAMIC_BOUNDARY, dynamic_part
            )
        };

        (cache_key, full_prompt)
    }

    /// Get a cache key for the static portion only
    pub fn static_cache_key(&self) -> String {
        compute_cache_key(&self.build_static())
    }

    /// Check if the builder has any content
    pub fn is_empty(&self) -> bool {
        self.static_sections.is_empty() && self.dynamic_sections.is_empty()
    }

    /// Get the number of static sections
    pub fn static_section_count(&self) -> usize {
        self.static_sections.len()
    }

    /// Get the number of dynamic sections
    pub fn dynamic_section_count(&self) -> usize {
        self.dynamic_sections.len()
    }

    /// Clear all sections
    pub fn clear(&mut self) {
        self.static_sections.clear();
        self.dynamic_sections.clear();
    }
}

/// Compute a cache key from content using a hash
fn compute_cache_key(content: &str) -> String {
    let mut hasher = DefaultHasher::new();
    content.hash(&mut hasher);
    format!("{:016x}", hasher.finish())
}

/// Split a prompt at the boundary marker
///
/// Returns (static_part, dynamic_part) if boundary exists,
/// or (full_prompt, "") if no boundary is found.
pub fn split_at_boundary(prompt: &str) -> (&str, &str) {
    match prompt.find(PROMPT_DYNAMIC_BOUNDARY) {
        Some(pos) => {
            let static_part = &prompt[..pos].trim();
            let dynamic_start = pos + PROMPT_DYNAMIC_BOUNDARY.len();
            let dynamic_part = &prompt[dynamic_start..].trim();
            (static_part, dynamic_part)
        }
        None => (prompt.trim(), ""),
    }
}

/// Check if a prompt contains the dynamic boundary marker
pub fn has_boundary(prompt: &str) -> bool {
    prompt.contains(PROMPT_DYNAMIC_BOUNDARY)
}

/// Statistics about prompt composition
#[derive(Debug, Clone, Copy, Default)]
pub struct PromptStats {
    pub static_sections: usize,
    pub dynamic_sections: usize,
    pub static_chars: usize,
    pub dynamic_chars: usize,
}

impl SystemPromptBuilder {
    /// Get statistics about the prompt composition
    pub fn stats(&self) -> PromptStats {
        let static_chars: usize = self.static_sections.iter().map(|s| s.len()).sum();
        // Note: dynamic sections are computed, so we can't get char count without running them
        PromptStats {
            static_sections: self.static_sections.len(),
            dynamic_sections: self.dynamic_sections.len(),
            static_chars,
            dynamic_chars: 0, // Would require computing dynamic sections
        }
    }
}

#[cfg(test)]
#[path = "../../tests/unit/agent/prompt_builder/prompt_builder_test.rs"]
mod tests;

#[cfg(test)]
mod exact_output_contract_tests {
    use super::*;

    #[test]
    fn detects_exact_raw_output_prompts_and_injects_output_contract() {
        for prompt in [
            "Use file_read to read deep-read-only-fixture.txt, then return its exact contents and nothing else.",
            "Use file_read to read README.txt. Return only the value of PROJECT_STATUS, with no prefix and no explanation.",
            "Reply with exactly READY_OK",
            "Read version.txt and output only the version string without explanation.",
        ] {
            assert!(
                task_requests_exact_raw_output(prompt),
                "expected exact raw output detection for: {prompt}"
            );
            let block = build_readonly_task_focus_block(
                prompt,
                "\nThe user mentioned these files: README.txt. Start with those.",
                "",
            );
            assert!(
                block.contains(EXACT_RAW_OUTPUT_CONTRACT_RULE),
                "focus block missing OUTPUT CONTRACT for `{prompt}`: {block}"
            );
            assert!(!block.contains("MANDATORY WORKFLOW"), "{block}");
        }
    }

    #[test]
    fn omits_exact_raw_output_contract_for_general_prose_or_code_edits() {
        for prompt in [
            "Summarize what this repository does and explain the architecture.",
            "Change return 1 to return 2 in app.py. Do not rewrite the file.",
            "Review src/lib.rs for concurrency bugs.",
        ] {
            assert!(
                !task_requests_exact_raw_output(prompt),
                "unexpected exact raw output detection for: {prompt}"
            );
            assert_eq!(exact_raw_output_contract_overlay(prompt), None);
        }
        assert_eq!(
            build_readonly_task_focus_block("Summarize the project", "", ""),
            ""
        );
    }
}
