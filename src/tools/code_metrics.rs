//! Code metrics analysis tool.
//!
//! Analyzes Rust source files and reports cyclomatic complexity
//! for each function, providing suggestions for simplification.

use anyhow::{Context, Result};
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tracing::debug;

use super::Tool;
use crate::config::SafetyConfig;
use crate::tools::file::{
    read_to_string_capped, resolve_safety_config, validate_tool_path, MAX_SOURCE_READ_SIZE,
};

/// Cyclomatic complexity threshold levels
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub enum ComplexityLevel {
    /// 1-10: Simple, easy to understand
    Low,
    /// 11-20: Moderate complexity
    Medium,
    /// 21-50: High complexity, should be refactored
    High,
    /// 50+: Critical complexity, immediate attention needed
    Critical,
}

impl ComplexityLevel {
    /// Classify complexity score into a level
    pub fn from_score(score: u32) -> Self {
        match score {
            1..=10 => Self::Low,
            11..=20 => Self::Medium,
            21..=50 => Self::High,
            _ => Self::Critical,
        }
    }

    /// Get a human-readable name
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Low => "low",
            Self::Medium => "medium",
            Self::High => "high",
            Self::Critical => "critical",
        }
    }

    /// Get a suggestion based on complexity level
    pub fn suggestion(&self) -> &'static str {
        match self {
            Self::Low => "Complexity is good. No action needed.",
            Self::Medium => "Consider breaking into smaller functions if readability suffers.",
            Self::High => "Should be refactored. Extract helper functions to reduce complexity.",
            Self::Critical => "Critical complexity! Immediate refactoring required. Split into multiple functions.",
        }
    }
}

/// Function complexity report
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FunctionMetrics {
    /// Function name
    pub name: String,
    /// Line number where function starts
    pub line_number: usize,
    /// Cyclomatic complexity score (`None` when the function body span could not be resolved)
    pub complexity: Option<u32>,
    /// Complexity level classification
    pub level: String,
    /// Improvement suggestion
    pub suggestion: String,
    /// True when the function body span could not be resolved and complexity was not measured
    #[serde(default)]
    pub partial: bool,
}

fn default_complexity_measurement() -> String {
    "lexical_branch_heuristic".to_string()
}

/// Overall file metrics report
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CodeMetricsReport {
    /// Path to analyzed file
    pub file: String,
    /// Methodology used to compute complexity scores (`"lexical_branch_heuristic"`).
    #[serde(default = "default_complexity_measurement")]
    pub measurement: String,
    /// True when one or more functions had unresolved body spans or declarations failed parsing
    #[serde(default)]
    pub partial: bool,
    /// Per-function metrics
    pub functions: Vec<FunctionMetrics>,
    /// Summary statistics
    pub summary: MetricsSummary,
}

/// Summary statistics for the file
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MetricsSummary {
    /// Total number of measured functions analyzed
    pub total_functions: usize,
    /// Number of functions whose body spans could not be resolved (excluded from averages/max)
    #[serde(default)]
    pub unmeasured_functions: usize,
    /// True when one or more functions could not be measured
    #[serde(default)]
    pub partial: bool,
    /// Average complexity across measured functions
    pub avg_complexity: f64,
    /// Maximum complexity found across measured functions
    pub max_complexity: u32,
    /// Number of measured functions at each level
    pub level_counts: std::collections::HashMap<String, usize>,
}

/// Code metrics analysis tool
#[derive(Default)]
pub struct CodeMetricsTool {
    /// Per-instance safety config for path-policy enforcement; falls back to
    /// the process-global config when `None`.
    pub safety_config: Option<SafetyConfig>,
}

impl CodeMetricsTool {
    /// Create a new code metrics tool
    pub fn new() -> Self {
        Self::default()
    }

    /// Create the tool with an explicit safety config.
    pub fn with_safety_config(config: SafetyConfig) -> Self {
        Self {
            safety_config: Some(config),
        }
    }

    /// Calculate lexical branch-heuristic complexity for a function body
    ///
    /// Uses token-bounded lexical heuristics on comment/string-masked code:
    /// - Base complexity: 1
    /// - +1 for each case-sensitive Rust control-flow keyword (`if`, `else`,
    ///   `match`, `loop`, `for`, `while`, `return`) on identifier boundaries
    /// - +1 for each `&&`, `||`, `?`
    fn calculate_complexity(function_body: &str) -> u32 {
        let mut complexity: u32 = 1;
        let masked = crate::tools::introspect::parser::mask_code_preserving_layout(
            function_body,
            crate::tools::introspect::parser::Language::Rust,
        );

        let is_ident_char = |ch: char| ch == '_' || ch.is_alphanumeric();
        let mut i = 0usize;
        while i < masked.len() {
            // Skip raw identifiers (`r#match`, `r#loop`, ...) so they never count as keywords.
            if masked[i..].starts_with("r#") {
                let prev_is_ident = masked[..i].chars().next_back().is_some_and(is_ident_char);
                if !prev_is_ident {
                    let mut end = i + 2;
                    while let Some(ch) = masked[end..].chars().next() {
                        if is_ident_char(ch) {
                            end += ch.len_utf8();
                        } else {
                            break;
                        }
                    }
                    if end > i + 2 {
                        i = end;
                        continue;
                    }
                }
            }

            let Some(ch) = masked[i..].chars().next() else {
                break;
            };

            // Skip lifetimes / loop labels (`'label`).
            if ch == '\'' {
                let mut end = i + 1;
                if masked[end..].starts_with("r#") {
                    end += 2;
                }
                while let Some(next_ch) = masked[end..].chars().next() {
                    if is_ident_char(next_ch) {
                        end += next_ch.len_utf8();
                    } else {
                        break;
                    }
                }
                i = end;
                continue;
            }

            if ch == '_' || ch.is_alphabetic() {
                let start = i;
                let mut end = i + ch.len_utf8();
                while let Some(next_ch) = masked[end..].chars().next() {
                    if is_ident_char(next_ch) {
                        end += next_ch.len_utf8();
                    } else {
                        break;
                    }
                }
                let ident = &masked[start..end];
                if matches!(
                    ident,
                    "if" | "else" | "match" | "loop" | "for" | "while" | "return"
                ) {
                    complexity = complexity.saturating_add(1);
                }
                i = end;
                continue;
            }

            if masked[i..].starts_with("&&") || masked[i..].starts_with("||") {
                complexity = complexity.saturating_add(1);
                i += 2;
                continue;
            }

            if ch == '?' {
                complexity = complexity.saturating_add(1);
                i += 1;
                continue;
            }

            i += ch.len_utf8();
        }

        complexity
    }

