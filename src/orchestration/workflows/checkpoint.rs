//! Per-step checkpointing and resume for workflow runs.
//!
//! A checkpointed run writes `<workspace>/.selfware/workflows/<run-id>.json`
//! after every top-level step: the variables, the step results and, for
//! each completed top-level step, a fingerprint of its definition.
//! `selfware workflow run <file> --resume <run-id>` reloads it, restores the
//! variables, and skips every top-level step that completed with an
//! unchanged definition — so a completed LLM step is not re-billed. Failed,
//! skipped and never-reached steps run again; a step whose definition was
//! edited since the checkpoint runs again too.
//!
//! The unit of resume is the top-level step: a `condition`, `loop` or
//! `until` block that did not complete is re-run as a whole.

use super::{
    StepResult, StepStatus, StepType, VarValue, Workflow, WorkflowStatus, WorkflowStep,
    WorkflowStopReason, WorkflowTelemetry,
};
use anyhow::{anyhow, bail, Context as _, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};

/// On-disk checkpoint format version.
pub const CHECKPOINT_FORMAT_VERSION: u32 = 1;

/// Longest accepted run id.
const MAX_RUN_ID_LEN: usize = 128;

/// Persisted state of one workflow run.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WorkflowCheckpoint {
    /// Format version ([`CHECKPOINT_FORMAT_VERSION`]).
    pub version: u32,
    /// Run id (also the file stem).
    pub run_id: String,
    /// Workflow the run executes.
    pub workflow_name: String,
    /// Status when the checkpoint was written (`running` while in flight).
    pub status: WorkflowStatus,
    /// Workflow variables (inputs, step outputs, `set_var` values).
    pub variables: HashMap<String, VarValue>,
    /// Effective coerced workflow inputs recorded for this run.
    #[serde(default)]
    pub effective_inputs: BTreeMap<String, VarValue>,
    /// Canonical SHA-256 digest of the workflow's effective coerced inputs.
    /// Missing (`None`) on legacy checkpoints fails closed by invalidating cached steps.
    #[serde(default)]
    pub effective_inputs_digest: Option<String>,
    /// Step results (including control-flow-managed and `id@n` entries).
    pub step_results: HashMap<String, StepResult>,
    /// Top-level steps that completed, mapped to their definition
    /// fingerprint ([`step_fingerprint`]).
    pub completed_steps: BTreeMap<String, String>,
    /// Per-step effective resume fingerprint binding `(step_fingerprint(step),
    /// canonical_effective_step_inputs_and_referenced_vars,
    /// ordered_upstream_depends_on_step_ids_and_output_hashes)`.
    /// Missing entries fail closed by invalidating that step's cached result.
    #[serde(default)]
    pub step_resume_fingerprints: BTreeMap<String, String>,
    /// Per-step variable deltas produced when each completed top-level step ran,
    /// replayed in execution order when a step is skipped on resume.
    #[serde(default)]
    pub step_output_vars: BTreeMap<String, BTreeMap<String, VarValue>>,
    /// Per-step `step_results` keys produced when each completed top-level step ran.
    #[serde(default)]
    pub step_owned_results: BTreeMap<String, Vec<String>>,
    /// Cumulative measured/known tokens used across all segments of this run.
    #[serde(default)]
    pub cumulative_tokens_used: u64,
    /// Cumulative content-token projection across all segments (`estimate_content_tokens`).
    #[serde(default)]
    pub cumulative_estimated_tokens: u64,
    /// True once any LLM call in any segment had missing or incomplete provider token accounting.
    #[serde(default)]
    pub unmetered_tokens_latched: bool,
    /// Cumulative tool-step invocations across all segments of this run
    /// (enforced against [`super::WorkflowBudget::max_tool_calls`] on fresh runs
    /// and `--resume`).
    #[serde(default)]
    pub cumulative_tool_calls: usize,
    /// Cumulative measured/reported USD cost across all segments of this run
    /// (enforced against [`super::WorkflowBudget::max_cost_usd`] on fresh runs
    /// and `--resume`).
    #[serde(default)]
    pub cumulative_cost_usd: f64,
    /// True once any LLM call in any segment had missing or incomplete provider cost accounting.
    #[serde(default)]
    pub uncosted_llm_calls_latched: bool,
    /// Cumulative wall-clock elapsed milliseconds across all segments of this run.
    #[serde(default)]
    pub elapsed_wall_ms: u64,
    /// Absolute wall-clock deadline (Unix milliseconds) established when a `max_wall_secs` run began.
    #[serde(default)]
    pub absolute_deadline_unix_ms: Option<u64>,
    /// Why the run stopped early (budget), if it did.
    #[serde(default)]
    pub stop_reason: Option<WorkflowStopReason>,
    /// Telemetry of the most recent invocation of this run.
    #[serde(default)]
    pub telemetry: WorkflowTelemetry,
    /// Monotonic session taint state persisted across segments so `--resume`
    /// preserves active `ML-04` exfiltration and privilege airlock drops.
    #[serde(default)]
    pub session_taint: crate::safety::taint_airlock::SessionTaintState,
    /// RFC 3339 time of the write.
    pub updated_at: String,
}

