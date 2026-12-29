//! Per-turn debug artifacts.
//!
//! After every LLM call, selfware writes a JSON file under
//! `<workdir>/.selfware/turns/turn_NNNN.json` containing the sanitized
//! request body, the raw response body, the parsed tool calls, and the
//! agent's decision.  This makes post-mortem debugging of long runs
//! (NONTERM_PROSE failures, gate refusals, oscillation loops) tractable
//! without rerunning under multiple `SELFWARE_DEBUG_*` env vars.
//!
//! Capture is off by default. Set `agent.disable_turn_artifacts = false`
//! in `selfware.toml` (or env equivalent) to opt in for diagnostics.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

use super::scratch_dir::{self, ScratchDir};
use crate::api::types::ToolCall;

/// What the agent did with a model response after parsing it.
///
/// The decision must name what actually happened (AGENTS.md rule 3): a turn is
/// `executed_tools` only for the calls that reached execution, calls rejected
/// before execution are listed with the reason, and a turn whose batch never
/// reached dispatch says so instead of claiming execution.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum AgentDecision {
    /// Tool calls were parsed; whether any of them reaches execution is not
    /// yet known. Recorded when a turn is captured before dispatch and
    /// refined once dispatch has happened.
    ///
    /// The Rust name is kept for source compatibility with existing call
    /// sites; it serializes as `pending_dispatch` because no execution has
    /// been observed when it is recorded.
    #[serde(rename = "pending_dispatch")]
    ExecutedTools { tools: Vec<String> },
    /// The batch was dispatched. `tools` lists ONLY the calls that reached
    /// execution, in order, each with its outcome; calls the dispatcher
    /// refused before execution (unknown tool, schema validation, safety
    /// block, policy, duplicate suppression, ...) are in `rejected_tools`.
    #[serde(rename = "executed_tools")]
    Dispatched {
        tools: Vec<ExecutedTool>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        rejected_tools: Vec<RejectedTool>,
    },
    /// Every parsed call was refused before execution; nothing ran.
    RejectedTools { rejected_tools: Vec<RejectedTool> },
    /// A gate stopped the turn before the batch was dispatched (budget cap,
    /// plan mode, repetition guard, progress guard, cancellation, ...).
    /// `tools` names the parsed calls that did not run.
    StoppedBeforeDispatch { reason: String, tools: Vec<String> },
    /// The model emitted no tool call and no completion text accepted.
    NoToolCall,
    /// A nudge / system directive was injected into history.
    NudgeInjected { reason: String },
    /// The agent gave up on this turn (e.g. tool_call failed validation).
    Aborted { reason: String },
    /// The model produced a final text answer that was accepted.
    #[serde(alias = "completed")]
    FinalAnswer { text: String },
    /// The completion gate refused; carries the gate's refusal text.
    Refused { reason: String },
}

/// A tool call that reached execution, with its outcome.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ExecutedTool {
    pub name: String,
    /// Whether the tool reported success.
    pub ok: bool,
}

/// A tool call refused before execution, with the refusal the model saw.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RejectedTool {
    pub name: String,
    pub reason: String,
}

/// One dispatcher event for a tool call of the current batch, in order.
/// Recorded by the dispatch funnels; [`classify_dispatch`] turns the journal
/// into the turn's [`AgentDecision`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum DispatchEvent {
    /// The call reached execution (the tool ran, or was served from the
    /// tool cache inside the execution path).
    Executed { name: String, ok: bool },
    /// A tool-result (or skip) message was pushed for the call. Paired with
    /// a preceding unconsumed `Executed` of the same name it is that
    /// execution's result; otherwise the call was refused before execution
    /// and `text` is the refusal.
    Answered {
        name: String,
        success: bool,
        text: String,
    },
}

/// Longest refusal reason kept in an artifact.
const MAX_REJECTION_REASON_CHARS: usize = 300;

