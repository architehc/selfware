//! Pre-config cronjob and scheduled-function management (`selfware schedule`,
//! `selfware cron`, `schedule_*` tools, and FunctionGemma `boot_tools`).
//!
//! Provides a pure-Rust 5-field POSIX cron parser & evaluator ([`cron`]), a
//! symlink-safe atomic JSON store ([`store`]), duplicate/overlap conflict
//! detection, workdir & command persistence guardrails, and a killswitch-gated
//! non-blocking runner ([`runner`]).

pub mod cron;
pub mod runner;
pub mod store;

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Component, Path, PathBuf};

use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};

use crate::access::AccessConfigContext;
use crate::boot::chat::{resolve_folder_target_path, resolve_os_path_with_symlinks};
use crate::config::safety::{default_allowed_paths, union_with_default_denied_paths};
use crate::config::trust::TrustState;
use crate::config::SafetyConfig;
use crate::safety::checker::{to_glob_form, DENIED_GLOB_MATCH_OPTIONS};
use crate::safety::functiongemma_guardrail::{
    is_disallowed_allowlist_target, overlaps_default_denied_path,
};
use crate::safety::redact::redact_secrets;
use crate::safety::SafetyChecker;
use crate::tools::find_dangerous_shell_pattern;

use self::cron::{parse_cron, CronExpr};
pub use self::runner::{
    run_due_schedules, run_due_schedules_with_executor, run_schedule_daemon,
    AgentScheduleTaskExecutor, ScheduleDaemonOptions, ScheduleDaemonReport, ScheduleTaskExecutor,
    ScheduleTaskOutcome, ScheduleTaskRequest,
};
use self::store::{load_store, resolve_store_path, save_store, ScheduleStoreFile};

const MAX_JOB_NAME_LEN: usize = 128;
const MAX_COMMAND_OR_TASK_LEN: usize = 10_000;
const OVERLAP_WINDOW_DAYS: i64 = 7;
const OVERLAP_SAMPLE_COUNT: usize = 64;

fn default_true() -> bool {
    true
}

fn is_zero_u32(v: &u32) -> bool {
    *v == 0
}

/// Optional event condition gating a scheduled job's execution.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum EventTrigger {
    /// Fires when matching regular files under `dir` change since the last baseline.
    FileModified {
        dir: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        glob: Option<String>,
    },
    /// Fires when AC / mains power transitions to connected.
    PowerAcConnected,
    /// Fires when the git repository `HEAD` commit in `workdir` changes.
    GitHeadChanged,
}

/// Result of evaluating an [`EventTrigger`] against current workspace/system state.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct EventTriggerEvaluation {
    pub triggered: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fingerprint: Option<String>,
    pub detail: String,
}

/// Persisted scheduled job entry inside `schedules.json`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ScheduleEntry {
    pub id: String,
    pub name: String,
    pub cron: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task: Option<String>,
    pub workdir: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub event_trigger: Option<EventTrigger>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_trigger_fingerprint: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub notify: bool,
    pub created_at: String,
    pub updated_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_run_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_status: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_exit_code: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_spawn_error_at: Option<String>,
    #[serde(default, skip_serializing_if = "is_zero_u32")]
    pub spawn_retry_count: u32,
}

/// Structured outcome status for schedule reports.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScheduleStatus {
    Ok,
    BlockedByGuardrail,
    InvalidInput,
    NotFound,
    Conflict,
    DryRunPlanned,
    ExecutionFailed,
}

/// Kind of duplicate or overlapping schedule conflict detected.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConflictKind {
    DuplicateName,
    DuplicateJob,
    OverlappingSchedule,
}

/// Diagnostic conflict entry surfaced by `check`, `add`, `update`, and `set`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ScheduleConflict {
    pub kind: ConflictKind,
    pub existing_id: String,
    pub existing_name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub overlap_at: Option<String>,
    pub detail: String,
}

/// Execution context for schedule CLI and tool operations.
#[derive(Debug, Clone)]
pub struct ScheduleContext {
    pub cwd: PathBuf,
    pub explicit_config: Option<PathBuf>,
    pub store_path: Option<PathBuf>,
    pub home_override: Option<PathBuf>,
    pub trust_file_override: Option<PathBuf>,
    pub env_override: Option<BTreeMap<String, String>>,
    pub allowed_paths_override: Option<Vec<String>>,
    pub sandbox_override: Option<bool>,
    pub sandbox_image_override: Option<String>,
    pub timeout_secs: u64,
}

impl ScheduleContext {
    pub fn for_cwd(cwd: PathBuf) -> Self {
        Self {
            cwd,
            explicit_config: None,
            store_path: None,
            home_override: None,
            trust_file_override: None,
            env_override: None,
            allowed_paths_override: None,
            sandbox_override: None,
            sandbox_image_override: None,
            timeout_secs: 60,
        }
    }
}

/// Request parameters for `schedule check`.
#[derive(Debug, Clone, Default)]
pub struct ScheduleCheckRequest {
    pub id_or_expr: Option<String>,
    pub expr: Option<String>,
    pub command: Option<String>,
    pub task: Option<String>,
    pub workdir: Option<String>,
    pub name: Option<String>,
}

/// Request parameters for `schedule add` / `schedule_set`.
#[derive(Debug, Clone)]
pub struct ScheduleAddRequest {
    pub name: String,
    pub cron: String,
    pub command: Option<String>,
    pub task: Option<String>,
    pub workdir: Option<String>,
    pub enabled: bool,
}

/// Request parameters for `schedule update`.
#[derive(Debug, Clone, Default)]
pub struct ScheduleUpdateRequest {
    pub id: String,
    pub name: Option<String>,
    pub cron: Option<String>,
    pub command: Option<String>,
    pub task: Option<String>,
    pub workdir: Option<String>,
    pub enabled: Option<bool>,
}

/// Report returned by `schedule list` / `schedule_list`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScheduleListReport {
    pub ok: bool,
    pub status: ScheduleStatus,
    pub store_path: String,
    pub count: usize,
    pub jobs: Vec<ScheduleEntry>,
    pub guardrails_triggered: Vec<String>,
    pub remediation: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

impl ScheduleListReport {
    pub fn redacted(mut self) -> Self {
        self.error = self.error.map(|e| redact_secrets(&e).into_owned());
        self.remediation = self
            .remediation
            .into_iter()
            .map(|r| redact_secrets(&r).into_owned())
            .collect();
        for job in &mut self.jobs {
            redact_entry(job);
        }
        self
    }

    pub fn is_safety_refusal(&self) -> bool {
        !self.ok
            && (self.status == ScheduleStatus::BlockedByGuardrail
                || !self.guardrails_triggered.is_empty())
    }
}

/// Report returned by `schedule check` / `schedule_check`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScheduleCheckReport {
    pub ok: bool,
    pub status: ScheduleStatus,
    pub valid: bool,
    pub cron: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub normalized_cron: Option<String>,
    pub workdir_valid: bool,
    pub command_valid: bool,
    pub next_runs: Vec<String>,
    pub conflicts: Vec<ScheduleConflict>,
    pub duplicates: Vec<ScheduleConflict>,
    pub overlaps: Vec<ScheduleConflict>,
    pub guardrails_triggered: Vec<String>,
    pub remediation: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

impl ScheduleCheckReport {
    pub fn redacted(mut self) -> Self {
        self.error = self.error.map(|e| redact_secrets(&e).into_owned());
        self.remediation = self
            .remediation
            .into_iter()
            .map(|r| redact_secrets(&r).into_owned())
            .collect();
        for c in &mut self.conflicts {
            c.detail = redact_secrets(&c.detail).into_owned();
        }
        for c in &mut self.duplicates {
            c.detail = redact_secrets(&c.detail).into_owned();
        }
        for c in &mut self.overlaps {
            c.detail = redact_secrets(&c.detail).into_owned();
        }
        self
    }

    pub fn is_safety_refusal(&self) -> bool {
        !self.ok
            && (self.status == ScheduleStatus::BlockedByGuardrail
                || !self.guardrails_triggered.is_empty())
    }
}

/// Report returned by `add`, `update`, `enable`, `disable`, `remove`, and `schedule_set`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScheduleMutationReport {
    pub ok: bool,
    pub status: ScheduleStatus,
    pub action_taken: String,
    pub store_path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub job: Option<ScheduleEntry>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub removed_id: Option<String>,
    pub conflicts: Vec<ScheduleConflict>,
    pub guardrails_triggered: Vec<String>,
    pub remediation: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

impl ScheduleMutationReport {
    pub fn redacted(mut self) -> Self {
        self.action_taken = redact_secrets(&self.action_taken).into_owned();
        self.error = self.error.map(|e| redact_secrets(&e).into_owned());
        self.remediation = self
            .remediation
            .into_iter()
            .map(|r| redact_secrets(&r).into_owned())
            .collect();
        if let Some(ref mut j) = self.job {
            redact_entry(j);
        }
        for c in &mut self.conflicts {
            c.detail = redact_secrets(&c.detail).into_owned();
        }
        self
    }

    pub fn is_safety_refusal(&self) -> bool {
        !self.ok
            && (self.status == ScheduleStatus::BlockedByGuardrail
                || !self.guardrails_triggered.is_empty())
    }
}

/// Outcome for a single due or skipped job during `run-due`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DueJobResult {
    pub id: String,
    pub name: String,
    pub cron: String,
    pub workdir: String,
    pub status: String,
    pub executed: bool,
    pub dry_run: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<i32>,
    pub timed_out: bool,
    pub duration_ms: u64,
    pub stdout: String,
    pub stderr: String,
    pub truncated: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub notify: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// Report returned by `schedule run-due` / `schedule_run_due`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RunDueReport {
    pub ok: bool,
    pub status: ScheduleStatus,
    pub dry_run: bool,
    pub now: String,
    pub store_path: String,
    pub due: Vec<DueJobResult>,
    pub executed: Vec<DueJobResult>,
    pub skipped: Vec<DueJobResult>,
    pub failed_count: usize,
    pub guardrails_triggered: Vec<String>,
    pub remediation: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

impl RunDueReport {
    pub fn unexecuted_task_count(&self) -> usize {
        self.due
            .iter()
            .filter(|d| d.status == "queued_for_agent")
            .count()
    }

    pub fn redacted(mut self) -> Self {
        self.error = self.error.map(|e| redact_secrets(&e).into_owned());
        self.remediation = self
            .remediation
            .into_iter()
            .map(|r| redact_secrets(&r).into_owned())
            .collect();
        for item in self
            .due
            .iter_mut()
            .chain(self.executed.iter_mut())
            .chain(self.skipped.iter_mut())
        {
            item.command = item.command.take().map(|c| redact_secrets(&c).into_owned());
            item.task = item.task.take().map(|t| redact_secrets(&t).into_owned());
            item.stdout = redact_secrets(&item.stdout).into_owned();
            item.stderr = redact_secrets(&item.stderr).into_owned();
            item.error = item.error.take().map(|e| redact_secrets(&e).into_owned());
        }
        self
    }

    pub fn is_safety_refusal(&self) -> bool {
        !self.ok
            && (self.status == ScheduleStatus::BlockedByGuardrail
                || !self.guardrails_triggered.is_empty())
    }
}

fn redact_entry(entry: &mut ScheduleEntry) {
    entry.command = entry
        .command
        .take()
        .map(|c| redact_secrets(&c).into_owned());
    entry.task = entry.task.take().map(|t| redact_secrets(&t).into_owned());
    if let Some(EventTrigger::FileModified {
        ref mut dir,
        ref mut glob,
    }) = entry.event_trigger
    {
        *dir = redact_secrets(dir).into_owned();
        *glob = glob.take().map(|g| redact_secrets(&g).into_owned());
    }
}

#[derive(Debug, Clone)]
pub(crate) struct ValidatedWorkdir {
    pub display_path: String,
    pub canonical_path: PathBuf,
    pub effective_allowed: Vec<String>,
    pub effective_denied: Vec<String>,
    pub sandbox_enabled: bool,
    pub sandbox_image: String,
    pub offline_mode: bool,
    pub configured_endpoint: Option<String>,
}

fn parse_sandbox_env_bool(raw: &str) -> Option<bool> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "1" | "true" | "yes" | "on" => Some(true),
        "0" | "false" | "no" | "off" => Some(false),
        _ => None,
    }
}

pub(crate) fn parse_offline_guard_bool(val: &str) -> bool {
    let low = val.trim().to_ascii_lowercase();
    !low.is_empty() && !matches!(low.as_str(), "0" | "false" | "no" | "off")
}

#[derive(Debug, Clone)]
pub(crate) struct ScheduleValidationError {
    pub status: ScheduleStatus,
    pub guardrails: Vec<String>,
    pub remediation: Vec<String>,
    pub message: String,
}

impl ScheduleValidationError {
    fn safety(code: &str, message: impl Into<String>, remediation: Option<String>) -> Self {
        Self {
            status: ScheduleStatus::BlockedByGuardrail,
            guardrails: vec![code.to_string()],
            remediation: remediation.into_iter().collect(),
            message: message.into(),
        }
    }

    fn invalid(message: impl Into<String>) -> Self {
        Self {
            status: ScheduleStatus::InvalidInput,
            guardrails: Vec::new(),
            remediation: Vec::new(),
            message: message.into(),
        }
    }
}

const MAX_SHELL_SCAN_DEPTH: usize = 8;

/// Detect OS cron / scheduler persistence binaries or system cron paths in a
/// shell command.
pub fn has_os_cron_or_scheduler_persistence(raw: &str) -> Option<&'static str> {
    scan_os_cron_or_scheduler(raw, false)
}

/// Detect explicit OS cron / scheduler persistence commands or paths inside a
/// natural-language agent `task` or mobile micro-app instruction without
/// false-positiving on English prose such as `"at 8am summarize git status"`.
pub fn has_os_cron_or_scheduler_persistence_in_task(raw: &str) -> Option<&'static str> {
    scan_os_cron_or_scheduler(raw, true)
}

fn scan_os_cron_or_scheduler(raw: &str, is_task: bool) -> Option<&'static str> {
    let joined = raw.replace("\\\r\n", "").replace("\\\n", "");
    if let Some(code) = scan_shell_form(&joined, is_task, 0) {
        return Some(code);
    }
    if let Ok(decoded) = crate::safety::checker::validation::decode_shell_dollar_quotes(&joined) {
        if decoded.as_ref() != joined {
            if let Some(code) = scan_shell_form(decoded.as_ref(), is_task, 0) {
                return Some(code);
            }
        }
    }
    None
}