/// Directory of run checkpoints.
#[derive(Debug, Clone)]
pub struct CheckpointStore {
    dir: PathBuf,
}

impl CheckpointStore {
    /// A store rooted at `dir`.
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Self { dir: dir.into() }
    }

    /// The store of a workspace: `<root>/.selfware/workflows`.
    pub fn for_workspace(root: &Path) -> Self {
        Self::new(root.join(".selfware").join("workflows"))
    }

    /// The store's directory.
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Checkpoint file of `run_id` (validated: a run id can never name a
    /// path outside the store).
    pub fn path_for(&self, run_id: &str) -> Result<PathBuf> {
        validate_run_id(run_id)?;
        Ok(self.dir.join(format!("{run_id}.json")))
    }

    /// Load the checkpoint of `run_id`.
    pub fn load(&self, run_id: &str) -> Result<WorkflowCheckpoint> {
        let path = self.path_for(run_id)?;
        let raw =
            crate::session::checkpoint::read_regular_checkpoint_file(&path, "workflow checkpoint")
                .with_context(|| {
                    format!(
                        "no checkpoint for workflow run '{run_id}' (looked for {})",
                        path.display()
                    )
                })?;
        let checkpoint: WorkflowCheckpoint = serde_json::from_str(&raw)
            .with_context(|| format!("corrupt workflow checkpoint {}", path.display()))?;
        if checkpoint.version != CHECKPOINT_FORMAT_VERSION {
            bail!(
                "workflow checkpoint {} has format version {}, expected {}",
                path.display(),
                checkpoint.version,
                CHECKPOINT_FORMAT_VERSION
            );
        }
        if checkpoint.run_id != run_id {
            bail!(
                "workflow checkpoint {} belongs to run '{}', not '{run_id}'",
                path.display(),
                checkpoint.run_id
            );
        }
        Ok(checkpoint)
    }

    /// Write `checkpoint` atomically (temp file + rename). The file holds
    /// workflow variables and LLM outputs, so on Unix it is created
    /// owner-only (0600).
    pub fn save(&self, checkpoint: &WorkflowCheckpoint) -> Result<PathBuf> {
        let path = self.path_for(&checkpoint.run_id)?;
        crate::session::checkpoint::ensure_private_checkpoint_dir(&self.dir)
            .with_context(|| format!("cannot create {}", self.dir.display()))?;
        let json = serde_json::to_vec_pretty(checkpoint)?;
        crate::session::checkpoint::write_bytes_atomically(&path, &json, 0o600)
            .with_context(|| format!("cannot atomically write {}", path.display()))?;
        Ok(path)
    }
}

/// A run id is 1..=128 ASCII alphanumerics, `-`, `_` or `.`, not starting
/// with `.` — never a path.
pub fn validate_run_id(run_id: &str) -> Result<()> {
    let valid = !run_id.is_empty()
        && run_id.len() <= MAX_RUN_ID_LEN
        && !run_id.starts_with('.')
        && run_id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'));
    if valid {
        Ok(())
    } else {
        Err(anyhow!(
            "invalid workflow run id '{run_id}': use 1-{MAX_RUN_ID_LEN} letters, digits, '-', '_' or '.', not starting with '.'"
        ))
    }
}

/// A fresh run id: `<workflow-slug>-<UTC timestamp>-<8 hex>`.
pub fn new_run_id(workflow_name: &str) -> String {
    let mut slug: String = workflow_name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .take(40)
        .collect();
    slug = slug.trim_matches('-').to_string();
    if slug.is_empty() {
        slug = "workflow".to_string();
    }
    let stamp = chrono::Utc::now().format("%Y%m%dT%H%M%SZ");
    let nonce = uuid::Uuid::new_v4().simple().to_string();
    format!("{slug}-{stamp}-{}", &nonce[..8])
}

