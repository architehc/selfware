use super::file::{
    clear_file_snapshot, detect_line_ending, is_file_stale, preserve_line_endings,
    read_file_checked, resolve_safety_config, validate_tool_path, write_atomic_checked,
};
use super::Tool;
use crate::api::ApiClient;
use crate::config::SafetyConfig;
use crate::safety::process_env::SanitizedEnvExt;
use anyhow::{anyhow, Result};
use async_trait::async_trait;
use regex::Regex;
use serde_json::Value;
use std::path::Path;
use std::sync::Arc;

/// Maximum allowed length for a FIM instruction (in characters).
const FIM_INSTRUCTION_MAX_LEN: usize = 500;

/// Sanitize a user-provided FIM instruction to prevent prompt injection.
///
/// 1. Strips FIM-specific control tokens that could alter the prompt structure.
/// 2. Strips common prompt-injection patterns (e.g. "ignore previous instructions").
/// 3. Truncates to [`FIM_INSTRUCTION_MAX_LEN`] characters.
fn sanitize_fim_instruction(raw: &str) -> String {
    use std::sync::LazyLock;

    static FIM_TOKEN_RES: LazyLock<Vec<Regex>> = LazyLock::new(|| {
        [
            "<|fim_prefix|>",
            "<|fim_suffix|>",
            "<|fim_middle|>",
            "<|endoftext|>",
            "<|file_separator|>",
            "<|im_start|>",
            "<|im_end|>",
            "<|pad|>",
        ]
        .iter()
        .filter_map(|token| Regex::new(&format!("(?i){}", regex::escape(token))).ok())
        .collect()
    });

    static INJECTION_RES: LazyLock<Vec<Regex>> = LazyLock::new(|| {
        [
            r"(?i)ignore\s+(all\s+)?previous",
            r"(?i)disregard\s+(all\s+)?(previous\s+)?instructions?",
            r"(?i)forget\s+(all\s+)?(previous\s+)?instructions?",
            r"(?i)override\s+(all\s+)?(previous\s+)?instructions?",
            r"(?i)system\s*:",
            r"(?i)user\s*:",
            r"(?i)assistant\s*:",
            r"(?i)new\s+instructions?\s*:",
        ]
        .iter()
        .filter_map(|pat| Regex::new(pat).ok())
        .collect()
    });

    static WS_RE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"\s{2,}").expect("valid whitespace regex"));

    // ── Step 1: Remove FIM / special model tokens ──────────────────
    let mut sanitized = raw.to_string();
    for re in FIM_TOKEN_RES.iter() {
        // Case-insensitive replacement so e.g. "<|FIM_PREFIX|>" is also caught.
        sanitized = re.replace_all(&sanitized, "").to_string();
    }
    // Any other special-token opener (`<｜…｜>`, `<think>`, `</s>`,
    // `<start_of_turn>`, unicode-pipe lookalikes): drop the opener so no
    // control token reaches the completion endpoint.
    sanitized = crate::agent::result_envelope::strip_special_token_openers(&sanitized);

    // ── Step 2: Remove common injection patterns ───────────────────
    for re in INJECTION_RES.iter() {
        sanitized = re.replace_all(&sanitized, "").to_string();
    }

    // Collapse any resulting runs of whitespace.
    sanitized = WS_RE.replace_all(&sanitized, " ").to_string();
    let sanitized = sanitized.trim().to_string();

    // ── Step 3: Truncate to max length ─────────────────────────────
    if sanitized.len() > FIM_INSTRUCTION_MAX_LEN {
        // Truncate at a char boundary to avoid panicking on multi-byte chars.
        let mut end = FIM_INSTRUCTION_MAX_LEN;
        while !sanitized.is_char_boundary(end) && end > 0 {
            end -= 1;
        }
        sanitized[..end].to_string()
    } else {
        sanitized
    }
}