/// Classify a dispatched batch from its dispatcher journal.
///
/// `parsed` are the tool names the batch was called with, in order. A call
/// that was neither executed nor answered (e.g. cancellation broke the loop)
/// is reported as rejected with `unanswered_reason`. With nothing executed
/// and nothing refused, the batch was stopped before dispatch.
pub(crate) fn classify_dispatch(
    parsed: &[String],
    journal: &[DispatchEvent],
    unanswered_reason: &str,
) -> AgentDecision {
    let mut executed: Vec<ExecutedTool> = Vec::new();
    let mut rejected: Vec<RejectedTool> = Vec::new();
    // Executions not yet paired with their result message.
    let mut open: Vec<usize> = Vec::new();
    for event in journal {
        match event {
            DispatchEvent::Executed { name, ok } => {
                executed.push(ExecutedTool {
                    name: name.clone(),
                    ok: *ok,
                });
                open.push(executed.len() - 1);
            }
            DispatchEvent::Answered {
                name,
                success,
                text,
            } => {
                if let Some(pos) = open.iter().position(|&i| executed[i].name == *name) {
                    open.remove(pos);
                } else if !*success {
                    rejected.push(RejectedTool {
                        name: name.clone(),
                        reason: text.chars().take(MAX_REJECTION_REASON_CHARS).collect(),
                    });
                }
            }
        }
    }
    if executed.is_empty() && rejected.is_empty() {
        return AgentDecision::StoppedBeforeDispatch {
            reason: unanswered_reason.to_string(),
            tools: parsed.to_vec(),
        };
    }
    // Parsed calls neither executed nor refused never got a result.
    let mut accounted: Vec<&str> = executed
        .iter()
        .map(|t| t.name.as_str())
        .chain(rejected.iter().map(|t| t.name.as_str()))
        .collect();
    let mut unanswered = Vec::new();
    for name in parsed {
        if let Some(pos) = accounted.iter().position(|n| *n == name.as_str()) {
            accounted.remove(pos);
        } else {
            unanswered.push(RejectedTool {
                name: name.clone(),
                reason: unanswered_reason.to_string(),
            });
        }
    }
    rejected.extend(unanswered);
    if executed.is_empty() {
        AgentDecision::RejectedTools {
            rejected_tools: rejected,
        }
    } else {
        AgentDecision::Dispatched {
            tools: executed,
            rejected_tools: rejected,
        }
    }
}

/// One captured LLM call with everything needed for offline debugging.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TurnArtifact {
    pub step: usize,
    pub timestamp: DateTime<Utc>,
    /// The full request body that was POSTed, with secrets stripped.
    pub request_body: serde_json::Value,
    /// The raw response body as parsed JSON (may be a partial reconstruction
    /// for streaming — finish_reason / token counts come from the SSE stream).
    pub response_body: serde_json::Value,
    pub finish_reason: Option<String>,
    pub completion_tokens: Option<u32>,
    pub prompt_tokens: Option<u32>,
    /// Qwen/DeepSeek-style `<think>...</think>` reasoning content captured
    /// alongside the visible response.  Older artifacts may omit the field;
    /// `serde(default)` keeps deserialization compatible with both shapes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning_content: Option<String>,
    /// What selfware extracted from the response.
    pub parsed_tool_calls: Vec<ToolCall>,
    /// What selfware did with it.
    pub agent_decision: AgentDecision,
    /// Whole model call: request send → complete response / end of stream
    /// (`ChatMetadata::elapsed_ms`). Artifacts written before 2026-09-25
    /// held the streaming time-to-headers here instead.
    pub elapsed_ms: u64,
    /// Streaming only: send → response headers (stream established), a part
    /// of `elapsed_ms`. Not a time-to-first-token. Absent for non-streaming
    /// calls and in older artifacts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub time_to_headers_ms: Option<u64>,
    /// Shadow-mode evidence ledger state at the end of this turn.
    ///
    /// Written so recorded sessions can be inspected empirically: whether the
    /// citations name the right files, and what the debt curve actually looks
    /// like, before anything is tuned or displayed. Omitted from older
    /// artifacts, hence `default`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub evidence: Option<EvidenceSnapshot>,
    /// Log probability information for tokens, when requested and returned.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub logprobs: Option<serde_json::Value>,
    /// Per-turn requested vs actual model, GGUF SHA-256, backend/ordinal,
    /// template/schema version, and fallback provenance (`P0.1`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub execution_attribution: Option<TurnExecutionAttribution>,
}