/// Fingerprint of a step definition: SHA-256 of its canonical JSON (object
/// keys sorted, so `HashMap` iteration order cannot change it).
pub fn step_fingerprint(step: &WorkflowStep) -> String {
    let value = serde_json::to_value(step).unwrap_or(serde_json::Value::Null);
    canonical_value_sha256(&value)
}

pub(super) fn canonical_json_string(value: &serde_json::Value) -> String {
    let mut canonical = String::new();
    write_canonical(value, &mut canonical);
    canonical
}

pub(super) fn canonical_value_sha256(value: &serde_json::Value) -> String {
    let canonical = canonical_json_string(value);
    hex::encode(Sha256::digest(canonical.as_bytes()))
}

pub(super) fn var_value_to_canonical_json(value: &VarValue) -> serde_json::Value {
    match value {
        VarValue::String(s) => serde_json::json!(["s", s]),
        VarValue::Number(n) => {
            if n.is_finite() {
                // Normalize -0.0 and use exact IEEE bits alongside JSON number so distinct floats never collide.
                let normalized = if *n == 0.0 { 0.0 } else { *n };
                serde_json::Number::from_f64(normalized)
                    .map(|num| serde_json::json!(["n", num]))
                    .unwrap_or_else(|| serde_json::json!(["nf", normalized.to_bits()]))
            } else {
                serde_json::json!(["nf", n.to_bits()])
            }
        }
        VarValue::Boolean(b) => serde_json::json!(["b", b]),
        VarValue::List(items) => serde_json::json!([
            "l",
            items
                .iter()
                .map(var_value_to_canonical_json)
                .collect::<Vec<_>>()
        ]),
        VarValue::Map(map) => {
            let mut obj = serde_json::Map::new();
            let mut keys: Vec<&String> = map.keys().collect();
            keys.sort();
            for k in keys {
                obj.insert(k.clone(), var_value_to_canonical_json(&map[k]));
            }
            serde_json::json!(["m", serde_json::Value::Object(obj)])
        }
        VarValue::Null => serde_json::json!(["null"]),
    }
}

pub(super) fn var_values_canonically_equal(a: &VarValue, b: &VarValue) -> bool {
    canonical_json_string(&var_value_to_canonical_json(a))
        == canonical_json_string(&var_value_to_canonical_json(b))
}

/// Canonical SHA-256 digest of a workflow's effective coerced input map.
pub fn workflow_inputs_digest(effective_inputs: &BTreeMap<String, VarValue>) -> String {
    let mut obj = serde_json::Map::new();
    for (k, v) in effective_inputs {
        obj.insert(k.clone(), var_value_to_canonical_json(v));
    }
    canonical_value_sha256(&serde_json::Value::Object(obj))
}

fn push_unique_ordered(vec: &mut Vec<String>, item: &str) {
    let trimmed = item.trim();
    if !trimmed.is_empty() && !vec.iter().any(|existing| existing == trimmed) {
        vec.push(trimmed.to_string());
    }
}

fn extract_template_var_refs(
    template: &str,
    known_var_names: &BTreeSet<String>,
    out: &mut BTreeSet<String>,
) {
    let mut rest = template;
    while let Some(pos) = rest.find('$') {
        rest = &rest[pos..];
        if let Some(after_open) = rest.strip_prefix("${") {
            if let Some(end) = after_open.find('}') {
                let name = after_open[..end].trim();
                if !name.is_empty() {
                    out.insert(name.to_string());
                }
                rest = &after_open[end + 1..];
                continue;
            }
            rest = after_open;
            continue;
        }

        if let Some(best) = known_var_names
            .iter()
            .filter(|name| !name.is_empty() && rest[1..].starts_with(name.as_str()))
            .max_by_key(|name| name.len())
        {
            out.insert(best.clone());
        }

        let ident: String = rest[1..]
            .chars()
            .enumerate()
            .take_while(|(idx, ch)| {
                if *idx == 0 {
                    ch.is_ascii_alphabetic() || *ch == '_'
                } else {
                    ch.is_ascii_alphanumeric() || *ch == '_'
                }
            })
            .map(|(_, ch)| ch)
            .collect();
        if !ident.is_empty() {
            out.insert(ident.clone());
            rest = &rest[1 + ident.len()..];
        } else {
            rest = &rest[1..];
        }
    }
}

fn extract_call_arg<'a>(expr: &'a str, prefix: &str) -> Option<&'a str> {
    expr.trim()
        .strip_prefix(prefix)
        .and_then(|s| s.strip_suffix(')'))
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