/// FIM must retain the original prefix/suffix verbatim when writing. If these
/// contain secrets or hostile control text, refuse before requesting a model
/// completion instead of silently writing a redacted version of the user's file.
fn validate_fim_context(
    path: &str,
    prefix: &str,
    suffix: &str,
    safety: &SafetyConfig,
) -> Result<()> {
    let args = serde_json::json!({"path": path}).to_string();
    for content in [prefix, suffix] {
        let gated = crate::safety::source_context::sanitize_tool_context(
            "file_fim_edit",
            &args,
            content,
            safety.trust_gate_tool_results,
        );
        let lower = content.to_ascii_lowercase();
        // Any chat-template special token (every `<|…|>` / `<｜…｜>` shape,
        // `<think>`, `<start_of_turn>`, `</s>`, …) — the completion endpoint
        // would tokenize it as a control token.
        if gated.content != content
            || crate::agent::result_envelope::contains_special_token(content)
            || lower.contains("[selfware_fim_metadata_")
        {
            return Err(anyhow!("FIM context contains credentials or unsafe control text. Use a targeted file_edit that does not send this context to the model."));
        }
    }
    Ok(())
}

/// A tool that uses Fill-in-the-Middle (FIM) to intelligently edit code.
/// Supports optional per-instance safety configuration for multi-agent
/// scenarios via [`FileFimEdit::with_safety_config`].
pub struct FileFimEdit {
    client: Arc<ApiClient>,
    /// Per-instance safety config. When `Some`, overrides the global `SAFETY_CONFIG`.
    /// When `None`, falls back to the global or default config (backward compatible).
    pub safety_config: Option<SafetyConfig>,
}

impl FileFimEdit {
    pub fn new(client: Arc<ApiClient>) -> Self {
        Self {
            client,
            safety_config: None,
        }
    }

    pub fn with_safety_config(client: Arc<ApiClient>, config: SafetyConfig) -> Self {
        Self {
            client,
            safety_config: Some(config),
        }
    }
}

#[async_trait]
impl Tool for FileFimEdit {
    fn name(&self) -> &str {
        "file_fim_edit"
    }

    fn description(&self) -> &str {
        "Use intelligent Fill-in-the-Middle (FIM) to replace a block of code. Provide path, start_line, and end_line of the block to replace, and the instruction of what should go there. The AI will intelligently generate the middle part based on context."
    }