fn dequote_and_unescape_alnum(raw: &str) -> String {
    let chars: Vec<char> = raw.chars().collect();
    let mut out = String::with_capacity(chars.len());
    let mut in_single = false;
    let mut in_double = false;
    let mut i = 0usize;
    while i < chars.len() {
        let ch = chars[i];
        if in_single {
            if ch == '\'' {
                in_single = false;
            } else {
                out.push(ch);
            }
            i += 1;
            continue;
        }
        if in_double {
            if ch == '\\' && i + 1 < chars.len() {
                let next = chars[i + 1];
                if matches!(next, '"' | '\\' | '$' | '`') || next.is_ascii_alphanumeric() {
                    out.push(next);
                    i += 2;
                    continue;
                }
            }
            if ch == '"' {
                in_double = false;
            } else {
                out.push(ch);
            }
            i += 1;
            continue;
        }
        if ch == '\\' && i + 1 < chars.len() {
            let next = chars[i + 1];
            if next.is_ascii_alphanumeric() || matches!(next, '_' | '-' | '.' | '/' | '=') {
                out.push(next);
                i += 2;
                continue;
            }
        }
        if ch == '\'' {
            in_single = true;
            i += 1;
            continue;
        }
        if ch == '"' {
            in_double = true;
            i += 1;
            continue;
        }
        out.push(ch);
        i += 1;
    }
    out
}

#[derive(Debug, Clone)]
struct NormShellToken {
    norm: String,
    had_obfuscation: bool,
}

fn parse_shell_segments_normalized(text: &str) -> (Vec<Vec<NormShellToken>>, Vec<String>) {
    let chars: Vec<char> = text.chars().collect();
    let mut segments: Vec<Vec<NormShellToken>> = Vec::new();
    let mut nested_cmds: Vec<String> = Vec::new();
    let mut cur_seg: Vec<NormShellToken> = Vec::new();

    let mut cur_buf = String::new();
    let mut has_token = false;
    let mut cur_obfuscated = false;
    let mut quote_transitions = 0usize;
    let mut saw_unquoted_char = false;

    let mut in_single = false;
    let mut in_double = false;
    let mut i = 0usize;

    let flush_token = |seg: &mut Vec<NormShellToken>,
                       buf: &mut String,
                       has_tok: &mut bool,
                       obf: &mut bool,
                       qt: &mut usize,
                       unq: &mut bool| {
        if *has_tok && !buf.is_empty() {
            let split_quote_obf = *qt > 2 || (*qt > 0 && *unq);
            seg.push(NormShellToken {
                norm: std::mem::take(buf),
                had_obfuscation: *obf || split_quote_obf,
            });
        } else {
            buf.clear();
        }
        *has_tok = false;
        *obf = false;
        *qt = 0;
        *unq = false;
    };

    while i < chars.len() {
        let ch = chars[i];
        if in_single {
            if ch == '\'' {
                in_single = false;
                quote_transitions += 1;
            } else {
                cur_buf.push(ch);
                has_token = true;
            }
            i += 1;
            continue;
        }

        if in_double {
            if ch == '\\' && i + 1 < chars.len() {
                let next = chars[i + 1];
                if matches!(next, '"' | '\\' | '$' | '`') {
                    cur_buf.push(next);
                    has_token = true;
                    i += 2;
                    continue;
                }
            }
            if ch == '"' {
                in_double = false;
                quote_transitions += 1;
                i += 1;
                continue;
            }
            if ch == '$' && i + 1 < chars.len() && chars[i + 1] == '(' {
                if let Some((inner, end_idx)) = extract_cmd_subst(&chars, i + 2) {
                    nested_cmds.push(inner);
                    i = end_idx;
                    continue;
                }
            }
            if ch == '`' {
                if let Some((inner, end_idx)) = extract_backtick(&chars, i + 1) {
                    nested_cmds.push(inner);
                    i = end_idx;
                    continue;
                }
            }
            cur_buf.push(ch);
            has_token = true;
            i += 1;
            continue;
        }

        // Unquoted
        if ch == '\\' && i + 1 < chars.len() {
            let next = chars[i + 1];
            cur_buf.push(next);
            has_token = true;
            cur_obfuscated = true;
            saw_unquoted_char = true;
            i += 2;
            continue;
        }
        if ch == '\'' {
            in_single = true;
            has_token = true;
            quote_transitions += 1;
            i += 1;
            continue;
        }
        if ch == '"' {
            in_double = true;
            has_token = true;
            quote_transitions += 1;
            i += 1;
            continue;
        }
        if ch == '$' && i + 1 < chars.len() && chars[i + 1] == '(' {
            flush_token(
                &mut cur_seg,
                &mut cur_buf,
                &mut has_token,
                &mut cur_obfuscated,
                &mut quote_transitions,
                &mut saw_unquoted_char,
            );
            if let Some((inner, end_idx)) = extract_cmd_subst(&chars, i + 2) {
                nested_cmds.push(inner);
                i = end_idx;
                continue;
            }
        }
        if ch == '`' {
            flush_token(
                &mut cur_seg,
                &mut cur_buf,
                &mut has_token,
                &mut cur_obfuscated,
                &mut quote_transitions,
                &mut saw_unquoted_char,
            );
            if let Some((inner, end_idx)) = extract_backtick(&chars, i + 1) {
                nested_cmds.push(inner);
                i = end_idx;
                continue;
            }
        }
        if ch.is_whitespace() {
            flush_token(
                &mut cur_seg,
                &mut cur_buf,
                &mut has_token,
                &mut cur_obfuscated,
                &mut quote_transitions,
                &mut saw_unquoted_char,
            );
            i += 1;
            continue;
        }
        if matches!(ch, ';' | '|' | '&' | '\n' | '(' | ')') {
            flush_token(
                &mut cur_seg,
                &mut cur_buf,
                &mut has_token,
                &mut cur_obfuscated,
                &mut quote_transitions,
                &mut saw_unquoted_char,
            );
            if !cur_seg.is_empty() {
                segments.push(std::mem::take(&mut cur_seg));
            }
            if i + 1 < chars.len()
                && ((ch == '|' && chars[i + 1] == '|') || (ch == '&' && chars[i + 1] == '&'))
            {
                i += 2;
            } else {
                i += 1;
            }
            continue;
        }
        cur_buf.push(ch);
        has_token = true;
        saw_unquoted_char = true;
        i += 1;
    }

    flush_token(
        &mut cur_seg,
        &mut cur_buf,
        &mut has_token,
        &mut cur_obfuscated,
        &mut quote_transitions,
        &mut saw_unquoted_char,
    );
    if !cur_seg.is_empty() {
        segments.push(cur_seg);
    }

    (segments, nested_cmds)
}

fn extract_cmd_subst(chars: &[char], start: usize) -> Option<(String, usize)> {
    let mut depth = 1usize;
    let mut in_single = false;
    let mut in_double = false;
    let mut i = start;
    while i < chars.len() {
        let ch = chars[i];
        if in_single {
            if ch == '\'' {
                in_single = false;
            }
            i += 1;
            continue;
        }
        if ch == '\\' && i + 1 < chars.len() {
            i += 2;
            continue;
        }
        if in_double {
            if ch == '"' {
                in_double = false;
            }
            i += 1;
            continue;
        }
        if ch == '\'' {
            in_single = true;
        } else if ch == '"' {
            in_double = true;
        } else if ch == '(' {
            depth += 1;
        } else if ch == ')' {
            depth -= 1;
            if depth == 0 {
                let inner: String = chars[start..i].iter().collect();
                return Some((inner, i + 1));
            }
        }
        i += 1;
    }
    None
}

fn extract_backtick(chars: &[char], start: usize) -> Option<(String, usize)> {
    let mut i = start;
    while i < chars.len() {
        if chars[i] == '\\' && i + 1 < chars.len() {
            i += 2;
            continue;
        }
        if chars[i] == '`' {
            let inner: String = chars[start..i].iter().collect();
            return Some((inner, i + 1));
        }
        i += 1;
    }
    None
}

fn is_shell_env_assignment(tok: &str) -> bool {
    let Some((name, _)) = tok.split_once('=') else {
        return false;
    };
    !name.is_empty()
        && name
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

fn is_shell_c_flag(tok: &str) -> bool {
    if tok == "-c" || tok == "--command" || tok.starts_with("--command=") {
        return true;
    }
    if tok.starts_with('-') && !tok.starts_with("--") {
        if let Some(c_pos) = tok.find('c') {
            return tok[1..c_pos].chars().all(|c| c.is_ascii_alphabetic());
        }
    }
    false
}

fn extract_nested_shell_arg(tokens: &[NormShellToken], flag_idx: usize) -> Option<String> {
    let tok = tokens.get(flag_idx)?.norm.as_str();
    let tail = &tokens[flag_idx + 1..];
    if let Some(val) = tok.strip_prefix("--command=") {
        let trailing: Vec<&str> = tail.iter().map(|t| t.norm.as_str()).collect();
        return Some(
            crate::safety::checker::validation::expand_shell_positional_args(val, &trailing)
                .unwrap_or_else(|| val.to_string()),
        );
    }
    if tok.starts_with('-') && !tok.starts_with("--") {
        if let Some(c_pos) = tok.find('c') {
            let rest = &tok[c_pos + 1..];
            if !rest.is_empty() {
                let val = rest.strip_prefix('=').unwrap_or(rest);
                let trailing: Vec<&str> = tail.iter().map(|t| t.norm.as_str()).collect();
                return Some(
                    crate::safety::checker::validation::expand_shell_positional_args(
                        val, &trailing,
                    )
                    .unwrap_or_else(|| val.to_string()),
                );
            }
        }
    }
    let mut next_idx = flag_idx + 1;
    if tokens.get(next_idx).is_some_and(|t| t.norm == "--") {
        next_idx += 1;
    }
    let script = tokens.get(next_idx)?.norm.as_str();
    let trailing: Vec<&str> = tokens[next_idx + 1..]
        .iter()
        .map(|t| t.norm.as_str())
        .collect();
    Some(
        crate::safety::checker::validation::expand_shell_positional_args(script, &trailing)
            .unwrap_or_else(|| script.to_string()),
    )
}

fn unwrap_command_head(
    tokens: &[NormShellToken],
    start: usize,
    extra_nested: &mut Vec<String>,
) -> Option<(usize, bool)> {
    let mut idx = start;
    let mut wrapped = false;
    while idx < tokens.len() {
        let cur = tokens[idx].norm.as_str();
        if is_shell_env_assignment(cur) {
            idx += 1;
            continue;
        }
        let base = command_basename(cur);
        match base.as_str() {
            "env" => {
                wrapped = true;
                idx += 1;
                while idx < tokens.len() {
                    let arg = tokens[idx].norm.as_str();
                    if is_shell_env_assignment(arg) {
                        idx += 1;
                        continue;
                    }
                    if arg == "--" {
                        idx += 1;
                        break;
                    }
                    if let Some(s) = arg.strip_prefix("--split-string=") {
                        extra_nested.push(s.to_string());
                        idx += 1;
                        continue;
                    }
                    if arg == "-S" || arg == "--split-string" {
                        if let Some(next) = tokens.get(idx + 1) {
                            extra_nested.push(next.norm.clone());
                            idx += 2;
                            continue;
                        }
                    }
                    if arg == "-u"
                        || arg == "-C"
                        || arg == "--unset"
                        || arg == "--chdir"
                        || arg == "--argv0"
                    {
                        idx += if idx + 1 < tokens.len() { 2 } else { 1 };
                        continue;
                    }
                    if arg.starts_with('-') && arg.len() > 1 {
                        idx += 1;
                        continue;
                    }
                    break;
                }
            }
            "sudo" => {
                wrapped = true;
                idx += 1;
                while idx < tokens.len() {
                    let arg = tokens[idx].norm.as_str();
                    if is_shell_env_assignment(arg) {
                        idx += 1;
                        continue;
                    }
                    if arg == "--" {
                        idx += 1;
                        break;
                    }
                    if matches!(
                        arg,
                        "-u" | "-g" | "-p" | "-C" | "-D" | "-h" | "-r" | "-t" | "-T" | "-U"
                    ) {
                        idx += if idx + 1 < tokens.len() { 2 } else { 1 };
                        continue;
                    }
                    if arg.starts_with('-') && arg.len() > 1 {
                        idx += 1;
                        continue;
                    }
                    break;
                }
            }
            "nice" | "timeout" | "stdbuf" | "ionice" | "chrt" | "taskset" | "xargs" => {
                wrapped = true;
                let is_timeout = base == "timeout";
                let mut skipped_duration = false;
                idx += 1;
                while idx < tokens.len() {
                    let arg = tokens[idx].norm.as_str();
                    if arg == "--" {
                        idx += 1;
                        break;
                    }
                    if matches!(
                        arg,
                        "-n" | "-s" | "-k" | "-i" | "-o" | "-e" | "-P" | "-I" | "-d"
                    ) {
                        idx += if idx + 1 < tokens.len() { 2 } else { 1 };
                        continue;
                    }
                    if arg.starts_with('-') && arg.len() > 1 {
                        idx += 1;
                        continue;
                    }
                    if is_timeout && !skipped_duration {
                        skipped_duration = true;
                        idx += 1;
                        continue;
                    }
                    break;
                }
            }
            "nohup" | "command" | "exec" | "builtin" | "time" | "setsid" => {
                wrapped = true;
                idx += 1;
                while idx < tokens.len() {
                    let arg = tokens[idx].norm.as_str();
                    if arg == "--" {
                        idx += 1;
                        break;
                    }
                    if arg.starts_with('-') && arg.len() > 1 {
                        idx += 1;
                        continue;
                    }
                    break;
                }
            }
            _ => return Some((idx, wrapped)),
        }
    }
    None
}

fn scan_shell_form(text: &str, is_task: bool, depth: usize) -> Option<&'static str> {
    if depth > MAX_SHELL_SCAN_DEPTH {
        return None;
    }

    let raw_lower = text.to_ascii_lowercase();
    let slash_norm = raw_lower.replace('\\', "/");
    let unescaped_norm = dequote_and_unescape_alnum(text)
        .replace('\\', "/")
        .to_ascii_lowercase();

    for cand in [&slash_norm, &unescaped_norm] {
        for pat in [
            "/etc/cron",
            "/private/etc/cron",
            "/var/spool/cron",
            "/private/var/spool/cron",
            "/etc/anacron",
            "/etc/systemd/system",
            "/library/launchagents",
            "/library/launchdaemons",
            "launchagents/",
            "launchdaemons/",
        ] {
            if cand.contains(pat) {
                return Some("os_cron_path_blocked");
            }
        }
    }

    for cand in [&raw_lower, &unescaped_norm] {
        for bin in ["crontab", "launchctl", "systemctl", "schtasks"] {
            if contains_word_token(cand, bin) {
                return Some(if bin == "crontab" {
                    "os_cron_persistence_blocked"
                } else {
                    "os_scheduler_persistence_blocked"
                });
            }
        }
        for bin in ["atq", "atrm"] {
            if contains_word_token(cand, bin) {
                return Some("os_scheduler_persistence_blocked");
            }
        }
    }

    let (segments, mut nested_cmds) = parse_shell_segments_normalized(text);
    for (seg_idx, tokens) in segments.iter().enumerate() {
        // Scan every token position for wrappers (`env -i`, `sudo ...`), nested
        // shells (`sh -c "..."`, `bash -c '...'`, `eval ...`), and explicit binaries.
        for (k, tok) in tokens.iter().enumerate() {
            let b = command_basename(&tok.norm);
            if matches!(
                b.as_str(),
                "crontab" | "launchctl" | "systemctl" | "schtasks" | "atq" | "atrm"
            ) {
                return Some(if b == "crontab" {
                    "os_cron_persistence_blocked"
                } else {
                    "os_scheduler_persistence_blocked"
                });
            }
            if matches!(
                b.as_str(),
                "sh" | "bash" | "zsh" | "dash" | "ksh" | "fish" | "csh" | "tcsh"
            ) {
                if let Some(c_pos) = tokens[k + 1..]
                    .iter()
                    .position(|t| is_shell_c_flag(&t.norm))
                    .map(|p| k + 1 + p)
                {
                    if let Some(nested) = extract_nested_shell_arg(tokens, c_pos) {
                        nested_cmds.push(nested);
                    }
                }
            } else if b == "eval" && k + 1 < tokens.len() {
                let joined_eval = tokens[k + 1..]
                    .iter()
                    .map(|t| t.norm.as_str())
                    .collect::<Vec<_>>()
                    .join(" ");
                nested_cmds.push(joined_eval);
            }

            if (is_task || k == 0)
                && matches!(
                    b.as_str(),
                    "env" | "sudo" | "nice" | "nohup" | "command" | "exec" | "timeout" | "xargs"
                )
            {
                if let Some((head_idx, wrapped)) = unwrap_command_head(tokens, k, &mut nested_cmds)
                {
                    if wrapped {
                        if let Some(head_tok) = tokens.get(head_idx) {
                            let hb = command_basename(&head_tok.norm);
                            if matches!(
                                hb.as_str(),
                                "at" | "batch"
                                    | "atq"
                                    | "atrm"
                                    | "crontab"
                                    | "launchctl"
                                    | "systemctl"
                                    | "schtasks"
                            ) {
                                return Some(if hb == "crontab" {
                                    "os_cron_persistence_blocked"
                                } else {
                                    "os_scheduler_persistence_blocked"
                                });
                            }
                        }
                    }
                }
            }
        }

        if !is_task {
            if let Some((head_idx, _)) = unwrap_command_head(tokens, 0, &mut nested_cmds) {
                if let Some(head_tok) = tokens.get(head_idx) {
                    let hb = command_basename(&head_tok.norm);
                    if matches!(hb.as_str(), "at" | "batch" | "atq" | "atrm") {
                        return Some("os_scheduler_persistence_blocked");
                    }
                }
            }
        } else {
            // In task / mobile micro-app prose:
            // - Block `at`/`batch` if inside a nested shell (`depth > 0`), after a
            //   pipe/chain (`seg_idx > 0`), obfuscated (`a\t`, `'a''t'`), bare (`tokens.len() == 1`),
            //   or followed by explicit OS `at` syntax (`now`, `-f`, `-l`, `<`, etc.).
            if depth > 0 || seg_idx > 0 {
                if let Some((head_idx, _)) = unwrap_command_head(tokens, 0, &mut nested_cmds) {
                    if let Some(head_tok) = tokens.get(head_idx) {
                        let hb = command_basename(&head_tok.norm);
                        if matches!(hb.as_str(), "at" | "batch") {
                            return Some("os_scheduler_persistence_blocked");
                        }
                    }
                }
            }
            for (k, tok) in tokens.iter().enumerate() {
                let b = command_basename(&tok.norm);
                if matches!(b.as_str(), "at" | "batch") {
                    if tok.had_obfuscation || tokens.len() == 1 {
                        return Some("os_scheduler_persistence_blocked");
                    }
                    if b == "at" {
                        if let Some(next_tok) = tokens.get(k + 1) {
                            let next = next_tok.norm.to_ascii_lowercase();
                            let is_explicit_at_arg = matches!(
                                next.as_str(),
                                "now" | "midnight" | "noon" | "teatime" | "tomorrow" | "<" | "<<"
                            ) || (next.starts_with('-')
                                && next.len() >= 2
                                && next.as_bytes()[1].is_ascii_alphabetic());
                            if is_explicit_at_arg {
                                return Some("os_scheduler_persistence_blocked");
                            }
                        }
                    }
                }
            }
        }
    }

    for nested in nested_cmds {
        if let Some(code) = scan_shell_form(&nested, is_task, depth + 1) {
            return Some(code);
        }
    }

    None
}