fn extract_condition_refs(
    condition: &str,
    known_var_names: &BTreeSet<String>,
    var_out: &mut BTreeSet<String>,
    step_dep_out: &mut Vec<String>,
) {
    extract_template_var_refs(condition, known_var_names, var_out);
    for prefix in ["truthy(", "non_empty(", "defined("] {
        if let Some(var_name) = extract_call_arg(condition, prefix) {
            var_out.insert(var_name.to_string());
        }
    }
    for prefix in ["success(", "failed("] {
        if let Some(step_id) = extract_call_arg(condition, prefix) {
            push_unique_ordered(step_dep_out, step_id);
        }
    }
}

pub(super) fn collect_step_refs_and_upstream_ids(
    step: &WorkflowStep,
    all_steps: &[WorkflowStep],
    known_var_names: &BTreeSet<String>,
) -> (BTreeSet<String>, Vec<String>) {
    let mut vars = BTreeSet::new();
    let mut upstream_ids = Vec::new();
    let mut visited = HashSet::new();
    let mut local_block_ids = HashSet::new();

    fn walk(
        step: &WorkflowStep,
        all_steps: &[WorkflowStep],
        known_var_names: &BTreeSet<String>,
        is_root: bool,
        visited: &mut HashSet<String>,
        local_block_ids: &mut HashSet<String>,
        vars: &mut BTreeSet<String>,
        upstream_ids: &mut Vec<String>,
    ) {
        if !visited.insert(step.id.clone()) {
            return;
        }
        for dep in &step.depends_on {
            if is_root || !local_block_ids.contains(dep) {
                push_unique_ordered(upstream_ids, dep);
            }
        }
        match &step.step_type {
            StepType::Tool { name, args } => {
                extract_template_var_refs(name, known_var_names, vars);
                for val in args.values() {
                    extract_template_var_refs(val, known_var_names, vars);
                }
            }
            StepType::Shell {
                command,
                working_dir,
            } => {
                extract_template_var_refs(command, known_var_names, vars);
                if let Some(wd) = working_dir {
                    extract_template_var_refs(wd, known_var_names, vars);
                }
            }
            StepType::Llm {
                prompt,
                context,
                system_prompt,
                model,
                ..
            } => {
                extract_template_var_refs(prompt, known_var_names, vars);
                for item in context {
                    extract_template_var_refs(item, known_var_names, vars);
                }
                if let Some(sys) = system_prompt {
                    extract_template_var_refs(sys, known_var_names, vars);
                }
                if let Some(m) = model {
                    extract_template_var_refs(m, known_var_names, vars);
                }
            }
            StepType::Input {
                prompt,
                variable,
                default,
            } => {
                extract_template_var_refs(prompt, known_var_names, vars);
                extract_template_var_refs(variable, known_var_names, vars);
                if let Some(def) = default {
                    extract_template_var_refs(def, known_var_names, vars);
                }
            }
            StepType::Condition {
                condition,
                then_steps,
                else_steps,
            } => {
                extract_condition_refs(condition, known_var_names, vars, upstream_ids);
                for id in then_steps {
                    local_block_ids.insert(id.clone());
                }
                if let Some(else_ids) = else_steps {
                    for id in else_ids {
                        local_block_ids.insert(id.clone());
                    }
                }
                for id in then_steps {
                    if let Some(child) = all_steps.iter().find(|s| &s.id == id) {
                        walk(
                            child,
                            all_steps,
                            known_var_names,
                            false,
                            visited,
                            local_block_ids,
                            vars,
                            upstream_ids,
                        );
                    }
                }
                if let Some(else_ids) = else_steps {
                    for id in else_ids {
                        if let Some(child) = all_steps.iter().find(|s| &s.id == id) {
                            walk(
                                child,
                                all_steps,
                                known_var_names,
                                false,
                                visited,
                                local_block_ids,
                                vars,
                                upstream_ids,
                            );
                        }
                    }
                }
            }
            StepType::Loop {
                variable,
                items,
                do_steps,
            } => {
                extract_template_var_refs(items, known_var_names, vars);
                for id in do_steps {
                    local_block_ids.insert(id.clone());
                }
                let mut child_vars = BTreeSet::new();
                for id in do_steps {
                    if let Some(child) = all_steps.iter().find(|s| &s.id == id) {
                        walk(
                            child,
                            all_steps,
                            known_var_names,
                            false,
                            visited,
                            local_block_ids,
                            &mut child_vars,
                            upstream_ids,
                        );
                    }
                }
                child_vars.remove(variable);
                vars.extend(child_vars);
            }
            StepType::SetVar { name, value } => {
                extract_template_var_refs(name, known_var_names, vars);
                extract_template_var_refs(value, known_var_names, vars);
            }
            StepType::Log { message, .. } | StepType::Pause { message } => {
                extract_template_var_refs(message, known_var_names, vars);
            }
            StepType::SubWorkflow {
                workflow_name,
                inputs,
            } => {
                extract_template_var_refs(workflow_name, known_var_names, vars);
                for val in inputs.values() {
                    extract_template_var_refs(val, known_var_names, vars);
                }
            }
            StepType::Until {
                do_steps,
                condition,
                ..
            } => {
                extract_condition_refs(condition, known_var_names, vars, upstream_ids);
                for id in do_steps {
                    local_block_ids.insert(id.clone());
                }
                for id in do_steps {
                    if let Some(child) = all_steps.iter().find(|s| &s.id == id) {
                        walk(
                            child,
                            all_steps,
                            known_var_names,
                            false,
                            visited,
                            local_block_ids,
                            vars,
                            upstream_ids,
                        );
                    }
                }
            }
            StepType::Guardrail {
                name,
                condition,
                description,
                ..
            } => {
                extract_template_var_refs(name, known_var_names, vars);
                extract_condition_refs(condition, known_var_names, vars, upstream_ids);
                extract_template_var_refs(description, known_var_names, vars);
                vars.insert("tool_input".to_string());
                if step.depends_on.is_empty() {
                    if let Some(cur_idx) = all_steps.iter().position(|s| s.id == step.id) {
                        if let Some(prev) = all_steps[..cur_idx].iter().rev().find(|s| {
                            !matches!(
                                s.step_type,
                                StepType::Guardrail { .. } | StepType::SetVar { .. }
                            )
                        }) {
                            push_unique_ordered(upstream_ids, &prev.id);
                        }
                    }
                }
            }
        }
    }

    walk(
        step,
        all_steps,
        known_var_names,
        true,
        &mut visited,
        &mut local_block_ids,
        &mut vars,
        &mut upstream_ids,
    );
    upstream_ids.retain(|dep| dep != &step.id);
    (vars, upstream_ids)
}