/// Complete per-turn execution attribution record (`P0.1`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TurnExecutionAttribution {
    pub step: usize,
    pub requested_model: String,
    pub actual_model: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gguf_sha256: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub compute_backend: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cuda_device_ordinal: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cuda_device_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chat_template_version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_schema_version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_schema_sha256: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fallback_reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fallback_initiator: Option<String>,
}

/// What the ledger held at the end of a turn. Deliberately a summary plus
/// citations rather than the whole ledger: the artifact is for reading.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EvidenceSnapshot {
    /// Obligations still owed.
    pub outstanding: usize,
    /// Lines changed that nobody has read.
    pub unreviewed_lines: usize,
    /// Lines changed that no executed test covered.
    pub untested_lines: usize,
    /// Outstanding obligations whose size could not be determined. Non-zero
    /// means the line totals above are a floor, not a total.
    #[serde(default)]
    pub unknown_size_obligations: usize,
    /// Outstanding `BrokenByRemoval` obligations (deletions/removals whose
    /// dependents have not yet been verified). Persisted explicitly so
    /// cross-process activity receipts retain removal debt after citations are
    /// stripped.
    #[serde(default)]
    pub removal_obligations: usize,
    /// Mutations that could not be attributed to a path, with their reasons.
    /// Persisted rather than debug-logged: this is the record that says whether
    /// the classifier's schema assumptions match real traffic.
    #[serde(default)]
    pub unattributed: Vec<crate::phi::observer::UnattributedRecord>,
    /// Commands observed this task, with outcomes and uncertainty.
    #[serde(default)]
    pub observations: Vec<crate::phi::observer::ObservationRecord>,
    /// Observations that may have changed files the ledger did not record. Any
    /// non-zero value means the totals above are a floor, not a total.
    #[serde(default)]
    pub possible_unrecorded_mutations: usize,
    /// One line per outstanding obligation, naming file and turn.
    pub citations: Vec<String>,
}

/// Replace every non-null string or number at or below `value` with `<redacted>`.
fn redact_all_turn_artifact_values(value: &mut serde_json::Value) {
    match value {
        serde_json::Value::String(_) | serde_json::Value::Number(_) => {
            *value =
                serde_json::Value::String(crate::config::model::REDACTED_SECRET_MARKER.to_string());
        }
        serde_json::Value::Object(map) => {
            map.values_mut().for_each(redact_all_turn_artifact_values)
        }
        serde_json::Value::Array(items) => {
            items.iter_mut().for_each(redact_all_turn_artifact_values)
        }
        _ => {}
    }
}

/// Scrub inline secrets from a single string leaf using the non-destructive
/// model-facing redactor (preserving code/prose line fidelity while replacing
/// embedded tokens, Bearer credentials, PEM bodies, and `KEY=value` secrets).
fn scrub_turn_artifact_string_leaf(s: &mut String) {
    if s == crate::config::model::REDACTED_SECRET_MARKER {
        return;
    }
    let redaction = crate::safety::redact::redact_for_model(
        s,
        crate::safety::redact::RedactionContext::Generic,
    );
    if redaction.redacted > 0 {
        *s = redaction.content;
    }
}

