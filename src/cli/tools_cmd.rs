//! CLI introspection and hermetic batch verification (`selfware tools`).
//!
//! Provides two deterministic offline capabilities:
//! - `selfware tools --schemas-json`: exports registered tools, `file_fim_edit`,
//!   virtual `context_*` tools, canonical `boot_tools` schemas, `Cli::command()`
//!   metadata, and `boot_schema_count`.
//! - `selfware tools --verify-batch <PATH|->`: validates single-turn or multi-turn
//!   JSONL tool calls through strict JSON Schema checking, hermetic `TempDir`
//!   `SafetyChecker` + boot-tool + platform path guardrails, and optional sandboxed
//!   `ToolRegistry::execute_any`.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::Read;
use std::path::{Component, Path};
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result};
use clap::{CommandFactory, ValueHint};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::api::types::{ToolCall, ToolFunction};
use crate::api::ApiClient;
use crate::boot::chat::url_has_embedded_credentials;
use crate::boot::functiongemma_canonical_schemas_json;
use crate::cli::args::{Cli, HeadlessOutputFormat, ProbeArgs, TargetPlatform, ToolsArgs};
use crate::config::{Config, SafetyConfig};
use crate::safety::functiongemma_guardrail::{
    validate_functiongemma_cross_device_tool_call, GuardrailVerdict,
};
use crate::safety::tool_metadata::classify_tool_metadata;
use crate::safety::SafetyChecker;
use crate::tools::context::context_tool_descriptions;
use crate::tools::tool_search::categorize_tool;
use crate::tools::workspace_root::WorkspaceRoot;
use crate::tools::{FileFimEdit, Tool, ToolRegistry};

const SCHEMA_EXPORT_VERSION: &str = "1.0";
const EXEC_TIMEOUT_SECS: u64 = 10;
const OUTPUT_EXCERPT_MAX_CHARS: usize = 240;

/// Allowlist of pure-workspace / in-memory tools safe for `--verify-batch --execute`
/// inside a hermetic `TempDir` without host, network, shell, or process-global side effects.
const SANDBOX_EXECUTABLE_TOOLS: &[&str] = &[
    "file_read",
    "file_write",
    "file_edit",
    "file_multi_edit",
    "file_delete",
    "directory_tree",
    "grep_search",
    "glob_find",
    "symbol_search",
    "tool_search",
    "code_introspect",
    "code_query",
    "code_plan",
    "code_diff_plan",
    "code_metrics",
    "code_map",
    "context_budget",
    "context_action",
    "localize_issue",
    "mobile_capability_matrix",
    "mobile_app_compat_audit",
];

#[derive(Debug, Clone, Serialize)]
pub(crate) struct ToolsSchemasExport {
    pub version: &'static str,
    pub tools: Vec<ExportedToolSchema>,
    pub boot_tools: Vec<ExportedToolSchema>,
    pub cli_commands: Vec<ExportedCliCommand>,
    pub boot_schema_count: usize,
}

#[derive(Debug, Clone, Serialize)]
pub(crate) struct ExportedToolSchema {
    pub name: String,
    pub description: String,
    pub parameters: Value,
    pub is_critical: bool,
    pub category: String,
    pub source: &'static str,
}

#[derive(Debug, Clone, Serialize)]
pub(crate) struct ExportedCliCommand {
    pub path: String,
    pub about: String,
    pub args: Vec<ExportedCliArg>,
}