    /// Analyze a single function for complexity
    fn analyze_function(name: &str, body: &str, line_number: usize) -> FunctionMetrics {
        let complexity = Self::calculate_complexity(body);
        let level = ComplexityLevel::from_score(complexity);

        FunctionMetrics {
            name: name.to_string(),
            line_number,
            complexity: Some(complexity),
            level: level.as_str().to_string(),
            suggestion: level.suggestion().to_string(),
            partial: false,
        }
    }

    /// Build a partial entry when a function's body span could not be resolved.
    fn unmeasured_function(name: &str, line_number: usize) -> FunctionMetrics {
        FunctionMetrics {
            name: name.to_string(),
            line_number,
            complexity: None,
            level: "unmeasured".to_string(),
            suggestion: "Function body span could not be resolved; complexity was not measured."
                .to_string(),
            partial: true,
        }
    }
}

#[async_trait]
impl Tool for CodeMetricsTool {
    fn name(&self) -> &str {
        "code_metrics"
    }

    fn description(&self) -> &str {
        "Analyze a Rust source file and report cyclomatic complexity for each function. \
         Returns a JSON report with complexity scores, classifications, and refactoring \
         suggestions. Use this to identify complex functions that may need simplification."
    }

    fn schema(&self) -> Value {
        serde_json::json!({
            "type": "object",
            "required": ["file_path"],
            "properties": {
                "file_path": {
                    "type": "string",
                    "description": "Path to the Rust source file to analyze"
                }
            }
        })
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        // Relative paths resolve against the agent's workspace root.
        let args = crate::tools::workspace_root::anchor_json(args, &["file_path"]);
        let file_path = args
            .get("file_path")
            .and_then(|v| v.as_str())
            .ok_or_else(|| anyhow::anyhow!("Missing required 'file_path' argument"))?;

        debug!("Analyzing code metrics for: {}", file_path);

        // The tool READS the file wholesale — the path must obey the same
        // workspace path policy as file_read (2026-09-21 review sweep:
        // file_path was forwarded to read_to_string unvalidated).
        let safety = resolve_safety_config(self.safety_config.as_ref());
        validate_tool_path(file_path, &safety)?;

        // Read the file
        let content = read_to_string_capped(std::path::Path::new(file_path), MAX_SOURCE_READ_SIZE)
            .with_context(|| format!("Failed to read file: {}", file_path))?;

        // Use the introspection parser to get function information
        let parsed = crate::tools::introspect::parser::parse_rust(&content);

        // Extract and analyze functions over their full brace-accurate spans
        let lines: Vec<&str> = content.lines().collect();
        let mut functions: Vec<FunctionMetrics> = Vec::new();

        for symbol in &parsed.symbols {
            if let crate::tools::introspect::parser::SymbolKind::Function = symbol.kind {
                let resolved_body = symbol.line_end.and_then(|end_line| {
                    let start_idx = symbol.line_start.checked_sub(1)?;
                    if end_line < symbol.line_start || end_line > lines.len() {
                        return None;
                    }
                    let slice = lines[start_idx..end_line].join("\n");
                    (!slice.trim().is_empty()).then_some(slice)
                });

                let metrics = match resolved_body {
                    Some(body) => Self::analyze_function(&symbol.name, &body, symbol.line_start),
                    None => Self::unmeasured_function(&symbol.name, symbol.line_start),
                };
                functions.push(metrics);
            }
        }

        // Calculate summary statistics over measured functions only (never dilute
        // averages with signature-only stand-ins).
        let measured_functions: Vec<&FunctionMetrics> =
            functions.iter().filter(|f| !f.partial).collect();
        let unmeasured_functions = functions.iter().filter(|f| f.partial).count();
        let partial = unmeasured_functions > 0 || parsed.partial;
        let total_functions = measured_functions.len();
        let total_complexity: u32 = measured_functions.iter().filter_map(|f| f.complexity).sum();
        let avg_complexity = if total_functions > 0 {
            total_complexity as f64 / total_functions as f64
        } else {
            0.0
        };
        let max_complexity = measured_functions
            .iter()
            .filter_map(|f| f.complexity)
            .max()
            .unwrap_or(0);

        // Count measured functions at each level
        let mut level_counts = std::collections::HashMap::new();
        for func in &measured_functions {
            *level_counts.entry(func.level.clone()).or_insert(0) += 1;
        }

        let report = CodeMetricsReport {
            file: file_path.to_string(),
            measurement: default_complexity_measurement(),
            partial,
            functions,
            summary: MetricsSummary {
                total_functions,
                unmeasured_functions,
                partial,
                avg_complexity,
                max_complexity,
                level_counts,
            },
        };

        Ok(serde_json::to_value(report)?)
    }
}

#[cfg(test)]
#[path = "../../tests/unit/tools/code_metrics/code_metrics_test.rs"]
mod tests;