/// Schema-scope-aware sanitizer for outgoing LLM/MCP request bodies.
///
/// Inside [`crate::safety::redact::JsonRedactionScope::JsonSchema`] subtrees
/// (`tools[].function.parameters`, `tools[].parameters`, `inputSchema`,
/// `outputSchema`, `response_format.json_schema.schema`, `$defs`, `definitions`,
/// and heuristically recognized JSON Schema descriptors), structural keywords
/// (`type`, `properties`, `additionalProperties`, `required`, `items`, `enum`,
/// `oneOf`, `anyOf`, `allOf`, `not`, `format`, `pattern`, numeric/length bounds)
/// and schema property names (`env`, `headers`, `api_key`, `token`, `password`,
/// `access_set`, …) are NEVER replaced with `<redacted>`, while string leaves
/// (`description`, `default`, `examples`, `const`) still undergo inline secret
/// pattern scrubbing.
///
/// Inside [`crate::safety::redact::JsonRedactionScope::RuntimeValue`] subtrees,
/// every config-predicate secret key, `env` / `environment` / `headers` map,
/// `access_set.value`, and JSON-encoded `tool_calls[].function.arguments` secret
/// continues to be 100% redacted.
pub fn sanitize_request_body_with_scope(
    body: &mut serde_json::Value,
    scope: crate::safety::redact::JsonRedactionScope,
) {
    use crate::safety::redact::{
        child_enters_json_schema_scope, is_json_schema_descriptor,
        is_json_schema_map_of_subschemas_keyword, is_json_schema_structural_unchanged_keyword,
        is_map_of_json_schemas, is_sensitive_key, JsonRedactionScope,
    };

    let effective_scope = match (scope, body.as_object()) {
        (JsonRedactionScope::RuntimeValue, Some(obj)) if is_json_schema_descriptor(obj) => {
            JsonRedactionScope::JsonSchema
        }
        _ => scope,
    };

    match effective_scope {
        JsonRedactionScope::JsonSchema => match body {
            serde_json::Value::String(s) => scrub_turn_artifact_string_leaf(s),
            serde_json::Value::Array(items) => {
                for item in items {
                    sanitize_request_body_with_scope(item, JsonRedactionScope::JsonSchema);
                }
            }
            serde_json::Value::Object(map) => {
                for (key, val) in map.iter_mut() {
                    if is_json_schema_structural_unchanged_keyword(key) {
                        continue;
                    } else if is_json_schema_map_of_subschemas_keyword(key) {
                        if let serde_json::Value::Object(sub_map) = val {
                            for (_, sub_schema) in sub_map.iter_mut() {
                                sanitize_request_body_with_scope(
                                    sub_schema,
                                    JsonRedactionScope::JsonSchema,
                                );
                            }
                        } else {
                            sanitize_request_body_with_scope(val, JsonRedactionScope::JsonSchema);
                        }
                    } else if key == "dependencies" {
                        if let serde_json::Value::Object(dep_map) = val {
                            for (_, dep_val) in dep_map.iter_mut() {
                                if dep_val.is_object() {
                                    sanitize_request_body_with_scope(
                                        dep_val,
                                        JsonRedactionScope::JsonSchema,
                                    );
                                }
                            }
                        }
                    } else {
                        sanitize_request_body_with_scope(val, JsonRedactionScope::JsonSchema);
                    }
                }
            }
            _ => {}
        },
        JsonRedactionScope::RuntimeValue => match body {
            serde_json::Value::String(s) => scrub_turn_artifact_string_leaf(s),
            serde_json::Value::Array(items) => {
                crate::safety::redact::redact_json_argv_for_logs(items);
                for item in items {
                    sanitize_request_body_with_scope(item, JsonRedactionScope::RuntimeValue);
                }
            }
            serde_json::Value::Object(map) => {
                let parent_snapshot = map.clone();
                let parent_is_access_set_fn = map
                    .get("name")
                    .and_then(serde_json::Value::as_str)
                    .is_some_and(|n| n.eq_ignore_ascii_case("access_set"));

                for (key, val) in map.iter_mut() {
                    if child_enters_json_schema_scope(&parent_snapshot, key, val) {
                        sanitize_request_body_with_scope(val, JsonRedactionScope::JsonSchema);
                        continue;
                    }
                    if matches!(key.as_str(), "$defs" | "definitions")
                        && is_map_of_json_schemas(val)
                    {
                        if let serde_json::Value::Object(defs_map) = val {
                            for (_, sub_schema) in defs_map.iter_mut() {
                                sanitize_request_body_with_scope(
                                    sub_schema,
                                    JsonRedactionScope::JsonSchema,
                                );
                            }
                        }
                        continue;
                    }
                    if key == "arguments" {
                        match val {
                            serde_json::Value::String(s) => {
                                let trimmed = s.trim_start();
                                if trimmed.starts_with('{') || trimmed.starts_with('[') {
                                    if let Ok(mut parsed) =
                                        serde_json::from_str::<serde_json::Value>(s)
                                    {
                                        let before = parsed.clone();
                                        if parent_is_access_set_fn {
                                            if let Some(v_field) = parsed
                                                .as_object_mut()
                                                .and_then(|m| m.get_mut("value"))
                                            {
                                                redact_all_turn_artifact_values(v_field);
                                            }
                                        }
                                        sanitize_request_body_with_scope(
                                            &mut parsed,
                                            JsonRedactionScope::RuntimeValue,
                                        );
                                        if parsed != before {
                                            if let Ok(encoded) = serde_json::to_string(&parsed) {
                                                *s = encoded;
                                            }
                                        }
                                        continue;
                                    }
                                }
                                scrub_turn_artifact_string_leaf(s);
                            }
                            serde_json::Value::Object(_) => {
                                if parent_is_access_set_fn {
                                    if let Some(v_field) =
                                        val.as_object_mut().and_then(|m| m.get_mut("value"))
                                    {
                                        redact_all_turn_artifact_values(v_field);
                                    }
                                }
                                sanitize_request_body_with_scope(
                                    val,
                                    JsonRedactionScope::RuntimeValue,
                                );
                            }
                            other => {
                                sanitize_request_body_with_scope(
                                    other,
                                    JsonRedactionScope::RuntimeValue,
                                );
                            }
                        }
                        continue;
                    }
                    if crate::config::model::is_secret_key_name(key)
                        || is_sensitive_key(key)
                        || crate::config::model::is_secret_map_name(key)
                        || key.eq_ignore_ascii_case("environment")
                    {
                        redact_all_turn_artifact_values(val);
                    } else if key.eq_ignore_ascii_case("access_set") {
                        if let serde_json::Value::Object(inner) = val {
                            for (ik, iv) in inner.iter_mut() {
                                if ik.eq_ignore_ascii_case("value") {
                                    redact_all_turn_artifact_values(iv);
                                } else {
                                    sanitize_request_body_with_scope(
                                        iv,
                                        JsonRedactionScope::RuntimeValue,
                                    );
                                }
                            }
                        } else {
                            redact_all_turn_artifact_values(val);
                        }
                    } else if key.eq_ignore_ascii_case("endpoint") {
                        if let serde_json::Value::String(s) = val {
                            *s = crate::config::redact_endpoint(s);
                        }
                    } else {
                        sanitize_request_body_with_scope(val, JsonRedactionScope::RuntimeValue);
                    }
                }
            }
            _ => {}
        },
    }
}

