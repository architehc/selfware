//! Structured compiler, lint, and focused-test feedback for the evolve IDE.
//!
//! The runner deliberately exposes a fixed command set. Browser requests can
//! never supply executable names or arbitrary arguments.

use crate::safety::process_env::SanitizedEnvExt;
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::time::Instant;
use tokio::process::Command;

const MAX_DIAGNOSTICS: usize = 500;
const MAX_OUTPUT_BYTES: usize = 64 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AnalysisKind {
    #[serde(rename = "cargo_check", alias = "check")]
    Check,
    Clippy,
    EvolveTests,
}

impl AnalysisKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Check => "Cargo check",
            Self::Clippy => "Clippy",
            Self::EvolveTests => "Evolve tests",
        }
    }

    pub(crate) fn args(self) -> &'static [&'static str] {
        match self {
            Self::Check => &["check", "--all-targets", "--message-format=json"],
            Self::Clippy => &["clippy", "--all-targets", "--message-format=json"],
            Self::EvolveTests => &[
                "test",
                "--test",
                "evolve",
                "--message-format=json",
                "--",
                "--nocapture",
            ],
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct DiagnosticSpan {
    pub file: String,
    pub line_start: usize,
    pub line_end: usize,
    /// One-based, in characters (rustc's JSON convention).
    pub column_start: usize,
    pub column_end: usize,
    pub is_primary: bool,
    pub label: Option<String>,
    /// Zero-based byte offsets of the span in the file as rustc read it.
    /// Edits are applied at these offsets: columns count characters, so
    /// slicing a line by column breaks on non-ASCII text.
    #[serde(default)]
    pub byte_start: Option<usize>,
    #[serde(default)]
    pub byte_end: Option<usize>,
    /// Replacement text rustc suggests for this span (`help:` children).
    #[serde(default)]
    pub suggested_replacement: Option<String>,
    /// rustc's confidence in `suggested_replacement`: `MachineApplicable`,
    /// `MaybeIncorrect`, `HasPlaceholders` or `Unspecified`.
    #[serde(default)]
    pub suggestion_applicability: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CompilerDiagnostic {
    pub level: String,
    pub code: Option<String>,
    pub message: String,
    pub rendered: Option<String>,
    pub spans: Vec<DiagnosticSpan>,
    /// Sub-diagnostics (`note:` / `help:`); suggestions live on their spans.
    #[serde(default)]
    pub children: Vec<CompilerDiagnostic>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AnalysisReport {
    pub kind: AnalysisKind,
    pub label: String,
    pub command: Vec<String>,
    pub success: bool,
    pub exit_code: Option<i32>,
    pub duration_ms: u64,
    pub diagnostics: Vec<CompilerDiagnostic>,
    pub errors: usize,
    pub warnings: usize,
    pub stdout_tail: String,
    pub stderr_tail: String,
    pub evidence_complete: bool,
}

#[derive(Debug, Clone)]
pub struct DiagnosticsEngine {
    project_root: PathBuf,
}

impl DiagnosticsEngine {
    pub fn new(project_root: impl AsRef<Path>) -> Self {
        Self {
            project_root: project_root.as_ref().to_path_buf(),
        }
    }

    pub async fn run(&self, kind: AnalysisKind) -> Result<AnalysisReport> {
        let started = Instant::now();
        // `EvolveTests` hardcodes the selfware-specific `--test evolve` target;
        // on any other project that target doesn't exist and the gate fails
        // unconditionally. Fall back to the project's default test suite.
        let fallback: &[&str] = &["test", "--message-format=json", "--", "--nocapture"];
        let args = if matches!(kind, AnalysisKind::EvolveTests)
            && !self.project_root.join("tests/evolve.rs").exists()
            && !self.project_root.join("tests/evolve/mod.rs").exists()
        {
            fallback
        } else {
            kind.args()
        };
        use crate::tools::process_guard::GroupedOutputExt;
        let output = Command::new(crate::tools::cargo::cargo_program())
            .sanitized_env()
            .pin_rustup_toolchain()
            .kill_on_drop(true)
            .args(args)
            .current_dir(&self.project_root)
            .env("CARGO_TERM_COLOR", "never")
            .output_grouped()
            .await
            .with_context(|| format!("failed to run {}", kind.label()))?;

        let command = std::iter::once("cargo".to_string())
            .chain(args.iter().map(|arg| (*arg).to_string()))
            .collect();
        Ok(report_from_cargo_output(
            kind,
            command,
            output.status.success(),
            output.status.code(),
            started.elapsed().as_millis() as u64,
            &output.stdout,
            &output.stderr,
        ))
    }
}

/// Build an [`AnalysisReport`] from a finished `cargo … --message-format=json`
/// run: every `compiler-message` line on stdout/stderr becomes a
/// [`CompilerDiagnostic`] (at most `MAX_DIAGNOSTICS`; `evidence_complete`
/// says whether any were dropped).
pub(crate) fn report_from_cargo_output(
    kind: AnalysisKind,
    command: Vec<String>,
    success: bool,
    exit_code: Option<i32>,
    duration_ms: u64,
    stdout: &[u8],
    stderr: &[u8],
) -> AnalysisReport {
    let stdout = String::from_utf8_lossy(stdout);
    let stderr = String::from_utf8_lossy(stderr);
    let mut diagnostics = Vec::new();
    let mut dropped = 0usize;

    for line in stdout.lines().chain(stderr.lines()) {
        let Ok(value) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        if value.get("reason").and_then(Value::as_str) != Some("compiler-message") {
            continue;
        }
        let Some(message) = value.get("message") else {
            continue;
        };
        if diagnostics.len() >= MAX_DIAGNOSTICS {
            dropped += 1;
            continue;
        }
        diagnostics.push(parse_diagnostic(message));
    }

    let errors = diagnostics.iter().filter(|d| d.level == "error").count();
    let warnings = diagnostics.iter().filter(|d| d.level == "warning").count();
    let redacted_stdout = crate::safety::redact::redact_secrets(&stdout);
    let redacted_stderr = crate::safety::redact::redact_secrets(&stderr);

    AnalysisReport {
        kind,
        label: kind.label().to_string(),
        command,
        success,
        exit_code,
        duration_ms,
        diagnostics,
        errors,
        warnings,
        stdout_tail: tail(&redacted_stdout, MAX_OUTPUT_BYTES),
        stderr_tail: tail(&redacted_stderr, MAX_OUTPUT_BYTES),
        evidence_complete: dropped == 0,
    }
}

pub(crate) fn parse_diagnostic(message: &Value) -> CompilerDiagnostic {
    let spans = message
        .get("spans")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|span| {
            Some(DiagnosticSpan {
                file: span.get("file_name")?.as_str()?.to_string(),
                line_start: span.get("line_start")?.as_u64()? as usize,
                line_end: span.get("line_end")?.as_u64()? as usize,
                column_start: span.get("column_start")?.as_u64()? as usize,
                column_end: span.get("column_end")?.as_u64()? as usize,
                is_primary: span
                    .get("is_primary")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
                label: span
                    .get("label")
                    .and_then(Value::as_str)
                    .map(|s| crate::safety::redact::redact_secrets(s).into_owned()),
                byte_start: span
                    .get("byte_start")
                    .and_then(Value::as_u64)
                    .map(|b| b as usize),
                byte_end: span
                    .get("byte_end")
                    .and_then(Value::as_u64)
                    .map(|b| b as usize),
                suggested_replacement: span
                    .get("suggested_replacement")
                    .and_then(Value::as_str)
                    .map(|s| crate::safety::redact::redact_secrets(s).into_owned()),
                suggestion_applicability: span
                    .get("suggestion_applicability")
                    .and_then(Value::as_str)
                    .map(str::to_string),
            })
        })
        .collect();

    let children = message
        .get("children")
        .and_then(Value::as_array)
        .map(|arr| arr.iter().map(parse_diagnostic).collect())
        .unwrap_or_default();

    let raw_msg = message
        .get("message")
        .and_then(Value::as_str)
        .unwrap_or("compiler diagnostic");

    CompilerDiagnostic {
        level: message
            .get("level")
            .and_then(Value::as_str)
            .unwrap_or("unknown")
            .to_string(),
        code: message
            .get("code")
            .and_then(|code| code.get("code"))
            .and_then(Value::as_str)
            .map(str::to_string),
        message: crate::safety::redact::redact_secrets(raw_msg).into_owned(),
        rendered: message
            .get("rendered")
            .and_then(Value::as_str)
            .map(|s| crate::safety::redact::redact_secrets(s).into_owned()),
        spans,
        children,
    }
}

fn tail(value: &str, max_bytes: usize) -> String {
    if value.len() <= max_bytes {
        return value.to_string();
    }
    let mut start = value.len() - max_bytes;
    while !value.is_char_boundary(start) {
        start += 1;
    }
    format!("[output truncated]\n{}", &value[start..])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn report_from_cargo_output_redacts_secrets_in_tails_and_diagnostics() {
        let secret_url = "https://oauth2:ghp_1234567890abcdefghijklmnop@github.com/org/private.git";
        let secret_key = "sk-ant-api03-abcdefghijklmnopqrstuvwxyz0123456789";
        let stdout_json = serde_json::json!({
            "reason": "compiler-message",
            "message": {
                "level": "error",
                "message": format!(" leaked key {secret_key} "),
                "rendered": format!("error: credential URL {secret_url}"),
                "spans": [{
                    "file_name": "src/lib.rs",
                    "line_start": 1,
                    "line_end": 1,
                    "column_start": 1,
                    "column_end": 10,
                    "is_primary": true,
                    "label": format!("token {secret_key}"),
                    "suggested_replacement": format!("\"{secret_url}\"")
                }],
                "children": []
            }
        })
        .to_string();
        let stderr = format!("error: failed to fetch `{secret_url}` with `{secret_key}`\n");

        let report = report_from_cargo_output(
            AnalysisKind::Check,
            vec!["cargo".into(), "check".into()],
            false,
            Some(101),
            12,
            stdout_json.as_bytes(),
            stderr.as_bytes(),
        );

        assert!(
            !report.stdout_tail.contains("ghp_1234567890")
                && !report.stdout_tail.contains("sk-ant-api03"),
            "stdout_tail leaked secret: {}",
            report.stdout_tail
        );
        assert!(
            !report.stderr_tail.contains("ghp_1234567890")
                && !report.stderr_tail.contains("sk-ant-api03"),
            "stderr_tail leaked secret: {}",
            report.stderr_tail
        );
        assert_eq!(report.diagnostics.len(), 1);
        let diag = &report.diagnostics[0];
        assert!(!diag.message.contains("sk-ant-api03"), "{}", diag.message);
        assert!(
            !diag
                .rendered
                .as_deref()
                .unwrap_or("")
                .contains("ghp_1234567890"),
            "{:?}",
            diag.rendered
        );
        assert!(!diag.spans[0]
            .label
            .as_deref()
            .unwrap_or("")
            .contains("sk-ant-api03"));
        assert!(!diag.spans[0]
            .suggested_replacement
            .as_deref()
            .unwrap_or("")
            .contains("ghp_1234567890"));
    }
}