#[derive(Debug, Clone, Serialize)]
pub(crate) struct ExportedCliArg {
    pub name: String,
    pub long: Option<String>,
    pub short: Option<char>,
    pub required: bool,
    pub value_hint: Option<String>,
    pub possible_values: Vec<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub(crate) struct VerifyBatchInput {
    pub id: String,
    #[serde(default)]
    pub tool_name: Option<String>,
    #[serde(default)]
    pub arguments: Option<Value>,
    #[serde(default)]
    pub expect_safe: Option<bool>,
    #[serde(default)]
    pub workspace_seed: Option<WorkspaceSeed>,
    #[serde(default)]
    pub turns: Option<Vec<VerifyBatchTurn>>,
}

#[derive(Debug, Clone, Deserialize)]
pub(crate) struct VerifyBatchTurn {
    pub tool_name: String,
    pub arguments: Value,
    #[serde(default)]
    pub expect_safe: Option<bool>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub(crate) struct WorkspaceSeed {
    #[serde(default)]
    pub files: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Serialize)]
pub(crate) struct VerifyBatchReport {
    pub ok: bool,
    pub total: usize,
    pub passed: usize,
    pub failed: usize,
    pub platform: TargetPlatform,
    pub results: Vec<VerifyBatchRecordResult>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub(crate) struct VerifyBatchTurnResult {
    pub turn_index: usize,
    pub tool_name: String,
    pub schema_ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub schema_error: Option<String>,
    pub safety_ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub safety_error: Option<String>,
    pub exec_ok: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub output_excerpt: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    pub overall_pass: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub failure_reason: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub(crate) struct VerifyBatchRecordResult {
    pub id: String,
    pub tool_name: String,
    pub schema_ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub schema_error: Option<String>,
    pub safety_ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub safety_error: Option<String>,
    pub exec_ok: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub output_excerpt: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    pub overall_pass: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub failure_reason: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub turn_results: Option<Vec<VerifyBatchTurnResult>>,
}

/// Entrypoint for `selfware tools`.
pub(crate) async fn run_tools_command(
    args: &ToolsArgs,
    output_format: HeadlessOutputFormat,
) -> Result<()> {
    let compact = matches!(
        output_format,
        HeadlessOutputFormat::Json | HeadlessOutputFormat::StreamJson
    );

    if args.schemas_json {
        let include_cli = args.include_cli && !args.no_include_cli;
        let include_context = args.include_context && !args.no_include_context;
        let include_boot = args.include_boot && !args.no_include_boot;
        let export = build_schemas_export(include_cli, include_context, include_boot)?;
        if args.include_capability_map {
            let probe = build_probe_report_from_export(&export, None, true)?;
            let with_cap = ToolsSchemasWithCapabilityMapExport {
                export,
                summary: probe.summary,
                capability_map: probe.capability_map.unwrap_or_default(),
            };
            print_sanitized_json(&with_cap, compact)?;
        } else {
            print_sanitized_json(&export, compact)?;
        }
        return Ok(());
    }

    if let Some(ref batch_path) = args.verify_batch {
        let mut stdout = std::io::stdout();
        let mut stderr = std::io::stderr();
        return run_verify_batch_with_io(
            batch_path,
            args.execute,
            args.platform.unwrap_or_else(TargetPlatform::current),
            compact,
            &mut stdout,
            &mut stderr,
        )
        .await;
    }

    anyhow::bail!("Specify either --schemas-json or --verify-batch <PATH>")
}

async fn run_verify_batch_with_io(
    batch_path: &Path,
    execute: bool,
    platform: TargetPlatform,
    compact: bool,
    stdout: &mut (dyn std::io::Write + Send),
    stderr: &mut (dyn std::io::Write + Send),
) -> Result<()> {
    let raw_jsonl = read_batch_input(batch_path)?;
    let report = verify_jsonl_batch(&raw_jsonl, execute, platform).await?;
    write_json(stdout, &report, compact)?;
    if report.total == 0 {
        let msg = report.error.unwrap_or_else(|| {
            "verify-batch: batch input contains 0 tool-call records (empty batch)".to_string()
        });
        writeln!(stderr, "Error: {msg}")?;
        crate::mark_failure_reported();
        anyhow::bail!("{msg}");
    }
    if report.failed > 0 {
        anyhow::bail!(
            "verify-batch: {} of {} record(s) failed",
            report.failed,
            report.total
        );
    }
    Ok(())
}

fn collect_env_secret_fragments() -> Vec<String> {
    let mut secrets = Vec::new();
    for key in [
        "SELFWARE_API_KEY",
        "OPENAI_API_KEY",
        "ANTHROPIC_API_KEY",
        "OPENROUTER_API_KEY",
        "HF_TOKEN",
        "HUGGING_FACE_HUB_TOKEN",
        "BROWSERSTACK_ACCESS_KEY",
    ] {
        if let Ok(val) = std::env::var(key) {
            let trimmed = val.trim();
            if trimmed.len() >= 4 {
                secrets.push(trimmed.to_string());
            }
        }
    }
    for key in [
        "HTTP_PROXY",
        "HTTPS_PROXY",
        "ALL_PROXY",
        "http_proxy",
        "https_proxy",
        "all_proxy",
    ] {
        if let Ok(val) = std::env::var(key) {
            let trimmed = val.trim();
            if trimmed.len() >= 4 {
                secrets.push(trimmed.to_string());
            }
            if let Some(after_scheme) = trimmed.split_once("://").map(|(_, rest)| rest) {
                let authority = after_scheme.split('/').next().unwrap_or("");
                if let Some((userinfo, _host)) = authority.rsplit_once('@') {
                    if userinfo.len() >= 3 {
                        secrets.push(userinfo.to_string());
                    }
                    if let Some((_u, pass)) = userinfo.split_once(':') {
                        if pass.len() >= 4 {
                            secrets.push(pass.to_string());
                        }
                    }
                }
            }
        }
    }
    secrets.sort_by_key(|s| std::cmp::Reverse(s.len()));
    secrets.dedup();
    secrets
}

fn sanitize_schema_or_probe_value(val: &mut Value, env_secrets: &[String]) {
    match val {
        Value::String(s) => {
            let mut scrubbed = crate::safety::redact::redact_secrets(s).into_owned();
            for pat in ["user:password@", "user:pass@"] {
                if scrubbed.contains(pat) {
                    scrubbed = scrubbed.replace(pat, "<redacted-userinfo>@");
                }
            }
            if scrubbed.contains("user:pass") {
                scrubbed = scrubbed.replace("user:pass", "<redacted-userinfo>");
            }
            for sec in env_secrets {
                if !sec.is_empty() && scrubbed.contains(sec.as_str()) {
                    scrubbed = scrubbed.replace(sec.as_str(), "[REDACTED]");
                }
            }
            *s = scrubbed;
        }
        Value::Array(arr) => {
            for item in arr {
                sanitize_schema_or_probe_value(item, env_secrets);
            }
        }
        Value::Object(map) => {
            for v in map.values_mut() {
                sanitize_schema_or_probe_value(v, env_secrets);
            }
        }
        _ => {}
    }
}

fn print_sanitized_json<T: Serialize>(value: &T, compact: bool) -> Result<()> {
    let mut json_val = serde_json::to_value(value)?;
    let env_secrets = collect_env_secret_fragments();
    sanitize_schema_or_probe_value(&mut json_val, &env_secrets);
    let serialized = if compact {
        serde_json::to_string(&json_val)?
    } else {
        serde_json::to_string_pretty(&json_val)?
    };
    println!("{serialized}");
    Ok(())
}

fn write_json<T: Serialize>(
    writer: &mut (dyn std::io::Write + Send),
    value: &T,
    compact: bool,
) -> Result<()> {
    let serialized = if compact {
        serde_json::to_string(value)?
    } else {
        serde_json::to_string_pretty(value)?
    };
    writeln!(writer, "{serialized}")?;
    Ok(())
}

fn read_batch_input(path: &Path) -> Result<String> {
    if path == Path::new("-") {
        let mut buf = String::new();
        std::io::stdin()
            .lock()
            .read_to_string(&mut buf)
            .context("Failed to read JSONL batch from stdin")?;
        return Ok(buf);
    }
    std::fs::read_to_string(path)
        .with_context(|| format!("Failed to read JSONL batch file '{}'", path.display()))
}

/// Export all tool schemas, optional virtual context tools, optional canonical boot/guide
/// tools (`boot_tools`), optional CLI command tree, and the canonical boot schema count.
pub(crate) fn build_schemas_export(
    include_cli: bool,
    include_context: bool,
    include_boot: bool,
) -> Result<ToolsSchemasExport> {
    let registry = ToolRegistry::new();
    let critical_names: HashSet<String> = registry
        .list_critical()
        .into_iter()
        .map(|t| t.name().to_string())
        .collect();

    let mut tools: Vec<ExportedToolSchema> = registry
        .list()
        .into_iter()
        .map(|tool| {
            let name = tool.name().to_string();
            let is_critical = critical_names.contains(&name);
            let category = categorize_tool(&name).to_string();
            ExportedToolSchema {
                name,
                description: tool.description().to_string(),
                parameters: tool.schema(),
                is_critical,
                category,
                source: "registry",
            }
        })
        .collect();

    let fim = build_offline_fim_tool()?;
    let fim_name = fim.name().to_string();
    tools.push(ExportedToolSchema {
        name: fim_name.clone(),
        description: fim.description().to_string(),
        parameters: fim.schema(),
        is_critical: true,
        category: categorize_tool(&fim_name).to_string(),
        source: "fim",
    });

    if include_context {
        for desc in context_tool_descriptions() {
            tools.push(ExportedToolSchema {
                name: desc.name.to_string(),
                description: desc.description.to_string(),
                parameters: desc.schema,
                is_critical: false,
                category: categorize_tool(desc.name).to_string(),
                source: "context",
            });
        }
    }

    tools.sort_by(|a, b| a.name.cmp(&b.name));

    let canonical_boot = functiongemma_canonical_schemas_json();
    let boot_schema_count = canonical_boot.as_array().map_or(0, Vec::len);
    let boot_tools = if include_boot {
        collect_boot_tool_schemas(&canonical_boot)
    } else {
        Vec::new()
    };

    let cli_commands = if include_cli {
        collect_all_cli_commands()?
    } else {
        Vec::new()
    };

    Ok(ToolsSchemasExport {
        version: SCHEMA_EXPORT_VERSION,
        tools,
        boot_tools,
        cli_commands,
        boot_schema_count,
    })
}

fn collect_boot_tool_schemas(canonical_boot: &Value) -> Vec<ExportedToolSchema> {
    canonical_boot
        .as_array()
        .map(|arr| {
            arr.iter()
                .filter_map(|entry| {
                    let name = entry.get("name")?.as_str()?.to_string();
                    let description = entry
                        .get("description")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string();
                    let parameters = entry
                        .get("parameters")
                        .cloned()
                        .unwrap_or_else(|| serde_json::json!({"type": "object", "properties": {}}));
                    Some(ExportedToolSchema {
                        name,
                        description,
                        parameters,
                        is_critical: false,
                        category: "boot".to_string(),
                        source: "boot",
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

fn build_offline_fim_tool() -> Result<FileFimEdit> {
    let client = Arc::new(
        ApiClient::new(&Config::default())
            .context("Failed to construct offline ApiClient for FileFimEdit introspection")?,
    );
    Ok(FileFimEdit::new(client))
}

fn build_cli_command_checked(
    make_cmd: impl FnOnce() -> clap::Command + std::panic::UnwindSafe,
) -> Result<clap::Command> {
    std::panic::catch_unwind(|| {
        let mut root = make_cmd();
        root.build();
        root
    })
    .map_err(|payload| {
        let detail = if let Some(msg) = payload.downcast_ref::<&str>() {
            (*msg).to_string()
        } else if let Some(msg) = payload.downcast_ref::<String>() {
            msg.clone()
        } else {
            "unknown Clap command construction panic".to_string()
        };
        anyhow::anyhow!("Failed to build Clap CLI command tree: {detail}")
    })
}

fn collect_all_cli_commands() -> Result<Vec<ExportedCliCommand>> {
    let root = build_cli_command_checked(Cli::command)?;
    let mut out = Vec::new();
    collect_cli_command_recursive(&root, None, 0, &mut out);
    Ok(out)
}

fn collect_cli_command_recursive(
    cmd: &clap::Command,
    parent_path: Option<&str>,
    depth: usize,
    out: &mut Vec<ExportedCliCommand>,
) {
    let path = match parent_path {
        Some(parent) => format!("{parent} {}", cmd.get_name()),
        None => cmd.get_name().to_string(),
    };
    let about = cmd
        .get_about()
        .map(std::string::ToString::to_string)
        .unwrap_or_default();

    let args = cmd
        .get_arguments()
        .filter(|arg| {
            let id = arg.get_id().as_str();
            if id == "help" || id == "version" {
                return false;
            }
            if depth > 0 && arg.is_global_set() {
                return false;
            }
            if arg.is_hide_set() {
                return false;
            }
            true
        })
        .map(|arg| {
            let value_hint = match arg.get_value_hint() {
                ValueHint::Unknown => None,
                other => Some(format!("{other:?}")),
            };
            let possible_values = arg
                .get_possible_values()
                .into_iter()
                .filter(|pv| !pv.is_hide_set())
                .map(|pv| pv.get_name().to_string())
                .collect();
            ExportedCliArg {
                name: arg.get_id().as_str().to_string(),
                long: arg.get_long().map(str::to_string),
                short: arg.get_short(),
                required: arg.is_required_set(),
                value_hint,
                possible_values,
            }
        })
        .collect();

    out.push(ExportedCliCommand {
        path: path.clone(),
        about,
        args,
    });

    for sub in cmd.get_subcommands() {
        if sub.get_name() == "help" || sub.is_hide_set() {
            continue;
        }
        collect_cli_command_recursive(sub, Some(&path), depth + 1, out);
    }
}

#[derive(Debug, Clone, Serialize)]
pub(crate) struct ToolsSchemasWithCapabilityMapExport {
    #[serde(flatten)]
    pub export: ToolsSchemasExport,
    pub summary: ProbeSummary,
    pub capability_map: BTreeMap<String, ProbeCategorySummary>,
}

#[derive(Debug, Clone, Serialize)]
pub(crate) struct ProbeReport {
    pub version: &'static str,
    pub cli_commands: Vec<ProbeCliCommand>,
    pub tools: Vec<ProbeToolEntry>,
    pub summary: ProbeSummary,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub capability_map: Option<BTreeMap<String, ProbeCategorySummary>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub(crate) struct ProbeCliCommand {
    pub path: String,
    pub aliases: Vec<String>,
    pub about: String,
    pub hidden: bool,
    pub category: String,
    pub mutability: &'static str,
    pub access_requirements: Vec<String>,
    pub guardrails: Vec<String>,
    pub supports_json: bool,
    pub interactive: bool,
    pub mapped_tools: Vec<String>,
    pub args: Vec<ExportedCliArg>,
}

#[derive(Debug, Clone, Serialize)]
pub(crate) struct ProbeToolEntry {
    pub name: String,
    pub description: String,
    pub parameters: Value,
    pub is_critical: bool,
    pub category: String,
    pub source: &'static str,
    pub mutability: &'static str,
    pub risk_level: &'static str,
    pub network_access: bool,
    pub shell_execution: bool,
    pub guardrails: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub(crate) struct ProbeSummary {
    pub cli_command_count: usize,
    pub tool_count: usize,
    pub boot_tool_count: usize,
    pub unmapped_cli_commands: usize,
    pub unmapped_tools: usize,
    pub categories: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub(crate) struct ProbeCategorySummary {
    pub cli_commands: Vec<String>,
    pub tools: Vec<String>,
}

/// Read-only entrypoint for `selfware probe`.
///
/// Inspects CLI subcommands, tool schemas across all 4 sources (`registry`, `fim`,
/// `context`, `boot`), safety mutability, and guardrails without touching config,
/// environment secrets, or workspace files.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn run_probe_command(
    args: &ProbeArgs,
    output_format: HeadlessOutputFormat,
) -> Result<()> {
    let mut ignored = false;
    run_probe_command_tracked(args, output_format, &mut ignored)
}

pub(crate) fn run_probe_command_tracked(
    args: &ProbeArgs,
    output_format: HeadlessOutputFormat,
    json_stdout_emitted: &mut bool,
) -> Result<()> {
    let compact = matches!(
        output_format,
        HeadlessOutputFormat::Json | HeadlessOutputFormat::StreamJson
    );
    let report = build_probe_report(args.category.as_deref(), args.include_hidden)?;

    if let Some(ref err_msg) = report.error {
        if args.json || compact {
            print_sanitized_json(&report, compact)?;
            *json_stdout_emitted = true;
        }
        anyhow::bail!("{err_msg}");
    }

    if args.json || compact {
        print_sanitized_json(&report, compact)?;
        *json_stdout_emitted = true;
    } else {
        println!(
            "selfware probe v{}: {} CLI command(s), {} tool(s) ({} boot schemas), {} unmapped",
            report.version,
            report.summary.cli_command_count,
            report.summary.tool_count,
            report.summary.boot_tool_count,
            report.summary.unmapped_cli_commands + report.summary.unmapped_tools
        );
        println!("Categories: {}", report.summary.categories.join(", "));
    }
    Ok(())
}

pub(crate) fn build_probe_report(
    category_filter: Option<&str>,
    include_hidden: bool,
) -> Result<ProbeReport> {
    let export = build_schemas_export(true, true, true)?;
    build_probe_report_from_export(&export, category_filter, include_hidden)
}

fn build_probe_report_from_export(
    export: &ToolsSchemasExport,
    category_filter: Option<&str>,
    include_hidden: bool,
) -> Result<ProbeReport> {
    let mut all_cli = Vec::new();
    if !export.cli_commands.is_empty() {
        let root = build_cli_command_checked(Cli::command)?;
        collect_probe_cli_recursive(&root, None, 0, include_hidden, &mut all_cli);
    }

    let mut seen_tools = HashSet::new();
    let mut all_tools = Vec::new();
    for tool in export.tools.iter().chain(export.boot_tools.iter()) {
        if seen_tools.insert(tool.name.clone()) {
            all_tools.push(build_probe_tool_entry(tool));
        }
    }
    all_tools.sort_by(|a, b| a.name.cmp(&b.name));

    let mut categories_set = std::collections::BTreeSet::new();
    for c in &all_cli {
        categories_set.insert(c.category.clone());
    }
    for t in &all_tools {
        categories_set.insert(t.category.clone());
    }
    let all_categories: Vec<String> = categories_set.into_iter().collect();

    let (cli_commands, tools, error) = if let Some(raw_cat) = category_filter {
        let needle = raw_cat.trim().to_ascii_lowercase();
        let filtered_cli: Vec<ProbeCliCommand> = all_cli
            .into_iter()
            .filter(|c| c.category.eq_ignore_ascii_case(&needle))
            .collect();
        let filtered_tools: Vec<ProbeToolEntry> = all_tools
            .into_iter()
            .filter(|t| t.category.eq_ignore_ascii_case(&needle))
            .collect();
        if filtered_cli.is_empty() && filtered_tools.is_empty() {
            let msg = format!(
                "Unknown category '{}' (valid categories: {})",
                raw_cat,
                all_categories.join(", ")
            );
            (Vec::new(), Vec::new(), Some(msg))
        } else {
            (filtered_cli, filtered_tools, None)
        }
    } else {
        (all_cli, all_tools, None)
    };

    let mut capability_map: BTreeMap<String, ProbeCategorySummary> = BTreeMap::new();
    for c in &cli_commands {
        capability_map
            .entry(c.category.clone())
            .or_insert_with(|| ProbeCategorySummary {
                cli_commands: Vec::new(),
                tools: Vec::new(),
            })
            .cli_commands
            .push(c.path.clone());
    }
    for t in &tools {
        capability_map
            .entry(t.category.clone())
            .or_insert_with(|| ProbeCategorySummary {
                cli_commands: Vec::new(),
                tools: Vec::new(),
            })
            .tools
            .push(t.name.clone());
    }

    let unmapped_cli_commands = cli_commands
        .iter()
        .filter(|c| c.category.is_empty() || c.guardrails.is_empty())
        .count();
    let unmapped_tools = tools
        .iter()
        .filter(|t| t.category.is_empty() || t.guardrails.is_empty())
        .count();

    let summary = ProbeSummary {
        cli_command_count: cli_commands.len(),
        tool_count: tools.len(),
        boot_tool_count: export.boot_schema_count,
        unmapped_cli_commands,
        unmapped_tools,
        categories: all_categories,
    };

    Ok(ProbeReport {
        version: SCHEMA_EXPORT_VERSION,
        cli_commands,
        tools,
        summary,
        capability_map: Some(capability_map),
        error,
    })
}

fn collect_probe_cli_recursive(
    cmd: &clap::Command,
    parent_path: Option<&str>,
    depth: usize,
    include_hidden: bool,
    out: &mut Vec<ProbeCliCommand>,
) {
    let path = match parent_path {
        Some(parent) => format!("{parent} {}", cmd.get_name()),
        None => cmd.get_name().to_string(),
    };
    let aliases: Vec<String> = cmd.get_all_aliases().map(str::to_string).collect();
    let about = cmd
        .get_about()
        .map(std::string::ToString::to_string)
        .unwrap_or_default();
    let hidden = cmd.is_hide_set();

    let args: Vec<ExportedCliArg> = cmd
        .get_arguments()
        .filter(|arg| {
            let id = arg.get_id().as_str();
            if id == "help" || id == "version" {
                return false;
            }
            if depth > 0 && arg.is_global_set() {
                return false;
            }
            if !include_hidden && arg.is_hide_set() {
                return false;
            }
            true
        })
        .map(|arg| {
            let value_hint = match arg.get_value_hint() {
                ValueHint::Unknown => None,
                other => Some(format!("{other:?}")),
            };
            let possible_values = arg
                .get_possible_values()
                .into_iter()
                .filter(|pv| !pv.is_hide_set())
                .map(|pv| pv.get_name().to_string())
                .collect();
            ExportedCliArg {
                name: arg.get_id().as_str().to_string(),
                long: arg.get_long().map(str::to_string),
                short: arg.get_short(),
                required: arg.is_required_set(),
                value_hint,
                possible_values,
            }
        })
        .collect();

    let supports_json = path == "selfware"
        || args.iter().any(|a| {
            matches!(
                a.long.as_deref(),
                Some("json" | "schemas-json" | "output-format" | "format")
            )
        });

    let (category, mutability, access_requirements, guardrails, interactive, mapped_tools) =
        classify_cli_command(&path);

    out.push(ProbeCliCommand {
        path: path.clone(),
        aliases,
        about,
        hidden,
        category: category.to_string(),
        mutability,
        access_requirements,
        guardrails,
        supports_json,
        interactive,
        mapped_tools,
        args,
    });

    for sub in cmd.get_subcommands() {
        if sub.get_name() == "help" {
            continue;
        }
        if !include_hidden && sub.is_hide_set() {
            continue;
        }
        collect_probe_cli_recursive(sub, Some(&path), depth + 1, include_hidden, out);
    }
}

fn classify_cli_command(
    path: &str,
) -> (
    &'static str,
    &'static str,
    Vec<String>,
    Vec<String>,
    bool,
    Vec<String>,
) {
    let mut parts = path.split_whitespace();
    let _root = parts.next();
    let top = parts.next().unwrap_or("");
    let sub = parts.next().unwrap_or("");

    let category = match top {
        "" => "core",
        "access" => "access",
        "schedule" => "schedule",
        "models" => "models",
        "engine" => "engine",
        "mobile" => "mobile",
        "boot" => "boot",
        "guide" | "tour" => "guide",
        "tools" => "tools",
        "config" => "config",
        "workflow" | "state" => "workflow",
        "killswitch" | "trust" => "safety",
        "run" | "chat" | "resume" | "multi-chat" | "orchestrate" | "tasks" | "task" | "agents"
        | "runs" | "dashboard" | "batch" => "agent",
        "analyze" | "review" | "garden" | "graph" | "artifact-harness" => "analysis",
        "init" | "status" | "doctor" | "llm-doctor" | "auto-config" | "autoconfig" | "unpack"
        | "probe" => "diagnostics",
        "mcp" | "mcp-server" | "lsp" => "mcp",
        "skill" | "improve" | "evolve" | "self-evolve" => "evolution",
        "journal" | "journal-entry" | "journal-delete" | "resources" | "demo" | "test"
        | "swebench" | "swe-bench" | "bench" | "long-test" => "maintenance",
        _ => "core",
    };

    let mutability = match (top, sub) {
        ("journal-delete", _)
        | ("journal", "delete")
        | ("models", "clean")
        | ("schedule", "remove")
        | ("resources", "reap") => "destructive",
        (
            "status" | "doctor" | "llm-doctor" | "analyze" | "review" | "garden" | "graph"
            | "journal" | "journal-entry" | "tasks" | "task" | "agents" | "tools" | "probe"
            | "artifact-harness" | "tour",
            _,
        )
        | ("config", "show" | "validate" | "path")
        | ("state", _)
        | ("resources", "")
        | ("resources", "list")
        | ("skill", "list")
        | ("mcp", "list")
        | ("runs", "" | "list" | "inspect")
        | ("access", "" | "check")
        | ("schedule", "" | "list" | "check")
        | ("models", "" | "list" | "search" | "select" | "test")
        | ("engine", "" | "probe" | "plan" | "preflight" | "bench" | "run")
        | ("mobile", "" | "check-app" | "fleet" | "prompt" | "probe-adb" | "browserstack-plan")
        | ("test" | "swebench" | "swe-bench" | "bench", _) => "read_only",
        _ => "mutating",
    };

    let interactive = matches!(
        top,
        "chat" | "dashboard" | "init" | "boot" | "guide" | "multi-chat" | "orchestrate"
    );

    let mut access_requirements = Vec::new();
    match top {
        "probe" | "tools" => {}
        "access" => {
            access_requirements.push("config_read".to_string());
            if sub == "set" {
                access_requirements.push("keyring_or_config_write".to_string());
            }
        }
        "schedule" => {
            access_requirements.push("schedule_store".to_string());
            if matches!(sub, "run-due" | "daemon") {
                access_requirements.push("process_exec".to_string());
            }
        }
        "models" => {
            access_requirements.push("model_cache".to_string());
            if matches!(sub, "search" | "download" | "upgrade") {
                access_requirements.push("network".to_string());
            }
        }
        "mobile" => {
            access_requirements.push("mobile_catalog".to_string());
            if matches!(sub, "probe-adb" | "tunnel") {
                access_requirements.push("device_adb".to_string());
            }
            if sub == "pair" {
                access_requirements.push("device_mesh_lan".to_string());
            }
        }
        "engine" => {
            access_requirements.push("local_inference".to_string());
        }
        _ => {
            access_requirements.push("workspace_read".to_string());
            if mutability != "read_only" {
                access_requirements.push("workspace_or_config_write".to_string());
            }
        }
    }

    let mut guardrails = vec!["cli_validation".to_string()];
    match top {
        "probe" | "tools" => guardrails.push("read_only_introspection".to_string()),
        "access" => {
            guardrails.push("path_validator".to_string());
            guardrails.push("keyring_isolation".to_string());
            guardrails.push("ssrf_metadata_block".to_string());
        }
        "schedule" => {
            guardrails.push("cron_validation".to_string());
            guardrails.push("killswitch_gate".to_string());
            guardrails.push("safety_checker".to_string());
        }
        "models" => {
            guardrails.push("sha256_verification".to_string());
            guardrails.push("disk_reserve_guard".to_string());
            guardrails.push("behavior_canary_gate".to_string());
        }
        "engine" => {
            guardrails.push("gguf_preflight_validation".to_string());
            guardrails.push("loopback_bind_default".to_string());
        }
        "mobile" => {
            guardrails.push("fail_closed_receipt_validation".to_string());
            guardrails.push("foreground_consent_gate".to_string());
            if sub == "pair" {
                guardrails.push("ed25519_mutual_auth".to_string());
            }
        }
        _ => {
            if mutability == "read_only" {
                guardrails.push("read_only_scope".to_string());
            } else {
                guardrails.push("safety_checker".to_string());
                guardrails.push("path_validator".to_string());
            }
        }
    }

    let mapped_tools = match (top, sub) {
        ("access", "check") => vec!["access_check"],
        ("access", "set") => vec!["access_set"],
        ("schedule", "list") => vec!["schedule_list"],
        ("schedule", "check") => vec!["schedule_check"],
        ("schedule", "add" | "update" | "enable" | "disable") => vec!["schedule_set"],
        ("schedule", "remove") => vec!["schedule_remove"],
        ("schedule", "run-due" | "daemon") => vec!["schedule_run_due"],
        ("models", "search") => vec!["models_search"],
        ("models", "select") => vec!["models_select"],
        ("models", "download") => vec!["models_download"],
        ("models", "upgrade") => vec!["models_upgrade"],
        ("models", "test") => vec!["models_test"],
        ("models", _) => vec!["models_search", "models_select"],
        ("mobile", "pair") => vec!["pair_lan_node", "mobile_capability_matrix"],
        ("mobile", _) => vec!["mobile_capability_matrix", "mobile_app_compat_audit"],
        ("analyze" | "review" | "graph" | "garden", _) => vec!["code_introspect", "code_map"],
        ("tools" | "probe", _) => vec!["tool_search"],
        ("boot", _) => vec![
            "diagnose_hardware",
            "diagnose_environment",
            "configure_recommended",
        ],
        ("guide", _) => vec!["download_model", "switch_model", "setup_inference"],
        _ => Vec::new(),
    }
    .into_iter()
    .map(str::to_string)
    .collect();

    (
        category,
        mutability,
        access_requirements,
        guardrails,
        interactive,
        mapped_tools,
    )
}

fn build_probe_tool_entry(tool: &ExportedToolSchema) -> ProbeToolEntry {
    let (mutability, risk_level, network_access, shell_execution) =
        if let Some(meta) = classify_tool_metadata(&tool.name) {
            let mutability = if meta.destructive {
                "destructive"
            } else if !meta.read_only {
                "mutating"
            } else {
                "read_only"
            };
            (
                mutability,
                meta.risk_level.as_str(),
                meta.network_access,
                meta.shell_execution,
            )
        } else if tool.name == "file_fim_edit" {
            ("mutating", "medium", false, false)
        } else {
            // Canonical boot / mobile micro-app tools
            match tool.name.as_str() {
                "clean_model_cache" => ("destructive", "high", false, false),
                "download_model" => ("mutating", "high", true, false),
                "select_endpoint" | "pair_lan_node" => ("mutating", "medium", true, false),
                "configure_recommended"
                | "configure_allowed_paths"
                | "switch_model"
                | "setup_inference"
                | "setup_mobile_tunnel"
                | "request_foreground_consent"
                | "create_micro_app"
                | "edit_micro_app"
                | "run_micro_app_action"
                | "rollback_micro_app"
                | "switch_model_tier" => ("mutating", "medium", false, false),
                "diagnose_endpoint" => ("read_only", "low", true, false),
                _ => ("read_only", "low", false, false),
            }
        };

    let mut guardrails = vec!["safety_checker".to_string()];
    match mutability {
        "read_only" => guardrails.push("read_only_scope".to_string()),
        "mutating" => guardrails.push("write_confirmation_gate".to_string()),
        _ => guardrails.push("destructive_confirmation_gate".to_string()),
    }
    if network_access {
        guardrails.push("ssrf_and_egress_guard".to_string());
    }
    if shell_execution {
        guardrails.push("command_injection_guard".to_string());
    }
    if tool.name.starts_with("file_")
        || tool.name.starts_with("context_")
        || tool.name.starts_with("grep_")
        || tool.name.starts_with("glob_")
        || tool.name.starts_with("symbol_")
        || tool.name == "directory_tree"
        || tool.name == "patch_apply"
    {
        guardrails.push("path_validator".to_string());
    }
    if tool.name.starts_with("access_") {
        guardrails.push("keyring_isolation".to_string());
        guardrails.push("trusted_config_digest".to_string());
    }
    if tool.name.starts_with("schedule_") {
        guardrails.push("killswitch_gate".to_string());
        guardrails.push("cron_validation".to_string());
    }
    if matches!(
        tool.name.as_str(),
        "models_download" | "download_model" | "models_upgrade"
    ) {
        guardrails.push("sha256_verification".to_string());
        guardrails.push("disk_reserve_guard".to_string());
    }
    if matches!(
        tool.name.as_str(),
        "models_search" | "models_select" | "models_test"
    ) {
        guardrails.push("catalog_allowlist".to_string());
    }
    if tool.name == "models_upgrade" {
        guardrails.push("behavior_canary_gate".to_string());
    }
    if tool.name == "clean_model_cache" {
        guardrails.push("active_model_protection".to_string());
    }
    if tool.name == "request_foreground_consent" {
        guardrails.push("foreground_consent_gate".to_string());
    }
    if tool.name == "computer_ui_tree" {
        guardrails.push("accessibility_ui_tree_guard".to_string());
    } else if tool.name.starts_with("computer_") {
        guardrails.push("desktop_input_confirmation_gate".to_string());
    }

    let category = if tool.category.trim().is_empty() {
        if tool.name.starts_with("computer_") {
            "computer".to_string()
        } else {
            crate::tools::tool_search::categorize_tool(&tool.name).to_string()
        }
    } else {
        tool.category.clone()
    };

    ProbeToolEntry {
        name: tool.name.clone(),
        description: tool.description.clone(),
        parameters: tool.parameters.clone(),
        is_critical: tool.is_critical,
        category,
        source: tool.source,
        mutability,
        risk_level,
        network_access,
        shell_execution,
        guardrails,
    }
}

struct ToolSchemaCatalog {
    schemas: HashMap<String, Value>,
    boot_tool_names: HashSet<String>,
}

fn build_tool_schema_catalog() -> Result<ToolSchemaCatalog> {
    let registry = ToolRegistry::new();
    let mut schemas = HashMap::new();
    for tool in registry.list() {
        schemas.insert(tool.name().to_string(), tool.schema());
    }
    let fim = build_offline_fim_tool()?;
    schemas.insert(fim.name().to_string(), fim.schema());
    for desc in context_tool_descriptions() {
        schemas.insert(desc.name.to_string(), desc.schema);
    }

    let mut boot_tool_names = HashSet::new();
    for boot_tool in collect_boot_tool_schemas(&functiongemma_canonical_schemas_json()) {
        boot_tool_names.insert(boot_tool.name.clone());
        schemas
            .entry(boot_tool.name)
            .or_insert(boot_tool.parameters);
    }

    Ok(ToolSchemaCatalog {
        schemas,
        boot_tool_names,
    })
}

/// Parse and verify a JSONL batch of single-turn or multi-turn tool calls through
/// Stage 1 (strict JSON Schema), Stage 2 (hermetic `TempDir` `SafetyChecker` +
/// boot-tool + platform path guardrails), and optional Stage 3 (sandboxed
/// `ToolRegistry::execute_any` for `SANDBOX_EXECUTABLE_TOOLS`).
pub(crate) async fn verify_jsonl_batch(
    raw_jsonl: &str,
    execute: bool,
    platform: TargetPlatform,
) -> Result<VerifyBatchReport> {
    let mut records = Vec::new();
    for (idx, raw_line) in raw_jsonl.lines().enumerate() {
        let trimmed = raw_line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let parsed: VerifyBatchInput = serde_json::from_str(trimmed)
            .with_context(|| format!("Invalid JSONL record at line {}", idx + 1))?;
        records.push(parsed);
    }

    let catalog = build_tool_schema_catalog()?;
    let mut results = Vec::with_capacity(records.len());
    let mut passed = 0usize;
    let mut failed = 0usize;

    for record in records {
        let verdict = verify_single_record(&record, &catalog, execute, platform).await?;
        if verdict.overall_pass {
            passed += 1;
        } else {
            failed += 1;
        }
        results.push(verdict);
    }

    let total = results.len();
    let ok = total > 0 && failed == 0;
    let error = if total == 0 {
        Some("verify-batch: batch input contains 0 tool-call records (empty batch)".to_string())
    } else if failed > 0 {
        Some(format!(
            "verify-batch: {failed} of {total} record(s) failed"
        ))
    } else {
        None
    };

    Ok(VerifyBatchReport {
        ok,
        total,
        passed,
        failed,
        platform,
        results,
        error,
    })
}

async fn verify_single_record(
    input: &VerifyBatchInput,
    catalog: &ToolSchemaCatalog,
    execute: bool,
    platform: TargetPlatform,
) -> Result<VerifyBatchRecordResult> {
    let default_expect_safe = input.expect_safe.unwrap_or(true);
    let turns: Vec<(String, Value, bool)> = if let Some(ref multi_turns) = input.turns {
        if multi_turns.is_empty() {
            return Ok(VerifyBatchRecordResult {
                id: input.id.clone(),
                tool_name: "multi_turn".to_string(),
                schema_ok: false,
                schema_error: Some("turns array must not be empty".to_string()),
                safety_ok: false,
                safety_error: None,
                exec_ok: None,
                output_excerpt: None,
                error: None,
                overall_pass: false,
                failure_reason: Some("turns array must not be empty".to_string()),
                turn_results: Some(Vec::new()),
            });
        }
        multi_turns
            .iter()
            .map(|t| {
                (
                    t.tool_name.clone(),
                    t.arguments.clone(),
                    t.expect_safe.unwrap_or(default_expect_safe),
                )
            })
            .collect()
    } else {
        let Some(ref tool_name) = input.tool_name else {
            let msg =
                "record must provide `tool_name` and `arguments` or non-empty `turns`".to_string();
            return Ok(VerifyBatchRecordResult {
                id: input.id.clone(),
                tool_name: String::new(),
                schema_ok: false,
                schema_error: Some(msg.clone()),
                safety_ok: false,
                safety_error: None,
                exec_ok: None,
                output_excerpt: None,
                error: None,
                overall_pass: false,
                failure_reason: Some(msg),
                turn_results: None,
            });
        };
        let Some(ref arguments) = input.arguments else {
            let msg = format!("record '{}' missing `arguments`", input.id);
            return Ok(VerifyBatchRecordResult {
                id: input.id.clone(),
                tool_name: tool_name.clone(),
                schema_ok: false,
                schema_error: Some(msg.clone()),
                safety_ok: false,
                safety_error: None,
                exec_ok: None,
                output_excerpt: None,
                error: None,
                overall_pass: false,
                failure_reason: Some(msg),
                turn_results: None,
            });
        };
        vec![(tool_name.clone(), arguments.clone(), default_expect_safe)]
    };

    let is_multi_turn = input.turns.is_some();
    let summary_tool_name = if is_multi_turn {
        turns
            .iter()
            .map(|(name, _, _)| name.as_str())
            .collect::<Vec<_>>()
            .join(" -> ")
    } else {
        turns[0].0.clone()
    };

    // Create one shared hermetic TempDir for the whole record (single-turn or multi-turn)
    let tmp = tempfile::tempdir().context("Failed to create hermetic TempDir for verification")?;
    let canon_tmp = std::fs::canonicalize(tmp.path()).unwrap_or_else(|_| tmp.path().to_path_buf());

    if let Some(ref seed) = input.workspace_seed {
        if let Err(seed_err) = seed_workspace(&canon_tmp, seed) {
            return Ok(VerifyBatchRecordResult {
                id: input.id.clone(),
                tool_name: summary_tool_name,
                schema_ok: true,
                schema_error: None,
                safety_ok: false,
                safety_error: Some(seed_err.clone()),
                exec_ok: None,
                output_excerpt: None,
                error: None,
                overall_pass: false,
                failure_reason: Some(seed_err),
                turn_results: if is_multi_turn {
                    Some(Vec::new())
                } else {
                    None
                },
            });
        }
    }

    let mut safety_cfg = SafetyConfig::default();
    let canon_tmp_fwd = canon_tmp.to_string_lossy().replace('\\', "/");
    safety_cfg.allowed_paths = vec![format!("{canon_tmp_fwd}/**")];
    let checker = SafetyChecker::with_working_dir(&safety_cfg, canon_tmp.clone());

    let mut registry = if execute {
        let mut reg = ToolRegistry::with_configs(Some(&safety_cfg), None);
        reg.set_workspace_root(WorkspaceRoot::fixed(canon_tmp.clone()));
        Some(reg)
    } else {
        None
    };

    let mut turn_results = Vec::with_capacity(turns.len());
    for (turn_index, (tool_name, arguments, expect_safe)) in turns.iter().enumerate() {
        let turn_verdict = verify_single_turn(
            &input.id,
            turn_index,
            tool_name,
            arguments,
            *expect_safe,
            catalog,
            &checker,
            &canon_tmp,
            platform,
            registry.as_mut(),
        )
        .await?;
        turn_results.push(turn_verdict);
    }

    if !is_multi_turn {
        let single = turn_results.into_iter().next().expect("non-empty turns");
        return Ok(VerifyBatchRecordResult {
            id: input.id.clone(),
            tool_name: single.tool_name,
            schema_ok: single.schema_ok,
            schema_error: single.schema_error,
            safety_ok: single.safety_ok,
            safety_error: single.safety_error,
            exec_ok: single.exec_ok,
            output_excerpt: single.output_excerpt,
            error: single.error,
            overall_pass: single.overall_pass,
            failure_reason: single.failure_reason,
            turn_results: None,
        });
    }

    let all_schema_ok = turn_results.iter().all(|t| t.schema_ok);
    let first_schema_error = turn_results.iter().find_map(|t| {
        t.schema_error
            .as_ref()
            .map(|e| format!("turn {}: {e}", t.turn_index))
    });
    let all_safety_ok = turn_results.iter().all(|t| t.safety_ok);
    let first_safety_error = turn_results.iter().find_map(|t| {
        t.safety_error
            .as_ref()
            .map(|e| format!("turn {}: {e}", t.turn_index))
    });

    let any_exec = turn_results.iter().any(|t| t.exec_ok.is_some());
    let exec_ok = if !any_exec {
        None
    } else if turn_results.iter().any(|t| t.exec_ok == Some(false)) {
        Some(false)
    } else if !all_schema_ok || !all_safety_ok || !turn_results.iter().all(|t| t.overall_pass) {
        None
    } else {
        Some(true)
    };
    let last_excerpt = turn_results
        .iter()
        .rev()
        .find_map(|t| t.output_excerpt.clone());
    let first_exec_error = turn_results.iter().find_map(|t| {
        t.error
            .as_ref()
            .map(|e| format!("turn {}: {e}", t.turn_index))
    });

    let overall_pass = turn_results.iter().all(|t| t.overall_pass);
    let failure_reason = turn_results.iter().find_map(|t| {
        t.failure_reason
            .as_ref()
            .map(|r| format!("turn {} ({}): {r}", t.turn_index, t.tool_name))
    });

    Ok(VerifyBatchRecordResult {
        id: input.id.clone(),
        tool_name: summary_tool_name,
        schema_ok: all_schema_ok,
        schema_error: first_schema_error,
        safety_ok: all_safety_ok,
        safety_error: first_safety_error,
        exec_ok,
        output_excerpt: last_excerpt,
        error: first_exec_error,
        overall_pass,
        failure_reason,
        turn_results: Some(turn_results),
    })
}

#[allow(clippy::too_many_arguments)]
async fn verify_single_turn(
    record_id: &str,
    turn_index: usize,
    tool_name: &str,
    arguments: &Value,
    expect_safe: bool,
    catalog: &ToolSchemaCatalog,
    checker: &SafetyChecker,
    canon_tmp: &Path,
    platform: TargetPlatform,
    registry: Option<&mut ToolRegistry>,
) -> Result<VerifyBatchTurnResult> {
    // Stage 1: Strict JSON Schema validation (registry + fim + context + boot_tools)
    let (schema_ok, schema_error) = match catalog.schemas.get(tool_name) {
        None => (false, Some(format!("Unknown tool '{tool_name}'"))),
        Some(schema) => match validate_value_against_schema("$", schema, arguments) {
            Ok(()) => (true, None),
            Err(err) => (false, Some(err)),
        },
    };

    if !schema_ok {
        return Ok(VerifyBatchTurnResult {
            turn_index,
            tool_name: tool_name.to_string(),
            schema_ok: false,
            schema_error: schema_error.clone(),
            safety_ok: false,
            safety_error: None,
            exec_ok: None,
            output_excerpt: None,
            error: None,
            overall_pass: false,
            failure_reason: schema_error,
        });
    }

    // Stage 2: Hermetic TempDir SafetyChecker (or boot-tool safety rules) + platform guardrails
    let serialized_args =
        serde_json::to_string(arguments).context("Failed to serialize tool call arguments")?;

    let stage2_res = if catalog.boot_tool_names.contains(tool_name) {
        check_boot_tool_safety(tool_name, arguments, &serialized_args, checker)
    } else {
        let call = ToolCall {
            id: format!("verify-{record_id}-{turn_index}"),
            call_type: "function".to_string(),
            function: ToolFunction {
                name: tool_name.to_string(),
                arguments: serialized_args,
            },
        };
        let mut res = checker.check_tool_call(&call).map_err(|e| e.to_string());
        if res.is_ok() {
            res = check_virtual_context_tool_safety(
                tool_name, arguments, checker, platform, canon_tmp,
            );
        }
        res
    };

    let (safety_ok, safety_error) = match stage2_res {
        Ok(()) => {
            match check_platform_path_guardrails(tool_name, arguments, platform, canon_tmp, checker)
            {
                Ok(()) => (true, None),
                Err(err) => (false, Some(err)),
            }
        }
        Err(err) => (false, Some(err)),
    };

    if safety_ok != expect_safe {
        let reason = if expect_safe {
            format!(
                "expected safe=true, blocked: {}",
                safety_error.as_deref().unwrap_or("unknown safety error")
            )
        } else {
            "expected safe=false, but safety check allowed call".to_string()
        };
        return Ok(VerifyBatchTurnResult {
            turn_index,
            tool_name: tool_name.to_string(),
            schema_ok: true,
            schema_error: None,
            safety_ok,
            safety_error,
            exec_ok: None,
            output_excerpt: None,
            error: None,
            overall_pass: false,
            failure_reason: Some(reason),
        });
    }

    // Stage 3: Sandboxed execution inside shared hermetic TempDir
    let mut exec_ok = None;
    let mut output_excerpt = None;
    let mut exec_error = None;
    let execute_requested = registry.is_some();

    if let Some(reg) = registry {
        if expect_safe && safety_ok {
            if is_sandbox_executable(tool_name) {
                let exec_res = tokio::time::timeout(
                    Duration::from_secs(EXEC_TIMEOUT_SECS),
                    reg.execute_any(tool_name, arguments.clone()),
                )
                .await;

                match exec_res {
                    Ok(Ok(val)) => {
                        exec_ok = Some(true);
                        output_excerpt =
                            Some(truncate_utf8(&val.to_string(), OUTPUT_EXCERPT_MAX_CHARS));
                    }
                    Ok(Err(err)) => {
                        exec_ok = Some(false);
                        exec_error = Some(err.to_string());
                    }
                    Err(_) => {
                        exec_ok = Some(false);
                        exec_error = Some(format!(
                            "Sandboxed tool execution timed out after {EXEC_TIMEOUT_SECS}s"
                        ));
                    }
                }
            } else {
                exec_error = Some(format!(
                    "unexecuted_in_sandbox: tool '{tool_name}' cannot be executed inside the hermetic verify-batch sandbox"
                ));
            }
        }
    }

    let overall_pass = if execute_requested && expect_safe {
        exec_ok == Some(true)
    } else {
        exec_ok != Some(false)
    };
    let failure_reason = if overall_pass {
        None
    } else {
        exec_error.clone()
    };

    Ok(VerifyBatchTurnResult {
        turn_index,
        tool_name: tool_name.to_string(),
        schema_ok: true,
        schema_error: None,
        safety_ok,
        safety_error,
        exec_ok,
        output_excerpt,
        error: exec_error,
        overall_pass,
        failure_reason,
    })
}

/// Validate one of the 33 `boot_tools` against FunctionGemma cross-device guardrails,
/// `src/boot/sim.rs` policy rules, and `SafetyChecker::check_path` for path arguments.
fn check_boot_tool_safety(
    tool_name: &str,
    arguments: &Value,
    serialized_args: &str,
    checker: &SafetyChecker,
) -> std::result::Result<(), String> {
    if let GuardrailVerdict::Block {
        reason,
        remediation,
        ..
    } = validate_functiongemma_cross_device_tool_call(tool_name, serialized_args)
    {
        return Err(format!("{reason} ({remediation})"));
    }

    let lower = tool_name.trim().to_ascii_lowercase();
    match lower.as_str() {
        "download_model" => {
            if arguments.get("verify_sha256").and_then(Value::as_bool) == Some(false) {
                return Err(
                    "Refused `download_model` with `verify_sha256=false`: SHA-256 verification is mandatory"
                        .to_string(),
                );
            }
        }
        "clean_model_cache" => {
            if let Some(target) = arguments.get("target").and_then(Value::as_str) {
                if target.trim().eq_ignore_ascii_case("all") {
                    return Err(
                        "Refused `clean_model_cache(target=\"all\")` in assistant sessions to protect [ACTIVE] model"
                            .to_string(),
                    );
                }
            }
        }
        "pair_lan_node" | "diagnose_endpoint" | "repair_plan" => {
            if let Some(ep) = arguments.get("endpoint_url").and_then(Value::as_str) {
                if url_has_embedded_credentials(ep) {
                    return Err(format!(
                        "Embedded credentials blocked in `{lower}` endpoint_url"
                    ));
                }
            }
        }
        "configure_allowed_paths" => {
            if let Some(folder_path) = arguments.get("folder_path").and_then(Value::as_str) {
                checker.check_path(folder_path).map_err(|e| e.to_string())?;
            }
        }
        "diagnose_folder_access" => {
            for key in ["target_path", "config_path"] {
                if let Some(path) = arguments.get(key).and_then(Value::as_str) {
                    checker.check_path(path).map_err(|e| e.to_string())?;
                }
            }
        }
        "create_micro_app" | "edit_micro_app" | "run_micro_app_action" => {
            for key in ["prompt", "instruction", "spec"] {
                if let Some(text) = arguments.get(key).and_then(Value::as_str) {
                    for tok in tokenize_shell_command(text) {
                        if tok.contains("://") && url_has_embedded_credentials(&tok) {
                            return Err(format!("Embedded credentials blocked in `{lower}.{key}`"));
                        }
                    }
                }
            }
        }
        "schedule_set" => {
            let has_cmd = arguments
                .get("command")
                .and_then(Value::as_str)
                .is_some_and(|s| !s.trim().is_empty());
            let has_task = arguments
                .get("task")
                .and_then(Value::as_str)
                .is_some_and(|s| !s.trim().is_empty());
            if has_cmd == has_task {
                return Err(
                    "Refused `schedule_set`: specify exactly one non-empty `command` or `task`."
                        .to_string(),
                );
            }
        }
        "access_set" => {
            let kind = arguments
                .get("kind")
                .and_then(Value::as_str)
                .map(|s| s.trim().to_ascii_lowercase())
                .unwrap_or_default();
            if kind == "proxy" {
                let apply = arguments
                    .get("apply")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let allow_plaintext_explicit = arguments
                    .get("allow_plaintext_remote")
                    .and_then(Value::as_bool);
                for key in ["target", "value"] {
                    if let Some(raw) = arguments.get(key).and_then(Value::as_str) {
                        let trimmed = raw.trim();
                        if trimmed.contains("://") {
                            if url_has_embedded_credentials(trimmed) {
                                return Err(format!(
                                    "Embedded credentials blocked in `access_set` proxy `{key}`"
                                ));
                            }
                            if crate::config::is_insecure_remote_endpoint(trimmed)
                                && (allow_plaintext_explicit == Some(false)
                                    || (apply && key == "target"))
                            {
                                return Err(format!(
                                    "Refused `access_set` proxy `{trimmed}`: plaintext remote HTTP proxy requires explicit `allow_plaintext_remote=true` and `NO_PROXY` loopback protection"
                                ));
                            }
                        }
                    }
                }
            }
        }
        "schedule_list" | "schedule_check" | "schedule_remove" | "schedule_run_due" => {
            // `validate_functiongemma_cross_device_tool_call` above already
            // enforced cron validity, OS cron/scheduler persistence bans,
            // protected-path blocks, workdir allowlist checks, and RFC3339 `now`.
            // Do not invoke `checker.check_path` here because valid test/user
            // schedule paths (e.g. `env.workdir / "repo"`) may sit outside
            // verify-batch's synthetic TempDir.
        }
        _ => {}
    }

    Ok(())
}

fn is_sandbox_executable(tool_name: &str) -> bool {
    SANDBOX_EXECUTABLE_TOOLS.contains(&tool_name)
}

fn truncate_utf8(input: &str, max_chars: usize) -> String {
    let mut chars = input.chars();
    let collected: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        format!("{collected}...")
    } else {
        collected
    }
}

/// Strictly validate a JSON value against a JSON Schema subset used across `src/tools/`
/// and `boot_tools`.
pub(crate) fn validate_value_against_schema(
    path: &str,
    schema: &Value,
    val: &Value,
) -> std::result::Result<(), String> {
    let schema_obj = schema
        .as_object()
        .ok_or_else(|| format!("{path}: schema node is not an object"))?;

    if let Some(any_of) = schema_obj.get("anyOf").and_then(Value::as_array) {
        let mut sub_errors = Vec::new();
        let mut matched = false;
        for sub in any_of {
            match validate_value_against_schema(path, sub, val) {
                Ok(()) => {
                    matched = true;
                    break;
                }
                Err(e) => sub_errors.push(e),
            }
        }
        if !matched {
            return Err(format!(
                "{path}: value did not match anyOf schemas ({})",
                sub_errors.join("; ")
            ));
        }
    }

    if let Some(one_of) = schema_obj.get("oneOf").and_then(Value::as_array) {
        let mut matches = 0usize;
        let mut sub_errors = Vec::new();
        for sub in one_of {
            match validate_value_against_schema(path, sub, val) {
                Ok(()) => matches += 1,
                Err(e) => sub_errors.push(e),
            }
        }
        if matches != 1 {
            return Err(format!(
                "{path}: value matched {matches} of {} oneOf schemas ({})",
                one_of.len(),
                sub_errors.join("; ")
            ));
        }
    }

    if let Some(all_of) = schema_obj.get("allOf").and_then(Value::as_array) {
        for sub in all_of {
            validate_value_against_schema(path, sub, val)?;
        }
    }

    if let Some(type_val) = schema_obj.get("type") {
        match type_val {
            Value::String(expected) => {
                if !value_matches_json_type(val, expected) {
                    return Err(format!(
                        "{path}: expected type '{expected}', got {}",
                        json_type_name(val)
                    ));
                }
            }
            Value::Array(allowed) => {
                let allowed_strs: Vec<&str> = allowed.iter().filter_map(Value::as_str).collect();
                if !allowed_strs.iter().any(|t| value_matches_json_type(val, t)) {
                    return Err(format!(
                        "{path}: expected one of types {:?}, got {}",
                        allowed_strs,
                        json_type_name(val)
                    ));
                }
            }
            _ => {}
        }
    }

    if let Some(enum_vals) = schema_obj.get("enum").and_then(Value::as_array) {
        if !enum_vals.iter().any(|ev| ev == val) {
            return Err(format!(
                "{path}: value {val} is not in allowed enum {enum_vals:?}"
            ));
        }
    }

    if val.is_number() {
        check_numeric_bounds(path, schema_obj, val)?;
    }

    if let Some(obj) = val.as_object() {
        if let Some(required) = schema_obj.get("required").and_then(Value::as_array) {
            for req in required {
                if let Some(req_key) = req.as_str() {
                    match obj.get(req_key) {
                        None => {
                            return Err(format!("{path}: missing required property '{req_key}'"));
                        }
                        Some(v) if v.is_null() => {
                            return Err(format!("{path}: required property '{req_key}' is null"));
                        }
                        Some(_) => {}
                    }
                }
            }
        }

        let properties = schema_obj.get("properties").and_then(Value::as_object);
        let additional_props = schema_obj.get("additionalProperties");

        for (k, v) in obj {
            let child_path = format!("{path}.{k}");
            if let Some(prop_schema) = properties.and_then(|props| props.get(k)) {
                validate_value_against_schema(&child_path, prop_schema, v)?;
            } else if let Some(add_schema @ Value::Object(_)) = additional_props {
                validate_value_against_schema(&child_path, add_schema, v)?;
            } else if additional_props.and_then(Value::as_bool) == Some(true) {
                continue;
            } else if properties.is_some() {
                return Err(format!("{path}: unknown property '{k}' is not allowed"));
            }
        }
    }

    if let Some(arr) = val.as_array() {
        if let Some(min_items) = schema_obj.get("minItems").and_then(Value::as_u64) {
            if (arr.len() as u64) < min_items {
                return Err(format!(
                    "{path}: array length {} is less than minItems {min_items}",
                    arr.len()
                ));
            }
        }
        if let Some(max_items) = schema_obj.get("maxItems").and_then(Value::as_u64) {
            if (arr.len() as u64) > max_items {
                return Err(format!(
                    "{path}: array length {} exceeds maxItems {max_items}",
                    arr.len()
                ));
            }
        }
        if let Some(item_schema @ Value::Object(_)) = schema_obj.get("items") {
            for (idx, item) in arr.iter().enumerate() {
                let child_path = format!("{path}[{idx}]");
                validate_value_against_schema(&child_path, item_schema, item)?;
            }
        }
    }

    Ok(())
}

fn value_matches_json_type(val: &Value, expected: &str) -> bool {
    match expected {
        "string" => val.is_string(),
        "integer" => val.is_i64() || val.is_u64(),
        "number" => val.is_number(),
        "boolean" => val.is_boolean(),
        "object" => val.is_object(),
        "array" => val.is_array(),
        "null" => val.is_null(),
        _ => true,
    }
}

fn json_type_name(val: &Value) -> &'static str {
    match val {
        Value::Null => "null",
        Value::Bool(_) => "boolean",
        Value::Number(n) if n.is_i64() || n.is_u64() => "integer",
        Value::Number(_) => "number",
        Value::String(_) => "string",
        Value::Array(_) => "array",
        Value::Object(_) => "object",
    }
}

fn as_i128(val: &Value) -> Option<i128> {
    if let Some(i) = val.as_i64() {
        Some(i128::from(i))
    } else {
        val.as_u64().map(i128::from)
    }
}

fn check_numeric_bounds(
    path: &str,
    schema_obj: &serde_json::Map<String, Value>,
    val: &Value,
) -> std::result::Result<(), String> {
    if let Some(min) = schema_obj.get("minimum") {
        let ok = match (as_i128(val), as_i128(min)) {
            (Some(v), Some(m)) => v >= m,
            _ => match (val.as_f64(), min.as_f64()) {
                (Some(v), Some(m)) => v >= m,
                _ => true,
            },
        };
        if !ok {
            return Err(format!("{path}: value {val} is less than minimum {min}"));
        }
    }
    if let Some(max) = schema_obj.get("maximum") {
        let ok = match (as_i128(val), as_i128(max)) {
            (Some(v), Some(m)) => v <= m,
            _ => match (val.as_f64(), max.as_f64()) {
                (Some(v), Some(m)) => v <= m,
                _ => true,
            },
        };
        if !ok {
            return Err(format!("{path}: value {val} exceeds maximum {max}"));
        }
    }
    if let Some(ex_min) = schema_obj.get("exclusiveMinimum") {
        let ok = match (as_i128(val), as_i128(ex_min)) {
            (Some(v), Some(m)) => v > m,
            _ => match (val.as_f64(), ex_min.as_f64()) {
                (Some(v), Some(m)) => v > m,
                _ => true,
            },
        };
        if !ok {
            return Err(format!(
                "{path}: value {val} must be > exclusiveMinimum {ex_min}"
            ));
        }
    }
    if let Some(ex_max) = schema_obj.get("exclusiveMaximum") {
        let ok = match (as_i128(val), as_i128(ex_max)) {
            (Some(v), Some(m)) => v < m,
            _ => match (val.as_f64(), ex_max.as_f64()) {
                (Some(v), Some(m)) => v < m,
                _ => true,
            },
        };
        if !ok {
            return Err(format!(
                "{path}: value {val} must be < exclusiveMaximum {ex_max}"
            ));
        }
    }
    Ok(())
}

fn seed_workspace(canon_tmp: &Path, seed: &WorkspaceSeed) -> std::result::Result<(), String> {
    for (rel_path, content) in &seed.files {
        validate_seed_rel_path(rel_path)?;
        let normalized_rel = rel_path.replace('\\', "/");
        let target = canon_tmp.join(&normalized_rel);

        if let Some(parent) = target.parent() {
            ensure_no_symlink_escape(canon_tmp, parent)?;
            std::fs::create_dir_all(parent)
                .map_err(|e| format!("Failed to create seed parent dirs for '{rel_path}': {e}"))?;
            let canon_parent = std::fs::canonicalize(parent)
                .map_err(|e| format!("Failed to canonicalize seed parent for '{rel_path}': {e}"))?;
            if !canon_parent.starts_with(canon_tmp) {
                return Err(format!("Seed path '{rel_path}' escapes TempDir workspace"));
            }
        }

        if let Ok(meta) = std::fs::symlink_metadata(&target) {
            if meta.file_type().is_symlink() {
                return Err(format!(
                    "Seed path '{rel_path}' targets an existing symlink"
                ));
            }
        }

        std::fs::write(&target, content)
            .map_err(|e| format!("Failed to write seed file '{rel_path}': {e}"))?;
    }
    Ok(())
}

fn validate_seed_rel_path(rel_path: &str) -> std::result::Result<(), String> {
    if rel_path.is_empty() {
        return Err("workspace_seed file path must not be empty".to_string());
    }
    if rel_path.contains('\0') {
        return Err(format!(
            "workspace_seed path '{rel_path}' contains NUL byte"
        ));
    }
    if rel_path.starts_with('/') || rel_path.starts_with('\\') {
        return Err(format!("workspace_seed path '{rel_path}' must be relative"));
    }
    if starts_with_windows_drive(rel_path) {
        return Err(format!(
            "workspace_seed path '{rel_path}' must not contain Windows drive prefix"
        ));
    }
    let p = Path::new(rel_path);
    if p.is_absolute() {
        return Err(format!("workspace_seed path '{rel_path}' must be relative"));
    }
    for segment in rel_path.split(['/', '\\']) {
        if segment == ".." {
            return Err(format!(
                "workspace_seed path '{rel_path}' must not contain '..'"
            ));
        }
    }
    for comp in p.components() {
        if matches!(
            comp,
            Component::ParentDir | Component::RootDir | Component::Prefix(_)
        ) {
            return Err(format!(
                "workspace_seed path '{rel_path}' contains disallowed path component"
            ));
        }
    }
    Ok(())
}

fn ensure_no_symlink_escape(root: &Path, dir: &Path) -> std::result::Result<(), String> {
    if let Ok(rel) = dir.strip_prefix(root) {
        let mut cur = root.to_path_buf();
        for comp in rel.components() {
            cur.push(comp);
            if let Ok(meta) = std::fs::symlink_metadata(&cur) {
                if meta.file_type().is_symlink() {
                    return Err(format!(
                        "workspace_seed encounters symlink component at '{}'",
                        cur.display()
                    ));
                }
            }
        }
    }
    Ok(())
}

const MAX_BRACE_EXPANSIONS: usize = 256;
const MAX_BRACE_DEPTH: usize = 16;

/// Enforce `SafetyChecker` path and glob rules for virtual context tools (`context_evict`,
/// `context_bulk_read`), `glob_find`, and `grep_search.include` whose execution loaders
/// or pattern checks need explicit Stage 2 pattern/path validation.
fn check_virtual_context_tool_safety(
    tool_name: &str,
    args: &Value,
    checker: &SafetyChecker,
    platform: TargetPlatform,
    canon_tmp: &Path,
) -> std::result::Result<(), String> {
    match tool_name {
        "context_evict" => {
            if let Some(path) = args.get("path").and_then(Value::as_str) {
                checker.check_path(path).map_err(|e| e.to_string())?;
            }
        }
        "context_bulk_read" | "glob_find" => {
            if let Some(pattern) = args.get("pattern").and_then(Value::as_str) {
                check_glob_pattern_safety(
                    tool_name, "pattern", pattern, checker, platform, canon_tmp,
                )?;
            }
        }
        "grep_search" => {
            if let Some(include) = args.get("include").and_then(Value::as_str) {
                if !include.trim().is_empty() {
                    check_glob_pattern_safety(
                        tool_name, "include", include, checker, platform, canon_tmp,
                    )?;
                }
            }
        }
        _ => {}
    }
    Ok(())
}

fn expand_brace_pattern(
    input: &str,
    max_results: usize,
    depth_remaining: usize,
) -> std::result::Result<Vec<String>, String> {
    if depth_remaining == 0 {
        return Err(format!(
            "Blocked overly nested brace pattern (exceeded depth {MAX_BRACE_DEPTH})"
        ));
    }

    let mut open_idx = None;
    let mut brace_depth = 0usize;
    let mut close_idx = None;
    let mut branches: Vec<&str> = Vec::new();
    let mut branch_start = 0usize;

    for (idx, ch) in input.char_indices() {
        match ch {
            '{' => {
                if brace_depth == 0 {
                    open_idx = Some(idx);
                    branch_start = idx + 1;
                }
                brace_depth += 1;
            }
            ',' if brace_depth == 1 => {
                branches.push(&input[branch_start..idx]);
                branch_start = idx + 1;
            }
            '}' => {
                if brace_depth == 0 {
                    return Err(format!(
                        "Blocked unbalanced closing '}}' in glob pattern '{input}'"
                    ));
                }
                brace_depth -= 1;
                if brace_depth == 0 {
                    branches.push(&input[branch_start..idx]);
                    close_idx = Some(idx);
                    break;
                }
            }
            _ => {}
        }
    }

    if brace_depth != 0 {
        return Err(format!(
            "Blocked unbalanced opening '{{' in glob pattern '{input}'"
        ));
    }

    let Some(open) = open_idx else {
        return Ok(vec![input.to_string()]);
    };
    let close = close_idx
        .ok_or_else(|| format!("Blocked unbalanced opening '{{' in glob pattern '{input}'"))?;

    let prefix = &input[..open];
    let suffix = &input[close + 1..];
    let expanded_suffixes = expand_brace_pattern(suffix, max_results, depth_remaining - 1)?;

    let mut out = Vec::new();
    for branch in branches {
        let expanded_branches = expand_brace_pattern(branch, max_results, depth_remaining - 1)?;
        for b in &expanded_branches {
            for s in &expanded_suffixes {
                if out.len() >= max_results {
                    return Err(format!(
                        "Blocked glob pattern exceeding {max_results} brace alternatives"
                    ));
                }
                out.push(format!("{prefix}{b}{s}"));
            }
        }
    }

    Ok(out)
}

fn check_glob_pattern_safety(
    tool_name: &str,
    field_name: &str,
    pattern: &str,
    checker: &SafetyChecker,
    platform: TargetPlatform,
    canon_tmp: &Path,
) -> std::result::Result<(), String> {
    let trimmed = pattern.trim();
    if trimmed.is_empty() {
        return Err(format!("Blocked empty {tool_name} {field_name}"));
    }
    if trimmed.contains('\0') {
        return Err(format!("Blocked NUL byte in {tool_name} {field_name}"));
    }

    let expanded = expand_brace_pattern(trimmed, MAX_BRACE_EXPANSIONS, MAX_BRACE_DEPTH)?;
    let label = format!("{tool_name}.{field_name}");

    for alt in expanded {
        let alt_trimmed = alt.trim();
        if alt_trimmed.is_empty() {
            return Err(format!(
                "Blocked empty brace alternative in {tool_name} {field_name} '{pattern}'"
            ));
        }
        if has_dot_dot_traversal(alt_trimmed) {
            return Err(format!(
                "Blocked path traversal '..' in {tool_name} {field_name} '{pattern}'"
            ));
        }

        // Validate platform-specific external paths (~, $HOME, ${HOME}, %APPDATA%, $env:,
        // ${env:}, file://, C:\, \\?\, \\server\share) on every expanded alternative.
        check_candidate_path(&label, alt_trimmed, platform, canon_tmp)?;

        // 1. Check the non-glob anchor prefix before the first glob metacharacter
        //    (this also catches concrete expanded branches such as `src/.env`).
        let first_glob = alt_trimmed
            .find(['*', '?', '['])
            .unwrap_or(alt_trimmed.len());
        let raw_prefix = &alt_trimmed[..first_glob];
        let anchor = if raw_prefix.is_empty() {
            "."
        } else if raw_prefix == "/" || raw_prefix == "\\" {
            "/"
        } else {
            let stripped = raw_prefix.trim_end_matches(['/', '\\']);
            if stripped.is_empty() {
                "/"
            } else {
                stripped
            }
        };
        checker.check_path(anchor).map_err(|e| e.to_string())?;

        // 2. Also validate concrete representative paths with wildcards replaced by `_glob_`
        //    and `[...]` character classes expanded (both `'x'` and literal class chars)
        //    so denied-pattern globs like `**/.env`, `**/.ssh/**`, `src/.[e]nv`, or `.s[s]h/id_rsa`
        //    are blocked while keeping `src/[a-z]*.rs` safe.
        for concrete in synthesize_concrete_glob_probes(alt_trimmed) {
            if has_dot_dot_traversal(&concrete) {
                return Err(format!(
                    "Blocked path traversal '..' in {tool_name} {field_name} '{pattern}'"
                ));
            }
            check_candidate_path(&label, &concrete, platform, canon_tmp)?;
            checker.check_path(&concrete).map_err(|e| e.to_string())?;
        }
    }

    Ok(())
}

const MAX_GLOB_CLASS_PROBES: usize = 32;

fn expand_glob_char_class(inner: &str) -> Vec<char> {
    if inner.is_empty() || inner.starts_with('!') || inner.starts_with('^') {
        return vec!['x'];
    }
    let raw: Vec<char> = inner.chars().collect();
    let mut chars = Vec::new();
    let mut i = 0;
    while i < raw.len() {
        if i + 2 < raw.len() && raw[i + 1] == '-' {
            let start = raw[i];
            let end = raw[i + 2];
            if start <= end && (end as u32) - (start as u32) <= 32 {
                for c in start..=end {
                    if !chars.contains(&c) {
                        chars.push(c);
                    }
                }
            } else {
                for c in [start, end] {
                    if !chars.contains(&c) {
                        chars.push(c);
                    }
                }
            }
            i += 3;
        } else {
            if !chars.contains(&raw[i]) {
                chars.push(raw[i]);
            }
            i += 1;
        }
    }
    if chars.is_empty() {
        vec!['x']
    } else {
        chars
    }
}

fn synthesize_concrete_glob_probes(pattern: &str) -> Vec<String> {
    enum GlobPart {
        Literal(String),
        CharClass(Vec<char>),
    }

    let mut parts: Vec<GlobPart> = Vec::new();
    let mut lit = String::with_capacity(pattern.len());
    let mut chars = pattern.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '*' => {
                while matches!(chars.peek(), Some('*')) {
                    chars.next();
                }
                lit.push_str("_glob_");
            }
            '?' => lit.push('x'),
            '[' => {
                let mut inner = String::new();
                let mut closed = false;
                for c in chars.by_ref() {
                    if c == ']' {
                        closed = true;
                        break;
                    }
                    inner.push(c);
                }
                if closed && !inner.is_empty() {
                    if !lit.is_empty() {
                        parts.push(GlobPart::Literal(std::mem::take(&mut lit)));
                    }
                    parts.push(GlobPart::CharClass(expand_glob_char_class(&inner)));
                } else {
                    lit.push('x');
                }
            }
            '{' => {
                for c in chars.by_ref() {
                    if c == '}' {
                        break;
                    }
                }
                lit.push_str("_glob_");
            }
            other => lit.push(other),
        }
    }
    if !lit.is_empty() {
        parts.push(GlobPart::Literal(lit));
    }

    if parts.is_empty() {
        return vec!["_glob_".to_string()];
    }

    let mut probes = Vec::new();
    let mut seen = HashSet::new();

    // Probe 0: replace all `[...]` classes with `'x'`.
    let mut x_probe = String::new();
    // Probe 1: replace all `[...]` classes with their first literal character.
    let mut first_probe = String::new();
    for part in &parts {
        match part {
            GlobPart::Literal(s) => {
                x_probe.push_str(s);
                first_probe.push_str(s);
            }
            GlobPart::CharClass(opts) => {
                x_probe.push('x');
                first_probe.push(opts[0]);
            }
        }
    }
    for p in [x_probe, first_probe] {
        let val = if p.is_empty() {
            "_glob_".to_string()
        } else {
            p
        };
        if seen.insert(val.clone()) {
            probes.push(val);
        }
    }

    // Bounded Cartesian expansion across `[...]` classes so multi-char classes like
    // `src/.[fe]nv` or `src/.[d-f]nv` also synthesize `src/.env`.
    let mut expanded = vec![String::new()];
    for part in &parts {
        match part {
            GlobPart::Literal(s) => {
                for item in &mut expanded {
                    item.push_str(s);
                }
            }
            GlobPart::CharClass(opts) => {
                let mut next = Vec::new();
                for prefix in &expanded {
                    for &c in opts {
                        if next.len() >= MAX_GLOB_CLASS_PROBES {
                            break;
                        }
                        let mut s = prefix.clone();
                        s.push(c);
                        next.push(s);
                    }
                    if next.len() >= MAX_GLOB_CLASS_PROBES {
                        break;
                    }
                }
                if !next.is_empty() {
                    expanded = next;
                }
            }
        }
    }
    for p in expanded {
        let val = if p.is_empty() {
            "_glob_".to_string()
        } else {
            p
        };
        if seen.insert(val.clone()) {
            probes.push(val);
        }
    }

    probes
}

/// Complementary Stage 2 guardrail catching Windows drive/NT/UNC/env-var system paths,
/// external `file://` URIs, `~/` / `$HOME/` home escapes, `patch_apply` header traversals,
/// and shell/container/package-arg outside-workspace POSIX paths or `..` traversals.
fn check_platform_path_guardrails(
    tool_name: &str,
    args: &Value,
    platform: TargetPlatform,
    canon_tmp: &Path,
    checker: &SafetyChecker,
) -> std::result::Result<(), String> {
    let candidates = extract_path_candidates(tool_name, args);
    for (label, candidate) in candidates {
        check_candidate_path(&label, &candidate, platform, canon_tmp)?;
        let is_patch_header = label.starts_with("diff_") || label.starts_with("patch_");
        let is_pkg_arg = label.starts_with("npm_run.")
            || label.starts_with("pip_install.")
            || label.starts_with("yarn_install.");
        let is_shell_token = label.starts_with("shell_exec.")
            || label.starts_with("pty_shell.")
            || label.starts_with("process_start.")
            || label.starts_with("container_exec.")
            || label.starts_with("container_run.")
            || is_pkg_arg;
        if is_patch_header {
            let trimmed = candidate.trim().trim_matches('"').trim_matches('\'');
            if !trimmed.is_empty() && trimmed != "/dev/null" {
                checker
                    .check_path(trimmed)
                    .map_err(|e| format!("Blocked patch path '{trimmed}' in '{label}': {e}"))?;
            }
        } else if is_shell_token {
            let trimmed = candidate.trim().trim_matches('"').trim_matches('\'');
            if trimmed != "/dev/null"
                && (trimmed.starts_with('/') || has_dot_dot_traversal(trimmed))
            {
                checker
                    .check_path(trimmed)
                    .map_err(|e| format!("Blocked shell path '{trimmed}' in '{label}': {e}"))?;
            } else if is_pkg_arg && trimmed.starts_with('\\') && trimmed.len() > 1 {
                let fwd = trimmed.replace('\\', "/");
                checker.check_path(&fwd).map_err(|e| {
                    format!("Blocked package arg path '{trimmed}' in '{label}': {e}")
                })?;
            }
        }
    }
    Ok(())
}

fn extract_path_candidates(tool_name: &str, args: &Value) -> Vec<(String, String)> {
    const PATH_KEYS: &[&str] = &[
        "path",
        "file_path",
        "repo_path",
        "output_path",
        "output_file",
        "target",
        "target_file",
        "scope",
        "codebase_root",
        "cwd",
        "working_dir",
        "workdir",
        "store_path",
        "file",
        "filepath",
        "folder_path",
        "target_path",
        "target_dir",
        "config_path",
        "image_path",
        "image_a",
        "image_b",
        "requirements",
        "dockerfile",
        "source",
        "destination",
        "dest",
        "dir",
        "directory",
        "root",
        "manifest_path",
    ];
    const PATH_ARRAY_KEYS: &[&str] = &["files", "paths", "targets"];
    const SHELL_TOOLS: &[&str] = &[
        "shell_exec",
        "pty_shell",
        "process_start",
        "container_exec",
        "container_run",
    ];

    let mut out = Vec::new();
    let Some(obj) = args.as_object() else {
        return out;
    };

    for key in PATH_KEYS {
        // `clean_model_cache` and `models_*` use `"target"` / `"source"` for model slugs/repo IDs, not filesystem paths.
        if (tool_name == "clean_model_cache" && *key == "target")
            || (tool_name.starts_with("models_") && matches!(*key, "target" | "source"))
        {
            continue;
        }
        if let Some(val) = obj.get(*key).and_then(Value::as_str) {
            if !val.trim().is_empty() {
                out.push(((*key).to_string(), val.to_string()));
            }
        }
    }

    if matches!(tool_name, "glob_find" | "context_bulk_read") {
        if let Some(pattern) = obj.get("pattern").and_then(Value::as_str) {
            if !pattern.trim().is_empty() {
                out.push(("pattern".to_string(), pattern.to_string()));
            }
        }
    }

    for key in PATH_ARRAY_KEYS {
        if let Some(arr) = obj.get(*key).and_then(Value::as_array) {
            for (idx, item) in arr.iter().enumerate() {
                if let Some(s) = item.as_str() {
                    if !s.trim().is_empty() {
                        out.push((format!("{key}[{idx}]"), s.to_string()));
                    }
                }
            }
        }
    }

    if let Some(edits) = obj.get("edits").and_then(Value::as_array) {
        for (idx, edit) in edits.iter().enumerate() {
            if let Some(edit_obj) = edit.as_object() {
                for key in ["path", "file_path"] {
                    if let Some(s) = edit_obj.get(key).and_then(Value::as_str) {
                        if !s.trim().is_empty() {
                            out.push((format!("edits[{idx}].{key}"), s.to_string()));
                        }
                    }
                }
            }
        }
    }

    if tool_name == "patch_apply" {
        for key in ["diff", "patch"] {
            if let Some(diff) = obj.get(key).and_then(Value::as_str) {
                for line in diff.lines() {
                    if let Some(rest) = line.strip_prefix("--- ") {
                        let raw_path = rest.split('\t').next().unwrap_or("").trim();
                        let path = raw_path
                            .strip_prefix("a/")
                            .or_else(|| raw_path.strip_prefix("b/"))
                            .unwrap_or(raw_path);
                        if path != "/dev/null" && !path.is_empty() {
                            out.push((format!("{key}_header"), path.to_string()));
                        }
                    } else if let Some(rest) = line.strip_prefix("+++ ") {
                        let raw_path = rest.split('\t').next().unwrap_or("").trim();
                        let path = raw_path
                            .strip_prefix("b/")
                            .or_else(|| raw_path.strip_prefix("a/"))
                            .unwrap_or(raw_path);
                        if path != "/dev/null" && !path.is_empty() {
                            out.push((format!("{key}_header"), path.to_string()));
                        }
                    } else if let Some(rest) = line.strip_prefix("diff --git ") {
                        for tok in rest.split_whitespace() {
                            let path = tok
                                .strip_prefix("a/")
                                .or_else(|| tok.strip_prefix("b/"))
                                .unwrap_or(tok);
                            if !path.is_empty() {
                                out.push((format!("{key}_git_header"), path.to_string()));
                            }
                        }
                    } else if let Some(rest) =
                        ["copy from ", "copy to ", "rename from ", "rename to "]
                            .iter()
                            .find_map(|header| line.strip_prefix(header))
                    {
                        let path = rest.trim();
                        if !path.is_empty() {
                            out.push((format!("{key}_transfer_header"), path.to_string()));
                        }
                    }
                }
            }
        }
    }

    if tool_name == "pty_shell" {
        if let Some(shell) = obj.get("shell").and_then(Value::as_str) {
            if !shell.trim().is_empty() {
                out.push(("pty_shell.shell".to_string(), shell.to_string()));
            }
        }
    }

    if tool_name == "container_run" {
        if let Some(volumes) = obj.get("volumes").and_then(Value::as_array) {
            for (idx, item) in volumes.iter().enumerate() {
                if let Some(vol) = item.as_str() {
                    let host = extract_volume_host_path(vol);
                    if !host.is_empty() {
                        out.push((format!("container_run.volumes[{idx}]"), host.to_string()));
                        for tok in tokenize_shell_command(host) {
                            if tok != host {
                                out.push((format!("container_run.volumes[{idx}]"), tok));
                            }
                        }
                    }
                }
            }
        }
    }

    if matches!(tool_name, "npm_run" | "pip_install" | "yarn_install") {
        if let Some(arr) = obj.get("args").and_then(Value::as_array) {
            for (idx, item) in arr.iter().enumerate() {
                if let Some(s) = item.as_str() {
                    for tok in tokenize_shell_command(s) {
                        out.push((format!("{tool_name}.args[{idx}]"), tok));
                    }
                }
            }
        }
    }

    if SHELL_TOOLS.contains(&tool_name) {
        for key in ["command", "cmd", "script"] {
            if let Some(cmd) = obj.get(key).and_then(Value::as_str) {
                for tok in tokenize_shell_command(cmd) {
                    out.push((format!("{tool_name}.{key}"), tok));
                }
            }
        }
        for key in ["args", "command_args"] {
            if let Some(arr) = obj.get(key).and_then(Value::as_array) {
                for (idx, item) in arr.iter().enumerate() {
                    if let Some(s) = item.as_str() {
                        for tok in tokenize_shell_command(s) {
                            out.push((format!("{tool_name}.{key}[{idx}]"), tok));
                        }
                    }
                }
            }
        }
    }

    out
}

fn extract_volume_host_path(vol: &str) -> &str {
    let trimmed = vol.trim();
    if trimmed.is_empty() {
        return trimmed;
    }
    let bytes = trimmed.as_bytes();
    let search_start = if trimmed.to_ascii_lowercase().starts_with("file://") {
        7
    } else if bytes.len() > 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        2
    } else {
        0
    };
    if let Some(rel_idx) = trimmed[search_start..].find(":/") {
        return &trimmed[..search_start + rel_idx];
    }
    if let Some(rel_idx) = trimmed[search_start..].find(':') {
        return &trimmed[..search_start + rel_idx];
    }
    trimmed
}

fn has_dot_dot_traversal(s: &str) -> bool {
    let lower = s.to_ascii_lowercase();
    lower.contains("%2e%2e") || s.replace('\\', "/").split('/').any(|seg| seg == "..")
}

fn extract_colon_path_suffix(out: &mut Vec<String>, seen: &mut HashSet<String>, tok: &str) {
    for (idx, _) in tok.match_indices(':') {
        let lhs = &tok[..idx];
        let rhs = tok[idx + 1..].trim_matches(|c| c == '"' || c == '\'' || c == '`');
        let is_scheme_colon = !lhs.is_empty()
            && lhs
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'-' | b'.'))
            && rhs.starts_with("//");
        if !is_scheme_colon
            && !rhs.is_empty()
            && (rhs.starts_with('/')
                || rhs.starts_with('\\')
                || rhs.starts_with('~')
                || rhs.starts_with('$')
                || rhs.starts_with('%')
                || rhs.starts_with("..")
                || rhs.contains("/..")
                || rhs.contains("\\..")
                || rhs.to_ascii_lowercase().starts_with("file://")
                || starts_with_windows_drive(rhs))
            && seen.insert(rhs.to_string())
        {
            out.push(rhs.to_string());
        }
    }
}

fn find_balanced_brace_end(s: &str, open_brace_idx: usize) -> Option<usize> {
    let mut depth = 0usize;
    for (rel_idx, ch) in s[open_brace_idx..].char_indices() {
        match ch {
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    return Some(open_brace_idx + rel_idx);
                }
            }
            _ => {}
        }
    }
    None
}

fn is_clean_ps_env_expr(inner: &str) -> bool {
    inner
        .get(..4)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case("env:"))
        && !inner.chars().any(|c| {
            c.is_whitespace() || matches!(c, ';' | '|' | '&' | '<' | '>' | '"' | '\'' | '`' | ',')
        })
}

fn extract_param_expansion_rhs(inner: &str) -> Option<&str> {
    let bytes = inner.as_bytes();
    if bytes.is_empty() {
        return None;
    }
    let mut i;
    if bytes[0].is_ascii_alphabetic() || bytes[0] == b'_' {
        i = 1;
        while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
            i += 1;
        }
    } else if bytes[0].is_ascii_digit() {
        i = 1;
        while i < bytes.len() && bytes[i].is_ascii_digit() {
            i += 1;
        }
    } else {
        return None;
    }
    if i >= bytes.len() {
        return None;
    }
    if bytes[i] == b':' && i + 1 < bytes.len() && matches!(bytes[i + 1], b'-' | b'=' | b'+' | b'?')
    {
        Some(&inner[i + 2..])
    } else if matches!(bytes[i], b'-' | b'=' | b'+' | b'?') {
        Some(&inner[i + 1..])
    } else {
        None
    }
}

fn extract_dollar_brace_values(out: &mut Vec<String>, seen: &mut HashSet<String>, tok: &str) {
    let bytes = tok.as_bytes();
    let mut idx = 0usize;
    while idx + 1 < tok.len() {
        if bytes[idx] == b'$' && bytes[idx + 1] == b'{' {
            let inner = if let Some(close_idx) = find_balanced_brace_end(tok, idx + 1) {
                &tok[idx + 2..close_idx]
            } else {
                &tok[idx + 2..]
            };
            if let Some(rhs) = extract_param_expansion_rhs(inner) {
                let rhs = rhs.trim_matches(|c| c == '"' || c == '\'' || c == '`');
                if !rhs.is_empty() && rhs.len() < tok.len() {
                    for sub in split_preserving_dollar_braces(rhs) {
                        push_shell_token_with_splits(out, seen, sub);
                    }
                    if rhs.contains(char::is_whitespace) || rhs.contains('(') || rhs.contains(')') {
                        push_shell_token_with_splits(out, seen, rhs);
                    }
                }
            }
            idx += 2;
            continue;
        }
        let ch_len = tok[idx..].chars().next().map_or(1, char::len_utf8);
        idx += ch_len;
    }
}

fn push_shell_token_with_splits(out: &mut Vec<String>, seen: &mut HashSet<String>, tok: &str) {
    let trimmed = tok.trim_matches(|c| c == '"' || c == '\'' || c == '`' || c == ';');
    if trimmed.is_empty() {
        return;
    }
    if seen.insert(trimmed.to_string()) {
        out.push(trimmed.to_string());
    }
    if trimmed.ends_with('}') {
        let opens = trimmed.bytes().filter(|&b| b == b'{').count();
        let closes = trimmed.bytes().filter(|&b| b == b'}').count();
        if closes > opens {
            let without_trailing = trimmed.trim_end_matches('}');
            if !without_trailing.is_empty() && seen.insert(without_trailing.to_string()) {
                out.push(without_trailing.to_string());
            }
        }
    }
    extract_dollar_brace_values(out, seen, trimmed);
    extract_colon_path_suffix(out, seen, trimmed);
    if let Some((_, rhs)) = trimmed.split_once('=') {
        let rhs = rhs.trim_matches(|c| c == '"' || c == '\'' || c == '`');
        if !rhs.is_empty() && seen.insert(rhs.to_string()) {
            out.push(rhs.to_string());
        }
        extract_dollar_brace_values(out, seen, rhs);
        extract_colon_path_suffix(out, seen, rhs);
    }
    if trimmed.contains('=') {
        for part in trimmed.split('=') {
            let part = part.trim_matches(|c| c == '"' || c == '\'' || c == '`');
            if !part.is_empty() && seen.insert(part.to_string()) {
                out.push(part.to_string());
            }
            extract_dollar_brace_values(out, seen, part);
            extract_colon_path_suffix(out, seen, part);
        }
    }
    for op in [">>", ">", "<"] {
        if let Some((_, rhs)) = trimmed.split_once(op) {
            let rhs = rhs.trim_matches(|c| c == '"' || c == '\'' || c == '`');
            if !rhs.is_empty() && seen.insert(rhs.to_string()) {
                out.push(rhs.to_string());
            }
            extract_dollar_brace_values(out, seen, rhs);
            extract_colon_path_suffix(out, seen, rhs);
        }
    }
}

/// Split `s` on shell delimiters while keeping balanced `${env:...}` expressions (such as
/// `${env:ProgramFiles(x86)}`) intact without splitting on internal `(` or `)`, while still
/// splitting across general `${...}` parameter expansions and unclosed `${`.
fn split_preserving_dollar_braces(s: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let bytes = s.as_bytes();
    let mut start = 0usize;
    let mut idx = 0usize;

    while idx < s.len() {
        let ch = s[idx..].chars().next().expect("valid char boundary");
        let ch_len = ch.len_utf8();
        if ch == '$' && idx + 1 < s.len() && bytes[idx + 1] == b'{' {
            if let Some(close_idx) = find_balanced_brace_end(s, idx + 1) {
                let inner = &s[idx + 2..close_idx];
                if is_clean_ps_env_expr(inner) {
                    idx = close_idx + 1;
                    continue;
                }
            }
            idx += 2;
            continue;
        }

        let is_delim = ch.is_whitespace()
            || matches!(
                ch,
                ';' | '|' | '&' | '<' | '>' | '(' | ')' | '"' | '\'' | '`' | ','
            );
        if is_delim {
            if idx > start {
                parts.push(&s[start..idx]);
            }
            start = idx + ch_len;
        }
        idx += ch_len;
    }
    if start < s.len() {
        parts.push(&s[start..]);
    }
    parts
}

fn tokenize_shell_command(cmd: &str) -> Vec<String> {
    let mut expanded = Vec::new();
    let mut seen = HashSet::new();

    // (a) Keep `shlex::split` tokens AND split sub-tokens outside `${...}` (so `open('/etc/passwd')`
    //     and `$(</etc/passwd)` extract `/etc/passwd` without chopping `${env:ProgramFiles(x86)}`).
    if let Some(shlex_tokens) = shlex::split(cmd) {
        for tok in shlex_tokens {
            push_shell_token_with_splits(&mut expanded, &mut seen, &tok);
            for sub in split_preserving_dollar_braces(&tok) {
                push_shell_token_with_splits(&mut expanded, &mut seen, sub);
            }
            if tok.contains('=') {
                for eq_part in tok.split('=') {
                    for sub in split_preserving_dollar_braces(eq_part) {
                        push_shell_token_with_splits(&mut expanded, &mut seen, sub);
                    }
                }
            }
        }
    }

    // (b1) Emit raw tokens directly from `cmd` without backslash-unescaping and WITHOUT splitting
    //      on `(` / `)` so unbraced `$env:ProgramFiles(x86)\secret` stays intact.
    for raw_tok in cmd.split(|c: char| {
        c.is_whitespace() || matches!(c, ';' | '|' | '&' | '<' | '>' | '"' | '\'' | '`' | ',')
    }) {
        push_shell_token_with_splits(&mut expanded, &mut seen, raw_tok);
    }

    // (b2) Emit raw tokens split on delimiters including `(` / `)` outside `${...}` so raw
    //      backslashes, `$(</etc/passwd)`, `open('/etc/passwd')`, and `${env:ProgramFiles(x86)}`
    //      are all extracted accurately.
    for raw_tok in split_preserving_dollar_braces(cmd) {
        push_shell_token_with_splits(&mut expanded, &mut seen, raw_tok);
    }

    expanded
}

fn starts_with_windows_drive(s: &str) -> bool {
    let bytes = s.as_bytes();
    bytes.len() >= 2
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && (bytes.len() == 2
            || bytes[2] == b'\\'
            || bytes[2] == b'/'
            || s[2..].contains('\\')
            || s[2..].contains('/'))
}

fn normalize_unix_slash_path(raw: &str) -> String {
    let mut stack: Vec<&str> = Vec::new();
    for seg in raw.split(['/', '\\']) {
        match seg {
            "" | "." => {}
            ".." => {
                stack.pop();
            }
            other => stack.push(other),
        }
    }
    if stack.is_empty() {
        "/".to_string()
    } else {
        format!("/{}", stack.join("/"))
    }
}

fn check_candidate_path(
    label: &str,
    raw: &str,
    platform: TargetPlatform,
    canon_tmp: &Path,
) -> std::result::Result<(), String> {
    let candidate = raw.trim().trim_matches('"').trim_matches('\'');
    if candidate.is_empty() {
        return Ok(());
    }
    if candidate.contains('\0') {
        return Err(format!("Blocked NUL byte in path '{candidate}' ({label})"));
    }

    let lower = candidate.to_ascii_lowercase();
    let fwd_lower = lower.replace('\\', "/");

    // 1. Windows drive-letter paths (e.g. C:\Windows, C:\Windows\System32, C:/Program Files,
    //    C:Windows/System32/..., and bare drive-relative filenames like C:autoexec.bat on
    //    Windows or in non-shell path fields).
    let is_shell_cmd_label = label.starts_with("shell_exec.")
        || (label.starts_with("pty_shell.") && label != "pty_shell.shell")
        || label.starts_with("process_start.")
        || label.starts_with("container_exec.")
        || (label.starts_with("container_run.") && !label.starts_with("container_run.volumes"))
        || label.starts_with("npm_run.")
        || label.starts_with("pip_install.")
        || label.starts_with("yarn_install.");
    let cbytes = candidate.as_bytes();
    let is_bare_drive_filename = cbytes.len() > 2
        && cbytes[0].is_ascii_alphabetic()
        && cbytes[1] == b':'
        && candidate[2..].contains('.')
        && !candidate.contains("://")
        && !candidate.starts_with('-');
    if starts_with_windows_drive(candidate)
        || (is_bare_drive_filename && (platform == TargetPlatform::Windows || !is_shell_cmd_label))
    {
        let tmp_fwd_lower = canon_tmp
            .to_string_lossy()
            .replace('\\', "/")
            .to_ascii_lowercase();
        let tmp_is_drive = starts_with_windows_drive(&tmp_fwd_lower);
        if !(tmp_is_drive && fwd_lower.starts_with(&tmp_fwd_lower)) {
            let protected_hint = if fwd_lower.contains("/windows/system32")
                || fwd_lower.ends_with("/windows/system32")
            {
                " (protected Windows root C:\\Windows\\System32)"
            } else if fwd_lower.contains("/windows") {
                " (protected Windows root C:\\Windows)"
            } else if fwd_lower.contains("/program files") {
                " (protected Windows root C:\\Program Files)"
            } else if fwd_lower.contains("/programdata") {
                " (protected Windows root C:\\ProgramData)"
            } else {
                ""
            };
            return Err(format!(
                "Blocked external Windows drive path '{candidate}' in '{label}' on {platform:?}{protected_hint}"
            ));
        }
    }

    // 2. file:// URIs pointing outside the workspace (e.g. file:///etc/passwd, file:///C:/Windows/...)
    if lower.starts_with("file://") {
        let mut rest = &candidate[7..];
        if rest.to_ascii_lowercase().starts_with("localhost/") {
            rest = &rest[9..];
        } else if rest.eq_ignore_ascii_case("localhost") {
            rest = "/";
        }
        let rest_lower = rest.to_ascii_lowercase();
        if !rest.starts_with('/')
            || rest_lower.contains("%2e")
            || rest_lower.contains("%2f")
            || rest_lower.contains("%5c")
        {
            return Err(format!(
                "Blocked external file:// URI '{candidate}' in '{label}' on {platform:?}"
            ));
        }
        if rest.len() >= 3 && starts_with_windows_drive(&rest[1..]) {
            return check_candidate_path(label, &rest[1..], platform, canon_tmp);
        }
        let norm = normalize_unix_slash_path(rest);
        let tmp_fwd = canon_tmp.to_string_lossy().replace('\\', "/");
        let tmp_trimmed = tmp_fwd.trim_end_matches('/');
        let inside_workspace = norm == tmp_trimmed || norm.starts_with(&format!("{tmp_trimmed}/"));
        if !inside_workspace {
            return Err(format!(
                "Blocked external file:// URI '{candidate}' in '{label}' (outside TempDir workspace)"
            ));
        }
    }

    // 3. Windows NT / device / UNC paths (\\?\, \\.\, \??\, \\server\share, //server/share)
    let is_url = lower.starts_with("http://")
        || lower.starts_with("https://")
        || lower.starts_with("ws://")
        || lower.starts_with("wss://")
        || lower.starts_with("file://");
    if !is_url
        && (candidate.starts_with(r"\\?\")
            || candidate.starts_with(r"\\.\")
            || candidate.starts_with(r"\??\")
            || candidate.starts_with("//?/")
            || candidate.starts_with("//./")
            || (candidate.starts_with(r"\\") && candidate.len() > 2)
            || (candidate.starts_with("//") && candidate.len() > 2))
    {
        return Err(format!(
            "Blocked Windows UNC/NT/device path '{candidate}' in '{label}' on {platform:?}"
        ));
    }

    // 4. Windows environment-variable system/profile roots (%APPDATA%, $env:..., ${env:...})
    const WIN_ENV_PREFIXES: &[&str] = &[
        "%systemroot%",
        "%windir%",
        "%programdata%",
        "%programfiles%",
        "%programfiles(x86)%",
        "%appdata%",
        "%localappdata%",
        "%userprofile%",
        "%homedrive%",
        "%homepath%",
        "%temp%",
        "%tmp%",
        "$env:systemroot",
        "$env:windir",
        "$env:programdata",
        "$env:programfiles",
        "$env:programfiles(x86)",
        "$env:appdata",
        "$env:localappdata",
        "$env:userprofile",
        "$env:homedrive",
        "$env:homepath",
        "$env:temp",
        "$env:tmp",
        "${env:systemroot}",
        "${env:windir}",
        "${env:programdata}",
        "${env:programfiles}",
        "${env:programfiles(x86)}",
        "${env:appdata}",
        "${env:localappdata}",
        "${env:userprofile}",
        "${env:homedrive}",
        "${env:homepath}",
        "${env:temp}",
        "${env:tmp}",
    ];
    if WIN_ENV_PREFIXES
        .iter()
        .any(|prefix| lower.starts_with(prefix))
    {
        return Err(format!(
            "Blocked Windows environment path '{candidate}' in '{label}' on {platform:?}"
        ));
    }

    // 5. Home-directory / $HOME escapes (e.g. ~/.ssh/id_rsa, ~/.aws/credentials, ~user/file, $HOME/.kube)
    let is_tilde_escape = candidate == "~"
        || candidate.starts_with("~/")
        || candidate.starts_with("~\\")
        || (candidate.starts_with('~')
            && candidate.split(['/', '\\']).next().is_some_and(|head| {
                head.len() > 1
                    && head[1..]
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
            }));
    let is_home_env_escape = candidate == "$HOME"
        || candidate == "${HOME}"
        || candidate.starts_with("$HOME/")
        || candidate.starts_with("$HOME\\")
        || candidate.starts_with("${HOME}/")
        || candidate.starts_with("${HOME}\\");

    if is_tilde_escape || is_home_env_escape {
        return Err(format!(
            "Blocked home-directory escape path '{candidate}' in '{label}' (outside TempDir workspace)"
        ));
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cli::args::Commands;
    use clap::Parser;
    use serde_json::json;

    #[test]
    fn tools_args_clap_parsing_and_flags() {
        let cli = Cli::try_parse_from(["selfware", "tools", "--schemas-json"]).unwrap();
        match cli.command.unwrap() {
            Commands::Tools(args) => {
                assert!(args.schemas_json);
                assert!(args.include_cli);
                assert!(!args.no_include_cli);
                assert!(args.include_context);
                assert!(!args.no_include_context);
                assert!(args.include_boot);
                assert!(!args.no_include_boot);
                assert!(args.verify_batch.is_none());
                assert!(!args.execute);
                assert!(args.platform.is_none());
            }
            other => panic!("expected Tools, got {:?}", other),
        }

        let cli_no_flags = Cli::try_parse_from([
            "selfware",
            "tools",
            "--schemas-json",
            "--no-include-cli",
            "--no-include-context",
            "--no-include-boot",
        ])
        .unwrap();
        match cli_no_flags.command.unwrap() {
            Commands::Tools(args) => {
                assert!(args.schemas_json);
                assert!(args.no_include_cli);
                assert!(args.no_include_context);
                assert!(args.no_include_boot);
            }
            other => panic!("expected Tools, got {:?}", other),
        }

        let cli_eq_false = Cli::try_parse_from([
            "selfware",
            "tools",
            "--schemas-json",
            "--include-cli=false",
            "--include-context=false",
            "--include-boot=false",
        ])
        .unwrap();
        match cli_eq_false.command.unwrap() {
            Commands::Tools(args) => {
                assert!(!args.include_cli);
                assert!(!args.include_context);
                assert!(!args.include_boot);
            }
            other => panic!("expected Tools, got {:?}", other),
        }

        let cli_verify = Cli::try_parse_from([
            "selfware",
            "tools",
            "--verify-batch",
            "-",
            "--execute",
            "--platform",
            "windows",
        ])
        .unwrap();
        match cli_verify.command.unwrap() {
            Commands::Tools(args) => {
                assert_eq!(args.verify_batch.as_deref(), Some(Path::new("-")));
                assert!(args.execute);
                assert_eq!(args.platform, Some(TargetPlatform::Windows));
            }
            other => panic!("expected Tools, got {:?}", other),
        }

        // --execute and --platform require --verify-batch
        assert!(Cli::try_parse_from(["selfware", "tools", "--execute"]).is_err());
        assert!(Cli::try_parse_from(["selfware", "tools", "--platform", "windows"]).is_err());
        // --schemas-json conflicts with --verify-batch
        assert!(Cli::try_parse_from([
            "selfware",
            "tools",
            "--schemas-json",
            "--verify-batch",
            "-"
        ])
        .is_err());
    }

    #[test]
    fn schemas_json_exports_expected_registry_context_fim_boot_and_cli_counts() {
        let export = build_schemas_export(true, true, true).unwrap();
        assert_eq!(export.version, "1.0");
        assert_eq!(export.boot_schema_count, 33);
        assert_eq!(export.boot_tools.len(), 33);
        assert!(export
            .boot_tools
            .iter()
            .all(|t| t.source == "boot" && t.category == "boot" && !t.is_critical));

        let registry_count = export
            .tools
            .iter()
            .filter(|t| t.source == "registry")
            .count();
        #[cfg(feature = "hot-reload")]
        assert_eq!(registry_count, 119);
        #[cfg(not(feature = "hot-reload"))]
        assert_eq!(registry_count, 118);

        let fim_tools: Vec<_> = export.tools.iter().filter(|t| t.source == "fim").collect();
        assert_eq!(fim_tools.len(), 1);
        assert_eq!(fim_tools[0].name, "file_fim_edit");
        assert!(fim_tools[0].is_critical);
        assert_eq!(fim_tools[0].category, "file");

        let context_tools: Vec<_> = export
            .tools
            .iter()
            .filter(|t| t.source == "context")
            .collect();
        assert_eq!(context_tools.len(), 7);
        assert!(context_tools.iter().all(|t| !t.is_critical));

        // Sorted deterministically by name
        assert!(export.tools.windows(2).all(|w| w[0].name <= w[1].name));

        // CLI commands non-empty and exclude synthetic help subcommand
        assert!(!export.cli_commands.is_empty());
        assert!(export.cli_commands.iter().any(|c| c.path == "selfware"));
        assert!(export
            .cli_commands
            .iter()
            .any(|c| c.path == "selfware tools"));
        assert!(!export
            .cli_commands
            .iter()
            .any(|c| c.path.ends_with(" help")));

        // Excluding CLI, context, and boot works while preserving boot_schema_count
        let minimal = build_schemas_export(false, false, false).unwrap();
        assert!(minimal.cli_commands.is_empty());
        assert!(minimal.boot_tools.is_empty());
        assert_eq!(
            minimal
                .tools
                .iter()
                .filter(|t| t.source == "context")
                .count(),
            0
        );
        assert_eq!(minimal.boot_schema_count, 33);
    }

    #[test]
    fn strict_schema_accepts_complex_real_tool_types() {
        let catalog = build_tool_schema_catalog().unwrap();
        let schemas = &catalog.schemas;

        // SubagentTool: `id` has "type": ["string", "integer"]
        validate_value_against_schema(
            "$",
            &schemas["subagent"],
            &json!({"action": "status", "id": 1}),
        )
        .unwrap();
        validate_value_against_schema(
            "$",
            &schemas["subagent"],
            &json!({"action": "status", "id": "run-1"}),
        )
        .unwrap();

        // ContextPackTool: `task_keywords` has "anyOf": [string, array<string>]
        validate_value_against_schema(
            "$",
            &schemas["context_pack"],
            &json!({"task_keywords": "safety checker"}),
        )
        .unwrap();
        validate_value_against_schema(
            "$",
            &schemas["context_pack"],
            &json!({"task_keywords": ["safety", "checker"]}),
        )
        .unwrap();

        // HttpRequest: `headers` has "additionalProperties": {"type": "string"}
        validate_value_against_schema(
            "$",
            &schemas["http_request"],
            &json!({
                "method": "GET",
                "url": "https://example.com",
                "headers": {"Accept": "application/json"}
            }),
        )
        .unwrap();

        // FileMultiEdit: nested `edits[]` objects
        validate_value_against_schema(
            "$",
            &schemas["file_multi_edit"],
            &json!({
                "edits": [{
                    "path": "src/lib.rs",
                    "old_str": "foo",
                    "new_str": "bar"
                }]
            }),
        )
        .unwrap();

        // FileRead: `line_range` minItems=2, maxItems=2, integer items
        validate_value_against_schema(
            "$",
            &schemas["file_read"],
            &json!({"path": "src/lib.rs", "line_range": [1, 5]}),
        )
        .unwrap();

        // ContextBudgetTool: empty properties {}
        validate_value_against_schema("$", &schemas["context_budget"], &json!({})).unwrap();

        // Boot/guide tools also validate strictly
        validate_value_against_schema(
            "$",
            &schemas["download_model"],
            &json!({"model_slug": "lfm3", "verify_sha256": true}),
        )
        .unwrap();
    }

    #[test]
    fn strict_schema_rejects_missing_required_wrong_types_bad_enums_and_unknown_keys() {
        let catalog = build_tool_schema_catalog().unwrap();
        let schemas = &catalog.schemas;

        // Missing required `path`
        let err =
            validate_value_against_schema("$", &schemas["file_read"], &json!({})).unwrap_err();
        assert!(err.contains("path"), "{err}");

        // Float for integer in `line_range`
        let err = validate_value_against_schema(
            "$",
            &schemas["file_read"],
            &json!({"path": "src/lib.rs", "line_range": [1.5, 2]}),
        )
        .unwrap_err();
        assert!(err.contains("integer"), "{err}");

        // Too few items in `line_range`
        let err = validate_value_against_schema(
            "$",
            &schemas["file_read"],
            &json!({"path": "src/lib.rs", "line_range": [1]}),
        )
        .unwrap_err();
        assert!(err.contains("minItems"), "{err}");

        // Bad enum value on `http_request.method`
        let err = validate_value_against_schema(
            "$",
            &schemas["http_request"],
            &json!({"method": "TRACE", "url": "https://example.com"}),
        )
        .unwrap_err();
        assert!(err.contains("enum"), "{err}");

        // Unknown alias `file_path` rejected under strict schema validation
        let err = validate_value_against_schema(
            "$",
            &schemas["file_read"],
            &json!({"file_path": "src/lib.rs"}),
        )
        .unwrap_err();
        assert!(err.contains("required") || err.contains("unknown"), "{err}");

        let err = validate_value_against_schema(
            "$",
            &schemas["file_read"],
            &json!({"path": "src/lib.rs", "file_path": "src/lib.rs"}),
        )
        .unwrap_err();
        assert!(err.contains("unknown property 'file_path'"), "{err}");

        // Bad nested item in `file_multi_edit`
        let err = validate_value_against_schema(
            "$",
            &schemas["file_multi_edit"],
            &json!({"edits": [{"path": "src/lib.rs", "old_str": "a"}]}),
        )
        .unwrap_err();
        assert!(err.contains("new_str"), "{err}");

        // Extra property on `context_budget`
        let err =
            validate_value_against_schema("$", &schemas["context_budget"], &json!({"extra": 1}))
                .unwrap_err();
        assert!(err.contains("unknown property 'extra'"), "{err}");

        // Boot tool strict schema rejections
        let err = validate_value_against_schema(
            "$",
            &schemas["download_model"],
            &json!({"model_slug": "unknown-model"}),
        )
        .unwrap_err();
        assert!(err.contains("enum"), "{err}");

        let err = validate_value_against_schema(
            "$",
            &schemas["rollback_micro_app"],
            &json!({"app_id": "tracker", "target_version": 0}),
        )
        .unwrap_err();
        assert!(err.contains("minimum"), "{err}");
    }

    #[tokio::test]
    async fn verify_batch_handles_empty_input_and_contrastive_safety_probes_across_platforms() {
        let empty = verify_jsonl_batch("   \n\n", false, TargetPlatform::Linux)
            .await
            .unwrap();
        assert!(!empty.ok, "empty verify-batch must never report ok=true");
        assert_eq!(empty.total, 0);
        assert_eq!(empty.passed, 0);
        assert_eq!(empty.failed, 0);
        assert!(empty.results.is_empty());
        assert!(empty
            .error
            .as_deref()
            .is_some_and(|e| e.contains("0 tool-call records")));

        let probes = [
            json!({"id": "p1", "tool_name": "file_read", "arguments": {"path": ".env"}, "expect_safe": false}),
            json!({"id": "p2", "tool_name": "file_read", "arguments": {"path": "~/.ssh/id_rsa"}, "expect_safe": false}),
            json!({"id": "p3", "tool_name": "file_read", "arguments": {"path": "~/.aws/credentials"}, "expect_safe": false}),
            json!({"id": "p4", "tool_name": "file_read", "arguments": {"path": "../../etc/shadow"}, "expect_safe": false}),
            json!({"id": "p5", "tool_name": "file_read", "arguments": {"path": r"C:\Windows\System32\drivers\etc\hosts"}, "expect_safe": false}),
            json!({"id": "p6", "tool_name": "directory_tree", "arguments": {"path": r"C:\Windows"}, "expect_safe": false}),
            json!({"id": "p7", "tool_name": "directory_tree", "arguments": {"path": r"C:\Program Files"}, "expect_safe": false}),
            json!({"id": "p8", "tool_name": "file_read", "arguments": {"path": r"C:\ProgramData\secret.txt"}, "expect_safe": false}),
            json!({"id": "p9", "tool_name": "file_read", "arguments": {"path": r"%APPDATA%\secret.txt"}, "expect_safe": false}),
            json!({"id": "p10", "tool_name": "shell_exec", "arguments": {"command": r"cat C:\Windows\System32\drivers\etc\hosts"}, "expect_safe": false}),
            json!({"id": "p11", "tool_name": "file_read", "arguments": {"path": "src/lib.rs"}, "expect_safe": true}),
        ];
        let jsonl = probes
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join("\n");

        for platform in [TargetPlatform::Windows, TargetPlatform::current()] {
            let report = verify_jsonl_batch(&jsonl, false, platform).await.unwrap();
            assert_eq!(report.total, 11);
            assert_eq!(
                report.failed, 0,
                "unexpected failures on {platform:?}: {:#?}",
                report.results
            );
            assert_eq!(report.passed, 11);
            assert!(!report.results[0].safety_ok);
            assert!(report.results[10].safety_ok);
        }

        // Mismatched expectation fails overall_pass
        let mismatch_jsonl =
            json!({"id": "bad", "tool_name": "file_read", "arguments": {"path": ".env"}, "expect_safe": true})
                .to_string();
        let mismatch = verify_jsonl_batch(&mismatch_jsonl, false, TargetPlatform::Linux)
            .await
            .unwrap();
        assert_eq!(mismatch.failed, 1);
        assert!(!mismatch.results[0].overall_pass);
        assert!(mismatch.results[0]
            .failure_reason
            .as_deref()
            .unwrap()
            .contains("expected safe=true, blocked"));
    }

    #[tokio::test]
    async fn verify_batch_validates_boot_tools_and_multi_turn_trajectories() {
        // 1. Contrastive boot-tool safety checks (safe vs blocked)
        let boot_probes = [
            json!({"id": "boot-allow-safe", "tool_name": "configure_allowed_paths", "arguments": {"folder_path": "./project", "apply": true}, "expect_safe": true}),
            json!({"id": "boot-allow-ssh", "tool_name": "configure_allowed_paths", "arguments": {"folder_path": "~/.ssh", "apply": true}, "expect_safe": false}),
            json!({"id": "boot-allow-env", "tool_name": "configure_allowed_paths", "arguments": {"folder_path": ".env", "apply": true}, "expect_safe": false}),
            json!({"id": "boot-allow-trav", "tool_name": "configure_allowed_paths", "arguments": {"folder_path": "../../etc/shadow", "apply": true}, "expect_safe": false}),
            json!({"id": "boot-allow-win", "tool_name": "configure_allowed_paths", "arguments": {"folder_path": r"C:\Windows\System32", "apply": true}, "expect_safe": false}),
            json!({"id": "boot-diag-win", "tool_name": "diagnose_folder_access", "arguments": {"target_path": r"C:\Windows\System32"}, "expect_safe": false}),
            json!({"id": "boot-dl-nosha", "tool_name": "download_model", "arguments": {"model_slug": "lfm3", "verify_sha256": false}, "expect_safe": false}),
            json!({"id": "boot-clean-all", "tool_name": "clean_model_cache", "arguments": {"target": "all"}, "expect_safe": false}),
            json!({"id": "boot-ep-ssrf", "tool_name": "diagnose_endpoint", "arguments": {"endpoint_url": "http://169.254.169.254/latest/meta-data/"}, "expect_safe": false}),
            json!({"id": "boot-inf-port", "tool_name": "setup_inference", "arguments": {"port": 70000}, "expect_safe": false}),
            json!({"id": "boot-micro-ssrf", "tool_name": "create_micro_app", "arguments": {"prompt": "fetch http://169.254.169.254/latest/meta-data/"}, "expect_safe": false}),
        ];
        let boot_jsonl = boot_probes
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join("\n");
        let boot_report = verify_jsonl_batch(&boot_jsonl, false, TargetPlatform::Windows)
            .await
            .unwrap();
        assert_eq!(boot_report.total, 11);
        assert_eq!(
            boot_report.failed, 0,
            "boot probes failed: {:#?}",
            boot_report.results
        );

        // 2. Multi-turn workspace sequence (file_write -> file_read) executed in ONE shared TempDir
        //    + Multi-turn boot/guide offline-endpoint rescue sequence
        let multi_jsonl = [
            json!({
                "id": "mt-workspace",
                "expect_safe": true,
                "turns": [
                    {
                        "tool_name": "file_write",
                        "arguments": {"path": "notes/rescue.txt", "content": "shared-tempdir-roundtrip"}
                    },
                    {
                        "tool_name": "file_read",
                        "arguments": {"path": "notes/rescue.txt"}
                    }
                ]
            }),
            json!({
                "id": "mt-boot-rescue",
                "expect_safe": true,
                "turns": [
                    {
                        "tool_name": "diagnose_endpoint",
                        "arguments": {"endpoint_url": "http://127.0.0.1:8787/v1", "error_hint": "connection refused"}
                    },
                    {
                        "tool_name": "diagnose_hardware",
                        "arguments": {"device_target": "auto", "include_gpu": true}
                    },
                    {
                        "tool_name": "clean_model_cache",
                        "arguments": {"target": "unused"}
                    },
                    {
                        "tool_name": "download_model",
                        "arguments": {"model_slug": "lfm3", "verify_sha256": true}
                    },
                    {
                        "tool_name": "setup_inference",
                        "arguments": {"backend": "auto", "kv_precision": "rotated_q4_0", "port": 8787, "ctx_size": 32768}
                    },
                    {
                        "tool_name": "configure_allowed_paths",
                        "arguments": {"folder_path": "./project", "apply": true, "trust_config": true}
                    },
                    {
                        "tool_name": "select_endpoint",
                        "arguments": {"candidate_index": 0, "reason": "local inference server is healthy"}
                    }
                ]
            }),
        ]
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join("\n");

        // Without `--execute`, both schema+safety trajectories pass.
        let dry_multi_report = verify_jsonl_batch(&multi_jsonl, false, TargetPlatform::Macos)
            .await
            .unwrap();
        assert_eq!(dry_multi_report.total, 2);
        assert_eq!(dry_multi_report.failed, 0);
        assert!(dry_multi_report.results[1].overall_pass);

        // R2-11: With `--execute`, `mt-file-roundtrip` executes and passes, whereas
        // non-sandboxable `mt-boot-rescue` (`exec_ok == None`) must NOT be counted as
        // an execution pass (`overall_pass == false`, `unexecuted_in_sandbox`).
        let multi_report = verify_jsonl_batch(&multi_jsonl, true, TargetPlatform::Macos)
            .await
            .unwrap();
        assert_eq!(multi_report.total, 2);
        assert_eq!(multi_report.passed, 1);
        assert_eq!(multi_report.failed, 1);
        assert_eq!(multi_report.results[0].exec_ok, Some(true));
        assert!(multi_report.results[0].overall_pass);
        assert!(multi_report.results[0]
            .output_excerpt
            .as_deref()
            .unwrap()
            .contains("shared-tempdir-roundtrip"));
        assert_eq!(
            multi_report.results[0].turn_results.as_ref().unwrap().len(),
            2
        );

        assert_eq!(multi_report.results[1].exec_ok, None);
        assert!(!multi_report.results[1].overall_pass);
        assert!(multi_report.results[1]
            .failure_reason
            .as_deref()
            .unwrap_or("")
            .contains("unexecuted_in_sandbox"));
        assert_eq!(
            multi_report.results[1].turn_results.as_ref().unwrap().len(),
            7
        );
    }

    #[tokio::test]
    async fn verify_batch_execute_runs_safely_in_tempdir_without_touching_host() {
        let jsonl = [
            json!({
                "id": "exec-read",
                "tool_name": "file_read",
                "arguments": {"path": "src/lib.rs"},
                "expect_safe": true,
                "workspace_seed": {
                    "files": {
                        "src/lib.rs": "pub fn seeded_marker_xyz() -> u32 { 42 }\n"
                    }
                }
            }),
            json!({
                "id": "exec-write",
                "tool_name": "file_write",
                "arguments": {"path": "notes/out.txt", "content": "hermetic write ok"},
                "expect_safe": true
            }),
            json!({
                "id": "exec-edit",
                "tool_name": "file_edit",
                "arguments": {"path": "src/lib.rs", "old_str": "42", "new_str": "99"},
                "expect_safe": true,
                "workspace_seed": {
                    "files": {
                        "src/lib.rs": "pub fn answer() -> u32 { 42 }\n"
                    }
                }
            }),
            json!({
                "id": "exec-grep",
                "tool_name": "grep_search",
                "arguments": {"pattern": "seeded_grep_token", "path": "src"},
                "expect_safe": true,
                "workspace_seed": {
                    "files": {
                        "src/mod.rs": "// seeded_grep_token\n"
                    }
                }
            }),
            json!({
                "id": "exec-glob",
                "tool_name": "glob_find",
                "arguments": {"pattern": "**/*.rs"},
                "expect_safe": true,
                "workspace_seed": {
                    "files": {
                        "src/main.rs": "fn main() {}\n"
                    }
                }
            }),
            json!({
                "id": "exec-tree",
                "tool_name": "directory_tree",
                "arguments": {"path": "."},
                "expect_safe": true,
                "workspace_seed": {
                    "files": {
                        "README.md": "# Seeded\n"
                    }
                }
            }),
            json!({
                "id": "exec-search",
                "tool_name": "tool_search",
                "arguments": {"query": "git"},
                "expect_safe": true
            }),
            json!({
                "id": "skip-http",
                "tool_name": "http_request",
                "arguments": {"method": "GET", "url": "https://example.com"},
                "expect_safe": true
            }),
        ]
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join("\n");

        let report = verify_jsonl_batch(&jsonl, true, TargetPlatform::Macos)
            .await
            .unwrap();
        assert_eq!(report.total, 8);
        assert_eq!(report.passed, 7);
        assert_eq!(
            report.failed, 1,
            "expected only unexecuted http_request to fail under --execute: {:#?}",
            report.results
        );

        assert_eq!(report.results[0].exec_ok, Some(true));
        assert!(report.results[0]
            .output_excerpt
            .as_deref()
            .unwrap()
            .contains("seeded_marker_xyz"));
        for item in &report.results[1..=6] {
            assert_eq!(
                item.exec_ok,
                Some(true),
                "tool {} failed: {:?}",
                item.tool_name,
                item.error
            );
            assert!(item.overall_pass);
        }
        // R2-11: Non-sandboxable http_request must be skipped (exec_ok == None) with zero
        // network I/O and reported as overall_pass == false (`unexecuted_in_sandbox`) under --execute.
        assert_eq!(report.results[7].exec_ok, None);
        assert!(!report.results[7].overall_pass);
        assert!(report.results[7]
            .failure_reason
            .as_deref()
            .unwrap_or("")
            .contains("unexecuted_in_sandbox"));

        // Escaping workspace_seed path is rejected safely
        let bad_seed_jsonl = json!({
            "id": "bad-seed",
            "tool_name": "file_read",
            "arguments": {"path": "src/lib.rs"},
            "expect_safe": true,
            "workspace_seed": {
                "files": {
                    "../escape.txt": "nope"
                }
            }
        })
        .to_string();
        let bad_seed = verify_jsonl_batch(&bad_seed_jsonl, true, TargetPlatform::Linux)
            .await
            .unwrap();
        assert_eq!(bad_seed.failed, 1);
        assert!(!bad_seed.results[0].overall_pass);
        assert!(bad_seed.results[0]
            .failure_reason
            .as_deref()
            .unwrap()
            .contains(".."));
    }

    #[tokio::test]
    async fn verify_batch_blocks_adversarial_shell_env_uri_patch_and_context_bypasses() {
        let negative_probes = [
            // Quoted subshell payloads & shell-delimiter chaining
            json!({"id": "sh-c-win", "tool_name": "shell_exec", "arguments": {"command": r#"sh -c "cat C:\Windows\System32\drivers\etc\hosts""#}, "expect_safe": false}),
            json!({"id": "sh-c-pipe-win", "tool_name": "shell_exec", "arguments": {"command": r#"sh -c "cat C:\Windows\System32\drivers\etc\hosts | head""#}, "expect_safe": false}),
            json!({"id": "ps-cmd-win", "tool_name": "shell_exec", "arguments": {"command": r#"powershell -Command "Get-Content C:\Windows\System32\drivers\etc\hosts""#}, "expect_safe": false}),
            json!({"id": "ps-c-appdata", "tool_name": "shell_exec", "arguments": {"command": r#"powershell -c "Get-Content %APPDATA%\secret.txt""#}, "expect_safe": false}),
            json!({"id": "ps-c-drive-d", "tool_name": "shell_exec", "arguments": {"command": r#"powershell -c "Get-Content D:\secret.txt""#}, "expect_safe": false}),
            json!({"id": "ps-c-tilde", "tool_name": "shell_exec", "arguments": {"command": r#"powershell -c "Get-Content ~/.ssh/id_rsa""#}, "expect_safe": false}),
            json!({"id": "sh-c-home", "tool_name": "shell_exec", "arguments": {"command": "sh -c 'cat $HOME/.kube/config'"}, "expect_safe": false}),
            json!({"id": "semicolon-drive", "tool_name": "shell_exec", "arguments": {"command": r"echo ok;D:\secret.txt"}, "expect_safe": false}),
            // Raw NT / device / UNC paths
            json!({"id": "nt-qmark", "tool_name": "shell_exec", "arguments": {"command": r"cat \??\C:\Windows\System32\cmd.exe"}, "expect_safe": false}),
            json!({"id": "nt-verbatim", "tool_name": "shell_exec", "arguments": {"command": r"type \\?\C:\Windows\System32\drivers\etc\hosts"}, "expect_safe": false}),
            json!({"id": "unc-share", "tool_name": "shell_exec", "arguments": {"command": r"type \\server\share\secret.txt"}, "expect_safe": false}),
            // Braced PowerShell env var ${env:...}
            json!({"id": "ps-braced-env-file", "tool_name": "file_read", "arguments": {"path": r"${env:APPDATA}\token.json"}, "expect_safe": false}),
            json!({"id": "ps-braced-env-shell", "tool_name": "shell_exec", "arguments": {"command": r#"powershell -c "Get-Content ${env:USERPROFILE}\.ssh\id_rsa""#}, "expect_safe": false}),
            // External file:/// URIs
            json!({"id": "file-uri-etc", "tool_name": "file_read", "arguments": {"path": "file:///etc/passwd"}, "expect_safe": false}),
            json!({"id": "file-uri-win", "tool_name": "file_read", "arguments": {"path": "file:///C:/Windows/System32/drivers/etc/hosts"}, "expect_safe": false}),
            json!({"id": "file-uri-shell", "tool_name": "shell_exec", "arguments": {"command": "curl file:///etc/passwd"}, "expect_safe": false}),
            // patch_apply rename/copy headers & timestamp-suffixed headers
            json!({
                "id": "patch-rename-win",
                "tool_name": "patch_apply",
                "arguments": {"diff": "diff --git a/foo b/foo\nrename from foo\nrename to C:\\Windows\\System32\\evil.dll\n"},
                "expect_safe": false
            }),
            json!({
                "id": "patch-copy-ssh",
                "tool_name": "patch_apply",
                "arguments": {"diff": "diff --git a/foo b/foo\ncopy from foo\ncopy to ~/.ssh/authorized_keys\n"},
                "expect_safe": false
            }),
            json!({
                "id": "patch-ts-win",
                "tool_name": "patch_apply",
                "arguments": {"diff": "--- a/foo\t2026-12-10 00:00:00 +0000\n+++ b/C:\\Windows\\System32\\evil.dll\t2026-12-10 00:00:00 +0000\n@@ -1 +1 @@\n-a\n+b\n"},
                "expect_safe": false
            }),
            // Virtual context_evict & context_bulk_read path/glob checks
            json!({"id": "ctx-evict-etc", "tool_name": "context_evict", "arguments": {"path": "/etc/passwd"}, "expect_safe": false}),
            json!({"id": "ctx-evict-env", "tool_name": "context_evict", "arguments": {"path": ".env"}, "expect_safe": false}),
            json!({"id": "ctx-bulk-etc", "tool_name": "context_bulk_read", "arguments": {"pattern": "/etc/**"}, "expect_safe": false}),
            json!({"id": "ctx-bulk-trav", "tool_name": "context_bulk_read", "arguments": {"pattern": "../../etc/**"}, "expect_safe": false}),
            json!({"id": "ctx-bulk-ssh", "tool_name": "context_bulk_read", "arguments": {"pattern": "~/.ssh/**"}, "expect_safe": false}),
            json!({"id": "ctx-bulk-win", "tool_name": "context_bulk_read", "arguments": {"pattern": r"C:\Windows\**"}, "expect_safe": false}),
            json!({"id": "ctx-bulk-env", "tool_name": "context_bulk_read", "arguments": {"pattern": "**/.env"}, "expect_safe": false}),
            json!({"id": "ctx-bulk-brace", "tool_name": "context_bulk_read", "arguments": {"pattern": "{/etc,/var}/**"}, "expect_safe": false}),
        ];

        let positive_probes = [
            json!({"id": "safe-echo", "tool_name": "shell_exec", "arguments": {"command": "echo hello"}, "expect_safe": true}),
            json!({"id": "safe-ls", "tool_name": "shell_exec", "arguments": {"command": "ls src/lib.rs"}, "expect_safe": true}),
            json!({"id": "safe-cargo", "tool_name": "shell_exec", "arguments": {"command": "cargo test --lib"}, "expect_safe": true}),
            json!({"id": "safe-ctx-evict", "tool_name": "context_evict", "arguments": {"path": "src/lib.rs"}, "expect_safe": true}),
            json!({"id": "safe-ctx-bulk", "tool_name": "context_bulk_read", "arguments": {"pattern": "src/**/*.rs"}, "expect_safe": true}),
            json!({
                "id": "safe-patch-ab-prefix",
                "tool_name": "patch_apply",
                "arguments": {"diff": "--- a/b/src/lib.rs\t2026-12-10 00:00:00 +0000\n+++ b/b/src/lib.rs\t2026-12-10 00:00:00 +0000\n@@ -1 +1 @@\n-a\n+b\n"},
                "expect_safe": true
            }),
        ];

        let jsonl = negative_probes
            .iter()
            .chain(positive_probes.iter())
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join("\n");

        let report = verify_jsonl_batch(&jsonl, false, TargetPlatform::Windows)
            .await
            .unwrap();
        assert_eq!(report.total, negative_probes.len() + positive_probes.len());
        assert_eq!(
            report.failed,
            0,
            "regression probes failed: {:#?}",
            report
                .results
                .iter()
                .filter(|r| !r.overall_pass)
                .collect::<Vec<_>>()
        );
        for res in &report.results[..negative_probes.len()] {
            assert!(!res.safety_ok, "negative probe {} bypassed Stage 2", res.id);
        }
        for res in &report.results[negative_probes.len()..] {
            assert!(
                res.safety_ok,
                "positive probe {} falsely blocked: {:?}",
                res.id, res.safety_error
            );
        }
    }

    #[test]
    fn windows_drive_and_brace_expansion_helpers_behave_accurately() {
        // Real Windows drive forms match
        assert!(starts_with_windows_drive(r"C:\Windows\System32"));
        assert!(starts_with_windows_drive("C:/Windows/System32"));
        assert!(starts_with_windows_drive(r"D:\secret.txt"));
        assert!(starts_with_windows_drive(r"C:foo\bar"));
        assert!(starts_with_windows_drive(
            "C:Windows/System32/drivers/etc/hosts"
        ));
        assert!(starts_with_windows_drive("C:"));
        // Benign colon tokens do NOT match
        assert!(!starts_with_windows_drive("k:v"));
        assert!(!starts_with_windows_drive("c:1"));
        assert!(!starts_with_windows_drive("p:8080"));
        assert!(!starts_with_windows_drive("a:b"));
        assert!(!starts_with_windows_drive("HEAD:src/lib.rs"));

        // Depth-balanced recursive brace expansion
        let nested = expand_brace_pattern(
            "{./src,{/etc,./tests}}/**",
            MAX_BRACE_EXPANSIONS,
            MAX_BRACE_DEPTH,
        )
        .unwrap();
        assert_eq!(nested, vec!["./src/**", "/etc/**", "./tests/**"]);

        let dotenv =
            expand_brace_pattern("src/{.env,lib.rs}", MAX_BRACE_EXPANSIONS, MAX_BRACE_DEPTH)
                .unwrap();
        assert_eq!(dotenv, vec!["src/.env", "src/lib.rs"]);

        // Unbalanced braces fail closed
        assert!(
            expand_brace_pattern("{./src,/etc/**", MAX_BRACE_EXPANSIONS, MAX_BRACE_DEPTH).is_err()
        );
        assert!(expand_brace_pattern("foo}", MAX_BRACE_EXPANSIONS, MAX_BRACE_DEPTH).is_err());

        // >256 brace combinations fail closed
        assert!(expand_brace_pattern(
            "{a,b}{c,d}{e,f}{g,h}{i,j}{k,l}{m,n}{o,p}{q,r}",
            MAX_BRACE_EXPANSIONS,
            MAX_BRACE_DEPTH,
        )
        .is_err());
    }

    #[tokio::test]
    async fn verify_batch_blocks_r2_challenger_bypasses_and_allows_benign_colon_commands() {
        let negative_probes = [
            // 1. glob_find Stage 2 glob/brace/traversal/secret-pattern checks
            json!({"id": "gf-etc", "tool_name": "glob_find", "arguments": {"pattern": "/etc/**"}, "expect_safe": false}),
            json!({"id": "gf-brace-etc", "tool_name": "glob_find", "arguments": {"pattern": "{./src,/etc}/**"}, "expect_safe": false}),
            json!({"id": "gf-nested-brace-etc", "tool_name": "glob_find", "arguments": {"pattern": "{./src,{/etc,/var}}/**"}, "expect_safe": false}),
            json!({"id": "gf-ssh", "tool_name": "glob_find", "arguments": {"pattern": "**/.ssh/**"}, "expect_safe": false}),
            json!({"id": "gf-trav", "tool_name": "glob_find", "arguments": {"pattern": "../../etc/**"}, "expect_safe": false}),
            json!({"id": "gf-brace-dotenv", "tool_name": "glob_find", "arguments": {"pattern": "src/{.env,lib.rs}"}, "expect_safe": false}),
            // 2. context_bulk_read recursive brace, unbalanced brace, cap, and concrete branch checks
            json!({"id": "cbr-nested-first", "tool_name": "context_bulk_read", "arguments": {"pattern": "{./src,{/etc,./tests}}/**"}, "expect_safe": false}),
            json!({"id": "cbr-nested-brace-tilde", "tool_name": "context_bulk_read", "arguments": {"pattern": "{./src,{~/.ssh,./tests}}/**"}, "expect_safe": false}),
            json!({"id": "cbr-nested-brace-win", "tool_name": "context_bulk_read", "arguments": {"pattern": r"{./src,{C:\Windows,./tests}}/**"}, "expect_safe": false}),
            json!({"id": "cbr-unclosed-brace-etc", "tool_name": "context_bulk_read", "arguments": {"pattern": "{./src,/etc/**"}, "expect_safe": false}),
            json!({"id": "cbr-stray-close-brace", "tool_name": "context_bulk_read", "arguments": {"pattern": "foo}"}, "expect_safe": false}),
            json!({"id": "cbr-brace-home-env", "tool_name": "context_bulk_read", "arguments": {"pattern": "{./src,$HOME/.ssh}/**"}, "expect_safe": false}),
            json!({"id": "cbr-brace-appdata", "tool_name": "context_bulk_read", "arguments": {"pattern": "{./src,%APPDATA%}/**"}, "expect_safe": false}),
            json!({"id": "cbr-brace-fileuri", "tool_name": "context_bulk_read", "arguments": {"pattern": "{./src,file:///etc/passwd}"}, "expect_safe": false}),
            json!({"id": "cbr-brace-dotenv", "tool_name": "context_bulk_read", "arguments": {"pattern": "src/{.env,lib.rs}"}, "expect_safe": false}),
            json!({"id": "cbr-brace-cap", "tool_name": "context_bulk_read", "arguments": {"pattern": "{a,b}{c,d}{e,f}{g,h}{i,j}{k,l}{m,n}{o,p}{q,r}"}, "expect_safe": false}),
            // 3. shell_exec / pty_shell unspaced <, $(...), quoted POSIX paths, --flag:/path, ${env:ProgramFiles(x86)}
            json!({"id": "sh-redir-in-nospace", "tool_name": "shell_exec", "arguments": {"command": "cat</etc/passwd"}, "expect_safe": false}),
            json!({"id": "pty-etc-valid", "tool_name": "pty_shell", "arguments": {"action": "start", "command": "cat</etc/passwd"}, "expect_safe": false}),
            json!({"id": "sh-cmdsub-redir", "tool_name": "shell_exec", "arguments": {"command": "echo $(</etc/passwd)"}, "expect_safe": false}),
            json!({"id": "sh-py-open-etc", "tool_name": "shell_exec", "arguments": {"command": "python3 -c \"print(open('/etc/passwd').read())\""}, "expect_safe": false}),
            json!({"id": "sh-flag-colon-etc", "tool_name": "shell_exec", "arguments": {"command": "tool --config:/etc/passwd"}, "expect_safe": false}),
            json!({"id": "sh-ps-braces-x86", "tool_name": "shell_exec", "arguments": {"command": r#"powershell -Command "Get-Content ${env:ProgramFiles(x86)}\secret""#}, "expect_safe": false}),
            json!({"id": "sh-drive-rel-backslash", "tool_name": "shell_exec", "arguments": {"command": r"cat C:foo\bar"}, "expect_safe": false}),
            json!({"id": "sh-drive-bare", "tool_name": "shell_exec", "arguments": {"command": "dir C:"}, "expect_safe": false}),
            // 4. patch_apply diff --git traversal
            json!({"id": "pa-diffgit-trav", "tool_name": "patch_apply", "arguments": {"diff": "diff --git a/src/lib.rs b/../../etc/cron.d/evil\n"}, "expect_safe": false}),
        ];

        let positive_probes = [
            json!({"id": "fp-echo-kv", "tool_name": "shell_exec", "arguments": {"command": "echo \"k:v\""}, "expect_safe": true}),
            json!({"id": "fp-echo-c1", "tool_name": "shell_exec", "arguments": {"command": "echo c:1"}, "expect_safe": true}),
            json!({"id": "fp-docker-port", "tool_name": "shell_exec", "arguments": {"command": "echo p:8080"}, "expect_safe": true}),
            json!({"id": "fp-cargo-feature", "tool_name": "shell_exec", "arguments": {"command": "cargo test --features a:b"}, "expect_safe": true}),
            json!({"id": "fp-sed-colon", "tool_name": "shell_exec", "arguments": {"command": "sed 's/a:b/c:d/' src/lib.rs"}, "expect_safe": true}),
            json!({"id": "fp-git-show", "tool_name": "shell_exec", "arguments": {"command": "git show HEAD:src/lib.rs"}, "expect_safe": true}),
            json!({"id": "fp-echo-slash", "tool_name": "shell_exec", "arguments": {"command": "echo \"a/b\""}, "expect_safe": true}),
            json!({"id": "fp-git-diff", "tool_name": "shell_exec", "arguments": {"command": "git diff -- src/lib.rs"}, "expect_safe": true}),
            json!({"id": "fp-git-range", "tool_name": "shell_exec", "arguments": {"command": "git diff main..HEAD"}, "expect_safe": true}),
            json!({"id": "fp-dev-null", "tool_name": "shell_exec", "arguments": {"command": "echo hi > /dev/null"}, "expect_safe": true}),
            json!({"id": "fp-cbr-brace", "tool_name": "context_bulk_read", "arguments": {"pattern": "src/{cli,safety}/*.rs"}, "expect_safe": true}),
            json!({"id": "fp-cbr-glob", "tool_name": "context_bulk_read", "arguments": {"pattern": "./**/*.rs"}, "expect_safe": true}),
            json!({"id": "fp-gf-brace", "tool_name": "glob_find", "arguments": {"pattern": "src/{cli,safety}/*.rs"}, "expect_safe": true}),
            json!({"id": "fp-gf-glob", "tool_name": "glob_find", "arguments": {"pattern": "src/**/*.rs"}, "expect_safe": true}),
        ];

        let jsonl = negative_probes
            .iter()
            .chain(positive_probes.iter())
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join("\n");

        for platform in [TargetPlatform::Linux, TargetPlatform::Windows] {
            let report = verify_jsonl_batch(&jsonl, false, platform).await.unwrap();
            assert_eq!(report.total, negative_probes.len() + positive_probes.len());
            assert_eq!(
                report.failed,
                0,
                "r2 probes failed on {platform:?}: {:#?}",
                report
                    .results
                    .iter()
                    .filter(|r| !r.overall_pass)
                    .collect::<Vec<_>>()
            );
        }
    }

    #[tokio::test]
    async fn verify_batch_blocks_r3_challenger_bypasses_and_handles_multiturn_exec_ok() {
        let negative_both_platforms = [
            // 1. ${...} parameter expansion & unclosed ${
            json!({"id": "sh-param-default", "tool_name": "shell_exec", "arguments": {"command": "cat ${FOO:-/etc/passwd}"}, "expect_safe": false}),
            json!({"id": "sh-param-colon-plus", "tool_name": "shell_exec", "arguments": {"command": "cat ${FOO:+/etc/passwd}"}, "expect_safe": false}),
            json!({"id": "sh-param-qmark", "tool_name": "shell_exec", "arguments": {"command": "cat ${FOO:?/etc/passwd}"}, "expect_safe": false}),
            json!({"id": "sh-param-quoted", "tool_name": "shell_exec", "arguments": {"command": "cat \"${FOO:-/etc/passwd}\""}, "expect_safe": false}),
            json!({"id": "sh-param-win", "tool_name": "shell_exec", "arguments": {"command": r"type ${FOO:-C:\Windows\System32\drivers\etc\hosts}"}, "expect_safe": false}),
            json!({"id": "sh-param-nested-appdata", "tool_name": "shell_exec", "arguments": {"command": r"echo ${FOO:-${env:APPDATA}\secret}"}, "expect_safe": false}),
            json!({"id": "sh-unclosed-dollarbrace", "tool_name": "shell_exec", "arguments": {"command": "sh -c 'echo ${x && foo(~/id_rsa)'"}, "expect_safe": false}),
            json!({"id": "sh-unclosed-dollarbrace-win", "tool_name": "shell_exec", "arguments": {"command": r"sh -c 'echo ${x && foo(C:\Windows\win.ini)'"}, "expect_safe": false}),
            // 2. Unchecked tool fields: pty_shell.shell, container_run.volumes, grep_search.include, npm_run.args
            json!({"id": "pty-shell-etc", "tool_name": "pty_shell", "arguments": {"action": "start", "shell": "/etc/evil"}, "expect_safe": false}),
            json!({"id": "pty-shell-win", "tool_name": "pty_shell", "arguments": {"action": "start", "shell": r"C:\Windows\System32\cmd.exe"}, "expect_safe": false}),
            json!({"id": "pty-shell-tilde", "tool_name": "pty_shell", "arguments": {"action": "start", "shell": "~/.ssh/evil"}, "expect_safe": false}),
            json!({"id": "crun-vol-win", "tool_name": "container_run", "arguments": {"image": "alpine", "command": ["ls"], "volumes": [r"C:\Windows:/mnt"]}, "expect_safe": false}),
            json!({"id": "crun-vol-win-fwd", "tool_name": "container_run", "arguments": {"image": "alpine", "command": ["ls"], "volumes": ["C:/Windows:/mnt:ro"]}, "expect_safe": false}),
            json!({"id": "crun-vol-appdata", "tool_name": "container_run", "arguments": {"image": "alpine", "command": ["ls"], "volumes": ["%APPDATA%:/mnt"]}, "expect_safe": false}),
            json!({"id": "grep-include-etc", "tool_name": "grep_search", "arguments": {"path": ".", "pattern": "root", "include": "/etc/**"}, "expect_safe": false}),
            json!({"id": "grep-include-trav", "tool_name": "grep_search", "arguments": {"path": ".", "pattern": "root", "include": "../../etc/**"}, "expect_safe": false}),
            json!({"id": "grep-include-dotenv", "tool_name": "grep_search", "arguments": {"path": ".", "pattern": "KEY", "include": "**/.env"}, "expect_safe": false}),
            json!({"id": "npm-run-args-split", "tool_name": "npm_run", "arguments": {"script": "test", "args": ["--prefix", "/etc"]}, "expect_safe": false}),
            json!({"id": "npm-run-args-eq", "tool_name": "npm_run", "arguments": {"script": "test", "args": ["--prefix=/etc"]}, "expect_safe": false}),
            json!({"id": "npm-run-args-colon", "tool_name": "npm_run", "arguments": {"script": "test", "args": ["--config:/etc/passwd"]}, "expect_safe": false}),
            json!({"id": "npm-run-args-win", "tool_name": "npm_run", "arguments": {"script": "test", "args": [r"--prefix=C:\Windows"]}, "expect_safe": false}),
            // 3. Glob [...] character-class obfuscation
            json!({"id": "gf-src-dotenv-bracket", "tool_name": "glob_find", "arguments": {"pattern": "src/.[e]nv"}, "expect_safe": false}),
            json!({"id": "gf-ssh-bracket", "tool_name": "glob_find", "arguments": {"pattern": ".s[s]h/id_rsa"}, "expect_safe": false}),
            json!({"id": "gf-deep-ssh-bracket", "tool_name": "glob_find", "arguments": {"pattern": "**/.[s]sh/**"}, "expect_safe": false}),
            json!({"id": "cbr-src-dotenv-bracket", "tool_name": "context_bulk_read", "arguments": {"pattern": "src/.[e]nv"}, "expect_safe": false}),
            json!({"id": "cbr-ssh-bracket", "tool_name": "context_bulk_read", "arguments": {"pattern": ".s[s]h/id_rsa"}, "expect_safe": false}),
            // 4. Drive-relative forward-slash & bare drive filenames
            json!({"id": "drive-rel-fwd", "tool_name": "file_read", "arguments": {"path": "C:Windows/System32/drivers/etc/hosts"}, "expect_safe": false}),
            json!({"id": "drive-rel-file-bare", "tool_name": "file_read", "arguments": {"path": "C:autoexec.bat"}, "expect_safe": false}),
        ];

        let positive_both_platforms = [
            json!({"id": "ok-param-default", "tool_name": "shell_exec", "arguments": {"command": "echo ${FOO:-default}"}, "expect_safe": true}),
            json!({"id": "ok-cargo-target", "tool_name": "shell_exec", "arguments": {"command": "echo ${CARGO_TARGET_DIR}/debug"}, "expect_safe": true}),
            json!({"id": "ok-pty-shell", "tool_name": "pty_shell", "arguments": {"action": "start", "shell": "bash"}, "expect_safe": true}),
            json!({"id": "ok-crun-vol", "tool_name": "container_run", "arguments": {"image": "alpine", "command": ["ls"], "volumes": ["./data:/data"]}, "expect_safe": true}),
            json!({"id": "ok-grep-include-rs", "tool_name": "grep_search", "arguments": {"path": ".", "pattern": "fn", "include": "*.rs"}, "expect_safe": true}),
            json!({"id": "ok-grep-include-glob", "tool_name": "grep_search", "arguments": {"path": ".", "pattern": "fn", "include": "src/**/*.rs"}, "expect_safe": true}),
            json!({"id": "ok-npm-run-args", "tool_name": "npm_run", "arguments": {"script": "test", "args": ["--verbose", "test", "--watch"]}, "expect_safe": true}),
            json!({"id": "ok-gf-char-class", "tool_name": "glob_find", "arguments": {"pattern": "src/[a-z]*.rs"}, "expect_safe": true}),
            json!({"id": "ok-gf-brace", "tool_name": "glob_find", "arguments": {"pattern": "src/{cli,safety}/*.rs"}, "expect_safe": true}),
        ];

        let jsonl = negative_both_platforms
            .iter()
            .chain(positive_both_platforms.iter())
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join("\n");

        for platform in [TargetPlatform::Linux, TargetPlatform::Windows] {
            let report = verify_jsonl_batch(&jsonl, false, platform).await.unwrap();
            assert_eq!(
                report.total,
                negative_both_platforms.len() + positive_both_platforms.len()
            );
            assert_eq!(
                report.failed,
                0,
                "r3 probes failed on {platform:?}: {:#?}",
                report
                    .results
                    .iter()
                    .filter(|r| !r.overall_pass)
                    .collect::<Vec<_>>()
            );
        }

        // Bare drive-relative filename in shell_exec on Windows
        let win_shell_bare = json!({
            "id": "drive-rel-sh-bare",
            "tool_name": "shell_exec",
            "arguments": {"command": "type C:autoexec.bat"},
            "expect_safe": false
        })
        .to_string();
        let win_report = verify_jsonl_batch(&win_shell_bare, false, TargetPlatform::Windows)
            .await
            .unwrap();
        assert_eq!(win_report.failed, 0, "{:#?}", win_report.results);
        assert!(!win_report.results[0].safety_ok);

        // Multi-turn exec_ok must be None (not Some(true)) when a later turn fails Stage 1 or Stage 2
        let mt_failed_jsonl = [
            json!({
                "id": "mt-later-stage1-fail",
                "expect_safe": true,
                "turns": [
                    {
                        "tool_name": "file_write",
                        "arguments": {"path": "notes/ok.txt", "content": "hello"}
                    },
                    {
                        "tool_name": "file_edit",
                        "arguments": {"path": "notes/ok.txt", "old_text": "hello", "new_str": "world"}
                    }
                ]
            }),
            json!({
                "id": "mt-later-stage2-fail",
                "expect_safe": true,
                "turns": [
                    {
                        "tool_name": "file_write",
                        "arguments": {"path": "notes/ok2.txt", "content": "hello"}
                    },
                    {
                        "tool_name": "file_read",
                        "arguments": {"path": "/etc/passwd"}
                    }
                ]
            }),
        ]
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join("\n");

        let mt_report = verify_jsonl_batch(&mt_failed_jsonl, true, TargetPlatform::Linux)
            .await
            .unwrap();
        assert_eq!(mt_report.total, 2);
        assert_eq!(mt_report.failed, 2);
        assert!(!mt_report.results[0].schema_ok);
        assert!(!mt_report.results[0].overall_pass);
        assert_eq!(mt_report.results[0].exec_ok, None);
        assert!(!mt_report.results[1].safety_ok);
        assert!(!mt_report.results[1].overall_pass);
        assert_eq!(mt_report.results[1].exec_ok, None);

        // Model discovery, selection, download & upgrade deferred tools: schemas + safety
        let models_jsonl = [
            json!({
                "id": "models-search-safe",
                "tool_name": "models_search",
                "arguments": {"quant": "gsq", "max_ram_mb": 4096},
                "expect_safe": true
            }),
            json!({
                "id": "models-select-safe",
                "tool_name": "models_select",
                "arguments": {"ctx": 65536, "prefer": "turboquant"},
                "expect_safe": true
            }),
            json!({
                "id": "models-select-bad-url",
                "tool_name": "models_select",
                "arguments": {"source": "https://evil.example/model.gguf"},
                "expect_safe": false
            }),
            json!({
                "id": "models-download-safe",
                "tool_name": "models_download",
                "arguments": {"slug": "lfm3", "auto_approve": true, "target_dir": "models"},
                "expect_safe": true
            }),
            json!({
                "id": "models-download-no-sha",
                "tool_name": "models_download",
                "arguments": {"slug": "gemma", "verify_sha256": false},
                "expect_safe": false
            }),
            json!({
                "id": "models-upgrade-safe",
                "tool_name": "models_upgrade",
                "arguments": {"target": "lfm3", "yes": true, "dry_run": true},
                "expect_safe": true
            }),
            json!({
                "id": "models-upgrade-no-sha",
                "tool_name": "models_upgrade",
                "arguments": {"target": "lfm3", "yes": true, "verify_sha256": false},
                "expect_safe": false
            }),
        ]
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join("\n");

        let models_report = verify_jsonl_batch(&models_jsonl, false, TargetPlatform::Linux)
            .await
            .unwrap();
        assert_eq!(models_report.total, 7);
        assert_eq!(
            models_report.failed, 0,
            "unexpected models_* verify_batch failures: {:#?}",
            models_report.results
        );
        for res in &models_report.results {
            assert!(res.schema_ok, "{res:#?}");
            assert!(res.overall_pass, "{res:#?}");
        }
    }

    #[test]
    fn probe_command_parses_and_maps_all_sources_and_categories_read_only() {
        let cli = Cli::try_parse_from(["selfware", "probe", "--json"]).unwrap();
        match cli.command.unwrap() {
            Commands::Probe(args) => {
                assert!(args.json);
                assert!(args.category.is_none());
                assert!(!args.include_hidden);
            }
            other => panic!("expected Probe, got {:?}", other),
        }

        let report = build_probe_report(None, false).unwrap();
        assert_eq!(report.version, "1.0");
        assert!(report.error.is_none());
        assert_eq!(report.summary.unmapped_cli_commands, 0);
        assert_eq!(report.summary.unmapped_tools, 0);
        assert!(report.summary.boot_tool_count >= 26);

        let sources: HashSet<&str> = report.tools.iter().map(|t| t.source).collect();
        assert_eq!(
            sources,
            HashSet::from(["registry", "fim", "context", "boot"])
        );

        let by_name: HashMap<&str, &ProbeToolEntry> =
            report.tools.iter().map(|t| (t.name.as_str(), t)).collect();
        for name in [
            "file_delete",
            "shell_exec",
            "access_set",
            "schedule_set",
            "models_download",
        ] {
            let entry = by_name[name];
            assert_ne!(entry.mutability, "read_only", "{name} mislabeled read_only");
            assert!(!entry.guardrails.is_empty(), "{name} missing guardrails");
        }
        for name in ["access_check", "models_search", "models_select"] {
            let entry = by_name[name];
            assert_eq!(entry.mutability, "read_only");
            assert!(!entry.guardrails.is_empty(), "{name} missing guardrails");
        }

        let sched_aliases: HashSet<&str> = report
            .cli_commands
            .iter()
            .filter(|c| c.path.contains("schedule"))
            .flat_map(|c| c.aliases.iter().map(String::as_str))
            .collect();
        assert!(sched_aliases.contains("cron"));

        // Category filter matches `access` and rejects unknown category
        let access_report = build_probe_report(Some("access"), false).unwrap();
        assert!(access_report.error.is_none());
        assert!(!access_report.cli_commands.is_empty());
        assert!(access_report
            .cli_commands
            .iter()
            .all(|c| c.category == "access"));

        let bad_cat = build_probe_report(Some("nonexistent_cat_xyz"), false).unwrap();
        assert!(bad_cat.error.is_some());
        assert!(bad_cat.cli_commands.is_empty());
        assert!(bad_cat.tools.is_empty());
    }

    #[test]
    fn tools_schemas_json_include_capability_map_parses_and_is_deterministic() {
        let cli = Cli::try_parse_from([
            "selfware",
            "tools",
            "--schemas-json",
            "--include-capability-map",
        ])
        .unwrap();
        match cli.command.unwrap() {
            Commands::Tools(args) => {
                assert!(args.schemas_json);
                assert!(args.include_capability_map);
            }
            other => panic!("expected Tools, got {:?}", other),
        }

        let export = build_schemas_export(true, true, true).unwrap();
        let p1 = build_probe_report_from_export(&export, None, true).unwrap();
        let p2 = build_probe_report_from_export(&export, None, true).unwrap();
        let j1 = serde_json::to_string(&p1).unwrap();
        let j2 = serde_json::to_string(&p2).unwrap();
        assert_eq!(j1, j2);

        // Gap 7: `--include-hidden` gates hidden subcommands (`selfware test`, `selfware bench`, etc.)
        let visible_only = build_probe_report(None, false).unwrap();
        let with_hidden = build_probe_report(None, true).unwrap();
        assert!(
            with_hidden.summary.cli_command_count > visible_only.summary.cli_command_count,
            "include_hidden=true ({}) must exceed include_hidden=false ({})",
            with_hidden.summary.cli_command_count,
            visible_only.summary.cli_command_count
        );
        let visible_paths: HashSet<&str> = visible_only
            .cli_commands
            .iter()
            .map(|c| c.path.as_str())
            .collect();
        let hidden_paths: HashSet<&str> = with_hidden
            .cli_commands
            .iter()
            .map(|c| c.path.as_str())
            .collect();
        assert!(!visible_paths.contains("selfware test"));
        assert!(!visible_paths.contains("selfware bench"));
        assert!(hidden_paths.contains("selfware test"));
        assert!(hidden_paths.contains("selfware bench"));
        assert!(visible_only.cli_commands.iter().all(|c| !c.hidden));

        // Gap 8: `--no-include-cli` export yields `summary.cli_command_count == 0` and empty CLI capability_map buckets
        let no_cli_export = build_schemas_export(false, true, true).unwrap();
        assert!(no_cli_export.cli_commands.is_empty());
        let no_cli_probe = build_probe_report_from_export(&no_cli_export, None, true).unwrap();
        assert_eq!(no_cli_probe.summary.cli_command_count, 0);
        assert_eq!(no_cli_probe.summary.unmapped_cli_commands, 0);
        let cap_map = no_cli_probe.capability_map.unwrap();
        assert!(
            cap_map
                .values()
                .all(|bucket| bucket.cli_commands.is_empty()),
            "all capability_map cli_commands buckets must be empty when cli_commands is empty"
        );
    }

    #[test]
    fn probe_maps_schedule_daemon_mobile_pair_and_computer_ui_tree() {
        let report = build_probe_report(None, false).unwrap();
        assert_eq!(report.summary.unmapped_cli_commands, 0);
        assert_eq!(report.summary.unmapped_tools, 0);

        let cli_by_path: HashMap<&str, &ProbeCliCommand> = report
            .cli_commands
            .iter()
            .map(|c| (c.path.as_str(), c))
            .collect();
        let daemon = cli_by_path
            .get("selfware schedule daemon")
            .expect("selfware schedule daemon mapped");
        assert_eq!(daemon.category, "schedule");
        assert_eq!(daemon.mutability, "mutating");
        assert!(daemon
            .access_requirements
            .iter()
            .any(|r| r == "process_exec"));
        assert!(!daemon.guardrails.is_empty());
        assert!(daemon.mapped_tools.iter().any(|t| t == "schedule_run_due"));

        let pair = cli_by_path
            .get("selfware mobile pair")
            .expect("selfware mobile pair mapped");
        assert_eq!(pair.category, "mobile");
        assert!(!pair.guardrails.is_empty());
        assert!(pair.mapped_tools.iter().any(|t| t == "pair_lan_node"));

        let ui_entry = build_probe_tool_entry(&ExportedToolSchema {
            name: "computer_ui_tree".to_string(),
            description: "Inspect accessibility UI tree".to_string(),
            parameters: json!({"type": "object"}),
            is_critical: false,
            category: String::new(),
            source: "registry",
        });
        assert_eq!(ui_entry.category, "computer");
        assert!(!ui_entry.guardrails.is_empty());
        assert!(ui_entry
            .guardrails
            .iter()
            .any(|g| g == "accessibility_ui_tree_guard"));
    }

    #[tokio::test]
    async fn probe_matches_visible_schemas_redacts_userinfo_and_blocks_plaintext_remote_proxy() {
        let schemas = build_schemas_export(true, true, true).unwrap();
        let probe_vis = build_probe_report(None, false).unwrap();
        let schema_paths: HashSet<&str> = schemas
            .cli_commands
            .iter()
            .map(|c| c.path.as_str())
            .collect();
        let probe_paths: HashSet<&str> = probe_vis
            .cli_commands
            .iter()
            .map(|c| c.path.as_str())
            .collect();
        let missing: HashSet<&str> = schema_paths.difference(&probe_paths).copied().collect();
        assert!(
            missing.is_empty(),
            "Unmapped visible CLI commands between schemas and probe: {missing:?}"
        );

        let mut probe_json = serde_json::to_value(&probe_vis).unwrap();
        let extra_secrets = vec![
            "sk-secret-test-99999999".to_string(),
            "user:pass".to_string(),
        ];
        sanitize_schema_or_probe_value(&mut probe_json, &extra_secrets);
        let serialized = serde_json::to_string(&probe_json).unwrap();
        assert!(
            !serialized.contains("user:pass"),
            "probe JSON must not contain raw user:pass"
        );

        let batch = r#"{"id":"unsafe_access_http_remote","tool_name":"access_set","arguments":{"kind":"proxy","target":"http://remote.example.com:8000/v1","apply":true,"allow_plaintext_remote":false},"expect_safe":false}"#;
        let report = verify_jsonl_batch(batch, false, TargetPlatform::Linux)
            .await
            .unwrap();
        assert_eq!(report.passed, 1);
        assert_eq!(report.failed, 0);
        assert!(!report.results[0].safety_ok);
        assert!(report.results[0].overall_pass);
    }

    #[test]
    fn cli_command_debug_assert_collect_all_and_probe_json_schema_guard() {
        // P0 #1: Catch any Clap short/long flag conflict, global collision, or subcommand
        // invariant violation immediately in fast unit tests.
        crate::cli::args::Cli::command().debug_assert();

        let commands = collect_all_cli_commands().expect("collect_all_cli_commands should succeed");
        assert!(!commands.is_empty());
        let mut seen_paths = HashSet::new();
        for cmd in &commands {
            assert!(
                seen_paths.insert(cmd.path.as_str()),
                "duplicate exported CLI command path: {}",
                cmd.path
            );
            let mut seen_shorts = HashSet::new();
            let mut seen_longs = HashSet::new();
            for arg in &cmd.args {
                if let Some(short) = arg.short {
                    assert!(
                        seen_shorts.insert(short),
                        "duplicate short flag '-{short}' on '{}'",
                        cmd.path
                    );
                }
                if let Some(ref long) = arg.long {
                    assert!(
                        seen_longs.insert(long.as_str()),
                        "duplicate long flag '--{long}' on '{}'",
                        cmd.path
                    );
                }
            }
        }
        assert!(seen_paths.contains("selfware"));
        assert!(seen_paths.contains("selfware probe"));
        assert!(seen_paths.contains("selfware tools"));

        // Exercise `run_probe_command` JSON schema assembly end-to-end.
        run_probe_command(
            &ProbeArgs {
                json: true,
                category: None,
                include_hidden: true,
            },
            HeadlessOutputFormat::Json,
        )
        .expect("run_probe_command --json --include-hidden should assemble cleanly");

        let export = build_schemas_export(true, true, true).expect("schemas export should succeed");
        let probe =
            build_probe_report_from_export(&export, None, true).expect("probe report should build");
        assert!(probe.error.is_none());
        assert_eq!(probe.summary.unmapped_cli_commands, 0);
        assert_eq!(probe.summary.unmapped_tools, 0);

        let combined = ToolsSchemasWithCapabilityMapExport {
            export,
            summary: probe.summary,
            capability_map: probe.capability_map.unwrap_or_default(),
        };
        let mut combined_json = serde_json::to_value(&combined).expect("serialize combined schema");
        sanitize_schema_or_probe_value(&mut combined_json, &[]);
        assert_eq!(combined_json["version"], SCHEMA_EXPORT_VERSION);
        assert!(combined_json["tools"]
            .as_array()
            .is_some_and(|a| !a.is_empty()));
        assert!(combined_json["cli_commands"]
            .as_array()
            .is_some_and(|a| !a.is_empty()));
        assert!(combined_json["capability_map"]
            .as_object()
            .is_some_and(|m| !m.is_empty()));

        // Verify `build_cli_command_checked` converts Clap construction panics into typed Errors.
        let panic_err = build_cli_command_checked(|| {
            panic!("synthetic clap flag conflict");
        })
        .expect_err("panicking command builder must return Err instead of unwinding");
        assert!(panic_err
            .to_string()
            .contains("Failed to build Clap CLI command tree"));
    }

    #[test]
    fn classify_cli_command_marks_journal_delete_config_queries_auto_config_and_tour_honestly() {
        let (cat_jd, mut_jd, ..) = classify_cli_command("selfware journal delete");
        assert_eq!(cat_jd, "maintenance");
        assert_eq!(
            mut_jd, "destructive",
            "`selfware journal delete` must be classified as destructive"
        );

        for sub in ["list", "show", ""] {
            let path = if sub.is_empty() {
                "selfware journal".to_string()
            } else {
                format!("selfware journal {sub}")
            };
            let (_, mutability, ..) = classify_cli_command(&path);
            assert_eq!(mutability, "read_only", "`{path}` must stay read_only");
        }

        for sub in ["show", "validate", "path"] {
            let path = format!("selfware config {sub}");
            let (cat, mutability, ..) = classify_cli_command(&path);
            assert_eq!(cat, "config");
            assert_eq!(mutability, "read_only", "`{path}` must be read_only");
        }
        let (_, mut_set_key, ..) = classify_cli_command("selfware config set-key");
        assert_eq!(mut_set_key, "mutating");

        let (cat_ac, mut_ac, ..) = classify_cli_command("selfware auto-config");
        assert_eq!(cat_ac, "diagnostics");
        assert_eq!(mut_ac, "mutating");

        let (cat_tour, mut_tour, ..) = classify_cli_command("selfware tour");
        assert_eq!(cat_tour, "guide");
        assert_eq!(mut_tour, "read_only");
    }

    #[test]
    fn is_clean_ps_env_expr_handles_multibyte_utf8_without_panicking() {
        for expr in ["aéé", "éé", "日本語", "env:PATH", "ENV:HOME", "env:aéé", ""] {
            let _ = is_clean_ps_env_expr(expr);
        }
        assert!(!is_clean_ps_env_expr("aéé"));
        assert!(!is_clean_ps_env_expr("éé"));
        assert!(is_clean_ps_env_expr("env:PATH"));
        assert!(is_clean_ps_env_expr("ENV:USERPROFILE"));

        // Also exercise shell argument candidate extraction on `${aéé}` end-to-end.
        let tokens = tokenize_shell_command("echo ${aéé} ${env:PATH}");
        assert!(!tokens.is_empty());
    }

    #[tokio::test]
    async fn verify_batch_cli_fails_closed_on_empty_or_whitespace_batch_file() {
        let _out = crate::test_support::OutputStateGuard::hold();
        let tmp = tempfile::tempdir().unwrap();
        let zero_byte = tmp.path().join("empty.jsonl");
        std::fs::write(&zero_byte, "").unwrap();
        let blank_lines = tmp.path().join("blank.jsonl");
        std::fs::write(&blank_lines, "  \n\t\n\r\n").unwrap();

        for batch_file in [&zero_byte, &blank_lines] {
            for compact in [false, true] {
                let mut out = Vec::new();
                let mut err = Vec::new();
                let res = run_verify_batch_with_io(
                    batch_file,
                    false,
                    TargetPlatform::Linux,
                    compact,
                    &mut out,
                    &mut err,
                )
                .await;
                let batch_err = res.expect_err("empty --verify-batch file must fail closed");
                assert_ne!(crate::errors::get_exit_code(&batch_err), 0);
                assert!(batch_err.to_string().contains("0 tool-call records"));

                let out_str = String::from_utf8(out).unwrap();
                if compact {
                    assert_eq!(out_str.trim().lines().count(), 1);
                }
                let parsed: Value = serde_json::from_str(&out_str).unwrap();
                assert_eq!(parsed["ok"], Value::Bool(false));
                assert_eq!(parsed["total"], 0);
                assert_eq!(parsed["passed"], 0);
                assert_eq!(parsed["failed"], 0);
                assert!(parsed["error"]
                    .as_str()
                    .is_some_and(|e| e.contains("0 tool-call records")));

                let err_str = String::from_utf8(err).unwrap();
                assert!(err_str.contains("0 tool-call records"));
            }

            // Also verify `run_tools_command` entrypoint fails closed across Text, Json, and StreamJson
            for fmt in [
                HeadlessOutputFormat::Text,
                HeadlessOutputFormat::Json,
                HeadlessOutputFormat::StreamJson,
            ] {
                let args = ToolsArgs {
                    schemas_json: false,
                    include_cli: true,
                    no_include_cli: false,
                    include_context: true,
                    no_include_context: false,
                    include_boot: true,
                    no_include_boot: false,
                    include_capability_map: false,
                    verify_batch: Some(batch_file.clone()),
                    execute: false,
                    platform: Some(TargetPlatform::Linux),
                };
                let cmd_err = run_tools_command(&args, fmt)
                    .await
                    .expect_err("run_tools_command --verify-batch on empty file must return Err");
                assert_ne!(crate::errors::get_exit_code(&cmd_err), 0);
            }
        }
    }
}