fn contains_word_token(haystack_lower: &str, needle: &str) -> bool {
    let bytes = haystack_lower.as_bytes();
    let mut start = 0usize;
    while let Some(pos) = haystack_lower[start..].find(needle) {
        let abs = start + pos;
        let end = abs + needle.len();
        let left_ok = abs == 0 || !is_ident_byte(bytes[abs - 1]) || bytes[abs - 1] == b'/';
        let right_ok = end == bytes.len() || !is_ident_byte(bytes[end]);
        if left_ok && right_ok {
            return true;
        }
        start = abs + 1;
    }
    false
}

fn is_ident_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_' || b == b'-'
}

fn command_basename(tok: &str) -> String {
    tok.replace('\\', "/")
        .rsplit('/')
        .next()
        .unwrap_or(tok)
        .to_ascii_lowercase()
}

fn percent_decode_to_fixed_point(raw: &str) -> String {
    let mut cur = raw.to_string();
    for _ in 0..4 {
        if !cur.contains('%') {
            break;
        }
        let bytes = cur.as_bytes();
        let mut out = Vec::with_capacity(bytes.len());
        let mut i = 0usize;
        let mut changed = false;
        while i < bytes.len() {
            if bytes[i] == b'%' && i + 2 < bytes.len() {
                if let (Some(h1), Some(h2)) = (
                    (bytes[i + 1] as char).to_digit(16),
                    (bytes[i + 2] as char).to_digit(16),
                ) {
                    let b = ((h1 << 4) | h2) as u8;
                    if b != 0 {
                        out.push(b);
                        i += 3;
                        changed = true;
                        continue;
                    }
                }
            }
            out.push(bytes[i]);
            i += 1;
        }
        if !changed {
            break;
        }
        let next = String::from_utf8_lossy(&out).into_owned();
        if next == cur {
            break;
        }
        cur = next;
    }
    cur
}

/// Detect references to protected credential/governance paths inside commands or tasks.
pub fn has_protected_path_reference(raw: &str) -> Option<&'static str> {
    let decoded = percent_decode_to_fixed_point(raw);
    let dequoted_unescaped = dequote_and_unescape_alnum(&decoded);

    for cand in [&decoded, &dequoted_unescaped] {
        let slash_norm = cand.replace('\\', "/").to_ascii_lowercase();
        for pat in [
            "~/.ssh",
            "$home/.ssh",
            "/.ssh/",
            ".ssh/id_",
            ".ssh/authorized_keys",
            "/.env",
            "~/.env",
            "$home/.env",
            "/.git/hooks",
            ".git/hooks/",
            ".git/hooks",
            ".selfware/killswitch",
            "/etc/passwd",
            "/etc/shadow",
            "/etc/sudoers",
        ] {
            if slash_norm.contains(pat) {
                return Some("protected_path_blocked");
            }
        }

        for tok in slash_norm.split(|c: char| {
            c.is_whitespace()
                || matches!(
                    c,
                    '(' | ')'
                        | '{'
                        | '}'
                        | '='
                        | ','
                        | '`'
                        | ';'
                        | '|'
                        | '&'
                        | '<'
                        | '>'
                        | '\''
                        | '"'
                )
        }) {
            let t = tok.trim().trim_end_matches([':', '!', '?']);
            if t.is_empty() {
                continue;
            }
            if t == ".env" || t.ends_with("/.env") || t.starts_with(".env.") || t.contains("/.env.")
            {
                return Some("protected_path_blocked");
            }
            if t == ".ssh" || t.ends_with("/.ssh") || t.starts_with(".ssh/") || t.contains("/.ssh/")
            {
                return Some("protected_path_blocked");
            }
            if t == "secrets"
                || t.starts_with("secrets/")
                || t.contains("/secrets/")
                || t.ends_with("/secrets")
            {
                return Some("protected_path_blocked");
            }
            if t == ".git/hooks"
                || t.ends_with("/.git/hooks")
                || t.starts_with(".git/hooks/")
                || t.contains("/.git/hooks/")
            {
                return Some("protected_path_blocked");
            }
            if t == ".selfware/killswitch"
                || t.ends_with("/.selfware/killswitch")
                || t.contains("/.selfware/killswitch")
            {
                return Some("protected_path_blocked");
            }
        }
    }

    None
}

fn expand_tilde_str(raw: &str, home_override: Option<&Path>) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed == "~" || trimmed.starts_with("~/") || trimmed.starts_with("~\\") {
        let home = home_override
            .map(Path::to_path_buf)
            .or_else(dirs::home_dir)
            .ok_or_else(|| "Cannot expand `~` without home directory".to_string())?;
        if trimmed == "~" {
            return Ok(home.to_string_lossy().into_owned());
        }
        let rest = trimmed[2..].trim_start_matches(['/', '\\']);
        return Ok(home.join(rest).to_string_lossy().into_owned());
    }
    Ok(trimmed.to_string())
}

fn norm_slash(s: &str) -> String {
    s.trim()
        .replace('\\', "/")
        .trim_end_matches('/')
        .to_string()
}

fn matches_denied_patterns(path_str: &str, denied_patterns: &[String]) -> Option<String> {
    let glob_target = to_glob_form(path_str);
    let trimmed = glob_target.trim_end_matches('/');
    let probe_child = if trimmed.is_empty() {
        "__probe__".to_string()
    } else {
        format!("{trimmed}/__probe__")
    };
    for pattern in denied_patterns {
        let pat_str = to_glob_form(pattern);
        if let Ok(pat) = glob::Pattern::new(&pat_str) {
            if pat.matches_with(&glob_target, DENIED_GLOB_MATCH_OPTIONS)
                || pat.matches_with(&probe_child, DENIED_GLOB_MATCH_OPTIONS)
            {
                return Some(pattern.clone());
            }
        }
    }
    None
}

fn resolve_entry_for_check(entry: &str, cwd: &Path) -> String {
    let e = norm_slash(entry);
    let empty_map = BTreeMap::new();
    if e.is_empty() || e == "./**" || e == "." {
        return e;
    }
    if let Some(prefix) = e.strip_suffix("/**") {
        resolve_folder_target_path(prefix, Some(cwd), &empty_map)
            .map(|r| format!("{}/**", norm_slash(&r.effective_path)))
            .unwrap_or(e)
    } else if let Some(prefix) = e.strip_suffix("/*") {
        resolve_folder_target_path(prefix, Some(cwd), &empty_map)
            .map(|r| format!("{}/*", norm_slash(&r.effective_path)))
            .unwrap_or(e)
    } else if !e.contains(['*', '?', '[']) {
        resolve_folder_target_path(&e, Some(cwd), &empty_map)
            .map(|r| norm_slash(&r.effective_path))
            .unwrap_or(e)
    } else {
        e
    }
}

fn entry_covers(entry: &str, target: &str, resolved_cwd: &Path) -> bool {
    let e = norm_slash(entry);
    let t = norm_slash(target);
    if e == "./**" || e == "." {
        let cwd_s = norm_slash(&resolved_cwd.to_string_lossy());
        return t == "."
            || t.starts_with("./")
            || (!cwd_s.is_empty() && (t == cwd_s || t.starts_with(&format!("{cwd_s}/"))));
    }
    if let Some(prefix) = e.strip_suffix("/**") {
        t == prefix || t.starts_with(&format!("{prefix}/"))
    } else if let Some(prefix) = e.strip_suffix("/*") {
        t.strip_prefix(&format!("{prefix}/"))
            .is_some_and(|rest| !rest.contains('/'))
    } else {
        t == e
    }
}

pub(crate) fn validate_schedule_global_workdir(
    ctx: &ScheduleContext,
    raw: &str,
) -> Result<ValidatedWorkdir, ScheduleValidationError> {
    validate_schedule_workdir_inner(ctx, raw, false)
}

pub(crate) fn validate_schedule_workdir(
    ctx: &ScheduleContext,
    raw: &str,
) -> Result<ValidatedWorkdir, ScheduleValidationError> {
    validate_schedule_workdir_inner(ctx, raw, true)
}

fn path_has_private_discovery_component(path: &Path) -> bool {
    if crate::safety::source_context::path_contains_private_discovery_state(path) {
        return true;
    }
    let fwd = path.to_string_lossy().replace('\\', "/");
    crate::safety::source_context::path_contains_private_discovery_state(Path::new(&fwd))
}