/// Strip API keys, Authorization headers, and bearer tokens from a request body
/// while preserving JSON Schema tool/output definitions intact (`P1.6`).
/// Mutates in place, walking the entire JSON tree to any depth.
pub fn sanitize_request_body(body: &mut serde_json::Value) {
    sanitize_request_body_with_scope(
        body,
        crate::safety::redact::JsonRedactionScope::RuntimeValue,
    );
}

/// Where turn artifacts live, relative to the project-local `.selfware/`.
pub(crate) const TURNS_SUBDIR: &str = "turns";

/// Resolve the directory artifacts should be written into for the given workdir.
///
/// Returns `<workdir>/.selfware/turns`.
pub fn artifact_dir(workdir: &Path) -> PathBuf {
    workdir.join(scratch_dir::SELFWARE_DIR).join(TURNS_SUBDIR)
}

/// Ensure the project-local `<workdir>/.selfware/` directory carries a
/// `.gitignore` that ignores everything inside it, so the agent's scratch
/// (turn artifacts, spilled tool results, …) can't be accidentally committed
/// into the user's repo. No-op if the dir doesn't exist or the file is
/// already present. The write is pinned to the real `.selfware/` and creates
/// the file exclusively: a checkout shipping `.selfware/.gitignore` as a
/// (dangling) symlink gets nothing created at its target.
/// Best-effort — a failure to write it must never break the caller.
pub(crate) fn ensure_selfware_gitignore(workdir: &Path) {
    if let Ok(dir) = ScratchDir::open(workdir, &[], false) {
        let _ = dir.write_new(
            ".gitignore",
            "# Selfware scratch — do not commit.\n*\n".as_bytes(),
        );
    }
}