fn sub_workflow_tree_digest(
    workflow_name: &str,
    workflows: &HashMap<String, Workflow>,
    visited: &mut HashSet<String>,
) -> serde_json::Value {
    if !visited.insert(workflow_name.to_string()) {
        return serde_json::json!({ "cycle": workflow_name });
    }
    let Some(wf) = workflows.get(workflow_name) else {
        visited.remove(workflow_name);
        return serde_json::json!({ "missing": workflow_name });
    };
    let wf_val = serde_json::to_value(wf).unwrap_or(serde_json::Value::Null);
    let mut children = serde_json::Map::new();
    for st in &wf.steps {
        if let StepType::SubWorkflow {
            workflow_name: child_name,
            ..
        } = &st.step_type
        {
            if !children.contains_key(child_name) {
                children.insert(
                    child_name.clone(),
                    sub_workflow_tree_digest(child_name, workflows, visited),
                );
            }
        }
    }
    visited.remove(workflow_name);
    serde_json::json!({
        "workflow": wf_val,
        "children": serde_json::Value::Object(children),
    })
}

fn resolved_step_effective_inputs(
    step: &WorkflowStep,
    context: &super::WorkflowContext,
) -> serde_json::Value {
    match &step.step_type {
        StepType::Tool { name, args } => {
            let mut resolved_args = serde_json::Map::new();
            let mut keys: Vec<&String> = args.keys().collect();
            keys.sort();
            for k in keys {
                resolved_args.insert(
                    k.clone(),
                    serde_json::Value::String(context.substitute(&args[k])),
                );
            }
            serde_json::json!({
                "type": "tool",
                "tool": context.substitute(name),
                "args": serde_json::Value::Object(resolved_args),
            })
        }
        StepType::Shell {
            command,
            working_dir,
        } => serde_json::json!({
            "type": "shell",
            "command": context.substitute(command),
            "shell_safe_command": context.try_substitute_shell_safe(command).ok(),
            "working_dir": working_dir.as_ref().map(|wd| context.substitute(wd)),
        }),
        StepType::Llm {
            prompt,
            context: ctx_items,
            tools,
            max_tokens,
            temperature,
            system_prompt,
            model,
        } => serde_json::json!({
            "type": "llm",
            "prompt": context.substitute(prompt),
            "context": ctx_items.iter().map(|c| context.substitute(c)).collect::<Vec<_>>(),
            "tools": tools,
            "max_tokens": max_tokens,
            "temperature": temperature.map(f32::to_bits),
            "system_prompt": system_prompt.as_ref().map(|s| context.substitute(s)),
            "model": model.as_ref().map(|m| context.substitute(m)),
        }),
        StepType::Input {
            prompt,
            variable,
            default,
        } => serde_json::json!({
            "type": "input",
            "prompt": context.substitute(prompt),
            "variable": variable,
            "default": default,
        }),
        StepType::Condition { condition, .. } => serde_json::json!({
            "type": "condition",
            "condition": context.substitute(condition),
            "evaluated": context.evaluate_condition(condition),
        }),
        StepType::Loop {
            variable, items, ..
        } => serde_json::json!({
            "type": "loop",
            "variable": variable,
            "items": context.substitute(items),
        }),
        StepType::SetVar { name, value } => serde_json::json!({
            "type": "set_var",
            "name": name,
            "value": context.substitute(value),
        }),
        StepType::Log { message, level } => serde_json::json!({
            "type": "log",
            "message": context.substitute(message),
            "level": level,
        }),
        StepType::Pause { message } => serde_json::json!({
            "type": "pause",
            "message": context.substitute(message),
        }),
        StepType::SubWorkflow {
            workflow_name,
            inputs,
        } => {
            let mut resolved_inputs = serde_json::Map::new();
            let mut keys: Vec<&String> = inputs.keys().collect();
            keys.sort();
            for k in keys {
                let raw = &inputs[k];
                let val = if let Some(var_name) = super::WorkflowExecutor::standalone_var_name(raw)
                {
                    context
                        .variables
                        .get(var_name)
                        .map(var_value_to_canonical_json)
                        .unwrap_or_else(|| {
                            var_value_to_canonical_json(&VarValue::String(context.substitute(raw)))
                        })
                } else {
                    var_value_to_canonical_json(&VarValue::String(context.substitute(raw)))
                };
                resolved_inputs.insert(k.clone(), val);
            }
            serde_json::json!({
                "type": "sub_workflow",
                "workflow_template": workflow_name,
                "workflow": context.substitute(workflow_name),
                "inputs": serde_json::Value::Object(resolved_inputs),
            })
        }
        StepType::Until {
            condition,
            max_iterations,
            on_exhausted,
            ..
        } => serde_json::json!({
            "type": "until",
            "condition": context.substitute(condition),
            "max_iterations": max_iterations,
            "on_exhausted": on_exhausted,
        }),
        StepType::Guardrail {
            name,
            condition,
            on_violation,
            severity,
            description,
        } => serde_json::json!({
            "type": "guardrail",
            "name": name,
            "condition": context.substitute(condition),
            "on_violation": on_violation,
            "severity": severity,
            "description": context.substitute(description),
        }),
    }
}