fn validate_schedule_workdir_inner(
    ctx: &ScheduleContext,
    raw: &str,
    enforce_allowed_paths: bool,
) -> Result<ValidatedWorkdir, ScheduleValidationError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(ScheduleValidationError::invalid(
            "Schedule `workdir` must not be empty",
        ));
    }
    if trimmed.chars().any(|c| {
        c.is_control()
            || matches!(
                c,
                '\0' | ';' | '|' | '&' | '$' | '`' | '<' | '>' | '(' | ')'
            )
    }) {
        return Err(ScheduleValidationError::safety(
            "unsafe_workdir",
            format!("Schedule workdir `{trimmed}` contains unsafe control or shell metacharacters"),
            None,
        ));
    }

    let expanded = expand_tilde_str(trimmed, ctx.home_override.as_deref())
        .map_err(ScheduleValidationError::invalid)?;

    if Path::new(&expanded)
        .components()
        .any(|c| matches!(c, Component::ParentDir))
    {
        return Err(ScheduleValidationError::safety(
            "path_traversal_blocked",
            format!("Schedule workdir `{trimmed}` must not contain `..` traversal"),
            None,
        ));
    }

    let cwd_joined = if Path::new(&expanded).is_absolute() {
        PathBuf::from(&expanded)
    } else {
        ctx.cwd.join(&expanded)
    };
    let cwd_joined_str = cwd_joined.to_string_lossy().into_owned();
    for cand in [trimmed, expanded.as_str(), cwd_joined_str.as_str()] {
        if let Some(reason) = is_disallowed_allowlist_target(cand) {
            return Err(ScheduleValidationError::safety(
                "disallowed_workdir_target",
                format!("Refused unsafe schedule workdir `{trimmed}`: {reason}"),
                Some(
                    "Choose a specific project workspace directory (never `/etc`, `~/.ssh`, or system directories)."
                        .to_string(),
                ),
            ));
        }
        if path_has_private_discovery_component(Path::new(cand)) {
            return Err(ScheduleValidationError::safety(
                "default_denied_path_blocked",
                format!(
                    "Refused protected schedule workdir `{trimmed}`: contains private discovery/state directory"
                ),
                Some(
                    "Choose a safe project directory outside `.git`, `.selfware`, and private agent state directories."
                        .to_string(),
                ),
            ));
        }
        if overlaps_default_denied_path(cand) {
            return Err(ScheduleValidationError::safety(
                "default_denied_path_blocked",
                format!("Refused protected schedule workdir `{trimmed}`"),
                Some("Choose a safe project directory outside default denied paths.".to_string()),
            ));
        }
    }

    let access_ctx = AccessConfigContext::probe_with_env(
        ctx.explicit_config.as_deref(),
        &ctx.cwd,
        ctx.trust_file_override.as_deref(),
        ctx.home_override.as_deref(),
        ctx.env_override.as_ref(),
    );

    let effective_denied =
        union_with_default_denied_paths(access_ctx.safety_denied_paths.clone().unwrap_or_default());

    let config_trusted = access_ctx.config_exists
        && !access_ctx.is_symlink
        && !access_ctx.is_non_regular
        && matches!(access_ctx.trust_state, TrustState::Trusted);

    let effective_allowed = if let Some(ref custom) = ctx.allowed_paths_override {
        custom.clone()
    } else if config_trusted {
        access_ctx
            .safety_allowed_paths
            .clone()
            .unwrap_or_else(default_allowed_paths)
    } else {
        default_allowed_paths()
    };

    let env_sandbox = match ctx.env_override.as_ref() {
        Some(map) => map
            .get("SELFWARE_SANDBOX")
            .and_then(|v| parse_sandbox_env_bool(v)),
        None => std::env::var("SELFWARE_SANDBOX")
            .ok()
            .and_then(|v| parse_sandbox_env_bool(&v)),
    };
    let active_session_sandbox = crate::tools::shell_exec::is_container_sandbox_enabled();
    let trusted_config_sandbox = config_trusted
        .then_some(access_ctx.yolo_sandbox)
        .flatten()
        .unwrap_or(false);
    let configured_sandbox = env_sandbox.unwrap_or(false) || trusted_config_sandbox;
    let sandbox_floor = active_session_sandbox || configured_sandbox;
    let sandbox_enabled = match ctx.sandbox_override {
        Some(true) => true,
        Some(false) | None => sandbox_floor,
    };

    let env_sandbox_image = match ctx.env_override.as_ref() {
        Some(map) => map
            .get("SELFWARE_SANDBOX_IMAGE")
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty()),
        None => std::env::var("SELFWARE_SANDBOX_IMAGE")
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty()),
    };
    let sandbox_image = ctx
        .sandbox_image_override
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .or(env_sandbox_image)
        .or_else(|| {
            config_trusted
                .then(|| access_ctx.yolo_sandbox_image.clone())
                .flatten()
        })
        .unwrap_or_else(crate::tools::shell_exec::container_sandbox_image);

    let env_offline = match ctx.env_override.as_ref() {
        Some(map) => map
            .get("SELFWARE_OFFLINE")
            .is_some_and(|v| parse_offline_guard_bool(v)),
        None => std::env::var("SELFWARE_OFFLINE")
            .ok()
            .is_some_and(|v| parse_offline_guard_bool(&v)),
    };
    let config_offline = access_ctx.global_agent_offline_mode == Some(true)
        || access_ctx.agent_offline_mode == Some(true);
    let offline_mode =
        crate::boot::offline_fallback::is_process_offline_mode() || env_offline || config_offline;

    let empty_map = BTreeMap::new();
    let resolved =
        resolve_folder_target_path(&expanded, Some(&ctx.cwd), &empty_map).map_err(|err| {
            ScheduleValidationError::safety(
                "symlink_escape_blocked",
                format!("Blocked schedule workdir `{trimmed}`: {}", err.message()),
                Some("Use a direct, non-symlinked project directory path.".to_string()),
            )
        })?;

    let effective_path = resolved.effective_path.as_str();
    if let Some(reason) = is_disallowed_allowlist_target(effective_path) {
        return Err(ScheduleValidationError::safety(
            "disallowed_workdir_target",
            format!("Refused schedule workdir `{trimmed}` (resolved `{effective_path}`): {reason}"),
            Some("Choose a safe project directory.".to_string()),
        ));
    }
    if path_has_private_discovery_component(Path::new(effective_path))
        || resolved
            .resolved_real_path
            .as_deref()
            .is_some_and(|p| path_has_private_discovery_component(Path::new(p)))
    {
        return Err(ScheduleValidationError::safety(
            "default_denied_path_blocked",
            format!(
                "Refused protected schedule workdir `{trimmed}` (resolved `{effective_path}` contains private discovery/state directory)"
            ),
            Some(
                "Choose a safe project directory outside `.git`, `.selfware`, and private agent state directories."
                    .to_string(),
            ),
        ));
    }
    if let Some(pat) = matches_denied_patterns(effective_path, &effective_denied) {
        return Err(ScheduleValidationError::safety(
            "default_denied_path_blocked",
            format!(
                "Refused schedule workdir `{trimmed}` (resolved `{effective_path}` matches denied pattern `{pat}`)"
            ),
            Some("Choose a safe project directory outside denied paths.".to_string()),
        ));
    }

    if enforce_allowed_paths {
        let resolved_cwd = resolve_os_path_with_symlinks(&ctx.cwd)
            .map(|(p, _)| PathBuf::from(p))
            .unwrap_or_else(|_| ctx.cwd.clone());
        let resolved_allowed: Vec<String> = effective_allowed
            .iter()
            .map(|e| resolve_entry_for_check(e, &ctx.cwd))
            .collect();
        let covered = resolved_allowed
            .iter()
            .any(|e| entry_covers(e, effective_path, &resolved_cwd));

        if !covered {
            let code = if resolved.resolved_real_path.is_some() {
                "symlink_escape_blocked"
            } else {
                "workdir_outside_allowed_paths"
            };
            return Err(ScheduleValidationError::safety(
                code,
                format!(
                    "Refused schedule workdir `{trimmed}` (resolved `{effective_path}` is outside `[safety] allowed_paths`)"
                ),
                Some(format!(
                    "Run `selfware access set folder \"{effective_path}\" --apply` or choose a directory inside `{}`.",
                    ctx.cwd.display()
                )),
            ));
        }
    }

    let canon_pb = PathBuf::from(effective_path);
    let meta = std::fs::metadata(&canon_pb).map_err(|e| {
        ScheduleValidationError::invalid(format!(
            "Schedule workdir `{trimmed}` does not exist or is unreadable: {e}"
        ))
    })?;
    if !meta.is_dir() {
        return Err(ScheduleValidationError::invalid(format!(
            "Schedule workdir `{trimmed}` is not a directory"
        )));
    }

    let env_endpoint = match ctx.env_override.as_ref() {
        Some(map) => map.get("SELFWARE_ENDPOINT").cloned(),
        None => std::env::var("SELFWARE_ENDPOINT").ok(),
    }
    .map(|s| s.trim().to_string())
    .filter(|s| !s.is_empty());

    let (wd_offline, wd_endpoint) = if canon_pb != ctx.cwd {
        let wd_access = AccessConfigContext::probe_with_env(
            None,
            &canon_pb,
            ctx.trust_file_override.as_deref(),
            ctx.home_override.as_deref(),
            ctx.env_override.as_ref(),
        );
        (
            wd_access.global_agent_offline_mode == Some(true)
                || wd_access.agent_offline_mode == Some(true),
            wd_access.endpoint,
        )
    } else {
        (false, None)
    };

    Ok(ValidatedWorkdir {
        display_path: canon_pb.to_string_lossy().into_owned(),
        canonical_path: canon_pb,
        effective_allowed,
        effective_denied,
        sandbox_enabled,
        sandbox_image,
        offline_mode: offline_mode || wd_offline,
        configured_endpoint: env_endpoint.or(access_ctx.endpoint).or(wd_endpoint),
    })
}

pub(crate) fn validate_schedule_target(
    _ctx: &ScheduleContext,
    workdir: &ValidatedWorkdir,
    command: Option<&str>,
    task: Option<&str>,
) -> Result<(Option<String>, Option<String>), ScheduleValidationError> {
    let cmd_clean = command.map(str::trim).filter(|s| !s.is_empty());
    let task_clean = task.map(str::trim).filter(|s| !s.is_empty());

    match (cmd_clean, task_clean) {
        (Some(_), Some(_)) => Err(ScheduleValidationError::invalid(
            "Specify either `command` or `task`, not both",
        )),
        (None, None) => Err(ScheduleValidationError::invalid(
            "Specify exactly one of `command` or `task`",
        )),
        (Some(cmd), None) => {
            validate_command_string(cmd, workdir)?;
            Ok((Some(cmd.to_string()), None))
        }
        (None, Some(t)) => {
            validate_task_string(t)?;
            Ok((None, Some(t.to_string())))
        }
    }
}

fn validate_command_string(
    cmd: &str,
    workdir: &ValidatedWorkdir,
) -> Result<(), ScheduleValidationError> {
    if cmd.len() > MAX_COMMAND_OR_TASK_LEN {
        return Err(ScheduleValidationError::invalid(format!(
            "Scheduled command exceeds {MAX_COMMAND_OR_TASK_LEN} character limit"
        )));
    }
    if cmd.chars().any(|c| c.is_control()) {
        return Err(ScheduleValidationError::safety(
            "unsafe_command_control_chars",
            "Scheduled command contains disallowed control characters",
            None,
        ));
    }
    if let Some(pat) = find_dangerous_shell_pattern(cmd) {
        return Err(ScheduleValidationError::safety(
            "dangerous_command_pattern",
            format!("Refused dangerous scheduled command matching pattern `{pat}`"),
            Some("Replace destructive shell patterns with a bounded project command.".to_string()),
        ));
    }
    if let Some(code) = has_os_cron_or_scheduler_persistence(cmd) {
        return Err(ScheduleValidationError::safety(
            code,
            format!("Refused scheduled command attempting OS cron/scheduler persistence (`{code}`)"),
            Some(
                "Use `selfware schedule` directly instead of invoking `crontab`, `/etc/cron*`, `launchctl`, `systemctl`, `at`, or `schtasks`."
                    .to_string(),
            ),
        ));
    }
    if let Some(code) = has_protected_path_reference(cmd) {
        return Err(ScheduleValidationError::safety(
            code,
            "Refused scheduled command referencing a protected credential or governance path",
            Some(
                "Remove references to `.ssh`, `.env`, `secrets`, `.git/hooks`, or `KILLSWITCH`."
                    .to_string(),
            ),
        ));
    }

    let mut allowed = workdir.effective_allowed.clone();
    allowed.push(format!("{}/**", workdir.canonical_path.display()));
    let safety_cfg = SafetyConfig {
        allowed_paths: allowed,
        denied_paths: workdir.effective_denied.clone(),
        ..SafetyConfig::default()
    };
    let checker = SafetyChecker::with_working_dir(&safety_cfg, workdir.canonical_path.clone());
    if let Err(err) = checker.check_shell_command_in(cmd, None) {
        return Err(ScheduleValidationError::safety(
            "safety_checker_blocked",
            format!("Refused scheduled command: {err}"),
            Some("Ensure command operands remain inside allowed workspace paths and avoid blocked patterns.".to_string()),
        ));
    }

    Ok(())
}

fn validate_task_string(task: &str) -> Result<(), ScheduleValidationError> {
    if task.len() > MAX_COMMAND_OR_TASK_LEN {
        return Err(ScheduleValidationError::invalid(format!(
            "Scheduled task exceeds {MAX_COMMAND_OR_TASK_LEN} character limit"
        )));
    }
    if task
        .chars()
        .any(|c| c.is_control() && c != '\n' && c != '\t')
    {
        return Err(ScheduleValidationError::safety(
            "unsafe_task_control_chars",
            "Scheduled task contains disallowed control characters",
            None,
        ));
    }
    if let Some(code) = has_os_cron_or_scheduler_persistence_in_task(task) {
        return Err(ScheduleValidationError::safety(
            code,
            format!("Refused scheduled task instructing OS cron/scheduler persistence (`{code}`)"),
            Some("Keep scheduled tasks scoped to selfware workspace actions without modifying OS cron/launchd/systemd.".to_string()),
        ));
    }
    if let Some(code) = has_protected_path_reference(task) {
        return Err(ScheduleValidationError::safety(
            code,
            "Refused scheduled task referencing a protected credential or governance path",
            None,
        ));
    }
    Ok(())
}

const MAX_TRIGGER_SCAN_FILES: usize = 4096;