    fn schema(&self) -> Value {
        serde_json::json!({
            "type": "object",
            "properties": {
                "path": {"type": "string"},
                "start_line": {"type": "integer", "description": "1-based starting line number to replace"},
                "end_line": {"type": "integer", "description": "1-based ending line number to replace"},
                "instruction": {"type": "string", "description": "What should the model generate to replace this block?"}
            },
            "required": ["path", "start_line", "end_line", "instruction"]
        })
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        // Relative paths resolve against the agent's workspace root.
        let args = crate::tools::workspace_root::anchor_json(args, &["path"]);
        let path = args["path"]
            .as_str()
            .ok_or_else(|| anyhow!("Missing path"))?;
        let start_line = args["start_line"]
            .as_u64()
            .ok_or_else(|| anyhow!("Missing start_line"))? as usize;
        let end_line = args["end_line"]
            .as_u64()
            .ok_or_else(|| anyhow!("Missing end_line"))? as usize;
        let raw_instruction = args["instruction"]
            .as_str()
            .ok_or_else(|| anyhow!("Missing instruction"))?;

        // Sanitize instruction to prevent prompt injection (issue #62)
        let instruction = sanitize_fim_instruction(raw_instruction);

        // Validate path safety BEFORE any file I/O
        let safety = resolve_safety_config(self.safety_config.as_ref());
        validate_tool_path(path, &safety)?;

        // Stale-guard: reject if file changed since last read
        if let Some(true) = is_file_stale(path) {
            return Err(anyhow!(
                "File {} changed on disk since you last read it. Re-read the file and try again.",
                path
            ));
        }

        let (content, _) =
            read_file_checked(path, &safety, Some(crate::tools::file::MAX_READ_SIZE)).await?;
        let line_ending = detect_line_ending(&content);
        let lines: Vec<&str> = content.lines().collect();

        if start_line == 0
            || start_line > lines.len()
            || end_line < start_line
            || end_line > lines.len()
        {
            return Err(anyhow!("Invalid line range"));
        }

        let prefix = lines[..start_line - 1].join("\n");
        let suffix = lines[end_line..].join("\n");
        validate_fim_context(path, &prefix, &suffix, &safety)?;

        // Format prompt using Qwen's specific FIM tokens (or standard FIM).
        // The instruction is placed inside a clearly-delimited metadata block
        // *before* the FIM prefix so that it cannot be confused with file
        // content or inject additional FIM control tokens.
        let prompt = format!(
            "[SELFWARE_FIM_METADATA_BEGIN]\ninstruction={}\n[SELFWARE_FIM_METADATA_END]\n<|fim_prefix|>{}\n<|fim_suffix|>{}\n<|fim_middle|>",
            instruction, prefix, suffix
        );

        let response = self
            .client
            .completion(
                &prompt,
                Some(2048),
                Some(vec![
                    "<|file_separator|>".to_string(),
                    "<|endoftext|>".to_string(),
                ]),
            )
            .await?;

        let middle = response
            .choices
            .first()
            .map(|c| c.text.clone())
            .unwrap_or_default();

        // Validate generated output before writing
        let trimmed = middle.trim();
        if trimmed.is_empty() {
            return Err(anyhow!(
                "FIM generated empty output \u{2014} refusing to write. \
                 The model may not have understood the instruction."
            ));
        }

        // Apply the direct edit write policy to the actual generated replacement.
        // This includes encoded-secret evasions and path-specific content rules.
        crate::safety::SafetyChecker::new(&safety).check_tool_call(
            &crate::api::types::ToolCall {
                id: "fim-generated-edit".to_string(),
                call_type: "function".to_string(),
                function: crate::api::types::ToolFunction {
                    name: "file_edit".to_string(),
                    arguments: serde_json::json!({"path": path, "new_str": middle}).to_string(),
                },
            },
        )?;
        let new_content = join_fim_parts(&prefix, &middle, &suffix);

        // For Rust files, run a quick syntax check before writing
        if path.ends_with(".rs") {
            use tokio::process::Command;
            let workspace = crate::tools::workspace_root::current_path();
            // stdin input carries no path, so rustfmt cannot infer the crate's
            // edition; resolve it from the file's own Cargo.toml/rustfmt.toml
            // (a hard-coded 2021 misparsed 2015/2024 crates).
            let file_path = Path::new(path);
            let file_path = if file_path.is_absolute() {
                file_path.to_path_buf()
            } else {
                workspace.join(file_path)
            };
            let edition = crate::testing::rust_edition::resolve_rust_edition(&file_path);
            let mut check = Command::new("rustfmt");
            check
                .sanitized_env()
                .pin_rustup_toolchain()
                // rustfmt discovers rustfmt.toml from its cwd: the workspace root.
                .current_dir(&workspace)
                .args(["--edition", edition.edition.as_str(), "--check"])
                .stdin(std::process::Stdio::piped())
                // Both streams: diffs go to stdout, parse errors to stderr, and
                // the classifier needs both to tell them apart.
                .stdout(std::process::Stdio::piped())
                .stderr(std::process::Stdio::piped())
                .kill_on_drop(true);
            #[cfg(unix)]
            check.process_group(0);

            if let Ok(mut child) = check.spawn() {
                let mut group_guard =
                    crate::tools::process_guard::ProcessGroupGuard::from_tokio_child(&child);
                if let Err(err) = group_guard.ensure_containment_or_kill() {
                    let _ = child.kill().await;
                    let _ =
                        tokio::time::timeout(std::time::Duration::from_secs(1), child.wait()).await;
                    return Err(anyhow::Error::new(err)
                        .context("Failed to contain rustfmt syntax check subprocess"));
                }
                if let Some(mut stdin) = child.stdin.take() {
                    use tokio::io::AsyncWriteExt;
                    let bytes = new_content.clone().into_bytes();
                    tokio::spawn(async move {
                        let _ = stdin.write_all(&bytes).await;
                    });
                }
                // rustfmt exits 1 for parse errors AND (on some versions) for
                // formatting diffs; the old `exit >= 2` test never fired, so
                // parse errors were written anyway. Classify by output instead,
                // the same way the verification syntax gate does.
                match tokio::time::timeout(
                    std::time::Duration::from_secs(15),
                    crate::tools::process_guard::wait_with_output_without_reaping_capped(
                        &mut child,
                        crate::tools::process_guard::MAX_GROUPED_OUTPUT_BYTES,
                    ),
                )
                .await
                {
                    Ok(Ok(out)) => {
                        if group_guard.has_active_job_processes_after_grace(
                            std::time::Duration::from_millis(150),
                        ) {
                            let _ = group_guard
                                .kill_and_wait_bounded(std::time::Duration::from_secs(1));
                            group_guard.kill();
                            return Err(anyhow!(
                                "rustfmt syntax check left lingering descendant processes or unverified job accounting; process tree terminated"
                            ));
                        }
                        group_guard.disarm();
                        let combined = format!(
                            "{}\n{}",
                            String::from_utf8_lossy(&out.stdout),
                            String::from_utf8_lossy(&out.stderr)
                        );
                        if fim_rustfmt_blocks(out.status.success(), &combined) {
                            let first: String = String::from_utf8_lossy(&out.stderr)
                                .lines()
                                .map(str::trim)
                                .find(|l| !l.is_empty())
                                .unwrap_or("parse error")
                                .chars()
                                .take(150)
                                .collect();
                            return Err(anyhow!(
                                "FIM-generated code has Rust syntax errors ({first}; rustfmt, {}). \
                                 Refusing to write to prevent corruption.",
                                edition.describe()
                            ));
                        }
                    }
                    _ => {
                        let _ =
                            group_guard.kill_and_wait_bounded(std::time::Duration::from_secs(1));
                        let _ = child.kill().await;
                        let _ =
                            tokio::time::timeout(std::time::Duration::from_secs(1), child.wait())
                                .await;
                    }
                }
            }
            // If rustfmt is not available, proceed without the check.
        }

        // No on-disk `<file>.fim-backup` sibling: that copy was never passed
        // through the path policy and followed a symlink planted at the
        // backup name (a repository shipping `x.fim-backup -> .git/hooks/
        // pre-commit` or `-> ../../.bashrc` got the file's bytes and mode
        // written there). Undo comes from the in-memory edit history, like
        // file_write; crash safety from the atomic write below.
        let final_content = preserve_line_endings(&new_content, line_ending);
        // Atomic temp+rename with the parent re-validated, like the other
        // file tools: a cancel/timeout mid-write must not leave a torn file.
        write_atomic_checked(Path::new(path), &final_content, &safety).await?;
        clear_file_snapshot(path);

        Ok(serde_json::json!({
            "status": "success",
            "message": format!("Successfully replaced lines {}-{} using FIM.", start_line, end_line)
        }))
    }
}

fn join_fim_parts(prefix: &str, middle: &str, suffix: &str) -> String {
    let mut out = String::with_capacity(prefix.len() + middle.len() + suffix.len() + 2);
    out.push_str(prefix);
    if !prefix.is_empty() && !prefix.ends_with('\n') && !middle.starts_with('\n') {
        out.push('\n');
    }
    out.push_str(middle);
    if !suffix.is_empty() && !middle.ends_with('\n') && !suffix.starts_with('\n') {
        out.push('\n');
    }
    out.push_str(suffix);
    out
}

/// Whether a `rustfmt --check` run over FIM output must block the write:
/// only a genuine parse failure blocks. Formatting diffs and a rustup shim
/// without the rustfmt component (check not run) do not.
fn fim_rustfmt_blocks(success: bool, combined_output: &str) -> bool {
    use crate::testing::verification::{classify_rustfmt_failure, RustfmtFailureKind};
    !success && classify_rustfmt_failure(combined_output) == RustfmtFailureKind::SyntaxFailure
}

#[cfg(test)]
#[path = "../../tests/unit/tools/fim/fim_test.rs"]
mod tests;