fn sub_workflow_digest_for_step(
    step: &WorkflowStep,
    workflows: &HashMap<String, Workflow>,
    context: &super::WorkflowContext,
) -> Option<String> {
    match &step.step_type {
        StepType::SubWorkflow { workflow_name, .. } => {
            let resolved_workflow_name = context.substitute(workflow_name);
            let mut visited = HashSet::new();
            Some(canonical_value_sha256(&sub_workflow_tree_digest(
                &resolved_workflow_name,
                workflows,
                &mut visited,
            )))
        }
        _ => None,
    }
}

fn collect_composite_children_digests(
    step: &WorkflowStep,
    all_steps: &[WorkflowStep],
    workflows: &HashMap<String, Workflow>,
    context: &super::WorkflowContext,
    visited: &mut BTreeSet<String>,
    out: &mut Vec<serde_json::Value>,
) {
    visited.insert(step.id.clone());
    let child_ids: Vec<(&'static str, &String)> = match &step.step_type {
        StepType::Condition {
            then_steps,
            else_steps,
            ..
        } => {
            let mut ids: Vec<(&'static str, &String)> =
                then_steps.iter().map(|id| ("then", id)).collect();
            if let Some(else_ids) = else_steps {
                ids.extend(else_ids.iter().map(|id| ("else", id)));
            }
            ids
        }
        StepType::Loop { do_steps, .. } => do_steps.iter().map(|id| ("do", id)).collect(),
        StepType::Until { do_steps, .. } => do_steps.iter().map(|id| ("do", id)).collect(),
        _ => Vec::new(),
    };

    for (slot, child_id) in child_ids {
        if !visited.insert(child_id.clone()) {
            out.push(serde_json::json!({
                "slot": slot,
                "child_id": child_id,
                "already_visited": true,
            }));
            continue;
        }
        if let Some(child) = all_steps.iter().find(|s| &s.id == child_id) {
            out.push(serde_json::json!({
                "slot": slot,
                "child_id": child.id,
                "step_fp": step_fingerprint(child),
                "sub_workflow_fp": sub_workflow_digest_for_step(child, workflows, context),
                "resolved_step": resolved_step_effective_inputs(child, context),
            }));
            collect_composite_children_digests(child, all_steps, workflows, context, visited, out);
        } else {
            out.push(serde_json::json!({
                "slot": slot,
                "child_id": child_id,
                "missing": true,
            }));
        }
    }
}

/// Compute the per-step effective resume fingerprint binding:
/// `(step_fingerprint(step), composite_children_digests,
/// canonical_effective_step_inputs_and_referenced_vars,
/// ordered_upstream_depends_on_step_ids_and_output_hashes)`.
pub(super) fn step_effective_resume_fingerprint(
    step: &WorkflowStep,
    all_steps: &[WorkflowStep],
    workflows: &HashMap<String, Workflow>,
    effective_inputs_digest: &str,
    known_var_names: &BTreeSet<String>,
    context: &super::WorkflowContext,
    active_resume_fingerprints: &BTreeMap<String, String>,
) -> String {
    let base_fp = step_fingerprint(step);
    let sub_wf_digest = sub_workflow_digest_for_step(step, workflows, context);

    let mut visited_children = BTreeSet::new();
    let mut composite_children = Vec::new();
    collect_composite_children_digests(
        step,
        all_steps,
        workflows,
        context,
        &mut visited_children,
        &mut composite_children,
    );

    let (referenced_vars, ordered_upstream_ids) =
        collect_step_refs_and_upstream_ids(step, all_steps, known_var_names);

    let mut ref_vars_obj = serde_json::Map::new();
    for var_name in &referenced_vars {
        let entry = match context.variables.get(var_name) {
            Some(val) => serde_json::json!({
                "defined": true,
                "value": var_value_to_canonical_json(val),
            }),
            None => serde_json::json!({ "defined": false }),
        };
        ref_vars_obj.insert(var_name.clone(), entry);
    }

    let resolved_inputs = resolved_step_effective_inputs(step, context);

    let upstream_digests: Vec<serde_json::Value> = ordered_upstream_ids
        .iter()
        .map(|dep_id| {
            let dep_step_fp = all_steps
                .iter()
                .find(|s| &s.id == dep_id)
                .map(step_fingerprint);
            let dep_res = context.step_results.get(dep_id);
            let output_hash = dep_res.map(|res| match &res.output {
                Some(v) => canonical_value_sha256(&var_value_to_canonical_json(v)),
                None => canonical_value_sha256(&serde_json::Value::Null),
            });
            let error_hash = dep_res.map(|res| match &res.error {
                Some(err) => canonical_value_sha256(&serde_json::Value::String(err.clone())),
                None => canonical_value_sha256(&serde_json::Value::Null),
            });
            serde_json::json!({
                "step_id": dep_id,
                "upstream_step_fp": dep_step_fp,
                "upstream_resume_fp": active_resume_fingerprints.get(dep_id),
                "status": dep_res.map(|r| r.status),
                "output_sha256": output_hash,
                "error_sha256": error_hash,
            })
        })
        .collect();

    canonical_value_sha256(&serde_json::json!({
        "step_fp": base_fp,
        "sub_workflow_fp": sub_wf_digest,
        "composite_children": composite_children,
        "workflow_inputs_digest": effective_inputs_digest,
        "effective_step_inputs_and_vars": {
            "referenced_vars": serde_json::Value::Object(ref_vars_obj),
            "resolved_step": resolved_inputs,
        },
        "ordered_upstream_depends_on": upstream_digests,
    }))
}

fn write_canonical(value: &serde_json::Value, out: &mut String) {
    match value {
        serde_json::Value::Object(map) => {
            let mut keys: Vec<&String> = map.keys().collect();
            keys.sort();
            out.push('{');
            for (i, key) in keys.into_iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                out.push_str(&serde_json::Value::String(key.clone()).to_string());
                out.push(':');
                write_canonical(&map[key], out);
            }
            out.push('}');
        }
        serde_json::Value::Array(items) => {
            out.push('[');
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                write_canonical(item, out);
            }
            out.push(']');
        }
        other => out.push_str(&other.to_string()),
    }
}