pub(crate) fn validate_event_trigger_checked(
    ctx: &ScheduleContext,
    workdir: &Path,
    trigger: &EventTrigger,
) -> Result<EventTrigger, ScheduleValidationError> {
    match trigger {
        EventTrigger::FileModified { dir, glob } => {
            let trimmed_dir = dir.trim();
            if trimmed_dir.is_empty() {
                return Err(ScheduleValidationError::invalid(
                    "FileModified trigger `dir` must not be empty",
                ));
            }
            if Path::new(trimmed_dir)
                .components()
                .any(|c| matches!(c, Component::ParentDir))
            {
                return Err(ScheduleValidationError::safety(
                    "path_traversal_blocked",
                    format!(
                        "FileModified trigger dir `{trimmed_dir}` must not contain `..` traversal"
                    ),
                    None,
                ));
            }
            let target_raw = if Path::new(trimmed_dir).is_absolute()
                || trimmed_dir == "~"
                || trimmed_dir.starts_with("~/")
                || trimmed_dir.starts_with("~\\")
            {
                trimmed_dir.to_string()
            } else {
                workdir.join(trimmed_dir).to_string_lossy().into_owned()
            };
            let validated_dir = validate_schedule_workdir(ctx, &target_raw)?;
            let norm_glob = match glob.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                Some(g) => {
                    if g.chars().any(|c| c.is_control()) {
                        return Err(ScheduleValidationError::safety(
                            "unsafe_trigger_glob",
                            "FileModified trigger `glob` contains disallowed control characters",
                            None,
                        ));
                    }
                    if g.contains("..") {
                        return Err(ScheduleValidationError::safety(
                            "path_traversal_blocked",
                            format!("FileModified trigger glob `{g}` must not contain `..`"),
                            None,
                        ));
                    }
                    glob::Pattern::new(g).map_err(|e| {
                        ScheduleValidationError::invalid(format!(
                            "Invalid FileModified glob pattern `{g}`: {e}"
                        ))
                    })?;
                    Some(g.to_string())
                }
                None => None,
            };
            Ok(EventTrigger::FileModified {
                dir: validated_dir.display_path,
                glob: norm_glob,
            })
        }
        EventTrigger::PowerAcConnected => Ok(EventTrigger::PowerAcConnected),
        EventTrigger::GitHeadChanged => {
            git2::Repository::discover(workdir).map_err(|e| {
                ScheduleValidationError::invalid(format!(
                    "GitHeadChanged trigger requires workdir `{}` to be inside a git repository: {e}",
                    workdir.display()
                ))
            })?;
            Ok(EventTrigger::GitHeadChanged)
        }
    }
}

/// Validate and normalize an [`EventTrigger`] against workspace safety boundaries.
pub fn validate_event_trigger(
    ctx: &ScheduleContext,
    workdir: &Path,
    trigger: &EventTrigger,
) -> Result<EventTrigger, String> {
    validate_event_trigger_checked(ctx, workdir, trigger).map_err(|e| e.message)
}

/// Parse a Linux `/sys/class/power_supply`-shaped directory into AC-online state.
///
/// Fails closed (`Err`) when `dir` cannot be read, when zero readable power-supply
/// `type` files exist, or when a supply's `type` / `online` / `status` file needed
/// for determination cannot be read. Returns `Ok(true)` only when at least one
/// readable Mains/USB/AC supply reports `online == "1"` and no present battery is
/// actively `Discharging`.
pub fn parse_linux_power_supply_dir(dir: &Path) -> Result<bool, String> {
    let entries = std::fs::read_dir(dir).map_err(|e| {
        format!(
            "Failed to read Linux power supply directory `{}`: {e}",
            dir.display()
        )
    })?;

    let mut readable_supply_count = 0usize;
    let mut saw_mains_online = false;
    let mut any_battery_discharging = false;

    for entry_res in entries {
        let entry = entry_res.map_err(|e| {
            format!(
                "Failed to enumerate entry in power supply directory `{}`: {e}",
                dir.display()
            )
        })?;
        let p = entry.path();
        let meta = std::fs::metadata(&p).map_err(|e| {
            format!(
                "Failed to inspect power supply entry `{}`: {e}",
                p.display()
            )
        })?;
        if !meta.is_dir() {
            continue;
        }
        let type_path = p.join("type");
        let raw_kind = std::fs::read_to_string(&type_path).map_err(|e| {
            format!(
                "Failed to read power supply type `{}`: {e}",
                type_path.display()
            )
        })?;
        let trimmed_kind = raw_kind.trim();
        if trimmed_kind.is_empty() {
            return Err(format!(
                "Empty power supply type in `{}`",
                type_path.display()
            ));
        }
        readable_supply_count += 1;

        if trimmed_kind.eq_ignore_ascii_case("Mains") {
            let online_path = p.join("online");
            let online_raw = std::fs::read_to_string(&online_path).map_err(|e| {
                format!(
                    "Failed to read power supply online state `{}`: {e}",
                    online_path.display()
                )
            })?;
            match online_raw.trim() {
                "1" => saw_mains_online = true,
                "0" => {}
                other => {
                    return Err(format!(
                        "Unexpected power supply online value `{other}` in `{}`",
                        online_path.display()
                    ));
                }
            }
        } else if trimmed_kind.eq_ignore_ascii_case("Battery") {
            let status_path = p.join("status");
            let status_raw = std::fs::read_to_string(&status_path).map_err(|e| {
                format!(
                    "Failed to read battery status `{}`: {e}",
                    status_path.display()
                )
            })?;
            let status = status_raw.trim().to_ascii_lowercase();
            if status.is_empty() {
                return Err(format!(
                    "Empty battery status in `{}`",
                    status_path.display()
                ));
            }
            if status == "discharging" {
                any_battery_discharging = true;
            }
        }
    }

    if readable_supply_count == 0 {
        return Err(format!(
            "No readable power supply entries found in `{}`",
            dir.display()
        ));
    }

    Ok(saw_mains_online && !any_battery_discharging)
}

#[cfg_attr(not(any(target_os = "macos", test)), allow(dead_code))]
pub(crate) fn parse_pmset_ac_power_output(
    out: &std::process::Output,
) -> Result<bool, ScheduleValidationError> {
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        let detail = stderr.trim();
        return Err(ScheduleValidationError::invalid(if detail.is_empty() {
            format!("pmset exited with non-zero status ({})", out.status)
        } else {
            format!(
                "pmset exited with non-zero status ({}): {detail}",
                out.status
            )
        }));
    }
    let text = String::from_utf8_lossy(&out.stdout);
    Ok(text.contains("'AC Power'") || text.contains("AC Power"))
}

/// Probe real host battery state using the shared platform power readers
/// (`/sys/class/power_supply` on Linux, `pmset -g batt` on macOS, PowerLineStatus
/// on Windows, or `SELFWARE_POWER_AC_ONLINE`).
///
/// Returns `Some(true)` when running on battery (`ac_online == false`), `Some(false)`
/// when on AC power (`ac_online == true`), or `None` when power state could not be
/// measured (`AGENTS.md` Rule 3: never silently fabricate AC power when unmeasured).
pub fn probe_host_on_battery() -> Option<bool> {
    detect_ac_power_connected_with_env(None)
        .ok()
        .map(|ac_online| !ac_online)
}

fn detect_ac_power_connected(ctx: &ScheduleContext) -> Result<bool, ScheduleValidationError> {
    detect_ac_power_connected_with_env(ctx.env_override.as_ref())
}

fn detect_ac_power_connected_with_env(
    env_override: Option<&BTreeMap<String, String>>,
) -> Result<bool, ScheduleValidationError> {
    let env_ac_online = match env_override {
        Some(map) => map
            .get("SELFWARE_POWER_AC_ONLINE")
            .and_then(|v| parse_sandbox_env_bool(v)),
        None => std::env::var("SELFWARE_POWER_AC_ONLINE")
            .ok()
            .and_then(|v| parse_sandbox_env_bool(&v)),
    };
    if let Some(b) = env_ac_online {
        return Ok(b);
    }

    #[cfg(target_os = "macos")]
    {
        let mut cmd = std::process::Command::new("pmset");
        crate::safety::process_env::sanitize_std_command_env(&mut cmd);
        let out = cmd.args(["-g", "batt"]).output().map_err(|e| {
            ScheduleValidationError::invalid(format!("Failed to query macOS power state: {e}"))
        })?;
        parse_pmset_ac_power_output(&out)
    }

    #[cfg(target_os = "linux")]
    {
        parse_linux_power_supply_dir(Path::new("/sys/class/power_supply"))
            .map_err(ScheduleValidationError::invalid)
    }

    #[cfg(target_os = "windows")]
    {
        let mut cmd = std::process::Command::new("powershell.exe");
        crate::safety::process_env::sanitize_std_command_env(&mut cmd);
        let out = cmd
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                "Add-Type -AssemblyName System.Windows.Forms; [System.Windows.Forms.SystemInformation]::PowerStatus.PowerLineStatus",
            ])
            .output()
            .map_err(|e| {
                ScheduleValidationError::invalid(format!(
                    "Failed to query Windows power state: {e}"
                ))
            })?;
        if !out.status.success() {
            return Err(ScheduleValidationError::invalid(format!(
                "PowerShell power query exited with non-zero status ({})",
                out.status
            )));
        }
        let text = String::from_utf8_lossy(&out.stdout);
        Ok(text.trim().eq_ignore_ascii_case("Online"))
    }

    #[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
    {
        Err(ScheduleValidationError::invalid(
            "PowerAcConnected trigger is not supported on this platform",
        ))
    }
}

fn compute_file_modified_fingerprint(
    dir: &Path,
    glob_pat: Option<&str>,
) -> Result<(String, usize), ScheduleValidationError> {
    use sha2::{Digest, Sha256};

    let compiled_glob = match glob_pat {
        Some(g) => Some(glob::Pattern::new(g).map_err(|e| {
            ScheduleValidationError::invalid(format!("Invalid FileModified glob `{g}`: {e}"))
        })?),
        None => None,
    };

    let mut records: Vec<(String, u64, u128)> = Vec::new();
    let walker = walkdir::WalkDir::new(dir)
        .follow_links(false)
        .into_iter()
        .filter_entry(|entry| {
            if entry.depth() == 0 {
                return true;
            }
            if entry.path_is_symlink() {
                return false;
            }
            let os_name = entry.file_name();
            let name = os_name.to_string_lossy();
            !crate::safety::source_context::is_private_discovery_dir_name(os_name)
                && !name.eq_ignore_ascii_case(".git")
                && !name.eq_ignore_ascii_case(".selfware")
        });

    for entry in walker.flatten() {
        if entry.path_is_symlink() || !entry.file_type().is_file() {
            continue;
        }
        let Ok(rel) = entry.path().strip_prefix(dir) else {
            continue;
        };
        let rel_slash = rel.to_string_lossy().replace('\\', "/");
        if let Some(ref pat) = compiled_glob {
            let file_name = entry.file_name().to_string_lossy();
            let has_sep = glob_pat.is_some_and(|g| g.contains('/') || g.contains('\\'));
            if !pat.matches(&rel_slash) && (has_sep || !pat.matches(&file_name)) {
                continue;
            }
        }
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        let mtime_nanos = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        records.push((rel_slash, meta.len(), mtime_nanos));
        if records.len() >= MAX_TRIGGER_SCAN_FILES {
            break;
        }
    }

    records.sort();
    let count = records.len();
    let mut hasher = Sha256::new();
    for (rel, len, nanos) in records {
        hasher.update(rel.as_bytes());
        hasher.update(b"\0");
        hasher.update(len.to_le_bytes());
        hasher.update(nanos.to_le_bytes());
    }
    Ok((
        format!("file_mod:{}", hex::encode(hasher.finalize())),
        count,
    ))
}

pub(crate) fn evaluate_event_trigger_checked(
    ctx: &ScheduleContext,
    workdir: &Path,
    trigger: &EventTrigger,
    previous_fingerprint: Option<&str>,
) -> Result<EventTriggerEvaluation, ScheduleValidationError> {
    let norm = validate_event_trigger_checked(ctx, workdir, trigger)?;
    match norm {
        EventTrigger::FileModified { dir, glob } => {
            let (fp, count) = compute_file_modified_fingerprint(Path::new(&dir), glob.as_deref())?;
            let triggered = previous_fingerprint.is_some_and(|prev| prev != fp);
            let detail = if previous_fingerprint.is_none() {
                format!("Initialized FileModified baseline across {count} file(s)")
            } else if triggered {
                format!("Detected file change across {count} watched file(s)")
            } else {
                format!("No file modification detected across {count} watched file(s)")
            };
            Ok(EventTriggerEvaluation {
                triggered,
                fingerprint: Some(fp),
                detail,
            })
        }
        EventTrigger::PowerAcConnected => {
            let ac_online = detect_ac_power_connected(ctx)?;
            let fp = if ac_online {
                "power_ac:online".to_string()
            } else {
                "power_ac:offline".to_string()
            };
            let triggered = ac_online && previous_fingerprint != Some("power_ac:online");
            let detail = if triggered {
                "AC power connected".to_string()
            } else if ac_online {
                "AC power remains connected (already triggered)".to_string()
            } else {
                "Running on battery / AC disconnected".to_string()
            };
            Ok(EventTriggerEvaluation {
                triggered,
                fingerprint: Some(fp),
                detail,
            })
        }
        EventTrigger::GitHeadChanged => {
            let repo = git2::Repository::discover(workdir).map_err(|e| {
                ScheduleValidationError::invalid(format!(
                    "GitHeadChanged trigger requires git repository at `{}`: {e}",
                    workdir.display()
                ))
            })?;
            let fp = match repo.head() {
                Ok(head) => {
                    if let Some(oid) = head.target() {
                        format!("git_head:{oid}")
                    } else if let Ok(commit) = head.peel_to_commit() {
                        format!("git_head:{}", commit.id())
                    } else {
                        format!("git_head:sym:{}", head.name().unwrap_or("HEAD"))
                    }
                }
                Err(_) => "git_head:unborn".to_string(),
            };
            let triggered = previous_fingerprint.is_some_and(|prev| prev != fp);
            let detail = if previous_fingerprint.is_none() {
                format!("Initialized GitHeadChanged baseline ({fp})")
            } else if triggered {
                format!("Git HEAD changed to {fp}")
            } else {
                format!("Git HEAD unchanged ({fp})")
            };
            Ok(EventTriggerEvaluation {
                triggered,
                fingerprint: Some(fp),
                detail,
            })
        }
    }
}