/// Maximum number of turn-artifact files to retain per workdir. Older files
/// are pruned so long-running or repeated sessions don't grow unbounded
/// (mirrors the checkpoint retention cap).
const MAX_TURN_ARTIFACTS: usize = 500;

/// Delete the oldest `turn_*.json` files in `dir` when their count exceeds
/// `MAX_TURN_ARTIFACTS`, ordered by last-modified time. Best-effort: any error
/// is logged and never propagated — pruning must never break the agent loop.
async fn prune_old_artifacts(dir: &Path) {
    let mut entries: Vec<(std::time::SystemTime, std::path::PathBuf)> = Vec::new();
    let mut rd = match tokio::fs::read_dir(dir).await {
        Ok(rd) => rd,
        Err(_) => return,
    };
    while let Ok(Some(entry)) = rd.next_entry().await {
        let path = entry.path();
        let is_turn = path
            .file_name()
            .and_then(|s| s.to_str())
            .map(|n| n.starts_with("turn_") && n.ends_with(".json"))
            .unwrap_or(false);
        if !is_turn {
            continue;
        }
        let mtime = match entry.metadata().await.and_then(|m| m.modified()) {
            Ok(t) => t,
            Err(_) => continue,
        };
        entries.push((mtime, path));
    }
    if entries.len() <= MAX_TURN_ARTIFACTS {
        return;
    }
    // Oldest first, then remove the overflow.
    entries.sort_by_key(|(t, _)| *t);
    let remove_count = entries.len() - MAX_TURN_ARTIFACTS;
    for (_, path) in entries.into_iter().take(remove_count) {
        if let Err(e) = tokio::fs::remove_file(&path).await {
            tracing::warn!("Failed to prune turn artifact {:?}: {}", path, e);
        }
    }
}

/// File name of the artifact for `step`.
fn artifact_name(step: usize) -> String {
    format!("turn_{:04}.json", step)
}

/// Path of the artifact file for `step` under `dir`.
pub fn artifact_path(dir: &Path, step: usize) -> PathBuf {
    dir.join(artifact_name(step))
}

/// The smallest step `>= from` whose artifact file does not exist yet in
/// `workdir`'s artifact directory. Artifact history is append-only: a new
/// turn never takes a slot an earlier process (or resumed segment) wrote.
pub fn next_free_step(workdir: &Path, from: usize) -> usize {
    let mut step = from.max(1);
    // No (real) artifact directory yet: nothing is taken. A directory that
    // can't be pinned can't be written to either.
    let Ok(dir) = ScratchDir::open(workdir, &[TURNS_SUBDIR], false) else {
        return step;
    };
    while dir.exists(&artifact_name(step)) {
        step += 1;
    }
    step
}

/// Write a `TurnArtifact` to `<workdir>/.selfware/turns/turn_{step:04}.json`.
///
/// Errors are logged but never propagated — debug capture must never break
/// the agent loop.
///
/// The directory is pinned (see `scratch_dir`): a checkout shipping
/// `.selfware/turns` or a `turn_NNNN.json` as a symlink gets nothing written
/// through it.
pub async fn write_artifact(workdir: &Path, artifact: &TurnArtifact) {
    let dir = match ScratchDir::open(workdir, &[TURNS_SUBDIR], true) {
        Ok(dir) => dir,
        Err(e) => {
            tracing::warn!(
                "Failed to create turn artifact dir {:?}: {}",
                artifact_dir(workdir),
                e
            );
            return;
        }
    };
    // Drop a .gitignore into the project-local .selfware/ so scratch isn't
    // accidentally committed into the user's repo.
    ensure_selfware_gitignore(workdir);
    let name = artifact_name(artifact.step);
    let json = match serde_json::to_string_pretty(artifact) {
        Ok(s) => s,
        Err(e) => {
            tracing::warn!("Failed to serialize turn artifact {}: {}", artifact.step, e);
            return;
        }
    };
    if let Err(e) = dir.write(&name, json.as_bytes()) {
        tracing::warn!(
            "Failed to write turn artifact {:?}: {}",
            dir.path().join(&name),
            e
        );
        return;
    }
    prune_old_artifacts(dir.path()).await;
}