/// Checkpointing for one run of [`super::WorkflowExecutor::execute_run`].
#[derive(Debug, Clone)]
pub struct WorkflowRun {
    /// The run id (file stem in the store).
    pub run_id: String,
    /// Where checkpoints are written.
    pub store: CheckpointStore,
    /// The checkpoint being resumed, if any.
    pub resume_from: Option<WorkflowCheckpoint>,
}

impl WorkflowRun {
    /// A new run of `workflow_name` with a fresh run id.
    pub fn fresh(store: CheckpointStore, workflow_name: &str) -> Self {
        Self {
            run_id: new_run_id(workflow_name),
            store,
            resume_from: None,
        }
    }

    /// Resume run `run_id` from its checkpoint in `store`.
    pub fn resume(store: CheckpointStore, run_id: &str) -> Result<Self> {
        let checkpoint = store.load(run_id)?;
        Ok(Self {
            run_id: run_id.to_string(),
            store,
            resume_from: Some(checkpoint),
        })
    }

    /// The workflow the resumed checkpoint belongs to.
    pub fn resumed_workflow_name(&self) -> Option<&str> {
        self.resume_from
            .as_ref()
            .map(|checkpoint| checkpoint.workflow_name.as_str())
    }

    /// Path of this run's checkpoint file.
    pub fn checkpoint_path(&self) -> Result<PathBuf> {
        self.store.path_for(&self.run_id)
    }
}