/// Evaluate an [`EventTrigger`] against current workspace/system state and `previous_fingerprint`.
pub fn evaluate_event_trigger(
    ctx: &ScheduleContext,
    workdir: &Path,
    trigger: &EventTrigger,
    previous_fingerprint: Option<&str>,
) -> Result<EventTriggerEvaluation, String> {
    evaluate_event_trigger_checked(ctx, workdir, trigger, previous_fingerprint)
        .map_err(|e| e.message)
}

fn validate_job_name(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("Schedule job `name` must not be empty".to_string());
    }
    if trimmed.len() > MAX_JOB_NAME_LEN {
        return Err(format!(
            "Schedule job `name` exceeds {MAX_JOB_NAME_LEN} character limit"
        ));
    }
    if trimmed
        .chars()
        .any(|c| c.is_control() || matches!(c, '\0' | '/' | '\\'))
    {
        return Err(
            "Schedule job `name` contains disallowed characters (`/`, `\\`, or control chars)"
                .to_string(),
        );
    }
    Ok(trimmed.to_string())
}

fn slugify_name(name: &str) -> String {
    let mut slug = String::new();
    let mut prev_dash = false;
    for ch in name.trim().chars() {
        if ch.is_ascii_alphanumeric() {
            slug.push(ch.to_ascii_lowercase());
            prev_dash = false;
        } else if (ch == '-' || ch == '_' || ch.is_whitespace() || ch == '.') && !prev_dash {
            slug.push(if ch == '_' { '_' } else { '-' });
            prev_dash = true;
        }
    }
    let trimmed = slug.trim_matches(|c| c == '-' || c == '_').to_string();
    if trimmed.is_empty() {
        "job".to_string()
    } else {
        trimmed
    }
}

fn make_unique_id(name: &str, existing: &[ScheduleEntry]) -> String {
    let base = slugify_name(name);
    if !existing.iter().any(|j| j.id == base) {
        return base;
    }
    for n in 2..1000 {
        let cand = format!("{base}-{n}");
        if !existing.iter().any(|j| j.id == cand) {
            return cand;
        }
    }
    format!("{base}-{}", uuid::Uuid::new_v4().simple())
}

fn find_job_index(jobs: &[ScheduleEntry], id_or_name: &str) -> Result<usize, String> {
    let key = id_or_name.trim();
    if key.is_empty() {
        return Err("Job identifier must not be empty".to_string());
    }
    if let Some(pos) = jobs.iter().position(|j| j.id == key) {
        return Ok(pos);
    }
    let exact_name_matches: Vec<usize> = jobs
        .iter()
        .enumerate()
        .filter(|(_, j)| j.name == key)
        .map(|(i, _)| i)
        .collect();
    if exact_name_matches.len() == 1 {
        return Ok(exact_name_matches[0]);
    }
    if exact_name_matches.len() > 1 {
        return Err(format!(
            "Job name `{key}` is ambiguous; pass the explicit job `id`"
        ));
    }
    let ci_matches: Vec<usize> = jobs
        .iter()
        .enumerate()
        .filter(|(_, j)| j.name.eq_ignore_ascii_case(key))
        .map(|(i, _)| i)
        .collect();
    if ci_matches.len() == 1 {
        return Ok(ci_matches[0]);
    }
    Err(format!("Scheduled job `{key}` was not found"))
}

fn canonicalize_workdir_for_compare(raw: &str, cwd: &Path) -> String {
    let empty_map = BTreeMap::new();
    resolve_folder_target_path(raw, Some(cwd), &empty_map)
        .map(|r| norm_slash(&r.effective_path))
        .unwrap_or_else(|_| norm_slash(raw))
}

fn detect_conflicts(
    store: &ScheduleStoreFile,
    exclude_id: Option<&str>,
    candidate_name: Option<&str>,
    candidate_cron: &CronExpr,
    candidate_command: Option<&str>,
    candidate_task: Option<&str>,
    candidate_workdir: &str,
    candidate_enabled: bool,
    now: DateTime<Utc>,
) -> Vec<ScheduleConflict> {
    let mut conflicts = Vec::new();
    let cand_cmd = candidate_command.map(str::trim).filter(|s| !s.is_empty());
    let cand_task = candidate_task.map(str::trim).filter(|s| !s.is_empty());
    let cand_wd = norm_slash(candidate_workdir);

    let window_end = now + Duration::days(OVERLAP_WINDOW_DAYS);
    let cand_runs: BTreeSet<DateTime<Utc>> = if candidate_enabled {
        candidate_cron
            .next_runs_after(now, OVERLAP_SAMPLE_COUNT)
            .into_iter()
            .filter(|dt| *dt <= window_end)
            .collect()
    } else {
        BTreeSet::new()
    };

    for existing in &store.jobs {
        if exclude_id.is_some_and(|ex| ex == existing.id) {
            continue;
        }
        if let Some(name) = candidate_name {
            if existing.name.eq_ignore_ascii_case(name.trim()) {
                conflicts.push(ScheduleConflict {
                    kind: ConflictKind::DuplicateName,
                    existing_id: existing.id.clone(),
                    existing_name: existing.name.clone(),
                    overlap_at: None,
                    detail: format!(
                        "A scheduled job named `{}` (id `{}`) already exists",
                        existing.name, existing.id
                    ),
                });
            }
        }

        let existing_cron = parse_cron(&existing.cron).ok();
        let existing_cmd = existing
            .command
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let existing_task = existing
            .task
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let existing_wd = canonicalize_workdir_for_compare(&existing.workdir, Path::new(&cand_wd));

        if let Some(ref ec) = existing_cron {
            if ec.canonical == candidate_cron.canonical
                && existing_cmd == cand_cmd
                && existing_task == cand_task
                && existing_wd == cand_wd
            {
                conflicts.push(ScheduleConflict {
                    kind: ConflictKind::DuplicateJob,
                    existing_id: existing.id.clone(),
                    existing_name: existing.name.clone(),
                    overlap_at: None,
                    detail: format!(
                        "Identical cron, target, and workdir already registered under `{}` (id `{}`)",
                        existing.name, existing.id
                    ),
                });
            }

            if candidate_enabled && existing.enabled && !cand_runs.is_empty() {
                let existing_runs: Vec<DateTime<Utc>> = ec
                    .next_runs_after(now, OVERLAP_SAMPLE_COUNT)
                    .into_iter()
                    .filter(|dt| *dt <= window_end)
                    .collect();
                if let Some(ts) = existing_runs.into_iter().find(|dt| cand_runs.contains(dt)) {
                    conflicts.push(ScheduleConflict {
                        kind: ConflictKind::OverlappingSchedule,
                        existing_id: existing.id.clone(),
                        existing_name: existing.name.clone(),
                        overlap_at: Some(ts.to_rfc3339()),
                        detail: format!(
                            "Upcoming run at {} overlaps with `{}` (id `{}`)",
                            ts.to_rfc3339(),
                            existing.name,
                            existing.id
                        ),
                    });
                }
            }
        }
    }

    conflicts
}

/// List all scheduled jobs in the store without creating a missing file.
pub fn list_schedules(ctx: &ScheduleContext) -> ScheduleListReport {
    let store_path = match resolve_store_path(
        ctx.store_path.as_deref(),
        &ctx.cwd,
        ctx.home_override.as_deref(),
    ) {
        Ok(p) => p,
        Err(e) => {
            return ScheduleListReport {
                ok: false,
                status: if e.is_safety() {
                    ScheduleStatus::BlockedByGuardrail
                } else {
                    ScheduleStatus::InvalidInput
                },
                store_path: ctx
                    .store_path
                    .as_ref()
                    .map(|p| p.display().to_string())
                    .unwrap_or_default(),
                count: 0,
                jobs: Vec::new(),
                guardrails_triggered: e
                    .guardrail_code()
                    .map(|c| vec![c.to_string()])
                    .unwrap_or_default(),
                remediation: Vec::new(),
                error: Some(e.message().to_string()),
            }
            .redacted();
        }
    };

    match load_store(&store_path) {
        Ok(store) => ScheduleListReport {
            ok: true,
            status: ScheduleStatus::Ok,
            store_path: store_path.display().to_string(),
            count: store.jobs.len(),
            jobs: store.jobs,
            guardrails_triggered: Vec::new(),
            remediation: Vec::new(),
            error: None,
        }
        .redacted(),
        Err(e) => ScheduleListReport {
            ok: false,
            status: if e.is_safety() {
                ScheduleStatus::BlockedByGuardrail
            } else {
                ScheduleStatus::InvalidInput
            },
            store_path: store_path.display().to_string(),
            count: 0,
            jobs: Vec::new(),
            guardrails_triggered: e
                .guardrail_code()
                .map(|c| vec![c.to_string()])
                .unwrap_or_default(),
            remediation: Vec::new(),
            error: Some(e.message().to_string()),
        }
        .redacted(),
    }
}

/// Validate a cron expression (or stored job ID), optional command/task, and
/// workdir, returning upcoming run timestamps and duplicate/overlap conflicts.
pub fn check_schedule(ctx: &ScheduleContext, req: &ScheduleCheckRequest) -> ScheduleCheckReport {
    let store_path_res = resolve_store_path(
        ctx.store_path.as_deref(),
        &ctx.cwd,
        ctx.home_override.as_deref(),
    );
    let store = match store_path_res {
        Ok(ref p) => match load_store(p) {
            Ok(s) => s,
            Err(e) => {
                return ScheduleCheckReport {
                    ok: false,
                    status: if e.is_safety() {
                        ScheduleStatus::BlockedByGuardrail
                    } else {
                        ScheduleStatus::InvalidInput
                    },
                    valid: false,
                    cron: req
                        .expr
                        .clone()
                        .or_else(|| req.id_or_expr.clone())
                        .unwrap_or_default(),
                    normalized_cron: None,
                    workdir_valid: false,
                    command_valid: false,
                    next_runs: Vec::new(),
                    conflicts: Vec::new(),
                    duplicates: Vec::new(),
                    overlaps: Vec::new(),
                    guardrails_triggered: e
                        .guardrail_code()
                        .map(|c| vec![c.to_string()])
                        .unwrap_or_default(),
                    remediation: Vec::new(),
                    error: Some(e.message().to_string()),
                }
                .redacted();
            }
        },
        Err(e) => {
            return ScheduleCheckReport {
                ok: false,
                status: if e.is_safety() {
                    ScheduleStatus::BlockedByGuardrail
                } else {
                    ScheduleStatus::InvalidInput
                },
                valid: false,
                cron: req
                    .expr
                    .clone()
                    .or_else(|| req.id_or_expr.clone())
                    .unwrap_or_default(),
                normalized_cron: None,
                workdir_valid: false,
                command_valid: false,
                next_runs: Vec::new(),
                conflicts: Vec::new(),
                duplicates: Vec::new(),
                overlaps: Vec::new(),
                guardrails_triggered: e
                    .guardrail_code()
                    .map(|c| vec![c.to_string()])
                    .unwrap_or_default(),
                remediation: Vec::new(),
                error: Some(e.message().to_string()),
            }
            .redacted();
        }
    };

    let mut exclude_id: Option<String> = None;
    let mut existing_job: Option<&ScheduleEntry> = None;

    let raw_expr = match (
        req.id_or_expr
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty()),
        req.expr.as_deref().map(str::trim).filter(|s| !s.is_empty()),
    ) {
        (Some(id_or_ex), Some(ex)) => {
            if let Ok(idx) = find_job_index(&store.jobs, id_or_ex) {
                exclude_id = Some(store.jobs[idx].id.clone());
                existing_job = Some(&store.jobs[idx]);
                ex.to_string()
            } else if id_or_ex == ex {
                ex.to_string()
            } else {
                return ScheduleCheckReport {
                    ok: false,
                    status: ScheduleStatus::InvalidInput,
                    valid: false,
                    cron: ex.to_string(),
                    normalized_cron: None,
                    workdir_valid: false,
                    command_valid: false,
                    next_runs: Vec::new(),
                    conflicts: Vec::new(),
                    duplicates: Vec::new(),
                    overlaps: Vec::new(),
                    guardrails_triggered: Vec::new(),
                    remediation: vec![
                        "Provide either a positional cron expression/job ID or `--expr`, not two conflicting expressions."
                            .to_string(),
                    ],
                    error: Some(format!(
                        "Conflicting positional `{id_or_ex}` and `--expr` `{ex}`"
                    )),
                }
                .redacted();
            }
        }
        (Some(id_or_ex), None) => {
            if let Ok(idx) = find_job_index(&store.jobs, id_or_ex) {
                exclude_id = Some(store.jobs[idx].id.clone());
                existing_job = Some(&store.jobs[idx]);
                store.jobs[idx].cron.clone()
            } else {
                id_or_ex.to_string()
            }
        }
        (None, Some(ex)) => ex.to_string(),
        (None, None) => {
            return ScheduleCheckReport {
                ok: false,
                status: ScheduleStatus::InvalidInput,
                valid: false,
                cron: String::new(),
                normalized_cron: None,
                workdir_valid: false,
                command_valid: false,
                next_runs: Vec::new(),
                conflicts: Vec::new(),
                duplicates: Vec::new(),
                overlaps: Vec::new(),
                guardrails_triggered: Vec::new(),
                remediation: vec![
                    "Pass a 5-field cron expression (e.g. `\"0 * * * *\"`) or an existing job ID."
                        .to_string(),
                ],
                error: Some("Missing cron expression or job ID for `schedule check`".to_string()),
            }
            .redacted();
        }
    };

    let parsed_cron = match parse_cron(&raw_expr) {
        Ok(c) => c,
        Err(err) => {
            return ScheduleCheckReport {
                ok: false,
                status: ScheduleStatus::InvalidInput,
                valid: false,
                cron: raw_expr,
                normalized_cron: None,
                workdir_valid: false,
                command_valid: false,
                next_runs: Vec::new(),
                conflicts: Vec::new(),
                duplicates: Vec::new(),
                overlaps: Vec::new(),
                guardrails_triggered: Vec::new(),
                remediation: vec![
                    "Use a valid 5-field POSIX cron (`min hour dom month dow`) or macro (`@hourly`, `@daily`, `@weekly`, `@monthly`, `@yearly`)."
                        .to_string(),
                ],
                error: Some(err),
            }
            .redacted();
        }
    };

    let eff_workdir = req
        .workdir
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .or_else(|| existing_job.map(|j| j.workdir.clone()))
        .unwrap_or_else(|| ctx.cwd.to_string_lossy().into_owned());

    let validated_wd = match validate_schedule_workdir(ctx, &eff_workdir) {
        Ok(w) => w,
        Err(err) => {
            return ScheduleCheckReport {
                ok: false,
                status: err.status,
                valid: false,
                cron: parsed_cron.raw,
                normalized_cron: Some(parsed_cron.canonical),
                workdir_valid: false,
                command_valid: false,
                next_runs: Vec::new(),
                conflicts: Vec::new(),
                duplicates: Vec::new(),
                overlaps: Vec::new(),
                guardrails_triggered: err.guardrails,
                remediation: err.remediation,
                error: Some(err.message),
            }
            .redacted();
        }
    };

    let eff_cmd = req
        .command
        .as_deref()
        .or_else(|| existing_job.and_then(|j| j.command.as_deref()));
    let eff_task = req
        .task
        .as_deref()
        .or_else(|| existing_job.and_then(|j| j.task.as_deref()));
    let (norm_cmd, norm_task) = if eff_cmd.is_some() || eff_task.is_some() {
        match validate_schedule_target(ctx, &validated_wd, eff_cmd, eff_task) {
            Ok(pair) => pair,
            Err(err) => {
                return ScheduleCheckReport {
                    ok: false,
                    status: err.status,
                    valid: false,
                    cron: parsed_cron.raw,
                    normalized_cron: Some(parsed_cron.canonical),
                    workdir_valid: true,
                    command_valid: false,
                    next_runs: Vec::new(),
                    conflicts: Vec::new(),
                    duplicates: Vec::new(),
                    overlaps: Vec::new(),
                    guardrails_triggered: err.guardrails,
                    remediation: err.remediation,
                    error: Some(err.message),
                }
                .redacted();
            }
        }
    } else {
        (None, None)
    };

    let now = Utc::now();
    let next_runs: Vec<String> = parsed_cron
        .next_runs_after(now, 5)
        .into_iter()
        .map(|dt| dt.to_rfc3339())
        .collect();

    let conflicts = detect_conflicts(
        &store,
        exclude_id.as_deref(),
        req.name.as_deref(),
        &parsed_cron,
        norm_cmd.as_deref(),
        norm_task.as_deref(),
        &validated_wd.display_path,
        true,
        now,
    );
    let duplicates: Vec<ScheduleConflict> = conflicts
        .iter()
        .filter(|c| {
            matches!(
                c.kind,
                ConflictKind::DuplicateName | ConflictKind::DuplicateJob
            )
        })
        .cloned()
        .collect();
    let overlaps: Vec<ScheduleConflict> = conflicts
        .iter()
        .filter(|c| c.kind == ConflictKind::OverlappingSchedule)
        .cloned()
        .collect();

    ScheduleCheckReport {
        ok: true,
        status: ScheduleStatus::Ok,
        valid: true,
        cron: parsed_cron.raw,
        normalized_cron: Some(parsed_cron.canonical),
        workdir_valid: true,
        command_valid: true,
        next_runs,
        conflicts,
        duplicates,
        overlaps,
        guardrails_triggered: Vec::new(),
        remediation: Vec::new(),
        error: None,
    }
    .redacted()
}