#[cfg(test)]
#[path = "../../tests/unit/agent/turn_artifacts/turn_artifacts_test.rs"]
mod tests;

#[cfg(test)]
mod p1_6_schema_preserving_tests {
    use super::*;
    use crate::safety::redact::schema_types_are_replayable;
    use crate::tools::access::AccessSetTool;
    use crate::tools::http::HttpRequest;
    use crate::tools::process::ProcessStart;
    use crate::tools::shell_exec::ShellExec;
    use crate::tools::Tool;

    #[test]
    fn sanitize_request_body_preserves_tool_schemas_byte_for_byte_and_strips_runtime_secrets() {
        let access_tool = AccessSetTool::new();
        let tools_arr = serde_json::json!([
            {
                "type": "function",
                "function": {
                    "name": ShellExec.name(),
                    "description": ShellExec.description(),
                    "parameters": ShellExec.schema(),
                }
            },
            {
                "type": "function",
                "function": {
                    "name": HttpRequest.name(),
                    "description": HttpRequest.description(),
                    "parameters": HttpRequest.schema(),
                }
            },
            {
                "type": "function",
                "function": {
                    "name": ProcessStart.name(),
                    "description": ProcessStart.description(),
                    "parameters": ProcessStart.schema(),
                }
            },
            {
                "type": "function",
                "function": {
                    "name": access_tool.name(),
                    "description": access_tool.description(),
                    "parameters": access_tool.schema(),
                }
            }
        ]);

        let mut req = serde_json::json!({
            "model": "selfware-local",
            "api_key": "sk-proj-TurnArtifactTopSecretKey1234567890",
            "tools": tools_arr,
            "messages": [
                {
                    "role": "user",
                    "content": "Use Authorization: Bearer sk-live-TurnMsgBearerSecret1234567890"
                },
                {
                    "role": "assistant",
                    "tool_calls": [
                        {
                            "id": "tc_1",
                            "type": "function",
                            "function": {
                                "name": "shell_exec",
                                "arguments": "{\"command\":\"cargo test\",\"env\":{\"AWS_SECRET_ACCESS_KEY\":\"wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY\"}}"
                            }
                        },
                        {
                            "id": "tc_2",
                            "type": "function",
                            "function": {
                                "name": "http_request",
                                "arguments": "{\"url\":\"http://127.0.0.1:8000\",\"headers\":{\"Authorization\":\"Bearer sk-live-TurnHdrBearerSecret1234567890\"}}"
                            }
                        }
                    ]
                }
            ]
        });

        let unredacted_tools_json = serde_json::to_string(&req["tools"]).unwrap();
        sanitize_request_body(&mut req);

        assert_eq!(
            req["tools"][0]["function"]["parameters"]["properties"]["env"]["type"],
            "object"
        );
        assert_eq!(
            req["tools"][0]["function"]["parameters"]["properties"]["env"]["additionalProperties"]
                ["type"],
            "string"
        );
        assert_eq!(
            req["tools"][1]["function"]["parameters"]["properties"]["headers"]["type"],
            "object"
        );
        assert_eq!(
            req["tools"][1]["function"]["parameters"]["properties"]["headers"]
                ["additionalProperties"]["type"],
            "string"
        );
        assert!(schema_types_are_replayable(&req["tools"]));
        assert_eq!(
            serde_json::to_string(&req["tools"]).unwrap(),
            unredacted_tools_json
        );

        let dumped = serde_json::to_string(&req).unwrap();
        for secret in [
            "sk-proj-TurnArtifactTopSecretKey1234567890",
            "sk-live-TurnMsgBearerSecret1234567890",
            "wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY",
            "sk-live-TurnHdrBearerSecret1234567890",
        ] {
            assert!(!dumped.contains(secret), "leaked `{secret}` in {dumped}");
        }
    }
}