#[derive(Debug, Clone, Default)]
pub(super) struct CheckpointProgressState {
    pub effective_inputs: BTreeMap<String, VarValue>,
    pub effective_inputs_digest: String,
    pub completed_steps: BTreeMap<String, String>,
    pub step_resume_fingerprints: BTreeMap<String, String>,
    pub step_output_vars: BTreeMap<String, BTreeMap<String, VarValue>>,
    pub step_owned_results: BTreeMap<String, Vec<String>>,
    pub invalidated_steps: HashSet<String>,
}

/// Write the run's current state; a failed write is logged on the run (the
/// workflow keeps going, but the log says resume is not available).
pub(super) fn save_progress(
    run: &WorkflowRun,
    workflow_name: &str,
    context: &mut super::WorkflowContext,
    progress: &CheckpointProgressState,
) {
    let checkpoint = WorkflowCheckpoint {
        version: CHECKPOINT_FORMAT_VERSION,
        run_id: run.run_id.clone(),
        workflow_name: workflow_name.to_string(),
        status: context.status,
        variables: context.variables.clone(),
        effective_inputs: progress.effective_inputs.clone(),
        effective_inputs_digest: Some(progress.effective_inputs_digest.clone()),
        step_results: context.step_results.clone(),
        completed_steps: progress.completed_steps.clone(),
        step_resume_fingerprints: progress.step_resume_fingerprints.clone(),
        step_output_vars: progress.step_output_vars.clone(),
        step_owned_results: progress.step_owned_results.clone(),
        cumulative_tokens_used: context.cumulative_tokens_used(),
        cumulative_estimated_tokens: context.cumulative_estimated_tokens(),
        unmetered_tokens_latched: context.unmetered_tokens_latched(),
        cumulative_tool_calls: context.cumulative_tool_calls(),
        cumulative_cost_usd: context.cumulative_cost_usd(),
        uncosted_llm_calls_latched: context.uncosted_llm_latched(),
        elapsed_wall_ms: context.cumulative_elapsed_wall_ms(),
        absolute_deadline_unix_ms: context.absolute_deadline_unix_ms,
        stop_reason: context.stop_reason.clone(),
        telemetry: context.telemetry.clone(),
        session_taint: context.session_taint_snapshot(),
        updated_at: chrono::Utc::now().to_rfc3339(),
    };
    if let Err(err) = run.store.save(&checkpoint) {
        tracing::warn!(run_id = %run.run_id, error = %format!("{err:#}"), "workflow checkpoint not written");
        context.log(
            super::LogLevel::Warn,
            format!(
                "Checkpoint for run '{}' not written (resume unavailable from here): {err:#}",
                run.run_id
            ),
            None,
        );
    }
}