/// Add a new scheduled job after validating cron, workdir, command/task, and
/// store safety. Refuses duplicate names or identical jobs without touching disk.
pub fn add_schedule(ctx: &ScheduleContext, req: &ScheduleAddRequest) -> ScheduleMutationReport {
    add_or_upsert_schedule(ctx, req, None, false, false)
}

/// Add a new scheduled job with optional [`EventTrigger`] and OS desktop `notify` flag.
pub fn add_schedule_with_opts(
    ctx: &ScheduleContext,
    req: &ScheduleAddRequest,
    event_trigger: Option<EventTrigger>,
    notify: bool,
) -> ScheduleMutationReport {
    add_or_upsert_schedule(ctx, req, event_trigger, notify, false)
}

/// Upsert a scheduled job by `name` (used by `schedule_set` tool).
pub fn upsert_schedule(ctx: &ScheduleContext, req: &ScheduleAddRequest) -> ScheduleMutationReport {
    add_or_upsert_schedule(ctx, req, None, false, true)
}

/// Upsert a scheduled job by `name` with optional [`EventTrigger`] and OS desktop `notify` flag.
pub fn upsert_schedule_with_opts(
    ctx: &ScheduleContext,
    req: &ScheduleAddRequest,
    event_trigger: Option<EventTrigger>,
    notify: bool,
) -> ScheduleMutationReport {
    add_or_upsert_schedule(ctx, req, event_trigger, notify, true)
}

fn add_or_upsert_schedule(
    ctx: &ScheduleContext,
    req: &ScheduleAddRequest,
    event_trigger: Option<EventTrigger>,
    notify: bool,
    allow_upsert_by_name: bool,
) -> ScheduleMutationReport {
    let store_path = match resolve_store_path(
        ctx.store_path.as_deref(),
        &ctx.cwd,
        ctx.home_override.as_deref(),
    ) {
        Ok(p) => p,
        Err(e) => {
            return ScheduleMutationReport {
                ok: false,
                status: if e.is_safety() {
                    ScheduleStatus::BlockedByGuardrail
                } else {
                    ScheduleStatus::InvalidInput
                },
                action_taken: e.message().to_string(),
                store_path: ctx
                    .store_path
                    .as_ref()
                    .map(|p| p.display().to_string())
                    .unwrap_or_default(),
                job: None,
                removed_id: None,
                conflicts: Vec::new(),
                guardrails_triggered: e
                    .guardrail_code()
                    .map(|c| vec![c.to_string()])
                    .unwrap_or_default(),
                remediation: Vec::new(),
                error: Some(e.message().to_string()),
            }
            .redacted();
        }
    };
    let store_display = store_path.display().to_string();

    let name = match validate_job_name(&req.name) {
        Ok(n) => n,
        Err(err) => {
            return ScheduleMutationReport {
                ok: false,
                status: ScheduleStatus::InvalidInput,
                action_taken: err.clone(),
                store_path: store_display,
                job: None,
                removed_id: None,
                conflicts: Vec::new(),
                guardrails_triggered: Vec::new(),
                remediation: Vec::new(),
                error: Some(err),
            }
            .redacted();
        }
    };

    let parsed_cron = match parse_cron(&req.cron) {
        Ok(c) => c,
        Err(err) => {
            return ScheduleMutationReport {
                ok: false,
                status: ScheduleStatus::InvalidInput,
                action_taken: err.clone(),
                store_path: store_display,
                job: None,
                removed_id: None,
                conflicts: Vec::new(),
                guardrails_triggered: Vec::new(),
                remediation: vec![
                    "Use a valid 5-field cron expression (`min hour dom month dow`) or macro (`@hourly`, `@daily`, `@weekly`, `@monthly`, `@yearly`)."
                        .to_string(),
                ],
                error: Some(err),
            }
            .redacted();
        }
    };

    let raw_workdir = req
        .workdir
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| ctx.cwd.to_string_lossy().into_owned());

    let validated_wd = match validate_schedule_workdir(ctx, &raw_workdir) {
        Ok(w) => w,
        Err(err) => {
            return ScheduleMutationReport {
                ok: false,
                status: err.status,
                action_taken: err.message.clone(),
                store_path: store_display,
                job: None,
                removed_id: None,
                conflicts: Vec::new(),
                guardrails_triggered: err.guardrails,
                remediation: err.remediation,
                error: Some(err.message),
            }
            .redacted();
        }
    };

    let (norm_cmd, norm_task) = match validate_schedule_target(
        ctx,
        &validated_wd,
        req.command.as_deref(),
        req.task.as_deref(),
    ) {
        Ok(pair) => pair,
        Err(err) => {
            return ScheduleMutationReport {
                ok: false,
                status: err.status,
                action_taken: err.message.clone(),
                store_path: store_display,
                job: None,
                removed_id: None,
                conflicts: Vec::new(),
                guardrails_triggered: err.guardrails,
                remediation: err.remediation,
                error: Some(err.message),
            }
            .redacted();
        }
    };

    let (norm_trigger, initial_trigger_fp) = match event_trigger {
        Some(ref trig) => {
            let norm = match validate_event_trigger_checked(ctx, &validated_wd.canonical_path, trig)
            {
                Ok(t) => t,
                Err(err) => {
                    return ScheduleMutationReport {
                        ok: false,
                        status: err.status,
                        action_taken: err.message.clone(),
                        store_path: store_display,
                        job: None,
                        removed_id: None,
                        conflicts: Vec::new(),
                        guardrails_triggered: err.guardrails,
                        remediation: err.remediation,
                        error: Some(err.message),
                    }
                    .redacted();
                }
            };
            let seed_fp = match norm {
                EventTrigger::PowerAcConnected => None,
                EventTrigger::FileModified { .. } | EventTrigger::GitHeadChanged => {
                    evaluate_event_trigger_checked(ctx, &validated_wd.canonical_path, &norm, None)
                        .ok()
                        .and_then(|e| e.fingerprint)
                }
            };
            (Some(norm), seed_fp)
        }
        None => (None, None),
    };

    let mut store = match load_store(&store_path) {
        Ok(s) => s,
        Err(e) => {
            return ScheduleMutationReport {
                ok: false,
                status: if e.is_safety() {
                    ScheduleStatus::BlockedByGuardrail
                } else {
                    ScheduleStatus::InvalidInput
                },
                action_taken: e.message().to_string(),
                store_path: store_display,
                job: None,
                removed_id: None,
                conflicts: Vec::new(),
                guardrails_triggered: e
                    .guardrail_code()
                    .map(|c| vec![c.to_string()])
                    .unwrap_or_default(),
                remediation: Vec::new(),
                error: Some(e.message().to_string()),
            }
            .redacted();
        }
    };

    let now = Utc::now();
    let existing_idx = if allow_upsert_by_name {
        let slug = slugify_name(&name);
        store
            .jobs
            .iter()
            .position(|j| j.name.eq_ignore_ascii_case(&name) || j.id == slug)
    } else {
        None
    };
    let exclude_id = existing_idx.map(|i| store.jobs[i].id.clone());

    let conflicts = detect_conflicts(
        &store,
        exclude_id.as_deref(),
        Some(&name),
        &parsed_cron,
        norm_cmd.as_deref(),
        norm_task.as_deref(),
        &validated_wd.display_path,
        req.enabled,
        now,
    );

    if let Some(dup) = conflicts.iter().find(|c| {
        matches!(
            c.kind,
            ConflictKind::DuplicateName | ConflictKind::DuplicateJob
        )
    }) {
        return ScheduleMutationReport {
            ok: false,
            status: ScheduleStatus::Conflict,
            action_taken: dup.detail.clone(),
            store_path: store_display,
            job: None,
            removed_id: None,
            conflicts: conflicts.clone(),
            guardrails_triggered: Vec::new(),
            remediation: vec![
                "Use `schedule update` to modify an existing job, or choose a distinct name and schedule."
                    .to_string(),
            ],
            error: Some(dup.detail.clone()),
        }
        .redacted();
    }

    let now_str = now.to_rfc3339();
    let (action_taken, entry) = if let Some(idx) = existing_idx {
        let job = &mut store.jobs[idx];
        job.name = name;
        job.cron = parsed_cron.raw;
        job.command = norm_cmd;
        job.task = norm_task;
        job.workdir = validated_wd.display_path;
        job.enabled = req.enabled;
        if job.event_trigger != norm_trigger {
            job.event_trigger = norm_trigger;
            job.last_trigger_fingerprint = initial_trigger_fp;
        }
        job.notify = notify;
        job.updated_at = now_str;
        (format!("Updated scheduled job `{}`", job.id), job.clone())
    } else {
        let id = make_unique_id(&name, &store.jobs);
        let entry = ScheduleEntry {
            id: id.clone(),
            name,
            cron: parsed_cron.raw,
            command: norm_cmd,
            task: norm_task,
            workdir: validated_wd.display_path,
            enabled: req.enabled,
            event_trigger: norm_trigger,
            last_trigger_fingerprint: initial_trigger_fp,
            notify,
            created_at: now_str.clone(),
            updated_at: now_str,
            last_run_at: None,
            last_status: None,
            last_exit_code: None,
            last_spawn_error_at: None,
            spawn_retry_count: 0,
        };
        store.jobs.push(entry.clone());
        (format!("Added scheduled job `{id}`"), entry)
    };

    if let Err(e) = save_store(&store_path, &store) {
        return ScheduleMutationReport {
            ok: false,
            status: if e.is_safety() {
                ScheduleStatus::BlockedByGuardrail
            } else {
                ScheduleStatus::InvalidInput
            },
            action_taken: e.message().to_string(),
            store_path: store_display,
            job: None,
            removed_id: None,
            conflicts,
            guardrails_triggered: e
                .guardrail_code()
                .map(|c| vec![c.to_string()])
                .unwrap_or_default(),
            remediation: Vec::new(),
            error: Some(e.message().to_string()),
        }
        .redacted();
    }

    ScheduleMutationReport {
        ok: true,
        status: ScheduleStatus::Ok,
        action_taken,
        store_path: store_display,
        job: Some(entry),
        removed_id: None,
        conflicts,
        guardrails_triggered: Vec::new(),
        remediation: Vec::new(),
        error: None,
    }
    .redacted()
}

/// Update an existing scheduled job by `id` or unique `name`.
pub fn update_schedule(
    ctx: &ScheduleContext,
    req: &ScheduleUpdateRequest,
) -> ScheduleMutationReport {
    let store_path = match resolve_store_path(
        ctx.store_path.as_deref(),
        &ctx.cwd,
        ctx.home_override.as_deref(),
    ) {
        Ok(p) => p,
        Err(e) => {
            return ScheduleMutationReport {
                ok: false,
                status: if e.is_safety() {
                    ScheduleStatus::BlockedByGuardrail
                } else {
                    ScheduleStatus::InvalidInput
                },
                action_taken: e.message().to_string(),
                store_path: ctx
                    .store_path
                    .as_ref()
                    .map(|p| p.display().to_string())
                    .unwrap_or_default(),
                job: None,
                removed_id: None,
                conflicts: Vec::new(),
                guardrails_triggered: e
                    .guardrail_code()
                    .map(|c| vec![c.to_string()])
                    .unwrap_or_default(),
                remediation: Vec::new(),
                error: Some(e.message().to_string()),
            }
            .redacted();
        }
    };
    let store_display = store_path.display().to_string();

    let mut store = match load_store(&store_path) {
        Ok(s) => s,
        Err(e) => {
            return ScheduleMutationReport {
                ok: false,
                status: if e.is_safety() {
                    ScheduleStatus::BlockedByGuardrail
                } else {
                    ScheduleStatus::InvalidInput
                },
                action_taken: e.message().to_string(),
                store_path: store_display,
                job: None,
                removed_id: None,
                conflicts: Vec::new(),
                guardrails_triggered: e
                    .guardrail_code()
                    .map(|c| vec![c.to_string()])
                    .unwrap_or_default(),
                remediation: Vec::new(),
                error: Some(e.message().to_string()),
            }
            .redacted();
        }
    };

    let idx = match find_job_index(&store.jobs, &req.id) {
        Ok(i) => i,
        Err(err) => {
            return ScheduleMutationReport {
                ok: false,
                status: ScheduleStatus::NotFound,
                action_taken: err.clone(),
                store_path: store_display,
                job: None,
                removed_id: None,
                conflicts: Vec::new(),
                guardrails_triggered: Vec::new(),
                remediation: vec![
                    "Run `selfware schedule list --json` to inspect existing job IDs.".to_string(),
                ],
                error: Some(err),
            }
            .redacted();
        }
    };

    let current = store.jobs[idx].clone();
    let new_name = match req.name.as_deref() {
        Some(n) => match validate_job_name(n) {
            Ok(v) => v,
            Err(err) => {
                return ScheduleMutationReport {
                    ok: false,
                    status: ScheduleStatus::InvalidInput,
                    action_taken: err.clone(),
                    store_path: store_display,
                    job: None,
                    removed_id: None,
                    conflicts: Vec::new(),
                    guardrails_triggered: Vec::new(),
                    remediation: Vec::new(),
                    error: Some(err),
                }
                .redacted();
            }
        },
        None => current.name.clone(),
    };

    let new_cron_str = req.cron.as_deref().unwrap_or(&current.cron);
    let parsed_cron = match parse_cron(new_cron_str) {
        Ok(c) => c,
        Err(err) => {
            return ScheduleMutationReport {
                ok: false,
                status: ScheduleStatus::InvalidInput,
                action_taken: err.clone(),
                store_path: store_display,
                job: None,
                removed_id: None,
                conflicts: Vec::new(),
                guardrails_triggered: Vec::new(),
                remediation: Vec::new(),
                error: Some(err),
            }
            .redacted();
        }
    };

    let new_wd_raw = req.workdir.as_deref().unwrap_or(&current.workdir);
    let validated_wd = match validate_schedule_workdir(ctx, new_wd_raw) {
        Ok(w) => w,
        Err(err) => {
            return ScheduleMutationReport {
                ok: false,
                status: err.status,
                action_taken: err.message.clone(),
                store_path: store_display,
                job: None,
                removed_id: None,
                conflicts: Vec::new(),
                guardrails_triggered: err.guardrails,
                remediation: err.remediation,
                error: Some(err.message),
            }
            .redacted();
        }
    };

    if let Some(ref trig) = current.event_trigger {
        if let Err(err) = validate_event_trigger_checked(ctx, &validated_wd.canonical_path, trig) {
            return ScheduleMutationReport {
                ok: false,
                status: err.status,
                action_taken: err.message.clone(),
                store_path: store_display,
                job: None,
                removed_id: None,
                conflicts: Vec::new(),
                guardrails_triggered: err.guardrails,
                remediation: err.remediation,
                error: Some(err.message),
            }
            .redacted();
        }
    }

    let (eff_cmd, eff_task) = match (req.command.as_deref(), req.task.as_deref()) {
        (Some(c), Some(t)) => (Some(c), Some(t)),
        (Some(c), None) => (Some(c), None),
        (None, Some(t)) => (None, Some(t)),
        (None, None) => (current.command.as_deref(), current.task.as_deref()),
    };

    let (norm_cmd, norm_task) =
        match validate_schedule_target(ctx, &validated_wd, eff_cmd, eff_task) {
            Ok(pair) => pair,
            Err(err) => {
                return ScheduleMutationReport {
                    ok: false,
                    status: err.status,
                    action_taken: err.message.clone(),
                    store_path: store_display,
                    job: None,
                    removed_id: None,
                    conflicts: Vec::new(),
                    guardrails_triggered: err.guardrails,
                    remediation: err.remediation,
                    error: Some(err.message),
                }
                .redacted();
            }
        };

    let new_enabled = req.enabled.unwrap_or(current.enabled);
    let now = Utc::now();
    let conflicts = detect_conflicts(
        &store,
        Some(&current.id),
        Some(&new_name),
        &parsed_cron,
        norm_cmd.as_deref(),
        norm_task.as_deref(),
        &validated_wd.display_path,
        new_enabled,
        now,
    );
    if let Some(dup_detail) = conflicts
        .iter()
        .find(|c| {
            matches!(
                c.kind,
                ConflictKind::DuplicateName | ConflictKind::DuplicateJob
            )
        })
        .map(|c| c.detail.clone())
    {
        return ScheduleMutationReport {
            ok: false,
            status: ScheduleStatus::Conflict,
            action_taken: dup_detail.clone(),
            store_path: store_display,
            job: None,
            removed_id: None,
            conflicts,
            guardrails_triggered: Vec::new(),
            remediation: Vec::new(),
            error: Some(dup_detail),
        }
        .redacted();
    }

    let updated = {
        let job = &mut store.jobs[idx];
        job.name = new_name;
        job.cron = parsed_cron.raw;
        job.command = norm_cmd;
        job.task = norm_task;
        job.workdir = validated_wd.display_path;
        job.enabled = new_enabled;
        job.updated_at = now.to_rfc3339();
        job.clone()
    };

    if let Err(e) = save_store(&store_path, &store) {
        return ScheduleMutationReport {
            ok: false,
            status: if e.is_safety() {
                ScheduleStatus::BlockedByGuardrail
            } else {
                ScheduleStatus::InvalidInput
            },
            action_taken: e.message().to_string(),
            store_path: store_display,
            job: None,
            removed_id: None,
            conflicts,
            guardrails_triggered: e
                .guardrail_code()
                .map(|c| vec![c.to_string()])
                .unwrap_or_default(),
            remediation: Vec::new(),
            error: Some(e.message().to_string()),
        }
        .redacted();
    }

    ScheduleMutationReport {
        ok: true,
        status: ScheduleStatus::Ok,
        action_taken: format!("Updated scheduled job `{}`", updated.id),
        store_path: store_display,
        job: Some(updated),
        removed_id: None,
        conflicts,
        guardrails_triggered: Vec::new(),
        remediation: Vec::new(),
        error: None,
    }
    .redacted()
}

/// Enable or disable an existing scheduled job by `id` or unique `name`.
pub fn set_schedule_enabled(
    ctx: &ScheduleContext,
    id_or_name: &str,
    enabled: bool,
) -> ScheduleMutationReport {
    let store_path = match resolve_store_path(
        ctx.store_path.as_deref(),
        &ctx.cwd,
        ctx.home_override.as_deref(),
    ) {
        Ok(p) => p,
        Err(e) => {
            return ScheduleMutationReport {
                ok: false,
                status: if e.is_safety() {
                    ScheduleStatus::BlockedByGuardrail
                } else {
                    ScheduleStatus::InvalidInput
                },
                action_taken: e.message().to_string(),
                store_path: ctx
                    .store_path
                    .as_ref()
                    .map(|p| p.display().to_string())
                    .unwrap_or_default(),
                job: None,
                removed_id: None,
                conflicts: Vec::new(),
                guardrails_triggered: e
                    .guardrail_code()
                    .map(|c| vec![c.to_string()])
                    .unwrap_or_default(),
                remediation: Vec::new(),
                error: Some(e.message().to_string()),
            }
            .redacted();
        }
    };
    let store_display = store_path.display().to_string();

    let mut store = match load_store(&store_path) {
        Ok(s) => s,
        Err(e) => {
            return ScheduleMutationReport {
                ok: false,
                status: if e.is_safety() {
                    ScheduleStatus::BlockedByGuardrail
                } else {
                    ScheduleStatus::InvalidInput
                },
                action_taken: e.message().to_string(),
                store_path: store_display,
                job: None,
                removed_id: None,
                conflicts: Vec::new(),
                guardrails_triggered: e
                    .guardrail_code()
                    .map(|c| vec![c.to_string()])
                    .unwrap_or_default(),
                remediation: Vec::new(),
                error: Some(e.message().to_string()),
            }
            .redacted();
        }
    };

    let idx = match find_job_index(&store.jobs, id_or_name) {
        Ok(i) => i,
        Err(err) => {
            return ScheduleMutationReport {
                ok: false,
                status: ScheduleStatus::NotFound,
                action_taken: err.clone(),
                store_path: store_display,
                job: None,
                removed_id: None,
                conflicts: Vec::new(),
                guardrails_triggered: Vec::new(),
                remediation: vec![
                    "Run `selfware schedule list --json` to inspect existing job IDs.".to_string(),
                ],
                error: Some(err),
            }
            .redacted();
        }
    };

    let updated = {
        let job = &mut store.jobs[idx];
        job.enabled = enabled;
        job.updated_at = Utc::now().to_rfc3339();
        job.clone()
    };

    if let Err(e) = save_store(&store_path, &store) {
        return ScheduleMutationReport {
            ok: false,
            status: if e.is_safety() {
                ScheduleStatus::BlockedByGuardrail
            } else {
                ScheduleStatus::InvalidInput
            },
            action_taken: e.message().to_string(),
            store_path: store_display,
            job: None,
            removed_id: None,
            conflicts: Vec::new(),
            guardrails_triggered: e
                .guardrail_code()
                .map(|c| vec![c.to_string()])
                .unwrap_or_default(),
            remediation: Vec::new(),
            error: Some(e.message().to_string()),
        }
        .redacted();
    }

    let verb = if enabled { "Enabled" } else { "Disabled" };
    ScheduleMutationReport {
        ok: true,
        status: ScheduleStatus::Ok,
        action_taken: format!("{verb} scheduled job `{}`", updated.id),
        store_path: store_display,
        job: Some(updated),
        removed_id: None,
        conflicts: Vec::new(),
        guardrails_triggered: Vec::new(),
        remediation: Vec::new(),
        error: None,
    }
    .redacted()
}

/// Remove a scheduled job by `id` or unique `name`. Never creates a missing store file.
pub fn remove_schedule(ctx: &ScheduleContext, id_or_name: &str) -> ScheduleMutationReport {
    let store_path = match resolve_store_path(
        ctx.store_path.as_deref(),
        &ctx.cwd,
        ctx.home_override.as_deref(),
    ) {
        Ok(p) => p,
        Err(e) => {
            return ScheduleMutationReport {
                ok: false,
                status: if e.is_safety() {
                    ScheduleStatus::BlockedByGuardrail
                } else {
                    ScheduleStatus::InvalidInput
                },
                action_taken: e.message().to_string(),
                store_path: ctx
                    .store_path
                    .as_ref()
                    .map(|p| p.display().to_string())
                    .unwrap_or_default(),
                job: None,
                removed_id: None,
                conflicts: Vec::new(),
                guardrails_triggered: e
                    .guardrail_code()
                    .map(|c| vec![c.to_string()])
                    .unwrap_or_default(),
                remediation: Vec::new(),
                error: Some(e.message().to_string()),
            }
            .redacted();
        }
    };
    let store_display = store_path.display().to_string();

    let mut store = match load_store(&store_path) {
        Ok(s) => s,
        Err(e) => {
            return ScheduleMutationReport {
                ok: false,
                status: if e.is_safety() {
                    ScheduleStatus::BlockedByGuardrail
                } else {
                    ScheduleStatus::InvalidInput
                },
                action_taken: e.message().to_string(),
                store_path: store_display,
                job: None,
                removed_id: None,
                conflicts: Vec::new(),
                guardrails_triggered: e
                    .guardrail_code()
                    .map(|c| vec![c.to_string()])
                    .unwrap_or_default(),
                remediation: Vec::new(),
                error: Some(e.message().to_string()),
            }
            .redacted();
        }
    };

    let idx = match find_job_index(&store.jobs, id_or_name) {
        Ok(i) => i,
        Err(err) => {
            return ScheduleMutationReport {
                ok: false,
                status: ScheduleStatus::NotFound,
                action_taken: err.clone(),
                store_path: store_display,
                job: None,
                removed_id: None,
                conflicts: Vec::new(),
                guardrails_triggered: Vec::new(),
                remediation: vec![
                    "Run `selfware schedule list --json` to inspect existing job IDs.".to_string(),
                ],
                error: Some(err),
            }
            .redacted();
        }
    };

    let removed = store.jobs.remove(idx);
    if let Err(e) = save_store(&store_path, &store) {
        return ScheduleMutationReport {
            ok: false,
            status: if e.is_safety() {
                ScheduleStatus::BlockedByGuardrail
            } else {
                ScheduleStatus::InvalidInput
            },
            action_taken: e.message().to_string(),
            store_path: store_display,
            job: None,
            removed_id: None,
            conflicts: Vec::new(),
            guardrails_triggered: e
                .guardrail_code()
                .map(|c| vec![c.to_string()])
                .unwrap_or_default(),
            remediation: Vec::new(),
            error: Some(e.message().to_string()),
        }
        .redacted();
    }

    ScheduleMutationReport {
        ok: true,
        status: ScheduleStatus::Ok,
        action_taken: format!("Removed scheduled job `{}`", removed.id),
        store_path: store_display,
        removed_id: Some(removed.id.clone()),
        job: Some(removed),
        conflicts: Vec::new(),
        guardrails_triggered: Vec::new(),
        remediation: Vec::new(),
        error: None,
    }
    .redacted()
}

#[cfg(test)]
#[path = "../../tests/unit/schedule/schedule_test.rs"]
mod tests;
